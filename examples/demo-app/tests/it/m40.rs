//! The demo's Explore: an admin groups the seeded orders over REST (the bench's two requests
//! included), and an agent's `orders_aggregate` counts only the rows its scope lists. Orders are
//! the one resource that lets agents explore.

use app::models::{Order, OrderStatus, User};
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn admin(app: &Application) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    mint(app, Token::human(id).role("admin")).await
}

/// The live orders, all of them or those in `status`.
async fn live_orders(app: &Application, status: Option<OrderStatus>) -> u64 {
    app.scope(async move || {
        let live = Order::deleted_at.is_null();
        let filter = match status {
            Some(status) => live & Order::status.eq(status),
            None => live,
        };
        Order::query().filter(filter).count().await
    })
    .await
    .expect("count") as u64
}

fn total(item: &Value) -> u64 {
    item["data"]["total"]
        .as_u64()
        .unwrap_or_else(|| panic!("a total: {item}"))
}

#[laravel::test(app = seeded)]
async fn an_admin_counts_the_orders_by_status_and_the_bench_requests_answer(app: Application) {
    let admin = admin(&app).await;
    let response = app
        .get(format!(
            "{API}/resources/orders/aggregate?measure=count&by=status&range=all"
        ))
        .token(&admin)
        .await;
    response.assert_ok();
    let item = response.json()["data"].clone();
    assert_eq!(item["id"], "aggregate:orders", "{item}");
    assert_eq!(total(&item), live_orders(&app, None).await, "{item}");

    for path in [
        "/resources/orders/aggregate?measure=count&by=placed_on:week&by=status&range=90d",
        "/resources/orders/aggregate?measure=sum:total_cents&over=placed_on&range=90d",
    ] {
        let response = app.get(format!("{API}{path}")).token(&admin).await;
        response.assert_ok();
        assert_eq!(response.json()["data"]["id"], "aggregate:orders", "{path}");
    }
}

#[laravel::test(app = seeded)]
async fn an_agent_explores_only_orders_and_only_its_rows(app: Application) {
    let cleanup = mint(&app, Token::agent("cleanup-bot").role("cleanup")).await;
    let listed = app
        .post("/api/admin/mcp")
        .token(&cleanup)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    let tools: Vec<String> = listed.json()["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .filter(|name| name.ends_with("_aggregate"))
        .collect();
    assert_eq!(tools, ["orders_aggregate"]);

    // The cleanup role lists pending orders only, and so counts only them.
    let response = app
        .post("/api/admin/mcp")
        .token(&cleanup)
        .json(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "orders_aggregate",
            "arguments": { "measure": "count", "by": ["status"], "range": "all" }
        }}))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    assert_eq!(result["isError"], false, "{result}");
    let item = &result["structuredContent"]["items"][0];
    let pending = live_orders(&app, Some(OrderStatus::Pending)).await;
    assert!(
        pending > 0 && pending < live_orders(&app, None).await,
        "the seed has pending and other orders"
    );
    assert_eq!(total(item), pending, "{item}");
}

/// A Russian viewer's card title is in Russian: backroom's words and the fields' and resource's
/// labels from the catalog.
#[laravel::test(app = seeded)]
async fn a_russian_viewer_reads_the_title_in_russian(app: Application) {
    let user = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin");
    for query in [
        "measure=count&by=status&range=all",
        "measure=count&by=placed_on:week&by=status&range=90d",
        "measure=sum:total_cents&by=placed_on:month&range=90d",
    ] {
        let response = app
            .get(format!("/admin/api/v2/resources/orders/aggregate?{query}"))
            .acting_as(&user)
            .header("accept", "application/json")
            .header("accept-language", "ru")
            .await;
        response.assert_ok();
        let title = response.json()["data"]["title"].as_str().unwrap_or_default().to_owned();
        assert!(!title.is_empty(), "{query}");
        assert!(!title.chars().any(|c| c.is_ascii_alphabetic()), "{query}: {title}");
    }
}
