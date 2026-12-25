//! An action's targets: loading them inside the actor's scopes, and an "all matching" request's
//! frozen query and its members.

use super::*;

/// The most targets an "all matching" action may take (`max_targets`).
pub const MAX_MATCHING: usize = 1_000;

/// Why a frozen key of an "all matching" request is skipped once it no longer matches the query
/// in the requester's current scope.
pub(crate) const NO_LONGER_MATCHES: &str = "No longer matches.";

/// `n` with thousands separators (`1,000`).
pub(super) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The frozen query of a run or an approval as `ctx`'s actor may see it: shown to an
/// actor with `Op::List` on the resource whose list validation accepts it, otherwise hidden.
/// Returns `(query, hidden)`.
pub(crate) async fn query_view(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    stored: Option<&str>,
) -> (Option<TargetQuery>, bool) {
    let Some(stored) = stored else {
        return (None, false);
    };
    let Some(res) = rt.resource(slug) else {
        return (None, true);
    };
    let Ok(query) = serde_json::from_str::<TargetQuery>(stored) else {
        return (None, true);
    };
    let Ok(request) = query.list_request() else {
        return (None, true);
    };
    match enforce::validate_list_query(rt, res.as_ref(), ctx, request).await {
        Ok(_) => (Some(query), false),
        Err(_) => (None, true),
    }
}

/// Which of `ids` (keys the caller already found under `get_scope`, the `Get` ∩ action scope) are
/// still members of the frozen query `listed`: they match its filters, search and view inside the
/// `List` scope too (one key selection; the caller passes at most 500 keys).
pub(crate) async fn members_of(
    res: &dyn ErasedResource,
    listed: &enforce::ListScope,
    get_scope: Option<FilterExpr>,
    ids: &[String],
) -> BackroomResult<std::collections::BTreeSet<String>> {
    if ids.is_empty() {
        return Ok(std::collections::BTreeSet::new());
    }
    let mut query = listed.validated.query.clone();
    let keys = FilterExpr::In {
        col: res.id_field().to_owned(),
        vals: ids.iter().cloned().map(crate::security::FilterValue::Str).collect(),
    };
    query.filter = FilterExpr::and_opt(query.filter, Some(keys));
    let scope = FilterExpr::and_opt(listed.scope.clone(), get_scope);
    // With the query's relation terms (built for `listed.ctx`); a lost query has none.
    let found = crate::relations::seam::list_keys(res, listed, query, scope, ids.len() as u64).await?;
    Ok(found.into_iter().collect())
}

/// How many keys one membership check selects (per-target hashes over all rows in
/// chunks of 200).
const MEMBERSHIP_CHUNK: usize = 200;

/// The rows of `ids` that still belong to the frozen query `listed` as `ctx`'s actor sees it now:
/// in its `Get` ∩ action scope and a member of the query (`None` for the rest, in `ids` order),
/// read 200 keys at a time, locked when `lock` is set.
pub(crate) async fn select_members(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    ids: &[String],
    listed: &enforce::ListScope,
    action_scope: Option<FilterExpr>,
    lock: bool,
) -> BackroomResult<Vec<Option<Value>>> {
    let get_scope = target_scope(res, ctx, action_scope).await?;
    let mut selected = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(MEMBERSHIP_CHUNK) {
        let rows = res.store().get_many(ctx, chunk, get_scope.clone(), lock).await?;
        let present: Vec<String> = chunk
            .iter()
            .zip(&rows)
            .filter(|(_, row)| row.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let members = members_of(res, listed, get_scope.clone(), &present).await?;
        selected.extend(
            chunk
                .iter()
                .zip(rows)
                .map(|(id, row)| row.filter(|_| members.contains(id))),
        );
    }
    Ok(selected)
}

/// Loads every target inside the actor's `Op::Get` scope intersected with the action scope. Any
/// missing or out-of-scope ID aborts the whole batch with `404`. Returns unprojected rows.
pub(crate) async fn load_targets(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    target_ids: &[String],
    action_scope: Option<FilterExpr>,
    lock: bool,
) -> BackroomResult<Vec<Value>> {
    if target_ids.is_empty() {
        return Ok(Vec::new());
    }
    let scope = target_scope(res, ctx, action_scope).await?;
    if target_ids.len() > MAX_TARGETS {
        // A run's large target set: batched key lookups, not one statement per key.
        return res
            .store()
            .get_many(ctx, target_ids, scope, lock)
            .await?
            .into_iter()
            .map(|row| row.ok_or(BackroomError::NotFound))
            .collect();
    }
    let mut rows = Vec::with_capacity(target_ids.len());
    for id in target_ids {
        let row = if lock {
            res.store().get_for_update(ctx, id.clone(), scope.clone()).await?
        } else {
            res.store().get(ctx, id.clone(), scope.clone()).await?
        };
        rows.push(row.ok_or(BackroomError::NotFound)?);
    }
    Ok(rows)
}

/// The scope targets are checked in: the actor's `Op::Get` scope and the action scope.
pub(crate) async fn target_scope(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    action_scope: Option<FilterExpr>,
) -> BackroomResult<Option<FilterExpr>> {
    Ok(FilterExpr::and_opt(authorize(res, ctx, Op::Get).await?, action_scope))
}

/// The context `run_json` gets: `ctx` carrying the predicate the targets were checked under (the
/// scope, the base clause, and the trash slot; the loaders add their own keys), so
/// `Targets::models()` and `One::model()` return exactly the checked set, locking the rows when
/// `lock` is set (direct actions). For an "all matching" run, `listed` is its frozen query as the
/// requester's list validation accepted it at start: the loaders then also keep to the query in
/// the requester's `List` scope ([`narrow_to_query`]), as every chunk does, evaluated again at
/// each unlocked load ([`loadable`]).
pub(crate) async fn checked_context(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    target_ids: &[String],
    action_scope: Option<FilterExpr>,
    lock: bool,
    listed: Option<&enforce::ListScope>,
) -> BackroomResult<AdminContext> {
    if target_ids.is_empty() {
        return Ok(ctx.clone());
    }
    let scope = target_scope(res, ctx, action_scope).await?;
    let mut checked = res.store().checked_targets(ctx, target_ids, scope).await?;
    if let (Some(checked), Some(listed)) = (checked.as_mut(), listed) {
        let base = checked.predicate.clone();
        // At start, as validated: a store that can't express the query refuses here.
        narrow_to_query(res, listed, checked)?;
        checked.listed = Some(std::sync::Arc::new(Relisted {
            panel: ctx.panel().to_owned(),
            slug: res.slug().to_owned(),
            base,
            listed: listed.clone(),
        }));
    }
    Ok(ctx.with_action_targets(checked.map(|mut checked| {
        checked.lock = lock;
        checked
    })))
}

/// An "all matching" run's frozen query, kept for its unlocked loads ([`loadable`]): the checked
/// predicate without the query, and the query as the requester's list validation accepted it at
/// start.
pub(crate) struct Relisted {
    /// The panel the run belongs to.
    panel: String,
    slug: String,
    base: laravel::db::Condition,
    listed: enforce::ListScope,
}

/// The predicate an unlocked load (`Targets::models`, `Chunk::models`, `One::model`) applies now:
/// `checked` itself, or for an "all matching" run its checked predicate narrowed to the frozen
/// query in the requester's `List` scope as the access policy answers **at this load**
/// ([`narrow_to_query`]), so a target the requester may no longer list is no longer read.
///
/// # Errors
///
/// `403` when the requester may no longer list the resource (or its store can't apply the
/// query), or the policy's error.
pub(crate) async fn loadable(checked: &CheckedTargets) -> BackroomResult<std::borrow::Cow<'_, CheckedTargets>> {
    let Some(relisted) = checked.listed.as_deref() else {
        return Ok(std::borrow::Cow::Borrowed(checked));
    };
    let rt = crate::panels::runtime(&relisted.panel).await?;
    let res = enforce::resource(&rt, &relisted.slug)?.as_ref();
    // --- In place of the rebuild from the start's validation,
    // the frozen `TargetQuery` (carried on the relation spec) validated again for the requester
    // at this load, as the chunk fence validates it: its `List` scope and its relation terms are
    // the policy's answers now, never the run start's.
    let listed = crate::relations::seam::at_load(&rt, res, &relisted.listed).await?;
    let mut current = checked.clone();
    current.predicate = relisted.base.clone();
    current.listed = None;
    narrow_to_query(res, &listed, &mut current)?;
    Ok(std::borrow::Cow::Owned(current))
}

/// `checked` narrowed to the frozen query `listed` (its filters, search and view) inside the
/// `List` scope `listed` carries: the one predicate an "all matching" run's loaders apply, at
/// start ([`checked_context`]) and in every chunk fence. Further predicates on the
/// query (the relation terms) belong here too.
///
/// # Errors
///
/// `403` for a store that can't express the query as a predicate, or the store's compile error.
pub(crate) fn narrow_to_query(
    res: &dyn ErasedResource,
    listed: &enforce::ListScope,
    checked: &mut CheckedTargets,
) -> BackroomResult<()> {
    // --- A frozen query whose relation terms the requester lost matches nothing.
    if listed.relations.is_lost() {
        checked.predicate = checked.predicate.clone() & crate::relations::never();
        return Ok(());
    }
    let mut query = listed.validated.query.clone();
    query.filter = FilterExpr::and_opt(query.filter, listed.scope.clone());
    let condition = res
        .store()
        .query_predicate(&listed.ctx, &query, &listed.relations.terms)?
        .ok_or_else(|| BackroomError::Forbidden("This resource can't apply the run's query.".into()))?;
    checked.predicate = checked.predicate.clone() & condition;
    Ok(())
}
