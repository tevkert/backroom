use super::{ActionEntry, Dynamic};
use crate::{
    AccessMode, Range,
    data::Shape,
    fields::layout::{FormPanel, FormTab},
    layout::{Flow, Span},
    link::LinkPlacement,
    schema::{CellHints, Display, ManyMode, RelationDef as RelationTarget, SearchMode},
    wire::records::SectionAbilities,
};
use serde::{Serialize, ser::SerializeMap};
use serde_json::{Map, Value};
/// An open JSON Schema document: the manifest publishes input and write schemas as they are built.
pub type JsonSchemaDoc = Map<String, Value>;

// --- The panel and the actor ----------------------------------------------------------------------

/// The personal-token rules a person mints under (`backroom::security::tokens::PersonalTokens`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PersonalTokens {
    /// The roles a token may carry.
    pub roles: Vec<String>,
    /// The highest access mode a token may have.
    pub max_mode: AccessMode,
    /// The longest lifetime, in seconds.
    pub max_ttl_seconds: u64,
    /// The most live tokens per person.
    pub max_per_user: u64,
}

/// The panel a cross-panel view started on.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImpersonationSource {
    /// Its id.
    pub panel: String,
    /// Its brand.
    pub name: String,
    /// Its web path.
    pub url: String,
}

// --- Resources ------------------------------------------------------------------------------------

/// The kind of a related list.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RelatedKind {
    /// The child rows pointing at the record.
    HasMany,
    /// The latest child rows, in a panel.
    Latest,
    /// A polymorphic list.
    Morph,
    /// A tab-mode many relation.
    Many,
    /// The rows reached through an intermediate resource, read-only.
    Through,
}

/// The whole row.
#[cfg(feature = "wire-contract")]
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WholeRow {
    /// Every column.
    Full,
}

/// How a list counts its rows (`backroom::resource::Totals::manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct TotalsManifest {
    /// Exact, capped, or off.
    pub mode: TotalsMode,
    /// The cap of `up_to`.
    pub cap: Option<u64>,
}

/// How a list counts its rows.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TotalsMode {
    /// Always exact.
    Exact,
    /// Exact up to the cap.
    UpTo,
    /// No totals.
    Off,
}

/// A resource's tabs and panels, projected for the actor (`backroom::fields::layout::project`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct FormLayout {
    /// The tabs that hold a field.
    pub tabs: Vec<FormTab>,
    /// The panels and groups that hold a field.
    pub panels: Vec<FormPanel>,
    /// Whether an aside, a 3–4 column panel or a row of two or more stacks remains.
    pub wide: bool,
}

/// A record widget (`backroom::record_widget::manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RecordWidgetEntry {
    /// The widget's id.
    pub id: String,
    /// Its title.
    pub title: String,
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
    pub range: Option<Range>,
    /// The extension element that renders it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub element: Option<String>,
}

/// A record link (`backroom::link::record_links_manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RecordLinkEntry {
    /// The link's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// Where it shows.
    pub placement: Vec<LinkPlacement>,
    /// Whether it is the record's primary link.
    pub primary: bool,
}

/// A list widget (`backroom::list_widget::manifest`): a board widget that may follow the list.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ListWidgetEntry {
    /// The widget's id.
    pub id: String,
    /// Always `widget`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "widget")))]
    pub kind: &'static str,
    /// Its title.
    pub title: String,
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
    pub range: Option<Range>,
    /// The board filters it reads.
    pub filters: Vec<String>,
    /// How long the board caches it, in seconds.
    pub cache_secs: Option<u64>,
    /// A stats card's capacity.
    pub stats: Option<u8>,
    /// Whether it reads the list's filters, view, search and trash mode.
    pub sync: bool,
    /// The extension element that renders it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub element: Option<String>,
}

// --- Fields ---------------------------------------------------------------------------------------

/// A field as a JSON Schema document. Its JSON Schema keywords are open; its `x-admin` hints are
/// typed.
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct FieldSchema {
    /// The field's label.
    pub title: String,
    /// What the SPA needs to show and edit the field.
    #[cfg_attr(feature = "wire-contract", schemars(rename = "x-admin"))]
    pub admin: AdminHints,
    /// The JSON Schema keywords.
    #[cfg_attr(feature = "wire-contract", schemars(flatten))]
    pub schema: JsonSchemaDoc,
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) title_at: usize,
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    pub(crate) admin_at: usize,
}

// A projection may overwrite an existing flag, or remove it and set it later. Reproduce
// the map's swap removal without storing a second, untyped copy of any hint.
macro_rules! hints {
    (required { $( $(#[$doc:meta])* $key:ident: $ty:ty, )* }
     optional { $( $(#[$opt_doc:meta])* $opt:ident: $opt_ty:ty => $wire:tt, )* }) => {
        /// A field's rendering and write hints, in publication order.
        #[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
        pub struct AdminHints {
            $( $(#[$doc])* pub $key: $ty, )*
            $( $(#[$opt_doc])*
               #[cfg_attr(feature="wire-contract", schemars(with = $wire, skip_serializing_if = "Option::is_none"))]
               pub $opt: Option<$opt_ty>, )*
            #[cfg_attr(feature="wire-contract", schemars(skip))]
            order: Vec<&'static str>,
        }
        impl AdminHints {
            pub(crate) fn new(kind: FieldKind) -> Self {
                Self { kind, name: String::new(), required:false, writable:false, writable_on_create:false,
                    writable_on_update:false, $($opt: None,)* order:vec!["kind"] }
            }
            $(pub(crate) fn $opt(&mut self, value: Option<$opt_ty>) {
                let key = stringify!($opt);
                if value.is_some() && self.$opt.is_none() { self.order.push(key); }
                if value.is_none() && self.$opt.is_some() {
                    let i = self.order.iter().position(|k| *k == key).unwrap();
                    self.order.swap_remove(i);
                }
                self.$opt = value;
            })*
            pub(crate) fn project(&mut self, name: &str) {
                self.name = name.to_owned();
                self.order.push("name");
            }
            pub(crate) fn publish_flags(&mut self) {self.order.extend(["required", "writable"]);}
            pub(crate) fn publish_write(&mut self, op: crate::schema::WriteOp, can: bool, schema: Option<JsonSchemaDoc>) {
                match op {
                    crate::schema::WriteOp::Create => { self.order.push("writable_on_create"); self.writable_on_create=can; self.create_schema(schema); }
                    crate::schema::WriteOp::Update => { self.order.push("writable_on_update"); self.writable_on_update=can; self.update_schema(schema); }
                }
            }
        }
        impl Serialize for AdminHints {
            fn serialize<S:serde::Serializer>(&self, serializer:S) -> Result<S::Ok,S::Error> {
                let mut map=serializer.serialize_map(Some(self.order.len()))?;
                for &key in &self.order {
                    match key {
                       $(stringify!($key) => map.serialize_entry(key,&self.$key)?,)*
                       $(stringify!($opt) => map.serialize_entry(key,&self.$opt)?,)*
                       _ => unreachable!(),
                    }
                }
                map.end()
            }
        }
    };
}
hints! { required {
    /// The field's name.
    name: String,
    /// Its kind.
    kind: FieldKind,
    /// Whether a value is required.
    required: bool,
    /// Whether the actor may write it.
    writable: bool,
    /// Whether the actor may write it on create.
    writable_on_create: bool,
    /// Whether the actor may write it on update.
    writable_on_update: bool,
    } optional {
    /// Never written.
    read_only: bool => "bool",
    /// The list sorts by it.
    sortable: bool => "bool",
    /// The list filters by it.
    filterable: bool => "bool",
    /// Search covers it.
    searchable: bool => "bool",
    /// How search matches it, when it is searchable.
    search_mode: SearchMode => "SearchMode",
    /// A list column by default.
    show_in_list: bool => "bool",
    /// In the Columns menu, off by default.
    list_optional: bool => "bool",
    /// The list edits it in place.
    editable_on_index: bool => "bool",
    /// Computed by the app.
    computed: bool => "bool",
    /// Raw JSON.
    raw_json: bool => "bool",
    /// A belongs-to field's target.
    relation: RelationTarget => "RelationTarget",
    /// The input's placeholder.
    placeholder: String => "String",
    /// How the value is presented.
    display: Display => "Display",
    /// The list's footer under this column.
    summary: crate::SummaryOp => "crate::SummaryOp",
    /// Presentation hints that combine with any display.
    hints: CellHints => "CellHints",
    /// The panel that holds it.
    panel: String => "String",
    /// The tab that holds it.
    tab: String => "String",
    /// The columns it spans in its panel.
    span: Span => "Span",
    /// Hidden on the record page.
    hide_on_detail: bool => "bool",
    /// Hidden on the create form.
    hide_on_create: bool => "bool",
    /// Hidden on the edit form.
    hide_on_update: bool => "bool",
    /// Written, never read back.
    write_only: bool => "bool",
    /// The field may carry a link.
    link: bool => "bool",
    /// The author's help text.
    help: String => "String",
    /// A provider offers its values.
    options: Dynamic => "Dynamic",
    /// A presence toggle over a timestamp.
    toggle: bool => "bool",
    /// The extension element that renders its control and value.
    element: String => "String",
    /// The extension element that renders its value, read-only, wherever a value shows.
    display_element: crate::DisplayElement => "crate::DisplayElement",
    /// Shown only while this holds on the form.
    visible_when: Condition => "Condition",
    /// A dependent select rendered as its raw value on a record section.
    dependent_options: bool => "bool",
    /// Cleared when hidden (beside `visible_when`).
    clear_when_hidden: bool => "bool",
    /// Required while shown (beside `visible_when`).
    required_when_visible: bool => "bool",
    /// Read-only while this holds.
    readonly_when: Condition => "Condition",
    /// Required while this holds.
    required_when: Condition => "Condition",
    /// A value the server fills in.
    server_value: ServerValueCode => "ServerValueCode",
    /// The field a generated slug comes from.
    slug_from: String => "String",
    /// Whether the generated slug is ASCII.
    slug_ascii: bool => "bool",
    /// The rules the SPA checks or names.
    rules: Vec<AdminRule> => "Vec<AdminRule>",
    /// A decimal's lower bound, exactly as declared.
    minimum: String => "String",
    /// A decimal's upper bound, exactly as declared.
    maximum: String => "String",
    /// An integer controller's signed range.
    int_range: IntRange => "IntRange",
    /// A file field's hints.
    file: FileHints => "FileHints",
    /// The schema of a create, when it differs from the read schema.
    create_schema: JsonSchemaDoc => "JsonSchemaDoc",
    /// The schema of an update, when it differs from the read schema.
    update_schema: JsonSchemaDoc => "JsonSchemaDoc",
    /// On belongs-to and many fields.
    relation_kind: RelationKind => "RelationKind",
    /// A many field's mode, cap and pivot columns.
    many: ManyHints => "ManyHints",
    /// An inline field's child rows and what the actor may do with them.
    inline: InlineHints => "InlineHints",
    /// A field read through belongs-to hops.
    via: ViaHints => "ViaHints",
    /// A count or sum over related rows.
    aggregate: AggregateHints => "AggregateHints",
    /// A belongs-to field whose picker lists its write set.
    picker: PickerHints => "PickerHints",
    /// The actor may create the target beside the picker.
    create_inline: bool => "bool",
    /// The `purpose` values the field's options take, `display` first.
    option_purposes: Vec<OptionPurpose> => "Vec<OptionPurpose>",
    /// The operators a filter on the field takes, on a field the actor may filter by.
    filter_operators: Vec<FilterOperator> => "Vec<FilterOperator>",
} }

/// A `purpose` of a relation's options.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OptionPurpose {
    /// Labels for display.
    Display,
    /// The values a create may set.
    Create,
    /// The values an update may set.
    Set,
    /// The records a many field may attach.
    Attach,
}

/// A column filter's operator.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FilterOperator {
    /// Equal.
    Eq,
    /// Not equal.
    Ne,
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Less than.
    Lt,
    /// Less than or equal.
    Lte,
    /// One of a list.
    In,
    /// Contains the text.
    Contains,
    /// Is or isn't null.
    Null,
    /// A many field links any of these keys.
    Has,
    /// A many field links none of these keys.
    HasNone,
    /// A relative period on the panel's clock.
    Within,
}

/// A field's kind (`backroom::schema::FieldType`'s tag).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// A short text.
    String,
    /// A long text.
    Text,
    /// An integer.
    Integer,
    /// A float.
    Float,
    /// A boolean.
    Bool,
    /// One of a set of strings.
    Enum,
    /// A point in time.
    Timestamp,
    /// A calendar date.
    Date,
    /// A UUID.
    Uuid,
    /// An exact decimal.
    Decimal,
    /// A time of day.
    Time,
    /// A date and a time without a zone.
    DateTime,
    /// A password.
    Password,
    /// Raw JSON.
    RawJson,
    /// A belongs-to relation.
    Relation,
    /// A many relation.
    Many,
    /// A list of unique strings or integers.
    Tags,
    /// A list of unique values of a string enum.
    MultiSelect,
    /// A map of text keys to values.
    KeyValue,
    /// An object with declared properties.
    Struct,
    /// A list of objects with declared properties.
    Repeater,
    /// A file or image.
    File,
    /// A parent's own child rows, edited in its form.
    InlineRelated,
}

/// An inline field's rows as the actor may edit them (`x-admin.inline`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct InlineHints {
    /// The child resource's slug.
    pub resource: String,
    /// The child's key field.
    pub key: String,
    /// The most rows the set holds.
    pub max_items: u32,
    /// Whether the actor may add rows.
    pub can_create: bool,
    /// Whether the actor may change stored rows.
    pub can_update: bool,
    /// Whether the actor may remove stored rows.
    pub can_delete: bool,
    /// Whether the actor may move rows.
    pub reorderable: bool,
    /// The child's column that holds the parent's key, for an actor who may filter the child's
    /// list by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub foreign_key: Option<String>,
    /// The child column the rows are ordered by, for an actor who reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub order_by: Option<String>,
}

/// A row predicate the SPA evaluates on a form (`backroom::security::FilterExpr`'s wire form,
/// without the server-only nodes).
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Condition {
    /// `col = val`.
    Eq {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// `col <> val`.
    Ne {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// `col IN (vals)`.
    In {
        /// The column.
        col: String,
        /// The values.
        vals: Vec<Scalar>,
    },
    /// `col > val`.
    Gt {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// `col >= val`.
    Gte {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// `col < val`.
    Lt {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// `col <= val`.
    Lte {
        /// The column.
        col: String,
        /// The value.
        val: Scalar,
    },
    /// A case-insensitive substring.
    Contains {
        /// The column.
        col: String,
        /// The substring.
        val: String,
    },
    /// `col IS NULL` or `col IS NOT NULL`.
    IsNull {
        /// The column.
        col: String,
        /// `true` for `IS NULL`.
        is_null: bool,
    },
    /// Every operand holds.
    And {
        /// The operands.
        items: Vec<Condition>,
    },
    /// Any operand holds.
    Or {
        /// The operands.
        items: Vec<Condition>,
    },
}

/// A scalar bound in a [`Condition`] (`backroom::security::FilterValue`).
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum Scalar {
    /// `null`.
    Null(()),
    /// A boolean.
    Bool(bool),
    /// A number.
    Number(#[cfg_attr(feature = "wire-contract", schemars(with = "f64"))] serde_json::Number),
    /// A string.
    Text(String),
}

/// A value the server fills in (`backroom::schema::ServerValue::name`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", schemars(rename = "ServerValue"))]
pub enum ServerValueCode {
    /// The app's default.
    DefaultWith,
    /// A slug generated from another field.
    SlugFrom,
    /// Set when the record is created.
    SetOnCreate,
    /// Set on every save.
    SetOnSave,
    /// The actor's key, which a writer may override.
    DefaultActorKey,
    /// The actor's key, stamped on create.
    StampActorOnCreate,
    /// The actor's key, stamped on every save.
    StampActorOnSave,
}

/// A rule the SPA checks or names (`backroom::schema::rules`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(tag = "rule", rename_all = "snake_case")]
pub enum AdminRule {
    /// No other record holds the value.
    Unique,
    /// No other record holds the value with the same `columns`.
    UniqueWithin {
        /// The columns it is unique within.
        columns: Vec<String>,
    },
    /// An absolute URL with one of `schemes`.
    Url {
        /// The schemes it accepts.
        schemes: Vec<String>,
    },
    /// A regular expression.
    Pattern {
        /// The expression.
        source: String,
        /// What every surface shows when the value doesn't match.
        message: String,
        /// Whether a browser's regular expressions read it the same way.
        portable: bool,
    },
}

/// An integer controller's signed range.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IntRange {
    /// The lowest value.
    pub min: i64,
    /// The highest value.
    pub max: i64,
}

/// A file field's hints (`backroom::files::FileDef::admin_json`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct FileHints {
    /// It is an image.
    pub image: bool,
    /// The MIME types it accepts.
    pub accept: Vec<String>,
    /// The extensions it accepts.
    pub extensions: Vec<String>,
    /// The largest file, in bytes.
    pub max_size: u64,
    /// It is served publicly.
    pub public: bool,
}

/// Which relation a field is.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    /// A belongs-to field.
    BelongsTo,
    /// A many field.
    Many,
}

/// A many field's hints.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ManyHints {
    /// Where it is edited.
    pub mode: ManyMode,
    /// The most keys a reply carries.
    pub max_items: u64,
    /// The related resource.
    pub target: String,
    /// The pivot columns.
    pub pivot: Vec<PivotColumn>,
    /// Whether an agent's or a service's detach waits for approval.
    pub detach_needs_approval_for_bots: bool,
    /// A tab's chosen columns, when it has some.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub columns: Option<Vec<String>>,
}

/// A pivot column of a many relation.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PivotColumn {
    /// The column's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// Its value's schema.
    pub schema: JsonSchemaDoc,
}

/// A field read through belongs-to hops.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ViaHints {
    /// The first hop's resource.
    pub resource: String,
    /// The first hop's foreign key.
    pub field: String,
    /// How many hops it takes.
    pub hops: u64,
}

/// A count or sum over related rows.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct AggregateHints {
    /// The aggregate.
    pub op: RelationAggregateOp,
    /// The resource it reads.
    pub resource: String,
}

/// A relation aggregate.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", schemars(rename = "AggregateOp"))]
pub enum RelationAggregateOp {
    /// How many related rows.
    Count,
    /// The sum of a related column.
    Sum,
}

/// A belongs-to field whose picker lists its write set.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PickerHints {
    /// Always `write`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "write")))]
    pub purpose: &'static str,
    /// The form's controller columns.
    pub with: Vec<String>,
}

// --- Actions --------------------------------------------------------------------------------------

/// The manifest's `dashboard` (`backroom::widget::dashboard_manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct DashboardManifest {
    /// The grid's columns.
    pub columns: u8,
    /// How later items fill the grid.
    pub flow: Flow,
    /// The default refresh interval in seconds.
    pub poll: Option<u64>,
    /// The board's filters the actor may use.
    pub filters: Vec<BoardFilterEntry>,
    /// The items the actor may see, in layout order.
    pub items: Vec<BoardItem>,
    /// Live resource lists below the grid, in declaration order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_lists: Vec<ResourceListEntry>,
    /// The panel's own title for the dashboard (absent: the locale's "Dashboard").
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub title: Option<String>,
}

/// A board filter (`backroom::board_filter::BoardFilter::manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardFilterEntry {
    /// The filter's name.
    pub name: String,
    /// Its label.
    pub label: String,
    /// A date range or a select.
    pub kind: BoardFilterKind,
    /// Whether a select takes several values.
    pub multiple: bool,
    /// Its options: listed, or fetched per viewer.
    pub options: BoardFilterOptions,
    /// Its default: a range, one value or several, or `null`.
    pub default: Option<BoardFilterDefault>,
    /// A dates filter's ranges, in the panel's order (any `Nd` and `YYYY-MM-DD..YYYY-MM-DD` work
    /// too).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<Range>"))]
    pub presets: Option<Vec<Range>>,
}

/// What a board filter picks.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BoardFilterKind {
    /// A date range.
    Dates,
    /// Values from a list.
    Select,
}

/// A board filter's options.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum BoardFilterOptions {
    /// The options.
    Listed(Vec<BoardFilterOption>),
    /// Fetched per viewer.
    Fetched(Dynamic),
}

/// A board filter's option.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardFilterOption {
    /// The value.
    pub value: String,
    /// Its label.
    pub label: String,
}

/// A board filter's default.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum BoardFilterDefault {
    /// A range, or a single select's value.
    One(String),
    /// A multiple select's values.
    Several(Vec<String>),
}

/// One item of a board (`backroom::widget::board_items`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum BoardItem {
    /// A governance tile.
    Governance(BoardGovernance),
    /// A widget.
    Widget(BoardWidget),
    /// A resource's metric.
    Metric(BoardMetric),
}

/// A governance tile on a board.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardGovernance {
    /// `governance:<tile>`.
    pub id: String,
    /// Always `governance`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "governance")))]
    pub kind: &'static str,
    /// The tile's key.
    pub tile: GovernanceTile,
    /// Its title.
    pub title: String,
    /// The columns it spans.
    pub span: u8,
    /// The rows it spans.
    pub rows: u8,
    /// Its refresh interval in seconds.
    pub poll: Option<u64>,
}

/// A governance tile's key (`backroom::governance::Tile`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GovernanceTile {
    /// Requests the actor could decide.
    Waiting,
    /// What agents did in the last 24 hours.
    AgentActions,
    /// What was refused in the last 24 hours.
    Refused,
    /// Active tokens.
    ActiveTokens,
}

/// A widget on a board.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardWidget {
    /// The widget's id.
    pub id: String,
    /// Always `widget`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "widget")))]
    pub kind: &'static str,
    /// Its title.
    pub title: String,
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
    pub range: Option<Range>,
    /// The board filters it reads.
    pub filters: Vec<String>,
    /// How long the board caches it, in seconds.
    pub cache_secs: Option<u64>,
    /// A stats card's capacity.
    pub stats: Option<u8>,
    /// The extension element that renders it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub element: Option<String>,
}

/// A resource's metric on a board.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardMetric {
    /// `metric:<slug>:<name>`.
    pub id: String,
    /// Always `metric`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "metric")))]
    pub kind: &'static str,
    /// The resource's slug.
    pub resource: String,
    /// The metric's name.
    pub metric: String,
    /// Its title.
    pub title: String,
    /// Its card's shape.
    pub shape: Shape,
    /// The columns it spans.
    pub span: Span,
    /// The rows it spans.
    pub rows: u8,
    /// Its refresh interval in seconds.
    pub poll: Option<u64>,
    /// The ranges it offers (none when the board's dates bind it).
    pub ranges: Vec<Range>,
    /// The default range (`null` when the board's dates bind it).
    pub range: Option<Range>,
    /// The board filters it reads.
    pub filters: Vec<String>,
    /// How long the board caches it, in seconds.
    pub cache_secs: Option<u64>,
    /// Always `null`.
    pub stats: (),
}

/// A navigation link (`backroom::link::NavLink::for_viewer`, plus its key).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct NavItem {
    /// Its label.
    pub label: String,
    /// Its group.
    pub group: Option<String>,
    /// Its icon.
    pub icon: Option<String>,
    /// An absolute path or URL.
    pub href: String,
    /// Whether it leaves the app.
    pub external: bool,
    /// The panel-relative SPA route.
    pub spa: Option<String>,
    /// Whether it opens in a new tab.
    pub new_tab: bool,
    /// Its weight inside its navigation group (absent: `0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "i32"))]
    pub nav_order: Option<i32>,
    /// Its declaration index, the same for every viewer.
    pub key: String,
}

// --- Pages ----------------------------------------------------------------------------------------

/// A page the actor may see (`backroom::pages::manifest`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PageManifest {
    /// The page's id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Its navigation group.
    pub group: Option<String>,
    /// Its icon.
    pub icon: Option<String>,
    /// Whether it is in the navigation.
    pub nav: bool,
    /// The grid's columns.
    pub columns: u8,
    /// Its boards' filters the actor may use.
    pub filters: Vec<BoardFilterEntry>,
    /// Its header actions.
    pub actions: Vec<HeaderAction>,
    /// The sections outside tabs.
    pub sections: Vec<PageSection>,
    /// Its weight inside its navigation group (absent: `0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "i32"))]
    pub nav_order: Option<i32>,
    /// Whether it has a navigation badge (present only when it has).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "bool"))]
    pub badge: Option<bool>,
    /// The extension element that renders its body.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub element: Option<String>,
    /// The tabs with a visible section, absent when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<PageTabEntry>"))]
    pub tabs: Option<Vec<PageTabEntry>>,
}

/// A page's tab.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "PageTab"))]
pub struct PageTabEntry {
    /// The tab's id.
    pub id: String,
    /// Its label.
    pub label: String,
    /// Its sections.
    pub sections: Vec<PageSection>,
}

/// A page section.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum PageSection {
    /// A board.
    Board(BoardSection),
    /// A group of action buttons.
    Actions(ActionsSection),
    /// A record's fields.
    Record(RecordSection),
}

/// A board section.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BoardSection {
    /// Always `board`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "board")))]
    pub kind: &'static str,
    /// The grid's columns.
    pub columns: u8,
    /// How later items fill the grid.
    pub flow: Flow,
    /// The default refresh interval in seconds.
    pub poll: Option<u64>,
    /// The items the actor may see.
    pub items: Vec<BoardItem>,
    /// Live resource lists below the grid, in declaration order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_lists: Vec<ResourceListEntry>,
}

/// A group of action buttons.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ActionsSection {
    /// Always `actions`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "actions")))]
    pub kind: &'static str,
    /// The group's id.
    pub id: String,
    /// Its heading.
    pub label: Option<String>,
    /// Whether the buttons sit inline.
    pub inline: bool,
    /// The actions the actor may run.
    pub actions: Vec<HeaderAction>,
}

/// A record section.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RecordSection {
    /// Always `record`.
    #[cfg_attr(feature="wire-contract",schemars(extend("const" = "record")))]
    pub kind: &'static str,
    /// The section's id.
    pub section: String,
    /// Its title.
    pub title: String,
    /// The resource's slug.
    pub resource: String,
    /// The record's readable fields, without the key.
    pub fields: Vec<FieldSchema>,
    /// The tabs and panels that hold one of them.
    pub layout: FormLayout,
    /// The schema of an update, or `null` when the actor may not update.
    pub update_schema: Option<JsonSchemaDoc>,
    /// What the actor may do through it.
    pub abilities: SectionAbilities,
}

/// A page's header action, with the action's manifest entry and its resource's labels.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct HeaderAction {
    /// The resource's slug.
    pub resource: String,
    /// The action's name.
    pub action: String,
    /// The action's manifest entry.
    pub schema: ActionEntry,
    /// The resource's singular label.
    pub resource_label: String,
    /// The resource's plural label.
    pub resource_plural_label: String,
}

/// The first occurrence of each navigation group fixes its position.
#[derive(Default)]
pub struct GroupKeys(Vec<(String, String)>);

impl GroupKeys {
    pub(crate) fn insert(&mut self, group: &str) {
        if !group.is_empty() && !self.0.iter().any(|(name, _)| name == group) {
            self.0.push((group.to_owned(), crate::navigation::group_key(group)));
        }
    }
}

impl Serialize for GroupKeys {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, key)| (name, key)))
    }
}

impl RelatedKind {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::HasMany => "has_many",
            Self::Latest => "latest",
            Self::Morph => "morph",
            Self::Many => "many",
            Self::Through => "through",
        }
    }
}

impl BoardItem {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Governance(item) => &item.id,
            Self::Widget(item) => &item.id,
            Self::Metric(item) => &item.id,
        }
    }
}

impl Serialize for FieldSchema {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Keywords may appear after the title, or even after the hints when a
        // condition adds the first description. Keep both insertion points.
        let mut map = serializer.serialize_map(Some(self.schema.len() + 2))?;
        let mut keywords = self.schema.iter();
        for i in 0..self.schema.len() + 2 {
            if i == self.title_at {
                map.serialize_entry("title", &self.title)?;
            } else if i == self.admin_at {
                map.serialize_entry("x-admin", &self.admin)?;
            } else {
                let (key, value) = keywords.next().unwrap();
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

impl FieldSchema {
    pub(crate) fn new(mut schema: JsonSchemaDoc, title_at: usize, title: String, admin: AdminHints) -> Self {
        schema.shift_remove("title");
        schema.shift_remove("x-admin");
        let admin_at = schema.len() + 1;
        Self {
            title_at,
            admin_at,
            title,
            admin,
            schema,
        }
    }
    pub(crate) fn inline_body(&mut self, mut body: JsonSchemaDoc) {
        self.title_at = body.len();
        if let Some(description) = self.schema.remove("description") {
            body.insert("description".into(), description);
        }
        self.admin_at = body.len() + 1;
        self.schema = body;
    }
}

impl From<&crate::security::FilterValue> for Scalar {
    fn from(value: &crate::security::FilterValue) -> Self {
        use crate::security::FilterValue as V;
        match value {
            V::Null => Self::Null(()),
            V::Bool(v) => Self::Bool(*v),
            V::Int(n) => Self::Number((*n).into()),
            V::Float(n) => serde_json::Number::from_f64(*n).map_or(Self::Null(()), Self::Number),
            V::Str(s) => Self::Text(s.clone()),
            V::Uuid(id) => Self::Text(id.to_string()),
            V::Relative(_) => unreachable!("form conditions contain only literal operands"),
        }
    }
}

impl From<&crate::security::FilterExpr> for Condition {
    fn from(value: &crate::security::FilterExpr) -> Self {
        use crate::security::FilterExpr as E;
        match value {
            E::Eq { col, val } => Self::Eq {
                col: col.clone(),
                val: val.into(),
            },
            E::Ne { col, val } => Self::Ne {
                col: col.clone(),
                val: val.into(),
            },
            E::Lt { col, val } => Self::Lt {
                col: col.clone(),
                val: val.into(),
            },
            E::Lte { col, val } => Self::Lte {
                col: col.clone(),
                val: val.into(),
            },
            E::Gt { col, val } => Self::Gt {
                col: col.clone(),
                val: val.into(),
            },
            E::Gte { col, val } => Self::Gte {
                col: col.clone(),
                val: val.into(),
            },

            E::In { col, vals } => Self::In {
                col: col.clone(),
                vals: vals.iter().map(Into::into).collect(),
            },
            E::Contains { col, val } => Self::Contains {
                col: col.clone(),
                val: val.clone(),
            },
            E::IsNull { col, is_null } => Self::IsNull {
                col: col.clone(),
                is_null: *is_null,
            },
            E::And(items) => Self::And {
                items: items.iter().map(Into::into).collect(),
            },
            E::Or(items) => Self::Or {
                items: items.iter().map(Into::into).collect(),
            },
            E::Sql(_) | E::Related { .. } | E::Columns { .. } => unreachable!("server-only condition on form"),
        }
    }
}

impl From<&crate::schema::FieldType> for FieldKind {
    fn from(field: &crate::schema::FieldType) -> Self {
        use crate::schema::FieldType as F;
        match field {
            F::String => Self::String,
            F::Text => Self::Text,
            F::Integer => Self::Integer,
            F::Float => Self::Float,
            F::Bool => Self::Bool,
            F::Enum(..) => Self::Enum,
            F::Timestamp => Self::Timestamp,
            F::Date => Self::Date,
            F::Uuid => Self::Uuid,
            F::Decimal => Self::Decimal,
            F::Time => Self::Time,
            F::DateTime => Self::DateTime,
            F::Password => Self::Password,
            F::RawJson => Self::RawJson,
            F::Relation(..) => Self::Relation,
            F::Many(..) => Self::Many,
            F::Tags(..) => Self::Tags,
            F::MultiSelect(..) => Self::MultiSelect,
            F::KeyValue(..) => Self::KeyValue,
            F::Struct(..) => Self::Struct,
            F::Repeater(..) => Self::Repeater,
            F::File(..) => Self::File,
            F::Inline(..) => Self::InlineRelated,
        }
    }
}
impl OptionPurpose {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "display" => Self::Display,
            "create" => Self::Create,
            "set" => Self::Set,
            "attach" => Self::Attach,
            _ => unreachable!("unknown OptionPurpose {name}"),
        }
    }
}
impl FilterOperator {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "eq" => Self::Eq,
            "ne" => Self::Ne,
            "gt" => Self::Gt,
            "gte" => Self::Gte,
            "lt" => Self::Lt,
            "lte" => Self::Lte,
            "in" => Self::In,
            "contains" => Self::Contains,
            "null" => Self::Null,
            "has" => Self::Has,
            "has_none" => Self::HasNone,
            "within" => Self::Within,
            _ => unreachable!("unknown FilterOperator {name}"),
        }
    }
}
impl ServerValueCode {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "default_with" => Self::DefaultWith,
            "slug_from" => Self::SlugFrom,
            "set_on_create" => Self::SetOnCreate,
            "set_on_save" => Self::SetOnSave,
            "default_actor_key" => Self::DefaultActorKey,
            "stamp_actor_on_create" => Self::StampActorOnCreate,
            "stamp_actor_on_save" => Self::StampActorOnSave,
            _ => unreachable!("unknown ServerValueCode {name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_manifest_bytes() {
        let groups = crate::navigation::manifest_keys(["Zulu", "", "Alpha", "Zulu"]);
        assert_eq!(json_text(groups), r#"{"Zulu":"zulu","Alpha":"alpha"}"#);
        assert_eq!(
            json_text(crate::Totals::Exact.entry()),
            r#"{"mode":"exact","cap":null}"#
        );
        let dash = DashboardManifest {
            resource_lists: vec![],
            columns: 4,
            flow: Flow::Dense,
            poll: None,
            filters: vec![],
            items: vec![],
            title: Some("Overview".into()),
        };
        assert_eq!(
            json_text(dash),
            r#"{"columns":4,"flow":"dense","poll":null,"filters":[],"items":[],"title":"Overview"}"#
        );
        let mut hints = AdminHints::new(FieldKind::String);
        hints.tab(Some("first".into()));
        hints.searchable(Some(true));
        hints.sortable(Some(true));
        hints.tab(None);
        hints.tab(Some("last".into()));
        let mut schema = JsonSchemaDoc::new();
        schema.insert("type".into(), json!("string"));
        schema.insert("x-vendor".into(), json!([null,{"n":1.0}]));
        let mut field = FieldSchema::new(schema, 1, "Name".into(), hints);
        assert_eq!(
            json_text(&field),
            r#"{"type":"string","title":"Name","x-vendor":[null,{"n":1.0}],"x-admin":{"kind":"string","sortable":true,"searchable":true,"tab":"last"}}"#
        );
        field.inline_body(
            json!({"properties":{"child":{"type":"integer"}}})
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(
            json_text(field),
            r#"{"properties":{"child":{"type":"integer"}},"title":"Name","x-admin":{"kind":"string","sortable":true,"searchable":true,"tab":"last"}}"#
        );
        use crate::security::FilterValue as V;
        let mut values = [
            V::Int(i64::MIN),
            V::Int(9007199254740993),
            V::Int(1),
            V::Float(1.0),
            V::Float(f64::INFINITY),
        ]
        .iter()
        .map(Scalar::from)
        .collect::<Vec<_>>();
        values.push(Scalar::Number(u64::MAX.into()));
        assert_eq!(
            json_text(values),
            "[-9223372036854775808,9007199254740993,1,1.0,null,18446744073709551615]"
        );
    }

    #[test]
    fn pre_boot_schema_helpers_accept_unvalidated_conditions() {
        use crate::schema::{FieldDef, FieldType};
        use crate::security::{ColumnOp, FilterExpr};
        let mut field = FieldDef::new("total", FieldType::Integer);
        field.visible_when = Some(FilterExpr::Columns {
            left: "paid".into(),
            op: ColumnOp::Lt,
            right: "due".into(),
        });
        let hints = &field.json_schema()["x-admin"];
        assert_eq!(hints["visible_when"]["op"], "columns");
        assert_eq!(hints["required_when_visible"], false);
    }

    fn json_text(value: impl Serialize) -> String {
        serde_json::to_string(&value).unwrap()
    }
}

/// A live, independently paged resource list on a board.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ResourceListEntry {
    /// Local to this board.
    pub id: String,
    /// Card heading.
    pub label: String,
    /// Resource slug.
    pub resource: String,
    /// Encoded view, sort and field conditions, without a leading question mark.
    pub query: String,
    /// Rows per page.
    pub per_page: u64,
    /// Whether this actor can search the list.
    pub search: bool,
    /// Declared or preset columns readable by the actor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
}
