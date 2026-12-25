//! The preflight CRUD dry run. The real call's own checks, in its order, and nothing
//! written: no row, no audit entry, no lock.

use crate::common;

use backroom::prelude::*;
use backroom::{BackroomResult, Minted};
use laravel::testing::prelude::*;
use serde_json::json;

const API: &str = "/api/admin/v2";

fn app() -> Application {
    common::configure_with(common::panel()).create()
}

async fn audit_rows(app: &Application) -> u64 {
    app.scope(async move || laravel::db::table("backroom_audit_logs").count().await)
        .await
        .expect("read")
}

async fn title_of(app: &Application, id: i64) -> Option<String> {
    app.scope(async move || {
        laravel::db::table("articles")
            .filter(laravel::db::col("id").eq(id))
            .value::<String>("title")
            .await
    })
    .await
    .expect("read")
}

async fn mint(app: &Application, token: Token) -> BackroomResult<Minted> {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
}

#[laravel::test(app = app)]
async fn an_update_dry_run_reports_the_change_and_writes_nothing(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let draft = common::article(&app, "Old", "draft").await;
    let before = audit_rows(&app).await;
    let reply = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&admin)
        .json(json!({ "title": "New" }))
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["status"], "dry_run");
    assert_eq!(body["op"], "update");
    assert_eq!(
        body["changes"],
        json!([{ "field": "title", "before": "Old", "after": "New" }])
    );
    assert_eq!(body["changes_hidden"], 0);
    assert_eq!(body["confirmation"], false);
    assert!(body.get("refused").is_none(), "{body}");
    assert_eq!(title_of(&app, draft.id).await.as_deref(), Some("Old"));
    assert_eq!(audit_rows(&app).await, before);

    // The version check and validation answer as the real call would.
    let stale = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&admin)
        .header("if-match", "\"nope\"")
        .json(json!({ "title": "New" }))
        .await;
    assert_eq!(stale.status(), 409, "{}", stale.text());
    let invalid = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&admin)
        .json(json!({ "status": "lost" }))
        .await;
    assert_eq!(invalid.status(), 422, "{}", invalid.text());
    assert_eq!(audit_rows(&app).await, before);
}

#[laravel::test(app = app)]
async fn create_and_delete_dry_runs_leave_the_table_alone(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let draft = common::article(&app, "Keep", "draft").await;
    let created = app
        .post(format!("{API}/resources/articles/dry-run"))
        .token(&admin)
        .json(json!({ "title": "Fresh", "status": "draft" }))
        .await;
    assert_eq!(created.status(), 200, "{}", created.text());
    assert_eq!(created.json()["op"], "create");
    let changes = created.json()["changes"].to_string();
    assert!(changes.contains("Fresh") && !changes.contains("before"), "{changes}");
    let missing = app
        .post(format!("{API}/resources/articles/dry-run"))
        .token(&admin)
        .json(json!({ "title": "Fresh" }))
        .await;
    assert_eq!(missing.status(), 422, "{}", missing.text());

    let deleted = app
        .delete(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&admin)
        .await;
    assert_eq!(deleted.status(), 200, "{}", deleted.text());
    assert_eq!(deleted.json()["op"], "delete");
    assert_eq!(deleted.json()["changes"], json!([]));
    assert!(deleted.json()["trashes"].is_boolean(), "{}", deleted.text());
    assert_eq!(title_of(&app, draft.id).await.as_deref(), Some("Keep"));
    let count = app
        .scope(async move || laravel::db::table("articles").count().await)
        .await
        .expect("read");
    assert_eq!(count, 1);
    let gone = app
        .delete(format!("{API}/resources/articles/records/999999/dry-run"))
        .token(&admin)
        .await;
    assert_eq!(gone.status(), 404, "{}", gone.text());
}

#[laravel::test(app = app)]
async fn a_field_the_actor_cant_read_answers_as_the_real_call(app: Application) {
    let moderator = common::token(&app, "user:1", ActorKind::Human, &["moderator"]).await;
    let draft = common::article(&app, "Old", "draft").await;
    let admin = common::token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    // `internal_notes` reads for admins only; an admin sees the change.
    let reply = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&admin)
        .json(json!({ "internal_notes": "psst" }))
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert!(reply.text().contains("psst"), "{}", reply.text());
    // A moderator gets the real call's answer, word for word but the trace.
    let path = format!("{API}/resources/articles/records/{}", draft.id);
    let dry = app
        .patch(format!("{path}/dry-run"))
        .token(&moderator)
        .json(json!({ "internal_notes": "psst" }))
        .await;
    let real = app
        .patch(path)
        .token(&moderator)
        .json(json!({ "internal_notes": "psst" }))
        .await;
    assert_eq!(dry.status(), real.status(), "{}", dry.text());
    assert_eq!(dry.json()["error"]["fields"], real.json()["error"]["fields"]);
}

#[laravel::test(app = app)]
async fn the_mode_reports_a_confirmation_and_read_only_is_refused(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let draft = common::article(&app, "Old", "draft").await;
    let careful = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let raw = careful.secret.expose().to_owned();
    let dry = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&raw)
        .json(json!({ "title": "New" }))
        .await;
    assert_eq!(dry.status(), 200, "{}", dry.text());
    assert!(dry.json()["refused"].is_null(), "{}", dry.text());
    assert_eq!(dry.json()["changes"][0]["after"], "New");
    let real = app
        .patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .json(json!({ "title": "New" }))
        .await;
    assert_eq!(real.status(), 200, "{}", real.text());
    // A hard delete waits for the owner.
    let delete = app
        .delete(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&raw)
        .await;
    assert_eq!(delete.json()["confirmation"], true, "{}", delete.text());

    let reader = common::token_with(&app, "agent:reader", ActorKind::Agent, &["admin"], true).await;
    let refused = app
        .patch(format!("{API}/resources/articles/records/{}/dry-run", draft.id))
        .token(&reader)
        .json(json!({ "title": "New" }))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
}

#[laravel::test(app = app)]
async fn mcp_and_acting_take_the_same_dry_run(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let draft = common::article(&app, "Old", "draft").await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    for name in ["articles_create", "articles_update", "articles_delete"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect("listed");
        assert_eq!(
            tool["inputSchema"]["properties"]["dry_run"]["type"], "boolean",
            "{tool}"
        );
    }
    let dry = common::mcp_call(
        &app,
        &admin_agent,
        "articles_update",
        json!({ "id": draft.id.to_string(), "title": "New", "dry_run": true }),
    )
    .await;
    assert_eq!(dry["status"], "dry_run", "{dry}");
    assert_eq!(dry["changes"][0]["after"], "New");
    let dry = common::mcp_call(
        &app,
        &admin_agent,
        "articles_delete",
        json!({ "id": draft.id.to_string(), "dry_run": true }),
    )
    .await;
    assert_eq!(dry["op"], "delete", "{dry}");
    assert_eq!(title_of(&app, draft.id).await.as_deref(), Some("Old"));

    let ada = common::user(&app, "ada@example.com", "admin").await;
    let acting = mint(
        &app,
        Token::delegated(ada.id, "full").roles(["admin"]).mode(AccessMode::Full),
    )
    .await
    .expect("minted")
    .acting;
    let id = draft.id.to_string();
    let dry = app
        .scope(async move || {
            acting
                .resource("articles")
                .update_dry_run(&id, json!({ "title": "Newer" }), None)
                .await
        })
        .await
        .expect("dry run");
    assert_eq!(dry.op, "update");
    assert_eq!(dry.changes[0]["after"], "Newer");
    assert_eq!(title_of(&app, draft.id).await.as_deref(), Some("Old"));
}
