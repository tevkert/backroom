//! Scoped Bearer tokens: `bkrm_…` secrets stored only as `hex(sha256(raw))`.
//!
//! Policy (fail-closed):
//! * Only a **human**, non-read-only actor holding one of the panel's `admin_roles` may mint,
//!   list, or revoke tokens. Agents and services never can, whatever roles they hold.
//! * Minted roles must be a subset of the creator's roles.
//! * `human` tokens may only be minted for the creator's own `actor_id` (or from the
//!   `backroom:token` console command).

use laravel::db::Json;
use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError};
use crate::i18n::msg;
use crate::security::enforce::{Ended, transaction, transaction_ended};

pub(crate) mod assistant;

/// The tokens table.
pub const TABLE: &str = "backroom_tokens";

/// The prefix of every raw token.
pub const TOKEN_PREFIX: &str = "bkrm_";

/// `last_used_at` is refreshed at most this often, so reads with a token are not writes.
const LAST_USED_PRECISION: laravel::time::SignedDuration = laravel::time::SignedDuration::from_secs(60);

const SECRET_LENGTH: usize = 48;
const DISPLAY_PREFIX_LENGTH: usize = 12;

/// A token as listed (never includes the secret or its hash).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A token as listed (`backroom::security::tokens::TokenRecord`): never its secret or hash.")
)]
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
#[non_exhaustive]
pub struct TokenRecord {
    /// Token ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The actor the token authenticates as.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The actor it authenticates as."))]
    pub actor_id: String,
    /// The actor's kind.
    pub actor_kind: ActorKind,
    /// The token's role ceiling.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Its role ceiling."))]
    pub roles: Vec<String>,
    /// Whether the token is read-only (`access_mode == ReadOnly`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Whether it is read-only."))]
    pub read_only: bool,
    /// The token's access mode.
    pub access_mode: crate::AccessMode,
    /// The person a delegated token acts for.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The person a delegated token acts for.")
    )]
    pub on_behalf_of: Option<String>,
    /// The first characters of the raw token, for recognition.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The first characters of the raw token.")
    )]
    pub token_prefix: String,
    /// Expiry.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub expires_at: Option<Timestamp>,
    /// Last successful use.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub last_used_at: Option<Timestamp>,
    /// Revocation time.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub revoked_at: Option<Timestamp>,
    /// Who minted it.
    pub created_by_id: String,
    /// When it was minted.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub created_at: Timestamp,
    /// An agent's or service's claims; `None` when the stored set is unreadable (the
    /// token is then refused). A human token's are always empty: it acts with the live resolver's.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "An agent's or service's claims (`null` when the stored set is unreadable). The claim\nlanguage is the app's own."
        )
    )]
    pub claims: Option<crate::claims::Claims>,
    /// The stored claims don't decode or break a limit; the token acts as no one.
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The stored claims don't decode or break a limit.")
    )]
    pub claims_invalid: bool,
    /// The stored access mode doesn't decode, or is `standard` on a token that acts for nobody; the
    /// token acts as no one.
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The stored access mode doesn't decode, or needs an owner the token doesn't have.")
    )]
    pub mode_invalid: bool,
    /// The OAuth client that minted it (`backroom-cli` or `brc_…`); `None` otherwise.
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The OAuth client that minted it.")
    )]
    pub oauth_client_id: Option<String>,
    /// That client's name, when listed (`None` once a registered client is pruned).
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "That client's name, when listed.")
    )]
    pub oauth_client_name: Option<String>,
    /// The resource an OAuth token is bound to (`mcp` or `api`); `None` for a token
    /// minted by hand, which serves both (a person's serves the API only).
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The resource an OAuth token is bound to (`mcp` or `api`).")
    )]
    pub oauth_resource: Option<String>,
    /// The token's tripped circuit breaker: a guardrail froze it to this mode until a
    /// person clears it. `None` when it isn't tripped.
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Its tripped circuit breaker (`null` when it isn't tripped).")
    )]
    pub tripped: Option<crate::guardrails::TrippedSummary>,
    /// Whether the caller may clear the trip (server-computed for each reply; `false` from the
    /// store).
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Whether the caller may clear its trip.")
    )]
    pub can_clear_trip: bool,
    /// Whether it is the panel assistant's, which backroom makes and keeps itself.
    #[serde(default)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Whether it is the panel assistant's, which backroom makes and keeps itself.")
    )]
    pub managed: bool,
    /// The stored trip names something other than `read_only`: the token acts as no one.
    #[serde(skip)]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) trip_invalid: bool,
    /// The stored trip's own identity (`tripped_trace`): a clear names the trip it read, so it
    /// never clears a newer one.
    #[serde(skip)]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) trip_id: Option<String>,
}

#[model(table = "backroom_tokens")]
pub(crate) struct StoredToken {
    id: String,
    /// The panel the token belongs to.
    panel: String,
    name: String,
    actor_id: String,
    actor_kind: ActorKind,
    roles: Json<Vec<String>>,
    read_only: bool,
    access_mode: String,
    on_behalf_of: Option<String>,
    token_prefix: String,
    token_hash: String,
    expires_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
    created_by_id: String,
    created_at: Timestamp,
    claims_json: Option<String>,
    oauth_client_id: Option<String>,
    oauth_resource: Option<String>,
    tripped_mode: Option<String>,
    tripped_at: Option<Timestamp>,
    tripped_reason: Option<String>,
    tripped_trace: Option<String>,
}

/// A token row as a database without the circuit breaker's columns holds it, for
/// `backroom:preflight` to report on such a database. Nothing else reads it, so a server on one
/// fails closed.
#[derive(laravel::db::FromRow)]
struct LegacyToken {
    id: String,
    panel: String,
    name: String,
    actor_id: String,
    actor_kind: ActorKind,
    roles: Json<Vec<String>>,
    read_only: bool,
    access_mode: String,
    on_behalf_of: Option<String>,
    token_prefix: String,
    token_hash: String,
    expires_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
    created_by_id: String,
    created_at: Timestamp,
    claims_json: Option<String>,
    oauth_client_id: Option<String>,
    oauth_resource: Option<String>,
}

/// The columns [`LegacyToken`] reads.
const LEGACY_COLUMNS: [&str; 19] = [
    "id",
    "panel",
    "name",
    "actor_id",
    "actor_kind",
    "roles",
    "read_only",
    "access_mode",
    "on_behalf_of",
    "token_prefix",
    "token_hash",
    "expires_at",
    "last_used_at",
    "revoked_at",
    "created_by_id",
    "created_at",
    "claims_json",
    "oauth_client_id",
    "oauth_resource",
];

tokio::task_local! {
    /// Set while `backroom:preflight` scans a database whose tokens table predates the circuit
    /// breaker.
    static LEGACY: ();
}

/// Runs `work` reading tokens without the circuit breaker's columns (an unmigrated database).
pub(crate) async fn with_legacy_columns<F: std::future::Future>(work: F) -> F::Output {
    LEGACY.scope((), work).await
}

impl From<LegacyToken> for TokenRecord {
    fn from(row: LegacyToken) -> Self {
        let _ = (&row.panel, &row.token_hash);
        from_stored(Stored {
            id: row.id,
            name: row.name,
            actor_id: row.actor_id,
            actor_kind: row.actor_kind,
            roles: row.roles.0,
            read_only: row.read_only,
            access_mode: row.access_mode,
            on_behalf_of: row.on_behalf_of,
            token_prefix: row.token_prefix,
            expires_at: row.expires_at,
            last_used_at: row.last_used_at,
            revoked_at: row.revoked_at,
            created_by_id: row.created_by_id,
            created_at: row.created_at,
            claims_json: row.claims_json,
            oauth_client_id: row.oauth_client_id,
            oauth_resource: row.oauth_resource,
            tripped: (None, None, None, None),
        })
    }
}

/// A stored token's values, whichever columns its table has.
struct Stored {
    id: String,
    name: String,
    actor_id: String,
    actor_kind: ActorKind,
    roles: Vec<String>,
    read_only: bool,
    access_mode: String,
    on_behalf_of: Option<String>,
    token_prefix: String,
    expires_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
    created_by_id: String,
    created_at: Timestamp,
    claims_json: Option<String>,
    oauth_client_id: Option<String>,
    oauth_resource: Option<String>,
    tripped: (Option<String>, Option<Timestamp>, Option<String>, Option<String>),
}

impl From<StoredToken> for TokenRecord {
    fn from(stored: StoredToken) -> Self {
        let managed = assistant::is_managed(&stored);
        let mut record = from_stored(Stored {
            id: stored.id,
            name: stored.name,
            actor_id: stored.actor_id,
            actor_kind: stored.actor_kind,
            roles: stored.roles.0,
            read_only: stored.read_only,
            access_mode: stored.access_mode,
            on_behalf_of: stored.on_behalf_of,
            token_prefix: stored.token_prefix,
            expires_at: stored.expires_at,
            last_used_at: stored.last_used_at,
            revoked_at: stored.revoked_at,
            created_by_id: stored.created_by_id,
            created_at: stored.created_at,
            claims_json: stored.claims_json,
            oauth_client_id: stored.oauth_client_id,
            oauth_resource: stored.oauth_resource,
            tripped: (
                stored.tripped_mode,
                stored.tripped_at,
                stored.tripped_reason,
                stored.tripped_trace,
            ),
        });
        record.managed = managed;
        record
    }
}

/// The record of a stored token.
fn from_stored(stored: Stored) -> TokenRecord {
    {
        // `NULL` is no claims; a value that doesn't decode is a refused state.
        let claims = match stored.claims_json.as_deref() {
            None => Some(crate::claims::Claims::new()),
            Some(text) => serde_json::from_str::<crate::claims::Claims>(text).ok(),
        };
        // An undelegated token whose stored `read_only` is set is read-only whatever its
        // mode says (an older minter writes `read_only` with the column's `full` default).
        let parsed = crate::AccessMode::parse(&stored.access_mode);
        let access_mode = match parsed {
            _ if stored.read_only && stored.on_behalf_of.is_none() => crate::AccessMode::ReadOnly,
            Some(mode) => mode,
            None => crate::AccessMode::ReadOnly,
        };
        // A trip freezes its token; any other stored mode is a refused state.
        let (tripped_mode, tripped_at, tripped_reason, trip_id) = stored.tripped;
        let (tripped, trip_invalid) = match tripped_mode.as_deref().map(crate::AccessMode::parse) {
            None => (None, false),
            Some(Some(mode @ crate::AccessMode::ReadOnly)) => (
                Some(crate::guardrails::TrippedSummary {
                    mode,
                    at: tripped_at.unwrap_or(stored.created_at),
                    reason: tripped_reason.unwrap_or_default(),
                }),
                false,
            ),
            Some(_) => (None, true),
        };
        TokenRecord {
            claims_invalid: claims.is_none(),
            mode_invalid: match parsed {
                None => true,
                // Nobody could confirm for it.
                Some(mode) => mode == crate::AccessMode::Standard && stored.on_behalf_of.is_none(),
            },
            claims,
            tripped,
            can_clear_trip: false,
            managed: false,
            trip_invalid,
            trip_id,
            id: stored.id,
            name: stored.name,
            actor_id: stored.actor_id,
            actor_kind: stored.actor_kind,
            roles: stored.roles,
            read_only: access_mode == crate::AccessMode::ReadOnly,
            access_mode,
            on_behalf_of: stored.on_behalf_of,
            token_prefix: stored.token_prefix,
            expires_at: stored.expires_at,
            last_used_at: stored.last_used_at,
            revoked_at: stored.revoked_at,
            created_by_id: stored.created_by_id,
            created_at: stored.created_at,
            oauth_client_name: stored
                .oauth_client_id
                .as_deref()
                .and_then(|id| crate::oauth::clients::builtin_name(id, None)),
            oauth_client_id: stored.oauth_client_id,
            oauth_resource: stored.oauth_resource,
        }
    }
}

impl TokenRecord {
    /// Whether something stored with the token doesn't read (its claims, its mode or its trip): such
    /// a token acts as no one, also where a context resolved before still holds its actor.
    pub(crate) const fn is_unreadable(&self) -> bool {
        self.claims_invalid || self.mode_invalid || self.trip_invalid
    }

    /// Names a built-in client in `ctx`'s language, as a list does (the record from the store
    /// names it in English); a registered client's name stays as found, with no lookup.
    pub(crate) fn name_builtin_client(&mut self, ctx: &crate::AdminContext) {
        if let Some(name) = self
            .oauth_client_id
            .as_deref()
            .and_then(|id| crate::oauth::clients::builtin_name(id, Some(ctx)))
        {
            self.oauth_client_name = Some(name);
        }
    }

    /// Whether the token is currently usable.
    pub fn is_active(&self, now: Timestamp) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|expires| expires > now)
    }

    /// The actor as stored: the token's own roles, never re-resolved. Only [`live_actor`] turns a
    /// token into an actor.
    pub(crate) fn stored_actor(&self) -> Actor {
        Actor {
            id: self.actor_id.clone(),
            kind: self.actor_kind,
            roles: self.roles.clone(),
            token_id: Some(self.id.clone()),
            on_behalf_of: self.on_behalf_of.clone(),
            access_mode: self.access_mode,
            claims: self.claims.clone().unwrap_or_default(),
        }
    }
}

/// What to mint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MintRequest {
    /// Display name.
    pub name: String,
    /// The actor the token authenticates as, such as `agent:moderator`. A delegated token's is
    /// filled from its owner and label when empty.
    #[serde(default)]
    pub actor_id: String,
    /// The actor's kind.
    pub actor_kind: ActorKind,
    /// The token's roles.
    #[serde(default)]
    pub roles: Vec<String>,
    /// Read-only token (`access_mode: read_only`).
    #[serde(default)]
    pub read_only: bool,
    /// The token's access mode (`read_only` or `full` when absent). Left out of the JSON
    /// when absent, so an older request's idempotency hash is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<crate::AccessMode>,
    /// The person a delegated token acts for (`user:42`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    /// A delegated token's label, the last part of its agent id
    /// (`agent:{owner}/{label}`); from the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional expiry.
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
    /// An agent's or service's claims (none for a human token). Left out of the JSON when
    /// empty, so a mint's idempotency hash matches the one it had before claims existed.
    #[serde(default, skip_serializing_if = "crate::claims::Claims::is_empty")]
    pub claims: crate::claims::Claims,
}

impl MintRequest {
    /// A token named `name` for an actor of `kind`, with no roles, full access, no expiry and no
    /// claims. Its actor is set with [`actor_id`](Self::actor_id), or filled from its owner and
    /// label for a delegated token.
    pub fn new(name: impl Into<String>, kind: ActorKind) -> Self {
        Self {
            name: name.into(),
            actor_id: String::new(),
            actor_kind: kind,
            roles: Vec::new(),
            read_only: false,
            access_mode: None,
            on_behalf_of: None,
            label: None,
            expires_at: None,
            claims: crate::claims::Claims::default(),
        }
    }

    /// The actor the token authenticates as, such as `agent:moderator`.
    #[must_use]
    pub fn actor_id(mut self, id: impl Into<String>) -> Self {
        self.actor_id = id.into();
        self
    }

    /// The token's roles.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// A read-only token.
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// The token's access mode.
    #[must_use]
    pub fn access_mode(mut self, mode: crate::AccessMode) -> Self {
        self.access_mode = Some(mode);
        self
    }

    /// The person a delegated token acts for (`user:42`).
    #[must_use]
    pub fn on_behalf_of(mut self, owner: impl Into<String>) -> Self {
        self.on_behalf_of = Some(owner.into());
        self
    }

    /// A delegated token's label, the last part of its agent id.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// When the token expires.
    #[must_use]
    pub fn expires_at(mut self, at: Timestamp) -> Self {
        self.expires_at = Some(at);
        self
    }

    /// An agent's or service's claims.
    #[must_use]
    pub fn claims(mut self, claims: crate::claims::Claims) -> Self {
        self.claims = claims;
        self
    }
}

/// The label a minted token's secret is shown under.
pub const TOKEN_LABEL: &str = "API token";

/// A freshly minted token: its record, and the raw `bkrm_…` secret (shown exactly once).
///
/// Not `Clone` or `Serialize`: the secret moves once, to the person who minted it.
#[derive(Debug)]
#[non_exhaustive]
pub struct MintedToken {
    /// The stored record.
    pub token: TokenRecord,
    /// The raw secret, labelled [`TOKEN_LABEL`].
    pub secret: crate::action::Secret,
}

/// `hex(sha256(raw))`.
pub fn hash_token(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

/// Whether `actor` may manage tokens: human, not read-only, and holding an admin role.
pub fn can_manage_tokens(actor: &Actor, admin_roles: &[String]) -> bool {
    actor.kind == ActorKind::Human && !actor.is_read_only() && actor.has_any_role(admin_roles)
}

fn ensure_can_manage(actor: &Actor, admin_roles: &[String]) -> Result<(), BackroomError> {
    if can_manage_tokens(actor, admin_roles) {
        Ok(())
    } else {
        Err(BackroomError::Forbidden(msg!("refusal.token_admins")))
    }
}

/// Mints a token on behalf of `ctx.actor`, enforcing the token policy, without an audit row. It
/// takes the context, not a bare actor, so it refuses while someone is viewed as.
pub async fn mint(
    ctx: &AdminContext,
    admin_roles: &[String],
    request: MintRequest,
) -> Result<MintedToken, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    mint_as(ctx.panel(), &ctx.actor, admin_roles, request).await
}

/// [`mint`] for `creator`, the caller having gated the context.
async fn mint_as(
    panel: &str,
    creator: &Actor,
    admin_roles: &[String],
    mut request: MintRequest,
) -> Result<MintedToken, BackroomError> {
    // The token policy first: a refused minter learns nothing from the tenancy checks.
    ensure_can_manage(creator, admin_roles)?;
    refuse_bot_admin(&request, admin_roles)?;
    fill_delegated_id(&mut request);
    let free = tenant_claim(panel, Some(creator), &mut request).await?;
    check_mint(creator, admin_roles, &request, free.as_deref())?;
    insert(panel, &creator.id, request).await
}

/// Under tenancy, a non-exempt agent or service token carries the tenancy claim: a
/// bound minter's tenant fills it when absent (a different one is refused by [`check_mint`]); an
/// exempt or trusted minter (`None`) must give it. Human and exempt tokens need none. The answer
/// is the claim an exempt minter gives with any value (it holds no tenant of its own).
async fn tenant_claim(
    panel: &str,
    minter: Option<&Actor>,
    request: &mut MintRequest,
) -> Result<Option<String>, BackroomError> {
    // A delegated token's tenant is its owner's, live, as a person's own token's.
    if request.actor_kind == ActorKind::Human || request.on_behalf_of.is_some() {
        return Ok(None);
    }
    // Without a panel (a database-only scope) there is no tenancy.
    let Ok(rt) = crate::panels::runtime(panel).await else {
        return Ok(None);
    };
    let Some(settled) = rt.settled_tenancy() else {
        return Ok(None);
    };
    let name = settled.tenancy.claim_name();
    let free = minter
        .is_some_and(|minter| settled.tenancy.is_exempt(minter))
        .then(|| name.to_owned());
    if request
        .roles
        .iter()
        .any(|role| settled.tenancy.exempt_roles().contains(role))
    {
        return Ok(free);
    }
    if request.claims.get(name).is_none()
        && let Some(minter) = minter
        && !settled.tenancy.is_exempt(minter)
        && let Some(value) = minter.claim(name)
    {
        request.claims.insert(name, value.clone());
    }
    let valid = request
        .claims
        .get(name)
        .and_then(|value| crate::tenancy::TenantKey::from_claim(settled.kind, value));
    if valid.is_none() {
        return Err(BackroomError::invalid_field(
            "claims",
            msg!("rule.tenant_claim_required", name = name),
        ));
    }
    Ok(free)
}

/// The first of `roles` that makes this principal an admin bot: an agent or a service acting for
/// nobody may hold no admin role. Admins act through agents of their own, which stop when they do.
pub(crate) fn bot_admin_role<'a>(
    kind: ActorKind,
    on_behalf_of: Option<&str>,
    roles: &'a [String],
    admin_roles: &[String],
) -> Option<&'a String> {
    if kind == ActorKind::Human || on_behalf_of.is_some() {
        return None;
    }
    roles.iter().find(|role| admin_roles.contains(role))
}

/// Refuses a mint that would make an admin bot ([`bot_admin_role`]).
fn refuse_bot_admin(request: &MintRequest, admin_roles: &[String]) -> Result<(), BackroomError> {
    let owner = request.on_behalf_of.as_deref();
    match bot_admin_role(request.actor_kind, owner, &request.roles, admin_roles) {
        Some(role) => Err(BackroomError::invalid_field(
            "roles",
            msg!("rule.bot_admin_role", role = role),
        )),
        None => Ok(()),
    }
}

/// [`refuse_bot_admin`] with the admin roles of `panel`: without one (a database-only scope), the
/// default role.
async fn refuse_bot_admin_on(panel: &str, request: &MintRequest) -> Result<(), BackroomError> {
    match crate::panels::runtime(panel).await {
        Ok(rt) => refuse_bot_admin(request, rt.admin_roles()),
        Err(_) => refuse_bot_admin(request, &["admin".to_owned()]),
    }
}

/// Why `creator` may not mint `request`: the token policy, then the request's shape.
fn check_mint(
    creator: &Actor,
    admin_roles: &[String],
    request: &MintRequest,
    free: Option<&str>,
) -> Result<(), BackroomError> {
    ensure_can_manage(creator, admin_roles)?;
    if let Some(role) = request.roles.iter().find(|role| !creator.has_role(role)) {
        return Err(BackroomError::Forbidden(msg!("refusal.grant_role", role = role)));
    }
    if request.actor_kind == ActorKind::Human && request.actor_id != creator.id {
        return Err(BackroomError::Forbidden(
            "Human tokens may only be minted for yourself (or with `backroom:token`)."
                .to_owned()
                .into(),
        ));
    }
    // An admin delegates only their own access.
    if request.on_behalf_of.as_deref().is_some_and(|owner| owner != creator.id) {
        return Err(BackroomError::Forbidden(msg!("refusal.token_delegate_self")));
    }
    // An admin sets only claims equal to their own; an exempt one, under tenancy, any
    // tenant.
    if let Some((name, _)) = request
        .claims
        .iter()
        .find(|(name, value)| Some(name.as_str()) != free && creator.claim(name) != Some(value))
    {
        return Err(BackroomError::invalid_field(
            "claims",
            msg!("rule.claim_not_held", name = name),
        ));
    }
    check_request(request)
}

/// Whether `actor_id` is a human actor id written back exactly as it reads
/// (`human_actor_id(parse(id)) == id`), naming neither `null` nor an empty string.
pub(crate) fn round_trips(actor_id: &str) -> bool {
    match crate::parse_human_actor_id(actor_id) {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(id)) if id.is_empty() => false,
        Some(id) => crate::human_actor_id(&id) == actor_id,
    }
}

/// The live actor of the delegated agent `id`, acting for the person `owner` with `roles` in
/// `mode`: only the roles the owner holds now, the owner's claims, and read-only while the owner
/// is. The one construction a delegated token's actor and an inspected delegated agent share.
pub(crate) async fn delegated_actor(
    rt: &crate::PanelRuntime,
    id: String,
    owner: &str,
    roles: &[String],
    token_id: Option<String>,
    mode: crate::AccessMode,
) -> Result<Actor, BackroomError> {
    let user_id = crate::parse_human_actor_id(owner).ok_or(BackroomError::Unauthenticated)?;
    let live = rt.resolve_human(user_id).await?;
    let access_mode = if live.is_read_only() {
        crate::AccessMode::ReadOnly
    } else {
        mode
    };
    Ok(Actor {
        id,
        kind: ActorKind::Agent,
        roles: roles.iter().filter(|role| live.roles.contains(role)).cloned().collect(),
        token_id,
        on_behalf_of: Some(owner.to_owned()),
        access_mode,
        claims: live.claims,
    })
}

/// A human id a trusted mint may take: `user:<integer>`, or `user:<string>` whose
/// string isn't JSON and has no surrounding whitespace (never the quoted form `user:"42"`).
pub(crate) fn is_plain_human_id(actor_id: &str) -> bool {
    // Actor IDs are at most 128 characters, and this one may come from a request body: checking
    // the length first keeps a longer string from being parsed as JSON at all.
    actor_id.chars().count() <= 128
        && round_trips(actor_id)
        && match crate::parse_human_actor_id(actor_id) {
            Some(serde_json::Value::Number(number)) => number.is_i64() || number.is_u64(),
            Some(serde_json::Value::String(id)) => {
                id.trim() == id && serde_json::from_str::<serde_json::Value>(&id).is_err()
            }
            _ => false,
        }
}

/// The actor a token acts as now, or `Unauthenticated`: an inactive token is refused;
/// an agent's or a service's acts as stored; a human's is re-resolved through the actor resolver
/// and acts with `token.roles ∩ live roles`, read-only when either is.
///
/// # Errors
///
/// `Unauthenticated` as above, or the resolver's own error.
pub(crate) async fn live_actor(rt: &crate::PanelRuntime, token: &TokenRecord) -> Result<Actor, BackroomError> {
    Ok(live(rt, token).await?.actor)
}

/// [`live_actor`], with the mode it would act in without the token's trip.
pub(crate) async fn live_with_untripped(
    rt: &crate::PanelRuntime,
    token: &TokenRecord,
) -> Result<(Actor, crate::AccessMode), BackroomError> {
    let live = live(rt, token).await?;
    Ok((live.actor, live.untripped))
}

/// What a token resolves to now.
struct Live {
    actor: Actor,
    /// The mode the actor would have without the token's trip.
    untripped: crate::AccessMode,
    /// The tenant to bind a bot's id to when it has no binding yet.
    unbound: Option<Option<String>>,
}

/// [`live_actor`], with what its trip and its tenancy say. A tripped token acts in no wider a mode
/// than its trip, whichever way its actor was resolved; a trip that doesn't decode refuses it.
async fn live(rt: &crate::PanelRuntime, token: &TokenRecord) -> Result<Live, BackroomError> {
    if token.trip_invalid {
        tracing::error!(token = %token.id, "backroom: a token's stored trip is unreadable; refused");
        return Err(BackroomError::Unauthenticated);
    }
    let (mut actor, unbound) = resolve(rt, token).await?;
    let untripped = actor.access_mode;
    if let Some(tripped) = &token.tripped {
        actor.access_mode = actor.access_mode.min(tripped.mode);
    }
    Ok(Live {
        actor,
        untripped,
        unbound,
    })
}

/// The mode `token` would act in without its trip: its own, or less where its owner or the panel
/// holds it lower.
pub(crate) async fn untripped_mode(
    rt: &crate::PanelRuntime,
    token: &TokenRecord,
) -> Result<crate::AccessMode, BackroomError> {
    Ok(resolve(rt, token).await?.0.access_mode)
}

/// The actor `token` resolves to, before its trip.
async fn resolve(
    rt: &crate::PanelRuntime,
    token: &TokenRecord,
) -> Result<(Actor, Option<Option<String>>), BackroomError> {
    if !token.is_active(crate::clock::timestamp()) {
        return Err(BackroomError::Unauthenticated);
    }
    // A stored claim set that doesn't decode never acts with no claims.
    if token.claims_invalid {
        tracing::error!(token = %token.id, "backroom: a token's stored claims are unreadable; refused");
        return Err(BackroomError::Unauthenticated);
    }
    // A stored mode that is unknown, or that needs an owner it doesn't have, never acts.
    if token.mode_invalid {
        tracing::error!(token = %token.id, "backroom: a token's stored access mode is no mode it can have; refused");
        return Err(BackroomError::Unauthenticated);
    }
    // A delegated token is re-resolved through its owner, as a person's own token is.
    if let Some(owner) = &token.on_behalf_of {
        if token.actor_kind != ActorKind::Agent || !round_trips(owner) {
            return Err(BackroomError::Unauthenticated);
        }
        let (mut roles, mut mode) = (token.roles.clone(), token.access_mode);
        if token.managed {
            // What the panel says today holds, whatever the row was made with.
            let ceiling = rt.assistant_ceiling().ok_or(BackroomError::Unauthenticated)?;
            roles.retain(|role| ceiling.roles.contains(role));
            mode = mode.min(ceiling.max_mode);
        }
        let actor = delegated_actor(rt, token.actor_id.clone(), owner, &roles, Some(token.id.clone()), mode).await?;
        // The assistant is for the people who hold one of its roles.
        if token.managed && actor.roles.is_empty() {
            return Err(BackroomError::Unauthenticated);
        }
        return Ok((actor, None));
    }
    if token.actor_kind != ActorKind::Human {
        // The panel's admin roles may have changed since the mint, or the row been edited by hand:
        // the token is refused whole rather than run with some of its roles.
        if let Some(role) = bot_admin_role(token.actor_kind, None, &token.roles, rt.admin_roles()) {
            tracing::warn!(token = %token.id, %role, "backroom: a bot's token holds an admin role; refused");
            return Err(BackroomError::Unauthenticated);
        }
        let actor = token.stored_actor();
        // Under tenancy, a non-exempt bot acts only with a valid tenancy claim, and
        // only in the tenant its id is bound to (a missing binding is `authenticate`'s to add).
        if let Some(settled) = rt.settled_tenancy() {
            let tenant = settled
                .bot_tenant(&actor)
                .map_err(|()| BackroomError::Unauthenticated)?;
            return match crate::tenancy::binding(rt.id(), actor.kind, &actor.id).await? {
                None => Ok((actor, Some(tenant))),
                Some(bound) if bound == tenant => Ok((actor, None)),
                Some(_) => {
                    tracing::warn!(token = %token.id, "backroom: a token's tenant differs from its actor id's binding; refused");
                    Err(BackroomError::Unauthenticated)
                }
            };
        }
        return Ok((actor, None));
    }
    if !round_trips(&token.actor_id) {
        return Err(BackroomError::Unauthenticated);
    }
    let user_id = crate::parse_human_actor_id(&token.actor_id).ok_or(BackroomError::Unauthenticated)?;
    let live = rt.resolve_human(user_id).await?;
    Ok((
        Actor {
            id: token.actor_id.clone(),
            kind: ActorKind::Human,
            roles: token
                .roles
                .iter()
                .filter(|role| live.roles.contains(role))
                .cloned()
                .collect(),
            token_id: Some(token.id.clone()),
            on_behalf_of: None,
            access_mode: crate::AccessMode::from_read_only(token.read_only || live.is_read_only()),
            // A person's claims are the live resolver's, never stored.
            claims: live.claims,
        },
        None,
    ))
}

/// A trusted mint of a human token takes a plain id of a user the actor resolver
/// accepts now (`422 actor_id` otherwise); other kinds pass.
async fn check_trusted_human(panel: &str, request: &MintRequest) -> Result<(), BackroomError> {
    // A delegated token's owner, like a human token's person.
    let (field, person) = match (&request.on_behalf_of, request.actor_kind) {
        (Some(owner), _) => ("on_behalf_of", owner),
        (None, ActorKind::Human) => ("actor_id", &request.actor_id),
        (None, _) => return Ok(()),
    };
    if !is_plain_human_id(person) {
        return Err(BackroomError::invalid_field(field, msg!("rule.token_human_id")));
    }
    let rt = crate::panels::runtime(panel).await?;
    let user_id = crate::parse_human_actor_id(person).ok_or(BackroomError::Unauthenticated)?;
    match rt.resolve_human(user_id).await {
        Ok(_) => Ok(()),
        Err(BackroomError::Unauthenticated) => {
            Err(BackroomError::invalid_field(field, msg!("rule.token_human_unknown")))
        }
        Err(error) => Err(error),
    }
}

/// Agent and service ids starting with this belong to delegated tokens only.
pub(crate) const RESERVED_AGENT_PREFIX: &str = "agent:user:";

/// The mode `request` asks for (`read_only: true` beside another mode is `422`). One that says
/// nothing gets `Standard` when it acts for a person, who can confirm for it, and `Full` otherwise.
pub(crate) fn requested_mode(request: &MintRequest) -> Result<crate::AccessMode, BackroomError> {
    match (request.read_only, request.access_mode) {
        (true, Some(mode)) if mode != crate::AccessMode::ReadOnly => Err(BackroomError::invalid_field(
            "access_mode",
            msg!("rule.token_mode_conflict"),
        )),
        (_, Some(mode)) => Ok(mode),
        (false, None) if request.on_behalf_of.is_some() => Ok(crate::AccessMode::Standard),
        (read_only, None) => Ok(crate::AccessMode::from_read_only(read_only)),
    }
}

/// A label from a token name: lower-cased, each run of other characters one `-`,
/// trimmed to start and end alphanumeric, at most 48 characters; `agent` when nothing is left.
pub(crate) fn label_from_name(name: &str) -> String {
    let mut label = String::new();
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            label.push(ch);
        } else if !label.ends_with('-') {
            label.push('-');
        }
    }
    let trim = |text: &str| text.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()).to_owned();
    let label = trim(&label);
    let label = trim(&label.chars().take(48).collect::<String>());
    // A name can't claim a prefix that is kept for backroom's own.
    let label = match label.split_once('.') {
        Some((first, rest))
            if [OAUTH_LABEL_PREFIX, assistant::RESERVED_LABEL_PREFIX].contains(&&*format!("{first}.")) =>
        {
            format!("{first}-{rest}")
        }
        _ => label,
    };
    if label.is_empty() { "agent".to_owned() } else { label }
}

/// Whether `label` is a delegated token's label (`[a-z0-9][a-z0-9._-]{0,47}`).
fn is_label(label: &str) -> bool {
    let mut chars = label.chars();
    label.len() <= 48
        && chars
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-'))
}

/// A delegated request without an actor id gets `agent:{owner}/{label}`.
pub(crate) fn fill_delegated_id(request: &mut MintRequest) {
    if let Some(owner) = &request.on_behalf_of
        && request.actor_id.is_empty()
    {
        let label = request.label.clone().unwrap_or_else(|| label_from_name(&request.name));
        request.actor_id = format!("agent:{owner}/{label}");
    }
}

/// The label prefix of OAuth-minted agents (`agent:{owner}/oauth.<client key>`), which
/// no personal or admin mint may take.
pub(crate) const OAUTH_LABEL_PREFIX: &str = "oauth.";

/// The mode and delegation rules of a request; `oauth` lets an OAuth mint take its
/// reserved `oauth.` label.
fn check_delegation(request: &MintRequest, oauth: bool) -> Result<(), BackroomError> {
    let mode = requested_mode(request)?;
    match &request.on_behalf_of {
        None => {
            if !matches!(mode, crate::AccessMode::ReadOnly | crate::AccessMode::Full) {
                return Err(BackroomError::invalid_field(
                    "access_mode",
                    msg!("rule.token_mode_delegated"),
                ));
            }
            if request.actor_kind != ActorKind::Human && request.actor_id.starts_with(RESERVED_AGENT_PREFIX) {
                return Err(BackroomError::invalid_field("actor_id", msg!("rule.actor_id_reserved")));
            }
        }
        Some(owner) => {
            if request.actor_kind != ActorKind::Agent {
                return Err(BackroomError::invalid_field(
                    "actor_kind",
                    msg!("rule.token_delegated_agent"),
                ));
            }
            if !is_plain_human_id(owner) {
                return Err(BackroomError::invalid_field(
                    "on_behalf_of",
                    msg!("rule.token_human_id"),
                ));
            }
            if !request.claims.is_empty() {
                return Err(BackroomError::invalid_field("claims", msg!("rule.token_human_claims")));
            }
            let label = request.actor_id.strip_prefix(&format!("agent:{owner}/"));
            if !label.is_some_and(is_label) || request.label.as_deref().is_some_and(|given| Some(given) != label) {
                return Err(BackroomError::invalid_field(
                    "actor_id",
                    msg!("rule.token_delegated_id"),
                ));
            }
            let field = if request.label.is_some() { "label" } else { "actor_id" };
            if let Some(refusal) = label.and_then(|label| assistant::reserved(label, field)) {
                return Err(refusal);
            }
            if label.is_some_and(|label| label.starts_with(OAUTH_LABEL_PREFIX)) != oauth {
                return Err(BackroomError::invalid_field(field, msg!("rule.oauth_label_reserved")));
            }
        }
    }
    Ok(())
}

/// Why a trusted `Acting::acting_as` actor may not act: an agent or service id in the
/// reserved `agent:user:` namespace without the matching `on_behalf_of`, or an owner on an actor
/// that isn't a delegated agent.
pub(crate) fn reserved_actor_refusal(actor: &Actor) -> Option<BackroomError> {
    let matches = match &actor.on_behalf_of {
        None => actor.kind == ActorKind::Human || !actor.id.starts_with(RESERVED_AGENT_PREFIX),
        Some(owner) => {
            actor.kind == ActorKind::Agent
                && is_plain_human_id(owner)
                && actor.id.strip_prefix(&format!("agent:{owner}/")).is_some_and(|label| {
                    // One of backroom's own agents acts with its token, which is read again.
                    is_label(label)
                        && (actor.token_id.is_some() || !label.starts_with(assistant::RESERVED_LABEL_PREFIX))
                })
        }
    };
    (!matches).then(|| BackroomError::Forbidden(msg!("refusal.reserved_actor")))
}

/// A name and an actor ID of 1–128 characters.
fn check_request(request: &MintRequest) -> Result<(), BackroomError> {
    check_request_for(request, false)
}

/// [`check_request`]; `oauth` for an OAuth mint.
fn check_request_for(request: &MintRequest, oauth: bool) -> Result<(), BackroomError> {
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > 128 {
        return Err(BackroomError::invalid_field("name", msg!("rule.token_name")));
    }
    if request.actor_id.is_empty() || request.actor_id.chars().count() > 128 {
        return Err(BackroomError::invalid_field(
            "actor_id",
            "An actor ID of 1–128 characters is required.",
        ));
    }
    // A human token acts with the live resolver's claims; others' are checked here.
    if request.actor_kind == ActorKind::Human && !request.claims.is_empty() {
        return Err(BackroomError::invalid_field("claims", msg!("rule.token_human_claims")));
    }
    check_delegation(request, oauth)?;
    if let Err(error) = request.claims.validate() {
        return Err(BackroomError::invalid_field(
            "claims",
            msg!("rule.claims", problem = error),
        ));
    }
    Ok(())
}

/// What to tell whoever mints `token` on `rt`: a delegated token whose mode has its owner confirm
/// some writes, on a panel without a web path where nobody can give that confirmation.
pub(crate) async fn confirmation_note(rt: &crate::PanelRuntime, token: &TokenRecord) -> Option<String> {
    let owner = token.on_behalf_of.as_deref()?;
    if token.access_mode != crate::AccessMode::Standard || crate::approvals::takes_confirmations(rt) {
        return None;
    }
    let names = crate::actors::names(rt, &[(ActorKind::Human, owner.to_owned())]).await;
    Some(format!(
        "Panel `{}` has no web path: requests this token makes that need `{}`'s confirmation will be refused.",
        rt.id(),
        names.name_of(ActorKind::Human, owner)
    ))
}

/// Mints a token without an acting principal: for the `backroom:token` console command and
/// trusted bootstrap code only. Never expose this to a network surface. A human token takes a
/// plain id (`user:42`, `user:alice`) of a user the actor resolver accepts now.
///
/// It mints on the default panel; `PanelRuntime::mint` mints on any.
///
/// On a panel without a web path, a delegated token in `standard` mode is minted
/// all the same, but its requests that need the owner's confirmation are refused: nobody can
/// sign in to that panel to give it.
pub async fn mint_trusted(created_by_id: &str, request: MintRequest) -> Result<MintedToken, BackroomError> {
    mint_trusted_on(&crate::panels::default_panel_id().await, created_by_id, request).await
}

/// [`mint_trusted`] on panel `panel`.
///
/// On a panel without a web path, a delegated token in `standard` mode is minted
/// all the same, but its requests that need the owner's confirmation are refused: nobody can
/// sign in to that panel to give it.
///
/// # Errors
///
/// As [`mint_trusted`].
pub async fn mint_trusted_on(
    panel: &str,
    created_by_id: &str,
    mut request: MintRequest,
) -> Result<MintedToken, BackroomError> {
    refuse_bot_admin_on(panel, &request).await?;
    fill_delegated_id(&mut request);
    tenant_claim(panel, None, &mut request).await?;
    check_request(&request)?;
    check_trusted_human(panel, &request).await?;
    insert(panel, created_by_id, request).await
}

/// Whether an undelegated principal already holds `actor_id`: a token, or a request,
/// run or ledger row without an owner. A delegated agent never inherits an older bot's history.
async fn held_by_undelegated(panel: &str, actor_id: &str) -> Result<bool, BackroomError> {
    use laravel::db::col;
    let held = |table: &'static str, column: &'static str| {
        laravel::db::table(table)
            .filter(col("panel").eq(panel.to_owned()))
            .filter(col(column).eq(actor_id.to_owned()))
            .filter(col("on_behalf_of").is_null())
    };
    Ok(held("backroom_tokens", "actor_id").exists().await?
        || held("backroom_approvals", "requested_by_id").exists().await?
        || held(crate::runs::TABLE, "requested_by_id").exists().await?
        || held("backroom_action_keys", "actor_id").exists().await?)
}

/// Whether a token minted by hand (no OAuth client) holds `actor_id`, revoked or not.
async fn held_by_hand_minted(panel: &str, actor_id: &str) -> Result<bool, BackroomError> {
    Ok(StoredToken::query()
        .filter(
            StoredToken::panel.eq(panel) & StoredToken::actor_id.eq(actor_id) & StoredToken::oauth_client_id.is_null(),
        )
        .exists()
        .await?)
}

async fn insert(panel: &str, created_by_id: &str, request: MintRequest) -> Result<MintedToken, BackroomError> {
    insert_with(panel, created_by_id, request, None).await
}

/// What an OAuth mint stores besides the request: the client and the resource.
pub(crate) struct OAuthOrigin<'a> {
    pub(crate) client_id: &'a str,
    pub(crate) resource: &'a str,
}

/// [`insert`], recording the OAuth client and resource when `oauth` is set.
pub(crate) async fn insert_with(
    panel: &str,
    created_by_id: &str,
    request: MintRequest,
    oauth: Option<OAuthOrigin<'_>>,
) -> Result<MintedToken, BackroomError> {
    check_request_for(&request, oauth.is_some())?;
    refuse_bot_admin_on(panel, &request).await?;
    let name = request.name.trim().to_owned();
    let mode = requested_mode(&request)?;
    let mut roles = request.roles;
    roles.sort();
    roles.dedup();

    // An agent or service id belongs to one tenant, bound in the mint's transaction (a
    // delegated agent's tenant is its owner's, live).
    let binding = if request.actor_kind == ActorKind::Human || request.on_behalf_of.is_some() {
        None
    } else {
        match crate::panels::runtime(panel)
            .await
            .ok()
            .as_ref()
            .and_then(crate::PanelRuntime::settled_tenancy)
            .cloned()
        {
            None => None,
            Some(settled) => {
                let actor = Actor {
                    id: request.actor_id.clone(),
                    kind: request.actor_kind,
                    roles: roles.clone(),
                    token_id: None,
                    on_behalf_of: None,
                    access_mode: mode,
                    claims: request.claims.clone(),
                };
                let tenant = settled.bot_tenant(&actor).map_err(|()| {
                    BackroomError::invalid_field(
                        "claims",
                        msg!("rule.tenant_claim_required", name = settled.tenancy.claim_name()),
                    )
                })?;
                Some(tenant)
            }
        }
    };
    transaction(Some(None), async || {
        if let Some(tenant) = &binding
            && !crate::tenancy::bind(panel, request.actor_kind, &request.actor_id, tenant.as_deref()).await?
        {
            return Err(BackroomError::invalid_field(
                "actor_id",
                msg!("rule.actor_other_tenant"),
            ));
        }
        if request.on_behalf_of.is_some() && held_by_undelegated(panel, &request.actor_id).await? {
            return Err(BackroomError::Conflict(msg!("refusal.actor_id_taken")));
        }
        // An OAuth identity a hand-minted token already holds (an `oauth.` label minted
        // before OAuth reserved it) would share that token's runs and requests.
        if oauth.is_some() && held_by_hand_minted(panel, &request.actor_id).await? {
            return Err(BackroomError::Conflict(msg!("refusal.actor_id_taken")));
        }
        let raw = format!("{TOKEN_PREFIX}{}", laravel::str::random(SECRET_LENGTH));
        let token_prefix: String = raw.chars().take(DISPLAY_PREFIX_LENGTH).collect();
        let stored = create!(StoredToken {
            id: laravel::str::uuid7().to_string(),
            panel: panel.to_owned(),
            name,
            actor_id: request.actor_id,
            actor_kind: request.actor_kind,
            roles: Json(roles),
            // Fail-safe for older binaries, which read only this column.
            read_only: request.on_behalf_of.is_some() || mode != crate::AccessMode::Full,
            access_mode: mode.as_str().to_owned(),
            on_behalf_of: request.on_behalf_of.clone(),
            token_prefix,
            token_hash: hash_token(&raw),
            expires_at: request.expires_at,
            last_used_at: None::<Timestamp>,
            revoked_at: None::<Timestamp>,
            created_by_id: created_by_id.to_owned(),
            created_at: crate::clock::timestamp(),
            claims_json: (!request.claims.is_empty()).then(|| request.claims.canonical_json()),
            oauth_client_id: oauth.as_ref().map(|oauth| oauth.client_id.to_owned()),
            oauth_resource: oauth.as_ref().map(|oauth| oauth.resource.to_owned()),
        })
        .await?;
        Ok(MintedToken {
            token: stored.into(),
            secret: crate::action::Secret::new(TOKEN_LABEL, raw),
        })
    })
    .await
}

/// Authenticates a raw Bearer token as it acts now (`live_actor`). Malformed,
/// unknown, revoked, or expired tokens, and human tokens whose user the actor resolver refuses,
/// are all `401` (indistinguishable to the caller).
pub async fn authenticate(rt: &crate::PanelRuntime, raw: &str) -> Result<Actor, BackroomError> {
    Ok(authenticate_on(rt, raw, None).await?.0)
}

/// [`authenticate`] on one mount: an OAuth token bound to the other resource is
/// refused there as an invalid token. A token minted by hand serves both, except a person's own:
/// MCP is for agents, and a human token there would read what is kept from them.
///
/// With the actor comes the mode it would act in without the token's trip.
pub(crate) async fn authenticate_on(
    rt: &crate::PanelRuntime,
    raw: &str,
    mount: Option<crate::oauth::resource::Kind>,
) -> Result<(Actor, crate::AccessMode), BackroomError> {
    if !raw.starts_with(TOKEN_PREFIX) || raw.len() > 256 {
        return Err(BackroomError::Unauthenticated);
    }
    // Another panel's token is as unknown as a missing one.
    let token = find_by_hash(rt.id(), &hash_token(raw))
        .await?
        .ok_or(BackroomError::Unauthenticated)?;
    if let (Some(mount), Some(bound)) = (mount, token.oauth_resource.as_deref())
        && bound != mount.as_str()
    {
        return Err(BackroomError::Unauthenticated);
    }
    if mount == Some(crate::oauth::resource::Kind::Mcp) && token.actor_kind == ActorKind::Human {
        tracing::warn!(token = %token.id, "backroom: a human token was used on MCP; refused");
        return Err(BackroomError::Unauthenticated);
    }
    let Live {
        actor,
        untripped,
        unbound,
    } = live(rt, &token).await?;
    // The binding of a bot minted before tenancy is added at its first request (a
    // concurrent bind to another tenant wins, and this request is refused).
    if let Some(tenant) = unbound
        && !crate::tenancy::bind(rt.id(), actor.kind, &actor.id, tenant.as_deref()).await?
    {
        return Err(BackroomError::Unauthenticated);
    }
    touch(rt.id(), &token).await?;
    Ok((actor, untripped))
}

/// Notes that `token` is used now, to the minute.
async fn touch(panel: &str, token: &TokenRecord) -> Result<(), BackroomError> {
    let now = crate::clock::timestamp();
    let stale = token
        .last_used_at
        .is_none_or(|used| now.duration_since(used) >= LAST_USED_PRECISION);
    if stale {
        let fresh_until = now
            .saturating_sub(LAST_USED_PRECISION)
            .map_err(|error| BackroomError::Internal(error.to_string()))?;
        StoredToken::query()
            .filter(
                StoredToken::id.eq(&token.id)
                    & StoredToken::panel.eq(panel)
                    & (StoredToken::last_used_at.is_null() | StoredToken::last_used_at.le(fresh_until)),
            )
            .update()
            .last_used_at(now)
            .await?;
    }
    Ok(())
}

/// Panel `panel`'s token whose secret hashes to `hash`, if any, from the primary: a replica that
/// hasn't seen a trip or a revocation would let the token act as it did before.
pub(crate) async fn find_by_hash(panel: &str, hash: &str) -> Result<Option<TokenRecord>, BackroomError> {
    Ok(StoredToken::query()
        .filter(StoredToken::token_hash.eq(hash) & StoredToken::panel.eq(panel))
        .use_write_connection()
        .first()
        .await?
        .map(Into::into))
}

/// Loads a token's live record (e.g. to re-authenticate an approval's requester), on the
/// default panel.
pub async fn find(id: &str) -> Result<Option<TokenRecord>, BackroomError> {
    find_on(&crate::panels::default_panel_id().await, id).await
}

/// [`find`] on panel `panel`, read from the primary, as the lookup by token hash is.
pub async fn find_on(panel: &str, id: &str) -> Result<Option<TokenRecord>, BackroomError> {
    if LEGACY.try_with(|()| ()).is_ok() {
        return Ok(laravel::db::table(TABLE)
            .select(LEGACY_COLUMNS)
            .filter(laravel::db::col("id").eq(id.to_owned()) & laravel::db::col("panel").eq(panel.to_owned()))
            .use_write_connection()
            .first::<LegacyToken>()
            .await?
            .map(Into::into));
    }
    Ok(StoredToken::query()
        .filter(StoredToken::id.eq(id) & StoredToken::panel.eq(panel))
        .use_write_connection()
        .first()
        .await?
        .map(Into::into))
}

/// Token `id` on panel `panel`, read in one statement on `connection` (a connection beside the
/// caller's): what a write reads its trip from, so a trip committed a moment ago (or after an open
/// transaction took its snapshot) is seen. It takes no lock and opens no transaction, so neither a
/// token row the caller's transaction holds nor a write in flight (SQLite's one writer) makes it
/// wait. `None` for a token not committed (or unknown). On a database without the circuit
/// breaker's columns, it reads them as [`find_on`] does (there is no trip to read).
pub(crate) async fn find_committed(
    connection: &laravel::db::Connection,
    panel: &str,
    id: &str,
) -> Result<Option<TokenRecord>, laravel::Error> {
    if LEGACY.try_with(|()| ()).is_ok() {
        return find_on(panel, id).await.map_err(BackroomError::into_laravel);
    }
    Ok(connection
        .table(TABLE)
        .filter(laravel::db::col("id").eq(id.to_owned()) & laravel::db::col("panel").eq(panel.to_owned()))
        .use_write_connection()
        .first::<StoredToken>()
        .await?
        .map(Into::into))
}

/// Token `id` on panel `panel` as the caller's own transaction last wrote it, for a token
/// [`find_committed`] can't see: a locking read on the caller's connection reads the latest
/// committed rows plus the transaction's own uncommitted ones, never an older snapshot. So a row it
/// finds that no other connection sees is one the caller's open transaction wrote (a token minted
/// in it), and a token deleted since the caller's snapshot was taken isn't found (PostgreSQL may
/// refuse such a read in a `REPEATABLE READ` transaction instead). On a one-connection pool, which
/// has no connection beside the caller's, it is the trip read itself. `None` on SQLite, where a
/// read beside a transaction joins it and so already saw the caller's own rows.
pub(crate) async fn find_uncommitted(panel: &str, id: &str) -> Result<Option<TokenRecord>, BackroomError> {
    if laravel::db::default_connection()?.driver() == laravel::db::Driver::Sqlite {
        return Ok(None);
    }
    if LEGACY.try_with(|()| ()).is_ok() {
        return Ok(laravel::db::table(TABLE)
            .select(LEGACY_COLUMNS)
            .filter(laravel::db::col("id").eq(id.to_owned()) & laravel::db::col("panel").eq(panel.to_owned()))
            .shared_lock()
            .first::<LegacyToken>()
            .await?
            .map(Into::into));
    }
    Ok(StoredToken::query()
        .filter(StoredToken::id.eq(id) & StoredToken::panel.eq(panel))
        .shared_lock()
        .first()
        .await?
        .map(Into::into))
}

/// Panel `panel`'s unrevoked tripped tokens, newest trip first (the console's
/// `backroom:guardrails`).
pub(crate) async fn tripped_on(panel: &str) -> Result<Vec<TokenRecord>, BackroomError> {
    Ok(StoredToken::query()
        .filter(
            StoredToken::panel.eq(panel) & StoredToken::tripped_mode.is_not_null() & StoredToken::revoked_at.is_null(),
        )
        .order_by(StoredToken::tripped_at.desc())
        .use_write_connection()
        .get()
        .await?
        .into_iter()
        .map(TokenRecord::from)
        .collect())
}

/// Lists the tokens `ctx`'s actor may see (human administrators only; `visible`).
pub async fn list(ctx: &AdminContext, admin_roles: &[String]) -> Result<Vec<TokenRecord>, BackroomError> {
    let ctx = &*ctx.with_panel_tenancy().await;
    ensure_can_manage(&ctx.actor, admin_roles)?;
    Ok(StoredToken::query()
        .filter(StoredToken::panel.eq(ctx.panel()))
        .order_by(StoredToken::created_at.desc())
        .use_write_connection()
        .get()
        .await?
        .into_iter()
        .map(TokenRecord::from)
        .filter(|token| visible(ctx, token))
        .collect())
}

/// Whether `ctx`'s actor may see `token`. Without tenancy, and for exempt admins and
/// the kernel, every token. A bound admin sees their own human tokens and, with a tenant, the
/// non-exempt agent and service tokens of that tenant.
pub(crate) fn visible(ctx: &AdminContext, token: &TokenRecord) -> bool {
    let Some(settled) = ctx.settled_tenancy() else {
        return true;
    };
    match ctx.tenant() {
        crate::tenancy::ActorTenant::Bound(mine) => {
            // A tenant-bound admin sees only their own delegated tokens.
            if let Some(owner) = &token.on_behalf_of {
                return owner == &ctx.actor.id && ctx.actor.kind == ActorKind::Human;
            }
            if token.actor_kind == ActorKind::Human {
                return token.actor_id == ctx.actor.id && ctx.actor.kind == ActorKind::Human;
            }
            mine.is_some_and(|mine| settled.bot_tenant(&token.stored_actor()) == Ok(Some(mine.canonical())))
        }
        _ => true,
    }
}

/// Revokes a token (human administrators only), without an audit row; refused while someone is
/// viewed as.
pub async fn revoke(ctx: &AdminContext, admin_roles: &[String], id: &str) -> Result<TokenRecord, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    ensure_can_manage(&ctx.actor, admin_roles)?;
    ensure_visible(&*ctx.with_panel_tenancy().await, id).await?;
    Ok(revoke_stored(ctx.panel(), id).await?.0)
}

/// A token `ctx`'s actor may not see is `404`, as if it didn't exist.
async fn ensure_visible(ctx: &AdminContext, id: &str) -> Result<(), BackroomError> {
    match find_on(ctx.panel(), id).await? {
        Some(token) if visible(ctx, &token) => Ok(()),
        _ => Err(BackroomError::NotFound),
    }
}

/// Revokes a token of the default panel without an acting principal (console only).
pub async fn revoke_trusted(id: &str) -> Result<TokenRecord, BackroomError> {
    revoke_trusted_on(&crate::panels::default_panel_id().await, id).await
}

/// [`revoke_trusted`] on panel `panel`: another panel's token is not found.
///
/// # Errors
///
/// As [`revoke_trusted`].
pub async fn revoke_trusted_on(panel: &str, id: &str) -> Result<TokenRecord, BackroomError> {
    Ok(revoke_stored(panel, id).await?.0)
}

/// Revokes panel `panel`'s token `id`; the record, and whether this call revoked it (it was active).
async fn revoke_stored(panel: &str, id: &str) -> Result<(TokenRecord, bool), BackroomError> {
    let revoked = StoredToken::query()
        .filter(StoredToken::id.eq(id) & StoredToken::panel.eq(panel) & StoredToken::revoked_at.is_null())
        .update()
        .revoked_at(crate::clock::timestamp())
        .await?;
    Ok((find_on(panel, id).await?.ok_or(BackroomError::NotFound)?, revoked > 0))
}

/// [`mint`] for `ctx`'s actor, recording `token.minted` in the same transaction (the SPA and
/// API): no token exists without its audit row.
pub(crate) async fn mint_audited(
    ctx: &AdminContext,
    admin_roles: &[String],
    request: MintRequest,
) -> Result<MintedToken, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    transaction(Some(None), async || {
        let minted = mint_as(ctx.panel(), &ctx.actor, admin_roles, request).await?;
        record(ctx, "token.minted", &minted.token, Some(minted.secret.label())).await?;
        Ok(minted)
    })
    .await
}

/// The key ledger's resource for token minting.
const MINT_SLUG: &str = "@tokens";
/// The key ledger's action for token minting.
const MINT_ACTION: &str = "mint";

/// [`mint_audited`] under the caller's `idempotency_key`: the same committed
/// reservation as a `reveals` action (`resource_slug = '@tokens'`, `action_name = 'mint'`). A
/// repeat answers `409 already_ran` with the secret withheld, another request under the key `409
/// conflict`, and a refusal reserves nothing. Without a key, a plain [`mint_audited`].
pub(crate) async fn mint_keyed(
    ctx: &AdminContext,
    admin_roles: &[String],
    request: MintRequest,
    key: Option<&str>,
) -> Result<MintedToken, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    let Some(key) = key else {
        return mint_audited(ctx, admin_roles, request).await;
    };
    if key.is_empty() || key.chars().count() > 128 {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            "Must be 1–128 characters.",
        ));
    }
    let mut request = request;
    // The claim is filled before the request is hashed (after the token policy).
    ensure_can_manage(&ctx.actor, admin_roles)?;
    refuse_bot_admin(&request, admin_roles)?;
    // So is a delegated agent's id, as on the unkeyed path.
    fill_delegated_id(&mut request);
    let free = tenant_claim(ctx.panel(), Some(&ctx.actor), &mut request).await?;
    check_mint(&ctx.actor, admin_roles, &request, free.as_deref())?;
    let request_hash = crate::schema::canonical::canonical_hash(&serde_json::json!({
        "resource_slug": MINT_SLUG,
        "request": request,
    }));
    keyed_mint(ctx, key, &request_hash, Keyed::Admin(admin_roles, &request)).await
}

/// What [`keyed_mint`] mints (an enum, not a closure, so the handler's future stays `Send`).
enum Keyed<'a> {
    /// An admin's request.
    Admin(&'a [String], &'a MintRequest),
    /// A person's own agent, its mode settled, under the expiry and count caps.
    Personal {
        request: &'a PersonalRequest,
        mode: crate::AccessMode,
        ttl_seconds: u64,
        max: i64,
    },
}

impl Keyed<'_> {
    async fn mint(&self, ctx: &AdminContext) -> Result<MintedToken, BackroomError> {
        match self {
            Self::Admin(admin_roles, request) => {
                mint_as(ctx.panel(), &ctx.actor, admin_roles, (*request).clone()).await
            }
            Self::Personal {
                request,
                mode,
                ttl_seconds,
                max,
            } => {
                // The expiry is set once, at insert.
                let expires_at = match request.expires_at {
                    Some(expires_at) => expires_at,
                    None => crate::clock::timestamp()
                        .checked_add(std::time::Duration::from_secs(*ttl_seconds))
                        .map_err(|error| BackroomError::Internal(error.to_string()))?,
                };
                let mut mint = MintRequest {
                    name: request.name.clone(),
                    actor_id: String::new(),
                    actor_kind: ActorKind::Agent,
                    roles: request.roles.clone(),
                    read_only: false,
                    access_mode: Some(*mode),
                    on_behalf_of: Some(ctx.actor.id.clone()),
                    label: request.label.clone(),
                    expires_at: Some(expires_at),
                    claims: crate::claims::Claims::new(),
                };
                fill_delegated_id(&mut mint);
                check_request(&mint)?;
                admit_personal(ctx.panel(), &ctx.actor.id, *max).await?;
                insert(ctx.panel(), &ctx.actor.id, mint).await
            }
        }
    }
}

/// Runs `mint` (and its `token.minted` row) under `key`: the committed reservation of
/// [`mint_keyed`], shared by the personal route.
async fn keyed_mint(
    ctx: &AdminContext,
    key: &str,
    request_hash: &str,
    mint: Keyed<'_>,
) -> Result<MintedToken, BackroomError> {
    use crate::approvals::{LedgerKey, RESERVED, Receipt, ledger_claim, ledger_release, lost_claim, replay};

    if key.is_empty() || key.chars().count() > 128 {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            "Must be 1–128 characters.",
        ));
    }
    if replay(ctx, MINT_SLUG, MINT_ACTION, key, request_hash).await?.is_some() {
        return Err(BackroomError::Conflict(
            "This idempotency_key is already in use.".into(),
        ));
    }
    crate::approvals::refuse_inside_transaction().await?;
    let ledger = LedgerKey::of(ctx, MINT_SLUG, MINT_ACTION, key);
    let claimed = transaction(Some(None), async || {
        ledger_claim(&ledger, request_hash, &Receipt::Reveal, Some(RESERVED)).await
    })
    .await?;
    let Some(claim_id) = claimed else {
        lost_claim(ctx, &ledger, request_hash).await?;
        return Err(BackroomError::Conflict(
            "This idempotency_key is already in use.".into(),
        ));
    };
    let (minted, ended) = transaction_ended(Some(None), async || {
        let minted = mint.mint(ctx).await?;
        record(ctx, "token.minted", &minted.token, Some(minted.secret.label())).await?;
        crate::approvals::settle_reveal(&ledger, &claim_id, Some(minted.secret.label()), "").await?;
        #[cfg(feature = "testing")]
        crate::testing::commit_point().await;
        Ok(minted)
    })
    .await;
    // Only when nothing committed is the key free again: after-commit work that failed leaves
    // the row `done` (a repeat `already_ran`), a failed COMMIT leaves it `reserved`.
    if minted.is_err()
        && ended == Ended::RolledBack
        && let Err(release) = transaction(Some(None), async || ledger_release(&ledger, &claim_id).await).await
    {
        tracing::error!(error = %release, "backroom: failed to release a token mint's reservation");
    }
    minted
}

/// [`mint_trusted`] recording `token.minted` for `ctx`'s actor in the same transaction (the
/// console).
pub(crate) async fn mint_trusted_audited(
    ctx: &AdminContext,
    request: MintRequest,
) -> Result<MintedToken, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    transaction(Some(None), async || {
        let minted = mint_trusted_on(ctx.panel(), &ctx.actor.id, request).await?;
        record(ctx, "token.minted", &minted.token, Some(minted.secret.label())).await?;
        Ok(minted)
    })
    .await
}

/// Who mints, for [`mint_live`].
pub(crate) enum Minter<'a> {
    /// Trusted application code (the console, seeders).
    Trusted,
    /// `ctx`'s actor, under the panel's admin roles.
    Admin(&'a [String]),
}

/// Mints and audits a token, and resolves its live actor **in the same transaction**.
/// If the resolver refuses the token's owner, the mint rolls back and answers `422
/// actor_id`, so an `Acting` mint never commits a token it then can't act as.
pub(crate) async fn mint_live(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    minter: Minter<'_>,
    request: MintRequest,
) -> Result<(MintedToken, Actor), BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    transaction(Some(None), async || {
        let minted = match minter {
            Minter::Trusted => mint_trusted_on(rt.id(), &ctx.actor.id, request.clone()).await?,
            Minter::Admin(admin_roles) => mint_as(rt.id(), &ctx.actor, admin_roles, request.clone()).await?,
        };
        // An expired token acts as no one: its own field, never the resolver's.
        if !minted.token.is_active(crate::clock::timestamp()) {
            return Err(BackroomError::invalid_field("expires_at", msg!("rule.token_expired")));
        }
        let actor = live_actor(rt, &minted.token).await.map_err(|error| match error {
            BackroomError::Unauthenticated => {
                BackroomError::invalid_field("actor_id", msg!("rule.token_human_unknown"))
            }
            error => error,
        })?;
        record(ctx, "token.minted", &minted.token, Some(minted.secret.label())).await?;
        Ok((minted, actor))
    })
    .await
}

/// Revokes `id` as `ctx`'s actor: human administrators only, unless `trusted` (the console).
/// Records `token.revoked` in the same transaction when the token was active, so a failed audit
/// write leaves the token active and a retry records it.
pub(crate) async fn revoke_audited(
    ctx: &AdminContext,
    admin_roles: &[String],
    id: &str,
    trusted: bool,
) -> Result<TokenRecord, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    if !trusted {
        ensure_can_manage(&ctx.actor, admin_roles)?;
    }
    transaction(Some(None), async || {
        ensure_visible(ctx, id).await?;
        let (token, revoked) = revoke_stored(ctx.panel(), id).await?;
        if revoked {
            record_via(ctx, "token.revoked", &token, None, token.oauth_client_id.as_deref()).await?;
        }
        Ok(token)
    })
    .await
}

/// A token event in the audit log: the token's name as the title, what it grants, and the label
/// of the secret it `revealed` (never the secret or its hash).
async fn record(
    ctx: &AdminContext,
    event: &str,
    token: &TokenRecord,
    revealed: Option<&str>,
) -> Result<(), BackroomError> {
    record_via(ctx, event, token, revealed, None).await
}

/// [`record`]; an OAuth mint or revocation names `via: "oauth"` and its client.
async fn record_via(
    ctx: &AdminContext,
    event: &str,
    token: &TokenRecord,
    revealed: Option<&str>,
    oauth_client: Option<&str>,
) -> Result<(), BackroomError> {
    let mut after = serde_json::json!({
        "name": token.name,
        "actor_id": token.actor_id,
        "actor_kind": token.actor_kind,
        "roles": token.roles,
        "read_only": token.read_only,
        "expires_at": token.expires_at,
    });
    // A delegated or graduated token's mode and owner (absent for the two older states,
    // so their rows read as before).
    if token.on_behalf_of.is_some()
        || !matches!(token.access_mode, crate::AccessMode::ReadOnly | crate::AccessMode::Full)
    {
        after["access_mode"] = serde_json::json!(token.access_mode);
        after["on_behalf_of"] = serde_json::json!(token.on_behalf_of);
    }
    if let Some(label) = revealed {
        after["revealed"] = serde_json::json!({ "label": label });
    }
    if let Some(client) = oauth_client {
        after["via"] = serde_json::json!("oauth");
        after["oauth_client_id"] = serde_json::json!(client);
        after["oauth_resource"] = serde_json::json!(token.oauth_resource);
    }
    let entry = AuditEntry::new(event, Outcome::Ok)
        .record(token.id.clone())
        .title(Some(token.name.clone()))
        .after(after);
    audit::record(ctx, entry).await
}

// --- Personal tokens -------------------------------------------------------------------

/// What a person may mint for their own agents without being a token admin
/// ([`BackroomPanel::personal_tokens`](crate::BackroomPanel::personal_tokens)). Off unless
/// configured.
#[derive(Clone, Debug)]
pub struct PersonalTokens {
    roles: Vec<String>,
    max_mode: crate::AccessMode,
    max_ttl_seconds: u64,
    max_per_user: u32,
}

impl Default for PersonalTokens {
    fn default() -> Self {
        Self {
            roles: Vec::new(),
            max_mode: crate::AccessMode::Full,
            max_ttl_seconds: 90 * 86_400,
            max_per_user: 10,
        }
    }
}

impl PersonalTokens {
    /// The roles a personal token may carry (each also held by the person now). Boot needs one.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// The most a personal token may do (default [`AccessMode::Full`](crate::AccessMode)). One
    /// that names no mode gets `Standard`, or this when it is less.
    #[must_use]
    pub const fn max_mode(mut self, mode: crate::AccessMode) -> Self {
        self.max_mode = mode;
        self
    }

    /// The longest lifetime, and the expiry of a token that names none (default 90 days; 1 hour
    /// to 366 days).
    #[must_use]
    pub const fn max_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.max_ttl_seconds = ttl.as_secs();
        self
    }

    /// The most active personal tokens one person may hold (default 10; 1 to 100).
    #[must_use]
    pub const fn max_per_user(mut self, n: u32) -> Self {
        self.max_per_user = n;
        self
    }

    /// Why boot refuses this configuration.
    pub(crate) fn problem(&self) -> Option<String> {
        if self.roles.is_empty() {
            return Some("personal_tokens: `.roles(..)` names no role".to_owned());
        }
        if !(3600..=366 * 86_400).contains(&self.max_ttl_seconds) {
            return Some("personal_tokens: `.max_ttl(..)` takes 1 hour to 366 days".to_owned());
        }
        if !(1..=100).contains(&self.max_per_user) {
            return Some("personal_tokens: `.max_per_user(..)` takes 1 to 100".to_owned());
        }
        None
    }

    /// The roles `actor` may grant: the configured ones it holds now, sorted.
    fn grantable(&self, actor: &Actor) -> Vec<String> {
        let mut roles: Vec<String> = self.roles.iter().filter(|role| actor.has_role(role)).cloned().collect();
        roles.sort();
        roles.dedup();
        roles
    }

    /// The manifest's `personal_tokens` for `actor`.
    pub(crate) fn manifest(&self, actor: &Actor) -> crate::wire::manifest::PersonalTokens {
        crate::wire::manifest::PersonalTokens {
            roles: self.grantable(actor),
            max_mode: self.max_mode,
            max_ttl_seconds: self.max_ttl_seconds,
            max_per_user: u64::from(self.max_per_user),
        }
    }
}

/// The personal-token rules `ctx`'s actor mints under: a person in their own verified
/// session (not impersonating), not read-only, holding one of the configured roles now, who is
/// not a token admin (an admin keeps the admin routes).
pub(crate) fn personal_policy<'a>(rt: &'a crate::PanelRuntime, ctx: &AdminContext) -> Option<&'a PersonalTokens> {
    let policy = rt.personal_tokens()?;
    let actor = &ctx.actor;
    (ctx.in_verified_session()
        && !actor.is_read_only()
        && !can_manage_tokens(actor, rt.admin_roles())
        && actor.has_any_role(&policy.roles))
    .then_some(policy)
}

/// What a person asks for on the personal `POST /tokens`. Hashed as given, before the
/// defaults are filled, so a retry that leaves the expiry out replays.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PersonalRequest {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access_mode: Option<crate::AccessMode>,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<Timestamp>,
}

/// The quota row that serializes one person's personal mints (`backroom_quotas`).
const PERSONAL_QUOTA: &str = "personal_tokens";

/// The person's own delegated tokens, newest first.
pub(crate) async fn list_personal(ctx: &AdminContext) -> Result<Vec<TokenRecord>, BackroomError> {
    Ok(StoredToken::query()
        .filter(StoredToken::on_behalf_of.eq(&ctx.actor.id) & StoredToken::panel.eq(ctx.panel()))
        .order_by(StoredToken::created_at.desc())
        .use_write_connection()
        .get()
        .await?
        .into_iter()
        .map(TokenRecord::from)
        .collect())
}

/// Mints a delegated token for `ctx`'s actor under `policy` and the required `key`, audited as
/// an admin mint is.
pub(crate) async fn mint_personal(
    ctx: &AdminContext,
    policy: &PersonalTokens,
    request: PersonalRequest,
    key: Option<&str>,
) -> Result<MintedToken, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    let Some(key) = key else {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            msg!("rule.idempotency_key_required"),
        ));
    };
    let actor = &ctx.actor;
    let grantable = policy.grantable(actor);
    if let Some(role) = request.roles.iter().find(|role| !grantable.contains(role)) {
        return Err(BackroomError::Forbidden(msg!("refusal.grant_role", role = role)));
    }
    let mode = match request.access_mode {
        None => crate::AccessMode::Standard.min(policy.max_mode),
        Some(mode) if mode > policy.max_mode => {
            return Err(BackroomError::invalid_field(
                "access_mode",
                msg!("rule.token_mode_cap", mode = policy.max_mode.as_str()),
            ));
        }
        Some(mode) => mode,
    };
    let now = crate::clock::timestamp();
    let latest = now
        .checked_add(std::time::Duration::from_secs(policy.max_ttl_seconds))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    if let Some(expires_at) = request.expires_at {
        if expires_at <= now {
            return Err(BackroomError::invalid_field("expires_at", msg!("rule.token_expired")));
        }
        if expires_at > latest {
            return Err(BackroomError::invalid_field(
                "expires_at",
                msg!("rule.token_expiry_cap", days = policy.max_ttl_seconds.div_ceil(86_400)),
            ));
        }
    }
    let request_hash = crate::schema::canonical::canonical_hash(&serde_json::json!({
        "resource_slug": MINT_SLUG,
        "personal": request,
    }));
    let mint = Keyed::Personal {
        request: &request,
        mode,
        ttl_seconds: policy.max_ttl_seconds,
        max: i64::from(policy.max_per_user),
    };
    keyed_mint(ctx, key, &request_hash, mint).await
}

/// Inside the mint's transaction: the person's quota row is created if missing and locked, then
/// their active delegated tokens are counted (`409 refusal.token_limit` at `max`).
async fn admit_personal(panel: &str, owner: &str, max: i64) -> Result<(), BackroomError> {
    use laravel::db::{self, col, values};
    let row = || {
        col("panel").eq(panel.to_owned())
            & col("actor_kind").eq(ActorKind::Human.as_str())
            & col("actor_id").eq(owner.to_owned())
            & col("name").eq(PERSONAL_QUOTA)
            & col("window_start").eq(0_i64)
    };
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: ActorKind::Human.as_str(),
            actor_id: owner.to_owned(),
            name: PERSONAL_QUOTA,
            window_start: 0_i64,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    db::table(crate::runs::QUOTAS_TABLE)
        .filter(row())
        .update(values! { count: col("count") + 1 })
        .await?;
    let now = crate::clock::timestamp();
    // OAuth connections have their own limit.
    let active = StoredToken::query()
        .filter(
            StoredToken::panel.eq(panel)
                & StoredToken::on_behalf_of.eq(owner)
                & StoredToken::oauth_client_id.is_null()
                & !assistant::managed(panel, owner)
                & StoredToken::revoked_at.is_null()
                & (StoredToken::expires_at.is_null() | StoredToken::expires_at.gt(now)),
        )
        .count()
        .await?;
    if i64::try_from(active).unwrap_or(i64::MAX) >= max {
        return Err(BackroomError::Conflict(msg!("refusal.token_limit", max = max)));
    }
    Ok(())
}

/// Revokes one of `ctx`'s actor's own delegated tokens (`404` for any other), audited.
pub(crate) async fn revoke_personal(ctx: &AdminContext, id: &str) -> Result<TokenRecord, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    transaction(Some(None), async || {
        match find_on(ctx.panel(), id).await? {
            // The assistant's is an administrator's to turn off.
            Some(token) if token.on_behalf_of.as_deref() == Some(ctx.actor.id.as_str()) && !token.managed => {}
            _ => return Err(BackroomError::NotFound),
        }
        let (token, revoked) = revoke_stored(ctx.panel(), id).await?;
        if revoked {
            record_via(ctx, "token.revoked", &token, None, token.oauth_client_id.as_deref()).await?;
        }
        Ok(token)
    })
    .await
}

// --- OAuth-minted tokens ------------------------------------------------------------------------

/// The quota row that serializes one person's OAuth exchanges (`backroom_quotas`).
const OAUTH_QUOTA: &str = "oauth_tokens";

/// `owner`'s active OAuth tokens.
pub(crate) async fn count_oauth(panel: &str, owner: &str) -> Result<u64, BackroomError> {
    let now = crate::clock::timestamp();
    Ok(StoredToken::query()
        .filter(
            StoredToken::panel.eq(panel)
                & StoredToken::on_behalf_of.eq(owner)
                & StoredToken::oauth_client_id.is_not_null()
                & StoredToken::revoked_at.is_null()
                & (StoredToken::expires_at.is_null() | StoredToken::expires_at.gt(now)),
        )
        .count()
        .await?)
}

/// Takes `owner`'s OAuth lock row for this transaction (created if missing).
pub(crate) async fn lock_oauth_owner(panel: &str, owner: &str) -> Result<(), BackroomError> {
    use laravel::db::{self, col, values};
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: ActorKind::Human.as_str(),
            actor_id: owner.to_owned(),
            name: OAUTH_QUOTA,
            window_start: 0_i64,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(panel.to_owned())
                & col("actor_kind").eq(ActorKind::Human.as_str())
                & col("actor_id").eq(owner.to_owned())
                & col("name").eq(OAUTH_QUOTA)
                & col("window_start").eq(0_i64),
        )
        .update(values! { count: col("count") + 1 })
        .await?;
    Ok(())
}

/// What an OAuth exchange mints, for an owner already resolved and checked.
pub(crate) struct OAuthMint<'a> {
    /// The owner, live.
    pub(crate) owner: &'a Actor,
    /// The agent's label (`oauth.<client key>`).
    pub(crate) label: String,
    /// The display name.
    pub(crate) name: String,
    pub(crate) roles: Vec<String>,
    pub(crate) mode: crate::AccessMode,
    pub(crate) expires_at: Timestamp,
    pub(crate) client_id: &'a str,
    pub(crate) resource: &'a str,
}

/// Mints an OAuth token for `mint.owner` and records `token.minted` by the owner in `ctx`
/// (`via: "oauth"`), inside the caller's transaction. An identity an undelegated principal holds
/// is `409 refusal.actor_id_taken`.
pub(crate) async fn mint_oauth(ctx: &AdminContext, mint: OAuthMint<'_>) -> Result<MintedToken, BackroomError> {
    let owner = mint.owner.id.clone();
    let request = MintRequest {
        name: mint.name,
        actor_id: format!("agent:{owner}/{}", mint.label),
        actor_kind: ActorKind::Agent,
        roles: mint.roles,
        read_only: false,
        access_mode: Some(mint.mode),
        on_behalf_of: Some(owner.clone()),
        label: Some(mint.label),
        expires_at: Some(mint.expires_at),
        claims: crate::claims::Claims::new(),
    };
    let origin = OAuthOrigin {
        client_id: mint.client_id,
        resource: mint.resource,
    };
    let minted = insert_with(ctx.panel(), &owner, request, Some(origin)).await?;
    record_via(
        ctx,
        "token.minted",
        &minted.token,
        Some(minted.secret.label()),
        Some(mint.client_id),
    )
    .await?;
    Ok(minted)
}

/// Revokes OAuth token `id` when it is active, recording `token.revoked` by the
/// token's stored actor (`via: "oauth"`), so it works after the owner lost access. Whether this
/// call revoked it.
pub(crate) async fn revoke_oauth(rt: &crate::PanelRuntime, trace_id: &str, id: &str) -> Result<bool, BackroomError> {
    let Some(token) = find_on(rt.id(), id).await? else {
        return Ok(false);
    };
    let Some(client) = token.oauth_client_id.clone() else {
        return Ok(false);
    };
    // Only an active token; an expired one is left as it is, unaudited.
    let now = crate::clock::timestamp();
    let revoked = StoredToken::query()
        .filter(
            StoredToken::id.eq(id)
                & StoredToken::panel.eq(rt.id())
                & StoredToken::revoked_at.is_null()
                & (StoredToken::expires_at.is_null() | StoredToken::expires_at.gt(now)),
        )
        .update()
        .revoked_at(now)
        .await?
        > 0;
    if revoked {
        let token = find_on(rt.id(), id).await?.ok_or(BackroomError::NotFound)?;
        let ctx = rt.context(token.stored_actor(), crate::context::Surface::Api, trace_id);
        record_via(&ctx, "token.revoked", &token, None, Some(&client)).await?;
    }
    Ok(revoked)
}

/// The person's own OAuth tokens and their assistant's, newest first (the token list of someone who
/// mints none).
pub(crate) async fn list_own_oauth(ctx: &AdminContext) -> Result<Vec<TokenRecord>, BackroomError> {
    Ok(StoredToken::query()
        .filter(
            StoredToken::on_behalf_of.eq(&ctx.actor.id)
                & StoredToken::panel.eq(ctx.panel())
                & (StoredToken::oauth_client_id.is_not_null() | assistant::managed(ctx.panel(), &ctx.actor.id)),
        )
        .order_by(StoredToken::created_at.desc())
        .use_write_connection()
        .get()
        .await?
        .into_iter()
        .map(TokenRecord::from)
        .collect())
}

/// Revokes one of the person's own OAuth tokens (`404` for any other), audited.
pub(crate) async fn revoke_own_oauth(ctx: &AdminContext, id: &str) -> Result<TokenRecord, BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?; // Where it executes
    transaction(Some(None), async || {
        let token = match find_on(ctx.panel(), id).await? {
            Some(token) if token.on_behalf_of.as_deref() == Some(ctx.actor.id.as_str()) => token,
            _ => return Err(BackroomError::NotFound),
        };
        let Some(client) = token.oauth_client_id.clone() else {
            return Err(BackroomError::NotFound);
        };
        let (token, revoked) = revoke_stored(ctx.panel(), id).await?;
        if revoked {
            record_via(ctx, "token.revoked", &token, None, Some(&client)).await?;
        }
        Ok(token)
    })
    .await
}

/// Whether client `id` minted a token that is still active.
pub(crate) async fn client_has_active(panel: &str, client_id: &str) -> Result<bool, BackroomError> {
    let now = crate::clock::timestamp();
    Ok(StoredToken::query()
        .filter(
            StoredToken::panel.eq(panel)
                & StoredToken::oauth_client_id.eq(client_id)
                & StoredToken::revoked_at.is_null()
                & (StoredToken::expires_at.is_null() | StoredToken::expires_at.gt(now)),
        )
        .exists()
        .await?)
}

/// Whether `owner` holds an active OAuth token (the manifest's `has_oauth_tokens`).
pub(crate) async fn has_oauth(panel: &str, owner: &str) -> Result<bool, BackroomError> {
    Ok(count_oauth(panel, owner).await? > 0)
}

/// Fills each record's `oauth_client_name` (the CLI's in `ctx`'s language, a registered
/// client's, or none once it was pruned).
pub(crate) async fn name_clients(ctx: &crate::AdminContext, tokens: &mut [TokenRecord]) -> Result<(), BackroomError> {
    let ids: Vec<String> = tokens
        .iter()
        .filter_map(|token| token.oauth_client_id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let names = crate::oauth::clients::names(ctx, &ids).await?;
    for token in tokens {
        token.oauth_client_name = token.oauth_client_id.as_ref().and_then(|id| names.get(id).cloned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn human(roles: &[&str]) -> Actor {
        Actor {
            id: "user:1".into(),
            kind: ActorKind::Human,
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        }
    }

    #[test]
    fn hashes_are_hex_sha256() {
        assert_eq!(hash_token("abc").len(), 64);
        assert_eq!(
            hash_token("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn only_human_writable_admins_manage_tokens() {
        let admins = vec!["admin".to_owned()];
        assert!(can_manage_tokens(&human(&["admin"]), &admins));
        assert!(!can_manage_tokens(&human(&["editor"]), &admins));
        assert!(!can_manage_tokens(&human(&["admin"]), &[]));

        let mut agent = human(&["admin"]);
        agent.kind = ActorKind::Agent;
        assert!(!can_manage_tokens(&agent, &admins));

        let mut read_only = human(&["admin"]);
        read_only.access_mode = crate::AccessMode::from_read_only(true);
        assert!(!can_manage_tokens(&read_only, &admins));
    }
}
