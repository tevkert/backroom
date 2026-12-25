//! Regression tests for early approval and action fixes.

use crate::common;

use crate::common::{article, token};
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";
const MCP: &str = "/api/admin/mcp";

/// A store that ignores pagination and filtering and always returns `rows` rows.
struct FixedStore {
    rows: usize,
}

impl ResourceStore for FixedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let data = (0..self.rows)
                .map(|n| json!({ "id": format!("row-{n}"), "status": if n == 0 { "ok" } else { "degraded" }, "kind": "x" }))
                .collect();
            Ok(ListPage::new(data, q.page, q.per_page, None))
        })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { Ok(Some(json!({ "id": id, "status": "ok", "kind": "x" }))) })
    }
    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut row = data;
            row.insert("id".into(), json!("new"));
            Ok(Value::Object(row))
        })
    }
}

struct Fixed {
    slug: &'static str,
    rows: usize,
    writable: bool,
}

impl Resource for Fixed {
    type Store = FixedStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Fixed"
    }
    fn plural_label(&self) -> &'static str {
        "Fixed"
    }
    fn fields(&self) -> Vec<FieldDef> {
        let kind = FieldDef::new("kind", FieldType::Enum(vec!["x".into(), "y".into()]));
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("status", FieldType::String),
            if self.writable { kind } else { kind.read_only() },
        ]
    }
    fn store(&self) -> &Self::Store {
        Box::leak(Box::new(FixedStore { rows: self.rows }))
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

struct Writable;

impl ResourceStore for Writable {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true)
    }
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        s: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        FixedStore { rows: 1 }.list_owned(ctx, q, s)
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut row = data;
            row.insert("id".into(), json!("new"));
            Ok(Value::Object(row))
        })
    }
}

trait ListOwned {
    fn list_owned<'a>(
        self,
        ctx: &'a AdminContext,
        q: ListQuery,
        s: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>>;
}

impl ListOwned for FixedStore {
    fn list_owned<'a>(
        self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            Ok(ListPage::new(
                (0..self.rows)
                    .map(|n| json!({ "id": format!("row-{n}"), "kind": "x" }))
                    .collect(),
                q.page,
                q.per_page,
                None,
            ))
        })
    }
}

struct Notes;

impl Resource for Notes {
    type Store = Writable;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        "Notes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("kind", FieldType::Enum(vec!["x".into(), "y".into()])).required(),
            FieldDef::new("ref", FieldType::Relation(RelationDef::new("bulk", "status"))).nullable(),
            FieldDef::new("ref2", FieldType::Relation(RelationDef::new("paged", "status"))).nullable(),
            FieldDef::new("count", FieldType::Integer).nullable(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &Writable
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn panel() -> BackroomPanel {
    common::panel()
        .resource(Fixed {
            slug: "bulk",
            rows: 150,
            writable: false,
        })
        .resource(Fixed {
            slug: "order",
            rows: 1,
            writable: false,
        })
        .resource(Fixed {
            slug: "order_items",
            rows: 1,
            writable: false,
        })
        .resource(Notes)
        .resource(Paged)
}

/// Honors paging, ignores filters: 20 labels sorting before `Zebra`, then `Zebra`.
struct PagedStore;

impl ResourceStore for PagedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).paginate(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let all: Vec<Value> = (0..20)
                .map(|n| json!({ "id": format!("p{n}"), "status": format!("a{n:02}") }))
                .chain([json!({ "id": "pz", "status": "Zebra" })])
                .collect();
            let start = usize::try_from((q.page.max(1) - 1) * q.per_page).unwrap();
            let data = all
                .into_iter()
                .skip(start)
                .take(usize::try_from(q.per_page).unwrap())
                .collect();
            Ok(ListPage::new(data, q.page, q.per_page, Some(21)))
        })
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

struct Paged;

impl Resource for Paged {
    type Store = PagedStore;

    fn slug(&self) -> &'static str {
        "paged"
    }
    fn label(&self) -> &'static str {
        "Paged"
    }
    fn plural_label(&self) -> &'static str {
        "Paged"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("status", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &PagedStore
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn create() -> Application {
    common::configure_with(panel()).create()
}

async fn rpc(app: &Application, raw: &str, method: &str, params: Value) -> TestResponse {
    app.post(MCP)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await
}

async fn read_only_token(app: &Application, roles: &[&str]) -> String {
    let request = MintRequest::new("viewer", ActorKind::Agent)
        .actor_id("agent:viewer")
        .roles(roles.iter().copied())
        .read_only(true);
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .unwrap()
        .secret
        .expose()
        .to_owned()
}

#[laravel::test(app = common::create)]
async fn discovery_never_lists_actions_the_kernel_refuses(app: Application) {
    let viewer = read_only_token(&app, &["moderator"]).await;
    let tools = rpc(&app, &viewer, "tools/list", json!({})).await.json();
    let names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    for mutating in [
        "articles_action_touch",
        "articles_action_publish",
        "articles_action_purge",
    ] {
        assert!(
            !names.iter().any(|name| name == mutating),
            "{mutating} listed: {names:?}"
        );
    }
    let schema = app.get(format!("{API}/schema")).token(&viewer).await.json();
    assert_eq!(
        schema["resources"][0]["actions"],
        json!([]),
        "{}",
        schema["resources"][0]["actions"]
    );
}

#[laravel::test(app = create)]
async fn tools_dispatch_by_exact_name(app: Application) {
    let admin = token(&app, "agent:ops", ActorKind::Agent, &["admin"]).await;
    let result = rpc(
        &app,
        &admin,
        "tools/call",
        json!({ "name": "order_items_list", "arguments": {} }),
    )
    .await
    .json();
    assert_eq!(result["result"]["isError"], false, "{result}");
}

#[laravel::test(app = common::create)]
async fn origins_on_other_ports_are_rejected(app: Application) {
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let response = app
        .post(MCP)
        .token(&agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .header("origin", "http://localhost:9999")
        .await;
    assert_eq!(response.status().as_u16(), 403, "{}", response.text());
    let same = app
        .post(MCP)
        .token(&agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .header("origin", "http://localhost")
        .await;
    same.assert_ok();
}

#[laravel::test(app = create)]
async fn writes_are_validated_against_field_definitions(app: Application) {
    let admin = token(&app, "user:ops", ActorKind::Human, &["admin"]).await;
    for invalid in [
        json!({}),
        json!({ "count": 1 }),
        json!({ "kind": "z" }),
        json!({ "kind": 5 }),
        json!({ "kind": null }),
        json!({ "kind": "x", "ref": { "a": 1 } }),
    ] {
        app.post(format!("{API}/resources/notes"))
            .token(&admin)
            .json(invalid.clone())
            .await
            .assert_unprocessable();
    }
    app.post(format!("{API}/resources/notes"))
        .token(&admin)
        .json(json!({ "kind": "y", "count": 2.0 }))
        .await
        .assert_created()
        .assert_json_path_where("data.count", |count: serde_json::Value| count.is_i64() && count == 2);
}

#[laravel::test(app = create)]
async fn exports_and_options_honor_store_capabilities(app: Application) {
    let admin = token(&app, "user:ops", ActorKind::Human, &["admin"]).await;
    let jsonl = app
        .get(format!("{API}/resources/bulk/export?format=jsonl"))
        .token(&admin)
        .await;
    jsonl.assert_ok();
    assert_eq!(jsonl.text().lines().count(), 150);

    app.get(format!("{API}/resources/notes/options?field=ref&q=missing"))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_count_at("data", 0);
    app.get(format!("{API}/resources/notes/options?field=ref&limit=5"))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_count_at("data", 5);
    app.get(format!("{API}/resources/notes/options?field=ref&q=OK"))
        .token(&admin)
        .await
        .assert_json_count_at("data", 1);
    app.get(format!("{API}/resources/notes/options?field=ref2&q=zebra"))
        .token(&admin)
        .await
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.label", "Zebra");
}

#[laravel::test(app = common::create)]
async fn options_require_access_to_the_source_resource(app: Application) {
    let editor = token(&app, "user:9", ActorKind::Human, &["editor"]).await;
    app.get(format!("{API}/resources/articles/options?field=related_id"))
        .token(&editor)
        .await
        .assert_forbidden();
}

#[laravel::test(app = common::create)]
async fn terminal_replays_answer_200(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let moderator = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let human_admin = token(&app, "user:42", ActorKind::Human, &["admin"]).await;
    let body = json!({ "target_ids": [draft.id.to_string()], "idempotency_key": "k1" });
    let first = app
        .post(format!("{API}/resources/articles/actions/publish"))
        .token(&moderator)
        .json(body.clone())
        .await;
    first.assert_status(202);
    let id = first.json()["approval_id"].as_str().unwrap().to_owned();
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(&human_admin)
        .json(json!({}))
        .await
        .assert_ok();
    app.post(format!("{API}/resources/articles/actions/publish"))
        .token(&moderator)
        .json(body)
        .await
        .assert_ok()
        .assert_json_path("status", "executed");
}

#[laravel::test(app = common::create)]
async fn audit_filters_ignore_empty_parameters_and_reject_bad_numbers(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&admin)
        .json(json!({ "title": "x" }))
        .await
        .assert_ok();
    app.get(format!("{API}/audit?resource=articles&actor="))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1);
    app.get(format!("{API}/audit?page=abc"))
        .token(&admin)
        .await
        .assert_unprocessable();
    let editor = token(&app, "user:9", ActorKind::Human, &["editor"]).await;
    app.get(format!("{API}/audit?page=abc"))
        .token(&editor)
        .await
        .assert_forbidden();
    app.get(format!("{API}/approvals?status="))
        .token(&admin)
        .await
        .assert_ok();
    app.get(format!("{API}/approvals?limit=x"))
        .token(&admin)
        .await
        .assert_unprocessable();
}

#[laravel::test]
async fn colliding_tool_names_stop_the_application_from_booting() {
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(BackroomPanel::new("clash").resource(Fixed {
                slug: "approvals",
                rows: 1,
                writable: false,
            }));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("approvals_list") || error.contains("approvals_get"),
        "{error}"
    );
}
