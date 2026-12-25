//! What `backroom:inspect --explain --json` and `--surfaces --json` print: every decision about
//! one actor on one resource, with the checks behind it and the one that decided.

use serde::{Deserialize, Serialize};

use crate::context::{AccessMode, ActorKind, Surface};

/// Every decision about one actor on one resource (or a page's actions) on one surface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Every decision about one actor on one resource, with the checks behind each.")
)]
#[non_exhaustive]
pub struct ExplainReport {
    /// The report's format version.
    pub version: u32,
    /// The resource's slug (`page.{id}` for a page's actions).
    pub resource: String,
    /// The page id, for a page's actions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Who the decisions are about.
    pub actor: ExplainActor,
    /// The surface the decisions were made on.
    pub surface: Surface,
    /// The record key the per-record decisions were checked against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    /// Whether the record was looked up in the trash (sent only when it was).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trashed: bool,
    /// The decisions, in a stable order: operations, fields, actions, relations, related tabs,
    /// tools.
    pub decisions: Vec<ExplainDecision>,
}

/// The actor a report is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The actor an explanation is about.")
)]
#[non_exhaustive]
pub struct ExplainActor {
    /// The actor's kind.
    pub kind: ActorKind,
    /// The actor's roles, sorted.
    pub roles: Vec<String>,
    /// How much the actor may do without its owner.
    pub access_mode: AccessMode,
    /// Whether the actor is hypothetical (`--kind`): rules that depend on who it is stay
    /// conditional.
    pub hypothetical: bool,
    /// A concrete actor's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The names of the actor's claims.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<String>,
}

/// One decision: what it is about, what came out, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One decision, the checks the code made for it, and the one that decided.")
)]
#[non_exhaustive]
pub struct ExplainDecision {
    /// The current revision of an action, on its run decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// What the decision is about.
    pub subject: Subject,
    /// What came out.
    pub verdict: Verdict,
    /// The checks the code made, in order.
    pub checks: Vec<ExplainCheck>,
    /// The index in `checks` of the check that decided; absent when the decision is `allowed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<u32>,
}

/// What a decision is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(rename = "ExplainSubject", description = "What a decision is about.")
)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Subject {
    /// A CRUD operation on the resource.
    Operation {
        /// The operation.
        op: OperationName,
    },
    /// Reading a field, or writing it on create or update.
    Field {
        /// The field's name.
        field: String,
        /// The access.
        access: FieldAccess,
    },
    /// An action: whether it is offered, and whether it runs.
    Action {
        /// The action's name.
        action: String,
        /// The step.
        step: ActionStep,
    },
    /// A write through a many field.
    Relation {
        /// The many field's name.
        field: String,
        /// The operation.
        op: RelationOp,
    },
    /// A related list or a many field's tab.
    Related {
        /// The tab's key (`many.{field}` for a many field's tab).
        tab: String,
    },
    /// An MCP tool.
    Tool {
        /// The tool's name.
        tool: String,
    },
}

/// A CRUD operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A CRUD operation an explanation decides.")
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OperationName {
    /// Listing records.
    List,
    /// Getting one record.
    Get,
    /// Creating a record.
    Create,
    /// Updating a record.
    Update,
    /// Deleting a record.
    Delete,
    /// Proposing a copy of a record.
    Duplicate,
    /// Exporting records.
    Export,
    /// Restoring a record from the trash.
    Restore,
    /// Deleting a trashed record for good.
    ForceDelete,
}

impl OperationName {
    /// Every operation, in report order.
    pub const ALL: [Self; 9] = [
        Self::List,
        Self::Get,
        Self::Create,
        Self::Update,
        Self::Delete,
        Self::Duplicate,
        Self::Export,
        Self::Restore,
        Self::ForceDelete,
    ];

    /// The name, as the wire spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Get => "get",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Duplicate => "duplicate",
            Self::Export => "export",
            Self::Restore => "restore",
            Self::ForceDelete => "force_delete",
        }
    }
}

/// A field access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "Reading a field, or writing it."))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldAccess {
    /// Reading it.
    Read,
    /// Writing it on create.
    Create,
    /// Writing it on update.
    Update,
}

/// An action's step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Whether an action is offered, or whether it runs.")
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActionStep {
    /// Offered to the actor.
    Advertised,
    /// Runs for the actor.
    Run,
}

/// A write through a many field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "A write through a many field."))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RelationOp {
    /// Linking records on create.
    Create,
    /// Setting the links on update.
    Set,
    /// Attaching records to one record.
    Attach,
}

/// What a decision or a check came out as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What a decision or a check came out as.")
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Verdict {
    /// Granted, with nothing left open.
    Allowed,
    /// Refused.
    Denied,
    /// Granted, subject to something not resolved now (a row scope, `can_run`, an approval, or a
    /// rule that depends on who a hypothetical actor is).
    Conditional,
    /// Deciding failed.
    Error,
}

impl Verdict {
    /// Whether the actor gets it: `allowed` or `conditional`.
    pub fn grants(self) -> bool {
        matches!(self, Self::Allowed | Self::Conditional)
    }
}

/// One check: its kind, what it found, and what it checked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One check the code made for a decision.")
)]
#[non_exhaustive]
pub struct ExplainCheck {
    /// What kind of check.
    pub kind: CheckKind,
    /// What it found.
    pub verdict: Verdict,
    /// What it checked, in a sentence.
    pub detail: String,
}

/// What kind of check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "What kind of check."))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CheckKind {
    /// The store's capability, and what the model's build decided about it.
    Store,
    /// A policy rule.
    Policy,
    /// The resource's `access` hook (its verdict only).
    AccessHook,
    /// The resource's tenancy.
    Tenancy,
    /// A delegated actor's owner.
    OwnerCeiling,
    /// The actor's access mode (`read_only`, `standard`, `full`).
    ActorMode,
    /// The actor's kind.
    ActorKind,
    /// The roles an action or an import admits.
    Roles,
    /// A field's own gates.
    Field,
    /// An inline field's rows.
    Inline,
    /// Required fields on create.
    RequiredFields,
    /// A row scope, or a record against it.
    RowScope,
    /// An action's `can_run`.
    CanRun,
    /// An approval or an owner's confirmation.
    Approval,
    /// Whether a run is queued.
    Queue,
    /// An action that reveals a secret.
    Reveal,
    /// An action's input schema.
    Input,
    /// Viewing as someone.
    Impersonation,
    /// A many field's gate or plan.
    Relation,
    /// Something the resource or the action declares, or doesn't.
    Declaration,
    /// An MCP tool's own listing rule.
    Tool,
}

/// The decisions about one actor that differ across the surfaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The decisions about one actor that differ across the surfaces.")
)]
#[non_exhaustive]
pub struct SurfacesReport {
    /// The report's format version.
    pub version: u32,
    /// The resource's slug.
    pub resource: String,
    /// Who the decisions are about.
    pub actor: ExplainActor,
    /// The record key the per-record decisions were checked against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    /// Whether the record was looked up in the trash (sent only when it was).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trashed: bool,
    /// The surfaces, in the order of each row's cells.
    pub surfaces: Vec<Surface>,
    /// The subjects whose decisions differ.
    pub rows: Vec<SurfaceRow>,
}

/// One subject's decision on each surface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One subject's decision on each surface.")
)]
#[non_exhaustive]
pub struct SurfaceRow {
    /// What the decisions are about.
    pub subject: Subject,
    /// One cell per surface, in the report's `surfaces` order.
    pub cells: Vec<SurfaceCell>,
}

/// A subject's decision on one surface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A subject's decision on one surface.")
)]
#[serde(tag = "state", rename_all = "snake_case")]
#[non_exhaustive]
pub enum SurfaceCell {
    /// The subject is decided on this surface.
    Decided {
        /// What came out.
        verdict: Verdict,
        /// The check that decided, when not `allowed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<ExplainCheck>,
    },
    /// The subject isn't among this surface's decisions (a field the actor neither reads nor
    /// writes there).
    Absent,
}
