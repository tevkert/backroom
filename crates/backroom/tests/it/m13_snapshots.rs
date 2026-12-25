//! Every approval's snapshots (its targets and planned changes, taken
//! when it was requested) show only for the records the viewer may open now. An ordinary bulk
//! request snapshots A and B while both are live; once B is in trash, a viewer without trash
//! access sees none of B's values, on every surface, while A's still show. A lifecycle request
//! stored before its resource switched to hard deletes is filtered the same way.

use crate::common;

use crate::common::{token, token_with};
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// Once soft-deleting; now `o.hard_deletes()`, so it has no built-ins of its own any more.
#[model(table = "m13_vendors")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Ledger {
    fn options(o: &mut Options<Self>) {
        o.hard_deletes();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Ledger::id);
        f.field(Ledger::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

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
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![close_orders]
    }
}

fn plan_status(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "closed" })
}

/// Closes the orders, once an admin approves.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    approval(by("admin")),
    preview(plan_status, Order::status)
)]
async fn close_orders(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Closed."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn order(app: &Application, admin: &str, number: &str, status: &str) -> String {
    let response = app
        .post(format!("{API}/resources/orders"))
        .token(admin)
        .json(json!({ "number": number, "status": status }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].to_string()
}

#[laravel::test(app = app)]
async fn an_ordinary_bulk_request_hides_a_co_target_trashed_since(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let a = order(&app, &admin, "A-VISIBLE", "open").await;
    let b = order(&app, &admin, "B-SECRET", "pending").await;
    let clerk = token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    let receipt = app
        .post(format!("{API}/resources/orders/actions/close_orders"))
        .token(&clerk)
        .json(json!({ "target_ids": [a, b] }))
        .await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    app.delete(format!("{API}/resources/orders/records/{b}"))
        .token(&admin)
        .await
        .assert_status(204);

    // A read-only admin has no trash access: B is a co-target it can't open now.
    let viewer = token_with(&app, "user:9", ActorKind::Human, &["admin"], true).await;
    let viewer_agent = common::agent_of(&app, &viewer).await;
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&viewer).await;
    shown.assert_ok();
    let preview = shown.json()["data"]["diff_preview"].clone();
    assert!(preview["targets"][0].to_string().contains("A-VISIBLE"), "{preview}");
    assert_eq!(preview["targets"][1], json!({}), "B's snapshot is empty: {preview}");
    let changes = preview["changes"].as_array().expect("changes").clone();
    let ids: Vec<String> = changes.iter().map(|change| change["id"].to_string()).collect();
    assert_eq!(ids, [format!("\"{a}\"")], "only A's planned change: {preview}");
    assert!(!shown.text().contains("B-SECRET"), "{}", shown.text());
    // `target_ids` keeps to the records the viewer may open now, like the snapshots;
    // the count stays whole.
    assert_eq!(shown.json()["data"]["target_ids"], json!([a]));
    assert_eq!(shown.json()["data"]["target_count"], 2);

    let record = app
        .get(format!("{API}/resources/orders/records/{a}?with=pending"))
        .token(&viewer)
        .await;
    record.assert_ok();
    assert!(record.text().contains("A-VISIBLE"));
    assert!(!record.text().contains("B-SECRET"), "with=pending: {}", record.text());
    for query in ["status=pending", "view=waiting", "resource=orders"] {
        let listed = app.get(format!("{API}/approvals?{query}")).token(&viewer).await;
        listed.assert_ok();
        assert!(listed.text().contains(&approval), "{query}: {}", listed.text());
        assert!(!listed.text().contains("B-SECRET"), "{query}: {}", listed.text());
    }
    let mcp = common::mcp_call(&app, &viewer_agent, "approvals_get", json!({ "id": approval })).await;
    assert!(!mcp.to_string().contains("B-SECRET"), "MCP approvals_get: {mcp}");

    // An admin who may open B in trash still sees both.
    let full = app.get(format!("{API}/approvals/{approval}")).token(&admin).await;
    assert!(full.text().contains("B-SECRET"), "{}", full.text());
    assert_eq!(
        full.json()["data"]["diff_preview"]["changes"].as_array().map(Vec::len),
        Some(2)
    );
}

#[laravel::test(app = app)]
async fn a_stored_lifecycle_request_is_filtered_after_its_resource_drops_soft_deletes(app: Application) {
    use backroom::approvals::{Approval, ApprovalStatus};
    use laravel::db::Json;

    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/ledgers"))
        .token(&admin)
        .json(json!({ "name": "KEPT" }))
        .await;
    created.assert_status(201);
    let kept = created.json()["data"]["id"].to_string();
    // A purge requested while `ledgers` kept trash: one target still exists, one is gone.
    let now = laravel::now().timestamp();
    laravel::model::create!(Approval {
        id: "old-purge".to_owned(),
        idempotency_key: "old-purge".to_owned(),
        request_hash: "h".to_owned(),
        resource_slug: "ledgers".to_owned(),
        action_name: "@force_delete".to_owned(),
        side_effect: backroom::action::SideEffect::Destructive,
        target_ids: Json(vec![kept.clone(), "999".to_owned()]),
        target_etag: "e".to_owned(),
        input: json!({}),
        diff_preview: Some(
            json!({ "targets": [{ "id": kept, "name": "KEPT" }, { "id": 999, "name": "GONE-SECRET" }], "input": {} })
        ),
        approver_roles: Json(vec!["admin".to_owned()]),
        status: ApprovalStatus::Pending,
        requested_by_id: "agent:old".to_owned(),
        requested_by_kind: ActorKind::Agent,
        requested_roles: Json(vec!["admin".to_owned()]),
        requested_token_id: None::<String>,
        approved_by_id: None::<String>,
        decision_reason: None::<String>,
        result: None::<Value>,
        expires_at: now + laravel::time::SignedDuration::from_hours(1),
        decided_at: None::<Timestamp>,
        created_at: now,
        panel: "main".to_owned(),
    })
    .await
    .expect("stored");
    let shown = app.get(format!("{API}/approvals/old-purge")).token(&admin).await;
    shown.assert_ok();
    let targets = shown.json()["data"]["diff_preview"]["targets"].clone();
    assert!(targets[0].to_string().contains("KEPT"), "{targets}");
    assert_eq!(targets[1], json!({}), "the purged target shows nothing: {targets}");
    assert!(!shown.text().contains("GONE-SECRET"), "{}", shown.text());
}
