//! Approvals, the key ledger and unlocked loads.
//!
//! - Prune keeps an approved hand-off and its `approval:<id>` key while its run is live.
//! - Approve evaluates `can_run` once per target: the message and its visibility come from one
//!   collection.
//! - The approve reply masks a failure for everyone, the requester included.
//! - An all-matching run's unlocked loads apply the requester's `List` scope as of the load.
//! - A `record` filter on a key the viewer can't read matches nothing.
//! - `target_ids_truncated` only beside the ids it truncates.
//! - A refusal that names no records needs no readable key.

use crate::common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use backroom::approvals::{self, ActionRequest, TargetQuery};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{Approval, BackroomResult, PanelRuntime};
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
        f.field(Parcel::status).filterable(true);
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        // `lead` approves, but its scope is disjoint from the team's parcels.
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS).scope(
            ["lead"],
            Ops::READ | Ops::ACTIONS,
            field(Parcel::owner).eq("leads"),
        )
    }

    /// The `List` scope of the actors in [`NARROWED`] leaves out the parcel named `p4`; nothing
    /// else changes.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let narrowed = op == Op::List && NARROWED.lock().unwrap().contains(&ctx.actor.id);
        Ok(if narrowed {
            Access::Scope(FilterExpr::ne("name", "p4"))
        } else {
            decided
        })
    }

    fn actions() -> Actions<Self> {
        actions![relabel, seal, vault, peek]
    }
}

/// The same parcels, with a key agents can't read.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Crate {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Crate {
    fn fields(f: &mut Fields<Self>) {
        f.field(Crate::id).human_only();
        f.field(Crate::name);
        f.field(Crate::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![nudge]
    }
}

// --- Per-test state (tests run concurrently) ---------------------------------------------------

/// Actors whose `List` scope on parcels is narrowed.
static NARROWED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// `seal`'s `can_run` calls per armed requester: the first call after arming refuses, every later
/// one allows (a check whose answer changes between two reads).
static FLICKER: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn flicker(ctx: &AdminContext, _: &Row) -> Option<String> {
    let mut calls = FLICKER.lock().unwrap();
    let calls = calls.get_mut(&ctx.actor.id)?;
    *calls += 1;
    (*calls == 1).then(|| "This parcel is sealed.".to_owned())
}

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static SEEN: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Mutex::default);

/// Runs `hook(index)` before chunk `index` of scenario `scenario`.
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

fn seen(scenario: &str) -> Vec<String> {
    SEEN.lock().unwrap().get(scenario).cloned().unwrap_or_default()
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

// --- Actions -----------------------------------------------------------------------------------

/// Relabels the parcels in the background, once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), queued, approval(by("admin")))]
async fn relabel(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = plan;
    Ok(ActionResponse::message(format!("Relabelled {}.", parcels.len())))
}

/// Seals the parcels at once, once an admin or a lead agrees.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    approval(by("admin", "lead")),
    can_run(flicker, Parcel::status)
)]
async fn seal(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Sealed {}.", parcels.len())))
}

/// Fails with a message naming internals, once an admin agrees.
#[backroom::action(mutating, roles("worker"), approval(by("admin")))]
async fn vault(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    let _ = parcels;
    Err(BackroomError::Conflict("The vault at 10.0.0.7 said no.".into()))
}

/// Reads all matching parcels, two per chunk, as unlocked snapshots.
#[backroom::action(read_only, roles("admin", "worker"), queued, max_targets = 1_000)]
async fn peek(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&plan.scenario, index).await;
        let names: Vec<String> = chunk.models().await?.into_iter().map(|parcel| parcel.name).collect();
        SEEN.lock()
            .unwrap()
            .entry(plan.scenario.clone())
            .or_default()
            .extend(names);
    }
    Ok(ActionResponse::message("Peeked."))
}

/// Nudges crates, once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), approval(by("admin")))]
async fn nudge(crates: Targets<Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Nudged {}.", crates.len())))
}

// --- Fixtures ----------------------------------------------------------------------------------

fn app() -> Application {
    common::configure_with(common::panel().allow_self_approval(true).discover(module_path!())).create()
}

async fn runtime() -> PanelRuntime {
    backroom::panel().await.expect("panel runtime")
}

/// `n` parcels owned by the team, named `p1`..`pn`.
async fn parcels(app: &Application, n: usize) -> Vec<String> {
    app.scope(async move || {
        let mut ids = Vec::new();
        for index in 1..=n {
            let made = create!(Parcel {
                name: format!("p{index}"),
                status: "open",
                owner: "team",
            })
            .await?;
            ids.push(made.id.to_string());
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("parcels created")
}

/// Requests `action` on `ids` over HTTP as `raw`; returns the approval ID.
async fn request(app: &Application, raw: &str, slug: &str, action: &str, ids: &[String], extra: Value) -> String {
    let mut body = extra;
    body["target_ids"] = json!(ids);
    let response = app
        .post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(raw)
        .json(body)
        .await;
    let receipt = response.json();
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    response.assert_status(202);
    receipt["approval_id"].as_str().expect("an approval id").to_owned()
}

async fn approve_over_http(app: &Application, raw: &str, id: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(raw)
        .json(json!({ "reason": "ok" }))
        .await
}

async fn approval_row(app: &Application, id: &str) -> Option<Approval> {
    let id = id.to_owned();
    app.scope(async move || approvals::find(&id).await)
        .await
        .expect("approval read")
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

async fn keys(app: &Application, key: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = '{key}'"),
    )
    .await
}

/// Sets columns of approval `id` as a stored row would hold them.
async fn store(app: &Application, id: &str, values: laravel::db::Values) {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id))
            .update(values)
            .await
    })
    .await
    .expect("approval stored");
}

// --- Prune keeps a live hand-off ---------------------------------------------------------------

#[laravel::test(app = app)]
async fn prune_keeps_an_approved_hand_off_and_its_key_while_its_run_is_live(app: Application) {
    let ids = parcels(&app, 1).await;
    let bot = common::token(&app, "agent:pruned", ActorKind::Agent, &["worker"]).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let body = json!({ "input": { "scenario": "prune" }, "idempotency_key": "k-live" });
    let queue = app.scope(async || laravel::queue::fake()).await;
    let approval_id = request(&app, &bot, "parcels", "relabel", &ids, body.clone()).await;
    let approved = approve_over_http(&app, &admin, &approval_id).await;
    approved.assert_ok();
    let run_id = approved.json()["data"]["run_id"]
        .as_str()
        .expect("handed off")
        .to_owned();
    drop(queue);
    // A worker has the run, and it is still running when prune comes, eight days later.
    let started = run_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(started))
            .update(values! { status: "running", started_at: laravel::now().timestamp() })
            .await
    })
    .await
    .expect("run started");
    app.travel(std::time::Duration::from_secs(8 * 86_400));
    app.command("backroom:prune --days 7").await.assert_successful();
    assert!(
        approval_row(&app, &approval_id).await.is_some(),
        "the approved approval stays while its run is live"
    );
    assert_eq!(keys(&app, "k-live").await, 1, "its key stays too");

    // The retry answers the same approval and its run; nothing new is asked.
    let retry = app
        .post(format!("{API}/resources/parcels/actions/relabel"))
        .token(&bot)
        .json({
            let mut body = body;
            body["target_ids"] = json!(ids);
            body
        })
        .await;
    let reply = retry.json();
    assert_eq!(reply["approval_id"], approval_id.as_str(), "{reply}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await,
        1,
        "no second request"
    );

    // Once the run ended, the next prune takes the approval and its key.
    let ended = run_id.clone();
    let long_ago = laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_hours(8 * 24))
        .unwrap();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(ended))
            .update(values! { status: "succeeded", finished_at: long_ago })
            .await
    })
    .await
    .expect("run ended");
    app.command("backroom:prune --days 7").await.assert_successful();
    assert!(
        approval_row(&app, &approval_id).await.is_none(),
        "an ended hand-off goes"
    );
    assert_eq!(keys(&app, "k-live").await, 0);
}

// --- One `can_run` pass at approve ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn approve_reads_each_refusal_once_and_shows_it_from_that_one_read(app: Application) {
    let ids = parcels(&app, 1).await;
    let bot = common::token(&app, "agent:flicker", ActorKind::Agent, &["worker"]).await;
    // A lead decides, but sees none of the team's parcels.
    let lead = common::token(&app, "user:5", ActorKind::Human, &["lead"]).await;
    let id = request(&app, &bot, "parcels", "seal", &ids, json!({})).await;
    FLICKER.lock().unwrap().insert("agent:flicker".to_owned(), 0);
    let denied = approve_over_http(&app, &lead, &id).await;
    denied.assert_forbidden();
    let calls = FLICKER.lock().unwrap().get("agent:flicker").copied();
    assert_eq!(calls, Some(1), "can_run is read once per target");
    let message = denied.json()["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !message.contains(&format!("#{}", ids[0])) && !message.contains("sealed"),
        "the refused record is one the lead can't see, so it isn't named: {message}"
    );
    assert!(message.contains("1 of its records was refused"), "{message}");
    let stored = approval_row(&app, &id).await.expect("the approval");
    assert_eq!(
        stored.result.as_ref().map(|result| result["refused_ids"].clone()),
        Some(json!(ids)),
        "the refusal stores the record it refused"
    );
}

// --- The approve reply masks a failure for everyone ----------------------------------------------

#[laravel::test(app = app)]
async fn a_failed_self_approval_with_fewer_roles_gets_the_generic_failure(app: Application) {
    let ids = parcels(&app, 1).await;
    // The person holds both roles; each token acts with its own.
    common::ensure_token_user(&app, "user:7", ActorKind::Human, &["worker", "admin"]).await;
    let requester = common::token(&app, "user:7", ActorKind::Human, &["worker"]).await;
    // The same person, through a token that may approve but not run the action.
    let approver = common::token(&app, "user:7", ActorKind::Human, &["admin"]).await;
    let id = request(&app, &requester, "parcels", "vault", &ids, json!({})).await;
    let failed = approve_over_http(&app, &approver, &id).await;
    let reply = failed.json();
    assert_eq!(
        reply["error"]["message"], "It failed when it ran.",
        "the approve reply never carries the failure's text: {reply}"
    );
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    failed.assert_status(409);
    // The entitled requester reads it from the approval.
    let own = app.get(format!("{API}/approvals/{id}")).token(&requester).await.json()["data"].clone();
    assert_eq!(own["decision_reason"], "The vault at 10.0.0.7 said no.", "{own}");
    let reduced = app.get(format!("{API}/approvals/{id}")).token(&approver).await.json()["data"].clone();
    assert_eq!(reduced["decision_reason"], "It failed when it ran.", "{reduced}");
}

// --- Unlocked loads use the List scope as of the load ----------------------------------------------

#[laravel::test(app = app)]
async fn unlocked_loads_apply_the_list_policy_as_of_each_load(app: Application) {
    parcels(&app, 4).await;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let minted = rt.mint(Token::agent("peeker").role("worker")).await?;
            let actor_id = minted.acting.actor().clone().id;
            // Before chunk 2, the access hook narrows the peeker's `List` scope only: `Get`, the
            // action scope and the row itself stay as they were.
            on("narrow", move |index| {
                let actor_id = actor_id.clone();
                async move {
                    if index == 1 {
                        NARROWED.lock().unwrap().insert(actor_id);
                    }
                }
            });
            let query: TargetQuery = serde_json::from_value(json!({ "filters": { "status": { "eq": "open" } } }))?;
            let request = ActionRequest::query(query).input(json!({ "scenario": "narrow" }));
            let receipt = minted.acting.resource("parcels").run("peek", request).await?.queued()?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(
        seen("narrow"),
        ["p1", "p2", "p3"],
        "the parcel the List policy left out since the start is no longer read"
    );
}

// --- A record filter on an unreadable key matches nothing ------------------------------------------

#[laravel::test(app = app)]
async fn a_record_filter_on_an_unreadable_key_is_an_empty_list(app: Application) {
    let ids = parcels(&app, 1).await;
    let bot = common::token(&app, "agent:keyless", ActorKind::Agent, &["worker"]).await;
    request(&app, &bot, "crates", "nudge", &ids, json!({})).await;
    let target = &ids[0];
    for path in [
        format!("/approvals?resource=crates&record={target}"),
        format!("/approvals?view=waiting&resource=crates&record={target}"),
        format!("/approvals?view=history&resource=crates&record={target}"),
    ] {
        let found = app.get(format!("{API}{path}")).token(&bot).await;
        let reply = found.json();
        assert_eq!(reply["data"], json!([]), "{path}: {reply}");
        found.assert_ok();
    }
    let mcp = common::mcp_call(
        &app,
        &bot,
        "approvals_list",
        json!({ "resource": "crates", "record": target }),
    )
    .await;
    assert_eq!(mcp["data"], json!([]), "approvals_list with a record: {mcp}");
}

// --- The truncation flag comes with ids -----------------------------------------------------------

#[laravel::test(app = app)]
async fn an_approvals_truncation_flag_appears_only_with_its_ids(app: Application) {
    let ids = parcels(&app, 101).await;
    let bot = common::token(&app, "agent:wide", ActorKind::Agent, &["worker"]).await;
    let lead = common::token(&app, "user:5", ActorKind::Human, &["lead"]).await;
    let id = request(&app, &bot, "parcels", "seal", &ids[..1], json!({})).await;
    store(
        &app,
        &id,
        laravel::db::Values::new().set("target_ids", Json(ids.clone())),
    )
    .await;
    let own = app.get(format!("{API}/approvals/{id}")).token(&bot).await.json()["data"].clone();
    assert_eq!(own["target_ids"].as_array().map(Vec::len), Some(100), "{own}");
    assert_eq!(own["target_ids_truncated"], true, "{own}");
    let view = app.get(format!("{API}/approvals/{id}")).token(&lead).await.json()["data"].clone();
    assert_eq!(view["target_ids"], json!([]), "{view}");
    assert_eq!(view["target_count"], 101, "{view}");
    assert_eq!(
        view["target_ids_truncated"], false,
        "no ids are shown, so none are cut: {view}"
    );
}

// --- A refusal that names no records ---------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_refusal_naming_no_records_needs_no_readable_key(app: Application) {
    let ids = parcels(&app, 1).await;
    let bot = common::token(&app, "agent:refused", ActorKind::Agent, &["worker"]).await;
    let id = request(&app, &bot, "crates", "nudge", &ids, json!({})).await;
    // Refused over a `can_run` column the agent reads, naming no record.
    store(
        &app,
        &id,
        laravel::db::Values::new()
            .set("status", "rejected")
            .set("approved_by_id", "user:1")
            .set("decision_reason", "Nudging is paused today.")
            .set("result", json!({ "refusal_columns": ["status"], "refused_ids": [] })),
    )
    .await;
    let view = app.get(format!("{API}/approvals/{id}")).token(&bot).await.json()["data"].clone();
    assert_eq!(view["decision_kind"], "refused", "{view}");
    assert_eq!(
        view["decision_reason"], "Nudging is paused today.",
        "a refusal naming no record shows without the key: {view}"
    );
    // One that names a record still needs the key.
    store(
        &app,
        &id,
        laravel::db::Values::new()
            .set(
                "decision_reason",
                format!("Nudge can't run on 1 of these records. #{}: Paused.", ids[0]),
            )
            .set(
                "result",
                json!({ "refusal_columns": ["status"], "refused_ids": [ids[0]] }),
            ),
    )
    .await;
    let view = app.get(format!("{API}/approvals/{id}")).token(&bot).await.json()["data"].clone();
    assert_eq!(
        view["decision_reason"], "It was no longer allowed when it was approved: 1 of its records was refused.",
        "{view}"
    );
}
