//! One approval: who may see it, and the view of it each viewer gets.

use super::*;

/// Loads an approval of the default panel by ID, without visibility checks.
pub async fn find(id: &str) -> BackroomResult<Option<Approval>> {
    find_on(&crate::panels::default_panel_id().await, id).await
}

/// Loads an approval of `panel` by ID, without visibility checks.
pub async fn find_on(panel: &str, id: &str) -> BackroomResult<Option<Approval>> {
    Ok(Approval::query()
        .filter(Approval::id.eq(id) & Approval::panel.eq(panel))
        .first()
        .await?)
}

/// Loads an approval by ID in any panel: for rows a caller already reached through its panel.
/// Reads the primary: every caller has just tried a conditional update of the row and must see
/// where it stands now, which a read replica may not have yet. Today's callers mostly run inside
/// the decision's transaction, which reads the primary anyway; the lookup doesn't rely on that.
pub(super) async fn find_any(id: &str) -> BackroomResult<Option<Approval>> {
    Ok(any_query(id).first().await?)
}

fn any_query(id: &str) -> laravel::db::Builder<Approval> {
    Approval::query().filter(Approval::id.eq(id)).use_write_connection()
}

/// Whether `actor` may see `approval`: its requester (same kind and ID), and **humans** who are
/// admins or hold one of its approver roles. Agents and services see only their own requests,
/// whatever their roles (the same ownership rule as for runs).
///
/// The person a delegated requester acts for also sees an org request, read-only. A
/// confirmation request is its requester's here; its owner sees it only in a verified session
/// (`can_view_in`).
pub fn can_view(rt: &PanelRuntime, actor: &Actor, approval: &Approval) -> bool {
    // Only in the actor's tenant; the admin branch is then every request of it.
    rt.tenant_of_actor(actor).sees(approval.tenant.as_deref())
        && (is_requester(actor, approval)
            || (approval.confirm_by_id.is_none()
                && actor.is_human()
                && (rt.is_admin(actor)
                    || actor.has_any_role(&approval.approver_roles.0)
                    || approval.on_behalf_of.as_deref() == Some(actor.id.as_str()))))
}

/// [`can_view`] for `ctx`: also a confirmation request to its owner, in the owner's verified
/// session that isn't impersonating.
pub(crate) fn can_view_in(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> bool {
    can_view(rt, &ctx.actor, approval) || is_confirmer(rt, ctx, approval)
}

/// Whether `ctx` is the verified session of the person who confirms `approval`.
fn is_confirmer(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> bool {
    approval.confirm_by_id.as_deref() == Some(ctx.actor.id.as_str())
        && ctx.in_verified_session()
        && rt.tenant_of_actor(&ctx.actor).sees(approval.tenant.as_deref())
}

/// One stored approval, if `ctx`'s actor may see it (`404` otherwise). Decisions check this
/// stored row, not the presented one.
pub(super) async fn load_visible(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<Approval> {
    find_on(rt.id(), id)
        .await?
        .filter(|approval| can_view_in(rt, ctx, approval))
        .ok_or(BackroomError::NotFound)
}

/// [`find_on`], read from the primary: for a row the caller has just written or claimed (a
/// decision's reply, a keyed request's replay), which a read replica may not have yet.
pub(crate) async fn find_on_primary(panel: &str, id: &str) -> BackroomResult<Option<Approval>> {
    Ok(Approval::query()
        .filter(Approval::id.eq(id) & Approval::panel.eq(panel))
        .use_write_connection()
        .first()
        .await?)
}

/// [`load_visible`], read from the primary: for the reply to a decision this request just made,
/// which a read replica may not have yet.
async fn load_visible_fresh(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<Approval> {
    find_on_primary(rt.id(), id)
        .await?
        .filter(|approval| can_view_in(rt, ctx, approval))
        .ok_or(BackroomError::NotFound)
}

/// [`get`], read from the primary: a rejection's reply.
pub(super) async fn get_fresh(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<ApprovalView> {
    let approval = load_visible_fresh(rt, ctx, id).await?;
    present(rt, ctx, approval, Shown::One).await
}

/// Input file `file_id` of pending request `id`, as `ctx`'s actor (who may see the request)
/// may inspect it before deciding, with the input's name for the audit. Every refusal is `404`.
///
/// # Errors
///
/// `404` as above; the database's error.
pub(crate) async fn input_file(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    file_id: &str,
) -> BackroomResult<(crate::files::serve::Located, String)> {
    crate::files::dest::ready(rt).await?;
    let approval = load_visible(rt, ctx, id).await?;
    if approval.status != ApprovalStatus::Pending || overdue(&approval, crate::clock::timestamp()) {
        return Err(BackroomError::NotFound);
    }
    let res = rt.resource(&approval.resource_slug).ok_or(BackroomError::NotFound)?;
    let action = res.action(&approval.action_name).ok_or(BackroomError::NotFound)?;
    let input = crate::files::action_upload::sealed_files(action.as_ref(), &approval.input)
        .into_iter()
        .find(|(_, file)| file == file_id)
        .map(|(target, _)| target)
        .ok_or(BackroomError::NotFound)?;
    let (disk, key, name, _) = crate::files::action_upload::approval_input(
        rt,
        res.as_ref(),
        action.as_ref(),
        &approval.id,
        &approval.input,
        file_id,
    )
    .await?
    .ok_or(BackroomError::NotFound)?;
    let input = input.rsplit('.').next().unwrap_or_default().to_owned();
    Ok((
        crate::files::serve::Located {
            disk,
            key,
            binding: crate::files::serve::Binding::Managed {
                name,
                content_type: crate::files::serve::OCTET_STREAM.to_owned(),
            },
        },
        input,
    ))
}

/// The resource a stored request is about (`None` when there's no such request),
/// whoever may see it.
pub(crate) async fn slug_of(panel: &str, id: &str) -> BackroomResult<Option<String>> {
    Ok(Approval::query()
        .filter(Approval::id.eq(id) & Approval::panel.eq(panel))
        .first()
        .await?
        .map(|approval| approval.resource_slug))
}

/// One approval as `ctx`'s actor sees it (`404` when they may not).
pub async fn get(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<ApprovalView> {
    let approval = load_visible(rt, ctx, id).await?;
    present(rt, ctx, approval, Shown::One).await
}

/// Where a request came from: its surface and trace, and the token's name (for token managers and
/// the token's own actor). The surface and trace are stored with the request, so they outlive its
/// audit row; a request from a release that didn't store them reads its `approval.requested` audit
/// row, and answers `None` once that is pruned.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "Where a request came from."))]
#[non_exhaustive]
pub struct Provenance {
    /// The surface it arrived through.
    pub surface: Option<Surface>,
    /// The request's trace ID.
    pub trace_id: Option<String>,
    /// The requester's token name.
    pub token_name: Option<String>,
}

/// How a decided request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "How a decided request ended (`backroom::approvals::DecisionKind`).")
)]
#[non_exhaustive]
pub enum DecisionKind {
    /// Approved and ran.
    Approved,
    /// A person rejected it.
    Rejected,
    /// Approved, then refused on re-verification.
    Refused,
    /// The targets changed after the request.
    Stale,
    /// Approved, but the action failed.
    Failed,
    /// Nobody decided in time.
    Expired,
    /// Taken back before anyone decided. The view doesn't say by whom: the audit log does.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Taken back before anyone decided.")
    )]
    Withdrawn,
}

/// Whether the viewer may decide, and why not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct Decision {
    /// The viewer may approve or reject it now.
    pub can_decide: bool,
    /// Why not, in a sentence (`None` when they can, or when it's decided).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Why not."))]
    pub reason: Option<String>,
    /// Which reason it is (`expired`, `not_human`, `read_only`, `role`, `self`, `sight`),
    /// for clients that word it themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Which reason it is (`expired`, `not_human`, `read_only`, `role`, `self`, `sight`).")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub reason_code: Option<&'static str>,
}

/// An approval as one viewer sees it: its fields (status as of now, previews projected for the
/// viewer) plus who decided, how it ended, where it came from, and what the viewer may do.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "An approval as one viewer sees it (`backroom::approvals::ApprovalView`, with the stored\n`Approval`'s serialized fields inline)."
    )
)]
#[non_exhaustive]
pub struct ApprovalView {
    /// The approval.
    #[serde(flatten)]
    pub approval: Approval,
    /// Where it came from.
    pub provenance: Provenance,
    /// Who decided it.
    pub decided_by_id: Option<String>,
    /// How it ended (`None` while pending).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "How it ended (`null` while pending).")
    )]
    pub decision_kind: Option<DecisionKind>,
    /// What the viewer may do.
    pub decision: Decision,
    /// The viewer may take the request back now (see [`withdraw`](super::withdraw)).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The viewer may take the request back now.")
    )]
    pub can_withdraw: bool,
    /// How many targets it names (`target_ids` shows at most 100 of them).
    #[cfg_attr(feature = "wire-contract", schemars(description = "How many targets it names."))]
    pub target_count: u64,
    /// How many of its first 100 targets the viewer sees now, also one that may not read their keys.
    #[serde(skip)]
    pub(crate) targets_in_sight: usize,
    /// More targets than `target_ids` shows.
    pub target_ids_truncated: bool,
    /// The frozen list query of an "all matching" request, for viewers who may list it.
    pub target_query: Option<super::TargetQuery>,
    /// It has a query the viewer may not see.
    pub target_query_hidden: bool,
    /// A stored result exists that this view doesn't carry.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "A stored result exists that this view doesn't carry.")
    )]
    pub result_withheld: bool,
    /// The run it handed off to, for viewers who may see that run.
    pub run: Option<crate::runs::RunLink>,
    /// `decision_reason`'s key and params when the kernel worded it for this view (a
    /// generic refusal, a withheld failure).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "`decision_reason`'s message key and params, when the kernel worded it for this view.")
    )]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "Option<crate::wire::errors::MessageRef>")
    )]
    pub decision_reason_i18n: Option<Value>,
    /// How many targets the request named when some couldn't run (or an "all matching" query
    /// matched); `target_count` of them will run.
    pub matched_count: Option<u64>,
    /// The targets frozen out at the request (an action that skips what it can't run), counted by
    /// the reason this viewer may see (`null` otherwise).
    pub skips: Vec<crate::runs::SkipCount>,
    /// Those of them this viewer may open now, each with why when the viewer may read it.
    pub rejected: Vec<crate::runs::SkippedTarget>,
    /// The action's label as the app declares it now (`None`: the app no longer has the action).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The action's label now (`null`: the app no longer has the action).")
    )]
    pub action_label: Option<String>,
    /// What the action does, in the app's words now, for a viewer who may not run it either.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The action's description now, also for a viewer who can't run it.")
    )]
    pub action_description: Option<String>,
    /// The targets whose values, as this viewer sees them, changed since the request. Read with a
    /// single pending request that names its records; `None` when it wasn't compared.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "The targets whose values, as this viewer sees them, changed since the request (`null`: not\ncompared). Only a single read of a pending request compares them."
        )
    )]
    pub changed_since: Option<Vec<ChangedTarget>>,
}

/// A target of a pending request that changed since it was requested, as one viewer sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A target that changed since it was requested, as this viewer sees it.")
)]
#[non_exhaustive]
pub struct ChangedTarget {
    /// The record.
    pub id: String,
    /// The fields whose values differ, by name.
    pub fields: Vec<String>,
}

/// The names of the fields whose values differ between `before` (a stored snapshot) and `now` (the
/// record), both as one viewer may see them. Only what both sides hold counts: a field declared or
/// unmasked since the request has no earlier value to compare with. A masked value never counts.
fn changed_fields(fields: &[crate::schema::FieldDef], before: &Value, now: &Value) -> Vec<String> {
    let (Some(before), Some(now)) = (before.as_object(), now.as_object()) else {
        return Vec::new();
    };
    let masked = |value: &Value| value.as_str() == Some(audit::REDACTED);
    let same = |kind: &FieldType, before: &Value, now: &Value| {
        before == now
            || (*kind == FieldType::Decimal
                && before.as_str().zip(now.as_str()).is_some_and(|(before, now)| {
                    let (before, now) = (canonical_decimal(before), canonical_decimal(now));
                    before.is_some() && before == now
                }))
    };
    fields
        .iter()
        .filter(|field| !field.computed && !field.is_relation_derived())
        .filter(|field| {
            before
                .get(&field.name)
                .zip(now.get(&field.name))
                .is_some_and(|(before, now)| !masked(before) && !masked(now) && !same(&field.kind, before, now))
        })
        .map(|field| field.name.clone())
        .collect()
}

impl std::ops::Deref for ApprovalView {
    type Target = Approval;

    fn deref(&self) -> &Approval {
        &self.approval
    }
}

/// A refusal without its details (they name records the viewer may not see): "It was no longer allowed when it was approved.", with
/// how many records it refused when it refused some.
pub(super) fn generic_refusal(refused: usize) -> crate::i18n::Text {
    match refused {
        0 => msg!("refusal.no_longer_allowed"),
        count => msg!("refusal.no_longer_allowed_records", count = count),
    }
}

/// Whether `ctx`'s actor may see every one of `ids`: the key field readable and each record inside
/// its current `Get` scope (one key lookup).
pub(super) async fn all_visible(res: &dyn ErasedResource, ctx: &AdminContext, ids: &[String]) -> bool {
    if ids.is_empty() {
        return true;
    }
    if keys_hidden_in(res, &ctx.actor) {
        return false;
    }
    let keys: Vec<Value> = ids.iter().cloned().map(Value::String).collect();
    let visible = enforce::visible_keys(res, ctx, &keys).await;
    ids.iter().all(|id| visible.contains(id))
}
const FAILED: &str = "It failed when it ran.";
const EXPIRED: &str = "This request has expired. Nothing ran.";

/// Whether a request stored as pending is past its deadline (expired for every read).
fn overdue(approval: &Approval, now: Timestamp) -> bool {
    approval.status == ApprovalStatus::Pending && approval.expires_at <= now
}

/// How `approval` ended, from its stored state.
fn decision_kind(approval: &Approval, now: Timestamp) -> Option<DecisionKind> {
    match approval.status {
        ApprovalStatus::Pending if overdue(approval, now) => Some(DecisionKind::Expired),
        ApprovalStatus::Pending | ApprovalStatus::Executing => None,
        ApprovalStatus::Executed | ApprovalStatus::Approved => Some(DecisionKind::Approved),
        ApprovalStatus::Rejected if approval.approved_by_id.is_some() => Some(DecisionKind::Refused),
        ApprovalStatus::Rejected => Some(DecisionKind::Rejected),
        ApprovalStatus::Stale => Some(DecisionKind::Stale),
        ApprovalStatus::Failed => Some(DecisionKind::Failed),
        ApprovalStatus::Expired => Some(DecisionKind::Expired),
        ApprovalStatus::Withdrawn => Some(DecisionKind::Withdrawn),
    }
}

/// Whether `actor` is the one who asked: the same id **and** kind (an agent token may carry a
/// person's id).
fn is_requester(actor: &Actor, approval: &Approval) -> bool {
    actor.id == approval.requested_by_id && actor.kind == approval.requested_by_kind
}

/// Whether `viewer` may see a refusal derived from `columns` (the `can_run` columns it was computed
/// from): only for a `can_run` refusal over columns it may all read *now*, the requester included.
/// A refusal that names records also needs their key readable and each of them
/// visible: the callers check that, from the records it refused (none: no key needed).
pub(crate) fn sees_refusal_from(rt: &PanelRuntime, viewer: &Actor, approval: &Approval, columns: &[String]) -> bool {
    let Some(res) = rt.resource(&approval.resource_slug) else {
        return false;
    };
    !columns.is_empty()
        && columns
            .iter()
            .all(|column| res.field(column).is_some_and(|field| can_read_field(viewer, field)))
}

/// [`sees_refusal_from`] with the columns stored when the request was refused (none for older
/// rows and for policy refusals, so only the requester sees those).
fn sees_refusal(rt: &PanelRuntime, viewer: &Actor, approval: &Approval) -> bool {
    let columns: Vec<String> = approval
        .result
        .as_ref()
        .and_then(|result| result.get("refusal_columns"))
        .and_then(|columns| serde_json::from_value(columns.clone()).ok())
        .unwrap_or_default();
    sees_refusal_from(rt, viewer, approval, &columns)
}

/// The keys an executed result's `outcomes` lists as rejected, `None` without outcomes.
fn ran_rejected(result: Option<&Value>) -> Option<std::collections::BTreeSet<String>> {
    let rejected = result?.get("outcomes")?.get("rejected")?.as_array()?;
    Some(
        rejected
            .iter()
            .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect(),
    )
}

/// Why a request made before its action ran in the background isn't handed off to a run.
pub(super) const PRE_QUEUE: &str = "This was requested before this action ran in the background; request it again.";

/// The per-target hashes frozen at a request (`target_hashes_json`), only when they decode and
/// cover every one of `ids`; `None` otherwise (absent, unreadable, or partial), which an approved
/// run treats as every target changed (fail closed).
pub(crate) fn frozen_hashes(
    stored: Option<&str>,
    ids: &[String],
) -> Option<std::collections::BTreeMap<String, String>> {
    let hashes: std::collections::BTreeMap<String, String> = serde_json::from_str(stored?).ok()?;
    ids.iter().all(|id| hashes.contains_key(id)).then_some(hashes)
}

/// The hash of the targets' state (`target_etag`): the unprojected rows with each `Decimal` field
/// in its [`canonical_decimal`] spelling, so the hash depends on the values, not on how the
/// framework prints them.
pub(crate) fn target_hash(res: &dyn ErasedResource, rows: &[Value]) -> String {
    let decimals: Vec<String> = res
        .fields()
        .iter()
        .filter(|field| field.kind == FieldType::Decimal)
        .map(|field| field.name.clone())
        .collect();
    let rows: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut row = row.clone();
            if let Some(row) = row.as_object_mut() {
                for name in &decimals {
                    if let Some(Value::String(text)) = row.get_mut(name)
                        && let Some(canonical) = canonical_decimal(text)
                    {
                        *text = canonical;
                    }
                }
            }
            row
        })
        .collect();
    canonical_hash(&Value::Array(rows))
}

/// Whether `viewer` must not see the record keys of `slug`: any viewer (people included) that may
/// not read the resource's key field.
pub(crate) fn keys_hidden(rt: &PanelRuntime, viewer: &Actor, slug: &str) -> bool {
    rt.resource(slug).is_none_or(|res| keys_hidden_in(res.as_ref(), viewer))
}

/// [`keys_hidden`] for a resource in hand.
fn keys_hidden_in(res: &dyn ErasedResource, viewer: &Actor) -> bool {
    res.field(res.id_field())
        .is_none_or(|field| !can_read_field(viewer, field))
}

/// `422` for `record` without `resource`.
pub(super) fn check_record_filter(resource: Option<&String>, record: Option<&String>) -> BackroomResult<()> {
    match (resource, record) {
        (None, Some(_)) => Err(BackroomError::invalid_field("record", "Give `resource` with `record`.")),
        _ => Ok(()),
    }
}

/// Whether the `record` filter may match anything for `ctx`'s actor: only a record it may see now
/// (key readable, inside its current `Get` scope). Any other key, an unreadable key field
/// included, matches nothing, exactly like a record without requests, so the filter never tells
/// which records have them.
pub(super) async fn record_visible(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    resource: Option<&String>,
    record: Option<&String>,
) -> bool {
    let (Some(resource), Some(record)) = (resource, record) else {
        return true;
    };
    match rt.resource(resource) {
        Some(res) => all_visible(res.as_ref(), ctx, std::slice::from_ref(record)).await,
        None => false,
    }
}

/// A failure as the approve reply states it, to every decider (the requester included, like
/// [`Shown::Reply`]): its code, never its message or fields. An entitled requester reads those
/// from `GET /approvals/{id}`.
pub(super) fn masked(error: BackroomError) -> BackroomError {
    match error {
        // A 422 with paths is masked the same way.
        BackroomError::Validation { .. } | BackroomError::ValidationPaths(_) => BackroomError::Validation {
            message: FAILED.into(),
            fields: std::collections::BTreeMap::new(),
        },
        BackroomError::Forbidden(_) | BackroomError::ForbiddenFields { .. } => BackroomError::Forbidden(FAILED.into()),
        BackroomError::Conflict(_) => BackroomError::Conflict(FAILED.into()),
        BackroomError::Gone(_) => BackroomError::Gone(FAILED.into()),
        other => other,
    }
}

/// Why `ctx`'s actor can't decide `approval` (as stored), in a sentence.
fn why_not(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    approval: &Approval,
    now: Timestamp,
) -> Option<(String, &'static str)> {
    if approval.status == ApprovalStatus::Expired || overdue(approval, now) {
        return Some((EXPIRED.to_owned(), "expired"));
    }
    if approval.status != ApprovalStatus::Pending {
        return None;
    }
    // Never while impersonating.
    if ctx.impersonating().is_some() {
        return Some((
            "You can't decide while viewing as someone else.".to_owned(),
            "impersonating",
        ));
    }
    decider_problem(rt, ctx, approval).map(|problem| match problem {
        DeciderProblem::NotAPerson => ("Only people can decide.".to_owned(), "not_human"),
        DeciderProblem::ReadOnly => ("Read-only sessions can't decide.".to_owned(), "read_only"),
        DeciderProblem::MissingRole => {
            let roles: Vec<String> = approval.approver_roles.iter().map(|role| title_case(role)).collect();
            (format!("Needs {}.", roles.join(" or ")), "role")
        }
        DeciderProblem::OwnRequest => ("You asked for this; another approver must decide.".to_owned(), "self"),
        DeciderProblem::NotOwner => (
            "Only the person the agent acts for confirms this.".to_owned(),
            "not_owner",
        ),
        DeciderProblem::NotSession => ("Confirm this signed in to the panel yourself.".to_owned(), "session"),
    })
}

/// Why `ctx`'s actor may not take `approval` back, whatever its status, for a request it may see.
/// Its requester may, and the person a delegated requester acts for may stop a request that waits
/// for an approver (one that waits for that person they decline). Nothing else counts: someone who
/// lost sight of the records can still stop their own request about them.
pub(super) fn withdraw_problem(ctx: &AdminContext, approval: &Approval) -> Option<crate::i18n::Text> {
    let actor = &ctx.actor;
    if ctx.impersonating().is_some() {
        return Some(msg!("impersonation.not_allowed"));
    }
    if actor.is_read_only() {
        return Some(ctx.read_only_refusal(msg!("refusal.read_only_withdraw")));
    }
    let owner = actor.is_human()
        && approval.confirm_by_id.is_none()
        && approval.on_behalf_of.as_deref() == Some(actor.id.as_str());
    (!is_requester(actor, approval) && !owner).then(|| msg!("refusal.withdraw"))
}

/// Why `actor` may not decide `approval`, whatever its status.
pub(super) enum DeciderProblem {
    NotAPerson,
    ReadOnly,
    MissingRole,
    OwnRequest,
    /// A confirmation request, and not its owner.
    NotOwner,
    /// Its owner, but not in a verified session.
    NotSession,
}

pub(super) fn decider_problem(rt: &PanelRuntime, ctx: &AdminContext, approval: &Approval) -> Option<DeciderProblem> {
    let actor = &ctx.actor;
    if actor.kind != ActorKind::Human {
        Some(DeciderProblem::NotAPerson)
    } else if actor.is_read_only() {
        Some(DeciderProblem::ReadOnly)
    } else if let Some(owner) = &approval.confirm_by_id {
        // Only the owner confirms, in their own verified session.
        if *owner != actor.id {
            Some(DeciderProblem::NotOwner)
        } else if !ctx.in_verified_session() {
            Some(DeciderProblem::NotSession)
        } else {
            None
        }
    } else if !actor.has_any_role(&approval.approver_roles) {
        Some(DeciderProblem::MissingRole)
    } else if (is_requester(actor, approval) || approval.on_behalf_of.as_deref() == Some(actor.id.as_str()))
        && !rt.allows_self_approval()
    {
        Some(DeciderProblem::OwnRequest)
    } else {
        None
    }
}

fn title_case(role: &str) -> String {
    let words: Vec<String> = role
        .split(['_', '-'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        })
        .collect();
    words.join(" ")
}

/// Where a view of an approval is shown: what its stored output may be checked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    /// A single read (`GET /approvals/{id}`): the one place the requester's entitlement to the
    /// stored output is checked (one key lookup).
    One,
    /// A list or the inbox: never checked per row, so stored output is withheld.
    List,
    /// The approve or reject reply: never a free-form result.
    Reply,
}

/// The approval as `ctx`'s actor may see it: status as of now, preview rows and planned changes
/// only with fields the actor may read, machine messages only for those who may see them, the
/// stored output only for its entitled requester, at most 100 target IDs, and the run
/// it handed off to for viewers of that run.
pub(super) async fn present(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    mut approval: Approval,
    shown_in: Shown,
) -> BackroomResult<ApprovalView> {
    let actor = &ctx.actor;
    let now = crate::clock::timestamp();
    let kind = decision_kind(&approval, now);
    let mut decision = match why_not(rt, ctx, &approval, now) {
        None if approval.status == ApprovalStatus::Pending => Decision {
            can_decide: true,
            reason: None,
            reason_code: None,
        },
        reason => Decision {
            can_decide: false,
            reason_code: reason.as_ref().map(|(_, code)| *code),
            reason: reason.map(|(reason, _)| reason),
        },
    };
    // --- An approver without full sight of the frozen keys can't decide.
    if decision.can_decide && !Box::pin(crate::relations::approval::may_decide(rt, ctx, &approval)).await? {
        decision = Decision {
            can_decide: false,
            reason: Some(crate::relations::approval::CANT_DECIDE.to_owned()),
            reason_code: Some("sight"),
        };
    }
    let decided_by_id = match kind {
        Some(DecisionKind::Rejected) => audit::AuditLog::query()
            .filter(
                // The slug leads the only index that holds the record's ID.
                audit::AuditLog::resource_slug.eq(&approval.resource_slug)
                    & audit::AuditLog::panel.eq(rt.id())
                    & audit::AuditLog::event.eq("approval.rejected")
                    & audit::AuditLog::record_id.eq(&approval.id),
            )
            .first()
            .await?
            .map(|row| row.actor_id),
        Some(DecisionKind::Expired | DecisionKind::Withdrawn) | None => None,
        Some(_) => approval.approved_by_id.clone(),
    };
    // Only a request from before approvals stored their own origin needs the audit log for it.
    let requested = if approval.surface.is_none() || approval.trace_id.is_none() {
        audit::AuditLog::query()
            .filter(
                audit::AuditLog::resource_slug.eq(&approval.resource_slug)
                    & audit::AuditLog::panel.eq(rt.id())
                    & audit::AuditLog::event.eq("approval.requested")
                    & audit::AuditLog::record_id.eq(&approval.id),
            )
            .first()
            .await?
    } else {
        None
    };
    let token_name = match &approval.requested_token_id {
        Some(token_id) => tokens::find_on(rt.id(), token_id)
            .await?
            // No token names while impersonating (a widened target may see them).
            .filter(|_| ctx.impersonating().is_none())
            .filter(|token| {
                (tokens::can_manage_tokens(actor, rt.admin_roles()) && tokens::visible(ctx, token))
                    || (token.actor_id == actor.id && token.actor_kind == actor.kind)
                    // The person a delegated token acts for knows its name.
                    || (actor.is_human() && token.on_behalf_of.as_deref() == Some(actor.id.as_str()))
            })
            .map(|token| token.name),
        None => None,
    };
    let provenance = Provenance {
        surface: approval.surface.or_else(|| requested.as_ref().map(|row| row.surface)),
        trace_id: approval.trace_id.clone().or_else(|| requested.map(|row| row.trace_id)),
        token_name,
    };
    if overdue(&approval, now) {
        approval.status = ApprovalStatus::Expired;
    }
    let res = rt.resource(&approval.resource_slug).map(AsRef::as_ref);
    let keys_readable = !keys_hidden(rt, actor, &approval.resource_slug);
    let refused: Option<Vec<String>> = approval
        .result
        .as_ref()
        .and_then(|result| result.get("refused_ids"))
        .and_then(|ids| serde_json::from_value(ids.clone()).ok());
    // The targets frozen out when it was requested (never sent as stored: projected below).
    let frozen_out: Vec<crate::runs::SkippedTarget> = approval
        .diff_preview
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|preview| preview.remove("rejected"))
        .and_then(|rejected| serde_json::from_value(rejected).ok())
        .unwrap_or_default();
    let matched_count = approval
        .diff_preview
        .as_ref()
        .and_then(|preview| preview.get("matched"))
        .and_then(Value::as_u64);
    // The records the viewer may open now, among the first 100 targets (the only ones ever shown)
    // and the refused ones: one key lookup.
    let current = match res {
        Some(res) => {
            let shown_targets = || approval.target_ids.iter().take(MAX_TARGETS);
            let mut keys: Vec<Value> = shown_targets().cloned().map(Value::String).collect();
            for id in refused
                .iter()
                .flatten()
                .chain(frozen_out.iter().map(|target| &target.id))
            {
                if !shown_targets().any(|target| target == id) {
                    keys.push(Value::String(id.clone()));
                }
            }
            enforce::visible_rows(res, ctx, &keys).await
        }
        None => None,
    };
    let visible: std::collections::BTreeSet<String> = current.iter().flat_map(|rows| rows.keys().cloned()).collect();
    let mut changed_since = None;
    // Stored free-form output (an executed result, a failure's message): only its requester, on a
    // single read, while it is still entitled to the action's output.
    let requester = is_requester(actor, &approval);
    // An action that skips what it can't run: its output came from the targets that ran, so
    // only they decide the entitlement.
    let ran: Vec<String> = match ran_rejected(approval.result.as_ref()) {
        Some(rejected) => approval
            .target_ids
            .iter()
            .filter(|id| !rejected.contains(*id))
            .cloned()
            .collect(),
        None => approval.target_ids.0.clone(),
    };
    let stored_output = kind == Some(DecisionKind::Failed)
        || (approval.status == ApprovalStatus::Executed && approval.result.is_some());
    let entitled = stored_output
        && shown_in == Shown::One
        && requester
        && match res.and_then(|res| res.action(&approval.action_name).map(|action| (res, action))) {
            Some((res, action)) => {
                crate::runs::entitled_to_output(
                    ctx,
                    approval.tenant.as_deref(),
                    approval.side_effect,
                    res,
                    action.as_ref(),
                    &ran,
                )
                .await
            }
            // A confirmed delete's receipt (`{ deleted }`) is its requester's.
            None => res.is_some() && approval.action_name == crate::lifecycle::DELETE,
        };
    let mut result_withheld = false;
    let mut decision_reason_i18n = None;
    match kind {
        // A refusal's details: only for a viewer who may read the `can_run` columns and, when
        // they name records, read the key and see every one of them (as the approve reply
        // decides); others get the count.
        // A changed requirement names nothing about the records, so every viewer
        // keeps its reason.
        Some(DecisionKind::Refused) if is_requirement_changed(&approval) => {
            decision_reason_i18n = Some(msg!("refusal.approval_requirement_changed").key_json());
        }
        Some(DecisionKind::Refused) => {
            let detailed = sees_refusal(rt, actor, &approval)
                && refused
                    .as_ref()
                    .is_some_and(|ids| ids.is_empty() || (keys_readable && ids.iter().all(|id| visible.contains(id))));
            if !detailed {
                let reason = generic_refusal(refused.as_ref().map_or(0, Vec::len));
                decision_reason_i18n = Some(reason.key_json());
                approval.decision_reason = Some(reason.into());
            }
        }
        Some(DecisionKind::Failed) if !entitled => {
            approval.decision_reason = Some(FAILED.to_owned());
            decision_reason_i18n = Some(msg!("run.error.failed").key_json());
            if let Some(error) = approval.result.as_mut().and_then(|result| result.get_mut("error")) {
                *error = json!({ "code": error.get("code").cloned().unwrap_or(Value::Null), "message": FAILED });
            }
            result_withheld = true;
        }
        _ => {}
    }
    // The columns and records a refusal came from are the kernel's, not the viewer's to see.
    if let Some(result) = approval.result.as_mut().and_then(Value::as_object_mut) {
        result.remove("refusal_columns");
        result.remove("refused_ids");
        // A confirmed delete an older release stored holds the record's Undo marker.
        if approval.action_name == crate::lifecycle::DELETE {
            result.remove("trashed_at");
        }
    }
    if approval
        .result
        .as_ref()
        .is_some_and(|result| result.as_object().is_some_and(serde_json::Map::is_empty))
    {
        approval.result = None;
    }
    if approval.status == ApprovalStatus::Executed && approval.result.is_some() && !entitled {
        approval.result = None;
        result_withheld = true;
    }
    if let Some(result) = approval.result.as_mut().and_then(Value::as_object_mut)
        && let Some(visit) = result.get("visit").cloned()
    {
        let visit = serde_json::from_value::<Visit>(visit).ok();
        let shown = visible_visit(rt, ctx, visit).await;
        result.insert("visit".to_owned(), serde_json::to_value(shown).unwrap_or(Value::Null));
    }
    // Only the entitled requester gets here with a result: it ran as them.
    if let Some(result) = approval.result.as_mut().and_then(Value::as_object_mut)
        && let Some(open) = result.get("open").cloned()
    {
        let shown = match serde_json::from_value::<crate::link::ResolvedOpen>(open) {
            Ok(open) => open.for_viewer(rt, ctx, requester).await,
            Err(_) => None,
        };
        result.insert("open".to_owned(), serde_json::to_value(shown).unwrap_or(Value::Null));
    }
    if approval.status == ApprovalStatus::Executed
        && let Some(result) = approval.result.as_mut().and_then(Value::as_object_mut)
    {
        crate::view::project_stored(rt, ctx, result).await;
        // The artifact as its entitled requester may fetch it.
        crate::files::artifacts::project(rt, ctx, result, &approval.id, shown_in == Shown::One).await;
    }
    // Input files as `{ name, type, size }` (never an id or a key); a pending request's
    // detail, read in the panel or over the API, links each to the approver's download.
    let upload_action = res.and_then(|res| res.action(&approval.action_name)).map(AsRef::as_ref);
    let inspect_base = match ctx.surface {
        Surface::Web => rt.session_api(),
        Surface::Api => rt.api_path(),
        _ => None,
    }
    .filter(|_| shown_in == Shown::One && approval.status == ApprovalStatus::Pending);
    let approval_id = approval.id.clone();
    let url = inspect_base
        .map(|base| move |file: &str| format!("{}/approvals/{approval_id}/inputs/{file}", base.trim_end_matches('/')));
    crate::files::action_upload::project_inputs(
        upload_action,
        &mut approval.input,
        url.as_ref().map(|url| url as &dyn Fn(&str) -> String),
    );
    if let Some(input) = approval
        .diff_preview
        .as_mut()
        .and_then(|preview| preview.get_mut("input"))
    {
        crate::files::action_upload::project_inputs(upload_action, input, None);
    }
    // An import commit's frozen ticket is the server's (it names the check's file by its ledger
    // id): a viewer sees the check it commits, and the counts in `diff_preview.import`.
    if upload_action.is_some_and(|action| action.import_stage() == Some(crate::import::ImportStage::Commit))
        && let Some(input) = approval.input.as_object_mut()
    {
        input.retain(|key, _| key == "check");
    }
    // An executed result's rows of this resource hold file projections, never keys.
    if let (Some(res), Some(result)) = (res, approval.result.as_mut()) {
        crate::files::project_result(res.fields(), result.get_mut("result"));
    }
    match res {
        None => approval.diff_preview = None,
        Some(res) => {
            // Every request's snapshots (its targets and planned changes, taken when it was asked)
            // show only for the records the viewer may open now, in their current state (live,
            // in trash, or purged): a co-target trashed or out of scope since shows no values.
            // They are matched by the request's raw `target_ids` (the snapshot at index i is
            // target i; a change names its target), never by the audit-redacted snapshot keys.
            // `target_ids` itself follows the approval metadata rules (`keys_hidden`).
            // Only the first 100 targets are ever shown, so only their keys are checked.
            if let Some(preview) = approval.diff_preview.as_mut().and_then(Value::as_object_mut) {
                if let Some(import) = preview.get_mut("import").and_then(Value::as_object_mut)
                    && let Some(pairs) = import.get_mut("lookups").and_then(Value::as_array_mut)
                {
                    let mut visible_pairs = Vec::new();
                    for pair in pairs.drain(..) {
                        if let (Some(name), Some(lookup)) = (pair["field"].as_str(), pair["lookup"].as_str())
                            && let Some(field) = res.field(name)
                            && crate::security::can_read_field(actor, field)
                            && let Some(target) = field.relation().and_then(|r| rt.resource(&r.target_resource))
                            && crate::relations::writable::readable_options(ctx, target.as_ref(), lookup)
                            && crate::security::enforce::authorize(target.as_ref(), ctx, crate::security::Op::List)
                                .await
                                .is_ok()
                            && crate::security::enforce::authorize(target.as_ref(), ctx, crate::security::Op::Get)
                                .await
                                .is_ok()
                        {
                            visible_pairs.push(pair);
                        }
                    }
                    if visible_pairs.is_empty() {
                        import.remove("lookups");
                    } else {
                        *pairs = visible_pairs;
                    }
                }
                let raw: &[String] = &approval.target_ids;
                let shown = |id: Option<&String>| id.is_some_and(|id| visible.contains(id));
                if let Some(Value::Array(targets)) = preview.get_mut("targets") {
                    for (index, target) in targets.iter_mut().enumerate() {
                        if !shown(raw.get(index)) {
                            *target = Value::Object(serde_json::Map::new());
                        }
                    }
                }
                if let Some(Value::Array(changes)) = preview.get_mut("changes") {
                    changes.retain(|change| {
                        let id = change.get("id").and_then(enforce::key_text);
                        shown(id.as_ref())
                    });
                }
                if let Some(Value::Array(targets)) = preview.get_mut("targets") {
                    for target in targets.iter_mut() {
                        *target = enforce::project(res, actor, target.take());
                    }
                }
                // Another tenant's (legacy) link keys don't show here either.
                if let Some(Value::Array(targets)) = preview.get_mut("targets") {
                    crate::tenancy::LinkGuard::new(rt, ctx, res).hide(ctx, targets).await?;
                }
                // File values (rows stored by an older release hold raw keys) as projections.
                if let Some(Value::Array(targets)) = preview.get_mut("targets") {
                    for target in targets.iter_mut() {
                        crate::files::project_stored(res.fields(), target);
                    }
                }
                // What this viewer sees of the records now against what they see of the snapshot,
                // each through the same projection: it never tells them more than opening the
                // record would. The decision compares every column itself, under its lock.
                if shown_in == Shown::One
                    && kind.is_none()
                    && keys_readable
                    && approval.target_query.is_none()
                    && !raw.is_empty()
                    && raw.len() <= MAX_TARGETS
                    && let Some(Value::Array(targets)) = preview.get("targets")
                    && targets.len() == raw.len()
                    && let Some(rows) = &current
                {
                    let (mut ids, mut now) = (Vec::new(), Vec::new());
                    for (index, id) in raw.iter().enumerate() {
                        if let Some(row) = rows.get(id) {
                            ids.push((index, id));
                            now.push(enforce::project(res, actor, audit::redact(res.fields(), row)));
                        }
                    }
                    // The comparison is a hint: when it can't be made, the request still reads.
                    match crate::tenancy::LinkGuard::new(rt, ctx, res).hide(ctx, &mut now).await {
                        Ok(_) => {
                            let changed = ids.into_iter().zip(&mut now).filter_map(|((index, id), now)| {
                                crate::files::project_stored(res.fields(), now);
                                let fields = changed_fields(res.fields(), &targets[index], now);
                                (!fields.is_empty()).then(|| ChangedTarget { id: id.clone(), fields })
                            });
                            changed_since = Some(changed.collect());
                        }
                        Err(error) => {
                            tracing::warn!(approval = %approval.id, %error, "couldn't compare the request's records");
                        }
                    }
                }
                if let Some(changes) = preview.get_mut("changes") {
                    crate::files::project_changes(res.fields(), changes);
                }
                if preview.contains_key("changes")
                    && let Some(hidden) = hidden_changes(preview, |column| {
                        res.field(column).map(|field| can_read_field(actor, field))
                    })
                {
                    preview.remove("changes");
                    preview.remove("changes_columns");
                    preview.insert("changes_hidden".to_owned(), hidden.into());
                }
            }
        }
    }
    // Target IDs: the first 100, only those inside the viewer's current `Get` scope and only with
    // the key readable; the count stays whole. Truncated only when ids are shown.
    let target_count = u64::try_from(approval.target_ids.len()).unwrap_or(u64::MAX);
    // --- A relation request's input, preview, result and refusal, for this viewer. The
    // --- approve reply projects nothing: it only strips the frozen input.
    if shown_in == Shown::Reply {
        crate::relations::approval::decision_reply(&mut approval);
    } else {
        Box::pin(crate::relations::approval::present(rt, ctx, &mut approval)).await?;
    }
    let cut = approval.target_ids.len() > MAX_TARGETS;
    let in_sight = approval.target_ids.iter().take(MAX_TARGETS);
    let in_sight: Vec<String> = in_sight.filter(|id| visible.contains(*id)).cloned().collect();
    let targets_in_sight = in_sight.len();
    let shown_ids = if keys_readable { in_sight } else { Vec::new() };
    let target_ids_truncated = cut && !shown_ids.is_empty();
    approval.target_ids = Json(shown_ids);
    if !keys_readable
        && let Some(Value::Array(changes)) = approval
            .diff_preview
            .as_mut()
            .and_then(|preview| preview.get_mut("changes"))
    {
        for change in changes.iter_mut().filter_map(Value::as_object_mut) {
            change.remove("id");
        }
    }
    // The run it handed off to, and its ID, only for viewers of that run.
    let run = match &approval.run_id {
        // A decision's reply names the run it just queued, which a read replica may not have yet.
        Some(run_id) if shown_in == Shown::Reply => crate::runs::find_on_primary(rt.id(), run_id)
            .await?
            .filter(|run| crate::runs::can_view(rt, actor, run))
            .map(|run| crate::runs::link(&run)),
        Some(run_id) => crate::runs::find_on(rt.id(), run_id)
            .await?
            .filter(|run| crate::runs::can_view(rt, actor, run))
            .map(|run| crate::runs::link(&run)),
        None => None,
    };
    approval.run_id = run.as_ref().map(|run| run.id.clone());
    // The requester of a confirmation sees its status and result, not who decided it.
    let decided_by_id =
        if approval.confirm_by_id.is_some() && approval.confirm_by_id.as_deref() != Some(actor.id.as_str()) {
            approval.approved_by_id = None;
            None
        } else {
            decided_by_id
        };
    // The frozen query: shown to viewers whose list validation accepts it.
    let (target_query, target_query_hidden) =
        query_view(rt, ctx, &approval.resource_slug, approval.target_query.as_deref()).await;
    // The preview as the wire describes it, once every projection above is done: a stored preview
    // that doesn't read as one is left out (and logged) rather than failing the request.
    approval.diff_preview = approval
        .diff_preview
        .take()
        .and_then(crate::wire::oversight::DiffPreview::checked);
    let reasons_readable = res
        .and_then(|res| res.action(&approval.action_name))
        .is_some_and(|action| {
            let columns: Vec<String> = action
                .can_run_columns()
                .iter()
                .map(|column| (*column).to_owned())
                .collect();
            columns.is_empty() || sees_refusal_from(rt, actor, &approval, &columns)
        });
    let (skips, rejected) = project_rejected(
        &frozen_out,
        |id| keys_readable && visible.contains(id),
        reasons_readable,
    );
    if let Some(outcomes) = approval
        .result
        .as_mut()
        .and_then(|result| result.get_mut("outcomes"))
        .and_then(|outcomes| outcomes.get_mut("rejected"))
    {
        let stored: Vec<crate::runs::SkippedTarget> = serde_json::from_value(outcomes.take()).unwrap_or_default();
        let (_, shown) = project_rejected(&stored, |id| keys_readable && visible.contains(id), reasons_readable);
        *outcomes = serde_json::to_value(shown).unwrap_or_default();
    }
    let can_withdraw =
        kind.is_none() && approval.status == ApprovalStatus::Pending && withdraw_problem(ctx, &approval).is_none();
    let action = res.and_then(|res| declared_action(res, &approval));
    let text = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    let action_label = action.and_then(|action| text(action.label()));
    // A held delete is the panel's own: its label and what it plans say it all.
    let action_description = action
        .filter(|action| action.name() != crate::lifecycle::DELETE)
        .and_then(|action| text(action.description()));
    Ok(ApprovalView {
        matched_count,
        skips,
        rejected,
        approval,
        provenance,
        decided_by_id,
        decision_kind: kind,
        decision,
        can_withdraw,
        target_count,
        targets_in_sight,
        target_ids_truncated,
        target_query,
        target_query_hidden,
        result_withheld,
        run,
        decision_reason_i18n,
        action_label,
        action_description,
        changed_since,
    })
}

/// The action `approval` asks to run, as `res` declares it now. A delete held for the requester's
/// owner has a name of its own, which no action registers.
fn declared_action<'a>(res: &'a dyn ErasedResource, approval: &Approval) -> Option<&'a dyn ErasedAction> {
    if approval.action_name == crate::lifecycle::DELETE {
        return Some(crate::lifecycle::delete_request(
            approval.side_effect == SideEffect::Destructive,
        ));
    }
    res.action(&approval.action_name).map(AsRef::as_ref)
}

/// Rejected targets as a viewer may see them: by reason, counted (a `refused` reason only when
/// `reasons_readable`, `null` otherwise), and the ones it may open (`visible`), each with the
/// reason it may read.
pub(crate) fn project_rejected(
    rejected: &[crate::runs::SkippedTarget],
    visible: impl Fn(&str) -> bool,
    reasons_readable: bool,
) -> (Vec<crate::runs::SkipCount>, Vec<crate::runs::SkippedTarget>) {
    let mut skips: Vec<crate::runs::SkipCount> = Vec::new();
    let mut shown = Vec::new();
    for target in rejected {
        let reason = if target.reason_code == "refused" && !reasons_readable {
            None
        } else {
            target.reason.clone()
        };
        if visible(&target.id) {
            shown.push(crate::runs::SkippedTarget::new(
                target.id.clone(),
                target.reason_code.clone(),
                reason.clone(),
            ));
        }
        let reason = reason.filter(|_| visible(&target.id));
        match skips.iter_mut().find(|skip| skip.reason == reason) {
            Some(skip) => skip.count += 1,
            None => skips.push(crate::runs::SkipCount { reason, count: 1 }),
        }
    }
    (skips, shown)
}

/// How many of a stored preview's planned changes the viewer may not read, or `None` when it may
/// read them all. `readable` says whether the viewer reads a column (`None`: no such column). The
/// count is the `changes_columns` it may not read; when they are unusable (missing, not a list, or
/// naming a column that isn't a string or doesn't exist, as rows stored before them are), nobody
/// can tell which columns the changes read, so they are all hidden and the count is the number of
/// distinct fields they change. A hidden preview never counts `0`.
fn hidden_changes(preview: &serde_json::Map<String, Value>, readable: impl Fn(&str) -> Option<bool>) -> Option<u64> {
    let columns = preview
        .get("changes_columns")
        .and_then(Value::as_array)
        .and_then(|columns| {
            columns
                .iter()
                .map(|column| column.as_str().and_then(&readable))
                .collect::<Option<Vec<bool>>>()
        });
    let hidden = match columns {
        Some(columns) => columns.iter().filter(|readable| !**readable).count(),
        None => {
            let changed: std::collections::BTreeSet<&str> = preview
                .get("changes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|change| change.get("fields").and_then(Value::as_object))
                .flat_map(|fields| fields.keys().map(String::as_str))
                .collect();
            changed.len().max(1)
        }
    };
    (hidden > 0).then_some(hidden as u64)
}

/// The approve or reject reply: the approval as the decider sees it, with no free-form result.
pub(super) async fn reply(rt: &PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<ApprovalView> {
    let approval = load_visible_fresh(rt, ctx, id).await?;
    present(rt, ctx, approval, Shown::Reply).await
}

#[cfg(test)]
mod tests {
    use crate::schema::{FieldDef, FieldType};

    /// The lookup reads the primary. The decision paths that use it can't show a stale replica
    /// read today (they run in a transaction), so this checks the query itself.
    #[test]
    fn the_lookup_reads_the_primary() {
        let query = format!("{:?}", super::any_query("a1"));
        assert!(query.contains("use_write_connection: true"), "{query}");
    }

    /// An older stored preview without `changes_columns` hides at least one change, even when its
    /// changes name no field: it hid something, so it never reads as nothing hidden.
    #[test]
    fn an_older_preview_without_columns_hides_at_least_one() {
        let preview = serde_json::json!({ "changes": [{ "id": 1, "fields": {} }] });
        let hidden = super::hidden_changes(preview.as_object().expect("an object"), |_| Some(true));
        assert_eq!(hidden, Some(1));
    }

    /// A custom store may answer a computed field from its rows; it follows from the others, so it
    /// never counts as a change of its own.
    #[test]
    fn a_computed_field_never_counts_as_changed() {
        let title = FieldDef::new("title", FieldType::String);
        let mut shout = FieldDef::new("shout", FieldType::String);
        shout.computed = true;
        let before = serde_json::json!({ "title": "a", "shout": "A" });
        let now = serde_json::json!({ "title": "b", "shout": "B" });
        assert_eq!(super::changed_fields(&[title, shout], &before, &now), ["title"]);
    }
}
