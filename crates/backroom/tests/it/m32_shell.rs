//! The shell loads the panel's extension modules (`async`, under the page nonce, after the brand
//! stylesheets, each with its `?id=`) and tells the SPA each extension's elements and stylesheets in
//! `bootstrap.extensions`; a panel without extensions emits neither.

use crate::common;
use crate::common::user;
use crate::m32_boot::ext;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::Digest;

fn hash(bytes: &[u8]) -> String {
    hex::encode(&sha2::Sha256::digest(bytes)[..8])
}

/// Sets the request's CSP nonce, as an app with a strict policy does.
#[laravel::http::middleware]
async fn csp(request: laravel::http::Request, next: laravel::http::Next) -> laravel::http::Response {
    laravel::view::use_csp_nonce("m32n0nce");
    next.run(request).await
}

/// A second extension, so the order across extensions shows.
fn second() -> Extension {
    Extension::new("two", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("helpers.js")
        .module("a.js")
        .element("two-view")
        .element("two-strip")
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .stylesheet("/brand/shop.css")
            .extension(ext())
            .extension(second()),
    )
    .with_middleware(|middleware, _| {
        middleware.append(csp);
    })
    .create()
}

fn plain_app() -> Application {
    common::configure().create()
}

fn bootstrap(html: &str) -> Value {
    common::bootstrap_of(html)
}

#[laravel::test(app = app)]
async fn the_shell_loads_the_modules_under_the_nonce(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let a = hash(include_bytes!("../m32_ext/a.js"));
    let helpers = hash(include_bytes!("../m32_ext/helpers.js"));
    let tags = [
        format!(
            r#"<script type="module" async src="/vendor/backroom/ext/main/ext/a.js?id={a}" nonce="m32n0nce"></script>"#
        ),
        format!(
            r#"<script type="module" async src="/vendor/backroom/ext/main/two/helpers.js?id={helpers}" nonce="m32n0nce"></script>"#
        ),
        format!(
            r#"<script type="module" async src="/vendor/backroom/ext/main/two/a.js?id={a}" nonce="m32n0nce"></script>"#
        ),
    ];
    let positions: Vec<usize> = tags
        .iter()
        .map(|tag| html.find(tag.as_str()).unwrap_or_else(|| panic!("{tag} in {html}")))
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "registration order: {html}"
    );
    let sheet = html.find("/brand/shop.css").expect("the brand stylesheet");
    assert!(sheet < positions[0], "after the brand stylesheets: {html}");
    // Every script is JSON, a `src=` or nonced, and none loosens the policy.
    for (index, _) in html.match_indices("<script") {
        let tag = &html[index..index + html[index..].find('>').expect("tag end")];
        assert!(
            tag.contains("type=\"application/json\"") || tag.contains("nonce=\"m32n0nce\""),
            "{tag}"
        );
    }

    let css = hash(include_bytes!("../m32_ext/a.css"));
    assert_eq!(
        bootstrap(&html)["extensions"],
        json!([
            { "id": "ext", "elements": ["ext-a-field"], "stylesheets": [format!("/vendor/backroom/ext/main/ext/a.css?id={css}")] },
            { "id": "two", "elements": ["two-view", "two-strip"], "stylesheets": [] },
        ])
    );
    // The versioned URL is the route's immutable one.
    let served = app.get(format!("/vendor/backroom/ext/main/ext/a.js?id={a}")).await;
    served.assert_header("cache-control", "public, max-age=31536000, immutable");
}

#[laravel::test(app = plain_app)]
async fn a_panel_without_extensions_emits_nothing(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    assert!(!html.contains("/vendor/backroom/ext/"), "{html}");
    assert!(bootstrap(&html).get("extensions").is_none(), "{html}");
}
