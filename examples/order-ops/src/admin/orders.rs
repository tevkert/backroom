//! Orders: composed by sales, moved by dispatchers and supervisors through declared actions,
//! reviewed beside their delivery note.

use backroom::fields::{FieldError, PathReport, PathSegment};
use backroom::prelude::*;
use laravel::numeric::Decimal;
use laravel::time::civil::Date;

use crate::models::{Order, OrderLine, Product, Status};
use crate::transitions::{cancel, confirm, dispatch};

async fn estimate(_: &AdminContext, draft: &DraftValues) -> backroom::Result<Option<String>> {
    let (Some(product), Some(quantity)) = (draft.get(Order::product_id), draft.get(Order::quantity)) else {
        return Ok(None);
    };
    let Some(lines) = draft
        .rows("lines")
        .iter()
        .map(|line| Some((line.get(OrderLine::product_id)?, line.get(OrderLine::quantity)?)))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    if !(1..=50).contains(&quantity) || lines.iter().any(|(_, count)| !(1..=50).contains(count)) {
        return Ok(None);
    }
    let day = draft.get(Order::placed_on).unwrap_or_else(|| draft.today());
    Ok(totals_of(product, quantity, &lines, day)
        .await?
        .map(|cents| format!("€{}.{:02}", cents / 100, cents % 100)))
}

async fn warehouses(_: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
    Ok(vec![
        ("ams".to_owned(), "Amsterdam hub".to_owned()),
        ("rtm".to_owned(), "Rotterdam port".to_owned()),
        ("utr".to_owned(), "Utrecht store".to_owned()),
    ])
}

/// A product's unit price on `day`: the sale price while its sale holds, else the price.
fn unit_price(product: &Product, day: Date) -> Decimal {
    let on_sale = product.sale_ends_on.is_some_and(|ends| day <= ends);
    match &product.sale_price {
        Some(sale) if on_sale => sale.clone(),
        _ => product.price.clone(),
    }
}

/// The stored total, in cents, of an order of `quantity` × `product_id` plus `lines` (product,
/// quantity) on `day`, from the stored prices, rounded half-even once at the end. `None` when a
/// product is gone.
///
/// # Errors
///
/// The database's.
pub async fn totals_of(
    product_id: i64,
    quantity: i32,
    lines: &[(i64, i32)],
    day: Date,
) -> backroom::Result<Option<i64>> {
    let mut ids: Vec<i64> = lines.iter().map(|(id, _)| *id).collect();
    ids.push(product_id);
    let products = Product::query().filter(Product::id.is_in(ids)).get().await?;
    let mut total = Decimal::from(0);
    for (id, count) in std::iter::once((product_id, quantity)).chain(lines.iter().copied()) {
        let Some(product) = products.iter().find(|product| product.id == id) else {
            return Ok(None);
        };
        total += unit_price(product, day) * Decimal::from(count);
    }
    Ok((total * Decimal::from(100)).round(0).to_i64())
}

/// The stored lines of order `id`, in order, as (product, quantity).
async fn stored_lines(id: i64) -> backroom::Result<Vec<(i64, i32)>> {
    Ok(OrderLine::query()
        .filter(OrderLine::order_id.eq(id))
        .order_by(OrderLine::position.asc())
        .order_by(OrderLine::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|line| (line.product_id, line.quantity))
        .collect())
}

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.icon("package")
            .title(Order::number)
            .search((Order::number, Order::customer))
            .subtitle(Order::status)
            .default_sort(Order::placed_on, Direction::Desc)
            .per_page([25, 50]);
        // Grouping on demand only: Orders opens on the board over every status. The warehouse is
        // a provider's choice, stored as text, so it filters but doesn't group.
        o.group_by((Order::status, Order::placed_on));
        o.transitions(Order::status, |t| {
            t.action(confirm).from([Status::Pending]).to(Status::Confirmed);
            t.action(dispatch).from([Status::Confirmed]).to(Status::Dispatched);
            t.action(cancel)
                .from([Status::Pending, Status::Confirmed])
                .to(Status::Cancelled);
        });
        o.screens(|s| {
            s.index(
                "ops-board",
                (
                    Order::number,
                    Order::status,
                    Order::customer,
                    Order::placed_on,
                    Order::total_cents,
                ),
            )
            .optional(Order::warehouse)
            .label("Board");
            s.detail("ops-review").label("Review");
            s.create("ops-compose", (Order::product_id, Order::quantity, Order::warehouse))
                .label("Order");
            s.edit("ops-compose", (Order::product_id, Order::quantity, Order::warehouse));
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            Order::number,
            Order::status,
            Order::customer,
            Order::warehouse,
            Order::placed_on,
            Order::total_cents,
        ));
        // The number is the store's next one, set as the order is created: `before_save` fills
        // both columns over these defaults, which only make them server-filled on create.
        f.field(Order::seq)
            .human_only()
            .read_only()
            .default(0_i64)
            .hide_on_index()
            .hide_on_detail()
            .hide_on_create()
            .hide_on_update();
        f.field(Order::number)
            .label("Order")
            .read_only()
            .default("")
            .required(false)
            .filterable(true);
        // Status moves only through the actions; a new order is pending.
        f.field(Order::status)
            .read_only()
            .set_on_create(|_| Status::Pending)
            .filterable(true)
            .badge([
                (Status::Pending, Tone::Info),
                (Status::Confirmed, Tone::Warning),
                (Status::Dispatched, Tone::Positive),
                (Status::Cancelled, Tone::Neutral),
            ]);
        f.field(Order::product_id)
            .label("Product")
            .write_roles(["sales", "admin"]);
        f.field(Order::quantity)
            .write_roles(["sales", "admin"])
            .rules(rules![min(1), max(50)]);
        f.field(Order::warehouse)
            .options_with(warehouses)
            .write_roles(["sales", "supervisor", "admin"])
            .filterable(true);
        f.field(Order::customer)
            .write_roles(["sales", "admin"])
            .rules(rules![max_length(120)]);
        f.field(Order::reference)
            .write_roles(["sales", "admin"])
            .rules(rules![max_length(60)])
            .hide_on_index();
        f.field(Order::total_cents)
            .label("Total")
            .read_only()
            .default(0_i64)
            .currency_minor_units("EUR");
        f.field(Order::placed_on).read_only().set_on_create(AdminContext::today);
        f.field(Order::delivery_note)
            .label("Delivery note")
            .file([Accept::IMAGES, Accept::PDF])
            .disk("local")
            .directory("delivery-notes")
            .read_roles(["admin", "sales", "supervisor"])
            .write_roles(["admin", "sales"])
            .hide_on_index();
        f.field(Order::notes)
            .markdown()
            .write_roles(["sales", "supervisor", "dispatcher", "admin"])
            .hide_on_index();
        f.derived(
            "estimated_total",
            (Order::product_id, Order::quantity, Order::placed_on),
            estimate,
        )
        .inline("lines", (OrderLine::product_id, OrderLine::quantity))
        .label("Estimated total including lines")
        .read_roles(["sales", "admin"]);
        f.inline_related("lines", OrderLine::order_id)
            .fields((OrderLine::product_id, OrderLine::quantity))
            .order_by(OrderLine::position)
            .max_items(20)
            .label("More products")
            // The lines change the total, so only the people who set the product write them.
            .write_roles(["sales", "admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["sales"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            .allow(["supervisor", "dispatcher"], Ops::READ | Ops::UPDATE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![confirm, dispatch, cancel]
    }

    fn views() -> Views<Self> {
        views![
            View::new("to_dispatch", "Mine to dispatch").filter(field(Order::status).eq(Status::Confirmed)),
            View::new("waiting", "Waiting").filter(field(Order::status).eq(Status::Pending)),
        ]
    }

    /// The number on create, and the total from stored prices on every write that can change it.
    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if save.old(Order::id).is_none() {
            let highest = Order::query()
                .order_by(Order::seq.desc())
                .first()
                .await?
                .map_or(1000, |order| order.seq);
            let seq = highest + 1;
            save.set(Order::seq, seq);
            save.set(Order::number, format!("OP-{seq}"));
        }
        let lines: Option<Vec<(i64, i32)>> = save.children::<OrderLine>().map(|lines| {
            lines
                .iter()
                .filter_map(|line| Some((line.get(OrderLine::product_id)?, line.get(OrderLine::quantity)?)))
                .collect()
        });
        let carries_lines = lines.is_some();
        let new = save.old(Order::id).is_none();
        if !new && !carries_lines && !save.changed(Order::product_id) && !save.changed(Order::quantity) {
            return Ok(());
        }
        let (Some(product_id), Some(quantity)) = (save.get(Order::product_id), save.get(Order::quantity)) else {
            return Ok(());
        };
        let lines = match (lines, save.old(Order::id)) {
            (Some(lines), _) => lines,
            (None, Some(id)) => stored_lines(id).await?,
            (None, None) => Vec::new(),
        };
        let day = save.get(Order::placed_on).unwrap_or_else(|| ctx.today());
        // Keeping the old total would leave it counting what the order no longer holds. The kernel
        // refuses an unknown product and the store a product an order uses, so this guards the
        // invariant rather than a path a request takes.
        let Some(total) = totals_of(product_id, quantity, &lines, day).await? else {
            return Err(BackroomError::Conflict(
                "A product on this order no longer exists, so its total can't be worked out.".into(),
            ));
        };
        save.set(Order::total_cents, total);
        Ok(())
    }

    /// A line never repeats the order's own product: that's more of the order's quantity. The
    /// lines are the write's when it carries them, else the stored ones, so an edit that changes
    /// only the order's product is checked too.
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        let Some(product_id) = write.get(Order::product_id) else {
            return Ok(());
        };
        // One entry per line, in the write's order, so an index names the row the editor shows: a
        // line without a product keeps its place rather than shifting the ones after it.
        let lines: Vec<Option<i64>> = match (write.children::<OrderLine>(), write.old(Order::id)) {
            (Some(lines), _) => lines.iter().map(|line| line.get(OrderLine::product_id)).collect(),
            (None, Some(id)) => stored_lines(id)
                .await?
                .into_iter()
                .map(|(product, _)| Some(product))
                .collect(),
            (None, None) => Vec::new(),
        };
        let message = "Add more of the same product to the quantity instead.";
        let paths: Vec<FieldError> = lines
            .iter()
            .enumerate()
            .filter(|(_, product)| **product == Some(product_id))
            .map(|(index, _)| {
                FieldError::new(
                    "lines",
                    vec![
                        PathSegment::Index(u32::try_from(index).unwrap_or(u32::MAX)),
                        PathSegment::Key("product_id".to_owned()),
                    ],
                    message,
                )
            })
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        let fields = std::iter::once(("lines".to_owned(), vec![message.into()])).collect();
        Err(BackroomError::ValidationPaths(Box::new(PathReport::new(
            "The order is invalid.",
            fields,
            paths,
        ))))
    }
}
