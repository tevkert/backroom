//! A failing approval expiry never stops the sweep that follows it. The
//! hourly tick logs it; `backroom:files:sweep` and `backroom:prune` still sweep every panel, then
//! fail.

use laravel::testing::prelude::*;

use crate::common;
use crate::m29_fixtures::{self as fx, token_for};

/// One uploaded input token, already past its deadline.
async fn expired_token(app: &Application) {
    let clerk = fx::clerk(app).await;
    token_for(app, &clerk, "@import.file", "prices.csv", b"a,b\n").await;
    crate::m17_files_fixtures::execute(
        app,
        "UPDATE backroom_uploads SET deadline = '2001-01-01 00:00:00' WHERE purpose = 'action_input'".to_owned(),
    )
    .await;
}

async fn ready(app: &Application) -> i64 {
    common::count(
        app,
        "SELECT COUNT(*) FROM backroom_uploads WHERE purpose = 'action_input' AND status = 'ready'",
    )
    .await
}

#[laravel::test(app = fx::app)]
async fn a_failing_expiry_still_sweeps_and_the_command_fails(app: Application) {
    fx::fake_local(&app).await;
    backroom::testing::fail_expiry(true);
    expired_token(&app).await;
    app.command("backroom:files:sweep").await.assert_failed();
    assert_eq!(ready(&app).await, 0, "the sweep claimed the expired token");

    expired_token(&app).await;
    app.command("backroom:prune").await.assert_failed();
    assert_eq!(ready(&app).await, 0, "the prune's sweep claimed it too");
    backroom::testing::fail_expiry(false);
    app.command("backroom:files:sweep").await.assert_successful();
}
