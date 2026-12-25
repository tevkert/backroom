//! The security kernel end to end on SQLite, through the Bearer API.

use crate::common;

use crate::common::{article, count, token};
use backroom::ActorKind;
use backroom::security::tokens;
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

#[laravel::test(app = common::create)]
async fn unauthenticated_requests_get_401_without_metadata(app: Application) {
    for path in [
        "/schema",
        "/resources/articles",
        "/resources/nope",
        // The relation route.
        "/resources/articles/records/1/relations/tags",
    ] {
        let response = app.get(format!("{API}{path}")).await;
        response
            .assert_unauthorized()
            .assert_json_path("error.code", "unauthenticated");
        assert!(response.json().get("resources").is_none());
    }
    app.get(format!("{API}/schema"))
        .token("bkrm_forged")
        .await
        .assert_unauthorized();
    app.get(format!("{API}/schema"))
        .token("not-even-a-backroom-token")
        .await
        .assert_unauthorized();
}

#[laravel::test(app = common::create)]
async fn revoked_tokens_are_rejected(app: Application) {
    let raw = token(&app, "agent:bot", ActorKind::Agent, &["moderator"]).await;
    app.get(format!("{API}/schema")).token(&raw).await.assert_ok();

    let hash = tokens::hash_token(&raw);
    app.scope(async move || {
        let id: Option<String> = laravel::db::table(tokens::TABLE)
            .filter(laravel::db::col("token_hash").eq(hash.as_str()))
            .value("id")
            .await?;
        tokens::revoke_trusted(&id.expect("token row"))
            .await
            .map_err(backroom::BackroomError::into_laravel)
    })
    .await
    .expect("revoked");
    app.get(format!("{API}/schema")).token(&raw).await.assert_unauthorized();
}

#[laravel::test(app = common::create)]
async fn the_default_policy_denies_everything(app: Application) {
    let admin = token(&app, "agent:ops", ActorKind::Agent, &["admin"]).await;
    article(&app, "Hello", "draft").await;
    app.get(format!("{API}/resources/locked"))
        .token(&admin)
        .await
        .assert_forbidden();
    app.get(format!("{API}/resources/locked/records/1"))
        .token(&admin)
        .await
        .assert_forbidden();
    // Denied resources are absent from the schema.
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let slugs: Vec<&str> = schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|res| res["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, ["articles", "system-health", "opaque"]);
}

#[laravel::test(app = common::create)]
async fn empty_scopes_and_unfilterable_stores_fail_closed(app: Application) {
    article(&app, "Hello", "draft").await;
    let broken = token(&app, "agent:broken", ActorKind::Agent, &["broken"]).await;
    app.get(format!("{API}/resources/articles"))
        .token(&broken)
        .await
        .assert_forbidden();

    let ops = token(&app, "service:ops", ActorKind::Service, &["ops"]).await;
    app.get(format!("{API}/resources/system-health"))
        .token(&ops)
        .await
        .assert_forbidden();
    app.get(format!("{API}/resources/system-health/records/db"))
        .token(&ops)
        .await
        .assert_forbidden();

    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    app.get(format!("{API}/resources/system-health"))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_path("data.0.status", "ok");
}

#[laravel::test(app = common::create)]
async fn agents_never_see_human_only_fields(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    // Even an `admin`-role agent can't read a field that is human_only.
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let response = app
        .get(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&agent)
        .await;
    response
        .assert_ok()
        .assert_json_path("data.title", "Draft")
        .assert_json_missing_path("data.internal_notes")
        .assert_json_missing_path("data.secret_token");

    let human = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.get(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&human)
        .await
        .assert_json_path("data.internal_notes", "confidential")
        // Undeclared columns never leave the store.
        .assert_json_missing_path("data.secret_token");

    // The agent's schema hides the field entirely.
    let schema = app.get(format!("{API}/schema")).token(&agent).await.json();
    let fields: Vec<&str> = schema["resources"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["x-admin"]["name"].as_str().unwrap())
        .collect();
    assert!(!fields.contains(&"internal_notes"));
}

#[laravel::test(app = common::create)]
async fn row_scope_applies_to_every_operation(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let published = article(&app, "Live", "published").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;

    let page = app.get(format!("{API}/resources/articles")).token(&moderator).await;
    page.assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.title", "Draft")
        .assert_json_path("total", 1);

    app.get(format!("{API}/resources/articles/records/{}", published.id))
        .token(&moderator)
        .await
        .assert_not_found();
    app.patch(format!("{API}/resources/articles/records/{}", published.id))
        .token(&moderator)
        .json(json!({ "title": "Hijacked" }))
        .await
        .assert_not_found();
    app.delete(format!("{API}/resources/articles/records/{}", published.id))
        .token(&moderator)
        .await
        .assert_not_found();

    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&moderator)
        .json(json!({ "title": "Edited draft" }))
        .await
        .assert_ok()
        .assert_json_path("data.title", "Edited draft");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Live'").await,
        1
    );
    app.delete(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&moderator)
        .await
        .assert_no_content();
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles").await, 1);
}

#[laravel::test(app = common::create)]
async fn post_write_scope_checks_roll_back(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;

    // Moving a row out of scope is refused and rolled back.
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&moderator)
        .json(json!({ "title": "Sneaky", "status": "published" }))
        .await
        .assert_forbidden();
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM articles WHERE status = 'draft' AND title = 'Draft'"
        )
        .await,
        1
    );

    // Creating a row outside the scope is refused and rolled back.
    app.post(format!("{API}/resources/articles"))
        .token(&moderator)
        .json(json!({ "title": "Born published", "status": "published" }))
        .await
        .assert_forbidden();
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles").await, 1);

    // No `ok` audit rows survived the rollbacks; the denials were recorded outside them.
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'ok'").await,
        0
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        2
    );

    // In-scope creates succeed, for a moderator who may set the status.
    let editor = token(&app, "user:8", ActorKind::Human, &["moderator", "editor"]).await;
    app.post(format!("{API}/resources/articles"))
        .token(&editor)
        .json(json!({ "title": "New draft", "status": "draft" }))
        .await
        .assert_created()
        .assert_json_path("data.status", "draft");
}

#[laravel::test(app = common::create)]
async fn filters_sorts_and_searches_only_use_readable_flagged_fields(app: Application) {
    article(&app, "Alpha", "draft").await;
    article(&app, "Beta", "in_review").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;
    let agent = token(&app, "agent:mod", ActorKind::Agent, &["moderator"]).await;
    let list = |query: &str| format!("{API}/resources/articles?{query}");

    for raw in [&moderator, &agent] {
        // Hidden field: no filtering, sorting, or null-probing.
        app.get(list("filter[internal_notes][contains]=conf"))
            .token(raw)
            .await
            .assert_forbidden();
        app.get(list("filter[internal_notes][null]=true"))
            .token(raw)
            .await
            .assert_forbidden();
        app.get(list("sort=-internal_notes"))
            .token(raw)
            .await
            .assert_forbidden();
        // Readable but not flagged.
        app.get(list("filter[created_at][gt]=2020-01-01T00:00:00Z"))
            .token(raw)
            .await
            .assert_forbidden();
        app.get(list("sort=status")).token(raw).await.assert_forbidden();
        // Unknown fields look exactly like hidden ones.
        app.get(list("filter[nope]=1")).token(raw).await.assert_forbidden();
    }

    app.get(list("filter[status]=in_review"))
        .token(&agent)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.title", "Beta");
    app.get(list("sort=-title"))
        .token(&agent)
        .await
        .assert_ok()
        .assert_json_path("data.0.title", "Beta");
    app.get(list("q=alp"))
        .token(&agent)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.title", "Alpha");

    // Admins may filter on the restricted field.
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.get(list("filter[internal_notes][contains]=conf"))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_count_at("data", 2);
}

#[laravel::test(app = common::create)]
async fn agents_never_write_human_only_fields(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let agent = token(&app, "agent:mod", ActorKind::Agent, &["moderator"]).await;
    let url = format!("{API}/resources/articles/records/{}", draft.id);

    app.patch(&url)
        .token(&agent)
        .json(json!({ "status": "in_review" }))
        .await
        .assert_forbidden();
    app.patch(&url)
        .token(&agent)
        .json(json!({ "internal_notes": "x" }))
        .await
        .assert_unprocessable();
    app.patch(&url)
        .token(&agent)
        .json(json!({ "nope": 1 }))
        .await
        .assert_unprocessable();
    app.patch(&url)
        .token(&agent)
        .json(json!({ "id": 99 }))
        .await
        .assert_forbidden();
    app.patch(&url)
        .token(&agent)
        .json(json!({ "title": "Agent edit" }))
        .await
        .assert_ok();
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM articles WHERE title = 'Agent edit' AND status = 'draft'"
        )
        .await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn writes_commit_together_with_their_redacted_audit_row(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&admin)
        .json(json!({ "title": "Renamed" }))
        .await
        .assert_ok();

    app.assert_database_has(
        "backroom_audit_logs",
        json!({ "event": "resource.updated", "outcome": "ok", "actor_id": "user:1", "surface": "api", "resource_slug": "articles", "record_id": draft.id.to_string() }),
    )
    .await;
    let laravel::db::Json(after): laravel::db::Json<serde_json::Value> = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("resource.updated"))
                .value("after")
                .await
        })
        .await
        .expect("query")
        .expect("audit row");
    assert_eq!(after["title"], "Renamed");
    assert_eq!(after["internal_notes"], "[REDACTED]");
    assert!(after.get("secret_token").is_none());

    app.delete(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&admin)
        .await
        .assert_no_content();
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles").await, 0);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.deleted' AND outcome = 'ok'"
        )
        .await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn read_only_tokens_never_write(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let request = common::token_request(&app, "agent:viewer", ActorKind::Agent, &["admin"])
        .await
        .access_mode(backroom::AccessMode::ReadOnly);
    let raw = app
        .scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_ok();
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .json(json!({ "title": "x" }))
        .await
        .assert_forbidden();
    app.delete(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .await
        .assert_forbidden();
}

#[laravel::test(app = common::create)]
async fn input_is_validated_before_any_write(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.post(format!("{API}/resources/articles"))
        .token(&admin)
        .json(json!({ "title": "Bad", "status": "archived" }))
        .await
        .assert_unprocessable()
        .assert_json_path("error.code", "validation_failed");
    app.post(format!("{API}/resources/articles"))
        .token(&admin)
        .header("content-type", "application/json")
        .body("[1,2]")
        .await
        .assert_unprocessable();
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles").await, 0);
}
