//! Taking a pending request back: who may, what it ends, what it leaves alone, and that it is
//! final.

use std::time::Duration;

use backroom::approvals;
use backroom::prelude::*;
use backroom::{AccessMode, ApprovalEventKind};
use laravel::db::{Values, col};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m18b_impersonation::Browser;
use crate::m72g_fixtures::{
    API, EVENTS, app, app_writes, asked, audited, decide, memo, on_scratch, panel, person, run, set, status, view,
};

async fn mint(app: &Application, token: Token) -> (Acting, String) {
    let minted = app
        .scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    (minted.acting, raw)
}

#[laravel::test(app = app)]
async fn its_requester_takes_it_back_whoever_they_are(app: Application) {
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "One").await;
    for (actor, kind) in [
        ("user:editor", ActorKind::Human),
        ("agent:ed", ActorKind::Agent),
        ("service:ed", ActorKind::Service),
    ] {
        let token = common::token(&app, actor, kind, &["editor"]).await;
        let request = asked(&app, &token, "issue", &[id], json!({ "idempotency_key": "same" })).await;
        assert_eq!(view(&app, &token, &request).await["can_withdraw"], true);
        assert_eq!(view(&app, &approver, &request).await["can_withdraw"], false);

        let withdrawn = decide(&app, &token, &request, "withdraw").await;
        withdrawn.assert_ok();
        let data = withdrawn.json()["data"].clone();
        assert_eq!(data["status"], "withdrawn", "{data}");
        assert_eq!(data["decision_kind"], "withdrawn", "{data}");
        assert_eq!(data["can_withdraw"], false, "{data}");
        assert_eq!(data["decided_by_id"], Value::Null, "{data}");
        assert_eq!(data["approved_by_id"], Value::Null, "{data}");
        assert_eq!(audited(&app, "approval.withdrawn", &request).await, ["ok"]);

        // Final: not approved, not rejected, not withdrawn again.
        for (token, verb) in [(&approver, "approve"), (&approver, "reject"), (&token, "withdraw")] {
            let refused = decide(&app, token, &request, verb).await;
            assert_eq!(refused.status(), 409, "{verb}: {}", refused.text());
        }
        // The key stays used: it answers the withdrawn request, and nothing new waits.
        let again = run(&app, &token, "issue", &[id], json!({ "idempotency_key": "same" })).await;
        let body = again.json();
        assert_eq!(body["approval_id"], json!(request), "{body}");
        assert_eq!(body["status"], "withdrawn", "{body}");
    }
    assert_eq!(status(&app, id).await, "draft");
}

/// A delete that waited for the agent's person: the same key answers the withdrawn request, and
/// deletes nothing.
#[laravel::test(app = app)]
async fn a_withdrawn_deletes_key_answers_it(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let id = memo(&app, "One").await;
    let careful = Token::delegated(ada.id, "careful")
        .roles(["editor"])
        .mode(AccessMode::Standard);
    let (_, agent) = mint(&app, careful).await;
    let delete = async || {
        app.delete(format!("{API}/resources/scraps/records/{id}"))
            .token(&agent)
            .header("idempotency-key", "gone-1")
            .await
    };
    let held = delete().await;
    assert_eq!(held.status(), 202, "{}", held.text());
    let request = held.json()["approval_id"].as_str().expect("an approval").to_owned();
    decide(&app, &agent, &request, "withdraw").await.assert_ok();
    let again = delete().await.json();
    assert_eq!(again["approval_id"], json!(request), "{again}");
    assert_eq!(again["status"], "withdrawn", "{again}");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m72g_memos").await, 1);
}

#[laravel::test(app = app)]
async fn nobody_else_takes_it_back(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let request = asked(&app, &editor, "issue", &[memo(&app, "One").await], json!({})).await;
    // An approver rejects instead, and an admin who can see it may do no more.
    let namesake = common::token(&app, "user:editor", ActorKind::Service, &["approver"]).await;
    let admin = common::token(&app, "user:boss", ActorKind::Human, &["admin", "approver"]).await;
    let approver = person(&app, "user:approver", "approver").await;
    let read_only = common::token_with(&app, "user:editor", ActorKind::Human, &["editor"], true).await;
    let tokens = [&admin, &approver, &read_only];
    for (index, token) in tokens.into_iter().enumerate() {
        assert_eq!(view(&app, token, &request).await["can_withdraw"], false, "{index}");
        let refused = decide(&app, token, &request, "withdraw").await;
        assert_eq!(refused.status(), 403, "{index}: {}", refused.text());
    }
    assert_eq!(audited(&app, "approval.withdrawn", &request).await, ["denied"; 3]);

    // Someone who can't see the request can't tell it exists, and leaves no row about it.
    // A service whose id reads the same as the requester's is a stranger too.
    let stranger = person(&app, "user:stranger", "guest").await;
    let missing = decide(&app, &stranger, "no-such-request", "withdraw").await;
    assert_eq!(missing.status(), 404, "{}", missing.text());
    for token in [&stranger, &namesake] {
        let refused = decide(&app, token, &request, "withdraw").await;
        assert_eq!(refused.status(), 404, "{}", refused.text());
    }
    assert_eq!(audited(&app, "approval.withdrawn", &request).await.len(), 3);
    assert_eq!(view(&app, &editor, &request).await["status"], "pending");
}

/// The person an agent acts for stops a request that waits for an approver. One that waits for
/// that person they decline: it is a decision, which they take in their own session.
#[laravel::test(app = app)]
async fn the_person_an_agent_acts_for_takes_its_request_back(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let bob = common::user(&app, "bob@example.com", "editor").await;
    let id = memo(&app, "One").await;
    let owner = person(&app, &format!("user:{}", ada.id), "editor").await;
    let other = person(&app, &format!("user:{}", bob.id), "editor").await;
    let full = Token::delegated(ada.id, "full")
        .roles(["editor"])
        .mode(AccessMode::Full);
    let (_, agent) = mint(&app, full).await;
    let request = asked(&app, &agent, "issue", &[id], json!({})).await;
    assert_eq!(view(&app, &owner, &request).await["can_withdraw"], true);
    let refused = decide(&app, &other, &request, "withdraw").await;
    assert!([403, 404].contains(&refused.status().as_u16()), "{}", refused.text());
    decide(&app, &owner, &request, "withdraw").await.assert_ok();
    assert_eq!(view(&app, &agent, &request).await["status"], "withdrawn");

    let careful = Token::delegated(ada.id, "careful")
        .roles(["editor"])
        .mode(AccessMode::Standard);
    let (_, agent) = mint(&app, careful).await;
    let held = asked(&app, &agent, "shred", &[id], json!({})).await;
    let browser = Browser::sign_in(&app, &ada).await;
    let shown = browser.get(&app, &format!("/approvals/{held}")).await;
    assert_eq!(shown.json()["data"]["can_withdraw"], false, "{}", shown.text());
    let refused = browser
        .post(&app, &format!("/approvals/{held}/withdraw"), json!({}))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    decide(&app, &agent, &held, "withdraw").await.assert_ok();
}

/// An admin viewing as the requester sees what that person sees, and still can't take back their
/// request, whether or not the session may write.
async fn viewing_as_the_requester(app: Application) {
    let boss = common::user(&app, "boss@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let token = person(&app, &format!("user:{}", ada.id), "editor").await;
    let request = asked(&app, &token, "issue", &[memo(&app, "One").await], json!({})).await;
    let mut browser = Browser::sign_in(&app, &boss).await;
    browser.view_as(&app, &ada).await.assert_ok();
    let shown = browser.get(&app, &format!("/approvals/{request}")).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["can_withdraw"], false, "{}", shown.text());
    let refused = browser
        .post(&app, &format!("/approvals/{request}/withdraw"), json!({}))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(view(&app, &token, &request).await["status"], "pending");
}

#[laravel::test(app = app)]
async fn viewing_as_the_requester_doesnt_take_it_back(app: Application) {
    viewing_as_the_requester(app).await;
}

#[laravel::test(app = app_writes)]
async fn viewing_as_the_requester_with_writes_doesnt_take_it_back(app: Application) {
    viewing_as_the_requester(app).await;
}

#[laravel::test(app = app)]
async fn losing_sight_of_the_record_doesnt_stop_it(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let id = memo(&app, "One").await;
    let request = asked(&app, &editor, "issue", &[id], json!({})).await;
    common::register_token_user_in(&app, "user:editor", &["approver"]).await;
    set(&app, id, "status", "private").await;
    let shown = view(&app, &editor, &request).await;
    assert_eq!(shown["can_withdraw"], true, "{shown}");
    decide(&app, &editor, &request, "withdraw").await.assert_ok();
}

/// A request the app no longer has the action for can't run, and can still be taken back.
#[laravel::test(app = app)]
async fn a_removed_actions_request_is_taken_back(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let request = asked(&app, &editor, "issue", &[memo(&app, "One").await], json!({})).await;
    let id = request.clone();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id))
            .update(Values::new().set("action_name", "gone"))
            .await
    })
    .await
    .expect("renamed");
    let shown = view(&app, &editor, &request).await;
    assert_eq!(
        (&shown["action_label"], &shown["action_description"]),
        (&Value::Null, &Value::Null),
        "{shown}"
    );
    decide(&app, &editor, &request, "withdraw").await.assert_ok();
}

#[laravel::test(app = app)]
async fn past_its_deadline_it_expires_instead(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let request = asked(&app, &editor, "issue", &[memo(&app, "One").await], json!({})).await;
    let id = request.clone();
    app.scope(async move || {
        let past = laravel::now()
            .timestamp()
            .checked_sub(laravel::time::SignedDuration::from_secs(5))
            .unwrap();
        laravel::db::table("backroom_approvals")
            .filter(col("id").eq(id))
            .update(Values::new().set("expires_at", past))
            .await
    })
    .await
    .expect("aged");
    assert_eq!(view(&app, &editor, &request).await["can_withdraw"], false);
    let late = decide(&app, &editor, &request, "withdraw").await;
    assert_eq!(late.status(), 410, "{}", late.text());
    assert_eq!(view(&app, &editor, &request).await["status"], "expired");
    assert!(audited(&app, "approval.withdrawn", &request).await.is_empty());
}

/// It leaves the inbox and its count, shows in the history, sends no notice, and the app's hook
/// hears it once.
#[laravel::test(app = app)]
async fn it_leaves_the_inbox_without_a_notice(app: Application) {
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let request = asked(&app, &editor, "issue", &[memo(&app, "One").await], json!({})).await;
    let read = async |path: &str| app.get(format!("{API}{path}")).token(&approver).await.json();
    assert_eq!(read("/approvals/waiting").await["count"], 1);
    let notices = common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await;
    decide(&app, &editor, &request, "withdraw").await.assert_ok();
    assert_eq!(read("/approvals/waiting").await["count"], 0);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        notices
    );
    let history = read("/approvals?status=withdrawn").await;
    assert_eq!(history["data"][0]["id"], json!(request), "{history}");
    for path in ["/approvals?view=history", "/approvals?view=history&status=withdrawn"] {
        let history = read(path).await;
        assert_eq!(history["data"][0]["id"], json!(request), "{path}: {history}");
    }

    let mut heard = Vec::new();
    for _ in 0..100 {
        heard = EVENTS
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.approval_id == request)
            .map(|event| event.kind)
            .collect();
        if heard.len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(heard, [ApprovalEventKind::Requested, ApprovalEventKind::Withdrawn]);
}

#[laravel::test(app = app)]
async fn over_mcp_and_in_rust(app: Application) {
    let id = memo(&app, "One").await;
    let agent = common::token(&app, "agent:ed", ActorKind::Agent, &["editor"]).await;
    let request = asked(&app, &agent, "issue", &[id], json!({})).await;
    let withdrawn = common::mcp_call(&app, &agent, "approvals_withdraw", json!({ "id": request })).await;
    assert_eq!(withdrawn["data"]["status"], "withdrawn", "{withdrawn}");

    // Listed to a caller that may write, never to one that may only read.
    let names = |tools: Vec<Value>| tools.iter().map(|tool| tool["name"].to_string()).collect::<String>();
    assert!(names(common::mcp_tools(&app, &agent).await).contains("approvals_withdraw"));
    let reader = common::token_with(&app, "agent:reader", ActorKind::Agent, &["editor"], true).await;
    let listed = names(common::mcp_tools(&app, &reader).await);
    assert!(
        listed.contains("approvals_get") && !listed.contains("approvals_withdraw"),
        "{listed}"
    );

    let (acting, raw) = mint(&app, Token::agent("rusty").role("editor")).await;
    let request = asked(&app, &raw, "issue", &[id], json!({})).await;
    let handle = acting.clone();
    let taken = request.clone();
    let view = app
        .scope(async move || handle.withdraw(taken.as_str()).await)
        .await
        .expect("withdrawn");
    assert_eq!(view.status, approvals::ApprovalStatus::Withdrawn);
    assert!(!view.can_withdraw);

    // A narrowed toolset keeps to what it was given.
    let request = asked(&app, &raw, "issue", &[id], json!({})).await;
    app.scope(async move || {
        let args = json!({ "id": request });
        let tools = acting.tools().read_only();
        assert!(tools.call("approvals_withdraw", args.clone()).await.is_err());
        let tools = acting.tools().only(["approvals_get"]);
        assert!(tools.call("approvals_withdraw", args.clone()).await.is_err());
        let tools = acting.tools().resources(["articles"]);
        assert!(tools.call("approvals_withdraw", args.clone()).await.is_err());
        let tools = acting.tools().resources(["memos"]);
        let output = tools.call("approvals_withdraw", args).await.expect("withdrawn");
        assert_eq!(output.value["data"]["status"], "withdrawn", "{}", output.value);
    })
    .await;
}

fn small_budget() -> Application {
    common::configure_scratch(panel(false).guardrails(|g| g.mutations_per_hour(1))).create()
}

/// Stopping something is never refused for a budget, but it still needs a token that may write.
#[laravel::test(app = small_budget)]
async fn it_is_free_and_still_needs_a_token_that_writes(app: Application) {
    app.command("migrate").await.assert_successful();
    let id = memo(&app, "One").await;
    let agent = common::token(&app, "agent:ed", ActorKind::Agent, &["editor"]).await;
    let request = asked(&app, &agent, "issue", &[id], json!({})).await;
    let charged = async || {
        common::count(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'g.mut'",
        )
        .await
    };
    let before = charged().await;
    assert_eq!(before, 1, "the request spent the hour's one write");
    decide(&app, &agent, &request, "withdraw").await.assert_ok();
    assert_eq!(charged().await, before);
}

#[laravel::test(app = on_scratch)]
async fn a_token_tripped_since_takes_nothing_back(app: Application) {
    app.command("migrate").await.assert_successful();
    let id = memo(&app, "One").await;
    let (acting, raw) = mint(&app, Token::agent("rusty").role("editor")).await;
    let request = asked(&app, &raw, "issue", &[id], json!({})).await;
    let taken = request.clone();
    let refused = app
        .scope(async move || {
            // The caller's context was made before the token stepped down.
            let ctx = acting.context().await?;
            laravel::db::table("backroom_tokens")
                .filter(col("actor_id").eq("agent:rusty"))
                .update(
                    Values::new()
                        .set("tripped_mode", "read_only")
                        .set("tripped_reason", "mutations_per_hour"),
                )
                .await?;
            Ok::<_, BackroomError>(approvals::withdraw(acting.panel(), &ctx, &taken).await)
        })
        .await
        .expect("ran")
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
    assert_eq!(audited(&app, "approval.withdrawn", &request).await, ["denied"]);
    let approver = person(&app, "user:approver", "approver").await;
    assert_eq!(view(&app, &approver, &request).await["status"], "pending");
}

#[laravel::test(app = on_scratch)]
async fn a_token_whose_mode_no_longer_reads_takes_nothing_back(app: Application) {
    app.command("migrate").await.assert_successful();
    let id = memo(&app, "One").await;
    let (acting, raw) = mint(&app, Token::agent("rusty").role("editor")).await;
    let request = asked(&app, &raw, "issue", &[id], json!({})).await;
    let taken = request.clone();
    let refused = app
        .scope(async move || {
            // The caller's context was made before the stored mode became one backroom refuses.
            let ctx = acting.context().await?;
            laravel::db::table("backroom_tokens")
                .filter(col("actor_id").eq("agent:rusty"))
                .update(Values::new().set("access_mode", "auto"))
                .await?;
            Ok::<_, BackroomError>(approvals::withdraw(acting.panel(), &ctx, &taken).await)
        })
        .await
        .expect("ran")
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 401, "{refused}");
    let approver = person(&app, "user:approver", "approver").await;
    assert_eq!(view(&app, &approver, &request).await["status"], "pending");
}

/// A tripped agent hears of its trip for a tool only the trip takes: not for a request its toolset
/// leaves out, nor for one its owner couldn't take back either.
#[laravel::test(app = app)]
async fn a_trip_answers_only_for_what_it_holds(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let token = Token::delegated(ada.id, "helper").role("editor").mode(AccessMode::Full);
    let (acting, raw) = mint(&app, token).await;
    let request = asked(&app, &raw, "issue", &[memo(&app, "One").await], json!({})).await;
    app.scope(async || {
        laravel::db::table("backroom_tokens")
            .update(
                Values::new()
                    .set("tripped_mode", "read_only")
                    .set("tripped_reason", "denied_burst"),
            )
            .await
    })
    .await
    .expect("tripped");
    let answers = async || {
        let (acting, request) = (acting.clone(), request.clone());
        app.scope(async move || {
            let mut answers = Vec::new();
            for resource in ["memos", "articles"] {
                let tools = acting.tools().resources([resource]);
                let refused = tools.call("approvals_withdraw", json!({ "id": request })).await;
                answers.push(refused.err().map(|error| error.status().as_u16()));
            }
            answers
        })
        .await
    };
    assert_eq!(answers().await, [Some(403), Some(404)]);
    let id = ada.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(col("id").eq(id))
            .update(Values::new().set("role", "editor,readonly"))
            .await
    })
    .await
    .expect("read-only");
    assert_eq!(answers().await, [Some(404), Some(404)]);
}
