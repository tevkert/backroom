//! Resource field definitions: the single source of truth for columns, forms, relations, and
//! field-level RBAC.

pub mod canonical;
pub mod mcp_sanitize;
pub mod profile;
// The shared field-schema projection.
pub(crate) mod projection;
pub mod rules;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use self::projection::record_fields;
pub use self::rules::{FieldRule, Rule, WriteOp};

/// A resource field, compiled into every surface's schema.
///
/// Build fields with [`FieldDef::new`]. Agents and services read and write a field as anyone with
/// their roles does, unless it is [`human_only`](Self::human_only), redacted, or a password.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FieldDef {
    /// Column / JSON key.
    pub name: String,
    /// Human label.
    pub label: String,
    /// Value type.
    pub kind: FieldType,
    /// Required on create.
    pub required: bool,
    /// Accepts `null`.
    pub nullable: bool,
    /// Never writable through CRUD.
    pub read_only: bool,
    /// May be sorted on.
    pub sortable: bool,
    /// May be filtered on.
    pub filterable: bool,
    /// Included in free-text search.
    pub searchable: bool,
    /// Shown in index tables.
    pub show_in_list: bool,
    /// Empty: any authorized panel actor may read. Otherwise a role allowlist.
    pub read_roles: Vec<String>,
    /// Empty: inherits create/update authorization. Otherwise a role allowlist.
    pub write_roles: Vec<String>,
    /// Whether the field is for people: agents and services (every non-human caller) neither see
    /// nor write it. Defaults to `false`.
    #[serde(default)]
    pub human_only: bool,
    /// Masked as `"[REDACTED]"` in audit diffs and previews, and hidden from agents and services.
    pub redact_in_audit: bool,
    /// Help text, shown under the input and published as the schema's `description`.
    #[serde(default)]
    pub help: Option<String>,
    /// Input placeholder.
    #[serde(default)]
    pub placeholder: Option<String>,
    /// A suggested value: the create form's initial value and the schema's `default`. The server
    /// never fills it in.
    #[serde(default)]
    pub default: Option<Value>,
    /// The panel or group the field belongs to, by the panel's name or the group's key.
    #[serde(default)]
    pub panel: Option<String>,
    /// Hidden on the record's detail page (presentation only).
    #[serde(default)]
    pub hide_on_detail: bool,
    /// Hidden on the create form, and therefore not writable on create.
    #[serde(default)]
    pub hide_on_create: bool,
    /// Hidden on the update form, and therefore not writable on update.
    #[serde(default)]
    pub hide_on_update: bool,
    /// Validation rules, enforced by the kernel and published in the schema.
    #[serde(default)]
    pub rules: Vec<FieldRule>,
    /// How the SPA presents the value (never what the kernel accepts).
    #[serde(default)]
    pub display: Option<Display>,
    /// A value the server fills in itself (the closures live on the resource). A static
    /// [`default`](Self::default) is a server value too, without an entry here.
    #[serde(default)]
    pub server: Option<ServerValue>,
    /// Offered in the list's Columns menu but off by default (presentation only).
    #[serde(default)]
    pub list_optional: bool,
    /// The list edits it in place: a switch for a boolean, a menu for a small enum, each a
    /// one-column update with every check a form's update gets (checked at boot).
    #[serde(default)]
    pub editable_on_index: bool,
    /// A derived value (`Fields::computed`): never in store rows, never written, filled per request
    /// for the fields asked for.
    #[serde(default)]
    pub computed: bool,
    /// How free-text search matches the field.
    #[serde(default)]
    pub search_mode: SearchMode,
    /// Labels and descriptions of enum values (from the type's `#[schemars(title)]`s and
    /// `.labels(..)` overrides). Presentation only: writes and filters take values.
    #[serde(default)]
    pub option_labels: Vec<OptionLabel>,
    /// `.options_with(provider)`: writes take only the values it offers for the
    /// request (`x-admin.options = "dynamic"`).
    #[serde(skip)]
    pub options_with: Option<crate::provider::Provider>,
    #[serde(skip)]
    pub(crate) dependent: Option<crate::draft::Dependent>,
    /// The read gates of the columns a computed field reads, copied at boot; [`can_read_field`]
    /// checks each of them besides the field's own.
    ///
    /// [`can_read_field`]: crate::security::can_read_field
    #[serde(skip)]
    pub read_gates: Vec<ReadGate>,
    /// Every column the field's sort reads. Empty means the field itself.
    #[serde(skip)]
    pub sort_reads: Vec<String>,
    /// What the field's sort orders by, in order: columns, or `column->path` JSON paths. Empty
    /// means the field itself.
    #[serde(skip)]
    pub sort_order: Vec<String>,
    /// For a computed field, the columns its search matches (each with its own field's mode).
    #[serde(skip)]
    pub search_in: Vec<String>,
    /// A relation-derived field (`f.via`, `f.count`, `f.sum`, `f.many`): never a column of the
    /// resource's model, never written as one, and never part of a record's version.
    #[serde(skip)]
    pub relation_derived: Option<RelationDerived>,
    /// An integer column's signed range, from its Rust type (`kinds!`); `None` when untrusted (a
    /// custom `FieldDef::new`, or a `JsonSchema` type's `"integer"`). A condition controller needs
    /// it.
    #[serde(default)]
    pub int_range: Option<(i64, i64)>,
    /// Both float widths share a wire type, but stored comparisons need the model's precision.
    #[serde(skip)]
    pub(crate) single_precision: bool,
    /// Why a JSON column stays raw JSON instead of one of the five shapes (`inspect` prints it).
    #[serde(default)]
    pub raw_json_reason: Option<String>,
    /// `visible_when`: the field is used only while this clause holds on the record
    /// (a subset of the filter language, checked at boot). A field with one is *conditional*.
    #[serde(default)]
    pub visible_when: Option<crate::security::FilterExpr>,
    /// `clear_when_hidden`: a write that hides the field sets it to `null`.
    #[serde(default)]
    pub clear_when_hidden: bool,
    /// `readonly_when`: while this clause holds on the stored row (the effective row on
    /// create) the value can't change.
    #[serde(default)]
    pub readonly_when: Option<crate::security::FilterExpr>,
    /// `required_when`: while this clause holds on the effective row the field needs a
    /// value.
    #[serde(default)]
    pub required_when: Option<crate::security::FilterExpr>,
    /// `relatable_scope` and `scoped_by` on a belongs-to or many field (`None`: neither,
    /// so a belongs-to write keeps its `Get` check).
    #[serde(skip)]
    pub relatable: Option<Relatable>,
    /// `.create_inline()`: a "New" button beside the picker.
    #[serde(default)]
    pub create_inline: bool,
    /// `.toggle()`: a nullable stamp shown as a switch. Presentation only.
    #[serde(default)]
    pub toggle: bool,
    /// The form tab's key; `None` without tabs, or in an aside.
    #[serde(default)]
    pub tab: Option<String>,
    /// The columns the field spans in its panel; `None` for the kind's default.
    #[serde(default)]
    pub span: Option<crate::fields::layout::FieldSpan>,
    /// Presentation hints that combine with any [`Display`].
    #[serde(default)]
    pub hints: CellHints,
    /// Writable on create, never on update.
    #[serde(default)]
    pub read_only_on_update: bool,
    /// The extension element (a declared Custom Element tag) that renders the field's
    /// control and detail value in the SPA (`x-admin.element`). Presentation only: MCP never sees it.
    #[serde(default)]
    pub element: Option<String>,
    /// The extension element that renders the field's value, read-only, wherever backroom shows a
    /// value: list cells, related cells, the record page, the peek sheet and form asides
    /// (`x-admin.display_element`). Forms keep their editor. Presentation only: no read,
    /// projection or gate changes with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_element: Option<DisplayElement>,
    /// Where `NULL` values go when lists sort by the field, in both directions; `None` keeps the
    /// database's own order. Custom stores read it here (a [`crate::Sort`] doesn't carry it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nulls: Option<Nulls>,
    /// The footer the list shows under this column, over every row it selects (`x-admin.summary`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<crate::list_shape::SummaryOp>,
    /// A belongs-to field declared sortable or searchable on a model resource: lists sort and
    /// search it by its target's title, through the target's relation plan, when boot finds a
    /// plain title column to read (else by the key, as before).
    #[serde(skip)]
    pub(crate) by_title: TitleIntent,
    /// The column a reorderable list orders by (`o.reorderable`): the kernel fills it on create
    /// when the body leaves it out, so no surface requires it.
    #[serde(skip)]
    pub(crate) reorder_fill: bool,
    /// A timestamp the model stamps itself (its `created_at` or `updated_at`, by whatever name):
    /// a copy leaves it out, even when `.writable()` opened it.
    #[serde(skip)]
    pub(crate) stamp: bool,
    /// A file field's stored name and size columns (`.store_original_name(..)`, `.store_size(..)`).
    #[serde(skip)]
    pub(crate) file_meta: crate::files::meta::FileMeta,
    /// The file field whose stored name or size this column holds: the server writes it, nobody
    /// else does.
    #[serde(skip)]
    pub(crate) file_meta_of: Option<String>,
    /// The column is filled on every create: its file field is required.
    #[serde(skip)]
    pub(crate) file_meta_fills: bool,
    /// `.writable()` opened the field: an explicit intent to write it, which boot weighs where
    /// the column belongs to something else (a transition).
    #[serde(skip)]
    pub(crate) opened: bool,
}

/// What a belongs-to field asked of its target's title ([`FieldDef`]'s `by_title`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TitleIntent {
    /// Declared sortable: explicit and view sorts order by the title.
    pub(crate) sort: bool,
    /// Declared searchable: search matches the title, not the key.
    pub(crate) search: bool,
    /// Set at boot when the field has no title read: it then sorts and searches by its key, as
    /// any own field does, under the own-field gates (which need no relation plan).
    keyed: KeyedAtBoot,
}

impl TitleIntent {
    /// A field's declared intent, before boot looks for its title.
    pub(crate) fn new(sort: bool, search: bool) -> Self {
        Self {
            sort,
            search,
            keyed: KeyedAtBoot::default(),
        }
    }

    /// Whether the field asked for either (whether or not boot found its title).
    pub(crate) const fn any(&self) -> bool {
        self.sort || self.search
    }

    /// Explicit and view sorts order by the target's title (boot found it).
    pub(crate) fn title_sort(&self) -> bool {
        self.sort && !self.keyed.get()
    }

    /// Search matches the target's title, not the key (boot found it).
    pub(crate) fn title_search(&self) -> bool {
        self.search && !self.keyed.get()
    }

    /// Either of them.
    pub(crate) fn title_any(&self) -> bool {
        self.title_sort() || self.title_search()
    }

    /// Records whether boot found no title read for the field.
    pub(crate) fn set_keyed(&self, keyed: bool) {
        self.keyed.0.store(keyed, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether boot found no title read for a belongs-to field (shared by the field's clones: boot
/// sets it on the resource's own fields once they are built).
#[derive(Clone, Debug, Default)]
struct KeyedAtBoot(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl KeyedAtBoot {
    fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl PartialEq for KeyedAtBoot {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl Eq for KeyedAtBoot {}

/// Where a sort puts `NULL` values ([`FieldDef::nulls`]), whichever way it sorts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Nulls {
    /// Before every value.
    First,
    /// After every value.
    Last,
}

/// Presentation hints for a value, composable with any [`Display`]. Published as
/// `x-admin.hints` when any is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "Presentation hints that combine with any display (`backroom::schema::CellHints`).", transform = crate::wire::as_reply))]
pub struct CellHints {
    /// A copy button beside the value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copyable: bool,
    /// Text cut to this many characters (1 to 1000), the full value as the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "u16", description = "Text cut to this many characters.")
    )]
    pub truncate: Option<u16>,
    /// The text a link or URL value shows instead of the URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "The text a link shows instead of the URL.")
    )]
    pub link_label: Option<String>,
    /// The language a code value is labelled with (one of [`CODE_LANGS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", description = "A code value's language.")
    )]
    pub code_lang: Option<String>,
    /// What an empty value (`null` or `""`) shows instead of "—" in lists and on the record
    /// (1 to 40 characters, trimmed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "String",
            description = "What an empty value (`null` or `\"\"`) shows instead of \"—\", trimmed."
        )
    )]
    pub empty_label: Option<String>,
    /// A short explanation of the column, offered beside its header in lists (1 to 200
    /// characters, trimmed). Presentation only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "String",
            description = "A short explanation of the column, offered beside its list header, trimmed."
        )
    )]
    pub tooltip: Option<String>,
}

/// The longest `.empty_label(..)`, in characters.
pub const EMPTY_LABEL_MAX: usize = 40;

/// The longest `.tooltip(..)`, in characters.
pub const TOOLTIP_MAX: usize = 200;

/// An extension element that renders a field's value read-only (`.display_element(..)`), with
/// the resource index column's sizing. A tag converts into one: `.display_element("x-tag")`.
///
/// ```
/// use backroom::DisplayElement;
/// let timeline = DisplayElement::new("shop-timeline").min_width(11.0).grow(2.0);
/// assert_eq!(timeline.tag, "shop-timeline");
/// assert_eq!(timeline.min_width, Some(11.0));
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "The extension element that renders a field's value read-only (`backroom::DisplayElement`).", transform = crate::wire::as_reply))]
pub struct DisplayElement {
    /// The custom element's tag, declared with `Extension::element`.
    pub tag: String,
    /// The index column's narrowest width in rem (2 to 40), the header label aside. Without it
    /// the column sizes as its field type does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "f64", description = "The index column's narrowest width, in rem.")
    )]
    pub min_width: Option<f64>,
    /// The index column's share of spare width (0 to 10): 0 keeps it at its minimum, 1 is plain
    /// text, 5 a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "f64", description = "The index column's share of spare width.")
    )]
    pub grow: Option<f64>,
}

impl DisplayElement {
    /// The narrowest `min_width`, in rem.
    pub const MIN_WIDTH_LOW: f64 = 2.0;
    /// The widest `min_width`, in rem.
    pub const MIN_WIDTH_HIGH: f64 = 40.0;
    /// The largest `grow`.
    pub const GROW_HIGH: f64 = 10.0;

    /// Element `tag`, sized as its field type.
    #[must_use]
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            min_width: None,
            grow: None,
        }
    }

    /// The index column's narrowest width, in rem (2 to 40; checked at boot).
    #[must_use]
    pub const fn min_width(mut self, rem: f64) -> Self {
        self.min_width = Some(rem);
        self
    }

    /// The index column's share of spare width (0 to 10; checked at boot).
    #[must_use]
    pub const fn grow(mut self, factor: f64) -> Self {
        self.grow = Some(factor);
        self
    }

    /// Why the sizing is out of range, if it is.
    pub(crate) fn size_problem(&self) -> Option<String> {
        if let Some(rem) = self.min_width
            && !(rem.is_finite() && (Self::MIN_WIDTH_LOW..=Self::MIN_WIDTH_HIGH).contains(&rem))
        {
            return Some(format!("`min_width` must be 2 to 40 rem (got {rem})"));
        }
        if let Some(factor) = self.grow
            && !(factor.is_finite() && (0.0..=Self::GROW_HIGH).contains(&factor))
        {
            return Some(format!("`grow` must be 0 to 10 (got {factor})"));
        }
        None
    }
}

impl From<&str> for DisplayElement {
    fn from(tag: &str) -> Self {
        Self::new(tag)
    }
}

impl From<String> for DisplayElement {
    fn from(tag: String) -> Self {
        Self::new(tag)
    }
}

/// The languages `.code_lang(..)` accepts.
pub const CODE_LANGS: [&str; 12] = [
    "html", "json", "sql", "css", "js", "ts", "xml", "yaml", "toml", "md", "rust", "bash",
];

impl CellHints {
    /// Whether no hint is set.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// A copy with display labels normalized (surrounding spaces trimmed on `empty_label`).
    pub(crate) fn normalized(&self) -> Self {
        let mut out = self.clone();
        for text in [&mut out.empty_label, &mut out.tooltip].into_iter().flatten() {
            let trimmed = text.trim();
            if trimmed.len() != text.len() {
                *text = trimmed.to_owned();
            }
        }
        out
    }

    /// Why the hints can't go on `field`, if they can't.
    pub(crate) fn problem(&self, field: &FieldDef, linked: bool) -> Option<String> {
        if self.truncate.is_some_and(|n| n == 0 || n > 1000) {
            return Some("`.truncate(n)` takes 1 to 1000 characters".to_owned());
        }
        if let Some(lang) = &self.code_lang {
            if field.display != Some(Display::Code) {
                return Some("`.code_lang(..)` needs `.code()`".to_owned());
            }
            if !CODE_LANGS.contains(&lang.as_str()) {
                return Some(format!(
                    "`.code_lang(\"{lang}\")` isn't one of {}",
                    CODE_LANGS.join(", ")
                ));
            }
        }
        if let Some(label) = &self.empty_label
            && !(1..=EMPTY_LABEL_MAX).contains(&label.trim().chars().count())
        {
            return Some(format!(
                "`.empty_label(..)` takes 1 to {EMPTY_LABEL_MAX} characters (not counting surrounding spaces)"
            ));
        }
        if let Some(tooltip) = &self.tooltip
            && !(1..=TOOLTIP_MAX).contains(&tooltip.trim().chars().count())
        {
            return Some(format!(
                "`.tooltip(..)` takes 1 to {TOOLTIP_MAX} characters (not counting surrounding spaces)"
            ));
        }
        if self.link_label.is_some() && !linked && field.display != Some(Display::Url) {
            return Some("`.link_label(..)` needs `.link(..)` or `.url()`".to_owned());
        }
        None
    }
}

/// What a relation-derived field ([`FieldDef::relation_derived`]) reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RelationDerived {
    /// `f.via`: a column of a related record.
    Via,
    /// `f.count`: how many related records the actor can see.
    Count,
    /// `f.sum`: a sum over the related records the actor can see.
    Sum,
    /// `f.many`: a many-to-many relation.
    Many,
    /// `f.inline_related`: the parent's own child rows, edited in its form.
    Inline,
}

/// How free-text search matches a field (by field kind).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "How free-text search matches a field (`backroom::schema::SearchMode`).")
)]
#[non_exhaustive]
pub enum SearchMode {
    /// By kind: a substring for text, an exact value for numbers, UUIDs, keys, and enums.
    #[default]
    #[cfg_attr(feature = "wire-contract", schemars(description = "By kind."))]
    Auto,
    /// A case-insensitive substring (text only).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A case-insensitive substring."))]
    Contains,
    /// Starts with the term (text only; can use an index).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Starts with the term."))]
    Prefix,
    /// Equals the term.
    Exact,
}

impl SearchMode {
    /// The mode's name (`auto`, `contains`, `prefix`, `exact`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Contains => "contains",
            Self::Prefix => "prefix",
            Self::Exact => "exact",
        }
    }
}

/// An enum value's label and description.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct OptionLabel {
    /// The value.
    pub value: String,
    /// The label, when the value has one.
    #[serde(default)]
    pub label: Option<String>,
    /// The description, when the value has one.
    #[serde(default)]
    pub description: Option<String>,
}

/// A read gate copied from a column a computed field reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadGate {
    /// The column the gate comes from.
    pub column: String,
    /// Whether the column is hidden from agents and services.
    pub human_only: bool,
    /// The column's read roles (empty: any).
    pub read_roles: Vec<String>,
}

/// A value the server fills in on a write, whatever the actor sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServerValue {
    /// Computed from the actor when a create omits the field.
    DefaultWith,
    /// Generated from another column when a create omits the field (or sends `null` or `""`).
    SlugFrom {
        /// The source column.
        source: String,
        /// Transliterated to ASCII first.
        ascii: bool,
    },
    /// Set on every create; nobody writes it.
    SetOnCreate,
    /// Set on every create and update; nobody writes it.
    SetOnSave,
    /// The actor's key (its owner's, for a delegated agent), decoded exactly as the
    /// column's type: `default_actor_key`, `stamp_actor_on_create`, `stamp_actor_on_save`.
    ActorKey {
        /// When it's set.
        on: ActorKeyOn,
        /// A default the caller may replace (`default_actor_key`), else a stamp nobody writes.
        overridable: bool,
    },
}

/// When an actor-key server value is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActorKeyOn {
    /// On create.
    Create,
    /// On create and update.
    Save,
}

impl ServerValue {
    /// The `x-admin.server_value` name.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::DefaultWith => "default_with",
            Self::SlugFrom { .. } => "slug_from",
            Self::SetOnCreate => "set_on_create",
            Self::SetOnSave => "set_on_save",
            Self::ActorKey { overridable: true, .. } => "default_actor_key",
            Self::ActorKey {
                on: ActorKeyOn::Create, ..
            } => "stamp_actor_on_create",
            Self::ActorKey {
                on: ActorKeyOn::Save, ..
            } => "stamp_actor_on_save",
        }
    }

    /// Whether the server always sets it and no actor may write it.
    pub const fn is_stamp(&self) -> bool {
        matches!(
            self,
            Self::SetOnCreate | Self::SetOnSave | Self::ActorKey { overridable: false, .. }
        )
    }
}

/// How the SPA presents a field's value. Presentation only. One per field; hints that combine
/// with any display are [`CellHints`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "How the SPA presents a value (`backroom::schema::Display`).")
)]
pub enum Display {
    /// A `mailto:` link.
    Email,
    /// An external link (only `http`/`https`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "An external link."))]
    Url,
    /// A money amount in `code` (ISO 4217); `minor_units` for integers counting cents.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A money amount."))]
    Currency {
        /// The currency code.
        #[cfg_attr(feature = "wire-contract", schemars(description = "The ISO 4217 code."))]
        code: String,
        /// Whether the integer counts the currency's minor units.
        #[cfg_attr(
            feature = "wire-contract",
            schemars(description = "Whether the integer counts minor units.")
        )]
        minor_units: bool,
    },
    /// Tones per enum value.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Tones per value."))]
    Badge {
        /// `(value, tone)` pairs.
        tones: Vec<(serde_json::Value, crate::widget::Tone)>,
    },
    /// Monospace; pretty-printed JSON on detail pages.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Monospace."))]
    Code,
    /// Markdown source, rendered safely on detail pages and previewed in the form (`.markdown()`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Markdown source."))]
    Markdown,
    /// An image at the URL: `https://` or a same-origin path, else plain text.
    #[cfg_attr(feature = "wire-contract", schemars(description = "An image at the URL."))]
    ImageUrl,
    /// A byte count in IEC units (`1.2 MiB`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A byte count."))]
    Bytes,
    /// A short number (`12.3k`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A short number."))]
    Compact,
    /// A date or time relative to now ("3 hours ago"), the absolute value as the title.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A time relative to now."))]
    Relative,
    /// A bar of `value / max`, clamped to 0–100 %, with the value beside it.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A bar of `value / max`."))]
    Progress {
        /// The value of a full bar: finite and above 0.
        #[cfg_attr(feature = "wire-contract", schemars(description = "The value of a full bar."))]
        max: f64,
    },
    /// A color as `#rrggbb`: a swatch beside the hex, and a color picker in forms. Every surface
    /// refuses any other text.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A `#rrggbb` color."))]
    Color,
}

/// What a [`Display::Color`] field takes, as a JSON Schema `pattern`.
pub(crate) const COLOR_PATTERN: &str = "^#[0-9a-fA-F]{6}$";

/// Whether `text` is a color a [`Display::Color`] field takes: `#` and six hex digits.
pub(crate) fn is_hex_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit())
}

impl Display {
    /// Why the hint can't go on a field of `kind`, if it can't.
    pub(crate) fn mismatch(&self, kind: &FieldType) -> Option<&'static str> {
        // `fields::check_resource` reports it first, with the fix.
        if kind.is_shaped() {
            return Some("display hints don't go on a shaped field; add `.raw_json()` to keep the raw JSON field");
        }
        let fits = match self {
            Self::Email | Self::Url => matches!(kind, FieldType::String | FieldType::Text),
            Self::Currency { minor_units: true, .. } => *kind == FieldType::Integer,
            Self::Currency { minor_units: false, .. } => {
                matches!(kind, FieldType::Integer | FieldType::Float | FieldType::Decimal)
            }
            // Badges on strings too.
            Self::Badge { .. } => matches!(
                kind,
                FieldType::Enum(_) | FieldType::String | FieldType::Text | FieldType::Bool
            ),
            Self::Code => matches!(kind, FieldType::RawJson | FieldType::Text | FieldType::String),
            Self::Markdown | Self::ImageUrl => matches!(kind, FieldType::Text | FieldType::String),
            Self::Bytes | Self::Compact | Self::Progress { .. } => {
                matches!(kind, FieldType::Integer | FieldType::Float | FieldType::Decimal)
            }
            Self::Relative => matches!(kind, FieldType::Timestamp | FieldType::Date | FieldType::DateTime),
            Self::Color => matches!(kind, FieldType::String | FieldType::Text),
        };
        // A boolean's tones name `true` and `false`, each at most once.
        if let (Self::Badge { tones }, FieldType::Bool) = (self, kind) {
            let mut seen = Vec::new();
            for (value, _) in tones {
                if !value.is_boolean() || seen.contains(&value) {
                    return Some("a boolean's badge tones name `true` and `false`, each at most once");
                }
                seen.push(value);
            }
        }
        (!fits).then_some(match self {
            Self::Email | Self::Url => "email and URL hints go on text fields",
            Self::Currency { minor_units: true, .. } => "minor-unit currency goes on integer fields",
            Self::Currency { .. } => "currency goes on number fields",
            Self::Badge { .. } => "badges go on enum, text or boolean fields",
            Self::Code => "code goes on JSON or text fields",
            Self::Markdown => "Markdown goes on text fields",
            Self::ImageUrl => "image URLs go on text fields",
            Self::Bytes => "`.bytes()` goes on number fields",
            Self::Compact => "`.compact()` goes on number fields",
            Self::Progress { .. } => "`.progress(max)` goes on number fields",
            Self::Relative => "`.relative()` goes on date and time fields",
            Self::Color => "`.color()` goes on text fields",
        })
    }

    /// Why the display's own settings are wrong, if they are.
    pub(crate) fn invalid(&self) -> Option<&'static str> {
        match self {
            Self::Progress { max } if !(max.is_finite() && *max > 0.0) => {
                Some("`.progress(max)` needs a finite `max` above 0")
            }
            Self::Badge { tones } if tones.is_empty() => Some("`.badge(..)` needs at least one tone"),
            _ => None,
        }
    }
}

/// A JSON object schema over `fields` for `op`: on create, `required` lists the required fields
/// the server doesn't fill in itself. Unknown properties are rejected.
pub fn record_schema<'a>(fields: impl IntoIterator<Item = &'a FieldDef>, op: WriteOp) -> serde_json::Value {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for field in fields {
        properties.insert(field.name.clone(), field.json_schema_for(Some(op)));
        if op == WriteOp::Create && field.publishes_required() {
            required.push(serde_json::Value::String(field.name.clone()));
        }
    }
    serde_json::json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

// The field schemas every surface publishes, built with the resource's whole field
// list, so a condition's controllers resolve to their labels and enum titles even when this actor
// can't write them (read-only, hidden on create).
/// `field`'s schema for `op` (`None`: the read schema), as [`FieldDef::json_schema_for`], plus the
/// condition's sentence ("Only used when Gift is Yes.", with "Cleared when it stops being used." /
/// "Required then.") at the end of `description`, and `x-admin.int_range` on an integer that a
/// condition compares (`eq`, `ne`, `is_in`; never for a presence-only controller, whose range
/// may be wider than JavaScript's safe integers). `fields` is the resource's field list.
pub fn field_schema_for(fields: &[FieldDef], field: &FieldDef, op: Option<WriteOp>) -> serde_json::Value {
    field.schema_json(|field| projected_schema(fields, field, op))
}

fn projected_schema(fields: &[FieldDef], field: &FieldDef, op: Option<WriteOp>) -> crate::wire::manifest::FieldSchema {
    let mut schema = field.typed_schema(op);
    let lookup = |name: &str| fields.iter().find(|candidate| candidate.name == name);
    if let Some(sentence) = crate::fields::when::sentence(field, &lookup) {
        let text = match schema.schema.get("description").and_then(serde_json::Value::as_str) {
            Some(text) if !text.is_empty() => format!("{text} {sentence}"),
            _ => sentence,
        };
        schema.schema.insert("description".into(), text.into());
    }
    if let (FieldType::Integer, Some((min, max))) = (&field.kind, field.int_range)
        && fields.iter().any(|other| {
            other
                .conditions()
                .any(|(_, when)| crate::fields::when::compared(when).contains(&field.name.as_str()))
        })
    {
        schema
            .admin
            .int_range(Some(crate::wire::manifest::IntRange { min, max }));
    }
    schema
}

/// [`record_schema`] through [`field_schema_for`]: a write body over `writable` for `op`, its
/// descriptions built with the resource's whole field list `fields`.
pub fn record_schema_for<'a>(
    fields: &[FieldDef],
    writable: impl IntoIterator<Item = &'a FieldDef>,
    op: WriteOp,
) -> serde_json::Value {
    let mut schema = record_schema(writable, op);
    if let Some(properties) = schema["properties"].as_object_mut() {
        for (name, property) in properties.iter_mut() {
            if let Some(field) = fields.iter().find(|field| field.name == *name) {
                *property = field_schema_for(fields, field, Some(op));
            }
        }
    }
    schema
}

pub(crate) fn live_record_schema<'a>(
    ctx: &crate::AdminContext,
    fields: &[FieldDef],
    writable: impl IntoIterator<Item = &'a FieldDef>,
    op: WriteOp,
) -> Value {
    let resolved: Vec<_> = writable
        .into_iter()
        .map(|f| crate::fields::when::resolved(ctx, fields, f))
        .collect();
    let mut schema = record_schema(resolved.iter().map(|x| x.as_ref()), op);
    for f in resolved {
        schema["properties"][&f.name] = field_schema_for(fields, &f, Some(op));
    }
    schema
}

/// The value type of a [`FieldDef`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "options", rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldType {
    /// Short text.
    String,
    /// Long text.
    Text,
    /// Signed integer.
    Integer,
    /// Floating-point number.
    Float,
    /// Boolean.
    Bool,
    /// One of a fixed set of strings.
    Enum(Vec<String>),
    /// An instant (ISO-8601 date-time).
    Timestamp,
    /// A calendar date (ISO-8601).
    Date,
    /// A UUID string.
    Uuid,
    /// A decimal number, as a string (`"12.50"`) so precision survives every client.
    Decimal,
    /// A wall-clock time (`HH:MM[:SS[.fraction]]`).
    Time,
    /// A date and wall-clock time with no zone (`YYYY-MM-DDTHH:MM[:SS[.fraction]]`).
    DateTime,
    /// A password: write-only, hashed by the model, never read back.
    Password,
    /// Arbitrary JSON.
    RawJson,
    /// A key referencing another resource.
    Relation(RelationDef),
    /// A many-to-many relation to another resource (`f.many`): the related keys.
    Many(ManyDef),
    // The five shapes, each carrying its one constraint tree (validated by
    // `fields::shape::check` and published by `fields::shape::publish`), boxed to keep
    // `FieldType` small.
    /// A list of unique strings or integers (`x-admin.kind: tags`).
    Tags(Box<crate::fields::shape::Constraints>),
    /// A list of unique values of a string enum (`multi_select`).
    MultiSelect(Box<crate::fields::shape::Constraints>),
    /// A map of text keys to text, numbers or booleans (`key_value`).
    KeyValue(Box<crate::fields::shape::Constraints>),
    /// An object with declared properties (`struct`).
    Struct(Box<crate::fields::shape::Constraints>),
    /// A list of objects with declared properties (`repeater`).
    Repeater(Box<crate::fields::shape::Constraints>),
    // A file field. Its column holds a storage key; replies carry the read value.
    /// A file or image (`.file(..)` / `.image()`): the column holds a storage key, which no output
    /// ever carries.
    File(crate::files::FileDef),
    /// A parent's own child rows, edited in its form and written in its write
    /// (`f.inline_related`). The tag matches the manifest's `x-admin.kind`.
    #[serde(rename = "inline_related")]
    Inline(Box<InlineDef>),
}

/// The child rows of a [`FieldType::Inline`] field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct InlineDef {
    /// The child resource's slug.
    pub child: String,
    /// The child's belongs-to column into the parent.
    pub fk: String,
    /// The child columns edited inline, in order.
    pub fields: Vec<String>,
    /// The child's integer column the rows are ordered by, which the kernel assigns.
    pub order_by: Option<String>,
    /// The most rows the set holds (1–50).
    pub max_items: u32,
    /// The child model as declared (boot resolves and checks it).
    #[serde(skip)]
    pub(crate) model: Option<crate::relations::ModelRef>,
    /// `.target("slug")`: the child resource, when its model has several.
    #[serde(skip)]
    pub(crate) target: Option<String>,
    /// Whether `.fields(..)` named the columns (otherwise boot fills the child's form fields).
    #[serde(skip)]
    pub(crate) declared_fields: bool,
}

impl InlineDef {
    /// The default and largest `max_items`.
    pub const MAX_ITEMS: u32 = 50;
    /// The most columns a row edits.
    pub const MAX_FIELDS: usize = 12;
}

impl FieldType {
    /// The constraint tree of a shaped kind.
    pub fn shape(&self) -> Option<&crate::fields::shape::Constraints> {
        match self {
            Self::Tags(shape)
            | Self::MultiSelect(shape)
            | Self::KeyValue(shape)
            | Self::Struct(shape)
            | Self::Repeater(shape) => Some(shape),
            _ => None,
        }
    }

    /// The constraint tree of a shaped kind, mutably.
    pub fn shape_mut(&mut self) -> Option<&mut crate::fields::shape::Constraints> {
        match self {
            Self::Tags(shape)
            | Self::MultiSelect(shape)
            | Self::KeyValue(shape)
            | Self::Struct(shape)
            | Self::Repeater(shape) => Some(shape),
            _ => None,
        }
    }

    /// Whether this is one of the five shapes.
    pub const fn is_shaped(&self) -> bool {
        matches!(
            self,
            Self::Tags(_) | Self::MultiSelect(_) | Self::KeyValue(_) | Self::Struct(_) | Self::Repeater(_)
        )
    }

    /// Whether the value is JSON in storage: raw JSON or a shape.
    pub const fn is_json(&self) -> bool {
        matches!(self, Self::RawJson) || self.is_shaped()
    }
}

/// The target and shape of a [`FieldType::Many`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ManyDef {
    /// The target resource's slug.
    pub target_resource: String,
    /// The target field shown as the label.
    pub display_field: String,
    /// A value of the record (`Field`) or a tab on the record page (`Tab`).
    pub mode: ManyMode,
    /// The most keys a record's value lists (1–500).
    pub max_items: u32,
    /// The join row's columns the tab shows (read-only, never sortable).
    pub pivot: Vec<PivotDef>,
    /// The related resource's fields the tab shows (empty: its list columns).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
}

/// What narrows a relation field's write targets.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Relatable {
    /// `.relatable_scope(..)`: a static clause on the target's columns.
    pub scope: Option<crate::security::FilterExpr>,
    /// The model the clause was written for (boot checks it is the target's).
    pub scope_model: Option<crate::relations::ModelRef>,
    /// `.scoped_by(parent_col, child_col)`, belongs-to only.
    pub scoped_by: Option<ScopedBy>,
    /// The clause's own error, reported at boot.
    pub error: Option<String>,
}

/// The target's `child` column equals this row's `parent` column.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScopedBy {
    /// The source column (the controller).
    pub parent: String,
    /// The target column.
    pub child: String,
    /// The model `child` belongs to (boot checks it is the target's).
    pub model: crate::relations::ModelRef,
}

/// How a many-to-many field shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub enum ManyMode {
    /// The related keys are a value of the record.
    #[default]
    Field,
    /// The related records are a tab on the record page.
    Tab,
}

/// A join-row column a many-to-many tab shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PivotDef {
    /// The join table's column.
    pub name: String,
    /// Human label.
    pub label: String,
    /// Value type.
    pub kind: FieldType,
    /// Whether the column may be `null`.
    pub nullable: bool,
}

/// The target of a [`FieldType::Relation`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "A belongs-to field's target (`backroom::schema::RelationDef`).",
        rename = "RelationTarget"
    )
)]
#[non_exhaustive]
pub struct RelationDef {
    /// The target resource's slug.
    pub target_resource: String,
    /// The target field shown as the option label.
    pub display_field: String,
}

impl RelationDef {
    /// A relation to `target_resource`, labelled by `display_field`.
    pub fn new(target_resource: impl Into<String>, display_field: impl Into<String>) -> Self {
        Self {
            target_resource: target_resource.into(),
            display_field: display_field.into(),
        }
    }
}

impl FieldDef {
    /// How free-text search matches the field, as the MCP list tool names it: a string field's
    /// mode (`contains` for `auto`), `exact` for any other kind.
    pub(crate) fn search_mode_name(&self) -> &'static str {
        match (&self.kind, self.search_mode) {
            (FieldType::String | FieldType::Text, SearchMode::Prefix) => "prefix",
            (FieldType::String | FieldType::Text, SearchMode::Exact) => "exact",
            (FieldType::String | FieldType::Text, _) => "contains",
            _ => "exact",
        }
    }

    /// A plain field: not required, not nullable, shown in lists, and read and written by whoever
    /// the resource's policy admits.
    pub fn new(name: impl Into<String>, kind: FieldType) -> Self {
        let name = name.into();
        Self {
            label: humanize(&name),
            name,
            kind,
            required: false,
            nullable: false,
            read_only: false,
            sortable: false,
            filterable: false,
            searchable: false,
            show_in_list: true,
            read_roles: Vec::new(),
            write_roles: Vec::new(),
            human_only: false,
            redact_in_audit: false,
            help: None,
            placeholder: None,
            default: None,
            panel: None,
            hide_on_detail: false,
            hide_on_create: false,
            hide_on_update: false,
            rules: Vec::new(),
            display: None,
            server: None,
            list_optional: false,
            editable_on_index: false,
            computed: false,
            search_mode: SearchMode::Auto,
            option_labels: Vec::new(),
            options_with: None,
            dependent: None,
            read_gates: Vec::new(),
            sort_reads: Vec::new(),
            sort_order: Vec::new(),
            search_in: Vec::new(),
            relation_derived: None,
            int_range: None,
            single_precision: false,
            raw_json_reason: None,
            visible_when: None,
            clear_when_hidden: false,
            readonly_when: None,
            required_when: None,
            relatable: None,
            create_inline: false,
            toggle: false,
            tab: None,
            span: None,
            hints: CellHints::default(),
            read_only_on_update: false,
            element: None,
            display_element: None,
            nulls: None,
            summary: None,
            by_title: TitleIntent::default(),
            reorder_fill: false,
            stamp: false,
            file_meta: crate::files::meta::FileMeta::default(),
            file_meta_of: None,
            file_meta_fills: false,
            opened: false,
        }
    }

    /// Whether the field is conditional (it has `visible_when`, `readonly_when` or
    /// `required_when`).
    pub const fn is_conditional(&self) -> bool {
        self.visible_when.is_some() || self.readonly_when.is_some() || self.required_when.is_some()
    }

    /// The field's conditions (`visible_when`, `readonly_when`, `required_when`), with
    /// their names.
    pub fn conditions(&self) -> impl Iterator<Item = (&'static str, &crate::security::FilterExpr)> {
        [
            ("visible_when", self.visible_when.as_ref()),
            ("readonly_when", self.readonly_when.as_ref()),
            ("required_when", self.required_when.as_ref()),
        ]
        .into_iter()
        .filter_map(|(name, clause)| Some((name, clause?)))
    }

    /// Whether the field is derived from a relation (`f.via`, `f.count`, `f.sum`, `f.many`).
    pub const fn is_relation_derived(&self) -> bool {
        self.relation_derived.is_some()
    }

    /// Every column the field's sort reads ([`sort_reads`](Self::sort_reads), else the field).
    pub fn sort_columns(&self) -> Vec<&str> {
        if self.sort_reads.is_empty() {
            vec![self.name.as_str()]
        } else {
            self.sort_reads.iter().map(String::as_str).collect()
        }
    }

    /// Every column an order by the field reads: its sort's declared reads (else the field) and
    /// the columns the order itself uses (a JSON path's column; the field itself when it names
    /// none), each once. Every sort by the field, a default sort's tie-breakers and a widget's
    /// included, needs the caller to read all of them.
    pub(crate) fn order_columns(&self) -> Vec<&str> {
        let mut columns = self.sort_columns();
        if self.sort_order.is_empty() && !columns.contains(&self.name.as_str()) {
            columns.push(self.name.as_str());
        }
        for expr in &self.sort_order {
            let column = expr.split_once("->").map_or(expr.as_str(), |(column, _)| column);
            if !columns.contains(&column) {
                columns.push(column);
            }
        }
        columns
    }

    /// The label of enum value `value`, if it has one.
    pub fn option_label(&self, value: &str) -> Option<&str> {
        self.option_labels
            .iter()
            .find(|option| option.value == value)
            .and_then(|option| option.label.as_deref())
    }

    /// Whether the server fills the field in on `op` when the write leaves it out: on create, a
    /// static default or any [`ServerValue`]; on update, `set_on_save`. The one omission
    /// predicate behind the kernel, both JSON Schemas, and the SPA's `required`.
    pub fn filled_by_server(&self, op: WriteOp) -> bool {
        match op {
            WriteOp::Create => {
                self.default.is_some() || self.server.is_some() || self.reorder_fill || self.file_meta_fills
            }
            WriteOp::Update => matches!(
                self.server,
                Some(
                    ServerValue::SetOnSave
                        | ServerValue::ActorKey {
                            on: ActorKeyOn::Save,
                            overridable: false
                        }
                )
            ),
        }
    }

    /// Whether a create schema lists the field as `required`: required, and not filled in by the
    /// server.
    pub fn publishes_required(&self) -> bool {
        // A conditional field is required only while shown (`required_when_visible`).
        self.required && self.visible_when.is_none() && !self.filled_by_server(WriteOp::Create)
    }

    /// Whether no write may leave the field an empty string: required text. Wider than
    /// [`publishes_required`](Self::publishes_required): a create may leave out a field the server
    /// fills in, but an update that blanks it has nothing to fill it with.
    pub(crate) fn refuses_blank(&self) -> bool {
        self.required && self.visible_when.is_none() && matches!(self.kind, FieldType::String | FieldType::Text)
    }

    /// Whether the server always sets the field (`set_on_create` / `set_on_save`).
    pub fn is_stamped(&self) -> bool {
        self.server.as_ref().is_some_and(ServerValue::is_stamp)
    }

    /// Sets how the SPA presents the value.
    #[must_use]
    pub fn display(mut self, display: Display) -> Self {
        self.display = Some(display);
        self
    }

    /// Sets the help text.
    #[must_use]
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Renders the field with extension element `tag` (declared with
    /// `Extension::element`) in forms and on the record page, with the built-in control as its
    /// fallback.
    #[must_use]
    pub fn element(mut self, tag: impl Into<String>) -> Self {
        self.element = Some(tag.into());
        self
    }

    /// Renders the field's value with extension element `display` (a tag, or a
    /// [`DisplayElement`] with the index column's sizing) in list cells, related cells, on the
    /// record page, in the peek sheet and in form asides. Forms keep their editor; on the record
    /// page it wins over [`element`](Self::element). The built-in value is its fallback.
    #[must_use]
    pub fn display_element(mut self, display: impl Into<DisplayElement>) -> Self {
        self.display_element = Some(display.into());
        self
    }

    /// Sets the input placeholder.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Sets the suggested value for new records.
    #[must_use]
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        self
    }

    /// Puts the field in the panel `name`.
    #[must_use]
    pub fn panel(mut self, name: impl Into<String>) -> Self {
        self.panel = Some(name.into());
        self
    }

    /// Hides the field on the detail page (presentation only).
    #[must_use]
    pub const fn hide_on_detail(mut self) -> Self {
        self.hide_on_detail = true;
        self
    }

    /// Hides the field on the create form; it is then not writable on create.
    #[must_use]
    pub const fn hide_on_create(mut self) -> Self {
        self.hide_on_create = true;
        self
    }

    /// Hides the field on the update form; it is then not writable on update.
    #[must_use]
    pub const fn hide_on_update(mut self) -> Self {
        self.hide_on_update = true;
        self
    }

    /// Adds a rule for create and update.
    #[must_use]
    pub fn rule(mut self, rule: Rule) -> Self {
        self.rules.push(FieldRule { rule, on: None });
        self
    }

    /// Adds a rule for one write only.
    #[must_use]
    pub fn rule_on(mut self, op: WriteOp, rule: Rule) -> Self {
        self.rules.push(FieldRule { rule, on: Some(op) });
        self
    }

    /// Whether nobody may ever read the field back (passwords).
    pub const fn is_write_only(&self) -> bool {
        matches!(self.kind, FieldType::Password)
    }

    /// Whether the field is hidden on (and so not writable through) `op`.
    pub const fn hidden_on(&self, op: WriteOp) -> bool {
        match op {
            WriteOp::Create => self.hide_on_create,
            WriteOp::Update => self.hide_on_update,
        }
    }

    /// Sets the label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Marks the field required: a create must send it, and no write can set it to `null` or, for
    /// text, to an empty string.
    #[must_use]
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Marks the field nullable.
    #[must_use]
    pub const fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// Marks the field read-only.
    #[must_use]
    pub const fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Lets the list edit it in place (a boolean, or an enum of up to six values, shown in the
    /// list and written by anyone who may update it; checked at boot).
    #[must_use]
    pub const fn editable_on_index(mut self) -> Self {
        self.editable_on_index = true;
        self
    }

    /// Allows sorting.
    #[must_use]
    pub const fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    /// Allows filtering.
    #[must_use]
    pub const fn filterable(mut self) -> Self {
        self.filterable = true;
        self
    }

    /// Includes the field in free-text search.
    #[must_use]
    pub const fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    /// Hides the field from index tables.
    #[must_use]
    pub const fn hide_from_list(mut self) -> Self {
        self.show_in_list = false;
        self
    }

    /// Restricts reading to `roles`.
    #[must_use]
    pub fn read_roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.read_roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// Restricts writing to `roles`.
    #[must_use]
    pub fn write_roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.write_roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// Keeps the field to people: agents and services neither read nor write it, on any surface.
    #[must_use]
    pub const fn human_only(mut self) -> Self {
        self.human_only = true;
        self
    }

    /// Whether agents and services can't see the field: it is [`human_only`](Self::human_only),
    /// redacted, or a password.
    pub const fn is_agent_hidden(&self) -> bool {
        self.human_only || self.redact_in_audit || self.is_write_only()
    }

    /// Masks the value in audit logs and approval previews, and keeps the field to people.
    #[must_use]
    pub const fn redact_in_audit(mut self) -> Self {
        self.redact_in_audit = true;
        self
    }

    /// The field's read schema: [`json_schema_for`](Self::json_schema_for) with no write.
    pub fn json_schema(&self) -> serde_json::Value {
        self.json_schema_for(None)
    }

    /// The field's JSON Schema (Draft 2020-12) for `op` (`None`: reading), with the rules that
    /// apply to it and `x-admin` rendering hints. MCP strips the hints with [`mcp_sanitize`].
    pub fn json_schema_for(&self, op: Option<WriteOp>) -> serde_json::Value {
        self.schema_json(|field| field.typed_schema(op))
    }

    // Public schema helpers also work on partially configured fields before boot.
    // Server-only conditions are rejected at boot and have no form wire variant.
    fn schema_json(&self, build: impl FnOnce(&Self) -> crate::wire::manifest::FieldSchema) -> Value {
        if !self
            .conditions()
            .any(|(_, expr)| expr.is_opaque() || expr.has_related() || expr.has_columns())
        {
            return serde_json::to_value(build(self)).unwrap();
        }
        let mut field = self.clone();
        field.visible_when = None;
        field.required_when = None;
        field.readonly_when = None;
        let mut schema = serde_json::to_value(build(&field)).unwrap();
        for (name, expr) in self.conditions().filter(|(_, e)| !e.has_relative()) {
            schema["x-admin"][name] = serde_json::to_value(expr).unwrap_or_default();
        }
        if self.visible_when.is_some() {
            schema["x-admin"]["clear_when_hidden"] = self.clear_when_hidden.into();
            schema["x-admin"]["required_when_visible"] = self.required.into();
        }
        schema
    }

    fn typed_schema(&self, op: Option<WriteOp>) -> crate::wire::manifest::FieldSchema {
        use crate::wire::manifest::{AdminHints, Dynamic, FieldSchema, ServerValueCode};
        use serde_json::json;

        let mut schema = match &self.kind {
            FieldType::String | FieldType::Text => json!({ "type": "string" }),
            FieldType::Integer => json!({ "type": "integer" }),
            FieldType::Float => json!({ "type": "number" }),
            FieldType::Bool => json!({ "type": "boolean" }),
            FieldType::Enum(values) => json!({ "type": "string", "enum": values }),
            FieldType::Timestamp => json!({ "type": "string", "format": "date-time" }),
            FieldType::Date => json!({ "type": "string", "format": "date" }),
            FieldType::Uuid => json!({ "type": "string", "format": "uuid" }),
            FieldType::Decimal => json!({ "type": "string", "format": "decimal" }),
            FieldType::Time => json!({ "type": "string", "format": "time" }),
            FieldType::DateTime => json!({ "type": "string", "format": "date-time-local" }),
            FieldType::Password => json!({ "type": "string", "minLength": 1, "maxLength": 72 }),
            FieldType::RawJson => json!({ "type": ["object", "array", "string", "number", "boolean"] }),
            FieldType::Relation(_) => json!({ "type": ["integer", "string"] }),
            FieldType::Many(_) => json!({ "type": "array", "items": { "type": ["integer", "string"] } }),
            // The rows' own schema is the child's, per actor: the manifest and the tools build it.
            FieldType::Inline(_) => json!({ "type": "object" }),
            // Generated from the constraint tree, never copied from `schemars`.
            FieldType::Tags(shape)
            | FieldType::MultiSelect(shape)
            | FieldType::KeyValue(shape)
            | FieldType::Struct(shape)
            | FieldType::Repeater(shape) => {
                let mut schema = crate::fields::shape::publish(shape);
                if let Some(object) = schema.as_object_mut() {
                    // The field's own label and help replace the type's title and doc comment.
                    object.remove("title");
                    object.remove("description");
                }
                schema
            }
            // The read value, or the write value `{ upload }`.
            FieldType::File(_) if op.is_some() => crate::files::FileDef::write_schema(),
            FieldType::File(_) => crate::files::FileDef::read_schema(),
        };
        let slug_create = op == Some(WriteOp::Create) && matches!(self.server, Some(ServerValue::SlugFrom { .. }));
        if self.refuses_blank()
            && match op {
                Some(WriteOp::Create) => self.publishes_required(),
                Some(WriteOp::Update) => true,
                None => false,
            }
        {
            Rule::MinLength(1).apply(&mut schema);
        }
        // A decimal is a JSON string, where `minimum` / `maximum` mean nothing: its bounds go in
        // `x-admin` as exact decimal strings, and in the description.
        let decimal = self.kind == FieldType::Decimal;
        for rule in self.rules.iter().filter(|rule| rule.applies(op)) {
            if !(decimal && matches!(rule.rule, Rule::Min(_) | Rule::Max(_))) {
                rule.rule.apply(&mut schema);
            }
        }
        // Every surface refuses any other text, so a client can check it first.
        if self.display == Some(Display::Color) {
            schema["pattern"] = json!(COLOR_PATTERN);
        }
        let (decimal_min, decimal_max) = if decimal { self.decimal_bounds(op) } else { (None, None) };
        // A generated slug's create schema accepts what the kernel accepts: `""` and `null` mean
        // "generate it", so a minimum length moves to the description and a pattern admits `""`.
        let mut slug_min = None;
        if slug_create && let Some(object) = schema.as_object_mut() {
            slug_min = object.remove("minLength");
            if let Some(Value::String(pattern)) = object.get("pattern").cloned() {
                object.insert("pattern".into(), Value::String(format!("^$|(?:{pattern})")));
            }
        }
        // A conditional nullable field stays nullable in write schemas.
        if slug_create || (self.nullable && !(op.is_some() && self.required && self.visible_when.is_none())) {
            schema = profile::make_nullable(schema);
        }
        // The titled `oneOf` comes last, from the effective (narrowed, nullable) `enum`, so both
        // accept exactly the same set.
        // An integer field's `.choices` publish the same titled `oneOf`.
        if matches!(self.kind, FieldType::Enum(_) | FieldType::Integer)
            && profile::has_annotations(&self.option_labels)
            && let Some(Value::Array(values)) = schema.get("enum").cloned()
        {
            schema["oneOf"] = profile::titled_one_of(&values, &self.option_labels);
        }
        // A boolean's `.labels(..)`: the same titled `oneOf`, over `true`, `false` (and `null`).
        if self.kind == FieldType::Bool && profile::has_annotations(&self.option_labels) {
            let nullable = schema["type"]
                .as_array()
                .is_some_and(|kinds| kinds.contains(&Value::from("null")));
            let mut values = vec![Value::Bool(true), Value::Bool(false)];
            if nullable {
                values.push(Value::Null);
            }
            schema["oneOf"] = profile::titled_one_of(&values, &self.option_labels);
        }
        let title_at = schema.as_object().unwrap().len();
        let currency = match &self.display {
            Some(Display::Currency {
                code,
                minor_units: false,
            }) => Some(format!("Amount in {code}.")),
            Some(Display::Currency {
                code,
                minor_units: true,
            }) => Some(format!("Amount in {code} minor units (such as cents).")),
            _ => None,
        };
        let bounds = match (&decimal_min, &decimal_max) {
            (Some(min), Some(max)) => Some(format!("A decimal from {min} to {max}.")),
            (Some(min), None) => Some(format!("A decimal of at least {min}.")),
            (None, Some(max)) => Some(format!("A decimal of at most {max}.")),
            (None, None) => None,
        };
        let rule_text = rules::describe_field(self, op);
        let server_text = match (&self.server, op) {
            (
                Some(ServerValue::DefaultWith | ServerValue::ActorKey { overridable: true, .. }),
                Some(WriteOp::Create),
            ) => Some("Set automatically when omitted.".to_owned()),
            (Some(ServerValue::SlugFrom { source, .. }), Some(WriteOp::Create)) => {
                let min = slug_min
                    .as_ref()
                    .and_then(Value::as_u64)
                    .map(|min| format!(" When given, at least {min} characters."))
                    .unwrap_or_default();
                Some(format!(
                    "Generated from {} when omitted, empty or null.{min}",
                    rules::column_label(source)
                ))
            }
            (
                Some(
                    ServerValue::SetOnCreate
                    | ServerValue::SetOnSave
                    | ServerValue::ActorKey { overridable: false, .. },
                ),
                _,
            ) => Some("Set automatically.".to_owned()),
            _ => None,
        };
        // One sentence per cap of a shaped field.
        let shape_text = self
            .kind
            .shape()
            .map(|shape| crate::fields::shape::sentences(shape).join(" "))
            .filter(|text| !text.is_empty());
        // Markdown on every surface; the toggle's sentence in write schemas.
        let markdown_text = (self.display == Some(Display::Markdown)).then_some("Markdown.");
        let toggle_text =
            (self.toggle && op.is_some()).then_some("Set it to a date to switch it on, and null to switch it off.");
        let description: Vec<&str> = [
            self.help.as_deref(),
            markdown_text,
            currency.as_deref(),
            bounds.as_deref(),
            rule_text.as_deref(),
            server_text.as_deref(),
            shape_text.as_deref(),
            toggle_text,
        ]
        .into_iter()
        .flatten()
        .collect();
        if !description.is_empty() {
            schema["description"] = description.join(" ").into();
        }
        if let Some(default) = &self.default {
            schema["default"] = default.clone();
        }
        let mut admin = AdminHints::new((&self.kind).into());
        admin.read_only(self.read_only.then_some(true));
        admin.sortable(self.sortable.then_some(true));
        admin.filterable(self.filterable.then_some(true));
        admin.searchable(self.searchable.then_some(true));
        admin.show_in_list(self.show_in_list.then_some(true));
        admin.raw_json((self.kind == FieldType::RawJson).then_some(true));
        admin.relation(self.relation().cloned());
        admin.placeholder(self.placeholder.clone());
        admin.display(self.display.clone());
        admin.summary(self.summary);
        admin.panel(self.panel.clone());
        admin.hide_on_detail(self.hide_on_detail.then_some(true));
        admin.hide_on_create(self.hide_on_create.then_some(true));
        admin.hide_on_update(self.hide_on_update.then_some(true));
        admin.list_optional(self.list_optional.then_some(true));
        admin.editable_on_index(self.editable_on_index.then_some(true));
        admin.computed(self.computed.then_some(true));
        admin.hints((!self.hints.is_empty()).then(|| self.hints.normalized()));
        admin.search_mode(self.searchable.then_some(self.search_mode));
        admin.help(self.help.clone());
        admin.tab(self.tab.clone());
        admin.options(self.options_with.is_some().then_some(Dynamic::Dynamic));
        admin.span(self.span.map(|span| match span {
            crate::fields::layout::FieldSpan::Cols(n) => crate::layout::Span::Cols(n),
            crate::fields::layout::FieldSpan::Full => crate::layout::Span::Full,
        }));
        admin.toggle(self.toggle.then_some(true));
        admin.element(self.element.clone());
        admin.display_element(self.display_element.clone());
        if let Some(when) = self.visible_when.as_ref().filter(|e| !e.has_relative()) {
            admin.visible_when(Some(when.into()));
            admin.clear_when_hidden(Some(self.clear_when_hidden));
            admin.required_when_visible(Some(self.required));
        }
        admin.readonly_when(
            self.readonly_when
                .as_ref()
                .filter(|e| !e.has_relative())
                .map(Into::into),
        );
        admin.required_when(
            self.required_when
                .as_ref()
                .filter(|e| !e.has_relative())
                .map(Into::into),
        );
        if let Some(server) = &self.server {
            admin.server_value(Some(ServerValueCode::from_name(server.name())));
            if let ServerValue::SlugFrom { source, ascii } = server {
                admin.slug_from(Some(source.clone()));
                admin.slug_ascii(Some(*ascii));
            }
        }
        let rules = rules::admin_rules(self, op);
        admin.rules((!rules.is_empty()).then_some(rules));
        admin.minimum(decimal_min);
        admin.maximum(decimal_max);
        if let FieldType::File(def) = &self.kind {
            admin.file(Some(def.admin_hints()));
        }
        let Value::Object(keywords) = schema else {
            unreachable!("field schema object")
        };
        FieldSchema::new(keywords, title_at, self.label.clone(), admin)
    }

    /// The tightest `min` and `max` that apply to `op`, as exact decimal strings (each as the
    /// resource file wrote it).
    fn decimal_bounds(&self, op: Option<WriteOp>) -> (Option<String>, Option<String>) {
        use std::cmp::Ordering;

        type Bound = Option<(laravel::numeric::Decimal, String)>;
        fn keep(slot: &mut Bound, bound: &serde_json::Number, wins: Ordering) {
            if let Some(value) = rules::decimal_bound(bound)
                && slot.as_ref().is_none_or(|(current, _)| value.cmp(current) == wins)
            {
                *slot = Some((value, bound.to_string()));
            }
        }
        let (mut min, mut max): (Bound, Bound) = (None, None);
        for rule in self.rules.iter().filter(|rule| rule.applies(op)) {
            match &rule.rule {
                Rule::Min(bound) => keep(&mut min, bound, Ordering::Greater),
                Rule::Max(bound) => keep(&mut max, bound, Ordering::Less),
                _ => {}
            }
        }
        (min.map(|(_, text)| text), max.map(|(_, text)| text))
    }

    /// The relation target, if this is a relation field.
    pub const fn relation(&self) -> Option<&RelationDef> {
        match &self.kind {
            FieldType::Relation(relation) => Some(relation),
            _ => None,
        }
    }
}

/// `HH:MM[:SS[.fraction]]` that parses as a civil time.
pub(crate) fn is_civil_time(text: &str) -> bool {
    time_grammar(text) && text.parse::<jiff::civil::Time>().is_ok()
}

/// `YYYY-MM-DDTHH:MM[:SS[.fraction]]`, with no offset or zone, that parses as a civil date-time.
pub(crate) fn is_civil_datetime(text: &str) -> bool {
    let Some((date, time)) = text.split_once('T') else {
        return false;
    };
    let date_ok = date.len() == 10
        && date.char_indices().all(|(index, ch)| {
            if index == 4 || index == 7 {
                ch == '-'
            } else {
                ch.is_ascii_digit()
            }
        });
    date_ok && time_grammar(time) && text.parse::<jiff::civil::DateTime>().is_ok()
}

/// `HH:MM`, then optionally `:SS`, then optionally `.` and 1–9 digits; nothing else.
fn time_grammar(text: &str) -> bool {
    let bytes = text.as_bytes();
    let two_digits = |at: usize| {
        bytes
            .get(at..at + 2)
            .is_some_and(|pair| pair.iter().all(u8::is_ascii_digit))
    };
    if !(two_digits(0) && bytes.get(2) == Some(&b':') && two_digits(3)) {
        return false;
    }
    match bytes.get(5) {
        None => true,
        Some(b':') if two_digits(6) => match bytes.get(8) {
            None => true,
            Some(b'.') => {
                let fraction = &bytes[9..];
                (1..=9).contains(&fraction.len()) && fraction.iter().all(u8::is_ascii_digit)
            }
            Some(_) => false,
        },
        Some(_) => false,
    }
}

/// The most keys one `has` / `has_none` operand takes.
pub const MAX_HAS_KEYS: usize = 100;

/// The operand schema of a many field's `has` / `has_none`: 1–100 keys of the target,
/// `{ "type": "array", "items": <key>, "minItems": 1, "maxItems": 100 }`. The one source of the
/// URL form (`filter[tags][has]=3,7`), the MCP `filters.tags.has` schema, the CLI's
/// `--filter "tags[has]=3,7"` and the kernel's check of the operand. `None` for any other field or
/// operator. A date or timestamp field's `within` takes a period token (`7d`, `mtd`, ..) as text.
pub fn operand_schema(field: &FieldDef, op: &str) -> Option<serde_json::Value> {
    if op == "within" && crate::security::enforce::field_filter_operators(field).contains(&"within") {
        return Some(serde_json::json!({
            "type": "string",
            "pattern": crate::security::enforce::WITHIN_PATTERN,
        }));
    }
    if !matches!(field.kind, FieldType::Many(_)) || !matches!(op, "has" | "has_none") {
        return None;
    }
    Some(serde_json::json!({
        "type": "array",
        "items": { "type": ["integer", "string"] },
        "minItems": 1,
        "maxItems": MAX_HAS_KEYS,
    }))
}

/// Turns `author_id` into `Author id`.
pub(crate) fn humanize(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_see_new_fields_unless_they_say_otherwise() {
        let field = FieldDef::new("internal_notes", FieldType::Text);
        assert!(!field.human_only && !field.is_agent_hidden());
        assert!(field.clone().human_only().is_agent_hidden());
        assert!(field.clone().redact_in_audit().is_agent_hidden());
        assert!(FieldDef::new("secret", FieldType::Password).is_agent_hidden());
        assert_eq!(field.label, "Internal notes");
    }

    #[test]
    fn civil_grammar() {
        for good in ["09:30", "09:30:15", "09:30:15.123456"] {
            assert!(is_civil_time(good), "{good}");
        }
        for bad in ["9:30", "09:30Z", "09:30:15+02:00", "09:30:15.", "25:00"] {
            assert!(!is_civil_time(bad), "{bad}");
        }
        assert!(is_civil_datetime("2026-12-02T09:30:15.5"));
        for bad in [
            "2026-12-02T09:30Z",
            "2026-12-02T09:30:00+02:00",
            "2026-12-02T09:30[Europe/Paris]",
            "2026-12-02 09:30",
        ] {
            assert!(!is_civil_datetime(bad), "{bad}");
        }
    }

    #[test]
    fn x_admin_omits_default_false_and_null_keys() {
        let mut plain = FieldDef::new("notes", FieldType::String);
        plain.show_in_list = false;
        let schema = plain.json_schema();
        let admin = schema["x-admin"].as_object().expect("x-admin object");
        assert_eq!(admin.get("kind").and_then(Value::as_str), Some("string"));
        for omitted in [
            "read_only",
            "sortable",
            "filterable",
            "searchable",
            "show_in_list",
            "raw_json",
            "relation",
            "placeholder",
            "display",
            "panel",
            "hide_on_detail",
            "hide_on_create",
            "hide_on_update",
            "list_optional",
            "editable_on_index",
            "computed",
            "tab",
            "span",
        ] {
            assert!(
                !admin.contains_key(omitted),
                "default key `{omitted}` should be omitted: {schema}"
            );
        }

        let mut active = FieldDef::new("title", FieldType::String);
        active.sortable = true;
        active.searchable = true;
        active.show_in_list = true;
        active.placeholder = Some("Enter title".into());
        let active_schema = active.json_schema();
        let active_admin = active_schema["x-admin"].as_object().expect("x-admin object");
        assert_eq!(active_admin.get("sortable"), Some(&Value::Bool(true)));
        assert_eq!(active_admin.get("searchable"), Some(&Value::Bool(true)));
        assert_eq!(active_admin.get("show_in_list"), Some(&Value::Bool(true)));
        assert_eq!(
            active_admin.get("placeholder"),
            Some(&Value::String("Enter title".into()))
        );
    }
}
