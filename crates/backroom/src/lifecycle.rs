//! The record lifecycle on soft-deleting resources: the built-in `@restore` and `@force_delete`
//! actions, and `apply`, the only code that restores or purges.
//!
//! Built-ins are internal [`ErasedAction`]s: bots may *request* them and people *approve* them
//! through the usual approvals engine, but they never run user code. Both the immediate and the
//! approved branch call `apply` inside their transaction, on the target's connection, with the
//! rows they locked and checked.

use std::sync::{Arc, LazyLock};

use futures::future::BoxFuture;
use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::action::{ActionResponse, ActionTarget, ApprovalPolicy, ErasedAction, Placement, SideEffect};
use crate::approvals::Approval;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, Row};
use crate::schema::profile::ProfileError;
use crate::security::{FilterExpr, Op};

/// What a built-in action does in the kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Builtin {
    /// The operation it is authorized as.
    pub op: BuiltinOp,
    /// The audit event of each target.
    pub event: &'static str,
}

/// A built-in operation: the lifecycle's, on records in trash, and a many relation's,
/// on live records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuiltinOp {
    /// `@restore`.
    Restore,
    /// `@force_delete`.
    ForceDelete,
    /// `@attach.<relation>`: links keys to one record's many field `relation`.
    Attach {
        /// The many field.
        relation: &'static str,
    },
    /// `@detach.<relation>`: unlinks keys from one record's many field `relation`.
    Detach {
        /// The many field.
        relation: &'static str,
    },
}

impl BuiltinOp {
    /// The policy operation.
    pub const fn op(self) -> Op {
        match self {
            Self::Restore => Op::Restore,
            Self::ForceDelete => Op::ForceDelete,
            Self::Attach { .. } | Self::Detach { .. } => Op::Update,
        }
    }

    /// Whether it acts on records in trash (`@restore`, `@force_delete`); the relation built-ins
    /// act on live records only.
    pub const fn is_trashed(self) -> bool {
        matches!(self, Self::Restore | Self::ForceDelete)
    }

    /// The many field of a relation built-in.
    pub const fn relation(self) -> Option<&'static str> {
        match self {
            Self::Attach { relation } | Self::Detach { relation } => Some(relation),
            Self::Restore | Self::ForceDelete => None,
        }
    }
}

/// The name of the built-in restore action.
pub const RESTORE: &str = "@restore";
/// The name of the built-in permanent-delete action.
pub const FORCE_DELETE: &str = "@force_delete";

/// The built-in input: none.
static EMPTY_INPUT: LazyLock<Result<Value, ProfileError>> =
    LazyLock::new(crate::schema::profile::input_schema::<crate::schema::profile::NoInput>);

/// A built-in lifecycle action of one resource.
pub(crate) struct BuiltinAction {
    op: BuiltinOp,
}

/// The built-ins every soft-deleting resource gets.
pub(crate) fn builtins() -> Vec<Arc<dyn ErasedAction>> {
    [BuiltinOp::Restore, BuiltinOp::ForceDelete]
        .into_iter()
        .map(|op| Arc::new(BuiltinAction { op }) as Arc<dyn ErasedAction>)
        .collect()
}

impl ErasedAction for BuiltinAction {
    fn name(&self) -> &'static str {
        match self.op {
            BuiltinOp::Restore => RESTORE,
            _ => FORCE_DELETE,
        }
    }

    fn label(&self) -> &'static str {
        match self.op {
            BuiltinOp::Restore => "Restore",
            _ => "Delete permanently",
        }
    }

    fn description(&self) -> &'static str {
        match self.op {
            BuiltinOp::Restore => "Restores deleted records from trash.",
            _ => "Deletes records in trash permanently. This can't be undone.",
        }
    }

    fn side_effect(&self) -> SideEffect {
        match self.op {
            BuiltinOp::Restore => SideEffect::Mutating,
            _ => SideEffect::Destructive,
        }
    }

    /// Never the organization's: a permanent delete is destructive, so an agent in `standard` mode
    /// asks the person it acts for.
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::None
    }

    fn allowed_roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_schema(&self) -> Result<&Value, &ProfileError> {
        EMPTY_INPUT.as_ref()
    }

    fn target(&self) -> ActionTarget {
        ActionTarget::Records
    }

    fn placement(&self) -> Placement {
        Placement::all_for(ActionTarget::Records)
    }

    fn confirm_text(&self) -> Option<&'static str> {
        match self.op {
            BuiltinOp::Restore => None,
            _ => Some("Delete these records permanently? This can't be undone."),
        }
    }

    fn confirm_button(&self) -> Option<&'static str> {
        None
    }

    fn primary(&self) -> bool {
        false
    }

    fn can_run_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn can_run(&self, _: &AdminContext, _: &Row) -> Option<crate::action::Refusal> {
        None
    }

    fn preview_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn preview(&self, _: &AdminContext, _: &Row, _: &Value) -> Option<Value> {
        None
    }

    fn run_json<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async {
            Err(BackroomError::Internal(
                "built-in actions run through lifecycle::apply".to_owned(),
            ))
        })
    }

    fn builtin(&self) -> Option<Builtin> {
        Some(Builtin {
            op: self.op,
            event: match self.op {
                BuiltinOp::Restore => "resource.restored",
                _ => "resource.force_deleted",
            },
        })
    }
}

/// The reserved name of a CRUD delete that waits for an owner's confirmation. Never
/// registered, listed or offered; only the kernel creates such a request.
pub const DELETE: &str = "@delete";

/// The reserved name a keyed record create claims its idempotency key under in the key ledger.
/// Never registered, listed or offered.
pub(crate) const CREATE: &str = "@create";

/// The action a `@delete` request is stored under (a trash move, or a hard delete).
struct DeleteRequest {
    hard: bool,
}

static TRASH_REQUEST: DeleteRequest = DeleteRequest { hard: false };
static HARD_REQUEST: DeleteRequest = DeleteRequest { hard: true };

/// The `@delete` action for a trash move (`hard`: a hard delete).
pub(crate) fn delete_request(hard: bool) -> &'static dyn ErasedAction {
    if hard { &HARD_REQUEST } else { &TRASH_REQUEST }
}

impl ErasedAction for DeleteRequest {
    fn name(&self) -> &'static str {
        DELETE
    }

    fn label(&self) -> &'static str {
        "Delete"
    }

    fn description(&self) -> &'static str {
        "Deletes the record."
    }

    fn side_effect(&self) -> SideEffect {
        if self.hard {
            SideEffect::Destructive
        } else {
            SideEffect::Mutating
        }
    }

    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::None
    }

    fn allowed_roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_schema(&self) -> Result<&Value, &ProfileError> {
        EMPTY_INPUT.as_ref()
    }

    fn target(&self) -> ActionTarget {
        ActionTarget::Records
    }

    fn placement(&self) -> Placement {
        Placement::all_for(ActionTarget::Records)
    }

    fn confirm_text(&self) -> Option<&'static str> {
        None
    }

    fn confirm_button(&self) -> Option<&'static str> {
        None
    }

    fn primary(&self) -> bool {
        false
    }

    fn can_run_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn can_run(&self, _: &AdminContext, _: &Row) -> Option<crate::action::Refusal> {
        None
    }

    fn preview_columns(&self) -> &'static [&'static str] {
        &[]
    }

    fn preview(&self, _: &AdminContext, _: &Row, _: &Value) -> Option<Value> {
        None
    }

    fn run_json<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async {
            Err(BackroomError::Internal(
                "a confirmed delete runs through approvals::approve".to_owned(),
            ))
        })
    }
}

/// A state row's trash marker as text (`deleted_at` as the store reads it), or `None` for a live
/// row.
pub(crate) fn trash_marker(res: &dyn ErasedResource, row: &Value) -> Option<String> {
    let value = row.get(res.store().soft_delete_column()?)?;
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The Undo marker of one move to trash (`Backroom-Trashed-At`, `if_trashed_at`): opaque to
/// callers, it binds the deletion by its audit row and the trash marker it stored. `count` is how
/// many moves of the record to trash the log held with it, so a later one (even in the same clock
/// tick, where `deleted_at` repeats) is told apart without ordering audit IDs.
pub(crate) fn undo_marker(count: u64, audit_id: &str, deleted_at: &str) -> String {
    format!("{count}:{audit_id}:{deleted_at}")
}

/// Whether `ctx`'s actor may be told an [`undo_marker`] of `res`: it holds the trash marker, so an
/// agent or a service that may not read that column isn't.
pub(crate) fn tells_marker(res: &dyn ErasedResource, ctx: &AdminContext) -> bool {
    let hidden = || {
        res.store()
            .soft_delete_column()
            .and_then(|column| res.field(column))
            .is_some_and(crate::schema::FieldDef::is_agent_hidden)
    };
    ctx.actor.is_human() || !hidden()
}

/// Fails with `409 record_changed` unless the one target of a `@restore` is still in the trash
/// `expected` (an [`undo_marker`]) names: its trash marker is the one stored then, the deletion's
/// audit row is this record's, and it is still the record's latest move to trash (no move was
/// audited since). A trash marker changed outside backroom fails the first check. Callers run it
/// under the lifecycle lock, after the target loaded: a target that is live again, purged, or out
/// of scope has already answered its own `404`.
pub(crate) async fn check_trashed_at(
    panel: &str,
    res: &dyn ErasedResource,
    target_ids: &[String],
    rows: &[Value],
    expected: Option<&str>,
) -> BackroomResult<()> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let ([id], [row]) = (target_ids, rows) else {
        return Err(BackroomError::RecordChanged);
    };
    let mut parts = expected.splitn(3, ':');
    let (Some(count), Some(audit_id), Some(deleted_at)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(BackroomError::RecordChanged);
    };
    let Ok(count) = count.parse::<u64>() else {
        return Err(BackroomError::RecordChanged);
    };
    if trash_marker(res, row).as_deref() != Some(deleted_at) {
        return Err(BackroomError::RecordChanged);
    }
    match crate::audit::trash_events(panel, res.slug(), id, audit_id).await? {
        (now, true) if now == count => Ok(()),
        _ => Err(BackroomError::RecordChanged),
    }
}

/// Whether a state row of `res` is in trash (its trash marker is set).
pub(crate) fn is_trashed(res: &dyn ErasedResource, row: &Value) -> bool {
    res.store()
        .soft_delete_column()
        .and_then(|column| row.get(column))
        .is_some_and(|value| !value.is_null())
}

/// The targets the caller locked and checked, and the scope they were checked in.
pub(crate) struct Checked<'a> {
    /// The targets, in request order.
    pub(crate) target_ids: &'a [String],
    /// Their locked state rows.
    pub(crate) rows: &'a [Value],
    /// `Op::Get` ∩ the operation's scope.
    pub(crate) scope: Option<FilterExpr>,
}

/// Who asked and who approved an approved lifecycle run.
pub(crate) struct Provenance<'a> {
    /// The approval that ran it.
    pub(crate) approval: &'a Approval,
    /// The deciding approver's context (it writes the audit rows).
    pub(crate) approver: &'a AdminContext,
}

/// Restores or purges `rows` (locked and checked by the caller, in `target_ids` order) inside the
/// caller's transaction, writing one audit row per target. Any failure fails the whole batch.
/// Answers the response and the first target's audit row ID.
///
/// `ctx` is the context the targets were checked in (trash `Only`); `scope` is `Op::Get ∩ op`.
pub(crate) async fn apply(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    builtin: Builtin,
    checked: Checked<'_>,
    provenance: Option<Provenance<'_>>,
) -> BackroomResult<(ActionResponse, Option<String>)> {
    let Checked {
        target_ids,
        rows,
        scope,
    } = checked;
    // A force delete through a resource that doesn't own the rows' file would leave its upload
    // behind.
    if matches!(builtin.op, BuiltinOp::ForceDelete)
        && let Some(owner) = crate::files::owner_elsewhere(rt, res)
    {
        return Err(crate::security::enforce::owned_file_refusal(owner.as_ref()));
    }
    let audit_ctx = provenance.as_ref().map_or(ctx, |provenance| provenance.approver);
    let mut first_audit = None;
    for (id, before) in target_ids.iter().zip(rows) {
        let after = match builtin.op {
            BuiltinOp::Restore => Some(res.store().restore(ctx, id.clone(), scope.clone()).await?),
            BuiltinOp::ForceDelete => {
                res.store().purge(ctx, id.clone(), scope.clone()).await?;
                None
            }
            // Every pivot write goes through `relations::change::apply`.
            BuiltinOp::Attach { .. } | BuiltinOp::Detach { .. } => {
                return Err(BackroomError::Internal(
                    "relation built-ins run through relations::apply".to_owned(),
                ));
            }
        };
        // A restored record keeps its tenant and its links (a purged row passes).
        let tenant = crate::tenancy::tenant_of_row(res, before);
        crate::tenancy::verify_written(rt, ctx, res, id, tenant.as_deref(), Some(before), None).await?;
        // A force delete lets go of every file of the row it read under its lock (the
        // projections captured first); a restore keeps them. Audit rows hold projections.
        let projections = match builtin.op {
            BuiltinOp::ForceDelete => crate::files::write::discard_deleted(rt, res, before).await?,
            _ => crate::files::write::projections(rt, res, before).await?,
        };
        let project = |row: Value| crate::files::write::apply(&projections, row);
        let mut entry = AuditEntry::new(builtin.event, Outcome::Ok)
            .resource(res.slug())
            .record(id.clone())
            .subject(id.clone())
            .title(audit::safe_title(rt, res, before))
            .before(project(audit::redact(res.fields(), before)));
        if let Some(after) = &after {
            entry = entry.after(project(audit::redact(res.fields(), after)));
        }
        if let Some(provenance) = &provenance {
            entry = entry
                .requested_by(
                    provenance.approval.requested_by_id.clone(),
                    provenance.approval.requested_by_kind,
                )
                .approved_by(provenance.approver.actor.id.clone());
        }
        let audit_id = audit::record_returning_id(audit_ctx, entry).await?;
        first_audit.get_or_insert(audit_id);
    }
    let count = target_ids.len();
    let records = if count == 1 { "record" } else { "records" };
    let message = match builtin.op {
        BuiltinOp::Restore => format!("Restored {count} {records}."),
        _ => format!("Deleted {count} {records} permanently."),
    };
    Ok((
        ActionResponse::message(message).with_data(json!({ "target_ids": target_ids })),
        first_audit,
    ))
}
