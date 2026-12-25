//! The key ledger and the runs storage.
//!
//! - A named connection's reservation is released only when nothing committed: a COMMIT that
//!   fails keeps it `reserved` (`outcome_unknown`), and so does the body's own error (laravel
//!   doesn't confirm its rollback); a refusal before the body frees it; a
//!   keyed token mint whose after-commit work fails answers `already_ran` and mints no second
//!   token.
//! - Each claim owns its row (`claim_id`), so an older caller never settles a recreated row, and
//!   prune keeps the keys of live approvals and runs.
//! - An immediate request's key is 1–128 characters; a dry run ignores the key, a reveal's too.
//! - Two read-alls in one second never return each other's runs.
//! - `backroom_runs`' unique index includes the resource.
//! - Identities compare exactly (case-distinct ids, keys and roles), and
//!   `backroom_notifications(run_id)` is indexed.

use crate::common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use backroom::Notice;
use backroom::action::{ModelAction, Secret};
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::testing::{MakesConsoleRequests, TestResponse};
use laravel::time::Timestamp;
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";

// --- Models: reports on the `analytics` connection, items and memos on the default one ---------

/// A report on the named `analytics` connection (its own scratch database).
#[model(table = "ledger_reports", connection = "analytics")]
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
        actions![stamp]
    }
}

#[model(table = "m15_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Item {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![tally, rotate].with(Toggle)
    }
}

#[model(table = "m15_memos")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub team: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![memo_actions::tally]
    }
}

// --- Per-scenario counters and pauses (tests run concurrently) ----------------------------------

static CALLS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

fn calls(scenario: &str) -> usize {
    CALLS.lock().unwrap().get(scenario).copied().unwrap_or(0)
}

fn bump(scenario: &str) {
    *CALLS.lock().unwrap().entry(scenario.to_owned()).or_default() += 1;
}

/// Scenarios whose COMMIT already failed once.
static FAULTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// A pause: the body signals `entered`, then waits for `release`.
#[derive(Default)]
struct Pause {
    entered: Notify,
    release: Notify,
}

static PAUSES: LazyLock<Mutex<HashMap<String, Arc<Pause>>>> = LazyLock::new(Mutex::default);

fn pause(scenario: &str) -> Arc<Pause> {
    Arc::clone(PAUSES.lock().unwrap().entry(scenario.to_owned()).or_default())
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct StampInput {
    /// What the body does: `commit_fault-*` makes the COMMIT fail once, `fail-*` returns an
    /// error, `hold-*` waits to be released, anything else just counts.
    pub scenario: String,
}

/// Stamps reports, on the `analytics` connection's transaction.
#[backroom::action(read_only, roles("admin"))]
async fn stamp(reports: Targets<Report>, input: StampInput) -> backroom::Result<ActionResponse> {
    let scenario = input.scenario;
    bump(&scenario);
    if scenario.starts_with("commit_fault") && FAULTED.lock().unwrap().insert(scenario.clone()) {
        // A deferred foreign key: the insert succeeds, the COMMIT fails.
        laravel::db::connection("analytics")?
            .table("ledger_notes")
            .insert(values! { report_id: 999_999_i64 })
            .await?;
    }
    if scenario.starts_with("fail") {
        return Err(BackroomError::Internal("the warehouse is down".into()));
    }
    if scenario.starts_with("hold") {
        let gate = pause(&scenario);
        gate.entered.notify_one();
        gate.release.notified().await;
    }
    Ok(ActionResponse::message(format!("Stamped {}.", reports.len())))
}

/// Tallies items in the background.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn tally(items: Targets<Item>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.advance(items.len());
    Ok(ActionResponse::message("Tallied."))
}

mod memo_actions {
    use backroom::prelude::*;

    /// Tallies memos in the background (the same action name as the items' one).
    #[backroom::action(read_only, roles("admin", "worker"), queued)]
    pub async fn tally(memos: Targets<super::Memo>, progress: Progress) -> backroom::Result<ActionResponse> {
        progress.advance(memos.len());
        Ok(ActionResponse::message("Tallied."))
    }
}

/// Shows a new secret for the item.
#[backroom::action(destructive, roles("admin"), reveals)]
async fn rotate(_items: Targets<Item>) -> backroom::Result<ActionResponse> {
    bump("rotate");
    Ok(ActionResponse::message("Rotated.").reveal(Secret::new("Item key", "s3cret")))
}

/// Actors for whom `toggle` needs an approval (valid for 30 days).
static GATED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn gate(actor_id: &str, gated: bool) {
    let mut gates = GATED.lock().unwrap();
    gates.retain(|id| id != actor_id);
    if gated {
        gates.push(actor_id.to_owned());
    }
}

/// Runs at once, or needs an admin's approval for the actors in `GATED`; counts by actor.
struct Toggle;

impl Action for Toggle {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "toggle"
    }
    fn label(&self) -> &'static str {
        "Toggle"
    }
    fn description(&self) -> &'static str {
        "Toggles."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if GATED.lock().unwrap().contains(&ctx.actor.id) {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".into()],
                ttl_seconds: 30 * 86_400,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "worker"]
    }
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            bump(&format!("toggle:{}", ctx.actor.id));
            Ok(ActionResponse::message("Toggled."))
        })
    }
}

impl ModelAction<Item> for Toggle {}

// --- The application ----------------------------------------------------------------------------

fn panel() -> BackroomPanel {
    BackroomPanel::new("m15-ledger")
        .admin_roles(["admin"])
        .discover(module_path!())
}

/// Adds the `analytics` connection on its own scratch database, enforcing foreign keys.
fn with_analytics(builder: laravel::foundation::ApplicationBuilder) -> Application {
    let analytics = common::scratch().leave();
    builder
        .with_config(move |config, _| {
            config.database.add_connection(
                "analytics",
                match common::driver() {
                    laravel::db::Driver::Sqlite => laravel::config::database::ConnectionConfig::new(analytics.clone())
                        .initialize("PRAGMA foreign_keys = ON"),
                    _ => laravel::config::database::ConnectionConfig::new(analytics.clone()),
                },
            );
        })
        .create()
}

/// The in-memory test application.
fn app() -> Application {
    with_analytics(common::configure_with(panel()))
}

/// The application on its own scratch databases with the configured pools: real commits and
/// concurrent connections, on both connections (the caller runs `migrate`).
fn on_scratch() -> Application {
    with_analytics(common::configure_on(panel(), &common::scratch().leave()))
}

fn commit_fault() -> Application {
    on_scratch()
}
fn body_error() -> Application {
    on_scratch()
}
fn claim() -> Application {
    on_scratch()
}

async fn migrate(app: &Application) {
    app.command("migrate").await.assert_successful();
}

/// The `analytics` tables (a test's named connection isn't migrated) and one report; returns its
/// id.
async fn report(app: &Application) -> String {
    app.scope(async || -> laravel::Result<i64> {
        let analytics = laravel::db::connection("analytics")?;
        analytics
            .query(laravel::db::AssertSqlSafe(common::reports_table_sql("ledger_reports")))
            .statement()
            .await?;
        // A deferred foreign key, so an insert succeeds and the COMMIT fails. MySQL checks foreign
        // keys at once, so there the column has none (its commit-fault test skips it).
        let notes = match common::driver() {
            laravel::db::Driver::Sqlite => {
                "create table if not exists ledger_notes (id integer primary key autoincrement not null, \
                 report_id integer not null references ledger_reports (id) deferrable initially deferred)"
            }
            laravel::db::Driver::Postgres => {
                "create table if not exists ledger_notes (id bigserial primary key, \
                 report_id bigint not null references ledger_reports (id) deferrable initially deferred)"
            }
            _ => "create table if not exists ledger_notes (id bigint auto_increment primary key, report_id bigint not null)",
        };
        analytics.query(notes).statement().await?;
        let at: Timestamp = "2026-01-01T00:00:00Z".parse().expect("time");
        analytics
            .table("ledger_reports")
            .insert_get_id(values! { name: "Q1", created_at: at, updated_at: at }, "id")
            .await
    })
    .await
    .expect("analytics tables")
    .to_string()
}

async fn item(app: &Application) -> String {
    app.scope(async || {
        create!(Item {
            name: "A",
            status: "open"
        })
        .await
    })
    .await
    .expect("item created")
    .id
    .to_string()
}

async fn memo(app: &Application) -> String {
    app.scope(async || {
        create!(Memo {
            title: "A",
            team: "ops"
        })
        .await
    })
    .await
    .expect("memo created")
    .id
    .to_string()
}

fn body(id: &str, input: Value, key: Option<&str>) -> Value {
    let mut body = json!({ "target_ids": [id], "input": input });
    if let Some(key) = key {
        body["idempotency_key"] = json!(key);
    }
    body
}

async fn stamp_http(app: &Application, raw: &str, id: &str, scenario: &str, key: &str) -> TestResponse {
    app.post(format!("{API}/resources/reports/actions/stamp"))
        .token(raw)
        .json(body(id, json!({ "scenario": scenario }), Some(key)))
        .await
}

async fn ledger(app: &Application, key: &str) -> Vec<(String, Option<String>)> {
    let key = key.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_action_keys")
            .filter(col("idempotency_key").eq(key))
            .select(["receipt", "state"])
            .get::<(String, Option<String>)>()
            .await
    })
    .await
    .expect("ledger rows")
}

async fn count(app: &Application, sql: String) -> i64 {
    common::count_sql(app, sql).await
}

// --- No release on an ambiguous commit -----------------------------------------------------------

#[laravel::test(app = commit_fault)]
async fn a_failed_commit_on_a_named_connection_keeps_the_reservation(app: Application) {
    crate::skip_on!(MySql, "MySQL has no deferred foreign key, so no COMMIT fails");
    migrate(&app).await;
    let id = report(&app).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let first = stamp_http(&app, &ada, &id, "commit_fault-1", "k-commit").await;
    first.assert_status(500);
    assert_eq!(calls("commit_fault-1"), 1);
    assert_eq!(
        ledger(&app, "k-commit").await,
        [("done".to_owned(), Some("reserved".to_owned()))],
        "the reservation outlives a COMMIT whose outcome it can't know"
    );
    let retry = stamp_http(&app, &ada, &id, "commit_fault-1", "k-commit").await;
    let reply = retry.json();
    assert_eq!(reply["error"]["code"], "outcome_unknown", "{reply}");
    retry.assert_status(409);
    assert_eq!(calls("commit_fault-1"), 1, "the body never ran again");
}

#[laravel::test(app = body_error)]
async fn a_body_error_on_a_named_connection_keeps_the_key(app: Application) {
    // The body returned an error: laravel-rust-database 0.3.0 doesn't confirm that its rollback
    // reached the database, so the key stays reserved.
    migrate(&app).await;
    let id = report(&app).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    stamp_http(&app, &ada, &id, "fail-1", "k-fail").await.assert_status(500);
    assert_eq!(
        ledger(&app, "k-fail").await,
        [("done".to_owned(), Some("reserved".to_owned()))],
        "an unconfirmed rollback keeps the reservation"
    );
    let retry = stamp_http(&app, &ada, &id, "fail-1", "k-fail").await;
    assert_eq!(retry.json()["error"]["code"], "outcome_unknown", "{}", retry.text());
    retry.assert_status(409);
    assert_eq!(calls("fail-1"), 1, "the body never ran again");
    // A refusal before the body (a missing target) reserves nothing.
    app.post(format!("{API}/resources/reports/actions/stamp"))
        .token(&ada)
        .json(body("404", json!({ "scenario": "missing" }), Some("k-missing")))
        .await
        .assert_status(404);
    assert!(ledger(&app, "k-missing").await.is_empty());
    // A success settles the reservation.
    stamp_http(&app, &ada, &id, "ok-1", "k-ok").await.assert_ok();
    let rows = ledger(&app, "k-ok").await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.starts_with("done:"), "{rows:?}");
    assert_eq!(rows[0].1.as_deref(), Some("done"));
}

#[laravel::test(app = app)]
async fn a_keyed_mint_whose_after_commit_work_fails_already_ran(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let mint = json!({
        "name": "after-commit",
        "label": "new",
        "on_behalf_of": "user:1",
        "actor_kind": "agent",
        "roles": ["admin"],
        "idempotency_key": "k-mint-ac",
    });
    let first = backroom::testing::before_commit(
        || async {
            laravel::db::after_commit(|| async { Err(laravel::Error::msg("the mail server is down")) })
                .await
                .expect("registered");
        },
        async { app.post(format!("{API}/tokens")).token(&ada).json(mint.clone()).await },
    )
    .await;
    assert_eq!(first.json()["error"]["code"], "after_commit_failed", "{}", first.json());
    let tokens = "SELECT COUNT(*) FROM backroom_tokens WHERE name = 'after-commit'";
    assert_eq!(count(&app, tokens.into()).await, 1, "the mint committed");
    let retry = app.post(format!("{API}/tokens")).token(&ada).json(mint).await;
    let reply = retry.json();
    assert_eq!(reply["error"]["code"], "already_ran", "{reply}");
    retry.assert_status(409);
    assert_eq!(count(&app, tokens.into()).await, 1, "no second token");
}

// --- Claim ownership and prune --------------------------------------------------------------------

#[laravel::test(app = claim)]
async fn an_older_claim_never_settles_a_recreated_row(app: Application) {
    migrate(&app).await;
    let id = report(&app).await;
    // The newer request's report: on a server the older one holds its own report's row lock
    // until it commits, so a newer request on the same report would wait behind it.
    let other = if common::driver() == laravel::db::Driver::Sqlite {
        id.clone()
    } else {
        report(&app).await
    };
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let held = pause("hold-claim");
    let older = stamp_http(&app, &ada, &id, "hold-claim", "k-claim");
    let newer = async {
        held.entered.notified().await;
        // The older reservation's row is gone (as an old row's prune leaves it), and a new
        // request claims the key again and finishes first. On SQLite, `older` holds `analytics`'s
        // database-wide `BEGIN IMMEDIATE` write lock while paused, so recreate the newer settled
        // claim directly on the default connection's ledger table instead of running a second
        // concurrent transaction on `analytics`.
        let newer = if common::driver() == laravel::db::Driver::Sqlite {
            app.scope(async || {
                laravel::db::table("backroom_action_keys")
                    .filter(col("idempotency_key").eq("k-claim"))
                    .update(values! {
                        claim_id: "newer-claim-id",
                        receipt: "done:newer-audit",
                        state: "done",
                    })
                    .await
            })
            .await
            .expect("recreated claim");
            None
        } else {
            app.scope(async || {
                laravel::db::table("backroom_action_keys")
                    .filter(col("idempotency_key").eq("k-claim"))
                    .delete()
                    .await
            })
            .await
            .expect("row deleted");
            Some(stamp_http(&app, &ada, &other, "plain-claim", "k-claim").await)
        };
        let settled = ledger(&app, "k-claim").await;
        held.release.notify_one();
        (newer, settled)
    };
    let (older, (newer, settled)) = tokio::join!(older, newer);
    older.assert_ok();
    if let Some(newer) = newer {
        newer.assert_ok();
    }
    assert_eq!(settled.len(), 1);
    assert_eq!(
        ledger(&app, "k-claim").await,
        settled,
        "the older claim's settle left the newer claim's row alone"
    );
}

#[laravel::test(app = app)]
async fn prune_keeps_the_keys_of_live_approvals_and_runs(app: Application) {
    let id = item(&app).await;
    let bot = common::token(&app, "agent:pruner", ActorKind::Agent, &["worker"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let toggle = |key: &str| {
        app.post(format!("{API}/resources/items/actions/toggle"))
            .token(&bot)
            .json(body(&id, json!({}), Some(key)))
    };
    // A gated request (its approval lives 30 days), a queued run, and a direct run.
    gate("agent:pruner", true);
    let gated = toggle("k-gated").await;
    gated.assert_status(202);
    let approval_id = gated.json()["approval_id"].as_str().unwrap().to_owned();
    let queued = app
        .post(format!("{API}/resources/items/actions/tally"))
        .token(&bot)
        .json(body(&id, json!({}), Some("k-run")))
        .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().unwrap().to_owned();
    gate("agent:pruner", false);
    toggle("k-direct").await.assert_ok();
    assert_eq!(calls("toggle:agent:pruner"), 1);
    drop(queue);

    app.travel(std::time::Duration::from_secs(8 * 86_400));
    app.command("backroom:prune --days 7").await.assert_successful();
    assert_eq!(
        ledger(&app, "k-gated").await.len(),
        1,
        "a pending approval keeps its key"
    );
    assert_eq!(ledger(&app, "k-run").await.len(), 1, "a queued run keeps its key");
    assert!(
        ledger(&app, "k-direct").await.is_empty(),
        "a finished direct run's key goes"
    );

    // The policy turned immediate: the retry still answers the approval, and nothing runs.
    let replay = toggle("k-gated").await;
    let reply = replay.json();
    assert_eq!(reply["approval_id"], approval_id.as_str(), "{reply}");
    assert_eq!(calls("toggle:agent:pruner"), 1, "the body never ran for the gated key");
    let again = app
        .post(format!("{API}/resources/items/actions/tally"))
        .token(&bot)
        .json(body(&id, json!({}), Some("k-run")))
        .await;
    assert_eq!(again.json()["run_id"], run_id.as_str(), "{}", again.json());
}

// --- Immediate keys and reveal dry runs ---------------------------------------------------------

#[laravel::test(app = app)]
async fn an_immediate_requests_key_is_1_to_128_characters(app: Application) {
    let id = item(&app).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let long = "k".repeat(129);
    for key in ["", long.as_str()] {
        let response = app
            .post(format!("{API}/resources/items/actions/toggle"))
            .token(&ada)
            .json(body(&id, json!({}), Some(key)))
            .await;
        let reply = response.json();
        assert!(reply["error"]["fields"]["idempotency_key"].is_array(), "{reply}");
        response.assert_status(422);
    }
    assert_eq!(calls("toggle:user:1"), 0, "nothing ran");
    // A dry run ignores the key.
    app.post(format!("{API}/resources/items/actions/toggle/dry-run"))
        .token(&ada)
        .json(body(&id, json!({}), Some("")))
        .await
        .assert_ok();
}

#[laravel::test(app = app)]
async fn a_reveals_dry_run_needs_no_key(app: Application) {
    let id = item(&app).await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let dry = app
        .post(format!("{API}/resources/items/actions/rotate/dry-run"))
        .token(&ada)
        .json(body(&id, json!({}), None))
        .await;
    let reply = dry.json();
    assert_eq!(reply["status"], "dry_run", "{reply}");
    dry.assert_ok();
    // The run itself still needs one.
    let run = app
        .post(format!("{API}/resources/items/actions/rotate"))
        .token(&ada)
        .json(body(&id, json!({}), None))
        .await;
    run.assert_status(422);
    assert!(run.json()["error"]["fields"]["idempotency_key"].is_array());
    assert_eq!(calls("rotate"), 0);
}

// --- The read-all marker --------------------------------------------------------------------------

async fn run_notice(app: &Application, id: &str, run_id: &str) {
    let (id, run_id) = (id.to_owned(), run_id.to_owned());
    app.scope(async move || {
        let now = laravel::now().timestamp();
        laravel::db::table("backroom_notifications")
            .insert(values! { id: id.clone(), title: format!("Run {run_id}"), tone: "neutral", run_id: run_id.clone(), trace_id: "t", created_at: now })
            .await?;
        laravel::db::table("backroom_notification_recipients")
            .insert(values! { notification_id: id, kind: "role", value: "ops", created_at: now })
            .await
    })
    .await
    .expect("notice inserted");
}

#[laravel::test(app = app)]
async fn two_read_alls_in_one_second_return_only_their_own_runs(app: Application) {
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let second = Timestamp::from_second(laravel::now().timestamp().as_second() + 60).unwrap();
    app.travel_to(second);
    run_notice(&app, "n-a", "run-a").await;
    let first = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    assert_eq!(first.json()["data"], json!({ "marked": 1, "run_ids": ["run-a"] }));
    run_notice(&app, "n-b", "run-b").await;
    let next = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    assert_eq!(
        next.json()["data"],
        json!({ "marked": 1, "run_ids": ["run-b"] }),
        "the second read-all returns only the run it marked"
    );
}

// --- Runs are unique per resource -----------------------------------------------------------------

#[laravel::test(app = app)]
async fn one_key_queues_same_named_actions_on_two_resources(app: Application) {
    let (item, memo) = (item(&app).await, memo(&app).await);
    let bot = common::token(&app, "agent:twins", ActorKind::Agent, &["worker"]).await;
    let _queue = app.scope(async || laravel::queue::fake()).await;
    let on_items = app
        .post(format!("{API}/resources/items/actions/tally"))
        .token(&bot)
        .json(body(&item, json!({}), Some("k-twin")))
        .await;
    on_items.assert_status(202);
    let on_memos = app
        .post(format!("{API}/resources/memos/actions/tally"))
        .token(&bot)
        .json(body(&memo, json!({}), Some("k-twin")))
        .await;
    let reply = on_memos.json();
    assert_eq!(reply["status"], "queued", "{reply}");
    on_memos.assert_status(202);
    assert_ne!(reply["run_id"], on_items.json()["run_id"]);
}

// --- Exact identities and the notifications' run index ------------------------------------------

#[laravel::test(app = app)]
async fn identities_compare_exactly(app: Application) {
    let id = item(&app).await;
    let upper = common::token(&app, "agent:Case", ActorKind::Agent, &["worker"]).await;
    let lower = common::token(&app, "agent:case", ActorKind::Agent, &["worker"]).await;
    let _queue = app.scope(async || laravel::queue::fake()).await;
    let queue = async |raw: &str, key: &str| {
        let response = app
            .post(format!("{API}/resources/items/actions/tally"))
            .token(raw)
            .json(body(&id, json!({}), Some(key)))
            .await;
        response.assert_status(202);
        response.json()["run_id"].as_str().unwrap().to_owned()
    };
    let a = queue(&upper, "K").await;
    let b = queue(&lower, "K").await;
    let c = queue(&lower, "k").await;
    assert_ne!(a, b, "case-distinct actors hold distinct keys");
    assert_ne!(b, c, "case-distinct keys are distinct");
    let listed = |raw: String| {
        let app = &app;
        async move {
            let page = app.get(format!("{API}/runs")).token(&raw).await.json();
            let mut ids: Vec<String> = page["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|run| run["id"].as_str().unwrap().to_owned())
                .collect();
            ids.sort();
            ids
        }
    };
    assert_eq!(listed(upper.clone()).await, [a]);
    let mut own = vec![b, c];
    own.sort();
    assert_eq!(listed(lower.clone()).await, own);

    // Roles: a notice to `Ops` reaches `Ops`, never `ops`.
    let ops = common::token(&app, "user:3", ActorKind::Human, &["ops"]).await;
    let upper_ops = common::token(&app, "user:4", ActorKind::Human, &["Ops"]).await;
    app.scope(async || Notice::new("Upper").to_roles(["Ops"]).send().await)
        .await
        .expect("sent");
    let titles = |raw: String| {
        let app = &app;
        async move {
            let page = app.get(format!("{API}/notifications")).token(&raw).await.json();
            page["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|notice| notice["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    assert!(titles(ops).await.is_empty());
    assert_eq!(titles(upper_ops).await, ["Upper"]);
}

#[laravel::test(app = app)]
async fn notifications_are_indexed_by_run(app: Application) {
    let indexed = common::indexes(&app, "backroom_notifications")
        .await
        .iter()
        .filter(|index| index.columns.iter().any(|column| column == "run_id"))
        .count();
    assert_eq!(indexed, 1, "backroom_notifications(run_id) has an index");
}
