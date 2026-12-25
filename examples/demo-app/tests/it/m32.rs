//! The demo's extension: the shell loads its one entry module (as it loads the bundle), the
//! asset route serves its files strictly, and the manifest names its elements where the demo
//! attaches them.

use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

async fn admin(app: &Application) -> app::models::User {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq("admin@example.com"))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("the seeded admin")
}

fn header<'a>(response: &'a TestResponse, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// The text between `start` and the next `end` after it.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).unwrap_or_else(|| panic!("{start} in {text}")) + start.len();
    &text[from..from + text[from..].find(end).expect("its end")]
}

#[laravel::test(app = crate::common::create)]
async fn the_shell_loads_the_demo_module_and_the_route_serves_it_strictly(app: Application) {
    let admin = admin(&app).await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();

    // One async module tag per entry, under the page's nonce: this extension's first, then the
    // `guide` (`m33.rs`).
    assert_eq!(
        html.matches(r#"<script type="module" async src="/vendor/backroom/ext/"#)
            .count(),
        2,
        "{html}"
    );
    let tag = between(
        &html,
        r#"<script type="module" async src="/vendor/backroom/ext/"#,
        "</script>",
    );
    let src = &format!("/vendor/backroom/ext/{}", &tag[..tag.find('"').expect("the src's end")]);
    assert!(
        src.starts_with("/vendor/backroom/ext/") && src.contains("/demo/demo.js?id="),
        "{src}"
    );
    // Under the page's nonce exactly when the bundle's own tag has one (the demo sets no CSP).
    let bundle = between(&html, r#"<script type="module""#, "</script>");
    assert_eq!(
        tag.contains(" nonce=\""),
        bundle.contains(" nonce=\""),
        "{tag} / {bundle}"
    );

    let bootstrap: Value =
        serde_json::from_str(between(&html, r#"id="backroom-bootstrap">"#, "</script>")).expect("JSON");
    let extensions = bootstrap["extensions"].as_array().expect("extensions");
    let ids: Vec<&str> = extensions
        .iter()
        .filter_map(|extension| extension["id"].as_str())
        .collect();
    assert_eq!(ids, ["demo", "catalog", "guide"]);
    assert_eq!(
        extensions[0]["elements"],
        serde_json::json!([
            "demo-stock",
            "demo-swatch",
            "demo-image",
            "demo-reason",
            "demo-status-strip",
            "demo-workbench",
            "demo-shipment",
            "demo-tracking",
            "demo-pricing",
            "demo-articles-board",
            "demo-supplier-review",
            "demo-supplier-form"
        ])
    );
    let stylesheet = extensions[0]["stylesheets"][0]
        .as_str()
        .expect("the stylesheet")
        .to_owned();

    // The entry: immutable under its `?id=`, with its MIME type and `nosniff`.
    let entry = app.get(src).await;
    entry.assert_ok();
    assert_eq!(entry.text(), include_str!("../../extensions/demo/demo.js"));
    assert_eq!(header(&entry, "content-type"), "text/javascript; charset=utf-8");
    assert_eq!(header(&entry, "x-content-type-options"), "nosniff");
    assert_eq!(header(&entry, "cache-control"), "public, max-age=31536000, immutable");
    assert!(entry.headers().get("set-cookie").is_none());

    // A relative import (no `?id=`) revalidates.
    let base = &src[..src.rfind('/').expect("a directory")];
    let widgets = app.get(format!("{base}/widgets.js")).await;
    widgets.assert_ok();
    assert_eq!(widgets.text(), include_str!("../../extensions/demo/widgets.js"));
    assert_eq!(header(&widgets, "cache-control"), "public, no-cache");
    assert_eq!(header(&widgets, "x-content-type-options"), "nosniff");

    let css = app.get(stylesheet.as_str()).await;
    css.assert_ok();
    assert_eq!(header(&css, "content-type"), "text/css; charset=utf-8");
    assert_eq!(header(&css, "cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(header(&css, "x-content-type-options"), "nosniff");
}

#[laravel::test(app = crate::common::create)]
async fn the_manifest_names_the_demo_elements(app: Application) {
    let admin = admin(&app).await;
    let schema = app
        .get("/admin/api/v2/schema")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .json();
    let resource = |slug: &str| {
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == slug)
            .unwrap_or_else(|| panic!("{slug}"))
            .clone()
    };
    let products = resource("products");
    let element = |name: &str| {
        products["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .unwrap_or_else(|| panic!("{name}"))["x-admin"]["element"]
            .clone()
    };
    assert_eq!(element("stock"), "demo-stock");
    assert_eq!(element("image"), "demo-image");
    assert_eq!(element("color"), "demo-swatch", "a computed field");
    assert_eq!(element("price"), Value::Null, "only where the demo attaches one");

    let orders = resource("orders");
    let hold = orders["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["name"] == "hold")
        .expect("hold");
    assert_eq!(
        hold["input_schema"]["properties"]["reason"]["x-admin"]["element"],
        "demo-reason"
    );

    let item = |items: &Value| {
        items
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["id"] == "order-status-strip")
            .expect("the strip")
            .clone()
    };
    assert_eq!(item(&schema["dashboard"]["items"])["element"], "demo-status-strip");
    let pages = schema["pages"].as_array().expect("pages");
    let page = |id: &str| {
        pages
            .iter()
            .find(|page| page["id"] == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    assert_eq!(
        item(&page("operations")["sections"][0]["items"])["element"],
        "demo-status-strip"
    );
    let workbench = page("workbench");
    assert_eq!(workbench["element"], "demo-workbench");
    assert_eq!(item(&workbench["sections"][0]["items"])["element"], "demo-status-strip");
    assert_eq!(page("operations").get("element"), None, "a page without one has no key");
}
