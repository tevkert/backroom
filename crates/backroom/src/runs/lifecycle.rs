//! How a run ends: the one terminal transition, cancelling, and reconciling runs whose push was
//! lost or whose worker stopped.

use super::*;

// --- The terminal transition --------------------------------------------------------------------

/// Which finisher moves the run, and the condition its update carries.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Guard {
    /// The worker (or its start checks): `status = 'running' AND attempt = ?`.
    Worker { attempt: i64 },
    /// A cancel of a queued run: `status = 'queued'`.
    Queued,
    /// The reconciler's deadline: `status = 'queued' AND start_by <= ?`.
    NotStarted { now: Timestamp },
    /// The reconciler's lost worker: `status = 'running' AND attempt = ? AND heartbeat_at < ?`.
    WorkerLost { attempt: i64, cutoff: Timestamp },
}

impl Guard {
    fn condition(self, panel: &str, id: &str) -> db::Condition {
        let id = col("id").eq(id.to_owned()) & col("panel").eq(panel.to_owned());
        match self {
            Self::Worker { attempt } => id & col("status").eq("running") & col("attempt").eq(attempt),
            Self::Queued => id & col("status").eq("queued"),
            Self::NotStarted { now } => id & col("status").eq("queued") & col("start_by").le(now),
            Self::WorkerLost { attempt, cutoff } => {
                id & col("status").eq("running") & col("attempt").eq(attempt) & col("heartbeat_at").lt(cutoff)
            }
        }
    }
}

/// The one terminal transition: the guarded update and, only when it moved the row,
/// in the same default-connection transaction, the final audit row, the requester's notice, and
/// the quota release. A finisher that loses the race changes and writes nothing (`false`).
pub(super) async fn finish(
    rt: &PanelRuntime,
    run: &Run,
    guard: Guard,
    terminal: Terminal,
    handle: Option<&RunHandle>,
) -> BackroomResult<bool> {
    let _gate = match handle {
        Some(handle) => Some(handle.gate.lock().await),
        None => None,
    };
    if let Some(handle) = handle
        && let Err(error) = handle.reload_board().await
    {
        tracing::warn!(run = %run.id, error = %error, "backroom: reloading a run's board failed; its end keeps the row's counts");
    }
    // After a chunk interrupted while it committed, if that reload failed, the row holds what
    // committed: keep its counts and outcomes rather than the tally's.
    let boards = handle
        .filter(|handle| !handle.interrupted.load(Ordering::SeqCst))
        .map(|handle| handle.with_tally(|tally| (tally.board.clone(), tally.flushed.clone())));
    let finished = transaction(Some(None), async || {
        let now = crate::clock::timestamp();
        let mut values = db::Values::new()
            .set("status", terminal.status.as_str())
            .set("finished_at", now)
            .set("result_json", terminal.result.clone())
            .set(
                "error_json",
                terminal
                    .error
                    .as_ref()
                    .map(|error| serde_json::to_string(error).unwrap_or_default()),
            );
        // Publish the binding evidence only with the winning successful check attempt.
        if run.action_name == crate::import::CHECK
            && terminal.status == RunStatus::Succeeded
            && let Some(input) = handle.and_then(|h| h.sealed_check.get())
        {
            values = values.set("input_json", input.clone());
        }
        if let Some((board, flushed)) = &boards {
            values = values
                .set("progress_total", board.total)
                .set("progress_done", col("progress_done") + (board.done - flushed.done))
                .set(
                    "progress_failed",
                    col("progress_failed") + (board.failed - flushed.failed),
                )
                .set(
                    "progress_skipped",
                    col("progress_skipped") + (board.skipped - flushed.skipped),
                )
                .set("note", board.note.clone())
                .set(
                    "outcomes_json",
                    serde_json::to_string(&board.outcomes).unwrap_or_default(),
                );
        }
        if let Some(by) = &terminal.cancelled_by {
            values = values
                .set("cancel_requested_at", now)
                .set("cancel_requested_by_kind", by.kind.as_str())
                .set("cancel_requested_by_id", by.id.clone());
        }
        let updated = db::table(TABLE)
            .filter(guard.condition(&run.panel, &run.id))
            .update(values)
            .await?;
        if updated == 0 {
            return Ok(false);
        }
        // Every terminal status lets go of the run's input files, here; a succeeded import check
        // keeps its file for its commit, until the check's TTL.
        let kept = match (terminal.status, run.action_name.as_str()) {
            (RunStatus::Succeeded, crate::import::CHECK) => rt
                .resource(&run.resource_slug)
                .and_then(|res| res.import_config())
                .map(|config| crate::import::commit_deadline(now, config)),
            _ => None,
        };
        match kept {
            Some(until) => crate::import::keep_check_file(&run.panel, &run.id, until).await?,
            None => {
                crate::files::action_upload::release(&run.panel, &crate::files::action_upload::run_key(&run.id))
                    .await?;
            }
        }
        if run.action_name == crate::import::COMMIT {
            crate::import::release_slot(&run.panel, &run.resource_slug).await?;
        }
        let ended = find_any(&run.id).await?.ok_or(BackroomError::NotFound)?;
        // The final audit row: counts, never ids, reasons, or messages.
        let outcome = match terminal.status {
            RunStatus::Succeeded => Outcome::Ok,
            RunStatus::Denied => Outcome::Denied,
            _ => Outcome::Error,
        };
        let mut after = json!({
            "status": ended.status,
            "done": ended.progress_done,
            "failed": ended.progress_failed,
            "skipped": ended.progress_skipped,
            "error_code": terminal.error.as_ref().map(|error| error.code.clone()),
        });
        let counts = handle.and_then(|handle| {
            handle
                .audit_counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        });
        if let (Some(counts), Some(after)) = (counts, after.as_object_mut()) {
            after.extend(counts);
        }
        let mut entry = AuditEntry::new("action.executed", outcome)
            .resource(ended.resource_slug.clone())
            .action(ended.action_name.clone())
            .record(ended.id.clone())
            .after(after);
        if let Some(approver) = &ended.approved_by_id {
            entry = entry
                .requested_by(ended.requested_by_id.clone(), ended.requested_by_kind)
                .approved_by(approver.clone());
        }
        // The mode the worker last checked the requester under (unknown when it never
        // reached a fence), never the stored actor's placeholder.
        if ended.requested_token_id.is_some() {
            entry = entry.requester_mode(handle.and_then(RunHandle::live_mode));
        }
        let audit_ctx = rt
            .context(ended.stored_actor(), ended.surface, ended.trace_id.clone())
            .kernel();
        audit::record(&audit_ctx, entry).await?;
        Box::pin(crate::notify::run_notice(rt, &ended)).await?;
        // The quota release can't drift below zero.
        db::table(QUOTAS_TABLE)
            .filter(quota_row(&ended.panel, ended.requested_by_kind, &ended.requested_by_id) & col("count").gt(0_i64))
            .update(values! { count: col("count") - 1 })
            .await?;
        Ok(true)
    })
    .await?;
    if finished && let (Some(handle), Some((board, _))) = (handle, boards) {
        handle.with_tally(|tally| tally.flushed = board);
    }
    Ok(finished)
}

/// Ends `run`, whose panel is no longer registered, `failed (panel_unavailable)`
/// under `guard`, releasing its run slot keyed by its stored panel in the same transaction. No
/// audit row and no notice (they need the panel's runtime); a warning instead.
pub(super) async fn end_orphan(run: &Run, guard: Guard) -> BackroomResult<bool> {
    let ended = transaction(Some(None), async || {
        let terminal = Terminal::error(
            RunStatus::Failed,
            "panel_unavailable",
            msg!("run.error.panel_unavailable"),
        );
        let values = db::Values::new()
            .set("status", terminal.status.as_str())
            .set("finished_at", crate::clock::timestamp())
            .set(
                "error_json",
                terminal
                    .error
                    .as_ref()
                    .map(|error| serde_json::to_string(error).unwrap_or_default()),
            );
        let updated = db::table(TABLE)
            .filter(guard.condition(&run.panel, &run.id))
            .update(values)
            .await?;
        if updated == 0 {
            return Ok(false);
        }
        crate::files::action_upload::release(&run.panel, &crate::files::action_upload::run_key(&run.id)).await?;
        if run.action_name == crate::import::COMMIT {
            crate::import::release_slot(&run.panel, &run.resource_slug).await?;
        }
        db::table(QUOTAS_TABLE)
            .filter(quota_row(&run.panel, run.requested_by_kind, &run.requested_by_id) & col("count").gt(0_i64))
            .update(values! { count: col("count") - 1 })
            .await?;
        Ok(true)
    })
    .await?;
    if ended {
        tracing::warn!(run = %run.id, panel = %run.panel, "backroom: a run's panel isn't registered; it ended panel_unavailable");
    }
    Ok(ended)
}

// --- Cancel --------------------------------------------------------------------------------------

/// Cancels run `id` (`202` with the run): a queued run ends `cancelled` at once; a running one
/// gets `cancel_requested_at`, and its body stops at its next fence or checkpoint. `404` for a
/// run the caller may not see, `403` for one they may not cancel (read-only callers included),
/// `409` once it has ended.
///
/// # Errors
///
/// As above, or the database's error.
pub async fn cancel(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<RunView> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let run = load_visible(rt, ctx, id).await?;
    let denied = || {
        AuditEntry::new("run.cancelled", Outcome::Denied)
            .resource(run.resource_slug.clone())
            .action(run.action_name.clone())
            .record(run.id.clone())
    };
    if ctx.actor.is_read_only() {
        let error = BackroomError::Forbidden(ctx.read_only_refusal(msg!("refusal.read_only_cancel")));
        audit::record_denied(ctx, denied()).await;
        return Err(error);
    }
    if !may_cancel(rt, &ctx.actor, &run) {
        audit::record_denied(ctx, denied()).await;
        return Err(BackroomError::Forbidden(msg!("refusal.cancel_run")));
    }
    if run.status.is_terminal() {
        return Err(BackroomError::Conflict(msg!(
            "error.run_ended",
            status = run.status.to_string()
        )));
    }
    let accepted = AuditEntry::new("run.cancelled", Outcome::Ok)
        .resource(run.resource_slug.clone())
        .action(run.action_name.clone())
        .record(run.id.clone());
    if run.status == RunStatus::Queued {
        let terminal = Terminal {
            cancelled_by: Some(ctx.actor.clone()),
            ..Terminal::error(
                RunStatus::Cancelled,
                "cancelled",
                msg!("run.error.cancelled_before_start"),
            )
        };
        if finish(rt, &run, Guard::Queued, terminal, None).await? {
            audit::record(ctx, accepted).await?;
            return get_fresh(rt, ctx, id).await;
        }
    }
    let now = crate::clock::timestamp();
    let requested = db::table(TABLE)
        .filter(
            col("id").eq(id.to_owned())
                & col("panel").eq(rt.id().to_owned())
                & col("status").is_in(["queued", "running"])
                & col("cancel_requested_at").is_null(),
        )
        .update(values! {
            cancel_requested_at: now,
            cancel_requested_by_kind: ctx.actor.kind.as_str(),
            cancel_requested_by_id: ctx.actor.id.clone(),
        })
        .await?;
    if requested > 0 {
        crate::security::enforce::may_last();
    }
    // The primary: the request just wrote the row, or found it ended there.
    let current = find_on_primary(rt.id(), id).await?.ok_or(BackroomError::NotFound)?;
    if requested == 0 && current.status.is_terminal() {
        return Err(BackroomError::Conflict(msg!(
            "error.run_ended",
            status = current.status.to_string()
        )));
    }
    if requested > 0 {
        audit::record(ctx, accepted).await?;
    }
    project(rt, ctx, current, true).await
}

pub(super) fn may_cancel(rt: &PanelRuntime, actor: &Actor, run: &Run) -> bool {
    !actor.is_read_only()
        && rt.tenant_of_actor(actor).sees(run.tenant.as_deref())
        && (run.is_requester(actor) || (actor.is_human() && rt.is_admin(actor)))
}

// --- Reconciliation ------------------------------------------------------------------------------

/// What one reconciler pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Reconciled {
    /// Runs pushed again.
    pub redispatched: u64,
    /// Runs ended `failed (not_started)`.
    pub not_started: u64,
    /// Runs ended `failed (worker_lost)`.
    pub worker_lost: u64,
}

/// One reconciler pass, safe to run concurrently with workers and other passes (every
/// write is a guarded update): re-dispatch queued runs whose push is overdue (2, 4, then 8
/// minutes; at most 5 times), end queued runs past their deadline `failed (not_started)`, and
/// end running runs whose heartbeat is over 60 s old `failed (worker_lost)`.
///
/// Each of the three takes at most 500 runs a pass, oldest first, so a backlog drains over the
/// next passes (every 15 s on the scheduler) instead of being loaded whole.
///
/// # Errors
///
/// The database's error.
pub async fn reconcile() -> BackroomResult<Reconciled> {
    reconcile_with(async || {}).await
}

/// [`reconcile`], calling `between` after the pass read its candidates and before it updates
/// any (tests use it to race the pass).
pub(crate) async fn reconcile_with(between: impl AsyncFnOnce()) -> BackroomResult<Reconciled> {
    // Table-wide scans, each row's side effects under its own panel.
    let registry = crate::panels::registry().await?;
    let now = crate::clock::timestamp();
    let batch = batch_size(RECONCILE_BATCH);
    let minutes = |n: i64| {
        now.checked_sub(laravel::time::SignedDuration::from_mins(n))
            .unwrap_or(now)
    };
    // The backoff is part of the selection: a run still waiting out its 4 or 8 minutes would
    // otherwise take a place in the batch from one that is due.
    let overdue = Run::query()
        .filter(
            Run::status.eq(RunStatus::Queued)
                & Run::dispatch_seq.lt(MAX_DISPATCH_SEQ)
                & Run::start_by.gt(now)
                & ((Run::dispatch_seq.eq(1) & Run::dispatched_at.le(minutes(2)))
                    | (Run::dispatch_seq.eq(2) & Run::dispatched_at.le(minutes(4)))
                    | Run::dispatched_at.le(minutes(8))),
        )
        .order_by(Run::dispatched_at.asc())
        .order_by(Run::id.asc())
        .limit(batch)
        .get()
        .await?
        .into_iter()
        .map(Run::checked)
        .collect::<BackroomResult<Vec<_>>>()?;
    let expired = Run::query()
        .filter(Run::status.eq(RunStatus::Queued) & Run::start_by.le(now))
        .order_by(Run::start_by.asc())
        .order_by(Run::id.asc())
        .limit(batch)
        .get()
        .await?
        .into_iter()
        .map(Run::checked)
        .collect::<BackroomResult<Vec<_>>>()?;
    let cutoff = now
        .checked_sub(laravel::time::SignedDuration::from_secs(LOST_AFTER))
        .unwrap_or(now);
    let lost = Run::query()
        .filter(Run::status.eq(RunStatus::Running) & Run::heartbeat_at.lt(cutoff))
        .order_by(Run::heartbeat_at.asc())
        .order_by(Run::id.asc())
        .limit(batch)
        .get()
        .await?
        .into_iter()
        .map(Run::checked)
        .collect::<BackroomResult<Vec<_>>>()?;
    between().await;

    let mut done = Reconciled::default();
    for run in overdue {
        // A run whose panel is gone is never pushed again.
        if registry.get(&run.panel).is_none() {
            if end_orphan(&run, Guard::Queued).await? {
                done.not_started += 1;
            }
            continue;
        }
        let won = db::table(TABLE)
            .filter(
                col("id").eq(run.id.clone())
                    & col("panel").eq(run.panel.clone())
                    & col("status").eq("queued")
                    & col("dispatch_seq").eq(run.dispatch_seq),
            )
            .update(values! { dispatch_seq: col("dispatch_seq") + 1, dispatched_at: now })
            .await?;
        if won == 0 {
            continue;
        }
        done.redispatched += 1;
        if let Err(error) = dispatch(&run.id, run.queue_connection.as_deref(), run.queue_name.as_deref()).await {
            tracing::error!(run = %run.id, error = %error, "backroom: re-dispatching a run failed");
        }
    }
    for run in expired {
        let guard = Guard::NotStarted { now };
        let Some(rt) = registry.get(&run.panel) else {
            if end_orphan(&run, guard).await? {
                done.not_started += 1;
            }
            continue;
        };
        let terminal = Terminal::error(RunStatus::Failed, "not_started", msg!("run.error.not_started"));
        if finish(rt, &run, guard, terminal, None).await? {
            done.not_started += 1;
        }
    }
    for run in lost {
        let terminal = Terminal::error(RunStatus::Failed, "worker_lost", msg!("run.error.worker_lost"));
        let guard = Guard::WorkerLost {
            attempt: run.attempt,
            cutoff,
        };
        let Some(rt) = registry.get(&run.panel) else {
            if end_orphan(&run, guard).await? {
                done.worker_lost += 1;
            }
            continue;
        };
        if finish(rt, &run, guard, terminal, None).await? {
            done.worker_lost += 1;
        }
    }
    Ok(done)
}

/// The most runs each of [`reconcile`]'s selections takes in one pass.
const RECONCILE_BATCH: u64 = 500;

/// A maintenance load's batch size: `default`, or the one a test set.
pub(crate) fn batch_size(default: u64) -> u64 {
    #[cfg(feature = "testing")]
    if let Some(size) = crate::testing::batch_override() {
        return size;
    }
    default
}

/// Deletes terminal runs that finished before `cutoff`; returns how many.
pub(crate) async fn prune(cutoff: Timestamp) -> BackroomResult<u64> {
    Ok(db::table(TABLE)
        .filter(col("status").is_in(RunStatus::TERMINAL) & col("finished_at").lt(cutoff))
        .delete()
        .await?)
}
