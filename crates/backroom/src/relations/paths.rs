//! Boot resolution: every relation declaration becomes typed hops (`BelongsTo`, `HasMany`, `Many`)
//! over registered resources, or a boot error that names the resource, the field and the fix.
#![allow(
    dead_code,
    reason = "the plan builder, its SQL and the readers use only some of these paths"
)]

use std::sync::Arc;

use super::{ColumnRef, DeclId, Declared, DeclaredKind, DeclaredMany, Intent, ManyRef, ModelRef, SourceRef};
use crate::resource::ErasedResource;
use crate::schema::{FieldType, ManyMode, PivotDef};
use crate::security::FilterExpr;

/// A via path's most hops.
const MAX_HOPS: usize = 2;

/// The most keys a many field's value lists.
const MAX_ITEMS: u32 = 500;

/// Every relation declaration of a panel, resolved at boot. Later readers (plans, SQL, checks)
/// start here, by [`DeclId`].
#[derive(Clone, Debug, Default)]
pub(crate) struct Registry {
    decls: Vec<Decl>,
    /// The relations the static relation predicates of filters and views name, each bound
    /// to its source resource ([`Feature::Exists`]).
    predicates: Vec<Decl>,
    /// The title reads of belongs-to fields declared sortable or searchable: one hop to the
    /// target's title column. Kept apart from `decls`, so nothing that lists relation fields
    /// (`inspect`, `describe`, pivots) sees them, and the field stays an own field.
    titles: Vec<Decl>,
}

impl Registry {
    /// The declaration `id`.
    pub(crate) fn get(&self, id: &DeclId) -> Option<&Decl> {
        self.decls.iter().find(|decl| &decl.id == id)
    }

    /// The relation a bound relation predicate names: a predicate's relation that boot resolved,
    /// else a many field (the wire operators `has` / `has_none` name the field).
    pub(crate) fn related(&self, id: &DeclId) -> Option<&Decl> {
        self.predicates
            .iter()
            .find(|decl| &decl.id == id)
            .or_else(|| self.get(id).filter(|decl| matches!(decl.feature, Feature::Many { .. })))
    }

    /// The title read of the belongs-to field `id`, when it sorts or searches by its target's
    /// title.
    pub(crate) fn title(&self, id: &DeclId) -> Option<&Decl> {
        self.titles.iter().find(|decl| &decl.id == id)
    }

    /// Every predicate relation, by resource and first use.
    pub(crate) fn predicates(&self) -> impl Iterator<Item = &Decl> {
        self.predicates.iter()
    }

    /// Every declaration, by resource registration order and then declaration order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Decl> {
        self.decls.iter()
    }

    /// The declarations of the resource `slug`.
    pub(crate) fn of_resource<'a>(&'a self, slug: &'a str) -> impl Iterator<Item = &'a Decl> {
        self.decls.iter().filter(move |decl| decl.id.resource() == slug)
    }
}

/// One resolved relation field.
#[derive(Clone, Debug)]
pub(crate) struct Decl {
    pub(crate) id: DeclId,
    /// What the field reads at the end of its hops.
    pub(crate) feature: Feature,
    /// One or two hops, from the source outwards.
    pub(crate) hops: Vec<Hop>,
    /// The one connection every side of the plan uses, `None` for the default.
    pub(crate) connection: Option<&'static str>,
    /// Sorting, searching and filtering as declared.
    pub(crate) intent: Intent,
}

impl Decl {
    /// The last hop's target resource.
    pub(crate) fn target(&self) -> &str {
        self.hops.last().map_or("", |hop| hop.target.as_str())
    }

    /// One line: the field, what it reads, and its hops, such as
    /// `articles.tags: many field max 20 writable | articles -> article_tag(article_id, tag_id) -> tags`.
    pub(crate) fn describe(&self) -> String {
        let feature = match &self.feature {
            Feature::Exists => "exists".to_owned(),
            Feature::Via { column } => format!("via {column}"),
            Feature::Count { filter, per_actor } => format!("count{}", filtered(filter.as_ref(), per_actor.as_ref())),
            Feature::Sum {
                column,
                filter,
                per_actor,
                ..
            } => format!("sum {column}{}", filtered(filter.as_ref(), per_actor.as_ref())),
            Feature::Many {
                writable,
                mode,
                max_items,
                pivot,
                ..
            } => {
                let mode = match mode {
                    ManyMode::Field => "field",
                    ManyMode::Tab => "tab",
                };
                let access = if *writable { "writable" } else { "read-only" };
                let mut line = format!("many {mode} max {max_items} {access}");
                if !pivot.is_empty() {
                    let names: Vec<&str> = pivot.iter().map(|column| column.name.as_str()).collect();
                    line.push_str(&format!(" pivot [{}]", names.join(", ")));
                }
                line
            }
        };
        let hops: Vec<String> = self
            .hops
            .iter()
            .map(|hop| match &hop.kind {
                HopKind::BelongsTo { fk } => format!("{}.{fk} -> {}", hop.source, hop.target),
                HopKind::HasMany { fk } => format!("{} <- {}.{fk}", hop.source, hop.target),
                HopKind::Many(pivot) => format!(
                    "{} -> {}({}, {}) -> {}",
                    hop.source, pivot.table, pivot.parent_column, pivot.related_column, hop.target
                ),
            })
            .collect();
        format!("{}: {feature} | {}", self.id, hops.join(" | "))
    }
}

/// How `describe` marks an aggregate's filter: `" filtered"`, `" filtered per actor"` or nothing.
fn filtered(filter: Option<&FilterExpr>, per_actor: Option<&Arc<PerActor>>) -> &'static str {
    match (filter, per_actor) {
        (_, Some(_)) => " filtered per actor",
        (Some(_), None) => " filtered",
        (None, None) => "",
    }
}

/// An aggregate's filter built per actor (`.filter_with`), resolved: what it reads, its
/// reference shape and the closure.
pub(crate) struct PerActor {
    /// The target columns the clause reads (each readable and known at boot).
    pub(crate) reads: Vec<&'static str>,
    /// The reference shape: every clause `build` returns must have it.
    pub(crate) shape: FilterExpr,
    pub(crate) build: super::PerActorBuild,
}

impl std::fmt::Debug for PerActor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PerActor")
            .field("reads", &self.reads)
            .field("shape", &self.shape)
            .finish_non_exhaustive()
    }
}

/// What a relation field reads at the end of its hops.
#[derive(Clone, Debug)]
pub(crate) enum Feature {
    /// Whether a target row exists: a relation predicate's relation, read by nothing else.
    Exists,
    /// A column of the target.
    Via { column: &'static str },
    /// The number of target rows (with an optional extra clause on them, static or per actor).
    Count {
        filter: Option<FilterExpr>,
        per_actor: Option<Arc<PerActor>>,
    },
    /// The sum of a target column.
    Sum {
        column: &'static str,
        kind: FieldType,
        filter: Option<FilterExpr>,
        per_actor: Option<Arc<PerActor>>,
    },
    /// The related keys.
    Many {
        writable: bool,
        /// `.human_only()`: agents and services don't write it (the write gate).
        human_only: bool,
        /// `.hide_on_create()`: not written on create (the write gate for `create`).
        hide_on_create: bool,
        mode: ManyMode,
        max_items: u32,
        pivot: Vec<PivotDef>,
        /// `.approval(..)` / `.no_approval()`, or the default.
        approval: super::approval::RuleChoice,
    },
}

/// One hop of a relation path, from `source` to `target` (resource slugs).
#[derive(Clone, Debug)]
pub(crate) struct Hop {
    pub(crate) kind: HopKind,
    pub(crate) source: String,
    pub(crate) target: String,
    pub(crate) source_model: ModelRef,
    pub(crate) target_model: ModelRef,
}

/// How a hop correlates its two sides.
#[derive(Clone, Debug)]
pub(crate) enum HopKind {
    /// `outer.fk = inner.key`: the source's belongs-to column.
    BelongsTo { fk: &'static str },
    /// `outer.key = inner.fk`: the target's belongs-to column to the source.
    HasMany { fk: &'static str },
    /// `outer.key = pivot.parent_column` and `pivot.related_column = inner.key`.
    Many(Pivot),
}

/// A many-to-many hop's join table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pivot {
    pub(crate) table: &'static str,
    pub(crate) parent_column: &'static str,
    pub(crate) related_column: &'static str,
    /// The join row's columns, with whether an insert must set each.
    pub(crate) columns: Vec<(&'static str, bool)>,
    pub(crate) created_at: Option<&'static str>,
    pub(crate) updated_at: Option<&'static str>,
}

type Resources = [Arc<dyn ErasedResource>];

/// Resolves every resource's relation declarations.
///
/// # Errors
///
/// Every declaration error, in resource and declaration order: each declaration's first, then the
/// resource's relation predicates where none may go (they read no declaration); then, when every
/// declaration resolved (a predicate over a broken one would repeat its error), each static
/// clause's, scope's, filter's and pivot's.
pub(crate) fn resolve(resources: &Resources) -> Result<Registry, Vec<String>> {
    let mut decls = Vec::new();
    let mut problems = Vec::new();
    for res in resources {
        for declared in res.relation_decls() {
            let resolved = Resolver {
                resources,
                res: res.as_ref(),
                id: DeclId::new(res.slug(), declared.field),
                source: declared.source,
                target: declared.target.as_deref(),
            }
            .resolve(declared);
            match resolved {
                Ok(decl) => decls.push(decl),
                Err(problem) => problems.push(problem),
            }
        }
        problems.extend(refuse_placements(res.as_ref()));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut predicates = Vec::new();
    for res in resources {
        let res = res.as_ref();
        for (what, expr) in static_clauses(res) {
            for node in expr.related_nodes() {
                if let Err(error) = resolve_predicate(resources, res, node, 1, &mut predicates) {
                    problems.push(format!("resource `{}`: {what}: {error}", res.slug()));
                    break;
                }
            }
        }
    }
    // A `relatable_scope`'s relation predicates, on the field's target.
    for res in resources {
        for field in res.fields() {
            let Some(scope) = field.relatable.as_ref().and_then(|relatable| relatable.scope.as_ref()) else {
                continue;
            };
            let slug = match &field.kind {
                FieldType::Relation(relation) => &relation.target_resource,
                FieldType::Many(many) => &many.target_resource,
                _ => continue,
            };
            let Some(target) = resources.iter().find(|target| target.slug() == slug) else {
                continue;
            };
            for node in scope.related_nodes() {
                if let Err(error) = resolve_predicate(resources, target.as_ref(), node, 1, &mut predicates) {
                    problems.push(format!(
                        "resource `{}`: field `{}`'s `relatable_scope`: {error}",
                        res.slug(),
                        field.name
                    ));
                    break;
                }
            }
        }
    }
    // A related tab's static clause, on its child, like a static view's; a through
    // tab's own predicate (the child's column to its intermediate) with it.
    for res in resources {
        for list in res.related() {
            let Some(child) = resources.iter().find(|child| child.slug() == list.resource) else {
                continue;
            };
            let through = list
                .through
                .as_ref()
                .map(|through| crate::tabs::through_node(through, crate::security::FilterValue::Int(0), None));
            let nodes = through
                .iter()
                .chain(list.filter.iter().flat_map(FilterExpr::related_nodes));
            for node in nodes {
                if let Err(error) = resolve_predicate(resources, child.as_ref(), node, 1, &mut predicates) {
                    problems.push(format!(
                        "resource `{}`: related tab `{}`: {error}",
                        res.slug(),
                        list.tab
                    ));
                    break;
                }
            }
        }
    }
    // The relation predicates of a count's or sum's filter (static, or a per-actor
    // filter's shape), on the aggregate's target, like a static view's on its resource.
    for decl in &decls {
        let (Feature::Count { filter, per_actor } | Feature::Sum { filter, per_actor, .. }) = &decl.feature else {
            continue;
        };
        let Some(clause) = filter.as_ref().or(per_actor.as_ref().map(|per_actor| &per_actor.shape)) else {
            continue;
        };
        let Some(target) = resources.iter().find(|res| res.slug() == decl.target()) else {
            continue;
        };
        for node in clause.related_nodes() {
            if let Err(error) = resolve_predicate(resources, target.as_ref(), node, 1, &mut predicates) {
                problems.push(format!("`{}`: its filter: {error}", decl.id));
                break;
            }
        }
    }
    // A filterable via field filters through its belongs-to, one hop only.
    for decl in &decls {
        let Feature::Via { column } = &decl.feature else {
            continue;
        };
        if !decl.intent.filterable {
            continue;
        }
        if decl.hops.len() != 1 {
            problems.push(format!(
                "`{}`: a two-hop via field can't be `.filterable(true)`; filter through both hops with `Filter::new` \
                 and `Clause::related`",
                decl.id
            ));
            continue;
        }
        let (Some(id), Some(res)) = (
            via_predicate(decl),
            resources.iter().find(|res| res.slug() == decl.id.resource()),
        ) else {
            continue;
        };
        let node = FilterExpr::Related {
            decl: id,
            negate: false,
            inner: Some(Box::new(FilterExpr::IsNull {
                col: (*column).to_owned(),
                is_null: false,
            })),
        };
        if let Err(error) = resolve_predicate(resources, res.as_ref(), &node, 1, &mut predicates) {
            problems.push(format!("`{}`: as a filter: {error}", decl.id));
        }
    }
    // One writable declaration per pivot: two writers would race on the same rows.
    let writable = |decl: &&Decl| matches!(decl.feature, Feature::Many { writable: true, .. });
    for (index, decl) in decls.iter().enumerate().filter(|(_, decl)| writable(decl)) {
        let table = pivot_table(decl);
        if let Some(other) = decls[index + 1..]
            .iter()
            .filter(writable)
            .find(|other| pivot_table(other) == table && other.connection == decl.connection)
        {
            problems.push(format!(
                "`{}` and `{}` both write the pivot `{}`; only one side of a pivot is writable, so make one \
                 `.read_only()`",
                decl.id,
                other.id,
                table.unwrap_or_default()
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let titles = titles(resources);
    Ok(Registry {
        decls,
        predicates,
        titles,
    })
}

/// The title reads of every belongs-to field declared sortable or searchable. One that can't be
/// read through a plan (a side that isn't a `ModelStore`, two connections, a target without a plain,
/// readable title column) gets none: the field keeps sorting and searching by its key, and boot
/// says so in the log. Nothing here fails boot.
fn titles(resources: &Resources) -> Vec<Decl> {
    let mut titles = Vec::new();
    for res in resources {
        for field in res.fields().iter().filter(|field| field.by_title.any()) {
            match title(resources, res.as_ref(), field) {
                Ok(decl) => {
                    field.by_title.set_keyed(false);
                    titles.push(decl);
                }
                Err(why) => {
                    field.by_title.set_keyed(true);
                    tracing::warn!(
                        resource = res.slug(),
                        field = %field.name,
                        "backroom: `{}.{}` sorts and searches by its key, not its target's title: {why}",
                        res.slug(),
                        field.name
                    );
                }
            }
        }
    }
    titles
}

/// The title read of the belongs-to field `field` of `res`, or why it has none.
fn title(resources: &Resources, res: &dyn ErasedResource, field: &crate::schema::FieldDef) -> Result<Decl, String> {
    let Some(relation) = field.relation() else {
        return Err("it isn't a belongs-to field".to_owned());
    };
    let Some(source_model) = res.store().model_ref() else {
        return Err(format!("the store of `{}` isn't a `ModelStore`", res.slug()));
    };
    let Some(target) = resources
        .iter()
        .find(|target| target.slug() == relation.target_resource)
    else {
        return Err(format!("`{}` isn't a registered resource", relation.target_resource));
    };
    let Some(target_model) = target.store().model_ref() else {
        return Err(format!("the store of `{}` isn't a `ModelStore`", target.slug()));
    };
    if source_model.connection != target_model.connection {
        return Err(format!(
            "`{}` and `{}` use different connections",
            res.slug(),
            target.slug()
        ));
    }
    let Some(title) = target.title_field().filter(|title| *title != target_model.key) else {
        return Err(format!("`{}` has no title field", target.slug()));
    };
    let Some(column) = target.field(title) else {
        return Err(format!("`{}` has no field `{title}`", target.slug()));
    };
    let plain = !column.computed
        && !column.is_relation_derived()
        && !column.kind.is_shaped()
        && !matches!(
            column.kind,
            FieldType::Relation(_) | FieldType::Many(_) | FieldType::File(_) | FieldType::RawJson | FieldType::Password
        );
    if !plain {
        return Err(format!(
            "the title `{}.{title}` isn't a plain stored column",
            target.slug()
        ));
    }
    if column.is_write_only() || column.redact_in_audit {
        return Err(format!(
            "the title `{}.{title}` is write-only or redacted",
            target.slug()
        ));
    }
    // Boot runs once per panel; the plan's SQL names columns as `&'static str`.
    let fk: &'static str = Box::leak(field.name.clone().into_boxed_str());
    let column: &'static str = Box::leak(title.to_owned().into_boxed_str());
    Ok(Decl {
        id: DeclId::new(res.slug(), &field.name),
        feature: Feature::Via { column },
        hops: vec![Hop {
            kind: HopKind::BelongsTo { fk },
            source: res.slug().to_owned(),
            target: target.slug().to_owned(),
            source_model,
            target_model,
        }],
        connection: source_model.connection,
        intent: Intent {
            sortable: field.by_title.sort,
            searchable: field.by_title.search,
            filterable: false,
        },
    })
}

/// The relation predicate (unbound) a one-hop via field `decl` filters through: its
/// belongs-to column to the target.
pub(crate) fn via_predicate(decl: &Decl) -> Option<DeclId> {
    let [hop] = decl.hops.as_slice() else {
        return None;
    };
    let HopKind::BelongsTo { fk } = hop.kind else {
        return None;
    };
    Some(DeclId::unbound(super::Predicate {
        source: hop.source_model,
        kind: super::PredicateKind::BelongsTo {
            fk: ColumnRef {
                model: hop.source_model,
                column: fk,
            },
            target: hop.target_model,
        },
    }))
}

/// Every place on `res` a relation predicate can't go, each a boot error naming the place and the
/// fix (policy scopes refuse them where they're declared, and access hooks at run time).
fn refuse_placements(res: &dyn ErasedResource) -> Vec<String> {
    let at = |message: &str| format!("resource `{}`: {message}", res.slug());
    let mut problems = Vec::new();
    if res.base_query().is_some_and(|base| base.has_related()) {
        problems.push(at(
            "the base query can't hold a relation predicate; put it in a view (`View::new(..).default()`) or a \
             named filter",
        ));
    }
    if res.default_filters().is_some_and(FilterExpr::has_related) {
        problems.push(at(
            "default_filters: relation predicates can't be URL chips; use `View::new(..).default()` or a named \
             filter's `.default(..)`",
        ));
    }
    for metric in res
        .metrics()
        .iter()
        .filter(|metric| metric.filter.as_ref().is_some_and(FilterExpr::has_related))
    {
        problems.push(at(&format!(
            "metric `{}`: a relation predicate can't filter a metric; count a relation with `f.count` instead",
            metric.name
        )));
    }
    // A count's or sum's filter may hold relation predicates; `resolve` registers them.
    problems
}

/// The static clauses of `res` that may hold relation predicates: each named filter's
/// sample builds (a toggle's; boot refuses one in a filter that takes an input), and each static
/// view's clause.
fn static_clauses(res: &dyn ErasedResource) -> Vec<(String, &FilterExpr)> {
    let mut clauses = Vec::new();
    for def in res.named_filters() {
        for node in &def.related {
            clauses.push((format!("filter `{}`", def.name), node));
        }
    }
    for def in res.views() {
        if let crate::filters::ViewClause::Static(Some(Ok(expr))) = &def.clause {
            clauses.push((format!("view `{}`", def.name), expr));
        }
    }
    clauses
}

/// Resolves the relation predicate `node` of a clause over `res` (at `depth`, 1 or 2) and the
/// predicates nested in its inner clause, registering each relation once.
fn resolve_predicate(
    resources: &Resources,
    res: &dyn ErasedResource,
    node: &FilterExpr,
    depth: usize,
    predicates: &mut Vec<Decl>,
) -> Result<(), String> {
    let FilterExpr::Related { decl, inner, .. } = node else {
        return Ok(());
    };
    if depth > super::MAX_PREDICATE_DEPTH {
        return Err("relation predicates nest at most two deep; flatten the clause".to_owned());
    }
    let Some(predicate) = decl.predicate() else {
        return Err(format!("`{decl}` isn't a relation predicate a clause built"));
    };
    let resolver = Resolver {
        resources,
        res,
        id: decl.bind(res.slug()),
        source: predicate.source,
        target: None,
    };
    let resolved = resolver.predicate(predicate)?;
    let target = resolver
        .resource(resolved.target())
        .ok_or_else(|| format!("`{}` has no target resource", resolved.id))?;
    if let Some(inner) = inner.as_deref() {
        for column in inner.columns() {
            match target.field(column) {
                None => {
                    return resolver.fail(format!(
                        "its inner clause reads `{column}`, which isn't a field of `{}`; read one of its fields",
                        target.slug()
                    ));
                }
                Some(field) if field.is_write_only() || field.redact_in_audit => {
                    return resolver.fail(format!(
                        "its inner clause reads `{}.{column}`, which is redacted or write-only there; a predicate \
                         would leak it",
                        target.slug()
                    ));
                }
                Some(_) => {}
            }
        }
        if inner.is_opaque() && !target.store().supports_sql_conditions() {
            return resolver.fail(format!(
                "its inner clause is opaque, and the store of `{}` can't apply opaque conditions",
                target.slug()
            ));
        }
        for nested in inner.related_nodes() {
            resolve_predicate(resources, target, nested, depth + 1, predicates)?;
        }
    }
    if !predicates.iter().any(|known| known.id == resolved.id) {
        predicates.push(resolved);
    }
    Ok(())
}

/// Whether `expr` holds an opaque operand anywhere, relation predicates' inner clauses included.
fn any_opaque(expr: &FilterExpr) -> bool {
    match expr {
        FilterExpr::Sql(_) => true,
        FilterExpr::And(items) | FilterExpr::Or(items) => items.iter().any(any_opaque),
        FilterExpr::Related { inner, .. } => inner.as_deref().is_some_and(any_opaque),
        _ => false,
    }
}

fn pivot_table(decl: &Decl) -> Option<&'static str> {
    decl.hops.iter().find_map(|hop| match &hop.kind {
        HopKind::Many(pivot) => Some(pivot.table),
        _ => None,
    })
}

/// Whether `name` is a relation field name: `[a-z][a-z0-9_]*`.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Resolves one declaration of `res`, or one relation predicate over it.
struct Resolver<'a> {
    resources: &'a Resources,
    res: &'a dyn ErasedResource,
    /// The declaration's id (a predicate's, bound to `res`).
    id: DeclId,
    /// The source model, as declared.
    source: ModelRef,
    /// `.target("slug")` (never on a predicate).
    target: Option<&'a str>,
}

impl<'a> Resolver<'a> {
    fn id(&self) -> DeclId {
        self.id.clone()
    }

    /// `"`slug.field`: message"`.
    fn fail<T>(&self, message: impl std::fmt::Display) -> Result<T, String> {
        Err(format!("`{}`: {message}", self.id))
    }

    fn resource(&self, slug: &str) -> Option<&'a dyn ErasedResource> {
        self.resources.iter().find(|res| res.slug() == slug).map(AsRef::as_ref)
    }

    /// A relation predicate's relation: one hop, read by `EXISTS` only.
    fn predicate(&self, predicate: &super::Predicate) -> Result<Decl, String> {
        self.model_store(self.res, &predicate.source)?;
        let hop = match &predicate.kind {
            super::PredicateKind::Source(source) => self.aggregate_hop(source)?,
            super::PredicateKind::BelongsTo { fk, target } => {
                if fk.model.id != predicate.source.id {
                    return self.fail(format!(
                        "`{}` is a column of `{}`, not of `{}`; relate through the source's own belongs-to column",
                        fk.column, fk.model.name, predicate.source.name
                    ));
                }
                let to = self.belongs_to(self.res, fk, target, &format!("the inner clause of `{}`", fk.column))?;
                Hop {
                    kind: HopKind::BelongsTo { fk: fk.column },
                    source: self.res.slug().to_owned(),
                    target: to.slug().to_owned(),
                    source_model: predicate.source,
                    target_model: *target,
                }
            }
        };
        let hops = vec![hop];
        let connection = self.connection(&hops)?;
        Ok(Decl {
            id: self.id(),
            feature: Feature::Exists,
            hops,
            connection,
            intent: Intent::default(),
        })
    }

    fn resolve(&self, declared: &Declared) -> Result<Decl, String> {
        let name = declared.field;
        if let DeclaredKind::Many(DeclaredMany { relation, .. })
        | DeclaredKind::Count {
            source: SourceRef::Many(relation),
            ..
        }
        | DeclaredKind::Sum {
            source: SourceRef::Many(relation),
            ..
        } = &declared.kind
            && relation.facts.is_none()
        {
            return self.fail(
                "it takes a many-to-many relation method `#[model]` generates, such as `Article::tags`; pass the \
                 method itself",
            );
        }
        if !valid_name(name) {
            return self
                .fail("relation field names are lowercase letters, digits and `_`, starting with a letter; rename it");
        }
        if self.res.fields().iter().filter(|field| field.name == name).count() > 1 {
            return self.fail(format!(
                "the name is already a field of `{}`; rename one of them",
                self.res.slug()
            ));
        }
        if self.res.named_filters().iter().any(|filter| filter.name == name) {
            return self.fail(format!(
                "the name is already a filter of `{}`; rename one of them",
                self.res.slug()
            ));
        }
        if self.res.views().iter().any(|view| view.name == name) {
            return self.fail(format!(
                "the name is already a view of `{}`; rename one of them",
                self.res.slug()
            ));
        }
        self.model_store(self.res, &declared.source)?;
        let (feature, hops) = match &declared.kind {
            DeclaredKind::Via { path, column } => self.via(path, column)?,
            DeclaredKind::Count {
                source,
                filter,
                per_actor,
            } => {
                let hop = self.aggregate_hop(source)?;
                let filter = self.filter(filter.as_ref())?;
                let per_actor = self.per_actor(&hop, filter.as_ref(), per_actor.as_ref())?;
                (Feature::Count { filter, per_actor }, vec![hop])
            }
            DeclaredKind::Sum {
                source,
                column,
                kind: sum_kind,
                filter,
                per_actor,
            } => {
                let hop = self.aggregate_hop(source)?;
                let target = self.resource(&hop.target).ok_or_else(|| self.id().to_string())?;
                match target.field(column.column) {
                    None => {
                        return self.fail(format!(
                            "it sums `{}`, which isn't a field of `{}`; sum one of its fields",
                            column.column, hop.target
                        ));
                    }
                    Some(field)
                        if !matches!(field.kind, FieldType::Integer | FieldType::Float | FieldType::Decimal) =>
                    {
                        return self.fail(format!(
                            "it sums `{}.{}`, which isn't a number; sum an integer, float or decimal field",
                            hop.target, column.column
                        ));
                    }
                    Some(_) => {}
                }
                let filter = self.filter(filter.as_ref())?;
                let per_actor = self.per_actor(&hop, filter.as_ref(), per_actor.as_ref())?;
                (
                    Feature::Sum {
                        column: column.column,
                        kind: sum_kind.as_ref().clone(),
                        filter,
                        per_actor,
                    },
                    vec![hop],
                )
            }
            DeclaredKind::Many(many) => self.many(many)?,
        };
        let connection = self.connection(&hops)?;
        Ok(Decl {
            id: self.id(),
            feature,
            hops,
            connection,
            intent: declared.intent,
        })
    }

    /// `res` is a `ModelStore` resource over `model`.
    fn model_store(&self, res: &dyn ErasedResource, model: &ModelRef) -> Result<(), String> {
        match res.store().model_type() {
            Some(id) if id == model.id => Ok(()),
            Some(_) => self.fail(format!(
                "`{}` isn't a resource of `{}`; name a resource of `{}` with `.target(\"slug\")`",
                res.slug(),
                model.name,
                model.name
            )),
            None => self.fail(format!(
                "the store of `{}` isn't a `ModelStore`; a relation plan reads through `ModelStore` on every side",
                res.slug()
            )),
        }
    }

    /// The resource a hop to `model` reaches: the one `.target("slug")` names, else the model's only
    /// resource.
    fn target(&self, model: &ModelRef) -> Result<&'a dyn ErasedResource, String> {
        if let Some(slug) = self.target {
            let Some(res) = self.resource(slug) else {
                return self.fail(format!(
                    "`.target(\"{slug}\")` names no registered resource; name a resource of `{}`",
                    model.name
                ));
            };
            self.model_store(res, model)?;
            return Ok(res);
        }
        let candidates: Vec<&dyn ErasedResource> = self
            .resources
            .iter()
            .filter(|res| res.store().model_type() == Some(model.id))
            .map(AsRef::as_ref)
            .collect();
        match candidates.as_slice() {
            [] => self.fail(format!(
                "`{}` has no registered resource; register one (`#[derive(Admin)]`), or drop the field",
                model.name
            )),
            [one] => Ok(*one),
            several => {
                let slugs: Vec<String> = several.iter().map(|res| format!("`{}`", res.slug())).collect();
                self.fail(format!(
                    "`{}` has several resources ({}); name one with `.target(\"slug\")`",
                    model.name,
                    slugs.join(", ")
                ))
            }
        }
    }

    /// The resource the belongs-to field `fk` of `from` points at, which must be a resource of
    /// `expected`.
    fn belongs_to(
        &self,
        from: &'a dyn ErasedResource,
        fk: &ColumnRef,
        expected: &ModelRef,
        next: &str,
    ) -> Result<&'a dyn ErasedResource, String> {
        let Some(relation) = from.field(fk.column).and_then(|field| field.relation()) else {
            return self.fail(format!(
                "`{}` isn't a relation field of `{}`; a via path steps through belongs-to fields",
                fk.column,
                from.slug()
            ));
        };
        let Some(target) = self.resource(&relation.target_resource) else {
            return self.fail(format!(
                "`{}.{}` relates to `{}`, which has no registered resource",
                from.slug(),
                fk.column,
                relation.target_resource
            ));
        };
        match target.store().model_type() {
            None => self.model_store(target, expected).map(|()| target),
            Some(id) if id != expected.id => self.fail(format!(
                "`{}.{}` points at `{}`, but {next} is a column of `{}`; each step must start where the last one \
                 points",
                from.slug(),
                fk.column,
                target.slug(),
                expected.name
            )),
            Some(_) => Ok(target),
        }
    }

    fn via(&self, path: &[ColumnRef], column: &ColumnRef) -> Result<(Feature, Vec<Hop>), String> {
        if path.len() > MAX_HOPS {
            return self.fail(format!(
                "a via path takes at most {MAX_HOPS} hops, and this one has {}; show a nearer column",
                path.len()
            ));
        }
        let mut hops = Vec::new();
        let mut from = self.res;
        let mut from_model = self.source;
        for (index, fk) in path.iter().enumerate() {
            let (expected, next) = match path.get(index + 1) {
                Some(next) => (next.model, format!("the next step `{}`", next.column)),
                None => (column.model, format!("`{}`", column.column)),
            };
            if fk.model.id != from_model.id {
                return self.fail(format!(
                    "`{}` is a column of `{}`, but the path is at `{}`; each step must start where the last one points",
                    fk.column, fk.model.name, from_model.name
                ));
            }
            let target = self.belongs_to(from, fk, &expected, &next)?;
            hops.push(Hop {
                kind: HopKind::BelongsTo { fk: fk.column },
                source: from.slug().to_owned(),
                target: target.slug().to_owned(),
                source_model: from_model,
                target_model: expected,
            });
            from = target;
            from_model = expected;
        }
        if let Some(slug) = self.target.filter(|slug| *slug != from.slug()) {
            return self.fail(format!(
                "`.target(\"{slug}\")` disagrees with the path, which ends at `{}`; drop `.target`",
                from.slug()
            ));
        }
        match from.field(column.column) {
            None => self.fail(format!(
                "it shows `{}`, which isn't a field of `{}`; show one of its fields",
                column.column,
                from.slug()
            )),
            Some(field) if field.is_write_only() || field.redact_in_audit => self.fail(format!(
                "it shows `{}.{}`, which is redacted or write-only there; a via column would leak it",
                from.slug(),
                column.column
            )),
            Some(_) => Ok((Feature::Via { column: column.column }, hops)),
        }
    }

    fn aggregate_hop(&self, source: &SourceRef) -> Result<Hop, String> {
        match source {
            SourceRef::HasMany(fk) => {
                let child = self.target(&fk.model)?;
                let points_here = child
                    .field(fk.column)
                    .and_then(|field| field.relation())
                    .is_some_and(|relation| relation.target_resource == self.res.slug());
                if !points_here {
                    return self.fail(format!(
                        "`{}.{}` isn't a relation field of `{}` to `{}`; count children by their belongs-to field to \
                         this resource",
                        child.slug(),
                        fk.column,
                        child.slug(),
                        self.res.slug()
                    ));
                }
                Ok(Hop {
                    kind: HopKind::HasMany { fk: fk.column },
                    source: self.res.slug().to_owned(),
                    target: child.slug().to_owned(),
                    source_model: self.source,
                    target_model: fk.model,
                })
            }
            SourceRef::Many(relation) => self.many_hop(relation),
        }
    }

    fn many_hop(&self, relation: &ManyRef) -> Result<Hop, String> {
        let Some(facts) = &relation.facts else {
            return self.fail(
                "it takes a many-to-many relation method `#[model]` generates, such as `Article::tags`; pass the \
                 method itself",
            );
        };
        if facts.morph {
            return self.fail(format!(
                "`{}` is a polymorphic many-to-many relation, and backroom relates through `#[belongs_to_many]` only; \
                 drop the field",
                facts.name
            ));
        }
        if facts.filtered {
            // Worded exactly so: the boot tests match on it.
            return Err(format!(
                "`{}` filters its pivot; backroom doesn't support filtered pivots.",
                self.id()
            ));
        }
        let target = self.target(&relation.related)?;
        Ok(Hop {
            kind: HopKind::Many(Pivot {
                table: facts.table,
                parent_column: facts.parent_column,
                related_column: facts.related_column,
                columns: facts.columns.clone(),
                created_at: facts.created_at,
                updated_at: facts.updated_at,
            }),
            source: self.res.slug().to_owned(),
            target: target.slug().to_owned(),
            source_model: relation.parent,
            target_model: relation.related,
        })
    }

    fn many(&self, many: &DeclaredMany) -> Result<(Feature, Vec<Hop>), String> {
        let hop = self.many_hop(&many.relation)?;
        if !(1..=MAX_ITEMS).contains(&many.max_items) {
            return self.fail(format!("`max_items` is 1 to {MAX_ITEMS}, and it's {}", many.max_items));
        }
        if !many.pivot.is_empty() && many.mode != ManyMode::Tab {
            return self.fail("pivot columns show in a tab; add `.as_tab()`");
        }
        if !many.columns.is_empty() {
            if many.mode != ManyMode::Tab {
                return self.fail("`.columns(..)` are a tab's columns; add `.as_tab()`");
            }
            if many.columns.len() > 6 {
                return self.fail(format!(
                    "`.columns(..)` takes at most 6, and it has {}",
                    many.columns.len()
                ));
            }
            let target = self.target(&many.relation.related)?;
            if let Some(column) = many.columns.iter().find(|column| target.field(column).is_none()) {
                return self.fail(format!(
                    "`.columns(..)` names `{column}`, which isn't a field of `{}`",
                    target.slug()
                ));
            }
        }
        // A declared rule's roles and TTL, never clamped.
        if let super::approval::RuleChoice::Declared(rule) = &many.approval
            && let Some(problem) = rule.problem()
        {
            return self.fail(problem);
        }
        if many.writable {
            if many.relation.parent.id == many.relation.related.id {
                return self.fail(format!(
                    "`{}` relates `{}` to itself, and self-relations are read-only; add `.read_only()`",
                    self.id.field(),
                    many.relation.parent.name
                ));
            }
            if let HopKind::Many(pivot) = &hop.kind
                && let Some((column, _)) = pivot.columns.iter().find(|(_, required)| *required)
            {
                return self.fail(format!(
                    "the join row's `{column}` column is required, so backroom can't attach rows; give it a database \
                     default (`#[default]`), make it an `Option`, or add `.read_only()`"
                ));
            }
            if let Some(Some(connection)) = self.res.store().db_connection() {
                return self.fail(format!(
                    "writable relations live on the default connection with their audit rows, and `{}` uses \
                     `{connection}`; add `.read_only()`",
                    self.res.slug()
                ));
            }
            let capabilities = self.res.store().capabilities();
            if !(capabilities.create || capabilities.update) {
                return self.fail(format!(
                    "the store of `{}` can't create or update, so the relation can't be written; add `.read_only()`",
                    self.res.slug()
                ));
            }
        }
        Ok((
            Feature::Many {
                writable: many.writable,
                human_only: many.human_only,
                hide_on_create: many.hide_on_create,
                mode: many.mode,
                max_items: many.max_items,
                pivot: many.pivot.clone(),
                approval: many.approval.clone(),
            },
            vec![hop],
        ))
    }

    fn filter(&self, filter: Option<&Result<FilterExpr, String>>) -> Result<Option<FilterExpr>, String> {
        match filter {
            None => Ok(None),
            Some(Ok(filter)) => Ok(Some(filter.clone())),
            Some(Err(error)) => self.fail(format!("its filter: {error}")),
        }
    }

    /// A `.filter_with(reads, shape, build)` declaration, checked against the
    /// aggregate's target (`build` is never called at boot). The shape's relation predicates are
    /// resolved with the static ones, in [`resolve`].
    fn per_actor(
        &self,
        hop: &Hop,
        filter: Option<&FilterExpr>,
        declared: Option<&super::DeclaredPerActor>,
    ) -> Result<Option<Arc<PerActor>>, String> {
        let Some(declared) = declared else {
            return Ok(None);
        };
        if filter.is_some() {
            return self.fail("it has both `.filter(..)` and `.filter_with(..)`; keep one");
        }
        let shape = match &declared.shape {
            Err(error) => return self.fail(format!("its `filter_with` shape: {error}")),
            Ok(None) => {
                return self.fail(
                    "the `filter_with` shape is `Clause::all()`, which leaves nothing to compare; declare the clause \
                     `build` returns, with placeholder operands",
                );
            }
            Ok(Some(shape)) => shape,
        };
        if any_opaque(shape) {
            return self.fail(
                "the `filter_with` shape is opaque (`Clause::sql`), and an opaque clause can't be compared; filter \
                 by columns",
            );
        }
        let target = self.resource(&hop.target).ok_or_else(|| self.id().to_string())?;
        for column in &declared.reads {
            match target.field(column) {
                None => {
                    return self.fail(format!(
                        "`filter_with` reads `{column}`, which isn't a field of `{}`; name one of its fields",
                        target.slug()
                    ));
                }
                Some(field) if field.is_write_only() || field.redact_in_audit => {
                    return self.fail(format!(
                        "`filter_with` reads `{}.{column}`, which is redacted or write-only there; a filter would \
                         leak it",
                        target.slug()
                    ));
                }
                Some(_) => {}
            }
        }
        if let Some(column) = shape
            .columns()
            .into_iter()
            .find(|column| !declared.reads.contains(column))
        {
            return self.fail(format!(
                "the `filter_with` shape reads `{column}`, which isn't in its `reads`; add it there"
            ));
        }
        Ok(Some(Arc::new(PerActor {
            reads: declared.reads.clone(),
            shape: shape.clone(),
            build: Arc::clone(&declared.build),
        })))
    }

    /// Every side of the plan on one connection.
    fn connection(&self, hops: &[Hop]) -> Result<Option<&'static str>, String> {
        let source = self.source.connection;
        for hop in hops {
            let Some(target) = self.resource(&hop.target) else {
                continue;
            };
            self.model_store(target, &hop.target_model)?;
            let connection = hop.target_model.connection;
            if connection != source {
                let name = |connection: Option<&str>| connection.unwrap_or("default").to_owned();
                return self.fail(format!(
                    "`{}` is on the `{}` connection and `{}` on `{}`; a relation plan reads one connection, so move \
                     one model or drop the field",
                    self.res.slug(),
                    name(source),
                    hop.target,
                    name(connection)
                ));
            }
        }
        Ok(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AdminContext;
    use crate::resource::{ListPage, ListQuery, Resource, ResourceStore, StoreCapabilities};
    use crate::schema::{FieldDef, RelationDef, TitleIntent};
    use crate::{BackroomError, BoxFuture};
    use serde_json::Value;

    struct Store(Option<ModelRef>);

    impl ResourceStore for Store {
        fn capabilities(&self) -> StoreCapabilities {
            StoreCapabilities::default()
        }

        fn list<'a>(
            &'a self,
            _: &'a AdminContext,
            q: ListQuery,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
            Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, None)) })
        }

        fn get<'a>(
            &'a self,
            _: &'a AdminContext,
            _: String,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
            Box::pin(async { Ok(None) })
        }

        fn model_ref(&self) -> Option<ModelRef> {
            self.0
        }
    }

    struct Fake {
        slug: &'static str,
        fields: Vec<FieldDef>,
        title: Option<&'static str>,
        store: Store,
    }

    impl Resource for Fake {
        type Store = Store;

        fn slug(&self) -> &'static str {
            self.slug
        }
        fn label(&self) -> &'static str {
            "Fake"
        }
        fn plural_label(&self) -> &'static str {
            "Fakes"
        }
        fn fields(&self) -> Vec<FieldDef> {
            self.fields.clone()
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
        fn title_field(&self) -> Option<&'static str> {
            self.title
        }
    }

    fn model(table: &'static str, connection: Option<&'static str>) -> Option<ModelRef> {
        Some(ModelRef {
            id: std::any::TypeId::of::<Fake>(),
            name: table,
            table,
            key: "id",
            connection,
            integer_key: true,
        })
    }

    /// The tasks (a belongs-to `vendor_id` declared sortable and searchable) and the vendors, the
    /// vendors' `name` as `title` makes it, then each one's title read or why it has none.
    fn read(
        task_model: Option<ModelRef>,
        vendors: Option<(Option<ModelRef>, Option<&'static str>, FieldDef)>,
    ) -> (Result<Decl, String>, Vec<Arc<dyn ErasedResource>>) {
        let mut vendor = FieldDef::new("vendor_id", FieldType::Relation(RelationDef::new("vendors", "name")));
        vendor.by_title = TitleIntent::new(true, true);
        let tasks = crate::resource::erase(Fake {
            slug: "tasks",
            fields: vec![FieldDef::new("id", FieldType::Integer), vendor],
            title: None,
            store: Store(task_model),
        });
        let mut resources = vec![tasks];
        if let Some((model, title, name)) = vendors {
            resources.push(crate::resource::erase(Fake {
                slug: "vendors",
                fields: vec![FieldDef::new("id", FieldType::Integer), name],
                title,
                store: Store(model),
            }));
        }
        let field = resources[0].field("vendor_id").expect("vendor_id").clone();
        (title(&resources, resources[0].as_ref(), &field), resources)
    }

    fn why(result: Result<Decl, String>) -> String {
        result.expect_err("no title read")
    }

    #[test]
    fn each_title_a_plan_cant_read_falls_back_to_the_key_and_says_why() {
        let name = || FieldDef::new("name", FieldType::String);
        let vendors = |title: Option<&'static str>, field: FieldDef| Some((model("m_vendors", None), title, field));
        let tasks = || model("m_tasks", None);

        let (read_ok, resources) = read(tasks(), vendors(Some("name"), name()));
        assert!(read_ok.is_ok(), "{:?}", read_ok.err());
        titles(&resources);
        assert!(resources[0].field("vendor_id").expect("field").by_title.title_sort());

        for (case, (result, _), expected) in [
            (
                "source store",
                read(None, vendors(Some("name"), name())),
                "the store of `tasks` isn't a `ModelStore`",
            ),
            (
                "unregistered target",
                read(tasks(), None),
                "`vendors` isn't a registered resource",
            ),
            (
                "target store",
                read(tasks(), Some((None, Some("name"), name()))),
                "the store of `vendors` isn't a `ModelStore`",
            ),
            (
                "connections",
                read(tasks(), Some((model("m_vendors", Some("other")), Some("name"), name()))),
                "use different connections",
            ),
            ("no title", read(tasks(), vendors(None, name())), "has no title field"),
            (
                "the key as title",
                read(tasks(), vendors(Some("id"), name())),
                "has no title field",
            ),
            (
                "an unknown title",
                read(tasks(), vendors(Some("label"), name())),
                "has no field `label`",
            ),
            (
                "computed",
                read(
                    tasks(),
                    vendors(Some("name"), {
                        let mut field = name();
                        field.computed = true;
                        field
                    }),
                ),
                "isn't a plain stored column",
            ),
            (
                "JSON",
                read(
                    tasks(),
                    vendors(Some("name"), FieldDef::new("name", FieldType::RawJson)),
                ),
                "isn't a plain stored column",
            ),
            (
                "write-only",
                read(
                    tasks(),
                    vendors(Some("name"), FieldDef::new("name", FieldType::Password)),
                ),
                "isn't a plain stored column",
            ),
            (
                "a belongs-to",
                read(
                    tasks(),
                    vendors(
                        Some("name"),
                        FieldDef::new("name", FieldType::Relation(RelationDef::new("tasks", "id"))),
                    ),
                ),
                "isn't a plain stored column",
            ),
            (
                "redacted",
                read(
                    tasks(),
                    vendors(Some("name"), {
                        let mut field = name();
                        field.redact_in_audit = true;
                        field
                    }),
                ),
                "is write-only or redacted",
            ),
        ] {
            let why = why(result);
            assert!(why.contains(expected), "{case}: {why}");
        }

        // Boot marks a field without a title read: it sorts and searches by its key.
        let (_, resources) = read(tasks(), vendors(None, name()));
        titles(&resources);
        let intent = &resources[0].field("vendor_id").expect("field").by_title;
        assert!(intent.any() && !intent.title_sort() && !intent.title_search());
    }
}
