//! The shared contracts: `Outcome::Queued`, `ApprovalStatus::Approved`, the queued
//! receipt, `target_query` (refused until an action takes it), `Secret` / `WithheldReveal` /
//! `CallKey`, the new errors' HTTP envelopes, the key ledger as the approvals' replay and claim
//! point, `CheckedTargets` narrowing with `ResourceStore::{get_many, list_keys}`, and the runs
//! migration's upgrade path.

use crate::common;

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::action::{CallKey, Secret, WithheldReveal};
use backroom::approvals::{self, ActionOutcome, ActionRequest, Approval, ApprovalStatus, TargetQuery};
use backroom::audit::Outcome;
use backroom::prelude::*;
use backroom::runs::RunReceipt;
use backroom::security::tokens::{self, MintRequest};
use backroom::{BackroomResult, PanelRuntime};
use laravel::db::Json;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m15_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::id);
        f.field(Item::name);
        f.field(Item::status).filterable(true);
    }

    fn actions() -> Actions<Self> {
        actions![probe, fail_with]
    }
}

/// What each `probe` saw, by actor (tests run concurrently): its targets' lock flag and how many
/// models it loaded.
static PROBED: Mutex<Vec<(String, Option<bool>, usize)>> = Mutex::new(Vec::new());

/// Loads its targets the typed way.
#[backroom::action(mutating, roles("admin"))]
async fn probe(ctx: &AdminContext, items: Targets<Item>) -> backroom::Result<ActionResponse> {
    let locked = backroom::testing::targets_lock(ctx);
    let models = items.models().await?;
    PROBED
        .lock()
        .expect("probe slot")
        .push((ctx.actor.id.clone(), locked, models.len()));
    Ok(ActionResponse::message("Probed."))
}

fn probed_by(actor_id: &str) -> Vec<(Option<bool>, usize)> {
    PROBED
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, ..)| id == actor_id)
        .map(|(_, locked, count)| (*locked, *count))
        .collect()
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct FailInput {
    /// Which error to fail with.
    pub kind: String,
}

/// Fails with the error its input names.
#[backroom::action(mutating, roles("admin"), standalone(Item))]
async fn fail_with(input: FailInput) -> backroom::Result<ActionResponse> {
    Err(match input.kind.as_str() {
        "too_many_runs" => BackroomError::TooManyRuns,
        "rate_limited" => BackroomError::RateLimited,
        "already_ran" => BackroomError::AlreadyRan {
            reveal: Some(WithheldReveal::new(
                "Portal API key",
                "This already ran; its secret was shown once and can't be shown again.",
            )),
            outcome: Some("completed".to_owned()),
        },
        "already_ran_bare" => BackroomError::AlreadyRan {
            reveal: None,
            outcome: None,
        },
        "outcome_unknown" => BackroomError::OutcomeUnknown,
        _ => BackroomError::invalid("Unknown kind."),
    })
}

// --- A custom store whose read lets a concurrent request win the key-ledger claim -----------

/// The competing approval `RacerStore::get` inserts (once), with its request hash.
static WINNER: Mutex<Option<String>> = Mutex::new(None);

struct RacerStore;

impl ResourceStore for RacerStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move {
            let winner = if ctx.actor.id == "agent:racer" {
                WINNER.lock().expect("winner slot").take()
            } else {
                None
            };
            if let Some(hash) = winner {
                // Another copy of the request, committed between this one's replay lookup and
                // its claim.
                let now = laravel::now().timestamp();
                create!(Approval {
                    id: "winner".to_owned(),
                    idempotency_key: "race".to_owned(),
                    request_hash: hash.clone(),
                    resource_slug: "racers".to_owned(),
                    action_name: "go".to_owned(),
                    side_effect: SideEffect::Mutating,
                    target_ids: Json(vec!["1".to_owned()]),
                    target_etag: "e".to_owned(),
                    input: json!({}),
                    diff_preview: None::<Value>,
                    approver_roles: Json(vec!["admin".to_owned()]),
                    status: ApprovalStatus::Pending,
                    requested_by_id: ctx.actor.id.clone(),
                    requested_by_kind: ctx.actor.kind,
                    requested_roles: Json(ctx.actor.roles.clone()),
                    requested_token_id: None::<String>,
                    approved_by_id: None::<String>,
                    decision_reason: None::<String>,
                    result: None::<Value>,
                    expires_at: now + laravel::time::SignedDuration::from_hours(1),
                    decided_at: None::<Timestamp>,
                    created_at: now,
                    panel: "main".to_owned(),
                })
                .await?;
                laravel::db::table("backroom_action_keys")
                    .insert(laravel::db::values! {
                        actor_kind: ctx.actor.kind.as_str(),
                        actor_id: ctx.actor.id.clone(),
                        resource_slug: "racers",
                        action_name: "go",
                        idempotency_key: "race",
                        request_hash: hash,
                        receipt: "approval:winner",
                        created_at: now,
                    })
                    .await?;
            }
            Ok(Some(json!({ "id": id, "name": "racer" })))
        })
    }
}

struct RacerResource;

impl Resource for RacerResource {
    type Store = RacerStore;

    fn slug(&self) -> &'static str {
        "racers"
    }
    fn label(&self) -> &'static str {
        "Racer"
    }
    fn plural_label(&self) -> &'static str {
        "Racers"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("name", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &RacerStore
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![erase_action(Go), erase_action(Flip)]
    }
}

/// Actors for whom `flip` needs an approval (its policy, changed by a test).
static FLIP_GATED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// How many times `flip`'s body ran, per actor.
static FLIPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn gate_flip(actor_id: &str, gated: bool) {
    let mut gates = FLIP_GATED.lock().unwrap();
    gates.retain(|id| id != actor_id);
    if gated {
        gates.push(actor_id.to_owned());
    }
}

fn flips(actor_id: &str) -> usize {
    FLIPS.lock().unwrap().iter().filter(|id| *id == actor_id).count()
}

/// Runs at once, or needs an admin's approval for the actors in `FLIP_GATED`.
struct Flip;

impl Action for Flip {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "flip"
    }
    fn label(&self) -> &'static str {
        "Flip"
    }
    fn description(&self) -> &'static str {
        "Flips."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if FLIP_GATED.lock().unwrap().contains(&ctx.actor.id) {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".into()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            FLIPS.lock().unwrap().push(ctx.actor.id.clone());
            Ok(ActionResponse::message("Flipped."))
        })
    }
}

/// Always needs an admin's approval.
struct Go;

impl Action for Go {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "go"
    }
    fn label(&self) -> &'static str {
        "Go"
    }
    fn description(&self) -> &'static str {
        "Goes."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: vec!["admin".into()],
            ttl_seconds: 3600,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Went.")) })
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m15")
            .admin_roles(["admin"])
            .resource(RacerResource)
            .discover(module_path!()),
    )
    .create()
}

// --- Helpers --------------------------------------------------------------------------------

fn actor(id: &str, kind: ActorKind, roles: &[&str]) -> Actor {
    Actor::new(id, kind).roles(roles.iter().copied())
}

/// A live, token-authenticated actor (deferred requests by bots need one).
async fn with_token(actor_id: &str, kind: ActorKind, roles: &[&str]) -> Actor {
    let request = MintRequest::new(actor_id, kind)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    if kind == ActorKind::Human {
        common::register_token_user(actor_id, roles).await.expect("token user");
    }
    let minted = tokens::mint_trusted("test", request).await.expect("minted");
    tokens::authenticate(
        &laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel"),
        minted.secret.expose(),
    )
    .await
    .expect("authenticated")
}

async fn runtime() -> PanelRuntime {
    laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("runtime")
}

async fn run(actor: Actor, slug: &str, name: &str, request: ActionRequest) -> BackroomResult<ActionOutcome> {
    let rt = runtime().await;
    let ctx = rt.context(actor, Surface::Mcp, "trace-m15");
    approvals::run_action(&rt, &ctx, slug, name, request).await
}

fn publish(ids: &[i64], note: &str, key: &str) -> ActionRequest {
    ActionRequest::targets(ids.iter().map(ToString::to_string))
        .input(json!({ "note": note }))
        .idempotency_key(key)
}

fn approval_id(outcome: &ActionOutcome) -> String {
    match outcome {
        ActionOutcome::PendingApproval(receipt) => receipt.approval_id.clone(),
        other => panic!("expected an approval receipt, got {other:?}"),
    }
}

async fn count(app: &Application, sql: String) -> i64 {
    common::count_sql(app, sql).await
}

async fn items(app: &Application, n: usize) {
    app.scope(async move || {
        let now = laravel::now().timestamp();
        for start in (0..n).step_by(250) {
            let rows: Vec<laravel::db::Values> = (start..n.min(start + 250))
                .map(|i| {
                    laravel::db::values! {
                        id: i64::try_from(i + 1).expect("id"),
                        name: format!("item {}", i + 1),
                        status: if i % 2 == 0 { "a" } else { "b" },
                        created_at: now,
                        updated_at: now,
                    }
                })
                .collect();
            laravel::db::table("m15_items").insert(rows).await?;
        }
        crate::common::sync_ids(&["m15_items"]).await?;
        BackroomResult::Ok(())
    })
    .await
    .expect("items seeded");
}

// --- Shared types ---------------------------------------------------------------------------

#[test]
fn queued_outcome_and_approved_status_have_stored_values() {
    assert_eq!(Outcome::Queued.as_str(), "queued");
    assert_eq!(serde_json::to_value(Outcome::Queued).unwrap(), json!("queued"));
    assert_eq!(ApprovalStatus::Approved.as_str(), "approved");
    assert_eq!(ApprovalStatus::parse("approved"), Some(ApprovalStatus::Approved));
    assert_eq!(
        serde_json::to_value(ApprovalStatus::Approved).unwrap(),
        json!("approved")
    );
}

#[test]
fn a_queued_outcome_serializes_as_its_receipt() {
    let queued_at: Timestamp = "2026-12-04T10:00:00Z".parse().unwrap();
    let outcome = ActionOutcome::Queued(RunReceipt::queued("run-1", queued_at));
    assert_eq!(
        serde_json::to_value(&outcome).unwrap(),
        json!({ "status": "queued", "run_id": "run-1", "queued_at": serde_json::to_value(queued_at).unwrap() })
    );
}

#[test]
fn target_query_defaults_to_none_and_is_left_out() {
    let request: ActionRequest = serde_json::from_value(json!({ "target_ids": ["1"] })).unwrap();
    assert_eq!(request.target_query, None);
    let wire = serde_json::to_value(&request).unwrap();
    assert!(wire.get("target_query").is_none(), "{wire}");

    let request: ActionRequest = serde_json::from_value(json!({
        "target_query": {
            "q": "mug",
            "filters": { "status": { "eq": "paid" }, "recent": 7 },
            "view": "open",
            "inputs": { "since": "2026-01-01" }
        }
    }))
    .unwrap();
    let query = request.target_query.clone().expect("target_query");
    assert_eq!(query.q.as_deref(), Some("mug"));
    assert_eq!(query.view.as_deref(), Some("open"));
    assert_eq!(query.filters["status"], json!({ "eq": "paid" }));
    assert_eq!(query.inputs["since"], json!("2026-01-01"));
    assert_eq!(
        serde_json::to_value(&request).unwrap()["target_query"],
        json!({
            "q": "mug",
            "filters": { "status": { "eq": "paid" }, "recent": 7 },
            "view": "open",
            "inputs": { "since": "2026-01-01" }
        })
    );
    let empty: TargetQuery = serde_json::from_value(json!({})).unwrap();
    assert_eq!(serde_json::to_value(&empty).unwrap(), json!({}));
}

#[test]
fn withheld_reveals_carry_no_value_and_say_withheld() {
    let withheld = WithheldReveal::new("Portal API key", "Shown once.");
    let wire = serde_json::to_value(&withheld).unwrap();
    assert_eq!(
        wire,
        json!({ "label": "Portal API key", "withheld": true, "reason": "Shown once." })
    );
    assert_eq!(serde_json::from_value::<WithheldReveal>(wire).unwrap(), withheld);
    assert!(
        serde_json::from_value::<WithheldReveal>(json!({ "label": "x", "withheld": false, "reason": "y" })).is_err(),
        "a reveal that isn't withheld isn't a WithheldReveal"
    );
}

#[test]
fn secrets_never_print_their_value() {
    let secret = Secret::new("Portal API key", "pk_live_123").note("Paste it into the portal.");
    assert_eq!(format!("{secret:?}"), "Secret(\"Portal API key\", ***)");
    assert_eq!(format!("{secret}"), "Secret(\"Portal API key\", ***)");
    assert_eq!(secret.expose(), "pk_live_123");
    assert_eq!(secret.label(), "Portal API key");
    assert_eq!(secret.note_text(), Some("Paste it into the portal."));
}

#[test]
fn call_keys_hash_the_full_reservation_identity() {
    let key = |panel: &str, slug: &str, action: &str, kind: ActorKind, id: &str, idem: &str| {
        CallKey::new(panel, slug, action, kind, id, idem)
    };
    let base = key("main", "suppliers", "rotate_key", ActorKind::Human, "user:1", "k1");
    let stable = base.stable("rotate-key");
    assert_eq!(stable.len(), 64);
    assert!(stable.chars().all(|ch| ch.is_ascii_hexdigit()));
    assert_eq!(stable, base.stable("rotate-key"), "the same for every attempt");
    let others = [
        key("other", "suppliers", "rotate_key", ActorKind::Human, "user:1", "k1"),
        key("main", "vendors", "rotate_key", ActorKind::Human, "user:1", "k1"),
        key("main", "suppliers", "rotate", ActorKind::Human, "user:1", "k1"),
        key("main", "suppliers", "rotate_key", ActorKind::Agent, "user:1", "k1"),
        key("main", "suppliers", "rotate_key", ActorKind::Human, "user:2", "k1"),
        key("main", "suppliers", "rotate_key", ActorKind::Human, "user:1", "k2"),
    ];
    for other in others {
        assert_ne!(other.stable("rotate-key"), stable, "{other:?}");
    }
    assert_ne!(base.stable("other-purpose"), stable);
    // Fields are delimited: shifting text between them changes the key.
    assert_ne!(
        key("main", "ab", "c", ActorKind::Human, "user:1", "k1").stable("p"),
        key("main", "a", "bc", ActorKind::Human, "user:1", "k1").stable("p")
    );
}

#[test]
fn run_internal_errors_fail_closed() {
    for error in [BackroomError::Cancelled, BackroomError::RunLost] {
        assert_eq!(error.status(), 500, "{error:?}");
        assert_eq!(error.public_message(), "Server error.", "{error:?}");
    }
    assert_eq!(BackroomError::Cancelled.code(), "cancelled");
    assert_eq!(BackroomError::RunLost.code(), "run_lost");
}

// --- The new errors over HTTP ---------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_new_errors_have_their_envelopes(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let cases = [
        (
            "too_many_runs",
            429,
            "too_many_runs",
            "You have too many runs in progress. Wait for one to finish, then try again.",
        ),
        (
            "rate_limited",
            429,
            "rate_limited",
            "Too many requests. Try again later.",
        ),
        (
            "already_ran",
            409,
            "already_ran",
            "This already ran; its secret was shown once and can't be shown again.",
        ),
        (
            "outcome_unknown",
            409,
            "outcome_unknown",
            "This may have taken effect. Check the result before you run it again with a new request.",
        ),
    ];
    for (kind, status, code, message) in cases {
        let response = app
            .post(format!("{API}/resources/items/actions/fail_with"))
            .token(&admin)
            .json(json!({ "input": { "kind": kind } }))
            .await;
        response.assert_status(status);
        let body = response.json();
        assert_eq!(body["error"]["code"], code, "{body}");
        assert_eq!(body["error"]["message"], message, "{body}");
        assert!(body["error"]["trace_id"].is_string(), "{body}");
        if kind == "already_ran" {
            assert_eq!(
                body["reveal"],
                json!({
                    "label": "Portal API key",
                    "withheld": true,
                    "reason": "This already ran; its secret was shown once and can't be shown again."
                })
            );
            assert_eq!(body["outcome"], "completed", "{body}");
        } else {
            assert!(body.get("reveal").is_none(), "{body}");
            assert!(body.get("outcome").is_none(), "{body}");
        }
    }
    let bare = app
        .post(format!("{API}/resources/items/actions/fail_with"))
        .token(&admin)
        .json(json!({ "input": { "kind": "already_ran_bare" } }))
        .await;
    bare.assert_status(409);
    let bare = bare.json();
    assert_eq!(bare["error"]["code"], "already_ran");
    assert_eq!(
        bare["error"]["message"],
        "This request already ran. Send a new idempotency_key to run it again."
    );
    assert!(bare.get("reveal").is_none() && bare.get("outcome").is_none(), "{bare}");
}

// --- target_query ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn target_query_is_refused_until_an_action_takes_it(app: Application) {
    items(&app, 2).await;
    let admin = common::token(&app, "user:7", ActorKind::Human, &["admin"]).await;
    for body in [
        json!({ "target_query": { "filters": { "status": { "eq": "a" } } } }),
        json!({ "target_ids": ["1"], "target_query": { "q": "item" } }),
    ] {
        let response = app
            .post(format!("{API}/resources/items/actions/probe"))
            .token(&admin)
            .json(body)
            .await;
        response.assert_status(422);
        assert!(
            response.json()["error"]["fields"]["target_query"].is_array(),
            "{}",
            response.json()
        );
    }
    assert!(probed_by("user:7").is_empty(), "the body never ran");
}

// --- ApprovalStatus::Approved ---------------------------------------------------------------

#[laravel::test(app = common::create)]
async fn approved_is_a_decided_status(app: Application) {
    let (history, filtered, waiting, refused, kind) = app
        .scope(async || {
            let now = laravel::now().timestamp();
            create!(Approval {
                id: "handed-off".to_owned(),
                idempotency_key: "k".to_owned(),
                request_hash: "h".to_owned(),
                resource_slug: "articles".to_owned(),
                action_name: "publish".to_owned(),
                side_effect: SideEffect::Mutating,
                target_ids: Json(Vec::<String>::new()),
                target_etag: "e".to_owned(),
                input: json!({}),
                diff_preview: None::<Value>,
                approver_roles: Json(vec!["admin".to_owned()]),
                status: ApprovalStatus::Approved,
                requested_by_id: "agent:moderator".to_owned(),
                requested_by_kind: ActorKind::Agent,
                requested_roles: Json(vec!["moderator".to_owned()]),
                requested_token_id: None::<String>,
                approved_by_id: Some("user:1".to_owned()),
                decision_reason: None::<String>,
                result: None::<Value>,
                expires_at: now + laravel::time::SignedDuration::from_hours(1),
                decided_at: Some(now),
                created_at: now,
                panel: "main".to_owned(),
            })
            .await
            .expect("approval");
            let rt = runtime().await;
            let ctx = rt.context(actor("user:9", ActorKind::Human, &["admin"]), Surface::Web, "t");
            let page = |status| {
                let mut inbox_query = approvals::InboxQuery::default();
                inbox_query.status = status;
                inbox_query.page = 1;
                inbox_query.per_page = 25;
                inbox_query
            };
            let history = approvals::inbox(&rt, &ctx, approvals::InboxView::History, page(None))
                .await
                .unwrap();
            let filtered = approvals::inbox(
                &rt,
                &ctx,
                approvals::InboxView::History,
                page(Some(ApprovalStatus::Approved)),
            )
            .await
            .unwrap();
            let waiting = approvals::inbox(&rt, &ctx, approvals::InboxView::Waiting, page(None))
                .await
                .unwrap();
            let refused = approvals::inbox(
                &rt,
                &ctx,
                approvals::InboxView::History,
                page(Some(ApprovalStatus::Pending)),
            )
            .await
            .unwrap_err();
            let kind = approvals::get(&rt, &ctx, "handed-off").await.unwrap().decision_kind;
            (history, filtered, waiting, refused, kind)
        })
        .await;
    assert_eq!(history.data.len(), 1);
    assert_eq!(filtered.data.len(), 1);
    assert!(waiting.data.is_empty());
    assert_eq!(
        refused.fields().unwrap()["status"],
        vec!["History holds executed, approved, rejected, failed, stale, expired, and withdrawn requests.".to_owned()]
    );
    assert_eq!(kind, Some(approvals::DecisionKind::Approved));
}

// --- The key ledger -------------------------------------------------------------------------

#[laravel::test(app = common::create)]
async fn approval_requests_claim_the_key_ledger_and_replay_from_it(app: Application) {
    let draft = common::article(&app, "Draft", "draft").await;
    let (first, again, mismatch) = app
        .scope(async || {
            let agent = with_token("agent:moderator", ActorKind::Agent, &["moderator"]).await;
            let first = approval_id(
                &run(
                    agent.clone(),
                    "articles",
                    "publish",
                    publish(&[draft.id], "ready", "k1"),
                )
                .await
                .unwrap(),
            );
            let again = approval_id(
                &run(
                    agent.clone(),
                    "articles",
                    "publish",
                    publish(&[draft.id], "ready", "k1"),
                )
                .await
                .unwrap(),
            );
            let mismatch = run(agent, "articles", "publish", publish(&[draft.id], "other", "k1"))
                .await
                .unwrap_err();
            (first, again, mismatch)
        })
        .await;
    assert_eq!(first, again);
    assert_eq!(mismatch.status(), 409);
    assert_eq!(
        mismatch.public_message(),
        "This idempotency_key was already used for a different request."
    );
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_approvals".into()).await, 1);
    assert_eq!(
        count(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_action_keys WHERE actor_kind = 'agent' AND actor_id = 'agent:moderator' \
                 AND resource_slug = 'articles' AND action_name = 'publish' AND idempotency_key = 'k1' \
                 AND receipt = 'approval:{first}' AND state IS NULL"
            )
        )
        .await,
        1
    );
    let stored = app
        .scope(async || approvals::find(&first).await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.surface, Some(Surface::Mcp), "the originating surface is stored");
    assert_eq!(stored.trace_id.as_deref(), Some("trace-m15"));
    assert_eq!(stored.run_id, None);
}

#[laravel::test(app = common::create)]
async fn approval_replay_is_per_actor_kind(app: Application) {
    let draft = common::article(&app, "Draft", "draft").await;
    let (agent_id, human_id) = app
        .scope(async || {
            // An agent token carrying a person's id is not that person.
            let agent = with_token("user:42", ActorKind::Agent, &["moderator"]).await;
            let human = with_token("user:42", ActorKind::Human, &["moderator"]).await;
            let agent_id = approval_id(
                &run(agent, "articles", "publish", publish(&[draft.id], "ready", "same"))
                    .await
                    .unwrap(),
            );
            let human_id = approval_id(
                &run(human, "articles", "publish", publish(&[draft.id], "ready", "same"))
                    .await
                    .unwrap(),
            );
            (agent_id, human_id)
        })
        .await;
    assert_ne!(agent_id, human_id);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_action_keys".into()).await, 2);
}

fn flip(key: Option<&str>) -> ActionRequest {
    {
        let mut action_request = ActionRequest::default();
        action_request.target_ids = vec!["1".to_owned()];
        action_request.idempotency_key = key.map(str::to_owned);
        action_request
    }
}

#[laravel::test(app = app)]
async fn a_keyed_direct_run_claims_its_key_and_a_gated_retry_already_ran(app: Application) {
    // The coordinator's case: an immediate keyed run, then the policy turns gated; the retry
    // answers from the ledger, creates no approval, and the body ran once.
    let (first, retry, other) = app
        .scope(async || {
            let agent = with_token("agent:flip-1", ActorKind::Agent, &["moderator"]).await;
            gate_flip("agent:flip-1", false);
            let first = run(agent.clone(), "racers", "flip", flip(Some("k1"))).await;
            gate_flip("agent:flip-1", true);
            let retry = run(agent.clone(), "racers", "flip", flip(Some("k1"))).await;
            let other = run(agent, "racers", "flip", {
                let mut action_request = flip(Some("k1"));
                action_request.target_ids = vec!["2".to_owned()];
                action_request
            })
            .await;
            (first, retry, other)
        })
        .await;
    assert!(matches!(first, Ok(ActionOutcome::Completed { .. })), "{first:?}");
    let retry = retry.unwrap_err();
    assert_eq!(retry.code(), "already_ran", "{retry:?}");
    assert_eq!(retry.status(), 409);
    assert!(
        matches!(&retry, BackroomError::AlreadyRan { reveal: None, outcome: Some(outcome) } if outcome == "completed"),
        "{retry:?}"
    );
    let other = other.unwrap_err();
    assert_eq!(other.status(), 409);
    assert_eq!(
        other.public_message(),
        "This idempotency_key was already used for a different request."
    );
    assert_eq!(flips("agent:flip-1"), 1, "the body ran once");
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_approvals".into()).await, 0);
    // The receipt names the run's `action.executed` audit row.
    // MySQL without `PIPES_AS_CONCAT` (laravel-rust 0.3.0) reads `||` as `OR`.
    let receipt = match common::driver() {
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => "CONCAT('done:', a.id)",
        _ => "'done:' || a.id",
    };
    assert_eq!(
        count(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_action_keys k JOIN backroom_audit_logs a \
                 ON k.receipt = {receipt} \
                 WHERE k.actor_id = 'agent:flip-1' AND k.action_name = 'flip' AND k.idempotency_key = 'k1' \
                 AND k.state IS NULL AND k.finished_at IS NOT NULL \
                 AND a.event = 'action.executed' AND a.outcome = 'ok'"
            )
        )
        .await,
        1
    );
}

/// The ledger guards a key only while it keeps the key's row: once `backroom:prune` has deleted
/// it (claimed more than `--days` ago), the same key and request run again. The deployment guide
/// says so, and this keeps the guide and the behaviour together.
#[laravel::test(app = app)]
async fn a_key_pruned_from_the_ledger_runs_its_request_again(app: Application) {
    let first = app
        .scope(async || {
            let agent = with_token("agent:flip-5", ActorKind::Agent, &["moderator"]).await;
            run(agent, "racers", "flip", flip(Some("k5"))).await
        })
        .await;
    assert!(matches!(first, Ok(ActionOutcome::Completed { .. })), "{first:?}");
    app.scope(async || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(std::time::Duration::from_secs(91 * 24 * 3600))
            .unwrap();
        laravel::db::table("backroom_action_keys")
            .filter(laravel::db::col("idempotency_key").eq("k5"))
            .update(laravel::db::values! { created_at: old })
            .await
            .unwrap();
    })
    .await;
    app.command("backroom:prune").await.assert_successful();
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE idempotency_key = 'k5'".into()
        )
        .await,
        0,
        "the default prune deleted the 91-day-old key"
    );
    let again = app
        .scope(async || {
            let agent = with_token("agent:flip-5", ActorKind::Agent, &["moderator"]).await;
            run(agent, "racers", "flip", flip(Some("k5"))).await
        })
        .await;
    assert!(matches!(again, Ok(ActionOutcome::Completed { .. })), "{again:?}");
    assert_eq!(flips("agent:flip-5"), 2, "the same key ran its request a second time");
}

#[laravel::test(app = app)]
async fn an_unkeyed_direct_run_claims_nothing(app: Application) {
    let outcome = app
        .scope(async || {
            let agent = with_token("agent:flip-2", ActorKind::Agent, &["moderator"]).await;
            run(agent, "racers", "flip", flip(None)).await
        })
        .await;
    assert!(matches!(outcome, Ok(ActionOutcome::Completed { .. })), "{outcome:?}");
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_action_keys".into()).await, 0);
}

#[laravel::test(app = app)]
async fn a_failed_direct_run_frees_its_key(app: Application) {
    // `probe` on a missing record: the claim rolls back with the transaction.
    items(&app, 1).await;
    let admin = common::token(&app, "user:3", ActorKind::Human, &["admin"]).await;
    let missing = app
        .post(format!("{API}/resources/items/actions/probe"))
        .token(&admin)
        .json(json!({ "target_ids": ["9"], "idempotency_key": "k" }))
        .await;
    missing.assert_status(404);
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_action_keys".into()).await, 0);
    app.post(format!("{API}/resources/items/actions/probe"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"], "idempotency_key": "k2" }))
        .await
        .assert_ok();
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_action_keys".into()).await, 1);
    assert_eq!(probed_by("user:3").len(), 1);
}

#[laravel::test(app = app)]
async fn a_gated_request_replays_after_the_policy_turns_immediate(app: Application) {
    let (first, retry) = app
        .scope(async || {
            let agent = with_token("agent:flip-3", ActorKind::Agent, &["moderator"]).await;
            gate_flip("agent:flip-3", true);
            let first = run(agent.clone(), "racers", "flip", flip(Some("k3"))).await.unwrap();
            gate_flip("agent:flip-3", false);
            let retry = run(agent, "racers", "flip", flip(Some("k3"))).await.unwrap();
            (first, retry)
        })
        .await;
    assert_eq!(approval_id(&first), approval_id(&retry));
    assert_eq!(flips("agent:flip-3"), 0, "nothing ran");
}

#[laravel::test(app = app)]
async fn a_reserved_claim_answers_outcome_unknown(app: Application) {
    // A claim committed ahead of its work (a named connection's) and never settled: the retry
    // can't know whether it took effect, so it never runs again.
    let outcome = app
        .scope(async || {
            let agent = with_token("agent:flip-4", ActorKind::Agent, &["moderator"]).await;
            let request = flip(Some("k4"));
            let hash = backroom::schema::canonical::canonical_hash(&json!({
                "resource_slug": "racers",
                "target_ids": request.target_ids,
                "input": request.input,
            }));
            laravel::db::table("backroom_action_keys")
                .insert(laravel::db::values! {
                    actor_kind: "agent",
                    actor_id: "agent:flip-4",
                    resource_slug: "racers",
                    action_name: "flip",
                    idempotency_key: "k4",
                    request_hash: hash,
                    receipt: "done",
                    state: "reserved",
                    created_at: laravel::now().timestamp(),
                })
                .await
                .unwrap();
            run(agent, "racers", "flip", request).await
        })
        .await;
    let error = outcome.unwrap_err();
    assert_eq!(error.code(), "outcome_unknown", "{error:?}");
    assert_eq!(error.status(), 409);
    assert_eq!(flips("agent:flip-4"), 0, "the body never ran");
}

#[laravel::test(app = app)]
async fn a_lost_claim_returns_the_winners_receipt(app: Application) {
    let (outcome, conflict) = app
        .scope(async || {
            let agent = with_token("agent:racer", ActorKind::Agent, &["moderator"]).await;
            let request = || ActionRequest::targets(["1"]).idempotency_key("race");
            let hash = backroom::schema::canonical::canonical_hash(&json!({
                "resource_slug": "racers",
                "target_ids": ["1"],
                "input": {},
            }));
            *WINNER.lock().unwrap() = Some(hash);
            let outcome = run(agent.clone(), "racers", "go", request()).await;
            laravel::db::table("backroom_action_keys").delete().await.unwrap();
            laravel::db::table("backroom_approvals").delete().await.unwrap();
            *WINNER.lock().unwrap() = Some("a-different-request".to_owned());
            let conflict = run(agent, "racers", "go", request()).await;
            (outcome, conflict)
        })
        .await;
    assert_eq!(approval_id(&outcome.expect("the winner's receipt")), "winner");
    let conflict = conflict.unwrap_err();
    assert_eq!(conflict.status(), 409, "{conflict:?}");
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_approvals".into()).await,
        1,
        "only the winner's"
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.requested'".into()
        )
        .await,
        0,
        "the loser's insert and audit row rolled back"
    );
}

// --- CheckedTargets, get_many, list_keys ----------------------------------------------------

/// A store with only the per-key reads: `get_many` and `list_keys` are the trait's defaults.
struct DefaultOnly(ModelStore<Item>);

impl ResourceStore for DefaultOnly {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
    }
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        self.0.list(ctx, q, scope)
    }
    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.0.get(ctx, id, scope)
    }
    fn get_for_update<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.0.get_for_update(ctx, id, scope)
    }
}

fn item_store() -> ModelStore<Item> {
    ModelStore::read_only(vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("status", FieldType::String),
    ])
}

fn outcome_of(result: Result<Vec<Option<Value>>, BackroomError>) -> Result<Vec<Option<Value>>, (u16, String)> {
    result.map_err(|error| (error.status().as_u16(), error.public_message()))
}

#[laravel::test(app = app)]
async fn get_many_matches_the_per_key_path(app: Application) {
    items(&app, 6).await;
    app.scope(async || {
        let rt = runtime().await;
        let ctx = rt.context(actor("user:1", ActorKind::Human, &["admin"]), Surface::Api, "t");
        let model = item_store();
        let fallback = DefaultOnly(item_store());
        let ids: Vec<String> = ["3", "1", "999", "abc", "2", "1", "-0"].map(str::to_owned).to_vec();
        let scopes = [
            None,
            Some(FilterExpr::eq("status", "a")),
            Some(FilterExpr::eq("nope", "a")),
        ];
        for scope in scopes {
            for lock in [false, true] {
                let mut per_key = Vec::new();
                let mut failed = None;
                for id in &ids {
                    let row = if lock {
                        model.get_for_update(&ctx, id.clone(), scope.clone()).await
                    } else {
                        model.get(&ctx, id.clone(), scope.clone()).await
                    };
                    match row {
                        Ok(row) => per_key.push(row),
                        Err(error) => {
                            failed = Some(error);
                            break;
                        }
                    }
                }
                let per_key = outcome_of(failed.map_or(Ok(per_key), Err));
                let batched = outcome_of(model.get_many(&ctx, &ids, scope.clone(), lock).await);
                let looped = outcome_of(fallback.get_many(&ctx, &ids, scope.clone(), lock).await);
                assert_eq!(batched, per_key, "ModelStore, scope {scope:?}, lock {lock}");
                assert_eq!(looped, per_key, "default, scope {scope:?}, lock {lock}");
            }
        }
        assert_eq!(
            model.get_many(&ctx, &[], None, false).await.unwrap(),
            Vec::<Option<Value>>::new()
        );
        BackroomResult::Ok(())
    })
    .await
    .unwrap();
}

#[laravel::test(app = app)]
async fn a_thousand_keys_load_in_two_statements(app: Application) {
    items(&app, 1_000).await;
    let (get_many, models, loaded) = app
        .scope(async || {
            let rt = runtime().await;
            let ctx = rt.context(actor("user:1", ActorKind::Human, &["admin"]), Surface::Api, "t");
            let ids: Vec<String> = (1..=1_000).map(|id: i64| id.to_string()).collect();
            let statements = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&statements);
            let listening = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let on = Arc::clone(&listening);
            laravel::db::listen(move |_| {
                if on.load(Ordering::SeqCst) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
            let store = rt.resource("items").expect("items").store();
            listening.store(true, Ordering::SeqCst);
            let rows = store.get_many(&ctx, &ids, None, false).await.unwrap();
            listening.store(false, Ordering::SeqCst);
            assert!(rows.iter().all(Option::is_some));
            let get_many = statements.swap(0, Ordering::SeqCst);

            let checked = backroom::testing::with_checked_targets(&rt, &ctx, "items", &ids, false)
                .await
                .unwrap();
            assert_eq!(backroom::testing::targets_lock(&checked), Some(false));
            let targets = backroom::action::targets_from::<Item>(&checked, ids.clone()).unwrap();
            listening.store(true, Ordering::SeqCst);
            let loaded = targets.models().await.unwrap().len();
            listening.store(false, Ordering::SeqCst);
            (get_many, statements.load(Ordering::SeqCst), loaded)
        })
        .await;
    assert_eq!(get_many, 2, "500 keys per statement");
    assert_eq!(models, 2, "Targets::models chunks its keys by 500 too");
    assert_eq!(loaded, 1_000);
}

#[laravel::test(app = app)]
async fn list_keys_selects_ordered_keys_under_the_scope(app: Application) {
    items(&app, 9).await;
    app.scope(async || {
        let rt = runtime().await;
        let ctx = rt.context(actor("user:1", ActorKind::Human, &["admin"]), Surface::Api, "t");
        let model = item_store();
        assert!(model.capabilities().list_keys);
        let query = {
            let mut list_query = ListQuery::default();
            list_query.filter = Some(FilterExpr::eq("status", "a"));
            list_query
        };
        // Status `a` is every odd id; the scope drops id 1; the limit keeps three.
        let scope = Some(FilterExpr::Ne {
            col: "id".into(),
            val: FilterValue::Int(1),
        });
        assert_eq!(
            model.list_keys(&ctx, query.clone(), scope.clone(), 3).await.unwrap(),
            vec!["3", "5", "7"]
        );
        assert_eq!(
            model.list_keys(&ctx, query.clone(), scope.clone(), 100).await.unwrap(),
            vec!["3", "5", "7", "9"]
        );
        let fallback = DefaultOnly(item_store());
        assert!(!fallback.capabilities().list_keys);
        let error = fallback.list_keys(&ctx, query, scope, 3).await.unwrap_err();
        assert_eq!(error.code(), "unsupported");
        BackroomResult::Ok(())
    })
    .await
    .unwrap();
}

#[laravel::test(app = app)]
async fn direct_actions_still_lock_their_targets(app: Application) {
    items(&app, 3).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.post(format!("{API}/resources/items/actions/probe"))
        .token(&admin)
        .json(json!({ "target_ids": ["1", "3"] }))
        .await
        .assert_ok();
    assert_eq!(probed_by("user:1"), vec![(Some(true), 2)]);
}
