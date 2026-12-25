//! An allowed admin sees the panel as another person sees it.
//!
//! An impersonation is a row of `backroom_impersonations`, found by the session it was started in
//! (its `live_key`), never by a pointer in the session: whole-session saves at response time can't
//! start, revive or end one. At most one row is live per panel and session (a unique index), and
//! every transition is a conditional write that commits with its audit event.

use std::any::TypeId;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use laravel::auth::Authenticatable;
use laravel::db::{self, col, values};
use laravel::http::Request;
use laravel::model::{Column, Model, create, model};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::security::enforce;

/// The table.
pub(crate) const TABLE: &str = "backroom_impersonations";

/// The default time limit.
const DEFAULT_TTL: Duration = Duration::from_secs(60 * 60);

/// The settings of [`BackroomPanel::impersonation`](crate::BackroomPanel::impersonation), for user
/// model `U`: `.impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]))`.
pub struct Impersonation<U> {
    key: Option<&'static str>,
    roles: Option<Vec<String>>,
    check: Option<TargetCheck>,
    ttl: Duration,
    writes: bool,
    targets: Vec<String>,
    user: PhantomData<fn() -> U>,
}

/// The app's `can_be_impersonated(admin, target)`.
type TargetCheck = Arc<dyn Fn(Actor, Actor) -> BoxFuture<'static, laravel::Result<bool>> + Send + Sync>;

impl<U: Authenticatable + Model> Impersonation<U> {
    pub(crate) fn new() -> Self {
        Self {
            key: None,
            roles: None,
            check: None,
            ttl: DEFAULT_TTL,
            writes: false,
            targets: Vec::new(),
            user: PhantomData,
        }
    }

    /// The column whose value the session guard stores for a login (`User::id`). Its type must be
    /// the guard's `Authenticatable::Id`. Required.
    #[must_use]
    pub fn auth_key(mut self, column: Column<U, U::Id>) -> Self {
        self.key = Some(column.name());
        self
    }

    /// Who may impersonate (default: the panel's `admin_roles`).
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Who may be impersonated by whom. Its answer replaces the default rule (a target holding
    /// none of `admin_roles` and none of `roles`), so it can narrow or widen it.
    ///
    /// For a view of another panel (`target_panels`) it only narrows, and it gets the person
    /// as that panel resolves them, with no panel argument: a check that means something only on
    /// this panel refuses or allows them on the same terms. Nobody privileged on either panel is
    /// viewed as, whatever it answers.
    #[must_use]
    pub fn can_be_impersonated<F, Fut>(mut self, check: F) -> Self
    where
        F: Fn(Actor, Actor) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<bool>> + Send + 'static,
    {
        self.check = Some(Arc::new(move |admin, target| Box::pin(check(admin, target))));
        self
    }

    /// How long an impersonation lasts (default 60 minutes).
    #[must_use]
    pub const fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Whether the admin may change things as the person (default `false`: read-only).
    #[must_use]
    pub const fn writes(mut self, writes: bool) -> Self {
        self.writes = writes;
        self
    }

    /// The other panels whose people the impersonators may view, read-only. Each must
    /// accept this panel with `view_as_from`, for the same user model, and neither panel may
    /// declare tenancy (boot names the problem).
    #[must_use]
    pub fn target_panels<S: Into<String>>(mut self, ids: impl IntoIterator<Item = S>) -> Self {
        self.targets = ids.into_iter().map(Into::into).collect();
        self
    }

    pub(crate) fn erase(self) -> Config {
        Config {
            user: UserModel::of::<U>(),
            model_key: U::META.key.name(),
            key: self.key,
            roles: self.roles,
            check: self.check,
            ttl: self.ttl,
            writes: self.writes,
            targets: self.targets,
        }
    }
}

/// The session guard's user model `U`, without its type: what verifies a session login.
#[derive(Clone, Copy)]
pub(crate) struct UserModel {
    pub(crate) model: TypeId,
    pub(crate) model_name: &'static str,
    guarded: fn(&laravel_http::auth::Registry) -> bool,
    request_user: fn(&Request) -> bool,
}

impl UserModel {
    pub(crate) fn of<U: Authenticatable + Model>() -> Self {
        Self {
            model: TypeId::of::<U>(),
            model_name: std::any::type_name::<U>(),
            guarded: |registry| registry.definition::<U>().is_ok(),
            request_user: |request| request.extension::<laravel_http::auth::RequestUser<U>>().is_some(),
        }
    }

    /// Whether `request` carries a request-guard user of `U`.
    pub(crate) fn request_guarded(&self, request: &Request) -> bool {
        (self.request_user)(request)
    }

    /// Whether the session guard is registered for `U`.
    pub(crate) fn guarded(&self, registry: &laravel_http::auth::Registry) -> Result<(), String> {
        if (self.guarded)(registry) {
            Ok(())
        } else {
            Err(format!(
                "impersonation: no session guard is registered for `{}`",
                self.model_name
            ))
        }
    }
}

/// What a target panel declares with `view_as_from::<U>(ids)`.
#[derive(Clone)]
pub(crate) struct ViewAsFrom {
    pub(crate) user: UserModel,
    pub(crate) sources: Vec<String>,
}

/// [`Impersonation`] without its user type.
#[derive(Clone)]
pub(crate) struct Config {
    user: UserModel,
    model_key: &'static str,
    key: Option<&'static str>,
    roles: Option<Vec<String>>,
    check: Option<TargetCheck>,
    ttl: Duration,
    writes: bool,
    targets: Vec<String>,
}

impl Config {
    /// Whether `request` carries a request-guard user of `U`: it never runs as anyone else.
    pub(crate) fn request_guarded(&self, request: &Request) -> bool {
        (self.user.request_user)(request)
    }

    /// The user model.
    pub(crate) const fn user(&self) -> UserModel {
        self.user
    }

    /// The panels this panel's impersonators may view.
    pub(crate) fn targets(&self) -> &[String] {
        &self.targets
    }

    /// The time limit.
    pub(crate) const fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Whether viewing as someone keeps changes off.
    pub(crate) const fn read_only(&self) -> bool {
        !self.writes
    }

    /// The user resource: the one whose store is `U`'s model.
    pub(crate) fn resource<'a>(&self, rt: &'a PanelRuntime) -> Option<&'a Arc<dyn ErasedResource>> {
        rt.resources()
            .iter()
            .find(|res| res.store().model_type() == Some(self.user.model))
    }

    pub(crate) fn roles<'a>(&'a self, rt: &'a PanelRuntime) -> &'a [String] {
        self.roles.as_deref().unwrap_or_else(|| rt.admin_roles())
    }

    /// Why the declaration can't boot, if it can't (the guard is checked in `boot`).
    pub(crate) fn problem(&self, rt: &PanelRuntime) -> Option<String> {
        let Some(key) = self.key else {
            return Some("impersonation: set `auth_key(User::id)`, the column the session guard stores".to_owned());
        };
        let Some(res) = self.resource(rt) else {
            return Some(format!(
                "impersonation: `{}` has no registered resource (the button needs its rows)",
                self.user.model_name
            ));
        };
        let readable = key == self.model_key || res.field(key).is_some_and(|field| !field.is_write_only());
        (!readable).then(|| {
            format!(
                "impersonation: `auth_key` column `{key}` isn't a readable column of resource `{}`",
                res.slug()
            )
        })
    }
}

/// What an impersonating request carries in its context: who is really there.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Impersonating {
    /// The admin.
    pub impersonator: Actor,
    /// The impersonation's row.
    pub id: String,
    /// Whether changes are allowed.
    pub writes: bool,
    /// When it ends.
    pub expires_at: Timestamp,
    /// The panel the admin came from (`None`: an impersonation within one panel).
    pub source_panel: Option<String>,
}

/// A row of `backroom_impersonations`.
#[model(table = "backroom_impersonations")]
#[non_exhaustive]
pub struct ImpersonationRecord {
    /// ID (UUIDv7).
    pub id: String,
    /// The panel.
    pub panel: String,
    /// SHA-256 of the session id at start.
    pub session_hash: String,
    /// `<panel>:<session_hash>` while live; `None` once ended.
    pub live_key: Option<String>,
    /// The session login's canonical id at start.
    pub login_id: String,
    /// The admin.
    pub impersonator_id: String,
    /// The person.
    pub target_id: String,
    /// The person's record key in the user resource.
    pub target_key: String,
    /// Whether changes are allowed.
    pub writes: bool,
    /// Start.
    pub started_at: Timestamp,
    /// Expiry.
    pub expires_at: Timestamp,
    /// End.
    pub ended_at: Option<Timestamp>,
    /// Why it ended.
    pub end_reason: Option<String>,
    /// The operator's tenant at start (canonical; `None` for an exempt operator or
    /// without tenancy).
    pub tenant: Option<String>,
    /// Where the target stood at start ([`ActorTenant::identity_tag`]; `None` without
    /// tenancy). The session ends when that changes, whoever the operator is.
    ///
    /// [`ActorTenant::identity_tag`]: crate::tenancy::ActorTenant
    pub target_tenant: Option<String>,
    /// The panel a cross-panel view-as started from (`None`: within its own panel).
    pub source_panel: Option<String>,
}

/// The table's columns; the migration adds its indexes.
pub(crate) fn define(table: &mut laravel::db::schema::Blueprint) {
    table.string("id").length(64).primary();
    table.string("panel").length(128);
    // The panel a cross-panel view-as started from (`NULL`: within its own panel).
    table.string("source_panel").length(128).nullable();
    table.string("tenant").length(64).nullable();
    table.string("target_tenant").length(64).nullable();
    table.string("session_hash").length(64);
    table.string("live_key").length(200).nullable();
    table.string("login_id").length(128);
    table.string("impersonator_id").length(128);
    table.string("target_id").length(128);
    table.string("target_key").length(128);
    table.boolean("writes").default(false);
    table.timestamp("started_at");
    table.timestamp("expires_at");
    table.timestamp("ended_at").nullable();
    table.string("end_reason").length(32).nullable();
}

// --- The verified session login ------------------------------------------------------------

/// The request's session login, when it is one: the request authenticates as the model-
/// qualified user the session guard stores (`U` and its id, so a request guard for another model
/// with the same id is not it), and no request guard set a user of `U`.
pub(crate) async fn verified_login(rt: &PanelRuntime, request: &Request) -> Option<Value> {
    let config = rt.impersonation()?;
    match session_login(config.user(), request).await {
        Ok(Login::Session(login)) => Some(login),
        _ => None,
    }
}

/// Who authenticated a request, told apart before any row changes.
#[derive(Debug)]
pub(crate) enum Login {
    /// The model-qualified `U` the session stores, with no request guard.
    Session(Value),
    /// A request-guard user of any model.
    Guarded,
    /// No login.
    Missing,
}

/// Whether the request's session holds the login `user_id` itself. A guard that reads the request (a
/// bearer token's) names a user too, whom the session doesn't know. When both name the same person,
/// they are signed in here all the same.
pub(crate) fn holds_login(request: &Request, user_id: &Value) -> bool {
    request
        .extension::<laravel_http::session::Session>()
        .and_then(|session| session.get::<Value>(laravel_http::session::USER_ID_KEY))
        .is_some_and(|stored| stored == *user_id)
}

/// Classifies the request's login for user model `user`. A failed lookup is an
/// error, never "no login".
pub(crate) async fn session_login(user: UserModel, request: &Request) -> BackroomResult<Login> {
    // A failed lookup leaves every row as it is and answers `503`.
    let key = crate::model_shim::user_key(request).await.map_err(|error| {
        tracing::warn!(error = %error, "backroom: the session's login couldn't be read");
        BackroomError::Busy
    })?;
    let Some(key) = key else {
        return Ok(Login::Missing);
    };
    let stored = request
        .extension::<laravel_http::session::Session>()
        .and_then(|session| session.get::<Value>(laravel_http::session::USER_ID_KEY));
    match stored {
        Some(stored) if key == format!("{}:{stored}", user.model_name) && !(user.request_user)(request) => {
            Ok(Login::Session(stored))
        }
        _ => Ok(Login::Guarded),
    }
}

pub(crate) fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The session's `live_key` on panel `panel`, and the session hash.
pub(crate) fn live_key(panel: &str, request: &Request) -> Option<(String, String)> {
    let session = request.extension::<laravel_http::session::Session>()?;
    let hash = sha256(&session.id());
    Some((format!("{panel}:{hash}"), hash))
}

// --- The identity ---------------------------------------------------------------------------

/// The identity a screen was built for: 16 hex of SHA-256 over the panel, the actor, and the
/// live impersonation (or none).
pub fn identity(panel: &str, actor_id: &str, impersonation: Option<&str>) -> String {
    let digest = Sha256::digest(format!("{panel}\n{actor_id}\n{}", impersonation.unwrap_or("")).as_bytes());
    hex::encode(digest)[..16].to_owned()
}

/// The identity of `ctx`'s screen. Under tenancy, an own screen's identity names the
/// actor's tenant too, so a person who moves tenant with a page open resets it. A view-as screen
/// is pinned by its impersonation, which ends when a bound operator or target moves.
pub fn identity_of(rt: &PanelRuntime, ctx: &AdminContext) -> String {
    match ctx.impersonating() {
        Some(live) => identity(rt.id(), &ctx.actor.id, Some(&live.id)),
        None => own_identity(rt, ctx),
    }
}

/// The identity of `ctx`'s actor's own screen (no impersonation).
pub(crate) fn own_identity(rt: &PanelRuntime, ctx: &AdminContext) -> String {
    match rt.tenant_of(ctx).identity_tag() {
        None => identity(rt.id(), &ctx.actor.id, None),
        Some(tag) => identity(rt.id(), &format!("{}\n{tag}", ctx.actor.id), None),
    }
}

// --- The policy -----------------------------------------------------------------------------

/// Why the policy refused. The policy runs in five steps, and each refusal names its step:
///
/// 1. the panel declares impersonation, the admin may impersonate, and isn't impersonating already;
/// 2. the admin can see the person's user record;
/// 3. the record names a person the panel resolves, other than the admin (and, for a bound
///    operator, a bound person in their own tenant);
/// 4. the person isn't privileged (an admin or impersonator role);
/// 5. the app's check, when the panel declares one, which takes the role rule's place here.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// Step 1.
    NotAllowed,
    /// Step 1: already impersonating.
    Already,
    /// Step 2: the admin can't see the row.
    NotFound,
    /// Step 3: no actor, or the admin themself.
    Unavailable,
    /// Steps 4–5.
    TargetNotAllowed,
    /// The database or the app's check failed.
    Failed(BackroomError),
}

impl Refusal {
    /// The envelope.
    pub(crate) fn error(self) -> BackroomError {
        match self {
            Self::NotAllowed => BackroomError::Forbidden(msg!("impersonation.not_permitted")),
            Self::Already => BackroomError::Conflict(msg!("impersonation.already")),
            Self::NotFound => BackroomError::NotFound,
            Self::Unavailable | Self::TargetNotAllowed => {
                BackroomError::Forbidden(msg!("impersonation.target_not_allowed"))
            }
            Self::Failed(error) => error,
        }
    }

    /// The end reason of a re-check that failed.
    pub(crate) const fn reason(&self) -> &'static str {
        match self {
            Self::NotAllowed | Self::Already => "admin_lost_access",
            Self::NotFound | Self::Unavailable => "target_unavailable",
            Self::TargetNotAllowed | Self::Failed(_) => "target_not_allowed",
        }
    }
}

/// Without "already impersonating".
pub(crate) fn admin_may(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    let Some(config) = rt.impersonation() else {
        return false;
    };
    ctx.surface == Surface::Web
        && ctx.actor.kind == ActorKind::Human
        && ctx.actor.token_id.is_none()
        && !ctx.actor.is_read_only()
        && ctx.actor.has_any_role(config.roles(rt))
        // A bound operator needs a tenant.
        && !matches!(rt.tenant_of_actor(&ctx.actor), crate::tenancy::ActorTenant::Bound(None))
}

/// The user resource's slug, when the panel declares impersonation.
pub(crate) fn user_slug(rt: &PanelRuntime) -> Option<&str> {
    rt.impersonation()?.resource(rt).map(|res| res.slug())
}

/// `actor.can_impersonate` (step 1 alone).
pub fn can_impersonate(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    ctx.impersonating().is_none() && admin_may(rt, ctx)
}

/// Steps 4–5 for a resolved target, after step 3's tenant rule.
async fn target_allowed(rt: &PanelRuntime, config: &Config, admin: &Actor, target: &Actor) -> Result<bool, Refusal> {
    // A bound operator reaches only a bound target in their own tenant, whatever the
    // app's check says.
    if let crate::tenancy::ActorTenant::Bound(mine) = rt.tenant_of_actor(admin) {
        let theirs = rt.tenant_of_actor(target);
        if mine.is_none()
            || !matches!(theirs, crate::tenancy::ActorTenant::Bound(_))
            || theirs.record_tenant() != mine.map(|key| key.canonical())
        {
            return Err(Refusal::Unavailable);
        }
    }
    match &config.check {
        Some(check) => check(admin.clone(), target.clone())
            .await
            .map_err(|error| Refusal::Failed(BackroomError::from_laravel(error))),
        None => Ok(!target.has_any_role(rt.admin_roles()) && !target.has_any_role(config.roles(rt))),
    }
}

/// Steps 2–5 for the user record `key`, read with the admin's context: the person, and the
/// record's key as the store spells it (` 7` and `7` are one record; the audit names `7`).
pub(crate) async fn target(rt: &PanelRuntime, admin: &AdminContext, key: &str) -> Result<(Actor, String), Refusal> {
    let config = rt.impersonation().ok_or(Refusal::NotAllowed)?;
    let (user_id, canonical) = user_of(rt, config, admin, key).await?;
    let target = match rt.resolve_human(user_id).await {
        Ok(target) => target,
        Err(BackroomError::Unauthenticated) => return Err(Refusal::Unavailable),
        Err(error) => return Err(Refusal::Failed(error)),
    };
    if target.id == admin.actor.id {
        return Err(Refusal::Unavailable);
    }
    if !target_allowed(rt, config, &admin.actor, &target).await? {
        return Err(Refusal::TargetNotAllowed);
    }
    Ok((target, canonical))
}

/// Steps 2–3 up to the user id: the user record `key` read with the admin's context on `rt`, its
/// `auth_key` value, and the record's key as the store spells it.
pub(crate) async fn user_of(
    rt: &PanelRuntime,
    config: &Config,
    admin: &AdminContext,
    key: &str,
) -> Result<(Value, String), Refusal> {
    let res = config.resource(rt).ok_or(Refusal::NotFound)?;
    let row = match enforce::get_unprojected(res.as_ref(), admin, key).await {
        Ok(row) => row,
        Err(BackroomError::NotFound | BackroomError::Forbidden(_)) => return Err(Refusal::NotFound),
        Err(error) => return Err(Refusal::Failed(error)),
    };
    let canonical = row
        .get(res.id_field())
        .and_then(enforce::key_text)
        .unwrap_or_else(|| key.to_owned());
    match config.key.and_then(|column| row.get(column)) {
        Some(Value::Null) | None => Err(Refusal::Unavailable),
        Some(id) => Ok((id.clone(), canonical)),
    }
}

/// The app's check, when declared.
pub(crate) async fn app_allows(config: &Config, admin: &Actor, target: &Actor) -> Result<bool, Refusal> {
    match &config.check {
        Some(check) => check(admin.clone(), target.clone())
            .await
            .map_err(|error| Refusal::Failed(BackroomError::from_laravel(error))),
        None => Ok(true),
    }
}

/// The roles that make a person privileged on `rt` (its admin roles, and its
/// impersonators' roles when it declares impersonation).
pub(crate) fn privileged_roles(rt: &PanelRuntime) -> Vec<String> {
    let mut roles = rt.admin_roles().to_vec();
    if let Some(config) = rt.impersonation() {
        roles.extend(config.roles(rt).iter().cloned());
    }
    roles
}

/// The rows of a user-resource list page (state rows, before projection) the admin may view
/// as: steps 3–5, with one batched resolution when the panel has one. `None` on other resources
/// and for people who can't impersonate.
pub(crate) async fn impersonatable(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rows: &[Value],
) -> Option<Vec<String>> {
    let config = rt.impersonation()?;
    if config.resource(rt)?.slug() != res.slug() || !can_impersonate(rt, ctx) {
        return None;
    }
    let column = config.key?;
    // A row in trash can't be viewed as (Start reads live rows only).
    let pairs: Vec<(String, Value)> = rows
        .iter()
        .filter(|row| !crate::lifecycle::is_trashed(res, row))
        .filter_map(|row| {
            let key = crate::security::enforce::key_text(row.get(res.id_field())?)?;
            let user_id = row.get(column).filter(|id| !id.is_null())?.clone();
            Some((key, user_id))
        })
        .collect();
    let resolved = match rt
        .resolve_humans(pairs.iter().map(|(_, id)| id.clone()).collect())
        .await
    {
        Ok(resolved) => resolved,
        Err(error) => {
            tracing::warn!(error = %error, "backroom: impersonation targets couldn't be resolved");
            return Some(Vec::new());
        }
    };
    let mut allowed = Vec::new();
    for (key, user_id) in pairs {
        let Some(target) = resolved.get(&crate::human_actor_id(&user_id)) else {
            continue;
        };
        if target.id != ctx.actor.id && matches!(target_allowed(rt, config, &ctx.actor, target).await, Ok(true)) {
            allowed.push(key);
        }
    }
    Some(allowed)
}

/// `RecordResponse.can_impersonate` for record `key` of `res`.
pub(crate) async fn can_view_as(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    key: &str,
) -> Option<bool> {
    let config = rt.impersonation()?;
    if config.resource(rt)?.slug() != res.slug() {
        return None;
    }
    Some(can_impersonate(rt, ctx) && target(rt, ctx, key).await.is_ok())
}

// --- Resolution and transitions ---------------------------------------------------------------

/// What a session request finds.
pub(crate) enum Resolved {
    /// No live impersonation: the request runs as the session login.
    None,
    /// The request runs as `target`.
    Live(Box<(Actor, Impersonating)>),
    /// The row just ended: the screen it was built for is gone.
    Ended,
}

pub(crate) async fn live_row(panel: &str, request: &Request) -> BackroomResult<Option<ImpersonationRecord>> {
    let Some((key, _)) = live_key(panel, request) else {
        return Ok(None);
    };
    Ok(ImpersonationRecord::query()
        .use_write_connection()
        .filter(ImpersonationRecord::live_key.eq(key))
        .first()
        .await?)
}

/// The session request's impersonation, re-checked. `admin` is the session login's context.
pub(crate) async fn resolve(rt: &PanelRuntime, request: &Request, admin: &AdminContext) -> BackroomResult<Resolved> {
    if rt.impersonation().is_none() {
        return Ok(Resolved::None);
    }
    let Some(login) = verified_login(rt, request).await else {
        return Ok(Resolved::None);
    };
    // A cross row is `view_as::context`'s, never this panel's own.
    let Some(row) = live_row(rt.id(), request)
        .await?
        .filter(|row| row.source_panel.is_none())
    else {
        return Ok(Resolved::None);
    };
    let reason = if row.expires_at <= crate::clock::timestamp() {
        Some("ttl")
    } else if row.login_id != crate::human_actor_id(&login) {
        Some("login_changed")
    } else if !admin_may(rt, admin) {
        Some("admin_lost_access")
    } else {
        None
    };
    if let Some(reason) = reason {
        end(rt, &row, reason, admin).await?;
        return Ok(Resolved::Ended);
    }
    match target(rt, admin, &row.target_key).await {
        // Both people are still in the tenant the session started in.
        Ok((target, _)) if target.id == row.target_id && !same_tenant(rt, &row, &admin.actor, &target) => {
            end(rt, &row, "target_unavailable", admin).await?;
            Ok(Resolved::Ended)
        }
        Ok((target, _)) if target.id == row.target_id => {
            // A row that allows changes is read again after the checks above (an app's
            // `can_be_impersonated` may take its time): a Stop or the TTL in between ends this
            // request's view instead of letting it change things as the person.
            if row.writes && !still_live(rt, &row, admin).await? {
                return Ok(Resolved::Ended);
            }
            let live = Impersonating {
                impersonator: admin.actor.clone(),
                id: row.id,
                writes: row.writes,
                expires_at: row.expires_at,
                source_panel: None,
            };
            Ok(Resolved::Live(Box::new((target, live))))
        }
        Ok(_) => {
            end(rt, &row, "target_unavailable", admin).await?;
            Ok(Resolved::Ended)
        }
        Err(Refusal::Failed(error)) => Err(error),
        Err(refusal) => {
            end(rt, &row, refusal.reason(), admin).await?;
            Ok(Resolved::Ended)
        }
    }
}

/// Whether the operator and the target are still where `row` started: a bound
/// operator and their target both in the stored tenant, an exempt operator still exempt.
fn same_tenant(rt: &PanelRuntime, row: &ImpersonationRecord, admin: &Actor, target: &Actor) -> bool {
    // The target stands where it did, so a page open under the view-as identity writes there.
    if rt.tenant_of_actor(target).identity_tag() != row.target_tenant {
        return false;
    }
    match rt.tenant_of_actor(admin) {
        crate::tenancy::ActorTenant::Off => true,
        crate::tenancy::ActorTenant::Exempt(_) => row.tenant.is_none(),
        operator => {
            row.tenant.is_some()
                && operator.record_tenant() == row.tenant
                && rt.tenant_of_actor(target).record_tenant() == row.tenant
        }
    }
}

/// Whether `row` is still live and unexpired, read again. The clock is read after the row, so a
/// row that expires while the query runs counts as expired; one that expired ends through the
/// audited `ttl` transition.
async fn still_live(rt: &PanelRuntime, row: &ImpersonationRecord, admin: &AdminContext) -> BackroomResult<bool> {
    let fresh = ImpersonationRecord::query()
        .use_write_connection()
        .filter(ImpersonationRecord::id.eq(row.id.clone()))
        .first()
        .await?;
    let Some(fresh) = fresh.filter(|fresh| fresh.live_key.is_some()) else {
        return Ok(false);
    };
    if fresh.expires_at <= crate::clock::timestamp() {
        end(rt, &fresh, "ttl", admin).await?;
        return Ok(false);
    }
    Ok(true)
}

/// The session login no longer resolves: its live row ends with `admin_lost_access` (or
/// `login_changed`, when the session now holds someone else), the stored `impersonator_id` as the
/// audit actor. A request-guard user never touches the session's row. Best effort (the request is
/// refused anyway).
pub(crate) async fn admin_gone(rt: &PanelRuntime, request: &Request, trace_id: &str) {
    let Some(config) = rt.impersonation() else {
        return;
    };
    if config.request_guarded(request) {
        return;
    }
    let Some(login) = verified_login(rt, request).await else {
        return;
    };
    let ended = async {
        // `admin_gone` never touches a cross row.
        let Some(row) = live_row(rt.id(), request)
            .await?
            .filter(|row| row.source_panel.is_none())
        else {
            return Ok(());
        };
        let reason = if row.login_id == crate::human_actor_id(&login) {
            "admin_lost_access"
        } else {
            "login_changed"
        };
        end(rt, &row, reason, &row_admin(rt, &row, trace_id)).await.map(|_| ())
    };
    if let Err(error) = ended.await {
        tracing::warn!(error = %error, "backroom: ending an impersonation failed");
    }
}

/// The session's live key while it holds a login, read before authentication: when the login's
/// user can't be loaded any more, authentication invalidates the session.
pub(crate) fn logged_in_key(rt: &PanelRuntime, request: &Request) -> Option<String> {
    // Also on a panel others view as someone.
    if rt.impersonation().is_none() && rt.view_as_from().is_none() {
        return None;
    }
    let session = request.extension::<laravel_http::session::Session>()?;
    session.get::<Value>(laravel_http::session::USER_ID_KEY)?;
    live_key(rt.id(), request).map(|(key, _)| key)
}

/// The session's login is gone (`key` from [`logged_in_key`], read before authentication):
/// its live row ends with `admin_lost_access`. Best effort (the request is refused anyway).
pub(crate) async fn login_gone(rt: &PanelRuntime, key: Option<String>, trace_id: &str) {
    if let Err(error) = end_gone_login(rt, key, trace_id).await {
        tracing::warn!(error = %error, "backroom: ending an impersonation failed");
    }
}

/// [`login_gone`], failing when the row couldn't be ended: an explicit Stop answers that.
pub(crate) async fn end_gone_login(rt: &PanelRuntime, key: Option<String>, trace_id: &str) -> BackroomResult<()> {
    let Some(key) = key else {
        return Ok(());
    };
    let Some(row) = ImpersonationRecord::query()
        .use_write_connection()
        .filter(ImpersonationRecord::live_key.eq(key))
        .first()
        .await?
    else {
        return Ok(());
    };
    // Time running out comes first.
    let reason = if row.expires_at <= crate::clock::timestamp() {
        "ttl"
    } else {
        "admin_lost_access"
    };
    end(rt, &row, reason, &row_admin(rt, &row, trace_id)).await.map(|_| ())
}

/// The lifecycle audit entry of `row`.
fn lifecycle(
    rt: &PanelRuntime,
    row: &ImpersonationRecord,
    event: &str,
    reason: Option<&str>,
    now: Timestamp,
) -> AuditEntry {
    let slug = rt
        .impersonation()
        .and_then(|config| config.resource(rt))
        .map(|res| res.slug().to_owned());
    let mut after = json!({ "target": row.target_id, "impersonation": row.id });
    if event != "impersonation.started" {
        let minutes = now.duration_since(row.started_at).as_secs() / 60;
        after["minutes"] = json!(minutes);
    }
    if let Some(reason) = reason {
        after["reason"] = json!(reason);
    }
    let mut entry = AuditEntry::new(event, Outcome::Ok)
        .record(row.target_key.clone())
        .subject(row.target_key.clone());
    if let Some(slug) = slug {
        entry = entry.resource(slug);
    }
    entry.after = Some(after);
    entry
}

/// The admin's own context for a lifecycle row: no impersonation, so `impersonator_id` stays empty.
fn as_admin(ctx: &AdminContext) -> AdminContext {
    ctx.without_impersonation()
}

/// The context of the admin who started `row`, from its stored `impersonator_id` (the session's
/// login may be someone else by now, or gone).
pub(crate) fn row_admin(rt: &PanelRuntime, row: &ImpersonationRecord, trace_id: &str) -> AdminContext {
    let actor = Actor {
        id: row.impersonator_id.clone(),
        kind: ActorKind::Human,
        roles: Vec::new(),
        token_id: None,
        on_behalf_of: None,
        access_mode: crate::AccessMode::ReadOnly,
        claims: Default::default(),
    };
    rt.context(actor, Surface::Web, trace_id)
}

/// Ends `row` with `reason`, if it is still live, with its audit event in the same transaction.
/// The event names the admin who started it, whoever ends it (`login_changed` ends it from the
/// next login's request). `true` when this call ended it.
pub(crate) async fn end(
    rt: &PanelRuntime,
    row: &ImpersonationRecord,
    reason: &str,
    admin: &AdminContext,
) -> BackroomResult<bool> {
    // A cross row ends with an event on both panels.
    if let Some(source) = &row.source_panel {
        return crate::view_as::end(rt, row, source, reason, &admin.trace_id).await;
    }
    let admin = if admin.actor.id == row.impersonator_id {
        as_admin(admin)
    } else {
        row_admin(rt, row, &admin.trace_id)
    };
    enforce::transaction(Some(None), async || {
        let now = crate::clock::timestamp();
        let changed = db::table(TABLE)
            .filter(col("id").eq(row.id.clone()) & col("live_key").is_not_null())
            .update(values! { ended_at: now, end_reason: reason, live_key: Option::<String>::None })
            .await?;
        if changed == 1 {
            let (event, reason) = if reason == "stopped" {
                ("impersonation.stopped", None)
            } else {
                ("impersonation.ended", Some(reason))
            };
            audit::record(&admin, lifecycle(rt, row, event, reason, now)).await?;
        }
        Ok(changed == 1)
    })
    .await
}

/// Starts impersonating `target` (record `key`) in the request's session.
pub(crate) async fn start(
    rt: &PanelRuntime,
    request: &Request,
    admin: &AdminContext,
    login: &Value,
    key: &str,
    target: &Actor,
) -> BackroomResult<ImpersonationRecord> {
    let config = rt.impersonation().ok_or(BackroomError::NotFound)?;
    let (live_key, session_hash) =
        live_key(rt.id(), request).ok_or_else(|| BackroomError::Forbidden(msg!("impersonation.no_session")))?;
    let admin = as_admin(admin);
    let now = crate::clock::timestamp();
    let id = laravel::str::uuid7().to_string();
    let expires_at = now.checked_add(config.ttl).unwrap_or(Timestamp::MAX);
    let inserted = enforce::transaction(Some(None), async || {
        let row = create!(ImpersonationRecord {
            id: id.clone(),
            panel: rt.id(),
            session_hash: session_hash.clone(),
            live_key: Some(live_key.clone()),
            login_id: crate::human_actor_id(login),
            impersonator_id: admin.actor.id.clone(),
            target_id: target.id.clone(),
            target_key: key,
            writes: config.writes,
            started_at: now,
            expires_at: expires_at,
            tenant: admin.tenant().record_tenant(),
            target_tenant: rt.tenant_of_actor(target).identity_tag(),
            source_panel: Option::<String>::None,
        })
        .await
        .map_err(|error| {
            if db::is_unique_violation(&error) {
                Refusal::Already.error()
            } else {
                BackroomError::from_laravel(error)
            }
        })?;
        audit::record(&admin, lifecycle(rt, &row, "impersonation.started", None, now)).await?;
        Ok(row)
    })
    .await;
    match inserted {
        // A unique violation the database reported as a constraint error at commit.
        Err(BackroomError::UniqueConflict { .. }) => Err(Refusal::Already.error()),
        other => other,
    }
}

/// What `DELETE /impersonation` did.
pub(crate) enum Stopped {
    /// Nothing was live.
    Inactive,
    /// The row ended (`stopped`).
    Ended,
    /// The screen isn't this impersonation's, or the login changed: `409`.
    Mismatch,
}

/// Stops the session's live row when `sent` is its identity. The policy isn't checked again.
pub(crate) async fn stop(
    rt: &PanelRuntime,
    request: &Request,
    admin: &AdminContext,
    login: &Value,
    sent: Option<&str>,
) -> BackroomResult<Stopped> {
    let Some(row) = live_row(rt.id(), request).await? else {
        return Ok(Stopped::Inactive);
    };
    if row.login_id != crate::human_actor_id(login) {
        end(rt, &row, "login_changed", admin).await?;
        return Ok(Stopped::Mismatch);
    }
    if sent != Some(identity(rt.id(), &row.target_id, Some(&row.id)).as_str()) {
        return Ok(Stopped::Mismatch);
    }
    end(rt, &row, "stopped", admin).await?;
    Ok(Stopped::Ended)
}

/// Ends live rows past their expiry with `ttl`, up to `limit`; how many this call ended.
pub async fn sweep(rt: &PanelRuntime, limit: u64) -> BackroomResult<u64> {
    let now = crate::clock::timestamp();
    let rows = ImpersonationRecord::query()
        .use_write_connection()
        .filter(
            ImpersonationRecord::live_key.is_not_null()
                & ImpersonationRecord::panel.eq(rt.id())
                & ImpersonationRecord::expires_at.le(now),
        )
        .limit(limit)
        .get()
        .await?;
    let mut ended = 0;
    for row in rows {
        let actor = Actor {
            id: row.impersonator_id.clone(),
            kind: ActorKind::Human,
            roles: Vec::new(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::ReadOnly,
            claims: Default::default(),
        };
        let ctx = rt
            .context(actor, Surface::Web, laravel::str::uuid7().to_string())
            .kernel();
        if end(rt, &row, "ttl", &ctx).await? {
            ended += 1;
        }
    }
    // Live cross rows whose edge is gone end too (on a panel without a verifier, this
    // is how they end).
    ended += crate::view_as::sweep_orphans(rt, limit).await?;
    Ok(ended)
}

// --- The gate --------------------------------------------------------------------------------

/// What an entry point does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gate {
    /// A read: always allowed.
    Read,
    /// A change: refused while read-only.
    Write,
    /// Never while impersonating.
    Never,
}

/// Refuses `gate` while `ctx` is impersonating (`403`, keyed); a no-op otherwise.
///
/// # Errors
///
/// `403 impersonation.read_only` or `impersonation.not_allowed`.
pub fn gate(ctx: &AdminContext, gate: Gate) -> BackroomResult<()> {
    match (ctx.impersonating(), gate) {
        (None, _) | (Some(_), Gate::Read) => Ok(()),
        (Some(live), Gate::Write) if live.writes => Ok(()),
        (Some(_), Gate::Write) => Err(BackroomError::Forbidden(msg!("impersonation.read_only"))),
        (Some(_), Gate::Never) => Err(BackroomError::Forbidden(msg!("impersonation.not_allowed"))),
    }
}

/// The manifest's `actor.impersonation`.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A view-as session (`backroom::impersonation::ManifestImpersonation`).")
)]
#[non_exhaustive]
pub struct ManifestImpersonation {
    /// Whether changes are off.
    pub read_only: bool,
    /// When it ends.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub expires_at: Timestamp,
    /// The panel the admin came from (`{panel, name, url}`), for a cross-panel view.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "crate::wire::manifest::ImpersonationSource",
            description = "The panel the admin came from, for a cross-panel view."
        )
    )]
    pub from: Option<Value>,
}
