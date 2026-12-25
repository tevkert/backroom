//! All matching: `max_targets` above 100 lets a queued action run on every
//! record a list query matches (`target_query`). The query is validated exactly as the list
//! validates it; keys are selected under `List ∩ Get ∩` the action scope, capped, split into
//! matched and runnable; the runnable keys and the query are frozen in the run (or the
//! approval), and the start checks and every chunk fence re-check membership. Approvals in query
//! mode skip, rather than reject, targets that left the query, changed, or are refused.

use crate::common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use backroom::approvals::{self, ActionRequest, ApprovalStatus, TargetQuery};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{BackroomResult, PanelRuntime};
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::name).searchable(true);
        f.field(Parcel::status).filterable(true);
        // People read and filter by the owner; agents don't.
        f.field(Parcel::owner).filterable(true).human_only();
    }

    fn filters() -> Filters<Self> {
        filters![
            Filter::new("state", |state: String| field(Parcel::status).eq(state)).agent(),
            Filter::new("owned_by", |owner: String| field(Parcel::owner).eq(owner)),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("open", "Open")
                .filter(field(Parcel::status).eq("open"))
                .agent(),
            View::new("teamwork", "Team").filter(field(Parcel::owner).eq("team")),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["worker"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).eq("team"))
            .scope(["picker"], Ops::LIST, field(Parcel::name).ne("unlisted"))
            .scope(["picker"], Ops::GET, field(Parcel::owner).ne("secret"))
            .scope(["picker"], Ops::ACTIONS, field(Parcel::status).ne("frozen"))
    }

    fn actions() -> Actions<Self> {
        actions![archive, gated, trim, narrow]
    }
}

// --- Per-test hooks and counters (tests run concurrently) ----------------------------------

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn on<F, Fut>(scenario: &str, hook: F)
where
    F: Fn(usize) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let hook: Hook = Arc::new(move |index| Box::pin(hook(index)));
    HOOKS.lock().unwrap().insert(scenario.to_owned(), hook);
}

async fn hook(scenario: &str, index: usize) {
    let hook = HOOKS.lock().unwrap().get(scenario).cloned();
    if let Some(hook) = hook {
        hook(index).await;
    }
}

fn bump(key: String, by: usize) {
    *COUNTS.lock().unwrap().entry(key).or_default() += by;
}

fn counted(key: &str) -> usize {
    COUNTS.lock().unwrap().get(key).copied().unwrap_or(0)
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

fn open_only(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Archives every parcel it runs on, two per chunk.
async fn archive_all(parcels: Targets<Parcel>, scenario: &str) -> backroom::Result<ActionResponse> {
    bump(format!("{scenario}:body"), 1);
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(scenario, index).await;
        let written = format!("{scenario}:written");
        chunk
            .run(async move |rows: Vec<Parcel>| {
                bump(written, rows.len());
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "archived" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Archived."))
}

/// Archives the selected or all matching parcels.
#[backroom::action(
    mutating,
    roles("admin", "worker", "picker"),
    queued,
    max_targets = 1_000,
    can_run(open_only, Parcel::status)
)]
async fn archive(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(parcels, &plan.scenario).await
}

/// Archives all matching parcels once an admin (or an approver) agrees.
#[backroom::action(
    mutating,
    roles("admin", "worker", "picker"),
    queued,
    max_targets = 1_000,
    approval(by("admin", "approver")),
    can_run(open_only, Parcel::status)
)]
async fn gated(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(parcels, &plan.scenario).await
}

/// All matching, up to 120.
#[backroom::action(mutating, roles("admin", "worker"), queued, max_targets = 120)]
async fn trim(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(parcels, &plan.scenario).await
}

/// Queued, on the selection only.
#[backroom::action(mutating, roles("admin", "worker"), queued)]
async fn narrow(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(parcels, &plan.scenario).await
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

fn human(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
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
            let id: i64 = laravel::db::table("m15_parcels")
                .insert_get_id(
                    values! {
                        name: name,
                        status: status,
                        owner: owner,
                        created_at: laravel::now().timestamp(),
                        updated_at: laravel::now().timestamp(),
                    },
                    "id",
                )
                .await?;
            ids.push(id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

/// `n` open parcels owned by the team, in one statement.
async fn many(app: &Application, n: usize) {
    let name_expr = match common::driver() {
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => "CONCAT('bulk-', x)",
        _ => "'bulk-' || x",
    };
    let sql = format!(
        "INSERT INTO m15_parcels (name, status, owner, created_at, updated_at) \
         WITH RECURSIVE seq(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM seq WHERE x < {n}) \
         SELECT {name_expr}, 'open', 'team', '2026-01-01 00:00:00', '2026-01-01 00:00:00' FROM seq"
    );
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("bulk parcels");
}

async fn set(app: &Application, id: &str, column: &'static str, value: &'static str) {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(id))
            .update(laravel::db::Values::new().set(column, value))
            .await
    })
    .await
    .expect("parcel updated");
}

async fn status_of(app: &Application, id: &str) -> String {
    let id: i64 = id.parse().unwrap();
    app.scope(async move || {
        laravel::db::table("m15_parcels")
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

fn query(value: Value) -> TargetQuery {
    serde_json::from_value(value).expect("a target query")
}

fn by_query(scenario: &str, target_query: Value) -> ActionRequest {
    ActionRequest::query(query(target_query)).input(json!({ "scenario": scenario }))
}

async fn post(app: &Application, raw: &str, path: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}{path}")).token(raw).json(body).await
}

fn error_of(body: &Value) -> (Value, Value) {
    (body["error"]["code"].clone(), body["error"]["message"].clone())
}

// --- Validation -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_query_is_validated_exactly_as_the_list_validates_it(app: Application) {
    parcels(&app, &[("p1", "open", "team"), ("p2", "closed", "team")]).await;
    let agent = common::token(&app, "agent:lister", ActorKind::Agent, &["worker"]).await;
    let path = "/resources/parcels/actions/archive/dry-run";
    for (list_query, target_query) in [
        // A field the agent can't read.
        (
            "filter[owner][eq]=team",
            json!({ "filters": { "owner": { "eq": "team" } } }),
        ),
        // A named filter for people only (MCP's form: inside `filters`; the SPA's: `inputs`).
        ("filter[owned_by]=team", json!({ "filters": { "owned_by": "team" } })),
        ("filter[owned_by]=team", json!({ "inputs": { "owned_by": "team" } })),
        // A view for people only.
        ("view=teamwork", json!({ "view": "teamwork" })),
    ] {
        let listed = app
            .get(format!("{API}/resources/parcels?{list_query}"))
            .token(&agent)
            .await;
        let selected = post(
            &app,
            &agent,
            path,
            json!({ "target_query": target_query, "input": { "scenario": "v" } }),
        )
        .await;
        assert_eq!(
            selected.status(),
            listed.status(),
            "{target_query}: {}",
            selected.text()
        );
        assert_eq!(listed.status().as_u16(), 403, "{list_query}");
        assert_eq!(error_of(&selected.json()), error_of(&listed.json()), "{target_query}");
    }
    // A malformed operator is the list's 422.
    let listed = app
        .get(format!("{API}/resources/parcels?filter[status][near]=open"))
        .token(&agent)
        .await;
    let selected = post(
        &app,
        &agent,
        path,
        json!({ "target_query": { "filters": { "status": { "near": "open" } } }, "input": { "scenario": "v" } }),
    )
    .await;
    listed.assert_status(422);
    selected.assert_status(422);
    assert_eq!(error_of(&selected.json()), error_of(&listed.json()));

    // The forms an agent may use: operators, a named filter inside `filters` or in `inputs`, a
    // view, and a search.
    for target_query in [
        json!({ "filters": { "status": { "eq": "open" } } }),
        json!({ "filters": { "state": "open" } }),
        json!({ "inputs": { "state": "open" } }),
        json!({ "view": "open" }),
        json!({ "q": "p1" }),
    ] {
        let dry = post(
            &app,
            &agent,
            path,
            json!({ "target_query": target_query, "input": { "scenario": "v" } }),
        )
        .await;
        dry.assert_ok();
        let dry = dry.json();
        assert_eq!(dry["targets"]["matched"], 1, "{target_query}: {dry}");
        assert_eq!(dry["targets"]["query"], true);
        assert_eq!(dry["targets"]["max_targets"], 1000);
    }
    assert_eq!(counted("v:body"), 0);
}

#[laravel::test(app = app)]
async fn a_query_needs_max_targets_above_100_and_stands_alone(app: Application) {
    let ids = parcels(&app, &[("p1", "open", "team")]).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let input = json!({ "scenario": "selectors" });
    let only_selected = post(
        &app,
        &ada,
        "/resources/parcels/actions/narrow",
        json!({ "target_query": {}, "input": input }),
    )
    .await;
    only_selected.assert_status(422);
    assert!(
        only_selected.json()["error"]["fields"]["target_query"].is_array(),
        "{}",
        only_selected.text()
    );
    let both = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive",
        json!({ "target_ids": [ids[0]], "target_query": {}, "input": input }),
    )
    .await;
    both.assert_status(422);
    assert!(
        both.json()["error"]["fields"]["target_query"].is_array(),
        "{}",
        both.text()
    );
    let neither = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive",
        json!({ "input": input }),
    )
    .await;
    neither.assert_status(422);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);

    // The manifest says how many targets each action takes.
    let manifest = app.get(format!("{API}/schema")).token(&ada).await.json();
    let actions = manifest["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "parcels")
        .unwrap()["actions"]
        .clone();
    let max = |name: &str| {
        actions
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["name"] == name)
            .unwrap()["max_targets"]
            .clone()
    };
    assert_eq!(max("archive"), 1000);
    assert_eq!(max("trim"), 120);
    assert_eq!(max("narrow"), 100);
}

#[laravel::test(app = app)]
async fn keys_are_selected_under_list_get_and_the_action_scope(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("p1", "open", "team"),
            ("p2", "open", "team"),
            ("unlisted", "open", "team"),
            ("p3", "open", "secret"),
            ("p4", "frozen", "team"),
            ("p5", "open", "team"),
        ],
    )
    .await;
    let picker = common::token(&app, "agent:picker", ActorKind::Agent, &["picker"]).await;
    let dry = post(
        &app,
        &picker,
        "/resources/parcels/actions/archive/dry-run",
        json!({ "target_query": {}, "input": { "scenario": "scoped" } }),
    )
    .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["targets"]["matched"], 3, "{dry}");
    assert_eq!(dry["targets"]["runnable"], 3);
    assert_eq!(dry["targets"]["titles"], json!(["p1", "p2", "p5"]));

    let queued = post(
        &app,
        &picker,
        "/resources/parcels/actions/archive",
        json!({ "target_query": {}, "input": { "scenario": "scoped" } }),
    )
    .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().unwrap().to_owned();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.matched_count, Some(3));
    assert_eq!(run.target_ids(), vec![ids[0].clone(), ids[1].clone(), ids[5].clone()]);
    assert_eq!(counted("scoped:written"), 3);
    assert_eq!(status_of(&app, &ids[2]).await, "open", "unlisted: never written");
    assert_eq!(status_of(&app, &ids[3]).await, "open", "out of Get: never written");
    assert_eq!(status_of(&app, &ids[4]).await, "frozen", "out of the action scope");

    // The run shows its query to its requester, and its audit rows carry counts only.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&picker).await.json()["data"].clone();
    assert_eq!(shown["target_query"], json!({}), "{shown}");
    assert_eq!(shown["target_query_hidden"], false);
    assert_eq!(shown["matched_count"], 3);
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let audit = app
        .get(format!("{API}/audit?resource=parcels"))
        .token(&ada)
        .await
        .json();
    let queued_row = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "action.queued" && row["record_id"] == run_id.as_str())
        .cloned()
        .expect("the queued row");
    assert_eq!(queued_row["before"], json!({ "target_count": 3, "has_query": true }));
    assert_eq!(queued_row["subject_id"], Value::Null);
}

#[laravel::test(app = app)]
async fn caps_empty_and_wholly_refused_selections_answer_422_without_a_run(app: Application) {
    many(&app, 121).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let input = json!({ "scenario": "caps" });
    let over = post(
        &app,
        &ada,
        "/resources/parcels/actions/trim",
        json!({ "target_query": {}, "input": input }),
    )
    .await;
    over.assert_status(422);
    assert_eq!(
        over.json()["error"]["fields"]["target_query"][0],
        "More than 120 records match; narrow the filter.",
        "{}",
        over.text()
    );
    let none = post(
        &app,
        &ada,
        "/resources/parcels/actions/trim",
        json!({ "target_query": { "q": "nothing-like-this" }, "input": input }),
    )
    .await;
    none.assert_status(422);
    assert_eq!(none.json()["error"]["fields"]["target_query"][0], "No records match.");

    let ids = parcels(&app, &[("lock-1", "locked", "team"), ("lock-2", "locked", "team")]).await;
    let refused = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive",
        json!({ "target_query": { "q": "lock-" }, "input": input }),
    )
    .await;
    refused.assert_status(422);
    let message = refused.json()["error"]["fields"]["target_query"][0].clone();
    assert!(
        message.as_str().unwrap_or_default().contains("This parcel is locked.")
            && message.as_str().unwrap().contains('2'),
        "{message}"
    );
    // The dry run says the same, and counts the skips beside a runnable record.
    let dry = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive/dry-run",
        json!({ "target_query": { "q": "lock-" }, "input": input }),
    )
    .await;
    dry.assert_status(422);
    set(&app, &ids[0], "status", "open").await;
    let dry = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive/dry-run",
        json!({ "target_query": { "q": "lock-" }, "input": input }),
    )
    .await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["targets"]["matched"], 2, "{dry}");
    assert_eq!(dry["targets"]["runnable"], 1);
    assert_eq!(
        dry["targets"]["skipped"],
        json!([{ "reason": "This parcel is locked.", "count": 1 }])
    );
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);
    assert_eq!(counted("caps:body"), 0);
}

// --- Runs: start checks, chunk fences, replay ------------------------------------------------

#[laravel::test(app = app)]
async fn a_run_whose_keys_all_left_the_query_succeeds_without_its_body(app: Application) {
    let ids = parcels(&app, &[("gone-1", "open", "team"), ("gone-2", "open", "team")]).await;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("leaver").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = worker
                .resource("parcels")
                .run(
                    "archive",
                    by_query("gone", json!({ "filters": { "status": { "eq": "open" } } })),
                )
                .await?
                .queued()?;
            laravel::db::table("m15_parcels")
                .filter(col("id").is_in(ids.iter().map(|id| id.parse::<i64>().unwrap()).collect::<Vec<_>>()))
                .update(values! { status: "closed" })
                .await?;
            drop(queue);
            runs::execute(&receipt.run_id).await?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.progress_done, 0);
    assert_eq!(run.progress_skipped, 2);
    assert!(
        run.result_json.as_deref().unwrap_or_default().contains("Nothing to do"),
        "{:?}",
        run.result_json
    );
    let outcomes = run.outcomes_json.clone().unwrap_or_default();
    assert!(outcomes.contains("No longer matches."), "{outcomes}");
    assert_eq!(counted("gone:body"), 0, "the body never ran");
}

#[laravel::test(app = app)]
async fn a_target_that_stops_matching_between_chunks_is_skipped_and_never_written(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("m1", "open", "team"),
            ("m2", "open", "team"),
            ("m3", "open", "team"),
            ("m4", "open", "team"),
        ],
    )
    .await;
    let third = ids[2].clone();
    on("drift", move |index| {
        let third = third.clone();
        async move {
            if index == 1 {
                laravel::db::table("m15_parcels")
                    .filter(col("id").eq(third.parse::<i64>().unwrap()))
                    .update(values! { status: "closed" })
                    .await
                    .unwrap();
            }
        }
    });
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let queued = post(
        &app,
        &ada,
        "/resources/parcels/actions/archive",
        json!({ "target_query": { "filters": { "status": { "eq": "open" } } }, "input": { "scenario": "drift" } }),
    )
    .await;
    queued.assert_status(202);
    let run = run_row(&app, queued.json()["run_id"].as_str().unwrap()).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.progress_done, 3);
    assert_eq!(run.progress_skipped, 1);
    assert!(
        run.outcomes_json
            .as_deref()
            .unwrap_or_default()
            .contains("No longer matches.")
    );
    assert_eq!(status_of(&app, &ids[2]).await, "closed", "never written");
    assert_eq!(counted("drift:written"), 3);
}

#[laravel::test(app = app)]
async fn a_replay_returns_the_original_run_after_the_matching_set_changed(app: Application) {
    let ids = parcels(&app, &[("r1", "open", "team"), ("r2", "open", "team")]).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let body = json!({
        "target_query": { "filters": { "status": { "eq": "open" } } },
        "input": { "scenario": "replay" },
        "idempotency_key": "all-open-1",
    });
    let first = post(&app, &ada, "/resources/parcels/actions/archive", body.clone()).await;
    first.assert_status(202);
    let run_id = first.json()["run_id"].as_str().unwrap().to_owned();
    // The run archived both: nothing matches any more.
    assert_eq!(status_of(&app, &ids[0]).await, "archived");
    let again = post(&app, &ada, "/resources/parcels/actions/archive", body.clone()).await;
    again.assert_status(202);
    assert_eq!(again.json()["run_id"], run_id.as_str(), "{}", again.text());
    assert_eq!(again.json()["status"], "succeeded");
    // A new key on the same query now matches nothing.
    let mut fresh = body;
    fresh["idempotency_key"] = json!("all-open-2");
    let fresh = post(&app, &ada, "/resources/parcels/actions/archive", fresh).await;
    fresh.assert_status(422);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);
}

// --- Approvals in query mode -------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_approved_query_run_skips_targets_that_left_the_list_or_changed(app: Application) {
    let ids = parcels(
        &app,
        &[("a1", "open", "team"), ("a2", "open", "team"), ("a3", "open", "team")],
    )
    .await;
    let (left, edited) = (ids[0].clone(), ids[1].clone());
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let picker = rt.mint(Token::agent("approved-picker").role("picker")).await?.acting;
            let receipt = picker
                .resource("parcels")
                .run("gated", by_query("approved", json!({})))
                .await?
                .pending()?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            assert_eq!(approved.status, ApprovalStatus::Approved);
            // One leaves the picker's list scope (its name changes too: membership comes first);
            // another is edited in place.
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(left.parse::<i64>().unwrap()))
                .update(values! { name: "unlisted" })
                .await?;
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(edited.parse::<i64>().unwrap()))
                .update(values! { name: "edited" })
                .await?;
            drop(queue);
            let run_id = approved.run_id.clone().unwrap();
            runs::execute(&run_id).await?;
            BackroomResult::Ok(run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.progress_done, 1);
    assert_eq!(run.progress_skipped, 2);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap()).unwrap();
    let reason = |id: &str| {
        outcomes["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .find(|skip| skip["id"] == id)
            .map(|skip| skip["reason"].clone())
    };
    assert_eq!(reason(&ids[0]), Some(json!("No longer matches.")), "{outcomes}");
    assert_eq!(reason(&ids[1]), Some(json!("Changed since approval.")), "{outcomes}");
    assert_eq!(status_of(&app, &ids[2]).await, "archived");
    assert_eq!(status_of(&app, &ids[0]).await, "open");
    assert_eq!(status_of(&app, &ids[1]).await, "open");
}

#[laravel::test(app = app)]
async fn a_refusal_at_approve_skips_in_query_mode_while_ids_mode_ends_stale(app: Application) {
    let ids = parcels(
        &app,
        &[("q1", "open", "team"), ("q2", "open", "team"), ("q3", "open", "team")],
    )
    .await;
    let refused = ids[2].clone();
    let all = ids.clone();
    let (run_id, ids_mode) = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("refusals").role("worker")).await?.acting;
            let parcels = worker.resource("parcels");
            let by_query_receipt = parcels.run("gated", by_query("skips", json!({}))).await?.pending()?;
            let by_ids_receipt = parcels
                .run(
                    "gated",
                    ActionRequest::targets(all.clone()).input(json!({ "scenario": "rejects" })),
                )
                .await?
                .pending()?;
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(refused.parse::<i64>().unwrap()))
                .update(values! { status: "locked" })
                .await?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let approved = approvals::approve(&rt, &admin, &by_query_receipt.approval_id, None).await?;
            assert_eq!(approved.status, ApprovalStatus::Approved);
            // In ids mode the whole set is checked: the refused target changed, so nothing runs.
            let ended = approvals::approve(&rt, &admin, &by_ids_receipt.approval_id, None).await;
            assert!(matches!(ended, Err(BackroomError::Conflict(_))), "{ended:?}");
            let ids_mode = approvals::find(&by_ids_receipt.approval_id).await?.unwrap();
            BackroomResult::Ok((approved.run_id.clone().unwrap(), ids_mode.status))
        })
        .await
        .unwrap();
    assert_eq!(ids_mode, ApprovalStatus::Stale);
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.progress_done, 2);
    assert_eq!(run.progress_skipped, 1);
    assert!(run.outcomes_json.as_deref().unwrap().contains("This parcel is locked."));
    assert_eq!(status_of(&app, &ids[2]).await, "locked", "never written");
    assert_eq!(counted("rejects:body"), 0);
}

#[laravel::test(app = app)]
async fn an_approval_with_nothing_left_to_run_is_denied_at_approve(app: Application) {
    let ids = parcels(&app, &[("left-1", "open", "team"), ("left-2", "open", "team")]).await;
    let (first, second) = (ids[0].clone(), ids[1].clone());
    let (outcome, stored) = app
        .scope(async move || {
            let rt = runtime().await;
            let worker = rt.mint(Token::agent("nothing-left").role("worker")).await?.acting;
            let receipt = worker
                .resource("parcels")
                .run("gated", by_query("nothing", json!({ "q": "left-" })))
                .await?
                .pending()?;
            // One is refused now, the other left the query.
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(first.parse::<i64>().unwrap()))
                .update(values! { status: "locked" })
                .await?;
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(second.parse::<i64>().unwrap()))
                .update(values! { name: "renamed" })
                .await?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let outcome = approvals::approve(&rt, &admin, &receipt.approval_id, None).await;
            let stored = approvals::find(&receipt.approval_id).await?.unwrap();
            BackroomResult::Ok((outcome, stored))
        })
        .await
        .unwrap();
    let runs_made = common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await;
    match outcome {
        // The approver sees the masked refusal; the stored reason says why.
        Err(BackroomError::Forbidden(_)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(stored.status, ApprovalStatus::Rejected);
    let reason = stored.decision_reason.unwrap_or_default();
    assert!(reason.contains("Nothing is left to run"), "{reason}");
    assert_eq!(runs_made, 0);
    assert_eq!(counted("nothing:body"), 0);
}

#[laravel::test(app = app)]
async fn query_approvals_show_the_query_to_viewers_who_may_list_it(app: Application) {
    parcels(&app, &[("v1", "open", "team"), ("v2", "open", "team")]).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let approver = common::token(&app, "user:2", ActorKind::Human, &["approver"]).await;
    let worker = common::token(&app, "agent:viewer-test", ActorKind::Agent, &["worker"]).await;
    let target_query = json!({ "filters": { "state": "open" } });
    let requested = post(
        &app,
        &worker,
        "/resources/parcels/actions/gated",
        json!({ "target_query": target_query, "input": { "scenario": "views" } }),
    )
    .await;
    requested.assert_status(202);
    let approval_id = requested.json()["approval_id"].as_str().unwrap().to_owned();

    let as_requester = app
        .get(format!("{API}/approvals/{approval_id}"))
        .token(&worker)
        .await
        .json()["data"]
        .clone();
    assert_eq!(as_requester["target_query"], target_query, "{as_requester}");
    assert_eq!(as_requester["target_query_hidden"], false);
    assert_eq!(as_requester["target_count"], 2);
    assert_eq!(as_requester["diff_preview"]["targets_total"], 2, "{as_requester}");
    // An approver who can't list parcels sees that a query exists, not what it says.
    let as_approver = app.get(format!("{API}/approvals/{approval_id}")).token(&approver).await;
    as_approver.assert_ok();
    let as_approver = as_approver.json()["data"].clone();
    assert_eq!(as_approver["target_query"], Value::Null, "{as_approver}");
    assert_eq!(as_approver["target_query_hidden"], true);

    // The request's audit row carries counts, no ids.
    let audit = app
        .get(format!("{API}/audit?resource=parcels"))
        .token(&ada)
        .await
        .json();
    let row = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "approval.requested" && row["record_id"] == approval_id.as_str())
        .cloned()
        .expect("the request's row");
    assert_eq!(row["before"], json!({ "target_count": 2, "has_query": true }), "{row}");
    assert_eq!(row["subject_id"], Value::Null);
}

#[laravel::test(app = app)]
async fn an_approval_of_a_thousand_targets_lists_with_bounded_reads(app: Application) {
    many(&app, 1_000).await;
    let worker = common::token(&app, "agent:thousand", ActorKind::Agent, &["worker"]).await;
    let requested = post(
        &app,
        &worker,
        "/resources/parcels/actions/gated",
        json!({ "target_query": {}, "input": { "scenario": "thousand" } }),
    )
    .await;
    requested.assert_status(202);
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let statements = Arc::new(AtomicUsize::new(0));
    let counted_statements = Arc::clone(&statements);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains("m15_parcels") {
                counted_statements.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    let listed = app.get(format!("{API}/approvals")).token(&ada).await;
    listed.assert_ok();
    let rows = listed.json()["data"].as_array().cloned().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["target_ids"].as_array().map(Vec::len), Some(100));
    assert_eq!(rows[0]["target_count"], 1000);
    assert_eq!(rows[0]["target_ids_truncated"], true);
    assert!(
        rows[0]["diff_preview"]["targets"].as_array().map(Vec::len) <= Some(100),
        "≤ 100 snapshots"
    );
    assert!(
        statements.load(Ordering::SeqCst) <= 2,
        "{} statements on the targets",
        statements.load(Ordering::SeqCst)
    );
}

#[laravel::test(app = app)]
async fn mcp_takes_named_filters_inside_filters_as_the_list_tool_does(app: Application) {
    let ids = parcels(&app, &[("n1", "open", "team"), ("n2", "closed", "team")]).await;
    let worker = common::token(&app, "agent:mcp-all", ActorKind::Agent, &["worker"]).await;
    let queued = common::mcp_call(
        &app,
        &worker,
        "parcels_action_archive",
        json!({ "target_query": { "filters": { "state": "open" } }, "input": { "scenario": "mcp" } }),
    )
    .await;
    assert_eq!(queued["status"], "queued", "{queued}");
    assert_eq!(status_of(&app, &ids[0]).await, "archived");
    assert_eq!(status_of(&app, &ids[1]).await, "closed");
}
