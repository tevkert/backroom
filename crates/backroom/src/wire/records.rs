//! The envelopes and parts of lists, records, writes, dry runs, relation pages and page sections.
//!
//! Some production types keep a `Value` where the wire has a closed shape (a record's projected
//! values, its relation affordances, a dry run's changes). The schema-only types below describe
//! those places; they exist only with the `wire-contract` feature.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::actors::ActorNames;
use crate::approvals::ApprovalView;
use crate::security::enforce::{Labels, RecordResponse};

// Named in the contract bundle only.
#[cfg(feature = "wire-contract")]
pub use crate::security::enforce::RowActions;

/// `GET /resources/{slug}/records/{id}`: one record (`backroom::enforce::RecordResponse`), with its
/// pending requests on `?with=pending`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "RecordReply"))]
pub struct RecordReply<'a> {
    /// The record.
    #[serde(flatten)]
    pub record: &'a RecordResponse,
    /// `?with=pending`: the pending requests on the record, when the viewer may see them.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "RecordPending"))]
    pub pending: Option<RecordPending>,
}

/// A record's pending requests (`?with=pending`), as the approvals list answers them.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RecordPending {
    /// The requests.
    pub data: Vec<ApprovalView>,
    /// Their actors' names (the session SPA only).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "ActorNames"))]
    pub actors: Option<ActorNames>,
}

/// A created or updated record and its new version (`backroom::enforce::Written`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "WrittenRecord"))]
pub struct WrittenRecord<'a> {
    /// The record, projected for the actor.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub data: &'a Value,
    /// The record's version for the actor.
    pub version: &'a str,
    /// Relation labels for `data`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: &'a Labels,
    /// The per-viewer relation affordances, by many field.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "BTreeMap<String, RelationAffordance>"))]
    pub relations: &'a BTreeMap<String, Value>,
    /// The many fields with more than `max_items` visible keys.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub truncated: &'a Vec<String>,
    /// The written record's links (`{}` when none qualifies).
    pub links: &'a crate::link::Links,
    /// The record's inline child rows, by inline field the actor reads.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub inline: &'a BTreeMap<String, InlineRows>,
}

/// One inline field's child rows (`f.inline_related`), as the actor reads them.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct InlineRows {
    /// The child rows the actor may list, in order, each with its key; at most `max_items`.
    pub rows: Vec<serde_json::Map<String, Value>>,
    /// The set's version: send it back with `rows` to change the set.
    pub version: String,
    /// Labels of the rows' belongs-to values, by field and key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: Labels,
    /// The set can't be written inline here (more rows than it holds, or rows this viewer can't
    /// see).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

/// A committed write whose record the actor may no longer read: exactly
/// `{ "saved": true, "id": null, "data": null }`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SavedWithoutData {
    /// Always `true`.
    #[cfg_attr(feature = "wire-contract", schemars(extend("const" = true)))]
    pub saved: bool,
    /// Always `null`.
    pub id: (),
    /// Always `null`.
    pub data: (),
}

/// `GET /pages/{page}/sections/{section}`: the record's `GET` without its key and links, with the
/// section's opaque version (`backroom::pages`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SectionReply {
    /// The record without its key, projected for the actor.
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Map<String, Value>"))]
    pub data: Value,
    /// Relation labels, by field and key.
    pub labels: Labels,
    /// The section's version.
    pub version: String,
    /// Whether the viewer may edit the section.
    pub editable: bool,
    /// The per-viewer relation affordances, by many field.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "BTreeMap<String, RelationAffordance>"))]
    pub relations: BTreeMap<String, Value>,
    /// The many fields with more than `max_items` visible keys.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub truncated: Vec<String>,
}

/// `PATCH /pages/{page}/sections/{section}`: the section as written, and whether the viewer may
/// update it still.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SectionWritten {
    /// The section.
    #[serde(flatten)]
    pub section: SectionReply,
    /// What the viewer may do now.
    pub abilities: SectionAbilities,
}

/// A written section's abilities.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SectionAbilities {
    /// Whether the viewer may update the record.
    pub update: bool,
}

/// What the viewer may do with one many relation of a record (`backroom::relations::affordances`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RelationAffordance {
    /// Whether the viewer may replace the whole set (a field-mode many field).
    pub can_edit: bool,
    /// Whether the viewer may attach keys.
    pub can_attach: bool,
    /// Whether the viewer may detach keys.
    pub can_detach: bool,
    /// The approval rule that holds the viewer's changes, if one does.
    pub approval: Option<RelationApproval>,
    /// With `can_edit`: the attached keys the viewer may pick, ordered by key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<RecordKey>"))]
    pub selected: Option<Vec<Value>>,
    /// With `can_edit`: whether more keys are attached than `selected` holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "bool"))]
    pub selected_truncated: Option<bool>,
}

/// The approval rule on a relation.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RelationApproval {
    /// The roles that may decide.
    pub by: Vec<String>,
    /// How long a request waits, in seconds.
    pub ttl_seconds: u64,
}

/// A panel the viewer may view as this person (`backroom::view_as::view_as_in`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ViewAsPanel {
    /// The panel's id.
    pub panel: String,
    /// Its brand.
    pub name: String,
    /// Its web path.
    pub url: String,
    /// How long a session lasts, in minutes.
    pub minutes: u64,
}

/// One page of rows: the part of a list page that `backroom::ListPage` holds.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct PageRows {
    /// The rows, projected for the actor.
    pub data: Vec<serde_json::Map<String, Value>>,
    /// 1-based page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Total matching rows, capped by the resource's totals, or `null`.
    pub total: Option<u64>,
}

/// A record's key: an integer or a string, as its key column holds it.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(untagged)]
pub enum RecordKey {
    /// An integer key.
    Integer(i64),
    /// A text key (a UUID, a slug).
    Text(String),
}

/// A key as a client submitted it: any number or string. A text key column takes a number too (it
/// binds its text), so `1.5` is a key a request may send and a reply may echo.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(untagged)]
pub enum SubmittedKey {
    /// A number, whole or not.
    Number(f64),
    /// A string.
    Text(String),
}

/// The operation a CRUD dry run checked.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DryOp {
    /// A create.
    Create,
    /// An update.
    Update,
    /// A delete.
    Delete,
}

/// Why the real call would be refused although every check passed.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DryRefusal {
    /// It would remove a row for good, which the actor's owner has to confirm, and this write can't wait
    /// for that.
    ConfirmationUnsupported,
}

/// One change a resource dry run previews.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(untagged)]
pub enum ResourceDryChange {
    /// A field's new value.
    Field(ResourceFieldChange),
    /// A many field's keys to add and remove.
    Relation(ResourceRelationChange),
    /// How many inline child rows the write would create, update and delete.
    Inline(ResourceInlineChange),
}

/// An inline field's change in a resource dry run: its row counts and its rows.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct ResourceInlineChange {
    /// The inline field.
    pub field: String,
    /// The rows it would create.
    pub create: u32,
    /// The rows it would update.
    pub update: u32,
    /// The rows it would delete (`0` when the actor can't read the parent: that answer echoes only
    /// the rows the body sent, and nothing of the stored set).
    pub delete: u32,
    /// Each created and updated row in body order, then each deleted row in key order.
    pub rows: Vec<ResourceInlineRow>,
    /// The relation titles of the keys the rows' changes show, by field and key (absent when
    /// none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
}

/// One child row of an inline change in a resource dry run.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct ResourceInlineRow {
    /// What the write would do to the row.
    pub change: InlineRowChange,
    /// The row's index in the body's `rows` (absent on a deleted row).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// The stored row's key (absent on a created row).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The row's changes the actor may read (absent on a deleted row).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<ResourceFieldChange>>,
    /// How many of the row's written fields the actor may not read, changed or not (absent on a
    /// deleted row).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes_hidden: Option<u64>,
}

/// What a resource dry run would do to an inline child row.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineRowChange {
    /// A new row.
    Create,
    /// A stored row the write changes.
    Update,
    /// A stored row the body leaves out.
    Delete,
}

/// A field's change in a resource dry run.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct ResourceFieldChange {
    /// The field.
    pub field: String,
    /// Its stored value (absent on create), or `[changed]` for a write-only field.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub before: Value,
    /// Its new value, or `[changed]` for a write-only field.
    pub after: Value,
    /// Who wrote the value: the server, or the resource's `before_save` (absent when the body
    /// did).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<ChangeOrigin>,
}

/// Who wrote a value a resource dry run shows.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOrigin {
    /// A server value, the tenant stamp, an inline parent's key, tenant or position, or an
    /// appended position.
    Server,
    /// The resource's `before_save`.
    Derived,
}

/// A many field's change in a resource dry run, echoed as submitted (`null` for a side not sent).
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct ResourceRelationChange {
    /// The many field.
    pub field: String,
    /// The keys to attach.
    pub add: Option<Vec<SubmittedKey>>,
    /// The keys to detach.
    pub remove: Option<Vec<SubmittedKey>>,
}

/// An approval receipt's status.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalReceiptStatus {
    /// The request waits for a decision.
    PendingApproval,
    /// It is running.
    Executing,
    /// It ran.
    Executed,
    /// It was approved.
    Approved,
    /// It was rejected.
    Rejected,
    /// It expired.
    Expired,
    /// Its target changed.
    Stale,
    /// Its requester took it back.
    Withdrawn,
    /// It failed.
    Failed,
}
