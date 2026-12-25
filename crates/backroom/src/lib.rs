//! # backroom
//!
//! An agent-native admin panel for [Laravel Rust](https://laravel.com/rust): one resource
//! definition (fields, typed actions, policies) served through a JSON API, an embedded SPA, an
//! MCP server, and a remote CLI — all behind one fail-closed security kernel.
//!
//! ```ignore
//! Application::configure().with_providers(|providers| {
//!     providers.add(
//!         BackroomPanel::new("main")
//!             .brand("Editorial Ops")
//!             .admin_roles(["admin"])
//!             .roles_from(User::role)
//!             .discover(env!("CARGO_CRATE_NAME")),
//!     );
//! })
//! ```

#![warn(missing_docs)]

// The derive's output names `::backroom`, so unit tests can use it here too.
extern crate self as backroom;

pub mod acting;
pub mod action;
pub mod action_options;
pub mod action_when;
pub mod actors;
#[cfg(feature = "ai")]
pub mod ai;
pub mod approvals;
mod assistant;
pub mod audit;
pub mod banner;
pub mod board_filter;
pub mod claims;
pub(crate) mod clock;
pub mod commands;
pub mod context;
pub(crate) mod contract;
pub(crate) mod crypto;
pub mod data;
pub mod discovery;
pub(crate) mod distribution;
pub mod draft;
pub mod eject;
pub(crate) mod explain;
pub mod explore;
pub mod extension;
pub mod fields;
pub mod files;
pub mod filters;
mod generate;
pub mod governance;
mod grouped_sql;
pub mod guardrails;
pub mod http;
pub mod i18n;
pub mod import;
pub mod navigation;
mod preflight;
pub mod provider;
pub use draft::{DependentOptionsProvider, DerivedPatch, DraftEvaluator, DraftValues};
// Impersonation.
pub mod impersonation;
pub mod inspect;
mod item_cache;
pub mod layout;
pub mod lifecycle;
pub mod link;
pub mod list_shape;
// List widgets.
pub mod list_widget;
pub mod mcp;
pub mod metric;
pub mod model_resource;
pub(crate) mod model_shim;
pub mod model_store;
mod model_store_grouped;
pub mod notify;
pub mod oauth;
// Pages.
mod page_actions;
pub mod pages;
pub mod panels;
pub(crate) mod permits;
pub mod policy;
pub(crate) mod positions;
pub mod reorder;
pub mod row_buttons;
// Record widgets.
mod docs_lookup;
pub mod record_widget;
#[doc(hidden)]
pub mod relations;
pub mod resource;
mod resource_list;
pub mod roles;
pub mod runs;
pub mod schema;
pub(crate) mod screens;
pub mod security;
pub mod skills;
pub(crate) mod storage;
pub(crate) mod tabs;
pub mod tenancy;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tools;
pub(crate) mod transitions;
pub mod view;
pub(crate) mod view_as;
pub mod widget;
mod wire;

pub mod boot;
mod panel_builder;
mod panel_runtime;

use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures::future::BoxFuture;
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use serde_json::Value;

pub use crate::acting::{
    Acting, ActingTools, IntoTargets, Keys, Minted, ReorderBuilder, RunsHandle, Token, WhoAmI, panel, panel_named,
};
pub use crate::action::{
    Action, ActionResponse, ActionTarget, Actions, ApprovalPolicy, CallKey, Choice, Chunk, Code, Download,
    ErasedAction, LongText, ModelAction, One, Placement, Prefill, QueueSpec, Secret, SideEffect, Targets, Visit,
    WithheldReveal,
};
pub use crate::action::{ActionInput, ChoiceValue, Freshness, OnRefusal, Refusal};
pub use crate::action_options::options_from;
pub use crate::action_when::{When, WhenInput, WhenValue};
pub use crate::context::Trashed;
pub use crate::extension::Extension;
pub use crate::filters::{Filter, Filters, View, Views};
pub use crate::http::json_budget::MAX_JSON_VALUES;
pub use crate::link::{FieldLink, Link, LinkPlacement, Links, NavLink, Picked, RecordLink, WireLink};
pub use crate::model_resource::{
    AdminKind, AdminModel, AdminType, ChildDraft, Children, Fields, Hooks, InlineDrafts, Invalid, ModelResource,
    Options, Save, SaveRows, ServerValueArg, Write, WriteEvent, WriteRows,
};
pub use crate::model_resource::{
    AggregatePatch, Duplicate, GroupChoice, InlinePatch, ManyPatch, RecordLinkPatch, RelatedPatch, RelatedTabPatch,
    ReorderPatch, RowButtonsPatch, ViaPatch,
};
pub use crate::model_resource::{DetailScreenPatch, FormScreenPatch, IndexScreenPatch, Screens};
pub use crate::model_resource::{EntriesColumn, ItemsColumn, JsonColumn};
pub use crate::model_resource::{TransitionPatch, Transitions};
pub use crate::panels::{Mounts, PanelMarker, PanelRegistry};
pub use crate::provider::OptionsProvider;
// Markdown and form layout.
pub use crate::action::Markdown;
pub use crate::fields::layout::{FieldSpan, FormLayout, FormPanel, FormTab, RowPlace};
pub use crate::model_resource::{
    FormRow, GroupPatch, IntegerColumn, OptionColumn, PanelPatch, ProseColumn, StampColumn,
};
pub use crate::policy::{Clause, DateColumn, MAX_RELATIVE_DAYS, Ops, Policy, RelativeDate, field};
pub use crate::relations::{
    AggregateSource, ApprovalRule, DeclId, ManyRelation, Numeric, PivotColumns, PivotValue, ViaPath,
};
pub use crate::roles::IntoRoles;
pub use crate::schema::{Rule, WriteOp};
pub use backroom_macros::{Admin, action, resource, widget};

/// The most stylesheets a panel adds.
const MAX_STYLESHEETS: usize = 4;

/// A `backroom` result.
pub type Result<T> = BackroomResult<T>;
pub use crate::approvals::{ActionOutcome, ActionRequest, Approval, ApprovalReceipt, ApprovalStatus, TargetQuery};
pub use crate::claims::{ClaimValue, Claims};
pub use crate::context::{
    AccessMode, Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface, WriteOrigin,
};
pub use crate::explore::AggregatesDef;
pub use crate::guardrails::{ActionBudget, Guardrails};
pub use crate::i18n::Localized;
pub use crate::metric::{Metric, MetricDef, Metrics, Range};
pub use crate::model_store::ModelStore;
pub use crate::notify::{AgentNotifications, ApprovalEvent, ApprovalEventKind, Notice};
pub use crate::security::dry_run::DryRun;
pub use crate::security::tokens::PersonalTokens;
// The atomic store a locked write needs.
pub use crate::list_shape::{
    GroupOption, GroupUnit, GroupValue, ListGroup, ListGroups, ListShape, RowTone, RowToneRule, SummaryBy, SummaryOp,
    SummaryRow, SummarySpec, SummaryValue,
};
pub use crate::reorder::{Place, Reorder, Reordered};
pub use crate::resource::AtomicStore;
pub use crate::resource::{
    AggregateOp, Bucket, BucketSpec, BucketUnit, CheckedTargets, CountQuery, Direction, ErasedResource, Group,
    GroupKey, GroupOrder, GroupSpec, KeyedBucket, Keyset, ListPage, ListQuery, MorphTab, RelatedList, Resource,
    ResourceStore, Row, Sort, SplitSpec, StoreCapabilities, Through, Total, Totals,
};
pub use crate::resource_list::ResourceList;
pub use crate::row_buttons::{IntoRowButtons, RowButtonLook, RowSlot};
pub use crate::runs::{Progress, Run, RunReceipt, RunStatus, RunView, SkippedTarget, TargetOutcomes};
pub use crate::schema::profile::{IsoDate, IsoTime, IsoTimestamp, NoInput, RawJson};
pub use crate::schema::{
    Display, FieldDef, FieldType, InlineDef, ManyDef, ManyMode, PivotDef, RelationDef, RelationDerived,
};
pub use crate::schema::{DisplayElement, Nulls, SearchMode};
pub use crate::security::{Access, ColumnOp, FilterExpr, FilterValue, Op};
pub use crate::widget::Tone;
// The banner and navigation.
pub use crate::banner::{Banner, BannerProvider};
pub use crate::navigation::NavStyle;
// Record widgets.
pub use crate::record_widget::RecordWidget;
// Pages.
pub use crate::pages::{Page, PageTab, RecordKeyFn};
// Action file inputs and artifacts.
pub use crate::files::{ActionUpload, StagedArtifact, Upload};

/// The prelude: everything a resource definition needs.
pub mod prelude {
    pub use crate::DraftValues;
    pub use futures::future::BoxFuture;

    pub use serde_json::{Value, json};

    pub use crate::action::erase as erase_action;
    pub use crate::cells;
    pub use crate::data::{
        ActorRef, CellKind, ChartData, ChartStat, ChartSummary, Format, IntoWidgetData, KeyValueData, LinkCell, Num,
        Polarity, ProgressCard, ScatterPoint, Series, Shape, StatsData, TableData, TablePlot, ValueCard, WidgetData,
    };
    pub use crate::layout::{DashboardBuilder, Flow, Full, Size, Span, secs};
    // File fields, byte constants and durations.
    pub use crate::files::{Accept, GiB, KiB, MiB};
    // Action file inputs and artifacts.
    pub use crate::files::{ActionUpload, StagedArtifact, Upload};
    // Panel tenancy.
    pub use crate::layout::{hours, minutes};
    pub use crate::metric::Bucketing;
    pub use crate::record_widget::RecordWidget;
    pub use crate::tenancy::{ResourceTenancy, Tenancy};
    // Pages.
    pub use crate::pages::{Page, PageTab};
    // Board filters.
    pub use crate::board_filter::{BoardFilter, BoardFilters};
    // Extensions.
    pub use crate::extension::Extension;
    pub use crate::widget::{BucketOp, ColumnSort, Widget, WidgetQuery};
    pub use crate::{
        Access, AccessMode, Action, ActionResponse, ActionTarget, Actions, Actor, ActorKind, Admin, AdminContext,
        AggregateOp, ApprovalPolicy, BackroomError, BackroomPanel, Clause, Direction, ErasedAction, FieldDef,
        FieldType, Fields, Filter, FilterExpr, FilterValue, Filters, IsoDate, IsoTime, IsoTimestamp, ListPage,
        ListQuery, Metric, MetricDef, Metrics, ModelResource, ModelStore, NoInput, One, Op, Ops, Options, Placement,
        Policy, Range, RawJson, RelatedList, RelationDef, ResolvedHuman, Resource, ResourceList, ResourceStore, Row,
        SearchMode, SideEffect, StoreCapabilities, Surface, Targets, Tone, Totals, View, Views, When, actions, field,
        filters, metrics, rules, views,
    };
    pub use crate::{
        Acting, CallKey, Choice, Chunk, Code, Invalid, Link, LongText, NavLink, Notice, Picked, Prefill, Progress,
        Refusal, Save, SaveRows, Secret, Token, TransitionPatch, Transitions, Trashed, Write, WriteOp,
    };
    pub use crate::{AggregateSource, ApprovalRule, ManyRelation, Numeric, PivotColumns, PivotValue, ViaPath};
    // The atomic store.
    pub use crate::AtomicStore;
    // Forms.
    pub use crate::{FormLayout, FormRow, GroupPatch, Markdown, PanelPatch};
    // Navigation, the banner and option lists.
    pub use crate::NavStyle;
    pub use crate::banner::Banner;
    pub use crate::options_from;
    // List shape
    pub use crate::{ColumnOp, DisplayElement, GroupUnit, RelativeDate, SummaryOp};
}

/// The reply DTOs, for the workspace's unpublished wire contract crate, which builds their JSON
/// Schema. Not a public API: it exists only with the internal `wire-contract` feature.
#[cfg(feature = "wire-contract")]
#[doc(hidden)]
pub mod __wire {
    pub use crate::wire::*;

    /// The browser distribution's manifest (`distribution.json`).
    pub mod distribution {
        pub use crate::distribution::{
            CacheRule, Coding, EncodingEntry, Entries, FileEntry, Font, FontScript, Manifest, NoticeComponent, Notices,
            Protocol, Snippets,
        };
    }
}

/// What `backroom`'s macros expand to. Not a public API.
#[doc(hidden)]
pub mod __private {
    pub use futures::future::BoxFuture;
    pub use {inventory, schemars, serde, serde_json};

    pub use crate::action::{call_key_from, one_from, progress_from, targets_from};
    pub use crate::discovery::Registration;
    pub use crate::model_resource::{
        AdminKind, AdminModel, AdminType, DescribedField, DescribedRelation, Hooks, ModelDescriptor, RelationKind,
        Sink, WriteError,
    };

    /// Checks an `#[input]` parameter's type where it is written, so a type without a JSON Schema
    /// says what to take instead.
    pub const fn input_value<T: crate::action::ActionInput>() {}

    /// A column's name, typed to its model (`can_run(check, Article::status)` must name `M`'s columns).
    pub const fn column_name<M, T>(column: laravel::model::Column<M, T>) -> &'static str {
        column.name()
    }

    /// Autoref-specialization probe over a field type `T`.
    pub struct Probe<T: ?Sized>(core::marker::PhantomData<fn() -> *const T>);

    impl<T: ?Sized> Probe<T> {
        /// A probe.
        pub const fn new() -> Self {
            Self(core::marker::PhantomData)
        }
    }

    impl<T: ?Sized> Default for Probe<T> {
        fn default() -> Self {
            Self::new()
        }
    }

    // The kind probe has four levels, one receiver type each (`&self` receivers, the
    // derive calling `(&&&&Probe::<T>::new()).__admin_kind()`). Method lookup tries `&&&&Probe`
    // first, then derefs one level at a time, so the first level whose bound holds wins.

    /// Level 1: `Json<T>` where `T: JsonSchema` (sqlx's `Json` has no schema of its own): one of
    /// the five shapes, or raw JSON with the shape profile's reason.
    pub trait KindViaJsonShape {
        /// The kind.
        fn __admin_kind(&self) -> AdminKind;
    }

    impl<T: schemars::JsonSchema> KindViaJsonShape for &&&Probe<laravel::db::Json<T>> {
        fn __admin_kind(&self) -> AdminKind {
            AdminKind::classify(&crate::schema::profile::raw_schema::<T>())
        }
    }

    /// Level 2: the kind of a type implementing [`AdminType`] (today's kinds, raw `Json<T>`,
    /// `Value`, `Map<String, Value>` and the excluded types).
    pub trait KindViaAdminType {
        /// The kind.
        fn __admin_kind(&self) -> AdminKind;
    }

    impl<T: AdminType + ?Sized> KindViaAdminType for &&Probe<T> {
        fn __admin_kind(&self) -> AdminKind {
            T::admin_kind()
        }
    }

    /// Level 3: a direct JSON column, marked by laravel's own `__Json` (`Vec<T: JsonElement>`,
    /// `#[derive(db::Json)]` types): an enum or a scalar as today, else a shape or raw JSON.
    pub trait KindViaJsonColumn {
        /// The kind.
        fn __admin_kind(&self) -> AdminKind;
    }

    impl<T: schemars::JsonSchema + laravel::model::__Json + ?Sized> KindViaJsonColumn for &Probe<T> {
        fn __admin_kind(&self) -> AdminKind {
            AdminKind::from_json_column(&crate::schema::profile::raw_schema::<T>())
        }
    }

    /// Level 4: the kind of a type implementing `JsonSchema` (enums stored as text), exactly as
    /// older releases did: it never classifies.
    pub trait KindViaSchema {
        /// The kind.
        fn __admin_kind(&self) -> AdminKind;
    }

    impl<T: schemars::JsonSchema + ?Sized> KindViaSchema for Probe<T> {
        fn __admin_kind(&self) -> AdminKind {
            AdminKind::from_schema(&crate::schema::profile::raw_schema::<T>())
        }
    }

    /// The stored kind of a serde-skipped column, for binding. A type
    /// implementing [`AdminType`] gives its kind; any other type is `Excluded` (binds as given), so
    /// a skipped field of any type compiles. The derive calls `(&&Probe::<T>::new()).__column_kind()`.
    pub trait ColumnKindViaAdminType {
        /// The kind.
        fn __column_kind(&self) -> AdminKind;
    }

    impl<T: AdminType + ?Sized> ColumnKindViaAdminType for &Probe<T> {
        fn __column_kind(&self) -> AdminKind {
            T::admin_kind()
        }
    }

    /// The fallback of [`ColumnKindViaAdminType`].
    pub trait ColumnKindUnknown {
        /// `Excluded`.
        fn __column_kind(&self) -> AdminKind;
    }

    impl<T: ?Sized> ColumnKindUnknown for Probe<T> {
        fn __column_kind(&self) -> AdminKind {
            AdminKind::Excluded
        }
    }

    /// Decodes a type implementing `Deserialize` (tried first).
    pub trait DecodeViaSerde<T> {
        /// The decoded value, or `None` when `T` can't be decoded.
        fn __decode(&self, value: serde_json::Value) -> Option<Result<T, serde_json::Error>>;
        /// Whether `T` can be decoded.
        fn __decodable(&self) -> bool;
    }

    impl<T: serde::de::DeserializeOwned> DecodeViaSerde<T> for &Probe<T> {
        fn __decode(&self, value: serde_json::Value) -> Option<Result<T, serde_json::Error>> {
            Some(serde_json::from_value(value))
        }

        fn __decodable(&self) -> bool {
            true
        }
    }

    /// The fallback for types without `Deserialize`: read-only.
    pub trait DecodeNever<T> {
        /// Always `None`.
        fn __decode(&self, value: serde_json::Value) -> Option<Result<T, serde_json::Error>>;
        /// Always `false`.
        fn __decodable(&self) -> bool;
    }

    impl<T> DecodeNever<T> for Probe<T> {
        fn __decode(&self, _: serde_json::Value) -> Option<Result<T, serde_json::Error>> {
            None
        }

        fn __decodable(&self) -> bool {
            false
        }
    }

    /// Decodes `value` with `decode` and sets it on `sink` with `set`.
    ///
    /// # Errors
    ///
    /// Returns why the value can't be written.
    pub fn write<S, T>(
        sink: S,
        decoded: Option<Result<T, serde_json::Error>>,
        set: impl FnOnce(S, T) -> S,
    ) -> Result<S, WriteError> {
        match decoded {
            Some(Ok(value)) => Ok(set(sink, value)),
            Some(Err(error)) => Err(WriteError::Decode(error.to_string())),
            None => Err(WriteError::NotWritable),
        }
    }
}

/// What the application's `actor_resolver` returns for a logged-in user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedHuman {
    /// The user's panel roles.
    pub roles: Vec<String>,
    /// Whether the user may only read.
    pub read_only: bool,
    /// The user's language (a registered locale or `en`; anything else is ignored).
    pub locale: Option<String>,
    /// The user's claims (`team_id = 7`), read live on each request. A set over the
    /// limits refuses the user (logged).
    pub claims: claims::Claims,
}

impl ResolvedHuman {
    /// A writable human with `roles`.
    pub fn new<S: Into<String>>(roles: impl IntoIterator<Item = S>) -> Self {
        Self {
            roles: roles.into_iter().map(Into::into).collect(),
            read_only: false,
            locale: None,
            claims: claims::Claims::new(),
        }
    }

    /// Adds the claim `name`.
    #[must_use]
    pub fn claim(mut self, name: impl Into<String>, value: impl Into<claims::ClaimValue>) -> Self {
        self.claims.insert(name, value);
        self
    }

    /// Adds every claim of `claims`.
    #[must_use]
    pub fn claims<N: Into<String>, V: Into<claims::ClaimValue>>(
        mut self,
        claims: impl IntoIterator<Item = (N, V)>,
    ) -> Self {
        for (name, value) in claims {
            self.claims.insert(name, value);
        }
        self
    }

    /// The user's language.
    #[must_use]
    pub fn locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = Some(locale.into());
        self
    }

    /// Marks the human read-only.
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
}

/// `claims` when they're within the limits; else `None`, logged (the user is refused).
fn valid_claims(actor_id: &str, claims: claims::Claims) -> Option<claims::Claims> {
    match claims.validate() {
        Ok(()) => Some(claims),
        Err(error) => {
            tracing::error!(actor = actor_id, %error, "backroom: the actor resolver returned claims over the limits; the user is refused");
            None
        }
    }
}

type ActorResolver = Arc<dyn Fn(Value) -> BoxFuture<'static, laravel::Result<Option<ResolvedHuman>>> + Send + Sync>;

type ManyResolver = Arc<
    dyn Fn(Vec<Value>) -> BoxFuture<'static, laravel::Result<std::collections::HashMap<String, ResolvedHuman>>>
        + Send
        + Sync,
>;

/// The app's `on_approval` hook.
pub(crate) type ApprovalHook =
    Arc<dyn Fn(notify::ApprovalEvent) -> BoxFuture<'static, laravel::Result<()>> + Send + Sync>;

type LocaleResolver = Arc<dyn Fn(Value) -> BoxFuture<'static, laravel::Result<Option<String>>> + Send + Sync>;

type NameResolver = Arc<
    dyn Fn(Vec<Value>) -> BoxFuture<'static, laravel::Result<std::collections::HashMap<String, String>>> + Send + Sync,
>;

/// Environment-driven settings.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BackroomConfig {
    /// Mount the panels' Bearer APIs (`main`: `/api/admin/v2`; `BACKROOM_API_ENABLED`, default `true`).
    pub api_enabled: bool,
    /// Mount the panels' MCP servers (`main`: `/api/admin/mcp`; `BACKROOM_MCP_ENABLED`, default `true`).
    pub mcp_enabled: bool,
}

impl BackroomConfig {
    /// Reads the settings from the environment.
    pub fn from_env(env: &Env) -> Self {
        Self {
            api_enabled: env.get::<bool>("BACKROOM_API_ENABLED").unwrap_or(true),
            mcp_enabled: env.get::<bool>("BACKROOM_MCP_ENABLED").unwrap_or(true),
        }
    }
}

impl Default for BackroomConfig {
    fn default() -> Self {
        Self {
            api_enabled: true,
            mcp_enabled: true,
        }
    }
}

/// The panel definition shared by the provider and the runtime.
#[derive(Clone)]
struct Blueprint {
    /// The panel id (`main` by default).
    id: String,
    name: String,
    brand: String,
    web_path: Option<String>,
    // The declared Bearer API and MCP mounts, and the resolved ones (set by `register`).
    api: panels::Mount,
    mcp: panels::Mount,
    mounts: Option<panels::Mounts>,
    logout_path: Option<String>,
    admin_roles: Vec<String>,
    actor_resolver: Option<ActorResolver>,
    approval_hook: Option<ApprovalHook>,
    // The batched form `roles_from` registers beside `actor_resolver`.
    actor_resolver_many: Option<ManyResolver>,
    actor_names: Option<NameResolver>,
    logo: Option<String>,
    accent: Option<String>,
    /// The app's stylesheets, after backroom's, in order.
    stylesheets: Vec<String>,
    /// The banner's provider.
    banner: Option<banner::BannerFn>,
    /// The extensions, in registration order.
    extensions: Vec<extension::Extension>,
    /// Navigation groups shown first, in this order.
    menu_order: Vec<String>,
    /// The home dashboard's own title, as given (trimmed when read).
    dashboard_title: Option<String>,
    /// The policy of every model resource that doesn't write `fn policy()`.
    default_policy: Option<policy::Policy<()>>,
    /// The sidebar or a top bar.
    navigation: navigation::NavStyle,
    /// The panel's clock (UTC by default).
    timezone: jiff::tz::TimeZone,
    environment: Option<(String, bool)>,
    allow_self_approval: bool,
    /// Whether tool replies to agents and services that act for no person carry panel links.
    agent_panel_links: bool,
    /// How long a confirmation request waits for its owner, in seconds.
    confirmation_ttl: u64,
    /// What a person may mint for their own agents (off when `None`).
    personal_tokens: Option<security::tokens::PersonalTokens>,
    /// The agent guardrails (off when `None`).
    guardrails: Option<guardrails::Guardrails>,
    /// The panel's assistant (off when `None`).
    #[cfg(feature = "ai")]
    assistant: Option<assistant::Assistant>,
    oauth: Option<oauth::OAuth>,
    max_active_runs: u32,
    agent_notifications: Option<notify::AgentNotifications>,
    nav: Vec<link::NavLink>,
    resources: Vec<Arc<dyn ErasedResource>>,
    /// Each page's action owner (`page.{id}`), beside the resources.
    page_owners: Vec<Arc<dyn ErasedResource>>,
    widgets: Vec<Arc<dyn widget::Widget>>,
    dashboard: Option<layout::DashboardBuilder>,
    discover: Vec<String>,
    /// Whether discovery resolved (`register()`): when it didn't, the resources are incomplete,
    /// so boot skips the checks that read them.
    discovered: bool,
    /// What the builder and `register()` found wrong, without the panel (its id isn't final until
    /// `register()`); boot reports them under the panel.
    config_problems: Vec<boot::BootProblem>,
    // The upload settings.
    uploads: files::Uploads,
    // The panel's Explore limits.
    explore: explore::Explore,
    // The pages, in registration order.
    pages: Vec<pages::Page>,
    // The languages offered, the embedded translations, the default locale, and the per-user locale.
    languages: Vec<String>,
    translations: Vec<laravel::embed::Embedded>,
    default_locale: Option<String>,
    locale_resolver: Option<LocaleResolver>,
    impersonation: Option<impersonation::Config>,
    // The panels that may view this one as its people.
    view_as_from: Option<impersonation::ViewAsFrom>,
    tenancy: Option<tenancy::Tenancy>,
    /// The tenancy as boot settled it (`None`: tenancy is off).
    settled: tenancy::SharedTenancy,
}

/// The panel builder and service provider.
#[derive(Clone)]
pub struct BackroomPanel {
    blueprint: Blueprint,
}

impl fmt::Debug for BackroomPanel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackroomPanel")
            .field("name", &self.blueprint.name)
            .field("web_path", &self.blueprint.web_path)
            .field(
                "resources",
                &self
                    .blueprint
                    .resources
                    .iter()
                    .map(|res| res.slug())
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

laravel::db::migrations!(fn migrations = "migrations");

/// The panel at runtime: resolved from the container by handlers (cheap to clone).
#[derive(Clone)]
pub struct PanelRuntime {
    /// This application's entry in the tenancy registry, removed with the last clone (a drop
    /// guard, never read).
    _registered: Arc<tenancy::Registered>,
    blueprint: Arc<Blueprint>,
    container: Container,
    layout: std::result::Result<layout::Layout, Vec<String>>,
    relations: std::result::Result<relations::Registry, Vec<String>>,
    /// Which pivots `relations::check_db` verified (shared by every clone).
    relation_readiness: Arc<relations::Readiness>,
    // Disk fingerprints, ingress semaphores, the stale check (shared by every clone).
    files: Arc<files::FilesRuntime>,
    explore: Arc<explore::ExploreRuntime>,
    /// One answer at a time for each person (shared by every clone).
    #[cfg(feature = "ai")]
    assistant_permits: Arc<permits::ActorPermits>,
    // The resolved pages (boot reports an error).
    pages: std::result::Result<Vec<Arc<pages::Resolved>>, Vec<String>>,
    // The parsed catalogs (boot reports an error).
    languages: std::result::Result<Arc<i18n::catalog::Languages>, Vec<String>>,
    /// Which owner and operation each resource and page tool name means.
    tools: Arc<tools::registry::ToolRegistry>,
}

impl fmt::Debug for PanelRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PanelRuntime")
            .field("name", &self.blueprint.name)
            .finish_non_exhaustive()
    }
}

/// The actor ID of a session user: `user:<id>`, reversibly. A string that would read back as
/// another JSON value (such as `"42"` or `"true"`) is written as quoted JSON (`user:"42"`), so
/// [`parse_human_actor_id`] recovers the exact ID and type.
pub fn human_actor_id(user_id: &Value) -> String {
    match user_id {
        Value::String(id) if serde_json::from_str::<Value>(id).is_err() => format!("user:{id}"),
        other => format!("user:{other}"),
    }
}

/// Recovers the session user ID from a `user:<id>` actor ID.
pub fn parse_human_actor_id(actor_id: &str) -> Option<Value> {
    let id = actor_id.strip_prefix("user:")?;
    Some(serde_json::from_str::<Value>(id).unwrap_or_else(|_| Value::String(id.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_actor_ids_round_trip() {
        for id in [
            Value::from(42),
            Value::from("0b9c"),
            Value::from("00042"),
            Value::from("42"),
            Value::from("\"x\""),
            Value::from(true),
        ] {
            assert_eq!(parse_human_actor_id(&human_actor_id(&id)), Some(id));
        }
        assert_eq!(parse_human_actor_id("agent:moderator"), None);
    }
}
