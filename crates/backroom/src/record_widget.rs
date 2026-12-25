//! Record widgets (the roadmap's `RecordPanel<M>`): dashboard widgets with a record.
//! `#[backroom::widget(record(..))]` makes one of model `M`; `o.widget(..)` puts it on the
//! resource of `M`. Discovery and resolution share one gate: the source resource's `Get`,
//! the widget's roles (and `human_only` for non-humans), readable record columns, and the dashboard
//! rule for its `reads`. A widget resolves with a [`Picked`] of the record's raw state row (exactly
//! its declared columns plus the key) and the viewer's scoped data reader.

use std::any::TypeId;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use laravel::model::Column;
use serde_json::{Map, Value};

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::data::{ErrorBody, ItemOutcome, ItemResult, Shape, WidgetData};
use crate::layout::{Size, Span};
use crate::link::Picked;
use crate::metric::Range;
use crate::resource::{ErasedResource, Row};
use crate::security::enforce::{self, authorize};
use crate::security::{Op, can_read_field};
use crate::widget::{self, Read, Widget, WidgetQuery};

/// The strip's columns: a record widget spans at most this many.
pub(crate) const STRIP_COLUMNS: u8 = 4;

/// A record widget of model [`Model`](Self::Model). Use `#[backroom::widget(record(..))]` on an
/// `async fn (ctx, record: Picked<'_, M>, q)` for the common case.
pub trait RecordWidget: Send + Sync + 'static {
    /// The record's model; `o.widget(..)` accepts the widget only on this model's resource.
    type Model: 'static;
    /// Stable ID, unique per resource (without `/`).
    fn id(&self) -> &'static str;
    /// Title.
    fn title(&self) -> &'static str;
    /// One line for the MCP `{slug}_widgets` tool.
    fn description(&self) -> &'static str {
        ""
    }
    /// Roles that may see the widget (at least one).
    fn allowed_roles(&self) -> &'static [&'static str];
    /// Whether the widget is for people: agents and services don't see it, whatever their roles.
    fn human_only(&self) -> bool {
        false
    }
    /// The record's columns the widget reads (the key is always added).
    fn record(&self) -> Vec<&'static str>;
    /// The other resources' columns the widget reads through [`WidgetQuery::data`].
    fn reads(&self) -> Vec<Read> {
        Vec::new()
    }
    /// The card's shape.
    fn shape(&self) -> Shape;
    /// The extension element that renders the card's body (not on a `stats` card).
    fn element(&self) -> Option<&'static str> {
        None
    }
    /// The card's size (at most 4 columns: the strip's width).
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
    /// A table's row cap, 1 to 500 (50 by default).
    fn max_rows(&self) -> u16 {
        50
    }
    /// The data is written in the viewer's language (`#[backroom::widget(localized)]`).
    fn localized(&self) -> bool {
        false
    }
    /// Computes the widget's data for `record`.
    fn resolve<'a>(
        &'a self,
        ctx: &'a AdminContext,
        record: Picked<'a, Self::Model>,
        q: &'a WidgetQuery,
    ) -> BoxFuture<'a, BackroomResult<WidgetData>>;
}

/// `column`'s name, type-checked against the record widget's model (the macro's `record(..)`).
#[doc(hidden)]
pub const fn column<M, T>(column: Column<M, T>) -> &'static str {
    column.name()
}

/// A record widget with its model erased, as a resource keeps it. It is a [`Widget`] too, so the
/// dashboard's checks (boot rules, roles and reads, the query) apply to it unchanged; only
/// [`resolve_record`](Self::resolve_record) resolves it.
#[doc(hidden)]
pub trait ErasedRecordWidget: Widget {
    /// The record's model.
    fn model(&self) -> TypeId;
    /// The model's name, for messages.
    fn model_name(&self) -> &'static str;
    /// The declared record columns.
    fn record(&self) -> Vec<&'static str>;
    /// Resolves with `row`, the record's raw state row of the declared columns and the key.
    fn resolve_record<'a>(
        &'a self,
        ctx: &'a AdminContext,
        row: &'a Row,
        q: &'a WidgetQuery,
    ) -> BoxFuture<'a, BackroomResult<WidgetData>>;
}

/// The erasing adapter.
struct Erased<W>(W);

impl<W: RecordWidget> Widget for Erased<W> {
    fn id(&self) -> &'static str {
        self.0.id()
    }

    fn title(&self) -> &'static str {
        self.0.title()
    }

    fn description(&self) -> &'static str {
        self.0.description()
    }

    fn allowed_roles(&self) -> &'static [&'static str] {
        self.0.allowed_roles()
    }

    fn human_only(&self) -> bool {
        self.0.human_only()
    }

    /// The record columns count as declared reads: a widget that reads only the record needs no
    /// `reads(..)` for agents to see it.
    fn has_record_reads(&self) -> bool {
        true
    }

    fn reads(&self) -> Vec<Read> {
        self.0.reads()
    }

    fn shape(&self) -> Shape {
        self.0.shape()
    }

    fn element(&self) -> Option<&'static str> {
        self.0.element()
    }

    fn size(&self) -> Size {
        self.0.size()
    }

    fn ranges(&self) -> &'static [Range] {
        self.0.ranges()
    }

    fn default_range(&self) -> Option<Range> {
        self.0.default_range()
    }

    fn poll(&self) -> Option<Duration> {
        self.0.poll()
    }

    fn max_rows(&self) -> u16 {
        self.0.max_rows()
    }

    fn localized(&self) -> bool {
        self.0.localized()
    }

    /// Never called: a record widget resolves only with its record.
    fn resolve<'a>(&'a self, _: &'a AdminContext, _: &'a WidgetQuery) -> BoxFuture<'a, BackroomResult<WidgetData>> {
        Box::pin(async { Err(crate::data::item_bug("a record widget resolves only with its record")) })
    }
}

impl<W: RecordWidget> ErasedRecordWidget for Erased<W> {
    fn model(&self) -> TypeId {
        TypeId::of::<W::Model>()
    }

    fn model_name(&self) -> &'static str {
        std::any::type_name::<W::Model>().rsplit("::").next().unwrap_or("?")
    }

    fn record(&self) -> Vec<&'static str> {
        self.0.record()
    }

    fn resolve_record<'a>(
        &'a self,
        ctx: &'a AdminContext,
        row: &'a Row,
        q: &'a WidgetQuery,
    ) -> BoxFuture<'a, BackroomResult<WidgetData>> {
        self.0.resolve(ctx, Picked::new(row), q)
    }
}

/// Erases `widget` (`o.widget(..)`).
pub(crate) fn erase<W: RecordWidget>(widget: W) -> Arc<dyn ErasedRecordWidget> {
    Arc::new(Erased(widget))
}

/// Why `res`'s record widgets can't boot: each widget's first problem.
pub(crate) fn invalid(rt: &PanelRuntime, res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for record_widget in res.record_widgets() {
        let mut one = || -> Option<String> {
            let id = record_widget.id();
            let named = |problem: String| Some(format!("record widget `{}.{id}`: {problem}", res.slug()));
            if seen.contains(&id) {
                return named("the id is used twice on the resource; give one `id = \"…\"`".to_owned());
            }
            seen.push(id);
            if res.store().model_type() != Some(record_widget.model()) {
                return named(format!(
                    "it is a widget of `{}`, not of this resource",
                    record_widget.model_name()
                ));
            }
            if let Some(problem) = widget::invalid(rt, record_widget.as_ref() as &dyn Widget) {
                return named(problem);
            }
            if matches!(record_widget.size().span, Span::Cols(columns) if columns > STRIP_COLUMNS) {
                return named(format!(
                    "its span is over {STRIP_COLUMNS} columns, the strip's width; use `size(1..={STRIP_COLUMNS}, rows)`"
                ));
            }
            for column in record_widget.record() {
                match res.field(column) {
                    None => {
                        return named(format!(
                            "`record(..)` names `{column}`, which isn't a field of the resource; keep it a field or drop it"
                        ));
                    }
                    Some(field) if field.is_write_only() || field.redact_in_audit || field.computed => {
                        return named(format!(
                            "`record(..)` names `{column}`, which is write-only, redacted or computed; drop it"
                        ));
                    }
                    // A widget never receives a storage key.
                    Some(field) if matches!(field.kind, crate::schema::FieldType::File(_)) => {
                        return named(format!(
                            "`record(..)` names the file field `{column}`; a widget never receives a storage key"
                        ));
                    }
                    Some(_) => {}
                }
            }
            None
        };
        if let Some(problem) = one() {
            problems.push(problem);
        }
    }
    problems
}

/// Whether `ctx`'s actor discovers `record_widget` on `res`: the source `Get` isn't denied;
/// the widget's roles, `human_only` and `reads` pass the dashboard rule; and the key and every
/// record column are readable.
pub(crate) async fn discoverable(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    record_widget: &dyn ErasedRecordWidget,
) -> bool {
    if authorize(res, ctx, Op::Get).await.is_err() {
        return false;
    }
    if !widget::visible(rt, ctx, record_widget as &dyn Widget).await {
        return false;
    }
    std::iter::once(res.id_field())
        .chain(record_widget.record())
        .all(|column| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field)))
}

/// The record widgets of `res` `ctx`'s actor discovers, in declaration order.
pub(crate) async fn discovered<'a>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &'a dyn ErasedResource,
) -> Vec<&'a Arc<dyn ErasedRecordWidget>> {
    let mut found = Vec::new();
    for record_widget in res.record_widgets() {
        if discoverable(rt, ctx, res, record_widget.as_ref()).await {
            found.push(record_widget);
        }
    }
    found
}

/// The manifest's `resources[].record_widgets`: `{ id, title, shape, span, rows, poll,
/// ranges, range }` of each discoverable widget, its span clamped to the strip.
pub(crate) async fn manifest(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> Vec<crate::wire::manifest::RecordWidgetEntry> {
    let mut items = Vec::new();
    for record_widget in discovered(rt, ctx, res).await {
        let size = record_widget.size().clamped(STRIP_COLUMNS);
        items.push(crate::wire::manifest::RecordWidgetEntry {
            id: record_widget.id().into(),
            title: record_widget.title().into(),
            shape: record_widget.shape(),
            span: size.span,
            rows: size.rows,
            ranges: record_widget.ranges().to_vec(),
            range: record_widget.default_range(),
            element: record_widget.element().map(str::to_owned),
            poll: record_widget.poll().map(|p| p.as_secs()),
        });
    }
    items
}

/// The slugs the discoverable record widgets of `res` read (their `depends_on`).
pub(crate) async fn depends_on(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<String> {
    let mut slugs: Vec<String> = Vec::new();
    for record_widget in discovered(rt, ctx, res).await {
        for read in record_widget.reads() {
            if let Some(source) = widget::resource_of(rt, read.model)
                && !slugs.iter().any(|slug| slug == source.slug())
            {
                slugs.push(source.slug().to_owned());
            }
        }
    }
    slugs
}

/// One line of the MCP `{slug}_widgets` tool's description per discoverable widget.
pub(crate) async fn catalog(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<String> {
    discovered(rt, ctx, res)
        .await
        .into_iter()
        .map(|record_widget| {
            let mut line = format!("{}: {}", record_widget.id(), record_widget.title());
            if !record_widget.description().is_empty() {
                line.push_str(&format!(" — {}", record_widget.description()));
            }
            let ranges: Vec<String> = record_widget.ranges().iter().map(|range| range.wire()).collect();
            if !ranges.is_empty() {
                line.push_str(&format!(" (ranges {})", ranges.join(", ")));
            }
            line
        })
        .collect()
}

/// The record's raw state row: a scoped `Get` of live rows only, before any projection,
/// kept to `columns` and the key.
///
/// For a CSV (`export`), the row must also be in the actor's `Op::Export` scope.
async fn picked_row(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    id: &str,
    columns: &[&'static str],
    export: bool,
) -> BackroomResult<Row> {
    let found = if export {
        let scope = crate::security::FilterExpr::and_opt(
            authorize(res, ctx, Op::Get).await?,
            authorize(res, ctx, Op::Export).await?,
        );
        res.store()
            .get(ctx, id.to_owned(), scope)
            .await?
            .ok_or(BackroomError::NotFound)?
    } else {
        enforce::get_unprojected(res, ctx, id).await?
    };
    let Value::Object(mut row) = found else {
        return Err(BackroomError::NotFound);
    };
    let mut picked = Map::new();
    for column in std::iter::once(res.id_field()).chain(columns.iter().copied()) {
        if let Some(value) = row.remove(column) {
            picked.insert(column.to_owned(), value);
        }
    }
    Ok(picked)
}

/// Resolves `record_widget` for record `id` in `range`; its failure is its envelope's error.
async fn resolve_item(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    record_widget: &dyn ErasedRecordWidget,
    row: &Row,
    range: Option<Range>,
    export: bool,
) -> ItemResult {
    let mut q = widget::query(rt, record_widget as &dyn Widget, range);
    if export {
        q = q.for_export();
    }
    let outcome = match record_widget.resolve_record(ctx, row, &q).await {
        Ok(data) => match data.checked_with_cap(record_widget.shape(), usize::from(record_widget.max_rows())) {
            Ok(data) => ItemOutcome::Data(data),
            Err(error) => ItemOutcome::Error(ErrorBody::of(&error, &ctx.trace_id)),
        },
        Err(error) => ItemOutcome::Error(ErrorBody::of(&error, &ctx.trace_id)),
    };
    widget::widget_envelope(
        record_widget as &dyn Widget,
        range,
        q.period(),
        outcome,
        ctx.timezone_name(),
    )
}

/// The range for `item` given `asked`: the default without one, `422` for one it doesn't offer.
fn range_for(record_widget: &dyn ErasedRecordWidget, asked: Option<Range>) -> BackroomResult<Option<Range>> {
    let ranges = record_widget.ranges();
    match asked {
        None => Ok(record_widget.default_range()),
        Some(_) if ranges.is_empty() => Err(BackroomError::invalid_field("range", "This item has no ranges.")),
        Some(range) if ranges.contains(&range) => Ok(Some(range)),
        Some(_) => Err(BackroomError::invalid_field(
            "range",
            "This item doesn't offer that range.",
        )),
    }
}

/// `GET /resources/{slug}/records/{id}/widgets/{widget}?range=`: one record widget. The widget
/// must be discoverable and the record visible (a scoped `Get` of live rows); either failure is
/// the `404` of a missing record. A range the widget doesn't offer is `422`. The widget's own
/// failure is its envelope's error.
///
/// # Errors
///
/// `404` as above, `422` for the range.
pub async fn resolve_one(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    widget_id: &str,
    range: Option<&str>,
) -> BackroomResult<ItemResult> {
    resolve_one_as(rt, ctx, slug, id, widget_id, range, false).await
}

/// [`resolve_one`], or with `export` its CSV: after the widget's and the record's
/// visibility, the export gate (the parent resource included), then the parent row again under
/// `Op::Get ∩ Op::Export` (outside it, the same `404`) and the reads in the export scope.
///
/// # Errors
///
/// As [`resolve_one`]; with `export`, `400` for a widget that isn't a table and `403` as the gate.
pub(crate) async fn resolve_one_as(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    widget_id: &str,
    range: Option<&str>,
    export: bool,
) -> BackroomResult<ItemResult> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let found = discovered(rt, ctx, res).await;
    let record_widget = found
        .iter()
        .find(|record_widget| record_widget.id() == widget_id)
        .ok_or(BackroomError::NotFound)?;
    let mut row = picked_row(res, ctx, id, &record_widget.record(), false).await?;
    if export {
        widget::export_gate(rt, ctx, record_widget.as_ref() as &dyn Widget, Some(res)).await?;
        row = picked_row(res, ctx, id, &record_widget.record(), true).await?;
    }
    let range = range_for(record_widget.as_ref(), crate::metric::parse_range(range)?)?;
    let mut result = resolve_item(rt, ctx, record_widget.as_ref(), &row, range, export).await;
    widget::side_maps_for(rt, ctx, std::slice::from_mut(&mut result), export).await;
    Ok(result)
}

/// `GET /resources/{slug}/records/{id}/widgets?range=`: the discoverable record widgets (or those `names`
/// selects), resolved four at a time in declaration order. When the record isn't visible or no
/// widget is discoverable, the `404` of a missing record: the aggregate never tells a hidden record
/// from one without widgets.
///
/// # Errors
///
/// `404` as above or for an unknown name, `422` for an empty `names` or a range no selected widget
/// offers.
pub async fn resolve_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    names: Option<&[String]>,
    range: Option<&str>,
) -> BackroomResult<Vec<ItemResult>> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let found = discovered(rt, ctx, res).await;
    if found.is_empty() {
        return Err(BackroomError::NotFound);
    }
    let selected: Vec<&Arc<dyn ErasedRecordWidget>> = match names {
        Some([]) => return Err(BackroomError::invalid_field("names", "Give at least one widget id.")),
        Some(names) => {
            if names
                .iter()
                .any(|name| !found.iter().any(|record_widget| record_widget.id() == name))
            {
                return Err(BackroomError::NotFound);
            }
            found
                .into_iter()
                .filter(|record_widget| names.iter().any(|name| name == record_widget.id()))
                .collect()
        }
        None => found,
    };
    let mut columns: Vec<&'static str> = Vec::new();
    for record_widget in &selected {
        for column in record_widget.record() {
            if !columns.contains(&column) {
                columns.push(column);
            }
        }
    }
    let row = picked_row(res, ctx, id, &columns, false).await?;
    let asked = crate::metric::parse_range(range)?;
    if let Some(asked) = asked
        && !selected
            .iter()
            .any(|record_widget| record_widget.ranges().contains(&asked))
    {
        return Err(BackroomError::invalid_field(
            "range",
            "No selected widget offers that range.",
        ));
    }
    let rows: Vec<(Row, Option<Range>)> = selected
        .iter()
        .map(|record_widget| {
            // Each widget's `Picked` holds exactly its own columns and the key.
            let own: Row = std::iter::once(res.id_field())
                .chain(record_widget.record())
                .filter_map(|column| row.get(column).map(|value| (column.to_owned(), value.clone())))
                .collect();
            let range = asked
                .filter(|range| record_widget.ranges().contains(range))
                .or_else(|| record_widget.default_range());
            (own, range)
        })
        .collect();
    let pending: Vec<BoxFuture<'_, ItemResult>> = selected
        .iter()
        .zip(&rows)
        .map(|(record_widget, (own, range))| {
            Box::pin(resolve_item(rt, ctx, record_widget.as_ref(), own, *range, false)) as BoxFuture<'_, ItemResult>
        })
        .collect();
    let mut results: Vec<ItemResult> = futures::stream::iter(pending).buffered(4).collect().await;
    widget::side_maps(rt, ctx, &mut results).await;
    Ok(results)
}
