//! Real lock waits and deadlocks against a commit's chunk, on a scratch database: the chunk is
//! retried from its first row and every row commits once. A write scope revoked from another
//! session between two rows of one chunk denies the rows after it. And a commit another session
//! started keeps the import slot busy for a request whose snapshot is older.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use backroom::testing::{ImportPoint, WriteWork, at_import_points};
use laravel::testing::MakesConsoleRequests;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use backroom::prelude::ActorKind;

use crate::m39_fixtures::{self, admin, checked, commit, fake_local, id, request_commit, seed};

const SHIPPED: &[u8] = b"number,status\nL-1,shipped\nL-2,shipped\nL-3,shipped\n";

/// A transaction of its own session, outside the app's pool.
struct Holder {
    tx: laravel::db::Transaction<'static>,
    connection: laravel::db::Connection,
}

impl Holder {
    async fn open(url: &str) -> Self {
        let connection = common::scratch::connect(url);
        let tx = connection.begin().await.expect("begin");
        Self { tx, connection }
    }

    async fn run(&mut self, sql: &str) {
        let query = self.tx.query(laravel::db::AssertSqlSafe(sql.to_owned()));
        let done = if sql.starts_with("SELECT") {
            query.select().await.map(drop)
        } else {
            query.statement().await.map(drop)
        };
        done.unwrap_or_else(|error| panic!("{sql}: {error}"));
    }

    async fn count(&mut self, sql: &str) -> i64 {
        let rows = self
            .tx
            .query(laravel::db::AssertSqlSafe(sql.to_owned()))
            .select()
            .await
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
        rows.first()
            .and_then(|row| row.try_get::<i64>(0).ok())
            .unwrap_or_default()
    }

    async fn commit(self) {
        self.tx.commit().await.expect("commit");
        self.connection.close().await;
    }

    async fn release(self) {
        let _ = self.tx.rollback().await;
        self.connection.close().await;
    }
}

/// The app on `scratch`, migrated, with three orders the admin's check would ship.
async fn shipped_check(app: &Application) -> (String, serde_json::Value) {
    app.command("migrate").await.assert_successful();
    seed(
        app,
        &[
            ("L-1", "open", 1, "n"),
            ("L-2", "open", 1, "n"),
            ("L-3", "open", 1, "n"),
        ],
    )
    .await;
    let admin = admin(app).await;
    let check = checked(app, &admin, "orders.csv", SHIPPED, json!({ "mode": "update" })).await;
    assert_eq!(check["result"]["data"]["would_update"], 3, "{check}");
    (admin, check)
}

/// Work for `ImportPoint::ChunkRetry`: the first retry tells the other session to go on (when it
/// waits to be told) and waits for it to end. Counts the retries.
fn after(
    go: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    retries: Arc<AtomicUsize>,
) -> WriteWork {
    let once = Arc::new(Mutex::new(Some((go, task))));
    Arc::new(move || {
        let once = once.lock().expect("the other session").take();
        let retries = Arc::clone(&retries);
        Box::pin(async move {
            retries.fetch_add(1, Ordering::SeqCst);
            if let Some((go, task)) = once {
                if let Some(go) = go {
                    let _ = go.send(());
                }
                task.await.expect("the other session");
            }
            Ok(())
        })
    })
}

/// Every order shipped once: the run's counts, the table and the audit agree.
async fn shipped_once(app: &Application, committed: &serde_json::Value) {
    assert_eq!(committed["status"], "succeeded", "{committed}");
    let summary = &committed["result"]["data"];
    assert_eq!(
        (&summary["updated"], &summary["failed"], &summary["rejected"]),
        (&json!(3), &json!(0), &json!(0)),
        "{summary}"
    );
    assert_eq!(committed["progress"]["done"], 3, "{committed}");
    assert_eq!(committed["progress"]["failed"], 0, "{committed}");
    let shipped = common::count(app, "SELECT COUNT(*) FROM m39_orders WHERE status = 'shipped'").await;
    assert_eq!(shipped, 3);
    assert_eq!(m39_fixtures::audits(app, "resource.updated", None).await, 3);
}

#[laravel::test]
async fn a_lock_wait_timeout_retries_the_whole_chunk() {
    crate::only_on!(MySql, "InnoDB lock-wait timeout (1205)");
    let scratch = common::scratch();
    let app = common::configure_on(m39_fixtures::panel(), scratch.url())
        .with_config(|config, _| {
            let database = config.section_mut::<laravel::config::database::Database>();
            for connection in database.connections.values_mut() {
                *connection = connection
                    .clone()
                    .initialize("SET SESSION innodb_lock_wait_timeout = 1");
            }
        })
        .create();
    let _disk = fake_local(&app).await;
    let (admin, check) = shipped_check(&app).await;
    // With it on, a timeout rolls back the whole transaction and the import refuses to run.
    assert_eq!(common::count(&app, "SELECT @@innodb_rollback_on_timeout").await, 0);

    let mut holder = Holder::open(scratch.url()).await;
    holder
        .run("SELECT id FROM m39_orders WHERE number = 'L-2' FOR UPDATE")
        .await;
    // The chunk waits on row 2 for a second, gets `1205`, and is retried once the lock is gone.
    let (go, told) = tokio::sync::oneshot::channel();
    let release = tokio::spawn(async move {
        // Told by the retry, or never (the sender dropped with the points): it lets go either way.
        let _ = told.await;
        holder.release().await;
    });
    let retries = Arc::new(AtomicUsize::new(0));
    let committed = at_import_points(
        vec![(ImportPoint::ChunkRetry, after(Some(go), release, Arc::clone(&retries)))],
        commit(&app, &admin, id(&check)),
    )
    .await;
    assert_eq!(retries.load(Ordering::SeqCst), 1, "{committed}");
    shipped_once(&app, &committed).await;
    scratch.drop(app).await;
}

/// The other session: once the import waits on row 2, which it holds, it asks for row 1, which
/// the import holds. `waiting` counts lock waits in this scratch database only: another test's
/// wait on the same server would let it ask too early, and the import would simply wait. The database ends the cycle by failing one of the two.
async fn close_the_cycle(mut holder: Holder, waiting: &'static str) {
    for _ in 0..400 {
        if holder.count(waiting).await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(holder.count(waiting).await > 0, "the import never waited");
    holder
        .run("SELECT id FROM m39_orders WHERE number = 'L-1' FOR UPDATE")
        .await;
    holder.release().await;
}

#[laravel::test]
async fn a_mysql_deadlock_retries_the_chunk_and_spares_the_other_session() {
    crate::only_on!(MySql, "InnoDB deadlock rolls back the whole transaction (1213)");
    let scratch = common::scratch().with_sql(vec![
        "CREATE TABLE m39_ballast (id INT PRIMARY KEY, n INT NOT NULL)".to_owned(),
        "INSERT INTO m39_ballast (id, n) WITH RECURSIVE seq (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM seq \
         WHERE i < 1000) SELECT i, 0 FROM seq"
            .to_owned(),
    ]);
    let app = common::configure_on(m39_fixtures::panel(), scratch.url()).create();
    let _disk = fake_local(&app).await;
    let (admin, check) = shipped_check(&app).await;

    // The other session is the heavier transaction, so InnoDB rolls the import's chunk back.
    let mut holder = Holder::open(scratch.url()).await;
    holder.run("UPDATE m39_ballast SET n = n + 1").await;
    holder
        .run("SELECT id FROM m39_orders WHERE number = 'L-2' FOR UPDATE")
        .await;
    let other = tokio::spawn(close_the_cycle(
        holder,
        "SELECT COUNT(*) FROM performance_schema.data_lock_waits w JOIN performance_schema.data_locks l \
         ON l.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID WHERE l.OBJECT_SCHEMA = DATABASE() \
         AND l.OBJECT_NAME = 'm39_orders'",
    ));
    let retries = Arc::new(AtomicUsize::new(0));
    let committed = at_import_points(
        vec![(ImportPoint::ChunkRetry, after(None, other, Arc::clone(&retries)))],
        commit(&app, &admin, id(&check)),
    )
    .await;
    // The other session got row 1 (its task would have panicked otherwise).
    assert_eq!(retries.load(Ordering::SeqCst), 1, "{committed}");
    shipped_once(&app, &committed).await;
    scratch.drop(app).await;
}

#[laravel::test]
async fn a_postgres_deadlock_retries_the_chunk() {
    crate::only_on!(Postgres, "PostgreSQL deadlock detection (40P01)");
    let scratch = common::scratch();
    let app = common::configure_on(m39_fixtures::panel(), scratch.url()).create();
    let _disk = fake_local(&app).await;
    let (admin, check) = shipped_check(&app).await;

    // The import waits first, so its deadlock check runs first and ends its own chunk.
    let mut holder = Holder::open(scratch.url()).await;
    holder
        .run("SELECT id FROM m39_orders WHERE number = 'L-2' FOR UPDATE")
        .await;
    let other = tokio::spawn(close_the_cycle(
        holder,
        "SELECT COUNT(*)::bigint FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
         WHERE NOT l.granted AND a.datname = current_database()",
    ));
    let retries = Arc::new(AtomicUsize::new(0));
    let committed = at_import_points(
        vec![(ImportPoint::ChunkRetry, after(None, other, Arc::clone(&retries)))],
        commit(&app, &admin, id(&check)),
    )
    .await;
    assert_eq!(retries.load(Ordering::SeqCst), 1, "{committed}");
    shipped_once(&app, &committed).await;
    scratch.drop(app).await;
}

#[laravel::test]
async fn a_scope_revoked_between_two_rows_denies_the_rest_of_the_chunk() {
    crate::only_on!(
        MySql,
        "REPEATABLE READ is MySQL's default; the chunk's preamble reads committed"
    );
    let scratch = common::scratch();
    let app = common::configure_on(m39_fixtures::panel(), scratch.url()).create();
    let _disk = fake_local(&app).await;
    app.command("migrate").await.assert_successful();
    seed(
        &app,
        &[
            ("L-1", "open", 1, "n"),
            ("L-2", "open", 1, "n"),
            ("L-3", "open", 1, "n"),
            ("L-4", "open", 1, "n"),
        ],
    )
    .await;
    let clerk = common::token(&app, "user:grant-1", ActorKind::Human, &["clerk"]).await;
    app.scope(async || {
        let grant = laravel::db::Values::new().set("actor", "user:grant-1".to_owned());
        common::insert_rows("m39_grants", vec![grant]).await
    })
    .await
    .expect("granted");
    let file = b"number,status\nL-1,shipped\nL-2,shipped\nL-3,shipped\nL-4,shipped\n";
    let check = checked(&app, &clerk, "orders.csv", file, json!({ "mode": "update" })).await;
    assert_eq!(check["result"]["data"]["would_update"], 4, "{check}");

    // Before row 3, another session takes the clerk's grant away, and commits.
    let url = scratch.url().to_owned();
    let revoke: WriteWork = Arc::new(move || {
        let url = url.clone();
        Box::pin(async move {
            let connection = common::scratch::connect(&url);
            let mut tx = connection.begin().await.expect("begin");
            tx.query("DELETE FROM m39_grants WHERE actor = 'user:grant-1'")
                .statement()
                .await
                .expect("revoked");
            tx.commit().await.expect("commit");
            connection.close().await;
            Ok(())
        })
    });
    let noop: WriteWork = Arc::new(|| Box::pin(async { Ok(()) }));
    let committed = at_import_points(
        vec![
            (ImportPoint::Row, Arc::clone(&noop)),
            (ImportPoint::Row, noop),
            (ImportPoint::Row, revoke),
        ],
        commit(&app, &clerk, id(&check)),
    )
    .await;
    // Its result is the requester's, who may no longer write: the board and the audit tell.
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["progress"]["done"], 2, "{committed}");
    assert_eq!(committed["progress"]["skipped"], 2, "{committed}");
    assert_eq!(committed["progress"]["failed"], 0, "{committed}");
    let shipped = common::count(&app, "SELECT COUNT(*) FROM m39_orders WHERE status = 'shipped'").await;
    assert_eq!(shipped, 2, "rows 3 and 4 stay as they were");
    assert_eq!(m39_fixtures::audits(&app, "resource.updated", Some("denied")).await, 2);
    scratch.drop(app).await;
}

#[laravel::test]
async fn a_commit_that_started_after_the_requests_snapshot_keeps_the_slot() {
    crate::only_on!(
        MySql,
        "a plain read in a REPEATABLE READ transaction reads its snapshot"
    );
    let scratch = common::scratch();
    let app = common::configure_on(m39_fixtures::panel(), scratch.url()).create();
    let _disk = fake_local(&app).await;
    let (admin, check) = shipped_check(&app).await;
    let first = commit(&app, &admin, id(&check)).await;
    shipped_once(&app, &first).await;
    let second = checked(
        &app,
        &admin,
        "orders.csv",
        b"number,status\nL-1,open\n",
        json!({ "mode": "update" }),
    )
    .await;
    // The slot's counter left high with no commit live, so the request recounts it.
    app.scope(async || {
        laravel::db::table("backroom_quotas")
            .filter(laravel::db::col("name").eq("import") & laravel::db::col("actor_kind").eq("kernel"))
            .update(laravel::db::values! { count: 1_i64 })
            .await
    })
    .await
    .expect("the counter set high");
    // Inside the request's transaction, once it has read (its snapshot is fixed), another session
    // starts a commit on the same resource: the first one, running again.
    let (url, first_id) = (scratch.url().to_owned(), id(&first).to_owned());
    let started: WriteWork = Arc::new(move || {
        let (url, first_id) = (url.clone(), first_id.clone());
        Box::pin(async move {
            laravel::db::table("backroom_runs").count().await.expect("a read");
            let mut holder = Holder::open(&url).await;
            holder
                .run(&format!(
                    "UPDATE backroom_runs SET status = 'running' WHERE id = '{first_id}'"
                ))
                .await;
            holder.commit().await;
            Ok(())
        })
    });
    let reply = at_import_points(
        vec![(ImportPoint::Admitting, started)],
        request_commit(&app, &admin, "orders", id(&second)),
    )
    .await;
    assert_eq!(reply.status(), 409, "{}", reply.json());
    assert_eq!(reply.json()["error"]["key"], "import.busy", "{}", reply.json());
    scratch.drop(app).await;
}
