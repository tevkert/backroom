//! Relations: declarations in resource files (`f.via`, `f.count`, `f.sum`, `f.many`), resolved
//! at boot into typed hops (`paths.rs`), and the registry every relation reader starts from.
//!
//! A declaration records only static facts: models, columns, and (through `model_shim`) a many
//! relation's join table. `check` resolves every declaration against the registered resources and
//! refuses what backroom can't serve, before any request.

pub(crate) mod approval;
pub(crate) mod builtin;
pub(crate) mod change;
pub(crate) mod eligible;
pub(crate) mod options;
pub(crate) mod paths;
pub(crate) mod pivots;
pub(crate) mod plan;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub mod probe;
pub(crate) mod project;
pub(crate) mod read;
pub(crate) mod route;
pub(crate) mod seam;
pub(crate) mod shape;
pub(crate) mod sql;
pub(crate) mod writable;

pub use self::approval::ApprovalRule;
pub(crate) use self::change::{
    CheckedDeltas, RelationDeltas, apply_all, check_deltas, lock_parent, manifest_write_keys, prepare,
    put_write_schemas, split_body,
};
pub(crate) use self::eligible::{
    Availability, affordances, affordances_traced, availability, availability_or_none, depends_on, eligible,
    fill_names, gate_open_traced, inspect_lines, manifest_keys, plans_clause, sets_any_many_traced, title_decl,
};
// Only the test helpers ask for one gate's state on its own.
#[cfg(feature = "testing")]
pub(crate) use self::eligible::gate_open;
pub(crate) use self::options::many_options;
#[allow(
    unused_imports,
    reason = "approval previews, stored results and replies use only some of these"
)]
pub(crate) use self::project::{Projected, project};
pub(crate) use self::read::{Filler, RelationSpec, enrich_written, never};
pub use self::route::RelatedPage;
pub(crate) use self::route::related;

use std::any::TypeId;
use std::fmt;
use std::sync::Arc;

use laravel::model::{Column, ManyToMany, Model};
use serde::Serialize;

use crate::schema::{FieldType, ManyMode, PivotDef};
use crate::security::FilterExpr;

pub(crate) use self::paths::{Decl, Registry};
#[allow(
    unused_imports,
    reason = "writes call `ready` before touching a pivot; not every build uses the rest"
)]
pub(crate) use self::pivots::{PivotStatus, Readiness, check_db_all, ready};
// Only the test helpers run the boot check again on their own.
#[cfg(feature = "testing")]
pub(crate) use self::pivots::check_db;
#[allow(
    unused_imports,
    reason = "the readers (list, count, sort, search, predicates, tabs) use only some of these"
)]
pub(crate) use self::plan::{EligibleOp, Extra, Nest, Purpose, RelationPlan, plan, plan_with};

/// The stable identity of one relation declaration: the source resource's slug and the field's
/// name (`articles.tags`). Unique in a panel, since slugs and field names are.
///
/// A relation predicate's declaration is named the same way, after its relation: the many
/// method (`articles.tags`), the belongs-to column (`orders.good_id`), or the child table and its
/// column (`suppliers.m16_goods.supplier_id`). As `Clause::has` builds it, it doesn't know its
/// source resource yet (it's *unbound*, printed as the relation alone); the kernel binds it to the
/// resource whose clause it is before planning it.
#[derive(Clone, Debug)]
pub struct DeclId {
    resource: String,
    field: String,
    /// The relation as the clause named it (only on an unbound predicate): what boot resolves.
    predicate: Option<Arc<Predicate>>,
    /// A scope the kernel adds to the last target's set, beside its `List` scope: a through tab's
    /// tenant pin. Its columns aren't the reader's to see, so the planner doesn't check them, and
    /// no surface can set it. Equality ignores it: the kernel pins only a tab's own predicate,
    /// which every row of the tab passes, so a reader's equal node in the same filter (which
    /// shares the pinned condition) keeps the same rows. The compiler finds a node's condition
    /// by equality, so a pinned node must never follow an unpinned, equal one in one filter: the
    /// tab's predicate, the only pinned node, comes before every clause a reader adds.
    pin: Option<Arc<crate::security::FilterExpr>>,
}

impl PartialEq for DeclId {
    fn eq(&self, other: &Self) -> bool {
        (&self.resource, &self.field) == (&other.resource, &other.field)
    }
}

impl Eq for DeclId {}

impl std::hash::Hash for DeclId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (&self.resource, &self.field).hash(state);
    }
}

impl PartialOrd for DeclId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DeclId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.resource, &self.field).cmp(&(&other.resource, &other.field))
    }
}

impl DeclId {
    /// The declaration of `field` on the resource `resource`.
    pub(crate) fn new(resource: impl Into<String>, field: impl Into<String>) -> Self {
        Self {
            resource: resource.into(),
            field: field.into(),
            predicate: None,
            pin: None,
        }
    }

    /// A predicate's relation, not yet bound to a source resource.
    pub(crate) fn unbound(predicate: Predicate) -> Self {
        Self {
            resource: String::new(),
            field: predicate.key(),
            predicate: Some(Arc::new(predicate)),
            pin: None,
        }
    }

    /// Whether the id names its source resource.
    pub(crate) fn is_bound(&self) -> bool {
        !self.resource.is_empty()
    }

    /// The same relation on the source resource `slug`.
    pub(crate) fn bind(&self, slug: &str) -> Self {
        Self {
            pin: self.pin.clone(),
            ..Self::new(slug, self.field.clone())
        }
    }

    /// The same relation with `scope` added to its last target's set by the kernel (see `pin`).
    pub(crate) fn pinned(&self, scope: crate::security::FilterExpr) -> Self {
        Self {
            pin: Some(Arc::new(scope)),
            ..self.clone()
        }
    }

    /// The kernel's scope on the last target, if [`pinned`](Self::pinned).
    pub(crate) fn pin(&self) -> Option<&crate::security::FilterExpr> {
        self.pin.as_deref()
    }

    /// The relation as the clause named it (an unbound predicate's).
    pub(crate) fn predicate(&self) -> Option<&Predicate> {
        self.predicate.as_deref()
    }

    /// The source resource's slug (empty on an unbound predicate).
    pub fn resource(&self) -> &str {
        &self.resource
    }

    /// The field's name (a predicate's relation).
    pub fn field(&self) -> &str {
        &self.field
    }
}

impl fmt::Display for DeclId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.resource.is_empty() {
            f.write_str(&self.field)
        } else {
            write!(f, "{}.{}", self.resource, self.field)
        }
    }
}

/// A relation predicate's relation, as `Clause::has` / `doesnt_have` / `related` / `not_related`
/// name it: the source model and what it steps through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Predicate {
    /// The model whose rows the predicate keeps.
    pub(crate) source: ModelRef,
    pub(crate) kind: PredicateKind,
}

/// What a predicate steps through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PredicateKind {
    /// `has` / `doesnt_have`: a many-to-many method, or a child's belongs-to column to the source.
    Source(SourceRef),
    /// `related` / `not_related`: a belongs-to column of the source, to `target`'s rows.
    BelongsTo { fk: ColumnRef, target: ModelRef },
}

impl Predicate {
    /// The relation's name in its [`DeclId`]: the many method (`tags`), the belongs-to column
    /// (`good_id`), or the child's table and column (`m16_goods.supplier_id`).
    pub(crate) fn key(&self) -> String {
        match &self.kind {
            PredicateKind::Source(SourceRef::Many(many)) => many.method.to_owned(),
            PredicateKind::Source(SourceRef::HasMany(fk)) => format!("{}.{}", fk.model.table, fk.column),
            PredicateKind::BelongsTo { fk, .. } => fk.column.to_owned(),
        }
    }
}

impl Serialize for DeclId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A model as a declaration names it: its type and the `Model::META` facts boot checks read.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelRef {
    pub(crate) id: TypeId,
    pub(crate) name: &'static str,
    pub(crate) table: &'static str,
    pub(crate) key: &'static str,
    pub(crate) connection: Option<&'static str>,
    /// Whether the key is an integer (a relation built-in's `ids` are then integers).
    pub(crate) integer_key: bool,
}

impl ModelRef {
    /// The facts of `M`.
    pub(crate) fn of<M: Model>() -> Self {
        let key = TypeId::of::<M::Key>();
        let integers = [
            TypeId::of::<i8>(),
            TypeId::of::<i16>(),
            TypeId::of::<i32>(),
            TypeId::of::<i64>(),
            TypeId::of::<u8>(),
            TypeId::of::<u16>(),
            TypeId::of::<u32>(),
            TypeId::of::<u64>(),
        ];
        Self {
            id: TypeId::of::<M>(),
            name: M::META.name,
            table: M::META.table,
            key: M::META.key.name(),
            connection: M::META.connection,
            integer_key: integers.contains(&key),
        }
    }
}

/// A column of a model, as a declaration names it.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnRef {
    pub(crate) model: ModelRef,
    pub(crate) column: &'static str,
}

impl ColumnRef {
    /// The column `column` of `M`.
    pub(crate) fn of<M: Model, T>(column: Column<M, T>) -> Self {
        Self {
            model: ModelRef::of::<M>(),
            column: column.name(),
        }
    }
}

/// The path of an `f.via` field: one belongs-to column of `M` (`Order::product_id`), or two
/// chained ones (`(Order::product_id, Product::supplier_id)`).
///
/// Three columns compile, so that boot can say why they're refused: a path has at most two hops.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a via path of `{M}`",
    note = "a via path is a belongs-to column of the model, or a pair `(Order::product_id, Product::supplier_id)`"
)]
pub trait ViaPath<M> {
    /// The path's columns, in order.
    #[doc(hidden)]
    fn __columns(self) -> Vec<ColumnRef>;
}

impl<M: Model, K> ViaPath<M> for Column<M, K> {
    fn __columns(self) -> Vec<ColumnRef> {
        vec![ColumnRef::of(self)]
    }
}

impl<M: Model, K1, N1: Model, K2> ViaPath<M> for (Column<M, K1>, Column<N1, K2>) {
    fn __columns(self) -> Vec<ColumnRef> {
        vec![ColumnRef::of(self.0), ColumnRef::of(self.1)]
    }
}

impl<M: Model, K1, N1: Model, K2, N2: Model, K3> ViaPath<M> for (Column<M, K1>, Column<N1, K2>, Column<N2, K3>) {
    fn __columns(self) -> Vec<ColumnRef> {
        vec![ColumnRef::of(self.0), ColumnRef::of(self.1), ColumnRef::of(self.2)]
    }
}

/// A many-to-many relation method of `M` that `#[model]` generates, such as `Article::tags`:
/// `fn tags(&self) -> ManyToMany<Article, Tag, J>`, where `J` is the join row or `()`.
///
/// Passing another relation's method, such as a belongs-to's, doesn't compile.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a many-to-many relation method of `{M}`",
    note = "pass a `#[belongs_to_many]` relation's method, such as `Article::tags`"
)]
pub trait ManyRelation<M: Model>: Copy + Send + Sync + 'static {
    /// The related model.
    type Related: Model;
    /// The join row, or `()`.
    type Join;
}

impl<M, N, J, F> ManyRelation<M> for F
where
    F: Fn(&M) -> ManyToMany<M, N, J> + Copy + Send + Sync + 'static,
    M: Model,
    N: Model,
{
    type Related = N;
    type Join = J;
}

/// What `f.count` and `f.sum` aggregate over: a child's belongs-to column to `M`
/// (`Product::supplier_id` on suppliers, a has-many hop), or a many-to-many relation method of `M`
/// (`Article::tags`).
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be counted from `{M}`",
    note = "count a child's belongs-to column (`Product::supplier_id`) or a many-to-many method (`Article::tags`)"
)]
pub trait AggregateSource<M> {
    /// The model whose rows are counted or summed.
    type Target: Model;

    /// What the source names.
    #[doc(hidden)]
    fn __source(self) -> SourceRef;
}

impl<M: Model, C: Model, K> AggregateSource<M> for Column<C, K> {
    type Target = C;

    fn __source(self) -> SourceRef {
        SourceRef::HasMany(ColumnRef::of(self))
    }
}

// Spelled with the `Fn` bound rather than `ManyRelation` so coherence can tell it from the column
// impl (`Fn` is a fundamental trait; `ManyRelation` could be implemented downstream).
impl<M, N, J, F> AggregateSource<M> for F
where
    F: Fn(&M) -> ManyToMany<M, N, J> + Copy + Send + Sync + 'static,
    M: Model,
    N: Model,
{
    type Target = N;

    fn __source(self) -> SourceRef {
        SourceRef::Many(ManyRef::of::<M, F>(&self))
    }
}

/// An aggregate's source, as declared.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRef {
    /// A child's foreign key to the source.
    HasMany(ColumnRef),
    /// A many-to-many relation of the source.
    Many(ManyRef),
}

/// A many-to-many relation, as declared: its two models and, when the method is one `#[model]`
/// generated, its join table (through `model_shim`).
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManyRef {
    pub(crate) parent: ModelRef,
    pub(crate) related: ModelRef,
    /// The method's last path segment (`tags`), the field's name.
    pub(crate) method: &'static str,
    pub(crate) facts: Option<Box<crate::model_shim::ManyFacts>>,
}

impl ManyRef {
    /// The relation that `method` names.
    pub(crate) fn of<M: Model, F: ManyRelation<M>>(method: &F) -> Self {
        let facts = crate::model_shim::many_facts::<M, F::Related, F>(method).map(Box::new);
        let method = match &facts {
            Some(facts) => facts.name.rsplit("::").next().unwrap_or(facts.name),
            // Not a generated method: name the field after the function if it has a name (boot
            // refuses it either way).
            None => std::any::type_name::<F>()
                .rsplit("::")
                .next()
                .filter(|name| !name.contains('{'))
                .unwrap_or("relation"),
        };
        Self {
            parent: ModelRef::of::<M>(),
            related: ModelRef::of::<F::Related>(),
            method,
            facts,
        }
    }
}

/// A column type `f.sum` adds up: integers (summed as `i64`), floats, or decimals, or an `Option`
/// of one.
#[diagnostic::on_unimplemented(
    message = "`f.sum` can't add up `{Self}` values",
    note = "sum a column of integers, floats, or `Decimal`s"
)]
pub trait Numeric {
    /// The sum's field type.
    #[doc(hidden)]
    fn __sum_kind() -> FieldType;
}

macro_rules! numeric {
    ($kind:ident: $($ty:ty),*) => {$(
        impl Numeric for $ty {
            fn __sum_kind() -> FieldType {
                FieldType::$kind
            }
        }
    )*};
}

numeric!(Integer: i8, i16, i32, i64, u8, u16, u32);
numeric!(Float: f32, f64);
numeric!(Decimal: laravel::numeric::Decimal);

impl<T: Numeric> Numeric for Option<T> {
    fn __sum_kind() -> FieldType {
        T::__sum_kind()
    }
}

/// A join-row column type a many-to-many tab can show: integers, floats, decimals, `bool`,
/// `String`, `Date`, `DateTime`, `Timestamp`, `Uuid`, and their `Option`s.
#[diagnostic::on_unimplemented(
    message = "a many-to-many tab can't show a `{Self}` pivot column",
    note = "pivot columns are integers, floats, decimals, `bool`, `String`, dates, times, or `Uuid`s"
)]
pub trait PivotValue {
    /// The column's field type, and whether it's nullable.
    #[doc(hidden)]
    fn __pivot_kind() -> (FieldType, bool);
}

macro_rules! pivot_values {
    ($($kind:ident: $($ty:ty),*;)*) => {$($(
        impl PivotValue for $ty {
            fn __pivot_kind() -> (FieldType, bool) {
                (FieldType::$kind, false)
            }
        }
    )*)*};
}

pivot_values! {
    Integer: i8, i16, i32, i64, u8, u16, u32, u64;
    Float: f32, f64;
    Decimal: laravel::numeric::Decimal;
    Bool: bool;
    String: String;
    Date: laravel::time::civil::Date;
    DateTime: laravel::time::civil::DateTime;
    Timestamp: laravel::time::Timestamp;
    Uuid: uuid::Uuid;
}

impl<T: PivotValue> PivotValue for Option<T> {
    fn __pivot_kind() -> (FieldType, bool) {
        (T::__pivot_kind().0, true)
    }
}

/// The join-row columns a many-to-many tab shows: a `Column<J, T>` of the join row `J`, or a
/// tuple of up to 6.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a list of `{J}` columns",
    note = "name the join row's columns, such as `(Placement::position, Placement::created_at)`"
)]
pub trait PivotColumns<J> {
    /// The columns, in order.
    #[doc(hidden)]
    fn __pivot(self) -> Vec<PivotDef>;
}

fn pivot_def<J, T: PivotValue>(column: Column<J, T>) -> PivotDef {
    let (kind, nullable) = T::__pivot_kind();
    PivotDef {
        name: column.name().to_owned(),
        label: crate::schema::humanize(column.name()),
        kind,
        nullable,
    }
}

impl<J, T: PivotValue> PivotColumns<J> for Column<J, T> {
    fn __pivot(self) -> Vec<PivotDef> {
        vec![pivot_def(self)]
    }
}

macro_rules! pivot_tuples {
    ($($name:ident: $ty:ident),+) => {
        impl<J, $($ty: PivotValue),+> PivotColumns<J> for ($(Column<J, $ty>,)+) {
            fn __pivot(self) -> Vec<PivotDef> {
                let ($($name,)+) = self;
                vec![$(pivot_def($name)),+]
            }
        }
    };
}

pivot_tuples!(a: A);
pivot_tuples!(a: A, b: B);
pivot_tuples!(a: A, b: B, c: C);
pivot_tuples!(a: A, b: B, c: C, d: D);
pivot_tuples!(a: A, b: B, c: C, d: D, e: E);
pivot_tuples!(a: A, b: B, c: C, d: D, e: E, f: F);

/// What a relation field asks of the readers the later steps add: recorded at declaration,
/// honoured once those readers exist (until then the field isn't sortable, searchable or
/// filterable).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Intent {
    pub(crate) sortable: bool,
    pub(crate) searchable: bool,
    pub(crate) filterable: bool,
}

/// One relation field as a resource file declares it, before boot resolves it.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct Declared {
    /// The field's name.
    pub(crate) field: &'static str,
    /// The source model.
    pub(crate) source: ModelRef,
    /// `.target("slug")`: the target resource, when the target model has several.
    pub(crate) target: Option<String>,
    pub(crate) intent: Intent,
    pub(crate) kind: DeclaredKind,
}

/// What a declaration reads.
#[derive(Clone, Debug)]
pub(crate) enum DeclaredKind {
    /// `f.via(name, path, column)`.
    Via { path: Vec<ColumnRef>, column: ColumnRef },
    /// `f.count(name, source)`.
    Count {
        source: SourceRef,
        filter: Option<Result<FilterExpr, String>>,
        /// `.filter_with(..)`.
        per_actor: Option<DeclaredPerActor>,
    },
    /// `f.sum(name, source, column)`.
    Sum {
        source: SourceRef,
        column: ColumnRef,
        /// The sum's type, from the column's Rust type (boxed: `FieldType` is large).
        kind: Box<FieldType>,
        filter: Option<Result<FilterExpr, String>>,
        /// `.filter_with(..)`.
        per_actor: Option<DeclaredPerActor>,
    },
    /// `f.many(relation)`.
    Many(DeclaredMany),
}

/// What a per-actor aggregate filter's closure returns: `None` (the field is unavailable to the
/// actor), or the clause's expression (`Ok(None)` for `Clause::all()`, `Err` for a clause that
/// failed to build).
pub(crate) type PerActorBuild =
    Arc<dyn Fn(&crate::context::AdminContext) -> Option<Result<Option<FilterExpr>, String>> + Send + Sync>;

/// An `f.count` / `f.sum` filter built per actor by `.filter_with(reads, shape, build)`,
/// as declared.
#[derive(Clone)]
pub(crate) struct DeclaredPerActor {
    /// The target columns the clause reads.
    pub(crate) reads: Vec<&'static str>,
    /// The reference shape: `Ok(None)` for `Clause::all()`.
    pub(crate) shape: Result<Option<FilterExpr>, String>,
    pub(crate) build: PerActorBuild,
}

impl fmt::Debug for DeclaredPerActor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeclaredPerActor")
            .field("reads", &self.reads)
            .field("shape", &self.shape)
            .finish_non_exhaustive()
    }
}

/// An `f.many` declaration.
#[derive(Clone, Debug)]
pub(crate) struct DeclaredMany {
    pub(crate) relation: ManyRef,
    /// Not `.read_only()`: the one writable side of its pivot.
    pub(crate) writable: bool,
    /// `.human_only()`: agents and services neither read nor write it.
    pub(crate) human_only: bool,
    /// `.hide_on_create()`: not on the create form (once relation writes exist).
    pub(crate) hide_on_create: bool,
    pub(crate) mode: ManyMode,
    pub(crate) max_items: u32,
    pub(crate) pivot: Vec<PivotDef>,
    /// `.approval(..)` / `.no_approval()`, or the default.
    pub(crate) approval: approval::RuleChoice,
    /// `.columns(..)`, the related model's columns the tab shows (empty: its list's).
    pub(crate) columns: Vec<&'static str>,
}

impl DeclaredMany {
    /// The default `max_items`.
    pub(crate) const MAX_ITEMS: u32 = 50;
}

/// The boot check of every relation declaration (sync: no database). The registry was resolved
/// when the runtime was built; this reports why it couldn't be: every declaration error (an
/// unresolvable hop, a store or connection relations can't cross, a filtered or polymorphic pivot,
/// a bad name, or a writable relation that can't be written); then that each declared plan's
/// aliases and table names are distinct, and
/// each `filter_with` view that builds a relation predicate.
pub(crate) fn check(rt: &crate::PanelRuntime) -> Vec<String> {
    let mut problems = Vec::new();
    match rt.relations_resolved() {
        Err(errors) => problems.extend(errors.iter().cloned()),
        // Every declared plan's aliases and table names are pairwise distinct.
        Ok(registry) => {
            for decl in registry.iter().chain(registry.predicates()) {
                if let Err(error) = sql::check_decl(decl) {
                    problems.push(error);
                }
            }
        }
    }
    // It reads only the views, so it runs whether or not the declarations resolved.
    check_filter_with(rt, &mut problems);
    problems
}

/// How deep relation predicates nest: a `has` inside another's inner clause, no deeper.
pub(crate) const MAX_PREDICATE_DEPTH: usize = 2;

/// The sample build of every `filter_with` view: built for a human admin, an agent admin and a
/// human with no roles, a view that returns a relation predicate is a boot error, once per view (a
/// branch the samples don't reach is refused at run time).
fn check_filter_with(rt: &crate::PanelRuntime, problems: &mut Vec<String>) {
    use crate::context::{Actor, ActorKind, Surface};

    let admin_roles: Vec<String> = rt.admin_roles().to_vec();
    let samples = [
        (ActorKind::Human, admin_roles.clone()),
        (ActorKind::Agent, admin_roles),
        (ActorKind::Human, Vec::new()),
    ];
    for res in rt.resources() {
        for def in res.views() {
            let crate::filters::ViewClause::Dynamic { build, .. } = &def.clause else {
                continue;
            };
            for (kind, roles) in &samples {
                let ctx = rt.context(
                    Actor {
                        id: "backroom:boot".to_owned(),
                        kind: *kind,
                        roles: roles.clone(),
                        token_id: None,
                        on_behalf_of: None,
                        access_mode: crate::AccessMode::Full,
                        claims: Default::default(),
                    },
                    Surface::Api,
                    "boot",
                );
                if let Some(Ok(expr)) = build(&ctx)
                    && expr.has_related()
                {
                    problems.push(format!(
                        "resource `{}`: view `{}`: `filter_with` built a relation predicate; relation predicates go \
                         in a static `View::filter` or a `Filter::toggle`",
                        res.slug(),
                        def.name
                    ));
                    break;
                }
            }
        }
    }
}
