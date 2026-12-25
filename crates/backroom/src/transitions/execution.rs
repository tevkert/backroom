//! Conditional writes and the set of checked keys passed to action bodies.

use super::*;

use super::binding::{Presentation, derived_refusal};

/// The error that rolls back a `fail_all` guard's savepoint on a miss; only this exact error
/// means no rows should move.
const MISSED: &str = "backroom: a transition guard missed a target";

/// Move only the locked records still in a source state.
async fn guard(transition: &Transition, edge: &Edge, actor: &Actor, ids: &[String]) -> BackroomResult<Vec<String>> {
    let key = if edge.involves_actor() {
        let ActorKey::Key(key) = transition.guard.actor_key(actor) else {
            return Err(BackroomError::Forbidden(msg!("refusal.no_actor_key")));
        };
        Some(key)
    } else {
        None
    };
    let to = match edge.destination() {
        Endpoint::Value(value) => value,
        Endpoint::Null => &Value::Null,
        Endpoint::Actor => key
            .as_ref()
            .ok_or_else(|| BackroomError::Forbidden(msg!("refusal.no_actor_key")))?,
    };
    transition.guard.moves(&edge.from, to, key.as_ref(), ids).await
}

/// Return false only on a confirmed miss. Database errors (including rollback failures) propagate.
pub(crate) async fn all_or_none(
    connection: Option<Option<&'static str>>,
    count: usize,
    work: impl Future<Output = BackroomResult<Vec<String>>>,
) -> BackroomResult<bool> {
    let result = crate::security::enforce::transaction(connection, async move || {
        if work.await?.len() != count {
            return Err(BackroomError::Internal(MISSED.to_owned()));
        }
        Ok(())
    })
    .await;
    match result {
        Ok(()) => Ok(true),
        Err(BackroomError::Internal(message)) if message == MISSED => Ok(false),
        Err(error) => Err(error),
    }
}

/// A miss can be reported only as far as the requester may still see the record.
async fn current(
    rt: &crate::PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
) -> BackroomResult<Option<Value>> {
    match crate::security::enforce::get(rt, ctx, res.slug(), id).await {
        Ok(row) => Ok(Some(row)),
        Err(BackroomError::NotFound | BackroomError::Forbidden(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// A skipping action and a queued chunk both keep every successful move.
pub(crate) async fn guard_each(
    rt: &crate::PanelRuntime,
    res: &dyn ErasedResource,
    action: &str,
    ctx: &AdminContext,
    ids: &mut Vec<String>,
    skips: &mut Vec<crate::runs::SkippedTarget>,
) -> BackroomResult<bool> {
    let Some((transition, edge)) = bound(res, action) else {
        return Ok(false);
    };
    #[cfg(feature = "testing")]
    crate::testing::transition_guard_point().await;
    let moved = guard(transition, edge, &ctx.actor, ids).await?;
    if moved.len() != ids.len() {
        let passed: HashSet<_> = moved.iter().collect();
        for id in ids.iter().filter(|id| !passed.contains(id)) {
            let row = current(rt, res, ctx, id).await?;
            let reason = row
                .as_ref()
                .and_then(|row| derived_refusal(res, action, &ctx.actor, row))
                .map_or_else(
                    || ctx.localize(&msg!("action.transition_moved_plain")),
                    |text| ctx.localize(&text),
                );
            skips.push(crate::runs::SkippedTarget::new(id.clone(), "refused", Some(reason)));
        }
        *ids = moved;
    }
    Ok(true)
}

/// Inside the transaction that locked and snapshotted these keys, move them before the
/// direct or approved action runs. A completed miss follows normal audit and settlement.
pub(crate) async fn prepare(
    rt: &crate::PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    ctx: &mut AdminContext,
    ids: &mut Vec<String>,
    rejected: &mut Vec<crate::runs::SkippedTarget>,
) -> BackroomResult<Option<crate::ActionResponse>> {
    let Some((transition, edge)) = bound(res, action.name()) else {
        return Ok(None);
    };
    if action.on_refusal() == crate::action::OnRefusal::SkipAndReport {
        let total = ids.len();
        guard_each(rt, res, action.name(), ctx, ids, rejected).await?;
        if ids.is_empty() {
            return Ok(Some(
                crate::ActionResponse::danger(ctx.localize(&msg!("action.transition_moved_plain")))
                    .with_data(json!({"updated":0,"total":total})),
            ));
        }
    } else {
        #[cfg(feature = "testing")]
        crate::testing::transition_guard_point().await;
        if !all_or_none(
            crate::approvals::action_connection(res),
            ids.len(),
            guard(transition, edge, &ctx.actor, ids),
        )
        .await?
        {
            return lost_reply(rt, res, ctx, action.name(), ids).await.map(Some);
        }
    }
    #[cfg(feature = "testing")]
    crate::testing::after_move_point().await;
    transition.guard.verify(ids).await?;
    *ctx = ctx.clone().with_action_targets(Some(pinned()));
    Ok(None)
}

/// The checked targets a body gets after the guard: the moved keys alone, without the scope or
/// a frozen query, which the move itself may no longer satisfy. They were authorized and locked
/// before the move.
pub(crate) fn pinned() -> crate::resource::CheckedTargets {
    let mut checked = crate::resource::CheckedTargets::new(laravel::db::all(Vec::<laravel::db::Condition>::new()));
    checked.lock = true;
    checked
}

pub(crate) fn verify_keys<M: Model>(keys: &[M::Key], models: &[M]) -> BackroomResult<()> {
    let found: HashSet<_> = models.iter().map(|model| M::META.key.get(model)).collect();
    if found.len() != keys.len() || keys.iter().any(|key| !found.contains(key)) {
        return Err(BackroomError::Internal("a moved transition target is missing".into()));
    }
    Ok(())
}

/// The reply of a `fail_all` run whose guard missed: nothing ran. For one target it says where
/// the record is now, as the requester may see it.
async fn lost_reply(
    rt: &crate::PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    action: &str,
    ids: &[String],
) -> BackroomResult<crate::action::ActionResponse> {
    let total = ids.len();
    let mut data = json!({ "updated": 0, "total": total });
    let mut message = msg!("action.transition_moved_plain");
    if let ([id], Some((transition, _))) = (ids, bound(res, action)) {
        let now = current(rt, res, ctx, id)
            .await?
            .and_then(|row| row.get(transition.column).cloned());
        if let Some(now) = now.as_ref().filter(|value| !value.is_null()) {
            let shown = Presentation::of(res.field(transition.column), transition.column);
            message = msg!(
                "action.transition_moved",
                field = crate::i18n::app(&shown.field),
                value = crate::i18n::app(&shown.value(now))
            );
        }
        data["status"] = now.unwrap_or(Value::Null);
    }
    Ok(crate::action::ActionResponse::danger(ctx.localize(&message)).with_data(data))
}
