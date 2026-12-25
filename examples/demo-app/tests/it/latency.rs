//! `DEMO_LATENCY`: off in tests, and when on, the slow lists and widgets wait while articles stay
//! fast.

use std::time::{Duration, Instant};

use backroom::ActorKind;
use backroom::security::tokens::{self, MintRequest};
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

fn slow() -> Application {
    crate::common::configure().with_env("DEMO_LATENCY", "true").create()
}

async fn admin(app: &Application) -> String {
    let request = MintRequest::new("admin", ActorKind::Human)
        .actor_id("user:1")
        .roles(["admin"]);
    app.scope(async move || tokens::mint_trusted("console", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn timed(app: &Application, token: &str, path: &str) -> Duration {
    let started = Instant::now();
    app.get(format!("{API}/{path}")).token(token).await.assert_ok();
    started.elapsed()
}

#[laravel::test(app = slow)]
async fn slow_lists_and_widgets_wait_and_articles_stay_fast(app: Application) {
    let admin = admin(&app).await;
    assert!(timed(&app, &admin, "resources/orders").await >= Duration::from_millis(700));
    assert!(timed(&app, &admin, "resources/products").await >= Duration::from_millis(150));
    assert!(timed(&app, &admin, "resources/articles").await < Duration::from_millis(150));
    assert!(timed(&app, &admin, "widgets").await >= Duration::from_millis(1500));
}

/// The reset's state belongs to the process, so the tests that turn it on take turns.
static RESET: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn reset_idle() -> Application {
    crate::common::configure()
        .with_env("DEMO_RESET_IDLE_MINUTES", "30")
        .create()
}

#[laravel::test(app = crate::common::create)]
async fn tests_run_without_the_latency(app: Application) {
    let admin = admin(&app).await;
    assert!(timed(&app, &admin, "resources/orders").await < Duration::from_millis(700));
    assert!(timed(&app, &admin, "widgets").await < Duration::from_millis(1200));
}

#[laravel::test(app = crate::common::create)]
async fn demo_reset_requires_force(app: Application) {
    app.command("demo:reset").await.assert_failed();
}

#[laravel::test(app = reset_idle)]
async fn idle_reset_marks_dirty_only_on_writes(app: Application) {
    let _turn = RESET.lock().await;
    app::reset::clear_memory().await;
    let disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("fake disk");
    let token = admin(&app).await;

    // A read never dirties the demo, but counts as somebody being there.
    assert_eq!(app::reset::last_activity(), 0);
    app.get("/up").await;
    assert_eq!(app::reset::last_activity(), 0, "a health probe is nobody");
    app.get(format!("{API}/resources/tags")).token(&token).await.assert_ok();
    assert!(app::reset::last_activity() > 0);
    // Neither does a dry run, although it is a `POST`.
    app.post(format!("{API}/resources/tags/dry-run"))
        .token(&token)
        .json(serde_json::json!({ "name": "Temp tag" }))
        .await
        .assert_ok();
    assert!(
        !app.scope(async || disk.exists(app::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // A successful write persists the dirty marker.
    app.post(format!("{API}/resources/tags"))
        .token(&token)
        .json(serde_json::json!({ "name": "Temp tag" }))
        .await
        .assert_status(201);
    assert!(
        app.scope(async || disk.exists(app::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // Running a detached reset preserves the Laravel context, clears the marker, and releases
    // `in_flight` promptly instead of panicking and wedging requests on the 15s wait cap.
    let started = Instant::now();
    app.scope(async || {
        let rx = app::reset::trigger_reset_detached_with(|| Ok(()));
        app::reset::wait_if_resetting(rx).await;
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "detached reset stalled for {:?}",
        started.elapsed()
    );
    assert!(!app::reset::is_in_flight());
    assert!(
        !app.scope(async || disk.exists(app::reset::MARKER_KEY).await)
            .await
            .unwrap()
    );

    // Even if the reset closure panics or fails, `in_flight` clears immediately.
    let started = Instant::now();
    app.scope(async || {
        let rx = app::reset::trigger_reset_detached_with(|| panic!("boom"));
        app::reset::wait_if_resetting(rx).await;
    })
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "panicking reset left in_flight wedged for {:?}",
        started.elapsed()
    );
    assert!(!app::reset::is_in_flight());
}

/// While a reset runs, the pages a visitor starts on answer at once and the API waits for it.
#[laravel::test(app = reset_idle)]
async fn a_running_reset_holds_the_api_but_not_the_login_page(app: Application) {
    let _turn = RESET.lock().await;
    app::reset::clear_memory().await;
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("fake disk");
    let token = admin(&app).await;

    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let done = app
        .scope(async || {
            app::reset::trigger_reset_detached_with(move || {
                let _ = finished.recv_timeout(std::time::Duration::from_secs(20));
                Ok(())
            })
        })
        .await;
    let started = std::time::Instant::now();
    app.get("/").await.assert_redirect_to("/login");
    app.get("/login").await.assert_ok();
    app.get("/brand/logo.svg").await.assert_ok();
    app.get("/vendor/backroom/app/app.css").await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "a public page waited for the reset: {:?}",
        started.elapsed()
    );
    assert!(app::reset::is_in_flight());

    let held = async { app.get(format!("{API}/resources/tags")).token(&token).await };
    tokio::pin!(held);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), &mut held)
            .await
            .is_err(),
        "the API answered in the middle of the reset"
    );
    finish.send(()).expect("the reset is still waiting");
    held.await.assert_ok();
    app::reset::wait_if_resetting(done).await;
    assert!(!app::reset::is_in_flight());
}
