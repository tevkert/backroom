//! Consumption and the lifecycle of an action's input files on
//! each execution path. Every test ends with no `attached` input left behind.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m29_fixtures::{self as fx, API, run, token_for, wire};

fn key_on(response: &laravel::testing::TestResponse, input: &str) -> String {
    let message = response.json()["error"]["fields"][input][0].clone();
    message.as_str().unwrap_or_default().to_owned()
}

fn strip(value: &mut Value, key: &str) {
    match value {
        Value::Object(object) => {
            object.remove(key);
            object.values_mut().for_each(|value| strip(value, key));
        }
        Value::Array(items) => items.iter_mut().for_each(|value| strip(value, key)),
        _ => {}
    }
}

fn pdf() -> Vec<u8> {
    crate::m17_files_fixtures::pdf()
}

async fn object_key(app: &Application) -> String {
    app.scope(async || {
        laravel::db::table("backroom_uploads")
            .filter(laravel::db::col("purpose").eq("action_input"))
            .value::<String>("object_key")
            .await
    })
    .await
    .expect("read")
    .expect("a row")
}

async fn record_key(app: &Application) -> Option<String> {
    fx::rows(app, "action_input")
        .await
        .first()
        .and_then(|(_, _, key)| key.clone())
}

#[laravel::test(app = fx::app)]
async fn an_immediate_run_reads_its_file_and_lets_it_go(app: Application) {
    let disk = fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import.file", "prices.csv", b"sku,price\nA,1\n").await;
    let ran = run(&app, &clerk, "import", json!({ "file": wire(&token) })).await;
    ran.assert_ok();
    assert_eq!(
        ran.json()["message"],
        "imported prices.csv (14 bytes, text/plain; charset=utf-8)",
        "{}",
        ran.json()
    );
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
    assert!(record_key(&app).await.is_some_and(|key| key.starts_with("exec:")));
    // The token is spent.
    let again = run(&app, &clerk, "import", json!({ "file": wire(&token) })).await;
    again.assert_status(422);
    assert!(!key_on(&again, "file").is_empty(), "{}", again.json());
    // The sweeper deletes the object.
    let key = object_key(&app).await;
    disk.assert_exists(&key).await;
    app.command("backroom:files:sweep").await.assert_successful();
    assert!(fx::rows(&app, "action_input").await.is_empty());
    disk.assert_missing(&key).await;
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test(app = fx::app)]
async fn a_refused_request_leaves_its_token_ready(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import.file", "prices.csv", b"a,b\n").await;
    // A bad sibling input, an extra key in the slot, a sealed key sent from outside, a bad shape.
    for input in [
        json!({ "file": wire(&token), "note": 5 }),
        json!({ "file": { "upload": token, "name": "x" } }),
        json!({ "file": { "$backroom_file": "x", "name": "a", "type": "text/csv", "size": 1 } }),
        json!({ "file": { "upload": "upl_short" } }),
        json!({ "file": null }),
        json!({}),
    ] {
        run(&app, &clerk, "import", input.clone()).await.assert_status(422);
        assert_eq!(fx::input_statuses(&app).await, ["ready"], "{input}");
    }
    // A dry run looks the token up and changes nothing.
    let dry = app
        .post(format!("{API}/resources/items/actions/import/dry-run"))
        .token(&clerk)
        .json(json!({ "input": { "file": wire(&token) } }))
        .await;
    dry.assert_ok();
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);
    run(&app, &clerk, "import", json!({ "file": wire(&token) }))
        .await
        .assert_ok();
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test(app = fx::app)]
async fn one_token_in_two_slots_is_refused_before_anything_is_consumed(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@attach_docs.docs", "a.pdf", &pdf()).await;
    let refused = run(
        &app,
        &clerk,
        "attach_docs",
        json!({ "docs": [wire(&token), wire(&token)] }),
    )
    .await;
    refused.assert_status(422);
    assert!(
        refused.json()["error"]["fields"]["docs.1"].is_array(),
        "{}",
        refused.json()
    );
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);
    // Too many files.
    let many = [wire(&token), wire(&token), wire(&token), wire(&token)];
    run(&app, &clerk, "attach_docs", json!({ "docs": many }))
        .await
        .assert_status(422);
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);
}

#[laravel::test(app = fx::app)]
async fn a_token_is_its_uploaders_and_its_inputs_alone(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let admin = fx::admin(&app).await;
    let token = token_for(&app, &clerk, "@import.file", "prices.csv", b"a,b\n").await;
    // Another actor.
    let lost = run(&app, &admin, "import", json!({ "file": wire(&token) })).await;
    lost.assert_status(422);
    // Another action's input.
    let pdf_token = token_for(&app, &clerk, "@attach_docs.docs", "a.pdf", &pdf()).await;
    run(&app, &clerk, "import", json!({ "file": wire(&pdf_token) }))
        .await
        .assert_status(422);
    // Another action, same input name.
    run(&app, &clerk, "import_failing", json!({ "file": wire(&token) }))
        .await
        .assert_status(422);
    assert_eq!(fx::input_statuses(&app).await, ["ready", "ready"]);
}

/// A body that returns `Err` after reading its file gives the token back with the
/// rolled-back work, and the same token runs again.
#[laravel::test(app = fx::app)]
async fn a_failed_body_gives_the_token_back(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import_failing.file", "prices.csv", b"a,b\n").await;
    let failed = run(&app, &clerk, "import_failing", json!({ "file": wire(&token) })).await;
    failed.assert_status(422);
    assert_eq!(
        failed.json()["error"]["fields"]["file"][0],
        "The price list has no prices.",
        "{}",
        failed.json()
    );
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);
    assert!(!fx::titles(&app).await.contains(&"half-imported".to_owned()));
    // The same token runs (and fails) again.
    let failed_again = run(&app, &clerk, "import_failing", json!({ "file": wire(&token) })).await;
    failed_again.assert_status(422);
    assert_eq!(
        failed_again.json()["error"]["fields"]["file"][0],
        "The price list has no prices.",
        "{}",
        failed_again.json()
    );
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

/// A keyed retry after the winner consumed the token replays the winner.
#[laravel::test(app = fx::app)]
async fn a_keyed_retry_replays_instead_of_losing_the_token(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import.file", "prices.csv", b"a,b\n").await;
    let body = json!({ "input": { "file": wire(&token) }, "idempotency_key": "import-1" });
    let path = format!("{API}/resources/items/actions/import");
    let first = app.post(&path).token(&clerk).json(body.clone()).await;
    first.assert_ok();
    // The retry finds the key's completed run (`already_ran`), never a lost upload.
    let second = app.post(&path).token(&clerk).json(body).await;
    second.assert_status(409);
    assert_eq!(second.json()["error"]["code"], "already_ran", "{}", second.json());
    assert_eq!(fx::titles(&app).await.len(), 1);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

async fn request(app: &Application, clerk: &str) -> (String, String) {
    let token = token_for(app, clerk, "@import_gated.file", "prices.csv", b"sku,price\nA,1\n").await;
    let pending = run(app, clerk, "import_gated", json!({ "file": wire(&token) })).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    (approval, token)
}

#[laravel::test(app = fx::app)]
async fn an_approval_holds_its_file_until_it_is_decided(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let (approval, _) = request(&app, &clerk).await;
    assert_eq!(fx::input_statuses(&app).await, ["attached"]);
    assert_eq!(record_key(&app).await, Some(format!("approval:{approval}")));

    // The approver reads the request: the file as metadata, with a link to inspect it.
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&approver).await;
    shown.assert_ok();
    let file = shown.json()["data"]["input"]["file"].clone();
    assert_eq!(file["name"], "prices.csv", "{file}");
    assert_eq!(file["type"], "text/plain; charset=utf-8", "{file}");
    assert_eq!(file["size"], 14, "{file}");
    assert!(file.get("$backroom_file").is_none(), "{file}");
    let url = file["download_url"].as_str().expect("a download url").to_owned();
    let inspected = app.get(&url).token(&approver).await;
    inspected.assert_ok();
    inspected.assert_header("content-type", "application/octet-stream");
    inspected.assert_header("cache-control", "private, no-store");
    assert_eq!(inspected.text(), "sku,price\nA,1\n");
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.downloaded'"
        )
        .await,
        1
    );
    // A list shows metadata and no link.
    let listed = app.get(format!("{API}/approvals")).token(&approver).await;
    listed.assert_ok();
    let row = listed.json()["data"][0]["input"]["file"].clone();
    assert_eq!(row["name"], "prices.csv", "{row}");
    assert!(
        row.get("download_url").is_none() && row.get("$backroom_file").is_none(),
        "{row}"
    );

    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.json());
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
    // Decided: no more inspection.
    app.get(&url).token(&approver).await.assert_status(404);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test(app = fx::app)]
async fn a_rejected_or_overdue_approval_lets_its_file_go(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let (rejected, _) = request(&app, &clerk).await;
    app.post(format!("{API}/approvals/{rejected}/reject"))
        .token(&approver)
        .json(json!({ "reason": "no" }))
        .await
        .assert_ok();
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);

    // An overdue request's file goes with one sweep, nothing else.
    let (overdue, _) = request(&app, &clerk).await;
    let id = overdue.clone();
    app.scope(async move || {
        let past = laravel::time::Timestamp::from_second(946_684_800).expect("2000");
        laravel::db::table("backroom_approvals")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("expires_at", past))
            .await
    })
    .await
    .expect("moved");
    app.command("backroom:files:sweep").await.assert_successful();
    let status = common::count_sql(
        &app,
        format!("SELECT COUNT(*) FROM backroom_approvals WHERE id = '{overdue}' AND status = 'expired'"),
    )
    .await;
    assert_eq!(status, 1);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test(app = fx::app)]
async fn a_queued_run_holds_its_files_until_it_ends(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let first = token_for(&app, &clerk, "@attach_docs.docs", "a.pdf", &pdf()).await;
    let second = token_for(&app, &clerk, "@attach_docs.docs", "b.pdf", &pdf()).await;
    let queued = run(
        &app,
        &clerk,
        "attach_docs",
        json!({ "docs": [wire(&first), wire(&second)] }),
    )
    .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    // The test queue is `sync`: the run already ran.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    shown.assert_ok();
    let run_view = shown.json()["data"].clone();
    assert_eq!(run_view["status"], "succeeded", "{run_view}");
    assert_eq!(
        run_view["result"]["message"],
        format!("attached 2 documents ({} bytes)", 2 * pdf().len()),
        "{run_view}"
    );
    let rows = fx::rows(&app, "action_input").await;
    assert_eq!(rows.len(), 2);
    for (status, _, key) in rows {
        assert_eq!(status, "discarding");
        assert_eq!(key, Some(format!("run:{run_id}")));
    }
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

/// Stored inputs never show an id or a key, on any reader.
#[laravel::test(app = fx::app)]
async fn stored_inputs_are_projected_everywhere(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let (approval, _) = request(&app, &clerk).await;
    let stored: Value = app
        .scope({
            let approval = approval.clone();
            async move || backroom::approvals::find(&approval).await
        })
        .await
        .expect("read")
        .expect("an approval")
        .input
        .clone();
    let id = stored["file"]["$backroom_file"].as_str().expect("sealed").to_owned();
    for path in [
        format!("/approvals/{approval}"),
        "/approvals".to_owned(),
        "/inbox".to_owned(),
    ] {
        let shown = app.get(format!("{API}{path}")).token(&clerk).await;
        shown.assert_ok();
        // The id is only ever part of the download route (`download_url`), never a member.
        let mut body = shown.json();
        strip(&mut body, "download_url");
        let text = body.to_string();
        assert!(!text.contains(&id), "{path}: {text}");
        assert!(!text.contains("backroom/"), "{path}: {text}");
    }
    let audit: Vec<(Option<Value>, Option<Value>)> = app
        .scope(async || {
            laravel::db::table("backroom_audit_logs")
                .select([laravel::db::col("before"), laravel::db::col("after")])
                .get()
                .await
        })
        .await
        .expect("audit rows");
    let audit = audit
        .iter()
        .filter(|(before, after)| format!("{before:?}{after:?}").contains(&id))
        .count();
    assert_eq!(audit, 0);
}

/// Review (B m2, A n-1): a stored request whose upload input was since renamed (a later deploy)
/// still shows its files as metadata only, at the top level and in a list.
#[laravel::test(app = fx::app)]
async fn a_renamed_inputs_stored_files_are_projected_too(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let (approval, _) = request(&app, &clerk).await;
    let id = approval.clone();
    let file_id = app
        .scope(async move || {
            let mut stored = backroom::approvals::find(&id).await?.expect("an approval").input;
            let sealed = stored
                .as_object_mut()
                .and_then(|object| object.remove("file"))
                .expect("the sealed file");
            let file_id = sealed["$backroom_file"].as_str().expect("sealed").to_owned();
            stored["price_list"] = sealed.clone();
            stored["price_lists"] = json!([sealed.clone(), sealed]);
            laravel::db::table("backroom_approvals")
                .filter(laravel::db::col("id").eq(id))
                .update(laravel::db::Values::new().set("input", laravel::db::Json(stored)))
                .await?;
            Ok::<_, backroom::BackroomError>(file_id)
        })
        .await
        .expect("renamed");
    for (token, path) in [
        (&approver, format!("/approvals/{approval}")),
        (&clerk, format!("/approvals/{approval}")),
        (&approver, "/approvals".to_owned()),
        (&clerk, "/inbox".to_owned()),
    ] {
        let shown = app.get(format!("{API}{path}")).token(token).await;
        shown.assert_ok();
        let text = shown.text();
        assert!(!text.contains(&file_id), "{path}: {text}");
        assert!(!text.contains("$backroom_file"), "{path}: {text}");
    }
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&approver)
        .await
        .json();
    let input = shown["data"]["input"].clone();
    let metadata = json!({ "name": "prices.csv", "type": "text/plain; charset=utf-8", "size": 14 });
    assert_eq!(input["price_list"], metadata, "{input}");
    assert_eq!(input["price_lists"], json!([metadata.clone(), metadata]), "{input}");
}
