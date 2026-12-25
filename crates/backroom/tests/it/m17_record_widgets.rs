//! Record widgets: `#[backroom::widget(record(..))]` on a resource's
//! `o.widget(..)`, discovered through one gate (the source `Get`, roles and agents, readable record
//! columns, and the dashboard rule for `reads`), resolved with a `Picked` of the raw record and the
//! viewer's scoped data reader, on the JSON API, MCP and the manifest.

use crate::common;

use backroom::BackroomResult;
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m17_rw_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub stock: i64,
    pub price_cents: i64,
    pub secret: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::id);
        f.field(Product::name);
        f.field(Product::status);
        f.field(Product::stock);
        f.field(Product::price_cents).currency_minor_units("USD");
        f.field(Product::secret).read_roles(["admin"]);
    }

    fn options(o: &mut Options<Self>) {
        o.widget(sales_count)
            .widget(stock_status)
            .widget(secret_peek)
            .widget(boom)
            .widget(buyers)
            .widget(raw_price);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["ops"], Ops::LIST | Ops::GET, field(Product::status).eq("active"))
            .allow(["catalog", "viewer"], Ops::LIST | Ops::GET)
            .allow(["lister"], Ops::LIST)
    }
}

#[model(table = "m17_rw_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub product_id: i64,
    pub owner: String,
    pub quantity: i64,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::product_id);
        f.field(Order::owner);
        f.field(Order::quantity);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["ops"], Ops::LIST | Ops::GET, field(Order::owner).eq("ops"))
    }
}

/// Orders of this product the viewer may list.
#[backroom::widget(
    record(Product::id),
    roles("admin", "ops"),
    reads(Order::product_id, Order::quantity),
    ranges(Days(30), Days(90)),
    size(2, 1)
)]
pub async fn sales_count(
    ctx: &AdminContext,
    product: Picked<'_, Product>,
    q: WidgetQuery,
) -> BackroomResult<ValueCard> {
    let id = product.get(Product::id).ok_or(BackroomError::NotFound)?;
    let count = q
        .data::<Order>(ctx)
        .count(Some(field(Order::product_id).eq(id)))
        .await?;
    Ok(ValueCard::count(count))
}

/// Stock at a glance.
#[backroom::widget(
    record(Product::stock, Product::status),
    id = "stock",
    roles("admin", "ops", "catalog"),
    size(2, 1)
)]
pub async fn stock_status(
    _: &AdminContext,
    product: Picked<'_, Product>,
    _: WidgetQuery,
) -> BackroomResult<KeyValueData> {
    let stock = product.get(Product::stock).unwrap_or_default();
    let status = product.get(Product::status).unwrap_or_default();
    Ok(KeyValueData::new()
        .entry("In stock", stock, None)
        .entry("Status", status, None))
}

/// Reads a column ops can't read.
#[backroom::widget(record(Product::secret), roles("admin", "ops"))]
pub async fn secret_peek(_: &AdminContext, product: Picked<'_, Product>, _: WidgetQuery) -> BackroomResult<ValueCard> {
    let secret = product.get(Product::secret).unwrap_or_default();
    Ok(ValueCard::count(secret.len() as u64))
}

/// Always fails.
#[backroom::widget(record(Product::id), roles("admin"))]
pub async fn boom(_: &AdminContext, _: Picked<'_, Product>, _: WidgetQuery) -> BackroomResult<ValueCard> {
    Err(BackroomError::Unsupported("boom"))
}

/// Every order of the product, as record cells.
#[backroom::widget(record(Product::id), roles("admin", "catalog"), human_only)]
pub async fn buyers(_: &AdminContext, product: Picked<'_, Product>, _: WidgetQuery) -> BackroomResult<TableData> {
    let id = product.get(Product::id).ok_or(BackroomError::NotFound)?;
    let orders = Order::query()
        .filter(Order::product_id.eq(id))
        .get()
        .await
        .map_err(BackroomError::from)?;
    Ok(TableData::new()
        .record("Order", "orders")
        .rows(orders.iter().map(|order| vec![json!(order.id)])))
}

/// The stored price, as the record holds it.
#[backroom::widget(record(Product::price_cents), id = "price", roles("admin"))]
pub async fn raw_price(_: &AdminContext, product: Picked<'_, Product>, _: WidgetQuery) -> BackroomResult<ValueCard> {
    let raw = product.get(Product::price_cents).unwrap_or_default();
    Ok(ValueCard::count(u64::try_from(raw).unwrap_or_default()))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m17")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

struct Fixture {
    active: i64,
    inactive: i64,
    trashed: i64,
}

async fn seed(app: &Application) -> Fixture {
    app.scope(async || {
        let product = |name: &'static str, status: &'static str| async move {
            create!(Product {
                name: name,
                status: status,
                stock: 7,
                price_cents: 1299,
                secret: "hush",
                deleted_at: None::<Timestamp>,
            })
            .await
        };
        let active = product("Mug", "active").await?;
        let inactive = product("Old mug", "inactive").await?;
        let trashed = product("Gone", "active").await?;
        laravel::db::table("m17_rw_products")
            .filter(col("id").eq(trashed.id))
            .update(values! { deleted_at: Timestamp::now() })
            .await?;
        for owner in ["ops", "sales", "sales"] {
            create!(Order {
                product_id: active.id,
                owner: owner,
                quantity: 2,
            })
            .await?;
        }
        Ok::<_, laravel::Error>(Fixture {
            active: active.id,
            inactive: inactive.id,
            trashed: trashed.id,
        })
    })
    .await
    .expect("seeded")
}

async fn human(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

fn products(manifest: &Value) -> Value {
    manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "products")
        .cloned()
        .unwrap_or(Value::Null)
}

fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item["id"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The error body without its per-request trace ID.
fn normalized(mut body: Value) -> Value {
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body
}

async fn get(app: &Application, raw: &str, path: String) -> (u16, Value) {
    let reply = app.get(format!("{API}{path}")).token(raw).await;
    (reply.status().as_u16(), reply.json())
}

#[laravel::test(app = app)]
async fn ids_are_hyphenated_and_listed_in_the_manifest_with_their_reads(app: Application) {
    let admin = human(&app, "admin").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&admin).await.json();
    let products = products(&manifest);
    assert_eq!(
        ids(&products["record_widgets"]),
        ["sales-count", "stock", "secret-peek", "boom", "buyers", "price"],
        "{products}"
    );
    assert_eq!(
        products["record_widgets"][0],
        json!({
            "id": "sales-count",
            "title": "Sales count",
            "shape": "value",
            "span": 2,
            "rows": 1,
            "poll": null,
            "ranges": ["30d", "90d"],
            "range": "30d",
        })
    );
    let depends_on = products["depends_on"].as_array().cloned().unwrap_or_default();
    assert!(depends_on.contains(&json!("orders")), "{products}");
}

#[laravel::test(app = app)]
async fn discovery_includes_the_source_get(app: Application) {
    let fixture = seed(&app).await;
    let lister = human(&app, "lister").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&lister).await.json();
    assert_eq!(products(&manifest)["record_widgets"], json!([]), "no Get, no widgets");
    let (status, _) = get(
        &app,
        &lister,
        format!("/resources/products/records/{}/widgets", fixture.active),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = get(
        &app,
        &lister,
        format!("/resources/products/records/{}/widgets/boom", fixture.active),
    )
    .await;
    assert_eq!(status, 404);
}

#[laravel::test(app = app)]
async fn the_aggregate_404_never_tells_a_hidden_record_from_one_without_widgets(app: Application) {
    let fixture = seed(&app).await;
    let ops = human(&app, "ops").await;
    let viewer = human(&app, "viewer").await;
    let (hidden_status, hidden) = get(
        &app,
        &ops,
        format!("/resources/products/records/{}/widgets", fixture.inactive),
    )
    .await;
    let (none_status, none) = get(
        &app,
        &viewer,
        format!("/resources/products/records/{}/widgets", fixture.active),
    )
    .await;
    let (missing_status, missing) = get(&app, &ops, "/resources/products/records/999999/widgets".to_owned()).await;
    assert_eq!((hidden_status, none_status, missing_status), (404, 404, 404));
    assert_eq!(normalized(hidden.clone()), normalized(none), "same body");
    assert_eq!(normalized(hidden), normalized(missing), "same body");
}

#[laravel::test(app = app)]
async fn the_gate_applies_roles_columns_scope_and_trash(app: Application) {
    let fixture = seed(&app).await;
    let ops = human(&app, "ops").await;
    let admin = human(&app, "admin").await;
    let manifest: Value = app.get(format!("{API}/schema")).token(&ops).await.json();
    assert_eq!(
        ids(&products(&manifest)["record_widgets"]),
        ["sales-count", "stock"],
        "no unreadable record column, no foreign role"
    );
    let (status, body) = get(
        &app,
        &ops,
        format!("/resources/products/records/{}/widgets", fixture.active),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(ids(&body["data"]), ["sales-count", "stock"]);
    for widget in ["secret-peek", "boom"] {
        let (status, _) = get(
            &app,
            &ops,
            format!("/resources/products/records/{}/widgets/{widget}", fixture.active),
        )
        .await;
        assert_eq!(status, 404, "{widget}");
    }
    let (status, _) = get(
        &app,
        &ops,
        format!("/resources/products/records/{}/widgets/stock", fixture.inactive),
    )
    .await;
    assert_eq!(status, 404, "outside ops' scope");
    let (status, _) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets", fixture.trashed),
    )
    .await;
    assert_eq!(status, 404, "trashed records have no widgets");
    let (status, _) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/stock", fixture.trashed),
    )
    .await;
    assert_eq!(status, 404, "trashed records have no widgets");
}

#[laravel::test(app = app)]
async fn picked_holds_the_stored_values_and_the_reader_is_the_viewers(app: Application) {
    let fixture = seed(&app).await;
    let admin = human(&app, "admin").await;
    let ops = human(&app, "ops").await;
    let (status, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/price", fixture.active),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["data"]["value"], json!(1299), "{body}");
    let (_, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/stock", fixture.active),
    )
    .await;
    assert_eq!(body["data"]["data"]["entries"][0]["value"], json!(7), "{body}");
    let (_, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/sales-count", fixture.active),
    )
    .await;
    assert_eq!(
        body["data"]["data"]["value"],
        json!(3),
        "admin lists every order: {body}"
    );
    assert_eq!(body["data"]["range"], json!("30d"));
    let (_, body) = get(
        &app,
        &ops,
        format!("/resources/products/records/{}/widgets/sales-count", fixture.active),
    )
    .await;
    assert_eq!(
        body["data"]["data"]["value"],
        json!(1),
        "ops lists its own orders: {body}"
    );
    let (status, body) = get(
        &app,
        &ops,
        format!(
            "/resources/products/records/{}/widgets/sales-count?range=90d",
            fixture.active
        ),
    )
    .await;
    assert_eq!((status, body["data"]["range"].clone()), (200, json!("90d")));
    let (status, _) = get(
        &app,
        &ops,
        format!(
            "/resources/products/records/{}/widgets/sales-count?range=7d",
            fixture.active
        ),
    )
    .await;
    assert_eq!(status, 422, "a range the widget doesn't offer");
}

#[laravel::test(app = app)]
async fn record_cells_the_viewer_cant_read_are_null(app: Application) {
    let fixture = seed(&app).await;
    let admin = human(&app, "admin").await;
    let catalog = human(&app, "catalog").await;
    let (_, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/buyers", fixture.active),
    )
    .await;
    let rows = body["data"]["data"]["rows"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 3, "{body}");
    assert!(rows.iter().all(|row| !row[0].is_null()), "{body}");
    let (status, body) = get(
        &app,
        &catalog,
        format!("/resources/products/records/{}/widgets/buyers", fixture.active),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let rows = body["data"]["data"]["rows"].as_array().cloned().unwrap_or_default();
    assert!(
        rows.iter().all(|row| row[0].is_null()),
        "orders are unreadable to catalog: {body}"
    );
}

#[laravel::test(app = app)]
async fn a_failure_in_resolve_is_the_items_envelope_error(app: Application) {
    let fixture = seed(&app).await;
    let admin = human(&app, "admin").await;
    let (status, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets/boom", fixture.active),
    )
    .await;
    assert_ne!(status, 200, "{body}");
    assert_eq!(body["data"]["id"], "boom", "{body}");
    assert!(body["data"]["error"]["code"].is_string(), "{body}");
    let (status, body) = get(
        &app,
        &admin,
        format!("/resources/products/records/{}/widgets", fixture.active),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let failed = body["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == "boom"))
        .cloned()
        .unwrap_or(Value::Null);
    assert!(failed["error"]["code"].is_string(), "{body}");
    let stock = body["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == "stock"))
        .cloned()
        .unwrap_or(Value::Null);
    assert!(stock["data"].is_object(), "the other items resolve: {body}");
}

#[laravel::test(app = app)]
async fn mcp_matches_the_api_without_actors(app: Application) {
    let fixture = seed(&app).await;
    let bot = common::token(&app, "agent:catalog", ActorKind::Agent, &["catalog"]).await;
    let lister = common::token(&app, "agent:lister", ActorKind::Agent, &["lister"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    assert!(
        tools.iter().any(|tool| tool["name"] == "products_widgets"),
        "listed to an actor who discovers one"
    );
    let tools = common::mcp_tools(&app, &lister).await;
    assert!(
        !tools.iter().any(|tool| tool["name"] == "products_widgets"),
        "not listed without the source Get"
    );
    let result = common::mcp_call(
        &app,
        &bot,
        "products_widgets",
        json!({ "id": fixture.active.to_string() }),
    )
    .await;
    let items = &result["items"];
    assert_eq!(ids(items), ["stock"], "the agent sees no human-only widget: {result}");
    assert!(items[0].get("actors").is_none_or(Value::is_null), "{result}");
    let api: Value = app
        .get(format!(
            "{API}/resources/products/records/{}/widgets/stock",
            fixture.active
        ))
        .token(&bot)
        .await
        .json();
    assert_eq!(items[0]["data"], api["data"]["data"], "the same data");
    let result = common::mcp_call(
        &app,
        &bot,
        "products_widgets",
        json!({ "id": fixture.inactive.to_string(), "names": ["nope"] }),
    )
    .await;
    assert_eq!(result["error"]["code"], "not_found", "{result}");
}

#[laravel::test(app = app)]
async fn inspect_lists_the_record_widgets_per_actor(app: Application) {
    let ops = backroom::inspect::parse_actor("human:ops").expect("an actor");
    let report = app
        .scope(async move || {
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await?
                .default_panel()
                .clone();
            backroom::inspect::inspect(&runtime, "products", ops)
                .await
                .map_err(|error| laravel::Error::msg(error.to_string()))
        })
        .await
        .expect("inspected");
    let lines = report["record_widgets"].as_array().cloned().unwrap_or_default();
    let shown: Vec<&str> = lines
        .iter()
        .filter(|line| line["discoverable"] == true)
        .filter_map(|line| line["id"].as_str())
        .collect();
    assert_eq!(shown, ["sales-count", "stock"], "{report}");
    assert_eq!(lines[0]["reads"], json!(["Order(product_id, quantity)"]));
    let text = backroom::inspect::render(&report);
    assert!(
        text.contains("Record widgets") && text.contains("secret-peek") && text.contains("hidden"),
        "{text}"
    );
}
