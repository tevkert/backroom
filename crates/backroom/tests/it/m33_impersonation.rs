//! Viewing as someone, the manifest lists *their* shell elements, by their roles.

use crate::common;
use crate::m18b_impersonation::{self, Browser};

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

fn app() -> Application {
    common::configure_with(
        m18b_impersonation::panel(false).extension(
            Extension::new("a", laravel::embed!("tests/m32_ext"))
                .abi(1)
                .module("a.js")
                .shell_element("a-tour")
                .shell_element_for("a-inbox", ["admin"]),
        ),
    )
    .create()
}

#[laravel::test(app = app)]
async fn shell_elements_follow_the_viewed_person(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    let own = browser.refresh(&app).await;
    assert_eq!(own["panel"]["shell_elements"], json!(["a-tour", "a-inbox"]));

    browser.view_as(&app, &mia).await.assert_ok();
    let viewed = browser.refresh(&app).await;
    assert_eq!(viewed["actor"]["id"], format!("user:{}", mia.id));
    assert_eq!(viewed["panel"]["shell_elements"], json!(["a-tour"]));

    browser.stop(&app).await.assert_ok();
    let back = browser.refresh(&app).await;
    assert_eq!(back["panel"]["shell_elements"], json!(["a-tour", "a-inbox"]));
}
