//! Runs: queued actions that run in a worker as their requester. Enqueue (`202`,
//! `Location`, the key ledger, quota admission), the start checks, the body under its timeout, the
//! chunk fence, `Progress`, the one terminal transition, cancel, the reconciler, the viewer
//! projection over HTTP and `Acting`, and the deferred-identity rule.
//!
//! The common test application runs jobs on `sync`: a run executes inline once its enqueue
//! commits. Tests that need a run to wait (start checks, races, the reconciler) record pushes with
//! `queue::fake()` and deliver the job themselves with `runs::execute`.

use crate::common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use backroom::runs::{self, Run, RunQuery, RunScope, RunStatus};
use backroom::{ActionOutcome, BackroomResult, Keys, ModelAction, Progress, QueueSpec, RunReceipt};
use laravel::db::{col, values};
use laravel::model::{create, model};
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
        f.field(Parcel::name);
        f.field(Parcel::status);
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["keyless"], Ops::READ | Ops::ACTIONS).scope(
            ["worker"],
            Ops::READ | Ops::ACTIONS,
            field(Parcel::owner).eq("team"),
        )
    }

    fn actions() -> Actions<Self> {
        actions![
            sweep, rescrape, report, summary, stall, explode, touch, guarded, Flip, tolerant
        ]
    }
}

// --- Scenario plumbing: per-test hooks and counters (tests run concurrently) ----------------

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);
static LOCKS: LazyLock<Mutex<HashMap<String, Option<bool>>>> = LazyLock::new(Mutex::default);

/// Runs `hook(index)` before chunk `index` of scenario `scenario` (and `usize::MAX` after the
/// last chunk).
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

fn bump(key: String) {
    *COUNTS.lock().unwrap().entry(key).or_default() += 1;
}

fn counted(key: &str) -> usize {
    COUNTS.lock().unwrap().get(key).copied().unwrap_or(0)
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

fn open_only(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Sweeps the parcels in chunks of two.
#[backroom::action(mutating, roles("admin", "worker"), queued, can_run(open_only, Parcel::status))]
async fn sweep(
    ctx: &AdminContext,
    parcels: Targets<Parcel>,
    plan: Plan,
    progress: Progress,
) -> backroom::Result<ActionResponse> {
    let scenario = plan.scenario;
    bump(format!("{scenario}:body"));
    LOCKS
        .lock()
        .unwrap()
        .insert(scenario.clone(), backroom::testing::targets_lock(ctx));
    progress.total(parcels.len());
    progress.note("Sweeping.");
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&scenario, index).await;
        let calls = format!("{scenario}:f");
        let busy = scenario.ends_with("busy") && index == 1;
        let mail_down = scenario.ends_with("after-commit") && index == 0;
        chunk
            .run(async move |rows: Vec<Parcel>| {
                bump(calls);
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "swept" })
                    .await?;
                if busy {
                    return Err(BackroomError::Busy);
                }
                if mail_down {
                    laravel::db::after_commit(|| async { Err(laravel::Error::msg("the mail server is down")) }).await?;
                }
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    hook(&scenario, usize::MAX).await;
    Ok(ActionResponse::message(format!("Swept {} parcels.", parcels.len())).with_data(json!({ "batch": "b-7" })))
}

/// Sweeps in chunks of two and goes on past a refused chunk (the refusal latches).
#[backroom::action(destructive, roles("admin", "worker"), queued)]
async fn tolerant(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&plan.scenario, index).await;
        let calls = format!("{}:f", plan.scenario);
        let refused = chunk
            .run(async move |rows: Vec<Parcel>| {
                bump(calls);
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "swept" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await
            .is_err();
        if refused {
            bump(format!("{}:refused", plan.scenario));
        }
    }
    // A body that panics after a refusal still ends with the refusal's code.
    assert!(plan.scenario != "latched-panic", "a body that fails after the refusal");
    Ok(ActionResponse::message("Done, whatever was refused."))
}

/// Refreshes names outside any transaction, then writes them back checked (the two-phase pattern).
#[backroom::action(mutating, roles("admin", "worker"), queued, can_run(open_only, Parcel::status))]
async fn rescrape(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    for (index, chunk) in parcels.chunks(10).into_iter().enumerate() {
        let mut results = Vec::new();
        for parcel in chunk.models().await? {
            if parcel.name == "bad" {
                progress.failed(parcel.id, "The source was unreachable.");
            } else {
                results.push((parcel.id, format!("{}-fresh", parcel.name)));
            }
        }
        hook(&plan.scenario, index).await;
        chunk
            .apply(results, async |row: Parcel, name: String| {
                laravel::db::table("m15_parcels")
                    .filter(col("id").eq(row.id))
                    .update(values! { name: name })
                    .await?;
                Ok::<(), BackroomError>(())
            })
            .await?;
        progress.checkpoint().await?;
    }
    Ok(ActionResponse::message("Rescraped."))
}

/// Counts the parcels (read-only).
#[backroom::action(read_only, roles("admin", "worker", "keyless"), queued)]
async fn report(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    progress.advance(parcels.len());
    progress.checkpoint().await?;
    hook(&plan.scenario, 0).await;
    progress.checkpoint().await?;
    Ok(ActionResponse::message(format!("Counted {}.", parcels.len()))
        .with_data(json!({ "count": parcels.len() }))
        .download("report.csv", "/reports/parcels.csv"))
}

/// A summary of every parcel.
#[backroom::action(read_only, roles("admin", "worker", "keyless"), queued, standalone(Parcel))]
async fn summary(plan: Plan) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    Ok(ActionResponse::message("Summary ready."))
}

/// Takes longer than its timeout.
#[backroom::action(read_only, roles("admin", "worker"), queued(timeout = "1s"))]
async fn stall(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(ActionResponse::message("Never."))
}

/// Panics.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn explode(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    assert!(parcels.is_empty(), "kaboom");
    Ok(ActionResponse::message("Never."))
}

/// Runs at once.
#[backroom::action(mutating, roles("admin", "worker"))]
async fn touch(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Ok(ActionResponse::message("Touched."))
}

/// Needs an admin's approval.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")))]
async fn guarded(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Ok(ActionResponse::message("Guarded."))
}

/// Whether `Flip` needs approval now.
static FLIPPED: AtomicBool = AtomicBool::new(false);

/// A queued action whose approval policy a deploy can change ([`FLIPPED`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Flip;

impl Action for Flip {
    type Input = Plan;

    fn name(&self) -> &'static str {
        "flip"
    }
    fn label(&self) -> &'static str {
        "Flip"
    }
    fn description(&self) -> &'static str {
        "A queued action whose policy changes."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        if FLIPPED.load(Ordering::SeqCst) {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "worker"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new())
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        input: Plan,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            bump(format!("{}:body", input.scenario));
            Ok(ActionResponse::message("Flipped."))
        })
    }
}

impl ModelAction<Parcel> for Flip {}

// --- Fixtures --------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// `n` parcels owned by `owner`, named `p1`..`pn`.
async fn parcels(app: &Application, n: usize, owner: &str) -> Vec<Parcel> {
    let owner = owner.to_owned();
    app.scope(async move || {
        let mut made = Vec::new();
        for index in 1..=n {
            made.push(
                create!(Parcel {
                    name: format!("p{index}"),
                    status: "open",
                    owner: owner.as_str(),
                })
                .await?,
            );
        }
        Ok::<_, laravel::Error>(made)
    })
    .await
    .expect("parcels created")
}

fn ids(parcels: &[Parcel]) -> Vec<String> {
    parcels.iter().map(|parcel| parcel.id.to_string()).collect()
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

async fn quota(app: &Application, actor_id: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'runs' AND actor_id = '{actor_id}'"),
    )
    .await
}

async fn audit_count(app: &Application, event: &str, record: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}' AND record_id = '{record}'"),
    )
    .await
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

/// Ages a run's columns (`dispatched_at`, `heartbeat_at`, `start_by`) by `seconds`.
async fn age(app: &Application, id: &str, column: &'static str, seconds: i64) {
    let id = id.to_owned();
    app.scope(async move || {
        let at = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(seconds))?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(laravel::db::Values::new().set(column, at))
            .await
    })
    .await
    .expect("run aged");
}

// --- Enqueue, HTTP, and the happy path ---------------------------------------------------------

#[laravel::test(app = app)]
async fn a_queued_request_answers_202_with_location_and_runs_as_the_requester(app: Application) {
    let made = parcels(&app, 3, "team").await;
    let raw = common::token(&app, "agent:http", ActorKind::Agent, &["worker"]).await;

    let schema = app.get(format!("{API}/schema")).token(&raw).await;
    schema.assert_ok();
    let manifest = schema.json();
    let actions = manifest["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "parcels")
        .expect("parcels in the manifest")["actions"]
        .clone();
    let entry = |name: &str| {
        actions
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["name"] == name)
            .cloned()
    };
    assert_eq!(entry("sweep").unwrap()["queued"], json!({ "timeout_seconds": 600 }));
    assert_eq!(entry("stall").unwrap()["queued"], json!({ "timeout_seconds": 1 }));
    assert_eq!(entry("touch").unwrap()["queued"], Value::Null);

    let response = app
        .post(format!("{API}/resources/parcels/actions/sweep"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "http" } }))
        .await;
    response.assert_status(202);
    let body = response.json();
    assert_eq!(body["status"], "queued");
    let run_id = body["run_id"].as_str().expect("a run id").to_owned();
    assert!(body["queued_at"].is_string());
    assert_eq!(
        response.header("location"),
        Some(format!("{API}/runs/{run_id}").as_str())
    );

    // On `sync` the run already ran, inline after the enqueue committed.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&raw).await;
    shown.assert_ok();
    let run = shown.json()["data"].clone();
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(
        run["progress"],
        json!({ "total": 3, "done": 3, "failed": 0, "skipped": 0 })
    );
    assert_eq!(run["requested_by"], "agent:http");
    assert_eq!(run["requested_by_kind"], "agent");
    assert_eq!(run["target_count"], 3);
    assert_eq!(run["target_ids"], json!(ids(&made)));
    assert_eq!(run["result"]["message"], "Swept 3 parcels.");
    assert_eq!(run["result"]["data"], json!({ "batch": "b-7" }));
    assert_eq!(run["note"], "Sweeping.");
    assert_eq!(run["result_withheld"], false);
    assert_eq!(run["can_cancel"], false);
    assert_eq!(run["error"], Value::Null);
    assert!(run["started_at"].is_string() && run["finished_at"].is_string());
    assert_eq!(statuses(&app, &made).await, ["swept", "swept", "swept"]);
    assert_eq!(counted("http:body"), 1);
    assert_eq!(
        LOCKS.lock().unwrap().get("http").copied(),
        Some(Some(false)),
        "a queued body's targets are unlocked snapshots"
    );

    // Audit rows carry counts, never ids, reasons, or messages.
    assert_eq!(audit_count(&app, "action.queued", &run_id).await, 1);
    assert_eq!(audit_count(&app, "action.executed", &run_id).await, 1);
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let audit = app.get(format!("{API}/audit?resource=parcels")).token(&admin).await;
    audit.assert_ok();
    let rows: Vec<Value> = audit.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["record_id"] == run_id.as_str())
        .cloned()
        .collect();
    let queued = rows
        .iter()
        .find(|row| row["event"] == "action.queued")
        .expect("queued row");
    assert_eq!(queued["outcome"], "queued");
    assert_eq!(queued["before"], json!({ "target_count": 3, "has_query": false }));
    let executed = rows
        .iter()
        .find(|row| row["event"] == "action.executed")
        .expect("executed row");
    assert_eq!(executed["outcome"], "ok");
    assert_eq!(
        executed["after"],
        json!({ "status": "succeeded", "done": 3, "failed": 0, "skipped": 0, "error_code": null })
    );
    let text = serde_json::to_string(&rows).unwrap();
    for id in ids(&made) {
        assert!(
            !text.contains(&format!("\"{id}\"")),
            "no target id in the audit rows: {text}"
        );
    }
    assert!(!text.contains("Swept"), "no result message in the audit rows");

    assert_eq!(quota(&app, "agent:http").await, 0, "the quota returns to 0");

    // The list: metadata only.
    let listed = app.get(format!("{API}/runs")).token(&raw).await;
    listed.assert_ok();
    let page = listed.json();
    assert_eq!(page["page"], 1);
    assert_eq!(page["per_page"], 20);
    assert_eq!(page["has_more"], false);
    let row = &page["data"][0];
    assert_eq!(row["id"], run_id.as_str());
    assert_eq!(row["result"], Value::Null);
    assert_eq!(row["note"], Value::Null);
    assert_eq!(row["target_ids"], Value::Null);
    assert_eq!(row["outcomes"], Value::Null);
    let active = app.get(format!("{API}/runs?status=active")).token(&raw).await;
    assert_eq!(active.json()["data"], json!([]));
    let done = app
        .get(format!("{API}/runs?status=done&resource=parcels"))
        .token(&raw)
        .await;
    assert_eq!(done.json()["data"].as_array().unwrap().len(), 1);
    app.get(format!("{API}/runs?status=nope"))
        .token(&raw)
        .await
        .assert_status(422);
    app.get(format!("{API}/runs?per_page=101"))
        .token(&raw)
        .await
        .assert_status(422);
}

#[laravel::test(app = app)]
async fn a_replay_answers_the_run_and_creates_nothing(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token(&app, "agent:replayer", ActorKind::Agent, &["worker"]).await;
    let send = |key: &str, scenario: &str| {
        app.post(format!("{API}/resources/parcels/actions/sweep"))
            .token(&raw)
            .json(json!({ "target_ids": ids(&made), "input": { "scenario": scenario }, "idempotency_key": key }))
    };
    let first = send("sweep-1", "replay").await;
    first.assert_status(202);
    let run_id = first.json()["run_id"].as_str().unwrap().to_owned();

    let again = send("sweep-1", "replay").await;
    again.assert_status(202);
    let replayed = again.json();
    assert_eq!(replayed["run_id"], run_id.as_str());
    assert_eq!(replayed["status"], "succeeded", "a replay carries the run's status now");
    assert_eq!(replayed["run"]["id"], run_id.as_str());
    assert_eq!(replayed["run"]["result"]["message"], "Swept 2 parcels.");
    assert_eq!(counted("replay:body"), 1, "a replay runs nothing");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);

    send("sweep-1", "different").await.assert_status(409);
    send(&"k".repeat(129), "replay").await.assert_status(422);

    // A replay at a full quota answers the receipt; a new request is `429` and audited denied.
    app.scope(async || {
        laravel::db::table("backroom_quotas")
            .filter(col("actor_id").eq("agent:replayer") & col("name").eq("runs"))
            .update(values! { count: 20_i64 })
            .await
    })
    .await
    .unwrap();
    send("sweep-1", "replay").await.assert_status(202);
    let full = send("sweep-2", "replay").await;
    full.assert_status(429);
    assert_eq!(full.json()["error"]["code"], "too_many_runs");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'action.requested' AND outcome = 'denied'"
        )
        .await,
        1
    );
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = 'sweep-2'"
        )
        .await,
        0,
        "the refused request's claim rolled back"
    );
}

#[laravel::test(app = app)]
async fn bodies_that_time_out_or_panic_fail_and_release_the_quota(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let (timed_out, panicked) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("failer").role("worker")).await?.acting;
            let slow = bot.run(stall, keys(&made), NoInput {}).await?.queued()?;
            let boom = bot.run(explode, keys(&made), NoInput {}).await?.queued()?;
            Ok::<_, BackroomError>((bot.runs().get(&slow.run_id).await?, bot.runs().get(&boom.run_id).await?))
        })
        .await
        .unwrap();
    assert_eq!(timed_out.status, RunStatus::Failed);
    assert_eq!(timed_out.error.as_ref().unwrap().code, "timed_out");
    assert_eq!(panicked.status, RunStatus::Failed);
    assert_eq!(panicked.error.as_ref().unwrap().code, "panicked");
    assert_eq!(quota(&app, "agent:failer").await, 0);
}

// --- Start checks --------------------------------------------------------------------------

/// Queues `action` as `acting` with the queue faked, applies `change`, then delivers the job.
async fn queue_then_start<A>(
    acting: &Acting,
    action: A,
    targets: Keys<Parcel>,
    input: Plan,
    change: impl AsyncFnOnce(),
) -> BackroomResult<Run>
where
    A: ModelAction<Parcel>,
    A::Input: serde::Serialize + From<Plan>,
{
    let queue = laravel::queue::fake();
    let receipt = acting.run(action, targets, A::Input::from(input)).await?.queued()?;
    let run = runs::find(&receipt.run_id).await?.expect("queued");
    assert_eq!(run.status, RunStatus::Queued);
    change().await;
    drop(queue);
    runs::execute(&receipt.run_id).await?;
    Ok(runs::find(&receipt.run_id).await?.expect("run"))
}

#[laravel::test(app = app)]
async fn start_checks_run_as_the_requester_now(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let worker = common::user(&app, "worker@example.com", "worker").await;
    let worker_id = worker.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;

        // (a) The token was revoked.
        let bot = panel.mint(Token::agent("revoked").role("worker")).await?;
        let token_id = bot.record.id.clone();
        let panel_a = panel.clone();
        let run = queue_then_start(&bot.acting, sweep, keys(&made), plan("start-a"), async move || {
            panel_a.revoke(&token_id).await.unwrap();
        })
        .await?;
        assert_eq!(run.status, RunStatus::Denied, "revoked token");
        assert_eq!(counted("start-a:body"), 0);

        // (b) The person lost the role.
        let person = panel.user(worker_id).await?;
        let run = queue_then_start(&person, sweep, keys(&made), plan("start-b"), async move || {
            laravel::db::table("users")
                .filter(col("id").eq(worker_id))
                .update(values! { role: "viewer" })
                .await
                .unwrap();
        })
        .await?;
        assert_eq!(run.status, RunStatus::Denied, "role removed");
        assert_eq!(counted("start-b:body"), 0);
        laravel::db::table("users")
            .filter(col("id").eq(worker_id))
            .update(values! { role: "worker" })
            .await?;

        // (c) A target left the requester's scope.
        let bot = panel.mint(Token::agent("scoped").role("worker")).await?.acting;
        let moved = made[1].id;
        let run = queue_then_start(&bot, sweep, keys(&made), plan("start-c"), async move || {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(moved))
                .update(values! { owner: "other" })
                .await
                .unwrap();
        })
        .await?;
        assert_eq!(run.status, RunStatus::Denied, "target out of scope");
        assert_eq!(counted("start-c:body"), 0);
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(moved))
            .update(values! { owner: "team" })
            .await?;

        // (d) `can_run` refuses a target now.
        let locked = made[0].id;
        let run = queue_then_start(&bot, sweep, keys(&made), plan("start-d"), async move || {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(locked))
                .update(values! { status: "locked" })
                .await
                .unwrap();
        })
        .await?;
        assert_eq!(run.status, RunStatus::Denied, "can_run refusal");
        assert_eq!(
            run.error_json.as_deref().map(|text| text.contains("forbidden")),
            Some(true)
        );
        assert_eq!(counted("start-d:body"), 0);
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(locked))
            .update(values! { status: "open" })
            .await?;

        // (f) The action needs approval now.
        let run = queue_then_start(&bot, Flip, keys(&made), plan("start-f"), async || {
            FLIPPED.store(true, Ordering::SeqCst);
        })
        .await?;
        FLIPPED.store(false, Ordering::SeqCst);
        assert_eq!(run.status, RunStatus::Denied, "now needs approval");
        assert_eq!(counted("start-f:body"), 0);

        // Nothing changed: the run starts.
        let run = queue_then_start(&bot, sweep, keys(&made), plan("start-ok"), async || {}).await?;
        assert_eq!(run.status, RunStatus::Succeeded);
        assert_eq!(counted("start-ok:body"), 1);

        // The reconciler finds nothing left to end: each refusal was the one terminal transition.
        assert_eq!(runs::reconcile().await?, runs::Reconciled::default());
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();

    // Each refusal wrote one `denied` row, and every quota is back to 0.
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'action.executed' AND outcome = 'denied'"
        )
        .await,
        5
    );
    for actor in ["agent:revoked", "agent:scoped"] {
        assert_eq!(quota(&app, actor).await, 0, "{actor}");
    }
}

#[laravel::test(app = app)]
async fn start_checks_over_http_refuse_a_revoked_token(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:http-revoked", ActorKind::Agent, &["worker"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/sweep"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "http-revoked" } }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    let pending = app.get(format!("{API}/runs/{run_id}")).token(&raw).await.json();
    assert_eq!(pending["data"]["status"], "queued");
    assert_eq!(pending["data"]["can_cancel"], true);
    drop(queue);
    let id = run_id.clone();
    app.scope(async move || {
        let token = backroom::security::tokens::authenticate(
            &laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel"),
            &raw,
        )
        .await?;
        backroom::security::tokens::revoke_trusted(token.token_id.as_deref().unwrap()).await?;
        runs::execute(&id).await
    })
    .await
    .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Denied);
    assert_eq!(counted("http-revoked:body"), 0);
}

#[laravel::test(app = app)]
async fn a_read_only_token_runs_read_only_actions_only(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token_with(&app, "agent:reader", ActorKind::Agent, &["worker"], true).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/report"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "reader" } }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    let run = app.get(format!("{API}/runs/{run_id}")).token(&raw).await.json()["data"].clone();
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "Counted 2.", "its own read-only output");
    assert_eq!(run["result"]["download"]["url"], "/reports/parcels.csv");
    assert_eq!(run["can_cancel"], false, "read-only callers can't cancel");

    app.post(format!("{API}/resources/parcels/actions/sweep"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "reader-sweep" } }))
        .await
        .assert_status(403);
    assert_eq!(counted("reader-sweep:body"), 0);
}

#[laravel::test(app = app)]
async fn deferred_identity_applies_to_queued_and_gated_requests_only(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let ops = common::user(&app, "ops@example.com", "worker").await;
    let ops_id = ops.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let fixed = panel.acting_as(Actor::human("ops").roles(["worker"]));
        let touched = fixed.run(touch, keys(&made), NoInput {}).await?.completed()?;
        assert_eq!(
            touched.message.as_deref(),
            Some("Touched."),
            "immediate actions run as today"
        );
        let queued = fixed.run(sweep, keys(&made), plan("fixed")).await;
        assert!(matches!(queued, Err(BackroomError::Forbidden(_))), "{queued:?}");
        let gated = fixed.run(guarded, keys(&made), NoInput {}).await;
        assert!(matches!(gated, Err(BackroomError::Forbidden(_))), "{gated:?}");
        assert_eq!(counted("fixed:body"), 0);

        // A session user the resolver re-resolves may queue.
        let person = panel.user(ops_id).await?;
        let receipt = person.run(sweep, keys(&made), plan("resolvable")).await?.queued()?;
        assert_eq!(person.runs().get(&receipt.run_id).await?.status, RunStatus::Succeeded);
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 0);
}

// --- The chunk fence -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_reconciler_ends_a_run_and_its_worker_writes_nothing_more(app: Application) {
    let made = parcels(&app, 4, "team").await;
    // Before chunk 2 the heartbeat is 61 s old and the reconciler ends the run `worker_lost`.
    on("lost", |index| async move {
        if index == 1 {
            let at = laravel::now()
                .timestamp()
                .checked_sub(laravel::time::SignedDuration::from_secs(61))
                .unwrap();
            laravel::db::table("backroom_runs")
                .filter(col("status").eq("running"))
                .update(values! { heartbeat_at: at })
                .await
                .unwrap();
            let done = runs::reconcile().await.unwrap();
            assert_eq!(done.worker_lost, 1);
        }
    });
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("lost").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(sweep, keys(&made), plan("lost")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error_json.as_deref().unwrap().contains("worker_lost"));
    assert_eq!(counted("lost:f"), 1, "the fence matched nothing: chunk 2's f never ran");
    assert_eq!(run.progress_done, 2, "the committed chunk's counts survive the worker");
    assert_eq!(
        statuses(&app, &parcels_of(&app, &run).await).await,
        ["swept", "swept", "open", "open"]
    );
    assert_eq!(
        audit_count(&app, "action.executed", &run_id).await,
        1,
        "one terminal transition"
    );
    assert_eq!(quota(&app, "agent:lost").await, 0);
    // The ended run keeps its input until `backroom:prune` deletes the run.
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&run.input_json).unwrap(),
        json!({ "scenario": "lost" })
    );
}

async fn parcels_of(app: &Application, run: &Run) -> Vec<Parcel> {
    let ids: Vec<i64> = run.target_ids().iter().map(|id| id.parse().unwrap()).collect();
    app.scope(async move || {
        let mut found = Parcel::query().filter(Parcel::id.is_in(ids)).get().await?;
        found.sort_by_key(|parcel| parcel.id);
        Ok::<_, laravel::Error>(found)
    })
    .await
    .unwrap()
}

#[laravel::test(app = app)]
async fn cancel_while_running_stops_before_the_next_chunk(app: Application) {
    let made = parcels(&app, 4, "team").await;
    on("cancel-running", |index| async move {
        if index == 1 {
            let panel = backroom::panel().await.unwrap();
            let bot = panel
                .mint(Token::agent("cancel-running").role("worker"))
                .await
                .unwrap()
                .acting;
            let run = Run::query()
                .filter(Run::status.eq(RunStatus::Running))
                .first()
                .await
                .unwrap()
                .unwrap();
            let view = bot.runs().cancel(&run.id).await.unwrap();
            assert_eq!(view.status, RunStatus::Running);
            assert!(view.cancel_requested_at.is_some());
        }
    });
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("cancel-running").role("worker")).await?.acting;
            Ok::<_, BackroomError>(
                bot.run(sweep, keys(&made), plan("cancel-running"))
                    .await?
                    .queued()?
                    .run_id,
            )
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(counted("cancel-running:f"), 1, "Cancelled before chunk 2's f");
    assert_eq!(run.progress_done, 2);
    assert_eq!(audit_count(&app, "run.cancelled", &run_id).await, 1);
    assert_eq!(audit_count(&app, "action.executed", &run_id).await, 1);
    assert_eq!(quota(&app, "agent:cancel-running").await, 0);
}

#[laravel::test(app = app)]
async fn a_role_removed_between_chunks_cancels_the_run(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let worker = common::user(&app, "shifty@example.com", "worker").await;
    let worker_id = worker.id;
    on("demoted", move |index| async move {
        if index == 1 {
            laravel::db::table("users")
                .filter(col("id").eq(worker_id))
                .update(values! { role: "viewer" })
                .await
                .unwrap();
        }
    });
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let person = panel.user(worker_id).await?;
            Ok::<_, BackroomError>(person.run(sweep, keys(&made), plan("demoted")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Cancelled);
    assert!(run.error_json.as_deref().unwrap().contains("no longer authorized"));
    assert_eq!(counted("demoted:f"), 1);
}

/// A grant a fence refused stays refused for the rest of the run, even when the body
/// goes on and the mode is lifted again, and the run fails.
#[laravel::test(app = app)]
async fn a_grant_refused_at_a_fence_latches_and_fails_the_run(app: Application) {
    let made = parcels(&app, 6, "team").await;
    let owner = common::user(&app, "owner@example.com", "worker").await;
    let owner_id = owner.id;
    let owner_key = format!("user:{}", owner.id);
    let set_mode = move |mode: &'static str| {
        let owner_key = owner_key.clone();
        async move {
            laravel::db::table("backroom_tokens")
                .filter(col("on_behalf_of").eq(owner_key))
                .update(values! { access_mode: mode })
                .await
                .unwrap();
        }
    };
    let targets = keys(&made);
    on("latched", move |index| {
        let set_mode = set_mode.clone();
        async move {
            match index {
                // Lowered: a destructive action now waits for the owner, which this run wasn't granted.
                1 => set_mode("standard").await,
                // Lifted again: the refusal still holds.
                2 => set_mode("full").await,
                _ => {}
            }
        }
    });
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let agent = panel
                .mint(
                    Token::delegated(owner.id, "tolerant")
                        .roles(["worker"])
                        .mode(AccessMode::Full),
                )
                .await?
                .acting;
            Ok::<_, BackroomError>(agent.run(tolerant, targets, plan("latched")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert!(
        run.error_json
            .as_deref()
            .unwrap_or_default()
            .contains("approval_required"),
        "{run:?}"
    );
    assert_eq!(counted("latched:f"), 1, "only the first chunk wrote");
    assert_eq!(counted("latched:refused"), 2);
    assert_eq!(
        statuses(&app, &made).await,
        ["swept", "swept", "open", "open", "open", "open"]
    );
    // The run's final audit row names the owner and the mode last checked.
    let ended = run_id.clone();
    let rows: Vec<(Option<String>, Option<String>)> = app
        .scope(async move || {
            let owners = laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("action.executed") & col("record_id").eq(ended.clone()))
                .pluck::<Option<String>>("on_behalf_of")
                .await?;
            let modes = laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("action.executed") & col("record_id").eq(ended))
                .pluck::<Option<String>>("access_mode")
                .await?;
            Ok::<_, laravel::Error>(owners.into_iter().zip(modes).collect())
        })
        .await
        .unwrap();
    assert_eq!(
        rows,
        vec![(Some(format!("user:{owner_id}")), Some("standard".to_owned()))]
    );
}

/// The latched refusal wins over a body that panics after handling it.
#[laravel::test(app = app)]
async fn a_latched_grant_refusal_outranks_a_later_panic(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let owner = common::user(&app, "owner@example.com", "worker").await;
    let owner_key = format!("user:{}", owner.id);
    on("latched-panic", move |index| {
        let owner_key = owner_key.clone();
        async move {
            if index == 1 {
                laravel::db::table("backroom_tokens")
                    .filter(col("on_behalf_of").eq(owner_key))
                    .update(values! { access_mode: "standard" })
                    .await
                    .unwrap();
            }
        }
    });
    let targets = keys(&made);
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let agent = panel
                .mint(
                    Token::delegated(owner.id, "tolerant")
                        .roles(["worker"])
                        .mode(AccessMode::Full),
                )
                .await?
                .acting;
            Ok::<_, BackroomError>(
                agent
                    .run(tolerant, targets, plan("latched-panic"))
                    .await?
                    .queued()?
                    .run_id,
            )
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = run.error_json.as_deref().unwrap_or_default();
    assert!(
        error.contains("approval_required") && !error.contains("panicked"),
        "{run:?}"
    );
}

#[laravel::test(app = app)]
async fn a_target_that_left_the_scope_is_skipped_and_never_written(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let moved = made[2].id;
    on("skip-scope", move |index| async move {
        if index == 1 {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(moved))
                .update(values! { owner: "other" })
                .await
                .unwrap();
        }
    });
    let targets = keys(&made);
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("skipper").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(sweep, targets, plan("skip-scope")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!((run.progress_done, run.progress_skipped), (3, 1));
    assert_eq!(statuses(&app, &made).await, ["swept", "swept", "open", "swept"]);

    // The requester no longer sees the moved target: its id and its skip are hidden from it, and
    // the skip counts without a reason it may not see.
    let raw_view = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("skipper").role("worker")).await?.acting;
            bot.runs().get(&run_id).await
        })
        .await
        .unwrap();
    assert_eq!(raw_view.outcomes.as_ref().unwrap().skipped, Vec::new());
    assert!(!raw_view.target_ids.as_ref().unwrap().contains(&moved.to_string()));
    assert_eq!(raw_view.skips.iter().map(|skip| skip.count).sum::<u64>(), 1);
    assert!(raw_view.result_withheld, "it lost scope over a target: output withheld");
}

#[laravel::test(app = app)]
async fn busy_after_f_started_rolls_the_chunk_back_and_fails_the_run(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("busy").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(sweep, keys(&made), plan("chunk-busy")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(counted("chunk-busy:f"), 2, "chunk 2's f ran once, never retried");
    assert_eq!(run.progress_done, 2, "no progress for the rolled-back chunk");
    assert_eq!(
        statuses(&app, &parcels_of(&app, &run).await).await,
        ["swept", "swept", "open", "open"]
    );
}

#[laravel::test(app = app)]
async fn an_after_commit_error_after_a_chunk_committed_counts_the_chunk(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let targets = keys(&made);
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("mailer").role("worker")).await?.acting;
            Ok::<_, BackroomError>(
                bot.run(sweep, targets, plan("chunk-after-commit"))
                    .await?
                    .queued()?
                    .run_id,
            )
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "the body went on");
    assert_eq!(run.progress_done, 4);
    assert_eq!(counted("chunk-after-commit:f"), 2);
    assert_eq!(statuses(&app, &made).await, ["swept", "swept", "swept", "swept"]);
}

#[laravel::test(app = app)]
async fn apply_in_the_rescrape_pattern(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let (bad, fresh, locked) = (made[0].id, made[1].id, made[3].id);
    app.scope(async move || {
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(bad))
            .update(values! { name: "bad" })
            .await
    })
    .await
    .unwrap();
    // Between phase 1 and the write, `can_run` starts refusing one parcel.
    on("rescrape", move |_| async move {
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(locked))
            .update(values! { status: "locked" })
            .await
            .unwrap();
    });
    let view = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("scraper").role("worker")).await?.acting;
            let run_id = bot.run(rescrape, keys(&made), plan("rescrape")).await?.queued()?.run_id;
            bot.runs().get(&run_id).await
        })
        .await
        .unwrap();
    assert_eq!(view.status, RunStatus::Succeeded);
    assert_eq!(
        (view.progress.done, view.progress.failed, view.progress.skipped),
        (2, 1, 1),
        "phase-1 failures stay failed, re-check failures are skipped"
    );
    let outcomes = view.outcomes.clone().unwrap();
    assert_eq!(outcomes.failed.len(), 1);
    assert_eq!(outcomes.failed[0].id, bad.to_string());
    assert_eq!(
        outcomes.failed[0].reason.as_deref(),
        Some("The source was unreachable."),
        "failure reasons go to the entitled requester"
    );
    assert_eq!(outcomes.skipped.len(), 1);
    assert_eq!(outcomes.skipped[0].id, locked.to_string());
    assert_eq!(outcomes.skipped[0].reason_code, "refused");
    assert_eq!(outcomes.skipped[0].reason.as_deref(), Some("This parcel is locked."));
    assert_eq!(view.skips.len(), 1);
    assert_eq!(view.skips[0].count, 1);
    let name = app
        .scope(async move || Parcel::query().filter(Parcel::id.eq(fresh)).first().await)
        .await
        .unwrap()
        .map(|parcel| parcel.name);
    assert_eq!(name.as_deref(), Some("p2-fresh"));
    let unchanged = app
        .scope(async move || Parcel::query().filter(Parcel::id.eq(locked)).first().await)
        .await
        .unwrap()
        .map(|parcel| parcel.name);
    assert_eq!(unchanged.as_deref(), Some("p4"), "a skipped target is never written");
}

// --- Durable dispatch and the reconciler -----------------------------------------------------

#[laravel::test(app = app)]
async fn a_lost_push_is_dispatched_again_and_runs_once(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token(&app, "agent:durable", ActorKind::Agent, &["worker"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/report"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "durable" } }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    assert_eq!(queue.pushed::<runs::RunJob>().len(), 1);

    // Not overdue yet: nothing happens.
    let early = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(early.redispatched, 0);

    // The push was lost: two minutes later the reconciler pushes again (`dispatch_seq` 2).
    age(&app, &run_id, "dispatched_at", 121).await;
    let again = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(again.redispatched, 1);
    assert_eq!(queue.pushed::<runs::RunJob>().len(), 2);
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.dispatch_seq, 2);
    // The next re-dispatch waits four minutes.
    age(&app, &run_id, "dispatched_at", 200).await;
    assert_eq!(
        app.scope(async || runs::reconcile().await).await.unwrap().redispatched,
        0
    );

    // Both deliveries arrive: the first claims, the second updates nothing.
    drop(queue);
    let id = run_id.clone();
    app.scope(async move || {
        runs::execute(&id).await?;
        runs::execute(&id).await
    })
    .await
    .unwrap();
    assert_eq!(counted("durable:body"), 1, "one execution");
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.attempt, 1);
    assert_eq!(quota(&app, "agent:durable").await, 0);
}

#[laravel::test(app = app)]
async fn a_run_past_its_deadline_never_starts(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:late", ActorKind::Agent, &["worker"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/report"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "late" } }))
        .await;
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    drop(queue);
    age(&app, &run_id, "start_by", 1).await;
    let id = run_id.clone();
    app.scope(async move || runs::execute(&id).await).await.unwrap();
    assert_eq!(
        run_row(&app, &run_id).await.status,
        RunStatus::Queued,
        "a late delivery claims nothing"
    );
    let swept = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(swept.not_started, 1);
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error_json.as_deref().unwrap().contains("not_started"));
    assert_eq!(counted("late:body"), 0);
    assert_eq!(quota(&app, "agent:late").await, 0);
    assert_eq!(audit_count(&app, "action.executed", &run_id).await, 1);
}

#[laravel::test(app = app)]
async fn a_fresh_heartbeat_beats_the_sweep(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:fresh", ActorKind::Agent, &["worker"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/report"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "fresh" } }))
        .await;
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    drop(queue);
    // A worker claimed it; its heartbeat looks 61 s old when the sweep reads it.
    let id = run_id.clone();
    app.scope(async move || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(61))?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id.clone()))
            .update(values! { status: "running", attempt: 1_i64, heartbeat_at: old })
            .await?;
        let refreshed = id.clone();
        let done = backroom::testing::reconcile_with(async move || {
            laravel::db::table("backroom_runs")
                .filter(col("id").eq(refreshed))
                .update(values! { heartbeat_at: laravel::now().timestamp() })
                .await
                .unwrap();
        })
        .await?;
        assert_eq!(done.worker_lost, 0, "the sweep's update matched nothing");
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    assert_eq!(
        run_row(&app, &run_id).await.status,
        RunStatus::Running,
        "the run continues"
    );
}

// --- One terminal transition, cancel, and ownership ------------------------------------------

#[laravel::test(app = app)]
async fn cancel_a_queued_run_then_its_delivery_runs_nothing(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:canceller", ActorKind::Agent, &["worker"]).await;
    let other = common::token(&app, "agent:stranger", ActorKind::Agent, &["admin"]).await;
    let reader = common::token_with(&app, "user:9", ActorKind::Human, &["admin"], true).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/report"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "cancel-queued" } }))
        .await;
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    drop(queue);

    app.post(format!("{API}/runs/{run_id}/cancel"))
        .token(&other)
        .await
        .assert_status(404);
    app.post(format!("{API}/runs/{run_id}/cancel"))
        .token(&reader)
        .await
        .assert_status(403);
    let cancelled = app.post(format!("{API}/runs/{run_id}/cancel")).token(&raw).await;
    cancelled.assert_status(202);
    assert_eq!(cancelled.json()["data"]["status"], "cancelled");
    app.post(format!("{API}/runs/{run_id}/cancel"))
        .token(&raw)
        .await
        .assert_status(409);

    let id = run_id.clone();
    app.scope(async move || runs::execute(&id).await).await.unwrap();
    assert_eq!(counted("cancel-queued:body"), 0);
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(run.cancel_requested_by_id.as_deref(), Some("agent:canceller"));
    assert_eq!(audit_count(&app, "action.executed", &run_id).await, 1);
    assert_eq!(
        audit_count(&app, "run.cancelled", &run_id).await,
        2,
        "one accepted, one denied"
    );
    assert_eq!(quota(&app, "agent:canceller").await, 0);
    // Reconciling afterwards changes nothing.
    let done = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(done, runs::Reconciled::default());
}

/// With the clock frozen, every heartbeat (the claim's, the start check's, each chunk fence's)
/// writes the value the run row already holds. MySQL's `mysql_async` driver (laravel-rust 0.3.0)
/// counts that update as 0 changed rows, which `storage::update_matched` must still read as owned.
#[laravel::test(app = app)]
async fn a_run_whose_heartbeats_land_in_the_same_second_still_succeeds(app: Application) {
    app.freeze_time();
    let made = parcels(&app, 4, "team").await;
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("frozen").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(sweep, keys(&made), plan("frozen")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(counted("frozen:f"), 2, "both chunks passed their fence");
    assert_eq!(run.progress_done, 4);
    assert_eq!(
        statuses(&app, &parcels_of(&app, &run).await).await,
        ["swept", "swept", "swept", "swept"]
    );
}

#[laravel::test(app = app)]
async fn a_cancel_after_the_last_chunk_still_succeeds(app: Application) {
    let made = parcels(&app, 2, "team").await;
    on("late-cancel", |index| async move {
        if index == usize::MAX {
            let panel = backroom::panel().await.unwrap();
            let bot = panel
                .mint(Token::agent("late-cancel").role("worker"))
                .await
                .unwrap()
                .acting;
            let run = Run::query()
                .filter(Run::status.eq(RunStatus::Running))
                .first()
                .await
                .unwrap()
                .unwrap();
            bot.runs().cancel(&run.id).await.unwrap();
        }
    });
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("late-cancel").role("worker")).await?.acting;
            Ok::<_, BackroomError>(bot.run(sweep, keys(&made), plan("late-cancel")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert!(run.cancel_requested_at.is_some());
}

#[laravel::test(app = app)]
async fn ownership_is_kind_and_id(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let human = common::token(&app, "user:42", ActorKind::Human, &["worker"]).await;
    let agent = common::token(&app, "user:42", ActorKind::Agent, &["worker"]).await;
    let service = common::token(&app, "user:42", ActorKind::Service, &["worker"]).await;
    let mut run_ids = Vec::new();
    for (raw, scenario) in [(&human, "own-h"), (&agent, "own-a"), (&service, "own-s")] {
        let response = app
            .post(format!("{API}/resources/parcels/actions/report"))
            .token(raw)
            .json(json!({ "target_ids": ids(&made), "input": { "scenario": scenario }, "idempotency_key": "same" }))
            .await;
        response.assert_status(202);
        run_ids.push(response.json()["run_id"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await,
        3,
        "idempotency keys are per kind and id"
    );
    for (index, raw) in [&human, &agent, &service].into_iter().enumerate() {
        let listed = app.get(format!("{API}/runs")).token(raw).await.json();
        let seen: Vec<&str> = listed["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|run| run["id"].as_str().unwrap())
            .collect();
        assert_eq!(seen, [run_ids[index].as_str()]);
        for (other, run_id) in run_ids.iter().enumerate() {
            let status = app
                .get(format!("{API}/runs/{run_id}"))
                .token(raw)
                .await
                .status()
                .as_u16();
            assert_eq!(status, if other == index { 200 } else { 404 });
        }
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE actor_id = 'user:42'").await,
        3,
        "quotas are per kind and id"
    );
}

#[laravel::test(app = app)]
async fn a_token_whose_kind_changed_cannot_start_the_run(app: Application) {
    let made = parcels(&app, 1, "team").await;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("shapeshift").role("worker")).await?;
        let token_id = bot.record.id.clone();
        let run = queue_then_start(&bot.acting, report, keys(&made), plan("shapeshift"), async move || {
            laravel::db::table("backroom_tokens")
                .filter(col("id").eq(token_id))
                .update(values! { actor_kind: "service" })
                .await
                .unwrap();
        })
        .await?;
        assert_eq!(run.status, RunStatus::Denied);
        assert_eq!(counted("shapeshift:body"), 0);
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
}

// --- Stored output and the viewer projection -------------------------------------------------

#[laravel::test(app = app)]
async fn stored_output_goes_to_the_entitled_requester_only(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let bystander = common::user(&app, "bystander@example.com", "worker").await;
    let (admin_id, bystander_id) = (admin.id, bystander.id);
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("owner").role("worker")).await?.acting;
        let swept = bot.run(sweep, keys(&made), plan("output-sweep")).await?.queued()?;
        let counted_run = bot.run(report, keys(&made), plan("output-report")).await?.queued()?;
        // Standalone actions can't run under an action scope: an unscoped token of the same
        // actor asks for it.
        let unscoped = panel.mint(Token::agent("owner").role("keyless")).await?.acting;
        let standalone = unscoped.run(summary, (), plan("output-summary")).await?.queued()?;

        let own = bot.runs().get(&swept.run_id).await?;
        assert_eq!(own.result.as_ref().unwrap()["message"], "Swept 2 parcels.");
        assert!(!own.result_withheld);

        // A reduced-role token with the same kind and id: metadata only.
        let reduced = panel.mint(Token::agent("owner").role("keyless")).await?.acting;
        let view = reduced.runs().get(&swept.run_id).await?;
        assert!(view.result_withheld && view.result.is_none() && view.note.is_none());
        assert_eq!(view.status, RunStatus::Succeeded);

        // A read-only token with the same kind and id: no mutating output, but read-only output.
        let reader = panel
            .mint(Token::agent("owner").role("worker").read_only())
            .await?
            .acting;
        let view = reader.runs().get(&swept.run_id).await?;
        assert!(view.result_withheld && view.result.is_none());
        let view = reader.runs().get(&counted_run.run_id).await?;
        assert_eq!(view.result.as_ref().unwrap()["download"]["url"], "/reports/parcels.csv");

        // A standalone action's output needs no key readability.
        let keyless = panel.mint(Token::agent("owner").role("keyless")).await?.acting;
        let view = keyless.runs().get(&standalone.run_id).await?;
        assert_eq!(view.result.as_ref().unwrap()["message"], "Summary ready.");

        // Another agent, even an admin, sees nothing; a human admin sees metadata; an unrelated
        // human sees nothing.
        let stranger = panel.mint(common::admin_agent("stranger").await).await?.acting;
        assert!(matches!(
            stranger.runs().get(&swept.run_id).await,
            Err(BackroomError::NotFound)
        ));
        let human_admin = panel.user(admin_id).await?;
        let view = human_admin.runs().get(&swept.run_id).await?;
        assert!(view.result_withheld && view.result.is_none());
        assert_eq!(view.progress.done, 2);
        assert_eq!(view.target_ids.as_ref().unwrap().len(), 2);
        let visible = human_admin
            .runs()
            .list({
                let mut run_query = RunQuery::default();
                run_query.scope = RunScope::Visible;
                run_query
            })
            .await?;
        assert_eq!(visible.data.len(), 3);
        let mine = human_admin.runs().list(RunQuery::default()).await?;
        assert!(mine.data.is_empty(), "`mine` is the default scope");
        let unrelated = panel.user(bystander_id).await?;
        assert!(matches!(
            unrelated.runs().get(&swept.run_id).await,
            Err(BackroomError::NotFound)
        ));
        let listed = unrelated
            .runs()
            .list({
                let mut run_query = RunQuery::default();
                run_query.scope = RunScope::Visible;
                run_query
            })
            .await?;
        assert!(listed.data.is_empty());
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
}

#[laravel::test(app = app)]
async fn a_failed_run_shows_its_code_to_viewers_and_its_message_to_the_requester(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let admin = common::user(&app, "admin2@example.com", "admin").await;
    let admin_id = admin.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("slowpoke").role("worker")).await?.acting;
        let receipt = bot.run(stall, keys(&made), NoInput {}).await?.queued()?;
        let own = bot.runs().get(&receipt.run_id).await?;
        let error = own.error.unwrap();
        assert_eq!(error.code, "timed_out");
        assert!(error.message.is_some());
        let view = panel.user(admin_id).await?.runs().get(&receipt.run_id).await?;
        let error = view.error.unwrap();
        assert_eq!(error.code, "timed_out");
        assert_eq!(
            error.message.as_deref(),
            Some("It failed when it ran."),
            "the message is stored output: others read the generic one"
        );
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
}

// --- Limits ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn prune_leaves_the_runs_quota_alone(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let made = parcels(&app, 1, "team").await;
    let receipt: RunReceipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("pruned").role("worker")).await?.acting;
            bot.run(report, keys(&made), plan("pruned")).await?.queued()
        })
        .await
        .unwrap();
    // The run ended long ago.
    age(&app, &receipt.run_id, "finished_at", 100 * 86_400).await;
    app.command("backroom:prune --days 30").await.assert_successful();
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE actor_id = 'agent:pruned'"
        )
        .await,
        1,
        "the quota row stays"
    );
    app.command("backroom:runs:reconcile").await.assert_successful();
}

#[laravel::test(app = app)]
async fn acting_waits_for_and_lists_runs(app: Application) {
    let made = parcels(&app, 1, "team").await;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("waiter").role("worker")).await?.acting;
        let outcome = bot.run(report, keys(&made), plan("waiter")).await?;
        let ActionOutcome::Queued(receipt) = outcome else {
            panic!("queued");
        };
        let run = bot.runs().wait(&receipt.run_id, Duration::from_secs(5)).await?;
        assert_eq!(run.status, RunStatus::Succeeded);
        let page = bot
            .runs()
            .list({
                let mut run_query = RunQuery::default();
                run_query.status = Some(runs::StatusFilter::Done);
                run_query
            })
            .await?;
        assert_eq!(page.data.len(), 1);
        let request = ActionRequest::targets(ids(&made)).input(json!({ "scenario": "waiter" }));
        let named = bot.resource("parcels").run("report", request).await?.queued()?;
        assert_ne!(named.run_id, receipt.run_id, "an unkeyed request is a new run");
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
}
