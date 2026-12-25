//! `on_refusal = skip_and_report`: an action on explicit targets runs on those it can and
//! reports the rest (`out_of_scope`, `refused`, `stale_context`, `changed`), on every path: a
//! direct run, a dry run, an approval (frozen at the request, checked again per target at
//! approve) and a queued run (seeded with the rejections, checked again at start).

use crate::common;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use backroom::approvals::{self, ActionRequest, ApprovalStatus};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{BackroomResult, PanelRuntime};
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m38_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        // Approvers don't read the status, so they never see why `can_run` refused a parcel.
        f.field(Parcel::status).read_roles(["admin", "worker"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["worker"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).ne("hidden"))
            .scope(["approver"], Ops::READ, field(Parcel::owner).ne("secret"))
    }

    fn actions() -> Actions<Self> {
        actions![ship, ship_each, ship_approved, ship_later, ship_approved_later]
    }
}

// --- What each body saw (tests run concurrently, so per scenario) ---------------------------

static SEEN: LazyLock<Mutex<HashMap<String, Vec<i64>>>> = LazyLock::new(Mutex::default);

fn saw(scenario: &str, ids: impl IntoIterator<Item = i64>) {
    SEEN.lock().unwrap().entry(scenario.to_owned()).or_default().extend(ids);
}

fn seen(scenario: &str) -> Vec<i64> {
    let mut ids = SEEN.lock().unwrap().get(scenario).cloned().unwrap_or_default();
    ids.sort_unstable();
    ids
}

fn not_locked(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Marks the parcels the body loaded as shipped.
async fn shipped(parcels: &Targets<Parcel>, scenario: &str) -> backroom::Result<ActionResponse> {
    let ids: Vec<i64> = parcels.models().await?.iter().map(|parcel| parcel.id).collect();
    saw(scenario, ids.clone());
    if scenario == "boom" {
        return Err(BackroomError::Internal("the courier is down".into()));
    }
    laravel::db::table("m38_parcels")
        .filter(col("id").is_in(ids))
        .update(values! { status: "shipped" })
        .await?;
    Ok(ActionResponse::message("Shipped."))
}

/// The same, one chunk at a time (a queued body).
async fn shipped_in_chunks(parcels: Targets<Parcel>, scenario: &str) -> backroom::Result<ActionResponse> {
    for chunk in parcels.chunks(2) {
        let scenario = scenario.to_owned();
        chunk
            .run(async move |rows: Vec<Parcel>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                saw(&scenario, ids.clone());
                laravel::db::table("m38_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "shipped" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Shipped."))
}

/// Ships what it can.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    on_refusal = skip_and_report,
    can_run(not_locked, Parcel::status)
)]
async fn ship(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    shipped(&parcels, &scenario).await
}

/// Ships all or nothing.
#[backroom::action(mutating, roles("admin", "worker"), can_run(not_locked, Parcel::status))]
async fn ship_each(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    shipped(&parcels, &scenario).await
}

/// Ships what it can, once an admin or an approver agrees.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    on_refusal = skip_and_report,
    approval(by("admin", "approver")),
    can_run(not_locked, Parcel::status)
)]
async fn ship_approved(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    shipped(&parcels, &scenario).await
}

/// Ships what it can, in the background.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    on_refusal = skip_and_report,
    can_run(not_locked, Parcel::status)
)]
async fn ship_later(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    shipped_in_chunks(parcels, &scenario).await
}

/// Ships what it can, in the background, once an admin or an approver agrees.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    on_refusal = skip_and_report,
    approval(by("admin", "approver")),
    can_run(not_locked, Parcel::status)
)]
async fn ship_approved_later(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    shipped_in_chunks(parcels, &scenario).await
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

/// Parcels `(name, status, owner)`; their ids as strings, in order.
async fn parcels(app: &Application, specs: &[(&str, &str, &str)]) -> Vec<String> {
    let specs: Vec<(String, String, String)> = specs
        .iter()
        .map(|(name, status, owner)| ((*name).to_owned(), (*status).to_owned(), (*owner).to_owned()))
        .collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for (name, status, owner) in specs {
            let id: i64 = laravel::db::table("m38_parcels")
                .insert_get_id(values! { name: name, status: status, owner: owner }, "id")
                .await?;
            ids.push(id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

async fn set(app: &Application, id: &str, column: &'static str, value: &'static str) {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m38_parcels")
            .filter(col("id").eq(id))
            .update(laravel::db::Values::new().set(column, value))
            .await
    })
    .await
    .expect("parcel updated");
}

async fn remove(app: &Application, id: &str) {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m38_parcels")
            .filter(col("id").eq(id))
            .delete()
            .await
    })
    .await
    .expect("parcel removed");
}

async fn status_of(app: &Application, id: &str) -> String {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m38_parcels")
            .filter(col("id").eq(id))
            .value::<String>("status")
            .await
    })
    .await
    .expect("parcel read")
    .expect("parcel exists")
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

async fn act(app: &Application, token: &str, action: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/parcels/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

fn ids_of(n: &[i64]) -> Vec<i64> {
    let mut ids = n.to_vec();
    ids.sort_unstable();
    ids
}

fn int(id: &str) -> i64 {
    id.parse().unwrap()
}

/// `(id, reason_code)` of each entry, sorted.
fn codes(entries: &Value) -> Vec<(String, String)> {
    let mut codes: Vec<(String, String)> = entries
        .as_array()
        .unwrap_or_else(|| panic!("a list: {entries}"))
        .iter()
        .map(|entry| {
            (
                entry["id"].as_str().unwrap_or_default().to_owned(),
                entry["reason_code"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    codes.sort();
    codes
}

fn pair(id: &str, code: &str) -> (String, String) {
    (id.to_owned(), code.to_owned())
}

fn sorted(mut pairs: Vec<(String, String)>) -> Vec<(String, String)> {
    pairs.sort();
    pairs
}

async fn version_of(app: &Application, token: &str, id: &str) -> String {
    let shown = app
        .get(format!("{API}/resources/parcels/records/{id}"))
        .token(token)
        .await;
    shown.assert_ok();
    shown.json()["version"].as_str().expect("a version").to_owned()
}

// --- O1 / O4: a direct run --------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_direct_run_loads_only_the_runnable_targets_and_reports_the_rest(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("p1", "open", "team"),
            ("p2", "open", "team"),
            ("p3", "locked", "team"),
            ("p4", "open", "team"),
            ("p5", "open", "team"),
            ("p6", "locked", "team"),
            ("p7", "open", "team"),
            ("p8", "open", "team"),
            ("p9", "open", "team"),
            ("p10", "open", "hidden"),
        ],
    )
    .await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let mut targets = ids.clone();
    targets.push("999999".to_owned());
    let done = act(
        &app,
        &worker,
        "ship",
        json!({ "target_ids": targets, "input": { "scenario": "o1" } }),
    )
    .await;
    done.assert_ok();
    let body = done.json();
    assert_eq!(body["status"], "completed", "{body}");
    let runnable: Vec<i64> = [0, 1, 3, 4, 6, 7, 8].iter().map(|&index| int(&ids[index])).collect();
    assert_eq!(
        seen("o1"),
        ids_of(&runnable),
        "the body loaded exactly the runnable ones"
    );
    let outcomes = &body["outcomes"];
    assert_eq!(outcomes["completed"], 7, "{body}");
    assert_eq!(
        codes(&outcomes["rejected"]),
        sorted(vec![
            pair(&ids[2], "refused"),
            pair(&ids[5], "refused"),
            pair(&ids[9], "out_of_scope"),
            pair("999999", "out_of_scope"),
        ])
    );
    // O4: a missing record and one outside the scope read the same.
    let entry = |id: &str| {
        outcomes["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id)
            .cloned()
            .unwrap()
    };
    let (missing, hidden) = (entry("999999"), entry(&ids[9]));
    assert_eq!(missing["reason"], hidden["reason"]);
    assert_eq!(entry(&ids[2])["reason"], "This parcel is locked.");
    assert_eq!(outcomes["failed"], json!([]));
    assert_eq!(outcomes["not_attempted"], json!([]));
    assert_eq!(status_of(&app, &ids[2]).await, "locked");
    assert_eq!(status_of(&app, &ids[9]).await, "open");

    // The audit row names the targets that ran and counts the rest.
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let audit = app
        .get(format!("{API}/audit?resource=parcels"))
        .token(&admin)
        .await
        .json();
    let row = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "action.executed")
        .cloned()
        .expect("the executed row");
    let mut audited: Vec<i64> = row["before"]["target_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| int(id.as_str().unwrap()))
        .collect();
    audited.sort_unstable();
    assert_eq!(audited, ids_of(&runnable), "{row}");
    assert_eq!(row["before"]["skipped"], 4, "{row}");
}

#[laravel::test(app = app)]
async fn a_failed_run_audits_the_targets_it_ran_on(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team"), ("p2", "locked", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let failed = act(
        &app,
        &worker,
        "ship",
        json!({ "target_ids": ids, "input": { "scenario": "boom" } }),
    )
    .await;
    failed.assert_status(500);
    assert_eq!(seen("boom"), vec![int(&ids[0])]);
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let audit = app
        .get(format!("{API}/audit?resource=parcels"))
        .token(&admin)
        .await
        .json();
    let row = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "action.executed")
        .cloned()
        .unwrap_or_else(|| panic!("the error row in {audit}"));
    assert_eq!(row["outcome"], "error", "{row}");
    assert_eq!(row["before"]["target_ids"], json!([ids[0]]), "{row}");
    assert_eq!(row["before"]["skipped"], 1, "{row}");
    let subject = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("action.executed"))
                .filter(col("outcome").eq("error"))
                .value::<Option<String>>("subject_id")
                .await
        })
        .await
        .expect("audit read");
    assert_eq!(subject, Some(Some(ids[0].clone())), "one target ran: it is the subject");
}

#[laravel::test(app = app)]
async fn the_body_is_checked_on_the_keys_it_runs_on(app: Application) {
    // A key that isn't one of this model's is rejected like a missing record; the run's own
    // checks see only the keys that run, so it never refuses the whole request.
    let ids = parcels(&app, &[("p1", "open", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let done = act(
        &app,
        &worker,
        "ship",
        json!({ "target_ids": [ids[0], "not-a-key"], "input": { "scenario": "keys" } }),
    )
    .await;
    assert_eq!(done.status(), 200, "{}", done.text());
    let body = done.json();
    assert_eq!(seen("keys"), vec![int(&ids[0])]);
    assert_eq!(
        codes(&body["outcomes"]["rejected"]),
        vec![pair("not-a-key", "out_of_scope")]
    );
}

// --- O2: nothing runnable -----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn nothing_runnable_runs_nothing_and_says_why(app: Application) {
    let ids = parcels(&app, &[("n1", "locked", "team"), ("n2", "open", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let refused = act(
        &app,
        &worker,
        "ship",
        json!({ "target_ids": [ids[0], "999999"], "input": { "scenario": "o2" } }),
    )
    .await;
    refused.assert_status(403);
    let error = &refused.json()["error"];
    assert_eq!(error["code"], "nothing_runnable", "{error}");
    assert_eq!(error["key"], "refusal.nothing_runnable");
    assert_eq!(error["params"], json!({ "action": "Ship" }));
    assert_eq!(error["message"], "Ship can't run on any of these records.");
    assert_eq!(
        codes(&error["rejected"]),
        sorted(vec![pair(&ids[0], "refused"), pair("999999", "out_of_scope")])
    );
    assert_eq!(seen("o2"), Vec::<i64>::new());

    // One stale among them answers 409 with the stale key and every rejection.
    let version = version_of(&app, &worker, &ids[1]).await;
    set(&app, &ids[1], "name", "renamed").await;
    let stale = act(
        &app,
        &worker,
        "ship",
        json!({
            "target_ids": [ids[0], ids[1]],
            "expected_versions": { ids[1].clone(): version },
            "input": { "scenario": "o2" },
        }),
    )
    .await;
    stale.assert_status(409);
    let error = &stale.json()["error"];
    assert_eq!(error["code"], "stale_context", "{error}");
    assert_eq!(error["stale"], json!([ids[1]]));
    assert_eq!(
        codes(&error["rejected"]),
        sorted(vec![pair(&ids[0], "refused"), pair(&ids[1], "stale_context")])
    );
    assert_eq!(seen("o2"), Vec::<i64>::new());
    assert_eq!(status_of(&app, &ids[1]).await, "open");
}

// --- O3: fail_all is unchanged ------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_action_that_fails_all_still_refuses_the_whole_request(app: Application) {
    let ids = parcels(&app, &[("f1", "open", "team"), ("f2", "locked", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let refused = act(
        &app,
        &worker,
        "ship_each",
        json!({ "target_ids": ids, "input": { "scenario": "o3" } }),
    )
    .await;
    refused.assert_status(403);
    let error = &refused.json()["error"];
    assert_eq!(error["code"], "forbidden", "{error}");
    assert_eq!(
        error["message"],
        format!(
            "Ship each can't run on 1 of these records. #{}: This parcel is locked.",
            ids[1]
        )
    );
    assert!(error.get("rejected").is_none(), "{error}");
    assert_eq!(seen("o3"), Vec::<i64>::new());
    // Done, it carries no outcomes.
    let done = act(
        &app,
        &worker,
        "ship_each",
        json!({ "target_ids": [ids[0]], "input": { "scenario": "o3" } }),
    )
    .await;
    done.assert_ok();
    assert!(done.json().get("outcomes").is_none(), "{}", done.json());
}

// --- O9: a dry run ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_dry_run_lists_what_it_would_reject(app: Application) {
    let ids = parcels(&app, &[("d1", "open", "team"), ("d2", "locked", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let dry = app
        .post(format!("{API}/resources/parcels/actions/ship/dry-run"))
        .token(&worker)
        .json(json!({ "target_ids": [ids[0], ids[1], "999999"], "input": { "scenario": "o9" } }))
        .await;
    dry.assert_ok();
    let body = dry.json();
    let targets = &body["targets"];
    assert_eq!(targets["matched"], 3, "{body}");
    assert_eq!(targets["runnable"], 1, "{body}");
    assert_eq!(
        codes(&targets["rejected"]),
        sorted(vec![pair(&ids[1], "refused"), pair("999999", "out_of_scope")])
    );
    assert!(!targets["skipped"].as_array().unwrap().is_empty(), "{body}");
    assert_eq!(seen("o9"), Vec::<i64>::new());
}

// --- O5 / O6: approvals -------------------------------------------------------------------------

async fn request(app: &Application, token: &str, action: &str, ids: &[String], scenario: &str) -> String {
    let requested = act(
        app,
        token,
        action,
        json!({ "target_ids": ids, "input": { "scenario": scenario } }),
    )
    .await;
    requested.assert_status(202);
    requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned()
}

async fn approve(app: &Application, token: &str, id: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(token)
        .json(json!({}))
        .await
}

async fn shown(app: &Application, token: &str, id: &str) -> Value {
    let shown = app.get(format!("{API}/approvals/{id}")).token(token).await;
    shown.assert_ok();
    shown.json()
}

#[laravel::test(app = app)]
async fn an_approval_freezes_its_rejections_and_shows_each_viewer_only_what_it_may_see(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("a1", "open", "team"),
            ("a2", "open", "team"),
            ("b", "locked", "team"),
            ("c", "locked", "secret"),
        ],
    )
    .await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let approver = common::token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approval = request(&app, &worker, "ship_approved", &ids, "o5").await;

    // The admin sees every rejection with its reason.
    let by_admin = shown(&app, &admin, &approval).await;
    let data = &by_admin["data"];
    assert_eq!(data["matched_count"], 4, "{by_admin}");
    assert_eq!(
        codes(&data["rejected"]),
        sorted(vec![pair(&ids[2], "refused"), pair(&ids[3], "refused")])
    );
    assert!(
        data["rejected"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["reason"] == "This parcel is locked."),
        "{by_admin}"
    );
    assert!(
        data["diff_preview"].get("rejected").is_none(),
        "the frozen list never leaves raw: {by_admin}"
    );
    // The approver can't see `c` and doesn't read the status: `b` without a reason, `c` counted.
    let by_approver = shown(&app, &approver, &approval).await;
    let data = &by_approver["data"];
    let text = by_approver.to_string();
    assert!(!text.contains(&format!("\"{}\"", ids[3])), "{text}");
    assert_eq!(codes(&data["rejected"]), vec![pair(&ids[2], "refused")]);
    assert_eq!(data["rejected"][0]["reason"], Value::Null, "{by_approver}");
    let counted: i64 = data["skips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skip| skip["count"].as_i64().unwrap())
        .sum();
    assert_eq!(counted, 2, "{by_approver}");

    // Before the decision, `a2` is locked and `b` unlocked: `a2` is skipped, `b` never runs.
    set(&app, &ids[1], "status", "locked").await;
    set(&app, &ids[2], "status", "open").await;
    let decided = approve(&app, &admin, &approval).await;
    decided.assert_ok();
    assert_eq!(decided.json()["data"]["status"], "executed", "{}", decided.json());
    assert_eq!(seen("o5"), vec![int(&ids[0])]);
    assert_eq!(status_of(&app, &ids[2]).await, "open", "a frozen-out target never runs");

    // The result goes to the requester only.
    assert!(shown(&app, &admin, &approval).await["data"]["result"].is_null());
    let after = shown(&app, &worker, &approval).await;
    let outcomes = &after["data"]["result"]["outcomes"];
    assert_eq!(outcomes["completed"], 1, "{after}");
    assert_eq!(
        codes(&outcomes["rejected"]),
        sorted(vec![
            pair(&ids[1], "refused"),
            pair(&ids[2], "refused"),
            pair(&ids[3], "refused"),
        ])
    );
    // Once `c` leaves the requester's scope, its id leaves the stored outcomes it is shown.
    set(&app, &ids[3], "owner", "hidden").await;
    let later = shown(&app, &worker, &approval).await;
    let text = later.to_string();
    assert!(!text.contains(&format!("\"{}\"", ids[3])), "{text}");
    assert_eq!(
        codes(&later["data"]["result"]["outcomes"]["rejected"]),
        sorted(vec![pair(&ids[1], "refused"), pair(&ids[2], "refused")])
    );
}

#[laravel::test(app = app)]
async fn a_reason_counts_only_for_a_target_the_viewer_sees(app: Application) {
    let ids = parcels(
        &app,
        &[("a", "open", "team"), ("b", "locked", "team"), ("c", "locked", "team")],
    )
    .await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let approval = request(&app, &worker, "ship_approved", &ids, "o5-scope").await;
    // The worker reads the status, but `c` has left its scope since it asked.
    set(&app, &ids[2], "owner", "hidden").await;
    let by_worker = shown(&app, &worker, &approval).await;
    let data = &by_worker["data"];
    let text = by_worker.to_string();
    assert!(!text.contains(&format!("\"{}\"", ids[2])), "{text}");
    assert_eq!(codes(&data["rejected"]), vec![pair(&ids[1], "refused")]);
    assert_eq!(data["rejected"][0]["reason"], "This parcel is locked.", "{by_worker}");
    let mut skips: Vec<(Value, i64)> = data["skips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skip| (skip["reason"].clone(), skip["count"].as_i64().unwrap()))
        .collect();
    skips.sort_by_key(|(reason, _)| reason.to_string());
    assert_eq!(
        skips,
        vec![(json!("This parcel is locked."), 1), (Value::Null, 1)],
        "`c` counts without its reason: {by_worker}"
    );
}

#[laravel::test(app = app)]
async fn an_approval_with_nothing_left_is_denied(app: Application) {
    let ids = parcels(&app, &[("l1", "open", "team"), ("l2", "locked", "team")]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approval = request(&app, &worker, "ship_approved", &ids, "o5-none").await;
    set(&app, &ids[0], "status", "locked").await;
    approve(&app, &admin, &approval).await.assert_status(403);
    let stored = app
        .scope({
            let approval = approval.clone();
            async move || approvals::find(&approval).await
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, ApprovalStatus::Rejected);
    assert_eq!(
        stored.decision_reason.as_deref(),
        Some("Nothing is left to run: every target was skipped.")
    );
    assert_eq!(seen("o5-none"), Vec::<i64>::new());
}

#[laravel::test(app = app)]
async fn an_approved_direct_run_skips_the_targets_that_changed_or_went(app: Application) {
    let ids = parcels(
        &app,
        &[("e1", "open", "team"), ("e2", "open", "team"), ("e3", "open", "team")],
    )
    .await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approval = request(&app, &worker, "ship_approved", &ids, "o6").await;
    set(&app, &ids[0], "name", "edited").await;
    remove(&app, &ids[1]).await;
    let decided = approve(&app, &admin, &approval).await;
    decided.assert_ok();
    assert_eq!(decided.json()["data"]["status"], "executed", "{}", decided.json());
    assert_eq!(seen("o6"), vec![int(&ids[2])]);
    let stored = app
        .scope({
            let approval = approval.clone();
            async move || approvals::find(&approval).await
        })
        .await
        .unwrap()
        .unwrap();
    let outcomes = stored.result.expect("a result")["outcomes"].clone();
    assert_eq!(outcomes["completed"], 1);
    assert_eq!(
        codes(&outcomes["rejected"]),
        sorted(vec![pair(&ids[0], "changed"), pair(&ids[1], "out_of_scope")])
    );
    // The requester is shown the result (the target that ran is still theirs to see), without
    // the record that no longer exists.
    let outcomes = shown(&app, &worker, &approval).await["data"]["result"]["outcomes"].clone();
    assert_eq!(outcomes["completed"], 1);
    assert_eq!(codes(&outcomes["rejected"]), vec![pair(&ids[0], "changed")]);
}

// --- O7 / O8: queued runs ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_approved_queued_run_starts_with_every_rejection_so_far(app: Application) {
    let ids = parcels(
        &app,
        &[("q1", "open", "team"), ("q2", "locked", "team"), ("q3", "open", "team")],
    )
    .await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approval = request(&app, &worker, "ship_approved_later", &ids, "o7").await;
    set(&app, &ids[0], "name", "edited").await;
    let decided = approve(&app, &admin, &approval).await;
    decided.assert_ok();
    let run_id = decided.json()["data"]["run_id"].as_str().expect("a run").to_owned();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(
        run.target_ids(),
        vec![ids[2].clone()],
        "only the runnable key is handed off"
    );
    assert_eq!(run.progress_done, 1);
    assert_eq!(run.progress_skipped, 2);
    assert_eq!(seen("o7"), vec![int(&ids[2])]);
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&admin).await.json();
    assert_eq!(
        codes(&shown["data"]["outcomes"]["skipped"]),
        sorted(vec![pair(&ids[0], "changed"), pair(&ids[1], "refused")]),
        "{shown}"
    );
    assert_eq!(shown["data"]["progress"]["skipped"], 2, "{shown}");
    // The approval's audit row counts what was handed off, after the check at approve.
    let audit = app
        .get(format!("{API}/audit?resource=parcels"))
        .token(&admin)
        .await
        .json();
    let approved = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "approval.approved")
        .cloned()
        .unwrap_or_else(|| panic!("the approved row in {audit}"));
    assert_eq!(approved["after"]["target_count"], 1, "{approved}");
}

#[laravel::test(app = app)]
async fn a_queued_run_skips_a_target_that_went_before_it_started(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("r1", "open", "team"),
            ("r2", "open", "team"),
            ("r3", "open", "team"),
            ("r4", "locked", "team"),
        ],
    )
    .await;
    let gone = ids[1].clone();
    let all = ids.clone();
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("o8-worker").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = worker
                .resource("parcels")
                .run(
                    "ship_later",
                    ActionRequest::targets(all).input(json!({ "scenario": "o8" })),
                )
                .await?
                .queued()?;
            laravel::db::table("m38_parcels")
                .filter(col("id").eq(gone.parse::<i64>().unwrap()))
                .delete()
                .await?;
            drop(queue);
            runs::execute(&receipt.run_id).await?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.progress_done, 2);
    assert_eq!(run.progress_skipped, 2);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap()).unwrap();
    assert_eq!(
        codes(&outcomes["skipped"]),
        sorted(vec![pair(&ids[1], "out_of_scope"), pair(&ids[3], "refused")])
    );
    assert_eq!(seen("o8"), ids_of(&[int(&ids[0]), int(&ids[2])]));
}

// --- The new public types, built from outside the crate -----------------------------------------

#[test]
fn the_outcome_types_build_from_outside_the_crate() {
    let skipped = backroom::SkippedTarget::new("7", "refused", Some("Locked.".to_owned()));
    let outcomes = backroom::TargetOutcomes::new(3, vec![skipped.clone()]);
    assert_eq!(
        (outcomes.completed, outcomes.rejected.clone(), outcomes.truncated),
        (3, vec![skipped], false)
    );
    assert!(outcomes.failed.is_empty() && outcomes.not_attempted.is_empty());
    let many = (0..150)
        .map(|index| backroom::SkippedTarget::new(index.to_string(), "out_of_scope", None))
        .collect();
    let cut = backroom::TargetOutcomes::new(0, many);
    assert_eq!((cut.rejected.len(), cut.truncated), (100, true));
    let request = ActionRequest::targets(["7"]).expecting("7", "v1");
    assert_eq!(request.expected_versions.get("7").map(String::as_str), Some("v1"));
    assert_eq!(backroom::OnRefusal::default(), backroom::OnRefusal::FailAll);
    assert_eq!(backroom::Freshness::default(), backroom::Freshness::Optional);
}

/// The manifest and `inspect` say what each action does with a target it can't run on.
#[laravel::test(app = app)]
async fn the_manifest_and_inspect_name_what_a_refused_target_does(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let manifest = |name: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|res| res["slug"] == "parcels"))
            .and_then(|res| res["actions"].as_array())
            .and_then(|actions| actions.iter().find(|entry| entry["name"] == name))
            .map(|entry| (entry["on_refusal"].clone(), entry["freshness"].clone()))
    };
    assert_eq!(manifest("ship"), Some((json!("skip_and_report"), json!("optional"))));
    assert_eq!(manifest("ship_each"), Some((json!("fail_all"), json!("optional"))));

    let rt = runtime().await;
    let report = app
        .scope(async move || {
            backroom::inspect::inspect(&rt, "parcels", Actor::human("user:admin").roles(["admin"])).await
        })
        .await
        .expect("inspect");
    let inspected = |name: &str| {
        report["actions"]
            .as_array()
            .and_then(|actions| actions.iter().find(|entry| entry["name"] == name))
            .map(|entry| {
                (
                    entry["on_refusal"].clone(),
                    entry["freshness"].clone(),
                    entry["prefill"].clone(),
                )
            })
    };
    assert_eq!(
        inspected("ship"),
        Some((json!("skip_and_report"), json!("optional"), json!(false)))
    );
    assert_eq!(
        inspected("ship_each"),
        Some((json!("fail_all"), json!("optional"), json!(false)))
    );
}
