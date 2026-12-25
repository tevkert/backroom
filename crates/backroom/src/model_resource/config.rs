//! The resource file's builders: `Options` and `Fields` over typed columns.

use std::marker::PhantomData;

use laravel::model::Column;
use serde_json::Value;

use crate::action::Actions;
use crate::policy::{ColumnArg, Policy};
use crate::schema::{FieldDef, FieldRule, FieldType, Rule, WriteOp};

/// One or more columns of `M`: a `Column<M, T>` or a tuple of them (up to 24, of any value types).
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't one or more columns of `{M}`",
    label = "expected `{M}::column` or a tuple of `{M}`'s columns",
    note = "pass one column (`Article::title`) or a tuple of columns of the same model (`(Article::title, Article::body)`, up to 24); a one-column tuple needs its comma: `(Article::title,)`",
    note = "columns are the model's typed constants, not strings, and every one must belong to the model this builder is for"
)]
pub trait IntoColumns<M> {
    /// The column names.
    fn column_names(self) -> Vec<&'static str>;
}

impl<M, T> IntoColumns<M> for Column<M, T> {
    fn column_names(self) -> Vec<&'static str> {
        vec![self.name()]
    }
}

macro_rules! column_tuples {
    ($($name:ident: $ty:ident),+) => {
        impl<M, $($ty),+> IntoColumns<M> for ($(Column<M, $ty>,)+) {
            fn column_names(self) -> Vec<&'static str> {
                let ($($name,)+) = self;
                vec![$($name.name()),+]
            }
        }
    };
}

column_tuples!(a: A);
column_tuples!(a: A, b: B);
column_tuples!(a: A, b: B, c: C);
column_tuples!(a: A, b: B, c: C, d: D);
column_tuples!(a: A, b: B, c: C, d: D, e: E);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X, w: Y);
column_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X, w: Y, x: Z);

/// Resource-level options of a resource file.
pub struct Options<M> {
    pub(crate) slug: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) plural_label: Option<String>,
    pub(crate) icon: Option<String>,
    pub(crate) title: Option<&'static str>,
    pub(crate) search: Option<Vec<&'static str>>,
    pub(crate) default_sort: Option<crate::resource::Sort>,
    /// `.then_sort(..)`: the default sort's tie-breakers, in call order.
    pub(crate) then_sort: Vec<crate::resource::Sort>,
    /// A `.then_sort(..)` called before `.default_sort(..)` (a boot error).
    pub(crate) then_sort_early: bool,
    pub(crate) per_page: Option<Vec<u64>>,
    pub(crate) group: Option<String>,
    pub(crate) nav_order: i32,
    pub(crate) navigation: Option<bool>,
    pub(crate) subtitle: Option<&'static str>,
    pub(crate) global_search: Option<bool>,
    pub(crate) preview_changes: bool,
    pub(crate) related: Vec<PendingRelated>,
    pub(crate) sortable: Option<Vec<&'static str>>,
    pub(crate) large_table: bool,
    pub(crate) totals: Option<crate::resource::Totals>,
    pub(crate) agent_export_limit: Option<Option<u64>>,
    pub(crate) default_filters: Option<Result<crate::security::FilterExpr, String>>,
    pub(crate) badge: Option<crate::widget::Tone>,
    pub(crate) soft_deletes: Option<&'static str>,
    pub(crate) hard_deletes: bool,
    pub(crate) duplicate: Option<Vec<&'static str>>,
    // The record widgets, in declaration order.
    pub(crate) record_widgets: Vec<std::sync::Arc<dyn crate::record_widget::ErasedRecordWidget>>,
    // The record links, in declaration order.
    pub(crate) record_links: Vec<crate::link::RecordLink>,
    // The list widgets, in declaration order.
    pub(crate) list_widgets: Vec<crate::list_widget::ListWidget>,
    // The owner column.
    pub(crate) owned_by: Option<OwnedBy>,
    // `o.tenant(..)` / `o.global()`, each call in order.
    pub(crate) tenancy: Vec<crate::tenancy::ResourceTenancy>,
    // Explore: `o.aggregates(..)` and `o.aggregates_off()`.
    pub(crate) aggregates: Option<crate::explore::AggregatesDef>,
    pub(crate) aggregates_off: bool,
    pub(crate) import: Option<crate::import::ImportConfig>,
    /// The list's quick filters, when declared (`None`: inferred at boot).
    pub(crate) quick_filters: Option<Vec<&'static str>>,
    /// The row's inline buttons, in order.
    pub(crate) row_buttons: Vec<crate::row_buttons::RowSlot>,
    pub(crate) row_button_look: crate::row_buttons::RowButtonLook,
    /// `o.reorderable(..)`, each call in order (boot refuses more than one).
    pub(crate) reorder: Vec<crate::reorder::Reorder>,
    /// The list's row tones and groupings.
    pub(crate) list_shape: crate::list_shape::ListShape,
    /// The custom bodies of the list, record page and forms (`o.screens(..)`).
    pub(crate) screens: crate::screens::ScreenDecl,
    /// The declared transitions (`o.transitions(..)`), one per column.
    pub(crate) transitions: Vec<crate::transitions::Transition>,
    _model: PhantomData<fn() -> M>,
}

/// Chained on [`Options::row_buttons`].
pub struct RowButtonsPatch<'a, M> {
    options: &'a mut Options<M>,
}

impl<'a, M> RowButtonsPatch<'a, M> {
    /// Each button shows its icon before its label: an action's `icon` (none when it names none),
    /// a link for a record link (an arrow out for one that leaves the panel), a pencil for `@edit`
    /// and an eye for `@view`.
    pub fn with_icons(self) -> Self {
        self.options.row_button_look = crate::row_buttons::RowButtonLook::IconAndText;
        self
    }

    /// Each button shows its icon alone, with its label as the tooltip and the accessible name.
    /// An item without an icon keeps its label.
    pub fn icons_only(self) -> Self {
        self.options.row_button_look = crate::row_buttons::RowButtonLook::Icon;
        self
    }

    /// The options themselves, for a helper that returns them: a chain through `Deref` borrows
    /// this builder, which ends with the statement.
    pub fn into_options(self) -> &'a mut Options<M> {
        self.options
    }
}

/// Further options chain on, as `o.row_buttons(["publish", "@edit"]).icons_only().default_sort(..)`.
impl<M> std::ops::Deref for RowButtonsPatch<'_, M> {
    type Target = Options<M>;

    fn deref(&self) -> &Options<M> {
        self.options
    }
}

impl<M> std::ops::DerefMut for RowButtonsPatch<'_, M> {
    fn deref_mut(&mut self) -> &mut Options<M> {
        self.options
    }
}

/// Chained on [`Options::reorderable`].
pub struct ReorderPatch<'a, M> {
    options: &'a mut Options<M>,
}

impl<M> ReorderPatch<'_, M> {
    /// Orders rows separately per value of `column` (a book's chapters, a tenant's brands): a move
    /// stays inside its row's partition. Unrelated to the `within` filter operator and to
    /// `unique_within`.
    pub fn within<T>(self, column: Column<M, T>) -> Self {
        if let Some(reorder) = self.options.reorder.last_mut() {
            reorder.within = Some(column.name().to_owned());
        }
        self
    }
}

/// Further options chain on, as `o.reorderable(Chapter::position).default_sort(..)`.
impl<M> std::ops::Deref for ReorderPatch<'_, M> {
    type Target = Options<M>;

    fn deref(&self) -> &Options<M> {
        self.options
    }
}

impl<M> std::ops::DerefMut for ReorderPatch<'_, M> {
    fn deref_mut(&mut self) -> &mut Options<M> {
        self.options
    }
}

/// `o.owned_by(column)`, erased.
#[derive(Clone, Copy)]
pub(crate) struct OwnedBy {
    pub(crate) column: &'static str,
    pub(crate) has_key: fn(&crate::context::Actor) -> bool,
    pub(crate) value: fn(&crate::context::Actor) -> Value,
}

/// A related list named by a child column, resolved to the child's resource at boot.
#[derive(Clone, Debug)]
pub(crate) struct PendingRelated {
    pub(crate) model: std::any::TypeId,
    pub(crate) model_name: &'static str,
    pub(crate) field: &'static str,
    /// A latest panel's order column, with the model it was named on.
    pub(crate) latest: Option<PendingColumns>,
    /// The declared columns, with the model they were named on.
    pub(crate) columns: Option<PendingColumns>,
    /// The declared label.
    pub(crate) label: Option<String>,
    /// The declared `.name(..)`.
    pub(crate) name: Option<String>,
    /// `.filter(..)`'s clause, with the model it was built on.
    pub(crate) filter: Option<PendingFilter>,
    /// A morph tab's id, discriminator column and value (`field` is its id column).
    pub(crate) morph: Option<(String, &'static str, String)>,
    /// A through tab's intermediate model and its column to this resource (`field` is the
    /// child's column to the intermediate).
    pub(crate) through: Option<PendingThrough>,
}

/// A through tab's intermediate, as declared: the model, its belongs-to column to the parent, and
/// the relation predicate from the child's column to it (resolved at boot like a clause's).
#[derive(Clone, Debug)]
pub(crate) struct PendingThrough {
    pub(crate) model: std::any::TypeId,
    pub(crate) model_name: &'static str,
    pub(crate) through_fk: &'static str,
    pub(crate) decl: crate::relations::DeclId,
}

impl PendingThrough {
    fn of<I: laravel::model::Model, A, T: laravel::model::Model, B>(
        through_fk: Column<I, A>,
        target_fk: Column<T, B>,
    ) -> Self {
        Self {
            model: std::any::TypeId::of::<I>(),
            model_name: std::any::type_name::<I>(),
            through_fk: through_fk.name(),
            decl: crate::relations::DeclId::unbound(crate::relations::Predicate {
                source: crate::relations::ModelRef::of::<T>(),
                kind: crate::relations::PredicateKind::BelongsTo {
                    fk: crate::relations::ColumnRef::of(target_fk),
                    target: crate::relations::ModelRef::of::<I>(),
                },
            }),
        }
    }
}

impl PendingRelated {
    fn new<C: 'static>(field: &'static str) -> Self {
        Self {
            model: std::any::TypeId::of::<C>(),
            model_name: std::any::type_name::<C>(),
            field,
            latest: None,
            columns: None,
            label: None,
            name: None,
            filter: None,
            morph: None,
            through: None,
        }
    }

    fn filter<C: 'static>(&mut self, clause: crate::Clause<C>) {
        self.filter = Some(PendingFilter {
            model: std::any::TypeId::of::<C>(),
            model_name: std::any::type_name::<C>(),
            expr: clause.on_other_rows("a related list's filter").into_expr(),
        });
    }
}

/// A related list's static clause, with its model; boot checks the model is the child's.
#[derive(Clone, Debug)]
pub(crate) struct PendingFilter {
    pub(crate) model: std::any::TypeId,
    pub(crate) model_name: &'static str,
    pub(crate) expr: Result<crate::security::FilterExpr, String>,
}

/// Columns a [`RelatedPatch`] named, with their model; boot checks the model is the child's.
#[derive(Clone, Debug)]
pub(crate) struct PendingColumns {
    pub(crate) model: std::any::TypeId,
    pub(crate) model_name: &'static str,
    pub(crate) names: Vec<&'static str>,
}

impl PendingColumns {
    fn of<X: 'static>(names: Vec<&'static str>) -> Self {
        Self {
            model: std::any::TypeId::of::<X>(),
            model_name: std::any::type_name::<X>(),
            names,
        }
    }
}

/// One related list of a record page, as [`Options::related`] declared it: a has-many
/// tab, or with [`latest`](Self::latest) a latest-child panel. It dereferences to [`Options`], so
/// `o.related(..).related(..)` and other option chains still compile.
pub struct RelatedPatch<'a, M> {
    options: &'a mut Options<M>,
    index: usize,
}

impl<M> RelatedPatch<'_, M> {
    fn pending(&mut self) -> Option<&mut PendingRelated> {
        self.options.related.get_mut(self.index)
    }

    /// Makes this a latest-child panel instead of a tab: the child with the greatest `column`
    /// among the record's children, exactly the child list `filter[<fk>][eq]=<key>&sort=-<column>&per_page=1`.
    /// Shown only to viewers who may filter the child by the foreign key and sort it by `column`.
    /// `column` must be a column of the child's model.
    pub fn latest<C: 'static, T>(&mut self, column: Column<C, T>) -> &mut Self {
        if let Some(pending) = self.pending() {
            pending.latest = Some(PendingColumns::of::<C>(vec![column.name()]));
        }
        self
    }

    /// The child's columns the tab or panel shows, at most 6 (by default the child's list columns).
    pub fn columns<C: 'static>(&mut self, columns: impl IntoColumns<C>) -> &mut Self {
        let names = columns.column_names();
        if let Some(pending) = self.pending() {
            pending.columns = Some(PendingColumns::of::<C>(names));
        }
        self
    }

    /// The tab's or panel's label (by default the child's plural label for a tab, "Latest
    /// `<child>`" for a panel).
    pub fn label(&mut self, label: impl Into<String>) -> &mut Self {
        let label = label.into();
        if let Some(pending) = self.pending() {
            pending.label = Some(label);
        }
        self
    }

    /// The tab's id (`GET /resources/{slug}/records/{id}/tabs/{name}`), so two lists of one
    /// child (a filtered one beside the plain one) can be told apart. Unique among the resource's
    /// related lists.
    pub fn name(&mut self, name: impl Into<String>) -> &mut Self {
        let name = name.into();
        if let Some(pending) = self.pending() {
            pending.name = Some(name);
        }
        self
    }

    /// Narrows the list with a static clause on the child, such as
    /// `.filter(field(Refund::status).eq("open"))`. The list then reads through the tab route.
    /// Its columns must be readable for the list to show; a relation predicate needs the viewer's
    /// plan; an `Sql` part is a boot error.
    pub fn filter<C: 'static>(&mut self, clause: impl Into<crate::Clause<C>>) -> &mut Self {
        let clause = clause.into();
        if let Some(pending) = self.pending() {
            pending.filter(clause);
        }
        self
    }
}

/// A related list declared from `fields()` (`f.related(..)`): [`RelatedPatch`]'s
/// settings, without its `Deref` to `Options` (options belong in `options()`).
pub struct RelatedTabPatch<'a> {
    pending: &'a mut PendingRelated,
}

impl RelatedTabPatch<'_> {
    /// As [`RelatedPatch::latest`].
    pub fn latest<C: 'static, T>(&mut self, column: Column<C, T>) -> &mut Self {
        self.pending.latest = Some(PendingColumns::of::<C>(vec![column.name()]));
        self
    }

    /// As [`RelatedPatch::columns`].
    pub fn columns<C: 'static>(&mut self, columns: impl IntoColumns<C>) -> &mut Self {
        self.pending.columns = Some(PendingColumns::of::<C>(columns.column_names()));
        self
    }

    /// As [`RelatedPatch::label`].
    pub fn label(&mut self, label: impl Into<String>) -> &mut Self {
        self.pending.label = Some(label.into());
        self
    }

    /// As [`RelatedPatch::name`].
    pub fn name(&mut self, name: impl Into<String>) -> &mut Self {
        self.pending.name = Some(name.into());
        self
    }

    /// As [`RelatedPatch::filter`].
    pub fn filter<C: 'static>(&mut self, clause: impl Into<crate::Clause<C>>) -> &mut Self {
        self.pending.filter(clause.into());
        self
    }
}

impl<M> std::ops::Deref for RelatedPatch<'_, M> {
    type Target = Options<M>;

    fn deref(&self) -> &Options<M> {
        self.options
    }
}

impl<M> std::ops::DerefMut for RelatedPatch<'_, M> {
    fn deref_mut(&mut self) -> &mut Options<M> {
        self.options
    }
}

impl<M> Default for Options<M> {
    fn default() -> Self {
        Self {
            soft_deletes: None,
            hard_deletes: false,
            duplicate: None,
            slug: None,
            label: None,
            plural_label: None,
            icon: None,
            title: None,
            search: None,
            default_sort: None,
            then_sort: Vec::new(),
            then_sort_early: false,
            per_page: None,
            group: None,
            nav_order: 0,
            navigation: None,
            subtitle: None,
            global_search: None,
            preview_changes: true,
            related: Vec::new(),
            sortable: None,
            large_table: false,
            totals: None,
            agent_export_limit: None,
            default_filters: None,
            badge: None,
            record_widgets: Vec::new(),
            record_links: Vec::new(),
            list_widgets: Vec::new(),
            owned_by: None,
            tenancy: Vec::new(),
            aggregates: None,
            aggregates_off: false,
            import: None,
            quick_filters: None,
            row_buttons: Vec::new(),
            row_button_look: crate::row_buttons::RowButtonLook::Text,
            reorder: Vec::new(),
            list_shape: crate::list_shape::ListShape::default(),
            screens: crate::screens::ScreenDecl::default(),
            transitions: Vec::new(),
            _model: PhantomData,
        }
    }
}

impl<M> Options<M> {
    /// Declares imports: an `Import…` action that checks a CSV or JSONL file (`@import_check`),
    /// and a commit (`@import`) that writes its rows through the same kernel as a single create
    /// or update. See [`ImportConfig`](crate::import::ImportConfig) for the options and defaults.
    pub fn import<R>(&mut self, configure: impl FnOnce(&mut crate::import::ImportConfig) -> R) -> &mut Self {
        let mut config = self.import.take().unwrap_or_default();
        configure(&mut config);
        self.import = Some(config);
        self
    }

    /// Sets `column` on create to the creator's user key (a server value nobody
    /// writes), and refuses a create by an actor without a user key that decodes exactly as the
    /// column's type (`403`). An agent acting for a person has that person's; one acting for
    /// nobody has none. Pair it with a policy rule
    /// that scopes owners, such as `.owner(..)`.
    pub fn owned_by<K: serde::de::DeserializeOwned + serde::Serialize + 'static>(
        &mut self,
        column: Column<M, K>,
    ) -> &mut Self {
        self.owned_by = Some(OwnedBy {
            column: column.name(),
            has_key: crate::policy::has_owner_key::<K>,
            value: crate::policy::owner_value::<K>,
        });
        self
    }

    /// Under panel tenancy, rows belong to the tenant in `column`. The kernel stamps it
    /// on create from the creator's tenant claim, nobody writes it, and every decision of a bound
    /// actor is intersected with `column = tenant`. The column is an integer or UUID column.
    pub fn tenant<K>(&mut self, column: Column<M, K>) -> &mut Self {
        self.tenancy
            .push(crate::tenancy::ResourceTenancy::Column(column.name()));
        self
    }

    /// Under panel tenancy, this resource is reference data every tenant reads; only
    /// exempt actors write it.
    pub fn global(&mut self) -> &mut Self {
        self.tenancy.push(crate::tenancy::ResourceTenancy::Global);
        self
    }

    /// The URL and tool slug.
    pub fn slug(&mut self, slug: impl Into<String>) -> &mut Self {
        self.slug = Some(slug.into());
        self
    }

    /// The singular label.
    pub fn label(&mut self, label: impl Into<String>) -> &mut Self {
        self.label = Some(label.into());
        self
    }

    /// The plural label.
    pub fn plural_label(&mut self, label: impl Into<String>) -> &mut Self {
        self.plural_label = Some(label.into());
        self
    }

    /// The navigation icon (see [`Resource::icon`](crate::Resource::icon)).
    pub fn icon(&mut self, icon: impl Into<String>) -> &mut Self {
        self.icon = Some(icon.into());
        self
    }

    /// The field used as a record's title.
    pub fn title<T>(&mut self, column: Column<M, T>) -> &mut Self {
        self.title = Some(column.name());
        self
    }

    /// The searchable fields, exactly (replacing the inferred ones).
    pub fn search(&mut self, columns: impl IntoColumns<M>) -> &mut Self {
        self.search = Some(columns.column_names());
        self
    }

    /// The sort a list uses when the request names none.
    pub fn default_sort<T>(&mut self, column: Column<M, T>, direction: crate::resource::Direction) -> &mut Self {
        self.default_sort = Some(crate::resource::Sort {
            field: column.name().to_owned(),
            descending: direction == crate::resource::Direction::Desc,
            by_key: false,
        });
        self
    }

    /// A tie-breaker for the default sort: rows the default sort leaves tied are ordered by
    /// `column` next, then by each later `.then_sort(..)`, then by the key. Call it after
    /// `.default_sort(..)`, as `o.default_sort(Slot::provider, Asc).then_sort(Slot::placement, Asc)`.
    ///
    /// The tie-breakers apply only while a list uses the default sort: a sort the person picks,
    /// or a view's, orders by its one column (and the key). A tie-breaker isn't made sortable
    /// for those (`large_table` keeps it unsortable), and a caller who can't read it gets the
    /// order without it. A list sorted this way pages by page number, never by cursor.
    pub fn then_sort<T>(&mut self, column: Column<M, T>, direction: crate::resource::Direction) -> &mut Self {
        self.then_sort_early |= self.default_sort.is_none();
        self.then_sort.push(crate::resource::Sort {
            field: column.name().to_owned(),
            descending: direction == crate::resource::Direction::Desc,
            by_key: false,
        });
        self
    }

    /// The per-page choices; the first is the default. Each is 1–100.
    pub fn per_page(&mut self, options: impl IntoIterator<Item = u64>) -> &mut Self {
        self.per_page = Some(options.into_iter().collect());
        self
    }

    /// The navigation group, such as `Content`.
    pub fn group(&mut self, group: impl Into<String>) -> &mut Self {
        self.group = Some(group.into());
        self
    }

    /// The resource's place inside its navigation group: items sort by ascending weight (default
    /// `0`), and equal weights keep their usual order (resources by slug, then nav links, then
    /// pages). Negative weights move an item up.
    pub fn nav_order(&mut self, order: i32) -> &mut Self {
        self.nav_order = order;
        self
    }

    /// Whether the sidebar lists the resource (⌘K always does).
    pub fn navigation(&mut self, shown: bool) -> &mut Self {
        self.navigation = Some(shown);
        self
    }

    /// The field shown under a record's title in global search.
    pub fn subtitle<T>(&mut self, column: Column<M, T>) -> &mut Self {
        self.subtitle = Some(column.name());
        self
    }

    /// Whether global search covers the resource.
    pub fn global_search(&mut self, searchable: bool) -> &mut Self {
        self.global_search = Some(searchable);
        self
    }

    /// Whether the create and edit forms offer "Preview changes" (shown by default). A preview
    /// runs the save's dry run, `before_save` included, on each click: hide it when the hook is
    /// slow or calls a service, or when a preview of the form would be noise. The dry-run routes
    /// stay open either way.
    pub fn preview_changes(&mut self, shown: bool) -> &mut Self {
        self.preview_changes = shown;
        self
    }

    /// Adds a has-many list to the record page: the child records whose `foreign_key` points at
    /// the record, such as `o.related(Article::author_id)` on users. `foreign_key` must be a
    /// relation field of the child's resource to this one; lists show in call order.
    ///
    /// The returned [`RelatedPatch`] sets the list's columns and label, or makes it a latest-child
    /// panel (`.latest(Order::placed_on)`); it dereferences to `Options` for further options.
    pub fn related<C: 'static, T>(&mut self, foreign_key: Column<C, T>) -> RelatedPatch<'_, M> {
        self.related.push(PendingRelated::new::<C>(foreign_key.name()));
        let index = self.related.len() - 1;
        RelatedPatch { options: self, index }
    }

    /// A polymorphic tab with the id `id`: the child rows whose `discriminator` equals
    /// `value` and whose `id_column` equals the record's key, such as
    /// `o.related_morph("notes", Note::subject_type, "order", Note::subject_id)`. Both columns are
    /// the child model's; an integer key against a text id column is bound as its decimal text,
    /// and a text key against an integer column is a boot error.
    pub fn related_morph<C: 'static, T>(
        &mut self,
        id: impl Into<String>,
        discriminator: Column<C, String>,
        value: impl Into<String>,
        id_column: Column<C, T>,
    ) -> RelatedPatch<'_, M> {
        let mut pending = PendingRelated::new::<C>(id_column.name());
        pending.morph = Some((id.into(), discriminator.name(), value.into()));
        self.related.push(pending);
        let index = self.related.len() - 1;
        RelatedPatch { options: self, index }
    }

    /// A read-only tab of `T` rows reached through `I`: those whose `target_fk` points at an `I`
    /// row whose `through_fk` points at this record, such as
    /// `o.related_through(Order::customer_id, Payment::order_id)` on customers. Both columns are
    /// belongs-to fields (`I`'s to this resource, `T`'s to `I`), and the viewer sees a row only
    /// when it may list both the intermediate row and the row itself.
    ///
    /// The returned [`RelatedPatch`] sets its columns, label, `.name(..)` and `.filter(..)` (on
    /// `T`); a through tab can't be a latest panel.
    pub fn related_through<I: laravel::model::Model, A, T: laravel::model::Model, B>(
        &mut self,
        through_fk: Column<I, A>,
        target_fk: Column<T, B>,
    ) -> RelatedPatch<'_, M> {
        let mut pending = PendingRelated::new::<T>(target_fk.name());
        pending.through = Some(PendingThrough::of(through_fk, target_fk));
        self.related.push(pending);
        let index = self.related.len() - 1;
        RelatedPatch { options: self, index }
    }

    /// The sortable fields, exactly (replacing the inferred ones). A field's own `.sortable(..)`
    /// still applies after it.
    pub fn sortable(&mut self, columns: impl IntoColumns<M>) -> &mut Self {
        self.sortable = Some(columns.column_names());
        self
    }

    /// Sets the resource up for a huge table: totals up to 10,000; sortable only by the key and
    /// the default sort; no inferred search or filters (except the key and relation keys); out of
    /// global search; the default sort falls back to the key. Explicit settings win, whatever the
    /// call order.
    pub fn large_table(&mut self) -> &mut Self {
        self.large_table = true;
        self
    }

    /// Explore on this resource: who may ask, over which fields, and its limits.
    /// `o.aggregates(|a| a.dimensions((Order::status, Order::created_at)))`. Database
    /// resources have Explore without this; `large_table()` resources need
    /// `.dimensions(..)`.
    pub fn aggregates(
        &mut self,
        configure: impl FnOnce(crate::explore::Aggregates<M>) -> crate::explore::Aggregates<M>,
    ) -> &mut Self {
        self.aggregates = Some(configure(crate::explore::Aggregates::new()).def);
        self
    }

    /// No Explore on this resource.
    pub fn aggregates_off(&mut self) -> &mut Self {
        self.aggregates_off = true;
        self
    }

    /// The erased Explore declaration of `aggregates(..)` and `aggregates_off()`.
    pub(crate) fn aggregates_def(
        aggregates: Option<crate::explore::AggregatesDef>,
        off: bool,
    ) -> crate::explore::AggregatesDef {
        match (aggregates, off) {
            (Some(def), off) => crate::explore::AggregatesDef {
                contradicted: off,
                ..def
            },
            (None, true) => crate::explore::AggregatesDef::off(),
            (None, false) => crate::explore::AggregatesDef::default(),
        }
    }

    /// How lists report totals (default `Totals::UpTo(100_000)`).
    pub fn totals(&mut self, totals: crate::resource::Totals) -> &mut Self {
        self.totals = Some(totals);
        self
    }

    /// The most rows an agent or service may export at once (default `Some(10_000)`); `None` lets
    /// them stream like people. A larger export is refused with `422` before anything is sent.
    pub fn agent_export_limit(&mut self, limit: Option<u64>) -> &mut Self {
        self.agent_export_limit = Some(limit);
        self
    }

    /// Filters the panel opens the list with (single-field comparisons, ANDed): published as the
    /// resource's `home` link, never applied by the API, MCP, or the CLI.
    pub fn default_filters(&mut self, clause: crate::policy::Clause<M>) -> &mut Self {
        self.default_filters = Some(clause.into_expr());
        self
    }

    /// A sidebar badge counting the whole resource in the viewer's scope.
    pub fn badge(&mut self, tone: crate::widget::Tone) -> &mut Self {
        self.badge = Some(tone);
        self
    }

    /// The filters the list keeps one click away beside its search, in this order: up to three
    /// filterable fields or named filters, such as `o.quick_filters(("low_stock", Order::status))`.
    /// `o.quick_filters(())` shows none (every filter stays in the filter menu). Without this call
    /// the list infers them: toggles, a short select, the status-like enum and the date the list
    /// sorts by. A viewer who can't filter by one doesn't get it, and nothing takes its place.
    pub fn quick_filters(&mut self, filters: impl IntoQuickFilters<M>) -> &mut Self {
        self.quick_filters = Some(filters.quick_filter_names());
        self
    }

    /// Up to three places each list row shows as a button beside its `⋯` menu, in this order. A
    /// place names a row action, a row record link, `@edit` or `@view`, or alternatives of which
    /// each row shows the first that applies, such as an action and its opposite:
    /// `o.row_buttons((["publish", "unpublish"], "@edit"))` (a list takes single items alike:
    /// `o.row_buttons(["publish", "@edit"])`). Each place keeps its width on every row; a row none
    /// of its items apply to leaves it empty, and a place no row of the page uses isn't shown.
    /// Narrow screens list them first in the menu instead. Chain `.with_icons()` or
    /// `.icons_only()` to show icons.
    pub fn row_buttons(&mut self, items: impl crate::row_buttons::IntoRowButtons) -> RowButtonsPatch<'_, M> {
        self.row_buttons = items.into_row_slots();
        RowButtonsPatch { options: self }
    }

    /// Makes the list reorderable by `column`: people drag rows into order, agents and the CLI
    /// move one row after or before another (`PATCH /resources/{slug}/reorder`). Positions are
    /// integers the kernel assigns, spaced apart so most moves write one row; a create that leaves
    /// the column out is appended. Rows read in `column` order, then by key.
    pub fn reorderable<T>(&mut self, column: Column<M, T>) -> ReorderPatch<'_, M> {
        self.reorder.push(crate::reorder::Reorder::new(column.name()));
        ReorderPatch { options: self }
    }

    /// Tints the list rows `clause` matches and labels them, such as
    /// `o.row_tone(Clause::lt_today(Task::due_on) & field(Task::done).eq(false), Tone::Warning, "Overdue")`.
    /// Rules are tried in call order, and a row takes the first one that matches. The clause runs
    /// on the page's rows, so it compares stored values (no text, no relation predicates), and a
    /// rule reading a column the viewer can't read doesn't apply for them.
    pub fn row_tone(
        &mut self,
        clause: crate::policy::Clause<M>,
        tone: crate::widget::Tone,
        label: impl Into<crate::i18n::Text>,
    ) -> &mut Self {
        self.list_shape
            .tones
            .push(crate::list_shape::RowToneRule::of(clause, tone, label.into()));
        self
    }

    /// The columns the list may be grouped by (`?group_by=`): enums, bools, belongs-to keys and
    /// dates (by day, week or month on the panel's clock), each filterable.
    pub fn group_by(&mut self, columns: impl IntoColumns<M>) -> &mut Self {
        self.list_shape.group_by = columns.column_names().into_iter().map(str::to_owned).collect();
        self
    }

    /// The grouping the panel opens the list with: `o.default_group_by(Order::status)` or
    /// `o.default_group_by((Order::placed_on, GroupUnit::Month))`. It goes into the resource's
    /// `home` link; the API, MCP and the CLI never apply it on their own.
    pub fn default_group_by(&mut self, choice: impl Into<GroupChoice<M>>) -> &mut Self {
        let choice = choice.into();
        self.list_shape.default_group_by = Some(match choice.unit {
            Some(unit) => format!("{}:{}", choice.column, unit.as_str()),
            None => choice.column.to_owned(),
        });
        self
    }

    /// Custom bodies for the resource's own pages, each mode on its own, at the same URLs: an
    /// extension element draws the list's rows (`s.index`), the record page's Details tab
    /// (`s.detail`), or some of the create or edit form's fields (`s.create`, `s.edit`, with the
    /// rest of the form below it). Backroom keeps the page around the body, its reads and writes,
    /// and a switch back to its own body; an actor who can't use a screen gets backroom's.
    ///
    /// ```ignore
    /// o.screens(|s| {
    ///     s.index("ops-board", (Order::number, Order::status)).optional("customer_email").label("Board");
    ///     s.detail("ops-review").label("Review");
    ///     s.create("ops-compose", (Order::product_id, Order::quantity)).label("Compose");
    /// });
    /// ```
    pub fn screens(&mut self, build: impl FnOnce(&mut crate::screens::Screens<M>)) -> &mut Self {
        let mut screens = crate::screens::Screens::new(std::mem::take(&mut self.screens));
        build(&mut screens);
        self.screens = screens.decl;
        self
    }
}

impl<M: laravel::model::Model> Options<M> {
    /// Binds actions to the edges of `column`'s states: each bound action moves the column
    /// itself, in one conditional update per record, before its body runs, and only on records
    /// in one of its sources. Its `can_run` and preview are derived from the edge (any of its own
    /// run after or on top), and a run that lost a race to another move answers `updated: 0`
    /// without running the body. The column must not be writable on update.
    ///
    /// ```ignore
    /// o.transitions(Order::status, |t| {
    ///     t.action(confirm).from([Status::Pending]).to(Status::Confirmed);
    ///     t.action(cancel).from([Status::Pending, Status::Confirmed]).to(Status::Cancelled);
    /// });
    /// o.transitions(Ticket::assignee_id, |t| {
    ///     t.action(claim).from_null().to_actor();
    ///     t.action(release).from_actor().to_null();
    /// });
    /// ```
    pub fn transitions<T>(
        &mut self,
        column: laravel::model::Column<M, T>,
        build: impl FnOnce(&mut crate::transitions::Transitions<M, T>),
    ) -> &mut Self
    where
        T: serde::Serialize
            + serde::de::DeserializeOwned
            + Clone
            + Send
            + Sync
            + 'static
            + Into<laravel::db::Value<'static>>,
    {
        self.transitions.push(crate::transitions::declare(column, build));
        self
    }
}

/// The argument of [`Options::default_group_by`]: a column, or a date column and its unit.
pub struct GroupChoice<M> {
    column: &'static str,
    unit: Option<crate::list_shape::GroupUnit>,
    _model: PhantomData<fn() -> M>,
}

impl<M, T> From<Column<M, T>> for GroupChoice<M> {
    fn from(column: Column<M, T>) -> Self {
        Self {
            column: column.name(),
            unit: None,
            _model: PhantomData,
        }
    }
}

impl<M, T> From<(Column<M, T>, crate::list_shape::GroupUnit)> for GroupChoice<M> {
    fn from((column, unit): (Column<M, T>, crate::list_shape::GroupUnit)) -> Self {
        Self {
            column: column.name(),
            unit: Some(unit),
            _model: PhantomData,
        }
    }
}

// Record widgets.
impl<M: 'static> Options<M> {
    /// Adds a record widget of this resource's model (`#[backroom::widget(record(..))]`) to the
    /// record's Details tab, after the ones before it. A widget of another model is a compile error.
    pub fn widget<W: crate::record_widget::RecordWidget<Model = M>>(&mut self, widget: W) -> &mut Self {
        self.record_widgets.push(crate::record_widget::erase(widget));
        self
    }

    /// Shows a dashboard widget above the resource's list, after the metric cards and
    /// the list widgets before it. It obeys the resource's `List` permission and its own roles,
    /// reads and `can_view`. `.sync_list()` on the result hands it the list's filters, view,
    /// search and trash mode (read through [`Scoped::within_list`](crate::widget::Scoped::within_list)).
    ///
    /// ```ignore
    /// o.list_widget(TopCustomers);                // unsynced
    /// o.list_widget(RevenueByStatus).sync_list(); // reads the list's rows
    /// ```
    pub fn list_widget<W: crate::widget::Widget>(&mut self, widget: W) -> crate::list_widget::ListPlacement<'_> {
        self.list_widgets.push(crate::list_widget::ListWidget::new(widget));
        let placed = self.list_widgets.last_mut().expect("just pushed");
        crate::list_widget::ListPlacement::new(placed)
    }

    /// Adds a record link: a labelled link built per record from `columns` of the state
    /// row, in the row menu and on the record page. The builder sees only the declared columns;
    /// `None` hides the link for that record, and a panic hides it too (logged).
    ///
    /// ```ignore
    /// fn options(o: &mut Options<Self>) {
    ///     o.link("View in shop", shop_page, (Product::sku,)).primary();
    ///     o.link("Supplier's products", supplier_products, (Product::supplier_id,)).detail_only();
    /// }
    /// ```
    pub fn link(
        &mut self,
        label: impl Into<String>,
        builder: fn(&crate::AdminContext, crate::Picked<'_, M>) -> Option<crate::Link>,
        columns: impl IntoColumns<M>,
    ) -> RecordLinkPatch<'_> {
        let columns = columns.column_names().into_iter().map(str::to_owned).collect();
        let build: crate::link::LinkFn = std::sync::Arc::new(move |ctx, row| builder(ctx, crate::Picked::new(row)));
        self.record_links
            .push(crate::link::RecordLink::new(label, columns, build));
        let last = self.record_links.len() - 1;
        RecordLinkPatch {
            link: &mut self.record_links[last],
        }
    }
}

/// A patch to one record link (`o.link(..)`); every method returns the patch for chaining.
#[derive(Debug)]
pub struct RecordLinkPatch<'a> {
    link: &'a mut crate::link::RecordLink,
}

impl RecordLinkPatch<'_> {
    /// The record header's button. It needs the record page (not `.row_only()`), and a resource
    /// has one primary slot, shared with its actions.
    pub fn primary(self) -> Self {
        self.link.primary = true;
        self
    }

    /// Only in the list's row menu.
    pub fn row_only(self) -> Self {
        self.link.detail = false;
        self
    }

    /// Only on the record page.
    pub fn detail_only(self) -> Self {
        self.link.row = false;
        self
    }

    /// The `@name` key, instead of the slugified label: 1 to 40 of `a-z`, `0-9` and `_`, unique on
    /// the resource.
    pub fn name(self, name: impl Into<String>) -> Self {
        self.link.name = name.into();
        self
    }
}

/// Where a field shows in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListState {
    Shown,
    Optional,
    Hidden,
}

/// One entry of [`Fields::list`]: a column of `M`, or a computed field's name.
pub trait IntoListColumns<M> {
    /// The names, in order.
    fn list_names(self) -> Vec<&'static str>;
}

/// A single list column: a `Column<M, T>` or a computed field's name.
pub trait ListColumn<M> {
    /// The name.
    fn list_name(self) -> &'static str;
}

impl<M, T> ListColumn<M> for Column<M, T> {
    fn list_name(self) -> &'static str {
        self.name()
    }
}

impl<M> ListColumn<M> for &'static str {
    fn list_name(self) -> &'static str {
        self
    }
}

impl<M, T> IntoListColumns<M> for Column<M, T> {
    fn list_names(self) -> Vec<&'static str> {
        vec![self.name()]
    }
}

impl<M> IntoListColumns<M> for &'static str {
    fn list_names(self) -> Vec<&'static str> {
        vec![self]
    }
}

/// The argument of [`Options::quick_filters`]: `()` for none, or one to three filterable columns
/// of `M` or named filters' names, alone or in a tuple.
#[diagnostic::on_unimplemented(
    message = "`quick_filters` takes `()` or one to three columns or filter names, not `{Self}`",
    label = "a list shows at most three quick filters"
)]
pub trait IntoQuickFilters<M> {
    /// The names, in order.
    fn quick_filter_names(self) -> Vec<&'static str>;
}

impl<M> IntoQuickFilters<M> for () {
    fn quick_filter_names(self) -> Vec<&'static str> {
        Vec::new()
    }
}

impl<M, T> IntoQuickFilters<M> for Column<M, T> {
    fn quick_filter_names(self) -> Vec<&'static str> {
        vec![self.name()]
    }
}

impl<M> IntoQuickFilters<M> for &'static str {
    fn quick_filter_names(self) -> Vec<&'static str> {
        vec![self]
    }
}

// Three at most: the tuples stop there, so a fourth doesn't compile.
impl<M, A: ListColumn<M>> IntoQuickFilters<M> for (A,) {
    fn quick_filter_names(self) -> Vec<&'static str> {
        vec![self.0.list_name()]
    }
}

impl<M, A: ListColumn<M>, B: ListColumn<M>> IntoQuickFilters<M> for (A, B) {
    fn quick_filter_names(self) -> Vec<&'static str> {
        vec![self.0.list_name(), self.1.list_name()]
    }
}

impl<M, A: ListColumn<M>, B: ListColumn<M>, C: ListColumn<M>> IntoQuickFilters<M> for (A, B, C) {
    fn quick_filter_names(self) -> Vec<&'static str> {
        vec![self.0.list_name(), self.1.list_name(), self.2.list_name()]
    }
}

macro_rules! list_tuples {
    ($($name:ident: $ty:ident),+) => {
        impl<M, $($ty: ListColumn<M>),+> IntoListColumns<M> for ($($ty,)+) {
            fn list_names(self) -> Vec<&'static str> {
                let ($($name,)+) = self;
                vec![$($name.list_name()),+]
            }
        }
    };
}

list_tuples!(a: A);
list_tuples!(a: A, b: B);
list_tuples!(a: A, b: B, c: C);
list_tuples!(a: A, b: B, c: C, d: D);
list_tuples!(a: A, b: B, c: C, d: D, e: E);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X, w: Y);
list_tuples!(a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H, i: I, j: J, k: K, l: L, m: N, n: O, o: P, p: Q, q: R, r: S, s: U, t: V, u: W, v: X, w: Y, x: Z);

/// The presentation builders, shared by the field, computed and relation patches.
/// `$p => $patch` names the closure argument and the `Patch` inside it.
macro_rules! presentation {
    (image_url, $p:ident => $patch:expr) => {
        /// Shows the value as an image when it's an `https://` URL or a same-origin path
        /// (`/…`), else as text. The value isn't changed on any surface.
        pub fn image_url(self) -> Self {
            self.with(|$p| $patch.display = Some(crate::schema::Display::ImageUrl))
        }
    };
    (numbers, $p:ident => $patch:expr) => {
        /// A byte count in IEC units (`1.2 MiB`).
        pub fn bytes(self) -> Self {
            self.with(|$p| $patch.display = Some(crate::schema::Display::Bytes))
        }

        /// A short number (`12.3k`).
        pub fn compact(self) -> Self {
            self.with(|$p| $patch.display = Some(crate::schema::Display::Compact))
        }

        /// A bar of `value / max` (clamped to 0–100 %) with the value beside it;
        /// `max` must be finite and above 0.
        pub fn progress(self, max: f64) -> Self {
            self.with(|$p| $patch.display = Some(crate::schema::Display::Progress { max }))
        }
    };
    (relative, $p:ident => $patch:expr) => {
        /// A date or time relative to now ("3 hours ago"), the exact value as the title.
        pub fn relative(self) -> Self {
            self.with(|$p| $patch.display = Some(crate::schema::Display::Relative))
        }
    };
    (text_hints, $p:ident => $patch:expr) => {
        /// A copy button beside the value.
        pub fn copyable(self) -> Self {
            self.with(|$p| $patch.hints.copyable = true)
        }

        /// Cuts the text to `n` characters (1 to 1000) with "…", the full value as the
        /// title.
        pub fn truncate(self, n: u16) -> Self {
            self.with(|$p| $patch.hints.truncate = Some(n))
        }

        /// What an empty value (`null` or `""`) shows in lists and on the record instead of
        /// "—", such as `"Unassigned"` (1 to 40 characters, trimmed; checked at boot). Display
        /// only: forms keep their [`placeholder`](crate::model_resource::FieldPatch::placeholder),
        /// and the value stays empty on every surface.
        pub fn empty_label(self, label: impl Into<String>) -> Self {
            let label = label.into().trim().to_owned();
            self.with(|$p| $patch.hints.empty_label = Some(label))
        }
    };
    (tooltip, $p:ident => $patch:expr) => {
        /// A short explanation of the column (1 to 200 characters, trimmed; checked at boot),
        /// offered beside its list header: a button that keyboard, touch and screen readers
        /// reach, which shows the text. Translated like a label (`backroom:lang:export`).
        /// Presentation only.
        pub fn tooltip(self, text: impl Into<String>) -> Self {
            let text = text.into().trim().to_owned();
            self.with(|$p| $patch.hints.tooltip = Some(text))
        }
    };
    (link_label, $p:ident => $patch:expr) => {
        /// The text a link or URL value shows instead of the URL.
        pub fn link_label(self, label: impl Into<String>) -> Self {
            let label = label.into();
            self.with(|$p| $patch.hints.link_label = Some(label))
        }
    };
    (code_lang, $p:ident => $patch:expr) => {
        /// Labels a `.code()` value with its language (`json`, `sql`, `rust`, … see
        /// [`CODE_LANGS`](crate::schema::CODE_LANGS)). There's no highlighting.
        pub fn code_lang(self, lang: impl Into<String>) -> Self {
            let lang = lang.into();
            self.with(|$p| $patch.hints.code_lang = Some(lang))
        }
    };
    (badge, $p:ident => $patch:expr) => {
        /// A badge with a tone per value (values without one show a neutral badge).
        pub fn badge<K: serde::Serialize>(self, tones: impl IntoIterator<Item = (K, crate::widget::Tone)>) -> Self {
            let tones = tones
                .into_iter()
                .map(|(value, tone)| (serde_json::to_value(value).unwrap_or_default(), tone))
                .collect();
            self.with(|$p| $patch.display = Some(crate::schema::Display::Badge { tones }))
        }
    };
    (link, $p:ident => $patch:expr) => {
        /// Links the value, as [`FieldPatch::link`](crate::model_resource::FieldPatch::link):
        /// `builder` reads the record's `columns`, and the link is sent only to viewers who can
        /// read the field and every column.
        pub fn link(
            self,
            builder: fn(&crate::AdminContext, crate::Picked<'_, M>) -> Option<crate::Link>,
            columns: impl crate::model_resource::IntoColumns<M>,
        ) -> Self
        where
            M: 'static,
        {
            let columns = columns.column_names();
            let build: crate::link::LinkFn = std::sync::Arc::new(move |ctx, row| builder(ctx, crate::Picked::new(row)));
            self.with(|$p| $patch.link = Some(crate::model_resource::config::PatchLink { columns, build }))
        }
    };
}
pub(crate) use presentation;

/// Changes to one inferred field. Unset settings keep their inferred values.
#[derive(Clone, Debug, Default)]
pub(crate) struct Patch {
    pub(crate) name: &'static str,
    /// Made by `f.human_only` alone, so it doesn't place or order the
    /// field; `f.field` moves it to its own call position.
    pub(crate) batch_only: bool,
    pub(crate) label: Option<String>,
    pub(crate) help: Option<String>,
    pub(crate) placeholder: Option<String>,
    pub(crate) list: Option<ListState>,
    pub(crate) hide_on_detail: Option<bool>,
    pub(crate) hide_on_create: Option<bool>,
    pub(crate) hide_on_update: Option<bool>,
    pub(crate) read_only: Option<bool>,
    /// `.writable()`: opens a field the inference made read-only (checked at boot).
    pub(crate) writable: bool,
    pub(crate) required: Option<bool>,
    pub(crate) nullable: Option<bool>,
    pub(crate) default: Option<Value>,
    pub(crate) text: bool,
    pub(crate) sortable: Option<bool>,
    pub(crate) nulls: Option<crate::schema::Nulls>,
    pub(crate) summary: Option<crate::list_shape::SummaryOp>,
    pub(crate) filterable: Option<bool>,
    pub(crate) searchable: Option<bool>,
    pub(crate) read_roles: Option<Vec<String>>,
    pub(crate) write_roles: Option<Vec<String>>,
    pub(crate) human_only: bool,
    pub(crate) redact: bool,
    pub(crate) rules: Vec<FieldRule>,
    pub(crate) panel: Option<String>,
    pub(crate) password: bool,
    pub(crate) display: Option<crate::schema::Display>,
    pub(crate) search_mode: Option<crate::schema::SearchMode>,
    pub(crate) sort_by: Option<Vec<&'static str>>,
    pub(crate) sort_path: Option<(&'static str, String)>,
    pub(crate) labels: Vec<(Value, String)>,
    /// `.choices(..)`, fixed integer values with their labels.
    pub(crate) choices: Option<Vec<(i64, String)>>,
    /// `.options_with(provider)`.
    pub(crate) options_with: Option<crate::provider::Provider>,
    pub(crate) dependent: Vec<crate::draft::Dependent>,
    pub(super) server: Option<crate::schema::ServerValue>,
    pub(super) value_fn: Option<super::writes::PatchValueFn>,
    pub(super) server_twice: bool,
    pub(super) link: Option<PatchLink>,
    /// `min_items` / `max_items` / `min_entries` / `max_entries`.
    pub(crate) caps: crate::fields::shape::Caps,
    /// `.raw_json()`: back to the raw JSON field.
    pub(crate) raw_json: bool,
    /// `visible_when`, or the clause's own error.
    pub(crate) visible_when: Option<Result<crate::security::FilterExpr, String>>,
    /// `clear_when_hidden`.
    pub(crate) clear_when_hidden: bool,
    /// `readonly_when`, or the clause's own error.
    pub(crate) readonly_when: Option<Result<crate::security::FilterExpr, String>>,
    /// `required_when`, or the clause's own error.
    pub(crate) required_when: Option<Result<crate::security::FilterExpr, String>>,
    /// `.markdown()`, kept apart from `display` so a second display is a boot error.
    pub(crate) markdown: bool,
    /// `.toggle()`.
    pub(crate) toggle: bool,
    /// `.editable_on_index()`.
    pub(crate) editable_on_index: bool,
    /// `span(n)` / `span_full()`.
    pub(crate) span: Option<crate::fields::layout::FieldSpan>,
    /// The tab's name it was declared in.
    pub(crate) tab: Option<String>,
    /// Where it was first declared inside a tab, panel or group: `(tab, panel or group, is a group)`.
    pub(crate) placed: Option<(Option<String>, Option<String>, bool)>,
    /// A later declaration inside another tab or panel (the `display_twice` check).
    pub(crate) placed_twice: Option<String>,
    // The file field this patch makes (`.file(..)` / `.image()` and their settings).
    pub(crate) file: Option<crate::files::FileDef>,
    /// `.store_original_name(..)`: the column that holds the file's name.
    pub(crate) store_name: Option<&'static str>,
    /// `.store_size(..)`: the column that holds the file's size.
    pub(crate) store_size: Option<&'static str>,
    pub(crate) hints: crate::schema::CellHints,
    /// `.read_only_on_update()`.
    pub(crate) read_only_on_update: bool,
    /// `.relatable_scope(..)` / `.scoped_by(..)`.
    pub(crate) relatable: Option<crate::schema::Relatable>,
    /// `.create_inline()`.
    pub(crate) create_inline: bool,
    /// `.element(tag)`.
    pub(crate) element: Option<String>,
    /// `.display_element(..)`.
    pub(crate) display_element: Option<crate::schema::DisplayElement>,
    /// The actor-key decoder for the column's type.
    pub(super) actor_key: Option<crate::policy::ActorKeyFn>,
}

/// A field link as a patch carries it: the declared columns and the erased builder.
#[derive(Clone)]
pub(crate) struct PatchLink {
    pub(crate) columns: Vec<&'static str>,
    pub(crate) build: crate::link::LinkFn,
}

impl std::fmt::Debug for PatchLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PatchLink")
            .field("columns", &self.columns)
            .finish_non_exhaustive()
    }
}

impl Patch {
    pub(crate) fn apply(&self, field: &mut FieldDef) {
        fn set<T: Clone>(target: &mut T, value: Option<&T>) {
            if let Some(value) = value {
                *target = value.clone();
            }
        }
        set(&mut field.label, self.label.as_ref());
        if self.help.is_some() {
            field.help.clone_from(&self.help);
        }
        if self.placeholder.is_some() {
            field.placeholder.clone_from(&self.placeholder);
        }
        if let Some(state) = self.list {
            field.show_in_list = state == ListState::Shown;
            field.list_optional = state == ListState::Optional;
        }
        if let Some(mode) = self.search_mode {
            field.search_mode = mode;
        }
        if let Some(columns) = &self.sort_by {
            field.sort_order = columns.iter().map(|column| (*column).to_owned()).collect();
            field.sort_reads.clone_from(&field.sort_order);
        }
        if let Some((column, path)) = &self.sort_path {
            field.sort_order = vec![format!("{column}->{path}")];
            field.sort_reads = vec![(*column).to_owned()];
        }
        set(&mut field.hide_on_detail, self.hide_on_detail.as_ref());
        set(&mut field.hide_on_create, self.hide_on_create.as_ref());
        set(&mut field.hide_on_update, self.hide_on_update.as_ref());
        set(&mut field.read_only, self.read_only.as_ref());
        if self.writable {
            field.read_only = false;
            field.opened = true;
        }
        set(&mut field.required, self.required.as_ref());
        set(&mut field.nullable, self.nullable.as_ref());
        if self.default.is_some() {
            field.default.clone_from(&self.default);
        }
        if self.text && field.kind == FieldType::String {
            field.kind = FieldType::Text;
        }
        set(&mut field.sortable, self.sortable.as_ref());
        if self.summary.is_some() {
            field.summary = self.summary;
        }
        if self.nulls.is_some() {
            field.nulls = self.nulls;
        }
        set(&mut field.filterable, self.filterable.as_ref());
        set(&mut field.searchable, self.searchable.as_ref());
        set(&mut field.read_roles, self.read_roles.as_ref());
        set(&mut field.write_roles, self.write_roles.as_ref());
        field.human_only |= self.human_only;
        field.redact_in_audit |= self.redact;
        // A redacted column's order would leak it: `.redact()` takes back an inferred sort (an
        // explicit `.sortable(true)` is a boot error instead).
        if self.redact && self.sortable.is_none() {
            field.sortable = false;
        }
        field.rules.extend(self.rules.iter().cloned());
        if self.panel.is_some() {
            field.panel.clone_from(&self.panel);
        }
        if self.display.is_some() {
            field.display.clone_from(&self.display);
        }
        if self.server.is_some() {
            field.server.clone_from(&self.server);
        }
        if !self.hints.is_empty() {
            field.hints.clone_from(&self.hints);
        }
        field.read_only_on_update |= self.read_only_on_update;
        if self.relatable.is_some() {
            field.relatable.clone_from(&self.relatable);
        }
        field.create_inline |= self.create_inline;
        if self.element.is_some() {
            field.element.clone_from(&self.element);
        }
        if self.display_element.is_some() {
            field.display_element.clone_from(&self.display_element);
        }
    }
}

/// The resource file's field list: patches over the inferred fields, in the order they're named.
pub struct Fields<M> {
    pub(crate) patches: Vec<Patch>,
    pub(crate) list: Option<Vec<&'static str>>,
    /// The default export columns `f.export` names.
    pub(crate) export: Option<Vec<&'static str>>,
    pub(crate) computed: Vec<super::computed::PendingComputed>,
    pub(crate) displays: Vec<crate::draft::Display>,
    pub(crate) removed: Vec<&'static str>,
    pub(crate) only: Option<Vec<&'static str>>,
    /// Relation fields (`via`, `count`, `sum`, `many`), in call order.
    pub(crate) relations: Vec<PendingRelation>,
    /// `f.related(..)` lists, merged after `o.related(..)`'s.
    pub(crate) related: Vec<PendingRelated>,
    /// `f.inline_related(..)` fields, in call order.
    pub(crate) inline: Vec<PendingInline>,
    /// The columns `f.human_only` named, checked at boot.
    pub(crate) human_only_batch: Vec<&'static str>,
    /// The panel or group being declared (`f.panel`, `f.group`).
    pub(super) panel: Option<String>,
    /// Whether `panel` is a group.
    pub(super) in_group: bool,
    /// The row's stack being declared (`row.stack`): the row's number, the stack and its weight.
    pub(super) row: Option<(usize, u8, u8)>,
    /// The tab being declared (`f.tab`).
    pub(super) tab: Option<String>,
    /// The tabs and panels declared, and nesting mistakes.
    pub(crate) layout: crate::fields::layout::LayoutDecl,
    _model: PhantomData<fn() -> M>,
}

impl<M> Default for Fields<M> {
    fn default() -> Self {
        Self {
            patches: Vec::new(),
            list: None,
            export: None,
            computed: Vec::new(),
            displays: Vec::new(),
            removed: Vec::new(),
            only: None,
            relations: Vec::new(),
            related: Vec::new(),
            inline: Vec::new(),
            human_only_batch: Vec::new(),
            panel: None,
            in_group: false,
            row: None,
            tab: None,
            layout: crate::fields::layout::LayoutDecl::default(),
            _model: PhantomData,
        }
    }
}

impl<M> Fields<M> {
    /// Patches the field for `column`. Fields named here come first, in call order.
    pub fn field<T>(&mut self, column: Column<M, T>) -> FieldPatch<'_, M, T> {
        let name = column.name();
        let index = match self.patches.iter().position(|patch| patch.name == name) {
            // A patch only the batch flags made takes this call's position.
            Some(index) if self.patches[index].batch_only => {
                let mut patch = self.patches.remove(index);
                patch.batch_only = false;
                self.patches.push(patch);
                self.patches.len() - 1
            }
            Some(index) => index,
            None => {
                self.patches.push(Patch {
                    name,
                    ..Patch::default()
                });
                self.patches.len() - 1
            }
        };
        let patch = &mut self.patches[index];
        // The tab and panel it is declared in (a repeated patch elsewhere keeps them).
        let here = super::forms::Here {
            tab: self.tab.as_ref(),
            panel: self.panel.as_ref(),
            group: self.in_group,
            stack: self.row.is_some(),
        };
        super::forms::place(&here, &mut self.layout.errors, patch);
        FieldPatch {
            patch,
            _type: PhantomData,
        }
    }

    /// Keeps each of `columns` (1 to 12) to people, as `.human_only()` on each field. Inside
    /// `f.panel(..)` it only sets the flag; it doesn't place the fields.
    pub fn human_only(&mut self, columns: impl IntoColumns<M>) -> &mut Self {
        for name in columns.column_names() {
            let index = match self.patches.iter().position(|patch| patch.name == name) {
                Some(index) => index,
                None => {
                    self.patches.push(Patch {
                        name,
                        batch_only: true,
                        ..Patch::default()
                    });
                    self.patches.len() - 1
                }
            };
            self.patches[index].human_only = true;
            self.human_only_batch.push(name);
        }
        self
    }

    /// The list's columns, exactly and in this order (independent of the form and detail order):
    /// columns of `M` and computed fields' names. Turns list inference off; every other field is
    /// hidden unless it says `optional_on_index()`.
    pub fn list(&mut self, columns: impl IntoListColumns<M>) {
        self.list = Some(columns.list_names());
    }

    /// The resource's default export columns, in this order, when an export omits `?fields=`.
    /// Accepts columns of `M` and computed / relation-derived field names (same as `f.list(..)`).
    ///
    /// This sets the default column list, not an access restriction: callers may still pass
    /// `?fields=` to request any column they can read, and columns are always intersected with
    /// the caller's readable fields. Use `read_roles` to keep a column out of exports.
    ///
    /// ```ignore
    /// f.export((Order::number, Order::customer_email, Order::total, "customer_name"));
    /// ```
    pub fn export(&mut self, columns: impl IntoListColumns<M>) {
        self.export = Some(columns.list_names());
    }

    /// A computed field: `value` derives it from the columns `reads` (a `Column<M, T>` or a tuple
    /// of up to 12, decoded with serde). It's gated by every read column's read roles and agent
    /// opt-in, read-only, never stored, and in the Columns menu (off) unless shown.
    ///
    /// ```ignore
    /// f.computed("customer_domain", (Order::customer_email,), |(email,): (String,)| {
    ///     email.rsplit_once('@').map(|(_, domain)| domain.to_owned()).unwrap_or_default()
    /// });
    /// ```
    pub fn computed<R, V, F>(&mut self, name: &'static str, reads: R, value: F) -> super::ComputedPatch<'_, M, V>
    where
        R: super::ComputedReads<M>,
        V: super::ComputedValue,
        F: Fn(R::Values) -> V + Send + Sync + 'static,
    {
        let mut pending = super::computed::pending::<M, R, V, F>(name, reads, value);
        let here = super::forms::Here {
            tab: self.tab.as_ref(),
            panel: self.panel.as_ref(),
            group: self.in_group,
            stack: self.row.is_some(),
        };
        super::forms::place(&here, &mut self.layout.errors, &mut pending.patch);
        self.computed.push(pending);
        let pending = self.computed.last_mut().expect("just pushed");
        super::ComputedPatch {
            pending,
            _types: PhantomData,
        }
    }

    /// Calculate a display from declared draft values. The callback must use only
    /// scoped reads and must never lock, write, or perform external side effects.
    pub fn derived<E: for<'a> crate::DraftEvaluator<'a>>(
        &mut self,
        name: &'static str,
        reads: impl super::ComputedReads<M>,
        evaluator: E,
    ) -> crate::DerivedPatch<'_> {
        let mut display = crate::draft::Display::new(name, reads.read_names(), evaluator);
        let here = super::forms::Here {
            tab: self.tab.as_ref(),
            panel: self.panel.as_ref(),
            group: self.in_group,
            stack: self.row.is_some(),
        };
        let mut patch = Patch {
            name,
            ..Default::default()
        };
        super::forms::place(&here, &mut self.layout.errors, &mut patch);
        display.field.tab = patch.tab.as_deref().map(crate::fields::layout::slug);
        display.field.panel = patch.panel;
        self.displays.push(display);
        crate::DerivedPatch(self.displays.last_mut().expect("just pushed"))
    }

    /// Groups the fields patched in `build` under the heading `name`, in the current tab. The
    /// returned [`PanelPatch`](super::forms::PanelPatch) sets its columns, aside, collapsed state
    /// and description. Panels and groups don't nest: an `f.panel` inside another
    /// panel or a group is a boot error.
    pub fn panel(&mut self, name: impl Into<String>, build: impl FnOnce(&mut Self)) -> super::forms::PanelPatch<'_, M> {
        let name = name.into();
        if let Some(outer) = &self.panel {
            // Anywhere, in a row or not: a panel inside a panel used to make two sibling panels,
            // which reads as nesting in the code but isn't drawn as one.
            let kind = if self.in_group { "group" } else { "panel" };
            self.layout.errors.push(format!(
                "`f.panel(\"{name}\")` is inside `f.{kind}(\"{outer}\")`; groups and panels don't nest, so move it out"
            ));
        }
        // The panel's declaration.
        let index = super::forms::declare_panel(&mut self.layout, &name, self.tab.as_ref(), false, self.row);
        let outer = self.panel.replace(name);
        let outer_group = std::mem::replace(&mut self.in_group, false);
        build(self);
        self.panel = outer;
        self.in_group = outer_group;
        super::forms::PanelPatch::new(&mut self.layout.panels[index])
    }

    /// [`Options::related`] from `fields()`, so a record page's tabs can be declared
    /// beside its fields. The same foreign key in both is a boot error.
    pub fn related<C: 'static, T>(&mut self, foreign_key: Column<C, T>) -> RelatedTabPatch<'_> {
        self.related.push(PendingRelated::new::<C>(foreign_key.name()));
        RelatedTabPatch {
            pending: self.related.last_mut().expect("just pushed"),
        }
    }

    /// [`Options::related_morph`] from `fields()`.
    pub fn related_morph<C: 'static, T>(
        &mut self,
        id: impl Into<String>,
        discriminator: Column<C, String>,
        value: impl Into<String>,
        id_column: Column<C, T>,
    ) -> RelatedTabPatch<'_> {
        let mut pending = PendingRelated::new::<C>(id_column.name());
        pending.morph = Some((id.into(), discriminator.name(), value.into()));
        self.related.push(pending);
        RelatedTabPatch {
            pending: self.related.last_mut().expect("just pushed"),
        }
    }

    /// [`Options::related_through`] from `fields()`.
    pub fn related_through<I: laravel::model::Model, A, T: laravel::model::Model, B>(
        &mut self,
        through_fk: Column<I, A>,
        target_fk: Column<T, B>,
    ) -> RelatedTabPatch<'_> {
        let mut pending = PendingRelated::new::<T>(target_fk.name());
        pending.through = Some(PendingThrough::of(through_fk, target_fk));
        self.related.push(pending);
        RelatedTabPatch {
            pending: self.related.last_mut().expect("just pushed"),
        }
    }

    /// Drops fields (never the key).
    pub fn remove(&mut self, columns: impl IntoColumns<M>) {
        self.removed.extend(columns.column_names());
    }

    /// Keeps only these fields (and the key).
    pub fn only(&mut self, columns: impl IntoColumns<M>) {
        self.only = Some(columns.column_names());
    }
}

/// A patch to one field of type `T` of model `M`; every method returns the patch for chaining.
pub struct FieldPatch<'a, M, T> {
    patch: &'a mut Patch,
    _type: PhantomData<fn() -> (M, T)>,
}

impl<M, T> FieldPatch<'_, M, T> {
    pub(super) fn with(self, change: impl FnOnce(&mut Patch)) -> Self {
        change(self.patch);
        self
    }

    /// The label.
    pub fn label(self, label: impl Into<String>) -> Self {
        let label = label.into();
        self.with(|patch| patch.label = Some(label))
    }

    /// Help text (also the schema's `description`).
    pub fn help(self, help: impl Into<String>) -> Self {
        let help = help.into();
        self.with(|patch| patch.help = Some(help))
    }

    /// Renders the field with extension element `tag` (declared with
    /// `Extension::element` on this panel) in forms and on the record page; the built-in control
    /// is its fallback. Not on a password field.
    pub fn element(self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        self.with(|patch| patch.element = Some(tag))
    }

    /// Renders the field's value with extension element `display` (a tag declared with
    /// `Extension::element`, or a [`DisplayElement`](crate::DisplayElement) with the index
    /// column's sizing) in list cells, related cells, on the record page, in the peek sheet and in
    /// form asides. The form keeps its editor; on the record page it wins over
    /// [`element`](Self::element). The built-in value is its fallback. Refused at boot on a
    /// write-only, file, relation, many or inline field, the title (or the key without a title)
    /// and a field edited in its list cell.
    pub fn display_element(self, display: impl Into<crate::schema::DisplayElement>) -> Self {
        let display = display.into();
        self.with(|patch| patch.display_element = Some(display))
    }

    /// The input placeholder.
    pub fn placeholder(self, placeholder: impl Into<String>) -> Self {
        let placeholder = placeholder.into();
        self.with(|patch| patch.placeholder = Some(placeholder))
    }

    /// Hidden in index tables and their Columns menu.
    pub fn hide_on_index(self) -> Self {
        self.with(|patch| patch.list = Some(ListState::Hidden))
    }

    /// Shown in index tables (on top of the inferred columns; it doesn't use an inferred slot).
    pub fn show_on_index(self) -> Self {
        self.with(|patch| patch.list = Some(ListState::Shown))
    }

    /// Offered in the list's Columns menu, off by default.
    pub fn optional_on_index(self) -> Self {
        self.with(|patch| patch.list = Some(ListState::Optional))
    }

    /// How free-text search matches the field: `Prefix` (`LIKE 'term%'`, index-friendly) or
    /// `Exact` (`= term`) instead of the kind's default.
    pub fn search_mode(self, mode: crate::schema::SearchMode) -> Self {
        self.with(|patch| patch.search_mode = Some(mode))
    }

    /// Sorts by these columns of `M`, in order (each must be readable wherever the sort is used).
    pub fn sort_by(self, columns: impl IntoColumns<M>) -> Self {
        let columns = columns.column_names();
        self.with(|patch| patch.sort_by = Some(columns))
    }

    /// Sorts by a path into a JSON column of `M` (`specs`, `color` → `specs->color`); the path is
    /// letters, digits, `_`, `->key`, and `[n]`, checked at boot.
    pub fn sort_by_path<J>(self, column: Column<M, J>, path: impl Into<String>) -> Self {
        let path = path.into();
        self.with(|patch| patch.sort_path = Some((column.name(), path)))
    }

    /// Labels for enum values, overriding the type's titles: `.labels([(Status::Shipped, "On its
    /// way")])`, or for a boolean's two values: `.labels([(true, "Visible"), (false, "Hidden")])`
    /// (words instead of the check mark, in lists, on the record and in filters). Presentation
    /// only: writes and filters take values.
    pub fn labels<V: ColumnArg<T>>(self, labels: impl IntoIterator<Item = (V, &'static str)>) -> Self {
        let labels: Vec<(Value, String)> = labels
            .into_iter()
            .map(|(value, label)| (value.into_json(), label.to_owned()))
            .collect();
        self.with(|patch| patch.labels.extend(labels))
    }

    /// Hidden on the detail page.
    pub fn hide_on_detail(self) -> Self {
        self.with(|patch| patch.hide_on_detail = Some(true))
    }

    /// Hidden on the create form, and not writable on create.
    pub fn hide_on_create(self) -> Self {
        self.with(|patch| patch.hide_on_create = Some(true))
    }

    /// Hidden on the update form, and not writable on update.
    pub fn hide_on_update(self) -> Self {
        self.with(|patch| patch.hide_on_update = Some(true))
    }

    /// Shown only on the create and update forms.
    pub fn only_on_forms(self) -> Self {
        self.with(|patch| {
            patch.list = Some(ListState::Hidden);
            patch.hide_on_detail = Some(true);
        })
    }

    /// Shown only on the detail page (and so never written).
    pub fn only_on_detail(self) -> Self {
        self.with(|patch| {
            patch.list = Some(ListState::Hidden);
            patch.hide_on_create = Some(true);
            patch.hide_on_update = Some(true);
        })
    }

    /// Never writable.
    pub fn read_only(self) -> Self {
        self.with(|patch| patch.read_only = Some(true))
    }

    /// Writable, although the inference made it read-only: a timestamp the model stamps
    /// (`created_at`, `updated_at`), for backdating or migrating records. A writable timestamp
    /// stays optional; a write that leaves it out is still stamped. Pair it with
    /// `.read_only_on_update()` to backdate creates only: on update, a submitted `updated_at`
    /// would otherwise replace the fresh stamp.
    ///
    /// Boot refuses it on a column the model or the resource fills itself: a server-assigned
    /// key, a column whose values don't decode, a password column, the soft-delete, tenant and
    /// owner columns, a column with a server value, a file's stored name or size, and next to
    /// `.read_only()`.
    pub fn writable(self) -> Self {
        self.with(|patch| patch.writable = true)
    }

    /// Required: a create must send it (unless the server fills it in), and no write can set it
    /// to `null` or, for text, to an empty string. An update may leave it out. A text column that
    /// isn't nullable is required by default; `.required(false)` lets it be blank.
    pub fn required(self, required: bool) -> Self {
        self.with(|patch| patch.required = Some(required))
    }

    /// Accepts `null`.
    pub fn nullable(self, nullable: bool) -> Self {
        self.with(|patch| patch.nullable = Some(nullable))
    }

    /// A suggested value for new records (the create form's initial value).
    pub fn default(self, value: impl ColumnArg<T>) -> Self {
        let value = value.into_json();
        self.with(|patch| patch.default = Some(value))
    }

    /// Long text instead of a short string.
    pub fn text(self) -> Self {
        self.with(|patch| patch.text = true)
    }

    /// Whether lists can sort by the field.
    pub fn sortable(self, sortable: bool) -> Self {
        self.with(|patch| patch.sortable = Some(sortable))
    }

    /// Sorting by the field puts `NULL` values last, ascending and descending alike, on every
    /// database. Where that isn't the database's own order, the sort adds an `IS NULL` term, which
    /// a plain index can't serve.
    pub fn nulls_last(self) -> Self {
        self.with(|patch| patch.nulls = Some(crate::schema::Nulls::Last))
    }

    /// A footer under this column over every row the list selects, such as
    /// `.summary(SummaryOp::Sum)`: shown when the list's total is exact. `Sum`, `Avg`, `Min`
    /// and `Max` take a number column; `Count` counts the rows with a value in any column.
    pub fn summary(self, op: crate::list_shape::SummaryOp) -> Self {
        self.with(|patch| patch.summary = Some(op))
    }

    /// Sorting by the field puts `NULL` values first, ascending and descending alike (as
    /// [`nulls_last`](Self::nulls_last)).
    pub fn nulls_first(self) -> Self {
        self.with(|patch| patch.nulls = Some(crate::schema::Nulls::First))
    }

    /// Whether lists can filter by the field.
    pub fn filterable(self, filterable: bool) -> Self {
        self.with(|patch| patch.filterable = Some(filterable))
    }

    /// Whether free-text search covers the field.
    pub fn searchable(self, searchable: bool) -> Self {
        self.with(|patch| patch.searchable = Some(searchable))
    }

    /// Only these roles read the field.
    pub fn read_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|patch| patch.read_roles = Some(roles))
    }

    /// Only these roles write the field.
    pub fn write_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|patch| patch.write_roles = Some(roles))
    }

    /// Keeps the field to people: agents and services neither read nor write it, on any surface.
    pub fn human_only(self) -> Self {
        self.with(|patch| patch.human_only = true)
    }

    /// Masks the value in audit logs and approval previews, and keeps the field to people.
    pub fn redact(self) -> Self {
        self.with(|patch| patch.redact = true)
    }

    /// Renders the value as a `mailto:` link (validation is `rules![email]`).
    pub fn email(self) -> Self {
        self.with(|patch| patch.display = Some(crate::schema::Display::Email))
    }

    /// Renders the value as an external link.
    pub fn url(self) -> Self {
        self.with(|patch| patch.display = Some(crate::schema::Display::Url))
    }

    /// A color as `#rrggbb`: a swatch beside the hex in lists and on the record, a color picker
    /// in forms. Every surface refuses any other text (`rule.color`).
    pub fn color(self) -> Self {
        self.with(|patch| patch.display = Some(crate::schema::Display::Color))
    }

    /// Lets the list edit it in place: a switch for a boolean, a menu for an enum of up to six
    /// values. Each change is a one-column update with every check a form's update gets (the
    /// policy, `before_save`, rules, `validate`, the version and the audit). It needs a list
    /// column with no condition that people may update; boot says which rule it breaks.
    pub fn editable_on_index(self) -> Self {
        self.with(|patch| patch.editable_on_index = true)
    }

    /// Renders the number as money in `code` (ISO 4217, such as `EUR`).
    pub fn currency(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|patch| {
            patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: false,
            });
        })
    }

    /// Renders an integer counting minor units (cents) as money in `code`: 19950 as €199.50. People
    /// type and filter it that way too; the API keeps the stored integer.
    pub fn currency_minor_units(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|patch| {
            patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: true,
            });
        })
    }

    /// Badge tones per value of an enum, a text or a boolean field (`.badge([(true,
    /// Tone::Positive), (false, Tone::Neutral)])`); a boolean's badge shows its `.labels(..)`,
    /// else Yes / No.
    pub fn badge<V: ColumnArg<T>>(self, tones: impl IntoIterator<Item = (V, crate::widget::Tone)>) -> Self {
        let tones = tones
            .into_iter()
            .map(|(value, tone)| (value.into_json(), tone))
            .collect();
        self.with(|patch| patch.display = Some(crate::schema::Display::Badge { tones }))
    }

    /// Monospace (pretty-printed JSON on detail pages).
    pub fn code(self) -> Self {
        self.with(|patch| patch.display = Some(crate::schema::Display::Code))
    }

    presentation!(image_url, patch => patch);
    presentation!(numbers, patch => patch);
    presentation!(relative, patch => patch);
    presentation!(text_hints, patch => patch);
    presentation!(link_label, patch => patch);
    presentation!(code_lang, patch => patch);
    presentation!(tooltip, patch => patch);

    /// Hidden on the create and edit forms (`.hide_on_create().hide_on_update()`).
    pub fn except_on_forms(self) -> Self {
        self.with(|patch| {
            patch.hide_on_create = Some(true);
            patch.hide_on_update = Some(true);
        })
    }

    /// Writable on create, never on update (a PATCH with it is a `403`; the edit
    /// form shows it as a value).
    pub fn read_only_on_update(self) -> Self {
        self.with(|patch| patch.read_only_on_update = true)
    }

    /// Opts a `PasswordHash` column in as a write-only password field: humans may set it (the
    /// model hashes it), nobody reads it back, and audit records only that it changed.
    pub fn password(self) -> Self {
        self.with(|patch| patch.password = true)
    }

    /// Rules for create and update.
    pub fn rules(self, rules: impl IntoIterator<Item = Rule>) -> Self {
        self.with(|patch| {
            patch
                .rules
                .extend(rules.into_iter().map(|rule| FieldRule { rule, on: None }))
        })
    }

    /// Links the field's value: `builder` gets the record's `columns` (a column of
    /// `M` or a tuple) and returns a [`Link`](crate::Link) or `None`. Lists and records carry it
    /// in their `links` sidecar for viewers who can read the key, the field and every column;
    /// record and list targets are checked against the viewer's own access. Every column must
    /// be readable by everyone who can read the field (checked at boot). A panicking builder
    /// gives no link.
    ///
    /// ```ignore
    /// fn storefront(_: &AdminContext, order: Picked<'_, Order>) -> Option<Link> {
    ///     Some(Link::external(format!("https://shop.example.com/orders/{}", order.get(Order::number)?)))
    /// }
    /// f.field(Order::number).link(storefront, Order::number);
    /// ```
    pub fn link(
        self,
        builder: fn(&crate::AdminContext, crate::Picked<'_, M>) -> Option<crate::Link>,
        columns: impl IntoColumns<M>,
    ) -> Self
    where
        M: 'static,
    {
        let columns = columns.column_names();
        let build: crate::link::LinkFn = std::sync::Arc::new(move |ctx, row| builder(ctx, crate::Picked::new(row)));
        self.with(|patch| patch.link = Some(PatchLink { columns, build }))
    }

    /// Rules for create only.
    pub fn create_rules(self, rules: impl IntoIterator<Item = Rule>) -> Self {
        self.with(|patch| {
            patch.rules.extend(rules.into_iter().map(|rule| FieldRule {
                rule,
                on: Some(WriteOp::Create),
            }));
        })
    }

    /// Rules for update only.
    pub fn update_rules(self, rules: impl IntoIterator<Item = Rule>) -> Self {
        self.with(|patch| {
            patch.rules.extend(rules.into_iter().map(|rule| FieldRule {
                rule,
                on: Some(WriteOp::Update),
            }));
        })
    }
}

/// A resource file's configuration: the layer-0 defaults unless a `ModelResource` impl says
/// otherwise.
pub struct Config<M> {
    /// Resource-level options.
    pub options: Options<M>,
    /// Field patches.
    pub fields: Fields<M>,
    /// The policy.
    pub policy: Policy<M>,
    /// The actions.
    pub actions: Actions<M>,
    /// The metrics.
    pub metrics: crate::metric::Metrics<M>,
    /// Whether a resource file declared it.
    pub(crate) configured: bool,
    /// The resource file's dynamic access hook.
    pub(crate) access: Option<AccessHook>,
    /// Whether the resource file overrides `access` (its scopes may change per request).
    pub(crate) has_access_hook: bool,
    /// The static base clause.
    pub(crate) base_query: Option<Result<crate::security::FilterExpr, String>>,
    /// The named filters.
    pub(crate) filters: Vec<crate::filters::FilterDef>,
    /// The preset views.
    pub(crate) views: Vec<crate::filters::ViewDef>,
    /// The resource file's write hooks.
    pub(crate) hooks: super::writes::HookFns<M>,
}

/// `ModelResource::access`, erased: refines the policy's decision for one actor and operation.
pub type AccessHook = std::sync::Arc<
    dyn for<'a> Fn(
            &'a crate::context::AdminContext,
            crate::security::Op,
            crate::security::Access,
        )
            -> futures::future::BoxFuture<'a, Result<crate::security::Access, crate::context::BackroomError>>
        + Send
        + Sync,
>;

impl<M> Default for Config<M> {
    fn default() -> Self {
        Self {
            options: Options::default(),
            fields: Fields::default(),
            // A derived model has no `fn policy()`: the panel's default policy applies to it too.
            policy: Policy::trait_default(),
            actions: Actions::new(),
            metrics: crate::metric::Metrics::new(),
            configured: false,
            access: None,
            has_access_hook: false,
            base_query: None,
            filters: Vec::new(),
            views: Vec::new(),
            hooks: super::writes::HookFns::default(),
        }
    }
}

// ---- Relation fields ---------------------------------------------------------------------------

use laravel::model::{JoinRow, Model};

use crate::relations::{
    AggregateSource, ColumnRef, Declared, DeclaredKind, DeclaredMany, Intent, ManyRef, ManyRelation, ModelRef, Numeric,
    PivotColumns, ViaPath,
};

/// A relation field a resource file declares: its presentation and gates (a [`Patch`]) and what it
/// reads.
#[derive(Clone, Debug)]
pub(crate) struct PendingRelation {
    pub(crate) patch: Patch,
    pub(crate) declared: Declared,
}

impl<M: Model> Fields<M> {
    fn relation(&mut self, name: &'static str, intent: Intent, kind: DeclaredKind) -> &mut PendingRelation {
        let mut patch = Patch {
            name,
            ..Patch::default()
        };
        let here = super::forms::Here {
            tab: self.tab.as_ref(),
            panel: self.panel.as_ref(),
            group: self.in_group,
            stack: self.row.is_some(),
        };
        super::forms::place(&here, &mut self.layout.errors, &mut patch);
        self.relations.push(PendingRelation {
            patch,
            declared: Declared {
                field: name,
                source: ModelRef::of::<M>(),
                target: None,
                intent,
                kind,
            },
        });
        self.relations.last_mut().expect("just pushed")
    }

    /// A read-only column of a related record, through one or two belongs-to columns:
    /// `f.via("product_name", Order::product_id, Product::name)`, or
    /// `f.via("supplier_name", (Order::product_id, Product::supplier_id), Supplier::name)`.
    ///
    /// The value is `null` for a null key or a related record the viewer can't see. Its kind and
    /// display hints come from the target field. Boot checks that each column belongs to the model
    /// the previous one points at.
    pub fn via<P: ViaPath<M>, N: Model, T>(
        &mut self,
        name: &'static str,
        path: P,
        column: Column<N, T>,
    ) -> ViaPatch<'_, M> {
        let kind = DeclaredKind::Via {
            path: path.__columns(),
            column: ColumnRef::of(column),
        };
        ViaPatch {
            pending: self.relation(name, Intent::default(), kind),
            _model: PhantomData,
        }
    }

    /// The number of related records the viewer can see: children through their belongs-to column
    /// (`f.count("products", Product::supplier_id)`), or a many-to-many relation
    /// (`f.count("tag_count", Article::tags)`). Two viewers can see different counts.
    pub fn count<S: AggregateSource<M>>(&mut self, name: &'static str, source: S) -> AggregatePatch<'_, M, S::Target> {
        let kind = DeclaredKind::Count {
            source: source.__source(),
            filter: None,
            per_actor: None,
        };
        let intent = Intent {
            sortable: true,
            ..Intent::default()
        };
        AggregatePatch {
            pending: self.relation(name, intent, kind),
            _model: PhantomData,
        }
    }

    /// The sum of a column over the related records the viewer can see:
    /// `f.sum("units_in_stock", Product::supplier_id, Product::stock)`. An empty sum is `0`.
    pub fn sum<S: AggregateSource<M>, T: Numeric>(
        &mut self,
        name: &'static str,
        source: S,
        column: Column<S::Target, T>,
    ) -> AggregatePatch<'_, M, S::Target> {
        let kind = DeclaredKind::Sum {
            source: source.__source(),
            column: ColumnRef::of(column),
            kind: Box::new(T::__sum_kind()),
            filter: None,
            per_actor: None,
        };
        let intent = Intent {
            sortable: true,
            ..Intent::default()
        };
        AggregatePatch {
            pending: self.relation(name, intent, kind),
            _model: PhantomData,
        }
    }

    /// A many-to-many relation, by the method `#[model]` generates for a `#[belongs_to_many]` field:
    /// `f.many(Article::tags)`. The field is named after the relation.
    ///
    /// Only one side of a pivot is writable; mark the other `.read_only()`.
    pub fn many<R: ManyRelation<M>>(&mut self, relation: R) -> ManyPatch<'_, M, R::Related, R::Join> {
        let relation = ManyRef::of::<M, R>(&relation);
        let name = relation.method;
        let intent = Intent {
            filterable: true,
            ..Intent::default()
        };
        let kind = DeclaredKind::Many(DeclaredMany {
            relation,
            writable: true,
            human_only: false,
            hide_on_create: false,
            mode: crate::schema::ManyMode::Field,
            max_items: DeclaredMany::MAX_ITEMS,
            pivot: Vec::new(),
            approval: crate::relations::approval::RuleChoice::Default,
            columns: Vec::new(),
        });
        ManyPatch {
            pending: self.relation(name, intent, kind),
            _types: PhantomData,
        }
    }
}

/// An inline child-row field a resource file declares: its presentation and gates (a [`Patch`])
/// and the child rows it edits.
#[derive(Clone, Debug)]
pub(crate) struct PendingInline {
    pub(crate) patch: Patch,
    pub(crate) def: crate::schema::InlineDef,
}

impl<M: Model> Fields<M> {
    /// The parent's own child rows, edited in its form and written in its one write:
    /// `f.inline_related("lines", OrderLine::order_id)`, where `order_id` is the child's
    /// belongs-to column into this model. Each child row still runs through its own resource's
    /// policy, scope, field gates, hooks, rules and audit, inside the parent's transaction.
    ///
    /// The child must be a model resource on the same panel and the default connection, with a
    /// generated key; boot says what's missing.
    pub fn inline_related<C: Model, K>(&mut self, name: &'static str, fk: Column<C, K>) -> InlinePatch<'_, M, C> {
        let mut patch = Patch {
            name,
            ..Patch::default()
        };
        let here = super::forms::Here {
            tab: self.tab.as_ref(),
            panel: self.panel.as_ref(),
            group: self.in_group,
            stack: self.row.is_some(),
        };
        super::forms::place(&here, &mut self.layout.errors, &mut patch);
        self.inline.push(PendingInline {
            patch,
            def: crate::schema::InlineDef {
                child: String::new(),
                fk: fk.name().to_owned(),
                fields: Vec::new(),
                order_by: None,
                max_items: crate::schema::InlineDef::MAX_ITEMS,
                model: Some(ModelRef::of::<C>()),
                target: None,
                declared_fields: false,
            },
        });
        InlinePatch {
            pending: self.inline.last_mut().expect("just pushed"),
            _types: PhantomData,
        }
    }
}

/// A patch to an `f.inline_related` field over child rows of `C`; every method returns the patch
/// for chaining.
pub struct InlinePatch<'a, M, C> {
    pending: &'a mut PendingInline,
    _types: PhantomData<fn() -> (M, C)>,
}

impl<M, C> InlinePatch<'_, M, C> {
    fn with(self, change: impl FnOnce(&mut PendingInline)) -> Self {
        change(self.pending);
        self
    }

    /// The child columns each row edits, in order (1 to 12). By default, the child's own form
    /// fields in their declared order, without its key, the foreign key and the position column.
    pub fn fields(self, columns: impl IntoColumns<C>) -> Self {
        let names = columns.column_names();
        self.with(|pending| {
            pending.def.fields = names.into_iter().map(str::to_owned).collect();
            pending.def.declared_fields = true;
        })
    }

    /// The child's integer column the rows are ordered by. The kernel assigns it: a new row goes
    /// last, and a move changes as few rows as it can. Moving rows needs write access to it.
    pub fn order_by<T>(self, column: Column<C, T>) -> Self {
        let name = column.name().to_owned();
        self.with(|pending| pending.def.order_by = Some(name))
    }

    /// The most rows the set holds: 50 by default, at most 50. A record with more can't be
    /// edited inline (its rows show read-only).
    pub fn max_items(self, max: u32) -> Self {
        self.with(|pending| pending.def.max_items = max)
    }

    /// The label.
    pub fn label(self, label: impl Into<String>) -> Self {
        let label = label.into();
        self.with(|pending| pending.patch.label = Some(label))
    }

    /// Help text (also the schema's `description`).
    pub fn help(self, help: impl Into<String>) -> Self {
        let help = help.into();
        self.with(|pending| pending.patch.help = Some(help))
    }

    /// Only these roles read the field.
    pub fn read_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|pending| pending.patch.read_roles = Some(roles))
    }

    /// Only these roles change the rows.
    pub fn write_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|pending| pending.patch.write_roles = Some(roles))
    }

    /// Keeps the rows to people: agents and services neither read nor change them here. The child
    /// resource's own fields keep their own `.human_only()` and roles either way.
    pub fn human_only(self) -> Self {
        self.with(|pending| pending.patch.human_only = true)
    }

    /// Hidden on the detail page.
    pub fn hide_on_detail(self) -> Self {
        self.with(|pending| pending.patch.hide_on_detail = Some(true))
    }

    /// The child resource, when its model has several: `.target("archived-lines")`.
    pub fn target(self, slug: impl Into<String>) -> Self {
        let slug = slug.into();
        self.with(|pending| pending.def.target = Some(slug))
    }
}

/// The settings every relation patch shares.
macro_rules! relation_patch_common {
    () => {
        fn with(self, change: impl FnOnce(&mut PendingRelation)) -> Self {
            change(self.pending);
            self
        }

        /// The label.
        pub fn label(self, label: impl Into<String>) -> Self {
            let label = label.into();
            self.with(|pending| pending.patch.label = Some(label))
        }

        /// Help text (also the schema's `description`).
        pub fn help(self, help: impl Into<String>) -> Self {
            let help = help.into();
            self.with(|pending| pending.patch.help = Some(help))
        }

        /// Shown in index tables.
        pub fn show_on_index(self) -> Self {
            self.with(|pending| pending.patch.list = Some(ListState::Shown))
        }

        /// Only these roles read the field.
        pub fn read_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
            let roles = roles.into_iter().map(Into::into).collect();
            self.with(|pending| pending.patch.read_roles = Some(roles))
        }

        /// The target resource, when the related model has several: `.target("archived-orders")`.
        pub fn target(self, slug: impl Into<String>) -> Self {
            let slug = slug.into();
            self.with(|pending| pending.declared.target = Some(slug))
        }
    };
}

/// A patch to an `f.via` field; every method returns the patch for chaining.
pub struct ViaPatch<'a, M> {
    pending: &'a mut PendingRelation,
    _model: PhantomData<fn() -> M>,
}

impl<M> ViaPatch<'_, M> {
    relation_patch_common!();

    /// Keeps the field to people. Without it, agents and services read the field when they can
    /// read every related column it reads.
    pub fn human_only(self) -> Self {
        self.with(|pending| pending.patch.human_only = true)
    }
    /// Off the edit form, even in an `.aside()` panel (derived fields are never on the
    /// create form).
    pub fn hide_on_update(self) -> Self {
        self.with(|pending| pending.patch.hide_on_update = Some(true))
    }

    /// Off both forms, even in an `.aside()` panel.
    pub fn except_on_forms(self) -> Self {
        self.with(|pending| {
            pending.patch.hide_on_create = Some(true);
            pending.patch.hide_on_update = Some(true);
        })
    }

    presentation!(image_url, pending => pending.patch);
    presentation!(text_hints, pending => pending.patch);
    presentation!(link_label, pending => pending.patch);
    presentation!(badge, pending => pending.patch);
    presentation!(link, pending => pending.patch);
    presentation!(tooltip, pending => pending.patch);

    /// Offered in the list's Columns menu, off by default.
    pub fn optional_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Optional))
    }

    /// Hidden in index tables and their Columns menu.
    pub fn hide_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Hidden))
    }

    /// Hidden on the detail page.
    pub fn hide_on_detail(self) -> Self {
        self.with(|pending| pending.patch.hide_on_detail = Some(true))
    }

    /// Whether lists can sort by the field (inside the viewer's target set).
    pub fn sortable(self, sortable: bool) -> Self {
        self.with(|pending| pending.declared.intent.sortable = sortable)
    }

    /// Sorting by the field puts `NULL` values (missing or invisible targets included) last, in
    /// both directions. The sort's subquery is then evaluated twice per row where that isn't the
    /// database's own order.
    pub fn nulls_last(self) -> Self {
        self.with(|pending| pending.patch.nulls = Some(crate::schema::Nulls::Last))
    }

    /// Sorting by the field puts `NULL` values first, in both directions (as
    /// [`nulls_last`](Self::nulls_last)).
    pub fn nulls_first(self) -> Self {
        self.with(|pending| pending.patch.nulls = Some(crate::schema::Nulls::First))
    }

    /// Whether free-text search covers the field (inside the viewer's target set).
    pub fn searchable(self, searchable: bool) -> Self {
        self.with(|pending| pending.declared.intent.searchable = searchable)
    }

    /// Whether lists filter by the field, `filter[name][eq]=v` and `filter[name][in]=a,b`
    /// (1 to 100 values), as a relation predicate on its belongs-to. One-hop via fields only (a
    /// two-hop one is a boot error; filter it with `Filter::new` and `Clause::related`).
    pub fn filterable(self, filterable: bool) -> Self {
        self.with(|pending| pending.declared.intent.filterable = filterable)
    }
}

/// A patch to an `f.count` or `f.sum` field over rows of `C`; every method returns the patch for
/// chaining.
pub struct AggregatePatch<'a, M, C> {
    pending: &'a mut PendingRelation,
    _model: PhantomData<fn() -> (M, C)>,
}

impl<M, C> AggregatePatch<'_, M, C> {
    relation_patch_common!();

    /// Keeps the field to people. Without it, agents and services read the field when they can
    /// read every related column it reads.
    pub fn human_only(self) -> Self {
        self.with(|pending| pending.patch.human_only = true)
    }
    /// Off the edit form, even in an `.aside()` panel (derived fields are never on the
    /// create form).
    pub fn hide_on_update(self) -> Self {
        self.with(|pending| pending.patch.hide_on_update = Some(true))
    }

    /// Off both forms, even in an `.aside()` panel.
    pub fn except_on_forms(self) -> Self {
        self.with(|pending| {
            pending.patch.hide_on_create = Some(true);
            pending.patch.hide_on_update = Some(true);
        })
    }

    presentation!(numbers, pending => pending.patch);
    presentation!(tooltip, pending => pending.patch);

    /// Offered in the list's Columns menu, off by default.
    pub fn optional_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Optional))
    }

    /// Whether lists can sort by the field (default `true`, where the viewer may).
    pub fn sortable(self, sortable: bool) -> Self {
        self.with(|pending| pending.declared.intent.sortable = sortable)
    }

    /// Renders the number as money in `code` (ISO 4217, such as `EUR`).
    pub fn currency(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|pending| {
            pending.patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: false,
            });
        })
    }

    /// Renders an integer counting minor units (cents) as money in `code`: 19950 as €199.50. People
    /// type and filter it that way too; the API keeps the stored integer.
    pub fn currency_minor_units(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|pending| {
            pending.patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: true,
            });
        })
    }

    /// Counts or sums only the related rows that also match `clause` (inside the viewer's target
    /// set): `.filter(field(Order::status).eq("paid"))`. The clause may hold relation predicates
    /// on the related rows (`Clause::related(Order::customer_id, ..)`), two deep at most.
    pub fn filter(self, clause: crate::policy::Clause<C>) -> Self {
        let clause = clause.on_other_rows("a relation count's or sum's filter").into_expr();
        self.with(|pending| match &mut pending.declared.kind {
            DeclaredKind::Count { filter, .. } | DeclaredKind::Sum { filter, .. } => *filter = Some(clause),
            DeclaredKind::Via { .. } | DeclaredKind::Many(_) => {}
        })
    }

    /// Counts or sums only the related rows that match a clause built for each viewer, once per
    /// request:
    ///
    /// ```ignore
    /// f.count("my_open_orders", Product::orders).filter_with(
    ///     (Order::created_by, Order::status),
    ///     field(Order::created_by).eq("") & field(Order::status).ne(OrderStatus::Shipped),
    ///     |ctx| {
    ///         let me = ctx.actor.owner_id()?.to_owned();
    ///         Some(field(Order::created_by).eq(me) & field(Order::status).ne(OrderStatus::Shipped))
    ///     },
    /// );
    /// ```
    ///
    /// - `reads` names every column of the related rows the clause reads; the viewer must read
    ///   each of them.
    /// - `shape` is the clause `build` returns, with placeholder operands: boot checks it, and
    ///   every clause `build` returns must have the same shape (the same `&` / `|` groups in the
    ///   same order, the same comparisons on the same columns, the same relation predicates). Only
    ///   the operands may differ.
    /// - `build` returning `None`, a clause of another shape, or an operand that doesn't fit its
    ///   column makes the field unavailable to that viewer (never the unfiltered number); the last
    ///   two are logged as errors.
    ///
    /// It can't be combined with [`filter`](Self::filter) (a boot error).
    pub fn filter_with<R: crate::model_resource::IntoColumns<C>>(
        self,
        reads: R,
        shape: crate::policy::Clause<C>,
        build: impl Fn(&crate::context::AdminContext) -> Option<crate::policy::Clause<C>> + Send + Sync + 'static,
    ) -> Self {
        let declared = crate::relations::DeclaredPerActor {
            reads: reads.column_names(),
            shape: shape.into_parts(),
            build: std::sync::Arc::new(move |ctx| build(ctx).map(crate::policy::Clause::into_parts)),
        };
        self.with(|pending| match &mut pending.declared.kind {
            DeclaredKind::Count { per_actor, .. } | DeclaredKind::Sum { per_actor, .. } => *per_actor = Some(declared),
            DeclaredKind::Via { .. } | DeclaredKind::Many(_) => {}
        })
    }
}

/// A patch to an `f.many` field relating `M` to `N` through the join row `J` (or `()`); every
/// method returns the patch for chaining.
pub struct ManyPatch<'a, M, N, J> {
    pending: &'a mut PendingRelation,
    _types: ManyTypes<M, N, J>,
}

/// The model, related model and join row a [`ManyPatch`] is typed by.
type ManyTypes<M, N, J> = PhantomData<fn() -> (M, N, J)>;

impl<M, N, J> ManyPatch<'_, M, N, J> {
    relation_patch_common!();

    fn many(self, change: impl FnOnce(&mut DeclaredMany)) -> Self {
        self.with(|pending| {
            if let DeclaredKind::Many(many) = &mut pending.declared.kind {
                change(many);
            }
        })
    }

    /// Hidden in index tables and their Columns menu.
    pub fn hide_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Hidden))
    }

    /// Hidden on the detail page.
    pub fn hide_on_detail(self) -> Self {
        self.with(|pending| pending.patch.hide_on_detail = Some(true))
    }

    /// Not on the create form.
    pub fn hide_on_create(self) -> Self {
        self.many(|many| many.hide_on_create = true)
    }

    /// Only these roles change the relation.
    pub fn write_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|pending| pending.patch.write_roles = Some(roles))
    }

    /// Keeps the relation to people: agents and services neither read nor change it.
    pub fn human_only(self) -> Self {
        self.with(|pending| pending.patch.human_only = true)
            .many(|many| many.human_only = true)
    }

    /// Never changed through this side (the other side of the pivot may be the writable one).
    pub fn read_only(self) -> Self {
        self.many(|many| many.writable = false)
    }

    /// Masks the keys in audit logs and approval previews, and keeps the relation to people.
    pub fn redact(self) -> Self {
        self.with(|pending| pending.patch.redact = true)
    }

    /// The relation's attachable records are only the ones `scope` matches, such as
    /// `.relatable_scope(field(Tag::archived).eq(false))`: its picker lists them and attaching any
    /// other key is `422` (an `@attach` approval re-checks at apply).
    pub fn relatable_scope(self, scope: crate::policy::Clause<N>) -> Self
    where
        N: laravel::model::Model,
    {
        let model = crate::relations::ModelRef::of::<N>();
        let scope = scope.into_expr();
        self.with(|pending| super::forms::set_scope(&mut pending.patch, model, scope))
    }

    /// A "New" button beside the picker creates a related record in a dialog and adds
    /// it when the relation may point at it.
    pub fn create_inline(self) -> Self {
        self.with(|pending| pending.patch.create_inline = true)
    }

    /// Whether lists can filter by the relation (`has` / `has_none`; default `true`).
    pub fn filterable(self, filterable: bool) -> Self {
        self.with(|pending| pending.declared.intent.filterable = filterable)
    }

    /// The most keys a record's value lists (1–500, default 50); more marks the field truncated.
    pub fn max_items(self, max_items: u32) -> Self {
        self.many(|many| many.max_items = max_items)
    }

    /// Shows the related records as a tab on the record page instead of a value.
    pub fn as_tab(self) -> Self {
        self.many(|many| many.mode = crate::schema::ManyMode::Tab)
    }

    /// The related model's columns the tab shows, at most 6 (by default the related
    /// resource's list columns). Needs `.as_tab()`.
    pub fn columns(self, columns: impl IntoColumns<N>) -> Self {
        let columns = columns.column_names();
        self.many(|many| many.columns = columns)
    }

    /// Attaches and detaches wait for an approval under `rule`. Without one, only a detach from a
    /// pivot whose join row holds data can wait: an agent in `standard` mode asks the person it
    /// acts for.
    pub fn approval(self, rule: crate::relations::ApprovalRule) -> Self {
        self.many(|many| many.approval = crate::relations::approval::RuleChoice::Declared(rule))
    }

    /// Nothing waits for the organization's approval: the default, said out loud.
    pub fn no_approval(self) -> Self {
        self.many(|many| many.approval = crate::relations::approval::RuleChoice::Off)
    }
}

impl<M, N, J: JoinRow> ManyPatch<'_, M, N, J> {
    /// The join row's columns the tab shows (read-only, not sortable): `.pivot((Placement::position,
    /// Placement::created_at))`. Needs `.as_tab()`.
    pub fn pivot<P: PivotColumns<J>>(self, columns: P) -> Self {
        let columns = columns.__pivot();
        self.many(|many| many.pivot = columns)
    }
}
