//! The demo's shell: the panel switcher for a customer (admitted to both panels), the
//! admin panel's stylesheet and banner, a nav path opened in a new tab, and the portal without an
//! Approvals entry.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use app::models::User;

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

/// The shell page at `path` and its bootstrap data.
async fn shell(app: &Application, session: &laravel::testing::TestResponse, path: &str) -> (String, Value) {
    let page = app.get(path).with_cookies_from(session).await;
    page.assert_ok();
    let html = page.text();
    let marker = r#"id="backroom-bootstrap">"#;
    let start = html.find(marker).expect("a bootstrap") + marker.len();
    let end = start + html[start..].find("</script>").expect("its end");
    let bootstrap = serde_json::from_str(&html[start..end]).expect("bootstrap JSON");
    (html, bootstrap)
}

/// `GET {api}{path}` as the session, with the identity its `/schema` names (as the SPA sends it).
async fn json(app: &Application, session: &laravel::testing::TestResponse, path: &str) -> Value {
    let api = &path[..path.find("/api/v2/").expect("an API path") + "/api/v2".len()];
    let schema = app.get(format!("{api}/schema")).with_cookies_from(session).await;
    schema.assert_ok();
    let identity = schema.json()["identity"].as_str().unwrap_or_default().to_owned();
    let reply = app
        .get(path)
        .with_cookies_from(session)
        .header("x-backroom-identity", &identity)
        .await;
    reply.assert_ok();
    reply.json()
}

#[laravel::test(app = crate::common::create)]
async fn a_customer_switches_between_the_portal_and_the_panel(app: Application) {
    let sam = sign_in(&app, "sam@example.net", "/portal").await;
    let (_, portal) = shell(&app, &sam, "/portal").await;
    let names: Vec<(&str, &str, bool)> = portal["panels"]
        .as_array()
        .expect("a panel list")
        .iter()
        .map(|panel| {
            (
                panel["name"].as_str().unwrap_or_default(),
                panel["webPath"].as_str().unwrap_or_default(),
                panel["current"].as_bool().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [("Backroom demo", "/admin", false), ("Customer portal", "/portal", true)]
    );
    let (_, main) = shell(&app, &sam, "/admin").await;
    assert_eq!(main["panels"].as_array().map(Vec::len), Some(2), "{main}");

    // In Russian, each panel's brand comes from that panel's own catalog.
    app.scope(async || {
        User::query()
            .filter(User::email.eq("sam@example.net"))
            .update()
            .locale(Some("ru".to_owned()))
            .await
    })
    .await
    .expect("Sam reads Russian");
    let (_, russian) = shell(&app, &sam, "/portal").await;
    let names: Vec<&str> = russian["panels"]
        .as_array()
        .expect("a panel list")
        .iter()
        .filter_map(|panel| panel["name"].as_str())
        .collect();
    assert_eq!(names, ["Демо Backroom", "Кабинет покупателя"]);

    // An admin enters only the panel: the portal refuses everyone but customers.
    let admin = sign_in(&app, "admin@example.com", "/admin").await;
    let (_, panel) = shell(&app, &admin, "/admin").await;
    assert!(panel.get("panels").is_none(), "{panel}");
}

#[laravel::test(app = crate::common::create)]
async fn the_panel_loads_its_stylesheet_after_the_bundle(app: Application) {
    let admin = sign_in(&app, "admin@example.com", "/admin").await;
    let (html, _) = shell(&app, &admin, "/admin").await;
    let link = html.find(r#"href="/brand/theme.css""#).expect("the stylesheet link");
    let bundle = html.find("app.css").expect("the bundle's stylesheet");
    assert!(bundle < link, "the app's stylesheet follows the bundle's");
    assert!(
        html[..link]
            .rfind("<link")
            .is_some_and(|open| html[open..link].contains(r#"rel="stylesheet""#))
    );
    let css = app.get("/brand/theme.css").await;
    css.assert_ok();
    assert!(
        css.header("content-type")
            .is_some_and(|value| value.starts_with("text/css"))
    );
    assert!(css.text().contains("--font-sans:"), "{}", css.text());

    // The portal declares none.
    let sam = sign_in(&app, "sam@example.net", "/portal").await;
    let (portal, _) = shell(&app, &sam, "/portal").await;
    assert!(!portal.contains("data-backroom-stylesheet"));
}

#[laravel::test(app = crate::common::create)]
async fn admins_see_the_banner_and_others_dont(app: Application) {
    let admin = sign_in(&app, "admin@example.com", "/admin").await;
    assert_eq!(
        json(&app, &admin, "/admin/api/v2/schema").await["panel"]["has_banner"],
        true
    );
    let banner = json(&app, &admin, "/admin/api/v2/banner").await;
    assert_eq!(banner["banner"]["id"], "demo-welcome", "{banner}");
    assert_eq!(banner["banner"]["dismissible"], true);
    assert_eq!(banner["banner"]["link"]["href"], "https://docs.rs/backroom");

    let otto = sign_in(&app, "ops@example.com", "/admin").await;
    assert_eq!(
        json(&app, &otto, "/admin/api/v2/banner").await,
        json!({ "banner": null })
    );
}

#[laravel::test(app = crate::common::create)]
async fn nav_links_say_where_they_open_and_the_portal_hides_approvals(app: Application) {
    let admin = sign_in(&app, "admin@example.com", "/admin").await;
    let schema = json(&app, &admin, "/admin/api/v2/schema").await;
    assert_eq!(schema["panel"]["has_approvals"], true);
    let targets: Vec<(&str, bool)> = schema["nav"]
        .as_array()
        .expect("nav links")
        .iter()
        .map(|link| {
            (
                link["label"].as_str().unwrap_or_default(),
                link["new_tab"].as_bool().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        targets,
        [
            ("Unpaid orders", false),
            ("backroom docs", true),
            ("Sample feed (CSV)", true)
        ]
    );

    let sam = sign_in(&app, "sam@example.net", "/portal").await;
    let portal = json(&app, &sam, "/portal/api/v2/schema").await;
    assert_eq!(
        portal["panel"]["has_approvals"], false,
        "the portal is session-only and asks for none"
    );
    let inbox = json(&app, &sam, "/portal/api/v2/inbox").await;
    assert_eq!(inbox["has_approvals"], false, "{inbox}");
}

/// Every file the login page starts loading is one the panel's page links, by the same URL: any other
/// URL would be downloaded twice.
#[laravel::test(app = crate::common::create)]
async fn the_login_page_hints_at_the_panels_own_files(app: Application) {
    let login = app.get("/login").await.text();
    let session = sign_in(&app, "admin@example.com", "/admin").await;
    let (panel, _) = shell(&app, &session, "/admin").await;
    let hints: Vec<&str> = login
        .split("<link rel=\"")
        .skip(1)
        .filter_map(|link| link.split_once("href=\"")?.1.split('"').next())
        .collect();
    // A checkout without a built bundle has nothing to hint at.
    if panel.contains("/vendor/backroom/app/app.js?id=") {
        assert!(hints.len() >= 4, "{hints:?}");
    }
    for url in hints {
        app.get(url).await.assert_ok();
        // While debugging, the panel's page leaves out the chunks its script imports.
        if url.contains("?id=") {
            assert!(panel.contains(&format!("\"{url}\"")), "the panel doesn't link {url}");
        }
    }
    // The page's own `@font-face` names the preloaded file.
    let font = login.split("url(\"").nth(1).and_then(|rest| rest.split('"').next());
    assert!(panel.contains(font.expect("a font")), "{font:?}");
}
