//! The kernel side of markdown: a `.markdown()` field
//! and a `backroom::Markdown` action input on every agent surface, and the presence toggle, which
//! is presentation only. The renderer's safety is the SPA's.

use crate::common;

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// A post: a Markdown body, a plain summary, and two presence toggles.
#[model(table = "md_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub summary: Option<String>,
    pub featured_since: Option<Timestamp>,
    pub verified_on: Option<Date>,
}

#[backroom::resource]
impl ModelResource for Post {
    fn fields(f: &mut Fields<Self>) {
        f.field(Post::id);
        f.field(Post::title);
        f.field(Post::body)
            .markdown()
            .help("The article.")
            .rules(rules![max_length(2000)]);
        f.field(Post::summary);
        f.field(Post::featured_since).label("Featured").toggle();
        f.field(Post::verified_on).label("Verified").toggle();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![reply]
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ReplyInput {
    /// The reply.
    pub body: Markdown,
}

/// Replies to the post.
#[backroom::action(read_only, roles("admin"))]
async fn reply(_post: One<Post>, input: ReplyInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Replied: {}", &*input.body)))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m19a-markdown")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .and_then(|items| items.iter().find(|item| item[key] == value))
        .unwrap_or_else(|| panic!("{key} = {value} in {list}"))
}

async fn posts(app: &Application, token: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    find(&schema["resources"], "slug", "posts").clone()
}

fn field<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == name))
        .unwrap_or_else(|| panic!("field {name}"))
}

/// `.markdown()` is a text field displayed as Markdown, "Markdown." in its description on
/// `/schema` and MCP; `x-admin.help` keeps the author's text alone.
#[laravel::test(app = app)]
async fn a_markdown_field_is_text_documented_as_markdown(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let resource = posts(&app, &admin).await;
    let body = field(&resource, "body");
    assert_eq!(body["x-admin"]["kind"], "text");
    assert_eq!(body["x-admin"]["display"], json!({ "type": "markdown" }));
    assert_eq!(body["x-admin"]["help"], "The article.");
    assert_eq!(body["description"], "The article. Markdown.", "{body}");
    assert_eq!(body["maxLength"], 2000);
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    for name in ["posts_create", "posts_update"] {
        let tool = find(&Value::Array(tools.clone()), "name", name).clone();
        let description = tool["inputSchema"]["properties"]["body"]["description"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(description.contains("Markdown."), "{name}: {description}");
    }
}

/// MCP and the bearer API read and write the source text, unchanged.
#[laravel::test(app = app)]
async fn agents_read_and_write_the_markdown_source(app: Application) {
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let source = "# Title\n\n**bold** <script>alert(1)</script> [x](javascript:alert(1))";
    let created = common::mcp_call(&app, &bot, "posts_create", json!({ "title": "One", "body": source })).await;
    let id = created["data"]["id"].clone();
    assert_eq!(created["data"]["body"], source, "{created}");
    let read = common::mcp_call(&app, &bot, "posts_get", json!({ "id": id })).await;
    assert_eq!(read["data"]["body"], source, "{read}");
    let api = app
        .get(format!("{API}/resources/posts/records/{id}"))
        .token(&bot)
        .await
        .json();
    assert_eq!(api["data"]["body"], source);
    // The field's rules apply to the source.
    let long = "x".repeat(2001);
    let refused = common::mcp_call(&app, &bot, "posts_update", json!({ "id": id, "body": long })).await;
    assert_eq!(refused["error"]["code"], "validation_failed", "{refused}");
}

/// A `backroom::Markdown` action input is `kind: "markdown"` in `/schema` and a plain
/// string documented as Markdown in MCP.
#[laravel::test(app = app)]
async fn a_markdown_action_input_is_a_string_documented_as_markdown(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let resource = posts(&app, &admin).await;
    let action = find(&resource["actions"], "name", "reply");
    let body = &action["input_schema"]["properties"]["body"];
    assert_eq!(body["type"], "string", "{body}");
    assert_eq!(body["x-admin"]["kind"], "markdown", "{body}");
    assert_eq!(body["description"], "The reply. Markdown.", "{body}");
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = find(&Value::Array(tools), "name", "posts_action_reply").clone();
    let text = tool["inputSchema"].to_string();
    assert!(!text.contains("x-admin"), "agents see a plain string: {text}");
    assert!(text.contains("The reply. Markdown."), "{text}");
}

/// A toggle is the plain stamp to the kernel (same accepts and refusals), `x-admin.toggle`
/// for the SPA, and the toggle sentence in the API and MCP write schemas only.
#[laravel::test(app = app)]
async fn a_toggle_is_the_plain_stamp_with_a_sentence_for_agents(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let resource = posts(&app, &admin).await;
    let featured = field(&resource, "featured_since");
    assert_eq!(featured["x-admin"]["toggle"], true);
    assert_eq!(featured["x-admin"]["kind"], "timestamp");
    let sentence = "Set it to a date to switch it on, and null to switch it off.";
    assert!(
        !featured["description"].as_str().unwrap_or_default().contains(sentence),
        "not in the read schema: {featured}"
    );
    let update = featured["x-admin"]["update_schema"]["description"]
        .as_str()
        .unwrap_or_default();
    assert!(update.contains(sentence), "{featured}");
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let tool = find(&Value::Array(tools), "name", "posts_update").clone();
    let description = tool["inputSchema"]["properties"]["verified_on"]["description"].to_string();
    assert!(description.contains(sentence), "{description}");

    let created = app
        .post(format!("{API}/resources/posts"))
        .token(&admin)
        .json(json!({ "title": "One", "body": "b", "featured_since": "2026-12-05T10:00:00Z", "verified_on": "2026-12-05" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();
    for (body, status) in [
        (json!({ "featured_since": null, "verified_on": null }), 200),
        (json!({ "featured_since": "yesterday" }), 422),
        (json!({ "verified_on": "2026-12-05T10:00:00Z" }), 422),
        (json!({ "featured_since": "2026-12-06T09:30:00Z" }), 200),
    ] {
        app.patch(format!("{API}/resources/posts/records/{id}"))
            .token(&admin)
            .json(body.clone())
            .await
            .assert_status(status);
    }
}
