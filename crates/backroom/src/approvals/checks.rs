//! The checks of an action request before it runs or waits: its targets and input, the
//! requester's live identity, and the request hash.

use super::*;

/// Explicit `target_ids`: the target kind's count, at most `min(max_targets, 100)` (more go
/// through `target_query`), and no duplicates.
fn validate_targets(target: ActionTarget, max_targets: usize, target_ids: &[String]) -> BackroomResult<()> {
    match target {
        ActionTarget::Standalone if !target_ids.is_empty() => {
            return Err(BackroomError::invalid_field(
                "target_ids",
                "This action runs without records.",
            ));
        }
        ActionTarget::Standalone => return Ok(()),
        ActionTarget::Single if target_ids.len() != 1 => {
            return Err(BackroomError::invalid_field("target_ids", msg!("rule.select_one")));
        }
        _ => {}
    }
    if target_ids.is_empty() {
        return Err(BackroomError::invalid_field("target_ids", msg!("rule.select_some")));
    }
    let cap = max_targets.min(MAX_TARGETS);
    if target_ids.len() > cap {
        return Err(BackroomError::invalid_field(
            "target_ids",
            format!("At most {cap} targets."),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(duplicate) = target_ids.iter().find(|id| !seen.insert(id.as_str())) {
        return Err(BackroomError::invalid_field(
            "target_ids",
            format!("`{duplicate}` is listed twice."),
        ));
    }
    Ok(())
}

/// How `RequestChecks::evaluate` checks a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mode {
    /// A request the kernel will act on: denials are audited, a keyed request is looked up in the
    /// key ledger, and a direct action selects its targets under lock in its own transaction.
    Run,
    /// What a run sent now without an idempotency key would be told: reads only (no audit row,
    /// no lock, no ledger lookup or claim). Targets are selected at once.
    DryRun,
}

/// A request that passed [`RequestChecks::evaluate`]: what it acts on, how, and under which
/// idempotency key and request hash.
pub(crate) struct RequestChecks<'a> {
    rt: &'a PanelRuntime,
    /// The requester's context.
    pub(crate) ctx: &'a AdminContext,
    /// The resource.
    pub(crate) res: &'a dyn ErasedResource,
    /// The action.
    pub(crate) action: &'a dyn ErasedAction,
    /// For `@restore` / `@force_delete`: how the kernel runs it.
    pub(crate) builtin: Option<crate::lifecycle::Builtin>,
    /// The context targets are read in (trash only for a built-in).
    pub(crate) target_ctx: AdminContext,
    /// The action scope `authorize_action` answered.
    pub(crate) action_scope: Option<FilterExpr>,
    /// What today's policy does with it. A confirmation request is `Required` with no
    /// approver roles and the panel's confirmation TTL, and names its owner in `confirm_by`.
    pub(crate) policy: ApprovalPolicy,
    /// The person who confirms this request, when it waits for its owner.
    pub(crate) confirm_by: Option<String>,
    /// Whether it runs queued (never for a built-in), as decided with `policy` (the
    /// action isn't asked again).
    pub(crate) queue: Option<QueueSpec>,
    /// The request, as validated.
    pub(crate) request: ActionRequest,
    /// The idempotency key: the caller's, or (for a request that waits for approval) a generated
    /// one. `None` for an unkeyed direct action, which claims nothing.
    pub(crate) key: Option<String>,
    /// `sha256(canonical_json({ resource_slug, target_ids, input[, target_query] }))`.
    pub(crate) request_hash: String,
    /// The targets, already selected (`load_targets`, refusals, the Undo marker) when they are
    /// selected outside the action's transaction: a request that waits for approval, and every
    /// dry run. `None` for a direct run, which selects them under lock in its own transaction
    /// ([`select`](Self::select)).
    pub(crate) rows: Option<Vec<Value>>,
    /// All matching: how many records the query selected (`request.target_ids` then holds the
    /// runnable ones).
    pub(crate) matched: Option<u64>,
    /// All matching: the selected records `can_run` refused (or that vanished before they were
    /// read), by reason.
    pub(crate) skips: Vec<crate::runs::SkipCount>,
    /// An action that skips what it can't run: the targets it rejected while selecting outside
    /// a transaction (`request.target_ids` then holds the runnable ones). A direct run selects
    /// again in each attempt ([`select`](Self::select)).
    pub(crate) rejected: Vec<SkippedTarget>,
}

/// The targets a direct run's attempt selected: their rows and keys (in request order), and,
/// for an action that skips what it can't run, the targets it rejected.
pub(crate) struct Selection {
    /// The runnable rows.
    pub(crate) rows: Vec<Value>,
    /// Their keys.
    pub(crate) keys: Vec<String>,
    /// The rejected targets.
    pub(crate) rejected: Vec<SkippedTarget>,
}

/// Why a target that is missing or outside the caller's scope is skipped (one answer for both).
pub(crate) const OUT_OF_SCOPE: &str = "Not found, or not in your scope.";
/// Why a target that changed since the version the caller sent is skipped.
pub(crate) const STALE: &str = "Changed since you read it.";

/// What [`RequestChecks::evaluate`] answered.
pub(crate) enum Evaluated<'a> {
    /// A keyed request the key ledger already holds a receipt for: answer it; nothing else ran.
    Replayed(Box<ActionOutcome>),
    /// A request to carry on with.
    Checked(Box<RequestChecks<'a>>),
}

impl<'a> RequestChecks<'a> {
    /// Checks a request to run `name` on resource `slug`, in this order:
    /// 1. **authorize** (`authorize_action`, and for deferred execution by a non-human the live
    ///    token rule);
    /// 2. **validate canonically** (target shape, `target_query`, the input schema, the Undo
    ///    marker's shape) and compute the request hash;
    /// 3. **replay** (`Mode::Run`, keyed requests only): the key ledger's receipt, read-only;
    /// 4. **select** the targets with their refusals and the Undo marker, unless a direct run
    ///    selects them under lock in its own transaction.
    ///
    /// In `Mode::Run`, denials are audited as today's `run_action` audits them.
    ///
    /// # Errors
    ///
    /// The first check's error.
    pub(crate) async fn evaluate(
        rt: &'a PanelRuntime,
        ctx: &'a AdminContext,
        slug: &str,
        name: &str,
        request: &ActionRequest,
        mode: Mode,
        anchor: Option<&str>,
    ) -> BackroomResult<Evaluated<'a>> {
        let res = enforce::action_owner(rt, slug)?.as_ref();
        let action = res.action(name).ok_or(BackroomError::NotFound)?.as_ref();
        // Lifecycle built-ins act on trashed records, relation built-ins on live ones.
        let builtin = action.builtin();
        let target_ctx = super::target_context(ctx, action);
        let denied = denied_entry(slug, name, builtin, &request.target_ids);

        // 1. Authorize.
        let action_scope = audited_in(mode, ctx, denied.clone(), authorize_action(res, action, ctx)).await?;
        // A secret goes to a person, at once: a non-human's call is refused before any hook runs;
        // a person's, below, once the policy is read (and after the ceiling).
        if action.reveals() && !ctx.actor.is_human() {
            let refusal = BackroomError::Forbidden(msg!("refusal.reveal"));
            audited_in(mode, ctx, denied.clone(), async { Err::<(), _>(refusal) }).await?;
        }
        let policy = approval_for(action, ctx);
        // No org approval, but the delegated actor's mode has its owner confirm.
        let mut confirm_by = confirmation_owner(&policy, &ctx.actor, action.side_effect());
        let mut policy = match &confirm_by {
            Some(_) => ApprovalPolicy::Required {
                approver_roles: Vec::new(),
                ttl_seconds: rt.confirmation_ttl_seconds(),
            },
            None => policy,
        };
        // Read once; the run, the dry run and the ceiling all act on this decision.
        let queue = action.queue().filter(|_| builtin.is_none());
        let queued = queue.is_some();
        // Under the read-only tool ceiling, the decision the kernel acts on refuses an
        // action that would write or defer (its later run would be authorized without the
        // ceiling), as an unknown tool, before anything is checked further or stored. It is
        // recorded as a denied call (`audited` records only `403`s, so not through it).
        if ctx.under_tool_ceiling()
            && (action.side_effect() != SideEffect::ReadOnly
                || queued
                || matches!(policy, ApprovalPolicy::Required { .. }))
        {
            if mode == Mode::Run {
                audit::record_denied(ctx, denied.clone()).await;
            }
            return Err(BackroomError::NotFound);
        }
        // A person's call that would wait for approval couldn't deliver the secret at once.
        if let Some(refusal) = reveal_refusal_under(action, &policy, ctx) {
            audited_in(mode, ctx, denied.clone(), async { Err::<(), _>(refusal) }).await?;
        }
        // While impersonating, after the policy and queue are known and before
        // validation, replay and selection (a refused request never reads the key ledger).
        if ctx.impersonating().is_some() {
            let gate = gate_for(action, matches!(policy, ApprovalPolicy::Required { .. }), queued);
            audited_in(mode, ctx, denied.clone(), async {
                crate::impersonation::gate(ctx, gate)
            })
            .await?;
        }
        if matches!(policy, ApprovalPolicy::Required { .. }) && !ctx.actor.is_human() {
            // A bot's request is decided later as its live token: refuse one without it now,
            // before anything is stored (or replayed).
            audited_in(mode, ctx, denied.clone(), live_requester(rt, ctx)).await?;
        } else if queued || matches!(policy, ApprovalPolicy::Required { .. }) {
            // A queued run, or an approved request, runs later as its requester's identity then:
            // refuse a requester that couldn't be re-authenticated, before anything is
            // stored.
            audited_in(mode, ctx, denied.clone(), deferred_requester(rt, ctx)).await?;
        }

        // 2. Validate canonically.
        let max = action.max_targets();
        let listed = match &request.target_query {
            Some(query) => {
                if max <= MAX_TARGETS || action.target() != ActionTarget::Records || builtin.is_some() {
                    return Err(BackroomError::invalid_field(
                        "target_query",
                        "This action runs on the records you select; send `target_ids`.",
                    ));
                }
                if !request.target_ids.is_empty() {
                    return Err(BackroomError::invalid_field(
                        "target_query",
                        "Send `target_ids` or `target_query`, not both.",
                    ));
                }
                // The list's own validation, with the list's `403` / `422` (a `403` audited as
                // the action's denial).
                let list_request = query.list_request()?;
                Some(
                    audited_in(
                        mode,
                        ctx,
                        denied.clone(),
                        enforce::validate_list_query(rt, res, ctx, list_request),
                    )
                    .await?,
                )
            }
            None => {
                validate_targets(action.target(), max, &request.target_ids)?;
                None
            }
        };
        // --- A relation built-in's request in its canonical form (typed,
        // --- deduplicated, sorted keys); the hash below covers it.
        let canonical = crate::relations::builtin::canonical(rt, res, builtin, request)?;
        let request = canonical.as_ref().unwrap_or(request);
        // Checked in every mode and for every call, whether or not it turns out to wait.
        let reason = checked_reason(request.reason.as_deref())?;
        check_versions(action, builtin, ctx, request, slug)?;
        action.validate_input(&request.input)?;
        // A hidden input is absent (`null` counts as sent).
        crate::action_when::check(ctx, action, &request.input, anchor)?;
        // Computed options: every value is one the provider offers this caller.
        check_options(action, ctx, &request.input).await?;
        // One token in one slot only.
        crate::files::action_upload::check_duplicates(action, &request.input)?;
        // The kernel's import actions: a check's own parameters; a commit's check and its key.
        let commit = match action.import_stage() {
            Some(crate::import::ImportStage::Check) => {
                audited_in(
                    mode,
                    ctx,
                    denied.clone(),
                    crate::import::request::check_request(rt, ctx, res, action, &request.input),
                )
                .await?;
                None
            }
            Some(crate::import::ImportStage::Commit) => Some(
                audited_in(
                    mode,
                    ctx,
                    denied.clone(),
                    crate::import::request::commit_identity(
                        rt,
                        ctx,
                        res,
                        &request.input,
                        request.idempotency_key.as_deref(),
                    ),
                )
                .await?,
            ),
            _ => None,
        };
        if request.if_trashed_at.is_some()
            && (builtin.is_none_or(|builtin| builtin.op != crate::lifecycle::BuiltinOp::Restore)
                || request.target_ids.len() != 1)
        {
            return Err(BackroomError::invalid_field(
                "if_trashed_at",
                "Only `@restore` on one record takes `if_trashed_at`.",
            ));
        }
        // A dry run ignores the key everywhere (it answers as a request without one would
        // be answered). A run's key, under any policy, is 1–128 characters; a reveal is a
        // committed reservation, so its run needs one.
        if mode == Mode::Run {
            match request.idempotency_key.as_deref() {
                Some(key) => check_key(key)?,
                None if action.reveals() => {
                    return Err(BackroomError::invalid_field(
                        "idempotency_key",
                        "This action shows a secret once; send an idempotency_key.",
                    ));
                }
                _ => {}
            }
        }
        let key = match &policy {
            _ if mode == Mode::DryRun => None,
            // Every commit of one check claims the check's own key, so a repeat replays.
            _ if let Some((_, forced)) = &commit => Some(forced.clone()),
            // Deferred work always holds a key: the caller's, or a fresh one.
            _ if queued => Some(
                request
                    .idempotency_key
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            ),
            ApprovalPolicy::Required { .. } => Some(
                request
                    .idempotency_key
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            ),
            ApprovalPolicy::None => request.idempotency_key.clone(),
        };
        let request_hash = request_hash(slug, request);

        // 3. Replay, read-only.
        if mode == Mode::Run
            && let Some(key) = &key
            && let Some(outcome) = replay(ctx, slug, name, key, &request_hash).await?
        {
            return Ok(Evaluated::Replayed(Box::new(outcome)));
        }
        // A commit, after replay: the check's state, the policy on the rows its file can still
        // write, and the ticket it freezes into the stored input.
        let mut import_input = None;
        if let Some((check, _)) = &commit {
            let (ticket, import_policy) = audited_in(
                mode,
                ctx,
                denied.clone(),
                crate::import::request::commit_admission(rt, res, ctx, check),
            )
            .await?;
            if matches!(import_policy, ApprovalPolicy::Required { .. }) && !ctx.actor.is_human() {
                audited_in(mode, ctx, denied.clone(), live_requester(rt, ctx)).await?;
            }
            policy = import_policy;
            confirm_by = None;
            import_input = Some(crate::import::request::stored_input(&check.id, &ticket));
        }
        // Nobody can confirm on a panel without a browser session: refused before anything is
        // reserved, claimed or queued (a completed or pending key has replayed above).
        if let Some(owner) = confirm_by.as_deref()
            && !takes_confirmations(rt)
        {
            let refusal = confirmation_unavailable(rt, owner).await;
            audited_in(mode, ctx, denied.clone(), async { Err::<(), _>(refusal) }).await?;
        }
        // --- A relation built-in's pivot is ready, in both modes (`503`).
        if let Some(relation) = crate::relations::builtin::relation_of(builtin) {
            #[cfg(feature = "testing")]
            if mode == Mode::Run {
                crate::testing::relation_point(crate::testing::RelationPoint::AfterReplay).await;
            }
            if let Err(error) = Box::pin(crate::relations::builtin::ready(rt, res, relation)).await {
                // A same-key winner that committed since the replay lookup
                // answers instead.
                let ledger = key.as_deref().map(|key| LedgerKey::of(ctx, slug, name, key));
                if let Some(replayed) =
                    Box::pin(crate::relations::builtin::late_replay(ctx, ledger, &request_hash)).await
                {
                    return replayed.map(|outcome| Evaluated::Replayed(Box::new(outcome)));
                }
                return Err(error);
            }
        }

        let mut checks = RequestChecks {
            rt,
            ctx,
            res,
            action,
            builtin,
            target_ctx,
            action_scope,
            policy,
            confirm_by,
            queue,
            request: ActionRequest {
                reason,
                ..request.clone()
            },
            key,
            request_hash,
            rows: None,
            matched: None,
            skips: Vec::new(),
            rejected: Vec::new(),
        };
        if let Some(input) = import_input {
            checks.request.input = input;
        }

        // 4. Select, unless a direct run selects under lock in its transaction.
        if let Some(listed) = &listed {
            // All matching (always queued): the bounded key selection, then matched vs runnable.
            let rows = audited_in(mode, ctx, denied, checks.select_matching(listed, max)).await?;
            checks.rows = Some(rows);
        } else if (mode == Mode::DryRun || queued || matches!(checks.policy, ApprovalPolicy::Required { .. }))
            && action.on_refusal() == OnRefusal::SkipAndReport
        {
            let selected = audited_in(mode, ctx, denied, checks.load_skipping(false)).await?;
            checks.request.target_ids = selected.keys;
            checks.rejected = selected.rejected;
            checks.rows = Some(selected.rows);
        } else if mode == Mode::DryRun || queued || matches!(checks.policy, ApprovalPolicy::Required { .. }) {
            let selected = match checks.load(false).await {
                Ok(rows) => checks.fresh(&rows).await.map(|()| rows),
                Err(error) => Err(error),
            };
            // --- A relation built-in's selection that fails first replays a
            // --- same-key winner that committed since the replay lookup, before any denied row.
            if selected.is_err()
                && crate::relations::builtin::relation_of(builtin).is_some()
                && let Some(replayed) = Box::pin(crate::relations::builtin::late_replay(
                    ctx,
                    checks.ledger_key(),
                    &checks.request_hash,
                ))
                .await
            {
                return replayed.map(|outcome| Evaluated::Replayed(Box::new(outcome)));
            }
            let rows = audited_in(mode, ctx, denied, async { selected }).await?;
            // A gated Undo is checked as it is requested (the approved run then restores whatever
            // trash the record is in: the approver sees that record).
            checks.check_marker(&rows).await?;
            checks.rows = Some(rows);
        }
        // A dry run of a request that would be queued at once reads the quota its admission
        // would take (a gated request is admitted at approve).
        if mode == Mode::DryRun
            && queued
            && checks.policy == ApprovalPolicy::None
            && crate::runs::quota_full(rt.id(), &ctx.actor, i64::from(rt.max_active_runs())).await?
        {
            return Err(BackroomError::TooManyRuns);
        }
        Ok(Evaluated::Checked(Box::new(checks)))
    }

    /// The `denied` audit entry of this request (no target for an all-matching one).
    pub(crate) fn denied(&self) -> AuditEntry {
        let targets: &[String] = match self.matched {
            Some(_) => &[],
            None => &self.request.target_ids,
        };
        denied_entry(self.res.slug(), self.action.name(), self.builtin, targets)
    }

    /// Step 4 in query mode: at most `max + 1` keys under the query ∩ `List` ∩ `Get` ∩
    /// the action scope; more than `max`, or none, is a `422`. The selected rows are read
    /// (`get_many` above 100 keys) and split into runnable ones and skips by reason; no runnable
    /// one is a `422` listing the reasons. Sets `request.target_ids` to the runnable keys,
    /// `matched`, and `skips`, and returns the runnable rows.
    async fn select_matching(&mut self, listed: &enforce::ListScope, max: usize) -> BackroomResult<Vec<Value>> {
        let (res, action) = (self.res, self.action);
        let get_scope = target_scope(res, &listed.ctx, self.action_scope.clone()).await?;
        let scope = FilterExpr::and_opt(listed.scope.clone(), get_scope.clone());
        let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
        // `list_keys_related` when the query has relation terms (built for the requester).
        let keys = crate::relations::seam::list_keys(res, listed, listed.validated.query.clone(), scope, limit).await?;
        if keys.len() > max {
            return Err(BackroomError::invalid_field(
                "target_query",
                format!("More than {} records match; narrow the filter.", thousands(max)),
            ));
        }
        if keys.is_empty() {
            return Err(BackroomError::invalid_field("target_query", msg!("rule.no_matches")));
        }
        let rows: Vec<Option<Value>> = if keys.len() > MAX_TARGETS {
            res.store().get_many(&listed.ctx, &keys, get_scope, false).await?
        } else {
            let mut rows = Vec::with_capacity(keys.len());
            for key in &keys {
                rows.push(res.store().get(&listed.ctx, key.clone(), get_scope.clone()).await?);
            }
            rows
        };
        let mut runnable = Vec::new();
        let mut runnable_rows = Vec::new();
        let mut skips: Vec<crate::runs::SkipCount> = Vec::new();
        for (key, row) in keys.iter().zip(rows) {
            let reason = match &row {
                None => Some(NO_LONGER_MATCHES.to_owned()),
                Some(row) => refusal(res, action, self.ctx, row),
            };
            match (reason, row) {
                (None, Some(row)) => {
                    runnable.push(key.clone());
                    runnable_rows.push(row);
                }
                (reason, _) => match skips.iter_mut().find(|skip| skip.reason == reason) {
                    Some(skip) => skip.count += 1,
                    None => skips.push(crate::runs::SkipCount { reason, count: 1 }),
                },
            }
        }
        if runnable.is_empty() {
            let reasons: Vec<String> = skips
                .iter()
                .map(|skip| format!("{} ({})", skip.reason.as_deref().unwrap_or_default(), skip.count))
                .collect();
            return Err(BackroomError::invalid_field(
                "target_query",
                format!(
                    "None of the {} matching records can run: {}",
                    keys.len(),
                    reasons.join("; ")
                ),
            ));
        }
        self.matched = Some(keys.len() as u64);
        self.skips = skips;
        self.request.target_ids = runnable;
        Ok(runnable_rows)
    }

    /// Loads every target in the actor's `Get` scope ∩ the action scope (`404` for any missing
    /// one), locked when `lock` is set, and refuses the batch (`403`) when `can_run` refuses one.
    pub(crate) async fn load(&self, lock: bool) -> BackroomResult<Vec<Value>> {
        let rows = load_targets(
            self.res,
            &self.target_ctx,
            &self.request.target_ids,
            self.action_scope.clone(),
            lock,
        )
        .await?;
        match refusals(self.res, self.action, self.ctx, &rows) {
            Some(message) => Err(BackroomError::Forbidden(message.into())),
            None => Ok(rows),
        }
    }

    /// The Undo marker's check (`409 record_changed` unless the record is still in the trash of
    /// the one deletion `if_trashed_at` names).
    pub(crate) async fn check_marker(&self, rows: &[Value]) -> BackroomResult<()> {
        crate::lifecycle::check_trashed_at(
            self.ctx.panel(),
            self.res,
            &self.request.target_ids,
            rows,
            self.request.if_trashed_at.as_deref(),
        )
        .await
    }

    /// Step 4 for a direct run, inside its transaction: the targets locked, refusals, the
    /// versions the caller sent, the marker. An action that skips what it can't run keeps the
    /// rest (none left refuses the request).
    pub(crate) async fn select(&self) -> BackroomResult<Selection> {
        if self.action.on_refusal() == OnRefusal::SkipAndReport {
            return self.load_skipping(true).await;
        }
        let rows = self.load(true).await?;
        self.fresh(&rows).await?;
        // Under the row lock: an Undo restores its own deletion only.
        self.check_marker(&rows).await?;
        Ok(Selection {
            rows,
            keys: self.request.target_ids.clone(),
            rejected: Vec::new(),
        })
    }

    /// `409 stale_context` when a target the caller sent a version for changed since (`rows` in
    /// `target_ids` order).
    async fn fresh(&self, rows: &[Value]) -> BackroomResult<()> {
        if self.request.expected_versions.is_empty() {
            return Ok(());
        }
        let mut visible = rows.to_vec();
        crate::tenancy::LinkGuard::new(self.rt, self.ctx, self.res)
            .hide(self.ctx, &mut visible)
            .await?;
        let stale: Vec<String> = self
            .request
            .target_ids
            .iter()
            .zip(&visible)
            .filter(|(id, row)| self.is_stale(id, row))
            .map(|(id, _)| id.clone())
            .collect();
        if stale.is_empty() {
            Ok(())
        } else {
            Err(BackroomError::StaleContext {
                stale,
                rejected: Vec::new(),
            })
        }
    }

    /// Whether the caller sent a version of target `id` that `row` no longer has.
    fn is_stale(&self, id: &str, row: &Value) -> bool {
        self.request
            .expected_versions
            .get(id)
            .is_some_and(|expected| *expected != enforce::version(self.res, &self.ctx.actor, row))
    }

    /// The targets, each checked on its own: missing or outside the `Get` ∩ action scope
    /// (`out_of_scope`), refused by `can_run` (`refused`), or changed since the version the
    /// caller sent (`stale_context`) are rejected; the rest run. None left is `409 stale_context`
    /// when one was stale, else `403 nothing_runnable`, each with every rejection.
    pub(crate) async fn load_skipping(&self, lock: bool) -> BackroomResult<Selection> {
        let (res, action) = (self.res, self.action);
        let scope = target_scope(res, &self.target_ctx, self.action_scope.clone()).await?;
        let mut selection = Selection {
            rows: Vec::new(),
            keys: Vec::new(),
            rejected: Vec::new(),
        };
        let mut loaded = Vec::new();
        for id in &self.request.target_ids {
            let row = if lock {
                res.store()
                    .get_for_update(&self.target_ctx, id.clone(), scope.clone())
                    .await?
            } else {
                res.store().get(&self.target_ctx, id.clone(), scope.clone()).await?
            };
            loaded.push(row);
        }
        // Keep the original target order (including holes) and batch the link
        // checks. The action and the target hashes still receive the raw rows.
        let mut visible = Vec::new();
        if !self.request.expected_versions.is_empty() {
            visible.extend(loaded.iter().map(|row| row.clone().unwrap_or(Value::Null)));
            crate::tenancy::LinkGuard::new(self.rt, self.ctx, res)
                .hide(self.ctx, &mut visible)
                .await?;
        }
        for (index, (id, row)) in self.request.target_ids.iter().zip(loaded).enumerate() {
            let projected = visible.get(index);
            let rejected = match &row {
                None => Some(("out_of_scope", OUT_OF_SCOPE.to_owned())),
                Some(row) => match refusal(res, action, self.ctx, row) {
                    Some(reason) => Some(("refused", reason)),
                    None if projected.is_some_and(|visible| self.is_stale(id, visible)) => {
                        Some(("stale_context", STALE.to_owned()))
                    }
                    None => None,
                },
            };
            match (rejected, row) {
                (Some((code, reason)), _) => {
                    selection
                        .rejected
                        .push(SkippedTarget::new(id.clone(), code, Some(reason)));
                }
                (None, Some(row)) => {
                    selection.rows.push(row);
                    selection.keys.push(id.clone());
                }
                (None, None) => {}
            }
        }
        if selection.keys.is_empty() {
            let stale: Vec<String> = selection
                .rejected
                .iter()
                .filter(|target| target.reason_code == "stale_context")
                .map(|target| target.id.clone())
                .collect();
            return Err(if stale.is_empty() {
                BackroomError::NothingRunnable {
                    message: msg!("refusal.nothing_runnable", action = action.label()),
                    rejected: selection.rejected,
                }
            } else {
                BackroomError::StaleContext {
                    stale,
                    rejected: selection.rejected,
                }
            });
        }
        Ok(selection)
    }

    /// The ledger identity of this request, when it carries a key.
    pub(crate) fn ledger_key(&self) -> Option<LedgerKey<'_>> {
        self.key
            .as_deref()
            .map(|key| LedgerKey::of(self.ctx, self.res.slug(), self.action.name(), key))
    }
}

/// `expected_versions` (`422` on that field): only with `target_ids`, on an action on records
/// that isn't a built-in, each naming a target, 1–64 characters; an action that requires them
/// gets one for every target from agents and services.
fn check_versions(
    action: &dyn ErasedAction,
    builtin: Option<crate::lifecycle::Builtin>,
    ctx: &AdminContext,
    request: &ActionRequest,
    slug: &str,
) -> BackroomResult<()> {
    let invalid = |message: crate::i18n::Text| Err(BackroomError::invalid_field("expected_versions", message));
    let versions = &request.expected_versions;
    let required = action.freshness() == Freshness::Required && !ctx.actor.is_human();
    let needs_all = || msg!("rule.versions_needed", resource = slug);
    if versions.is_empty() {
        let missing = required && (request.target_query.is_some() || !request.target_ids.is_empty());
        return if missing { invalid(needs_all()) } else { Ok(()) };
    }
    if request.target_query.is_some() {
        return invalid(msg!("rule.versions_not_for_query"));
    }
    if action.target() == ActionTarget::Standalone || builtin.is_some() {
        return invalid(msg!("rule.versions_not_taken"));
    }
    if let Some(key) = versions.keys().find(|key| !request.target_ids.contains(key)) {
        return invalid(msg!("rule.version_not_a_target", key = key));
    }
    if let Some((key, _)) = versions
        .iter()
        .find(|(_, version)| version.is_empty() || version.chars().count() > 64)
    {
        return invalid(msg!("rule.version_length", key = key));
    }
    if required && versions.len() < request.target_ids.len() {
        return invalid(needs_all());
    }
    Ok(())
}

/// The `denied` audit entry of a request to run `name` on `slug`.
pub(super) fn denied_entry(
    slug: &str,
    name: &str,
    builtin: Option<crate::lifecycle::Builtin>,
    target_ids: &[String],
) -> AuditEntry {
    let entry = AuditEntry::new(
        builtin.map_or("action.requested", |builtin| builtin.event),
        Outcome::Denied,
    )
    .resource(slug)
    .action(name)
    .single_target(target_ids);
    // --- A relation built-in's denial names its relation (`{
    // --- "relation" }`, no keys), as `relations::project::audit_rows` reads it.
    match crate::relations::builtin::relation_of(builtin) {
        Some(relation) => entry.after(json!({ "relation": relation })),
        None => entry,
    }
}

/// `step`, with its `403` audited as `denied` in `Mode::Run` (a dry run writes nothing).
pub(super) async fn audited_in<T>(
    mode: Mode,
    ctx: &AdminContext,
    denied: AuditEntry,
    step: impl Future<Output = BackroomResult<T>>,
) -> BackroomResult<T> {
    match mode {
        Mode::Run => enforce::audited(ctx, denied, step).await,
        Mode::DryRun => step.await,
    }
}

/// The identity rule for deferred execution by a bot: a token that acts now
/// ([`tokens::live_actor`]) and whose actor kind and id are the caller's.
pub(crate) async fn live_requester(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<()> {
    let token = match &ctx.actor.token_id {
        Some(token_id) => tokens::find_on(rt.id(), token_id).await?,
        None => None,
    };
    let live = match token {
        Some(token) if token.actor_id == ctx.actor.id && token.actor_kind == ctx.actor.kind => {
            match tokens::live_actor(rt, &token).await {
                Ok(_) => true,
                Err(BackroomError::Unauthenticated) => false,
                Err(error) => return Err(error),
            }
        }
        _ => false,
    };
    if live {
        Ok(())
    } else {
        Err(BackroomError::Forbidden(
            "Agents and services ask for approvals with a live token; mint one with PanelRuntime::mint.".into(),
        ))
    }
}

/// The deferred-identity rule for a request that runs later (queued, or waiting for
/// approval): the requester is re-authenticated when it runs, so a requester that couldn't be (a
/// token that isn't live or whose actor no longer matches, an identity the `actor_resolver` can't
/// re-resolve) is refused now. Immediate actions are unchanged.
async fn deferred_requester(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<()> {
    let tenant = rt.tenant_of(ctx).record_tenant();
    let stored = crate::runs::StoredRequester {
        kind: ctx.actor.kind,
        id: &ctx.actor.id,
        token_id: ctx.actor.token_id.as_deref(),
        tenant: tenant.as_deref(),
    };
    match crate::runs::reload_requester(rt, &stored).await {
        Ok(_) => Ok(()),
        Err(error) if error.is_forbidden() => Err(BackroomError::Forbidden(if ctx.actor.is_human() {
            "This action runs later as you, and you can't be signed in again then; act as a session user \
             or with a live token."
                .into()
        } else {
            "Agents and services queue actions with a live token; mint one with PanelRuntime::mint.".into()
        })),
        Err(error) => Err(error),
    }
}

/// The request hash: `sha256(canonical_json({ resource_slug, target_ids, input }))`, plus the
/// `target_query`, a keyed `@restore`'s `if_trashed_at` and the `expected_versions` when there
/// are any (so a hash without them is unchanged).
pub(super) fn request_hash(slug: &str, request: &ActionRequest) -> String {
    let mut canonical = json!({
        "resource_slug": slug,
        "target_ids": request.target_ids,
        "input": request.input,
    });
    if let Some(query) = &request.target_query {
        canonical["target_query"] = serde_json::to_value(query).unwrap_or(Value::Null);
    }
    if let Some(marker) = &request.if_trashed_at {
        canonical["if_trashed_at"] = Value::String(marker.clone());
    }
    if !request.expected_versions.is_empty() {
        canonical["expected_versions"] = json!(request.expected_versions);
    }
    canonical_hash(&canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_marker_joins_the_request_hash_only_when_present() {
        let bare = ActionRequest {
            target_ids: vec!["7".to_owned()],
            ..ActionRequest::default()
        };
        // A markerless request hashes exactly as before the marker existed.
        let before = canonical_hash(&json!({ "resource_slug": "orders", "target_ids": ["7"], "input": {} }));
        assert_eq!(request_hash("orders", &bare), before, "a markerless hash is unchanged");
        let marked = |marker: &str| ActionRequest {
            target_ids: vec!["7".to_owned()],
            if_trashed_at: Some(marker.to_owned()),
            ..ActionRequest::default()
        };
        assert_ne!(request_hash("orders", &marked("a")), before, "the marker is hashed");
        assert_ne!(
            request_hash("orders", &marked("a")),
            request_hash("orders", &marked("b")),
            "two markers hash apart"
        );
    }
}
