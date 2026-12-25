//! The demo's MCP tool names, after the registry took over naming and finding them: every listed
//! tool dispatches to a tool (never "unknown"), unknown names stay unknown, and the tool names
//! the page manifest and `inspect` hand out are tools the agent can call.

use std::collections::BTreeSet;

use app::models::User;
use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A token for the seeded admin's own agent: MCP takes agents only.
async fn admin(app: &Application) -> String {
    let id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    app.scope(async move || {
        backroom::panel()
            .await?
            .mint(Token::delegated(id, "helper").role("admin"))
            .await
    })
    .await
    .expect("token minted")
    .secret
    .expose()
    .to_owned()
}

async fn rpc(app: &Application, raw: &str, method: &str, params: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()
}

async fn tool_names(app: &Application, raw: &str) -> BTreeSet<String> {
    rpc(app, raw, "tools/list", json!({})).await["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name").to_owned())
        .collect()
}

/// The error code of a `tools/call` result, if it failed.
async fn call_error(app: &Application, raw: &str, name: &str, arguments: Value) -> Option<String> {
    let reply = rpc(app, raw, "tools/call", json!({ "name": name, "arguments": arguments })).await;
    let result = &reply["result"];
    (result["isError"] == true).then(|| {
        result["structuredContent"]["error"]["code"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: an error envelope: {reply}"))
            .to_owned()
    })
}

/// Every tool the admin is offered is one the call finds: an argument no tool takes is refused by
/// the tool itself (`422`), never answered as an unknown tool (`404`).
#[laravel::test(app = crate::common::create)]
async fn every_listed_tool_dispatches(app: Application) {
    let admin = admin(&app).await;
    let names = tool_names(&app, &admin).await;
    assert!(names.len() > 100, "{names:?}");
    let mut unknown = Vec::new();
    for name in &names {
        let code = call_error(&app, &admin, name, json!({ "m45_no_such_argument": true })).await;
        if code.as_deref() == Some("not_found") {
            unknown.push(name.clone());
        }
    }
    assert!(unknown.is_empty(), "listed but answered as unknown: {unknown:?}");
}

#[laravel::test(app = crate::common::create)]
async fn unknown_names_stay_unknown(app: Application) {
    let admin = admin(&app).await;
    for name in [
        "nope",
        "orders_nope",
        "page_nope_action_check_links",
        "orders_action_nope",
    ] {
        assert_eq!(
            call_error(&app, &admin, name, json!({})).await.as_deref(),
            Some("not_found"),
            "{name}"
        );
    }
}

/// The action tools `pages_list` and `pages_get` name, a page's own and its header's, are tools
/// in the admin's list.
#[laravel::test(app = crate::common::create)]
async fn the_page_manifest_names_listed_tools(app: Application) {
    let admin = admin(&app).await;
    let names = tool_names(&app, &admin).await;
    let reply = rpc(
        &app,
        &admin,
        "tools/call",
        json!({ "name": "pages_list", "arguments": {} }),
    )
    .await;
    let pages = reply["result"]["structuredContent"]["pages"]
        .as_array()
        .unwrap_or_else(|| panic!("pages: {reply}"))
        .clone();
    let mut named = 0;
    for page in &pages {
        for tool in page["actions"].as_array().into_iter().flatten() {
            let tool = tool.as_str().expect("a tool name");
            assert!(names.contains(tool), "pages_list names `{tool}`, which isn't listed");
            named += 1;
        }
        let id = page["id"].as_str().expect("a page id");
        let reply = rpc(
            &app,
            &admin,
            "tools/call",
            json!({ "name": "pages_get", "arguments": { "id": id } }),
        )
        .await;
        for action in reply["result"]["structuredContent"]["actions"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let tool = action["tool"].as_str().expect("a tool name");
            assert!(
                names.contains(tool),
                "pages_get `{id}` names `{tool}`, which isn't listed"
            );
            named += 1;
        }
    }
    assert!(named > 0, "no page names an action: {pages:?}");
}

/// `inspect` of a page's actions names the tool each one is called by.
#[laravel::test(app = crate::common::create)]
async fn inspect_names_the_page_action_tools(app: Application) {
    let admin = admin(&app).await;
    let names = tool_names(&app, &admin).await;
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let actor = backroom::inspect::parse_actor("human:admin").expect("actor");
    let report = app
        .scope(async move || backroom::inspect::inspect(&runtime, "page.operations", actor).await)
        .await
        .expect("a report");
    let actions = report["page_actions"].as_object().expect("page actions");
    assert!(!actions.is_empty());
    for (action, entry) in actions {
        let tool = entry["tool"].as_str().unwrap_or_else(|| panic!("{action}: {entry}"));
        assert!(names.contains(tool), "inspect names `{tool}` for `{action}`");
    }
}
