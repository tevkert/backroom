//! Field-delta races on a file-backed SQLite database with a real pool, so two
//! requests' transactions overlap. Every race ends as some serial order would: the final links,
//! and the audit rows, which equal the rows actually changed.
//!
//! Two requests race through an [`Overlap`] barrier: the first one, at
//! `AfterParentLock`, says it holds the parent lock; the second is sent only then, and when it is
//! a built-in it says where it got (its `BeforeRoot`, or its whole reply) before the first lets the
//! lock go. So the order is forced, not left to how `join!` happens to poll.
//!
//! Races an outside writer would cause between the re-plan and the write are forced with
//! `backroom::testing::relation_race`: a stale re-plan (the pivot insert hits the unique index, or
//! the delete count is short), work run inside the transaction just before the re-plan (a target
//! trashed or moved out of scope), or a race reported after the hooks and the audit ran (the whole
//! root runs again). PostgreSQL's deadlock between two writable pivots locked in opposite orders
//! waits for a PostgreSQL harness.

use crate::common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use backroom::prelude::*;
use backroom::testing::{Race, RelationPoint};
use laravel::db::Values;
use laravel::model::{BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";

#[model(table = "m16_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    #[belongs_to_many(table = "post_topic")]
    pub topics: BelongsToMany<Topic>,
}

#[backroom::resource]
impl ModelResource for Post {
    fn fields(f: &mut Fields<Self>) {
        f.many(Post::topics).write_roles(["admin", "editor"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["editor"], Ops::READ | Ops::WRITE, field(Post::tenant_id).eq(1))
    }

    /// An actor in [`MOVED`] updates tenant 2's posts only now, and one in
    /// [`DENIED`] updates none (its `Get` and `List` stay tenant 1's).
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let id = ctx.actor.id.clone();
        if op != Op::Update {
            return Ok(decided);
        }
        // The steps of a relation root note where the `Update` policy runs.
        if id.starts_with("user:steps") {
            backroom::testing::note_relation_step("policy Update");
        }
        if listed(&DENIED, &id) {
            return Ok(Access::Deny);
        }
        if listed(&MOVED, &id) {
            return Ok(Access::Scope(FilterExpr::eq("tenant_id", 2)));
        }
        Ok(decided)
    }

    async fn after_attach(ctx: &AdminContext, parent: &Self, relation: &str, keys: &[Value]) -> backroom::Result<()> {
        if parent.title == "mover" {
            // The winner's hook moves the parent out of the editor's scope.
            laravel::db::table("m16_posts")
                .filter(laravel::db::col("id").eq(parent.id))
                .update(Values::new().set("tenant_id", 2_i64))
                .await?;
        }
        if ctx.actor.id == "user:fragile" {
            // Once the write commits, this actor's topic reads fail.
            laravel::db::after_commit(async || {
                FRAGILE.store(true, Ordering::SeqCst);
                Ok::<_, laravel::Error>(())
            })
            .await?;
        }
        log("attached", parent.id, relation, keys).await?;
        let (parent, relation, keys) = (parent.id, relation.to_owned(), keys.to_vec());
        laravel::db::after_commit(async move || {
            log("committed", parent, &relation, &keys)
                .await
                .map_err(BackroomError::into_laravel)
        })
        .await?;
        Ok(())
    }

    async fn after_detach(_ctx: &AdminContext, parent: &Self, relation: &str, keys: &[Value]) -> backroom::Result<()> {
        log("detached", parent.id, relation, keys).await
    }
}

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

/// A topic; `editor` lists and opens the topics that aren't hidden.
#[model(table = "m16_topics")]
#[derive(Admin)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    pub hidden: bool,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Topic {
    fn policy() -> Policy<Self> {
        Policy::admins().scope(["editor"], Ops::LIST | Ops::GET, field(Topic::hidden).eq(false))
    }

    /// `user:fragile`'s topic reads fail once [`FRAGILE`] is set.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let fails = ctx.actor.id == "user:fragile" && FRAGILE.load(Ordering::SeqCst);
        let _ = op;
        if fails {
            return Err(BackroomError::Internal("the topic store is down".to_owned()));
        }
        Ok(decided)
    }
}

/// Actors whose post `Update` scope is tenant 2's (each test uses its own actor).
static MOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Actors whose post `Update` is denied.
static DENIED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Set after `user:fragile`'s attach commits.
static FRAGILE: AtomicBool = AtomicBool::new(false);

fn listed(list: &Mutex<Vec<String>>, id: &str) -> bool {
    list.lock().expect("list").iter().any(|listed| listed == id)
}

/// Work that puts `actor` in `list` (a change to its access rule while its request waits).
fn moves(list: &'static Mutex<Vec<String>>, actor: &str) -> backroom::testing::RaceWork {
    let actor = actor.to_owned();
    Arc::new(move || {
        let actor = actor.clone();
        Box::pin(async move { list.lock().expect("list").push(actor) })
    })
}

/// How long the first request of an [`Overlap`] keeps the parent lock once the second one is on
/// its way.
const HOLD: Duration = Duration::from_millis(150);

/// A barrier between two requests on one parent (these races used to `join!` two
/// requests, and could pass without overlapping).
#[derive(Clone, Default)]
struct Overlap {
    /// The first request holds the parent lock.
    locked: Arc<Notify>,
    /// The second request got where it was told to.
    arrived: Arc<Notify>,
}

impl Overlap {
    /// The first request's work at `AfterParentLock`: it says it holds the lock, waits for the
    /// second request to arrive when `wait` (a built-in says so; a `PATCH` has no point before its
    /// root), then keeps the lock [`HOLD`] longer.
    fn hold(&self, wait: bool) -> backroom::testing::RaceWork {
        let this = self.clone();
        Arc::new(move || {
            let this = this.clone();
            Box::pin(async move {
                this.locked.notify_one();
                if wait {
                    within(this.arrived.notified(), "the second request to arrive").await;
                }
                tokio::time::sleep(HOLD).await;
            })
        })
    }

    /// The second request's work at a point before its own lock: it waits until the first holds
    /// the lock, then says it arrived when `arrive`.
    fn when_locked(&self, arrive: bool) -> backroom::testing::RaceWork {
        let this = self.clone();
        Arc::new(move || {
            let this = this.clone();
            Box::pin(async move {
                within(this.locked.notified(), "the first request to hold the lock").await;
                if arrive {
                    this.arrived.notify_one();
                }
            })
        })
    }

    /// The second request, sent only once the first holds the parent lock.
    async fn after_lock<F: Future>(&self, request: F) -> F::Output {
        within(self.locked.notified(), "the first request to hold the lock").await;
        request.await
    }

    /// The second request at `point` (a built-in's `BeforeRoot` or `BeforePlan`), arriving there
    /// once the first holds the lock.
    async fn arrive_at<F: Future>(&self, point: RelationPoint, request: F) -> F::Output {
        backroom::testing::at_relation_point(point, self.when_locked(true), request).await
    }

    /// The second request planned while the first holds the lock (at `BeforePlan`), arriving only
    /// with its whole reply: it never needs the lock.
    async fn done_while_locked<F: Future>(&self, request: F) -> F::Output {
        let reply =
            backroom::testing::at_relation_point(RelationPoint::BeforePlan, self.when_locked(false), request).await;
        self.arrived.notify_one();
        reply
    }
}

/// `wait` within 10 s, else the test fails naming `what` it waited for.
async fn within(wait: impl Future<Output = ()>, what: &str) {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// The first request of an [`Overlap`], holding the parent lock at `AfterParentLock`.
async fn holding<F: Future>(overlap: &Overlap, wait: bool, request: F) -> F::Output {
    backroom::testing::at_relation_point(RelationPoint::AfterParentLock, overlap.hold(wait), request).await
}

/// One request with each token first, so neither refreshes its token's `last_used_at` (a write)
/// while the other holds SQLite's writer lock.
async fn warm(app: &Application, tokens: [&str; 2]) {
    for token in tokens {
        app.get(format!("{API}/resources/posts/records/1"))
            .token(token)
            .await
            .assert_ok();
    }
}

/// The test application on its own scratch database, with the configured pool (no
/// `refresh_database`, which would pin one connection): a file on SQLite, a database on a server.
fn app() -> Application {
    common::configure_scratch(
        BackroomPanel::new("m16races")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

/// Migrates, then seeds topics 1, 3, 6 and 12 and posts 1 (`title`, tenant 1) → 1, 3, and 2
/// (tenant 1) → nothing. Returns an admin's and an editor's tokens.
async fn setup(app: &Application, title: &str) -> (String, String) {
    use laravel::testing::MakesConsoleRequests;

    app.command("migrate").await.assert_successful();
    let title = title.to_owned();
    app.scope(async move || {
        for (id, name) in [(1, "red"), (3, "green"), (6, "six"), (12, "twelve")] {
            laravel::db::table("m16_topics")
                .insert(
                    Values::new()
                        .set("id", id)
                        .set("name", name.to_owned())
                        .set("hidden", false),
                )
                .await?;
        }
        for title in [title.as_str(), "plain"] {
            laravel::db::table("m16_posts")
                .insert(Values::new().set("title", title.to_owned()).set("tenant_id", 1_i64))
                .await?;
        }
        for topic in [1_i64, 3] {
            laravel::db::table("post_topic")
                .insert(Values::new().set("post_id", 1_i64).set("topic_id", topic))
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seed");
    (
        common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        common::token(app, "user:editor", ActorKind::Human, &["editor"]).await,
    )
}

async fn delta(app: &Application, token: &str, id: i64, delta: Value) -> TestResponse {
    app.patch(format!("{API}/resources/posts/records/{id}"))
        .token(token)
        .json(json!({ "topics": delta }))
        .await
}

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

/// The ids of the `ok` rows of `event` about posts, oldest first.
async fn audited(app: &Application, admin: &str, event: &str) -> Vec<Value> {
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
        .filter(|row| row["resource_slug"] == "posts" && row["outcome"] == "ok")
        .map(|row| row["after"]["ids"].clone())
        .collect();
    rows.reverse();
    rows
}

async fn hook_events(app: &Application) -> Vec<(String, String)> {
    app.scope(async || {
        let rows = laravel::db::table("m16_hook_log")
            .select(["event", "keys"])
            .order_by(laravel::db::col("id").asc())
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("hook log")
}

/// The admin's delta is sent while the editor's holds the parent lock, so it waits for it.
#[laravel::test(app = app)]
async fn two_concurrent_deltas_on_one_parent_both_apply(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    warm(&app, [&admin, &editor]).await;
    let overlap = Overlap::default();
    let (first, second) = tokio::join!(
        holding(&overlap, false, delta(&app, &editor, 1, json!({ "add": [6] }))),
        overlap.after_lock(delta(&app, &admin, 1, json!({ "add": [12], "remove": [1] }))),
    );
    first.assert_ok();
    second.assert_ok();
    assert_eq!(links(&app, 1).await, [3, 6, 12]);
    assert_eq!(
        audited(&app, &admin, "relation.attached").await,
        [json!([6]), json!([12])]
    );
    assert_eq!(audited(&app, &admin, "relation.detached").await, [json!([1])]);
}

/// The detach is sent while the attach holds the parent lock: its plan before the root sees no
/// link, and its plan under the lock sees the attach's, so it detaches it.
#[laravel::test(app = app)]
async fn attach_and_detach_of_one_key_end_in_a_serial_order(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    warm(&app, [&admin, &editor]).await;
    let overlap = Overlap::default();
    let (attach, detach) = tokio::join!(
        holding(&overlap, false, delta(&app, &editor, 1, json!({ "add": [6] }))),
        overlap.after_lock(delta(&app, &admin, 1, json!({ "remove": [6] }))),
    );
    attach.assert_ok();
    detach.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(audited(&app, &admin, "relation.detached").await, [json!([6])]);
}

#[laravel::test(app = app)]
async fn an_outside_insert_of_the_same_edge_is_retried_and_ends_unchanged(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let response =
        backroom::testing::relation_race(Race::StalePlan, 1, delta(&app, &editor, 1, json!({ "add": [1] }))).await;
    response.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());
    assert!(hook_events(&app).await.is_empty());
}

#[laravel::test(app = app)]
async fn an_outside_delete_of_an_edge_being_detached_is_retried(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let response =
        backroom::testing::relation_race(Race::StalePlan, 1, delta(&app, &editor, 1, json!({ "remove": [6] }))).await;
    response.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.detached").await.is_empty());
}

#[laravel::test(app = app)]
async fn a_second_race_in_a_row_is_409_record_changed(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let response =
        backroom::testing::relation_race(Race::StalePlan, 2, delta(&app, &editor, 1, json!({ "add": [1, 6] }))).await;
    response.assert_status(409);
    assert_eq!(response.json()["error"]["code"], "record_changed");
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());
}

#[laravel::test(app = app)]
async fn a_target_trashed_or_moved_out_of_scope_during_an_attach_is_422(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    for (column, value) in [("deleted_at", json!("2026-01-01T00:00:00Z")), ("hidden", json!(true))] {
        let change: backroom::testing::RaceWork = Arc::new(move || {
            let value = value.clone();
            Box::pin(async move {
                let values = match column {
                    // Typed, so every database takes it.
                    "deleted_at" => Values::new().set(
                        column,
                        value
                            .as_str()
                            .map(|text| text.parse::<laravel::time::Timestamp>().expect("time")),
                    ),
                    _ => Values::new().set(column, value.as_bool().unwrap_or(false)),
                };
                laravel::db::table("m16_topics")
                    .filter(laravel::db::col("id").eq(6_i64))
                    .update(values)
                    .await
                    .expect("the outside write");
            })
        });
        let response = backroom::testing::relation_race(
            Race::BeforePlan(change),
            1,
            delta(&app, &editor, 1, json!({ "add": [6] })),
        )
        .await;
        response.assert_status(422);
        assert_eq!(
            response.json()["error"]["fields"]["topics"],
            json!(["Some of these items aren't available."]),
            "{column}"
        );
    }
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());
}

/// Two **relation** writers on one parent, on SQLite: a delta with `If-Match` against a
/// delta without one, then a versioned delta against an `@attach` / `@detach` built-in. Every
/// writer is a relation write, so each root runs under `retry_root!` (a busy upgrade is retried
/// with or without a precondition), and all of them complete. Each pair is an [`Overlap`]: the
/// versioned delta waits behind an unversioned one, a built-in arrives at its root while a
/// versioned delta holds the lock, and a versioned delta waits behind a built-in.
#[laravel::test(app = app)]
async fn two_sqlite_writers_on_one_parent_complete_with_and_without_a_version(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    warm(&app, [&admin, &editor]).await;
    let version = async || {
        let response = app.get(format!("{API}/resources/posts/records/1")).token(&editor).await;
        response.assert_ok();
        response.json()["version"].as_str().expect("a version").to_owned()
    };
    let versioned = |token: &str, version: &str, body: Value| {
        app.patch(format!("{API}/resources/posts/records/1"))
            .token(token)
            .header("if-match", format!("\"{version}\""))
            .json(body)
    };
    // A versioned delta waits behind an unversioned one.
    let current = version().await;
    let overlap = Overlap::default();
    let (first, second) = tokio::join!(
        holding(&overlap, false, delta(&app, &admin, 1, json!({ "add": [12] }))),
        overlap.after_lock(versioned(&editor, &current, json!({ "topics": { "add": [6] } })).into_future()),
    );
    first.assert_ok();
    second.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3, 6, 12]);
    // An unversioned built-in reaches its root while a versioned delta holds the lock.
    let current = version().await;
    let overlap = Overlap::default();
    let (first, second) = tokio::join!(
        holding(
            &overlap,
            true,
            versioned(&editor, &current, json!({ "topics": { "remove": [6] } })).into_future()
        ),
        overlap.arrive_at(
            RelationPoint::BeforeRoot,
            builtin(&app, &admin, "detach", 1, json!([1]), None)
        ),
    );
    first.assert_ok();
    second.assert_ok();
    assert_eq!(second.json()["result"]["detached"], json!([1]));
    // A versioned delta waits behind an unversioned built-in.
    let current = version().await;
    let overlap = Overlap::default();
    let (first, second) = tokio::join!(
        holding(&overlap, false, builtin(&app, &editor, "attach", 1, json!([6]), None)),
        overlap
            .after_lock(versioned(&admin, &current, json!({ "topics": { "add": [1], "remove": [12] } })).into_future()),
    );
    first.assert_ok();
    second.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
}

#[laravel::test(app = app)]
async fn a_create_with_deltas_retries_at_the_root(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let response = backroom::testing::relation_race(
        Race::AfterAudit,
        1,
        app.post(format!("{API}/resources/posts"))
            .token(&editor)
            .json(json!({ "title": "Third", "tenant_id": 1, "topics": { "add": [6] } }))
            .into_future(),
    )
    .await;
    response.assert_status(201);
    let id = response.json()["data"]["id"].as_i64().expect("an id");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m16_posts").await, 3);
    assert_eq!(links(&app, id).await, [6]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    let created = app
        .get(format!("{API}/audit?event=resource.created"))
        .token(&admin)
        .await
        .json();
    assert_eq!(created["data"].as_array().map(Vec::len), Some(1));
}

#[laravel::test(app = app)]
async fn a_retried_root_runs_hooks_again_and_after_commit_work_once(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let response =
        backroom::testing::relation_race(Race::AfterAudit, 1, delta(&app, &editor, 1, json!({ "add": [6] }))).await;
    response.assert_ok();
    assert_eq!(
        hook_events(&app).await,
        [
            ("attached".to_owned(), "[6]".to_owned()),
            ("committed".to_owned(), "[6]".to_owned()),
        ]
    );
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
}

// --- the relation built-ins --------------------------------------------------------------------------

/// `POST …/actions/@<op>.topics` on post `id`, optionally keyed.
async fn builtin(app: &Application, token: &str, op: &str, id: i64, ids: Value, key: Option<&str>) -> TestResponse {
    let mut body = json!({ "target_ids": [id.to_string()], "input": { "ids": ids } });
    if let Some(key) = key {
        body["idempotency_key"] = key.into();
    }
    app.post(format!("{API}/resources/posts/actions/%40{op}.topics"))
        .token(token)
        .json(body)
        .await
}

/// Each built-in is planned, and answers, while the other holds the parent lock with its write not
/// yet made: it plans on the state before that write, so it's a no-op, and the two end as if it ran
/// first. Then the same with the roles swapped.
#[laravel::test(app = app)]
async fn attach_and_detach_builtins_of_one_key_end_in_a_serial_order(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    warm(&app, [&admin, &editor]).await;
    // The detach answers while the attach holds the lock: nothing to detach yet.
    let overlap = Overlap::default();
    let (attach, detach) = tokio::join!(
        holding(&overlap, true, builtin(&app, &editor, "attach", 1, json!([6]), None)),
        overlap.done_while_locked(builtin(&app, &admin, "detach", 1, json!([6]), None)),
    );
    attach.assert_ok();
    detach.assert_ok();
    assert_eq!(attach.json()["result"]["attached"], json!([6]));
    assert_eq!(detach.json()["result"]["detached"], json!([]));
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
    // The attach answers while the detach holds the lock: 6 is still linked.
    let overlap = Overlap::default();
    let (detach, attach) = tokio::join!(
        holding(&overlap, true, builtin(&app, &admin, "detach", 1, json!([6]), None)),
        overlap.done_while_locked(builtin(&app, &editor, "attach", 1, json!([6]), None)),
    );
    detach.assert_ok();
    attach.assert_ok();
    assert_eq!(detach.json()["result"]["detached"], json!([6]));
    assert_eq!(attach.json()["result"]["attached"], json!([]));
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(audited(&app, &admin, "relation.detached").await, [json!([6])]);
}

/// The second request with the key arrives at its root while the first holds the lock with its
/// claim not yet committed: its replay lookup found nothing, so its own claim in the root is the
/// duplicate.
#[laravel::test(app = app)]
async fn two_keyed_attaches_with_one_key_write_once(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    warm(&app, [&admin, &editor]).await;
    let overlap = Overlap::default();
    let (first, second) = tokio::join!(
        holding(
            &overlap,
            true,
            builtin(&app, &editor, "attach", 1, json!([6]), Some("same"))
        ),
        overlap.arrive_at(
            RelationPoint::BeforeRoot,
            builtin(&app, &editor, "attach", 1, json!([6]), Some("same"))
        ),
    );
    first.assert_ok();
    // The loser answers the winner's receipt (`already_ran`), never a second write or a 503.
    second.assert_status(409);
    assert_eq!(second.json()["error"]["code"], "already_ran", "{}", second.text());
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_action_keys").await,
        1
    );
}

#[laravel::test(app = app)]
async fn a_stale_builtin_plan_is_retried_at_the_root(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    // The edge appeared between the request's plan and the locks: the plan under the locks leaves
    // it unchanged, and nothing is audited.
    let link: backroom::testing::RaceWork = Arc::new(|| {
        Box::pin(async {
            laravel::db::table("post_topic")
                .insert(Values::new().set("post_id", 1_i64).set("topic_id", 12_i64))
                .await
                .expect("the outside write");
        })
    });
    let request = builtin(&app, &editor, "attach", 1, json!([12]), Some("k"));
    let response = backroom::testing::relation_race(Race::BeforePlan(link), 1, request).await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"],
        json!({ "attached": [], "detached": [], "unchanged": [12] })
    );
    assert_eq!(links(&app, 1).await, [1, 3, 12]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());
    // A race after the audit row: the retried root writes once, with one claim.
    let request = builtin(&app, &editor, "attach", 1, json!([6]), Some("k2"));
    let response = backroom::testing::relation_race(Race::AfterAudit, 1, request).await;
    response.assert_ok();
    assert_eq!(links(&app, 1).await, [1, 3, 6, 12]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_action_keys").await,
        2
    );
    assert_eq!(
        hook_events(&app).await,
        [
            ("attached".to_owned(), "[6]".to_owned()),
            ("committed".to_owned(), "[6]".to_owned()),
        ]
    );
}

// --- regressions ----------------------------------------------------------------------------------------

/// The `denied` audit rows `actor` has.
async fn denials(app: &Application, actor: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied' AND actor_id = '{actor}'"),
    )
    .await
}

async fn ledger_rows(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_action_keys").await
}

/// A field-delta update reads its parent under the actor's `Update` scope as it is once the
/// parent lock is held. The access rule moves the actor to tenant 2 while the request waits: tenant
/// 1's post is a masking `404` and its links stay; a deny while waiting is `403` with a denied row.
#[laravel::test(app = app)]
async fn a_delta_update_reads_its_parent_under_the_update_scope_after_the_lock(app: Application) {
    let (admin, _) = setup(&app, "First").await;
    let mover = common::token(&app, "user:mover-update", ActorKind::Human, &["editor"]).await;
    let response = backroom::testing::at_relation_point(
        RelationPoint::AfterParentLock,
        moves(&MOVED, "user:mover-update"),
        delta(&app, &mover, 1, json!({ "add": [6] })),
    )
    .await;
    response.assert_status(404);
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());

    let denied = common::token(&app, "user:denied-update", ActorKind::Human, &["editor"]).await;
    let response = backroom::testing::at_relation_point(
        RelationPoint::AfterParentLock,
        moves(&DENIED, "user:denied-update"),
        delta(&app, &denied, 1, json!({ "add": [6] })),
    )
    .await;
    response.assert_status(403);
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert_eq!(denials(&app, "user:denied-update").await, 1);
}

/// An immediate `@attach` reads its parent under the action scope as the run composes it, as it
/// is once the parent lock is held: `404` (and its key's claim rolled back), or `403` with a denied
/// row for an operation denied while waiting.
#[laravel::test(app = app)]
async fn an_immediate_builtin_reads_its_parent_under_the_action_scope_after_the_lock(app: Application) {
    let (admin, _) = setup(&app, "First").await;
    let mover = common::token(&app, "user:mover-builtin", ActorKind::Human, &["editor"]).await;
    let response = backroom::testing::at_relation_point(
        RelationPoint::AfterParentLock,
        moves(&MOVED, "user:mover-builtin"),
        builtin(&app, &mover, "attach", 1, json!([6]), Some("moved")),
    )
    .await;
    response.assert_status(404);
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert!(audited(&app, &admin, "relation.attached").await.is_empty());
    assert_eq!(ledger_rows(&app).await, 0, "the claim rolled back with the root");

    let denied = common::token(&app, "user:denied-builtin", ActorKind::Human, &["editor"]).await;
    let response = backroom::testing::at_relation_point(
        RelationPoint::AfterParentLock,
        moves(&DENIED, "user:denied-builtin"),
        builtin(&app, &denied, "attach", 1, json!([6]), Some("denied")),
    )
    .await;
    response.assert_status(403);
    assert_eq!(links(&app, 1).await, [1, 3]);
    assert_eq!(denials(&app, "user:denied-builtin").await, 1);
    assert_eq!(ledger_rows(&app).await, 0);
}

/// Work that runs the winner: `token`'s keyed `@attach.topics` of `ids` on post 1, which succeeds.
fn winner(app: &Application, token: &str, ids: Value, key: &'static str) -> backroom::testing::RaceWork {
    let (app, token) = (app.clone(), token.to_owned());
    Arc::new(move || {
        let (app, token, ids) = (app.clone(), token.clone(), ids.clone());
        Box::pin(async move {
            builtin(&app, &token, "attach", 1, ids, Some(key)).await.assert_ok();
        })
    })
}

/// The loser answers the winner's receipt (`409 already_ran`), with no denied row.
async fn assert_replayed(app: &Application, admin: &str, loser: &TestResponse) {
    loser.assert_status(409);
    assert_eq!(loser.json()["error"]["code"], "already_ran", "{}", loser.text());
    assert_eq!(audited(app, admin, "relation.attached").await, [json!([6])]);
    assert_eq!(ledger_rows(app).await, 1);
    assert_eq!(denials(app, "user:editor").await, 0);
}

/// The winner committed after the loser's replay lookup and made the loser's request a
/// no-op: the loser replays the winner instead of answering "Nothing changed".
#[laravel::test(app = app)]
async fn a_loser_made_a_no_op_by_its_winner_replays_it(app: Application) {
    let (admin, editor) = setup(&app, "First").await;
    let loser = backroom::testing::at_relation_point(
        RelationPoint::BeforePlan,
        winner(&app, &editor, json!([6]), "same"),
        builtin(&app, &editor, "attach", 1, json!([6]), Some("same")),
    )
    .await;
    assert_replayed(&app, &admin, &loser).await;
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
}

/// The winner's `after_attach` moved the parent out of the editor's scope after the
/// loser's replay lookup: the loser's preflight `404` gives way to the winner's receipt.
#[laravel::test(app = app)]
async fn a_loser_whose_winner_moved_the_parent_replays_it_at_preflight(app: Application) {
    let (admin, editor) = setup(&app, "mover").await;
    let loser = backroom::testing::at_relation_point(
        RelationPoint::BeforePlan,
        winner(&app, &editor, json!([6]), "same"),
        builtin(&app, &editor, "attach", 1, json!([6]), Some("same")),
    )
    .await;
    assert_replayed(&app, &admin, &loser).await;
}

/// Under the lock: the loser's preflight passed, then the winner committed and moved
/// the parent out of scope. The loser's root claims the key before it reads the parent: the
/// duplicate rolls back and answers the winner's receipt.
#[laravel::test(app = app)]
async fn a_loser_whose_winner_moved_the_parent_replays_it_in_the_root(app: Application) {
    let (admin, editor) = setup(&app, "mover").await;
    let loser = backroom::testing::at_relation_point(
        RelationPoint::BeforeRoot,
        winner(&app, &editor, json!([6]), "same"),
        builtin(&app, &editor, "attach", 1, json!([6]), Some("same")),
    )
    .await;
    assert_replayed(&app, &admin, &loser).await;
}

/// A projection that fails after the commit answers a successful, redacted reply (the keys
/// left out), never an error that invites a second write.
#[laravel::test(app = app)]
async fn a_reply_that_cant_be_projected_after_the_commit_is_a_redacted_success(app: Application) {
    let (admin, _) = setup(&app, "First").await;
    let fragile = common::token(&app, "user:fragile", ActorKind::Human, &["editor"]).await;
    let response = builtin(&app, &fragile, "attach", 1, json!([6]), Some("fragile")).await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"],
        json!({ "attached": [], "detached": [], "unchanged": [] }),
        "{}",
        response.text()
    );
    assert_eq!(links(&app, 1).await, [1, 3, 6]);
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
}

/// A key that left the eligible set under the lock is the preflight's own `422` body, on
/// `ids`.
#[laravel::test(app = app)]
async fn an_attach_key_gone_under_the_lock_is_the_preflight_422_on_ids(app: Application) {
    let (_, editor) = setup(&app, "First").await;
    let preflight = builtin(&app, &editor, "attach", 1, json!([4242]), None).await;
    preflight.assert_status(422);
    let hide: backroom::testing::RaceWork = Arc::new(|| {
        Box::pin(async {
            laravel::db::table("m16_topics")
                .filter(laravel::db::col("id").eq(6_i64))
                .update(Values::new().set("hidden", true))
                .await
                .expect("the outside write");
        })
    });
    let locked = backroom::testing::relation_race(
        Race::BeforePlan(hide),
        1,
        builtin(&app, &editor, "attach", 1, json!([6]), None),
    )
    .await;
    locked.assert_status(422);
    let body = |response: &TestResponse| {
        let mut body = response.json();
        if let Some(error) = body["error"].as_object_mut() {
            error.remove("trace_id");
        }
        body
    };
    assert_eq!(body(&locked), body(&preflight), "{}", locked.text());
    assert_eq!(
        body(&locked)["error"]["fields"],
        json!({ "ids": ["Some of these items aren't available."] })
    );
    assert_eq!(links(&app, 1).await, [1, 3]);
}

// --- more regressions ---------------------------------------------------------------------------------

/// Where a relation root takes its parent lock, by the statement the dialect takes it
/// with, and where the actor's `Update` policy and the parent read come after it: the lock first,
/// then the policy, then the read under that policy's answer, on every dialect. (The behaviour under
/// the lock is the SQLite tests above; the steps here are recorded with each dialect's statement.)
fn assert_locked_first(steps: &[backroom::testing::RelationStep], lock: &str, what: &str) {
    use backroom::testing::RelationStep;
    let policy = RelationStep::Note("policy Update".to_owned());
    let Some(at) = steps
        .iter()
        .position(|step| *step == RelationStep::ParentLock(lock.to_owned()))
    else {
        panic!("{what}: no `{lock}` before the policy: {steps:?}");
    };
    let read = steps[at..]
        .iter()
        .position(|step| *step == RelationStep::ParentRead)
        .map(|read| at + read)
        .unwrap_or_else(|| panic!("{what}: no parent read after the lock: {steps:?}"));
    assert!(
        !steps[..at].contains(&RelationStep::ParentRead),
        "{what}: the parent was read before the lock: {steps:?}"
    );
    assert!(
        steps[at + 1..read].contains(&policy),
        "{what}: the policy runs between the lock and the read: {steps:?}"
    );
}

#[laravel::test(app = app)]
async fn a_relation_root_locks_its_parent_before_the_policy_on_every_dialect(app: Application) {
    use laravel::db::Driver;
    setup(&app, "First").await;
    let token = common::token(&app, "user:steps", ActorKind::Human, &["editor"]).await;
    let select = "SELECT id FROM m16_posts WHERE id = :id FOR UPDATE";
    // On SQLite, every dialect's statement (the others' `FOR UPDATE` is ignored there); on a
    // server, its own only: SQLite's `WHERE 0` isn't a boolean on PostgreSQL.
    let here = common::driver();
    for (driver, lock) in [
        (Driver::Sqlite, "UPDATE m16_posts SET id = id WHERE 0"),
        (Driver::Postgres, select),
        (Driver::MySql, select),
        (Driver::MariaDb, select),
    ]
    .into_iter()
    .filter(|(driver, _)| here == Driver::Sqlite || *driver == here)
    {
        let (response, steps) =
            backroom::testing::relation_steps(driver, delta(&app, &token, 1, json!({ "add": [6] }))).await;
        response.assert_ok();
        assert_locked_first(&steps, lock, &format!("a field delta on {driver:?}"));
        let (response, steps) =
            backroom::testing::relation_steps(driver, builtin(&app, &token, "detach", 1, json!([6]), None)).await;
        response.assert_ok();
        assert_locked_first(&steps, lock, &format!("an immediate @detach on {driver:?}"));
    }
    assert_eq!(links(&app, 1).await, [1, 3]);
}

/// A loser whose same-key winner committed while it waited at `BeforeRoot` finds
/// the key taken by its claim, the root's first step after the lock, and answers the winner's
/// receipt before any parent policy runs in its root (no `Update` evaluated, no parent read).
#[laravel::test(app = app)]
async fn a_duplicate_root_claim_replays_before_the_parent_policy(app: Application) {
    use backroom::testing::RelationStep;
    let (admin, _) = setup(&app, "First").await;
    let token = common::token(&app, "user:steps-claim", ActorKind::Human, &["editor"]).await;
    let (loser, steps) = backroom::testing::relation_steps(
        common::driver(),
        backroom::testing::at_relation_point(
            RelationPoint::BeforeRoot,
            winner(&app, &token, json!([6]), "claim"),
            builtin(&app, &token, "attach", 1, json!([6]), Some("claim")),
        ),
    )
    .await;
    loser.assert_status(409);
    assert_eq!(loser.json()["error"]["code"], "already_ran", "{}", loser.text());
    let last = steps
        .iter()
        .rposition(|step| matches!(step, RelationStep::ParentLock(_)))
        .expect("the loser's parent lock");
    assert_eq!(
        &steps[last + 1..],
        &[] as &[RelationStep],
        "the loser's root after its lock: {steps:?}"
    );
    assert_eq!(audited(&app, &admin, "relation.attached").await, [json!([6])]);
    assert_eq!(denials(&app, "user:steps-claim").await, 0);
}
