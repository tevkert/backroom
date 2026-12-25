//! The kernel and the runs storage.
//!
//! - A keyed body whose error leaves its named connection to be discarded without a `ROLLBACK`
//!   keeps its key reserved: a replay is `409 outcome_unknown`, never a second run.
//! - After a chunk interrupted while it committed, the run's board is reloaded from the row
//!   before the next write: a checkpoint, a later chunk and the final transition keep what the
//!   chunk committed.
//! - A failed run's withheld error message is the generic one.
//! - MCP authentication failures are `private, no-store`.
//! - A run's `target_ids_truncated` needs shown ids.
//! - An approved run without readable per-target hashes: query mode skips every target as
//!   changed, ids mode is `stale`.

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use backroom::approvals::{self, ActionRequest, TargetQuery};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{BackroomResult, Keys, PanelRuntime};
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

// --- Models ------------------------------------------------------------------------------------

/// A report on the named `analytics` connection (its own scratch database).
#[model(table = "r2_reports", connection = "analytics")]
#[derive(Admin)]
pub struct Report {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Report {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![probe]
    }
}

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
        f.field(Parcel::name);
        f.field(Parcel::status).filterable(true);
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS).scope(
            ["picker"],
            Ops::READ | Ops::ACTIONS,
            field(Parcel::owner).ne("secret"),
        )
    }

    fn actions() -> Actions<Self> {
        actions![sweep, boom, peek, gated, gated_all]
    }
}

// --- Per-scenario records (tests run concurrently) ----------------------------------------------

static CALLS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn calls(scenario: &str) -> usize {
    CALLS.lock().unwrap().get(scenario).copied().unwrap_or(0)
}

fn bump(scenario: &str) {
    *CALLS.lock().unwrap().entry(scenario.to_owned()).or_default() += 1;
}

/// The run row as a body's checkpoint left it, by scenario.
static SNAPSHOTS: LazyLock<Mutex<HashMap<String, Run>>> = LazyLock::new(Mutex::default);

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

// --- Actions -------------------------------------------------------------------------------------

/// Starts a slow read on the `analytics` connection, gives up on it, and fails.
#[backroom::action(read_only, roles("admin"))]
async fn probe(_reports: Targets<Report>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(&plan.scenario);
    let analytics = laravel::db::connection("analytics")?;
    // Dropped before the database answers, the statement leaves the transaction's state
    // unknown: laravel discards the connection without sending `ROLLBACK`.
    // MySQL stops a recursive CTE at 1,000 levels (`cte_max_recursion_depth`), failing at once:
    // it sleeps instead.
    let sql = match common::driver() {
        laravel::db::Driver::MySql => "SELECT SLEEP(5)",
        _ => "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 5000000) SELECT COUNT(*) FROM c",
    };
    let slow = analytics.query(sql).scalar::<i64>();
    let _ = tokio::time::timeout(Duration::from_millis(5), slow).await;
    Err(BackroomError::Internal("the warehouse timed out".into()))
}

/// Says that `sweep`'s first chunk has committed.
static COMMITTED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Writes its parcels two per chunk. The first chunk's after-commit work stalls, so the body
/// stops waiting for it (its commit happened) and goes on.
#[backroom::action(mutating, roles("admin", "worker"), queued(timeout = "20s"))]
async fn sweep(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(parcels.len());
    progress.note("before");
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        let inside = progress.clone();
        let work = chunk.run(async move |rows: Vec<Parcel>| {
            let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
            laravel::db::table("m15_parcels")
                .filter(col("id").is_in(ids))
                .update(values! { status: "written" })
                .await?;
            inside.failed(rows[0].id, format!("Reported inside chunk {index}."));
            inside.note(format!("chunk {index}"));
            if index == 0 {
                laravel::db::after_commit(|| async {
                    COMMITTED.notify_one();
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    Ok(())
                })
                .await?;
            }
            Ok::<u64, BackroomError>(rows.len() as u64)
        });
        if index == 0 {
            // The body gives up on the committed chunk while its after-commit work stalls.
            tokio::select! {
                _ = work => panic!("the after-commit work takes longer"),
                () = COMMITTED.notified() => {}
            }
            // A checkpoint (its flush is due after a second) must keep what the chunk committed.
            tokio::time::sleep(Duration::from_millis(1_100)).await;
            progress.checkpoint().await?;
            let row = runs::find(&run_id_of(&plan.scenario)).await?.expect("the run");
            SNAPSHOTS.lock().unwrap().insert(plan.scenario.clone(), row);
        } else {
            work.await?;
        }
    }
    Ok(ActionResponse::message("Swept."))
}

/// Fails with a detail only its requester may read.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn boom(_parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(&plan.scenario);
    Err(BackroomError::invalid("The ledger for account 42 is closed."))
}

/// Reads all matching parcels.
#[backroom::action(read_only, roles("admin", "picker"), queued, max_targets = 1_000)]
async fn peek(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = (parcels, plan);
    Ok(ActionResponse::message("Peeked."))
}

/// Writes the parcels, once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), queued, approval(by("admin")))]
async fn gated(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(&plan.scenario);
    write_all(parcels).await
}

/// Writes all matching parcels, once an admin agrees.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    approval(by("admin")),
    max_targets = 1_000
)]
async fn gated_all(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(&plan.scenario);
    write_all(parcels).await
}

async fn write_all(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    for chunk in parcels.chunks(10) {
        chunk
            .run(async |rows: Vec<Parcel>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "written" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Written."))
}

/// The run ids of `sweep` runs, by scenario (the body finds its own row).
static RUN_IDS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

fn run_id_of(scenario: &str) -> String {
    RUN_IDS.lock().unwrap().get(scenario).cloned().expect("the run's id")
}

// --- Applications ----------------------------------------------------------------------------------

fn panel(name: &'static str) -> BackroomPanel {
    BackroomPanel::new(name)
        .admin_roles(["admin"])
        .actor_resolver(|user_id: serde_json::Value| async move {
            let Some(id) = user_id.as_i64() else {
                return Ok(None);
            };
            Ok(common::User::find(id).await?.map(|user| common::user_roles(&user)))
        })
        .discover(module_path!())
}

/// Adds the `analytics` connection, on a scratch database of its own.
fn with_analytics(builder: laravel::foundation::ApplicationBuilder) -> Application {
    let analytics = common::scratch().leave();
    builder
        .with_config(move |config, _| {
            config.database.add_connection(
                "analytics",
                laravel::config::database::ConnectionConfig::new(analytics.clone()),
            );
        })
        .create()
}

/// On its own scratch databases with the configured pools (real commits).
fn on_scratch() -> Application {
    with_analytics(common::configure_on(panel("m15r2"), &common::scratch().leave()))
}

fn discarded() -> Application {
    on_scratch()
}
fn interrupted() -> Application {
    on_scratch()
}

/// The usual test database (the `analytics` connection on a scratch database).
fn app() -> Application {
    with_analytics(common::configure_with(common::panel().discover(module_path!())))
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

fn human(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

async fn parcels(app: &Application, n: usize, owner: &str) -> Vec<String> {
    let owner = owner.to_owned();
    app.scope(async move || {
        let mut ids = Vec::new();
        for index in 1..=n {
            let made = create!(Parcel {
                name: format!("p{index}"),
                status: "open",
                owner: owner.as_str(),
            })
            .await?;
            ids.push(made.id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

async fn statuses(app: &Application, ids: &[String]) -> Vec<String> {
    let ids: Vec<i64> = ids.iter().map(|id| id.parse().unwrap()).collect();
    app.scope(async move || {
        let mut found = Parcel::query().filter(Parcel::id.is_in(ids)).get().await?;
        found.sort_by_key(|parcel| parcel.id);
        Ok::<_, laravel::Error>(found.into_iter().map(|parcel| parcel.status).collect())
    })
    .await
    .expect("parcels read")
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

// --- A discarded connection is no confirmed rollback -----------------------------------------------

#[laravel::test(app = discarded)]
async fn a_body_error_on_a_discarded_connection_keeps_the_key(app: Application) {
    app.command("migrate").await.assert_successful();
    let rollbacks: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&rollbacks);
    let id = app
        .scope(async move || -> laravel::Result<i64> {
            laravel::db::listen(move |query| {
                if query.connection == "analytics" && query.sql.starts_with("ROLLBACK") {
                    seen.lock().unwrap().push(query.sql.clone());
                }
            });
            let analytics = laravel::db::connection("analytics")?;
            analytics
                .query(laravel::db::AssertSqlSafe(common::reports_table_sql("r2_reports")))
                .statement()
                .await?;
            let at: Timestamp = "2026-01-01T00:00:00Z".parse().expect("time");
            analytics
                .table("r2_reports")
                .insert_get_id(values! { name: "Q1", created_at: at, updated_at: at }, "id")
                .await
        })
        .await
        .expect("a report")
        .to_string();
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let post = || {
        app.post(format!("{API}/resources/reports/actions/probe"))
            .token(&ada)
            .json(json!({ "target_ids": [id], "input": { "scenario": "discarded" }, "idempotency_key": "k-discarded" }))
    };
    post().await.assert_status(500);
    assert_eq!(calls("discarded"), 1);
    assert!(
        rollbacks.lock().unwrap().is_empty(),
        "the connection was discarded, never rolled back: {:?}",
        rollbacks.lock().unwrap()
    );
    let retry = post().await;
    let reply = retry.json();
    assert_eq!(
        reply["error"]["code"], "outcome_unknown",
        "an unconfirmed rollback keeps the key reserved: {reply}"
    );
    retry.assert_status(409);
    assert_eq!(calls("discarded"), 1, "the body never ran again");
}

// --- No stale board writes after an interrupted committed chunk -------------------------------------

#[laravel::test(app = interrupted)]
async fn an_interrupted_committed_chunk_keeps_its_progress(app: Application) {
    app.command("migrate").await.assert_successful();
    let ids = parcels(&app, 4, "team").await;
    let targets: Vec<i64> = ids.iter().map(|id| id.parse().unwrap()).collect();
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("sweeper").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .run(
                    sweep,
                    Keys(targets),
                    Plan {
                        scenario: "interrupted".into(),
                    },
                )
                .await?
                .queued()?;
            drop(queue);
            RUN_IDS
                .lock()
                .unwrap()
                .insert("interrupted".into(), receipt.run_id.clone());
            runs::execute(&receipt.run_id).await?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    assert_eq!(statuses(&app, &ids).await, ["written"; 4]);
    let snapshot = SNAPSHOTS
        .lock()
        .unwrap()
        .get("interrupted")
        .cloned()
        .expect("a checkpoint");
    let failed = |run: &Run| -> Vec<String> {
        let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap_or("{}")).unwrap();
        outcomes["failed"]
            .as_array()
            .map(|failed| {
                failed
                    .iter()
                    .map(|entry| entry["reason"].as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(
        failed(&snapshot),
        ["Reported inside chunk 0."],
        "a checkpoint after the interrupted chunk keeps what it committed"
    );
    assert_eq!(snapshot.note.as_deref(), Some("chunk 0"));
    assert_eq!(
        (
            snapshot.progress_total,
            snapshot.progress_done,
            snapshot.progress_failed
        ),
        (Some(4), 2, 1)
    );
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(
        failed(&run),
        ["Reported inside chunk 0.", "Reported inside chunk 1."],
        "the later chunk and the final transition keep the interrupted chunk's outcomes"
    );
    assert_eq!(
        (run.progress_total, run.progress_done, run.progress_failed),
        (Some(4), 4, 2)
    );
    assert_eq!(run.note.as_deref(), Some("chunk 1"));
}

// --- A failed run's withheld message ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_failed_runs_withheld_message_is_the_generic_one(app: Application) {
    let ids = parcels(&app, 1, "team").await;
    let bot = common::token(&app, "agent:boomer", ActorKind::Agent, &["worker"]).await;
    let queued = app
        .post(format!("{API}/resources/parcels/actions/boom"))
        .token(&bot)
        .json(json!({ "target_ids": ids, "input": { "scenario": "withheld" } }))
        .await;
    assert!(queued.status().is_success(), "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    assert_eq!(calls("withheld"), 1);
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Failed);

    let own = app.get(format!("{API}/runs/{run_id}")).token(&bot).await;
    own.assert_ok();
    assert_eq!(
        own.json()["data"]["error"]["message"],
        "The ledger for account 42 is closed.",
        "{}",
        own.text()
    );
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&admin).await;
    shown.assert_ok();
    let error = &shown.json()["data"]["error"];
    assert_eq!(error["code"], "validation_failed", "{error}");
    assert_eq!(
        error["message"], "It failed when it ran.",
        "the withheld message is the generic one: {error}"
    );
    assert_eq!(shown.json()["data"]["result_withheld"], true);
}

// --- MCP authentication failures are no-store -------------------------------------------------------

#[laravel::test(app = app)]
async fn an_mcp_auth_failure_is_private_no_store(app: Application) {
    let refused = app
        .post("/api/admin/mcp")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    refused.assert_status(401);
    assert_eq!(
        refused.header("cache-control"),
        Some("private, no-store"),
        "a 401 from the MCP route is no-store"
    );
    let forged = app
        .post("/api/admin/mcp")
        .token("bkrm_not_a_token")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    forged.assert_status(401);
    assert_eq!(forged.header("cache-control"), Some("private, no-store"));
}

// --- The truncation flag needs shown ids -------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_runs_truncation_flag_needs_shown_ids(app: Application) {
    parcels(&app, 101, "team").await;
    let raw = common::token(&app, "agent:counter", ActorKind::Agent, &["picker"]).await;
    let queued = app
        .post(format!("{API}/resources/parcels/actions/peek"))
        .token(&raw)
        .json(json!({ "target_query": { "filters": { "status": { "eq": "open" } } }, "input": { "scenario": "cut" } }))
        .await;
    assert!(queued.status().is_success(), "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&raw).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["target_ids_truncated"], true, "{}", shown.text());

    // Every target leaves the picker's `Get` scope: the key stays readable, no id is shown.
    app.scope(async || {
        laravel::db::table("m15_parcels")
            .update(values! { owner: "secret" })
            .await
    })
    .await
    .unwrap();
    let hidden = app.get(format!("{API}/runs/{run_id}")).token(&raw).await;
    hidden.assert_ok();
    let data = &hidden.json()["data"];
    assert_eq!(data["target_count"], 101);
    assert_eq!(data["target_ids"], json!([]));
    assert_eq!(
        data["target_ids_truncated"], false,
        "no id is shown, so none is cut: {data}"
    );
}

// --- Approved runs without per-target hashes ---------------------------------------------------------

/// Requests `action` on `request` as worker `requester`, approves it as an admin, makes the run's
/// per-target hashes `hashes`, and runs it; returns the run.
async fn approved_run(
    app: &Application,
    action: &'static str,
    request: ActionRequest,
    hashes: Option<&'static str>,
    who: &str,
) -> Run {
    let worker = common::user(app, &format!("{who}@example.com"), "worker").await;
    let worker_id = worker.id;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let person = rt.user(worker_id).await?;
            let receipt = person.resource("parcels").run(action, request).await?.pending()?;
            let admin = rt.context(human("user:admin", &["admin"]), Surface::Web, "t-hashless");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            let run_id = approved.run_id.clone().expect("handed off");
            // The run's hashes are lost (`None`) or unreadable.
            laravel::db::table("backroom_runs")
                .filter(col("id").eq(run_id.clone()))
                .update(laravel::db::Values::new().set("target_hashes_json", hashes))
                .await?;
            drop(queue);
            runs::execute(&run_id).await?;
            BackroomResult::Ok(run_id)
        })
        .await
        .unwrap();
    run_row(app, &run_id).await
}

#[laravel::test(app = app)]
async fn an_approved_query_run_without_hashes_skips_every_target_as_changed(app: Application) {
    let ids = parcels(&app, 3, "team").await;
    for (hashes, scenario) in [(None, "query-null"), (Some("not json"), "query-corrupt")] {
        let query: TargetQuery = serde_json::from_value(json!({ "filters": { "status": { "eq": "open" } } })).unwrap();
        let request = ActionRequest::query(query).input(json!({ "scenario": scenario }));
        let run = approved_run(&app, "gated_all", request, hashes, scenario).await;
        assert_eq!(
            statuses(&app, &ids).await,
            ["open"; 3],
            "{scenario}: nothing is written without proof the targets are unchanged"
        );
        assert_eq!(calls(scenario), 0, "{scenario}: the body never runs");
        assert_eq!((run.progress_done, run.progress_skipped), (0, 3), "{scenario}");
        let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap_or("{}")).unwrap();
        let codes: Vec<&str> = outcomes["skipped"]
            .as_array()
            .map(|skipped| skipped.iter().filter_map(|skip| skip["reason_code"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(codes, ["changed"; 3], "{scenario}: every target is skipped as changed");
    }
}

#[laravel::test(app = app)]
async fn an_approved_ids_run_without_hashes_is_stale(app: Application) {
    let ids = parcels(&app, 2, "team").await;
    for (hashes, scenario) in [(None, "ids-null"), (Some("not json"), "ids-corrupt")] {
        let request = ActionRequest::targets(ids.clone()).input(json!({ "scenario": scenario }));
        let run = approved_run(&app, "gated", request, hashes, scenario).await;
        assert_eq!(run.status, RunStatus::Stale, "{scenario}: {:?}", run.error_json);
        assert_eq!(calls(scenario), 0, "{scenario}: the body never runs");
        assert_eq!(statuses(&app, &ids).await, ["open"; 2], "{scenario}");
    }
}
