//! The demo's display elements: `shipment_progress`, a computed timeline drawn by `demo-shipment`,
//! and `tracking_number` drawn by `demo-tracking`. The value's shape for each status, who reads it
//! (staff in lists, records and CSV; agents over MCP; `pricing` in its lists), and the manifest's
//! hints.

use app::models::{Order, OrderStatus, User};
use backroom::security::tokens::{self, MintRequest};
use backroom::{ActorKind, Token};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

/// A token for the seeded ops person (Otto), with the `ops` role.
async fn ops(app: &Application) -> String {
    let otto = app
        .scope(async || User::query().filter(User::email.eq("ops@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded ops person");
    let id = otto.id;
    app.scope(async move || backroom::panel().await?.mint(Token::human(id).role("ops")).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn agent(app: &Application, actor_id: &str, roles: &[&str]) -> String {
    let request = MintRequest::new(actor_id, ActorKind::Agent)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    app.scope(async move || tokens::mint_trusted("console", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

async fn mcp(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"]["structuredContent"].clone()
}

/// Sets four orders to each status, the shipped one with a tracking number and the paid one
/// without; returns their keys in that order. The orders are live ones, picked by number: the seed
/// trashes two orders, which ops can't open, and an unordered pick on MySQL follows the random
/// UUID keys, so it sometimes took a trashed one.
async fn one_of_each(app: &Application) -> Vec<String> {
    app.scope(async || {
        let orders = Order::query()
            .filter(Order::deleted_at.is_null())
            .order_by(Order::number)
            .limit(4)
            .get()
            .await?;
        let mut ids = Vec::new();
        for (order, (status, tracking)) in orders.iter().zip([
            (OrderStatus::Pending, None),
            (OrderStatus::Paid, None),
            (OrderStatus::Shipped, Some("TRK-0001".to_owned())),
            (OrderStatus::Refunded, Some("TRK-0002".to_owned())),
        ]) {
            Order::query()
                .filter(Order::id.eq(order.id))
                .update()
                .status(status)
                .tracking_number(tracking)
                .await?;
            ids.push(order.id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("orders updated")
}

#[laravel::test(app = seeded)]
async fn shipment_progress_has_its_shape_for_each_status(app: Application) {
    let ids = one_of_each(&app).await;
    let ops = ops(&app).await;
    let expected = [
        ("placed", Value::Null),
        ("paid", Value::Null),
        ("shipped", json!("TRK-0001")),
        ("refunded", json!("TRK-0002")),
    ];
    for (id, (stage, tracking)) in ids.iter().zip(expected) {
        let record = get(&app, &ops, &format!("/resources/orders/records/{id}")).await;
        let data = &record["data"];
        assert_eq!(
            data["shipment_progress"],
            json!({ "stage": stage, "placed_on": data["placed_on"], "tracking": tracking }),
            "{id}: {data}"
        );
    }
}

#[laravel::test(app = seeded)]
async fn staff_agents_and_pricing_read_shipment_progress(app: Application) {
    let ids = one_of_each(&app).await;
    let ops = ops(&app).await;

    // As ops: the list keeps the value with only the number asked beside it (its sources are
    // read from the state row), the record has it, and so does the CSV.
    let list = get(
        &app,
        &ops,
        "/resources/orders?fields=number,shipment_progress&per_page=100",
    )
    .await;
    let rows = list["data"].as_array().expect("rows");
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|row| row["shipment_progress"]["stage"].is_string()),
        "{list}"
    );
    assert!(
        rows.iter().all(|row| row.get("status").is_none()),
        "only what was asked: {list}"
    );
    let record = get(&app, &ops, &format!("/resources/orders/records/{}", ids[2])).await;
    assert_eq!(record["data"]["shipment_progress"]["stage"], "shipped");
    let csv = app
        .get(format!("{API}/resources/orders/export?format=csv"))
        .token(&ops)
        .await;
    csv.assert_ok();
    let csv = csv.text();
    let header: Vec<&str> = csv.lines().next().unwrap_or_default().split(',').collect();
    assert!(header.contains(&"shipment_progress"), "{csv}");

    // An agent, over MCP: the list and one order.
    let bot = agent(&app, "agent:m51-bot", &["ops"]).await;
    let listed = mcp(&app, &bot, "orders_list", json!({ "per_page": 100 })).await;
    let listed = listed["data"].as_array().expect("rows");
    // The four updated orders needn't be on the list's first page (its order is the database's).
    assert!(
        !listed.is_empty() && listed.iter().all(|row| row["shipment_progress"]["stage"].is_string()),
        "{listed:?}"
    );
    let one = mcp(&app, &bot, "orders_get", json!({ "id": ids[2] })).await;
    assert_eq!(one["data"]["shipment_progress"]["tracking"], "TRK-0001", "{one}");
    let refunded = mcp(&app, &bot, "orders_get", json!({ "id": ids[3] })).await;
    assert_eq!(refunded["data"]["shipment_progress"]["stage"], "refunded", "{refunded}");

    // `pricing` (the pricing bot's role) lists orders: the manifest and the list carry it.
    let pricing = agent(&app, "agent:m51-pricing", &["pricing"]).await;
    let schema = get(&app, &pricing, "/schema").await;
    let orders = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("orders");
    assert!(
        orders["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .any(|field| field["x-admin"]["name"] == "shipment_progress")
    );
    let list = get(&app, &pricing, "/resources/orders?fields=number,shipment_progress").await;
    assert!(
        list["data"]
            .as_array()
            .expect("rows")
            .iter()
            .all(|row| row["shipment_progress"]["stage"].is_string()),
        "{list}"
    );
}

#[laravel::test(app = seeded)]
async fn the_manifest_carries_both_display_elements(app: Application) {
    let ops = ops(&app).await;
    let schema = get(&app, &ops, "/schema").await;
    let orders = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("orders");
    let field = |name: &str| {
        orders["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .cloned()
            .expect(name)
    };
    assert_eq!(
        field("shipment_progress")["x-admin"]["display_element"],
        json!({ "tag": "demo-shipment", "min_width": 5.5, "grow": 0.1 })
    );
    assert_eq!(
        field("tracking_number")["x-admin"]["display_element"],
        json!({ "tag": "demo-tracking" })
    );
    // An index column: named in the explicit list, before the customer's domain (which steps
    // aside first on a narrow list).
    let columns: Vec<&str> = orders["list_columns"]
        .as_array()
        .expect("list columns")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let at = columns
        .iter()
        .position(|name| *name == "shipment_progress")
        .expect("listed");
    assert_eq!(columns[at + 1], "customer_domain");
    // The extension declares both tags.
    let otto = app
        .scope(async || User::query().filter(User::email.eq("ops@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded ops person");
    let shell = app.get("/admin").acting_as(&otto).await;
    shell.assert_ok();
    let bootstrap = shell.text();
    for tag in ["demo-shipment", "demo-tracking"] {
        assert!(bootstrap.contains(&format!("\"{tag}\"")), "{tag} declared");
    }
}
