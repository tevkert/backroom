//! `#[derive(Admin)]` models, resource files, discovery, typed writes, rules, `roles_from`.

use crate::common;

use crate::common::{User, token};
use backroom::prelude::*;
use laravel::db::Json;
use laravel::model::{BelongsTo, HasMany, model};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum PostStatus {
    Draft,
    InReview,
    /// Publicly visible.
    Published,
}

#[model]
#[derive(Admin)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[has_many]
    pub posts: HasMany<Post>,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Release,
    Incident,
}

#[model]
#[derive(Admin)]
pub struct Event {
    pub id: i64,
    pub r#type: String,
    pub kind: Option<EventKind>,
    #[serde(skip)]
    pub secret: Option<String>,
    #[default]
    pub priority: i64,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Event {
    fn fields(f: &mut Fields<Self>) {
        f.field(Event::r#type)
            .rules(rules![max_length(20)])
            .create_rules(rules![max_length(50)]);
        f.field(Event::note).required(true);
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(if op == Op::Delete && ctx.actor.id == "user:9003" {
            Access::Deny
        } else {
            decided
        })
    }
}

#[model(connection = "analytics")]
#[derive(Admin)]
pub struct Metric {
    pub id: i64,
    pub name: String,
}

#[model]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    /// The headline readers see.
    #[column("headline")]
    pub title: String,
    pub body: String,
    pub status: PostStatus,
    pub author_id: Option<i64>,
    pub category_id: Option<i64>,
    pub tags: Json<Vec<String>>,
    #[serde(skip_serializing)]
    pub api_token: Option<String>,
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub author: BelongsTo<Option<User>>,
    #[belongs_to]
    pub category: BelongsTo<Option<Category>>,
}

#[model]
#[derive(Admin)]
pub struct Setting {
    #[key]
    pub key: String,
    pub value: String,
}

#[model]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub amount: Decimal,
    pub memo: Option<String>,
}

#[backroom::resource]
impl ModelResource for Post {
    fn options(o: &mut Options<Self>) {
        o.slug("stories").icon("file-text");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Post::title)
            .rules(rules![max_length(20)])
            .create_rules(rules![min_length(3)]);
        f.field(Post::body).hide_on_update();
        f.field(Post::status).default(PostStatus::Draft);
        f.panel("Publishing", |p| {
            p.field(Post::published_at);
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(
            ["moderator"],
            Ops::READ | Ops::UPDATE | Ops::ACTIONS,
            field(Post::status).ne(PostStatus::Published),
        )
    }

    fn actions() -> Actions<Self> {
        actions![publish]
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct PublishInput {
    /// A note for the approving admin.
    pub note: Option<String>,
}

/// Publishes the selected posts.
#[backroom::action(mutating, roles("admin", "moderator"), approval(by("admin"), ttl = "2h"))]
async fn publish(posts: Targets<Post>, _input: PublishInput) -> backroom::Result<Value> {
    let published = Post::query()
        .filter(Post::id.is_in(posts.keys()))
        .update()
        .status(PostStatus::Published)
        .await?;
    Ok(json!({ "published": published }))
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m7")
        .admin_roles(["admin"])
        .roles_from(User::role)
        .discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn admin(app: &Application) -> String {
    token(app, "user:9001", ActorKind::Human, &["admin"]).await
}

async fn resource(app: &Application, token: &str, slug: &str) -> Option<Value> {
    let schema = app.get("/api/admin/v2/schema").token(token).await;
    schema.assert_ok();
    schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .cloned()
}

fn field_of<'a>(resource: &'a Value, name: &str) -> Option<&'a Value> {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
}

#[laravel::test(app = app)]
async fn discovery_registers_derived_models_and_resource_files(app: Application) {
    let admin = admin(&app).await;
    let slugs: Vec<Value> = {
        let schema = app.get("/api/admin/v2/schema").token(&admin).await;
        schema.json()["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .map(|resource| resource["slug"].clone())
            .collect()
    };
    assert_eq!(
        slugs,
        vec![
            json!("categories"),
            json!("events"),
            json!("ledgers"),
            json!("metrics"),
            json!("settings"),
            json!("stories")
        ],
        "sorted by slug; the resource file's slug replaces the derived `posts`"
    );

    let stories = resource(&app, &admin, "stories").await.expect("stories");
    assert_eq!(stories["label"], "Post");
    assert_eq!(stories["icon"], "file-text");
    assert_eq!(stories["title_field"], "headline");
    let names: Vec<&str> = stories["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| field["x-admin"]["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            "headline",
            "body",
            "status",
            "published_at",
            "id",
            "author_id",
            "category_id",
            "tags",
            "created_at",
            "updated_at"
        ],
        "patched fields first, then the rest in column order; `api_token` (skip_serializing) never appears"
    );
    let headline = field_of(&stories, "headline").expect("headline");
    assert_eq!(headline["description"], "The headline readers see.");
    assert_eq!(headline["maxLength"], 20);
    assert_eq!(headline["x-admin"]["create_schema"]["minLength"], 3);
    assert_eq!(
        headline["x-admin"]["update_schema"]["minLength"], 1,
        "the create-only rule stays off updates; required text still can't be blanked"
    );
    let status = field_of(&stories, "status").expect("status");
    assert_eq!(status["enum"], json!(["draft", "in_review", "published"]));
    assert_eq!(status["default"], "draft");
    assert_eq!(
        field_of(&stories, "published_at").expect("published_at")["x-admin"]["panel"],
        "Publishing"
    );
    let category = field_of(&stories, "category_id").expect("category_id");
    assert_eq!(category["title"], "Category");
    assert_eq!(
        category["x-admin"]["relation"],
        json!({ "target_resource": "categories", "display_field": "name" })
    );
    let author = field_of(&stories, "author_id").expect("author_id");
    assert_eq!(
        author["x-admin"]["kind"], "integer",
        "users have no resource: a plain number"
    );
    // `Json<Vec<String>>` infers tags (it was raw JSON).
    assert_eq!(field_of(&stories, "tags").expect("tags")["x-admin"]["kind"], "tags");
    assert!(
        field_of(&stories, "id").expect("id")["x-admin"]["read_only"]
            .as_bool()
            .expect("bool")
    );
}

#[laravel::test(app = app)]
async fn zero_config_resources_are_for_admins_and_their_agents(app: Application) {
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let service = token(&app, "service:root", ActorKind::Service, &["moderator"]).await;
    assert!(resource(&app, &service, "settings").await.is_none());
    app.get("/api/admin/v2/resources/settings")
        .token(&service)
        .await
        .assert_status(403);
    assert!(resource(&app, &agent, "settings").await.is_some());
    app.get("/api/admin/v2/resources/settings")
        .token(&agent)
        .await
        .assert_ok();
    let stories = resource(&app, &agent, "stories")
        .await
        .expect("admins() admits admin agents");
    let names: Vec<&str> = stories["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| field["x-admin"]["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            "headline",
            "body",
            "status",
            "published_at",
            "id",
            "author_id",
            "category_id",
            "tags",
            "created_at",
            "updated_at"
        ],
        "agents see every field but the human-only ones"
    );
}

#[laravel::test(app = app)]
async fn derived_writes_map_columns_to_rust_fields_and_enforce_rules(app: Application) {
    let admin = admin(&app).await;
    let created = app
        .post("/api/admin/v2/resources/stories")
        .token(&admin)
        .json(json!({ "headline": "Hello", "body": "Text", "status": "draft", "tags": ["rust"] }))
        .await;
    created.assert_status(201);
    let row = created.json()["data"].clone();
    assert_eq!(row["headline"], "Hello");
    assert_eq!(row["tags"], json!(["rust"]));
    let id = row["id"].to_string();

    let updated = app
        .patch(format!("/api/admin/v2/resources/stories/records/{id}"))
        .token(&admin)
        .json(json!({ "headline": "Hi" }))
        .await;
    updated.assert_ok();
    assert_eq!(
        updated.json()["data"]["headline"],
        "Hi",
        "create-only min_length(3) doesn't apply to updates"
    );

    for (body, field) in [
        (json!({ "headline": "x".repeat(21) }), "headline"),
        (json!({ "status": "archived" }), "status"),
    ] {
        let response = app
            .patch(format!("/api/admin/v2/resources/stories/records/{id}"))
            .token(&admin)
            .json(body)
            .await;
        response.assert_status(422);
        assert!(
            response.json()["error"]["fields"][field].is_array(),
            "{}",
            response.text()
        );
    }
    app.patch(format!("/api/admin/v2/resources/stories/records/{id}"))
        .token(&admin)
        .json(json!({ "body": "New" }))
        .await
        .assert_status(403);

    for (body, field) in [
        (
            json!({ "headline": "Hi", "body": "b", "status": "draft", "tags": [] }),
            "headline",
        ),
        (
            json!({ "headline": "", "body": "b", "status": "draft", "tags": [] }),
            "headline",
        ),
        (json!({ "headline": "Hello", "body": "b", "status": "draft" }), "tags"),
    ] {
        let response = app
            .post("/api/admin/v2/resources/stories")
            .token(&admin)
            .json(body)
            .await;
        response.assert_status(422);
        assert!(
            response.json()["error"]["fields"][field].is_array(),
            "{}",
            response.text()
        );
    }
    app.post("/api/admin/v2/resources/stories")
        .token(&admin)
        .json(json!({ "headline": "Hello", "body": "b", "status": "draft", "tags": [], "api_token": "x" }))
        .await
        .assert_status(422);
}

#[laravel::test(app = app)]
async fn input_keys_and_unwritable_required_columns(app: Application) {
    let admin = admin(&app).await;
    app.post("/api/admin/v2/resources/settings")
        .token(&admin)
        .json(json!({ "value": "on" }))
        .await
        .assert_status(422);
    let created = app
        .post("/api/admin/v2/resources/settings")
        .token(&admin)
        .json(json!({ "key": "mode", "value": "on" }))
        .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["key"], "mode");
    app.patch("/api/admin/v2/resources/settings/records/mode")
        .token(&admin)
        .json(json!({ "key": "other" }))
        .await
        .assert_status(403);

    let ledgers = resource(&app, &admin, "ledgers").await.expect("ledgers");
    assert_eq!(
        ledgers["capabilities"]["create"], true,
        "`amount` (Decimal) is a writable field"
    );
    assert_eq!(ledgers["capabilities"]["update"], true);
}

#[laravel::test(app = app)]
async fn the_moderator_scope_and_the_typed_action(app: Application) {
    let admin = admin(&app).await;
    let mut ids = Vec::new();
    for (headline, status) in [("Draft", "draft"), ("Live", "published")] {
        let created = app
            .post("/api/admin/v2/resources/stories")
            .token(&admin)
            .json(json!({ "headline": headline, "body": "b", "status": status, "tags": [] }))
            .await;
        created.assert_status(201);
        ids.push(created.json()["data"]["id"].to_string());
    }
    let moderator = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let list = app.get("/api/admin/v2/resources/stories").token(&moderator).await;
    list.assert_ok();
    assert_eq!(list.json()["total"], 1, "the published story is out of scope");

    let stories = resource(&app, &moderator, "stories").await.expect("stories");
    let action = &stories["actions"][0];
    assert_eq!(action["name"], "publish");
    assert_eq!(action["label"], "Publish");
    assert_eq!(action["description"], "Publishes the selected posts.");
    assert_eq!(
        action["input_schema"]["properties"]["note"]["description"],
        "A note for the approving admin."
    );

    let requested = app
        .post("/api/admin/v2/resources/stories/actions/publish")
        .token(&moderator)
        .json(json!({ "target_ids": [ids[0]], "input": { "note": "ready" } }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"]
        .as_str()
        .expect("approval id")
        .to_owned();
    let approver = token(&app, "user:9002", ActorKind::Human, &["admin"]).await;
    let approved = app
        .post(format!("/api/admin/v2/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    // The approve reply carries no free-form result. The stored one shows only to the
    // requester while every target is in its scope, and the published story has left the
    // moderator's.
    assert_eq!(approved.json()["data"]["result"], Value::Null, "{}", approved.text());
    let stored = approved.json()["data"]["id"].as_str().map(str::to_owned).expect("id");
    let shown = app
        .get(format!("/api/admin/v2/approvals/{stored}"))
        .token(&moderator)
        .await;
    assert_eq!(shown.json()["data"]["result"], Value::Null, "{}", shown.text());
    assert_eq!(shown.json()["data"]["result_withheld"], true);
    let row = app
        .scope(async || backroom::approvals::find(&stored).await)
        .await
        .expect("approval")
        .expect("stored");
    assert_eq!(row.result.expect("result")["result"], json!({ "published": 1 }));
}

#[laravel::test(app = app)]
async fn roles_from_reads_the_user_column(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let editor = common::user(&app, "editor@example.com", "editor").await;
    let nobody = common::user(&app, "nobody@example.com", "").await;
    let actor = runtime.resolve_human(json!(editor.id)).await.expect("editor");
    assert_eq!(actor.roles, ["editor"]);
    assert!(
        runtime.resolve_human(json!(nobody.id)).await.is_err(),
        "an empty role is no access"
    );
    assert!(
        runtime.resolve_human(json!(999)).await.is_err(),
        "unknown users get no access"
    );
}

fn app_with_enum_roles() -> Application {
    common::configure_with(
        BackroomPanel::new("m7")
            .admin_roles(["admin"])
            .roles_from_enum(User::role)
            .discover(module_path!()),
    )
    .create()
}

#[laravel::test(app = app_with_enum_roles)]
async fn roles_from_enum_reads_the_serialized_value(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let editor = common::user(&app, "editor@example.com", "editor").await;
    let actor = runtime.resolve_human(json!(editor.id)).await.expect("editor");
    assert_eq!(actor.roles, ["editor"]);
}

#[laravel::test(app = app)]
async fn zero_config_humans_get_the_whole_lifecycle(app: Application) {
    let admin = admin(&app).await;
    let settings = resource(&app, &admin, "settings").await.expect("settings");
    assert_eq!(settings["title_field"], "key", "no conventional title: the key");
    app.post("/api/admin/v2/resources/settings")
        .token(&admin)
        .json(json!({ "key": "mode", "value": "on" }))
        .await
        .assert_status(201);
    let updated = app
        .patch("/api/admin/v2/resources/settings/records/mode")
        .token(&admin)
        .json(json!({ "value": "off" }))
        .await;
    updated.assert_ok();
    assert_eq!(updated.json()["data"]["value"], "off");
    app.delete("/api/admin/v2/resources/settings/records/mode")
        .token(&admin)
        .await
        .assert_status(204);
    app.get("/api/admin/v2/resources/settings/records/mode")
        .token(&admin)
        .await
        .assert_status(404);

    let ledgers = resource(&app, &admin, "ledgers").await.expect("ledgers");
    assert!(
        field_of(&ledgers, "amount").expect("amount")["x-admin"]
            .get("searchable")
            .is_none(),
        "a Decimal shown as text is never searched"
    );
    let metrics = resource(&app, &admin, "metrics").await.expect("metrics");
    assert_eq!(
        metrics["capabilities"]["read_only"], true,
        "a named connection gets a read-only store"
    );
    let categories = resource(&app, &admin, "categories").await.expect("categories");
    assert!(
        field_of(&categories, "posts").is_none(),
        "has-many relations aren't fields"
    );
}

#[laravel::test(app = app)]
async fn raw_identifiers_optional_enums_required_nullables_and_the_access_hook(app: Application) {
    let admin = admin(&app).await;
    let events = resource(&app, &admin, "events").await.expect("events");
    let names: Vec<&str> = events["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| field["x-admin"]["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        ["type", "note", "id", "kind", "priority"],
        "`secret` (serde skip) never appears"
    );
    let kind = field_of(&events, "kind").expect("kind");
    assert_eq!(kind["enum"], json!(["release", "incident", null]));
    assert_eq!(
        field_of(&events, "priority").expect("priority")["x-admin"]["required"],
        false
    );
    let event_type = field_of(&events, "type").expect("type");
    assert_eq!(event_type["maxLength"], 20);
    assert_eq!(
        event_type["x-admin"]["create_schema"]["maxLength"], 20,
        "max_length(50) on create can't loosen max_length(20)"
    );
    assert_eq!(event_type["x-admin"]["create_schema"]["minLength"], 1);
    let note = field_of(&events, "note").expect("note");
    assert_eq!(
        note["x-admin"]["create_schema"]["type"], "string",
        "required: no null on writes"
    );
    assert_eq!(note["x-admin"]["update_schema"]["type"], "string");

    let created = app
        .post("/api/admin/v2/resources/events")
        .token(&admin)
        .json(json!({ "type": "deploy", "kind": "release", "note": "v1" }))
        .await;
    created.assert_status(201);
    let row = created.json()["data"].clone();
    assert_eq!(row["type"], "deploy");
    assert_eq!(row["priority"], 0);
    let id = row["id"].to_string();
    app.post("/api/admin/v2/resources/events")
        .token(&admin)
        .json(json!({ "type": "x".repeat(30), "note": "n" }))
        .await
        .assert_status(422);
    let response = app
        .patch(format!("/api/admin/v2/resources/events/records/{id}"))
        .token(&admin)
        .json(json!({ "note": null }))
        .await;
    response.assert_status(422);
    assert!(
        response.json()["error"]["fields"]["note"].is_array(),
        "{}",
        response.text()
    );

    let keeper = token(&app, "user:9003", ActorKind::Human, &["admin"]).await;
    app.delete(format!("/api/admin/v2/resources/events/records/{id}"))
        .token(&keeper)
        .await
        .assert_status(403);
    app.delete(format!("/api/admin/v2/resources/events/records/{id}"))
        .token(&admin)
        .await
        .assert_status(204);
}

#[laravel::test(app = app)]
async fn inspect_reports_what_an_actor_gets(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let actor = backroom::inspect::parse_actor("agent:moderator").expect("actor");
    let report = backroom::inspect::inspect(&runtime, "stories", actor)
        .await
        .expect("report");
    assert_eq!(report["operations"]["create"], "deny");
    assert_eq!(report["operations"]["list"]["scope"]["op"], "ne");
    let tools: Vec<&str> = report["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        tools,
        [
            "stories_list",
            "stories_get",
            "stories_aggregate",
            "stories_update",
            "stories_action_publish"
        ]
    );
    assert_eq!(
        report["actions"][0]["approval"],
        json!({ "by": ["admin"], "ttl_seconds": 7200 })
    );
    let headline = &report["fields"][0];
    assert_eq!(headline["name"], "headline");
    assert_eq!(headline["write_on_update"], true);
    assert_eq!(
        report["actions"][0]["access"]["scope"]["op"], "ne",
        "the action's own scope"
    );
    let text = backroom::inspect::render(&report);
    assert!(text.contains("stories_action_publish"), "{text}");
    assert!(
        text.contains(r#""target_ids""#),
        "MCP input schemas are printed: {text}"
    );
}

#[laravel::test(app = app)]
async fn eject_spells_out_zero_config_resources_only(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let source = backroom::eject::eject(runtime.resource("settings").expect("settings").as_ref()).expect("source");
    assert!(source.contains("use crate::m7::Setting;"), "{source}");
    assert!(source.contains("impl ModelResource for Setting {"), "{source}");
    assert!(
        source.contains(r#"o.slug("settings").label("Setting").plural_label("Settings")"#),
        "{source}"
    );
    assert!(source.contains("f.field(Setting::key)"), "{source}");
    assert!(source.contains(".hide_on_update()"), "{source}");
    assert!(source.contains("Policy::admins()"), "{source}");
    assert!(backroom::eject::eject(runtime.resource("stories").expect("stories").as_ref()).is_err());
}
