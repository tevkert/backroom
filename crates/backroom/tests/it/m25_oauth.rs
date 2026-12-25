//! Browser login (PKCE) and MCP OAuth 2.1. Discovery, the consent API, registration, the
//! token and revocation endpoints, audiences, the OAuth-only token branch, and prune.

use crate::common;
use crate::m18b_impersonation::{Browser, set_role};

use backroom::ActorKind;
use backroom::prelude::*;
use base64::Engine as _;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::future::IntoFuture as _;

const ORIGIN: &str = "http://localhost";
/// The panel's path issuer.
const ISSUER: &str = "http://localhost/admin";
const MCP_RESOURCE: &str = "http://localhost/api/admin/mcp";
pub(crate) const API_RESOURCE: &str = "http://localhost/api/admin/v2";
pub(crate) const CLI_REDIRECT: &str = "http://127.0.0.1:4567/callback";
const APP_REDIRECT: &str = "http://127.0.0.1:9000/cb";
const TOKEN: &str = "/admin/oauth/token";
const REGISTER: &str = "/admin/oauth/register";
const REVOKE: &str = "/admin/oauth/revoke";

fn oauth_panel() -> BackroomPanel {
    common::panel().oauth(|o| o.max_per_user(3))
}

fn app() -> Application {
    common::configure_with(oauth_panel()).create()
}

fn plain() -> Application {
    common::configure_with(common::panel()).create()
}

fn closed() -> Application {
    common::configure_with(common::panel().oauth(|o| o.registration(false).roles(["editor"]))).create()
}

fn one_each() -> Application {
    common::configure_with(common::panel().oauth(|o| o.max_per_user(1).registrations_per_source(2).max_clients(2)))
        .create()
}

fn mixed() -> Application {
    common::configure_with(
        common::panel()
            .oauth(|o| o.max_mode(AccessMode::Standard))
            .personal_tokens(|p| p.roles(["editor"]).max_mode(AccessMode::Standard)),
    )
    .create()
}

/// A PKCE pair from `seed`.
pub(crate) struct Pkce {
    pub(crate) verifier: String,
    pub(crate) challenge: String,
}

pub(crate) fn pkce(seed: &str) -> Pkce {
    let verifier = format!("{seed}-{}", "v".repeat(48));
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Pkce { verifier, challenge }
}

/// An authorization query from its pairs.
fn query(pairs: &[(&str, &str)]) -> String {
    let mut out = form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        out.append_pair(key, value);
    }
    out.finish()
}

/// The usual request of `client` to `redirect`, for `resource`.
pub(crate) fn ask(client: &str, redirect: &str, pkce: &Pkce, resource: &str, scope: &str) -> String {
    query(&[
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", redirect),
        ("code_challenge", &pkce.challenge),
        ("code_challenge_method", "S256"),
        ("state", "st4te"),
        ("scope", scope),
        ("resource", resource),
    ])
}

async fn register(app: &Application, body: Value) -> TestResponse {
    app.post(REGISTER).json(body).await
}

/// A public client registered with the loopback redirect.
async fn public_client(app: &Application, name: &str) -> String {
    let reply = register(app, json!({ "redirect_uris": [APP_REDIRECT], "client_name": name })).await;
    assert_eq!(reply.status(), 201, "{}", reply.text());
    reply.json()["client_id"].as_str().expect("a client id").to_owned()
}

async fn view(app: &Application, browser: &Browser, q: &str) -> TestResponse {
    browser.get(app, &format!("/oauth/authorize?{q}")).await
}

async fn decide(app: &Application, browser: &Browser, q: &str, body: Value) -> TestResponse {
    browser.post(app, &format!("/oauth/authorize?{q}"), body).await
}

/// The query pairs of a redirect.
fn pairs_of(redirect: &str) -> std::collections::BTreeMap<String, String> {
    url::Url::parse(redirect)
        .expect("a redirect URL")
        .query_pairs()
        .into_owned()
        .collect()
}

/// Allows `q` and returns the code.
pub(crate) async fn code_for(app: &Application, browser: &Browser, q: &str, body: Value) -> String {
    let reply = decide(app, browser, q, body).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let redirect = reply.json()["redirect"].as_str().expect("a redirect").to_owned();
    let pairs = pairs_of(&redirect);
    assert_eq!(pairs.get("state").map(String::as_str), Some("st4te"), "{redirect}");
    assert_eq!(pairs.get("iss").map(String::as_str), Some(ISSUER), "{redirect}");
    pairs.get("code").expect("a code").clone()
}

async fn exchange(app: &Application, form: &[(&str, &str)]) -> TestResponse {
    app.post(TOKEN).form(form).await
}

pub(crate) fn allow() -> Value {
    json!({ "decision": "allow" })
}

async fn audit(app: &Application, event: &str) -> Vec<Value> {
    let event = event.to_owned();
    app.scope(async move || {
        backroom::audit::AuditLog::query()
            .filter(backroom::audit::AuditLog::event.eq(event))
            .get()
            .await
    })
    .await
    .expect("audit rows")
    .into_iter()
    .map(|row| serde_json::to_value(row).expect("a row"))
    .collect()
}

async fn rows(app: &Application, sql: &str) -> i64 {
    common::count_sql(app, sql.to_owned()).await
}

// --- Discovery ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn discovery_names_every_endpoint_without_nulls(app: Application) {
    let server = app.get("/.well-known/oauth-authorization-server/admin").await;
    assert_eq!(server.status(), 200, "{}", server.text());
    assert_eq!(server.header("access-control-allow-origin"), Some("*"));
    let body = server.json();
    assert_eq!(body["issuer"], ISSUER);
    assert_eq!(body["authorization_endpoint"], "http://localhost/admin/authorize");
    assert_eq!(body["token_endpoint"], "http://localhost/admin/oauth/token");
    assert_eq!(body["registration_endpoint"], "http://localhost/admin/oauth/register");
    assert_eq!(body["revocation_endpoint"], "http://localhost/admin/oauth/revoke");
    assert_eq!(body["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(
        body["scopes_supported"],
        json!(["mode:read_only", "mode:standard", "mode:full"])
    );
    assert_eq!(body["authorization_response_iss_parameter_supported"], true);
    assert!(
        body.as_object()
            .expect("an object")
            .values()
            .all(|value| !value.is_null()),
        "{body}"
    );

    for (path, resource) in [
        ("/.well-known/oauth-protected-resource/api/admin/mcp", MCP_RESOURCE),
        ("/.well-known/oauth-protected-resource/api/admin/v2", API_RESOURCE),
    ] {
        let doc = app.get(path).await;
        assert_eq!(doc.status(), 200, "{path}: {}", doc.text());
        assert_eq!(doc.json()["resource"], resource);
        assert_eq!(doc.json()["authorization_servers"], json!([ISSUER]));
        assert_eq!(doc.json()["resource_name"], "Test Ops");
    }
    // No root documents; every panel's sit under its own path.
    for path in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-protected-resource",
    ] {
        assert_eq!(app.get(path).await.status(), 404, "{path}");
    }
    let preflight = app.request(laravel::http::Method::OPTIONS, TOKEN).await;
    assert_eq!(preflight.status(), 204, "{}", preflight.text());
    assert_eq!(preflight.header("access-control-allow-origin"), Some("*"));
    assert!(preflight.header("access-control-allow-credentials").is_none());
}

#[laravel::test(app = closed)]
async fn discovery_leaves_out_what_is_off(app: Application) {
    let body = app.get("/.well-known/oauth-authorization-server/admin").await.json();
    assert!(body.get("registration_endpoint").is_none(), "{body}");
    let refused = register(&app, json!({ "redirect_uris": [APP_REDIRECT] })).await;
    assert_eq!(refused.status(), 404, "{}", refused.text());
}

#[laravel::test(app = plain)]
async fn nothing_is_served_while_oauth_is_off(app: Application) {
    for path in [
        "/.well-known/oauth-authorization-server/admin",
        "/.well-known/oauth-protected-resource/api/admin/mcp",
    ] {
        assert_eq!(app.get(path).await.status(), 404, "{path}");
    }
    // Nothing is registered there: the SPA's catch-all owns the path, for `GET` only.
    assert_eq!(app.post(TOKEN).form([("grant_type", "x")]).await.status(), 405);
    let unauthenticated = app.get("/api/admin/v2/schema").await;
    assert_eq!(unauthenticated.status(), 401);
    assert!(unauthenticated.header("www-authenticate").is_none());
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("off");
    let reply = view(&app, &browser, &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "")).await;
    assert_eq!(reply.status(), 404, "{}", reply.text());
}

// --- Ingress ------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn each_mount_challenges_with_its_own_metadata(app: Application) {
    let none = app.get("/api/admin/v2/schema").await;
    assert_eq!(none.status(), 401);
    assert_eq!(
        none.header("www-authenticate"),
        Some(
            "Bearer resource_metadata=\"http://localhost/.well-known/oauth-protected-resource/api/admin/v2\", scope=\"mode:read_only\""
        )
    );
    let bad = app.post("/api/admin/mcp").token("bkrm_nope").json(json!({})).await;
    assert_eq!(bad.status(), 401);
    assert_eq!(
        bad.header("www-authenticate"),
        Some(
            "Bearer resource_metadata=\"http://localhost/.well-known/oauth-protected-resource/api/admin/mcp\", scope=\"mode:read_only\", error=\"invalid_token\""
        )
    );
}

// --- Registration -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn registration_keeps_only_allowed_redirects(app: Application) {
    let reply = register(
        &app,
        json!({
            "redirect_uris": [APP_REDIRECT, "https://vscode.dev/redirect"],
            "client_name": "VS Code",
            "grant_types": ["authorization_code", "refresh_token"],
        }),
    )
    .await;
    assert_eq!(reply.status(), 201, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let body = reply.json();
    assert!(
        body["client_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("brc_") && id.len() == 36)
    );
    assert_eq!(body["redirect_uris"], json!([APP_REDIRECT]));
    assert_eq!(body["token_endpoint_auth_method"], "none");
    assert_eq!(body["grant_types"], json!(["authorization_code"]));
    assert!(body.get("client_secret").is_none(), "{body}");

    let refused = register(&app, json!({ "redirect_uris": ["https://evil.test/cb"] })).await;
    assert_eq!(refused.status(), 400);
    assert_eq!(refused.json()["error"], "invalid_redirect_uri");
    let refused = register(
        &app,
        json!({ "redirect_uris": [APP_REDIRECT], "token_endpoint_auth_method": "private_key_jwt" }),
    )
    .await;
    assert_eq!(refused.json()["error"], "invalid_client_metadata");
    // JSON text embedded in embedded JSON text: the parser refuses to nest it.
    let inner = r#"{\"$serde_json::private::RawValue\":\"1\"}"#;
    let refused = app
        .post(REGISTER)
        .header("content-type", "application/json")
        .body(format!(
            r#"{{"redirect_uris":["{APP_REDIRECT}"],"x":{{"$serde_json::private::RawValue":"{inner}"}}}}"#
        ))
        .await;
    assert_eq!(refused.status(), 400, "{}", refused.text());

    let secret = register(
        &app,
        json!({ "redirect_uris": [APP_REDIRECT], "token_endpoint_auth_method": "client_secret_basic" }),
    )
    .await;
    assert_eq!(secret.status(), 201, "{}", secret.text());
    assert!(
        secret.json()["client_secret"]
            .as_str()
            .is_some_and(|s| s.starts_with("brs_"))
    );
    assert_eq!(secret.json()["client_secret_expires_at"], 0);
    assert_eq!(secret.json()["client_name"], "Unnamed app");

    let registered = audit(&app, "oauth.client_registered").await;
    assert_eq!(registered.len(), 2);
    assert!(!registered[1].to_string().contains("brs_"), "{}", registered[1]);
}

fn two_a_source() -> Application {
    common::configure_with(common::panel().oauth(|o| o.registrations_per_source(2))).create()
}

/// Someone with IPv6 has a whole `/64` of addresses, so all of them share one count; the next
/// network has its own. The client keeps the address it registered from.
#[laravel::test(app = two_a_source)]
async fn an_ipv6_network_is_one_source(app: Application) {
    let register = async |ip: &str| {
        let reply = app
            .post(REGISTER)
            .with_ip(ip.parse::<std::net::IpAddr>().expect("an address"))
            .json(json!({ "redirect_uris": [APP_REDIRECT], "client_name": ip }))
            .await;
        reply.status()
    };
    assert_eq!(register("2001:db8:0:1::1").await, 201);
    assert_eq!(register("2001:db8:0:1:ffff::2").await, 201);
    assert_eq!(register("2001:db8:0:1::3").await, 429);
    assert_eq!(register("2001:db8:0:2::1").await, 201);
    let from = rows(
        &app,
        "SELECT COUNT(*) FROM backroom_oauth_clients WHERE source = '2001:db8:0:1:ffff::2'",
    )
    .await;
    assert_eq!(from, 1);
}

#[laravel::test(app = one_each)]
async fn registration_is_limited_per_source_and_by_size(app: Application) {
    let ip = std::net::IpAddr::from([10, 0, 0, 7]);
    for n in 0..2 {
        let reply = app
            .post(REGISTER)
            .with_ip(ip)
            .json(json!({ "redirect_uris": [APP_REDIRECT], "client_name": format!("App {n}") }))
            .await;
        assert_eq!(reply.status(), 201, "{}", reply.text());
    }
    let limited = app
        .post(REGISTER)
        .with_ip(ip)
        .json(json!({ "redirect_uris": [APP_REDIRECT] }))
        .await;
    assert_eq!(limited.status(), 429, "{}", limited.text());
    assert_eq!(limited.json()["error"], "temporarily_unavailable");
    assert!(limited.header("retry-after").is_some());

    // The registry holds two: a third source finds it full (both are under an hour old).
    let full = app
        .post(REGISTER)
        .with_ip(std::net::IpAddr::from([10, 0, 0, 8]))
        .json(json!({ "redirect_uris": [APP_REDIRECT] }))
        .await;
    assert_eq!(full.status(), 400, "{}", full.text());
    assert_eq!(full.json()["error"], "invalid_client_metadata");

    // Once the oldest is over an hour old and never used, it gives way.
    app.scope(async || {
        laravel::db::table("backroom_oauth_clients")
            .filter(laravel::db::col("name").eq("App 0"))
            .update(laravel::db::Values::new().set("created_at", laravel::time::Timestamp::UNIX_EPOCH))
            .await
    })
    .await
    .expect("aged");
    let evicting = app
        .post(REGISTER)
        .with_ip(std::net::IpAddr::from([10, 0, 0, 9]))
        .json(json!({ "redirect_uris": [APP_REDIRECT], "client_name": "App 2" }))
        .await;
    assert_eq!(evicting.status(), 201, "{}", evicting.text());
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_oauth_clients WHERE name = 'App 0'").await,
        0
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_clients").await, 2);
}

// --- Authorization requests ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn requests_refuse_without_a_redirect_until_the_client_and_redirect_are_known(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("a");
    let client = public_client(&app, "App").await;
    for (q, code) in [
        (
            ask("brc_unknown", APP_REDIRECT, &p, MCP_RESOURCE, ""),
            "oauth_invalid_client",
        ),
        (
            ask(&client, "http://127.0.0.1:9000/other", &p, MCP_RESOURCE, ""),
            "oauth_invalid_redirect",
        ),
        (
            ask("backroom-cli", "http://127.0.0.1:4567/other", &p, API_RESOURCE, ""),
            "oauth_invalid_redirect",
        ),
        (
            format!(
                "{}&client_id={client}",
                ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, "")
            ),
            "oauth_invalid_client",
        ),
        (query(&[("client_id", &client)]), "oauth_invalid_redirect"),
    ] {
        let reply = view(&app, &browser, &q).await;
        assert_eq!(reply.status(), 400, "{q}: {}", reply.text());
        assert_eq!(reply.json()["error"]["code"], code, "{q}");
        assert!(reply.json().get("redirect").is_none());
    }

    // A loopback redirect may change its port.
    let moved = view(
        &app,
        &browser,
        &ask(&client, "http://127.0.0.1:9123/cb", &p, MCP_RESOURCE, ""),
    )
    .await;
    assert_eq!(moved.status(), 200, "{}", moved.text());

    // Anything else answers through the redirect.
    let base = ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, "");
    for (q, error) in [
        (
            base.replace("response_type=code", "response_type=token"),
            "unsupported_response_type",
        ),
        (
            base.replace("code_challenge_method=S256", "code_challenge_method=plain"),
            "invalid_request",
        ),
        (base.replace(&p.challenge, "short"), "invalid_request"),
        (format!("{base}&scope=mode%3Afull"), "invalid_request"),
        (base.replace("st4te", &"s".repeat(513)), "invalid_request"),
        (
            base.replace("api%2Fadmin%2Fmcp", "api%2Fadmin%2Fother"),
            "invalid_target",
        ),
        (base.replace("localhost", "elsewhere.test"), "invalid_target"),
    ] {
        let reply = view(&app, &browser, &q).await;
        assert_eq!(reply.status(), 200, "{q}: {}", reply.text());
        let redirect = reply.json()["redirect"].as_str().expect("a redirect").to_owned();
        assert!(redirect.starts_with(APP_REDIRECT), "{redirect}");
        let pairs = pairs_of(&redirect);
        assert_eq!(pairs["error"], error, "{q}");
        assert_eq!(pairs["iss"], ISSUER);
    }
}

#[laravel::test(app = app)]
async fn the_view_describes_the_request(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("v");
    let client = public_client(&app, "Claude").await;
    let reply = view(
        &app,
        &browser,
        &ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, "mode:read_only"),
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let body = reply.json();
    assert_eq!(
        body["client"],
        json!({ "id": client, "name": "Claude", "kind": "registered" })
    );
    assert_eq!(body["redirect_host"], "localhost");
    assert_eq!(body["loopback"], true);
    assert_eq!(body["resource_kind"], "mcp");
    assert_eq!(body["requested_mode"], "read_only");
    assert_eq!(body["max_mode"], "full");
    assert_eq!(body["max_ttl_seconds"], 30 * 86_400);
    assert_eq!(body["default_ttl_seconds"], 30 * 86_400);
    assert_eq!(body["active_count"], 0);
    assert_eq!(body["max_per_user"], 3);
    assert_eq!(body["brand"], "Test Ops");
    assert_eq!(
        pairs_of(body["cancel_redirect"].as_str().expect("cancel"))["error"],
        "access_denied"
    );

    // Every advertised scope at once preselects `standard`, not the highest.
    let all = view(
        &app,
        &browser,
        &ask(
            &client,
            APP_REDIRECT,
            &p,
            MCP_RESOURCE,
            "mode:read_only mode:standard mode:full",
        ),
    )
    .await;
    assert_eq!(all.json()["requested_mode"], "standard");
    // No resource: MCP for a registered client, the API for the CLI.
    let cli = view(
        &app,
        &browser,
        &query(&[
            ("response_type", "code"),
            ("client_id", "backroom-cli"),
            ("redirect_uri", CLI_REDIRECT),
            ("code_challenge", &p.challenge),
            ("code_challenge_method", "S256"),
        ]),
    )
    .await;
    assert_eq!(cli.json()["resource_kind"], "api", "{}", cli.text());
    assert_eq!(cli.json()["client"]["kind"], "cli");
}

#[laravel::test(app = app)]
async fn people_who_may_not_authorize_get_a_cancel_redirect(app: Application) {
    let reader = common::user(&app, "reader@example.com", "editor,readonly").await;
    let browser = Browser::sign_in(&app, &reader).await;
    let p = pkce("r");
    let client = public_client(&app, "App").await;
    let q = ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, "");
    let reply = view(&app, &browser, &q).await;
    assert_eq!(reply.status(), 403, "{}", reply.text());
    assert_eq!(reply.json()["error"]["key"], "refusal.read_only");
    assert_eq!(
        pairs_of(reply.json()["cancel_redirect"].as_str().expect("cancel"))["error"],
        "access_denied"
    );
    let refused = decide(&app, &browser, &q, allow()).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    // Deny works for anyone signed in.
    let denied = decide(&app, &browser, &q, json!({ "decision": "deny" })).await;
    assert_eq!(denied.status(), 200, "{}", denied.text());
    assert_eq!(
        pairs_of(denied.json()["redirect"].as_str().expect("a redirect"))["error"],
        "access_denied"
    );
    assert_eq!(audit(&app, "oauth.denied").await.len(), 1);
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_flows").await, 0);
}

#[laravel::test(app = closed)]
async fn configured_roles_decide_who_may_authorize(app: Application) {
    let eve = common::user(&app, "eve@example.com", "support").await;
    let mut browser = Browser::sign_in(&app, &eve).await;
    assert_eq!(browser.refresh(&app).await["actor"]["oauth"], false);
    let p = pkce("e");
    let reply = view(&app, &browser, &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "")).await;
    assert_eq!(reply.status(), 403, "{}", reply.text());
    assert_eq!(reply.json()["error"]["key"], "refusal.oauth_not_allowed");
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    assert_eq!(browser.refresh(&app).await["actor"]["oauth"], true);
}

#[laravel::test(app = app)]
async fn allow_checks_its_fields(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("f");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    for (body, field) in [
        (json!({ "decision": "allow", "access_mode": "auto" }), "access_mode"),
        (json!({ "decision": "allow", "ttl_seconds": 60 }), "ttl_seconds"),
        (
            json!({ "decision": "allow", "ttl_seconds": 31 * 86_400 }),
            "ttl_seconds",
        ),
        (json!({ "decision": "allow", "name": "bad\u{7}" }), "name"),
        (json!({ "decision": "maybe" }), "decision"),
    ] {
        let reply = decide(&app, &browser, &q, body).await;
        assert_eq!(reply.status(), 422, "{}", reply.text());
        assert!(reply.text().contains(field), "{}", reply.text());
    }
}

// --- The exchange -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_full_exchange_mints_a_bound_delegated_token(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let owner = format!("user:{}", ada.id);
    let browser = Browser::sign_in(&app, &ada).await;
    let client = public_client(&app, "Claude").await;
    let p = pkce("full");
    let q = ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, "mode:read_only");
    let code = code_for(
        &app,
        &browser,
        &q,
        json!({ "decision": "allow", "access_mode": "standard", "ttl_seconds": 7 * 86_400, "name": "Claude at work" }),
    )
    .await;
    assert_eq!(audit(&app, "oauth.authorized").await.len(), 1);

    let reply = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", &client),
            ("redirect_uri", APP_REDIRECT),
            ("resource", MCP_RESOURCE),
        ],
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(reply.header("pragma"), Some("no-cache"));
    let body = reply.json();
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["scope"], "mode:standard");
    assert_eq!(body["expires_in"], 7 * 86_400);
    let raw = body["access_token"].as_str().expect("a token").to_owned();
    assert!(raw.starts_with("bkrm_"));

    // The token acts for Ada as the client's agent, on MCP only.
    let key = &hex::encode(Sha256::digest(client.as_bytes()))[..16];
    let initialize = app
        .post("/api/admin/mcp")
        .token(&raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(initialize.status(), 200, "{}", initialize.text());
    let on_api = app.get("/api/admin/v2/schema").token(&raw).await;
    assert_eq!(on_api.status(), 401, "{}", on_api.text());
    assert!(
        on_api
            .header("www-authenticate")
            .is_some_and(|value| value.contains("api/admin/v2") && value.contains("invalid_token"))
    );

    let listed = browser.get(&app, "/tokens").await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    let token = listed.json()["data"][0].clone();
    assert_eq!(token["actor_id"], json!(format!("agent:{owner}/oauth.{key}")));
    assert_eq!(token["on_behalf_of"], json!(owner));
    assert_eq!(token["name"], "Claude at work");
    assert_eq!(token["access_mode"], "standard");
    assert_eq!(token["roles"], json!(["editor"]));
    assert_eq!(token["oauth_client_id"], json!(client));
    assert_eq!(token["oauth_client_name"], "Claude");
    assert_eq!(token["oauth_resource"], "mcp");

    let minted = audit(&app, "token.minted").await;
    assert_eq!(minted.len(), 1);
    assert_eq!(minted[0]["after"]["via"], "oauth", "{}", minted[0]);
    assert_eq!(minted[0]["actor_id"], json!(owner), "{}", minted[0]);
    assert!(!minted[0].to_string().contains(&raw));

    // The code is spent: a second exchange revokes the token.
    let replay = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", &client),
        ],
    )
    .await;
    assert_eq!(replay.status(), 400, "{}", replay.text());
    assert_eq!(replay.json()["error"], "invalid_grant");
    assert_eq!(
        app.post("/api/admin/mcp").token(&raw).json(json!({})).await.status(),
        401
    );
    assert_eq!(audit(&app, "oauth.code_replayed").await.len(), 1);
}

#[laravel::test(app = app)]
async fn unproven_requesters_leave_the_code_alone(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let client = public_client(&app, "App").await;
    let other = public_client(&app, "Other").await;
    let p = pkce("u");
    let code = code_for(
        &app,
        &browser,
        &ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, ""),
        allow(),
    )
    .await;
    let wrong_verifier = pkce("wrong").verifier;
    for form in [
        vec![
            ("code_verifier", wrong_verifier.as_str()),
            ("client_id", client.as_str()),
        ],
        vec![("code_verifier", p.verifier.as_str()), ("client_id", other.as_str())],
        vec![
            ("code_verifier", p.verifier.as_str()),
            ("client_id", client.as_str()),
            ("redirect_uri", "http://127.0.0.1:9000/elsewhere"),
        ],
    ] {
        let mut form = form;
        form.extend([("grant_type", "authorization_code"), ("code", code.as_str())]);
        let reply = exchange(&app, &form).await;
        assert_eq!(reply.status(), 400, "{}", reply.text());
        assert_eq!(reply.json()["error"], "invalid_grant");
    }
    // The real client still exchanges it.
    let reply = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", &client),
        ],
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
}

#[laravel::test(app = app)]
async fn a_bound_requester_naming_another_resource_burns_the_code(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let client = public_client(&app, "App").await;
    let p = pkce("b");
    let code = code_for(
        &app,
        &browser,
        &ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, ""),
        allow(),
    )
    .await;
    let form = |resource: &'static str| {
        vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", code.clone()),
            ("code_verifier", p.verifier.clone()),
            ("client_id", client.clone()),
            ("resource", resource.to_owned()),
        ]
    };
    let wrong = app.post(TOKEN).form(form(API_RESOURCE)).await;
    assert_eq!(wrong.json()["error"], "invalid_target", "{}", wrong.text());
    let after = app.post(TOKEN).form(form(MCP_RESOURCE)).await;
    assert_eq!(after.json()["error"], "invalid_grant", "{}", after.text());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 0);
}

#[laravel::test(app = app)]
async fn clients_authenticate_one_way_as_they_registered(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let registered = register(
        &app,
        json!({ "redirect_uris": [APP_REDIRECT], "token_endpoint_auth_method": "client_secret_basic" }),
    )
    .await
    .json();
    let id = registered["client_id"].as_str().expect("id").to_owned();
    let secret = registered["client_secret"].as_str().expect("secret").to_owned();
    let basic = |id: &str, secret: &str| {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{id}:{secret}"))
        )
    };
    let p = pkce("c");
    let code = code_for(&app, &browser, &ask(&id, APP_REDIRECT, &p, MCP_RESOURCE, ""), allow()).await;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", p.verifier.as_str()),
    ];

    let anonymous = app.post(TOKEN).form(form).await;
    assert_eq!(anonymous.status(), 401, "{}", anonymous.text());
    assert_eq!(anonymous.json()["error"], "invalid_client");
    let wrong = app
        .post(TOKEN)
        .header("authorization", basic(&id, "brs_wrong"))
        .form(form)
        .await;
    assert_eq!(wrong.status(), 401);
    assert!(
        wrong
            .header("www-authenticate")
            .is_some_and(|value| value.starts_with("Basic"))
    );
    let posted = app
        .post(TOKEN)
        .form(
            [
                form.as_slice(),
                &[("client_id", id.as_str()), ("client_secret", secret.as_str())],
            ]
            .concat(),
        )
        .await;
    assert_eq!(posted.status(), 401, "the wrong method: {}", posted.text());
    let mixed = app
        .post(TOKEN)
        .header("authorization", basic(&id, &secret))
        .form([form.as_slice(), &[("client_secret", secret.as_str())]].concat())
        .await;
    assert_eq!(mixed.status(), 400, "{}", mixed.text());
    assert_eq!(mixed.json()["error"], "invalid_request");
    let unknown = app
        .post(TOKEN)
        .form([form.as_slice(), &[("client_id", "brc_nobody")]].concat())
        .await;
    assert_eq!(unknown.status(), 401);

    // Basic alone, as the MCP SDK sends it.
    let ok = app
        .post(TOKEN)
        .header("authorization", basic(&id, &secret))
        .form(form)
        .await;
    assert_eq!(ok.status(), 200, "{}", ok.text());
    let raw = ok.json()["access_token"].as_str().expect("token").to_owned();

    // Revocation authenticates and binds the client the same way.
    let other = public_client(&app, "Other").await;
    let foreign = app
        .post(REVOKE)
        .form([("token", raw.as_str()), ("client_id", other.as_str())])
        .await;
    assert_eq!(foreign.status(), 200, "{}", foreign.text());
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NULL").await,
        1
    );
    let unauthenticated = app.post(REVOKE).form([("token", raw.as_str())]).await;
    assert_eq!(unauthenticated.status(), 401);
    let missing = app
        .post(REVOKE)
        .header("authorization", basic(&id, &secret))
        .form([("x", "y")])
        .await;
    assert_eq!(missing.status(), 400);
    let revoked = app
        .post(REVOKE)
        .header("authorization", basic(&id, &secret))
        .form([("token", raw.as_str())])
        .await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NULL").await,
        0
    );
    let audited = audit(&app, "token.revoked").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0]["after"]["via"], "oauth");
}

#[laravel::test(app = one_each)]
async fn the_limit_holds_at_consent_and_at_exchange(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let (first, second) = (pkce("one"), pkce("two"));
    let q1 = ask("backroom-cli", CLI_REDIRECT, &first, API_RESOURCE, "");
    let q2 = ask("backroom-cli", CLI_REDIRECT, &second, API_RESOURCE, "");
    // Two codes before any exchange: the second exchange is over the limit.
    let c1 = code_for(&app, &browser, &q1, allow()).await;
    let c2 = code_for(&app, &browser, &q2, allow()).await;
    let cli = |code: &str, verifier: &str| {
        vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", code.to_owned()),
            ("code_verifier", verifier.to_owned()),
            ("client_id", "backroom-cli".to_owned()),
        ]
    };
    assert_eq!(app.post(TOKEN).form(cli(&c1, &first.verifier)).await.status(), 200);
    let over = app.post(TOKEN).form(cli(&c2, &second.verifier)).await;
    assert_eq!(over.json()["error"], "invalid_grant", "{}", over.text());

    // The view says so, and Allow is refused.
    let shown = view(&app, &browser, &q1).await;
    assert_eq!(shown.status(), 200, "{}", shown.text());
    assert_eq!(shown.json()["active_count"], 1);
    let refused = decide(&app, &browser, &q1, allow()).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(refused.json()["error"]["key"], "refusal.oauth_limit");
}

#[laravel::test(app = app)]
async fn codes_are_rate_limited_per_person(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("rate");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    for _ in 0..20 {
        assert_eq!(decide(&app, &browser, &q, allow()).await.status(), 200);
    }
    let limited = decide(&app, &browser, &q, allow()).await;
    assert_eq!(limited.status(), 429, "{}", limited.text());
}

#[laravel::test(app = app)]
async fn an_owner_who_lost_access_gets_no_token(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("lost");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    set_role(&app, &ada, "editor,readonly").await;
    let reply = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", "backroom-cli"),
        ],
    )
    .await;
    assert_eq!(reply.json()["error"], "invalid_grant", "{}", reply.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_oauth_flows WHERE consumed_at IS NOT NULL"
        )
        .await,
        1,
        "the code is burned"
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 0);
}

#[laravel::test(app = mixed)]
async fn identities_derive_from_the_client_and_oauth_labels_are_reserved(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let mut ids = Vec::new();
    for seed in ["x", "y"] {
        let client = public_client(&app, "Same Name").await;
        let p = pkce(seed);
        let code = code_for(
            &app,
            &browser,
            &ask(&client, APP_REDIRECT, &p, MCP_RESOURCE, ""),
            allow(),
        )
        .await;
        let reply = exchange(
            &app,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &p.verifier),
                ("client_id", &client),
            ],
        )
        .await;
        assert_eq!(reply.status(), 200, "{}", reply.text());
    }
    for token in browser.get(&app, "/tokens").await.json()["data"]
        .as_array()
        .expect("tokens")
    {
        ids.push(token["actor_id"].as_str().expect("an id").to_owned());
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 2, "{ids:?}");

    // A personal mint can't take an `oauth.` label, and OAuth tokens leave its slots alone.
    let refused = browser
        .post(
            &app,
            "/tokens",
            json!({ "name": "Sneaky", "label": "oauth.cli", "roles": ["editor"], "idempotency_key": "k" }),
        )
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(refused.text().contains("oauth."), "{}", refused.text());
    let minted = browser
        .post(
            &app,
            "/tokens",
            json!({ "name": "Mine", "roles": ["editor"], "idempotency_key": "k2" }),
        )
        .await;
    assert_eq!(minted.status(), 201, "{}", minted.text());
}

/// A panel branded "Acme", in English and in the Russian backroom ships.
fn branded() -> Application {
    common::configure_with(
        common::panel()
            .brand("Acme")
            .language("ru")
            .oauth(|o| o.max_mode(AccessMode::Standard)),
    )
    .create()
}

/// The built-in CLI client names no product on a branded panel: the consent request, the
/// defaulted connection name, the Tokens page and a revoked token's record show a neutral
/// "command-line application" in the viewer's language, and a name the person typed is kept as
/// typed.
#[laravel::test(app = branded)]
async fn the_cli_client_names_no_product_in_any_language(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let no_product = |text: &str| assert!(!text.to_lowercase().contains("backroom"), "{text}");
    for (language, name) in [("en", "Command-line application"), ("ru", "Консольное приложение")] {
        let p = pkce(&format!("brand-{language}"));
        let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
        let shown = browser
            .get(&app, &format!("/oauth/authorize?{q}"))
            .header("accept-language", language)
            .await;
        assert_eq!(shown.status(), 200, "{}", shown.text());
        let consent = shown.json();
        assert_eq!(consent["client"]["kind"], "cli", "{consent}");
        assert_eq!(consent["client"]["name"], name, "{consent}");
        assert_eq!(consent["brand"], "Acme", "{consent}");
        no_product(consent["client"]["name"].as_str().unwrap_or_default());

        // Allow without a name: the connection takes the client's name in this language.
        let allowed = browser
            .post(&app, &format!("/oauth/authorize?{q}"), allow())
            .header("accept-language", language)
            .await;
        assert_eq!(allowed.status(), 200, "{}", allowed.text());
        let redirect = allowed.json()["redirect"].as_str().expect("a redirect").to_owned();
        let code = pairs_of(&redirect).get("code").expect("a code").clone();
        let reply = exchange(
            &app,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &p.verifier),
                ("client_id", "backroom-cli"),
            ],
        )
        .await;
        assert_eq!(reply.status(), 200, "{}", reply.text());
    }
    // A name the person typed stays as typed.
    let p = pkce("brand-typed");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let code = code_for(
        &app,
        &browser,
        &q,
        json!({ "decision": "allow", "name": "Ada's laptop" }),
    )
    .await;
    let reply = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", "backroom-cli"),
        ],
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());

    for (language, client) in [("en", "Command-line application"), ("ru", "Консольное приложение")]
    {
        let listed = browser.get(&app, "/tokens").header("accept-language", language).await;
        assert_eq!(listed.status(), 200, "{}", listed.text());
        let tokens = listed.json()["data"].as_array().expect("tokens").clone();
        let mut names: Vec<&str> = tokens
            .iter()
            .map(|token| token["name"].as_str().unwrap_or_default())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["Ada's laptop", "Command-line application", "Консольное приложение"]
        );
        for token in &tokens {
            assert_eq!(token["oauth_client_name"], client, "{token}");
            // The client's id is the protocol's, and stays.
            assert_eq!(token["oauth_client_id"], "backroom-cli", "{token}");
            no_product(token["name"].as_str().unwrap_or_default());
            no_product(token["oauth_client_name"].as_str().unwrap_or_default());
        }
    }

    // Revoking one replies with its record as the list shows it, in the viewer's language.
    let listed = browser.get(&app, "/tokens").await.json()["data"].clone();
    for (token, (language, client)) in listed
        .as_array()
        .expect("tokens")
        .iter()
        .zip([("ru", "Консольное приложение"), ("en", "Command-line application")])
    {
        let id = token["id"].as_str().expect("an id");
        let revoked = browser
            .send(app.delete(format!("/admin/api/v2/tokens/{id}")))
            .header("accept-language", language)
            .await;
        assert_eq!(revoked.status(), 200, "{}", revoked.text());
        let record = &revoked.json()["data"];
        assert_eq!(record["id"], id, "{record}");
        assert_eq!(record["oauth_client_name"], client, "{record}");
        assert!(record["revoked_at"].is_string(), "{record}");
    }
}

// --- The OAuth-only token branch ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn people_see_and_revoke_their_own_connections_even_read_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("own");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let reply = exchange(
        &app,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &p.verifier),
            ("client_id", "backroom-cli"),
        ],
    )
    .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    set_role(&app, &ada, "editor,readonly").await;
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["has_oauth_tokens"], true, "{schema}");
    assert_eq!(schema["actor"]["oauth"], false);
    let listed = browser.get(&app, "/tokens").await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    let token = listed.json()["data"][0].clone();
    assert_eq!(token["oauth_client_name"], "Command-line application");
    let id = token["id"].as_str().expect("an id").to_owned();
    let revoked = browser.send(app.delete(format!("/admin/api/v2/tokens/{id}"))).await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());

    // A token minted by hand isn't in this branch.
    let other = common::user(&app, "bo@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &other).await;
    assert_eq!(browser.get(&app, "/tokens").await.json()["data"], json!([]));
    let refused = browser.send(app.delete(format!("/admin/api/v2/tokens/{id}"))).await;
    assert_eq!(refused.status(), 404, "{}", refused.text());
}

// --- The shell ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_shell_is_never_framed_and_guests_come_back_to_the_request(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let shell = app
        .get("/admin/authorize?client_id=backroom-cli")
        .with_cookies_from(&browser.login)
        .await;
    assert_eq!(shell.status(), 200, "{}", shell.text());
    assert_eq!(shell.header("x-frame-options"), Some("DENY"));
    assert_eq!(shell.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(shell.header("content-security-policy"), Some("frame-ancestors 'none'"));
    let guest = app.get("/admin/authorize?client_id=backroom-cli&state=x").await;
    assert!(
        guest.status() == 302 || guest.status() == 401,
        "{}: {}",
        guest.status(),
        guest.text()
    );
}

// --- Prune --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn prune_drops_old_flows_windows_and_unused_clients(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let stale = public_client(&app, "Stale").await;
    let fresh = public_client(&app, "Fresh").await;
    let p = pkce("prune");
    code_for(
        &app,
        &browser,
        &ask(&fresh, APP_REDIRECT, &p, MCP_RESOURCE, ""),
        allow(),
    )
    .await;
    code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let epoch = laravel::time::Timestamp::UNIX_EPOCH;
    let (stale_id, fresh_id) = (stale.clone(), fresh.clone());
    app.scope(async move || {
        use laravel::db::{Values, col, table};
        table("backroom_oauth_clients")
            .filter(col("id").is_in(vec![stale_id, fresh_id]))
            .update(Values::new().set("created_at", epoch))
            .await?;
        table("backroom_oauth_flows")
            .filter(col("client_id").eq("backroom-cli"))
            .update(Values::new().set("expires_at", epoch))
            .await?;
        table("backroom_quotas")
            .filter(col("name").eq("oauth_codes"))
            .update(Values::new().set("window_start", 0_i64))
            .await
    })
    .await
    .expect("aged");
    app.command("backroom:prune").await.assert_successful();
    // The stale client went; the fresh one holds a live code and stays.
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_clients").await, 1);
    assert_eq!(
        rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_oauth_clients WHERE id = '{fresh}'")
        )
        .await,
        1
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_flows").await, 1);
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'oauth_codes'").await,
        0
    );
    let _ = stale;
}

/// A client nobody ever used goes 24 hours after it registered, whatever `--days` says; a client
/// that was used follows the history cutoff, 90 days by default.
#[laravel::test(app = app)]
async fn prune_drops_an_unused_client_after_a_day_and_keeps_a_used_one_to_the_cutoff(app: Application) {
    let unused = public_client(&app, "Unused").await;
    let young = public_client(&app, "Young").await;
    let used = public_client(&app, "Used").await;
    let (unused_id, young_id, used_id) = (unused.clone(), young.clone(), used.clone());
    app.scope(async move || {
        use laravel::db::{Values, col, table};
        let ago = |hours: u64| {
            laravel::now()
                .timestamp()
                .checked_sub(std::time::Duration::from_secs(hours * 3600))
                .unwrap()
        };
        for (id, created) in [(&unused_id, 25), (&young_id, 23), (&used_id, 40 * 24)] {
            table("backroom_oauth_clients")
                .filter(col("id").eq(id.as_str()))
                .update(Values::new().set("created_at", ago(created)))
                .await?;
        }
        table("backroom_oauth_clients")
            .filter(col("id").eq(used_id.as_str()))
            .update(Values::new().set("last_used_at", ago(25)))
            .await
    })
    .await
    .expect("aged");
    app.command("backroom:prune").await.assert_successful();
    let left = |id: String| {
        let app = &app;
        async move {
            rows(
                app,
                &format!("SELECT COUNT(*) FROM backroom_oauth_clients WHERE id = '{id}'"),
            )
            .await
        }
    };
    assert_eq!(left(unused).await, 0, "a never-used client 25 hours old");
    assert_eq!(left(young).await, 1, "a never-used client 23 hours old");
    assert_eq!(left(used).await, 1, "a client last used 25 hours ago");
}

// --- Races (committed, on every database) -------------------------------------------------------

fn on_scratch(max_per_user: u32) -> Application {
    common::configure_on(
        common::panel().oauth(move |o| o.max_per_user(max_per_user)),
        &common::scratch().leave(),
    )
    .create()
}

fn racing() -> Application {
    on_scratch(5)
}

fn racing_at_one() -> Application {
    on_scratch(1)
}

#[laravel::test(app = racing)]
async fn two_exchanges_of_one_code_leave_no_token(app: Application) {
    app.command("migrate").await.assert_successful();
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("race");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", p.verifier.as_str()),
        ("client_id", "backroom-cli"),
    ];
    let (a, b) = tokio::join!(
        app.post(TOKEN).form(form).into_future(),
        app.post(TOKEN).form(form).into_future()
    );
    let mut statuses = [a.status(), b.status()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400], "{} / {}", a.text(), b.text());
    // The loser saw the winner's committed token and revoked it.
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 1);
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NULL").await,
        0
    );
}

#[laravel::test(app = racing_at_one)]
async fn two_codes_at_limit_one_mint_once(app: Application) {
    app.command("migrate").await.assert_successful();
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let (one, two) = (pkce("one"), pkce("two"));
    let c1 = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &one, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let c2 = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &two, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let form = |code: &str, verifier: &str| {
        vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", code.to_owned()),
            ("code_verifier", verifier.to_owned()),
            ("client_id", "backroom-cli".to_owned()),
        ]
    };
    let (f1, f2) = (form(&c1, &one.verifier), form(&c2, &two.verifier));
    let (a, b) = tokio::join!(
        app.post(TOKEN).form(&f1).into_future(),
        app.post(TOKEN).form(&f2).into_future()
    );
    let minted = [a.status(), b.status()].iter().filter(|status| **status == 200).count();
    assert_eq!(minted, 1, "{} / {}", a.text(), b.text());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 1);
}

// --- Download grants ----------------------------------------------------------------------------

fn files() -> Application {
    use crate::m17_files_fixtures as fx;
    common::configure_with(fx::panel(|u| u.mcp_inline(1024))).create()
}

async fn file_call(app: &Application, token: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "products_file", "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"]["structuredContent"]["error"].clone()
}

/// Laravel's language each time a panel resolves whom a token acts for.
type Heard = std::sync::Mutex<Vec<String>>;

/// `panel` in an app whose own language is Russian, noting in `heard` what its resolver speaks.
fn listening(panel: BackroomPanel, heard: &'static Heard) -> Application {
    let panel = panel.language("ru").actor_resolver(move |user_id| {
        heard.lock().expect("heard").push(laravel::lang::locale());
        common::token_user(user_id)
    });
    common::configure_with(panel).with_envs([("APP_LOCALE", "ru")]).create()
}

/// The resolver ran since the last look, in English each time.
fn assert_english(heard: &Heard) {
    let heard = std::mem::take(&mut *heard.lock().expect("heard"));
    assert!(
        !heard.is_empty() && heard.iter().all(|locale| locale == "en"),
        "{heard:?}"
    );
}

static HEARD_BY_FILES: Heard = Heard::new(Vec::new());

fn listening_files() -> Application {
    listening(
        crate::m17_files_fixtures::panel(|u| u.mcp_inline(1024)),
        &HEARD_BY_FILES,
    )
}

/// A token speaks English from before the app says whose it is: on a call, and on the download link
/// the call answers with.
#[laravel::test(app = listening_files)]
async fn a_tokens_owner_is_resolved_in_english(app: Application) {
    use crate::m17_files_fixtures::{self as fx, png, products, set};
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    app.scope(async move || disk.put("legacy/big.png", png(2000)).await)
        .await
        .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    HEARD_BY_FILES.lock().expect("heard").clear();
    let error = file_call(&app, &admin_agent, json!({ "id": 2, "field": "image" })).await;
    assert_english(&HEARD_BY_FILES);
    let path = error["download_url"].as_str().expect("a download URL")[ORIGIN.len()..].to_owned();
    assert_eq!(app.get(&path).await.status(), 200);
    assert_english(&HEARD_BY_FILES);
}

static HEARD_BY_CLIENTS: Heard = Heard::new(Vec::new());

fn listening_clients() -> Application {
    listening(oauth_panel(), &HEARD_BY_CLIENTS)
}

/// So does a client that trades its code for a token.
#[laravel::test(app = listening_clients)]
async fn a_codes_owner_is_resolved_in_english(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    common::ensure_token_user(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("english");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let code = code_for(&app, &browser, &q, allow()).await;
    HEARD_BY_CLIENTS.lock().expect("heard").clear();
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", &p.verifier),
        ("client_id", "backroom-cli"),
    ];
    let reply = exchange(&app, &form).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_english(&HEARD_BY_CLIENTS);
}

#[laravel::test(app = files)]
async fn too_large_files_come_with_a_short_lived_download_url(app: Application) {
    use crate::m17_files_fixtures::{self as fx, png, products, set};
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let (big, other) = (png(2000), png(3000));
    let (writer, a, b) = (disk.clone(), big.clone(), other.clone());
    app.scope(async move || {
        writer.put("legacy/big.png", a).await?;
        writer.put("legacy/other.png", b).await
    })
    .await
    .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;

    let error = file_call(&app, &admin_agent, json!({ "id": 2, "field": "image" })).await;
    assert_eq!(error["code"], "too_large", "{error}");
    assert_eq!(error["route"], "/api/admin/v2/resources/products/records/2/files/image");
    assert!(error["expires_at"].is_string(), "{error}");
    let url = error["download_url"].as_str().expect("a download URL").to_owned();
    let path = url.strip_prefix(ORIGIN).expect("on the panel's origin").to_owned();
    assert!(path.starts_with("/api/admin/files/"), "{path}");

    // The URL alone serves the file, more than once, as an attachment.
    for _ in 0..2 {
        let served = app.get(&path).await;
        assert_eq!(served.status(), 200, "{}", served.text());
        assert_eq!(served.header("referrer-policy"), Some("no-referrer"));
        assert!(
            served
                .header("content-disposition")
                .is_some_and(|value| value.starts_with("attachment"))
        );
        assert_eq!(served.header("content-length"), Some(big.len().to_string().as_str()));
    }
    let downloaded = audit(&app, "file.downloaded").await;
    assert_eq!(downloaded.len(), 2);
    assert!(
        !downloaded[0].to_string().contains(&path[17..]),
        "no secret in {}",
        downloaded[0]
    );
    assert_eq!(app.get("/api/admin/files/nope").await.status(), 404);

    // A replaced attachment, a lost permission, a revoked token or the clock: `404`.
    set(&app, 2, "image", "legacy/other.png").await;
    assert_eq!(app.get(&path).await.status(), 404);
    set(&app, 2, "image", "legacy/big.png").await;
    assert_eq!(app.get(&path).await.status(), 200);
    common::register_token_user_in(&app, "user:1", &["viewer"]).await;
    assert_eq!(app.get(&path).await.status(), 404);
    common::register_token_user_in(&app, "user:1", &["admin"]).await;
    assert_eq!(app.get(&path).await.status(), 200);
    let epoch = laravel::time::Timestamp::UNIX_EPOCH;
    app.scope(async move || {
        laravel::db::table("backroom_oauth_flows")
            .update(laravel::db::Values::new().set("expires_at", epoch))
            .await
    })
    .await
    .expect("expired");
    assert_eq!(app.get(&path).await.status(), 404);

    let fresh = file_call(&app, &admin_agent, json!({ "id": 2, "field": "image" })).await;
    let path = fresh["download_url"].as_str().expect("a URL")[ORIGIN.len()..].to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .update(laravel::db::Values::new().set("revoked_at", laravel::time::Timestamp::now()))
            .await
    })
    .await
    .expect("revoked");
    assert_eq!(app.get(&path).await.status(), 404);
}

// --- Impersonation ------------------------------------------------------------------------------

fn impersonating() -> Application {
    common::configure_with(crate::m18b_impersonation::panel(false).oauth(|o| o)).create()
}

#[laravel::test(app = impersonating)]
async fn while_viewing_as_someone_only_deny_works(app: Application) {
    let admin = common::user(&app, "root@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &admin).await;
    let started = browser.view_as(&app, &ada).await;
    assert_eq!(started.status(), 200, "{}", started.text());
    let p = pkce("imp");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let shown = view(&app, &browser, &q).await;
    assert_eq!(shown.status(), 403, "{}", shown.text());
    assert_eq!(shown.json()["error"]["key"], "impersonation.not_allowed");
    assert!(shown.json()["cancel_redirect"].is_string());
    assert_eq!(decide(&app, &browser, &q, allow()).await.status(), 403);
    let denied = decide(&app, &browser, &q, json!({ "decision": "deny" })).await;
    assert_eq!(denied.status(), 200, "{}", denied.text());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_flows").await, 0);
}

// --- Refusals and limits --------------------------------------------------------------------------

fn wide_registry() -> Application {
    common::configure_with(
        common::panel().oauth(|o| o.max_clients(21).registrations_per_hour(2).registrations_per_source(10)),
    )
    .create()
}

fn cli_exchange<'a>(code: &'a str, p: &'a Pkce) -> [(&'static str, &'a str); 4] {
    [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", &p.verifier),
        ("client_id", "backroom-cli"),
    ]
}

#[laravel::test(app = app)]
async fn unknown_and_expired_codes_and_held_identities_get_no_token(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("held");
    let unknown = exchange(&app, &cli_exchange("no-such-code", &p)).await;
    assert_eq!(unknown.json()["error"], "invalid_grant", "{}", unknown.text());

    // An expired code is refused and left as it is.
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let code = code_for(&app, &browser, &q, allow()).await;
    app.scope(async || {
        laravel::db::table("backroom_oauth_flows")
            .update(laravel::db::Values::new().set("expires_at", laravel::time::Timestamp::UNIX_EPOCH))
            .await
    })
    .await
    .expect("expired");
    let expired = exchange(&app, &cli_exchange(&code, &p)).await;
    assert_eq!(expired.json()["error"], "invalid_grant", "{}", expired.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_oauth_flows WHERE consumed_at IS NOT NULL"
        )
        .await,
        0
    );

    // A token minted by hand before OAuth with the label `oauth.cli` holds the CLI's identity: the
    // exchange refuses rather than share its runs and requests.
    let identity = format!("agent:user:{}/oauth.cli", ada.id);
    let owner = ada.id;
    app.scope(async move || {
        backroom::panel()
            .await?
            .mint(Token::delegated(owner, "legacy").roles(["editor"]))
            .await
    })
    .await
    .expect("a hand-minted delegated token");
    app.scope(async || {
        laravel::db::table("backroom_tokens")
            .update(laravel::db::Values::new().set("actor_id", identity.clone()))
            .await
    })
    .await
    .expect("a legacy identity");
    let fresh = code_for(&app, &browser, &q, allow()).await;
    let held = exchange(&app, &cli_exchange(&fresh, &p)).await;
    assert_eq!(held.json()["error"], "invalid_grant", "{}", held.text());
    assert!(held.text().contains("identity is held"), "{}", held.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE oauth_client_id IS NOT NULL"
        )
        .await,
        0
    );
}

#[laravel::test(app = closed)]
async fn losing_the_oauth_role_before_the_exchange_burns_the_code(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("role");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    set_role(&app, &ada, "support").await;
    let reply = exchange(&app, &cli_exchange(&code, &p)).await;
    assert_eq!(reply.json()["error"], "invalid_grant", "{}", reply.text());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 0);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_oauth_flows WHERE consumed_at IS NOT NULL"
        )
        .await,
        1,
        "the code is burned"
    );
    // Given the role back, the code still mints nothing.
    set_role(&app, &ada, "editor").await;
    let again = exchange(&app, &cli_exchange(&code, &p)).await;
    assert_eq!(again.json()["error"], "invalid_grant", "{}", again.text());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 0);
}

#[laravel::test(app = app)]
async fn consent_takes_the_panel_session_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("csrf");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let path = format!("/admin/api/v2/oauth/authorize?{q}");
    // The session's cookies without its same-origin proof (a cross-site form post).
    let forged = app
        .post(&path)
        .with_cookies_from(&browser.login)
        .json(allow())
        .header("accept", "application/json")
        // The test client says same-origin unless told otherwise.
        .header("sec-fetch-site", "cross-site")
        .await;
    assert!(
        forged.status().is_client_error(),
        "{}: {}",
        forged.status(),
        forged.text()
    );
    // A Bearer token is no session.
    let raw = common::token(&app, "agent:bot", ActorKind::Agent, &["editor"]).await;
    let bearer = app
        .post(&path)
        .token(&raw)
        .json(allow())
        .header("accept", "application/json")
        .await;
    assert!(
        bearer.status().is_client_error(),
        "{}: {}",
        bearer.status(),
        bearer.text()
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_flows").await, 0);

    // A duplicated `redirect_uri` is refused without a redirect.
    let twice = format!("{q}&redirect_uri={}", urlencode(CLI_REDIRECT));
    let reply = view(&app, &browser, &twice).await;
    assert_eq!(reply.status(), 400, "{}", reply.text());
    assert_eq!(reply.json()["error"]["code"], "oauth_invalid_redirect");
}

fn urlencode(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

#[laravel::test(app = wide_registry)]
async fn registration_has_a_global_limit_and_evicts_past_clients_holding_codes(app: Application) {
    // 21 never-used clients over an hour old; the 20 oldest hold live codes.
    let soon = laravel::time::Timestamp::now()
        .checked_add(std::time::Duration::from_secs(120))
        .expect("a time");
    app.scope(async move || {
        for n in 0..21_i64 {
            let id = format!("brc_old{n:02}");
            let created = laravel::time::Timestamp::from_second(1_000 + n).expect("a time");
            common::insert_rows(
                "backroom_oauth_clients",
                vec![
                    laravel::db::Values::new()
                        .set("id", id.clone())
                        .set("name", format!("Old {n}"))
                        .set("redirect_uris_json", format!("[\"{APP_REDIRECT}\"]"))
                        .set("auth_method", "none")
                        .set("created_at", created),
                ],
            )
            .await?;
            if n < 20 {
                common::insert_rows(
                    "backroom_oauth_flows",
                    vec![
                        laravel::db::Values::new()
                            .set("id", format!("flow{n:02}"))
                            .set("kind", "code")
                            .set("secret_hash", format!("{n:064}"))
                            .set("client_id", id)
                            .set("expires_at", soon)
                            .set("created_at", created),
                    ],
                )
                .await?;
            }
        }
        Ok::<(), laravel::Error>(())
    })
    .await
    .expect("seeded");
    let first = app
        .post(REGISTER)
        .with_ip(std::net::IpAddr::from([10, 0, 1, 1]))
        .json(json!({ "redirect_uris": [APP_REDIRECT] }))
        .await;
    assert_eq!(first.status(), 201, "{}", first.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_oauth_clients WHERE id = 'brc_old20'"
        )
        .await,
        0,
        "the oldest client without a code went"
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_oauth_flows").await, 20);

    // Two an hour from all sources: the third is refused whatever its address.
    let second = app
        .post(REGISTER)
        .with_ip(std::net::IpAddr::from([10, 0, 1, 2]))
        .json(json!({ "redirect_uris": [APP_REDIRECT] }))
        .await;
    assert_ne!(second.status(), 429, "{}", second.text());
    let third = app
        .post(REGISTER)
        .with_ip(std::net::IpAddr::from([10, 0, 1, 3]))
        .json(json!({ "redirect_uris": [APP_REDIRECT] }))
        .await;
    assert_eq!(third.status(), 429, "{}", third.text());
    assert_eq!(third.json()["error"], "temporarily_unavailable");
}

#[laravel::test(app = app)]
async fn revoking_an_expired_token_changes_nothing(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("expired-token");
    let code = code_for(
        &app,
        &browser,
        &ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, ""),
        allow(),
    )
    .await;
    let reply = exchange(&app, &cli_exchange(&code, &p)).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let raw = reply.json()["access_token"].as_str().expect("a token").to_owned();
    app.scope(async || {
        laravel::db::table("backroom_tokens")
            .update(laravel::db::Values::new().set("expires_at", laravel::time::Timestamp::UNIX_EPOCH))
            .await
    })
    .await
    .expect("expired");
    let revoked = app
        .post(REVOKE)
        .form([("token", raw.as_str()), ("client_id", "backroom-cli")])
        .await;
    assert_eq!(revoked.status(), 200, "{}", revoked.text());
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NOT NULL"
        )
        .await,
        0
    );
    assert!(audit(&app, "token.revoked").await.is_empty());
}

#[laravel::test(app = files)]
async fn a_grant_for_a_record_trashed_since_is_not_found(app: Application) {
    use crate::m17_files_fixtures::{self as fx, png, products, set};
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let big = png(2000);
    app.scope(async move || disk.put("legacy/big.png", big).await)
        .await
        .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;
    let error = file_call(&app, &admin_agent, json!({ "id": 2, "field": "image" })).await;
    let url = error["download_url"].as_str().expect("a download URL").to_owned();
    let path = url.strip_prefix(ORIGIN).expect("on the panel's origin").to_owned();
    assert_eq!(app.get(&path).await.status(), 200);
    app.scope(async || {
        laravel::db::table("m17_products")
            .filter(laravel::db::col("id").eq(2_i64))
            .update(laravel::db::Values::new().set("deleted_at", laravel::time::Timestamp::now()))
            .await
    })
    .await
    .expect("trashed");
    assert_eq!(
        app.get(&path).await.status(),
        404,
        "the grant was issued without trashed records"
    );
}

#[laravel::test(app = app)]
async fn a_post_client_authenticates_with_its_form_secret_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let registered = register(
        &app,
        json!({ "redirect_uris": [APP_REDIRECT], "token_endpoint_auth_method": "client_secret_post" }),
    )
    .await
    .json();
    let id = registered["client_id"].as_str().expect("an id").to_owned();
    let secret = registered["client_secret"].as_str().expect("a secret").to_owned();
    let p = pkce("post");
    let code = code_for(&app, &browser, &ask(&id, APP_REDIRECT, &p, MCP_RESOURCE, ""), allow()).await;
    let form = |secret: Option<&str>| {
        let mut form = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", code.clone()),
            ("code_verifier", p.verifier.clone()),
            ("client_id", id.clone()),
        ];
        if let Some(secret) = secret {
            form.push(("client_secret", secret.to_owned()));
        }
        form
    };
    // No secret, a wrong one, and a bare Basic header: refused before the code is touched.
    assert_eq!(app.post(TOKEN).form(form(None)).await.status(), 401);
    assert_eq!(app.post(TOKEN).form(form(Some("brs_wrong"))).await.status(), 401);
    let bare = app.post(TOKEN).header("authorization", "Basic").form(form(None)).await;
    assert_eq!(bare.status(), 401, "{}", bare.text());
    assert!(
        bare.header("www-authenticate")
            .is_some_and(|value| value.starts_with("Basic"))
    );
    let reply = app.post(TOKEN).form(form(Some(&secret))).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());

    // A public client that sends a secret uses a method it didn't register.
    let public = public_client(&app, "Public").await;
    let q = pkce("public");
    let public_code = code_for(
        &app,
        &browser,
        &ask(&public, APP_REDIRECT, &q, MCP_RESOURCE, ""),
        allow(),
    )
    .await;
    let refused = app
        .post(TOKEN)
        .form([
            ("grant_type", "authorization_code"),
            ("code", public_code.as_str()),
            ("code_verifier", q.verifier.as_str()),
            ("client_id", public.as_str()),
            ("client_secret", "brs_anything"),
        ])
        .await;
    assert_eq!(refused.status(), 401, "{}", refused.text());
}

#[laravel::test(app = files)]
async fn a_grant_keeps_an_outage_as_503(app: Application) {
    use crate::m17_files_fixtures::{self as fx, png, products, set};
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let raw_agent = common::agent_of(&app, &raw).await;
    let big = png(2000);
    app.scope(async move || disk.put("legacy/big.png", big).await)
        .await
        .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;
    let error = file_call(&app, &raw_agent, json!({ "id": 2, "field": "image" })).await;
    let url = error["download_url"].as_str().expect("a download URL").to_owned();
    let path = url.strip_prefix(ORIGIN).expect("on the panel's origin").to_owned();
    assert_eq!(app.get(&path).await.status(), 200);
    set_role(&app, &ada, "down").await;
    let down = app.get(&path).await;
    assert_eq!(down.status(), 503, "{}", down.text());
    set_role(&app, &ada, "nobody").await;
    assert_eq!(app.get(&path).await.status(), 404, "a refused owner is not found");
}

/// A client that still names the Bearer API's previous resource (`/api/admin/v1`) gets a token for
/// the Bearer API, which works on `/api/admin/v2`: a token stores its resource's kind, not its path.
#[laravel::test(app = app)]
async fn the_previous_api_resource_names_the_bearer_api(app: Application) {
    let previous = "http://localhost/api/admin/v1";
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("previous");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, previous, "");
    let shown = view(&app, &browser, &q).await;
    assert_eq!(shown.status(), 200, "{}", shown.text());
    let code = code_for(&app, &browser, &q, allow()).await;
    let mut form = cli_exchange(&code, &p).to_vec();
    form.push(("resource", previous));
    let reply = exchange(&app, &form).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let raw = reply.json()["access_token"].as_str().expect("a token").to_owned();
    let schema = app.get("/api/admin/v2/schema").token(&raw).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    let listed = browser.get(&app, "/tokens").await;
    assert_eq!(listed.json()["data"][0]["oauth_resource"], "api", "{}", listed.text());
    // The old path itself answers only that it moved.
    let moved = app.get("/api/admin/v1/schema").token(&raw).await;
    assert_eq!(moved.status(), 404, "{}", moved.text());
    assert_eq!(moved.json()["error"]["code"], "api_version", "{}", moved.text());
}

/// A mode over the panel's cap is refused where the person allows it.
#[laravel::test(app = mixed)]
async fn allow_refuses_a_mode_over_the_cap(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let browser = Browser::sign_in(&app, &ada).await;
    let p = pkce("cap");
    let q = ask("backroom-cli", CLI_REDIRECT, &p, API_RESOURCE, "");
    let over = decide(
        &app,
        &browser,
        &q,
        json!({ "decision": "allow", "access_mode": "full" }),
    )
    .await;
    assert_eq!(over.status(), 422, "{}", over.text());
    assert!(over.text().contains("access_mode"), "{}", over.text());
    let within = decide(
        &app,
        &browser,
        &q,
        json!({ "decision": "allow", "access_mode": "standard" }),
    )
    .await;
    assert_eq!(within.status(), 200, "{}", within.text());
}
