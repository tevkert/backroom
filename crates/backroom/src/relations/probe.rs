//! Test probes over relation plans (`features = ["testing"]`; not a public API).
//!
//! Each probe plans one declaration for one actor and runs one rendering of `relations::sql` the
//! way a reader will: batched values, a correlated sort, an uncorrelated search, a predicate, or a
//! tab's membership. The source side is read straight from its table (no source scope), so a
//! result shows exactly what the plan's target sets let through. `None` means the actor has no
//! plan (the field is absent for them).

use std::collections::{BTreeMap, BTreeSet};

use laravel::db::{self, Builder, col};
use serde_json::Value;

use super::DeclId;
use super::paths::Decl;
use super::plan::{EligibleOp, Extra, Purpose, Reads, RelationPlan, plan_with};
use super::sql::{self, Aliases, Layout};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::security::FilterExpr;

/// Which target set a probe plans with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Read {
    /// The display set, live rows only (counts, sums, keys, predicates, sorts, search).
    Display,
    /// The display set of via values and many labels (trashed rows for trash-access actors).
    Values,
    /// The eligible set of a write.
    Eligible,
}

impl Read {
    const fn purpose(self) -> Purpose {
        match self {
            Self::Display => Purpose::Display,
            Self::Values => Purpose::DisplayValues,
            Self::Eligible => Purpose::Eligible(EligibleOp::Set),
        }
    }
}

/// What a batched read found: values by key text, and the truncated parents of a many field.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Probed {
    /// The values by key text.
    pub values: BTreeMap<String, Value>,
    /// The parents with more than `max_items` keys.
    pub truncated: BTreeSet<String>,
}

fn decl<'a>(rt: &'a PanelRuntime, slug: &str, field: &str) -> BackroomResult<&'a Decl> {
    rt.relations()
        .get(&DeclId::new(slug, field))
        .ok_or(BackroomError::NotFound)
}

async fn planned_with(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    read: Read,
    extra: Extra<'_>,
) -> BackroomResult<Option<RelationPlan>> {
    plan_with(rt, ctx, decl(rt, slug, field)?, read.purpose(), extra).await
}

/// Whether `ctx`'s actor has a plan for `slug.field` (the field's read, every target column's
/// read and `Op::List` hold).
///
/// # Errors
///
/// An unknown declaration, or the plan's own error.
pub async fn planned(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    read: Read,
) -> BackroomResult<bool> {
    Ok(planned_with(rt, ctx, slug, field, read, Extra::default())
        .await?
        .is_some())
}

/// The aliases `slug.field`'s statement uses (each target, then its pivot), as boot checks them.
///
/// # Errors
///
/// An unknown declaration.
pub fn aliases(rt: &PanelRuntime, slug: &str, field: &str) -> BackroomResult<Vec<String>> {
    let decl = decl(rt, slug, field)?;
    let source = decl.hops.first().map_or("", |hop| hop.source_model.table);
    Ok(Layout::allocate(decl, source, &mut Aliases::for_decl(decl)).aliases())
}

/// The batched read of `slug.field` over `keys` (the parents' FKs for via, the parents' keys
/// otherwise).
///
/// # Errors
///
/// A database error, or a sum too large to show exactly.
pub async fn values(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    read: Read,
    keys: &[Value],
) -> BackroomResult<Option<Probed>> {
    let Some(plan) = planned_with(rt, ctx, slug, field, read, Extra::default()).await? else {
        return Ok(None);
    };
    let filled = sql::fetch(&plan, keys).await?;
    Ok(Some(Probed {
        values: filled.values,
        truncated: filled.truncated,
    }))
}

/// A many field's keys for one parent (the one-parent form), and whether it's truncated.
///
/// # Errors
///
/// A database error.
pub async fn one(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    parent: &Value,
) -> BackroomResult<Option<(Vec<Value>, bool)>> {
    let Some(plan) = planned_with(rt, ctx, slug, field, Read::Display, Extra::default()).await? else {
        return Ok(None);
    };
    Ok(Some(sql::fetch_one(&plan, parent).await?))
}

/// The source's keys in a source query, by key.
async fn source_keys(plan: &RelationPlan, query: Builder) -> BackroomResult<Vec<Value>> {
    let key = format!("{}.{}", plan.source.qualifier, plan.source.key);
    let rows = query
        .select([col(&key)])
        .order_by(col(&key).asc())
        .into_query()
        .select()
        .await?;
    let mut keys = Vec::new();
    for row in &rows {
        keys.extend(plan.source.key_kind.decode(row, 0)?);
    }
    Ok(keys)
}

/// Every source row as `(key, sort value)`, ordered by the field's correlated sort expression (then
/// by key).
///
/// # Errors
///
/// A database error, or a field that doesn't sort.
pub async fn sorted(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    descending: bool,
) -> BackroomResult<Option<Vec<(Value, Value)>>> {
    let Some(plan) = planned_with(rt, ctx, slug, field, Read::Display, Extra::default()).await? else {
        return Ok(None);
    };
    let expr = sql::sort_expr(&plan)?;
    let key = format!("{}.{}", plan.source.qualifier, plan.source.key);
    let order = if descending {
        expr.clone().desc()
    } else {
        expr.clone().asc()
    };
    let rows = db::table(plan.source.qualifier.as_str())
        .select((col(&key), expr.alias("__probe_v")))
        .order_by(order)
        .order_by(col(&key).asc())
        .into_query()
        .select()
        .await
        .map_err(sql::sum_error)?;
    let mut sorted = Vec::new();
    for row in &rows {
        let key = plan.source.key_kind.decode(row, 0)?.unwrap_or(Value::Null);
        let value = match &plan.reads {
            Reads::Via { kind, .. } => sql::decode_value(row, 1, kind)?,
            Reads::Count => Value::from(row.try_get::<i64>(1)?),
            Reads::Sum { kind, .. } => sql::decode_sum(row, 1, kind)?,
            Reads::Keys { .. } => Value::Null,
        };
        sorted.push((key, value));
    }
    Ok(Some(sorted))
}

/// The source keys whose `slug.field` value matches `term` (the uncorrelated `IN`).
///
/// # Errors
///
/// A database error.
pub async fn search(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    term: &str,
) -> BackroomResult<Option<Vec<Value>>> {
    let extra = Extra {
        search: Some(term),
        ..Extra::default()
    };
    let Some(plan) = planned_with(rt, ctx, slug, field, Read::Display, extra).await? else {
        return Ok(None);
    };
    let Some(condition) = sql::search_in(&plan)? else {
        return Ok(Some(Vec::new()));
    };
    let query = db::table(plan.source.qualifier.as_str()).filter(condition);
    Ok(Some(source_keys(&plan, query).await?))
}

/// The source keys with (`negate = false`) or without a related row of `slug.field`'s relation
/// that matches `inner` (`has` / `doesnt_have`, `related` and its negation).
///
/// # Errors
///
/// A database error.
pub async fn having(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    negate: bool,
    inner: Option<FilterExpr>,
) -> BackroomResult<Option<Vec<Value>>> {
    let extra = Extra {
        inner: inner.as_ref(),
        ..Extra::default()
    };
    let Some(plan) = planned_with(rt, ctx, slug, field, Read::Display, extra).await? else {
        return Ok(None);
    };
    let query = db::table(plan.source.qualifier.as_str()).filter(sql::exists(&plan, negate, false)?);
    Ok(Some(source_keys(&plan, query).await?))
}

/// The target keys a many tab of `parent` lists, read from the target's table through the
/// membership condition (the target's own list adds its target set).
///
/// # Errors
///
/// A database error.
pub async fn members(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    parent: &Value,
) -> BackroomResult<Option<Vec<Value>>> {
    let Some(plan) = planned_with(rt, ctx, slug, field, Read::Display, Extra::default()).await? else {
        return Ok(None);
    };
    let Some(condition) = sql::membership(&plan, parent)? else {
        return Ok(Some(Vec::new()));
    };
    let target = &plan.hops[0].target;
    let key = format!("{}.{}", target.table, target.key);
    let rows = db::table(target.table)
        .select([col(&key)])
        .filter(condition)
        .order_by(col(&key).asc())
        .into_query()
        .select()
        .await?;
    let mut keys = Vec::new();
    for row in &rows {
        keys.extend(target.key_kind.decode(row, 0)?);
    }
    Ok(Some(keys))
}

/// Runs the async boot check (`relations::check_db`) again: pivot indexes and window functions.
///
/// # Errors
///
/// The boot error it finds.
pub async fn check_db(rt: &PanelRuntime) -> BackroomResult<()> {
    super::check_db(rt).await
}

/// `relations::ready` for `slug.field`: `Ok` once its pivot is verified, else `503 unavailable`.
///
/// # Errors
///
/// An unknown declaration, or the pivot isn't ready.
pub async fn ready(rt: &PanelRuntime, slug: &str, field: &str) -> BackroomResult<()> {
    super::ready(rt, decl(rt, slug, field)?).await
}

/// The pivot status `slug.field` was left in (`verified`, `unverified` or `missing`), or `None`
/// when it has no pivot or wasn't checked.
pub fn pivot_status(rt: &PanelRuntime, slug: &str, field: &str) -> Option<&'static str> {
    rt.relation_readiness()
        .status(&DeclId::new(slug, field))
        .map(super::PivotStatus::as_str)
}

/// Whether the many-keys window ran on `connection` (`None` for the default): `Some(true)` when
/// it did, `Some(false)` when it failed, `None` when it wasn't run.
pub fn window_status(rt: &PanelRuntime, connection: Option<&str>) -> Option<bool> {
    rt.relation_readiness().window(connection)
}

/// The keys the all-matching selection takes for `request` on `slug` (at most `limit`, in key
/// order): the `validate_list_query`, then `list_keys_related` under the actor's `List` ∩ `Get`
/// scope with the request's relation terms.
///
/// # Errors
///
/// As a list.
pub async fn keys_related(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: crate::security::enforce::ListRequest,
    limit: u64,
) -> BackroomResult<Vec<String>> {
    use crate::security::Op;
    use crate::security::enforce;

    let res = enforce::resource(rt, slug)?.as_ref();
    let listed = enforce::validate_list_query(rt, res, ctx, request).await?;
    let scope = FilterExpr::and_opt(listed.scope.clone(), enforce::authorize(res, ctx, Op::Get).await?);
    let query = listed.validated.query.clone();
    super::seam::list_keys(res, &listed, query, scope, limit).await
}

/// The keys of `slug`'s rows that `request`'s predicate (filters, search, view and relation
/// terms), validated for `validating`, selects when rebuilt with `ListScope::predicate`
/// under `live` (the run seam): read straight from the table, by key, with no scope.
///
/// # Errors
///
/// As a list's validation, or the rebuild's refusal under `live`.
pub async fn predicate_keys(
    rt: &PanelRuntime,
    validating: &AdminContext,
    live: &AdminContext,
    slug: &str,
    request: crate::security::enforce::ListRequest,
) -> BackroomResult<Vec<Value>> {
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    let listed = crate::security::enforce::validate_list_query(rt, res, validating, request).await?;
    let condition = listed.predicate(rt, live).await?;
    // The source table, from any relation declared on it (a probe for resources with one).
    let registry = rt.relations();
    let source = registry
        .iter()
        .chain(registry.predicates())
        .find(|decl| decl.id.resource() == slug)
        .and_then(|decl| decl.hops.first())
        .map(|hop| hop.source_model)
        .ok_or_else(|| BackroomError::Internal(format!("`{slug}` declares no relation")))?;
    let rows = laravel::db::table(source.table)
        .select([source.key])
        .filter(condition)
        .order_by(laravel::db::col(source.key).asc())
        .into_query()
        .select()
        .await?;
    let kind = super::sql::KeyKind::of(res);
    let mut keys = Vec::new();
    for row in &rows {
        keys.push(kind.decode(row, 0)?.unwrap_or(Value::Null));
    }
    Ok(keys)
}

/// Whether `field` of `slug` is available to `ctx`'s actor (an own field it reads, or a
/// relation-derived field it has a plan for).
///
/// # Errors
///
/// An unknown resource, or a plan's error.
pub async fn available(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, field: &str) -> BackroomResult<bool> {
    let res = crate::security::enforce::resource(rt, slug)?;
    super::eligible::available(rt, ctx, res.as_ref(), field).await
}

/// Whether `ctx`'s actor may sort `slug` by `field`.
///
/// # Errors
///
/// An unknown resource, or a plan's error.
pub async fn can_sort(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, field: &str) -> BackroomResult<bool> {
    let res = crate::security::enforce::resource(rt, slug)?;
    super::eligible::can_sort(rt, ctx, res.as_ref(), field).await
}

/// The audit entry relation writes record for `rel` of the parent row `parent` of `slug`
/// (`relation.attached` when `attached`, else `relation.detached`) with `outcome` and `keys`.
///
/// # Errors
///
/// An unknown resource or relation.
pub fn relation_audit_entry(
    rt: &PanelRuntime,
    slug: &str,
    rel: &str,
    parent: &Value,
    attached: bool,
    outcome: crate::audit::Outcome,
    keys: &[Value],
) -> BackroomResult<crate::audit::AuditEntry> {
    let res = crate::security::enforce::resource(rt, slug)?;
    if res.field(rel).is_none() {
        return Err(BackroomError::NotFound);
    }
    Ok(super::project::audit_entry(
        rt,
        res.as_ref(),
        rel,
        parent,
        attached,
        outcome,
        keys,
    ))
}

/// [`project`](super::project::project): the keys among `keys` of `rel` of the parent `parent_id`
/// of `slug` that `ctx`'s actor may see now, and their titles by key text.
///
/// # Errors
///
/// As `relations::project`.
pub async fn project(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    parent_id: &Value,
    rel: &str,
    keys: &[Value],
) -> BackroomResult<(Vec<Value>, BTreeMap<String, Value>)> {
    let projected = super::project::project(rt, ctx, slug, parent_id, rel, keys).await?;
    Ok((projected.keys, projected.titles))
}
