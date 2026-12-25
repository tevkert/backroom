//! A run in the worker: the claim, the start checks as the requester's live identity, the body
//! under a timeout with a heartbeat, and its stored result.

use super::*;

// --- Execution -----------------------------------------------------------------------------------

/// What the `backroom.run` job does: claims run `run_id` (`queued` and before its deadline; any
/// delivery may claim it, once) and runs it. A delivery that claims nothing exits.
///
/// # Errors
///
/// The database's error (the body's own failures end the run, not the job).
pub async fn execute(run_id: &str) -> BackroomResult<()> {
    // Boxed: a sync queue runs this inside the request that dispatched it, and in debug builds
    // the inline future overflows a 2 MB test thread's stack.
    Box::pin(execute_boxed(run_id)).await
}

async fn execute_boxed(run_id: &str) -> BackroomResult<()> {
    // The run executes under its own panel; one no longer registered ends it.
    let Some(queued) = find_any(run_id).await? else {
        return Ok(());
    };
    let registry = crate::panels::registry().await?;
    let Some(rt) = registry.get(&queued.panel).cloned() else {
        end_orphan(&queued, Guard::Queued).await?;
        return Ok(());
    };
    let now = crate::clock::timestamp();
    let claimed = db::table(TABLE)
        .filter(
            col("id").eq(run_id.to_owned())
                & col("panel").eq(queued.panel.clone())
                & col("status").eq("queued")
                & col("start_by").gt(now),
        )
        .update(values! {
            status: "running",
            attempt: col("attempt") + 1,
            started_at: now,
            heartbeat_at: now,
        })
        .await?;
    if claimed == 0 {
        return Ok(());
    }
    let Some(run) = find_any(run_id).await? else {
        return Ok(());
    };
    if run.status != RunStatus::Running {
        return Ok(());
    }
    // In the language its request had, whoever dispatched the job. `in_language` boxes the run's
    // future (its body and its terminal write), which is large, and which a sync queue polls inside
    // the request's own.
    //
    // A run without a language was started by the app's own code (`Acting`): Laravel gave the job the
    // language that code ran in.
    let language = match run.locale.as_deref() {
        Some(locale) => rt.languages().spelling(Some(locale)).to_owned(),
        None => laravel::lang::locale(),
    };
    crate::i18n::in_language(&language, run_claimed(&rt, run)).await
}

/// A refusal at start: `denied` (with the refusal) or `stale` (its code and message).
enum Refused {
    Denied(BackroomError),
    Stale(&'static str, Text),
}

impl Refused {
    /// The targets changed since approval.
    fn targets_changed() -> Self {
        Self::Stale("stale", msg!("run.error.stale"))
    }
}

impl From<BackroomError> for Refused {
    fn from(error: BackroomError) -> Self {
        Self::Denied(error)
    }
}

struct Started<'a> {
    ctx: AdminContext,
    res: &'a dyn ErasedResource,
    action: &'a dyn ErasedAction,
    scope: Option<crate::security::FilterExpr>,
    input: Value,
    /// The keys the body gets (all matching: those that passed the start checks).
    ids: Vec<String>,
    /// All matching: the frozen keys the start checks skipped.
    skips: Vec<SkippedTarget>,
    /// All matching: the frozen query as the requester's list validation accepted it at start.
    listed: Option<crate::security::enforce::ListScope>,
}

/// The start checks, as the requester's current identity on its originating surface.
async fn start_checks<'a>(rt: &'a PanelRuntime, run: &Run) -> Result<Started<'a>, Refused> {
    let res = rt.resource(&run.resource_slug).ok_or(BackroomError::NotFound)?.as_ref();
    let action = res.action(&run.action_name).ok_or(BackroomError::NotFound)?.as_ref();
    // What the action does is a property of the request, not of its requester: compared first,
    // on every delivery, before anything is read.
    let verdict = crate::contract::assess(
        res,
        action,
        run.target_ids().len(),
        run.requested_by_kind,
        run.contract_json.as_deref(),
    );
    if let Some(code) = verdict.code() {
        tracing::info!(run = %run.id, code, fields = ?verdict.fields(), "backroom: a run ended stale: it no longer matches its action or limits");
        return Err(Refused::Stale(code, crate::contract::run_error(code)));
    }
    let stored = StoredRequester {
        kind: run.requested_by_kind,
        id: &run.requested_by_id,
        token_id: run.requested_token_id.as_deref(),
        tenant: run.tenant.as_deref(),
    };
    let actor = reload_requester(rt, &stored).await?;
    let ctx = rt.stored_context(actor, run.surface, run.trace_id.clone(), run.locale.as_deref());
    // The body's `CallKey`: the run's own key, the same for every attempt.
    let call = approvals::call_key(rt, &ctx, &run.resource_slug, &run.action_name, &run.idempotency_key);
    let ctx = ctx.with_call_key(call);
    if action.queue().is_none() || action.builtin().is_some() {
        return Err(BackroomError::Forbidden(msg!("refusal.no_longer_queued")).into());
    }
    // A secret can't reach a person through a run.
    if action.reveals() {
        return Err(BackroomError::Forbidden(msg!("refusal.reveal")).into());
    }
    let scope = approvals::authorize_action(res, action, &ctx).await?;
    let ids = run.target_ids();
    let skipping = action.on_refusal() == OnRefusal::SkipAndReport;
    let (rows, ids, skips, listed) = match &run.target_query_json {
        Some(stored) => {
            let (ids, skips, listed) = start_matching(rt, res, action, &ctx, run, stored, scope.clone()).await?;
            (Vec::new(), ids, skips, Some(listed))
        }
        None if action.target() == ActionTarget::Standalone => (Vec::new(), ids.to_vec(), Vec::new(), None),
        // Skipping per target: each one is checked on its own, as the chunks check it.
        None if skipping => {
            let hashes = target_hashes(run);
            let within = approvals::target_scope(res, &ctx, scope.clone()).await?;
            let found = res.store().get_many(&ctx, &ids, within, false).await?;
            let (mut rows, mut kept, mut skips) = (Vec::new(), Vec::new(), Vec::new());
            for (id, row) in ids.iter().zip(found) {
                match skip_of(res, action, &ctx, hashes.as_ref(), id, row.as_ref(), NO_LONGER_IN_SCOPE) {
                    Some(skip) => skips.push(skip),
                    None => {
                        kept.push(id.clone());
                        rows.extend(row);
                    }
                }
            }
            (rows, kept, skips, None)
        }
        None => {
            let rows = approvals::load_targets(res, &ctx, &ids, scope.clone(), false).await?;
            if let Some(message) = approvals::refusals(res, action, &ctx, &rows) {
                return Err(BackroomError::Forbidden(message.into()).into());
            }
            (rows, ids.to_vec(), Vec::new(), None)
        }
    };
    let input: Value =
        serde_json::from_str(&run.input_json).map_err(|_| BackroomError::invalid("The stored input is unreadable."))?;
    // The stored input is sealed (its files consumed at request time).
    crate::files::action_upload::validate_sealed(action, &input)?;
    // The frozen input under the current conditions, before any provider.
    crate::action_when::still_shown(&ctx, action, &input)?;
    // Computed options, recomputed as the requester: a value no longer offered denies.
    approvals::still_offered(action, &ctx, &input).await?;
    // Every input file is still bound to this run.
    if !crate::files::action_upload::still_bound(
        rt,
        res,
        action,
        &input,
        &crate::files::action_upload::run_key(&run.id),
    )
    .await?
    {
        return Err(BackroomError::Forbidden(msg!("refusal.input_gone")).into());
    }
    // The current approval requirement binds runs queued directly; an approval-born run runs only
    // under the requirement it was approved under: a confirmed one only while
    // no org approval is due, and one queued directly only while no confirmation is.
    let grant = match grant_of(run) {
        // The roles it was granted under: frozen on the run, else the approval's. With neither
        // (the approval was pruned), any requirement now refuses it (fail closed).
        approvals::Grant::Approval(None) => match &run.approval_id {
            Some(approval_id) => approvals::Grant::Approval(
                approvals::find_on(&run.panel, approval_id)
                    .await?
                    .map(|granted| granted.approver_roles.0),
            ),
            None => approvals::Grant::Approval(None),
        },
        grant => grant,
    };
    // A commit holds exactly its check's file, and the database can still run it, under the
    // import's approval requirement as it was granted (none, when it was queued directly).
    if action.import_stage() == Some(crate::import::ImportStage::Commit) {
        crate::import::start_checks(rt, res, &input, &run.id).await?;
        let granted = match &grant {
            approvals::Grant::Approval(roles) => roles.as_deref(),
            approvals::Grant::None | approvals::Grant::Confirmation => None,
        };
        if crate::import::policy_outgrown(res, &input, granted)? {
            tracing::info!(run = %run.id, code = crate::contract::LIMITS, "backroom: an import run ended stale: it now needs another approval");
            let code = crate::contract::LIMITS;
            return Err(Refused::Stale(code, crate::contract::run_error(code)));
        }
    }
    if let Some(problem) = approvals::grant_problem(action, &ctx, &grant).await? {
        return Err(BackroomError::Forbidden(problem.message()).into());
    }
    if !skipping {
        fresh(res, run, &rows)?;
    }
    Ok(Started {
        ctx,
        res,
        action,
        scope,
        input,
        ids,
        skips,
        listed,
    })
}

/// The start checks of an "all matching" run: the action still runs on all matching
/// records, the frozen query still passes the list's validation as the requester now (a refusal,
/// or a query that no longer validates, denies the run), and each frozen key is a member of it in
/// the requester's current `List` ∩ `Get` ∩ action scope, not refused by `can_run`, and (for an
/// approved run) unchanged since approval. The rest are skips, not refusals. Returns the keys the
/// body gets, the skips, and the query as validated now.
async fn start_matching(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    run: &Run,
    stored: &str,
    scope: Option<crate::security::FilterExpr>,
) -> Result<(Vec<String>, Vec<SkippedTarget>, crate::security::enforce::ListScope), Refused> {
    if action.max_targets() <= approvals::MAX_TARGETS || action.target() != ActionTarget::Records {
        return Err(BackroomError::Forbidden(msg!("refusal.request_again")).into());
    }
    let listed = frozen_query(rt, res, ctx, stored).await?;
    let hashes = target_hashes(run);
    let ids = run.target_ids();
    let rows = approvals::select_members(res, ctx, &ids, &listed, scope, false).await?;
    let mut kept = Vec::new();
    let mut skips = Vec::new();
    for (id, row) in ids.iter().zip(rows) {
        match skip_of(
            res,
            action,
            ctx,
            hashes.as_ref(),
            id,
            row.as_ref(),
            approvals::NO_LONGER_MATCHES,
        ) {
            Some(skip) => skips.push(skip),
            None => kept.push(id.clone()),
        }
    }
    Ok((kept, skips, listed))
}

/// The frozen query of an "all matching" run, validated as the list validates it for `ctx`'s
/// actor now. A query that no longer validates is a refusal (`403`), as an unauthorized one is.
/// Relation terms the requester lost aren't a refusal; the query then matches nothing.
pub(super) async fn frozen_query(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    stored: &str,
) -> BackroomResult<crate::security::enforce::ListScope> {
    let query: approvals::TargetQuery =
        serde_json::from_str(stored).map_err(|_| BackroomError::Forbidden("The run's query is unreadable.".into()))?;
    let listed = crate::relations::seam::frozen_list_query(rt, res, ctx, &query).await;
    listed.map_err(|error| match error {
        error if error.is_forbidden() => error,
        error => {
            BackroomError::Forbidden(format!("The run's query is no longer valid: {}", error.public_message()).into())
        }
    })
}

/// Why a queued body's chunk skips a stored target: `out_of_scope` when it went, the reason for its
/// skips' text.
pub(crate) const NO_LONGER_IN_SCOPE: &str = "No longer in scope.";

/// The per-target hashes a target is checked against before it runs.
pub(crate) struct TargetHashes {
    hashes: BTreeMap<String, String>,
    /// The versions a caller sent: only the targets listed are checked, and a change is
    /// `stale_context`. Otherwise (an approval's) every target is checked, and a change (or a
    /// missing hash) is `changed`.
    versions: bool,
}

impl TargetHashes {
    /// An approval's hashes: every target must match its own.
    pub(crate) const fn approved(hashes: BTreeMap<String, String>) -> Self {
        Self {
            hashes,
            versions: false,
        }
    }
}

/// Why target `id` (its row under the live predicate, `None` when it left it) is skipped: it left
/// the predicate (`out_of_scope`, with the reason `gone`), `can_run` refuses it (`refused`), it
/// changed since approval (`changed`), or since its caller read it (`stale_context`). `None`: it
/// runs.
pub(crate) fn skip_of(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    hashes: Option<&TargetHashes>,
    id: &str,
    row: Option<&Value>,
    gone: &str,
) -> Option<SkippedTarget> {
    let (code, reason) = match row {
        None => ("out_of_scope", gone.to_owned()),
        Some(row) => match approvals::refusal(res, action, ctx, row) {
            Some(reason) => ("refused", clip(&reason)),
            None => {
                let frozen = hashes?;
                match frozen.hashes.get(id) {
                    None if frozen.versions => return None,
                    expected
                        if expected.map(String::as_str)
                            == Some(approvals::target_hash(res, std::slice::from_ref(row)).as_str()) =>
                    {
                        return None;
                    }
                    _ if frozen.versions => ("stale_context", approvals::STALE.to_owned()),
                    _ => ("changed", "Changed since approval.".to_owned()),
                }
            }
        },
    };
    Some(SkippedTarget {
        id: id.to_owned(),
        reason_code: code.to_owned(),
        reason: Some(reason),
    })
}

/// The freshness of an approved run at start: in ids mode, the whole set of targets
/// (`rows`, in the run's key order) against the hash frozen at approval; a change is `stale`.
/// Runs not born from an approval pass.
///
/// Query mode (a frozen `target_query`) has no whole-set check: [`start_matching`] checks
/// membership first and then each remaining key's frozen per-target hash, as skips.
///
/// An approved run with targets whose per-target hashes are absent or unreadable is `stale` too:
/// nothing proves its targets unchanged (fail closed).
fn fresh(res: &dyn ErasedResource, run: &Run, rows: &[Value]) -> Result<(), Refused> {
    if run.target_query_json.is_some() || run.approval_id.is_none() {
        return Ok(());
    }
    let Some(etag) = &run.approved_target_etag else {
        return Err(Refused::targets_changed());
    };
    let hashes_lost = !run.target_ids().is_empty()
        && approvals::frozen_hashes(run.target_hashes_json.as_deref(), &run.target_ids()).is_none();
    if hashes_lost || approvals::target_hash(res, rows) != *etag {
        return Err(Refused::targets_changed());
    }
    Ok(())
}

/// The per-target hashes a run checks each target against. An approved run: its frozen hashes,
/// or none at all when they are absent, unreadable or partial, so every target reads as changed.
/// A run queued directly: the hashes of the targets its caller sent versions for (the rest go
/// unchecked), or `None` when it sent none.
pub(super) fn target_hashes(run: &Run) -> Option<TargetHashes> {
    if run.approval_id.is_some() {
        return Some(TargetHashes::approved(
            approvals::frozen_hashes(run.target_hashes_json.as_deref(), &run.target_ids()).unwrap_or_default(),
        ));
    }
    let hashes = serde_json::from_str(run.target_hashes_json.as_deref()?).unwrap_or_default();
    Some(TargetHashes { hashes, versions: true })
}

/// A claimed run: start checks, then the body under its timeout, then the one terminal
/// transition. The heartbeat runs from the claim on, start checks included, and the body starts
/// only if the run is still this attempt's `running` run just before it (the reconciler may have
/// ended it while the start checks waited).
async fn run_claimed(rt: &PanelRuntime, run: Run) -> BackroomResult<()> {
    let guard = Guard::Worker { attempt: run.attempt };
    let handle = Arc::new(RunHandle::new(rt, &run));
    // The heartbeat stops with the worker: when this future is dropped (a killed or cancelled
    // worker), the guard aborts it, so a stopped worker's run can't look alive.
    let beat = Beat({
        let handle = Arc::clone(&handle);
        laravel::task::spawn(async move {
            while !handle.lost.load(Ordering::SeqCst) {
                tokio::time::sleep(HEARTBEAT).await;
                handle.heartbeat().await;
            }
        })
    });
    let started = match start_checks(rt, &run).await {
        Ok(started) => started,
        Err(Refused::Denied(error)) if is_refusal(&error) => {
            drop(beat);
            let terminal = Terminal::error(RunStatus::Denied, error.code(), error.public_text());
            finish(rt, &run, guard, terminal, None).await?;
            return Ok(());
        }
        Err(Refused::Denied(error)) => {
            drop(beat);
            let terminal = Terminal::error(RunStatus::Failed, error.code(), error.public_text());
            finish(rt, &run, guard, terminal, None).await?;
            return Err(error);
        }
        Err(Refused::Stale(code, message)) => {
            drop(beat);
            let terminal = Terminal::error(RunStatus::Stale, code, message);
            finish(rt, &run, guard, terminal, None).await?;
            return Ok(());
        }
    };
    let ids = started.ids;
    if run.target_query_json.is_some() || started.action.on_refusal() == OnRefusal::SkipAndReport {
        // All matching, or skipping per target: the start checks' skips go on the board (written
        // with the first chunk or the terminal transition); with nothing left, the body never
        // runs.
        handle.with_tally(|tally| {
            tally.board.skipped += i64::try_from(started.skips.len()).unwrap_or(i64::MAX);
            for skip in started.skips {
                tally.board.outcomes.skip(skip);
            }
        });
        if ids.is_empty() {
            let response = crate::action::ActionResponse::message("Nothing to do: every target was skipped.");
            let terminal = Terminal {
                status: RunStatus::Succeeded,
                result: Some(stored_result(&response, None)),
                error: None,
                cancelled_by: None,
            };
            drop(beat);
            finish(rt, &run, guard, terminal, Some(&handle)).await?;
            return Ok(());
        }
    }
    let run_ctx = match approvals::checked_context(
        started.res,
        &started.ctx,
        &ids,
        started.scope.clone(),
        false,
        started.listed.as_ref(),
    )
    .await
    {
        Ok(run_ctx) => run_ctx,
        Err(error) => {
            // Nothing ran: the run ends here rather than waiting for the worker-lost sweep.
            drop(beat);
            let terminal = Terminal::error(RunStatus::Failed, error.code(), error.public_text());
            finish(rt, &run, guard, terminal, None).await?;
            return Err(error);
        }
    };
    let targets = run_ctx.action_targets().cloned().map(|mut checked| {
        checked.run = Some(Arc::clone(&handle));
        checked
    });
    let run_ctx = run_ctx
        .with_action_targets(targets)
        .with_run(Arc::clone(&handle))
        .with_upload_binding(crate::files::action_upload::UploadBinding::new(
            started.res,
            // A commit reads its check's file, which it holds under the check's target.
            match started.action.import_stage() {
                Some(crate::import::ImportStage::Commit) => started
                    .res
                    .action(crate::import::CHECK)
                    .map_or(started.action, AsRef::as_ref),
                _ => started.action,
            },
            crate::files::action_upload::run_key(&run.id),
        ));

    // Just before the body: the run must still be this attempt's. A reconciler that ended it
    // while the start checks waited already wrote its terminal row, notice and quota release.
    if !handle.still_owned().await? {
        drop(beat);
        tracing::info!(run = %run.id, "backroom: a run ended before its body started; this worker writes nothing more");
        return Ok(());
    }
    let timeout = Duration::from_secs(u64::try_from(run.timeout_seconds).unwrap_or(1));
    let commit = started.action.import_stage() == Some(crate::import::ImportStage::Commit);
    #[cfg(feature = "testing")]
    let timeout = crate::testing::import_caps()
        .filter(|_| commit)
        .map_or(timeout, |caps| timeout.min(caps.commit_time));
    handle.set_deadline(std::time::Instant::now() + timeout);
    // An import commit starts no chunk past the run's timeout, but a chunk started just before it
    // runs for up to its own time, then `after_import` under that hook's own bound: the body gets
    // both on top, so the timeout never cuts a chunk or the hook short.
    let timeout = match started.res.import_config() {
        Some(config) if commit => {
            timeout + crate::import::caps().chunk_time + config.after_import_timeout + Duration::from_secs(5)
        }
        _ => timeout,
    };
    let run_ctx = run_ctx.in_action(started.action.name());
    if crate::transitions::bound(started.res, started.action.name()).is_some() {
        handle.with_tally(|tally| tally.unfenced.extend(ids.iter().cloned()));
    }
    // A write's request paid for this run when it was queued: the body's own writes aren't charged
    // again. A read-only action's paid nothing.
    let body = AssertUnwindSafe(crate::guardrails::paid_scope(
        rt,
        &run_ctx,
        started.action.side_effect() != crate::action::SideEffect::ReadOnly,
        started.action.run_json(&run_ctx, ids, started.input),
    ))
    .catch_unwind();
    let mut outcome = tokio::time::timeout(timeout, body).await;
    // A staged artifact is stored before the run ends, with the
    // heartbeat still running, only while the run is still this attempt's; a failure fails the run.
    let mut artifact: Option<crate::files::StoredArtifact> = None;
    let mut artifact_failed: Option<BackroomError> = None;
    if let Ok(Ok(Ok(response))) = &mut outcome
        && handle.grant_refused().is_none()
        // Review (N, A m-2): a response the kernel refuses (it fails `bad_response` below) stores
        // nothing and charges nothing.
        && approvals::check_response(rt, started.action, response).is_ok()
        && let Some(staged) = response.artifact.take()
    {
        if !handle.still_owned().await? {
            drop(beat);
            tracing::info!(run = %run.id, "backroom: a run ended while its body ran; this worker writes nothing more");
            return Ok(());
        }
        let owner = crate::files::artifacts::Owner {
            kind: run.requested_by_kind,
            id: run.requested_by_id.clone(),
            impersonation_id: None,
            tenant: run.tenant.clone(),
        };
        match crate::files::artifacts::publish(
            rt,
            &started.ctx,
            started.res,
            started.action,
            &owner,
            staged,
            &crate::files::action_upload::run_key(&run.id),
            None,
        )
        .await
        {
            Ok(stored) => artifact = Some(stored),
            // Rows have committed: the commit keeps its status and says the file is missing.
            Err(error) if commit => {
                tracing::warn!(run = %run.id, error = %error, "backroom: an import's errors file couldn't be stored; the run keeps its status");
                crate::import::errors_file_unavailable(response);
            }
            Err(error) => {
                tracing::warn!(run = %run.id, error = %error, "backroom: a run's artifact couldn't be stored; the run fails");
                artifact_failed = Some(error);
            }
        }
    }
    // No late heartbeat writes after the terminal status.
    drop(beat);

    let terminal = match outcome {
        Ok(Ok(Err(BackroomError::RunLost))) => {
            tracing::info!(run = %run.id, "backroom: a worker lost its run; it writes nothing more");
            return Ok(());
        }
        // A grant a fence refused fails the run, whatever the body did after it (handled
        // the refusal, timed out or panicked).
        _ if let Some(problem) = handle.grant_refused() => {
            Terminal::error(RunStatus::Failed, problem.code(), problem.message())
        }
        Err(_) => Terminal::error(
            RunStatus::Failed,
            "timed_out",
            msg!("run.error.timed_out", count = run.timeout_seconds),
        ),
        Ok(Err(_)) => Terminal::error(RunStatus::Failed, "panicked", msg!("run.error.panicked")),
        Ok(Ok(Ok(response))) if let Some(end) = handle.import_end() => {
            let mut terminal = Terminal::error(end.status, &end.code, end.message);
            if end.keeps_result {
                let open = approvals::check_response(rt, started.action, &response).ok().flatten();
                terminal.result = Some(stored_result_with(&response, open.as_ref(), artifact));
            }
            terminal
        }
        Ok(Ok(Ok(_))) if let Some(error) = artifact_failed => Terminal::error(
            RunStatus::Failed,
            "artifact_unavailable",
            if matches!(error, BackroomError::RateLimited) {
                error.public_text()
            } else {
                msg!("error.artifact_unavailable")
            },
        ),
        Ok(Ok(Ok(response))) => match approvals::check_response(rt, started.action, &response) {
            Ok(open) => Terminal {
                status: RunStatus::Succeeded,
                result: Some(stored_result_with(&response, open.as_ref(), artifact)),
                error: None,
                cancelled_by: None,
            },
            // The body answered a response the kernel refuses (an author's bug, logged).
            Err(error) => Terminal::error(RunStatus::Failed, "bad_response", error.public_text()),
        },
        Ok(Ok(Err(BackroomError::Cancelled))) => Terminal::error(
            RunStatus::Cancelled,
            "cancelled",
            handle.stop_reason().unwrap_or_else(|| msg!("run.error.cancelled")),
        ),
        Ok(Ok(Err(error))) => Terminal::error(RunStatus::Failed, error.code(), error.public_text()),
    };
    let succeeded = terminal.status == RunStatus::Succeeded;
    if finish(rt, &run, guard, terminal, Some(&handle)).await? && succeeded {
        let unfenced = handle.with_tally(|tally| tally.unfenced.len());
        if unfenced > 0 {
            tracing::warn!(
                run = %run.id,
                action = %run.action_name,
                unfenced,
                "backroom: queued transition finished with targets outside a checked write. Use Chunk::run or Chunk::apply (One::run or One::apply for one target)"
            );
        }
    }
    Ok(())
}

/// A run's heartbeat task, aborted when dropped.
struct Beat(tokio::task::JoinHandle<()>);

impl Drop for Beat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Whether a start-check error is a refusal (`denied`) rather than a failure.
const fn is_refusal(error: &BackroomError) -> bool {
    matches!(
        error,
        BackroomError::Forbidden(_)
            | BackroomError::ForbiddenFields { .. }
            | BackroomError::NotFound
            | BackroomError::Validation { .. }
            | BackroomError::ValidationPaths(_)
            | BackroomError::Conflict(_)
            | BackroomError::RecordChanged
            | BackroomError::Unauthenticated
    )
}

/// A response as a run stores it ([`StoredResult`](crate::view::StoredResult)): `{ message, tone,
/// data, view?, download, visit, open }`, with the checked `open` link in full (each viewer gets
/// it filtered).
fn stored_result(response: &crate::action::ActionResponse, open: Option<&crate::link::ResolvedOpen>) -> String {
    stored_result_with(response, open, None)
}

/// [`stored_result`] naming the run's stored `artifact`.
fn stored_result_with(
    response: &crate::action::ActionResponse,
    open: Option<&crate::link::ResolvedOpen>,
    artifact: Option<crate::files::StoredArtifact>,
) -> String {
    let mut stored = response.stored();
    stored.open = open.and_then(|open| serde_json::to_value(open).ok());
    if artifact.is_some() {
        stored.artifact = artifact;
    }
    serde_json::to_string(&stored).unwrap_or_else(|_| "null".to_owned())
}
