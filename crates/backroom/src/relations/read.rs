//! Reads of relation-derived fields: the relation side of the list
//! validation (`RelationSpec`), and the batched fill of via values, aggregates and many keys into
//! state rows.
//!
//! The fill runs after versions, record actions and audit read the state row: a
//! record's version never sees a relation value.

use std::collections::BTreeMap;

use laravel::db::Condition;
use serde_json::Value;

use super::eligible::{self, Availability};
use super::paths::{Feature, HopKind};
use super::plan::{Extra, Purpose, RelationPlan, plan, plan_with};
use super::sql;
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, RelationTerms};
use crate::security::FilterExpr;
#[cfg(feature = "testing")]
use crate::security::enforce::ListScope;
use crate::security::enforce::{self, Validated, key_text};

/// The relation side of a checked list request (the relation spec), carried
/// [`ListScope`](crate::security::enforce::ListScope) (the checked list query): the one predicate
/// form (declaration ids, inner
/// clauses and operands, never SQL), the terms compiled from it for the validating context, and
/// that actor's [`Availability`] for the fill.
#[derive(Clone, Debug)]
pub(crate) struct RelationSpec {
    pub(crate) terms: RelationTerms,
    pub(crate) availability: Availability,
    /// The source resource.
    slug: String,
    /// A derived sort: the field and whether it descends.
    sort: Option<(String, bool)>,
    /// A derived search: the term and the relation fields it matches.
    search: Option<(String, Vec<String>)>,
    /// The bound relation predicates of the query's filter (outermost nodes).
    predicates: Vec<FilterExpr>,
    /// Revocation during a run: the frozen query's relation terms no longer build for the
    /// live requester (they lost `List` on a target, or a column), so it matches nothing.
    lost: bool,
    /// The frozen query this request was validated from (`relations::seam::frozen_list_query`),
    /// so each of a run's unlocked loads validates it again.
    pub(crate) frozen: Option<Box<crate::approvals::TargetQuery>>,
}

impl RelationSpec {
    /// The relation side of `validated` (a list request of `res` that `enforce::validate_with`
    /// accepted over `availability` for `ctx`): its filter's relation predicates bound to `res`,
    /// the derived sort, the derived search and the predicates recorded, and the terms
    /// built for `ctx`.
    ///
    /// # Errors
    ///
    /// `403` for a relation predicate with no resolved relation, or as [`build`](Self::build).
    pub(crate) async fn checked(
        rt: &PanelRuntime,
        ctx: &AdminContext,
        res: &dyn ErasedResource,
        validated: &mut Validated,
        availability: Availability,
    ) -> BackroomResult<Self> {
        if let Some(filter) = validated.query.filter.take() {
            validated.query.filter = Some(bind(rt, &filter, res.slug())?);
        }
        let sort = validated
            .query
            .sort
            .as_ref()
            .filter(|sort| {
                res.field(&sort.field).is_some_and(|field| {
                    field.is_relation_derived()
                        || (field.by_title.title_sort()
                            && !sort.by_key
                            && eligible::title_decl(rt, res, &sort.field).is_some())
                })
            })
            .map(|sort| (sort.field.clone(), sort.descending));
        let search = validated
            .query
            .search
            .as_ref()
            .filter(|_| !validated.related_search.is_empty())
            .map(|search| (search.term.clone(), validated.related_search.clone()));
        let predicates = validated
            .query
            .filter
            .as_ref()
            .map(|filter| filter.related_nodes().into_iter().cloned().collect())
            .unwrap_or_default();
        let mut spec = Self {
            terms: RelationTerms::default(),
            availability,
            slug: res.slug().to_owned(),
            sort,
            search,
            predicates,
            lost: false,
            frozen: None,
        };
        spec.terms = spec.build(rt, ctx).await?;
        Ok(spec)
    }

    /// A spec whose relation terms no longer build for the live requester: it matches nothing
    /// (a revocation during a run).
    pub(crate) fn lost(res: &dyn ErasedResource, availability: Availability) -> Self {
        Self {
            terms: RelationTerms::default(),
            availability,
            slug: res.slug().to_owned(),
            sort: None,
            search: None,
            predicates: Vec::new(),
            lost: true,
            frozen: None,
        }
    }

    /// Whether the query's relation terms were lost for the live requester (it matches nothing).
    pub(crate) const fn is_lost(&self) -> bool {
        self.lost
    }

    /// Plans the spec again under `ctx` (the validating context, or the live requester at
    /// approval, run start and every chunk) and compiles its [`RelationTerms`].
    ///
    /// # Errors
    ///
    /// `403` when `ctx`'s actor has no plan for a derived sort or a relation predicate (they lost
    /// `List` on a target, or a column); a plan's error.
    pub(crate) async fn build(&self, rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<RelationTerms> {
        let res = enforce::resource(rt, &self.slug)?.as_ref();
        let mut terms = RelationTerms::default();
        if let Some((field, descending)) = &self.sort {
            let refused = || BackroomError::Forbidden(format!("You can't sort by `{field}`.").into());
            let decl = eligible::term_decl(rt, res, field).ok_or_else(refused)?;
            let plan = plan(rt, ctx, decl, Purpose::Display).await?.ok_or_else(refused)?;
            terms.sort = Some((sql::sort_expr(&plan)?, *descending));
        }
        if let Some((term, names)) = &self.search {
            for name in names {
                let Some(decl) = eligible::term_decl(rt, res, name) else {
                    continue;
                };
                let extra = Extra {
                    search: Some(term),
                    ..Extra::default()
                };
                terms.searched = true;
                // No plan (a race with a policy change): the field matches nothing.
                if let Some(plan) = plan_with(rt, ctx, decl, Purpose::Display, extra).await?
                    && let Some(condition) = sql::search_in(&plan)?
                {
                    terms.search.push(condition);
                }
            }
        }
        let no_semijoin = self.predicates.iter().map(relation_count).sum::<usize>() > sql::SEMIJOIN_MAX;
        for node in &self.predicates {
            // No plan is no predicate; never rewritten to always-true or always-false.
            let condition = super::plan::predicate(rt, ctx, node, None, no_semijoin)
                .await?
                .ok_or_else(|| BackroomError::Forbidden("This resource can't apply that filter.".into()))?;
            terms.predicates.push((node.clone(), condition));
        }
        Ok(terms)
    }
}

/// How many relation `EXISTS` `expr` compiles to, nested ones included.
pub(crate) fn relation_count(expr: &FilterExpr) -> usize {
    match expr {
        FilterExpr::Related { inner, .. } => 1 + inner.as_deref().map_or(0, relation_count),
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().map(relation_count).sum(),
        _ => 0,
    }
}

#[cfg(feature = "testing")]
impl ListScope {
    /// The query's row predicate (filters, search, view and relation terms; no scope), rebuilt
    /// under `ctx` (the checked query's predicate), as a condition on the source table,
    /// through the one store method (`ResourceStore::query_predicate`). A lost spec's predicate
    /// matches nothing. A run's loaders don't call this: the `approvals::narrow_to_query` narrows
    /// them with the terms the frozen query's validation built for the live requester.
    ///
    /// # Errors
    ///
    /// As [`RelationSpec::build`], or a store that can't apply the terms (`403`).
    pub(crate) async fn predicate(&self, rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Condition> {
        if self.relations.lost {
            return Ok(never());
        }
        let terms = self.relations.build(rt, ctx).await?;
        let res = enforce::resource(rt, &self.relations.slug)?;
        res.store()
            .query_predicate(ctx, &self.validated.query, &terms)?
            .ok_or_else(|| enforce::refuse_terms(&terms))
    }
}

/// A condition no row matches (a lost frozen query's predicate).
pub(crate) fn never() -> Condition {
    laravel::db::any(Vec::<Condition>::new())
}

/// `expr` (a clause over the resource `slug`) with every relation predicate bound to its source
/// resource: an outermost node to `slug`, a nested one to its outer relation's target. A
/// node boot didn't resolve is refused.
///
/// # Errors
///
/// `403` for a relation predicate with no resolved relation.
pub(crate) fn bind(rt: &PanelRuntime, expr: &FilterExpr, slug: &str) -> BackroomResult<FilterExpr> {
    Ok(match expr {
        FilterExpr::And(items) => FilterExpr::And(
            items
                .iter()
                .map(|item| bind(rt, item, slug))
                .collect::<BackroomResult<_>>()?,
        ),
        FilterExpr::Or(items) => FilterExpr::Or(
            items
                .iter()
                .map(|item| bind(rt, item, slug))
                .collect::<BackroomResult<_>>()?,
        ),
        FilterExpr::Related { decl, negate, inner } => {
            let refused = || BackroomError::Forbidden("This resource can't apply that filter.".into());
            let bound = if decl.is_bound() {
                if decl.resource() != slug {
                    return Err(refused());
                }
                decl.clone()
            } else {
                decl.bind(slug)
            };
            let relation = rt.relations().related(&bound).ok_or_else(refused)?;
            let target = relation.target().to_owned();
            FilterExpr::Related {
                decl: bound,
                negate: *negate,
                inner: inner
                    .as_deref()
                    .map(|inner| bind(rt, inner, &target).map(Box::new))
                    .transpose()?,
            }
        }
        other => other.clone(),
    })
}

/// One relation field a fill reads: its plan and the state-row column its batch is keyed by (a
/// via field's first-hop FK, the source key otherwise).
#[derive(Clone, Debug)]
struct Item {
    field: String,
    plan: RelationPlan,
    keyed_by: String,
    many: bool,
}

/// The planned fill of some relation fields for one actor: owned, so an export's stream can keep it
/// across chunks.
#[derive(Clone, Debug, Default)]
pub(crate) struct Filler {
    items: Vec<Item>,
    /// The source's key column, for the truncation sidecar.
    key: String,
}

/// What a fill found beside the values: by parent key text, the many fields with more than
/// `max_items` visible keys.
pub(crate) type Truncated = BTreeMap<String, Vec<String>>;

impl Filler {
    /// Plans `names` (relation-derived fields of `res`) for `ctx`'s actor: via values under the
    /// display values set, counts, sums and many keys under the live display set. A field
    /// without a plan is skipped (it stays absent).
    ///
    /// # Errors
    ///
    /// As [`plan`].
    pub(crate) async fn new(
        rt: &PanelRuntime,
        ctx: &AdminContext,
        res: &dyn ErasedResource,
        names: &[String],
    ) -> BackroomResult<Self> {
        let mut items = Vec::new();
        for name in names {
            let Some(decl) = eligible::decl(rt, res, name) else {
                continue;
            };
            let (purpose, many) = match decl.feature {
                Feature::Via { .. } => (Purpose::DisplayValues, false),
                Feature::Many { .. } => (Purpose::Display, true),
                // A predicate relation is never a field (`eligible::decl` names fields only).
                Feature::Exists => continue,
                Feature::Count { .. } | Feature::Sum { .. } => (Purpose::Display, false),
            };
            let Some(plan) = plan(rt, ctx, decl, purpose).await? else {
                continue;
            };
            let keyed_by = match decl.hops.first().map(|hop| &hop.kind) {
                Some(HopKind::BelongsTo { fk }) => (*fk).to_owned(),
                _ => plan.source.key.to_owned(),
            };
            items.push(Item {
                field: name.clone(),
                plan,
                keyed_by,
                many,
            });
        }
        Ok(Self {
            items,
            key: res.id_field().to_owned(),
        })
    }

    /// Whether there is nothing to fill.
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Fills every planned field into `rows` (state rows, in place): one batched query per field
    /// per [`sql::MAX_BATCH`] keys. A via value of a null FK or an absent target is `null`.
    ///
    /// # Errors
    ///
    /// A database error, or a sum too large to show exactly.
    pub(crate) async fn fill(&self, rows: &mut [Value]) -> BackroomResult<Truncated> {
        let mut truncated = Truncated::new();
        for item in &self.items {
            let keys: Vec<Value> = rows
                .iter()
                .filter_map(|row| row.get(&item.keyed_by).filter(|key| !key.is_null()).cloned())
                .collect();
            let filled = sql::fetch(&item.plan, &keys).await?;
            for row in rows.iter_mut() {
                let key = row.get(&item.keyed_by).and_then(key_text);
                let value = key
                    .as_ref()
                    .and_then(|key| filled.values.get(key).cloned())
                    .unwrap_or(Value::Null);
                if item.many
                    && key.as_ref().is_some_and(|key| filled.truncated.contains(key))
                    && let Some(parent) = row.get(&self.key).and_then(key_text)
                {
                    truncated.entry(parent).or_default().push(item.field.clone());
                }
                if let Value::Object(object) = row {
                    object.insert(item.field.clone(), value);
                }
            }
        }
        Ok(truncated)
    }

    /// Fills one record (a state row, in place): many keys through the one-parent form (`ORDER BY
    /// key LIMIT max_items + 1`), the rest as [`fill`](Self::fill). Returns the truncated many
    /// fields.
    ///
    /// # Errors
    ///
    /// As [`fill`](Self::fill).
    pub(crate) async fn fill_one(&self, row: &mut Value) -> BackroomResult<Vec<String>> {
        let mut truncated = Vec::new();
        let (many, rest): (Vec<&Item>, Vec<&Item>) = self.items.iter().partition(|item| item.many);
        let others = Self {
            items: rest.into_iter().cloned().collect(),
            key: self.key.clone(),
        };
        others.fill(std::slice::from_mut(row)).await?;
        for item in many {
            let (keys, over) = match row.get(&item.keyed_by).filter(|key| !key.is_null()) {
                Some(parent) => sql::fetch_one(&item.plan, parent).await?,
                None => (Vec::new(), false),
            };
            if over {
                truncated.push(item.field.clone());
            }
            if let Value::Object(object) = row {
                object.insert(item.field.clone(), Value::Array(keys));
            }
        }
        Ok(truncated)
    }
}

/// The relation parts of a write reply: after the version was computed from the projected
/// state row, every usable relation field is filled into `data` from `state` (the state row), with
/// the labels (belongs-to and many) and the truncated many fields.
///
/// # Errors
///
/// A plan's or the database's error.
pub(crate) async fn enrich_written(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    state: Value,
    written: &mut enforce::Written,
) -> BackroomResult<()> {
    #[cfg(feature = "testing")]
    crate::testing::write_step(crate::testing::WriteStep::EnrichWritten);
    let availability = eligible::availability(rt, ctx, res).await?;
    let names = eligible::fill_names(res, &availability, None, false);
    let row_for_affordances = state.clone();
    let mut row = state;
    let filler = Filler::new(rt, ctx, res, &names).await?;
    written.truncated = filler.fill_one(&mut row).await?;
    if let (Value::Object(data), Value::Object(filled)) = (&mut written.data, row) {
        for name in &names {
            if let Some(value) = filled.get(name) {
                data.insert(name.clone(), value.clone());
            }
        }
    }
    written.labels = enforce::labels(rt, ctx, res, std::slice::from_ref(&written.data)).await?;
    // The write reply carries the parent's affordances, as `get` does.
    written.relations = eligible::affordances(rt, ctx, res, &row_for_affordances, &availability, None).await?;
    Ok(())
}
