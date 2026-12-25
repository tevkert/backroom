//! The session API as a client other than the SPA calls it, on a panel that checks every request's
//! identity: the documented `GET` (the guide copies `session_get` from this file), the `/schema`
//! exception, CSRF on writes, and the Bearer API beside it.

use crate::common;
use crate::m18b_impersonation::panel;
use backroom::prelude::*;
use serde_json::json;

use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Reads `path` from the session API as the panel's own pages do: with the session's cookies, and
/// with the identity `/schema` reports for them in `X-Backroom-Identity`.
async fn session_get(app: &Application, signed_in: &TestResponse, path: &str) -> TestResponse {
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(signed_in).await;
    schema.assert_ok();
    let identity = schema.json()["identity"]
        .as_str()
        .expect("the screen's identity")
        .to_owned();
    app.get(format!("/admin/api/v2{path}"))
        .with_cookies_from(signed_in)
        .header("X-Backroom-Identity", identity)
        .await
}

/// A panel with impersonation, so a session request without its identity is refused.
fn app() -> Application {
    common::configure_with(panel(false)).create()
}

#[laravel::test(app = app)]
async fn the_documented_get_sends_the_identity_schema_reports(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    common::article(&app, "Draft", "draft").await;
    let signed_in = app.post(format!("/test-login/{}", lena.id)).await;
    signed_in.assert_ok();

    // The session cookie alone is refused: the request names no screen.
    let bare = app
        .get("/admin/api/v2/resources/articles")
        .with_cookies_from(&signed_in)
        .await;
    bare.assert_status(409);
    assert_eq!(bare.json()["error"]["code"], "identity_changed");

    // `/schema` answers the cookie alone, with the identity to send.
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&signed_in).await;
    schema.assert_ok();
    assert!(schema.json()["identity"].is_string());

    let listed = session_get(&app, &signed_in, "/resources/articles").await;
    listed.assert_ok();
    assert_eq!(listed.json()["data"][0]["title"], "Draft");
}

#[laravel::test(app = app)]
async fn a_write_also_needs_csrf_and_the_bearer_api_needs_neither(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let article = common::article(&app, "Draft", "draft").await;
    let signed_in = app.post(format!("/test-login/{}", lena.id)).await;
    signed_in.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&signed_in).await;
    schema.assert_ok();
    let identity = schema.json()["identity"].as_str().expect("an identity").to_owned();
    let token = schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    let path = format!("/admin/api/v2/resources/articles/records/{}", article.id);
    let write = || {
        app.patch(path.as_str())
            .with_cookies_from(&signed_in)
            .header("X-Backroom-Identity", identity.as_str())
            // Not from the app's own origin, so only a token proves the request is the page's.
            .header("sec-fetch-site", "cross-site")
            .json(json!({ "title": "Edited" }))
    };

    // The identity without the CSRF token: refused.
    let forged = write().await;
    forged.assert_status(403);
    assert_eq!(forged.header("x-csrf-error"), Some("token-mismatch"));

    write().header("X-CSRF-TOKEN", token.as_str()).await.assert_ok();

    // The Bearer API reads neither the session, the identity nor a CSRF token.
    let bearer = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    app.get("/api/admin/v2/resources/articles")
        .token(&bearer)
        .await
        .assert_ok();
    // And the session API takes no token.
    app.get("/admin/api/v2/resources/articles")
        .token(&bearer)
        .await
        .assert_status(401);
}
