//! List widgets: dashboard widgets placed above a resource's list with
//! `o.list_widget(..)`, after its metric cards. A placement may be synced to the list
//! (`.sync_list()`): its widget then reads the list's rows, as the full list validation builds them
//! from the request's filters, view, search and trash mode, through
//! [`Scoped::within_list`](crate::widget::Scoped::within_list).
//!
//! A list widget obeys the resource's `List` permission and its own roles, reads and `can_view`.
//! It caches on the board `list:{slug}` (never shared with the dashboard or a page), and a synced
//! one whose list has an active predicate never caches.

use std::sync::Arc;

use futures::StreamExt;
use futures::future::BoxFuture;

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::data::ItemResult;
use crate::metric::Range;
use crate::resource::ErasedResource;
use crate::security::Op;
use crate::security::enforce::{self, ListRequest, authorize};
use crate::widget::{self, ListPass, ListSync, Widget};

/// The strip's columns: a list widget's span is clamped to them, as a metric card's is.
pub(crate) const STRIP_COLUMNS: u8 = 4;

/// One list widget placement (`o.list_widget(..)`).
#[derive(Clone)]
pub struct ListWidget {
    pub(crate) widget: Arc<dyn Widget>,
    pub(crate) sync: bool,
}

impl ListWidget {
    pub(crate) fn new<W: Widget>(widget: W) -> Self {
        Self {
            widget: Arc::new(widget),
            sync: false,
        }
    }

    /// The widget.
    pub fn widget(&self) -> &dyn Widget {
        self.widget.as_ref()
    }

    /// Whether it reads the list's rows (`.sync_list()`).
    pub const fn synced(&self) -> bool {
        self.sync
    }
}

impl std::fmt::Debug for ListWidget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListWidget")
            .field("id", &self.widget.id())
            .field("sync", &self.sync)
            .finish()
    }
}

/// What `o.list_widget(..)` returns: the placement's one option.
pub struct ListPlacement<'o> {
    placed: &'o mut ListWidget,
}

impl<'o> ListPlacement<'o> {
    pub(crate) const fn new(placed: &'o mut ListWidget) -> Self {
        Self { placed }
    }

    /// Hands the widget the list's filters, view, search and trash mode: its
    /// [`within_list`](crate::widget::Scoped::within_list) reads only the list's rows. The widget
    /// must read the resource's model.
    pub fn sync_list(self) {
        self.placed.sync = true;
    }
}

/// Why `res`'s list widgets can't boot: each widget's first problem. `discarding`: the
/// default cache store discards values, so no item may declare `cache_for`.
pub(crate) fn invalid(rt: &PanelRuntime, res: &dyn ErasedResource, discarding: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for placed in res.list_widgets() {
        let mut one = || -> Option<String> {
            let widget = placed.widget();
            let id = widget.id();
            let named = |problem: String| Some(format!("list widget `{}.{id}`: {problem}", res.slug()));
            if seen.contains(&id) {
                return named("the id is used twice on the resource's list".to_owned());
            }
            seen.push(id);
            if let Some(problem) = widget::invalid(rt, widget) {
                return named(problem);
            }
            if !widget.filters().is_empty() {
                return named(
                "it reads board filters, and a list has none (the list's own filters take their place); drop `filters(..)`"
                    .to_owned(),
            );
            }
            if placed.sync {
                let model = res.store().model_type();
                if model.is_none_or(|model| !widget.reads().iter().any(|read| read.model == model)) {
                    return named(
                    "it is synced to the list but doesn't read the resource's model; declare its columns in `reads(..)`"
                        .to_owned(),
                );
                }
            }
            if discarding && widget.cache_for().is_some() {
                return named("it declares `cache_for`, but the default cache store discards values".to_owned());
            }
            None
        };
        if let Some(problem) = one() {
            problems.push(problem);
        }
    }
    problems
}

/// Whether `ctx`'s actor sees `placed` on `res`'s list: it may list the resource, and the widget's
/// roles, `human_only`, reads and `can_view` pass (the dashboard rule).
pub(crate) async fn visible(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    placed: &ListWidget,
) -> bool {
    authorize(res, ctx, Op::List).await.is_ok() && widget::visible(rt, ctx, placed.widget()).await
}

/// The list widgets of `res` `ctx`'s actor sees, in declaration order.
pub(crate) async fn discovered<'a>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &'a dyn ErasedResource,
) -> Vec<&'a ListWidget> {
    if res.list_widgets().is_empty() || authorize(res, ctx, Op::List).await.is_err() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for placed in res.list_widgets() {
        if widget::visible(rt, ctx, placed.widget()).await {
            found.push(placed);
        }
    }
    found
}

/// A cached item polls no faster than its cache.
fn poll_of(widget: &dyn Widget) -> Option<u64> {
    let poll = match (widget.poll(), widget.cache_for()) {
        (Some(poll), Some(cache_for)) => Some(poll.max(cache_for)),
        (poll, _) => poll,
    };
    poll.map(|poll| poll.as_secs())
}

/// The manifest's `resources[].list_widgets`: each visible list widget as a board item
/// (`id`, `kind`, `title`, `shape`, `span` clamped to the strip, `rows`, `poll`, `ranges`, `range`,
/// `filters`, `cache_secs`, `stats`) with `sync`.
pub(crate) async fn manifest(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> Vec<crate::wire::manifest::ListWidgetEntry> {
    let mut items = Vec::new();
    for placed in discovered(rt, ctx, res).await {
        let widget = placed.widget();
        let size = widget.size().clamped(STRIP_COLUMNS);
        items.push(crate::wire::manifest::ListWidgetEntry {
            id: widget.id().into(),
            title: widget.title().into(),
            shape: widget.shape(),
            span: size.span,
            rows: size.rows,
            ranges: widget.ranges().to_vec(),
            range: widget.default_range(),
            element: widget.element().map(str::to_owned),
            kind: "widget",
            poll: poll_of(widget),
            filters: widget.filters().iter().map(|v| (*v).to_owned()).collect(),
            cache_secs: widget.cache_for().map(|ttl| ttl.as_secs()),
            stats: widget.stats_capacity(),
            sync: placed.sync,
        });
    }
    items
}

/// One line of the MCP `{slug}_list_widgets` tool's description per visible list widget. Static
/// strings from code, never row data.
pub(crate) async fn catalog(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<String> {
    discovered(rt, ctx, res)
        .await
        .into_iter()
        .map(|placed| {
            let widget = placed.widget();
            let mut line = format!("{}: {}", widget.id(), widget.title());
            if !widget.description().is_empty() {
                line.push_str(&format!(" — {}", widget.description()));
            }
            let mut notes = Vec::new();
            let ranges: Vec<String> = widget.ranges().iter().map(|range| range.wire()).collect();
            if !ranges.is_empty() {
                notes.push(format!("ranges {}", ranges.join(", ")));
            }
            if placed.sync {
                notes.push("reads the list's filters, view, search and trash mode".to_owned());
            }
            if !notes.is_empty() {
                line.push_str(&format!(" ({})", notes.join("; ")));
            }
            line
        })
        .collect()
}

/// What a list widget request asks for beyond its items.
#[derive(Clone, Debug, Default)]
pub(crate) struct ListAsk<'r> {
    /// `range`.
    pub(crate) range: Option<&'r str>,
    /// The list's parameters (filters, view, search, trash mode): only synced items read them.
    pub(crate) list: ListRequest,
    /// `fresh`: recompute one item and refill its cache entry.
    pub(crate) fresh: bool,
    /// A malformed `fresh` or list parameter, answered after the items' visibility (`404` first).
    pub(crate) malformed: Option<BackroomError>,
}

/// The `404` of a resource the actor can't list, or one without list widgets it sees.
async fn placed<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
) -> BackroomResult<(&'a dyn ErasedResource, Vec<&'a ListWidget>)> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let found = discovered(rt, ctx, res).await;
    if found.is_empty() {
        return Err(BackroomError::NotFound);
    }
    Ok((res, found))
}

/// The list's rows for the synced ones among `selected` (validated once, as `{slug}/list` validates
/// them, and refused the same way), and whether the list has an active predicate.
async fn sync_for(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    selected: &[&ListWidget],
    request: ListRequest,
    today: jiff::civil::Date,
) -> BackroomResult<(Option<Arc<ListSync>>, bool)> {
    if !selected.iter().any(|placed| placed.sync) {
        return Ok((None, false));
    }
    let narrows = enforce::narrows_list(&request);
    let synced = crate::metric::Synced::of(rt, res, ctx, request, today).await?;
    Ok((
        Some(Arc::new(ListSync {
            model: res.store().model_type(),
            synced,
        })),
        narrows,
    ))
}

/// `placed`'s pass: synced or not, the list's rows when synced, and the cache bypass.
fn pass_for(placed: &ListWidget, sync: Option<&Arc<ListSync>>, narrows: bool) -> ListPass {
    ListPass {
        synced: placed.sync,
        sync: sync.filter(|_| placed.sync).cloned(),
        bypass: placed.sync && narrows,
    }
}

/// `GET /resources/{slug}/list-widgets/{id}?range=&<the list's parameters>`: one list widget. An
/// unknown, hidden or unlisted one is `404` (before anything else is read); then a malformed
/// parameter, a synced item's refused list query (as `{slug}/list` refuses it), and the range's
/// `422`. The item's own failure is its envelope's error.
///
/// # Errors
///
/// As above.
pub(crate) async fn resolve_one(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    ask: ListAsk<'_>,
) -> BackroomResult<ItemResult> {
    let (res, found) = placed(rt, ctx, slug).await?;
    let placed = found
        .into_iter()
        .find(|placed| placed.widget().id() == id)
        .ok_or(BackroomError::NotFound)?;
    if let Some(error) = ask.malformed {
        return Err(error);
    }
    // One read of the clock for the list and the item's window.
    let today = crate::metric::today(rt);
    let (sync, narrows) = sync_for(rt, ctx, res, &[placed], ask.list, today).await?;
    let widget = placed.widget();
    let ranges = widget.ranges();
    let range = match crate::metric::parse_range(ask.range)? {
        None => widget.default_range(),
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
    let board = board_key(res);
    let pass = pass_for(placed, sync.as_ref(), narrows);
    let mut result = widget::resolve_list_item(rt, ctx, widget, range, (&board, today, ask.fresh), pass).await;
    widget::side_maps(rt, ctx, std::slice::from_mut(&mut result)).await;
    Ok(result)
}

/// `GET /resources/{slug}/list-widgets?ids=&range=&<the list's parameters>`: the list widgets the
/// actor sees (or those `ids` names), resolved four at a time in declaration order. Each synced one
/// reads the list's rows; an unsynced one ignores the list's parameters.
///
/// # Errors
///
/// `404` for a resource the actor can't list, one without list widgets it sees, or an unknown id;
/// `422` for an empty `ids`, `fresh`, a malformed parameter, or a range no selected item offers;
/// a synced item's refused list query as `{slug}/list` refuses it.
pub(crate) async fn resolve_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    ids: Option<&[String]>,
    ask: ListAsk<'_>,
) -> BackroomResult<Vec<ItemResult>> {
    let (res, found) = placed(rt, ctx, slug).await?;
    let selected: Vec<&ListWidget> = match ids {
        Some([]) => return Err(BackroomError::invalid_field("ids", crate::i18n::msg!("item.ids_empty"))),
        Some(ids) => {
            if ids
                .iter()
                .any(|id| !found.iter().any(|placed| placed.widget().id() == id))
            {
                return Err(BackroomError::NotFound);
            }
            found
                .into_iter()
                .filter(|placed| ids.iter().any(|id| id == placed.widget().id()))
                .collect()
        }
        None => found,
    };
    if let Some(error) = ask.malformed {
        return Err(error);
    }
    if ask.fresh {
        return Err(BackroomError::invalid_field(
            "fresh",
            crate::i18n::msg!("board_filter.fresh_one"),
        ));
    }
    // One read of the clock for the list and every item's window.
    let today = crate::metric::today(rt);
    let (sync, narrows) = sync_for(rt, ctx, res, &selected, ask.list, today).await?;
    let asked = crate::metric::parse_range(ask.range)?;
    if let Some(asked) = asked
        && !selected.iter().any(|placed| placed.widget().ranges().contains(&asked))
    {
        return Err(BackroomError::invalid_field(
            "range",
            crate::i18n::msg!("item.range_none_selected"),
        ));
    }
    let board = board_key(res);
    let mut pending: Vec<BoxFuture<'_, ItemResult>> = Vec::new();
    for placed in selected {
        let widget = placed.widget();
        let range: Option<Range> = asked
            .filter(|range| widget.ranges().contains(range))
            .or_else(|| widget.default_range());
        let pass = pass_for(placed, sync.as_ref(), narrows);
        let board = board.as_str();
        pending.push(Box::pin(async move {
            widget::resolve_list_item(rt, ctx, widget, range, (board, today, false), pass).await
        }));
    }
    let mut results: Vec<ItemResult> = futures::stream::iter(pending).buffered(4).collect().await;
    widget::side_maps(rt, ctx, &mut results).await;
    Ok(results)
}

/// The board a list widget caches on: `list:{slug}`, never the dashboard's or a page's.
fn board_key(res: &dyn ErasedResource) -> String {
    format!("list:{}", res.slug())
}
