//! The circuit breaker: a spent budget's refusal, the trip that narrows a token for good, and the
//! person's clear that resets it.

use laravel::db::{self, col, values};
use serde_json::json;

use super::Subject;
use super::counter::{Refusal, for_token};
use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{AccessMode, ActorKind, AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::security::tokens::{self, TokenRecord};

/// A budget a call found spent.
#[derive(Debug)]
pub(super) struct Spent {
    /// What the refusal and the trip call it.
    pub(super) budget: String,
    /// Its `backroom_quotas` name.
    pub(super) bucket: String,
    /// Whether it is the owner's shared one.
    pub(super) owner: bool,
    /// The fixed window it was spent in.
    pub(super) window_start: i64,
    pub(super) limit: i64,
    pub(super) retry_after: u64,
    /// Whether spending it trips the token.
    pub(super) trips: bool,
}

/// The `429` for `spent`: `guardrail.exceeded` is audited once per caller, budget and window (a
/// retry loop doesn't flood the log; the marker that says so commits with the audit, so a
/// marker never stands for an audit that was lost), and a tripping budget trips a token. Both
/// commit beside the caller's transaction, or in it for a token minted there ([`for_token`]).
/// The caller's request has already failed, so a failure here is logged, never answered.
pub(super) async fn refused(rt: &PanelRuntime, ctx: &AdminContext, who: &Subject, spent: Spent) -> BackroomError {
    let (kind, id) = who.key();
    let name = format!("g.ex:{}{}", if spent.owner { "o." } else { "" }, spent.bucket);
    let panel = rt.id().to_owned();
    let (panel, id, name, start, spent_ref) = (panel.as_str(), id.as_str(), name.as_str(), spent.window_start, &spent);
    let token = match who {
        Subject::Token(token) => Some(token.as_str()),
        Subject::Actor(..) => None,
    };
    let recorded = for_token(rt.id(), token, move || {
        Box::pin(async move {
            crate::storage::ensure_row(
                crate::runs::QUOTAS_TABLE,
                values! {
                    panel: panel.to_owned(),
                    actor_kind: kind,
                    actor_id: id.to_owned(),
                    name: name.to_owned(),
                    window_start: start,
                    count: 0_i64,
                },
                &crate::runs::QUOTA_KEY,
                "count",
            )
            .await?;
            let first = db::table(crate::runs::QUOTAS_TABLE)
                .filter(
                    col("panel").eq(panel.to_owned())
                        & col("actor_kind").eq(kind)
                        & col("actor_id").eq(id.to_owned())
                        & col("name").eq(name.to_owned())
                        & col("window_start").eq(start)
                        & col("count").eq(0_i64),
                )
                .update(values! { count: 1_i64 })
                .await?
                > 0;
            if first {
                let entry = AuditEntry::new("guardrail.exceeded", Outcome::Denied).after(json!({
                    "budget": spent_ref.budget,
                    "limit": spent_ref.limit,
                    "retry_after": spent_ref.retry_after,
                }));
                audit::record(ctx, entry).await.map_err(BackroomError::into_laravel)?;
            }
            Ok(())
        })
    })
    .await;
    if let Err(Refusal::Error(error)) = recorded {
        tracing::warn!(error = %error, "backroom: recording a spent guardrail budget failed");
    }
    if spent.trips
        && let Subject::Token(token_id) = who
        && let Err(error) = trip(rt, ctx, token_id, &spent.budget).await
    {
        tracing::error!(token = %token_id, error = %error, "backroom: tripping a token's guardrail failed");
    }
    BackroomError::BudgetExceeded {
        budget: spent.budget,
        limit: u64::try_from(spent.limit).unwrap_or(0),
        retry_after: spent.retry_after,
    }
}

/// What every trip leaves its token.
const FROZEN: AccessMode = AccessMode::ReadOnly;

/// Trips token `token_id` for `reason`: one `UPDATE` of a token that isn't tripped yet, stamped
/// with the trip's own id; for the request whose update won, `guardrail.tripped` and the notices
/// commit with it, beside the caller's transaction or in it for a token minted there
/// ([`for_token`]). A notice that fails is rolled back on its own and audited as
/// `guardrail.notice_failed` in the trip's transaction, so the trip stands and the failure is on
/// record. A read-only token isn't tripped: it has nothing to lose.
async fn trip(rt: &PanelRuntime, ctx: &AdminContext, token_id: &str, reason: &str) -> BackroomResult<()> {
    let Some(token) = tokens::find_on(rt.id(), token_id).await? else {
        return Ok(());
    };
    // The work this runs inside (an admitted call) checks its own trips, not the database.
    super::deny::note_trip(token_id, FROZEN);
    if token.tripped.is_some() || token.access_mode == FROZEN {
        return Ok(());
    }
    let reason: String = reason.chars().take(128).collect();
    // Each trip is told apart by its own id, never by the request that caused it: one request
    // can trip a token, see it cleared and trip it again.
    let trip_id = laravel::str::uuid7().to_string();
    let panel = rt.id();
    let (reason_ref, trip_ref, token_ref) = (reason.as_str(), trip_id.as_str(), &token);
    let condition =
        move || col("id").eq(token_id.to_owned()) & col("panel").eq(panel.to_owned()) & col("tripped_mode").is_null();
    let won = for_token(rt.id(), Some(token_id), move || {
        Box::pin(async move {
            let won = crate::storage::update_matched(
                tokens::TABLE,
                condition,
                values! {
                    tripped_mode: FROZEN.as_str(),
                    tripped_at: crate::clock::timestamp(),
                    tripped_reason: reason_ref.to_owned(),
                    tripped_trace: trip_ref.to_owned(),
                },
            )
            .await?;
            if won {
                let entry = AuditEntry::new("guardrail.tripped", Outcome::Denied)
                    .record(token_ref.id.clone())
                    .title(Some(token_ref.name.clone()))
                    .before(json!({ "access_mode": token_ref.access_mode }))
                    .after(json!({ "access_mode": FROZEN, "reason": reason_ref }));
                audit::record(ctx, entry).await.map_err(BackroomError::into_laravel)?;
                if let Err(error) = crate::security::enforce::aside(crate::notify::guardrail_tripped(rt, ctx, token_ref, reason_ref, trip_ref)).await {
                    tracing::error!(token = %token_ref.id, error = %error, "backroom: the notice of a tripped token failed");
                    let entry = AuditEntry::new("guardrail.notice_failed", Outcome::Error)
                        .record(token_ref.id.clone())
                        .title(Some(token_ref.name.clone()))
                        .after(json!({ "trip": trip_ref, "error": error.to_string() }));
                    audit::record(ctx, entry).await.map_err(BackroomError::into_laravel)?;
                }
            }
            Ok(())
        })
    })
    .await;
    match won {
        Ok(()) | Err(Refusal::Over(_)) => Ok(()),
        Err(Refusal::Error(error)) => Err(error),
    }
}

/// Whether `ctx`'s actor may clear `token`'s trip: a person in their own name (not read-only, not
/// viewing as someone), who sees the token, and who either manages tokens or is the person the
/// token acts for, in a verified session, on a panel that lets people hold their own agents or
/// for their own app connection. Agents and services never may.
pub(crate) async fn can_clear(rt: &PanelRuntime, ctx: &AdminContext, token: &TokenRecord) -> bool {
    token.tripped.is_some() && authorized(rt, ctx, token).await.is_ok()
}

/// [`can_clear`]'s answer as a refusal: `404` for a token the actor may not see or that is no
/// longer active (revoked or expired: its trip no longer matters), `403` for one it may see but
/// not clear.
async fn authorized(rt: &PanelRuntime, ctx: &AdminContext, token: &TokenRecord) -> BackroomResult<()> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    if !token.is_active(crate::clock::timestamp()) {
        return Err(BackroomError::NotFound);
    }
    if ctx.actor.kind != ActorKind::Human || ctx.actor.is_read_only() {
        return Err(BackroomError::Forbidden(msg!("refusal.guardrail_clear")));
    }
    let ctx = &*ctx.with_panel_tenancy().await;
    if !tokens::visible(ctx, token) {
        return Err(BackroomError::NotFound);
    }
    if tokens::can_manage_tokens(&ctx.actor, rt.admin_roles()) {
        return Ok(());
    }
    // The person who talks to the panel's assistant doesn't also reset its breaker.
    let own = !token.managed
        && token.on_behalf_of.as_deref() == Some(ctx.actor.id.as_str())
        && ctx.in_verified_session()
        && (tokens::personal_policy(rt, ctx).is_some() || token.oauth_client_id.is_some());
    if own { Ok(()) } else { Err(BackroomError::NotFound) }
}

/// Clears token `id`'s trip for `ctx`'s actor ([`can_clear`]), audited as `guardrail.cleared`.
///
/// # Errors
///
/// `404` for a token the actor may not see or an inactive one, `403` for an actor that may not
/// clear one, `409` for a token that isn't tripped or whose trip changed since it was read, or the
/// database's error.
pub(crate) async fn clear_trip(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<TokenRecord> {
    let token = tokens::find_on(rt.id(), id).await?.ok_or(BackroomError::NotFound)?;
    authorized(rt, ctx, &token).await?;
    reset(rt, ctx, token).await
}

/// Clears token `id`'s trip on `rt`'s panel from trusted local code (the
/// `backroom:token-clear-trip` console command), audited as `guardrail.cleared` by `system`.
///
/// # Errors
///
/// `404` for an unknown or inactive token, `409` for one that isn't tripped, or the database's
/// error.
pub(crate) async fn clear_trip_trusted(rt: &PanelRuntime, id: &str) -> BackroomResult<TokenRecord> {
    let ctx = rt
        .context(
            crate::approvals::system_actor(),
            crate::Surface::Cli,
            laravel::str::uuid7().to_string(),
        )
        .kernel();
    let token = tokens::find_on(rt.id(), id).await?.ok_or(BackroomError::NotFound)?;
    if !token.is_active(crate::clock::timestamp()) {
        return Err(BackroomError::NotFound);
    }
    reset(rt, &ctx, token).await
}

/// Resets `token`'s trip in one transaction, the token's row first and then its counters (the
/// tripping budgets: its own `g.` ones, the owner's when an owner budget tripped it, the action's
/// when a tripping throttle did; other throttles stay), and audits it. The row is cleared only
/// while it still holds the trip that was read and the token is still active: a clear never
/// erases a newer trip, nor revives a revoked or expired token's.
async fn reset(rt: &PanelRuntime, ctx: &AdminContext, token: TokenRecord) -> BackroomResult<TokenRecord> {
    let Some(tripped) = token.tripped.clone() else {
        return Err(BackroomError::Conflict(msg!("refusal.guardrail_not_tripped")));
    };
    #[cfg(feature = "testing")]
    crate::testing::trip_clear_point().await;
    let panel = rt.id().to_owned();
    let now = crate::clock::timestamp();
    crate::security::enforce::transaction(Some(None), async || {
        let same_trip = match &token.trip_id {
            Some(trip) => col("tripped_trace").eq(trip.clone()),
            None => col("tripped_trace").is_null(),
        };
        let active = col("revoked_at").is_null() & (col("expires_at").is_null() | col("expires_at").gt(now));
        let cleared = db::table(tokens::TABLE)
            .filter(
                col("id").eq(token.id.clone())
                    & col("panel").eq(panel.clone())
                    & col("tripped_mode").is_not_null()
                    & same_trip
                    & active,
            )
            .update(values! {
                tripped_mode: None::<String>,
                tripped_at: None::<laravel::time::Timestamp>,
                tripped_reason: None::<String>,
                tripped_trace: None::<String>,
            })
            .await?;
        if cleared == 0 {
            return Err(BackroomError::Conflict(msg!("refusal.guardrail_trip_changed")));
        }
        let quotas = || db::table(crate::runs::QUOTAS_TABLE).filter(col("panel").eq(panel.clone()));
        // The idempotency claims stay: a retry of a call already charged is still free.
        let budgets = || col("name").starts_with("g.") & !col("name").starts_with("g.key:");
        if let Some(owner) = token
            .on_behalf_of
            .as_deref()
            .filter(|_| tripped.reason.starts_with("owner."))
        {
            quotas()
                .filter(col("actor_kind").eq("owner") & col("actor_id").eq(owner.to_owned()) & budgets())
                .delete()
                .await?;
        }
        let mine = || quotas().filter(col("actor_kind").eq("token") & col("actor_id").eq(token.id.clone()));
        // Every tripping throttle starts over with the panel budgets; a throttle that only refuses
        // keeps its window.
        let tripping = tripping_buckets(rt);
        if !tripping.is_empty() {
            mine().filter(col("name").is_in(tripping.clone())).delete().await?;
        }
        mine().filter(budgets()).delete().await?;
        let entry = AuditEntry::new("guardrail.cleared", Outcome::Ok)
            .record(token.id.clone())
            .title(Some(token.name.clone()))
            .before(json!({ "access_mode": tripped.mode, "reason": tripped.reason }));
        audit::record(ctx, entry).await
    })
    .await?;
    tokens::find_on(rt.id(), &token.id)
        .await?
        .ok_or(BackroomError::NotFound)
}

/// The `backroom_quotas` names of the panel's tripping action throttles.
fn tripping_buckets(rt: &PanelRuntime) -> Vec<String> {
    rt.resources()
        .iter()
        .chain(rt.page_owners())
        .flat_map(|res| {
            res.actions().iter().filter_map(|action| {
                let budget = action.budget().filter(|budget| budget.is_tripping())?;
                Some(super::action_bucket(res.slug(), action.name(), budget.window_seconds()))
            })
        })
        .collect()
}

/// The caller's guardrails (MCP `whoami`, `GET /guardrails`).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn trip_state(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<super::GuardrailsView> {
    let tripped = match &ctx.actor.token_id {
        Some(id) => tokens::find_on(rt.id(), id).await?.and_then(|token| token.tripped),
        None => None,
    };
    Ok(super::GuardrailsView {
        tripped,
        budgets: super::counter::usage(rt, ctx).await?,
    })
}

/// `ctx` with its token's trip as stored now: a context held across calls (an app's retained
/// `Toolset`) acts no wider than the token's current mode, read on the writer connection so a trip
/// just committed is seen. `None` when nothing narrows it.
///
/// # Errors
///
/// `401` for a stored trip that names no mode a trip may, or the database's error.
pub(crate) async fn narrowed(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Option<AdminContext>> {
    let Some(id) = &ctx.actor.token_id else {
        return Ok(None);
    };
    under(ctx, tokens::find_on(rt.id(), id).await?)
}

/// [`narrowed`] with the trip as committed now: a call refused inside its caller's own transaction
/// is counted beside it, and on MySQL that transaction would go on reading the token from before.
///
/// # Errors
///
/// As [`narrowed`].
#[cfg(feature = "ai")]
pub(crate) async fn narrowed_now(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Option<AdminContext>> {
    let Some(id) = &ctx.actor.token_id else {
        return Ok(None);
    };
    under(ctx, super::counter::fresh_token(rt.id(), id).await?)
}

/// `ctx` with `token`'s trip, or `None` when it narrows nothing.
fn under(ctx: &AdminContext, token: Option<TokenRecord>) -> BackroomResult<Option<AdminContext>> {
    let Some(token) = token else {
        return Ok(None);
    };
    if token.is_unreadable() {
        return Err(BackroomError::Unauthenticated);
    }
    match token.tripped {
        Some(tripped) if tripped.mode < ctx.actor.access_mode => {
            let mut narrowed = ctx.clone();
            narrowed.actor.access_mode = tripped.mode;
            Ok(Some(narrowed.untripped_as(ctx.actor.access_mode)))
        }
        _ => Ok(None),
    }
}

/// How many of `tokens` are tripped (the governance row's count).
pub(crate) fn tripped_count(tokens: &[TokenRecord], now: laravel::time::Timestamp) -> u64 {
    tokens
        .iter()
        .filter(|token| token.is_active(now) && token.tripped.is_some())
        .count() as u64
}

/// Deletes panel `rt`'s guardrail counters older than two days: the budgets' and throttles'
/// windows by their start, the idempotency claims by when they were made (their `count`).
pub(crate) async fn prune(rt: &PanelRuntime, now: laravel::time::Timestamp) -> BackroomResult<u64> {
    let before = now.as_second() - 2 * 86_400;
    let mine = || db::table(crate::runs::QUOTAS_TABLE).filter(col("panel").eq(rt.id().to_owned()));
    let windows = mine()
        .filter(
            (col("name").starts_with("g.") | col("name").starts_with("a:"))
                & !col("name").starts_with("g.key:")
                & col("window_start").le(before),
        )
        .delete()
        .await?;
    let keys = mine()
        .filter(col("name").starts_with("g.key:") & col("count").le(before))
        .delete()
        .await?;
    Ok(windows + keys)
}

/// Deletes every panel's guardrail key claims made before `cutoff`, beside the key ledger's prune
/// at the same cutoff: a claim is made before its ledger row, so a pruned row takes its claim with
/// it, and a retry that no longer finds the ledger pays again instead of riding a claim that
/// outlived it. A claim holds whole seconds and its row may be written later in the same second,
/// so the cutoff's own second goes too: a claim deleted early only makes a retry pay again.
pub(crate) async fn prune_key_claims(cutoff: laravel::time::Timestamp) -> BackroomResult<u64> {
    Ok(db::table(crate::runs::QUOTAS_TABLE)
        .filter(col("name").starts_with("g.key:") & col("count").le(cutoff.as_second()))
        .delete()
        .await?)
}
