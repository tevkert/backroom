//! Inline writes against other writes: a stale set version, a row moving to another parent while
//! the set is read, two inline writes on one parent, and a late failure after the rows committed
//! inside the attempt.

use crate::common;
use crate::m43_fixtures as fx;

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use backroom::BackroomError;
use backroom::testing::{WritePoint, WriteWork};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tokio::sync::Notify;

fn app() -> Application {
    fx::app()
}

fn work<F, Fut>(f: F) -> WriteWork
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = backroom::Result<()>> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

#[laravel::test(app = app)]
async fn a_stale_set_version_is_a_conflict_whatever_it_omits(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Tabs", &[("a", 1, 1, Some(1))]).await;
    // Tab A reads the set; tab B adds a row.
    let stale = fx::lines_version(&app, &admin, id).await;
    let fresh = fx::lines_version(&app, &admin, id).await;
    let rows = json!([{ "id": lines[0] }, { "sku": "from-b" }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&fresh)) })).await;
    assert_eq!(status, 200, "{body}");
    let b_row = body["inline"]["lines"]["rows"][1]["id"].as_i64().expect("b's row");
    // A changes a quantity, omitting nothing it knew of; then A omits a row.
    for rows in [json!([{ "id": lines[0], "quantity": 5 }]), json!([])] {
        let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&stale)) })).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "record_changed");
    }
    // A stale version with nothing omitted also stops a body that names every row.
    let rows = json!([{ "id": lines[0], "quantity": 5 }, { "id": b_row }]);
    let (status, _) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&stale)) })).await;
    assert_eq!(status, 409);
    let stored = fx::stored(&app, id).await;
    assert_eq!(stored.len(), 2, "b's row survives");
    assert_eq!(stored[0].2, 1, "a's change wasn't written");
}

#[laravel::test(app = app)]
async fn an_edit_through_the_childs_own_page_moves_the_version(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Own page", &[("a", 1, 1, Some(1))]).await;
    let stale = fx::lines_version(&app, &admin, id).await;
    let response = app
        .patch(format!("{}/resources/lines/records/{}", fx::API, lines[0]))
        .token(&admin)
        .json(json!({ "quantity": 3 }))
        .await;
    response.assert_ok();
    let rows = json!([{ "id": lines[0], "unit_cents": 9 }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&stale)) })).await;
    assert_eq!(status, 409, "{body}");
}

/// Moves `line` to `invoice` inside the write that reaches the point: what a committed move
/// between the set's candidate keys and its locking read looks like to that read.
fn move_line(line: i64, invoice: i64) -> WriteWork {
    work(move || async move {
        laravel::db::table("m43_lines")
            .filter(laravel::db::col("id").eq(line))
            .update(laravel::db::Values::new().set("invoice_id", invoice))
            .await
            .map_err(BackroomError::from_laravel)?;
        Ok(())
    })
}

#[laravel::test(app = app)]
async fn a_row_that_moves_to_another_parent_while_the_set_is_read_isnt_in_it(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (a, lines) = fx::invoice(&app, "A", &[("keep", 1, 1, Some(1)), ("moves", 1, 1, Some(2))]).await;
    let (b, _) = fx::invoice(&app, "B", &[]).await;
    // Selecting the moved row is an unknown row.
    let version = fx::lines_version(&app, &admin, a).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[1], "quantity": 7 }]);
    let selected = backroom::testing::at_write_point(
        WritePoint::InlineCandidates,
        move_line(lines[1], b),
        fx::patch(&app, &admin, a, json!({ "lines": fx::set(rows, Some(&version)) })),
    )
    .await;
    assert_eq!(selected.0, 422, "{}", selected.1);
    assert_eq!(fx::paths(&selected.1)[0]["path"], json!([1, "id"]));
    // (That write rolled back the move with it.) Omitting the moving row deletes nothing of it.
    let version = fx::lines_version(&app, &admin, a).await;
    let rows = json!([{ "id": lines[0] }]);
    let (status, body) = backroom::testing::at_write_point(
        WritePoint::InlineCandidates,
        move_line(lines[1], b),
        fx::patch(&app, &admin, a, json!({ "lines": fx::set(rows, Some(&version)) })),
    )
    .await;
    // The set the write locked has one row, which it keeps: the version it was given was the
    // version of two rows, so the write is a conflict, and nothing moves or goes.
    assert_eq!(status, 409, "{body}");
    assert_eq!(fx::stored(&app, a).await.len(), 2);
}

#[laravel::test(app = app)]
async fn a_late_failure_leaves_no_row_behind(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Late", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let fail = work(|| async { Err(BackroomError::Internal("late".into())) });
    let rows = json!([{ "id": lines[0], "quantity": 2 }, { "sku": "b" }]);
    let (status, body) = backroom::testing::at_write_point(
        WritePoint::AfterMutations,
        fail,
        fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })),
    )
    .await;
    assert_eq!(status, 500, "{body}");
    assert_eq!(
        fx::stored(&app, id).await,
        vec![(lines[0], Some("a".into()), 1, Some(1))]
    );
}

// --- Two inline writes on one parent, on a scratch database --------------------------------------

fn scratch_app() -> Application {
    common::configure_scratch(fx::panel()).create()
}

/// How long the holder keeps the parent's lock once the waiter is at `BeforeLock`.
const WAIT: Duration = Duration::from_millis(400);

async fn within(wait: impl Future<Output = ()>, what: &str) -> backroom::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .map_err(|_| BackroomError::Internal(format!("timed out waiting for {what}")))
}

/// A barrier between an inline write holding the parent's lock and a second one on that parent.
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
                within(this.arrived.notified(), "the waiter at BeforeLock").await?;
                tokio::time::sleep(WAIT).await;
                if this.passed.load(Ordering::SeqCst) {
                    return Err(BackroomError::Internal("the waiter passed the lock".into()));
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
                WritePoint::AfterLock,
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
async fn a_second_inline_write_waits_for_the_first_and_meets_its_version(app: Application) {
    use laravel::testing::MakesConsoleRequests;
    app.command("migrate").await.assert_successful();
    let admin = fx::token(&app, "admin").await;
    let clerk = fx::token(&app, "clerk").await;
    let (id, lines) = fx::invoice(&app, "Both", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    // Both tokens have been used once, so neither writes its `last_used_at` mid-race.
    fx::lines_version(&app, &clerk, id).await;
    let hold = Hold::default();
    let first = json!({ "lines": fx::set(json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "first" }]), Some(&version)) });
    let second = json!({ "lines": fx::set(json!([{ "id": lines[0], "quantity": 4 }]), Some(&version)) });
    let (a, b): ((u16, Value), (u16, Value)) = tokio::join!(
        backroom::testing::at_write_point(
            WritePoint::BeforeCommit,
            hold.holder(),
            fx::patch(&app, &admin, id, first)
        ),
        async {
            within(hold.locked.notified(), "the holder").await.expect("held");
            backroom::testing::at_write_points(hold.waiter(), fx::patch(&app, &clerk, id, second)).await
        },
    );
    assert_eq!(a.0, 200, "{}", a.1);
    assert_eq!(b.0, 409, "{}", b.1);
    let stored = fx::stored(&app, id).await;
    assert_eq!(stored.len(), 3, "{stored:?}");
    assert_eq!(stored[0].2, 1, "the second write changed nothing");
}

/// Another transaction moves `sheet` to `binder` and commits while an inline write on the sheet's
/// binder waits between its candidate keys and its locking read. The writer can't read the sheet's
/// binder, so the sheet's version is the same under either binder: only the locking read's own
/// `binder = parent` keeps it out of the set.
#[laravel::test(app = scratch_app)]
async fn a_row_moved_by_another_transaction_is_not_in_the_set(app: Application) {
    use laravel::testing::MakesConsoleRequests;
    common::skip_on!(
        Sqlite,
        "SQLite has one writer: the move would wait for the inline write's own commit"
    );
    app.command("migrate").await.assert_successful();
    let clerk = fx::token(&app, "clerk").await;
    for with_version in [true, false] {
        let (a, sheets) = fx::binder(&app, "A", &["stays", "moves"]).await;
        let (b, _) = fx::binder(&app, "B", &[]).await;
        let record = app
            .get(format!("{}/resources/binders/records/{a}", fx::API))
            .token(&clerk)
            .await;
        let record: Value = record.json();
        let version = record["inline"]["sheets"]["version"]
            .as_str()
            .expect("version")
            .to_owned();
        let rows = json!([{ "id": sheets[0] }, { "id": sheets[1], "body": "edited" }]);
        let set = fx::set(rows, with_version.then_some(version.as_str()));
        let (paused, moved) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let pause = {
            let (paused, moved) = (paused.clone(), moved.clone());
            work(move || {
                let (paused, moved) = (paused.clone(), moved.clone());
                async move {
                    paused.notify_one();
                    within(moved.notified(), "the committed move").await
                }
            })
        };
        let mover = sheets[1];
        let ((status, body), ()) = tokio::join!(
            backroom::testing::at_write_point(WritePoint::InlineCandidates, pause, async {
                let response = app
                    .patch(format!("{}/resources/binders/records/{a}", fx::API))
                    .token(&clerk)
                    .json(json!({ "sheets": set }))
                    .await;
                (response.status().as_u16(), response.json())
            },),
            async {
                within(paused.notified(), "the inline write").await.expect("paused");
                app.scope(async move || {
                    laravel::db::table("m43_sheets")
                        .filter(laravel::db::col("id").eq(mover))
                        .update(laravel::db::Values::new().set("binder_id", b))
                        .await
                })
                .await
                .expect("moved and committed");
                moved.notify_one();
            },
        );
        assert_eq!(status, 422, "version {with_version}: {body}");
        assert_eq!(fx::paths(&body)[0]["path"], json!([1, "id"]), "{body}");
        assert_eq!(fx::sheets(&app, b).await, vec![(sheets[1], "moves".to_owned())]);
        assert_eq!(fx::sheets(&app, a).await, vec![(sheets[0], "stays".to_owned())]);
    }
}

/// A line's own write takes the line's lock, then its hook writes the invoice; an inline write
/// on that invoice takes the invoice's lock, then the line's. The database breaks the cycle and
/// the loser retries: both writes end, neither hangs.
#[laravel::test(app = scratch_app)]
async fn a_child_hook_that_writes_the_parent_and_an_inline_write_end_in_a_retry(app: Application) {
    use laravel::testing::MakesConsoleRequests;
    common::skip_on!(
        Sqlite,
        "SQLite has one writer: the second write waits at its first lock, so no cycle forms"
    );
    app.command("migrate").await.assert_successful();
    let admin = fx::token(&app, "admin").await;
    let clerk = fx::token(&app, "clerk").await;
    let (id, lines) = fx::invoice(&app, "Cycle", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    fx::lines_version(&app, &clerk, id).await;
    let (child_locked, inline_reached) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    // The line's write holds the line, then lets its hook run once the inline write waits on it.
    let hold_line = {
        let (child_locked, inline_reached) = (child_locked.clone(), inline_reached.clone());
        work(move || {
            let (child_locked, inline_reached) = (child_locked.clone(), inline_reached.clone());
            async move {
                child_locked.notify_one();
                within(inline_reached.notified(), "the inline write's set read").await?;
                tokio::time::sleep(WAIT).await;
                Ok(())
            }
        })
    };
    // The inline write's first set read tells the line's write to go on; a second is a retry.
    let retried = Arc::new(AtomicBool::new(false));
    let reach = {
        let (inline_reached, retried) = (inline_reached.clone(), retried.clone());
        vec![
            (
                WritePoint::InlineCandidates,
                work(move || {
                    let inline_reached = inline_reached.clone();
                    async move {
                        inline_reached.notify_one();
                        Ok(())
                    }
                }),
            ),
            (
                WritePoint::InlineCandidates,
                work(move || {
                    let retried = retried.clone();
                    async move {
                        retried.store(true, Ordering::SeqCst);
                        Ok(())
                    }
                }),
            ),
        ]
    };
    let line = lines[0];
    let raced = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::join!(
            backroom::testing::at_write_point(WritePoint::AfterLock, hold_line, async {
                let response = app
                    .patch(format!("{}/resources/lines/records/{line}", fx::API))
                    .token(&admin)
                    .json(json!({ "sku": "bump" }))
                    .await;
                (response.status().as_u16(), response.json())
            }),
            async {
                within(child_locked.notified(), "the line's lock")
                    .await
                    .expect("locked");
                let rows = json!([{ "id": line, "quantity": 5 }]);
                backroom::testing::at_write_points(
                    reach,
                    fx::patch(&app, &clerk, id, json!({ "lines": fx::set(rows, Some(&version)) })),
                )
                .await
            },
        )
    })
    .await;
    let ((child, child_body), (inline, inline_body)): ((u16, Value), (u16, Value)) = raced.expect("both writes end");
    assert_eq!(child, 200, "{child_body}");
    // The inline write waited on the line inside the cycle, so it was the one retried, and its
    // second attempt met the line's new version.
    assert_eq!(inline, 409, "{inline_body}");
    assert!(retried.load(Ordering::SeqCst), "the inline write was retried");
    let stored = fx::stored(&app, id).await;
    assert_eq!(stored[0].1.as_deref(), Some("bump"), "{stored:?}");
}
