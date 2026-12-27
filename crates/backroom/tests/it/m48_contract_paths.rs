//! Every path that executes deferred work compares the contract the work froze with the action's
//! current one, before anything else: a change ends the work `stale (contract_changed)`, and work
//! stored without one ends `stale (contract_missing)`. Nothing runs, and no target is written.

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m48_fixtures::*;

/// A direct action's approval, decided after `on_refusal` changed.
#[laravel::test]
async fn a_direct_approval_ends_stale_when_its_refusal_mode_changed() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 2).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "ship", &ids, json!({})).await;
    let after = deploys.deploy(Source::Parcels, Variant::SkipAndReport).await;
    let admin = admin(after).await;
    let heard = notices(after, &approval).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    assert_eq!(
        notices(after, &approval).await,
        heard + 1,
        "the requester hears it went stale"
    );
    deploys.drop().await;
}

/// Unchanged, every path executes (a compare that always fails would fail this).
#[laravel::test]
async fn unchanged_work_executes_on_every_path() {
    let mut deploys = Deploys::new_on(Source::NoTrash).await;
    let ids = seed(&deploys.before, 5).await;
    let worker = worker(&deploys.before).await;
    let delegate = delegate(&deploys.before).await;
    let direct = pending(&deploys.before, &worker, "ship", &ids[..1], json!({})).await;
    let swept = pending(&deploys.before, &worker, "sweep", &ids[1..2], json!({})).await;
    let packed = queued(&deploys.before, &worker, "pack", &ids[2..3]).await;
    let linked = pending(
        &deploys.before,
        &worker,
        "@attach.tags",
        &ids[3..4],
        json!({ "ids": [1] }),
    )
    .await;
    let request = delete_request(&deploys.before, &delegate, ids[4]).await;
    let after = deploys.deploy(Source::NoTrash, Variant::Base).await;
    let admin = admin(after).await;
    let inspect = after
        .command(&format!(
            "backroom:inspect {SLUG} --kind human --role admin --explain --json"
        ))
        .await;
    inspect.assert_successful();
    let explanation: serde_json::Value = serde_json::from_str(inspect.output()).unwrap();
    assert!(
        explanation["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["subject"]["action"] == "@attach.tags" && d["revision"] == 1)
    );
    let report = preflight(after, "--strict", 0).await;
    assert_eq!(report["groups"].as_array().unwrap().len(), 5, "{report}");
    assert!(
        report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["verdict"] == "compatible"),
        "{report}"
    );
    approve(after, &admin, &direct).await.assert_ok();
    approve(after, &admin, &swept).await.assert_ok();
    approve(after, &admin, &linked).await.assert_ok();
    confirm(after, &request).await.assert_ok();
    deliver(after, &packed).await;
    let run = stored_approval(after, &swept).await.run_id.expect("a run");
    assert_eq!(
        stored_run(after, &run).await.status,
        backroom::runs::RunStatus::Succeeded
    );
    assert_eq!(
        stored_run(after, &packed).await.status,
        backroom::runs::RunStatus::Succeeded
    );
    assert_eq!(touched(after).await.0, [1, 1, 1, 0]);
    assert_eq!(
        common::count(after, "SELECT COUNT(*) FROM m48_parcel_tag").await,
        1,
        "linked"
    );
    assert_eq!(
        common::count(after, "SELECT COUNT(*) FROM m48_parcels").await,
        4,
        "deleted"
    );
    deploys.drop().await;
}

/// A queued action's approval, decided after the action stopped being queued: no run.
#[laravel::test]
async fn a_queued_approval_ends_stale_when_the_action_runs_directly_now() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "sweep", &ids, json!({})).await;
    let after = deploys.deploy(Source::Parcels, Variant::NotQueued).await;
    let admin = admin(after).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    assert_eq!(common::count(after, "SELECT COUNT(*) FROM backroom_runs").await, 0);
    deploys.drop().await;
}

/// An approved run whose action became destructive after the hand-off, before delivery.
#[laravel::test]
async fn an_approved_run_ends_stale_when_its_action_changed_after_the_hand_off() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let admin = admin(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "sweep", &ids, json!({})).await;
    let run = approved_run(&deploys.before, &admin, &approval).await;
    let after = deploys.deploy(Source::Parcels, Variant::Destructive).await;
    deliver(after, &run).await;
    assert_stale_run(after, &run, "contract_changed").await;
    deploys.drop().await;
}

/// A run queued directly, delivered after its action moved to one record.
#[laravel::test]
async fn a_queued_run_ends_stale_when_its_target_kind_changed() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let run = queued(&deploys.before, &worker, "pack", &ids).await;
    let after = deploys.deploy(Source::Parcels, Variant::Single).await;
    deliver(after, &run).await;
    assert_stale_run(after, &run, "contract_changed").await;
    deploys.drop().await;
}

/// A revision bump ends both an approval and a queued run of the action stale.
#[laravel::test]
async fn work_ends_stale_when_its_action_was_revised() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 2).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "ship", &ids[..1], json!({})).await;
    let run = queued(&deploys.before, &worker, "pack", &ids[1..]).await;
    let after = deploys.deploy(Source::Parcels, Variant::Revised).await;
    let report = preflight(after, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "contract_changed"), 2, "{report}");
    let admin = admin(after).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    deliver(after, &run).await;
    assert_stale_run(after, &run, "contract_changed").await;
    deploys.drop().await;
}

/// The first push was lost; the change lands before the reconciler pushes again, and the
/// delivery it pushed compares too.
#[laravel::test]
async fn a_redelivered_run_compares_its_contract_again() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let run = queued(&deploys.before, &worker, "pack", &ids).await;
    let after = deploys.deploy(Source::Parcels, Variant::Single).await;
    let later = laravel::time::Timestamp::now()
        .checked_add(laravel::time::SignedDuration::from_mins(3))
        .expect("a time");
    let reconciled = after
        .scope(async move || backroom::testing::travel_to(later, backroom::runs::reconcile()).await)
        .await
        .expect("reconciled");
    assert_eq!(reconciled.redispatched, 1, "pushed again");
    let stored = stored_run(after, &run).await;
    assert_eq!(stored.dispatch_seq, 2);
    assert_stale_run(after, &run, "contract_changed").await;
    deploys.drop().await;
}

/// A relation request decided after its pivot columns, its related table or its
/// related key changed links nothing.
#[laravel::test]
async fn a_relation_approval_ends_stale_when_its_relation_was_remapped() {
    for source in [Source::Remapped, Source::Labels, Source::TagsByRef] {
        let mut deploys = Deploys::new().await;
        let ids = seed(&deploys.before, 1).await;
        let worker = worker(&deploys.before).await;
        let approval = pending(&deploys.before, &worker, "@attach.tags", &ids, json!({ "ids": [1] })).await;
        let after = deploys.deploy(source, Variant::Base).await;
        let report = preflight(after, "--strict", 3).await;
        assert_eq!(verdict_count(&report, "contract_changed"), 1, "{report}");
        let admin = admin(after).await;
        let reply = approve(after, &admin, &approval).await;
        assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
        assert_eq!(
            common::count(after, "SELECT COUNT(*) FROM m48_parcel_tag").await,
            0,
            "{source:?}: no link"
        );
        deploys.drop().await;
    }
}

/// A remapped relation request is ended stale even when the relation's pivot table is gone now:
/// it never runs, so the pivot's state doesn't matter, and it doesn't stay pending behind a `503`.
#[laravel::test]
async fn a_remapped_relation_approval_ends_stale_when_its_pivot_is_gone() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "@attach.tags", &ids, json!({ "ids": [1] })).await;
    execute(&deploys.before, "DROP TABLE m48_parcel_tag".to_owned()).await;
    let after = deploys.deploy(Source::Remapped, Variant::Base).await;
    let admin = admin(after).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    deploys.drop().await;
}

/// Everything that asks whether someone may decide an outdated relation request agrees: the
/// request's view offers the decision, the waiting count counts it, and rejecting it works, even
/// though its frozen keys no longer read as the same records through the relation.
#[laravel::test]
async fn every_decision_path_agrees_on_an_outdated_relation_request() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "@attach.tags", &ids, json!({ "ids": [1] })).await;
    let after = deploys.deploy(Source::TagsByRef, Variant::Base).await;
    let admin = admin(after).await;
    let view = after
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json();
    assert_eq!(view["data"]["decision"]["can_decide"], true, "{view}");
    let rows = after
        .get(format!("{API}/approvals?view=waiting"))
        .token(&admin)
        .await
        .json();
    assert_eq!(rows["data"][0]["id"], approval.as_str(), "{rows}");
    assert_eq!(rows["data"][0]["decision"]["can_decide"], true, "{rows}");
    let waiting = after.get(format!("{API}/approvals/waiting")).token(&admin).await.json();
    assert_eq!(waiting["count"], 1, "{waiting}");
    let reply = after
        .post(format!("{API}/approvals/{approval}/reject"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.json());
    assert_eq!(
        stored_approval(after, &approval).await.status,
        backroom::ApprovalStatus::Rejected
    );
    assert_eq!(
        common::count(after, "SELECT COUNT(*) FROM m48_parcel_tag").await,
        0,
        "no link"
    );
    deploys.drop().await;
}

/// An agent acting for `user:2`, whose hard deletes its owner confirms.
async fn delegate(app: &Application) -> String {
    delegate_with_mode(app, AccessMode::Standard).await
}

async fn delegate_with_mode(app: &Application, mode: AccessMode) -> String {
    app.scope(async || {
        let minted = backroom::panel()
            .await?
            .mint(Token::delegated(2, "helper").role("worker").mode(mode))
            .await?;
        Ok::<_, backroom::BackroomError>(minted.secret.expose().to_owned())
    })
    .await
    .expect("minted")
}

/// Asks to delete parcel `id` as `delegate`; returns the confirmation request's id.
async fn delete_request(app: &Application, delegate: &str, id: i64) -> String {
    let reply = app
        .delete(format!("{API}/resources/{SLUG}/records/{id}"))
        .token(delegate)
        .await;
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body["approval_id"].as_str().expect("a request").to_owned()
}

/// The owner (`user:2`) confirms request `id` in their session, as only a person can.
async fn confirm(app: &Application, id: &str) -> laravel::testing::TestResponse {
    let owner = app
        .scope(async || common::User::find(2).await)
        .await
        .expect("read")
        .expect("the owner");
    app.post(format!("/admin/api/v2/approvals/{id}/approve"))
        .acting_as(&owner)
        .json(json!({}))
        .await
}

/// A confirmed delete after the resource took up soft deletes: the row stays.
#[laravel::test]
async fn a_delete_confirmation_ends_stale_when_the_resource_started_trashing() {
    let mut deploys = Deploys::new_on(Source::NoTrash).await;
    let ids = seed(&deploys.before, 1).await;
    worker(&deploys.before).await;
    let delegate = delegate(&deploys.before).await;
    let request = delete_request(&deploys.before, &delegate, ids[0]).await;
    let after = deploys.deploy(Source::Parcels, Variant::Base).await;
    let report = preflight(after, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "contract_changed"), 1, "{report}");
    let reply = confirm(after, &request).await;
    assert_stale_approval(after, &reply, &request, "contract_changed", CHANGED).await;
    assert_eq!(
        common::count(after, "SELECT COUNT(*) FROM m48_parcels WHERE deleted_at IS NULL").await,
        1,
        "the row is still there"
    );
    deploys.drop().await;
}

/// A confirmed delete after the resource moved to another connection: the approval is claimed and
/// ends where it is stored, and the row stays.
#[laravel::test]
async fn a_delete_confirmation_ends_stale_when_the_resource_changed_its_connection() {
    let mut deploys = Deploys::new_on(Source::NoTrash).await;
    let ids = seed(&deploys.before, 1).await;
    worker(&deploys.before).await;
    let delegate = delegate(&deploys.before).await;
    let request = delete_request(&deploys.before, &delegate, ids[0]).await;
    let after = deploys.deploy(Source::Elsewhere, Variant::Base).await;
    let reply = confirm(after, &request).await;
    assert_stale_approval(after, &reply, &request, "contract_changed", CHANGED).await;
    assert_eq!(common::count(after, "SELECT COUNT(*) FROM m48_parcels").await, 1);
    deploys.drop().await;
}

/// A hand-written store names no table, so only its connection tells that a delete would no longer
/// commit with the approval.
#[laravel::test]
async fn a_delete_confirmation_ends_stale_when_a_store_left_the_approvals_connection() {
    for (source, kept) in [(Source::Handwritten, false), (Source::HandwrittenApart, true)] {
        let mut deploys = Deploys::new_on(Source::Handwritten).await;
        let ids = seed(&deploys.before, 1).await;
        worker(&deploys.before).await;
        let delegate = delegate(&deploys.before).await;
        let request = delete_request(&deploys.before, &delegate, ids[0]).await;
        let after = deploys.deploy(source, Variant::Base).await;
        let report = preflight(after, "--strict", if kept { 3 } else { 0 }).await;
        assert_eq!(
            verdict_count(&report, "contract_changed"),
            u64::from(kept),
            "{source:?}: {report}"
        );
        let reply = confirm(after, &request).await;
        if kept {
            assert_stale_approval(after, &reply, &request, "contract_changed", CHANGED).await;
        } else {
            reply.assert_ok();
        }
        let rows = common::count(after, "SELECT COUNT(*) FROM m48_parcels").await;
        assert_eq!(rows, i64::from(kept), "{source:?}");
        deploys.drop().await;
    }
}

/// The slug moved to another table, or to a model that keys the same table by
/// another column: the stored ids would address other rows.
#[laravel::test]
async fn work_ends_stale_when_its_slug_reads_other_rows_now() {
    // An approval, decided on the crates.
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker_token = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker_token, "ship", &ids, json!({})).await;
    let after = deploys.deploy(Source::Crates, Variant::Base).await;
    let admin = admin(after).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    deploys.drop().await;

    // A run, delivered under the model keyed by `ref_id`.
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker_token = worker(&deploys.before).await;
    let run = queued(&deploys.before, &worker_token, "pack", &ids).await;
    let after = deploys.deploy(Source::ByRef, Variant::Base).await;
    deliver(after, &run).await;
    assert_stale_run(after, &run, "contract_changed").await;
    deploys.drop().await;
}

/// Work stored without a contract (before the upgrade) ends `contract_missing` on every
/// path.
#[laravel::test]
async fn work_stored_without_a_contract_ends_missing() {
    let mut deploys = Deploys::new_on(Source::NoTrash).await;
    let ids = seed(&deploys.before, 3).await;
    let worker_token = worker(&deploys.before).await;
    let delegate = delegate(&deploys.before).await;
    let approval = pending(&deploys.before, &worker_token, "ship", &ids[..1], json!({})).await;
    let request = delete_request(&deploys.before, &delegate, ids[1]).await;
    let run = queued(&deploys.before, &worker_token, "pack", &ids[2..]).await;
    execute(
        &deploys.before,
        "UPDATE backroom_approvals SET contract_json = NULL".to_owned(),
    )
    .await;
    execute(
        &deploys.before,
        "UPDATE backroom_runs SET contract_json = NULL".to_owned(),
    )
    .await;
    let after = deploys.deploy(Source::NoTrash, Variant::Base).await;
    let admin = admin(after).await;
    let report = preflight(after, "--strict", 0).await;
    assert_eq!(verdict_count(&report, "already_stale"), 3, "{report}");
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_missing", MISSING).await;
    let reply = confirm(after, &request).await;
    assert_stale_approval(after, &reply, &request, "contract_missing", MISSING).await;
    deliver(after, &run).await;
    assert_stale_run(after, &run, "contract_missing").await;
    assert_eq!(common::count(after, "SELECT COUNT(*) FROM m48_parcels").await, 3);
    deploys.drop().await;
}

/// The contract comes first, before the requester is reloaded: changed and demoted reads
/// `contract_changed`, not a denial.
#[laravel::test]
async fn the_contract_is_compared_before_the_requester() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker_token = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker_token, "ship", &ids, json!({})).await;
    let after = deploys.deploy(Source::Parcels, Variant::SkipAndRolesGone).await;
    common::register_token_user_in(after, "user:2", &[]).await;
    let admin = admin(after).await;
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "contract_changed", CHANGED).await;
    deploys.drop().await;
}

/// The run ended `stale` with `code`, and nothing was touched.
async fn assert_stale_run(app: &Application, run: &str, code: &str) {
    let stored = stored_run(app, run).await;
    assert_eq!(stored.status, backroom::runs::RunStatus::Stale, "{run}");
    assert_eq!(error_code(&stored), code, "{run}");
    assert!(untouched(app).await, "nothing ran");
}

// --- imports -----------------------------------------------------------------------------------

const TWO_ROWS: &[u8] = b"name,status\nN-1,new\nN-2,new\n";
const ONE_ROW: &[u8] = b"name,status\nN-1,new\n";

/// A finished check of `bytes` in `mode` on `app` as `token`; returns its id.
async fn check(app: &Application, token: &str, bytes: &[u8], mode: &str) -> String {
    let check = crate::m39_fixtures::checked_on(app, token, SLUG, "parcels.csv", bytes, json!({ "mode": mode })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    assert!(check["result"]["data"]["would_write"].as_i64() > Some(0), "{check}");
    check["id"].as_str().expect("a check").to_owned()
}

/// The parcels' names, in order.
async fn names(app: &Application) -> Vec<String> {
    app.scope(async || {
        laravel::db::table("m48_parcels")
            .order_by(laravel::db::col("id").asc())
            .pluck::<String>("name")
            .await
    })
    .await
    .expect("names")
}

/// An import commit's approval decided after the import's match column changed: `stale`,
/// with the import's own message.
#[laravel::test]
async fn an_import_approval_ends_stale_when_its_settings_changed() {
    let mut deploys = Deploys::new().await;
    seed(&deploys.before, 1).await;
    let worker_token = worker(&deploys.before).await;
    let checked = check(&deploys.before, &worker_token, TWO_ROWS, "upsert").await;
    let reply = crate::m39_fixtures::request_commit(&deploys.before, &worker_token, SLUG, &checked).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let approval = reply.json()["approval_id"].as_str().expect("pending").to_owned();
    let after = deploys.deploy(Source::Parcels, Variant::MatchOnKey).await;
    assert_refused_before_import_drift(after).await;
    let admin = admin(after).await;
    let report = preflight(after, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "settings_changed"), 1, "{report}");
    assert_eq!(
        report["groups"].as_array().unwrap().len(),
        1,
        "consumed check: {report}"
    );
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "stale", SETTINGS).await;
    assert_eq!(names(after).await, ["P-1"], "nothing imported");
    deploys.drop().await;
}

/// The message of an import whose settings changed since its check.
const SETTINGS: &str = "The import's settings changed since this file was checked. Check it again.";

/// The settings are read for the requester: an agent's 80 rows no longer fit its own
/// limit, whoever decides.
#[laravel::test]
async fn an_import_approval_reads_the_settings_for_its_requester() {
    let mut deploys = Deploys::new().await;
    worker(&deploys.before).await;
    let agent_token = delegate_with_mode(&deploys.before, AccessMode::Standard).await;
    let mut csv = String::from("name,status\n");
    for row in 1..=80 {
        csv.push_str(&format!("N-{row},new\n"));
    }
    let checked = check(&deploys.before, &agent_token, csv.as_bytes(), "create").await;
    let reply = crate::m39_fixtures::request_commit(&deploys.before, &agent_token, SLUG, &checked).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let approval = reply.json()["approval_id"].as_str().expect("pending").to_owned();
    let after = deploys.deploy(Source::Parcels, Variant::AgentRows).await;
    assert_refused_before_import_drift(after).await;
    let admin = admin(after).await;
    let report = preflight(after, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "settings_changed"), 1, "{report}");
    assert_eq!(
        report["groups"].as_array().unwrap().len(),
        1,
        "consumed check: {report}"
    );
    let reply = approve(after, &admin, &approval).await;
    assert_stale_approval(after, &reply, &approval, "stale", SETTINGS).await;
    assert!(names(after).await.is_empty(), "nothing imported");
    deploys.drop().await;
}

/// A commit is requested only while its check's contract still holds: the check
/// previewed another table, or was made before the upgrade.
#[laravel::test]
async fn a_commit_request_needs_its_checks_contract() {
    let mut deploys = Deploys::new().await;
    let worker_before = worker(&deploys.before).await;
    let checked = check(&deploys.before, &worker_before, ONE_ROW, "create").await;
    let after = deploys.deploy(Source::Crates, Variant::Base).await;
    let report = preflight(after, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "contract_changed"), 1, "{report}");
    let worker_token = worker(after).await;
    let reply = crate::m39_fixtures::request_commit(after, &worker_token, SLUG, &checked).await;
    let body = reply.json();
    assert_eq!(reply.status(), 409, "{body}");
    assert_eq!(body["error"]["message"], CHANGED, "{body}");
    let commits = "SELECT COUNT(*) FROM backroom_runs WHERE action_name = '@import'";
    assert_eq!(common::count(after, commits).await, 0, "no commit run");
    assert_eq!(common::count(after, "SELECT COUNT(*) FROM backroom_approvals").await, 0);
    assert_eq!(crate::m39_fixtures::audits(after, "resource.updated", None).await, 0);
    assert_eq!(crate::m39_fixtures::audits(after, "resource.created", None).await, 0);
    let held =
        format!("SELECT COUNT(*) FROM backroom_uploads WHERE record_key = 'run:{checked}' AND status = 'attached'");
    assert_eq!(
        common::count_sql(after, held).await,
        1,
        "the check still holds its file"
    );
    // No slot is held: a check on the crates commits.
    let fresh = check(after, &worker_token, ONE_ROW, "create").await;
    let committed = crate::m39_fixtures::commit_on(after, &worker_token, SLUG, &fresh).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    deploys.drop().await;

    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let worker_token = worker(app).await;
    let checked = check(app, &worker_token, ONE_ROW, "create").await;
    execute(
        app,
        format!("UPDATE backroom_runs SET contract_json = NULL WHERE id = '{checked}'"),
    )
    .await;
    let reply = crate::m39_fixtures::request_commit(app, &worker_token, SLUG, &checked).await;
    let body = reply.json();
    assert_eq!(reply.status(), 409, "{body}");
    assert_eq!(body["error"]["message"], MISSING, "{body}");
    let dry = app
        .post(format!("{API}/resources/{SLUG}/actions/@import/dry-run"))
        .token(&worker_token)
        .json(json!({ "input": { "check": checked } }))
        .await;
    let body = dry.json();
    assert_eq!(dry.status(), 409, "{body}");
    assert_eq!(body["error"]["message"], MISSING, "{body}");
    assert!(names(app).await.is_empty(), "nothing imported");
    deploys.drop().await;
}

async fn preflight(app: &Application, args: &str, exit: u8) -> serde_json::Value {
    let result = app.command(&format!("backroom:preflight --json {args}")).await;
    assert_eq!(
        result.exit_code(),
        exit,
        "{} {}",
        result.output(),
        result.error_output()
    );
    serde_json::from_str(result.output()).expect("one object")
}
fn verdict_count(report: &serde_json::Value, code: &str) -> u64 {
    report["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .filter(|g| g["verdict"] == code)
        .map(|g| g["count"].as_u64().unwrap())
        .sum()
}

#[laravel::test]
async fn preflight_checks_all_grants_and_leaves_token_usage_unchanged() {
    let mut deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 3).await;
    let token = worker(app).await;
    let approval = pending(app, &token, "ship", &ids[..1], json!({})).await;
    let direct = queued(app, &token, "pack", &ids[1..2]).await;
    let delegated = delegate(app).await;
    let held = pending(app, &delegated, "wipe", &ids[2..], json!({})).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    confirm(app, &held).await.assert_ok();
    drop(queue);
    let confirmed = stored_approval(app, &held).await.run_id.expect("run");
    execute(app, "UPDATE backroom_tokens SET last_used_at=NULL".to_owned()).await;
    let after = deploys.deploy(Source::Parcels, Variant::ChangeGrants).await;
    let report = preflight(after, "--panel main", 0).await;
    assert_eq!(report, preflight(after, "--strict", 3).await);
    assert_eq!(report["blocking"], 3, "{report}");
    for code in [
        "approval_requirement_changed",
        "approval_required",
        "now_needs_approval",
    ] {
        assert_eq!(verdict_count(&report, code), 1, "{report}");
    }
    assert_eq!(
        common::count(
            after,
            "SELECT COUNT(*) FROM backroom_tokens WHERE last_used_at IS NOT NULL"
        )
        .await,
        0
    );
    let admin = admin(after).await;
    approve(after, &admin, &approval).await.assert_status(403);
    for id in [direct, confirmed] {
        deliver(after, &id).await;
        assert_eq!(stored_run(after, &id).await.status, backroom::runs::RunStatus::Denied);
    }
    assert!(untouched(after).await);
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_direct_run_now_needs_confirmation() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 1).await;
    worker(app).await;
    let token = delegate(app).await;
    execute(
        app,
        "UPDATE backroom_tokens SET access_mode='full' WHERE on_behalf_of IS NOT NULL".to_owned(),
    )
    .await;
    let run = queued(app, &token, "wipe", &ids).await;
    execute(
        app,
        "UPDATE backroom_tokens SET access_mode='standard' WHERE on_behalf_of IS NOT NULL".to_owned(),
    )
    .await;
    let report = preflight(app, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "approval_required"), 1, "{report}");
    deliver(app, &run).await;
    assert_eq!(stored_run(app, &run).await.status, backroom::runs::RunStatus::Denied);
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_separates_refused_requesters_from_unreadable_evidence() {
    for (variant, role, exit) in [
        (Variant::Base, "nobody", 0),
        (Variant::ResolverMissing, "worker", 0),
        (Variant::Base, "flaky", 3),
        (Variant::ResolverPanic, "worker", 3),
    ] {
        let mut deploys = Deploys::new().await;
        let app = &deploys.before;
        let ids = seed(app, 1).await;
        let token = worker(app).await;
        queued(app, &token, "pack", &ids).await;
        execute(app, format!("UPDATE users SET role='{role}' WHERE id=2")).await;
        let app = deploys.deploy(Source::Parcels, variant).await;
        let report = preflight(app, "--strict", exit).await;
        assert_eq!(
            report["unreadable"],
            u64::from(exit != 0),
            "{variant:?} {role}: {report}"
        );
        assert_eq!(
            verdict_count(&report, "already_stale"),
            u64::from(exit == 0),
            "{report}"
        );
        assert!(!report.to_string().contains("sentinel"));
        deploys.drop().await;
    }
}

#[laravel::test]
async fn preflight_filters_unknown_keys_and_keeps_removed_identifiers() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 2).await;
    let token = worker(app).await;
    let run = queued(app, &token, "pack", &ids).await;
    let contract = stored_run(app, &run).await.contract_json.unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&contract).unwrap();
    value["sentinel-secret"] = json!("sentinel-secret");
    value["revision"] = json!(7);
    execute(app, format!("UPDATE backroom_runs SET contract_json='{value}'")).await;
    let report = preflight(app, "--strict", 3).await;
    assert_eq!(report["groups"][0]["changed_fields"], json!(["revision"]), "{report}");
    assert!(!report.to_string().contains("sentinel"));
    app.command("backroom:preflight")
        .await
        .assert_successful()
        .assert_output_missing("sentinel");
    execute(
        app,
        "UPDATE backroom_runs SET panel='legacy',resource_slug='archived',action_name='pack-old'".to_owned(),
    )
    .await;
    let report = preflight(app, "--panel legacy --strict", 3).await;
    assert_eq!(
        report["groups"][0],
        json!({"panel":"legacy","kind":"queued","resource":"archived","action":"pack-old","verdict":"panel_removed","count":1,"changed_fields":[]})
    );
    execute(
        app,
        "UPDATE backroom_runs SET action_name='! sentinel-secret'".to_owned(),
    )
    .await;
    let report = preflight(app, "--strict", 3).await;
    assert_eq!(report["groups"][0]["action"], "<removed>");
    assert_eq!(report["groups"][0]["resource"], "archived");
    assert_eq!(preflight(app, "--panel main --strict", 0).await["groups"], json!([]));
    assert_eq!(
        preflight(app, "--panel misspelled", 1).await,
        json!({"error":"invalid_panel"})
    );
    app.command("backroom:preflight --panel").await.assert_exit_code(2);
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_counts_corruption_once_and_reports_missing_projections() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 2).await;
    let token = worker(app).await;
    pending(app, &token, "ship", &ids[..1], json!({})).await;
    queued(app, &token, "pack", &ids[1..]).await;
    for column in ["contract_json", "target_ids_json"] {
        execute(app, format!("UPDATE backroom_runs SET {column}='malformed'")).await;
        let report = preflight(app, "--strict", 3).await;
        assert_eq!(report["unreadable"], 1, "{report}");
        assert_eq!(verdict_count(&report, "compatible"), 1, "{report}");
        assert_eq!(report["blocking"], 0);
    }
    execute(app, "ALTER TABLE backroom_runs DROP COLUMN contract_json".to_owned()).await;
    let report = preflight(app, "--strict", 3).await;
    assert_eq!(
        report["migration_required"],
        json!(["import_check", "queued"]),
        "{report}"
    );
    assert_eq!(verdict_count(&report, "compatible"), 1);
    execute(app, "DROP TABLE backroom_approvals".to_owned()).await;
    assert_eq!(
        preflight(app, "", 0).await["migration_required"],
        json!(["approval", "import_check", "queued"])
    );
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_retained_check_needs_approval_until_its_file_is_consumed() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let token = worker(app).await;
    let id = check(app, &token, TWO_ROWS, "create").await;
    let report = preflight(app, "--strict", 0).await;
    assert_eq!(verdict_count(&report, "needs_approval"), 1, "{report}");
    execute(app, "UPDATE backroom_runs SET result_json='malformed'".to_owned()).await;
    assert_eq!(preflight(app, "--strict", 3).await["unreadable"], 1);
    execute(
        app,
        format!("UPDATE backroom_uploads SET record_key='consumed' WHERE record_key='run:{id}'"),
    )
    .await;
    assert_eq!(preflight(app, "--strict", 0).await["groups"], json!([]));
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_checks_liveness_before_decoding_requests() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 3).await;
    let token = worker(app).await;
    pending(app, &token, "ship", &ids[..1], json!({})).await;
    let running = queued(app, &token, "pack", &ids[1..2]).await;
    queued(app, &token, "pack", &ids[2..]).await;
    execute(
        app,
        "UPDATE backroom_approvals SET expires_at=created_at, contract_json='bad'".to_owned(),
    )
    .await;
    execute(
        app,
        "UPDATE backroom_runs SET start_by=queued_at, target_ids_json='bad'".to_owned(),
    )
    .await;
    execute(
        app,
        format!("UPDATE backroom_runs SET status='running' WHERE id='{running}'"),
    )
    .await;
    let report = preflight(app, "--strict", 0).await;
    assert_eq!(verdict_count(&report, "running"), 1, "{report}");
    assert_eq!(verdict_count(&report, "start_expired"), 1, "{report}");
    assert_eq!(report["groups"].as_array().unwrap().len(), 2);
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_requires_the_same_unexpired_sealed_file() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let token = worker(app).await;
    let first = check(app, &token, TWO_ROWS, "create").await;
    let second = check(app, &token, ONE_ROW, "create").await;
    execute(
        app,
        format!("UPDATE backroom_uploads SET purge_after=created_at WHERE record_key='run:{first}'"),
    )
    .await;
    assert_eq!(verdict_count(&preflight(app, "--strict", 0).await, "compatible"), 1);
    // Keep an otherwise live ledger row on the first run, but for another file.
    execute(
        app,
        format!("UPDATE backroom_uploads SET record_key='run:{first}' WHERE record_key='run:{second}'"),
    )
    .await;
    assert_eq!(preflight(app, "--strict", 0).await["groups"], json!([]));
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_checks_a_pending_imports_stored_roles_even_for_a_confirmation() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let token = worker(app).await;
    let checked = check(app, &token, TWO_ROWS, "create").await;
    let reply = crate::m39_fixtures::request_commit(app, &token, SLUG, &checked).await;
    reply.assert_status(202);
    // Keep the matching admin roles on a historical confirmation. Today's
    // declaration needs a nonempty role set to boot.
    execute(app, "UPDATE backroom_approvals SET confirm_by_id='user:2'".to_owned()).await;
    let report = preflight(app, "--strict", 0).await;
    assert_eq!(verdict_count(&report, "compatible"), 1, "{report}");
    execute(app, "UPDATE backroom_approvals SET approver_roles='[]'".to_owned()).await;
    let report = preflight(app, "--strict", 3).await;
    assert_eq!(verdict_count(&report, "limits_changed"), 1, "{report}");
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_skips_a_succeeded_check_without_a_finish_time() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let token = worker(app).await;
    let checked = check(app, &token, TWO_ROWS, "create").await;
    execute(app, "UPDATE backroom_runs SET finished_at=NULL".to_owned()).await;
    let report = preflight(app, "--strict", 0).await;
    assert_eq!(report["groups"], json!([]));
    assert_eq!(report["unreadable"], 0);
    let reply = crate::m39_fixtures::request_commit(app, &token, SLUG, &checked).await;
    reply.assert_status(422);
    assert!(reply.json()["error"]["fields"].get("check").is_some());
    deploys.drop().await;
}

#[laravel::test]
async fn preflight_reads_requesters_from_before_the_circuit_breaker_columns() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 2).await;
    let token = worker(app).await;
    pending(app, &token, "ship", &ids[..1], json!({})).await;
    queued(app, &token, "pack", &ids[1..]).await;
    let migrated = preflight(app, "--strict", 0).await;
    assert_eq!(verdict_count(&migrated, "compatible"), 2, "{migrated}");
    // A database the guardrails' migration hasn't reached yet.
    for column in ["tripped_mode", "tripped_at", "tripped_reason", "tripped_trace"] {
        execute(app, format!("ALTER TABLE backroom_tokens DROP COLUMN {column}")).await;
    }
    assert_eq!(preflight(app, "--strict", 0).await, migrated);
    deploys.drop().await;
}
