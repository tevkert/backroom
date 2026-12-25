//! Who may see a run, what each viewer sees of it, and run lists.

use super::*;

// --- Visibility and projection -------------------------------------------------------------------

/// Whether `actor` may see `run`: its requester (same kind and ID); human admins; and,
/// for a run born from an approval, humans holding one of its frozen approver roles; and
/// the person a delegated requester acts for, read-only. Non-humans see only their own runs.
pub fn can_view(rt: &PanelRuntime, actor: &Actor, run: &Run) -> bool {
    // Only in the actor's tenant; the admin widening is then every run of it.
    if !rt.tenant_of_actor(actor).sees(run.tenant.as_deref()) {
        return false;
    }
    if run.is_requester(actor) {
        return true;
    }
    if !actor.is_human() {
        return false;
    }
    rt.is_admin(actor)
        || (run.approval_id.is_some() && actor.has_any_role(&run.approver_roles()))
        || run.on_behalf_of.as_deref() == Some(actor.id.as_str())
}

pub(super) async fn load_visible(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<Run> {
    find_on(rt.id(), id)
        .await?
        .filter(|run| can_view(rt, &ctx.actor, run))
        .ok_or(BackroomError::NotFound)
}

/// [`get`], read from the primary: the reply to a write this request just made.
pub(super) async fn get_fresh(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<RunView> {
    let run = find_on_primary(rt.id(), id)
        .await?
        .filter(|run| can_view(rt, &ctx.actor, run))
        .ok_or(BackroomError::NotFound)?;
    project(rt, ctx, run, true).await
}

/// One run as `ctx`'s actor may see it (`404` when they may not).
///
/// # Errors
///
/// `404`, or the database's error.
pub async fn get(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<RunView> {
    let run = load_visible(rt, ctx, id).await?;
    project(rt, ctx, run, true).await
}

/// As [`get`], with the row the view was projected from (a waiting reader's baseline: one read,
/// so a change between two reads can't hide in the gap).
pub(crate) async fn get_with_row(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<(RunView, Run)> {
    let run = load_visible(rt, ctx, id).await?;
    let row = run.clone();
    Ok((project(rt, ctx, run, true).await?, row))
}

/// Whether `ctx`'s actor gets `run`'s stored output: its requester, currently passing
/// `authorize_action` with the read-only ceiling on both the stored and the current side effect,
/// and (for targeted actions) reading the key and still seeing every target in its `Get` ∩
/// action scope.
async fn entitled(ctx: &AdminContext, run: &Run, res: &dyn ErasedResource, action: &dyn ErasedAction) -> bool {
    run.is_requester(&ctx.actor)
        && entitled_to_output(
            ctx,
            run.tenant.as_deref(),
            run.side_effect,
            res,
            action,
            &run.target_ids(),
        )
        .await
}

/// The entitlement half of the stored-output rule, for a viewer already known to be the
/// requester (runs and approvals alike): `ctx`'s actor currently passes `authorize_action` for
/// `action`, with the read-only ceiling applied to both the stored execution's `side_effect` and
/// the current action, and (for a stored row that named targets, whatever the action's current
/// shape) reads the key and still finds every one of `target_ids` inside its current `Get` ∩
/// action scope (one key lookup). A built-in's targets are looked up in and out of the trash (a
/// restore moved them out of it).
pub(crate) async fn entitled_to_output(
    ctx: &AdminContext,
    tenant: Option<&str>,
    side_effect: SideEffect,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    target_ids: &[String],
) -> bool {
    // The requester still stands where the record was made.
    if !ctx.tenant().same_requester(tenant) {
        return false;
    }
    // A `page.{id}` owner's output answers only to whom the page and the
    // action still admit (the page preflight; the owner's `access` below decides the same).
    let Ok(rt) = ctx.runtime().await else {
        return false;
    };
    if crate::page_actions::preflight(&rt, ctx, res.slug(), action.name())
        .await
        .is_err()
    {
        return false;
    }
    if ctx.actor.is_read_only() && (side_effect != SideEffect::ReadOnly || action.side_effect() != SideEffect::ReadOnly)
    {
        return false;
    }
    let Ok(scope) = approvals::authorize_action(res, action, ctx).await else {
        return false;
    };
    // The stored shape decides: a row that named targets keeps its key and target checks even
    // after a deploy made the action standalone.
    if action.target() == ActionTarget::Standalone && target_ids.is_empty() {
        return true;
    }
    if !res
        .field(res.id_field())
        .is_some_and(|field| can_read_field(&ctx.actor, field))
    {
        return false;
    }
    let lookup = match action.builtin() {
        Some(_) => ctx.with_trashed(crate::context::Trashed::With),
        None => ctx.clone(),
    };
    let Ok(scope) = approvals::target_scope(res, &lookup, scope).await else {
        return false;
    };
    res.store()
        .get_many(&lookup, target_ids, scope, false)
        .await
        .is_ok_and(|rows| rows.iter().all(Option::is_some))
}

/// `run`'s sidecar on the approval it was born from.
pub(crate) fn link(run: &Run) -> RunLink {
    RunLink {
        id: run.id.clone(),
        status: run.status,
        progress: progress_of(run),
    }
}

fn progress_of(run: &Run) -> RunProgress {
    RunProgress {
        total: run.progress_total.and_then(|total| u64::try_from(total).ok()),
        done: u64::try_from(run.progress_done).unwrap_or(0),
        failed: u64::try_from(run.progress_failed).unwrap_or(0),
        skipped: u64::try_from(run.progress_skipped).unwrap_or(0),
    }
}

/// The only way a run leaves the kernel: `run` as `ctx`'s actor may see it. `detail`
/// projects one run (target IDs, outcomes, and stored output for the entitled requester); lists
/// get metadata only.
///
/// # Errors
///
/// The database's error.
pub async fn project(rt: &PanelRuntime, ctx: &AdminContext, run: Run, detail: bool) -> BackroomResult<RunView> {
    let viewer = &ctx.actor;
    let now = crate::clock::timestamp();
    let res = rt.resource(&run.resource_slug).map(AsRef::as_ref);
    let action = res.and_then(|res| res.action(&run.action_name)).map(AsRef::as_ref);
    let entitled = match (detail, res, action) {
        (true, Some(res), Some(action)) => entitled(ctx, &run, res, action).await,
        _ => false,
    };
    let stored_error = run.error();
    let outcomes = run.outcomes();
    let has_output = run.result_json.is_some()
        || run.note.is_some()
        || stored_error.as_ref().is_some_and(|error| error.message.is_some())
        || outcomes.failed.iter().any(|failed| failed.reason.is_some());
    let target_count = run.target_ids().len() as u64;

    // Keys the viewer may see: readable key field and inside its current `Get` scope.
    let mut target_ids = None;
    let mut shown_outcomes = None;
    let mut skips = Vec::new();
    if let (true, Some(res)) = (detail, res) {
        let keys_readable = !approvals::keys_hidden(rt, viewer, &run.resource_slug);
        let mut wanted: Vec<Value> = run
            .target_ids()
            .iter()
            .take(SHOWN_TARGETS)
            .map(|id| Value::String(id.clone()))
            .collect();
        wanted.extend(outcomes.failed.iter().map(|failed| Value::String(failed.id.clone())));
        wanted.extend(outcomes.skipped.iter().map(|skipped| Value::String(skipped.id.clone())));
        let visible = if keys_readable {
            enforce::visible_keys(res, ctx, &wanted).await
        } else {
            std::collections::BTreeSet::new()
        };
        target_ids = Some(
            run.target_ids()
                .iter()
                .take(SHOWN_TARGETS)
                .filter(|id| visible.contains(*id))
                .cloned()
                .collect::<Vec<_>>(),
        );
        let can_run_readable = action.is_some_and(|action| {
            action
                .can_run_columns()
                .iter()
                .all(|column| res.field(column).is_some_and(|field| can_read_field(viewer, field)))
        });
        let mut counts: BTreeMap<Option<String>, u64> = BTreeMap::new();
        let mut shown_skips = Vec::new();
        for skip in &outcomes.skipped {
            let shown_id = visible.contains(&skip.id);
            // `can_run` reasons need the `can_run` columns readable now, the requester's too.
            let reason_shown = shown_id && (skip.reason_code != "refused" || can_run_readable);
            let reason = if reason_shown { skip.reason.clone() } else { None };
            *counts.entry(reason.clone()).or_default() += 1;
            if shown_id {
                shown_skips.push(SkippedTarget {
                    id: skip.id.clone(),
                    reason_code: skip.reason_code.clone(),
                    reason,
                });
            }
        }
        let unlisted = u64::try_from(run.progress_skipped)
            .unwrap_or(0)
            .saturating_sub(outcomes.skipped.len() as u64);
        if unlisted > 0 {
            *counts.entry(None).or_default() += unlisted;
        }
        skips = counts
            .into_iter()
            .map(|(reason, count)| SkipCount { reason, count })
            .collect();
        let failed = outcomes
            .failed
            .iter()
            .filter(|failed| visible.contains(&failed.id))
            .map(|failed| FailedTarget {
                id: failed.id.clone(),
                reason: if entitled { failed.reason.clone() } else { None },
            })
            .collect();
        shown_outcomes = Some(RunOutcomes {
            failed,
            skipped: shown_skips,
        });
    }

    let result = match (entitled, &run.result_json) {
        (true, Some(text)) => Some(project_run_result(rt, ctx, text, &run.id, detail).await),
        _ => None,
    };
    // A stored result's rows of the run's resource hold file projections.
    let result = result.map(|mut result| {
        // An import's report and summary hold no file values: their keys are their own.
        if let Some(res) = rt.resource(&run.resource_slug)
            && !matches!(run.action_name.as_str(), crate::import::CHECK | crate::import::COMMIT)
        {
            crate::files::project_result(res.fields(), result.get_mut("data"));
        }
        // A check an older release stored says whether its commit was refused.
        if run.action_name == crate::import::CHECK
            && let Some(data) = result.get_mut("data").and_then(Value::as_object_mut)
        {
            data.remove("refused");
        }
        result
    });
    // The key goes with the message it keys, so it never reveals what the English
    // withholds.
    let error = stored_error.map(|error| match error.message {
        Some(_) if entitled => error,
        // Others read that it failed, not why.
        Some(_) if run.status == RunStatus::Failed => RunError {
            code: error.code,
            message: Some(msg!("run.error.failed").into()),
            key: Some("run.error.failed".to_owned()),
            params: None,
        },
        _ => RunError {
            code: error.code,
            message: None,
            key: None,
            params: None,
        },
    });
    let waiting = run.status == RunStatus::Queued && now.duration_since(run.queued_at).as_secs() > WAITING_AFTER;
    let can_cancel = !run.status.is_terminal() && may_cancel(rt, viewer, &run);
    // The frozen query: shown to viewers whose list validation accepts it.
    let (target_query, target_query_hidden) =
        approvals::query_view(rt, ctx, &run.resource_slug, run.target_query_json.as_deref()).await;
    // The viewer's own unread notice about this run (one run's page, people only).
    let notification_id = if detail {
        crate::notify::unread_run_notice(ctx, &run.id).await?
    } else {
        None
    };
    // Only where ids are shown: not in lists, nor to a viewer who can't read the key or sees
    // none of the targets.
    let target_ids_truncated =
        target_ids.as_ref().is_some_and(|ids| !ids.is_empty()) && target_count > SHOWN_TARGETS as u64;
    // The owner, in their session, sees a confirmation and who decided it; its requester sees the
    // request but not the decider.
    let owner_sees = ctx.in_verified_session() && run.on_behalf_of.as_deref() == Some(ctx.actor.id.as_str());
    let decider_shown = run.grant_kind != "confirmation" || owner_sees;
    let grant_shown = decider_shown || run.is_requester(&ctx.actor);
    Ok(RunView {
        id: run.id.clone(),
        resource: run.resource_slug.clone(),
        action: run.action_name.clone(),
        action_label: action.map_or_else(|| run.action_name.clone(), |action| action.label().to_owned()),
        status: run.status,
        progress: progress_of(&run),
        waiting_for_worker: waiting,
        requested_by: run.requested_by_id.clone(),
        requested_by_kind: run.requested_by_kind,
        // A confirmed run's request and decider show only to who may see the request.
        approval_id: run.approval_id.clone().filter(|_| grant_shown),
        approved_by: run.approved_by_id.clone().filter(|_| decider_shown),
        target_count,
        matched_count: run.matched_count.and_then(|count| u64::try_from(count).ok()),
        target_ids,
        target_ids_truncated,
        target_query,
        target_query_hidden,
        outcomes: shown_outcomes,
        outcomes_truncated: outcomes.truncated,
        skips,
        error,
        note: if entitled { run.note.clone() } else { None },
        result,
        result_withheld: detail && has_output && !entitled,
        notification_id,
        queued_at: run.queued_at,
        started_at: run.started_at,
        finished_at: run.finished_at,
        cancel_requested_at: run.cancel_requested_at,
        can_cancel,
    })
}

/// A stored result as its entitled requester sees it: the record link only if they may open it,
/// the `open` link filtered for them.
async fn project_result(rt: &PanelRuntime, ctx: &AdminContext, text: &str) -> Value {
    let mut stored: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let Some(object) = stored.as_object_mut() else {
        return Value::Null;
    };
    let visit = object
        .get("visit")
        .cloned()
        .and_then(|visit| serde_json::from_value::<crate::action::Visit>(visit).ok());
    let visit = approvals::visible_visit(rt, ctx, visit).await;
    object.insert("visit".to_owned(), serde_json::to_value(visit).unwrap_or(Value::Null));
    let open = match object
        .get("open")
        .cloned()
        .and_then(|open| serde_json::from_value::<crate::link::ResolvedOpen>(open).ok())
    {
        Some(open) => open.for_viewer(rt, ctx, true).await,
        None => None,
    };
    object.insert("open".to_owned(), serde_json::to_value(open).unwrap_or(Value::Null));
    crate::view::project_stored(rt, ctx, object).await;
    stored
}

/// [`project_result`] with run `id`'s stored artifact.
async fn project_run_result(rt: &PanelRuntime, ctx: &AdminContext, text: &str, id: &str, single: bool) -> Value {
    let mut stored = project_result(rt, ctx, text).await;
    if let Some(object) = stored.as_object_mut() {
        crate::files::artifacts::project(rt, ctx, object, id, single).await;
    }
    stored
}

/// The receipt a replay of run `run` answers: `queued` while it waits or runs, else its terminal
/// status, with the run as the caller may see it.
pub(crate) async fn replayed(rt: &PanelRuntime, ctx: &AdminContext, run: Run) -> BackroomResult<RunReceipt> {
    let status = if run.status.is_terminal() {
        run.status.as_str().to_owned()
    } else {
        "queued".to_owned()
    };
    let (id, queued_at) = (run.id.clone(), run.queued_at);
    let view = project(rt, ctx, run, true).await?;
    Ok(RunReceipt {
        status,
        run_id: id,
        queued_at,
        run: Some(Box::new(view)),
    })
}

// --- Lists ---------------------------------------------------------------------------------------

/// Which runs a list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunScope {
    /// The caller's own runs.
    #[default]
    Mine,
    /// Every run the caller may see.
    Visible,
}

/// A status filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StatusFilter {
    /// `queued` or `running`.
    Active,
    /// Any terminal status.
    Done,
    /// One status.
    Is(RunStatus),
}

impl StatusFilter {
    /// Parses `active`, `done`, or a status (`422` otherwise).
    ///
    /// # Errors
    ///
    /// `422` for anything else.
    pub fn parse(value: &str) -> BackroomResult<Self> {
        match value {
            "active" => Ok(Self::Active),
            "done" => Ok(Self::Done),
            other => RunStatus::parse(other)
                .map(Self::Is)
                .ok_or_else(|| BackroomError::invalid_field("status", "Use `active`, `done`, or a run status.")),
        }
    }
}

/// The run-list contract every surface shares.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunQuery {
    /// `mine` (default) or `visible`.
    pub scope: RunScope,
    /// A status filter.
    pub status: Option<StatusFilter>,
    /// One resource.
    pub resource: Option<String>,
    /// The page (from 1).
    pub page: u64,
    /// Rows per page (1–100).
    pub per_page: u64,
}

impl Default for RunQuery {
    fn default() -> Self {
        Self {
            scope: RunScope::Mine,
            status: None,
            resource: None,
            page: 1,
            per_page: 20,
        }
    }
}

/// A page of runs, newest first.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct RunPage {
    /// The runs (metadata only).
    pub data: Vec<RunView>,
    /// The page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Whether another page follows.
    pub has_more: bool,
}

const SCAN_BATCH: u64 = 200;

/// The runs `ctx`'s actor may see, newest first (`(queued_at, id)` order), metadata only.
///
/// # Errors
///
/// `422` for a page or `per_page` out of range, or the database's error.
pub async fn list(rt: &PanelRuntime, ctx: &AdminContext, query: RunQuery) -> BackroomResult<RunPage> {
    if query.page == 0 {
        return Err(BackroomError::invalid_field("page", "Pages start at 1."));
    }
    if !(1..=100).contains(&query.per_page) {
        return Err(BackroomError::invalid_field("per_page", "Use 1 to 100."));
    }
    let actor = &ctx.actor;
    let mine = col("requested_by_kind").eq(actor.kind.as_str()) & col("requested_by_id").eq(actor.id.clone());
    let mut condition = match query.scope {
        RunScope::Visible if actor.is_human() && rt.is_admin(actor) => col("id").is_not_null(),
        RunScope::Visible if actor.is_human() => {
            mine | col("approval_id").is_not_null() | col("on_behalf_of").eq(actor.id.clone())
        }
        _ => mine,
    };
    condition &= col("panel").eq(rt.id().to_owned());
    if let Some(sees) = rt.tenant_of(ctx).sees_condition() {
        condition &= sees;
    }
    match query.status {
        Some(StatusFilter::Active) => condition &= col("status").is_in(["queued", "running"]),
        Some(StatusFilter::Done) => condition &= col("status").is_in(RunStatus::TERMINAL),
        Some(StatusFilter::Is(status)) => condition &= col("status").eq(status.as_str()),
        None => {}
    }
    if let Some(resource) = &query.resource {
        condition &= col("resource_slug").eq(resource.clone());
    }
    let skip = (query.page - 1).saturating_mul(query.per_page);
    let take = query.per_page + 1;
    let mut found = Vec::new();
    let mut skipped = 0;
    let mut batch = 1;
    'scan: loop {
        let rows = Run::query()
            .filter(condition.clone())
            .order_by(Run::queued_at.desc())
            .order_by(Run::id.desc())
            .for_page(batch, SCAN_BATCH)
            .get()
            .await?
            .into_iter()
            .map(Run::checked)
            .collect::<BackroomResult<Vec<_>>>()?;
        let full = rows.len() as u64 == SCAN_BATCH;
        for run in rows {
            if !can_view(rt, actor, &run) {
                continue;
            }
            if skipped < skip {
                skipped += 1;
                continue;
            }
            found.push(run);
            if found.len() as u64 >= take {
                break 'scan;
            }
        }
        if !full {
            break;
        }
        batch += 1;
    }
    let has_more = found.len() as u64 > query.per_page;
    found.truncate(usize::try_from(query.per_page).unwrap_or(usize::MAX));
    let mut data = Vec::with_capacity(found.len());
    for run in found {
        data.push(project(rt, ctx, run, false).await?);
    }
    Ok(RunPage {
        data,
        page: query.page,
        per_page: query.per_page,
        has_more,
    })
}
