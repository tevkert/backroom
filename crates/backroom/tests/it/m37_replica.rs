//! A read replica that lags: the run worker reads the run it claims from the primary, and so do
//! the replies to a cancel or a decision. The "replica" is a copy of the primary taken before the
//! write, and reads don't stick to the writer after a write, so a read that goes to the replica
//! sees the row as it was.

use crate::common;

use backroom::prelude::*;
use laravel::config::database::{ConnectionConfig, Endpoint};
use laravel::db::{AssertSqlSafe, col, values};
use laravel::model::model;
use laravel::testing::MakesConsoleRequests;
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

/// A bin, whose queued action the worker runs.
#[model(table = "m37_bins")]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![count_bins, pack_bins, label_bins, weigh_bins]
    }
}

/// Counts the bins, on a worker.
#[backroom::action(read_only, roles("admin"), queued)]
async fn count_bins(bins: Targets<Bin>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", bins.len())))
}

/// Packs the bins on a worker, saving its progress as it goes: a checkpoint reads the run back.
#[backroom::action(read_only, roles("admin"), queued)]
async fn pack_bins(bins: Targets<Bin>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.advance(bins.len());
    progress.checkpoint().await?;
    Ok(ActionResponse::message(format!("Packed {}.", bins.len())))
}

/// Weighs the bins on a worker, once an approver agrees.
#[backroom::action(read_only, roles("admin"), queued, approval(by("approver")))]
async fn weigh_bins(bins: Targets<Bin>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Weighed {}.", bins.len())))
}

/// Labels the bins, once an approver agrees.
#[backroom::action(read_only, roles("admin"), approval(by("approver")))]
async fn label_bins(bins: Targets<Bin>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Labelled {}.", bins.len())))
}

/// The primary and its replica (made by [`Databases::lag`]).
struct Databases {
    primary: common::scratch::Scratch,
    replica: common::scratch::Scratch,
}

impl Databases {
    fn new() -> Self {
        Self {
            primary: common::scratch().with_sql(vec![
                "CREATE TABLE m37_bins (id BIGINT PRIMARY KEY, name VARCHAR(100) NOT NULL)".to_owned(),
                "INSERT INTO m37_bins (id, name) VALUES (1, 'b1')".to_owned(),
            ]),
            replica: common::scratch(),
        }
    }

    /// The app on the primary alone (`replica: false`), or reading from the replica without
    /// sticking to the writer after a write.
    fn app(&self, replica: bool) -> Application {
        self.app_on(
            replica,
            BackroomPanel::new("m37replica")
                .admin_roles(["admin"])
                .guardrails(|g| g.mutations_per_hour(100))
                .discover(module_path!()),
        )
    }

    /// [`app`](Self::app) around `panel`.
    fn app_on(&self, replica: bool, panel: BackroomPanel) -> Application {
        let primary = self.primary.url().to_owned();
        let replica = replica.then(|| self.replica.url().to_owned());
        common::configure_on(panel, &primary)
            .with_envs([("QUEUE_CONNECTION", "database")])
            .with_config(move |config, _| {
                if let Some(replica) = &replica {
                    let default = config.database.default.clone();
                    config.database.add_connection(
                        default,
                        ConnectionConfig::new(primary.clone())
                            .read(Endpoint::new(replica.clone()))
                            .sticky(false),
                    );
                }
            })
            .create()
    }

    /// Copies the primary as it is now into the replica, which then lags behind every later write.
    async fn lag(&self) {
        let path = self
            .replica
            .url()
            .strip_prefix("sqlite://")
            .and_then(|rest| rest.split('?').next())
            .expect("a SQLite file URL")
            .to_owned();
        let primary = common::scratch::connect(self.primary.url());
        primary
            .query(AssertSqlSafe(format!("VACUUM INTO '{path}'")))
            .unprepared()
            .await
            .expect("replica copied");
        primary.close().await;
    }

    async fn discard(self) {
        self.primary.discard().await;
        self.replica.discard().await;
    }
}

/// Migrates the primary, then queues `action` on bin 1 as an admin; returns the admin's token and
/// the run's ID.
async fn queued_run(setup: &Application, action: &str) -> (String, String) {
    setup.command("migrate").await.assert_successful();
    let admin = common::token(setup, "user:admin", ActorKind::Human, &["admin"]).await;
    let queued = setup
        .post(format!("{API}/resources/bins/actions/{action}"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"] }))
        .await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"].as_str().expect("run id").to_owned();
    (admin, run_id)
}

/// Runs `run_id` on a worker that reads from the lagging replica; returns its status, read from
/// the primary.
async fn work(databases: &Databases, run_id: &str) -> backroom::runs::RunStatus {
    let worker = databases.app(true);
    let id = run_id.to_owned();
    worker
        .scope(async move || backroom::runs::execute(&id).await)
        .await
        .expect("executed");
    drop(worker);
    let check = databases.app(false);
    let id = run_id.to_owned();
    let run = check
        .scope(async move || backroom::runs::find(&id).await)
        .await
        .expect("read")
        .expect("the run");
    run.status
}

#[tokio::test]
async fn the_worker_reads_its_claim_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (_, run_id) = queued_run(&setup, "count_bins").await;
    drop(setup);
    // The replica has the run queued and never sees the claim.
    databases.lag().await;
    assert_eq!(
        work(&databases, &run_id).await,
        backroom::runs::RunStatus::Succeeded,
        "a claim read from the replica looks unclaimed, and the run is never executed"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_checkpoint_reads_the_run_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (_, run_id) = queued_run(&setup, "pack_bins").await;
    drop(setup);
    // The replica has the run queued: a checkpoint that read it would think the run was lost.
    databases.lag().await;
    assert_eq!(
        work(&databases, &run_id).await,
        backroom::runs::RunStatus::Succeeded,
        "a checkpoint that reads the replica sees no claim and stops the run as lost"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_cancel_of_an_ended_run_reads_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (admin, run_id) = queued_run(&setup, "count_bins").await;
    let set = async |values: laravel::db::Values| {
        let id = run_id.clone();
        setup
            .scope(async move || {
                laravel::db::table("backroom_runs")
                    .filter(col("id").eq(id))
                    .update(values)
                    .await
            })
            .await
            .expect("run updated");
    };
    let now = setup.scope(async || laravel::now().timestamp()).await;
    set(values! { status: "running", attempt: 1_i64, started_at: now, heartbeat_at: now }).await;
    // The replica has the run running; the primary then sees it end.
    databases.lag().await;
    set(values! { status: "succeeded", finished_at: now }).await;
    drop(setup);

    let app = databases.app(true);
    let cancelled = app
        .post(format!("{API}/runs/{run_id}/cancel"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(
        cancelled.status(),
        409,
        "a cancel that reads the replica after matching nothing takes the run as running: {}",
        cancelled.text()
    );
    assert!(cancelled.text().contains("already ended"), "{}", cancelled.text());
    drop(app);
    databases.discard().await;
}

/// Migrates the primary and requests `action` on bin 1 as an admin; returns the approver's token
/// and the request's ID.
async fn requested(setup: &Application, action: &str) -> (String, String) {
    setup.command("migrate").await.assert_successful();
    let admin = common::token(setup, "user:admin", ActorKind::Human, &["admin"]).await;
    let approver = common::token(setup, "user:approver", ActorKind::Human, &["approver"]).await;
    let requested = setup
        .post(format!("{API}/resources/bins/actions/{action}"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"] }))
        .await;
    assert_eq!(requested.status(), 202, "{}", requested.text());
    let id = requested.json()["approval_id"]
        .as_str()
        .expect("approval id")
        .to_owned();
    (approver, id)
}

/// Decides request `id` (`approve` or `reject`) on an app reading from the lagging replica.
async fn decide(databases: &Databases, approver: &str, id: &str, decision: &str) -> Value {
    let app = databases.app(true);
    let decided = app
        .post(format!("{API}/approvals/{id}/{decision}"))
        .token(approver)
        .json(json!({}))
        .await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    let reply = decided.json();
    drop(app);
    reply
}

#[tokio::test]
async fn a_decision_replies_with_the_primary_row() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (approver, id) = requested(&setup, "label_bins").await;
    drop(setup);
    // The replica has the request pending and never sees the decision.
    databases.lag().await;
    let reply = decide(&databases, &approver, &id, "approve").await;
    assert_eq!(
        reply["data"]["status"], "executed",
        "a reply read from the replica shows the request still pending: {reply}"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_rejection_replies_with_the_primary_row() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (approver, id) = requested(&setup, "label_bins").await;
    drop(setup);
    databases.lag().await;
    let reply = decide(&databases, &approver, &id, "reject").await;
    assert_eq!(
        reply["data"]["status"], "rejected",
        "a reply read from the replica shows the request still pending: {reply}"
    );
    databases.discard().await;
}

#[tokio::test]
async fn an_approval_reply_links_the_run_it_queued() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (approver, id) = requested(&setup, "weigh_bins").await;
    drop(setup);
    // The replica has no run: the approval queues it.
    databases.lag().await;
    let reply = decide(&databases, &approver, &id, "approve").await;
    assert!(
        reply["data"]["run_id"].is_string(),
        "a run read from the replica isn't there yet, so the reply names none: {reply}"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_cancel_of_a_queued_run_replies_with_the_primary_row() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    let (admin, run_id) = queued_run(&setup, "count_bins").await;
    drop(setup);
    // The replica has the run queued and never sees the cancel.
    databases.lag().await;
    let app = databases.app(true);
    let cancelled = app
        .post(format!("{API}/runs/{run_id}/cancel"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(cancelled.status(), 202, "{}", cancelled.text());
    assert_eq!(
        cancelled.json()["data"]["status"],
        "cancelled",
        "a reply read from the replica shows the run still queued: {}",
        cancelled.text()
    );
    drop(app);
    databases.discard().await;
}

/// Sends `action` on bin 1 twice under one idempotency key, on an app reading from a replica
/// copied before the first request: the retry finds the key only on the primary. Returns both
/// replies.
async fn retried(databases: &Databases, action: &str) -> (Value, Value) {
    let setup = databases.app(false);
    setup.command("migrate").await.assert_successful();
    let admin = common::token(&setup, "user:admin", ActorKind::Human, &["admin"]).await;
    drop(setup);
    databases.lag().await;
    let app = databases.app(true);
    let mut replies = Vec::new();
    for _ in 0..2 {
        let reply = app
            .post(format!("{API}/resources/bins/actions/{action}"))
            .token(&admin)
            .json(json!({ "target_ids": ["1"], "idempotency_key": "m37-retry" }))
            .await;
        assert_eq!(reply.status(), 202, "{}", reply.text());
        replies.push(reply.json());
    }
    drop(app);
    let second = replies.pop().expect("the retry");
    (replies.pop().expect("the first"), second)
}

#[tokio::test]
async fn a_retried_queued_request_replays_its_run_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let (first, retry) = retried(&databases, "count_bins").await;
    assert!(first["run_id"].is_string(), "{first}");
    assert_eq!(
        retry["run_id"], first["run_id"],
        "the retry answers with the first run: {retry}"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_retried_approval_request_replays_its_approval_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let (first, retry) = retried(&databases, "label_bins").await;
    assert!(first["approval_id"].is_string(), "{first}");
    assert_eq!(
        retry["approval_id"], first["approval_id"],
        "the retry answers with the first request: {retry}"
    );
    databases.discard().await;
}

#[tokio::test]
async fn a_retried_request_names_the_run_its_approval_queued() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    setup.command("migrate").await.assert_successful();
    let admin = common::token(&setup, "user:admin", ActorKind::Human, &["admin"]).await;
    let approver = common::token(&setup, "user:approver", ActorKind::Human, &["approver"]).await;
    drop(setup);
    // The replica has neither the request nor the run its approval queues.
    databases.lag().await;
    let request = async |app: &Application| {
        app.post(format!("{API}/resources/bins/actions/weigh_bins"))
            .token(&admin)
            .json(json!({ "target_ids": ["1"], "idempotency_key": "m37-approved" }))
            .await
    };
    let app = databases.app(true);
    let first = request(&app).await;
    assert_eq!(first.status(), 202, "{}", first.text());
    let id = first.json()["approval_id"].as_str().expect("approval id").to_owned();
    drop(app);
    // The approver reads the request from the primary (a plain read on the replica wouldn't find
    // it yet).
    let primary = databases.app(false);
    let approved = primary
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let run_id = approved.json()["data"]["run_id"].clone();
    assert!(run_id.is_string(), "{}", approved.text());
    drop(primary);
    let app = databases.app(true);
    let retry = request(&app).await;
    assert_eq!(
        retry.status(),
        200,
        "an approved request replays as approved: {}",
        retry.text()
    );
    assert_eq!(
        retry.json()["run_id"],
        run_id,
        "a run read from the replica isn't there yet, so the retry names none: {}",
        retry.text()
    );
    drop(app);
    databases.discard().await;
}

#[tokio::test]
async fn token_lists_read_a_trip_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    let databases = Databases::new();
    let setup = databases.app(false);
    setup.command("migrate").await.assert_successful();
    let admin = common::token(&setup, "user:admin", ActorKind::Human, &["admin"]).await;
    common::token(&setup, "agent:lagging", ActorKind::Agent, &["admin"]).await;
    drop(setup);
    // The replica has the token untripped.
    databases.lag().await;
    let primary = databases.app(false);
    primary
        .scope(async || {
            laravel::db::table("backroom_tokens")
                .filter(col("actor_id").eq(common::admin_agent_id("agent:lagging", &["admin"])))
                .update(values! { tripped_mode: "read_only", tripped_reason: "mutations_per_hour" })
                .await
        })
        .await
        .expect("tripped");
    drop(primary);
    let app = databases.app(true);
    let listed = app.get(format!("{API}/tokens")).token(&admin).await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    let row = listed.json()["data"]
        .as_array()
        .expect("tokens")
        .iter()
        .find(|row| row["actor_id"] == common::admin_agent_id("agent:lagging", &["admin"]).as_str())
        .cloned()
        .expect("listed");
    assert_eq!(
        row["tripped"]["mode"], "read_only",
        "the admin list read the replica: {row}"
    );
    assert_eq!(row["can_clear_trip"], true, "{row}");
    let governance = app.get(format!("{API}/governance")).token(&admin).await;
    assert_eq!(
        governance.json()["data"]["tripped_tokens"],
        1,
        "the governance count read the replica: {}",
        governance.text()
    );
    let console = app.command("backroom:guardrails").await;
    console.assert_successful();
    assert!(
        console.output().contains("tripped "),
        "the console read the replica: {}",
        console.output()
    );
    drop(app);
    databases.discard().await;
}

/// A keyed create's retry, on an app reading from a replica copied before the first request,
/// answers the record with its inline rows and relation values read on the primary: a replay
/// writes nothing, so its whole reply is read in a transaction there.
#[tokio::test]
async fn a_replayed_create_answers_its_inline_rows_and_relations_from_the_primary() {
    crate::only_on!(Sqlite, "the replica is a copy of a SQLite file");
    use crate::m43_fixtures as m43;
    let databases = Databases::new();
    let panel = || {
        BackroomPanel::new("m37replica")
            .admin_roles(["admin"])
            .discover(m43::MODULE)
    };
    let setup = databases.app_on(false, panel());
    setup.command("migrate").await.assert_successful();
    let admin = common::token(&setup, "user:admin", ActorKind::Human, &["admin"]).await;
    let products = m43::products(&setup, &["replica-linked"]).await;
    drop(setup);
    databases.lag().await;
    let app = databases.app_on(true, panel());
    let body = json!({
        "title": "replica-replayed",
        "lines": m43::set(json!([{ "sku": "r1", "quantity": 1, "unit_cents": 5 }, { "sku": "r2", "quantity": 2, "unit_cents": 5 }]), None),
        "products": { "add": [products[0]] },
    });
    let mut replies = Vec::new();
    for _ in 0..2 {
        let reply = app
            .post(format!("{API}/resources/invoices"))
            .token(&admin)
            .header("Idempotency-Key", "m37-create")
            .json(body.clone())
            .await;
        assert_eq!(reply.status(), 201, "{}", reply.text());
        replies.push((reply.header("backroom-replayed").map(str::to_owned), reply.json()));
    }
    drop(app);
    let (replayed, retry) = replies.pop().expect("the retry");
    assert_eq!(replayed.as_deref(), Some("true"));
    assert_eq!(
        retry["inline"]["lines"]["rows"].as_array().map(Vec::len),
        Some(2),
        "the replay's inline rows are the primary's: {retry}"
    );
    assert_eq!(
        retry["data"]["products"],
        json!([products[0]]),
        "the replay's relation values are the primary's: {retry}"
    );
    databases.discard().await;
}
