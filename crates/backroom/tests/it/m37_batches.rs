//! The maintenance loads take bounded batches: the reconciler's three selections, each pass,
//! and the expiry of overdue approvals, batch by batch until none is left.

use crate::common;

use backroom::prelude::*;
use backroom::runs::Reconciled;
use laravel::db::{AssertSqlSafe, col, values};
use laravel::model::{create, model};
use laravel::testing::MakesConsoleRequests;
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
    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![tally, ship, stubborn]
    }
}

/// Counts the parcels, on a worker.
#[backroom::action(read_only, roles("admin"), queued)]
async fn tally(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", parcels.len())))
}

/// Ships the parcels, once an approver agrees.
#[backroom::action(read_only, roles("admin"), approval(by("approver")))]
async fn ship(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Shipped {}.", parcels.len())))
}

/// Ships the parcels, once an approver agrees; the expiry test's trigger keeps its requests
/// pending, as a decision that took the row and rolled back would.
#[backroom::action(read_only, roles("admin"), approval(by("approver")))]
async fn stubborn(parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Shipped {}.", parcels.len())))
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m37batches")
        .admin_roles(["admin"])
        .max_active_runs(50)
        .discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn parcels(app: &Application, n: usize) -> Vec<i64> {
    app.scope(async move || {
        let mut made = Vec::new();
        for index in 1..=n {
            let parcel = create!(Parcel {
                name: format!("p{index}"),
                status: "open",
                owner: "team",
            })
            .await?;
            made.push(parcel.id);
        }
        Ok::<_, laravel::Error>(made)
    })
    .await
    .expect("parcels made")
}

/// Queues `n` runs of `tally` that no worker takes; returns their IDs.
async fn queued_runs(app: &Application, n: usize) -> Vec<String> {
    let target = parcels(app, 1).await[0];
    let admin = common::token(app, "user:admin", ActorKind::Human, &["admin"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let mut ids = Vec::new();
    for _ in 0..n {
        let response = app
            .post(format!("{API}/resources/parcels/actions/tally"))
            .token(&admin)
            .json(json!({ "target_ids": [target.to_string()] }))
            .await;
        assert_eq!(response.status(), 202, "{}", response.text());
        ids.push(response.json()["run_id"].as_str().expect("run id").to_owned());
    }
    drop(queue);
    ids
}

/// Sets run `id`'s `values`.
async fn set_run(app: &Application, id: &str, values: laravel::db::Values) {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(values)
            .await
    })
    .await
    .expect("run updated");
}

fn ago(seconds: i64) -> Timestamp {
    laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_secs(seconds))
        .expect("in range")
}

/// One reconciler pass taking at most 2 runs per selection.
async fn pass(app: &Application) -> Reconciled {
    app.scope(async || backroom::testing::batch_size(2, backroom::runs::reconcile()).await)
        .await
        .expect("reconciled")
}

#[laravel::test(app = app)]
async fn a_pass_ends_one_batch_of_expired_runs(app: Application) {
    for id in queued_runs(&app, 5).await {
        set_run(&app, &id, values! { start_by: ago(60) }).await;
    }
    assert_eq!(pass(&app).await.not_started, 2);
    assert_eq!(pass(&app).await.not_started, 2);
    assert_eq!(pass(&app).await.not_started, 1);
}

#[laravel::test(app = app)]
async fn a_pass_ends_one_batch_of_lost_runs(app: Application) {
    for id in queued_runs(&app, 5).await {
        set_run(
            &app,
            &id,
            values! { status: "running", attempt: 1_i64, started_at: ago(600), heartbeat_at: ago(600) },
        )
        .await;
    }
    assert_eq!(pass(&app).await.worker_lost, 2);
    assert_eq!(pass(&app).await.worker_lost, 2);
    assert_eq!(pass(&app).await.worker_lost, 1);
}

/// Runs one pass on a fake queue; returns what it re-dispatched, as the pushed runs' IDs, sorted.
async fn redispatched(app: &Application) -> Vec<String> {
    let queue = app.scope(async || laravel::queue::fake()).await;
    let done = pass(app).await;
    let mut pushed: Vec<String> = queue
        .pushed::<backroom::runs::RunJob>()
        .iter()
        .map(|pushed| pushed.job().run_id.clone())
        .collect();
    drop(queue);
    pushed.sort();
    assert_eq!(done.redispatched, pushed.len() as u64);
    pushed
}

fn sorted(ids: &[String]) -> Vec<String> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids
}

async fn dispatch_seq(app: &Application, id: &str) -> i64 {
    let id = id.to_owned();
    app.scope(async move || backroom::runs::find(&id).await)
        .await
        .expect("read")
        .expect("the run")
        .dispatch_seq
}

#[laravel::test(app = app)]
async fn runs_waiting_out_their_backoff_leave_the_batch_to_due_ones(app: Application) {
    let runs = queued_runs(&app, 4).await;
    // Pushed twice, 3 minutes ago: the second push waits 4 minutes, so these aren't due. They are
    // the oldest pushes, first in a batch that didn't filter them.
    for id in &runs[..2] {
        set_run(&app, id, values! { dispatch_seq: 2_i64, dispatched_at: ago(200) }).await;
    }
    // Pushed once, 3 minutes ago: due after 2.
    for id in &runs[2..] {
        set_run(&app, id, values! { dispatch_seq: 1_i64, dispatched_at: ago(180) }).await;
    }
    assert_eq!(redispatched(&app).await, sorted(&runs[2..]));
    for id in &runs[..2] {
        assert_eq!(dispatch_seq(&app, id).await, 2, "still waiting out its backoff");
    }
}

#[laravel::test(app = app)]
async fn each_push_waits_its_own_backoff(app: Application) {
    let runs = queued_runs(&app, 3).await;
    // Five minutes after its second push a run is due (4 minutes), after its third it isn't (8),
    // and after its first it is (2).
    set_run(&app, &runs[0], values! { dispatch_seq: 2_i64, dispatched_at: ago(300) }).await;
    set_run(&app, &runs[1], values! { dispatch_seq: 3_i64, dispatched_at: ago(300) }).await;
    set_run(&app, &runs[2], values! { dispatch_seq: 1_i64, dispatched_at: ago(150) }).await;
    assert_eq!(redispatched(&app).await, sorted(&[runs[0].clone(), runs[2].clone()]));
}

#[laravel::test(app = app)]
async fn a_batch_takes_the_oldest_pushes_first(app: Application) {
    let runs = queued_runs(&app, 3).await;
    // All due; the newest run was pushed longest ago.
    set_run(&app, &runs[0], values! { dispatch_seq: 1_i64, dispatched_at: ago(150) }).await;
    set_run(&app, &runs[1], values! { dispatch_seq: 1_i64, dispatched_at: ago(300) }).await;
    set_run(&app, &runs[2], values! { dispatch_seq: 1_i64, dispatched_at: ago(400) }).await;
    assert_eq!(redispatched(&app).await, sorted(&runs[1..]));
}

#[laravel::test(app = app)]
async fn overdue_approvals_expire_in_batches(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    for id in parcels(&app, 5).await {
        app.post(format!("{API}/resources/parcels/actions/ship"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()] }))
            .await
            .assert_status(202);
    }
    app.travel(std::time::Duration::from_secs(2 * 3600));
    let (expired, batches) = app
        .scope(async || {
            backroom::testing::batch_size(2, async {
                let expired = backroom::approvals::expire_overdue().await;
                (expired, backroom::testing::expiry_batches())
            })
            .await
        })
        .await;
    assert_eq!(expired.expect("expired"), 5);
    assert_eq!(batches, 3, "2, 2 and 1");
}

#[laravel::test(app = app)]
async fn a_batch_size_of_zero_still_reads_one_at_a_time(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    for id in parcels(&app, 2).await {
        app.post(format!("{API}/resources/parcels/actions/ship"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()] }))
            .await
            .assert_status(202);
    }
    app.travel(std::time::Duration::from_secs(2 * 3600));
    // An empty batch would count as full and never move past the last ID.
    let expired = app
        .scope(async || {
            backroom::testing::batch_size(0, async {
                tokio::time::timeout(
                    std::time::Duration::from_secs(10),
                    backroom::approvals::expire_overdue(),
                )
                .await
            })
            .await
        })
        .await;
    assert_eq!(expired.expect("finished").expect("expired"), 2);
}

/// The trigger that puts a `stubborn` request back to pending whenever it is expired.
fn stubborn_trigger() -> Vec<&'static str> {
    match common::driver() {
        laravel::db::Driver::Sqlite => vec![
            "CREATE TRIGGER m37_stubborn AFTER UPDATE OF status ON backroom_approvals FOR EACH ROW \
             WHEN NEW.action_name = 'stubborn' AND NEW.status = 'expired' \
             BEGIN UPDATE backroom_approvals SET status = 'pending' WHERE id = NEW.id; END",
        ],
        laravel::db::Driver::Postgres => vec![
            "CREATE FUNCTION m37_keep_pending() RETURNS trigger AS $$ \
             BEGIN NEW.status := 'pending'; RETURN NEW; END $$ LANGUAGE plpgsql",
            "CREATE TRIGGER m37_stubborn BEFORE UPDATE ON backroom_approvals FOR EACH ROW \
             WHEN (NEW.action_name = 'stubborn' AND NEW.status = 'expired') \
             EXECUTE FUNCTION m37_keep_pending()",
        ],
        _ => vec![
            "CREATE TRIGGER m37_stubborn BEFORE UPDATE ON backroom_approvals FOR EACH ROW \
             BEGIN IF NEW.action_name = 'stubborn' AND NEW.status = 'expired' THEN \
             SET NEW.status = 'pending'; END IF; END",
        ],
    }
}

#[tokio::test]
async fn a_row_left_pending_is_not_read_twice() {
    let scratch = common::scratch();
    let app = common::configure_on(panel(), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    app.scope(async || {
        let connection = laravel::db::default_connection()?;
        for sql in stubborn_trigger() {
            connection.query(AssertSqlSafe(sql)).unprepared().await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("trigger made");
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let made = parcels(&app, 3).await;
    // The stubborn request first: the lowest ID, so a batch that re-read it would take it again.
    for (action, id) in [("stubborn", made[0]), ("ship", made[1]), ("ship", made[2])] {
        app.post(format!("{API}/resources/parcels/actions/{action}"))
            .token(&admin)
            .json(json!({ "target_ids": [id.to_string()] }))
            .await
            .assert_status(202);
        // IDs are time-ordered; a new millisecond keeps them in request order.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    app.travel(std::time::Duration::from_secs(2 * 3600));
    let batches = app
        .scope(async || {
            backroom::testing::batch_size(2, async {
                backroom::approvals::expire_overdue().await.expect("expired");
                backroom::testing::expiry_batches()
            })
            .await
        })
        .await;
    assert_eq!(batches, 2, "the stubborn row, then past it: 2 and 1");
    let audit = app
        .get(format!("{API}/audit?event=approval.expired"))
        .token(&admin)
        .await;
    let rows = audit.json()["data"].as_array().map_or(0, Vec::len);
    assert_eq!(
        rows,
        3,
        "one expiry each, the stubborn request's once: {}",
        audit.text()
    );
    scratch.drop(app).await;
}
