//! The split JSON API — session (cookie + CSRF) and Bearer mounts with identical handlers.

use crate::common;

use crate::common::{article, count, token, user};
use backroom::ActorKind;
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

#[laravel::test(app = common::create)]
async fn the_session_api_uses_a_real_encrypted_cookie_and_csrf_token(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin = user(&app, "admin@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();

    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema
        .assert_ok()
        .assert_json_path("actor.id", format!("user:{}", admin.id));
    let csrf = schema
        .cookie("XSRF-TOKEN")
        .expect("the web group sets the XSRF-TOKEN cookie");

    let url = format!("/admin/api/v2/resources/articles/records/{}", draft.id);
    app.patch(&url)
        .with_cookies_from(&login)
        .header("sec-fetch-site", "cross-site")
        .json(json!({ "title": "Forged" }))
        .await
        .assert_status(403)
        .assert_header("x-csrf-error", "token-mismatch");
    app.patch(&url)
        .with_cookies_from(&login)
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", "wrong")
        .json(json!({ "title": "Forged" }))
        .await
        .assert_status(403)
        .assert_header("x-csrf-error", "token-mismatch");
    app.patch(&url)
        .with_cookies_from(&login)
        .header("sec-fetch-site", "cross-site")
        .header("x-csrf-token", &csrf)
        .json(json!({ "title": "Edited in the SPA" }))
        .await
        .assert_ok()
        .assert_json_path("data.title", "Edited in the SPA");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Forged'").await,
        0
    );
    app.assert_database_has(
        "backroom_audit_logs",
        json!({ "event": "resource.updated", "surface": "web" }),
    )
    .await;
}

#[laravel::test(app = common::create)]
async fn schema_etags_vary_by_actor_and_answer_304(app: Application) {
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let first = app.get(format!("{API}/schema")).token(&admin).await;
    first.assert_ok().assert_header("cache-control", "private, no-cache");
    let etag = first.header("etag").expect("etag").to_owned();

    app.get(format!("{API}/schema"))
        .token(&admin)
        .header("if-none-match", &etag)
        .await
        .assert_status(304);
    let other = app.get(format!("{API}/schema")).token(&agent).await;
    assert_ne!(other.header("etag"), Some(etag.as_str()));
    let actions: Vec<serde_json::Value> = other.json()["resources"][0]["actions"].as_array().unwrap().clone();
    let names: Vec<&str> = actions.iter().map(|action| action["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"publish"), "{names:?}");
    assert!(actions[0]["input_schema"]["$schema"].is_string());
}

/// `GET /schema` through the whole application with each `If-None-Match` as its own header line,
/// as a proxy or the CLI sends it.
async fn schema_with(app: &Application, token: &str, lines: &[&str]) -> (u16, Option<String>, String) {
    use tower::ServiceExt;
    let mut request = laravel::axum::http::Request::builder()
        .method("GET")
        .uri(format!("{API}/schema"))
        .header("host", "localhost")
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {token}"));
    for line in lines {
        request = request.header("if-none-match", *line);
    }
    let mut request = request.body(laravel::axum::body::Body::empty()).expect("a request");
    request
        .extensions_mut()
        .insert(laravel::axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))));
    let response = app.clone().into_router().oneshot(request).await.expect("a response");
    let status = response.status().as_u16();
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = laravel::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    (status, etag, String::from_utf8_lossy(&bytes).into_owned())
}

/// A proxy that compresses the reply (Nginx's `gzip on`) weakens its tag to `W/"…"`; the CLI and the
/// SPA then revalidate with that form. Any form of the same tag, on any line or in any list, is the
/// same manifest; a malformed one never is. The tag sent back stays strong.
#[laravel::test(app = common::create)]
async fn a_weakened_schema_tag_still_revalidates(app: Application) {
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let (status, etag, _) = schema_with(&app, &admin, &[]).await;
    assert_eq!(status, 200);
    let etag = etag.expect("an etag");
    assert!(etag.starts_with('"') && etag.ends_with('"'), "a strong tag: {etag}");
    let weak = format!("W/{etag}");

    let same: [&[&str]; 7] = [
        &[&etag],
        &[&weak],
        &[&format!("\"other\", {weak}")],
        &[&format!("\"a,b\", {weak}")],
        &[&format!("W/\"x\",{etag}")],
        &["\"other\"", &weak],
        &["*"],
    ];
    for lines in same {
        let (status, tag, body) = schema_with(&app, &admin, lines).await;
        assert_eq!(status, 304, "{lines:?}");
        assert_eq!(tag.as_deref(), Some(etag.as_str()), "{lines:?}: the strong tag");
        assert!(body.is_empty(), "{lines:?}: no body");
    }

    let bare = etag.trim_matches('"').to_owned();
    // The field must parse whole: a stray byte beside a tag, or a malformed line beside a valid
    // one, matches nothing.
    let other: [&[&str]; 15] = [
        &[&format!("{weak}junk")],
        &[&format!("\"stale\"{etag}")],
        &["\"stale\"*"],
        &[&format!("\"stale\" {etag}")],
        &[&format!("*, {etag}")],
        &["*", "\"other\""],
        &["\"stale\"*", &etag],
        &[&bare],
        &[&format!("W/{bare}")],
        &[&format!("w/{etag}")],
        &[&format!("\"{bare}")],
        &[&format!("W/ {etag}")],
        &["\"a,*,b\""],
        &["\"other\""],
        &["\"\""],
    ];
    for lines in other {
        let (status, tag, body) = schema_with(&app, &admin, lines).await;
        assert_eq!(status, 200, "{lines:?}");
        assert_eq!(tag.as_deref(), Some(etag.as_str()), "{lines:?}");
        assert!(body.contains("\"actor\""), "{lines:?}: the manifest");
    }
}

/// A weak validator never satisfies a write's precondition, even one naming the current version.
#[laravel::test(app = common::create)]
async fn a_weak_write_precondition_is_still_refused(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let url = format!("{API}/resources/articles/records/{}", draft.id);
    let read = app.get(&url).token(&admin).await;
    read.assert_ok();
    let version = read.json()["version"].as_str().expect("a version").to_owned();
    app.patch(&url)
        .token(&admin)
        .header("if-match", format!("W/\"{version}\""))
        .json(json!({ "title": "Weakly guarded" }))
        .await
        .assert_status(422);
    app.patch(&url)
        .token(&admin)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "title": "Guarded" }))
        .await
        .assert_ok();
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Weakly guarded'").await,
        0
    );
}

#[laravel::test(app = common::create)]
async fn agents_with_admin_roles_still_cannot_mint_tokens_or_approve(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let moderator = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let agent_admin = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let human_admin = token(&app, "user:42", ActorKind::Human, &["admin"]).await;

    app.post(format!("{API}/tokens"))
        .token(&agent_admin)
        .json(json!({ "name": "escalate", "actor_id": "agent:x", "actor_kind": "agent", "roles": ["admin"] }))
        .await
        .assert_forbidden();
    app.get(format!("{API}/tokens"))
        .token(&agent_admin)
        .await
        .assert_forbidden();
    app.get(format!("{API}/audit"))
        .token(&agent_admin)
        .await
        .assert_forbidden();
    app.get(format!("{API}/audit")).token(&human_admin).await.assert_ok();
    app.get(format!("{API}/audit"))
        .token(&moderator)
        .await
        .assert_forbidden();

    let receipt = app
        .post(format!("{API}/resources/articles/actions/publish"))
        .token(&moderator)
        .json(json!({ "target_ids": [draft.id.to_string()], "input": {} }))
        .await;
    receipt
        .assert_status(202)
        .assert_json_path("status", "pending_approval");
    let id = receipt.json()["approval_id"].as_str().unwrap().to_owned();

    // An agent sees only its own approvals, whatever its roles: another's is `404`.
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(&agent_admin)
        .json(json!({}))
        .await
        .assert_not_found();
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'published'").await,
        0
    );

    app.post(format!("{API}/approvals/{id}/approve"))
        .token(&human_admin)
        .json(json!({ "reason": "ok" }))
        .await
        .assert_ok()
        .assert_json_path("data.status", "executed");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'published'").await,
        1
    );

    let minted = app
        .post(format!("{API}/tokens"))
        .token(&human_admin)
        .json(json!({ "name": "bot", "label": "bot", "on_behalf_of": "user:42", "actor_kind": "agent", "roles": ["admin"] }))
        .await;
    minted
        .assert_created()
        .assert_json_missing_path("data.token.token_hash");
    let raw = minted.json()["reveal"]["value"].as_str().unwrap().to_owned();
    let token_id = minted.json()["data"]["token"]["id"].as_str().unwrap().to_owned();
    app.get(format!("{API}/schema")).token(&raw).await.assert_ok();
    app.delete(format!("{API}/tokens/{token_id}"))
        .token(&human_admin)
        .await
        .assert_ok();
    app.get(format!("{API}/schema")).token(&raw).await.assert_unauthorized();
}

#[laravel::test(app = common::create)]
async fn relation_options_enforce_the_target_scope(app: Application) {
    article(&app, "Alpha draft", "draft").await;
    article(&app, "Beta live", "published").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let url = format!("{API}/resources/articles/options?field=related_id");

    app.get(&url)
        .token(&moderator)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.label", "Alpha draft");
    app.get(format!("{url}&q=beta"))
        .token(&moderator)
        .await
        .assert_json_count_at("data", 0);
    app.get(&url).token(&agent).await.assert_forbidden();
    app.get(format!("{API}/resources/articles/options?field=title"))
        .token(&moderator)
        .await
        .assert_forbidden();
}

#[laravel::test(app = common::create)]
async fn exports_follow_scope_field_rules_and_neutralize_formulas(app: Application) {
    article(&app, "=HYPERLINK(\"x\")", "draft").await;
    article(&app, "Live", "published").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    let csv = app
        .get(format!("{API}/resources/articles/export?format=csv"))
        .token(&moderator)
        .await;
    csv.assert_ok().assert_header("content-type", "text/csv; charset=utf-8");
    let body = csv.text();
    assert!(
        body.starts_with("id,title,status,related_id,created_at,related_id_label\n"),
        "{body}"
    );
    assert!(body.contains("'=HYPERLINK"), "{body}");
    assert!(!body.contains("Live"), "{body}");
    assert!(!body.contains("internal_notes"));

    let jsonl = app
        .get(format!("{API}/resources/articles/export?format=jsonl"))
        .token(&admin)
        .await;
    jsonl.assert_ok();
    assert_eq!(jsonl.text().lines().count(), 2);
    assert!(jsonl.text().contains("internal_notes"));
    app.get(format!("{API}/resources/locked/export"))
        .token(&admin)
        .await
        .assert_forbidden();
}

#[laravel::test(app = common::create)]
async fn approvals_and_widgets_are_served_through_both_mounts(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin_user = user(&app, "admin@example.com", "admin").await;
    let moderator = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    app.post(format!("{API}/resources/articles/actions/touch"))
        .token(&moderator)
        .json(json!({ "target_ids": [draft.id.to_string()] }))
        .await
        .assert_ok()
        .assert_json_path("status", "completed")
        .assert_json_path("result.touched", 1);
    let receipt = app
        .post(format!("{API}/resources/articles/actions/publish"))
        .token(&moderator)
        .json(json!({ "target_ids": [draft.id.to_string()], "input": { "note": "please" } }))
        .await;
    let id = receipt.json()["approval_id"].as_str().unwrap().to_owned();

    app.get(format!("{API}/approvals"))
        .token(&moderator)
        .await
        .assert_json_count_at("data", 1);
    app.get("/admin/api/v2/approvals")
        .acting_as(&admin_user)
        .await
        .assert_ok()
        .assert_json_path("data.0.id", id.as_str());
    app.post(format!("/admin/api/v2/approvals/{id}/reject"))
        .acting_as(&admin_user)
        .json(json!({ "reason": "not yet" }))
        .await
        .assert_ok()
        .assert_json_path("data.status", "rejected");
    app.get("/admin/api/v2/widgets")
        .acting_as(&admin_user)
        .await
        .assert_ok()
        .assert_json_path("data.0.id", "pending-approvals");
    app.get(format!("{API}/widgets"))
        .token(&moderator)
        .await
        .assert_json_count_at("data", 0);
}
