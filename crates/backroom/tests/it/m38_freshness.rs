//! `expected_versions`: a caller names the version of each target it read, and the action runs
//! only on records that haven't changed since (`409 stale_context` otherwise). Checked under the
//! row lock for a direct run, at the request for an approval, and at admission and again per
//! chunk for a queued run. `freshness = required` makes agents send one for every target.

use crate::common;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use backroom::approvals::ActionRequest;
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
    pub deleted_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        // Viewers list the parcels without their keys.
        f.field(Parcel::id).read_roles(["admin", "worker"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["worker"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).ne("hidden"))
            .allow(["viewer"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![
            touch,
            touch_required,
            touch_later,
            touch_approved,
            touch_alone,
            touch_all
        ]
    }
}

static SEEN: LazyLock<Mutex<HashMap<String, Vec<i64>>>> = LazyLock::new(Mutex::default);

fn saw(scenario: &str, ids: impl IntoIterator<Item = i64>) {
    SEEN.lock().unwrap().entry(scenario.to_owned()).or_default().extend(ids);
}

fn seen(scenario: &str) -> Vec<i64> {
    let mut ids = SEEN.lock().unwrap().get(scenario).cloned().unwrap_or_default();
    ids.sort_unstable();
    ids
}

async fn touched(parcels: &Targets<Parcel>, scenario: &str) -> backroom::Result<ActionResponse> {
    let ids: Vec<i64> = parcels.models().await?.iter().map(|parcel| parcel.id).collect();
    saw(scenario, ids);
    Ok(ActionResponse::message("Touched."))
}

/// Touches the parcels.
#[backroom::action(mutating, roles("admin", "worker"))]
async fn touch(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    touched(&parcels, &scenario).await
}

/// Touches them only when an agent read every one.
#[backroom::action(mutating, roles("admin", "worker"), freshness = required)]
async fn touch_required(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    touched(&parcels, &scenario).await
}

/// Touches them in the background, one chunk at a time.
#[backroom::action(mutating, roles("admin", "worker"), queued)]
async fn touch_later(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    for chunk in parcels.chunks(2) {
        let scenario = scenario.clone();
        chunk
            .run(async move |rows: Vec<Parcel>| {
                saw(&scenario, rows.iter().map(|row| row.id));
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Touched."))
}

/// Touches them once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")))]
async fn touch_approved(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    touched(&parcels, &scenario).await
}

/// Touches nothing in particular.
#[backroom::action(mutating, roles("admin", "worker"), standalone(Parcel))]
async fn touch_alone(#[input] scenario: String) -> backroom::Result<ActionResponse> {
    saw(&scenario, [0]);
    Ok(ActionResponse::message("Touched."))
}

/// Touches all matching parcels, in the background.
#[backroom::action(mutating, roles("admin", "worker"), queued, max_targets = 1_000, freshness = required)]
async fn touch_all(parcels: Targets<Parcel>, #[input] scenario: String) -> backroom::Result<ActionResponse> {
    touched(&parcels, &scenario).await
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

async fn parcels(app: &Application, names: &[&str]) -> Vec<String> {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for name in names {
            let id: i64 = laravel::db::table("m38_parcels")
                .insert_get_id(values! { name: name, status: "open", owner: "team" }, "id")
                .await?;
            ids.push(id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

async fn rename(app: &Application, id: &str, name: &'static str) {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m38_parcels")
            .filter(col("id").eq(id))
            .update(values! { name: name })
            .await
    })
    .await
    .expect("parcel renamed");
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

async fn version_of(app: &Application, token: &str, id: &str) -> String {
    let shown = app
        .get(format!("{API}/resources/parcels/records/{id}"))
        .token(token)
        .await;
    shown.assert_ok();
    shown.json()["version"].as_str().expect("a version").to_owned()
}

fn int(id: &str) -> i64 {
    id.parse().unwrap()
}

fn invalid_versions(response: &TestResponse) -> String {
    response.assert_status(422);
    let body = response.json();
    let messages = body["error"]["fields"]["expected_versions"].clone();
    assert!(messages.is_array(), "{body}");
    messages[0].as_str().unwrap_or_default().to_owned()
}

// --- F1: a direct run ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_direct_run_runs_only_on_the_versions_its_caller_read(app: Application) {
    let ids = parcels(&app, &["f1-a", "f1-b"]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let (first, second) = (
        version_of(&app, &worker, &ids[0]).await,
        version_of(&app, &worker, &ids[1]).await,
    );
    let fresh = act(
        &app,
        &worker,
        "touch",
        json!({
            "target_ids": ids,
            "expected_versions": { ids[0].clone(): first, ids[1].clone(): second },
            "input": { "scenario": "f1" },
        }),
    )
    .await;
    fresh.assert_ok();
    assert_eq!(seen("f1"), vec![int(&ids[0]), int(&ids[1])]);

    // Both change; only the one the caller sent a version for is stale.
    rename(&app, &ids[0], "f1-a2").await;
    rename(&app, &ids[1], "f1-b2").await;
    let stale = act(
        &app,
        &worker,
        "touch",
        json!({
            "target_ids": ids,
            "expected_versions": { ids[0].clone(): first },
            "input": { "scenario": "f1-stale" },
        }),
    )
    .await;
    stale.assert_status(409);
    let body = stale.json();
    let error = &body["error"];
    assert_eq!(error["code"], "stale_context", "{body}");
    assert_eq!(error["key"], "error.stale_context");
    assert_eq!(error["params"], json!({ "count": 1 }));
    assert_eq!(error["stale"], json!([ids[0]]));
    assert!(error.get("rejected").is_none(), "{body}");
    let text = body.to_string();
    let now = version_of(&app, &worker, &ids[0]).await;
    assert!(!text.contains(&now), "the fresh version is never sent: {text}");
    assert!(error.get("current_version").is_none(), "{body}");
    assert_eq!(seen("f1-stale"), Vec::<i64>::new());
}

// --- F2: under the row lock ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_versions_are_checked_on_the_locked_rows(app: Application) {
    let ids = parcels(&app, &["f2"]).await;
    let token = common::token(&app, "agent:f2", ActorKind::Agent, &["worker"]).await;
    let version = version_of(&app, &token, &ids[0]).await;
    let id = ids[0].clone();
    let outcome = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("f2").role("worker")).await?.acting;
            let request = ActionRequest::targets([id.clone()])
                .expecting(id.clone(), version)
                .idempotency_key("f2-key")
                .input(json!({ "scenario": "f2" }));
            // A change after the request was checked and before the run's transaction reads it.
            let changed = id.clone();
            let outcome = backroom::testing::before_claim(
                async move || {
                    laravel::db::table("m38_parcels")
                        .filter(col("id").eq(changed.parse::<i64>().unwrap()))
                        .update(values! { name: "f2-changed" })
                        .await
                        .unwrap();
                },
                worker.resource("parcels").run("touch", request),
            )
            .await;
            BackroomResult::Ok(outcome)
        })
        .await
        .unwrap();
    match outcome {
        Err(BackroomError::StaleContext { stale, .. }) => assert_eq!(stale, vec![ids[0].clone()]),
        other => panic!("{other:?}"),
    }
    assert_eq!(seen("f2"), Vec::<i64>::new());
}

// --- F3 / F4: what a request may send ----------------------------------------------------------

#[laravel::test(app = app)]
async fn versions_name_targets_of_an_action_on_records(app: Application) {
    let ids = parcels(&app, &["f3-a", "f3-b"]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let version = version_of(&app, &worker, &ids[0]).await;
    let versions = json!({ ids[0].clone(): version });
    // With a query.
    let message = invalid_versions(
        &act(
            &app,
            &worker,
            "touch_all",
            json!({ "target_query": {}, "expected_versions": versions, "input": { "scenario": "f3" } }),
        )
        .await,
    );
    assert!(message.contains("not a query"), "{message}");
    // On a standalone action and on a built-in.
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    invalid_versions(
        &act(
            &app,
            &admin,
            "touch_alone",
            json!({ "target_ids": [], "expected_versions": versions, "input": { "scenario": "f3" } }),
        )
        .await,
    );
    invalid_versions(
        &act(
            &app,
            &admin,
            "@restore",
            json!({ "target_ids": [ids[0]], "expected_versions": versions }),
        )
        .await,
    );
    // A key that isn't a target; an empty or overlong version.
    let message = invalid_versions(
        &act(
            &app,
            &worker,
            "touch",
            json!({ "target_ids": [ids[1]], "expected_versions": versions, "input": { "scenario": "f3" } }),
        )
        .await,
    );
    assert!(message.contains("isn't one of"), "{message}");
    for bad in [String::new(), "v".repeat(65)] {
        invalid_versions(
            &act(
                &app,
                &worker,
                "touch",
                json!({ "target_ids": [ids[0]], "expected_versions": { ids[0].clone(): bad }, "input": { "scenario": "f3" } }),
            )
            .await,
        );
    }
    assert_eq!(seen("f3"), Vec::<i64>::new());
    // An integer key is the same key as its text.
    let ran = act(
        &app,
        &worker,
        "touch",
        json!({ "target_ids": [int(&ids[0])], "expected_versions": versions, "input": { "scenario": "f3-int" } }),
    )
    .await;
    ran.assert_ok();
    assert_eq!(seen("f3-int"), vec![int(&ids[0])]);
}

#[laravel::test(app = app)]
async fn a_required_freshness_binds_agents_but_not_people(app: Application) {
    let ids = parcels(&app, &["f4-a", "f4-b"]).await;
    let agent = common::token(&app, "agent:f4", ActorKind::Agent, &["worker"]).await;
    let person = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let message = invalid_versions(
        &act(
            &app,
            &agent,
            "touch_required",
            json!({ "target_ids": ids, "input": { "scenario": "f4" } }),
        )
        .await,
    );
    assert!(message.contains("needs the version of every target"), "{message}");
    assert!(message.contains("parcels_get"), "{message}");
    // One of two is not enough.
    let version = version_of(&app, &agent, &ids[0]).await;
    invalid_versions(
        &act(
            &app,
            &agent,
            "touch_required",
            json!({ "target_ids": ids, "expected_versions": { ids[0].clone(): version }, "input": { "scenario": "f4" } }),
        )
        .await,
    );
    // An agent's query on such an action.
    invalid_versions(
        &act(
            &app,
            &agent,
            "touch_all",
            json!({ "target_query": {}, "input": { "scenario": "f4" } }),
        )
        .await,
    );
    assert_eq!(seen("f4"), Vec::<i64>::new());
    // Every version: it runs.
    let other = version_of(&app, &agent, &ids[1]).await;
    act(
        &app,
        &agent,
        "touch_required",
        json!({
            "target_ids": ids,
            "expected_versions": { ids[0].clone(): version, ids[1].clone(): other },
            "input": { "scenario": "f4-agent" },
        }),
    )
    .await
    .assert_ok();
    assert_eq!(seen("f4-agent").len(), 2);
    // A person needs none.
    act(
        &app,
        &person,
        "touch_required",
        json!({ "target_ids": ids, "input": { "scenario": "f4-person" } }),
    )
    .await
    .assert_ok();
    assert_eq!(seen("f4-person").len(), 2);
}

// --- F5: an approval ----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_approval_checks_the_versions_at_the_request(app: Application) {
    let ids = parcels(&app, &["f5"]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let version = version_of(&app, &worker, &ids[0]).await;
    rename(&app, &ids[0], "f5-changed").await;
    let stale = act(
        &app,
        &worker,
        "touch_approved",
        json!({ "target_ids": ids, "expected_versions": { ids[0].clone(): version }, "input": { "scenario": "f5" } }),
    )
    .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "stale_context");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 0);

    let version = version_of(&app, &worker, &ids[0]).await;
    let pending = act(
        &app,
        &worker,
        "touch_approved",
        json!({ "target_ids": ids, "expected_versions": { ids[0].clone(): version }, "input": { "scenario": "f5" } }),
    )
    .await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().unwrap().to_owned();
    // A change after the request: the whole-set check at approve ends it stale.
    rename(&app, &ids[0], "f5-again").await;
    let decided = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    decided.assert_status(409);
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&admin)
        .await
        .json();
    assert_eq!(shown["data"]["status"], "stale", "{shown}");
    assert_eq!(seen("f5"), Vec::<i64>::new());
}

// --- F6 / F7: queued runs ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_queued_run_skips_a_versioned_target_that_changed_after_admission(app: Application) {
    let ids = parcels(&app, &["f6-a", "f6-b", "f6-c"]).await;
    let token = common::token(&app, "agent:f6", ActorKind::Agent, &["worker"]).await;
    let (first, second) = (
        version_of(&app, &token, &ids[0]).await,
        version_of(&app, &token, &ids[1]).await,
    );

    // At admission.
    rename(&app, &ids[2], "f6-c2").await;
    let stale = act(
        &app,
        &token,
        "touch_later",
        json!({
            "target_ids": [ids[2]],
            "expected_versions": { ids[2].clone(): first },
            "input": { "scenario": "f6-admission" },
        }),
    )
    .await;
    stale.assert_status(409);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);

    // After admission: versions on two of three; the versioned `a` and the unversioned `c` change.
    let (all, changed, unversioned) = (ids.clone(), ids[0].clone(), ids[2].clone());
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("f6").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let request = ActionRequest::targets(all.clone())
                .expecting(all[0].clone(), first)
                .expecting(all[1].clone(), second)
                .input(json!({ "scenario": "f6" }));
            let receipt = worker.resource("parcels").run("touch_later", request).await?.queued()?;
            for id in [changed, unversioned] {
                laravel::db::table("m38_parcels")
                    .filter(col("id").eq(id.parse::<i64>().unwrap()))
                    .update(values! { name: "f6-changed" })
                    .await?;
            }
            drop(queue);
            runs::execute(&receipt.run_id).await?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.progress_done, 2);
    assert_eq!(run.progress_skipped, 1);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap()).unwrap();
    assert_eq!(outcomes["skipped"][0]["id"], ids[0], "{outcomes}");
    assert_eq!(outcomes["skipped"][0]["reason_code"], "stale_context", "{outcomes}");
    assert_eq!(seen("f6"), vec![int(&ids[1]), int(&ids[2])]);
}

#[laravel::test(app = app)]
async fn a_queued_run_without_versions_runs_on_changed_targets(app: Application) {
    let ids = parcels(&app, &["f7-a", "f7-b"]).await;
    let (all, changed) = (ids.clone(), ids[0].clone());
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("f7").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let request = ActionRequest::targets(all).input(json!({ "scenario": "f7" }));
            let receipt = worker.resource("parcels").run("touch_later", request).await?.queued()?;
            laravel::db::table("m38_parcels")
                .filter(col("id").eq(changed.parse::<i64>().unwrap()))
                .update(values! { name: "f7-changed" })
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
    assert_eq!(run.progress_skipped, 0);
    assert_eq!(run.target_hashes_json, None);
    assert_eq!(seen("f7"), vec![int(&ids[0]), int(&ids[1])]);
}

// --- F9: the request hash ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn other_versions_under_the_same_key_are_another_request(app: Application) {
    let ids = parcels(&app, &["f9"]).await;
    let worker = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let version = version_of(&app, &worker, &ids[0]).await;
    let body = |versions: Value| {
        json!({
            "target_ids": ids,
            "expected_versions": versions,
            "input": { "scenario": "f9" },
            "idempotency_key": "f9-key",
        })
    };
    act(&app, &worker, "touch", body(json!({ ids[0].clone(): version.clone() })))
        .await
        .assert_ok();
    // The same request replays (`already_ran`); other versions (or none) under the key are
    // another request.
    let code = async |versions: Value| {
        let response = act(&app, &worker, "touch", body(versions)).await;
        response.assert_status(409);
        response.json()["error"]["code"].as_str().unwrap_or_default().to_owned()
    };
    assert_eq!(code(json!({ ids[0].clone(): version })).await, "already_ran");
    assert_eq!(code(json!({ ids[0].clone(): "other" })).await, "conflict");
    assert_eq!(code(json!({})).await, "conflict");
    assert_eq!(seen("f9").len(), 1, "the replay didn't run it again");
}

// --- F8: the list's versions ----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_list_carries_each_rows_version_for_agents_and_on_request(app: Application) {
    let ids = parcels(&app, &["f8-a", "f8-b"]).await;
    let agent = common::token(&app, "agent:f8", ActorKind::Agent, &["worker"]).await;
    let person = common::token(&app, "user:worker", ActorKind::Human, &["worker"]).await;
    let viewer = common::token(&app, "agent:f8-viewer", ActorKind::Agent, &["viewer"]).await;
    let list = async |token: &str, query: &str| {
        let listed = app.get(format!("{API}/resources/parcels{query}")).token(token).await;
        listed.assert_ok();
        listed.json()
    };
    let expected = async |token: &str| {
        let mut versions = serde_json::Map::new();
        for id in &ids {
            versions.insert(id.clone(), json!(version_of(&app, token, id).await));
        }
        Value::Object(versions)
    };
    // An agent always; the same values a read of each record answers, even with `fields`.
    let by_agent = list(&agent, "?fields=name").await;
    assert_eq!(by_agent["versions"], expected(&agent).await, "{by_agent}");
    // A person on request.
    assert!(list(&person, "").await.get("versions").is_none());
    let asked = list(&person, "?versions=1").await;
    assert_eq!(asked["versions"], expected(&person).await, "{asked}");
    list_refused(&app, &person, "?versions=maybe").await;
    // A reader who can't read the key gets none.
    let unkeyed = list(&viewer, "").await;
    assert!(unkeyed.get("versions").is_none(), "{unkeyed}");
    // MCP's list answers them too.
    let listed = common::mcp_call(&app, &agent, "parcels_list", json!({})).await;
    assert_eq!(listed["versions"], expected(&agent).await, "{listed}");
}

async fn list_refused(app: &Application, token: &str, query: &str) {
    app.get(format!("{API}/resources/parcels{query}"))
        .token(token)
        .await
        .assert_status(422);
}

/// The manifest and `inspect` say which actions need every target's version from an agent.
#[laravel::test(app = app)]
async fn the_manifest_and_inspect_name_the_freshness(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let manifest = |name: &str| {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|res| res["slug"] == "parcels"))
            .and_then(|res| res["actions"].as_array())
            .and_then(|actions| actions.iter().find(|entry| entry["name"] == name))
            .map(|entry| entry["freshness"].clone())
    };
    assert_eq!(manifest("touch_required"), Some(json!("required")));
    assert_eq!(manifest("touch"), Some(json!("optional")));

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
            .map(|entry| entry["freshness"].clone())
    };
    assert_eq!(inspected("touch_required"), Some(json!("required")));
    assert_eq!(inspected("touch"), Some(json!("optional")));
}
