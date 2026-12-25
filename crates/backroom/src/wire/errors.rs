//! The error replies: backroom's envelope and its variants.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::fields::PathSegment;
use crate::i18n::Text;

/// A message's parameters, by name. Any JSON value.
pub type Params = BTreeMap<String, Value>;

/// A keyed message, for the schema (production builds `crate::i18n::MessageRef` directly).
#[cfg(feature = "wire-contract")]
pub use crate::i18n::MessageRef;

/// backroom's error envelope, `{ "error": { .. } }` (`backroom::BackroomError::envelope`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ErrorEnvelope {
    /// The error.
    pub error: ErrorDetail,
}

/// The inside of [`ErrorEnvelope`]. `key` and `params` travel together.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(extend("dependentRequired" = { "key": ["params"] })))]
pub struct ErrorDetail {
    /// The machine-readable code (`not_found`, `validation_failed`, ..).
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub code: &'static str,
    /// The message, in English.
    pub message: String,
    /// The message's catalog key, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub key: Option<&'static str>,
    /// The key's parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Params"))]
    pub params: Option<BTreeMap<&'static str, Value>>,
    /// The field messages, in English, by field name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "BTreeMap<String, Vec<String>>"))]
    pub fields: Option<BTreeMap<String, Vec<Text>>>,
    /// The field messages' keys, index for index (`null` for a message without a key). Present
    /// only when at least one message has a key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "BTreeMap<String, Vec<Option<MessageRef>>>")
    )]
    pub field_keys: Option<Value>,
    /// The nested problems (a `422` with paths into field values).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<PathProblem>"))]
    pub paths: Option<Vec<PathProblem>>,
    /// The request's trace ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub trace_id: Option<String>,
    /// On a `409 record_changed`: the record's version now, which a retry sends once it has read
    /// the record again (absent when the caller can no longer read it).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub current_version: Option<String>,
    /// Current panel date on a day conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub today: Option<String>,
    /// Current projected conditions on a day conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<super::evaluation::ConditionState>"))]
    pub conditions: Option<Vec<super::evaluation::ConditionState>>,
    /// On a `409 stale_context`: the keys the caller sent a version for that changed since.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<String>"))]
    pub stale: Option<Vec<String>>,
    /// On a `403 nothing_runnable`, or a `409 stale_context` of an action that skips what it
    /// can't run: every target the request couldn't run, each with why.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Vec<crate::runs::SkippedTarget>"))]
    pub rejected: Option<Vec<crate::runs::SkippedTarget>>,
    /// On a `429 budget_exceeded` or a `422 budget_cost_exceeds_limit`: the guardrail budget
    /// (`mutations_per_hour`, `targets_per_hour`, `denied_burst`, `action:<resource>.<action>`, or an `owner.`
    /// one).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub budget: Option<String>,
    /// That budget's size.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub limit: Option<u64>,
    /// On a `429 budget_exceeded`: the seconds until a call of the same size fits again.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "u64"))]
    pub retry_after: Option<u64>,
}

/// A problem inside a field's value (`backroom::fields::FieldError`, plus its message's key).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(extend("dependentRequired" = { "key": ["params"] })))]
pub struct PathProblem {
    /// The top-level field.
    pub field: String,
    /// Where inside the field's value (empty: the value itself).
    pub path: Vec<PathSegment>,
    /// What is wrong, in English.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub message: Text,
    /// The message's catalog key, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub key: Option<&'static str>,
    /// The key's parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Params"))]
    pub params: Option<BTreeMap<&'static str, Value>>,
}

/// `409 already_ran`: the envelope, plus the first run's secret without its value and how that
/// run ended (`BackroomError::AlreadyRan`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct AlreadyRanEnvelope<'a> {
    /// The error.
    pub error: ErrorDetail,
    /// The secret the first run showed, without its value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "WithheldReveal"))]
    pub reveal: Option<&'a crate::action::WithheldReveal>,
    /// How the first run ended (`completed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub outcome: Option<&'a str>,
}

/// A secret that isn't shown here (`backroom::action::WithheldReveal`).
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
pub struct WithheldReveal {
    /// The secret's label.
    pub label: String,
    /// Always `true`.
    #[schemars(extend("const" = true))]
    pub withheld: bool,
    /// Why the value isn't shown.
    pub reason: String,
}

/// `409 identity_changed` from the session mount's authentication: the envelope, plus the panel to
/// go back to when the screen was a view that ended (`null` when that panel is gone).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IdentityChangedEnvelope {
    /// The error.
    pub error: IdentityChangedDetail,
}

/// The inside of [`IdentityChangedEnvelope`].
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IdentityChangedDetail {
    /// The envelope's usual keys.
    #[serde(flatten)]
    pub detail: ErrorDetail,
    /// The panel the admin goes back to.
    #[serde(rename = "return", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<String>"))]
    pub back: Option<Option<String>>,
}

/// An OAuth consent refusal (`backroom::oauth::authorize`'s `refused`): the envelope, plus where
/// the page sends the client to say the request was denied.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct OAuthRefusal {
    /// The error.
    pub error: ErrorDetail,
    /// The client's redirect, carrying `error=access_denied`.
    pub cancel_redirect: String,
}

/// OAuth consent's own `400` (`backroom::oauth::authorize`'s `bad_request`): never a redirect.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct OAuthBadRequest {
    /// The error.
    pub error: OAuthBadRequestDetail,
}

/// The inside of [`OAuthBadRequest`].
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(extend("dependentRequired" = { "key": ["params"] })))]
pub struct OAuthBadRequestDetail {
    /// The code (`oauth_invalid_client`, ..).
    pub code: String,
    /// The message, in English.
    pub message: String,
    /// The request's trace ID.
    pub trace_id: String,
    /// The message's catalog key, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub key: Option<&'static str>,
    /// The key's parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Params"))]
    pub params: Option<BTreeMap<&'static str, Value>>,
}

/// The upload route's own `413` for a form past its cap (`backroom::files::upload`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct UploadTooLarge {
    /// The error.
    pub error: UploadTooLargeDetail,
}

/// The inside of [`UploadTooLarge`].
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct UploadTooLargeDetail {
    /// Always `too_large`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String", extend("const" = "too_large")))]
    pub code: &'static str,
    /// The message, in English.
    #[cfg_attr(feature = "wire-contract", schemars(with = "String"))]
    pub message: &'static str,
    /// Always `error.upload_too_large`.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(with = "String", extend("const" = "error.upload_too_large"))
    )]
    pub key: &'static str,
    /// The key's parameters: none.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(extend("maxProperties" = 0, "additionalProperties" = false))
    )]
    pub params: Params,
    /// The request's trace ID.
    pub trace_id: String,
}
