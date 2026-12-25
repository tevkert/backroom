//! The relation built-ins `@attach.<rel>` / `@detach.<rel>` through the action
//! `RequestChecks`, their surfaces and the relation route's `row_actions`
//! The planner in `RequestChecks` (replay first), the parent's
//! `404` and the operation's `403`, readiness for `@attach`, the detach oracle and
//! the tab's Detach, plus live records only (`BuiltinOp::is_trashed`) and authorization on HTTP,
//! MCP and `Acting` for a person, an agent and a service.
//!
//! The CLI is a client of the Bearer API: `backroom attach|detach` posts the action route's body
//! asserted here with tokens (`backroom-cli`'s own tests pin the forwarding and the dry-run text).
//! The concurrent `@attach` / `@detach` race is in `tests/m16_races.rs`, on a file database.

use crate::common;

use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsToMany, join_row, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// A post of a tenant (`editor`, `nowrite` see tenant 1 only), with topics.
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
const WRITERS: [&str; 5] = ["admin", "editor", "svc", "bot", "feed"];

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
                ["editor", "nowrite"],
                Ops::READ | Ops::WRITE,
                field(Post::tenant_id).eq(1),
            )
            .allow(["viewer"], Ops::READ)
            .allow(["svc", "bot", "feed"], Ops::READ | Ops::WRITE)
    }
}

/// A topic: `hidden` ones are outside everyone's `List` but admins'; `blue` is listable but not
/// openable (`Get`) for the non-admin roles, so it's visible and not eligible. The service `svc`
/// can't read the key (no plan at all).
#[model(table = "m16_topics")]
#[derive(Admin)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    pub hidden: bool,
    pub deleted_at: Option<Timestamp>,
}

const TOPIC_ROLES: [&str; 6] = ["editor", "viewer", "svc", "bot", "feed", "nowrite"];

#[backroom::resource]
impl ModelResource for Topic {
    fn fields(f: &mut Fields<Self>) {
        f.field(Topic::id)
            .read_roles(["admin", "editor", "viewer", "bot", "feed", "nowrite"]);
        f.field(Topic::name).searchable(true);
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

/// A folder that goes to trash, with topics: relation built-ins act on live folders only.
#[model(table = "m16_folders")]
#[derive(Admin)]
pub struct Folder {
    pub id: i64,
    pub title: String,
    pub deleted_at: Option<Timestamp>,
    #[belongs_to_many(table = "folder_topic")]
    pub topics: BelongsToMany<Topic>,
}

#[backroom::resource]
impl ModelResource for Folder {
    fn fields(f: &mut Fields<Self>) {
        f.many(Folder::topics).as_tab();
    }
}

/// A product whose categories' join row holds data (`position`): its detach is destructive.
#[model(table = "m16_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    #[belongs_to_many]
    pub categories: BelongsToMany<Category, Placement>,
}

#[model(table = "m16_categories")]
#[derive(Admin)]
pub struct Category {
    pub id: i64,
    pub name: String,
}

#[join_row(table = "category_product")]
pub struct Placement {
    #[default]
    pub position: i32,
    pub created_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.many(Product::categories).as_tab();
    }
}

#[backroom::resource]
impl ModelResource for Category {}

/// A locker with text-keyed badges. Agents read the title but can't
/// write it: the only field the bot writes is the many field `badges`, and an agent of `nowrite`
/// writes none.
#[model(table = "m16_lockers")]
#[derive(Admin)]
pub struct Locker {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "badge_locker")]
    pub badges: BelongsToMany<Badge>,
}

#[backroom::resource]
impl ModelResource for Locker {
    fn fields(f: &mut Fields<Self>) {
        f.field(Locker::id);
        f.field(Locker::title).write_roles(["admin"]);
        f.many(Locker::badges).write_roles(["admin", "bot"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot", "nowrite"], Ops::READ | Ops::WRITE)
    }
}

/// A badge, keyed by its text `code` (`"001"` and `"1"` are two badges).
#[model(table = "m16_badges")]
#[derive(Admin)]
pub struct Badge {
    #[key]
    pub code: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Badge {
    fn fields(f: &mut Fields<Self>) {
        f.field(Badge::code);
        f.field(Badge::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot", "nowrite"], Ops::READ)
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16-builtins")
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
///
/// Posts: 1 First (tenant 1) → 1, 2, 3, 4, 5; 2 Second (1) → 1; 3 Third (2) → 1.
/// Folders: 1 Live → 1; 2 Binned (in trash) → 1.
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
            ],
        )
        .await;
        let post = |title: &str, tenant: i64| Values::new().set("title", title.to_owned()).set("tenant_id", tenant);
        insert("m16_posts", vec![post("First", 1), post("Second", 1), post("Third", 2)]).await;
        let links = [(1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (3, 1)];
        insert(
            "post_topic",
            links
                .iter()
                .map(|(post, topic)| Values::new().set("post_id", *post).set("topic_id", *topic))
                .collect(),
        )
        .await;
        let folder = |title: &str, deleted: bool| {
            Values::new()
                .set("title", title.to_owned())
                .set("deleted_at", deleted.then_some(trashed))
        };
        insert("m16_folders", vec![folder("Live", false), folder("Binned", true)]).await;
        insert(
            "folder_topic",
            vec![
                Values::new().set("folder_id", 1_i64).set("topic_id", 1_i64),
                Values::new().set("folder_id", 2_i64).set("topic_id", 1_i64),
            ],
        )
        .await;
    })
    .await;
}

struct Tokens {
    admin: String,
    editor: String,
    viewer: String,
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
        nowrite: common::token(app, "user:nowrite", ActorKind::Human, &["nowrite"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["bot"]).await,
        nowrite_bot: common::token(app, "agent:nowrite", ActorKind::Agent, &["nowrite"]).await,
        service: common::token(app, "service:sync", ActorKind::Service, &["svc"]).await,
        feed: common::token(app, "service:feed", ActorKind::Service, &["feed"]).await,
    }
}

/// `POST …/actions/@<op>.<rel>` (or its `/dry-run`) on one post.
#[allow(clippy::too_many_arguments)] // The request's parts, spelled out at each call.
async fn builtin(
    app: &Application,
    token: &str,
    slug: &str,
    action: &str,
    id: &str,
    ids: Value,
    key: Option<&str>,
    dry: bool,
) -> TestResponse {
    let mut body = json!({ "target_ids": [id], "input": { "ids": ids } });
    if let Some(key) = key {
        body["idempotency_key"] = key.into();
    }
    let path = format!("{API}/resources/{slug}/actions/%40{action}");
    let path = if dry { format!("{path}/dry-run") } else { path };
    app.post(path).token(token).json(body).await
}

async fn attach(app: &Application, token: &str, id: &str, ids: Value) -> TestResponse {
    builtin(app, token, "posts", "attach.topics", id, ids, None, false).await
}

async fn detach(app: &Application, token: &str, id: &str, ids: Value) -> TestResponse {
    builtin(app, token, "posts", "detach.topics", id, ids, None, false).await
}

async fn dry(app: &Application, token: &str, action: &str, id: &str, ids: Value) -> TestResponse {
    builtin(app, token, "posts", action, id, ids, None, true).await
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
async fn links(app: &Application, table: &'static str, parent: &'static str, id: i64) -> Vec<i64> {
    app.scope(async move || {
        let rows = laravel::db::table(table)
            .select(["topic_id"])
            .filter(laravel::db::col(parent).eq(id))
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

async fn post_links(app: &Application, post: i64) -> Vec<i64> {
    links(app, "post_topic", "post_id", post).await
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

/// Every `relation.*` audit row about posts.
async fn relation_rows(app: &Application, admin: &str) -> Vec<Value> {
    let mut rows = audit(app, admin, "relation.attached", "posts").await;
    rows.extend(audit(app, admin, "relation.detached", "posts").await);
    rows
}

/// The ids an `ok` relation audit row stored, per row.
fn ids(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .filter(|row| row["outcome"] == "ok")
        .map(|row| row["after"]["ids"].clone())
        .collect()
}

async fn approvals_count(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_approvals").await
}

async fn ledger_count(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_action_keys").await
}

fn tool<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name)
}

/// Calls MCP tool `name` and returns the raw `result` (with `isError` and `structuredContent`).
async fn mcp_raw(app: &Application, token: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

/// A successful MCP reply, checked against the tool's published output schema.
fn valid(tools: &[Value], name: &str, result: &Value) -> Value {
    assert_ne!(result["isError"], true, "{name} failed: {result}");
    let schema = &tool(tools, name).unwrap_or_else(|| panic!("{name} is listed"))["outputSchema"];
    assert_eq!(schema["type"], "object", "{name}: {schema}");
    let validator = jsonschema::validator_for(schema).unwrap_or_else(|error| panic!("{name}: {error}\n{schema}"));
    let structured = &result["structuredContent"];
    let errors: Vec<String> = validator
        .iter_errors(structured)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{name}: {errors:?}\n{structured}\n{schema}");
    structured.clone()
}

const UNAVAILABLE: &str = "Some of these items aren't available.";

// --- The planner in `RequestChecks` ----------------------------------------------------------------

#[laravel::test(app = app)]
async fn attach_and_detach_write_links_and_answer_what_changed(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = attach(&app, &t.editor, "2", json!([6, 3, 1])).await;
    response.assert_ok();
    let reply = response.json();
    assert_eq!(reply["status"], "completed", "{reply}");
    assert_eq!(
        reply["result"],
        json!({ "attached": [3, 6], "detached": [], "unchanged": [1] })
    );
    assert_eq!(post_links(&app, 2).await, [1, 3, 6]);
    let response = detach(&app, &t.editor, "2", json!([1, 6, 999])).await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"],
        json!({ "attached": [], "detached": [1, 6], "unchanged": [] })
    );
    assert_eq!(post_links(&app, 2).await, [3]);
    let attached = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(ids(&attached), [json!([3, 6])]);
    assert_eq!(attached[0]["subject_id"], "2");
    assert_eq!(attached[0]["actor_id"], "user:editor");
    assert_eq!(
        ids(&audit(&app, &t.admin, "relation.detached", "posts").await),
        [json!([1, 6])]
    );
    assert_eq!(approvals_count(&app).await, 0);
}

#[laravel::test(app = app)]
async fn no_op_attaches_and_detaches_answer_200_with_no_write_approval_audit_or_claim(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // 1 is attached already; 6 isn't attached, 999 doesn't exist, 4 is hidden from the editor.
    let response = builtin(
        &app,
        &t.editor,
        "posts",
        "attach.topics",
        "2",
        json!([1]),
        Some("noop-1"),
        false,
    )
    .await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"],
        json!({ "attached": [], "detached": [], "unchanged": [1] })
    );
    let response = builtin(
        &app,
        &t.editor,
        "posts",
        "detach.topics",
        "2",
        json!([6, 999, 4]),
        Some("noop-2"),
        false,
    )
    .await;
    response.assert_ok();
    // Projected for the caller: keys it can't see are dropped, with no count.
    assert_eq!(
        response.json()["result"],
        json!({ "attached": [], "detached": [], "unchanged": [6] })
    );
    assert_eq!(post_links(&app, 2).await, [1]);
    assert!(relation_rows(&app, &t.admin).await.is_empty());
    assert_eq!(approvals_count(&app).await, 0);
    // No ledger claim: a no-op holds no key.
    assert_eq!(ledger_count(&app).await, 0);

    // Their dry runs: the usual dry-run object with `approval: null` and empty lists.
    for (action, ids, unchanged) in [("attach.topics", json!([1]), 1), ("detach.topics", json!([6, 999]), 2)] {
        let response = dry(&app, &t.editor, action, "2", ids).await;
        response.assert_ok();
        let dry = response.json();
        assert_eq!(dry["status"], "dry_run", "{dry}");
        assert_eq!(dry["approval"], Value::Null);
        assert_eq!(dry["queued"], Value::Null);
        assert_eq!(dry["targets"]["matched"], 1);
        assert_eq!(dry["targets"]["runnable"], 1);
        assert_eq!(dry["targets"]["titles"], json!(["Second"]));
        assert_eq!(
            dry["changes"],
            json!([{ "id": "2", "relations": { "topics": { "attach": [], "detach": [], "unchanged": unchanged } } }]),
            "{action}"
        );
    }
}

#[laravel::test(app = app)]
async fn a_dry_run_lists_the_planned_links_with_titles(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = dry(&app, &t.editor, "attach.topics", "2", json!([3, 6, 1, 3])).await;
    response.assert_ok();
    let dry = response.json();
    assert_eq!(
        dry["changes"],
        json!([{ "id": "2", "relations": { "topics": {
            "attach": [{ "id": 3, "title": "green" }, { "id": 6, "title": "six" }],
            "detach": [],
            "unchanged": 1
        } } }])
    );
    assert_eq!(dry["changes_hidden"], 0);
    // Nothing was written or audited.
    assert_eq!(post_links(&app, 2).await, [1]);
    assert!(relation_rows(&app, &t.admin).await.is_empty());
}

#[laravel::test(app = app)]
async fn an_unavailable_attach_is_one_422_in_both_modes(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let mut bodies = Vec::new();
    // hidden (not listable), nonexistent, trashed, and visible but not openable (`blue`).
    for key in [4, 999, 5, 2] {
        for dry_run in [false, true] {
            let response = builtin(
                &app,
                &t.editor,
                "posts",
                "attach.topics",
                "2",
                json!([3, key]),
                None,
                dry_run,
            )
            .await;
            response.assert_status(422);
            bodies.push(error(&response));
        }
    }
    assert_eq!(
        bodies[0],
        json!({
            "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                "key": "error.validation_failed",
                "params": {},
                "fields": { "ids": [UNAVAILABLE] },
                "field_keys": { "ids": [{ "key": "rule.items_unavailable", "params": {} }] }
            }
        })
    );
    for body in &bodies[1..] {
        assert_eq!(body, &bodies[0], "byte-identical");
    }
    assert_eq!(post_links(&app, 2).await, [1]);
    assert!(relation_rows(&app, &t.admin).await.is_empty());
}

#[laravel::test(app = app)]
async fn malformed_input_is_422_and_keys_are_typed_as_the_target_key(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let too_many: Vec<i64> = (1000..1101).collect();
    for input in [
        json!({}),
        json!({ "ids": [] }),
        json!({ "ids": 3 }),
        json!({ "ids": [{ "id": 3 }] }),
        json!({ "ids": ["x"] }),
        json!({ "ids": too_many }),
        json!({ "ids": [3], "extra": true }),
    ] {
        let response = app
            .post(format!("{API}/resources/posts/actions/%40attach.topics"))
            .token(&t.editor)
            .json(json!({ "target_ids": ["2"], "input": input.clone() }))
            .await;
        response.assert_status(422);
        assert!(
            error(&response)["error"]["fields"].is_object(),
            "{input}: {}",
            response.text()
        );
    }
    // Exactly one record.
    let response = app
        .post(format!("{API}/resources/posts/actions/%40attach.topics"))
        .token(&t.editor)
        .json(json!({ "target_ids": ["1", "2"], "input": { "ids": [3] } }))
        .await;
    response.assert_status(422);
    // `"3"` is the integer key 3.
    let response = attach(&app, &t.editor, "2", json!(["3"])).await;
    response.assert_ok();
    assert_eq!(response.json()["result"]["attached"], json!([3]));
    // Idempotency keys are 1–128 characters, whatever the policy.
    for key in [String::new(), "k".repeat(129)] {
        let response = builtin(
            &app,
            &t.editor,
            "posts",
            "attach.topics",
            "2",
            json!([6]),
            Some(&key),
            false,
        )
        .await;
        response.assert_status(422);
        assert!(error(&response)["error"]["fields"]["idempotency_key"].is_array());
    }
    assert_eq!(post_links(&app, 2).await, [1, 3]);
}

#[laravel::test(app = app)]
async fn replay_comes_first_and_the_hash_covers_the_canonical_ids(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let first = builtin(
        &app,
        &t.editor,
        "posts",
        "attach.topics",
        "2",
        json!([6, 3, 3]),
        Some("k1"),
        false,
    )
    .await;
    first.assert_ok();
    assert_eq!(first.json()["result"]["attached"], json!([3, 6]));
    let attached = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(attached.len(), 1);
    // The claim committed with the pivot rows: `done:<audit id>`.
    let receipt = app
        .scope(async || {
            laravel::db::table("backroom_action_keys")
                .select(["receipt"])
                .into_query()
                .select()
                .await?
                .iter()
                .map(|row| row.try_get::<String>(0))
                .collect::<laravel::Result<Vec<_>>>()
        })
        .await
        .expect("receipts");
    assert_eq!(
        receipt,
        [format!("done:{}", attached[0]["id"].as_str().expect("an audit id"))]
    );

    // The same request, ids reordered and deduplicated: the stored receipt (`already_ran`),
    // with no second write, even now that both keys are attached (no no-op answer first).
    for ids in [json!([3, 6]), json!(["6", 3])] {
        let again = builtin(&app, &t.editor, "posts", "attach.topics", "2", ids, Some("k1"), false).await;
        again.assert_status(409);
        assert_eq!(again.json()["error"]["code"], "already_ran", "{}", again.text());
    }
    // The same key with different ids is the key ledger's `409 conflict`.
    let other = builtin(
        &app,
        &t.editor,
        "posts",
        "attach.topics",
        "2",
        json!([3]),
        Some("k1"),
        false,
    )
    .await;
    other.assert_status(409);
    assert_eq!(other.json()["error"]["code"], "conflict", "{}", other.text());
    assert_eq!(post_links(&app, 2).await, [1, 3, 6]);
    assert_eq!(audit(&app, &t.admin, "relation.attached", "posts").await.len(), 1);
    assert_eq!(ledger_count(&app).await, 1);
}

// --- The parent's 404, the operation's 403 ----------------------------------------------------------

#[laravel::test(app = app)]
async fn a_missing_or_out_of_scope_parent_is_404_and_an_operation_denial_is_403(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // Missing, and outside the editor's update scope (tenant 2): the masking 404, in both modes.
    for id in ["999", "3"] {
        for action in ["attach.topics", "detach.topics"] {
            for dry_run in [false, true] {
                let response = builtin(&app, &t.editor, "posts", action, id, json!([1, 6]), None, dry_run).await;
                response.assert_status(404);
            }
        }
    }
    assert_eq!(post_links(&app, 3).await, [1]);
    assert!(relation_rows(&app, &t.admin).await.is_empty());
    // `viewer` may read posts, not update them: 403, with a denied row (none for its dry run).
    let response = dry(&app, &t.viewer, "attach.topics", "1", json!([6])).await;
    response.assert_status(403);
    assert!(
        relation_rows(&app, &t.admin).await.is_empty(),
        "a dry run audits nothing"
    );
    let response = attach(&app, &t.viewer, "1", json!([6])).await;
    response.assert_status(403);
    let denied = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0]["outcome"], "denied");
    assert_eq!(denied[0]["actor_id"], "user:viewer");
    assert!(
        denied[0]["after"].get("ids").is_none(),
        "denials store no ids: {}",
        denied[0]
    );
    let response = detach(&app, &t.viewer, "1", json!([1])).await;
    response.assert_status(403);
    assert_eq!(audit(&app, &t.admin, "relation.detached", "posts").await.len(), 1);
    assert_eq!(post_links(&app, 1).await, [1, 2, 3, 4, 5]);
}

// --- Readiness ----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn attach_on_an_unverified_pivot_is_503_in_run_and_dry_run(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    for dry_run in [false, true] {
        let response = builtin(
            &app,
            &t.admin,
            "sketches",
            "attach.topics",
            "1",
            json!([1]),
            None,
            dry_run,
        )
        .await;
        response.assert_status(503);
        assert_eq!(response.json()["error"]["code"], "unavailable");
    }
}

// --- The detach oracle --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn detaching_an_attached_ineligible_key_reads_as_detaching_an_absent_one(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `blue` (2) is linked to post 1 and visible to the editor, but not eligible.
    let attached_run = detach(&app, &t.editor, "1", json!([2])).await;
    attached_run.assert_ok();
    let attached_dry = dry(&app, &t.editor, "detach.topics", "1", json!([2])).await;
    attached_dry.assert_ok();
    assert_eq!(post_links(&app, 1).await, [1, 2, 3, 4, 5]);
    // Now unlink it outside backroom, and ask again.
    app.scope(async || {
        laravel::db::table("post_topic")
            .filter(laravel::db::col("post_id").eq(1_i64) & laravel::db::col("topic_id").eq(2_i64))
            .delete()
            .await
    })
    .await
    .expect("unlinked");
    let absent_run = detach(&app, &t.editor, "1", json!([2])).await;
    absent_run.assert_ok();
    let absent_dry = dry(&app, &t.editor, "detach.topics", "1", json!([2])).await;
    absent_dry.assert_ok();
    assert_eq!(attached_run.text(), absent_run.text(), "byte-identical replies");
    assert_eq!(attached_dry.text(), absent_dry.text(), "byte-identical dry runs");
    assert_eq!(absent_dry.json()["approval"], Value::Null);
    assert!(relation_rows(&app, &t.admin).await.is_empty());
    assert_eq!(approvals_count(&app).await, 0);
}

// --- Tab Detach -----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_relation_route_offers_detach_on_attached_eligible_rows_only(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let page = get(&app, &t.editor, "/resources/posts/records/1/relations/topics").await;
    // The editor sees 1, 2 and 3; `blue` (2) is attached and visible, but not eligible.
    assert_eq!(
        page["row_actions"],
        json!({ "1": { "@detach.topics": null }, "2": {}, "3": { "@detach.topics": null } }),
        "{page}"
    );
    // A reader who may not detach gets no detach on any row.
    let page = get(&app, &t.viewer, "/resources/posts/records/1/relations/topics").await;
    assert_eq!(page["row_actions"], json!({ "1": {}, "2": {}, "3": {} }), "{page}");
    let page = get(&app, &t.nowrite, "/resources/posts/records/1/relations/topics").await;
    assert_eq!(page["row_actions"], json!({ "1": {}, "2": {}, "3": {} }), "{page}");
    // An admin may detach every row it sees.
    let page = get(&app, &t.admin, "/resources/posts/records/1/relations/topics").await;
    let row_actions = page["row_actions"].as_object().expect("row actions");
    assert!(
        row_actions
            .values()
            .all(|names| names == &json!({ "@detach.topics": null })),
        "{page}"
    );
}

/// The people one may view the panel as (the session's impersonation needs their rows).
struct People {
    store: ModelStore<common::User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<common::User>;

    fn slug(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "People"
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        let admin = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if admin { Access::Allow } else { Access::Deny }) })
    }
}

fn view_as_app(writes: bool) -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People {
                store: ModelStore::read_only(people_fields()),
            })
            .impersonation::<common::User>(|i| i.auth_key(common::User::id).roles(["admin"]).writes(writes)),
    )
    .create()
}

fn read_only_view_app() -> Application {
    view_as_app(false)
}

fn writing_view_app() -> Application {
    view_as_app(true)
}

/// Post 1's relation page and its record, as an admin's session sees them while viewing the panel as
/// an editor.
async fn post_viewed_as_editor(app: &Application) -> (Value, Value) {
    const SESSION: &str = "/admin/api/v2";
    let admin = common::user(app, "lena-16@example.com", "admin").await;
    let editor = common::user(app, "ed-16@example.com", "editor").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let identity = |response: &TestResponse| response.json()["identity"].as_str().map(str::to_owned);
    let schema = app.get(format!("{SESSION}/schema")).with_cookies_from(&login).await;
    let started = app
        .post(format!("{SESSION}/impersonation"))
        .with_cookies_from(&login)
        .header("sec-fetch-site", "same-origin")
        .header("x-backroom-identity", identity(&schema).expect("identity"))
        .json(json!({ "record_id": editor.id.to_string() }))
        .await;
    started.assert_ok();
    let current = identity(&started).expect("new identity");
    let login = &login;
    let read = |path: &'static str| {
        let current = current.clone();
        async move {
            let response = app
                .get(format!("{SESSION}{path}"))
                .with_cookies_from(login)
                .header("x-backroom-identity", current)
                .await;
            response.assert_ok();
            response.json()
        }
    };
    (
        read("/resources/posts/records/1/relations/topics").await,
        read("/resources/posts/records/1").await,
    )
}

#[laravel::test(app = read_only_view_app)]
async fn a_read_only_view_offers_no_relation_write(app: Application) {
    seed(&app).await;
    let (page, record) = post_viewed_as_editor(&app).await;
    assert_eq!(page["row_actions"], json!({ "1": {}, "2": {}, "3": {} }), "{page}");
    let topics = &record["relations"]["topics"];
    assert_eq!(
        (&topics["can_edit"], &topics["can_attach"], &topics["can_detach"]),
        (&json!(false), &json!(false), &json!(false)),
        "{record}"
    );
}

#[laravel::test(app = writing_view_app)]
async fn a_writing_view_offers_the_viewed_persons_relation_writes(app: Application) {
    seed(&app).await;
    let (page, record) = post_viewed_as_editor(&app).await;
    let topics = &record["relations"]["topics"];
    assert_eq!(
        (&topics["can_edit"], &topics["can_attach"], &topics["can_detach"]),
        (&json!(true), &json!(true), &json!(true)),
        "{record}"
    );
    assert_eq!(
        page["row_actions"],
        json!({ "1": { "@detach.topics": null }, "2": {}, "3": { "@detach.topics": null } }),
        "{page}"
    );
}

// --- Live records only, placement and side effects -----------------------------------------------------

#[laravel::test(app = app)]
async fn relation_builtins_act_on_live_records_only(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // A folder in trash: the masking 404, in both modes.
    for action in ["attach.topics", "detach.topics"] {
        for dry_run in [false, true] {
            let response = builtin(&app, &t.admin, "folders", action, "2", json!([3]), None, dry_run).await;
            response.assert_status(404);
        }
    }
    assert_eq!(links(&app, "folder_topic", "folder_id", 2).await, [1]);
    // A live one.
    let response = builtin(&app, &t.admin, "folders", "attach.topics", "1", json!([3]), None, false).await;
    response.assert_ok();
    assert_eq!(links(&app, "folder_topic", "folder_id", 1).await, [1, 3]);
    // The record's actions: the relation built-ins on the live record, the trash built-ins on the
    // trashed one.
    let live = get(&app, &t.admin, "/resources/folders/records/1").await;
    let actions = live["actions"].as_object().expect("actions");
    assert!(actions.contains_key("@attach.topics"), "{live}");
    assert!(actions.contains_key("@detach.topics"), "{live}");
    assert!(!actions.contains_key("@restore"), "{live}");
    let trashed = get(&app, &t.admin, "/resources/folders/records/2?trashed=with").await;
    let actions = trashed["actions"].as_object().expect("actions");
    assert!(actions.contains_key("@restore"), "{trashed}");
    assert!(!actions.contains_key("@attach.topics"), "{trashed}");
    assert!(!actions.contains_key("@detach.topics"), "{trashed}");
    // A trashed row on a list offers the trash built-ins only.
    let list = get(&app, &t.admin, "/resources/folders?trashed=only").await;
    assert_eq!(
        list["row_actions"]["2"],
        json!({ "@restore": null, "@force_delete": null }),
        "{list}"
    );
}

#[laravel::test(app = app)]
async fn relation_builtins_have_no_placement_and_a_detach_of_a_data_pivot_is_destructive(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let schema = get(&app, &t.admin, "/schema").await;
    let actions = |slug: &str| -> Vec<Value> {
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|res| res["slug"] == slug)
            .expect(slug)["actions"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let find = |list: &[Value], name: &str| list.iter().find(|action| action["name"] == name).cloned();
    let posts = actions("posts");
    let attach = find(&posts, "@attach.topics").expect("@attach.topics");
    assert_eq!(attach["placement"], json!([]));
    assert_eq!(attach["target"], "single");
    assert_eq!(attach["builtin"], true);
    assert_eq!(attach["label"], "Attach topics");
    assert_eq!(attach["side_effect"], "mutating");
    assert_eq!(attach["input_schema"]["properties"]["ids"]["maxItems"], 100);
    assert_eq!(attach["input_schema"]["properties"]["ids"]["items"]["type"], "integer");
    let detach = find(&posts, "@detach.topics").expect("@detach.topics");
    assert_eq!(detach["side_effect"], "mutating");
    let products = actions("products");
    assert_eq!(
        find(&products, "@attach.categories").expect("@attach.categories")["side_effect"],
        "mutating"
    );
    assert_eq!(
        find(&products, "@detach.categories").expect("@detach.categories")["side_effect"],
        "destructive"
    );
    // One pair per writable relation, whether or not its pivot is ready yet.
    assert!(find(&actions("sketches"), "@attach.topics").is_some());
    // An actor without the write gate isn't offered them.
    let schema = get(&app, &t.nowrite, "/schema").await;
    let posts = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "posts")
        .expect("posts")
        .clone();
    let names: Vec<&str> = posts["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| action["name"].as_str())
        .collect();
    assert!(!names.contains(&"@attach.topics"), "{names:?}");
}

// --- authorization on every surface, for a person, an agent and a service ---------------------------

#[laravel::test(app = app)]
async fn builtins_are_authorized_alike_on_http_and_acting(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // HTTP (and the CLI's body): a person, an agent and a service with the gate.
    attach(&app, &t.editor, "2", json!([3])).await.assert_ok();
    attach(&app, &t.bot, "2", json!([6])).await.assert_ok();
    detach(&app, &t.feed, "2", json!([1])).await.assert_ok();
    assert_eq!(post_links(&app, 2).await, [3, 6]);
    // Without the field's write roles, or without the target key (no plan): 403 for each kind.
    for token in [&t.nowrite, &t.nowrite_bot, &t.service] {
        let response = detach(&app, token, "2", json!([3])).await;
        response.assert_status(403);
        let response = dry(&app, token, "attach.topics", "2", json!([1])).await;
        response.assert_status(403);
    }
    assert_eq!(post_links(&app, 2).await, [3, 6]);
    let denied = audit(&app, &t.admin, "relation.detached", "posts").await;
    assert_eq!(denied.iter().filter(|row| row["outcome"] == "denied").count(), 3);

    // `Acting`: a person, an agent and a service through the kernel API.
    app.scope(async || {
        let panel = backroom::panel().await?;
        let request = |id: &str, ids: Value| ActionRequest::targets([id]).input(json!({ "ids": ids }));
        common::register_token_user("user:7", &["editor"]).await?;
        let person = panel.mint(Token::human(7).role("editor")).await?.acting;
        person
            .resource("posts")
            .run("@attach.topics", request("1", json!([6])))
            .await?;
        let agent = panel.mint(Token::agent("acting-bot").role("bot")).await?.acting;
        agent
            .resource("posts")
            .run("@detach.topics", request("1", json!([6])))
            .await?;
        let service = panel.mint(Token::service("acting-feed").role("feed")).await?.acting;
        let outcome = service
            .resource("posts")
            .run("@attach.topics", request("2", json!([1])))
            .await?;
        let value = serde_json::to_value(&outcome)?;
        assert_eq!(value["result"]["attached"], json!([1]));
        let blind = panel.mint(Token::service("acting-sync").role("svc")).await?.acting;
        let refused = blind
            .resource("posts")
            .run("@attach.topics", request("1", json!([6])))
            .await
            .expect_err("no plan");
        assert_eq!(refused.status(), 403);
        let reader = panel.mint(Token::agent("acting-nowrite").role("nowrite")).await?.acting;
        let refused = reader
            .resource("posts")
            .run("@attach.topics", request("1", json!([6])))
            .await
            .expect_err("not a writer");
        assert_eq!(refused.status(), 403);
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("kernel calls");
    assert_eq!(post_links(&app, 1).await, [1, 2, 3, 4, 5]);
    assert_eq!(post_links(&app, 2).await, [1, 3, 6]);
}

#[laravel::test(app = app)]
async fn mcp_attach_and_detach_tools_map_to_the_builtins(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let editor_agent = common::agent_of(&app, &t.editor).await;
    let tools = common::mcp_tools(&app, &t.bot).await;
    let attach_tool = tool(&tools, "posts_attach").expect("posts_attach");
    let properties = &attach_tool["inputSchema"]["properties"];
    assert_eq!(properties["relation"]["enum"], json!(["topics"]), "{attach_tool}");
    assert_eq!(attach_tool["inputSchema"]["additionalProperties"], false);
    for name in ["id", "relation", "ids", "idempotency_key", "dry_run"] {
        assert!(properties.get(name).is_some(), "{name}: {attach_tool}");
    }
    assert!(tool(&tools, "posts_detach").is_some());
    // No per-action tool for the relation built-ins.
    assert!(
        !tools
            .iter()
            .any(|tool| tool["name"].as_str().is_some_and(|name| name.contains("attach."))),
        "{tools:?}"
    );
    // Run, then dry run: both replies validate against the published output schema.
    let result = mcp_raw(
        &app,
        &t.bot,
        "posts_attach",
        json!({ "id": "2", "relation": "topics", "ids": [6, 3] }),
    )
    .await;
    let reply = valid(&tools, "posts_attach", &result);
    assert_eq!(reply["result"]["attached"], json!([3, 6]), "{reply}");
    let result = mcp_raw(
        &app,
        &t.bot,
        "posts_detach",
        json!({ "id": 2, "relation": "topics", "ids": [3, 999], "dry_run": true }),
    )
    .await;
    let reply = valid(&tools, "posts_detach", &result);
    assert_eq!(reply["status"], "dry_run");
    assert_eq!(
        reply["changes"],
        json!([{ "id": "2", "relations": { "topics": { "attach": [], "detach": [{ "id": 3, "title": "green" }], "unchanged": 1 } } }])
    );
    // A dry run that would change nothing validates too.
    let result = mcp_raw(
        &app,
        &t.bot,
        "posts_detach",
        json!({ "id": "2", "relation": "topics", "ids": [1], "dry_run": true }),
    )
    .await;
    valid(&tools, "posts_detach", &result);
    // A no-op run validates too.
    let result = mcp_raw(
        &app,
        &t.bot,
        "posts_detach",
        json!({ "id": "2", "relation": "topics", "ids": [999] }),
    )
    .await;
    let reply = valid(&tools, "posts_detach", &result);
    assert_eq!(
        reply["result"],
        json!({ "attached": [], "detached": [], "unchanged": [] })
    );
    // Unknown arguments, and an unknown relation, are refused.
    let refused = mcp_raw(
        &app,
        &t.bot,
        "posts_attach",
        json!({ "id": "2", "relation": "topics", "ids": [1], "target_ids": ["2"] }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let refused = mcp_raw(
        &app,
        &t.bot,
        "posts_attach",
        json!({ "id": "2", "relation": "nope", "ids": [1] }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(post_links(&app, 2).await, [1, 3, 6]);

    // An agent without the gate isn't offered the tools, and a call is refused (and audited).
    let tools = common::mcp_tools(&app, &t.nowrite_bot).await;
    assert!(tool(&tools, "posts_attach").is_none());
    let refused = mcp_raw(
        &app,
        &t.nowrite_bot,
        "posts_attach",
        json!({ "id": "1", "relation": "topics", "ids": [6] }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let denied = audit(&app, &t.admin, "relation.attached", "posts").await;
    assert_eq!(denied.iter().filter(|row| row["outcome"] == "denied").count(), 1);
    // A service without the target key: no tools either.
    let tools = common::mcp_tools(&app, &t.service).await;
    assert!(tool(&tools, "posts_attach").is_none());
    // A person (the editor's MCP) and a keyed request.
    let tools = common::mcp_tools(&app, &editor_agent).await;
    let result = mcp_raw(
        &app,
        &editor_agent,
        "posts_attach",
        json!({ "id": "1", "relation": "topics", "ids": [6], "idempotency_key": "mcp-1" }),
    )
    .await;
    valid(&tools, "posts_attach", &result);
    assert_eq!(post_links(&app, 1).await, [1, 2, 3, 4, 5, 6]);
}

#[laravel::test(app = app)]
async fn options_serve_a_field_or_an_action_input_exclusively(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let editor_agent = common::agent_of(&app, &t.editor).await;
    let tools = common::mcp_tools(&app, &editor_agent).await;
    let options = tool(&tools, "posts_options").expect("posts_options");
    assert!(options["inputSchema"]["properties"].get("field").is_some(), "{options}");
    // The `field` branch with `purpose=attach`: the eligible set.
    let result = mcp_raw(
        &app,
        &editor_agent,
        "posts_options",
        json!({ "field": "topics", "purpose": "attach" }),
    )
    .await;
    assert_ne!(result["isError"], true, "{result}");
    let mut values: Vec<i64> = result["structuredContent"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|choice| choice["value"].as_i64())
        .collect();
    values.sort_unstable();
    assert_eq!(values, [1, 3, 6]);
    // Both forms at once, or a relation built-in as the plain `action`: refused.
    let refused = mcp_raw(
        &app,
        &editor_agent,
        "posts_options",
        json!({ "field": "topics", "action": "@attach.topics", "input": "ids" }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let refused = mcp_raw(
        &app,
        &editor_agent,
        "posts_options",
        json!({ "action": "@attach.topics", "input": "ids" }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
}

// --- regressions ----------------------------------------------------------------------------------------

/// `ids` is counted as sent (at most 100, before duplicates collapse), and a key that can't
/// bind to the target key is a shape error on `ids`, apart from the unavailable key's `422`.
#[laravel::test(app = app)]
async fn ids_are_counted_as_sent_and_an_unbindable_key_is_a_shape_error(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let before = post_links(&app, 2).await;
    let response = attach(&app, &t.editor, "2", json!(vec![6; 101])).await;
    response.assert_status(422);
    for ids in [json!(["x"]), json!(["01"]), json!([1.5])] {
        let response = attach(&app, &t.editor, "2", ids.clone()).await;
        response.assert_status(422);
        assert_eq!(
            error(&response)["error"]["fields"],
            json!({ "ids": ["Each key must be a whole number."] }),
            "{ids}: {}",
            response.text()
        );
    }
    assert_eq!(post_links(&app, 2).await, before);
}

/// Badges `"001"`, `"1"` and `"7"`; locker 1 "Top" with no badges.
async fn seed_lockers(app: &Application) {
    app.scope(async || {
        let badge = |code: &str, name: &str| Values::new().set("code", code.to_owned()).set("name", name.to_owned());
        insert(
            "m16_badges",
            vec![badge("001", "zero-zero-one"), badge("1", "one"), badge("7", "seven")],
        )
        .await;
        insert("m16_lockers", vec![Values::new().set("title", "Top".to_owned())]).await;
    })
    .await;
}

/// The badge codes linked to locker `locker`, in order.
async fn locker_badges(app: &Application, locker: i64) -> Vec<String> {
    app.scope(async move || {
        let rows = laravel::db::table("badge_locker")
            .select(["badge_id"])
            .filter(laravel::db::col("locker_id").eq(locker))
            .order_by(laravel::db::col("badge_id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| row.try_get::<String>(0))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("locker badges")
}

/// The kernel canonicalizes keys by the target key type, so the literal text `"001"`
/// (what `backroom attach` now sends) is the text key `"001"`, never the badge `"1"`.
#[laravel::test(app = app)]
async fn a_text_key_is_attached_as_the_literal_text_it_was_sent_as(app: Application) {
    seed(&app).await;
    seed_lockers(&app).await;
    let t = tokens(&app).await;
    let response = builtin(
        &app,
        &t.admin,
        "lockers",
        "attach.badges",
        "1",
        json!(["001"]),
        None,
        false,
    )
    .await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"]["attached"],
        json!(["001"]),
        "{}",
        response.text()
    );
    assert_eq!(locker_badges(&app, 1).await, ["001"]);
    // The integer 1 a key-typing client would have sent is another badge.
    let response = builtin(&app, &t.admin, "lockers", "attach.badges", "1", json!([1]), None, false).await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"]["attached"],
        json!(["1"]),
        "{}",
        response.text()
    );
    assert_eq!(locker_badges(&app, 1).await, ["001", "1"]);
}

/// A resource dry run echoes a many field's delta as it was sent. A text key column takes any
/// number as a key (it binds the number's text), so a fractional one is a valid reply too.
#[laravel::test(app = app)]
async fn a_dry_run_echoes_a_text_keys_delta_as_sent(app: Application) {
    seed(&app).await;
    seed_lockers(&app).await;
    app.scope(async || {
        insert(
            "m16_badges",
            vec![
                Values::new()
                    .set("code", "1.5".to_owned())
                    .set("name", "one and a half".to_owned()),
            ],
        )
        .await
    })
    .await;
    let t = tokens(&app).await;
    let response = app
        .patch(format!("{API}/resources/lockers/records/1/dry-run"))
        .token(&t.admin)
        .json(json!({ "badges": { "add": [1.5] } }))
        .await;
    response.assert_ok();
    let changes = response.json()["changes"].clone();
    assert_eq!(
        changes,
        json!([{ "field": "badges", "add": [1.5], "remove": null }]),
        "{}",
        response.text()
    );
}

/// An actor whose only writable field is a field-mode many field still holds `update`:
/// the manifest's `abilities.update`, and MCP's `{slug}_update` with the field's delta schema.
#[laravel::test(app = app)]
async fn a_writer_of_only_a_many_field_keeps_update(app: Application) {
    seed(&app).await;
    seed_lockers(&app).await;
    let t = tokens(&app).await;
    let shelves = |schema: Value| {
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|res| res["slug"] == "lockers")
            .cloned()
            .expect("lockers")
    };
    let manifest = shelves(get(&app, &t.bot, "/schema").await);
    assert_eq!(manifest["abilities"]["update"], true, "{}", manifest["abilities"]);
    let tools = common::mcp_tools(&app, &t.bot).await;
    let update = tool(&tools, "lockers_update").unwrap_or_else(|| panic!("shelves_update is listed: {tools:?}"));
    let properties = &update["inputSchema"]["properties"];
    assert!(properties.get("badges").is_some(), "{update}");
    assert!(properties.get("title").is_none(), "{update}");
    // The tool writes the delta.
    let result = mcp_raw(
        &app,
        &t.bot,
        "lockers_update",
        json!({ "id": "1", "badges": { "add": ["7"] } }),
    )
    .await;
    assert_ne!(result["isError"], true, "{result}");
    assert_eq!(locker_badges(&app, 1).await, ["7"]);
    // An agent that writes no field of shelves, the many one included, holds no update.
    let manifest = shelves(get(&app, &t.nowrite_bot, "/schema").await);
    assert_eq!(manifest["abilities"]["update"], false, "{}", manifest["abilities"]);
    let tools = common::mcp_tools(&app, &t.nowrite_bot).await;
    assert!(tool(&tools, "lockers_update").is_none());
}

/// A non-boolean `dry_run` is refused before the built-in's authorization, so
/// a malformed call by an actor without the gate leaves no denied row. Where the tool is listed the
/// reply is the argument's `422`; where it isn't, a nonexistent tool's.
#[laravel::test(app = app)]
async fn mcp_refuses_a_non_boolean_dry_run_before_authorizing_the_builtin(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    for (token, verb, code) in [
        (&t.nowrite_bot, "posts_attach", "not_found"),
        (&t.bot, "posts_detach", "validation_failed"),
    ] {
        let refused = mcp_raw(
            &app,
            token,
            verb,
            json!({ "id": "1", "relation": "topics", "ids": [6], "dry_run": "yes" }),
        )
        .await;
        assert_eq!(refused["isError"], true, "{refused}");
        assert_eq!(refused["structuredContent"]["error"]["code"], code, "{verb}: {refused}");
        if code == "validation_failed" {
            assert!(
                refused.to_string().contains("Must be true or false."),
                "{verb}: {refused}"
            );
        }
    }
    for event in ["relation.attached", "relation.detached"] {
        let rows = audit(&app, &t.admin, event, "posts").await;
        assert!(rows.is_empty(), "{event}: {rows:?}");
    }
    assert_eq!(post_links(&app, 1).await, [1, 2, 3, 4, 5]);
}
