//! Every JSON API route, in one table: its method and path (relative to its mount), the mounts that
//! serve it, the replies it may answer, and whether `GET /schema` advertises it to API clients.
//!
//! The router registers the routes by hand; a test holds the router and this table equal. The
//! schema's `endpoints` list and the wire contract's `x-routes` are both generated from it, so a
//! route is described once.

/// Which mounts serve a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mount {
    /// The session mount (the SPA's) and the bearer mount (tokens).
    Both,
    /// The session mount only.
    Session,
}

/// One reply value, by status.
#[derive(Clone, Copy, Debug)]
pub enum Reply {
    /// One reply type, by its contract name.
    Def(&'static str),
    /// Any of these reply types.
    AnyOf(&'static [&'static str]),
    /// No body.
    Empty,
    /// Any body and any content type (files, artifacts, exports).
    Star,
}

/// Whether `GET /schema` lists a route for API clients.
#[derive(Clone, Copy, Debug)]
pub enum Visibility {
    /// Listed in `endpoints`: what it does, and the query template a client fills in
    /// (`q={query}`), kept apart from the path.
    Advertised {
        /// What the route does, for the caller.
        does: &'static str,
        /// The query template, without its `?`.
        query: Option<&'static str>,
    },
    /// Not listed, and why.
    Internal {
        /// Why API clients don't call it.
        why: &'static str,
    },
}

mod signature;
pub(crate) use signature::*;

/// One route.
#[derive(Clone, Copy, Debug)]
pub struct Route {
    /// `GET`, `POST`, .., or `ANY`.
    pub method: &'static str,
    /// The path as registered, relative to its mount.
    pub path: &'static str,
    /// Which mounts serve it.
    pub mount: Mount,
    /// Its replies, by status or status class (`4xx`); the bundle-wide errors cover the rest.
    pub replies: &'static [(&'static str, Reply)],
    /// Whether the schema advertises it.
    pub visibility: Visibility,
    pub(crate) signature: Option<Signature>,
}

use Reply::{AnyOf, Def, Empty, Star};

/// The replies of an item route (one board item, metric, or widget).
pub const ITEM: &[(&str, Reply)] = &[
    ("200", Def("ItemReply")),
    ("304", Empty),
    ("4xx", ITEM_ERROR),
    ("5xx", ITEM_ERROR),
];

/// An item route's failure: the API's envelope (an unknown item), the item's own error, or
/// laravel's.
const ITEM_ERROR: Reply = AnyOf(&["ErrorEnvelope", "ItemErrorReply", "LaravelError"]);

/// A create's or update's record, or the receipt of a write the actor may no longer read.
const WRITE: Reply = AnyOf(&["WrittenRecord", "SavedWithoutData"]);

/// The defaults of every route, by status class.
pub const ERRORS: &[(&str, Reply)] = &[
    ("4xx", AnyOf(&["ErrorEnvelope", "LaravelError"])),
    ("5xx", AnyOf(&["ErrorEnvelope", "LaravelError"])),
];

/// The consent page's failures: OAuth's own `400`, and a refusal that carries the client's cancel
/// redirect (or a plain envelope when there is nothing to go back to).
const OAUTH_400: (&str, Reply) = ("400", Def("OAuthBadRequest"));
const OAUTH_403: (&str, Reply) = ("403", AnyOf(&["OAuthRefusal", "ErrorEnvelope", "LaravelError"]));

/// The consent page's read: what to ask, or the client's redirect carrying the error of a request
/// that is malformed once its redirect is known to be the client's.
const OAUTH_SHOW: &[(&str, Reply)] = &[("200", AnyOf(&["OAuthConsent", "OAuthRedirect"])), OAUTH_400, OAUTH_403];

/// The person's answer: the client's redirect, with a code or `access_denied`.
const OAUTH_DECIDE: &[(&str, Reply)] = &[("200", Def("OAuthRedirect")), OAUTH_400, OAUTH_403];

const ACTION_RAN: Reply = AnyOf(&["AlreadyRanEnvelope", "ErrorEnvelope"]);

const fn advertised(does: &'static str) -> Visibility {
    Visibility::Advertised { does, query: None }
}

const fn advertised_with(query: &'static str, does: &'static str) -> Visibility {
    Visibility::Advertised {
        does,
        query: Some(query),
    }
}

const fn internal(why: &'static str) -> Visibility {
    Visibility::Internal { why }
}

const fn route(
    method: &'static str,
    path: &'static str,
    mount: Mount,
    replies: &'static [(&'static str, Reply)],
    visibility: Visibility,
    signature: Option<Signature>,
) -> Route {
    Route {
        method,
        path,
        mount,
        replies,
        visibility,
        signature,
    }
}

use Mount::{Both, Session};

const SESSION_ONLY: &str = "session only: the SPA's own";

/// Every JSON API route, in registration order: the session mount's own routes, the routes both
/// mounts share, then the upload route.
pub const ROUTES: &[Route] = &[
    // The session mount's own routes.
    route(
        "POST",
        "/locale",
        Session,
        &[("204", Empty)],
        internal("session only: the SPA's language choice"),
        None,
    ),
    route(
        "POST",
        "/impersonation",
        Session,
        &[("200", AnyOf(&["IdentityReply", "ImpersonationCrossPanel"]))],
        internal("session only: a person acting as another"),
        None,
    ),
    route(
        "DELETE",
        "/impersonation",
        Session,
        &[("200", AnyOf(&["IdentityReply", "IdentityReturn"]))],
        internal("session only: a person acting as another"),
        None,
    ),
    route(
        "GET",
        "/oauth/authorize",
        Session,
        OAUTH_SHOW,
        internal("session only: the OAuth consent page"),
        None,
    ),
    route(
        "POST",
        "/oauth/authorize",
        Session,
        OAUTH_DECIDE,
        internal("session only: the OAuth consent page"),
        None,
    ),
    route(
        "GET",
        "/banner",
        Session,
        &[("200", Def("BannerReply")), ("304", Empty)],
        internal(SESSION_ONLY),
        None,
    ),
    route(
        "POST",
        "/assistant/messages",
        Session,
        // An event stream of `AssistantEvent`s.
        &[("200", Star)],
        internal(SESSION_ONLY),
        None,
    ),
    // The shared API.
    route(
        "GET",
        "/schema",
        Both,
        &[("200", Def("Manifest")), ("304", Empty)],
        advertised("This document, for the caller."),
        document(CACHE, None, Media::Json),
    ),
    route(
        "GET",
        "/schema/index",
        Both,
        &[("200", Def("SchemaIndex")), ("304", Empty)],
        advertised("The names of the resources, pages, actions, views and metrics the caller may use: start here."),
        document(CACHE, None, Media::Json),
    ),
    route(
        "GET",
        "/schema/resources/{slug}",
        Both,
        &[("200", Def("ResourceSchema")), ("304", Empty)],
        advertised("One entry of this document's `resources`."),
        document(CACHE, None, Media::Json),
    ),
    route(
        "GET",
        "/schema/pages/{page}",
        Both,
        &[("200", Def("PageManifest")), ("304", Empty)],
        advertised("One entry of this document's `pages`."),
        document(CACHE, None, Media::Json),
    ),
    route(
        "GET",
        "/search",
        Both,
        &[("200", Def("SearchReply"))],
        advertised_with("q={query}", "Global search across the resources the caller may list."),
        document(LOOKUP, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}",
        Both,
        &[("200", Def("ListReply"))],
        advertised(
            "One page of records (query: filter, sort, q, view, fields, page or cursor (a reply's `next_cursor`), per_page, count, and `trashed` where the resource's `list_query` offers it).",
        ),
        document(LIST, None, Media::Json),
    ),
    route(
        "POST",
        "/resources/{slug}",
        Both,
        &[("201", WRITE)],
        advertised(
            "Create a record (201); the body is the field values. An `Idempotency-Key` header makes a retry answer the record its first request created (`Backroom-Replayed: true`).",
        ),
        document(CREATE, Some(Body::Create), Media::Json),
    ),
    route(
        "POST",
        "/resources/{slug}/evaluate",
        Both,
        &[("200", Def("EvaluationReply"))],
        advertised("Evaluate a partial create draft without writing."),
        document(&[], Some(Body::Evaluate), Media::Json),
    ),
    route(
        "POST",
        "/resources/{slug}/records/{id}/evaluate",
        Both,
        &[("200", Def("EvaluationReply"))],
        advertised("Evaluate a partial edit draft without writing."),
        document(MATCH, Some(Body::Evaluate), Media::Json),
    ),
    route(
        "POST",
        "/resources/{slug}/dry-run",
        Both,
        &[("200", Def("ResourceDryRun"))],
        advertised("A create's checks; nothing is written."),
        document(FORM, Some(Body::Create), Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}",
        Both,
        &[("200", Def("RecordReply"))],
        advertised(
            "One record, with `version` (also its `ETag`). A record in trash is `404` here: list it with `trashed=only`.",
        ),
        document(RECORD, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/duplicate",
        Both,
        &[("200", Def("Draft"))],
        advertised("A copy's proposed values (`data`); create it with `POST /resources/{slug}`."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/relations/{relation}",
        Both,
        &[("200", Def("RelatedPage"))],
        advertised("One page of a record's many relation (query: page, per_page, q, sort, fields)."),
        document(RELATED, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/tabs/{tab}",
        Both,
        &[("200", Def("ListReply"))],
        advertised("A record's related tab (the resource's `related[].tab`)."),
        document(RELATED, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/widgets",
        Both,
        &[("200", Def("ItemsReply"))],
        advertised("A record's widgets (query: names, range); `/widgets/{widget}` reads one."),
        document(RECORD_BATCH, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/widgets/{widget}",
        Both,
        ITEM,
        advertised_with(
            "format={json|csv}",
            "One record widget; `format=csv` downloads a table that has `export_csv`.",
        ),
        document(RECORD_SINGLE, None, Media::Csv),
    ),
    route(
        "GET",
        "/resources/{slug}/records/{id}/files/{field}",
        Both,
        &[("200", Star), ("304", Empty)],
        advertised("A file field's content."),
        document(RECORD_FILE, None, Media::Image),
    ),
    route(
        "PATCH",
        "/resources/{slug}/records/{id}",
        Both,
        &[("200", WRITE)],
        advertised("Change the fields sent (optional `If-Match: \"<version>\"`)."),
        document(EDIT_FORM, Some(Body::Update), Media::Json),
    ),
    route(
        "PATCH",
        "/resources/{slug}/reorder",
        Both,
        &[("200", Def("ReorderReply"))],
        advertised(
            "Move one record of a hand-ordered list: `{\"id\", \"after\"}` or `{\"id\", \"before\"}`, with the moved record's `If-Match: \"<version>\"`.",
        ),
        document(MATCH, Some(Body::Reorder), Media::Json),
    ),
    route(
        "DELETE",
        "/resources/{slug}/records/{id}",
        Both,
        &[("202", Def("ApprovalReceipt")), ("204", Empty)],
        advertised("Delete a record (body: optional `reason`, for a delete its owner confirms)."),
        document(DELETE, Some(Body::Delete), Media::Json),
    ),
    route(
        "PATCH",
        "/resources/{slug}/records/{id}/dry-run",
        Both,
        &[("200", Def("ResourceDryRun"))],
        advertised("An update's or a delete's checks (see `conventions.dry_runs`)."),
        document(EDIT_FORM, Some(Body::Update), Media::Json),
    ),
    route(
        "DELETE",
        "/resources/{slug}/records/{id}/dry-run",
        Both,
        &[("200", Def("ResourceDryRun"))],
        advertised("An update's or a delete's checks (see `conventions.dry_runs`)."),
        document(MATCH, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/options",
        Both,
        &[("200", Def("RelationOptions"))],
        advertised_with(
            "field={field}&purpose={display|create|set|attach|write}&id={id}&with[{parent}]={value}&q={query}",
            "A relation field's options. A field's `x-admin.option_purposes` lists the `purpose` values it takes; `write` (a picker's purpose) is `set` with `id`, else `create`; `with` gives a scoped picker's parent values.",
        ),
        document(PICKER, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/filters/{name}/options",
        Both,
        &[("200", Def("FilterOptions"))],
        advertised("A named filter's options."),
        document(LOOKUP, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/count",
        Both,
        &[("200", Def("CountReply"))],
        advertised("The count of a list query."),
        document(SELECTION, None, Media::Json),
    ),
    // Explore: an item without an item error of its own (every refusal is the API's envelope).
    route(
        "GET",
        "/resources/{slug}/aggregate",
        Both,
        &[("200", Def("ItemReply")), ("304", Empty)],
        advertised(
            "One aggregate over the list's records (query: measure, by, over, range, top, and the list's filter, q, view and trashed; `format=csv` downloads a chart's table). `abilities.explore` lists what the actor may ask; `429` carries `Retry-After`.",
        ),
        document(EXPLORE, None, Media::Csv),
    ),
    route(
        "GET",
        "/resources/{slug}/views",
        Both,
        &[("200", Def("ViewCounts"))],
        advertised("The count of each view (query: the list's filter, q and trashed)."),
        document(VIEWS, None, Media::Json),
    ),
    route(
        "GET",
        "/badges",
        Both,
        &[("200", Def("Badges"))],
        internal("the SPA navigation's counts"),
        None,
    ),
    route(
        "GET",
        "/resources/{slug}/import-template",
        Both,
        &[("200", Star)],
        advertised("CSV import header for an allowed mode."),
        document(IMPORT_TEMPLATE, None, Media::Csv),
    ),
    route(
        "GET",
        "/resources/{slug}/export",
        Both,
        &[("200", Star)],
        advertised("The list as a file (query as the list's)."),
        document(EXPORT, None, Media::Download),
    ),
    route(
        "POST",
        "/resources/{slug}/actions/{action}",
        Both,
        &[
            ("200", AnyOf(&["Completed", "ApprovalReceipt"])),
            ("202", AnyOf(&["ApprovalReceipt", "RunReceipt"])),
            ("409", ACTION_RAN),
        ],
        advertised(
            "Run an action: `{\"target_ids\": [..], \"input\": {..}}`; a page's actions use the slug `page.{page}`.",
        ),
        document(FORM, Some(Body::Action), Media::Json),
    ),
    route(
        "POST",
        "/resources/{slug}/actions/{action}/dry-run",
        Both,
        &[("200", Def("ActionDryRun"))],
        advertised("What an action would do now; nothing runs."),
        document(FORM, Some(Body::Action), Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/actions/{action}/options/{input}",
        Both,
        &[("200", Def("ChoiceOptions"))],
        advertised("An action input's options."),
        document(LOOKUP, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/actions/{action}/prefill/{id}",
        Both,
        &[("200", Def("ActionPrefill"))],
        advertised("The input values an action suggests for one record."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/widgets",
        Both,
        &[("200", Def("ItemsReply"))],
        advertised("The dashboard's items (query: filter[{name}] for its board filters)."),
        document(BOARD_BATCH, None, Media::Json),
    ),
    route(
        "GET",
        "/widgets/{id}",
        Both,
        ITEM,
        advertised_with(
            "format={json|csv}",
            "One dashboard item; `format=csv` downloads a table item that has `export_csv` (`text/csv`).",
        ),
        document(BOARD_SINGLE, None, Media::Csv),
    ),
    route(
        "GET",
        "/resources/{slug}/list-widgets",
        Both,
        &[("200", Def("ItemsReply"))],
        advertised(
            "The widgets above a resource's list (query: ids, range, and the list's own); `/list-widgets/{id}` reads one.",
        ),
        document(SYNC_BATCH, None, Media::Json),
    ),
    route(
        "GET",
        "/resources/{slug}/list-widgets/{id}",
        Both,
        ITEM,
        advertised("A widget above a resource's list."),
        document(SYNC_SINGLE, None, Media::Json),
    ),
    route(
        "GET",
        "/pages/{page}/items",
        Both,
        &[("200", Def("ItemsReply"))],
        advertised(
            "A page's board items (query: filter[{name}] for its board filters); an item in one of the page's tabs carries that `tab`.",
        ),
        document(BOARD_BATCH, None, Media::Json),
    ),
    route(
        "GET",
        "/pages/{page}/filters/{name}/options",
        Both,
        &[("200", Def("FilterOptions"))],
        advertised("A page board filter's options."),
        document(LOOKUP, None, Media::Json),
    ),
    route(
        "GET",
        "/filters/{name}/options",
        Both,
        &[("200", Def("FilterOptions"))],
        advertised("A dashboard board filter's options (query: q, limit)."),
        document(LOOKUP, None, Media::Json),
    ),
    route(
        "GET",
        "/pages/{page}/items/{item}",
        Both,
        ITEM,
        advertised_with(
            "format={json|csv}",
            "One page item; `format=csv` downloads a table item that has `export_csv` (`text/csv`).",
        ),
        document(BOARD_SINGLE, None, Media::Csv),
    ),
    route(
        "GET",
        "/pages/{page}/sections/{section}",
        Both,
        &[("200", Def("SectionReply"))],
        advertised("A page's record section; `PATCH` needs `If-Match: \"<version>\"`."),
        document(&[], None, Media::Json),
    ),
    route(
        "PATCH",
        "/pages/{page}/sections/{section}",
        Both,
        &[("200", AnyOf(&["SectionWritten", "SavedWithoutData"]))],
        advertised("A page's record section; `PATCH` needs `If-Match: \"<version>\"`."),
        document(VERSION, Some(Body::Section), Media::Json),
    ),
    route(
        "GET",
        "/pages/{page}/sections/{section}/files/{field}",
        Both,
        &[("200", Star), ("304", Empty)],
        advertised("A page section's file field content."),
        document(SECTION_FILE, None, Media::Image),
    ),
    route(
        "GET",
        "/metrics/{slug}",
        Both,
        &[("200", Def("ItemsReply"))],
        advertised("A resource's metrics."),
        document(METRICS, None, Media::Json),
    ),
    route(
        "GET",
        "/metrics/{slug}/{metric}",
        Both,
        ITEM,
        advertised_with(
            "range={range}",
            "One metric (board filters apply only through `/widgets` and `/pages/{page}/items`).",
        ),
        document(METRIC, None, Media::Json),
    ),
    route(
        "GET",
        "/governance",
        Both,
        &[("200", Def("GovernanceReply"))],
        internal("the SPA dashboard's governance row; an agent reads `/approvals` and `/runs`"),
        None,
    ),
    route(
        "GET",
        "/approvals",
        Both,
        &[("200", AnyOf(&["ApprovalList", "ApprovalInboxPage"]))],
        advertised_with("status={status}", "Approval requests the caller may see."),
        document(APPROVALS, None, Media::Json),
    ),
    route(
        "GET",
        "/approvals/waiting",
        Both,
        &[("200", Def("WaitingCount"))],
        advertised("The requests waiting for the caller's decision."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/approvals/{id}",
        Both,
        &[("200", Def("ApprovalOne"))],
        advertised("One approval request."),
        document(&[], None, Media::Json),
    ),
    route(
        "POST",
        "/approvals/{id}/approve",
        Both,
        &[("200", Def("ApprovalOne"))],
        advertised("Approve (body: optional `reason`)."),
        document(&[], Some(Body::Decision), Media::Json),
    ),
    route(
        "POST",
        "/approvals/{id}/reject",
        Both,
        &[("200", Def("ApprovalOne"))],
        advertised("Reject (body: optional `reason`)."),
        document(&[], Some(Body::Decision), Media::Json),
    ),
    route(
        "POST",
        "/approvals/{id}/withdraw",
        Both,
        &[("200", Def("ApprovalOne"))],
        advertised("Take back your own pending request, or one an agent made for you."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/approvals/{id}/inputs/{file_id}",
        Both,
        &[("200", Star)],
        advertised("A pending request's input file (its `download_url`)."),
        document(&[], None, Media::Binary),
    ),
    route(
        "GET",
        "/approvals/{id}/artifact",
        Both,
        &[("200", Star)],
        advertised("An approved run's file."),
        document(&[], None, Media::Binary),
    ),
    route(
        "GET",
        "/runs/{id}/artifact",
        Both,
        &[("200", Star)],
        advertised("A finished run's file."),
        document(&[], None, Media::Binary),
    ),
    route(
        "GET",
        "/artifacts/{id}",
        Both,
        &[("200", Star)],
        advertised("A file an action returned at once."),
        document(&[], None, Media::Binary),
    ),
    route(
        "GET",
        "/runs",
        Both,
        &[("200", Def("RunsPage"))],
        advertised_with("scope={mine|visible}&status={status}", "Background runs, newest first."),
        document(RUNS, None, Media::Json),
    ),
    route(
        "GET",
        "/runs/{id}",
        Both,
        &[("200", Def("RunOne"))],
        advertised("One run (`Retry-After` while it is queued or running)."),
        document(&[], None, Media::Json),
    ),
    route(
        "POST",
        "/runs/{id}/cancel",
        Both,
        &[("202", Def("RunCancelled"))],
        advertised("Cancel a queued or running run."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/inbox",
        Both,
        &[("200", Def("Inbox"))],
        advertised("Counts of waiting approvals, unread notifications and active runs."),
        document(&[], None, Media::Json),
    ),
    route(
        "GET",
        "/notifications",
        Both,
        &[("200", Def("NoticePage"))],
        internal("people only: a token's actor has no notices"),
        None,
    ),
    route(
        "POST",
        "/notifications",
        Both,
        &[("201", Def("NoticeCreated"))],
        advertised(
            "Send a notice as an agent or service, where the panel allows it: `{\"to_roles\": [..], \"title\", \"body\", \"tone\", \"link\"}`.",
        ),
        document(&[], Some(Body::Notification), Media::Json),
    ),
    route(
        "POST",
        "/notifications/read-all",
        Both,
        &[("200", Def("ReadAllReply"))],
        internal("people only: a token's actor has no notices"),
        None,
    ),
    route(
        "POST",
        "/notifications/{id}/read",
        Both,
        &[("200", Def("MarkedReply"))],
        internal("people only: a token's actor has no notices"),
        None,
    ),
    route(
        "GET",
        "/audit",
        Both,
        &[("200", Def("AuditPage"))],
        advertised("The audit log (for callers who may read it)."),
        document(AUDIT, None, Media::Json),
    ),
    route(
        "GET",
        "/tokens",
        Both,
        &[("200", Def("TokenList"))],
        internal("human administrators only"),
        None,
    ),
    route(
        "POST",
        "/tokens",
        Both,
        &[("201", Def("TokenMinted")), ("409", ACTION_RAN)],
        internal("human administrators only"),
        None,
    ),
    route(
        "DELETE",
        "/tokens/{id}",
        Both,
        &[("200", Def("TokenRevoked"))],
        internal("human administrators only"),
        None,
    ),
    route(
        "POST",
        "/tokens/{id}/clear-trip",
        Both,
        &[("200", Def("TokenTripCleared"))],
        advertised(
            "Clears a tripped token's circuit breaker and its spent budgets. Only a person may: an administrator, or the person the token acts for.",
        ),
        document(&[], None, Media::Json),
    ),
    route(
        "POST",
        "/tokens/{id}/restore",
        Both,
        &[("200", Def("TokenRestored"))],
        internal("human administrators only"),
        None,
    ),
    route(
        "GET",
        "/guardrails",
        Both,
        &[("200", Def("GuardrailsReply"))],
        advertised("The caller's guardrails: whether its token is tripped, and its budgets as used now."),
        document(&[], None, Media::Json),
    ),
    route(
        "ANY",
        "/{*rest}",
        Both,
        &[("404", Def("ErrorEnvelope"))],
        internal("the API's `404` for a path no route matches"),
        None,
    ),
    // The upload route, on both mounts.
    route(
        "POST",
        "/uploads",
        Both,
        &[
            ("201", Def("UploadReceipt")),
            // A form past the upload cap, or a body a global middleware read past the JSON
            // value budget.
            ("413", AnyOf(&["UploadTooLarge", "ErrorEnvelope", "LaravelError"])),
        ],
        advertised(
            "Upload a file (multipart, in order: `resource`, `field`, `file`) for an action input or a file field.",
        ),
        document(&[], Some(Body::Upload), Media::Json),
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Mount, ROUTES, Visibility};

    #[test]
    fn every_row_says_what_it_does_or_why_it_is_internal() {
        for route in ROUTES {
            let text = match route.visibility {
                Visibility::Advertised { does, .. } => does,
                Visibility::Internal { why } => why,
            };
            assert!(!text.trim().is_empty(), "{} {}", route.method, route.path);
        }
    }

    /// `/schema` is one handler on both mounts, so it can't advertise a route only one serves.
    #[test]
    fn a_session_only_route_is_internal() {
        for route in ROUTES.iter().filter(|route| route.mount == Mount::Session) {
            assert!(
                matches!(route.visibility, Visibility::Internal { .. }),
                "{} {} is session only but advertised",
                route.method,
                route.path
            );
        }
    }

    #[test]
    fn no_route_is_listed_twice() {
        let mut seen = BTreeSet::new();
        for route in ROUTES {
            assert!(
                seen.insert((route.method, route.path)),
                "{} {} is listed twice",
                route.method,
                route.path
            );
        }
    }

    #[test]
    fn a_query_template_is_only_the_query() {
        for route in ROUTES {
            if let Visibility::Advertised { query: Some(query), .. } = route.visibility {
                assert!(
                    !query.is_empty() && !query.contains('?') && !query.starts_with('&'),
                    "{} {}: `{query}`",
                    route.method,
                    route.path
                );
            }
        }
    }

    /// Records have their own namespace: no other route under a resource may take `records` as
    /// its third segment, or it would shadow a record.
    #[test]
    fn only_the_record_routes_use_the_records_segment() {
        for route in ROUTES {
            let segments: Vec<&str> = route.path.trim_start_matches('/').split('/').collect();
            if segments.len() > 2 && segments[0] == "resources" && segments[2] == "records" {
                assert_eq!(
                    segments.get(3).copied(),
                    Some("{id}"),
                    "{} {} uses the records segment",
                    route.method,
                    route.path
                );
            }
        }
    }
}
