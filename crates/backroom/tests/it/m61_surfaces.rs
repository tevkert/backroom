//! List cursors on MCP, the manifest and `/schema`.

use crate::common;
use crate::m61_fixtures as fx;

use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

fn keyless_app() -> Application {
    common::configure_with(fx::panel())
        .with_envs([("APP_KEY", "")])
        .create()
}

fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

/// `{slug}_list` offers `cursor` on a store that can page by keyset; the widget and aggregate
/// tools that share its schema don't.
#[laravel::test(app = app)]
async fn the_list_tool_offers_a_cursor(app: Application) {
    let token = fx::admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let tools = common::mcp_tools(&app, &token_agent).await;
    let list = tool(&tools, "items_list");
    let cursor = &list["inputSchema"]["properties"]["cursor"];
    assert_eq!(cursor["type"], "string", "{list}");
    assert!(
        cursor["description"]
            .as_str()
            .is_some_and(|said| said.contains("`next_cursor`")),
        "{list}"
    );
    for other in tools.iter().filter(|tool| {
        let name = tool["name"].as_str().unwrap();
        name.ends_with("_list_widgets") || name.ends_with("_aggregate")
    }) {
        assert!(other["inputSchema"]["properties"].get("cursor").is_none(), "{other}");
    }
}

/// `tools/call` chains by `next_cursor` through the offset order.
#[laravel::test(app = app)]
async fn the_list_tool_chains_by_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let whole = fx::whole(&app, &token, "items", "count=false&sort=-rank").await;
    let mut ids = Vec::new();
    let mut pages = Vec::new();
    let mut arguments = json!({ "sort": "-rank", "per_page": 5, "count": false });
    loop {
        let reply = common::mcp_call(&app, &token_agent, "items_list", arguments.clone()).await;
        ids.extend(fx::ids(&reply));
        pages.push(reply["page"].as_u64().expect("a page"));
        match reply.get("next_cursor").and_then(Value::as_str) {
            Some(cursor) => arguments["cursor"] = json!(cursor),
            None => break,
        }
    }
    assert_eq!(ids, whole);
    assert_eq!(pages, [1, 2, 3]);
}

/// A cursor of any other type, `null` included, is refused on `cursor`; so is a `page` beside a
/// cursor, whatever it holds.
#[laravel::test(app = app)]
async fn the_list_tool_reads_cursors_strictly(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let first = common::mcp_call(
        &app,
        &token_agent,
        "items_list",
        json!({ "per_page": 2, "count": false }),
    )
    .await;
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    for bad in [
        Value::Null,
        json!(3),
        json!(true),
        json!([cursor]),
        json!({ "c": cursor }),
    ] {
        let reply = common::mcp_call(
            &app,
            &token_agent,
            "items_list",
            json!({ "per_page": 2, "cursor": bad }),
        )
        .await;
        assert_eq!(reply["error"]["code"], "validation_failed", "{bad}: {reply}");
        assert!(reply["error"]["fields"]["cursor"].is_array(), "{bad}: {reply}");
    }
    for page in [json!(1), json!(0), json!("abc"), json!(-1), json!(2.5)] {
        let reply = common::mcp_call(
            &app,
            &token_agent,
            "items_list",
            json!({ "per_page": 2, "page": page, "cursor": cursor }),
        )
        .await;
        assert_eq!(reply["error"]["code"], "validation_failed", "{page}: {reply}");
        assert_eq!(
            common::english(&reply["error"]["fields"]["cursor"][0]),
            fx::WITH_PAGE,
            "{page}: {reply}"
        );
    }
    let next = common::mcp_call(
        &app,
        &token_agent,
        "items_list",
        json!({ "per_page": 2, "cursor": cursor }),
    )
    .await;
    assert_eq!(next["page"], 2, "{next}");
}

/// The manifest hints at cursor paging on a large table, and `/schema` documents `cursor`.
#[laravel::test(app = app)]
async fn the_manifest_hints_at_cursor_paging(app: Application) {
    let token = fx::admin(&app).await;
    let schema = fx::get(&app, &token, "/schema").await;
    let paging = |slug: &str| {
        schema["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|res| res["slug"] == slug)
            .unwrap_or_else(|| panic!("no {slug}"))
            .get("paging")
            .cloned()
    };
    assert_eq!(paging("big_items"), Some(json!("cursor")));
    assert_eq!(paging("items"), None);
    assert!(
        schema["conventions"]["list"]["cursor"]
            .as_str()
            .unwrap()
            .contains("next_cursor")
    );
}

/// Without an application key: no hint, no `cursor` argument, no `next_cursor`.
#[laravel::test(app = keyless_app)]
async fn without_an_app_key_nothing_offers_a_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let token_agent = common::agent_of(&app, &token).await;
    let schema = fx::get(&app, &token, "/schema").await;
    let big = schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "big_items")
        .expect("big_items");
    assert!(big.get("paging").is_none(), "{big}");
    let tools = common::mcp_tools(&app, &token_agent).await;
    assert!(
        tool(&tools, "items_list")["inputSchema"]["properties"]
            .get("cursor")
            .is_none()
    );
    let reply = common::mcp_call(&app, &token_agent, "items_list", json!({ "per_page": 2 })).await;
    assert_eq!(reply["has_more"], true, "{reply}");
    assert!(reply.get("next_cursor").is_none(), "{reply}");
}

#[laravel::test(app=app)]
async fn openapi_offers_continuation_with_and_without_the_hint(app: Application) {
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc: Value = serde_json::from_str(run.output()).unwrap();
    for slug in ["items", "big_items"] {
        let get = &doc["paths"][format!("/resources/{slug}")]["get"];
        assert!(
            get["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "cursor")
        );
        assert_eq!(get["x-backroom-exclusive"][0], json!(["page", "cursor"]));
    }
}
