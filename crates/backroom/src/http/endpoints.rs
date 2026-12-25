//! The route map `GET /schema` carries for API clients: every route template under the API's
//! base path and the wire conventions they share, so a client that read the schema knows where
//! to send each request without guessing.

use std::borrow::Cow;

use crate::wire::manifest::{Conventions, Endpoint, ListConventions};
use crate::wire::routes::{ROUTES, Visibility};

/// The `endpoints` list: the route table's advertised routes, in its order. Neighbouring rows with
/// the same path and text are one entry (`PATCH, DELETE`); a row's query template follows its path.
pub(crate) fn endpoints() -> Vec<Endpoint> {
    let mut endpoints: Vec<Endpoint> = Vec::new();
    for route in ROUTES {
        let Visibility::Advertised { does, query } = route.visibility else {
            continue;
        };
        let path = match query {
            Some(query) => Cow::Owned(format!("{}?{query}", route.path)),
            None => Cow::Borrowed(route.path),
        };
        if let Some(last) = endpoints.last_mut()
            && last.path == path
            && last.does == does
        {
            last.methods = Cow::Owned(format!("{}, {}", last.methods, route.method));
            continue;
        }
        endpoints.push(Endpoint {
            methods: Cow::Borrowed(route.method),
            path,
            does,
        });
    }
    endpoints
}

/// The `conventions` object.
pub(crate) fn conventions() -> Conventions {
    Conventions {
        base: "Every path above is under the API's base path: the part of this document's URL before `/schema`.",
        discovery: "This document can be read in parts: `GET /schema/index` lists by name every resource, page, action, view and metric you may use, `GET /schema/resources/{slug}` is one entry of `resources` and `GET /schema/pages/{page}` one of `pages`. Start with the index and read only the parts you need; only this whole document carries `endpoints` and these `conventions`.",
        ids: "A record's key is its `id` (the resource's `id_field`), never a title, SKU or number: find a key with `q` or a filter first. Action `target_ids` take strings or integers.",
        list: ListConventions {
            column_filter: "A column filter on a field marked `filterable`; `filter[{field}]={value}` means `eq`. Operators: eq, ne, gt, gte, lt, lte, contains, in (comma-separated), null (true|false), within (a date or timestamp in a period on the panel's clock: `today`, `yesterday`, `{n}d` for the last 1–730 days, `mtd`, `qtd`, `ytd` or `last_month`), as the field's type allows; each filterable field lists its own in `x-admin.filter_operators`.",
            named_filter: "A named filter from the resource's `filters`.",
            sort: "`sort={field}` ascending, `sort=-{field}` descending (fields marked `sortable`).",
            q: "Free-text search over the searchable fields.",
            view: "A saved view from `views`; none applies unless it is named.",
            page: "1-based page number.",
            cursor: "The `next_cursor` of the previous page, to read the page after it (never with `page`). A list reply sends `next_cursor` when another page follows and it can be continued that way.",
            per_page: "Rows per page (at most 100).",
            fields: "A comma-separated subset of fields to return.",
            trashed: "`with` adds records in trash, `only` lists just those; offered on a resource whose `list_query.trashed` is set (it keeps deleted records and you may see them). Restore one with the `@restore` action.",
        },
        abilities: "A resource's `abilities` are what you may do with its records now (your roles and your token's `access_mode` included); its `capabilities` are what its storage supports for anyone. A field's `writable_on_create` / `writable_on_update` follow `abilities`. A `standard` token's permanent deletes and destructive actions wait for the person it acts for.",
        concurrency: "A record or a page section answers `version` and the same value as an `ETag`. Send it back as `If-Match: \"<version>\"`: optional on records, required on page sections. A stale one is `409 record_changed` with `error.current_version`.",
        writes: "`PATCH` changes only the fields it sends. A many field takes `{\"add\": [..], \"remove\": [..]}` of keys.",
        actions: "`POST /resources/{slug}/actions/{action}` with `{\"target_ids\": [..], \"input\": {..}}` (`target_ids` only for actions on records; page actions, including those in a page's tabs, use the slug `page.{page}`). When an action's `freshness` is `optional` or `required`, send `\"expected_versions\": {\"<id>\": \"<version>\"}` from a recent read (stale targets refuse with `409 stale_context`). `200` completed; `202` with `run_id`, `Location` and `Retry-After` when queued (poll `GET /runs/{id}`), or with `approval_id` when it waits for approval.",
        approvals: "A request that waits for a person answers `202 {\"status\": \"pending_approval\", \"approval_id\", \"expires_at\", \"confirm_by\", \"approver_roles\"}`: `confirm_by` names the one person who confirms it (a `standard` token's owner), otherwise anyone holding one of `approver_roles` decides. Follow it with `GET /approvals/{id}`; agents never decide.",
        dry_runs: "A dry run answers `200 {\"status\": \"dry_run\", ..}` with what the real call would do, or the error it would give now (`403`, `404`, `409 record_changed` with `error.current_version`, `422`). A record dry run's `refused` names a refusal the real call would still meet although every check passed, with `refusal_message`: `confirmation_unsupported`, a `standard` token's write that would delete inline rows for good, which can't wait for the person it acts for (ask them to make the change). `confirmation: true`: the real call waits for that person.",
        runs: "Starting an action answers a flat receipt (`{\"status\": \"queued\", \"run_id\", \"queued_at\", ..}`), but `GET /runs/{id}` wraps the run in `data` (`{\"data\": {\"id\", \"status\", \"progress\", ..}, \"actors\": {..}}`): poll `data.status`, not a top-level `status`. A run ends as `succeeded`, `failed`, `cancelled`, `denied` or `stale`. A `succeeded` run can still have per-record failures: check `data.progress.failed` and `data.outcomes.failed` (for an import's commit, `data.progress.skipped` counts the rejected rows and `data.progress.failed` only those that failed in the write itself: check both, or read `data.result.data.rejected` and `data.result.data.failed`).",
        uploads: "`POST /uploads` as multipart with the text parts `resource` (a slug, or `page.{page}`) and `field` (`@{action}.{input}` for an action input; with `curl`, send `@…` text parts via `--form-string`), then the file part `file`. Send the `{\"upload\": \"upl_…\"}` it answers as the input's value. Downloaded files and artifacts always answer `application/octet-stream` with `Content-Disposition: attachment` (except inline images).",
        board_filters: "Dashboard and page items take `filter[{name}]={value}`: a multi-select joins values with commas, a dates filter takes one of its `presets`, `{n}d`, or `YYYY-MM-DD..YYYY-MM-DD`.",
        items: "A dashboard or page item has `kind` `widget` or `metric` (`metric:{slug}:{name}`). A table item whose data has `export_csv: true` downloads as CSV with `?format=csv` on its own route (the default is `json`); the CSV's last line is the table's totals when it has some (with an empty first cell when that column has no total label).",
        errors: "Errors are `{\"error\": {\"code\", \"message\", \"key\", \"params\", \"fields\", \"trace_id\"}}`. A record, page or action the caller may not see is `404 not_found`, the same as one that doesn't exist. A filter or sort on a field the caller can't use that way is `403 forbidden` (as for a hidden field); its message says when a filtered field is readable but not `filterable`. A body holding more than 100,000 JSON values (object keys don't count) is `413 too_large` with `params.max`: send large data as a file.",
    }
}
