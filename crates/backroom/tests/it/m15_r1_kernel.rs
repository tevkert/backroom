//! Run freshness and selectors.
//!
//! - An approval made before its action ran in the background (no per-target hashes) isn't
//!   handed off; an approved run without valid hashes treats every target as changed.
//! - An all-matching run's unlocked reads re-apply the frozen query in the requester's `List`
//!   scope.
//! - Explicit `target_ids` honour `min(max_targets, 100)`, and a keyed `@restore` hashes its
//!   `if_trashed_at`.

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use backroom::approvals::{self, ActionRequest, ApprovalStatus, TargetQuery};
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use backroom::{BackroomResult, PanelRuntime};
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
        f.field(Parcel::name).searchable(true);
        f.field(Parcel::status).filterable(true);
        f.field(Parcel::owner).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["worker"], Ops::READ | Ops::ACTIONS, field(Parcel::owner).eq("team"))
            // A `List` scope narrower than `Get` and the action scope.
            .scope(["picker"], Ops::LIST, field(Parcel::name).ne("unlisted"))
            .scope(["picker"], Ops::GET, field(Parcel::owner).ne("secret"))
            .scope(["picker"], Ops::ACTIONS, field(Parcel::status).ne("frozen"))
    }

    fn actions() -> Actions<Self> {
        actions![gated, peek, pair]
    }
}

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

// --- Per-test hooks and records (tests run concurrently) ------------------------------------

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static SEEN: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Mutex::default);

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

/// Sweeps the parcels in chunks of two, once an admin agrees.
#[backroom::action(mutating, roles("admin", "worker"), queued, approval(by("admin")))]
async fn gated(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    for (index, chunk) in parcels.chunks(2).into_iter().enumerate() {
        hook(&plan.scenario, index).await;
        chunk
            .run(async |rows: Vec<Parcel>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m15_parcels")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "swept" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Swept."))
}

/// Reads all matching parcels, two per chunk, as unlocked snapshots.
#[backroom::action(read_only, roles("admin", "picker"), queued, max_targets = 1_000)]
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

/// Pairs at most two parcels, at once.
#[backroom::action(mutating, roles("admin", "worker"), max_targets = 2)]
async fn pair(parcels: Targets<Parcel>, plan: Plan) -> backroom::Result<ActionResponse> {
    let _ = (parcels, plan);
    Ok(ActionResponse::message("Paired."))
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
            let made = create!(Parcel {
                name: name.as_str(),
                status: status.as_str(),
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

fn by_ids(scenario: &str, ids: &[String]) -> ActionRequest {
    ActionRequest::targets(ids.to_vec()).input(json!({ "scenario": scenario }))
}

// --- Approvals and runs without per-target hashes ------------------------------------------------

#[laravel::test(app = app)]
async fn an_approval_from_before_its_action_was_queued_is_not_handed_off(app: Application) {
    let ids = parcels(&app, &[("u1", "open", "team"), ("u2", "open", "team")]).await;
    let request = by_ids("upgrade", &ids);
    let (approval_id, approved) = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("upgrader").role("worker")).await?.acting;
            let receipt = bot.resource("parcels").run("gated", request).await?.pending()?;
            // As an older approval row would be: no per-target hashes, no surface.
            laravel::db::table("backroom_approvals")
                .filter(col("id").eq(receipt.approval_id.clone()))
                .update(
                    laravel::db::Values::new()
                        .set("target_hashes_json", None::<String>)
                        .set("surface", None::<String>),
                )
                .await?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t-upgrade");
            let _queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await;
            BackroomResult::Ok((receipt.approval_id, approved.map(|view| view.status)))
        })
        .await
        .unwrap();
    let error = approved.expect_err("the hand-off is refused");
    assert!(
        error.public_message().contains("request it again"),
        "{}",
        error.public_message()
    );
    let approval = app
        .scope(async move || approvals::find(&approval_id).await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(approval.status, ApprovalStatus::Failed);
    assert!(
        approval
            .decision_reason
            .as_deref()
            .unwrap_or_default()
            .contains("before this action ran in the background"),
        "{:?}",
        approval.decision_reason
    );
    assert_eq!(approval.run_id, None);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 0);
    assert_eq!(statuses(&app, &ids).await, ["open", "open"]);
}

#[laravel::test(app = app)]
async fn an_approved_run_without_hashes_treats_every_target_as_changed(app: Application) {
    let ids = parcels(
        &app,
        &[
            ("h1", "open", "team"),
            ("h2", "open", "team"),
            ("h3", "open", "team"),
            ("h4", "open", "team"),
        ],
    )
    .await;
    let edited = ids[2].parse::<i64>().unwrap();
    // Between chunks, the third target is edited.
    on("no-hashes", move |index| async move {
        if index == 1 {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(edited))
                .update(values! { name: "edited" })
                .await
                .unwrap();
        }
    });
    let request = by_ids("no-hashes", &ids);
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let bot = rt.mint(Token::agent("hashless").role("worker")).await?.acting;
            let receipt = bot.resource("parcels").run("gated", request).await?.pending()?;
            let admin = rt.context(human("user:1", &["admin"]), Surface::Web, "t-hashless");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &admin, &receipt.approval_id, None).await?;
            let run_id = approved.run_id.clone().expect("handed off");
            // The run's hashes are gone (or unreadable): nothing proves a target unchanged.
            laravel::db::table("backroom_runs")
                .filter(col("id").eq(run_id.clone()))
                .update(laravel::db::Values::new().set("target_hashes_json", "not json"))
                .await?;
            drop(queue);
            runs::execute(&run_id).await?;
            BackroomResult::Ok(run_id)
        })
        .await
        .unwrap();
    let run = run_row(&app, &run_id).await;
    assert_eq!(
        statuses(&app, &ids).await[2],
        "open",
        "the target edited between chunks is never written"
    );
    assert_ne!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.progress_done, 0, "no target is fresh without its hash");
}

// --- Unlocked reads re-apply the frozen query ------------------------------------------------------

#[laravel::test(app = app)]
async fn unlocked_reads_re_apply_the_frozen_query_in_the_list_scope(app: Application) {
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
    // Before chunk 2, one target leaves the picker's `List` scope only: its `Get` and action
    // scopes, and the query's own filter, still hold it.
    let moved = ids[3].parse::<i64>().unwrap();
    on("list-scope", move |index| async move {
        if index == 1 {
            laravel::db::table("m15_parcels")
                .filter(col("id").eq(moved))
                .update(values! { name: "unlisted" })
                .await
                .unwrap();
        }
    });
    let picker = common::user(&app, "picker@example.com", "picker").await;
    let picker_id = picker.id;
    let run_id = app
        .scope(async move || {
            let rt = runtime().await;
            let person = rt.user(picker_id).await?;
            let query: TargetQuery = serde_json::from_value(json!({ "filters": { "status": { "eq": "open" } } }))?;
            let request = ActionRequest::query(query).input(json!({ "scenario": "list-scope" }));
            let receipt = person.resource("parcels").run("peek", request).await?.queued()?;
            BackroomResult::Ok(receipt.run_id)
        })
        .await
        .unwrap();
    assert_eq!(run_row(&app, &run_id).await.status, RunStatus::Succeeded);
    assert_eq!(
        seen("list-scope"),
        ["m1", "m2", "m3"],
        "the target that left the List scope is no longer read"
    );
}

// --- Request selectors -------------------------------------------------------------------------

async fn post(app: &Application, raw: &str, path: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}{path}")).token(raw).json(body).await
}

#[laravel::test(app = app)]
async fn explicit_target_ids_honour_max_targets_on_run_and_dry_run(app: Application) {
    let ids = parcels(
        &app,
        &[("t1", "open", "team"), ("t2", "open", "team"), ("t3", "open", "team")],
    )
    .await;
    let raw = common::token(&app, "agent:pairer", ActorKind::Agent, &["worker"]).await;
    let body = json!({ "target_ids": ids, "input": { "scenario": "pair" } });
    for path in [
        "/resources/parcels/actions/pair",
        "/resources/parcels/actions/pair/dry-run",
    ] {
        let response = post(&app, &raw, path, body.clone()).await;
        assert_eq!(response.status().as_u16(), 422, "{path}: {}", response.text());
        assert!(
            response.text().contains("At most 2 targets."),
            "{path}: {}",
            response.text()
        );
    }
    let two = json!({ "target_ids": &ids[..2], "input": { "scenario": "pair" } });
    post(&app, &raw, "/resources/parcels/actions/pair/dry-run", two.clone())
        .await
        .assert_ok();
    post(&app, &raw, "/resources/parcels/actions/pair", two)
        .await
        .assert_ok();
}

async fn order(app: &Application, raw: &str, number: &str) -> String {
    let created = post(
        app,
        raw,
        "/resources/orders",
        json!({ "number": number, "status": "pending" }),
    )
    .await;
    created.assert_status(201);
    created.json()["data"]["id"].to_string()
}

async fn trash(app: &Application, raw: &str, id: &str) -> String {
    let response = app
        .delete(format!("{API}/resources/orders/records/{id}"))
        .token(raw)
        .await;
    response.assert_status(204);
    response
        .headers()
        .get("backroom-trashed-at")
        .and_then(|value| value.to_str().ok())
        .expect("a soft delete names its trash")
        .to_owned()
}

#[laravel::test(app = app)]
async fn a_keyed_restore_hashes_its_trash_marker(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = order(&app, &ada, "K-1").await;
    let first = trash(&app, &ada, &id).await;
    let restore = |marker: &str| json!({ "target_ids": [id], "if_trashed_at": marker, "idempotency_key": "restore-1" });
    post(&app, &ada, "/resources/orders/actions/@restore", restore(&first))
        .await
        .assert_ok();
    let second = trash(&app, &ada, &id).await;
    assert_ne!(first, second);

    // The same key with another deletion's marker is another request.
    let reused = post(&app, &ada, "/resources/orders/actions/@restore", restore(&second)).await;
    assert_eq!(reused.status().as_u16(), 409, "{}", reused.text());
    assert_eq!(reused.json()["error"]["code"], "conflict", "{}", reused.text());
    // The same marker again is the same request: its receipt.
    let replayed = post(&app, &ada, "/resources/orders/actions/@restore", restore(&first)).await;
    assert_eq!(replayed.status().as_u16(), 409, "{}", replayed.text());
    assert_eq!(replayed.json()["error"]["code"], "already_ran", "{}", replayed.text());
    // A dry run ignores the key and checks the marker against the record now.
    post(
        &app,
        &ada,
        "/resources/orders/actions/@restore/dry-run",
        restore(&second),
    )
    .await
    .assert_ok();
}

// --- A run's truncation flag goes with the IDs it shows -------------------------------------------

#[laravel::test(app = app)]
async fn a_runs_truncation_flag_appears_only_with_its_ids(app: Application) {
    let specs: Vec<(String, &str, &str)> = (0..101).map(|n| (format!("p{n}"), "open", "team")).collect();
    let specs: Vec<(&str, &str, &str)> = specs
        .iter()
        .map(|(name, status, owner)| (name.as_str(), *status, *owner))
        .collect();
    parcels(&app, &specs).await;
    let raw = common::token(&app, "agent:counter", ActorKind::Agent, &["picker"]).await;
    let queued = post(
        &app,
        &raw,
        "/resources/parcels/actions/peek",
        json!({ "target_query": { "filters": { "status": { "eq": "open" } } }, "input": { "scenario": "count" } }),
    )
    .await;
    assert!(queued.status().is_success(), "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();

    let shown = app.get(format!("{API}/runs/{run_id}")).token(&raw).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["target_count"], 101);
    assert_eq!(shown.json()["data"]["target_ids"].as_array().map(Vec::len), Some(100));
    assert_eq!(shown.json()["data"]["target_ids_truncated"], true, "{}", shown.text());

    let listed = app.get(format!("{API}/runs")).token(&raw).await;
    listed.assert_ok();
    let row = &listed.json()["data"][0];
    assert_eq!(row["target_ids"], Value::Null);
    assert_eq!(
        row["target_ids_truncated"], false,
        "a list row shows no IDs, so none are cut: {row}"
    );
}
