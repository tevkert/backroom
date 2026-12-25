//! Runs on a real `database` queue and a real worker loop (`queue:work`), on a
//! file-backed SQLite database with the configured pool: durable dispatch (a lost push, a backlog
//! of two deliveries, a worker killed after reserving) and run admission under concurrency.

use crate::common;

use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use laravel::db::{col, values};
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
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![tally]
    }
}

/// How many times `tally`'s body ran for `agent:durable`.
static RAN: AtomicUsize = AtomicUsize::new(0);

/// Counts the parcels.
#[backroom::action(read_only, roles("admin", "worker"), queued)]
async fn tally(ctx: &AdminContext, parcels: Targets<Parcel>) -> backroom::Result<ActionResponse> {
    if ctx.actor.id == "agent:durable" {
        RAN.fetch_add(1, Ordering::SeqCst);
    }
    Ok(ActionResponse::message(format!("Counted {}.", parcels.len())))
}

/// The test application on its own scratch database, queueing on the `database` driver.
fn on_scratch(max_active_runs: u32) -> Application {
    let url = common::scratch().leave();
    common::configure_on(
        BackroomPanel::new("m15worker")
            .admin_roles(["admin"])
            .max_active_runs(max_active_runs)
            .discover(module_path!()),
        &url,
    )
    .with_envs([("QUEUE_CONNECTION", "database")])
    .create()
}

fn durable() -> Application {
    on_scratch(20)
}

fn admission() -> Application {
    on_scratch(1)
}

async fn parcel(app: &Application) -> String {
    let made = app
        .scope(async || {
            create!(Parcel {
                name: "p1",
                status: "open",
                owner: "team",
            })
            .await
        })
        .await
        .expect("parcel created");
    made.id.to_string()
}

async fn status(app: &Application, run_id: &str) -> String {
    let id = run_id.to_owned();
    app.scope(async move || backroom::runs::find(&id).await)
        .await
        .unwrap()
        .expect("run")
        .status
        .to_string()
}

/// Ages run `run_id`'s last push by `seconds`.
async fn age_push(app: &Application, run_id: &str, seconds: i64) {
    let id = run_id.to_owned();
    app.scope(async move || {
        let at = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(seconds))?;
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(id))
            .update(values! { dispatched_at: at })
            .await
    })
    .await
    .unwrap();
}

async fn reconcile(app: &Application) -> backroom::runs::Reconciled {
    app.scope(async || backroom::runs::reconcile().await).await.unwrap()
}

#[laravel::test(app = durable)]
async fn durable_dispatch_through_a_real_worker(app: Application) {
    app.command("migrate").await.assert_successful();
    let id = parcel(&app).await;
    let raw = common::token(&app, "agent:durable", ActorKind::Agent, &["worker"]).await;
    let queue = async |app: &Application| {
        let response = app
            .post(format!("{API}/resources/parcels/actions/tally"))
            .token(&raw)
            .json(json!({ "target_ids": [id.clone()] }))
            .await;
        response.assert_status(202);
        response.json()["run_id"].as_str().unwrap().to_owned()
    };

    // A plain run: queued until a worker takes it.
    let first = queue(&app).await;
    assert_eq!(status(&app, &first).await, "queued");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM jobs").await, 1);
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(status(&app, &first).await, "succeeded");
    assert_eq!(RAN.load(Ordering::SeqCst), 1);

    // (a) The push is lost after the commit: the reconciler pushes again, and it runs once.
    let lost = queue(&app).await;
    app.scope(async || laravel::db::table("jobs").delete().await)
        .await
        .unwrap();
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(status(&app, &lost).await, "queued", "nothing to deliver");
    age_push(&app, &lost, 121).await;
    assert_eq!(reconcile(&app).await.redispatched, 1);
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(status(&app, &lost).await, "succeeded");
    assert_eq!(RAN.load(Ordering::SeqCst), 2);

    // (b, c) A backlog: a re-dispatch while the first delivery still waits. Two deliveries, one
    // execution; the second claims nothing.
    let backlog = queue(&app).await;
    age_push(&app, &backlog, 121).await;
    assert_eq!(reconcile(&app).await.redispatched, 1);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM jobs").await, 2);
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(status(&app, &backlog).await, "succeeded");
    assert_eq!(RAN.load(Ordering::SeqCst), 3, "one execution for two deliveries");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM jobs").await, 0);

    // (d) A worker killed after reserving: its lease lapses, the redelivery is exhausted before
    // the handler (`tries = 1`), the reconciler pushes again, and the run executes once.
    let killed = queue(&app).await;
    app.scope(async || {
        let lapsed = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(61))?;
        laravel::db::table("jobs")
            .update(values! { attempts: 1_i64, reserved_at: lapsed })
            .await
    })
    .await
    .unwrap();
    app.command("queue:work --stop-when-empty").await;
    assert_eq!(
        status(&app, &killed).await,
        "queued",
        "the exhausted delivery never ran the handler"
    );
    assert_eq!(RAN.load(Ordering::SeqCst), 3);
    age_push(&app, &killed, 121).await;
    assert_eq!(reconcile(&app).await.redispatched, 1);
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(status(&app, &killed).await, "succeeded");
    assert_eq!(RAN.load(Ordering::SeqCst), 4);
    assert_eq!(
        common::count(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'runs'"
        )
        .await,
        0
    );
}

#[laravel::test(app = admission)]
async fn concurrent_first_requests_at_the_limit_admit_one(app: Application) {
    app.command("migrate").await.assert_successful();
    let id = parcel(&app).await;
    let raw = common::token(&app, "agent:eager", ActorKind::Agent, &["worker"]).await;
    let send = |key: &'static str| {
        app.post(format!("{API}/resources/parcels/actions/tally"))
            .token(&raw)
            .json(json!({ "target_ids": [id.clone()], "idempotency_key": key }))
    };
    let (one, two) = tokio::join!(send("first"), send("second"));
    let mut statuses = [one.status().as_u16(), two.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [202, 429], "{} / {}", one.text(), two.text());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await, 1);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_quotas WHERE actor_id = 'agent:eager'"
        )
        .await,
        1,
        "one quota row"
    );
    assert_eq!(
        common::count(&app, "SELECT count FROM backroom_quotas WHERE actor_id = 'agent:eager'").await,
        1
    );
    // A replay of the admitted request consumes nothing.
    let admitted = if one.status().as_u16() == 202 {
        "first"
    } else {
        "second"
    };
    send(admitted).await.assert_status(202);
    app.command("queue:work --stop-when-empty").await.assert_successful();
    assert_eq!(
        common::count(&app, "SELECT count FROM backroom_quotas WHERE actor_id = 'agent:eager'").await,
        0,
        "the quota returns to 0"
    );
}
