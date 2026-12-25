//! The stored run and what a request learns about it: its status, its row, the receipt and the
//! view.

use super::*;

// --- Status and the stored run -------------------------------------------------------------------

/// A run's lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A run's state (`backroom::runs::RunStatus`).")
)]
#[non_exhaustive]
pub enum RunStatus {
    /// Waiting for a worker.
    Queued,
    /// A worker claimed it and runs the body.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A worker runs the body."))]
    Running,
    /// The body finished (it may report failed or skipped targets).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The body finished."))]
    Succeeded,
    /// The body failed, timed out, panicked, never started, or its worker stopped.
    Failed,
    /// Cancelled, or its requester lost the right to run it.
    Cancelled,
    /// Refused when it started.
    Denied,
    /// Its approved targets changed before it started.
    Stale,
}

impl RunStatus {
    /// The stored value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Denied => "denied",
            Self::Stale => "stale",
        }
    }

    /// Parses a stored value.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "denied" => Self::Denied,
            "stale" => Self::Stale,
            _ => return None,
        })
    }

    /// Whether the run has ended.
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }

    /// The terminal statuses.
    pub(crate) const TERMINAL: [&'static str; 5] = ["succeeded", "failed", "cancelled", "denied", "stale"];
}

impl std::fmt::Display for RunStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A stored run. Its row is the outbox: a committed `queued` run is the source of truth, and
/// pushes of its job are only attempts.
#[model(table = "backroom_runs")]
#[derive(PartialEq)]
#[non_exhaustive]
pub struct Run {
    /// ID (a UUIDv7).
    pub id: String,
    /// The panel the run belongs to. Never serialized.
    #[serde(skip_serializing)]
    pub panel: String,
    /// The requester's idempotency key (`approval:<id>` for a run born from an approval).
    pub idempotency_key: String,
    /// The request's hash. Never serialized (with the slug and input it would give away target
    /// IDs a viewer may not read).
    #[serde(skip_serializing)]
    pub request_hash: String,
    /// Resource.
    pub resource_slug: String,
    /// Action.
    pub action_name: String,
    /// The action's side effect when it was queued.
    pub side_effect: SideEffect,
    /// The frozen runnable keys (a JSON array, as text). Serialized as the array.
    #[serde(serialize_with = "json_text")]
    pub target_ids_json: String,
    /// The frozen list query of an "all matching" run (JSON text).
    pub target_query_json: Option<String>,
    /// How many records the query matched.
    pub matched_count: Option<i64>,
    /// Per-target row hashes frozen at approval (JSON text). Never serialized.
    #[serde(skip_serializing)]
    pub target_hashes_json: Option<String>,
    /// The whole-set hash frozen at approval. Never serialized.
    #[serde(skip_serializing)]
    pub approved_target_etag: Option<String>,
    /// The frozen input (JSON text).
    pub input_json: String,
    /// State.
    pub status: RunStatus,
    /// How many deliveries claimed it (one, for a run that started).
    pub attempt: i64,
    /// A run not started by then ends `failed (not_started)`.
    pub start_by: Timestamp,
    /// How many times it was pushed.
    pub dispatch_seq: i64,
    /// When it was last pushed.
    pub dispatched_at: Timestamp,
    /// The body's timeout.
    pub timeout_seconds: i64,
    /// The queue connection.
    pub queue_connection: Option<String>,
    /// The queue.
    pub queue_name: Option<String>,
    /// How many targets the body says it works through.
    pub progress_total: Option<i64>,
    /// Targets done.
    pub progress_done: i64,
    /// Targets failed.
    pub progress_failed: i64,
    /// Targets skipped.
    pub progress_skipped: i64,
    /// The body's latest note.
    pub note: Option<String>,
    /// Per-target outcomes (JSON text).
    pub outcomes_json: Option<String>,
    /// The stored result (JSON text).
    pub result_json: Option<String>,
    /// `{ code, message }` (JSON text).
    pub error_json: Option<String>,
    /// The requester's kind.
    pub requested_by_kind: ActorKind,
    /// The requester's ID.
    pub requested_by_id: String,
    /// The requester's roles when it was queued (a JSON array, as text). Serialized as the array.
    #[serde(serialize_with = "json_text")]
    pub requested_roles_json: String,
    /// The requester's token.
    pub requested_token_id: Option<String>,
    /// The approval it was born from.
    pub approval_id: Option<String>,
    /// The approver's kind.
    pub approved_by_kind: Option<ActorKind>,
    /// The approver.
    pub approved_by_id: Option<String>,
    /// When it was approved.
    pub approved_at: Option<Timestamp>,
    /// The approval's approver roles (JSON text).
    pub approver_roles_json: Option<String>,
    /// The surface the request arrived through.
    pub surface: Surface,
    /// The request's trace ID.
    pub trace_id: String,
    /// The requester's resolved language (`None`: the app's own code started the run through
    /// `Acting`, and its job keeps the language that code ran in).
    pub locale: Option<String>,
    /// When a cancel was asked for.
    pub cancel_requested_at: Option<Timestamp>,
    /// Who asked for the cancel (kind).
    pub cancel_requested_by_kind: Option<ActorKind>,
    /// Who asked for the cancel.
    pub cancel_requested_by_id: Option<String>,
    /// The running worker's latest heartbeat.
    pub heartbeat_at: Option<Timestamp>,
    /// When it was queued.
    pub queued_at: Timestamp,
    /// When a worker claimed it.
    pub started_at: Option<Timestamp>,
    /// When it ended.
    pub finished_at: Option<Timestamp>,
    /// The requester's tenant (an approval-born run: its approval's); `None`: a
    /// platform run, or one made before tenancy. Never serialized.
    #[serde(skip_serializing)]
    pub tenant: Option<String>,
    /// The person a delegated requester acts for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    /// What the run was granted under: `none`, `approval` or `confirmation`.
    pub grant_kind: String,
    /// What the action did when the work was requested (JSON text; an approval-born run: its
    /// approval's): the run's start compares it with what it does now. `None` for a run queued
    /// before it was stored. Never serialized.
    #[serde(skip_serializing)]
    pub contract_json: Option<String>,
}

impl Run {
    pub(super) fn is_requester(&self, actor: &Actor) -> bool {
        actor.kind == self.requested_by_kind && actor.id == self.requested_by_id
    }

    /// The frozen runnable keys. A stored value that isn't a JSON array of strings never gets
    /// this far: every load goes through `Run::checked`.
    #[must_use]
    pub fn target_ids(&self) -> Vec<String> {
        serde_json::from_str(&self.target_ids_json).unwrap_or_default()
    }

    /// The requester's roles when it was queued.
    #[must_use]
    pub fn requested_roles(&self) -> Vec<String> {
        serde_json::from_str(&self.requested_roles_json).unwrap_or_default()
    }

    /// The run as loaded, or a storage error when its JSON-text columns don't parse (the
    /// columns are text on every database, parsed in Rust).
    pub(crate) fn checked(self) -> BackroomResult<Self> {
        let list = |text: &str| serde_json::from_str::<Vec<String>>(text).is_ok();
        if list(&self.target_ids_json) && list(&self.requested_roles_json) {
            Ok(self)
        } else {
            Err(BackroomError::Internal(format!(
                "run {}: a stored key or role list isn't a JSON array",
                self.id
            )))
        }
    }

    pub(super) fn outcomes(&self) -> Outcomes {
        self.outcomes_json
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    }

    pub(crate) fn error(&self) -> Option<RunError> {
        self.error_json
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
    }

    pub(super) fn approver_roles(&self) -> Vec<String> {
        self.approver_roles_json
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    }

    /// The requester as stored, for audit rows written on its behalf.
    pub(super) fn stored_actor(&self) -> Actor {
        Actor {
            id: self.requested_by_id.clone(),
            kind: self.requested_by_kind,
            roles: self.requested_roles(),
            token_id: self.requested_token_id.clone(),
            on_behalf_of: self.on_behalf_of.clone(),
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        }
    }
}

/// The resource a stored run belongs to (`None` when there's no such run), whoever may
/// see it.
pub(crate) async fn slug_of(panel: &str, id: &str) -> BackroomResult<Option<String>> {
    Ok(Run::query()
        .filter(Run::id.eq(id) & Run::panel.eq(panel))
        .first()
        .await?
        .map(|run| run.resource_slug))
}

/// Loads a run of the default panel by ID, without visibility checks.
///
/// # Errors
///
/// The database's error.
pub async fn find(id: &str) -> BackroomResult<Option<Run>> {
    find_on(&crate::panels::default_panel_id().await, id).await
}

/// [`find`] on panel `panel`.
pub async fn find_on(panel: &str, id: &str) -> BackroomResult<Option<Run>> {
    Run::query()
        .filter(Run::id.eq(id) & Run::panel.eq(panel))
        .first()
        .await?
        .map(Run::checked)
        .transpose()
}

/// [`find_on`], read from the primary: for a run the caller has just written (the worker's own
/// claim and progress, a cancel's request), which a read replica may not have yet.
pub(crate) async fn find_on_primary(panel: &str, id: &str) -> BackroomResult<Option<Run>> {
    Run::query()
        .filter(Run::id.eq(id) & Run::panel.eq(panel))
        .use_write_connection()
        .first()
        .await?
        .map(Run::checked)
        .transpose()
}

/// A run by ID whatever its panel (the worker and the reconciler, which act under its panel).
///
/// Reads the primary: the worker reads a run it was just told about and then the claim it just
/// made, and a read replica may have neither yet (a missed claim would leave the run unexecuted).
pub(super) async fn find_any(id: &str) -> BackroomResult<Option<Run>> {
    Run::query()
        .filter(Run::id.eq(id))
        .use_write_connection()
        .first()
        .await?
        .map(Run::checked)
        .transpose()
}

// --- Receipts and views --------------------------------------------------------------------------

/// The receipt of a queued action (HTTP `202`): `{ "status": "queued", "run_id", "queued_at" }`.
/// A replayed receipt carries the run's current status instead (`queued` while it waits or runs)
/// and the run as the caller may see it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The receipt of a queued action (HTTP `202`, `backroom::runs::RunReceipt`).")
)]
#[non_exhaustive]
pub struct RunReceipt {
    /// `queued` for a new, waiting, or running run, otherwise the run's terminal status.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::wire::actions::RunReceiptStatus"))]
    pub status: String,
    /// The run's ID.
    pub run_id: String,
    /// When the run was queued.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub queued_at: Timestamp,
    /// The run, projected for the caller, on a replay.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "RunView"))]
    pub run: Option<Box<RunView>>,
}

impl RunReceipt {
    /// The receipt of a run just queued.
    pub fn queued(run_id: impl Into<String>, queued_at: Timestamp) -> Self {
        Self {
            status: "queued".to_owned(),
            run_id: run_id.into(),
            queued_at,
            run: None,
        }
    }
}

/// A run's counts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct RunProgress {
    /// How many targets the body works through, when it said.
    pub total: Option<u64>,
    /// Done.
    pub done: u64,
    /// Failed.
    pub failed: u64,
    /// Skipped.
    pub skipped: u64,
}

/// Why a run ended badly: a machine code (shown to everyone who may see the run) and a message
/// (stored output: only the entitled requester).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "Why a run ended badly."))]
#[non_exhaustive]
pub struct RunError {
    /// The code: `forbidden`, `not_found`, `validation_failed`, `stale`, `cancelled`,
    /// `timed_out`, `panicked`, `not_started`, `worker_lost`, or the body's error code.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The machine code."))]
    pub code: String,
    /// The message.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The message, for the entitled requester.")
    )]
    pub message: Option<String>,
    /// The message's key, when it has one (`null` on rows an older release stored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(description = "The message's key."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub key: Option<String>,
    /// The key's params.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "serde_json::Value"))]
    pub params: Option<Value>,
}

/// A failed target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct FailedTarget {
    /// Its key.
    pub id: String,
    /// Why (stored output: only the entitled requester).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Why."))]
    pub reason: Option<String>,
}

/// A skipped target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct SkippedTarget {
    /// Its key (an import's row: `row:<n>`).
    pub id: String,
    /// `out_of_scope` (missing, or outside the caller's scope), `refused` (a `can_run`
    /// refusal), `changed` (since approval) or `stale_context` (changed since the version the
    /// caller sent); for an import's row, its error code (`parse`, `invalid`, `required`,
    /// `not_found`, `ambiguous`, `exists`, `record_changed`, `denied` or `too_long`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "`out_of_scope`, `refused`, `changed` or `stale_context`; an import row's error code \
                           (`parse`, `invalid`, `required`, `not_found`, `ambiguous`, `exists`, `record_changed`, \
                           `denied` or `too_long`)."
        )
    )]
    pub reason_code: String,
    /// Why.
    pub reason: Option<String>,
}

impl SkippedTarget {
    /// Target `id`, skipped for `reason_code` (with why, when it can be shown).
    pub fn new(id: impl Into<String>, reason_code: impl Into<String>, reason: Option<String>) -> Self {
        Self {
            id: id.into(),
            reason_code: reason_code.into(),
            reason,
        }
    }
}

/// What happened to each target of a request that runs on the targets it can and reports the
/// rest: how many the work completed, the ones it never ran (each with why), the ones that ran and
/// failed, and the ones never reached. Each list holds at most 100 entries (`truncated` says one
/// was cut).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What happened to each target (`backroom::runs::TargetOutcomes`).")
)]
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
#[non_exhaustive]
pub struct TargetOutcomes {
    /// How many targets the work completed.
    pub completed: u64,
    /// The targets that never ran, each with why.
    #[serde(default)]
    pub rejected: Vec<SkippedTarget>,
    /// The targets that ran and failed.
    #[serde(default)]
    pub failed: Vec<FailedTarget>,
    /// The targets never reached (after a cancel or an abort).
    #[serde(default)]
    pub not_attempted: Vec<String>,
    /// Whether a list was cut at 100 entries.
    #[serde(default)]
    pub truncated: bool,
}

impl TargetOutcomes {
    /// `completed` targets done and `rejected` never run (cut to 100, which sets `truncated`).
    pub fn new(completed: u64, mut rejected: Vec<SkippedTarget>) -> Self {
        let truncated = rejected.len() > OUTCOME_CAP;
        rejected.truncate(OUTCOME_CAP);
        Self {
            completed,
            rejected,
            failed: Vec::new(),
            not_attempted: Vec::new(),
            truncated,
        }
    }
}

/// The most entries a [`TargetOutcomes`] list holds.
const OUTCOME_CAP: usize = 100;

/// Per-target outcomes, each list capped at 100 entries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Per-target outcomes, each list capped.")
)]
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
#[non_exhaustive]
pub struct RunOutcomes {
    /// Failed targets.
    #[serde(default)]
    pub failed: Vec<FailedTarget>,
    /// Skipped targets.
    #[serde(default)]
    pub skipped: Vec<SkippedTarget>,
}

/// An approval's `run` sidecar: the run it handed off to, with its status and counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "An approval's `run`: the run it handed off to.")
)]
#[non_exhaustive]
pub struct RunLink {
    /// The run's ID.
    pub id: String,
    /// Its state.
    pub status: RunStatus,
    /// Its counts.
    pub progress: RunProgress,
}

/// One line of the skip summary: a reason (`null` when the viewer may not see it) and how many
/// targets were skipped for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One line of a skip summary (`backroom::runs::SkipCount`).")
)]
#[non_exhaustive]
pub struct SkipCount {
    /// The reason, if the viewer may see it.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The reason, when the viewer may see it.")
    )]
    pub reason: Option<String>,
    /// How many.
    pub count: u64,
}

/// A run as one viewer may see it. Lists carry metadata only (no `result`,
/// `note`, `outcomes`, or `target_ids`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "A run as one viewer may see it (`backroom::runs::RunView`). Lists leave out `result`, `note`,\n`outcomes` and `target_ids` (`null`)."
    )
)]
#[non_exhaustive]
pub struct RunView {
    /// ID.
    pub id: String,
    /// Resource.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The resource."))]
    pub resource: String,
    /// Action.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The action."))]
    pub action: String,
    /// The action's label (its name when the action is gone).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The action's label."))]
    pub action_label: String,
    /// State.
    pub status: RunStatus,
    /// Counts.
    pub progress: RunProgress,
    /// Queued for more than 30 s (a hint, not a status).
    #[cfg_attr(feature = "wire-contract", schemars(description = "Queued for more than 30 s."))]
    pub waiting_for_worker: bool,
    /// The requester's ID.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The requester."))]
    pub requested_by: String,
    /// The requester's kind.
    pub requested_by_kind: ActorKind,
    /// The approval it was born from.
    pub approval_id: Option<String>,
    /// The approver's ID.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The approver."))]
    pub approved_by: Option<String>,
    /// How many targets it runs on.
    pub target_count: u64,
    /// How many records its query matched.
    pub matched_count: Option<u64>,
    /// Target IDs inside the viewer's current scope (at most 100; `null` in lists).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Target IDs inside the viewer's scope.")
    )]
    pub target_ids: Option<Vec<String>>,
    /// More than 100 targets, where `target_ids` lists them (`false` in lists and when the key
    /// is hidden).
    #[cfg_attr(feature = "wire-contract", schemars(description = "More than `target_ids` lists."))]
    pub target_ids_truncated: bool,
    /// The frozen list query, for viewers who may list it.
    pub target_query: Option<crate::approvals::TargetQuery>,
    /// It has a query the viewer may not see.
    pub target_query_hidden: bool,
    /// Per-target outcomes inside the viewer's current scope (`null` in lists).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Per-target outcomes inside the viewer's scope.")
    )]
    pub outcomes: Option<RunOutcomes>,
    /// More outcomes than the lists keep.
    pub outcomes_truncated: bool,
    /// Skipped targets by reason.
    pub skips: Vec<SkipCount>,
    /// Why it ended badly.
    pub error: Option<RunError>,
    /// The body's latest note (stored output).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The body's latest note."))]
    pub note: Option<String>,
    /// The stored result (stored output): `{ message, tone, data, download, visit, open }`.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The stored result, as this viewer may see it.")
    )]
    pub result: Option<Value>,
    /// Stored output exists that this viewer isn't shown.
    pub result_withheld: bool,
    /// The viewer's own unread notice about this run.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The viewer's own unread notice about this run.")
    )]
    pub notification_id: Option<String>,
    /// When it was queued.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub queued_at: Timestamp,
    /// When it started.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub started_at: Option<Timestamp>,
    /// When it ended.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub finished_at: Option<Timestamp>,
    /// When a cancel was asked for.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub cancel_requested_at: Option<Timestamp>,
    /// Whether the viewer may cancel it now.
    pub can_cancel: bool,
}
/// Serializes a JSON-text column as the JSON it holds, so the wire keeps its arrays.
fn json_text<S: serde::Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize;
    serde_json::from_str::<serde_json::Value>(text)
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}
