//! Deciding an approval: approving, rejecting and expiring it, held deletes, and the checks of the
//! decider and the grant.

use super::*;

/// Human, writable, holding one of the approval's approver roles, and (unless allowed) not the
/// requester.
///
/// And, for a relation request, sees every frozen key now.
pub(super) async fn ensure_decider(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> BackroomResult<()> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    if !rt.tenant_of(ctx).sees(approval.tenant.as_deref()) {
        return Err(BackroomError::NotFound);
    }
    match decider_problem(rt, ctx, approval) {
        None => {}
        Some(DeciderProblem::OwnRequest) => {
            return Err(BackroomError::Forbidden(msg!("refusal.own_request")));
        }
        Some(DeciderProblem::NotOwner) => {
            return Err(BackroomError::Forbidden(msg!("refusal.confirm_owner")));
        }
        Some(DeciderProblem::NotSession) => {
            return Err(BackroomError::Forbidden(msg!("refusal.confirm_session")));
        }
        Some(_) => {
            return Err(BackroomError::Forbidden(msg!("refusal.human_approvers")));
        }
    }
    if !Box::pin(crate::relations::approval::may_decide(rt, ctx, approval)).await? {
        return Err(BackroomError::Forbidden(msg!("refusal.cant_decide")));
    }
    Ok(())
}

fn ensure_pending(approval: &Approval) -> BackroomResult<()> {
    match approval.status {
        ApprovalStatus::Pending => Ok(()),
        ApprovalStatus::Expired => Err(BackroomError::Gone(msg!("error.approval_expired"))),
        other => Err(BackroomError::Conflict(msg!(
            "error.approval_decided",
            status = other.to_string()
        ))),
    }
}

/// Re-authenticates the requester as they are *now* ([`crate::runs::reload_requester`]): a live
/// token of the stored kind and id, or the session user re-resolved through `actor_resolver`. The
/// read-only ceiling is `authorize_action`'s.
async fn reload_requester(rt: &PanelRuntime, approval: &Approval) -> BackroomResult<Actor> {
    let stored = crate::runs::StoredRequester {
        kind: approval.requested_by_kind,
        id: &approval.requested_by_id,
        token_id: approval.requested_token_id.as_deref(),
        tenant: approval.tenant.as_deref(),
    };
    crate::runs::reload_requester(rt, &stored).await
}

enum Executed {
    Done,
    /// Handed off to a run (a queued action).
    Queued,
    /// Refused before anything ran, and the approval ended `failed` with this message.
    Failed(String),
    Expired,
    /// Refused on re-verification: the message, the `can_run` columns it came from, and the
    /// records it refused (none for an action-level refusal).
    Denied(String, Vec<String>, Vec<String>),
    /// Denied because the action's approval requirement changed since the request.
    RequirementChanged,
    Stale,
    /// The action changed since the request, or the request no longer fits its limits or its
    /// import settings: it ended `stale`, and deciding it answers this.
    Outdated(crate::i18n::Text),
    /// It now needs a grant it wasn't given; it ended `stale (approval_required)`.
    ApprovalRequired,
    Raced(ApprovalStatus),
}

/// What a delete carries for the request it may wait as.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Held<'a> {
    /// Makes the request idempotent.
    pub(crate) key: Option<&'a str>,
    /// Why the requester asks.
    pub(crate) reason: Option<&'a str>,
}

/// Asks `ctx`'s delegated actor's owner to confirm deleting record `id` of `res`
/// (`row`, read under the delete's scope): a `@delete` confirmation request that freezes the
/// row's unprojected hash, keyed by `key` (a fresh key without one), replayed by the key ledger.
pub(crate) async fn request_delete(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    id: &str,
    row: Value,
    hard: bool,
    Held { key, reason }: Held<'_>,
) -> BackroomResult<ApprovalReceipt> {
    let owner = ctx
        .actor
        .on_behalf_of
        .clone()
        .ok_or_else(|| BackroomError::Internal("a delete confirmation without an owner".to_owned()))?;
    // It runs later as the agent's live token: refuse one without it now.
    live_requester(rt, ctx).await?;
    if let Some(key) = key
        && let Some(receipt) = replay_delete(ctx, res, id, hard, key).await?
    {
        return Ok(receipt);
    }
    let slug = res.slug();
    let action = crate::lifecycle::delete_request(hard);
    let request = ActionRequest {
        target_ids: vec![id.to_owned()],
        ..ActionRequest::default()
    };
    let request_hash = request_hash(slug, &request);
    let key = key.map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned);
    let pending = Pending {
        res,
        action,
        target_ids: request.target_ids,
        input: json!({}),
        rows: vec![row],
        approver_roles: Vec::new(),
        ttl_seconds: rt.confirmation_ttl_seconds(),
        confirm_by: Some(owner),
        key,
        request_hash,
        target_query: None,
        matched: None,
        rejected: Vec::new(),
        relation: None,
        versions: crate::contract::Versions::None,
        reason: reason.map(str::to_owned),
    };
    match Box::pin(request_approval(rt, ctx, pending)).await? {
        ActionOutcome::PendingApproval(receipt) => Ok(receipt),
        _ => Err(BackroomError::Conflict(KEY_REUSED.into())),
    }
}

/// The answer a held delete's retry key already holds: its request's receipt as it is
/// now (pending, executed or stale). Checked before the row is read, so a retry after the owner
/// confirmed replays instead of answering `404`.
pub(crate) async fn replay_delete(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    id: &str,
    hard: bool,
    key: &str,
) -> BackroomResult<Option<ApprovalReceipt>> {
    if key.is_empty() || key.chars().count() > 128 {
        return Err(BackroomError::invalid_field(
            "idempotency_key",
            "Must be 1–128 characters.",
        ));
    }
    let slug = res.slug();
    let action = crate::lifecycle::delete_request(hard);
    let request = ActionRequest {
        target_ids: vec![id.to_owned()],
        ..ActionRequest::default()
    };
    match replay(ctx, slug, action.name(), key, &request_hash(slug, &request)).await? {
        None => Ok(None),
        Some(ActionOutcome::PendingApproval(receipt)) => Ok(Some(receipt)),
        Some(_) => Err(BackroomError::Conflict(KEY_REUSED.into())),
    }
}

/// Confirms a `@delete` request: under the row lock it checks expiry and claims the
/// request, then in the same transaction re-reads the record as the requester now, compares its
/// unprojected hash (`stale`, `target_modified`, on any change), and deletes it once. The decision
/// commits with the write; the stored result is what the immediate delete answers.
async fn approve_delete(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: Approval,
    res: &dyn ErasedResource,
    reason: Option<String>,
) -> BackroomResult<ApprovalView> {
    let id = approval.id.as_str();
    let approver = ctx.actor.id.as_str();
    let surface = approval.surface.unwrap_or(Surface::System);
    let trace_id = approval.trace_id.clone().unwrap_or_else(|| ctx.trace_id.clone());
    let target = approval
        .target_ids
        .0
        .first()
        .cloned()
        .ok_or_else(|| BackroomError::Internal("a delete request without its record".to_owned()))?;
    let root = async || {
        let locked = lock_row(rt.id(), id).await?;
        let now = crate::clock::timestamp();
        if locked.status == ApprovalStatus::Expired {
            return Ok(Executed::Expired);
        }
        let claimed = Approval::query()
            .filter(
                Approval::id.eq(id)
                    & Approval::panel.eq(rt.id())
                    & Approval::status.eq(ApprovalStatus::Pending)
                    & Approval::expires_at.gt(now),
            )
            .update()
            .status(ApprovalStatus::Executing)
            .await?;
        if claimed == 0 {
            let current = find_any(id).await?.ok_or(BackroomError::NotFound)?;
            if current.status == ApprovalStatus::Pending && current.expires_at <= now {
                expire(rt, ctx, &approval).await?;
                return Ok(Executed::Expired);
            }
            if current.status == ApprovalStatus::Expired {
                return Ok(Executed::Expired);
            }
            return Ok(Executed::Raced(current.status));
        }
        // The request froze a move to trash or a hard delete; the delete now does what the
        // resource does today.
        let hard = res.store().soft_delete_column().is_none();
        let current = crate::contract::Contract::current(res, crate::lifecycle::delete_request(hard));
        let verdict = crate::contract::compare(approval.contract_json.as_deref(), &current);
        if let Some(code) = verdict.code() {
            let message = crate::contract::refusal(code);
            return outdated(rt, ctx, &approval, approver, (code, message), verdict.fields()).await;
        }
        let verified = async {
            let requester = reload_requester(rt, &approval).await?;
            let requester_ctx = rt.stored_context(requester, surface, trace_id.clone(), approval.locale.as_deref());
            let scope = authorize(res, &requester_ctx, Op::Delete).await?;
            BackroomResult::Ok((requester_ctx, scope))
        }
        .await;
        let (requester_ctx, scope) = match verified {
            Ok(verified) => verified,
            Err(error) if error.is_forbidden() => {
                return deny(rt, ctx, &approval, id, approver, error.to_string(), &[], Vec::new()).await;
            }
            Err(error) => return Err(error),
        };
        let etag = approval.target_etag.clone();
        let check = |before: &Value| {
            if target_hash(res, std::slice::from_ref(before)) == etag {
                Ok(())
            } else {
                Err(BackroomError::RecordChanged)
            }
        };
        let slug = approval.resource_slug.as_str();
        let deleted = enforce::delete_locked(
            rt,
            &requester_ctx,
            res,
            slug,
            &target,
            scope.clone(),
            scope,
            &enforce::DeleteCheck::Frozen(&check),
        )
        .await;
        // An error after the write (a hook, a tenancy check) is an `Err`: the transaction rolls
        // the write back.
        match deleted? {
            enforce::LockedDelete::Done(_) => {
                let result = json!({ "deleted": true });
                finish(
                    id,
                    ApprovalStatus::Executed,
                    ApprovalStatus::Executing,
                    Some(approver),
                    reason.as_deref(),
                    Some(&result),
                )
                .await?;
                audit_decision(rt, ctx, &approval, "approval.executed", Outcome::Ok, true, None).await?;
                crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Executed).await?;
                Ok(Executed::Done)
            }
            // The record changed, or left the requester's scope: nothing was written.
            enforce::LockedDelete::Refused(BackroomError::RecordChanged | BackroomError::NotFound) => {
                finish(
                    id,
                    ApprovalStatus::Stale,
                    ApprovalStatus::Executing,
                    Some(approver),
                    Some("target_modified"),
                    None,
                )
                .await?;
                audit_decision(rt, ctx, &approval, "approval.stale", Outcome::Error, true, None).await?;
                crate::notify::approval_stale(rt, &approval, "target_modified").await?;
                Ok(Executed::Stale)
            }
            enforce::LockedDelete::Refused(error) => Err(error),
        }
    };
    let languages = rt.languages();
    let language = languages.spelling(approval.locale.as_deref());
    let outcome = crate::i18n::in_language(
        language,
        transaction(res.store().db_connection(), async || root().await),
    )
    .await;
    match outcome? {
        Executed::Done => reply(rt, ctx, id).await,
        Executed::Expired => Err(BackroomError::Gone(msg!("error.approval_expired"))),
        Executed::Stale => Err(BackroomError::Conflict(
            "target_modified: the targets changed after the request; ask for a new approval.".into(),
        )),
        Executed::Denied(message, ..) => Err(BackroomError::Forbidden(message.into())),
        Executed::Outdated(message) => Err(BackroomError::Conflict(message)),
        Executed::Raced(status) => Err(BackroomError::Conflict(msg!(
            "error.approval_decided",
            status = status.to_string()
        ))),
        _ => Err(BackroomError::Internal(
            "an unexpected delete confirmation outcome".to_owned(),
        )),
    }
}

/// Ends the claimed `approval` `stale` with `code` (its `409` says `message`): the action changed
/// since the request (`fields` name what), or the request no longer fits its limits or its import
/// settings. Nothing ran.
async fn outdated(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: &Approval,
    approver: &str,
    (code, message): (&'static str, crate::i18n::Text),
    fields: &[String],
) -> BackroomResult<Executed> {
    tracing::info!(approval = %approval.id, code, ?fields, "backroom: an approval ended stale; nothing ran");
    let (stale, executing) = (ApprovalStatus::Stale, ApprovalStatus::Executing);
    finish(&approval.id, stale, executing, Some(approver), Some(code), None).await?;
    audit_decision(
        rt,
        ctx,
        approval,
        "approval.stale",
        Outcome::Error,
        true,
        Some(code.to_owned()),
    )
    .await?;
    crate::notify::approval_stale(rt, approval, code).await?;
    Ok(Executed::Outdated(message))
}

/// Ends the claimed `approval` `stale` with reason `approval_required`.
async fn stale_for_grant(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: &Approval,
    id: &str,
    approver: &str,
) -> BackroomResult<Executed> {
    finish(
        id,
        ApprovalStatus::Stale,
        ApprovalStatus::Executing,
        Some(approver),
        Some("approval_required"),
        None,
    )
    .await?;
    audit_decision(rt, ctx, approval, "approval.stale", Outcome::Error, true, None).await?;
    crate::notify::approval_stale(rt, approval, "approval_required").await?;
    Ok(Executed::ApprovalRequired)
}

/// Approves a pending approval as the requester's live identity, on the surface the request
/// arrived through (a request from an older release is decided as `System`): a direct action executes
/// inside the approve transaction; a queued one is handed off to a run whose job is
/// pushed after the commit.
///
/// `200` with the approval as the approver sees it (never a free-form result: a direct
/// approval's result shows only to its entitled requester); `403` (not an approver /
/// requester no longer authorized), `409` (decided already, or `target_modified`), `410`
/// (expired), `429 too_many_runs` (the requester's run quota is full; the approval stays
/// pending), or the action's own error (after which the approval is `failed`).
pub async fn approve(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    reason: Option<String>,
) -> BackroomResult<ApprovalView> {
    // Boxed, as `run_action`'s calls are (a sync queue nests the run inside this future).
    Box::pin(approve_boxed(rt, ctx, id, reason)).await
}

async fn approve_boxed(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    reason: Option<String>,
) -> BackroomResult<ApprovalView> {
    let approval = load_visible(rt, ctx, id).await?;
    ensure_decider(rt, ctx, &approval).await?;
    ensure_pending(&approval)?;
    let res = enforce::action_owner(rt, &approval.resource_slug)?.as_ref();
    // A confirmed CRUD delete, before any action lookup.
    if approval.action_name == crate::lifecycle::DELETE {
        return Box::pin(approve_delete(rt, ctx, approval, res, reason)).await;
    }
    let action = res
        .action(&approval.action_name)
        .ok_or(BackroomError::NotFound)?
        .as_ref();
    // The requester is reloaded under the claim, after any lock wait (as a relation
    // request's is).
    let requirement_changed = AtomicBool::new(false);
    // The request now needs a grant it wasn't given (it ends `stale`).
    let approval_required = AtomicBool::new(false);
    // An import whose settings changed since its check (it ends `stale`).
    let settings_changed = AtomicBool::new(false);
    // An import that now needs another approval than the one it asked for (it ends `stale`).
    let policy_outgrown = AtomicBool::new(false);
    let approver = ctx.actor.id.as_str();
    // What the approver's side speaks, before the requester's language takes over.
    let approver_language = laravel::lang::locale();
    let action_failed = AtomicBool::new(false);
    // The action ran but answered a response the kernel refuses (`failed (bad_response)`).
    let bad_response = AtomicBool::new(false);
    let surface = approval.surface.unwrap_or(Surface::System);
    let trace_id = approval.trace_id.clone().unwrap_or_else(|| ctx.trace_id.clone());
    let queued = action.queue().filter(|_| action.builtin().is_none());
    // An artifact the body staged, with the requester's context, stored after commit.
    let artifact: std::sync::Mutex<Option<(crate::files::StagedArtifact, AdminContext)>> = std::sync::Mutex::new(None);
    // --- A relation request runs inside the claim transaction, which is its root.
    let relation = crate::relations::approval::relation_of(&approval).is_some();
    // Its pivot must be ready before the claim (`503`; it stays pending). A
    // request whose relation changed since it was made is never run: it claims and ends stale,
    // whatever state the relation's tables are in now.
    if let Some(rel) = crate::relations::approval::relation_of(&approval)
        && !crate::relations::approval::outdated(rt, &approval)
    {
        Box::pin(crate::relations::builtin::ready(rt, res, rel)).await?;
    }

    // The claim, the in-transaction target checks, the run, the decision, and the audit rows commit
    // together. A mutating direct action runs on its targets' connection, which boot keeps on the
    // backroom tables' connection; a read-only one needs no atomic target check, and a queued one
    // inserts its run with the ledger and quota tables, so theirs run on the default connection
    // with the approval and audit tables (target reads use their own).
    let connection = if queued.is_some() || action.side_effect() == SideEffect::ReadOnly {
        Some(None)
    } else {
        action_connection(res)
    };
    let root = async || {
        // The row is locked before the clock is read, so a decision that waited on the
        // sweep (or past the deadline) can't win.
        let locked = lock_row(rt.id(), id).await?;
        let now = crate::clock::timestamp();
        if locked.status == ApprovalStatus::Expired {
            return Ok(Executed::Expired);
        }
        let claimed = Approval::query()
            .filter(
                Approval::id.eq(id)
                    & Approval::panel.eq(rt.id())
                    & Approval::status.eq(ApprovalStatus::Pending)
                    & Approval::expires_at.gt(now),
            )
            .update()
            .status(ApprovalStatus::Executing)
            .await?;
        if claimed == 0 {
            let current = find_any(id).await?.ok_or(BackroomError::NotFound)?;
            if current.status == ApprovalStatus::Pending && current.expires_at <= now {
                expire(rt, ctx, &approval).await?;
                return Ok(Executed::Expired);
            }
            // The sweep won: past the deadline is `410`, not a decision race.
            if current.status == ApprovalStatus::Expired {
                return Ok(Executed::Expired);
            }
            return Ok(Executed::Raced(current.status));
        }

        // What the action does is a property of the request, not of who decides it: compared
        // first, before anything that depends on the requester or the targets.
        let verdict = crate::contract::assess(
            res,
            action,
            approval.target_ids.len(),
            approval.requested_by_kind,
            approval.contract_json.as_deref(),
        );
        if let Some(code) = verdict.code() {
            let message = crate::contract::refusal(code);
            return outdated(rt, ctx, &approval, approver, (code, message), verdict.fields()).await;
        }

        // A run's chunks check each target against its hash frozen at the request: a
        // request made before this action ran in the background has none, so it can't be handed
        // off (fail closed).
        if queued.is_some()
            && action.target() != ActionTarget::Standalone
            && frozen_hashes(approval.target_hashes_json.as_deref(), &approval.target_ids).is_none()
        {
            let message = PRE_QUEUE.to_owned();
            let result = json!({ "error": { "code": "conflict", "message": message } });
            finish(
                id,
                ApprovalStatus::Failed,
                ApprovalStatus::Executing,
                Some(approver),
                Some(&message),
                Some(&result),
            )
            .await?;
            audit_decision(rt, ctx, &approval, "approval.executed", Outcome::Error, true, None).await?;
            crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Failed).await?;
            return Ok(Executed::Failed(message));
        }

        // --- An approved relation request, as its requester, under this claim.
        if relation {
            let executed = Box::pin(crate::relations::approval::execute(
                rt,
                ctx,
                &approver_language,
                res,
                action,
                &approval,
                surface,
                trace_id.clone(),
            ))
            .await;
            return match executed {
                Ok(crate::relations::approval::Executed::Refused) => {
                    let message = crate::relations::approval::CANNOT_RUN.to_owned();
                    deny(rt, ctx, &approval, id, approver, message, &[], Vec::new()).await
                }
                Ok(crate::relations::approval::Executed::RequirementChanged) => {
                    let message = msg!("refusal.approval_requirement_changed").to_string();
                    deny(rt, ctx, &approval, id, approver, message, &[], Vec::new()).await?;
                    Ok(Executed::RequirementChanged)
                }
                Ok(crate::relations::approval::Executed::ApprovalRequired) => {
                    stale_for_grant(rt, ctx, &approval, id, approver).await
                }
                Ok(crate::relations::approval::Executed::Stale) => {
                    let (stale, executing) = (ApprovalStatus::Stale, ApprovalStatus::Executing);
                    finish(id, stale, executing, Some(approver), Some("target_modified"), None).await?;
                    audit_decision(rt, ctx, &approval, "approval.stale", Outcome::Error, true, None).await?;
                    crate::notify::approval_stale(rt, &approval, "target_modified").await?;
                    Ok(Executed::Stale)
                }
                Ok(crate::relations::approval::Executed::Done(response)) => {
                    let (executed, executing) = (ApprovalStatus::Executed, ApprovalStatus::Executing);
                    let result = stored(&response, None);
                    finish(
                        id,
                        executed,
                        executing,
                        Some(approver),
                        reason.as_deref(),
                        Some(&result),
                    )
                    .await?;
                    audit_decision(rt, ctx, &approval, "approval.executed", Outcome::Ok, true, None).await?;
                    crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Executed).await?;
                    Ok(Executed::Done)
                }
                // The decider or the requester failed under the lock; the
                // claim rolls back and the approval stays pending.
                Ok(crate::relations::approval::Executed::Held(error)) => Err(*error),
                // A race runs the root again; anything else ends the request `failed`.
                Err(error) => {
                    if !matches!(error, BackroomError::RelationRace | BackroomError::Busy) {
                        action_failed.store(true, Ordering::Relaxed);
                    }
                    Err(error)
                }
            };
        }

        // Skipping per target: each target is checked on its own, and the rest still run.
        let skips = action.on_refusal() == OnRefusal::SkipAndReport && approval.target_query.is_none();
        // Boxed: these checks hold big futures, and a decision runs inside callers' own futures.
        let verified = Box::pin(async {
            let requester = reload_requester(rt, &approval).await?;
            let requester_ctx = rt.stored_context(requester, surface, trace_id.clone(), approval.locale.as_deref());
            let committing = action.import_stage() == Some(crate::import::ImportStage::Commit);
            // It was asked of these approver roles; a commit that now needs others ends stale.
            if committing
                && crate::import::policy_outgrown(res, &approval.input, Some(approval.approver_roles.0.as_slice()))?
            {
                policy_outgrown.store(true, Ordering::Relaxed);
                return Err(BackroomError::Conflict(crate::contract::refusal(
                    crate::contract::LIMITS,
                )));
            }
            // An import's settings are read for its requester (an agent's row limit is its own),
            // never for the approver.
            if committing && crate::import::stored_settings_changed(rt, res, &requester_ctx, &approval.input)? {
                settings_changed.store(true, Ordering::Relaxed);
                return Err(BackroomError::Conflict(msg!("import.settings_changed")));
            }
            // It runs only under the approval requirement it was granted under:
            // a confirmation only while no org approval is due.
            match grant_problem(action, &requester_ctx, &Grant::of(&approval)).await? {
                None => {}
                Some(GrantProblem::ApprovalRequired) => {
                    approval_required.store(true, Ordering::Relaxed);
                    return Err(BackroomError::Conflict(msg!("refusal.approval_required")));
                }
                Some(problem) => {
                    requirement_changed.store(true, Ordering::Relaxed);
                    return Err(BackroomError::Forbidden(problem.message()));
                }
            }
            // Only the lifecycle built-ins act on trashed records.
            let requester_ctx = match action.builtin() {
                Some(builtin) if builtin.op.is_trashed() => requester_ctx.with_trashed(Trashed::Only),
                _ => requester_ctx,
            };
            let action_scope = authorize_action(res, action, &requester_ctx).await?;
            // A secret can't reach its requester through an approval.
            if action.reveals() {
                return Err(BackroomError::Forbidden(msg!("refusal.reveal")));
            }
            // The frozen input under the current conditions, before any provider.
            crate::action_when::still_shown(&requester_ctx, action, &approval.input)?;
            // Computed options, recomputed as the requester.
            still_offered(action, &requester_ctx, &approval.input).await?;
            // Its input files are still bound to it.
            let held = crate::files::action_upload::approval_key(&approval.id);
            if !crate::files::action_upload::still_bound(rt, res, action, &approval.input, &held).await? {
                return Err(BackroomError::Forbidden(msg!("refusal.input_gone")));
            }
            let (rows, keys, rejected) = match &approval.target_query {
                Some(stored) => {
                    verify_matching(rt, res, action, &requester_ctx, &approval, stored, action_scope.clone()).await?;
                    // The run's start checks select the targets again, as skips.
                    (Vec::new(), approval.target_ids.0.clone(), Vec::new())
                }
                None if skips => reverify_each(res, action, &requester_ctx, &approval, action_scope.clone()).await?,
                None => (
                    load_targets(res, &requester_ctx, &approval.target_ids, action_scope.clone(), true).await?,
                    approval.target_ids.0.clone(),
                    Vec::new(),
                ),
            };
            BackroomResult::Ok((requester_ctx, rows, keys, rejected, action_scope))
        })
        .await;
        let (requester_ctx, rows, mut keys, decided_rejected, action_scope) = match verified {
            Ok(verified) => verified,
            Err(_) if approval_required.load(Ordering::Relaxed) => {
                return stale_for_grant(rt, ctx, &approval, id, approver).await;
            }
            Err(_) if policy_outgrown.load(Ordering::Relaxed) => {
                let code = crate::contract::LIMITS;
                return outdated(
                    rt,
                    ctx,
                    &approval,
                    approver,
                    (code, crate::contract::refusal(code)),
                    &[],
                )
                .await;
            }
            Err(_) if settings_changed.load(Ordering::Relaxed) => {
                let stale = ("stale", msg!("import.settings_changed"));
                return outdated(rt, ctx, &approval, approver, stale, &[]).await;
            }
            Err(error) if error.is_forbidden() => {
                let denied = deny(rt, ctx, &approval, id, approver, error.to_string(), &[], Vec::new()).await?;
                if requirement_changed.load(Ordering::Relaxed) {
                    return Ok(Executed::RequirementChanged);
                }
                return Ok(denied);
            }
            Err(BackroomError::NotFound) => {
                return deny(
                    rt,
                    ctx,
                    &approval,
                    id,
                    approver,
                    "A target is no longer in the requester's scope.".into(),
                    &[],
                    Vec::new(),
                )
                .await;
            }
            Err(error) => return Err(error),
        };

        // Per target, the rejections so far: those frozen at the request, then those found now.
        let mut rejected = Vec::new();
        if skips {
            rejected = frozen_rejections(&approval);
            rejected.extend(decided_rejected);
            if keys.is_empty() {
                return deny(
                    rt,
                    ctx,
                    &approval,
                    id,
                    approver,
                    msg!("refusal.nothing_left").to_string(),
                    &[],
                    Vec::new(),
                )
                .await;
            }
        }
        let target_ids = &keys;

        // All matching: freshness is per target, as skips (`verify_matching`, then the run);
        // skipping one by one, each changed target was skipped above.
        if approval.target_query.is_none() && !skips && target_hash(res, &rows) != approval.target_etag {
            finish(
                id,
                ApprovalStatus::Stale,
                ApprovalStatus::Executing,
                Some(approver),
                Some("target_modified"),
                None,
            )
            .await?;
            audit_decision(rt, ctx, &approval, "approval.stale", Outcome::Error, true, None).await?;
            crate::notify::approval_stale(rt, &approval, "target_modified").await?;
            return Ok(Executed::Stale);
        }

        // One `can_run` pass: the message, the stored records and who may see them all come from it.
        let refusing = if approval.target_query.is_none() && !skips {
            refused(res, action, &requester_ctx, &rows)
        } else {
            Vec::new()
        };
        if let Some(message) = refusal_message(action, &refusing) {
            let refused = refusing.into_iter().map(|(id, _)| id).collect();
            return deny(
                rt,
                ctx,
                &approval,
                id,
                approver,
                message,
                action.can_run_columns(),
                refused,
            )
            .await;
        }

        if let Some(spec) = queued {
            let approved = crate::runs::Approved {
                approval: &approval,
                approver: &ctx.actor,
                at: now,
            };
            // Before `hand_off` registers the dispatch, so a failed push can't stop the
            // hook's callback (callbacks stop at the first failure).
            crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Approved).await?;
            let run_id = crate::runs::hand_off(
                rt,
                &requester_ctx,
                res,
                action,
                spec,
                approved,
                skips.then(|| (keys.clone(), rejected.clone())),
            )
            .await?;
            // The run holds the input files now.
            crate::files::action_upload::rebind(
                rt.id(),
                &crate::files::action_upload::approval_key(id),
                &crate::files::action_upload::run_key(&run_id),
            )
            .await?;
            let updated = Approval::query()
                .filter(
                    Approval::id.eq(id) & Approval::panel.eq(rt.id()) & Approval::status.eq(ApprovalStatus::Executing),
                )
                .update()
                .status(ApprovalStatus::Approved)
                .decided_at(now)
                .decision_reason(reason.clone())
                .approved_by_id(approver.to_owned())
                .run_id(Some(run_id.clone()))
                .result(None::<Value>)
                .await?;
            if updated == 0 {
                return Err(BackroomError::Conflict(msg!("error.decided_concurrently")));
            }
            // Counts only: the run's own rows carry what it did.
            let entry = AuditEntry::new("approval.approved", Outcome::Ok)
                .resource(approval.resource_slug.clone())
                .action(approval.action_name.clone())
                .record(approval.id.clone())
                .requested_by(approval.requested_by_id.clone(), approval.requested_by_kind)
                .on_behalf_of(approval.on_behalf_of.clone())
                .approved_by(ctx.actor.id.clone())
                .after(json!({ "run_id": run_id, "target_count": keys.len() }));
            audit::record(ctx, entry).await?;
            return Ok(Executed::Queued);
        }

        let (response, open) = if let Some(builtin) = action.builtin() {
            let scope = target_scope(res, &requester_ctx, action_scope).await?;
            let provenance = crate::lifecycle::Provenance {
                approval: &approval,
                approver: ctx,
            };
            let applied = crate::lifecycle::apply(
                rt,
                &requester_ctx,
                res,
                builtin,
                crate::lifecycle::Checked {
                    target_ids,
                    rows: &rows,
                    scope,
                },
                Some(provenance),
            )
            .await
            .inspect_err(|_| action_failed.store(true, Ordering::Relaxed))?;
            (applied.0, None)
        } else {
            let run_ctx = checked_context(res, &requester_ctx, target_ids, action_scope, true, None)
                .await?
                .with_call_key(call_key(
                    rt,
                    &requester_ctx,
                    &approval.resource_slug,
                    &approval.action_name,
                    &approval.idempotency_key,
                ))
                .with_upload_binding(crate::files::action_upload::UploadBinding::new(
                    res,
                    action,
                    crate::files::action_upload::approval_key(id),
                ));
            let snapshot = crate::tenancy::Snapshot::take(rt, &requester_ctx, res, target_ids).await?;
            let mut run_ctx = run_ctx.in_action(action.name());
            let miss = Box::pin(crate::transitions::prepare(
                rt,
                res,
                action,
                &mut run_ctx,
                &mut keys,
                &mut rejected,
            ))
            .await
            .inspect_err(|_| action_failed.store(true, Ordering::Relaxed))?;
            let response = match miss {
                Some(response) => response,
                // A write's request paid when it was made: the approved body's writes aren't
                // charged. A read-only action's paid nothing.
                None => crate::guardrails::paid_scope(
                    rt,
                    &requester_ctx,
                    action.side_effect() != crate::action::SideEffect::ReadOnly,
                    action.run_json(&run_ctx, keys.clone(), approval.input.clone()),
                )
                .await
                .inspect_err(|_| action_failed.store(true, Ordering::Relaxed))?,
            };
            snapshot
                .verify(rt, &requester_ctx, res)
                .await
                .inspect_err(|_| action_failed.store(true, Ordering::Relaxed))?;
            let open = check_response(rt, action, &response).inspect_err(|_| {
                action_failed.store(true, Ordering::Relaxed);
                bad_response.store(true, Ordering::Relaxed);
            })?;
            (response, open)
        };
        let mut response = response;
        // Only the kernel reports per-target outcomes, and only for an action that skips.
        response.outcomes = skips.then(|| TargetOutcomes::new(keys.len() as u64, rejected));
        let mut result = stored(&response, open.as_ref());
        // The staged artifact is named in the result now and stored after the commit.
        if let Some(staged) = response.artifact.take() {
            result["artifact"] = json!(crate::files::StoredArtifact {
                id: staged.id().to_owned(),
                kind: "approval".to_owned(),
                name: staged.name().to_owned(),
            });
            if let Ok(mut slot) = artifact.lock() {
                *slot = Some((staged, requester_ctx.clone()));
            }
        }
        finish(
            id,
            ApprovalStatus::Executed,
            ApprovalStatus::Executing,
            Some(approver),
            reason.as_deref(),
            Some(&result),
        )
        .await?;
        audit_decision(rt, ctx, &approval, "approval.executed", Outcome::Ok, true, None).await?;
        crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Executed).await?;
        Ok(Executed::Done)
    };
    let languages = rt.languages();
    let language = languages.spelling(approval.locale.as_deref());
    // One retry loop per root (`retry_root!`); without a relation it runs once, as before.
    let outcome = crate::security::enforce::retry_root!(
        None::<&str>,
        relation,
        crate::i18n::in_language(language, transaction(connection, async || root().await)).await
    );

    if matches!(outcome, Ok(Executed::Done))
        && let Some((staged, requester_ctx)) = artifact.lock().ok().and_then(|mut slot| slot.take())
    {
        let owner = crate::files::artifacts::Owner {
            kind: approval.requested_by_kind,
            id: approval.requested_by_id.clone(),
            impersonation_id: None,
            tenant: approval.tenant.clone(),
        };
        crate::i18n::in_language(
            language,
            crate::files::artifacts::publish_logged(
                rt,
                &requester_ctx,
                res,
                action,
                &owner,
                staged,
                &crate::files::action_upload::approval_key(id),
                None,
            ),
        )
        .await;
    }
    match outcome {
        Ok(Executed::Done | Executed::Queued) => reply(rt, ctx, id).await,
        // The run and the decision committed; only the push failed (on `sync`, the inline job's
        // own error): the reconciler pushes again, and the run's status is the job's to write.
        Err(BackroomError::AfterCommit(message)) if queued.is_some() => {
            tracing::error!(approval = id, error = %message, "backroom: an approved run's push failed after commit; the reconciler will push it again");
            reply(rt, ctx, id).await
        }
        Err(BackroomError::TooManyRuns) if queued.is_some() => {
            let entry = AuditEntry::new("approval.approved", Outcome::Denied)
                .resource(approval.resource_slug.clone())
                .action(approval.action_name.clone())
                .record(approval.id.clone())
                .requested_by(approval.requested_by_id.clone(), approval.requested_by_kind)
                .on_behalf_of(approval.on_behalf_of.clone())
                .approved_by(ctx.actor.id.clone())
                .after(json!({ "code": "too_many_runs", "target_count": approval.target_ids.len() }));
            audit::record_denied(ctx, entry).await;
            Err(BackroomError::TooManyRuns)
        }
        Ok(Executed::Expired) => Err(BackroomError::Gone(msg!("error.approval_expired"))),
        // The keyed reason survives (it names nothing about the records).
        Ok(Executed::RequirementChanged) => Err(BackroomError::Forbidden(msg!("refusal.approval_requirement_changed"))),
        // --- One generic reason for a relation request that can no longer run.
        Ok(Executed::Denied(message, ..)) if relation => Err(BackroomError::Forbidden(message.into())),
        Ok(Executed::Failed(message)) => Err(BackroomError::Conflict(message.into())),
        Ok(Executed::Denied(message, columns, refused)) => {
            // The details, from the one `can_run` pass that refused: when they name records, only
            // for an approver who reads the key and sees all of them (as a later read decides).
            let detailed = sees_refusal_from(rt, &ctx.actor, &approval, &columns)
                && match rt.resource(&approval.resource_slug) {
                    Some(res) => all_visible(res.as_ref(), ctx, &refused).await,
                    None => false,
                };
            Err(BackroomError::Forbidden(if detailed {
                message.into()
            } else {
                generic_refusal(refused.len())
            }))
        }
        Ok(Executed::Stale) => Err(BackroomError::Conflict(
            "target_modified: the targets changed after the request; ask for a new approval.".into(),
        )),
        Ok(Executed::Outdated(message)) => Err(BackroomError::Conflict(message)),
        Ok(Executed::ApprovalRequired) => Err(BackroomError::Conflict(msg!("refusal.approval_required"))),
        Ok(Executed::Raced(status)) => Err(BackroomError::Conflict(msg!(
            "error.approval_decided",
            status = status.to_string()
        ))),
        Err(error) => {
            // A claim that outlived the rolled-back work (it committed apart from the run) is
            // never left `executing`: the approval ends `failed` with a failed-run audit row.
            let stuck = matches!(find_any(id).await, Ok(Some(current)) if current.status == ApprovalStatus::Executing);
            if !action_failed.load(Ordering::Relaxed) && !stuck {
                return Err(error);
            }
            let from = if stuck {
                ApprovalStatus::Executing
            } else {
                ApprovalStatus::Pending
            };
            let message = error.public_message();
            // The app's hook hears of it in the requester's language, as of every other end.
            let recording = transaction(Some(None), async || {
                let code = if bad_response.load(Ordering::Relaxed) {
                    "bad_response"
                } else {
                    error.code()
                };
                let result = json!({ "error": { "code": code, "message": message } });
                let updated = finish(
                    id,
                    ApprovalStatus::Failed,
                    from,
                    Some(approver),
                    Some(&message),
                    Some(&result),
                )
                .await?;
                if updated == 0 {
                    return Ok(());
                }
                audit_decision(rt, ctx, &approval, "approval.executed", Outcome::Error, true, None).await?;
                crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Failed).await
            });
            if let Err(record_error) = crate::i18n::in_language(language, recording).await {
                tracing::error!(error = %record_error, approval = id, "backroom: failed to mark an approval as failed");
            }
            Err(masked(error))
        }
    }
}

/// Ends `approval` refused with `message`, storing the `can_run` columns and the refused records it
/// came from (so a later view shows the details only to viewers who may see them all).
#[expect(clippy::too_many_arguments, reason = "the refusal's parts, each stored apart")]
async fn deny(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: &Approval,
    id: &str,
    approver: &str,
    message: String,
    can_run_columns: &[&str],
    refused: Vec<String>,
) -> BackroomResult<Executed> {
    let columns: Vec<String> = can_run_columns.iter().map(|column| (*column).to_owned()).collect();
    let mut result = json!({ "refusal_columns": columns, "refused_ids": refused });
    // A stable code for the refusals every viewer may read, whatever the catalog says.
    if msg!("refusal.approval_requirement_changed") == message {
        result["reason_code"] = json!(REQUIREMENT_CHANGED);
    }
    finish(
        id,
        ApprovalStatus::Rejected,
        ApprovalStatus::Executing,
        Some(approver),
        Some(&message),
        Some(&result),
    )
    .await?;
    audit_decision(rt, ctx, approval, "approval.denied", Outcome::Denied, true, None).await?;
    crate::notify::approval_decided(rt, approval, crate::notify::ApprovalEventKind::Denied).await?;
    Ok(Executed::Denied(message, columns, refused))
}

/// An all-matching approval's re-verification at approve, as the requester now: the
/// action still runs on all matching records, the frozen query still passes the list's validation
/// (`403` for a refusal or a query that no longer validates), and some frozen key is still a member
/// of it, unchanged since the request and not refused by `can_run` (membership first, then the
/// per-target hash), read in chunks of 200 under row locks. Targets that fail are the run's skips;
/// only a request with none left is refused.
async fn verify_matching(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    requester: &AdminContext,
    approval: &Approval,
    stored: &str,
    action_scope: Option<FilterExpr>,
) -> BackroomResult<()> {
    if action.max_targets() <= MAX_TARGETS || action.queue().is_none() || action.target() != ActionTarget::Records {
        return Err(BackroomError::Forbidden(msg!("refusal.request_again")));
    }
    let query: TargetQuery = serde_json::from_str(stored)
        .map_err(|_| BackroomError::Forbidden("The request's query is unreadable.".into()))?;
    // Relation terms the requester lost make the query match nothing (every key skipped).
    let listed = crate::relations::seam::frozen_list_query(rt, res, requester, &query)
        .await
        .map_err(|error| match error {
            error if error.is_forbidden() => error,
            error => BackroomError::Forbidden(
                format!("The request's query is no longer valid: {}", error.public_message()).into(),
            ),
        })?;
    let hashes: std::collections::BTreeMap<String, String> = approval
        .target_hashes_json
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let rows = select_members(res, requester, &approval.target_ids, &listed, action_scope, true).await?;
    let runnable = approval.target_ids.iter().zip(&rows).any(|(id, row)| {
        row.as_ref().is_some_and(|row| {
            hashes.get(id).map(String::as_str) == Some(target_hash(res, std::slice::from_ref(row)).as_str())
                && refusal(res, action, requester, row).is_none()
        })
    });
    if runnable {
        Ok(())
    } else {
        Err(BackroomError::Forbidden(msg!("refusal.nothing_left")))
    }
}

/// The rejections frozen at the request (`diff_preview.rejected`) of a skipping action.
fn frozen_rejections(approval: &Approval) -> Vec<SkippedTarget> {
    approval
        .diff_preview
        .as_ref()
        .and_then(|preview| preview.get("rejected"))
        .and_then(|rejected| serde_json::from_value(rejected.clone()).ok())
        .unwrap_or_default()
}

/// A skipping action's targets at approve, as the requester now, each on its own under row
/// locks: one that left the scope, that `can_run` refuses or that changed since the request is
/// rejected; the rest run. Returns the runnable rows and keys, and the rejections. A request whose
/// per-target hashes are lost reads every target as changed (fail closed).
async fn reverify_each(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    requester: &AdminContext,
    approval: &Approval,
    action_scope: Option<FilterExpr>,
) -> BackroomResult<(Vec<Value>, Vec<String>, Vec<SkippedTarget>)> {
    let ids = &approval.target_ids.0;
    let hashes = crate::runs::TargetHashes::approved(
        frozen_hashes(approval.target_hashes_json.as_deref(), ids).unwrap_or_default(),
    );
    let scope = target_scope(res, requester, action_scope).await?;
    // Locked: a target that passes here can't change before the body runs on it.
    let found = res.store().get_many(requester, ids, scope, true).await?;
    #[cfg(feature = "testing")]
    crate::testing::target_read_point().await;
    let (mut rows, mut keys, mut rejected) = (Vec::new(), Vec::new(), Vec::new());
    for (id, row) in ids.iter().zip(found) {
        match crate::runs::skip_of(
            res,
            action,
            requester,
            Some(&hashes),
            id,
            row.as_ref(),
            checks::OUT_OF_SCOPE,
        ) {
            Some(skip) => rejected.push(skip),
            None => {
                keys.push(id.clone());
                rows.extend(row);
            }
        }
    }
    Ok((rows, keys, rejected))
}

/// Rejects a pending approval.
pub async fn reject(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    reason: Option<String>,
) -> BackroomResult<ApprovalView> {
    let approval = load_visible(rt, ctx, id).await?;
    ensure_decider(rt, ctx, &approval).await?;
    ensure_pending(&approval)?;
    let reason = reason.map(|reason| reason.chars().take(2000).collect::<String>());
    let rejected = transaction(Some(None), async || {
        if !end_pending(rt, ctx, id, ApprovalStatus::Rejected, reason.as_deref()).await? {
            return Ok(false);
        }
        // --- A relation request's decider still sees every frozen key,
        // checked under the lock (a refusal rolls the rejection back; the approval stays pending).
        Box::pin(crate::relations::approval::decision_locked(rt, ctx, &approval)).await?;
        audit_decision(
            rt,
            ctx,
            &approval,
            "approval.rejected",
            Outcome::Ok,
            false,
            reason.clone(),
        )
        .await?;
        crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Rejected).await?;
        Ok(true)
    })
    .await?;
    if !rejected {
        return Err(BackroomError::Gone(msg!("error.approval_expired")));
    }
    get_fresh(rt, ctx, id).await
}

/// Takes pending request `id` back, so nobody can approve it: its requester, or the person a
/// delegated requester acts for (for a request that waits for an approver; one that waits for that
/// person they decline). It costs nothing against the caller's guardrails.
///
/// # Errors
///
/// `404` for a request the caller may not see, `403` for one they may not take back (read-only
/// callers and anyone viewing as someone else included), `409` once it was decided, `410` past its
/// deadline.
pub async fn withdraw(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<ApprovalView> {
    let approval = load_visible(rt, ctx, id).await?;
    let allowed = match withdraw_problem(ctx, &approval) {
        Some(refusal) => Err(BackroomError::Forbidden(refusal)),
        // Free, but still a write: a token revoked or tripped since this call began can't make it.
        None => crate::guardrails::write_authority(rt, ctx).await,
    };
    if let Err(error) = allowed {
        if error.is_forbidden() {
            let denied = AuditEntry::new("approval.withdrawn", Outcome::Denied)
                .resource(approval.resource_slug.clone())
                .action(approval.action_name.clone())
                .record(approval.id.clone());
            audit::record_denied(ctx, denied).await;
        }
        return Err(error);
    }
    ensure_pending(&approval)?;
    let withdrawn = transaction(Some(None), async || {
        if !end_pending(rt, ctx, id, ApprovalStatus::Withdrawn, None).await? {
            return Ok(false);
        }
        audit_decision(rt, ctx, &approval, "approval.withdrawn", Outcome::Ok, false, None).await?;
        crate::notify::approval_decided(rt, &approval, crate::notify::ApprovalEventKind::Withdrawn).await?;
        Ok(true)
    })
    .await?;
    if !withdrawn {
        return Err(BackroomError::Gone(msg!("error.approval_expired")));
    }
    get_fresh(rt, ctx, id).await
}

/// Ends pending request `id` as `status` in the caller's transaction, under its row lock. `false`
/// when its deadline passed first: it is expired then, which the caller commits before it answers.
///
/// # Errors
///
/// `409` when it was decided meanwhile, `404` when it is gone, or the database's error.
async fn end_pending(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    status: ApprovalStatus,
    reason: Option<&str>,
) -> BackroomResult<bool> {
    // Lock, then read the clock: a request past its deadline (or one that waited on the sweep)
    // answers `410`.
    let locked = lock_row(rt.id(), id).await?;
    let now = crate::clock::timestamp();
    match locked.status {
        ApprovalStatus::Expired => return Ok(false),
        ApprovalStatus::Pending if locked.expires_at <= now => {
            expire(rt, ctx, &locked).await?;
            return Ok(false);
        }
        ApprovalStatus::Pending => {}
        _ => return Err(BackroomError::Conflict(msg!("error.decided_concurrently"))),
    }
    if finish(id, status, ApprovalStatus::Pending, None, reason, None).await? > 0 {
        return Ok(true);
    }
    // The sweep won: `410`, not a decision race.
    if find_any(id)
        .await?
        .is_some_and(|current| current.status == ApprovalStatus::Expired)
    {
        return Ok(false);
    }
    Err(BackroomError::Conflict(msg!("error.decided_concurrently")))
}

/// Approval `id` of panel `panel`, locked for this transaction (`404` when it is gone).
///
/// SQLite has no row locks: a write that matches nothing takes the writer lock first (as
/// `relations::sql::lock_key` does), so the clock read after it can't predate a sweep that
/// commits meanwhile.
async fn lock_row(panel: &str, id: &str) -> BackroomResult<Approval> {
    if crate::relations::plan::driver(None)? == laravel::db::Driver::Sqlite {
        laravel::db::table(TABLE)
            .filter(laravel::db::raw!("0"))
            .update(laravel::db::Values::new().set("id", laravel::db::col("id")))
            .await?;
    }
    Approval::query()
        .filter(Approval::id.eq(id) & Approval::panel.eq(panel))
        .lock_for_update()
        .first()
        .await?
        .ok_or(BackroomError::NotFound)
}

/// Whether `action`'s approval requirement for `ctx` now differs from the one a request
/// was granted under (`stored`): both compared as sorted, de-duplicated role sets. No requirement
/// any more is no change: the action may run without one.
pub(crate) fn requirement_changed_for(action: &dyn ErasedAction, ctx: &AdminContext, stored: &[String]) -> bool {
    match approval_for(action, ctx) {
        ApprovalPolicy::None => false,
        ApprovalPolicy::Required { approver_roles, .. } => {
            let set = |roles: &[String]| roles.iter().cloned().collect::<std::collections::BTreeSet<String>>();
            set(&approver_roles) != set(stored)
        }
    }
}

/// What a deferred request was granted under.
#[derive(Clone, Debug)]
pub(crate) enum Grant {
    /// Nothing: a run queued directly.
    None,
    /// An org approval under these frozen approver roles (`None`: they were lost).
    Approval(Option<Vec<String>>),
    /// Its owner's confirmation.
    Confirmation,
}

impl Grant {
    /// The grant an approval row records.
    pub(crate) fn of(approval: &Approval) -> Self {
        Self::pending(approval.confirm_by_id.as_deref(), approval.approver_roles.0.clone())
    }

    pub(crate) fn pending(owner: Option<&str>, roles: Vec<String>) -> Self {
        if owner.is_some() {
            Self::Confirmation
        } else {
            Self::Approval(Some(roles))
        }
    }
}

/// Why a grant no longer covers a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GrantProblem {
    /// A run queued directly now needs approval.
    NowNeedsApproval,
    /// The approver roles differ from the granted ones.
    RequirementChanged,
    /// It now needs an org approval or a confirmation it wasn't granted.
    ApprovalRequired,
}

impl GrantProblem {
    /// Its code, as a run's error code.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::NowNeedsApproval => "now_needs_approval",
            Self::RequirementChanged => "approval_requirement_changed",
            Self::ApprovalRequired => "approval_required",
        }
    }

    /// The refusal it answers.
    pub(crate) fn message(self) -> crate::i18n::Text {
        match self {
            Self::NowNeedsApproval => msg!("refusal.now_needs_approval"),
            Self::RequirementChanged => msg!("refusal.approval_requirement_changed"),
            Self::ApprovalRequired => msg!("refusal.approval_required"),
        }
    }
}

/// Whether `grant` still covers `action` for `ctx`'s actor, with the deferral computed
/// again (the owner's live policy included): an org requirement a confirmation or nothing was
/// granted for, a confirmation nothing was granted for, or (for an org grant) changed roles.
pub(crate) async fn grant_problem(
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    grant: &Grant,
) -> BackroomResult<Option<GrantProblem>> {
    if ctx.has_owner_ceiling() {
        Box::pin(ctx.owner_context()).await?;
    }
    let policy = approval_for(action, ctx);
    let required = matches!(policy, ApprovalPolicy::Required { .. });
    Ok(match grant {
        Grant::None if required => Some(GrantProblem::NowNeedsApproval),
        Grant::None => {
            confirmation_owner(&policy, &ctx.actor, action.side_effect()).map(|_| GrantProblem::ApprovalRequired)
        }
        Grant::Confirmation => required.then_some(GrantProblem::ApprovalRequired),
        Grant::Approval(Some(roles)) => {
            requirement_changed_for(action, ctx, roles).then_some(GrantProblem::RequirementChanged)
        }
        Grant::Approval(None) => required.then_some(GrantProblem::RequirementChanged),
    })
}

/// Whether `approval` was refused because its approval requirement changed.
pub(super) fn is_requirement_changed(approval: &Approval) -> bool {
    approval
        .result
        .as_ref()
        .is_some_and(|result| result["reason_code"] == REQUIREMENT_CHANGED)
}

/// The stored `reason_code` of a refusal because the approval requirement changed.
const REQUIREMENT_CHANGED: &str = "approval_requirement_changed";

/// Moves `id` from `from` to `status`, stamping `decided_at`. Returns the rows changed.
async fn finish(
    id: &str,
    status: ApprovalStatus,
    from: ApprovalStatus,
    approved_by: Option<&str>,
    reason: Option<&str>,
    result: Option<&Value>,
) -> BackroomResult<u64> {
    let mut update = Approval::query()
        .filter(Approval::id.eq(id) & Approval::status.eq(from))
        .update()
        .status(status)
        .decided_at(crate::clock::timestamp())
        .decision_reason(reason.map(str::to_owned))
        .result(result.cloned());
    if let Some(approved_by) = approved_by {
        update = update.approved_by_id(approved_by.to_owned());
    }
    let changed = update.await?;
    // Every terminal decision lets go of the request's input files, in its own
    // transaction, only when it moved the row (so the expiry sweep never releases an approval an
    // approver has claimed). `Approved` hands them to its run instead.
    if changed > 0 && status != ApprovalStatus::Approved && status != ApprovalStatus::Executing {
        crate::files::action_upload::release_bound(&crate::files::action_upload::approval_key(id)).await?;
    }
    Ok(changed)
}

async fn audit_decision(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: &Approval,
    event: &str,
    outcome: Outcome,
    approved: bool,
    reason: Option<String>,
) -> BackroomResult<()> {
    // The decision is written by the decider; the owner comes from the request.
    let mut entry = AuditEntry::new(event, outcome)
        .resource(approval.resource_slug.clone())
        .action(approval.action_name.clone())
        .record(approval.id.clone())
        .requested_by(approval.requested_by_id.clone(), approval.requested_by_kind)
        .on_behalf_of(approval.on_behalf_of.clone());
    if approval.target_query.is_some() {
        // All matching: counts only, no ids.
        entry = entry.before(json!({ "target_count": approval.target_ids.len(), "has_query": true }));
    } else {
        let title = match (approval.target_ids.0.as_slice(), rt.resource(&approval.resource_slug)) {
            ([_], Some(res)) => approval
                .diff_preview
                .as_ref()
                .and_then(|preview| preview.get("targets")?.get(0))
                .and_then(|target| audit::safe_title(rt, res.as_ref(), target)),
            _ => None,
        };
        entry = entry
            .single_target(&approval.target_ids.0)
            .title(title)
            .before(json!({ "target_ids": approval.target_ids }));
    }
    if approved {
        entry = entry.approved_by(ctx.actor.id.clone());
    }
    if let Some(reason) = reason {
        entry = entry.after(json!({ "reason": reason }));
    }
    audit::record(ctx, entry).await
}

/// Marks a pending `approval` expired, writing its `approval.expired` row (outcome `expired`)
/// for `ctx`'s actor only when this call changed the row: whoever gets there first (the
/// pruner, an approve, or a reject) records the expiry, once. Run it inside a transaction.
async fn expire(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> BackroomResult<bool> {
    let changed = finish(
        &approval.id,
        ApprovalStatus::Expired,
        ApprovalStatus::Pending,
        None,
        None,
        None,
    )
    .await?
        > 0;
    if changed {
        audit_decision(rt, ctx, approval, "approval.expired", Outcome::Expired, false, None).await?;
        crate::notify::approval_decided(rt, approval, crate::notify::ApprovalEventKind::Expired).await?;
    }
    Ok(changed)
}

/// The actor that writes the audit rows of work nobody asked for, such as expiring overdue
/// approvals: `system`, a service.
pub fn system_actor() -> Actor {
    Actor {
        id: "system".to_owned(),
        kind: ActorKind::Service,
        roles: Vec::new(),
        token_id: None,
        on_behalf_of: None,
        access_mode: crate::AccessMode::ReadOnly,
        claims: Default::default(),
    }
}

/// [`expire_overdue`] before a sweep: a failure is logged and returned, never in the
/// way of the sweep that follows (review A M-2).
pub(crate) async fn expire_before_sweep() -> Option<BackroomError> {
    match expire_overdue().await {
        Ok(_) => None,
        Err(error) => {
            tracing::error!(error = %error, "backroom: expiring overdue approvals failed; the sweep goes on");
            Some(error)
        }
    }
}

/// Marks overdue pending approvals `expired`, each with an `approval.expired` audit row written
/// by [`system_actor`] (surface `system`, outcome `expired`); returns how many. Run it in the
/// application (as `backroom:prune` does).
pub async fn expire_overdue() -> BackroomResult<u64> {
    #[cfg(feature = "testing")]
    if crate::testing::expiry_fails() {
        return Err(BackroomError::Busy);
    }
    let registry = crate::panels::registry().await?;
    let now = crate::clock::timestamp();
    let batch = crate::runs::batch_size(EXPIRE_BATCH);
    let mut expired = 0;
    // In batches by ID, so memory stays bounded and a row left pending (a decision that took it
    // meanwhile and rolled back) is never read twice.
    let mut after: Option<String> = None;
    loop {
        let mut query =
            Approval::query().filter(Approval::status.eq(ApprovalStatus::Pending) & Approval::expires_at.le(now));
        if let Some(after) = after.take() {
            query = query.filter(Approval::id.gt(after));
        }
        let overdue = query.order_by(Approval::id.asc()).limit(batch).get().await?;
        #[cfg(feature = "testing")]
        crate::testing::count_expiry_batch();
        let full = overdue.len() as u64 >= batch;
        after = overdue.last().map(|approval| approval.id.clone());
        expired += expire_batch(&registry, overdue).await?;
        if !full {
            return Ok(expired);
        }
    }
}

/// The most overdue approvals [`expire_overdue`] reads at a time.
const EXPIRE_BATCH: u64 = 500;

/// Expires each of `overdue`; returns how many this call changed.
async fn expire_batch(registry: &crate::panels::PanelRegistry, overdue: Vec<Approval>) -> BackroomResult<u64> {
    let mut expired = 0;
    for approval in overdue {
        // Each row under its own panel; one whose panel is gone only expires.
        let Some(rt) = registry.get(&approval.panel) else {
            // The status and the release of its input files commit together.
            let changed = transaction(Some(None), async || {
                finish(
                    &approval.id,
                    ApprovalStatus::Expired,
                    ApprovalStatus::Pending,
                    None,
                    None,
                    None,
                )
                .await
            })
            .await?;
            if changed > 0 {
                tracing::warn!(
                    approval = %approval.id,
                    panel = %approval.panel,
                    "backroom: expired an approval of an unregistered panel"
                );
            }
            expired += changed.min(1);
            continue;
        };
        let ctx = rt
            .context(system_actor(), Surface::System, laravel::str::uuid7().to_string())
            .kernel();
        let expired_now = transaction(Some(None), async || expire(rt, &ctx, &approval).await).await?;
        expired += u64::from(expired_now);
    }
    Ok(expired)
}
