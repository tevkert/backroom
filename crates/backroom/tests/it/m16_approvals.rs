//! Relation approvals. Rules per relation (`.approval(..)`,
//! `.no_approval()`, the default for a pivot whose join row holds data), the frozen actionable
//! delta, decisions that need full sight of every frozen key, execution as the requester in the
//! approval claim transaction (refused, stale, failed, written), the field-delta `422`, the
//! sidecar's `can_edit` / `approval`, the manifest's `detach_needs_approval_for_bots`
//! and the projection of approval payloads.
//!
//! Approvals and disclosure, the stale race, the pending replay,
//! the execution gate and the approval bullets, on HTTP, MCP and `Acting`. The CLI
//! is a client of the Bearer API (its exit 6 on a pending reply is pinned in `backroom-cli`).

use crate::common;

use std::time::Duration;

use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use backroom::testing::{Race, RaceWork, RelationPoint};
use laravel::db::{Values, col};
use laravel::model::{BelongsToMany, join_row, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// Every role that writes the relations below (`porter` has chests only).
const WRITERS: [&str; 5] = ["admin", "editor", "bot", "svc", "porter"];

/// A chest whose marks wait for a lead or a chief, for everyone, for two hours. Leads and porters
/// don't see the chest called "Secret". Linking mark 9 (`boom`) fails in the hook.
#[model(table = "m16_chests")]
#[derive(Admin)]
pub struct Chest {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "chest_mark")]
    pub marks: BelongsToMany<Mark>,
}

#[backroom::resource]
impl ModelResource for Chest {
    fn fields(f: &mut Fields<Self>) {
        f.field(Chest::id);
        f.field(Chest::title);
        f.many(Chest::marks)
            .write_roles(WRITERS)
            .approval(ApprovalRule::by(["lead", "chief"]).ttl(Duration::from_secs(7_200)));
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor", "bot", "svc"], Ops::READ | Ops::WRITE)
            .scope(["lead"], Ops::READ, field(Chest::title).ne("Secret"))
            .scope(["porter"], Ops::READ | Ops::WRITE, field(Chest::title).ne("Secret"))
            .allow(["chief"], Ops::READ)
    }

    async fn after_attach(
        _ctx: &AdminContext,
        _parent: &Self,
        _relation: &str,
        keys: &[Value],
    ) -> backroom::Result<()> {
        if keys.contains(&json!(9)) {
            return Err(Invalid::record("Boom can't be linked.").into());
        }
        if _parent.title == "Speaking" {
            // The language it ran in, for a test to read.
            laravel::db::table("m16_marks")
                .filter(col("id").eq(6))
                .update(Values::new().set("name", laravel::lang::locale()))
                .await?;
        }
        if _parent.title == "Fragile" {
            // Once the write commits, the fragile chief's mark reads fail.
            laravel::db::after_commit(async || {
                FRAGILE.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok::<_, laravel::Error>(())
            })
            .await?;
        }
        Ok(())
    }
}

/// Set once an attach to the chest called "Fragile" commits.
static FRAGILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A hopper whose join row holds data (`slot`) and that declares no rule: a detach destroys that
/// data, so a `Standard` agent's waits for its owner, and nobody else's waits.
#[model(table = "m16_hoppers")]
#[derive(Admin)]
pub struct Hopper {
    pub id: i64,
    pub title: String,
    #[belongs_to_many]
    pub marks: BelongsToMany<Mark, Slotting>,
}

#[join_row(table = "hopper_mark")]
pub struct Slotting {
    #[default]
    pub slot: i32,
}

#[backroom::resource]
impl ModelResource for Hopper {
    fn fields(f: &mut Fields<Self>) {
        f.field(Hopper::id);
        f.field(Hopper::title);
        f.many(Hopper::marks).write_roles(WRITERS);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor", "bot", "svc"], Ops::READ | Ops::WRITE)
            .allow(["lead", "chief"], Ops::READ)
    }
}

/// A rack whose join row holds data, with `.no_approval()`.
#[model(table = "m16_racks")]
#[derive(Admin)]
pub struct Rack {
    pub id: i64,
    pub title: String,
    #[belongs_to_many]
    pub marks: BelongsToMany<Mark, Racking>,
}

#[join_row(table = "mark_rack")]
pub struct Racking {
    #[default]
    pub slot: i32,
}

#[backroom::resource]
impl ModelResource for Rack {
    fn fields(f: &mut Fields<Self>) {
        f.field(Rack::id);
        f.field(Rack::title);
        f.many(Rack::marks).as_tab().write_roles(WRITERS).no_approval();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor", "bot", "svc"], Ops::READ | Ops::WRITE)
    }
}

/// A tray whose marks wait for a chief, for agents and services only, for the longest TTL (7 days;
/// boot refuses a longer one, `m16_boot`).
#[model(table = "m16_trays")]
#[derive(Admin)]
pub struct Tray {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "mark_tray")]
    pub marks: BelongsToMany<Mark>,
}

#[backroom::resource]
impl ModelResource for Tray {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tray::id);
        f.field(Tray::title);
        f.many(Tray::marks).write_roles(WRITERS).approval(
            ApprovalRule::by(["chief"])
                .bots_only()
                .ttl(Duration::from_secs(7 * 86_400)),
        );
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor", "bot", "svc"], Ops::READ | Ops::WRITE)
            .allow(["chief"], Ops::READ)
    }
}

/// Who read marks, and in what language.
static SPOKEN: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// A mark of a team: agents and services see team `a`, leads team `b` and the shared marks,
/// chiefs and editors every live mark.
#[model(table = "m16_marks")]
#[derive(Admin)]
pub struct Mark {
    pub id: i64,
    pub name: String,
    pub team: String,
    pub shared: bool,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Mark {
    fn fields(f: &mut Fields<Self>) {
        f.field(Mark::id);
        f.field(Mark::name).searchable(true);
        f.field(Mark::team);
        f.field(Mark::shared);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["bot", "svc"], Ops::LIST | Ops::GET, field(Mark::team).eq("a"))
            .scope(
                ["lead"],
                Ops::LIST | Ops::GET,
                field(Mark::team).eq("b") | field(Mark::shared).eq(true),
            )
            .allow(["chief", "editor", "porter"], Ops::READ)
    }

    /// `user:fragile-chief`'s mark reads fail once [`FRAGILE`] is set.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        let spoke = (ctx.actor.id.clone(), laravel::lang::locale());
        SPOKEN.lock().expect("spoken").push(spoke);
        let fails = ctx.actor.id == "user:fragile-chief" && FRAGILE.load(std::sync::atomic::Ordering::SeqCst);
        if fails {
            return Err(BackroomError::Internal("the mark store is down".to_owned()));
        }
        Ok(decided)
    }
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m16-approvals")
        .admin_roles(["admin"])
        .discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

/// For the tests that drop an index mid-test.
fn ddl_app() -> Application {
    common::ddl_app(panel())
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// | mark | name | team | shared |
/// | 1 | a1 | a | yes |
/// | 2 | a2 | a | |
/// | 3 | a3 | a | |
/// | 4 | b1 | b | |
/// | 5 | b2 | b | |
/// | 6 | c1 | c | |
/// | 9 | boom | a | |
///
/// Chests: 1 First → 1, 4; 2 Second; 3 Secret. Hoppers: 1 → 1, 2. Racks: 1 → 1, 2. Trays: 1.
async fn seed(app: &Application) {
    app.scope(async || {
        let mark = |id: i64, name: &str, team: &str, shared: bool| {
            Values::new()
                .set("id", id)
                .set("name", name.to_owned())
                .set("team", team.to_owned())
                .set("shared", shared)
                .set("deleted_at", None::<Timestamp>)
        };
        insert(
            "m16_marks",
            vec![
                mark(1, "a1", "a", true),
                mark(2, "a2", "a", false),
                mark(3, "a3", "a", false),
                mark(4, "b1", "b", false),
                mark(5, "b2", "b", false),
                mark(6, "c1", "c", false),
                mark(9, "boom", "a", false),
            ],
        )
        .await;
        let titled = |id: i64, title: &str| Values::new().set("id", id).set("title", title.to_owned());
        insert(
            "m16_chests",
            vec![titled(1, "First"), titled(2, "Second"), titled(3, "Secret")],
        )
        .await;
        insert("m16_hoppers", vec![titled(1, "Hopper")]).await;
        insert("m16_racks", vec![titled(1, "Rack")]).await;
        insert("m16_trays", vec![titled(1, "Tray")]).await;
        common::sync_ids(&["m16_marks", "m16_chests", "m16_hoppers", "m16_racks", "m16_trays"])
            .await
            .expect("ids");
        let link = |parent: &str, id: i64, mark: i64| Values::new().set(parent, id).set("mark_id", mark);
        insert("chest_mark", vec![link("chest_id", 1, 1), link("chest_id", 1, 4)]).await;
        insert("hopper_mark", vec![link("hopper_id", 1, 1), link("hopper_id", 1, 2)]).await;
        insert("mark_rack", vec![link("rack_id", 1, 1), link("rack_id", 1, 2)]).await;
    })
    .await;
}

struct Tokens {
    admin: String,
    editor: String,
    lead: String,
    chief: String,
    bot: String,
    svc: String,
}

async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        editor: common::token(app, "user:editor", ActorKind::Human, &["editor"]).await,
        lead: common::token(app, "user:lead", ActorKind::Human, &["lead"]).await,
        chief: common::token(app, "user:chief", ActorKind::Human, &["chief"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["bot"]).await,
        svc: common::token(app, "service:svc", ActorKind::Service, &["svc"]).await,
    }
}

/// A `Standard` agent of an editor.
async fn careful(app: &Application) -> String {
    common::standard_agent(app, 5, "careful", &["editor"]).await.1
}

/// `POST …/actions/@<action>` (or its `/dry-run`) on one record of `slug`.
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

/// A request that waits: its approval ID.
#[allow(clippy::too_many_arguments)] // As `builtin`.
async fn pending(app: &Application, token: &str, slug: &str, action: &str, id: &str, ids: Value) -> String {
    let response = builtin(app, token, slug, action, id, ids, None, false).await;
    response.assert_status(202);
    let receipt = response.json();
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    receipt["approval_id"].as_str().expect("an approval id").to_owned()
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// `GET /approvals/{id}` as `token`: the view.
async fn view(app: &Application, token: &str, id: &str) -> Value {
    get(app, token, &format!("/approvals/{id}")).await["data"].clone()
}

async fn decide(app: &Application, token: &str, id: &str, verb: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/{verb}"))
        .token(token)
        .json(json!({ "reason": "ok" }))
        .await
}

async fn waiting(app: &Application, token: &str) -> Value {
    get(app, token, "/approvals/waiting").await["count"].clone()
}

/// The error envelope of a response, without its per-request trace ID.
fn error(response: &TestResponse) -> Value {
    let mut body = response.json();
    if let Some(error) = body["error"].as_object_mut() {
        error.remove("trace_id");
    }
    body
}

/// The marks linked to record `id` through `table`.
async fn links(app: &Application, table: &'static str, parent: &'static str, id: i64) -> Vec<i64> {
    app.scope(async move || {
        let rows = laravel::db::table(table)
            .select(["mark_id"])
            .filter(col(parent).eq(id))
            .order_by(col("mark_id").asc())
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

async fn chest_links(app: &Application, chest: i64) -> Vec<i64> {
    links(app, "chest_mark", "chest_id", chest).await
}

async fn sql(app: &Application, statement: &str) {
    let statement = statement.to_owned();
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(statement))
            .update()
            .await
    })
    .await
    .expect("statement");
}

async fn count(app: &Application, query: &str) -> i64 {
    common::count_sql(app, query.to_owned()).await
}

/// The stored row's text column `column` of approval `id`.
async fn stored(app: &Application, id: &str, column: &str) -> String {
    let query = format!("SELECT {column} FROM backroom_approvals WHERE id = '{id}'");
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(query))
            .scalar::<String>()
            .await
    })
    .await
    .expect("stored column")
    .unwrap_or_default()
}

/// The stored row's JSON column `column` of approval `id`.
async fn stored_json(app: &Application, id: &str, column: &'static str) -> Value {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(laravel::db::col("id").eq(id))
            .value::<Value>(column)
            .await
    })
    .await
    .expect("stored column")
    .unwrap_or_default()
}

/// The audit rows of `event` (as an admin reads them), oldest first.
async fn audit(app: &Application, admin: &str, event: &str) -> Vec<Value> {
    let response = app
        .get(format!("{API}/audit?event={event}&per_page=100"))
        .token(admin)
        .await;
    response.assert_ok();
    let mut rows: Vec<Value> = response.json()["data"].as_array().cloned().unwrap_or_default();
    rows.reverse();
    rows
}

/// How long a viewed approval waits, in seconds.
fn ttl(view: &Value) -> i64 {
    let at = |key: &str| -> i64 {
        view[key]
            .as_str()
            .unwrap_or_else(|| panic!("{key}: {view}"))
            .parse::<Timestamp>()
            .expect("timestamp")
            .as_second()
    };
    at("expires_at") - at("created_at")
}

fn manifest_many<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    let res = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no {slug}"));
    &res["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "marks")
        .unwrap_or_else(|| panic!("no {slug}.marks"))["x-admin"]["many"]
}

const HINT: &str = "Changes to Marks need approval. Request them with attach / detach.";
const CANT_DECIDE: &str = "You can't decide this request.";
const CANNOT_RUN: &str = "This request can no longer run.";

// --- The default, `.no_approval()`, `bots_only`, a declared rule ----------------------------------

#[laravel::test(app = app)]
async fn a_detach_on_a_data_pivot_waits_for_the_agents_owner_alone(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let careful = careful(&app).await;

    // The dry run says so first.
    let dry = builtin(&app, &careful, "hoppers", "detach.marks", "1", json!([1]), None, true).await;
    dry.assert_ok();
    let dry = dry.json();
    assert_eq!(dry["approval"], Value::Null, "{dry}");
    assert!(dry["confirmation"].is_object(), "{dry}");

    // It waits for the owner, whom no role stands in for; nothing is written yet.
    let id = pending(&app, &careful, "hoppers", "detach.marks", "1", json!([1])).await;
    assert_eq!(view(&app, &careful, &id).await["approver_roles"], json!([]));
    decide(&app, &t.admin, &id, "approve").await.assert_not_found();
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, [1, 2]);

    // Its attaches don't wait, nor do the detaches of people, or of agents and services that act
    // for nobody.
    let attached = builtin(&app, &careful, "hoppers", "attach.marks", "1", json!([3]), None, false).await;
    attached.assert_ok();
    assert_eq!(attached.json()["result"]["attached"], json!([3]));
    for (token, mark) in [(&t.editor, 2), (&t.bot, 1), (&t.svc, 3)] {
        let detached = builtin(&app, token, "hoppers", "detach.marks", "1", json!([mark]), None, false).await;
        detached.assert_ok();
        assert_eq!(detached.json()["result"]["detached"], json!([mark]));
    }
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, Vec::<i64>::new());
}

/// An agent in `Full` asks its owner nothing. What a declared rule holds still waits for its
/// approvers, in either mode.
#[laravel::test(app = app)]
async fn a_full_agent_detaches_at_once_and_a_declared_rule_holds_it_too(app: Application) {
    seed(&app).await;
    let careful = careful(&app).await;
    let full = app
        .scope(async || {
            let token = backroom::Token::delegated(5, "full").role("editor");
            backroom::panel()
                .await?
                .mint(token.mode(backroom::AccessMode::Full))
                .await
        })
        .await
        .expect("minted");
    let full = full.secret.expose().to_owned();
    let detached = builtin(&app, &full, "hoppers", "detach.marks", "1", json!([1]), None, false).await;
    detached.assert_ok();
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, [2]);
    let removed = app
        .patch(format!("{API}/resources/hoppers/records/1"))
        .token(&full)
        .json(json!({ "marks": { "remove": [2] } }))
        .await;
    removed.assert_ok();
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, Vec::<i64>::new());

    for (agent, mark) in [(&careful, 2), (&full, 3)] {
        let id = pending(&app, agent, "chests", "attach.marks", "1", json!([mark])).await;
        let waits = view(&app, agent, &id).await;
        assert_eq!(waits["approver_roles"], json!(["lead", "chief"]), "{waits}");
        assert_eq!(waits["confirm_by_id"], Value::Null, "{waits}");
    }
}

#[laravel::test(app = app)]
async fn no_approval_opts_out_bots_only_spares_people_and_a_declared_rule_holds_everyone(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;

    // `.no_approval()` on a data-holding pivot: an agent's detach runs at once.
    let rack = builtin(&app, &t.bot, "racks", "detach.marks", "1", json!([1]), None, false).await;
    rack.assert_ok();
    assert_eq!(rack.json()["result"]["detached"], json!([1]));
    assert_eq!(links(&app, "mark_rack", "rack_id", 1).await, [2]);

    // `bots_only`: agents' and services' attaches wait (for the declared 7 days), people's don't.
    let tray = pending(&app, &t.bot, "trays", "attach.marks", "1", json!([1])).await;
    let tray_view = view(&app, &t.bot, &tray).await;
    assert_eq!(tray_view["approver_roles"], json!(["chief"]));
    assert_eq!(ttl(&tray_view), 7 * 86_400);
    pending(&app, &t.svc, "trays", "attach.marks", "1", json!([2])).await;
    let person = builtin(&app, &t.editor, "trays", "attach.marks", "1", json!([3]), None, false).await;
    person.assert_ok();
    assert_eq!(links(&app, "mark_tray", "tray_id", 1).await, [3]);

    // A declared rule without `bots_only`: a person's attach waits too, for its TTL.
    let chest = pending(&app, &t.editor, "chests", "attach.marks", "2", json!([2])).await;
    let chest_view = view(&app, &t.editor, &chest).await;
    assert_eq!(chest_view["approver_roles"], json!(["lead", "chief"]));
    assert_eq!(ttl(&chest_view), 7_200);
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new());
}

// --- Field deltas a rule gates; the relations sidecar; the manifest ----------------------------

#[laravel::test(app = app)]
async fn a_field_delta_that_needs_approval_is_422_with_the_hint(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let patch = |token: &str, path: &str, body: Value| {
        let (token, path) = (token.to_owned(), format!("{API}{path}"));
        let app = &app;
        async move { app.patch(path).token(&token).json(body).await }
    };

    // Without a rule, a `Standard` agent's `remove` on a data-holding pivot.
    let careful = careful(&app).await;
    let refused = patch(
        &careful,
        "/resources/hoppers/records/1",
        json!({ "marks": { "remove": [1] } }),
    )
    .await;
    refused.assert_status(422);
    assert_eq!(
        error(&refused),
        json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                           "key": "error.validation_failed", "params": {},
                           "fields": { "marks": [HINT] },
                           "field_keys": { "marks": [{ "key": "refusal.relation_needs_approval",
                                                       "params": { "field": { "app": "Marks" } } }] } } })
    );
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, [1, 2]);
    // Its `add` doesn't wait, and a person's `remove` doesn't either.
    patch(
        &careful,
        "/resources/hoppers/records/1",
        json!({ "marks": { "add": [3] } }),
    )
    .await
    .assert_ok();
    patch(
        &t.editor,
        "/resources/hoppers/records/1",
        json!({ "marks": { "remove": [1] } }),
    )
    .await
    .assert_ok();
    assert_eq!(links(&app, "hopper_mark", "hopper_id", 1).await, [2, 3]);

    // A rule for everyone and every change: any delta, on update and on create.
    let update = patch(
        &t.editor,
        "/resources/chests/records/1",
        json!({ "marks": { "add": [2] } }),
    )
    .await;
    update.assert_status(422);
    assert_eq!(error(&update)["error"]["fields"]["marks"], json!([HINT]));
    let create = app
        .post(format!("{API}/resources/chests"))
        .token(&t.editor)
        .json(json!({ "title": "New", "marks": { "add": [2] } }))
        .await;
    create.assert_status(422);
    assert_eq!(error(&create)["error"]["fields"]["marks"], json!([HINT]));
    assert_eq!(count(&app, "SELECT COUNT(*) FROM m16_chests").await, 3);
    // Own columns alone still save.
    patch(&t.editor, "/resources/chests/records/1", json!({ "title": "Renamed" }))
        .await
        .assert_ok();
    assert_eq!(chest_links(&app, 1).await, [1, 4]);
}

#[laravel::test(app = app)]
async fn the_sidecar_and_the_manifest_say_who_waits(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;

    // Without a rule nobody is held: the eligibility gate alone decides, and the editor starts
    // from `selected`.
    for token in [&t.bot, &t.editor] {
        let hopper = get(&app, token, "/resources/hoppers/records/1").await;
        assert_eq!(hopper["relations"]["marks"]["can_edit"], true);
        assert_eq!(hopper["relations"]["marks"]["approval"], Value::Null);
        assert_eq!(hopper["relations"]["marks"]["selected"], json!([1, 2]));
    }
    // A rule for everyone and every change.
    let chest = get(&app, &t.editor, "/resources/chests/records/1").await;
    assert_eq!(chest["relations"]["marks"]["can_edit"], false);
    assert_eq!(
        chest["relations"]["marks"]["approval"],
        json!({ "by": ["lead", "chief"], "ttl_seconds": 7200 })
    );
    // `bots_only`: the agent waits for everything, the person for nothing.
    let tray = get(&app, &t.bot, "/resources/trays/records/1").await;
    assert_eq!(
        tray["relations"]["marks"]["approval"],
        json!({ "by": ["chief"], "ttl_seconds": 604_800 })
    );
    assert_eq!(
        get(&app, &t.editor, "/resources/trays/records/1").await["relations"]["marks"]["approval"],
        Value::Null
    );

    // The manifest: whether an agent's detach waits.
    let schema = get(&app, &t.admin, "/schema").await;
    assert_eq!(
        manifest_many(&schema, "hoppers")["detach_needs_approval_for_bots"],
        false
    );
    assert_eq!(manifest_many(&schema, "racks")["detach_needs_approval_for_bots"], false);
    assert_eq!(manifest_many(&schema, "trays")["detach_needs_approval_for_bots"], true);
    assert_eq!(manifest_many(&schema, "chests")["detach_needs_approval_for_bots"], true);
}

// --- Approvals and disclosure with disjoint scopes -------------------------------------------------

#[laravel::test(app = app)]
async fn disjoint_scopes_show_the_viewer_no_hidden_key_title_or_count(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // The agent sees team `a`; the lead sees team `b` and the shared mark; the chief sees all.
    let id = pending(&app, &t.bot, "chests", "attach.marks", "1", json!([3, 2])).await;

    for lead in [
        view(&app, &t.lead, &id).await,
        get(&app, &t.lead, "/approvals?status=pending").await["data"][0].clone(),
        get(&app, &t.lead, "/approvals?view=waiting").await["data"][0].clone(),
        get(&app, &t.lead, "/resources/chests/records/1?with=pending").await["pending"]["data"][0].clone(),
    ] {
        assert_eq!(lead["id"], id.as_str(), "{lead}");
        assert_eq!(
            lead["diff_preview"]["relations"],
            json!({ "marks": { "attach": [], "detach": [] } }),
            "{lead}"
        );
        assert_eq!(lead["input"], json!({}), "frozen input stays internal: {lead}");
        assert!(lead["diff_preview"].get("input").is_none(), "{lead}");
        assert_eq!(lead["decision"]["can_decide"], false, "{lead}");
        assert_eq!(lead["decision"]["reason_code"], "sight", "{lead}");
        let text = lead.to_string();
        assert!(
            !text.contains("\"a2\"") && !text.contains("\"a3\""),
            "no hidden title: {text}"
        );
    }
    assert_eq!(view(&app, &t.lead, &id).await["decision"]["reason"], CANT_DECIDE);
    // Approve and reject refuse an approver who can't see every frozen key, and the badge agrees.
    for verb in ["approve", "reject"] {
        let refused = decide(&app, &t.lead, &id, verb).await;
        refused.assert_status(403);
        assert_eq!(
            error(&refused),
            json!({ "error": { "code": "forbidden", "message": CANT_DECIDE, "key": "refusal.cant_decide", "params": {} } })
        );
    }
    assert_eq!(waiting(&app, &t.lead).await, 0);
    assert_eq!(waiting(&app, &t.chief).await, 1);
    assert_eq!(view(&app, &t.bot, &id).await["status"], "pending");

    // The chief sees every key, with titles, and may decide.
    let chief = view(&app, &t.chief, &id).await;
    assert_eq!(
        chief["diff_preview"]["relations"],
        json!({ "marks": { "attach": [{ "id": 2, "title": "a2" }, { "id": 3, "title": "a3" }], "detach": [] } })
    );
    assert_eq!(chief["decision"]["can_decide"], true);
    let approved = decide(&app, &t.chief, &id, "approve").await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "executed");
    assert_eq!(reply["result"], Value::Null, "status only");
    assert_eq!(chest_links(&app, 1).await, [1, 2, 3, 4]);

    // The stored result: the requester's only, projected for it now.
    let mine = view(&app, &t.bot, &id).await;
    assert_eq!(mine["result"]["result"]["attached"], json!([2, 3]), "{mine}");
    assert_eq!(mine["result"]["message"], "Attached 2 to Marks.");
    sql(&app, "UPDATE m16_marks SET team = 'c' WHERE id = 3").await;
    let mine = view(&app, &t.bot, &id).await;
    assert_eq!(mine["result"]["result"]["attached"], json!([2]), "{mine}");
    assert_eq!(mine["result"]["message"], "Attached 1 to Marks.");
    for other in [&t.chief, &t.lead, &t.admin] {
        let seen = view(&app, other, &id).await;
        assert_eq!(seen["result"], Value::Null, "{seen}");
        assert_eq!(seen["result_withheld"], true);
    }
    // A dry run is the caller's: no key it can't see, and the unchanged count is its own request.
    let dry = builtin(&app, &t.bot, "chests", "detach.marks", "1", json!([1, 4]), None, true).await;
    dry.assert_ok();
    assert_eq!(
        dry.json()["changes"][0]["relations"]["marks"],
        json!({ "attach": [], "detach": [{ "id": 1, "title": "a1" }], "unchanged": 1 })
    );
}

/// The approve reply shows the approver the status only: nothing
/// relation-specific, so no `diff_preview.relations` (and no result, as for any approval). A read of the
/// approval keeps the projected preview.
#[laravel::test(app = app)]
async fn the_approve_reply_shows_status_only_and_reads_keep_the_preview(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "1", json!([2])).await;
    let preview = json!({ "marks": { "attach": [{ "id": 2, "title": "a2" }], "detach": [] } });
    assert_eq!(view(&app, &t.chief, &id).await["diff_preview"]["relations"], preview);
    let approved = decide(&app, &t.chief, &id, "approve").await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "executed", "{reply}");
    assert_eq!(reply["result"], Value::Null, "{reply}");
    assert!(
        reply["diff_preview"].get("relations").is_none(),
        "the approve reply carries nothing relation-specific: {reply}"
    );
    assert_eq!(view(&app, &t.chief, &id).await["diff_preview"]["relations"], preview);
}

#[laravel::test(app = app)]
async fn a_hidden_parent_hides_the_request_from_the_viewer(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // Leads don't see the chest called "Secret" (chest 3), and the frozen key is the shared one.
    let id = pending(&app, &t.bot, "chests", "attach.marks", "3", json!([1])).await;
    let lead = view(&app, &t.lead, &id).await;
    assert_eq!(lead["target_ids"], json!([]), "{lead}");
    assert_eq!(lead["target_count"], 1);
    assert_eq!(
        lead["diff_preview"]["relations"],
        json!({ "marks": { "attach": [], "detach": [] } })
    );
    assert_eq!(lead["decision"]["can_decide"], false);
    decide(&app, &t.lead, &id, "approve").await.assert_status(403);
    assert_eq!(view(&app, &t.chief, &id).await["target_ids"], json!(["3"]));
}

#[laravel::test(app = app)]
async fn a_request_freezes_only_its_actionable_keys(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // 1 is linked and eligible; 2 isn't linked (a no-op); 999 doesn't exist.
    let id = pending(&app, &t.bot, "chests", "detach.marks", "1", json!([999, 2, 1])).await;
    let frozen = stored_json(&app, &id, "input").await;
    assert_eq!(frozen, json!({ "add": [], "remove": [1] }));
    for viewer in [&t.bot, &t.lead, &t.chief] {
        let seen = view(&app, viewer, &id).await;
        assert_eq!(seen["input"], json!({}), "never serialized: {seen}");
        assert!(seen["diff_preview"].get("input").is_none(), "{seen}");
    }
    // The lead sees the one frozen key (the shared mark), so it decides, though it can't see 2.
    let lead = view(&app, &t.lead, &id).await;
    assert_eq!(
        lead["diff_preview"]["relations"]["marks"],
        json!({ "attach": [], "detach": [{ "id": 1, "title": "a1" }] })
    );
    assert_eq!(lead["decision"]["can_decide"], true);
    assert_eq!(waiting(&app, &t.lead).await, 1);
    let approved = decide(&app, &t.lead, &id, "approve").await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed");
    assert_eq!(chest_links(&app, 1).await, [4]);
    // MCP's approval read keeps the frozen input internal too.
    let tools = common::mcp_call(&app, &t.bot, "approvals_get", json!({ "id": id })).await;
    assert_eq!(tools["data"]["input"], json!({}), "{tools}");
}

// --- Execution: refused, stale, failed -----------------------------------------------------------

/// Work that runs `statement` inside the approval claim transaction.
fn inside_claim(statement: &'static str) -> RaceWork {
    std::sync::Arc::new(move || {
        Box::pin(async move {
            laravel::db::default_connection()
                .expect("connection")
                .query(statement)
                .update()
                .await
                .expect("the race's write");
        })
    })
}

#[laravel::test(app = app)]
async fn an_approved_attach_whose_key_became_hidden_trashed_or_deleted_is_refused_alike(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let mut reasons = Vec::new();

    // Hidden: mark 2 left the agent's scope before the chief approved.
    let hidden = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
    sql(&app, "UPDATE m16_marks SET team = 'c' WHERE id = 2").await;
    let refused = decide(&app, &t.chief, &hidden, "approve").await;
    refused.assert_status(403);
    assert_eq!(error(&refused)["error"]["message"], CANNOT_RUN);
    reasons.push(hidden);
    sql(&app, "UPDATE m16_marks SET team = 'a' WHERE id = 2").await;

    // Trashed, then deleted, between the approver's look and the run.
    for statement in [
        "UPDATE m16_marks SET deleted_at = '2026-01-01 00:00:00' WHERE id = 2",
        "DELETE FROM m16_marks WHERE id = 2",
    ] {
        if statement.starts_with("DELETE") {
            sql(&app, "UPDATE m16_marks SET deleted_at = NULL WHERE id = 2").await;
        }
        let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
        let refused = backroom::testing::before_relation_execution(
            inside_claim(statement),
            decide(&app, &t.chief, &id, "approve"),
        )
        .await;
        refused.assert_status(403);
        assert_eq!(error(&refused)["error"]["message"], CANNOT_RUN);
        reasons.push(id);
    }

    for id in &reasons {
        for viewer in [&t.bot, &t.chief] {
            let seen = view(&app, viewer, id).await;
            assert_eq!(seen["status"], "rejected", "{seen}");
            assert_eq!(seen["decision_kind"], "refused");
            assert_eq!(seen["decision_reason"], CANNOT_RUN, "the same generic reason");
        }
    }
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new(), "no pivot row");
    assert_eq!(audit(&app, &t.admin, "approval.denied").await.len(), 3);
    assert_eq!(audit(&app, &t.admin, "relation.attached").await.len(), 0);
}

#[laravel::test(app = app)]
async fn a_parent_out_of_the_requesters_update_scope_is_refused(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
    // The parent is gone for the requester (deleted outright).
    sql(&app, "DELETE FROM m16_chests WHERE id = 2").await;
    let refused = decide(&app, &t.chief, &id, "approve").await;
    // The chief can't see the parent any more, so it can't decide.
    refused.assert_status(403);
    assert_eq!(error(&refused)["error"]["message"], CANT_DECIDE);
    // With the parent back but the frozen key out of the agent's scope at run time, it's refused.
    sql(&app, "INSERT INTO m16_chests (id, title) VALUES (2, 'Second')").await;
    let refused = backroom::testing::before_relation_execution(
        inside_claim("DELETE FROM m16_chests WHERE id = 2"),
        decide(&app, &t.chief, &id, "approve"),
    )
    .await;
    refused.assert_status(403);
    assert_eq!(error(&refused)["error"]["message"], CANNOT_RUN);
    let seen = view(&app, &t.bot, &id).await;
    assert_eq!(seen["decision_kind"], "refused");
}

#[laravel::test(app = app)]
async fn an_approval_whose_frozen_membership_or_parent_changed_ends_stale(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let stale = async |id: &str| {
        let response = decide(&app, &t.chief, id, "approve").await;
        response.assert_status(409);
        let seen = view(&app, &t.bot, id).await;
        assert_eq!(seen["status"], "stale", "{seen}");
        assert_eq!(seen["decision_kind"], "stale");
    };

    // A frozen `add` key attached meanwhile by an outside writer.
    let id = pending(&app, &t.bot, "chests", "attach.marks", "1", json!([2])).await;
    sql(&app, "INSERT INTO chest_mark (chest_id, mark_id) VALUES (1, 2)").await;
    stale(&id).await;
    assert_eq!(chest_links(&app, 1).await, [1, 2, 4]);
    // A frozen `remove` key detached meanwhile.
    let id = pending(&app, &t.bot, "chests", "detach.marks", "1", json!([1])).await;
    sql(&app, "DELETE FROM chest_mark WHERE chest_id = 1 AND mark_id = 1").await;
    stale(&id).await;
    // A frozen `remove` key that became ineligible for the requester.
    let id = pending(&app, &t.bot, "chests", "detach.marks", "1", json!([2])).await;
    sql(&app, "UPDATE m16_marks SET team = 'c' WHERE id = 2").await;
    stale(&id).await;
    assert_eq!(chest_links(&app, 1).await, [2, 4]);
    // The parent's own row changed.
    let id = pending(&app, &t.bot, "chests", "attach.marks", "1", json!([3])).await;
    sql(&app, "UPDATE m16_chests SET title = 'Moved' WHERE id = 1").await;
    stale(&id).await;
    assert_eq!(chest_links(&app, 1).await, [2, 4]);
    assert_eq!(audit(&app, &t.admin, "approval.stale").await.len(), 4);
}

#[laravel::test(app = app)]
async fn a_hook_error_ends_the_request_failed_and_its_message_reaches_the_requester_only(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([9])).await;
    let failed = decide(&app, &t.chief, &id, "approve").await;
    failed.assert_status(422);
    assert_eq!(error(&failed)["error"]["message"], "It failed when it ran.");
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new());
    let mine = view(&app, &t.bot, &id).await;
    assert_eq!(mine["status"], "failed", "{mine}");
    assert_eq!(mine["decision_kind"], "failed");
    assert_ne!(mine["decision_reason"], "It failed when it ran.", "{mine}");
    assert!(
        mine["decision_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("Boom")),
        "{mine}"
    );
    let chief = view(&app, &t.chief, &id).await;
    assert_eq!(chief["decision_reason"], "It failed when it ran.");
    // A list never carries the requester's free-form error (only the requester sees it).
    let listed = get(&app, &t.bot, "/approvals?status=failed").await["data"][0].clone();
    assert_eq!(listed["decision_reason"], "It failed when it ran.", "{listed}");
    assert_eq!(listed["result_withheld"], true);
}

#[laravel::test(app = app)]
async fn the_approval_claim_transaction_is_the_root_a_race_retries(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2, 3])).await;
    let approved = backroom::testing::relation_race(Race::AfterAudit, 1, decide(&app, &t.chief, &id, "approve")).await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed");
    assert_eq!(chest_links(&app, 2).await, [2, 3]);
    // The retried root wrote its rows once.
    assert_eq!(audit(&app, &t.admin, "relation.attached").await.len(), 1);
    assert_eq!(audit(&app, &t.admin, "approval.executed").await.len(), 1);
}

// --- One locked plan, written as classified -----------------------------------------------------------

#[laravel::test(app = app)]
async fn a_frozen_detach_whose_key_another_writer_removed_between_the_checks_ends_stale(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    sql(&app, "INSERT INTO chest_mark (chest_id, mark_id) VALUES (2, 2), (2, 3)").await;
    let id = pending(&app, &t.bot, "chests", "detach.marks", "2", json!([2, 3])).await;
    // Another writer removes link A (mark 2) after the approval's checks and before its write, and
    // commits: the write sees it, and so does the claim's next attempt (the same removal at its
    // start).
    let remove_a = inside_claim("DELETE FROM chest_mark WHERE chest_id = 2 AND mark_id = 2");
    let decided = backroom::testing::at_relation_points(
        vec![
            (RelationPoint::BeforeApprovalWrite, remove_a.clone()),
            (RelationPoint::DecisionLocked, remove_a),
        ],
        decide(&app, &t.chief, &id, "approve"),
    )
    .await;
    decided.assert_status(409);
    let seen = view(&app, &t.bot, &id).await;
    assert_eq!(seen["status"], "stale", "{seen}");
    assert_eq!(chest_links(&app, 2).await, [3], "never executed with only B");
    assert_eq!(audit(&app, &t.admin, "relation.detached").await.len(), 0);
}

// --- The decision transaction checks both identities again -------------------------------------------

/// Work that runs `statement` inside a decision transaction (the approval row written).
fn while_deciding(statement: &'static str) -> Vec<(RelationPoint, RaceWork)> {
    vec![(RelationPoint::DecisionLocked, inside_claim(statement))]
}

#[laravel::test(app = app)]
async fn a_decider_who_loses_sight_of_a_frozen_key_while_waiting_leaves_it_pending(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // Mark 1 is shared: the lead and the agent both see it. While the lead's decision waits for the
    // lock, mark 1 stops being shared (the agent still sees it, as team `a`).
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([1])).await;
    for verb in ["approve", "reject"] {
        let refused = backroom::testing::at_relation_points(
            while_deciding("UPDATE m16_marks SET shared = FALSE WHERE id = 1"),
            decide(&app, &t.lead, &id, verb),
        )
        .await;
        refused.assert_status(403);
        assert_eq!(
            error(&refused),
            json!({ "error": { "code": "forbidden", "message": CANT_DECIDE, "key": "refusal.cant_decide", "params": {} } }),
            "{verb}"
        );
        let seen = view(&app, &t.bot, &id).await;
        assert_eq!(seen["status"], "pending", "{verb}: {seen}");
    }
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new());
    assert_eq!(audit(&app, &t.admin, "relation.attached").await.len(), 0);
    // Nothing else changed: the lead decides once the key stays in sight.
    decide(&app, &t.lead, &id, "approve").await.assert_ok();
    assert_eq!(chest_links(&app, 2).await, [1]);
}

#[laravel::test(app = app)]
async fn a_requester_whose_token_is_revoked_while_the_decision_waits_leaves_it_pending(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
    let refused = backroom::testing::at_relation_points(
        while_deciding("UPDATE backroom_tokens SET revoked_at = '2026-01-01 00:00:00' WHERE actor_id = 'agent:bot'"),
        decide(&app, &t.chief, &id, "approve"),
    )
    .await;
    refused.assert_status(403);
    assert_eq!(
        error(&refused),
        json!({ "error": { "code": "forbidden", "message": "The requester is no longer authorized.",
                           "key": "refusal.requester_unauthorized", "params": {} } })
    );
    let seen = view(&app, &t.chief, &id).await;
    assert_eq!(seen["status"], "pending", "{seen}");
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new());
    assert_eq!(audit(&app, &t.admin, "approval.denied").await.len(), 0);
}

// --- Approve checks the pivot's readiness first -------------------------------------------------------

#[laravel::test(app = ddl_app)]
async fn approving_on_a_pivot_that_isnt_ready_is_503_and_stays_pending(app: Application) {
    common::migrated(&app).await;
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
    // The pivot loses its unique index after the request; the boot check sees it again.
    app.scope(async || common::drop_unique_indexes("chest_mark").await)
        .await
        .expect("the drop");
    let checked = app
        .scope(async || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())?;
            Ok::<_, laravel::Error>(backroom::relations::probe::check_db(&rt).await.is_err())
        })
        .await
        .expect("runtime");
    assert!(checked, "an unindexed writable pivot fails the check");

    let refused = decide(&app, &t.chief, &id, "approve").await;
    refused.assert_status(503);
    assert_eq!(error(&refused)["error"]["code"], "unavailable");
    let seen = view(&app, &t.bot, &id).await;
    assert_eq!(seen["status"], "pending", "{seen}");
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new());

    // Once the index is back, the same approval runs.
    sql(
        &app,
        "CREATE UNIQUE INDEX chest_mark_pair ON chest_mark (chest_id, mark_id)",
    )
    .await;
    decide(&app, &t.chief, &id, "approve").await.assert_ok();
    assert_eq!(chest_links(&app, 2).await, [2]);
}

// --- The pending replay -----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_keyed_pending_attach_replays_its_receipt_after_the_rule_or_the_links_change(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let first = builtin(
        &app,
        &t.bot,
        "chests",
        "attach.marks",
        "2",
        json!([3]),
        Some("k-pending"),
        false,
    )
    .await;
    first.assert_status(202);
    let receipt = first.json();
    let approvals = count(&app, "SELECT COUNT(*) FROM backroom_approvals").await;

    // The policy dropped the rule: the dry run says nothing waits, the retry still answers the receipt.
    let dry = backroom::testing::relation_rules_off(builtin(
        &app,
        &t.bot,
        "chests",
        "attach.marks",
        "2",
        json!([2]),
        None,
        true,
    ))
    .await;
    assert_eq!(dry.json()["approval"], Value::Null);
    let retried = backroom::testing::relation_rules_off(builtin(
        &app,
        &t.bot,
        "chests",
        "attach.marks",
        "2",
        json!([3]),
        Some("k-pending"),
        false,
    ))
    .await;
    retried.assert_status(202);
    assert_eq!(retried.json()["approval_id"], receipt["approval_id"]);
    assert_eq!(chest_links(&app, 2).await, Vec::<i64>::new(), "no write");

    // The key was attached by another path: the same receipt again.
    sql(&app, "INSERT INTO chest_mark (chest_id, mark_id) VALUES (2, 3)").await;
    let again = builtin(
        &app,
        &t.bot,
        "chests",
        "attach.marks",
        "2",
        json!([3]),
        Some("k-pending"),
        false,
    )
    .await;
    again.assert_status(202);
    assert_eq!(again.json()["approval_id"], receipt["approval_id"]);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_approvals").await,
        approvals,
        "no second approval"
    );
    assert_eq!(chest_links(&app, 2).await, [3]);
    // The same key for other ids is the key ledger's conflict.
    let other = builtin(
        &app,
        &t.bot,
        "chests",
        "attach.marks",
        "2",
        json!([2]),
        Some("k-pending"),
        false,
    )
    .await;
    other.assert_status(409);
}

// --- surfaces: MCP and `Acting` ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn mcp_and_acting_answer_the_pending_receipt(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let tools = common::mcp_tools(&app, &t.bot).await;
    let attach = tools
        .iter()
        .find(|tool| tool["name"] == "chests_attach")
        .expect("chests_attach");
    let result = app
        .post("/api/admin/mcp")
        .token(&t.bot)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": { "name": "chests_attach", "arguments": { "id": "1", "relation": "marks", "ids": [2] } } }))
        .header("accept", "application/json, text/event-stream")
        .await
        .json()["result"]
        .clone();
    assert_ne!(result["isError"], true, "{result}");
    let structured = &result["structuredContent"];
    assert_eq!(structured["status"], "pending_approval", "{result}");
    let validator = jsonschema::validator_for(&attach["outputSchema"]).expect("output schema");
    assert!(
        validator.is_valid(structured),
        "{structured}\n{}",
        attach["outputSchema"]
    );
    // The dry run reports the approval it would wait for.
    let dry = common::mcp_call(
        &app,
        &t.bot,
        "chests_detach",
        json!({ "id": "1", "relation": "marks", "ids": [1], "dry_run": true }),
    )
    .await;
    assert_eq!(
        dry["approval"],
        json!({ "by": ["lead", "chief"], "ttl_seconds": 7200 }),
        "{dry}"
    );

    // `Acting`, as the agent's live token: the request waits, and the chief approves it.
    let raw = t.bot.clone();
    let receipt = app
        .scope(async move || {
            let agent = backroom::security::tokens::authenticate(
                &laravel::resolve::<backroom::PanelRegistry>()
                    .await
                    .map(|registry| registry.default_panel().clone())
                    .expect("panel"),
                &raw,
            )
            .await?;
            let panel = backroom::panel().await?;
            panel
                .acting_as(agent)
                .resource("trays")
                .run(
                    "@attach.marks",
                    ActionRequest::targets(["1"]).input(json!({ "ids": [1] })),
                )
                .await?
                .pending()
        })
        .await
        .expect("a pending receipt");
    let approved = decide(&app, &t.chief, &receipt.approval_id, "approve").await;
    approved.assert_ok();
    assert_eq!(links(&app, "mark_tray", "tray_id", 1).await, [1]);
}

/// A relation change that waits carries its reason and says what it is, and its requester takes it
/// back: nothing is linked, and its key answers the withdrawn request.
#[laravel::test(app = app)]
async fn a_relation_request_has_a_reason_and_is_taken_back(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let ask = async || {
        app.post(format!("{API}/resources/chests/actions/%40attach.marks"))
            .token(&t.bot)
            .json(json!({
                "target_ids": ["2"], "input": { "ids": [2] }, "reason": "They belong together.",
                "idempotency_key": "attach-2",
            }))
            .await
    };
    let asked = ask().await;
    asked.assert_status(202);
    let id = asked.json()["approval_id"].as_str().expect("an approval").to_owned();
    let shown = view(&app, &t.chief, &id).await;
    assert_eq!(shown["request_reason"], "They belong together.", "{shown}");
    assert_eq!(shown["action_label"], "Attach marks", "{shown}");
    assert_eq!(shown["changed_since"], json!([]), "{shown}");
    sql(&app, "UPDATE m16_chests SET title = 'Renamed' WHERE id = 2").await;
    // The record's own fields are compared; what is linked shows as the request itself.
    sql(&app, "INSERT INTO chest_mark (chest_id, mark_id) VALUES (2, 3)").await;
    let shown = view(&app, &t.chief, &id).await;
    assert_eq!(
        shown["changed_since"],
        json!([{ "id": "2", "fields": ["title"] }]),
        "{shown}"
    );

    let withdrawn = decide(&app, &t.bot, &id, "withdraw").await;
    withdrawn.assert_ok();
    assert_eq!(withdrawn.json()["data"]["status"], "withdrawn");
    assert_eq!(chest_links(&app, 2).await, [3]);
    let again = ask().await.json();
    assert_eq!(
        (&again["status"], &again["approval_id"]),
        (&json!("withdrawn"), &json!(id)),
        "{again}"
    );

    // Over MCP, a relation tool takes a reason where one of its relations may wait.
    let tools = common::mcp_tools(&app, &t.bot).await;
    let takes = |name: &str| {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect("a tool");
        tool["inputSchema"]["properties"]["reason"].is_object()
    };
    assert!(takes("chests_attach") && takes("trays_detach") && !takes("racks_detach"));
    let args = json!({ "id": "2", "relation": "marks", "ids": [1], "reason": "Over MCP." });
    let asked = common::mcp_call(&app, &t.bot, "chests_attach", args).await;
    let id = asked["approval_id"].as_str().unwrap_or_else(|| panic!("{asked}"));
    assert_eq!(view(&app, &t.chief, id).await["request_reason"], "Over MCP.");
}

// --- frozen target hashes ---------------------------------------------------------------------------

/// The hash of article 1 below as an earlier build froze it. A build that hashes an unchanged row
/// another way would end every request that waits as stale.
const FROZEN: &str = "900f84f07b7ce744d5983649cee5d43a59091a084470a73d071904f3df611f96";

#[laravel::test(app = common::create)]
async fn a_hash_an_earlier_build_froze_still_matches_its_unchanged_row(app: Application) {
    sql(
        &app,
        "INSERT INTO articles (id, title, status, created_at, updated_at) \
         VALUES (1, 'Old draft', 'draft', '2026-12-01 00:00:00', '2026-12-01 00:00:00')",
    )
    .await;
    let request = backroom::schema::canonical::canonical_hash(&json!({
        "resource_slug": "articles",
        "target_ids": ["1"],
        "input": { "note": "ready" },
    }));
    sql(
        &app,
        &format!(
            "INSERT INTO backroom_approvals (id, idempotency_key, request_hash, resource_slug, action_name, \
             side_effect, target_ids, target_etag, input, approver_roles, status, requested_by_id, \
             requested_by_kind, requested_roles, expires_at, created_at, surface, trace_id) VALUES ('frozen', \
             'old-key', '{request}', 'articles', 'publish', 'mutating', '[\"1\"]', '{FROZEN}', \
             '{{\"note\":\"ready\"}}', '[\"admin\"]', 'pending', 'agent:moderator', 'agent', '[\"moderator\"]', \
             '2099-01-01 00:00:00', '2026-12-01 00:00:00', 'api', 'trace-frozen')"
        ),
    )
    .await;
    // The requester's live token, as an approve re-authenticates it.
    common::token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    sql(
        &app,
        "UPDATE backroom_approvals SET requested_token_id = \
         (SELECT id FROM backroom_tokens WHERE actor_id = 'agent:moderator') WHERE id = 'frozen'",
    )
    .await;
    // Given the contract its action has, only the frozen hash is left to compare.
    let contract = app
        .scope(async || backroom::testing::contract("main", "articles", "publish").await)
        .await
        .expect("read")
        .expect("publish");
    sql(
        &app,
        &format!("UPDATE backroom_approvals SET contract_json = '{contract}' WHERE id = 'frozen'"),
    )
    .await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let approved = decide(&app, &admin, "frozen", "approve").await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "executed", "the frozen hash still matches: {reply}");
    assert_eq!(stored(&app, "frozen", "target_etag").await, FROZEN);
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM articles WHERE id = 1 AND status = 'published'"
        )
        .await,
        1
    );
}

// --- regressions ----------------------------------------------------------------------------------------

/// A request that waits for approval plans on the parent `RequestChecks` selected; the
/// built-in doesn't read it a second time (here the parent goes between the two points, and the
/// request is still filed on the row the checks read; its execution then refuses it).
#[laravel::test(app = app)]
async fn a_request_that_waits_plans_on_the_parent_its_checks_selected(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let response = backroom::testing::at_relation_point(
        backroom::testing::RelationPoint::BeforePlan,
        inside_claim("DELETE FROM m16_chests WHERE id = 2"),
        builtin(&app, &t.bot, "chests", "attach.marks", "2", json!([2]), None, false),
    )
    .await;
    response.assert_status(202);
    assert_eq!(response.json()["status"], "pending_approval", "{}", response.text());
}

// --- more regressions ---------------------------------------------------------------------------------

/// Work that files `token`'s keyed `@attach.marks` of mark 2 on chest 2 (it waits for approval),
/// then runs `after`.
fn files_then(app: &Application, token: &str, key: &'static str, after: RaceWork) -> RaceWork {
    let (app, token) = (app.clone(), token.to_owned());
    std::sync::Arc::new(move || {
        let (app, token, after) = (app.clone(), token.clone(), after.clone());
        Box::pin(async move {
            let filed = builtin(
                &app,
                &token,
                "chests",
                "attach.marks",
                "2",
                json!([2]),
                Some(key),
                false,
            )
            .await;
            filed.assert_status(202);
            after().await;
        })
    })
}

/// A keyed request that passed its replay lookup loses its race at `RequestChecks`'
/// preflight. The winner (the same actor, key and body) files the approval, then the parent leaves
/// the porter's scope (the gated parent selection's `404`), or the pivot stops being ready (`503`):
/// the loser answers the winner's receipt, with no denied row.
#[laravel::test(app = ddl_app)]
async fn a_gated_loser_at_preflight_replays_its_winner(app: Application) {
    common::migrated(&app).await;
    seed(&app).await;
    let porter = common::token(&app, "user:porter", ActorKind::Human, &["porter"]).await;
    let loser = backroom::testing::at_relation_point(
        RelationPoint::AfterReplay,
        files_then(
            &app,
            &porter,
            "gated",
            inside_claim("UPDATE m16_chests SET title = 'Secret' WHERE id = 2"),
        ),
        builtin(
            &app,
            &porter,
            "chests",
            "attach.marks",
            "2",
            json!([2]),
            Some("gated"),
            false,
        ),
    )
    .await;
    loser.assert_status(202);
    let receipt = loser.json();
    assert_eq!(receipt["status"], "pending_approval", "{receipt}");
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE action_name = '@attach.marks'"
        )
        .await,
        1,
        "one request filed"
    );
    let filed: String = app
        .scope(async || {
            laravel::db::default_connection()?
                .query("SELECT id FROM backroom_approvals WHERE action_name = '@attach.marks'")
                .scalar::<String>()
                .await
        })
        .await
        .expect("an approval read")
        .expect("the winner's approval");
    assert_eq!(receipt["approval_id"], filed.as_str(), "the winner's receipt");
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'"
        )
        .await,
        0
    );
    sql(&app, "UPDATE m16_chests SET title = 'Second' WHERE id = 2").await;

    // The pivot's readiness: the winner files, then `chest_mark` loses its unique index.
    let unready: RaceWork = std::sync::Arc::new(|| {
        Box::pin(async {
            common::drop_unique_indexes("chest_mark").await.expect("the drop");
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("runtime");
            assert!(backroom::relations::probe::check_db(&rt).await.is_err());
        })
    });
    let loser = backroom::testing::at_relation_point(
        RelationPoint::AfterReplay,
        files_then(&app, &porter, "unready", unready),
        builtin(
            &app,
            &porter,
            "chests",
            "attach.marks",
            "2",
            json!([2]),
            Some("unready"),
            false,
        ),
    )
    .await;
    loser.assert_status(202);
    assert_eq!(loser.json()["status"], "pending_approval", "{}", loser.text());
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE action_name = '@attach.marks'"
        )
        .await,
        2
    );
}

/// The approve reply projects nothing relation-specific (it only strips the frozen input),
/// so a target access hook that fails once the decision committed can't fail the reply: the chief's
/// mark reads fail after the attach commits, and approve still answers its success.
#[laravel::test(app = app)]
async fn an_approve_reply_never_projects_so_a_failing_access_hook_cant_fail_it(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    sql(&app, "UPDATE m16_chests SET title = 'Fragile' WHERE id = 2").await;
    let chief = common::token(&app, "user:fragile-chief", ActorKind::Human, &["chief"]).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "2", json!([2])).await;
    let approved = decide(&app, &chief, &id, "approve").await;
    approved.assert_ok();
    let reply = approved.json()["data"].clone();
    assert_eq!(reply["status"], "executed", "{reply}");
    assert_eq!(reply["input"], json!({}), "the frozen input stays internal: {reply}");
    assert!(reply["diff_preview"].get("input").is_none(), "{reply}");
    assert!(reply["diff_preview"].get("relations").is_none(), "{reply}");
    assert_eq!(chest_links(&app, 2).await, [2]);
}

/// How many times the resolving panel's `actor_resolver` ran.
static RESOLVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The panel with an `actor_resolver` that counts its calls (every session user is an editor).
fn resolving_app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16-approvals")
            .admin_roles(["admin"])
            .actor_resolver(|user_id: Value| async move {
                // Token holders (the approvers) resolve as their tokens' people, and only
                // the session requester `user:7` is counted.
                if let Some(person) = common::token_user(user_id.clone()).await? {
                    return Ok(Some(person));
                }
                if user_id == json!(7) {
                    RESOLVED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                Ok(Some(ResolvedHuman::new(["editor"])))
            })
            .discover(module_path!()),
    )
    .create()
}

/// Approving a relation request reloads its requester once, inside the claim,
/// not before the transaction too: a session user's requester is resolved through the
/// host's `actor_resolver` exactly once per approve.
#[laravel::test(app = resolving_app)]
async fn an_approved_relation_request_reloads_its_requester_only_under_the_claim(app: Application) {
    use std::sync::atomic::Ordering;
    seed(&app).await;
    let t = tokens(&app).await;
    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let editor = Actor::human("user:7").roles(["editor"]);
            panel
                .acting_as(editor)
                .resource("chests")
                .run(
                    "@attach.marks",
                    ActionRequest::targets(["2"]).input(json!({ "ids": [2] })),
                )
                .await?
                .pending()
        })
        .await
        .expect("a pending receipt");
    let before = RESOLVED.load(Ordering::SeqCst);
    let approved = decide(&app, &t.chief, &receipt.approval_id, "approve").await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    assert_eq!(chest_links(&app, 2).await, [2]);
    assert_eq!(
        RESOLVED.load(Ordering::SeqCst) - before,
        1,
        "the requester is resolved once, under the claim"
    );
}

/// A relation request granted under other approver roles (an older
/// deploy's rule) is refused at approval, and every viewer keeps the reason.
#[laravel::test(app = app)]
async fn a_relation_request_whose_approver_roles_changed_is_refused(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let id = pending(&app, &t.bot, "chests", "attach.marks", "1", json!([3])).await;
    sql(
        &app,
        &format!("UPDATE backroom_approvals SET approver_roles = '[\"chief\",\"legacy\"]' WHERE id = '{id}'"),
    )
    .await;
    let response = decide(&app, &t.chief, &id, "approve").await;
    response.assert_status(403);
    assert_eq!(
        response.json()["error"]["key"],
        "refusal.approval_requirement_changed",
        "{}",
        response.text()
    );
    assert_eq!(chest_links(&app, 1).await, [1, 4], "nothing written");
    let seen = view(&app, &t.bot, &id).await;
    assert_eq!(seen["status"], "rejected", "{seen}");
    assert_eq!(
        seen["decision_reason_i18n"]["key"], "refusal.approval_requirement_changed",
        "{seen}"
    );
}

// --- Whose language ------------------------------------------------------------------------------

fn russian_app() -> Application {
    common::configure_with(panel().language("ru")).create()
}

/// The app's own code approves in the language it runs in, and its checks stay in it.
#[laravel::test(app = russian_app)]
async fn the_apps_code_approves_in_its_own_language(app: Application) {
    seed(&app).await;
    let tokens = tokens(&app).await;
    let id = pending(&app, &tokens.admin, "chests", "attach.marks", "2", json!([4])).await;
    // A lead no other test has, since they share `SPOKEN`.
    common::ensure_token_user(&app, "user:coded-lead", ActorKind::Human, &["lead"]).await;
    app.scope(async move || {
        laravel::lang::set_locale("pt_BR");
        let lead = Actor::human("user:coded-lead").roles(["lead"]);
        backroom::panel()
            .await?
            .acting_as(lead)
            .approve(id.as_str(), None)
            .await
    })
    .await
    .expect("approved");
    let spoken = SPOKEN.lock().expect("spoken").clone();
    let lead: Vec<_> = spoken.iter().filter(|(id, _)| id == "user:coded-lead").collect();
    assert!(
        !lead.is_empty() && lead.iter().all(|(_, locale)| locale == "pt_BR"),
        "{spoken:?}"
    );
}

/// An approved change runs in its requester's language, not its approver's. The checks on the
/// approver stay in the approver's.
#[laravel::test(app = russian_app)]
async fn an_approved_change_speaks_its_requesters_language(app: Application) {
    seed(&app).await;
    let tokens = tokens(&app).await;
    sql(&app, "UPDATE m16_chests SET title = 'Speaking' WHERE id = 2").await;
    let id = pending(&app, &tokens.admin, "chests", "attach.marks", "2", json!([4])).await;
    // As if asked for in the browser, in Russian.
    sql(
        &app,
        &format!("UPDATE backroom_approvals SET locale = 'ru' WHERE id = '{id}'"),
    )
    .await;
    decide(&app, &tokens.lead, &id, "approve").await.assert_ok();
    let spoken = SPOKEN.lock().expect("spoken").clone();
    let lead: Vec<_> = spoken.iter().filter(|(id, _)| id == "user:lead").collect();
    assert!(
        !lead.is_empty() && lead.iter().all(|(_, locale)| locale == "en"),
        "{spoken:?}"
    );
    assert!(spoken.iter().any(|(_, locale)| locale == "ru"), "{spoken:?}");
    assert_eq!(chest_links(&app, 2).await, [4]);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM m16_marks WHERE id = 6 AND name = 'ru'").await,
        1
    );
}

/// The write schemas offer only the halves of a delta that a write may carry; the rest is sent
/// through attach and detach.
#[laravel::test(app = app)]
async fn write_schemas_leave_out_what_waits_for_a_person(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let careful = careful(&app).await;
    let halves = |tools: &[Value], name: &str| {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect("listed");
        let marks = &tool["inputSchema"]["properties"]["marks"];
        let names: Vec<String> = marks["properties"]
            .as_object()
            .map(|halves| halves.keys().cloned().collect())
            .unwrap_or_default();
        (names, marks["description"].as_str().unwrap_or_default().to_owned())
    };
    // The agent's mode holds its removals from a pivot that holds data.
    let tools = common::mcp_tools(&app, &careful).await;
    let (offered, told) = halves(&tools, "hoppers_update");
    assert_eq!(offered, ["add"], "{told}");
    assert!(told.contains("`hoppers_detach`"), "{told}");
    // A create has nothing to unlink, and doesn't speak of it.
    let (offered, told) = halves(&tools, "hoppers_create");
    assert_eq!(offered, ["add"], "{told}");
    assert!(!told.contains("remove") && !told.contains("detach"), "{told}");
    // A declared rule holds both, so the tool has no such argument.
    let chests = tools
        .iter()
        .find(|tool| tool["name"] == "chests_update")
        .expect("listed");
    assert!(chests["inputSchema"]["properties"].get("marks").is_none(), "{chests}");
    // Nothing holds an autonomous agent's.
    let tools = common::mcp_tools(&app, &t.bot).await;
    assert_eq!(halves(&tools, "hoppers_update").0, ["add", "remove"]);

    // The manifest says the same, and a person still reads that the field is theirs to change.
    let update = |schema: &Value, slug: &str| {
        let resource = schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
            .expect("listed")
            .clone();
        let marks = resource["fields"]
            .as_array()
            .and_then(|fields| fields.iter().find(|field| field["x-admin"]["name"] == "marks"))
            .expect("marks")
            .clone();
        assert_eq!(marks["x-admin"]["writable_on_update"], true, "{marks}");
        marks["x-admin"]["update_schema"]["properties"].clone()
    };
    let agents = get(&app, &careful, "/schema").await;
    assert!(update(&agents, "hoppers").get("remove").is_none());
    let persons = get(&app, &t.editor, "/schema").await;
    assert!(update(&persons, "hoppers").get("remove").is_some());
    assert_eq!(update(&persons, "chests"), json!({}));
}
