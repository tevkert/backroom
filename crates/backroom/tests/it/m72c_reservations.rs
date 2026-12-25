//! What one call's charge is and where it goes: the charge its seam makes, the rows its locked
//! write plans (inline children, links, renumbered neighbours), a charge that stands whatever the
//! call became, the trip read fresh at admission, and the trip's side effects that commit with it.
//!
//! A charge commits beside the request, so every test here runs on its own scratch database.

use std::sync::{Arc, Mutex, OnceLock};

use crate::common::{self, Article, PublishInput};
use crate::{m43_fixtures as m43, m44_fixtures as m44};
use backroom::prelude::*;
use backroom::reorder::Place;
use backroom::{ActionBudget, ActionOutcome, ActionRequest, Guardrails};
use laravel::model::{BelongsToMany, model};
use laravel::testing::{TestResponse, prelude::*};

const API: &str = "/api/admin/v2";
pub(crate) const MODULE: &str = module_path!();

/// The invoices again, with their products as a link agents may change.
#[model(table = "m43_invoices")]
#[derive(Admin)]
pub struct Bundle {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(
        table = "m43_invoice_product",
        foreign_join_key = "invoice_id",
        related_join_key = "product_id"
    )]
    pub products: BelongsToMany<Part>,
}

/// The products the bundles link to.
#[model(table = "m43_products")]
#[derive(Admin)]
pub struct Part {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Part {
    fn fields(f: &mut Fields<Self>) {
        f.field(Part::id);
        f.field(Part::name);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Part::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for Bundle {
    fn fields(f: &mut Fields<Self>) {
        f.field(Bundle::id);
        f.field(Bundle::title);
        f.many(Bundle::products).label("Products");
    }

    fn options(o: &mut Options<Self>) {
        o.title(Bundle::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The in-process handle `outer` calls `inner` through: the same token as the request.
static SELF: OnceLock<Acting> = OnceLock::new();
/// The in-process handle `lend` writes through: another agent's token.
static OTHER: OnceLock<Acting> = OnceLock::new();

/// The articles again, with the actions whose bodies call back into the kernel or fail late.
pub struct Nested {
    store: ModelStore<Article>,
}

impl Resource for Nested {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "nested"
    }
    fn label(&self) -> &'static str {
        "Nested"
    }
    fn plural_label(&self) -> &'static str {
        "Nested"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![
            erase_action(Body("inner", Some(ActionBudget::per_hour(1)), Run::Nothing)),
            erase_action(Body("outer", None, Run::InnerTwice)),
            erase_action(Body("lend", None, Run::Lend)),
            erase_action(Body("slow", Some(ActionBudget::per_hour(5)), Run::SlowRefusal)),
            erase_action(Drafts),
        ]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

#[derive(Clone, Copy)]
enum Run {
    /// Touches nothing.
    Nothing,
    /// Calls `inner` twice through [`SELF`].
    InnerTwice,
    /// Renames the first target through [`OTHER`].
    Lend,
    /// Waits a second and a half, then refuses.
    SlowRefusal,
}

pub struct Body(&'static str, Option<ActionBudget>, Run);

impl Action for Body {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        self.0
    }
    fn description(&self) -> &'static str {
        "A test body."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn budget(&self) -> Option<ActionBudget> {
        self.1
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        let run = self.2;
        Box::pin(async move {
            match run {
                Run::Nothing => {}
                Run::InnerTwice => {
                    let acting = SELF.get().expect("the handle");
                    for _ in 0..2 {
                        Box::pin(
                            acting
                                .resource("nested")
                                .run("inner", ActionRequest::targets(ids.clone())),
                        )
                        .await?;
                    }
                }
                Run::Lend => {
                    let acting = OTHER.get().expect("the handle");
                    Box::pin(acting.resource("articles").update(&ids[0], json!({ "title": "lent" }))).await?;
                }
                Run::SlowRefusal => {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    return Err(BackroomError::forbidden());
                }
            }
            Ok(ActionResponse::updated(ids.len() as u64, ids.len() as u64))
        })
    }
}

/// Runs on the drafts among its targets, and skips and reports the others.
pub struct Drafts;

impl Action for Drafts {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        "drafts"
    }
    fn label(&self) -> &'static str {
        "drafts"
    }
    fn description(&self) -> &'static str {
        "Touches the drafts."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn on_refusal(&self) -> backroom::action::OnRefusal {
        backroom::action::OnRefusal::SkipAndReport
    }
    fn can_run_columns(&self) -> &'static [&'static str] {
        &["status"]
    }
    fn can_run(&self, _ctx: &AdminContext, row: &backroom::Row) -> Option<backroom::action::Refusal> {
        (row.get("status").and_then(Value::as_str) != Some("draft")).then(backroom::action::Refusal::unavailable)
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::updated(ids.len() as u64, ids.len() as u64)) })
    }
}

fn panel(configure: impl FnOnce(Guardrails) -> Guardrails) -> BackroomPanel {
    common::panel()
        .guardrails(configure)
        .discover(m43::MODULE)
        .discover(m44::MODULE)
        .resource(Nested {
            store: ModelStore::read_only(common::article_fields()),
        })
}

/// The bundles and their parts, on their own: the invoices write the same pivot.
fn linked(configure: impl FnOnce(Guardrails) -> Guardrails) -> BackroomPanel {
    common::panel().guardrails(configure).discover(MODULE)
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

async fn token_id(app: &Application, actor_id: &str) -> String {
    let actor_id = common::admin_agent_id(actor_id, &["admin"]);
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("actor_id").eq(actor_id))
            .value::<String>("id")
            .await
    })
    .await
    .expect("query")
    .expect("a token")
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

/// The total of every window of budget `name` (`g.mut`, `g.tgt`, or an action's `a:` bucket when
/// `name` is `a:`).
async fn used(app: &Application, name: &str) -> i64 {
    let filter = if name == "a:" {
        "name LIKE 'a:%'".to_owned()
    } else {
        format!("name = '{name}'")
    };
    common::count_sql(
        app,
        format!("SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE {filter}"),
    )
    .await
}

async fn rows(app: &Application, condition: &str) -> i64 {
    common::count_sql(app, format!("SELECT COUNT(*) FROM backroom_quotas WHERE {condition}")).await
}

async fn events(app: &Application, event: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}'"),
    )
    .await
}

async fn act(app: &Application, token: &str, slug: &str, action: &str, ids: &[i64], key: Option<&str>) -> TestResponse {
    let mut body = json!({ "target_ids": ids.iter().map(ToString::to_string).collect::<Vec<_>>(), "input": {} });
    if let Some(key) = key {
        body["idempotency_key"] = json!(key);
    }
    app.post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

/// `PATCH` bundle `id` with `body`: the status and the reply.
async fn bundle(app: &Application, token: &str, id: i64, body: Value) -> (u16, Value) {
    let response = app
        .patch(format!("{API}/resources/bundles/records/{id}"))
        .token(token)
        .json(&body)
        .await;
    (response.status().as_u16(), response.json())
}

fn row(value: Value) -> backroom::Row {
    value.as_object().cloned().expect("an object")
}

// --- Cost from the locked plan --------------------------------------------------------------

#[laravel::test]
async fn inline_rows_are_charged_from_the_plan_deletes_of_omitted_rows_included() {
    let app = booted(panel(|g| g.targets_per_hour(6))).await;
    let token = agent(&app, "liner").await;
    let (invoice, lines) = m43::invoice(
        &app,
        "three",
        &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2)), ("c", 1, 1, Some(3))],
    )
    .await;
    let version = m43::lines_version(&app, &token, invoice).await;
    // Keeps the first line as it is and leaves the other two out: the record and two deletes.
    let (status, reply) = m43::patch(
        &app,
        &token,
        invoice,
        json!({ "lines": m43::set(json!([{ "id": lines[0] }]), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(m43::stored(&app, invoice).await.len(), 1);
    assert_eq!(used(&app, "g.tgt").await, 3);

    // A create with two lines: the record and both rows.
    let (status, reply) = m43::create(
        &app,
        &token,
        json!({ "title": "new", "lines": m43::set(json!([{ "sku": "x", "quantity": 1, "unit_cents": 1 }, { "sku": "y", "quantity": 1, "unit_cents": 1 }]), None) }),
    )
    .await;
    assert_eq!(status, 201, "{reply}");
    assert_eq!(used(&app, "g.tgt").await, 6);

    // The budget is spent: a write whose plan deletes a row is refused before it deletes it.
    let (other, others) = m43::invoice(&app, "two", &[("d", 1, 1, Some(1)), ("e", 1, 1, Some(2))]).await;
    let version = m43::lines_version(&app, &token, other).await;
    let (status, reply) = m43::patch(
        &app,
        &token,
        other,
        json!({ "lines": m43::set(json!([{ "id": others[0] }]), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 429, "{reply}");
    assert_eq!(m43::stored(&app, other).await.len(), 2, "nothing deleted");
    assert_eq!(used(&app, "g.tgt").await, 6, "nothing charged");
}

#[laravel::test]
async fn links_are_charged_both_ways_through_fields_and_built_ins() {
    let app = booted(linked(|g| g.targets_per_hour(100))).await;
    let token = agent(&app, "linker").await;
    let (invoice, _) = m43::invoice(&app, "linked", &[]).await;
    let products = m43::products(&app, &["p1", "p2", "p3"]).await;
    // A field delta adding two links: the record and both links.
    let (status, reply) = bundle(
        &app,
        &token,
        invoice,
        json!({ "products": { "add": [products[0], products[1]] } }),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(used(&app, "g.tgt").await, 3);
    // Removing one counts too.
    let (status, reply) = bundle(
        &app,
        &token,
        invoice,
        json!({ "products": { "remove": [products[0]] } }),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(used(&app, "g.tgt").await, 5);
    // The built-ins: the parent and each link, attached or detached.
    let attach = app
        .post(format!("{API}/resources/bundles/actions/@attach.products"))
        .token(&token)
        .json(json!({ "target_ids": [invoice.to_string()], "input": { "ids": [products[2]] } }))
        .await;
    assert_eq!(attach.status(), 200, "{}", attach.text());
    assert_eq!(used(&app, "g.tgt").await, 7);
    let detach = app
        .post(format!("{API}/resources/bundles/actions/@detach.products"))
        .token(&token)
        .json(json!({ "target_ids": [invoice.to_string()], "input": { "ids": [products[1], products[2]] } }))
        .await;
    assert_eq!(detach.status(), 200, "{}", detach.text());
    assert_eq!(used(&app, "g.tgt").await, 10);
    // Detaching what isn't linked changes nothing; the call is still charged its parent (a charge
    // is never taken back), its plan nothing more.
    let again = app
        .post(format!("{API}/resources/bundles/actions/@detach.products"))
        .token(&token)
        .json(json!({ "target_ids": [invoice.to_string()], "input": { "ids": [products[1]] } }))
        .await;
    assert_eq!(again.status(), 200, "{}", again.text());
    assert_eq!(used(&app, "g.tgt").await, 11);
}

#[laravel::test]
async fn a_move_is_admitted_whole_and_a_move_that_changes_nothing_is_free() {
    let app = booted(panel(|g| g.targets_per_hour(2))).await;
    let token = agent(&app, "mover").await;
    // A dense partition: moving the last chapter to the second place renumbers its neighbours.
    let (book, ids) = m44::book(&app, "dense", &[("one", 1), ("two", 2), ("three", 3), ("four", 4)]).await;
    let (status, reply) = m44::after(&app, &token, ids[3], Some(ids[0])).await;
    assert!(status == 422 || status == 429, "{status}: {reply}");
    assert_eq!(
        m44::titles(&app, book).await,
        ["one", "two", "three", "four"],
        "nothing moved"
    );
    assert!(used(&app, "g.tgt").await <= 2, "never past the budget");

    // Room to move: a spaced partition moves one row.
    let (spaced, spread) = m44::book(&app, "spaced", &[("a", 1000), ("b", 2000), ("c", 3000)]).await;
    let (status, reply) = m44::after(&app, &token, spread[2], Some(spread[0])).await;
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = m44::after(&app, &token, spread[0], Some(spread[2])).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(used(&app, "g.tgt").await, 2);
    assert_eq!(m44::titles(&app, spaced).await, ["c", "a", "b"]);
    // Spent; a move to where the row already is still answers, and costs nothing.
    let (status, reply) = m44::after(&app, &token, spread[0], Some(spread[2])).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(used(&app, "g.tgt").await, 2);
    assert_eq!(m44::titles(&app, spaced).await, ["c", "a", "b"]);
}

#[laravel::test]
async fn a_direct_run_is_charged_the_targets_it_was_asked_for() {
    let app = booted(panel(|g| g.targets_per_hour(10))).await;
    let token = agent(&app, "skipper").await;
    let mut ids = Vec::new();
    for (title, status) in [("a", "draft"), ("b", "published"), ("c", "draft")] {
        ids.push(common::article(&app, title, status).await.id);
    }
    // One target is skipped under the lock, after the call was admitted: the call is still
    // charged the three it asked for.
    let ran = act(&app, &token, "nested", "drafts", &ids, None).await;
    assert_eq!(ran.status(), 200, "{}", ran.text());
    assert_eq!(
        ran.json()["outcomes"]["rejected"].as_array().map(Vec::len),
        Some(1),
        "{}",
        ran.text()
    );
    assert_eq!(used(&app, "g.tgt").await, 3);
}

// --- One reservation identity ---------------------------------------------------------------

#[laravel::test]
async fn direct_deletes_under_one_key_are_each_charged() {
    let app = booted(panel(|g| g.mutations_per_hour(10))).await;
    let token = agent(&app, "deleter").await;
    for title in ["a", "b"] {
        let article = common::article(&app, title, "draft").await;
        let deleted = app
            .delete(format!("{API}/resources/articles/records/{}", article.id))
            .token(&token)
            .header("idempotency-key", "same")
            .await;
        assert_eq!(deleted.status(), 204, "{}", deleted.text());
    }
    assert_eq!(used(&app, "g.mut").await, 2);
    assert_eq!(
        rows(&app, "name LIKE 'g.key:%'").await,
        0,
        "a direct delete claims nothing"
    );
}

#[laravel::test]
async fn a_keyed_call_that_failed_keeps_its_charge_and_its_claim() {
    let app = booted(panel(|g| g.mutations_per_hour(10))).await;
    let token = agent(&app, "keyed").await;
    let missing = act(&app, &token, "articles", "touch", &[999_999], Some("k")).await;
    assert_eq!(missing.status(), 404, "{}", missing.text());
    assert_eq!(used(&app, "g.mut").await, 1, "a charge is never taken back");
    assert_eq!(rows(&app, "name LIKE 'g.key:%'").await, 1);
    // The same call again runs under the charge that stands.
    let again = act(&app, &token, "articles", "touch", &[999_999], Some("k")).await;
    assert_eq!(again.status(), 404, "{}", again.text());
    assert_eq!(used(&app, "g.mut").await, 1);
    // The same key with another body is another call.
    let article = common::article(&app, "there", "draft").await;
    act(&app, &token, "articles", "touch", &[article.id], Some("k"))
        .await
        .assert_ok();
    assert_eq!(used(&app, "g.mut").await, 2, "the other call is charged");
}

#[laravel::test]
async fn concurrent_calls_under_one_key_share_a_charge_only_with_the_same_body() {
    let app = booted(panel(|g| g.targets_per_hour(100))).await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("racer").await).await)
        .await
        .expect("minted");
    let acting = Arc::new(minted.acting);
    let mut ids = Vec::new();
    for title in ["a", "b", "c"] {
        ids.push(common::article(&app, title, "draft").await.id.to_string());
    }
    // The same key with a bigger body, run while the first call waits to claim it: charged as
    // itself, not under the first call's smaller charge.
    let (first, second) = (Arc::clone(&acting), Arc::clone(&acting));
    let (one, all) = (ids[..1].to_vec(), ids.clone());
    let slot: Arc<Mutex<Option<backroom::Result<ActionOutcome>>>> = Arc::default();
    let filled = Arc::clone(&slot);
    app.scope(async move || {
        let outcome = backroom::testing::before_claim(
            // On its own task, as a concurrent request is: not inside the first call's work.
            move || async move {
                let outcome = laravel::task::spawn(async move {
                    Box::pin(
                        second
                            .resource("articles")
                            .run("touch", ActionRequest::targets(all).idempotency_key("k")),
                    )
                    .await
                })
                .await
                .expect("joined");
                *filled.lock().unwrap() = Some(outcome);
            },
            Box::pin(
                first
                    .resource("articles")
                    .run("touch", ActionRequest::targets(one).idempotency_key("k")),
            ),
        )
        .await;
        // The bigger body claimed the key first: this one is told the key is taken.
        assert!(matches!(outcome, Err(BackroomError::Conflict(_))), "{outcome:?}");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("raced");
    let second = slot.lock().unwrap().take().expect("the second call ran");
    assert!(second.is_ok(), "{second:?}");
    assert_eq!(used(&app, "g.tgt").await, 4, "1 for the first body, 3 for the second");

    // The same key and body, concurrently: charged once.
    let (first, second) = (Arc::clone(&acting), Arc::clone(&acting));
    let (one, same) = (ids[..1].to_vec(), ids[..1].to_vec());
    app.scope(async move || {
        let outcome = backroom::testing::before_claim(
            move || async move {
                let _ = laravel::task::spawn(async move {
                    Box::pin(
                        second
                            .resource("articles")
                            .run("touch", ActionRequest::targets(same).idempotency_key("twin")),
                    )
                    .await
                })
                .await;
            },
            Box::pin(
                first
                    .resource("articles")
                    .run("touch", ActionRequest::targets(one).idempotency_key("twin")),
            ),
        )
        .await;
        let _ = outcome;
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("raced");
    assert_eq!(used(&app, "g.tgt").await, 5);
}

#[laravel::test]
async fn a_nested_action_spends_its_own_throttle_and_another_principal_pays_its_own_way() {
    let app = booted(panel(|g| g.mutations_per_hour(10))).await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("nester").await).await)
        .await
        .expect("minted");
    let raw = minted.secret.expose().to_owned();
    assert!(SELF.set(minted.acting).is_ok(), "one handle per test binary");
    let lender = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("lender").await).await)
        .await
        .expect("minted");
    let lender_id = lender.record.id.clone();
    assert!(OTHER.set(lender.acting).is_ok(), "one handle per test binary");
    let article = common::article(&app, "nested", "draft").await;

    // `inner` allows one call an hour: the second, inside `outer`, is refused, and `outer` with it.
    let refused = act(&app, &raw, "nested", "outer", &[article.id], None).await;
    assert_eq!(refused.status(), 429, "{}", refused.text());
    assert_eq!(refused.json()["error"]["budget"], "action:nested.inner");
    // The outer call's own panel budgets were charged once, never again inside it.
    assert_eq!(
        rows(&app, "name = 'g.mut' AND actor_kind = 'token' AND count > 1").await,
        0
    );

    // Another agent's write inside this one's action is charged to that agent.
    act(&app, &raw, "nested", "lend", &[article.id], None).await.assert_ok();
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE actor_id = '{lender_id}' AND name = 'g.mut'"
            ),
        )
        .await,
        1
    );
}

// --- A charge stands ---------------------------------------------------------------------------

#[laravel::test]
async fn a_call_refused_after_its_admission_keeps_its_charge() {
    let app = booted(panel(|g| g.mutations_per_hour(10))).await;
    let token = agent(&app, "slow").await;
    let article = common::article(&app, "slow", "draft").await;
    let refused = act(&app, &token, "nested", "slow", &[article.id], None).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    // The panel budget and the action's own throttle both keep what they were charged.
    assert_eq!(used(&app, "g.mut").await, 1);
    assert_eq!(used(&app, "a:").await, 1);
    assert_eq!(rows(&app, "count < 0").await, 0);
}

// --- The trip, read fresh --------------------------------------------------------------------

#[laravel::test]
async fn a_retained_context_writes_no_wider_than_the_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(100))).await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("retained").await)
                .await
        })
        .await
        .expect("minted");
    let id = minted.record.id.clone();
    let acting = minted.acting;
    let article = common::article(&app, "kept", "draft").await;
    let (_, chapters) = m44::book(&app, "kept", &[("one", 1000), ("two", 2000)]).await;
    let key = article.id.to_string();
    app.scope(async move || {
        let rt = backroom::panel().await?;
        // Resolved before the trip, and kept.
        let ctx = acting.context().await?;
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id.clone()))
            .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "mutations_per_hour" })
            .await?;
        let tripped = |result: &backroom::Result<()>, what: &str| {
            assert!(matches!(result, Err(BackroomError::Forbidden(_))), "{what}: {result:?}");
        };
        use backroom::security::enforce;
        let created = enforce::create(&rt, &ctx, "articles", row(json!({ "title": "new", "status": "draft" })))
            .await
            .map(drop);
        tripped(&created, "create");
        let updated = enforce::update(&rt, &ctx, "articles", &key, row(json!({ "title": "x" })), None)
            .await
            .map(drop);
        tripped(&updated, "update");
        let deleted = enforce::delete(&rt, &ctx, "articles", &key, None).await.map(drop);
        tripped(&deleted, "delete");
        let moved = enforce::reorder(
            &rt,
            &ctx,
            "chapters",
            &chapters[1].to_string(),
            Place::After(None),
            None,
        )
        .await
        .map(drop);
        tripped(&moved, "reorder");
        let ran =
            backroom::approvals::run_action(&rt, &ctx, "articles", "touch", ActionRequest::targets([key.clone()]))
                .await
                .map(drop);
        tripped(&ran, "action");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("retained");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM articles WHERE title IN ('new', 'x')").await,
        0
    );
}

#[laravel::test]
async fn a_write_inside_an_open_transaction_sees_a_trip_committed_after_it_began() {
    crate::skip_on!(
        Sqlite,
        "SQLite has one writer: the trip can't commit beside the open transaction"
    );
    let app = booted(panel(|g| g.mutations_per_hour(100))).await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("snapshot").await)
                .await
        })
        .await
        .expect("minted");
    let id = minted.record.id.clone();
    let acting = minted.acting;
    let article = common::article(&app, "snap", "draft").await;
    let key = article.id.to_string();
    let refused = app
        .scope(async move || {
            let slot: Arc<Mutex<Option<backroom::Result<backroom::security::enforce::Written>>>> = Arc::default();
            let filled = Arc::clone(&slot);
            let _ = laravel::db::transaction(async move |_| {
                // The snapshot starts here, before the trip.
                laravel::db::table("backroom_tokens").count().await?;
                let id = id.clone();
                laravel::db::default_connection()?
                    .outside_transaction()
                    .transaction(async move |_: &mut laravel::db::Transaction<'_>| {
                        laravel::db::table("backroom_tokens")
                            .filter(laravel::db::col("id").eq(id.clone()))
                            .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "mutations_per_hour" })
                            .await
                    })
                    .await?;
                let written = Box::pin(acting.resource("articles").update(&key, json!({ "title": "stale" }))).await;
                *filled.lock().unwrap() = Some(written);
                Err::<(), _>(laravel::Error::msg("roll back"))
            })
            .await;
            let written = slot.lock().unwrap().take().expect("ran");
            Ok::<_, BackroomError>(written.err())
        })
        .await
        .expect("ran");
    assert!(matches!(refused, Some(BackroomError::Forbidden(_))), "{refused:?}");
}

/// The first write's outcome and the one after the trip.
type Outcomes = (backroom::Result<()>, backroom::Result<()>);

/// An app's own transaction (its tests', or a request that mints a token and acts with it): the
/// token no other connection can see yet still writes, and its trip is still read.
#[laravel::test]
async fn a_token_minted_inside_an_open_transaction_writes_in_it() {
    let app = booted(panel(|g| g.mutations_per_hour(100))).await;
    let article = common::article(&app, "fresh", "draft").await;
    let key = article.id.to_string();
    let outcome = app
        .scope(async move || {
            let slot: Arc<Mutex<Option<Outcomes>>> = Arc::default();
            let filled = Arc::clone(&slot);
            let _ = laravel::db::transaction(async move |_| {
                let minted = backroom::panel()
                    .await?
                    .mint(common::admin_agent("uncommitted").await)
                    .await?;
                let acting = minted.acting;
                let written = Box::pin(acting.resource("articles").update(&key, json!({ "title": "inside" })))
                    .await
                    .map(drop);
                laravel::db::table("backroom_tokens")
                    .filter(laravel::db::col("id").eq(minted.record.id.clone()))
                    .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "mutations_per_hour" })
                    .await?;
                let tripped = Box::pin(acting.resource("articles").update(&key, json!({ "title": "after" })))
                    .await
                    .map(drop);
                *filled.lock().unwrap() = Some((written, tripped));
                Err::<(), _>(laravel::Error::msg("roll back"))
            })
            .await;
            Ok::<_, BackroomError>(slot.lock().unwrap().take().expect("ran"))
        })
        .await
        .expect("ran");
    let (written, tripped) = outcome;
    assert!(written.is_ok(), "{written:?}");
    assert!(matches!(tripped, Err(BackroomError::Forbidden(_))), "{tripped:?}");
}

// --- The trip's own commit ------------------------------------------------------------------

#[laravel::test]
async fn a_trip_and_its_records_outlive_the_callers_rollback() {
    crate::skip_on!(
        Sqlite,
        "on SQLite a charge joins the caller's transaction, and rolls back with it"
    );
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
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
    let acting = minted.acting;
    let article = common::article(&app, "rolled", "draft").await;
    let key = article.id.to_string();
    app.scope(async move || {
        let _ = laravel::db::transaction(async move |_| {
            Box::pin(acting.resource("articles").update(&key, json!({ "title": "one" }))).await?;
            let spent = Box::pin(acting.resource("articles").update(&key, json!({ "title": "two" }))).await;
            assert!(matches!(spent, Err(BackroomError::BudgetExceeded { .. })), "{spent:?}");
            Err::<(), _>(laravel::Error::msg("roll back"))
        })
        .await;
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("ran");
    assert_eq!(events(&app, "guardrail.exceeded").await, 1);
    assert_eq!(events(&app, "guardrail.tripped").await, 1);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        1
    );
    assert_eq!(
        common::count_sql(
            &app,
            format!("SELECT COUNT(*) FROM backroom_tokens WHERE id = '{id}' AND tripped_mode = 'read_only'")
        )
        .await,
        1
    );
}

#[laravel::test]
async fn each_trip_is_told_once_even_from_one_trace() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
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
    let acting = Arc::new(minted.acting.trace("one-trace"));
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
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        2
    );
}

// --- Clearing ----------------------------------------------------------------------------------

#[laravel::test]
async fn a_stale_clear_never_erases_a_newer_trip() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let token = agent(&app, "retripped").await;
    let id = token_id(&app, "agent:retripped").await;
    sql(
        &app,
        format!("UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', tripped_trace = 'first' WHERE id = '{id}'"),
    )
    .await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // While the clear holds the trip it read, the token is cleared and tripped again.
    let retrip = id.clone();
    let stale = backroom::testing::before_trip_clear(
        move || async move {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("id").eq(retrip))
                .update(laravel::db::values! { tripped_mode: "read_only", tripped_reason: "denied_burst", tripped_trace: "second" })
                .await
                .expect("tripped again");
        },
        app.post(format!("{API}/tokens/{id}/clear-trip"))
            .token(&admin)
            .json(json!({}))
            .into_future(),
    )
    .await;
    assert_eq!(stale.status(), 409, "{}", stale.text());
    assert_eq!(
        stale.json()["error"]["key"],
        "refusal.guardrail_trip_changed",
        "{}",
        stale.text()
    );
    let state = app.get(format!("{API}/guardrails")).token(&token).await;
    assert_eq!(
        state.json()["data"]["tripped"]["reason"],
        "denied_burst",
        "{}",
        state.text()
    );
    assert_eq!(events(&app, "guardrail.cleared").await, 0);
}

#[laravel::test]
async fn an_inactive_tokens_trip_cant_be_cleared() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    for (name, inactive) in [
        ("revoked", "revoked_at = CURRENT_TIMESTAMP"),
        ("expired", "expires_at = '2000-01-01 00:00:00'"),
    ] {
        agent(&app, name).await;
        let id = token_id(&app, &format!("agent:{name}")).await;
        sql(
            &app,
            format!("UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', {inactive} WHERE id = '{id}'"),
        )
        .await;
        let listed = app.get(format!("{API}/tokens")).token(&admin).await;
        listed.assert_ok();
        let row = listed.json()["data"]
            .as_array()
            .expect("tokens")
            .iter()
            .find(|row| row["id"] == id.as_str())
            .cloned()
            .expect("listed");
        assert_eq!(row["can_clear_trip"], false, "{name}: {row}");
        let cleared = app
            .post(format!("{API}/tokens/{id}/clear-trip"))
            .token(&admin)
            .json(json!({}))
            .await;
        assert_eq!(cleared.status(), 404, "{name}: {}", cleared.text());
        assert_eq!(
            common::count_sql(
                &app,
                format!("SELECT COUNT(*) FROM backroom_tokens WHERE id = '{id}' AND tripped_mode IS NOT NULL")
            )
            .await,
            1,
            "{name}"
        );
    }
}

// --- The route's description ------------------------------------------------------------------

#[laravel::test]
async fn the_clear_trip_route_is_in_the_openapi_document() {
    let app = booted(panel(|g| g.mutations_per_hour(1))).await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let document: Value = serde_json::from_str(run.output()).expect("a document");
    let operation = &document["paths"]["/tokens/{id}/clear-trip"]["post"];
    assert!(operation.is_object(), "{}", document["paths"]);
    assert!(
        operation["parameters"]
            .as_array()
            .is_some_and(|parameters| parameters.iter().any(|p| p["name"] == "id" && p["in"] == "path")),
        "{operation}"
    );
    assert!(
        operation["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]
            .as_str()
            .is_some_and(|reference| reference.ends_with("TokenTripCleared")),
        "{operation}"
    );
}
