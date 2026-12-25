//! The demo's data presentation: the orders report (a table with totals, its own chart, sorting
//! and CSV) over REST and MCP, and the Operations page's tabs, page-owned actions (one-click
//! `check_links`, the inline `approve_all` / `hold_all` pair) and its badge of unpaid orders.

use app::models::{Order, OrderStatus};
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

async fn get(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

/// A JSON integer or an exact digit string as an `i64`.
fn int(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        .unwrap_or_else(|| panic!("not a whole number: {value}"))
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

async fn unpaid(app: &Application) -> u64 {
    app.scope(async || {
        Order::query()
            .filter(Order::status.eq(OrderStatus::Pending) & Order::deleted_at.is_null())
            .count()
            .await
    })
    .await
    .expect("count")
}

#[laravel::test(app = seeded)]
async fn the_orders_report_is_a_table_with_totals_its_own_chart_and_csv(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let path = "/pages/operations/items/orders-report";
    let response = app.get(format!("{API}{path}")).token(&admin).await;
    response.assert_ok();
    let etag = response.header("etag").expect("an item's ETag").to_owned();
    let item = response.json()["data"].clone();
    let table = &item["data"];
    assert_eq!(table["kind"], "table", "{item}");
    let keys: Vec<&str> = table["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .filter_map(|column| column["key"].as_str())
        .collect();
    assert_eq!(keys, ["day", "revenue", "orders", "units", "receipts"]);
    assert_eq!(table["columns"][3]["cell"]["format"]["type"], "number");
    assert_eq!(table["columns"][4]["cell"]["format"]["type"], "bytes");
    assert_eq!(
        table["chart"],
        json!({ "kind": "bars", "x": "day", "series": ["revenue"], "right_y": "orders", "stacked": false, "picker": ["revenue", "units"] })
    );
    assert_eq!(table["sortable"], true);
    assert_eq!(table["export_csv"], true);
    let rows = table["rows"].as_array().expect("rows");
    assert!(!rows.is_empty() && rows.len() <= 90, "{} rows", rows.len());
    let totals = table["totals"].as_array().expect("totals");
    assert_eq!(totals[0], Value::Null);
    let revenue: i64 = rows.iter().map(|row| int(&row[1])).sum();
    let orders: i64 = rows.iter().map(|row| int(&row[2])).sum();
    assert_eq!(int(&totals[1]), revenue, "the revenue total is the rows' sum");
    assert_eq!(int(&totals[2]), orders);
    assert_eq!(int(&totals[4]), orders * 48 * 1024);

    // The same caller and query, unchanged: `304` with no body.
    let again = app
        .get(format!("{API}{path}"))
        .token(&admin)
        .header("if-none-match", &etag)
        .await;
    assert_eq!(again.status(), 304);

    // The same rows as CSV, a header line first and the totals line last.
    let csv = app.get(format!("{API}{path}?format=csv")).token(&admin).await;
    csv.assert_ok();
    assert!(
        csv.header("content-type")
            .is_some_and(|kind| kind.starts_with("text/csv"))
    );
    assert!(
        csv.header("content-disposition")
            .is_some_and(|disposition| disposition.contains("orders-report.csv"))
    );
    let text = csv.text();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Day,Revenue,Orders,Units,Receipts");
    assert_eq!(lines.len(), rows.len() + 2, "header, rows, totals");
    assert!(lines.last().is_some_and(|line| line.starts_with(',')), "{text}");

    // MCP: `pages_get` returns every item, whatever its tab.
    let helper = mint(&app, Token::delegated(1, "helper").role("admin")).await;
    let page = mcp(&app, &helper, "pages_get", json!({ "id": "operations" })).await;
    let ids: Vec<&str> = page["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(ids.contains(&"orders-report"), "{ids:?}");
    // It reads nothing it declares, so it's for people.
    assert!(!ids.contains(&"build-info"), "{ids:?}");
    let report = page["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == "orders-report"))
        .expect("the report");
    assert_eq!(report["data"]["totals"], table["totals"]);
}

#[laravel::test(app = seeded)]
async fn the_operations_page_has_tabs_page_actions_and_a_badge(app: Application) {
    let admin = mint(&app, Token::human(1).role("admin")).await;
    let schema = get(&app, &admin, "/schema").await;
    let page = schema["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == "operations"))
        .expect("the operations page");
    assert_eq!(page["badge"], true);
    let tabs: Vec<&str> = page["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .filter_map(|tab| tab["id"].as_str())
        .collect();
    // The prices tab holds the inline file check and import.
    assert_eq!(tabs, ["orders", "prices", "system"]);
    let inline = &page["tabs"][0]["sections"][1];
    assert_eq!(inline["kind"], "actions", "{inline}");
    assert_eq!(inline["id"], "order-actions");
    assert_eq!(inline["inline"], true);
    let names: Vec<&str> = inline["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    assert_eq!(names, ["approve_all", "hold_all"]);
    let header: Vec<(&str, &str)> = page["actions"]
        .as_array()
        .expect("header actions")
        .iter()
        .map(|entry| {
            (
                entry["resource"].as_str().unwrap_or_default(),
                entry["action"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        header,
        [
            ("orders", "@import_check"),
            ("page.operations", "check_links"),
            ("page.operations", "export_spreadsheet")
        ]
    );
    let check = &page["actions"][1]["schema"];
    assert_eq!(check["side_effect"], "read_only", "one click in the SPA: {check}");

    // The badge counts the unpaid orders.
    let waiting = unpaid(&app).await;
    assert!(waiting > 0, "the seed has unpaid orders");
    let badges = get(&app, &admin, "/badges").await;
    assert_eq!(badges["pages"]["operations"]["count"], waiting, "{badges}");

    // The system tab's build card carries its configuration as code.
    let build = get(&app, &admin, "/pages/operations/items/build-info").await;
    let entries = build["data"]["data"]["entries"].as_array().expect("entries").clone();
    assert!(
        entries
            .iter()
            .any(|entry| entry["code"] == true && entry["label"] == "Configuration"),
        "{build}"
    );

    // The page's own actions run as `page.operations`, over REST and MCP.
    let ran = app
        .post(format!("{API}/resources/page.operations/actions/check_links"))
        .token(&admin)
        .json(json!({ "input": {} }))
        .await;
    ran.assert_ok();
    assert!(
        ran.json()["message"]
            .as_str()
            .is_some_and(|text| text.starts_with("Checked ")),
        "{}",
        ran.json()
    );
    let helper = mint(&app, Token::delegated(1, "helper").role("admin")).await;
    let over_mcp = mcp(&app, &helper, "page_operations_action_check_links", json!({})).await;
    assert_eq!(over_mcp["status"], "completed", "{over_mcp}");

    let held = app
        .post(format!("{API}/resources/page.operations/actions/hold_all"))
        .token(&admin)
        .json(json!({ "input": { "note": "stock count" } }))
        .await;
    held.assert_status(202);
    assert_eq!(held.json()["status"], "pending_approval", "an admin approves a hold");
    let approved = app
        .post(format!("{API}/resources/page.operations/actions/approve_all"))
        .token(&admin)
        .json(json!({ "input": { "note": "bank import" } }))
        .await;
    approved.assert_ok();
    assert_eq!(
        approved.json()["message"],
        format!("Marked {waiting} orders paid (bank import).")
    );
    assert_eq!(unpaid(&app).await, 0);
    let badges = get(&app, &admin, "/badges").await;
    assert_eq!(badges["pages"].get("operations"), None, "no badge at zero: {badges}");
}
