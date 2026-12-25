//! The private delivery note and the page's policy: Ben, Sam and Ada open the note; Dina, and Ada
//! viewing as Dina, get no URL and a `404`. The note's `200` keeps the file route's sandbox, a
//! JSON `404` gets no policy, and the panel's page carries the showcase's strict one.

use backroom::audit::AuditLog;
use laravel::testing::prelude::*;
use order_ops::console::documents;
use serde_json::json;

use crate::common::{self, Browser, Person, SESSION};

/// Attaches the sample notes on a disk of this test's own; the session URL of OP-1006's note.
async fn attached(app: &Application) -> (laravel::storage::FakeDisk, String) {
    let disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("a fake disk");
    app.scope(async || documents().await).await.expect("documents");
    let order = common::order(app, "OP-1006").await;
    (disk, format!("{SESSION}{}/files/delivery_note", common::record(&order)))
}

#[laravel::test(app = common::create)]
async fn sales_supervisors_and_admins_open_the_note_in_a_sandbox(app: Application) {
    let (_disk, url) = attached(&app).await;
    let order = common::order(&app, "OP-1006").await;
    for email in ["ben@example.com", "sam@example.com", "ada@example.com"] {
        let person = Person::sign_in(&app, email).await;
        let record = person.get(&app, &common::record(&order)).await.assert_ok().json();
        let note = &record["data"]["delivery_note"];
        assert_eq!(note["type"], "image/png", "{email}: {record}");
        let file = person.send(app.get(&url)).await;
        assert_eq!(file.status(), 200, "{email}: {}", file.text());
        assert_eq!(
            file.header("content-security-policy"),
            Some("sandbox; default-src 'none'"),
            "{email}"
        );
    }
}

#[laravel::test(app = common::create)]
async fn dispatchers_get_no_note_and_a_404(app: Application) {
    let (_disk, url) = attached(&app).await;
    let order = common::order(&app, "OP-1006").await;
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let record = dina.get(&app, &common::record(&order)).await.assert_ok().json();
    assert!(
        record["data"]
            .get("delivery_note")
            .is_none_or(serde_json::Value::is_null),
        "{record}"
    );
    let refused = dina.send(app.get(&url)).await;
    assert_eq!(refused.status(), 404, "{}", refused.text());
    assert_eq!(
        refused.header("content-security-policy"),
        None,
        "a JSON 404 keeps the kernel's headers"
    );
}

#[laravel::test(app = common::create)]
async fn an_admin_viewing_as_a_dispatcher_gets_no_note_either(app: Application) {
    let (_disk, url) = attached(&app).await;
    let order = common::order(&app, "OP-1006").await;
    let dina = common::user(&app, "dina@example.com").await;
    let ada = Browser::sign_in(&app, "ada@example.com").await;
    let own = ada.identity(&app).await;
    let started = ada
        .api(app.post(format!("{SESSION}/impersonation")), &own)
        .json(json!({ "record_id": dina.id.to_string() }))
        .await;
    assert_eq!(started.status(), 200, "{}", started.text());
    let viewing = started.json()["identity"]
        .as_str()
        .expect("the view's identity")
        .to_owned();
    let record = ada
        .api(app.get(format!("{SESSION}{}", common::record(&order))), &viewing)
        .await
        .assert_ok()
        .json();
    assert!(
        record["data"]
            .get("delivery_note")
            .is_none_or(serde_json::Value::is_null),
        "{record}"
    );
    let refused = ada.api(app.get(&url), &viewing).await;
    assert_eq!(refused.status(), 404, "{}", refused.text());
}

#[laravel::test(app = common::create)]
async fn the_panels_page_carries_the_strict_policy_with_its_nonce(app: Application) {
    let ada = Browser::sign_in(&app, "ada@example.com").await;
    let page = ada.send(app.get("/admin")).await;
    page.assert_ok();
    let html = page.text();
    let start = html.find(r#"nonce=""#).expect("a nonce in the page") + r#"nonce=""#.len();
    let nonce = &html[start..start + html[start..].find('"').expect("its end")];
    assert!(!nonce.is_empty());
    assert_eq!(page.header("content-security-policy"), Some(policy(nonce).as_str()));
    let login = app.get("/login").await;
    let html = login.text();
    let start = html.find(r#"nonce=""#).expect("a nonce in the login page") + r#"nonce=""#.len();
    let nonce = &html[start..start + html[start..].find('"').expect("its end")];
    assert_eq!(login.header("content-security-policy"), Some(policy(nonce).as_str()));
    // A JSON reply keeps what the kernel sent: no policy.
    let schema = ada
        .send(app.get(format!("{SESSION}/schema")))
        .header("accept", "application/json")
        .await;
    schema.assert_ok();
    assert_eq!(schema.header("content-security-policy"), None);
}

/// The policy an HTML page carries, written out rather than taken from `order_ops::csp`, so a
/// change to it fails here. `blob:` stays in `img-src` for the SPA's image upload preview.
fn policy(nonce: &str) -> String {
    "default-src 'self'; script-src 'nonce-{n}'; style-src 'self' 'nonce-{n}'; img-src 'self' data: blob:; \
     font-src 'self'; connect-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
     form-action 'self'; frame-ancestors 'none'"
        .replace("{n}", nonce)
}

#[laravel::test(app = common::create)]
async fn the_sample_notes_are_uploaded_as_ben(app: Application) {
    let (_disk, _) = attached(&app).await;
    let ben = common::user(&app, "ben@example.com").await;
    let uploads = app
        .scope(async || {
            AuditLog::query()
                .filter(AuditLog::event.eq("file.uploaded"))
                .get()
                .await
        })
        .await
        .expect("audit");
    assert_eq!(uploads.len(), 2);
    assert!(
        uploads.iter().all(|entry| entry.actor_id == format!("user:{}", ben.id)),
        "{uploads:?}"
    );
    let attached = app
        .scope(async || {
            AuditLog::query()
                .filter(AuditLog::event.eq("resource.updated") & AuditLog::resource_slug.eq("orders"))
                .get()
                .await
        })
        .await
        .expect("audit");
    assert_eq!(attached.len(), 2, "each note attached in an audited update");
    assert!(
        attached
            .iter()
            .all(|entry| entry.actor_id == format!("user:{}", ben.id))
    );
}

/// Every file the login page starts loading is one the panel's page links, by the same URL: any other
/// URL would be downloaded twice.
#[laravel::test(app = common::create)]
async fn the_login_page_hints_at_the_panels_own_files(app: Application) {
    let login = app.get("/login").await.text();
    let ada = Browser::sign_in(&app, "ada@example.com").await;
    let panel = ada.send(app.get("/admin")).await.text();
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
}
