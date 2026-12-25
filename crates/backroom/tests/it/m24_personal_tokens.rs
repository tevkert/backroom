//! Personal tokens. A person who isn't a token admin mints delegated tokens for their
//! own agents, from their own browser session, under the panel's caps.

use crate::common;
use crate::m18b_impersonation::Browser;

use backroom::prelude::*;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The Bearer API.
const API: &str = "/api/admin/v2";
/// The session API.
const WEB: &str = "/admin/api/v2";

fn app() -> Application {
    common::configure_with(common::panel().personal_tokens(|p| {
        p.roles(["editor", "support"])
            .max_mode(AccessMode::Standard)
            .max_per_user(2)
    }))
    .create()
}

fn ask(name: &str, key: &str) -> Value {
    json!({ "name": name, "roles": ["editor"], "idempotency_key": key })
}

async fn mint(app: &Application, browser: &Browser, body: Value) -> TestResponse {
    browser.post(app, "/tokens", body).await
}

#[laravel::test(app = app)]
async fn a_person_mints_a_standard_token_for_their_own_agent(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["can_manage_tokens"], false, "{schema}");
    let personal = &schema["actor"]["personal_tokens"];
    assert_eq!(personal["roles"], json!(["editor"]), "{schema}");
    assert_eq!(personal["max_mode"], "standard");
    assert_eq!(personal["max_ttl_seconds"], 90 * 86_400);
    assert_eq!(personal["max_per_user"], 2);

    let minted = mint(&app, &browser, ask("My Bot!", "k1")).await;
    assert_eq!(minted.status(), 201, "{}", minted.text());
    let token = &minted.json()["data"]["token"];
    let owner = format!("user:{}", ada.id);
    assert_eq!(token["on_behalf_of"], json!(owner));
    assert_eq!(token["actor_id"], json!(format!("agent:{owner}/my-bot")));
    assert_eq!(token["actor_kind"], "agent");
    assert_eq!(token["access_mode"], "standard");
    assert!(token["expires_at"].is_string(), "{token}");
    assert!(
        minted.json()["reveal"]["value"]
            .as_str()
            .is_some_and(|raw| raw.starts_with("bkrm_"))
    );

    // The same key again replays as `409`, with no second token.
    let again = mint(&app, &browser, ask("My Bot!", "k1")).await;
    assert_eq!(again.status(), 409, "{}", again.text());
    let listed = browser.get(&app, "/tokens").await;
    assert_eq!(
        listed.json()["data"].as_array().map(Vec::len),
        Some(1),
        "{}",
        listed.text()
    );

    // The audit log has the mint, by the person.
    let audited = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("token.minted"))
                .count()
                .await
        })
        .await
        .expect("read");
    assert_eq!(audited, 1);
}

#[laravel::test(app = app)]
async fn personal_tokens_need_the_persons_own_session(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let raw = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["editor"]).await;
    let schema = app.get(format!("{API}/schema")).token(&raw).await;
    assert!(schema.json()["actor"]["personal_tokens"].is_null(), "{}", schema.text());
    let refused = app
        .post(format!("{API}/tokens"))
        .token(&raw)
        .json(ask("Bot", "k1"))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());

    // A person without a configured role, and an admin, get no personal rules.
    let eve = common::user(&app, "eve@example.com", "viewer").await;
    let browser = Browser::sign_in(&app, &eve).await;
    assert_eq!(mint(&app, &browser, ask("Bot", "k1")).await.status(), 403);
    let bob = common::user(&app, "bob@example.com", "admin,editor").await;
    let mut browser = Browser::sign_in(&app, &bob).await;
    let schema = browser.refresh(&app).await;
    assert!(schema["actor"]["personal_tokens"].is_null(), "{schema}");
    assert_eq!(schema["actor"]["can_manage_tokens"], true);
}

#[laravel::test(app = app)]
async fn a_personal_mint_stays_inside_the_caps(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let refused = |reply: &TestResponse, status: u16, field: &str| {
        assert_eq!(reply.status(), status, "{}", reply.text());
        assert!(reply.text().contains(field), "{}", reply.text());
    };
    // A role outside the panel's list, or one the person lacks.
    for role in ["admin", "support"] {
        let reply = mint(
            &app,
            &browser,
            json!({ "name": "Bot", "roles": [role], "idempotency_key": role }),
        )
        .await;
        refused(&reply, 403, role);
    }
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "access_mode": "full", "idempotency_key": "m" }),
    )
    .await;
    refused(&reply, 422, "access_mode");
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "expires_at": "2000-01-01T00:00:00Z", "idempotency_key": "e1" }),
    )
    .await;
    refused(&reply, 422, "expires_at");
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "expires_at": "2999-01-01T00:00:00Z", "idempotency_key": "e2" }),
    )
    .await;
    refused(&reply, 422, "expires_at");
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "claims": { "team": "a" }, "idempotency_key": "c" }),
    )
    .await;
    refused(&reply, 422, "claims");
    let reply = mint(&app, &browser, json!({ "name": "Bot", "roles": ["editor"] })).await;
    refused(&reply, 422, "idempotency_key");
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "actor_kind": "human", "idempotency_key": "k" }),
    )
    .await;
    assert_eq!(reply.status(), 422, "{}", reply.text());

    // `standard` is within the cap.
    let reply = mint(
        &app,
        &browser,
        json!({ "name": "Bot", "roles": ["editor"], "access_mode": "standard", "idempotency_key": "a" }),
    )
    .await;
    assert_eq!(reply.status(), 201, "{}", reply.text());
    assert_eq!(reply.json()["data"]["token"]["access_mode"], "standard");
}

#[laravel::test(app = app)]
async fn a_person_holds_at_most_the_limit_and_revokes_only_their_own(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let cy = common::user(&app, "cy@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let first = mint(&app, &browser, ask("One", "k1")).await.json()["data"]["token"]["id"].clone();
    assert_eq!(mint(&app, &browser, ask("Two", "k2")).await.status(), 201);
    let over = mint(&app, &browser, ask("Three", "k3")).await;
    assert_eq!(over.status(), 409, "{}", over.text());
    assert!(over.text().contains("Revoke one first"), "{}", over.text());

    // Another person neither sees nor revokes Ada's tokens.
    let other = Browser::sign_in(&app, &cy).await;
    let listed = other.get(&app, "/tokens").await;
    assert_eq!(listed.json()["data"], json!([]), "{}", listed.text());
    let id = first.as_str().expect("an id").to_owned();
    let refused = other.send(app.delete(format!("{WEB}/tokens/{id}"))).await;
    assert_eq!(refused.status(), 404, "{}", refused.text());

    let revoked = browser.send(app.delete(format!("{WEB}/tokens/{id}"))).await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());
    assert!(revoked.json()["data"]["revoked_at"].is_string(), "{}", revoked.text());
    assert_eq!(mint(&app, &browser, ask("Three", "k4")).await.status(), 201);
}

async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn boot_checks_the_personal_token_caps() {
    let panel = || BackroomPanel::new("main").admin_roles(["admin"]);
    let error = boot_error(panel().personal_tokens(|p| p)).await;
    assert!(error.contains("names no role"), "{error}");
    let error =
        boot_error(panel().personal_tokens(|p| p.roles(["editor"]).max_ttl(std::time::Duration::from_secs(60)))).await;
    assert!(error.contains("max_ttl"), "{error}");
    let error = boot_error(panel().personal_tokens(|p| p.roles(["editor"]).max_per_user(0))).await;
    assert!(error.contains("max_per_user"), "{error}");
}

fn uncapped() -> Application {
    common::configure_with(common::panel().personal_tokens(|p| p.roles(["editor"]))).create()
}

/// Without `.max_mode(..)` a person may choose `full`; a request that names no mode gets
/// `standard`.
#[laravel::test(app = uncapped)]
async fn a_panel_that_names_no_cap_offers_every_mode(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["personal_tokens"]["max_mode"], "full", "{schema}");
    for (name, asked, given) in [("a", None, "standard"), ("b", Some("full"), "full")] {
        let mut body = ask(name, name);
        if let Some(mode) = asked {
            body["access_mode"] = mode.into();
        }
        let minted = mint(&app, &browser, body).await;
        assert_eq!(minted.status(), 201, "{}", minted.text());
        assert_eq!(minted.json()["data"]["token"]["access_mode"], given);
    }
}
