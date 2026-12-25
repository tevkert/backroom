//! The guardrails' three rules, each where it could slip:
//!
//! - a charge is never taken back, and every attempt pays (an overcharge is fine, an execution
//!   with no standing charge never happens);
//! - every write by a token reads its trip as committed now, inside work already paid for and on
//!   every panel alike, and only a write grants cover;
//! - a token no other connection can see counts only when it was minted in the caller's own open
//!   transaction, and trips there.
//!
//! A charge commits beside the request, so every test here runs on its own scratch database.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::common::{self, Article, PublishInput};
use crate::{m39_fixtures as m39, m43_fixtures as m43, m44_fixtures as m44};
use backroom::import::ImportModes;
use backroom::prelude::*;
use backroom::reorder::Place;
use backroom::testing::{WritePoint, WriteWork};
use backroom::tools::Toolset;
use backroom::{ActionBudget, ActionRequest, Guardrails};
use laravel::model::{BelongsToMany, model};
use laravel::testing::{TestResponse, prelude::*};
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";
const MODULE: &str = module_path!();

/// The invoices once more, whose product links wait for an admin's approval.
#[model(table = "m43_invoices")]
#[derive(Admin)]
pub struct Kit {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(
        table = "m43_invoice_product",
        foreign_join_key = "invoice_id",
        related_join_key = "product_id"
    )]
    pub pieces: BelongsToMany<Piece>,
}

/// The products the kits link to.
#[model(table = "m43_products")]
#[derive(Admin)]
pub struct Piece {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Piece {
    fn fields(f: &mut Fields<Self>) {
        f.field(Piece::id);
        f.field(Piece::name);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Piece::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for Kit {
    fn fields(f: &mut Fields<Self>) {
        f.field(Kit::id);
        f.field(Kit::title);
        f.many(Kit::pieces)
            .label("Pieces")
            .approval(ApprovalRule::by(["admin"]));
    }

    fn options(o: &mut Options<Self>) {
        o.title(Kit::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The orders, open to agents.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct AgentOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for AgentOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("agent_orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE).roles(["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(AgentOrder::number).filterable(true).rules(rules![unique]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The handle `catcher` calls its tripping throttle through: the same token as the request.
static CATCHER: OnceLock<Acting> = OnceLock::new();
/// The handle the read-only actions write through: the same token as the request.
static PEEKER: OnceLock<Acting> = OnceLock::new();
/// The handle `insists` calls `refuses` through: the same token as the request.
static INSISTER: OnceLock<Acting> = OnceLock::new();
/// How many times `flaky` ran.
static FLAKY: AtomicUsize = AtomicUsize::new(0);
/// The product `link_queued` and `link_approved` link a new bundle to.
static PART: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// Where two `meet` calls by one actor wait for each other, each inside its own action
/// transaction (by actor, so tests running side by side never meet each other's calls).
static MEETINGS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Arc<tokio::sync::Barrier>>>> =
    std::sync::LazyLock::new(Mutex::default);

/// The articles once more, with actions whose bodies write back through the kernel.
pub struct Probe {
    store: ModelStore<Article>,
}

impl Resource for Probe {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "probes"
    }
    fn label(&self) -> &'static str {
        "Probes"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![
            erase_action(Probing::new("trips1", Body::Nothing).budget(ActionBudget::per_hour(1).trips())),
            erase_action(Probing::new("catcher", Body::CatchThenWrite)),
            erase_action(Probing::new("flaky", Body::FirstRefuses)),
            erase_action(Probing::new("meet", Body::MeetThenWrite)),
            erase_action(Probing::new("refuses", Body::Refuses)),
            erase_action(Probing::new("insists", Body::AskRefused).approved()),
            erase_action(Probing::new("link_queued", Body::CreateLinked).queued()),
            erase_action(Probing::new("link_approved", Body::CreateLinked).approved()),
            erase_action(Probing::new("peek", Body::WriteThroughPeeker).read_only()),
            erase_action(
                Probing::new("peek_queued", Body::WriteThroughPeeker)
                    .read_only()
                    .queued(),
            ),
            erase_action(
                Probing::new("peek_approved", Body::WriteThroughPeeker)
                    .read_only()
                    .approved(),
            ),
            erase_action(Probing::new("discard", Body::DeleteFirst).destructive().approved()),
        ]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_any_role(&["admin", "moderator"]) {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

#[derive(Clone, Copy)]
enum Body {
    /// Touches nothing.
    Nothing,
    /// Spends `trips1` twice through [`CATCHER`] (the second call trips the token), shrugs off
    /// the refusal, then renames its first target with the action's own context.
    CatchThenWrite,
    /// Refuses the first time it runs, then succeeds.
    FirstRefuses,
    /// Always refuses.
    Refuses,
    /// Calls `refuses` three times through [`INSISTER`] and shrugs off each refusal.
    AskRefused,
    /// Renames its first target through [`PEEKER`].
    WriteThroughPeeker,
    /// Waits for another `meet` call by its actor at [`MEETINGS`], then renames its first target with the
    /// action's own context.
    MeetThenWrite,
    /// Creates a bundle linked to [`PART`] with the action's own context.
    CreateLinked,
    /// Deletes its first target.
    DeleteFirst,
}

pub struct Probing {
    name: &'static str,
    body: Body,
    budget: Option<ActionBudget>,
    effect: SideEffect,
    queued: bool,
    approved: bool,
}

impl Probing {
    const fn new(name: &'static str, body: Body) -> Self {
        Self {
            name,
            body,
            budget: None,
            effect: SideEffect::Mutating,
            queued: false,
            approved: false,
        }
    }
    const fn budget(mut self, budget: ActionBudget) -> Self {
        self.budget = Some(budget);
        self
    }
    const fn read_only(mut self) -> Self {
        self.effect = SideEffect::ReadOnly;
        self
    }
    const fn destructive(mut self) -> Self {
        self.effect = SideEffect::Destructive;
        self
    }
    const fn queued(mut self) -> Self {
        self.queued = true;
        self
    }
    const fn approved(mut self) -> Self {
        self.approved = true;
        self
    }
}

impl Action for Probing {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        "A probe."
    }
    fn side_effect(&self) -> SideEffect {
        self.effect
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        if self.approved {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".into()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn queue(&self) -> Option<backroom::QueueSpec> {
        self.queued.then(backroom::QueueSpec::new)
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn budget(&self) -> Option<ActionBudget> {
        self.budget
    }
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        let body = self.body;
        Box::pin(async move {
            match body {
                Body::Nothing => {}
                Body::CatchThenWrite => {
                    let acting = CATCHER.get().expect("the handle");
                    for _ in 0..2 {
                        let _ = Box::pin(
                            acting
                                .resource("probes")
                                .run("trips1", ActionRequest::targets(ids.clone())),
                        )
                        .await;
                    }
                    let rt = backroom::panel().await?;
                    Box::pin(backroom::security::enforce::update(
                        &rt,
                        ctx,
                        "articles",
                        &ids[0],
                        row(json!({ "title": "after the trip" })),
                        None,
                    ))
                    .await?;
                }
                Body::FirstRefuses => {
                    if FLAKY.fetch_add(1, Ordering::SeqCst) == 0 {
                        return Err(BackroomError::forbidden());
                    }
                }
                Body::Refuses => return Err(BackroomError::forbidden()),
                Body::AskRefused => {
                    let acting = INSISTER.get().expect("the handle");
                    for _ in 0..3 {
                        let refused = Box::pin(
                            acting
                                .resource("probes")
                                .run("refuses", ActionRequest::targets(ids.clone())),
                        )
                        .await;
                        assert!(refused.is_err_and(|error| error.is_forbidden()));
                    }
                }
                Body::MeetThenWrite => {
                    let meeting = Arc::clone(
                        MEETINGS
                            .lock()
                            .unwrap()
                            .entry(ctx.actor.id.clone())
                            .or_insert_with(|| Arc::new(tokio::sync::Barrier::new(2))),
                    );
                    tokio::time::timeout(std::time::Duration::from_secs(20), meeting.wait())
                        .await
                        .map_err(|_| BackroomError::Internal("the other call never came".into()))?;
                    let rt = backroom::panel().await?;
                    Box::pin(backroom::security::enforce::update(
                        &rt,
                        ctx,
                        "articles",
                        &ids[0],
                        row(json!({ "title": "met" })),
                        None,
                    ))
                    .await?;
                }
                Body::CreateLinked => {
                    let rt = backroom::panel().await?;
                    let part = PART.load(Ordering::SeqCst);
                    Box::pin(backroom::security::enforce::create(
                        &rt,
                        ctx,
                        "bundles",
                        row(json!({ "title": "linked later", "products": { "add": [part] } })),
                    ))
                    .await?;
                }
                Body::DeleteFirst => {
                    let id: i64 = ids[0].parse().expect("a key");
                    laravel::db::table("articles")
                        .filter(laravel::db::col("id").eq(id))
                        .delete()
                        .await?;
                }
                Body::WriteThroughPeeker => {
                    let acting = PEEKER.get().expect("the handle");
                    Box::pin(
                        acting
                            .resource("articles")
                            .update(&ids[0], json!({ "title": "peeked" })),
                    )
                    .await?;
                }
            }
            Ok(ActionResponse::updated(ids.len() as u64, ids.len() as u64))
        })
    }
}

fn probing(guardrails: Option<fn(Guardrails) -> Guardrails>) -> BackroomPanel {
    let panel = common::panel().resource(Probe {
        store: ModelStore::read_only(common::article_fields()),
    });
    match guardrails {
        Some(configure) => panel.guardrails(configure),
        None => panel,
    }
}

async fn booted(panel: BackroomPanel) -> Application {
    let app = common::configure_scratch(panel).create();
    app.command("migrate").await.assert_successful();
    app
}

/// An ownerless agent token (mode `full`) with role `admin`.
async fn agent(app: &Application, name: &str) -> String {
    common::token(app, &format!("agent:{name}"), ActorKind::Agent, &["admin"]).await
}

/// Mints an ownerless agent `name` with role `admin`: its id and its in-process handle.
async fn minted(app: &Application, name: &'static str) -> (String, Acting) {
    let minted = app
        .scope(async move || backroom::panel().await?.mint(common::admin_agent(name).await).await)
        .await
        .expect("minted");
    (minted.record.id.clone(), minted.acting)
}

async fn sql(app: &Application, statement: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(statement))
            .unprepared()
            .await
    })
    .await
    .expect("statement");
}

/// The total of every window of budget `name`.
async fn used(app: &Application, name: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = '{name}'"),
    )
    .await
}

async fn events(app: &Application, event: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}'"),
    )
    .await
}

async fn act(app: &Application, token: &str, slug: &str, action: &str, ids: &[i64]) -> TestResponse {
    app.post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(token)
        .json(json!({ "target_ids": ids.iter().map(ToString::to_string).collect::<Vec<_>>(), "input": {} }))
        .await
}

async fn title(app: &Application, id: i64) -> String {
    app.scope(async move || {
        laravel::db::table("articles")
            .filter(laravel::db::col("id").eq(id))
            .value::<String>("title")
            .await
    })
    .await
    .expect("read")
    .unwrap_or_default()
}

async fn tripped_mode(app: &Application, id: &str) -> Option<String> {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id))
            .value::<Option<String>>("tripped_mode")
            .await
    })
    .await
    .expect("read")
    .flatten()
}

fn row(value: Value) -> backroom::Row {
    value.as_object().cloned().expect("an object")
}

/// The statement that trips token `id` to read-only, as a trip would.
fn trip_sql(id: &str) -> String {
    format!(
        "UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', tripped_trace = 'by-hand' WHERE id = '{id}'"
    )
}

/// Runs `statement` on its own connection, beside whatever transaction the task has open.
async fn beside(statement: String) -> laravel::Result<()> {
    laravel::db::default_connection()?
        .outside_transaction()
        .transaction(async move |_: &mut laravel::db::Transaction<'_>| {
            laravel::db::default_connection()?
                .query(laravel::db::AssertSqlSafe(statement.clone()))
                .unprepared()
                .await
                .map(drop)
        })
        .await
}

/// A [`WriteWork`] that fails its attempt as a busy database would, once.
fn busy_once() -> WriteWork {
    let done = Arc::new(AtomicUsize::new(0));
    Arc::new(move || {
        let done = Arc::clone(&done);
        Box::pin(async move {
            if done.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(BackroomError::Busy)
            } else {
                Ok(())
            }
        })
    })
}

// --- Never undercharged ---------------------------------------------------------------------------

#[laravel::test]
async fn a_duplicate_runs_only_under_the_first_calls_standing_charge() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(10)))).await;
    let (_, acting) = minted(&app, "duplicate").await;
    let acting = Arc::new(acting);
    let article = common::article(&app, "dup", "draft").await;
    let targets = vec![article.id.to_string()];
    let (first, second) = (Arc::clone(&acting), Arc::clone(&acting));
    let (mine, theirs) = (targets.clone(), targets);
    let admitted = Arc::new(Notify::new());
    let first_done = Arc::new(Notify::new());
    let (signal, wait) = (Arc::clone(&admitted), Arc::clone(&first_done));
    let joined: Arc<Mutex<Option<tokio::task::JoinHandle<backroom::Result<backroom::ActionOutcome>>>>> = Arc::default();
    let slot = Arc::clone(&joined);
    let release = Arc::clone(&first_done);
    let outcome = app
        .scope(async move || {
            let outcome = backroom::testing::before_claim(
                // The first call is charged and waits to claim its key; a duplicate (on its own
                // task, as a concurrent request is) is admitted under the same claim, then waits
                // until the first one is over.
                move || async move {
                    let handle = laravel::task::spawn(async move {
                        Box::pin(backroom::testing::before_claim(
                            move || async move {
                                signal.notify_one();
                                wait.notified().await;
                            },
                            second
                                .resource("probes")
                                .run("flaky", ActionRequest::targets(theirs).idempotency_key("dup")),
                        ))
                        .await
                    });
                    *slot.lock().unwrap() = Some(handle);
                    admitted.notified().await;
                },
                Box::pin(
                    first
                        .resource("probes")
                        .run("flaky", ActionRequest::targets(mine).idempotency_key("dup")),
                ),
            )
            .await;
            release.notify_one();
            Ok::<_, BackroomError>(outcome)
        })
        .await
        .expect("raced");
    // The first call ran and was refused; the duplicate ran after it, and succeeded.
    assert!(matches!(outcome, Err(BackroomError::Forbidden(_))), "{outcome:?}");
    let handle = joined.lock().unwrap().take().expect("the duplicate ran");
    let duplicate = app
        .scope(async move || Ok::<_, laravel::Error>(handle.await))
        .await
        .expect("joined")
        .expect("no panic");
    assert!(duplicate.is_ok(), "{duplicate:?}");
    assert_eq!(FLAKY.load(Ordering::SeqCst), 2, "both ran");
    // One charge stands for both: the first call's, kept although it was refused.
    assert_eq!(used(&app, "g.mut").await, 1);
}

#[laravel::test]
async fn every_attempt_of_a_move_pays() {
    let app = booted(
        common::panel()
            .guardrails(|g| g.targets_per_hour(10))
            .discover(m44::MODULE),
    )
    .await;
    let (_, acting) = minted(&app, "mover").await;
    let (book, ids) = m44::book(&app, "spaced", &[("a", 1000), ("b", 2000), ("c", 3000)]).await;
    let key = ids[2].to_string();
    let after = ids[0].to_string();
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = acting.context().await?;
        let moved = backroom::testing::at_write_point(
            WritePoint::BeforeCommit,
            busy_once(),
            backroom::security::enforce::reorder(&rt, &ctx, "chapters", &key, Place::After(Some(after)), None),
        )
        .await;
        assert!(moved.is_ok(), "{moved:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("moved");
    assert_eq!(m44::titles(&app, book).await, ["a", "c", "b"]);
    // Each attempt planned the move and paid for it before writing. On SQLite the first
    // attempt's charge joined its transaction and rolled back with it; elsewhere it committed on
    // its own and stays: an overcharge, never a free move.
    let expected = if common::driver() == laravel::db::Driver::Sqlite {
        1
    } else {
        2
    };
    assert_eq!(used(&app, "g.tgt").await, expected);
}

#[laravel::test]
async fn every_attempt_of_a_write_with_a_link_pays() {
    let app = booted(
        common::panel()
            .guardrails(|g| g.targets_per_hour(10))
            .discover(crate::m72c_reservations::MODULE),
    )
    .await;
    let (_, acting) = minted(&app, "linker").await;
    let products = m43::products(&app, &["p1"]).await;
    let product = products[0];
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = acting.context().await?;
        let created = backroom::testing::at_write_point(
            WritePoint::BeforeCommit,
            busy_once(),
            backroom::security::enforce::create(
                &rt,
                &ctx,
                "bundles",
                row(json!({ "title": "linked", "products": { "add": [product] } })),
            ),
        )
        .await;
        assert!(created.is_ok(), "{created:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("created");
    // The record (charged once, at the seam) and its link (charged by each attempt's plan).
    let expected = if common::driver() == laravel::db::Driver::Sqlite {
        2
    } else {
        3
    };
    assert_eq!(used(&app, "g.tgt").await, expected);
}

#[laravel::test]
async fn a_clear_while_a_call_waits_is_never_undone_by_that_call() {
    crate::skip_on!(
        Sqlite,
        "the waiting call holds SQLite's one writer, so nothing commits beside it"
    );
    let app = booted(probing(Some(|g| g.mutations_per_hour(10))).discover(MODULE)).await;
    let (id, acting) = minted(&app, "waiting").await;
    let acting = Arc::new(acting);
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // Kits take the locked write, which pauses before its lock.
    let (doomed, _) = m43::invoice(&app, "doomed", &[]).await;
    let (other, _) = m43::invoice(&app, "other", &[]).await;
    let paused = Arc::new(Notify::new());
    let resume = Arc::new(Notify::new());
    let (at, go) = (Arc::clone(&paused), Arc::clone(&resume));
    let work: WriteWork = Arc::new(move || {
        let (at, go) = (Arc::clone(&at), Arc::clone(&go));
        Box::pin(async move {
            at.notify_one();
            go.notified().await;
            Ok(())
        })
    });
    let (late_handle, key) = (Arc::clone(&acting), doomed.to_string());
    // The call, admitted and charged, waits before it locks its record.
    let waiting = app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = late_handle.context().await?;
        Ok::<_, BackroomError>(
            backroom::testing::at_write_point(
                WritePoint::BeforeLock,
                work,
                backroom::security::enforce::update(&rt, &ctx, "kits", &key, row(json!({ "title": "late" })), None),
            )
            .await
            .map(drop),
        )
    });
    // While it waits: the token trips, a person clears it (its counters start over), the same
    // token makes a fresh write, charged in the window the clear started, and the waiting call's
    // record goes away.
    let meanwhile = async {
        paused.notified().await;
        sql(&app, trip_sql(&id)).await;
        app.post(format!("{API}/tokens/{id}/clear-trip"))
            .token(&admin)
            .json(json!({}))
            .await
            .assert_ok();
        let (fresh, target) = (Arc::clone(&acting), other.to_string());
        app.scope(async move || Box::pin(fresh.resource("kits").update(&target, json!({ "title": "fresh" }))).await)
            .await
            .expect("the fresh write");
        sql(&app, format!("DELETE FROM m43_invoices WHERE id = {doomed}")).await;
        let before = used(&app, "g.mut").await;
        resume.notify_one();
        before
    };
    let (late, before) = tokio::join!(waiting, meanwhile);
    let late = late.expect("ran");
    assert!(matches!(late, Err(BackroomError::NotFound)), "{late:?}");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m43_invoices WHERE title = 'fresh'").await,
        1
    );
    // Its failure takes nothing back from the counters the clear started over.
    assert!(before >= 1, "the fresh write was charged");
    assert_eq!(used(&app, "g.mut").await, before);
}

#[laravel::test]
async fn a_direct_delete_sent_again_on_a_spent_budget_is_refused_and_trips() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(1)))).await;
    let token = agent(&app, "again").await;
    let id = app
        .scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq(common::admin_agent_id("agent:again", &["admin"])))
                .value::<String>("id")
                .await
        })
        .await
        .expect("read")
        .expect("a token");
    let article = common::article(&app, "gone", "draft").await;
    let delete = || {
        app.delete(format!("{API}/resources/articles/records/{}", article.id))
            .token(&token)
            .header("idempotency-key", "same")
    };
    let first = delete().await;
    assert_eq!(first.status(), 204, "{}", first.text());
    // The same delete again is another call: the spent budget refuses it, and trips the token.
    let again = delete().await;
    assert_eq!(again.status(), 429, "{}", again.text());
    assert_eq!(tripped_mode(&app, &id).await.as_deref(), Some("read_only"));
}

#[laravel::test]
async fn concurrent_commits_of_one_import_check_share_one_charge() {
    let app = booted(
        m39::panel()
            .discover(MODULE)
            .guardrails(|g| g.mutations_per_hour(100).targets_per_hour(100)),
    )
    .await;
    let _disk = m39::fake_local(&app).await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("importer").await)
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let check = m39::checked_on(
        &app,
        &raw,
        "agent_orders",
        "orders.csv",
        b"number,status,quantity,region\nA1,open,1,n\nA2,open,2,n\n",
        json!({ "mode": "create" }),
    )
    .await;
    let check = m39::id(&check).to_owned();
    let before = (used(&app, "g.mut").await, used(&app, "g.tgt").await);
    let acting = Arc::new(minted.acting);
    let (first, second) = (Arc::clone(&acting), Arc::clone(&acting));
    let request = || ActionRequest::standalone().input(json!({ "check": check }));
    let (mine, theirs) = (request(), request());
    let slot: Arc<Mutex<Option<backroom::Result<backroom::ActionOutcome>>>> = Arc::default();
    let filled = Arc::clone(&slot);
    let outcome = app
        .scope(async move || {
            let outcome = backroom::testing::before_claim(
                // Neither sends a key: both claim the check's own.
                move || async move {
                    let outcome = laravel::task::spawn(async move {
                        Box::pin(second.resource("agent_orders").run("@import", theirs)).await
                    })
                    .await
                    .expect("joined");
                    *filled.lock().unwrap() = Some(outcome);
                },
                Box::pin(first.resource("agent_orders").run("@import", mine)),
            )
            .await;
            Ok::<_, BackroomError>(outcome)
        })
        .await
        .expect("raced");
    let second = slot.lock().unwrap().take().expect("the second commit ran");
    assert!(second.is_ok(), "{second:?}");
    assert!(
        outcome.is_ok() || matches!(outcome, Err(BackroomError::Conflict(_))),
        "{outcome:?}"
    );
    assert_eq!(m39::order_count(&app).await, 2, "the rows were imported once");
    let after = (used(&app, "g.mut").await, used(&app, "g.tgt").await);
    assert_eq!(after.0 - before.0, 1, "one commit charged");
    assert_eq!(after.1 - before.1, 2, "its two rows");
}

// --- Every write checks the trip; only a write covers ------------------------------------------

#[laravel::test]
async fn a_write_inside_paid_work_sees_the_trip_that_work_made() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(100)))).await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("catcher").await)
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let id = minted.record.id.clone();
    assert!(CATCHER.set(minted.acting).is_ok(), "one handle per test binary");
    let article = common::article(&app, "before", "draft").await;
    let caught = act(&app, &raw, "probes", "catcher", &[article.id]).await;
    assert_eq!(caught.status(), 403, "{}", caught.text());
    assert_eq!(
        title(&app, article.id).await,
        "before",
        "nothing written after the trip"
    );
    if common::driver() != laravel::db::Driver::Sqlite {
        // On SQLite the trip joined the action's transaction and rolled back with it.
        assert_eq!(tripped_mode(&app, &id).await.as_deref(), Some("read_only"));
    }
}

#[laravel::test]
async fn a_read_only_action_covers_none_of_the_writes_it_makes() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(100)))).await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("peeker").await).await)
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    assert!(PEEKER.set(minted.acting).is_ok(), "one handle per test binary");
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let article = common::article(&app, "peek", "draft").await;
    // Called directly: the read paid nothing, so the write inside it is charged.
    act(&app, &raw, "probes", "peek", &[article.id]).await.assert_ok();
    assert_eq!(used(&app, "g.mut").await, 1);
    // Queued: the run's body is charged as well.
    let queued = act(&app, &raw, "probes", "peek_queued", &[article.id]).await;
    assert!(queued.status().is_success(), "{}", queued.text());
    assert_eq!(used(&app, "g.mut").await, 2);
    // Approved: so is the approved execution's.
    let pending = act(&app, &raw, "probes", "peek_approved", &[article.id]).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_ok();
    assert_eq!(used(&app, "g.mut").await, 3);
    assert_eq!(title(&app, article.id).await, "peeked");
}

/// What a worker does with a refusal is its own business: an approved body that tries and shrugs
/// doesn't trip the token that asked for it.
#[laravel::test]
async fn refusals_inside_an_approved_body_dont_count() {
    let app = booted(probing(Some(|g| {
        g.denied_burst(2, std::time::Duration::from_secs(600))
    })))
    .await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("insister").await)
                .await
        })
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let id = minted.record.id.clone();
    assert!(INSISTER.set(minted.acting).is_ok(), "one handle per test binary");
    let article = common::article(&app, "insist", "draft").await;
    let pending = act(&app, &raw, "probes", "insists", &[article.id]).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    // Decided in the panel: no token's request surrounds it, which would count for itself.
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let admin = rt.context(
            Actor::human("user:1").roles(["admin"]),
            backroom::Surface::Web,
            "decided",
        );
        backroom::approvals::approve(&rt, &admin, &approval, None).await
    })
    .await
    .expect("approved");
    assert_eq!(used(&app, "g.deny").await, 0);
    assert_eq!(tripped_mode(&app, &id).await, None);
}

/// Requests `action` on `article` as `raw`, then decides it as an admin inside a transaction that
/// read before the requester's token tripped; the decision's result.
async fn decided_on_an_older_snapshot(
    app: &Application,
    raw: &str,
    token_id: &str,
    request: TestResponse,
) -> backroom::Result<()> {
    let _ = raw;
    assert_eq!(request.status(), 202, "{}", request.text());
    let approval = request.json()["approval_id"].as_str().expect("an approval").to_owned();
    let trip = trip_sql(token_id);
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let admin = rt.context(
            Actor::human("user:1").roles(["admin"]),
            backroom::Surface::Web,
            "decided",
        );
        let slot: Arc<Mutex<Option<backroom::Result<()>>>> = Arc::default();
        let filled = Arc::clone(&slot);
        let _ = laravel::db::transaction(async move |_| {
            // The snapshot starts here, before the trip.
            laravel::db::table("backroom_tokens").count().await?;
            beside(trip.clone()).await?;
            let decided = backroom::approvals::approve(&rt, &admin, &approval, None).await;
            *filled.lock().unwrap() = Some(decided.map(drop));
            Ok::<(), laravel::Error>(())
        })
        .await;
        Ok::<_, BackroomError>(slot.lock().unwrap().take().expect("decided"))
    })
    .await
    .expect("ran")
}

#[laravel::test]
async fn a_decision_on_an_older_snapshot_runs_the_requester_as_its_token_is_now() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the trip can't commit beside the open transaction"
    );
    let app = booted(probing(None)).await;
    let raw = agent(&app, "requester").await;
    let id = app
        .scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq(common::admin_agent_id("agent:requester", &["admin"])))
                .value::<String>("id")
                .await
        })
        .await
        .expect("read")
        .expect("a token");
    // A publish and a destructive action, each of which an admin approves.
    let draft = common::article(&app, "draft", "draft").await;
    let request = act(&app, &raw, "articles", "publish", &[draft.id]).await;
    let published = decided_on_an_older_snapshot(&app, &raw, &id, request).await;
    assert!(published.is_err(), "{published:?}");
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM articles WHERE id = {} AND status = 'published'",
                draft.id
            )
        )
        .await,
        0
    );
    sql(&app, format!("UPDATE backroom_tokens SET tripped_mode = NULL, tripped_reason = NULL, tripped_trace = NULL WHERE id = '{id}'")).await;
    let kept = common::article(&app, "kept", "draft").await;
    let request = act(&app, &raw, "probes", "discard", &[kept.id]).await;
    let purged = decided_on_an_older_snapshot(&app, &raw, &id, request).await;
    assert!(purged.is_err(), "{purged:?}");
    assert_eq!(
        common::count_sql(&app, format!("SELECT COUNT(*) FROM articles WHERE id = {}", kept.id)).await,
        1
    );
}

#[laravel::test]
async fn a_relation_decision_on_an_older_snapshot_runs_the_requester_as_its_token_is_now() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the trip can't commit beside the open transaction"
    );
    let app = booted(common::panel().discover(MODULE)).await;
    let raw = agent(&app, "linker").await;
    let id = app
        .scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq(common::admin_agent_id("agent:linker", &["admin"])))
                .value::<String>("id")
                .await
        })
        .await
        .expect("read")
        .expect("a token");
    let (kit, _) = m43::invoice(&app, "kit", &[]).await;
    let pieces = m43::products(&app, &["p1"]).await;
    let request = app
        .post(format!("{API}/resources/kits/actions/@attach.pieces"))
        .token(&raw)
        .json(json!({ "target_ids": [kit.to_string()], "input": { "ids": [pieces[0]] } }))
        .await;
    let linked = decided_on_an_older_snapshot(&app, &raw, &id, request).await;
    assert!(linked.is_err(), "{linked:?}");
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m43_invoice_product").await, 0);
}

#[laravel::test]
async fn a_write_on_an_older_snapshot_never_acts_with_a_token_deleted_or_tripped_since() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: nothing commits beside the open transaction"
    );
    // A panel without guardrails or a tripping throttle: the trip is still read.
    let app = booted(common::panel()).await;
    let article = common::article(&app, "kept", "draft").await;
    for (name, statement) in [
        ("deleted", "DELETE FROM backroom_tokens WHERE id = '{id}'"),
        (
            "tripped",
            "UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', tripped_trace = 'by-hand' WHERE id = '{id}'",
        ),
    ] {
        let (id, acting) = minted(&app, if name == "deleted" { "deleted" } else { "tripped" }).await;
        let statement = statement.replace("{id}", &id);
        let key = article.id.to_string();
        let refused = app
            .scope(async move || {
                let slot: Arc<Mutex<Option<backroom::Result<()>>>> = Arc::default();
                let filled = Arc::clone(&slot);
                let _ = laravel::db::transaction(async move |_| {
                    laravel::db::table("backroom_tokens").count().await?;
                    beside(statement.clone()).await?;
                    let written = Box::pin(acting.resource("articles").update(&key, json!({ "title": "stale" })))
                        .await
                        .map(drop);
                    *filled.lock().unwrap() = Some(written);
                    Err::<(), _>(laravel::Error::msg("roll back"))
                })
                .await;
                Ok::<_, BackroomError>(slot.lock().unwrap().take().expect("ran"))
            })
            .await
            .expect("ran");
        match name {
            "deleted" => assert!(matches!(refused, Err(BackroomError::Unauthenticated)), "{refused:?}"),
            _ => assert!(matches!(refused, Err(BackroomError::Forbidden(_))), "{refused:?}"),
        }
    }
}

#[laravel::test]
async fn a_write_admitted_after_a_trip_commits_is_refused_and_one_admitted_before_finishes() {
    let app = booted(probing(None)).await;
    let (id, acting) = minted(&app, "racing").await;
    let acting = Arc::new(acting);
    let article = common::article(&app, "raced", "draft").await;
    let key = article.id.to_string();
    // Tripped just before its admission: refused.
    let (handle, trip, target) = (Arc::clone(&acting), trip_sql(&id), key.clone());
    let refused = app
        .scope(async move || {
            Ok::<_, BackroomError>(
                backroom::testing::before_admission(
                    move || async move {
                        beside(trip).await.expect("tripped");
                    },
                    Box::pin(handle.resource("articles").update(&target, json!({ "title": "after" }))),
                )
                .await
                .map(drop),
            )
        })
        .await
        .expect("ran");
    assert!(matches!(refused, Err(BackroomError::Forbidden(_))), "{refused:?}");
    assert_eq!(title(&app, article.id).await, "raced");

    // Tripped once admitted: the call is in flight, and finishes.
    sql(&app, format!("UPDATE backroom_tokens SET tripped_mode = NULL, tripped_reason = NULL, tripped_trace = NULL WHERE id = '{id}'")).await;
    let (handle, trip) = (Arc::clone(&acting), trip_sql(&id));
    let finished = app
        .scope(async move || {
            Ok::<_, BackroomError>(
                backroom::testing::before_claim(
                    move || async move {
                        beside(trip).await.expect("tripped");
                    },
                    Box::pin(
                        handle
                            .resource("articles")
                            .run("touch", ActionRequest::targets([key]).idempotency_key("in-flight")),
                    ),
                )
                .await
                .map(drop),
            )
        })
        .await
        .expect("ran");
    assert!(finished.is_ok(), "{finished:?}");
    assert_eq!(tripped_mode(&app, &id).await.as_deref(), Some("read_only"));
}

#[laravel::test]
async fn a_retained_toolset_writes_nothing_once_its_token_tripped() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(100)))).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(
                    Token::delegated(ada.id, "helper")
                        .roles(["admin"])
                        .mode(AccessMode::Standard),
                )
                .await
        })
        .await
        .expect("minted");
    let (id, acting) = (minted.record.id.clone(), minted.acting);
    let article = common::article(&app, "held", "draft").await;
    let key = article.id.to_string();
    let held = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let ctx = acting.context().await?;
            let tools = Toolset::new(&rt, &ctx);
            sql_here(format!(
                "UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', tripped_trace = 'by-hand' WHERE id = '{id}'"
            ))
            .await?;
            // Resolved in `standard`, the toolset is read-only now: its delete is refused, not held
            // for the person.
            Ok::<_, BackroomError>(
                tools
                    .call("articles_delete", json!({ "id": key }).as_object().cloned().unwrap())
                    .await,
            )
        })
        .await
        .expect("ran");
    assert!(matches!(held, Err(BackroomError::Forbidden(_))), "{held:?}");
    assert_eq!(
        common::count_sql(&app, format!("SELECT COUNT(*) FROM articles WHERE id = {}", article.id)).await,
        1
    );
}

/// Runs `statement` on the task's own connection.
async fn sql_here(statement: String) -> backroom::Result<()> {
    laravel::db::default_connection()
        .map_err(BackroomError::from_laravel)?
        .query(laravel::db::AssertSqlSafe(statement))
        .unprepared()
        .await
        .map(drop)
        .map_err(BackroomError::from_laravel)
}

#[laravel::test]
async fn queued_and_approved_bodies_meter_their_plans_as_a_direct_body_does() {
    let app = booted(probing(Some(|g| g.targets_per_hour(100))).discover(crate::m72c_reservations::MODULE)).await;
    let raw = agent(&app, "linker").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let parts = m43::products(&app, &["p1"]).await;
    PART.store(parts[0], Ordering::SeqCst);
    let article = common::article(&app, "anchor", "draft").await;
    // Queued: charged its one target when asked; its body's bundle is paid for, its link is not.
    let queued = act(&app, &raw, "probes", "link_queued", &[article.id]).await;
    assert!(queued.status().is_success(), "{}", queued.text());
    assert_eq!(used(&app, "g.tgt").await, 2);
    // Approved: the same once an admin approves it.
    let pending = act(&app, &raw, "probes", "link_approved", &[article.id]).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_ok();
    assert_eq!(used(&app, "g.tgt").await, 4);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m43_invoice_product").await, 2);
}

/// An app on a scratch database of its own whose pool holds `connections` on PostgreSQL and MySQL.
async fn pooled(panel: BackroomPanel, connections: u32) -> (common::scratch::Scratch, Application) {
    let scratch = common::scratch();
    let server = common::driver() != laravel::db::Driver::Sqlite;
    let app = common::configure_on(panel, scratch.url())
        .with_config(move |config, _| {
            if server {
                let database = config.section_mut::<laravel::config::database::Database>();
                for connection in database.connections.values_mut() {
                    connection.max_connections = connections;
                }
            }
        })
        .create();
    app.command("migrate").await.assert_successful();
    (scratch, app)
}

#[laravel::test]
async fn on_a_one_connection_pool_a_stale_transaction_never_writes_with_a_token_tripped_or_deleted_since() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: nothing commits beside the open transaction"
    );
    let (scratch, app) = pooled(probing(None), 1).await;
    let article = common::article(&app, "kept", "draft").await;
    let postgres = common::driver() == laravel::db::Driver::Postgres;
    for name in ["deleted", "tripped"] {
        let (id, acting) = minted(&app, if name == "deleted" { "deleted" } else { "tripped" }).await;
        let statement = match name {
            "deleted" => format!("DELETE FROM backroom_tokens WHERE id = '{id}'"),
            _ => trip_sql(&id),
        };
        let (url, key) = (scratch.url().to_owned(), article.id.to_string());
        let refused = app
            .scope(async move || {
                let slot: Arc<Mutex<Option<backroom::Result<()>>>> = Arc::default();
                let filled = Arc::clone(&slot);
                let _ = laravel::db::transaction(async move |_| {
                    if postgres {
                        sql_here("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ".to_owned())
                            .await
                            .map_err(BackroomError::into_laravel)?;
                    }
                    // The snapshot is taken; then the token changes on a connection of its own.
                    laravel::db::table("backroom_tokens").count().await?;
                    common::scratch::connect(&url)
                        .query(laravel::db::AssertSqlSafe(statement.clone()))
                        .unprepared()
                        .await?;
                    let written = Box::pin(acting.resource("articles").update(&key, json!({ "title": "stale" })))
                        .await
                        .map(drop);
                    *filled.lock().unwrap() = Some(written);
                    Err::<(), _>(laravel::Error::msg("roll back"))
                })
                .await;
                Ok::<_, BackroomError>(slot.lock().unwrap().take().expect("ran"))
            })
            .await
            .expect("ran");
        if postgres {
            // `REPEATABLE READ` refuses to read a row changed since its snapshot with a lock.
            assert!(refused.is_err(), "{name}: {refused:?}");
        } else if name == "deleted" {
            assert!(matches!(refused, Err(BackroomError::Unauthenticated)), "{refused:?}");
        } else {
            assert!(matches!(refused, Err(BackroomError::Forbidden(_))), "{refused:?}");
        }
    }
    assert_eq!(title(&app, article.id).await, "kept");
    scratch.drop(app).await;
}

#[laravel::test]
async fn concurrent_actions_on_a_two_connection_pool_write_without_a_third() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the two action transactions can't both be open"
    );
    meet_on_two_connections("agent:meeter", ActorKind::Agent, "admin").await;
}

#[laravel::test]
async fn a_persons_concurrent_actions_on_a_two_connection_pool_write_without_a_third() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the two action transactions can't both be open"
    );
    // A person's token: the guardrails never count it, and its writes still check its trip.
    meet_on_two_connections("user:meeter", ActorKind::Human, "admin").await;
}

#[laravel::test]
async fn a_services_concurrent_actions_on_a_two_connection_pool_write_without_a_third() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the two action transactions can't both be open"
    );
    // A service's token on a panel without guardrails, which counts no service.
    meet_on_two_connections("service:meeter", ActorKind::Service, "moderator").await;
}

/// Two `meet` actions by one token of `kind`, on a panel without guardrails whose pool has two
/// connections: each holds its transaction until both are inside, then writes. Neither needs a
/// third connection to check the token's trip, so both finish.
async fn meet_on_two_connections(actor_id: &str, kind: ActorKind, role: &str) {
    // No guardrails: the trip is checked all the same.
    let (scratch, app) = pooled(probing(None), 2).await;
    let raw = common::token(&app, actor_id, kind, &[role]).await;
    let one = common::article(&app, "one", "draft").await;
    let two = common::article(&app, "two", "draft").await;
    let (ones, twos) = ([one.id], [two.id]);
    let (first, second) = tokio::join!(
        act(&app, &raw, "probes", "meet", &ones),
        act(&app, &raw, "probes", "meet", &twos),
    );
    assert_eq!(first.status(), 200, "{}", first.text());
    assert_eq!(second.status(), 200, "{}", second.text());
    assert_eq!(title(&app, one.id).await, "met");
    assert_eq!(title(&app, two.id).await, "met");
    scratch.drop(app).await;
}

// --- A token only its own transaction sees ------------------------------------------------------

#[laravel::test]
async fn a_token_minted_in_an_open_transaction_trips_there_and_stays_tripped() {
    let app = booted(probing(None)).await;
    let article = common::article(&app, "young", "draft").await;
    let key = article.id.to_string();
    let outcomes = app
        .scope(async move || {
            let slot: Arc<Mutex<Vec<backroom::Result<()>>>> = Arc::default();
            let filled = Arc::clone(&slot);
            laravel::db::transaction(async move |_| {
                let minted = backroom::panel()
                    .await?
                    .mint(common::admin_agent("young").await)
                    .await?;
                let acting = minted.acting;
                for _ in 0..2 {
                    let spent = Box::pin(
                        acting
                            .resource("probes")
                            .run("trips1", ActionRequest::targets([key.clone()])),
                    )
                    .await
                    .map(drop);
                    filled.lock().unwrap().push(spent);
                }
                let written = Box::pin(acting.resource("articles").update(&key, json!({ "title": "after" })))
                    .await
                    .map(drop);
                filled.lock().unwrap().push(written);
                // Commits.
                Ok::<(), laravel::Error>(())
            })
            .await?;
            Ok::<_, laravel::Error>(std::mem::take(&mut *slot.lock().unwrap()))
        })
        .await
        .expect("committed");
    assert!(outcomes[0].is_ok(), "{outcomes:?}");
    assert!(
        matches!(outcomes[1], Err(BackroomError::BudgetExceeded { .. })),
        "{outcomes:?}"
    );
    assert!(matches!(outcomes[2], Err(BackroomError::Forbidden(_))), "{outcomes:?}");
    assert_eq!(title(&app, article.id).await, "young");
    let id = app
        .scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq(common::admin_agent_id("agent:young", &["admin"])))
                .value::<String>("id")
                .await
        })
        .await
        .expect("read")
        .expect("a token");
    assert_eq!(tripped_mode(&app, &id).await.as_deref(), Some("read_only"));
    assert_eq!(events(&app, "guardrail.tripped").await, 1);
}

// --- The trip's notice ----------------------------------------------------------------------------

#[laravel::test]
async fn a_long_trace_loses_no_trip_notice() {
    let app = booted(probing(Some(|g| g.mutations_per_hour(1)))).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(
                    Token::delegated(ada.id, "helper")
                        .roles(["admin"])
                        .mode(AccessMode::Standard),
                )
                .await
        })
        .await
        .expect("minted");
    let id = minted.record.id.clone();
    let acting = Arc::new(minted.acting.trace("t".repeat(65)));
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let article = common::article(&app, "told", "draft").await;
    for round in 0..2 {
        let acting = Arc::clone(&acting);
        let key = article.id.to_string();
        app.scope(async move || {
            Box::pin(acting.resource("articles").update(&key, json!({ "title": "one" }))).await?;
            let spent = Box::pin(acting.resource("articles").update(&key, json!({ "title": "two" }))).await;
            assert!(matches!(spent, Err(BackroomError::BudgetExceeded { .. })), "{spent:?}");
            Ok::<_, BackroomError>(())
        })
        .await
        .expect("tripped");
        if round == 0 {
            app.post(format!("{API}/tokens/{id}/clear-trip"))
                .token(&admin)
                .json(json!({}))
                .await
                .assert_ok();
        }
    }
    assert_eq!(events(&app, "guardrail.tripped").await, 2);
    assert_eq!(events(&app, "guardrail.notice_failed").await, 0);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        2
    );
}
