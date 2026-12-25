//! The demo's OAuth sign-in: a guest following an app's sign-in link logs in, comes back to the
//! consent page with the request intact, allows it, and the app's code becomes a token that
//! opens an MCP session.

use base64::Engine as _;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const ORIGIN: &str = "http://localhost";
const REDIRECT: &str = "http://127.0.0.1:53682/callback";

fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

fn pairs(url: &str) -> std::collections::BTreeMap<String, String> {
    url::Url::parse(url)
        .expect("a URL")
        .query_pairs()
        .into_owned()
        .collect()
}

#[laravel::test(app = crate::common::create)]
async fn a_guest_signs_in_allows_the_cli_and_its_token_opens_mcp(app: Application) {
    let verifier = format!("demo-{}", "v".repeat(60));
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let resource = format!("{ORIGIN}/api/admin/mcp");
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in [
        ("response_type", "code"),
        ("client_id", "backroom-cli"),
        ("redirect_uri", REDIRECT),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", "demo-state"),
        ("scope", "mode:read_only"),
        ("resource", resource.as_str()),
    ] {
        query.append_pair(key, value);
    }
    let query = query.finish();

    // A guest is sent to the login form, and comes back to the request with its query.
    let guest = app.get(format!("/admin/authorize?{query}")).await;
    guest.assert_redirect_to("/login");
    let form = app.get("/login").with_cookies_from(&guest).await;
    let session = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": "admin@example.com", "password": "password" }))
        .await;
    session.assert_redirect_to(format!("/admin/authorize?{query}"));
    let shell = app
        .get(format!("/admin/authorize?{query}"))
        .with_cookies_from(&session)
        .await;
    shell.assert_ok();
    assert_eq!(shell.header("x-frame-options"), Some("DENY"));

    // The consent page's session API: the view, then the decision.
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&session).await;
    schema.assert_ok();
    let identity = schema.json()["identity"].as_str().expect("an identity").to_owned();
    assert_eq!(schema.json()["actor"]["oauth"], true);
    let send = |request: laravel::testing::TestRequest| {
        request
            .with_cookies_from(&session)
            .header("sec-fetch-site", "same-origin")
            .header("accept", "application/json")
            .header("x-backroom-identity", &identity)
    };
    let view = send(app.get(format!("/admin/api/v2/oauth/authorize?{query}"))).await;
    assert_eq!(view.status(), 200, "{}", view.text());
    let decided = send(app.post(format!("/admin/api/v2/oauth/authorize?{query}")))
        .json(json!({ "decision": "allow", "access_mode": "read_only" }))
        .header("accept", "application/json")
        .await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    let redirect = decided.json()["redirect"].as_str().expect("a redirect").to_owned();
    assert!(redirect.starts_with(REDIRECT), "{redirect}");
    let answer = pairs(&redirect);
    assert_eq!(answer["state"], "demo-state");
    // The panel is the issuer, at its web path.
    assert_eq!(answer["iss"], format!("{ORIGIN}/admin"));

    // The app exchanges the code, and its token opens an MCP session.
    let token = app
        .post("/admin/oauth/token")
        .form(
            json!({ "grant_type": "authorization_code", "code": answer["code"], "code_verifier": verifier,
                      "redirect_uri": REDIRECT, "client_id": "backroom-cli", "resource": resource }),
        )
        .await;
    assert_eq!(token.status(), 200, "{}", token.text());
    let body: Value = token.json();
    assert_eq!(body["token_type"], "Bearer");
    let secret = body["access_token"].as_str().expect("a token").to_owned();
    let initialize = app
        .post("/api/admin/mcp")
        .token(&secret)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "demo-test", "version": "1" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(initialize.status(), 200, "{}", initialize.text());
}
