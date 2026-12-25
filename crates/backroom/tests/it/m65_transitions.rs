use crate::m65_fixtures::*;
use laravel::testing::prelude::*;

#[laravel::test(app = app)]
async fn enum_and_nullable_key_guard_only_the_named_column(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "first").await;
    for (action, status, assignee) in [
        ("confirm", Status::Confirmed, None),
        ("claim", Status::Confirmed, Some(42)),
    ] {
        let reply = act(&app, &token, action, &[&id]).await;
        reply.assert_ok();
        let ticket = read(&app, &id).await;
        assert_eq!((ticket.status, ticket.assignee_id), (status, assignee));
        assert_eq!(ticket.title, "first");
    }
    let id = seed(&app, "other-claim").await;
    let key = id.parse::<i64>().unwrap();
    let missed = backroom::testing::before_transition_guard(
        move || async move {
            laravel::db::table("m65_tickets")
                .filter(laravel::db::col("id").eq(key))
                .update(laravel::db::values! {assignee_id:17_i64})
                .await
                .unwrap();
        },
        act(&app, &token, "claim", &[&id]),
    )
    .await;
    assert_eq!(missed.json()["result"], json!({"updated":0,"total":1,"status":17}));
    let ticket = read(&app, &id).await;
    assert_eq!((ticket.status, ticket.assignee_id), (Status::Pending, Some(17)));
    let app = &app;
    let descriptor = |name| async move {
        app.scope(async move || backroom::testing::contract("main", "tickets", name).await)
            .await
            .unwrap()
            .unwrap()
    };
    let edge = |contract: String| serde_json::from_str::<Value>(&contract).unwrap()["transition"].clone();
    assert_eq!(edge(descriptor("claim").await), edge(descriptor("reserve").await));
}

use crate::common;
use backroom::prelude::*;
use backroom::runs::RunStatus;

#[laravel::test(app = app)]
async fn lost_move_is_settled_once_without_running_the_body(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "lost").await;
    let request = || {
        app.post(format!("{API}/resources/tickets/actions/confirm"))
            .token(&token)
            .json(json!({"target_ids":[id],"idempotency_key":"lost-confirm"}))
    };
    let lost = miss(&id, async { request().await }).await;
    assert_eq!(lost.status(), 200, "{}", lost.text());
    assert_eq!(
        lost.json()["result"],
        json!({"updated":0,"total":1,"status":"cancelled"})
    );
    assert_eq!(read(&app, &id).await.status, Status::Cancelled);
    assert_eq!(seen("lost"), 0);
    let replay = request().await;
    assert_eq!(replay.json()["error"]["code"], "already_ran");
    assert_eq!(replay.status(), 409, "{}", replay.text());
    assert_eq!(
        common::count(
            &app,
            "select count(*) from backroom_audit_logs where event = 'action.executed'"
        )
        .await,
        1
    );

    let id = seed(&app, "masked").await;
    let scoped = common::token(&app, "user:48", ActorKind::Human, &["scoped"]).await;
    let masked = miss(&id, act(&app, &scoped, "confirm", &[&id])).await;
    assert_eq!(masked.status(), 200, "{}", masked.text());
    assert_eq!(masked.json()["result"], json!({"updated":0,"total":1,"status":null}));
    assert!(masked.text().contains("Already moved."));
}

#[laravel::test(app = app)]
async fn fail_all_rolls_back_earlier_moves_and_skipping_keeps_only_moved_keys(app: Application) {
    let token = admin(&app).await;
    let first = seed(&app, "batch-1").await;
    let second = seed(&app, "batch-2").await;
    let reply = miss(&second, act(&app, &token, "batch", &[&first, &second])).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    assert_eq!(reply.json()["result"], json!({"updated":0,"total":2}));
    assert_eq!(read(&app, &first).await.status, Status::Pending);
    assert_eq!(read(&app, &second).await.status, Status::Cancelled);
    assert_eq!(seen("batch-1"), 0);
    let third = seed(&app, "batch-3").await;
    let mixed = miss(&third, act(&app, &token, "partial", &[&first, &second, &third])).await;
    assert_eq!(mixed.status(), 200, "{}", mixed.text());
    let body = mixed.json();
    assert_eq!(body["result"]["updated"], 1, "{body}");
    assert_eq!(body["outcomes"]["completed"], 1);
    let rejected = body["outcomes"]["rejected"].as_array().unwrap();
    assert_eq!(rejected.len(), 2);
    for entry in rejected {
        assert_eq!(entry["reason_code"], "refused");
        assert_eq!(entry["reason"], "Not while Status is Cancelled.");
    }
    assert_eq!(seen("batch-1"), 1);
    assert_eq!(seen("batch-3"), 0);
    let fourth = seed(&app, "batch-4").await;
    let none = miss(&fourth, act(&app, &token, "partial", &[&fourth]))
        .await
        .assert_ok()
        .json();
    assert_eq!(none["result"], json!({"updated":0,"total":1}));
    assert_eq!(none["outcomes"]["completed"], 0);
    assert_eq!(none["outcomes"]["rejected"][0]["id"], fourth);
    assert_eq!(seen("batch-4"), 0);
}

#[laravel::test(app = app)]
async fn approval_miss_and_changed_target_have_different_outcomes(app: Application) {
    let token = admin(&app).await;
    for name in ["approval-miss", "approval-stale"] {
        let id = seed(&app, name).await;
        let ask = act(&app, &token, "review", &[&id]).await.assert_status(202).json();
        let pending = ask["approval_id"].as_str().unwrap();
        let detail = app
            .get(format!("{API}/approvals/{pending}"))
            .token(&token)
            .await
            .assert_ok()
            .json();
        assert!(detail.to_string().contains("confirmed"), "{detail}");
        if name == "approval-miss" {
            let response = miss(&id, approve(&app, pending)).await;
            assert_eq!(response.status(), 200, "{}", response.text());
            let saved = app
                .get(format!("{API}/approvals/{pending}"))
                .token(&token)
                .await
                .assert_ok()
                .json();
            assert_eq!(saved["data"]["result"]["result"]["updated"], 0, "{saved}");
        } else {
            app.scope(async || set(id.parse().unwrap(), "cancelled").await).await;
            let response = approve(&app, pending).await;
            assert_eq!(response.status(), 409, "{}", response.text());
            assert!(response.text().contains("target_modified"));
        }
        assert_eq!(seen(name), 0);
    }
}

#[laravel::test(app = app)]
async fn chunks_skip_guard_misses_under_either_policy(app: Application) {
    let token = admin(&app).await;
    for action in ["later", "some_later"] {
        let a = seed(&app, action).await;
        let b = seed(&app, "chunk-miss").await;
        let c = seed(&app, action).await;
        let run = queued(&app, &token, action, &[&a, &b, &c]).await;
        let done = miss(&b, deliver(&app, &run)).await;
        assert_eq!(done.status, RunStatus::Succeeded, "{:?}", done.error_json);
        assert_eq!((done.progress_done, done.progress_skipped), (2, 1));
        let outcomes: Value = serde_json::from_str(done.outcomes_json.as_deref().unwrap()).unwrap();
        assert_eq!(outcomes["skipped"][0]["reason_code"], "refused");
        assert_eq!(outcomes["skipped"][0]["id"], b);
        assert_eq!(seen(action), 2);
        assert_eq!(seen("chunk-miss"), 0);
    }
}

#[laravel::test(app = app)]
async fn body_errors_rollback_the_move_but_keep_earlier_chunks(app: Application) {
    let token = admin(&app).await;
    for action in ["batch", "review", "later"] {
        let name = format!("error-{action}");
        let id = seed(&app, &name).await;
        match action {
            "later" => {
                let a = seed(&app, "committed").await;
                let b = seed(&app, "committed").await;
                let c = seed(&app, "committed").await;
                // Keys are processed in selection order.
                let run = queued(&app, &token, action, &[&a, &b, &c, &id]).await;
                let failed = deliver(&app, &run).await;
                assert_eq!(failed.status, RunStatus::Failed, "{:?}", failed.error_json);
                assert_eq!(failed.progress_done, 3);
                assert_eq!(read(&app, &a).await.status, Status::Confirmed);
            }
            "review" => {
                let ask = act(&app, &token, action, &[&id]).await.json();
                let response = approve(&app, ask["approval_id"].as_str().unwrap()).await;
                assert!(response.status().is_server_error(), "{}", response.text());
            }
            _ => {
                act(&app, &token, action, &[&id]).await.assert_status(500);
            }
        }
        assert_eq!(seen(&name), 1);
        assert_eq!(read(&app, &id).await.status, Status::Pending);
    }
}

#[laravel::test(app = app)]
async fn a_move_that_breaks_the_scope_still_loads_its_locked_keys(app: Application) {
    let token = common::token(&app, "user:49", ActorKind::Human, &["scoped"]).await;
    for action in ["confirm", "batch", "review", "later"] {
        let name = format!("scope-{action}");
        let id = seed(&app, &name).await;
        match action {
            "later" => {
                let run = queued(&app, &token, action, &[&id]).await;
                let done = deliver(&app, &run).await;
                assert_eq!(done.status, RunStatus::Succeeded, "{:?}", done.error_json);
                assert_eq!(done.progress_done, 1);
            }
            "review" => {
                let ask = act(&app, &token, action, &[&id]).await.assert_status(202).json();
                approve(&app, ask["approval_id"].as_str().unwrap()).await.assert_ok();
            }
            _ => {
                act(&app, &token, action, &[&id]).await.assert_ok();
            }
        }
        assert_eq!(seen(&name), 1);
        assert_eq!(read(&app, &id).await.status, Status::Confirmed);
    }
}

#[laravel::test(app = app)]
async fn missing_moved_row_aborts_before_the_body(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "missing").await;
    let key = id.parse::<i64>().unwrap();
    backroom::testing::after_transition_move(
        move || async move {
            laravel::db::table("m65_tickets")
                .filter(laravel::db::col("id").eq(key))
                .delete()
                .await
                .unwrap();
        },
        act(&app, &token, "batch", &[&id]),
    )
    .await
    .assert_status(500);
    assert_eq!(read(&app, &id).await.status, Status::Pending);
    assert_eq!(seen("missing"), 0);
}

#[laravel::test(app = app)]
async fn projection_and_custom_callbacks_only_get_their_own_columns(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "held").await;
    let refusal = act(&app, &token, "cancel", &[&id]).await;
    assert!(refusal.text().contains("On hold."), "{}", refusal.text());
    app.scope(async || set(id.parse().unwrap(), "dispatched").await).await;
    for response in [
        act(&app, &token, "cancel", &[&id]).await,
        app.get(format!("{API}/resources/tickets/records/{id}"))
            .token(&token)
            .await,
        app.get(format!("{API}/resources/tickets?with=row_actions"))
            .token(&token)
            .await,
    ] {
        assert!(
            response.text().contains("Not while Status is Dispatched."),
            "{}",
            response.text()
        );
    }
    let id = seed(&app, "active").await;
    let preview = act(&app, &token, "cancel/dry-run", &[&id]).await.assert_ok().json();
    let plan = &preview["changes"][0]["fields"];
    assert_eq!(plan["status"]["after"], "cancelled", "{preview}");
    assert_eq!(plan["title"]["after"], "Gone");
    let limited = common::token(&app, "user:limited", ActorKind::Human, &["limited"]).await;
    let resource = crate::m65_claims::schema(&app, &limited).await;
    let private = resource["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["name"] == "private")
        .unwrap();
    assert_eq!(private["preview"], false);
    let hidden = act(&app, &limited, "private/dry-run", &[&id]).await.assert_ok().json();
    assert!(
        hidden["changes"].is_null() || hidden["changes"] == json!([]),
        "{hidden}"
    );

    let blind = common::token(&app, "user:blind", ActorKind::Human, &["blind"]).await;
    let blind_agent = common::agent_of(&app, &blind).await;
    let resource = crate::m65_claims::schema(&app, &blind).await;
    assert!(resource.get("transitions").is_none());
    assert_eq!(resource["actions"], json!([]));
    assert!(
        !json!(common::mcp_tools(&app, &blind_agent).await)
            .to_string()
            .contains("tickets_action_confirm")
    );
    act(&app, &blind, "confirm", &[&id]).await.assert_status(403);
}

#[laravel::test(app = app)]
async fn patch_and_hooks_protect_every_registration_on_update_only(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "untouched").await;
    let path = format!("{API}/resources/tickets/records/{id}");
    for (suffix, denied) in [("/dry-run", 0), ("", 1)] {
        let reply = app
            .patch(format!("{path}{suffix}"))
            .token(&token)
            .json(json!({"status":"confirmed"}))
            .await;
        assert_eq!(reply.status(), 403, "{}", reply.text());
        assert!(reply.text().contains("You can't change Status."), "{}", reply.text());
        assert_eq!(
            common::count(
                &app,
                "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
            )
            .await,
            denied
        );
    }
    let blind = common::token(&app, "user:blind", ActorKind::Human, &["blind"]).await;
    let reply = app.patch(path).token(&blind).json(json!({"status":"confirmed"})).await;
    assert_eq!(reply.status(), 422, "{}", reply.text());
    assert!(reply.text().contains("Unknown field"));
    for slug in ["tickets", "copies"] {
        let log: std::sync::Arc<std::sync::Mutex<String>> = std::sync::Arc::default();
        let guard = tracing::subscriber::set_default(Capture(std::sync::Arc::clone(&log)));
        let reply = app
            .patch(format!("{API}/resources/{slug}/records/{id}"))
            .token(&token)
            .json(json!({"title":"hook"}))
            .await;
        assert_eq!(reply.status(), 500, "{}", reply.text());
        assert!(!reply.text().contains("before_save"));
        drop(guard);
        let log = log.lock().unwrap().clone();
        assert!(
            log.contains(&format!("`before_save` of `{slug}` sets `status`")),
            "{log}"
        );
        let row = read(&app, &id).await;
        assert_eq!(row.status, Status::Pending);
        assert_eq!(row.title, "untouched");
    }
    for (title, want) in [("hook", "dispatched"), ("other", "confirmed")] {
        let reply = app
            .post(format!("{API}/resources/tickets"))
            .token(&token)
            .json(json!({"title":title,"status":"confirmed"}))
            .await;
        assert_eq!(reply.status(), 201, "{}", reply.text());
        assert_eq!(reply.json()["data"]["status"], want);
    }
}

#[laravel::test(app = app)]
async fn expected_versions_are_checked_after_refusals(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "fresh").await;
    let path = format!("{API}/resources/tickets/records/{id}");
    let version = app.get(&path).token(&token).await.assert_ok().json()["version"].clone();
    let body = json!({"target_ids":[id],"expected_versions":{id.clone():version}});
    app.patch(&path)
        .token(&token)
        .json(json!({"title":"edited"}))
        .await
        .assert_ok();
    for (action, status) in [("confirm", 409), ("cancel", 409), ("confirm", 403)] {
        let reply = app
            .post(format!("{API}/resources/tickets/actions/{action}"))
            .token(&token)
            .json(body.clone())
            .await;
        assert_eq!(reply.status(), status, "{}", reply.text());
        if status == 409 {
            assert!(reply.text().contains("stale_context"));
        }
        if read(&app, &id).await.status == Status::Pending {
            act(&app, &token, "confirm", &[&id]).await.assert_ok();
        }
    }
}

async fn store_rejects_protected_data(app: &Application, non_atomic: bool) {
    let token = admin(app).await;
    for slug in ["tickets", "copies"] {
        let id = seed(app, "before").await;
        let reply = backroom::testing::with_store_update(
            non_atomic,
            json!({"status":"confirmed"}).as_object().unwrap().clone(),
            app.patch(format!("{API}/resources/{slug}/records/{id}"))
                .token(&token)
                .json(json!({"title":"after"}))
                .into_future(),
        )
        .await;
        assert_eq!(reply.status(), 500, "{slug}: {}", reply.text());
        let error = &reply.json()["error"];
        assert_eq!(error["code"], "internal_error");
        assert_eq!(error["message"], "Server error.");
        assert!(!reply.text().contains("transition column"), "{}", reply.text());
        let row = read(app, &id).await;
        assert_eq!(row.status, Status::Pending);
        assert_eq!(row.title, "before");
    }
}

#[laravel::test(app=app)]
async fn locked_store_rejects_protected_data_after_the_gates(app: Application) {
    store_rejects_protected_data(&app, false).await;
}

#[laravel::test(app=app)]
async fn non_atomic_store_rejects_protected_data_after_the_gates(app: Application) {
    store_rejects_protected_data(&app, true).await;
}

#[laravel::test(app=app)]
async fn queued_transition_warns_only_about_unfenced_targets(app: Application) {
    let token = admin(&app).await;
    for (action, missing) in [("snapshot_only", 2), ("first_only", 1), ("later", 0)] {
        let first = seed(&app, "first-fence").await;
        let second = seed(&app, "second-fence").await;
        let id = queued(&app, &token, action, &[&first, &second]).await;
        let log = std::sync::Arc::default();
        let guard = tracing::subscriber::set_default(Capture(std::sync::Arc::clone(&log)));
        let done = if action == "later" {
            // A guard miss still went through the fence.
            miss(&second, deliver(&app, &id)).await
        } else {
            deliver(&app, &id).await
        };
        drop(guard);
        assert_eq!(done.status, RunStatus::Succeeded, "{:?}", done.error_json);
        let log = log.lock().unwrap().clone();
        let warnings: Vec<_> = log.lines().filter(|line| line.contains("unfenced=")).collect();
        if missing == 0 {
            assert!(warnings.is_empty(), "{log}");
            assert_eq!(done.progress_skipped, 1);
            continue;
        }
        assert_eq!(warnings.len(), 1, "{action}: {log}");
        let warning = warnings[0];
        for part in [
            "WARN",
            &format!("run={id}"),
            &format!("action={action}"),
            &format!("unfenced={missing}"),
        ] {
            assert!(warning.contains(part), "{part}: {warning}");
        }
        let expected = if action == "snapshot_only" {
            Status::Pending
        } else {
            Status::Confirmed
        };
        assert_eq!(read(&app, &first).await.status, expected);
        assert_eq!(read(&app, &second).await.status, Status::Pending);
    }
}

#[laravel::test(app=app)]
async fn a_worker_retries_before_work_only_and_marks_unknown_commits_interrupted(app: Application) {
    let token = admin(&app).await;
    for (name, committing, status) in [
        ("retry", false, RunStatus::Succeeded),
        ("interrupted", true, RunStatus::Failed),
    ] {
        let id = seed(&app, name).await;
        let run = queued(&app, &token, "later", &[&id]).await;
        let done = backroom::testing::with_chunk_fault(committing, deliver(&app, &run)).await;
        assert_eq!(done.status, status, "{:?}", done.error_json);
        assert_eq!(seen(name), 1);
        if committing {
            assert_eq!(done.progress_done, 0);
            assert_eq!(read(&app, &id).await.status, Status::Pending);
        } else {
            assert_eq!(read(&app, &id).await.status, Status::Confirmed);
        }
    }
}

#[laravel::test]
async fn a_named_savepoint_rolls_back_only_its_moves() {
    let side = common::scratch()
        .with_sql(vec!["CREATE TABLE markers (n INTEGER NOT NULL)".into()])
        .leave();
    let app = common::configure_scratch(panel())
        .with_config(move |config, _| {
            config
                .database
                .add_connection("side", laravel::config::database::ConnectionConfig::new(side.clone()));
        })
        .create();
    app.command("migrate").await.assert_successful();
    app.scope(async || {
        let conn = laravel::db::connection("side").unwrap();
        conn.transaction(async |_| {
            conn.query("INSERT INTO markers (n) VALUES (1)").insert().await?;
            let result = backroom::testing::transition_savepoint("side", 2, async {
                conn.query("INSERT INTO markers (n) VALUES (2)").insert().await?;
                Ok(vec!["one".to_owned()])
            })
            .await
            .unwrap();
            assert!(!result);
            assert_eq!(
                conn.query("SELECT COUNT(*) FROM markers").scalar::<i64>().await?,
                Some(1)
            );
            Ok(())
        })
        .await
        .unwrap();
    })
    .await;
}

#[laravel::test(app=app)]
async fn a_guard_miss_releases_its_consumed_upload(app: Application) {
    let id = seed(&app, "upload").await;
    let _disk = app.scope(async || laravel::storage::fake("local")).await.unwrap();
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("paper").await).await)
        .await
        .unwrap();
    let receipt = app
        .scope(async || {
            minted
                .acting
                .upload("tickets", "@submit_file.file", "a.csv", b"title\nhello\n".to_vec())
                .await
        })
        .await
        .unwrap();
    let result = miss(&id, async {
        app.post(format!("{API}/resources/tickets/actions/submit_file"))
            .token(minted.secret.expose())
            .json(json!({"target_ids":[id],"input":{"file":{"upload":receipt.upload}},"idempotency_key":"paper"}))
            .await
    })
    .await;
    assert_eq!(result.status(), 200, "{}", result.text());
    assert_eq!(result.json()["result"]["updated"], 0);
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_uploads WHERE purpose='action_input' AND status='discarding'"
        )
        .await,
        1
    );
}

#[laravel::test(app=app)]
async fn moved_chunk_loads_even_after_leaving_the_frozen_query(app: Application) {
    let token = admin(&app).await;
    let id = seed(&app, "query").await;
    let fake = app.scope(async || laravel::queue::fake()).await;
    let reply = app
        .post(format!("{API}/resources/tickets/actions/later"))
        .token(&token)
        .json(json!({"target_query":{"filters":{"status":{"eq":"pending"}}},"input":{}}))
        .await;
    drop(fake);
    assert_eq!(reply.status(), 202, "{}", reply.text());
    let done = deliver(&app, reply.json()["run_id"].as_str().unwrap()).await;
    assert_eq!(done.status, RunStatus::Succeeded, "{:?}", done.error_json);
    assert_eq!(seen("query"), 1);
    assert_eq!(read(&app, &id).await.status, Status::Confirmed);
}
/// A subscriber that keeps every event's fields as text.
struct Capture(std::sync::Arc<std::sync::Mutex<String>>);

impl tracing::field::Visit for Capture {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let mut log = self.0.lock().expect("log");
        log.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        self.0
            .lock()
            .unwrap()
            .push_str(&format!("{} ", event.metadata().level()));
        event.record(&mut Capture(std::sync::Arc::clone(&self.0)));
        self.0.lock().expect("log").push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}
