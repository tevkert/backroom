//! Field deltas, the pivot write protocol and the relation hooks:
//! One gate, deltas, readiness for field
//! deltas, versions and hooks, on HTTP, MCP and `Acting` for a person, an agent
//! and a service. The races are in `tests/m16_races.rs`, on a file database.
//!
//! The CLI is a client of the Bearer API: its JSON body for `update` / `create` is the HTTP body
//! asserted here with tokens.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// A post of a tenant (`editor`, `blind` and `nowrite` see tenant 1 only), with topics.
#[model(table = "m16_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    #[belongs_to_many(table = "post_topic")]
    pub topics: BelongsToMany<Topic>,
}

/// Every role that writes posts' topics (`nowrite` updates posts, not their topics).
const WRITERS: [&str; 6] = ["admin", "editor", "blind", "svc", "bot", "feed"];

#[backroom::resource]
impl ModelResource for Post {
    fn fields(f: &mut Fields<Self>) {
        f.field(Post::id);
        f.field(Post::title);
        f.field(Post::tenant_id);
        f.many(Post::topics).show_on_index().write_roles(WRITERS);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(
                ["editor", "blind", "nowrite"],
                Ops::READ | Ops::WRITE,
                field(Post::tenant_id).eq(1),
            )
            .allow(["viewer"], Ops::READ)
            .allow(["svc", "bot", "feed"], Ops::READ | Ops::WRITE)
    }

    /// A closed post takes no edits, its links included.
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.before().and_then(|row| row.get(Post::title)).as_deref() == Some("Closed") {
            return Err(Invalid::record("Closed posts can't change.").into());
        }
        Ok(())
    }

    async fn after_attach(_ctx: &AdminContext, parent: &Self, relation: &str, keys: &[Value]) -> backroom::Result<()> {
        if keys.contains(&json!(13)) {
            return Err(Invalid::record("Topic 13 can't be linked.").into());
        }
        log("attached", parent.id, relation, keys).await
    }

    async fn after_detach(_ctx: &AdminContext, parent: &Self, relation: &str, keys: &[Value]) -> backroom::Result<()> {
        if keys.contains(&json!(12)) {
            return Err(Invalid::record("Topic 12 stays.").into());
        }
        log("detached", parent.id, relation, keys).await
    }
}

/// Records a hook call in `m16_hook_log`, inside the write's transaction.
async fn log(event: &str, parent: i64, relation: &str, keys: &[Value]) -> backroom::Result<()> {
    laravel::db::table("m16_hook_log")
        .insert(
            Values::new()
                .set("event", event.to_owned())
                .set("parent_id", parent)
                .set("relation", relation.to_owned())
                .set("keys", Value::Array(keys.to_vec()).to_string()),
        )
        .await?;
    Ok(())
}

/// A topic: `hidden` ones are outside everyone's `List` but admins'; `blue` is listable but not
/// openable (`Get`) for the non-admin roles, so it's visible and not eligible. `blind` can't read
/// the name (labels are keys), and the service `svc` can't read the key (no plan at all).
#[model(table = "m16_topics")]
#[derive(Admin)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    pub hidden: bool,
    pub deleted_at: Option<Timestamp>,
}

const TOPIC_ROLES: [&str; 7] = ["editor", "viewer", "blind", "svc", "bot", "feed", "nowrite"];

#[backroom::resource]
impl ModelResource for Topic {
    fn fields(f: &mut Fields<Self>) {
        f.field(Topic::id)
            .read_roles(["admin", "editor", "viewer", "blind", "bot", "feed", "nowrite"]);
        f.field(Topic::name)
            .searchable(true)
            .read_roles(["admin", "editor", "viewer", "bot", "feed", "nowrite"]);
        f.field(Topic::hidden);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(TOPIC_ROLES, Ops::LIST, field(Topic::hidden).eq(false))
            .scope(
                TOPIC_ROLES,
                Ops::GET,
                field(Topic::hidden).eq(false) & field(Topic::name).ne("blue"),
            )
    }
}

/// Posts again, as `sketches`, whose topics live in a join table no migration creates: the
/// relation stays unverified, and its writes answer `503`.
#[model(table = "m16_posts")]
#[derive(Admin)]
pub struct Sketch {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    #[belongs_to_many(table = "m16_sketch_topic")]
    pub topics: BelongsToMany<Topic>,
}

#[backroom::resource]
impl ModelResource for Sketch {
    fn fields(f: &mut Fields<Self>) {
        f.many(Sketch::topics);
    }
}

/// An article, as a stamp: `title` is set on every save by a callback that
/// fails (it answers no value), and the write validator notes that it ran. Its inks are tags.
#[model(table = "m16_articles")]
#[derive(Admin)]
pub struct Stamp {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "article_tag", foreign_join_key = "article_id", related_join_key = "tag_id")]
    pub inks: BelongsToMany<Ink>,
}

/// A tag, as a stamp's ink.
#[model(table = "m16_tags")]
#[derive(Admin)]
pub struct Ink {
    pub id: i64,
    pub name: String,
    pub featured: bool,
}

#[backroom::resource]
impl ModelResource for Ink {}

/// Set when `stamps`' `set_on_save` callback runs.
static STAMPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set when `stamps`' write validator runs.
static VALIDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[backroom::resource]
impl ModelResource for Stamp {
    fn fields(f: &mut Fields<Self>) {
        f.field(Stamp::title).set_on_save(|_ctx| {
            STAMPED.store(true, std::sync::atomic::Ordering::SeqCst);
            None::<String>
        });
        f.many(Stamp::inks);
    }

    async fn validate(_ctx: &AdminContext, _write: &Write<'_, Self>) -> backroom::Result<()> {
        VALIDATED.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16-writes")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// | topic | name | |
/// | 1 | red | |
/// | 2 | blue | visible, not eligible for non-admins |
/// | 3 | green | |
/// | 4 | hidden | hidden |
/// | 5 | gone | in trash |
/// | 6 | six | |
/// | 12 | twelve | its detach hook refuses |
/// | 13 | thirteen | its attach hook refuses |
///
/// Posts: 1 First (tenant 1) → 1, 2, 3, 4, 5; 2 Second (1) → 1, 12; 3 Third (2) → 1.
async fn seed(app: &Application) {
    app.scope(async || {
        let trashed: Timestamp = "2025-01-01T00:00:00Z".parse().expect("timestamp");
        let topic = |id: i64, name: &str, hidden: bool, deleted: bool| {
            Values::new()
                .set("id", id)
                .set("name", name.to_owned())
                .set("hidden", hidden)
                .set("deleted_at", deleted.then_some(trashed))
        };
        insert(
            "m16_topics",
            vec![
                topic(1, "red", false, false),
                topic(2, "blue", false, false),
                topic(3, "green", false, false),
                topic(4, "hidden", true, false),
                topic(5, "gone", false, true),
                topic(6, "six", false, false),
                topic(12, "twelve", false, false),
                topic(13, "thirteen", false, false),
            ],
        )
        .await;
        let post = |title: &str, tenant: i64| Values::new().set("title", title.to_owned()).set("tenant_id", tenant);
        insert("m16_posts", vec![post("First", 1), post("Second", 1), post("Third", 2)]).await;
        let links = [(1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (2, 12), (3, 1)];
        insert(
            "post_topic",
            links
                .iter()
                .map(|(post, topic)| Values::new().set("post_id", *post).set("topic_id", *topic))
                .collect(),
        )
        .await;
    })
    .await;
}

struct Tokens {
    admin: String,
    editor: String,
    viewer: String,
    blind: String,
    nowrite: String,
    bot: String,
    nowrite_bot: String,
    service: String,
    feed: String,
}

async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        editor: common::token(app, "user:editor", ActorKind::Human, &["editor"]).await,
        viewer: common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await,
        blind: common::token(app, "user:blind", ActorKind::Human, &["blind"]).await,
        nowrite: common::token(app, "user:nowrite", ActorKind::Human, &["nowrite"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["bot"]).await,
        nowrite_bot: common::token(app, "agent:nowrite", ActorKind::Agent, &["nowrite"]).await,
        service: common::token(app, "service:sync", ActorKind::Service, &["svc"]).await,
        feed: common::token(app, "service:feed", ActorKind::Service, &["feed"]).await,
    }
}

async fn patch(app: &Application, token: &str, path: &str, body: Value) -> TestResponse {
    app.patch(format!("{API}{path}")).token(token).json(body).await
}

async fn post(app: &Application, token: &str, path: &str, body: Value) -> TestResponse {
    app.post(format!("{API}{path}")).token(token).json(body).await
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// The error envelope of a response, without its per-request trace ID.
fn error(response: &TestResponse) -> Value {
    let mut body = response.json();
    if let Some(error) = body["error"].as_object_mut() {
        error.remove("trace_id");
    }
    body
}

/// The topics linked to `post`, by key.
async fn links(app: &Application, post: i64) -> Vec<i64> {
    app.scope(async move || {
        let rows = laravel::db::table("post_topic")
            .select(["topic_id"])
            .filter(laravel::db::col("post_id").eq(post))
            .order_by(laravel::db::col("topic_id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| row.try_get::<i64>(0))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("links")
}

/// The audit rows of `event` about `resource` (as an admin reads them), oldest first.
async fn audit(app: &Application, admin: &str, event: &str, resource: &str) -> Vec<Value> {
    let response = app
        .get(format!("{API}/audit?event={event}&per_page=100"))
        .token(admin)
        .await;
    response.assert_ok();
    let mut rows: Vec<Value> = response.json()["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row["resource_slug"] == resource)
        .collect();
    rows.reverse();
    rows
}

/// The ids an `ok` relation audit row stored, per row.
fn ids(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .filter(|row| row["outcome"] == "ok")
        .map(|row| row["after"]["ids"].clone())
        .collect()
}

/// The hook log, as `(event, parent, relation, keys)`.
async fn hook_log(app: &Application) -> Vec<(String, i64, String, String)> {
    app.scope(async || {
        let rows = laravel::db::table("m16_hook_log")
            .select(["event", "parent_id", "relation", "keys"])
            .order_by(laravel::db::col("id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| Ok((row.try_get(0)?, row.try_get(1)?, row.try_get(2)?, row.try_get(3)?)))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("hook log")
}

fn tool<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name)
}

const UNAVAILABLE: &str = "Some of these items aren't available.";

// --- Deltas ----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn hidden_trashed_ineligible_and_nonexistent_add_keys_give_one_422(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let mut bodies = Vec::new();
    // hidden (not listable), nonexistent, trashed, and visible but not openable (`blue`).
    for key in [4, 999, 5, 2] {
        let response = patch(
            &app,
            &t.editor,
            "/resources/posts/records/2",
            json!({ "topics": { "add": [key] } }),
        )
        .await;
        response.assert_status(422);
        bodies.push(error(&response));
    }
    assert_eq!(
        bodies[0],
        json!({
            "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                "key": "error.validation_failed",
                "params": {},
                "fields": { "topics": [UNAVAILABLE] },
                "field_keys": { "topics": [{ "key": "rule.items_unavailable", "params": {} }] }
            }
        })
    );
    for body in &bodies[1..] {
        assert_eq!(body, &bodies[0], "byte-identical");
    }
    // One unavailable key refuses the whole write, own columns included.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "title": "Changed", "topics": { "add": [3, 4] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(error(&response), bodies[0]);
    assert_eq!(links(&app, 2).await, [1, 12]);
    assert_eq!(
        get(&app, &t.admin, "/resources/posts/records/2").await["data"]["title"],
        "Second"
    );
    assert!(audit(&app, &t.admin, "relation.attached", "posts").await.is_empty());
}

#[laravel::test(app = app)]
async fn malformed_deltas_are_422_on_their_field(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let too_many: Vec<i64> = (1000..1101).collect();
    for body in [
        json!({ "topics": [1, 3] }),
        json!({ "topics": { "set": [1] } }),
        json!({ "topics": { "add": 3 } }),
        json!({ "topics": { "add": [{ "id": 3 }] } }),
        json!({ "topics": { "add": [3], "remove": [3] } }),
        json!({ "topics": { "add": too_many } }),
    ] {
        let response = patch(&app, &t.editor, "/resources/posts/records/2", body.clone()).await;
        response.assert_status(422);
        assert!(
            error(&response)["error"]["fields"]["topics"].is_array(),
            "{body}: {}",
            response.text()
        );
    }
    // Duplicates are one key; `"3"` is the integer key 3.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [3, "3", 3] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(links(&app, 2).await, [1, 3, 12]);
    assert_eq!(
        ids(&audit(&app, &t.admin, "relation.attached", "posts").await),
        [json!([3])]
    );
}

#[laravel::test(app = app)]
async fn an_attached_add_and_an_absent_remove_are_unchanged(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // 1 is attached; 6 isn't; 999 doesn't exist; 4 is attached but hidden from the editor.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/1",
        json!({ "topics": { "add": [1], "remove": [6, 999, 4] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 2, 3, 4, 5]);
    for event in ["relation.attached", "relation.detached", "resource.updated"] {
        assert!(audit(&app, &t.admin, event, "posts").await.is_empty(), "{event}");
    }
    assert!(hook_log(&app).await.is_empty());
}

#[laravel::test(app = app)]
async fn a_delta_only_update_writes_links_and_their_audit_rows_only(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let before = get(&app, &t.editor, "/resources/posts/records/2").await;
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [6, 3], "remove": [1] } }),
    )
    .await;
    response.assert_ok();
    let written = response.json();
    assert_eq!(written["data"]["topics"], json!([3, 6, 12]));
    assert_eq!(written["labels"]["topics"]["6"], "six");
    assert_eq!(written["relations"]["topics"]["selected"], json!([3, 6, 12]));
    // The state row didn't change, so neither did the version.
    assert_eq!(written["version"], before["version"]);
    assert_eq!(links(&app, 2).await, [3, 6, 12]);

    assert!(audit(&app, &t.admin, "resource.updated", "posts").await.is_empty());
    let attached = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(ids(&attached), [json!([3, 6])]);
    assert_eq!(attached[0]["subject_id"], "2");
    assert_eq!(attached[0]["after"]["relation"], "topics");
    assert_eq!(attached[0]["actor_id"], "user:editor");
    assert_eq!(
        ids(&audit(&app, &t.admin, "relation.detached", "posts").await),
        [json!([1])]
    );

    // With an own column too: one `resource.updated` row, whose diff never holds the many field.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "title": "Second (tagged)", "topics": { "remove": [6] } }),
    )
    .await;
    response.assert_ok();
    let updated = audit(&app, &t.admin, "resource.updated", "posts").await;
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["after"]["title"], "Second (tagged)");
    assert!(updated[0]["after"].get("topics").is_none(), "{}", updated[0]);
    assert!(updated[0]["before"].get("topics").is_none(), "{}", updated[0]);
    assert_eq!(
        ids(&audit(&app, &t.admin, "relation.detached", "posts").await),
        [json!([1]), json!([6])]
    );
}

#[laravel::test(app = app)]
async fn create_attaches_eligible_adds_and_refuses_a_remove(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = post(
        &app,
        &t.editor,
        "/resources/posts",
        json!({ "title": "Fourth", "tenant_id": 1, "topics": { "remove": [1] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["error"]["fields"],
        json!({ "topics": ["A new record has nothing to remove."] })
    );
    // An unavailable add refuses the create before anything is written.
    let response = post(
        &app,
        &t.editor,
        "/resources/posts",
        json!({ "title": "Fourth", "tenant_id": 1, "topics": { "add": [3, 4] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(error(&response)["error"]["fields"], json!({ "topics": [UNAVAILABLE] }));
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m16_posts").await, 3);

    let response = post(
        &app,
        &t.editor,
        "/resources/posts",
        json!({ "title": "Fourth", "tenant_id": 1, "topics": { "add": [6, 3] } }),
    )
    .await;
    response.assert_status(201);
    let written = response.json();
    let id = written["data"]["id"].as_i64().expect("an id");
    assert_eq!(written["data"]["topics"], json!([3, 6]));
    assert_eq!(links(&app, id).await, [3, 6]);
    assert_eq!(audit(&app, &t.admin, "resource.created", "posts").await.len(), 1);
    let attached = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(ids(&attached), [json!([3, 6])]);
    assert_eq!(attached[0]["subject_id"], id.to_string());
    assert_eq!(
        hook_log(&app).await,
        [("attached".to_owned(), id, "topics".to_owned(), "[3,6]".to_owned())]
    );
}

#[laravel::test(app = app)]
async fn a_missing_or_out_of_scope_parent_is_404_and_an_operation_denial_is_403(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let delta = json!({ "topics": { "add": [6], "remove": [1] } });
    // Missing, and outside the editor's update scope (tenant 2): the masking 404.
    for path in ["/resources/posts/records/999", "/resources/posts/records/3"] {
        let response = patch(&app, &t.editor, path, delta.clone()).await;
        response.assert_status(404);
    }
    assert_eq!(links(&app, 3).await, [1]);
    for event in ["relation.attached", "relation.detached"] {
        assert!(ids(&audit(&app, &t.admin, event, "posts").await).is_empty(), "{event}");
    }
    // `viewer` may read posts, not update them: 403, with a denied row.
    let response = patch(&app, &t.viewer, "/resources/posts/records/1", delta.clone()).await;
    response.assert_status(403);
    let denied = audit(&app, &t.admin, "resource.updated", "posts").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0]["outcome"], "denied");
    assert_eq!(denied[0]["actor_id"], "user:viewer");
    assert_eq!(links(&app, 1).await, [1, 2, 3, 4, 5]);
}

#[laravel::test(app = app)]
async fn a_visible_but_ineligible_link_survives_a_save(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // The editor sees 1, 2 and 3; only 1 and 3 are theirs to change (`blue` isn't openable).
    let record = get(&app, &t.editor, "/resources/posts/records/1").await;
    assert_eq!(record["data"]["topics"], json!([1, 2, 3]));
    assert_eq!(record["relations"]["topics"]["selected"], json!([1, 3]));
    // The editor's form: `chosen − selected` and `selected − chosen`.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/1",
        json!({ "topics": { "add": [6], "remove": [1] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(response.json()["relations"]["topics"]["selected"], json!([3, 6]));
    assert_eq!(links(&app, 1).await, [2, 3, 4, 5, 6]);
    // Naming the locked key doesn't unlink it either.
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/1",
        json!({ "topics": { "remove": [2] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(links(&app, 1).await, [2, 3, 4, 5, 6]);
    assert_eq!(
        ids(&audit(&app, &t.admin, "relation.detached", "posts").await),
        [json!([1])]
    );
}

// --- One gate ---------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_service_without_the_target_key_gets_no_write_schema_and_403(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let tools = common::mcp_tools(&app, &t.service).await;
    for name in ["posts_create", "posts_update"] {
        let found = tool(&tools, name).expect(name);
        assert!(found["inputSchema"]["properties"].get("topics").is_none(), "{found}");
    }
    let response = patch(
        &app,
        &t.service,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [6] } }),
    )
    .await;
    response.assert_status(403);
    let called = common::mcp_call(
        &app,
        &t.service,
        "posts_update",
        json!({ "id": "2", "topics": { "add": [6] } }),
    )
    .await;
    assert!(
        called.to_string().contains("forbidden") || called.to_string().contains("can't"),
        "{called}"
    );
    assert_eq!(links(&app, 2).await, [1, 12]);
    assert!(ids(&audit(&app, &t.admin, "relation.attached", "posts").await).is_empty());
}

#[laravel::test(app = app)]
async fn an_unreadable_display_field_never_blocks_a_write(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = patch(
        &app,
        &t.blind,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [3] } }),
    )
    .await;
    response.assert_ok();
    let written = response.json();
    assert_eq!(written["data"]["topics"], json!([1, 3, 12]));
    assert!(written["labels"].get("topics").is_none(), "keys only: {written}");
    assert_eq!(links(&app, 2).await, [1, 3, 12]);
}

#[laravel::test(app = app)]
async fn write_schemas_publish_the_delta_for_actors_with_the_gate(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let tools = common::mcp_tools(&app, &t.bot).await;
    for name in ["posts_create", "posts_update"] {
        let found = tool(&tools, name).expect(name);
        let topics = &found["inputSchema"]["properties"]["topics"];
        assert_eq!(topics["type"], "object", "{found}");
        assert_eq!(topics["additionalProperties"], false);
        assert_eq!(topics["properties"]["add"]["maxItems"], 100);
    }
    let create = tool(&tools, "posts_create").expect("posts_create");
    assert!(
        create["inputSchema"]["properties"]["topics"]["properties"]
            .get("remove")
            .is_none()
    );
    // `nowrite` updates posts but isn't in the field's write roles.
    let tools = common::mcp_tools(&app, &t.nowrite_bot).await;
    let update = tool(&tools, "posts_update").expect("posts_update");
    assert!(update["inputSchema"]["properties"].get("topics").is_none(), "{update}");

    // The manifest: the field's create and update schemas, by the same gate.
    let schema = get(&app, &t.editor, "/schema").await;
    let posts = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "posts")
        .expect("posts")
        .clone();
    let topics = posts["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "topics")
        .expect("topics")
        .clone();
    assert_eq!(topics["x-admin"]["writable_on_update"], true, "{topics}");
    assert_eq!(topics["x-admin"]["writable_on_create"], true);
    // Writable to them, so not also `read_only`.
    assert!(topics["x-admin"].get("read_only").is_none(), "{topics}");
    assert_eq!(
        topics["x-admin"]["update_schema"]["properties"]["remove"]["type"],
        "array"
    );
    let schema = get(&app, &t.nowrite, "/schema").await;
    let posts = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "posts")
        .expect("posts")
        .clone();
    let topics = posts["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "topics")
        .expect("topics")
        .clone();
    assert_eq!(topics["x-admin"]["writable_on_update"], false, "{topics}");
    assert!(topics["x-admin"].get("update_schema").is_none());
    // Not writable to them on either: still `read_only`.
    assert_eq!(topics["x-admin"]["writable_on_create"], false, "{topics}");
    assert_eq!(topics["x-admin"]["read_only"], true, "{topics}");
}

// --- authorization on every surface, for a person, an agent and a service ---------------------------

#[laravel::test(app = app)]
async fn deltas_are_authorized_alike_on_http_mcp_and_acting(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // HTTP (and the CLI's JSON body): a person, an agent and a service with the gate.
    for (token, delta) in [
        (&t.editor, json!({ "add": [3] })),
        (&t.bot, json!({ "add": [6] })),
        (&t.feed, json!({ "remove": [1] })),
    ] {
        let response = patch(&app, token, "/resources/posts/records/2", json!({ "topics": delta })).await;
        response.assert_ok();
    }
    assert_eq!(links(&app, 2).await, [3, 6, 12]);
    // Without the field's write roles: the same 403 for each kind.
    for token in [&t.nowrite, &t.nowrite_bot] {
        let response = patch(
            &app,
            token,
            "/resources/posts/records/2",
            json!({ "topics": { "remove": [3] } }),
        )
        .await;
        response.assert_status(403);
        assert_eq!(response.json()["error"]["message"], "You can't change Topics.");
    }

    // MCP: an agent adds through `posts_update`, and creates with links through `posts_create`.
    let updated = common::mcp_call(
        &app,
        &t.bot,
        "posts_update",
        json!({ "id": "2", "topics": { "remove": [6] } }),
    )
    .await;
    assert_eq!(updated["data"]["topics"], json!([3, 12]), "{updated}");
    let created = common::mcp_call(
        &app,
        &t.bot,
        "posts_create",
        json!({ "title": "By bot", "tenant_id": 1, "topics": { "add": [1] } }),
    )
    .await;
    assert_eq!(created["data"]["topics"], json!([1]), "{created}");
    let refused = common::mcp_call(
        &app,
        &t.nowrite_bot,
        "posts_update",
        json!({ "id": "2", "topics": { "add": [6] } }),
    )
    .await;
    assert!(!refused.to_string().contains("\"data\""), "{refused}");

    // `Acting`: a person, an agent and a service through the kernel API.
    app.scope(async || {
        let panel = backroom::panel().await?;
        common::register_token_user("user:7", &["editor"]).await?;
        let person = panel.mint(Token::human(7).role("editor")).await?.acting;
        person
            .resource("posts")
            .update("1", json!({ "topics": { "add": [6] } }))
            .await?;
        let agent = panel.mint(Token::agent("acting-bot").role("bot")).await?.acting;
        agent
            .resource("posts")
            .update("1", json!({ "topics": { "remove": [6] } }))
            .await?;
        let service = panel.mint(Token::service("acting-feed").role("feed")).await?.acting;
        let written = service
            .resource("posts")
            .create(json!({ "title": "By feed", "tenant_id": 1, "topics": { "add": [3] } }))
            .await?;
        assert_eq!(written.data["topics"], json!([3]));
        let blind_service = panel.mint(Token::service("acting-sync").role("svc")).await?.acting;
        let refused = blind_service
            .resource("posts")
            .update("1", json!({ "topics": { "add": [6] } }))
            .await
            .expect_err("no plan");
        assert_eq!(refused.status(), 403);
        let reader = panel.mint(Token::agent("acting-nowrite").role("nowrite")).await?.acting;
        let refused = reader
            .resource("posts")
            .update("1", json!({ "topics": { "add": [6] } }))
            .await
            .expect_err("not a writer");
        assert_eq!(refused.status(), 403);
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("kernel calls");
    assert_eq!(links(&app, 1).await, [1, 2, 3, 4, 5]);
}

// --- Readiness --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn deltas_on_an_unverified_pivot_answer_503(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = patch(
        &app,
        &t.admin,
        "/resources/sketches/records/1",
        json!({ "topics": { "add": [1] } }),
    )
    .await;
    response.assert_status(503);
    assert_eq!(response.json()["error"]["code"], "unavailable");
    let response = post(
        &app,
        &t.admin,
        "/resources/sketches",
        json!({ "title": "Sketch", "tenant_id": 1, "topics": { "add": [1] } }),
    )
    .await;
    response.assert_status(503);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m16_posts").await, 3);
    // Own columns alone still write.
    patch(
        &app,
        &t.admin,
        "/resources/sketches/records/1",
        json!({ "title": "Retitled" }),
    )
    .await
    .assert_ok();
}

// --- Versions ---------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn versions_ignore_links_and_a_second_edit_succeeds(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let read = get(&app, &t.editor, "/resources/posts/records/2").await;
    let version = read["version"].as_str().expect("a version").to_owned();
    let response = app
        .patch(format!("{API}/resources/posts/records/2"))
        .token(&t.editor)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "topics": { "add": [6] } }))
        .await;
    response.assert_ok();
    let written = response.json();
    assert_eq!(written["version"], version.as_str());
    assert_eq!(
        get(&app, &t.editor, "/resources/posts/records/2").await["version"],
        version.as_str()
    );
    let response = app
        .patch(format!("{API}/resources/posts/records/2"))
        .token(&t.editor)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "title": "Second (again)", "topics": { "remove": [6] } }))
        .await;
    response.assert_ok();
    let next = response.json()["version"].as_str().expect("a version").to_owned();
    assert_eq!(
        get(&app, &t.editor, "/resources/posts/records/2").await["version"],
        next.as_str()
    );
    // The old version is stale now.
    let response = app
        .patch(format!("{API}/resources/posts/records/2"))
        .token(&t.editor)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "topics": { "add": [6] } }))
        .await;
    response.assert_status(409);
    assert_eq!(links(&app, 2).await, [1, 12]);
}

// --- Hooks ------------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn hooks_get_the_parent_and_the_keys_actually_changed(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // 1 is already attached and 999 doesn't exist (as a remove): neither reaches a hook.
    let response = patch(
        &app,
        &t.admin,
        "/resources/posts/records/1",
        json!({ "topics": { "add": [1, 6], "remove": [3, 999] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(
        hook_log(&app).await,
        [
            ("attached".to_owned(), 1, "topics".to_owned(), "[6]".to_owned()),
            ("detached".to_owned(), 1, "topics".to_owned(), "[3]".to_owned()),
        ]
    );
}

#[laravel::test(app = app)]
async fn a_hook_error_rolls_back_the_links_and_their_audit_rows(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = patch(
        &app,
        &t.admin,
        "/resources/posts/records/2",
        json!({ "title": "Kept?", "topics": { "add": [6, 13] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(response.json()["error"]["message"], "Topic 13 can't be linked.");
    let response = patch(
        &app,
        &t.admin,
        "/resources/posts/records/2",
        json!({ "topics": { "remove": [12] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(response.json()["error"]["message"], "Topic 12 stays.");
    assert_eq!(links(&app, 2).await, [1, 12]);
    assert_eq!(
        get(&app, &t.admin, "/resources/posts/records/2").await["data"]["title"],
        "Second"
    );
    for event in ["relation.attached", "relation.detached", "resource.updated"] {
        assert!(ids(&audit(&app, &t.admin, event, "posts").await).is_empty(), "{event}");
    }
    assert!(hook_log(&app).await.is_empty());
}

// --- inspect ------------------------------------------------------------------------------------------

/// `inspect`'s write flags for a many field come from the eligibility gate (`create` → `Create`, `update` →
/// `Set`), and its relation line prints the gate's verdict per operation and the approval rule: the
/// agent `bot` writes posts' topics, the agent `nowrite` updates posts but not their topics, and the
/// service `svc` can't read the topics' key (no plan, so the field is absent and nothing is writable).
#[laravel::test(app = app)]
async fn inspect_takes_many_write_flags_from_the_one_gate(app: Application) {
    seed(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let actor = |id: &str, kind: ActorKind, role: &str| Actor::new(id, kind).roles([role]);
        let field = |report: &Value| {
            report["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .find(|field| field["name"] == "topics")
                .cloned()
        };
        let line = |report: &Value| {
            report["relations"]
                .as_array()
                .expect("relation lines")
                .iter()
                .find(|line| line["field"] == "topics")
                .cloned()
                .unwrap_or_else(|| panic!("no topics line: {report}"))
        };

        let bot = backroom::inspect::inspect(&rt, "posts", actor("agent:bot", ActorKind::Agent, "bot"))
            .await
            .expect("inspect");
        let topics = field(&bot).expect("bot reads topics");
        assert_eq!(topics["write_on_create"], true, "{topics}");
        assert_eq!(topics["write_on_update"], true, "{topics}");
        let topics = line(&bot);
        assert_eq!(topics["mode"], "field", "{topics}");
        assert_eq!(
            topics["writes"],
            json!({ "create": true, "set": true, "attach": true }),
            "{topics}"
        );
        assert_eq!(topics["approval"], Value::Null, "{topics}");
        let text = backroom::inspect::render(&bot);
        assert!(text.contains("writes create, set, attach/detach"), "{text}");
        assert!(text.contains("no approval"), "{text}");

        let nowrite = backroom::inspect::inspect(&rt, "posts", actor("agent:nowrite", ActorKind::Agent, "nowrite"))
            .await
            .expect("inspect");
        let topics = field(&nowrite).expect("nowrite reads topics");
        assert_eq!(topics["write_on_create"], false, "{topics}");
        assert_eq!(topics["write_on_update"], false, "{topics}");
        assert_eq!(
            line(&nowrite)["writes"],
            json!({ "create": false, "set": false, "attach": false })
        );
        let text = backroom::inspect::render(&nowrite);
        assert!(text.contains("writes nothing"), "{text}");

        let service = backroom::inspect::inspect(&rt, "posts", actor("service:sync", ActorKind::Service, "svc"))
            .await
            .expect("inspect");
        assert!(field(&service).is_none(), "an absent field isn't listed: {service}");
        let topics = line(&service);
        assert_eq!(topics["available"], false, "{topics}");
        assert_eq!(
            topics["writes"],
            json!({ "create": false, "set": false, "attach": false }),
            "{topics}"
        );
    })
    .await;
}

// --- regressions ----------------------------------------------------------------------------------------

/// Renames post `id` (outside the kernel).
async fn retitle(app: &Application, id: i64, title: &'static str) {
    app.scope(async move || {
        laravel::db::table("m16_posts")
            .filter(laravel::db::col("id").eq(id))
            .update(Values::new().set("title", title.to_owned()))
            .await
    })
    .await
    .expect("retitle");
}

/// A delta-only PATCH runs the resource's write validator, with the stored parent as the
/// effective row: a closed post refuses its link edits too. Either way no column is written and no
/// `resource.updated` row is.
#[laravel::test(app = app)]
async fn a_delta_only_update_runs_the_write_validator_on_the_stored_parent(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    retitle(&app, 2, "Closed").await;
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [6] } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["error"]["message"],
        "Closed posts can't change.",
        "{}",
        response.text()
    );
    assert_eq!(links(&app, 2).await, [1, 12]);
    assert!(audit(&app, &t.admin, "relation.attached", "posts").await.is_empty());
    assert!(hook_log(&app).await.is_empty());

    retitle(&app, 2, "Second").await;
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "topics": { "add": [6] } }),
    )
    .await;
    response.assert_ok();
    assert_eq!(links(&app, 2).await, [1, 6, 12]);
    assert!(audit(&app, &t.admin, "resource.updated", "posts").await.is_empty());
}

/// A PATCH whose many-field entries all ask for nothing is a no-op: no store write and no
/// `resource.updated` row.
#[laravel::test(app = app)]
async fn a_patch_of_only_empty_deltas_is_a_no_op(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let before = get(&app, &t.editor, "/resources/posts/records/2").await;
    for body in [
        json!({ "topics": {} }),
        json!({ "topics": { "add": [], "remove": [] } }),
    ] {
        let response = patch(&app, &t.editor, "/resources/posts/records/2", body.clone()).await;
        response.assert_ok();
        assert_eq!(response.json()["version"], before["version"], "{body}");
    }
    assert_eq!(links(&app, 2).await, [1, 12]);
    assert!(audit(&app, &t.admin, "resource.updated", "posts").await.is_empty());
    // A closed post refuses it like any other edit.
    retitle(&app, 2, "Closed").await;
    let response = patch(&app, &t.editor, "/resources/posts/records/2", json!({ "topics": {} })).await;
    response.assert_status(422);
}

/// A key that can't bind to the target's key type is a shape error on its field, apart
/// from the unavailable key's `422`; cardinality is counted as sent, before duplicates collapse.
#[laravel::test(app = app)]
async fn an_unbindable_key_is_a_shape_error_not_an_unavailable_one(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    for body in [
        json!({ "topics": { "add": ["x"] } }),
        json!({ "topics": { "add": ["01"] } }),
        json!({ "topics": { "remove": [1.5] } }),
    ] {
        let response = patch(&app, &t.editor, "/resources/posts/records/2", body.clone()).await;
        response.assert_status(422);
        assert_eq!(
            error(&response)["error"]["fields"],
            json!({ "topics": ["Each key must be a whole number."] }),
            "{body}: {}",
            response.text()
        );
    }
    let repeated = vec![6; 101];
    let response = patch(
        &app,
        &t.editor,
        "/resources/posts/records/2",
        json!({ "topics": { "add": repeated } }),
    )
    .await;
    response.assert_status(422);
    assert_eq!(links(&app, 2).await, [1, 12]);
}

// --- more regressions --------------------------------------------------------------------------------

/// A PATCH that carries only relation deltas (empty ones included) never runs the
/// server values: a `set_on_save` callback that would fail isn't invoked and the relation edit
/// succeeds. The write validator still runs.
#[laravel::test(app = app)]
async fn a_relation_only_patch_skips_set_on_save_and_keeps_the_validator(app: Application) {
    use std::sync::atomic::Ordering;
    let t = tokens(&app).await;
    app.scope(async || {
        insert("m16_articles", vec![Values::new().set("title", "Plain".to_owned())]).await;
        let ink = |name: &str| Values::new().set("name", name.to_owned()).set("featured", false);
        insert("m16_tags", vec![ink("black"), ink("red")]).await;
    })
    .await;
    let inked = |app: &Application| {
        let app = app.clone();
        async move {
            common::count(
                &app,
                "SELECT COUNT(*) FROM article_tag WHERE article_id = 1 AND tag_id = 2",
            )
            .await
        }
    };
    for body in [json!({ "inks": { "add": [2] } }), json!({ "inks": { "add": [] } })] {
        STAMPED.store(false, Ordering::SeqCst);
        VALIDATED.store(false, Ordering::SeqCst);
        let response = patch(&app, &t.admin, "/resources/stamps/records/1", body.clone()).await;
        response.assert_ok();
        assert!(!STAMPED.load(Ordering::SeqCst), "set_on_save ran for {body}");
        assert!(VALIDATED.load(Ordering::SeqCst), "the validator ran for {body}");
        assert_eq!(inked(&app).await, 1, "{body}");
    }
    // A body without relation deltas still runs it (and here, fails on it).
    let response = patch(&app, &t.admin, "/resources/stamps/records/1", json!({})).await;
    response.assert_status(422);
    assert!(STAMPED.load(Ordering::SeqCst));
}

#[laravel::test(app = app)]
async fn writable_many_fields_are_shown_on_create_and_edit_forms_in_manifest(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let manifest = get(&app, &t.editor, "/schema").await;
    let posts = manifest["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slug"] == "posts")
        .expect("posts resource");
    let topics = posts["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["x-admin"]["name"] == "topics")
        .expect("topics field");
    assert_eq!(topics["x-admin"]["writable_on_create"], true);
    assert_eq!(topics["x-admin"]["writable_on_update"], true);
    assert!(
        topics["x-admin"].get("hide_on_create").is_none(),
        "writable field-mode many relation must not stay hidden on create: {topics}"
    );
    assert!(
        topics["x-admin"].get("hide_on_update").is_none(),
        "writable field-mode many relation must not stay hidden on update: {topics}"
    );
    // An actor without write access on the many field keeps it hidden on forms.
    let reader_manifest = get(&app, &t.nowrite, "/schema").await;
    let reader_posts = reader_manifest["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slug"] == "posts")
        .expect("posts resource");
    let reader_topics = reader_posts["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["x-admin"]["name"] == "topics")
        .expect("topics field");
    assert_eq!(reader_topics["x-admin"]["hide_on_create"], true);
    assert_eq!(reader_topics["x-admin"]["hide_on_update"], true);
}
