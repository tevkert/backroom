//! Pages and settings: a page is header actions plus an ordered list of sections,
//! boards of its own widgets and metrics, and record sections, each a complete boundary resolved
//! on the server by an opaque section id. A page has no write path of its own: a section's `PATCH`
//! is the kernel update (`update_with_guard`) on the bound key.
//!
//! ```ignore
//! pub fn operations() -> Page {
//!     Page::new("operations", "Operations")
//!         .group("Shop")
//!         .icon("activity")
//!         .action::<Order>("check_import")
//!         .widget(runtime_health)
//!         .metric::<Order>("revenue")
//!         .span(2)
//! }
//!
//! pub fn shop_settings() -> Page {
//!     Page::settings::<ShopSettings>(1).action::<ShopSettings>("clear_caches")
//! }
//! ```

use std::any::TypeId;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::layout::{Entry, Flow, Layout, Placed, Span};
use crate::resource::{ErasedResource, Row};
use crate::schema::{FieldType, WriteOp};
use crate::security::enforce;
use crate::security::{Op, can_read_field, can_write_field_on};
use crate::widget::{Board, Widget};

/// A model named in a page's declaration, resolved to its one resource at boot.
#[derive(Clone, Copy, Debug)]
struct ModelRef {
    id: TypeId,
    name: &'static str,
}

impl ModelRef {
    fn of<M: 'static>() -> Self {
        Self {
            id: TypeId::of::<M>(),
            name: std::any::type_name::<M>().rsplit("::").next().unwrap_or("?"),
        }
    }
}

/// A declared block, in order.
#[derive(Clone)]
enum Draft {
    /// Consecutive `.widget` / `.metric` calls.
    Board {
        entries: Vec<Entry>,
        widgets: Vec<Arc<dyn Widget>>,
    },
    /// `.record::<M>(key)` / `.record_for::<M>(key)`.
    Record {
        model: ModelRef,
        key: SectionKey,
        id: String,
        read_only: bool,
    },
    /// `.action_group(..)`, `.actions_inline(..)` and their `_of::<M>` forms (`model`
    /// `None`: the page's own actions).
    Actions {
        id: String,
        label: Option<String>,
        inline: bool,
        model: Option<ModelRef>,
        names: Vec<String>,
    },
}

/// A page: built in code, registered with `BackroomPanel::page`, checked at boot.
#[derive(Clone)]
pub struct Page {
    id: String,
    title: String,
    settings: Option<ModelRef>,
    group: Option<String>,
    nav_order: i32,
    icon: Option<String>,
    navigation: bool,
    description: Option<String>,
    roles: Option<Vec<String>>,
    human_only: bool,
    columns: u8,
    flow: Flow,
    poll: Option<Duration>,
    actions: Vec<(ModelRef, String)>,
    /// The page's own standalone actions.
    standalone_actions: Vec<Arc<dyn crate::action::ErasedAction>>,
    blocks: Vec<Draft>,
    /// The tab of each block (`None` for a shared block, above the tabs).
    block_tabs: Vec<Option<usize>>,
    /// The tabs, `(id, label)`, in order.
    tabs: Vec<(String, String)>,
    records: usize,
    /// Action groups so far, for `actions-{n}`.
    groups: usize,
    errors: Vec<String>,
    /// Page-wide filters.
    filters: Vec<crate::board_filter::BoardFilter>,
    /// The navigation badge: a resource's list or one of its views, and the tone.
    badge: Option<(ModelRef, Option<String>, crate::widget::Tone)>,
    /// The extension element that renders the page's body.
    element: Option<String>,
}

/// One tab of a page, built in [`Page::tab`]: the page's block methods, its blocks shown
/// only while the tab is. Filters, roles, header actions, columns, flow and poll stay on the page.
#[derive(Debug)]
pub struct PageTab {
    page: Page,
}

impl PageTab {
    /// As [`Page::resource_list`].
    #[must_use]
    pub fn resource_list(self, list: crate::ResourceList) -> Self {
        Self {
            page: self.page.resource_list(list),
        }
    }

    /// As [`Page::widget`].
    #[must_use]
    pub fn widget<W: Widget>(self, widget: W) -> Self {
        Self {
            page: self.page.widget(widget),
        }
    }

    /// As [`Page::metric`].
    #[must_use]
    pub fn metric<M: 'static>(self, name: &str) -> Self {
        Self {
            page: self.page.metric::<M>(name),
        }
    }

    /// As [`Page::record`].
    #[must_use]
    pub fn record<M: 'static>(self, key: impl ToString) -> Self {
        Self {
            page: self.page.record::<M>(key),
        }
    }

    /// As [`Page::record_for`].
    #[must_use]
    pub fn record_for<M: 'static>(self, key: impl Fn(&AdminContext) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            page: self.page.record_for::<M>(key),
        }
    }

    /// As [`Page::span`].
    #[must_use]
    pub fn span(self, span: impl Into<Span>) -> Self {
        Self {
            page: self.page.span(span),
        }
    }

    /// As [`Page::rows`].
    #[must_use]
    pub fn rows(self, rows: u8) -> Self {
        Self {
            page: self.page.rows(rows),
        }
    }

    /// As [`Page::section_id`].
    #[must_use]
    pub fn section_id(self, id: impl Into<String>) -> Self {
        Self {
            page: self.page.section_id(id),
        }
    }

    /// As [`Page::read_only`].
    #[must_use]
    pub fn read_only(self) -> Self {
        Self {
            page: self.page.read_only(),
        }
    }

    /// As [`Page::action_group`].
    #[must_use]
    pub fn action_group(self, label: impl Into<String>, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            page: self.page.action_group(label, names),
        }
    }

    /// As [`Page::action_group_of`].
    #[must_use]
    pub fn action_group_of<M: 'static>(
        self,
        label: impl Into<String>,
        names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            page: self.page.action_group_of::<M>(label, names),
        }
    }

    /// As [`Page::actions_inline`].
    #[must_use]
    pub fn actions_inline(self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            page: self.page.actions_inline(names),
        }
    }

    /// As [`Page::actions_inline_of`].
    #[must_use]
    pub fn actions_inline_of<M: 'static>(self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            page: self.page.actions_inline_of::<M>(names),
        }
    }
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("id", &self.id)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl Page {
    /// A page with `id` (`[a-z0-9][a-z0-9-]{0,39}`, unique among pages) and `title`, in the sidebar
    /// and ⌘K, ungrouped, with a 4-column dense board.
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            settings: None,
            group: None,
            nav_order: 0,
            icon: None,
            navigation: true,
            description: None,
            roles: None,
            human_only: false,
            columns: 4,
            flow: Flow::Dense,
            poll: None,
            actions: Vec::new(),
            standalone_actions: Vec::new(),
            blocks: Vec::new(),
            block_tabs: Vec::new(),
            tabs: Vec::new(),
            records: 0,
            groups: 0,
            errors: Vec::new(),
            filters: Vec::new(),
            badge: None,
            element: None,
        }
    }

    /// A tab `id` (`[a-z0-9][a-z0-9-]{0,39}`, unique on the page) labelled `label`,
    /// holding the blocks `build` declares. Blocks before the first tab are shared and shown above
    /// the tabs; a block after a tab belongs in a tab.
    #[must_use]
    pub fn tab(
        mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        build: impl FnOnce(PageTab) -> PageTab,
    ) -> Self {
        let id = id.into();
        let index = self.tabs.len();
        let mut inner = Self::new("", "");
        inner.records = self.records;
        inner.groups = self.groups;
        let inner = build(PageTab { page: inner }).page;
        self.records = inner.records;
        self.groups = inner.groups;
        self.errors.extend(inner.errors);
        if inner.blocks.is_empty() {
            self.errors.push(format!("tab `{id}` has no blocks"));
        }
        for block in inner.blocks {
            self.blocks.push(block);
            self.block_tabs.push(Some(index));
        }
        self.tabs.push((id, label.into()));
        self
    }

    /// Records the shared-block rule: after a tab, a block outside any tab is an error.
    fn after_tab(&mut self) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let error = "blocks after a tab belong in a tab".to_owned();
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
        true
    }

    /// The settings page of `M`: `M`'s slug and label, under "Settings" with the
    /// settings icon, and the record section `settings` for record `key`. Boot requires `M`'s
    /// store to update.
    #[must_use]
    pub fn settings<M: 'static>(key: impl ToString) -> Self {
        let mut page = Self::new("", "");
        page.settings = Some(ModelRef::of::<M>());
        page.group = Some("Settings".to_owned());
        page.icon = Some("settings".to_owned());
        page.record::<M>(key).section_id("settings")
    }

    /// [`settings`](Self::settings) with a key resolved per request, such as the actor's own
    /// profile: `Page::settings_for::<User>(|ctx| ctx.actor.user_key::<i64>().map(|k| k.to_string()))`.
    /// `None` hides the section, and the page with it when nothing else on it shows.
    #[must_use]
    pub fn settings_for<M: 'static>(key: impl Fn(&AdminContext) -> Option<String> + Send + Sync + 'static) -> Self {
        let mut page = Self::new("", "");
        page.settings = Some(ModelRef::of::<M>());
        page.group = Some("Settings".to_owned());
        page.icon = Some("settings".to_owned());
        page.record_for::<M>(key).section_id("settings")
    }

    /// The sidebar group.
    #[must_use]
    pub fn group(mut self, name: impl Into<String>) -> Self {
        self.group = Some(name.into());
        self
    }

    /// The page's place inside its navigation group: items sort by ascending weight (default
    /// `0`), and equal weights keep their usual order (resources, then nav links, then pages).
    #[must_use]
    pub fn nav_order(mut self, order: i32) -> Self {
        self.nav_order = order;
        self
    }

    /// The sidebar icon (one of the panel's icons).
    #[must_use]
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    /// Whether the sidebar lists it (default: yes). ⌘K always does.
    #[must_use]
    pub const fn navigation(mut self, shown: bool) -> Self {
        self.navigation = shown;
        self
    }

    /// One static line for MCP's `pages_list` (never row data).
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Renders the page's body (its sections, tabs and their contents) with extension
    /// element `tag`, declared with `Extension::element` on the panel. The header, the header actions
    /// and the filter bar stay; the standard body is the fallback. The blocks, roles and MCP tools
    /// are unchanged: the element gets them as feeds.
    #[must_use]
    pub fn element(mut self, tag: impl Into<String>) -> Self {
        self.element = Some(tag.into());
        self
    }

    /// Only actors holding one of `roles` see it. Without it, a page is visible to whoever sees one
    /// of its blocks.
    #[must_use]
    pub fn roles<I, S>(mut self, roles: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// A navigation badge counting the list of the resource over `M` (as its own badge
    /// counts, under the actor's `List` scope), shown to whom the page admits; none at zero.
    #[must_use]
    pub fn badge<M: 'static>(mut self, tone: crate::widget::Tone) -> Self {
        self.badge = Some((ModelRef::of::<M>(), None, tone));
        self
    }

    /// As [`badge`](Self::badge), counting the view `view` of the resource over `M` (none for an
    /// actor the view isn't available to).
    #[must_use]
    pub fn badge_view<M: 'static>(mut self, view: impl Into<String>, tone: crate::widget::Tone) -> Self {
        self.badge = Some((ModelRef::of::<M>(), Some(view.into()), tone));
        self
    }

    /// Keeps it to people: agents and services neither list nor open it. Without it, they see the
    /// page as anyone with their roles does, each block applying its own `human_only` and roles.
    #[must_use]
    pub const fn human_only(mut self) -> Self {
        self.human_only = true;
        self
    }

    /// Its boards' columns (1–6, default 4).
    #[must_use]
    pub const fn columns(mut self, columns: u8) -> Self {
        self.columns = columns;
        self
    }

    /// Its boards' flow.
    #[must_use]
    pub const fn flow(mut self, flow: Flow) -> Self {
        self.flow = flow;
        self
    }

    /// Its boards' default refresh interval (at least 5 seconds).
    #[must_use]
    pub const fn poll(mut self, interval: Duration) -> Self {
        self.poll = Some(interval);
        self
    }

    /// A filter above the page, shared by all its boards (a date range or a select),
    /// read by the widgets that declare it and the metrics that bind it.
    #[must_use]
    pub fn filter(mut self, filter: crate::board_filter::BoardFilter) -> Self {
        self.filters.push(filter);
        self
    }

    fn place(mut self, item: Placed, widget: Option<Arc<dyn Widget>>) -> Self {
        if self.after_tab() {
            return self;
        }
        if !matches!(self.blocks.last(), Some(Draft::Board { .. })) {
            self.blocks.push(Draft::Board {
                entries: Vec::new(),
                widgets: Vec::new(),
            });
            self.block_tabs.push(None);
        }
        if let Some(Draft::Board { entries, widgets }) = self.blocks.last_mut() {
            entries.push(Entry {
                item,
                span: None,
                rows: None,
            });
            if let Some(widget) = widget {
                widgets.push(widget);
            }
        }
        self
    }

    /// Adds a full-width resource list below the current board's grid.
    #[must_use]
    pub fn resource_list(self, list: crate::ResourceList) -> Self {
        self.place(Placed::List(Box::new(list)), None)
    }

    /// A board item: widget `widget`, owned by this page (never on the dashboard because of it).
    #[must_use]
    pub fn widget<W: Widget>(self, widget: W) -> Self {
        let id = widget.id();
        self.place(Placed::Widget(id), Some(Arc::new(widget)))
    }

    /// A board item: metric `name` of the resource over `M`.
    #[must_use]
    pub fn metric<M: 'static>(self, name: &str) -> Self {
        let model = ModelRef::of::<M>();
        self.place(
            Placed::ModelMetric {
                model: model.id,
                model_name: model.name,
                name: name.to_owned(),
            },
            None,
        )
    }

    fn last_entry(&mut self) -> Option<&mut Entry> {
        match self.blocks.last_mut() {
            Some(Draft::Board { entries, .. }) => entries.last_mut(),
            _ => None,
        }
    }

    /// The last board item's columns.
    #[must_use]
    pub fn span(mut self, span: impl Into<Span>) -> Self {
        let span = span.into();
        match self.last_entry() {
            Some(entry) => entry.span = Some(span),
            None => self
                .errors
                .push("`.span(..)` needs an item before it (a widget or a metric)".to_owned()),
        }
        self
    }

    /// The last board item's rows (1–12).
    #[must_use]
    pub fn rows(mut self, rows: u8) -> Self {
        match self.last_entry() {
            Some(entry) => entry.rows = Some(rows),
            None => self
                .errors
                .push("`.rows(..)` needs an item before it (a widget or a metric)".to_owned()),
        }
        self
    }

    /// A header action: standalone action `name` of the resource over `M`, with its own form and
    /// route.
    #[must_use]
    pub fn action<M: 'static>(mut self, name: &str) -> Self {
        self.actions.push((ModelRef::of::<M>(), name.to_owned()));
        self
    }

    /// A header action the page owns: a standalone action (`#[backroom::action(
    /// standalone, ..)]`) run, approved, queued and audited as resource `page.{id}`'s, admitted only
    /// to whom the page admits. Its name is unique among the page's header actions.
    #[must_use]
    pub fn standalone_action<A: crate::action::Action>(mut self, action: A) -> Self {
        self.standalone_actions.push(crate::action::erase(action));
        self
    }

    /// A record section: record `key` of the resource over `M`, its form. The key stays on the
    /// server; the section is known by its id (`record-<n>` unless `.section_id(..)` follows).
    #[must_use]
    pub fn record<M: 'static>(self, key: impl ToString) -> Self {
        self.record_block::<M>(SectionKey::Fixed(key.to_string()))
    }

    /// A record section whose key is resolved per request from what the context holds (the
    /// actor's profile, the tenant's settings): `ctx.actor.user_key::<i64>()`, `ctx.tenant_key()`
    /// or a claim. `None` means the actor has no record here, and hides the section; a key that
    /// isn't one of the resource's acts as `None`. The key never leaves the server.
    #[must_use]
    pub fn record_for<M: 'static>(self, key: impl Fn(&AdminContext) -> Option<String> + Send + Sync + 'static) -> Self {
        self.record_block::<M>(SectionKey::Dynamic(Arc::new(key)))
    }

    fn record_block<M: 'static>(mut self, key: SectionKey) -> Self {
        if self.after_tab() {
            return self;
        }
        self.records += 1;
        self.blocks.push(Draft::Record {
            model: ModelRef::of::<M>(),
            key,
            id: format!("record-{}", self.records),
            read_only: false,
        });
        self.block_tabs.push(None);
        self
    }

    /// A titled card of buttons, one per action `names` names: the page's own actions
    /// (declared with [`standalone_action`](Self::standalone_action)), which then leave the header.
    /// Its section id is `actions-{n}` unless [`section_id`](Self::section_id) follows.
    #[must_use]
    pub fn action_group(self, label: impl Into<String>, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.actions_block(Some(label.into()), false, None, names)
    }

    /// As [`action_group`](Self::action_group), for standalone actions of the resource over `M`.
    #[must_use]
    pub fn action_group_of<M: 'static>(
        self,
        label: impl Into<String>,
        names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.actions_block(Some(label.into()), false, Some(ModelRef::of::<M>()), names)
    }

    /// One input form shared by the page's own actions `names` (one submit button
    /// each). They take one input type and the same option inputs (checked at boot).
    #[must_use]
    pub fn actions_inline(self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.actions_block(None, true, None, names)
    }

    /// As [`actions_inline`](Self::actions_inline), for standalone actions of the resource over
    /// `M`.
    #[must_use]
    pub fn actions_inline_of<M: 'static>(self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.actions_block(None, true, Some(ModelRef::of::<M>()), names)
    }

    fn actions_block(
        mut self,
        label: Option<String>,
        inline: bool,
        model: Option<ModelRef>,
        names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        if self.after_tab() {
            return self;
        }
        self.groups += 1;
        self.blocks.push(Draft::Actions {
            id: format!("actions-{}", self.groups),
            label,
            inline,
            model,
            names: names.into_iter().map(Into::into).collect(),
        });
        self.block_tabs.push(None);
        self
    }

    fn last_record(&mut self) -> Option<(&mut String, &mut bool)> {
        self.blocks.iter_mut().rev().find_map(|block| match block {
            Draft::Record { id, read_only, .. } => Some((id, read_only)),
            Draft::Board { .. } | Draft::Actions { .. } => None,
        })
    }

    /// The id of the last record section or action group (`[a-z0-9-]{1,40}`, unique on the page).
    #[must_use]
    pub fn section_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        let slot = self.blocks.iter_mut().rev().find_map(|block| match block {
            Draft::Record { id, .. } | Draft::Actions { id, .. } => Some(id),
            Draft::Board { .. } => None,
        });
        match slot {
            Some(slot) => *slot = id,
            None => self
                .errors
                .push("`.section_id(..)` needs a record section or an action group before it".to_owned()),
        }
        self
    }

    /// The last record section is read-only for everyone and has no write path (required for a
    /// resource without an `AtomicStore`).
    #[must_use]
    pub fn read_only(mut self) -> Self {
        match self.last_record() {
            Some((_, read_only)) => *read_only = true,
            None => self
                .errors
                .push("`.read_only()` needs a record section before it".to_owned()),
        }
        self
    }
}

// --- resolved at boot ---------------------------------------------------------------------------

/// Resolves a record section's key for one request: `None` means this actor has no record here.
pub type RecordKeyFn = dyn Fn(&AdminContext) -> Option<String> + Send + Sync;

/// A record section's key: bound at declaration, or resolved per request.
#[derive(Clone)]
pub(crate) enum SectionKey {
    Fixed(String),
    Dynamic(Arc<RecordKeyFn>),
}

impl std::fmt::Debug for SectionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fixed(key) => f.debug_tuple("Fixed").field(key).finish(),
            Self::Dynamic(_) => f.write_str("Dynamic"),
        }
    }
}

/// A record section, resolved: its resource and its key.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub(crate) id: String,
    pub(crate) page: String,
    pub(crate) slug: String,
    pub(crate) key: SectionKey,
    pub(crate) read_only: bool,
    pub(crate) title: String,
}

/// A board, resolved: its layout and its own widgets.
#[derive(Clone)]
pub(crate) struct PageBoard {
    pub(crate) layout: Layout,
    pub(crate) widgets: Vec<Arc<dyn Widget>>,
}

/// An action group, resolved: its actions' resource (`page.{id}` for the page's own).
#[derive(Clone, Debug)]
pub(crate) struct ActionGroup {
    pub(crate) id: String,
    pub(crate) label: Option<String>,
    pub(crate) inline: bool,
    pub(crate) slug: String,
    pub(crate) names: Vec<String>,
}

/// A block, resolved.
#[derive(Clone)]
pub(crate) enum Block {
    Board(PageBoard),
    Record(Section),
    Actions(ActionGroup),
}

/// A page, resolved at boot.
#[derive(Clone)]
pub(crate) struct Resolved {
    pub(crate) id: String,
    pub(crate) title: String,
    /// A settings page: `id` is the slug of the resource whose one record it edits.
    pub(crate) settings: bool,
    pub(crate) group: Option<String>,
    pub(crate) nav_order: i32,
    pub(crate) icon: Option<String>,
    pub(crate) navigation: bool,
    pub(crate) description: Option<String>,
    admission: crate::page_actions::Admission,
    pub(crate) columns: u8,
    /// The page's own actions, as header actions `(page.{id}, name)`.
    pub(crate) page_actions: Vec<(String, String)>,
    /// Header actions: (resource slug, action name).
    pub(crate) actions: Vec<(String, String)>,
    pub(crate) blocks: Vec<Block>,
    /// Each block's tab (`None`: shared).
    pub(crate) block_tabs: Vec<Option<usize>>,
    /// The tabs, `(id, label)`.
    pub(crate) tabs: Vec<(String, String)>,
    /// Page-wide filters.
    pub(crate) filters: Vec<crate::board_filter::BoardFilter>,
    /// `page:{id}`, the board in a cache key.
    pub(crate) board_key: String,
    /// The badge's resource, view and tone.
    pub(crate) badge: Option<(String, Option<String>, crate::widget::Tone)>,
    /// The page body's extension element.
    pub(crate) element: Option<String>,
}

impl Resolved {
    /// The page's boards, in order.
    pub(crate) fn boards(&self) -> Vec<Board<'_>> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                Block::Board(board) => Some(Board {
                    layout: &board.layout,
                    widgets: &board.widgets,
                    filters: &self.filters,
                    key: &self.board_key,
                }),
                Block::Record(_) | Block::Actions(_) => None,
            })
            .collect()
    }

    /// The id of the tab whose board places the item `id` (`None`: a board outside the tabs, or no
    /// board of this page).
    pub(crate) fn item_tab(&self, id: &str) -> Option<&str> {
        self.blocks
            .iter()
            .zip(&self.block_tabs)
            .find_map(|(block, tab)| {
                let Block::Board(board) = block else { return None };
                let placed = board.layout.items.iter().any(|item| match item {
                    crate::layout::LayoutItem::Widget { index, .. } => board.widgets[*index].id() == id,
                    crate::layout::LayoutItem::Metric { slug, name, .. } => {
                        id.strip_prefix("metric:").and_then(|rest| rest.split_once(':'))
                            == Some((slug.as_str(), name.as_str()))
                    }
                    crate::layout::LayoutItem::Governance => false,
                });
                placed.then_some(*tab)
            })
            .flatten()
            .and_then(|tab| self.tabs.get(tab))
            .map(|(tab, _)| tab.as_str())
    }

    /// Tags each of `items` with the tab holding it ([`item_tab`](Self::item_tab)).
    fn tag_tabs(&self, items: &mut [crate::data::ItemResult]) {
        for item in items {
            item.tab = self.item_tab(&item.id).map(str::to_owned);
        }
    }

    fn section(&self, id: &str) -> Option<&Section> {
        self.blocks.iter().find_map(|block| match block {
            Block::Record(section) if section.id == id => Some(section),
            _ => None,
        })
    }

    /// The page's widgets, for the boot checks.
    /// Who the page admits.
    pub(crate) const fn admission(&self) -> &crate::page_actions::Admission {
        &self.admission
    }

    pub(crate) fn widgets(&self) -> impl Iterator<Item = &Arc<dyn Widget>> {
        self.blocks.iter().flat_map(|block| match block {
            Block::Board(board) => board.widgets.iter(),
            Block::Record(_) | Block::Actions(_) => [].iter(),
        })
    }
}

pub(crate) fn valid_page_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 40
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn valid_section_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn owner(resources: &[Arc<dyn ErasedResource>], model: ModelRef) -> Option<&Arc<dyn ErasedResource>> {
    let owners: Vec<&Arc<dyn ErasedResource>> = resources
        .iter()
        .filter(|res| res.store().model_type() == Some(model.id))
        .collect();
    match owners.as_slice() {
        [res] => Some(*res),
        _ => None,
    }
}

/// Whether `key` parses as a key of `res` (an integer key in its canonical digits).
fn parses_as_key(res: &dyn ErasedResource, key: &str) -> bool {
    // An empty key names no record, whatever the store's decoder makes of it.
    if key.is_empty() {
        return false;
    }
    // The store's own key decoder first (a UUID typo fails, a `u64` above
    // `i64::MAX` passes); the key field's type for a store that doesn't say.
    if let Some(decoded) = res.store().decodes_key(key) {
        return decoded;
    }
    match res.field(res.id_field()).map(|field| &field.kind) {
        Some(FieldType::Integer) => key.parse::<i64>().is_ok_and(|parsed| parsed.to_string() == key),
        Some(_) => !key.is_empty(),
        None => false,
    }
}

/// One action group, checked: a label on a card, at least one action, each named
/// once and standalone; an inline form's actions take one input type and the same option inputs.
#[allow(clippy::too_many_arguments)]
fn action_group(
    page: &Page,
    page_id: &str,
    id: &str,
    label: Option<&String>,
    inline: bool,
    model: Option<ModelRef>,
    names: &[String],
    resources: &[Arc<dyn ErasedResource>],
) -> Result<ActionGroup, String> {
    let what = if inline {
        "the inline actions"
    } else {
        "the action group"
    };
    if label.is_some_and(|label| label.trim().is_empty()) {
        return Err(format!("{what} `{id}` needs a label"));
    }
    if names.is_empty() {
        return Err(format!("{what} `{id}` has no action"));
    }
    let (slug, actions): (String, &[Arc<dyn crate::action::ErasedAction>]) = match model {
        Some(model) => {
            let res = owner(resources, model)
                .ok_or_else(|| format!("{what} `{id}`: no resource is backed by `{}`", model.name))?;
            (res.slug().to_owned(), res.actions())
        }
        None => (crate::page_actions::slug_of(page_id), &page.standalone_actions),
    };
    let mut found: Vec<&Arc<dyn crate::action::ErasedAction>> = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if names[..index].contains(name) {
            return Err(format!("{what} `{id}` names `{name}` twice"));
        }
        let Some(action) = actions.iter().find(|action| action.name() == name) else {
            return Err(match model {
                Some(_) => format!("{what} `{id}`: `{slug}` has no action `{name}`"),
                None => {
                    format!("{what} `{id}`: the page has no action `{name}`; declare it with `.standalone_action(..)`")
                }
            });
        };
        if action.target() != crate::action::ActionTarget::Standalone {
            return Err(format!(
                "{what} `{id}`: the action `{name}` of `{slug}` isn't standalone"
            ));
        }
        if !action.placement_views().is_empty() {
            return Err(format!("{what} `{id}`: action `{name}` cannot be restricted to a view"));
        }
        found.push(action);
    }
    if inline && let [first, rest @ ..] = found.as_slice() {
        let options = |action: &Arc<dyn crate::action::ErasedAction>| {
            let mut names = action.option_inputs().to_vec();
            names.sort_unstable();
            names
        };
        let uploads = |action: &Arc<dyn crate::action::ErasedAction>| {
            let mut uploads = action.upload_inputs();
            uploads.sort_unstable_by_key(|(name, _)| *name);
            uploads
        };
        for other in rest {
            if other.input_type() != first.input_type() {
                return Err(format!(
                    "{what} `{id}` share one input form; `{}` and `{}` take different inputs",
                    first.name(),
                    other.name()
                ));
            }
            if options(other) != options(first) {
                return Err(format!(
                    "{what} `{id}` share one input form; `{}` and `{}` have different option inputs",
                    first.name(),
                    other.name()
                ));
            }
            // One form's files go to whichever action is clicked, so every
            // action of the group takes them alike.
            if uploads(other) != uploads(first) {
                return Err(format!(
                    "{what} `{id}` share one input form; `{}` and `{}` declare different upload inputs",
                    first.name(),
                    other.name()
                ));
            }
            // One form renders each input once, so every action of the group names the same
            // element on it.
            let elements = |action: &Arc<dyn crate::action::ErasedAction>| {
                let mut elements = action.input_elements().to_vec();
                elements.sort_unstable();
                elements
            };
            if elements(other) != elements(first) {
                return Err(format!(
                    "{what} `{id}` share one input form; `{}` and `{}` render their inputs with different elements",
                    first.name(),
                    other.name()
                ));
            }
        }
    }
    Ok(ActionGroup {
        id: id.to_owned(),
        label: label.cloned(),
        inline,
        slug,
        names: names.to_vec(),
    })
}

/// Resolves the declared pages against the resources. Widget checks that
/// need the runtime run in `BackroomPanel`'s validation.
///
/// # Errors
///
/// Each page's first problem.
pub(crate) fn resolve(
    pages: &[Page],
    resources: &[Arc<dyn ErasedResource>],
) -> Result<Vec<Arc<Resolved>>, Vec<String>> {
    let mut resolved: Vec<Arc<Resolved>> = Vec::new();
    // Every valid id seen, a page that fails later included, so its repeat is still reported.
    let mut ids: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for page in pages {
        let mut one = || -> Result<(), String> {
            let (id, title) = match page.settings {
                Some(model) => {
                    let res = owner(resources, model).ok_or_else(|| {
                        format!(
                            "`Page::settings::<{}>`: no resource is backed by `{}`",
                            model.name, model.name
                        )
                    })?;
                    if !res.store().capabilities().update {
                        return Err(format!(
                            "page `{}`: `Page::settings` needs a store that updates; `{}`'s doesn't",
                            res.slug(),
                            res.slug()
                        ));
                    }
                    (res.slug().to_owned(), res.label().to_owned())
                }
                None => (page.id.clone(), page.title.clone()),
            };
            let scope = format!("page `{id}`");
            let fail = |message: String| Err(format!("{scope}: {message}"));
            if let Some(error) = page.errors.first() {
                return fail(error.clone());
            }
            if !valid_page_id(&id) {
                return fail("an id is 1 to 40 of `a-z`, `0-9` and `-`, starting with a letter or a digit".to_owned());
            }
            if ids.contains(&id) {
                return Err(format!("page `{id}` is declared twice"));
            }
            ids.push(id.clone());
            if page.blocks.is_empty() && page.actions.is_empty() && page.standalone_actions.is_empty() {
                return Err(format!("page `{id}` has no section and no action"));
            }
            if !(1..=6).contains(&page.columns) {
                return fail(format!("`columns` takes 1 to 6, not {}", page.columns));
            }
            if page.poll.is_some_and(|poll| poll < Duration::from_secs(5)) {
                return fail("`poll` must be at least 5 seconds".to_owned());
            }
            // Tab ids and labels.
            for (index, (tab, label)) in page.tabs.iter().enumerate() {
                if !valid_page_id(tab) {
                    return fail(format!(
                        "a tab id is 1 to 40 of `a-z`, `0-9` and `-`, starting with a letter or a digit (got `{tab}`)"
                    ));
                }
                if page.tabs[..index].iter().any(|(seen, _)| seen == tab) {
                    return fail(format!("tab `{tab}` is declared twice"));
                }
                if label.trim().is_empty() {
                    return fail(format!("tab `{tab}` needs a label"));
                }
            }
            let mut actions = Vec::new();
            for (model, name) in &page.actions {
                let Some(res) = owner(resources, *model) else {
                    return fail(format!(
                        "`.action::<{}>(\"{name}\")`: no resource is backed by `{}`",
                        model.name, model.name
                    ));
                };
                let Some(action) = res.actions().iter().find(|action| action.name() == name) else {
                    return fail(format!("`{}` has no action `{name}`", res.slug()));
                };
                if action.target() != crate::action::ActionTarget::Standalone {
                    return fail(format!("the action `{name}` of `{}` isn't standalone", res.slug()));
                }
                if !action.placement_views().is_empty() {
                    return fail(format!("header action `{name}` cannot be restricted to a view"));
                }
                actions.push((res.slug().to_owned(), name.clone()));
            }
            let mut blocks = Vec::new();
            let mut items: Vec<String> = Vec::new();
            let mut sections: Vec<String> = Vec::new();
            // The page's own actions placed in a group, which leave the header.
            let mut grouped: Vec<String> = Vec::new();
            for draft in &page.blocks {
                match draft {
                    Draft::Board { entries, widgets } => {
                        let layout = crate::layout::resolve_board(
                            &scope,
                            (page.columns, page.flow, page.poll),
                            entries,
                            widgets,
                            resources,
                        )?;
                        for item in &layout.items {
                            let item_id = match item {
                                crate::layout::LayoutItem::Widget { index, .. } => widgets[*index].id().to_owned(),
                                crate::layout::LayoutItem::Metric { slug, name, .. } => format!("metric:{slug}:{name}"),
                                crate::layout::LayoutItem::Governance => continue,
                            };
                            if items.contains(&item_id) {
                                return fail(format!("the item `{item_id}` is placed twice"));
                            }
                            items.push(item_id);
                        }
                        blocks.push(Block::Board(PageBoard {
                            layout,
                            widgets: widgets.clone(),
                        }));
                    }
                    Draft::Record {
                        model,
                        key,
                        id: section,
                        read_only,
                    } => {
                        let Some(res) = owner(resources, *model) else {
                            return fail(format!(
                                "`.record::<{}>(..)`: no resource is backed by `{}`",
                                model.name, model.name
                            ));
                        };
                        if !valid_section_id(section) {
                            return fail(format!(
                                "a section id is 1 to 40 of `a-z`, `0-9` and `-` (got `{section}`)"
                            ));
                        }
                        if sections.contains(section) {
                            return fail(format!("section `{section}` is declared twice"));
                        }
                        sections.push(section.clone());
                        let slug = res.slug();
                        if let SectionKey::Fixed(key) = key
                            && !parses_as_key(res.as_ref(), key)
                        {
                            return fail(format!("section `{section}`: `{key}` isn't a key of `{slug}`"));
                        }
                        if !read_only && res.atomic_store().is_none() {
                            return fail(format!(
                                "section `{section}`: `{slug}` has no AtomicStore (a ModelStore on the default connection, or \
                             Resource::atomic_store()); declare the section `.read_only()`"
                            ));
                        }
                        // Belongs-to and many-to-many fields alike.
                        if let Some(field) = res.fields().iter().find(|field| match &field.kind {
                            FieldType::Relation(relation) => relation.target_resource == slug,
                            FieldType::Many(many) => many.target_resource == slug,
                            _ => false,
                        }) {
                            return fail(format!(
                                "section `{section}`: `{slug}` has a relation field to itself (`{}`), whose labels would carry its keys",
                                field.name
                            ));
                        }
                        blocks.push(Block::Record(Section {
                            id: section.clone(),
                            page: id.clone(),
                            slug: slug.to_owned(),
                            key: key.clone(),
                            read_only: *read_only,
                            title: res.label().to_owned(),
                        }));
                    }
                    Draft::Actions {
                        id: section,
                        label,
                        inline,
                        model,
                        names,
                    } => {
                        if !valid_section_id(section) {
                            return fail(format!(
                                "a section id is 1 to 40 of `a-z`, `0-9` and `-` (got `{section}`)"
                            ));
                        }
                        if sections.contains(section) {
                            return fail(format!("section `{section}` is declared twice"));
                        }
                        sections.push(section.clone());
                        let group = action_group(page, &id, section, label.as_ref(), *inline, *model, names, resources)
                            .map_err(|message| format!("{scope}: {message}"))?;
                        if model.is_none() {
                            grouped.extend(group.names.iter().cloned());
                        }
                        blocks.push(Block::Actions(group));
                    }
                }
            }
            let badge = match &page.badge {
                None => None,
                Some((model, view, tone)) => {
                    let Some(res) = owner(resources, *model) else {
                        return fail(format!(
                            "`.badge::<{}>(..)`: no resource is backed by `{}`",
                            model.name, model.name
                        ));
                    };
                    if let Some(view) = view
                        && !res.views().iter().any(|def| &def.name == view)
                    {
                        return fail(format!("`.badge_view(..)`: `{}` has no view `{view}`", res.slug()));
                    }
                    Some((res.slug().to_owned(), view.clone(), *tone))
                }
            };
            // The resolved id (a settings page's comes from its resource), so two pages never share cache keys.
            let board_key = format!("page:{id}");
            let page_actions = page
                .standalone_actions
                .iter()
                .filter(|action| !grouped.iter().any(|name| name == action.name()))
                .map(|action| (crate::page_actions::slug_of(&id), action.name().to_owned()))
                .collect();
            resolved.push(Arc::new(Resolved {
                id,
                title,
                settings: page.settings.is_some(),
                group: page.group.clone(),
                nav_order: page.nav_order,
                icon: page.icon.clone(),
                navigation: page.navigation,
                description: page.description.clone(),
                admission: admission(page),
                columns: page.columns,
                page_actions,
                actions,
                blocks,
                block_tabs: page.block_tabs.clone(),
                tabs: page.tabs.clone(),
                filters: page.filters.clone(),
                board_key,
                badge,
                element: page.element.clone(),
            }));
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(resolved)
}

// --- visibility ----------------------------------------------------------------------------

/// The registered page `id` (a testing build can withdraw one, for the guard's test).
fn find<'a>(rt: &'a PanelRuntime, id: &str) -> Option<&'a Arc<Resolved>> {
    #[cfg(feature = "testing")]
    if crate::testing::page_withdrawn(id) {
        return None;
    }
    rt.pages().iter().find(|page| page.id == id)
}

/// Whether the page itself admits `ctx`'s actor: `.roles` and `.human_only()`.
pub(crate) fn admits(page: &Resolved, ctx: &AdminContext) -> bool {
    page.admission.admits(ctx)
}

fn admission(page: &Page) -> crate::page_actions::Admission {
    crate::page_actions::Admission {
        roles: page.roles.clone(),
        human_only: page.human_only,
    }
}

/// The id a page resolves to: its own, or a settings page's resource slug.
fn resolved_id(page: &Page, resources: &[Arc<dyn ErasedResource>]) -> Option<String> {
    match page.settings {
        Some(model) => owner(resources, model).map(|res| res.slug().to_owned()),
        None => Some(page.id.clone()),
    }
}

/// The pre-scan, after discovery and before the tenancy settles: an action owner
/// (`page.{id}`) for each page with its own actions. Each action is standalone, and its name is
/// unique among the page's own actions and its `.action::<M>(..)` header actions.
pub(crate) fn owners(
    pages: &[Page],
    resources: &[Arc<dyn ErasedResource>],
) -> Result<Vec<Arc<dyn ErasedResource>>, Vec<String>> {
    let mut owners: Vec<Arc<dyn ErasedResource>> = Vec::new();
    let mut problems = Vec::new();
    for page in pages {
        if page.standalone_actions.is_empty() {
            continue;
        }
        // An unresolvable settings page fails in page resolution with its own message.
        let Some(id) = resolved_id(page, resources) else {
            continue;
        };
        let title = if page.settings.is_some() {
            resources
                .iter()
                .find(|res| res.slug() == id)
                .map_or_else(|| id.clone(), |res| res.label().to_owned())
        } else {
            page.title.clone()
        };
        for (index, action) in page.standalone_actions.iter().enumerate() {
            let one = || -> Result<(), String> {
                let name = action.name();
                if action.target() != crate::action::ActionTarget::Standalone {
                    return Err(format!(
                        "page `{id}`: `.standalone_action(..)` takes a standalone action; `{name}` runs on records"
                    ));
                }
                if !action.placement_views().is_empty() {
                    return Err(format!(
                        "page `{id}`: header action `{name}` cannot be restricted to a view"
                    ));
                }
                if page.standalone_actions[..index]
                    .iter()
                    .any(|other| other.name() == name)
                {
                    return Err(format!("page `{id}`: the page action `{name}` is declared twice"));
                }
                if page.actions.iter().any(|(_, header)| header == name) {
                    return Err(format!(
                        "page `{id}`: the page action `{name}` has the name of a header action"
                    ));
                }
                if let Some(problem) = crate::action::options_problem(action.as_ref()) {
                    return Err(format!("page `{id}`: action `{name}`: {problem}"));
                }
                if let Some(problem) = crate::action_when::problem(action.as_ref()) {
                    return Err(format!("page `{id}`: action `{name}`: {problem}"));
                }
                if action.input_schema().is_err() {
                    return Err(format!("page `{id}`: action `{name}`: its input has no JSON schema"));
                }
                Ok(())
            };
            if let Err(problem) = one() {
                problems.push(problem);
            }
        }
        if owners.iter().any(|owner| owner.page_owner() == Some(id.as_str())) {
            // Two pages with one id fail in page resolution.
            continue;
        }
        owners.push(Arc::new(crate::page_actions::PageActions::new(
            &id,
            &title,
            admission(page),
            page.standalone_actions.clone(),
        )));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(owners)
}

impl Section {
    /// The section's key for `ctx`'s request: a fixed one, or the resolver's when it is one of
    /// `res`'s keys. A resolved key that isn't is logged (never its value) and acts as `None`.
    fn key_for(&self, res: &dyn ErasedResource, ctx: &AdminContext) -> Option<String> {
        match &self.key {
            SectionKey::Fixed(key) => Some(key.clone()),
            SectionKey::Dynamic(resolve) => {
                let key = resolve(ctx)?;
                if parses_as_key(res, &key) {
                    Some(key)
                } else {
                    tracing::warn!(
                        page = %self.page,
                        section = %self.id,
                        resource = %self.slug,
                        "backroom: a record section's key resolver gave a value that isn't a key; the section is hidden"
                    );
                    None
                }
            }
        }
    }
}

/// Whether `ctx`'s actor sees `section`: it has a key for this actor, `Get` isn't denied and the
/// key field is readable. Returns the resource and the key.
async fn section_open(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    section: &Section,
) -> Option<(Arc<dyn ErasedResource>, String)> {
    let res = rt.resource(&section.slug)?;
    let key = section.key_for(res.as_ref(), ctx)?;
    let key_readable = res
        .field(res.id_field())
        .is_some_and(|field| can_read_field(&ctx.actor, field));
    (key_readable && enforce::authorize(res.as_ref(), ctx, Op::Get).await.is_ok()).then(|| (Arc::clone(res), key))
}

/// The header actions `ctx`'s actor would be offered: (slug, name).
async fn open_actions<'a>(rt: &PanelRuntime, ctx: &AdminContext, page: &'a Resolved) -> Vec<&'a (String, String)> {
    let mut open = Vec::new();
    // The page's own actions after the resources' ones.
    for pair in page.actions.iter().chain(&page.page_actions) {
        let (slug, name) = pair;
        let Some(res) = rt.resource(slug) else { continue };
        let Some(action) = res.actions().iter().find(|action| action.name() == name) else {
            continue;
        };
        if crate::approvals::action_available(res.as_ref(), action.as_ref(), ctx).await {
            open.push(pair);
        }
    }
    open
}

/// One visible block of a page.
enum Seen<'a> {
    /// A board, its visible items, and its tab.
    Board(
        &'a PageBoard,
        Vec<crate::wire::manifest::BoardItem>,
        Vec<crate::wire::manifest::ResourceListEntry>,
        Option<usize>,
    ),
    /// A record section, its resource, and its tab.
    Record(&'a Section, Arc<dyn ErasedResource>, Option<usize>),
    /// An action group, the entries of the actions the actor may run, and its tab.
    Actions(&'a ActionGroup, Vec<crate::wire::manifest::HeaderAction>, Option<usize>),
}

/// What of `page` `ctx`'s actor sees: `None` when the page isn't admitted or nothing is visible.
async fn seen<'a>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &'a Resolved,
) -> Option<(Vec<&'a (String, String)>, Vec<Seen<'a>>)> {
    if !admits(page, ctx) {
        return None;
    }
    let actions = open_actions(rt, ctx, page).await;
    let mut blocks = Vec::new();
    for (block, tab) in page.blocks.iter().zip(&page.block_tabs) {
        let tab = *tab;
        match block {
            Block::Board(board) => {
                let items = crate::widget::board_items(
                    rt,
                    ctx,
                    Board {
                        layout: &board.layout,
                        widgets: &board.widgets,
                        filters: &page.filters,
                        key: &page.board_key,
                    },
                )
                .await;
                let lists = crate::resource_list::entries(rt, ctx, &board.layout.lists).await;
                if !items.is_empty() || !lists.is_empty() {
                    blocks.push(Seen::Board(board, items, lists, tab));
                }
            }
            Block::Record(section) => {
                if let Some((res, _)) = section_open(rt, ctx, section).await {
                    blocks.push(Seen::Record(section, res, tab));
                }
            }
            Block::Actions(group) => {
                let pairs: Vec<(String, String)> = group
                    .names
                    .iter()
                    .map(|name| (group.slug.clone(), name.clone()))
                    .collect();
                let mut open = Vec::new();
                for pair in &pairs {
                    if let Some(res) = rt.resource(&pair.0)
                        && let Some(action) = res.actions().iter().find(|action| action.name() == pair.1)
                        && crate::approvals::action_available(res.as_ref(), action.as_ref(), ctx).await
                    {
                        open.push(pair);
                    }
                }
                let entries = header_actions(rt, ctx, &open).await;
                if !entries.is_empty() {
                    blocks.push(Seen::Actions(group, entries, tab));
                }
            }
        }
    }
    (!actions.is_empty() || !blocks.is_empty()).then_some((actions, blocks))
}

/// Whether `ctx`'s actor may update through `section` at all (static: no row read).
async fn may_update(ctx: &AdminContext, section: &Section, res: &dyn ErasedResource) -> bool {
    !section.read_only && res.store().capabilities().update && enforce::authorize(res, ctx, Op::Update).await.is_ok()
}

/// The projected update schema of `section` for `ctx`'s actor, without the key: `null` when the
/// actor may not update through it.
async fn update_schema(rt: &PanelRuntime, ctx: &AdminContext, section: &Section, res: &dyn ErasedResource) -> Value {
    if !may_update(ctx, section, res).await {
        return Value::Null;
    }
    let fields: Vec<_> = res
        .fields()
        .iter()
        .filter(|field| field.name != res.id_field() && can_write_field_on(&ctx.actor, field, WriteOp::Update))
        .collect();
    let projected: Vec<_> = fields
        .into_iter()
        .map(|f| crate::fields::when::resolved(ctx, res.fields(), f))
        .collect();
    let mut schema = crate::schema::record_schema(projected.iter().map(|f| f.as_ref()), WriteOp::Update);
    crate::relations::put_write_schemas(rt, ctx, res, crate::relations::EligibleOp::Set, &mut schema).await;
    schema
}

/// A section's `update_schema` as MCP carries it: through `sanitize_for_mcp` like
/// every MCP schema, so no `x-admin*` hint (the SPA's alone, `x-admin.element` included) reaches an
/// agent. `null` (the caller may not update) stays `null`.
///
/// # Errors
///
/// A schema `sanitize_for_mcp` refuses, which the profile never builds: an internal error rather than
/// the raw schema.
fn mcp_update_schema(schema: Value) -> BackroomResult<Value> {
    if schema.is_null() {
        return Ok(schema);
    }
    crate::schema::mcp_sanitize::sanitize_for_mcp(&schema)
        .map(Value::Object)
        .map_err(|error| BackroomError::Internal(format!("a page section's update schema: {error}")))
}

/// A record section's inline schema: the projected field schemas without the key, and the form
/// layout projected over the same fields (the tabs and panels holding one of them).
async fn section_schema(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
) -> (
    Vec<crate::wire::manifest::FieldSchema>,
    crate::wire::manifest::FormLayout,
) {
    let availability = crate::relations::availability_or_none(rt, ctx, res)
        .await
        .with_inline(crate::security::enforce::readable_inline(rt, ctx, res).await);
    let fields = crate::schema::record_fields(rt, ctx, res, &availability)
        .await
        .into_iter()
        .filter(|field| field.admin.name != res.id_field())
        .map(|mut field| {
            if res.field(&field.admin.name).is_some_and(|f| f.dependent.is_some()) {
                field.admin.dependent_options(Some(true));
            }
            field
        })
        .collect();
    let visible: Vec<_> = enforce::visible_fields_with(res, ctx, &availability)
        .await
        .into_iter()
        .filter(|field| field.name != res.id_field())
        .collect();
    (fields, crate::fields::layout::manifest(&res.layout(), &visible))
}

/// The manifest's `pages`: each page `ctx`'s actor may see, with its visible blocks.
pub(crate) async fn manifest(rt: &PanelRuntime, ctx: &AdminContext) -> Vec<crate::wire::manifest::PageManifest> {
    let mut pages = Vec::new();
    for page in rt.pages() {
        pages.extend(projected(rt, ctx, page).await);
    }
    pages
}

/// The page `id` as the manifest shows it to `ctx`'s actor. The caller gives a context with its
/// own form day (`AdminContext::fresh_form`), as the manifest does.
///
/// # Errors
///
/// `404` for a page the actor doesn't see, or that doesn't exist.
pub(crate) async fn page_manifest(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
) -> BackroomResult<crate::wire::manifest::PageManifest> {
    let page = find(rt, id).ok_or(BackroomError::NotFound)?;
    projected(rt, ctx, page).await.ok_or(BackroomError::NotFound)
}

/// `page` with its visible blocks, or `None` when `ctx`'s actor doesn't see it.
async fn projected(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &Resolved,
) -> Option<crate::wire::manifest::PageManifest> {
    use crate::wire::manifest::{ActionsSection, BoardSection, PageManifest, PageSection, PageTabEntry, RecordSection};
    let (actions, blocks) = seen(rt, ctx, page).await?;
    let mut sections = Vec::new();
    let mut tabs: Vec<Vec<PageSection>> = page.tabs.iter().map(|_| Vec::new()).collect();
    for block in blocks {
        let tab = match &block {
            Seen::Board(_, _, _, tab) | Seen::Record(_, _, tab) | Seen::Actions(_, _, tab) => *tab,
        };
        let section = match block {
            Seen::Board(board, items, resource_lists, _) => PageSection::Board(BoardSection {
                resource_lists,
                kind: "board",
                columns: board.layout.columns,
                flow: board.layout.flow,
                poll: board.layout.poll.map(|p| p.as_secs()),
                items,
            }),
            Seen::Actions(group, entries, _) => PageSection::Actions(ActionsSection {
                kind: "actions",
                id: group.id.clone(),
                label: group.label.clone(),
                inline: group.inline,
                actions: entries,
            }),
            Seen::Record(section, res, _) => {
                let (fields, layout) = section_schema(rt, ctx, res.as_ref()).await;
                let update_schema = update_schema(rt, ctx, section, res.as_ref()).await;
                PageSection::Record(RecordSection {
                    kind: "record",
                    section: section.id.clone(),
                    title: section.title.clone(),
                    resource: section.slug.clone(),
                    fields,
                    layout,
                    update_schema: update_schema.as_object().cloned(),
                    abilities: crate::wire::records::SectionAbilities {
                        update: !update_schema.is_null(),
                    },
                })
            }
        };
        match tab {
            Some(tab) => tabs[tab].push(section),
            None => sections.push(section),
        }
    }
    let tabs: Vec<_> = page
        .tabs
        .iter()
        .zip(tabs)
        .filter(|(_, sections)| !sections.is_empty())
        .map(|((id, label), sections)| PageTabEntry {
            id: id.clone(),
            label: label.clone(),
            sections,
        })
        .collect();
    Some(PageManifest {
        id: page.id.clone(),
        title: page.title.clone(),
        group: page.group.clone(),
        icon: page.icon.clone(),
        nav: page.navigation,
        columns: page.columns,
        filters: crate::widget::filter_entries(rt, ctx, &page.boards()).await,
        actions: header_actions(rt, ctx, &actions).await,
        sections,
        nav_order: (page.nav_order != 0).then_some(page.nav_order),
        badge: page.badge.is_some().then_some(true),
        element: page.element.clone(),
        tabs: (!tabs.is_empty()).then_some(tabs),
    })
}

/// The manifest's header actions of a page: each with the action's manifest
/// entry as `schema` and its resource's labels, so a page doesn't depend on the resource being
/// in the manifest (a viewer may run an action without `List`).
async fn header_actions(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    actions: &[&(String, String)],
) -> Vec<crate::wire::manifest::HeaderAction> {
    let mut entries = Vec::new();
    for (slug, name) in actions.iter().copied() {
        let Some(res) = rt.resource(slug) else { continue };
        let Some(action) = res.actions().iter().find(|action| action.name() == name) else {
            continue;
        };
        let Some(schema) = crate::http::api::action_entry(res.as_ref(), action.as_ref(), ctx).await else {
            continue;
        };
        entries.push(crate::wire::manifest::HeaderAction {
            resource: slug.clone(),
            action: name.clone(),
            schema,
            resource_label: res.label().into(),
            resource_plural_label: res.plural_label().into(),
        });
    }
    entries
}

// --- items ------------------------------------------------------------------------------------------

/// The page `id` when `ctx`'s actor sees it, else `404`.
async fn visible_page<'a>(rt: &'a PanelRuntime, ctx: &AdminContext, id: &str) -> BackroomResult<&'a Arc<Resolved>> {
    let page = find(rt, id).ok_or(BackroomError::NotFound)?;
    if seen(rt, ctx, page).await.is_none() {
        return Err(BackroomError::NotFound);
    }
    Ok(page)
}

/// `GET /pages/{page}/items`: the page's items `ids` names (every visible one without), resolved
/// four at a time, as `/widgets` resolves the dashboard's.
///
/// # Errors
///
/// `404` for a hidden page or item, and as `/widgets`.
pub(crate) async fn items(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    ids: Option<&[String]>,
    ask: &crate::widget::Ask<'_>,
) -> BackroomResult<Vec<crate::data::ItemResult>> {
    let page = visible_page(rt, ctx, page).await?;
    let mut items = crate::widget::resolve_all_in(rt, ctx, &page.boards(), ids, ask).await?;
    page.tag_tabs(&mut items);
    Ok(items)
}

/// `GET /pages/{page}/filters/{name}/options`: a page filter's provider options, after
/// the page's own gate.
///
/// # Errors
///
/// `404` for a hidden page, and as [`crate::widget::filter_options`].
pub(crate) async fn filter_options(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    name: &str,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<crate::provider::Offered>> {
    let page = visible_page(rt, ctx, page).await?;
    crate::widget::filter_options(rt, ctx, &page.boards(), name, q, limit).await
}

/// `GET /pages/{page}/items/{item}`: one item, as `/widgets/{id}`.
///
/// # Errors
///
/// `404` for a hidden page or item, and as `/widgets/{id}`.
pub(crate) async fn item(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    id: &str,
    ask: &crate::widget::Ask<'_>,
) -> BackroomResult<crate::data::ItemResult> {
    let page = visible_page(rt, ctx, page).await?;
    let mut item = crate::widget::resolve_one_in(rt, ctx, &page.boards(), id, ask).await?;
    page.tag_tabs(std::slice::from_mut(&mut item));
    Ok(item)
}

// --- sections ----------------------------------------------------------------------------------

/// The section `section` of page `page`, after the static checks (no data read, no audit row):
/// the page is registered and admits the actor, and the actor sees the section. Else `404`.
async fn open_section<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    section: &str,
) -> BackroomResult<(&'a Section, Arc<dyn ErasedResource>, String)> {
    let page = find(rt, page).ok_or(BackroomError::NotFound)?;
    if !admits(page, ctx) {
        return Err(BackroomError::NotFound);
    }
    let section = page.section(section).ok_or(BackroomError::NotFound)?;
    let (res, key) = section_open(rt, ctx, section).await.ok_or(BackroomError::NotFound)?;
    Ok((section, res, key))
}

/// The static gate of a section write: the page, the section, its resource and
/// key field ([`open_section`]), and that it isn't read-only. It runs before the body or the
/// version is looked at, so a hidden or read-only section is the masking `404` whatever was sent.
///
/// # Errors
///
/// The masking `404`.
pub(crate) async fn section_gate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    section: &str,
) -> BackroomResult<()> {
    let (section, ..) = open_section(rt, ctx, page, section).await?;
    if section.read_only {
        return Err(BackroomError::NotFound);
    }
    Ok(())
}

/// A refusal of a section read: the masking `404`.
fn masked(error: BackroomError) -> BackroomError {
    match error {
        BackroomError::Forbidden(_) | BackroomError::NotFound => BackroomError::NotFound,
        other => other,
    }
}

/// A section's opaque version (S3.7): `HMAC-SHA256(app key, section id ‖ 0x00 ‖ ordinary
/// version)`, its first 16 bytes, base64url without padding (22 characters).
fn section_version(section: &str, ordinary: &str) -> BackroomResult<String> {
    use base64::Engine as _;
    let key = laravel::config()
        .app
        .key
        .clone()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| BackroomError::Internal("page sections need the application key (APP_KEY)".to_owned()))?;
    let mut message = section.as_bytes().to_vec();
    message.push(0);
    message.extend_from_slice(ordinary.as_bytes());
    let mac = crate::crypto::hmac_sha256(key.as_bytes(), &message);
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&mac[..16]))
}

/// Constant-time equality of two versions.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether `ctx`'s actor's scoped `Update` finds the section's row (`key`) now.
async fn editable(ctx: &AdminContext, section: &Section, res: &dyn ErasedResource, key: &str) -> bool {
    if section.read_only || !res.store().capabilities().update {
        return false;
    }
    let Ok(scope) = enforce::authorize(res, ctx, Op::Update).await else {
        return false;
    };
    let live = ctx.with_trashed(crate::context::Trashed::Without);
    matches!(res.store().get(&live, key.to_owned(), scope).await, Ok(Some(_)))
}

/// A section reply: the record's projection without its key, its labels and relation
/// affordances, the opaque version and `editable`; no links.
fn reply(
    res: &dyn ErasedResource,
    mut data: Value,
    parts: (enforce::Labels, std::collections::BTreeMap<String, Value>, Vec<String>),
    version: String,
    editable: bool,
) -> crate::wire::records::SectionReply {
    if let Value::Object(object) = &mut data {
        object.remove(res.id_field());
    }
    let (labels, relations, truncated) = parts;
    crate::wire::records::SectionReply {
        data,
        labels,
        version,
        editable,
        relations,
        truncated,
    }
}

/// `GET /pages/{page}/sections/{section}`: what the record's `GET` answers, with the key
/// stripped, no links, the opaque version, and `editable`.
///
/// # Errors
///
/// The masking `404` for a hidden page or section, a missing record or one outside the actor's
/// scoped `Get`.
pub(crate) async fn section_get(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    section: &str,
) -> BackroomResult<crate::wire::records::SectionReply> {
    let (section, res, key) = open_section(rt, ctx, page, section).await?;
    let record = enforce::get_fields(rt, ctx, &section.slug, &key, None)
        .await
        .map_err(masked)?;
    let version = section_version(&section.id, &record.version)?;
    let editable = editable(ctx, section, res.as_ref(), &key).await;
    Ok(reply(
        res.as_ref(),
        record.data,
        (record.labels, record.relations, record.truncated),
        version,
        editable,
    ))
}

/// `PATCH /pages/{page}/sections/{section}`: the static checks, the required section
/// version, then the kernel update on the bound key with the section's guard.
///
/// # Errors
///
/// The static `404` (no audit row), `422` without a version, `409` for a stale or altered one,
/// the authorization `403`, the locked read's and the guard's `404`, and the kernel update's errors.
pub(crate) async fn section_update(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    section: &str,
    data: Row,
    version: Option<&str>,
) -> BackroomResult<Value> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let page_id = page.to_owned();
    let (section, res, key) = open_section(rt, ctx, page, section).await?;
    if section.read_only {
        return Err(BackroomError::NotFound);
    }
    let Some(version) = version.filter(|version| !version.is_empty()) else {
        return Err(BackroomError::invalid_field("version", msg!("refusal.section_reload")));
    };
    let current = enforce::get_fields(rt, ctx, &section.slug, &key, None)
        .await
        .map_err(masked)?;
    if !same(&section_version(&section.id, &current.version)?, version) {
        return Err(BackroomError::RecordChanged);
    }
    let guard_rt = rt.clone();
    let (section_id, bound_key, id_field) = (section.id.clone(), key.clone(), res.id_field().to_owned());
    let guard: Box<enforce::WriteGuard> = Box::new(move |_, row| {
        let bound = row
            .and_then(|row| row.get(&id_field))
            .and_then(enforce::key_text)
            .is_some_and(|text| text == bound_key);
        let registered = find(&guard_rt, &page_id).is_some_and(|page| page.section(&section_id).is_some());
        let result = if bound && registered {
            Ok(())
        } else {
            Err(BackroomError::NotFound)
        };
        Box::pin(std::future::ready(result))
    });
    let written = enforce::update_with_guard(
        rt,
        ctx,
        &section.slug,
        &key,
        data,
        Some(&current.version),
        Some(guard.as_ref()),
    )
    .await?;
    if written.is_saved_without_data() {
        return Ok(serde_json::to_value(&written)?);
    }
    let version = section_version(&section.id, &written.version)?;
    let editable = editable(ctx, section, res.as_ref(), &key).await;
    let section_reply = reply(
        res.as_ref(),
        written.data.clone(),
        (
            written.labels.clone(),
            written.relations.clone(),
            written.truncated.clone(),
        ),
        version,
        editable,
    );
    let body = crate::wire::records::SectionWritten {
        section: section_reply,
        abilities: crate::wire::records::SectionAbilities {
            update: may_update(ctx, section, res.as_ref()).await,
        },
    };
    Ok(serde_json::to_value(&body)?)
}

/// The file of `field` in a section's record (`GET /pages/{page}/sections/{section}/files/{field}`):
/// the static checks, then `files::locate` on the bound key.
///
/// # Errors
///
/// The uniform `404` for every refusal; `503` for a storage outage.
pub(crate) async fn section_file(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    page: &str,
    section: &str,
    field: &str,
) -> BackroomResult<crate::files::serve::Located> {
    let (section, _, key) = open_section(rt, ctx, page, section).await?;
    crate::files::serve::locate(
        rt,
        ctx,
        crate::files::serve::Holder::Record {
            slug: &section.slug,
            id: &key,
        },
        field,
        crate::context::Trashed::Without,
    )
    .await
}

// --- MCP -------------------------------------------------------------------------------------

/// Whether `ctx`'s actor sees some page (`pages_list`, `pages_get`).
pub(crate) async fn any_visible(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    for page in rt.pages() {
        if seen(rt, ctx, page).await.is_some() {
            return true;
        }
    }
    false
}

/// Whether `ctx`'s actor may update some visible section (`pages_update`).
pub(crate) async fn any_updatable(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    for page in rt.pages() {
        let Some((_, blocks)) = seen(rt, ctx, page).await else {
            continue;
        };
        for block in blocks {
            if let Seen::Record(section, res, _) = block
                && may_update(ctx, section, res.as_ref()).await
            {
                return true;
            }
        }
    }
    false
}

/// `pages_list`: each visible page's id, title, description, item catalog lines, header action
/// tools and sections (`{ section, title, resource, update_schema }`).
///
/// # Errors
///
/// A failure of the item catalog.
pub(crate) async fn mcp_list(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Value> {
    let mut pages = Vec::new();
    for page in rt.pages() {
        let Some((actions, blocks)) = seen(rt, ctx, page).await else {
            continue;
        };
        let items = crate::widget::catalog_in(rt, ctx, &page.boards()).await?;
        let mut sections = Vec::new();
        let mut grouped: Vec<(String, String)> = Vec::new();
        let tabs = mcp_tabs(rt, page, &blocks);
        for block in blocks {
            match block {
                Seen::Record(section, res, _) => {
                    sections.push(json!({
                        "section": section.id,
                        "title": section.title,
                        "resource": section.slug,
                        "update_schema": mcp_update_schema(update_schema(rt, ctx, section, res.as_ref()).await)?,
                    }));
                }
                Seen::Board(..) => {}
                // A group's actions are the page's action tools too.
                Seen::Actions(group, entries, _) => {
                    grouped.extend(entries.into_iter().map(|entry| (group.slug.clone(), entry.action)));
                }
            }
        }
        pages.push(json!({
            "id": page.id,
            "title": page.title,
            "description": page.description,
            "filters": crate::widget::filter_entries(rt, ctx, &page.boards()).await,
            "items": items,
            // The real tool names, as the registry dispatches them.
            "actions": actions
                .iter()
                .copied()
                .chain(grouped.iter())
                .filter_map(|(slug, name)| rt.tools().action(slug, name))
                .collect::<Vec<_>>(),
            "sections": sections,
        }));
        if !tabs.is_empty()
            && let Some(entry) = pages.last_mut()
        {
            entry["tabs"] = Value::Array(tabs);
        }
    }
    Ok(json!({ "pages": pages }))
}

/// The tabs of `page` that hold something the actor sees in `blocks`: each one's id and label with
/// its item ids, record section ids and, when it has any, action tool names. A tab of only actions
/// shows nowhere else but on those actions.
fn mcp_tabs(rt: &PanelRuntime, page: &Resolved, blocks: &[Seen<'_>]) -> Vec<Value> {
    #[derive(Clone, Default)]
    struct Held {
        items: Vec<Value>,
        sections: Vec<Value>,
        actions: Vec<Value>,
    }
    let mut held = vec![Held::default(); page.tabs.len()];
    for block in blocks {
        match block {
            Seen::Record(section, _, Some(tab)) => held[*tab].sections.push(json!(section.id)),
            Seen::Board(_, items, _, Some(tab)) => {
                held[*tab].items.extend(items.iter().map(|item| Value::from(item.id())));
            }
            Seen::Actions(group, entries, Some(tab)) => held[*tab].actions.extend(
                entries
                    .iter()
                    .filter_map(|entry| rt.tools().action(&group.slug, &entry.action))
                    .map(Value::from),
            ),
            Seen::Record(_, _, None) | Seen::Board(_, _, _, None) | Seen::Actions(_, _, None) => {}
        }
    }
    page.tabs
        .iter()
        .zip(held)
        .filter(|(_, held)| !held.items.is_empty() || !held.sections.is_empty() || !held.actions.is_empty())
        .map(|((id, label), held)| {
            let mut entry = json!({ "id": id, "label": label, "items": held.items, "sections": held.sections });
            if !held.actions.is_empty() {
                entry["actions"] = Value::Array(held.actions);
            }
            entry
        })
        .collect()
}

/// `pages_get { id, items?, range? }`: the page's items (as `widgets`), each visible record
/// section as `{ section, title, resource, update_schema, data, version, editable }` (or
/// `unavailable: true`), every action, and the page's visible tabs as `pages_list` answers them.
///
/// # Errors
///
/// `404` for a hidden page, and as `widgets`.
pub(crate) async fn mcp_get(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    id: &str,
    ids: Option<&[String]>,
    ask: &crate::widget::Ask<'_>,
) -> BackroomResult<Value> {
    let page = visible_page(rt, ctx, id).await?;
    let mut items = crate::widget::resolve_all_in(rt, ctx, &page.boards(), ids, ask).await?;
    page.tag_tabs(&mut items);
    for item in &mut items {
        item.actors = None;
    }
    let mut sections = Vec::new();
    let mut tabs = Vec::new();
    let mut actions: Vec<Value> = Vec::new();
    let mut add_action = |slug: &str, name: &str, label: Option<&Value>, tab: Option<usize>| {
        let Some(tool) = rt.tools().action(slug, name) else {
            return;
        };
        if actions.iter().any(|known| known["tool"] == tool) {
            return;
        }
        actions.push(json!({
            "action": name,
            "label": label.cloned().unwrap_or(Value::Null),
            "tool": tool,
            "tab": tab.and_then(|tab| page.tabs.get(tab)).map(|(_, label)| label.clone()),
        }));
    };
    if let Some((header, blocks)) = seen(rt, ctx, page).await {
        tabs = mcp_tabs(rt, page, &blocks);
        for (slug, name) in header.iter().copied() {
            let label = rt
                .resource(slug)
                .and_then(|res| res.actions().iter().find(|action| action.name() == name).cloned())
                .map(|action| json!(action.label()));
            add_action(slug, name, label.as_ref(), None);
        }
        for block in &blocks {
            if let Seen::Actions(_, entries, tab) = block {
                for entry in entries {
                    add_action(&entry.resource, &entry.action, Some(&json!(entry.schema.label)), *tab);
                }
            }
        }
        for block in blocks {
            let Seen::Record(section, res, _) = block else { continue };
            let mut entry = json!({
                "section": section.id,
                "title": section.title,
                "resource": section.slug,
                "update_schema": mcp_update_schema(update_schema(rt, ctx, section, res.as_ref()).await)?,
            });
            match section_get(rt, ctx, &page.id, &section.id).await {
                Ok(body) => {
                    entry["data"] = body.data;
                    entry["version"] = body.version.into();
                    entry["editable"] = body.editable.into();
                    entry["labels"] = serde_json::to_value(body.labels)?;
                }
                Err(BackroomError::NotFound) => entry["unavailable"] = true.into(),
                Err(error) => return Err(error),
            }
            sections.push(entry);
        }
    }
    let filters = crate::widget::filter_entries(rt, ctx, &page.boards()).await;
    let mut reply = json!({
        "id": page.id,
        "title": page.title,
        "filters": filters,
        "items": items,
        "sections": sections,
        "actions": actions,
    });
    if !tabs.is_empty() {
        reply["tabs"] = Value::Array(tabs);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_follow_their_patterns() {
        assert!(valid_page_id("operations") && valid_page_id("9-a"));
        assert!(!valid_page_id("-a") && !valid_page_id("Ops") && !valid_page_id(""));
        assert!(valid_section_id("-a") && !valid_section_id("a_b") && !valid_section_id(&"a".repeat(41)));
    }

    /// MCP's section schema drops every `x-admin*` hint, keeps `null`, and refuses a
    /// non-object rather than passing it through raw.
    #[test]
    fn mcp_update_schema_drops_the_spa_hints() {
        let schema = json!({
            "type": "object",
            "x-admin": { "layout": [] },
            "properties": { "name": { "type": "string", "x-admin": { "element": "geo-picker", "help": "x" } } },
        });
        let out = mcp_update_schema(schema).expect("an object schema sanitizes");
        assert!(!out.to_string().contains("x-admin"), "{out}");
        assert_eq!(out["properties"]["name"]["type"], "string", "{out}");
        assert_eq!(mcp_update_schema(Value::Null).ok(), Some(Value::Null));
        assert!(mcp_update_schema(json!("raw")).is_err());
    }
}
