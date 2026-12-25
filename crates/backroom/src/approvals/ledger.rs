//! The key ledger: one row per keyed request, the single replay and claim point for keyed requests.

use super::*;

// --- The key ledger ----------------------------------------------------------------------------

/// The key ledger: one row per keyed request that created a run, an approval, a
/// reveal reservation, or ran a direct action, keyed by `(actor_kind, actor_id, resource_slug,
/// action_name, idempotency_key)`. It is the single replay and claim point for keyed requests,
/// whatever path today's policy would choose.
pub const KEYS_TABLE: &str = "backroom_action_keys";

/// A `reserved` ledger row: claimed and committed before work that can't share the claim's
/// transaction; its outcome is unknown until it is settled `done`.
pub(crate) const RESERVED: &str = "reserved";
/// A settled reservation.
pub(crate) const DONE: &str = "done";

pub(crate) const KEY_IN_USE: &str = "This idempotency_key is already in use.";
pub(crate) const KEY_REUSED: &str = "This idempotency_key was already used for a different request.";

/// The longest idempotency key, in characters.
pub(crate) const MAX_KEY_CHARS: usize = 128;

/// An idempotency key's shape, wherever one is sent: 1–128 characters (`422` otherwise).
///
/// # Errors
///
/// `422` on `idempotency_key` for an empty or longer key.
pub(crate) fn check_key(key: &str) -> BackroomResult<()> {
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            crate::i18n::msg!("rule.idempotency_key_length"),
        ));
    }
    Ok(())
}

/// What a ledger row's `receipt` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Receipt {
    /// `run:<id>`: the request queued this run.
    Run(String),
    /// `approval:<id>`: the request asked for this approval.
    Approval(String),
    /// `done:<audit id>`: a keyed direct action ran; the ID is its `action.executed` audit row (a
    /// built-in's first lifecycle row). `done` alone while the claim isn't settled yet (inside
    /// the action's transaction, or a `reserved` row).
    Done(Option<String>),
    /// `reveal`: a reveal reservation, with its `state` and label on the row.
    Reveal,
    /// `created`: a keyed record create, with the record it wrote in `created_record_id` once
    /// settled (under the reserved `@create` action).
    Created,
}

impl Receipt {
    /// Parses a stored receipt.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text == "reveal" {
            return Some(Self::Reveal);
        }
        if text == "done" {
            return Some(Self::Done(None));
        }
        if text == "created" {
            return Some(Self::Created);
        }
        let (kind, id) = text.split_once(':')?;
        let id = id.to_owned();
        match kind {
            "run" => Some(Self::Run(id)),
            "approval" => Some(Self::Approval(id)),
            "done" => Some(Self::Done(Some(id))),
            _ => None,
        }
    }

    /// The stored form (at most 80 characters: IDs are UUIDs).
    pub(crate) fn stored(&self) -> String {
        match self {
            Self::Run(id) => format!("run:{id}"),
            Self::Approval(id) => format!("approval:{id}"),
            Self::Done(Some(id)) => format!("done:{id}"),
            Self::Done(None) => "done".to_owned(),
            Self::Reveal => "reveal".to_owned(),
            Self::Created => "created".to_owned(),
        }
    }
}

/// Who sent which idempotency key to which action: a ledger row's primary key.
#[derive(Clone, Debug)]
pub(crate) struct LedgerKey<'a> {
    /// The panel the key was sent in.
    pub(crate) panel: &'a str,
    /// The requester's kind (`impersonation` while impersonating).
    pub(crate) actor_kind: &'a str,
    /// The requester's ID.
    pub(crate) actor_id: &'a str,
    /// The resource (`@tokens` for token minting).
    pub(crate) resource_slug: &'a str,
    /// The action.
    pub(crate) action_name: &'a str,
    /// The caller's key.
    pub(crate) idempotency_key: &'a str,
    /// The requester's record tenant (`None`: a platform key, or tenancy off).
    pub(crate) tenant: Option<String>,
    /// The person a delegated requester acts for.
    pub(crate) on_behalf_of: Option<String>,
}

impl<'a> LedgerKey<'a> {
    /// `ctx`'s actor sending `key` to `action` on `slug`.
    pub(crate) fn of(ctx: &'a AdminContext, slug: &'a str, action: &'a str, key: &'a str) -> Self {
        // A receipt stored while impersonating is that impersonation's alone.
        let (actor_kind, actor_id) = ctx.ledger_requester();
        Self {
            panel: ctx.panel(),
            actor_kind,
            actor_id,
            resource_slug: slug,
            action_name: action,
            idempotency_key: key,
            tenant: ctx.tenant().record_tenant(),
            on_behalf_of: ctx
                .impersonating()
                .is_none()
                .then(|| ctx.actor.on_behalf_of.clone())
                .flatten(),
        }
    }

    fn condition(&self) -> laravel::db::Condition {
        use laravel::db::col;

        col("panel").eq(self.panel.to_owned())
            & col("actor_kind").eq(self.actor_kind)
            & col("actor_id").eq(self.actor_id.to_owned())
            & col("resource_slug").eq(self.resource_slug.to_owned())
            & col("action_name").eq(self.action_name.to_owned())
            & col("idempotency_key").eq(self.idempotency_key.to_owned())
    }

    /// This key's row, while claim `claim_id` holds it.
    pub(super) fn claimed(&self, claim_id: &str) -> laravel::db::Condition {
        self.condition() & laravel::db::col("claim_id").eq(claim_id.to_owned())
    }
}

/// A ledger row as replay reads it.
#[derive(Clone, Debug, laravel::db::FromRow)]
pub(crate) struct LedgerRow {
    /// The claiming request's hash.
    pub(crate) request_hash: String,
    /// What it created (see [`Receipt`]).
    pub(crate) receipt: String,
    /// `reserved` or `done` for rows claimed ahead of their work; `NULL` for claims that
    /// committed with it.
    pub(crate) state: Option<String>,
    /// A reveal's label.
    pub(crate) reveal_label: Option<String>,
    /// The claiming requester's record tenant.
    pub(crate) tenant: Option<String>,
}

/// The ledger row for `key`, if any (read-only).
pub(crate) async fn ledger_find(key: &LedgerKey<'_>) -> BackroomResult<Option<LedgerRow>> {
    // The primary: a retry follows the request that claimed the key, often by moments, and a
    // read replica that hasn't seen the claim would answer "in use" instead of its receipt.
    Ok(laravel::db::table(KEYS_TABLE)
        .select(["request_hash", "receipt", "state", "reveal_label", "tenant"])
        .filter(key.condition())
        .use_write_connection()
        .first::<LedgerRow>()
        .await?)
}

/// A keyed create's ledger row as its replay reads it.
#[derive(Clone, Debug, laravel::db::FromRow)]
pub(crate) struct CreatedRow {
    /// The claiming request's hash.
    pub(crate) request_hash: String,
    /// `created` for a keyed create's row.
    pub(crate) receipt: String,
    /// The claiming requester's record tenant.
    pub(crate) tenant: Option<String>,
    /// The record the create wrote (set before its transaction committed).
    pub(crate) created_record_id: Option<String>,
}

/// A keyed create's ledger row for `key`, if any (read-only). Only keyed creates read
/// `created_record_id`, so every other keyed request keeps working on a database without that
/// column.
pub(crate) async fn created_record_of(key: &LedgerKey<'_>) -> BackroomResult<Option<CreatedRow>> {
    // The primary, as `ledger_find` reads it: a retry often follows its first attempt by moments.
    Ok(laravel::db::table(KEYS_TABLE)
        .select(["request_hash", "receipt", "tenant", "created_record_id"])
        .filter(key.condition())
        .use_write_connection()
        .first::<CreatedRow>()
        .await?)
}

/// Settles claim `claim_id` of a keyed create with the record it wrote, inside the create's own
/// transaction. Exactly one row must change: anything else means the claim isn't this
/// request's, and the create rolls back rather than commit a record no replay could find.
///
/// # Errors
///
/// `Internal` when the claim's row didn't change, or the database's error.
pub(crate) async fn settle_created(key: &LedgerKey<'_>, claim_id: &str, record_id: &str) -> BackroomResult<()> {
    let affected = laravel::db::table(KEYS_TABLE)
        .filter(key.claimed(claim_id))
        .update(laravel::db::values! {
            receipt: Receipt::Created.stored(),
            created_record_id: record_id.to_owned(),
            finished_at: crate::clock::timestamp(),
        })
        .await?;
    if affected != 1 {
        return Err(BackroomError::Internal(format!(
            "a keyed create's claim settled {affected} ledger rows, not one"
        )));
    }
    Ok(())
}

/// Drops claim `claim_id` of a keyed create that ends without writing, inside its transaction,
/// so the key stays free and no row without a record commits.
pub(crate) async fn discard_created(key: &LedgerKey<'_>, claim_id: &str) -> BackroomResult<u64> {
    Ok(laravel::db::table(KEYS_TABLE)
        .filter(key.claimed(claim_id))
        .delete()
        .await?)
}

/// Claims `key` for a request with `request_hash`: a claim insert of its row with `receipt`,
/// `state` and a fresh, immutable `claim_id`. It runs inside whatever transaction is open on the
/// default connection, so the claim commits (or rolls back) with the work it guards. `Some` with
/// the row's `claim_id` when this request won the key (settle and release match it, so a caller
/// never touches a row another claim recreated under the key); `None` when another request holds
/// the key: roll back, then answer through [`replay`].
pub(crate) async fn ledger_claim(
    key: &LedgerKey<'_>,
    request_hash: &str,
    receipt: &Receipt,
    state: Option<&str>,
) -> BackroomResult<Option<String>> {
    let claim_id = uuid::Uuid::new_v4().simple().to_string();
    let claimed = crate::storage::claim_row(
        KEYS_TABLE,
        laravel::db::values! {
            panel: key.panel.to_owned(),
            actor_kind: key.actor_kind,
            actor_id: key.actor_id.to_owned(),
            resource_slug: key.resource_slug.to_owned(),
            action_name: key.action_name.to_owned(),
            idempotency_key: key.idempotency_key.to_owned(),
            request_hash: request_hash.to_owned(),
            receipt: receipt.stored(),
            state: state.map(str::to_owned),
            claim_id: claim_id.clone(),
            created_at: crate::clock::timestamp(),
            tenant: key.tenant.clone(),
            on_behalf_of: key.on_behalf_of.clone(),
        },
    )
    .await?;
    Ok(claimed.then_some(claim_id))
}

/// Records what claim `claim_id` produced: its final `receipt` and `state`, stamping
/// `finished_at`. A row another claim recreated under the key is left alone.
pub(crate) async fn ledger_settle(
    key: &LedgerKey<'_>,
    claim_id: &str,
    receipt: &Receipt,
    state: Option<&str>,
) -> BackroomResult<u64> {
    Ok(laravel::db::table(KEYS_TABLE)
        .filter(key.claimed(claim_id))
        .update(laravel::db::values! {
            receipt: receipt.stored(),
            state: state.map(str::to_owned),
            finished_at: crate::clock::timestamp(),
        })
        .await?)
}

/// Frees `key` after claim `claim_id`'s work certainly didn't commit: deletes the row only while
/// it is that claim's and still `reserved`.
pub(crate) async fn ledger_release(key: &LedgerKey<'_>, claim_id: &str) -> BackroomResult<u64> {
    Ok(laravel::db::table(KEYS_TABLE)
        .filter(key.claimed(claim_id) & laravel::db::col("state").eq(RESERVED))
        .delete()
        .await?)
}

/// Deletes the approvals decided before `cutoff` (`backroom:prune`; rows from before `decided_at`
/// was stamped go by when they were asked, so one decided late isn't pruned at once), except an
/// `approved` one whose run hasn't ended: its run and its key's replays still answer with it. The
/// run is checked in the same statement. Returns how many rows went.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn prune(cutoff: laravel::time::Timestamp) -> BackroomResult<u64> {
    use laravel::db::{col, exists, raw, table};

    let live_run = exists(table(crate::runs::TABLE).filter(
        col("backroom_runs.id").eq(raw!("backroom_approvals.run_id"))
            & col("backroom_runs.status").is_not_in(crate::runs::RunStatus::TERMINAL),
    ));
    Ok(table(TABLE)
        .filter(
            col("status").is_not_in([ApprovalStatus::Pending.as_str(), ApprovalStatus::Executing.as_str()])
                & (col("decided_at").lt(cutoff) | (col("decided_at").is_null() & col("created_at").lt(cutoff)))
                & !(col("status").eq(ApprovalStatus::Approved.as_str()) & live_run),
        )
        .delete()
        .await?)
}

/// Deletes ledger rows claimed before `cutoff` (`backroom:prune`), except those whose receipt
/// points at a live approval (`pending`, `executing`, or `approved` and handed off: [`prune`]
/// keeps an approved one while its run is live) or a run that hasn't ended (`queued`,
/// `running`): their replays must keep answering with them, on whatever path today's policy would
/// choose. Returns how many rows went.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn prune_keys(cutoff: laravel::time::Timestamp) -> BackroomResult<u64> {
    use laravel::db::{col, exists, raw, table};

    // `approval:<id>` and `run:<id>`: the ID starts after the prefix.
    let live_approval = exists(table(TABLE).filter(
        col("backroom_approvals.id").eq(raw!("SUBSTR(backroom_action_keys.receipt, 10)"))
            & col("backroom_approvals.status").is_in([
                ApprovalStatus::Pending.as_str(),
                ApprovalStatus::Executing.as_str(),
                ApprovalStatus::Approved.as_str(),
            ]),
    ));
    let live_run = exists(table(crate::runs::TABLE).filter(
        col("backroom_runs.id").eq(raw!("SUBSTR(backroom_action_keys.receipt, 5)"))
            & col("backroom_runs.status").is_not_in(crate::runs::RunStatus::TERMINAL),
    ));
    Ok(table(KEYS_TABLE)
        .filter(
            col("created_at").lt(cutoff)
                & !(col("receipt").starts_with("approval:") & live_approval)
                & !(col("receipt").starts_with("run:") & live_run),
        )
        .delete()
        .await?)
}

/// Releases claim `claim_id` of `key` in its own transaction, logging a failure (the row then
/// stays `reserved`: `outcome_unknown`, never a second run).
pub(super) async fn release_logged(key: &LedgerKey<'_>, claim_id: &str, what: &str) {
    if let Err(release) = transaction(Some(None), async || ledger_release(key, claim_id).await).await {
        tracing::error!(error = %release, "backroom: failed to release {what}");
    }
}

/// The answer to a keyed request the ledger already holds, or `None` when the key
/// is free. A different request hash is `409 conflict`; otherwise the stored receipt answers,
/// whatever path today's policy would choose: `approval:<id>` the approval's receipt,
/// `done:<audit id>` `409 already_ran`, a reveal `409 already_ran` / `outcome_unknown`, and a row
/// still `reserved` `409 outcome_unknown`. Read-only; nothing runs.
pub(crate) async fn replay(
    ctx: &AdminContext,
    slug: &str,
    action: &str,
    key: &str,
    request_hash: &str,
) -> BackroomResult<Option<ActionOutcome>> {
    let ledger = LedgerKey::of(ctx, slug, action, key);
    let Some(row) = ledger_find(&ledger).await? else {
        return Ok(None);
    };
    // A key claimed under another tenant (or as platform) says nothing of its request.
    if row.tenant != ledger.tenant {
        return Err(BackroomError::Conflict(crate::i18n::msg!("refusal.tenant_changed")));
    }
    if row.request_hash != request_hash {
        return Err(BackroomError::Conflict(KEY_REUSED.into()));
    }
    let reserved = row.state.as_deref() == Some(RESERVED);
    match Receipt::parse(&row.receipt) {
        Some(Receipt::Approval(id)) => {
            let approval = find_on_primary(ctx.panel(), &id).await?.filter(|approval| {
                approval.resource_slug == slug && approval.action_name == action && approval.idempotency_key == key
            });
            let Some(approval) = approval else {
                return Err(BackroomError::Conflict(KEY_IN_USE.into()));
            };
            let rt = ctx.runtime().await?;
            if !can_view_in(&rt, ctx, &approval) {
                return Err(BackroomError::Conflict(KEY_IN_USE.into()));
            }
            let mut receipt = ApprovalReceipt::of(&approval);
            // An approved request answers with the run it handed off to, as the caller may see it
            // (an invisible run's id goes too).
            if let Some(run_id) = &approval.run_id {
                match crate::runs::find_on_primary(rt.id(), run_id).await? {
                    Some(run) if crate::runs::can_view(&rt, &ctx.actor, &run) => {
                        receipt.run = Some(Box::new(crate::runs::project(&rt, ctx, run, true).await?));
                    }
                    _ => receipt.run_id = None,
                }
            }
            Ok(Some(ActionOutcome::PendingApproval(receipt)))
        }
        Some(Receipt::Done(_) | Receipt::Reveal) if reserved => Err(BackroomError::OutcomeUnknown),
        Some(Receipt::Done(_)) => Err(BackroomError::AlreadyRan {
            reveal: None,
            outcome: Some("completed".to_owned()),
        }),
        Some(Receipt::Reveal) => Err(BackroomError::AlreadyRan {
            reveal: Some(crate::action::WithheldReveal::new(
                row.reveal_label.unwrap_or_default(),
                "This already ran; its secret was shown once and can't be shown again.",
            )),
            outcome: Some("completed".to_owned()),
        }),
        // Only a keyed create stores this, under the reserved `@create` action.
        Some(Receipt::Created) => Err(BackroomError::Conflict(KEY_IN_USE.into())),
        Some(Receipt::Run(id)) => {
            let run = crate::runs::find_on_primary(ctx.panel(), &id)
                .await?
                .filter(|run| run.resource_slug == slug && run.action_name == action && run.idempotency_key == key);
            let Some(run) = run else {
                return Err(BackroomError::Conflict(KEY_IN_USE.into()));
            };
            let rt = ctx.runtime().await?;
            if !crate::runs::can_view(&rt, &ctx.actor, &run) {
                return Err(BackroomError::Conflict(KEY_IN_USE.into()));
            }
            let receipt = crate::runs::replayed(&rt, ctx, run).await?;
            Ok(Some(ActionOutcome::Queued(receipt)))
        }
        None => Err(BackroomError::Conflict(KEY_IN_USE.into())),
    }
}
