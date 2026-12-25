//! Approvals hand off to runs: approving a queued action that needs approval
//! claims it, re-checks it as the requester on the surface it arrived through, admits, inserts a
//! run with the approval frozen on it and dispatches it, all in one transaction; the approval ends
//! `approved` with its `run_id`. The approve reply carries no free-form result; approval views
//! carry counts, the `run` sidecar and the result projection; keyed retries replay through the
//! key ledger whatever path today's policy would choose.
//!
//! It also closes step 2's test gaps: durable dispatch (h) on `sync`, chunk fence (h) and (j), and
//! a thousand targets loading in two statements per load.
//!
//! Jobs run on `sync` (inline after the commit) unless a test fakes the queue and delivers the job
//! itself with `runs::execute`. The `flaky` queue connection is a fault-injecting driver whose
//! pushes fail while [`FLAKY_DOWN`] is set.

use crate::common;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use backroom::approvals::{self, ActionRequest, ApprovalStatus};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{ActionOutcome, Approval, BackroomResult, Keys, ModelAction, PanelRuntime, QueueSpec};
use laravel::db::{Json, col, values};
use laravel::model::{create, model};
use laravel::testing::TestResponse;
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
        // `lead` approves, but its scope is disjoint from the team's parcels.
        Policy::admins()
            .allow(["worker"], Ops::READ | Ops::ACTIONS)
            .scope(["lead"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).eq("leads"))
            .scope(["crew"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).eq("team"))
    }

    fn actions() -> Actions<Self> {
        actions![relabel, stamp, relay, sweep, census, tally, Gate]
    }
}

// --- Scenario plumbing: per-test hooks and counters (tests run concurrently) ----------------

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static COUNTS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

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
    bump_by(key, 1);
}

fn bump_by(key: String, n: usize) {
    *COUNTS.lock().unwrap().entry(key).or_default() += n;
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

/// Requesters for whom every parcel counts as locked (a refusal at approve that leaves the
/// targets' rows, and so their hash, unchanged).
static LOCKED_FOR: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn open_only(ctx: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked")) || LOCKED_FOR.lock().unwrap().contains(&ctx.actor.id))
        .then(|| "This parcel is locked.".to_owned())
}

/// Relabels the parcels in chunks of two, once approved.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    approval(by("admin", "lead")),
    can_run(open_only, Parcel::status)
)]
async fn relabel(parcels: Targets<Parcel>, plan: Plan, progress: Progress) -> backroom::Result<ActionResponse> {
    let scenario = plan.scenario;
    bump(format!("{scenario}:body"));
    progress.total(parcels.len());
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&scenario, index).await;
        let calls = format!("{scenario}:f");
        chunk
            .run(async move |rows: Vec<Parcel>| {
                bump(calls);
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "relabelled" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message(format!("Relabelled {} parcels.", parcels.len())).with_data(json!({ "batch": "r-1" })))
}

/// Stamps the parcels at once, once approved.
#[backroom::action(mutating, roles("admin", "worker", "crew"), approval(by("admin", "lead")))]
async fn stamp(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Stamped {}.", parcels.len()))
        .with_data(json!({ "stamped": parcels.len() }))
        .download("stamps.csv", "/reports/stamps.csv"))
}

/// Queued on the fault-injecting `flaky` connection, once approved.
#[backroom::action(
    read_only,
    roles("admin", "worker"),
    queued(connection = "flaky"),
    approval(by("admin"))
)]
async fn relay(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    bump(format!("{}:body", plan.scenario));
    Ok(ActionResponse::message(format!("Relayed {}.", parcels.len())))
}

/// Sweeps the parcels in chunks of two, without approval.
#[backroom::action(mutating, roles("admin", "worker"), queued)]
async fn sweep(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let scenario = plan.scenario;
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&scenario, index).await;
        let calls = format!("{scenario}:f");
        // A long chunk: its start-of-chunk heartbeat ages past the sweep's cutoff inside `f`.
        let long = scenario.starts_with("long") && index == 0;
        chunk
            .run(async move |rows: Vec<Parcel>| {
                bump(calls);
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "swept" })
                    .await?;
                if long {
                    let at = laravel::now()
                        .timestamp()
                        .checked_sub(laravel::time::SignedDuration::from_secs(61))
                        .map_err(|error| BackroomError::Internal(error.to_string()))?;
                    laravel::db::table("backroom_runs")
                        .filter(col("status").eq("running"))
                        .update(values! { heartbeat_at: at })
                        .await?;
                }
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    hook(&scenario, usize::MAX).await;
    Ok(ActionResponse::message("Swept."))
}

/// Loads every target (read-only), up to all matching.
#[backroom::action(read_only, roles("admin", "worker"), queued, max_targets = 1_000)]
async fn census(ctx: &AdminContext, parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    if backroom::testing::targets_lock(ctx) == Some(false) {
        bump(format!("{}:unlocked", plan.scenario));
    }
    let loaded = parcels.models().await?.len();
    bump_by(format!("{}:loaded", plan.scenario), loaded);
    Ok(ActionResponse::message(format!("Counted {loaded}.")))
}

/// A standalone action: a stored row of a record action renamed to it stands for a deploy that
/// made that action standalone.
#[backroom::action(mutating, roles("admin", "worker"), standalone(Parcel))]
async fn tally(plan: Plan) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Tallied {}.", plan.scenario)))
}

/// Actors whose `gate` requests need approval on every surface.
static GATED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
/// Actors whose `gate` runs `can_run` refuses on MCP.
static REFUSE_MCP: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// A queued action that needs approval on MCP (and for [`GATED`] actors everywhere), and that
/// [`REFUSE_MCP`] actors may not run on MCP.
#[derive(Clone, Copy, Debug, Default)]
pub struct Gate;

impl Action for Gate {
    type Input = Plan;

    fn name(&self) -> &'static str {
        "gate"
    }
    fn label(&self) -> &'static str {
        "Gate"
    }
    fn description(&self) -> &'static str {
        "A queued action whose approval depends on the surface."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if ctx.surface == Surface::Mcp || GATED.lock().unwrap().contains(&ctx.actor.id) {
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
    fn can_run(&self, ctx: &AdminContext, _: &Row) -> Option<Refusal> {
        (ctx.surface == Surface::Mcp && REFUSE_MCP.lock().unwrap().contains(&ctx.actor.id))
            .then(|| Refusal::new("Not on MCP."))
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        input: Plan,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            bump(format!("{}:body", input.scenario));
            Ok(ActionResponse::message("Gated."))
        })
    }
}

impl ModelAction<Parcel> for Gate {}

// --- The fault-injecting queue driver and the resolver ---------------------------------------

/// While set, pushes to the `flaky` connection fail (after the commit that dispatched them).
static FLAKY_DOWN: AtomicBool = AtomicBool::new(false);
/// What the `flaky` connection accepted.
static FLAKY_PUSHED: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Mutex::default);

struct FlakyDriver;

struct NoJob;

impl laravel::queue::ReservedJob for NoJob {
    fn queue(&self) -> &str {
        "default"
    }
    fn payload(&self) -> &str {
        "{}"
    }
    fn attempts(&self) -> u32 {
        1
    }
    async fn renew(&self) -> laravel::Result<laravel::queue::Reservation> {
        Ok(laravel::queue::Reservation::Held)
    }
    async fn delete(&self) -> laravel::Result<laravel::queue::Reservation> {
        Ok(laravel::queue::Reservation::Held)
    }
    async fn release(&self, _: Duration) -> laravel::Result<laravel::queue::Reservation> {
        Ok(laravel::queue::Reservation::Held)
    }
}

impl laravel::queue::Driver for FlakyDriver {
    type Job = NoJob;

    async fn push(&self, _: &str, payload: String, _: Duration) -> laravel::Result<()> {
        if FLAKY_DOWN.load(Ordering::SeqCst) {
            return Err(laravel::Error::msg("the queue is down"));
        }
        FLAKY_PUSHED.lock().unwrap().push(payload);
        Ok(())
    }
    async fn reserve(&self, _: &[String]) -> laravel::Result<Option<NoJob>> {
        Ok(None)
    }
    async fn clear(&self, _: &str) -> laravel::Result<u64> {
        Ok(0)
    }
}

/// Session users the resolver refuses to resolve while one of their runs is `running` (a user
/// store that fails just when a worker re-resolves the requester).
static FAIL_WHILE_RUNNING: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Mutex::default);

async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    if FAIL_WHILE_RUNNING.lock().unwrap().contains(&id) {
        let running = laravel::db::table("backroom_runs")
            .filter(col("requested_by_id").eq(format!("user:{id}")) & col("status").eq("running"))
            .count()
            .await?;
        if running > 0 {
            return Err(laravel::Error::msg("user store unavailable"));
        }
    }
    let user = common::User::find(id).await?;
    Ok(user.map(|user| common::user_roles(&user)))
}

fn app() -> Application {
    app_on(None)
}

/// The app with every dispatch on the `flaky` connection (under test, laravel routes every
/// connection to the default one).
fn flaky_app() -> Application {
    app_on(Some("flaky"))
}

fn app_on(default_queue: Option<&'static str>) -> Application {
    common::configure_with(common::panel().actor_resolver(resolve).discover(module_path!()))
        .with_config(move |config, _| {
            config
                .queue
                .add_connection("flaky", laravel::config::queue::ConnectionConfig::custom("flaky"));
            if let Some(default_queue) = default_queue {
                default_queue.clone_into(&mut config.queue.default);
            }
        })
        .with_services(|app| {
            app.queue().extend("flaky", |_, _| async { Ok(FlakyDriver) });
        })
        .create()
}

// --- Fixtures --------------------------------------------------------------------------------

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

fn human(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

async fn approval_row(app: &Application, id: &str) -> Approval {
    let id = id.to_owned();
    app.scope(async move || approvals::find(&id).await)
        .await
        .expect("approval read")
        .expect("approval exists")
}

async fn quota(app: &Application, actor_id: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'runs' AND actor_id = '{actor_id}'"),
    )
    .await
}

async fn audit_count(app: &Application, event: &str, outcome: &str, record: &str) -> i64 {
    common::count_sql(
        app,
        format!(
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}' AND outcome = '{outcome}' AND record_id = '{record}'"
        ),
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

/// Ages a run's timestamp column by `seconds`.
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

/// Requests `action` on `targets` over HTTP as `raw`; returns the approval ID.
async fn request(app: &Application, raw: &str, action: &str, targets: &[Parcel], body: Value) -> String {
    let mut body = body;
    body["target_ids"] = json!(ids(targets));
    let response = app
        .post(format!("{API}/resources/parcels/actions/{action}"))
        .token(raw)
        .json(body)
        .await;
    response.assert_status(202);
    let receipt = response.json();
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    receipt["approval_id"].as_str().expect("an approval id").to_owned()
}

async fn approve_over_http(app: &Application, raw: &str, id: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(raw)
        .json(json!({ "reason": "ok" }))
        .await
}

// --- The hand-off ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn approving_a_queued_request_hands_it_to_a_run(app: Application) {
    let made = parcels(&app, 3, "team").await;
    let raw = common::token(&app, "agent:handoff", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let body = json!({ "input": { "scenario": "handoff" }, "idempotency_key": "relabel-1" });
    let id = request(&app, &raw, "relabel", &made, body.clone()).await;

    let pending = app.get(format!("{API}/approvals/{id}")).token(&raw).await;
    pending.assert_ok();
    let view = pending.json()["data"].clone();
    assert_eq!(view["status"], "pending");
    assert_eq!(view["target_count"], 3);
    assert_eq!(view["target_ids_truncated"], false);
    assert_eq!(view["run"], Value::Null);
    assert_eq!(view["run_id"], Value::Null);
    assert_eq!(view["result_withheld"], false);
    assert!(
        view.get("target_hashes_json").is_none(),
        "per-target hashes are never serialized"
    );
    let stored = approval_row(&app, &id).await;
    assert_eq!(stored.surface, Some(Surface::Api));
    let hashes: HashMap<String, String> = serde_json::from_str(
        stored
            .target_hashes_json
            .as_deref()
            .expect("per-target hashes at request"),
    )
    .unwrap();
    assert_eq!(hashes.len(), 3);

    // On `sync` the run executes inline once the approve commits.
    let approved = approve_over_http(&app, &admin, &id).await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "approved", "{reply}");
    assert_eq!(reply["decision_kind"], "approved");
    let run_id = reply["run_id"].as_str().expect("the run id").to_owned();
    assert_eq!(
        reply["run"],
        json!({
            "id": run_id,
            "status": "succeeded",
            "progress": { "total": 3, "done": 3, "failed": 0, "skipped": 0 },
        })
    );
    assert_eq!(
        reply["result"],
        Value::Null,
        "the approve reply carries no free-form result"
    );
    assert_eq!(reply["target_count"], 3);
    assert_eq!(statuses(&app, &made).await, ["relabelled", "relabelled", "relabelled"]);
    assert_eq!(counted("handoff:body"), 1);
    assert_eq!(counted("handoff:f"), 2);

    // Frozen on the run: provenance, the approved hashes, and a key that can't collide.
    let run = run_row(&app, &run_id).await;
    let approval = approval_row(&app, &id).await;
    assert_eq!(approval.status, ApprovalStatus::Approved);
    assert_eq!(approval.run_id.as_deref(), Some(run_id.as_str()));
    assert!(approval.decided_at.is_some());
    assert_eq!(run.idempotency_key, format!("approval:{id}"));
    assert_eq!(run.approval_id.as_deref(), Some(id.as_str()));
    assert_eq!(run.approved_by_kind, Some(ActorKind::Human));
    assert_eq!(run.approved_by_id.as_deref(), Some("user:1"));
    assert!(run.approved_at.is_some());
    assert_eq!(run.requested_by_kind, ActorKind::Agent);
    assert_eq!(run.requested_by_id, "agent:handoff");
    assert_eq!(run.surface, Surface::Api, "the requester's surface, not the approver's");
    assert_eq!(Some(run.trace_id.clone()), approval.trace_id);
    assert_eq!(
        serde_json::from_str::<Vec<String>>(run.approver_roles_json.as_deref().unwrap()).unwrap(),
        ["admin", "lead"]
    );
    assert_eq!(run.approved_target_etag.as_deref(), Some(approval.target_etag.as_str()));
    assert_eq!(run.target_hashes_json, approval.target_hashes_json);
    assert_eq!(run.request_hash, approval.request_hash);
    assert_eq!(run.target_ids(), ids(&made));

    // Audit: the hand-off with counts, the run's own rows, once each.
    assert_eq!(audit_count(&app, "approval.approved", "ok", &id).await, 1);
    assert_eq!(audit_count(&app, "action.queued", "queued", &run_id).await, 1);
    assert_eq!(audit_count(&app, "action.executed", "ok", &run_id).await, 1);
    let audit = app.get(format!("{API}/audit?resource=parcels")).token(&admin).await;
    audit.assert_ok();
    let rows = audit.json()["data"].as_array().unwrap().clone();
    let handed = rows
        .iter()
        .find(|row| row["event"] == "approval.approved")
        .expect("approval.approved row");
    assert_eq!(handed["after"], json!({ "run_id": run_id, "target_count": 3 }));
    assert_eq!(handed["approved_by_id"], "user:1");
    let executed = rows
        .iter()
        .find(|row| row["event"] == "action.executed" && row["record_id"] == run_id.as_str())
        .expect("action.executed row");
    assert_eq!(executed["requested_by_id"], "agent:handoff");
    assert_eq!(executed["approved_by_id"], "user:1");
    assert_eq!(quota(&app, "agent:handoff").await, 0);

    // The requester's retry replays the approval with its run; nothing new is created.
    let mut retry = body;
    retry["target_ids"] = json!(ids(&made));
    let replayed = app
        .post(format!("{API}/resources/parcels/actions/relabel"))
        .token(&raw)
        .json(retry)
        .await;
    replayed.assert_ok();
    let receipt = replayed.json();
    assert_eq!(receipt["status"], "approved");
    assert_eq!(receipt["approval_id"], id.as_str());
    assert_eq!(receipt["run_id"], run_id.as_str());
    assert_eq!(receipt["run"]["status"], "succeeded");
    assert_eq!(receipt["run"]["result"]["message"], "Relabelled 3 parcels.");
    assert_eq!(counted("handoff:body"), 1);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);

    // A queued approval's view stores no result of its own; the run holds it.
    let shown = app.get(format!("{API}/approvals/{id}")).token(&raw).await;
    let view = shown.json()["data"].clone();
    assert_eq!(view["result"], Value::Null);
    assert_eq!(view["run"]["status"], "succeeded");
    // History holds it as decided.
    let history = app
        .get(format!("{API}/approvals?view=history&status=approved"))
        .token(&admin)
        .await;
    history.assert_ok();
    assert_eq!(history.json()["data"].as_array().unwrap().len(), 1);
}

#[laravel::test(app = app)]
async fn approve_and_start_authorize_on_the_requests_surface(app: Application) {
    let made = parcels(&app, 2, "team").await;
    app.scope(async move || {
        let rt = runtime().await;
        let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "trace-web");
        let gate = |scenario: &str| ActionRequest::targets(ids(&made)).input(json!({ "scenario": scenario }));

        // An MCP request whose requester `can_run` now refuses on MCP: approving it on the web
        // refuses it as MCP.
        let bot = rt.mint(Token::agent("mcp-refused").role("worker")).await?;
        let mcp = rt.context(bot.acting.actor().clone(), Surface::Mcp, "trace-mcp-1");
        let receipt = approvals::run_action(&rt, &mcp, "parcels", "gate", gate("surface-1"))
            .await?
            .pending()?;
        REFUSE_MCP.lock().unwrap().insert("agent:mcp-refused".to_owned());
        let refused = approvals::approve(&rt, &admin, &receipt.approval_id, None).await;
        assert!(refused.unwrap_err().is_forbidden());
        let approval = approvals::find(&receipt.approval_id).await?.unwrap();
        assert_eq!(approval.status, ApprovalStatus::Rejected);
        assert_eq!(counted("surface-1:body"), 0);

        // The same requester over the API is approved and runs.
        GATED.lock().unwrap().insert("agent:mcp-refused".to_owned());
        let api = rt.context(bot.acting.actor().clone(), Surface::Api, "trace-api-1");
        let receipt = approvals::run_action(&rt, &api, "parcels", "gate", gate("surface-2"))
            .await?
            .pending()?;
        let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
        assert_eq!(approved.status, ApprovalStatus::Approved);
        let run = runs::find(approved.run_id.as_deref().unwrap()).await?.unwrap();
        assert_eq!(run.surface, Surface::Api);
        assert_eq!(run.status, RunStatus::Succeeded);
        assert_eq!(counted("surface-2:body"), 1);

        // An MCP request approved on the web starts as MCP.
        let bot = rt.mint(Token::agent("mcp-start").role("worker")).await?;
        let mcp = rt.context(bot.acting.actor().clone(), Surface::Mcp, "trace-mcp-2");
        let receipt = approvals::run_action(&rt, &mcp, "parcels", "gate", gate("surface-3"))
            .await?
            .pending()?;
        let queue = laravel::queue::fake();
        let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
        let run_id = approved.run_id.clone().expect("handed off");
        let run = runs::find(&run_id).await?.unwrap();
        assert_eq!(run.status, RunStatus::Queued);
        assert_eq!(run.surface, Surface::Mcp);
        assert_eq!(run.trace_id, "trace-mcp-2");
        REFUSE_MCP.lock().unwrap().insert("agent:mcp-start".to_owned());
        drop(queue);
        runs::execute(&run_id).await?;
        let run = runs::find(&run_id).await?.unwrap();
        assert_eq!(run.status, RunStatus::Denied, "refused at start as MCP");
        assert_eq!(counted("surface-3:body"), 0);
        BackroomResult::Ok(())
    })
    .await
    .unwrap();
}

#[laravel::test(app = app)]
async fn an_ids_mode_target_edited_after_approve_makes_the_run_stale(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let edited = made[1].id;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("stale").role("worker")).await?.acting;
            let receipt = bot.run(relabel, keys(&made), plan("stale")).await?.pending()?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            assert_eq!(approved.run.as_ref().map(|run| run.status), Some(RunStatus::Queued));
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(edited))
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
    assert_eq!(run.status, RunStatus::Stale);
    assert!(run.error_json.as_deref().unwrap().contains("\"stale\""));
    assert_eq!(counted("stale:body"), 0, "the body never ran");
    assert_eq!(audit_count(&app, "action.executed", "error", &run_id).await, 1);
    assert_eq!(quota(&app, "agent:stale").await, 0);
}

#[laravel::test(app = app)]
async fn a_target_edited_between_chunks_is_skipped_as_changed_since_approval(app: Application) {
    let made = parcels(&app, 4, "team").await;
    let third = made[2].id;
    on("changed", move |index| async move {
        if index == 1 {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(third))
                .update(values! { name: "edited" })
                .await
                .unwrap();
        }
    });
    let all = made.clone();
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("changed").role("worker")).await?.acting;
            let receipt = bot.run(relabel, keys(&all), plan("changed")).await?.pending()?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            BackroomResult::Ok(approved.run_id.clone().unwrap())
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.progress_done, 3);
    assert_eq!(run.progress_skipped, 1);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap()).unwrap();
    assert_eq!(outcomes["skipped"][0]["id"], third.to_string());
    assert_eq!(outcomes["skipped"][0]["reason_code"], "changed");
    assert_eq!(
        statuses(&app, &made).await,
        ["relabelled", "relabelled", "open", "relabelled"],
        "the changed target is never written"
    );
}

#[laravel::test(app = app)]
async fn a_pruned_request_audit_row_doesnt_stop_approve_or_the_run(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("pruned").role("worker")).await?.acting;
            let receipt = bot.run(relabel, keys(&made), plan("pruned")).await?.pending()?;
            laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("approval.requested"))
                .delete()
                .await?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            assert_eq!(approved.status, ApprovalStatus::Approved);
            BackroomResult::Ok(approved.run_id.clone().unwrap())
        })
        .await
        .unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(counted("pruned:body"), 1);
}

#[laravel::test(app = app)]
async fn revoking_the_requesters_token_before_start_denies_the_run(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("revoked").role("worker")).await?;
            let receipt = bot.acting.run(relabel, keys(&made), plan("revoked")).await?.pending()?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            rt.revoke(&bot.record.id).await?;
            drop(queue);
            let run_id = approved.run_id.clone().unwrap();
            runs::execute(&run_id).await?;
            BackroomResult::Ok(run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Denied);
    assert_eq!(counted("revoked:body"), 0);
    assert_eq!(audit_count(&app, "action.executed", "denied", &run_id).await, 1);
}

#[laravel::test(app = app)]
async fn a_full_quota_at_approve_is_429_and_the_approval_stays_pending(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token(&app, "agent:full", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = request(&app, &raw, "relabel", &made, json!({ "input": { "scenario": "full" } })).await;
    let set_quota = |count: i64| {
        app.scope(async move || {
            laravel::db::table("backroom_quotas")
                .insert_or_ignore(values! {
                    actor_kind: "agent",
                    actor_id: "agent:full",
                    name: "runs",
                    window_start: 0_i64,
                    count: 0_i64,
                })
                .await?;
            laravel::db::table("backroom_quotas")
                .filter(col("actor_id").eq("agent:full") & col("name").eq("runs"))
                .update(values! { count: count })
                .await
        })
    };
    set_quota(20).await.unwrap();

    let full = approve_over_http(&app, &admin, &id).await;
    full.assert_status(429);
    assert_eq!(full.json()["error"]["code"], "too_many_runs");
    let approval = approval_row(&app, &id).await;
    assert_eq!(
        approval.status,
        ApprovalStatus::Pending,
        "the whole approve rolled back"
    );
    assert_eq!(approval.run_id, None);
    assert_eq!(approval.decided_at, None);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);
    assert_eq!(audit_count(&app, "approval.approved", "ok", &id).await, 0);
    assert_eq!(audit_count(&app, "approval.approved", "denied", &id).await, 1);
    assert_eq!(quota(&app, "agent:full").await, 20);

    // The approver retries once there is room.
    set_quota(0).await.unwrap();
    let approved = approve_over_http(&app, &admin, &id).await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "approved");
    assert_eq!(counted("full:body"), 1);
}

#[laravel::test(app = flaky_app)]
async fn an_after_commit_push_error_at_approve_answers_the_approval(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:relay", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = request(&app, &raw, "relay", &made, json!({ "input": { "scenario": "relay" } })).await;

    FLAKY_DOWN.store(true, Ordering::SeqCst);
    let approved = approve_over_http(&app, &admin, &id).await;
    FLAKY_DOWN.store(false, Ordering::SeqCst);
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "approved", "{reply}");
    assert_eq!(reply["run"]["status"], "queued");
    let run_id = reply["run_id"].as_str().unwrap().to_owned();
    assert!(FLAKY_PUSHED.lock().unwrap().is_empty(), "the push failed");

    // The reconciler pushes it again; the delivery runs it once.
    age(&app, &run_id, "dispatched_at", 121).await;
    let again = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(again.redispatched, 1);
    assert_eq!(FLAKY_PUSHED.lock().unwrap().len(), 1);
    let id = run_id.clone();
    app.scope(async move || runs::execute(&id).await).await.unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(counted("relay:body"), 1);
}

// --- What approval views and the approve reply carry ------------------------------------------

#[laravel::test(app = app)]
async fn the_approve_reply_carries_no_result_and_views_show_it_only_to_the_entitled_requester(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:stamper", ActorKind::Agent, &["crew"]).await;
    let reduced = common::token(&app, "agent:stamper", ActorKind::Agent, &["lead"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = request(&app, &raw, "stamp", &made, json!({})).await;

    let approved = approve_over_http(&app, &admin, &id).await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "executed", "{reply}");
    assert_eq!(reply["result"], Value::Null, "no free-form result in the approve reply");
    assert_eq!(reply["result_withheld"], true);
    assert_eq!(reply["run"], Value::Null);
    assert_eq!(reply["target_count"], 1);

    // The requester, entitled now, sees it.
    let own = app.get(format!("{API}/approvals/{id}")).token(&raw).await;
    own.assert_ok();
    let view = own.json()["data"].clone();
    assert_eq!(view["result"]["message"], "Stamped 1.", "{view}");
    assert_eq!(view["result"]["download"]["url"], "/reports/stamps.csv");
    assert_eq!(view["result_withheld"], false);
    // The approver who ran it doesn't, nor does a reduced-role token sharing the requester's id.
    for viewer in [&admin, &reduced] {
        let shown = app.get(format!("{API}/approvals/{id}")).token(viewer).await;
        shown.assert_ok();
        let view = shown.json()["data"].clone();
        assert_eq!(view["result"], Value::Null, "{view}");
        assert_eq!(view["result_withheld"], true);
        assert_eq!(view["status"], "executed");
    }
    let listed = app.get(format!("{API}/approvals")).token(&admin).await;
    assert_eq!(listed.json()["data"][0]["result"], Value::Null);
    assert_eq!(listed.json()["data"][0]["result_withheld"], true);
    // The requester losing scope over the target loses the result too.
    app.scope(async || {
        laravel::db::table("m15_parcels")
            .update(values! { owner: "elsewhere" })
            .await
    })
    .await
    .unwrap();
    let own = app.get(format!("{API}/approvals/{id}")).token(&raw).await;
    own.assert_ok();
    assert_eq!(own.json()["data"]["result"], Value::Null);
    assert_eq!(own.json()["data"]["result_withheld"], true);
}

#[laravel::test(app = app)]
async fn an_approver_with_a_disjoint_scope_sees_status_and_counts_only(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token(&app, "agent:disjoint", ActorKind::Agent, &["worker"]).await;
    let lead = common::token(&app, "user:5", ActorKind::Human, &["lead"]).await;

    // A queued approval: the reply has the run's status, the run withholds its result.
    let id = request(
        &app,
        &raw,
        "relabel",
        &made,
        json!({ "input": { "scenario": "disjoint" } }),
    )
    .await;
    let approved = approve_over_http(&app, &lead, &id).await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "approved", "{reply}");
    assert_eq!(reply["run"]["status"], "succeeded");
    assert_eq!(reply["run"]["progress"]["done"], 2);
    assert_eq!(reply["result"], Value::Null);
    let run_id = reply["run_id"].as_str().unwrap().to_owned();
    let run = app.get(format!("{API}/runs/{run_id}")).token(&lead).await;
    run.assert_ok();
    let run = run.json()["data"].clone();
    assert_eq!(run["result"], Value::Null);
    assert_eq!(run["result_withheld"], true);
    assert_eq!(run["target_ids"], json!([]), "no id outside the approver's scope");
    let later = app.get(format!("{API}/approvals/{id}")).token(&lead).await;
    assert_eq!(later.json()["data"]["run"]["status"], "succeeded");
    assert_eq!(later.json()["data"]["result"], Value::Null);

    // A direct approval: neither the reply nor a later read carries the result.
    let queued = id;
    let id = request(&app, &raw, "stamp", &made, json!({})).await;
    let approved = approve_over_http(&app, &lead, &id).await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed");
    assert_eq!(approved.json()["data"]["result"], Value::Null);
    let later = app.get(format!("{API}/approvals/{id}")).token(&lead).await;
    assert_eq!(later.json()["data"]["result"], Value::Null);
    assert_eq!(later.json()["data"]["result_withheld"], true);

    // Target IDs keep to the viewer's `Get` scope everywhere: the approve reply, a read,
    // the list, the inbox, and MCP; the count stays whole.
    let direct = id;
    for view in [&reply, &approved.json()["data"]] {
        assert_eq!(
            view["target_ids"],
            json!([]),
            "no id outside the approver's scope: {view}"
        );
        assert_eq!(view["target_count"], 2, "{view}");
        assert_eq!(view["target_ids_truncated"], false, "{view}");
    }
    for id in [&queued, &direct] {
        let view = app.get(format!("{API}/approvals/{id}")).token(&lead).await.json()["data"].clone();
        assert_eq!(view["target_ids"], json!([]), "{view}");
        assert_eq!(view["target_count"], 2, "{view}");
        let tool = common::person_call(&app, "user:5", &["lead"], "approvals_get", json!({ "id": id }))
            .await
            .expect("approvals_get");
        assert_eq!(tool["data"]["target_ids"], json!([]), "as a tool: {tool}");
        assert_eq!(tool["data"]["target_count"], 2, "{tool}");
    }
    let target = made[0].id.to_string();
    for path in [
        "/approvals".to_owned(),
        "/approvals?view=history".to_owned(),
        "/approvals?resource=parcels".to_owned(),
    ] {
        let rows = app.get(format!("{API}{path}")).token(&lead).await.json()["data"].clone();
        let rows = rows.as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 2, "{path}: {rows:?}");
        for row in rows {
            assert_eq!(row["target_ids"], json!([]), "{path}: {row}");
            assert_eq!(row["target_count"], 2, "{path}: {row}");
        }
    }
    let listed = async |arguments: Value| {
        common::person_call(&app, "user:5", &["lead"], "approvals_list", arguments)
            .await
            .expect("approvals_list")
    };
    let tool = listed(json!({})).await;
    assert_eq!(tool["data"].as_array().map(Vec::len), Some(2), "{tool}");
    for row in tool["data"].as_array().cloned().unwrap_or_default() {
        assert_eq!(row["target_ids"], json!([]), "approvals_list: {row}");
    }
    // The record filter on a key outside the viewer's scope matches nothing (not an error).
    for path in [
        format!("/approvals?resource=parcels&record={target}"),
        format!("/approvals?view=history&resource=parcels&record={target}"),
    ] {
        let found = app.get(format!("{API}{path}")).token(&lead).await;
        found.assert_ok();
        assert_eq!(found.json()["data"], json!([]), "{path}");
    }
    let tool = listed(json!({ "resource": "parcels", "record": target })).await;
    assert_eq!(tool["data"], json!([]), "approvals_list with a record: {tool}");
    // The requester, who reads every parcel, still sees the IDs and finds them by record.
    let own = app.get(format!("{API}/approvals/{direct}")).token(&raw).await.json()["data"].clone();
    assert_eq!(own["target_ids"], json!(ids(&made)), "{own}");
    let found = app
        .get(format!("{API}/approvals?resource=parcels&record={target}"))
        .token(&raw)
        .await
        .json()["data"]
        .clone();
    assert_eq!(found.as_array().map(Vec::len), Some(2), "{found}");

    // A refusal names records: the disjoint approver gets a generic refusal with the count, in the
    // reply and in later reads; the requester, who sees every refused record, gets the details.
    let refused_by = common::token(&app, "agent:disjoint-refused", ActorKind::Agent, &["worker"]).await;
    let id = request(
        &app,
        &refused_by,
        "relabel",
        &made,
        json!({ "input": { "scenario": "disjoint-refused" } }),
    )
    .await;
    LOCKED_FOR.lock().unwrap().insert("agent:disjoint-refused".to_owned());
    let denied = approve_over_http(&app, &lead, &id).await;
    denied.assert_forbidden();
    let message = denied.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !message.contains(&format!("#{target}")),
        "no refused record named in the reply: {message}"
    );
    assert!(message.contains('2'), "the reply counts the refused records: {message}");
    let view = app.get(format!("{API}/approvals/{id}")).token(&lead).await.json()["data"].clone();
    assert_eq!(view["decision_kind"], "refused", "{view}");
    assert_eq!(view["decision"]["can_decide"], false, "{view}");
    let reason = view["decision_reason"].as_str().unwrap_or_default().to_owned();
    assert!(
        !reason.contains(&format!("#{target}")) && !reason.contains("locked"),
        "no refusal details for the disjoint approver: {reason}"
    );
    assert!(reason.contains('2'), "the count of refused records: {reason}");
    let own = app.get(format!("{API}/approvals/{id}")).token(&refused_by).await.json()["data"].clone();
    let reason = own["decision_reason"].as_str().unwrap_or_default().to_owned();
    assert!(
        reason.contains(&format!("#{target}: This parcel is locked.")),
        "the requester sees the details: {reason}"
    );
}

#[laravel::test(app = app)]
async fn the_disjoint_approver_can_still_decide(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let raw = common::token(&app, "agent:disjoint-decide", ActorKind::Agent, &["worker"]).await;
    let lead = common::token(&app, "user:5", ActorKind::Human, &["lead"]).await;
    let id = request(&app, &raw, "stamp", &made, json!({})).await;
    let waiting = app
        .get(format!("{API}/approvals?view=waiting"))
        .token(&lead)
        .await
        .json()["data"]
        .clone();
    let row = waiting
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id.as_str()))
        .cloned()
        .unwrap_or_default();
    assert_eq!(row["decision"]["can_decide"], true, "{row}");
    assert_eq!(row["target_ids"], json!([]), "{row}");
    let rejected = app
        .post(format!("{API}/approvals/{id}/reject"))
        .token(&lead)
        .json(json!({ "reason": "not now" }))
        .await;
    rejected.assert_ok();
    assert_eq!(rejected.json()["data"]["status"], "rejected");
}

// --- Stored free-form output goes through the entitlement gate ------------------------------------

/// Marks approval `id` failed with `message` as its stored reason and error.
async fn fail_approval(app: &Application, id: &str, message: &str) {
    let (id, message) = (id.to_owned(), message.to_owned());
    app.scope(async move || {
        let result = json!({ "error": { "code": "internal", "message": message } });
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id))
            .update(values! { status: "failed", approved_by_id: "user:1", decision_reason: message, result: result })
            .await
    })
    .await
    .expect("approval failed");
}

#[laravel::test(app = app)]
async fn a_failed_approvals_message_reaches_only_its_entitled_requester(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:failer", ActorKind::Agent, &["worker"]).await;
    let reduced = common::token(&app, "agent:failer", ActorKind::Agent, &["lead"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = request(&app, &raw, "stamp", &made, json!({})).await;
    let secret = "The vault at 10.0.0.7 said no.";
    fail_approval(&app, &id, secret).await;

    let own = app.get(format!("{API}/approvals/{id}")).token(&raw).await.json()["data"].clone();
    assert_eq!(own["decision_kind"], "failed", "{own}");
    assert_eq!(own["decision_reason"], secret, "{own}");
    assert_eq!(own["result"]["error"]["message"], secret, "{own}");
    assert_eq!(own["result_withheld"], false, "{own}");

    // A reduced-role token with the requester's identity, other viewers, and every list: the
    // code stays, the text doesn't.
    let reduced_view = app.get(format!("{API}/approvals/{id}")).token(&reduced).await;
    reduced_view.assert_ok();
    let listed = app.get(format!("{API}/approvals")).token(&raw).await.json()["data"].clone();
    let listed = listed
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id.as_str()))
        .cloned()
        .unwrap_or_default();
    let mcp_listed = common::mcp_call(&app, &raw, "approvals_list", json!({})).await["data"][0].clone();
    let admin_view = app.get(format!("{API}/approvals/{id}")).token(&admin).await.json()["data"].clone();
    for (who, view) in [
        ("a reduced-role token", reduced_view.json()["data"].clone()),
        ("the requester's list", listed),
        ("the requester's MCP list", mcp_listed),
        ("an admin", admin_view),
    ] {
        assert_eq!(view["decision_reason"], "It failed when it ran.", "{who}: {view}");
        assert_eq!(
            view["result"]["error"],
            json!({ "code": "internal", "message": "It failed when it ran." }),
            "{who}: {view}"
        );
        assert_eq!(view["result_withheld"], true, "{who}: {view}");
    }
}

#[laravel::test(app = app)]
async fn stored_output_keeps_its_target_checks_after_the_action_turns_standalone(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:redeploy", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    // An executed approval and a finished run, each on the one parcel.
    let approval = request(&app, &raw, "stamp", &made, json!({})).await;
    approve_over_http(&app, &admin, &approval).await.assert_ok();
    let queued = app
        .post(format!("{API}/resources/parcels/actions/census"))
        .token(&raw)
        .json(json!({ "target_ids": ids(&made), "input": { "scenario": "redeploy" } }))
        .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run id").to_owned();
    let run = app.get(format!("{API}/runs/{run_id}")).token(&raw).await.json()["data"].clone();
    assert_eq!(run["result"]["message"], "Counted 1.", "{run}");
    let own = app.get(format!("{API}/approvals/{approval}")).token(&raw).await.json()["data"].clone();
    assert_eq!(own["result"]["message"], "Stamped 1.", "{own}");

    // A deploy makes both actions standalone, and the target is gone: the stored rows still name
    // it, so the requester no longer passes their target check.
    let (gone, approval_id, run_key) = (made[0].id, approval.clone(), run_id.clone());
    app.scope(async move || {
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(gone))
            .delete()
            .await?;
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(approval_id))
            .update(values! { action_name: "tally" })
            .await?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(run_key))
            .update(values! { action_name: "tally" })
            .await
    })
    .await
    .expect("redeployed");
    let run = app.get(format!("{API}/runs/{run_id}")).token(&raw).await.json()["data"].clone();
    assert_eq!(run["result"], Value::Null, "{run}");
    assert_eq!(run["result_withheld"], true, "{run}");
    let own = app.get(format!("{API}/approvals/{approval}")).token(&raw).await.json()["data"].clone();
    assert_eq!(own["result"], Value::Null, "{own}");
    assert_eq!(own["result_withheld"], true, "{own}");
}

#[laravel::test(app = app)]
async fn approval_views_show_the_run_only_to_its_viewers(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let requester = common::token(&app, "agent:matrix", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent_admin = common::token(&app, "agent:other-admin", ActorKind::Agent, &["admin"]).await;
    let lead = common::token(&app, "user:5", ActorKind::Human, &["lead"]).await;
    let stranger = common::token(&app, "user:9", ActorKind::Human, &["worker"]).await;
    let id = request(
        &app,
        &requester,
        "relabel",
        &made,
        json!({ "input": { "scenario": "matrix" } }),
    )
    .await;
    approve_over_http(&app, &admin, &id).await.assert_ok();
    let run_id = approval_row(&app, &id).await.run_id.unwrap();

    // A non-human sees only its own approvals, as it sees only its own runs (the
    // ownership case), whatever its roles.
    let service_lead = common::token(&app, "service:other-lead", ActorKind::Service, &["lead"]).await;
    for (viewer, sees_approval, sees_run) in [
        (&requester, true, true),
        (&agent_admin, false, false),
        (&service_lead, false, false),
        (&admin, true, true),
        (&lead, true, true),
        (&stranger, false, false),
    ] {
        let shown = app.get(format!("{API}/approvals/{id}")).token(viewer).await;
        if !sees_approval {
            shown.assert_status(404);
        } else {
            shown.assert_ok();
            let view = shown.json()["data"].clone();
            if sees_run {
                assert_eq!(view["run_id"], run_id.as_str(), "{view}");
                assert_eq!(view["run"]["id"], run_id.as_str(), "{view}");
            } else {
                assert_eq!(view["run_id"], Value::Null, "{view}");
                assert_eq!(view["run"], Value::Null, "{view}");
            }
            assert_eq!(view["result"], Value::Null);
        }
        let run = app.get(format!("{API}/runs/{run_id}")).token(viewer).await;
        run.assert_status(if sees_run { 200 } else { 404 });
        let listed = app.get(format!("{API}/approvals")).token(viewer).await.json()["data"].clone();
        let listed = listed
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == id.as_str()));
        assert_eq!(listed, sees_approval, "the list agrees with the read");
    }
    let mcp = common::mcp_call(&app, &agent_admin, "approvals_get", json!({ "id": id })).await;
    assert_eq!(mcp["error"]["code"], "not_found", "{mcp}");

    // The top-level `run_id` follows the run's own visibility, like the `run` sidecar: a lead
    // whose role the run no longer lists sees the approval but neither of them.
    let run_key = run_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(run_key))
            .update(values! { approver_roles_json: "[\"admin\"]" })
            .await
    })
    .await
    .expect("run approver roles changed");
    let view = app.get(format!("{API}/approvals/{id}")).token(&lead).await.json()["data"].clone();
    assert_eq!(view["status"], "approved", "{view}");
    assert_eq!(view["run"], Value::Null, "{view}");
    assert_eq!(view["run_id"], Value::Null, "no run id without the run: {view}");
}

#[laravel::test(app = app)]
async fn approval_views_cap_target_ids_at_100_with_a_count(app: Application) {
    let made = parcels(&app, 150, "team").await;
    let target_ids = ids(&made);
    let now_ids = target_ids.clone();
    app.scope(async move || {
        let now = laravel::now().timestamp();
        create!(Approval {
            id: "wide".to_owned(),
            idempotency_key: "k-wide".to_owned(),
            request_hash: "h".to_owned(),
            resource_slug: "parcels".to_owned(),
            action_name: "relabel".to_owned(),
            side_effect: SideEffect::Mutating,
            target_ids: Json(now_ids),
            target_etag: "e".to_owned(),
            input: json!({ "scenario": "wide" }),
            diff_preview: None::<Value>,
            approver_roles: Json(vec!["admin".to_owned()]),
            status: ApprovalStatus::Pending,
            requested_by_id: "agent:wide".to_owned(),
            requested_by_kind: ActorKind::Agent,
            requested_roles: Json(vec!["worker".to_owned()]),
            requested_token_id: None::<String>,
            approved_by_id: None::<String>,
            decision_reason: None::<String>,
            result: None::<Value>,
            expires_at: now + laravel::time::SignedDuration::from_hours(1),
            decided_at: None::<Timestamp>,
            created_at: now,
            panel: "main".to_owned(),
        })
        .await
    })
    .await
    .expect("approval");
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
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
    let shown = app.get(format!("{API}/approvals/wide")).token(&admin).await;
    shown.assert_ok();
    let view = shown.json()["data"].clone();
    assert_eq!(view["target_ids"], json!(target_ids[..100]));
    assert_eq!(view["target_count"], 150);
    assert_eq!(view["target_ids_truncated"], true);
    assert!(
        statements.load(Ordering::SeqCst) <= 1,
        "only the first 100 keys are checked: {} statements",
        statements.load(Ordering::SeqCst)
    );
}

#[laravel::test(app = app)]
async fn decided_approvals_are_pruned_by_when_they_were_decided(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    app.scope(async || {
        let now = laravel::now().timestamp();
        let days = |n: i64| {
            now.checked_sub(laravel::time::SignedDuration::from_hours(24 * n))
                .unwrap()
        };
        for (id, status, decided_at) in [
            ("decided-late", ApprovalStatus::Approved, Some(days(1))),
            ("decided-long-ago", ApprovalStatus::Executed, Some(days(95))),
            ("legacy", ApprovalStatus::Rejected, None),
            ("withdrawn-late", ApprovalStatus::Withdrawn, Some(days(1))),
            ("withdrawn-long-ago", ApprovalStatus::Withdrawn, Some(days(95))),
        ] {
            create!(Approval {
                id: id.to_owned(),
                idempotency_key: format!("k-{id}"),
                request_hash: "h".to_owned(),
                resource_slug: "parcels".to_owned(),
                action_name: "relabel".to_owned(),
                side_effect: SideEffect::Mutating,
                target_ids: Json(Vec::<String>::new()),
                target_etag: "e".to_owned(),
                input: json!({}),
                diff_preview: None::<Value>,
                approver_roles: Json(vec!["admin".to_owned()]),
                status,
                requested_by_id: "agent:old".to_owned(),
                requested_by_kind: ActorKind::Agent,
                requested_roles: Json(vec!["worker".to_owned()]),
                requested_token_id: None::<String>,
                approved_by_id: None::<String>,
                decision_reason: None::<String>,
                result: None::<Value>,
                expires_at: days(99),
                decided_at,
                created_at: days(100),
                panel: "main".to_owned(),
            })
            .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    app.command("backroom:prune --days 90").await.assert_successful();
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE id IN ('decided-late', 'withdrawn-late')"
        )
        .await,
        2,
        "decided yesterday: kept, however old the request"
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE id IN ('decided-long-ago', 'legacy', 'withdrawn-long-ago')"
        )
        .await,
        0
    );
}

// --- Replay order ------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_retry_after_a_policy_change_returns_the_approval_and_its_run(app: Application) {
    let made = parcels(&app, 1, "team").await;
    let raw = common::token(&app, "agent:retry", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    GATED.lock().unwrap().insert("agent:retry".to_owned());
    let body = json!({ "input": { "scenario": "retry" }, "idempotency_key": "retry-1" });
    let id = request(&app, &raw, "gate", &made, body.clone()).await;
    approve_over_http(&app, &admin, &id).await.assert_ok();
    assert_eq!(counted("retry:body"), 1);

    // A deploy makes the action immediate: the same key still answers the approval and its run.
    GATED.lock().unwrap().remove("agent:retry");
    let mut retry = body;
    retry["target_ids"] = json!(ids(&made));
    let replayed = app
        .post(format!("{API}/resources/parcels/actions/gate"))
        .token(&raw)
        .json(retry)
        .await;
    replayed.assert_ok();
    let receipt = replayed.json();
    assert_eq!(receipt["status"], "approved", "{receipt}");
    assert_eq!(receipt["approval_id"], id.as_str());
    assert!(receipt["run_id"].is_string());
    assert_eq!(receipt["run"]["status"], "succeeded");
    assert_eq!(receipt["run"]["result"]["message"], "Gated.");
    assert_eq!(counted("retry:body"), 1, "nothing ran again");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 1);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = 'retry-1'"
        )
        .await,
        1
    );
}

/// Sends one copy of `gate` (gated on MCP, queued at once on the API) inside a race: `second`
/// runs to its end just before `first` claims its key.
async fn race(
    rt: &PanelRuntime,
    actor: &Actor,
    request: &ActionRequest,
    first: Surface,
    second: Surface,
) -> (BackroomResult<ActionOutcome>, BackroomResult<ActionOutcome>) {
    let slot: Arc<Mutex<Option<BackroomResult<ActionOutcome>>>> = Arc::default();
    let (rt2, actor2, request2, slot2) = (rt.clone(), actor.clone(), request.clone(), Arc::clone(&slot));
    let winner = backroom::testing::before_claim(
        move || async move {
            let ctx = rt2.context(actor2, second, "race-second");
            let outcome = approvals::run_action(&rt2, &ctx, "parcels", "gate", request2).await;
            *slot2.lock().unwrap() = Some(outcome);
        },
        async {
            let ctx = rt.context(actor.clone(), first, "race-first");
            approvals::run_action(rt, &ctx, "parcels", "gate", request.clone()).await
        },
    )
    .await;
    let second = slot
        .lock()
        .unwrap()
        .take()
        .expect("the second copy ran before the first claimed");
    (winner, second)
}

#[laravel::test(app = app)]
async fn a_gated_and_an_immediate_copy_racing_share_one_receipt(app: Application) {
    let made = parcels(&app, 1, "team").await;
    app.scope(async move || {
        let rt = runtime().await;
        let _queue = laravel::queue::fake();

        // The immediate copy claims first: the gated copy answers its run.
        let bot = rt.mint(Token::agent("race-a").role("worker")).await?;
        let request = ActionRequest::targets(ids(&made))
            .input(json!({ "scenario": "race-a" }))
            .idempotency_key("race-1");
        let (gated, immediate) = race(&rt, &bot.acting.actor().clone(), &request, Surface::Mcp, Surface::Api).await;
        let immediate = immediate?.queued()?;
        let gated = gated?.queued()?;
        assert_eq!(gated.run_id, immediate.run_id, "one receipt for both");

        // The gated copy claims first: the immediate copy answers its approval.
        let bot = rt.mint(Token::agent("race-b").role("worker")).await?;
        let request = {
            let mut action_request = request;
            action_request.input = json!({ "scenario": "race-b" });
            action_request.idempotency_key = Some("race-2".to_owned());
            action_request
        };
        let (immediate, gated) = race(&rt, &bot.acting.actor().clone(), &request, Surface::Api, Surface::Mcp).await;
        let gated = gated?.pending()?;
        let immediate = immediate?.pending()?;
        assert_eq!(gated.approval_id, immediate.approval_id, "one receipt for both");
        BackroomResult::Ok(())
    })
    .await
    .unwrap();
    for key in ["race-1", "race-2"] {
        assert_eq!(
            common::count_sql(
                &app,
                format!("SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = '{key}'")
            )
            .await,
            1,
            "one ledger row for {key}"
        );
    }
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 1);
}

// --- Step 2's gaps: durable dispatch (h), chunk fence (h) and (j), statement counts ------------

#[laravel::test(app = app)]
async fn on_sync_an_after_commit_error_leaves_the_run_as_the_job_left_it(app: Application) {
    let made = parcels(&app, 2, "team").await;
    let user = common::user(&app, "sync-h@example.com", "worker").await;
    FAIL_WHILE_RUNNING.lock().unwrap().insert(user.id);
    let user_id = user.id;
    let receipt = app
        .scope(async move || {
            let rt = runtime().await;
            let person = rt.user(user_id).await?;
            // The inline job claims the run, fails to re-resolve the requester, ends the run, and
            // its error surfaces after the enqueue committed.
            person.run(sweep, keys(&made), plan("sync-h")).await?.queued()
        })
        .await
        .unwrap();
    let run = run_row(&app, &receipt.run_id).await;
    assert_eq!(run.status, RunStatus::Failed, "as the job left it");
    assert_eq!(run.attempt, 1);
    assert_eq!(counted("sync-h:f"), 0);
    assert_eq!(audit_count(&app, "action.executed", "error", &receipt.run_id).await, 1);
    assert_eq!(quota(&app, &format!("user:{user_id}")).await, 0);
    // Nothing is left for the reconciler.
    let done = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(done, runs::Reconciled::default());
}

static KILLED: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);

#[laravel::test(app = app)]
async fn a_worker_killed_after_a_chunk_committed_keeps_that_chunks_counts(app: Application) {
    let made = parcels(&app, 4, "team").await;
    // After chunk 1 committed, the worker stops for good before anything else is published.
    on("killed", |index| async move {
        if index == 1 {
            KILLED.notify_one();
            futures::future::pending::<()>().await;
        }
    });
    let all = made.clone();
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("killed").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot.run(sweep, keys(&all), plan("killed")).await?.queued()?;
            drop(queue);
            let id = receipt.run_id.clone();
            let worker = laravel::task::spawn(async move { runs::execute(&id).await });
            KILLED.notified().await;
            worker.abort();
            let _ = worker.await;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    age(&app, &run_id, "heartbeat_at", 61).await;
    let done = app.scope(async || runs::reconcile().await).await.unwrap();
    assert_eq!(done.worker_lost, 1);
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error_json.as_deref().unwrap().contains("worker_lost"));
    assert_eq!(run.progress_done, 2, "the committed chunk's counts");
    assert_eq!(statuses(&app, &made).await, ["swept", "swept", "open", "open"]);
    assert_eq!(audit_count(&app, "action.executed", "error", &run_id).await, 1);
    assert_eq!(quota(&app, "agent:killed").await, 0);
    // The killed worker's heartbeat stopped with it: nothing touches the ended run.
    let heartbeat = run.heartbeat_at;
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    assert_eq!(run_row(&app, &run_id).await.heartbeat_at, heartbeat);
}

#[laravel::test(app = app)]
async fn a_long_chunk_is_not_swept_while_it_holds_the_run(app: Application) {
    let made = parcels(&app, 4, "team").await;
    // Chunk 1's `f` leaves the start-of-chunk heartbeat 61 s old (a chunk longer than the cutoff);
    // the end-of-chunk refresh commits with it, so a sweep after it finds a live run.
    on("long", |index| async move {
        if index == 1 {
            let done = runs::reconcile().await.unwrap();
            bump_by("long:swept".to_owned(), done.worker_lost as usize);
            bump("long:checked".to_owned());
        }
    });
    let all = made.clone();
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("long").role("worker")).await?.acting;
            BackroomResult::Ok(bot.run(sweep, keys(&all), plan("long")).await?.queued()?.run_id)
        })
        .await
        .unwrap();
    assert_eq!(counted("long:checked"), 1);
    assert_eq!(counted("long:swept"), 0, "the sweep found the run live");
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.progress_done, 4);
    assert_eq!(statuses(&app, &made).await, ["swept", "swept", "swept", "swept"]);
}

#[laravel::test(app = app)]
async fn a_thousand_targets_load_in_two_statements_per_load(app: Application) {
    let made = parcels(&app, 1_000, "team").await;
    let target_ids = ids(&made);
    // A run over 1,000 targets (what an "all matching" request queues), inserted as enqueue
    // would.
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("census").role("worker")).await?;
            let now = laravel::now().timestamp();
            let id = laravel::str::uuid7().to_string();
            create!(Run {
                grant_kind: "none".to_owned(),
                id: id.clone(),
                idempotency_key: "census-1".to_owned(),
                request_hash: "h".to_owned(),
                resource_slug: "parcels".to_owned(),
                action_name: "census".to_owned(),
                side_effect: SideEffect::ReadOnly,
                target_ids_json: serde_json::to_string(&target_ids).expect("ids"),
                target_query_json: None::<String>,
                matched_count: Some(1_000_i64),
                target_hashes_json: None::<String>,
                approved_target_etag: None::<String>,
                input_json: json!({ "scenario": "census" }).to_string(),
                status: RunStatus::Queued,
                attempt: 0_i64,
                start_by: now + laravel::time::SignedDuration::from_hours(1),
                dispatch_seq: 1_i64,
                dispatched_at: now,
                timeout_seconds: 600_i64,
                queue_connection: None::<String>,
                queue_name: None::<String>,
                progress_total: None::<i64>,
                progress_done: 0_i64,
                progress_failed: 0_i64,
                progress_skipped: 0_i64,
                note: None::<String>,
                outcomes_json: None::<String>,
                result_json: None::<String>,
                error_json: None::<String>,
                requested_by_kind: ActorKind::Agent,
                requested_by_id: "agent:census".to_owned(),
                requested_roles_json: r#"["worker"]"#.to_owned(),
                requested_token_id: Some(bot.record.id.clone()),
                approval_id: None::<String>,
                approved_by_kind: None::<ActorKind>,
                approved_by_id: None::<String>,
                approved_at: None::<Timestamp>,
                approver_roles_json: None::<String>,
                surface: Surface::Api,
                trace_id: "census".to_owned(),
                cancel_requested_at: None::<Timestamp>,
                cancel_requested_by_kind: None::<ActorKind>,
                cancel_requested_by_id: None::<String>,
                heartbeat_at: None::<Timestamp>,
                queued_at: now,
                started_at: None::<Timestamp>,
                finished_at: None::<Timestamp>,
                panel: "main".to_owned(),
                // The contract enqueue stores, so the start compares it equal.
                contract_json: backroom::testing::contract("main", "parcels", "census").await?,
            })
            .await?;
            BackroomResult::Ok(id)
        })
        .await
        .unwrap();
    let statements = Arc::new(AtomicUsize::new(0));
    let counted_statements = Arc::clone(&statements);
    let id = run_id.clone();
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains("m15_parcels") {
                counted_statements.fetch_add(1, Ordering::SeqCst);
            }
        });
        runs::execute(&id).await
    })
    .await
    .unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(counted("census:loaded"), 1_000);
    assert_eq!(
        counted("census:unlocked"),
        1,
        "a queued body's targets are unlocked snapshots"
    );
    // The start checks' target load and the body's `models()`: two statements each.
    assert_eq!(statements.load(Ordering::SeqCst), 4);
}
