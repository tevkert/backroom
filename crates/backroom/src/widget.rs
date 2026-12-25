//! Dashboard widgets: typed data ([`WidgetData`]) every surface can render, visibility through
//! roles and declared reads, a scoped data path ([`WidgetQuery::data`]), and the dashboard's item
//! universe (visible widgets and dashboard metrics) resolved in layout order.

use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use jiff::civil::Date;
use laravel::model::Column;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::PanelRuntime;
use crate::board_filter::{BoardFilter, BoardFilters, Canonical, RawFilters};
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::data::{self, Buckets, CellKind, ErrorBody, ItemKind, ItemOutcome, ItemResult, Num, RecordTitlesBySlug};
pub use crate::data::{IntoWidgetData, Shape, WidgetData};
use crate::layout::{Layout, LayoutItem, Size};
use crate::metric::{Bucketing, MetricDef, Range, Window};
use crate::policy::Clause;
use crate::resource::{AggregateOp, ErasedResource, ListQuery, Sort};
use crate::security::enforce::authorize;
use crate::security::{FilterExpr, Op, can_read_field};

/// A dashboard widget. Use `#[backroom::widget]` on an `async fn` for the common case.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a widget",
    label = "expected a widget here",
    note = "put `#[backroom::widget(roles(..))]` on the `async fn` that computes it and pass the function: `.widget(widgets::open_tickets)`",
    note = "or implement `Widget` for a type of your own"
)]
pub trait Widget: Send + Sync + 'static {
    /// Stable ID (not starting with `metric:` or `governance`, without `/`).
    fn id(&self) -> &'static str;
    /// Title.
    fn title(&self) -> &'static str;
    /// One line for the MCP `widgets` tool.
    fn description(&self) -> &'static str {
        ""
    }
    /// Roles that may see the widget (at least one).
    fn allowed_roles(&self) -> &'static [&'static str];
    /// Whether the widget is for people: agents and services don't see it, whatever their roles.
    /// A widget that declares no [`reads`](Self::reads) and isn't [`unscoped`](Self::unscoped) is
    /// kept to people too, since backroom can't tell what its code queries.
    fn human_only(&self) -> bool {
        false
    }
    /// The widget writes its data in the viewer's language ([`AdminContext::t`],
    /// [`Range::compare_label_for`]), so the SPA shows it as sent, with no lookups. Its cache
    /// entries are per language.
    fn localized(&self) -> bool {
        false
    }
    /// The widget reads no resource data (runtime health, an external service's status), so agents
    /// may see it without declared [`reads`](Self::reads). The author vouches for it; direct model
    /// queries bypass the actor's scope.
    fn unscoped(&self) -> bool {
        false
    }
    /// Whether the widget reads a record it declares elsewhere (a record widget does): those
    /// columns count as declared reads.
    #[doc(hidden)]
    fn has_record_reads(&self) -> bool {
        false
    }
    /// The resource columns the widget reads through [`WidgetQuery::data`]. The widget is visible
    /// only to actors who may list each resource and read every column.
    fn reads(&self) -> Vec<Read> {
        Vec::new()
    }
    /// The card's shape (its placeholder and default size follow from it).
    fn shape(&self) -> Shape;
    /// The extension element that renders the card's body (not on a `stats` card),
    /// declared with `Extension::element` on the panel.
    fn element(&self) -> Option<&'static str> {
        None
    }
    /// The card's size.
    fn size(&self) -> Size {
        Size::default_for(self.shape())
    }
    /// The selectable ranges; empty means no range select.
    fn ranges(&self) -> &'static [Range] {
        &[]
    }
    /// The range used when none is asked for.
    fn default_range(&self) -> Option<Range> {
        self.ranges().first().copied()
    }
    /// How often the SPA refreshes the card (at least 5 s).
    fn poll(&self) -> Option<Duration> {
        None
    }
    /// The board filters the widget reads ([`WidgetQuery::filters`] holds only these).
    /// Every board that shows the widget must declare them.
    fn filters(&self) -> &'static [&'static str] {
        &[]
    }
    /// How long a board caches the widget's value (5 s to 24 h), for callers who read every
    /// source unrestricted. A cached widget's output may depend only on its query, its declared
    /// reads, and the caller's kind, ID, roles, token, read-only flag, surface and locale: never
    /// on request headers, app state or an impersonator.
    fn cache_for(&self) -> Option<Duration> {
        None
    }
    /// A stats card's capacity, 1 to 8 entries; it sizes the card before its data.
    fn stats_capacity(&self) -> Option<u8> {
        None
    }
    /// A table's row cap, 1 to 500 (50 by default); [`Scoped::rows`] asks at most this.
    fn max_rows(&self) -> u16 {
        50
    }
    /// A last say on whether `ctx`'s actor sees the widget, asked on every request
    /// after its roles and declared reads pass (and before any cached value is served). `Ok(false)`
    /// and an error both hide it. It runs on every `/schema` build and item request: keep it cheap.
    fn can_view<'a>(&'a self, _ctx: &'a AdminContext) -> BoxFuture<'a, BackroomResult<bool>> {
        Box::pin(async { Ok(true) })
    }
    /// Computes the widget's data.
    fn resolve<'a>(&'a self, ctx: &'a AdminContext, q: &'a WidgetQuery) -> BoxFuture<'a, BackroomResult<WidgetData>>;
}

/// The visual tone of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Tone {
    /// No emphasis.
    Neutral,
    /// Good.
    Positive,
    /// Waiting or in progress.
    Info,
    /// Needs attention.
    Warning,
    /// Bad.
    Critical,
}

/// One declared column of a widget's reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadColumn {
    model: TypeId,
    model_name: &'static str,
    column: &'static str,
}

impl ReadColumn {
    /// `column` of model `M`.
    pub fn of<M: 'static, T>(column: Column<M, T>) -> Self {
        Self {
            model: TypeId::of::<M>(),
            model_name: std::any::type_name::<M>().rsplit("::").next().unwrap_or("?"),
            column: column.name(),
        }
    }
}

/// The columns a widget reads of one model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Read {
    /// The model.
    pub model: TypeId,
    /// The model's name, for messages.
    pub model_name: &'static str,
    /// The columns.
    pub columns: Vec<&'static str>,
}

impl Read {
    /// Groups typed columns into one `Read` per model: `Read::group([ReadColumn::of(Order::total_cents), ..])`.
    pub fn group(columns: impl IntoIterator<Item = ReadColumn>) -> Vec<Self> {
        let mut reads: Vec<Self> = Vec::new();
        for column in columns {
            match reads.iter_mut().find(|read| read.model == column.model) {
                Some(read) => {
                    if !read.columns.contains(&column.column) {
                        read.columns.push(column.column);
                    }
                }
                None => reads.push(Self {
                    model: column.model,
                    model_name: column.model_name,
                    columns: vec![column.column],
                }),
            }
        }
        reads
    }
}

/// A declared read and the resource behind it.
#[derive(Clone)]
struct Source {
    read: Read,
    res: Arc<dyn ErasedResource>,
}

/// What a widget is asked for: its range, and its declared reads for [`data`](Self::data).
#[derive(Clone)]
#[non_exhaustive]
pub struct WidgetQuery {
    /// The range shown (the asked one or the widget's default).
    pub range: Option<Range>,
    widget: &'static str,
    sources: Arc<Vec<Source>>,
    /// The board filters the widget declares, validated.
    filters: crate::board_filter::BoardFilters,
    /// The day the request resolved its periods against.
    today: Date,
    /// The widget's row cap.
    max_rows: u16,
    /// A CSV export: every scoped read also runs in the export scope.
    export: bool,
    /// A synced list placement's list, which [`Scoped::within_list`] reads.
    list: Option<Arc<ListSync>>,
}

/// The list a synced list widget sits above: the list's model, and its rows as the full
/// list validation built them (its context, in the list's trash mode, and its membership).
pub(crate) struct ListSync {
    /// The model behind the list's resource.
    pub(crate) model: Option<TypeId>,
    /// The list's context and rows.
    pub(crate) synced: crate::metric::Synced,
}

impl std::fmt::Debug for WidgetQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WidgetQuery")
            .field("range", &self.range)
            .field("widget", &self.widget)
            .finish_non_exhaustive()
    }
}

/// `[start, end)` in UTC days, at most 730 days.
pub type Period = (Date, Date);

impl WidgetQuery {
    /// A query in `range` with no declared reads (for calling a widget directly, as tests do).
    pub fn new(range: Option<Range>) -> Self {
        Self {
            range,
            widget: "",
            sources: Arc::new(Vec::new()),
            filters: crate::board_filter::BoardFilters::default(),
            today: crate::metric::today_in(&jiff::tz::TimeZone::UTC),
            max_rows: 50,
            export: false,
            list: None,
        }
    }

    /// The same query for a CSV export (scoped reads also in the export scope).
    #[must_use]
    pub(crate) fn for_export(mut self) -> Self {
        self.export = true;
        self
    }

    /// The row cap of the widget the query is for.
    pub const fn max_rows(&self) -> u16 {
        self.max_rows
    }

    /// The range shown (`None` for a widget without ranges), for a comparison's label
    /// ([`Range::compare_label_for`]).
    pub const fn range(&self) -> Option<Range> {
        self.range
    }

    /// `[start, end)` of the range shown, as metrics compute it; always `Some` for a widget with
    /// ranges.
    pub fn period(&self) -> Option<Period> {
        self.range.and_then(|range| range.current(self.today))
    }

    /// The period before [`period`](Self::period).
    pub fn previous_period(&self) -> Option<Period> {
        self.range.and_then(|range| range.previous(self.today))
    }

    /// The board filters the widget declares in [`Widget::filters`], validated and
    /// canonical. Reading a name the widget didn't declare is a bug (a panic in debug builds).
    pub const fn filters(&self) -> &crate::board_filter::BoardFilters {
        &self.filters
    }

    /// The scoped reader over the resource behind model `M`, which the widget must declare in
    /// `reads(..)`: every call runs inside the actor's `Op::List` scope, touches only declared
    /// columns, and hands out rows projected to the declared columns the actor may read.
    pub const fn data<'a, M: 'static>(&'a self, ctx: &'a AdminContext) -> Scoped<'a, M> {
        Scoped {
            q: self,
            ctx,
            list: None,
            _model: PhantomData,
        }
    }
}

/// What a bucket aggregates (buckets never take a min or max).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BucketOp {
    /// The sum of a column.
    Sum,
    /// The average of a column's non-null values.
    Avg,
    /// How many distinct values the column holds, counted at the bucket's own grain
    /// (and over the whole period for the total).
    CountDistinct,
}

/// A typed sort for [`Scoped::rows_typed`]: `ColumnSort::desc(Order::total)`.
pub struct ColumnSort<M> {
    field: &'static str,
    descending: bool,
    _model: PhantomData<fn() -> M>,
}

impl<M> ColumnSort<M> {
    /// Ascending by `column`.
    #[must_use]
    pub const fn asc<T>(column: laravel::model::Column<M, T>) -> Self {
        Self {
            field: column.name(),
            descending: false,
            _model: PhantomData,
        }
    }

    /// Descending by `column`.
    #[must_use]
    pub const fn desc<T>(column: laravel::model::Column<M, T>) -> Self {
        Self {
            field: column.name(),
            descending: true,
            _model: PhantomData,
        }
    }

    fn into_sort(self) -> Sort {
        Sort {
            field: self.field.to_owned(),
            descending: self.descending,
            by_key: false,
        }
    }
}

/// The scoped reader of a widget over model `M` (see [`WidgetQuery::data`]).
pub struct Scoped<'a, M> {
    q: &'a WidgetQuery,
    ctx: &'a AdminContext,
    /// After [`within_list`](Scoped::within_list), the list's rows (or why they were
    /// refused, answered by the first read).
    list: Option<Result<&'a ListSync, String>>,
    _model: PhantomData<fn() -> M>,
}

/// Fails closed when the store behind `source` would ignore a filter (a period, or the widget's
/// own filter), instead of silently reading every row.
fn filterable(source: &Source) -> BackroomResult<()> {
    if source.res.store().supports_filter_expr() {
        Ok(())
    } else {
        Err(BackroomError::Unsupported("filters"))
    }
}

/// A widget author's misuse of the scoped reader: an item error, logged.
fn misuse(widget: &str, message: impl std::fmt::Display) -> BackroomError {
    data::item_bug(format!("widget `{widget}`: {message}"))
}

impl<'a, M: 'static> Scoped<'a, M> {
    /// The same reader bound to the rows of the list the widget sits above (its filters,
    /// view, search, relation terms and trash mode), in the list's context. Every read (`count`,
    /// `aggregate`, the buckets and `rows`) then reads only the list's rows; a `filter` narrows
    /// inside them. Only a synced list placement (`o.list_widget(..).sync_list()`) of the list's
    /// own model has one: anywhere else (another model, an unsynced placement, the dashboard or a
    /// page) every read is the item's bug.
    #[must_use]
    pub fn within_list(self) -> Self {
        let model = TypeId::of::<M>();
        let list = match self.q.list.as_deref() {
            None => Err(
                "`within_list()` reads a synced list placement's rows, and this placement isn't one (`o.list_widget(..).sync_list()`)"
                    .to_owned(),
            ),
            Some(sync) if sync.model != Some(model) => Err(format!(
                "`within_list()` reads the list's own model, and `{}` isn't it",
                std::any::type_name::<M>().rsplit("::").next().unwrap_or("?")
            )),
            Some(sync) => Ok(sync),
        };
        Self {
            ctx: list.as_ref().map_or(self.ctx, |sync| &sync.synced.ctx),
            list: Some(list),
            ..self
        }
    }

    /// The list's rows after [`within_list`](Self::within_list) (`None` before it), or its refusal.
    fn members(&self) -> BackroomResult<Option<&'a crate::resource::ListMembership>> {
        match &self.list {
            None => Ok(None),
            Some(Ok(sync)) => Ok(Some(&sync.synced.membership)),
            Some(Err(why)) => Err(misuse(self.q.widget, why)),
        }
    }

    fn source(&self) -> BackroomResult<&Source> {
        let model = TypeId::of::<M>();
        self.q
            .sources
            .iter()
            .find(|source| source.read.model == model)
            .ok_or_else(|| {
                misuse(
                    self.q.widget,
                    format!(
                        "it reads `{}` without declaring it in `reads(..)`",
                        std::any::type_name::<M>().rsplit("::").next().unwrap_or("?")
                    ),
                )
            })
    }

    fn declared(&self, source: &Source, column: &str) -> BackroomResult<()> {
        if source.read.columns.contains(&column) {
            Ok(())
        } else {
            Err(misuse(
                self.q.widget,
                format!(
                    "it uses `{}.{column}`, which isn't declared in `reads(..)`",
                    source.read.model_name
                ),
            ))
        }
    }

    /// The actor's list scope (and export scope, for a CSV) ANDed with `filter` (whose columns
    /// must be declared).
    async fn filter(&self, source: &Source, filter: Option<Clause<M>>) -> BackroomResult<Option<FilterExpr>> {
        // Within a list, the scope is the list's (trash-adjusted), in its membership.
        let mut scope = match self.members()? {
            Some(_) => None,
            None => authorize(source.res.as_ref(), self.ctx, Op::List).await?,
        };
        if self.q.export {
            scope = FilterExpr::and_opt(scope, authorize(source.res.as_ref(), self.ctx, Op::Export).await?);
        }
        // `Clause::all()` (or `all_of([])`) is no extra predicate.
        let filter = match filter.map(Clause::into_optional_expr).transpose() {
            Err(error) => return Err(misuse(self.q.widget, error)),
            Ok(filter) => filter.flatten(),
        };
        let filter = match filter {
            None => None,
            Some(expr) => {
                // An opaque clause can't be checked against the declared reads: refused.
                if expr.is_opaque() {
                    return Err(misuse(
                        self.q.widget,
                        "an opaque `Clause::sql` can't filter a widget's reads",
                    ));
                }
                // A relation predicate can't filter a widget's scoped reads (refused here,
                // since a widget's reads run only when it renders).
                if expr.has_related() {
                    return Err(misuse(
                        self.q.widget,
                        "a relation predicate can't filter a widget's reads; count the relation with `f.count`",
                    ));
                }
                expr.validate()?;
                for column in expr.columns() {
                    self.declared(source, column)?;
                }
                filterable(source)?;
                if expr.has_columns() && !source.res.store().supports_column_compare() {
                    return Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.store_filter")));
                }
                // A relative day resolves on the day the request resolved its periods on, which
                // the item's cache key holds.
                Some(crate::security::relative::resolve(
                    source.res.as_ref(),
                    expr,
                    self.q.today,
                    self.ctx.timezone(),
                ))
            }
        };
        Ok(FilterExpr::and_opt(scope, filter))
    }

    /// A distinct count over a JSON-stored column is a misuse (PostgreSQL has no
    /// equality on `json`).
    fn not_json(&self, source: &Source, column: &str, op: AggregateOp) -> BackroomResult<()> {
        if op == AggregateOp::CountDistinct && source.res.field(column).is_some_and(|field| field.kind.is_json()) {
            return Err(misuse(
                self.q.widget,
                format!("`{column}` is stored as JSON, so its values can't be counted distinctly"),
            ));
        }
        Ok(())
    }

    fn period(&self, period: Period) -> BackroomResult<()> {
        let days = period.0.until(period.1).map_or(0, |span| span.get_days());
        if period.0 >= period.1 || days > i32::from(crate::metric::MAX_DAYS) {
            return Err(misuse(
                self.q.widget,
                format!("the period {} to {} must be 1 to 730 days", period.0, period.1),
            ));
        }
        Ok(())
    }

    /// [`rows`](Self::rows) with typed columns and sort: the same checks (declared
    /// reads, a declared and sortable sort field, a limit of 1 to `max_rows`).
    ///
    /// # Errors
    ///
    /// As [`rows`](Self::rows).
    pub async fn rows_typed(
        &self,
        columns: impl crate::model_resource::IntoColumns<M>,
        filter: Option<Clause<M>>,
        sort: ColumnSort<M>,
        limit: u16,
    ) -> BackroomResult<Vec<ScopedRow<M>>> {
        let columns = columns.column_names();
        self.rows(&columns, filter, sort.into_sort(), limit).await
    }

    /// Rows matching `filter` within the scope.
    ///
    /// # Errors
    ///
    /// An undeclared model or column, or the store's error.
    pub async fn count(&self, filter: Option<Clause<M>>) -> BackroomResult<u64> {
        let source = self.source()?;
        let filter = self.filter(source, filter).await?;
        crate::metric::count_in(source.res.as_ref(), self.ctx, filter, self.members()?).await
    }

    /// `op` over `column` within the scope (`None` for an empty average, minimum, or maximum).
    ///
    /// # Errors
    ///
    /// An undeclared model or column, or the store's error.
    pub async fn aggregate<T>(
        &self,
        op: AggregateOp,
        column: Column<M, T>,
        filter: Option<Clause<M>>,
    ) -> BackroomResult<Option<Num>> {
        let source = self.source()?;
        self.declared(source, column.name())?;
        self.not_json(source, column.name(), op)?;
        let filter = self.filter(source, filter).await?;
        crate::metric::value_in(
            source.res.as_ref(),
            self.ctx,
            op,
            Some(column.name()),
            filter,
            self.members()?,
        )
        .await
    }

    /// Rows per bucket of `date` over `period`, with zero for empty buckets.
    ///
    /// # Errors
    ///
    /// An undeclared model or column, a period that is empty, inverted, or longer than 730 days,
    /// or the store's error.
    pub async fn count_buckets<D>(
        &self,
        date: Column<M, D>,
        bucket: Bucketing,
        period: Period,
        filter: Option<Clause<M>>,
    ) -> BackroomResult<Buckets> {
        let source = self.source()?;
        self.declared(source, date.name())?;
        self.period(period)?;
        filterable(source)?;
        let filter = self.filter(source, filter).await?;
        crate::metric::buckets_in(
            source.res.as_ref(),
            self.ctx,
            AggregateOp::Count,
            None,
            date.name(),
            bucket,
            period,
            filter,
            self.members()?,
        )
        .await
    }

    /// `op` over `column` per bucket of `date` over `period`: zero for empty sum buckets, `None`
    /// for empty average buckets. Sums stay exact.
    ///
    /// # Errors
    ///
    /// As [`count_buckets`](Self::count_buckets), and a sum too large to show exactly.
    pub async fn aggregate_buckets<T, D>(
        &self,
        op: BucketOp,
        column: Column<M, T>,
        date: Column<M, D>,
        bucket: Bucketing,
        period: Period,
        filter: Option<Clause<M>>,
    ) -> BackroomResult<Buckets> {
        let source = self.source()?;
        self.declared(source, column.name())?;
        self.declared(source, date.name())?;
        self.period(period)?;
        filterable(source)?;
        let filter = self.filter(source, filter).await?;
        let op = match op {
            BucketOp::Sum => AggregateOp::Sum,
            BucketOp::Avg => AggregateOp::Avg,
            BucketOp::CountDistinct => AggregateOp::CountDistinct,
        };
        self.not_json(source, column.name(), op)?;
        crate::metric::buckets_in(
            source.res.as_ref(),
            self.ctx,
            op,
            Some(column.name()),
            date.name(),
            bucket,
            period,
            filter,
            self.members()?,
        )
        .await
    }

    /// 1–50 rows with `columns` (all declared), sorted by a declared column, each projected to
    /// the declared columns the actor may read.
    ///
    /// # Errors
    ///
    /// An undeclared model or column, or the store's error; `Invalid` for a limit outside 1 to the
    /// widget's `max_rows`.
    pub async fn rows(
        &self,
        columns: &[&'static str],
        filter: Option<Clause<M>>,
        sort: Sort,
        limit: u16,
    ) -> BackroomResult<Vec<ScopedRow<M>>> {
        let source = self.source()?;
        // `Invalid` (a `422`), naming the numbers.
        if limit == 0 || limit > self.q.max_rows {
            return Err(BackroomError::invalid(crate::i18n::msg!(
                "error.rows_limit",
                widget = self.q.widget,
                max = self.q.max_rows,
                limit = limit
            )));
        }
        for column in columns {
            self.declared(source, column)?;
        }
        self.declared(source, &sort.field)?;
        // A field sorts by its own column, the columns its `sort_by` names and those its order
        // uses: every one must be declared, as `enforce::can_sort` requires each to be readable,
        // so a widget never orders its rows by a column it didn't declare.
        let sorted = source.res.field(&sort.field).ok_or_else(|| {
            misuse(
                self.q.widget,
                format!("it sorts by `{}`, which isn't a field", sort.field),
            )
        })?;
        for column in sorted.order_columns() {
            self.declared(source, column)?;
        }
        // A store that can't sort would hand back rows in any order: refused, never silently.
        if !source.res.store().capabilities().sortable {
            return Err(BackroomError::Unsupported("sort"));
        }
        let filter = self.filter(source, filter).await?;
        let res = source.res.as_ref();
        let list = self.members()?;
        let query = ListQuery {
            page: 1,
            per_page: u64::from(limit),
            sort: Some(sort),
            then_sort: Vec::new(),
            filter: match list {
                Some(list) => list.narrowed(filter).filter,
                None => filter,
            },
            search: list.and_then(|list| list.search.clone()),
            // One bounded page: no total, no keyset continuation.
            peek: false,
            after: None,
            group: None,
            bounds: false,
        };
        // The clause and the list's were resolved on entry; one still holding a relative day is a
        // kernel bug, refused before it reaches the store, as the metric reads refuse it.
        crate::security::relative::refuse_unresolved(query.filter.as_ref())?;
        // Within a list, the list's relation terms apply too (`list_related`).
        let page = match list {
            Some(list) => crate::security::enforce::list_store(res, self.ctx, &query, None, &list.terms).await?,
            None => res.store().list(self.ctx, query, None).await?,
        };
        let key_field = res.id_field().to_owned();
        Ok(page
            .data
            .into_iter()
            // The bound holds even when a store ignores `per_page`.
            .take(usize::from(limit))
            .map(|row| ScopedRow {
                values: project(
                    res.fields(),
                    &key_field,
                    &self.ctx.actor,
                    &source.read.columns,
                    columns,
                    row,
                ),
                key_field: key_field.clone(),
                _model: PhantomData,
            })
            .collect())
    }
}

/// Keeps only the requested columns (and the key) that are declared and that `actor` may read,
/// before any [`ScopedRow`] exists.
fn project(
    fields: &[crate::schema::FieldDef],
    key_field: &str,
    actor: &crate::context::Actor,
    declared: &[&str],
    requested: &[&str],
    row: Value,
) -> Map<String, Value> {
    let readable = |name: &str| {
        declared.contains(&name)
            && fields
                .iter()
                .find(|field| field.name == name)
                .is_some_and(|field| can_read_field(actor, field))
    };
    let keep: BTreeSet<&str> = requested
        .iter()
        .copied()
        .chain(std::iter::once(key_field))
        .filter(|name| readable(name))
        .collect();
    match row {
        Value::Object(object) => object
            .into_iter()
            .filter(|(name, _)| keep.contains(name.as_str()))
            .collect(),
        _ => Map::new(),
    }
}

/// A row from [`Scoped::rows`]: only the declared columns the actor may read.
#[derive(Clone, Debug)]
pub struct ScopedRow<M> {
    values: Map<String, Value>,
    key_field: String,
    _model: PhantomData<fn() -> M>,
}

impl<M> ScopedRow<M> {
    /// `column`'s value; `None` when it was projected away (or doesn't decode).
    pub fn get<T: DeserializeOwned>(&self, column: Column<M, T>) -> Option<T> {
        self.values
            .get(column.name())
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    }

    /// `column`'s raw value, when kept.
    pub fn value<T>(&self, column: Column<M, T>) -> Option<&Value> {
        self.values.get(column.name())
    }

    /// The record's key: `Some` only when the key column is declared and the actor may read it.
    pub fn key(&self) -> Option<Value> {
        self.values.get(&self.key_field).cloned()
    }
}

/// The resource behind `model`, when exactly one is.
pub(crate) fn resource_of(rt: &PanelRuntime, model: TypeId) -> Option<&Arc<dyn ErasedResource>> {
    let mut owners = rt
        .resources()
        .iter()
        .filter(|res| res.store().model_type() == Some(model));
    let first = owners.next()?;
    owners.next().is_none().then_some(first)
}

/// Whether agents and services may see `widget`, its roles and reads aside: it isn't human-only,
/// and it declares what it reads or vouches that it reads no resource data.
pub(crate) fn admits_agents(widget: &dyn Widget) -> bool {
    !widget.human_only() && (widget.unscoped() || widget.has_record_reads() || !widget.reads().is_empty())
}

/// Whether `ctx`'s actor may see `widget`: it holds one of the widget's roles; it's human or the
/// widget admits agents; for each declared read it may list the resource and read every column;
/// and the widget's own [`Widget::can_view`] agrees. Checked on every request, before
/// any cached value.
pub async fn visible(rt: &PanelRuntime, ctx: &AdminContext, widget: &dyn Widget) -> bool {
    if !(ctx.actor.is_human() || admits_agents(widget))
        || !widget.allowed_roles().iter().any(|role| ctx.actor.has_role(role))
    {
        return false;
    }
    for read in widget.reads() {
        let Some(res) = resource_of(rt, read.model) else {
            return false;
        };
        if authorize(res.as_ref(), ctx, Op::List).await.is_err() {
            return false;
        }
        let readable = read
            .columns
            .iter()
            .all(|column| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field)));
        if !readable {
            return false;
        }
    }
    // An inspect snapshot asks with the concrete actor, as a resource's hooks do.
    let asked = ctx.concrete();
    match widget.can_view(&asked).await {
        Ok(allowed) => allowed,
        Err(error) => {
            tracing::warn!(widget = widget.id(), %error, "backroom: a widget's can_view failed; hiding it");
            false
        }
    }
}

/// Why `widget` can't be registered, checked at boot.
pub(crate) fn invalid(rt: &PanelRuntime, widget: &dyn Widget) -> Option<String> {
    let id = widget.id();
    if id.is_empty() || id.starts_with("metric:") || id.starts_with("governance") || id.contains('/') {
        return Some("the id is empty, starts with `metric:` or `governance`, or contains `/`".to_owned());
    }
    if widget.allowed_roles().is_empty() {
        return Some("it has no roles, so nobody could see it; give it `roles(..)`".to_owned());
    }
    let ranges = widget.ranges();
    if ranges.contains(&Range::All) {
        return Some("`ranges` can't contain `All` (a widget computes a period)".to_owned());
    }
    if let Some(range) = ranges
        .iter()
        .find(|range| matches!(range, Range::Days(days) if !(1..=crate::metric::MAX_DAYS).contains(days)))
    {
        return Some(format!("the range `{}` must be 1 to 730 days", range.wire()));
    }
    let mut seen = Vec::new();
    for range in ranges {
        if seen.contains(range) {
            return Some(format!("the range `{}` is listed twice", range.wire()));
        }
        seen.push(*range);
    }
    match widget.default_range() {
        Some(range) if !ranges.contains(&range) => {
            return Some(format!("the default range `{}` isn't one of its ranges", range.wire()));
        }
        None if !ranges.is_empty() => return Some("a widget with ranges needs a default range".to_owned()),
        _ => {}
    }
    if widget.poll().is_some_and(|poll| poll < Duration::from_secs(5)) {
        return Some("`poll` must be at least 5 seconds".to_owned());
    }
    if !(1..=500).contains(&widget.max_rows()) {
        return Some("max_rows must be 1..=500".to_owned());
    }
    let names = widget.filters();
    for (index, name) in names.iter().enumerate() {
        if names[..index].contains(name) {
            return Some(format!("it reads the filter `{name}` twice"));
        }
    }
    if let Some(cache_for) = widget.cache_for() {
        if !(crate::item_cache::MIN..=crate::item_cache::MAX).contains(&cache_for) {
            return Some("`cache_for` takes 5 seconds to 24 hours".to_owned());
        }
        if widget.poll().is_some_and(|poll| poll < cache_for) {
            return Some("`poll` can't be shorter than `cache_for`".to_owned());
        }
    }
    match widget.stats_capacity() {
        Some(capacity) if !(1..=8).contains(&capacity) => {
            return Some("`stats` takes 1 to 8 entries".to_owned());
        }
        Some(_) if widget.shape() != Shape::Stats => return Some("only a stats card declares `stats`".to_owned()),
        Some(_) if !widget.size().is_inferred() => {
            return Some("a stats card's size follows its capacity; drop `size`".to_owned());
        }
        None if widget.shape() == Shape::Stats => return Some("a stats card declares `stats = n`".to_owned()),
        _ => {}
    }
    let reads = widget.reads();
    if widget.human_only() && widget.unscoped() {
        return Some(
            "`human_only` and `unscoped` contradict each other: `unscoped` only tells agents they may see it; keep one"
                .to_owned(),
        );
    }
    for read in reads {
        let owners: Vec<_> = rt
            .resources()
            .iter()
            .filter(|res| res.store().model_type() == Some(read.model))
            .collect();
        let res = match owners.as_slice() {
            [res] => res,
            [] => {
                return Some(format!(
                    "it reads `{}`, which no resource is backed by",
                    read.model_name
                ));
            }
            several => {
                let slugs: Vec<String> = several.iter().map(|res| format!("`{}`", res.slug())).collect();
                return Some(format!(
                    "it reads `{}`, which backs {}; a widget's reads need exactly one resource",
                    read.model_name,
                    slugs.join(" and ")
                ));
            }
        };
        for column in &read.columns {
            match res.field(column) {
                None => return Some(format!("it reads `{}.{column}`, which isn't a field", read.model_name)),
                Some(field) if field.is_write_only() || field.redact_in_audit => {
                    return Some(format!(
                        "it reads `{}.{column}`, which is write-only or redacted",
                        read.model_name
                    ));
                }
                // A widget row never carries a storage key.
                Some(field) if matches!(field.kind, crate::schema::FieldType::File(_)) => {
                    return Some(format!(
                        "it reads the file field `{}.{column}`; a widget never receives a storage key",
                        read.model_name
                    ));
                }
                Some(_) => {}
            }
        }
    }
    None
}

/// An item of the dashboard universe, visible to the actor.
enum Item<'a> {
    Widget(&'a dyn Widget),
    Metric {
        res: &'a dyn ErasedResource,
        def: &'a MetricDef,
        scope: Option<FilterExpr>,
        /// The filters of the board it's placed on (they decide its active bindings).
        filters: &'a [BoardFilter],
    },
}

impl<'a> Item<'a> {
    fn id(&self) -> String {
        match self {
            Self::Widget(widget) => widget.id().to_owned(),
            Self::Metric { res, def, .. } => format!("metric:{}:{}", res.slug(), def.name),
        }
    }

    /// The ranges offered; none for a metric whose period comes from a dates filter.
    fn ranges(&self) -> Vec<Range> {
        match self {
            Self::Widget(widget) => widget.ranges().to_vec(),
            Self::Metric { .. } if self.dates_bound().is_some() => Vec::new(),
            Self::Metric { def, .. } => def.ranges.clone(),
        }
    }

    fn default_range(&self) -> Option<Range> {
        match self {
            Self::Widget(widget) => widget.default_range(),
            Self::Metric { def, .. } => Some(def.default_range),
        }
    }

    /// The board filters the item reads: a widget's declared names, a metric's active
    /// bindings.
    fn filter_names(&self) -> Vec<&'a str> {
        match self {
            Self::Widget(widget) => widget.filters().to_vec(),
            Self::Metric { def, filters, .. } => {
                let mut names: Vec<&'a str> = crate::metric::active_selects(def, filters)
                    .map(|(name, _)| name)
                    .collect();
                names.extend(crate::metric::active_dates(def, filters));
                names
            }
        }
    }

    /// A metric's active dates binding.
    fn dates_bound(&self) -> Option<&'a str> {
        match self {
            Self::Widget(_) => None,
            Self::Metric { def, filters, .. } => crate::metric::active_dates(def, filters),
        }
    }

    /// How long the item may be cached on a board.
    fn cache_for(&self) -> Option<Duration> {
        match self {
            Self::Widget(widget) => widget.cache_for(),
            Self::Metric { def, .. } => def.cache_for,
        }
    }
}

// --- Boards. The dashboard is one board; a page has its own, never the dashboard's.

/// A board: a resolved layout and the widgets its `LayoutItem::Widget` indexes point into.
#[derive(Clone, Copy)]
pub(crate) struct Board<'a> {
    pub(crate) layout: &'a Layout,
    pub(crate) widgets: &'a [Arc<dyn Widget>],
    /// The board's filters (a page's are page-wide).
    pub(crate) filters: &'a [crate::board_filter::BoardFilter],
    /// `dashboard` or `page:{id}`, the board in a cache key.
    pub(crate) key: &'a str,
}

impl<'a> Board<'a> {
    /// The dashboard's board.
    pub(crate) fn dashboard(rt: &'a PanelRuntime) -> Self {
        Self {
            layout: rt.layout(),
            widgets: rt.widgets(),
            filters: &rt.layout().filters,
            key: "dashboard",
        }
    }
}

/// The items of `boards` `ctx`'s actor may see, in layout order (governance excluded). A metric
/// resource whose visibility check errors fails the call, or with `fail_closed` (the
/// filter projection) counts as not visible.
async fn universe<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
    only: Option<&[String]>,
    fail_closed: bool,
) -> BackroomResult<Vec<Item<'a>>> {
    let wanted = |id: &str| only.is_none_or(|ids| ids.iter().any(|wanted| wanted == id));
    let mut items = Vec::new();
    let mut scopes: BTreeMap<String, (Option<FilterExpr>, Vec<&'a MetricDef>)> = BTreeMap::new();
    let placed: Vec<(Board<'a>, &'a LayoutItem)> = boards
        .iter()
        .flat_map(|board| board.layout.items.iter().map(|item| (*board, item)))
        .collect();
    for (board, item) in placed {
        match item {
            LayoutItem::Governance => {}
            LayoutItem::Widget { index, .. } => {
                let widget = board.widgets[*index].as_ref();
                if wanted(widget.id()) && visible(rt, ctx, widget).await {
                    items.push(Item::Widget(widget));
                }
            }
            LayoutItem::Metric { slug, name, .. } => {
                let Some(res) = rt.resource(slug).filter(|_| wanted(&format!("metric:{slug}:{name}"))) else {
                    continue;
                };
                if !scopes.contains_key(slug) {
                    let visible = match crate::metric::visible_scoped(res.as_ref(), ctx).await {
                        Ok(visible) => visible,
                        Err(_) if fail_closed => (None, Vec::new()),
                        Err(error) => return Err(error),
                    };
                    scopes.insert(slug.clone(), visible);
                }
                let (scope, defs) = &scopes[slug];
                if let Some(def) = defs.iter().find(|def| def.name == *name)
                    && crate::metric::bindings_readable(res.as_ref(), ctx, def, board.filters)
                {
                    items.push(Item::Metric {
                        res: res.as_ref(),
                        def,
                        scope: scope.clone(),
                        filters: board.filters,
                    });
                }
            }
        }
    }
    Ok(items)
}

// --- The filter gate, and the cache.

/// What a board request asks for beyond its items.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ask<'r> {
    /// `range`.
    pub(crate) range: Option<&'r str>,
    /// `filter[name]` (API) or `filters` (MCP), unvalidated.
    pub(crate) filters: RawFilters,
    /// `fresh`: recompute one item and refill its cache entry.
    pub(crate) fresh: bool,
    /// A malformed filter or `fresh`, answered only after the board's and the requested items'
    /// visibility, so a hidden page or item stays a `404` whatever was sent.
    pub(crate) malformed: Option<BackroomError>,
    /// A `range` that isn't a string (MCP), answered where a bad range is: after the filter gate.
    pub(crate) bad_range: Option<BackroomError>,
    /// A CSV export: the export gate first, then scoped reads under `List ∩ Export`,
    /// never through the cache.
    pub(crate) export: bool,
}

/// What the gate settled for one request.
struct Pass<'r> {
    /// The day every period resolves against, sampled once.
    today: Date,
    /// The validated filters the actor can see.
    filters: BoardFilters,
    /// The board, for the cache key.
    board: &'r str,
    fresh: bool,
    /// A CSV export (no cache, reads in the export scope).
    export: bool,
    /// A list widget's placement (`None` on a board).
    list: Option<ListPass>,
}

/// How a list widget is placed on its list for one request.
pub(crate) struct ListPass {
    /// `.sync_list()`: in the cache key as `l`, so a synced and an unsynced placement of one
    /// widget never share an entry.
    pub(crate) synced: bool,
    /// A synced placement's list (what `within_list()` reads).
    pub(crate) sync: Option<Arc<ListSync>>,
    /// A synced item whose list has an active predicate (a filter, view, search or trash
    /// mode) bypasses the cache.
    pub(crate) bypass: bool,
}

/// The filters of `boards` (a page's sections share the page's).
fn declared<'a>(boards: &[Board<'a>]) -> &'a [BoardFilter] {
    boards.first().map_or(&[], |board| board.filters)
}

/// The board gate's filter checks: the filters the actor can see (those read by at least one item it
/// can see on the board, computed board-wide and failing closed), then the values checked
/// against them.
async fn gate<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
    ask: &Ask<'_>,
    today: Date,
) -> BackroomResult<BoardFilters> {
    if let Some(error) = &ask.malformed {
        return Err(error.clone());
    }
    let declared = declared(boards);
    // The names some item the actor may see reads: a request's filters are checked against
    // them, and a default's provider runs only for one of them.
    let provided_default = declared
        .iter()
        .any(|filter| filter.dynamic.is_some() && filter.default.is_some());
    let read: Option<BTreeSet<String>> = if ask.filters.is_empty() && !provided_default {
        None
    } else {
        let all = universe(rt, ctx, boards, None, true).await?;
        Some(all.iter().flat_map(Item::filter_names).map(str::to_owned).collect())
    };
    let readable = |filter: &BoardFilter| read.as_ref().is_some_and(|read| read.contains(filter.name()));
    let visible: Vec<&BoardFilter> = if ask.filters.is_empty() {
        // Only defaults apply, and an item gets only the names it reads.
        declared.iter().collect()
    } else {
        declared.iter().filter(|filter| readable(filter)).collect()
    };
    // The providers of the visible filters the request sets, or whose default applies
    // to an item the actor sees, once each (a hidden filter's provider never runs).
    for filter in &visible {
        let set = ask.filters.0.contains_key(filter.name());
        let defaulted = !set && filter.dynamic.is_some() && filter.default.is_some() && readable(filter);
        if set || defaulted {
            crate::board_filter::resolve_options(ctx, filter).await?;
        }
    }
    crate::board_filter::validate(&ask.filters, &visible, today, rt.timezone(), &|filter| {
        crate::board_filter::offered(ctx, filter)
    })
}

/// The options of the board filter `name` on `boards` for `ctx`'s actor, searched by
/// `q` (labels), at most `limit` (1–200). `404` unless the filter is among the viewer's visible
/// filters (one some item they may see reads) and has a provider; the provider runs only then.
///
/// # Errors
///
/// `404` as above, or the provider's error.
pub(crate) async fn filter_options<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
    name: &str,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<crate::provider::Offered>> {
    let visible = visible_filters(rt, ctx, boards).await;
    let filter = visible
        .into_iter()
        .find(|filter| filter.name() == name && filter.dynamic.is_some())
        .ok_or(BackroomError::NotFound)?;
    let choices = crate::board_filter::resolve_options(ctx, filter)
        .await?
        .ok_or(BackroomError::NotFound)?;
    let limit = usize::try_from(limit.clamp(1, crate::provider::MAX_CHOICES as u64)).unwrap_or(20);
    Ok(crate::provider::searched(&choices, q, limit))
}

/// The filters the actor can see on `boards` (the manifest's projection, failing closed).
pub(crate) async fn visible_filters<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
) -> Vec<&'a BoardFilter> {
    let declared = declared(boards);
    if declared.is_empty() {
        return Vec::new();
    }
    let all = universe(rt, ctx, boards, None, true).await.unwrap_or_default();
    let read: BTreeSet<&str> = all.iter().flat_map(Item::filter_names).collect();
    declared.iter().filter(|filter| read.contains(filter.name())).collect()
}

/// Whether `item` may use the cache for `ctx`: it declares a cache, the caller isn't viewing
/// as someone, and every source is unrestricted for the caller.
async fn cacheable(rt: &PanelRuntime, ctx: &AdminContext, item: &Item<'_>) -> Option<Duration> {
    let ttl = item.cache_for()?;
    if ctx.impersonating().is_some() {
        return None;
    }
    match item {
        Item::Metric { scope, .. } => scope.is_none().then_some(ttl),
        Item::Widget(widget) => {
            for read in widget.reads() {
                let res = resource_of(rt, read.model)?;
                if !matches!(authorize(res.as_ref(), ctx, Op::List).await, Ok(None)) {
                    return None;
                }
            }
            Some(ttl)
        }
    }
}

/// The cache key of `item` for this request.
fn cache_key(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    item: &Item<'_>,
    pass: &Pass<'_>,
    values: &BoardFilters,
    (range, period, previous): (Option<Range>, Option<Period>, Option<Period>),
    hour: Option<i64>,
) -> String {
    // On the panel's id (names needn't be unique).
    let mut key = crate::item_cache::Key::new(rt.id(), pass.board, &item.id());
    match item {
        Item::Widget(widget) => {
            for read in widget.reads() {
                let slug = resource_of(rt, read.model).map_or("", |res| res.slug());
                key.text(b'R', slug).list(b'C', &read.columns);
            }
            key.opt(b'N', widget.stats_capacity().map(|n| n.to_string()).as_deref());
            key.text(b'M', &widget.max_rows().to_string());
            // A localized widget's data is in the viewer's catalog (the locale is in
            // every key, through `caller`).
            if widget.localized() {
                key.opt(b'L', ctx.catalog_hash());
            }
        }
        Item::Metric { res, def, filters, .. } => {
            key.text(b'R', res.slug()).list(b'C', &def.columns());
            // The active bindings (filter → column), so a rebinding never reads an older entry.
            for (name, column) in crate::metric::active_selects(def, filters) {
                key.text(b'B', name).text(b'b', column);
            }
            key.opt(b'D', crate::metric::active_dates(def, filters));
        }
    }
    key.list(b'F', &item.filter_names());
    // A list placement says whether it's synced.
    if let Some(list) = &pass.list {
        key.text(b'l', if list.synced { "1" } else { "0" });
    }
    let day = |period: Option<Period>| period.map(|(start, end)| format!("{start}..{end}"));
    // The clock, so a panel's new zone never serves an older bucket.
    key.text(b'z', ctx.timezone_name())
        .text(b'd', &pass.today.to_string())
        .opt(b'g', range.map(Range::wire).as_deref())
        .opt(b'c', day(period).as_deref())
        .opt(b'e', day(previous).as_deref());
    // An hourly trend's header figures leave out the running hour, so they last an hour. (Other
    // items' keys stay as they were.)
    if let Some(hour) = hour {
        key.text(b'h', &hour.to_string());
    }
    for (name, value) in values.entries() {
        key.text(b'n', name);
        match value {
            Canonical::Period(start, end) => key.text(b'P', &format!("{start}..{end}")),
            Canonical::Values(values) => key.list(b'V', values),
            Canonical::None => key.opt(b'0', None),
        };
    }
    key.caller(ctx).finish()
}

/// Boot checks of the boards `name` names (the dashboard's, or a page's sections, which share
/// its filters): the filters themselves, every widget's declared names, every metric binding (each
/// item's first problem), then, when none of those failed, that each filter is read and that a
/// cached item has a store that keeps values. (A misspelled or unbound filter is also unread, so
/// those two wait for a clean board.)
pub(crate) fn invalid_boards(
    rt: &PanelRuntime,
    name: &str,
    filters: &[BoardFilter],
    boards: &[Board<'_>],
    discarding_store: bool,
) -> Vec<String> {
    // The declared filters themselves, so a page with no board block is checked too.
    let mut problems = crate::board_filter::check_board(name, filters);
    let mut read: BTreeSet<&str> = BTreeSet::new();
    let mut cached = false;
    for board in boards {
        for item in &board.layout.items {
            match item {
                LayoutItem::Governance => {}
                LayoutItem::Widget { index, .. } => {
                    let widget = board.widgets[*index].as_ref();
                    if let Some(wanted) = widget
                        .filters()
                        .iter()
                        .find(|wanted| !filters.iter().any(|filter| filter.name() == **wanted))
                    {
                        problems.push(format!(
                            "{name}: widget `{}` reads the filter `{wanted}`, which the board doesn't declare",
                            widget.id()
                        ));
                    }
                    read.extend(widget.filters().iter().copied());
                    cached |= widget.cache_for().is_some();
                }
                LayoutItem::Metric { slug, name: metric, .. } => {
                    let Some(res) = rt.resource(slug) else { continue };
                    let Some(def) = res.metrics().iter().find(|def| def.name == *metric) else {
                        continue;
                    };
                    if let Some(problem) = crate::metric::invalid_bindings(res.as_ref(), def, filters) {
                        problems.push(format!("{name}: metric `{metric}` of `{slug}`: {problem}"));
                        continue;
                    }
                    read.extend(crate::metric::active_selects(def, filters).map(|(name, _)| name));
                    read.extend(crate::metric::active_dates(def, filters));
                    cached |= def.cache_for.is_some();
                }
            }
        }
    }
    if !problems.is_empty() {
        return problems;
    }
    for unread in filters.iter().filter(|filter| !read.contains(filter.name())) {
        problems.push(format!(
            "{name}: no item reads the filter `{}` (check each widget's `filters(..)` and each metric's bindings)",
            unread.name()
        ));
    }
    if cached && discarding_store {
        problems.push(format!(
            "{name}: an item declares `cache_for`, but the default cache store discards values"
        ));
    }
    problems
}

/// One line of the MCP `widgets` tool's description: `id: title — description (ranges …;
/// refreshes every 30 s)`. Static strings from code, never row data.
pub(crate) async fn catalog(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Vec<String>> {
    catalog_in(rt, ctx, &[Board::dashboard(rt)]).await
}

/// [`catalog`] over `boards` (a page's).
pub(crate) async fn catalog_in<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
) -> BackroomResult<Vec<String>> {
    let items = universe(rt, ctx, boards, None, false).await?;
    Ok(items
        .iter()
        .map(|item| {
            let (title, description, poll) = match item {
                Item::Widget(widget) => (
                    widget.title().to_owned(),
                    widget.description().to_owned(),
                    widget.poll(),
                ),
                Item::Metric { res, def, .. } => (
                    def.label.clone(),
                    format!("a metric of {}", res.plural_label()),
                    def.poll,
                ),
            };
            // As the manifest polls it: no faster than its cache.
            let poll = cached_poll(
                poll.or(boards.first().and_then(|board| board.layout.poll)),
                item.cache_for(),
            );
            let mut line = format!("{}: {title}", item.id());
            if !description.is_empty() {
                line.push_str(&format!(" — {description}"));
            }
            let ranges: Vec<String> = item.ranges().iter().map(|range| range.wire()).collect();
            let mut notes = Vec::new();
            if !ranges.is_empty() {
                notes.push(format!("ranges {}", ranges.join(", ")));
            }
            // The board filters it reads.
            let filters = item.filter_names();
            if !filters.is_empty() {
                notes.push(format!("filters {}", filters.join(", ")));
            }
            if let Some(poll) = poll {
                notes.push(format!("refreshes every {} s", poll.as_secs()));
            }
            if !notes.is_empty() {
                line.push_str(&format!(" ({})", notes.join("; ")));
            }
            line
        })
        .collect())
}

/// The query a widget gets for `range`, outside a board (no filters, today's periods).
pub(crate) fn query(rt: &PanelRuntime, widget: &dyn Widget, range: Option<Range>) -> WidgetQuery {
    query_on(rt, widget, range, BoardFilters::default(), crate::metric::today(rt))
}

/// The query a widget gets on a board: `range`, the filters it declares, and the request's day.
fn query_on(
    rt: &PanelRuntime,
    widget: &dyn Widget,
    range: Option<Range>,
    filters: BoardFilters,
    today: Date,
) -> WidgetQuery {
    let sources = widget
        .reads()
        .into_iter()
        .filter_map(|read| {
            resource_of(rt, read.model).map(|res| Source {
                read,
                res: Arc::clone(res),
            })
        })
        .collect();
    WidgetQuery {
        range,
        widget: widget.id(),
        sources: Arc::new(sources),
        filters,
        today,
        max_rows: widget.max_rows(),
        export: false,
        list: None,
    }
}

async fn resolve_widget(ctx: &AdminContext, widget: &dyn Widget, q: &WidgetQuery) -> BackroomResult<WidgetData> {
    let data = widget
        .resolve(ctx, q)
        .await?
        .checked_with_cap(widget.shape(), usize::from(widget.max_rows()))?;
    // The capacity sized the card before its data came.
    if let (WidgetData::Stats(stats), Some(capacity)) = (&data, widget.stats_capacity())
        && stats.stats.len() > usize::from(capacity)
    {
        return Err(data::item_bug(format!(
            "returned {} stats, but its capacity is {capacity}",
            stats.stats.len()
        )));
    }
    Ok(data)
}

pub(crate) fn widget_envelope(
    widget: &dyn Widget,
    range: Option<Range>,
    period: Option<Period>,
    outcome: ItemOutcome,
    timezone: &str,
) -> ItemResult {
    ItemResult {
        id: widget.id().to_owned(),
        kind: ItemKind::Widget,
        title: widget.title().to_owned(),
        resource: None,
        metric: None,
        tab: None,
        range,
        ranges: widget.ranges().to_vec(),
        period: period.and_then(|period| data::ItemPeriod::of(period, timezone)),
        computed_at: data::now(),
        cached: false,
        outcome,
        actors: None,
        records: None,
        localized: widget.localized(),
    }
}

/// Resolves `item` in `range` with the filters it reads; its failure is its envelope's error. A
/// cacheable item reads its entry first (unless `fresh`) and stores what it computes.
async fn resolve_item(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    item: &Item<'_>,
    range: Option<Range>,
    pass: &Pass<'_>,
) -> ItemResult {
    let values = pass.filters.only(&item.filter_names());
    let error = |error: BackroomError| ItemOutcome::Error(ErrorBody::of(&error, &ctx.trace_id));
    let ttl = cacheable(rt, ctx, item).await;
    match item {
        Item::Widget(widget) => {
            let mut q = query_on(rt, *widget, range, values.clone(), pass.today);
            if pass.export {
                q = q.for_export();
            }
            if let Some(list) = &pass.list {
                q.list.clone_from(&list.sync);
            }
            let mut result = widget_envelope(*widget, range, q.period(), pending(), ctx.timezone_name());
            let bypass = pass.export || pass.list.as_ref().is_some_and(|list| list.bypass);
            let key = ttl.filter(|_| !bypass).map(|ttl| {
                (
                    cache_key(
                        rt,
                        ctx,
                        item,
                        pass,
                        &values,
                        (range, q.period(), q.previous_period()),
                        None,
                    ),
                    ttl,
                )
            });
            if hit(&key, pass, &mut result).await {
                return result;
            }
            result.outcome = match resolve_widget(ctx, *widget, &q).await {
                Ok(data) => ItemOutcome::Data(data),
                Err(failure) => error(failure),
            };
            store(&key, &result).await;
            result
        }
        Item::Metric {
            res,
            def,
            scope,
            filters,
        } => {
            let window = match item.dates_bound() {
                Some(name) => match values.period(name) {
                    Some(period) => Window::bound(period, pass.today),
                    None => Window::cleared(def.default_range, pass.today),
                },
                None => Window::of(range.unwrap_or(def.default_range), pass.today),
            };
            let mut result = crate::metric::envelope(*res, def, &window, pending(), ctx.timezone_name());
            let key = ttl.map(|ttl| {
                (
                    cache_key(
                        rt,
                        ctx,
                        item,
                        pass,
                        &values,
                        (window.range, window.current, window.previous),
                        window.summary_hour(def),
                    ),
                    ttl,
                )
            });
            if hit(&key, pass, &mut result).await {
                return result;
            }
            let computed = async {
                let bound = crate::metric::bound_conditions(*res, def, filters, &values)?;
                crate::metric::compute(*res, ctx, def, &window, FilterExpr::and_opt(scope.clone(), bound)).await
            };
            result.outcome = match computed.await {
                Ok(data) => ItemOutcome::Data(data),
                Err(failure) => error(failure),
            };
            store(&key, &result).await;
            result
        }
    }
}

/// A list widget's item, on the board `board` (`list:{slug}`): its cache entry and key as
/// any widget's (with `l`), unless `list` bypasses the cache; `within_list()` reads `list.sync`.
pub(crate) async fn resolve_list_item(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    widget: &dyn Widget,
    range: Option<Range>,
    (board, today, fresh): (&str, Date, bool),
    list: ListPass,
) -> ItemResult {
    let pass = Pass {
        today,
        filters: BoardFilters::default(),
        board,
        fresh,
        export: false,
        list: Some(list),
    };
    resolve_item(rt, ctx, &Item::Widget(widget), range, &pass).await
}

/// The outcome an envelope holds until its item is computed.
fn pending() -> ItemOutcome {
    ItemOutcome::Data(WidgetData::KeyValue(crate::data::KeyValueData::default()))
}

/// Fills `result` from the cache entry under `key`, unless the request is `fresh`.
async fn hit(key: &Option<(String, Duration)>, pass: &Pass<'_>, result: &mut ItemResult) -> bool {
    let Some((key, _)) = key else { return false };
    if pass.fresh {
        return false;
    }
    let Some((computed_at, data)) = crate::item_cache::read(key).await else {
        return false;
    };
    result.computed_at = computed_at;
    result.outcome = ItemOutcome::Data(data);
    result.cached = true;
    true
}

/// Stores `result`'s data (never an error) under `key`.
async fn store(key: &Option<(String, Duration)>, result: &ItemResult) {
    if let (Some((key, ttl)), ItemOutcome::Data(data)) = (key, &result.outcome) {
        crate::item_cache::write(key, &result.computed_at, data, *ttl).await;
    }
}

/// One item of the universe (widgets and dashboard metrics), by ID.
///
/// # Errors
///
/// `404` for an unknown or hidden ID (before the range is looked at), `422` for a range that
/// doesn't parse, that the item doesn't offer, or on an item without ranges. After those, the
/// item's own failure is its envelope's `error` (as in [`resolve_all`]); the HTTP route answers
/// it with the error's status.
pub async fn resolve_one(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    range: Option<&str>,
) -> BackroomResult<ItemResult> {
    let ask = Ask {
        range,
        ..Ask::default()
    };
    resolve_one_in(rt, ctx, &[Board::dashboard(rt)], id, &ask).await
}

/// [`resolve_one`] over `boards` (a page's), with the filters and `fresh`.
pub(crate) async fn resolve_one_in<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
    id: &str,
    ask: &Ask<'_>,
) -> BackroomResult<ItemResult> {
    let today = crate::metric::today(rt);
    let items = universe(rt, ctx, boards, Some(std::slice::from_ref(&id.to_owned())), false).await?;
    let item = items
        .iter()
        .find(|item| item.id() == id)
        .ok_or(BackroomError::NotFound)?;
    if ask.export {
        let Item::Widget(widget) = item else {
            return Err(export_unavailable());
        };
        export_gate(rt, ctx, *widget, None).await?;
    }
    let filters = gate(rt, ctx, boards, ask, today).await?;
    if let Some(error) = &ask.bad_range {
        return Err(error.clone());
    }
    let asked = crate::metric::parse_range(ask.range)?;
    let ranges = item.ranges();
    let range = match asked {
        None => item.default_range(),
        Some(_) if item.dates_bound().is_some() => {
            return Err(BackroomError::invalid_field(
                "range",
                crate::i18n::msg!("board_filter.range_bound"),
            ));
        }
        Some(_) if ranges.is_empty() => {
            return Err(BackroomError::invalid_field(
                "range",
                crate::i18n::msg!("item.no_ranges"),
            ));
        }
        Some(range) if ranges.contains(&range) => Some(range),
        Some(_) => {
            return Err(BackroomError::invalid_field(
                "range",
                crate::i18n::msg!("item.range_not_offered"),
            ));
        }
    };
    let pass = Pass {
        today,
        filters,
        board: boards.first().map_or("dashboard", |board| board.key),
        fresh: ask.fresh,
        export: ask.export,
        list: None,
    };
    let mut result = resolve_item(rt, ctx, item, range, &pass).await;
    side_maps_for(rt, ctx, std::slice::from_mut(&mut result), ask.export).await;
    Ok(result)
}

/// The CSV of an exported table item: a header line of column labels, the rows, then
/// the totals line. `None` when the item failed or isn't a table that opted into CSV.
pub(crate) fn table_csv(result: &ItemResult) -> Option<(String, usize)> {
    let WidgetData::Table(table) = result.data()? else {
        return None;
    };
    if !table.export_csv {
        return None;
    }
    let mut out =
        crate::security::enforce::csv_line(table.columns.iter().map(|column| Value::String(column.label.clone())));
    for row in table.rows.iter().chain(table.totals.as_ref()) {
        out.push_str(&csv_cells(&table.columns, row, result.records.as_ref()));
    }
    Some((out, table.rows.len()))
}

/// One CSV line of table cells: the one place a cell's CSV text is decided. A `Number` or
/// `Delta` cell holding a number is written as is (no formula prefix on `-42.5`); every other
/// cell goes through `csv_line`'s neutralization.
pub(crate) fn csv_cells(columns: &[data::TableColumn], row: &[Value], records: Option<&RecordTitlesBySlug>) -> String {
    use crate::security::enforce::csv_field;
    let cells: Vec<String> = columns
        .iter()
        .zip(row)
        .map(|(column, value)| match (&column.cell, value) {
            (_, Value::Null) => String::new(),
            (CellKind::Number { .. } | CellKind::Delta { .. }, value) if Num::from_json(value).is_some() => {
                match value {
                    // A decimal's text: digits, sign and point only, never quoted.
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                }
            }
            (CellKind::Actor, value) => match serde_json::from_value::<data::ActorRef>(value.clone()) {
                Ok(actor) => csv_field(Value::String(format!("{}:{}", actor.kind.as_str(), actor.id))),
                Err(_) => String::new(),
            },
            (CellKind::Link, value) => match serde_json::from_value::<data::LinkCell>(value.clone()) {
                Ok(link) => csv_field(Value::String(link.href)),
                Err(_) => String::new(),
            },
            (CellKind::Record { resource }, value) => {
                let key = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                let title = records
                    .and_then(|records| records.get(resource))
                    .and_then(|titles| titles.get(&key))
                    .and_then(|found| found.title.clone());
                csv_field(Value::String(title.unwrap_or(key)))
            }
            (_, value) => csv_field(value.clone()),
        })
        .collect();
    format!("{}\n", cells.join(","))
}

/// The `400` of a CSV asked of an item that isn't an exportable table.
/// The CSV of an exported item (`ask.export` resolved it), audited (`widget.exported`) before it
/// is handed out, on every surface alike: a result that isn't a table with `export_csv` is `400`.
///
/// # Errors
///
/// `400` as above, or the audit row's failure.
pub(crate) async fn export_table(
    ctx: &AdminContext,
    data: &ItemResult,
    resource: Option<&str>,
    page: Option<&str>,
) -> BackroomResult<String> {
    let (body, rows) = table_csv(data).ok_or_else(export_unavailable)?;
    let mut after = json!({ "item": data.id, "format": "csv", "rows": rows });
    if let Some(page) = page {
        after["page"] = json!(page);
    }
    let mut entry = crate::audit::AuditEntry::new("widget.exported", crate::audit::Outcome::Ok).after(after);
    if let Some(resource) = resource {
        entry = entry.resource(resource);
    }
    crate::audit::record(ctx, entry).await?;
    Ok(body)
}

pub(crate) fn export_unavailable() -> BackroomError {
    BackroomError::BadRequest(crate::i18n::msg!("error.export_unavailable"))
}

/// The export gate after the item's own visibility: a table-shaped widget, no export
/// while viewing as someone, and `Op::Export` on every resource it reads and on a record
/// widget's `parent` (a `Deny` is `403`).
///
/// # Errors
///
/// `400` for another shape, `403` as above.
pub(crate) async fn export_gate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    widget: &dyn Widget,
    parent: Option<&dyn ErasedResource>,
) -> BackroomResult<()> {
    if widget.shape() != Shape::Table {
        return Err(export_unavailable());
    }
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    for read in widget.reads() {
        // A read of an unregistered model never passes a boot check; failing closed anyway.
        let res = resource_of(rt, read.model).ok_or_else(BackroomError::forbidden)?;
        authorize(res.as_ref(), ctx, Op::Export).await?;
    }
    if let Some(parent) = parent {
        authorize(parent, ctx, Op::Export).await?;
    }
    Ok(())
}

/// The items of the universe `ids` names (every visible one without `ids`), in layout order,
/// resolved four at a time. One item's failure is that item's error.
///
/// # Errors
///
/// `422` for an empty `ids`, `404` when any ID is unknown or hidden, `422` for a range that
/// doesn't parse or that no selected item offers.
pub async fn resolve_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    ids: Option<&[String]>,
    range: Option<&str>,
) -> BackroomResult<Vec<ItemResult>> {
    let ask = Ask {
        range,
        ..Ask::default()
    };
    resolve_all_in(rt, ctx, &[Board::dashboard(rt)], ids, &ask).await
}

/// [`resolve_all`] over `boards` (a page's), with the filters. `fresh` takes exactly one
/// id.
pub(crate) async fn resolve_all_in<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
    ids: Option<&[String]>,
    ask: &Ask<'_>,
) -> BackroomResult<Vec<ItemResult>> {
    let today = crate::metric::today(rt);
    let items = universe(rt, ctx, boards, ids, false).await?;
    let selected: Vec<&Item<'_>> = match ids {
        Some([]) => return Err(BackroomError::invalid_field("ids", crate::i18n::msg!("item.ids_empty"))),
        Some(ids) => {
            if ids.iter().any(|id| !items.iter().any(|item| item.id() == *id)) {
                return Err(BackroomError::NotFound);
            }
            items.iter().filter(|item| ids.contains(&item.id())).collect()
        }
        None => items.iter().collect(),
    };
    let filters = gate(rt, ctx, boards, ask, today).await?;
    if ask.fresh && !matches!(ids, Some([_])) {
        return Err(BackroomError::invalid_field(
            "fresh",
            crate::i18n::msg!("board_filter.fresh_one"),
        ));
    }
    if let Some(error) = &ask.bad_range {
        return Err(error.clone());
    }
    let asked = crate::metric::parse_range(ask.range)?;
    if let Some(asked) = asked
        && !selected.iter().any(|item| item.ranges().contains(&asked))
    {
        return Err(BackroomError::invalid_field(
            "range",
            crate::i18n::msg!("item.range_none_selected"),
        ));
    }
    let pass = Pass {
        today,
        filters,
        board: boards.first().map_or("dashboard", |board| board.key),
        fresh: ask.fresh,
        export: false,
        list: None,
    };
    let mut pending: Vec<BoxFuture<'_, (usize, ItemResult)>> = Vec::new();
    for (index, item) in selected.into_iter().enumerate() {
        let range = asked
            .filter(|range| item.ranges().contains(range))
            .or_else(|| item.default_range());
        let pass = &pass;
        pending.push(Box::pin(async move {
            (index, resolve_item(rt, ctx, item, range, pass).await)
        }));
    }
    // Four at a time, each slot taken by the next item as soon as any one finishes (a slow item
    // never holds the others back), then put back in the order asked for.
    let mut results: Vec<ItemResult> = in_order(futures::stream::iter(pending).buffer_unordered(4).collect().await);
    side_maps(rt, ctx, &mut results).await;
    Ok(results)
}

/// `(index, value)` pairs, finished in any order, as the values in index order.
fn in_order<T>(mut finished: Vec<(usize, T)>) -> Vec<T> {
    finished.sort_by_key(|(index, _)| *index);
    finished.into_iter().map(|(_, value)| value).collect()
}

/// Fills each item's `actors` (the session SPA only) and `records` side maps, with one name
/// lookup and one title lookup per target resource across every item. A record key the actor
/// can't read becomes `null`.
pub(crate) async fn side_maps(rt: &PanelRuntime, ctx: &AdminContext, items: &mut [ItemResult]) {
    side_maps_for(rt, ctx, items, false).await;
}

/// [`side_maps`]; with `export`, record keys must also be in their resource's export scope (a
/// CSV). A key outside the scope, whatever the reason, becomes `null`.
pub(crate) async fn side_maps_for(rt: &PanelRuntime, ctx: &AdminContext, items: &mut [ItemResult], export: bool) {
    let mut actors: Vec<(ActorKind, String)> = Vec::new();
    let mut records: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for item in items.iter() {
        let Some(WidgetData::Table(table)) = item.data() else {
            continue;
        };
        for (index, column) in table.columns.iter().enumerate() {
            for row in table.rows.iter().chain(&table.totals) {
                let Some(cell) = row.get(index).filter(|cell| !cell.is_null()) else {
                    continue;
                };
                match &column.cell {
                    CellKind::Actor => {
                        if let Ok(actor) = serde_json::from_value::<data::ActorRef>(cell.clone())
                            && !actors.contains(&(actor.kind, actor.id.clone()))
                        {
                            actors.push((actor.kind, actor.id));
                        }
                    }
                    CellKind::Record { resource } => {
                        let ids = records.entry(resource.clone()).or_default();
                        if !ids.contains(cell) {
                            ids.push(cell.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let names = if ctx.surface == Surface::Web && !actors.is_empty() {
        let list = actors;
        Some(crate::actors::names(rt, &list).await)
    } else {
        None
    };
    let mut titles = BTreeMap::new();
    let mut failed: BTreeMap<String, BackroomError> = BTreeMap::new();
    for (slug, ids) in records {
        match crate::security::enforce::record_titles(rt, ctx, &slug, &ids, export).await {
            Ok(found) => {
                titles.insert(slug, found);
            }
            Err(error) => {
                failed.insert(slug, error);
            }
        }
    }
    for item in items.iter_mut() {
        let ItemOutcome::Data(WidgetData::Table(table)) = &mut item.outcome else {
            continue;
        };
        // A title lookup that failed fails only the items that need it.
        let error = table
            .columns
            .iter()
            .enumerate()
            .find_map(|(index, column)| match &column.cell {
                CellKind::Record { resource }
                    if table
                        .rows
                        .iter()
                        .chain(&table.totals)
                        .any(|row| row.get(index).is_some_and(|cell| !cell.is_null())) =>
                {
                    failed.get(resource)
                }
                _ => None,
            });
        if let Some(error) = error {
            item.outcome = ItemOutcome::Error(ErrorBody::of(error, &ctx.trace_id));
            continue;
        }
        let mut own_actors = crate::actors::ActorNames::default();
        let mut own_records: RecordTitlesBySlug = BTreeMap::new();
        let mut has_actors = false;
        for (index, column) in table.columns.iter().enumerate() {
            for row in table.rows.iter_mut().chain(table.totals.iter_mut()) {
                let Some(cell) = row.get_mut(index).filter(|cell| !cell.is_null()) else {
                    continue;
                };
                match &column.cell {
                    CellKind::Actor => {
                        if let (Some(names), Ok(actor)) =
                            (&names, serde_json::from_value::<data::ActorRef>(cell.clone()))
                        {
                            has_actors = true;
                            let name = names.name_of(actor.kind, &actor.id);
                            let map = match actor.kind {
                                ActorKind::Human => &mut own_actors.human,
                                ActorKind::Agent => &mut own_actors.agent,
                                ActorKind::Service => &mut own_actors.service,
                            };
                            map.insert(actor.id, name);
                        }
                    }
                    CellKind::Record { resource } => {
                        let Some(found) = titles.get(resource) else { continue };
                        if found.suppressed {
                            *cell = Value::Null;
                            continue;
                        }
                        let key = key_text(cell);
                        // Only a key found in the scope shows; any other is masked.
                        match found.titles.get(&key) {
                            Some(title) => {
                                own_records
                                    .entry(resource.clone())
                                    .or_default()
                                    .insert(key, title.clone());
                            }
                            None => *cell = Value::Null,
                        }
                    }
                    _ => {}
                }
            }
        }
        if has_actors {
            item.actors = Some(own_actors);
        }
        if !own_records.is_empty() {
            item.records = Some(own_records);
        }
    }
}

/// A record key as the side map keys it.
pub(crate) fn key_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Poll seconds, or `null`.
fn poll_json(poll: Option<Duration>) -> Option<u64> {
    poll.map(|p| p.as_secs())
}

/// A cached item polls at the larger of its resolved interval and its `cache_for`.
fn cached_poll(poll: Option<Duration>, cache_for: Option<Duration>) -> Option<Duration> {
    match (poll, cache_for) {
        (Some(poll), Some(cache_for)) => Some(poll.max(cache_for)),
        (poll, _) => poll,
    }
}

/// The tools consume a JSON array in their descriptions and results.
pub(crate) async fn filters_manifest<'a>(rt: &'a PanelRuntime, ctx: &AdminContext, boards: &[Board<'a>]) -> Value {
    serde_json::to_value(filter_entries(rt, ctx, boards).await).unwrap()
}

/// The manifest of the filters `ctx`'s actor can see on `boards`.
pub(crate) async fn filter_entries<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    boards: &[Board<'a>],
) -> Vec<crate::wire::manifest::BoardFilterEntry> {
    visible_filters(rt, ctx, boards)
        .await
        .into_iter()
        .map(BoardFilter::manifest)
        .collect()
}

/// The manifest's `dashboard`: the columns, the flow, the default poll, and the items `ctx`'s actor
/// may see, in layout order, each with its size (default spans clamped to the columns), shape,
/// poll, and ranges. An item the actor can't see gets no slot. `title` is the panel's own
/// dashboard title, present only when [`crate::BackroomPanel::dashboard_title`] set one.
pub(crate) async fn dashboard_manifest(
    rt: &PanelRuntime,
    ctx: &AdminContext,
) -> crate::wire::manifest::DashboardManifest {
    let layout = rt.layout();
    crate::wire::manifest::DashboardManifest {
        columns: layout.columns,
        flow: layout.flow,
        poll: poll_json(layout.poll),
        filters: filter_entries(rt, ctx, &[Board::dashboard(rt)]).await,
        items: board_items(rt, ctx, Board::dashboard(rt)).await,
        resource_lists: crate::resource_list::entries(rt, ctx, &layout.lists).await,
        title: rt.dashboard_title().map(str::to_owned),
    }
}

/// The manifest objects of `board`'s items `ctx`'s actor may see, in layout order (the
/// dashboard's and each page board's).
pub(crate) async fn board_items(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    board: Board<'_>,
) -> Vec<crate::wire::manifest::BoardItem> {
    use crate::governance::Tile;
    use crate::wire::manifest::{BoardGovernance, BoardItem, BoardMetric, BoardWidget, GovernanceTile};
    let layout = board.layout;
    let size_json = |size: Size, explicit: bool| {
        let size = if explicit { size } else { size.clamped(layout.columns) };
        (size.span, size.rows)
    };
    let mut items = Vec::new();
    let mut scopes: BTreeMap<String, Vec<&MetricDef>> = BTreeMap::new();
    for item in &layout.items {
        match item {
            LayoutItem::Governance => {
                for tile in crate::governance::tiles(rt, ctx) {
                    items.push(BoardItem::Governance(BoardGovernance {
                        id: format!("governance:{}", tile.key()),
                        kind: "governance",
                        tile: match tile {
                            Tile::Waiting => GovernanceTile::Waiting,
                            Tile::AgentActions => GovernanceTile::AgentActions,
                            Tile::Refused => GovernanceTile::Refused,
                            Tile::ActiveTokens => GovernanceTile::ActiveTokens,
                        },
                        title: tile.title().into(),
                        span: 1,
                        rows: 1,
                        poll: poll_json(layout.poll),
                    }));
                }
            }
            LayoutItem::Widget { index, size, explicit } => {
                let widget = board.widgets[*index].as_ref();
                if !visible(rt, ctx, widget).await {
                    continue;
                }
                let (span, rows) = size_json(*size, *explicit);
                items.push(BoardItem::Widget(BoardWidget {
                    id: widget.id().into(),
                    kind: "widget",
                    title: widget.title().into(),
                    shape: widget.shape(),
                    span,
                    rows,
                    poll: poll_json(cached_poll(widget.poll().or(layout.poll), widget.cache_for())),
                    ranges: widget.ranges().to_vec(),
                    range: widget.default_range(),
                    filters: widget.filters().iter().map(|v| (*v).to_owned()).collect(),
                    cache_secs: widget.cache_for().map(|ttl| ttl.as_secs()),
                    stats: widget.stats_capacity(),
                    element: widget.element().map(str::to_owned),
                }));
            }
            LayoutItem::Metric {
                slug,
                name,
                size,
                explicit,
            } => {
                let Some(res) = rt.resource(slug) else { continue };
                if !scopes.contains_key(slug) {
                    scopes.insert(slug.clone(), crate::metric::visible(res.as_ref(), ctx).await);
                }
                let Some(def) = scopes[slug].iter().find(|def| def.name == *name) else {
                    continue;
                };
                if !crate::metric::bindings_readable(res.as_ref(), ctx, def, board.filters) {
                    continue;
                }
                let (span, rows) = size_json(*size, *explicit);
                // A date-bound metric's period comes from the board, so it offers no range.
                let bound = crate::metric::active_dates(def, board.filters).is_some();
                let mut filters: Vec<&str> = crate::metric::active_selects(def, board.filters)
                    .map(|(name, _)| name)
                    .collect();
                filters.extend(crate::metric::active_dates(def, board.filters));
                items.push(BoardItem::Metric(BoardMetric {
                    id: format!("metric:{slug}:{name}"),
                    kind: "metric",
                    resource: slug.clone(),
                    metric: name.clone(),
                    title: def.label.clone(),
                    shape: def.shape(),
                    span,
                    rows,
                    poll: poll_json(cached_poll(def.poll.or(layout.poll), def.cache_for)),
                    ranges: if bound { Vec::new() } else { def.ranges.clone() },
                    range: (!bound).then_some(def.default_range),
                    filters: filters.into_iter().map(str::to_owned).collect(),
                    cache_secs: def.cache_for.map(|ttl| ttl.as_secs()),
                    stats: (),
                }));
            }
        }
    }
    items
}

/// A resource strip's metric summary: name, label, kind, shape, size (clamped to 4 columns),
/// poll, ranges, and default range.
pub(crate) fn strip_metric(res: &dyn ErasedResource, def: &MetricDef) -> crate::wire::manifest::MetricSummary {
    let (size, _) = def.size(res);
    let size = size.clamped(4);
    let span = size.span;
    crate::wire::manifest::MetricSummary {
        name: def.name.clone(),
        label: def.label.clone(),
        kind: def.kind,
        shape: def.shape(),
        span,
        rows: size.rows,
        poll: def.poll.map(|poll| poll.as_secs()),
        ranges: def.ranges.clone(),
        range: def.default_range,
        // Reads the list's filters, view, search and trash mode.
        sync: def.sync_list,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Actor;
    use crate::schema::{FieldDef, FieldType};

    /// Items that finish out of order come back in the order they were asked for.
    #[test]
    fn unordered_results_return_in_asked_order() {
        assert_eq!(
            in_order(vec![(2, "c"), (0, "a"), (3, "d"), (1, "b")]),
            ["a", "b", "c", "d"]
        );
        assert!(in_order::<()>(Vec::new()).is_empty());
    }

    /// A slow first item doesn't hold the next ones back: with four slots, the second, third and
    /// fourth finish (and a fifth starts) while the first is still running.
    #[tokio::test]
    async fn a_slow_item_never_holds_the_rest_back() {
        use futures::StreamExt;
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut wait = Some(wait);
        let jobs: Vec<BoxFuture<'static, (usize, usize)>> = (0..6)
            .map(|index| {
                let started = started.clone();
                let gate = if index == 0 { wait.take() } else { None };
                let job: BoxFuture<'static, (usize, usize)> = Box::pin(async move {
                    started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if let Some(gate) = gate {
                        let _ = gate.await;
                    }
                    (index, index * 10)
                });
                job
            })
            .collect();
        let mut stream = futures::stream::iter(jobs).buffer_unordered(4);
        let mut done = Vec::new();
        for _ in 0..5 {
            done.push(stream.next().await.unwrap());
        }
        // Every item but the first finished before the first was let go.
        assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 6);
        release.send(()).unwrap();
        done.push(stream.next().await.unwrap());
        assert_eq!(in_order(done), [0, 10, 20, 30, 40, 50]);
    }

    fn actor(kind: ActorKind) -> Actor {
        Actor {
            id: "agent:x".into(),
            kind,
            roles: vec!["admin".into()],
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        }
    }

    #[test]
    fn rows_keep_only_declared_columns_the_actor_may_read() {
        let fields = [
            FieldDef::new("id", FieldType::Integer).human_only(),
            FieldDef::new("total", FieldType::Integer).human_only(),
            FieldDef::new("status", FieldType::String),
            FieldDef::new("note", FieldType::String),
        ];
        let row = json!({ "id": 7, "total": 100, "status": "paid", "note": "x" });
        let agent = actor(ActorKind::Agent);
        let projected = project(
            &fields,
            "id",
            &agent,
            &["id", "total", "status"],
            &["total", "status"],
            row.clone(),
        );
        assert_eq!(
            Value::Object(projected),
            json!({ "status": "paid" }),
            "`total` and the key are human-only; `note` isn't declared"
        );
        let scoped: ScopedRow<()> = ScopedRow {
            values: project(&fields, "id", &agent, &["id", "total"], &["total"], row.clone()),
            key_field: "id".into(),
            _model: PhantomData,
        };
        assert_eq!(scoped.key(), None, "an unreadable key is None");
        let human = actor(ActorKind::Human);
        let projected = project(
            &fields,
            "id",
            &human,
            &["total", "status"],
            &["total", "status"],
            row.clone(),
        );
        assert_eq!(
            Value::Object(projected),
            json!({ "total": 100, "status": "paid" }),
            "an undeclared key never reaches a row"
        );
        let scoped: ScopedRow<()> = ScopedRow {
            values: project(&fields, "id", &human, &["id", "total"], &["total"], row),
            key_field: "id".into(),
            _model: PhantomData,
        };
        assert_eq!(scoped.key(), Some(json!(7)), "a declared, readable key");
    }

    #[test]
    fn reads_group_by_model() {
        struct A;
        struct B;
        let a = |name: &'static str| ReadColumn {
            model: TypeId::of::<A>(),
            model_name: "A",
            column: name,
        };
        let b = ReadColumn {
            model: TypeId::of::<B>(),
            model_name: "B",
            column: "x",
        };
        let reads = Read::group([a("one"), b, a("two"), a("one")]);
        assert_eq!(reads.len(), 2);
        assert_eq!(reads[0].columns, ["one", "two"]);
        assert_eq!(reads[1].columns, ["x"]);
    }
}
