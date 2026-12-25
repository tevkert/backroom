//! The commit loop's chunks: a row's own savepoint, after-commit work, busy retries, an unknown
//! outcome, denial and error caps, the chunk budget and the board's counts.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use backroom::import::ImportModes;
use backroom::prelude::*;
use backroom::testing::{ImportPoint, WriteWork};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{
    self, admin, audits, checked_on, clerk, commit_on, fake_local, id, orders, request_commit, run, run_id, seed,
};

/// The orders, created only, with no `unique` rule on `number` (only the index) and low caps.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct PlainOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

/// The numbers whose create's after-commit work ran.
static AFTER_COMMIT: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn after_commit_ran(number: &str) -> usize {
    AFTER_COMMIT
        .lock()
        .expect("the list")
        .iter()
        .filter(|ran| *ran == number)
        .count()
}

#[backroom::resource]
impl ModelResource for PlainOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("plain_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE)
                .roles(["admin", "clerk"])
                .chunk(10)
                .max_errors(4)
                .max_denied(3);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(PlainOrder::quantity).rules(rules![min(1)]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk"], Ops::READ)
            .scope(["clerk"], Ops::WRITE, field(PlainOrder::region).eq("n"))
    }

    async fn after_create(_ctx: &AdminContext, record: &Self) -> backroom::BackroomResult<()> {
        let number = record.number.clone();
        laravel::db::after_commit(async move || {
            AFTER_COMMIT.lock().expect("the list").push(number);
            Ok(())
        })
        .await?;
        if record.status == "boom" {
            return Err(Invalid::field(PlainOrder::status, "Not today.").into());
        }
        Ok(())
    }
}

/// The orders again, with a one-second run.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct HastyOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for HastyOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("hasty_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE)
                .roles(["admin"])
                .chunk(10)
                .queue(backroom::QueueSpec::new().timeout(1))
                .after_import_timeout(std::time::Duration::from_secs(1));
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

const SLUG: &str = "plain_orders";

/// A CSV of `(number, status, quantity, region)` rows.
fn csv(rows: &[(&str, &str, i64, &str)]) -> Vec<u8> {
    let mut file = String::from("number,status,quantity,region\n");
    for (number, status, quantity, region) in rows {
        file.push_str(&format!("{number},{status},{quantity},{region}\n"));
    }
    file.into_bytes()
}

/// Checks `rows` as `token` in `mode` and commits the check; returns the finished commit run.
async fn import(app: &Application, token: &str, mode: &str, rows: &[(&str, &str, i64, &str)]) -> Value {
    let check = checked_on(app, token, SLUG, "orders.csv", &csv(rows), json!({ "mode": mode })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    commit_on(app, token, SLUG, id(&check)).await
}

/// The commit run's summary.
fn summary(run: &Value) -> &Value {
    &run["result"]["data"]
}

fn counts(run: &Value, keys: &[&str]) -> Vec<Value> {
    keys.iter().map(|key| summary(run)[*key].clone()).collect()
}

/// Import points that pass the first `nth - 1` rows' writes and answer `error` at the `nth`.
fn on_row(nth: usize, error: impl Fn() -> BackroomError + Send + Sync + 'static) -> Vec<(ImportPoint, WriteWork)> {
    let pass: WriteWork = Arc::new(|| Box::pin(async { Ok(()) }));
    let error = Arc::new(error);
    let fail: WriteWork = Arc::new(move || {
        let error = error();
        Box::pin(async move { Err(error) })
    });
    let mut points: Vec<(ImportPoint, WriteWork)> = (1..nth).map(|_| (ImportPoint::Row, Arc::clone(&pass))).collect();
    points.push((ImportPoint::Row, fail));
    points
}

#[laravel::test(app = app)]
async fn a_unique_violation_fails_one_row_and_the_chunk_goes_on(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("U-3", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    // The check can't see the clash (it dry-runs each row alone): row 3 hits the index.
    let rows = [
        ("U-1", "open", 1, "n"),
        ("U-2", "open", 1, "n"),
        ("U-3", "open", 1, "n"),
        ("U-4", "open", 1, "n"),
        ("U-5", "open", 1, "n"),
    ];
    let committed = import(&app, &admin, "create", &rows).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(
        counts(&committed, &["created", "rejected"]),
        vec![json!(4), json!(1)],
        "{committed}"
    );
    assert_eq!(
        summary(&committed)["outcomes"]["rejected"][0]["id"],
        "row:3",
        "{committed}"
    );
    assert_eq!(
        (
            committed["progress"]["done"].clone(),
            committed["progress"]["skipped"].clone(),
            committed["progress"]["failed"].clone()
        ),
        (json!(4), json!(1), json!(0)),
        "{committed}"
    );
    assert_eq!(orders(&app).await.len(), 5);
}

#[laravel::test(app = app)]
async fn after_commit_work_runs_only_for_rows_that_committed(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let rows = [
        ("C7-1", "open", 1, "n"),
        ("C7-2", "boom", 1, "n"),
        ("C7-3", "open", 1, "n"),
    ];
    let committed = import(&app, &admin, "create", &rows).await;
    assert_eq!(
        counts(&committed, &["created", "failed"]),
        vec![json!(2), json!(1)],
        "{committed}"
    );
    assert_eq!(committed["progress"]["failed"], 1, "{committed}");
    assert_eq!(after_commit_ran("C7-1"), 1);
    assert_eq!(
        after_commit_ran("C7-2"),
        0,
        "a failed row's after-commit work never runs"
    );
    assert_eq!(after_commit_ran("C7-3"), 1);
}

#[laravel::test(app = app)]
async fn a_busy_chunk_is_retried_from_its_first_row_without_doubling_anything(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    // Row 1 is denied (another region), row 2 fails a rule, row 3 is busy on the first attempt.
    let rows = [
        ("B8-1", "open", 1, "s"),
        ("B8-2", "open", 0, "n"),
        ("B8-3", "open", 1, "n"),
        ("B8-4", "open", 1, "n"),
    ];
    let check = checked_on(
        &app,
        &clerk,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    let retried = Arc::new(AtomicUsize::new(0));
    let mut points = on_row(3, || BackroomError::Busy);
    points.push((ImportPoint::ChunkRetry, {
        let retried = Arc::clone(&retried);
        Arc::new(move || {
            retried.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        })
    }));
    let reply = backroom::testing::at_import_points(points, request_commit(&app, &clerk, SLUG, id(&check))).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let committed = run(&app, &clerk, &run_id(&reply)).await;
    assert_eq!(
        retried.load(Ordering::SeqCst),
        1,
        "the chunk was retried once: {committed}"
    );
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(
        counts(&committed, &["created", "rejected", "denied"]),
        vec![json!(2), json!(2), json!(1)],
        "{committed}"
    );
    assert_eq!(
        (
            committed["progress"]["done"].clone(),
            committed["progress"]["skipped"].clone(),
            committed["progress"]["failed"].clone()
        ),
        (json!(2), json!(2), json!(0)),
        "{committed}"
    );
    assert_eq!(audits(&app, "resource.created", Some("denied")).await, 1);
    assert_eq!(audits(&app, "resource.created", Some("ok")).await, 2);
    assert_eq!(orders(&app).await.len(), 2);
}

#[laravel::test(app = app)]
async fn a_failed_commit_leaves_the_outcome_unknown_with_its_summary(app: Application) {
    let _disk = fake_local(&app).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let admin = admin(&app).await;
    let rows: Vec<(String, &str, i64, &str)> = (1..=12).map(|n| (format!("O11-{n:02}"), "open", 1, "n")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = rows.iter().map(|(n, s, q, r)| (n.as_str(), *s, *q, *r)).collect();
    let check = checked_on(
        &app,
        &admin,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    // The first chunk (10 rows) commits; the second's commit "fails".
    let pass: WriteWork = Arc::new(|| Box::pin(async { Ok(()) }));
    let fail: WriteWork = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(BackroomError::Internal("the connection dropped".to_owned())) })
        })
    };
    let reply = backroom::testing::at_import_points(
        vec![(ImportPoint::Committing, pass), (ImportPoint::Committing, fail)],
        request_commit(&app, &admin, SLUG, id(&check)),
    )
    .await;
    let committed = run(&app, &admin, &run_id(&reply)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no retry once the commit started");
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["error"]["code"], "outcome_unknown", "{committed}");
    assert_eq!(summary(&committed)["stopped"], "outcome_unknown", "{committed}");
    assert_eq!(
        counts(&committed, &["created", "not_attempted"]),
        vec![json!(10), json!(2)],
        "{committed}"
    );
    assert_eq!(summary(&committed)["after_import"], "not_run", "{committed}");
    assert_eq!(committed["progress"]["done"], 10, "{committed}");
    assert_eq!(orders(&app).await.len(), 10);
}

#[laravel::test(app = app)]
async fn too_many_denials_stop_the_run_and_each_is_audited_once(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let rows: Vec<(String, &str, i64, &str)> = (1..=12).map(|n| (format!("DENY-{n:02}"), "open", 1, "s")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = rows.iter().map(|(n, s, q, r)| (n.as_str(), *s, *q, *r)).collect();
    let check = checked_on(
        &app,
        &clerk,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    // Every row is denied; the cap (3) is passed inside the first chunk.
    let reply = request_commit(&app, &clerk, SLUG, id(&check)).await;
    let committed = run(&app, &clerk, &run_id(&reply)).await;
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["error"]["code"], "too_many_denials", "{committed}");
    assert_eq!(summary(&committed)["stopped"], "max_denied", "{committed}");
    let denied = summary(&committed)["denied"].as_i64().expect("denied");
    assert_eq!(denied, 3, "the cap is reached, not passed: {committed}");
    assert_eq!(audits(&app, "resource.created", Some("denied")).await, denied);
    assert_eq!(orders(&app).await.len(), 0);
}

#[laravel::test(app = app)]
async fn denials_are_audited_when_their_chunk_rolls_back(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let rows = [
        ("BACK-1", "open", 1, "s"),
        ("BACK-2", "open", 1, "n"),
        ("BACK-3", "open", 1, "n"),
    ];
    let check = checked_on(
        &app,
        &clerk,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    let executed = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("action.executed"))
                .order_by(laravel::db::col("id").desc())
                .value::<String>("after")
                .await
        })
        .await
        .expect("the check's audit row")
        .expect("an after");
    let executed: Value = serde_json::from_str(&executed).expect("json");
    // The check's dry run stops before the write, where a create's write scope is checked, so
    // it can't see this denial; its audit row still carries the counts.
    assert_eq!(
        (executed["denied"].clone(), executed["denied_fields"].clone()),
        (json!(0), json!([])),
        "{executed}"
    );
    // Row 2 raises an error that isn't a row's: the chunk rolls back.
    let points = on_row(2, || BackroomError::Internal("a value too long".to_owned()));
    let reply = backroom::testing::at_import_points(points, request_commit(&app, &clerk, SLUG, id(&check))).await;
    let committed = run(&app, &clerk, &run_id(&reply)).await;
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(orders(&app).await.len(), 0);
    let denied = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("resource.created") & laravel::db::col("outcome").eq("denied"))
                .pluck::<String>("after")
                .await
        })
        .await
        .expect("denied rows");
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert!(denied[0].contains("rolled_back"), "{denied:?}");
}

#[laravel::test(app = app)]
async fn a_commit_stopped_by_its_error_cap_keeps_its_summary(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    // Seed the clashes after the check, so the check sees none and the commit hits the cap (4).
    let rows: Vec<(String, &str, i64, &str)> = (1..=8).map(|n| (format!("E33-{n}"), "open", 1, "n")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = rows.iter().map(|(n, s, q, r)| (n.as_str(), *s, *q, *r)).collect();
    let check = checked_on(
        &app,
        &admin,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    seed(
        &app,
        &[
            ("E33-1", "open", 1, "n"),
            ("E33-2", "open", 1, "n"),
            ("E33-3", "open", 1, "n"),
            ("E33-4", "open", 1, "n"),
            ("E33-5", "open", 1, "n"),
        ],
    )
    .await;
    let committed = commit_on(&app, &admin, SLUG, id(&check)).await;
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["error"]["code"], "too_many_errors", "{committed}");
    crate::common::assert_wire_value("ImportSummary", summary(&committed));
    assert_eq!(summary(&committed)["kind"], "import", "{committed}");
    assert_eq!(summary(&committed)["stopped"], "max_errors", "{committed}");
    assert_eq!(summary(&committed)["errors_file"], true, "{committed}");
    assert_eq!(summary(&committed)["rejected"], 4, "{committed}");
    assert_eq!(summary(&committed)["not_attempted"], 4, "{committed}");
}

#[laravel::test(app = app)]
async fn row_errors_show_on_the_board_to_everyone_who_sees_the_run(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let rows = [
        ("F39-1", "open", 0, "n"),
        ("F39-2", "open", 0, "n"),
        ("F39-3", "open", 0, "n"),
        ("F39-4", "open", 1, "n"),
    ];
    let committed = import(&app, &clerk, "create", &rows).await;
    assert_eq!(committed["progress"]["skipped"], 3, "{committed}");
    assert_eq!(committed["progress"]["failed"], 0, "{committed}");
    assert_eq!(
        committed["outcomes"],
        json!({ "failed": [], "skipped": [] }),
        "{committed}"
    );
    let other = common::token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    let seen = run(&app, &other, id(&committed)).await;
    assert_eq!(seen["result_withheld"], true, "{seen}");
    assert_eq!(seen["progress"]["skipped"], 3, "{seen}");
    assert_eq!(seen["progress"]["failed"], 0, "{seen}");
    assert_eq!(seen["outcomes"], json!({ "failed": [], "skipped": [] }), "{seen}");
}

/// A commit whose errors file can't be stored keeps its status and its summary, which says the
/// file is missing: its rows have committed, so a `failed` would invite importing them again.
#[laravel::test(app = m39_fixtures::app)]
async fn a_commit_whose_errors_file_cant_be_stored_keeps_its_status(app: Application) {
    use backroom::testing::{FilePoint, RaceWork, at_file_point, upload_probe};
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nE-1,new,1,n\nE-2,new,0,n\nE-3,new,1,n\n";
    let check = checked_on(&app, &admin, "orders", "orders.csv", file, json!({ "mode": "create" })).await;
    let queued = {
        let _queue = app.scope(async || laravel::queue::fake()).await;
        let reply = request_commit(&app, &admin, "orders", id(&check)).await;
        assert_eq!(reply.status(), 202, "{}", reply.json());
        run_id(&reply)
    };
    // The storage write hangs, and its bound is 200 ms.
    let never: RaceWork = Arc::new(|| Box::pin(std::future::pending::<()>()));
    let id_of = queued.clone();
    upload_probe(
        0,
        Some(std::time::Duration::from_millis(200)),
        at_file_point(
            FilePoint::DuringWrite,
            never,
            app.scope(async move || backroom::runs::execute(&id_of).await),
        ),
    )
    .await
    .0
    .expect("executed");
    let ran = run(&app, &admin, &queued).await;
    assert_eq!(ran["status"], "succeeded", "{ran}");
    let summary = &ran["result"]["data"];
    assert_eq!(
        (
            &summary["created"],
            &summary["rejected"],
            &summary["errors_file"],
            &summary["errors_file_error"]
        ),
        (&json!(2), &json!(1), &json!(false), &json!("unavailable")),
        "{summary}"
    );
    app.get(format!("{}/runs/{queued}/artifact", m39_fixtures::API))
        .token(&admin)
        .await
        .assert_status(404);
}

#[laravel::test(app = app)]
async fn a_chunk_started_before_the_timeout_commits_and_the_run_times_out_after_it(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let rows: Vec<(String, &str, i64, &str)> = (1..=20).map(|n| (format!("H-{n:02}"), "open", 1, "n")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = rows.iter().map(|(a, b, c, d)| (a.as_str(), *b, *c, *d)).collect();
    let check = checked_on(&app, &admin, "hasty_orders", "orders.csv", &csv(&rows), json!({})).await;
    assert_eq!(check["result"]["data"]["would_create"], 20, "{check}");
    // The first chunk starts inside the one-second run and takes seven and a half seconds:
    // longer than the run's timeout and its `after_import` bound with their margin.
    let _caps = backroom::testing::lower_import_caps(
        backroom::testing::ImportCaps::new().chunk_time(std::time::Duration::from_secs(10)),
    );
    let slow: WriteWork = Arc::new(|| {
        Box::pin(async {
            tokio::time::sleep(std::time::Duration::from_millis(7500)).await;
            Ok(())
        })
    });
    let committed = backroom::testing::at_import_points(
        vec![(ImportPoint::Row, slow)],
        commit_on(&app, &admin, "hasty_orders", id(&check)),
    )
    .await;
    assert_eq!(committed["status"], "failed", "{committed}");
    assert_eq!(committed["error"]["code"], "timed_out", "{committed}");
    assert_eq!(m39_fixtures::order_count(&app).await, 10, "the first chunk committed");
    assert_eq!(audits(&app, "resource.imported", Some("error")).await, 1);
}

/// Each chunk's fence reads the requester as they are now: roles taken away while the first chunk
/// commits stop the import before the second, with the first chunk's rows kept and the rest
/// never attempted.
#[laravel::test(app = app)]
async fn a_role_revoked_between_chunks_stops_the_import_before_the_next(app: Application) {
    let _disk = fake_local(&app).await;
    let clerk = clerk(&app).await;
    let rows: Vec<(String, &str, i64, &str)> = (1..=20).map(|n| (format!("RV-{n:02}"), "open", 1, "n")).collect();
    let rows: Vec<(&str, &str, i64, &str)> = rows.iter().map(|(n, s, q, r)| (n.as_str(), *s, *q, *r)).collect();
    let check = checked_on(
        &app,
        &clerk,
        SLUG,
        "orders.csv",
        &csv(&rows),
        json!({ "mode": "create" }),
    )
    .await;
    // The person loses the clerk role in the first chunk's transaction, just before it commits.
    let revoke: WriteWork = Arc::new(|| {
        Box::pin(async {
            laravel::db::table("token_users")
                .filter(laravel::db::col("actor_id").eq("user:clerk"))
                .update(laravel::db::Values::new().set("roles", "viewer"))
                .await
                .map_err(|error| BackroomError::Internal(error.to_string()))?;
            Ok(())
        })
    });
    let reply = backroom::testing::at_import_points(
        vec![(ImportPoint::Committing, revoke)],
        request_commit(&app, &clerk, SLUG, id(&check)),
    )
    .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    // The run is the requester's to read, once they may read again.
    common::register_token_user_in(&app, "user:clerk", &["clerk"]).await;
    let committed = run(&app, &clerk, &run_id(&reply)).await;
    assert_eq!(committed["status"], "cancelled", "{committed}");
    assert_eq!(
        committed["error"]["key"], "refusal.requester_unauthorized",
        "{committed}"
    );
    assert_eq!(summary(&committed)["stopped"], "unauthorized", "{committed}");
    assert_eq!(
        counts(&committed, &["created", "not_attempted"]),
        vec![json!(10), json!(10)],
        "{committed}"
    );
    assert_eq!(orders(&app).await.len(), 10);
}
