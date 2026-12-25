//! The manifest tells the SPA what the server will allow.

use crate::common;

use crate::common::token;
use backroom::ActorKind;
use laravel::testing::prelude::*;

fn self_approving() -> Application {
    common::configure_with(common::panel().allow_self_approval(true)).create()
}

#[laravel::test(app = common::create)]
async fn the_manifest_says_self_approval_is_off_by_default(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.get("/api/admin/v2/schema")
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_path("panel.allow_self_approval", false);
}

#[laravel::test(app = self_approving)]
async fn the_manifest_says_when_self_approval_is_on(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.get("/api/admin/v2/schema")
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_path("panel.allow_self_approval", true);
}
