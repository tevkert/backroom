//! The public kernel API for apps, seeders, and tests: act as a person, a token, or a trusted
//! actor, through the same checks, audit rows, and approvals as the API and MCP.
//!
//! ```ignore
//! let panel = backroom::panel().await?;
//! let ada = panel.user(1).await?.via(Surface::Web);
//! let bot = panel.mint(Token::agent("moderator-agent").role("moderator")).await?.acting;
//! bot.update(&draft).set(Article::body, "Edited.").send().await?;
//! let receipt = bot.run(publish, &draft, NoInput {}).await?.pending()?;
//! ada.approve(&receipt, Some("Looks good.")).await?;
//! ```
//!
//! An [`Acting`] never acts on a stale identity: before every operation a session user is
//! re-resolved through the actor resolver and a token is re-read (revoked or expired is `401`).
//! Every call goes through `enforce::*` or `approvals::*`; there is no bypass.

use std::marker::PhantomData;

use futures::future::BoxFuture;

use laravel::model::{Column, Model};
use laravel::time::{Span, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::action::{ActionResponse, ModelAction};
use crate::approvals::{self, ActionOutcome, ActionRequest, ApprovalReceipt, ApprovalView, InboxPage};
use crate::audit::{self, AuditLog, AuditQuery, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::policy::ColumnArg;
use crate::resource::{ListPage, Row};
use crate::runs::{self, RunPage, RunQuery, RunReceipt, RunView};
use crate::security::enforce::{self, ListRequest, RecordResponse, Written};
use crate::security::tokens::{self, MintRequest, TokenRecord};
use crate::{PanelRuntime, human_actor_id};

/// The default panel, for application code: `backroom::panel().await?` (`main`, or
/// the first panel added when none is `main`).
///
/// # Errors
///
/// When no backroom panel is registered in the application.
pub async fn panel() -> BackroomResult<PanelRuntime> {
    Ok(crate::panels::registry().await?.default_panel().clone())
}

/// The panel `id`: `backroom::panel_named("support").await?`. Inside a widget, hook or page,
/// `backroom::panel_named(ctx.panel())` is the panel it runs in.
///
/// # Errors
///
/// `NotFound` for an id no panel has, or when no backroom panel is registered.
pub async fn panel_named(id: &str) -> BackroomResult<PanelRuntime> {
    crate::panels::runtime(id).await
}

/// A token to mint: `Token::agent("moderator-agent").role("moderator").expires_in(90.days())`.
#[derive(Clone, Debug)]
pub struct Token {
    actor_id: String,
    kind: ActorKind,
    roles: Vec<String>,
    read_only: bool,
    mode: Option<crate::AccessMode>,
    on_behalf_of: Option<String>,
    expires: Option<Expiry>,
    name: Option<String>,
    claims: crate::claims::Claims,
}

#[derive(Clone, Debug)]
enum Expiry {
    In(Span),
    At(Timestamp),
}

impl Token {
    fn new(actor_id: String, kind: ActorKind) -> Self {
        Self {
            actor_id,
            kind,
            roles: Vec::new(),
            read_only: false,
            mode: None,
            on_behalf_of: None,
            expires: None,
            name: None,
            claims: crate::claims::Claims::new(),
        }
    }

    /// A token for the AI agent `name` (`agent:<name>`).
    pub fn agent(name: impl Into<String>) -> Self {
        Self::new(format!("agent:{}", name.into()), ActorKind::Agent)
    }

    /// A token for the automated service `name` (`service:<name>`).
    pub fn service(name: impl Into<String>) -> Self {
        Self::new(format!("service:{}", name.into()), ActorKind::Service)
    }

    /// A delegated token: the agent `label` acting for the session user `user_id`
    /// (`agent:user:<id>/<label>`), with that person's live roles (narrowed to the token's) and
    /// claims, under their live authority.
    pub fn delegated(user_id: impl Serialize, label: impl Into<String>) -> Self {
        let owner = human_actor_id(&serde_json::to_value(user_id).unwrap_or(Value::Null));
        let mut token = Self::new(format!("agent:{owner}/{}", label.into()), ActorKind::Agent);
        token.on_behalf_of = Some(owner);
        token
    }

    /// A token for the session user `user_id`, as the actor resolver sees them.
    pub fn human(user_id: impl Serialize) -> Self {
        let id = serde_json::to_value(user_id).unwrap_or(Value::Null);
        Self::new(human_actor_id(&id), ActorKind::Human)
    }

    /// Adds a role.
    #[must_use]
    pub fn role(mut self, role: impl Into<String>) -> Self {
        self.roles.push(role.into());
        self
    }

    /// Adds roles.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles.extend(roles.into_iter().map(Into::into));
        self
    }

    /// Makes the token read-only.
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// The token's access mode (by default `Standard` for a delegated token, which alone can have it,
    /// and `Full` for any other).
    #[must_use]
    pub const fn mode(mut self, mode: crate::AccessMode) -> Self {
        self.mode = Some(mode);
        self
    }

    /// Expires `span` after minting (on backroom's clock).
    #[must_use]
    pub fn expires_in(mut self, span: Span) -> Self {
        self.expires = Some(Expiry::In(span));
        self
    }

    /// Expires at `at`.
    #[must_use]
    pub fn expires_at(mut self, at: impl Into<Timestamp>) -> Self {
        self.expires = Some(Expiry::At(at.into()));
        self
    }

    /// The token's display name (default: the actor ID).
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Adds a claim that `owner`, `tenant` and `scope_with` rules read (`Actor::claim`).
    #[must_use]
    pub fn claim(mut self, name: impl Into<String>, value: impl Into<crate::claims::ClaimValue>) -> Self {
        self.claims.insert(name, value);
        self
    }

    fn request(self) -> BackroomResult<MintRequest> {
        let expires_at = match self.expires {
            None => None,
            Some(Expiry::At(at)) => Some(at),
            Some(Expiry::In(span)) => Some(
                crate::clock::now()
                    .checked_add(span)
                    .map_err(|error| BackroomError::invalid_field("expires_at", error.to_string()))?
                    .timestamp(),
            ),
        };
        Ok(MintRequest {
            name: self.name.unwrap_or_else(|| self.actor_id.clone()),
            actor_id: self.actor_id,
            actor_kind: self.kind,
            roles: self.roles,
            read_only: self.read_only,
            access_mode: self.mode,
            on_behalf_of: self.on_behalf_of,
            label: None,
            expires_at,
            claims: self.claims,
        })
    }
}

/// A freshly minted token: an [`Acting`] for it, the raw secret (shown once), and its record.
///
/// Not `Clone`: the secret moves once.
#[derive(Debug)]
#[non_exhaustive]
pub struct Minted {
    /// Acting with the token's live identity.
    pub acting: Acting,
    /// The raw `bkrm_…` secret ([`Secret::expose`](crate::Secret::expose) reads it).
    pub secret: crate::action::Secret,
    /// The stored record.
    pub record: TokenRecord,
}

/// Where an [`Acting`]'s identity comes from before each operation.
#[derive(Clone, Debug)]
enum Identity {
    /// A session user, re-resolved through the actor resolver.
    Session(Value),
    /// A token, re-read (inactive is `401`).
    Token(String),
    /// An actor the application built or authenticated itself (a token on it is re-read).
    Fixed(Actor),
}

/// A trusted actor as given, except one that acts for a person: that is what a delegated token of
/// theirs would be now, with only the roles they still hold, their claims, and read-only while
/// they are. Pages, widgets, notices and tenancy read those from the actor itself.
async fn fixed_actor(rt: &PanelRuntime, actor: &Actor) -> BackroomResult<Actor> {
    match &actor.on_behalf_of {
        None => Ok(actor.clone()),
        Some(owner) => {
            tokens::delegated_actor(rt, actor.id.clone(), owner, &actor.roles, None, actor.access_mode).await
        }
    }
}

/// The identity, as the token acts now ([`tokens::live_actor`]), with the mode it would act in
/// without its trip; or `401`.
async fn live_token(rt: &PanelRuntime, token_id: &str) -> BackroomResult<(Actor, crate::AccessMode)> {
    let token = tokens::find_on(rt.id(), token_id)
        .await?
        .ok_or(BackroomError::Unauthenticated)?;
    tokens::live_with_untripped(rt, &token).await
}

impl PanelRuntime {
    /// Acts as the session user `user_id` (the actor resolver decides their roles, now and before
    /// every operation). Surface `app` unless [`Acting::via`] says otherwise.
    ///
    /// # Errors
    ///
    /// `401` when the resolver refuses the user.
    pub async fn user(&self, user_id: impl Serialize) -> BackroomResult<Acting> {
        let user_id = serde_json::to_value(user_id)?;
        let actor = self.resolve_human(user_id.clone()).await?;
        Ok(Acting::new(self.clone(), Identity::Session(user_id), actor))
    }

    /// Acts as `actor`, as given: a trusted entry point for application code that built or
    /// authenticated the actor itself. A `token_id` on it is re-read before each operation,
    /// which then runs in the narrower of the token's access mode and `actor`'s. Every operation is
    /// `403` for an agent or a service that acts for nobody and holds one of the panel's admin roles.
    pub fn acting_as(&self, actor: Actor) -> Acting {
        Acting::new(self.clone(), Identity::Fixed(actor.clone()), actor)
    }

    /// Acts with `token`, read again before each operation.
    #[cfg(feature = "ai")]
    pub(crate) async fn acting_with(&self, token: &TokenRecord) -> BackroomResult<Acting> {
        let actor = tokens::live_actor(self, token).await?;
        Ok(Acting::new(self.clone(), Identity::Token(token.id.clone()), actor))
    }

    /// Mints a token from trusted application code (seeders, setup): recorded as `token.minted`
    /// by `system` on surface `app`, with `created_by_id` `system`.
    ///
    /// On a panel without a web path, a delegated token in `standard` mode is minted
    /// all the same, but its requests that need the owner's confirmation are refused: nobody can
    /// sign in to that panel to give it.
    ///
    /// # Errors
    ///
    /// A validation error, or the database's.
    pub async fn mint(&self, token: Token) -> BackroomResult<Minted> {
        let ctx = self
            .context(
                approvals::system_actor(),
                Surface::App,
                laravel::str::uuid7().to_string(),
            )
            .kernel();
        let (minted, actor) = tokens::mint_live(self, &ctx, tokens::Minter::Trusted, token.request()?).await?;
        Ok(Minted {
            acting: Acting::new(self.clone(), Identity::Token(minted.token.id.clone()), actor),
            secret: minted.secret,
            record: minted.token,
        })
    }

    /// Revokes a token from trusted application code, recorded as `token.revoked` by `system`.
    ///
    /// # Errors
    ///
    /// `404` for an unknown token, or the database's error.
    pub async fn revoke(&self, token_id: &str) -> BackroomResult<TokenRecord> {
        let ctx = self
            .context(
                approvals::system_actor(),
                Surface::App,
                laravel::str::uuid7().to_string(),
            )
            .kernel();
        tokens::revoke_audited(&ctx, self.admin_roles(), token_id, true).await
    }

    /// The one resource over model `M`.
    ///
    /// # Errors
    ///
    /// `Config` when no resource or several resources are registered for `M` (use
    /// [`Acting::resource`] with a slug then).
    pub fn resource_for<M: 'static>(&self) -> BackroomResult<&std::sync::Arc<dyn crate::ErasedResource>> {
        let model = std::any::TypeId::of::<M>();
        let found: Vec<&std::sync::Arc<dyn crate::ErasedResource>> = self
            .resources()
            .iter()
            .filter(|res| res.store().model_type() == Some(model))
            .collect();
        match found.as_slice() {
            [only] => Ok(only),
            [] => Err(BackroomError::Config(format!(
                "no resource is registered for `{}`",
                std::any::type_name::<M>()
            ))),
            several => Err(BackroomError::Config(format!(
                "several resources are registered for `{}` ({}); use `.resource(slug)`",
                std::any::type_name::<M>(),
                several.iter().map(|res| res.slug()).collect::<Vec<_>>().join(", ")
            ))),
        }
    }
}

/// [`Acting::tools`]: the agent tools for an acting actor, re-resolved on every `list` and `call`
/// (a revoked token is `401` before anything else).
///
/// Narrowing chooses which tools are offered; it is not a data boundary (the actor, its roles and
/// its scopes are unchanged). A narrowed-out tool answers as an unknown one (`404`).
#[derive(Clone, Debug)]
pub struct ActingTools<'a> {
    acting: &'a Acting,
    narrowing: crate::tools::Narrowing,
}

impl ActingTools<'_> {
    /// Only the tools of these resources; see [`crate::tools::Toolset::resources`].
    #[must_use]
    pub fn resources<S: Into<String>>(mut self, slugs: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.resources(slugs.into_iter().map(Into::into));
        self
    }

    /// Only the tools that neither write nor defer; see [`crate::tools::Toolset::read_only`].
    #[must_use]
    pub fn read_only(mut self) -> Self {
        self.narrowing.read_only();
        self
    }

    /// Only the tools named here, exactly, with no companion added; see
    /// [`crate::tools::Toolset::only`].
    #[must_use]
    pub fn only<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.narrowing.only(names.into_iter().map(Into::into));
        self
    }

    /// The tools the actor may use now, as MCP lists them (narrowed).
    ///
    /// # Errors
    ///
    /// `401` when the actor is no longer active; `422` for a narrowing that names no resource or
    /// no tool, or leaves nothing to choose.
    pub async fn list(&self) -> BackroomResult<Vec<crate::tools::ToolSpec>> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(&ctx, Box::pin(async { Box::pin(self.toolset(&ctx).list()).await }))
            .await
    }

    /// Calls the tool `name` with `args` (a JSON object), as MCP would, on this `Acting`'s
    /// surface.
    ///
    /// # Errors
    ///
    /// `401` when the actor is no longer active; `422` when `args` isn't an object; then the
    /// tool's refusal, as MCP answers it in its error envelope. An unknown or narrowed-out tool is
    /// `404`, and so is a tool [`list`](Self::list) doesn't offer this actor, whatever refused it,
    /// so a refusal never tells that the tool exists; only a tool that a tripped guardrail alone
    /// keeps from it is `403` and says why. A file read's or an upload's `too_large` is an `Ok`
    /// output with [`ToolOutput::is_error`](crate::tools::ToolOutput::is_error).
    pub async fn call(&self, name: &str, args: Value) -> BackroomResult<crate::tools::ToolOutput> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    // The narrowing answers before the arguments are read: a tool it leaves out is a
                    // nonexistent one's `404`, whatever was sent.
                    if !self.narrowing.is_open() {
                        self.narrowing.check(&self.acting.rt)?;
                        if !self.narrowing.selects(name) {
                            return Err(BackroomError::NotFound);
                        }
                    }
                    let Value::Object(args) = args else {
                        return Err(BackroomError::invalid_field(
                            "arguments",
                            crate::i18n::msg!("tools.arguments_object"),
                        ));
                    };
                    Box::pin(self.toolset(&ctx).call(name, args)).await
                }),
            )
            .await
    }

    /// These tools for a [`laravel::ai`] agent: attach the bridge to a prompt and the agent works
    /// in the panel under this token, as an MCP client would.
    ///
    /// # Errors
    ///
    /// `401` when the token is no longer active; `403` for a person or an actor without a token;
    /// then as [`list`](Self::list).
    #[cfg(feature = "ai")]
    pub async fn ai(&self) -> BackroomResult<crate::ai::AiBridge> {
        crate::ai::AiBridge::new(self.acting.clone(), self.narrowing.clone()).await
    }

    /// These tools under `narrowing`.
    #[cfg(feature = "ai")]
    pub(crate) fn narrowed(mut self, narrowing: crate::tools::Narrowing) -> Self {
        self.narrowing = narrowing;
        self
    }

    fn toolset<'t>(&'t self, ctx: &'t AdminContext) -> crate::tools::Toolset<'t> {
        crate::tools::Toolset::new(&self.acting.rt, ctx)
            .in_process()
            .narrowed(self.narrowing.clone())
    }
}

/// Kernel calls as one actor. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Acting {
    rt: PanelRuntime,
    surface: Surface,
    trace: Option<String>,
    identity: Identity,
    actor: Actor,
    /// The most it does whatever its token may ([`Acting::at_most`]).
    ceiling: Option<crate::AccessMode>,
}

impl Acting {
    fn new(rt: PanelRuntime, identity: Identity, actor: Actor) -> Self {
        Self {
            rt,
            surface: Surface::App,
            trace: None,
            identity,
            actor,
            ceiling: None,
        }
    }

    /// Holds these calls to `mode`, also when the token may do more. A request that waits and a
    /// queued run don't carry it: they were asked for within it.
    #[cfg(feature = "ai")]
    pub(crate) fn at_most(mut self, mode: crate::AccessMode) -> Self {
        self.actor.access_mode = self.actor.access_mode.min(mode);
        self.ceiling = Some(mode);
        self
    }

    /// Records calls as arriving through `surface` (default `app`).
    #[must_use]
    pub const fn via(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }

    /// [`trace`](Self::trace), unless the caller set one.
    #[cfg(feature = "ai")]
    pub(crate) fn trace_if_none(mut self, id: impl FnOnce() -> String) -> Self {
        self.trace.get_or_insert_with(id);
        self
    }

    /// Tags every call's audit rows with trace `id` (default: a fresh ID per call).
    #[must_use]
    pub fn trace(mut self, id: impl Into<String>) -> Self {
        self.trace = Some(id.into());
        self
    }

    /// The actor as resolved when this `Acting` was made.
    pub const fn actor(&self) -> &Actor {
        &self.actor
    }

    /// The panel.
    pub const fn panel(&self) -> &PanelRuntime {
        &self.rt
    }

    /// The agent tools in-process: the tools MCP offers this actor, listed and called
    /// with the same checks, with no HTTP. Narrow them with [`ActingTools::resources`],
    /// [`ActingTools::read_only`] and [`ActingTools::only`] before handing them to a job or a model.
    ///
    /// ```ignore
    /// let tools = bot.tools().resources(["articles"]).read_only();
    /// let specs = tools.list().await?;
    /// let out = tools.call("articles_list", json!({ "filters": { "status": { "eq": "draft" } } })).await?;
    /// ```
    #[must_use]
    pub fn tools(&self) -> ActingTools<'_> {
        ActingTools {
            acting: self,
            narrowing: crate::tools::Narrowing::default(),
        }
    }

    /// A context for the actor as it is now (re-resolved: session users through the actor
    /// resolver, tokens re-read).
    ///
    /// # Errors
    ///
    /// `401` when the user is refused or the token is no longer active.
    pub async fn context(&self) -> BackroomResult<AdminContext> {
        // The mode the actor would have if its token weren't tripped, when it acts with one.
        let mut untripped = None;
        let mut actor = match &self.identity {
            Identity::Session(user_id) => self.rt.resolve_human(user_id.clone()).await?,
            Identity::Token(token_id) => {
                let (live, mode) = live_token(&self.rt, token_id).await?;
                untripped = Some(mode);
                live
            }
            // The reserved namespace holds for a trusted actor too.
            Identity::Fixed(actor) if let Some(refusal) = tokens::reserved_actor_refusal(actor) => {
                return Err(refusal);
            }
            // So does the rule that a bot acting for nobody is never an admin.
            Identity::Fixed(actor)
                if tokens::bot_admin_role(
                    actor.kind,
                    actor.on_behalf_of.as_deref(),
                    &actor.roles,
                    self.rt.admin_roles(),
                )
                .is_some() =>
            {
                return Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.bot_admin_role")));
            }
            Identity::Fixed(actor) => match &actor.token_id {
                // An actor held below its token's mode stays there.
                Some(token_id) => {
                    let (mut live, mode) = live_token(&self.rt, token_id).await?;
                    live.access_mode = live.access_mode.min(actor.access_mode);
                    untripped = Some(mode.min(actor.access_mode));
                    live
                }
                None => fixed_actor(&self.rt, actor).await?,
            },
        };
        if let Some(ceiling) = self.ceiling {
            actor.access_mode = actor.access_mode.min(ceiling);
            untripped = untripped.map(|mode| mode.min(ceiling));
        }
        // Only an agent of a person's asks someone to confirm. Checked on the actor every rule above
        // made: a token re-read here may act for nobody where the actor it came with named an owner.
        if actor.access_mode == crate::AccessMode::Standard && actor.on_behalf_of.is_none() {
            return Err(BackroomError::Forbidden(crate::i18n::msg!("rule.token_mode_delegated")));
        }
        let trace = self.trace.clone().unwrap_or_else(|| laravel::str::uuid7().to_string());
        let mut ctx = self.rt.context(actor, self.surface, trace);
        if let Some(mode) = untripped {
            ctx = ctx.untripped_as(mode);
        }
        ctx.callers_language = true;
        Ok(ctx)
    }

    /// Runs `work` as a call's boundary: a refusal (`403`) it ends in counts against the
    /// panel's `denied_burst` once, unless an outer boundary (a request) counts it.
    ///
    /// `work` comes boxed as a trait object, so an app's future over this call stays shallow
    /// enough for the compiler to prove it `Send`.
    async fn counted<T>(&self, ctx: &AdminContext, work: BoxFuture<'_, BackroomResult<T>>) -> BackroomResult<T> {
        let (result, refused) = crate::guardrails::bounded(work).await;
        if refused {
            crate::guardrails::charge_refusal(&self.rt, ctx).await;
        }
        result
    }

    fn slug_of<M: 'static>(&self) -> BackroomResult<String> {
        Ok(self.rt.resource_for::<M>()?.slug().to_owned())
    }

    /// One record of `M`'s resource, with labels, version, and actions.
    ///
    /// # Errors
    ///
    /// As `GET /resources/{slug}/records/{id}`.
    pub async fn get<M: Model>(&self, key: impl Serialize) -> BackroomResult<RecordResponse> {
        let ctx = self.context().await?;
        let slug = self.slug_of::<M>()?;
        let id = key_text(&serde_json::to_value(key)?);
        self.counted(
            &ctx,
            Box::pin(async { enforce::get_labelled(&self.rt, &ctx, &slug, &id).await }),
        )
        .await
    }

    /// Starts a create on `M`'s resource: `.set(col, value)…`, then `.send()`.
    pub fn create<M: Model>(&self) -> WriteBuilder<'_, M> {
        WriteBuilder {
            acting: self,
            id: None,
            data: Row::new(),
            version: None,
            key: None,
            _model: PhantomData,
        }
    }

    /// Starts an update of `record`: `.set(col, value)…`, optionally `.if_version(v)`, then
    /// `.send()`.
    pub fn update<M: Model>(&self, record: &M) -> WriteBuilder<'_, M> {
        WriteBuilder {
            acting: self,
            id: Some(model_key(record)),
            data: Row::new(),
            version: None,
            key: None,
            _model: PhantomData,
        }
    }

    /// Starts a delete of `record` (a move to trash on a soft-deleting resource).
    pub fn delete<M: Model>(&self, record: &M) -> DeleteBuilder<'_, M> {
        DeleteBuilder {
            acting: self,
            id: model_key(record),
            version: None,
            key: None,
            reason: None,
            _model: PhantomData,
        }
    }

    /// Starts a move of the row `key` of the reorderable resource `slug`: `.after(k)`,
    /// `.before(k)`, `.top()` or `.bottom()`, optionally `.if_version(v)`, then `.send()`.
    pub fn reorder(&self, slug: impl Into<String>, key: impl Serialize) -> ReorderBuilder<'_> {
        ReorderBuilder {
            acting: self,
            slug: slug.into(),
            id: serde_json::to_value(key).map(|key| key_text(&key)).unwrap_or_default(),
            place: None,
            version: None,
        }
    }

    /// Runs (or requests approval for) `action` on `targets` with `input`. A conditional input
    /// (`visible_when`) that is `None` is left out of the request. To say why you ask, or to send a
    /// key, build an [`ActionRequest`] and pass it to
    /// [`resource(slug).run(..)`](ResourceHandle::run).
    ///
    /// # Errors
    ///
    /// As `POST /resources/{slug}/actions/{name}`.
    pub async fn run<A, M>(
        &self,
        action: A,
        targets: impl IntoTargets<M>,
        input: A::Input,
    ) -> BackroomResult<ActionOutcome>
    where
        A: ModelAction<M>,
        A::Input: Serialize,
        M: 'static,
    {
        let mut input = serde_json::to_value(input)?;
        // A typed `None` and an omitted key are the same value, so a conditional
        // input that serializes to `null` is left out rather than counted as submitted.
        if let Some(object) = input.as_object_mut() {
            for (name, _) in action.input_conditions() {
                if object.get(name).is_some_and(Value::is_null) {
                    object.remove(name);
                }
            }
        }
        let request = ActionRequest {
            target_ids: targets.into_target_ids(),
            input,
            ..ActionRequest::default()
        };
        self.run_named::<M>(action.name(), request).await
    }

    /// What running action `name` on resource `slug` with `request` would do now, as
    /// the action route's dry run: the run's checks, with nothing audited, stored, or locked.
    ///
    /// # Errors
    ///
    /// The error the run would answer.
    pub async fn dry_run(&self, slug: &str, name: &str, request: ActionRequest) -> BackroomResult<approvals::DryRun> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async { approvals::dry_run(&self.rt, &ctx, slug, name, request).await }),
        )
        .await
    }

    /// Sends `notice` as this actor: an agent or service holding a `from` role of the
    /// panel's [`agent_notifications`](crate::BackroomPanel::agent_notifications) opt-in, to its
    /// `to` roles only, linking only records and lists it can see, within its hourly limit. The
    /// sender is recorded and shown, and the send is audited (`notification.sent`). Returns the
    /// notice's ID.
    ///
    /// # Errors
    ///
    /// As `POST /notifications`: `403` for people, read-only actors and senders outside the
    /// opt-in, a role outside `to`, or a link to something the sender can't see; `422` for an
    /// invalid notice, a person as a recipient, or an `external` / `path` link; `429
    /// rate_limited`.
    pub async fn notify(&self, notice: crate::notify::Notice) -> BackroomResult<String> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async { crate::notify::send_as(&self.rt, &ctx, notice).await }),
        )
        .await
    }

    async fn run_named<M: 'static>(&self, name: &str, request: ActionRequest) -> BackroomResult<ActionOutcome> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async {
                let slug = self.slug_of::<M>()?;
                approvals::run_action(&self.rt, &ctx, &slug, name, request).await
            }),
        )
        .await
    }

    /// Restores `targets` from trash (`@restore`).
    ///
    /// # Errors
    ///
    /// As the action route.
    pub async fn restore<M: 'static>(&self, targets: impl IntoTargets<M>) -> BackroomResult<ActionOutcome> {
        let request = ActionRequest {
            target_ids: targets.into_target_ids(),
            ..ActionRequest::default()
        };
        self.run_named::<M>(crate::lifecycle::RESTORE, request).await
    }

    /// Deletes `targets` in trash permanently (`@force_delete`; bots wait for an admin).
    ///
    /// # Errors
    ///
    /// As the action route.
    pub async fn force_delete<M: 'static>(&self, targets: impl IntoTargets<M>) -> BackroomResult<ActionOutcome> {
        let request = ActionRequest {
            target_ids: targets.into_target_ids(),
            ..ActionRequest::default()
        };
        self.run_named::<M>(crate::lifecycle::FORCE_DELETE, request).await
    }

    /// Approves a pending request (people only).
    ///
    /// # Errors
    ///
    /// As `POST /approvals/{id}/approve`.
    pub async fn approve(&self, approval: impl ApprovalRef, reason: Option<&str>) -> BackroomResult<ApprovalView> {
        let ctx = self.context().await?;
        let id = approval.approval_id().to_owned();
        self.counted(
            &ctx,
            Box::pin(async { approvals::approve(&self.rt, &ctx, &id, reason.map(str::to_owned)).await }),
        )
        .await
    }

    /// Rejects a pending request (people only).
    ///
    /// # Errors
    ///
    /// As `POST /approvals/{id}/reject`.
    pub async fn reject(&self, approval: impl ApprovalRef, reason: Option<&str>) -> BackroomResult<ApprovalView> {
        let ctx = self.context().await?;
        let id = approval.approval_id().to_owned();
        self.counted(
            &ctx,
            Box::pin(async { approvals::reject(&self.rt, &ctx, &id, reason.map(str::to_owned)).await }),
        )
        .await
    }

    /// Takes back a pending request this actor made, or one an agent made for this person.
    ///
    /// # Errors
    ///
    /// As `POST /approvals/{id}/withdraw`.
    pub async fn withdraw(&self, approval: impl ApprovalRef) -> BackroomResult<ApprovalView> {
        let ctx = self.context().await?;
        let id = approval.approval_id().to_owned();
        self.counted(&ctx, Box::pin(async { approvals::withdraw(&self.rt, &ctx, &id).await }))
            .await
    }

    /// The requests waiting for this actor's decision (the inbox's first page).
    ///
    /// # Errors
    ///
    /// As `GET /approvals?view=waiting`.
    pub async fn approvals(&self) -> BackroomResult<InboxPage> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async {
                let query = approvals::InboxQuery {
                    status: None,
                    resource: None,
                    record: None,
                    page: 1,
                    per_page: 25,
                };
                approvals::inbox(&self.rt, &ctx, approvals::InboxView::Waiting, query).await
            }),
        )
        .await
    }

    /// Runs as this actor sees them: `.runs().get(id)`, `.list(query)`, `.wait(id, timeout)`,
    /// `.cancel(id)`.
    pub const fn runs(&self) -> RunsHandle<'_> {
        RunsHandle { acting: self }
    }

    /// Reads the audit log (human admins only): `.actor(&bot).outcome(Outcome::Denied).get()`.
    pub fn audit(&self) -> AuditBuilder<'_> {
        AuditBuilder {
            acting: self,
            query: AuditQuery::default(),
            since: None,
        }
    }

    /// Mints a token as this actor (human admins only; roles within the actor's own).
    ///
    /// On a panel without a web path, a delegated token in `standard` mode is minted
    /// all the same, but its requests that need the owner's confirmation are refused: nobody can
    /// sign in to that panel to give it.
    ///
    /// # Errors
    ///
    /// As `POST /tokens`.
    pub async fn mint(&self, token: Token) -> BackroomResult<Minted> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async {
                let admin_roles = self.rt.admin_roles();
                let (minted, actor) =
                    tokens::mint_live(&self.rt, &ctx, tokens::Minter::Admin(admin_roles), token.request()?).await?;
                Ok(Minted {
                    acting: Acting::new(self.rt.clone(), Identity::Token(minted.token.id.clone()), actor)
                        .via(self.surface),
                    secret: minted.secret,
                    record: minted.token,
                })
            }),
        )
        .await
    }

    /// Revokes a token as this actor (human admins only).
    ///
    /// # Errors
    ///
    /// As `DELETE /tokens/{id}`.
    pub async fn revoke(&self, token_id: &str) -> BackroomResult<TokenRecord> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async { tokens::revoke_audited(&ctx, self.rt.admin_roles(), token_id, false).await }),
        )
        .await
    }

    /// Clears a token's tripped guardrail as this actor, as `POST /tokens/{id}/clear-trip` does:
    /// the token's own mode comes back and the budgets that tripped it start over. Audited as
    /// `guardrail.cleared`.
    ///
    /// # Errors
    ///
    /// `404` for a token the actor may not see (another tenant's, or one it neither manages nor
    /// owns), `403` for an agent, a service, a read-only person or one viewing as someone, `409`
    /// for a token that isn't tripped.
    pub async fn clear_trip(&self, token_id: &str) -> BackroomResult<TokenRecord> {
        let ctx = self.context().await?;
        self.counted(
            &ctx,
            Box::pin(async { crate::guardrails::clear_trip(&self.rt, &ctx, token_id).await }),
        )
        .await
    }

    /// Who this actor is, as MCP `whoami` answers it: the actor, its own token, the request limits
    /// and, on a panel with guardrails, its trip and budgets as used now.
    ///
    /// # Errors
    ///
    /// `401` when the actor can't act now, or the database's error.
    pub async fn whoami(&self) -> BackroomResult<WhoAmI> {
        let ctx = self.context().await?;
        whoami_guarded(&self.rt, &ctx).await
    }

    /// Uploads `bytes` as `name` for the file field `slug.field`, as `POST /uploads` does: the
    /// receipt carries the single-use token a write sends as `{ "upload": token }`.
    ///
    /// # Errors
    ///
    /// `409` inside a database transaction (first: the reservation must be a real commit); then as
    /// `POST /uploads`: `404` for an unknown resource, `403` for a read-only actor or a field it
    /// can't write, `422` for an unknown field or a refused file, `429` without an ingress slot
    /// or over the hourly limit, `503` when the storage write runs out of time.
    pub async fn upload(
        &self,
        slug: &str,
        field: &str,
        name: &str,
        bytes: impl Into<bytes::Bytes>,
    ) -> BackroomResult<crate::files::UploadReceipt> {
        crate::files::refuse_inside_transaction().await?;
        let ctx = self.context().await?;
        let bytes: bytes::Bytes = bytes.into();
        self.counted(
            &ctx,
            Box::pin(async {
                let target = crate::files::authorize(&self.rt, &ctx, slug, field).await?;
                let admission = crate::files::admit(&self.rt, &ctx.actor)?;
                const PIECE: usize = 64 * 1024;
                let chunks: Vec<BackroomResult<bytes::Bytes>> = (0..bytes.len())
                    .step_by(PIECE)
                    .map(|at| Ok(bytes.slice(at..(at + PIECE).min(bytes.len()))))
                    .collect();
                Box::pin(crate::files::ingest(
                    &self.rt,
                    &ctx,
                    admission,
                    &target,
                    name,
                    futures::stream::iter(chunks),
                ))
                .await
            }),
        )
        .await
    }

    /// JSON calls on the resource `slug` (for resources without a typed model at hand).
    pub fn resource(&self, slug: impl Into<String>) -> ResourceHandle<'_> {
        ResourceHandle {
            acting: self,
            slug: slug.into(),
        }
    }
}

/// Runs as one actor sees them (the run-list contract of every surface).
#[derive(Clone, Copy, Debug)]
pub struct RunsHandle<'a> {
    acting: &'a Acting,
}

impl RunsHandle<'_> {
    /// One run (`404` when the actor may not see it).
    ///
    /// # Errors
    ///
    /// As `GET /runs/{id}`.
    pub async fn get(&self, run_id: &str) -> BackroomResult<RunView> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(&ctx, Box::pin(async { runs::get(&self.acting.rt, &ctx, run_id).await }))
            .await
    }

    /// A page of runs, newest first, metadata only.
    ///
    /// # Errors
    ///
    /// As `GET /runs`.
    pub async fn list(&self, query: RunQuery) -> BackroomResult<RunPage> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(&ctx, Box::pin(async { runs::list(&self.acting.rt, &ctx, query).await }))
            .await
    }

    /// Waits up to `timeout` for run `run_id` to end, and returns it as it is then (ended or not).
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get).
    pub async fn wait(&self, run_id: &str, timeout: std::time::Duration) -> BackroomResult<RunView> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let run = self.get(run_id).await?;
            if run.status.is_terminal() || std::time::Instant::now() >= deadline {
                return Ok(run);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// Cancels run `run_id`: a queued run ends at once, a running one stops at its next chunk or
    /// checkpoint.
    ///
    /// # Errors
    ///
    /// As `POST /runs/{id}/cancel`.
    pub async fn cancel(&self, run_id: &str) -> BackroomResult<RunView> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { runs::cancel(&self.acting.rt, &ctx, run_id).await }),
            )
            .await
    }
}

/// A key as the API writes it (`7`, `"a"` → `a`).
fn key_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn model_key<M: Model>(record: &M) -> String {
    M::META.key.get(record).to_string()
}

/// A typed create or update.
pub struct WriteBuilder<'a, M> {
    acting: &'a Acting,
    id: Option<String>,
    data: Row,
    version: Option<String>,
    key: Option<String>,
    _model: PhantomData<fn() -> M>,
}

impl<M: Model> WriteBuilder<'_, M> {
    /// Sets a column (another model's column doesn't compile).
    #[must_use]
    pub fn set<T>(mut self, column: Column<M, T>, value: impl ColumnArg<T>) -> Self {
        self.data.insert(column.name().to_owned(), value.into_json());
        self
    }

    /// Fails with `409 record_changed` unless the record still has `version` (updates only).
    #[must_use]
    pub fn if_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Makes the create safe to retry (creates only): a send with the same key and the same
    /// values answers the record the first one created ([`Written::is_replayed`]), writing
    /// nothing and running no hook. As `Idempotency-Key` on `POST /resources/{slug}`. An update
    /// already guards its retries with [`if_version`](Self::if_version), so an update builder
    /// with a key fails with `422`.
    #[must_use]
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    // A file field set from an upload's receipt.
    /// Sets the file field `column` to the file `receipt` names (from [`Acting::upload`]): the write
    /// consumes its single-use token. Only a `String` or `Option<String>` column
    /// compiles.
    #[must_use]
    pub fn file<T: crate::model_resource::FileColumn>(
        mut self,
        column: Column<M, T>,
        receipt: &crate::files::UploadReceipt,
    ) -> Self {
        self.data
            .insert(column.name().to_owned(), json!({ "upload": receipt.upload }));
        self
    }

    /// Sends the write.
    ///
    /// # Errors
    ///
    /// As `POST` / `PATCH /resources/{slug}`; `422` for an update with an
    /// [`idempotency_key`](Self::idempotency_key).
    pub async fn send(self) -> BackroomResult<Written> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    let slug = self.acting.slug_of::<M>()?;
                    match &self.id {
                        None => {
                            Box::pin(enforce::create_keyed(
                                &self.acting.rt,
                                &ctx,
                                &slug,
                                self.data,
                                self.key.as_deref(),
                            ))
                            .await
                        }
                        Some(_) if self.key.is_some() => Err(BackroomError::invalid_field(
                            "idempotency_key",
                            crate::i18n::msg!("rule.idempotency_key_update"),
                        )),
                        Some(id) => {
                            Box::pin(enforce::update(
                                &self.acting.rt,
                                &ctx,
                                &slug,
                                id,
                                self.data,
                                self.version.as_deref(),
                            ))
                            .await
                        }
                    }
                }),
            )
            .await
    }
}

/// A move of one row of a reorderable list ([`Acting::reorder`]).
pub struct ReorderBuilder<'a> {
    acting: &'a Acting,
    slug: String,
    id: String,
    place: Option<crate::reorder::Place>,
    version: Option<String>,
}

impl ReorderBuilder<'_> {
    /// Puts the row right after the row `key`.
    #[must_use]
    pub fn after(mut self, key: impl Serialize) -> Self {
        let key = serde_json::to_value(key).map(|key| key_text(&key)).unwrap_or_default();
        self.place = Some(crate::reorder::Place::After(Some(key)));
        self
    }

    /// Puts the row right before the row `key`.
    #[must_use]
    pub fn before(mut self, key: impl Serialize) -> Self {
        let key = serde_json::to_value(key).map(|key| key_text(&key)).unwrap_or_default();
        self.place = Some(crate::reorder::Place::Before(Some(key)));
        self
    }

    /// Puts the row first in its partition.
    #[must_use]
    pub fn top(mut self) -> Self {
        self.place = Some(crate::reorder::Place::After(None));
        self
    }

    /// Puts the row last in its partition.
    #[must_use]
    pub fn bottom(mut self) -> Self {
        self.place = Some(crate::reorder::Place::Before(None));
        self
    }

    /// Fails with `409 record_changed` unless the moved row still has `version` (a move to where
    /// the row already is writes nothing and checks nothing).
    #[must_use]
    pub fn if_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Sends the move.
    ///
    /// # Errors
    ///
    /// As `PATCH /resources/{slug}/reorder`; `422` when no place was given.
    pub async fn send(self) -> BackroomResult<crate::reorder::Reordered> {
        let place = self
            .place
            .ok_or_else(|| BackroomError::invalid_field("after", crate::i18n::msg!("reorder.place")))?;
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::reorder(
                        &self.acting.rt,
                        &ctx,
                        &self.slug,
                        &self.id,
                        place,
                        self.version.as_deref(),
                    ))
                    .await
                }),
            )
            .await
    }
}

/// A typed delete.
pub struct DeleteBuilder<'a, M> {
    acting: &'a Acting,
    id: String,
    version: Option<String>,
    key: Option<String>,
    reason: Option<String>,
    _model: PhantomData<fn() -> M>,
}

impl<M: Model> DeleteBuilder<'_, M> {
    /// Fails with `409 record_changed` unless the record still has `version`.
    #[must_use]
    pub fn if_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Makes a delete that waits for the owner's confirmation idempotent.
    #[must_use]
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Why this actor asks, shown to the owner whose confirmation the delete waits for. Not kept
    /// when it deletes at once.
    #[must_use]
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Sends the delete: [`Deleted::Done`](enforce::Deleted::Done), or the receipt of
    /// the confirmation it waits for.
    ///
    /// # Errors
    ///
    /// As `DELETE /resources/{slug}/records/{id}`.
    pub async fn send(self) -> BackroomResult<enforce::Deleted> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    let slug = self.acting.slug_of::<M>()?;
                    let held = approvals::Held {
                        key: self.key.as_deref(),
                        reason: self.reason.as_deref(),
                    };
                    Box::pin(enforce::delete_held(
                        &self.acting.rt,
                        &ctx,
                        &slug,
                        &self.id,
                        self.version.as_deref(),
                        held,
                    ))
                    .await
                }),
            )
            .await
    }
}

/// The records an action runs on: `&record`, `&[records]`, `&vec`, `[&a, &b]`, [`Keys`], or `()`
/// for a standalone action.
pub trait IntoTargets<M> {
    /// The target IDs.
    fn into_target_ids(self) -> Vec<String>;
}

impl<M: Model> IntoTargets<M> for &M {
    fn into_target_ids(self) -> Vec<String> {
        vec![model_key(self)]
    }
}

impl<M: Model> IntoTargets<M> for &[M] {
    fn into_target_ids(self) -> Vec<String> {
        self.iter().map(model_key).collect()
    }
}

impl<M: Model> IntoTargets<M> for &Vec<M> {
    fn into_target_ids(self) -> Vec<String> {
        self.iter().map(model_key).collect()
    }
}

impl<M: Model, const N: usize> IntoTargets<M> for [&M; N] {
    fn into_target_ids(self) -> Vec<String> {
        self.iter().map(|record| model_key(*record)).collect()
    }
}

impl<M> IntoTargets<M> for () {
    fn into_target_ids(self) -> Vec<String> {
        Vec::new()
    }
}

/// Target keys of `M`.
pub struct Keys<M: Model>(pub Vec<M::Key>);

impl<M: Model> IntoTargets<M> for Keys<M> {
    fn into_target_ids(self) -> Vec<String> {
        self.0
            .iter()
            .map(|key| key_text(&serde_json::to_value(key).unwrap_or(Value::Null)))
            .collect()
    }
}

/// Something that names an approval: a receipt or its ID.
pub trait ApprovalRef {
    /// The approval's ID.
    fn approval_id(&self) -> &str;
}

impl ApprovalRef for &ApprovalReceipt {
    fn approval_id(&self) -> &str {
        &self.approval_id
    }
}

impl ApprovalRef for &str {
    fn approval_id(&self) -> &str {
        self
    }
}

impl ApprovalRef for &String {
    fn approval_id(&self) -> &str {
        self
    }
}

/// An audit query as the acting human admin.
pub struct AuditBuilder<'a> {
    acting: &'a Acting,
    query: AuditQuery,
    since: Option<Span>,
}

impl AuditBuilder<'_> {
    /// Only rows by `actor`.
    #[must_use]
    pub fn actor(mut self, actor: &Acting) -> Self {
        self.query.actor = Some(actor.actor.id.clone());
        self
    }

    /// Only rows about resource `slug`.
    #[must_use]
    pub fn resource(mut self, slug: impl Into<String>) -> Self {
        self.query.resource = Some(slug.into());
        self
    }

    /// Only rows about record `id` (with [`resource`](Self::resource)).
    #[must_use]
    pub fn record(mut self, id: impl Into<String>) -> Self {
        self.query.subject = Some(id.into());
        self
    }

    /// Only this event.
    #[must_use]
    pub fn event(mut self, event: impl Into<String>) -> Self {
        self.query.event = Some(event.into());
        self
    }

    /// Only this outcome (call again for more).
    #[must_use]
    pub fn outcome(mut self, outcome: Outcome) -> Self {
        self.query.outcomes.push(outcome);
        self
    }

    /// Only this trace.
    #[must_use]
    pub fn trace(mut self, trace: impl Into<String>) -> Self {
        self.query.trace = Some(trace.into());
        self
    }

    /// Only rows from the last `span`.
    #[must_use]
    pub const fn since(mut self, span: Span) -> Self {
        self.since = Some(span);
        self
    }

    /// Only rows in `[from, to)`.
    #[must_use]
    pub fn between(mut self, from: impl Into<Timestamp>, to: impl Into<Timestamp>) -> Self {
        self.query.from = Some(from.into());
        self.query.to = Some(to.into());
        self
    }

    /// Reads the page.
    ///
    /// # Errors
    ///
    /// `403` unless the actor is a human admin; as `GET /audit` otherwise.
    pub async fn get(mut self) -> BackroomResult<ListPage<AuditLog>> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    if let Some(span) = self.since {
                        let from = crate::clock::now()
                            .checked_sub(span)
                            .map_err(|error| BackroomError::invalid_field("from", error.to_string()))?;
                        self.query.from = Some(from.timestamp());
                    }
                    audit::list(&self.acting.rt, &ctx, self.query).await
                }),
            )
            .await
    }
}

/// JSON calls on one resource.
pub struct ResourceHandle<'a> {
    acting: &'a Acting,
    slug: String,
}

impl ResourceHandle<'_> {
    /// A page of records.
    ///
    /// # Errors
    ///
    /// As `GET /resources/{slug}`.
    pub async fn list(&self, request: ListRequest) -> BackroomResult<enforce::ListResponse> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { enforce::list_labelled(&self.acting.rt, &ctx, &self.slug, request).await }),
            )
            .await
    }

    /// One record.
    ///
    /// # Errors
    ///
    /// As `GET /resources/{slug}/records/{id}`.
    pub async fn get(&self, id: &str) -> BackroomResult<RecordResponse> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { enforce::get_labelled(&self.acting.rt, &ctx, &self.slug, id).await }),
            )
            .await
    }

    /// Creates a record from a JSON object.
    ///
    /// # Errors
    ///
    /// As `POST /resources/{slug}`; `422` for a body that isn't an object.
    pub async fn create(&self, data: Value) -> BackroomResult<Written> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { Box::pin(enforce::create(&self.acting.rt, &ctx, &self.slug, object(data)?)).await }),
            )
            .await
    }

    /// [`create`](Self::create) with an idempotency key: a retry with the same key and the same
    /// `data` answers the record the first call created ([`Written::is_replayed`]), writing
    /// nothing and running no hook. As `Idempotency-Key` on `POST /resources/{slug}`.
    ///
    /// # Errors
    ///
    /// As [`create`](Self::create); `422` for a key that isn't 1–128 characters or a resource
    /// whose store isn't atomic; `409 conflict` for a key already used with other data.
    pub async fn create_keyed(&self, data: Value, idempotency_key: impl Into<String>) -> BackroomResult<Written> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        let key = idempotency_key.into();
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::create_keyed(
                        &self.acting.rt,
                        &ctx,
                        &self.slug,
                        object(data)?,
                        Some(&key),
                    ))
                    .await
                }),
            )
            .await
    }

    /// Updates a record from a JSON object.
    ///
    /// # Errors
    ///
    /// As `PATCH /resources/{slug}/records/{id}`.
    pub async fn update(&self, id: &str, data: Value) -> BackroomResult<Written> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::update(
                        &self.acting.rt,
                        &ctx,
                        &self.slug,
                        id,
                        object(data)?,
                        None,
                    ))
                    .await
                }),
            )
            .await
    }

    /// Deletes a record.
    ///
    /// # Errors
    ///
    /// As `DELETE /resources/{slug}/records/{id}`.
    pub async fn delete(&self, id: &str) -> BackroomResult<enforce::Deleted> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { Box::pin(enforce::delete(&self.acting.rt, &ctx, &self.slug, id, None)).await }),
            )
            .await
    }

    /// What [`create`](Self::create) would write, writing nothing.
    ///
    /// # Errors
    ///
    /// As `POST /resources/{slug}/dry-run`.
    pub async fn create_dry_run(&self, data: Value) -> BackroomResult<crate::DryRun> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::create_dry_run(
                        &self.acting.rt,
                        &ctx,
                        &self.slug,
                        object(data)?,
                    ))
                    .await
                }),
            )
            .await
    }

    /// What [`update`](Self::update) would write, writing nothing; `expected` is the
    /// record's version, as `If-Match`.
    ///
    /// # Errors
    ///
    /// As `PATCH /resources/{slug}/records/{id}/dry-run`.
    pub async fn update_dry_run(&self, id: &str, data: Value, expected: Option<&str>) -> BackroomResult<crate::DryRun> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::update_dry_run(
                        &self.acting.rt,
                        &ctx,
                        &self.slug,
                        id,
                        object(data)?,
                        expected,
                    ))
                    .await
                }),
            )
            .await
    }

    /// What [`delete`](Self::delete) would do (move to trash, or wait for the owner),
    /// doing nothing.
    ///
    /// # Errors
    ///
    /// As `DELETE /resources/{slug}/records/{id}/dry-run`.
    pub async fn delete_dry_run(&self, id: &str, expected: Option<&str>) -> BackroomResult<crate::DryRun> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async {
                    Box::pin(enforce::delete_dry_run(&self.acting.rt, &ctx, &self.slug, id, expected)).await
                }),
            )
            .await
    }

    /// Runs an action by name.
    ///
    /// # Errors
    ///
    /// As the action route.
    pub async fn run(&self, action: &str, request: ActionRequest) -> BackroomResult<ActionOutcome> {
        let acting = self.acting;
        let ctx = acting.context().await?;
        acting
            .counted(
                &ctx,
                Box::pin(async { approvals::run_action(&self.acting.rt, &ctx, &self.slug, action, request).await }),
            )
            .await
    }

    /// Restores records by ID.
    ///
    /// # Errors
    ///
    /// As the action route.
    pub async fn restore(&self, ids: &[&str]) -> BackroomResult<ActionOutcome> {
        self.run(crate::lifecycle::RESTORE, ids_request(ids)).await
    }

    /// Deletes records in trash permanently by ID.
    ///
    /// # Errors
    ///
    /// As the action route.
    pub async fn force_delete(&self, ids: &[&str]) -> BackroomResult<ActionOutcome> {
        self.run(crate::lifecycle::FORCE_DELETE, ids_request(ids)).await
    }
}

fn ids_request(ids: &[&str]) -> ActionRequest {
    ActionRequest {
        target_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
        ..ActionRequest::default()
    }
}

fn object(data: Value) -> BackroomResult<Row> {
    match data {
        Value::Object(object) => Ok(object),
        _ => Err(BackroomError::invalid("A JSON object is required.")),
    }
}

impl ActionOutcome {
    /// The receipt of a request waiting for approval.
    ///
    /// # Errors
    ///
    /// `Conflict` when the action ran at once.
    pub fn pending(self) -> BackroomResult<ApprovalReceipt> {
        match self {
            Self::PendingApproval(receipt) => Ok(receipt),
            Self::Completed { .. } => Err(BackroomError::Conflict(
                "The action ran at once; it isn't waiting for approval."
                    .to_owned()
                    .into(),
            )),
            Self::Queued(receipt) => Err(BackroomError::Conflict(
                format!(
                    "The action was queued as run {}; it isn't waiting for approval.",
                    receipt.run_id
                )
                .into(),
            )),
        }
    }

    /// The receipt of a request queued as a run.
    ///
    /// # Errors
    ///
    /// `Conflict` when the action ran at once or is waiting for approval.
    pub fn queued(self) -> BackroomResult<RunReceipt> {
        match self {
            Self::Queued(receipt) => Ok(receipt),
            Self::Completed { .. } => Err(BackroomError::Conflict(
                "The action ran at once; it wasn't queued.".into(),
            )),
            Self::PendingApproval(receipt) => Err(BackroomError::Conflict(
                format!("The action is waiting for approval ({}).", receipt.approval_id).into(),
            )),
        }
    }

    /// The response of an action that ran.
    ///
    /// # Errors
    ///
    /// `Conflict` when it is waiting for approval.
    pub fn completed(self) -> BackroomResult<ActionResponse> {
        match self {
            Self::Completed { response } => Ok(response),
            Self::PendingApproval(receipt) => Err(BackroomError::Conflict(
                format!("The action is waiting for approval ({}).", receipt.approval_id).into(),
            )),
            Self::Queued(receipt) => Err(BackroomError::Conflict(
                format!("The action was queued as run {}.", receipt.run_id).into(),
            )),
        }
    }
}

/// Who is calling, their token, and the request limits: MCP `whoami`, the CLI `whoami`, and the
/// manifest's `actor.token` / `panel.limits`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WhoAmI {
    /// The actor.
    pub actor: WhoActor,
    /// The caller's own token, if a token authenticated it.
    pub token: Option<WhoToken>,
    /// The request limits.
    pub limits: Limits,
    /// The caller's guardrails, on a panel with them (MCP `whoami` and [`Acting::whoami`]
    /// only; the manifest leaves them out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrails: Option<crate::guardrails::GuardrailsView>,
}

/// The actor part of [`WhoAmI`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WhoActor {
    /// The actor ID.
    pub id: String,
    /// The kind.
    pub kind: ActorKind,
    /// The roles, sorted.
    pub roles: Vec<String>,
    /// Whether it may only read.
    pub read_only: bool,
    /// What it may do.
    pub access_mode: crate::AccessMode,
    /// The person a delegated agent acts for (`null` otherwise).
    pub on_behalf_of: Option<String>,
}

/// The token part of [`WhoAmI`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "The token a request came with (`backroom::acting::WhoToken`).",
        rename = "OwnToken"
    )
)]
#[non_exhaustive]
pub struct WhoToken {
    /// The token ID.
    pub id: String,
    /// Its name.
    pub name: String,
    /// When it expires.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub expires_at: Option<Timestamp>,
}

/// Request limits. Row caps are per resource (`resources[].totals.cap`, `resources[].export_limit`);
/// `per_resource` names those keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The panel's request limits (`backroom::acting::Limits`).")
)]
#[non_exhaustive]
pub struct Limits {
    /// The most targets one action call names.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "u64", description = "The most records one action runs on.")
    )]
    pub max_targets: usize,
    /// The most rows per list page.
    pub max_per_page: u64,
    /// The most global-search hits per resource.
    pub search_max_limit: u64,
    /// The per-resource manifest keys that hold row caps.
    pub per_resource: Vec<String>,
}

impl Limits {
    /// The panel's limits.
    pub fn current() -> Self {
        Self {
            max_targets: approvals::MAX_TARGETS,
            max_per_page: enforce::MAX_PER_PAGE,
            search_max_limit: enforce::SEARCH_MAX_LIMIT,
            per_resource: vec!["totals.cap".to_owned(), "export_limit".to_owned()],
        }
    }
}

/// `ctx`'s actor, its own token (one lookup), and the limits.
///
/// # Errors
///
/// The database's error.
pub async fn whoami(ctx: &AdminContext) -> BackroomResult<WhoAmI> {
    let token = match &ctx.actor.token_id {
        Some(id) => tokens::find_on(ctx.panel(), id).await?.map(|token| WhoToken {
            id: token.id,
            name: token.name,
            expires_at: token.expires_at,
        }),
        None => None,
    };
    let mut roles = ctx.actor.roles.clone();
    roles.sort();
    Ok(WhoAmI {
        actor: WhoActor {
            id: ctx.actor.id.clone(),
            kind: ctx.actor.kind,
            roles,
            read_only: ctx.actor.is_read_only(),
            access_mode: ctx.actor.access_mode,
            on_behalf_of: ctx.actor.on_behalf_of.clone(),
        },
        token,
        limits: Limits::current(),
        guardrails: None,
    })
}

/// [`whoami`] with the caller's guardrails, read fresh, on a panel that has them (or for a token
/// tripped before they were taken away).
pub(crate) async fn whoami_guarded(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<WhoAmI> {
    let mut who = whoami(ctx).await?;
    if rt.guardrails().is_some() || ctx.actor.token_id.is_some() {
        let view = crate::guardrails::trip_state(rt, ctx).await?;
        who.guardrails = (rt.guardrails().is_some() || view.tripped.is_some()).then_some(view);
    }
    Ok(who)
}

/// The manifest's `actor.token` and `panel.limits`.
pub(crate) async fn manifest_keys(ctx: &AdminContext) -> (Option<WhoToken>, Limits) {
    match whoami(ctx).await {
        Ok(who) => (who.token, who.limits),
        Err(_) => (None, Limits::current()),
    }
}
