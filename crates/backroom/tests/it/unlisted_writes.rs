//! A tool that writes or may defer runs only when `tools/list` offers it: an unlisted one answers
//! as a tool that doesn't exist, and writes nothing, even where its handler would have succeeded.

use backroom::context::{AccessMode, ActorKind};
use backroom::{Acting, Token};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, token};
use crate::m46_fixtures::{app, seed};

/// The error a call of `tool` answers through MCP, without its per-request trace ID.
async fn error_of(app: &Application, raw: &str, tool: &str, arguments: Value) -> Value {
    let mut reply = common::mcp_call(app, raw, tool, arguments).await;
    if let Some(error) = reply["error"].as_object_mut() {
        error.remove("trace_id");
    }
    reply
}

async fn offered(app: &Application, raw: &str) -> Vec<String> {
    common::mcp_tools(app, raw)
        .await
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

/// One shelf; its key.
async fn shelf(app: &Application) -> String {
    app.scope(async || {
        let row = laravel::db::Values::new()
            .set("title", "North".to_owned())
            .set("author_id", Some("owner".to_owned()));
        common::insert_rows("m46_shelves", vec![row]).await?;
        let keys: Vec<i64> = laravel::db::table("m46_shelves")
            .order_by("id")
            .pluck::<i64>("id")
            .await?;
        Ok::<_, laravel::Error>(keys[0].to_string())
    })
    .await
    .expect("a shelf")
}

async fn updated_rows(app: &Application) -> i64 {
    common::count_sql(
        app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.updated'".to_owned(),
    )
    .await
}

/// `stacker` reads shelves and may update them, but writes none of their fields, so it isn't
/// offered `shelves_update`. An update with nothing in it would pass the policy: unlisted, it is a
/// nonexistent tool's answer, and nothing is written (no `resource.updated` row).
#[laravel::test(app = app)]
async fn an_unlisted_update_writes_nothing_and_answers_as_a_nonexistent_tool(app: Application) {
    let key = shelf(&app).await;
    let stacker = token(&app, "agent:stacker", ActorKind::Agent, &["stacker"]).await;
    let names = offered(&app, &stacker).await;
    assert!(names.contains(&"shelves_get".to_owned()), "{names:?}");
    assert!(!names.contains(&"shelves_update".to_owned()), "{names:?}");
    let nonexistent = error_of(&app, &stacker, "shelves_drop", json!({})).await;
    assert_eq!(nonexistent["error"]["code"], "not_found", "{nonexistent}");
    for arguments in [json!({ "id": key }), json!({ "id": key, "dry_run": true })] {
        let refused = error_of(&app, &stacker, "shelves_update", arguments.clone()).await;
        assert_eq!(refused, nonexistent, "{arguments}");
    }
    assert_eq!(updated_rows(&app).await, 0);
}

/// An approval request's replay (the same idempotency key) is a call too: once the action is no
/// longer offered to the caller, it is a nonexistent tool's answer, not the stored request.
#[laravel::test(app = app)]
async fn a_replay_of_an_unlisted_action_answers_as_a_nonexistent_tool(app: Application) {
    let ids = seed(&app, &[("North", "open", "a", None)]).await;
    let admin = token(&app, "agent:rep", ActorKind::Agent, &["admin"]).await;
    let restricted = token(&app, "agent:rep", ActorKind::Agent, &["admin", "getless"]).await;
    let arguments = json!({ "target_ids": [ids[0].clone()], "idempotency_key": "reuse" });
    let first = common::mcp_call(&app, &admin, "tickets_action_refund", arguments.clone()).await;
    assert_eq!(first["status"], "pending_approval", "{first}");
    assert!(
        !offered(&app, &restricted)
            .await
            .contains(&"tickets_action_refund".to_owned())
    );
    let replay = error_of(&app, &restricted, "tickets_action_refund", arguments).await;
    assert_eq!(replay, error_of(&app, &restricted, "tickets_drop", json!({})).await);
}

async fn delegated(app: &Application, user: i64, label: &str, mode: AccessMode) -> Acting {
    app.scope(async move || {
        backroom::panel()
            .await?
            .mint(Token::delegated(user, label).roles(["stacker"]).mode(mode))
            .await
    })
    .await
    .expect("minted")
    .acting
}

/// `stacker` isn't offered `shelves_update`, whatever the mode: calling it is calling a tool that
/// doesn't exist.
#[laravel::test(app = app)]
async fn an_update_no_mode_offers_is_a_nonexistent_tool(app: Application) {
    let key = shelf(&app).await;
    let alice = common::user(&app, "alice@example.com", "stacker").await;
    for (label, mode) in [("standard", AccessMode::Standard), ("full", AccessMode::Full)] {
        let agent = delegated(&app, alice.id, label, mode).await;
        let listed: Vec<String> = app
            .scope(async || agent.tools().list().await)
            .await
            .expect("listed")
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert!(
            listed.contains(&"shelves_get".to_owned()) && !listed.contains(&"shelves_update".to_owned()),
            "{listed:?}"
        );
        let call = |name: &'static str, args: Value| {
            let agent = agent.clone();
            app.scope(async move || agent.tools().call(name, args).await)
        };
        let refused = call("shelves_update", json!({ "id": key })).await.expect_err("refused");
        let nonexistent = call("shelves_drop", json!({})).await.expect_err("unknown");
        assert_eq!(refused.status().as_u16(), 404, "{refused}");
        assert_eq!(refused.to_string(), nonexistent.to_string());
    }
    assert_eq!(updated_rows(&app).await, 0);
}
