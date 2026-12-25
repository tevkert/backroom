//! Request-independent admin context: who is acting, through which surface, and the error type
//! every surface maps onto the same JSON envelope.

use std::collections::BTreeMap;
use std::fmt;

use laravel::container::Container;
use laravel::http::{IntoResponse, Json, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The owner of an inspected hypothetical agent in `standard` mode. It isn't a
/// person's id (`user:…`), so it can't be minted, resolved or decoded as one, and only a symbolic
/// (inspect) context gives it an owner.
pub(crate) const HYPOTHETICAL_OWNER: &str = "inspect:owner";

/// Everything a resource, store, action, or widget may know about the caller.
///
/// It deliberately carries no HTTP `Request`, so the same code runs behind the session API, the
/// Bearer API, MCP, the CLI, and approval execution.
#[derive(Clone)]
pub struct AdminContext {
    /// The authenticated caller.
    pub actor: Actor,
    /// The surface the call arrived through.
    pub surface: Surface,
    /// The application container, for resolving services.
    pub app: Container,
    /// The request's `x-request-id` (or a generated ID for non-HTTP surfaces).
    pub trace_id: String,
    /// The targets an action run checked inside its transaction, for the typed loaders.
    action_targets: Option<crate::resource::CheckedTargets>,
    /// The queued run whose body this context runs (its `Progress` and fence), if any.
    run: Option<std::sync::Arc<crate::runs::RunHandle>>,
    /// The reservation the running action runs under, for its `CallKey`.
    call_key: Option<crate::action::CallKey>,
    /// The execution whose input files the running body may read.
    upload_binding: Option<std::sync::Arc<crate::files::action_upload::UploadBinding>>,
    /// Which records reads see on a soft-deleting resource (live ones by default).
    trashed: Trashed,
    /// The resolved language (`en` off the web surface).
    locale: std::sync::Arc<str>,
    /// The panel's languages (set by `PanelRuntime::context`), and the catalog of
    /// `locale` among them (`None`: English).
    languages: std::sync::Arc<crate::i18n::catalog::Languages>,
    catalog: Option<std::sync::Arc<crate::i18n::Catalog>>,
    /// Whether the app's own code made this context (`Acting`): what it starts keeps the language
    /// that code runs in, though `locale` is English.
    pub(crate) callers_language: bool,
    /// Who is really there, while impersonating (set only by the session middleware).
    impersonating: Option<std::sync::Arc<crate::impersonation::Impersonating>>,
    /// A hypothetical actor's context (built only by `inspect`): a dynamic rule that
    /// would apply counts as granted, and nothing reads rows.
    symbolic: bool,
    /// A context the kernel built for its own work (a sweep, a run's final audit). It sees
    /// every kernel record and takes any tenant it stamps from the record. Never inferred from an
    /// actor id or the surface.
    kernel: bool,
    /// The panel's settled tenancy (`None`: off), set by `PanelRuntime::context`.
    tenancy: crate::tenancy::SharedTenancy,
    /// The tenancy found later, for a context built before its panel started.
    late_tenancy: std::sync::OnceLock<std::sync::Arc<crate::tenancy::Settled>>,
    /// A call through `.read_only()` tools: the kernel refuses an action that would
    /// write or defer, where it decides approval and queueing.
    tool_ceiling: bool,
    /// The actor came from the panel's own session login (set only by the session
    /// middleware): never for Bearer tokens, request guards or `Acting`.
    verified_session: bool,
    /// Whether that session itself holds the login, rather than a guard that read the request.
    session_login: bool,
    /// The token whose guardrail trip is what holds the actor read-only: without it the token
    /// could write now. By id, so a context whose actor was swapped never answers for another's.
    held_by_trip: Option<std::sync::Arc<str>>,
    /// The owner's live actor, resolved once per context for the owner ceiling.
    owner_actor: std::sync::Arc<std::sync::Mutex<Option<Actor>>>,
    /// The panel this context acts in (the default panel for `AdminContext::new`).
    panel: std::sync::Arc<str>,
    /// The panel's clock, set by `PanelRuntime::context` (UTC otherwise).
    timezone: std::sync::Arc<jiff::tz::TimeZone>,
    pub(crate) form_anchor: Option<String>,
    pub(crate) form_day: std::sync::Arc<std::sync::OnceLock<jiff::civil::Date>>,
    /// Each per-actor aggregate filter built for this request, once, by field (and the
    /// actor it was built for), shared by the context's clones.
    aggregate_filters: std::sync::Arc<std::sync::Mutex<Vec<AggregateFilter>>>,
    /// The option providers this request ran, by key and actor.
    provided: std::sync::Arc<std::sync::Mutex<Vec<ProvidedChoices>>>,
    draft_memo: std::sync::Arc<std::sync::Mutex<Vec<ProvidedChoices>>>,
    /// Where the writes made with this context come from.
    origin: std::sync::Arc<WriteOrigin>,
    /// The parent resource whose inline field this context reaches a child through, if any.
    inline_parent: Option<std::sync::Arc<str>>,
}

/// Where a write comes from, as a hook sees it ([`AdminContext::write_origin`]): a CRUD call, an
/// action's body, or one row of an import. A hook that sends mail or webhooks per write can skip
/// them for an import's rows and send one digest from the import's `after_import` instead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteOrigin {
    /// A create or update through HTTP, MCP, the CLI or `Acting`.
    #[default]
    Direct,
    /// A write inside an action's body (immediate, queued or approved).
    Action {
        /// The action's name.
        name: String,
    },
    /// One row of an import's commit.
    Import {
        /// The commit run's id.
        run_id: String,
        /// The row's 1-based data record in the file.
        record: u64,
    },
}

impl WriteOrigin {
    /// Whether the write is one row of an import.
    pub const fn is_import(&self) -> bool {
        matches!(self, Self::Import { .. })
    }
}

/// One per-actor aggregate filter built for a request: the field (`slug.field`), the
/// actor it was built for, and the checked clause (`None`: the field is unavailable).
type ProvidedChoices = (String, Actor, std::sync::Arc<tokio::sync::OnceCell<Choices>>);

/// One provider's resolved choices.
type Choices = std::sync::Arc<Vec<crate::provider::Offered>>;

type AggregateFilter = (String, Actor, Option<crate::security::FilterExpr>);

/// Which records a read sees on a soft-deleting resource.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trashed {
    /// Live records only (the default everywhere).
    #[default]
    Without,
    /// Live and trashed records.
    With,
    /// Trashed records only.
    Only,
}

impl Trashed {
    /// Parses a `trashed=` value (`with` or `only`).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "with" => Some(Self::With),
            "only" => Some(Self::Only),
            _ => None,
        }
    }
}

impl fmt::Debug for AdminContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminContext")
            .field("actor", &self.actor)
            .field("surface", &self.surface)
            .field("trace_id", &self.trace_id)
            .finish_non_exhaustive()
    }
}

impl AdminContext {
    pub(crate) fn fresh_form(&self) -> Self {
        Self {
            // A reviewed day belongs to one submission. Only its entry point
            // passes it to the review check, never to hooks or nested writes.
            form_anchor: None,
            draft_memo: Default::default(),
            form_day: Default::default(),
            ..self.clone()
        }
    }

    pub(crate) async fn draft_choices<F, Fut>(&self, key: &str, run: F) -> BackroomResult<Choices>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = BackroomResult<Choices>>,
    {
        let cell = self.memo_cell(&self.draft_memo, key);
        cell.get_or_try_init(run).await.cloned()
    }
    pub(crate) fn check_form_bounds(&self, expr: &crate::security::FilterExpr) -> BackroomResult<()> {
        if expr.any_relative(&|day| {
            self.today()
                .checked_add(jiff::Span::new().days(i64::from(day.offset_days())))
                .and_then(|date| self.timezone().to_timestamp(date.at(0, 0, 0, 0)))
                .is_err()
        }) {
            return Err(BackroomError::invalid(crate::i18n::msg!("refusal.invalid_form_today")));
        }
        Ok(())
    }

    pub(crate) fn reviewed_day(&self, anchor: Option<&str>) -> BackroomResult<Option<Self>> {
        let Some(text) = anchor else { return Ok(None) };
        let invalid = || BackroomError::invalid(crate::i18n::msg!("refusal.invalid_form_today"));
        let day = text.parse::<jiff::civil::Date>().map_err(|_| invalid())?;
        if text.len() != 10 || day.to_string() != text {
            return Err(invalid());
        }
        if day == self.today() {
            return Ok(None);
        }
        let old = self.fresh_form();
        let _ = old.form_day.set(day);
        Ok(Some(old))
    }

    /// The panel's civil date, captured once for this form or write attempt.
    /// Use it for server values and hooks that must agree with the form's conditions.
    pub fn today(&self) -> jiff::civil::Date {
        *self.form_day.get_or_init(|| crate::metric::today_in(self.timezone()))
    }

    /// Builds a context for `actor` on `surface`.
    pub fn new(actor: Actor, surface: Surface, app: Container, trace_id: impl Into<String>) -> Self {
        // A context the app builds itself acts in the default panel.
        let panel = crate::panels::default_id(app.config());
        // The panel's tenancy, also for a context the app builds itself.
        let tenancy = crate::tenancy::of_app(app.config(), &panel);
        Self {
            actor,
            surface,
            app,
            trace_id: trace_id.into(),
            action_targets: None,
            run: None,
            call_key: None,
            upload_binding: None,
            trashed: Trashed::Without,
            locale: std::sync::Arc::from("en"),
            languages: std::sync::Arc::default(),
            catalog: None,
            callers_language: false,
            impersonating: None,
            symbolic: false,
            kernel: false,
            tenancy,
            late_tenancy: std::sync::OnceLock::new(),
            tool_ceiling: false,
            origin: std::sync::Arc::default(),
            inline_parent: None,
            verified_session: false,
            session_login: false,
            held_by_trip: None,
            owner_actor: std::sync::Arc::default(),
            panel,
            timezone: std::sync::Arc::new(jiff::tz::TimeZone::UTC),
            form_anchor: None,
            form_day: Default::default(),
            aggregate_filters: std::sync::Arc::default(),
            provided: std::sync::Arc::default(),
            draft_memo: Default::default(),
        }
    }

    /// The choices already resolved under `key` for this request and actor (`None`
    /// when no provider ran, or one is running).
    pub(crate) fn provided_now(&self, key: &str) -> Option<Choices> {
        self.provided_cell(key).get().cloned()
    }

    /// The memo cell of the provider under `key` for this actor, made on first ask. The map's lock
    /// is held only to find or add the cell, never while a provider runs.
    fn provided_cell(&self, key: &str) -> std::sync::Arc<tokio::sync::OnceCell<Choices>> {
        self.memo_cell(&self.provided, key)
    }
    fn memo_cell(
        &self,
        memo: &std::sync::Mutex<Vec<ProvidedChoices>>,
        key: &str,
    ) -> std::sync::Arc<tokio::sync::OnceCell<Choices>> {
        let mut provided = memo.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, _, cell)) = provided
            .iter()
            .find(|(name, actor, _)| name == key && *actor == self.actor)
        {
            return cell.clone();
        }
        let cell = std::sync::Arc::default();
        provided.push((key.to_owned(), self.actor.clone(), std::sync::Arc::clone(&cell)));
        cell
    }

    /// The choices of the option provider under `key` for this request, run by `run`
    /// the first time any clone of the context asks (concurrent askers of the same key wait for
    /// that one run; a provider may ask another). An error isn't kept: it ends the request.
    pub(crate) async fn provided<F, Fut>(&self, key: &str, run: F) -> BackroomResult<Choices>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = BackroomResult<Choices>>,
    {
        self.provided_cell(key).get_or_try_init(run).await.cloned()
    }

    /// The per-actor filter of the aggregate field `field` (`slug.field`) for this
    /// request: built and checked by `build` the first time any clone of the context asks for it,
    /// and kept for the rest of the request. A context whose actor changed builds its own.
    pub(crate) fn aggregate_filter(
        &self,
        field: &str,
        build: impl FnOnce() -> Option<crate::security::FilterExpr>,
    ) -> Option<crate::security::FilterExpr> {
        let mut built = self
            .aggregate_filters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, _, clause)) = built
            .iter()
            .find(|(name, actor, _)| name == field && *actor == self.actor)
        {
            return clause.clone();
        }
        // Built under the lock, so concurrent readers of one request wait for the one build.
        let clause = build();
        built.push((field.to_owned(), self.actor.clone(), clause.clone()));
        clause
    }

    /// The id of the panel this context acts in.
    pub fn panel(&self) -> &str {
        &self.panel
    }

    /// The clock of the panel this context acts in.
    pub(crate) fn timezone(&self) -> &jiff::tz::TimeZone {
        &self.timezone
    }

    /// The clock's IANA name (`UTC` when it has none, which boot refuses for a panel).
    pub(crate) fn timezone_name(&self) -> &str {
        self.timezone.iana_name().unwrap_or("UTC")
    }

    /// This context on `tz` (set by `PanelRuntime::context`).
    #[must_use]
    pub(crate) fn on_clock(mut self, tz: &jiff::tz::TimeZone) -> Self {
        self.timezone = std::sync::Arc::new(tz.clone());
        self
    }

    /// This context, in panel `panel` (set by `PanelRuntime::context`).
    pub(crate) fn in_panel(mut self, panel: &str) -> Self {
        if &*self.panel != panel {
            self.panel = std::sync::Arc::from(panel);
        }
        self
    }

    /// The runtime of this context's panel.
    pub(crate) async fn runtime(&self) -> BackroomResult<crate::PanelRuntime> {
        crate::panels::runtime(&self.panel).await
    }

    /// Whether the owner ceiling applies: a delegated token, or a person's own token.
    pub(crate) fn has_owner_ceiling(&self) -> bool {
        self.actor.on_behalf_of.is_some() || (self.actor.kind == ActorKind::Human && self.actor.token_id.is_some())
    }

    /// This context, acting as the owner's live actor (full live roles, human kind, live
    /// claims), for the owner ceiling. `None` when the ceiling doesn't apply. Fails closed when
    /// the owner no longer resolves.
    pub(crate) async fn owner_context(&self) -> BackroomResult<Option<Self>> {
        if !self.has_owner_ceiling() {
            return Ok(None);
        }
        let owner_id = self.actor.owner_id().ok_or(BackroomError::Unauthenticated)?.to_owned();
        if owner_id == HYPOTHETICAL_OWNER {
            // Only an inspected hypothetical agent has it; anywhere else it is no one.
            if !self.symbolic {
                return Err(BackroomError::Unauthenticated);
            }
            *self
                .owner_actor
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(self.hypothetical_owner().actor);
            return Ok(self.cached_owner().flatten());
        }
        if let Some(ctx) = self.cached_owner().flatten() {
            return Ok(Some(ctx));
        }
        let user_id = crate::parse_human_actor_id(&owner_id).ok_or(BackroomError::Unauthenticated)?;
        let rt = self.runtime().await.map_err(|_| BackroomError::Unauthenticated)?;
        let owner = rt.resolve_human(user_id).await?;
        if owner.id != owner_id {
            return Err(BackroomError::Unauthenticated);
        }
        *self
            .owner_actor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(owner);
        Ok(self.cached_owner().flatten())
    }

    /// [`owner_context`](Self::owner_context) from what it already resolved, for the synchronous
    /// checks after authorization (`can_run`, the approval policy): `Some(None)` when the ceiling
    /// doesn't apply, `None` when it does but the owner wasn't resolved for this actor yet.
    pub(crate) fn cached_owner(&self) -> Option<Option<Self>> {
        if !self.has_owner_ceiling() {
            return Some(None);
        }
        let owner_id = self.actor.owner_id()?;
        let hypothetical = owner_id == HYPOTHETICAL_OWNER;
        // Checked before the cache: a concrete clone of a symbolic context shares it.
        if hypothetical && !self.symbolic {
            return None;
        }
        let cached = self
            .owner_actor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .filter(|owner| owner.id == owner_id);
        let owner = match cached {
            Some(owner) => owner,
            // Made up, so it needs no resolving.
            None if hypothetical => return Some(Some(self.hypothetical_owner())),
            None => return None,
        };
        let mut ctx = self.clone();
        ctx.actor = owner;
        ctx.owner_actor = std::sync::Arc::default();
        Some(Some(ctx))
    }

    /// The owner as an explanation names it: "the owner `user:7`", or the hypothetical owner of an
    /// inspected agent.
    pub(crate) fn owner_label(&self) -> String {
        match self.actor.on_behalf_of.as_deref() {
            Some(HYPOTHETICAL_OWNER) => "the hypothetical owner (same roles)".to_owned(),
            Some(owner) => format!("the owner `{owner}`"),
            None => format!("the owner `{}`", self.actor.id),
        }
    }

    /// The person an inspected hypothetical delegated agent acts for: its roles and claims, in
    /// full mode, so the owner ceiling keeps what the agent has.
    fn hypothetical_owner(&self) -> Self {
        let mut ctx = self.clone();
        ctx.actor = Actor {
            id: HYPOTHETICAL_OWNER.to_owned(),
            kind: ActorKind::Human,
            roles: self.actor.roles.clone(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: self.actor.claims.clone(),
        };
        ctx.owner_actor = std::sync::Arc::default();
        ctx
    }

    /// The impersonation this context runs under, if any: `actor` is the person, and
    /// [`Impersonating::impersonator`](crate::impersonation::Impersonating) the admin.
    pub fn impersonating(&self) -> Option<&crate::impersonation::Impersonating> {
        self.impersonating.as_deref()
    }

    /// The requester an idempotency key belongs to, as `(kind, id)`: the actor, or while
    /// impersonating that impersonation (`("impersonation", <row id>)`, a kind no actor has), so
    /// receipts never cross between the person's own session and an impersonation, or between
    /// impersonations.
    pub(crate) fn ledger_requester(&self) -> (&str, &str) {
        self.impersonating()
            .map_or((self.actor.kind.as_str(), self.actor.id.as_str()), |live| {
                ("impersonation", live.id.as_str())
            })
    }

    /// The admin behind this context, while impersonating.
    pub fn impersonator(&self) -> Option<&Actor> {
        self.impersonating().map(|live| &live.impersonator)
    }

    /// This context acting as `target` for `live`.
    #[must_use]
    pub(crate) fn impersonate(mut self, target: Actor, live: crate::impersonation::Impersonating) -> Self {
        self.actor = target;
        self.impersonating = Some(std::sync::Arc::new(live));
        self
    }

    /// This context as the admin themself: the impersonator as the actor, no impersonation.
    #[must_use]
    pub(crate) fn without_impersonation(&self) -> Self {
        let mut ctx = self.clone();
        if let Some(live) = ctx.impersonating.take() {
            ctx.actor = live.impersonator.clone();
        }
        ctx
    }

    /// This context for a hypothetical actor (`inspect --kind`, snapshots).
    #[must_use]
    pub(crate) const fn symbolic(mut self) -> Self {
        self.symbolic = true;
        self
    }

    /// This context with the hypothetical grant off, for code that may read rows (an
    /// access hook): only the kernel's own discovery treats a dynamic rule as granted.
    #[must_use]
    pub(crate) fn concrete(&self) -> Self {
        let mut ctx = self.clone();
        ctx.symbolic = false;
        ctx
    }

    /// Whether the actor is hypothetical.
    pub(crate) const fn is_symbolic(&self) -> bool {
        self.symbolic
    }

    /// This context as the kernel's own.
    #[must_use]
    pub(crate) const fn kernel(mut self) -> Self {
        self.kernel = true;
        self
    }

    /// This context under the read-only tool ceiling.
    #[must_use]
    pub(crate) const fn with_tool_ceiling(mut self) -> Self {
        self.tool_ceiling = true;
        self
    }

    /// This context as the panel's own session login built it.
    #[must_use]
    pub(crate) const fn with_verified_session(mut self) -> Self {
        self.verified_session = true;
        self
    }

    /// This context, whose verified session holds the login itself (`own`) or not.
    #[must_use]
    pub(crate) const fn with_session_login(mut self, own: bool) -> Self {
        self.session_login = own;
        self
    }

    /// Whether the actor is the person who signed in to this session, as themselves: neither
    /// viewed as nor named by a guard that reads the request (a bearer token's, say).
    pub(crate) fn in_own_session(&self) -> bool {
        self.session_login && self.in_verified_session()
    }

    /// Whether the actor is the person of a verified session, not impersonated.
    pub(crate) fn in_verified_session(&self) -> bool {
        self.verified_session && self.impersonating.is_none() && self.actor.kind == ActorKind::Human
    }

    /// Whether the call came through `.read_only()` tools.
    pub(crate) const fn under_tool_ceiling(&self) -> bool {
        self.tool_ceiling
    }

    /// Whether the kernel built this context for its own work.
    pub(crate) const fn is_kernel(&self) -> bool {
        self.kernel
    }

    /// This context under the panel's settled tenancy.
    #[must_use]
    pub(crate) fn with_tenancy(mut self, tenancy: crate::tenancy::SharedTenancy) -> Self {
        self.tenancy = tenancy;
        self
    }

    /// This context with the panel's tenancy, for a public entry point that takes no runtime:
    /// a context the app built before the panel started finds it now (`self` when it has it, is
    /// the kernel's, or no panel runs).
    pub(crate) async fn with_panel_tenancy(&self) -> std::borrow::Cow<'_, Self> {
        if self.settled().is_some() || self.kernel {
            return std::borrow::Cow::Borrowed(self);
        }
        match self.runtime().await {
            Ok(rt) if rt.settled_tenancy().is_some() => {
                std::borrow::Cow::Owned(self.clone().with_tenancy(rt.settled_tenancy().cloned()))
            }
            _ => std::borrow::Cow::Borrowed(self),
        }
    }

    /// The panel's settled tenancy (`None`: off).
    pub(crate) fn settled_tenancy(&self) -> Option<&crate::tenancy::Settled> {
        self.settled().map(std::sync::Arc::as_ref)
    }

    /// The tenancy set when the context was built, or (for one built before its panel started)
    /// the one the panel registered since.
    fn settled(&self) -> Option<&std::sync::Arc<crate::tenancy::Settled>> {
        if let Some(settled) = &self.tenancy {
            return Some(settled);
        }
        if let Some(settled) = self.late_tenancy.get() {
            return Some(settled);
        }
        let found = crate::tenancy::of_app(self.app.config(), &self.panel)?;
        Some(self.late_tenancy.get_or_init(|| found))
    }

    /// Where the actor stands in the panel's tenancy: `Off` without tenancy, `Kernel`
    /// for the kernel's own work, else exempt or bound, with the tenant their claim names.
    pub fn tenant(&self) -> crate::tenancy::ActorTenant {
        if self.kernel {
            return crate::tenancy::ActorTenant::Kernel;
        }
        self.settled().map_or(crate::tenancy::ActorTenant::Off, |settled| {
            settled.of_actor(&self.actor)
        })
    }

    /// The key of the tenant a bound actor works in, as written in the tenant column (`"7"`, a
    /// UUID): `None` for exempt and kernel actors, a bound actor without a tenant, and without
    /// tenancy. For a record section keyed per tenant (`Page::record_for`).
    pub fn tenant_key(&self) -> Option<String> {
        match self.tenant() {
            crate::tenancy::ActorTenant::Bound(Some(key)) => Some(match key {
                crate::tenancy::TenantKey::Int(int) => int.to_string(),
                crate::tenancy::TenantKey::Uuid(uuid) => uuid.hyphenated().to_string(),
            }),
            _ => None,
        }
    }

    /// The language the person sees (a registered locale or `en`). Agents, services,
    /// the CLI and MCP get `en`. For app code that writes a sentence in the viewer's language.
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// This context's language as Laravel names it (`pt_BR`), for `lang::set_locale`.
    pub(crate) fn laravel_locale(&self) -> &str {
        self.catalog.as_deref().map_or("en", |catalog| &catalog.spelling)
    }

    /// This context in `locale`, with that language's catalog.
    #[must_use]
    pub(crate) fn with_locale(mut self, locale: &str) -> Self {
        self.locale = std::sync::Arc::from(locale);
        self.catalog = self.languages.catalog(locale).cloned();
        self
    }

    /// This context with the panel's `languages` (set by `PanelRuntime::context`),
    /// its catalog re-selected for its locale.
    #[must_use]
    pub(crate) fn with_languages(mut self, languages: std::sync::Arc<crate::i18n::catalog::Languages>) -> Self {
        self.catalog = languages.catalog(&self.locale).cloned();
        self.languages = languages;
        self
    }

    /// `english` in the viewer's language: the panel catalog's `app` entry for it (its
    /// text, or its `label` when it's an object), as the SPA's `appText` reads it; the English
    /// when there's none, for a context built by hand, and off the web surface (`en`).
    ///
    /// The SPA translates app text it shows again, so text written with `t` belongs in a widget
    /// that declares `#[backroom::widget(localized)]`: the SPA then shows its data as sent.
    pub fn t<'a>(&'a self, english: &'a str) -> crate::i18n::Localized<'a> {
        crate::i18n::server::app_text(self.catalog.as_deref(), english)
    }

    /// Backroom's own text `key` in the viewer's language (English when the language has
    /// no catalog), with `{count}` filled in.
    pub(crate) fn kernel_text(&self, key: &str, count: Option<u64>) -> String {
        crate::i18n::server::kernel_text(self.catalog.as_deref(), key, count)
    }

    /// A keyed message in the viewer's language (its English when the language has no entry).
    pub(crate) fn localize(&self, text: &crate::i18n::Text) -> String {
        crate::i18n::server::localize(self.catalog.as_deref(), text)
    }

    /// Whether the viewer's language writes a label lowercase inside a sentence ("Number of
    /// orders"); English does, and so does a context without a catalog.
    pub(crate) fn lowercase_labels(&self) -> bool {
        self.catalog.as_deref().is_none_or(|catalog| catalog.lowercase_labels)
    }

    /// The hash of the viewer's catalog (`None`: English), for a `localized` item's
    /// cache key (the locale is in every key).
    pub(crate) fn catalog_hash(&self) -> Option<&str> {
        self.catalog.as_deref().map(|catalog| catalog.hash.as_str())
    }

    /// Which records reads see on a soft-deleting resource.
    pub const fn trashed(&self) -> Trashed {
        self.trashed
    }

    /// This context reading records in `mode`.
    #[must_use]
    pub(crate) fn with_trashed(&self, mode: Trashed) -> Self {
        let mut ctx = self.clone();
        ctx.trashed = mode;
        ctx
    }

    /// This context carrying the targets an action run checked (the typed loaders read them).
    #[must_use]
    pub(crate) fn with_action_targets(&self, targets: Option<crate::resource::CheckedTargets>) -> Self {
        let mut ctx = self.clone();
        ctx.action_targets = targets;
        ctx
    }

    /// The targets the running action checked, if any.
    pub(crate) const fn action_targets(&self) -> Option<&crate::resource::CheckedTargets> {
        self.action_targets.as_ref()
    }

    /// Where the writes made with this context come from.
    pub fn write_origin(&self) -> &WriteOrigin {
        &self.origin
    }

    /// The slug of the parent resource while the kernel reads or writes the parent's inline field
    /// (`f.inline_related`): it is set for the child and for the resources its rows' checks read
    /// (a belongs-to's choices, labels), while the kernel reads the parent's rows, publishes the
    /// field's hints, and authorizes, checks and writes the rows inside the parent's write, with
    /// every hook of the child those run. It is `None` on the child's own pages, tools and imports,
    /// and in a [`Toolset`](crate::tools::Toolset) built from a context that carries it.
    ///
    /// A child whose rows feed a value the parent derives (a total from its lines) can refuse its
    /// direct writes in its policy's `access`, so those rows only change through the parent and the
    /// parent's `before_save` sees every change:
    ///
    /// ```ignore
    /// async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
    ///     let direct = ctx.inline_parent() != Some("orders");
    ///     Ok(if direct && matches!(op, Op::Create | Op::Update | Op::Delete) { Access::Deny } else { decided })
    /// }
    /// ```
    pub fn inline_parent(&self) -> Option<&str> {
        self.inline_parent.as_deref()
    }

    /// This context reaching a child through the inline field of the resource `parent`.
    #[must_use]
    pub(crate) fn through_inline(&self, parent: &str) -> Self {
        let mut ctx = self.clone();
        ctx.inline_parent = Some(std::sync::Arc::from(parent));
        ctx
    }

    /// This context outside any inline field: what a [`Toolset`](crate::tools::Toolset) built
    /// inside a child's hook acts with.
    #[must_use]
    pub(crate) fn outside_inline(&self) -> Self {
        let mut ctx = self.clone();
        ctx.inline_parent = None;
        ctx
    }

    /// This context, its writes coming from `origin`.
    pub(crate) fn with_origin(&self, origin: WriteOrigin) -> Self {
        let mut ctx = self.clone();
        ctx.origin = std::sync::Arc::new(origin);
        ctx
    }

    /// This context running the body of `action`.
    pub(crate) fn in_action(&self, action: &str) -> Self {
        self.with_origin(WriteOrigin::Action {
            name: action.to_owned(),
        })
    }

    /// This context running the body of queued run `handle`.
    #[must_use]
    pub(crate) fn with_run(&self, handle: std::sync::Arc<crate::runs::RunHandle>) -> Self {
        let mut ctx = self.clone();
        ctx.run = Some(handle);
        ctx
    }

    /// This context, whose actor would act in `mode` if its token weren't tripped: when that is a
    /// wider mode than it has, its writes are refused for the trip ([`Self::read_only_refusal`]).
    #[must_use]
    pub(crate) fn untripped_as(mut self, mode: AccessMode) -> Self {
        self.held_by_trip = self
            .actor
            .token_id
            .as_deref()
            .filter(|_| self.actor.access_mode < mode)
            .map(std::sync::Arc::from);
        self
    }

    /// The refusal of a write its read-only actor asks for: `refusal`, unless only a tripped
    /// guardrail holds the actor read-only. Then it says so, on every surface alike, so an agent
    /// stops and tells its person instead of looking for a way around its mode.
    pub(crate) fn read_only_refusal(&self, refusal: crate::i18n::Text) -> crate::i18n::Text {
        let tripped = self.actor.is_read_only()
            && self.held_by_trip.is_some()
            && self.held_by_trip.as_deref() == self.actor.token_id.as_deref();
        if tripped {
            crate::i18n::msg!("refusal.guardrail_tripped")
        } else {
            refusal
        }
    }

    /// The queued run whose body this context runs, if any.
    pub(crate) const fn run_handle(&self) -> Option<&std::sync::Arc<crate::runs::RunHandle>> {
        self.run.as_ref()
    }

    /// `ctx` running an action under `key`'s reservation.
    pub(crate) fn with_call_key(&self, key: crate::action::CallKey) -> Self {
        let mut ctx = self.clone();
        ctx.call_key = Some(key);
        ctx
    }

    /// The reservation the running action runs under, if any.
    pub(crate) const fn call_key(&self) -> Option<&crate::action::CallKey> {
        self.call_key.as_ref()
    }

    /// `ctx` running a body bound to `binding`'s execution.
    #[must_use]
    pub(crate) fn with_upload_binding(
        &self,
        binding: std::sync::Arc<crate::files::action_upload::UploadBinding>,
    ) -> Self {
        let mut ctx = self.clone();
        ctx.upload_binding = Some(binding);
        ctx
    }

    /// The execution whose input files the running body may read, if any.
    pub(crate) fn upload_binding(&self) -> Option<&crate::files::action_upload::UploadBinding> {
        self.upload_binding.as_deref()
    }
}

/// The authenticated principal behind a call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Actor {
    /// Stable identity, such as `user:42` or `agent:moderator`.
    pub id: String,
    /// Whether a person, an AI agent, or an automated service is acting.
    pub kind: ActorKind,
    /// Effective roles. For token callers these are exactly the token's roles.
    pub roles: Vec<String>,
    /// The Bearer token's ID, or `None` for a browser session.
    pub token_id: Option<String>,
    /// Who a delegated agent acts for (`user:42`); `None` for everyone else.
    #[serde(default)]
    pub on_behalf_of: Option<String>,
    /// How much the actor may do without its owner. `ReadOnly` may never mutate
    /// anything (it replaces the former `read_only: bool`).
    #[serde(default)]
    pub access_mode: AccessMode,
    /// Named values policy rules read (`team_id = 7`); a person's from the actor
    /// resolver, an agent's or service's from its token.
    #[serde(default)]
    pub claims: crate::claims::Claims,
}

impl Actor {
    /// A person `id`, with no roles, no token, full access and no claims.
    pub fn human(id: impl Into<String>) -> Self {
        Self::new(id, ActorKind::Human)
    }

    /// An AI agent `id`, with no roles, no token, full access and no claims.
    pub fn agent(id: impl Into<String>) -> Self {
        Self::new(id, ActorKind::Agent)
    }

    /// A non-AI integration `id`, with no roles, no token, full access and no claims.
    pub fn service(id: impl Into<String>) -> Self {
        Self::new(id, ActorKind::Service)
    }

    /// An actor `id` of `kind`, with no roles, no token, full access and no claims.
    pub fn new(id: impl Into<String>, kind: ActorKind) -> Self {
        Self {
            id: id.into(),
            kind,
            roles: Vec::new(),
            token_id: None,
            on_behalf_of: None,
            access_mode: AccessMode::default(),
            claims: crate::claims::Claims::default(),
        }
    }

    /// The actor's roles.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// The token the actor authenticated with.
    #[must_use]
    pub fn token(mut self, token_id: impl Into<String>) -> Self {
        self.token_id = Some(token_id.into());
        self
    }

    /// The person a delegated agent acts for.
    #[must_use]
    pub fn on_behalf_of(mut self, owner: impl Into<String>) -> Self {
        self.on_behalf_of = Some(owner.into());
        self
    }

    /// How much the actor may do without its owner.
    #[must_use]
    pub fn access_mode(mut self, mode: AccessMode) -> Self {
        self.access_mode = mode;
        self
    }

    /// The values policy rules read.
    #[must_use]
    pub fn claims(mut self, claims: crate::claims::Claims) -> Self {
        self.claims = claims;
        self
    }
}

impl Actor {
    /// Whether the actor may never mutate anything ([`AccessMode::ReadOnly`]).
    pub fn is_read_only(&self) -> bool {
        self.access_mode == crate::AccessMode::ReadOnly
    }

    /// Whose user the actor is: a delegated agent's owner, a person's own id, else
    /// `None`.
    pub fn owner_id(&self) -> Option<&str> {
        match (&self.on_behalf_of, self.kind) {
            (Some(owner), _) => Some(owner),
            (None, ActorKind::Human) => Some(&self.id),
            _ => None,
        }
    }

    /// The claim `name`.
    pub fn claim(&self, name: &str) -> Option<&crate::claims::ClaimValue> {
        self.claims.get(name)
    }

    /// The claim `name` decoded as `T` with serde (no coercion: a string never becomes a
    /// number).
    pub fn claim_as<T: serde::de::DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_value(self.claims.get(name)?.to_json()).ok()
    }

    /// The human's user key decoded exactly as `K` (no retry of a JSON string as JSON
    /// text), as owner rules use it: a delegated agent's is its owner's. `None` for
    /// other agents, services, and ids that don't decode.
    pub fn exact_user_key<K: serde::de::DeserializeOwned>(&self) -> Option<K> {
        serde_json::from_value::<K>(crate::parse_human_actor_id(self.owner_id()?)?).ok()
    }

    /// Whether the actor holds `role`.
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|held| held == role)
    }

    /// Whether the actor holds at least one of `roles`. An empty list matches nothing
    /// (fail-closed).
    pub fn has_any_role<S: AsRef<str>>(&self, roles: &[S]) -> bool {
        roles.iter().any(|role| self.has_role(role.as_ref()))
    }

    /// Whether this is a human actor.
    pub fn is_human(&self) -> bool {
        self.kind == ActorKind::Human
    }

    /// The session user's key, parsed back from `user:<id>` and decoded as `K` (a delegated
    /// agent's owner's); `None` for other agents, services, and IDs that don't decode. On a nullable column, name the key type:
    /// `ctx.actor.user_key::<i64>()`.
    pub fn user_key<K: serde::de::DeserializeOwned>(&self) -> Option<K> {
        let id = crate::parse_human_actor_id(self.owner_id()?)?;
        serde_json::from_value::<K>(id.clone()).ok().or_else(|| match id {
            Value::String(text) => serde_json::from_str::<K>(&text).ok(),
            _ => None,
        })
    }
}

/// How much an actor may do without its owner, from least to most (`Ord`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "How much an actor may do without its owner (`backroom::AccessMode`).")
)]
pub enum AccessMode {
    /// Reads and read-only actions only.
    ReadOnly,
    /// Reads and ordinary writes at once; what can't be undone (a destructive action, a permanent
    /// delete) waits for the owner's confirmation. The default of an agent that acts for a person,
    /// and only for one: without an owner there is no one to confirm.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "Reads and ordinary writes at once; destructive ones wait for the owner's confirmation."
        )
    )]
    Standard,
    /// Everything the actor's roles allow, at once (org approvals still apply).
    #[default]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Everything the actor's roles allow.")
    )]
    Full,
}

impl AccessMode {
    /// `ReadOnly` when `read_only`, else `Full`: the two states older releases knew.
    pub const fn from_read_only(read_only: bool) -> Self {
        if read_only { Self::ReadOnly } else { Self::Full }
    }

    /// The stored name (`read_only`, `standard`, `full`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Standard => "standard",
            Self::Full => "full",
        }
    }

    /// The mode a stored name names; `None` for anything else.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::ReadOnly, Self::Standard, Self::Full]
            .into_iter()
            .find(|mode| mode.as_str() == name)
    }
}

/// What kind of principal an [`Actor`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What kind of principal an actor is (`backroom::ActorKind`).")
)]
#[non_exhaustive]
pub enum ActorKind {
    /// A person, authenticated by session or by a human token minted from the CLI.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A person."))]
    Human,
    /// An AI agent. It never sees `human_only` or redacted fields.
    #[cfg_attr(feature = "wire-contract", schemars(description = "An AI agent."))]
    Agent,
    /// A non-AI automated integration. It reads and writes fields as agents do: services
    /// never see `human_only` or redacted fields.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A non-AI automated integration."))]
    Service,
}

impl ActorKind {
    /// The value stored in `actor_kind` columns.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Service => "service",
        }
    }

    /// Parses a stored `actor_kind` value.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "human" => Some(Self::Human),
            "agent" => Some(Self::Agent),
            "service" => Some(Self::Service),
            _ => None,
        }
    }
}

impl fmt::Display for ActorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The surface a call arrived through, recorded in the audit log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The surface a call arrived through (`backroom::Surface`).")
)]
#[non_exhaustive]
pub enum Surface {
    /// The embedded SPA's session-authenticated JSON API.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The session SPA's API."))]
    Web,
    /// The Bearer-only JSON API (remote CLI and integrations).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The Bearer-only API."))]
    Api,
    /// The MCP server.
    Mcp,
    /// Artisan console commands.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Console commands."))]
    Cli,
    /// Internal work such as approval execution.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Internal work, such as an approval's execution.")
    )]
    System,
    /// Application code calling the kernel directly (`backroom::panel()` and `Acting`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Application code calling the kernel directly.")
    )]
    App,
}

impl Surface {
    /// The value stored in the audit log's `surface` column.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Api => "api",
            Self::Mcp => "mcp",
            Self::Cli => "cli",
            Self::System => "system",
            Self::App => "app",
        }
    }
}

/// Every failure `backroom` reports, mapped onto one JSON error envelope.
///
/// It converts into `laravel::Error` with `?` (in seeders, commands, and handlers), keeping its
/// status and staying downcastable; laravel-rust's blanket `From` already covers the conversion,
/// and `#[derive(Status)]` gives each variant its status.
#[derive(Clone, Debug, thiserror::Error, laravel::errors::Status)]
#[non_exhaustive]
pub enum BackroomError {
    /// No valid credentials (`401`). Never carries schema or resource details.
    #[error("Unauthenticated.")]
    #[status(401)]
    Unauthenticated,
    /// The actor may not perform the operation (`403`).
    #[error("{0}")]
    #[status(403)]
    Forbidden(crate::i18n::Text),
    /// The actor may not change these known fields (`403`, code `forbidden`, with `fields`).
    #[error("{message}")]
    #[status(403)]
    ForbiddenFields {
        /// A summary message.
        message: crate::i18n::Text,
        /// The refused fields, each with why.
        fields: BTreeMap<String, Vec<crate::i18n::Text>>,
    },
    /// The request asks for something the route doesn't offer, such as an unknown
    /// `format` or a CSV of an item that isn't an exportable table (`400`, code `bad_request`).
    #[error("{0}")]
    #[status(400)]
    BadRequest(crate::i18n::Text),
    /// The record doesn't exist or is outside the actor's scope (`404`).
    #[error("Not found.")]
    #[status(404)]
    NotFound,
    /// Input failed validation (`422`).
    #[error("{message}")]
    #[status(422)]
    Validation {
        /// A summary message.
        message: crate::i18n::Text,
        /// Field-level messages.
        fields: BTreeMap<String, Vec<crate::i18n::Text>>,
    },
    /// Input failed validation with problems inside a field's value (`422`, code
    /// `validation_failed`): today's envelope plus `paths`. Produced only by the kernel's writes,
    /// after projection, when a nested path survives.
    #[error("{}", .0.message)]
    #[status(422)]
    ValidationPaths(Box<crate::fields::PathReport>),
    /// The request conflicts with the current state (`409`).
    #[error("{0}")]
    #[status(409)]
    Conflict(crate::i18n::Text),
    /// A store write hit a database unique index (`409`, code `conflict`). The kernel turns it into
    /// a field `422` when the index belongs to a declared `unique` rule.
    #[error("A record with the same unique value already exists.")]
    #[status(409)]
    UniqueConflict {
        /// The index name the driver reported (PostgreSQL, MySQL).
        constraint: Option<String>,
        /// The columns the driver reported (SQLite).
        columns: Vec<String>,
    },
    /// The record changed since the version the caller read (`409`, code `record_changed`).
    #[error("This record changed since you read it. Read it again and retry.")]
    #[status(409)]
    RecordChanged,
    /// The form crosses a civil day boundary that changes a projected decision.
    #[error("The date changed while this form was open. Review and submit again.")]
    #[status(409)]
    FormDayChanged {
        /// The current panel date.
        today: String,
        /// Updated literal rules and outcomes.
        conditions: Vec<crate::wire::evaluation::ConditionState>,
    },
    /// The database cancelled the work for a concurrent one, such as SQLite's busy errors or a
    /// deadlock (`503`). Retrying the request may succeed.
    #[error("The database is busy. Retry the request.")]
    #[status(503)]
    Busy,
    /// Something the operation needs isn't ready yet, such as a relation's pivot table on a
    /// database that hasn't been migrated (`503`, code `unavailable`). Retrying after the fix
    /// succeeds.
    #[error("{0}")]
    #[status(503)]
    Unavailable(crate::i18n::Text),
    /// The target no longer accepts the operation, such as an expired approval (`410`).
    #[error("{0}")]
    #[status(410)]
    Gone(crate::i18n::Text),
    /// The request body holds more JSON values than Backroom reads (`413`, code `too_large`).
    #[error("{0}")]
    #[status(413)]
    TooLarge(crate::i18n::Text),
    /// The resource's store doesn't support the operation (`405`).
    #[error("This resource does not support `{0}`.")]
    #[status(405)]
    Unsupported(&'static str),
    /// The write committed, but work registered with `laravel::db::after_commit` failed (`500`,
    /// code `after_commit_failed`). Retrying would repeat the write.
    #[error("{0}")]
    #[status(500)]
    AfterCommit(String),
    /// The requester has as many queued and running runs as the panel allows (`429`, code
    /// `too_many_runs`).
    #[error("You have too many runs in progress. Wait for one to finish, then try again.")]
    #[status(429)]
    TooManyRuns,
    /// The actor sent more than its hourly quota allows (`429`, code `rate_limited`).
    #[error("Too many requests. Try again later.")]
    #[status(429)]
    RateLimited,
    /// The actor has used up an hourly quota (`429`, code `quota_exceeded`): unlike
    /// [`RateLimited`](Self::RateLimited), retrying soon won't help, only the next hour will.
    #[error("You've reached your hourly limit for this. Try again later.")]
    #[status(429)]
    QuotaExceeded,
    /// A guardrail budget of the calling agent or service is spent (`429`, code
    /// `budget_exceeded`): `budget` names it (`mutations_per_hour`, `targets_per_hour`,
    /// `denied_burst`, `action:<resource>.<action>`, or an `owner.` one shared by a person's agents), `limit`
    /// is its size, and `retry_after` the seconds until a call of this size fits again.
    #[error("{}", budget_message(budget, *retry_after))]
    #[status(429)]
    BudgetExceeded {
        /// The budget.
        budget: String,
        /// Its size.
        limit: u64,
        /// The seconds until a call of the same size fits.
        retry_after: u64,
    },
    /// One call would cost more than a guardrail budget holds at all (`422`, code
    /// `budget_cost_exceeds_limit`), such as an import of 600 rows under `targets_per_hour(500)`:
    /// waiting won't help, a smaller call will. It never trips the token.
    #[error("{}", budget_cost_message(budget, *limit, *cost))]
    #[status(422)]
    BudgetCostExceedsLimit {
        /// The budget.
        budget: String,
        /// Its size.
        limit: u64,
        /// What the call would cost.
        cost: u64,
    },
    /// The database stopped a query that ran past its time limit (`422`, code `too_slow`): the
    /// question is too big as asked, so narrowing it is the fix, not a retry.
    #[error("{0}")]
    #[status(422)]
    TooSlow(crate::i18n::Text),
    /// A request with this idempotency key already ran (`409`, code `already_ran`): it is never
    /// run again, whatever path today's policy would choose. The body carries the value-free
    /// [`WithheldReveal`] as `reveal` when the run showed a secret, and how the first run ended
    /// as `outcome` when the ledger knows it.
    ///
    /// [`WithheldReveal`]: crate::action::WithheldReveal
    #[error("{}", already_ran_message(reveal.is_some()))]
    #[status(409)]
    AlreadyRan {
        /// The secret the first run showed, without its value.
        reveal: Option<crate::action::WithheldReveal>,
        /// How the first run ended (`completed`), when known.
        outcome: Option<String>,
    },
    /// A request with this idempotency key may have taken effect, but its outcome was never
    /// recorded (`409`, code `outcome_unknown`). backroom never runs it again on its own.
    #[error("This may have taken effect. Check the result before you run it again with a new request.")]
    #[status(409)]
    OutcomeUnknown,
    /// A run's chunk or checkpoint found the run cancelled, or its requester no longer
    /// authorized (code `cancelled`). Internal to runs: it ends the run and is never a reply on
    /// its own, so if it ever escapes it is a `500`.
    #[error("The run was cancelled.")]
    #[status(500)]
    Cancelled,
    /// A run's chunk or checkpoint found that this worker no longer owns the run (code
    /// `run_lost`). Internal to runs, like [`Cancelled`](Self::Cancelled).
    #[error("This worker no longer owns the run.")]
    #[status(500)]
    RunLost,
    /// An outside writer changed a pivot between the re-plan under the locks and the
    /// write (a unique violation on the pivot insert, or a detach count short of the plan). Internal
    /// to relation writes: the root transaction runs once more, and a second one answers
    /// [`RecordChanged`](Self::RecordChanged). Never a reply on its own; if one escapes it reads as
    /// `409 record_changed`.
    #[doc(hidden)]
    #[error("This record changed since you read it. Read it again and retry.")]
    #[status(409)]
    RelationRace,
    /// Some targets changed since the versions the caller sent in `expected_versions` (`409`,
    /// code `stale_context`): nothing ran. The caller reads them again and decides again; the
    /// reply never carries the new versions.
    #[error("{}", stale_message(stale.len()))]
    #[status(409)]
    StaleContext {
        /// The keys the caller sent a version for that changed.
        stale: Vec<String>,
        /// For an action that skips what it can't run: every target it couldn't run.
        rejected: Vec<crate::runs::SkippedTarget>,
    },
    /// None of the targets of an action that skips what it can't run can run (`403`, code
    /// `nothing_runnable`): nothing ran, and `rejected` says why for each.
    #[error("{message}")]
    #[status(403)]
    NothingRunnable {
        /// "Publish can't run on any of these records."
        message: crate::i18n::Text,
        /// Every target, with why it can't run.
        rejected: Vec<crate::runs::SkippedTarget>,
    },
    /// The request was built for another identity than the session's now (`409`, code
    /// `identity_changed`): an impersonation started or ended since the screen loaded.
    #[error("You started or stopped viewing as someone else. Reload the page.")]
    #[status(409)]
    IdentityChanged,
    /// The request used an API version this panel no longer serves (`404`, code `api_version`):
    /// the message names the base to use now. The answer is the same for every path below the
    /// old base, so a client learns it from whatever request it sends first.
    #[error("{0}")]
    #[status(404)]
    ApiVersion(crate::i18n::Text),
    /// A path no route serves that is shaped like a record route from before record routes moved
    /// under `records/` (`404`, code `not_found`): the message says where they are now.
    #[error("{0}")]
    #[status(404)]
    RecordPathMoved(crate::i18n::Text),
    /// A startup misconfiguration, reported by `boot()`.
    #[error("{0}")]
    Config(String),
    /// An unexpected framework or database failure (`500`). The message is never sent to clients.
    #[error("{0}")]
    Internal(String),
}

impl BackroomError {
    /// A `403` with the default message.
    pub fn forbidden() -> Self {
        Self::Forbidden(crate::i18n::msg!("error.forbidden"))
    }

    /// A `422` with a single field error.
    pub fn invalid_field(field: impl Into<String>, message: impl Into<crate::i18n::Text>) -> Self {
        let mut fields = BTreeMap::new();
        fields.insert(field.into(), vec![message.into()]);
        Self::Validation {
            message: crate::i18n::msg!("error.validation_failed"),
            fields,
        }
    }

    /// A `422` without field details.
    pub fn invalid(message: impl Into<crate::i18n::Text>) -> Self {
        Self::Validation {
            message: message.into(),
            fields: BTreeMap::new(),
        }
    }

    /// The HTTP status for this error.
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Unauthenticated => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) | Self::ForbiddenFields { .. } | Self::NothingRunnable { .. } => StatusCode::FORBIDDEN,
            Self::NotFound | Self::ApiVersion(_) | Self::RecordPathMoved(_) => StatusCode::NOT_FOUND,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Validation { .. }
            | Self::ValidationPaths(_)
            | Self::TooSlow(_)
            | Self::BudgetCostExceedsLimit { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Conflict(_)
            | Self::UniqueConflict { .. }
            | Self::RecordChanged
            | Self::FormDayChanged { .. }
            | Self::RelationRace
            | Self::AlreadyRan { .. }
            | Self::OutcomeUnknown
            | Self::IdentityChanged
            | Self::StaleContext { .. } => StatusCode::CONFLICT,
            Self::TooManyRuns | Self::RateLimited | Self::QuotaExceeded | Self::BudgetExceeded { .. } => {
                StatusCode::TOO_MANY_REQUESTS
            }
            Self::Busy | Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Gone(_) => StatusCode::GONE,
            Self::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Unsupported(_) => StatusCode::METHOD_NOT_ALLOWED,
            Self::AfterCommit(_) | Self::Cancelled | Self::RunLost | Self::Config(_) | Self::Internal(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    /// The machine-readable error code of the envelope.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unauthenticated => "unauthenticated",
            Self::Forbidden(_) | Self::ForbiddenFields { .. } => "forbidden",
            Self::NotFound | Self::RecordPathMoved(_) => "not_found",
            Self::ApiVersion(_) => "api_version",
            Self::BadRequest(_) => "bad_request",
            Self::Validation { .. } | Self::ValidationPaths(_) => "validation_failed",
            Self::Conflict(_) | Self::UniqueConflict { .. } => "conflict",
            Self::FormDayChanged { .. } => "form_day_changed",
            Self::RecordChanged | Self::RelationRace => "record_changed",
            Self::Busy => "busy",
            Self::Unavailable(_) => "unavailable",
            Self::Gone(_) => "gone",
            Self::TooLarge(_) => "too_large",
            Self::Unsupported(_) => "unsupported",
            Self::AfterCommit(_) => "after_commit_failed",
            Self::TooManyRuns => "too_many_runs",
            Self::RateLimited => "rate_limited",
            Self::QuotaExceeded => "quota_exceeded",
            Self::BudgetExceeded { .. } => "budget_exceeded",
            Self::BudgetCostExceedsLimit { .. } => "budget_cost_exceeds_limit",
            Self::TooSlow(_) => "too_slow",
            Self::AlreadyRan { .. } => "already_ran",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Cancelled => "cancelled",
            Self::RunLost => "run_lost",
            Self::IdentityChanged => "identity_changed",
            Self::StaleContext { .. } => "stale_context",
            Self::NothingRunnable { .. } => "nothing_runnable",
            Self::Config(_) | Self::Internal(_) => "internal_error",
        }
    }

    /// The message clients may see: internal details are replaced by `Server error.`.
    pub fn public_message(&self) -> String {
        match self {
            // Run-internal errors never answer a request on their own: one that escapes is a
            // server error, not a message about a run the caller may not see.
            Self::Cancelled | Self::RunLost | Self::Config(_) | Self::Internal(_) => "Server error.".to_owned(),
            Self::AfterCommit(_) => AFTER_COMMIT_MESSAGE.to_owned(),
            other => other.to_string(),
        }
    }

    /// [`public_message`](Self::public_message) with its key, as a run stores it.
    pub fn public_text(&self) -> crate::i18n::Text {
        crate::i18n::Text::from_parts(self.public_message(), self.message_key())
    }

    /// The key and params of the message clients see, when it has one. A fixed-text
    /// variant keys by its code; one carrying a [`Text`](crate::i18n::Text) keys by that text.
    pub fn message_key(&self) -> Option<crate::i18n::Key> {
        let fixed = |key: &'static str| {
            Some(crate::i18n::Key {
                key,
                params: BTreeMap::new(),
            })
        };
        match self {
            Self::Unauthenticated => fixed("error.unauthenticated"),
            Self::NotFound => fixed("error.not_found"),
            Self::FormDayChanged { .. } => fixed("refusal.form_day_changed"),
            Self::RecordChanged | Self::RelationRace => fixed("error.record_changed"),
            Self::Busy => fixed("error.busy"),
            Self::TooManyRuns => fixed("error.too_many_runs"),
            Self::RateLimited => fixed("error.rate_limited"),
            Self::QuotaExceeded => fixed("error.quota_exceeded"),
            Self::OutcomeUnknown => fixed("error.outcome_unknown"),
            Self::IdentityChanged => fixed("error.identity_changed"),
            Self::UniqueConflict { .. } => fixed("error.unique_conflict"),
            Self::AlreadyRan { reveal, .. } => fixed(if reveal.is_some() {
                "error.already_ran_revealed"
            } else {
                "error.already_ran"
            }),
            Self::AfterCommit(_) => fixed("error.after_commit_failed"),
            Self::Cancelled | Self::RunLost | Self::Config(_) | Self::Internal(_) => fixed("error.internal_error"),
            Self::Forbidden(text)
            | Self::Conflict(text)
            | Self::Unavailable(text)
            | Self::Gone(text)
            | Self::TooLarge(text)
            | Self::ApiVersion(text)
            | Self::RecordPathMoved(text)
            | Self::BadRequest(text)
            | Self::TooSlow(text) => text.key().cloned(),
            Self::ForbiddenFields { message, .. }
            | Self::Validation { message, .. }
            | Self::NothingRunnable { message, .. } => message.key().cloned(),
            Self::BudgetExceeded {
                budget, retry_after, ..
            } => budget_text(budget, *retry_after).key().cloned(),
            Self::BudgetCostExceedsLimit { budget, limit, cost } => Some(crate::i18n::Key {
                key: "error.budget_cost_exceeds_limit",
                params: BTreeMap::from([
                    ("budget", serde_json::Value::from(budget.clone())),
                    ("limit", serde_json::Value::from(*limit)),
                    ("cost", serde_json::Value::from(*cost)),
                ]),
            }),
            Self::StaleContext { stale, .. } => Some(crate::i18n::Key {
                key: "error.stale_context",
                params: BTreeMap::from([("count", serde_json::Value::from(stale.len()))]),
            }),
            Self::ValidationPaths(report) => report.message.key().cloned(),
            Self::Unsupported(_) => None,
        }
    }

    /// Whether this is a `403` (`Forbidden` or `ForbiddenFields`).
    pub const fn is_forbidden(&self) -> bool {
        matches!(
            self,
            Self::Forbidden(_) | Self::ForbiddenFields { .. } | Self::NothingRunnable { .. }
        )
    }

    /// The field messages of a `422` or a `403` that names fields.
    pub fn fields(&self) -> Option<&BTreeMap<String, Vec<crate::i18n::Text>>> {
        match self {
            Self::Validation { fields, .. } | Self::ForbiddenFields { fields, .. } => Some(fields),
            Self::ValidationPaths(report) => Some(&report.fields),
            _ => None,
        }
    }

    /// The `{ "error": { .. } }` envelope, tagged with `trace_id`.
    pub fn envelope(&self, trace_id: Option<&str>) -> serde_json::Value {
        let error = self.detail(trace_id);
        let body = if let Self::AlreadyRan { reveal, outcome } = self {
            // Beside the error: the value-free form of the secret the first run showed, and how
            // that run ended.
            serde_json::to_value(crate::wire::errors::AlreadyRanEnvelope {
                error,
                reveal: reveal.as_ref(),
                outcome: outcome.as_deref(),
            })
        } else {
            serde_json::to_value(crate::wire::errors::ErrorEnvelope { error })
        };
        body.unwrap_or_default()
    }

    /// The inside of the envelope: the code, the message with its key, the field messages with
    /// their keys, the nested problems and `trace_id`.
    pub(crate) fn detail(&self, trace_id: Option<&str>) -> crate::wire::errors::ErrorDetail {
        let key = self.message_key();
        let fields = self.fields().filter(|fields| !fields.is_empty());
        let field_keys = fields
            .filter(|fields| fields.values().flatten().any(|text| text.key().is_some()))
            .map(crate::i18n::field_keys);
        let paths = match self {
            Self::ValidationPaths(report) => Some(&report.paths).filter(|paths| !paths.is_empty()),
            _ => None,
        }
        .map(|paths| {
            paths
                .iter()
                .map(|problem| {
                    let key = problem.message.key();
                    crate::wire::errors::PathProblem {
                        field: problem.field.clone(),
                        path: problem.path.clone(),
                        message: problem.message.clone(),
                        key: key.map(|key| key.key),
                        params: key.map(|key| key.params.clone()),
                    }
                })
                .collect()
        });
        crate::wire::errors::ErrorDetail {
            code: self.code(),
            message: self.public_message(),
            key: key.as_ref().map(|key| key.key),
            params: key.map(|key| key.params),
            fields: fields.cloned(),
            field_keys,
            paths,
            trace_id: trace_id.map(str::to_owned),
            current_version: None,
            today: match self {
                Self::FormDayChanged { today, .. } => Some(today.clone()),
                _ => None,
            },
            conditions: match self {
                Self::FormDayChanged { conditions, .. } => Some(conditions.clone()),
                _ => None,
            },
            stale: match self {
                Self::StaleContext { stale, .. } => Some(stale.clone()),
                _ => None,
            },
            rejected: match self {
                Self::StaleContext { rejected, .. } if !rejected.is_empty() => Some(rejected.clone()),
                Self::NothingRunnable { rejected, .. } => Some(rejected.clone()),
                _ => None,
            },
            budget: match self {
                Self::BudgetExceeded { budget, .. } | Self::BudgetCostExceedsLimit { budget, .. } => {
                    Some(budget.clone())
                }
                _ => None,
            },
            limit: match self {
                Self::BudgetExceeded { limit, .. } | Self::BudgetCostExceedsLimit { limit, .. } => Some(*limit),
                _ => None,
            },
            retry_after: match self {
                Self::BudgetExceeded { retry_after, .. } => Some(*retry_after),
                _ => None,
            },
        }
    }

    /// Recovers a `BackroomError` that crossed a framework boundary, such as a transaction
    /// callback, or wraps the framework error.
    pub fn from_laravel(error: laravel::Error) -> Self {
        if let Some(inner) = error.downcast_ref::<Self>() {
            return inner.clone();
        }
        if let Some(failed) = error.downcast_ref::<laravel::db::AfterCommitError>() {
            tracing::error!(error = %failed, "backroom: after-commit work failed; the write committed");
            return Self::AfterCommit(failed.to_string());
        }
        if error.status() == StatusCode::NOT_FOUND {
            return Self::NotFound;
        }
        if is_busy(&error) {
            return Self::Busy;
        }
        // An explicit `503` (an actor resolver's `laravel::abort(503)`) stays an outage.
        if error.status() == StatusCode::SERVICE_UNAVAILABLE {
            return Self::Unavailable(crate::i18n::Text::plain(error.to_string()));
        }
        if laravel::db::is_unique_violation(&error) {
            return Self::Conflict(crate::i18n::msg!("error.unique_conflict"));
        }
        if is_statement_timeout(&error) {
            return Self::TooSlow(crate::i18n::msg!("error.too_slow"));
        }
        tracing::error!(error = %error, "backroom: framework error");
        Self::Internal(error.to_string())
    }

    /// Converts into a framework error, keeping this error downcastable.
    pub fn into_laravel(self) -> laravel::Error {
        let status = self.status();
        laravel::Error::new(status, self)
    }
}

/// What a `stale_context` error says.
fn stale_message(count: usize) -> String {
    crate::i18n::messages::render(
        "error.stale_context",
        &std::collections::BTreeMap::from([("count", serde_json::Value::from(count))]),
    )
}

/// What a `budget_exceeded` error says.
fn budget_message(budget: &str, seconds: u64) -> String {
    budget_text(budget, seconds).into()
}

/// Its text: an agent's budget by its name, a person's prompts to the assistant as people say it.
fn budget_text(budget: &str, seconds: u64) -> crate::i18n::Text {
    if budget == crate::assistant::QUOTA {
        crate::i18n::msg!("assistant.hourly_limit", minutes = seconds.div_ceil(60))
    } else {
        crate::i18n::msg!("error.budget_exceeded", budget = budget, seconds = seconds)
    }
}

/// What a `budget_cost_exceeds_limit` error says.
fn budget_cost_message(budget: &str, limit: u64, cost: u64) -> String {
    crate::i18n::messages::render(
        "error.budget_cost_exceeds_limit",
        &std::collections::BTreeMap::from([
            ("budget", serde_json::Value::from(budget)),
            ("limit", serde_json::Value::from(limit)),
            ("cost", serde_json::Value::from(cost)),
        ]),
    )
}

/// What an `already_ran` error says: the secret sentence when the first run showed one.
const fn already_ran_message(revealed: bool) -> &'static str {
    if revealed {
        "This already ran; its secret was shown once and can't be shown again."
    } else {
        "This request already ran. Send a new idempotency_key to run it again."
    }
}

/// What an `after_commit_failed` error tells clients.
pub const AFTER_COMMIT_MESSAGE: &str = "The change was saved, but follow-up work failed. Don't retry the change.";

/// Whether the database cancelled the work for a concurrent one, by the error it reported (so it
/// works whichever driver features the app enables): SQLite's `BUSY` and `LOCKED` (including
/// extended codes such as `SQLITE_BUSY_SNAPSHOT`); PostgreSQL serialization failures (`40001`),
/// deadlocks (`40P01`), and `lock_timeout` (`55P03`); MySQL deadlocks (`1213`) and lock wait
/// timeout (`1205`); and MariaDB's `REPEATABLE READ` write conflict (`1020`, raised by
/// default from 11.6, which laravel-rust 0.3.0 also retries).
fn is_busy(error: &laravel::Error) -> bool {
    let Some(server) = error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error)
    else {
        return false;
    };
    matches!(
        server.kind,
        laravel::db::ErrorKind::Busy
            | laravel::db::ErrorKind::Locked
            | laravel::db::ErrorKind::Deadlock
            | laravel::db::ErrorKind::SerializationFailure
    ) || server.code.as_deref() == Some("55P03")
        || matches!(server.mysql_errno, Some(1020 | 1205))
}

/// Whether the database stopped a statement for running past its time limit: PostgreSQL's
/// `query_canceled` (`57014`, which an app's own `statement_timeout` and a `pg_cancel_backend`
/// both raise), MySQL's `max_execution_time` (`3024`) and MariaDB's `max_statement_time` (`1969`).
pub(crate) fn is_statement_timeout(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error)
        .is_some_and(|server| timeout_code(server.code.as_deref(), server.mysql_errno))
}

/// [`is_statement_timeout`] by the server's SQLSTATE and MySQL error number.
fn timeout_code(sqlstate: Option<&str>, mysql_errno: Option<u16>) -> bool {
    sqlstate == Some("57014") || matches!(mysql_errno, Some(3024 | 1969))
}

impl From<laravel::Error> for BackroomError {
    fn from(error: laravel::Error) -> Self {
        Self::from_laravel(error)
    }
}

impl From<serde_json::Error> for BackroomError {
    fn from(error: serde_json::Error) -> Self {
        Self::invalid(format!("Malformed JSON: {error}"))
    }
}

impl IntoResponse for BackroomError {
    fn into_response(self) -> Response {
        (self.status(), Json(self.envelope(None))).into_response()
    }
}

/// A `BackroomError` rendered with the request's trace ID.
#[derive(Debug)]
#[non_exhaustive]
pub struct TracedError {
    /// The error.
    pub error: BackroomError,
    /// The request's trace ID.
    pub trace_id: String,
}

impl IntoResponse for TracedError {
    fn into_response(self) -> Response {
        let mut response = (self.error.status(), Json(self.error.envelope(Some(&self.trace_id)))).into_response();
        if let Self {
            error: BackroomError::BudgetExceeded { retry_after, .. },
            ..
        } = &self
            && let Ok(value) = laravel::http::HeaderValue::from_str(&retry_after.to_string())
        {
            response.headers_mut().insert(laravel::http::header::RETRY_AFTER, value);
        }
        // The Bearer mount counts an authorization refusal against the caller's guardrails
        // once the request is done; the mark says this reply was one.
        if self.error.is_forbidden() {
            response.extensions_mut().insert(crate::guardrails::Refused);
        }
        response
    }
}

/// Shorthand for results that fail with [`BackroomError`].
pub type BackroomResult<T> = Result<T, BackroomError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_convert_with_question_mark_and_keep_their_status() {
        fn seed(error: BackroomError) -> laravel::Result<()> {
            Err(error)?;
            Ok(())
        }
        for error in [
            BackroomError::Unauthenticated,
            BackroomError::forbidden(),
            BackroomError::NotFound,
            BackroomError::invalid_field("title", "Required."),
            BackroomError::Conflict("taken".into()),
            BackroomError::RecordChanged,
            BackroomError::Busy,
            BackroomError::Gone("expired".into()),
            BackroomError::Unsupported("create"),
            BackroomError::ForbiddenFields {
                message: "You can't change Status.".into(),
                fields: BTreeMap::from([("status".to_owned(), vec!["You can't change this field.".into()])]),
            },
            BackroomError::UniqueConflict {
                constraint: None,
                columns: vec!["sku".into()],
            },
            BackroomError::AfterCommit("mail failed".into()),
            BackroomError::TooManyRuns,
            BackroomError::RateLimited,
            BackroomError::QuotaExceeded,
            BackroomError::TooSlow(crate::i18n::msg!("error.too_slow")),
            BackroomError::AlreadyRan {
                reveal: Some(crate::action::WithheldReveal::new("Key", "Shown once.")),
                outcome: None,
            },
            BackroomError::OutcomeUnknown,
            BackroomError::Cancelled,
            BackroomError::RunLost,
            BackroomError::Internal("boom".into()),
        ] {
            let status = error.status();
            let converted = seed(error.clone()).unwrap_err();
            assert_eq!(converted.status(), status, "{error:?}");
            assert_eq!(BackroomError::from_laravel(converted).code(), error.code());
        }
    }

    #[test]
    fn statement_timeouts_are_recognized_by_their_codes() {
        assert!(timeout_code(Some("57014"), None), "PostgreSQL query_canceled");
        assert!(timeout_code(Some("HY000"), Some(3024)), "MySQL max_execution_time");
        assert!(timeout_code(Some("70100"), Some(1969)), "MariaDB max_statement_time");
        for (sqlstate, errno) in [
            (Some("57P01"), None),
            (Some("40P01"), None),
            (Some("HY000"), Some(1205)),
            (Some("23000"), Some(1062)),
            (None, None),
        ] {
            assert!(!timeout_code(sqlstate, errno), "{sqlstate:?} {errno:?}");
        }
        assert_eq!(
            BackroomError::TooSlow(crate::i18n::msg!("error.too_slow")).status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            BackroomError::TooSlow(crate::i18n::msg!("error.too_slow")).code(),
            "too_slow"
        );
        assert_eq!(BackroomError::QuotaExceeded.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(BackroomError::QuotaExceeded.code(), "quota_exceeded");
        assert_ne!(BackroomError::QuotaExceeded.code(), BackroomError::RateLimited.code());
    }

    /// A fixed-text variant's English (its `#[error]` text, or the public message) is
    /// its key's English in the message table, so the two can't drift.
    #[test]
    fn fixed_error_texts_match_the_message_table() {
        for error in [
            BackroomError::Unauthenticated,
            BackroomError::forbidden(),
            BackroomError::NotFound,
            BackroomError::invalid_field("x", "y"),
            BackroomError::UniqueConflict {
                constraint: None,
                columns: Vec::new(),
            },
            BackroomError::RecordChanged,
            BackroomError::RelationRace,
            BackroomError::Busy,
            BackroomError::TooManyRuns,
            BackroomError::RateLimited,
            BackroomError::QuotaExceeded,
            BackroomError::TooSlow(crate::i18n::msg!("error.too_slow")),
            BackroomError::AlreadyRan {
                reveal: None,
                outcome: None,
            },
            BackroomError::OutcomeUnknown,
            BackroomError::AfterCommit("x".to_owned()),
            BackroomError::Cancelled,
            BackroomError::RunLost,
            BackroomError::Config("x".to_owned()),
            BackroomError::Internal("x".to_owned()),
        ] {
            let key = error.message_key().unwrap_or_else(|| panic!("{error:?} has no key"));
            assert_eq!(
                crate::i18n::messages::render(key.key, &key.params),
                error.public_message(),
                "{error:?}"
            );
        }
        let revealed = crate::i18n::messages::render("error.already_ran_revealed", &BTreeMap::new());
        assert_eq!(revealed, already_ran_message(true));
        assert_eq!(
            BackroomError::Unsupported("create").message_key(),
            None,
            "a developer message stays plain"
        );
    }

    /// The envelope adds `key`, `params` and `field_keys` beside the English it had.
    #[test]
    fn the_envelope_carries_keys_beside_the_english() {
        let error = BackroomError::Validation {
            message: crate::i18n::msg!("error.validation_failed"),
            fields: BTreeMap::from([
                (
                    "name".to_owned(),
                    vec![crate::i18n::msg!("rule.max_length", count = 80)],
                ),
                ("code".to_owned(), vec!["Three digits.".into()]),
            ]),
        };
        assert_eq!(
            error.envelope(None),
            serde_json::json!({ "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                "key": "error.validation_failed",
                "params": {},
                "fields": { "code": ["Three digits."], "name": ["Must be at most 80 characters."] },
                "field_keys": { "code": [null], "name": [{ "key": "rule.max_length", "params": { "count": 80 } }] },
            } })
        );
        let plain = BackroomError::Conflict("No supplier page answered.".into()).envelope(None);
        assert!(plain["error"].get("key").is_none(), "{plain}");
        let fields = BackroomError::invalid_field("code", "Three digits.").envelope(None);
        assert!(
            fields["error"].get("field_keys").is_none(),
            "no keyed field message: {fields}"
        );
    }
}
