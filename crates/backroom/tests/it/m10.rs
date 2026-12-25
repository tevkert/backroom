//! Action targets, presentation, responses, `can_run`; metrics; the governance row.

use crate::common;

use std::cell::Cell;

use crate::common::{count, token};
use backroom::prelude::*;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub label: String,
    pub status: String,
    pub total: Decimal,
    pub quantity: Option<i64>,
    pub rating: Option<f64>,
    pub placed_on: civil::Date,
    pub shipped_at: Option<civil::DateTime>,
    pub secret_note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::label);
        f.field(Order::status).filterable(true);
        f.field(Order::secret_note).read_roles(["admin"]).human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk", "approver"], Ops::READ | Ops::ACTIONS)
            .allow(["scoped"], Ops::READ)
            .scope(["scoped"], Ops::ACTIONS, field(Order::status).ne("closed"))
            .scope(["near"], Ops::READ, field(Order::status).eq("open"))
            .allow(["near"], Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![
            ship,
            inspect_one,
            sync,
            bad_link,
            bad_visit,
            escalate,
            secret_check,
            point,
            point_gated,
            bad_gated,
            reindex
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Orders").on_dashboard(),
            Metric::count("Recent orders")
                .over(Order::created_at)
                .ranges([Range::Days(7), Range::Mtd, Range::Today]),
            Metric::sum("Revenue", Order::total).over(Order::placed_on),
            Metric::avg("Rating", Order::rating),
            Metric::min("Smallest", Order::quantity),
            Metric::max("Largest", Order::quantity),
            Metric::count("Secret").filter(field(Order::secret_note).is_not_null()),
            Metric::trend("Placed", Order::placed_on).ranges([Range::Days(14)]),
            Metric::trend("Placed weekly", Order::placed_on)
                .weekly()
                .ranges([Range::Days(28)]),
            Metric::trend("Ratings", Order::created_at)
                .avg_of(Order::rating)
                .monthly()
                .ranges([Range::Ytd]),
            Metric::trend("Shipped", Order::shipped_at),
        ]
    }
}

fn not_shipped(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status").and_then(Value::as_str) == Some("shipped")).then(|| "Already shipped.".to_owned())
}

thread_local! {
    /// Pauses escalations. Each test runs on its own current-thread runtime, so tests running in
    /// parallel never see each other's pause.
    static BLOCKED: Cell<bool> = const { Cell::new(false) };
}

fn gate(_: &AdminContext, _: &Row) -> Option<String> {
    BLOCKED.get().then(|| "Escalations are paused.".to_owned())
}

fn no_secret(_: &AdminContext, row: &Row) -> Option<String> {
    row.get("secret_note")
        .is_some_and(|note| !note.is_null())
        .then(|| "Has a secret.".to_owned())
}

/// Ships the orders.
#[backroom::action(
    mutating,
    roles("admin", "clerk", "scoped", "near"),
    confirm = "Ship these orders?",
    button = "Ship",
    primary,
    can_run(not_shipped, Order::status)
)]
async fn ship(orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    let shipped = Order::query()
        .filter(Order::id.is_in(orders.keys()))
        .update()
        .status("shipped".to_owned())
        .await?;
    Ok(ActionResponse::message(format!("Shipped {shipped}.")).with_data(json!({ "shipped": shipped })))
}

/// Reads one order.
#[backroom::action(read_only, roles("admin", "clerk"), show(row))]
async fn inspect_one(order: One<Order>) -> backroom::Result<Value> {
    Ok(json!({ "id": order.key() }))
}

/// Syncs orders from the shop.
#[backroom::action(read_only, roles("admin", "clerk", "scoped"), standalone(Order))]
async fn sync() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Synced.").download("feed.csv", "/files/feed.csv"))
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct Link {
    /// Where the download points.
    pub url: String,
}

/// Touches the orders, then offers a download.
#[backroom::action(mutating, roles("admin"))]
async fn bad_link(orders: Targets<Order>, input: Link) -> backroom::Result<ActionResponse> {
    Order::query()
        .filter(Order::id.is_in(orders.keys()))
        .update()
        .status("touched".to_owned())
        .await?;
    Ok(ActionResponse::message("Touched.").download("file", input.url))
}

/// Links a resource that doesn't exist.
#[backroom::action(read_only, roles("admin"))]
async fn bad_visit(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Look.").visit("ghosts", 1))
}

/// Rebuilds the order index once an admin agrees.
#[backroom::action(mutating, roles("admin"), approval(by("admin")), standalone(Order))]
async fn reindex() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Reindexed."))
}

/// Escalates the orders.
#[backroom::action(
    mutating,
    roles("admin"),
    approval(by("admin", "approver")),
    can_run(gate, Order::status)
)]
async fn escalate(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Escalated."))
}

/// Checks the orders for secrets.
#[backroom::action(read_only, roles("admin", "clerk"), can_run(no_secret, Order::secret_note))]
async fn secret_check(_orders: Targets<Order>) -> backroom::Result<Value> {
    Ok(json!({ "checked": true }))
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct Pointer {
    /// The order to link.
    pub id: String,
}

/// Links another order.
#[backroom::action(read_only, roles("admin", "near"))]
async fn point(_orders: Targets<Order>, input: Pointer) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("There.").visit("orders", input.id))
}

/// Links another order, after an approval.
#[backroom::action(read_only, roles("admin", "near"), approval(by("admin")))]
async fn point_gated(_orders: Targets<Order>, input: Pointer) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("There.").visit("orders", input.id))
}

/// Offers an unsafe download after an approval.
#[backroom::action(read_only, roles("admin"), approval(by("admin")))]
async fn bad_gated(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Here.").download("file", "//evil.example/x"))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m10")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn human(app: &Application, role: &str) -> String {
    token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

async fn order(app: &Application, admin: &str, label: &str, status: &str, extra: Value) -> i64 {
    let mut body = json!({ "label": label, "status": status, "total": "10.00", "placed_on": "2026-03-30" });
    for (key, value) in extra.as_object().expect("extra") {
        body[key.as_str()] = value.clone();
    }
    let response = app
        .post(format!("{API}/resources/orders"))
        .token(admin)
        .json(body)
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].as_i64().expect("id")
}

async fn run(app: &Application, token: &str, action: &str, targets: Value, input: Value) -> TestResponse {
    app.post(format!("{API}/resources/orders/actions/{action}"))
        .token(token)
        .json(json!({ "target_ids": targets, "input": input }))
        .await
}

async fn status_of(app: &Application, id: i64) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM orders WHERE id = {id} AND status = 'touched'"),
    )
    .await
}

#[laravel::test(app = app)]
async fn targets_follow_the_action_kind(app: Application) {
    let admin = human(&app, "admin").await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let a = order(&app, &admin, "A", "open", json!({})).await;
    let b = order(&app, &admin, "B", "open", json!({})).await;

    run(&app, &admin, "ship", json!([]), json!({})).await.assert_status(422);
    run(&app, &admin, "ship", json!([a.to_string(), a.to_string()]), json!({}))
        .await
        .assert_status(422);
    let many: Vec<String> = (0..101).map(|n| n.to_string()).collect();
    run(&app, &admin, "ship", json!(many), json!({}))
        .await
        .assert_status(422);
    run(
        &app,
        &admin,
        "inspect_one",
        json!([a.to_string(), b.to_string()]),
        json!({}),
    )
    .await
    .assert_status(422);
    let one = run(&app, &admin, "inspect_one", json!([a.to_string()]), json!({})).await;
    one.assert_ok();
    assert_eq!(one.json()["result"]["id"], a);
    run(&app, &admin, "sync", json!([a.to_string()]), json!({}))
        .await
        .assert_status(422);
    let synced = run(&app, &admin, "sync", json!([]), json!({})).await;
    synced.assert_ok();
    assert_eq!(
        synced.json()["download"],
        json!({ "name": "feed.csv", "url": "/files/feed.csv" })
    );

    // A standalone action can't check an action scope, so a scoped actor neither sees nor runs it.
    let scoped = human(&app, "scoped").await;
    run(&app, &scoped, "sync", json!([]), json!({}))
        .await
        .assert_status(403);
    let schema = app.get(format!("{API}/schema")).token(&scoped).await.json();
    let names: Vec<&str> = schema["resources"][0]["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|action| action["name"].as_str())
        .collect();
    assert!(!names.contains(&"sync"), "{names:?}");

    // The manifest describes presentation; MCP follows the kind.
    let admin_schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let action = |name: &str| {
        admin_schema["resources"][0]["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .find(|action| action["name"] == name)
            .cloned()
            .expect("action")
    };
    let shipping = action("ship");
    assert_eq!(shipping["target"], "records");
    assert_eq!(shipping["placement"], json!(["bulk", "row", "detail"]));
    assert_eq!(shipping["confirm_text"], "Ship these orders?");
    assert_eq!(shipping["confirm_button"], "Ship");
    assert_eq!(shipping["primary"], true);
    assert_eq!(action("inspect_one")["placement"], json!(["row"]));
    assert_eq!(action("sync")["target"], "standalone");
    assert_eq!(action("sync")["placement"], json!(["index"]));
    assert_eq!(
        action("escalate")["approval"],
        json!({ "by": ["admin", "approver"], "ttl_seconds": 3600 })
    );

    let tools = common::mcp_tools(&app, &admin_agent).await;
    let schema_of = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .map(|tool| tool["inputSchema"].clone())
            .expect("tool")
    };
    assert!(
        schema_of("orders_action_sync")["properties"]
            .get("target_ids")
            .is_none()
    );
    assert_eq!(
        schema_of("orders_action_inspect_one")["properties"]["target_ids"]["maxItems"],
        1
    );
    assert!(tools.iter().any(|tool| {
        tool["name"] == "orders_action_ship"
            && tool["description"]
                .as_str()
                .is_some_and(|text| text.ends_with("Ship these orders?"))
    }));

    // MCP checks the same target counts and returns the response's fields.
    let mcp = |name: &'static str, arguments: Value| {
        let (app, admin) = (&app, &admin_agent);
        async move { common::mcp_call(app, admin, name, arguments).await }
    };
    let two = mcp(
        "orders_action_inspect_one",
        json!({ "target_ids": [a.to_string(), b.to_string()] }),
    )
    .await;
    assert!(two.to_string().contains("validation"), "{two}");
    let with_targets = mcp("orders_action_sync", json!({ "target_ids": [a.to_string()] })).await;
    assert!(with_targets.to_string().contains("validation"), "{with_targets}");
    for targets in [
        json!([]),
        json!([a.to_string(), a.to_string()]),
        json!((0..101).map(|n| n.to_string()).collect::<Vec<_>>()),
    ] {
        let refused = mcp("orders_action_ship", json!({ "target_ids": targets })).await;
        assert!(refused.to_string().contains("validation"), "{refused}");
    }
    let shipped = mcp("orders_action_ship", json!({ "target_ids": [a.to_string()] })).await;
    assert_eq!(shipped["status"], "completed", "{shipped}");
    assert_eq!(shipped["message"], "Shipped 1.");
    assert_eq!(shipped["tone"], "positive");
    assert_eq!(shipped["visit"], Value::Null);
    assert_eq!(shipped["result"], json!({ "shipped": 1 }));
    let synced = mcp("orders_action_sync", json!({})).await;
    assert_eq!(
        synced["download"],
        json!({ "name": "feed.csv", "url": "/files/feed.csv" }),
        "{synced}"
    );
}

#[laravel::test(app = app)]
async fn responses_are_checked_and_visits_follow_the_viewer(app: Application) {
    let admin = human(&app, "admin").await;
    let open = order(&app, &admin, "Open", "open", json!({})).await;
    let closed = order(&app, &admin, "Closed", "closed", json!({})).await;

    let shipped = run(&app, &admin, "ship", json!([open.to_string()]), json!({})).await;
    shipped.assert_ok();
    let body = shipped.json();
    assert_eq!(
        (&body["status"], &body["message"], &body["tone"], &body["result"]),
        (
            &json!("completed"),
            &json!("Shipped 1."),
            &json!("positive"),
            &json!({ "shipped": 1 })
        )
    );

    for url in [
        "//evil.example/x",
        "/\\evil.example/x",
        "http://evil.example/x",
        "javascript:alert(1)",
        "/a b",
        "/a\u{7}b",
        "https://",
    ] {
        let fresh = order(&app, &admin, "Fresh", "open", json!({})).await;
        let response = run(
            &app,
            &admin,
            "bad_link",
            json!([fresh.to_string()]),
            json!({ "url": url }),
        )
        .await;
        response.assert_status(500);
        assert_eq!(status_of(&app, fresh).await, 0, "{url}: the write rolled back");
    }
    let fine = order(&app, &admin, "Fine", "open", json!({})).await;
    run(
        &app,
        &admin,
        "bad_link",
        json!([fine.to_string()]),
        json!({ "url": "https://files.example/x" }),
    )
    .await
    .assert_ok();
    run(&app, &admin, "bad_visit", json!([fine.to_string()]), json!({}))
        .await
        .assert_status(500);
    let pointer = order(&app, &admin, "Pointer", "open", json!({})).await;

    let mine = run(
        &app,
        &admin,
        "point",
        json!([pointer.to_string()]),
        json!({ "id": closed.to_string() }),
    )
    .await;
    assert_eq!(
        mine.json()["visit"],
        json!({ "resource": "orders", "id": closed.to_string() })
    );
    let near = human(&app, "near").await;
    let theirs = run(
        &app,
        &near,
        "point",
        json!([pointer.to_string()]),
        json!({ "id": closed.to_string() }),
    )
    .await;
    theirs.assert_ok();
    assert_eq!(
        theirs.json()["visit"],
        Value::Null,
        "the closed order is outside near's scope"
    );

    let requested = run(
        &app,
        &near,
        "point_gated",
        json!([pointer.to_string()]),
        json!({ "id": closed.to_string() }),
    )
    .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"].as_str().expect("approval").to_owned();
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    approved.assert_ok();
    // The approve reply carries no free-form result; the requester's view does.
    assert_eq!(approved.json()["data"]["result"], Value::Null);
    assert_eq!(approved.json()["data"]["result_withheld"], true);
    let seen_by_near = app.get(format!("{API}/approvals/{approval}")).token(&near).await;
    assert_eq!(seen_by_near.json()["data"]["result"]["visit"], Value::Null);
    assert_eq!(seen_by_near.json()["data"]["result"]["message"], "There.");
}

#[laravel::test(app = app)]
async fn can_run_refuses_with_reasons_over_readable_columns(app: Application) {
    let admin = human(&app, "admin").await;
    let open = order(&app, &admin, "Open", "open", json!({})).await;
    let done = order(&app, &admin, "Done", "shipped", json!({})).await;
    let closed = order(&app, &admin, "Closed", "closed", json!({})).await;
    let secret = order(&app, &admin, "Secret", "open", json!({ "secret_note": "psst" })).await;

    let denied_before = count(
        &app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'",
    )
    .await;
    let refused = run(
        &app,
        &admin,
        "ship",
        json!([open.to_string(), done.to_string()]),
        json!({}),
    )
    .await;
    refused.assert_status(403);
    assert!(
        refused.text().contains(&format!("#{done}: Already shipped.")),
        "{}",
        refused.text()
    );
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM orders WHERE status = 'shipped'").await,
        1,
        "nothing ran"
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        denied_before + 1
    );

    // A clerk can't read secret_note, so the check that reads it isn't theirs to run.
    let clerk = human(&app, "clerk").await;
    run(&app, &clerk, "secret_check", json!([open.to_string()]), json!({}))
        .await
        .assert_status(403);
    let for_admin = run(&app, &admin, "secret_check", json!([secret.to_string()]), json!({})).await;
    for_admin.assert_status(403);
    assert!(for_admin.text().contains("Has a secret."));

    // The record says which actions run on it, and why not; a scope that leaves it out drops them.
    let record = |token: String, id: i64| {
        let app = &app;
        async move {
            app.get(format!("{API}/resources/orders/records/{id}"))
                .token(&token)
                .await
                .json()["actions"]
                .clone()
        }
    };
    let on_done = record(admin.clone(), done).await;
    assert_eq!(on_done["ship"], "Already shipped.");
    assert_eq!(on_done["inspect_one"], Value::Null);
    assert!(on_done.get("sync").is_none(), "standalone actions aren't per record");
    let scoped = human(&app, "scoped").await;
    assert!(record(scoped.clone(), closed).await.get("ship").is_none());
    assert_eq!(record(scoped, open).await["ship"], Value::Null);
    assert!(record(clerk, open).await.get("secret_check").is_none());

    // At approval execution: a changed target goes stale, a refusal rejects.
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let requested = run(&app, &bot, "escalate", json!([open.to_string()]), json!({})).await;
    requested.assert_status(202);
    let stale = requested.json()["approval_id"].as_str().expect("id").to_owned();
    app.patch(format!("{API}/resources/orders/records/{open}"))
        .token(&admin)
        .json(json!({ "label": "Changed" }))
        .await
        .assert_ok();
    app.post(format!("{API}/approvals/{stale}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_status(409);
    let again = run(&app, &bot, "escalate", json!([open.to_string()]), json!({})).await;
    let paused = again.json()["approval_id"].as_str().expect("id").to_owned();
    BLOCKED.set(true);
    let rejected = app
        .post(format!("{API}/approvals/{paused}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    BLOCKED.set(false);
    rejected.assert_status(403);
    let after = app.get(format!("{API}/approvals/{paused}")).token(&admin).await.json();
    assert_eq!(after["data"]["status"], "rejected");
    assert!(
        after["data"]["decision_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("Escalations are paused.")),
        "{after}"
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.denied'"
        )
        .await,
        1
    );
}

/// The item envelope of metric `name` (`{ id, metric, range, data: card }`).
fn item<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .expect("metrics")
        .iter()
        .find(|item| item["metric"] == name)
        .unwrap_or(&Value::Null)
}

/// The card of metric `name`.
fn metric<'a>(list: &'a Value, name: &str) -> &'a Value {
    &item(list, name)["data"]
}

/// A trend's `[category, value]` points.
fn points(chart: &Value) -> Vec<Value> {
    chart["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .zip(chart["series"][0]["values"].as_array().expect("values"))
        .map(|(category, value)| json!([category, value]))
        .collect()
}

#[laravel::test(app = app)]
async fn metrics_resolve_in_scope_over_readable_columns(app: Application) {
    let admin = human(&app, "admin").await;
    let admin_agent = common::agent_of(&app, &admin).await;
    app.travel_to("2026-03-20T09:00:00Z".parse::<Timestamp>().expect("time"));
    order(
        &app,
        &admin,
        "Early 1",
        "open",
        json!({ "placed_on": "2026-03-20", "rating": 4.0, "quantity": 2 }),
    )
    .await;
    order(
        &app,
        &admin,
        "Early 2",
        "closed",
        json!({ "placed_on": "2026-03-20", "total": "5.50" }),
    )
    .await;
    app.travel_to("2026-03-31T12:00:00Z".parse::<Timestamp>().expect("time"));
    order(
        &app,
        &admin,
        "Late 1",
        "open",
        json!({ "placed_on": "2026-03-31", "rating": 2.0, "quantity": 7 }),
    )
    .await;
    order(
        &app,
        &admin,
        "Late 2",
        "open",
        json!({ "placed_on": "2026-03-31", "shipped_at": "2026-03-31T10:00:00" }),
    )
    .await;
    order(
        &app,
        &admin,
        "Late 3",
        "open",
        json!({ "placed_on": "2026-02-27", "secret_note": "x" }),
    )
    .await;

    let all = app.get(format!("{API}/metrics/orders")).token(&admin).await;
    all.assert_ok();
    let all = all.json()["data"].clone();
    assert_eq!(metric(&all, "orders")["value"], 5);
    assert_eq!(item(&all, "orders")["range"], "all");
    let recent = metric(&all, "recent_orders");
    assert_eq!(
        (
            &recent["value"],
            &recent["compare"]["value"],
            &item(&all, "recent_orders")["range"]
        ),
        (&json!(3), &json!(2), &json!("7d"))
    );
    assert_eq!(recent["compare"]["change"], 50.0);
    assert_eq!(
        metric(&all, "revenue")["value"]
            .as_str()
            .and_then(|sum| sum.parse::<f64>().ok()),
        Some(35.5),
        "a decimal string; Feb 27 is outside the last 30 days"
    );
    assert_eq!(metric(&all, "rating")["value"], 3.0);
    assert_eq!(metric(&all, "smallest")["value"], 2);
    assert_eq!(metric(&all, "largest")["value"], 7);
    assert_eq!(metric(&all, "secret")["value"], 1);

    let placed = metric(&all, "placed");
    let placed_points = points(placed);
    assert_eq!(placed_points.len(), 14);
    assert_eq!(placed_points[0], json!(["2026-03-18", 0]));
    assert_eq!(placed_points[2], json!(["2026-03-20", 2]));
    assert_eq!(placed_points[13], json!(["2026-03-31", 2]));
    assert_eq!(placed["total"], 4);
    assert_eq!(
        metric(&all, "placed_weekly")["x"],
        json!({ "type": "date", "bucket": "week" })
    );
    assert_eq!(
        metric(&all, "placed_weekly")["categories"],
        json!(["2026-03-02", "2026-03-09", "2026-03-16", "2026-03-23", "2026-03-30"])
    );
    let ratings = metric(&all, "ratings");
    assert_eq!(
        json!(points(ratings)),
        json!([["2026-01-01", null], ["2026-02-01", null], ["2026-03-01", 3.0]]),
        "nulls don't count toward the average"
    );
    assert_eq!(metric(&all, "shipped")["total"], 1, "civil date-time buckets");

    // Ranges: a known name the metric doesn't offer falls back in the list and is 422 by name.
    let mtd = app
        .get(format!("{API}/metrics/orders?range=mtd"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    let recent_mtd = metric(&mtd, "recent_orders");
    assert_eq!(
        (
            &recent_mtd["value"],
            &recent_mtd["compare"]["value"],
            &recent_mtd["compare"]["change"]
        ),
        (&json!(5), &json!(0), &Value::Null)
    );
    assert_eq!(item(&mtd, "revenue")["range"], "30d");
    app.get(format!("{API}/metrics/orders/revenue?range=mtd"))
        .token(&admin)
        .await
        .assert_status(422);
    app.get(format!("{API}/metrics/orders?range=bogus"))
        .token(&admin)
        .await
        .assert_status(422);
    let today = app
        .get(format!("{API}/metrics/orders/recent_orders?range=today"))
        .token(&admin)
        .await;
    assert_eq!(today.json()["data"]["data"]["value"], 3);

    // Scope and readable columns.
    let near = human(&app, "near").await;
    let theirs = app.get(format!("{API}/metrics/orders")).token(&near).await.json()["data"].clone();
    assert_eq!(metric(&theirs, "orders")["value"], 4, "near lists open orders only");
    assert_eq!(
        metric(&theirs, "secret"),
        &Value::Null,
        "secret_note isn't near's to read"
    );
    app.get(format!("{API}/metrics/orders/secret?range=bogus"))
        .token(&near)
        .await
        .assert_status(404);
    let schema = app.get(format!("{API}/schema")).token(&near).await.json();
    let names: Vec<&str> = schema["resources"][0]["metrics"]
        .as_array()
        .expect("metrics")
        .iter()
        .filter_map(|metric| metric["name"].as_str())
        .collect();
    assert!(names.contains(&"orders") && !names.contains(&"secret"), "{names:?}");

    // Dashboard and MCP.
    let widgets = app.get(format!("{API}/widgets")).token(&admin).await.json();
    assert!(
        widgets["data"]
            .as_array()
            .expect("widgets")
            .iter()
            .any(|entry| entry["id"] == "metric:orders:orders" && entry["data"]["kind"] == "value")
    );
    let tools = common::mcp_tools(&app, &admin_agent).await;
    assert!(tools.iter().any(|tool| tool["name"] == "metrics"));
    let mcp = common::mcp_call(
        &app,
        &admin_agent,
        "metrics",
        json!({ "resource": "orders", "name": "orders" }),
    )
    .await;
    assert_eq!(mcp["items"][0]["data"]["value"], 5, "{mcp}");

    // `backroom inspect` lists the metrics the actor sees.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = backroom::inspect::inspect(
        &runtime,
        "orders",
        backroom::inspect::parse_actor("human:admin").expect("actor"),
    )
    .await
    .expect("report");
    let text = backroom::inspect::render(&report);
    assert!(text.contains("\nMetrics\n"), "{text}");
    assert!(
        text.lines()
            .any(|line| line.trim_start().starts_with("orders ") && line.contains("value")),
        "{text}"
    );
}

#[laravel::test(app = app)]
async fn the_governance_row_follows_the_actor(app: Application) {
    let admin = human(&app, "admin").await;
    let open = order(&app, &admin, "Open", "open", json!({})).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    run(&app, &bot, "escalate", json!([open.to_string()]), json!({}))
        .await
        .assert_status(202);
    let reader = token(&app, "agent:reader", ActorKind::Agent, &["approver"]).await;
    app.patch(format!("{API}/resources/orders/records/{open}"))
        .token(&reader)
        .json(json!({ "label": "x" }))
        .await
        .assert_status(403);

    let summary = |token: String| {
        let app = &app;
        async move { app.get(format!("{API}/governance")).token(&token).await.json()["data"].clone() }
    };
    let row = summary(admin.clone()).await;
    assert_eq!(row["waiting"]["count"], 1);
    assert!(row["waiting"]["oldest"].is_string());
    assert_eq!(
        row["agent_actions"], 1,
        "the request; the refused patch counts as refused"
    );
    assert_eq!(row["refused"], 1);
    assert!(row["active_tokens"].as_u64().is_some_and(|n| n >= 2));

    let approver = human(&app, "approver").await;
    let row = summary(approver).await;
    assert_eq!(row["waiting"]["count"], 1);
    assert_eq!(
        (&row["agent_actions"], &row["active_tokens"]),
        (&Value::Null, &Value::Null)
    );

    let reader = common::token_with(&app, "user:reader", ActorKind::Human, &["admin"], true).await;
    assert_eq!(
        summary(reader).await["waiting"],
        Value::Null,
        "read-only humans decide nothing"
    );
    let mut row = summary(bot).await;
    assert!(row["window"]["from"].is_string() && row["window"]["to"].is_string());
    row.as_object_mut().expect("row").remove("window");
    assert_eq!(
        row["agent_outcomes"],
        json!(["ok", "error", "pending_approval", "expired"])
    );
    row.as_object_mut().expect("row").remove("agent_outcomes");
    assert_eq!(
        row,
        json!({ "waiting": null, "agent_actions": null, "refused": null, "active_tokens": null })
    );

    app.travel(std::time::Duration::from_secs(25 * 3600));
    let later = summary(admin).await;
    assert_eq!((&later["agent_actions"], &later["refused"]), (&json!(0), &json!(0)));
}

#[laravel::test(app = app)]
async fn a_bad_response_at_approval_execution_fails_the_approval(app: Application) {
    let admin = human(&app, "admin").await;
    let target = order(&app, &admin, "Open", "open", json!({})).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let requested = run(&app, &bot, "bad_gated", json!([target.to_string()]), json!({})).await;
    requested.assert_status(202);
    let id = requested.json()["approval_id"].as_str().expect("id").to_owned();
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_status(500);
    let after = app.get(format!("{API}/approvals/{id}")).token(&admin).await.json();
    assert_eq!(after["data"]["status"], "failed", "{after}");

    // A gated standalone action runs on approval, about no record.
    let requested = run(&app, &bot, "reindex", json!([]), json!({})).await;
    requested.assert_status(202);
    let id = requested.json()["approval_id"].as_str().expect("id").to_owned();
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    approved.assert_ok();
    let after = app.get(format!("{API}/approvals/{id}")).token(&admin).await.json();
    assert_eq!(after["data"]["status"], "executed", "{after}");
    assert_eq!(after["data"]["target_ids"], json!([]), "{after}");
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.executed' \
                 AND action_name = 'reindex' AND outcome = 'ok' AND record_id = '{id}' AND subject_id IS NULL"
            )
        )
        .await,
        1,
        "the approval is the record; there's no subject"
    );
}

/// A store with no rows that can count but not aggregate.
struct EmptyStore;

impl ResourceStore for EmptyStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .filterable(true)
            .paginate(true)
            .count(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 10, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

/// A hand-written action with whatever presentation a test gives it.
struct Custom {
    name: &'static str,
    target: ActionTarget,
    placement: Placement,
    primary: bool,
    columns: &'static [&'static str],
    preview: &'static [&'static str],
}

impl Action for Custom {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        "A custom action."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn target(&self) -> ActionTarget {
        self.target
    }
    fn placement(&self) -> Placement {
        self.placement
    }
    fn primary(&self) -> bool {
        self.primary
    }
    fn can_run_columns(&self) -> &'static [&'static str] {
        self.columns
    }
    fn preview_columns(&self) -> &'static [&'static str] {
        self.preview
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::default()) })
    }
}

fn custom(name: &'static str, target: ActionTarget) -> Custom {
    Custom {
        name,
        target,
        placement: Placement::all_for(target),
        primary: false,
        columns: &[],
        preview: &[],
    }
}

/// The actions and metrics a boot test gives a resource.
type CustomActions = fn() -> Vec<Custom>;
type CustomMetrics = fn() -> Vec<MetricDef>;

struct Things {
    actions: CustomActions,
    metrics: CustomMetrics,
    store: EmptyStore,
}

impl Resource for Things {
    type Store = EmptyStore;

    fn slug(&self) -> &'static str {
        "things"
    }
    fn label(&self) -> &'static str {
        "Thing"
    }
    fn plural_label(&self) -> &'static str {
        "Things"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("name", FieldType::String),
            FieldDef::new("made_at", FieldType::Timestamp),
            FieldDef::new("price", FieldType::Integer),
            FieldDef::new("password", FieldType::Password),
            FieldDef::new("secret", FieldType::String).redact_in_audit(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        (self.actions)().into_iter().map(erase_action).collect()
    }
    fn metrics(&self) -> Vec<MetricDef> {
        (self.metrics)()
    }
}

async fn boot_error(actions: CustomActions, metrics: CustomMetrics) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(move |providers| {
            providers.add(BackroomPanel::new("bad").resource(Things {
                actions,
                metrics,
                store: EmptyStore,
            }));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn count_def(name: &str) -> MetricDef {
    Metric::<()>::count(name).into_def()
}

#[laravel::test]
async fn bad_presentations_and_metrics_fail_boot() {
    let action_cases: [(CustomActions, &str); 11] = [
        (
            || vec![custom("@delete", ActionTarget::Records)],
            "action `@delete`: the name is reserved",
        ),
        (
            || vec![custom("@create", ActionTarget::Standalone)],
            "action `@create`: the name is reserved",
        ),
        (
            || {
                vec![Custom {
                    preview: &["nope"],
                    ..custom("plan", ActionTarget::Records)
                }]
            },
            "the preview sets `nope`, which isn't a field",
        ),
        (
            || {
                vec![Custom {
                    preview: &["password"],
                    ..custom("plan", ActionTarget::Records)
                }]
            },
            "the preview can't set `password`",
        ),
        (
            || {
                vec![Custom {
                    preview: &["secret"],
                    ..custom("plan", ActionTarget::Records)
                }]
            },
            "the preview can't set `secret`",
        ),
        (
            || {
                vec![Custom {
                    preview: &["name"],
                    ..custom("plan", ActionTarget::Standalone)
                }]
            },
            "no records to preview",
        ),
        (
            || {
                vec![Custom {
                    placement: Placement::BULK,
                    ..custom("one", ActionTarget::Single)
                }]
            },
            "placement doesn't fit",
        ),
        (
            || {
                vec![Custom {
                    placement: Placement::ROW,
                    primary: true,
                    ..custom("row_only", ActionTarget::Records)
                }]
            },
            "needs the detail placement",
        ),
        (
            || {
                vec![
                    Custom {
                        primary: true,
                        ..custom("first", ActionTarget::Records)
                    },
                    Custom {
                        primary: true,
                        ..custom("second", ActionTarget::Records)
                    },
                ]
            },
            "only one action can be primary",
        ),
        (
            || {
                vec![Custom {
                    columns: &["nope"],
                    ..custom("reads", ActionTarget::Records)
                }]
            },
            "`can_run` reads `nope`",
        ),
        (
            || {
                vec![Custom {
                    columns: &["name"],
                    ..custom("alone", ActionTarget::Standalone)
                }]
            },
            "standalone action has no records",
        ),
    ];
    for (actions, expected) in action_cases {
        let error = boot_error(actions, Vec::new).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }

    let metric_cases: [(CustomMetrics, &str); 8] = [
        (|| vec![count_def("A"), count_def("A")], "declared twice"),
        (
            || {
                vec![{
                    let mut metric_def = count_def("Ranged");
                    metric_def.ranges = vec![Range::Days(7)];
                    metric_def.default_range = Range::Days(7);
                    metric_def
                }]
            },
            "needs `.over(date_column)`",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("All with a date");
                    metric_def.over = Some("made_at".into());
                    metric_def
                }]
            },
            "`All` is only for",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("Zero");
                    metric_def.over = Some("made_at".into());
                    metric_def.ranges = vec![Range::Days(0)];
                    metric_def.default_range = Range::Days(0);
                    metric_def
                }]
            },
            "1 to 730",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("Sum of text");
                    metric_def.op = AggregateOp::Sum;
                    metric_def.column = Some("name".into());
                    metric_def
                }]
            },
            "isn't a number",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("No aggregates");
                    metric_def.op = AggregateOp::Sum;
                    metric_def.column = Some("price".into());
                    metric_def
                }]
            },
            "can't aggregate",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("Default elsewhere");
                    metric_def.default_range = Range::Mtd;
                    metric_def
                }]
            },
            "default range",
        ),
        (
            || {
                vec![{
                    let mut metric_def = count_def("Unknown filter column");
                    metric_def.filter = Some(backroom::FilterExpr::Eq {
                        col: "nope".into(),
                        val: backroom::FilterValue::Str("x".into()),
                    });
                    metric_def
                }]
            },
            "`nope` isn't a field",
        ),
    ];
    for (metrics, expected) in metric_cases {
        let error = boot_error(Vec::new, metrics).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
