//! A request's reason: checked alike on every surface, kept only by a request that waits, and
//! shown to whoever may see the request.

use backroom::prelude::*;
use backroom::{AccessMode, ActionRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m72g_fixtures::{API, Scrap, app, asked, audited, decide, memo, person, run, status, view};

/// Mints a delegated agent of `user`'s; its handle and its secret.
async fn delegated(app: &Application, user: i64, role: &str, mode: AccessMode) -> (Acting, String) {
    let token = Token::delegated(user, "helper").roles([role]).mode(mode);
    let minted = app
        .scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    (minted.acting, raw)
}

/// The audit log as an admin reads it.
async fn audit_log(app: &Application) -> String {
    let admin = person(app, "user:boss", "admin").await;
    let reply = app.get(format!("{API}/audit")).token(&admin).await;
    reply.assert_ok();
    reply.text()
}

#[laravel::test(app = app)]
async fn a_reason_is_trimmed_and_blank_means_none(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let id = memo(&app, "One").await;
    // The limit counts characters, so 2,000 of three bytes each still fit.
    let long = "あ".repeat(2_000);
    for (sent, kept) in [
        (
            json!("  A customer asked.\n\nTwice. "),
            json!("A customer asked.\n\nTwice."),
        ),
        (json!(null), Value::Null),
        (json!(""), Value::Null),
        (json!(" \n\t "), Value::Null),
        (
            json!("**bold** <b>x</b> [a](https://example.com)"),
            json!("**bold** <b>x</b> [a](https://example.com)"),
        ),
        (json!(long), json!(long)),
        (json!(format!("  {long}  ")), json!(long)),
    ] {
        let request = asked(&app, &editor, "issue", &[id], json!({ "reason": sent })).await;
        assert_eq!(view(&app, &editor, &request).await["request_reason"], kept);
    }
    let silent = asked(&app, &editor, "issue", &[id], json!({})).await;
    assert_eq!(view(&app, &editor, &silent).await["request_reason"], Value::Null);
}

#[laravel::test(app = app)]
async fn a_reason_that_cant_be_kept_is_refused_whatever_the_call_does(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let id = memo(&app, "One").await;
    let too_long = "あ".repeat(2_001);
    // `stamp` never waits, and a dry run never asks: the words are held to the same rule.
    for action in ["issue", "stamp", "issue/dry-run", "stamp/dry-run"] {
        for reason in [json!(7), json!(["a"]), json!({ "a": 1 }), json!(true), json!(too_long)] {
            let refused = run(&app, &editor, action, &[id], json!({ "reason": reason })).await;
            assert_eq!(refused.status(), 422, "{action}: {}", refused.text());
            let errors = refused.json()["error"]["fields"].clone();
            assert!(errors["reason"].is_array(), "{action}: {}", refused.text());
        }
        let blank = run(&app, &editor, action, &[id], json!({ "reason": "  " })).await;
        assert!(blank.status().is_success(), "{action}: {}", blank.text());
    }
    let refused = app
        .delete(format!("{API}/resources/memos/records/{id}"))
        .token(&editor)
        .json(json!({ "reason": 7 }))
        .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m72g_memos WHERE deleted_at IS NULL").await,
        1
    );
}

#[laravel::test(app = app)]
async fn an_action_that_runs_at_once_keeps_no_reason(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let id = memo(&app, "One").await;
    let ran = run(&app, &editor, "stamp", &[id], json!({ "reason": "because-xyz" })).await;
    ran.assert_ok();
    assert!(!ran.text().contains("because-xyz"), "{}", ran.text());
    assert_eq!(status(&app, id).await, "stamped");
    let log = audit_log(&app).await;
    assert!(log.contains("stamp") && !log.contains("because-xyz"), "{log}");
}

/// The reason is the request's own: the app's `input.reason` keeps its meaning, a retry under the
/// same key answers the first request with the first words, and only the request holds them.
#[laravel::test(app = app)]
async fn a_reason_stays_with_its_request(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    let body = json!({ "reason": "why-asked", "input": { "reason": "app-word" }, "idempotency_key": "k-1" });
    let request = asked(&app, &editor, "issue", &[id], body).await;
    let again = json!({ "reason": "other-words", "input": { "reason": "app-word" }, "idempotency_key": "k-1" });
    assert_eq!(asked(&app, &editor, "issue", &[id], again).await, request);

    let shown = view(&app, &approver, &request).await;
    assert_eq!(shown["request_reason"], "why-asked");
    assert_eq!(shown["input"], json!({ "reason": "app-word" }));

    let log = audit_log(&app).await;
    assert!(!log.contains("why-asked"), "{log}");
    let log: Value = serde_json::from_str(&log).expect("json");
    let rows = log["data"].as_array().expect("rows");
    let row = rows
        .iter()
        .find(|row| row["event"] == "approval.requested")
        .expect("a row");
    assert_eq!(row["after"], json!({ "has_reason": true }), "{row}");
    let notices =
        "SELECT COUNT(*) FROM backroom_notifications WHERE title LIKE '%why-asked%' OR body LIKE '%why-asked%'";
    assert_eq!(common::count(&app, notices).await, 0);

    decide(&app, &approver, &request, "approve").await.assert_ok();
    assert_eq!(
        status(&app, id).await,
        "app-word",
        "the action got its own input, not the request's reason"
    );
    assert_eq!(view(&app, &editor, &request).await["request_reason"], "why-asked");
    assert_eq!(audited(&app, "approval.requested", &request).await.len(), 1);
}

#[laravel::test(app = app)]
async fn a_held_delete_carries_its_reason(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let (acting, raw) = delegated(&app, ada.id, "editor", AccessMode::Standard).await;
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let shown = async |id: &str| {
        let reply = browser.get(&app, &format!("/approvals/{id}")).await;
        assert_eq!(reply.status(), 200, "{}", reply.text());
        reply.json()["data"].clone()
    };
    let approval = |body: &Value| body["approval_id"].as_str().expect("an approval").to_owned();

    // HTTP: a body is optional, and an empty one is no reason.
    for (index, body) in [
        None,
        Some(json!({})),
        Some(json!({ "reason": null })),
        Some(json!({ "reason": " A duplicate. " })),
    ]
    .into_iter()
    .enumerate()
    {
        let id = memo(&app, "HTTP").await;
        let request = app
            .delete(format!("{API}/resources/scraps/records/{id}"))
            .token(&raw)
            .header("idempotency-key", format!("d-{index}"));
        let expected = body
            .as_ref()
            .and_then(|body| body["reason"].as_str())
            .map_or(Value::Null, |reason| json!(reason.trim()));
        let held = match body {
            Some(body) => request.json(body).await,
            None => request.await,
        };
        assert_eq!(held.status(), 202, "{}", held.text());
        let data = shown(&approval(&held.json())).await;
        assert_eq!(data["request_reason"], expected);
        assert_eq!(data["action_label"], "Delete", "{data}");
        assert_eq!(data["action_description"], Value::Null, "{data}");
    }

    // MCP.
    let id = memo(&app, "MCP").await;
    let args = json!({ "id": id.to_string(), "reason": "Said over MCP." });
    let held = common::mcp_call(&app, &raw, "scraps_delete", args).await;
    assert_eq!(
        shown(&approval(&held)).await["request_reason"],
        "Said over MCP.",
        "{held}"
    );

    // Rust.
    let id = memo(&app, "Rust").await;
    let handle = acting.clone();
    let held = app
        .scope(async move || {
            let memo = Scrap::find(id).await?.expect("a memo");
            handle.delete(&memo).reason("Said in Rust.").send().await
        })
        .await
        .expect("held");
    let backroom::security::enforce::Deleted::PendingConfirmation(receipt) = held else {
        panic!("the delete waits: {held:?}");
    };
    assert_eq!(shown(&receipt.approval_id).await["request_reason"], "Said in Rust.");
}

#[laravel::test(app = app)]
async fn mcp_and_rust_calls_carry_a_reason(app: Application) {
    let agent = common::token(&app, "agent:ed", ActorKind::Agent, &["editor"]).await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    let args = json!({ "target_ids": [id], "reason": "An agent says." });
    let asked = common::mcp_call(&app, &agent, "memos_action_issue", args).await;
    let request = asked["approval_id"].as_str().unwrap_or_else(|| panic!("{asked}"));
    assert_eq!(view(&app, &approver, request).await["request_reason"], "An agent says.");

    let bad = common::mcp_call(
        &app,
        &agent,
        "memos_action_issue",
        json!({ "target_ids": [id], "reason": 7 }),
    )
    .await;
    assert!(bad.to_string().contains("reason"), "{bad}");

    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("rusty").role("editor")).await?.acting;
            bot.resource("memos")
                .run("issue", ActionRequest::targets([id.to_string()]).reason("Rust says."))
                .await?
                .pending()
        })
        .await
        .expect("pending");
    assert_eq!(
        view(&app, &approver, &receipt.approval_id).await["request_reason"],
        "Rust says."
    );
}

/// The tool a caller sees takes a `reason` only when that caller's own call may wait.
#[laravel::test(app = app)]
async fn mcp_lists_the_reason_only_where_a_call_may_wait(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let reasons = |tools: Vec<Value>| -> Vec<String> {
        tools
            .into_iter()
            .filter(|tool| tool["inputSchema"]["properties"]["reason"].is_object())
            .map(|tool| tool["name"].as_str().expect("a name").to_owned())
            .collect()
    };
    let (_, full) = delegated(&app, ada.id, "editor", AccessMode::Full).await;
    let listed = reasons(common::mcp_tools(&app, &full).await);
    assert_eq!(
        listed,
        ["memos_action_issue", "memos_action_crash", "memos_action_later",]
    );

    let token = Token::delegated(ada.id, "careful")
        .roles(["editor"])
        .mode(AccessMode::Standard);
    let standard = app
        .scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted");
    let listed = reasons(common::mcp_tools(&app, standard.secret.expose()).await);
    for tool in [
        "memos_action_issue",
        "memos_action_shred",
        "memos_force_delete",
        "scraps_delete",
    ] {
        assert!(listed.iter().any(|name| name == tool), "{tool}: {listed:?}");
    }
    // What runs at once has nothing to explain.
    for tool in ["memos_action_stamp", "memos_delete", "memos_restore"] {
        assert!(listed.iter().all(|name| name != tool), "{tool}: {listed:?}");
    }
}
