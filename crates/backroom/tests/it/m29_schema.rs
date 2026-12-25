//! The published wire schemas of upload inputs, MCP's view of them, and the
//! migration's columns and indexes.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m29_fixtures::{self as fx, API};

async fn input_schema(app: &Application, token: &str, action: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await;
    schema.assert_ok();
    let resources = schema.json()["resources"].clone();
    let items = resources
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "items")
        .cloned()
        .expect("items");
    items["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|entry| entry["name"] == action)
        .expect("the action")["input_schema"]
        .clone()
}

#[laravel::test(app = fx::app)]
async fn a_single_upload_publishes_its_wire_object(app: Application) {
    let admin = fx::admin(&app).await;
    let schema = input_schema(&app, &admin, "import").await;
    let file = &schema["properties"]["file"];
    assert_eq!(file["type"], "object", "{file}");
    assert_eq!(file["required"], json!(["upload"]), "{file}");
    assert_eq!(file["additionalProperties"], false, "{file}");
    assert_eq!(
        file["properties"]["upload"]["pattern"], "^upl_[A-Za-z0-9_-]{43}$",
        "{file}"
    );
    assert_eq!(file["x-admin"]["kind"], "file", "{file}");
    assert_eq!(file["x-admin"]["target"], "@import.file", "{file}");
    assert_eq!(file["x-admin"]["file"]["max_size"], 1024 * 1024, "{file}");
    assert!(
        file["description"]
            .as_str()
            .unwrap_or_default()
            .contains("@import.file"),
        "{file}"
    );
    assert!(
        schema["required"]
            .as_array()
            .is_some_and(|required| required.contains(&json!("file")))
    );
}

/// Build note: the author's description is the people's `help`; agents read it followed by where
/// the token comes from. A generated description has no `help` (the SPA shows none).
#[laravel::test(app = fx::app)]
async fn an_authored_description_is_help_and_leads_the_agents_text(app: Application) {
    let admin = fx::admin(&app).await;
    let schema = input_schema(&app, &admin, "import_described").await;
    let file = &schema["properties"]["file"];
    assert_eq!(file["x-admin"]["help"], "The supplier's price list.", "{file}");
    let description = file["description"].as_str().unwrap_or_default();
    assert!(
        description.starts_with("The supplier's price list. A token from POST /uploads"),
        "{file}"
    );
    assert!(description.contains("@import_described.file"), "{file}");
    let generated = input_schema(&app, &admin, "import").await;
    assert!(
        generated["properties"]["file"]["x-admin"].get("help").is_none(),
        "{generated}"
    );
}

/// A list's marker sits on its items; the array has the counts.
#[laravel::test(app = fx::app)]
async fn a_list_of_uploads_marks_its_items(app: Application) {
    let admin = fx::admin(&app).await;
    let schema = input_schema(&app, &admin, "attach_docs").await;
    let docs = &schema["properties"]["docs"];
    assert_eq!(docs["type"], "array", "{docs}");
    assert_eq!(docs["minItems"], 1, "{docs}");
    assert_eq!(docs["maxItems"], 3, "{docs}");
    assert!(docs.get("x-admin").is_none(), "{docs}");
    let items = &docs["items"];
    assert_eq!(items["x-admin"]["kind"], "file", "{items}");
    assert_eq!(items["x-admin"]["target"], "@attach_docs.docs", "{items}");
    assert_eq!(items["x-admin"]["file"]["multiple"], true, "{items}");
    assert_eq!(items["x-admin"]["file"]["max_files"], 3, "{items}");
}

#[laravel::test(app = fx::app)]
async fn mcp_sees_the_wire_object_without_hints(app: Application) {
    let clerk = fx::clerk(&app).await;
    let tools = common::mcp_tools(&app, &clerk).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"].as_str().is_some_and(|name| name.ends_with("import")))
        .unwrap_or_else(|| {
            panic!(
                "the import tool: {:?}",
                tools.iter().map(|tool| tool["name"].clone()).collect::<Vec<_>>()
            )
        });
    let file = &tool["inputSchema"]["properties"]["input"]["properties"]["file"];
    assert_eq!(file["required"], json!(["upload"]), "{tool}");
    assert!(file.get("x-admin").is_none(), "{file}");
    // Review (B m3): the description names both arguments of `uploads_create`.
    assert!(
        file["description"]
            .as_str()
            .unwrap_or_default()
            .contains(r#"(MCP: uploads_create) with resource "items" and field "@import.file""#),
        "{file}"
    );
    let input = |tools: &[Value], name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == format!("items_action_{name}"))
            .map(|tool| tool["inputSchema"]["properties"]["input"].clone())
            .unwrap_or_else(|| panic!("items_action_{name}"))
    };
    let docs = input(&tools, "attach_docs")["properties"]["docs"]["description"].clone();
    assert!(
        docs.as_str()
            .unwrap_or_default()
            .contains(r#"with resource "items" and field "@attach_docs.docs""#),
        "{docs}"
    );
    let admin = fx::admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let admin_tools = common::mcp_tools(&app, &admin_agent).await;
    let described = input(&admin_tools, "import_described")["properties"]["file"]["description"].clone();
    assert!(
        described.as_str().unwrap_or_default().starts_with(
            r#"The supplier's price list. A token from POST /uploads (MCP: uploads_create) with resource "items""#
        ),
        "{described}"
    );
    let uploads = tools
        .iter()
        .find(|tool| tool["name"] == "uploads_create")
        .expect("uploads_create");
    assert!(uploads.to_string().contains("@action.input"), "{uploads}");
}

#[laravel::test(app = fx::app)]
async fn the_migration_adds_purpose_and_the_artifacts_table(app: Application) {
    assert!(common::has_table(&app, "backroom_artifacts").await);
    // Each index with its columns, in order (review A m-5: the sweeper's `attached` rows lead with
    // `purpose`; `backroom:prune` deletes expired artifacts of every panel by `expires_at`).
    let columns = async |table: &str, name: &str| {
        common::indexes(&app, table)
            .await
            .into_iter()
            .find(|index| index.name == name)
            .map(|index| index.columns)
            .unwrap_or_else(|| panic!("{table} has {name}"))
    };
    assert_eq!(
        columns("backroom_uploads", "idx_backroom_uploads_purpose").await,
        ["record_key", "purpose", "status"]
    );
    assert_eq!(
        columns("backroom_uploads", "idx_backroom_uploads_inputs_due").await,
        ["purpose", "status", "purge_after"]
    );
    assert_eq!(
        columns("backroom_uploads", "idx_backroom_uploads_artifacts_due").await,
        ["purpose", "status", "deadline"]
    );
    assert_eq!(
        columns("backroom_artifacts", "idx_backroom_artifacts_expires").await,
        ["expires_at"]
    );
    // A row written without `purpose` (an older process) is a field upload.
    crate::m17_files_fixtures::execute(
        &app,
        "INSERT INTO backroom_uploads (id, token_hash, actor_kind, actor_id, resource, target, disk, destination, \
         object_key, parent, object_hash, client_name, content_type, size, status, tombstone, claim, created_at, \
         deadline) VALUES ('old-1', 'token-old', 'human', 'user:1', 'products', 'image', 'local', 'd', \
         'backroom/a.png', 'backroom', 'hash-old', 'a.png', 'image/png', 1, 'ready', false, 0, \
         '2026-12-05 10:00:00', '2026-12-06 10:00:00')"
            .to_owned(),
    )
    .await;
    assert_eq!(fx::rows(&app, "field").await.len(), 1);
}
