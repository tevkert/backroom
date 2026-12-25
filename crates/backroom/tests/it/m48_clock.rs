//! The application clock, stopped, reaches every task a run spawns: the heartbeat writes the
//! stopped time as it moves, and the reconciler reads it. A test or tool that moves that clock
//! (the upgrade test does) sees one time everywhere.

use std::time::Duration;

use backroom::ActorKind;
use backroom::runs::{Run, RunStatus};
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::json;

use crate::common;

pub mod clocked {
    use backroom::prelude::*;
    use laravel::model::model;

    /// The body reached its gate.
    pub static REACHED: tokio::sync::Notify = tokio::sync::Notify::const_new();
    /// Never notified: the body waits until its task is aborted.
    static RELEASE: tokio::sync::Notify = tokio::sync::Notify::const_new();

    #[model(table = "m48_labels")]
    #[derive(Admin)]
    pub struct Clocked {
        pub id: i64,
        pub ref_id: i64,
        pub name: String,
    }

    /// Waits at its gate.
    #[backroom::action(read_only, roles("admin"), queued)]
    async fn wait(labels: Targets<Clocked>) -> backroom::Result<ActionResponse> {
        let _ = labels;
        REACHED.notify_one();
        RELEASE.notified().await;
        Ok(ActionResponse::message("Waited."))
    }

    #[backroom::resource]
    impl ModelResource for Clocked {
        fn options(o: &mut Options<Self>) {
            o.slug("m48_clocked");
        }
        fn fields(f: &mut Fields<Self>) {
            f.field(Clocked::id);
            f.field(Clocked::name);
        }
        fn actions() -> Actions<Self> {
            actions![wait]
        }
    }
}

fn t0() -> Timestamp {
    "2030-01-15T09:00:00Z".parse().expect("a time")
}

fn at(seconds: i64) -> Timestamp {
    t0().checked_add(SignedDuration::from_secs(seconds)).expect("a time")
}

async fn stored(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || Run::query().filter(Run::id.eq(id)).first().await)
        .await
        .expect("read")
        .expect("a run")
}

async fn reconcile(app: &Application) -> backroom::runs::Reconciled {
    app.scope(async || backroom::runs::reconcile().await)
        .await
        .expect("reconciled")
}

/// The heartbeat a run's body spawns writes the stopped app clock as the test moves it, and the
/// reconciler ends the run `worker_lost` only past a minute of that clock without one.
#[tokio::test]
async fn app_clock_reaches_the_heartbeat() {
    let scratch = common::scratch();
    let panel = common::panel().discover(format!("{}::clocked", module_path!()));
    let app = common::configure_on(panel, scratch.url()).create();
    app.boot().await.expect("boots");
    app.command("migrate").await.assert_successful();
    app.travel_to(t0());
    app.scope(async || {
        laravel::db::table("m48_labels")
            .insert(laravel::db::values! { ref_id: 0, name: "L-1" })
            .await
    })
    .await
    .expect("seeded");
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let reply = app
        .post(format!(
            "{}/resources/m48_clocked/actions/wait",
            crate::m48_fixtures::API
        ))
        .token(&admin)
        .json(json!({ "target_ids": ["1"], "input": {} }))
        .await;
    drop(queue);
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let id = reply.json()["run_id"].as_str().expect("a run").to_owned();

    let delivered = id.clone();
    let handle = app
        .scope(async move || laravel::task::spawn(async move { backroom::runs::execute(&delivered).await }))
        .await;
    tokio::time::timeout(Duration::from_secs(30), clocked::REACHED.notified())
        .await
        .expect("the body reached its gate");
    let claimed = stored(&app, &id).await;
    assert_eq!(claimed.status, RunStatus::Running);
    assert_eq!(claimed.heartbeat_at, Some(t0()), "the claim writes the stopped clock");

    // The stopped clock moves; the heartbeat task writes the new time within three beats.
    app.travel_to(at(10));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if stored(&app, &id).await.heartbeat_at == Some(at(10)) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the heartbeat never wrote the moved clock: {:?}",
            stored(&app, &id).await.heartbeat_at
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // The worker dies; a minute of the app clock after its last beat, the run is lost.
    handle.abort();
    assert!(handle.await.is_err_and(|error| error.is_cancelled()));
    app.travel_to(at(10 + 59));
    assert_eq!(reconcile(&app).await.worker_lost, 0);
    assert_eq!(stored(&app, &id).await.status, RunStatus::Running);
    app.travel_to(at(10 + 61));
    assert_eq!(reconcile(&app).await.worker_lost, 1);
    let lost = stored(&app, &id).await;
    assert_eq!(lost.status, RunStatus::Failed);
    assert!(
        lost.error_json
            .as_deref()
            .is_some_and(|error| error.contains("worker_lost")),
        "{:?}",
        lost.error_json
    );
    scratch.drop(app).await;
}
