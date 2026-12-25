//! A tool refuses a top-level argument its listed input schema doesn't name, instead of ignoring
//! it; a write's data is still checked field by field, as over HTTP.

use crate::common;

use crate::common::{article, token};
use backroom::ActorKind;
use laravel::testing::prelude::*;

const MCP: &str = "/api/admin/mcp";

async fn rpc(app: &Application, raw: &str, method: &str, params: serde_json::Value) -> serde_json::Value {
    let response = app
        .post(MCP)
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()
}

async fn call(app: &Application, raw: &str, tool: &str, arguments: serde_json::Value) -> serde_json::Value {
    rpc(app, raw, "tools/call", json!({ "name": tool, "arguments": arguments })).await["result"].clone()
}

/// Every tool `raw` may use, by name, with its input schema.
async fn listed(app: &Application, raw: &str) -> Vec<(String, serde_json::Value)> {
    rpc(app, raw, "tools/list", json!({})).await["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| {
            (
                tool["name"].as_str().expect("a name").to_owned(),
                tool["inputSchema"].clone(),
            )
        })
        .collect()
}

#[laravel::test(app = common::create)]
async fn every_listed_tool_refuses_an_argument_its_schema_doesnt_name(app: Application) {
    article(&app, "Draft", "draft").await;
    for raw in [
        token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await,
        token(&app, "agent:helper", ActorKind::Agent, &["admin"]).await,
    ] {
        let tools = listed(&app, &raw).await;
        assert!(tools.len() > 10, "{tools:?}");
        let mut unchecked = Vec::new();
        for (name, schema) in &tools {
            // A write's other arguments are the record's data, checked field by field.
            if name.ends_with("_create") || name.ends_with("_update") {
                continue;
            }
            assert_eq!(schema["additionalProperties"], false, "{name}: {schema}");
            assert!(schema["properties"].get("zz_unknown").is_none(), "{name}");
            let result = call(&app, &raw, name, json!({ "zz_unknown": true })).await;
            let refused = result["isError"] == true
                && result["structuredContent"]["error"]["code"] == "validation_failed"
                && result["structuredContent"]["error"]["fields"]
                    .get("zz_unknown")
                    .is_some();
            if !refused {
                unchecked.push(format!("{name}: {result}"));
            }
        }
        assert!(
            unchecked.is_empty(),
            "these ignored an unknown argument:\n{}",
            unchecked.join("\n")
        );
    }
}

// --- what the check doesn't change -----------------------------------------------------------------

/// Orders in trash, for actors with and without trash access. `counted` may list and get; every
/// other operation it might be asked about counts in `DECIDED`.
#[laravel::model::model(table = "m13_orders")]
#[derive(backroom::prelude::Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
    pub deleted_at: Option<laravel::time::Timestamp>,
}

static DECIDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[backroom::resource]
impl backroom::prelude::ModelResource for Order {
    fn options(o: &mut backroom::prelude::Options<Self>) {
        o.slug("arg_orders");
    }

    fn fields(f: &mut backroom::prelude::Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> backroom::prelude::Policy<Self> {
        use backroom::prelude::*;
        Policy::admins()
            .allow(["reader"], Ops::READ)
            .allow(["counted"], Ops::LIST | Ops::GET)
            .scope_with(
                ["counted"],
                Ops::WRITE | Ops::EXPORT | Ops::ACTIONS | Ops::RESTORE | Ops::FORCE_DELETE,
                |_| {
                    DECIDED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Some(field(Order::status).eq("pending"))
                },
            )
    }
}

async fn shelves(_: &backroom::context::AdminContext) -> backroom::Result<Vec<backroom::prelude::Choice>> {
    Ok(vec![backroom::prelude::Choice::new("top", "Top shelf")])
}

/// A page's own action with options for its input: the page gets an action tool and an options
/// tool.
#[backroom::action(standalone, read_only, roles("admin", "reader"), options(shelf = shelves))]
pub async fn refill(#[input] shelf: String) -> backroom::Result<backroom::prelude::ActionResponse> {
    Ok(backroom::prelude::ActionResponse::message(format!("Refilled {shelf}.")))
}

fn orders_app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .page(backroom::prelude::Page::new("stockroom", "Stockroom").standalone_action(refill)),
    )
    .create()
}

/// An order (in trash when `trashed`), by id.
async fn order(app: &Application, admin: &str, number: &str, trashed: bool) -> String {
    let created = app
        .post("/api/admin/v2/resources/arg_orders")
        .token(admin)
        .json(json!({ "number": number, "status": "pending" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].to_string();
    if trashed {
        app.delete(format!("/api/admin/v2/resources/arg_orders/records/{id}"))
            .token(admin)
            .await
            .assert_status(204);
    }
    id
}

fn refusal(result: &serde_json::Value) -> (String, String) {
    assert_eq!(result["isError"], true, "{result}");
    let error = &result["structuredContent"]["error"];
    (
        error["code"].as_str().unwrap_or_default().to_owned(),
        error["message"].as_str().unwrap_or_default().to_owned(),
    )
}

/// `trashed` is one of a list's and a get's arguments, whoever calls: an actor who may not see
/// the trash is refused as on HTTP (`403`), and a resource that keeps no trash says so, over MCP
/// and in process alike. A misspelled argument is still unknown.
#[laravel::test(app = orders_app)]
async fn trashed_without_trash_access_is_refused_as_before(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let gone = order(&app, &admin, "T-1", true).await;
    let reader = token(&app, "agent:reader", ActorKind::Agent, &["reader"]).await;
    let see_deleted = ("forbidden".to_owned(), "You can't see deleted records.".to_owned());
    let listed = call(&app, &reader, "arg_orders_list", json!({ "trashed": "only" })).await;
    assert_eq!(refusal(&listed), see_deleted);
    let got = call(
        &app,
        &reader,
        "arg_orders_get",
        json!({ "id": gone, "trashed": "with" }),
    )
    .await;
    assert_eq!(refusal(&got), see_deleted);
    let no_trash = call(&app, &admin_agent, "articles_list", json!({ "trashed": "only" })).await;
    assert_eq!(refusal(&no_trash).1, "This resource doesn't keep deleted records.");
    let misspelled = call(&app, &reader, "arg_orders_list", json!({ "filter": {} })).await;
    assert_eq!(refusal(&misspelled).0, "validation_failed");
    let said = misspelled["structuredContent"]["error"]["fields"]["filter"].to_string();
    assert!(said.contains("Unknown argument."), "{misspelled}");

    let in_process = app
        .scope(async move || {
            let rt = backroom::panel().await.expect("panel runtime");
            let ctx = rt.context(
                backroom::Actor::agent("agent:reader").roles(["reader"]),
                backroom::Surface::Api,
                "t",
            );
            let args = json!({ "id": gone, "trashed": "with" });
            let serde_json::Value::Object(args) = args else {
                unreachable!()
            };
            Ok::<_, backroom::BackroomError>(
                backroom::tools::Toolset::new(&rt, &ctx)
                    .call("arg_orders_get", args)
                    .await
                    .map(|_| ()),
            )
        })
        .await
        .expect("scope");
    assert!(
        matches!(&in_process, Err(backroom::BackroomError::Forbidden(message)) if *message == see_deleted.1),
        "{in_process:?}"
    );
}

/// Checking a call's arguments reads no other tool: a get decides only its own operation, so a
/// policy rule for another one isn't consulted (with a database-backed policy, each would be a
/// query, and an error in one would fail an unrelated call).
#[laravel::test(app = orders_app)]
async fn a_get_decides_no_other_operation(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = order(&app, &admin, "G-1", false).await;
    let counted = token(&app, "agent:counted", ActorKind::Agent, &["counted"]).await;
    let before = DECIDED.load(std::sync::atomic::Ordering::SeqCst);
    let got = call(
        &app,
        &counted,
        "arg_orders_get",
        json!({ "id": id, "fields": ["number"] }),
    )
    .await;
    assert_eq!(got["isError"], false, "{got}");
    assert_eq!(got["structuredContent"]["data"]["number"], "G-1", "{got}");
    assert_eq!(
        DECIDED.load(std::sync::atomic::Ordering::SeqCst),
        before,
        "a get decided another operation"
    );
}

/// Every argument a listed schema names is one the call takes: each listed tool's property names,
/// compared with the set its call checks (no call: a value check or an authorization could answer
/// first), for each kind of actor, on the shared panel with a page action that has options (the demo's test covers the other kinds).
#[laravel::test(app = orders_app)]
async fn a_listed_schema_names_only_its_arguments(app: Application) {
    article(&app, "Draft", "draft").await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    order(&app, &admin, "L-1", true).await;
    let mut checked = std::collections::BTreeSet::new();
    // A person's own tools too: the panel's one widget is for people only.
    let mut lists = vec![
        common::person_tools(&app, "user:1", &["admin"])
            .await
            .into_iter()
            .map(|tool| {
                (
                    tool["name"].as_str().expect("a name").to_owned(),
                    tool["inputSchema"].clone(),
                )
            })
            .collect::<Vec<_>>(),
    ];
    for raw in [
        common::agent_of(&app, &admin).await,
        token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await,
        token(&app, "agent:reader", ActorKind::Agent, &["reader"]).await,
    ] {
        lists.push(listed(&app, &raw).await);
    }
    for tools in lists {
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
        let mut wrong = Vec::new();
        for ((name, schema), set) in tools.iter().zip(sets) {
            let Some(set) = set else {
                assert!(
                    name.ends_with("_create")
                        || name.ends_with("_update")
                        || ["whoami", "audit_list", "notify"].contains(&name.as_str()),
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
            checked.insert(name.clone());
        }
        assert!(
            wrong.is_empty(),
            "listed, but the call refuses them as unknown:\n{}",
            wrong.join("\n")
        );
    }
    for name in [
        "page_stockroom_action_refill",
        "page_stockroom_action_refill_options",
        "arg_orders_list",
        "arg_orders_get",
        "articles_delete",
        "search",
        "approvals_list",
        "approvals_get",
        "widgets",
    ] {
        assert!(checked.contains(name), "{name} wasn't listed: {checked:?}");
    }
}
