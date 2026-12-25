//! Soft deletes: trash visible only under the reading operation's scope ∩ (Restore ∪
//! ForceDelete), and the built-in `@restore` / `@force_delete` actions through one atomic
//! lifecycle operation in the immediate and the approved branch.

use crate::common;

use crate::common::{token, token_with};
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model(table = "m13_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::id);
        f.field(Vendor::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "cleanup"], Ops::READ)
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
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
        f.field(Order::vendor_id);
    }

    fn views() -> Views<Self> {
        views![
            View::new("pending", "Pending")
                .filter(field(Order::status).eq("pending"))
                .agent(),
            View::new("shipped", "Shipped")
                .filter(field(Order::status).eq("shipped"))
                .agent(),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ | Ops::UPDATE | Ops::DELETE | Ops::RESTORE)
            .allow(["cleanup"], Ops::LIST | Ops::GET)
            .scope(
                ["cleanup"],
                Ops::DELETE | Ops::FORCE_DELETE,
                field(Order::status).eq("pending"),
            )
            .allow(["reader"], Ops::READ)
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m13t")
            .admin_roles(["admin"])
            .resource(common::ArticleResource::new())
            .discover(module_path!()),
    )
    .create()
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

async fn trash(app: &Application, raw: &str, id: &str) -> TestResponse {
    app.delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await
}

async fn run(app: &Application, raw: &str, action: &str, ids: &[&str]) -> TestResponse {
    app.post(format!("{API}/resources/orders/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": ids }))
        .await
}

async fn numbers(app: &Application, raw: &str, query: &str) -> Result<Vec<String>, Value> {
    let response = app.get(format!("{API}/resources/orders?{query}")).token(raw).await;
    if response.status() != 200 {
        return Err(json!({ "status": response.status().as_u16(), "body": response.json() }));
    }
    let mut numbers: Vec<String> = response.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["number"].as_str().unwrap_or_default().to_owned())
        .collect();
    numbers.sort();
    Ok(numbers)
}

async fn audit_events(app: &Application, admin: &str, event: &str) -> Vec<Value> {
    let response = app.get(format!("{API}/audit?event={event}")).token(admin).await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

#[laravel::test(app = app)]
async fn delete_moves_to_trash_and_restore_brings_it_back(app: Application) {
    let admin = admin(&app).await;
    let id = order(&app, &admin, "A-1", "pending").await;
    trash(&app, &admin, &id).await.assert_status(204);
    app.get(format!("{API}/resources/orders/records/{id}"))
        .token(&admin)
        .await
        .assert_status(404);
    assert_eq!(numbers(&app, &admin, "").await.unwrap(), Vec::<String>::new());
    let with = app
        .get(format!("{API}/resources/orders/records/{id}?trashed=with"))
        .token(&admin)
        .await;
    with.assert_ok();
    assert_eq!(with.json()["trashed"], true);
    assert!(with.json()["actions"].get("@restore").is_some(), "{}", with.json());
    assert_eq!(numbers(&app, &admin, "trashed=only").await.unwrap(), ["A-1"]);
    let count = app
        .get(format!("{API}/resources/orders/count?trashed=only"))
        .token(&admin)
        .await;
    assert_eq!(count.json()["total"], 1);
    app.patch(format!("{API}/resources/orders/records/{id}"))
        .token(&admin)
        .json(json!({ "status": "x" }))
        .await
        .assert_status(404);

    let deleted = audit_events(&app, &admin, "resource.deleted").await;
    assert!(deleted[0]["after"]["deleted_at"].is_string(), "{}", deleted[0]);

    let restored = run(&app, &admin, "@restore", &[&id]).await;
    restored.assert_ok();
    assert_eq!(restored.json()["message"], "Restored 1 record.");
    app.get(format!("{API}/resources/orders/records/{id}"))
        .token(&admin)
        .await
        .assert_ok();
    let rows = audit_events(&app, &admin, "resource.restored").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["after"]["deleted_at"], Value::Null);
    assert!(audit_events(&app, &admin, "action.executed").await.is_empty());
}

#[laravel::test(app = app)]
async fn trash_is_visible_only_under_the_lifecycle_scope(app: Application) {
    let admin = admin(&app).await;
    let p1 = order(&app, &admin, "P-1", "pending").await;
    let p2 = order(&app, &admin, "P-2", "pending").await;
    let s1 = order(&app, &admin, "S-1", "shipped").await;
    order(&app, &admin, "L-1", "shipped").await;
    for id in [&p1, &p2, &s1] {
        trash(&app, &admin, id).await.assert_status(204);
    }
    let cleanup = token(&app, "agent:cleanup", ActorKind::Agent, &["cleanup"]).await;
    assert_eq!(numbers(&app, &cleanup, "").await.unwrap(), ["L-1"]);
    assert_eq!(
        numbers(&app, &cleanup, "trashed=only").await.unwrap(),
        ["P-1", "P-2"],
        "only trashed rows inside the force-delete scope, though the list scope is wider"
    );
    assert_eq!(
        numbers(&app, &cleanup, "trashed=with").await.unwrap(),
        ["L-1", "P-1", "P-2"]
    );
    assert_eq!(
        numbers(&app, &admin, "trashed=only").await.unwrap(),
        ["P-1", "P-2", "S-1"]
    );
    let count = app
        .get(format!("{API}/resources/orders/count?trashed=only"))
        .token(&cleanup)
        .await;
    assert_eq!(count.json()["total"], 2);
    app.get(format!("{API}/resources/orders/records/{s1}?trashed=with"))
        .token(&cleanup)
        .await
        .assert_status(404);
    app.get(format!("{API}/resources/orders/records/{p1}?trashed=with"))
        .token(&cleanup)
        .await
        .assert_ok();

    let reader = token(&app, "agent:reader", ActorKind::Agent, &["reader"]).await;
    let refused = numbers(&app, &reader, "trashed=only").await.unwrap_err();
    assert_eq!(refused["status"], 403, "{refused}");
    assert_eq!(refused["body"]["error"]["message"], "You can't see deleted records.");
    let read_only = token_with(&app, "user:9", ActorKind::Human, &["admin"], true).await;
    assert_eq!(
        numbers(&app, &read_only, "trashed=only").await.unwrap_err()["status"],
        403
    );
    let articles = app
        .get(format!("{API}/resources/articles?trashed=only"))
        .token(&admin)
        .await;
    articles.assert_status(422);
    assert_eq!(
        articles.json()["error"]["message"],
        "This resource doesn't keep deleted records."
    );
    let bad = numbers(&app, &admin, "trashed=maybe").await.unwrap_err();
    assert_eq!(bad["status"], 422);

    let export = app
        .get(format!("{API}/resources/orders/export?format=jsonl&trashed=only"))
        .token(&admin)
        .await;
    export.assert_ok();
    let exported = export.text();
    assert_eq!(exported.lines().count(), 3, "{exported}");
    assert!(!exported.contains("L-1"), "{exported}");
    // View counts follow the same rule, over live and trashed populations that differ: live, one
    // shipped order; in trash, two pending and one shipped (only the pending ones in Cleanup's
    // lifecycle scope).
    let views = |raw: String, query: &'static str| {
        let app = &app;
        async move {
            let response = app
                .get(format!("{API}/resources/orders/views{query}"))
                .token(&raw)
                .await;
            response.assert_ok();
            response.json()["data"].clone()
        }
    };
    let counts = |pending: u64, shipped: u64| {
        json!([
            { "name": "pending", "count": pending, "exact": true },
            { "name": "shipped", "count": shipped, "exact": true },
        ])
    };
    assert_eq!(views(cleanup.clone(), "").await, counts(0, 1), "live");
    assert_eq!(
        views(cleanup.clone(), "?trashed=only").await,
        counts(2, 0),
        "Cleanup's trash"
    );
    assert_eq!(
        views(cleanup.clone(), "?trashed=with").await,
        counts(2, 1),
        "Cleanup's both"
    );
    assert_eq!(
        views(admin.clone(), "?trashed=only").await,
        counts(2, 1),
        "all the trash"
    );
    assert_eq!(views(admin.clone(), "").await, counts(0, 1), "live, for an admin too");
}

#[laravel::test(app = app)]
async fn built_ins_act_on_trashed_records_only(app: Application) {
    let admin = admin(&app).await;
    let live = order(&app, &admin, "L-1", "pending").await;
    let gone = order(&app, &admin, "G-1", "pending").await;
    trash(&app, &admin, &gone).await.assert_status(204);
    let cleanup = token(&app, "agent:cleanup", ActorKind::Agent, &["cleanup"]).await;
    let live_actions = app
        .get(format!("{API}/resources/orders/records/{live}"))
        .token(&cleanup)
        .await
        .json()["actions"]
        .clone();
    assert!(live_actions.get("@force_delete").is_none(), "{live_actions}");
    let trashed_actions = app
        .get(format!("{API}/resources/orders/records/{gone}?trashed=with"))
        .token(&cleanup)
        .await
        .json()["actions"]
        .clone();
    assert!(trashed_actions.get("@force_delete").is_some(), "{trashed_actions}");
    assert!(trashed_actions.get("@restore").is_none(), "cleanup can't restore");

    run(&app, &admin, "@restore", &[&live]).await.assert_status(404);
    let all_or_nothing = run(&app, &admin, "@restore", &[&gone, &live]).await;
    all_or_nothing.assert_status(404);
    assert_eq!(
        numbers(&app, &admin, "trashed=only").await.unwrap(),
        ["G-1"],
        "nothing was restored"
    );

    let purged = run(&app, &admin, "@force_delete", &[&gone]).await;
    purged.assert_ok();
    assert_eq!(
        purged.json()["message"],
        "Deleted 1 record permanently.",
        "people don't wait"
    );
    assert_eq!(
        common::count(&app, "select count(*) from m13_orders where number = 'G-1'").await,
        0
    );
}

#[laravel::test(app = app)]
async fn an_agents_permanent_delete_waits_for_its_owner(app: Application) {
    let admin = admin(&app).await;
    let first = order(&app, &admin, "P-1", "pending").await;
    let second = order(&app, &admin, "P-2", "pending").await;
    let (owner, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    for id in [&first, &second] {
        trash(&app, &cleanup, id).await.assert_status(204);
    }
    let receipt = run(&app, &cleanup, "@force_delete", &[&first]).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    common::confirm(&app, &owner, &approval).await.assert_ok();
    assert_eq!(
        common::count(&app, "select count(*) from m13_orders where number = 'P-1'").await,
        0
    );
    let rows = audit_events(&app, &admin, "resource.force_deleted").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["requested_by_id"], "agent:user:5/cleanup");
    assert_eq!(rows[0]["approved_by_id"], "user:5");
    assert_eq!(audit_events(&app, &admin, "approval.executed").await.len(), 1);

    // Restored before the decision: the approval is refused, never run.
    let receipt = run(&app, &cleanup, "@force_delete", &[&second]).await;
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    run(&app, &admin, "@restore", &[&second]).await.assert_ok();
    common::confirm(&app, &owner, &approval).await.assert_status(403);
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&cleanup).await;
    assert_eq!(shown.json()["data"]["status"], "rejected");
    assert_eq!(
        common::count(&app, "select count(*) from m13_orders where number = 'P-2'").await,
        1
    );
}

#[laravel::test(app = app)]
async fn mcp_tools_for_the_lifecycle(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let id = order(&app, &admin, "P-1", "pending").await;
    trash(&app, &admin, &id).await.assert_status(204);
    let (_, cleanup) = common::standard_agent(&app, 5, "cleanup", &["cleanup"]).await;
    let tools = common::mcp_tools(&app, &cleanup).await;
    let named = |name: &str| tools.iter().find(|tool| tool["name"] == name).cloned();
    let force = named("orders_force_delete").expect("listed");
    assert_eq!(force["annotations"]["destructiveHint"], true);
    assert_eq!(force["title"], "Delete orders permanently");
    assert_eq!(force["inputSchema"]["properties"]["target_ids"]["maxItems"], 100);
    assert!(named("orders_restore").is_none(), "not allowed, not listed");
    let delete = named("orders_delete").expect("listed");
    assert_eq!(delete["description"], "Moves the order to trash; it can be restored.");
    assert_eq!(delete["annotations"]["destructiveHint"], false);
    let list = named("orders_list").unwrap();
    assert_eq!(
        list["inputSchema"]["properties"]["trashed"]["enum"],
        json!(["with", "only"])
    );
    assert!(
        named("vendors_list").unwrap()["inputSchema"]["properties"]
            .get("trashed")
            .is_none()
    );

    let receipt = common::mcp_call(
        &app,
        &cleanup,
        "orders_force_delete",
        json!({ "target_ids": [id.parse::<i64>().unwrap()] }),
    )
    .await;
    assert_eq!(
        receipt["status"], "pending_approval",
        "integer ids are normalized: {receipt}"
    );
    let unknown = common::mcp_call(
        &app,
        &cleanup,
        "orders_force_delete",
        json!({ "target_ids": [id], "input": {} }),
    )
    .await;
    assert_eq!(unknown["error"]["code"], "validation_failed", "{unknown}");
    let direct = common::mcp_call(&app, &cleanup, "orders_restore", json!({ "target_ids": [id] })).await;
    assert_eq!(direct["error"]["code"], "not_found", "{direct}");
    let listed = common::mcp_call(&app, &cleanup, "orders_list", json!({ "trashed": "only" })).await;
    assert_eq!(listed["data"].as_array().map(Vec::len), Some(1), "{listed}");
    let bad = common::mcp_call(&app, &cleanup, "orders_list", json!({ "trashed": "all" })).await;
    assert_eq!(bad["error"]["code"], "validation_failed");
    let soft = common::mcp_call(&app, &admin_agent, "articles_list", json!({ "trashed": "only" })).await;
    assert_eq!(soft["error"]["code"], "validation_failed");
}

#[laravel::test(app = app)]
async fn labels_name_trashed_targets_only_for_actors_with_trash_access(app: Application) {
    let admin = admin(&app).await;
    let make = |name: &'static str| {
        let app = &app;
        let admin = admin.clone();
        async move {
            let response = app
                .post(format!("{API}/resources/vendors"))
                .token(&admin)
                .json(json!({ "name": name }))
                .await;
            response.assert_status(201);
            response.json()["data"]["id"].clone()
        }
    };
    let live = make("Live Co").await;
    let gone = make("Gone Co").await;
    for vendor in [&live, &gone] {
        let response = app
            .post(format!("{API}/resources/orders"))
            .token(&admin)
            .json(json!({ "number": format!("V-{vendor}"), "status": "pending", "vendor_id": vendor }))
            .await;
        response.assert_status(201);
    }
    app.delete(format!("{API}/resources/vendors/records/{gone}"))
        .token(&admin)
        .await
        .assert_status(204);
    let labels = |raw: String| {
        let app = &app;
        async move {
            let response = app.get(format!("{API}/resources/orders")).token(&raw).await;
            response.assert_ok();
            response.json()["labels"]["vendor_id"].clone()
        }
    };
    let by_admin = labels(admin.clone()).await;
    assert_eq!(by_admin[live.to_string()], "Live Co");
    assert_eq!(
        by_admin[gone.to_string()],
        "Gone Co",
        "admins have trash access on vendors"
    );
    let ops = token(&app, "user:5", ActorKind::Human, &["ops"]).await;
    let by_ops = labels(ops).await;
    assert_eq!(by_ops[live.to_string()], "Live Co");
    assert!(by_ops.get(gone.to_string()).is_none(), "{by_ops}");

    // A Deleted list of orders still labels its live vendor.
    for row in app.get(format!("{API}/resources/orders")).token(&admin).await.json()["data"]
        .as_array()
        .unwrap()
    {
        trash(&app, &admin, &row["id"].to_string()).await.assert_status(204);
    }
    let deleted = app
        .get(format!("{API}/resources/orders?trashed=only"))
        .token(&admin)
        .await;
    assert_eq!(deleted.json()["labels"]["vendor_id"][live.to_string()], "Live Co");
}
