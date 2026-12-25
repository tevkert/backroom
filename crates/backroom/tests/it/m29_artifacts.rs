//! Staged artifacts, their publication per execution, the download
//! routes, projection, the quota, expiry and prune.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m29_fixtures::{self as fx, API, REPORT, run};

fn assert_artifact(response: &laravel::testing::TestResponse) {
    response.assert_ok();
    response.assert_header("content-type", "application/octet-stream");
    response.assert_header("cache-control", "private, no-store");
    response.assert_header("x-content-type-options", "nosniff");
    response.assert_header_contains("content-disposition", "attachment");
    assert_eq!(response.text().as_bytes(), REPORT);
}

async fn artifact_rows(app: &Application) -> Vec<(String, String, Option<String>)> {
    fx::rows(app, "artifact").await
}

#[laravel::test(app = fx::app)]
async fn an_immediate_export_hands_back_its_artifact(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let ran = run(&app, &clerk, "export", json!({})).await;
    ran.assert_ok();
    let body = ran.json();
    assert_eq!(
        body["artifact"],
        json!({ "name": "prices.csv", "type": "text/csv", "size": REPORT.len() }),
        "{body}"
    );
    let url = body["download"]["url"].as_str().expect("a url").to_owned();
    assert!(url.starts_with(&format!("{API}/artifacts/")), "{url}");
    assert_eq!(body["download"]["name"], "prices.csv");
    assert_artifact(&app.get(&url).token(&clerk).await);
    // `HEAD` answers the metadata.
    app.request(laravel::http::Method::HEAD, &url)
        .token(&clerk)
        .await
        .assert_ok();
    // Only its requester.
    let other = fx::admin(&app).await;
    app.get(&url).token(&other).await.assert_status(404);
    let rows = artifact_rows(&app).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "attached");
    assert_eq!(rows[0].1, "@export#artifact");
    assert!(rows[0].2.as_deref().is_some_and(|key| key.starts_with("artifact:")));
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_artifacts").await, 1);
}

#[laravel::test(app = fx::app)]
async fn a_download_and_an_artifact_together_are_a_bad_response(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    run(&app, &admin, "export_twice", json!({})).await.assert_status(500);
    assert!(artifact_rows(&app).await.is_empty());
}

#[laravel::test(app = fx::app)]
async fn a_queued_run_stores_its_artifact(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let queued = run(&app, &clerk, "export_later", json!({})).await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    shown.assert_ok();
    let result = shown.json()["data"]["result"].clone();
    assert_eq!(shown.json()["data"]["status"], "succeeded", "{}", shown.json());
    assert_eq!(result["artifact"]["name"], "later.csv", "{result}");
    assert!(result["artifact"].get("id").is_none(), "{result}");
    let url = result["download"]["url"].as_str().expect("a url").to_owned();
    assert_eq!(url, format!("{API}/runs/{run_id}/artifact"));
    assert_artifact(&app.get(&url).token(&clerk).await);
    let other = fx::admin(&app).await;
    app.get(&url).token(&other).await.assert_status(404);
    // A list shows no download link from a grant (and the API path only on a single read).
    assert_eq!(artifact_rows(&app).await[0].2, Some(format!("run:{run_id}")));
}

#[laravel::test(app = fx::app)]
async fn an_approved_export_stores_its_artifact_for_the_requester(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let pending = run(&app, &clerk, "export_gated", json!({})).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await
        .assert_ok();
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&clerk).await;
    shown.assert_ok();
    let result = shown.json()["data"]["result"].clone();
    assert_eq!(result["artifact"]["name"], "gated.csv", "{result}");
    let url = result["download"]["url"].as_str().expect("a url").to_owned();
    assert_eq!(url, format!("{API}/approvals/{approval}/artifact"));
    assert_artifact(&app.get(&url).token(&clerk).await);
    // The approver decided it; the output is the requester's.
    app.get(&url).token(&approver).await.assert_status(404);
    let seen = app.get(format!("{API}/approvals/{approval}")).token(&approver).await;
    assert!(seen.json()["data"]["result"]["download"].is_null(), "{}", seen.json());
}

#[laravel::test(app = fx::app)]
async fn an_unknown_or_foreign_artifact_is_the_same_404(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    for path in [
        "/artifacts/nope",
        "/runs/nope/artifact",
        "/approvals/nope/artifact",
        "/approvals/nope/inputs/nope",
    ] {
        app.get(format!("{API}{path}")).token(&clerk).await.assert_status(404);
    }
    // A run without an artifact.
    let ran = run(&app, &clerk, "export_quietly", json!({})).await;
    ran.assert_ok();
    assert!(ran.json().get("artifact").is_none_or(Value::is_null), "{}", ran.json());
}

/// An empty artifact is stored and served like any other: charging zero bytes to the quota admits
/// it on every database (MySQL reports a `count + 0` update as no changed rows).
#[laravel::test(app = fx::app)]
async fn an_empty_artifact_is_stored(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let ran = run(&app, &clerk, "export_empty", json!({})).await;
    ran.assert_ok();
    let body = ran.json();
    assert_eq!(
        body["artifact"],
        json!({ "name": "empty.csv", "type": "text/csv", "size": 0 }),
        "{body}"
    );
    let url = body["download"]["url"].as_str().expect("a url").to_owned();
    let served = app.get(&url).token(&clerk).await;
    served.assert_ok();
    assert!(served.text().is_empty());
    assert_eq!(artifact_rows(&app).await.len(), 1);
}

/// An artifact is charged to its requester's hourly quota.
#[laravel::test(app = fx::app)]
async fn an_artifact_counts_toward_the_hourly_quota(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    run(&app, &clerk, "export", json!({})).await.assert_ok();
    let charged = common::count(
        &app,
        "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'upload_bytes'",
    )
    .await;
    assert_eq!(charged, i64::try_from(REPORT.len()).unwrap());
}

fn tight() -> Application {
    common::configure_with(fx::panel(|u| u.agents_per_hour(REPORT.len() as u64 + 4))).create()
}

/// Past the headroom, staging refuses with `429` and nothing is published.
#[laravel::test(app = tight)]
async fn staging_past_the_quota_is_rate_limited(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    run(&app, &clerk, "export", json!({})).await.assert_ok();
    run(&app, &clerk, "export", json!({})).await.assert_status(429);
    assert_eq!(artifact_rows(&app).await.len(), 1);
}

#[laravel::test(app = fx::app)]
async fn an_expired_artifact_is_swept_and_its_row_pruned(app: Application) {
    let disk = fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let ran = run(&app, &clerk, "export", json!({})).await;
    ran.assert_ok();
    let url = ran.json()["download"]["url"].as_str().expect("a url").to_owned();
    let key: String = app
        .scope(async || {
            laravel::db::table("backroom_uploads")
                .filter(laravel::db::col("purpose").eq("artifact"))
                .value::<String>("object_key")
                .await
        })
        .await
        .expect("read")
        .expect("a row");
    disk.assert_exists(&key).await;
    // Eight days on, the sweeper takes it and prune drops its entitlement row.
    let later = laravel::time::Timestamp::now()
        .checked_add(laravel::time::SignedDuration::from_hours(24 * 8))
        .expect("in range");
    app.scope(async move || {
        let runtime = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("runtime");
        backroom::files::sweep(&runtime, later, 100).await
    })
    .await
    .expect("swept");
    disk.assert_missing(&key).await;
    assert!(artifact_rows(&app).await.is_empty());
    app.get(&url).token(&clerk).await.assert_status(404);
    // The entitlement row outlives its file until `backroom:prune` runs past its time to live.
    let entitlements = "SELECT COUNT(*) FROM backroom_artifacts";
    assert_eq!(common::count(&app, entitlements).await, 1);
    app.command("backroom:prune").await.assert_successful();
    assert_eq!(common::count(&app, entitlements).await, 1, "not expired yet");
    backroom::testing::travel(laravel::time::Span::new().hours(24 * 8), async {
        app.command("backroom:prune").await
    })
    .await
    .assert_successful();
    assert_eq!(common::count(&app, entitlements).await, 0);
}
