//! `GET /schema`: the manifest the SPA builds its screens from, filtered for the viewer.

mod index;
mod parts;
use crate::layout::Span;
pub use index::*;
pub use parts::*;
use serde::Serialize;
use serde_json::Value;

use crate::acting::{Limits, WhoToken};
use crate::action::ActionTarget;
use crate::action::SideEffect;
use crate::context::{AccessMode, ActorKind};
use crate::data::Shape;
use crate::impersonation::ManifestImpersonation;
use crate::metric::MetricKind;
use crate::metric::Range;
use crate::resource::StoreCapabilities;
use crate::security::enforce::{Abilities, RelatedView};
use crate::widget::Tone;

/// `GET /schema`: the panel as this actor sees it.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Manifest {
    /// Panel day used to resolve the published relative conditions.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub today: Option<String>,
    /// The panel's settings.
    pub panel: Panel,
    /// Who the manifest was built for, and what they may do.
    pub actor: Actor,
    /// The identity this manifest was built for (its `ETag` varies with it).
    pub identity: String,
    /// Where the actor stands under tenancy (`null` without tenancy).
    pub tenancy: Option<Tenancy>,
    /// The panel's assistant, for a person who has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "super::assistant::AssistantManifest"))]
    pub assistant: Option<super::assistant::AssistantManifest>,
    /// The resources the actor may list.
    pub resources: Vec<ResourceSchema>,
    /// The widgets the actor may see.
    pub widgets: Vec<WidgetEntry>,
    /// The dashboard.
    pub dashboard: DashboardManifest,
    /// The navigation links the actor may follow.
    pub nav: Vec<NavItem>,
    /// The pages the actor may see.
    pub pages: Vec<PageManifest>,
    /// The route map for API clients.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<Endpoint>"))]
    pub endpoints: Option<Vec<Endpoint>>,
    /// The wire conventions those routes share.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Conventions"))]
    pub conventions: Option<Conventions>,
}

/// One route of the schema's `endpoints`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Endpoint {
    /// Its methods, comma-separated (`PATCH, DELETE`).
    pub methods: std::borrow::Cow<'static, str>,
    /// Its template under the API's base path.
    pub path: std::borrow::Cow<'static, str>,
    /// What it does.
    pub does: &'static str,
}

/// The schema's `conventions`: what the routes share, one paragraph per topic.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Conventions {
    /// The base path.
    pub base: &'static str,
    /// The parts of this document that can be read alone.
    pub discovery: &'static str,
    /// Record keys.
    pub ids: &'static str,
    /// A list's query parameters.
    pub list: ListConventions,
    /// Abilities and capabilities.
    pub abilities: &'static str,
    /// Versions and `If-Match`.
    pub concurrency: &'static str,
    /// Writes.
    pub writes: &'static str,
    /// Actions.
    pub actions: &'static str,
    /// Approvals.
    pub approvals: &'static str,
    /// Dry runs.
    pub dry_runs: &'static str,
    /// Runs.
    pub runs: &'static str,
    /// Uploads.
    pub uploads: &'static str,
    /// Board filters.
    pub board_filters: &'static str,
    /// Dashboard and page items.
    pub items: &'static str,
    /// Errors.
    pub errors: &'static str,
}

/// A list's query parameters, each with what it does.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ListConventions {
    /// A column filter.
    #[serde(rename = "filter[{field}][{op}]={value}")]
    pub column_filter: &'static str,
    /// A named filter.
    #[serde(rename = "filter[{name}]={value}")]
    pub named_filter: &'static str,
    /// The sort.
    pub sort: &'static str,
    /// Free-text search.
    pub q: &'static str,
    /// A saved view.
    pub view: &'static str,
    /// The page.
    pub page: &'static str,
    /// The cursor of the page after another.
    pub cursor: &'static str,
    /// Rows per page.
    pub per_page: &'static str,
    /// The fields to return.
    pub fields: &'static str,
    /// The trash modes.
    pub trashed: &'static str,
}

// --- The panel and the actor ----------------------------------------------------------------------

/// The manifest's `panel`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Panel {
    /// The panel's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its brand.
    pub brand: String,
    /// Whether a requester may decide their own approval.
    pub allow_self_approval: bool,
    /// The request limits.
    pub limits: Limits,
    /// The panel's IANA time zone.
    pub timezone: String,
    /// The group order of the menu.
    pub menu_order: Vec<String>,
    /// Whether the panel may hold approvals (configuration only).
    pub has_approvals: bool,
    /// Whether the panel shows a banner.
    pub has_banner: bool,
    /// The navigation layout, absent for the sidebar.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::navigation::NavStyle"))]
    pub navigation: Option<&'static str>,
    /// Each group the viewer's manifest names, with its key.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "std::collections::BTreeMap<String, String>")
    )]
    pub group_keys: GroupKeys,
    /// The shell elements this viewer mounts, in order (absent when none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shell_elements: Vec<String>,
}

/// The manifest's `actor`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Actor {
    /// The actor's ID.
    pub id: String,
    /// The name people see.
    pub display_name: String,
    /// What kind of principal it is.
    pub kind: ActorKind,
    /// Its roles, sorted.
    pub roles: Vec<String>,
    /// Whether it may only read.
    pub read_only: bool,
    /// How its writes run.
    pub access_mode: AccessMode,
    /// The person an agent acts for.
    pub on_behalf_of: Option<String>,
    /// Whether it holds an admin role.
    pub is_admin: bool,
    /// Whether it may read the audit log.
    pub can_read_audit: bool,
    /// Whether it may manage API tokens.
    pub can_manage_tokens: bool,
    /// The roles it may give an agent or service that acts for nobody: its own, less the panel's
    /// admin roles. Empty unless it may manage API tokens.
    pub bot_roles: Vec<String>,
    /// What the person may mint for their own agents, when they may.
    pub personal_tokens: Option<PersonalTokens>,
    /// Whether the person may connect apps.
    pub oauth: bool,
    /// Whether the person holds an app connection.
    pub has_oauth_tokens: bool,
    /// The token the request came with.
    pub token: Option<WhoToken>,
    /// Whether it may view the panel as someone else.
    pub can_impersonate: bool,
    /// The admin viewing as this actor.
    pub impersonated_by: Option<Impersonator>,
    /// The view-as session this manifest was built in.
    pub impersonation: Option<ManifestImpersonation>,
}

/// The admin viewing as another person.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Impersonator {
    /// The admin's ID.
    pub id: String,
    /// Their name.
    pub name: String,
}

/// Where the actor stands under tenancy.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Tenancy {
    /// Whether the actor is bound to one tenant (`false`: exempt).
    pub bound: bool,
    /// The tenant, when there is one.
    pub tenant: Option<String>,
}

// --- Resources ------------------------------------------------------------------------------------

/// What a reorderable list orders by, for an actor who may move its rows.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ReorderHints {
    /// The position column.
    pub column: String,
    /// The column that partitions the order; moves stay among rows with one value of it.
    pub within: Option<String>,
}

/// A resource's custom bodies an actor gets: the element that draws its list, record page, create
/// or edit form, with the fields it may see.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ResourceScreens {
    /// The list's body.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "IndexScreenEntry"))]
    pub index: Option<IndexScreenEntry>,
    /// The record page's Details tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "DetailScreenEntry"))]
    pub detail: Option<DetailScreenEntry>,
    /// The create form's claimed fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "FormScreenEntry"))]
    pub create: Option<FormScreenEntry>,
    /// The edit form's claimed fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "FormScreenEntry"))]
    pub edit: Option<FormScreenEntry>,
}

/// An index screen: its element, its switch label and the fields its rows carry.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct IndexScreenEntry {
    /// The element's tag.
    pub tag: String,
    /// The switch's name for it, when the resource gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub label: Option<String>,
    /// The fields the list request adds for it and its rows carry.
    pub fields: Vec<String>,
}

/// A detail screen: its element and its switch label.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct DetailScreenEntry {
    /// The element's tag.
    pub tag: String,
    /// The switch's name for it, when the resource gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub label: Option<String>,
}

/// A create or edit screen: its element, its name and the form fields it edits.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct FormScreenEntry {
    /// The element's tag.
    pub tag: String,
    /// The screen's name, when the resource gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub label: Option<String>,
    /// The form fields it edits; the form's others render below it.
    pub fields: Vec<String>,
}

/// One resource as the actor sees it.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ResourceSchema {
    /// The available draft evaluation plans.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "super::evaluation::Evaluation"))]
    pub evaluation: Option<super::evaluation::Evaluation>,
    /// The default sort (`column` or `-column`).
    pub default_sort: Option<String>,
    /// The list's reorder column and partition, when the actor may reorder it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reorder: Option<ReorderHints>,
    /// The page sizes the list offers.
    pub per_page_options: Vec<u64>,
    /// The navigation group.
    pub group: Option<String>,
    /// Whether it is in the navigation.
    pub in_navigation: bool,
    /// Whether global search covers it.
    pub global_search: bool,
    /// Whether its create and edit forms offer "Preview changes".
    pub preview_changes: bool,
    /// The readable field shown under a record's title.
    pub subtitle_field: Option<String>,
    /// What the actor may do with its records, and Explore when it is offered.
    pub abilities: ResourceAbilities,
    /// The related lists of its record page.
    pub related: Vec<RelatedView>,
    /// The slugs whose rows its views display.
    pub depends_on: Vec<String>,
    /// Its metric strip.
    pub metrics: Vec<MetricSummary>,
    /// The slug.
    pub slug: String,
    /// The singular label.
    pub label: String,
    /// The plural label.
    pub plural_label: String,
    /// The key field.
    pub id_field: String,
    /// The icon.
    pub icon: Option<String>,
    /// The readable field that titles a record.
    pub title_field: Option<String>,
    /// What its store supports.
    pub capabilities: StoreCapabilities,
    /// Whether a create takes an `Idempotency-Key` (its store writes the record and the key's
    /// claim in one transaction); left out when it doesn't.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub create_idempotency: bool,
    /// Its readable fields, each a JSON Schema with `x-admin` hints.
    pub fields: Vec<FieldSchema>,
    /// The actions the actor may run.
    pub actions: Vec<ActionEntry>,
    /// State changes available through these actions, grouped by field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<TransitionGraph>,
    /// The tabs and panels that hold a field of this manifest.
    pub layout: FormLayout,
    /// The custom bodies this actor gets, by mode (present only when it gets one).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "ResourceScreens"))]
    pub screens: Option<ResourceScreens>,
    /// The record widgets.
    pub record_widgets: Vec<RecordWidgetEntry>,
    /// The record links whose columns the actor reads.
    pub record_links: Vec<RecordLinkEntry>,
    /// The widgets above the list.
    pub list_widgets: Vec<ListWidgetEntry>,
    /// The list's query parameters beyond the common ones, for this actor (`null`: none).
    pub list_query: Option<ListQuery>,
    /// The list's columns, when declared (readable ones only).
    pub list_columns: Option<Vec<String>>,
    /// The places each row shows as buttons beside its menu, in order, among those this viewer
    /// gets. Each lists a row action's name, a row record link's name, `@edit` or `@view`, or
    /// alternatives of which a row shows the first that applies.
    pub row_buttons: Vec<Vec<String>>,
    /// How the row buttons look: their labels, icons before labels, or icons alone.
    pub row_button_look: crate::row_buttons::RowButtonLook,
    /// How the list counts its rows.
    pub totals: TotalsManifest,
    /// How a client should page the list, when not by `page` alone: `cursor` on a large table
    /// whose lists hand out `next_cursor`. A hint for the list's usual query; a grouped or
    /// title-sorted list still answers without a cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Paging"))]
    pub paging: Option<Paging>,
    /// The most rows an agent's or a service's export returns.
    pub export_limit: Option<u64>,
    /// Whether the rows the actor sees depend on more than their roles.
    pub scope_dynamic: bool,
    /// The named filters the actor may use.
    pub filters: Vec<NamedFilter>,
    /// The filters the list keeps beside its search, in order: filterable fields and named filters
    /// the actor may use (at most three).
    pub quick_filters: Vec<String>,
    /// The groupings the actor may ask of the list (`group_by`), each date with its units.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_by: Vec<crate::list_shape::GroupOption>,
    /// The views the actor may open.
    pub views: Vec<ViewEntry>,
    /// The navigation badge.
    pub badge: Option<ResourceBadge>,
    /// The list's address with the actor's default view and filters.
    pub home: String,
    /// Its weight inside its navigation group (absent: `0`).
    #[serde(skip_serializing_if = "is_zero")]
    pub nav_order: i32,
    /// On the user resource: the actor may view the panel as its people.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "ViewAs"))]
    pub view_as: Option<ViewAs>,
    /// The soft-delete column, when the resource has one and the actor reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub soft_delete_field: Option<String>,
}

/// How a client should page a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Paging {
    /// Follow each reply's `next_cursor` (send it back as `cursor`).
    Cursor,
}

/// Only a non-default weight is sent, so a panel that sets none keeps its manifest byte for byte.
const fn is_zero(weight: &i32) -> bool {
    *weight == 0
}

/// A resource's extra list query parameters.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ListQuery {
    /// `trashed`, where the actor may read the trash.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "TrashedQuery"))]
    pub trashed: Option<TrashedQuery>,
}

/// What the actor may do with a resource: its records' abilities, and the aggregates it may ask
/// for.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ResourceAbilities {
    /// What the actor may do with its records.
    #[serde(flatten)]
    pub actions: Abilities,
    /// The aggregates the actor may ask for (absent when Explore isn't offered to them).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explore: Option<ExploreAbility>,
}

/// What `GET /resources/{slug}/aggregate` accepts from this actor: exactly what its gate admits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ExploreAbility {
    /// The measures (`count` first, then `sum:total`, `avg:total`, … by field).
    pub measures: Vec<String>,
    /// The fields it groups by, in field order.
    pub dimensions: Vec<ExploreDimension>,
    /// The units a date dimension takes (`hour` only when one is hourly).
    pub units: Vec<crate::metric::Bucketing>,
    /// The range presets to offer.
    pub ranges: Vec<Range>,
}

/// A field Explore groups by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ExploreDimension {
    /// The field.
    pub field: String,
    /// What kind of grouping it gives.
    pub kind: ExploreDimensionKind,
    /// A date dimension that also groups by hour.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hourly: bool,
    /// A field that may sit beside a date dimension.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split: bool,
}

/// How an Explore dimension groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExploreDimensionKind {
    /// By date (with a unit).
    Date,
    /// By an enum's values.
    Enum,
    /// By yes and no.
    Bool,
    /// By a text field's most frequent values.
    Text,
}

/// The values `trashed` takes.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TrashedQuery {
    /// `with` and `only`.
    #[serde(rename = "enum")]
    pub values: Vec<TrashedMode>,
}

/// A trash mode of a list.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TrashedMode {
    /// Records in trash too.
    With,
    /// Only records in trash.
    Only,
}

/// A resource strip's metric (`backroom::widget::strip_metric`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct MetricSummary {
    /// The metric's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// What it shows.
    pub kind: MetricKind,
    /// Its card's shape.
    pub shape: Shape,
    /// The columns it spans.
    pub span: Span,
    /// The rows it spans.
    pub rows: u8,
    /// Its refresh interval in seconds.
    pub poll: Option<u64>,
    /// The ranges it offers.
    pub ranges: Vec<Range>,
    /// The default range.
    pub range: Range,
    /// Whether it reads the list's filters, view, search and trash mode.
    pub sync: bool,
}

/// A named filter (`backroom::filters::manifest_keys`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct NamedFilter {
    /// The filter's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// Its help text.
    pub help: Option<String>,
    /// The schema of its value.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub input_schema: Value,
    /// `dynamic` when a provider offers its options.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Dynamic"))]
    pub options: Option<Dynamic>,
}

/// Options a provider offers, fetched by the viewer.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Dynamic {
    /// Fetched per viewer.
    Dynamic,
}

/// A view of a resource's list.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ViewEntry {
    /// The view's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// Its help text.
    pub help: Option<String>,
    /// Its badge's tone.
    pub badge: Option<Tone>,
    /// Whether the SPA shows its count.
    pub count: bool,
    /// Built per viewer (present only when it is).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub per_viewer: bool,
    /// The columns the list shows while this view is active (readable ones only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list_columns: Option<Vec<String>>,
}

/// A resource's navigation badge.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ResourceBadge {
    /// Its tone.
    pub tone: Tone,
    /// The view it counts, or `null` for the whole list.
    pub view: Option<String>,
}

/// The user resource's "View as".
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ViewAs {
    /// Whether changes are off while viewing as someone.
    pub read_only: bool,
}

// --- Actions --------------------------------------------------------------------------------------

/// The modes offered for this actor's import and CSV templates.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportOptions {
    /// Modes the actor can check.
    pub modes: Vec<crate::import::ImportMode>,
    /// Modes with a usable CSV header.
    pub csv_template_modes: Vec<crate::import::ImportMode>,
}

/// The available actions that move a field.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TransitionGraph {
    /// The field the actions move.
    pub column: String,
    /// The moves available to this viewer.
    pub edges: Vec<TransitionEdge>,
}

/// Actor endpoints refer to the requester's user key, including a delegated user's key.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TransitionEdge {
    /// The bound action.
    pub action: String,
    /// Literal sources, including null for an empty field.
    pub from: Vec<Value>,
    /// Also accepts the requester’s user key.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_actor: bool,
    /// The destination, null for either an empty field or an actor destination.
    pub to: Value,
    /// The destination is the requester’s user key.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub to_actor: bool,
}

/// An action the actor may run, as a resource and a page's header actions list it.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ActionEntry {
    /// Import sheet options for the check action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_options: Option<ImportOptions>,
    /// The action's name.
    pub name: &'static str,
    /// Its label.
    pub label: &'static str,
    /// Its description.
    pub description: &'static str,
    /// What running it does to data.
    pub side_effect: SideEffect,
    /// The schema of its input.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub input_schema: Value,
    /// What it runs on.
    pub target: ActionTarget,
    /// Where the SPA offers it.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<super::mirror::ActionPlacement>"))]
    pub placement: crate::action::Placement,
    /// The views where this actor sees the action. Absent for an unrestricted placement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub views: Option<Vec<&'static str>>,
    /// The confirmation's question.
    pub confirm_text: Option<&'static str>,
    /// The confirming button's label.
    pub confirm_button: Option<&'static str>,
    /// Whether it is the primary action.
    pub primary: bool,
    /// Whether one click on a record runs it, with no dialog first.
    pub instant: bool,
    /// Whether its dialog slides in from the side, as a sheet.
    pub sheet: bool,
    /// Its icon's name, when it declares one.
    pub icon: Option<&'static str>,
    /// Whether a record it refuses leaves it out instead of showing it disabled with the reason.
    pub hide_when_refused: bool,
    /// Whether it is a built-in.
    pub builtin: bool,
    /// Who approves it, when it needs approval.
    pub approval: Option<ActionApproval>,
    /// Whether running it waits for the person the actor acts for.
    pub confirmation: bool,
    /// How long a queued run may take, when it is queued.
    pub queued: Option<ActionQueue>,
    /// Whether it previews its changes.
    pub preview: bool,
    /// The most records it runs on by key.
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub max_targets: usize,
    /// Whether it shows a secret once.
    pub reveals: bool,
    /// Whether the action suggests input values for one record
    /// (`GET /resources/{slug}/actions/{name}/prefill/{id}`).
    pub prefill: bool,
    /// Whether agents must send the version of every target they read (`expected_versions`).
    pub freshness: crate::action::Freshness,
    /// Whether it runs on the targets it can and reports the rest, or refuses the whole request.
    pub on_refusal: crate::action::OnRefusal,
}

/// An action's approval rule.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ActionApproval {
    /// The roles that approve it.
    pub by: Vec<String>,
    /// How long a request waits, in seconds.
    pub ttl_seconds: u64,
}

/// A queued action's time limit.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ActionQueue {
    /// How long a run may take, in seconds.
    pub timeout_seconds: u64,
}

// --- Widgets --------------------------------------------------------------------------------------

/// A widget the actor may see.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct WidgetEntry {
    /// The widget's id.
    pub id: String,
    /// Its title.
    pub title: String,
}
