//! Queueing a run: the requester as stored, the `backroom.run` job, and admission under the
//! quotas.

use super::*;

// --- Requester identity ----------------------------------------------------------------------

/// A requester as stored on a run or an approval.
pub(crate) struct StoredRequester<'a> {
    /// Its kind.
    pub(crate) kind: ActorKind,
    /// Its ID.
    pub(crate) id: &'a str,
    /// Its token, for token callers.
    pub(crate) token_id: Option<&'a str>,
    /// The record's tenant, which the requester must still stand in.
    pub(crate) tenant: Option<&'a str>,
}

/// Re-authenticates a stored requester as they are *now*: a live token whose actor kind and ID
/// still equal the stored pair, or a session user re-resolved through `actor_resolver`. It doesn't
/// refuse read-only tokens itself: `authorize_action` applies the read-only ceiling.
///
/// # Errors
///
/// `403` "The requester is no longer authorized.", or a store's or resolver's error.
pub(crate) async fn reload_requester(rt: &PanelRuntime, stored: &StoredRequester<'_>) -> BackroomResult<Actor> {
    let actor = reload_identity(rt, stored).await?;
    // A platform record needs an exempt requester, a tenant's one a requester bound to it.
    if !rt.tenant_of_actor(&actor).same_requester(stored.tenant) {
        return Err(BackroomError::Forbidden(msg!("refusal.tenant_changed")));
    }
    Ok(actor)
}

async fn reload_identity(rt: &PanelRuntime, stored: &StoredRequester<'_>) -> BackroomResult<Actor> {
    let refused = || BackroomError::Forbidden(msg!("refusal.requester_unauthorized"));
    match stored.token_id {
        Some(token_id) => {
            // As committed now: a request decided, or a run started, in a transaction whose
            // snapshot is older than the token's trip (or its deletion) never runs on that snapshot.
            let token = crate::guardrails::fresh_token(rt.id(), token_id)
                .await?
                .ok_or_else(refused)?;
            if token.actor_id != stored.id || token.actor_kind != stored.kind {
                return Err(refused());
            }
            // As the token acts now (a human's live roles ∩ the token's).
            match crate::security::tokens::live_actor(rt, &token).await {
                Ok(actor) => Ok(actor),
                Err(BackroomError::Unauthenticated) => Err(refused()),
                Err(error) => Err(error),
            }
        }
        None => {
            if stored.kind != ActorKind::Human {
                return Err(refused());
            }
            let user_id = parse_human_actor_id(stored.id).ok_or_else(refused)?;
            match rt.resolve_human(user_id).await {
                Ok(actor) => Ok(actor),
                Err(BackroomError::Unauthenticated) => Err(refused()),
                Err(error) => Err(error),
            }
        }
    }
}

// --- The job -----------------------------------------------------------------------------------

/// The `backroom.run` job: claims run `run_id` and runs it. Its payload is the run's ID only;
/// `dispatch_seq` lives on the row.
#[derive(laravel::queue::Queueable)]
#[non_exhaustive]
pub struct RunJob {
    /// The run.
    pub run_id: String,
}

// The unit binary also links the library through its test dependencies. Give its
// second copy of this job a distinct name so a unit test can boot an application.
#[cfg_attr(test, laravel::queue::job(name = "backroom.unit.run", tries = 1, timeout = 86_700.seconds()))]
#[cfg_attr(not(test), laravel::queue::job(name = "backroom.run", tries = 1, timeout = 86_700.seconds()))]
impl RunJob {
    async fn handle(self) -> laravel::Result<()> {
        execute(&self.run_id).await.map_err(BackroomError::into_laravel)
    }
}

/// Pushes run `run`'s job to its connection and queue (held until the open transaction commits).
pub(super) async fn dispatch(run_id: &str, connection: Option<&str>, queue: Option<&str>) -> BackroomResult<()> {
    let mut pending = laravel::queue::dispatch(RunJob {
        run_id: run_id.to_owned(),
    });
    if let Some(connection) = connection {
        pending = pending.on_connection(connection);
    }
    if let Some(queue) = queue {
        pending = pending.on_queue(queue);
    }
    pending.await.map(drop).map_err(BackroomError::from_laravel)
}

// --- Enqueue -----------------------------------------------------------------------------------

/// Queues a checked request as a run: in one default-connection transaction, the key
/// ledger claim (`run:<id>`), quota admission, the run row, its `action.queued` audit row, and
/// the job's dispatch, pushed after the commit. A failed push after the commit is only logged:
/// the reconciler pushes again.
///
/// # Errors
///
/// `429 too_many_runs` (audited as a denial), a lost claim's replay or `409`, or the database's
/// error.
pub(crate) async fn enqueue(
    rt: &PanelRuntime,
    checks: &RequestChecks<'_>,
    spec: QueueSpec,
) -> BackroomResult<ActionOutcome> {
    let ctx = checks.ctx;
    let (res, action) = (checks.res, checks.action);
    let key = checks.key.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let ledger = LedgerKey::of(ctx, res.slug(), action.name(), &key);
    let id = laravel::str::uuid7().to_string();
    let now = crate::clock::timestamp();
    let limit = i64::from(rt.max_active_runs());
    #[cfg(feature = "testing")]
    crate::testing::claim_point().await;
    let inserted = transaction(Some(None), async || {
        if approvals::ledger_claim(&ledger, &checks.request_hash, &Receipt::Run(id.clone()), None)
            .await?
            .is_none()
        {
            return Err(BackroomError::Conflict(approvals::DUPLICATE_KEY.into()));
        }
        admit(rt.id(), &ctx.actor, limit).await?;
        // The input files, bound to the run after the key's claim (a rollback leaves
        // them `ready`).
        let mut input = checks.request.input.clone();
        crate::files::action_upload::consume(
            rt,
            ctx,
            res,
            action,
            &mut input,
            &crate::files::action_upload::run_key(&id),
            None,
        )
        .await?;
        // A commit takes its check's file and the resource's import slot.
        if action.import_stage() == Some(crate::import::ImportStage::Commit) {
            crate::import::claim_commit(rt.id(), res, &input, &crate::files::action_upload::run_key(&id), true).await?;
        }
        insert(NewRun {
            id: id.clone(),
            idempotency_key: key.clone(),
            request_hash: checks.request_hash.clone(),
            res,
            action,
            spec,
            target_ids: checks.request.target_ids.clone(),
            input: &input,
            requester: ctx,
            approved: None,
            now,
            target_query: checks
                .request
                .target_query
                .as_ref()
                .map(|query| serde_json::to_string(query).unwrap_or_default()),
            matched: checks.matched.map(|matched| i64::try_from(matched).unwrap_or(i64::MAX)),
            rejected: checks.rejected.clone(),
            freshness: freshness_map(checks),
            contract: Some(
                crate::contract::Contract::requested(
                    res,
                    action,
                    crate::contract::Versions::of_request(&checks.request),
                )
                .json(),
            ),
        })
        .await
    })
    .await;
    match inserted {
        Ok(()) => Ok(ActionOutcome::Queued(RunReceipt::queued(id, now))),
        Err(BackroomError::AfterCommit(message)) => {
            // The run committed; the push may or may not have happened (on `sync` the job may
            // even have run). Never write the run's status here: the reconciler pushes again.
            tracing::error!(run = %id, error = %message, "backroom: a run's push failed after commit; the reconciler will push it again");
            Ok(ActionOutcome::Queued(RunReceipt::queued(id, now)))
        }
        Err(BackroomError::TooManyRuns) => {
            audit::record_denied(ctx, checks.denied()).await;
            Err(BackroomError::TooManyRuns)
        }
        Err(BackroomError::Conflict(message)) if message == approvals::DUPLICATE_KEY => {
            approvals::lost_claim(ctx, &ledger, &checks.request_hash).await
        }
        Err(error) => Err(error),
    }
}

/// What an approval freezes on the run it hands off to, so pruning the approval or
/// its audit rows can't change what runs or who sees it.
pub(crate) struct Approved<'a> {
    /// The approval.
    pub(crate) approval: &'a approvals::Approval,
    /// The approver (a person).
    pub(crate) approver: &'a Actor,
    /// When it was approved.
    pub(crate) at: Timestamp,
}

/// A run about to be inserted.
struct NewRun<'a> {
    id: String,
    idempotency_key: String,
    request_hash: String,
    res: &'a dyn ErasedResource,
    action: &'a dyn ErasedAction,
    spec: QueueSpec,
    target_ids: Vec<String>,
    input: &'a Value,
    /// The requester's context: its actor, surface and trace are stored on the run.
    requester: &'a AdminContext,
    approved: Option<Approved<'a>>,
    now: Timestamp,
    /// All matching: the frozen query (JSON text).
    target_query: Option<String>,
    /// All matching: how many records it selected.
    matched: Option<i64>,
    /// The targets already rejected (a skipping action), seeded as the run's skips.
    rejected: Vec<SkippedTarget>,
    /// A run queued directly with versions: the hashes of the versioned targets (JSON text).
    freshness: Option<String>,
    /// The action's contract when the work was requested (an approval-born run: its approval's).
    contract: Option<String>,
}

/// The targets its caller sent versions for, as `{ key: target_hash(row) }` of the rows the request
/// was checked on: the chunks skip one that changed since. `None` without versions.
fn freshness_map(checks: &RequestChecks<'_>) -> Option<String> {
    let versions = &checks.request.expected_versions;
    if versions.is_empty() {
        return None;
    }
    let rows = checks.rows.as_deref()?;
    let hashes: BTreeMap<&String, String> = checks
        .request
        .target_ids
        .iter()
        .zip(rows)
        .filter(|(id, _)| versions.contains_key(*id))
        .map(|(id, row)| (id, approvals::target_hash(checks.res, std::slice::from_ref(row))))
        .collect();
    serde_json::to_string(&hashes).ok()
}

/// What `run` was granted under: its stored `grant_kind`, with an approval's frozen
/// roles (`None` when they weren't frozen on the run).
pub(super) fn grant_of(run: &Run) -> approvals::Grant {
    stored_grant(
        &run.grant_kind,
        run.approval_id.as_deref(),
        run.approver_roles_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
    )
}

pub(crate) fn stored_grant(kind: &str, approval_id: Option<&str>, roles: Option<Vec<String>>) -> approvals::Grant {
    match kind {
        "confirmation" => approvals::Grant::Confirmation,
        "none" if approval_id.is_none() => approvals::Grant::None,
        _ => approvals::Grant::Approval(roles),
    }
}

/// Inserts `new` as a `queued` run with its `action.queued` audit row (counts only) and
/// dispatches its job, inside the caller's default-connection transaction.
async fn insert(new: NewRun<'_>) -> BackroomResult<()> {
    let start_by = new
        .now
        .checked_add(laravel::time::SignedDuration::from_secs(
            i64::try_from(new.spec.start_within_seconds).unwrap_or(i64::MAX),
        ))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let actor = &new.requester.actor;
    let approved = new.approved.as_ref();
    let target_count = new.target_ids.len();
    let has_query = new.target_query.is_some();
    create!(Run {
        id: new.id.clone(),
        panel: new.requester.panel().to_owned(),
        idempotency_key: new.idempotency_key,
        request_hash: new.request_hash,
        resource_slug: new.res.slug().to_owned(),
        action_name: new.action.name().to_owned(),
        side_effect: new.action.side_effect(),
        target_ids_json: serde_json::to_string(&new.target_ids).unwrap_or_else(|_| "[]".to_owned()),
        target_query_json: new.target_query,
        matched_count: new.matched,
        target_hashes_json: match approved {
            Some(approved) => approved.approval.target_hashes_json.clone(),
            None => new.freshness,
        },
        approved_target_etag: approved.map(|approved| approved.approval.target_etag.clone()),
        input_json: serde_json::to_string(new.input).unwrap_or_else(|_| "{}".to_owned()),
        status: RunStatus::Queued,
        attempt: 0_i64,
        start_by,
        dispatch_seq: 1_i64,
        dispatched_at: new.now,
        timeout_seconds: i64::try_from(new.spec.timeout_seconds).unwrap_or(i64::MAX),
        queue_connection: new.spec.connection.map(str::to_owned),
        queue_name: new.spec.queue.map(str::to_owned),
        progress_total: None::<i64>,
        progress_done: 0_i64,
        progress_failed: 0_i64,
        progress_skipped: i64::try_from(new.rejected.len()).unwrap_or(i64::MAX),
        note: None::<String>,
        outcomes_json: seeded(new.rejected),
        result_json: None::<String>,
        error_json: None::<String>,
        requested_by_kind: actor.kind,
        requested_by_id: actor.id.clone(),
        requested_roles_json: serde_json::to_string(&actor.roles).unwrap_or_else(|_| "[]".to_owned()),
        requested_token_id: actor.token_id.clone(),
        approval_id: approved.map(|approved| approved.approval.id.clone()),
        approved_by_kind: approved.map(|approved| approved.approver.kind),
        approved_by_id: approved.map(|approved| approved.approver.id.clone()),
        approved_at: approved.map(|approved| approved.at),
        approver_roles_json: approved
            .map(|approved| serde_json::to_string(&approved.approval.approver_roles.0).unwrap_or_default()),
        surface: new.requester.surface,
        trace_id: new.requester.trace_id.chars().take(64).collect::<String>(),
        locale: (!new.requester.callers_language).then(|| new.requester.locale().to_owned()),
        cancel_requested_at: None::<Timestamp>,
        cancel_requested_by_kind: None::<ActorKind>,
        cancel_requested_by_id: None::<String>,
        heartbeat_at: None::<Timestamp>,
        queued_at: new.now,
        started_at: None::<Timestamp>,
        finished_at: None::<Timestamp>,
        tenant: match approved {
            Some(approved) => approved.approval.tenant.clone(),
            None => new.requester.tenant().record_tenant(),
        },
        on_behalf_of: actor.on_behalf_of.clone(),
        grant_kind: match approved {
            Some(approved) if approved.approval.confirm_by_id.is_some() => "confirmation",
            Some(_) => "approval",
            None => "none",
        }
        .to_owned(),
        contract_json: new.contract,
    })
    .await
    .map_err(|error| {
        if db::is_unique_violation(&error) {
            BackroomError::Conflict(approvals::DUPLICATE_KEY.into())
        } else {
            BackroomError::from_laravel(error)
        }
    })?;
    let mut entry = AuditEntry::new("action.queued", Outcome::Queued)
        .resource(new.res.slug())
        .action(new.action.name())
        .record(new.id.clone())
        .before(json!({ "target_count": target_count, "has_query": has_query }));
    if let Some(approved) = approved {
        entry = entry
            .requested_by(actor.id.clone(), actor.kind)
            .approved_by(approved.approver.id.clone());
    }
    audit::record(new.requester, entry).await?;
    dispatch(&new.id, new.spec.connection, new.spec.queue).await
}

/// The run's stored outcomes with `rejected` as its first skips, `None` when there are none.
fn seeded(rejected: Vec<SkippedTarget>) -> Option<String> {
    if rejected.is_empty() {
        return None;
    }
    let mut outcomes = super::Outcomes::default();
    for skip in rejected {
        outcomes.skip(skip);
    }
    serde_json::to_string(&outcomes).ok()
}

/// Hands an approved request off to a run, inside the approve transaction (on the
/// default connection): admits the requester's run, then inserts it with the approval frozen on
/// it (provenance, the approved whole-set and per-target hashes, the query) under the key
/// `approval:<approval id>`, and dispatches it. Returns the run's ID.
///
/// A skipping action passes `skipping`: the keys still runnable at approve and every rejection so
/// far, so the run gets only those keys and starts with the rejections as its skips.
///
/// # Errors
///
/// `429 too_many_runs` (the caller rolls the whole approve back), or the database's error.
pub(crate) async fn hand_off(
    rt: &PanelRuntime,
    requester: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    spec: QueueSpec,
    approved: Approved<'_>,
    skipping: Option<(Vec<String>, Vec<SkippedTarget>)>,
) -> BackroomResult<String> {
    admit(rt.id(), &requester.actor, i64::from(rt.max_active_runs())).await?;
    // An approved commit takes the resource's import slot (its file moves with `rebind`).
    if action.import_stage() == Some(crate::import::ImportStage::Commit) {
        crate::import::admit_slot(rt.id(), res.slug(), res.label()).await?;
    }
    let id = laravel::str::uuid7().to_string();
    let approval = approved.approval;
    // A skipping request stores how many it was sent as `matched`; only a query run counts it.
    let matched = approval
        .target_query
        .is_some()
        .then_some(approval.diff_preview.as_ref())
        .flatten()
        .and_then(|preview| preview.get("matched"))
        .and_then(Value::as_i64);
    let (target_ids, rejected) = skipping.unwrap_or_else(|| (approval.target_ids.0.clone(), Vec::new()));
    insert(NewRun {
        id: id.clone(),
        idempotency_key: format!("approval:{}", approval.id),
        request_hash: approval.request_hash.clone(),
        res,
        action,
        spec,
        target_ids,
        input: &approval.input,
        requester,
        now: approved.at,
        target_query: approval.target_query.clone(),
        matched,
        rejected,
        freshness: None,
        // The run does what was approved: the approval's contract, compared again at its start.
        contract: approval.contract_json.clone(),
        approved: Some(approved),
    })
    .await?;
    Ok(id)
}

/// The quota table's key (its primary key), for [`crate::storage::ensure_row`].
pub(crate) const QUOTA_KEY: [&str; 5] = ["panel", "actor_kind", "actor_id", "name", "window_start"];

/// Run admission for `actor`, inside the run's insert transaction: the quota row is
/// created if missing, then counted up only below `limit`.
async fn admit(panel: &str, actor: &Actor, limit: i64) -> BackroomResult<()> {
    crate::storage::ensure_row(
        QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: actor.kind.as_str(),
            actor_id: actor.id.clone(),
            name: "runs",
            window_start: 0_i64,
            count: 0_i64,
        },
        &QUOTA_KEY,
        "count",
    )
    .await?;
    let admitted = db::table(QUOTAS_TABLE)
        .filter(quota_row(panel, actor.kind, &actor.id) & col("count").lt(limit))
        .update(values! { count: col("count") + 1 })
        .await?;
    if admitted == 0 {
        return Err(BackroomError::TooManyRuns);
    }
    Ok(())
}

/// Whether `actor`'s run quota is full now (`count >= limit`): what [`admit`] would refuse, read
/// without writing (a dry run).
pub(crate) async fn quota_full(panel: &str, actor: &Actor, limit: i64) -> BackroomResult<bool> {
    let count: Option<i64> = db::table(QUOTAS_TABLE)
        .filter(quota_row(panel, actor.kind, &actor.id))
        .value("count")
        .await?;
    Ok(count.unwrap_or(0) >= limit)
}

pub(super) fn quota_row(panel: &str, kind: ActorKind, id: &str) -> db::Condition {
    col("panel").eq(panel.to_owned())
        & col("actor_kind").eq(kind.as_str())
        & col("actor_id").eq(id.to_owned())
        & col("name").eq("runs")
        & col("window_start").eq(0_i64)
}
