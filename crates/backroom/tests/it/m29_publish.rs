//! When an artifact can't be published.

use std::sync::Arc;
use std::time::Duration;

use backroom::testing::{FilePoint, RaceWork, at_file_point, upload_probe};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::m29_fixtures::{self as fx, API, run};

fn never() -> RaceWork {
    Arc::new(|| Box::pin(std::future::pending::<()>()))
}

/// Runs `fut` with the storage write hanging and a 200 ms bound on it.
async fn with_a_hung_write<F: std::future::Future>(fut: F) -> F::Output {
    upload_probe(
        0,
        Some(Duration::from_millis(200)),
        at_file_point(FilePoint::DuringWrite, never(), fut),
    )
    .await
    .0
}

#[laravel::test(app = fx::app)]
async fn an_immediate_export_whose_artifact_fails_still_completes(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let ran = with_a_hung_write(run(&app, &clerk, "export", json!({}))).await;
    ran.assert_ok();
    let body = ran.json();
    assert!(body["download"].is_null() && body.get("artifact").is_none(), "{body}");
    // The row stays `writing` for the sweeper; no entitlement row.
    assert_eq!(fx::rows(&app, "artifact").await[0].0, "writing");
    assert_eq!(
        crate::common::count(&app, "SELECT COUNT(*) FROM backroom_artifacts").await,
        0
    );
}

/// A queued run publishes before it finishes, bounded by `Uploads::timeout`; when that
/// runs out the run fails `artifact_unavailable`.
#[laravel::test(app = fx::app)]
async fn a_queued_run_whose_artifact_fails_ends_failed(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    // The worker's own task: enqueue on a faked queue, then deliver the job under the hook.
    let run_id = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(backroom::Token::agent("clerk").role("clerk")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .resource("items")
                .run("export_later", backroom::approvals::ActionRequest::default())
                .await?
                .queued()?;
            drop(queue);
            with_a_hung_write(backroom::runs::execute(&receipt.run_id)).await?;
            Ok::<_, backroom::BackroomError>(receipt.run_id)
        })
        .await
        .expect("ran");
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    let view = shown.json()["data"].clone();
    assert_eq!(view["status"], "failed", "{view}");
    assert_eq!(view["error"]["code"], "artifact_unavailable", "{view}");
    assert!(view["result"].is_null(), "{view}");
    app.get(format!("{API}/runs/{run_id}/artifact"))
        .token(&clerk)
        .await
        .assert_status(404);
}

/// An approved export whose artifact fails stays executed, and its result shows no
/// artifact.
#[laravel::test(app = fx::app)]
async fn an_approved_export_whose_artifact_fails_stays_executed(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let pending = run(&app, &clerk, "export_gated", json!({})).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    let approved = with_a_hung_write(
        app.post(format!("{API}/approvals/{approval}/approve"))
            .token(&approver)
            .json(json!({}))
            .into_future(),
    )
    .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.json());
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&clerk).await;
    let result = shown.json()["data"]["result"].clone();
    assert_eq!(result["message"], "Report ready", "{result}");
    assert!(
        result.get("artifact").is_none() && result["download"].is_null(),
        "{result}"
    );
    app.get(format!("{API}/approvals/{approval}/artifact"))
        .token(&clerk)
        .await
        .assert_status(404);
}
