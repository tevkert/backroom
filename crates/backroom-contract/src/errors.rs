//! The error replies: backroom's envelope and its variants, and laravel's own.

use schemars::JsonSchema;

pub use backroom::__wire::errors::{
    ErrorDetail, ErrorEnvelope, IdentityChangedDetail, IdentityChangedEnvelope, MessageRef, OAuthBadRequest,
    OAuthBadRequestDetail, OAuthRefusal, Params, PathProblem, UploadTooLarge, UploadTooLargeDetail, WithheldReveal,
};
pub use backroom::fields::PathSegment;

/// `409 already_ran`: the envelope, plus the first run's secret without its value and how that
/// run ended.
pub type AlreadyRanEnvelope = backroom::__wire::errors::AlreadyRanEnvelope<'static>;

/// laravel's own JSON error (`laravel::http` error rendering): a CSRF `403`, a wrong method's
/// `405`, an upload limit's `413`, a throttle's `429`, a panic's `500`, a timeout's `503`. In debug
/// mode a server error adds the error's type, where it was raised, and its causes.
#[derive(JsonSchema)]
pub struct LaravelError {
    /// The message.
    pub message: String,
    /// The error's type name (debug mode, server errors).
    #[serde(skip_serializing_if = "crate::omitted")]
    pub error: String,
    /// The source file it was raised in (debug mode, server errors).
    #[serde(skip_serializing_if = "crate::omitted")]
    pub file: String,
    /// The line it was raised on (debug mode, server errors).
    #[serde(skip_serializing_if = "crate::omitted")]
    pub line: u32,
    /// The messages of its causes (debug mode, server errors).
    #[serde(skip_serializing_if = "crate::omitted")]
    pub causes: Vec<String>,
}
