//! Trash stays out of every read that isn't allowed to see it.
//! A lifecycle approval's stored target snapshots follow each target's current trash state, and a
//! Deleted list's per-row built-ins follow `Get` ∩ the operation's scope without ever failing the
//! list.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["cleanup"], Ops::LIST | Ops::GET | Ops::DELETE | Ops::FORCE_DELETE)
            .allow(["reader"], Ops::READ)
            // Restore on every row, but `Get` only on pending orders.
            .allow(["narrow"], Ops::LIST | Ops::RESTORE)
            .scope(["narrow"], Ops::GET, field(Order::status).eq("pending"))
            // Restore on pending orders, and no `Get` at all.
            .allow(["blind"], Ops::LIST)
            .scope(["blind"], Ops::RESTORE, field(Order::status).eq("pending"))
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn order(app: &Application, admin: &str, number: &str, status: &str) -> String {
    let response = app
        .post(format!("{API}/resources/orders"))
        .token(admin)
        .json(json!({ "number": number, "status": status }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].to_string()
}

async fn trash(app: &Application, raw: &str, id: &str) {
    app.delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await
        .assert_status(204);
}

async fn run(app: &Application, raw: &str, action: &str, ids: &[&str]) -> TestResponse {
    app.post(format!("{API}/resources/orders/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": ids }))
        .await
}

#[laravel::test(app = app)]
async fn a_lifecycle_approval_shows_only_the_targets_the_viewer_sees_in_their_current_state(app: Application) {
    let admin = admin(&app).await;
    let a = order(&app, &admin, "A-VISIBLE", "pending").await;
    let b = order(&app, &admin, "B-SECRET", "pending").await;
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup", "reader"]).await;
    trash(&app, &cleanup, &a).await;
    trash(&app, &cleanup, &b).await;
    let receipt = run(&app, &cleanup, "@force_delete", &[&a, &b]).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    // A comes back; B stays in trash.
    run(&app, &admin, "@restore", &[&a]).await.assert_ok();

    // Its owner, who may see trash, sees both.
    let session = "/admin/api/v2";
    let full = app
        .get(format!("{session}/approvals/{approval}"))
        .acting_as(&owner)
        .await;
    assert!(full.text().contains("B-SECRET"), "{}", full.text());

    // Without trash access, B, in trash, is a target neither they nor their agent can see.
    common::register_token_user_in(&app, "user:5", &["reader"]).await;
    let record = app
        .get(format!("{session}/resources/orders/records/{a}?with=pending"))
        .acting_as(&owner)
        .await;
    record.assert_ok();
    let pending = record.json()["pending"]["data"].clone();
    assert_eq!(pending.as_array().map(Vec::len), Some(1), "{pending}");
    let targets = pending[0]["diff_preview"]["targets"].clone();
    assert!(
        targets.to_string().contains("A-VISIBLE"),
        "A is live and readable: {targets}"
    );
    assert!(!record.text().contains("B-SECRET"), "with=pending: {}", record.text());

    let shown = app
        .get(format!("{session}/approvals/{approval}"))
        .acting_as(&owner)
        .await;
    shown.assert_ok();
    assert!(!shown.text().contains("B-SECRET"), "approvals_get: {}", shown.text());
    for query in ["status=pending", "view=waiting", "resource=orders"] {
        let listed = app.get(format!("{session}/approvals?{query}")).acting_as(&owner).await;
        listed.assert_ok();
        assert!(listed.text().contains(&approval), "{query}: {}", listed.text());
        assert!(!listed.text().contains("B-SECRET"), "{query}: {}", listed.text());
    }
    let mcp = common::mcp_call(&app, &cleanup, "approvals_get", json!({ "id": approval })).await;
    assert_eq!(mcp["data"]["id"], approval, "MCP approvals_get: {mcp}");
    assert!(!mcp.to_string().contains("B-SECRET"), "MCP approvals_get: {mcp}");
    let mcp = common::mcp_call(&app, &cleanup, "approvals_list", json!({ "status": "pending" })).await;
    assert!(!mcp.to_string().contains("B-SECRET"), "MCP approvals_list: {mcp}");
}

async fn deleted_page(app: &Application, raw: &str) -> TestResponse {
    app.get(format!("{API}/resources/orders?trashed=only")).token(raw).await
}

fn numbers(page: &Value) -> Vec<String> {
    let mut numbers: Vec<String> = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
        .collect();
    numbers.sort();
    numbers
}

#[laravel::test(app = app)]
async fn a_deleted_list_offers_a_built_in_only_where_get_and_its_scope_both_hold(app: Application) {
    let admin = admin(&app).await;
    let pending = order(&app, &admin, "P-1", "pending").await;
    let shipped = order(&app, &admin, "S-1", "shipped").await;
    trash(&app, &admin, &pending).await;
    trash(&app, &admin, &shipped).await;

    // Unrestricted Restore, `Get` only on pending orders: both rows list, Restore only on P-1.
    let narrow = token(&app, "agent:narrow", ActorKind::Agent, &["narrow"]).await;
    let page = deleted_page(&app, &narrow).await;
    page.assert_ok();
    let body = page.json();
    assert_eq!(numbers(&body), ["P-1", "S-1"], "rows follow the list's own scope");
    assert_eq!(body["row_actions"][&pending], json!({ "@restore": null }), "{body}");
    assert_eq!(body["row_actions"][&shipped], json!({}), "{body}");
    run(&app, &narrow, "@restore", &[&shipped]).await.assert_status(404);

    // Restore scoped to pending orders and no `Get`: the list still answers, offering nothing.
    let blind = token(&app, "agent:blind", ActorKind::Agent, &["blind"]).await;
    let page = deleted_page(&app, &blind).await;
    page.assert_ok();
    let body = page.json();
    assert_eq!(numbers(&body), ["P-1"], "trash under List ∩ the Restore scope");
    assert_eq!(body["row_actions"][&pending], json!({}), "{body}");
}
