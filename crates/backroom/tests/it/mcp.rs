//! The MCP server — `rmcp` stateless Streamable HTTP behind the Bearer-only mount.

use crate::common;

use crate::common::{article, count, token, user};
use backroom::ActorKind;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const MCP: &str = "/api/admin/mcp";

async fn rpc(app: &Application, raw: &str, method: &str, params: serde_json::Value) -> TestResponse {
    app.post(MCP)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await
}

async fn call(app: &Application, raw: &str, tool: &str, arguments: serde_json::Value) -> serde_json::Value {
    let response = rpc(app, raw, "tools/call", json!({ "name": tool, "arguments": arguments })).await;
    response.assert_ok();
    response.json()["result"].clone()
}

#[laravel::test(app = common::create)]
async fn tool_calls_query_the_real_database_through_the_context_bridge(app: Application) {
    article(&app, "Draft", "draft").await;
    article(&app, "Live", "published").await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;

    let result = call(&app, &agent, "articles_list", json!({})).await;
    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(result["structuredContent"]["total"], 1);
    assert_eq!(result["structuredContent"]["data"][0]["title"], "Draft");
    assert!(result["structuredContent"]["data"][0].get("internal_notes").is_none());
    let text = result["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(text).unwrap(),
        result["structuredContent"]
    );

    let id = result["structuredContent"]["data"][0]["id"].clone();
    let updated = call(
        &app,
        &agent,
        "articles_update",
        json!({ "id": id, "title": "Edited by MCP" }),
    )
    .await;
    assert_eq!(updated["isError"], false, "{updated}");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Edited by MCP'").await,
        1
    );
    app.assert_database_has(
        "backroom_audit_logs",
        json!({ "event": "resource.updated", "surface": "mcp", "actor_id": "agent:moderator" }),
    )
    .await;
}

/// What the server's instructions promise about the audit log.
#[laravel::test(app = common::create)]
async fn reads_searches_and_dry_runs_leave_no_audit_row(app: Application) {
    let id = article(&app, "Draft", "draft").await.id;
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let rows = async || count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await;
    let before = rows().await;
    for (tool, arguments) in [
        ("articles_list", json!({})),
        ("articles_list", json!({ "q": "Draft" })),
        ("articles_get", json!({ "id": id })),
        (
            "articles_action_publish",
            json!({ "target_ids": [id.to_string()], "dry_run": true }),
        ),
    ] {
        let result = call(&app, &admin, tool, arguments).await;
        assert_eq!(result["isError"], false, "{tool}: {result}");
    }
    assert_eq!(rows().await, before);
    call(&app, &admin, "articles_update", json!({ "id": id, "title": "Changed" })).await;
    assert_eq!(rows().await, before + 1);
}

#[laravel::test(app = common::create)]
async fn tools_are_role_filtered_and_annotated(app: Application) {
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let response = rpc(&app, &agent, "tools/list", json!({})).await;
    response.assert_ok();
    let tools = response.json()["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    for expected in [
        "articles_list",
        "articles_get",
        "articles_update",
        "articles_action_publish",
        "approvals_list",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    for hidden in ["locked_list", "system-health_list", "opaque_create"] {
        assert!(!names.contains(&hidden), "unexpected {hidden}: {names:?}");
    }
    let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name).unwrap().clone();
    assert_eq!(tool("articles_list")["annotations"]["readOnlyHint"], true);
    assert_eq!(tool("articles_action_purge")["annotations"]["destructiveHint"], true);
    assert_eq!(tool("articles_action_publish")["annotations"]["destructiveHint"], false);
    let update = tool("articles_update");
    let properties = update["inputSchema"]["properties"].as_object().unwrap();
    assert!(properties.contains_key("title") && properties.contains_key("id"));
    assert!(
        !properties.contains_key("status"),
        "agents can't write status: {properties:?}"
    );
    assert!(!update.to_string().contains("x-admin"));
}

/// A whole JSON-RPC reply without its per-request trace ID (in the envelope and in the text that
/// repeats it), so two replies compare as the caller reads them.
fn without_trace(mut reply: serde_json::Value) -> serde_json::Value {
    if let Some(error) = reply["result"]["structuredContent"]["error"].as_object_mut() {
        error.remove("trace_id");
    }
    if let Some(text) = reply["result"]["content"][0]["text"].as_str() {
        let mut parsed: serde_json::Value = serde_json::from_str(text).expect("the text is the envelope");
        if let Some(error) = parsed["error"].as_object_mut() {
            error.remove("trace_id");
        }
        reply["result"]["content"][0]["text"] = parsed;
    }
    reply
}

async fn reply(app: &Application, raw: &str, tool: &str, arguments: serde_json::Value) -> serde_json::Value {
    let response = rpc(app, raw, "tools/call", json!({ "name": tool, "arguments": arguments })).await;
    response.assert_ok();
    without_trace(response.json())
}

async fn listed(app: &Application, raw: &str) -> Vec<String> {
    let response = rpc(app, raw, "tools/list", json!({})).await;
    response.assert_ok();
    response.json()["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name").to_owned())
        .collect()
}

#[laravel::test(app = common::create)]
async fn calling_unlisted_tools_still_enforces_authorization(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let names = listed(&app, &agent).await;

    // A refusal of a tool the caller isn't listed answers exactly as a tool that doesn't exist:
    // resources' tools, a conditional built-in, with or without an argument the tool never takes.
    let nonexistent = reply(&app, &agent, "articles_drop_table", json!({})).await;
    assert_eq!(nonexistent["result"]["isError"], true, "{nonexistent}");
    assert_eq!(nonexistent["result"]["structuredContent"]["error"]["code"], "not_found");
    for (tool, arguments) in [
        ("locked_list", json!({})),
        ("locked_list", json!({ "no_such_argument": 1 })),
        ("locked_get", json!({ "id": 1 })),
        ("system-health_list", json!({})),
        ("audit_list", json!({})),
        ("audit_list", json!({ "no_such_argument": 1 })),
    ] {
        assert!(!names.iter().any(|name| name == tool), "{tool} is unlisted: {names:?}");
        assert_eq!(
            reply(&app, &agent, tool, arguments.clone()).await,
            nonexistent,
            "{tool} {arguments}"
        );
    }

    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'draft'").await,
        1
    );

    let pending = call(
        &app,
        &agent,
        "articles_action_publish",
        json!({ "target_ids": [draft.id.to_string()] }),
    )
    .await;
    assert_eq!(pending["structuredContent"]["status"], "pending_approval", "{pending}");
    assert!(pending["structuredContent"]["approval_id"].is_string());
}

/// A built-in the listing leaves out answers as a nonexistent tool even when its handler would
/// have found nothing to refuse: `widgets` with no item to show, `metrics` with no metric,
/// `pages_list` with no page, the run tools beside no queued action (this panel has none).
#[laravel::test(app = common::create)]
async fn unlisted_built_ins_with_nothing_to_refuse_answer_as_nonexistent(app: Application) {
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let names = listed(&app, &agent).await;
    let nonexistent = reply(&app, &agent, "articles_drop_table", json!({})).await;
    for (tool, arguments) in [
        ("widgets", json!({})),
        ("metrics", json!({ "resource": "articles" })),
        ("pages_list", json!({})),
        ("runs_list", json!({})),
        ("runs_get", json!({ "id": "01J00000000000000000000000" })),
        ("runs_cancel", json!({ "id": "01J00000000000000000000000" })),
    ] {
        assert!(!names.iter().any(|name| name == tool), "{tool} is unlisted: {names:?}");
        assert_eq!(
            reply(&app, &agent, tool, arguments.clone()).await,
            nonexistent,
            "{tool} {arguments}"
        );
    }
    // A person's own tools offer `widgets`, with its items: the panel's widget reads nothing it
    // declares, so only people see it.
    let widgets = app
        .scope(async || {
            let admin = backroom::panel()
                .await?
                .acting_as(backroom::Actor::human("user:1").roles(["admin"]));
            let listed = admin.tools().list().await?;
            assert!(listed.iter().any(|tool| tool.name == "widgets"));
            admin.tools().call("widgets", json!({})).await
        })
        .await
        .expect("widgets");
    assert!(widgets.value["items"].is_array(), "{:?}", widgets.value);
}

/// A listed tool keeps its own refusals: a field it may not write, an argument it never takes.
#[laravel::test(app = common::create)]
async fn a_listed_tools_refusals_keep_their_codes(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let forbidden = reply(
        &app,
        &agent,
        "articles_update",
        json!({ "id": draft.id, "status": "published" }),
    )
    .await;
    assert_eq!(forbidden["result"]["isError"], true, "{forbidden}");
    let error = &forbidden["result"]["structuredContent"]["error"];
    assert_eq!(error["code"], "forbidden", "{forbidden}");
    assert!(error["fields"].get("status").is_some(), "{forbidden}");
    let unknown = reply(&app, &agent, "articles_list", json!({ "no_such_argument": 1 })).await;
    let error = &unknown["result"]["structuredContent"]["error"];
    assert_eq!(error["code"], "validation_failed", "{unknown}");
    assert!(error["fields"].get("no_such_argument").is_some(), "{unknown}");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE status = 'draft'").await,
        1
    );
}

/// A `tools/call` whose params don't parse is JSON-RPC's invalid params (`-32602`), naming the
/// method; an unknown method stays method not found (`-32601`).
#[laravel::test(app = common::create)]
async fn malformed_params_are_invalid_params_and_an_unknown_method_is_not_found(app: Application) {
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    for (method, params) in [
        ("tools/call", json!({ "arguments": {} })),
        ("tools/call", json!({ "name": "articles_list", "arguments": "all" })),
    ] {
        let response = rpc(&app, &agent, method, params.clone()).await;
        response.assert_ok();
        let body = response.json();
        assert_eq!(body["error"]["code"], -32602, "{method} {params}: {body}");
        let message = body["error"]["message"].as_str().unwrap_or_default();
        assert!(message.starts_with(&format!("Invalid params for `{method}`")), "{body}");
        assert!(body.get("result").is_none(), "{body}");
    }
    let unknown = rpc(&app, &agent, "tools/unknown", json!({})).await;
    unknown.assert_ok();
    assert_eq!(unknown.json()["error"]["code"], -32601, "{}", unknown.text());
}

#[laravel::test(app = common::create)]
async fn the_mcp_endpoint_is_bearer_only_and_checks_origins(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    app.post(MCP)
        .acting_as(&admin)
        .json(body.clone())
        .header("accept", "application/json, text/event-stream")
        .await
        .assert_unauthorized();
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    app.post(MCP)
        .with_cookies_from(&login)
        .json(body.clone())
        .header("accept", "application/json, text/event-stream")
        .await
        .assert_unauthorized();
    app.post("/admin/mcp")
        .acting_as(&admin)
        .json(body.clone())
        .await
        .assert_client_error();

    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let foreign = app
        .post(MCP)
        .token(&agent)
        .json(body)
        .header("accept", "application/json, text/event-stream")
        .header("origin", "https://evil.example")
        .await;
    assert_eq!(foreign.status().as_u16(), 403, "{}", foreign.text());
}
