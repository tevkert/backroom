//! Restore and permanent delete racing on a scratch database with a real pool. On SQLite the
//! second transaction waits on the first's `BEGIN IMMEDIATE` write lock; on PostgreSQL and MySQL
//! the second waits on the first's row lock, which an observer session sees. Either way the loser
//! reads the new state and answers `404`; one successful lifecycle audit row, and no error row.

use crate::common;

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use backroom::prelude::*;
use laravel::db::Driver;
use laravel::model::{Changes, Hooks, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tokio::sync::Notify;

#[model(table = "m13_orders", hooks)]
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

/// Both lifecycle requests have started (SQLite overlap check).
static STARTED: AtomicUsize = AtomicUsize::new(0);
/// Completed lifecycle requests (must stay zero while the first writer holds its SQLite lock).
static FINISHED: AtomicUsize = AtomicUsize::new(0);
/// Whether the second writer was held behind the first's transaction lock (SQLite `BEGIN
/// IMMEDIATE`, or a server's row lock).
static OVERLAPPED: AtomicBool = AtomicBool::new(false);
/// Servers: whether a write holds the row lock, waiting in its hook.
static HOLDING: AtomicBool = AtomicBool::new(false);
/// Servers: the holder's release, once the observer saw the other wait.
static RELEASE: LazyLock<Notify> = LazyLock::new(Notify::new);

async fn meet() {
    if common::driver() == Driver::Sqlite {
        // SQLite starts write transactions with `BEGIN IMMEDIATE`, so the second request waits
        // on the write lock while the first holds its transaction open here.
        if !HOLDING.swap(true, Ordering::SeqCst) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while STARTED.load(Ordering::SeqCst) < 2 && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            if STARTED.load(Ordering::SeqCst) == 2 && FINISHED.load(Ordering::SeqCst) == 0 {
                OVERLAPPED.store(true, Ordering::SeqCst);
            }
        }
        return;
    }
    // On a server the lock is taken before the hook: the first write here holds it; the other
    // reaches its hook (if at all) only after the holder committed.
    if !HOLDING.swap(true, Ordering::SeqCst) {
        let _ = tokio::time::timeout(Duration::from_secs(10), RELEASE.notified()).await;
    }
}

/// Servers: waits until a session on `url`'s database waits on a row lock, then releases the
/// holder.
async fn observe(url: String) {
    let sql = match common::driver() {
        Driver::Postgres => {
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'"
        }
        _ => {
            "SELECT count(*) FROM performance_schema.data_lock_waits w JOIN performance_schema.data_locks l \
             ON l.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID WHERE l.OBJECT_SCHEMA = DATABASE()"
        }
    };
    let observer = common::scratch::connect(&url);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < deadline {
        let waiting: i64 = observer
            .query(sql)
            .scalar::<i64>()
            .await
            .expect("lock waits")
            .unwrap_or(0);
        if waiting > 0 && HOLDING.load(Ordering::SeqCst) {
            OVERLAPPED.store(true, Ordering::SeqCst);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    observer.close().await;
    RELEASE.notify_one();
}

impl Hooks for Order {
    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if self.number == "race" && changes.has(Order::deleted_at) && self.deleted_at.is_none() {
            meet().await;
        }
        Ok(())
    }

    async fn deleting(&self) -> laravel::Result<()> {
        if self.number == "race" {
            meet().await;
        }
        Ok(())
    }
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }
}

/// The scratch database of this run's one test.
static DATABASE: LazyLock<String> = LazyLock::new(|| common::scratch().leave());

/// The test application on its own scratch database, with the configured pool (no
/// `refresh_database`, which would pin one connection).
fn app() -> Application {
    common::configure_on(
        BackroomPanel::new("m13race")
            .admin_roles(["admin"])
            .discover(module_path!()),
        &DATABASE,
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn run(app: &Application, raw: &str, action: &str, ids: &[&str]) -> TestResponse {
    app.post(format!("{API}/resources/orders/actions/{action}"))
        .token(raw)
        .json(json!({ "target_ids": ids }))
        .await
}

async fn lifecycle_rows(app: &Application, admin: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    for event in ["resource.restored", "resource.force_deleted"] {
        let response = app.get(format!("{API}/audit?event={event}")).token(admin).await;
        response.assert_ok();
        rows.extend(response.json()["data"].as_array().cloned().unwrap_or_default());
    }
    rows
}

#[laravel::test(app = app)]
async fn restore_and_purge_overlap_one_wins_the_other_is_404(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    app.command("migrate").await.assert_successful();
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/orders"))
        .token(&admin)
        .json(json!({ "number": "race", "status": "pending" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].to_string();
    app.delete(format!("{API}/resources/orders/records/{id}"))
        .token(&admin)
        .await
        .assert_status(204);

    let ids = [id.as_str()];
    let observed = async {
        if common::driver() != Driver::Sqlite {
            observe(DATABASE.clone()).await;
        }
    };
    let send = |action: &'static str| async {
        STARTED.fetch_add(1, Ordering::SeqCst);
        let response = run(&app, &admin, action, &ids).await;
        FINISHED.fetch_add(1, Ordering::SeqCst);
        response
    };
    let (restored, purged, ()) = tokio::join!(send("@restore"), send("@force_delete"), observed);
    assert!(
        OVERLAPPED.load(Ordering::SeqCst),
        "the second writer waited on the first's transaction lock"
    );
    let mut statuses = [restored.status().as_u16(), purged.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 404], "{} / {}", restored.text(), purged.text());

    let rows = lifecycle_rows(&app, &admin).await;
    let ok = rows.iter().filter(|row| row["outcome"] == "ok").count();
    assert_eq!(ok, 1, "exactly one lifecycle write: {rows:?}");
    assert!(
        rows.iter().all(|row| row["outcome"] != "error"),
        "the loser's 404 isn't a failed run: {rows:?}"
    );
}
