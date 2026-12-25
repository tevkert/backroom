//! The run kernel on a file-backed SQLite database with the configured
//! pool (real commits, after-commit work, and concurrent connections).
//!
//! - Chunk progress matches what committed: a timeout after COMMIT while an after-commit callback
//!   stalls, a panic inside `f` after `Progress` calls, and a `Busy` from `f` after `Progress`
//!   calls.
//! - A worker never starts the body after the reconciler ended its run, and it heartbeats during
//!   its start checks.
//! - Competing finishers race for real (`tokio::join!`): exactly one terminal audit row, one
//!   notice and one quota release, with a second active run for the same requester.
//! - Keyed direct actions racing on SQLite: the loser answers the winner's receipt, also
//!   when the winner's body made the target ineligible for it.

use crate::common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use backroom::approvals::{self, ActionRequest};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{ActionOutcome, Keys};
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tokio::sync::Notify;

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
        f.field(Parcel::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![hold, fault, stamp, seal]
    }
}

// --- Per-scenario gates and counters (tests run concurrently) ---------------------------------

static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn bump(key: String) {
    *COUNTS.lock().unwrap().entry(key).or_default() += 1;
}

fn counted(key: &str) -> usize {
    COUNTS.lock().unwrap().get(key).copied().unwrap_or(0)
}

/// A pause: the paused code signals `entered`, then waits for `release`.
#[derive(Default)]
struct Pause {
    entered: Notify,
    release: Notify,
    /// For a resolver pause: refuse the user once released.
    deny: AtomicBool,
}

/// Body pauses, by scenario.
static GATES: LazyLock<Mutex<HashMap<String, Arc<Pause>>>> = LazyLock::new(Mutex::default);
/// Tests that pause the actor resolver run one at a time: every test database numbers its users
/// from 1.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Actor-resolver pauses, by user ID (taken once).
static STALLS: LazyLock<Mutex<HashMap<i64, Arc<Pause>>>> = LazyLock::new(Mutex::default);

fn gate(scenario: &str) -> Arc<Pause> {
    let pause = Arc::new(Pause::default());
    GATES.lock().unwrap().insert(scenario.to_owned(), Arc::clone(&pause));
    pause
}

fn stall(user_id: i64, deny: bool) -> Arc<Pause> {
    let pause = Arc::new(Pause::default());
    pause.deny.store(deny, Ordering::SeqCst);
    STALLS.lock().unwrap().insert(user_id, Arc::clone(&pause));
    pause
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

fn plan(scenario: &str) -> Plan {
    Plan {
        scenario: scenario.to_owned(),
    }
}

/// Counts its runs, pausing in the body when the scenario has a gate.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn hold(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    let pause = GATES.lock().unwrap().get(&plan.scenario).cloned();
    if let Some(pause) = pause {
        pause.entered.notify_one();
        pause.release.notified().await;
    }
    Ok(ActionResponse::message(format!("Held {}.", parcels.len())))
}

/// Writes its parcels two per chunk; the scenario picks a fault inside `f`.
#[backroom::action(mutating, roles("admin", "worker"), queued(timeout = "1s"))]
async fn fault(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.note("before");
    for chunk in parcels.chunks(2) {
        let scenario = plan.scenario.clone();
        let inside = progress.clone();
        chunk
            .run(async move |rows: Vec<Parcel>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "written" })
                    .await?;
                if scenario.starts_with("stalled-callback") {
                    // After COMMIT, the after-commit work stalls past the run's timeout.
                    laravel::db::after_commit(|| async {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        Ok(())
                    })
                    .await?;
                } else if scenario.starts_with("panic") {
                    inside.advance(5);
                    inside.failed(rows[0].id, "Reported inside the chunk.");
                    inside.note("inside");
                    panic!("boom inside the chunk");
                } else if scenario.starts_with("busy") {
                    inside.advance(5);
                    inside.failed(rows[0].id, "Reported inside the chunk.");
                    inside.note("inside");
                    return Err(BackroomError::Busy);
                }
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Written."))
}

/// Stamps its parcels at once (a direct action).
#[backroom::action(mutating, roles("admin", "worker"))]
async fn stamp(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    let ids: Vec<i64> = parcels.keys();
    laravel::db::table("m15_parcels")
        .filter(col("id").is_in(ids))
        .update(values! { status: "stamped" })
        .await?;
    Ok(ActionResponse::message("Stamped."))
}

fn open_only(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") != Some(&json!("open"))).then(|| "This parcel isn't open.".to_owned())
}

/// Seals its open parcels at once (a direct action): a sealed parcel can't run it again.
#[backroom::action(mutating, roles("admin", "worker"), can_run(open_only, Parcel::status))]
async fn seal(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    let ids: Vec<i64> = parcels.keys();
    laravel::db::table("m15_parcels")
        .filter(col("id").is_in(ids))
        .update(values! { status: "sealed" })
        .await?;
    Ok(ActionResponse::message("Sealed."))
}

// --- Fixtures --------------------------------------------------------------------------------------

/// How many racers can stand past their target read at once: one on every driver (SQLite starts
/// write transactions with `BEGIN IMMEDIATE`, and PostgreSQL/MySQL lock the targets until commit,
/// so a barrier for two would never fill).
fn readers_at_once() -> usize {
    1
}

/// The test application on its own scratch database (jobs run on `sync`).
fn on_scratch() -> Application {
    let url = common::scratch().leave();
    common::configure_on(
        BackroomPanel::new("m15r1")
            .admin_roles(["admin"])
            .actor_resolver(|user_id: serde_json::Value| async move {
                let Some(id) = user_id.as_i64() else {
                    return Ok(None);
                };
                let pause = STALLS.lock().unwrap().remove(&id);
                if let Some(pause) = pause {
                    pause.entered.notify_one();
                    pause.release.notified().await;
                    if pause.deny.load(Ordering::SeqCst) {
                        return Ok(None);
                    }
                }
                Ok(common::User::find(id).await?.map(|user| common::user_roles(&user)))
            })
            .discover(module_path!()),
        &url,
    )
    .create()
}

fn stalled_callback() -> Application {
    on_scratch()
}
fn panicked() -> Application {
    on_scratch()
}
fn busy() -> Application {
    on_scratch()
}
fn swept_in_start() -> Application {
    on_scratch()
}
fn beating() -> Application {
    on_scratch()
}
fn finishers() -> Application {
    on_scratch()
}
fn claims() -> Application {
    on_scratch()
}
fn sealing() -> Application {
    on_scratch()
}

async fn migrate(app: &Application) {
    app.command("migrate").await.assert_successful();
}

async fn parcels(app: &Application, n: usize) -> Vec<Parcel> {
    app.scope(async move || {
        let mut made = Vec::new();
        for index in 1..=n {
            made.push(
                create!(Parcel {
                    name: format!("p{index}"),
                    status: "open",
                    owner: "team",
                })
                .await?,
            );
        }
        Ok::<_, laravel::Error>(made)
    })
    .await
    .expect("parcels created")
}

fn keys(parcels: &[Parcel]) -> Keys<Parcel> {
    Keys(parcels.iter().map(|parcel| parcel.id).collect())
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

async fn statuses(app: &Application, parcels: &[Parcel]) -> Vec<String> {
    let ids: Vec<i64> = parcels.iter().map(|parcel| parcel.id).collect();
    app.scope(async move || {
        let mut found = Parcel::query().filter(Parcel::id.is_in(ids)).get().await?;
        found.sort_by_key(|parcel| parcel.id);
        Ok::<_, laravel::Error>(found.into_iter().map(|parcel| parcel.status).collect())
    })
    .await
    .expect("parcels read")
}

/// The terminal footprint of run `id`: final audit rows, notices, and the requester's runs quota.
async fn footprint(app: &Application, id: &str, actor_id: &str) -> (i64, i64, i64) {
    let audits = common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'action.executed' AND record_id = '{id}'"),
    )
    .await;
    let notices = common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_notifications WHERE run_id = '{id}'"),
    )
    .await;
    let quota = common::count_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'runs' AND actor_id = '{actor_id}'"),
    )
    .await;
    (audits, notices, quota)
}

/// Ages run `id`'s heartbeat by 61 s, so the lost-worker sweep takes it.
async fn age_heartbeat(id: &str) {
    let at = laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_secs(61))
        .unwrap();
    laravel::db::table("backroom_runs")
        .filter(col("id").eq(id.to_owned()))
        .update(values! { heartbeat_at: at })
        .await
        .unwrap();
}

/// Queues `action` as session user `user_id` with the queue faked: `n` runs; their IDs.
async fn queue_as<A>(app: &Application, user_id: i64, action: A, targets: &[Parcel], scenarios: &[&str]) -> Vec<String>
where
    A: backroom::ModelAction<Parcel> + Copy + Send + 'static,
    A::Input: serde::Serialize + From<Plan>,
{
    let targets: Vec<i64> = targets.iter().map(|parcel| parcel.id).collect();
    let scenarios: Vec<String> = scenarios.iter().map(|scenario| (*scenario).to_owned()).collect();
    app.scope(async move || {
        let _queue = laravel::queue::fake();
        let panel = backroom::panel().await?;
        let person = panel.user(user_id).await?;
        let mut ids = Vec::new();
        for scenario in &scenarios {
            let receipt = person
                .run(action, Keys(targets.clone()), A::Input::from(plan(scenario)))
                .await?
                .queued()?;
            ids.push(receipt.run_id);
        }
        Ok::<_, BackroomError>(ids)
    })
    .await
    .expect("runs queued")
}

// --- Chunk progress matches what committed ---------------------------------------------------------

/// Queues `fault` with `scenario` on `n` parcels as an agent (jobs run inline on `sync`).
async fn run_fault(app: &Application, n: usize, scenario: &str) -> (Run, Vec<Parcel>) {
    migrate(app).await;
    let made = parcels(app, n).await;
    let targets = keys(&made);
    let scenario = scenario.to_owned();
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("faulty").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(fault, targets, plan(&scenario)).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    (run_row(app, &run_id).await, made)
}

#[laravel::test(app = stalled_callback)]
async fn a_timeout_after_commit_counts_the_chunk_once(app: Application) {
    let (run, made) = run_fault(&app, 2, "stalled-callback").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error_json.as_deref().unwrap().contains("timed_out"),
        "{:?}",
        run.error_json
    );
    assert_eq!(
        statuses(&app, &made).await,
        ["written", "written"],
        "the chunk committed"
    );
    assert_eq!(
        run.progress_done, 2,
        "the committed chunk counts once, from the row (not again from the tally)"
    );
    assert_eq!(run.note.as_deref(), Some("before"));
}

#[laravel::test(app = panicked)]
async fn a_panic_inside_f_publishes_none_of_the_chunks_progress(app: Application) {
    let (run, made) = run_fault(&app, 2, "panic").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error_json.as_deref().unwrap().contains("panicked"),
        "{:?}",
        run.error_json
    );
    assert_eq!(statuses(&app, &made).await, ["open", "open"], "the chunk rolled back");
    assert_eq!(
        (run.progress_done, run.progress_failed),
        (0, 0),
        "Progress reported inside the rolled-back chunk is dropped"
    );
    assert_eq!(
        run.note.as_deref(),
        Some("before"),
        "the note from inside the chunk is dropped"
    );
    assert!(
        !run.outcomes_json
            .as_deref()
            .unwrap_or_default()
            .contains("inside the chunk")
    );
}

#[laravel::test(app = busy)]
async fn a_busy_from_f_publishes_none_of_the_chunks_progress(app: Application) {
    let (run, made) = run_fault(&app, 2, "busy").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(statuses(&app, &made).await, ["open", "open"], "the chunk rolled back");
    assert_eq!(
        (run.progress_done, run.progress_failed),
        (0, 0),
        "Progress reported inside the rolled-back chunk is dropped"
    );
    assert_eq!(run.note.as_deref(), Some("before"));
    assert!(
        !run.outcomes_json
            .as_deref()
            .unwrap_or_default()
            .contains("inside the chunk")
    );
}

// --- No body after the reconciler ended the run -----------------------------------------------------

#[laravel::test(app = swept_in_start)]
async fn a_worker_swept_during_its_start_checks_never_runs_the_body(app: Application) {
    let _serial = SERIAL.lock().await;
    migrate(&app).await;
    let made = parcels(&app, 1).await;
    let person = common::user(&app, "slow@example.com", "worker").await;
    let actor_id = format!("user:{}", person.id);
    // A second active run for the same requester: a double quota release would show.
    let ids = queue_as(&app, person.id, hold, &made, &["swept-other", "swept"]).await;
    let run_id = ids[1].clone();
    assert_eq!(footprint(&app, &run_id, &actor_id).await, (0, 0, 2));

    let pause = stall(person.id, false);
    let id = run_id.clone();
    app.scope(async move || {
        let (worker, ()) = tokio::join!(runs::execute(&id), async {
            // The worker is in its start checks (resolving the requester): the sweep wins.
            pause.entered.notified().await;
            age_heartbeat(&id).await;
            let done = runs::reconcile().await.unwrap();
            assert_eq!(done.worker_lost, 1);
            pause.release.notify_one();
        });
        worker
    })
    .await
    .unwrap();

    assert_eq!(
        counted("swept:body"),
        0,
        "the body never started after the sweep ended the run"
    );
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error_json.as_deref().unwrap().contains("worker_lost"));
    assert_eq!(
        footprint(&app, &run_id, &actor_id).await,
        (1, 1, 1),
        "one terminal audit row, one notice, one quota release"
    );
}

#[laravel::test(app = beating)]
async fn a_worker_heartbeats_during_its_start_checks(app: Application) {
    let _serial = SERIAL.lock().await;
    migrate(&app).await;
    let made = parcels(&app, 1).await;
    let person = common::user(&app, "beat@example.com", "worker").await;
    let actor_id = format!("user:{}", person.id);
    let run_id = queue_as(&app, person.id, hold, &made, &["beating"]).await.remove(0);

    let pause = stall(person.id, false);
    let id = run_id.clone();
    app.scope(async move || {
        let (worker, ()) = tokio::join!(runs::execute(&id), async {
            pause.entered.notified().await;
            age_heartbeat(&id).await;
            // Past one heartbeat interval, the start checks' heartbeat has refreshed the row.
            tokio::time::sleep(Duration::from_millis(5_500)).await;
            let done = runs::reconcile().await.unwrap();
            assert_eq!(done.worker_lost, 0, "the heartbeat runs during the start checks");
            pause.release.notify_one();
        });
        worker
    })
    .await
    .unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(counted("beating:body"), 1);
    assert_eq!(footprint(&app, &run_id, &actor_id).await, (1, 1, 0));
}

// --- Competing finishers ------------------------------------------------------------------------

#[laravel::test(app = finishers)]
async fn competing_finishers_end_a_run_once(app: Application) {
    let _serial = SERIAL.lock().await;
    migrate(&app).await;
    let made = parcels(&app, 1).await;
    let person = common::user(&app, "racer@example.com", "worker").await;
    let actor_id = format!("user:{}", person.id);
    // A second active run for the same requester throughout: a double release would show.
    let ids = queue_as(
        &app,
        person.id,
        hold,
        &made,
        &["race-other", "race-success", "race-denial", "race-cancel"],
    )
    .await;
    let (success, denial, cancelled) = (ids[1].clone(), ids[2].clone(), ids[3].clone());
    assert_eq!(footprint(&app, &success, &actor_id).await.2, 4);

    // (a) The worker's success against the lost-worker sweep: the sweep read the run as lost,
    // then the worker finishes, then the sweep's guarded update runs.
    let body = gate("race-success");
    let worker_done = Arc::new(Notify::new());
    let (id, done) = (success.clone(), Arc::clone(&worker_done));
    let swept = app
        .scope(async move || {
            let (worker, swept) = tokio::join!(
                async {
                    let result = runs::execute(&id).await;
                    done.notify_one();
                    result
                },
                async {
                    body.entered.notified().await;
                    age_heartbeat(&id).await;
                    backroom::testing::reconcile_with(async || {
                        body.release.notify_one();
                        done.notified().await;
                    })
                    .await
                }
            );
            worker?;
            swept
        })
        .await
        .unwrap();
    assert_eq!(
        footprint(&app, &success, &actor_id).await,
        (1, 1, 3),
        "(a) one audit row, one notice, one release"
    );
    assert_eq!(swept.worker_lost, 0, "the sweep lost the race");
    assert_eq!(run_row(&app, &success).await.status, RunStatus::Succeeded);

    // (b) A start denial against the lost-worker sweep.
    let pause = stall(person.id, true);
    let (id, done) = (denial.clone(), Arc::clone(&worker_done));
    let swept = app
        .scope(async move || {
            let (worker, swept) = tokio::join!(
                async {
                    let result = runs::execute(&id).await;
                    done.notify_one();
                    result
                },
                async {
                    pause.entered.notified().await;
                    age_heartbeat(&id).await;
                    backroom::testing::reconcile_with(async || {
                        pause.release.notify_one();
                        done.notified().await;
                    })
                    .await
                }
            );
            worker?;
            swept
        })
        .await
        .unwrap();
    assert_eq!(
        footprint(&app, &denial, &actor_id).await,
        (1, 1, 2),
        "(b) one audit row, one notice, one release"
    );
    assert_eq!(swept.worker_lost, 0, "the sweep lost the race");
    assert_eq!(run_row(&app, &denial).await.status, RunStatus::Denied);

    // (c) A cancel of the queued run against a delivery claiming it.
    let id = cancelled.clone();
    let user_id = person.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let canceller = panel.user(user_id).await?;
        let runs_api = canceller.runs();
        let (cancel, worker) = tokio::join!(runs_api.cancel(&id), runs::execute(&id));
        worker?;
        // A cancel that found the run already ended answers 409; any other answer is the run.
        match cancel {
            Ok(_) | Err(BackroomError::Conflict(_)) => Ok::<_, BackroomError>(()),
            Err(error) => Err(error),
        }
    })
    .await
    .unwrap();
    let run = run_row(&app, &cancelled).await;
    assert!(
        matches!(run.status, RunStatus::Cancelled | RunStatus::Succeeded),
        "{:?}",
        run.status
    );
    assert_eq!(
        footprint(&app, &cancelled, &actor_id).await,
        (1, 1, 1),
        "(c) one audit row, one notice, one release"
    );
    assert_eq!(
        counted("race-cancel:body"),
        usize::from(run.status == RunStatus::Succeeded)
    );
}

// --- Keyed direct actions racing on SQLite ----------------------------------------------------------

#[laravel::test(app = claims)]
async fn a_keyed_direct_action_racing_on_sqlite_answers_the_winners_receipt(app: Application) {
    migrate(&app).await;
    let made = parcels(&app, 1).await;
    let ids: Vec<String> = made.iter().map(|parcel| parcel.id.to_string()).collect();
    let (one, two) = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = rt
                .mint(Token::agent("stamper").role("worker"))
                .await?
                .acting
                .actor()
                .clone();
            let request = ActionRequest::targets(ids)
                .input(json!({ "scenario": "claims" }))
                .idempotency_key("stamp-1");
            // Both requests read their targets on their own connections, then claim (on a server,
            // the read's lock orders them: [`readers_at_once`]).
            let barrier = Arc::new(tokio::sync::Barrier::new(readers_at_once()));
            let send = |trace: &'static str| {
                let (rt, actor, request, barrier) = (rt.clone(), actor.clone(), request.clone(), Arc::clone(&barrier));
                Box::pin(backroom::testing::after_target_read(
                    move || async move {
                        barrier.wait().await;
                    },
                    async move {
                        let ctx = rt.context(actor, Surface::Api, trace);
                        Box::pin(approvals::run_action(&rt, &ctx, "parcels", "stamp", request)).await
                    },
                ))
            };
            let (one, two) = tokio::join!(send("claim-one"), send("claim-two"));
            Ok::<_, BackroomError>((one, two))
        })
        .await
        .unwrap();
    let outcomes = [&one, &two];
    let completed = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Ok(ActionOutcome::Completed { .. })))
        .count();
    let replayed = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Err(BackroomError::AlreadyRan { .. })))
        .count();
    assert_eq!(
        (completed, replayed),
        (1, 1),
        "one ran, the other answered its receipt: {one:?} / {two:?}"
    );
    assert_eq!(counted("claims:body"), 1, "the body ran once");
}

#[laravel::test(app = sealing)]
async fn a_racing_loser_answers_the_winners_receipt_after_the_target_turned_ineligible(app: Application) {
    migrate(&app).await;
    let made = parcels(&app, 1).await;
    let ids: Vec<String> = made.iter().map(|parcel| parcel.id.to_string()).collect();
    let (one, two) = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let actor = rt
                .mint(Token::agent("sealer").role("worker"))
                .await?
                .acting
                .actor()
                .clone();
            let request = ActionRequest::targets(ids)
                .input(json!({ "scenario": "sealing" }))
                .idempotency_key("seal-1");
            // Both read the open parcel, then claim: the winner's body seals it, so the loser's own
            // checks would now refuse it. On a server the read locks the parcel, so the loser
            // reads it sealed, after the winner commits ([`readers_at_once`]).
            let barrier = Arc::new(tokio::sync::Barrier::new(readers_at_once()));
            let send = |trace: &'static str| {
                let (rt, actor, request, barrier) = (rt.clone(), actor.clone(), request.clone(), Arc::clone(&barrier));
                Box::pin(backroom::testing::after_target_read(
                    move || async move {
                        barrier.wait().await;
                    },
                    async move {
                        let ctx = rt.context(actor, Surface::Api, trace);
                        Box::pin(approvals::run_action(&rt, &ctx, "parcels", "seal", request)).await
                    },
                ))
            };
            let (one, two) = tokio::join!(send("seal-one"), send("seal-two"));
            Ok::<_, BackroomError>((one, two))
        })
        .await
        .unwrap();
    let outcomes = [&one, &two];
    let completed = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Ok(ActionOutcome::Completed { .. })))
        .count();
    let replayed = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Err(BackroomError::AlreadyRan { .. })))
        .count();
    assert_eq!(
        (completed, replayed),
        (1, 1),
        "one ran, the other answered its receipt (409 already_ran): {one:?} / {two:?}"
    );
    assert_eq!(counted("sealing:body"), 1, "the body ran once");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        0,
        "a loser that replays records no denied row"
    );
}
