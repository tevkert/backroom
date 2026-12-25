//! The commit request and the runs' lifecycle: which check a commit may take, consuming it once,
//! the frozen file, one import per resource, and how long a check keeps its file.

use std::sync::{Arc, Mutex};

use backroom::prelude::ActorKind;
use backroom::testing::{ImportPoint, WriteWork};
use laravel::db::{self, col};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Span;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{API, admin, app, checked, commit, fake_local, id, order_count, request_commit, run, run_id};

const FILE: &[u8] = b"number,status,quantity,region\nQ-1,open,1,n\nQ-2,open,2,n\n";

/// A succeeded check of `FILE` as `token`.
async fn check(app: &Application, token: &str) -> Value {
    let check = checked(app, token, "orders.csv", FILE, json!({ "mode": "upsert" })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    check
}

/// The file run `check` holds (attached to it): `(record_key, purge_after, object_key)`.
async fn file_of(app: &Application, check: &str) -> Option<(String, Option<String>, String)> {
    let record = format!("run:{check}");
    app.scope(async move || {
        let row = db::table("backroom_uploads")
            .filter(col("record_key").eq(record) & col("status").eq("attached"))
            .select([col("record_key"), col("purge_after"), col("object_key")])
            .first::<(String, Option<laravel::time::Timestamp>, String)>()
            .await?;
        Ok::<_, laravel::Error>(row.map(|(key, purge, object)| (key, purge.map(|at| at.to_string()), object)))
    })
    .await
    .expect("the check's file")
}

/// The field error of a `422` reply.
fn field_error(reply: &TestResponse, field: &str) -> String {
    let body = reply.json();
    body["error"]["fields"][field][0]
        .as_str()
        .unwrap_or_else(|| panic!("an error on `{field}`: {body}"))
        .to_owned()
}

/// The resource's import slot count.
async fn slot(app: &Application) -> i64 {
    common::count(
        app,
        "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE actor_kind = 'kernel' AND name = 'import'",
    )
    .await
}

#[laravel::test(app = app)]
async fn a_changed_file_ends_the_commit_stale_before_any_row(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let (_, _, object) = file_of(&app, id(&check)).await.expect("the check keeps its file");
    app.scope(async move || {
        laravel::storage::disk("local")?
            .put(&object, b"number,status,quantity,region\nQ-1,open,9,n\n".to_vec())
            .await
    })
    .await
    .expect("overwritten");
    let committed = commit(&app, &admin, id(&check)).await;
    assert_eq!(committed["status"], "stale", "{committed}");
    assert_eq!(committed["result"]["data"]["stopped"], "stale", "{committed}");
    assert_eq!(committed["result"]["data"]["not_attempted"], 2, "{committed}");
    assert_eq!(
        committed["result"]["data"]["outcomes"]["not_attempted"],
        json!(["row:1", "row:2"]),
        "the outcome lists name every row: {committed}"
    );
    assert_eq!(order_count(&app).await, 0);
    assert_eq!(slot(&app).await, 0, "the slot is free");
    assert!(file_of(&app, id(&committed)).await.is_none(), "the file is released");
}

#[laravel::test(app = app)]
async fn the_commit_reads_its_own_copy_after_hashing_it(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let (_, _, object) = file_of(&app, id(&check)).await.expect("the check keeps its file");
    let swap: WriteWork = {
        let object = object.clone();
        Arc::new(move || {
            let object = object.clone();
            Box::pin(async move {
                laravel::storage::disk("local")
                    .map_err(backroom::BackroomError::from_laravel)?
                    .put(&object, b"number,status,quantity,region\nZ-9,open,9,n\n".to_vec())
                    .await
                    .map_err(backroom::BackroomError::from_laravel)?;
                Ok(())
            })
        })
    };
    let reply = backroom::testing::at_import_points(
        vec![(ImportPoint::Copied, swap)],
        request_commit(&app, &admin, "orders", id(&check)),
    )
    .await;
    let committed = run(&app, &admin, &run_id(&reply)).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(
        crate::m39_fixtures::orders(&app).await,
        vec![
            ("Q-1".to_owned(), "open".to_owned(), 1),
            ("Q-2".to_owned(), "open".to_owned(), 2)
        ]
    );
}

#[laravel::test(app = app)]
async fn a_check_is_committed_once(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let first = request_commit(&app, &admin, "orders", id(&check)).await;
    assert_eq!(first.status(), 202, "{}", first.json());
    // (a) The same request again answers the first receipt, also once the check's TTL passed.
    let again = request_commit(&app, &admin, "orders", id(&check)).await;
    assert_eq!(run_id(&again), run_id(&first));
    let late = backroom::testing::travel(
        Span::new().hours(25),
        request_commit(&app, &admin, "orders", id(&check)),
    )
    .await;
    assert_eq!(run_id(&late), run_id(&first), "{}", late.json());
    // (b) A key of the caller's own is refused.
    let keyed = app
        .post(format!("{API}/resources/orders/actions/@import"))
        .token(&admin)
        .json(json!({ "input": { "check": id(&check) }, "idempotency_key": "mine" }))
        .await;
    assert_eq!(keyed.status(), 422, "{}", keyed.json());
    assert!(
        field_error(&keyed, "idempotency_key").contains("import:"),
        "{}",
        keyed.json()
    );
    // (c) With its key pruned, the check's file is gone: a third commit can't start.
    let check_id = id(&check).to_owned();
    app.scope(async move || {
        db::table("backroom_action_keys")
            .filter(col("idempotency_key").eq(format!("import:{check_id}")))
            .delete()
            .await
    })
    .await
    .expect("pruned");
    let third = request_commit(&app, &admin, "orders", id(&check)).await;
    assert_eq!(third.status(), 409, "{}", third.json());
    assert_eq!(
        third.json()["error"]["key"],
        "import.check_consumed",
        "{}",
        third.json()
    );
    assert_eq!(order_count(&app).await, 2, "one commit ran");
}

#[laravel::test(app = app)]
async fn two_commits_racing_start_one_run(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let second: Arc<Mutex<Option<(u16, Value)>>> = Arc::default();
    let first = {
        let (app2, admin2, check2, slot) = (app.clone(), admin.clone(), id(&check).to_owned(), Arc::clone(&second));
        backroom::testing::before_claim(
            move || async move {
                let reply = request_commit(&app2, &admin2, "orders", &check2).await;
                *slot.lock().unwrap() = Some((reply.status().as_u16(), reply.json()));
            },
            request_commit(&app, &admin, "orders", id(&check)),
        )
        .await
    };
    let (status, body) = second.lock().unwrap().take().expect("the second request ran");
    assert_eq!(status, 202, "{body}");
    assert_eq!(first.status(), 202, "{}", first.json());
    assert_eq!(run_id(&first), body["run_id"].as_str().unwrap(), "one run: {body}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_runs WHERE action_name = '@import'").await,
        1
    );
}

#[laravel::test(app = app)]
async fn a_commit_needs_the_requesters_own_succeeded_unexpired_check(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let missing = request_commit(&app, &admin, "orders", "01a00000-0000-7000-8000-000000000000").await;
    let other = common::token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    let not_mine = request_commit(&app, &other, "orders", id(&check)).await;
    let elsewhere = request_commit(&app, &admin, "keyed_orders", id(&check)).await;
    for reply in [&missing, &not_mine] {
        assert_eq!(reply.status(), 422, "{}", reply.json());
        assert_eq!(field_error(reply, "check"), "No import check with this id.");
    }
    // `keyed_orders` doesn't exist in this module's panel: the same answer or a `404`.
    assert!(matches!(elsewhere.status().as_u16(), 404 | 422), "{}", elsewhere.json());
    let expired = backroom::testing::travel(
        Span::new().hours(25),
        request_commit(&app, &admin, "orders", id(&check)),
    )
    .await;
    assert_eq!(expired.status(), 422, "{}", expired.json());
    assert_eq!(
        field_error(&expired, "check"),
        "The check expired; check the file again."
    );
    let failed = checked(&app, &admin, "orders.csv", b"nope\n1\n", json!({ "mode": "upsert" })).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    let reply = request_commit(&app, &admin, "orders", id(&failed)).await;
    assert_eq!(reply.status(), 422, "{}", reply.json());
    assert_eq!(field_error(&reply, "check"), "The check didn't succeed.");
}

#[laravel::test(app = app)]
async fn a_check_keeps_its_file_until_its_commit_deadline(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let (_, purge, _) = file_of(&app, id(&check)).await.expect("kept");
    assert!(purge.is_some(), "kept until the commit deadline");
    // A failed check releases its file.
    let failed = checked(&app, &admin, "orders.csv", b"nope\n1\n", json!({ "mode": "upsert" })).await;
    assert!(file_of(&app, id(&failed)).await.is_none(), "released");
    // Past the TTL the sweeper deletes it, and a commit can't start.
    let rt = laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("runtime");
    let later = laravel::time::Timestamp::now()
        .checked_add(Span::new().hours(25))
        .expect("later");
    app.scope(async move || backroom::files::sweep(&rt, later, 100).await)
        .await
        .expect("swept");
    assert!(file_of(&app, id(&check)).await.is_none(), "swept");
}

#[laravel::test(app = app)]
async fn one_import_per_resource_at_a_time(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let first = check(&app, &admin).await;
    let second = checked(
        &app,
        &admin,
        "more.csv",
        b"number,status,quantity,region\nQ-3,open,1,n\n",
        json!({ "mode": "upsert" }),
    )
    .await;
    let queued = {
        let _queue = app.scope(async || laravel::queue::fake()).await;
        let reply = request_commit(&app, &admin, "orders", id(&first)).await;
        assert_eq!(reply.status(), 202, "{}", reply.json());
        let busy = request_commit(&app, &admin, "orders", id(&second)).await;
        assert_eq!(busy.status(), 409, "{}", busy.json());
        assert_eq!(busy.json()["error"]["key"], "import.busy", "{}", busy.json());
        run_id(&reply)
    };
    // Cancelled while queued: the slot is free again.
    let cancelled = app.post(format!("{API}/runs/{queued}/cancel")).token(&admin).await;
    assert!(cancelled.status().as_u16() < 300, "{}", cancelled.json());
    assert_eq!(run(&app, &admin, &queued).await["status"], "cancelled");
    assert_eq!(slot(&app).await, 0);
    // Succeeded: free again.
    let done = commit(&app, &admin, id(&second)).await;
    assert_eq!(done["status"], "succeeded", "{done}");
    assert_eq!(slot(&app).await, 0);
    // A slot left taken with no live import heals on the next admission.
    app.scope(async || {
        db::table("backroom_quotas")
            .filter(col("actor_kind").eq("kernel") & col("name").eq("import"))
            .update(laravel::db::values! { count: 1_i64 })
            .await
    })
    .await
    .expect("forced");
    let third = checked(
        &app,
        &admin,
        "third.csv",
        b"number,status,quantity,region\nQ-4,open,1,n\n",
        json!({ "mode": "upsert" }),
    )
    .await;
    let healed = commit(&app, &admin, id(&third)).await;
    assert_eq!(healed["status"], "succeeded", "{healed}");
    assert_eq!(slot(&app).await, 0);
}

/// A commit whose worker died holds the slot until the reconciler ends it as lost; then the next
/// commit is admitted.
#[laravel::test(app = app)]
async fn a_lost_commit_frees_the_slot_once_the_reconciler_ends_it(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let first = check(&app, &admin).await;
    let second = checked(
        &app,
        &admin,
        "more.csv",
        b"number,status,quantity,region\nQ-3,open,1,n\n",
        json!({ "mode": "upsert" }),
    )
    .await;
    let lost = {
        let _queue = app.scope(async || laravel::queue::fake()).await;
        let reply = request_commit(&app, &admin, "orders", id(&first)).await;
        assert_eq!(reply.status(), 202, "{}", reply.json());
        run_id(&reply)
    };
    // Its worker took it ten minutes ago and stopped beating.
    let ago = laravel::time::Timestamp::now()
        .checked_sub(Span::new().minutes(10))
        .expect("earlier");
    let lost_id = lost.clone();
    app.scope(async move || {
        db::table("backroom_runs")
            .filter(col("id").eq(lost_id))
            .update(laravel::db::values! { status: "running", attempt: 1_i64, started_at: ago, heartbeat_at: ago })
            .await
    })
    .await
    .expect("taken");
    let busy = request_commit(&app, &admin, "orders", id(&second)).await;
    assert_eq!(busy.status(), 409, "{}", busy.json());
    assert_eq!(busy.json()["error"]["key"], "import.busy", "{}", busy.json());

    let reconciled = app
        .scope(async || backroom::runs::reconcile().await)
        .await
        .expect("reconciled");
    assert_eq!(reconciled.worker_lost, 1);
    let ended = run(&app, &admin, &lost).await;
    assert_eq!(ended["error"]["code"], "worker_lost", "{ended}");
    assert_eq!(slot(&app).await, 0, "the reconciler gave the slot back");
    let done = commit(&app, &admin, id(&second)).await;
    assert_eq!(done["status"], "succeeded", "{done}");
    assert_eq!(slot(&app).await, 0);
}

#[laravel::test(app = app)]
async fn rollback_on_timeout_refuses_both_requests_and_the_run(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    {
        let _on = backroom::testing::force_rollback_on_timeout(Some(true));
        let refused = crate::m39_fixtures::check(&app, &admin, "orders.csv", FILE, json!({ "mode": "upsert" })).await;
        assert_eq!(refused.status(), 422, "{}", refused.json());
        assert_eq!(
            refused.json()["error"]["key"],
            "import.rollback_on_timeout",
            "{}",
            refused.json()
        );
        let refused = request_commit(&app, &admin, "orders", id(&check)).await;
        assert_eq!(refused.status(), 422, "{}", refused.json());
        assert_eq!(
            refused.json()["error"]["key"],
            "import.rollback_on_timeout",
            "{}",
            refused.json()
        );
    }
    // Turned on between the request and the run's start: the run is denied.
    let queued = {
        let _queue = app.scope(async || laravel::queue::fake()).await;
        let reply = request_commit(&app, &admin, "orders", id(&check)).await;
        assert_eq!(reply.status(), 202, "{}", reply.json());
        run_id(&reply)
    };
    {
        let _on = backroom::testing::force_rollback_on_timeout(Some(true));
        let id = queued.clone();
        app.scope(async move || backroom::runs::execute(&id).await)
            .await
            .expect("executed");
    }
    let ran = run(&app, &admin, &queued).await;
    assert_eq!(ran["status"], "denied", "{ran}");
    assert_eq!(order_count(&app).await, 0);
}

#[laravel::test(app = app)]
async fn a_delimiter_is_refused_for_a_jsonl_file_named_or_inferred(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let line = b"{\"number\":\"J-1\",\"status\":\"open\",\"quantity\":1,\"region\":\"n\"}\n";
    for input in [
        json!({ "mode": "create", "delimiter": ";", "format": "jsonl" }),
        json!({ "mode": "create", "delimiter": ";" }),
    ] {
        let reply = crate::m39_fixtures::check(&app, &admin, "orders.jsonl", line, input.clone()).await;
        assert_eq!(reply.status(), 422, "{input}: {}", reply.json());
        assert!(
            reply.json()["error"]["fields"]["delimiter"][0].is_string(),
            "{}",
            reply.json()
        );
    }
    let reply = crate::m39_fixtures::check(&app, &admin, "orders.jsonl", line, json!({ "mode": "create" })).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
}

/// A check an older release stored also says whether its commit was refused; no reply does.
#[laravel::test(app = app)]
async fn an_older_checks_report_loses_what_no_reply_has(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = check(&app, &admin).await;
    let key = id(&check).to_owned();
    app.scope(async move || {
        let runs = || db::table("backroom_runs").filter(col("id").eq(key.clone()));
        let stored: Option<String> = runs().value::<Option<String>>("result_json").await?.flatten();
        let mut stored: Value = serde_json::from_str(&stored.expect("a result")).expect("json");
        stored["data"]["refused"] = Value::Null;
        runs().update(db::values! { result_json: stored.to_string() }).await
    })
    .await
    .expect("an older report");
    let seen = run(&app, &admin, id(&check)).await;
    assert!(seen["result"]["data"].is_object(), "{seen}");
    assert!(seen["result"]["data"].get("refused").is_none(), "{seen}");
}
