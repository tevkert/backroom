//! The demo's shell elements: the `guide` extension's. `main` mounts the tour for
//! every signed-in person and the inbox for admins (`shell_element_for`); the portal mounts the tour.
//! `main`'s bootstrap lists both tags, whoever is signed in: only the manifest is per person.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn form_token(html: &str) -> String {
    let start = html.find(r#"name="_token" value=""#).expect("token field") + r#"name="_token" value=""#.len();
    html[start..start + html[start..].find('"').expect("closing quote")].to_owned()
}

/// A portal session signed in through the login form.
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

async fn main_schema(app: &Application, person: &app::models::User) -> Value {
    app.get("/admin/api/v2/schema")
        .acting_as(person)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .json()
}

/// The `guide` extension's entry in a page's bootstrap.
fn guide_in_bootstrap(html: &str) -> Value {
    let start = html.find(r#"id="backroom-bootstrap">"#).expect("the bootstrap") + r#"id="backroom-bootstrap">"#.len();
    let bootstrap: Value =
        serde_json::from_str(&html[start..start + html[start..].find("</script>").expect("its end")]).expect("JSON");
    bootstrap["extensions"]
        .as_array()
        .expect("extensions")
        .iter()
        .find(|extension| extension["id"] == "guide")
        .expect("the guide extension")
        .clone()
}

#[laravel::test(app = crate::common::create)]
async fn main_mounts_the_tour_for_everyone_and_the_inbox_for_admins(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    assert_eq!(
        main_schema(&app, &admin).await["panel"]["shell_elements"],
        json!(["guide-tour", "guide-inbox"])
    );
    let ops = user(&app, "ops@example.com").await;
    assert_eq!(
        main_schema(&app, &ops).await["panel"]["shell_elements"],
        json!(["guide-tour"])
    );
    for person in [&admin, &ops] {
        let guide = guide_in_bootstrap(&app.get("/admin").acting_as(person).await.assert_ok().text());
        assert_eq!(guide["elements"], json!(["guide-tour", "guide-inbox"]));
        assert_eq!(guide["stylesheets"].as_array().map(Vec::len), Some(1));
    }
}

#[laravel::test(app = crate::common::create)]
async fn the_portal_mounts_the_tour(app: Application) {
    let sam = sign_in(&app, "sam@example.net", "/portal").await;
    let reply = app.get("/portal/api/v2/schema").with_cookies_from(&sam).await;
    reply.assert_ok();
    let portal: Value = reply.json();
    assert_eq!(portal["panel"]["shell_elements"], json!(["guide-tour"]));
    assert_eq!(portal["panel"]["navigation"], "top_bar");
    let html = app.get("/portal").with_cookies_from(&sam).await.assert_ok().text();
    // The portal declares the tour only; its module still defines the inbox, which nothing mounts.
    assert_eq!(guide_in_bootstrap(&html)["elements"], json!(["guide-tour"]));
}

#[laravel::test(app = crate::common::create)]
async fn the_guide_files_are_served(app: Application) {
    let admin = user(&app, "admin@example.com").await;
    let html = app.get("/admin").acting_as(&admin).await.assert_ok().text();
    let marker = "/guide/guide.js?id=";
    let at = html.find(marker).expect("the guide's entry tag");
    let start = html[..at].rfind('"').expect("the src's start") + 1;
    let end = at + marker.len() + html[at + marker.len()..].find('"').expect("the src's end");
    let src = &html[start..end];
    let entry = app.get(src).await;
    entry.assert_ok();
    assert_eq!(entry.text(), include_str!("../../extensions/guide/guide.js"));
    let base = &src[..src.rfind('/').expect("a directory")];
    for (file, body) in [
        ("tour.js", include_str!("../../extensions/guide/tour.js")),
        ("inbox.js", include_str!("../../extensions/guide/inbox.js")),
        ("guide.css", include_str!("../../extensions/guide/guide.css")),
    ] {
        let reply = app.get(format!("{base}/{file}")).await;
        reply.assert_ok();
        assert_eq!(reply.text(), body, "{file}");
    }
}
