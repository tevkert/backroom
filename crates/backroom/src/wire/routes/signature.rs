//! Request vocabulary shared by the advertised operations. Paths supply their string
//! parameters. Every other parameter is declared here, including aliases.

use super::{ERRORS, Reply};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    Evaluate,
    Create,
    Update,
    Section,
    Reorder,
    Action,
    Decision,
    Delete,
    Notification,
    Upload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Media {
    Json,
    Csv,
    Binary,
    Image,
    Download,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Text,
    Integer,
    Flag,
    Cursor,
    CsvList,
    Filters,
    Map,
    Choices(&'static [&'static str]),
    Version,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Param {
    pub name: &'static str,
    pub location: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub description: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Signature {
    pub parameters: &'static [Param],
    pub body: Option<Body>,
    pub success: Media,
    pub errors: &'static [(&'static str, Reply)],
}

pub(super) const fn document(parameters: &'static [Param], body: Option<Body>, success: Media) -> Option<Signature> {
    Some(Signature {
        parameters,
        body,
        success,
        errors: ERRORS,
    })
}

const fn query(name: &'static str, kind: Kind, description: &'static str) -> Param {
    Param {
        name,
        kind,
        description,
        location: "query",
        required: false,
    }
}
const fn text(name: &'static str) -> Param {
    query(name, Kind::Text, name)
}
const fn header(name: &'static str, kind: Kind, description: &'static str) -> Param {
    Param {
        location: "header",
        ..query(name, kind, description)
    }
}
use Kind::*;
const ETAG: Param = header("If-None-Match", Text, "Return 304 when the cached tag matches.");
const IF_MATCH: Param = header(
    "If-Match",
    Version,
    "One quoted or bare record version. Omit or send * for an unconditional write.",
);
const PAGE: Param = query("page", Integer, "One-based page number.");
const SIZE: Param = query("per_page", Integer, "Rows per page.");
const Q: Param = query("q", Text, "Search text.");
const SEARCH: Param = query("search", Text, "Alias of q.");
const SORT: Param = query("sort", Text, "Column, prefixed with - for descending order.");
const FIELDS: Param = query("fields", CsvList, "Comma-separated field names.");
const FILTER: Param = query(
    "filter",
    Filters,
    "Repeat bracket keys for multiple conditions, including filter[field][op].",
);
const BOARD: Param = query("filter", Map, "Board filters. Repeat filter[name] for multiple values.");
const TRASH: Param = query(
    "trashed",
    Choices(&["with", "only"]),
    "Include or select only deleted records where permitted.",
);
const VIEW: Param = text("view");
const RANGE: Param = text("range");
const IDS: Param = query("ids", CsvList, "Comma-separated item ids.");
const FRESH: Param = query("fresh", Choices(&["1"]), "Send once to request fresh data.");
const FORMAT: Param = query(
    "format",
    Choices(&["json", "csv"]),
    "Ask for CSV on items that support it.",
);
const LIMIT: Param = query("limit", Integer, "Maximum results.");
pub(super) const CACHE: &[Param] = &[ETAG];
const TODAY: Param = header(
    "Backroom-Form-Today",
    Text,
    "Reviewed panel date (YYYY-MM-DD). The server always applies the current day.",
);
pub(super) const FORM: &[Param] = &[TODAY];
pub(super) const CREATE: &[Param] = &[
    TODAY,
    header(
        "Idempotency-Key",
        Text,
        "Identify a create: a retry with the same key and body answers the record it created (1–128 visible ASCII characters).",
    ),
];
pub(super) const EDIT_FORM: &[Param] = &[IF_MATCH, TODAY];
pub(super) const MATCH: &[Param] = &[IF_MATCH];
pub(super) const VERSION: &[Param] = &[
    Param {
        required: true,
        description: "One current section version is required.",
        ..IF_MATCH
    },
    TODAY,
];
pub(super) const DELETE: &[Param] = &[
    IF_MATCH,
    header("Idempotency-Key", Text, "Identify a repeated delete request."),
];
pub(super) const LOOKUP: &[Param] = &[Q, LIMIT];
pub(super) const LIST: &[Param] = &[
    Param {
        description: "One-based page. Never send with cursor, even for page 1.",
        ..PAGE
    },
    SIZE,
    query(
        "cursor",
        Cursor,
        "Opaque next_cursor from the same actor and query. Never send with page. An invalid, conflicting or unavailable cursor returns 422. If has_more is true without next_cursor, continue by page.",
    ),
    SORT,
    Q,
    SEARCH,
    FIELDS,
    query("count", Flag, "Request a total using true, false, 1 or 0."),
    VIEW,
    TRASH,
    query("versions", Flag, "Request row versions using true, false, 1 or 0."),
    query("with", CsvList, "Comma-separated row_actions and summaries."),
    text("group_by"),
    FILTER,
];
const RECORD_TRASH: Param = query("trashed", Choices(&["with"]), "Include a deleted record.");
pub(super) const RECORD: &[Param] = &[
    FIELDS,
    RECORD_TRASH,
    query("with", Choices(&["pending"]), "Include pending requests."),
];
pub(super) const RELATED: &[Param] = &[PAGE, SIZE, SORT, Q, FIELDS, FILTER];
pub(super) const RECORD_BATCH: &[Param] = &[query("names", CsvList, "Comma-separated widget names."), RANGE];
pub(super) const RECORD_SINGLE: &[Param] = &[RANGE, FORMAT, ETAG];
const DOWNLOAD: Param = query("download", Choices(&["1"]), "Force attachment delivery.");
pub(super) const RECORD_FILE: &[Param] = &[DOWNLOAD, RECORD_TRASH, ETAG];
pub(super) const SECTION_FILE: &[Param] = &[DOWNLOAD, ETAG];
pub(super) const PICKER: &[Param] = &[
    Param {
        required: true,
        ..text("field")
    },
    text("purpose"),
    text("id"),
    text("key"),
    query("with", Map, "Parent values as with[parent]."),
    Q,
    LIMIT,
];
pub(super) const SELECTION: &[Param] = &[Q, SEARCH, FILTER, VIEW, TRASH];
pub(super) const VIEWS: &[Param] = &[Q, SEARCH, FILTER, TRASH];
pub(super) const EXPLORE: &[Param] = &[
    text("measure"),
    text("by"),
    text("over"),
    RANGE,
    query("top", Integer, "Maximum groups."),
    Q,
    SEARCH,
    FILTER,
    VIEW,
    TRASH,
    FORMAT,
    ETAG,
];
pub(super) const IMPORT_TEMPLATE: &[Param] = &[Param {
    required: true,
    ..query("mode", Choices(&["create", "update", "upsert"]), "Import mode.")
}];
pub(super) const EXPORT: &[Param] = &[
    query(
        "with_version",
        Choices(&["0", "1"]),
        "Append each row's visible state version for re-import.",
    ),
    Q,
    SEARCH,
    FILTER,
    VIEW,
    TRASH,
    SORT,
    FIELDS,
    query(
        "format",
        Choices(&["csv", "jsonl"]),
        "CSV by default, or newline-delimited JSON.",
    ),
];
pub(super) const BOARD_BATCH: &[Param] = &[IDS, RANGE, BOARD];
pub(super) const BOARD_SINGLE: &[Param] = &[RANGE, BOARD, FRESH, FORMAT, ETAG];
pub(super) const SYNC_BATCH: &[Param] = &[IDS, RANGE, Q, SEARCH, FILTER, VIEW, TRASH];
pub(super) const SYNC_SINGLE: &[Param] = &[RANGE, Q, SEARCH, FILTER, VIEW, TRASH, FRESH, ETAG];
pub(super) const METRICS: &[Param] = &[RANGE, Q, SEARCH, FILTER, VIEW, TRASH];
pub(super) const METRIC: &[Param] = &[RANGE, Q, SEARCH, FILTER, VIEW, TRASH, ETAG];
pub(super) const APPROVALS: &[Param] = &[
    text("status"),
    text("resource"),
    text("record"),
    LIMIT,
    query(
        "view",
        Choices(&["waiting", "history"]),
        "Use page and per_page instead of limit for a view.",
    ),
    PAGE,
    SIZE,
];
pub(super) const RUNS: &[Param] = &[text("scope"), text("status"), text("resource"), PAGE, SIZE];
pub(super) const AUDIT: &[Param] = &[
    text("resource"),
    text("record"),
    text("actor"),
    text("event"),
    text("actor_kind"),
    query("outcome", CsvList, "Comma-separated outcomes."),
    query("surface", CsvList, "Comma-separated surfaces."),
    text("trace"),
    text("token"),
    text("impersonator"),
    text("on_behalf_of"),
    query(
        "impersonated",
        Choices(&["true", "false"]),
        "Filter impersonated calls.",
    ),
    text("from"),
    text("to"),
    PAGE,
    SIZE,
];
