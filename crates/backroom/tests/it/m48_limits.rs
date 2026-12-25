//! Limits aren't frozen: work that waited (an approval, a queued run) must still fit the action's
//! limits when it is decided or started, or it ends `stale (limits_changed)`. The target count,
//! the versions agents must name, and an import's approval requirement are read again; each
//! reads only the stored request.

use backroom::runs::RunStatus;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m48_fixtures::*;

/// The message of an approval that no longer fits its action's limits.
const LIMITS: &str = "This request no longer fits the action's current limits; request it again.";

async fn assert_outgrown_run(app: &Application, run: &str) {
    let stored = stored_run(app, run).await;
    assert_eq!(stored.status, RunStatus::Stale, "{run}");
    assert_eq!(error_code(&stored), "limits_changed", "{run}");
    assert!(untouched(app).await, "nothing ran");
}

async fn assert_outgrown(app: &Application, approval: &str) {
    let admin = admin(app).await;
    let reply = approve(app, &admin, approval).await;
    assert_stale_approval(app, &reply, approval, "limits_changed", LIMITS).await;
}

fn keys(ids: &[i64]) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

/// Requests `action` on `ids` naming versions for `versioned` of them; returns the reply's body.
async fn request(app: &Application, token: &str, action: &str, ids: &[i64], versioned: &[i64]) -> Value {
    let mut versions = serde_json::Map::new();
    for id in versioned {
        let shown = app
            .get(format!("{API}/resources/{SLUG}/records/{id}"))
            .token(token)
            .await;
        shown.assert_ok();
        versions.insert(id.to_string(), shown.json()["version"].clone());
    }
    let queue = app.scope(async || laravel::queue::fake()).await;
    let reply = act(
        app,
        token,
        action,
        json!({ "target_ids": keys(ids), "expected_versions": versions, "input": {} }),
    )
    .await;
    drop(queue);
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body
}

fn approval_of(body: &Value) -> String {
    body["approval_id"]
        .as_str()
        .unwrap_or_else(|| panic!("pending: {body}"))
        .to_owned()
}

fn run_of(body: &Value) -> String {
    body["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("queued: {body}"))
        .to_owned()
}

/// A lowered `max_targets` binds what waited: an approval, a queued run, and an "all matching"
/// run whose frozen keys still need the background but no longer fit (not `request_again`).
#[laravel::test]
async fn work_ends_stale_when_it_has_more_targets_than_the_action_takes_now() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 400).await;
    let worker = worker(&deploys.before).await;
    let admin_before = admin(&deploys.before).await;
    let shipped = pending(&deploys.before, &worker, "ship", &ids[..50], json!({})).await;
    let packed = queued(&deploys.before, &worker, "pack", &ids[50..100]).await;
    let reply = act(
        &deploys.before,
        &worker,
        "sweep",
        json!({ "target_query": { "filters": { "status": { "eq": "new" } } }, "input": {} }),
    )
    .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let swept = approval_of(&reply.json());
    let matching = approved_run(&deploys.before, &admin_before, &swept).await;
    assert_eq!(stored_run(&deploys.before, &matching).await.target_ids().len(), 400);

    let after = deploys.deploy(Source::Parcels, Variant::Fewer).await;
    after
        .command("backroom:preflight --json --strict")
        .await
        .assert_exit_code(3)
        .assert_output_contains("max_targets");
    assert_outgrown(after, &shipped).await;
    deliver(after, &packed).await;
    assert_outgrown_run(after, &packed).await;
    deliver(after, &matching).await;
    assert_outgrown_run(after, &matching).await;
    deploys.drop().await;
}

/// Versions an agent didn't name for every target, once the action requires them: an approval
/// and a run queued directly, with none and with some; a query request. Versions for every
/// target, or a person's request, still execute.
#[laravel::test]
async fn an_agents_work_ends_stale_when_versions_became_required() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 16).await;
    let agent = agent(&deploys.before).await;
    let worker = worker(&deploys.before).await;
    let app = &deploys.before;
    let unversioned = approval_of(&request(app, &agent, "ship", &ids[0..3], &[]).await);
    let partial = approval_of(&request(app, &agent, "ship", &ids[3..6], &ids[3..5]).await);
    let versioned = approval_of(&request(app, &agent, "ship", &ids[6..8], &ids[6..8]).await);
    let human = approval_of(&request(app, &worker, "ship", &ids[8..10], &[]).await);
    let run_unversioned = run_of(&request(app, &agent, "pack", &ids[10..12], &[]).await);
    let run_partial = run_of(&request(app, &agent, "pack", &ids[12..15], &ids[12..14]).await);
    let reply = act(
        app,
        &agent,
        "sweep",
        json!({ "target_query": { "filters": { "name": { "eq": "P-16" } } }, "input": {} }),
    )
    .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let query = approval_of(&reply.json());

    let after = deploys.deploy(Source::Parcels, Variant::VersionsRequired).await;
    after
        .command("backroom:preflight --json --strict")
        .await
        .assert_exit_code(3)
        .assert_output_contains("freshness");
    for approval in [&unversioned, &partial, &query] {
        assert_outgrown(after, approval).await;
    }
    for run in [&run_unversioned, &run_partial] {
        deliver(after, run).await;
        assert_outgrown_run(after, run).await;
    }
    let admin = admin(after).await;
    approve(after, &admin, &versioned).await.assert_ok();
    approve(after, &admin, &human).await.assert_ok();
    let (touched, _) = touched(after).await;
    assert_eq!(touched[6..10], [1, 1, 1, 1], "every target versioned, or a person's");
    assert_eq!(touched.iter().sum::<i64>(), 4, "nothing else ran");
    deploys.drop().await;
}

/// A run born from an approval reads the approval's versions flag.
#[laravel::test]
async fn an_approved_run_reads_its_approvals_versions() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 4).await;
    let agent = agent(&deploys.before).await;
    let admin_before = admin(&deploys.before).await;
    let app = &deploys.before;
    let versioned = approval_of(&request(app, &agent, "sweep", &ids[..2], &ids[..2]).await);
    let unversioned = approval_of(&request(app, &agent, "sweep", &ids[2..], &[]).await);
    let versioned = approved_run(app, &admin_before, &versioned).await;
    let unversioned = approved_run(app, &admin_before, &unversioned).await;

    execute(
        app,
        "UPDATE backroom_runs SET approver_roles_json=NULL WHERE grant_kind='approval'".to_owned(),
    )
    .await;
    app.command("backroom:preflight --json --strict")
        .await
        .assert_successful()
        .assert_output_contains("compatible");
    let after = deploys.deploy(Source::Parcels, Variant::VersionsRequired).await;
    deliver(after, &unversioned).await;
    assert_outgrown_run(after, &unversioned).await;
    deliver(after, &versioned).await;
    assert_eq!(stored_run(after, &versioned).await.status, RunStatus::Succeeded);
    assert_eq!(touched(after).await.0, [1, 1, 0, 0]);
    deploys.drop().await;
}

const FIVE_ROWS: &[u8] = b"name,status\nN-1,new\nN-2,new\nN-3,new\nN-4,new\nN-5,new\n";

/// A finished check of five new parcels on `app` as `token`; returns its id.
async fn checked(app: &Application, token: &str) -> String {
    let check =
        crate::m39_fixtures::checked_on(app, token, SLUG, "parcels.csv", FIVE_ROWS, json!({ "mode": "create" })).await;
    assert_eq!(check["result"]["data"]["write_bound"], 5, "{check}");
    check["id"].as_str().expect("a check").to_owned()
}

/// Requests a commit of `check` with the queue faked; returns the reply's body.
async fn commit(app: &Application, token: &str, check: &str) -> Value {
    let queue = app.scope(async || laravel::queue::fake()).await;
    let reply = crate::m39_fixtures::request_commit(app, token, SLUG, check).await;
    drop(queue);
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body
}

async fn imported(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM m48_parcels").await
}

/// A commit queued without an approval, then the threshold lowered under its rows: it now needs
/// an approval it never had.
#[laravel::test]
async fn a_commit_queued_without_approval_ends_stale_once_it_needs_one() {
    let mut deploys = Deploys::new_as(Variant::ImportAboveTen).await;
    let worker = worker(&deploys.before).await;
    let check = checked(&deploys.before, &worker).await;
    let run = run_of(&commit(&deploys.before, &worker, &check).await);
    let after = deploys.deploy(Source::Parcels, Variant::ImportAboveThree).await;
    assert_refused_before_import_drift(after).await;
    after
        .command("backroom:preflight --json --strict")
        .await
        .assert_exit_code(3)
        .assert_output_contains("approval_above");
    deliver(after, &run).await;
    let stored = stored_run(after, &run).await;
    assert_eq!(stored.status, RunStatus::Stale);
    assert_eq!(error_code(&stored), "limits_changed");
    assert_eq!(imported(after).await, 0, "nothing imported");
    deploys.drop().await;
}

/// An approved commit runs when the threshold drops or goes away, under the same roles: the
/// approval it has is what's asked now, or stricter.
#[laravel::test]
async fn an_approved_commit_still_runs_when_its_approval_still_fits() {
    for (before, now) in [
        (Variant::ImportAboveThree, Variant::Base),
        (Variant::Base, Variant::ImportOpen),
    ] {
        let mut deploys = Deploys::new_as(before).await;
        let worker = worker(&deploys.before).await;
        let admin_before = admin(&deploys.before).await;
        let check = checked(&deploys.before, &worker).await;
        let approval = approval_of(&commit(&deploys.before, &worker, &check).await);
        let run = approved_run(&deploys.before, &admin_before, &approval).await;
        let after = deploys.deploy(Source::Parcels, now).await;
        deliver(after, &run).await;
        assert_eq!(stored_run(after, &run).await.status, RunStatus::Succeeded, "{now:?}");
        assert_eq!(imported(after).await, 5, "{now:?}");
        deploys.drop().await;
    }
}

/// The approver roles moved to finance: a commit waiting for an admin ends stale when decided,
/// and one an admin already approved ends stale when it starts.
#[laravel::test]
async fn a_commit_ends_stale_when_its_approver_roles_changed() {
    let mut deploys = Deploys::new().await;
    let worker = worker(&deploys.before).await;
    let admin_before = admin(&deploys.before).await;
    let waiting = checked(&deploys.before, &worker).await;
    let waiting = approval_of(&commit(&deploys.before, &worker, &waiting).await);
    let handed_off = checked(&deploys.before, &worker).await;
    let handed_off = approval_of(&commit(&deploys.before, &worker, &handed_off).await);
    let run = approved_run(&deploys.before, &admin_before, &handed_off).await;

    let after = deploys.deploy(Source::Parcels, Variant::ImportFinance).await;
    let admin = admin(after).await;
    let reply = approve(after, &admin, &waiting).await;
    assert_stale_approval(after, &reply, &waiting, "limits_changed", LIMITS).await;
    deliver(after, &run).await;
    let stored = stored_run(after, &run).await;
    assert_eq!(stored.status, RunStatus::Stale);
    assert_eq!(error_code(&stored), "limits_changed");
    assert_eq!(imported(after).await, 0, "nothing imported");
    deploys.drop().await;
}
