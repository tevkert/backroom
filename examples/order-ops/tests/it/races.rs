//! Two creates that read the same highest `seq`: the one whose insert comes second meets the
//! first's unique `seq` and answers `409 conflict`, which the person retries. No number is taken
//! twice and nothing is half written.
//!
//! The first create is the test's own session: it inserts the next `seq` and holds it
//! uncommitted, so Ben's create reads the same highest `seq`, computes the same number and waits
//! on the unique index. The test commits once the server shows Ben's insert waiting. That needs
//! committed rows on PostgreSQL or MySQL; on SQLite the writer lock serializes the two creates
//! and both succeed, so there is nothing to assert.

use std::time::{Duration, Instant};

use backroom_test_support as support;
use laravel::Application;
use laravel::db::{AssertSqlSafe, Connection, Driver};
use laravel::testing::MakesConsoleRequests;
use serde_json::json;

use crate::common::{self, Person};

/// How many sessions of this database wait on a lock now.
async fn waiting(watch: &Connection) -> i64 {
    let sql = match support::driver() {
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
async fn a_create_that_loses_the_race_for_its_number_answers_conflict() {
    support::skip_on!(Sqlite, "the writer lock serializes the two creates, so both succeed");
    let scratch = support::scratch();
    let app: Application = common::configure_on(scratch.url()).create();
    app.command("migrate:fresh --seed --force").await.assert_successful();
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let product = common::product(&app, "OPS-001").await;
    let before = common::order(&app, "OP-1015").await;
    let next = before.seq + 1;

    let holder = support::scratch::connect(scratch.url());
    let mut first = holder.begin().await.expect("begin");
    let insert = format!(
        "INSERT INTO orders (seq, number, customer, product_id, quantity, warehouse, status, placed_on, total_cents, created_at, updated_at) \
         VALUES ({next}, 'OP-{next}', 'First session', {product}, 1, 'ams', 'pending', '2026-12-01', 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        product = product.id
    );
    first
        .query(AssertSqlSafe(insert))
        .insert()
        .await
        .expect("the first create");

    let watch = support::scratch::connect(scratch.url());
    let body = json!({ "product_id": product.id, "quantity": 1, "warehouse": "ams", "customer": "Second session" });
    let (second, waited) = tokio::join!(ben.post(&app, "/resources/orders", body), async {
        // Commit once Ben's insert waits on the held row; a create that never waits (one that
        // didn't read the same `seq`) leaves the loop at the deadline and gets its 201.
        let started = Instant::now();
        let mut waited = false;
        while started.elapsed() < Duration::from_secs(10) {
            if waiting(&watch).await > 0 {
                waited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        first.commit().await.expect("commit the first create");
        waited
    });
    assert!(
        waited,
        "Ben's create never waited on the held number: {}",
        second.text()
    );
    assert_eq!(second.status(), 409, "{}", second.text());
    assert_eq!(second.json()["error"]["code"], "conflict", "{}", second.text());

    // The first create holds the number; the second wrote nothing, and a retry takes the next.
    let held = common::order(&app, &format!("OP-{next}")).await;
    assert_eq!(held.customer, "First session");
    let retried = ben
        .post(
            &app,
            "/resources/orders",
            json!({ "product_id": product.id, "quantity": 1, "warehouse": "ams", "customer": "Second session" }),
        )
        .await;
    assert_eq!(retried.status(), 201, "{}", retried.text());
    assert_eq!(retried.json()["data"]["number"], format!("OP-{}", next + 1));

    watch.close().await;
    holder.close().await;
    scratch.drop(app).await;
}
