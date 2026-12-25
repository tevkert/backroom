//! The dashboard's grid: item sizes ([`Size`], [`Span`]), the flow, and the panel's optional
//! [`DashboardBuilder`] that orders items and overrides their sizes.
//!
//! The SPA lays out the dashboard and every list's metric strip on one grid whose columns come
//! from the container's width (at most `columns`), with a fixed row height. Every item declares
//! its span and rows, so a placeholder has exactly the card's size.

use std::any::TypeId;
use std::sync::Arc;
use std::time::Duration;

use serde::{Serialize, Serializer};

use crate::data::Shape;
use crate::widget::Widget;

/// Every column of the row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Full;

/// The columns an item spans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// That many columns (clamped to the columns there are).
    Cols(u8),
    /// The whole row.
    Full,
}

impl From<u8> for Span {
    fn from(columns: u8) -> Self {
        Self::Cols(columns)
    }
}

impl From<Full> for Span {
    fn from(_: Full) -> Self {
        Self::Full
    }
}

impl Serialize for Span {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Cols(columns) => serializer.serialize_u8(*columns),
            Self::Full => serializer.serialize_str("full"),
        }
    }
}

/// An item's size: columns × rows (one row is 7.5 rem). It remembers whether it was declared
/// ([`new`](Self::new), [`full`](Self::full)) or inferred from a shape ([`default_for`](Self::default_for)):
/// a declared span wider than the dashboard is a boot error, an inferred one is clamped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    /// The columns.
    pub span: Span,
    /// The rows (1–12).
    pub rows: u8,
    inferred: bool,
}

impl Size {
    /// `columns` × `rows`.
    pub const fn new(columns: u8, rows: u8) -> Self {
        Self {
            span: Span::Cols(columns),
            rows,
            inferred: false,
        }
    }

    /// The whole row × `rows`.
    pub const fn full(rows: u8) -> Self {
        Self {
            span: Span::Full,
            rows,
            inferred: false,
        }
    }

    /// The size a card of `shape` takes when it declares none.
    pub const fn default_for(shape: Shape) -> Self {
        let (columns, rows) = match shape {
            Shape::Value | Shape::Progress => (1, 1),
            Shape::Chart | Shape::KeyValue => (1, 2),
            Shape::Table => (2, 3),
            // The layout overrides it from the capacity.
            Shape::Stats => (4, 1),
        };
        Self {
            span: Span::Cols(columns),
            rows,
            inferred: true,
        }
    }

    /// Whether the size was inferred from a shape rather than declared.
    pub const fn is_inferred(self) -> bool {
        self.inferred
    }

    /// `span` × `rows`, declared.
    pub(crate) const fn of(span: Span, rows: u8) -> Self {
        Self {
            span,
            rows,
            inferred: false,
        }
    }

    /// The span clamped to `columns` (a declared span is checked at boot instead).
    pub(crate) const fn clamped(self, columns: u8) -> Self {
        match self.span {
            Span::Cols(span) if span > columns => Self::new(columns, self.rows),
            _ => self,
        }
    }

    /// Why the size is out of bounds on a grid of `columns`, if it is.
    pub(crate) fn problem(self, columns: u8, declared: bool) -> Option<String> {
        if !(1..=12).contains(&self.rows) {
            return Some(format!("rows must be 1 to 12, not {}", self.rows));
        }
        match self.span {
            Span::Cols(0) => Some("span must be at least 1".to_owned()),
            Span::Cols(span) if declared && span > columns => Some(format!(
                "span {span} is wider than the dashboard's {columns} columns; use `.span(Full)` or a smaller span"
            )),
            _ => None,
        }
    }
}

/// How later items fill the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "How later items fill a grid (`backroom::layout::Flow`).")
)]
#[non_exhaustive]
pub enum Flow {
    /// Later small items fill holes left by earlier wide ones (visual order may differ from tab
    /// order).
    #[default]
    #[cfg_attr(feature = "wire-contract", schemars(description = "Later small items fill holes."))]
    Dense,
    /// Visual order always equals DOM order.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Visual order equals DOM order."))]
    Rows,
}

/// `n` seconds, for `poll`.
pub const fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// `n` minutes (upload timeouts).
pub const fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

/// `n` hours (upload TTLs, discards and the tombstone horizon).
pub const fn hours(n: u64) -> Duration {
    Duration::from_secs(n * 3600)
}

/// One placed item, before the resources are known.
#[derive(Clone, Debug)]
pub(crate) enum Placed {
    List(Box<crate::ResourceList>),
    /// The governance tiles.
    Governance,
    /// A widget, by ID.
    Widget(&'static str),
    /// A metric of the resource over `model`.
    ModelMetric {
        model: TypeId,
        model_name: &'static str,
        name: String,
    },
    /// A metric of the resource `slug`.
    ResourceMetric {
        slug: String,
        name: String,
    },
    /// Everything not placed yet, in the default order.
    Rest,
}

/// A placed item with its size overrides.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) item: Placed,
    pub(crate) span: Option<Span>,
    pub(crate) rows: Option<u8>,
}

/// The dashboard's layout, for `BackroomPanel::dashboard(|d| ..)`.
#[derive(Clone)]
pub struct DashboardBuilder {
    pub(crate) columns: u8,
    pub(crate) flow: Flow,
    pub(crate) poll: Option<Duration>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) widgets: Vec<Arc<dyn Widget>>,
    pub(crate) errors: Vec<String>,
    /// The dashboard's filters.
    pub(crate) filters: Vec<crate::board_filter::BoardFilter>,
}

impl Default for DashboardBuilder {
    fn default() -> Self {
        Self {
            columns: 4,
            flow: Flow::Dense,
            poll: None,
            entries: Vec::new(),
            widgets: Vec::new(),
            errors: Vec::new(),
            filters: Vec::new(),
        }
    }
}

impl std::fmt::Debug for DashboardBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DashboardBuilder")
            .field("columns", &self.columns)
            .field("flow", &self.flow)
            .field("entries", &self.entries)
            .finish_non_exhaustive()
    }
}

impl DashboardBuilder {
    /// The most columns the dashboard shows (1–6, default 4). Five or six columns widen the page.
    #[must_use]
    pub const fn columns(mut self, columns: u8) -> Self {
        self.columns = columns;
        self
    }

    /// How later items fill the grid (dense by default).
    #[must_use]
    pub const fn flow(mut self, flow: Flow) -> Self {
        self.flow = flow;
        self
    }

    /// The poll for items that don't declare their own, governance tiles included (at least 5 s).
    #[must_use]
    pub const fn poll(mut self, interval: Duration) -> Self {
        self.poll = Some(interval);
        self
    }

    /// A filter above the dashboard (a date range or a select), read by the widgets that
    /// declare it and the metrics that bind it.
    #[must_use]
    pub fn filter(mut self, filter: crate::board_filter::BoardFilter) -> Self {
        self.filters.push(filter);
        self
    }

    fn place(mut self, item: Placed) -> Self {
        self.entries.push(Entry {
            item,
            span: None,
            rows: None,
        });
        self
    }

    /// Adds a full-width resource list below the dashboard grid.
    #[must_use]
    pub fn resource_list(self, list: crate::ResourceList) -> Self {
        self.place(Placed::List(Box::new(list)))
    }

    /// Places the governance tiles.
    #[must_use]
    pub fn governance(self) -> Self {
        self.place(Placed::Governance)
    }

    /// Registers widget `widget` and places it.
    #[must_use]
    pub fn widget<W: Widget>(mut self, widget: W) -> Self {
        let id = widget.id();
        if self.widgets.iter().any(|existing| existing.id() == id) {
            self.errors.push(format!("widget `{id}` is placed twice"));
            return self;
        }
        self.widgets.push(Arc::new(widget));
        self.place(Placed::Widget(id))
    }

    /// Places metric `name` of the resource whose store's model is `M` (exactly one resource must
    /// be; see [`resource_metric`](Self::resource_metric) otherwise).
    #[must_use]
    pub fn metric<M: 'static>(self, name: &str) -> Self {
        let model_name = std::any::type_name::<M>().rsplit("::").next().unwrap_or("?");
        self.place(Placed::ModelMetric {
            model: TypeId::of::<M>(),
            model_name,
            name: name.to_owned(),
        })
    }

    /// Places metric `name` of resource `slug`.
    #[must_use]
    pub fn resource_metric(self, slug: &str, name: &str) -> Self {
        self.place(Placed::ResourceMetric {
            slug: slug.to_owned(),
            name: name.to_owned(),
        })
    }

    /// Places everything not placed yet, in the default order (governance, widgets in
    /// registration order, `.on_dashboard()` metrics in resource order).
    #[must_use]
    pub fn rest(self) -> Self {
        self.place(Placed::Rest)
    }

    /// The last placed item's columns.
    #[must_use]
    pub fn span(mut self, span: impl Into<Span>) -> Self {
        let span = span.into();
        match self.entries.last_mut() {
            Some(entry) if !matches!(entry.item, Placed::Rest | Placed::Governance) => entry.span = Some(span),
            _ => self
                .errors
                .push("`.span(..)` needs an item before it (a widget or a metric)".to_owned()),
        }
        self
    }

    /// The last placed item's rows (1–12).
    #[must_use]
    pub fn rows(mut self, rows: u8) -> Self {
        match self.entries.last_mut() {
            Some(entry) if !matches!(entry.item, Placed::Rest | Placed::Governance) => entry.rows = Some(rows),
            _ => self
                .errors
                .push("`.rows(..)` needs an item before it (a widget or a metric)".to_owned()),
        }
        self
    }
}

/// One item of the resolved dashboard, in layout order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LayoutItem {
    /// The governance tiles (each visible tile is its own 1×1 item).
    Governance,
    /// A widget (index into the runtime's widgets).
    Widget { index: usize, size: Size, explicit: bool },
    /// A dashboard metric.
    Metric {
        slug: String,
        name: String,
        size: Size,
        explicit: bool,
    },
}

/// The resolved dashboard.
#[derive(Clone, Debug, Default)]
pub(crate) struct Layout {
    pub(crate) columns: u8,
    pub(crate) flow: Flow,
    pub(crate) poll: Option<Duration>,
    pub(crate) items: Vec<LayoutItem>,
    pub(crate) lists: Vec<crate::ResourceList>,
    /// The board's filters (the dashboard's; a page keeps its own on the page).
    pub(crate) filters: Vec<crate::board_filter::BoardFilter>,
}

impl Layout {
    /// Whether metric `name` of `slug` is on the dashboard.
    pub(crate) fn has_metric(&self, slug: &str, name: &str) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item, LayoutItem::Metric { slug: s, name: n, .. } if s == slug && n == name))
    }
}

/// Resolves the layout against the registered widgets and resources (boot reports the errors: the
/// builder's, each entry's first, then what isn't placed, then each item's size).
pub(crate) fn resolve(
    builder: Option<&DashboardBuilder>,
    widgets: &[Arc<dyn Widget>],
    resources: &[Arc<dyn crate::resource::ErasedResource>],
) -> Result<Layout, Vec<String>> {
    let default_items = |placed_widgets: &[usize], placed_metrics: &[(String, String)], governance: bool| {
        let mut items = Vec::new();
        if governance {
            items.push(LayoutItem::Governance);
        }
        for (index, widget) in widgets.iter().enumerate() {
            if !placed_widgets.contains(&index) {
                let (size, explicit) = widget_size(widget.as_ref());
                items.push(LayoutItem::Widget { index, size, explicit });
            }
        }
        for res in resources {
            for def in res.metrics().iter().filter(|def| def.dashboard) {
                let key = (res.slug().to_owned(), def.name.clone());
                if !placed_metrics.contains(&key) {
                    let (size, explicit) = def.size(res.as_ref());
                    items.push(LayoutItem::Metric {
                        slug: key.0,
                        name: key.1,
                        size,
                        explicit,
                    });
                }
            }
        }
        items
    };
    let Some(builder) = builder else {
        let layout = Layout {
            columns: 4,
            flow: Flow::Dense,
            poll: None,
            lists: Vec::new(),
            items: default_items(&[], &[], true),
            filters: Vec::new(),
        };
        let problems = sizes(&layout, widgets, "dashboard");
        return if problems.is_empty() { Ok(layout) } else { Err(problems) };
    };
    let mut problems: Vec<String> = builder
        .errors
        .iter()
        .map(|error| format!("dashboard: {error}"))
        .collect();
    if !(1..=6).contains(&builder.columns) {
        problems.push(format!("dashboard: `columns` takes 1 to 6, not {}", builder.columns));
    }
    if builder.poll.is_some_and(|poll| poll < Duration::from_secs(5)) {
        problems.push("dashboard: `poll` must be at least 5 seconds".to_owned());
    }
    let mut items = Vec::new();
    let mut placed_widgets = Vec::new();
    let mut lists = Vec::new();
    let mut placed_metrics = Vec::new();
    let mut governance = false;
    let mut rest_at = None;
    for entry in &builder.entries {
        let mut one = || -> Result<(), String> {
            match &entry.item {
                Placed::List(list) => list
                    .place(entry, &mut lists, resources)
                    .map_err(|why| format!("dashboard: {why}"))?,
                Placed::Governance => {
                    if governance {
                        return Err("dashboard: the governance tiles are placed twice".to_owned());
                    }
                    governance = true;
                    items.push(LayoutItem::Governance);
                }
                Placed::Rest => {
                    if rest_at.is_some() {
                        return Err("dashboard: `.rest()` is called twice".to_owned());
                    }
                    rest_at = Some(items.len());
                }
                Placed::Widget(id) => {
                    let index = widgets
                        .iter()
                        .position(|widget| widget.id() == *id)
                        .ok_or_else(|| format!("dashboard: widget `{id}` isn't registered"))?;
                    stats_sized(widgets[index].as_ref(), entry, "dashboard")?;
                    let (size, explicit) = widget_size(widgets[index].as_ref());
                    placed_widgets.push(index);
                    items.push(LayoutItem::Widget {
                        index,
                        size: Size::of(entry.span.unwrap_or(size.span), entry.rows.unwrap_or(size.rows)),
                        explicit: explicit || entry.span.is_some(),
                    });
                }
                Placed::ModelMetric {
                    model,
                    model_name,
                    name,
                } => {
                    let owners: Vec<_> = resources
                        .iter()
                        .filter(|res| res.store().model_type() == Some(*model))
                        .collect();
                    let res = match owners.as_slice() {
                        [res] => *res,
                        [] => {
                            return Err(format!(
                                "dashboard: no resource is backed by `{model_name}` (for metric `{name}`)"
                            ));
                        }
                        several => {
                            let slugs: Vec<String> = several.iter().map(|res| format!("`{}`", res.slug())).collect();
                            return Err(format!(
                                "dashboard: `{model_name}` backs {}; place the metric with `d.resource_metric(\"{}\", \"{name}\")`",
                                slugs.join(" and "),
                                several[0].slug()
                            ));
                        }
                    };
                    place_metric(&mut items, &mut placed_metrics, res.as_ref(), name, entry, "dashboard")?;
                }
                Placed::ResourceMetric { slug, name } => {
                    let res = resources
                        .iter()
                        .find(|res| res.slug() == slug)
                        .ok_or_else(|| format!("dashboard: no resource `{slug}` (for metric `{name}`)"))?;
                    place_metric(&mut items, &mut placed_metrics, res.as_ref(), name, entry, "dashboard")?;
                }
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
        }
    }
    // A misplaced entry leaves its item unplaced, so what isn't placed waits for clean entries.
    if !problems.is_empty() {
        return Err(problems);
    }
    if let Some(at) = rest_at {
        let rest = default_items(&placed_widgets, &placed_metrics, !governance);
        items.splice(at..at, rest);
    } else {
        let mut unplaced: Vec<String> = widgets
            .iter()
            .enumerate()
            .filter(|(index, _)| !placed_widgets.contains(index))
            .map(|(_, widget)| format!("widget `{}`", widget.id()))
            .collect();
        for res in resources {
            for def in res.metrics().iter().filter(|def| def.dashboard) {
                if !placed_metrics.contains(&(res.slug().to_owned(), def.name.clone())) {
                    unplaced.push(format!("metric `{}` of `{}`", def.name, res.slug()));
                }
            }
        }
        if !unplaced.is_empty() {
            return Err(vec![format!(
                "dashboard: {} isn't placed; place it or end with `.rest()`",
                unplaced.join(", ")
            )]);
        }
    }
    let layout = Layout {
        columns: builder.columns,
        flow: builder.flow,
        poll: builder.poll,
        items,
        lists,
        filters: builder.filters.clone(),
    };
    let problems = sizes(&layout, widgets, "dashboard");
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(layout)
}

// --- A page's board.

/// Resolves one board of a page (`scope` names it in errors, `page \`id\``): its own `widgets`
/// and the metrics it places, in order, with the page's columns, flow and poll. Unlike the
/// dashboard's, a board has no governance tiles and no `.rest()`: it holds what it places.
pub(crate) fn resolve_board(
    scope: &str,
    (columns, flow, poll): (u8, Flow, Option<Duration>),
    entries: &[Entry],
    widgets: &[Arc<dyn Widget>],
    resources: &[Arc<dyn crate::resource::ErasedResource>],
) -> Result<Layout, String> {
    let mut items = Vec::new();
    let mut lists = Vec::new();
    let mut placed_metrics = Vec::new();
    for entry in entries {
        match &entry.item {
            Placed::List(list) => list
                .place(entry, &mut lists, resources)
                .map_err(|why| format!("{scope}: {why}"))?,
            Placed::Governance | Placed::Rest => {
                return Err(format!("{scope}: a page board holds widgets and metrics only"));
            }
            Placed::Widget(id) => {
                let index = widgets
                    .iter()
                    .position(|widget| widget.id() == *id)
                    .ok_or_else(|| format!("{scope}: widget `{id}` isn't registered"))?;
                stats_sized(widgets[index].as_ref(), entry, scope)?;
                let (size, explicit) = widget_size(widgets[index].as_ref());
                items.push(LayoutItem::Widget {
                    index,
                    size: Size::of(entry.span.unwrap_or(size.span), entry.rows.unwrap_or(size.rows)),
                    explicit: explicit || entry.span.is_some(),
                });
            }
            Placed::ModelMetric {
                model,
                model_name,
                name,
            } => {
                let owners: Vec<_> = resources
                    .iter()
                    .filter(|res| res.store().model_type() == Some(*model))
                    .collect();
                let [res] = owners.as_slice() else {
                    return Err(format!(
                        "{scope}: `.metric::<{model_name}>(\"{name}\")` needs exactly one resource backed by `{model_name}`"
                    ));
                };
                place_metric(&mut items, &mut placed_metrics, res.as_ref(), name, entry, scope)?;
            }
            Placed::ResourceMetric { slug, name } => {
                let res = resources
                    .iter()
                    .find(|res| res.slug() == slug)
                    .ok_or_else(|| format!("{scope}: no resource `{slug}` (for metric `{name}`)"))?;
                place_metric(&mut items, &mut placed_metrics, res.as_ref(), name, entry, scope)?;
            }
        }
    }
    let layout = Layout {
        columns,
        flow,
        poll,
        items,
        lists,
        filters: Vec::new(),
    };
    check_sizes(&layout, widgets, scope)?;
    Ok(layout)
}

fn place_metric(
    items: &mut Vec<LayoutItem>,
    placed: &mut Vec<(String, String)>,
    res: &dyn crate::resource::ErasedResource,
    name: &str,
    entry: &Entry,
    scope: &str,
) -> Result<(), String> {
    let def = res
        .metrics()
        .iter()
        .find(|def| def.name == name)
        .ok_or_else(|| format!("{scope}: `{}` has no metric `{name}`", res.slug()))?;
    let key = (res.slug().to_owned(), name.to_owned());
    if placed.contains(&key) {
        return Err(format!("{scope}: metric `{name}` of `{}` is placed twice", res.slug()));
    }
    placed.push(key);
    let (size, explicit) = def.size(res);
    items.push(LayoutItem::Metric {
        slug: res.slug().to_owned(),
        name: name.to_owned(),
        size: Size::of(entry.span.unwrap_or(size.span), entry.rows.unwrap_or(size.rows)),
        explicit: explicit || entry.span.is_some(),
    });
    Ok(())
}

/// A widget's size and whether it declared one.
fn widget_size(widget: &dyn Widget) -> (Size, bool) {
    // A stats card is full width, one row per four entries (the SPA sets the narrow
    // board's rows from its capacity).
    if let Some(capacity) = widget.stats_capacity() {
        return (Size::of(Span::Full, capacity.div_ceil(4).max(1)), true);
    }
    let size = widget.size();
    (size, !size.is_inferred())
}

/// A stats card's placement takes no size.
fn stats_sized(widget: &dyn Widget, entry: &Entry, scope: &str) -> Result<(), String> {
    if widget.stats_capacity().is_some() && (entry.span.is_some() || entry.rows.is_some()) {
        return Err(format!(
            "{scope}: widget `{}` is a stats card, whose size follows its capacity; drop `.size(..)`, `.span(..)` and `.rows(..)`",
            widget.id()
        ));
    }
    Ok(())
}

fn check_sizes(layout: &Layout, widgets: &[Arc<dyn Widget>], scope: &str) -> Result<(), String> {
    sizes(layout, widgets, scope).into_iter().next().map_or(Ok(()), Err)
}

/// Each item of `layout` whose size doesn't fit its columns.
fn sizes(layout: &Layout, widgets: &[Arc<dyn Widget>], scope: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for item in &layout.items {
        let (name, size, explicit) = match item {
            LayoutItem::Governance => continue,
            LayoutItem::Widget { index, size, explicit } => {
                (format!("widget `{}`", widgets[*index].id()), *size, *explicit)
            }
            LayoutItem::Metric {
                slug,
                name,
                size,
                explicit,
            } => (format!("metric `{name}` of `{slug}`"), *size, *explicit),
        };
        if let Some(problem) = size.problem(layout.columns, explicit) {
            problems.push(format!("{scope}: {name}: {problem}"));
        }
    }
    problems
}

#[cfg(feature = "wire-contract")]
impl schemars::JsonSchema for Span {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Span".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        use crate::wire::manifest::WholeRow;
        let mut columns = generator.subschema_for::<u8>();
        columns.insert("description".into(), "That many columns.".into());
        schemars::json_schema!({
            "description":"The columns an item spans: a count, or `\"full\"` for the whole row.",
            "anyOf":[columns, generator.subschema_for::<WholeRow>()]
        })
    }
}
