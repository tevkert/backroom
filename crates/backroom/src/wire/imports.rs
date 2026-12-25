//! What an import stores as its runs' results: the check's report and the commit's summary
//! (`result.data` of an `@import_check` / `@import` run), and their parts. Each holds counts, file
//! metadata and redacted samples only (cells of fields the requester may read).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::runs::TargetOutcomes;

/// The imported file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ImportFile {
    /// The client's name for it.
    pub name: String,
    /// Bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, in lowercase hex.
    pub sha256: String,
}

impl ImportFile {
    /// A file named `name` of `size` bytes with hash `sha256`.
    pub fn new(name: impl Into<String>, size: u64, sha256: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            size,
            sha256: sha256.into(),
        }
    }
}

/// A column the import didn't write, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IgnoredColumn {
    /// The header (or JSONL key).
    pub column: String,
    /// Why it was ignored.
    pub reason: IgnoredReason,
}

/// Why a column was ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IgnoredReason {
    /// An export's own sidecar column, or an errors file's.
    Sidecar,
    /// The key column of a create, every cell empty.
    Key,
    /// `_version` in a create.
    Version,
    /// A field the requester can read but not write in this mode.
    ReadOnly,
}

/// What a row error is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ImportErrorCode {
    /// The record isn't well-formed CSV or JSON.
    Parse,
    /// A value the field can't take.
    Invalid,
    /// A required value is missing (an empty match cell included).
    Required,
    /// No record the requester may update matches.
    NotFound,
    /// More than one record matches.
    Ambiguous,
    /// Another record already holds the unique value.
    Exists,
    /// The record changed since the version the row sent.
    RecordChanged,
    /// The requester may not write it.
    Denied,
    /// The resource's `validate` hook refused it.
    Validate,
    /// A related record is missing or can't be linked.
    Relation,
    /// A cell or the record is too long.
    TooLong,
}

impl ImportErrorCode {
    /// The code as the wire spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Invalid => "invalid",
            Self::Required => "required",
            Self::NotFound => "not_found",
            Self::Ambiguous => "ambiguous",
            Self::Exists => "exists",
            Self::RecordChanged => "record_changed",
            Self::Denied => "denied",
            Self::Validate => "validate",
            Self::Relation => "relation",
            Self::TooLong => "too_long",
        }
    }

    /// Whether the row reached the store write and failed there (the rest are refused before it).
    pub(crate) const fn reached_write(self) -> bool {
        matches!(self, Self::Validate | Self::Relation)
    }
}

/// One row the import refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportRowError {
    /// The 1-based data record.
    pub row: u64,
    /// The 1-based physical line the record starts on (the header counts).
    pub line: u64,
    /// The field, or `null` for a whole-row error.
    pub field: Option<String>,
    /// What went wrong.
    pub code: ImportErrorCode,
    /// The message the single-record API shows this requester.
    pub message: String,
}

/// One planned change of a sampled row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportFieldChange {
    /// The field.
    pub field: String,
    /// The stored value (absent on a create, or when the requester may not read it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub before: Option<Value>,
    /// The value the row writes (`null` when redacted).
    #[cfg_attr(feature = "wire-contract", schemars(with = "Value"))]
    pub after: Value,
}

/// Whether a sampled row creates or updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ImportRowOp {
    /// A new record.
    Create,
    /// An existing record.
    Update,
}

/// One row the check would write, with its planned changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportRowChange {
    /// The 1-based data record.
    pub row: u64,
    /// The physical line it starts on.
    pub line: u64,
    /// Create or update.
    pub op: ImportRowOp,
    /// The matched record's key (update only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The changes, at most 32.
    pub changes: Vec<ImportFieldChange>,
    /// How many changed fields the requester may not read.
    pub changes_hidden: u64,
}

/// Whether committing the check needs an approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportApproval {
    /// Whether a commit of this check waits for approval (`write_bound > above`).
    pub required: bool,
    /// The declared row count above which an approval is needed (`null`: never).
    pub above: Option<u64>,
    /// Who approves.
    pub roles: Vec<String>,
}

/// The import's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImportFormat {
    /// RFC 4180 CSV with a header.
    Csv,
    /// One JSON object per line.
    Jsonl,
}

impl ImportFormat {
    /// The format as the wire spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
        }
    }
}

/// How an import matches its rows to records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImportMode {
    /// Every row creates a record.
    Create,
    /// Every row updates the record it matches.
    Update,
    /// A row updates the record it matches, or creates one.
    Upsert,
}

impl ImportMode {
    /// The mode as the wire spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Upsert => "upsert",
        }
    }
}

/// A readable input column and its destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportMapping {
    /// Submitted header or JSONL key.
    pub header: String,
    /// Destination field.
    pub field: String,
    /// Related column, for a lookup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
}

/// A lookup used by a pending import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportLookup {
    /// Destination field.
    pub field: String,
    /// Related column.
    pub lookup: String,
}

/// What a check found (`result.data` of a succeeded `@import_check` run).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportReport {
    /// Readable header bindings in encounter order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mappings: Vec<ImportMapping>,
    /// More mappings than fit in the report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mappings_truncated: Option<bool>,
    /// `"import_check"`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "ReportKind"))]
    pub kind: String,
    /// The file's format.
    pub format: ImportFormat,
    /// The mode.
    pub mode: ImportMode,
    /// The field rows are matched on (`null` in create mode).
    pub match_on: Option<String>,
    /// The file.
    pub file: ImportFile,
    /// Data records.
    pub rows: u64,
    /// Rows that would create a record.
    pub would_create: u64,
    /// Rows that would update a record.
    pub would_update: u64,
    /// Rows equal to the stored record.
    pub unchanged: u64,
    /// Rows refused.
    pub invalid: u64,
    /// `would_create + would_update`.
    pub would_write: u64,
    /// Of `invalid`: the rows the file alone refuses.
    pub codec_errors: u64,
    /// `rows − codec_errors`: what the approval gate counts.
    pub write_bound: u64,
    /// The fields the import writes, in the file's order.
    pub columns: Vec<String>,
    /// The columns it doesn't, with why.
    pub ignored_columns: Vec<IgnoredColumn>,
    /// The first refused rows (at most 20).
    pub sample_errors: Vec<ImportRowError>,
    /// The first rows that would write (at most 20).
    pub sample_changes: Vec<ImportRowChange>,
    /// Whether samples were dropped to keep the stored result small.
    pub samples_truncated: bool,
    /// Whether an errors file was stored.
    pub errors_file: bool,
    /// Whether the errors file stopped at the panel's artifact size.
    pub errors_truncated: bool,
    /// `"not_run"`: the check doesn't run the `validate` hook.
    #[cfg_attr(feature = "wire-contract", schemars(with = "NotRun"))]
    pub validate_hook: String,
    /// Whether a commit needs approval.
    pub approval: ImportApproval,
    /// When the check can no longer be committed.
    pub commit_by: String,
    /// Of `columns`, the ones each operation writes. The declaration names some fields for one
    /// operation only, so in upsert mode a created row and an updated row may write different
    /// columns. A commit ends stale when its declaration would write either list differently.
    /// Missing from a check stored before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writes: Option<ImportWrites>,
}

/// The columns a check's created rows and updated rows write.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportWrites {
    /// The columns a created row writes (empty in update mode).
    pub create: Vec<String>,
    /// The columns an updated row writes (empty in create mode). The key and the match column
    /// aren't listed: an update only reads them.
    pub update: Vec<String>,
}

/// Why a commit stopped early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImportStop {
    /// More row errors than `max_errors`.
    MaxErrors,
    /// More denied rows than `max_denied`.
    MaxDenied,
    /// It would have written more rows than were allowed or approved.
    NeedsApproval,
    /// It was cancelled.
    Cancelled,
    /// The requester may no longer import.
    Unauthorized,
    /// The database stayed busy.
    Busy,
    /// A chunk's commit failed, so whether it committed is unknown.
    OutcomeUnknown,
    /// The file changed since the check.
    Stale,
}

impl ImportStop {
    /// The stop as the wire spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MaxErrors => "max_errors",
            Self::MaxDenied => "max_denied",
            Self::NeedsApproval => "needs_approval",
            Self::Cancelled => "cancelled",
            Self::Unauthorized => "unauthorized",
            Self::Busy => "busy",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Stale => "stale",
        }
    }
}

/// How the `after_import` hook went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AfterImport {
    /// It ran and returned `Ok`.
    Ok,
    /// It returned an error.
    Failed,
    /// It ran past its time bound.
    TimedOut,
    /// It didn't run (none declared, or the run stopped where it never runs).
    #[default]
    NotRun,
}

/// What a commit did (`result.data` of an `@import` run that reached its body), and what an
/// `after_import` hook receives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ImportSummary {
    /// `"import"`.
    #[cfg_attr(feature = "wire-contract", schemars(with = "SummaryKind"))]
    pub kind: String,
    /// The check run it committed.
    pub check: String,
    /// The file's format.
    pub format: ImportFormat,
    /// The mode.
    pub mode: ImportMode,
    /// The field rows were matched on (`null` in create mode).
    pub match_on: Option<String>,
    /// The file.
    pub file: ImportFile,
    /// Data records.
    pub rows: u64,
    /// Records created.
    pub created: u64,
    /// Records updated.
    pub updated: u64,
    /// Rows equal to the stored record, not written.
    pub unchanged: u64,
    /// Rows refused before their write.
    pub rejected: u64,
    /// Rows that failed at their write.
    pub failed: u64,
    /// Rows never reached (after a stop).
    pub not_attempted: u64,
    /// Of the refused rows: the denied ones.
    pub denied: u64,
    /// The most rows the commit could write (the check's bound, or the approved one).
    pub allowed_writes: u64,
    /// Each row's outcome, ids `row:<n>`, lists capped at 100.
    pub outcomes: TargetOutcomes,
    /// Why it stopped early, or `null`.
    pub stopped: Option<ImportStop>,
    /// Whether an errors file was stored.
    pub errors_file: bool,
    /// `"unavailable"` when the errors file couldn't be stored.
    #[cfg_attr(feature = "wire-contract", schemars(with = "Option<Unavailable>"))]
    pub errors_file_error: Option<String>,
    /// Whether the errors file stopped at the panel's artifact size.
    pub errors_truncated: bool,
    /// How the `after_import` hook went.
    pub after_import: AfterImport,
}

impl ImportSummary {
    /// The summary of a commit of check run `check`, with every count zero: for testing an
    /// `after_import` hook. Set the counts it reads.
    pub fn new(check: impl Into<String>, format: ImportFormat, mode: ImportMode) -> Self {
        Self {
            kind: "import".to_owned(),
            check: check.into(),
            format,
            mode,
            match_on: None,
            file: ImportFile::default(),
            rows: 0,
            created: 0,
            updated: 0,
            unchanged: 0,
            rejected: 0,
            failed: 0,
            not_attempted: 0,
            denied: 0,
            allowed_writes: 0,
            outcomes: TargetOutcomes::default(),
            stopped: None,
            errors_file: false,
            errors_file_error: None,
            errors_truncated: false,
            after_import: AfterImport::NotRun,
        }
    }
}

/// What an approver sees of an `@import` request: counts, columns and the file, never a row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ImportPreview {
    /// The related columns used for this file, without their values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lookups: Vec<ImportLookup>,
    /// The check run.
    pub check: String,
    /// The mode.
    pub mode: ImportMode,
    /// The format.
    pub format: ImportFormat,
    /// The field rows are matched on.
    pub match_on: Option<String>,
    /// The file.
    pub file: ImportFile,
    /// The fields it writes.
    pub columns: Vec<String>,
    /// Data records.
    pub rows: u64,
    /// Rows the check found it would write.
    pub would_write: u64,
    /// The most rows the commit may write: what is approved.
    pub write_bound: u64,
    /// Rows the check refused.
    pub invalid: u64,
}

#[cfg(feature = "wire-contract")]
mod constants {
    macro_rules! constant {
        ($name:ident, $value:literal) => {
            #[doc = concat!("`\"", $value, "\"`.")]
            pub struct $name;

            impl schemars::JsonSchema for $name {
                fn inline_schema() -> bool {
                    true
                }

                fn schema_name() -> std::borrow::Cow<'static, str> {
                    stringify!($name).into()
                }

                fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                    schemars::json_schema!({ "type": "string", "const": $value })
                }
            }
        };
    }

    constant!(ReportKind, "import_check");
    constant!(SummaryKind, "import");
    constant!(NotRun, "not_run");
    constant!(Unavailable, "unavailable");
}
#[cfg(feature = "wire-contract")]
use constants::{NotRun, ReportKind, SummaryKind, Unavailable};
