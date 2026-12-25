//! What running and dry-running an action answers: the completed outcome (with the one place a
//! secret's value is written) and the parts of an action dry run's changes.

use serde::Serialize;
use serde_json::Value;

use crate::action::{ActionResponse, Download, Secret, Visit};
use crate::approvals::ApprovalReceipt;
use crate::link::WireLink;
use crate::runs::RunReceipt;
use crate::view::ViewWire;
use crate::widget::Tone;

/// An action's outcome on the wire: what it reported, the approval it waits for, or the run it
/// was queued as.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum OutcomeWire<'a> {
    /// It ran.
    Completed(Completed<'a>),
    /// It waits for an approval or a confirmation.
    PendingApproval(&'a ApprovalReceipt),
    /// It was queued.
    Queued(&'a RunReceipt),
}

/// What an action that ran reports (`backroom::approvals::ActionOutcome::Completed`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "Completed"))]
pub struct Completed<'a> {
    /// Always `completed`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String", extend("const" = "completed")))]
    pub status: &'static str,
    /// The action's data, for API and agent callers: whatever the action returned.
    pub result: &'a Value,
    /// The message to show.
    pub message: &'a Option<String>,
    /// The message's tone.
    pub tone: Tone,
    /// A record to open next, when the viewer may open it.
    pub visit: &'a Option<Visit>,
    /// A file to fetch.
    pub download: &'a Option<Download>,
    /// A link to open next, as the viewer may see it.
    pub open: &'a Option<WireLink>,
    /// A structured result, projected for the viewer.
    pub view: &'a Option<ViewWire>,
    /// The file the action published, when it published one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "ArtifactMeta"))]
    pub artifact: Option<&'a Value>,
    /// A secret for the person who ran the action, sent once.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Reveal<'static>"))]
    pub reveal: Option<Reveal<'a>>,
    /// What happened to each target, for an action that runs on the targets it can and reports
    /// the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcomes: Option<&'a crate::runs::TargetOutcomes>,
}

impl<'a> Completed<'a> {
    /// The reply for `response`.
    pub(crate) fn of(response: &'a ActionResponse) -> Self {
        Self {
            status: "completed",
            result: &response.data,
            message: &response.message,
            tone: response.tone,
            visit: &response.visit,
            download: &response.download,
            open: &response.wire_open,
            view: &response.wire_view,
            artifact: response.wire_artifact.as_ref(),
            // The one place a secret's value is written: the reply to the person who ran it.
            reveal: response.reveal.as_ref().map(Reveal::of),
            outcomes: response.outcomes.as_ref(),
        }
    }
}

/// A revealed secret.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(rename = "Reveal"))]
pub struct Reveal<'a> {
    /// What it is.
    pub label: &'a str,
    /// The secret itself.
    pub value: &'a str,
    /// A note to show with it, when the action gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub note: Option<&'a str>,
}

impl<'a> Reveal<'a> {
    fn of(secret: &'a Secret) -> Self {
        Self {
            label: secret.label(),
            value: secret.expose(),
            note: secret.note_text(),
        }
    }
}

/// A published artifact as the viewer sees it.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct ArtifactMeta {
    /// The file name.
    pub name: String,
    /// Its content type.
    #[serde(rename = "type")]
    pub content_type: String,
    /// Its size in bytes.
    pub size: u64,
}

/// One target's planned change: an action's preview sets `fields`, a relation built-in sets
/// `relations`.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct PlannedChange {
    /// The target's key.
    pub id: String,
    /// The columns that would change, by name.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: std::collections::BTreeMap<String, FieldChange>,
    /// The relation's planned attaches and detaches, by relation name.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub relations: std::collections::BTreeMap<String, RelationPlan>,
}

/// A column's value before and after.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct FieldChange {
    /// Now.
    pub before: Value,
    /// After the run.
    pub after: Value,
}

/// A relation built-in's plan.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct RelationPlan {
    /// The related records it would attach, as the caller may see them.
    pub attach: Vec<PlannedKey>,
    /// Those it would detach.
    pub detach: Vec<PlannedKey>,
    /// How many requested keys are already in place.
    pub unchanged: u64,
}

/// A related record in a plan: its key, and its title when the caller may read it.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct PlannedKey {
    /// Its key.
    pub id: Value,
    /// Its title.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub title: Value,
}

/// A run receipt's status: `queued` until the run ends.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunReceiptStatus {
    /// New, waiting or running.
    Queued,
    /// It succeeded.
    Succeeded,
    /// It failed.
    Failed,
    /// It was cancelled.
    Cancelled,
    /// It was refused when it started.
    Denied,
    /// Its target changed.
    Stale,
}
