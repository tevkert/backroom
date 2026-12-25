//! Delegated tokens. An agent acting for a person has its own id
//! (`agent:user:<id>/<label>`), its owner on every record it leaves, and is held under the
//! owner's live authority (the owner ceiling), which a person's own token gets too. The
//! `agent:user:` namespace is reserved for delegated agents.

use crate::common;

use backroom::approvals;
use backroom::prelude::*;
use backroom::security::FilterExpr;
use backroom::security::enforce::ListRequest;
use backroom::{ActionOutcome, ActionRequest, BackroomResult, Minted, QueueSpec, WriteEvent};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    common::configure_with(
        common::panel()
            .resource(Split::resource())
            .resource(Fragile::resource())
            .resource(Flagged)
            .discover(module_path!()),
    )
    .create()
}

/// Orders that move to trash (the soft-delete tests' table), for a confirmed delete's Undo marker.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
    pub deleted_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The same orders, for people alone: an agent never sees this resource.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub number: String,
}

#[backroom::resource]
impl ModelResource for Ledger {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ledger::id);
        f.field(Ledger::number);
    }

    fn policy() -> Policy<Self> {
        Policy::human_admins()
    }
}

/// A resource whose own `dry_run` field is record data (its MCP tools offer no
/// preflight, in their input or their output).
struct Flagged;

static FLAGGED: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

struct FlaggedStore;

impl ResourceStore for FlaggedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, None)) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(FLAGGED.lock().unwrap().clone()) })
    }
    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut row = data;
            row.insert("id".into(), json!("flag-1"));
            let row = Value::Object(row);
            *FLAGGED.lock().unwrap() = Some(row.clone());
            Ok(row)
        })
    }
}

impl Resource for Flagged {
    type Store = FlaggedStore;

    fn slug(&self) -> &'static str {
        "flagged"
    }
    fn label(&self) -> &'static str {
        "Flagged"
    }
    fn plural_label(&self) -> &'static str {
        "Flagged"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("title", FieldType::String),
            FieldDef::new("dry_run", FieldType::Bool),
        ]
    }
    fn store(&self) -> &Self::Store {
        &FlaggedStore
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

/// Articles whose delete hook fails after the write for a `gone-in-hook` title.
struct Fragile {
    store: ModelStore<common::Article>,
}

impl Fragile {
    fn resource() -> Self {
        Self {
            store: ModelStore::read_only(common::article_fields()).with_delete(),
        }
    }
}

impl Resource for Fragile {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "fragile"
    }
    fn label(&self) -> &'static str {
        "Fragile"
    }
    fn plural_label(&self) -> &'static str {
        "Fragile"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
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
    fn after_write<'a>(&'a self, _ctx: &'a AdminContext, event: WriteEvent<'a>) -> BoxFuture<'a, BackroomResult<()>> {
        Box::pin(async move {
            match event {
                WriteEvent::Deleted { before } if before.get("title") == Some(&json!("gone-in-hook")) => {
                    Err(BackroomError::NotFound)
                }
                _ => Ok(()),
            }
        })
    }
}

/// Rows depend on who asks: an agent sees unpublished records, a person their own titles (`Mine`), and a
/// `suspended` person nothing.
struct Split {
    store: ModelStore<common::Article>,
}

impl Split {
    fn resource() -> Self {
        Self {
            store: ModelStore::read_only(common::article_fields()),
        }
    }
}

/// An action a person can't run on a `frozen` record and must have approved; an agent can.
struct Poke;

impl Action for Poke {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "poke"
    }
    fn label(&self) -> &'static str {
        "Poke"
    }
    fn description(&self) -> &'static str {
        "Pokes a record."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["editor"]
    }
    fn can_run_columns(&self) -> &'static [&'static str] {
        &["status"]
    }
    fn can_run(&self, ctx: &AdminContext, row: &Row) -> Option<Refusal> {
        (ctx.actor.is_human() && row.get("status") == Some(&json!("frozen")))
            .then(|| Refusal::new("People can't poke this record."))
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if ctx.actor.is_human() {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Poked.")) })
    }
}

/// An action with no approval rule, except for a person holding `audited`.
struct Plain {
    name: &'static str,
    effect: SideEffect,
    queued: bool,
}

impl Action for Plain {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        "Plain"
    }
    fn description(&self) -> &'static str {
        "Changes a record."
    }
    fn side_effect(&self) -> SideEffect {
        self.effect
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["editor"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        self.queued.then(QueueSpec::new)
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if ctx.actor.has_role("audited") {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Done.")) })
    }
}

impl Resource for Split {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "split"
    }
    fn label(&self) -> &'static str {
        "Split"
    }
    fn plural_label(&self) -> &'static str {
        "Split"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![
            erase_action(Poke),
            erase_action(Plain {
                name: "nudge",
                effect: SideEffect::Mutating,
                queued: false,
            }),
            erase_action(Plain {
                name: "purge",
                effect: SideEffect::Destructive,
                queued: false,
            }),
            erase_action(Plain {
                name: "sweep",
                effect: SideEffect::Destructive,
                queued: true,
            }),
        ]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if !ctx.actor.has_role("editor") || ctx.actor.has_role("suspended") {
                Access::Deny
            } else if ctx.actor.is_human() {
                Access::Scope(FilterExpr::eq("title", "Mine"))
            } else {
                Access::Scope(FilterExpr::ne("status", "published"))
            })
        })
    }
}

async fn set_role(app: &Application, id: i64, role: &str) {
    let role = role.to_owned();
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { role: role })
            .await
    })
    .await
    .expect("role set");
}

async fn mint(app: &Application, token: Token) -> BackroomResult<Minted> {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
}

async fn titles(app: &Application, acting: &Acting) -> BackroomResult<Vec<(String, String)>> {
    let acting = acting.clone();
    let listed = app
        .scope(async move || acting.resource("split").list(ListRequest::default()).await)
        .await?;
    let mut rows: Vec<(String, String)> = listed
        .page
        .page
        .data
        .iter()
        .map(|row| {
            (
                row["title"].as_str().unwrap_or_default().to_owned(),
                row["status"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    rows.sort();
    Ok(rows)
}

#[laravel::test(app = app)]
async fn a_delegated_token_names_its_owner_and_its_label(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let minted = mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted");
    let owner = format!("user:{}", ada.id);
    assert_eq!(minted.record.actor_id, format!("agent:{owner}/helper"));
    assert_eq!(minted.record.actor_kind, ActorKind::Agent);
    assert_eq!(minted.record.on_behalf_of.as_deref(), Some(owner.as_str()));
    assert_eq!(minted.acting.actor().on_behalf_of.as_deref(), Some(owner.as_str()));
    assert_eq!(minted.acting.actor().owner_id(), Some(owner.as_str()));

    // Roles are the token's that the owner still holds.
    let acting = minted.acting.clone();
    set_role(&app, ada.id, "viewer").await;
    let roles = app
        .scope(async move || acting.context().await.map(|ctx| ctx.actor.roles))
        .await
        .expect("context");
    assert!(roles.is_empty(), "{roles:?}");
}

#[laravel::test(app = app)]
async fn the_owner_ceiling_intersects_the_agents_rows_with_the_owners(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    common::article(&app, "Mine", "draft").await;
    common::article(&app, "Mine", "published").await;
    common::article(&app, "Other", "draft").await;
    let agent = mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted")
        .acting;
    // An undelegated agent with the same roles sees every draft; the delegated one only the
    // drafts its owner may see.
    let plain = mint(&app, Token::agent("plain").roles(["editor"]))
        .await
        .expect("minted")
        .acting;
    assert_eq!(
        titles(&app, &plain).await.expect("listed"),
        vec![("Mine".into(), "draft".into()), ("Other".into(), "draft".into())]
    );
    assert_eq!(
        titles(&app, &agent).await.expect("listed"),
        vec![("Mine".into(), "draft".into())]
    );

    // A deny on the owner holds, though the token never carried the role behind it.
    set_role(&app, ada.id, "editor,suspended").await;
    let refused = titles(&app, &agent).await.expect_err("denied");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
}

#[laravel::test(app = app)]
async fn a_persons_own_token_is_held_under_their_live_authority(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor,suspended").await;
    common::article(&app, "Mine", "draft").await;
    let token = mint(&app, Token::human(ada.id).roles(["editor"]))
        .await
        .expect("minted")
        .acting;
    let refused = titles(&app, &token).await.expect_err("denied");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
    set_role(&app, ada.id, "editor").await;
    assert_eq!(
        titles(&app, &token).await.expect("listed"),
        vec![("Mine".into(), "draft".into())]
    );
}

#[laravel::test(app = app)]
async fn can_run_and_the_approval_policy_are_asked_for_the_owner_too(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let refused = common::article(&app, "Mine", "frozen").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let agent = mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted")
        .acting;

    // A draft the owner may see: the owner's approval policy turns the run into a request.
    let run = |id: i64| {
        let agent = agent.clone();
        async move {
            agent
                .resource("split")
                .run("poke", ActionRequest::targets([id.to_string()]))
                .await
        }
    };
    let outcome = app.scope(async || run(draft.id).await).await.expect("requested");
    let ActionOutcome::PendingApproval(receipt) = outcome else {
        panic!("expected a pending approval, got {outcome:?}");
    };
    let stored = app
        .scope(async move || approvals::find(&receipt.approval_id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.on_behalf_of, Some(format!("user:{}", ada.id)));
    assert_eq!(stored.requested_by_id, format!("agent:user:{}/helper", ada.id));

    // `can_run` refuses the owner on a record it accepts for the agent.
    let error = app.scope(async || run(refused.id).await).await.expect_err("refused");
    assert!(error.to_string().contains("People can't poke"), "{error}");
}

#[laravel::test(app = app)]
async fn the_agent_user_namespace_is_reserved_for_delegated_agents(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let id = ada.id;
    let undelegated = mint(&app, Token::agent(format!("user:{id}/helper")).roles(["editor"]))
        .await
        .expect_err("refused");
    assert_eq!(undelegated.status().as_u16(), 422, "{undelegated}");

    // A trusted actor in the namespace must carry the matching owner.
    let check = |on_behalf_of: Option<String>, actor_id: String| async move {
        let rt = backroom::panel().await?;
        let mut actor = Actor::agent(actor_id).roles(["editor"]);
        actor.on_behalf_of = on_behalf_of;
        rt.acting_as(actor).context().await.map(|_| ())
    };
    let owner = format!("user:{id}");
    let bare = app
        .scope(async || check(None, format!("agent:{owner}/helper")).await)
        .await
        .expect_err("refused");
    assert_eq!(bare.status().as_u16(), 403, "{bare}");
    let wrong = app
        .scope(async || check(Some("user:999".into()), format!("agent:{owner}/helper")).await)
        .await
        .expect_err("refused");
    assert_eq!(wrong.status().as_u16(), 403, "{wrong}");
    app.scope(async || check(Some(owner.clone()), format!("agent:{owner}/helper")).await)
        .await
        .expect("admitted");
    app.scope(async || check(None, "agent:helper".into()).await)
        .await
        .expect("outside the namespace");
}

#[laravel::test(app = app)]
async fn a_delegated_id_held_by_an_older_principal_is_a_conflict(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let actor_id = format!("agent:user:{}/legacy", ada.id);
    // An undelegated action key from before delegation under the id.
    let held = actor_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_action_keys")
            .insert(laravel::db::values! {
                actor_kind: "agent",
                actor_id: held,
                resource_slug: "split",
                action_name: "poke",
                idempotency_key: "k1",
                request_hash: "h",
                receipt: "done",
                claim_id: "c1",
                created_at: laravel::now().timestamp(),
            })
            .await
    })
    .await
    .expect("seeded");
    let taken = mint(&app, Token::delegated(ada.id, "legacy").roles(["editor"]))
        .await
        .expect_err("taken");
    assert_eq!(taken.status().as_u16(), 409, "{taken}");

    // A delegated agent's own history never blocks its next mint.
    let first = mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted");
    let draft = common::article(&app, "Mine", "draft").await;
    let agent = first.acting.clone();
    app.scope(async move || {
        agent
            .resource("split")
            .run(
                "poke",
                ActionRequest::targets([draft.id.to_string()]).idempotency_key("again"),
            )
            .await
    })
    .await
    .expect("requested");
    let token_id = first.record.id.clone();
    app.scope(async move || backroom::panel().await?.revoke(&token_id).await)
        .await
        .expect("revoked");
    mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted again");
}

#[laravel::test(app = app)]
async fn audit_rows_carry_the_owner(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let minted = mint(&app, Token::delegated(ada.id, "helper").roles(["editor"]))
        .await
        .expect("minted");
    let draft = common::article(&app, "Mine", "draft").await;
    let agent = minted.acting.clone();
    app.scope(async move || {
        agent
            .resource("split")
            .run("poke", ActionRequest::targets([draft.id.to_string()]))
            .await
    })
    .await
    .expect("requested");
    let owner: Vec<Value> = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("actor_id").eq(format!("agent:user:{}/helper", ada.id)))
                .pluck::<Option<String>>("on_behalf_of")
                .await
        })
        .await
        .expect("read")
        .into_iter()
        .map(|owner| json!(owner))
        .collect();
    assert!(!owner.is_empty());
    assert!(
        owner.iter().all(|value| value == &json!(format!("user:{}", ada.id))),
        "{owner:?}"
    );
}

async fn delegated(app: &Application, user: i64, label: &str, mode: AccessMode) -> Acting {
    mint(app, Token::delegated(user, label).roles(["admin"]).mode(mode))
        .await
        .expect("minted")
        .acting
}

async fn retitle(app: &Application, acting: &Acting, id: i64) -> BackroomResult<()> {
    let acting = acting.clone();
    app.scope(async move || {
        acting
            .resource("articles")
            .update(&id.to_string(), json!({ "title": "Renamed" }))
            .await
            .map(|_| ())
    })
    .await
}

/// An admin's keyed mint of their own delegated agent fills the agent's id, as the unkeyed
/// mint does, and its retry replays.
#[laravel::test(app = app)]
async fn a_keyed_admin_mint_fills_the_delegated_id(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let body = json!({
        "name": "CI", "actor_kind": "agent", "on_behalf_of": format!("user:{}", ada.id), "label": "ci",
        "access_mode": "standard", "roles": ["admin"], "idempotency_key": "k-1",
    });
    let minted = app
        .post(format!("{BEARER}/tokens"))
        .token(&raw)
        .json(body.clone())
        .await;
    assert_eq!(minted.status(), 201, "{}", minted.text());
    assert_eq!(
        minted.json()["data"]["token"]["actor_id"],
        json!(format!("agent:user:{}/ci", ada.id))
    );
    let again = app.post(format!("{BEARER}/tokens")).token(&raw).json(body).await;
    assert_eq!(again.status(), 409, "a replay of a shown secret: {}", again.text());
}

/// A trusted delegated actor fixed at `Full` still can't write once its owner is read-only.
#[laravel::test(app = app)]
async fn a_trusted_delegated_actor_is_held_to_its_owners_read_only_state(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,editor").await;
    let article = common::article(&app, "Draft", "draft").await;
    let acting = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            BackroomResult::Ok(
                rt.acting_as(
                    Actor::agent(format!("agent:user:{}/helper", ada.id))
                        .roles(["admin"])
                        .on_behalf_of(format!("user:{}", ada.id)),
                ),
            )
        })
        .await
        .expect("acting");
    retitle(&app, &acting, article.id).await.expect("the owner may write");
    set_role(&app, ada.id, "admin,editor,readonly").await;
    let refused = retitle(&app, &acting, article.id).await.expect_err("refused");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
    // The context itself is read-only, so the checks that read the actor's own mode
    // (notices, run cancels) refuse too.
    let held = acting.clone();
    let ctx = app.scope(async move || held.context().await).await.expect("context");
    assert_eq!(ctx.actor.access_mode, AccessMode::ReadOnly);
}

#[laravel::test(app = app)]
async fn a_held_deletes_key_replays_after_the_agents_mode_rises(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let article = common::article(&app, "Keep", "draft").await;
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let path = format!("{BEARER}/resources/articles/records/{}", article.id);
    let held = app
        .delete(path.clone())
        .token(&raw)
        .header("idempotency-key", "rise-1")
        .await;
    assert_eq!(held.status(), 202, "{}", held.text());
    // The same key under a raised mode replays the waiting request; nothing is deleted.
    let token_id = minted.record.id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(token_id))
            .update(laravel::db::values! { access_mode: "full", read_only: false })
            .await
    })
    .await
    .expect("raised");
    let again = app.delete(path).token(&raw).header("idempotency-key", "rise-1").await;
    assert_eq!(again.status(), 202, "{}", again.text());
    assert_eq!(again.json()["approval_id"], held.json()["approval_id"]);
    assert!(article_exists(&app, article.id).await);
}

/// A move to trash can be undone, so it asks nobody.
#[laravel::test(app = app)]
async fn a_standard_agents_move_to_trash_runs_at_once(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let admin = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{BEARER}/resources/orders"))
        .token(&admin)
        .json(json!({ "number": "m24-undo", "status": "open" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    let order = created.json()["data"]["id"].to_string();
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let raw = minted.secret.expose();
    let trashed = app
        .delete(format!("{BEARER}/resources/orders/records/{order}"))
        .token(raw)
        .await;
    assert_eq!(trashed.status(), 204, "{}", trashed.text());
    // Deleting it for good can't be undone.
    let purge = app
        .post(format!("{BEARER}/resources/orders/actions/@force_delete"))
        .token(raw)
        .json(json!({ "target_ids": [order] }))
        .await;
    assert_eq!(purge.status(), 202, "{}", purge.text());
    assert_eq!(purge.json()["confirm_by"], json!(format!("user:{}", ada.id)));
    let restored = app
        .post(format!("{BEARER}/resources/orders/actions/@restore"))
        .token(raw)
        .json(json!({ "target_ids": [order] }))
        .await;
    assert_eq!(restored.status(), 200, "{}", restored.text());
}

#[laravel::test(app = app)]
async fn a_resources_own_dry_run_field_is_record_data_over_mcp(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let admin = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let create = tools
        .iter()
        .find(|tool| tool["name"] == "flagged_create")
        .unwrap_or_else(|| panic!("no flagged_create in {tools:?}"));
    assert_eq!(
        create["inputSchema"]["properties"]["dry_run"]["type"], "boolean",
        "{create}"
    );
    // The output is the record alone: no dry run's branch.
    assert!(create["outputSchema"].get("oneOf").is_none(), "{create}");
    assert!(
        !create["outputSchema"].to_string().contains("changes_hidden"),
        "{create}"
    );
    // The value is written, not taken as a preflight.
    let written = common::mcp_call(
        &app,
        &admin_agent,
        "flagged_create",
        json!({ "title": "Flag", "dry_run": true }),
    )
    .await;
    assert_eq!(written["data"]["dry_run"], true, "{written}");
    let stored = FLAGGED.lock().unwrap().clone().expect("written");
    assert_eq!(stored["dry_run"], true);
}

async fn tool_names(app: &Application, acting: &Acting) -> Vec<String> {
    let acting = acting.clone();
    app.scope(async move || acting.tools().list().await)
        .await
        .expect("listed")
        .into_iter()
        .map(|tool| tool.name)
        .collect()
}

#[laravel::test(app = app)]
async fn only_a_read_only_agent_never_creates_or_updates(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let article = common::article(&app, "Draft", "draft").await;
    let read_only = delegated(&app, ada.id, "careful", AccessMode::ReadOnly).await;
    let refused = retitle(&app, &read_only, article.id).await.expect_err("refused");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
    let names = tool_names(&app, &read_only).await;
    assert!(names.contains(&"articles_get".to_owned()), "{names:?}");
    assert!(!names.contains(&"articles_update".to_owned()), "{names:?}");

    for mode in [AccessMode::Standard, AccessMode::Full] {
        let label = format!("{mode:?}").to_lowercase();
        let agent = delegated(&app, ada.id, &label, mode).await;
        retitle(&app, &agent, article.id).await.expect("updated");
        assert!(tool_names(&app, &agent).await.contains(&"articles_update".to_owned()));
    }
}

/// A tool the mode rules out answers as one that doesn't exist, whatever its arguments.
#[laravel::test(app = app)]
async fn a_read_only_agents_write_tools_are_nonexistent(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let article = common::article(&app, "Draft", "draft").await;
    let read_only = delegated(&app, ada.id, "careful", AccessMode::ReadOnly).await;
    let call = |name: &'static str, args: Value| {
        let read_only = read_only.clone();
        app.scope(async move || read_only.tools().call(name, args).await)
    };
    let nonexistent = call("nowhere_update", json!({ "id": 1, "number": "X" }))
        .await
        .expect_err("unknown");
    for (name, args) in [
        ("articles_update", json!({ "id": article.id, "title": "Renamed" })),
        (
            "articles_update",
            json!({ "id": article.id, "title": "Renamed", "dry_run": true }),
        ),
        ("articles_create", json!({ "title": "New" })),
        ("ledgers_update", json!({ "id": 1, "number": "X" })),
    ] {
        let refused = call(name, args).await.expect_err("refused");
        assert_eq!(refused.status(), nonexistent.status(), "{name}: {refused}");
        assert_eq!(refused.to_string(), nonexistent.to_string(), "{name}");
    }
}

/// A write that a narrowing leaves out is a nonexistent tool in every mode.
#[laravel::test(app = app)]
async fn a_narrowed_out_write_is_nonexistent_whatever_the_mode(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let article = common::article(&app, "Draft", "draft").await;
    let update = json!({ "id": article.id, "title": "Renamed" });
    for mode in [AccessMode::Standard, AccessMode::Full] {
        let acting = delegated(&app, ada.id, &format!("{mode:?}").to_lowercase(), mode).await;
        for narrowing in ["read_only", "resources"] {
            let call = |name: &'static str, args: Value| {
                let acting = acting.clone();
                app.scope(async move || {
                    let tools = match narrowing {
                        "read_only" => acting.tools().read_only(),
                        _ => acting.tools().resources(["orders"]),
                    };
                    tools.call(name, args).await
                })
            };
            let nonexistent = call("nowhere_update", json!({ "id": 1 })).await.expect_err("unknown");
            let refused = call("articles_update", update.clone()).await.expect_err("refused");
            assert_eq!(refused.status().as_u16(), 404, "{mode:?} {narrowing}: {refused}");
            assert_eq!(refused.to_string(), nonexistent.to_string(), "{mode:?} {narrowing}");
        }
    }
    let unchanged = app
        .scope(async move || common::Article::find(article.id).await)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(unchanged.title, "Draft");
}

/// The m24 panel, with notices that admins send to admins.
fn notified() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .agent_notifications(|n| n.from(["admin"]).to(["admin"])),
    )
    .create()
}

/// A delegated agent of `user`'s with `role` in `mode`.
async fn delegated_as(app: &Application, user: i64, role: &str, mode: AccessMode) -> Acting {
    let label = format!("{role}-{mode:?}").to_lowercase();
    mint(app, Token::delegated(user, &label).roles([role]).mode(mode))
        .await
        .expect("minted")
        .acting
}

async fn called(
    app: &Application,
    acting: &Acting,
    name: &str,
    args: Value,
) -> BackroomResult<backroom::tools::ToolOutput> {
    let (acting, name) = (acting.clone(), name.to_owned());
    app.scope(async move || acting.tools().call(&name, args).await).await
}

/// Who may send a notice, or upload, may in `Standard` as in `Full`; a read-only agent isn't
/// offered either.
#[laravel::test(app = notified)]
async fn a_standard_agent_sends_notices_and_a_read_only_one_doesnt(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let eve = common::user(&app, "eve@example.com", "editor").await;
    let notice = json!({ "to_roles": ["admin"], "title": "Hello" });
    for mode in [AccessMode::Standard, AccessMode::Full] {
        let agent = delegated_as(&app, ada.id, "admin", mode).await;
        assert!(tool_names(&app, &agent).await.contains(&"notify".to_owned()));
        called(&app, &agent, "notify", notice.clone()).await.expect("sent");
    }
    for agent in [
        delegated_as(&app, ada.id, "admin", AccessMode::ReadOnly).await,
        delegated_as(&app, eve.id, "editor", AccessMode::Standard).await,
    ] {
        assert!(!tool_names(&app, &agent).await.contains(&"notify".to_owned()));
        let refused = called(&app, &agent, "notify", notice.clone())
            .await
            .expect_err("refused");
        let nonexistent = called(&app, &agent, "nowhere_update", json!({}))
            .await
            .expect_err("unknown");
        assert_eq!(refused.to_string(), nonexistent.to_string());
    }
}

#[laravel::test(app = crate::m17_files_fixtures::app)]
async fn a_standard_agent_uploads_and_a_read_only_one_doesnt(app: Application) {
    use base64::Engine as _;
    let _disk = crate::m17_files_fixtures::fake_local(&app).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let mo = common::user(&app, "mo@example.com", "moderator").await;
    let data = base64::engine::general_purpose::STANDARD.encode(crate::m17_files_fixtures::png(64));
    let upload = json!({ "resource": "products", "field": "image",
                         "file": { "name": "a.png", "mimeType": "image/png", "data": data } });
    for mode in [AccessMode::Standard, AccessMode::Full] {
        let agent = delegated_as(&app, ada.id, "admin", mode).await;
        assert!(tool_names(&app, &agent).await.contains(&"uploads_create".to_owned()));
        called(&app, &agent, "uploads_create", upload.clone())
            .await
            .expect("uploaded");
    }
    for agent in [
        delegated_as(&app, ada.id, "admin", AccessMode::ReadOnly).await,
        delegated_as(&app, mo.id, "moderator", AccessMode::Standard).await,
    ] {
        assert!(!tool_names(&app, &agent).await.contains(&"uploads_create".to_owned()));
        let refused = called(&app, &agent, "uploads_create", upload.clone())
            .await
            .expect_err("refused");
        let nonexistent = called(&app, &agent, "nowhere_update", json!({}))
            .await
            .expect_err("unknown");
        assert_eq!(refused.to_string(), nonexistent.to_string());
    }
}

#[laravel::test(app = app)]
async fn an_undelegated_token_takes_only_read_only_or_full(app: Application) {
    let token = |mode| Token::agent("plain").roles(["editor"]).mode(mode);
    let refused = mint(&app, token(AccessMode::Standard)).await.expect_err("refused");
    assert_eq!(refused.status().as_u16(), 422, "{refused}");
    assert!(
        format!("{refused:?}").contains("rule.token_mode_delegated"),
        "{refused:?}"
    );
    for mode in [AccessMode::ReadOnly, AccessMode::Full] {
        mint(&app, token(mode)).await.expect("minted");
    }
}

/// A mode the database holds that isn't one, or that needs an owner the token hasn't: the token is
/// refused, not read as some other mode.
#[laravel::test(app = app)]
async fn a_token_whose_stored_mode_fits_nothing_is_refused(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let own = Token::delegated(ada.id, "own").role("editor");
    let own = mint(&app, own).await.expect("minted");
    let bot = mint(&app, Token::agent("bot").role("editor")).await.expect("minted");
    let reads = async |minted: &backroom::Minted, mode: &'static str| {
        let (id, raw) = (minted.record.id.clone(), minted.secret.expose().to_owned());
        app.scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("id").eq(id))
                .update(laravel::db::values! { access_mode: mode })
                .await
        })
        .await
        .expect("mode stored");
        let reply = app.get(format!("{BEARER}/schema")).token(&raw).await;
        reply.status().as_u16()
    };
    for mode in ["supervised", "auto", ""] {
        assert_eq!(reads(&own, mode).await, 401, "{mode:?}");
        assert_eq!(reads(&bot, mode).await, 401, "{mode:?}");
    }
    assert_eq!(reads(&own, "standard").await, 200);
    assert_eq!(reads(&bot, "standard").await, 401, "nobody could confirm for it");
    // An older minter's `read_only` doesn't make it a mode the token may have.
    let id = bot.record.id.clone();
    let flag = |on: bool| {
        let (app, id) = (&app, id.clone());
        async move {
            app.scope(async move || {
                laravel::db::table("backroom_tokens")
                    .filter(laravel::db::col("id").eq(id))
                    .update(laravel::db::values! { read_only: on })
                    .await
            })
            .await
            .expect("flag stored");
        }
    };
    flag(true).await;
    assert_eq!(reads(&bot, "standard").await, 401);
    assert_eq!(reads(&bot, "full").await, 200, "read-only");
    flag(false).await;
    assert_eq!(reads(&bot, "full").await, 200);

    // An actor that names an owner, over the token of a bot that acts for nobody.
    let (id, owner) = (bot.record.id.clone(), format!("user:{}", ada.id));
    let crossed = app
        .scope(async move || {
            let mut actor = Actor::agent(format!("agent:{owner}/own"))
                .roles(["editor"])
                .on_behalf_of(owner)
                .token(id);
            actor.access_mode = AccessMode::Standard;
            backroom::panel().await?.acting_as(actor).context().await.map(|_| ())
        })
        .await
        .expect_err("refused");
    assert!(
        format!("{crossed:?}").contains("rule.token_mode_delegated"),
        "{crossed:?}"
    );

    let built = app
        .scope(async || {
            let mut actor = Actor::agent("agent:bot").roles(["editor"]);
            actor.access_mode = AccessMode::Standard;
            backroom::panel().await?.acting_as(actor).context().await.map(|_| ())
        })
        .await
        .expect_err("refused");
    assert!(format!("{built:?}").contains("rule.token_mode_delegated"), "{built:?}");
}

const BEARER: &str = "/api/admin/v2";

async fn run_on(app: &Application, acting: &Acting, action: &str, id: i64) -> BackroomResult<ActionOutcome> {
    let (acting, action) = (acting.clone(), action.to_owned());
    app.scope(async move || {
        acting
            .resource("split")
            .run(&action, ActionRequest::targets([id.to_string()]))
            .await
    })
    .await
}

fn pending(outcome: ActionOutcome) -> backroom::ApprovalReceipt {
    match outcome {
        ActionOutcome::PendingApproval(receipt) => receipt,
        other => panic!("expected a pending request, got {other:?}"),
    }
}

#[laravel::test(app = app)]
async fn the_mode_decides_what_waits_for_the_owners_confirmation(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let owner = format!("user:{}", ada.id);
    let agent = |label: &'static str, mode| {
        let app = &app;
        async move {
            mint(app, Token::delegated(ada.id, label).roles(["editor"]).mode(mode))
                .await
                .expect("minted")
                .acting
        }
    };
    let read_only = agent("careful", AccessMode::ReadOnly).await;
    let standard = agent("standard", AccessMode::Standard).await;
    let full = agent("full", AccessMode::Full).await;

    for action in ["nudge", "purge"] {
        let refused = run_on(&app, &read_only, action, draft.id).await.expect_err("refused");
        assert_eq!(refused.status().as_u16(), 403, "{action}: {refused}");
    }
    assert!(matches!(
        run_on(&app, &standard, "nudge", draft.id).await.expect("ran"),
        ActionOutcome::Completed { .. }
    ));
    let receipt = pending(run_on(&app, &standard, "purge", draft.id).await.expect("requested"));
    assert_eq!(receipt.confirm_by.as_deref(), Some(owner.as_str()));
    let stored = app
        .scope(async move || approvals::find(&receipt.approval_id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.confirm_by_id.as_deref(), Some(owner.as_str()));
    assert!(stored.approver_roles.0.is_empty());
    assert!(matches!(
        run_on(&app, &full, "purge", draft.id).await.expect("ran"),
        ActionOutcome::Completed { .. }
    ));

    // A dry run names the confirmation, not an approval.
    let preview = app
        .scope(async move || {
            standard
                .dry_run("split", "purge", ActionRequest::targets([draft.id.to_string()]))
                .await
        })
        .await
        .expect("previewed");
    assert!(preview.approval.is_none());
    let confirmation = preview.confirmation.expect("a confirmation");
    assert_eq!(confirmation.by, owner);
    assert_eq!(confirmation.ttl_seconds, 3600);
}

#[laravel::test(app = app)]
async fn only_the_owners_verified_session_sees_and_decides_a_confirmation(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let bob = common::user(&app, "bob@example.com", "admin").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["editor"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let agent = minted.acting;
    let agent_raw = minted.secret.expose().to_owned();
    let token_name = minted.record.name.clone();
    let id = pending(run_on(&app, &agent, "purge", draft.id).await.expect("requested")).approval_id;

    // An admin, and the owner through a token, get a `404` on every route.
    let admin = common::token(&app, &format!("user:{}", bob.id), ActorKind::Human, &["admin"]).await;
    let own_token = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["editor"]).await;
    for raw in [&admin, &own_token] {
        app.get(format!("{BEARER}/approvals/{id}"))
            .token(raw)
            .await
            .assert_status(404);
        app.post(format!("{BEARER}/approvals/{id}/approve"))
            .token(raw)
            .json(json!({}))
            .await
            .assert_status(404);
        let listed = app.get(format!("{BEARER}/approvals")).token(raw).await;
        assert!(!listed.text().contains(&id), "{}", listed.text());
    }

    // The owner's own session sees it, counts it as waiting, and confirms it.
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    browser.get(&app, &format!("/approvals/{id}")).await.assert_ok();
    let waiting = browser.get(&app, "/approvals/waiting").await;
    assert_eq!(waiting.json()["count"], 1, "{}", waiting.text());
    let confirmed = browser.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(confirmed.status(), 200, "{}", confirmed.text());
    let stored = {
        let id = id.clone();
        app.scope(async move || approvals::find(&id).await)
            .await
            .expect("read")
            .expect("approval")
    };
    assert_eq!(stored.status, approvals::ApprovalStatus::Executed);

    // The owner's session names the agent's token and the decider; the agent sees neither decider.
    let seen = browser.get(&app, &format!("/approvals/{id}")).await;
    assert_eq!(
        seen.json()["data"]["provenance"]["token_name"],
        json!(token_name),
        "{}",
        seen.text()
    );
    assert!(seen.text().contains(&format!("\"user:{}\"", ada.id)), "{}", seen.text());
    let own = app.get(format!("{BEARER}/approvals/{id}")).token(&agent_raw).await;
    assert_eq!(own.status(), 200, "{}", own.text());
    assert_eq!(own.json()["data"]["status"], "executed", "{}", own.text());
    assert!(
        own.json()["data"].get("approved_by_id").is_none_or(Value::is_null),
        "{}",
        own.text()
    );
    assert!(
        own.json()["data"].get("decided_by_id").is_none_or(Value::is_null),
        "{}",
        own.text()
    );
}

#[laravel::test(app = app)]
async fn a_confirmation_that_now_needs_approval_goes_stale(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let agent = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["editor"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted")
    .acting;
    let id = pending(run_on(&app, &agent, "purge", draft.id).await.expect("requested")).approval_id;
    // The owner's policy now has an org approver decide.
    set_role(&app, ada.id, "editor,audited").await;
    app.command("backroom:preflight --strict --json")
        .await
        .assert_exit_code(3)
        .assert_output_contains("approval_required");
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let refused = browser.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(refused.status(), 409, "{}", refused.text());
    assert!(refused.text().contains("approval_required"), "{}", refused.text());
    let stored = app
        .scope(async move || approvals::find(&id).await)
        .await
        .expect("read")
        .expect("approval");
    assert_eq!(stored.status, approvals::ApprovalStatus::Stale);
    assert_eq!(stored.decision_reason.as_deref(), Some("approval_required"));

    // Asked again, the request is an org request now.
    let again = pending(run_on(&app, &agent, "purge", draft.id).await.expect("requested"));
    assert!(again.confirm_by.is_none());
}

async fn article_exists(app: &Application, id: i64) -> bool {
    app.scope(async move || {
        laravel::db::table("articles")
            .filter(laravel::db::col("id").eq(id))
            .exists()
            .await
    })
    .await
    .expect("read")
}

#[laravel::test(app = app)]
async fn a_held_delete_waits_for_the_owners_confirmation(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let owner = format!("user:{}", ada.id);
    let first = common::article(&app, "First", "draft").await;
    let second = common::article(&app, "Second", "draft").await;
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let raw = minted.secret.expose().to_owned();

    // Over HTTP: `202` with the receipt; the record stays.
    let held = app
        .delete(format!("{BEARER}/resources/articles/records/{}", first.id))
        .token(&raw)
        .header("idempotency-key", "del-1")
        .await;
    assert_eq!(held.status(), 202, "{}", held.text());
    assert_eq!(held.json()["confirm_by"], json!(owner));
    let id = held.json()["approval_id"].as_str().expect("approval").to_owned();
    assert!(article_exists(&app, first.id).await);
    // The owner's notice names the delete, not its reserved name.
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let notices = browser.get(&app, "/notifications").await.text();
    assert!(notices.contains("Delete") && !notices.contains("@delete"), "{notices}");
    // The same key answers the same receipt.
    let again = app
        .delete(format!("{BEARER}/resources/articles/records/{}", first.id))
        .token(&raw)
        .header("idempotency-key", "del-1")
        .await;
    assert_eq!(again.json()["approval_id"], json!(id), "{}", again.text());

    // The owner confirms in their session: the record is deleted once.
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let confirmed = browser.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(confirmed.status(), 200, "{}", confirmed.text());
    assert!(!article_exists(&app, first.id).await);
    // A retry after the confirmation replays the request (now executed), not a `404`.
    let replayed = app
        .delete(format!("{BEARER}/resources/articles/records/{}", first.id))
        .token(&raw)
        .header("idempotency-key", "del-1")
        .await;
    assert_eq!(replayed.json()["approval_id"], json!(id), "{}", replayed.text());
    assert_eq!(replayed.json()["status"], "executed", "{}", replayed.text());
    // The decision's audit row, written by the owner, names the owner too.
    let decided = id.clone();
    let owners: Vec<Option<String>> = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("approval.executed") & laravel::db::col("record_id").eq(decided))
                .pluck::<Option<String>>("on_behalf_of")
                .await
        })
        .await
        .expect("read");
    assert_eq!(owners, vec![Some(owner.clone())]);
    // The requester reads the stored result.
    let seen = app.get(format!("{BEARER}/approvals/{id}")).token(&raw).await;
    assert_eq!(seen.json()["data"]["result"]["deleted"], true, "{}", seen.text());
    // What an older release stored with it, when the record was trashed, isn't told.
    let stored = id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_approvals")
            .filter(laravel::db::col("id").eq(stored))
            .update(laravel::db::values! { result: json!({ "deleted": true, "trashed_at": "2026-12-01T00:00:00Z" }) })
            .await
    })
    .await
    .expect("an older result");
    let seen = app.get(format!("{BEARER}/approvals/{id}")).token(&raw).await;
    let result = &seen.json()["data"]["result"];
    assert!(
        result["deleted"] == true && result.get("trashed_at").is_none(),
        "{result}"
    );

    // A record that changed after the request makes it stale; nothing is deleted.
    let agent = minted.acting.clone();
    let outcome = app
        .scope(async move || agent.resource("articles").delete(&second.id.to_string()).await)
        .await
        .expect("requested");
    let backroom::security::enforce::Deleted::PendingConfirmation(receipt) = outcome else {
        panic!("expected a confirmation, got {outcome:?}");
    };
    app.scope(async move || {
        laravel::db::table("articles")
            .filter(laravel::db::col("id").eq(second.id))
            .update(laravel::db::values! { title: "Edited" })
            .await
    })
    .await
    .expect("edited");
    let stale = browser
        .post(&app, &format!("/approvals/{}/approve", receipt.approval_id), json!({}))
        .await;
    assert_eq!(stale.status(), 409, "{}", stale.text());
    assert!(article_exists(&app, second.id).await);
}

/// A confirmed delete whose hook fails after the write rolls back; it is never reported
/// stale with the row gone.
#[laravel::test(app = app)]
async fn a_confirmed_delete_whose_hook_fails_rolls_back(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let doomed = common::article(&app, "gone-in-hook", "draft").await;
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["admin"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let held = app
        .delete(format!("{BEARER}/resources/fragile/records/{}", doomed.id))
        .token(minted.secret.expose())
        .await;
    assert_eq!(held.status(), 202, "{}", held.text());
    let id = held.json()["approval_id"].as_str().expect("approval").to_owned();

    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let confirmed = browser.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_ne!(confirmed.status(), 200, "{}", confirmed.text());
    assert_ne!(confirmed.status(), 409, "not stale: {}", confirmed.text());
    assert!(article_exists(&app, doomed.id).await, "the delete rolled back");
    let stored = browser.get(&app, &format!("/approvals/{id}")).await;
    assert_eq!(stored.json()["data"]["status"], "pending", "{}", stored.text());
}

#[laravel::test(app = app)]
async fn standard_holds_a_hard_delete_and_full_doesnt(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let first = common::article(&app, "First", "draft").await;
    let second = common::article(&app, "Second", "draft").await;
    let standard = delegated(&app, ada.id, "standard", AccessMode::Standard).await;
    let full = delegated(&app, ada.id, "full", AccessMode::Full).await;
    let held = app
        .scope(async move || standard.resource("articles").delete(&first.id.to_string()).await)
        .await
        .expect("requested");
    assert!(matches!(
        held,
        backroom::security::enforce::Deleted::PendingConfirmation(_)
    ));
    let done = app
        .scope(async move || full.resource("articles").delete(&second.id.to_string()).await)
        .await
        .expect("deleted");
    assert!(matches!(done, backroom::security::enforce::Deleted::Done));
    assert!(!article_exists(&app, second.id).await);
}

#[laravel::test(app = app)]
async fn the_owner_hears_of_a_confirmation_only_in_their_session(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let agent = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["editor"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted")
    .acting;
    pending(run_on(&app, &agent, "purge", draft.id).await.expect("requested"));

    let own_token = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["editor"]).await;
    let listed = app.get(format!("{BEARER}/notifications")).token(&own_token).await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    assert!(!listed.text().contains("confirm"), "{}", listed.text());
    let inbox = app.get(format!("{BEARER}/inbox")).token(&own_token).await;
    assert_eq!(inbox.json()["notifications_unread"], 0, "{}", inbox.text());

    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let listed = browser.get(&app, "/notifications").await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    assert!(
        listed.text().contains("Your agent asks you to confirm"),
        "{}",
        listed.text()
    );
    let inbox = browser.get(&app, "/inbox").await;
    assert_eq!(inbox.json()["notifications_unread"], 1, "{}", inbox.text());
    let read = browser.post(&app, "/notifications/read-all", json!({})).await;
    assert_eq!(read.status(), 200, "{}", read.text());
    let inbox = browser.get(&app, "/inbox").await;
    assert_eq!(inbox.json()["notifications_unread"], 0, "{}", inbox.text());
}

async fn run_view(app: &Application, path: String, raw: &str) -> Value {
    let reply = app.get(path).token(raw).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    reply.json()
}

#[laravel::test(app = app)]
async fn the_owner_sees_their_agents_runs_and_only_they_see_a_confirmations_grant(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let bob = common::user(&app, "bob@example.com", "admin").await;
    let cy = common::user(&app, "cy@example.com", "editor").await;
    let draft = common::article(&app, "Mine", "draft").await;
    let free = mint(
        &app,
        Token::delegated(ada.id, "free")
            .roles(["editor"])
            .mode(AccessMode::Full),
    )
    .await
    .expect("minted")
    .acting;
    let ActionOutcome::Queued(receipt) = run_on(&app, &free, "sweep", draft.id).await.expect("queued") else {
        panic!("expected a run");
    };
    let own_token = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["editor"]).await;
    let other = common::token(&app, &format!("user:{}", cy.id), ActorKind::Human, &["editor"]).await;
    let run = run_view(&app, format!("{BEARER}/runs/{}", receipt.run_id), &own_token).await;
    assert!(run.to_string().contains(&receipt.run_id), "{run}");
    let listed = run_view(&app, format!("{BEARER}/runs?scope=visible"), &own_token).await;
    assert!(listed.to_string().contains(&receipt.run_id), "{listed}");
    app.get(format!("{BEARER}/runs/{}", receipt.run_id))
        .token(&other)
        .await
        .assert_status(404);
    // Seeing is not steering: the owner can't cancel the agent's run.
    let cancel = app
        .post(format!("{BEARER}/runs/{}/cancel", receipt.run_id))
        .token(&own_token)
        .json(json!({}))
        .await;
    assert_eq!(cancel.status(), 403, "{}", cancel.text());

    // A confirmed run: its request shows to the owner's session, not to their token or an admin.
    let careful = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["editor"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted")
    .acting;
    let id = pending(run_on(&app, &careful, "sweep", draft.id).await.expect("requested")).approval_id;
    let browser = crate::m18b_impersonation::Browser::sign_in(&app, &ada).await;
    let confirmed = browser.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(confirmed.status(), 200, "{}", confirmed.text());
    let run_id = confirmed.text();
    let run_id = run_id
        .split("\"run_id\":\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| panic!("a run in {run_id}"))
        .to_owned();
    // The queued confirmation's audit row names the owner.
    let decided = id.clone();
    let owners: Vec<Option<String>> = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("event").eq("approval.approved") & laravel::db::col("record_id").eq(decided))
                .pluck::<Option<String>>("on_behalf_of")
                .await
        })
        .await
        .expect("audit");
    assert_eq!(owners, vec![Some(format!("user:{}", ada.id))]);
    let admin = common::token(&app, &format!("user:{}", bob.id), ActorKind::Human, &["admin"]).await;
    for raw in [&own_token, &admin] {
        let run = run_view(&app, format!("{BEARER}/runs/{run_id}"), raw).await;
        assert!(!run.to_string().contains(&id), "{run}");
    }
    let run = browser.get(&app, &format!("/runs/{run_id}")).await;
    assert!(run.text().contains(&id), "{}", run.text());
    // The requesting agent sees its request, not who confirmed it.
    let (agent, seen_id) = (careful.clone(), run_id.clone());
    let view = app
        .scope(async move || agent.runs().get(&seen_id).await)
        .await
        .expect("the agent's run");
    assert_eq!(view.approval_id.as_deref(), Some(id.as_str()));
    assert_eq!(view.approved_by, None);
}

#[laravel::test(app = app)]
async fn the_manifest_names_the_mode_the_owner_and_what_waits(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor,admin").await;
    let minted = mint(
        &app,
        Token::delegated(ada.id, "careful")
            .roles(["editor"])
            .mode(AccessMode::Standard),
    )
    .await
    .expect("minted");
    let raw = minted.secret.expose().to_owned();
    let schema = app.get(format!("{BEARER}/schema")).token(&raw).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    let body = schema.json();
    assert_eq!(body["actor"]["access_mode"], "standard");
    assert_eq!(body["actor"]["on_behalf_of"], json!(format!("user:{}", ada.id)));
    let split = body["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "split"))
        .expect("split")
        .clone();
    let action = |name: &str| {
        split["actions"]
            .as_array()
            .and_then(|actions| actions.iter().find(|action| action["name"] == name))
            .unwrap_or_else(|| panic!("{name} in {split}"))
            .clone()
    };
    assert_eq!(action("purge")["confirmation"], true);
    assert_eq!(action("nudge")["confirmation"], false);
    let own = common::token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["editor"]).await;
    let schema = app.get(format!("{BEARER}/schema")).token(&own).await.json();
    assert_eq!(schema["actor"]["access_mode"], "full");
    assert!(schema["actor"]["on_behalf_of"].is_null());

    // The audit log filters by the person an agent acted for.
    let draft = common::article(&app, "Mine", "draft").await;
    pending(
        run_on(&app, &minted.acting, "purge", draft.id)
            .await
            .expect("requested"),
    );
    let admin = common::token(&app, "user:900", ActorKind::Human, &["admin"]).await;
    let rows = app
        .get(format!("{BEARER}/audit?on_behalf_of=user:{}", ada.id))
        .token(&admin)
        .await;
    assert_eq!(rows.status(), 200, "{}", rows.text());
    let data = rows.json()["data"].as_array().cloned().unwrap_or_default();
    assert!(!data.is_empty(), "{}", rows.text());
    assert!(
        data.iter()
            .all(|row| row["on_behalf_of"] == json!(format!("user:{}", ada.id)))
    );
    let none = app
        .get(format!("{BEARER}/audit?on_behalf_of=user:0"))
        .token(&admin)
        .await;
    assert_eq!(none.json()["data"], json!([]), "{}", none.text());
}

/// A delete that would wait runs later as the agent's live token, so an actor without one is
/// refused, and its dry run says the same.
#[laravel::test(app = app)]
async fn a_held_deletes_dry_run_needs_the_live_token_too(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let article = common::article(&app, "Kept", "draft").await;
    let key = article.id.to_string();
    let (dry, real) = app
        .scope(async move || {
            let mut actor = Actor::agent(format!("agent:user:{}/loose", ada.id))
                .roles(["admin"])
                .on_behalf_of(format!("user:{}", ada.id));
            actor.access_mode = AccessMode::Standard;
            let acting = backroom::panel().await?.acting_as(actor);
            let articles = acting.resource("articles");
            Ok::<_, BackroomError>((
                articles.delete_dry_run(&key, None).await.map(|_| ()),
                articles.delete(&key).await.map(|_| ()),
            ))
        })
        .await
        .expect("ran");
    for refused in [dry, real] {
        assert!(refused.as_ref().is_err_and(BackroomError::is_forbidden), "{refused:?}");
    }
    assert!(article_exists(&app, article.id).await);
}

/// A token for a person's agent that names no mode asks before what can't be undone, unless it only
/// reads; one that says both is contradictory.
#[laravel::test(app = app)]
async fn a_read_only_delegated_token_stays_read_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let plain = mint(&app, Token::delegated(ada.id, "plain").role("editor"))
        .await
        .expect("minted");
    assert_eq!(plain.record.access_mode, AccessMode::Standard);
    let reader = mint(&app, Token::delegated(ada.id, "reader").role("editor").read_only())
        .await
        .expect("minted");
    assert_eq!(reader.record.access_mode, AccessMode::ReadOnly);
    for mode in [AccessMode::Standard, AccessMode::Full] {
        let both = Token::delegated(ada.id, "both").role("editor").read_only().mode(mode);
        let refused = mint(&app, both).await.expect_err("contradictory");
        assert_eq!(refused.status().as_u16(), 422, "{refused:?}");
    }
}
