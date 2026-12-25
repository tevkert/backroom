//! Each race uses a database of its own. Requests synchronize before either transaction begins.
use crate::{common, m65_fixtures::*};
use backroom::prelude::*;
use laravel::db::{AssertSqlSafe, Connection, Driver};
use laravel::testing::{TestResponse, prelude::*};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Barrier;

async fn race(app: &Application, action: &str, first: &[&str], second: &[&str]) -> [TestResponse; 2] {
    let a = admin(app).await;
    let b = common::token(app, "user:17", ActorKind::Human, &["admin"]).await;
    let barrier = Arc::new(Barrier::new(2));
    let attempt = async |token: &str, key: &str, ids: &[&str]| {
        let start = barrier.clone();
        backroom::testing::before_claim(
            move || async move {
                start.wait().await;
            },
            async {
                app.post(format!("{API}/resources/tickets/actions/{action}"))
                    .token(token)
                    .json(json!({
                        "target_ids":ids, "idempotency_key":key
                    }))
                    .await
            },
        )
        .await
    };
    let (a, b) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(attempt(&a, "left", first), attempt(&b, "right", second))
    })
    .await
    .expect("both requests reached the claim");
    [a, b]
}

#[laravel::test]
async fn a_pair_of_moves_only_changes_the_shared_row_once() {
    let scratch = common::scratch();
    let app = common::configure_on(panel(), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    for (action, why) in [
        ("confirm", "Not while Status is Confirmed."),
        ("claim", "Not while Assignee is set."),
    ] {
        let id = seed(&app, "race-single").await;
        let replies = race(&app, action, &[&id], &[&id]).await;
        let winner = replies.iter().position(|r| r.status() == 200).expect("one winner");
        assert_eq!(replies[winner].json()["result"]["updated"], 1);
        let lost = &replies[1 - winner];
        assert_eq!(lost.status(), 403, "{}", lost.text());
        assert!(lost.text().contains(why), "{}", lost.text());
        let ticket = read(&app, &id).await;
        if action == "claim" {
            assert_eq!(ticket.assignee_id, Some([42, 17][winner]));
        } else {
            assert_eq!(ticket.status, Status::Confirmed);
        }
        assert_eq!(
            common::count_sql(
                &app,
                format!(
                    "SELECT COUNT(*) FROM backroom_audit_logs WHERE event='action.executed' AND action_name='{action}'"
                )
            )
            .await,
            1
        );
    }
    assert_eq!(seen("race-single"), 1);
    let a = seed(&app, "race-left").await;
    let shared = seed(&app, "race-shared").await;
    let b = seed(&app, "race-right").await;
    let replies = race(&app, "partial", &[&a, &shared], &[&shared, &b]).await;
    let mut total = 0;
    for reply in replies {
        assert_eq!(reply.status(), 200, "{}", reply.text());
        let body = reply.json();
        let outcomes = &body["outcomes"];
        assert_eq!(outcomes["completed"], body["result"]["updated"]);
        total += outcomes["completed"].as_u64().unwrap();
        if outcomes["completed"] == 1 {
            assert_eq!(outcomes["rejected"][0]["id"], shared);
            assert_eq!(outcomes["rejected"][0]["reason_code"], "refused");
        }
    }
    assert_eq!(total, 3);
    for title in ["race-shared", "race-left", "race-right"] {
        assert_eq!(seen(title), 1);
    }
    scratch.drop(app).await;
}

/// How many sessions of this database wait on a lock now.
async fn waiting(watch: &Connection) -> i64 {
    let sql = match common::driver() {
        Driver::Postgres => {
            "SELECT COUNT(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'"
        }
        _ => {
            "SELECT COUNT(*) FROM performance_schema.data_lock_waits w \
             JOIN performance_schema.threads t ON t.THREAD_ID = w.REQUESTING_THREAD_ID \
             WHERE t.PROCESSLIST_DB = DATABASE()"
        }
    };
    watch
        .query(AssertSqlSafe(sql))
        .scalar::<i64>()
        .await
        .expect("lock waits")
        .unwrap_or(0)
}

#[laravel::test]
async fn a_committed_raw_move_wins_before_the_locked_read() {
    let scratch = common::scratch();
    let app = common::configure_on(panel(), scratch.url()).create();
    app.command("migrate").await.assert_successful();
    let token = admin(&app).await;
    let id = seed(&app, "race-raw").await;
    let holder = common::scratch::connect(scratch.url());
    let mut first = holder.begin().await.unwrap();
    first
        .query(AssertSqlSafe(format!(
            "UPDATE m65_tickets SET status='cancelled' WHERE id={id}"
        )))
        .update()
        .await
        .unwrap();
    let ids = [id.as_str()];
    let second = act(&app, &token, "confirm", &ids);
    let reply = if common::driver() == Driver::Sqlite {
        first.commit().await.unwrap();
        second.await
    } else {
        let watch = common::scratch::connect(scratch.url());
        let (reply, waited) = tokio::join!(second, async {
            let start = Instant::now();
            let mut waited = false;
            while start.elapsed() < Duration::from_secs(10) {
                if waiting(&watch).await > 0 {
                    waited = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            first.commit().await.unwrap();
            waited
        });
        assert!(waited, "{}", reply.text());
        reply
    };
    assert_eq!(reply.status(), 403, "{}", reply.text());
    assert!(reply.text().contains("Not while Status is Cancelled."));
    assert_eq!(read(&app, &id).await.status, Status::Cancelled);
    assert_eq!(seen("race-raw"), 0);
    drop(holder);
    scratch.drop(app).await;
}

#[laravel::test(app = app)]
async fn moved_before_worker_start_skips_only_that_key(app: Application) {
    let token = admin(&app).await;
    let a = seed(&app, "worker-ok").await;
    let b = seed(&app, "worker-refused").await;
    let run = queued(&app, &token, "some_later", &[&a, &b]).await;
    app.scope(async || set(b.parse().unwrap(), "cancelled").await).await;
    let done = deliver(&app, &run).await;
    assert_eq!((done.progress_done, done.progress_skipped), (1, 1));
    assert!(done.outcomes_json.unwrap().contains("refused"));
    assert_eq!(seen("worker-refused"), 0);
    assert_eq!(seen("worker-ok"), 1);
}
