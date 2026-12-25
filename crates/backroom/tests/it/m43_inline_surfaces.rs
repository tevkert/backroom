//! The inline field on every surface: `/schema` per actor, MCP's tools, the record route's
//! `fields=`, and replies the wire contract checks.

use crate::common;
use crate::m43_fixtures as fx;

use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    fx::app()
}

fn field(schema: &Value, slug: &str, name: &str) -> Option<Value> {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .and_then(|res| res["fields"].as_array())
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
        .cloned()
}

async fn schema(app: &Application, token: &str) -> Value {
    let response = app.get(format!("{}/schema", fx::API)).token(token).await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    body
}

#[laravel::test(app = app)]
async fn the_manifest_publishes_each_actors_rows_and_abilities(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let lines = field(&schema(&app, &admin).await, "invoices", "lines").expect("lines");
    let hints = &lines["x-admin"];
    assert_eq!(hints["kind"], "inline_related");
    assert_eq!(
        hints["inline"],
        json!({
            "resource": "lines", "key": "id", "foreign_key": "invoice_id", "order_by": "position", "max_items": 50,
            "can_create": true, "can_update": true, "can_delete": true, "reorderable": true,
        })
    );
    let row = &lines["properties"]["rows"]["items"]["properties"];
    assert!(row["secret"].is_object() && row["id"].is_object(), "{lines}");
    assert_eq!(row["code"]["x-admin"]["writable_on_update"], false, "{lines}");
    // The create form has no `id` and no `version`.
    let create = &hints["create_schema"];
    assert!(create["properties"].get("version").is_none(), "{create}");
    assert!(
        create["properties"]["rows"]["items"]["properties"].get("id").is_none(),
        "{create}"
    );
    assert!(hints["update_schema"]["properties"]["version"].is_object());

    // The clerk reads no secret; the remover can't create; the keeper can't delete or reorder.
    let clerk = field(
        &schema(&app, &fx::token(&app, "clerk").await).await,
        "invoices",
        "lines",
    )
    .expect("lines");
    assert!(
        clerk["properties"]["rows"]["items"]["properties"]
            .get("secret")
            .is_none()
    );
    let remover = field(
        &schema(&app, &fx::token(&app, "remover").await).await,
        "invoices",
        "lines",
    )
    .expect("lines");
    assert_eq!(remover["x-admin"]["inline"]["can_create"], false);
    assert_eq!(remover["x-admin"]["inline"]["reorderable"], false);
    let keeper = field(
        &schema(&app, &fx::token(&app, "keeper").await).await,
        "invoices",
        "lines",
    )
    .expect("lines");
    assert_eq!(keeper["x-admin"]["inline"]["can_delete"], false);
    assert_eq!(keeper["x-admin"]["inline"]["reorderable"], false);
    // `can_create` holds although neither the foreign key nor the position is the appender's.
    let appender = field(
        &schema(&app, &fx::token(&app, "appender").await).await,
        "invoices",
        "lines",
    )
    .expect("lines");
    assert_eq!(appender["x-admin"]["inline"]["can_create"], true);
    assert_eq!(appender["x-admin"]["inline"]["can_update"], false);
    assert_eq!(appender["x-admin"]["inline"]["reorderable"], false);
}

#[laravel::test(app = app)]
async fn mcp_tools_take_and_return_the_rows(app: Application) {
    let bot = fx::agent(&app, "admin").await;
    let tools = common::mcp_tools(&app, &bot).await;
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}"))
    };
    let create = tool("invoices_create");
    let lines = &create["inputSchema"]["properties"]["lines"];
    assert!(lines["properties"].get("version").is_none(), "{lines}");
    assert!(
        lines["properties"]["rows"]["items"]["properties"].get("id").is_none(),
        "{lines}"
    );
    assert!(lines.to_string().find("x-admin").is_none(), "{lines}");
    let update = tool("invoices_update");
    let lines = &update["inputSchema"]["properties"]["lines"];
    assert!(lines["properties"]["version"].is_object(), "{lines}");
    assert!(
        lines["properties"]["rows"]["items"]["properties"]["id"].is_object(),
        "{lines}"
    );
    assert!(
        lines["description"]
            .as_str()
            .is_some_and(|text| text.contains("invoices_get")),
        "{lines}"
    );
    assert!(tool("invoices_get")["outputSchema"]["properties"]["inline"].is_object());

    // A create writes rows; `_get` returns them.
    let created = common::mcp_call(
        &app,
        &bot,
        "invoices_create",
        json!({ "title": "Agent", "lines": { "rows": [{ "sku": "m1" }, { "sku": "m2" }] } }),
    )
    .await;
    assert!(created.get("error").is_none(), "{created}");
    let id = created["data"]["id"].as_i64().expect("id");
    let got = common::mcp_call(&app, &bot, "invoices_get", json!({ "id": id })).await;
    assert_eq!(
        got["inline"]["lines"]["rows"].as_array().map(Vec::len),
        Some(2),
        "{got}"
    );

    // An agent without the child's `List` sees no `lines` at all.
    let other = common::token(&app, "agent:m43-none", backroom::prelude::ActorKind::Agent, &["nobody"]).await;
    let none = common::mcp_tools(&app, &other).await;
    assert!(!none.iter().any(|tool| tool.to_string().contains("\"lines\"")));
}

#[laravel::test(app = app)]
async fn update_is_listed_for_an_actor_who_writes_only_the_rows(app: Application) {
    let liner = fx::agent(&app, "liner").await;
    let tools = common::mcp_tools(&app, &liner).await;
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "invoices_update")
        .expect("listed");
    let properties = update["inputSchema"]["properties"].as_object().expect("properties");
    assert!(
        properties.contains_key("lines") && !properties.contains_key("title"),
        "{update}"
    );
}

#[laravel::test(app = app)]
async fn the_record_route_names_inline_fields_in_fields(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, _) = fx::invoice(&app, "Fields", &[("a", 1, 1, Some(1))]).await;
    let only_title = app
        .get(format!("{}/resources/invoices/records/{id}?fields=title", fx::API))
        .token(&admin)
        .await;
    let body: Value = only_title.json();
    assert_eq!(only_title.status(), 200, "{body}");
    assert!(body.get("inline").is_none(), "{body}");
    let named = app
        .get(format!(
            "{}/resources/invoices/records/{id}?fields=title,lines",
            fx::API
        ))
        .token(&admin)
        .await;
    let body: Value = named.json();
    assert_eq!(named.status(), 200, "{body}");
    assert!(body["inline"]["lines"].is_object(), "{body}");
    assert!(body["inline"].get("memos").is_none(), "{body}");
    assert_eq!(body["data"]["title"], "Fields");
}

#[laravel::test(app = app)]
async fn a_writer_of_only_rows_out_of_reach_may_not_update_or_create(app: Application) {
    let blind = fx::token(&app, "blind").await;
    let manifest = schema(&app, &blind).await;
    let invoices = manifest["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "invoices")
        .cloned()
        .expect("invoices");
    assert_eq!(invoices["abilities"]["update"], false, "{}", invoices["abilities"]);
    assert_eq!(invoices["abilities"]["create"], false, "{}", invoices["abilities"]);
    let bot = fx::agent(&app, "blind").await;
    let tools = common::mcp_tools(&app, &bot).await;
    assert!(tools.iter().any(|tool| tool["name"] == "invoices_get"));
    for name in ["invoices_update", "invoices_create"] {
        assert!(!tools.iter().any(|tool| tool["name"] == name), "{name} listed");
    }
}

#[laravel::test(app = app)]
async fn the_hints_name_only_columns_the_actor_reads(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let sheets = field(&schema(&app, &admin).await, "binders", "sheets").expect("sheets");
    assert_eq!(sheets["x-admin"]["inline"]["foreign_key"], "binder_id", "{sheets}");
    assert_eq!(sheets["x-admin"]["inline"]["order_by"], "rank", "{sheets}");
    // A foreign key the admin reads but can't filter on: the locked note can't link through it.
    let memos = field(&schema(&app, &admin).await, "invoices", "memos").expect("memos");
    assert!(memos["x-admin"]["inline"].get("foreign_key").is_none(), "{memos}");
    let clerk = fx::token(&app, "clerk").await;
    let sheets = field(&schema(&app, &clerk).await, "binders", "sheets").expect("sheets");
    let hints = &sheets["x-admin"]["inline"];
    assert!(
        hints.get("foreign_key").is_none() && hints.get("order_by").is_none(),
        "{hints}"
    );
    assert!(!sheets.to_string().contains("binder_id"), "{sheets}");
    assert!(!sheets.to_string().contains("\"rank\""), "{sheets}");
}

#[laravel::test(app = app)]
async fn a_saved_receipt_carries_no_rows(app: Application) {
    let bot = fx::agent(&app, "admin").await;
    let tools = common::mcp_tools(&app, &bot).await;
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "invoices_update")
        .expect("listed");
    let branches = update["outputSchema"]["oneOf"].as_array().expect("branches");
    let receipt = branches
        .iter()
        .find(|branch| branch["properties"]["saved"].is_object())
        .expect("the receipt branch");
    assert!(receipt["properties"].get("inline").is_none(), "{receipt}");
    assert!(
        branches.iter().any(|branch| branch["properties"]["inline"].is_object()),
        "{update}"
    );
}

/// Leaving a row out deletes it for good, which a `standard` agent's owner has to confirm and a
/// save can't wait for: neither the manifest nor the tool offers it.
#[laravel::test(app = app)]
async fn a_standard_agent_is_told_to_keep_every_row(app: Application) {
    let (_, standard) = common::standard_agent(&app, 5, "keeper", &["admin"]).await;
    let lines = field(&schema(&app, &standard).await, "invoices", "lines").expect("lines");
    let hints = &lines["x-admin"]["inline"];
    assert_eq!(hints["can_delete"], false, "{hints}");
    assert!(hints["can_create"] == true && hints["can_update"] == true, "{hints}");
    let tools = common::mcp_tools(&app, &standard).await;
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "invoices_update")
        .expect("update");
    let told = update["inputSchema"]["properties"]["lines"]["description"]
        .as_str()
        .expect("a description");
    assert!(
        told.contains("send every stored row") && !told.contains("omitted rows are deleted"),
        "{told}"
    );
}
