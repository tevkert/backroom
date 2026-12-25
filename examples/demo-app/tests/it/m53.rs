//! Every tool the demo lists refuses a top-level argument its listed schema doesn't name, for each
//! kind of actor: the panel's resources, its pages and their actions, and the built-in tools. A
//! create or an update is left out: its other arguments are the record's data, which the write
//! checks field by field.

use app::models::User;
use backroom::ActorKind;
use backroom::security::tokens::{self, MintRequest};
use backroom_test_support::person_tools;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn token(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) -> String {
    let request = MintRequest::new(format!("{actor_id} arguments"), kind).roles(roles.iter().copied());
    // `agent:<owner>/<label>` is someone's own agent.
    let request = match actor_id.strip_prefix("agent:").and_then(|id| id.split_once('/')) {
        Some((owner, label)) => request.on_behalf_of(owner).label(label),
        None => request.actor_id(actor_id),
    };
    app.scope(async move || tokens::mint_trusted("test", request).await)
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

#[laravel::test(app = crate::common::create)]
async fn every_listed_tool_refuses_an_unknown_argument(app: Application) {
    let admin = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin");
    let actors = [
        token(
            &app,
            &format!("agent:user:{}/helper", admin.id),
            ActorKind::Agent,
            &["admin"],
        )
        .await,
        token(&app, "agent:moderator-agent", ActorKind::Agent, &["moderator"]).await,
        token(&app, "service:ops-dashboard", ActorKind::Service, &["ops"]).await,
    ];
    let mut checked = 0;
    let mut relations = 0;
    let mut ignored = Vec::new();
    for raw in &actors {
        let listed = rpc(&app, raw, "tools/list", json!({})).await;
        for tool in listed["result"]["tools"].as_array().expect("tools") {
            let name = tool["name"].as_str().expect("a name");
            if name.ends_with("_create") || name.ends_with("_update") {
                continue;
            }
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
            let mut arguments = json!({ "zz_unknown": true });
            // A relation built-in names its relation and record, and is authorized for them,
            // before it reads its other arguments.
            // (A resource with no record to name is left out.)
            if let Some(slug) = name.strip_suffix("_attach").or_else(|| name.strip_suffix("_detach")) {
                let Some(id) = first_id(&app, raw, slug).await else {
                    continue;
                };
                arguments["relation"] = tool["inputSchema"]["properties"]["relation"]["enum"][0].clone();
                arguments["id"] = id;
                relations += 1;
            }
            let result =
                rpc(&app, raw, "tools/call", json!({ "name": name, "arguments": arguments })).await["result"].clone();
            checked += 1;
            let error = &result["structuredContent"]["error"];
            if !(result["isError"] == true
                && error["code"] == "validation_failed"
                && error["fields"].get("zz_unknown").is_some())
            {
                ignored.push(format!("{name}: {result}"));
            }
        }
    }
    assert!(checked > 60, "{checked} tools checked");
    assert!(relations > 0, "no relation built-in checked");
    assert!(
        ignored.is_empty(),
        "these ignored an unknown argument:\n{}",
        ignored.join("\n")
    );
}

/// The key of the first record `slug` lists for `raw`, if it lists one.
async fn first_id(app: &Application, raw: &str, slug: &str) -> Option<Value> {
    let listed = rpc(
        app,
        raw,
        "tools/call",
        json!({ "name": format!("{slug}_list"), "arguments": { "per_page": 1 } }),
    )
    .await;
    let id = listed["result"]["structuredContent"]["data"][0]["id"].clone();
    (!id.is_null()).then_some(id)
}

/// What kind of tool `name` is, by the names the panel gives its tools.
fn kind(name: &str) -> &str {
    const BUILTIN: [&str; 16] = [
        "pages_list",
        "pages_get",
        "pages_update",
        "uploads_create",
        "approvals_list",
        "approvals_get",
        "approvals_withdraw",
        "search",
        "metrics",
        "widgets",
        "audit_list",
        "whoami",
        "runs_get",
        "runs_list",
        "runs_cancel",
        "notify",
    ];
    if BUILTIN.contains(&name) {
        return name;
    }
    if name.starts_with("page_") && name.contains("_action_") {
        return if name.ends_with("_options") {
            "page options"
        } else {
            "page action"
        };
    }
    if name.contains("_action_") {
        return "action";
    }
    // A resource's built-in actions are named after the action.
    for suffix in ["restore", "force_delete", "import", "import_check"] {
        if name.ends_with(&format!("_{suffix}")) {
            return "built-in action";
        }
    }
    for suffix in [
        "list_widgets",
        "aggregate",
        "attach",
        "detach",
        "duplicate",
        "reorder",
        "prefill",
        "related",
        "options",
        "widgets",
        "file",
        "delete",
        "tab",
        "get",
        "list",
        "create",
        "update",
    ] {
        if name.ends_with(&format!("_{suffix}")) {
            return if suffix == "widgets" { "record widgets" } else { suffix };
        }
    }
    "unknown"
}

/// Each listed tool's schema names only arguments its call takes: the property names, compared
/// with the set the call checks, for every kind of actor and every kind of tool the demo has.
/// (Calling with the listed arguments proves less: a value check or an authorization can answer
/// first.)
#[laravel::test(app = crate::common::create)]
async fn every_listed_schema_names_only_arguments_its_call_takes(app: Application) {
    let admin = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin");
    let actors = [
        token(
            &app,
            &format!("agent:user:{}/helper", admin.id),
            ActorKind::Agent,
            &["admin"],
        )
        .await,
        token(&app, "agent:moderator-agent", ActorKind::Agent, &["moderator"]).await,
        token(&app, "service:ops-dashboard", ActorKind::Service, &["ops"]).await,
    ];
    let mut lists = Vec::new();
    for raw in &actors {
        let listed = rpc(&app, raw, "tools/list", json!({})).await;
        lists.push(listed["result"]["tools"].as_array().expect("tools").clone());
    }
    // A person's tools in process hold the ones no agent has (the audit log, a product's copy).
    lists.push(person_tools(&app, &format!("user:{}", admin.id), &["admin"]).await);
    let mut kinds = std::collections::BTreeSet::new();
    let mut wrong = Vec::new();
    for listed in &lists {
        let tools: Vec<(String, Value)> = listed
            .iter()
            .map(|tool| {
                (
                    tool["name"].as_str().expect("a name").to_owned(),
                    tool["inputSchema"].clone(),
                )
            })
            .collect();
        let names: Vec<String> = tools.iter().map(|(name, _)| name.clone()).collect();
        let sets = app
            .scope(async move || {
                let rt = backroom::panel().await?;
                Ok::<_, backroom::BackroomError>(
                    names
                        .iter()
                        .map(|name| backroom::__wire::protocol::tool_arguments(&rt, name))
                        .collect::<Vec<_>>(),
                )
            })
            .await
            .expect("the panel");
        for ((name, schema), set) in tools.iter().zip(sets) {
            let kind = kind(name);
            kinds.insert(kind.to_owned());
            let Some(set) = set else {
                assert!(
                    ["create", "update", "whoami", "audit_list", "notify"].contains(&kind),
                    "{name} has no argument set"
                );
                continue;
            };
            for key in schema["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, _)| key)
            {
                if !set.contains(&key.as_str()) {
                    wrong.push(format!("{name}: {key}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "listed, but the call refuses them as unknown:\n{}",
        wrong.join("\n")
    );
    // Every kind of tool the panel makes, but a page action's options (the shared panel's test
    // has one).
    for kind in [
        "list",
        "get",
        "create",
        "update",
        "delete",
        "duplicate",
        "reorder",
        "action",
        "built-in action",
        "options",
        "prefill",
        "related",
        "tab",
        "record widgets",
        "list_widgets",
        "aggregate",
        "file",
        "attach",
        "detach",
        "page action",
        "pages_list",
        "pages_get",
        "pages_update",
        "uploads_create",
        "approvals_list",
        "approvals_get",
        "approvals_withdraw",
        "search",
        "metrics",
        "widgets",
        "audit_list",
        "whoami",
        "runs_get",
        "runs_list",
        "runs_cancel",
        "notify",
    ] {
        assert!(kinds.contains(kind), "no {kind} tool was listed: {kinds:?}");
    }
    assert!(!kinds.contains("unknown"), "{kinds:?}");
}
