//! Resources over `#[model]`s without hand-written field lists: `#[derive(Admin)]` (layer 0) and
//! resource files (`#[backroom::resource] impl ModelResource for Article`, layers 1–2).
//!
//! The derive only gathers compile-time facts (field types, `Option`, doc comments, relations) and
//! emits a typed write function; everything else is inferred here at runtime from `Model::META`.

mod computed;
mod config;
mod forms;
// The file methods of `FieldPatch`.
mod files;
pub(crate) mod infer;
mod kind;
mod resource;
mod writes;

pub use self::computed::{ComputedPatch, ComputedReads, ComputedValue};
pub use self::config::{IntoListColumns, IntoQuickFilters};
pub use self::forms::{
    EntriesColumn, FormRow, GroupPatch, IntegerColumn, ItemsColumn, JsonColumn, OptionColumn, PanelPatch, ProseColumn,
    StampColumn,
};

use std::any::TypeId;

use laravel::model::Model;
use serde_json::Value;

pub use self::config::{
    AggregatePatch, Config, FieldPatch, Fields, GroupChoice, InlinePatch, IntoColumns, ManyPatch, Options,
    RecordLinkPatch, RelatedPatch, RelatedTabPatch, ReorderPatch, RowButtonsPatch, ViaPatch,
};
pub use self::files::{FileColumn, SizeColumn};
pub use self::infer::{Blocker, CreateBlocker, Inferred, infer};
pub use self::kind::{AdminKind, AdminType};
pub(crate) use self::resource::build_draft;
pub use self::resource::{Draft, ModelResource};
pub use self::resource::{ModelInfo, WriteGap};
pub(crate) use self::writes::check_config;
pub(crate) use self::writes::read_covers;
pub use self::writes::{
    ChildDraft, Children, Duplicate, Hooks, InlineDrafts, Invalid, Save, SaveRows, ServerValueArg, ValueFn, ValueFns,
    Write, WriteEvent, WriteRows,
};
pub use crate::screens::{DetailScreenPatch, FormScreenPatch, IndexScreenPatch, Screens};
pub use crate::transitions::{TransitionPatch, Transitions};

pub use crate::model_shim::Sink;

/// The kind of a relation field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationKind {
    /// `BelongsTo<T>` / `BelongsTo<Option<T>>`.
    BelongsTo,
    /// `HasOne<T>` / `HasOne<Option<T>>`.
    HasOne,
    /// `HasMany<T>`.
    HasMany,
    /// `BelongsToMany<T>` / `BelongsToMany<T, JoinRow>`: recorded, and a field only when a resource
    /// file declares it with `f.many`.
    BelongsToMany,
}

/// What the derive knows about one struct field.
#[derive(Clone, Debug, PartialEq)]
pub struct DescribedField {
    /// The Rust field name.
    pub name: &'static str,
    /// The field's kind (of `T` for `Option<T>`); `Excluded` for a serde-skipped field.
    pub kind: AdminKind,
    /// The stored column's kind, also for a serde-skipped field, which binds by it.
    pub column_kind: AdminKind,
    /// Whether the type is `Option<T>`.
    pub nullable: bool,
    /// `#[serde(skip)]` / `#[serde(skip_serializing)]`: never shown or written.
    pub excluded: bool,
    /// A `PasswordHash` column: excluded unless a resource file opts it in as write-only.
    pub password: bool,
    /// Whether the type implements `Deserialize` (otherwise the field is read-only).
    pub decodable: bool,
    /// The doc comment.
    pub doc: Option<&'static str>,
}

/// What the derive knows about one relation field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescribedRelation {
    /// The relation field's name.
    pub field: &'static str,
    /// The relation's kind.
    pub kind: RelationKind,
    /// The related model.
    pub target: TypeId,
    /// The related model's name.
    pub target_name: &'static str,
}

/// Everything `#[derive(Admin)]` knows about a model at compile time.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelDescriptor {
    /// The struct's name.
    pub name: &'static str,
    /// The module that defines it (`module_path!()`).
    pub module_path: &'static str,
    /// The struct's fields, in order (relations and the hidden connection field excluded).
    pub fields: Vec<DescribedField>,
    /// The relation fields.
    pub relations: Vec<DescribedRelation>,
}

/// Why a typed write failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The value didn't decode into the field's type.
    Decode(String),
    /// The field's type can't be written (it has no `Deserialize`).
    NotWritable,
    /// No such field.
    Unknown,
}

/// A model that `#[derive(Admin)]` describes. Implemented by the derive; not by hand.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't an admin model",
    note = "add `#[derive(backroom::Admin)]` below `#[model]` on `{Self}`"
)]
pub trait AdminModel: Model + Sized {
    /// The compile-time facts.
    fn descriptor() -> ModelDescriptor;

    /// Whether this Rust field stores a single-precision float, including a nullable one.
    #[doc(hidden)]
    fn __is_f32(_field: &str) -> bool {
        false
    }

    /// Sets the Rust field `field` from `value` on a create or update.
    ///
    /// # Errors
    ///
    /// Returns why `value` can't be written to `field`.
    fn write<S: Sink<Self>>(sink: S, field: &str, value: Value) -> Result<S, WriteError>;
}
