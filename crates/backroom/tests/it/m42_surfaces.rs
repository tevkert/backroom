//! The list shape on every surface: the manifest, the home link, MCP and Rust callers.

use crate::m42_fixtures::{self as fx};

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn resource(schema: &Value, slug: &str) -> Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .cloned()
        .unwrap_or_else(|| panic!("{slug} in {schema}"))
}

async fn list_tool(app: &Application, token: &str, name: &str) -> Value {
    crate::common::mcp_tools(app, token)
        .await
        .into_iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("{name}"))
}

#[laravel::test(app = fx::app)]
async fn each_reader_is_offered_the_groups_they_can_read(app: Application) {
    let dated = |field: &str| json!({ "field": field, "units": ["day", "week", "month"] });
    let plain = |field: &str| json!({ "field": field, "units": [] });
    let shared = vec![
        plain("status"),
        plain("paid"),
        plain("customer_id"),
        dated("placed_on"),
        dated("placed_at"),
    ];
    let mut admins = shared.clone();
    admins.push(dated("placed_local"));
    let bot = fx::bot(&app).await;
    for (token, expected) in [
        (fx::admin(&app).await, admins),
        (fx::member(&app).await, shared.clone()),
        (bot.clone(), shared),
    ] {
        let purchases = resource(&fx::get(&app, &token, "/schema").await, "purchases");
        assert_eq!(purchases["group_by"], json!(expected));
        assert_eq!(purchases["home"], "?group_by=status");
        // MCP spells the same choices, a date with its unit.
        let spelled: Vec<String> = expected
            .iter()
            .flat_map(|choice| {
                let field = choice["field"].as_str().expect("field").to_owned();
                let units: Vec<String> = choice["units"]
                    .as_array()
                    .expect("units")
                    .iter()
                    .map(|unit| format!("{field}:{}", unit.as_str().expect("unit")))
                    .collect();
                if units.is_empty() { vec![field] } else { units }
            })
            .collect();
        let agent = match token == bot {
            true => token,
            false => crate::common::agent_of(&app, &token).await,
        };
        let tool = list_tool(&app, &agent, "purchases_list").await;
        let properties = &tool["inputSchema"]["properties"];
        assert_eq!(properties["group_by"]["enum"], json!(spelled));
        assert_eq!(properties["summaries"]["type"], "boolean");
    }
    // A list with no groups declared offers none, and no home grouping.
    let admin = fx::admin(&app).await;
    let admin_agent = crate::common::agent_of(&app, &admin).await;
    let amounts = resource(&fx::get(&app, &admin, "/schema").await, "amounts");
    assert!(amounts.get("group_by").is_none(), "{amounts}");
    assert!(
        amounts["home"].as_str().is_none_or(|home| !home.contains("group_by")),
        "{amounts}"
    );
    let tool = list_tool(&app, &admin_agent, "amounts_list").await;
    assert!(tool["inputSchema"]["properties"].get("group_by").is_none(), "{tool}");
}

#[laravel::test(app = fx::app)]
async fn mcp_and_rust_callers_group_like_the_api(app: Application) {
    let buyers = fx::buyers(&app, &["Ann", "Bob"]).await;
    fx::purchases(
        &app,
        vec![
            fx::row("a").set("customer_id", buyers[1]),
            fx::row("b").set("customer_id", buyers[0]).set("status", "paid"),
            fx::row("c"),
            fx::row("d").set("customer_id", buyers[0]),
        ],
    )
    .await;
    let bot = fx::bot(&app).await;
    let rest = fx::get(&app, &bot, "/resources/purchases?group_by=customer_id&sort=title").await;
    let mcp = crate::common::mcp_call(
        &app,
        &bot,
        "purchases_list",
        json!({ "group_by": "customer_id", "sort": "title" }),
    )
    .await;
    assert_eq!(mcp["groups"], rest["groups"], "{mcp}");
    assert_eq!(fx::titles(&mcp), fx::titles(&rest));
    assert_eq!(fx::titles(&rest), ["b", "d", "a", "c"]);
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let page = app
        .scope(async || {
            let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
            let mut request = ListRequest::default();
            request.group_by = Some("customer_id".to_owned());
            request.sort = Some("title".to_owned());
            enforce::list(&runtime, &ctx, "purchases", request).await
        })
        .await
        .expect("listed");
    // The admin also reads `risk`, so their groups carry its sum too.
    let admin = fx::admin(&app).await;
    let theirs = fx::get(&app, &admin, "/resources/purchases?group_by=customer_id&sort=title").await;
    assert!(
        theirs["groups"]["items"][0]["summaries"].get("risk").is_some(),
        "{theirs}"
    );
    assert_eq!(serde_json::to_value(&page.groups).expect("groups"), theirs["groups"]);
}
