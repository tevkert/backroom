//! The approvals table and the shapes of an action request: the request, the stored approval, its
//! receipt and the outcome.

use super::*;

/// The approvals table.
pub const TABLE: &str = "backroom_approvals";

/// The most targets one action call may name.
pub const MAX_TARGETS: usize = 100;

/// An approval's lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "An approval's lifecycle state (`backroom::approvals::ApprovalStatus`). `executing` is never\nseen outside its transaction."
    )
)]
#[non_exhaustive]
pub enum ApprovalStatus {
    /// Awaiting a decision.
    Pending,
    /// Claimed by an approver; never visible outside the executing transaction.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Claimed by an approver."))]
    Executing,
    /// Approved and executed.
    Executed,
    /// Approved and handed off to a run (`run_id`), which executes it.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Approved and handed off to a run.")
    )]
    Approved,
    /// Rejected by an approver, or denied on re-verification.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Rejected, or denied on re-verification.")
    )]
    Rejected,
    /// Not decided before `expires_at`.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Not decided in time."))]
    Expired,
    /// The targets changed after the request.
    Stale,
    /// Taken back by its requester, or by the person a delegated requester acts for, before anyone
    /// decided.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Taken back before anyone decided.")
    )]
    Withdrawn,
    /// Approved, but the action failed (its writes rolled back).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Approved, but the action failed.")
    )]
    Failed,
}

impl ApprovalStatus {
    /// The stored value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Executing => "executing",
            Self::Executed => "executed",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Stale => "stale",
            Self::Withdrawn => "withdrawn",
            Self::Failed => "failed",
        }
    }

    /// Parses a stored value.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => Self::Pending,
            "executing" => Self::Executing,
            "executed" => Self::Executed,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "expired" => Self::Expired,
            "stale" => Self::Stale,
            "withdrawn" => Self::Withdrawn,
            "failed" => Self::Failed,
            _ => return None,
        })
    }
}

impl fmt::Display for ApprovalStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A stored approval.
#[model(table = "backroom_approvals")]
#[derive(PartialEq)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
// Flattened into `ApprovalView`, which names the schema.
#[non_exhaustive]
pub struct Approval {
    /// ID.
    pub id: String,
    /// The requester's idempotency key.
    pub idempotency_key: String,
    /// `sha256(canonical_json({ resource_slug, target_ids, input }))`. Never serialized: with the
    /// slug and input beside it, it would give away target IDs a viewer may not read.
    #[serde(skip_serializing)]
    pub request_hash: String,
    /// Resource.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The resource."))]
    pub resource_slug: String,
    /// Action.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The action."))]
    pub action_name: String,
    /// The action's side effect.
    pub side_effect: SideEffect,
    /// Targets.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The targets the viewer may see (at most 100).")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub target_ids: Json<Vec<String>>,
    /// `sha256(canonical_json(unprojected target rows))` at request time (decimals in a canonical
    /// spelling). It covers columns the viewer may not read, so it is never serialized.
    #[serde(skip_serializing)]
    pub target_etag: String,
    /// The frozen input.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The frozen input, as the action declared it.")
    )]
    pub input: Value,
    /// A safe preview: redacted targets and the input.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            description = "A redacted preview of the targets and the input.",
            with = "Option<crate::wire::oversight::DiffPreview>"
        )
    )]
    pub diff_preview: Option<Value>,
    /// Roles that may decide.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The roles that may decide."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub approver_roles: Json<Vec<String>>,
    /// State.
    pub status: ApprovalStatus,
    /// Requester.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The requester."))]
    pub requested_by_id: String,
    /// Requester kind.
    pub requested_by_kind: ActorKind,
    /// Requester roles at request time.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The requester's roles when it asked.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub requested_roles: Json<Vec<String>>,
    /// Requester token, for token callers.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The requester's token."))]
    pub requested_token_id: Option<String>,
    /// The approver (set when executed, failed, stale, or denied on re-verification).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The approver."))]
    pub approved_by_id: Option<String>,
    /// Why it was rejected, denied, or failed.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Why it was rejected, denied or failed.")
    )]
    pub decision_reason: Option<String>,
    /// The action's result.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The stored result, as this viewer may see it.")
    )]
    pub result: Option<Value>,
    /// Deadline for a decision.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The decision deadline."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub expires_at: Timestamp,
    /// When it reached a terminal state.
    #[cfg_attr(feature = "wire-contract", schemars(description = "When it ended."))]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<crate::IsoTimestamp>"))]
    pub decided_at: Option<Timestamp>,
    /// When it was requested.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub created_at: Timestamp,
    /// The run an approved request handed off to (`approved`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The run it handed off to."))]
    pub run_id: Option<String>,
    /// The frozen list query of an "all matching" request, as JSON text. Never serialized raw:
    /// views show it only to viewers who may list it.
    #[serde(skip_serializing)]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The frozen list query of an \"all matching\" request, for viewers who may list it.")
    )]
    pub target_query: Option<String>,
    /// The surface the request arrived through (`None` for requests made by an older release, which are
    /// decided as `System`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The surface it arrived through."))]
    pub surface: Option<Surface>,
    /// The request's trace ID.
    pub trace_id: Option<String>,
    /// Per-target row hashes at request time (JSON text), for freshness checks of large target
    /// sets. Like `target_etag`, never serialized.
    #[serde(skip_serializing)]
    pub target_hashes_json: Option<String>,
    /// The requester's resolved language, restored when the request runs (`None`
    /// from an older release: English). Never serialized.
    #[serde(skip_serializing)]
    pub locale: Option<String>,
    /// The requester's tenant (`None`: a platform request, or one made before
    /// tenancy). Never serialized.
    #[serde(skip_serializing)]
    pub tenant: Option<String>,
    /// The person a delegated requester acts for (`null`: an undelegated requester).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The person a delegated requester acts for.")
    )]
    pub on_behalf_of: Option<String>,
    /// The panel the request was made in. Never serialized.
    #[serde(skip_serializing)]
    pub panel: String,
    /// The person who confirms a self-confirmation request (`null`: an org request).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The person who confirms a self-confirmation request.")
    )]
    pub confirm_by_id: Option<String>,
    /// What the action did when it was requested (JSON text): deciding compares it with what it
    /// does now. `None` for a request made before it was stored. Never serialized.
    #[serde(skip_serializing)]
    pub contract_json: Option<String>,
    /// Why the requester asks, in their own words (`null`: they gave no reason).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Why the requester asks, in their own words.")
    )]
    pub request_reason: Option<String>,
}

/// The filter part of a list request (`{ q, filters, view, inputs }`, no sort, page or
/// `trashed`): the records an "all matching" action runs on. `filters` takes the shape of MCP
/// `{slug}_list`'s `filters` (an object of operators per field; a non-object value is a named
/// filter's input), and `inputs` named-filter inputs as typed JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "The frozen list query of an \"all matching\" request (`backroom::approvals::TargetQuery`). Each\nkey is left out when unset."
    )
)]
#[cfg_attr(feature = "wire-contract", schemars(transform = crate::wire::as_reply))]
#[non_exhaustive]
pub struct TargetQuery {
    /// The search term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub q: Option<String>,
    /// Filter conditions, as MCP `{slug}_list` takes them.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub filters: serde_json::Map<String, Value>,
    /// A preset view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub view: Option<String>,
    /// Named-filter inputs.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub inputs: serde_json::Map<String, Value>,
}

impl TargetQuery {
    /// The list request this query is, for the list's own validation (`422` for malformed
    /// `filters`). `filters` reads as MCP `{slug}_list` reads it (a non-object value is a named
    /// filter's typed input); as in a list URL, a `null` operator also takes `"true"` / `"false"`
    /// text, and a text value in `inputs` is a named filter's `filter[name]=…`.
    pub(crate) fn list_request(&self) -> BackroomResult<enforce::ListRequest> {
        let filters = Value::Object(self.filters.clone());
        let (mut conditions, mut inputs) = crate::tools::parse_filters(Some(&filters))?;
        for condition in &mut conditions {
            if condition.op.as_deref() == Some("null") {
                match condition.value.as_str() {
                    Some("true" | "1") => condition.value = Value::Bool(true),
                    Some("false" | "0") => condition.value = Value::Bool(false),
                    _ => {}
                }
            }
        }
        for (name, value) in &self.inputs {
            match value {
                Value::String(_) => conditions.push(enforce::Condition {
                    field: name.clone(),
                    op: Some("eq".to_owned()),
                    value: value.clone(),
                    explicit_op: false,
                }),
                other => inputs.push((name.clone(), other.clone())),
            }
        }
        Ok(enforce::ListRequest {
            search: self.q.clone(),
            conditions,
            inputs,
            view: self.view.clone(),
            ..enforce::ListRequest::default()
        })
    }
}

/// A request to run an action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionRequest {
    /// The records to act on. Keys come as strings or as the integers a list answers (`ids` is
    /// another name for it).
    #[serde(default, alias = "ids", deserialize_with = "record_keys")]
    pub target_ids: Vec<String>,
    /// The action input (validated against its canonical schema).
    #[serde(default = "empty_object")]
    pub input: Value,
    /// Makes approval requests idempotent per requester and action. Generated when absent.
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// `@restore` on one target only: restore it only while it is still in the trash of the one
    /// deletion this opaque marker names (the `Backroom-Trashed-At` a soft `DELETE` answered),
    /// else `409 record_changed`. The SPA's Undo sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_trashed_at: Option<String>,
    /// Every record matching this list query, instead of `target_ids`, for actions that run on
    /// all matching records (`max_targets` above 100). Refused (`422`) by every other action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_query: Option<TargetQuery>,
    /// The `version` of each target the caller read (`GET` or a list's `versions`), by key: the
    /// action refuses (`409 stale_context`) when one changed since. Only with `target_ids`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub expected_versions: BTreeMap<String, String>,
    /// Why you ask, for whoever approves the request: at most 2,000 characters. Kept with a request
    /// that waits, and only there: a call that runs at once doesn't store it. It isn't part of what
    /// an `idempotency_key` compares, so a repeat keeps the first request's reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ActionRequest {
    /// A request on the records `ids`, with an empty input.
    pub fn targets<S: Into<String>>(ids: impl IntoIterator<Item = S>) -> Self {
        Self {
            target_ids: ids.into_iter().map(Into::into).collect(),
            ..Self::standalone()
        }
    }

    /// A request on every row `query` matches, with an empty input.
    pub fn query(query: TargetQuery) -> Self {
        Self {
            target_query: Some(query),
            ..Self::standalone()
        }
    }

    /// A request on no record (a standalone action), with an empty input.
    pub fn standalone() -> Self {
        Self {
            target_ids: Vec::new(),
            input: empty_object(),
            idempotency_key: None,
            if_trashed_at: None,
            target_query: None,
            expected_versions: BTreeMap::new(),
            reason: None,
        }
    }

    /// The action's input.
    #[must_use]
    pub fn input(mut self, input: Value) -> Self {
        self.input = input;
        self
    }

    /// The key that makes an approval request idempotent per requester and action.
    #[must_use]
    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    /// For `@restore` on one target: restores it only while it is still in the trash of the
    /// deletion this marker names (the `Backroom-Trashed-At` a soft `DELETE` answered).
    #[must_use]
    pub fn if_trashed_at(mut self, at: impl Into<String>) -> Self {
        self.if_trashed_at = Some(at.into());
        self
    }

    /// The `version` of target `id` the caller read: the action refuses with `409 stale_context`
    /// (and runs nothing) when the record changed since.
    #[must_use]
    pub fn expecting(mut self, id: impl Into<String>, version: impl Into<String>) -> Self {
        self.expected_versions.insert(id.into(), version.into());
        self
    }

    /// Why you ask, shown to whoever approves the request (see [`reason`](Self::reason)).
    #[must_use]
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// The request a JSON body or a tool call holds.
    ///
    /// # Errors
    ///
    /// `422`, on `reason` when that isn't text.
    pub(crate) fn from_body(body: serde_json::Map<String, Value>) -> BackroomResult<Self> {
        sent_reason(&body)?;
        serde_json::from_value(Value::Object(body))
            .map_err(|error| BackroomError::invalid(format!("Invalid action request: {error}")))
    }
}

/// The most characters a request's reason holds.
pub(crate) const MAX_REASON_CHARS: usize = 2_000;

/// The `reason` member of `body` as it was sent (`null` is none).
///
/// # Errors
///
/// `422` on `reason` when it isn't text.
pub(crate) fn sent_reason(body: &serde_json::Map<String, Value>) -> BackroomResult<Option<String>> {
    match body.get("reason") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(reason)) => Ok(Some(reason.clone())),
        Some(_) => Err(BackroomError::invalid_field("reason", msg!("rule.shape.text"))),
    }
}

/// `reason` as it is stored: trimmed, blank meaning none.
///
/// # Errors
///
/// `422` on `reason` past [`MAX_REASON_CHARS`]: the requester is there to shorten it, so it is never
/// cut.
pub(crate) fn checked_reason(reason: Option<&str>) -> BackroomResult<Option<String>> {
    // PostgreSQL stores no NUL in text.
    let reason = reason.map(|reason| reason.replace('\0', "")).unwrap_or_default();
    let reason = reason.trim();
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(BackroomError::invalid_field(
            "reason",
            msg!("rule.max_length", count = MAX_REASON_CHARS),
        ));
    }
    Ok((!reason.is_empty()).then(|| reason.to_owned()))
}

fn empty_object() -> Value {
    json!({})
}

/// Record keys as strings, each sent as a string or an integer.
fn record_keys<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Key {
        Text(String),
        Number(serde_json::Number),
    }
    let keys = Option::<Vec<Key>>::deserialize(deserializer)
        .map_err(|_| serde::de::Error::custom("`target_ids` must be a list of record keys (strings or integers)"))?;
    keys.unwrap_or_default()
        .into_iter()
        .map(|key| match key {
            Key::Text(text) => Ok(text),
            Key::Number(number) if number.is_i64() || number.is_u64() => Ok(number.to_string()),
            Key::Number(number) => Err(serde::de::Error::custom(format!(
                "`{number}` isn't a record key: send strings or integers"
            ))),
        })
        .collect()
}

impl Default for ActionRequest {
    fn default() -> Self {
        Self {
            target_ids: Vec::new(),
            input: empty_object(),
            idempotency_key: None,
            if_trashed_at: None,
            target_query: None,
            expected_versions: BTreeMap::new(),
            reason: None,
        }
    }
}

/// The typed receipt for an action awaiting approval (HTTP `202`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "The receipt of a request that waits for an approval or a confirmation (HTTP `202`,\n`backroom::approvals::ApprovalReceipt`)."
    )
)]
#[non_exhaustive]
pub struct ApprovalReceipt {
    /// `pending_approval` for a pending request, otherwise the approval's current status.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "crate::wire::records::ApprovalReceiptStatus")
    )]
    pub status: String,
    /// The approval ID.
    pub approval_id: String,
    /// The decision deadline.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub expires_at: Timestamp,
    /// The person who confirms it (`user:42`), for a confirmation request; `None` for
    /// an org request.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The person who confirms it, for a confirmation request.")
    )]
    pub confirm_by: Option<String>,
    /// Who decides an org request: anyone holding one of these roles (empty for a confirmation
    /// request, which `confirm_by` names), so the requester learns it without reading the
    /// approval.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The roles whose holders decide an org request (empty for a confirmation request).")
    )]
    pub approver_roles: Vec<String>,
    /// The run an approved queued request handed off to (`approved`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The run an approved queued request handed off to.")
    )]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub run_id: Option<String>,
    /// That run as the caller may see it, when a replay answers the receipt.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::runs::RunView"))]
    pub run: Option<Box<crate::runs::RunView>>,
}

impl ApprovalReceipt {
    pub(super) fn of(approval: &Approval) -> Self {
        Self {
            status: match approval.status {
                ApprovalStatus::Pending => "pending_approval".into(),
                other => other.as_str().into(),
            },
            approval_id: approval.id.clone(),
            expires_at: approval.expires_at,
            confirm_by: approval.confirm_by_id.clone(),
            approver_roles: approval.approver_roles.0.clone(),
            run_id: approval.run_id.clone(),
            run: None,
        }
    }
}

/// What running an action produced. Serializes as `{"status":"completed","result":…}` or as the
/// receipt itself (an approval's or a run's, whose `status` is the only one).
///
/// Not `Clone` or `PartialEq`: a completed outcome may carry a [`Secret`](crate::Secret).
#[derive(Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "built once per call and serialized right away; boxing would only change the public shape"
)]
#[non_exhaustive]
pub enum ActionOutcome {
    /// The action ran (HTTP `200`).
    Completed {
        /// What it reported (`visit` already checked for the caller).
        response: ActionResponse,
    },
    /// The action awaits approval (HTTP `202`).
    PendingApproval(ApprovalReceipt),
    /// The action was queued as a run (HTTP `202`).
    Queued(crate::runs::RunReceipt),
}

impl Serialize for ActionOutcome {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use crate::wire::actions::{Completed, OutcomeWire};

        match self {
            Self::Completed { response } => OutcomeWire::Completed(Completed::of(response)),
            Self::PendingApproval(receipt) => OutcomeWire::PendingApproval(receipt),
            Self::Queued(receipt) => OutcomeWire::Queued(receipt),
        }
        .serialize(serializer)
    }
}

/// Whether `outcome` carries a secret (its reply must not be cached).
pub fn reveals_secret(outcome: &ActionOutcome) -> bool {
    matches!(outcome, ActionOutcome::Completed { response } if response.reveal.is_some())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn outcomes_serialize_a_single_status() {
        let receipt = ApprovalReceipt {
            status: "executed".into(),
            approval_id: "a1".into(),
            expires_at: "2026-12-01T00:00:00Z".parse().unwrap(),
            confirm_by: None,
            approver_roles: vec!["admin".into()],
            run_id: None,
            run: None,
        };
        let pending = serde_json::to_string(&ActionOutcome::PendingApproval(receipt)).unwrap();
        assert_eq!(pending.matches("\"status\"").count(), 1, "{pending}");
        assert!(pending.contains("\"status\":\"executed\""));
        assert!(pending.contains("\"approver_roles\":[\"admin\"]"), "{pending}");
        let done = serde_json::to_value(ActionOutcome::Completed {
            response: json!(1).into(),
        })
        .unwrap();
        assert_eq!(
            done,
            json!({ "status": "completed", "result": 1, "message": null, "tone": "positive", "visit": null, "download": null, "open": null, "view": null })
        );
        assert_eq!(ActionRequest::default().input, json!({}));
    }
}
