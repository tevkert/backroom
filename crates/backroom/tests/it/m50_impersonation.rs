//! The JSON value budget on the impersonation stop, which reads its body before this panel resolves
//! anyone (once a login is found): a refused stop leaves the impersonation as it was.

use crate::common;
use crate::m18b_impersonation::{Browser, audit_rows, panel, rows};

use backroom::MAX_JSON_VALUES;
use laravel::testing::prelude::*;

const API: &str = "/admin/api/v2";

fn app() -> Application {
    common::configure_with(panel(false)).create()
}

/// `{"all":true,"junk":[0,0,…]}`: 100,001 values.
fn over() -> String {
    format!(r#"{{"all":true,"junk":[{}]}}"#, vec!["0"; 99_998].join(","))
}

fn assert_too_large(response: &laravel::testing::TestResponse) {
    response.assert_status(413);
    let body = response.json();
    assert_eq!(body["error"]["code"], "too_large");
    assert_eq!(body["error"]["params"]["max"], MAX_JSON_VALUES);
    assert_eq!(response.header("cache-control"), Some("private, no-store"));
}

#[laravel::test(app = app)]
async fn a_stop_over_the_budget_keeps_the_impersonation(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let live = "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL";
    assert_eq!(rows(&app, live).await, 1);

    let refused = browser
        .send(app.delete(format!("{API}/impersonation")))
        .header("content-type", "application/json")
        .body(over())
        .await;
    assert_too_large(&refused);
    assert_eq!(rows(&app, live).await, 1);
    assert!(audit_rows(&app, "impersonation.stopped").await.is_empty());
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["id"], format!("user:{}", mia.id));

    browser.stop(&app).await.assert_ok();
    assert_eq!(rows(&app, live).await, 0);
}

/// Signed out, the stop answers `401` before reading its body, whatever the body holds.
#[laravel::test(app = app)]
async fn a_signed_out_stop_is_refused_before_its_body_is_read(app: Application) {
    let refused = app
        .delete(format!("{API}/impersonation"))
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(over())
        .await;
    refused.assert_status(401);
    // A malformed body isn't read either: it used to be `400`.
    let malformed = app
        .delete(format!("{API}/impersonation"))
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(r#"{"all":"#)
        .await;
    malformed.assert_status(401);
    let small = app
        .delete(format!("{API}/impersonation"))
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(r#"{"all":true}"#)
        .await;
    small.assert_status(401);
}
