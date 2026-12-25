//! Listing approvals: the filters, the inbox, and the count of requests waiting for the viewer.

use super::*;

/// Filters for [`list`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApprovalFilter {
    /// Only this status (as of now: overdue pending requests are `expired`).
    pub status: Option<ApprovalStatus>,
    /// Only requests on this resource.
    pub resource: Option<String>,
    /// Only requests whose targets include this record of `resource`.
    pub record: Option<String>,
    /// At most this many, counted after every filter.
    pub limit: u64,
}

/// The inbox views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InboxView {
    /// Pending and not overdue, oldest first.
    Waiting,
    /// Decided (or overdue), newest first.
    History,
}

/// A page of the inbox (see [`inbox`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct InboxQuery {
    /// History only: one of the decided statuses.
    pub status: Option<ApprovalStatus>,
    /// Only requests on this resource.
    pub resource: Option<String>,
    /// Only requests whose targets include this record of `resource`.
    pub record: Option<String>,
    /// 1-based page.
    pub page: u64,
    /// Rows per page (1–100).
    pub per_page: u64,
}

/// One page of an inbox view.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct InboxPage {
    /// The requests.
    pub data: Vec<ApprovalView>,
    /// This page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Whether another visible request follows.
    pub has_more: bool,
}

/// Visible approvals matching `condition` and `keep`, in `(created_at, id)` order, skipping `skip`
/// and returning at most `take`: one query, paged in SQL. `condition` holds the whole
/// of `can_view` and the record filter ([`base_condition`]); the Rust check here is a backstop,
/// and a row it drops is a bug in that condition (logged, never refilled).
async fn scan(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    condition: laravel::db::Condition,
    ascending: bool,
    keep: impl Fn(&Approval) -> bool,
    skip: u64,
    take: u64,
) -> BackroomResult<Vec<Approval>> {
    // A page past what SQL can count is empty, not an overflow.
    if i64::try_from(skip).is_err() {
        return Ok(Vec::new());
    }
    let query = Approval::query().filter(condition);
    let query = if ascending {
        query.order_by(Approval::created_at.asc()).order_by(Approval::id.asc())
    } else {
        query
            .order_by(Approval::created_at.desc())
            .order_by(Approval::id.desc())
    };
    let rows = query.offset(skip).limit(take).get().await?;
    let total = rows.len();
    let found: Vec<Approval> = rows
        .into_iter()
        .filter(|approval| keep(approval) && can_view_in(rt, ctx, approval))
        .collect();
    if found.len() != total {
        tracing::warn!(
            dropped = total - found.len(),
            "backroom: the approvals query returned rows the visibility check refuses"
        );
    }
    Ok(found)
}

/// The SQL condition for what `ctx`'s actor may see, the whole of [`can_view`]: an
/// agent's or a service's own requests; everything for a human admin; else a human's own requests
/// and those naming one of their roles as approvers. Plus the resource, and the record among the
/// targets.
fn base_condition(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    resource: Option<&String>,
    record: Option<&String>,
) -> laravel::db::Condition {
    let actor = &ctx.actor;
    let own = Approval::requested_by_id.eq(&actor.id) & Approval::requested_by_kind.eq(actor.kind);
    // Org requests to admins, approvers and the requester's owner; a confirmation
    // request to its owner in a verified session only.
    let org = Approval::confirm_by_id.is_null();
    let confirms = ctx.in_verified_session().then(|| Approval::confirm_by_id.eq(&actor.id));
    let visible = if !actor.is_human() {
        Some(own)
    } else if rt.is_admin(actor) {
        Some(laravel::db::any([Some(own), Some(org), confirms].into_iter().flatten()))
    } else {
        let deciders = laravel::db::any(
            actor
                .roles
                .iter()
                .map(|role| Approval::approver_roles.json_contains(role.clone()))
                .chain(std::iter::once(Approval::on_behalf_of.eq(&actor.id))),
        );
        Some(laravel::db::any(
            [Some(own), Some(org & deciders), confirms].into_iter().flatten(),
        ))
    };
    laravel::db::all([
        Some(Approval::panel.eq(rt.id())),
        resource.map(|resource| Approval::resource_slug.eq(resource)),
        visible,
        record.map(|record| Approval::target_ids.json_contains(record.clone())),
        rt.tenant_of(ctx).sees_condition(),
    ])
}

fn on_record(approval: &Approval, record: Option<&String>) -> bool {
    record.is_none_or(|record| approval.target_ids.0.contains(record))
}

/// The SQL condition for "status as of now is `status`".
fn status_condition(status: ApprovalStatus, now: Timestamp) -> laravel::db::Condition {
    match status {
        ApprovalStatus::Pending => Approval::status.eq(ApprovalStatus::Pending) & Approval::expires_at.gt(now),
        ApprovalStatus::Expired => {
            Approval::status.eq(ApprovalStatus::Expired)
                | (Approval::status.eq(ApprovalStatus::Pending) & Approval::expires_at.le(now))
        }
        other => Approval::status.eq(other),
    }
}

/// The approvals `ctx`'s actor may see, newest first (the contract without a view).
pub async fn list(rt: &PanelRuntime, ctx: &AdminContext, filter: ApprovalFilter) -> BackroomResult<Vec<ApprovalView>> {
    check_record_filter(filter.resource.as_ref(), filter.record.as_ref())?;
    if filter.limit == 0 || !record_visible(rt, ctx, filter.resource.as_ref(), filter.record.as_ref()).await {
        return Ok(Vec::new());
    }
    let now = crate::clock::timestamp();
    let condition = laravel::db::all([
        Some(base_condition(
            rt,
            ctx,
            filter.resource.as_ref(),
            filter.record.as_ref(),
        )),
        filter.status.map(|status| status_condition(status, now)),
    ]);
    let record = filter.record.as_ref();
    let rows = scan(
        rt,
        ctx,
        condition,
        false,
        |approval| on_record(approval, record),
        0,
        filter.limit,
    )
    .await?;
    let mut approvals = Vec::with_capacity(rows.len());
    for approval in rows {
        approvals.push(present(rt, ctx, approval, Shown::List).await?);
    }
    Ok(approvals)
}

/// One page of the Waiting or History view.
///
/// # Errors
///
/// `422` for a status the view doesn't hold or `record` without `resource`; the database's error.
pub async fn inbox(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    view: InboxView,
    query: InboxQuery,
) -> BackroomResult<InboxPage> {
    check_record_filter(query.resource.as_ref(), query.record.as_ref())?;
    let now = crate::clock::timestamp();
    let decided = [
        ApprovalStatus::Executed,
        ApprovalStatus::Approved,
        ApprovalStatus::Rejected,
        ApprovalStatus::Failed,
        ApprovalStatus::Stale,
        ApprovalStatus::Expired,
        ApprovalStatus::Withdrawn,
    ];
    let status = match (view, query.status) {
        (InboxView::Waiting, None) => status_condition(ApprovalStatus::Pending, now),
        (InboxView::Waiting, Some(_)) => {
            return Err(BackroomError::invalid_field(
                "status",
                "The waiting view has no status filter.",
            ));
        }
        (InboxView::History, Some(status)) if decided.contains(&status) => status_condition(status, now),
        (InboxView::History, Some(_)) => {
            return Err(BackroomError::invalid_field(
                "status",
                "History holds executed, approved, rejected, failed, stale, expired, and withdrawn requests.",
            ));
        }
        (InboxView::History, None) => laravel::db::any(decided.map(|status| status_condition(status, now))),
    };
    let condition = laravel::db::all([
        Some(base_condition(rt, ctx, query.resource.as_ref(), query.record.as_ref())),
        Some(status),
    ]);
    let per_page = query.per_page.clamp(1, 100);
    let page = query.page.max(1);
    if !record_visible(rt, ctx, query.resource.as_ref(), query.record.as_ref()).await {
        return Ok(InboxPage {
            data: Vec::new(),
            page,
            per_page,
            has_more: false,
        });
    }
    let record = query.record.as_ref();
    let mut rows = scan(
        rt,
        ctx,
        condition,
        view == InboxView::Waiting,
        |approval| on_record(approval, record),
        (page - 1).saturating_mul(per_page),
        per_page + 1,
    )
    .await?;
    let has_more = rows.len() as u64 > per_page;
    rows.truncate(usize::try_from(per_page).unwrap_or(usize::MAX));
    let mut data = Vec::with_capacity(rows.len());
    for approval in rows {
        data.push(present(rt, ctx, approval, Shown::List).await?);
    }
    Ok(InboxPage {
        data,
        page,
        per_page,
        has_more,
    })
}

/// Whether `ctx`'s actor can see any request on this panel (any status or age): one
/// row under the visibility condition, re-checked like every read.
pub(crate) async fn any_visible(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<bool> {
    let rows = scan(rt, ctx, base_condition(rt, ctx, None, None), false, |_| true, 0, 1).await?;
    Ok(!rows.is_empty())
}

/// How many unexpired pending requests `ctx`'s actor could decide right now (the SPA's badge).
pub async fn waiting_count(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<u64> {
    Ok(waiting(rt, ctx).await?.0)
}

/// How many unexpired pending requests `ctx`'s actor could decide right now, and when the oldest
/// was made.
pub(crate) async fn waiting(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<(u64, Option<Timestamp>)> {
    let actor = &ctx.actor;
    // Nothing to decide, so nothing is read (`ensure_decider` refuses every row while
    // impersonating).
    // A person's pending confirmations count in their verified session, roles or not.
    let confirms = ctx.in_verified_session();
    if actor.kind != ActorKind::Human
        || actor.is_read_only()
        || (actor.roles.is_empty() && !confirms)
        || ctx.impersonating().is_some()
    {
        return Ok((0, None));
    }
    // The decider half of `can_view` in SQL: one of the actor's roles approves it, and (unless
    // self-approval is on) it isn't their own or their agent's; or it is theirs to confirm.
    let roles = laravel::db::any(
        actor
            .roles
            .iter()
            .map(|role| Approval::approver_roles.json_contains(role.clone())),
    );
    let not_own = (!rt.allows_self_approval()).then(|| {
        (Approval::requested_by_id.ne(&actor.id) | Approval::requested_by_kind.ne(ActorKind::Human))
            & (Approval::on_behalf_of.is_null() | Approval::on_behalf_of.ne(&actor.id))
    });
    let org = laravel::db::all([Some(Approval::confirm_by_id.is_null() & roles), not_own]);
    let roles = laravel::db::any(
        [Some(org), confirms.then(|| Approval::confirm_by_id.eq(&actor.id))]
            .into_iter()
            .flatten(),
    );
    let pending = Approval::query()
        .filter(laravel::db::all([
            Some(Approval::panel.eq(rt.id())),
            Some(Approval::status.eq(ApprovalStatus::Pending) & Approval::expires_at.gt(crate::clock::timestamp())),
            Some(roles),
            // An approver role in another tenant decides nothing here.
            rt.tenant_of(ctx).sees_condition(),
        ]))
        .get()
        .await?;
    // `ensure_decider` reads the frozen keys' visibility, so it is awaited per row.
    let mut decidable: Vec<&Approval> = Vec::new();
    for approval in &pending {
        if ensure_decider(rt, ctx, approval).await.is_ok() {
            decidable.push(approval);
        }
    }
    let oldest = decidable.iter().map(|approval| approval.created_at).min();
    Ok((decidable.len() as u64, oldest))
}
