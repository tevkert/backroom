//! A queued run that loses its lease while its body runs publishes nothing.
//! The reconciler ends it `failed (worker_lost)`; the worker that finishes the body afterwards
//! neither stores the staged artifact nor claims `succeeded`, and the staged temporary file goes
//! with the body's response.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;

use crate::common;
use crate::m29_fixtures::{self as fx, API, REPORT};

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Lapse {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Lapse {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![export_then_lapse]
    }
}

/// Stages a report, then the reconciler finds the run's heartbeat two minutes old and ends it, as
/// it would a worker that stalled after its body.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Lapse), queued)]
async fn export_then_lapse(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("lapsed.csv", "text/csv", REPORT.to_vec()).await?;
    let ended = backroom::testing::travel(laravel::time::Span::new().minutes(2), backroom::runs::reconcile()).await?;
    assert_eq!(ended.worker_lost, 1, "{ended:?}");
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

fn app() -> Application {
    common::configure_with(fx::panel(|u| u).discover(module_path!())).create()
}

/// This process's open, already-unlinked files in the temp directory (`tempfile::tempfile`'s
/// anonymous files), on Linux; `None` elsewhere.
fn unlinked_temp_files() -> Option<usize> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let temp = std::env::temp_dir();
    let entries = std::fs::read_dir("/proc/self/fd").ok()?;
    Some(
        entries
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .filter(|target| target.starts_with(&temp) && target.to_string_lossy().ends_with(" (deleted)"))
            .count(),
    )
}

/// Only `cargo nextest` runs each test in its own process, where the file table is this test's.
fn process_per_test() -> bool {
    std::env::var("NEXTEST_EXECUTION_MODE").is_ok_and(|mode| mode == "process-per-test")
}

#[laravel::test(app = app)]
async fn a_run_that_lost_its_lease_publishes_nothing(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let before = unlinked_temp_files();
    let run_id = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(backroom::Token::agent("clerk").role("clerk")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .resource("lapses")
                .run("export_then_lapse", backroom::approvals::ActionRequest::default())
                .await?
                .queued()?;
            drop(queue);
            backroom::runs::execute(&receipt.run_id).await?;
            Ok::<_, backroom::BackroomError>(receipt.run_id)
        })
        .await
        .expect("ran");

    // The reconciler's verdict stands: no `succeeded`, no result.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    let view = shown.json()["data"].clone();
    assert_eq!(view["status"], "failed", "{view}");
    assert_eq!(view["error"]["code"], "worker_lost", "{view}");
    assert!(view["result"].is_null(), "{view}");
    // Nothing was stored: no ledger row, no entitlement, no download.
    assert!(fx::rows(&app, "artifact").await.is_empty());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_artifacts").await, 0);
    app.get(format!("{API}/runs/{run_id}/artifact"))
        .token(&clerk)
        .await
        .assert_status(404);
    // The staged file was closed with the body's response (it never had a name to delete).
    if process_per_test() {
        assert_eq!(unlinked_temp_files(), before);
    }
}
