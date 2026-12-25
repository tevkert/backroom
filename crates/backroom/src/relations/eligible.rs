//! Which relation-derived fields an actor may use: the async, `rt`-taking
//! checks behind the manifest, MCP schemas, `inspect`, list validation and every read.
//!
//! A relation-derived field is usable by an actor exactly when [`plan`] gives that actor a plan:
//! the field's read gate, `T`'s `Op::List` and the read on every target column. Otherwise the field
//! is **absent**: never published, never filled, and a request naming it gets the existing `403`
//! body for an unknown name. The sync helpers in `security::enforce` stay `S`-local and treat every
//! relation field as unavailable; an [`Availability`] computed here is what lets them through.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::paths::{Decl, Feature, HopKind};
use super::plan::{EligibleOp, Purpose, RelationPlan, plan};
use crate::PanelRuntime;
use crate::context::{Actor, AdminContext, BackroomResult};
use crate::explain::{NoTrace, Trace};
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, ManyMode};
use crate::security::enforce::{self, authorize};
use crate::security::{Op, can_read_field};
use crate::wire::explain::{CheckKind, Verdict};

/// What one usable relation field allows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Usable {
    /// Declared sortable, not a many field, on a store that sorts.
    sort: bool,
    /// Declared searchable, a via field, on a store that searches.
    search: bool,
    /// A many field declared filterable, on a store that filters (`has` / `has_none`): the
    /// target's key, which the operand's keys compare with.
    filter: Option<&'static str>,
    /// A one-hop via field declared filterable, on a store that filters: the target
    /// column its `eq` / `in` compare.
    via: Option<&'static str>,
    /// A belongs-to searched by its target's title: how search matches that title
    /// ([`FieldDef::search_mode_name`] of the title column).
    title_mode: Option<&'static str>,
}

/// The relation-derived fields of one resource that one actor may use: each has a plan for the
/// actor. Fields not in it are absent for the actor. [`Availability::none`] (every relation field
/// absent) is what `S`-local callers get.
///
/// Likewise the named filters and static views whose relation predicates the actor has a
/// plan for (every one, at every depth); the others are unavailable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Availability {
    fields: BTreeMap<String, Usable>,
    filters: BTreeSet<String>,
    views: BTreeSet<String>,
    /// The inline fields the actor reads (the field's read gates and the child's `List`). They
    /// aren't relation fields: only the manifest, the tools and `inspect` show them.
    inline: BTreeSet<String>,
}

impl Availability {
    /// The same, with the inline fields `names` visible.
    pub(crate) fn with_inline(mut self, names: BTreeSet<String>) -> Self {
        self.inline = names;
        self
    }

    /// Whether the inline field `name` is visible.
    pub(crate) fn inline(&self, name: &str) -> bool {
        self.inline.contains(name)
    }

    /// No relation field is usable (the `S`-local view).
    pub(crate) fn none() -> Self {
        Self::default()
    }

    /// Only the relation-derived field `name`, usable for reading (its caller has its plan), with
    /// no sort, search or filter.
    pub(crate) fn planned(name: &str) -> Self {
        Self {
            fields: [(name.to_owned(), Usable::default())].into(),
            ..Self::default()
        }
    }

    /// Whether the relation-derived field `name` is usable.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.fields.contains_key(name)
    }

    /// Whether `actor` reads `field`: the read gate for an own field, a plan for a relation-derived one.
    pub(crate) fn reads(&self, actor: &Actor, field: &FieldDef) -> bool {
        if field.is_relation_derived() {
            self.has(&field.name)
        } else {
            can_read_field(actor, field)
        }
    }

    /// Whether `actor` may sort by `name`: `enforce::can_sort` for an own field, the plan's sort
    /// for a relation-derived one and for a belongs-to that sorts by its target's title.
    pub(crate) fn can_sort(&self, res: &dyn ErasedResource, actor: &Actor, name: &str) -> bool {
        match res.field(name) {
            Some(field) if field.is_relation_derived() => self.fields.get(name).is_some_and(|usable| usable.sort),
            Some(field) if field.by_title.title_sort() => self.fields.get(name).is_some_and(|usable| usable.sort),
            _ => enforce::can_sort(res, actor, name),
        }
    }

    /// Whether free-text search matches the own field `field` itself (its stored value): a
    /// searchable field, unless it is a belongs-to that searches its target's title instead.
    pub(crate) fn searches_own(&self, field: &FieldDef) -> bool {
        field.searchable && !field.by_title.title_search()
    }

    /// Whether free-text search matches the relation-derived field `name` for the actor.
    pub(crate) fn searches(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|usable| usable.search)
    }

    /// How search matches the belongs-to field `name`'s target title, when the actor searches it.
    pub(crate) fn title_mode(&self, name: &str) -> Option<&'static str> {
        self.fields
            .get(name)
            .filter(|usable| usable.search)
            .and_then(|usable| usable.title_mode)
    }

    /// Whether the actor may filter by the many field `name` (`has` / `has_none`).
    pub(crate) fn filters(&self, name: &str) -> bool {
        self.filter_key(name).is_some()
    }

    /// The target column the via field `name`'s `eq` / `in` compare, when the actor
    /// may filter by it.
    pub(crate) fn via_filter(&self, name: &str) -> Option<&'static str> {
        self.fields.get(name).and_then(|usable| usable.via)
    }

    /// The target key the many field `name`'s `has` / `has_none` compare, when the actor may
    /// filter by it.
    pub(crate) fn filter_key(&self, name: &str) -> Option<&'static str> {
        self.fields.get(name).and_then(|usable| usable.filter)
    }

    /// Whether the actor has plans for every relation predicate of the named filter `name`.
    pub(crate) fn filter(&self, name: &str) -> bool {
        self.filters.contains(name)
    }

    /// Whether the actor has plans for every relation predicate of the static view `name`.
    pub(crate) fn view(&self, name: &str) -> bool {
        self.views.contains(name)
    }

    /// The usable relation-derived fields free-text search matches (belongs-to title searches
    /// included), in field order.
    pub(crate) fn searched<'a>(&self, res: &'a dyn ErasedResource) -> Vec<&'a FieldDef> {
        res.fields()
            .iter()
            .filter(|field| {
                (field.is_relation_derived() || field.by_title.title_search()) && self.searches(&field.name)
            })
            .collect()
    }
}

/// The relation declaration behind `res`'s field `name`.
pub(crate) fn decl<'a>(rt: &'a PanelRuntime, res: &dyn ErasedResource, name: &str) -> Option<&'a Decl> {
    rt.relations().get(&super::DeclId::new(res.slug(), name))
}

/// The title read of `res`'s belongs-to field `name`, when it sorts or searches by its target's
/// title.
pub(crate) fn title_decl<'a>(rt: &'a PanelRuntime, res: &dyn ErasedResource, name: &str) -> Option<&'a Decl> {
    rt.relations().title(&super::DeclId::new(res.slug(), name))
}

/// The declaration a list's relation terms read for `res`'s field `name`: a relation-derived
/// field's, else a belongs-to's title read.
pub(crate) fn term_decl<'a>(rt: &'a PanelRuntime, res: &dyn ErasedResource, name: &str) -> Option<&'a Decl> {
    decl(rt, res, name).or_else(|| title_decl(rt, res, name))
}

/// Whether `ctx`'s actor has a plan for `decl` (the display set): `false` for an `Op::List` denial,
/// an unreadable column, or a target store that can't serve relation fields.
///
/// # Errors
///
/// A scope or clause that doesn't compile, or the database's error from an access hook.
async fn planned(rt: &PanelRuntime, ctx: &AdminContext, decl: &Decl) -> BackroomResult<bool> {
    match plan(rt, ctx, decl, Purpose::Display).await {
        Ok(found) => Ok(found.is_some()),
        Err(error) if error.is_forbidden() => Ok(false),
        Err(error) => Err(error),
    }
}

/// The relation-derived fields of `res` that `ctx`'s actor may use, and how.
///
/// # Errors
///
/// As [`plan`].
pub(crate) async fn availability(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> BackroomResult<Availability> {
    let mut fields = BTreeMap::new();
    for field in res.fields().iter().filter(|field| field.is_relation_derived()) {
        let Some(decl) = decl(rt, res, &field.name) else {
            continue;
        };
        if !planned(rt, ctx, decl).await? {
            continue;
        }
        fields.insert(field.name.clone(), usable(res, decl));
    }
    for field in res.fields().iter().filter(|field| field.by_title.title_any()) {
        let Some(decl) = title_decl(rt, res, &field.name) else {
            continue;
        };
        if planned(rt, ctx, decl).await? {
            fields.insert(field.name.clone(), titled(rt, res, decl));
        }
    }
    let mut filters = BTreeSet::new();
    for def in res.named_filters().iter().filter(|def| !def.related.is_empty()) {
        // A select's options are planned one by one.
        if def.is_select() {
            for option in def.options.iter().filter(|option| !option.related.is_empty()) {
                if plans_all(rt, ctx, res, &option.related).await? {
                    filters.insert(crate::filters::option_key(&def.name, &option.key));
                }
            }
        } else if plans_all(rt, ctx, res, &def.related).await? {
            filters.insert(def.name.clone());
        }
    }
    let mut views = BTreeSet::new();
    for def in res.views() {
        if let crate::filters::ViewClause::Static(Some(Ok(expr))) = &def.clause
            && expr.has_related()
            && plans_all(
                rt,
                ctx,
                res,
                &expr.related_nodes().into_iter().cloned().collect::<Vec<_>>(),
            )
            .await?
        {
            views.insert(def.name.clone());
        }
    }
    Ok(Availability {
        fields,
        filters,
        views,
        inline: BTreeSet::new(),
    })
}

/// What the title read `decl` of a belongs-to field of `res` allows, once planned: as
/// [`usable`], with how search matches the title.
fn titled(rt: &PanelRuntime, res: &dyn ErasedResource, decl: &Decl) -> Usable {
    let title = match decl.feature {
        Feature::Via { column } => rt
            .resource(decl.target())
            .and_then(|target| target.field(column).cloned()),
        _ => None,
    };
    Usable {
        title_mode: title.as_ref().map(FieldDef::search_mode_name),
        ..usable(res, decl)
    }
}

/// What the declaration `decl` of a relation-derived field of `res` allows, once planned.
fn usable(res: &dyn ErasedResource, decl: &Decl) -> Usable {
    let capabilities = res.store().capabilities();
    let many = matches!(decl.feature, Feature::Many { .. });
    let via = matches!(decl.feature, Feature::Via { .. });
    let can_filter = decl.intent.filterable && capabilities.filterable && res.store().supports_filter_expr();
    let filterable = many && can_filter;
    let via_column = match decl.feature {
        Feature::Via { column } if can_filter && decl.hops.len() == 1 => Some(column),
        _ => None,
    };
    Usable {
        via: via_column,
        sort: decl.intent.sortable && !many && capabilities.sortable,
        search: decl.intent.searchable && via && capabilities.searchable,
        filter: decl.hops.last().map(|hop| hop.target_model.key).filter(|_| filterable),
        title_mode: None,
    }
}

impl Availability {
    /// Every relation-derived field, relation filter and static relation view of `res` usable as
    /// declared, with no plan: the `S`-local half of a list validation. A frozen query that passes
    /// it but not the live requester's own [`availability`] was refused for its relation terms
    /// alone (a revocation during a run).
    pub(crate) fn declared(rt: &PanelRuntime, res: &dyn ErasedResource) -> Self {
        let fields = res
            .fields()
            .iter()
            .filter(|field| field.is_relation_derived() || field.by_title.title_any())
            .filter_map(|field| {
                let decl = term_decl(rt, res, &field.name)?;
                let usable = if field.is_relation_derived() {
                    usable(res, decl)
                } else {
                    titled(rt, res, decl)
                };
                Some((field.name.clone(), usable))
            })
            .collect();
        let filters = res
            .named_filters()
            .iter()
            .filter(|def| !def.related.is_empty())
            .flat_map(|def| {
                let options = def
                    .options
                    .iter()
                    .filter(|option| !option.related.is_empty())
                    .map(|option| crate::filters::option_key(&def.name, &option.key));
                std::iter::once(def.name.clone()).chain(options).collect::<Vec<_>>()
            })
            .collect();
        let views = res
            .views()
            .iter()
            .filter(
                |def| matches!(&def.clause, crate::filters::ViewClause::Static(Some(Ok(expr))) if expr.has_related()),
            )
            .map(|def| def.name.clone())
            .collect();
        Self {
            fields,
            filters,
            views,
            inline: BTreeSet::new(),
        }
    }
}

/// Whether `ctx`'s actor has a plan for every relation predicate of `clause`, a static
/// clause over `res` (a related tab's filter); a clause without one passes.
///
/// # Errors
///
/// As [`plan`], except a refusal, which is `false`.
pub(crate) async fn plans_clause(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    clause: &crate::security::FilterExpr,
) -> BackroomResult<bool> {
    if !clause.has_related() {
        return Ok(true);
    }
    let nodes: Vec<_> = clause.related_nodes().into_iter().cloned().collect();
    plans_all(rt, ctx, res, &nodes).await
}

/// Whether `ctx`'s actor has a plan for each relation predicate in `nodes` (outermost nodes of a
/// clause over `res`, unbound), nested ones included (their columns read recursively).
///
/// # Errors
///
/// As [`plan`], except a refusal, which is `false`.
async fn plans_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    nodes: &[crate::security::FilterExpr],
) -> BackroomResult<bool> {
    for node in nodes {
        let planned = match super::read::bind(rt, node, res.slug()) {
            Ok(bound) => super::plan::predicate(rt, ctx, &bound, None, false).await,
            Err(error) => Err(error),
        };
        match planned {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(false),
            Err(error) if error.is_forbidden() => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// [`availability`], failing closed: on an error, every relation field is absent (logged).
pub(crate) async fn availability_or_none(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> Availability {
    match availability(rt, ctx, res).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(resource = res.slug(), %error, "backroom: relation fields couldn't be planned; they're absent");
            Availability::none()
        }
    }
}

/// Whether `field` of `res` is available to `ctx`'s actor: an own field it reads, or a
/// relation-derived field it has a plan for (the field's read, `T`'s `Op::List`, every target column's read).
///
/// # Errors
///
/// As [`plan`].
pub(crate) async fn available(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    field: &str,
) -> BackroomResult<bool> {
    let Some(def) = res.field(field) else {
        return Ok(false);
    };
    if !def.is_relation_derived() {
        return Ok(can_read_field(&ctx.actor, def));
    }
    match decl(rt, res, field) {
        Some(decl) => planned(rt, ctx, decl).await,
        None => Ok(false),
    }
}

/// Whether `ctx`'s actor may sort `res` by `field`: `enforce::can_sort` for an own field; for a
/// relation-derived one, a declared sortable via, count or sum field with a plan.
///
/// # Errors
///
/// As [`plan`].
pub(crate) async fn can_sort(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    field: &str,
) -> BackroomResult<bool> {
    match res.field(field) {
        Some(def) if def.is_relation_derived() => {
            let Some(decl) = decl(rt, res, field) else {
                return Ok(false);
            };
            if !decl.intent.sortable
                || matches!(decl.feature, Feature::Many { .. })
                || !res.store().capabilities().sortable
            {
                return Ok(false);
            }
            planned(rt, ctx, decl).await
        }
        Some(def) if def.by_title.title_sort() => match title_decl(rt, res, field) {
            None => Ok(enforce::can_sort_key(res, &ctx.actor, field)),
            Some(decl) => {
                if !res.store().capabilities().sortable {
                    return Ok(false);
                }
                planned(rt, ctx, decl).await
            }
        },
        _ => Ok(enforce::can_sort(res, &ctx.actor, field)),
    }
}

/// The relation keys of one published field: `x-admin.relation_kind` on belongs-to and many
/// fields, `x-admin.via`, `x-admin.aggregate`, `x-admin.many`, and the actor's `sortable` and
/// `searchable` for a relation-derived field.
pub(crate) fn manifest_keys(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    actor: &Actor,
    field: &FieldDef,
    availability: &Availability,
    admin: &mut crate::wire::manifest::AdminHints,
) {
    use crate::wire::manifest::{AggregateHints, ManyHints, PivotColumn, RelationAggregateOp, RelationKind, ViaHints};
    match &field.kind {
        FieldType::Relation(_) => admin.relation_kind(Some(RelationKind::BelongsTo)),
        FieldType::Many(many) => {
            admin.relation_kind(Some(RelationKind::Many));
            let pivot = many
                .pivot
                .iter()
                .map(|column| {
                    let mut def = FieldDef::new(column.name.clone(), column.kind.clone());
                    def.nullable = column.nullable;
                    let Value::Object(mut schema) = def.json_schema() else {
                        unreachable!("pivot field schema object")
                    };
                    schema.remove("x-admin");
                    schema.remove("title");
                    PivotColumn {
                        name: column.name.clone(),
                        label: column.label.clone(),
                        schema,
                    }
                })
                .collect();
            admin.many(Some(ManyHints {
                mode: many.mode,
                max_items: u64::from(many.max_items),
                target: many.target_resource.clone(),
                pivot,
                detach_needs_approval_for_bots: super::approval::rule(rt, res, &field.name).is_some(),
                columns: (!many.columns.is_empty()).then(|| many.columns.clone()),
            }));
        }
        _ => {}
    }
    if field.by_title.title_any() && !field.is_relation_derived() {
        // A belongs-to that sorts or searches by its target's title: what the actor's plan
        // allows, exactly as for a relation-derived field (no plan: neither).
        admin.sortable((availability.can_sort(res, actor, &field.name)).then_some(true));
        if field.by_title.title_search() {
            let by_title = availability.searches(&field.name);
            let searchable = by_title || availability.searches_own(field);
            admin.searchable((searchable).then_some(true));
            if !searchable {
                admin.search_mode(None);
            }
            if by_title
                && let Some(decl) = title_decl(rt, res, &field.name)
                && let Feature::Via { column } = decl.feature
                && let Some(target) = rt.resource(decl.target())
                && let Some(title) = target.field(column)
            {
                admin.search_mode(Some(title.search_mode));
            }
        }
        return;
    }
    if !field.is_relation_derived() {
        return;
    }
    admin.sortable((availability.can_sort(res, actor, &field.name)).then_some(true));
    let searchable = availability.searches(&field.name);
    admin.searchable((searchable).then_some(true));
    if !searchable {
        admin.search_mode(None);
    }
    let Some(decl) = decl(rt, res, &field.name) else {
        return;
    };
    match &decl.feature {
        Feature::Via { .. } => {
            if let Some(first) = decl.hops.first()
                && let HopKind::BelongsTo { fk } = first.kind
            {
                admin.via(Some(ViaHints {
                    resource: first.target.clone(),
                    field: fk.into(),
                    hops: decl.hops.len() as u64,
                }));
            }
            // `eq` and `in`, for a viewer who may filter by it.
            admin.filterable((availability.via_filter(&field.name).is_some()).then_some(true));
        }
        Feature::Count { .. } => admin.aggregate(Some(AggregateHints {
            op: RelationAggregateOp::Count,
            resource: decl.target().into(),
        })),
        Feature::Sum { .. } => admin.aggregate(Some(AggregateHints {
            op: RelationAggregateOp::Sum,
            resource: decl.target().into(),
        })),
        Feature::Many { .. } | Feature::Exists => {}
    }
}

/// `resources[].depends_on`, the slugs whose rows `res`'s views display for this
/// actor, sorted and without `res` itself: from the published `fields`, belongs-to label targets,
/// many targets, and every hop target of a via, count or sum; from the published `related` lists,
/// the children of tabs and latest panels (and many tabs' targets). The SPA refreshes these views
/// after a write to any of them.
pub(crate) fn depends_on(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    fields: &[&FieldDef],
    related: &[enforce::RelatedView],
) -> Vec<String> {
    let mut slugs = BTreeSet::new();
    for field in fields {
        match &field.kind {
            FieldType::Relation(relation) => {
                slugs.insert(relation.target_resource.clone());
            }
            FieldType::Many(many) => {
                slugs.insert(many.target_resource.clone());
            }
            _ => {}
        }
        if field.is_relation_derived()
            && let Some(decl) = decl(rt, res, &field.name)
        {
            slugs.extend(decl.hops.iter().map(|hop| hop.target.clone()));
        }
    }
    slugs.extend(related.iter().map(|list| list.resource.clone()));
    slugs.remove(res.slug());
    slugs.into_iter().collect()
}

/// `inspect`'s relation lines for `ctx`'s actor: per relation-derived field, whether the
/// actor has a plan (the field's read, `T`'s `List`, every target column's read, a per-actor
/// filter that builds a clause, and a plan that compiles; the verdict names none of them, since
/// any one leaves the field absent), whether it
/// sorts and searches, "opaque (isolated)" when
/// an opaque operand of a target set or feature clause is isolated, a pivot's readiness, and
/// for a many field its `mode` and `writes`: the write gate per operation (`create`, `set`, and `attach`,
/// which covers detach).
pub(crate) async fn inspect_lines(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<Value> {
    let availability = availability_or_none(rt, ctx, res).await;
    let mut lines = Vec::new();
    for decl in rt.relations().of_resource(res.slug()) {
        let field = decl.id.field();
        let available = availability.has(field);
        let mut opaque = matches!(
            &decl.feature,
            Feature::Count { filter: Some(filter), .. } | Feature::Sum { filter: Some(filter), .. } if filter.is_opaque()
        );
        for hop in &decl.hops {
            let Some(target) = rt.resource(&hop.target) else {
                continue;
            };
            if target.base_query().is_some_and(|base| base.is_opaque()) {
                opaque = true;
            }
            if let Ok(Some(scope)) = authorize(target.as_ref(), ctx, Op::List).await
                && scope.is_opaque()
            {
                opaque = true;
            }
        }
        let mut line = json!({
            "field": field,
            "reads": decl.describe(),
            "available": available,
            "verdict": if available { "planned" } else { "absent (no display plan for this actor)" },
            "sortable": availability.can_sort(res, &ctx.actor, field),
            "searchable": availability.searches(field),
            "opaque": if opaque { Value::from("opaque (isolated)") } else { Value::Null },
        });
        // A many field's mode and the write gate's verdict per operation (attach covers detach).
        if let Feature::Many { mode, .. } = &decl.feature {
            line["mode"] = serde_json::to_value(mode).unwrap_or_default();
            line["writes"] = json!({
                "create": gate_open(rt, ctx, res, field, EligibleOp::Create).await,
                "set": gate_open(rt, ctx, res, field, EligibleOp::Set).await,
                "attach": gate_open(rt, ctx, res, field, EligibleOp::Attach).await,
            });
        }
        if decl.hops.iter().any(|hop| matches!(hop.kind, HopKind::Many(_))) {
            line["approval"] = super::approval::rule(rt, res, field)
                .as_ref()
                .map_or(Value::Null, super::approval::Rule::sidecar);
            line["pivot"] = rt
                .relation_readiness()
                .status(&decl.id)
                .map_or("unchecked", super::PivotStatus::as_str)
                .into();
        }
        lines.push(line);
    }
    lines
}

/// Whether the write gate ([`eligible`]) lets `ctx`'s actor write `res`'s many field `rel` through
/// `op`, for `inspect`. A plan error is logged and closes the gate, like the write schemas.
pub(crate) async fn gate_open(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rel: &str,
    op: EligibleOp,
) -> bool {
    gate_open_traced(rt, ctx, res, rel, op, &mut NoTrace).await
}

/// [`gate_open`], recording the write gate's prerequisites into `trace`.
pub(crate) async fn gate_open_traced<T: Trace>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rel: &str,
    op: EligibleOp,
    trace: &mut T,
) -> bool {
    match eligible_traced(rt, ctx, res, rel, op, trace).await {
        Ok(found) => found.is_some(),
        Err(error) => {
            tracing::warn!(resource = res.slug(), field = rel, %error, "backroom: a many field's write gate couldn't be planned; inspect reports it closed");
            false
        }
    }
}

/// Whether `ctx`'s actor writes some field-mode many field of `res`
/// through `set` (the write gate, [`eligible`]), so an actor whose only writable field is a many
/// field still holds `abilities.update` and MCP's `{slug}_update`. `rt` is resolved from the
/// container when not given; a resource without field-mode many fields never needs it, and an
/// unresolvable runtime or a plan error closes the gate.
///
/// Each field's gate is recorded into `trace` as evidence: the caller's summary decides.
pub(crate) async fn sets_any_many_traced<T: Trace>(
    rt: Option<&PanelRuntime>,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    trace: &mut T,
) -> bool {
    let many: Vec<&str> = res
        .fields()
        .iter()
        .filter(|field| matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Field))
        .map(|field| field.name.as_str())
        .collect();
    if many.is_empty() {
        return false;
    }
    let resolved;
    let rt = match rt {
        Some(rt) => rt,
        None => match ctx.runtime().await {
            Ok(found) => {
                resolved = found;
                &resolved
            }
            Err(error) => {
                tracing::warn!(resource = res.slug(), %error, "backroom: no panel runtime to check the many fields' write gate; it's closed");
                return false;
            }
        },
    };
    for name in many {
        let mut probe = T::default();
        let found = Box::pin(eligible_traced(rt, ctx, res, name, EligibleOp::Set, &mut probe)).await;
        trace.absorb(&probe, false);
        match found {
            Ok(Some(_)) => {
                trace.check(CheckKind::Relation, Verdict::Allowed, || {
                    format!("may set the many field `{name}`")
                });
                return true;
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(resource = res.slug(), field = name, %error, "backroom: a many field's write gate couldn't be planned; it doesn't count toward update");
            }
        }
    }
    false
}

/// The relation-derived fields a read fills for `ctx`'s actor: the usable ones named in `fields`,
/// or (with no `fields`) every usable one, except many fields a list doesn't show (`list`: only
/// shown on index, or in the resource's list columns) and every tab-mode many field.
pub(crate) fn fill_names(
    res: &dyn ErasedResource,
    availability: &Availability,
    fields: Option<&[String]>,
    list: bool,
) -> Vec<String> {
    res.fields()
        .iter()
        .filter(|field| field.is_relation_derived() && availability.has(&field.name))
        .filter(|field| !matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Tab))
        .filter(|field| match fields {
            Some(names) => names.contains(&field.name),
            None if list && matches!(field.kind, FieldType::Many(_)) => match res.list_columns() {
                Some(columns) => columns.contains(&field.name),
                None => field.show_in_list,
            },
            None => true,
        })
        .map(|field| field.name.clone())
        .collect()
}

/// The write gate: whether `actor` may write the many field `field` (declared by `decl`) through
/// `op`. The field is the writable side of its pivot, the actor isn't read-only and reads the
/// field, it isn't `.human_only()` for an agent or service, `write_roles` hold, `create` and `set`
/// are field-mode writes, and `create` needs the field on the create form.
/// It records the gate that refused into `trace`.
fn writes_field_traced<T: Trace>(actor: &Actor, field: &FieldDef, decl: &Decl, op: EligibleOp, trace: &mut T) -> bool {
    let refuse = |trace: &mut T, why: &dyn Fn() -> String| {
        trace.decides(CheckKind::Relation, Verdict::Denied, || {
            format!("the actor can't write `{}`: {}", field.name, why())
        });
        false
    };
    let Feature::Many {
        writable,
        human_only,
        hide_on_create,
        mode,
        ..
    } = &decl.feature
    else {
        return refuse(trace, &|| "it isn't a many field".to_owned());
    };
    if !*writable {
        return refuse(trace, &|| "it isn't the writable side of its pivot".to_owned());
    }
    if actor.is_read_only() {
        trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
            "the actor is read-only".to_owned()
        });
        return false;
    }
    if !crate::security::can_read_field_traced(actor, field, trace) {
        return false;
    }
    if matches!(op, EligibleOp::Create | EligibleOp::Set) && *mode != ManyMode::Field {
        return refuse(trace, &|| "a tab-mode field is written by attach and detach".to_owned());
    }
    if op == EligibleOp::Create && *hide_on_create {
        return refuse(trace, &|| "hidden on create".to_owned());
    }
    if !actor.is_human() && *human_only {
        return refuse(trace, &|| "it is human-only".to_owned());
    }
    if !(field.write_roles.is_empty() || actor.has_any_role(&field.write_roles)) {
        return refuse(trace, &|| {
            format!("needs one of roles [{}] to write", field.write_roles.join(", "))
        });
    }
    true
}

/// **The one gate** of a many-field write: the eligible plan of `res`'s many field
/// `rel` for `ctx`'s actor and `op`, or `None` when an eligibility prerequisite fails:
///
/// - `S` authorizes `op`'s operation (`Create` for `create`, `Update` for `set` and `attach` /
///   `detach`), on a store that can perform it;
/// - the field is writable for the actor on that operation ([`writes_field`]);
/// - `T` authorizes `List` and `Get`, and `T`'s key is readable: the plan's target set is
///   then the eligible set, `T`'s `List` ∩ `Get` scopes ∩ base clause ∩ live rows.
///
/// Labels never gate: `T`'s display field isn't read. Whether the write schema publishes the field,
/// which `purpose`s `{slug}_options` serves and which keys it lists, the `can_*` affordances, and
/// what execution accepts all come from here.
///
/// # Errors
///
/// A scope or clause that doesn't compile, or an access hook's database error.
pub(crate) async fn eligible(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rel: &str,
    op: EligibleOp,
) -> BackroomResult<Option<RelationPlan>> {
    eligible_traced(rt, ctx, res, rel, op, &mut NoTrace).await
}

/// [`eligible`], recording each prerequisite into `trace`. The plan itself is one check: its
/// target, or that it gives the actor no path.
pub(crate) async fn eligible_traced<T: Trace>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rel: &str,
    op: EligibleOp,
    trace: &mut T,
) -> BackroomResult<Option<RelationPlan>> {
    let (Some(field), Some(decl)) = (res.field(rel), decl(rt, res, rel)) else {
        trace.decides(CheckKind::Relation, Verdict::Denied, || {
            format!("`{rel}` isn't a many field the panel plans")
        });
        return Ok(None);
    };
    if !writes_field_traced(&ctx.actor, field, decl, op, trace) {
        return Ok(None);
    }
    let capabilities = res.store().capabilities();
    let (source_op, supported) = match op {
        EligibleOp::Create => (Op::Create, capabilities.create),
        EligibleOp::Set | EligibleOp::Attach => (Op::Update, capabilities.update),
    };
    if !supported {
        trace.decides(CheckKind::Store, Verdict::Denied, || {
            let verb = if source_op == Op::Create { "create" } else { "update" };
            format!("the store doesn't {verb} records")
        });
        return Ok(None);
    }
    let mut source = T::default();
    let authorized = enforce::authorize_traced(res, ctx, source_op, false, &mut source).await;
    // The source's scope makes a write through the field per record: it controls then too.
    trace.absorb(&source, authorized.is_err() || matches!(authorized, Ok(Some(_))));
    match authorized {
        Ok(_) => {}
        Err(error) if error.is_forbidden() => return Ok(None),
        Err(error) => return Err(error),
    }
    let target = decl.target();
    match plan(rt, ctx, decl, Purpose::Eligible(op)).await {
        Ok(Some(found)) => {
            trace.check(CheckKind::Relation, Verdict::Allowed, || {
                format!("plans through `{target}`")
            });
            Ok(Some(found))
        }
        Ok(None) => {
            trace.decides(CheckKind::Relation, Verdict::Denied, || {
                format!("the relation plan for `{target}` gives the actor no path")
            });
            Ok(None)
        }
        Err(error) if error.is_forbidden() => {
            trace.decides(CheckKind::Relation, Verdict::Denied, || {
                format!("the relation plan for `{target}` gives the actor no path")
            });
            Ok(None)
        }
        Err(error) => {
            trace.decides(CheckKind::Relation, Verdict::Error, || {
                format!("the relation plan for `{target}` failed: {error}")
            });
            Err(error)
        }
    }
}

/// The `relations` sidecar of one record of `res` (`row`, its state row) for `ctx`'s
/// actor: per many field the actor has a plan for (those named in `fields`, when given),
///
/// - `can_edit`: field mode, the write gate's prerequisites for `set` ([`eligible`]), and no approval rule
///   holding the actor (its changes go through attach / detach);
/// - `can_attach` / `can_detach`: the write gate's prerequisites for `attach`;
/// - `approval`: the rule holding the actor, `{ by, ttl_seconds, for }` (`for` is `"detach"` under
///   the default rule of a data-holding pivot, else `"all"`), or `null`;
/// - with `can_edit` only, `selected`: the **eligible** attached keys, ordered by key, at most
///   `max_items` (read with the `max_items + 1` probe), and `selected_truncated`.
///
/// Per parent: a record in trash, or outside `S`'s `Update` scope, affords nothing.
///
/// # Errors
///
/// As [`eligible`], or the database's error.
pub(crate) async fn affordances(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    row: &Value,
    availability: &Availability,
    fields: Option<&[String]>,
) -> BackroomResult<BTreeMap<String, Value>> {
    affordances_traced::<NoTrace>(rt, ctx, res, row, availability, fields, &mut |_, _, _| {}).await
}

/// [`affordances`], handing `sink` each many field's `set` (`can_edit`) and `attach`
/// (`can_attach`) traces.
pub(crate) async fn affordances_traced<T: Trace>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    row: &Value,
    availability: &Availability,
    fields: Option<&[String]>,
    sink: &mut impl FnMut(&str, T, T),
) -> BackroomResult<BTreeMap<String, Value>> {
    let many: Vec<&FieldDef> = res
        .fields()
        .iter()
        .filter(|field| matches!(field.kind, FieldType::Many(_)) && availability.has(&field.name))
        .filter(|field| fields.is_none_or(|names| names.contains(&field.name)))
        .collect();
    let mut found = Vec::new();
    for field in many {
        let mut set_trace = T::default();
        let set = match &field.kind {
            FieldType::Many(def) if def.mode == ManyMode::Field => {
                eligible_traced(rt, ctx, res, &field.name, EligibleOp::Set, &mut set_trace).await?
            }
            _ => {
                set_trace.decides(CheckKind::Relation, Verdict::Denied, || {
                    "a tab-mode field is written by attach and detach".to_owned()
                });
                None
            }
        };
        let mut attach_trace = T::default();
        let attach = eligible_traced(rt, ctx, res, &field.name, EligibleOp::Attach, &mut attach_trace)
            .await?
            .is_some();
        found.push((field, set, attach, set_trace, attach_trace));
    }
    let key = row.get(res.id_field()).filter(|key| !key.is_null());
    let writes = found.iter().any(|(_, set, attach, ..)| set.is_some() || *attach);
    let mut parent_trace = T::default();
    let parent = match key {
        Some(key) if writes && !crate::lifecycle::is_trashed(res, row) => {
            in_update_scope_traced(res, ctx, key, &mut parent_trace).await?
        }
        Some(key) if writes => {
            parent_trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                format!(
                    "record `{}` is in the trash",
                    enforce::key_text(key).unwrap_or_default()
                )
            });
            false
        }
        _ => false,
    };
    // While viewing as someone, what the session couldn't run isn't offered: an edit is an update,
    // attach and detach are their built-ins (refused in a read-only session, or when they would wait).
    let viewing = ctx.impersonating().is_some();
    let writes_refused = viewing && crate::impersonation::gate(ctx, crate::impersonation::Gate::Write).is_err();
    // The built-in's name is built only while viewing as someone, the one time it is looked up.
    let gated = |name: &dyn Fn() -> String| {
        viewing
            && res
                .action(&name())
                .is_some_and(|action| crate::approvals::gated_out(action.as_ref(), ctx))
    };
    let mut sidecar = BTreeMap::new();
    for (field, set, attach, mut set_trace, mut attach_trace) in found {
        let rule = super::approval::rule(rt, res, &field.name).filter(|rule| rule.applies_to(&ctx.actor));
        if set.is_some() {
            set_trace.absorb(&parent_trace, !parent);
            if parent && rule.is_some() {
                set_trace.decides(CheckKind::Approval, Verdict::Denied, || {
                    format!(
                        "an approval rule holds `{}`: its changes go through attach and detach",
                        field.name
                    )
                });
            } else if parent && writes_refused {
                set_trace.decides(CheckKind::Impersonation, Verdict::Denied, || {
                    "while viewing as someone, a write isn't offered".to_owned()
                });
            }
        }
        // The attach built-in's gate, asked once for the trace and the reply.
        let attach_gated = attach && parent && gated(&|| format!("@attach.{}", field.name));
        if attach {
            attach_trace.absorb(&parent_trace, !parent);
            if attach_gated {
                attach_trace.decides(CheckKind::Impersonation, Verdict::Denied, || {
                    "while viewing as someone, the attach built-in isn't offered".to_owned()
                });
            }
        }
        let set = set.filter(|_| parent && rule.is_none() && !writes_refused);
        let attach = attach && parent;
        let mut entry = crate::wire::records::RelationAffordance {
            can_edit: set.is_some(),
            can_attach: attach && !attach_gated,
            can_detach: attach && !gated(&|| format!("@detach.{}", field.name)),
            approval: rule.as_ref().map(super::approval::Rule::wire),
            selected: None,
            selected_truncated: None,
        };
        if let (Some(plan), Some(key)) = (&set, key) {
            let (selected, truncated) = super::sql::fetch_one(plan, key).await?;
            entry.selected = Some(selected);
            entry.selected_truncated = Some(truncated);
        }
        sidecar.insert(field.name.clone(), serde_json::to_value(entry)?);
        sink(&field.name, set_trace, attach_trace);
    }
    Ok(sidecar)
}

/// Whether the live record `key` of `res` is inside `S`'s `Update` scope for `ctx`'s actor.
///
/// The authorization and the row's place are recorded into `trace`. For a hypothetical actor, a
/// row a rule's placeholder kept out is a conditional check, not a refusal.
async fn in_update_scope_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    key: &Value,
    trace: &mut T,
) -> BackroomResult<bool> {
    let scope = match enforce::authorize_traced(res, ctx, Op::Update, false, trace).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Ok(false),
        Err(error) => return Err(error),
    };
    let Some(id) = enforce::key_text(key) else {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            "the record has no key".to_owned()
        });
        return Ok(false);
    };
    // For a hypothetical actor, the rules whose placeholder may have kept the row out.
    let unresolved = match trace.explain() {
        Some(_) => scope.as_ref().map(enforce::symbolic_rules_text).unwrap_or_default(),
        None => String::new(),
    };
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    let found = res.store().get(&live, id, scope).await?.is_some();
    let id = || enforce::key_text(key).unwrap_or_default();
    if found {
        trace.check(CheckKind::RowScope, Verdict::Allowed, || {
            format!("record `{}` is in the `Update` scope", id())
        });
    } else if !unresolved.is_empty() {
        trace.decides(CheckKind::RowScope, Verdict::Conditional, || {
            format!("record `{}` depends on {unresolved} (needs a concrete actor)", id())
        });
    } else {
        trace.decides(CheckKind::RowScope, Verdict::Denied, || {
            format!("record `{}` isn't in the `Update` scope (or doesn't exist)", id())
        });
    }
    Ok(found)
}
