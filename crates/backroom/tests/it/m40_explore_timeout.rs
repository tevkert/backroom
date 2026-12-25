//! Explore's timeout on each database: the server ends a slow statement (PostgreSQL's
//! `statement_timeout`, MySQL's `max_execution_time`) and the connection goes back to the pool as
//! it was; a backstop deadline ends what the server didn't, and that connection is closed; SQLite
//! has the deadline alone. The quota charge never joins the application's transaction. Each test
//! runs on its own scratch database, since it commits.

use std::time::{Duration, Instant};

use crate::common;

use backroom::prelude::*;
use laravel::db::{AssertSqlSafe, Driver};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const BUDGET: Duration = Duration::from_millis(300);
const ROWS: i64 = 40;

pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    /// A view whose every row costs time to read.
    #[model(table = "m40_slow")]
    #[derive(Admin)]
    pub struct Slow {
        pub id: i64,
        pub label: String,
        pub amount: i64,
        pub seen_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Slow {
        fn options(o: &mut Options<Self>) {
            o.slug("slow")
                .aggregates(|a| a.timeout(std::time::Duration::from_millis(300)));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    /// The table under it, read at full speed.
    #[model(table = "m40_slow_base")]
    #[derive(Admin)]
    pub struct Fast {
        pub id: i64,
        pub label: String,
        pub amount: i64,
        pub seen_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Fast {
        fn options(o: &mut Options<Self>) {
            o.slug("fast")
                .aggregates(|a| a.timeout(std::time::Duration::from_millis(300)));
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

/// The base table and the slow view, per database.
fn slow_sql() -> Vec<String> {
    match common::driver() {
        Driver::Sqlite => vec![
            "create table m40_slow_base (id integer primary key autoincrement not null, label varchar not null, \
             amount bigint not null, seen_at datetime not null)"
                .to_owned(),
            // Counting twenty million rows before the first one comes back.
            "create view m40_slow as select b.id, b.label, b.amount, b.seen_at from m40_slow_base b \
             join (with recursive n(i) as (select 1 union all select i + 1 from n where i < 20000000) \
             select max(i) as m from n) x on x.m > 0"
                .to_owned(),
        ],
        Driver::Postgres => vec![
            "create table m40_slow_base (id bigserial primary key, label varchar(50) not null, \
             amount bigint not null, seen_at timestamp(0) not null)"
                .to_owned(),
            "create function m40_slow_amount(v bigint) returns bigint language plpgsql volatile as \
             $$ begin perform pg_sleep(0.05); return v; end $$"
                .to_owned(),
            "create view m40_slow as select id, label, m40_slow_amount(amount) as amount, seen_at \
             from m40_slow_base"
                .to_owned(),
        ],
        Driver::MySql | Driver::MariaDb => vec![
            "create table m40_slow_base (id bigint auto_increment primary key, label varchar(50) not null, \
             amount bigint not null, seen_at timestamp not null)"
                .to_owned(),
            "create view m40_slow as select id, label, amount + 0 * sleep(0.05) as amount, seen_at \
             from m40_slow_base"
                .to_owned(),
        ],
    }
}

/// A committed app on a scratch database with the slow view, and one connection on PostgreSQL and
/// MySQL so the next checkout is the connection the request used (unless it was closed).
async fn slow_app() -> (common::scratch::Scratch, Application) {
    slow_app_with(1).await
}

/// [`slow_app`] with `connections` on PostgreSQL and MySQL: a call inside the application's
/// transaction charges the quota on a second one.
async fn slow_app_with(connections: u32) -> (common::scratch::Scratch, Application) {
    let scratch = common::scratch().with_sql(slow_sql());
    let single = common::driver() != Driver::Sqlite;
    let app = common::configure_on(
        BackroomPanel::new("m40-timeout")
            .admin_roles(["admin"])
            .discover(fx::MODULE),
        scratch.url(),
    )
    .with_config(move |config, _| {
        if single {
            let database = config.section_mut::<laravel::config::database::Database>();
            for connection in database.connections.values_mut() {
                connection.max_connections = connections;
            }
        }
    })
    .create();
    app.command("migrate").await.assert_successful();
    let rows: Vec<laravel::db::Values> = (1..=ROWS)
        .map(|i| {
            laravel::db::Values::new()
                .set("label", format!("row {i}"))
                .set("amount", i)
                .set("seen_at", laravel::time::Timestamp::now())
        })
        .collect();
    app.scope(async || common::insert_rows("m40_slow_base", rows).await)
        .await
        .expect("rows");
    (scratch, app)
}

/// The connection's id on the database (0 on SQLite).
async fn backend(app: &Application) -> i64 {
    let sql = match common::driver() {
        Driver::Postgres => "SELECT CAST(pg_backend_pid() AS BIGINT)",
        Driver::MySql | Driver::MariaDb => "SELECT CAST(CONNECTION_ID() AS SIGNED)",
        Driver::Sqlite => return 0,
    };
    common::count_sql(app, sql.to_owned()).await
}

/// The session's statement timeout setting, as text.
async fn setting(app: &Application) -> String {
    let sql = setting_sql();
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(AssertSqlSafe(sql))
            .scalar::<String>()
            .await
    })
    .await
    .expect("a setting")
    .unwrap_or_default()
}

fn setting_sql() -> String {
    match common::driver() {
        Driver::Postgres => "SELECT current_setting('statement_timeout')".to_owned(),
        _ => "SELECT CAST(@@SESSION.max_execution_time AS CHAR)".to_owned(),
    }
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn sum(app: &Application, token: &str, slug: &str) -> (laravel::testing::TestResponse, Duration) {
    let started = Instant::now();
    let reply = app
        .get(format!("{API}/resources/{slug}/aggregate?measure=sum:amount"))
        .token(token)
        .await;
    (reply, started.elapsed())
}

fn too_slow(reply: &laravel::testing::TestResponse) {
    let body: Value = reply.json();
    assert_eq!(reply.status().as_u16(), 422, "{body}");
    assert_eq!(body["error"]["code"], "too_slow", "{body}");
    assert_eq!(body["error"]["key"], "explore.too_slow", "{body}");
}

/// A slow aggregate ends at its budget with `422 too_slow`, and the app reads on as before.
#[laravel::test]
async fn a_slow_aggregate_ends_at_its_budget() {
    let (scratch, app) = slow_app().await;
    let token = admin(&app).await;
    let expected = json!(ROWS * (ROWS + 1) / 2);
    // Read before any Explore request, so a setting the first one leaked shows.
    let pid = backend(&app).await;
    let before = if common::driver() == Driver::Sqlite {
        String::new()
    } else {
        setting(&app).await
    };

    let (fast, _) = sum(&app, &token, "fast").await;
    fast.assert_ok();
    assert_eq!(fast.json()["data"]["data"]["value"], expected);
    if common::driver() != Driver::Sqlite {
        assert_eq!(
            setting(&app).await,
            before,
            "a finished read leaves the setting as it was"
        );
    }

    let backstops = backroom::testing::explore_backstops();
    let (slow, elapsed) = sum(&app, &token, "slow").await;
    too_slow(&slow);
    if common::driver() == Driver::Sqlite {
        assert!(elapsed < Duration::from_millis(1_500), "{elapsed:?}");
    } else {
        // The server ended the statement: in time, without the backstop, and the connection
        // went back to the pool with its setting restored.
        assert!(elapsed < BUDGET + Duration::from_millis(300), "{elapsed:?}");
        assert_eq!(backroom::testing::explore_backstops(), backstops);
        assert_eq!(backend(&app).await, pid);
        assert_eq!(setting(&app).await, before);
    }

    // The app reads on.
    app.get(format!("{API}/resources/fast")).token(&token).await.assert_ok();
    let (fast, _) = sum(&app, &token, "fast").await;
    fast.assert_ok();
    assert_eq!(fast.json()["data"]["data"]["value"], expected);
    scratch.drop(app).await;
}

/// When the server sets no timeout, the backstop ends the request and closes its connection.
#[laravel::test]
async fn the_backstop_closes_what_the_server_didnt_end() {
    crate::skip_on!(Sqlite, "SQLite has the deadline alone, with no server timeout to skip");
    let (scratch, app) = slow_app().await;
    let token = admin(&app).await;
    let pid = backend(&app).await;
    let backstops = backroom::testing::explore_backstops();
    {
        let _skip = backroom::testing::explore_skip_server_timeout();
        let (slow, _) = sum(&app, &token, "slow").await;
        too_slow(&slow);
    }
    assert_eq!(backroom::testing::explore_backstops(), backstops + 1);
    assert_ne!(backend(&app).await, pid);
    let (fast, _) = sum(&app, &token, "fast").await;
    fast.assert_ok();
    scratch.drop(app).await;
}

/// On MySQL a restore that fails closes the connection, so its setting never reaches the pool.
#[laravel::test]
async fn a_failed_restore_closes_the_connection() {
    crate::only_on!(MySql, "only MySQL restores a session setting after the read");
    let (scratch, app) = slow_app().await;
    let token = admin(&app).await;
    let pid = backend(&app).await;
    {
        let _fail = backroom::testing::fail_explore_restore();
        let (slow, _) = sum(&app, &token, "slow").await;
        too_slow(&slow);
    }
    assert_ne!(backend(&app).await, pid);
    assert_eq!(setting(&app).await, "0");
    scratch.drop(app).await;
}

/// Inside an application's transaction on PostgreSQL, `SET LOCAL` is rolled back to the
/// savepoint: the outer transaction's setting is unchanged, and it carries on and commits.
#[laravel::test]
async fn inside_an_applications_transaction_postgres_carries_on() {
    crate::only_on!(Postgres, "PostgreSQL scopes its timeout to the read's savepoint");
    let (scratch, app) = slow_app_with(2).await;
    let backstops = backroom::testing::explore_backstops();
    let sql = setting_sql();
    let (before, outcome, after) = app
        .scope(async move || {
            let acting = backroom::panel()
                .await?
                .acting_as(Actor::human("user:admin").roles(["admin"]));
            let committed = laravel::db::transaction(async move |tx| {
                let before = tx.query(AssertSqlSafe(sql.clone())).scalar::<String>().await?;
                // A read that finishes rolls back to its savepoint too: releasing it would keep
                // `SET LOCAL` for the rest of the application's transaction.
                Box::pin(
                    acting
                        .tools()
                        .call("fast_aggregate", json!({ "measure": "sum:amount" })),
                )
                .await
                .map_err(BackroomError::into_laravel)?;
                let finished = tx.query(AssertSqlSafe(sql.clone())).scalar::<String>().await?;
                assert_eq!(finished, before, "the finished read's setting was rolled back");
                let outcome = Box::pin(
                    acting
                        .tools()
                        .call("slow_aggregate", json!({ "measure": "sum:amount" })),
                )
                .await;
                let after = tx.query(AssertSqlSafe(sql)).scalar::<String>().await?;
                laravel::db::table("m40_slow_base")
                    .insert(
                        laravel::db::Values::new()
                            .set("label", "committed".to_owned())
                            .set("amount", 0_i64)
                            .set("seen_at", laravel::time::Timestamp::now()),
                    )
                    .await?;
                Ok((before, outcome, after))
            })
            .await?;
            Ok::<_, BackroomError>(committed)
        })
        .await
        .expect("the outer transaction commits");
    assert_too_slow(outcome);
    assert_eq!(before, after);
    assert_eq!(backroom::testing::explore_backstops(), backstops);
    assert_eq!(
        common::count_sql(
            &app,
            "SELECT COUNT(*) FROM m40_slow_base WHERE label = 'committed'".to_owned()
        )
        .await,
        1
    );
    scratch.drop(app).await;
}

/// The setting inside the application's transaction, and the call's outcome.
type Slot = std::sync::Arc<std::sync::Mutex<Option<(String, backroom::BackroomResult<backroom::tools::ToolOutput>)>>>;

/// Inside an application's transaction on MySQL nothing is set on the session (a failed restore
/// couldn't close a connection the application holds), so the deadline ends the read. The
/// canceled read may or may not have run, so laravel has the application roll its transaction
/// back; the pooled connection's setting is untouched.
#[laravel::test]
async fn inside_an_applications_transaction_mysql_ends_at_the_deadline() {
    crate::only_on!(MySql, "MySQL's session setting isn't transactional");
    let (scratch, app) = slow_app_with(2).await;
    let token = admin(&app).await;
    let backstops = backroom::testing::explore_backstops();
    let sql = setting_sql();
    let slot: Slot = std::sync::Arc::default();
    let kept = std::sync::Arc::clone(&slot);
    let started = Instant::now();
    let committed = app
        .scope(async move || {
            let acting = backroom::panel()
                .await?
                .acting_as(Actor::human("user:admin").roles(["admin"]));
            let committed = laravel::db::transaction(async move |tx| {
                let before = tx.query(AssertSqlSafe(sql)).scalar::<String>().await?;
                let outcome = Box::pin(
                    acting
                        .tools()
                        .call("slow_aggregate", json!({ "measure": "sum:amount" })),
                )
                .await;
                *kept.lock().unwrap() = Some((before.unwrap_or_default(), outcome));
                laravel::db::table("m40_slow_base")
                    .insert(
                        laravel::db::Values::new()
                            .set("label", "committed".to_owned())
                            .set("amount", 0_i64)
                            .set("seen_at", laravel::time::Timestamp::now()),
                    )
                    .await?;
                Ok(())
            })
            .await;
            Ok::<_, BackroomError>(committed)
        })
        .await
        .expect("scoped");
    let (before, outcome) = slot.lock().unwrap().take().expect("ran inside");
    assert!(
        started.elapsed() < BUDGET + Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert_too_slow(outcome);
    assert_eq!(backroom::testing::explore_backstops(), backstops + 1);
    let refused = committed.expect_err("the application's transaction can't go on after a canceled read");
    assert!(refused.to_string().contains("canceled"), "{refused}");
    assert_eq!(
        common::count_sql(
            &app,
            "SELECT COUNT(*) FROM m40_slow_base WHERE label = 'committed'".to_owned()
        )
        .await,
        0
    );
    assert_eq!(setting(&app).await, before);
    let (fast, _) = sum(&app, &token, "fast").await;
    fast.assert_ok();
    scratch.drop(app).await;
}

/// The call's outcome inside the application's transaction.
type Outcome = std::sync::Arc<std::sync::Mutex<Option<backroom::BackroomResult<backroom::tools::ToolOutput>>>>;

/// The quota is charged outside the application's transaction, so its rollback refunds nothing: on
/// PostgreSQL and MySQL a slow call inside a transaction that rolls back stays charged. SQLite has
/// one writer, so it refuses the call before charging anything, and the application's transaction
/// carries on and commits.
#[laravel::test]
async fn inside_an_applications_transaction_the_charge_isnt_refunded() {
    let (scratch, app) = slow_app_with(2).await;
    let sqlite = common::driver() == Driver::Sqlite;
    let slot: Outcome = std::sync::Arc::default();
    let kept = std::sync::Arc::clone(&slot);
    let committed = app
        .scope(async move || {
            let acting = backroom::panel()
                .await?
                .acting_as(Actor::human("user:admin").roles(["admin"]));
            let committed = laravel::db::transaction(async move |_| {
                let outcome = Box::pin(
                    acting
                        .tools()
                        .call("slow_aggregate", json!({ "measure": "sum:amount" })),
                )
                .await;
                *kept.lock().unwrap() = Some(outcome);
                if !sqlite {
                    return Err(BackroomError::Unsupported("rolled back on purpose").into_laravel());
                }
                laravel::db::table("m40_slow_base")
                    .insert(
                        laravel::db::Values::new()
                            .set("label", "committed".to_owned())
                            .set("amount", 0_i64)
                            .set("seen_at", laravel::time::Timestamp::now()),
                    )
                    .await?;
                Ok(())
            })
            .await;
            Ok::<_, BackroomError>(committed)
        })
        .await
        .expect("scoped");
    let outcome = slot.lock().unwrap().take().expect("ran inside");
    let charged = common::count_sql(
        &app,
        "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'explore' AND actor_id = 'user:admin'"
            .to_owned(),
    )
    .await;
    if sqlite {
        let refused = format!("{outcome:?}");
        assert!(
            refused.contains("Unsupported") || refused.contains("unsupported"),
            "{refused}"
        );
        committed.expect("the application's transaction carries on after the refusal");
        assert_eq!(
            common::count_sql(
                &app,
                "SELECT COUNT(*) FROM m40_slow_base WHERE label = 'committed'".to_owned()
            )
            .await,
            1
        );
        assert_eq!(charged, 0);
    } else {
        assert_too_slow(outcome);
        drop(committed.expect_err("rolled back"));
        assert_eq!(charged, 1);
    }
    scratch.drop(app).await;
}

/// What the admin's Explore calls have been charged this hour.
async fn charged_admin(app: &Application) -> i64 {
    common::count_sql(
        app,
        "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'explore' AND actor_id = 'user:admin'"
            .to_owned(),
    )
    .await
}

/// A fast call inside an application's transaction (which commits), with the pool's other
/// connection held meanwhile when `hold` (not on SQLite); the outcome and how long it took.
async fn call_inside(
    app: &Application,
    hold: bool,
) -> (backroom::BackroomResult<backroom::tools::ToolOutput>, Duration) {
    let hold = hold && common::driver() != Driver::Sqlite;
    app.scope(async move || {
        let acting = backroom::panel()
            .await?
            .acting_as(Actor::human("user:admin").roles(["admin"]));
        let inside = laravel::db::transaction(async move |_| {
            let held = if hold {
                Some(laravel::db::default_connection()?.outside_transaction().begin().await?)
            } else {
                None
            };
            let started = Instant::now();
            let outcome = Box::pin(
                acting
                    .tools()
                    .call("fast_aggregate", json!({ "measure": "sum:amount" })),
            )
            .await;
            let elapsed = started.elapsed();
            if let Some(held) = held {
                held.rollback().await?;
            }
            Ok((outcome, elapsed))
        })
        .await?;
        Ok::<_, BackroomError>(inside)
    })
    .await
    .expect("the application's transaction commits")
}

fn outcome_text(outcome: &backroom::BackroomResult<backroom::tools::ToolOutput>) -> String {
    match outcome {
        Ok(output) => {
            assert!(output.is_error, "{output:?}");
            format!("{output:?}")
        }
        Err(error) => format!("{error:?} {error}"),
    }
}

/// With a one-connection pool, the application's transaction holds the only connection the charge
/// could use, so an Explore call inside it is refused at once (as on SQLite), uncharged.
#[laravel::test]
async fn inside_an_applications_transaction_a_one_connection_pool_is_refused() {
    let (scratch, app) = slow_app_with(1).await;
    let (outcome, elapsed) = call_inside(&app, false).await;
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    let refused = outcome_text(&outcome);
    assert!(
        refused.contains("Unsupported") || refused.contains("unsupported"),
        "{refused}"
    );
    if common::driver() != Driver::Sqlite {
        assert!(refused.contains("one-connection pool"), "{refused}");
    }
    assert_eq!(charged_admin(&app).await, 0);
    scratch.drop(app).await;
}

/// With the pool's other connection held, the charge waits no longer than the request's budget
/// and the call is busy (`rate_limited`), uncharged. SQLite refuses it first.
#[laravel::test]
async fn inside_an_applications_transaction_a_busy_pool_is_rate_limited() {
    let (scratch, app) = slow_app_with(2).await;
    let (outcome, elapsed) = call_inside(&app, true).await;
    let refused = outcome_text(&outcome);
    if common::driver() == Driver::Sqlite {
        assert!(
            refused.contains("Unsupported") || refused.contains("unsupported"),
            "{refused}"
        );
    } else {
        assert!(
            refused.contains("rate_limited") || refused.contains("RateLimited"),
            "{refused}"
        );
        assert!(elapsed < BUDGET + Duration::from_secs(2), "{elapsed:?}");
    }
    assert_eq!(charged_admin(&app).await, 0);
    scratch.drop(app).await;
}

fn assert_too_slow(outcome: backroom::BackroomResult<backroom::tools::ToolOutput>) {
    let failure = match outcome {
        Ok(output) => {
            assert!(output.is_error, "{output:?}");
            format!("{output:?}")
        }
        Err(error) => format!("{error:?}"),
    };
    assert!(failure.contains("too_slow") || failure.contains("TooSlow"), "{failure}");
}
