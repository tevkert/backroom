//! The locked write pipeline, on a file-backed SQLite database with a real
//! pool, so two requests' transactions overlap.
//!
//! Two writes race through a [`Hold`] barrier: the first, at `BeforeCommit`, says it holds the row
//! lock and waits until the second reaches `BeforeLock`; then it proves the second waits (it doesn't
//! pass `AfterLock` for [`WAIT`]) before it commits. Work a test wants inside the holder's
//! transaction (a policy flip, a deleted target) runs there, so it commits with the holder.
//!
//! The custom stores at the end ([`Memory`]) count their calls: an `AtomicStore` takes the locked
//! path, and a store that isn't one keeps main's behaviour exactly.

use crate::common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use backroom::prelude::*;
use backroom::testing::{WritePoint, WriteStep, WriteWork};
use laravel::db::{Values, col};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";

// --- fixtures -------------------------------------------------------------------------------------

#[model(table = "w_owners")]
#[derive(Admin)]
pub struct Owner {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Owner {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::READ)
    }
}

#[model(table = "w_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::READ)
    }

    /// `user:grant*` loses the tags when `w_grants` says `notags`.
    /// `user:leaky`'s tag policy fails with a `422` naming a tag field, not an item field.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        let id = ctx.actor.id.clone();
        if id == "user:leaky" {
            return Err(BackroomError::invalid_field(
                "internal_code",
                "The tag's internal code is stale.",
            ));
        }
        if id.starts_with("user:grant") && mode(&id).await?.as_deref() == Some("notags") {
            return Ok(Access::Deny);
        }
        Ok(decided)
    }
}

/// An item: a belongs-to owner, many tags, a `set_on_save` stamp, a database-backed policy for
/// `user:grant*` actors, and after-hooks keyed by the title they write.
#[model(table = "w_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub note: Option<String>,
    pub tenant_id: i64,
    pub owner_id: Option<i64>,
    pub stamp: Option<i64>,
    #[belongs_to]
    pub owner: BelongsTo<Option<Owner>>,
    #[belongs_to_many(table = "w_item_tag")]
    pub tags: BelongsToMany<Tag>,
}

thread_local! {
    /// How many times this test's `stamp` server value was computed.
    static STAMPS: Cell<i64> = const { Cell::new(0) };
}

fn next_stamp() -> i64 {
    STAMPS.with(|stamps| {
        stamps.set(stamps.get() + 1);
        stamps.get()
    })
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::id);
        f.field(Item::title);
        // `user:nodefault`'s create default breaks the rule.
        f.field(Item::note)
            .rules(rules![max_length(12)])
            .default_with(|ctx| (ctx.actor.id == "user:nodefault").then(|| "far too long for the rule".to_owned()));
        f.field(Item::tenant_id);
        f.field(Item::stamp).set_on_save(|_ctx| Some(next_stamp()));
        f.many(Item::tags).write_roles(["admin", "editor"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::READ | Ops::WRITE)
    }

    /// `user:grant*`: whatever `w_grants` says now (a table the tests flip). `*:writer*`: writes
    /// anywhere, reads tenant 1 only. `user:scoped*`: tenant 1 for everything.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let id = ctx.actor.id.clone();
        if id.starts_with("user:grant") {
            return granted(&id).await;
        }
        if id.starts_with("user:writer") || id.starts_with("agent:writer") {
            return Ok(match op {
                Op::Get | Op::List => Access::Scope(FilterExpr::eq("tenant_id", 1)),
                _ => Access::Allow,
            });
        }
        if id.starts_with("user:scoped") {
            return Ok(Access::Scope(FilterExpr::eq("tenant_id", 1)));
        }
        Ok(decided)
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Item::title).as_deref() == Some("refused") {
            return Err(Invalid::field(Item::title, "Not that title.").into());
        }
        Ok(())
    }

    async fn after_update(ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        let id = after.id;
        match after.title.as_str() {
            "explode" => Err(BackroomError::Internal("boom".into())),
            "vanish" => {
                laravel::db::table("w_items").filter(col("id").eq(id)).delete().await?;
                Ok(())
            }
            "away" => {
                laravel::db::table("w_items")
                    .filter(col("id").eq(id))
                    .update(Values::new().set("tenant_id", 2_i64))
                    .await?;
                Ok(())
            }
            "later" => {
                // Work after the commit: inside an application transaction it waits for that
                // transaction's commit.
                laravel::db::after_commit(async || {
                    LATER.store(true, Ordering::SeqCst);
                    Ok::<_, laravel::Error>(())
                })
                .await?;
                Ok(())
            }
            "nest" => {
                // A kernel write from inside a kernel write: refused (kernel writes don't nest).
                let rt = backroom::panel().await?;
                let mut data = Row::new();
                data.insert("note".into(), json!("nested"));
                backroom::security::enforce::update(&rt, ctx, "items", "2", data, None).await?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        if parent.title == "relabel" {
            laravel::db::table("w_items")
                .filter(col("id").eq(parent.id))
                .update(Values::new().set("note", "attached".to_owned()))
                .await?;
        }
        Ok(())
    }
}

/// Set by the `after_commit` work of an update titled `later`.
static LATER: AtomicBool = AtomicBool::new(false);

/// The mode `w_grants` gives `actor` now, if any.
async fn mode(actor: &str) -> Result<Option<String>, BackroomError> {
    let rows = laravel::db::table("w_grants")
        .select(["mode"])
        .filter(col("actor").eq(actor.to_owned()))
        .into_query()
        .select()
        .await?;
    match rows.first() {
        Some(row) => Ok(Some(row.try_get::<String>(0)?)),
        None => Ok(None),
    }
}

/// The access `w_grants` gives `actor` now: `all` and `notags` (no tags) allow, `tenant2` scopes,
/// anything else denies.
async fn granted(actor: &str) -> Result<Access, BackroomError> {
    Ok(match mode(actor).await?.as_deref() {
        Some("all" | "notags") => Access::Allow,
        Some("tenant2") => Access::Scope(FilterExpr::eq("tenant_id", 2)),
        _ => Access::Deny,
    })
}

/// A bin: live while `archived` is null (a base clause). Its tag hooks delete (`drop`) or archive
/// (`shelve`) the parent, before its column after-hook loads it.
#[model(table = "w_bins")]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub title: String,
    pub archived: Option<i64>,
    #[belongs_to_many(table = "w_bin_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Bin::archived).is_null())
    }

    fn fields(f: &mut Fields<Self>) {
        f.many(Bin::tags).write_roles(["admin"]);
    }

    async fn after_update(_ctx: &AdminContext, _before: &Self, _after: &Self) -> backroom::Result<()> {
        Ok(())
    }

    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        let row = laravel::db::table("w_bins").filter(col("id").eq(parent.id));
        match parent.title.as_str() {
            "drop" => {
                row.delete().await?;
            }
            "shelve" => {
                row.update(Values::new().set("archived", 1_i64)).await?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// A row whose `UPDATE` triggers count a hit and bump `touched`.
#[model(table = "w_trigs")]
#[derive(Admin)]
pub struct Trig {
    pub id: i64,
    pub title: String,
    pub touched: i64,
    #[belongs_to_many(table = "w_trig_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Trig {
    fn fields(f: &mut Fields<Self>) {
        f.many(Trig::tags).write_roles(["admin"]);
    }
}

/// The test application on its own scratch database, with the configured pool.
fn app() -> Application {
    common::configure_scratch(
        BackroomPanel::new("wpipeline")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

/// Migrates, then seeds owners 5 and 6; items 1 `start`, 2 `other` and 3 `relabel` (tenant 1);
/// tags 1–3; trig 1 linked to tag 1. Returns an admin's token.
async fn setup(app: &Application) -> String {
    use laravel::testing::MakesConsoleRequests;

    app.command("migrate").await.assert_successful();
    app.scope(async || {
        for (id, name) in [(5_i64, "Five"), (6, "Six")] {
            laravel::db::table("w_owners")
                .insert(Values::new().set("id", id).set("name", name.to_owned()))
                .await?;
        }
        for title in ["start", "other", "relabel"] {
            laravel::db::table("w_items")
                .insert(Values::new().set("title", title.to_owned()).set("tenant_id", 1_i64))
                .await?;
        }
        for name in ["one", "two", "three"] {
            laravel::db::table("w_tags")
                .insert(Values::new().set("name", name.to_owned()))
                .await?;
        }
        laravel::db::table("w_trigs")
            .insert(Values::new().set("title", "trig".to_owned()))
            .await?;
        laravel::db::table("w_bins")
            .insert(Values::new().set("title", "bin".to_owned()))
            .await?;
        laravel::db::table("w_trig_tag")
            .insert(Values::new().set("trig_id", 1_i64).set("tag_id", 1_i64))
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seed");
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// One request with each token first, so neither refreshes its token's `last_used_at` (a write)
/// while the other holds SQLite's writer lock.
async fn warm(app: &Application, tokens: &[&str]) {
    for token in tokens {
        app.get(format!("{API}/resources/owners/records/5"))
            .token(token)
            .await
            .assert_ok();
    }
}

async fn patch(
    app: &Application,
    token: &str,
    slug: &str,
    id: i64,
    body: Value,
    version: Option<&str>,
) -> TestResponse {
    let request = app
        .patch(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .json(body);
    match version {
        Some(version) => request.header("if-match", version).await,
        None => request.await,
    }
}

async fn record(app: &Application, token: &str, slug: &str, id: i64) -> Value {
    let response = app
        .get(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .await;
    response.assert_ok();
    response.json()
}

/// One row of `table` by id, as stored, every column (`null` when it is gone).
async fn stored(app: &Application, table: &'static str, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table(table)
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let Some(row) = rows.first() else {
            return Ok::<_, laravel::Error>(Value::Null);
        };
        let mut object = serde_json::Map::new();
        for (index, name) in row.column_names().into_iter().enumerate() {
            let value = row
                .try_get::<Option<i64>>(index)
                .map(|value| value.map_or(Value::Null, Value::from))
                .or_else(|_| {
                    row.try_get::<Option<String>>(index)
                        .map(|value| value.map_or(Value::Null, Value::from))
                })?;
            object.insert(name.to_owned(), value);
        }
        Ok(Value::Object(object))
    })
    .await
    .expect("stored row")
}

/// The audit rows of `event` on `slug`, oldest first: `{ outcome, actor, record, before, after }`.
async fn audits(app: &Application, event: &str, slug: &str) -> Vec<Value> {
    let (event, slug) = (event.to_owned(), slug.to_owned());
    app.scope(async move || {
        let rows = laravel::db::table("backroom_audit_logs")
            .select(["outcome", "actor_id", "record_id", "before", "after"])
            .filter(col("event").eq(event))
            .filter(col("resource_slug").eq(slug))
            .order_by(col("id").asc())
            .into_query()
            .select()
            .await?;
        // JSON columns decode as JSON on every database (text on SQLite, `json` on servers).
        let json = |value: Option<Value>| value.unwrap_or(Value::Null);
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "outcome": row.try_get::<String>(0)?,
                    "actor": row.try_get::<String>(1)?,
                    "record": row.try_get::<Option<String>>(2)?,
                    "before": json(row.try_get::<Option<Value>>(3)?),
                    "after": json(row.try_get::<Option<Value>>(4)?),
                }))
            })
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("audit rows")
}

async fn denials(app: &Application, actor: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied' AND actor_id = '{actor}'"),
    )
    .await
}

async fn links(app: &Application, item: i64) -> Vec<i64> {
    app.scope(async move || {
        let rows = laravel::db::table("w_item_tag")
            .select(["tag_id"])
            .filter(col("item_id").eq(item))
            .order_by(col("tag_id").asc())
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

async fn hits(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM w_trig_hits").await
}

/// Work for a write point.
fn work<F, Fut>(f: F) -> WriteWork
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = backroom::Result<()>> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

/// Work that fails its attempt as a busy database would.
fn busy() -> WriteWork {
    work(|| async { Err(BackroomError::Busy) })
}

/// Work that sets `flag`.
fn mark(flag: &Arc<AtomicBool>) -> WriteWork {
    let flag = Arc::clone(flag);
    work(move || {
        let flag = Arc::clone(&flag);
        async move {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        }
    })
}

/// How long the holder keeps the lock once the waiter is at `BeforeLock`, proving it waits.
const WAIT: Duration = Duration::from_millis(400);

/// `wait` within 10 s, else an error naming `what` (inside a write, so the write answers it).
async fn within(wait: impl Future<Output = ()>, what: &str) -> backroom::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .map_err(|_| BackroomError::Internal(format!("timed out waiting for {what}")))
}

/// A barrier between a write holding the row lock and a second write on that row.
#[derive(Clone, Default)]
struct Hold {
    /// The holder holds the lock (at `BeforeCommit`).
    locked: Arc<Notify>,
    /// The waiter reached `BeforeLock`.
    arrived: Arc<Notify>,
    /// The waiter passed `AfterLock`.
    passed: Arc<AtomicBool>,
}

impl Hold {
    /// The holder's work at `BeforeCommit`: says it holds the lock, waits for the waiter at
    /// `BeforeLock`, proves it waits (no `AfterLock` for [`WAIT`]), then runs `inside` in its own
    /// transaction (it commits with the holder).
    fn holder(&self, inside: Option<WriteWork>) -> WriteWork {
        let this = self.clone();
        Arc::new(move || {
            let (this, inside) = (this.clone(), inside.clone());
            Box::pin(async move {
                this.locked.notify_one();
                within(this.arrived.notified(), "the waiter at BeforeLock").await?;
                tokio::time::sleep(WAIT).await;
                if this.passed.load(Ordering::SeqCst) {
                    return Err(BackroomError::Internal(
                        "the waiter passed the lock while it was held".into(),
                    ));
                }
                match inside {
                    Some(inside) => inside().await,
                    None => Ok(()),
                }
            })
        })
    }

    /// The waiter's points: it arrives at `BeforeLock`, and marks `passed` at `AfterLock`.
    fn waiter(&self) -> Vec<(WritePoint, WriteWork)> {
        let this = self.clone();
        let arrive = work(move || {
            let this = this.clone();
            async move {
                this.arrived.notify_one();
                Ok(())
            }
        });
        vec![
            (WritePoint::BeforeLock, arrive),
            (WritePoint::AfterLock, mark(&self.passed)),
        ]
    }

    /// The waiter's request, sent once the holder holds the lock.
    async fn after_locked<F: Future>(&self, request: F) -> F::Output {
        within(self.locked.notified(), "the holder to hold the lock")
            .await
            .expect("the holder holds the lock");
        backroom::testing::at_write_points(self.waiter(), request).await
    }

    /// The holder's request.
    async fn holding<F: Future>(&self, inside: Option<WriteWork>, request: F) -> F::Output {
        backroom::testing::at_write_point(WritePoint::BeforeCommit, self.holder(inside), request).await
    }
}

/// Work that runs one `UPDATE`/`DELETE` built by `query` in the transaction it is called in.
fn inside(statement: fn() -> BoxFuture<'static, laravel::Result<u64>>) -> WriteWork {
    work(move || async move {
        statement().await?;
        Ok(())
    })
}

/// The steps of each attempt, split at `Attempt`; the steps before the first attempt come first.
fn attempts(steps: &[WriteStep]) -> (Vec<WriteStep>, Vec<Vec<WriteStep>>) {
    let mut before = Vec::new();
    let mut each: Vec<Vec<WriteStep>> = Vec::new();
    for step in steps {
        match (step, each.last_mut()) {
            (WriteStep::Attempt, _) => each.push(Vec::new()),
            (_, Some(current)) => current.push(step.clone()),
            (_, None) => before.push(step.clone()),
        }
    }
    (before, each)
}

/// Whether `step` evaluates authority or reads the database for a write.
fn live(step: &WriteStep) -> bool {
    matches!(
        step,
        WriteStep::Authorize(_)
            | WriteStep::Gates
            | WriteStep::Lookup(_)
            | WriteStep::Plan(_)
            | WriteStep::ReadLocked
            | WriteStep::Guard
    )
}

fn row(value: Value) -> Row {
    value.as_object().cloned().expect("an object")
}

fn actor(id: &str, kind: ActorKind, roles: &[&str]) -> Actor {
    Actor::new(id, kind).roles(roles.iter().copied())
}

/// A guard with the internal signature, from a function of the locked `before`.
fn guard<F>(f: F) -> Box<backroom::testing::Guard>
where
    F: Fn(Option<&Value>) -> backroom::Result<()> + Send + Sync + 'static,
{
    fn hr<G>(g: G) -> G
    where
        G: for<'a> Fn(&'a AdminContext, Option<&'a Value>) -> BoxFuture<'a, backroom::Result<()>>,
    {
        g
    }
    Box::new(hr(move |_ctx, before| {
        let result = f(before);
        Box::pin(async move { result })
    }))
}

// --- 1. the race ----------------------------------------------------------------------------------

/// B waits at the lock while A holds it (B doesn't pass `AfterLock`), and once A commits
/// B's attempt reads A's committed row: its audit `before` has A's title.
#[laravel::test(app = app)]
async fn w1_an_update_waits_for_the_lock_and_reads_the_holders_row(app: Application) {
    let admin = setup(&app).await;
    let editor = common::token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    warm(&app, &[&admin, &editor]).await;
    let hold = Hold::default();
    let (a, b) = tokio::join!(
        hold.holding(None, patch(&app, &admin, "items", 1, json!({ "title": "A" }), None)),
        hold.after_locked(patch(&app, &editor, "items", 1, json!({ "note": "B" }), None)),
    );
    a.assert_ok();
    b.assert_ok();
    let item = record(&app, &admin, "items", 1).await;
    assert_eq!(
        (&item["data"]["title"], &item["data"]["note"]),
        (&json!("A"), &json!("B"))
    );
    let updated = audits(&app, "resource.updated", "items").await;
    assert_eq!(updated.len(), 2, "{updated:?}");
    assert_eq!(updated[1]["actor"], "user:editor");
    assert_eq!(updated[1]["before"]["title"], "A", "B read A's committed row");
}

// --- 2. fresh authority during the lock wait ------------------------------------------------------

/// The grant B's policy reads moves it to tenant 2 while B waits for the lock: B's
/// update finds tenant 1's row out of scope (`404`), and writes nothing.
#[laravel::test(app = app)]
async fn w2_a_policy_moved_while_waiting_masks_the_row(app: Application) {
    let admin = setup(&app).await;
    let grantee = common::token(&app, "user:grant-b", ActorKind::Human, &["editor"]).await;
    app.scope(async || {
        laravel::db::table("w_grants")
            .insert(
                Values::new()
                    .set("actor", "user:grant-b".to_owned())
                    .set("mode", "all".to_owned()),
            )
            .await
    })
    .await
    .expect("grant");
    warm(&app, &[&admin, &grantee]).await;
    let hold = Hold::default();
    let flip = inside(|| {
        Box::pin(
            laravel::db::table("w_grants")
                .filter(col("actor").eq("user:grant-b".to_owned()))
                .update(Values::new().set("mode", "tenant2".to_owned())),
        )
    });
    let (a, b) = tokio::join!(
        hold.holding(
            Some(flip),
            patch(&app, &admin, "items", 1, json!({ "note": "A" }), None)
        ),
        hold.after_locked(patch(&app, &grantee, "items", 1, json!({ "title": "B" }), None)),
    );
    a.assert_ok();
    b.assert_not_found();
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start", "nothing written");
    assert_eq!(audits(&app, "resource.updated", "items").await.len(), 1);
}

/// The grant is dropped while B waits: `403`, with a denied row, nothing written.
#[laravel::test(app = app)]
async fn w2_a_policy_denied_while_waiting_refuses_with_a_denied_row(app: Application) {
    let admin = setup(&app).await;
    let grantee = common::token(&app, "user:grant-c", ActorKind::Human, &["editor"]).await;
    app.scope(async || {
        laravel::db::table("w_grants")
            .insert(
                Values::new()
                    .set("actor", "user:grant-c".to_owned())
                    .set("mode", "all".to_owned()),
            )
            .await
    })
    .await
    .expect("grant");
    warm(&app, &[&admin, &grantee]).await;
    let hold = Hold::default();
    let revoke = inside(|| {
        Box::pin(
            laravel::db::table("w_grants")
                .filter(col("actor").eq("user:grant-c".to_owned()))
                .delete(),
        )
    });
    let (a, b) = tokio::join!(
        hold.holding(
            Some(revoke),
            patch(&app, &admin, "items", 1, json!({ "note": "A" }), None)
        ),
        hold.after_locked(patch(&app, &grantee, "items", 1, json!({ "title": "B" }), None)),
    );
    a.assert_ok();
    b.assert_forbidden();
    assert_eq!(denials(&app, "user:grant-c").await, 1);
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start", "nothing written");
}

/// The owner B points the item at is deleted while B waits: the belongs-to
/// lookup, under the lock, answers its `422`.
#[laravel::test(app = app)]
async fn w2_a_target_deleted_while_waiting_fails_the_lookup(app: Application) {
    let admin = setup(&app).await;
    let editor = common::token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    warm(&app, &[&admin, &editor]).await;
    let hold = Hold::default();
    let delete = inside(|| Box::pin(laravel::db::table("w_owners").filter(col("id").eq(5_i64)).delete()));
    let (a, b) = tokio::join!(
        hold.holding(
            Some(delete),
            // The same row as the waiter's, so it waits on a server's row lock too (SQLite's
            // writer lock is the whole database).
            patch(&app, &admin, "items", 1, json!({ "note": "A" }), None)
        ),
        hold.after_locked(patch(&app, &editor, "items", 1, json!({ "owner_id": 5 }), None)),
    );
    a.assert_ok();
    b.assert_status(422);
    assert_eq!(
        b.json()["error"]["fields"],
        json!({ "owner_id": ["The selected record is invalid."] }),
        "{}",
        b.text()
    );
    assert_eq!(stored(&app, "w_items", 1).await["owner_id"], Value::Null);
}

/// The tag grant is revoked after the policy check read the delta (at `AfterRead`): 9b
/// evaluates the tags' policy again and sees it, so the write is refused (`403`) and nothing is
/// linked. SQLite holds its writer lock from the lock on, so the revocation commits inside the
/// attempt here; on MySQL and MariaDB, where another transaction commits it, the root transaction's
/// `READ COMMITTED` is what lets 9b's read see it (`enforce::tests::the_root_transaction_reads_committed`).
#[laravel::test(app = app)]
async fn w2_a_revocation_after_w3_is_seen_at_9b(app: Application) {
    let _ = setup(&app).await;
    let grantee = common::token(&app, "user:grant-r", ActorKind::Human, &["editor"]).await;
    app.scope(async || {
        laravel::db::table("w_grants")
            .insert(
                Values::new()
                    .set("actor", "user:grant-r".to_owned())
                    .set("mode", "all".to_owned()),
            )
            .await
    })
    .await
    .expect("grant");
    let revoke = inside(|| {
        Box::pin(
            laravel::db::table("w_grants")
                .filter(col("actor").eq("user:grant-r".to_owned()))
                .update(Values::new().set("mode", "notags".to_owned())),
        )
    });
    let refused = backroom::testing::at_write_point(
        WritePoint::AfterRead,
        revoke,
        patch(
            &app,
            &grantee,
            "items",
            1,
            json!({ "note": "n", "tags": { "add": [1] } }),
            None,
        ),
    )
    .await;
    refused.assert_forbidden();
    assert_eq!(links(&app, 1).await, [] as [i64; 0]);
    assert_eq!(stored(&app, "w_items", 1).await["note"], Value::Null, "nothing written");
}

// --- 3. unversioned overlap -----------------------------------------------------------------------

/// Two unversioned updates of one row overlap: they serialize on the lock, both
/// commit, and neither answers `503`.
#[laravel::test(app = app)]
async fn w3_two_unversioned_updates_serialize_and_both_commit(app: Application) {
    let admin = setup(&app).await;
    let editor = common::token(&app, "user:editor", ActorKind::Human, &["editor"]).await;
    warm(&app, &[&admin, &editor]).await;
    let hold = Hold::default();
    let (a, b) = tokio::join!(
        hold.holding(None, patch(&app, &admin, "items", 1, json!({ "title": "A" }), None)),
        hold.after_locked(patch(&app, &editor, "items", 1, json!({ "note": "B" }), None)),
    );
    a.assert_ok();
    b.assert_ok();
    let item = stored(&app, "w_items", 1).await;
    assert_eq!((&item["title"], &item["note"]), (&json!("A"), &json!("B")));
}

/// Forced: an unversioned update whose first attempt is busy runs again and commits.
#[laravel::test(app = app)]
async fn w3_a_busy_unversioned_attempt_is_retried(app: Application) {
    let admin = setup(&app).await;
    let (response, steps) = backroom::testing::write_steps(backroom::testing::at_write_point(
        WritePoint::AfterLock,
        busy(),
        patch(&app, &admin, "items", 1, json!({ "title": "again" }), None),
    ))
    .await;
    response.assert_ok();
    assert_eq!(attempts(&steps).1.len(), 2, "{steps:?}");
    assert_eq!(stored(&app, "w_items", 1).await["title"], "again");
}

// --- 4. a retry recomputes everything -------------------------------------------------------------

/// The first attempt fails busy at `BeforeCommit`, after
/// everything (its mutations, its final re-read, its reply decision and its audit row); an outside
/// writer commits before the second, moving the row to tenant 2, which the writer may update but
/// not read. The second attempt's effective row, server values, final row, reply decision and audit
/// row all come from that committed row, never from the first attempt.
#[laravel::test(app = app)]
async fn w4_a_retry_recomputes_everything_from_the_newer_row(app: Application) {
    let _ = setup(&app).await;
    let writer = common::token(&app, "user:writer", ActorKind::Human, &["editor"]).await;
    let outside = app.clone();
    let between = work(move || {
        let outside = outside.clone();
        async move {
            tokio::spawn(async move {
                outside
                    .scope(async || {
                        laravel::db::table("w_items")
                            .filter(col("id").eq(1_i64))
                            .update(Values::new().set("title", "between".to_owned()).set("tenant_id", 2_i64))
                            .await
                    })
                    .await
            })
            .await
            .map_err(|error| BackroomError::Internal(error.to_string()))??;
            Ok(())
        }
    });
    let (response, steps) = backroom::testing::write_steps(backroom::testing::at_write_points(
        vec![(WritePoint::BeforeCommit, busy()), (WritePoint::BeforeLock, between)],
        patch(&app, &writer, "items", 1, json!({ "note": "mine" }), None),
    ))
    .await;
    response.assert_ok();
    let (_, each) = attempts(&steps);
    assert_eq!(each.len(), 2, "{steps:?}");
    let effective = |attempt: &[WriteStep]| {
        attempt
            .iter()
            .find_map(|step| match step {
                WriteStep::Effective(source) => Some(source["title"].clone()),
                _ => None,
            })
            .expect("an effective row")
    };
    assert_eq!(effective(&each[0]), "start");
    assert_eq!(
        effective(&each[1]),
        "between",
        "the second attempt rebuilt its effective row"
    );
    for attempt in &each {
        assert_eq!(
            attempt.iter().filter(|step| **step == WriteStep::ServerValues).count(),
            1,
            "server values once per attempt: {attempt:?}"
        );
    }
    // The first attempt's row was readable (tenant 1); the committed one isn't.
    assert_eq!(
        response.json(),
        json!({ "saved": true, "id": null, "data": null }),
        "{}",
        response.text()
    );
    let item = stored(&app, "w_items", 1).await;
    assert_eq!(
        (&item["title"], &item["note"], &item["tenant_id"], &item["stamp"]),
        (&json!("between"), &json!("mine"), &json!(2), &json!(2))
    );
    let updated = audits(&app, "resource.updated", "items").await;
    assert_eq!(updated.len(), 1, "only the committed attempt's row: {updated:?}");
    assert_eq!(updated[0]["before"]["title"], "between");
    assert_eq!(updated[0]["before"]["tenant_id"], 2);
    assert_eq!(updated[0]["after"]["stamp"], 2);
    assert_eq!(updated[0]["after"]["note"], "mine");
}

// --- 5. authority stays inside the attempt --------------------------------------------------------

/// In every attempt, the lock comes first; the policy, the write gates, the belongs-to
/// lookup, the relation plan, the locked read and the guard all come after it, and none runs before
/// the first attempt.
#[laravel::test(app = app)]
async fn w5_authority_and_lookups_run_inside_the_attempt_after_the_lock(app: Application) {
    let admin = setup(&app).await;
    let version = record(&app, &admin, "items", 1).await["version"]
        .as_str()
        .expect("version")
        .to_owned();
    let (written, steps) = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let ctx = rt
                .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
                .context()
                .await?;
            let guard = guard(|_| Ok(()));
            let body = row(json!({ "title": "checked", "owner_id": 5, "tags": { "add": [2] } }));
            Ok::<_, BackroomError>(
                backroom::testing::write_steps(backroom::testing::at_write_point(
                    WritePoint::AfterMutations,
                    busy(),
                    backroom::testing::update_with_guard(&rt, &ctx, "items", "1", body, Some(&version), &*guard),
                ))
                .await,
            )
        })
        .await
        .expect("context");
    let written = written.expect("the guarded update");
    assert_eq!(written.data["title"], "checked");
    let (before, each) = attempts(&steps);
    assert!(!before.iter().any(live), "nothing live before the attempt: {before:?}");
    assert_eq!(each.len(), 2, "{steps:?}");
    for attempt in &each {
        let lock = attempt
            .iter()
            .position(|step| *step == WriteStep::Lock)
            .unwrap_or_else(|| panic!("no lock: {attempt:?}"));
        assert!(
            !attempt[..lock].iter().any(live),
            "a live step before the lock: {attempt:?}"
        );
        for expected in [
            WriteStep::Authorize(Op::Update),
            WriteStep::Gates,
            WriteStep::Lookup("owner_id".into()),
            WriteStep::Plan("tags".into()),
            WriteStep::ReadLocked,
            WriteStep::Guard,
        ] {
            assert!(
                attempt.contains(&expected),
                "{expected:?} in every attempt: {attempt:?}"
            );
        }
    }
    assert_eq!(links(&app, 1).await, [2]);
}

// --- 6. precedence --------------------------------------------------------------------------------

/// A type error and a stale version answer the `422` (value checks before the version check), as on main;
/// a stale version answers `409` before the validator's `422`.
#[laravel::test(app = app)]
async fn w6_errors_answer_in_mains_order(app: Application) {
    let admin = setup(&app).await;
    let stale = record(&app, &admin, "items", 1).await["version"]
        .as_str()
        .expect("version")
        .to_owned();
    patch(&app, &admin, "items", 1, json!({ "note": "moved on" }), None)
        .await
        .assert_ok();
    let typed = patch(&app, &admin, "items", 1, json!({ "title": 5 }), Some(&stale)).await;
    typed.assert_status(422);
    assert!(typed.json()["error"]["fields"]["title"].is_array(), "{}", typed.text());
    let refused = patch(&app, &admin, "items", 1, json!({ "title": "refused" }), Some(&stale)).await;
    refused.assert_status(409);
    assert_eq!(refused.json()["error"]["code"], "record_changed");
    let fresh = patch(&app, &admin, "items", 1, json!({ "title": "refused" }), None).await;
    fresh.assert_status(422);
}

// --- 7. the lock fires no triggers ------------------------------------------------------------------

/// The lock fires no `UPDATE` trigger. A fresh versioned write with a relation
/// delta gets no spurious `409`, and its audit `before` is the row as it was stored.
#[laravel::test(app = app)]
async fn w7_the_lock_fires_no_trigger_on_a_versioned_write(app: Application) {
    crate::skip_on!(MySql, "a MySQL trigger can't update its own table");
    let admin = setup(&app).await;
    let read = record(&app, &admin, "trigs", 1).await;
    let version = read["version"].as_str().expect("version").to_owned();
    let before = stored(&app, "w_trigs", 1).await;
    assert_eq!(before["touched"], 0);
    let written = patch(
        &app,
        &admin,
        "trigs",
        1,
        json!({ "title": "renamed", "tags": { "add": [2] } }),
        Some(&version),
    )
    .await;
    written.assert_ok();
    let updated = audits(&app, "resource.updated", "trigs").await;
    assert_eq!(updated.len(), 1);
    assert_eq!(
        updated[0]["before"]["touched"], before["touched"],
        "the audit `before` is the stored row"
    );
    assert_eq!(updated[0]["before"]["title"], "trig");
}

/// An empty relation delta (a key already linked) and a
/// relation built-in leave the parent unchanged: no trigger fired.
#[laravel::test(app = app)]
async fn w7_an_empty_relation_delta_leaves_the_parent_unchanged(app: Application) {
    let admin = setup(&app).await;
    let before = stored(&app, "w_trigs", 1).await;
    let hits_before = hits(&app).await;
    let version = record(&app, &admin, "trigs", 1).await["version"].clone();
    let noop = patch(&app, &admin, "trigs", 1, json!({ "tags": { "add": [1] } }), None).await;
    noop.assert_ok();
    assert_eq!(noop.json()["version"], version, "{}", noop.text());
    assert_eq!(stored(&app, "w_trigs", 1).await, before);
    assert_eq!(hits(&app).await, hits_before, "no `UPDATE` of the parent");
    let attach = app
        .post(format!("{API}/resources/trigs/actions/%40attach.tags"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"], "input": { "ids": [3] } }))
        .await;
    attach.assert_ok();
    assert_eq!(
        stored(&app, "w_trigs", 1).await,
        before,
        "a built-in's lock fires nothing either"
    );
    assert_eq!(hits(&app).await, hits_before);
}

// --- 8. rollback and the write scope --------------------------------------------------------------

/// An after-hook's error rolls back the store write and the relation deltas.
#[laravel::test(app = app)]
async fn w8_an_after_hook_error_rolls_back_the_write_and_the_deltas(app: Application) {
    let admin = setup(&app).await;
    let failed = patch(
        &app,
        &admin,
        "items",
        1,
        json!({ "title": "explode", "tags": { "add": [1, 2] } }),
        None,
    )
    .await;
    failed.assert_status(500);
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start");
    assert_eq!(links(&app, 1).await, [] as [i64; 0]);
    assert!(audits(&app, "resource.updated", "items").await.is_empty());
}

/// A write refused for its policy still writes its denied row.
#[laravel::test(app = app)]
async fn w8_a_refused_write_writes_its_denied_row(app: Application) {
    let _ = setup(&app).await;
    let nobody = common::token(&app, "user:grant-none", ActorKind::Human, &["editor"]).await;
    patch(&app, &nobody, "items", 1, json!({ "title": "no" }), None)
        .await
        .assert_forbidden();
    assert_eq!(denials(&app, "user:grant-none").await, 1);
}

/// A hook that deletes the row fails the final re-read: `500` "Server error.", and
/// everything rolls back.
#[laravel::test(app = app)]
async fn w8_a_hook_that_deletes_the_row_is_a_server_error(app: Application) {
    let admin = setup(&app).await;
    let gone = patch(&app, &admin, "items", 1, json!({ "title": "vanish" }), None).await;
    gone.assert_status(500);
    assert_eq!(gone.json()["error"]["message"], "Server error.", "{}", gone.text());
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start", "rolled back");
}

/// An update that moves the row out of the actor's `Update` scope answers main's
/// `403` from the final re-read and rolls back; `ModelStore::update`'s own check doesn't run. A hook
/// that moves it is caught the same way.
#[laravel::test(app = app)]
async fn w8_leaving_the_update_scope_is_refused_from_the_final_row(app: Application) {
    let _ = setup(&app).await;
    let scoped = common::token(&app, "user:scoped", ActorKind::Human, &["editor"]).await;
    let (moved, steps) =
        backroom::testing::write_steps(patch(&app, &scoped, "items", 1, json!({ "tenant_id": 2 }), None)).await;
    moved.assert_forbidden();
    assert_eq!(
        moved.json()["error"]["message"],
        "The record would leave your permitted scope."
    );
    assert!(!steps.contains(&WriteStep::AssertInScope), "{steps:?}");
    let away = patch(&app, &scoped, "items", 1, json!({ "title": "away" }), None).await;
    away.assert_forbidden();
    assert_eq!(
        away.json()["error"]["message"],
        "The record would leave your permitted scope."
    );
    let item = stored(&app, "w_items", 1).await;
    assert_eq!((&item["title"], &item["tenant_id"]), (&json!("start"), &json!(1)));
    assert_eq!(denials(&app, "user:scoped").await, 2);
}

// --- 9. the reply ---------------------------------------------------------------------------------

/// A hook moves the row out of the actor's `Get` scope. The write commits; the
/// reply is exactly the receipt, with no value from the row; no denied row; no reply built.
#[laravel::test(app = app)]
async fn w9_a_record_the_actor_can_no_longer_read_answers_the_receipt(app: Application) {
    let admin = setup(&app).await;
    let writer = common::token(&app, "user:writer", ActorKind::Human, &["editor"]).await;
    let (saved, steps) =
        backroom::testing::write_steps(patch(&app, &writer, "items", 1, json!({ "title": "away" }), None)).await;
    saved.assert_ok();
    assert_eq!(
        saved.json(),
        json!({ "saved": true, "id": null, "data": null }),
        "{}",
        saved.text()
    );
    assert!(!steps.contains(&WriteStep::Reply), "{steps:?}");
    assert!(!steps.contains(&WriteStep::EnrichWritten), "{steps:?}");
    assert_eq!(denials(&app, "user:writer").await, 0);
    let item = stored(&app, "w_items", 1).await;
    assert_eq!((&item["title"], &item["tenant_id"]), (&json!("away"), &json!(2)));
    // A readable write still replies with the record.
    let readable = patch(&app, &writer, "items", 2, json!({ "note": "kept" }), None).await;
    readable.assert_ok();
    assert_eq!(readable.json()["data"]["note"], "kept");
    let _ = admin;
}

/// Over MCP, the update tool's result is the receipt, and it validates against the
/// tool's published output schema (a `oneOf`): the receipt branch, and the record branch for a
/// readable write.
#[laravel::test(app = app)]
async fn w9_the_mcp_receipt_validates_against_the_written_schema(app: Application) {
    let _ = setup(&app).await;
    let agent = common::token(&app, "agent:writer", ActorKind::Agent, &["editor"]).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let schema = tools
        .iter()
        .find(|tool| tool["name"] == "items_update")
        .expect("items_update")["outputSchema"]
        .clone();
    let branches = schema["oneOf"].as_array().cloned().unwrap_or_default();
    // The record, the receipt and the dry run.
    assert_eq!(branches.len(), 3, "{schema}");
    let validator = jsonschema::validator_for(&schema).expect("a valid schema");
    let receipt = common::mcp_call(&app, &agent, "items_update", json!({ "id": 1, "title": "away" })).await;
    assert_eq!(receipt, json!({ "saved": true, "id": null, "data": null }), "{receipt}");
    assert!(validator.is_valid(&receipt), "{receipt}\n{schema}");
    let receipt_branch = jsonschema::validator_for(&branches[1]).expect("the receipt branch");
    assert!(receipt_branch.is_valid(&receipt));
    let written = common::mcp_call(&app, &agent, "items_update", json!({ "id": 2, "note": "kept" })).await;
    assert_eq!(written["data"]["note"], "kept", "{written}");
    assert!(validator.is_valid(&written), "{written}\n{schema}");
    let record_branch = jsonschema::validator_for(&branches[0]).expect("the record branch");
    assert!(record_branch.is_valid(&written));
    assert!(!record_branch.is_valid(&receipt));
}

// --- 9b. the guard --------------------------------------------------------------------------------

/// Runs the internal guarded update of item 1 as the admin, with `guard` and `points`.
async fn guarded(
    app: &Application,
    body: Value,
    expected: Option<String>,
    guard: Box<backroom::testing::Guard>,
    points: Vec<(WritePoint, WriteWork)>,
) -> (backroom::Result<backroom::security::enforce::Written>, Vec<WriteStep>) {
    app.scope(async move || {
        let rt = backroom::panel().await.expect("panel");
        let ctx = rt
            .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
            .context()
            .await
            .expect("context");
        backroom::testing::write_steps(backroom::testing::at_write_points(
            points,
            backroom::testing::update_with_guard(&rt, &ctx, "items", "1", row(body), expected.as_deref(), &*guard),
        ))
        .await
    })
    .await
}

/// The guard is awaited once per attempt, after the locked read and before
/// the version check, with the locked `before`.
#[laravel::test(app = app)]
async fn w9b_the_guard_runs_once_per_attempt_with_the_locked_before(app: Application) {
    let _ = setup(&app).await;
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = Arc::clone(&seen);
    let (written, steps) = guarded(
        &app,
        json!({ "title": "guarded" }),
        None,
        guard(move |before| {
            log.lock().expect("log").push(before.cloned().unwrap_or(Value::Null));
            Ok(())
        }),
        vec![(WritePoint::AfterMutations, busy())],
    )
    .await;
    written.expect("written");
    let seen = seen.lock().expect("log").clone();
    assert_eq!(seen.len(), 2, "once per attempt: {seen:?}");
    assert!(seen.iter().all(|before| before["title"] == "start"), "{seen:?}");
    for attempt in attempts(&steps).1 {
        let read = attempt
            .iter()
            .position(|step| *step == WriteStep::ReadLocked)
            .expect("read");
        let guard = attempt
            .iter()
            .position(|step| *step == WriteStep::Guard)
            .expect("guard");
        assert!(read < guard, "{attempt:?}");
    }
}

/// A guard's `Forbidden` is `403` with a denied row (before a stale version's `409`);
/// its `NotFound` is the masking `404`.
#[laravel::test(app = app)]
async fn w9b_a_guards_refusals_answer_as_themselves(app: Application) {
    let admin = setup(&app).await;
    let stale = record(&app, &admin, "items", 1).await["version"]
        .as_str()
        .expect("version")
        .to_owned();
    patch(&app, &admin, "items", 1, json!({ "note": "moved on" }), None)
        .await
        .assert_ok();
    let denied_before = denials(&app, "user:admin").await;
    let (forbidden, _) = guarded(
        &app,
        json!({ "title": "x" }),
        Some(stale),
        guard(|_| Err(BackroomError::forbidden())),
        Vec::new(),
    )
    .await;
    assert!(matches!(forbidden, Err(BackroomError::Forbidden(_))), "{forbidden:?}");
    assert_eq!(denials(&app, "user:admin").await, denied_before + 1);
    let (missing, _) = guarded(
        &app,
        json!({ "title": "x" }),
        None,
        guard(|_| Err(BackroomError::NotFound)),
        Vec::new(),
    )
    .await;
    assert!(matches!(missing, Err(BackroomError::NotFound)), "{missing:?}");
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start");
}

/// A guard's `Busy` ends the write: called exactly once, rolled back, no retry.
#[laravel::test(app = app)]
async fn w9b_a_busy_guard_is_never_retried(app: Application) {
    let _ = setup(&app).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (busy, steps) = guarded(
        &app,
        json!({ "title": "x" }),
        None,
        guard(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Err(BackroomError::Busy)
        }),
        Vec::new(),
    )
    .await;
    assert!(matches!(busy, Err(BackroomError::Busy)), "{busy:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(attempts(&steps).1.len(), 1, "{steps:?}");
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start");
}

// --- 9c. the delta-only reply ---------------------------------------------------------------------

/// A delta-only write whose relation hook changes a parent column replies with the
/// row after the deltas; one without such a hook replies with an unchanged version.
#[laravel::test(app = app)]
async fn w9c_a_delta_only_reply_is_the_row_after_the_deltas(app: Application) {
    let admin = setup(&app).await;
    let relabelled = patch(&app, &admin, "items", 3, json!({ "tags": { "add": [1] } }), None).await;
    relabelled.assert_ok();
    assert_eq!(relabelled.json()["data"]["note"], "attached", "{}", relabelled.text());
    assert_eq!(
        relabelled.json()["version"],
        record(&app, &admin, "items", 3).await["version"],
        "the reply's version is the stored row's"
    );
    let version = record(&app, &admin, "items", 1).await["version"].clone();
    let plain = patch(&app, &admin, "items", 1, json!({ "tags": { "add": [2] } }), None).await;
    plain.assert_ok();
    assert_eq!(plain.json()["version"], version);
    assert_eq!(plain.json()["data"]["tags"], json!([2]), "{}", plain.text());
}

/// A relation hook that deletes the parent makes the column after-hook's
/// typed load fail; the final re-read classifies it as the row gone (`500`), not the `404` of a missing record, and
/// everything rolls back.
#[laravel::test(app = app)]
async fn w9c_a_relation_hook_that_deletes_the_parent_is_a_server_error(app: Application) {
    let admin = setup(&app).await;
    let dropped = patch(
        &app,
        &admin,
        "bins",
        1,
        json!({ "title": "drop", "tags": { "add": [1] } }),
        None,
    )
    .await;
    dropped.assert_status(500);
    assert_eq!(
        dropped.json()["error"]["message"],
        "Server error.",
        "{}",
        dropped.text()
    );
    let bin = stored(&app, "w_bins", 1).await;
    assert_eq!(
        (&bin["title"], &bin["archived"]),
        (&json!("bin"), &Value::Null),
        "rolled back"
    );
}

/// A relation hook that moves the parent outside the base clause is main's
/// `403` (the record would leave your permitted scope), and everything rolls back.
#[laravel::test(app = app)]
async fn w9c_a_relation_hook_that_moves_the_parent_out_of_the_base_clause_is_refused(app: Application) {
    let admin = setup(&app).await;
    let shelved = patch(
        &app,
        &admin,
        "bins",
        1,
        json!({ "title": "shelve", "tags": { "add": [1] } }),
        None,
    )
    .await;
    shelved.assert_forbidden();
    assert_eq!(
        shelved.json()["error"]["message"],
        "The record would leave your permitted scope.",
        "{}",
        shelved.text()
    );
    let bin = stored(&app, "w_bins", 1).await;
    assert_eq!(
        (&bin["title"], &bin["archived"]),
        (&json!("bin"), &Value::Null),
        "rolled back"
    );
}

// --- 9d. what the policy and server-value stages answer ----------------------------------------------

/// A validation error from another resource's policy, met while the policy stage checks a
/// relation delta, is projected through the write's gates: a field of the tags never reaches the
/// items' reply.
#[laravel::test(app = app)]
async fn w9d_a_targets_validation_error_is_projected(app: Application) {
    let _ = setup(&app).await;
    let leaky = common::token(&app, "user:leaky", ActorKind::Human, &["editor"]).await;
    let refused = patch(&app, &leaky, "items", 1, json!({ "tags": { "add": [1] } }), None).await;
    assert!(refused.status().is_client_error(), "{}", refused.text());
    assert!(!refused.text().contains("internal_code"), "{}", refused.text());
    assert_eq!(links(&app, 1).await, [] as [i64; 0]);
}

/// Server values are generated before the policy check but validated after it, so a create with a
/// missing required field and a server default that breaks its rule answers the missing field.
#[laravel::test(app = app)]
async fn w9d_a_missing_required_field_answers_before_a_server_values_rule(app: Application) {
    let _ = setup(&app).await;
    let token = common::token(&app, "user:nodefault", ActorKind::Human, &["admin"]).await;
    let missing = app
        .post(format!("{API}/resources/items"))
        .token(&token)
        .json(json!({}))
        .await;
    missing.assert_status(422);
    let fields = &missing.json()["error"]["fields"];
    assert!(fields["title"].is_array(), "{}", missing.text());
    assert!(fields.get("note").is_none(), "{}", missing.text());
    // With the title, the default's rule answers.
    let invalid = app
        .post(format!("{API}/resources/items"))
        .token(&token)
        .json(json!({ "title": "t", "tenant_id": 1 }))
        .await;
    invalid.assert_status(422);
    assert!(
        invalid.json()["error"]["fields"]["note"].is_array(),
        "{}",
        invalid.text()
    );
}

// --- 10. nested roots -----------------------------------------------------------------------------

/// A kernel update from an after-hook is refused (`Internal`) and the outer write rolls
/// back. One inside an application transaction runs, and commits with it, since
/// laravel runs every seeder in a transaction, and seeders write through the kernel.
#[laravel::test(app = app)]
async fn w10_kernel_writes_dont_nest(app: Application) {
    let admin = setup(&app).await;
    let nested = patch(&app, &admin, "items", 1, json!({ "title": "nest" }), None).await;
    nested.assert_status(500);
    assert_eq!(stored(&app, "w_items", 1).await["title"], "start");
    assert_eq!(stored(&app, "w_items", 2).await["note"], Value::Null);
    let inside = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let ctx = rt
                .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
                .context()
                .await?;
            let result = laravel::db::transaction(async |_tx: &mut laravel::db::Transaction<'_>| {
                Ok::<_, laravel::Error>(
                    backroom::security::enforce::update(&rt, &ctx, "items", "1", row(json!({ "note": "x" })), None)
                        .await,
                )
            })
            .await
            .map_err(BackroomError::from_laravel)?;
            Ok::<_, BackroomError>(result)
        })
        .await
        .expect("the transaction ran");
    assert_eq!(inside.expect("the update inside the transaction").data["note"], "x");
    assert_eq!(stored(&app, "w_items", 1).await["note"], "x");
}

/// The B0.5 ruling: inside an application transaction a kernel write is one attempt. A forced
/// `Busy` is not retried: it is the write's answer, and the caller's transaction decides the rest.
/// Its after-commit work waits for the caller's commit.
#[laravel::test(app = app)]
async fn w10_inside_an_application_transaction_a_write_is_one_attempt(app: Application) {
    let _ = setup(&app).await;
    let (busy, steps) = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let ctx = rt
                .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
                .context()
                .await?;
            let outcome = laravel::db::transaction(async |_tx: &mut laravel::db::Transaction<'_>| {
                Ok::<_, laravel::Error>(
                    backroom::testing::write_steps(backroom::testing::at_write_point(
                        WritePoint::AfterLock,
                        busy(),
                        backroom::security::enforce::update(&rt, &ctx, "items", "1", row(json!({ "note": "x" })), None),
                    ))
                    .await,
                )
            })
            .await
            .map_err(BackroomError::from_laravel)?;
            Ok::<_, BackroomError>(outcome)
        })
        .await
        .expect("the transaction ran");
    assert!(matches!(busy, Err(BackroomError::Busy)), "{busy:?}");
    assert_eq!(attempts(&steps).1.len(), 1, "one attempt: {steps:?}");
    assert_eq!(stored(&app, "w_items", 1).await["note"], Value::Null);
    let (inside, after) = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let ctx = rt
                .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
                .context()
                .await?;
            let inside = laravel::db::transaction(async |_tx: &mut laravel::db::Transaction<'_>| {
                backroom::security::enforce::update(&rt, &ctx, "items", "1", row(json!({ "title": "later" })), None)
                    .await
                    .map_err(BackroomError::into_laravel)?;
                Ok::<_, laravel::Error>(LATER.load(Ordering::SeqCst))
            })
            .await
            .map_err(BackroomError::from_laravel)?;
            Ok::<_, BackroomError>((inside, LATER.load(Ordering::SeqCst)))
        })
        .await
        .expect("the transaction ran");
    assert!(!inside, "the after-commit work waits for the caller's commit");
    assert!(after, "and runs once it commits");
}

// --- 11. stores -----------------------------------------------------------------------------------

/// A store's calls, by method.
#[derive(Default, Debug)]
struct Calls {
    lock: AtomicUsize,
    read_locked: AtomicUsize,
    create_unchecked: AtomicUsize,
    update_unchecked: AtomicUsize,
    get: AtomicUsize,
    create: AtomicUsize,
    update: AtomicUsize,
    /// How many of the next writes fail `Busy`.
    busy: AtomicUsize,
}

impl Calls {
    fn count(counter: &AtomicUsize) -> usize {
        counter.load(Ordering::SeqCst)
    }

    fn total(&self) -> usize {
        [
            &self.lock,
            &self.read_locked,
            &self.create_unchecked,
            &self.update_unchecked,
            &self.get,
            &self.create,
            &self.update,
        ]
        .iter()
        .map(|counter| Self::count(counter))
        .sum()
    }

    /// Whether this write fails busy (one of the next `busy`).
    fn busy(&self) -> bool {
        self.busy
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
            .is_ok()
    }
}

/// An in-memory store that counts its calls.
struct MemoryStore {
    rows: Mutex<BTreeMap<i64, Value>>,
    calls: Arc<Calls>,
    /// A read under a scope is `Forbidden`.
    forbid_scoped: bool,
}

impl MemoryStore {
    fn row(&self, id: &str) -> Option<Value> {
        let id: i64 = id.parse().ok()?;
        self.rows.lock().expect("rows").get(&id).cloned()
    }

    fn insert(&self, data: Row) -> Value {
        let mut rows = self.rows.lock().expect("rows");
        let id = rows.keys().next_back().copied().unwrap_or(0) + 1;
        let mut row = data;
        row.insert("id".into(), json!(id));
        rows.insert(id, Value::Object(row.clone()));
        Value::Object(row)
    }

    fn merge(&self, id: &str, data: Row) -> Option<Value> {
        let id: i64 = id.parse().ok()?;
        let mut rows = self.rows.lock().expect("rows");
        let row = rows.get_mut(&id)?;
        for (key, value) in data {
            row[key.as_str()] = value;
        }
        Some(row.clone())
    }
}

impl ResourceStore for MemoryStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true).update(true)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        let data: Vec<Value> = self.rows.lock().expect("rows").values().cloned().collect();
        let total = Some(data.len() as u64);
        Box::pin(async move { Ok(ListPage::new(data, 1, 25, total)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.calls.get.fetch_add(1, Ordering::SeqCst);
        let row = self.row(&id);
        Box::pin(async move { Ok(row) })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        self.calls.create.fetch_add(1, Ordering::SeqCst);
        let result = if self.calls.busy() {
            Err(BackroomError::Busy)
        } else {
            Ok(self.insert(data))
        };
        Box::pin(async move { result })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        self.calls.update.fetch_add(1, Ordering::SeqCst);
        let result = if self.calls.busy() {
            Err(BackroomError::Busy)
        } else {
            self.merge(&id, data).ok_or(BackroomError::NotFound)
        };
        Box::pin(async move { result })
    }
}

impl AtomicStore for MemoryStore {
    fn lock_row<'a>(&'a self, _: &'a AdminContext, _: &'a str) -> BoxFuture<'a, backroom::Result<()>> {
        self.calls.lock.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn read_locked<'a>(
        &'a self,
        _: &'a AdminContext,
        id: &'a str,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, backroom::Result<Option<Value>>> {
        self.calls.read_locked.fetch_add(1, Ordering::SeqCst);
        if self.forbid_scoped && scope.is_some() {
            return Box::pin(async { Err(BackroomError::forbidden()) });
        }
        let row = self.row(id);
        Box::pin(async move { Ok(row) })
    }

    fn create_unchecked<'a>(&'a self, _: &'a AdminContext, data: Row) -> BoxFuture<'a, backroom::Result<String>> {
        self.calls.create_unchecked.fetch_add(1, Ordering::SeqCst);
        let result = if self.calls.busy() {
            Err(BackroomError::Busy)
        } else {
            Ok(self.insert(data)["id"].to_string())
        };
        Box::pin(async move { result })
    }

    fn update_unchecked<'a>(
        &'a self,
        _: &'a AdminContext,
        id: &'a str,
        data: Row,
    ) -> BoxFuture<'a, backroom::Result<()>> {
        self.calls.update_unchecked.fetch_add(1, Ordering::SeqCst);
        let result = if self.calls.busy() {
            Err(BackroomError::Busy)
        } else {
            self.merge(id, data).map(|_| ()).ok_or(BackroomError::NotFound)
        };
        Box::pin(async move { result })
    }
}

/// A hand-written resource over a [`MemoryStore`], registered as atomic or not.
struct Memory {
    slug: &'static str,
    atomic: bool,
    /// `Op::Get` is scoped (to `title` = `one`), so the reply's read passes a scope.
    scoped_get: bool,
    store: MemoryStore,
}

impl Resource for Memory {
    type Store = MemoryStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Memo"
    }
    fn plural_label(&self) -> &'static str {
        "Memos"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let scoped = self.scoped_get && op == Op::Get;
        Box::pin(async move {
            Ok(if scoped {
                Access::Scope(FilterExpr::eq("title", "one"))
            } else {
                Access::Allow
            })
        })
    }
    fn atomic_store(&self) -> Option<&dyn AtomicStore> {
        if self.atomic { Some(&self.store) } else { None }
    }
}

thread_local! {
    /// This test's stores' calls: the atomic one's, then the plain one's.
    static MEMORY: std::cell::RefCell<Option<(Arc<Calls>, Arc<Calls>)>> = const { std::cell::RefCell::new(None) };
}

fn memory(slug: &'static str, atomic: bool, calls: &Arc<Calls>) -> Memory {
    Memory {
        slug,
        atomic,
        scoped_get: false,
        store: MemoryStore {
            rows: Mutex::new(BTreeMap::from([(1, json!({ "id": 1, "title": "one" }))])),
            calls: Arc::clone(calls),
            forbid_scoped: false,
        },
    }
}

fn memory_app() -> Application {
    let (atomic, plain) = (Arc::new(Calls::default()), Arc::new(Calls::default()));
    MEMORY.with_borrow_mut(|slot| *slot = Some((Arc::clone(&atomic), Arc::clone(&plain))));
    let mut refusing = memory("refusings", true, &Arc::new(Calls::default()));
    refusing.scoped_get = true;
    refusing.store.forbid_scoped = true;
    common::configure_with(
        BackroomPanel::new("wmemory")
            .admin_roles(["admin"])
            .resource(memory("atomics", true, &atomic))
            .resource(memory("plains", false, &plain))
            .resource(refusing),
    )
    .create()
}

fn calls() -> (Arc<Calls>, Arc<Calls>) {
    MEMORY.with_borrow(|slot| slot.clone().expect("memory_app ran on this thread"))
}

/// An `AtomicStore` gets one lock and one locked read per update attempt (plus the
/// read after the store write and the final re-reads), and its unchecked writes once per attempt; never
/// its checked `create` / `update`.
#[laravel::test(app = memory_app)]
async fn w11_an_atomic_store_is_called_once_per_attempt(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let (atomic, _) = calls();
    patch(&app, &admin, "atomics", 1, json!({ "title": "two" }), None)
        .await
        .assert_ok();
    assert_eq!(Calls::count(&atomic.lock), 1);
    assert_eq!(Calls::count(&atomic.update_unchecked), 1);
    assert_eq!(Calls::count(&atomic.update), 0);
    // The locked read, the read after the store write, the final re-read and its scoped `Get`.
    assert_eq!(Calls::count(&atomic.read_locked), 4);
    atomic.busy.store(1, Ordering::SeqCst);
    patch(&app, &admin, "atomics", 1, json!({ "title": "three" }), None)
        .await
        .assert_ok();
    assert_eq!(Calls::count(&atomic.lock), 3, "a busy attempt runs again, unversioned");
    assert_eq!(Calls::count(&atomic.update_unchecked), 3);
    let created = app
        .post(format!("{API}/resources/atomics"))
        .token(&admin)
        .json(json!({ "title": "new" }))
        .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["title"], "new");
    assert_eq!(Calls::count(&atomic.create_unchecked), 1);
    assert_eq!(Calls::count(&atomic.create), 0);
}

/// A store that isn't atomic keeps main's behaviour: an unversioned write runs
/// once on `Busy`, a versioned one up to 3 times.
#[laravel::test(app = memory_app)]
async fn w11_a_plain_store_keeps_mains_retries(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let (_, plain) = calls();
    plain.busy.store(10, Ordering::SeqCst);
    patch(&app, &admin, "plains", 1, json!({ "title": "two" }), None)
        .await
        .assert_status(503);
    assert_eq!(Calls::count(&plain.update), 1, "unversioned: once");
    plain.busy.store(0, Ordering::SeqCst);
    let version = record(&app, &admin, "plains", 1).await["version"]
        .as_str()
        .expect("version")
        .to_owned();
    plain.busy.store(10, Ordering::SeqCst);
    patch(&app, &admin, "plains", 1, json!({ "title": "two" }), Some(&version))
        .await
        .assert_status(503);
    assert_eq!(Calls::count(&plain.update), 4, "versioned: 3 attempts");
    assert_eq!(Calls::count(&plain.lock), 0);
}

/// A guard on a store that isn't atomic is `Internal`, before any read or write.
#[laravel::test(app = memory_app)]
async fn w9b_a_guard_on_a_plain_store_fails_closed(app: Application) {
    let (_, plain) = calls();
    let result = app
        .scope(async || {
            let rt = backroom::panel().await.expect("panel");
            let ctx = rt
                .acting_as(actor("user:admin", ActorKind::Human, &["admin"]))
                .context()
                .await
                .expect("context");
            let guard = guard(|_| Ok(()));
            backroom::testing::update_with_guard(&rt, &ctx, "plains", "1", row(json!({ "title": "x" })), None, &*guard)
                .await
        })
        .await;
    assert!(matches!(result, Err(BackroomError::Internal(_))), "{result:?}");
    assert_eq!(plain.total(), 0, "{plain:?}");
}

/// The reply's scoped read is refused (`Forbidden`) by the store: the write
/// has committed, so the final re-read treats it as not readable and answers the receipt, with no denied row.
#[laravel::test(app = memory_app)]
async fn w11_a_refused_reply_read_answers_the_receipt(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let saved = patch(&app, &admin, "refusings", 1, json!({ "title": "two" }), None).await;
    saved.assert_ok();
    assert_eq!(
        saved.json(),
        json!({ "saved": true, "id": null, "data": null }),
        "{}",
        saved.text()
    );
    assert_eq!(denials(&app, "user:admin").await, 0);
}

/// Only a resource with an atomic store can answer the receipt, so only its
/// write tools publish the `oneOf`; a plain store's keep main's record schema exactly.
#[laravel::test(app = memory_app)]
async fn w11_only_atomic_stores_publish_the_receipt_schema(app: Application) {
    let agent = common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let schema = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name}"))["outputSchema"]
            .clone()
    };
    for name in ["plains_update", "plains_create"] {
        // The record, and a dry run; never the receipt.
        let branches = schema(name);
        assert_eq!(
            branches["oneOf"].as_array().map(Vec::len),
            Some(2),
            "{name}: {branches}"
        );
        assert!(!branches.to_string().contains("saved"), "{name}: {branches}");
        let plain = branches["oneOf"][0].clone();
        assert_eq!(plain["type"], "object");
        assert_eq!(plain["required"], json!(["data", "version"]), "{name}: {plain}");
        assert_eq!(
            plain["properties"]["truncated"],
            json!({ "type": "array", "items": { "type": "string" } })
        );
    }
    for name in ["atomics_update", "atomics_create"] {
        let atomic = schema(name);
        assert_eq!(atomic["oneOf"].as_array().map(Vec::len), Some(3), "{name}: {atomic}");
    }
}
