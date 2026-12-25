//! The demo's order lines: every seeded order has one line of its product, the order's record
//! carries its lines, a write with lines totals them (a new line takes its product's price), a
//! quantity edit on an order with lines leaves its total alone, removing every line brings back
//! the product's price times the quantity, and lines are written only through their order.

use app::models::{Order, OrderStatus, Product, User};
use backroom::{AccessMode, Token};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

/// A token for the seeded admin's own agent: MCP takes agents only.
async fn admin(app: &Application) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    app.scope(async move || {
        backroom::panel()
            .await?
            .mint(Token::delegated(id, "helper").role("admin").mode(AccessMode::Full))
            .await
    })
    .await
    .expect("token minted")
    .secret
    .expose()
    .to_owned()
}

async fn rpc(app: &Application, raw: &str, method: &str, params: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()
}

/// The first paid order (by number), live.
async fn paid_order(app: &Application) -> Order {
    app.scope(async || {
        Order::query()
            .filter(Order::status.eq(OrderStatus::Paid) & Order::deleted_at.is_null())
            .order_by(Order::number)
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("a paid order")
}

/// The price of `product` in cents.
async fn unit_cents(app: &Application, product: i64) -> i64 {
    let product = app
        .scope(async move || Product::find(product).await)
        .await
        .expect("query")
        .expect("the product");
    (product.price * Decimal::from(100)).round(0).to_i64().expect("cents")
}

async fn stored(app: &Application, order: &Order) -> Order {
    let id = order.id;
    app.scope(async move || Order::find(id).await)
        .await
        .expect("query")
        .expect("the order")
}

#[laravel::test(app = seeded)]
async fn an_orders_lines_edit_with_it_and_its_total_is_their_sum(app: Application) {
    let admin = admin(&app).await;
    let order = app
        .scope(async || {
            Order::query()
                .filter(Order::status.eq(OrderStatus::Paid) & Order::deleted_at.is_null())
                .order_by(Order::number)
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("a paid order");
    let read = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .await;
    read.assert_ok();
    let set = read.json()["inline"]["lines"].clone();
    let rows = set["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "one seeded line: {set}");
    let line = &rows[0];
    assert_eq!(line["product_id"], json!(order.product_id));
    assert_eq!(line["quantity"], json!(order.quantity));
    let first_unit = line["unit_price_cents"].as_i64().expect("a unit price");
    assert_eq!(first_unit * i64::from(order.quantity), order.total_cents);

    // Another product's line, priced by its product, and the first line's quantity changed.
    let other = order.product_id;
    let product = app
        .scope(async move || {
            Product::query()
                .filter(Product::active.eq(true) & Product::id.ne(other))
                .order_by(Product::id)
                .first()
                .await
        })
        .await
        .expect("query")
        .expect("another product");
    let second_unit = (product.price.clone() * Decimal::from(100))
        .round(0)
        .to_i64()
        .expect("cents");
    let written = app
        .patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "lines": {
            "rows": [{ "id": line["id"], "quantity": 2 }, { "product_id": product.id, "quantity": 3 }],
            "version": set["version"],
        } }))
        .await;
    written.assert_ok();
    let reply: Value = written.json();
    let lines = reply["inline"]["lines"]["rows"].as_array().expect("the reply's rows");
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[1]["unit_price_cents"],
        json!(second_unit),
        "a new line takes its product's price"
    );
    let total = 2 * first_unit + 3 * second_unit;
    assert_eq!(stored(&app, &order).await.total_cents, total, "the lines' sum");

    // The order's own quantity no longer decides the total of an order with lines.
    app.patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "quantity": 7 }))
        .await
        .assert_ok();
    assert_eq!(stored(&app, &order).await.total_cents, total);
}

#[laravel::test(app = seeded)]
async fn removing_every_line_totals_the_product_again(app: Application) {
    let admin = admin(&app).await;
    let order = paid_order(&app).await;
    let read = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .await;
    read.assert_ok();
    let version = read.json()["inline"]["lines"]["version"].clone();
    // A two-line order first, so its total isn't the product's price times the quantity.
    let line = read.json()["inline"]["lines"]["rows"][0]["id"].clone();
    app.patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "lines": { "rows": [{ "id": line, "quantity": 5 }], "version": version } }))
        .await
        .assert_ok();
    let version = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .await
        .json()["inline"]["lines"]["version"]
        .clone();
    let emptied = app
        .patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "lines": { "rows": [], "version": version } }))
        .await;
    emptied.assert_ok();
    assert_eq!(emptied.json()["inline"]["lines"]["rows"], json!([]));
    let expected = unit_cents(&app, order.product_id).await * i64::from(order.quantity);
    assert_eq!(stored(&app, &order).await.total_cents, expected);
}

#[laravel::test(app = seeded)]
async fn lines_are_written_through_their_order_only(app: Application) {
    let admin = admin(&app).await;
    let order = paid_order(&app).await;
    let read = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .await;
    read.assert_ok();
    let set = read.json()["inline"]["lines"].clone();
    let line = set["rows"][0]["id"].clone();
    // Directly: the line reads, but neither changes nor is added.
    app.get(format!("{API}/resources/order-lines/records/{}", line))
        .token(&admin)
        .await
        .assert_ok();
    app.patch(format!("{API}/resources/order-lines/records/{}", line))
        .token(&admin)
        .json(json!({ "quantity": 4 }))
        .await
        .assert_status(403);
    app.post(format!("{API}/resources/order-lines"))
        .token(&admin)
        .json(json!({ "order_id": order.id, "product_id": order.product_id, "quantity": 1 }))
        .await
        .assert_status(403);
    app.delete(format!("{API}/resources/order-lines/records/{}", line))
        .token(&admin)
        .await
        .assert_status(403);
    // Over MCP the line tools only read.
    let tools = rpc(&app, &admin, "tools/list", json!({})).await;
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .filter(|name| name.starts_with("order-lines_"))
        .collect();
    assert!(names.contains(&"order-lines_get"), "{names:?}");
    for write in ["order-lines_create", "order-lines_update", "order-lines_delete"] {
        assert!(!names.contains(&write), "{write}: {names:?}");
    }
    let called = rpc(
        &app,
        &admin,
        "tools/call",
        json!({ "name": "order-lines_update", "arguments": { "id": line, "quantity": 4 } }),
    )
    .await;
    assert!(
        called.get("error").is_some() || called["result"]["isError"] == true,
        "{called}"
    );
    // Through the order, over HTTP and MCP.
    app.patch(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .json(json!({ "lines": { "rows": [{ "id": line, "quantity": 4 }], "version": set["version"] } }))
        .await
        .assert_ok();
    let version = app
        .get(format!("{API}/resources/orders/records/{}", order.id))
        .token(&admin)
        .await
        .json()["inline"]["lines"]["version"]
        .clone();
    let called = rpc(
        &app,
        &admin,
        "tools/call",
        json!({ "name": "orders_update", "arguments": {
            "id": order.id,
            "lines": { "rows": [{ "id": line, "quantity": 6 }], "version": version },
        } }),
    )
    .await;
    assert_ne!(called["result"]["isError"], true, "{called}");
    let unit = unit_cents(&app, order.product_id).await;
    assert_eq!(stored(&app, &order).await.total_cents, 6 * unit);
}
