//! Deleting records, at once or held for the owner's confirmation.

use super::*;
use crate::approvals::Held;

/// Deletes a record inside the `Op::Delete` scope (out of scope: `404`). With `expected`, as
/// [`update`]. A delete a delegated actor's mode holds isn't done yet: it waits for the
/// actor's owner ([`Deleted::PendingConfirmation`]); `key` makes that request idempotent.
pub async fn delete(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    expected: Option<&str>,
) -> BackroomResult<Deleted> {
    delete_keyed(rt, ctx, slug, id, expected, None).await
}

/// [`delete`] with an idempotency key for a request that waits for confirmation.
pub async fn delete_keyed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    expected: Option<&str>,
    key: Option<&str>,
) -> BackroomResult<Deleted> {
    let held = Held { key, reason: None };
    delete_held(rt, ctx, slug, id, expected, held).await
}

/// [`delete`] with what the request it may wait as carries.
pub(crate) async fn delete_held(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    expected: Option<&str>,
    held: Held<'_>,
) -> BackroomResult<Deleted> {
    Ok(match delete_marking(rt, ctx, slug, id, expected, held).await? {
        Marked::Done(_) => Deleted::Done,
        Marked::Pending(receipt) => Deleted::PendingConfirmation(receipt),
    })
}

/// What a delete did.
#[derive(Debug)]
#[non_exhaustive]
pub enum Deleted {
    /// The record was deleted (or moved to trash).
    Done,
    /// It waits for the delegated actor's owner to confirm (HTTP `202`).
    PendingConfirmation(crate::approvals::ApprovalReceipt),
}

/// [`delete`], returning the Undo marker of a soft delete (`lifecycle::undo_marker`: this
/// deletion's audit row, its count and the stored `deleted_at`): the precondition an Undo passes
/// to `@restore` (`if_trashed_at`), so it restores this deletion only. `None` for a hard delete.
pub(crate) async fn delete_marking(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    expected: Option<&str>,
    held: Held<'_>,
) -> BackroomResult<Marked> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = resource(rt, slug)?.as_ref();
    let denied = || {
        AuditEntry::new("resource.deleted", Outcome::Denied)
            .resource(slug)
            .record(id)
            .subject(id)
    };
    let scope = audited(ctx, denied(), authorize(res, ctx, Op::Delete)).await?;
    if !res.store().capabilities().delete {
        return Err(BackroomError::Unsupported("delete"));
    }
    let reason = crate::approvals::checked_reason(held.reason)?;
    let held = Held {
        reason: reason.as_deref(),
        ..held
    };
    let key = held.key;
    let hard = res.store().soft_delete_column().is_none();
    // A key that already holds a delete request replays it whatever the actor's mode is
    // now, before the row is read: the owner may have confirmed it (the row is gone), the row may
    // have changed, or the mode may have risen since (the request still waits).
    if let Some(key) = key
        && let Some(receipt) = crate::approvals::replay_delete(ctx, res, id, hard, key).await?
    {
        return Ok(Marked::Pending(receipt));
    }
    // One write and one record against the caller's guardrails, a request for confirmation
    // included. A replay of a request already made answered above, free; a key never makes two
    // deletes one charge, since an ordinary delete claims nothing with it.
    let cost = crate::guardrails::Ask {
        mutations: 1,
        targets: 1,
        write: true,
        ..crate::guardrails::Ask::default()
    };
    let charge = crate::guardrails::admit(rt, ctx, cost).await?;
    let marked = charge
        .run(Box::pin(delete_admitted(
            rt,
            ctx,
            res,
            (slug, id),
            (expected, held),
            scope,
            hard,
        )))
        .await;
    charge.finish().await;
    marked
}

/// [`delete_marking`] once the delete is charged.
async fn delete_admitted(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    (slug, id): (&str, &str),
    (expected, held): (Option<&str>, Held<'_>),
    scope: Option<FilterExpr>,
    hard: bool,
) -> BackroomResult<Marked> {
    let denied = || {
        AuditEntry::new("resource.deleted", Outcome::Denied)
            .resource(slug)
            .record(id)
            .subject(id)
    };
    let read_scope = checked_scope(res, ctx, scope.clone(), expected, false).await?;
    // A delete the delegated actor's mode holds waits for its owner. The client's version
    // is checked now, and only now; the request freezes the row's unprojected hash.
    if let Some(owner) = crate::approvals::delete_confirmer(res, &ctx.actor) {
        // Nobody can confirm on a panel without a browser session.
        if !crate::approvals::takes_confirmations(rt) {
            let refusal = crate::approvals::confirmation_unavailable(rt, owner).await;
            return audited(ctx, denied(), async { Err(refusal) }).await;
        }
        // Only a database-backed store holds the request and the write in one transaction.
        if !crate::approvals::holds_delete_request(res) {
            let refusal = BackroomError::Forbidden(msg!("refusal.confirmation_unsupported"));
            return audited(ctx, denied(), async { Err(refusal) }).await;
        }
        let read = async {
            let before = res
                .store()
                .get(ctx, id.to_owned(), read_scope)
                .await?
                .ok_or(BackroomError::NotFound)?;
            check_version(rt, ctx, res, &before, expected).await?;
            Ok(before)
        };
        let before = match read.await {
            Ok(before) => before,
            // A concurrent retry may have had the request confirmed since this one
            // missed the ledger.
            Err(error) => match held.key {
                Some(key) => match crate::approvals::replay_delete(ctx, res, id, hard, key).await? {
                    Some(receipt) => return Ok(Marked::Pending(receipt)),
                    None => return Err(error),
                },
                None => return Err(error),
            },
        };
        let receipt = Box::pin(crate::approvals::request_delete(rt, ctx, res, id, before, hard, held)).await?;
        return Ok(Marked::Pending(receipt));
    }
    // A resource with file fields locks the row first and retries `Busy` up
    // to 3 times even unversioned, so an overlapping update either ran first or finds no row.
    let files = crate::files::write::has_files(res);
    let retried = if files {
        Some(expected.unwrap_or_default())
    } else {
        expected
    };
    let check = DeleteCheck::Client(expected);
    let result = retry_busy!(retried, {
        // Fire `BeforeLock` before `transaction` so SQLite's `BEGIN IMMEDIATE` blocks between
        // `BeforeLock` and `AfterLock`, matching row-locking servers.
        let before = if files { write_point_result!(BeforeLock) } else { Ok(()) };
        match before {
            Err(error) => Err(error),
            Ok(()) => {
                transaction(res.store().db_connection(), async || {
                    delete_locked(rt, ctx, res, slug, id, scope.clone(), read_scope.clone(), &check)
                        .await?
                        .into_result()
                })
                .await
            }
        }
    });
    let result = match result {
        Err(
            error @ (BackroomError::Validation { .. }
            | BackroomError::ValidationPaths(_)
            | BackroomError::ForbiddenFields { .. }),
        ) => {
            let gates = WriteGates::of(res, ctx).await;
            Err(project_errors(res, ctx, &gates, error))
        }
        other => other,
    };
    audited(ctx, denied(), async { result }).await.map(Marked::Done)
}

/// `409`: the row's file belongs to `owner`, so only a delete there may let it go.
pub(crate) fn owned_file_refusal(owner: &dyn ErasedResource) -> BackroomError {
    BackroomError::Conflict(crate::i18n::msg!(
        "refusal.delete_owned_file",
        resource = owner.plural_label()
    ))
}

/// What [`delete_marking`] did: deleted now (a soft delete's Undo marker), or asked the
/// delegated actor's owner to confirm.
pub(crate) enum Marked {
    /// Deleted, with a soft delete's Undo marker.
    Done(Option<String>),
    /// Waits for the owner's confirmation.
    Pending(crate::approvals::ApprovalReceipt),
}

/// What [`delete_locked`] did.
pub(crate) enum LockedDelete {
    /// Written: a move to trash's Undo marker, if any.
    Done(Option<String>),
    /// Nothing written: the row is gone from `read_scope`, or `check` refused it. Every error
    /// after the write is an `Err` instead, so the caller's transaction rolls the write back.
    Refused(BackroomError),
}

impl LockedDelete {
    fn into_result(self) -> BackroomResult<Option<String>> {
        match self {
            Self::Done(marker) => Ok(marker),
            Self::Refused(error) => Err(error),
        }
    }
}

/// A client's version uses the visible row. A previously confirmed request froze the raw row.
pub(crate) enum DeleteCheck<'a> {
    Client(Option<&'a str>),
    Frozen(&'a (dyn Fn(&Value) -> BackroomResult<()> + Sync)),
}

/// The delete inside the caller's transaction: the locked read under `read_scope`, `check` on the
/// row before anything is written (a version, or a confirmed request's frozen hash), the trash
/// move or the delete under `scope`, the hooks, the tenancy and file checks, and the audit row.
/// Returns what it did: [`LockedDelete`].
#[expect(
    clippy::too_many_arguments,
    reason = "the delete's parts, as its two callers hold them"
)]
pub(crate) async fn delete_locked(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    slug: &str,
    id: &str,
    scope: Option<FilterExpr>,
    read_scope: Option<FilterExpr>,
    check: &DeleteCheck<'_>,
) -> BackroomResult<LockedDelete> {
    // A hard delete through a resource that doesn't own the row's file would leave its upload
    // behind: refused before anything is read or written.
    if res.store().soft_delete_column().is_none()
        && let Some(owner) = crate::files::owner_elsewhere(rt, res)
    {
        return Ok(LockedDelete::Refused(owned_file_refusal(owner.as_ref())));
    }
    let files = crate::files::write::has_files(res);
    if files && let Some(store) = res.atomic_store() {
        store.lock_row(ctx, id).await?;
    }
    if files {
        write_point!(AfterLock);
    }
    let Some(before) = res.store().get_for_update(ctx, id.to_owned(), read_scope).await? else {
        return Ok(LockedDelete::Refused(BackroomError::NotFound));
    };
    let checked = match check {
        DeleteCheck::Client(expected) => check_version(rt, ctx, res, &before, *expected).await,
        DeleteCheck::Frozen(check) => check(&before),
    };
    if let Err(error) = checked {
        return Ok(LockedDelete::Refused(error));
    }
    let typed_before = if res.hooks().after_delete {
        res.load_typed(ctx, id).await?
    } else {
        None
    };
    let links = crate::tenancy::LinkBaseline::take(rt, res, Some(id)).await?;
    // A soft-deleting resource moves the record to trash; the persisted row is the audit `after`.
    let after = if res.store().soft_delete_column().is_some() {
        Some(res.store().trash(ctx, id.to_owned(), scope.clone()).await?)
    } else {
        res.store().delete(ctx, id.to_owned(), scope.clone()).await?;
        None
    };
    res.after_write(ctx, WriteEvent::Deleted { before: &before }, typed_before)
        .await?;
    // A record moved to trash keeps its tenant and its links (a deleted row passes).
    let tenant = crate::tenancy::tenant_of_row(res, &before);
    crate::tenancy::verify_written(rt, ctx, res, id, tenant.as_deref(), Some(&before), None).await?;
    if after.is_some() {
        links.verify(rt, ctx, res, tenant.as_deref(), id).await?;
    }
    // A hard delete lets go of every file (projections captured first); a move
    // to trash keeps them. Either way the audit row holds projections, never keys.
    let projections = match &after {
        None => crate::files::write::discard_deleted(rt, res, &before).await?,
        Some(_) => crate::files::write::projections(rt, res, &before).await?,
    };
    let project = |row: Value| crate::files::write::apply(&projections, row);
    let mut entry = AuditEntry::new("resource.deleted", Outcome::Ok)
        .resource(slug)
        .record(id)
        .subject(id)
        .title(audit::safe_title(rt, res, &before))
        .before(project(audit::redact(res.fields(), &before)));
    if let Some(after) = &after {
        entry = entry.after(project(audit::redact(res.fields(), after)));
    }
    let audit_id = audit::record_returning_id(ctx, entry).await?;
    // A move to trash names itself for an Undo: its stored marker, its audit row, and how
    // many moves of this record to trash the log now holds (this one included).
    let Some(deleted_at) = after
        .as_ref()
        .and_then(|after| crate::lifecycle::trash_marker(res, after))
    else {
        return Ok(LockedDelete::Done(None));
    };
    let (count, _) = audit::trash_events(ctx.panel(), slug, id, &audit_id).await?;
    Ok(LockedDelete::Done(Some(crate::lifecycle::undo_marker(
        count,
        &audit_id,
        &deleted_at,
    ))))
}
