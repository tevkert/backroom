//! Moves against other moves and writes, on a scratch database: two moves in one partition
//! serialize on its row locks, a row that leaves its partition mid-move is a conflict, and the
//! lock order is the database's key order.

use crate::common;
use crate::m44_fixtures as fx;

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use backroom::BackroomError;
use backroom::testing::{RelationStep, WritePoint, WriteWork};
use laravel::testing::prelude::*;
use serde_json::Value;
use tokio::sync::Notify;

fn work<F, Fut>(f: F) -> WriteWork
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = backroom::Result<()>> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

fn scratch_app() -> Application {
    common::configure_scratch(fx::panel()).create()
}

fn app() -> Application {
    fx::app()
}

/// How long the first move keeps its locks once the second is about to take them.
const WAIT: Duration = Duration::from_millis(400);

async fn within(wait: impl Future<Output = ()>, what: &str) -> backroom::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .map_err(|_| BackroomError::Internal(format!("timed out waiting for {what}")))
}

/// A barrier between a move holding its partition and a second move in it.
#[derive(Clone, Default)]
struct Hold {
    locked: Arc<Notify>,
    arrived: Arc<Notify>,
    passed: Arc<AtomicBool>,
}

impl Hold {
    fn holder(&self) -> WriteWork {
        let this = self.clone();
        work(move || {
            let this = this.clone();
            async move {
                this.locked.notify_one();
                within(this.arrived.notified(), "the second move at its lock").await?;
                tokio::time::sleep(WAIT).await;
                if this.passed.load(Ordering::SeqCst) {
                    return Err(BackroomError::Internal("the second move passed the lock".into()));
                }
                Ok(())
            }
        })
    }

    fn waiter(&self) -> Vec<(WritePoint, WriteWork)> {
        let (arrived, passed) = (self.arrived.clone(), self.passed.clone());
        vec![
            (
                WritePoint::BeforeLock,
                work(move || {
                    let arrived = arrived.clone();
                    async move {
                        arrived.notify_one();
                        Ok(())
                    }
                }),
            ),
            (
                WritePoint::PartitionLocked,
                work(move || {
                    let passed = passed.clone();
                    async move {
                        passed.store(true, Ordering::SeqCst);
                        Ok(())
                    }
                }),
            ),
        ]
    }
}

#[laravel::test(app = scratch_app)]
async fn two_moves_in_one_partition_serialize(app: Application) {
    use laravel::testing::MakesConsoleRequests;
    app.command("migrate").await.assert_successful();
    let admin = fx::token(&app, "admin").await;
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Race", &[("a", 1024), ("b", 2048), ("c", 3072), ("d", 4096)]).await;
    // Both tokens have been used once, so neither writes its `last_used_at` mid-race.
    fx::version(&app, &admin, "chapters", ids[0]).await;
    fx::version(&app, &editor, "chapters", ids[0]).await;
    let hold = Hold::default();
    let (first, second): ((u16, Value), (u16, Value)) = tokio::join!(
        backroom::testing::at_write_point(
            WritePoint::BeforeCommit,
            hold.holder(),
            fx::after(&app, &admin, ids[3], None)
        ),
        async {
            within(hold.locked.notified(), "the first move").await.expect("held");
            backroom::testing::at_write_points(hold.waiter(), fx::after(&app, &editor, ids[2], None)).await
        },
    );
    assert_eq!(first.0, 200, "{}", first.1);
    assert_eq!(second.0, 200, "{}", second.1);
    // The second move read the first's committed order: `c` ends above `d`.
    assert_eq!(fx::titles(&app, book).await, ["c", "d", "a", "b"]);
    let positions: Vec<i64> = fx::chapters(&app, book).await.iter().map(|row| row.2).collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{positions:?}");
}

/// Moves `chapter` to `book` inside the move that reaches the point.
fn reparent(chapter: i64, book: i64) -> WriteWork {
    work(move || async move {
        laravel::db::table("m44_chapters")
            .filter(laravel::db::col("id").eq(chapter))
            .update(laravel::db::Values::new().set("book_id", book))
            .await
            .map_err(BackroomError::from_laravel)?;
        Ok(())
    })
}

#[laravel::test(app = app)]
async fn a_row_that_leaves_its_partition_mid_move_is_a_conflict(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (book, ids) = fx::book(&app, "Leaves", &[("a", 1024), ("b", 2048)]).await;
    let (other, _) = fx::book(&app, "Elsewhere", &[]).await;
    // Between the moved row's read and the partition's keys.
    let (status, body) = backroom::testing::at_write_point(
        WritePoint::AfterRead,
        reparent(ids[1], other),
        fx::after(&app, &editor, ids[1], None),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "record_changed", "{body}");
    // The move and the reparenting rolled back together.
    assert_eq!(fx::titles(&app, book).await, ["a", "b"]);
}

#[laravel::test(app = app)]
async fn the_partition_is_locked_in_key_order_before_any_position_is_read(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (_, ids) = fx::book(&app, "Trace", &[("c", 1024), ("a", 2048), ("b", 3072)]).await;
    let driver = common::driver();
    let ((status, body), steps) =
        backroom::testing::relation_steps(driver, fx::after(&app, &editor, ids[2], None)).await;
    assert_eq!(status, 200, "{body}");
    let partition = steps
        .iter()
        .position(|step| matches!(step, RelationStep::PartitionLock(_)))
        .expect("a partition lock");
    let RelationStep::PartitionLock(keys) = &steps[partition] else {
        unreachable!()
    };
    let expected: Vec<String> = ids.iter().map(ToString::to_string).collect();
    assert_eq!(keys, &expected, "key order, not position order");
    let locks_before = steps[..partition]
        .iter()
        .filter(|step| matches!(step, RelationStep::ParentLock(_)))
        .count();
    match driver {
        // SQLite's write lock comes first, so two moves never both read and then wait.
        laravel::db::Driver::Sqlite => assert_eq!(locks_before, 1, "{steps:?}"),
        _ => assert_eq!(locks_before, 0, "{steps:?}"),
    }
}

/// Retitles `chapter` inside the move that reaches the point.
fn retitle(chapter: i64, title: &'static str) -> WriteWork {
    work(move || async move {
        laravel::db::table("m44_chapters")
            .filter(laravel::db::col("id").eq(chapter))
            .update(laravel::db::Values::new().set("title", title))
            .await
            .map_err(BackroomError::from_laravel)?;
        Ok(())
    })
}

/// A move to where the row already is writes nothing and answers the row's version as it stands
/// under the lock, which a later write takes as `If-Match`; an actor who can't open the row gets
/// none.
#[laravel::test(app = app)]
async fn a_move_in_place_answers_the_rows_current_version(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (_, ids) = fx::book(&app, "Stays", &[("a", 1024), ("b", 2048)]).await;
    // Another column changes between the moved row's read and the partition's lock.
    let (status, body) = backroom::testing::at_write_point(
        WritePoint::AfterRead,
        retitle(ids[0], "a2"),
        fx::after(&app, &editor, ids[0], None),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], false, "{body}");
    let fresh = fx::version(&app, &editor, "chapters", ids[0]).await;
    assert_eq!(body["version"], fresh.as_str(), "{body}");
    let edited = app
        .patch(format!("{}/resources/chapters/records/{}", fx::API, ids[0]))
        .token(&editor)
        .header("if-match", format!("\"{fresh}\""))
        .json(serde_json::json!({ "title": "a3" }))
        .await;
    assert_eq!(edited.status(), 200, "{}", edited.json());

    let unopened = fx::token(&app, "unopened").await;
    let (status, body) = fx::after(&app, &unopened, ids[0], None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], false, "{body}");
    assert!(body["version"].is_null(), "{body}");
}
