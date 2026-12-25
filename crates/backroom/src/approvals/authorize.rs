//! Whether an action is offered and may run: the refusals, the gate of its uploads, its approval
//! policy and confirmation, and the record and trash row actions.

use super::*;
use crate::explain::{NoTrace, Trace};
use crate::security::enforce::authorize_traced;
use crate::wire::explain::{CheckKind, Verdict};

/// Why `ctx`'s invocation of `action` couldn't deliver its secret, if it reveals one.
pub(crate) fn reveal_refusal(action: &dyn ErasedAction, ctx: &AdminContext) -> Option<BackroomError> {
    (action.reveals()
        && (!ctx.actor.is_human() || matches!(approval_for(action, ctx), ApprovalPolicy::Required { .. })))
    .then(|| BackroomError::Forbidden(msg!("refusal.reveal")))
}

/// [`reveal_refusal`] on a policy already read (`RequestChecks::evaluate` reads it once).
pub(super) fn reveal_refusal_under(
    action: &dyn ErasedAction,
    policy: &ApprovalPolicy,
    ctx: &AdminContext,
) -> Option<BackroomError> {
    (action.reveals() && (!ctx.actor.is_human() || matches!(policy, ApprovalPolicy::Required { .. })))
        .then(|| BackroomError::Forbidden(msg!("refusal.reveal")))
}

/// The impersonation gate of a run of `action`, given whether it would wait for approval (or its
/// owner's confirmation) and whether it would be queued: `Never` for either, or for an action
/// that reveals a secret, `Read` for a read-only action, else `Write`. A run, the record page's
/// `actions` and a list's `row_actions` all ask this one question, so what the panel offers under
/// view-as is what a run accepts.
pub(super) fn gate_for(action: &dyn ErasedAction, waits: bool, queued: bool) -> crate::impersonation::Gate {
    if waits || queued || action.reveals() {
        crate::impersonation::Gate::Never
    } else if action.side_effect() == SideEffect::ReadOnly {
        crate::impersonation::Gate::Read
    } else {
        crate::impersonation::Gate::Write
    }
}

/// [`gate_for`] with the policy and queue read as [`evaluate`] reads them.
pub(crate) fn run_gate(action: &dyn ErasedAction, ctx: &AdminContext) -> crate::impersonation::Gate {
    let policy = approval_for(action, ctx);
    let waits = matches!(policy, ApprovalPolicy::Required { .. })
        || confirmation_owner(&policy, &ctx.actor, action.side_effect()).is_some();
    gate_for(action, waits, action.queue().is_some() && action.builtin().is_none())
}

/// Whether the impersonation gate leaves `action` out for `ctx`: while viewing as someone, what a
/// run would refuse isn't offered.
pub(crate) fn gated_out(action: &dyn ErasedAction, ctx: &AdminContext) -> bool {
    ctx.impersonating().is_some() && crate::impersonation::gate(ctx, run_gate(action, ctx)).is_err()
}

/// The impersonation gate of an upload for `action`'s inputs: a run's gate, with a
/// read-only action's `Read` raised to `Write` (uploading stores bytes and charges the quota).
pub(crate) fn upload_gate(action: &dyn ErasedAction, ctx: &AdminContext) -> crate::impersonation::Gate {
    match run_gate(action, ctx) {
        crate::impersonation::Gate::Read => crate::impersonation::Gate::Write,
        gate => gate,
    }
}

/// Whether discovery (`/schema`, MCP `tools/list`) may advertise `action` to `ctx`'s actor: the
/// same gates `run_action` applies, plus `Op::Get` on the resource in the context the run loads
/// its targets in (the trash for a lifecycle built-in).
pub(crate) async fn action_available(res: &dyn ErasedResource, action: &dyn ErasedAction, ctx: &AdminContext) -> bool {
    action_available_traced(res, action, ctx, &mut NoTrace).await.available
}

/// What [`action_available_traced`] found: whether the action is offered, and whether a row
/// scope (its own or `Get`'s) leaves which records it runs on to each record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Available {
    pub(crate) available: bool,
    pub(crate) scoped: bool,
}

/// [`action_available`], recording each gate into `trace`. A scope that makes a run per-record
/// controls the trace.
pub(crate) async fn action_available_traced<T: Trace>(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    trace: &mut T,
) -> Available {
    let refused = Available {
        available: false,
        scoped: false,
    };
    if let Err(error) = action.input_schema() {
        trace.decides(CheckKind::Input, Verdict::Denied, || {
            format!("`{}`'s input schema is invalid: {error}", action.name())
        });
        return refused;
    }
    if reveal_refusal(action, ctx).is_some() {
        trace.decides(CheckKind::Reveal, Verdict::Denied, || reveal_detail(action));
        return refused;
    }
    let mut admitted = T::default();
    let admission = authorize_action_traced(res, action, ctx, &mut admitted).await;
    let admission_scoped = matches!(admission, Ok(Some(_)));
    trace.absorb(&admitted, admission.is_err() || admission_scoped);
    if admission.is_err() {
        return refused;
    }
    if action.target() == ActionTarget::Standalone {
        return Available {
            available: true,
            scoped: false,
        };
    }
    let target_ctx = target_context(ctx, action);
    let mut get = T::default();
    let targets = authorize_traced(res, &target_ctx, Op::Get, false, &mut get).await;
    let get_scoped = matches!(targets, Ok(Some(_)));
    trace.absorb(&get, targets.is_err() || (get_scoped && !admission_scoped));
    if targets.is_err() {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            "the actor has no `Get` on the targets".to_owned()
        });
        return refused;
    }
    Available {
        available: true,
        scoped: admission_scoped || get_scoped,
    }
}

/// The context a run of `action` loads its targets in, and so checks `Op::Get` in: the trash for
/// a lifecycle built-in (`@restore`, `@force_delete`), live records only for a relation built-in,
/// and the request's own context for any other action. Everything that decides whether such an
/// action is offered or may run asks this one function.
pub(crate) fn target_context(ctx: &AdminContext, action: &dyn ErasedAction) -> AdminContext {
    match action.builtin() {
        Some(builtin) if builtin.op.is_trashed() => ctx.with_trashed(Trashed::Only),
        Some(_) => ctx.with_trashed(Trashed::Without),
        None => ctx.clone(),
    }
}

/// Why a `reveals` action isn't offered.
fn reveal_detail(action: &dyn ErasedAction) -> String {
    format!(
        "`{}` reveals a secret: people only, and never under approval",
        action.name()
    )
}

/// The audited first step of a built-in's run, for surfaces that check authorization before they
/// decode arguments (MCP): the built-in's operation and `Op::Get` where the run loads its targets. A denial writes the lifecycle
/// event's `denied` row, like the run itself would, except in [`Mode::DryRun`]; other errors
/// propagate unchanged.
pub(crate) async fn authorize_builtin(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    target_ids: &[String],
    mode: Mode,
) -> BackroomResult<()> {
    let Some(builtin) = action.builtin() else {
        return Err(BackroomError::NotFound);
    };
    // --- The run's own denied entry, so a relation built-in's names its
    // --- relation.
    let denied = denied_entry(res.slug(), action.name(), Some(builtin), target_ids);
    audited_in(mode, ctx, denied, async {
        authorize_action(res, action, ctx).await?;
        authorize(res, &target_context(ctx, action), Op::Get).await?;
        Ok(())
    })
    .await
}

/// The global and action-level gates: read-only ceiling, the action's roles, and `Op::Action`.
pub(crate) async fn authorize_action(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
) -> BackroomResult<Option<FilterExpr>> {
    authorize_action_traced(res, action, ctx, &mut NoTrace).await
}

/// [`authorize_action`], recording each gate where it is enforced into `trace`.
pub(crate) async fn authorize_action_traced<T: Trace>(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    trace: &mut T,
) -> BackroomResult<Option<FilterExpr>> {
    // The kernel's import actions: their own roles and agent switch, the modes' operations.
    if action.import_stage().is_some() {
        return Box::pin(crate::import::request::authorize_traced(res, ctx, trace)).await;
    }
    if ctx.actor.is_read_only() && action.side_effect() != SideEffect::ReadOnly {
        trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
            "the actor is read-only".to_owned()
        });
        return Err(BackroomError::Forbidden(
            ctx.read_only_refusal(msg!("refusal.read_only_action")),
        ));
    }
    if let Some(builtin) = action.builtin() {
        // `authorize` holds a built-in under the owner ceiling.
        let scope = authorize_traced(res, ctx, builtin.op.op(), false, trace).await?;
        // A relation built-in also passes the write prerequisites for its field.
        if let Some(relation) = builtin.op.relation() {
            Box::pin(crate::relations::builtin::authorize_traced(res, ctx, relation, trace)).await?;
        }
        return Ok(scope);
    }
    if !action.allows(ctx) {
        trace.decides(CheckKind::Roles, Verdict::Denied, || {
            format!("`{}`'s roles don't admit the actor", action.name())
        });
        return Err(BackroomError::forbidden());
    }
    trace.check(CheckKind::Roles, Verdict::Allowed, || {
        format!("`{}`'s roles admit the actor", action.name())
    });
    if !ctx.actor.is_human() && action.human_only() {
        trace.decides(CheckKind::ActorKind, Verdict::Denied, || {
            format!("`{}` is for people (`human_only`)", action.name())
        });
        return Err(BackroomError::forbidden());
    }
    // The owner's live actor must hold one of the action's roles too, and not be
    // read-only for an action that writes.
    if ctx.has_owner_ceiling() {
        let owner_name = || ctx.owner_label();
        let owner = match Box::pin(ctx.owner_context()).await {
            Ok(owner) => owner,
            Err(error) => {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Error, || {
                    format!("{} can't be resolved: {error}", owner_name())
                });
                return Err(error);
            }
        };
        if let Some(owner) = owner {
            if owner.actor.is_read_only() && action.side_effect() != SideEffect::ReadOnly {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Denied, || {
                    format!("{} is read-only", owner_name())
                });
                return Err(BackroomError::Forbidden(msg!("refusal.read_only_action")));
            }
            if !action.allows(&owner) {
                trace.decides(CheckKind::OwnerCeiling, Verdict::Denied, || {
                    format!("{}'s roles don't admit `{}`", owner_name(), action.name())
                });
                return Err(BackroomError::forbidden());
            }
        }
    }
    let readable = |column: &&str| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field));
    if let Some(column) = action.can_run_columns().iter().find(|column| !readable(column)) {
        trace.decides(CheckKind::CanRun, Verdict::Denied, || {
            format!("`can_run` reads `{column}`, which the actor can't read")
        });
        return Err(BackroomError::forbidden());
    }
    if let Some(reason) = crate::transitions::unusable(res, action.name(), &ctx.actor) {
        trace.decides(CheckKind::CanRun, Verdict::Denied, || {
            "the transition needs a usable user key".to_owned()
        });
        return Err(BackroomError::Forbidden(reason));
    }
    let standalone = action.target() == ActionTarget::Standalone;
    let scope =
        crate::security::enforce::authorize_traced(res, ctx, Op::Action(action.name().to_owned()), standalone, trace)
            .await?;
    if standalone && scope.is_some() {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            "this action needs records to check its scope".to_owned()
        });
        return Err(BackroomError::Forbidden(
            "This action needs records to check its scope.".into(),
        ));
    }
    Ok(scope)
}

/// Why `action` can't run on some of `rows`: one line per refused record, from its `can_run` over
/// only the declared columns and the key.
pub(crate) fn refusals(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    rows: &[Value],
) -> Option<String> {
    refusal_message(action, &refused(res, action, ctx, rows))
}

/// Each of `rows` that `action`'s `can_run` refuses, as `(key, reason)`: one `can_run` call per
/// row, so a message and the records it names come from the same answers.
pub(super) fn refused(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    rows: &[Value],
) -> Vec<(String, String)> {
    let key = res.id_field();
    rows.iter()
        .filter_map(|row| {
            let reason = refusal(res, action, ctx, row)?;
            let id = match row.get(key) {
                Some(Value::String(id)) => id.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            Some((id, reason))
        })
        .collect()
}

/// The refusal [`refusals`] states for the `(key, reason)` pairs of [`refused`]: one line per
/// refused record; `None` when none is refused.
pub(super) fn refusal_message(action: &dyn ErasedAction, refused: &[(String, String)]) -> Option<String> {
    let reasons: Vec<String> = refused.iter().map(|(id, reason)| format!("#{id}: {reason}")).collect();
    (!reasons.is_empty()).then(|| {
        format!(
            "{} can't run on {} of these records. {}",
            action.label(),
            reasons.len(),
            reasons.join(" ")
        )
    })
}

/// Why `action` can't run on `row`, from its `can_run` over only the declared columns and the key,
/// in the requester's language. A row that lacks a declared column can't be checked, so it's
/// refused.
pub(crate) fn refusal(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    row: &Value,
) -> Option<String> {
    refusal_traced(res, action, ctx, row, &mut NoTrace)
}

/// [`refusal`], recording what `can_run` said into `trace`.
pub(crate) fn refusal_traced<T: Trace>(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &AdminContext,
    row: &Value,
    trace: &mut T,
) -> Option<String> {
    let said = |refusal: crate::action::Refusal| ctx.localize(refusal.text());
    let id = || match row.get(res.id_field()) {
        Some(Value::String(id)) => id.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    let unchecked = |trace: &mut T| {
        trace.decides(CheckKind::CanRun, Verdict::Denied, || {
            format!("record `{}` lacks a column `can_run` reads", id())
        });
        Some(said(crate::action::Refusal::unchecked()))
    };
    let Some(row) = row.as_object() else {
        return unchecked(trace);
    };
    let mut visible = Row::new();
    for column in action.can_run_columns() {
        let Some(value) = row.get(*column) else {
            return unchecked(trace);
        };
        visible.insert((*column).to_owned(), value.clone());
    }
    if let Some(key) = row.get(res.id_field()) {
        visible.insert(res.id_field().to_owned(), key.clone());
    }
    if let Some(reason) = action.can_run(ctx, &visible) {
        let reason = said(reason);
        trace.decides(CheckKind::CanRun, Verdict::Denied, || {
            format!("`can_run` refused record `{}`: {reason}", id())
        });
        return Some(reason);
    }
    // `can_run` must pass for the owner's live actor too (resolved by
    // `authorize_action`, which every path runs first; unresolved, the record is refused).
    let owner_refused = match ctx.cached_owner() {
        Some(None) => None,
        Some(Some(owner)) => action.can_run(&owner, &visible).map(said),
        None => return unchecked(trace),
    };
    match owner_refused {
        Some(reason) => {
            trace.decides(CheckKind::CanRun, Verdict::Denied, || {
                format!(
                    "`can_run` refused record `{}` for {}: {reason}",
                    id(),
                    ctx.owner_label()
                )
            });
            Some(reason)
        }
        None => {
            trace.check(CheckKind::CanRun, Verdict::Allowed, || {
                format!("`can_run` allows record `{}`", id())
            });
            None
        }
    }
}

/// Whether `mode` has the owner confirm a write with `side_effect`: `Standard` a destructive one.
pub(crate) fn mode_confirms(mode: crate::AccessMode, side_effect: SideEffect) -> bool {
    mode == crate::AccessMode::Standard && side_effect == SideEffect::Destructive
}

/// The owner who confirms a request: no org approval, a delegated actor, and a mode
/// that has its owner confirm `side_effect`.
pub(crate) fn confirmation_owner(policy: &ApprovalPolicy, actor: &Actor, side_effect: SideEffect) -> Option<String> {
    match (policy, &actor.on_behalf_of) {
        (ApprovalPolicy::None, Some(owner)) if mode_confirms(actor.access_mode, side_effect) => Some(owner.clone()),
        _ => None,
    }
}

/// The owner who confirms `actor`'s delete of a record of `res`: only a permanent one waits.
pub(crate) fn delete_confirmer<'a>(res: &dyn ErasedResource, actor: &'a Actor) -> Option<&'a str> {
    let effect = if res.store().soft_delete_column().is_some() {
        SideEffect::Mutating
    } else {
        SideEffect::Destructive
    };
    actor
        .on_behalf_of
        .as_deref()
        .filter(|_| mode_confirms(actor.access_mode, effect))
}

/// Whether `res`'s store holds a delete's request and the delete itself in one transaction: only
/// one on the default connection does.
pub(crate) fn holds_delete_request(res: &dyn ErasedResource) -> bool {
    res.store().db_connection() == Some(None)
}

/// Whether `rt` can take an owner's confirmation: only a person signed in to the panel's browser
/// session confirms, so a panel without a web path can't.
pub(crate) fn takes_confirmations(rt: &PanelRuntime) -> bool {
    rt.web_path().is_some()
}

/// The refusal of a request `owner` would have to confirm on a panel that can't take it, naming
/// the owner as people see them.
pub(crate) async fn confirmation_unavailable(rt: &PanelRuntime, owner: &str) -> BackroomError {
    let names = crate::actors::names(rt, &[(crate::ActorKind::Human, owner.to_owned())]).await;
    let owner = names.name_of(crate::ActorKind::Human, owner);
    BackroomError::Forbidden(msg!("refusal.confirmation_unavailable", owner = owner))
}

/// The approval policy for `ctx`, asked for the actor and for its owner's live actor:
/// the actor's when it requires approval, else the owner's when that does. One org decision
/// satisfies both.
pub(crate) fn approval_for(action: &dyn ErasedAction, ctx: &AdminContext) -> ApprovalPolicy {
    let policy = action.approval(ctx);
    if matches!(policy, ApprovalPolicy::Required { .. }) {
        return policy;
    }
    match ctx.cached_owner() {
        Some(Some(owner)) => action.approval(&owner),
        Some(None) => policy,
        // Read before authorization (a tool listing's hint): the kernel asks again where it
        // decides, after `authorize_action` resolved the owner.
        None => policy,
    }
}

/// The record- and single-target actions `ctx`'s actor may run on record `row`, each with why it
/// can't (`None` when it can). Actions whose scope leaves the record out are absent.
///
/// Every check runs in the contexts a run uses (`run_action`): the action is authorized, and
/// `can_run` decides, in the request's own context with no trash mode; its targets load under
/// `Op::Get` in `Trashed::Only` for a built-in and `Trashed::Without` for any other action. So a
/// policy that reads the trash mode answers here as it will there.
///
/// `from_get`: `row` was read under `Op::Get` in that same target context (a live record page),
/// so an unrestricted action needs no query. Otherwise every action is checked against `Op::Get`
/// ∩ its own scope, as a run loads its targets; without `Get` nothing is offered.
///
/// # Errors
///
/// The store's or a policy's error (a refusal only drops the action).
pub(crate) async fn record_actions(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    row: &Value,
    trashed: bool,
    from_get: bool,
) -> BackroomResult<std::collections::BTreeMap<String, Option<String>>> {
    record_actions_named(res, ctx, id, row, trashed, from_get, None).await
}

/// Whether `ctx`'s actor may run the record action `name` on record `id` now, exactly as
/// [`record_actions`] (and so a run) decides it, checking that action only.
pub(crate) async fn may_run_on(res: &dyn ErasedResource, ctx: &AdminContext, id: &str, name: &str) -> bool {
    // Only the lifecycle built-ins act on trashed records.
    let trashed = res
        .action(name)
        .is_some_and(|action| action.builtin().is_some_and(|builtin| builtin.op.is_trashed()));
    record_actions_named(res, ctx, id, &Value::Null, trashed, false, Some(name))
        .await
        .is_ok_and(|actions| matches!(actions.get(name), Some(None)))
}

async fn record_actions_named(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    row: &Value,
    trashed: bool,
    from_get: bool,
    only: Option<&str>,
) -> BackroomResult<std::collections::BTreeMap<String, Option<String>>> {
    record_actions_traced::<NoTrace>(res, ctx, id, row, trashed, from_get, only, &mut |_, _| {}).await
}

/// [`record_actions`], handing `sink` each visited action's trace: up to the step that dropped
/// it, or through `can_run` on the row that matched.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_actions_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    row: &Value,
    trashed: bool,
    from_get: bool,
    only: Option<&str>,
    sink: &mut impl FnMut(&str, T),
) -> BackroomResult<std::collections::BTreeMap<String, Option<String>>> {
    let (base, target) = run_contexts(ctx, trashed);
    let read_alike = from_get && ctx.trashed() == target.trashed();
    let mut actions = std::collections::BTreeMap::new();
    // `Get`'s scope in the targets' context, once: `None` when the actor has no `Get` there.
    let mut get_scope: Option<Option<Option<FilterExpr>>> = None;
    let mut get_trace = T::default();
    for action in res.actions() {
        let action = action.as_ref();
        if action.target() == ActionTarget::Standalone {
            continue;
        }
        // Built-ins act on trashed records only, other actions on live ones (the trash marker is
        // always in the state row).
        // The relation built-ins act on live records.
        let applies = only.is_none_or(|name| name == action.name())
            && action.builtin().is_some_and(|builtin| builtin.op.is_trashed()) == trashed;
        let mut trace = T::default();
        // A `reveals` action the actor couldn't run is absent, as it is from discovery.
        if let Err(error) = action.input_schema() {
            trace.decides(CheckKind::Input, Verdict::Denied, || {
                format!("`{}`'s input schema is invalid: {error}", action.name())
            });
            if applies {
                sink(action.name(), trace);
            }
            continue;
        }
        if reveal_refusal(action, &base).is_some() {
            trace.decides(CheckKind::Reveal, Verdict::Denied, || reveal_detail(action));
            if applies {
                sink(action.name(), trace);
            }
            continue;
        }
        if gated_out(action, &base) {
            trace.decides(CheckKind::Impersonation, Verdict::Denied, || {
                format!(
                    "while viewing as someone, a run with the `{:?}` gate isn't offered",
                    run_gate(action, &base)
                )
            });
            if applies {
                sink(action.name(), trace);
            }
            continue;
        }
        if !applies {
            continue;
        }
        let scope = match authorize_action_traced(res, action, &base, &mut trace).await {
            Ok(scope) => scope,
            Err(error) if error.is_forbidden() => {
                sink(action.name(), trace);
                continue;
            }
            Err(error) => return Err(error),
        };
        let reason = if scope.is_none() && read_alike {
            refusal_traced(res, action, &base, row, &mut trace)
        } else {
            if get_scope.is_none() {
                get_scope = Some(
                    match authorize_traced(res, &target, Op::Get, false, &mut get_trace).await {
                        Ok(scope) => Some(scope),
                        Err(error) if error.is_forbidden() => None,
                        Err(error) => return Err(error),
                    },
                );
            }
            let Some(Some(get)) = get_scope.clone() else {
                trace.absorb(&get_trace, true);
                trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                    "the actor has no `Get` on the targets".to_owned()
                });
                sink(action.name(), trace);
                continue;
            };
            trace.absorb(&get_trace, false);
            // Both scopes together, as a run checks them, and `can_run` on the row that matched.
            let both = FilterExpr::and_opt(get, scope);
            // For a hypothetical actor, the rules whose placeholder may have kept the row out.
            let unresolved = match (&both, trace.explain().is_some()) {
                (Some(both), true) => crate::security::enforce::symbolic_rules_text(both),
                _ => String::new(),
            };
            match res.store().get(&target, id.to_owned(), both).await? {
                Some(current) => {
                    trace.check(CheckKind::RowScope, Verdict::Allowed, || {
                        format!("record `{id}` is in the `Get` scope and the action's")
                    });
                    refusal_traced(res, action, &base, &current, &mut trace)
                }
                None if !unresolved.is_empty() => {
                    trace.decides(CheckKind::RowScope, Verdict::Conditional, || {
                        format!("record `{id}` depends on {unresolved} (needs a concrete actor)")
                    });
                    sink(action.name(), trace);
                    continue;
                }
                None => {
                    trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                        if trashed {
                            format!("record `{id}` isn't in the trash, or isn't in the `Get` scope and the action's")
                        } else {
                            format!("record `{id}` isn't in the `Get` scope and the action's (or doesn't exist)")
                        }
                    });
                    sink(action.name(), trace);
                    continue;
                }
            }
        };
        sink(action.name(), trace);
        actions.insert(action.name().to_owned(), reason);
    }
    Ok(actions)
}

/// The contexts a run checks an action in: the request's own (no trash mode) for the action's
/// authorization and `can_run`, and the targets' (`Trashed::Only` for a built-in) for `Op::Get`.
fn run_contexts(ctx: &AdminContext, builtin: bool) -> (AdminContext, AdminContext) {
    let base = ctx.with_trashed(Trashed::Without);
    let target = if builtin {
        ctx.with_trashed(Trashed::Only)
    } else {
        base.clone()
    };
    (base, target)
}

/// Which rows of a list page [`list_row_actions`] checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// Rows in trash: the lifecycle built-ins (`@restore`, `@force_delete`).
    Trashed,
    /// Live rows: the resource's own row-placed actions.
    Live,
}

/// The top-level conjuncts of `expr`, with nested conjunctions flattened.
fn conjuncts<'a>(expr: &'a FilterExpr, into: &mut Vec<&'a FilterExpr>) {
    match expr {
        FilterExpr::And(items) if !items.is_empty() => items.iter().for_each(|item| conjuncts(item, into)),
        expr => into.push(expr),
    }
}

/// The actions each row of a list page offers, checked as [`record_actions`] checks one record but
/// for the page at once: each policy once, in the run's own contexts, and `can_run` per row. Every
/// row with a key is in the answer: an action it may run maps to `null`, one its `can_run` refuses
/// to the reason, and one out of its reach is left out.
///
/// The rows passed the list's own read (`listed`: its scope and filter). An action whose
/// `Op::Get` ∩ scope is unrestricted, or (on a live list read without trash) whose every conjunct
/// is one the list already applied, matches every row with no query, since those rows were just
/// read through the same predicates; any other asks once which rows match (`key IN (page)` ∩
/// that scope, in the targets' trash mode), shared by every action with the same scope.
///
/// # Errors
///
/// The store's or a policy's error.
pub(crate) async fn list_row_actions(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    listed: &[&FilterExpr],
    rows: &[&Value],
    kind: RowKind,
    view: Option<&str>,
) -> BackroomResult<crate::security::enforce::RowActions> {
    let key = res.id_field();
    let page: Vec<(String, &Value)> = rows
        .iter()
        .filter_map(|row| row.get(key).and_then(enforce::key_text).map(|id| (id, *row)))
        .collect();
    let mut offered: crate::security::enforce::RowActions = page
        .iter()
        .map(|(id, _)| (id.clone(), std::collections::BTreeMap::new()))
        .collect();
    if page.is_empty() {
        return Ok(offered);
    }
    let trashed = kind == RowKind::Trashed;
    let (base, target) = run_contexts(ctx, trashed);
    let get = match authorize(res, &target, Op::Get).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Ok(offered),
        Err(error) => return Err(error),
    };
    // A predicate the list applied in the targets' own trash mode already holds for every row.
    let mut applied = Vec::new();
    if !trashed && ctx.trashed() == Trashed::Without {
        listed.iter().for_each(|expr| conjuncts(expr, &mut applied));
    }
    let covered = |expr: &Option<FilterExpr>| {
        expr.as_ref().is_none_or(|expr| {
            let mut parts = Vec::new();
            conjuncts(expr, &mut parts);
            parts.iter().all(|part| applied.contains(part))
        })
    };
    let get_covered = covered(&get);
    // The rows each distinct scope matched, read once.
    let mut matched_by: Vec<(FilterExpr, Vec<Value>)> = Vec::new();
    let all: Vec<Value> = page.iter().map(|(_, row)| (*row).clone()).collect();
    for action in res.actions() {
        let action = action.as_ref();
        let wanted = match kind {
            RowKind::Trashed => action.builtin().is_some_and(|builtin| builtin.op.is_trashed()),
            RowKind::Live => action.builtin().is_none() && action.placement().contains(crate::action::Placement::ROW),
        };
        if !wanted
            || (!action.placement_views().is_empty()
                && !view.is_some_and(|name| action.placement_views().contains(&name)))
            || action.target() == ActionTarget::Standalone
            || action.input_schema().is_err()
            || reveal_refusal(action, &base).is_some()
            || gated_out(action, &base)
        {
            continue;
        }
        let scope = match authorize_action(res, action, &base).await {
            Ok(scope) => scope,
            Err(error) if error.is_forbidden() => continue,
            Err(error) => return Err(error),
        };
        let scope_covered = covered(&scope);
        let matched: &[Value] = match FilterExpr::and_opt(get.clone(), scope) {
            None => &all,
            Some(_) if get_covered && scope_covered => &all,
            Some(both) => {
                let at = match matched_by.iter().position(|(seen, _)| *seen == both) {
                    Some(at) => at,
                    None => {
                        let query = crate::resource::ListQuery {
                            page: 1,
                            per_page: page.len() as u64,
                            filter: Some(FilterExpr::In {
                                col: key.to_owned(),
                                vals: page
                                    .iter()
                                    .filter_map(|(_, row)| row.get(key).and_then(enforce::key_value))
                                    .collect(),
                            }),
                            ..crate::resource::ListQuery::default()
                        };
                        let rows = res.store().list(&target, query, Some(both.clone())).await?.data;
                        matched_by.push((both, rows));
                        matched_by.len() - 1
                    }
                };
                &matched_by[at].1
            }
        };
        for row in matched {
            let Some(id) = row.get(key).and_then(enforce::key_text) else {
                continue;
            };
            if let Some(names) = offered.get_mut(&id) {
                names.insert(action.name().to_owned(), refusal(res, action, &base, row));
            }
        }
    }
    Ok(offered)
}
