//! The demo's form element: `demo-pricing` edits the products' "Pricing" panel (the list price and
//! the sale price), from a lazy entry module the shell never loads itself.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A seeded person of `main`, by email.
async fn user(app: &Application, email: &'static str) -> app::models::User {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq(email))
            .first()
            .await
    })
    .await
    .expect("query")
    .unwrap_or_else(|| panic!("the seeded {email}"))
}

/// The `demo` extension's entry in a page's bootstrap.
fn demo_in_bootstrap(html: &str) -> Value {
    let start = html.find(r#"id="backroom-bootstrap">"#).expect("the bootstrap") + r#"id="backroom-bootstrap">"#.len();
    let bootstrap: Value =
        serde_json::from_str(&html[start..start + html[start..].find("</script>").expect("its end")]).expect("JSON");
    bootstrap["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == "demo")
        .expect("the demo extension")
        .clone()
}

#[laravel::test(app = crate::common::create)]
async fn pricing_is_bound_to_demo_pricing(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let schema: Value = app
        .get("/admin/api/v2/schema")
        .acting_as(&admin)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .json();
    let products = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "products")
        .expect("products");
    let panels = products["layout"]["panels"].as_array().expect("panels");
    let bound: Vec<(&str, &str)> = panels
        .iter()
        .filter_map(|panel| Some((panel["name"].as_str()?, panel["form_element"].as_str()?)))
        .collect();
    assert_eq!(bound, [("Pricing", "demo-pricing")], "one bound panel");
    let pricing = panels.iter().find(|panel| panel["name"] == "Pricing").expect("Pricing");
    assert_eq!(pricing["form_element"], "demo-pricing");
    let members: Vec<&str> = products["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter(|field| field["x-admin"]["panel"] == "Pricing")
        .filter_map(|field| field["x-admin"]["name"].as_str())
        .collect();
    assert_eq!(members, ["price", "sale_price"]);
}

#[laravel::test(app = crate::common::create)]
async fn the_pricing_module_is_lazy(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let demo = demo_in_bootstrap(&html);
    let lazy = demo["lazy"].as_array().expect("lazy modules");
    let pricing = lazy
        .iter()
        .find(|entry| entry["elements"] == json!(["demo-pricing"]))
        .expect("the pricing module");
    let url = pricing["url"].as_str().expect("its URL");
    assert!(
        url.starts_with("/vendor/backroom/ext/") && url.contains("/demo/pricing.js?id="),
        "{url}"
    );
    assert!(
        demo["elements"]
            .as_array()
            .expect("elements")
            .contains(&json!("demo-pricing")),
        "declared with the others"
    );
    assert!(demo.get("lazy_only").is_none(), "the demo has an eager entry");
    // The shell loads the eager entry itself and leaves the lazy one to the SPA.
    assert!(html.contains("/demo/demo.js?id="), "the eager entry's script");
    assert!(
        !html.contains(&format!(r#"src="{url}""#)),
        "no script for the lazy entry"
    );
    let asset = app.get(url).await;
    asset.assert_ok();
    assert!(
        asset
            .header("content-type")
            .expect("a type")
            .starts_with("text/javascript")
    );
    assert!(asset.header("cache-control").expect("caching").contains("immutable"));
    assert!(asset.text().contains("defineFormElement"));
}
