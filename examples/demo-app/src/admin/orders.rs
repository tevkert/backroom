//! Orders: a UUID key, money in cents, a date and a wall-clock pickup time, and revenue metrics.
//! Orders are found by filters, not by text, so global search skips them. Each order shows its
//! product's name and its supplier's (dotted columns), read inside the viewer's own scope.
//! Archive (shared with suppliers) runs on every matching order (up to 1,000) in the
//! background; the slow export ends with a file. The number is copyable and set on create
//! only, the shipping fields sit in a collapsible panel, an aside shows the product's photo and a
//! computed total, and "Assigned to me" lists each person's own orders. A warehouse from a
//! provider and a priority from fixed choices; the courier note is read-only once shipped and the
//! tracking number required then; the shipping city is one of the shipping country's; "Assigned
//! to" lists only staff; a customer account can be created beside its picker; notes and open
//! refund requests are tabs; "Ships from" filters over two hops; Hold and Export take inputs.
//! Orders import from a CSV or JSONL file, created or updated by their number; a file that would
//! write more than 500 orders waits for an admin, and the import ends with one digest notice.

use backroom::import::{ImportModes, ImportSummary};
use backroom::prelude::*;

use laravel::model::Column;
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use super::archiving::archive;
use crate::models::{City, Note, Order, OrderLine, OrderStatus, Product, RefundRequest, RefundStatus, Supplier, User};

/// A shipment's stage for `shipment_progress`: where the order is on its way.
fn stage(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::Pending => "placed",
        OrderStatus::Paid => "paid",
        OrderStatus::Shipped => "shipped",
        OrderStatus::Refunded => "refunded",
    }
}

/// The order's total and how many items it holds ("€1,178.20 (2 items)"). The total is the whole
/// order's, not one item's price, so it isn't written as a product of the two.
fn order_total(quantity: i32, cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    let whole = (cents / 100).to_string();
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let items = if quantity == 1 { "item" } else { "items" };
    format!("{sign}€{grouped}.{:02} ({quantity} {items})", cents % 100)
}

/// The order's page on the storefront (a field link on `number`).
fn storefront(_: &AdminContext, order: Picked<'_, Order>) -> Option<Link> {
    Some(Link::external(format!(
        "https://shop.example.com/orders/{}",
        order.get(Order::number)?
    )))
}

/// The people who work on orders. Who placed an order, who handles it, the shop's own notes and
/// when it was trashed are theirs: a customer (whose tenant rule lets them read their own orders)
/// sees the order itself without them.
const STAFF: [&str; 2] = ["admin", "ops"];

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.icon("shopping-cart")
            .group("Shop")
            .title(Order::number)
            .search((Order::number, Order::customer_email))
            .subtitle(Order::status)
            .default_sort(Order::placed_on, Direction::Desc)
            .per_page([50, 100])
            .global_search(false);
        // Grouped by status when the list opens; a pending order waiting over a week stands out.
        o.group_by((Order::status, Order::placed_on, Order::product_id));
        o.default_group_by(Order::status);
        o.row_tone(
            field(Order::status).eq(OrderStatus::Pending) & Clause::before_days(Order::placed_on, 7),
            Tone::Warning,
            "Waiting over a week",
        );
        o.row_tone(
            field(Order::status).eq(OrderStatus::Refunded),
            Tone::Neutral,
            "Refunded",
        );
        // In each row's menu, the customer's other orders.
        o.link("Customer's orders", customer_orders, (Order::customer_email,))
            .row_only();
        // Above the list, figures of exactly the rows it shows.
        o.list_widget(crate::admin::widgets::listed_orders).sync_list();
        o.list_widget(crate::admin::widgets::listed_statuses).sync_list();
        // The Explore tab, for agents too: they group and measure only what they may read. An
        // order number is one row each, so it is no group.
        o.aggregates(|a| {
            a.dimensions((
                Order::status,
                Order::customer_email,
                Order::placed_on,
                Order::pickup_at,
                Order::gift,
                Order::created_at,
                Order::updated_at,
                Order::archived_at,
            ))
        });
        // The order's notes (its UUID as text), and its open refund requests.
        o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
        o.related(RefundRequest::order_id)
            .name("open-refunds")
            .label("Open refund requests")
            .filter(field(RefundRequest::status).eq(RefundStatus::Pending));
        // "Import…" on the list: checked first, then committed from the check's run page.
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPSERT)
                .match_on(Order::number)
                .alias(Order::number, ["Order #", "Order number"])
                .resolve(Order::product_id, Product::sku)
                .alias("product_id.sku", ["Product SKU"])
                .roles(["admin"])
                .approval_above(500, ["admin"])
                .after_import(import_digest);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((
            Order::number,
            Order::status,
            "product_name",
            Order::quantity,
            Order::total_cents,
            // Before the customer's domain: on a list too narrow for both, the domain steps aside.
            "shipment_progress",
            "customer_domain",
            Order::placed_on,
        ));
        f.field(Order::number)
            .label("Order")
            .rules(rules![unique])
            // Filterable, so an import can match its rows by number.
            .filterable(true)
            .placeholder("A-1001")
            .code()
            // A copy button, and fixed once the order exists.
            .copyable()
            .read_only_on_update()
            .search_mode(SearchMode::Prefix)
            .hide_on_detail()
            .create_rules(rules![min_length(3), max_length(20)])
            // "View on site": the order on the storefront, opened in a new tab.
            .link(storefront, Order::number);
        f.field(Order::status)
            .default(OrderStatus::Pending)
            // Staff read "Shipped" (the portal tells customers "On its way").
            .labels([(OrderStatus::Shipped, "Shipped")])
            .badge([
                (OrderStatus::Pending, Tone::Info),
                (OrderStatus::Paid, Tone::Positive),
                (OrderStatus::Shipped, Tone::Neutral),
                (OrderStatus::Refunded, Tone::Critical),
            ]);
        f.field(Order::product_id)
            .label("Product ID")
            .filterable(true)
            .optional_on_index();
        // The product's name: `null` when the viewer can't see the product (`ops` sees only
        // products on sale, and nobody but trash-access viewers sees a trashed one).
        f.via("product_name", Order::product_id, Product::name)
            .label("Product")
            .show_on_index()
            .sortable(true)
            .searchable(true);
        f.via(
            "supplier_name",
            (Order::product_id, Product::supplier_id),
            Supplier::name,
        )
        .label("Supplier")
        .optional_on_index()
        .searchable(true);
        f.field(Order::customer_email)
            .label("Customer")
            .email()
            .rules(rules![email])
            .read_roles(["admin", "ops"])
            .search_mode(SearchMode::Exact)
            .filterable(true)
            .optional_on_index();
        // Gated by `customer_email`'s read roles (admin, ops): pricing and agents never see it.
        f.computed("customer_domain", (Order::customer_email,), |(email,): (String,)| {
            email
                .rsplit_once('@')
                .map(|(_, domain)| domain.to_owned())
                .unwrap_or_default()
        })
        .label("Customer domain")
        .sort_by((Order::customer_email,))
        .search_in((Order::customer_email,))
        // The customer's orders, as a link on a computed field.
        .link(customer_orders, (Order::customer_email,));
        // Filterable as a number ("more than 1"); a number is never a quick filter, so the list's
        // inferred ones stay Status and Placed on.
        f.field(Order::quantity)
            .filterable(true)
            .summary(SummaryOp::Sum)
            .rules(rules![min(1), max(99)]);
        f.field(Order::total_cents)
            .label("Total")
            .currency_minor_units("EUR")
            .summary(SummaryOp::Sum)
            .required(true)
            .write_roles(["admin"]);
        f.field(Order::placed_on);
        // The order's lines, edited here and saved with the order; the total is their sum.
        f.inline_related("lines", OrderLine::order_id)
            .fields((OrderLine::product_id, OrderLine::quantity, OrderLine::unit_price_cents))
            .order_by(OrderLine::position)
            .max_items(20)
            .label("Lines");
        // The warehouse (a provider's choices) and the priority (fixed choices).
        f.field(Order::warehouse)
            .label("Warehouse")
            .options_with(warehouses)
            .optional_on_index();
        // Admins set the priority from the list's cell; others read it.
        f.field(Order::priority)
            .label("Priority")
            .choices([(0, "Low"), (1, "Normal"), (2, "Urgent")])
            .default(1)
            .write_roles(["admin"])
            .optional_on_index()
            .editable_on_index();
        // The customer's account; admins can create one beside the picker.
        f.field(Order::customer_id)
            .label("Customer account")
            .create_inline()
            .read_roles(["admin", "ops"])
            .optional_on_index();
        // Open at first, and closable.
        f.panel("Shipping", |f| {
            f.field(Order::pickup_at)
                .label("Pickup slot")
                .help("Store local time.")
                .hide_on_index();
            f.field(Order::gift)
                .label("Gift wrap")
                .default(false)
                .optional_on_index();
            // Shown while `gift` is on and cleared when it goes off. Ops people switch gift
            // wrap but can't write the message, so their switch-off of a gift with a message is
            // refused.
            f.field(Order::gift_message)
                .label("Gift message")
                .help("Printed on the card.")
                .write_roles(["admin"])
                .rules(rules![max_length(200)])
                .visible_when(field(Order::gift).eq(true))
                .clear_when_hidden()
                .hide_on_index();
            // Long notes are cut to 60 characters, the whole note as the title. Staff only: a
            // customer reading their own orders never sees the shop's notes.
            f.field(Order::note)
                .label("Warehouse note")
                .truncate(60)
                .read_roles(STAFF)
                .optional_on_index();
            // The courier's note is fixed once the order ships, and the tracking number
            // is required then.
            f.field(Order::shipping_note)
                .label("Courier note")
                .readonly_when(field(Order::status).eq(OrderStatus::Shipped))
                .hide_on_index();
            // Shown by `demo-tracking` (grouped, with its carrier); the form keeps its text input.
            f.field(Order::tracking_number)
                .label("Tracking number")
                .display_element("demo-tracking")
                .required_when(field(Order::status).eq(OrderStatus::Shipped))
                .optional_on_index();
            // A city of the country it ships to.
            f.field(Order::ship_country_id).label("Ships to").hide_on_index();
            f.field(Order::ship_city_id)
                .label("City")
                .scoped_by(Order::ship_country_id, City::country_id)
                .hide_on_index();
        })
        .collapsible();
        // The product's photo and a computed total, shown as values beside the form.
        f.panel("Summary", |f| {
            // The shipment as a timeline: a structured value (keys and facts, no words) drawn by
            // the demo's `demo-shipment` display element in every list, the record, the peek and
            // asides. It reads only columns agents read, so agents read it too. In the summary
            // beside the record, so the order's progress reads at the top of the page. A list
            // draws it as dots alone, so its column is as narrow as its header and takes almost none
            // of the spare width: the room it would ask for as text would push it off the list.
            f.computed(
                "shipment_progress",
                (Order::status, Order::placed_on, Order::tracking_number),
                |(status, placed_on, tracking): (OrderStatus, Date, Option<String>)| {
                    serde_json::json!({
                        "stage": stage(status),
                        "placed_on": placed_on,
                        "tracking": tracking,
                    })
                },
            )
            .label("Shipment")
            .display_element(DisplayElement::new("demo-shipment").min_width(5.5).grow(0.1));
            f.via("product_photo", Order::product_id, Product::photo_url)
                .label("Photo")
                .image_url();
            f.computed(
                "summary_total",
                (Order::quantity, Order::total_cents),
                |(quantity, cents): (i32, i64)| order_total(quantity, cents),
            )
            .label("Order total");
        })
        .aside();
        // The payment provider's JSON, labelled.
        f.field(Order::payload)
            .label("Payment payload")
            .code()
            .code_lang("json")
            .read_roles(["admin", "ops"])
            .write_roles(["admin"])
            .hide_on_index();
        // The person who placed it in the panel (keyless agents leave it empty), and
        // who handles it.
        f.field(Order::owner_id)
            .label("Placed by")
            .stamp_actor_on_create()
            .read_roles(STAFF)
            .hide_on_index();
        f.field(Order::assigned_to)
            .label("Assigned to")
            .read_roles(STAFF)
            .write_roles(["admin", "ops"])
            // Only staff take orders.
            .relatable_scope(field(User::role).is_in(["admin", "ops"]))
            .optional_on_index();
        // Shown, and required, once the order is refunded.
        f.field(Order::refund_reason)
            .label("Refund reason")
            .write_roles(["admin", "ops"])
            .visible_when(field(Order::status).eq(OrderStatus::Refunded))
            .required(true)
            .hide_on_index();
        f.field(Order::id).label("Reference").hide_on_index();
        f.field(Order::updated_at).hide_on_index();
        f.field(Order::created_by)
            .set_on_create(|ctx| Some(ctx.actor.id.clone()))
            .read_roles(STAFF)
            .hidden();
        // Customers never see trash (their rule grants reads only), so the column is staff's.
        f.field(Order::deleted_at).read_roles(STAFF);
        f.field(Order::archived_at)
            .label("Archived")
            .read_only()
            .hide_on_create()
            .optional_on_index();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(
                ["ops"],
                Ops::READ | Ops::UPDATE | Ops::ACTIONS | Ops::DELETE | Ops::RESTORE,
            )
            .allow(["pricing"], Ops::LIST)
            .scope(
                ["cleanup"],
                Ops::LIST | Ops::GET | Ops::DELETE | Ops::RESTORE,
                field(Order::status).eq(OrderStatus::Pending),
            )
            // A customer reads their own orders, by the `email` claim.
            .tenant(["customer"], Ops::READ, Order::customer_email, "email")
    }

    fn actions() -> Actions<Self> {
        actions![
            refund,
            mark_shipped,
            archive::<Self>(),
            export_slow,
            hold,
            export_orders,
            export_spreadsheet
        ]
    }

    /// A large order tells the admins once it commits. An import's rows don't: its digest names
    /// them all, and a row's hooks may run again when its chunk is retried.
    async fn after_create(ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        if ctx.write_origin().is_import() || record.quantity < 50 {
            return Ok(());
        }
        let number = record.number.clone();
        laravel::db::after_commit(async move || {
            // A notice that can't be sent doesn't undo the order.
            let _ = Notice::new(format!("Large order {number}"))
                .to_roles(["admin"])
                .send()
                .await;
            Ok(())
        })
        .await?;
        Ok(())
    }

    /// The total is the lines' sum when the write carries lines, and the product's price times the
    /// quantity when it removes every line. A write without lines (a status change, a list cell)
    /// keeps that old rule for an order with no stored lines, whenever the product or the quantity
    /// changes. Lines change only through their order (`order_lines`), so this sees every change.
    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        let emptied = save.children::<OrderLine>().is_some_and(|lines| lines.is_empty());
        if let Some(lines) = save.children::<OrderLine>().filter(|lines| !lines.is_empty()) {
            let total = lines
                .iter()
                .map(|line| {
                    i64::from(line.get(OrderLine::quantity).unwrap_or(0))
                        * line.get(OrderLine::unit_price_cents).unwrap_or(0)
                })
                .sum::<i64>();
            save.set(Order::total_cents, total);
            return Ok(());
        }
        if !emptied && !(save.changed(Order::quantity) || save.changed(Order::product_id)) {
            return Ok(());
        }
        let (Some(product_id), Some(quantity)) = (save.get(Order::product_id), save.get(Order::quantity)) else {
            return Ok(());
        };
        if !emptied
            && let Some(id) = save.old(Order::id)
            && super::order_lines::has_lines(id).await?
        {
            return Ok(());
        }
        if let Some(cents) = unit_cents(product_id).await? {
            save.set(Order::total_cents, cents * i64::from(quantity));
        }
        Ok(())
    }

    /// Refunded orders are final.
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        // The stored status (`None` on create).
        if write.old(Order::status) == Some(OrderStatus::Refunded) && write.changed(Order::status) {
            return Err(Invalid::field(Order::status, "Refunded orders can't change status.").into());
        }
        Ok(())
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::new("customer", |email: String| field(Order::customer_email).eq(email)).label("Customer email"),
            Filter::new("min_quantity", |n: i32| field(Order::quantity).ge(n))
                .label("At least … items")
                .agent(),
            // By where the product's supplier ships from, two hops away.
            Filter::new("ships_from", |country: String| {
                Clause::related(
                    Order::product_id,
                    Clause::related(Product::supplier_id, field(Supplier::country).eq(country)),
                )
            })
            .label("Ships from"),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("unpaid", "Unpaid")
                .filter(field(Order::status).eq(OrderStatus::Pending))
                .sort(Order::placed_on, Direction::Asc)
                .help("Placed but not paid yet.")
                .badge(Tone::Warning)
                .default()
                .agent(),
            View::new("to_ship", "To ship")
                .filter(field(Order::status).eq(OrderStatus::Paid))
                .agent(),
            View::new("refunded", "Refunded").filter(field(Order::status).eq(OrderStatus::Refunded)),
            // A day on the panel's clock, resolved on each request.
            View::new("placed_today", "Placed today").filter(Clause::gte_today(Order::placed_on)),
            // Each person's own orders (none for an actor with no user account).
            View::owned("mine", "Assigned to me", Order::assigned_to),
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Orders waiting over a week")
                .filter(field(Order::status).eq(OrderStatus::Pending) & Clause::before_days(Order::placed_on, 7),),
            // Refunded orders never count, so only the board's period binds.
            Metric::sum("Revenue", Order::total_cents)
                .filter(field(Order::status).ne(OrderStatus::Refunded))
                .over(Order::placed_on)
                .ranges([Range::Days(7), Range::Days(30), Range::Mtd, Range::Ytd])
                .default_range(Range::Days(30))
                .dates_from("period")
                .on_dashboard()
                // On the orders list it reads the rows the list shows.
                .sync_list(),
            // On the orders list it reads the rows the list shows, excluding refunds as Revenue
            // and Daily revenue do, so the strip's headline figures describe the same orders.
            Metric::avg("Average order", Order::total_cents)
                .filter(field(Order::status).ne(OrderStatus::Refunded))
                .over(Order::placed_on)
                .ranges([Range::Days(30), Range::Days(90)])
                .sync_list(),
            Metric::trend("Orders", Order::placed_on)
                .ranges([Range::Days(14), Range::Days(30), Range::Days(90)])
                .default_range(Range::Days(30))
                .bars(),
            Metric::trend("Revenue per week", Order::placed_on)
                .sum_of(Order::total_cents)
                .filter(field(Order::status).ne(OrderStatus::Refunded))
                .weekly()
                .ranges([Range::Days(90)])
                .on_dashboard(),
            // Distinct customers a week.
            Metric::trend("Customers", Order::placed_on)
                .distinct_of(Order::customer_email)
                .weekly()
                .ranges([Range::Days(90)]),
            // An average trend: its header and table name the period's average "Avg".
            Metric::trend("Basket size", Order::placed_on)
                .avg_of(Order::quantity)
                .monthly()
                .ranges([Range::Ytd]),
            // A line with the previous period dashed behind it, two columns wide so a fortnight
            // of days reads at a glance. Excludes refunds, matching Order revenue and Revenue.
            // Its header shows the period's total, then the average and the best day over the
            // days that are over (today's isn't yet).
            Metric::trend("Daily revenue", Order::placed_on)
                .sum_of(Order::total_cents)
                .filter(field(Order::status).ne(OrderStatus::Refunded))
                .ranges([Range::Days(14), Range::Days(30)])
                .compare_previous()
                .summary((ChartSummary::total(), ChartSummary::avg(), ChartSummary::max()))
                .span(2)
                .rows(2),
            // One series per status: stacked bars, 2 × 3 by default. The average week leaves out
            // the running week and the part-week the range starts in.
            Metric::trend("Orders by status", Order::placed_on)
                .weekly()
                .split_by(Order::status)
                .ranges([Range::Days(90), Range::Ytd])
                .summary((ChartSummary::total(), ChartSummary::avg())),
            // A donut: four statuses.
            Metric::partition("Status mix", Order::status)
                .over(Order::placed_on)
                .ranges([Range::Days(30), Range::Days(90)]),
            Metric::partition("Revenue by status", Order::status)
                .sum_of(Order::total_cents)
                .over(Order::placed_on)
                .ranges([Range::Days(30), Range::Days(90)])
                .horizontal(),
            Metric::count("Orders placed")
                .over(Order::placed_on)
                .ranges([Range::Days(30)])
                .spark()
                .filter_by("status", Order::status)
                .dates_from("period")
                .sync_list(),
            Metric::count("Orders this month")
                .over(Order::placed_on)
                .ranges([Range::Mtd])
                .target(150),
            Metric::count("Refunds this month")
                .over(Order::placed_on)
                .ranges([Range::Mtd])
                .filter(field(Order::status).eq(OrderStatus::Refunded))
                .target(10)
                .lower_is_better(),
        ]
    }
}

/// Refuses orders that can't be refunded.
fn refundable(_: &AdminContext, row: &Row) -> Option<String> {
    match row.get("status").and_then(Value::as_str) {
        Some("refunded") => Some("Already refunded.".to_owned()),
        Some("pending") => Some("Not paid yet.".to_owned()),
        _ => None,
    }
}

/// Previews the status change for a refund before it runs.
fn refund_preview(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "refunded" })
}

/// Refunds an order. Destructive: the money goes back to the customer and can't be recalled.
#[backroom::action(
    destructive,
    roles("admin", "ops"),
    confirm = "Refund this order? The customer gets the money back; this can't be undone.",
    button = "Refund",
    show(row, detail),
    can_run(refundable, Order::status),
    preview(refund_preview, Order::status)
)]
pub async fn refund(ctx: &AdminContext, order: One<Order>) -> backroom::Result<ActionResponse> {
    refund_order(order.key(), None).await?;
    let number = Order::query()
        .filter(Order::id.eq(order.key()))
        .first()
        .await?
        .map(|order| order.number)
        .unwrap_or_default();
    Ok(ActionResponse::danger("Refunded.")
        .with_data(json!({ "refunded_by": ctx.actor.id }))
        .open(Link::external(format!("https://payments.example.com/refunds/{number}"))))
}

/// Refunds an order that is paid or shipped and not trashed (and, with `email`, still that
/// customer's): the number of orders refunded, 0 or 1. Refund and an approved refund request
/// share it.
pub(crate) async fn refund_order(id: laravel::str::Uuid, email: Option<&str>) -> backroom::Result<u64> {
    let mut eligible =
        Order::id.eq(id) & Order::status.is_in([OrderStatus::Paid, OrderStatus::Shipped]) & Order::deleted_at.is_null();
    if let Some(email) = email {
        eligible &= Order::customer_email.eq(email.to_owned());
    }
    Ok(Order::query()
        .filter(eligible)
        .update()
        .status(OrderStatus::Refunded)
        .await?)
}

/// One notice for an import's orders, instead of one per order.
async fn import_digest(_ctx: AdminContext, summary: ImportSummary) -> backroom::Result<()> {
    Notice::new(format!(
        "Imported {}: {} orders created, {} updated",
        summary.file.name, summary.created, summary.updated
    ))
    .body(format!(
        "{} unchanged, {} rejected, {} failed.",
        summary.unchanged, summary.rejected, summary.failed
    ))
    .to_roles(["admin", "ops"])
    .send()
    .await?;
    Ok(())
}

/// Orders share the generic `archive`; open ones (pending or paid) wait.
impl super::archiving::Archivable for Order {
    const NOUNS: (&'static str, &'static str) = ("order", "orders");
    const ARCHIVED_AT: Column<Self, Option<Timestamp>> = Order::archived_at;
    type Gate = OrderStatus;
    const GATE: Column<Self, OrderStatus> = Order::status;

    fn not_yet(row: &Row) -> Option<String> {
        matches!(row.get("status").and_then(Value::as_str), Some("pending" | "paid")).then(|| "Still open.".to_owned())
    }

    async fn stamp(rows: Vec<Self>) -> laravel::Result<u64> {
        let keys: Vec<_> = rows.iter().map(|order| order.id).collect();
        Order::query()
            .filter(Order::id.is_in(keys))
            .update()
            .archived_at(Some(laravel::now().timestamp()))
            .await
    }
}

/// Exports the selected orders slowly, like a report over a big table, and ends with the file.
#[backroom::action(read_only, roles("admin", "ops"), queued, button = "Export slowly", show(bulk))]
pub async fn export_slow(orders: Targets<Order>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(orders.len());
    for chunk in orders.chunks(25) {
        let rows = chunk.models().await?;
        crate::latency::pause(500).await;
        progress.advance(rows.len());
        progress.checkpoint().await?;
    }
    Ok(ActionResponse::message("The export is ready.")
        .view(progress.summary())
        .download("orders.csv", "/samples/orders-export.csv"))
}

/// The warehouses an order can leave from (a real shop would ask its stock system).
async fn warehouses(_: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
    Ok(vec![
        ("ams".to_owned(), "Amsterdam hub".to_owned()),
        ("rtm".to_owned(), "Rotterdam port".to_owned()),
        ("utr".to_owned(), "Utrecht store".to_owned()),
    ])
}

/// Only paid orders ship.
fn shippable(_: &AdminContext, row: &Row) -> Option<String> {
    match row.get("status").and_then(Value::as_str) {
        Some("paid") => None,
        Some("shipped") => Some("Already shipped.".to_owned()),
        _ => Some("Not paid yet.".to_owned()),
    }
}

/// Marks the selected paid orders shipped, each with a tracking number; the others are skipped
/// and listed with why.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    show(bulk),
    on_refusal = skip_and_report,
    can_run(shippable, Order::status)
)]
pub async fn mark_shipped(orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    let mut shipped = 0;
    for order in Order::query().filter(Order::id.is_in(orders.keys())).get().await? {
        shipped += Order::query()
            .filter(Order::id.eq(order.id) & Order::status.eq(OrderStatus::Paid))
            .update()
            .status(OrderStatus::Shipped)
            .tracking_number(Some(format!("TRK-{}", order.number)))
            .await?;
    }
    Ok(ActionResponse::updated(shipped, orders.len() as u64))
}

// Its inputs are the function's parameters.
/// Puts orders on hold, with the reason the warehouse sees.
#[backroom::action(mutating, roles("admin", "ops"), show(row, detail, bulk))]
pub async fn hold(
    orders: Targets<Order>,
    // Quick picks beside free text (`extensions/demo/fields.js`).
    #[input(element = "demo-reason", help = "The warehouse sees it on the order.")] reason: String,
    #[input(label = "Notify the customer", help = "Sends the reason by email.")] notify: Option<bool>,
) -> backroom::Result<ActionResponse> {
    let held = Order::query()
        .filter(Order::id.is_in(orders.keys()))
        .update()
        .note(Some(format!("On hold: {reason}")))
        .await?;
    Ok(ActionResponse::message(if notify == Some(true) {
        format!("{held} on hold; the customers are notified.")
    } else {
        format!("{held} on hold.")
    }))
}

/// How much an export holds (each variant's description shows beside its choice).
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportMode {
    /// Totals per day only.
    Summary,
    /// Every order, one per row.
    Full,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ExportInput {
    /// How much to export.
    pub mode: ExportMode,
    /// Extra columns, comma-separated.
    pub detail: Option<String>,
    /// The regions to include.
    #[serde(default)]
    pub regions: Vec<String>,
}

/// The regions an export covers.
async fn regions(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![
        Choice::new("eu", "Europe"),
        Choice::new("uk", "United Kingdom"),
        Choice::new("us", "Americas"),
    ])
}

// Extra columns only for a full export, and every region picked to start with.
/// Exports the selected orders: totals or every order, for the regions picked.
#[backroom::action(
    read_only,
    roles("admin", "ops"),
    button = "Export",
    show(bulk),
    options(regions = regions),
    visible_when(detail, When::input("mode").eq("full")),
    default_all(regions)
)]
pub async fn export_orders(orders: Targets<Order>, input: ExportInput) -> backroom::Result<ActionResponse> {
    let mode = match input.mode {
        ExportMode::Summary => "totals".to_owned(),
        ExportMode::Full => match input.detail.as_deref() {
            Some(detail) if !detail.is_empty() => format!("every order, with {detail}"),
            _ => "every order".to_owned(),
        },
    };
    Ok(ActionResponse::message(format!(
        "Exported {} orders ({mode}; regions: {}).",
        orders.len(),
        if input.regions.is_empty() {
            "none".to_owned()
        } else {
            input.regions.join(", ")
        }
    )))
}

// A managed artifact.
/// The latest orders as a spreadsheet (a managed artifact: its link works for whoever ran it,
/// for a week). The operations page runs the same export in the background.
#[backroom::action(
    read_only,
    roles("admin", "ops"),
    standalone(Order),
    button = "Export to spreadsheet"
)]
pub async fn export_spreadsheet(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let (count, staged) = stage_orders_workbook(ctx).await?;
    Ok(ActionResponse::message(format!("Exported {count} orders.")).artifact(staged))
}

/// The latest 1,000 orders as `orders.xlsx`, staged: how many, and the artifact.
pub async fn stage_orders_workbook(ctx: &AdminContext) -> backroom::Result<(usize, StagedArtifact)> {
    use super::xlsx::Cell;
    let orders: Vec<Order> = Order::query()
        .filter(Order::deleted_at.is_null())
        .order_by(Order::placed_on.desc())
        .limit(1000)
        .get()
        .await?;
    let mut rows: Vec<Vec<Cell>> = vec![
        ["Number", "Placed on", "Status", "Customer", "Quantity", "Total (EUR)"]
            .into_iter()
            .map(|title| Cell::Text(title.to_owned()))
            .collect(),
    ];
    for order in &orders {
        rows.push(vec![
            Cell::Text(order.number.clone()),
            Cell::Text(order.placed_on.to_string()),
            Cell::Text(format!("{:?}", order.status).to_lowercase()),
            Cell::Text(order.customer_email.clone()),
            Cell::Number(f64::from(order.quantity)),
            #[allow(clippy::cast_precision_loss)]
            Cell::Number(order.total_cents as f64 / 100.0),
        ]);
    }
    let workbook = super::xlsx::workbook("Orders", &rows);
    let staged = ctx
        .stage_artifact("orders.xlsx", backroom::files::XLSX_TYPE, workbook)
        .await?;
    Ok((orders.len(), staged))
}

/// The customer's orders, as a filtered list.
fn customer_orders(_: &AdminContext, order: Picked<'_, Order>) -> Option<Link> {
    let email = order.get(Order::customer_email)?;
    Some(Link::list::<Order>(field(Order::customer_email).eq(email)))
}

/// The product's price in cents, when the product exists.
pub(crate) async fn unit_cents(product_id: i64) -> backroom::Result<Option<i64>> {
    let Some(product) = Product::find(product_id).await? else {
        return Ok(None);
    };
    Ok((product.price * Decimal::from(100)).round(0).to_i64())
}

#[cfg(test)]
mod tests {
    use super::order_total;

    #[test]
    fn the_order_total_is_the_whole_orders_with_its_item_count() {
        // Two items of €89.10: the total is €178.20, never "2 × €178.20".
        assert_eq!(order_total(2, 17_820), "€178.20 (2 items)");
        assert_eq!(order_total(1, 2_490), "€24.90 (1 item)");
        assert_eq!(order_total(3, 123_456_789), "€1,234,567.89 (3 items)");
        assert_eq!(order_total(2, 5), "€0.05 (2 items)");
        assert_eq!(order_total(1, -1_050), "-€10.50 (1 item)");
    }
}
