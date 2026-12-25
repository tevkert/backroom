//! Products: every field type and display hint, write roles per field, and a policy that differs
//! from articles. Ops people restock; the `catalog-feed` service reads the catalog (never its
//! costs or warehouse notes, which are the staff's); the `pricing-bot` agent asks before it
//! changes a price. Rescrape runs in the background with progress; Reparse (queued, on
//! `for_each_chunk`) picks its parser from a list the app computes; Check stock answers with a
//! table.
//!
//! Ops people list only products on sale; discontinued products are trashed (only admins see
//! them). Beside the orders tab, each product has a latest-order panel: the SPA shows it as a card
//! on the product's Details, and `/schema`'s `related[]` publishes its query as a template, which
//! API, MCP and CLI clients run. Its page shows its categories in a tab with each placement's
//! position (products are the writable side of `category_product`).
//! Admins, ops people and `pricing-bot` place products in categories; a new placement goes to the
//! category's next free slot (`after_attach`). A person's agent asks them before it takes one out.
//!
//! A "Media" panel shows the photo as a thumbnail, the manual's size in bytes, views as a
//! compact number and a map of switches; stock is a bar out of 500, and the categories tab shows
//! each category's description. "Price band" is a select filter.

use backroom::prelude::*;
use laravel::db::col;
use laravel::model::joined;
use laravel::numeric::Decimal;

use crate::models::{Category, Note, Order, OrderStatus, Placement, Product, Supplier};

/// A whole-euro amount for the price-band filter.
fn euros(amount: &str) -> Decimal {
    amount.parse().expect("a decimal literal")
}

#[backroom::resource]
impl ModelResource for Product {
    fn options(o: &mut Options<Self>) {
        o.icon("package")
            .group("Shop")
            .title(Product::name)
            .search((Product::id, Product::name, Product::sku, Product::description))
            .default_filters(field(Product::active).eq(true))
            .subtitle(Product::sku)
            .default_sort(Product::name, Direction::Asc)
            .per_page([10, 25, 50])
            .related(Order::product_id);
        o.related(Order::product_id)
            .latest(Order::placed_on)
            .label("Latest order");
        // Beside the search: the stock toggle and the price band, in this order.
        o.quick_filters(("low_stock", "price_band"));
        o.duplicate().except((
            Product::stock,
            Product::page_url,
            Product::supplier_ref,
            Product::variants,
            Product::specs,
        ));
        // Record widgets on each product's Details, one row of four columns.
        o.widget(product_orders).widget(product_revenue).widget(product_stock);
        // A sale price that isn't below the price is a mistake; a product not launched yet is marked.
        o.row_tone(
            Clause::col_gte(Product::sale_price, Product::price),
            Tone::Critical,
            "Sale price isn't below the price",
        );
        o.row_tone(Clause::gt_today(Product::launch_on), Tone::Info, "Not launched yet");
        // The shop page as the record's primary link, and the supplier's other products.
        o.link("View in shop", shop_page, (Product::page_url,)).primary();
        o.link("Supplier's products", supplier_products, (Product::supplier_id,))
            .detail_only();
        // The product's notes (a polymorphic subject, its key as text).
        o.related_morph("notes", Note::subject_type, "product", Note::subject_id);
        // Each row shows Put on sale or Take off sale (one click each) in the same place, and Edit.
        o.row_buttons((["put_on_sale", "take_off_sale"], "@edit")).with_icons();
        // A product's record page opens on its sheet (`examples/react-extension`); the Details
        // toggle shows the standard body.
        o.screens(|s| {
            s.detail("catalog-product-sheet").label("Sheet");
        });
    }

    fn fields(f: &mut Fields<Self>) {
        // Two tabs, a three-column "Basics", an aside and a collapsed panel. The form, the
        // detail page and `inspect` all read this one declaration.
        f.tab("Catalog", |f| {
            f.panel("Basics", |f| {
                f.field(Product::name)
                    .placeholder("Linen tote bag")
                    .rules(rules![max_length(120)])
                    .update_rules(rules![min_length(3)])
                    .span(2);
                f.field(Product::sku)
                    .label("SKU")
                    .help("Set once, when the product is created.")
                    .placeholder("BAG-0001")
                    .code()
                    .filterable(true)
                    .hide_on_update()
                    .rules(rules![unique])
                    .create_rules(rules![min_length(4), max_length(16)]);
                f.field(Product::description).hide_on_index().span_full();
                f.field(Product::launch_on).label("Launch date");
                // A public image on the `public` disk, or (`DEMO_PRIVATE_IMAGES=1`) a gated
                // one on `local`, served through the authorizing route. The pricing bot may set one.
                let image = f
                    .field(Product::image)
                    .label("Image")
                    .image()
                    .directory("products")
                    .show_on_index()
                    .write_roles(["admin", "ops", "pricing"])
                    // A drop zone that uploads with `host.upload`.
                    .element("demo-image");
                if std::env::var("DEMO_PRIVATE_IMAGES").is_ok_and(|private| private == "1") {
                    image.disk("local");
                } else {
                    image.disk("public").public();
                }
                f.field(Product::page_url)
                    .label("Shop page")
                    .placeholder("https://shop.example.com/…")
                    .url()
                    .rules(rules![url_schemes(["https"])])
                    .span(2);
            })
            .columns(3);
            // Display hints, read by the list, the record and `inspect`.
            f.panel("Media", |f| {
                f.field(Product::photo_url)
                    .label("Photo")
                    .image_url()
                    .optional_on_index();
                f.field(Product::manual_bytes)
                    .label("Manual size")
                    .bytes()
                    .hide_on_index();
                f.field(Product::views).compact().read_only().optional_on_index();
                // A map of switches.
                f.field(Product::flags).label("Flags").hide_on_index();
            });
            // Pricing (with the restock times as an untitled group under it) beside Inventory: side by
            // side once the row is wide enough for its narrower stack, one under the other below.
            // 3:2 rather than 2:1: a third of the row beside the Status aside is too narrow for the
            // stock stepper's buttons on one line.
            f.row(|row| {
                row.stack(3, |f| {
                    f.panel("Pricing", |f| {
                        f.field(Product::price)
                            .show_on_index()
                            .currency("EUR")
                            .summary(SummaryOp::Avg)
                            .filterable(true)
                            .write_roles(["admin"])
                            .rules(rules![min(0)])
                            .help("Everyone else asks through the Reprice action, which an admin approves.");
                        f.field(Product::sale_price)
                            .label("Sale price")
                            .currency("EUR")
                            .write_roles(["admin"])
                            .rules(rules![min(0)]);
                    })
                    // One element edits both prices, with a "% off" input between them.
                    .form_element("demo-pricing");
                    f.group("restock", |f| {
                        f.field(Product::restock_cutoff)
                            .label("Daily restock cutoff")
                            .help("Warehouse local time.")
                            .hide_on_index();
                        f.field(Product::next_delivery_at)
                            .label("Next delivery")
                            .help("Warehouse local time.");
                    });
                });
                row.stack(2, |f| {
                    f.panel("Inventory", |f| {
                        f.field(Product::stock)
                            // A bar out of 500 units.
                            .progress(500.0)
                            .tooltip("Units on the shelf; the bar is full at 500.")
                            .summary(SummaryOp::Sum)
                            .show_on_index()
                            .default(0)
                            .filterable(true)
                            .write_roles(["admin", "ops"])
                            .rules(rules![min(0)])
                            // A stepper over the bar, in the form and on the record page.
                            .element("demo-stock");
                        f.field(Product::weight_kg)
                            .label("Weight (kg)")
                            .rules(rules![min(0.0), max(1000.0)])
                            .hide_on_index();
                    })
                    .columns(1);
                });
            });
            f.panel("Supplier", |f| {
                // Each person's own unpaid orders of the product, as a column and a sort.
                // Admins rarely place orders themselves, so the column waits in the Columns menu
                // instead of showing a row of zeros.
                f.count("my_open_orders", Order::product_id)
                    .label("My unpaid orders")
                    .optional_on_index()
                    .filter_with(
                        (Order::created_by, Order::status),
                        field(Order::created_by).eq("") & field(Order::status).eq(OrderStatus::Pending),
                        |ctx| {
                            let mine = ctx.actor.owner_id()?.to_owned();
                            Some(field(Order::created_by).eq(mine) & field(Order::status).eq(OrderStatus::Pending))
                        },
                    );
                // By the supplier's name, in sorts and searches alike.
                f.field(Product::supplier_id)
                    .filterable(true)
                    .sortable(true)
                    .searchable(true);
                // The supplier's country, filterable like a column (equality only).
                f.via("supplier_country", Product::supplier_id, Supplier::country)
                    .label("Supplier country")
                    .filterable(true)
                    .optional_on_index();
                f.field(Product::supplier_ref)
                    .label("Supplier reference")
                    .placeholder("0193a1c2-…")
                    .searchable(false)
                    .hide_on_index();
            });
        });
        // Every structured shape, inferred from the column types; `specs` stays raw JSON.
        f.tab("Attributes", |f| {
            f.panel("Variants", |f| {
                f.field(Product::variants).max_items(20).hide_on_index();
            });
            f.panel("Facts", |f| {
                f.field(Product::attributes)
                    .help("Such as material or origin.")
                    .max_entries(30)
                    .hide_on_index();
                f.field(Product::channels).label("Sold on").optional_on_index();
                f.field(Product::labels).max_items(8).optional_on_index();
                f.field(Product::specs)
                    .label("Specifications")
                    .help("Free-form JSON from the supplier's feed.")
                    .code()
                    .hide_on_index()
                    .span_full();
            });
        });
        f.panel("Status", |f| {
            f.field(Product::active)
                .label("On sale")
                .help("New products start off sale; switch them on once they're reviewed.")
                .hide_on_create();
            f.field(Product::discontinued_on)
                .label("Discontinued")
                .help("Stops reorders; switch it off to reorder again.")
                .toggle()
                .optional_on_index();
        })
        .aside();
        f.panel("Internal", |f| {
            f.field(Product::cost_cents)
                .label("Unit cost")
                .currency_minor_units("EUR")
                .read_roles(["admin"])
                .write_roles(["admin"])
                .sortable(false)
                .redact();
        })
        .description("Admins only. Never shown to agents or services.")
        .collapsed();
        // The pivot holds data (each placement's position), so a person's agent asks them before it
        // detaches; it attaches at once.
        f.many(Product::categories)
            .as_tab()
            .pivot((Placement::position, Placement::created_at))
            // The tab's columns from the category itself.
            .columns((Category::name, Category::description))
            .write_roles(["admin", "ops", "pricing"]);
        f.panel("Record", |f| {
            f.field(Product::id);
            f.field(Product::created_at).hide_on_index();
            f.field(Product::updated_at).relative();
        })
        .aside();
        f.field(Product::updated_at).optional_on_index();
        // Readable wherever `stock` and `active` are.
        f.computed(
            "stock_status",
            (Product::stock, Product::active),
            |(stock, active): (i32, bool)| {
                match (active, stock) {
                    (false, _) => "Off sale",
                    (_, 0) => "Sold out",
                    (_, 1..=9) => "Low",
                    _ => "In stock",
                }
                .to_owned()
            },
        )
        .label("Stock status")
        .sort_by((Product::stock,));
        // A JSON-path sort: the value in Rust, the order in SQL.
        f.computed("color", (Product::specs,), |(specs,): (Option<Value>,)| {
            specs.and_then(|specs| specs.get("color").and_then(Value::as_str).map(str::to_owned))
        })
        .sort_by_path(Product::specs, "color")
        // A swatch beside the name, on the record page.
        .element("demo-swatch");
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::toggle("low_stock", || field(Product::stock).lt(10))
                .label("Low stock")
                .agent(),
            // A JSON path: opaque, with declared reads; human admins and ops only.
            // Named `in_color`: the computed `color` field already uses the name `color`.
            Filter::new("in_color", |color: String| {
                Clause::sql((Product::specs,), Product::specs.path("color").eq(color))
            })
            .label("Color")
            .roles(["admin", "ops"]),
            // One choice of three.
            Filter::select(
                "price_band",
                [
                    ("budget", "Under €20", field(Product::price).lt(euros("20"))),
                    (
                        "mid",
                        "€20 to €50",
                        field(Product::price).ge(euros("20")) & field(Product::price).lt(euros("50")),
                    ),
                    ("premium", "€50 and up", field(Product::price).ge(euros("50"))),
                ],
            )
            .label("Price band")
            .agent(),
            // By the supplier's country, one or several (ISO codes).
            Filter::related_eq("ships_from", Product::supplier_id, Supplier::country)
                .label("Ships from")
                .agent(),
            Filter::related_in("ships_from_any", Product::supplier_id, Supplier::country).label("Ships from any of"),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("restock", "Needs restock")
                .list_columns((Product::name, Product::sku, Product::stock))
                .filter(field(Product::stock).lt(10) & field(Product::active).eq(true))
                .badge(Tone::Warning)
                .agent(),
            View::new("off_sale", "Off sale").filter(field(Product::active).eq(false)),
            // Below its price, not merely "On sale" (the shop's word for a product it sells).
            View::new("on_sale", "Discounted").filter(Clause::col_lt(Product::sale_price, Product::price)),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(
                ["ops"],
                Ops::READ | Ops::UPDATE | Ops::ACTIONS,
                field(Product::active).eq(true),
            )
            .allow(["catalog"], Ops::READ)
            // `pricing` keeps the catalog in order: it writes what has no `write_roles` of its own,
            // the image and the categories. Prices change through Reprice, stock is ops', and
            // the unit cost an admin's.
            .scope(
                ["pricing"],
                Ops::READ | Ops::UPDATE | Ops::ACTIONS,
                field(Product::active).eq(true),
            )
            .deny(["ops"], Ops::EXPORT)
    }

    /// Puts each new placement in its category's next free slot, after the category's last
    /// product. It runs inside the write's transaction (and again if the write is retried), so it
    /// does transactional work only.
    async fn after_attach(_ctx: &AdminContext, product: &Self, relation: &str, keys: &[Value]) -> backroom::Result<()> {
        if relation != "categories" {
            return Ok(());
        }
        for category in keys.iter().filter_map(Value::as_i64) {
            let last: Option<i32> = laravel::db::table("category_product")
                .filter(col("category_id").eq(category) & col("product_id").ne(product.id))
                .max("position")
                .await?;
            let position = last.unwrap_or(0) + 1;
            product
                .categories()
                .update_join_row(category, joined!(Placement { position }))
                .await?;
        }
        Ok(())
    }

    fn actions() -> Actions<Self> {
        actions![
            restock,
            switch_supplier,
            put_on_sale,
            take_off_sale,
            reprice,
            rescrape,
            reparse,
            stock_check,
            import_price_list
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("On sale")
                .filter(field(Product::active).eq(true))
                .on_dashboard(),
            Metric::sum("Units in stock", Product::stock),
            Metric::avg("Average price", Product::price),
            Metric::min("Cheapest", Product::price),
            Metric::max("Priciest", Product::price),
            Metric::count("Running low")
                .filter(field(Product::stock).lt(10) & field(Product::active).eq(true))
                .lower_is_better()
                .on_dashboard(),
        ]
    }
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RestockInput {
    /// How many units arrived, per product.
    #[schemars(range(min = 1, max = 10000))]
    pub quantity: u32,
}

/// Moves the selected products to another supplier the shop still buys from, with a note for
/// the buyers.
#[backroom::action(
    mutating,
    roles("admin"),
    button = "Switch supplier",
    show(bulk, detail),
    options(supplier = options_from::<Supplier>(field(Supplier::archived_at).is_null()))
)]
pub async fn switch_supplier(
    products: Targets<Product>,
    #[input(label = "Supplier")] supplier: i64,
    #[input(long_text, label = "Why", help = "The buyers read it on each product.")] reason: String,
) -> backroom::Result<ActionResponse> {
    let moved = Product::query()
        .filter(Product::id.is_in(products.keys()))
        .update()
        .supplier_id(Some(supplier))
        .await?;
    let now = laravel::time::Timestamp::now();
    let notes = products
        .keys()
        .iter()
        .map(|id| {
            laravel::model::row!(Note {
                subject_type: "product",
                subject_id: id.to_string(),
                body: format!("Switched supplier: {reason}"),
                created_at: now,
                updated_at: now,
            })
        })
        .collect::<Vec<_>>();
    Note::insert(notes).await?;
    Ok(ActionResponse::updated(moved, products.len() as u64))
}

/// Adds the units that arrived to each product's stock.
#[backroom::action(mutating, roles("ops"), button = "Restock", show(bulk, row, view("restock")))]
pub async fn restock(products: Targets<Product>, input: RestockInput) -> backroom::Result<ActionResponse> {
    let added = i32::try_from(input.quantity).unwrap_or(i32::MAX);
    let restocked = Product::query()
        .filter(Product::id.is_in(products.keys()))
        .increment(Product::stock, added)
        .await?;
    let noun = if restocked == 1 { "product" } else { "products" };
    Ok(ActionResponse::message(format!(
        "Added {} units to {restocked} {noun}.",
        input.quantity
    )))
}

/// Refuses products that are already off sale.
fn on_sale(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("active").and_then(Value::as_bool) == Some(false)).then(|| "Already off sale.".to_owned())
}

/// Whether a product is off sale (Put on sale takes only these).
fn off_sale(_: &AdminContext, row: &Row) -> bool {
    row.get("active").and_then(Value::as_bool) == Some(false)
}

/// Puts the selected products back on sale, on one click (Take off sale undoes it).
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    button = "Put on sale",
    instant,
    icon = "percent",
    can_run_if(off_sale, Product::active)
)]
pub async fn put_on_sale(products: Targets<Product>) -> backroom::Result<ActionResponse> {
    let changed = Product::query()
        .filter(Product::id.is_in(products.keys()))
        .update()
        .active(true)
        .await?;
    Ok(ActionResponse::message(format!("{changed} on sale.")).with_data(json!({ "changed": changed })))
}

/// Takes the selected products off sale, on one click (no approval: Put on sale undoes it).
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    button = "Take off sale",
    instant,
    icon = "x",
    can_run(on_sale, Product::active)
)]
pub async fn take_off_sale(products: Targets<Product>) -> backroom::Result<ActionResponse> {
    let changed = Product::query()
        .filter(Product::id.is_in(products.keys()))
        .update()
        .active(false)
        .await?;
    Ok(ActionResponse::message(format!("{changed} off sale.")).with_data(json!({ "changed": changed })))
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RepriceInput {
    /// The new price in euros, such as "24.90".
    pub price: String,
    /// Why the price changes, for the approver.
    pub reason: Option<String>,
}

impl RepriceInput {
    /// A new price and why.
    pub fn new(price: &str, reason: &str) -> Self {
        Self {
            price: price.to_owned(),
            reason: Some(reason.to_owned()),
        }
    }
}

/// The price Reprice will set, for the approver's "before → after".
fn reprice_preview(_: &AdminContext, _: &Row, input: &Value) -> Value {
    json!({ "price": input["price"] })
}

/// Sets a new price. Agents and ops ask; an admin or an ops person approves within a day.
#[backroom::action(
    mutating,
    roles("admin", "pricing"),
    approval(by("admin", "ops"), ttl = "1d"),
    button = "Reprice",
    show(row, detail),
    preview(reprice_preview, Product::price)
)]
pub async fn reprice(products: Targets<Product>, input: RepriceInput) -> backroom::Result<ActionResponse> {
    let price: Decimal = input
        .price
        .trim()
        .parse()
        .map_err(|_| BackroomError::invalid_field("price", "Must be a price like 24.90."))?;
    if price <= Decimal::default() {
        return Err(BackroomError::invalid_field("price", "Must be more than zero."));
    }
    let changed = Product::query()
        .filter(Product::id.is_in(products.keys()))
        .update()
        .price(price)
        .await?;
    Ok(
        ActionResponse::message(format!("Repriced {changed} to €{}.", input.price.trim()))
            .with_data(json!({ "repriced": changed })),
    )
}

#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RescrapeInput {
    /// Re-download the product images too.
    #[serde(default)]
    pub images: bool,
}

/// Whether the supplier page of the product `sku` answers: about one in ten doesn't (a SKU ending
/// in 7), always the same ones, whatever ids the database gave out.
pub fn page_answers(sku: &str) -> bool {
    !sku.ends_with('7')
}

/// What a product's supplier page says now: a stand-in for a real scraper, slow per product when
/// `DEMO_LATENCY` is on (or by `DEMO_SCRAPE_MS`). Some pages don't answer ([`page_answers`]).
async fn scrape(product: &Product, images: bool) -> Result<Value, String> {
    crate::latency::scrape_pause().await;
    if !page_answers(&product.sku) {
        return Err("The supplier's page didn't answer.".to_owned());
    }
    let mut specs = match product.specs.clone() {
        Some(Value::Object(specs)) => specs,
        _ => serde_json::Map::new(),
    };
    specs.insert("scraped_on".to_owned(), json!(laravel::now().date().to_string()));
    if images {
        specs.insert("images".to_owned(), json!(3));
    }
    Ok(Value::Object(specs))
}

/// Re-scrapes each product's supplier page, in the background on the `scrapers` queue.
///
/// The two-phase pattern: the slow external call happens outside any transaction (phase 1), then
/// one short checked transaction per chunk writes what came back (phase 2). Side effects are the
/// body's: a cancel or a timeout stops the run after the chunks it committed. The run fails when
/// no page answered at all.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    queued(queue = "scrapers", timeout = "15m"),
    button = "Rescrape",
    show(bulk, row, detail)
)]
pub async fn rescrape(
    products: Targets<Product>,
    input: RescrapeInput,
    progress: Progress,
) -> backroom::Result<ActionResponse> {
    progress.total(products.len());
    let mut answered = 0;
    for chunk in products.chunks(10) {
        let mut scraped = Vec::new();
        for product in chunk.models().await? {
            match scrape(&product, input.images).await {
                Ok(specs) => scraped.push((product.id, specs)),
                Err(reason) => progress.failed(product.id, reason),
            }
            // Stops here when the run is cancelled, timed out, or its requester lost access.
            progress.checkpoint().await?;
        }
        answered += scraped.len();
        chunk
            .apply(scraped, async |product: Product, specs: Value| {
                Product::query()
                    .filter(Product::id.eq(product.id))
                    .update()
                    .specs(Some(specs))
                    .await
            })
            .await?;
        progress.checkpoint().await?;
    }
    if answered == 0 && !products.is_empty() {
        return Err(BackroomError::Conflict(
            "No supplier page answered, so nothing changed.".into(),
        ));
    }
    Ok(
        ActionResponse::message(format!("Rescraped {answered} of {} products.", products.len()))
            .view(progress.summary()),
    )
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ReparseInput {
    /// The parser that reads the supplier's feed.
    pub parser: String,
}

/// The parsers on offer, computed for each actor (admins also get the legacy one). Like
/// `can_run` and `preview`, it must not change anything: the panel calls it whenever a form
/// opens.
async fn active_parsers(ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    let mut parsers = vec![
        Choice::new("json-ld", "JSON-LD (schema.org)"),
        Choice::new("html-v2", "HTML page, version 2"),
    ];
    if ctx.actor.has_role("admin") {
        parsers.push(Choice::new("legacy", "Legacy feed (admins only)"));
    }
    Ok(parsers)
}

// Database-only work, so `for_each_chunk` writes the loop: chunks of 50, each in its own
// checked transaction, with a checkpoint after each. (Rescrape calls out to supplier pages, so it
// keeps the two-phase `models` / `apply`.)
/// Re-reads each product's specifications with the chosen parser, in the background.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    queued,
    button = "Reparse",
    show(bulk, detail),
    options(parser = active_parsers)
)]
pub async fn reparse(
    products: Targets<Product>,
    input: ReparseInput,
    progress: Progress,
) -> backroom::Result<ActionResponse> {
    let parser = input.parser;
    // A closure that captures state returns an `async move` block (each call gets its own copy).
    let changed = products
        .for_each_chunk(50, &progress, |rows: Vec<Product>| {
            let parser = parser.clone();
            async move {
                let mut changed = 0;
                for product in rows {
                    let mut specs = match product.specs {
                        Some(Value::Object(specs)) => specs,
                        _ => serde_json::Map::new(),
                    };
                    specs.insert("parser".to_owned(), json!(parser));
                    changed += Product::query()
                        .filter(Product::id.eq(product.id))
                        .update()
                        .specs(Some(Value::Object(specs)))
                        .await?;
                }
                Ok::<_, laravel::Error>(changed)
            }
        })
        .await?;
    Ok(ActionResponse::message(format!("Reparsed {changed} with {parser}.")).view(progress.summary()))
}

// A file input, approved by an admin who can download the file first. Admins only: the
// pricing and ops grants on products are scoped, and a scope needs records to check.
/// Updates prices from a price list (a CSV, or a ZIP holding one). A second admin approves each
/// import, and can download the file from the request before deciding.
#[backroom::action(
    mutating,
    roles("admin"),
    standalone(Product),
    approval(by("admin"), ttl = "1d"),
    button = "Import price list",
    uploads(file = super::price_files::price_list())
)]
pub async fn import_price_list(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let list = super::price_files::read(ctx, &file).await?;
    let (changed, unknown) = super::price_files::apply(&list).await?;
    let mut message = format!(
        "Updated {} from {}.",
        super::price_files::counted(changed, "price", "prices"),
        file.name()
    );
    if !unknown.is_empty() {
        message.push_str(&format!(" No product has SKU {}.", unknown.join(", ")));
    }
    if !list.unreadable.is_empty() {
        message.push_str(&format!(
            " {} couldn't be read.",
            super::price_files::counted(list.unreadable.len() as u64, "line", "lines")
        ));
    }
    Ok(ActionResponse::message(message))
}

/// Lists the products on sale that are running low, lowest stock first, as a table whose rows
/// link to the products the viewer may open.
#[backroom::action(read_only, roles("admin", "ops"), standalone(Product), button = "Check stock")]
pub async fn stock_check() -> backroom::Result<ActionResponse> {
    // Not one in the trash: the restock view leaves it out too, and its row would have no name.
    let running_low =
        || Product::query().filter(Product::active.eq(true) & Product::stock.lt(10) & Product::deleted_at.is_null());
    let count = running_low().count().await?;
    let low = running_low().order_by(Product::stock).limit(20).get().await?;
    let table = TableData::new()
        .record("Product", "products")
        .number("In stock", Format::number())
        .rows(low.iter().map(|product| cells![product.id, product.stock]))
        .empty_text("Nothing is running low.");
    let message = if count > low.len() as u64 {
        format!("{count} products are running low; the {} lowest are listed.", low.len())
    } else {
        format!("{count} products are running low.")
    };
    Ok(ActionResponse::message(message).view(table))
}

// --- Record widgets and record links ----------------------------------------------------

/// This product's orders, counting only those the viewer may list.
#[backroom::widget(
    record(Product::id),
    id = "orders",
    roles("admin", "ops"),
    reads(Order::product_id),
    size(1, 1)
)]
pub async fn product_orders(
    ctx: &AdminContext,
    product: Picked<'_, Product>,
    q: WidgetQuery,
) -> backroom::Result<ValueCard> {
    let id = product.get(Product::id).ok_or(BackroomError::NotFound)?;
    let count = q
        .data::<Order>(ctx)
        .count(Some(field(Order::product_id).eq(id)))
        .await?;
    Ok(ValueCard::count(count))
}

/// What this product's orders brought in, refunds left out, counting only orders the viewer may list.
#[backroom::widget(
    record(Product::id),
    id = "revenue",
    roles("admin", "ops"),
    reads(Order::product_id, Order::status, Order::total_cents),
    size(1, 1)
)]
pub async fn product_revenue(
    ctx: &AdminContext,
    product: Picked<'_, Product>,
    q: WidgetQuery,
) -> backroom::Result<ValueCard> {
    let id = product.get(Product::id).ok_or(BackroomError::NotFound)?;
    let revenue = q
        .data::<Order>(ctx)
        .aggregate(
            AggregateOp::Sum,
            Order::total_cents,
            Some(field(Order::product_id).eq(id) & field(Order::status).ne(OrderStatus::Refunded)),
        )
        .await?;
    let label = if ctx.locale() == "ru" {
        "Без возвратов"
    } else {
        "Refunds excluded"
    };
    Ok(ValueCard::new(revenue, Format::currency("EUR").minor_units()).label(label))
}

/// Stock at a glance, for people and the catalog agent.
#[backroom::widget(
    record(Product::stock, Product::active),
    id = "stock",
    roles("admin", "ops", "catalog"),
    size(2, 1)
)]
pub async fn product_stock(
    ctx: &AdminContext,
    product: Picked<'_, Product>,
    _: WidgetQuery,
) -> backroom::Result<KeyValueData> {
    let stock = product.get(Product::stock).unwrap_or_default();
    // Data a widget writes is in the viewer's language (`ctx.locale()`).
    let [in_stock, on_sale, yes, no] = if ctx.locale() == "ru" {
        ["На складе", "В продаже", "Да", "Нет"]
    } else {
        ["In stock", "On sale", "Yes", "No"]
    };
    let selling = if product.get(Product::active).unwrap_or_default() {
        yes
    } else {
        no
    };
    Ok(KeyValueData::new()
        .entry(in_stock, stock, None)
        .entry(on_sale, selling, None))
}

/// The product's page in the shop, when it has one.
fn shop_page(_: &AdminContext, product: Picked<'_, Product>) -> Option<Link> {
    product.get(Product::page_url).flatten().map(Link::external)
}

/// The supplier's other products, as a filtered list.
fn supplier_products(_: &AdminContext, product: Picked<'_, Product>) -> Option<Link> {
    let supplier = product.get(Product::supplier_id).flatten()?;
    Some(Link::list::<Product>(field(Product::supplier_id).eq(supplier)))
}
