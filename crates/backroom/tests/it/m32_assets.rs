//! The extension asset route serves only a registered extension's
//! `.js` / `.mjs` / `.css` files at plain paths, with a fixed MIME type, `nosniff`, a strong ETag,
//! `immutable` caching for a matching `?id=` and `public, no-cache` otherwise, and no cookies.

use crate::common;
use crate::m32_boot::ext;

use backroom::prelude::*;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Digest;

const A_JS: &str = include_str!("../m32_ext/a.js");
const HELPERS_JS: &str = include_str!("../m32_ext/helpers.js");

fn hash(text: &str) -> String {
    hex::encode(&sha2::Sha256::digest(text.as_bytes())[..8])
}

fn app() -> Application {
    common::configure_panels(vec![
        common::panel().extension(ext()),
        BackroomPanel::new("ops")
            .id("ops")
            .web_path("/ops")
            .admin_roles(["admin"])
            .discover(module_path!())
            .extension(ext()),
        BackroomPanel::new("plain")
            .id("plain")
            .web_path("/plain")
            .admin_roles(["admin"])
            .discover(module_path!()),
    ])
    .create()
}

fn header<'a>(response: &'a TestResponse, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// A module with a matching `?id=` is immutable; without it (a relative import) it
/// revalidates; both carry the MIME type, `nosniff` and the ETag, and set no cookie.
#[laravel::test(app = app)]
async fn modules_are_served_strictly(app: Application) {
    let id = hash(A_JS);
    let versioned = app.get(format!("/vendor/backroom/ext/main/ext/a.js?id={id}")).await;
    versioned.assert_ok();
    assert_eq!(versioned.text(), A_JS);
    assert_eq!(header(&versioned, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(header(&versioned, "x-content-type-options"), "nosniff");
    assert_eq!(header(&versioned, "etag"), format!("\"{id}\""));
    assert_eq!(
        header(&versioned, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    assert!(versioned.headers().get("set-cookie").is_none());

    let helper = app.get("/vendor/backroom/ext/main/ext/helpers.js").await;
    helper.assert_ok();
    assert_eq!(helper.text(), HELPERS_JS);
    assert_eq!(header(&helper, "cache-control"), "public, no-cache");
    assert_eq!(header(&helper, "x-content-type-options"), "nosniff");
    let stale = app.get("/vendor/backroom/ext/main/ext/a.js?id=0000000000000000").await;
    assert_eq!(header(&stale, "cache-control"), "public, no-cache");

    let css = app.get("/vendor/backroom/ext/main/ext/a.css").await;
    css.assert_ok();
    assert_eq!(header(&css, "content-type"), "text/css; charset=utf-8");
    assert_eq!(header(&css, "x-content-type-options"), "nosniff");

    let head = app
        .request(
            laravel::http::Method::HEAD,
            format!("/vendor/backroom/ext/main/ext/a.js?id={id}"),
        )
        .await;
    head.assert_ok();
    assert!(head.text().is_empty());
    assert_eq!(header(&head, "etag"), format!("\"{id}\""));
    assert_eq!(header(&head, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(header(&head, "x-content-type-options"), "nosniff");
    assert_eq!(header(&head, "cache-control"), "public, max-age=31536000, immutable");
}

/// `If-None-Match` answers `304` with the ETag and the cache policy.
#[laravel::test(app = app)]
async fn a_matching_etag_is_not_modified(app: Application) {
    let id = hash(A_JS);
    let response = app
        .get("/vendor/backroom/ext/main/ext/a.js")
        .header("if-none-match", format!("W/\"x\", \"{id}\""))
        .await;
    assert_eq!(response.status().as_u16(), 304);
    assert_eq!(header(&response, "etag"), format!("\"{id}\""));
    assert_eq!(header(&response, "cache-control"), "public, no-cache");
    let other = app
        .get("/vendor/backroom/ext/main/ext/a.js")
        .header("if-none-match", "\"0000000000000000\"")
        .await;
    other.assert_ok();
}

/// Traversal (plain or encoded), other types, dot-files, unknown extensions and panels without
/// the extension are `404`; another method is `405`.
#[laravel::test(app = app)]
async fn everything_else_is_not_found(app: Application) {
    for path in [
        "/vendor/backroom/ext/main/ext/../ext/a.js",
        "/vendor/backroom/ext/main/ext/%2e%2e/ext/a.js",
        "/vendor/backroom/ext/main/ext/%2E%2E%2Fa.js",
        "/vendor/backroom/ext/main/ext/a%5Cb.js",
        "/vendor/backroom/ext/main/ext//a.js",
        "/vendor/backroom/ext/main/ext/.hidden.js",
        "/vendor/backroom/ext/main/ext/img.png",
        "/vendor/backroom/ext/main/ext/data.json",
        "/vendor/backroom/ext/main/ext/a.js.map",
        "/vendor/backroom/ext/main/ext/missing.js",
        "/vendor/backroom/ext/main/nope/a.js",
        "/vendor/backroom/ext/plain/ext/a.js",
        "/vendor/backroom/ext/nope/ext/a.js",
    ] {
        let response = app.get(path).await;
        assert_eq!(response.status().as_u16(), 404, "{path}");
        assert!(response.text() != A_JS, "{path}");
    }
    let posted = app.post("/vendor/backroom/ext/main/ext/a.js").await;
    assert_eq!(posted.status().as_u16(), 405, "{:?}", posted.status());
}

/// Two panels each serve their own copy of the same extension.
#[laravel::test(app = app)]
async fn each_panel_serves_its_own(app: Application) {
    let ops = app.get("/vendor/backroom/ext/ops/ext/a.js").await;
    ops.assert_ok();
    assert_eq!(ops.text(), A_JS);
    assert_eq!(header(&ops, "etag"), format!("\"{}\"", hash(A_JS)));
}

/// The app without laravel's global `SecurityHeaders` (an app that moves it into the `web` group):
/// the route sends `nosniff` itself.
fn bare_app() -> Application {
    common::configure_with(common::panel().extension(ext()))
        .with_middleware(|middleware, _| {
            middleware.remove::<laravel::http::middleware::SecurityHeaders>();
        })
        .create()
}

/// `nosniff` is the route's own, not only the global middleware's.
#[laravel::test(app = bare_app)]
async fn nosniff_is_the_routes_own(app: Application) {
    let module = app.get("/vendor/backroom/ext/main/ext/a.js").await;
    module.assert_ok();
    assert_eq!(header(&module, "x-content-type-options"), "nosniff");
    let not_modified = app
        .get("/vendor/backroom/ext/main/ext/a.js")
        .header("if-none-match", format!("\"{}\"", hash(A_JS)))
        .await;
    assert_eq!(not_modified.status().as_u16(), 304);
    assert_eq!(header(&not_modified, "x-content-type-options"), "nosniff");
}

/// On the route: an embedded file whose name isn't `[A-Za-z0-9._/-]` is never served.
#[laravel::test(app = app)]
async fn the_path_rule_holds_for_embedded_files(app: Application) {
    let response = app.get("/vendor/backroom/ext/main/ext/odd%20name.js").await;
    assert_eq!(response.status().as_u16(), 404);
}
