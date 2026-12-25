//! The envelopes of governance, the audit log, approvals and runs.

use serde::Serialize;
use serde_json::Value;

use crate::actors::ActorNames;
use crate::approvals::ApprovalView;
use crate::audit::AuditLog;
use crate::governance::Governance;
use crate::runs::RunView;

/// `GET /governance`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct GovernanceReply {
    /// The tiles' numbers.
    pub data: Governance,
}

/// `GET /audit`: a page of audit rows, newest first, with their actors' names.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct AuditPage {
    /// The rows.
    pub data: Vec<AuditLog>,
    /// 1-based page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Total matching rows, when counted.
    pub total: Option<u64>,
    /// The names of the actors the rows name.
    pub actors: ActorNames,
}

/// `GET /approvals`: the requests the caller may see, with their actors' names.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ApprovalList {
    /// The requests.
    pub data: Vec<ApprovalView>,
    /// Their actors' names.
    pub actors: ActorNames,
}

/// `GET /approvals?view=waiting|history`: one page of an inbox view.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ApprovalInboxPage {
    /// The requests.
    pub data: Vec<ApprovalView>,
    /// This page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Whether another request follows.
    pub has_more: bool,
    /// Their actors' names.
    pub actors: ActorNames,
}

/// `GET /approvals/waiting`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct WaitingCount {
    /// The pending requests the caller could decide.
    pub count: u64,
}

/// `GET /approvals/{id}` and a decision's reply.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ApprovalOne {
    /// The request.
    pub data: ApprovalView,
    /// Its actors' names.
    pub actors: ActorNames,
}

/// `GET /runs`: a page of runs, newest first, with their actors' names.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RunsPage {
    /// The runs.
    pub data: Vec<RunView>,
    /// The page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Whether another page follows.
    pub has_more: bool,
    /// Their actors' names.
    pub actors: ActorNames,
}

/// `GET /runs/{id}`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RunOne {
    /// The run.
    pub data: RunView,
    /// Its actors' names.
    pub actors: ActorNames,
}

/// `POST /runs/{id}/cancel` (`202`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct RunCancelled {
    /// The run, as it is now.
    pub data: RunView,
}

/// An approval's preview as a viewer reads it (`backroom::approvals::Approval::diff_preview`): the
/// targets' snapshots and the input when it was requested, and the planned changes or a relation's
/// keys, each as the viewer may see them now. Every key is optional: what a request stored depends
/// on its action and its age.
#[derive(Serialize, serde::Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Its `default`s are for reading stored previews back.
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
pub struct DiffPreview {
    /// The first 100 targets' snapshots, each `{}` where the viewer may not open the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<serde_json::Map<String, Value>>"))]
    pub targets: Option<Vec<serde_json::Map<String, Value>>>,
    /// The input, as the action declared it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub input: Option<Value>,
    /// How many records an "all matching" request named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub targets_total: Option<u64>,
    /// How many targets the request had: the records an "all matching" query matched when it was
    /// requested, or every key a request that skips what it can't run sent, the skipped ones
    /// included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub matched: Option<u64>,
    /// The changes the action planned, per target the viewer may open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<PreviewChange>"))]
    pub changes: Option<Vec<PreviewChange>>,
    /// The columns the planned changes read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub changes_columns: Option<Vec<String>>,
    /// How many of the planned changes' columns this viewer may not read, at least `1` (present
    /// only when the changes are hidden).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub changes_hidden: Option<u64>,
    /// A relation request's keys, by relation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "std::collections::BTreeMap<String, RelationPreview>")
    )]
    pub relations: Option<std::collections::BTreeMap<String, RelationPreview>>,
    /// An import commit's counts, columns and file (its only key: an import shows no row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<crate::wire::imports::ImportPreview>,
}

impl DiffPreview {
    /// `stored` (already projected for the viewer) as a preview, or `None`, logged, when it doesn't
    /// read as one: a request's preview is then left out rather than failing the request.
    pub(crate) fn checked(stored: Value) -> Option<Value> {
        if stored.is_null() {
            return None;
        }
        match serde_json::from_value::<Self>(stored).and_then(serde_json::to_value) {
            Ok(preview) => Some(preview),
            Err(error) => {
                tracing::warn!(%error, "backroom: an approval's stored preview doesn't read; left out");
                None
            }
        }
    }
}

/// A present key, `null` included (an absent one stays `None`).
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    <Value as serde::Deserialize>::deserialize(deserializer).map(Some)
}

/// One target's planned changes.
#[derive(Serialize, serde::Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Its `default`s are for reading stored previews back.
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
pub struct PreviewChange {
    /// The target's key (absent when the viewer may not read keys).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub id: Option<Value>,
    /// Each changed field's values, in the order the action planned them.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "std::collections::BTreeMap<String, PreviewFieldChange>")
    )]
    pub fields: serde_json::Map<String, Value>,
}

/// A changed field's values, before and after.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct PreviewFieldChange {
    /// The value now.
    pub before: Value,
    /// The value the action plans.
    pub after: Value,
}

/// A relation request's keys as the viewer sees them now: hidden keys are dropped with no count.
#[derive(Serialize, serde::Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Its `default`s are for reading stored previews back.
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
pub struct RelationPreview {
    /// The keys it attaches.
    pub attach: Vec<RelationPreviewKey>,
    /// The keys it detaches.
    pub detach: Vec<RelationPreviewKey>,
    /// The field is redacted: no keys show (present only when it is).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

/// A related record's key, with its title when the viewer reads one.
#[derive(Serialize, serde::Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Its `default`s are for reading stored previews back.
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
pub struct RelationPreviewKey {
    /// The key.
    pub id: Value,
    /// Its title.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub title: Option<Value>,
}
