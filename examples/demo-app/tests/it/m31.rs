//! The demo's navigation: the customer portal uses the top bar, with its two resources in one
//! "Orders" group (waiting refund requests badge it); the admin panel keeps the sidebar.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

/// A session signed in through the login form, landing on `landing`.
async fn sign_in(app: &Application, email: &str, landing: &str) -> laravel::testing::TestResponse {
    let form = app.get("/login").await;
    let session = app
        .post("/login")
        .with_cookies_from(&form)
        .form(json!({ "_token": form_token(&form.text()), "email": email, "password": "password" }))
        .await;
    session.assert_redirect_to(landing);
    session
}

async fn schema(app: &Application, session: &laravel::testing::TestResponse, api: &str) -> Value {
    let reply = app.get(format!("{api}/schema")).with_cookies_from(session).await;
    reply.assert_ok();
    reply.json()
}

#[laravel::test(app = crate::common::create)]
async fn the_portal_has_a_top_bar_and_the_panel_a_sidebar(app: Application) {
    let sam = sign_in(&app, "sam@example.net", "/portal").await;
    let portal = schema(&app, &sam, "/portal/api/v2").await;
    assert_eq!(portal["panel"]["navigation"], "top_bar");
    assert_eq!(portal["panel"]["group_keys"], json!({ "Orders": "orders" }));
    let groups: Vec<&str> = portal["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|resource| resource["group"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(groups, ["Orders", "Orders"], "one menu of two");
    let refunds = portal["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "refund-requests")
        .expect("refund requests");
    assert_eq!(
        refunds["badge"],
        json!({ "tone": "info", "view": "pending" }),
        "the menu's dot"
    );

    let admin = sign_in(&app, "admin@example.com", "/admin").await;
    let main = schema(&app, &admin, "/admin/api/v2").await;
    assert!(main["panel"].get("navigation").is_none(), "{}", main["panel"]);
}
