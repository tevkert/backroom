//! End-to-end CLI tests against a mock panel API.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::StreamExt as _;
use serde_json::{Value, json};

const TOKEN: &str = "bkrm_test_secret";
/// A person's token: the mock refuses it on `POST /notifications`, as the panel does.
const HUMAN_TOKEN: &str = "bkrm_human_secret";
const ETAG: &str = "\"schema-v1\"";

#[derive(Default)]
struct Hits {
    schema_200: AtomicUsize,
    schema_304: AtomicUsize,
    // Whether the panel answers the schema in parts (`/schema/index` and one resource or page), as
    // an older one doesn't; and those requests, each with the status it got.
    in_parts: std::sync::atomic::AtomicBool,
    parts: std::sync::Mutex<Vec<(String, u16)>>,
    slow_reads: AtomicUsize,
    actions: AtomicUsize,
    // Lets the `slow` download finish.
    release: std::sync::atomic::AtomicBool,
    // The mock's origin, its metadata's flaw, the expected PKCE challenge, revocations.
    origin: std::sync::OnceLock<String>,
    flaw: std::sync::Mutex<&'static str>,
    challenge: std::sync::Mutex<String>,
    revoked: AtomicUsize,
    // The revocation endpoints called, in order.
    revoked_at: std::sync::Mutex<Vec<String>>,
    revoke_fails: std::sync::atomic::AtomicBool,
    // The import actions' request bodies, in order.
    imports: std::sync::Mutex<Vec<Value>>,
    // Requests the previous default API answered with `api_version`.
    moved: AtomicUsize,
    // Requests an app's own API at `/api/admin/v1` served.
    own_v1: AtomicUsize,
    // Schema reads the second mount (`/api/support/v1`) served.
    support: AtomicUsize,
    // Every request the mock received.
    requests: AtomicUsize,
    // What `/guardrails` answers; without it the route is missing, as on an older panel.
    guardrails: std::sync::Mutex<Option<Value>>,
}

fn authorized(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(json!({ "error": { "code": "unauthenticated", "message": "Invalid token." } })),
    )
        .into_response()
}

async fn schema(State(hits): State<Arc<Hits>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if headers.get("if-none-match").and_then(|v| v.to_str().ok()) == Some(ETAG) {
        hits.schema_304.fetch_add(1, Ordering::SeqCst);
        return (StatusCode::NOT_MODIFIED, [("etag", ETAG)]).into_response();
    }
    hits.schema_200.fetch_add(1, Ordering::SeqCst);
    ([("etag", ETAG)], axum::Json(whole_schema())).into_response()
}

fn whole_schema() -> Value {
    json!({
        "panel": { "name": "test", "brand": "Test", "allow_self_approval": false },
        "actor": { "id": "agent:1", "kind": "agent", "roles": ["editor"] },
        "conventions": { "ids": "Strings." },
        "resources": [{ "slug": "articles", "actions": [{ "name": "rotate", "reveals": true }, { "name": "publish", "reveals": false }] },
                      // A list file input.
                      { "slug": "items", "actions": [{ "name": "attach_docs", "reveals": false,
                          "input_schema": { "properties": { "docs": { "type": "array" }, "cover": { "type": "object" },
                                                            // `Option<Vec<Upload>>` and an untyped list.
                                                            "extras": { "type": ["array", "null"] },
                                                            "scans": { "items": { "type": "object" } } } } }] }],
        // A page with a board, a record section and a header action.
        "pages": [{ "id": "ops", "title": "Ops", "group": "Shop", "icon": null, "nav": true, "columns": 4,
                    "actions": [{ "resource": "articles", "action": "publish" }],
                    "sections": [{ "kind": "board", "columns": 4, "flow": "dense", "poll": null, "items": [{ "id": "pending" }] },
                                 { "kind": "record", "section": "settings", "title": "Shop settings", "resource": "settings" }],
                    // A page's own action with a list file input, in a tab's action section.
                    "tabs": [{ "id": "prices", "label": "Prices", "sections": [{ "kind": "actions", "actions": [
                        { "resource": "page.ops", "action": "import_files",
                          "schema": { "name": "import_files", "input_schema": { "properties": { "files": { "type": ["array", "null"] } } } } }] }] }] }],
    })
}

/// `/schema/{part}`: the index, a resource or a page, each with an `ETag` of its own.
async fn schema_part(State(hits): State<Arc<Hits>>, UrlPath(part): UrlPath<String>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let whole = whole_schema();
    let entry = |list: &str, key: &str, name: &str| {
        let entries = whole[list].as_array().unwrap();
        entries.iter().find(|entry| entry[key] == name).cloned()
    };
    let found = match part.split_once('/') {
        _ if !hits.in_parts.load(Ordering::SeqCst) => None,
        None if part == "index" => Some(json!({
            "panel": whole["panel"],
            "actor": whole["actor"],
            "resources": [{ "slug": "articles" }, { "slug": "items" }],
            "pages": [{ "id": "ops", "title": "Ops", "group": "Shop" }],
            "schema_paths": { "index": "/schema/index" },
        })),
        Some(("resources", slug)) => entry("resources", "slug", slug),
        Some(("pages", page)) => entry("pages", "id", page),
        _ => None,
    };
    let etag = format!("\"{part}\"");
    let known = headers.get("if-none-match").and_then(|v| v.to_str().ok()) == Some(&etag);
    let reply = match found {
        Some(_) if known => (StatusCode::NOT_MODIFIED, [("etag", etag)]).into_response(),
        Some(body) => ([("etag", etag)], axum::Json(body)).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response(),
    };
    hits.parts.lock().unwrap().push((part, reply.status().as_u16()));
    reply
}

async fn list(
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    // An absent relation-derived field answers with the unknown name's body.
    if query.iter().any(|(key, value)| key == "sort" && value == "good_name") {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "forbidden", "message": "You can't sort by `good_name`." } })),
        )
            .into_response();
    }
    let rows = json!([{ "id": 1, "title": "Hello" }, { "id": 2, "title": "World" }]);
    axum::Json(json!({ "data": rows, "page": 1, "per_page": 25, "total": 2, "slug": slug, "query": query }))
        .into_response()
}

async fn create(UrlPath(slug): UrlPath<String>, headers: HeaderMap, axum::Json(body): axum::Json<Value>) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    // A nested body's problems by path, and a condition's `422`.
    if slug == "products" && body.get("variants").is_some() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                "fields": {
                    "variants": ["Some items have problems."],
                    "attributes": ["Some entries have problems."],
                    "gift_message": ["Only used when Gift is Yes."],
                },
                "paths": [
                    { "field": "variants", "path": [3, "sku"], "message": "Too long: at most 64 characters." },
                    { "field": "attributes", "path": ["a.b"], "message": "Too long: at most 200 characters." },
                ],
            } })),
        )
            .into_response();
    }
    // A keyed create echoes its key.
    let key = headers.get("idempotency-key").and_then(|value| value.to_str().ok());
    let mut data = json!({ "id": 3, "slug": slug, "received": body });
    if let Some(key) = key {
        data["key"] = json!(key);
    }
    (StatusCode::CREATED, axum::Json(json!({ "data": data }))).into_response()
}

const QUEUED_AT: &str = "2026-12-04T10:00:00Z";

/// A run in the mock: `r-ok` succeeded cleanly, `r-skips` skipped one target, `r-fail` failed,
/// `r-slow` is running for its first two reads and then succeeds.
fn mock_run(id: &str, status: &str) -> Value {
    let skipped = u64::from(id == "r-skips");
    json!({ "id": id, "resource": "articles", "action": "rescrape", "action_label": "Rescrape", "status": status,
            "progress": { "total": 3, "done": if status == "running" { 1 } else { 3 - skipped }, "failed": 0, "skipped": skipped },
            "waiting_for_worker": false, "requested_by": "agent:1", "requested_by_kind": "agent",
            "error": if status == "failed" { json!({ "code": "timed_out" }) } else { Value::Null },
            "queued_at": QUEUED_AT, "can_cancel": status == "running" })
}

fn run_status(id: &str, hits: &Hits) -> &'static str {
    match id {
        "r-fail" => "failed",
        "r-slow" if hits.slow_reads.fetch_add(1, Ordering::SeqCst) < 2 => "running",
        _ => "succeeded",
    }
}

/// Actions answer by name: `queue-*` queue a run, `replay-*` replay a receipt, `rotate` reveals
/// a secret when it has an idempotency key, `touch` completes; anything else waits for approval.
async fn run_action(
    State(hits): State<Arc<Hits>>,
    UrlPath((slug, name)): UrlPath<(String, String)>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    hits.actions.fetch_add(1, Ordering::SeqCst);
    if let Some(scenario) = slug.strip_prefix("imports-") {
        hits.imports
            .lock()
            .unwrap()
            .push(json!({ "action": name, "body": body }));
        return import_action(scenario, &name);
    }
    let queued = |run: &str| {
        (
            StatusCode::ACCEPTED,
            axum::Json(json!({ "status": "queued", "run_id": run, "queued_at": QUEUED_AT })),
        )
            .into_response()
    };
    match name.as_str() {
        "queue-ok" => queued("r-ok"),
        "queue-skips" => queued("r-skips"),
        "queue-fail" => queued("r-fail"),
        "queue-slow" => queued("r-slow"),
        "replay-done" => axum::Json(
            json!({ "status": "succeeded", "run_id": "r-skips", "queued_at": QUEUED_AT, "run": mock_run("r-skips", "succeeded") }),
        )
        .into_response(),
        "replay-approved" => axum::Json(
            json!({ "status": "approved", "approval_id": "a1", "expires_at": QUEUED_AT, "run_id": "r-ok" }),
        )
        .into_response(),
        "replay-rejected" => {
            axum::Json(json!({ "status": "rejected", "approval_id": "a2", "expires_at": QUEUED_AT })).into_response()
        }
        // Its `note` is required; it answers the input it got.
        "annotate" if body["target_ids"] == json!([]) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                "fields": { "target_ids": ["Choose at least one."] } } })),
        )
            .into_response(),
        "annotate" if !body["target_query"]["filters"]["total"]["bogus"].is_null() => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                "fields": { "filter.total": ["Unknown operator."] } } })),
        )
            .into_response(),
        "annotate" if body["input"].get("note").is_none() => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                "fields": { "note": ["This field is required."] } } })),
        )
            .into_response(),
        "annotate" => axum::Json(json!({ "status": "completed", "result": body["input"], "message": "Done.",
                "tone": "success", "visit": null, "download": null, "open": null, "view": null }))
        .into_response(),
        "touch" => axum::Json(
            json!({ "status": "completed", "result": null, "message": "Touched.", "tone": "success", "visit": null,
                    "download": null, "open": null, "view": null }),
        )
        .into_response(),
        // `backroom attach` / `detach`.
        "@attach.categories" => axum::Json(
            json!({ "status": "completed", "result": { "attached": body["input"]["ids"], "detached": [], "unchanged": [] },
                    "message": "Attached.", "tone": "success", "visit": null, "download": null, "open": null,
                    "view": null, "received": body }),
        )
        .into_response(),
        "@detach.locked" => (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "forbidden", "message": "You can't change Locked." } })),
        )
            .into_response(),
        "rotate" => match body["idempotency_key"].as_str() {
            Some(key) if !key.is_empty() => (
                [("cache-control", "private, no-store")],
                axum::Json(json!({ "status": "completed", "result": null, "message": key, "tone": "success",
                    "visit": null, "download": null, "open": null, "view": null,
                    "reveal": { "label": "Portal API key", "value": "pk_live_1", "note": "Paste it into the portal." } })),
            )
                .into_response(),
            _ => (
                StatusCode::UNPROCESSABLE_ENTITY,
                axum::Json(json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                    "fields": { "idempotency_key": ["This action shows a secret once; send an idempotency_key."] } } })),
            )
                .into_response(),
        },
        // An action that skips what it can't run: one target done, one skipped, and none runnable.
        "ship-some" => axum::Json(
            json!({ "status": "completed", "result": null, "message": null, "tone": "success", "visit": null,
                    "download": null, "open": null, "view": null,
                    "outcomes": { "completed": 1, "rejected": [{ "id": "17", "reason_code": "refused", "reason": "Already shipped." }],
                                  "failed": [], "not_attempted": [], "truncated": false } }),
        )
        .into_response(),
        "ship-none" => (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "nothing_runnable", "message": "Ship can't run on any of these records.",
                "rejected": [{ "id": "17", "reason_code": "refused", "reason": "Already shipped." },
                             { "id": 18, "reason_code": "out_of_scope", "reason": null }] } })),
        )
            .into_response(),
        "ship-stale" => (
            StatusCode::CONFLICT,
            axum::Json(json!({ "error": { "code": "stale_context", "message": "These records changed since you read them.",
                "stale": ["17", "19"] } })),
        )
            .into_response(),
        // An action that waits for an approver (`approver_roles`), as `publish` does on the demo.
        "publish" | "@detach.categories" => (
            StatusCode::ACCEPTED,
            axum::Json(json!({ "status": "pending_approval", "approval_id": "a0", "expires_at": QUEUED_AT,
                "confirm_by": null, "approver_roles": ["admin"], "slug": slug, "action": name, "received": body })),
        )
            .into_response(),
        _ => axum::Json(json!({ "status": "completed", "result": null, "message": null, "tone": "success",
                "visit": null, "download": null, "open": null, "view": null,
                "slug": slug, "action": name, "received": body }))
        .into_response(),
    }
}

async fn prefill(UrlPath((slug, name, id)): UrlPath<(String, String, String)>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": { "amount_cents": 1250, "reason": format!("{slug} {name} #{id}") } })).into_response()
}

async fn dry_run(
    UrlPath((slug, name)): UrlPath<(String, String)>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "status": "dry_run", "slug": slug, "action": name, "received": body })).into_response()
}

async fn action_options(
    UrlPath((slug, name, input)): UrlPath<(String, String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(
        json!({ "data": [{ "value": "html", "label": "HTML page" }], "path": [slug, name, input], "query": query }),
    )
    .into_response()
}

async fn runs(Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": [mock_run("r-ok", "succeeded")], "page": 1, "per_page": 20, "has_more": false, "query": query }))
        .into_response()
}

async fn run_get(State(hits): State<Arc<Hits>>, UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if !id.starts_with("r-") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response();
    }
    if let Some(run) = import_run(&id) {
        return axum::Json(json!({ "data": run, "actors": {} })).into_response();
    }
    let status = run_status(&id, &hits);
    axum::Json(json!({ "data": mock_run(&id, status), "actors": {} })).into_response()
}

async fn run_cancel(UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    (
        StatusCode::ACCEPTED,
        axum::Json(json!({ "data": mock_run(&id, "cancelled") })),
    )
        .into_response()
}

/// A record at version `v2`; writes conditional on `v1` are `409 record_changed`.
async fn record(
    UrlPath((slug, id)): UrlPath<(String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": { "id": id, "slug": slug }, "labels": {}, "version": "v2", "query": query }))
        .into_response()
}

/// `POST /notifications`: agent tokens send (`201`), a person's token is refused (`403`).
async fn notify(headers: HeaderMap, axum::Json(body): axum::Json<Value>) -> Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {HUMAN_TOKEN}")) {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(
                json!({ "error": { "code": "forbidden", "message": "Only agent and service tokens send notices." } }),
            ),
        )
            .into_response();
    }
    if !authorized(&headers) {
        return unauthorized();
    }
    (
        StatusCode::CREATED,
        axum::Json(json!({ "data": { "id": "n-1" }, "received": body })),
    )
        .into_response()
}

fn conditional(headers: &HeaderMap) -> Option<Response> {
    if !authorized(headers) {
        return Some(unauthorized());
    }
    (headers.get("if-match").and_then(|value| value.to_str().ok()) == Some("\"v1\"")).then(|| {
        (
            StatusCode::CONFLICT,
            axum::Json(json!({ "error": { "code": "record_changed", "message": "This record changed since you read it. Read it again and retry." } })),
        )
            .into_response()
    })
}

async fn update(headers: HeaderMap, axum::Json(body): axum::Json<Value>) -> Response {
    if let Some(response) = conditional(&headers) {
        return response;
    }
    let if_match = headers
        .get("if-match")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    axum::Json(json!({ "data": body, "version": "v3", "if_match": if_match })).into_response()
}

/// A CRUD dry run echoes the method, the `If-Match` and the body.
async fn crud_dry_run(method: axum::http::Method, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let received: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let if_match = headers
        .get("if-match")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let mut reply = json!({
        "status": "dry_run",
        "method": method.as_str(),
        "if_match": if_match,
        "received": received,
    });
    // A `standard` token's update that would delete an inline row: every check passed, yet the
    // real call would be refused.
    if received["lines"]["rows"] == json!([]) {
        reply["refused"] = json!("confirmation_unsupported");
        reply["refusal_message"] = json!(
            "This permanent delete needs the confirmation of the person you act for, and it can't wait for one here. Ask them to make the change."
        );
    }
    axum::Json(reply).into_response()
}

async fn remove(headers: HeaderMap, body: axum::body::Bytes) -> Response {
    // A keyed delete waits for its owner's confirmation (`202` with the receipt).
    if let Some(key) = headers.get("idempotency-key").and_then(|value| value.to_str().ok()) {
        // A replayed key whose request went stale answers the request as it ended.
        let status = if key == "stale" { "stale" } else { "pending_approval" };
        let received: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let receipt = json!({ "status": status, "approval_id": "a-9", "confirm_by": "user:1", "key": key,
            "received": received });
        return (StatusCode::ACCEPTED, axum::Json(receipt)).into_response();
    }
    conditional(&headers).unwrap_or_else(|| StatusCode::NO_CONTENT.into_response())
}

async fn approvals(Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": [], "query": query })).into_response()
}

/// `POST /approvals/{id}/withdraw`: the request, taken back.
async fn approvals_withdraw(axum::extract::Path(id): axum::extract::Path<String>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": { "id": id, "status": "withdrawn" } })).into_response()
}

/// `GET /approvals/waiting`: the pending requests the caller could decide.
async fn approvals_waiting(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "count": 2 })).into_response()
}

fn is_human(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {HUMAN_TOKEN}"))
}

/// Tokens are for human administrators: the agent token gets the kernel's `403`.
fn tokens_refused(headers: &HeaderMap) -> Option<Response> {
    if is_human(headers) {
        return None;
    }
    if !authorized(headers) {
        return Some(unauthorized());
    }
    Some(
        (
            StatusCode::FORBIDDEN,
            axum::Json(
                json!({ "error": { "code": "forbidden", "message": "Only human administrators manage tokens." } }),
            ),
        )
            .into_response(),
    )
}

fn mock_token(id: &str) -> Value {
    json!({ "id": id, "name": "moderator", "actor_id": "agent:moderator", "actor_kind": "agent", "roles": ["editor"],
            "read_only": false, "token_prefix": "bkrm_ab12", "expires_at": null, "last_used_at": null,
            "revoked_at": null, "created_by_id": "1", "created_at": QUEUED_AT })
}

async fn tokens_index(headers: HeaderMap) -> Response {
    if let Some(response) = tokens_refused(&headers) {
        return response;
    }
    axum::Json(json!({ "data": [mock_token("t-1")], "actors": {} })).into_response()
}

async fn tokens_store(headers: HeaderMap, axum::Json(body): axum::Json<Value>) -> Response {
    if let Some(response) = tokens_refused(&headers) {
        return response;
    }
    let mut token = mock_token("t-2");
    token["received"] = body;
    (
        StatusCode::CREATED,
        axum::Json(
            json!({ "data": { "token": token }, "reveal": { "label": "API token", "value": "bkrm_minted_secret" } }),
        ),
    )
        .into_response()
}

async fn tokens_destroy(UrlPath(id): UrlPath<String>, headers: HeaderMap) -> Response {
    if let Some(response) = tokens_refused(&headers) {
        return response;
    }
    let mut token = mock_token(&id);
    token["revoked_at"] = json!(QUEUED_AT);
    axum::Json(json!({ "data": token })).into_response()
}

/// `GET /resources/{slug}/records/{id}/duplicate`: a draft; nothing is written.
async fn duplicate(UrlPath((slug, id)): UrlPath<(String, String)>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({
        "data": { "name": format!("Mug {id}"), "price": 500, "status": "draft", "slug_of": slug },
        "labels": {},
        "title": format!("Mug {id}"),
    }))
    .into_response()
}

async fn metrics(
    UrlPath(params): UrlPath<Vec<(String, String)>>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(
        json!({ "data": [{ "name": "orders", "kind": "metric_value", "value": 5 }], "path": params, "query": query }),
    )
    .into_response()
}

/// `GET /resources/{slug}/aggregate` echoes its query in an item, or as CSV.
async fn aggregate(
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if query.iter().any(|(key, value)| key == "format" && value == "csv") {
        return csv_item(&format!("aggregate:{slug}"), &query);
    }
    axum::Json(json!({
        "data": {
            "id": format!("aggregate:{slug}"), "kind": "metric", "title": "Sum of Total by Status", "range": "all",
            "ranges": [], "computed_at": "2026-12-03T10:00:00Z",
            "data": { "kind": "chart", "chart": "donut", "categories": ["Paid", "Placed"],
                      "series": [{ "key": "s1", "label": "Sum of Total by Status", "values": ["12.50", "3"] }],
                      "format": { "type": "number", "decimals": null, "unit": null }, "total": "15.50",
                      "with_table": true },
        },
        "query": query,
    }))
    .into_response()
}

/// `GET /resources/{slug}/list-widgets` echoes its query.
async fn list_widgets(
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": [{ "id": "synced", "kind": "value" }], "slug": slug, "query": query })).into_response()
}

/// The mock item universe: a widget and a dashboard metric.
/// `GET /pages/{page}/items` for the one page `ops`.
async fn page_items(UrlPath(page): UrlPath<String>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if page != "ops" {
        return StatusCode::NOT_FOUND.into_response();
    }
    axum::Json(json!({ "data": [widget_item("pending")] })).into_response()
}

/// `GET` / `PATCH /pages/ops/sections/settings`; a `PATCH` echoes its body and `If-Match`.
async fn page_section(
    UrlPath((page, section)): UrlPath<(String, String)>,
    headers: HeaderMap,
    body: Option<axum::Json<Value>>,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if page != "ops" || section != "settings" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let if_match = headers.get("if-match").and_then(|value| value.to_str().ok());
    match body {
        Some(axum::Json(body)) => {
            axum::Json(json!({ "data": body, "if_match": if_match, "version": "v2", "editable": true })).into_response()
        }
        None => axum::Json(json!({ "data": { "shop_name": "Shop" }, "labels": {}, "version": "v1", "editable": true }))
            .into_response(),
    }
}

fn widget_item(id: &str) -> Value {
    json!({ "id": id, "kind": if id.starts_with("metric:") { "metric" } else { "widget" }, "title": id, "range": null,
            "ranges": [], "computed_at": "2026-12-03T10:00:00Z",
            "data": { "kind": "value", "value": "9007199254740993", "format": { "type": "number", "decimals": 0, "unit": null } } })
}

async fn widgets(Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let ids: Vec<String> = query.iter().find(|(key, _)| key == "ids").map_or_else(
        || vec!["pending".to_owned(), "metric:orders:revenue".to_owned()],
        |(_, ids)| ids.split(',').map(str::to_owned).collect(),
    );
    axum::Json(json!({ "data": ids.iter().map(|id| widget_item(id)).collect::<Vec<_>>(), "query": query }))
        .into_response()
}

async fn widget(
    UrlPath(id): UrlPath<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    // The CSV, echoing the query.
    if query.iter().any(|(key, value)| key == "format" && value == "csv") {
        return csv_item(&id, &query);
    }
    // An item's own failure comes as its envelope.
    if id == "over-cap" {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "data": { "id": "over-cap", "kind": "widget", "error": {
                "code": "invalid",
                "message": "Widget `over-cap` reads 1 to 50 rows (its `max_rows`), not 51.",
            } } })),
        )
            .into_response();
    }
    if id != "pending" && id != "metric:orders:revenue" {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response();
    }
    axum::Json(json!({ "data": widget_item(&id) })).into_response()
}

/// An item's CSV; `quiet` offers none (`400`).
fn csv_item(id: &str, query: &[(String, String)]) -> Response {
    if id == "quiet" {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(
                json!({ "error": { "code": "bad_request", "message": "This item can't be downloaded as CSV." } }),
            ),
        )
            .into_response();
    }
    let echoed: Vec<String> = query.iter().map(|(key, value)| format!("{key}={value}")).collect();
    (
        [("content-type", "text/csv; charset=utf-8")],
        format!("item,query\n{id},{}\n", echoed.join("&")),
    )
        .into_response()
}

/// One page item (its CSV only, here).
async fn page_item(
    UrlPath((page, item)): UrlPath<(String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if query.iter().any(|(key, value)| key == "format" && value == "csv") {
        return csv_item(&format!("{page}/{item}"), &query);
    }
    axum::Json(json!({ "data": widget_item(&item) })).into_response()
}

/// A record's widgets; record `8` has none the caller may see (`404`).
async fn record_widgets(
    UrlPath((_slug, id)): UrlPath<(String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if id == "8" {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response();
    }
    let mut item = widget_item("stock");
    item["query"] = json!(query);
    axum::Json(json!({ "data": [item] })).into_response()
}

// Uploads and downloads.

/// One multipart part's header and content: `(index of its header, content)`.
fn part<'a>(body: &'a [u8], name: &str) -> Option<(usize, &'a [u8])> {
    let needle = format!("name=\"{name}\"");
    let at = body
        .windows(needle.len())
        .position(|window| window == needle.as_bytes())?;
    let start = at + body[at..].windows(4).position(|window| window == b"\r\n\r\n")? + 4;
    let end = start + body[start..].windows(4).position(|window| window == b"\r\n--")?;
    Some((at, &body[start..end]))
}

/// `POST /uploads`: multipart with the text parts first (else `422`); the token names the field.
async fn upload(headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let multipart = headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("multipart/form-data; boundary="));
    let (resource, field, file) = (part(&body, "resource"), part(&body, "field"), part(&body, "file"));
    let (Some((resource_at, resource)), Some((field_at, field)), Some((file_at, file))) = (resource, field, file)
    else {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    };
    if !multipart || resource_at > file_at || field_at > file_at {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(json!({ "error": { "code": "validation_failed", "message": "Text parts come first." } })),
        )
            .into_response();
    }
    let text = String::from_utf8_lossy(&body[file_at..]);
    let name = text
        .split("filename=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_default();
    let field = String::from_utf8_lossy(field);
    (
        StatusCode::CREATED,
        axum::Json(
            json!({ "upload": format!("upl_{field}"), "name": name, "type": "image/png", "size": file.len(),
                           "expires_at": QUEUED_AT, "resource": String::from_utf8_lossy(resource) }),
        ),
    )
        .into_response()
}

/// `GET /resources/{slug}/records/{id}/files/{field}`: `image` is whole, `evil` names a path outside the
/// directory, `short` ends 90 bytes before its `Content-Length`, `slow` waits for `release`.
async fn record_file(
    State(hits): State<Arc<Hits>>,
    UrlPath((_slug, _id, field)): UrlPath<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let attachment = |name: &str| format!("attachment; filename=\"file.png\"; filename*=UTF-8''{name}");
    let streamed = |length: usize, disposition: String, chunks: Vec<Result<Vec<u8>, std::io::Error>>, wait: bool| {
        let hits = Arc::clone(&hits);
        let stream = futures::stream::iter(chunks.into_iter().enumerate()).then(move |(index, chunk)| {
            let hits = Arc::clone(&hits);
            async move {
                if wait && index > 0 {
                    for _ in 0..1000 {
                        if hits.release.load(Ordering::SeqCst) {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                }
                chunk
            }
        });
        Response::builder()
            .header("content-type", "application/octet-stream")
            .header("content-length", length.to_string())
            .header("content-disposition", disposition)
            .body(axum::body::Body::from_stream(stream))
            .unwrap()
    };
    match field.as_str() {
        "image" => streamed(9, attachment("Mug.png"), vec![Ok(b"PNG-BYTES".to_vec())], false),
        "evil" => streamed(4, attachment("..%2F..%2Fevil.png"), vec![Ok(b"EVIL".to_vec())], false),
        "short" => streamed(
            100,
            attachment("short.png"),
            vec![Ok(vec![b'x'; 10]), Err(std::io::Error::other("cut"))],
            false,
        ),
        "slow" => streamed(
            8,
            attachment("slow.png"),
            vec![Ok(b"slow".to_vec()), Ok(b"done".to_vec())],
            true,
        ),
        _ => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response(),
    }
}

/// `GET /runs/{id}/artifact`, `/approvals/{id}/artifact` and `/artifacts/{id}`; id `1`
/// only, named after its route.
async fn artifact(UrlPath(id): UrlPath<String>, uri: axum::http::Uri, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let kind = uri.path().split('/').nth(4).unwrap_or_default().to_owned();
    if id.starts_with("r-chk-") || id.starts_with("r-imp-") {
        let body = format!("row,line,field,code,message\n3,4,quantity,invalid,{id}\n");
        return Response::builder()
            .header("content-type", "text/csv")
            .header("content-length", body.len().to_string())
            .header("content-disposition", "attachment; filename=\"errors.csv\"")
            .body(axum::body::Body::from(body))
            .unwrap();
    }
    if id != "1" {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response();
    }
    let body = format!("{kind}-xlsx");
    Response::builder()
        .header(
            "content-type",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )
        .header("content-length", body.len().to_string())
        .header("content-disposition", format!("attachment; filename=\"{kind}.xlsx\""))
        .body(axum::body::Body::from(body))
        .unwrap()
}

// --- Imports ---------------------------------------------------------------------------------------

/// The import actions on `imports-<scenario>`: the check queues `r-chk-<scenario>`; the commit
/// queues `r-imp-<scenario>`, except `approval` (it waits for an approver) and `refused` (`403`).
fn import_action(scenario: &str, name: &str) -> Response {
    let queued = |run: String| {
        (
            StatusCode::ACCEPTED,
            axum::Json(json!({ "status": "queued", "run_id": run, "queued_at": QUEUED_AT })),
        )
            .into_response()
    };
    match (name, scenario) {
        ("@import_check", "tripped") => (
            StatusCode::FORBIDDEN,
            axum::Json(
                json!({ "error": { "code": "forbidden", "key": "refusal.guardrail_tripped",
                "message": "This token hit a guardrail and can only read now." } }),
            ),
        )
            .into_response(),
        ("@import_check", _) => queued(format!("r-chk-{scenario}")),
        ("@import", "approval") => (
            StatusCode::ACCEPTED,
            axum::Json(
                json!({ "status": "pending_approval", "approval_id": "a9", "expires_at": QUEUED_AT,
                "confirm_by": null, "approver_roles": ["admin"] }),
            ),
        )
            .into_response(),
        ("@import", "refused") => (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "forbidden", "key": "refusal.read_only",
                "message": "This token is read-only." } })),
        )
            .into_response(),
        ("@import", "expired") => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(
                json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                "fields": { "check": ["This check has expired."] } } }),
            ),
        )
            .into_response(),
        ("@import", _) => queued(format!("r-imp-{scenario}")),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// An import run, ended: `invalid` has one invalid row (and rejects it in the commit), `failed`
/// fails its check; the others are clean.
fn import_run(id: &str) -> Option<Value> {
    let run = |id: &str, action: &str, status: &str, data: Value| {
        json!({ "id": id, "resource": "orders", "action": action, "action_label": "Import", "status": status,
                "progress": { "total": 3, "done": 3, "failed": 0, "skipped": 0 },
                "waiting_for_worker": false, "requested_by": "agent:1", "requested_by_kind": "agent",
                "queued_at": QUEUED_AT, "can_cancel": false, "result": { "data": data } })
    };
    if let Some(scenario) = id.strip_prefix("r-chk-") {
        let invalid = u64::from(scenario == "invalid");
        let report = json!({
            "kind": "import_check", "format": "csv", "mode": "create", "match_on": null,
            "file": { "name": "orders.csv", "size": 60 }, "rows": 2 + invalid, "would_create": 2,
            "would_update": 0, "unchanged": 0, "invalid": invalid, "would_write": 2, "codec_errors": 0,
            "write_bound": 2, "columns": ["number", "quantity"],
            "ignored_columns": [{ "column": "Notes", "reason": "unknown" }],
            "sample_errors": if invalid == 1 {
                json!([{ "row": 3, "line": 4, "field": "quantity", "code": "invalid", "message": "Must be a whole number." }])
            } else { json!([]) },
            "sample_changes": [], "samples_truncated": false, "errors_file": invalid == 1, "errors_truncated": false,
            "validate_hook": "none",
            "approval": { "required": scenario == "approval", "above": 1, "roles": ["admin"] },
            "commit_by": QUEUED_AT,
        });
        let status = if scenario == "failed" { "failed" } else { "succeeded" };
        return Some(run(id, "@import_check", status, report));
    }
    let scenario = id.strip_prefix("r-imp-")?;
    let rejected = u64::from(scenario == "invalid");
    let summary = json!({
        "kind": "import", "check": format!("r-chk-{scenario}"), "format": "csv", "mode": "create", "match_on": null,
        "file": { "name": "orders.csv", "size": 60 }, "rows": 2 + rejected, "created": 2, "updated": 0,
        "unchanged": 0, "rejected": rejected, "failed": 0, "not_attempted": 0, "denied": 0, "allowed_writes": 2,
        "outcomes": { "completed": 2, "rejected": [], "failed": [], "not_attempted": [], "truncated": false },
        "stopped": null, "errors_file": rejected == 1, "errors_truncated": false, "after_import": "none",
    });
    Some(run(id, "@import", "succeeded", summary))
}

async fn html_fallback() -> Response {
    ([("content-type", "text/html")], "<!doctype html><p>Welcome</p>").into_response()
}

/// Starts the mock API on a random port; returns its base URL and hit counters.
async fn search(Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    let hits = json!([{ "resource": "articles", "id": 2, "title": "Agents with guardrails", "subtitle": "in_review" }]);
    axum::Json(json!({ "data": hits, "query": query })).into_response()
}

/// `articles` streams two CSV lines (echoing the query); `page-views` streams 10,500 JSON lines in
/// chunks of 500, like the demo's large table; `big` is the bounded 422; `broken` ends mid-stream.
async fn export(
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if headers.get("accept").and_then(|value| value.to_str().ok()) == Some("application/json") {
        return (StatusCode::BAD_REQUEST, "exports don't ask for JSON").into_response();
    }
    match slug.as_str() {
        "big" => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(
                json!({ "error": { "code": "validation_failed", "message": "The given data was invalid.",
                "fields": { "filter": ["This export has more than 10,000 rows; narrow the filter."] } } }),
            ),
        )
            .into_response(),
        "page-views" => {
            let chunks: Vec<Result<String, std::io::Error>> = (0..21)
                .map(|chunk| {
                    Ok((chunk * 500..(chunk + 1) * 500)
                        .map(|id| format!("{{\"id\":{id},\"path\":\"/p/{id}\"}}\n"))
                        .collect())
                })
                .collect();
            axum::body::Body::from_stream(futures::stream::iter(chunks)).into_response()
        }
        "broken" => {
            let chunks: Vec<Result<String, std::io::Error>> =
                vec![Ok("id\n1\n".to_owned()), Err(std::io::Error::other("the disk is gone"))];
            axum::body::Body::from_stream(futures::stream::iter(chunks)).into_response()
        }
        _ => {
            let echo = query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            format!("id,title\n1,{echo}\n").into_response()
        }
    }
}

async fn echo(Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    axum::Json(json!({ "data": [], "query": query })).into_response()
}

/// A relation route that echoes its path and query; `sort=pivot.*` is the unknown-sort `403`
/// and a missing parent the masking `404`.
async fn related(
    UrlPath((slug, id, relation)): UrlPath<(String, String, String)>,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    if let Some((_, sort)) = query
        .iter()
        .find(|(key, value)| key == "sort" && value.starts_with("pivot."))
    {
        let message = format!("You can't sort by `{sort}`.");
        return (
            StatusCode::FORBIDDEN,
            axum::Json(json!({ "error": { "code": "forbidden", "message": message } })),
        )
            .into_response();
    }
    if id == "missing" {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "error": { "code": "not_found", "message": "Not found." } })),
        )
            .into_response();
    }
    axum::Json(json!({ "data": [{ "id": 3, "name": "Mugs" }], "page": 1, "per_page": 25, "total": 1, "path": [slug, id, relation], "query": query }))
        .into_response()
}

// ── Browser login ─────────────────────────────────────────────────────────────────────────────────

/// The mock's panels: `(web path, API path, MCP path)`. `main` sits at `/admin`, or at
/// `/ops` (flaw `ops`: an older single panel upgraded in place) or `/` (flaw `root`: a lone root panel).
fn panels(flaw: &str) -> [(&'static str, Option<&'static str>, Option<&'static str>); 3] {
    let main = match flaw {
        "ops" => "/ops",
        "root" => "",
        _ => "/admin",
    };
    [
        (main, Some("/api/admin/v2"), Some("/api/admin/mcp")),
        ("/support", Some("/api/support/v1"), None),
        ("/mcponly", None, Some("/api/mcponly/mcp")),
    ]
}

/// `/.well-known/…{path}`: the path-inserted authorization-server metadata of each panel, and the
/// protected-resource metadata of each Bearer API.
async fn well_known(State(hits): State<Arc<Hits>>, uri: axum::http::Uri) -> Response {
    let origin = hits.origin.get().unwrap().clone();
    let flaw = *hits.flaw.lock().unwrap();
    if flaw == "missing" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = uri.path();
    for (web, api, mcp) in panels(flaw) {
        let issuer = format!("{origin}{web}");
        if path == format!("/.well-known/oauth-authorization-server{web}") {
            let named = if flaw == "issuer" {
                format!("{origin}/elsewhere")
            } else {
                issuer.clone()
            };
            let token_endpoint = if flaw == "cross_origin" {
                "https://elsewhere.example.com/token".to_owned()
            } else {
                format!("{issuer}/oauth/token")
            };
            let mut resources = serde_json::Map::new();
            if let Some(api) = api {
                let api = if flaw == "foreign_api" {
                    format!("https://elsewhere.example.com{api}")
                } else {
                    format!("{origin}{api}")
                };
                resources.insert("api".into(), json!(api));
            }
            if let Some(mcp) = mcp {
                resources.insert("mcp".into(), json!(format!("{origin}{mcp}")));
            }
            return axum::Json(json!({
                "issuer": named,
                "authorization_endpoint": format!("{issuer}/authorize"),
                "token_endpoint": token_endpoint,
                "revocation_endpoint": format!("{issuer}/oauth/revoke"),
                "code_challenge_methods_supported": ["S256"],
                "backroom_resources": resources,
            }))
            .into_response();
        }
        if let Some(api) = api
            && path == format!("/.well-known/oauth-protected-resource{api}")
        {
            let resource = if flaw == "resource" {
                format!("{origin}{api}/v2")
            } else {
                format!("{origin}{api}")
            };
            let server = if flaw == "issuer_query" {
                format!("{issuer}?tenant=1")
            } else {
                issuer.clone()
            };
            return axum::Json(
                json!({ "resource": resource, "authorization_servers": [server], "bearer_methods_supported": ["header"] }),
            )
            .into_response();
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

/// The previous default API: the panel answers that it moved (`api_version`, naming the new base's
/// path). Flaw `own_v1`: an app mounted its own API there, which serves `/schema`. Flaw `loop`: the
/// answer names the previous base itself.
async fn previous_api(State(hits): State<Arc<Hits>>, headers: HeaderMap, uri: axum::http::Uri) -> Response {
    let flaw = *hits.flaw.lock().unwrap();
    if flaw == "own_v1" {
        if uri.path() == "/api/admin/v1/schema" {
            hits.own_v1.fetch_add(1, Ordering::SeqCst);
            return schema(State(hits), headers).await;
        }
        return StatusCode::NOT_FOUND.into_response();
    }
    hits.moved.fetch_add(1, Ordering::SeqCst);
    let base = if flaw == "loop" {
        "/api/admin/v1"
    } else {
        "/api/admin/v2"
    };
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({ "error": {
            "code": "api_version",
            "message": format!("This API moved to {base}. Update the client."),
            "params": { "base": base },
        } })),
    )
        .into_response()
}

fn oauth_refusal(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": error }))).into_response()
}

async fn oauth_token(
    State(hits): State<Arc<Hits>>,
    uri: axum::http::Uri,
    axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    use base64::Engine as _;
    use sha2::Digest as _;
    let origin = hits.origin.get().unwrap().clone();
    let field = |name: &str| form.get(name).map(String::as_str);
    let verifier = field("code_verifier").unwrap_or_default();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    if field("grant_type") != Some("authorization_code")
        || field("client_id") != Some("backroom-cli")
        || field("resource") != Some(&format!("{origin}{}", api_of(&hits, uri.path())))
        || !field("redirect_uri").is_some_and(|uri| uri.starts_with("http://127.0.0.1:") && uri.ends_with("/callback"))
    {
        return oauth_refusal("invalid_request");
    }
    if field("code") != Some("good-code") || verifier.len() != 64 || challenge != *hits.challenge.lock().unwrap() {
        return oauth_refusal("invalid_grant");
    }
    axum::Json(json!({ "access_token": TOKEN, "token_type": "Bearer", "expires_in": 3600 })).into_response()
}

/// The Bearer API of the panel whose OAuth endpoint `path` is.
fn api_of(hits: &Hits, path: &str) -> &'static str {
    let flaw = *hits.flaw.lock().unwrap();
    panels(flaw)
        .into_iter()
        .find(|(web, _, _)| path == format!("{web}/oauth/token") || path == format!("{web}/oauth/revoke"))
        .and_then(|(_, api, _)| api)
        .unwrap_or("/nowhere")
}

async fn oauth_revoke(
    State(hits): State<Arc<Hits>>,
    uri: axum::http::Uri,
    axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    if hits.revoke_fails.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if form.get("client_id").map(String::as_str) != Some("backroom-cli")
        || form.get("token").map(String::as_str) != Some(TOKEN)
    {
        return oauth_refusal("invalid_request");
    }
    hits.revoked.fetch_add(1, Ordering::SeqCst);
    hits.revoked_at.lock().unwrap().push(uri.path().to_owned());
    StatusCode::OK.into_response()
}

async fn guardrails(State(hits): State<Arc<Hits>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return unauthorized();
    }
    match hits.guardrails.lock().unwrap().clone() {
        Some(data) => axum::Json(json!({ "data": data })).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Counts every request the mock receives.
async fn counted(
    State(hits): State<Arc<Hits>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    hits.requests.fetch_add(1, Ordering::SeqCst);
    next.run(request).await
}

/// The second mount's schema: the same answer, counted apart.
async fn support_schema(State(hits): State<Arc<Hits>>, headers: HeaderMap) -> Response {
    hits.support.fetch_add(1, Ordering::SeqCst);
    schema(State(hits), headers).await
}

fn serve() -> (String, Arc<Hits>) {
    let hits = Arc::new(Hits::default());
    let app = Router::new()
        .route("/api/admin/v2/schema", get(schema))
        .route("/api/admin/v2/schema/{*part}", get(schema_part))
        .route("/api/admin/v2/guardrails", get(guardrails))
        .route("/api/admin/v2/search", get(search))
        .route("/api/admin/v2/audit", get(echo))
        .route("/api/admin/v2/resources/{slug}/options", get(echo))
        .route("/api/admin/v2/resources/{slug}", get(list).post(create))
        .route("/api/admin/v2/resources/{slug}/actions/{name}", post(run_action))
        .route("/api/admin/v2/resources/{slug}/actions/{name}/dry-run", post(dry_run))
        .route(
            "/api/admin/v2/resources/{slug}/actions/{name}/prefill/{id}",
            get(prefill),
        )
        .route(
            "/api/admin/v2/resources/{slug}/actions/{name}/options/{input}",
            get(action_options),
        )
        .route("/api/admin/v2/notifications", post(notify))
        .route("/api/admin/v2/runs", get(runs))
        .route("/api/admin/v2/runs/{id}", get(run_get))
        .route("/api/admin/v2/runs/{id}/cancel", post(run_cancel))
        .route("/api/admin/v2/resources/{slug}/export", get(export))
        .route("/api/admin/v2/resources/{slug}/records/{id}/tabs/{tab}", get(related))
        .route(
            "/api/admin/v2/resources/{slug}/records/{id}/relations/{relation}",
            get(related),
        )
        .route(
            "/api/admin/v2/resources/{slug}/records/{id}",
            get(record).patch(update).delete(remove),
        )
        .route("/api/admin/v2/resources/{slug}/records/{id}/duplicate", get(duplicate))
        .route("/api/admin/v2/resources/{slug}/dry-run", post(crud_dry_run))
        .route(
            "/api/admin/v2/resources/{slug}/records/{id}/dry-run",
            axum::routing::patch(crud_dry_run).delete(crud_dry_run),
        )
        .route(
            "/api/admin/v2/resources/{slug}/records/{id}/widgets",
            get(record_widgets),
        )
        .route("/api/admin/v2/resources/{slug}/list-widgets", get(list_widgets))
        .route("/api/admin/v2/resources/{slug}/aggregate", get(aggregate))
        .route("/api/admin/v2/uploads", post(upload))
        .route(
            "/api/admin/v2/resources/{slug}/records/{id}/files/{field}",
            get(record_file),
        )
        .route("/api/admin/v2/runs/{id}/artifact", get(artifact))
        .route("/api/admin/v2/approvals/{id}/artifact", get(artifact))
        .route("/api/admin/v2/artifacts/{id}", get(artifact))
        .route("/api/admin/v2/approvals", get(approvals))
        .route("/api/admin/v2/approvals/waiting", get(approvals_waiting))
        .route("/api/admin/v2/approvals/{id}/withdraw", post(approvals_withdraw))
        .route("/api/admin/v2/tokens", get(tokens_index).post(tokens_store))
        .route("/api/admin/v2/tokens/{id}", axum::routing::delete(tokens_destroy))
        .route("/api/admin/v2/metrics/{slug}", get(metrics))
        .route("/api/admin/v2/metrics/{slug}/{name}", get(metrics))
        .route("/api/admin/v2/widgets", get(widgets))
        .route("/api/admin/v2/pages/{page}/items", get(page_items))
        .route("/api/admin/v2/pages/{page}/items/{item}", get(page_item))
        .route(
            "/api/admin/v2/pages/{page}/sections/{section}",
            get(page_section).patch(page_section),
        )
        .route("/api/admin/v2/widgets/{id}", get(widget))
        .route("/html/api/admin/v2/schema", get(html_fallback))
        // Every panel's metadata, token and revocation endpoints.
        .route("/.well-known/{*path}", get(well_known))
        .route("/api/support/v1/schema", get(support_schema))
        .route("/api/admin/v1", axum::routing::any(previous_api))
        .route("/api/admin/v1/{*rest}", axum::routing::any(previous_api))
        .route("/oauth/token", post(oauth_token))
        .route("/oauth/revoke", post(oauth_revoke))
        .route("/{web}/oauth/token", post(oauth_token))
        .route("/{web}/oauth/revoke", post(oauth_revoke))
        .layer(axum::middleware::from_fn_with_state(hits.clone(), counted))
        .with_state(hits.clone());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    hits.origin.set(url.clone()).unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    (url, hits)
}

/// A fresh, isolated home for config and cache, deleted when the test ends (a panic included),
/// so test runs don't pile directories up in the temp dir.
fn home(name: &str) -> Home {
    Home(
        tempfile::Builder::new()
            .prefix(&format!("backroom-cli-{name}-"))
            .tempdir()
            .unwrap(),
    )
}

struct Home(tempfile::TempDir);

impl std::ops::Deref for Home {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

fn backroom(home: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    backroom_env(home, args, stdin, &[])
}

/// [`backroom`] with the variables `env` set.
fn backroom_env(home: &Path, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_backroom"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env_remove("BACKROOM_URL")
        .env_remove("BACKROOM_TOKEN")
        .env_remove("BACKROOM_PROFILE")
        .env_remove("BACKROOM_API_BASE")
        .envs(env.iter().copied())
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = stdin {
        // A command that refuses its flags exits without reading stdin, so the write can find the pipe
        // already closed. Its exit status is what the test checks.
        match child.stdin.take().unwrap().write_all(text.as_bytes()) {
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
            written => written.unwrap(),
        }
    }
    child.wait_with_output().unwrap()
}

fn json_stdout(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn login(home: &Path, url: &str) {
    let output = backroom(
        home,
        &["login", "--url", url, "--token-stdin"],
        Some(&format!("{TOKEN}\n")),
    );
    let body = json_stdout(&output);
    assert_eq!(body["profile"], "default");
    assert_eq!(body["actor"], "agent:1");
}

#[test]
fn login_with_token_stdin_writes_a_private_profile() {
    let (url, _) = serve();
    let home = home("login");
    login(&home, &url);

    let path = home.join("config/backroom/config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(TOKEN) && text.contains(&url), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let profiles = json_stdout(&backroom(&home, &["profile", "list"], None));
    assert_eq!(profiles, json!([{ "name": "default", "url": url, "current": true }]));
}

/// `list --help` says how paging works and which filter operators there are, and `--wait`'s help
/// says each line is a bare run, unlike `runs get`'s `{"data": …}`.
#[test]
fn list_help_explains_paging_and_wait_lines_are_bare_runs() {
    let home = home("help-paging");
    let help = backroom(&home, &["list", "--help"], None);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(help.status.success(), "{text}");
    assert!(
        text.contains("--page <PAGE>") && text.contains("The page to show, from 1"),
        "{text}"
    );
    assert!(
        text.contains("--per-page <PER_PAGE>") && text.contains("1 to 100"),
        "{text}"
    );
    assert!(text.contains("has_more"), "{text}");
    assert!(
        text.contains("--cursor <CURSOR>") && text.contains("next_cursor"),
        "{text}"
    );
    // `--filter` names every operator the server takes, the period and relation ones too.
    for operator in ["within", "last_month", "has_none"] {
        assert!(text.contains(operator), "--filter help lacks `{operator}`: {text}");
    }
    for args in [&["run", "--help"][..], &["runs", "get", "--help"][..]] {
        let help = backroom(&home, args, None);
        let text = String::from_utf8_lossy(&help.stdout);
        assert!(text.contains("bare run object"), "{args:?}: {text}");
    }
}

/// Every write verb that takes `--idempotency-key` says what it does.
#[test]
fn idempotency_keys_are_documented_on_every_verb() {
    let home = home("help-keys");
    for verb in ["restore", "attach", "detach", "delete", "run", "create"] {
        let help = backroom(&home, &[verb, "--help"], None);
        let text = String::from_utf8_lossy(&help.stdout);
        assert!(help.status.success(), "{verb}: {text}");
        let line = text
            .lines()
            .skip_while(|line| !line.contains("--idempotency-key"))
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(line.contains("idempotent"), "{verb}: {line:?} in {text}");
    }
}

/// `run --reason` goes beside the action's input, whose own `reason` it never touches.
#[test]
fn a_runs_reason_goes_beside_its_input() {
    let (url, _) = serve();
    let home = home("run-reason");
    login(&home, &url);
    let args = [
        "run",
        "orders",
        "ship",
        "--target",
        "7",
        "--data",
        r#"{"reason":"theirs"}"#,
    ];
    let args = [&args[..], &["--reason", "A customer asked.", "--dry-run"][..]].concat();
    let sent = json_stdout_any(&backroom(&home, &args, None));
    assert_eq!(
        sent["received"],
        json!({ "target_ids": ["7"], "input": { "reason": "theirs" }, "reason": "A customer asked." }),
        "{sent}"
    );
}

/// A dry run whose `refused` says the real call would be refused exits 3, as that refusal would;
/// one without exits 0. A queued run without `--wait` has started (0), a replayed rejected
/// approval ended badly (5).
#[test]
fn dry_run_refusals_and_receipts_set_the_exit_code() {
    let (url, _) = serve();
    let home = home("dry-refused");
    login(&home, &url);
    let refused = backroom(
        &home,
        &[
            "update",
            "articles",
            "1",
            "--data",
            r#"{"lines":{"rows":[],"version":"v1"}}"#,
            "--dry-run",
        ],
        None,
    );
    assert_eq!(refused.status.code(), Some(3), "a refused dry run exits 3");
    let body = json_stdout_any(&refused);
    assert_eq!(body["refused"], "confirmation_unsupported");
    assert!(body["refusal_message"].is_string(), "{body}");
    let fine = backroom(
        &home,
        &["update", "articles", "1", "--data", r#"{"title":"Fine"}"#, "--dry-run"],
        None,
    );
    assert_eq!(fine.status.code(), Some(0));
    let queued = backroom(&home, &["run", "articles", "queue-ok", "--target", "1"], None);
    assert_eq!(queued.status.code(), Some(0), "a queued run has started");
    let rejected = backroom(&home, &["run", "articles", "replay-rejected", "--target", "1"], None);
    assert_eq!(rejected.status.code(), Some(5), "a replayed rejected approval");
    let restored = backroom(&home, &["restore", "orders", "1"], None);
    assert_eq!(restored.status.code(), Some(0));
}

#[test]
fn login_rejects_a_bad_token_without_saving() {
    let (url, _) = serve();
    let home = home("bad-login");
    let output = backroom(&home, &["login", "--url", &url, "--token-stdin"], Some("bkrm_wrong"));
    assert_eq!(output.status.code(), Some(3));
    assert!(!home.join("config/backroom/config.toml").exists());
}

#[test]
fn piped_output_is_json_and_filters_use_the_api_syntax() {
    let (url, _) = serve();
    let home = home("list");
    login(&home, &url);

    let page = json_stdout(&backroom(
        &home,
        &[
            "list",
            "articles",
            "--sort",
            "-title",
            "--filter",
            "status[ne]=draft",
            "--filter",
            "author_id=7",
        ],
        None,
    ));
    assert_eq!(page["data"][0]["title"], "Hello");
    assert_eq!(
        page["query"],
        json!([
            ["sort", "-title"],
            ["filter[status][ne]", "draft"],
            ["filter[author_id]", "7"]
        ])
    );
}

#[test]
fn a_cursor_continues_a_list_and_excludes_paging_by_number() {
    let (url, _) = serve();
    let home = home("list-cursor");
    login(&home, &url);
    let page = json_stdout(&backroom(
        &home,
        &["list", "articles", "--cursor", "AbC-_9", "--per-page", "2"],
        None,
    ));
    assert_eq!(page["query"], json!([["cursor", "AbC-_9"], ["per_page", "2"]]));
    for clash in [&["--page", "2"][..], &["--widgets"][..], &["--group-by", "status"][..]] {
        let mut args = vec!["list", "articles", "--cursor", "AbC-_9"];
        args.extend_from_slice(clash);
        let refused = backroom(&home, &args, None);
        assert_eq!(refused.status.code(), Some(2), "{clash:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("cannot be used with"),
            "{clash:?}"
        );
    }
}

#[test]
fn search_sends_the_query_and_the_per_resource_limit() {
    let (url, _) = serve();
    let home = home("search");
    login(&home, &url);
    let found = json_stdout(&backroom(&home, &["search", "guard", "--limit", "3"], None));
    assert_eq!(found["data"][0]["title"], "Agents with guardrails");
    assert_eq!(found["query"], json!([["q", "guard"], ["limit", "3"]]));
}

#[test]
fn the_schema_is_cached_and_revalidated_with_etags() {
    // The `revalidate` exchange's two answers, which the mock's `/schema` gives.
    assert_eq!(exchange_step("revalidate", "first")["reply"]["status"], 200);
    assert_eq!(exchange_step("revalidate", "again")["reply"]["status"], 304);
    let (url, hits) = serve();
    let home = home("schema");
    login(&home, &url);
    let after_login = hits.schema_200.load(Ordering::SeqCst);

    let first = json_stdout(&backroom(&home, &["schema"], None));
    let second = json_stdout(&backroom(&home, &["schema"], None));
    assert_eq!(first, second);
    assert_eq!(first["panel"]["brand"], "Test");
    assert_eq!(hits.schema_200.load(Ordering::SeqCst), after_login + 1);
    assert_eq!(hits.schema_304.load(Ordering::SeqCst), 1);

    // The cache file never holds the raw token.
    for entry in std::fs::read_dir(home.join("cache/backroom")).unwrap() {
        let entry = entry.unwrap();
        assert!(!entry.file_name().to_string_lossy().contains(TOKEN));
        assert!(!std::fs::read_to_string(entry.path()).unwrap().contains(TOKEN));
    }

    json_stdout(&backroom(&home, &["schema", "--refresh"], None));
    assert_eq!(hits.schema_200.load(Ordering::SeqCst), after_login + 2);
}

/// The parts of the schema the panel was asked for since the last time, and what each got.
fn parts(hits: &Hits) -> Vec<(String, u16)> {
    std::mem::take(&mut *hits.parts.lock().unwrap())
}

fn got(parts: &[(&str, u16)]) -> Vec<(String, u16)> {
    parts
        .iter()
        .map(|(part, status)| ((*part).to_owned(), *status))
        .collect()
}

/// One part of the schema costs that part: the index says whether it is a resource or a page, and
/// both are kept and revalidated by themselves.
#[test]
fn a_part_of_the_schema_is_read_alone() {
    let (url, hits) = serve();
    hits.in_parts.store(true, Ordering::SeqCst);
    let home = home("parts");
    login(&home, &url);
    // The login reads the whole of it, uncached, to say who signed in.
    assert_eq!((parts(&hits), hits.schema_200.swap(0, Ordering::SeqCst)), (vec![], 1));

    let index = json_stdout(&backroom(&home, &["schema", "--index"], None));
    assert_eq!(index["schema_paths"]["index"], "/schema/index");
    assert_eq!(parts(&hits), got(&[("index", 200)]));

    let articles = json_stdout(&backroom(&home, &["schema", "articles"], None));
    assert_eq!(articles, whole_schema()["resources"][0]);
    assert_eq!(parts(&hits), got(&[("index", 304), ("resources/articles", 200)]));
    assert_eq!(json_stdout(&backroom(&home, &["schema", "articles"], None)), articles);
    assert_eq!(parts(&hits), got(&[("index", 304), ("resources/articles", 304)]));
    json_stdout(&backroom(&home, &["schema", "articles", "--refresh"], None));
    assert_eq!(parts(&hits), got(&[("index", 200), ("resources/articles", 200)]));

    for page in ["ops", "page.ops"] {
        let found = json_stdout(&backroom(&home, &["schema", page], None));
        assert_eq!(found, whole_schema()["pages"][0], "{page}");
        assert_eq!(parts(&hits).last().unwrap().0, "pages/ops", "{page}");
    }
    // What the index holds itself.
    let actor = json_stdout(&backroom(&home, &["schema", "actor"], None));
    assert_eq!(actor["id"], "agent:1");
    assert_eq!(parts(&hits), got(&[("index", 304)]));
    assert_eq!(hits.schema_200.load(Ordering::SeqCst), 0, "the whole schema was read");

    json_stdout(&backroom(&home, &["schema", "--index", "--refresh"], None));
    assert_eq!(parts(&hits), got(&[("index", 200)]));

    // Anything else is in the whole schema or nowhere, and then the names there are come with it.
    // The lists themselves aren't parts, though the index has them.
    for (at, name) in ["nope", "resources", "pages"].into_iter().enumerate() {
        let unknown = backroom(&home, &["schema", name], None);
        assert_eq!(unknown.status.code(), Some(1), "{name}");
        let said: Value = serde_json::from_slice(&unknown.stdout).unwrap();
        let known = said["error"]["known"].as_array().unwrap();
        for name in ["articles", "page.ops", "panel"] {
            assert!(known.contains(&json!(name)), "{name}: {said}");
        }
        assert_eq!(hits.schema_200.load(Ordering::SeqCst), 1);
        assert_eq!(hits.schema_304.load(Ordering::SeqCst), at);
    }
    let conventions = json_stdout(&backroom(&home, &["schema", "conventions"], None));
    assert_eq!(conventions, json!({ "ids": "Strings." }));
    // The bare command is the whole of it.
    assert_eq!(json_stdout(&backroom(&home, &["schema"], None)), whole_schema());
    let clash = backroom(&home, &["schema", "articles", "--index"], None);
    assert_eq!(clash.status.code(), Some(2));
}

/// The commands that need one resource, one page or the names read no more than that.
#[test]
fn commands_read_only_the_part_they_need() {
    let (url, hits) = serve();
    hits.in_parts.store(true, Ordering::SeqCst);
    let home = home("parts-commands");
    login(&home, &url);
    hits.schema_200.store(0, Ordering::SeqCst);
    let whoami = json_stdout(&backroom(&home, &["whoami"], None));
    assert_eq!(whoami["actor"]["id"], "agent:1");
    let pages = json_stdout(&backroom(&home, &["pages"], None));
    assert_eq!(pages, json!([{ "id": "ops", "title": "Ops", "group": "Shop" }]));
    assert_eq!(parts(&hits), got(&[("index", 200), ("index", 304)]));
    let page = json_stdout(&backroom(&home, &["page", "ops"], None));
    assert_eq!(page["title"], "Ops");
    assert_eq!(parts(&hits), got(&[("pages/ops", 200)]));
    assert_eq!(hits.schema_200.load(Ordering::SeqCst), 0, "the whole schema was read");
}

/// An older panel has the whole schema only: every form of the command answers from it.
#[test]
fn an_older_panel_answers_from_its_whole_schema() {
    let (url, hits) = serve();
    let home = home("parts-older");
    login(&home, &url);
    parts(&hits);
    let index = json_stdout(&backroom(&home, &["schema", "--index"], None));
    assert_eq!(index["resources"][0]["actions"], json!(["rotate", "publish"]));
    assert_eq!(
        index["pages"][0]["actions"],
        json!([{ "resource": "articles", "action": "publish" }, { "resource": "page.ops", "action": "import_files" }])
    );
    assert_eq!(index["schema_paths"], json!({ "full": "/schema" }));
    assert_eq!(parts(&hits), got(&[("index", 404)]));
    let articles = json_stdout(&backroom(&home, &["schema", "articles"], None));
    assert_eq!(articles, whole_schema()["resources"][0]);
    assert_eq!(parts(&hits), got(&[("index", 404)]));
}

fn sha256(text: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A panel that moved its API is followed before its `404` could read as an older panel's.
#[test]
fn a_moved_panel_is_followed_before_it_seems_old() {
    let (url, hits) = serve();
    hits.in_parts.store(true, Ordering::SeqCst);
    let home = home_with_base("parts-moved", &url, "/api/admin/v1");
    let articles = json_stdout(&backroom(&home, &["schema", "articles"], None));
    assert_eq!(articles, whole_schema()["resources"][0]);
    assert_eq!(parts(&hits), got(&[("index", 200), ("resources/articles", 200)]));
    assert_eq!(hits.schema_200.load(Ordering::SeqCst), 0);
    // What was read on the way is kept for the base the profile has now.
    assert_eq!(json_stdout(&backroom(&home, &["schema", "articles"], None)), articles);
    assert_eq!(parts(&hits), got(&[("index", 304), ("resources/articles", 304)]));
    // So is what the old base's cache had, when the panel says that it still holds.
    let config = home.join("config/backroom/config.toml");
    let new = std::fs::read_to_string(&config).unwrap();
    let old = new.replace("/api/admin/v2", "/api/admin/v1");
    assert_ne!(old, new);
    std::fs::write(&config, old).unwrap();
    let cache = home.join("cache/backroom");
    let kept = |api: &str| {
        let key = format!("{url}\n{url}{api}\n{}\n/schema/index", sha256(TOKEN));
        cache.join(format!("{}.json", sha256(&key)))
    };
    assert!(kept("/api/admin/v1").exists());
    std::fs::remove_file(kept("/api/admin/v2")).unwrap();
    for _ in 0..2 {
        assert_eq!(json_stdout(&backroom(&home, &["schema", "articles"], None)), articles);
        assert_eq!(parts(&hits), got(&[("index", 304), ("resources/articles", 304)]));
    }
}

/// Piped, a `422` prints its whole envelope on stdout, `paths`
/// included, and exits 1. The terminal's text lines (`variants[3].sku: …`) are `main.rs`'s unit
/// test `nested_problems_print_by_path_in_place_of_their_summary`, since a test's stderr is a pipe.
#[test]
fn nested_problems_keep_their_paths_when_piped() {
    let (url, _) = serve();
    let home = home("paths");
    login(&home, &url);
    let refused = backroom(
        &home,
        &["create", "products", "--data", r#"{"variants":[{},{},{},{"sku":"x"}]}"#],
        None,
    );
    assert_eq!(refused.status.code(), Some(1));
    let body: Value = serde_json::from_slice(&refused.stdout).expect("the envelope on stdout");
    assert_eq!(
        body["error"]["paths"],
        json!([
            { "field": "variants", "path": [3, "sku"], "message": "Too long: at most 64 characters." },
            { "field": "attributes", "path": ["a.b"], "message": "Too long: at most 200 characters." },
        ])
    );
    assert_eq!(
        body["error"]["fields"]["gift_message"],
        json!(["Only used when Gift is Yes."])
    );
}

#[test]
fn bodies_come_from_data_or_stdin_and_actions_default_to_empty_input() {
    let (url, _) = serve();
    let home = home("bodies");
    login(&home, &url);

    let created = json_stdout(&backroom(
        &home,
        &["create", "articles", "--data", r#"{"title":"A"}"#],
        None,
    ));
    assert_eq!(created["data"]["received"], json!({ "title": "A" }));

    let created = json_stdout(&backroom(&home, &["create", "articles"], Some(r#"{"title":"B"}"#)));
    assert_eq!(created["data"]["received"], json!({ "title": "B" }));

    // Waiting for an approver exits 6 without `--wait` too, as a delete waiting for its owner's
    // confirmation does.
    let ran = backroom(
        &home,
        &["run", "articles", "publish", "--target", "1", "--target", "2"],
        None,
    );
    assert_eq!(ran.status.code(), Some(6), "a pending approval exits 6");
    let ran = json_stdout_any(&ran);
    assert_eq!(ran["status"], "pending_approval");
    assert_eq!(ran["approver_roles"], json!(["admin"]));
    assert_eq!(ran["received"], json!({ "target_ids": ["1", "2"], "input": {} }));

    let invalid = backroom(&home, &["create", "articles", "--data", "[1]"], None);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("JSON object"));
}

/// A pipe `run` was only started with isn't its body: one that never closes doesn't hold it, and a
/// loop's own list is left for the loop. `--input -` asks for it.
#[test]
fn run_reads_stdin_only_when_told_to() {
    let (url, hits) = serve();
    let home = home("run-stdin");
    login(&home, &url);
    let command = |program: &str| {
        let mut command = Command::new(program);
        command
            .env("HOME", &*home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env_remove("BACKROOM_URL")
            .env_remove("BACKROOM_TOKEN")
            .env_remove("BACKROOM_PROFILE")
            .env_remove("BACKROOM_API_BASE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    };

    let mut idle = command(env!("CARGO_BIN_EXE_backroom"))
        .args(["run", "articles", "touch", "--target", "1"])
        .spawn()
        .unwrap();
    let held = idle.stdin.take();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = idle.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(20) {
            idle.kill().unwrap();
            panic!("`run` waits for a pipe nobody writes to");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    drop(held);
    assert!(status.success());

    let before = hits.actions.load(Ordering::SeqCst);
    let script = format!(
        "while read -r id; do '{}' run articles touch --target \"$id\" || exit 1; done",
        env!("CARGO_BIN_EXE_backroom")
    );
    let mut looped = command("sh").args(["-c", &script]).spawn().unwrap();
    looped.stdin.take().unwrap().write_all(b"1\n2\n3\n").unwrap();
    let looped = looped.wait_with_output().unwrap();
    assert!(looped.status.success(), "{}", String::from_utf8_lossy(&looped.stderr));
    assert_eq!(hits.actions.load(Ordering::SeqCst) - before, 3);

    let run = |extra: &[&str], stdin: Option<&str>| {
        backroom(&home, &[&["run", "articles", "annotate"], extra].concat(), stdin)
    };
    let asked = run(&["--target", "1", "--input", "-"], Some(r#"{"note":"x"}"#));
    assert_eq!(json_stdout(&asked)["result"], json!({ "note": "x" }));

    // An unread pipe: the refusal is the server's, and stderr says how to send a body.
    let hint = "hint: no body was sent; pass one with `--data JSON` or `--input FILE` (`--input -` reads stdin)";
    let unread = run(&["--target", "1"], Some(r#"{"note":"x"}"#));
    assert_eq!(unread.status.code(), Some(1));
    assert_eq!(
        json_stdout_any(&unread)["error"]["fields"]["note"],
        json!(["This field is required."])
    );
    assert!(String::from_utf8_lossy(&unread.stderr).contains(hint));
    // No hint for a body that was sent, or for a refusal that isn't about the input.
    for (extra, field) in [
        (&["--target", "1", "--data", "{}"][..], "note"),
        (&[][..], "target_ids"),
        (&["--all", "--filter", "total[bogus]=5000"][..], "filter.total"),
    ] {
        let refused = run(extra, None);
        assert!(json_stdout_any(&refused)["error"]["fields"].get(field).is_some());
        assert!(!String::from_utf8_lossy(&refused.stderr).contains("hint:"), "{field}");
    }
    // Nor from a command whose body is required: it read the pipe and sent it.
    let sent = backroom(&home, &["create", "products"], Some(r#"{"variants":[{}]}"#));
    assert_eq!(sent.status.code(), Some(1));
    assert!(json_stdout_any(&sent)["error"]["fields"].get("variants").is_some());
    assert!(!String::from_utf8_lossy(&sent.stderr).contains("hint:"));
}

#[test]
fn env_credentials_work_without_a_profile_and_deletes_need_yes_when_piped() {
    let (url, _) = serve();
    let home = home("env");
    let output = Command::new(env!("CARGO_BIN_EXE_backroom"))
        .args(["list", "articles"])
        .env("HOME", &*home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("BACKROOM_URL", &url)
        .env("BACKROOM_TOKEN", TOKEN)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(json_stdout(&output)["total"], 2);

    let refused = backroom(
        &home,
        &["--url", &url, "--token", TOKEN, "delete", "articles", "1"],
        None,
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));

    let missing = backroom(&home, &["list", "articles"], None);
    assert!(String::from_utf8_lossy(&missing.stderr).contains("backroom login"));
}

#[test]
fn a_successful_response_that_is_not_json_is_an_error() {
    let (url, _) = serve();
    let home = home("html");
    let html = format!("{url}/html");

    // The API base comes from the URL's origin; `--api-base` names another.
    let api_base = format!("{html}/api/admin/v2");
    let login = backroom(
        &home,
        &["login", "--url", &url, "--api-base", &api_base, "--token-stdin"],
        Some(TOKEN),
    );
    assert_eq!(
        login.status.code(),
        Some(1),
        "stdout: {}",
        String::from_utf8_lossy(&login.stdout)
    );
    assert!(String::from_utf8_lossy(&login.stderr).contains("JSON"));
    assert!(!home.join("config/backroom/config.toml").exists());

    // A path in `--url` no longer moves the API: the origin's is JSON.
    let schema = backroom(&home, &["--url", &html, "--token", TOKEN, "schema"], None);
    assert_eq!(
        schema.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&schema.stderr)
    );
}

/// `get --widgets [--range R]` adds the record's widgets; a record without widgets the
/// caller may see has none, and plain `get` doesn't ask.
#[test]
fn get_with_widgets_adds_the_records_widgets() {
    let (url, _) = serve();
    let home = home("record-widgets");
    login(&home, &url);

    let got = json_stdout(&backroom(
        &home,
        &["get", "products", "7", "--widgets", "--range", "30d"],
        None,
    ));
    assert_eq!(got["data"]["id"], "7", "{got}");
    assert_eq!(got["widgets"][0]["id"], "stock", "{got}");
    assert_eq!(got["widgets"][0]["query"], json!([["range", "30d"]]), "{got}");
    let none = json_stdout(&backroom(&home, &["get", "products", "8", "--widgets"], None));
    assert_eq!(none["widgets"], json!([]), "{none}");
    let plain = json_stdout(&backroom(&home, &["get", "products", "7"], None));
    assert!(plain.get("widgets").is_none(), "{plain}");
    let refused = backroom(&home, &["get", "products", "7", "--range", "30d"], None);
    assert_eq!(refused.status.code(), Some(2), "`--range` needs `--widgets`");
}

#[test]
fn versions_make_updates_and_deletes_conditional() {
    let (url, _) = serve();
    let home = home("versions");
    login(&home, &url);

    let got = backroom(&home, &["get", "articles", "1"], None);
    assert_eq!(json_stdout(&got)["version"], "v2");

    let stale = backroom(
        &home,
        &[
            "update",
            "articles",
            "1",
            "--data",
            r#"{"title":"x"}"#,
            "--if-version",
            "v1",
        ],
        None,
    );
    assert_eq!(stale.status.code(), Some(1));
    let body: Value = serde_json::from_slice(&stale.stdout).expect("the error body, as JSON");
    assert_eq!(body["error"]["code"], "record_changed");
    let fresh = backroom(
        &home,
        &[
            "update",
            "articles",
            "1",
            "--data",
            r#"{"title":"x"}"#,
            "--if-version",
            "v2",
        ],
        None,
    );
    assert_eq!(json_stdout(&fresh)["if_match"], "\"v2\"");
    let plain = backroom(&home, &["update", "articles", "1", "--data", r#"{"title":"x"}"#], None);
    assert_eq!(json_stdout(&plain)["if_match"], Value::Null);

    let refused = backroom(&home, &["delete", "articles", "1", "--yes", "--if-version", "v1"], None);
    assert_eq!(refused.status.code(), Some(1));
    let deleted = backroom(&home, &["delete", "articles", "1", "--yes", "--if-version", "v2"], None);
    assert_eq!(json_stdout(&deleted)["deleted"], true);

    let listed = backroom(
        &home,
        &[
            "approvals",
            "list",
            "--status",
            "pending",
            "--resource",
            "articles",
            "--record",
            "1",
        ],
        None,
    );
    assert_eq!(
        json_stdout(&listed)["query"],
        json!([["status", "pending"], ["resource", "articles"], ["record", "1"]])
    );
}

#[test]
fn metrics_take_a_resource_an_optional_name_and_a_range() {
    let (url, _) = serve();
    let home = home("metrics");
    login(&home, &url);

    let all = json_stdout(&backroom(&home, &["metrics", "orders"], None));
    assert_eq!(all["path"], json!([["slug", "orders"]]));
    assert_eq!(all["data"][0]["value"], 5);
    let one = json_stdout(&backroom(
        &home,
        &["metrics", "orders", "revenue", "--range", "mtd"],
        None,
    ));
    assert_eq!(one["path"], json!([["slug", "orders"], ["name", "revenue"]]));
    assert_eq!(one["query"], json!([["range", "mtd"]]));
}

/// `aggregate` maps its flags to the query (`--filter` as `list` parses it) and prints the item as
/// a table, as JSON, or streams its CSV.
#[test]
fn aggregate_maps_its_flags_to_the_query() {
    let (url, _) = serve();
    let home = home("aggregate");
    login(&home, &url);
    let flags = [
        "aggregate",
        "orders",
        "--measure",
        "sum:total",
        "--by",
        "placed_at:week",
        "--by",
        "status",
        "--over",
        "placed_at",
        "--range",
        "90d",
        "--top",
        "5",
        "--filter",
        "state=paid",
        "--filter",
        "total[gte]=10",
        "-q",
        "acme",
        "--view",
        "mine",
        "--trashed",
        "with",
    ];
    let mut json_flags = flags.to_vec();
    json_flags.extend(["--format", "json"]);
    let reply = json_stdout(&backroom(&home, &json_flags, None));
    assert_eq!(reply["data"]["id"], "aggregate:orders");
    assert_eq!(
        reply["query"],
        json!([
            ["measure", "sum:total"],
            ["by", "placed_at:week"],
            ["by", "status"],
            ["over", "placed_at"],
            ["range", "90d"],
            ["top", "5"],
            ["q", "acme"],
            ["view", "mine"],
            ["trashed", "with"],
            ["filter[state]", "paid"],
            ["filter[total][gte]", "10"],
        ])
    );

    let mut csv_flags = vec!["aggregate", "orders", "--measure", "count", "--by", "status"];
    csv_flags.extend(["--format", "csv"]);
    let csv = backroom(&home, &csv_flags, None);
    assert!(csv.status.success(), "{}", String::from_utf8_lossy(&csv.stderr));
    assert_eq!(
        String::from_utf8_lossy(&csv.stdout),
        "item,query\naggregate:orders,measure=count&by=status&format=csv\n"
    );

    let table = backroom(
        &home,
        &["aggregate", "orders", "--measure", "sum:total", "--by", "status"],
        None,
    );
    assert!(table.status.success(), "{}", String::from_utf8_lossy(&table.stderr));
    let text = String::from_utf8_lossy(&table.stdout);
    assert!(text.contains("Sum of Total by Status"), "{text}");

    let missing = backroom(&home, &["aggregate", "orders"], None);
    assert_eq!(missing.status.code(), Some(2), "`--measure` is required");
    let bad = backroom(
        &home,
        &["aggregate", "orders", "--measure", "count", "--filter", "nope"],
        None,
    );
    assert!(!bad.status.success());
    let help = backroom(&home, &["aggregate", "--help"], None);
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("sum:FIELD") && help.contains("created_at:week"), "{help}");
    assert!(help.contains("backroom schema <resource>"), "{help}");
}

// `list --widgets` reads the list widgets with the list's own flags.
#[test]
fn list_widgets_take_the_list_flags_and_a_range() {
    let (url, _) = serve();
    let home = home("list-widgets");
    login(&home, &url);
    let strip = json_stdout(&backroom(
        &home,
        &[
            "list",
            "tickets",
            "--widgets",
            "--range",
            "30d",
            "-q",
            "late",
            "--filter",
            "status=open",
            "--view",
            "big",
            "--trashed",
            "with",
            "--page",
            "2",
            "--sort",
            "-points",
        ],
        None,
    ));
    assert_eq!(strip["slug"], "tickets");
    assert_eq!(strip["data"][0]["id"], "synced");
    // The list's paging and sort don't apply to its widgets.
    assert_eq!(
        strip["query"],
        json!([
            ["q", "late"],
            ["view", "big"],
            ["trashed", "with"],
            ["range", "30d"],
            ["filter[status]", "open"]
        ])
    );
}

#[test]
fn lists_take_fields_views_and_no_count() {
    let (url, _) = serve();
    let home = home("list-m12");
    login(&home, &url);
    let page = json_stdout(&backroom(
        &home,
        &[
            "list",
            "orders",
            "--fields",
            "number,status",
            "--view",
            "unpaid",
            "--no-count",
        ],
        None,
    ));
    assert_eq!(
        page["query"],
        json!([["fields", "number,status"], ["view", "unpaid"], ["count", "false"]])
    );
}

/// `--sort` by a relation-derived field goes to the API as is; an absent one prints the
/// server's unknown-name refusal and exits non-zero.
#[test]
fn a_relation_sort_is_forwarded_and_an_absent_one_prints_the_refusal() {
    let (url, _) = serve();
    let home = home("list-m16");
    login(&home, &url);
    let page = json_stdout(&backroom(&home, &["list", "orders", "--sort", "-supplier_name"], None));
    assert_eq!(page["query"], json!([["sort", "-supplier_name"]]));
    let refused = backroom(&home, &["list", "orders", "--sort", "good_name"], None);
    assert!(!refused.status.success());
    // Piped output is JSON: the error envelope goes to stdout.
    let body = String::from_utf8_lossy(&refused.stdout);
    assert!(body.contains("You can't sort by `good_name`."), "{body}");
}

#[test]
fn exports_stream_to_stdout_or_a_file_and_fail_loudly() {
    let (url, _) = serve();
    let home = home("export");
    login(&home, &url);
    let output = backroom(
        &home,
        &[
            "export",
            "articles",
            "--format",
            "jsonl",
            "--view",
            "unpaid",
            "--filter",
            "status=draft",
        ],
        None,
    );
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "id,title\n1,format=jsonl&view=unpaid&filter[status]=draft\n"
    );

    let file = home.join("out.csv");
    let output = backroom(&home, &["export", "articles", "-o", file.to_str().unwrap()], None);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("id,title\n"));

    let refused_file = home.join("refused.csv");
    let refused = backroom(&home, &["export", "big", "-o", refused_file.to_str().unwrap()], None);
    assert!(!refused.status.success());
    assert!(!refused_file.exists(), "a refused export leaves no file behind");
    let refused = backroom(&home, &["export", "big"], None);
    assert!(!refused.status.success());
    let ended = backroom(&home, &["export", "broken"], None);
    assert!(!ended.status.success(), "a body that ends early exits non-zero");
    assert!(
        String::from_utf8_lossy(&ended.stderr).starts_with("error:"),
        "{}",
        String::from_utf8_lossy(&ended.stderr)
    );
}

/// `widgets <id> --format csv` and `page <id> --item <item> --format csv` write the body
/// to stdout; `--format csv` takes exactly one widget id; a refusal exits non-zero.
#[test]
fn item_csv_goes_to_stdout() {
    let (url, _) = serve();
    let home = home("item-csv");
    login(&home, &url);
    let output = backroom(
        &home,
        &["widgets", "pending", "--format", "csv", "--range", "30d"],
        None,
    );
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "item,query\npending,range=30d&format=csv\n"
    );
    let output = backroom(&home, &["page", "ops", "--item", "orders", "--format", "csv"], None);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "item,query\nops/orders,format=csv\n"
    );
    let several = backroom(&home, &["widgets", "a", "b", "--format", "csv"], None);
    assert!(!several.status.success());
    assert!(
        String::from_utf8_lossy(&several.stderr).contains("exactly one widget id"),
        "{}",
        String::from_utf8_lossy(&several.stderr)
    );
    let no_item = backroom(&home, &["page", "ops", "--format", "csv"], None);
    assert_eq!(no_item.status.code(), Some(2), "`--format` needs `--item`");
    let refused = backroom(&home, &["widgets", "quiet", "--format", "csv"], None);
    assert!(!refused.status.success());
    assert!(
        !String::from_utf8_lossy(&refused.stdout).contains("item,query"),
        "{}",
        String::from_utf8_lossy(&refused.stdout)
    );
}

/// The demo walkthrough's CLI case: an export past the bounded limit streams every line, and a
/// refused one exits non-zero printing the error envelope under `--json`.
#[test]
fn a_large_export_streams_every_line_and_json_prints_the_refusal() {
    let (url, _) = serve();
    let home = home("export-large");
    login(&home, &url);
    let streamed = backroom(&home, &["--json", "export", "page-views", "--format", "jsonl"], None);
    assert!(
        streamed.status.success(),
        "{}",
        String::from_utf8_lossy(&streamed.stderr)
    );
    let lines: Vec<Value> = String::from_utf8_lossy(&streamed.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    assert_eq!(lines.len(), 10_500);
    assert_eq!(
        (lines[0]["id"].clone(), lines[10_499]["id"].clone()),
        (json!(0), json!(10_499))
    );

    let refused = backroom(&home, &["--json", "export", "big", "--format", "jsonl"], None);
    assert!(!refused.status.success(), "a refused export exits non-zero");
    let body = String::from_utf8_lossy(&refused.stdout);
    assert!(
        body.contains("validation_failed") && body.contains("more than 10,000 rows"),
        "{body}"
    );
}

#[test]
fn every_listed_widget_id_works_as_the_sole_argument() {
    let (url, _) = serve();
    let home = home("widgets");
    login(&home, &url);

    let all = json_stdout(&backroom(&home, &["widgets", "--range", "30d"], None));
    assert_eq!(all["query"], json!([["range", "30d"]]));
    for item in all["data"].as_array().expect("items") {
        let id = item["id"].as_str().expect("id");
        let one = json_stdout(&backroom(&home, &["widgets", id], None));
        assert_eq!(one["data"]["id"], id, "the id round-trips, URL-encoded: {one}");
        assert_eq!(one["data"]["data"]["value"], "9007199254740993", "exact, as received");
    }
    let missing = backroom(&home, &["widgets", "nope"], None);
    assert!(!missing.status.success(), "a missing id is a non-zero exit");
    // An item's own failure prints its message, not only the status.
    let refused = backroom(&home, &["widgets", "over-cap"], None);
    assert!(!refused.status.success());
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(said.contains("reads 1 to 50 rows"), "{said}");
    let several = json_stdout(&backroom(&home, &["widgets", "pending", "metric:orders:revenue"], None));
    assert_eq!(several["query"], json!([["ids", "pending,metric:orders:revenue"]]));
    assert!(
        several["data"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item.get("actors").is_none()),
        "no item carries names off the session: {several}"
    );
}

#[test]
fn m13_verbs_use_the_api() {
    let (url, _) = serve();
    let home = home("m13");
    login(&home, &url);

    let args = ["restore", "orders", "1", "2", "--reason", "Needed again."];
    let restored = json_stdout(&backroom(&home, &args, None));
    assert_eq!(restored["action"], "@restore");
    assert_eq!(
        restored["received"],
        json!({ "target_ids": ["1", "2"], "reason": "Needed again." })
    );
    let purged = json_stdout(&backroom(
        &home,
        &[
            "delete",
            "orders",
            "3",
            "4",
            "--force",
            "--yes",
            "--idempotency-key",
            "k1",
            "--reason",
            "Test data.",
        ],
        None,
    ));
    assert_eq!(purged["action"], "@force_delete");
    assert_eq!(purged["received"]["reason"], "Test data.");
    assert_eq!(purged["received"]["idempotency_key"], "k1");
    // A delete that waits for the owner exits 6 with its receipt, its key sent as a header.
    let held = backroom(
        &home,
        &[
            "--json",
            "delete",
            "orders",
            "3",
            "--yes",
            "--idempotency-key",
            "k9",
            "--reason",
            "A duplicate.",
        ],
        None,
    );
    assert_eq!(held.status.code(), Some(6), "{}", String::from_utf8_lossy(&held.stderr));
    let receipt: Value = serde_json::from_slice(&held.stdout).expect("json");
    assert_eq!(receipt["approval_id"], "a-9");
    assert_eq!(receipt["key"], "k9");
    assert_eq!(receipt["received"], json!({ "reason": "A duplicate." }));
    assert!(!String::from_utf8_lossy(&held.stdout).contains("\"deleted\""));
    // A replayed key whose request ended badly exits 5 with the receipt.
    let stale = backroom(
        &home,
        &["--json", "delete", "orders", "3", "--yes", "--idempotency-key", "stale"],
        None,
    );
    assert_eq!(
        stale.status.code(),
        Some(5),
        "{}",
        String::from_utf8_lossy(&stale.stderr)
    );
    let ended: Value = serde_json::from_slice(&stale.stdout).expect("json");
    assert_eq!(ended["status"], "stale");
    assert!(!String::from_utf8_lossy(&stale.stdout).contains("\"deleted\""));
    let several = backroom(&home, &["delete", "orders", "3", "4", "--yes"], None);
    assert!(!several.status.success(), "plain delete takes one id");
    let conflicting = backroom(&home, &["delete", "orders", "3", "--force", "--if-version", "v"], None);
    assert_eq!(
        conflicting.status.code(),
        Some(2),
        "--force conflicts with --if-version"
    );

    let trashed = json_stdout(&backroom(&home, &["list", "orders", "--trashed", "only"], None));
    assert_eq!(trashed["query"], json!([["trashed", "only"]]));
    let one = json_stdout(&backroom(&home, &["get", "orders", "7", "--trashed"], None));
    assert_eq!(one["query"], json!([["trashed", "with"]]));

    let audit = json_stdout(&backroom(
        &home,
        &[
            "audit",
            "--resource",
            "orders",
            "--outcome",
            "denied,error",
            "--since",
            "24h",
        ],
        None,
    ));
    let query = audit["query"].as_array().unwrap();
    assert_eq!(query[0], json!(["resource", "orders"]));
    assert_eq!(query[1], json!(["outcome", "denied,error"]));
    assert_eq!(query[2][0], "from", "--since becomes from");
    let options = json_stdout(&backroom(
        &home,
        &["options", "orders", "product_id", "-q", "mug"],
        None,
    ));
    assert_eq!(options["query"], json!([["field", "product_id"], ["q", "mug"]]));
    let who = json_stdout(&backroom(&home, &["whoami"], None));
    assert_eq!(who["actor"]["id"], "agent:1");
}

/// `whoami` shows a token's trip and budgets as `/guardrails` answers them, leaves them out when
/// there is nothing to show, and works on a panel without the route.
#[test]
fn whoami_shows_the_tokens_guardrails() {
    let (url, hits) = serve();
    let home = home("whoami-guardrails");
    login(&home, &url);
    let who = || json_stdout(&backroom(&home, &["whoami"], None));

    assert!(who().get("guardrails").is_none(), "no such route");
    *hits.guardrails.lock().unwrap() = Some(json!({ "tripped": null, "budgets": [] }));
    assert!(who().get("guardrails").is_none(), "nothing to show");

    let budgets = json!([{ "name": "mutations_per_hour", "limit": 5, "used": 2, "window_seconds": 3600 }]);
    let open = json!({ "tripped": null, "budgets": budgets });
    *hits.guardrails.lock().unwrap() = Some(open.clone());
    assert_eq!(who()["guardrails"], open);

    // A throttle can trip a token on a panel without budgets.
    let tripped = json!({
        "tripped": { "mode": "read_only", "at": QUEUED_AT, "reason": "action:orders.refund" },
        "budgets": [],
    });
    *hits.guardrails.lock().unwrap() = Some(tripped.clone());
    let shown = who();
    assert_eq!(shown["guardrails"], tripped);
    assert_eq!(shown["actor"]["id"], "agent:1");
}

/// A write a trip refuses says so, not only that the token is read-only.
#[test]
fn a_tripped_tokens_refusal_is_printed() {
    let (url, _) = serve();
    let home = home("tripped-refusal");
    login(&home, &url);
    std::fs::write(home.join("orders.csv"), "number\nA-1\n").unwrap();
    let refused = backroom_in(&home, &home, &["import", "imports-tripped", "orders.csv", "--yes"]);
    assert_eq!(code(&refused), 3, "{}", stderr_of(&refused));
    let error = json_stdout_any(&refused)["error"].clone();
    assert_eq!(error["key"], "refusal.guardrail_tripped", "{error}");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("hit a guardrail")),
        "{error}"
    );
}

/// Each JSON line of a piped `--wait`.
fn json_lines(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("not a JSON line ({error}): {line}")))
        .collect()
}

/// stdout as JSON, whatever the exit code.
fn json_stdout_any(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

#[test]
fn run_wait_follows_the_run_and_exits_by_its_end() {
    let (url, _) = serve();
    let home = home("wait");
    login(&home, &url);
    let wait = |action: &str| backroom(&home, &["run", "articles", action, "--target", "1", "--wait"], None);

    for (action, code, status) in [
        ("queue-ok", 0, "succeeded"),
        ("queue-skips", 4, "succeeded"),
        ("queue-fail", 5, "failed"),
        ("replay-done", 4, "succeeded"),
        ("replay-approved", 0, "succeeded"),
        ("queue-slow", 0, "succeeded"),
    ] {
        let output = wait(action);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{action}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines = json_lines(&output);
        let last = lines.last().unwrap_or_else(|| panic!("{action} printed nothing"));
        assert_eq!(last["status"], status, "{action}: {lines:?}");
        if action == "queue-slow" {
            // The mock answers r-slow as running for its first two reads.
            assert!(
                lines.iter().any(|line| line["status"] == "running"),
                "piped output is one JSON line per change: {lines:?}"
            );
        }
    }

    let started = std::time::Instant::now();
    let pending = wait("publish");
    assert_eq!(pending.status.code(), Some(6), "a pending approval exits 6");
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "at once");
    assert_eq!(json_stdout_any(&pending)["status"], "pending_approval");
    let rejected = wait("replay-rejected");
    assert_eq!(rejected.status.code(), Some(5), "a replayed rejected approval");
    let touched = wait("touch");
    assert_eq!(touched.status.code(), Some(0), "an immediate action completes");
    assert_eq!(json_stdout_any(&touched)["message"], "Touched.");

    let plain = json_stdout(&backroom(
        &home,
        &["run", "articles", "queue-skips", "--target", "1"],
        None,
    ));
    assert_eq!(
        plain["status"], "queued",
        "without --wait the receipt prints and exits 0"
    );
}

#[test]
fn dry_runs_and_all_matching_build_the_request() {
    let (url, _) = serve();
    let home = home("all");
    login(&home, &url);

    let dry = json_stdout(&backroom(
        &home,
        &[
            "run",
            "articles",
            "archive",
            "--all",
            "-q",
            "mug",
            "--filter",
            "status=open",
            "--filter",
            "total[gt]=5",
            "--view",
            "recent",
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(dry["status"], "dry_run");
    assert_eq!(dry["action"], "archive");
    assert_eq!(
        dry["received"],
        json!({ "input": {}, "target_query": {
            "q": "mug", "filters": { "total": { "gt": "5" } }, "inputs": { "status": "open" }, "view": "recent"
        } }),
        "{dry}"
    );
    let everything = json_stdout(&backroom(&home, &["run", "articles", "archive", "--all"], None));
    assert_eq!(everything["received"], json!({ "input": {}, "target_query": {} }));
    // A many field's `has` sends the list URL's comma-separated keys, which the kernel reads
    // as the list does (`tests/m16_runs.rs` posts this body).
    let related = json_stdout(&backroom(
        &home,
        &[
            "run",
            "dossiers",
            "archive",
            "--all",
            "-q",
            "Ann",
            "--filter",
            "tags[has]=1,2",
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(
        related["received"],
        json!({ "input": {}, "target_query": { "q": "Ann", "filters": { "tags": { "has": "1,2" } } } }),
        "{related}"
    );

    let file = home.join("query.json");
    std::fs::write(&file, r#"{"q":"mug","inputs":{"owned_by":"team"}}"#).unwrap();
    let from_file = json_stdout(&backroom(
        &home,
        &[
            "run",
            "articles",
            "archive",
            "--target-query",
            &format!("@{}", file.display()),
        ],
        None,
    ));
    assert_eq!(
        from_file["received"]["target_query"],
        json!({ "q": "mug", "inputs": { "owned_by": "team" } })
    );
    let inline = json_stdout(&backroom(
        &home,
        &[
            "run",
            "articles",
            "archive",
            "--target-query",
            r#"{"view":"open"}"#,
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(inline["received"]["target_query"], json!({ "view": "open" }));
    let not_object = backroom(&home, &["run", "articles", "archive", "--target-query", "[1]"], None);
    assert_eq!(not_object.status.code(), Some(1));

    for conflicting in [
        vec!["run", "articles", "archive", "--all", "--target", "1"],
        vec!["run", "articles", "archive", "-q", "mug"],
        vec!["run", "articles", "archive", "--filter", "a=b"],
        vec!["run", "articles", "archive", "--all", "--target-query", "{}"],
        vec!["run", "articles", "archive", "--target", "1", "--dry-run", "--wait"],
    ] {
        assert_eq!(
            backroom(&home, &conflicting, None).status.code(),
            Some(2),
            "{conflicting:?}"
        );
    }

    let restore = json_stdout(&backroom(&home, &["restore", "articles", "1", "2", "--dry-run"], None));
    assert_eq!(restore["status"], "dry_run");
    assert_eq!(restore["action"], "@restore");
    assert_eq!(restore["received"], json!({ "target_ids": ["1", "2"] }));
    let purge = json_stdout(&backroom(
        &home,
        &["delete", "articles", "3", "--force", "--dry-run"],
        None,
    ));
    assert_eq!(purge["action"], "@force_delete", "a dry run needs no --yes: {purge}");
    assert_eq!(purge["status"], "dry_run");
}

#[test]
fn runs_verbs_use_the_api() {
    let (url, _) = serve();
    let home = home("runs");
    login(&home, &url);

    let listed = json_stdout(&backroom(
        &home,
        &[
            "runs",
            "list",
            "--scope",
            "visible",
            "--status",
            "active",
            "--resource",
            "orders",
            "--page",
            "2",
            "--per-page",
            "10",
        ],
        None,
    ));
    assert_eq!(
        listed["query"],
        json!([
            ["scope", "visible"],
            ["status", "active"],
            ["resource", "orders"],
            ["page", "2"],
            ["per_page", "10"]
        ])
    );
    assert_eq!(listed["data"][0]["id"], "r-ok");
    let bad_scope = backroom(&home, &["runs", "list", "--scope", "everyone"], None);
    assert_eq!(bad_scope.status.code(), Some(2));

    let one = json_stdout(&backroom(&home, &["runs", "get", "r-skips"], None));
    assert_eq!(one["data"]["status"], "succeeded", "without --wait it exits 0: {one}");
    let missing = backroom(&home, &["runs", "get", "nope"], None);
    assert_eq!(missing.status.code(), Some(1));
    let failed = backroom(&home, &["runs", "get", "r-fail", "--wait"], None);
    assert_eq!(failed.status.code(), Some(5));
    let followed = backroom(&home, &["runs", "get", "r-slow", "--wait"], None);
    assert_eq!(followed.status.code(), Some(0));
    assert_eq!(json_lines(&followed).last().unwrap()["status"], "succeeded");

    let cancelled = json_stdout(&backroom(&home, &["runs", "cancel", "r-ok"], None));
    assert_eq!(cancelled["data"]["status"], "cancelled");
}

#[test]
fn options_take_a_field_or_an_action_input() {
    let (url, _) = serve();
    let home = home("options");
    login(&home, &url);

    let options = json_stdout(&backroom(
        &home,
        &[
            "options", "orders", "--action", "reparse", "--input", "parser", "-q", "ht", "--limit", "5",
        ],
        None,
    ));
    assert_eq!(options["path"], json!(["orders", "reparse", "parser"]));
    assert_eq!(options["query"], json!([["q", "ht"], ["limit", "5"]]));
    assert_eq!(options["data"][0]["value"], "html");

    for wrong in [
        vec!["options", "orders"],
        vec![
            "options",
            "orders",
            "product_id",
            "--action",
            "reparse",
            "--input",
            "parser",
        ],
        vec!["options", "orders", "--action", "reparse"],
        vec!["options", "orders", "--input", "parser"],
    ] {
        assert_eq!(backroom(&home, &wrong, None).status.code(), Some(2), "{wrong:?}");
    }
}

#[test]
fn a_reveal_prints_the_value_alone_unless_json() {
    let (url, hits) = serve();
    let home = home("reveal");
    login(&home, &url);

    let piped = backroom(&home, &["run", "articles", "rotate", "--target", "1"], None);
    assert!(piped.status.success(), "{}", String::from_utf8_lossy(&piped.stderr));
    assert_eq!(
        String::from_utf8_lossy(&piped.stdout),
        "pk_live_1\n",
        "the CLI minted an idempotency key and printed the value alone"
    );
    let json = json_stdout(&backroom(
        &home,
        &[
            "--json",
            "run",
            "articles",
            "rotate",
            "--target",
            "1",
            "--idempotency-key",
            "k-1",
        ],
        None,
    ));
    assert_eq!(json["reveal"]["value"], "pk_live_1");
    assert_eq!(json["message"], "k-1", "the given key is sent as is");
    let before = hits.actions.load(Ordering::SeqCst);
    let first = json_stdout(&backroom(
        &home,
        &["--json", "run", "articles", "rotate", "--target", "1"],
        None,
    ));
    let second = json_stdout(&backroom(
        &home,
        &["--json", "run", "articles", "rotate", "--target", "1"],
        None,
    ));
    assert_eq!(hits.actions.load(Ordering::SeqCst), before + 2);
    assert_ne!(first["message"], second["message"], "a new key per invocation");
}

#[test]
fn a_reveals_dry_run_sends_no_key_and_previews() {
    let (url, hits) = serve();
    let home = home("reveal-dry-run");
    login(&home, &url);

    let dry = backroom(
        &home,
        &["run", "articles", "rotate", "--target", "1", "--dry-run"],
        None,
    );
    assert!(
        dry.status.success(),
        "a reveals dry run is not refused: {}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let dry = json_stdout(&dry);
    assert_eq!(dry["status"], "dry_run");
    assert_eq!(dry["action"], "rotate");
    assert_eq!(
        dry["received"],
        json!({ "target_ids": ["1"], "input": {} }),
        "a dry run of a reveals action needs no idempotency_key, so the CLI mints none"
    );
    assert_eq!(hits.actions.load(Ordering::SeqCst), 0, "a dry run runs nothing");
}

#[test]
fn notify_sends_roles_text_and_a_record_link_and_a_person_is_refused() {
    let (url, _) = serve();
    let home = home("notify");
    login(&home, &url);

    let sent = json_stdout(&backroom(
        &home,
        &[
            "notify",
            "--to",
            "admin",
            "--to",
            "ops",
            "--title",
            "3 suspicious orders",
            "--body",
            "Look.",
            "--tone",
            "warning",
            "--link",
            "orders/42",
        ],
        None,
    ));
    assert_eq!(sent["data"]["id"], "n-1");
    assert_eq!(
        sent["received"],
        json!({ "to_roles": ["admin", "ops"], "title": "3 suspicious orders", "body": "Look.", "tone": "warning",
                "link": { "resource": "orders", "id": "42" } })
    );
    let bare = json_stdout(&backroom(&home, &["notify", "--to", "ops", "--title", "Hi"], None));
    assert_eq!(bare["received"], json!({ "to_roles": ["ops"], "title": "Hi" }));

    let no_role = backroom(&home, &["notify", "--title", "Hi"], None);
    assert_eq!(no_role.status.code(), Some(2), "--to is required");
    let bad_link = backroom(
        &home,
        &["notify", "--to", "ops", "--title", "Hi", "--link", "orders"],
        None,
    );
    assert_eq!(bad_link.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad_link.stderr).contains("resource/id"));

    let person = backroom(
        &home,
        &[
            "--url",
            &url,
            "--token",
            HUMAN_TOKEN,
            "notify",
            "--to",
            "ops",
            "--title",
            "From a person",
        ],
        None,
    );
    assert_eq!(person.status.code(), Some(3), "refused for a human token");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&person.stdout),
        String::from_utf8_lossy(&person.stderr)
    );
    assert!(said.contains("Only agent and service tokens send notices."), "{said}");
}

/// `--url … --token <human token>` before `args`.
fn as_human<'a>(url: &'a str, args: &[&'a str]) -> Vec<&'a str> {
    let mut all = vec!["--url", url, "--token", HUMAN_TOKEN];
    all.extend_from_slice(args);
    all
}

#[test]
fn tokens_create_prints_only_the_secret_unless_json() {
    let (url, _) = serve();
    let home = home("tokens-create");
    let create = [
        "tokens",
        "create",
        "agent:moderator",
        "--kind",
        "agent",
        "--role",
        "editor",
        "--read-only",
        "--expires-in-days",
        "30",
        "--name",
        "Moderator bot",
    ];

    let piped = backroom(&home, &as_human(&url, &create), None);
    assert!(piped.status.success(), "{}", String::from_utf8_lossy(&piped.stderr));
    assert_eq!(
        String::from_utf8_lossy(&piped.stdout),
        "bkrm_minted_secret\n",
        "piped, stdout holds the raw token alone"
    );
    assert!(
        String::from_utf8_lossy(&piped.stderr).contains("t-2"),
        "the rest goes to stderr: {}",
        String::from_utf8_lossy(&piped.stderr)
    );

    let mut with_json = vec!["--json"];
    with_json.extend_from_slice(&create);
    let full = json_stdout(&backroom(&home, &as_human(&url, &with_json), None));
    assert_eq!(full["reveal"]["value"], "bkrm_minted_secret");
    let sent = &full["data"]["token"]["received"];
    assert_eq!(sent["actor_id"], "agent:moderator");
    assert_eq!(sent["actor_kind"], "agent");
    assert_eq!(sent["roles"], json!(["editor"]));
    assert_eq!(sent["read_only"], true);
    assert_eq!(sent["name"], "Moderator bot");
    let expires = sent["expires_at"].as_str().expect("an RFC 3339 expiry");
    assert!(expires.ends_with('Z') && expires > QUEUED_AT, "{expires}");

    let bare = json_stdout(&backroom(
        &home,
        &as_human(
            &url,
            &["--json", "tokens", "create", "service:sync", "--kind", "service"],
        ),
        None,
    ));
    assert_eq!(
        bare["data"]["token"]["received"],
        json!({ "actor_id": "service:sync", "actor_kind": "service", "name": "service:sync", "roles": [], "read_only": false }),
        "the name defaults to the actor; no expiry"
    );

    // A delegated agent: no actor id, a mode, the owner and a label.
    let delegated = json_stdout(&backroom(
        &home,
        &as_human(
            &url,
            &[
                "--json",
                "tokens",
                "create",
                "--kind",
                "agent",
                "--mode",
                "standard",
                "--on-behalf-of",
                "user:1",
                "--label",
                "triage",
            ],
        ),
        None,
    ));
    assert_eq!(
        delegated["data"]["token"]["received"],
        json!({ "actor_id": "", "actor_kind": "agent", "name": "triage", "roles": [], "read_only": false,
                "access_mode": "standard", "on_behalf_of": "user:1", "label": "triage" }),
    );
    for conflict in [
        &[
            "tokens",
            "create",
            "agent:x",
            "--kind",
            "agent",
            "--read-only",
            "--mode",
            "standard",
        ][..],
        &["tokens", "create", "agent:x", "--kind", "agent", "--label", "x"][..],
        &["tokens", "create", "--kind", "agent"][..],
        &["tokens", "create", "agent:x", "--kind", "agent", "--mode", "yolo"][..],
        &["tokens", "create", "agent:x", "--kind", "agent", "--mode", "supervised"][..],
        &["tokens", "create", "agent:x", "--kind", "agent", "--mode", "auto"][..],
    ] {
        let out = backroom(&home, &as_human(&url, conflict), None);
        assert_eq!(out.status.code(), Some(2), "{conflict:?}");
    }

    let no_kind = backroom(&home, &as_human(&url, &["tokens", "create", "agent:x"]), None);
    assert_eq!(no_kind.status.code(), Some(2), "--kind is required");
    let bad_kind = backroom(
        &home,
        &as_human(&url, &["tokens", "create", "agent:x", "--kind", "robot"]),
        None,
    );
    assert_eq!(bad_kind.status.code(), Some(2));

    login(&home, &url);
    let agent = backroom(&home, &["tokens", "create", "agent:x", "--kind", "agent"], None);
    assert_eq!(agent.status.code(), Some(3), "only human admins mint");
    assert!(!String::from_utf8_lossy(&agent.stdout).contains("bkrm_"));
}

#[test]
fn tokens_list_and_revoke_use_the_api() {
    let (url, _) = serve();
    let home = home("tokens");

    let list = json_stdout(&backroom(&home, &as_human(&url, &["tokens", "list"]), None));
    assert_eq!(list["data"][0]["id"], "t-1");
    let revoked = json_stdout(&backroom(&home, &as_human(&url, &["tokens", "revoke", "t-9"]), None));
    assert_eq!(revoked["data"]["id"], "t-9");
    assert_eq!(revoked["data"]["revoked_at"], QUEUED_AT);

    login(&home, &url);
    let agent = backroom(&home, &["tokens", "list"], None);
    assert_eq!(agent.status.code(), Some(3), "the kernel's 403 exits 3");
    let agent = backroom(&home, &["tokens", "revoke", "t-1"], None);
    assert_eq!(agent.status.code(), Some(3));
}

#[test]
fn approvals_waiting_and_inbox_views() {
    let (url, _) = serve();
    let home = home("approvals-views");
    login(&home, &url);

    let waiting = json_stdout(&backroom(&home, &["approvals", "waiting"], None));
    assert_eq!(waiting, json!({ "count": 2 }));

    let history = json_stdout(&backroom(
        &home,
        &[
            "approvals",
            "list",
            "--view",
            "history",
            "--status",
            "approved",
            "--page",
            "2",
            "--per-page",
            "10",
        ],
        None,
    ));
    let query = history["query"].as_array().unwrap();
    for pair in [
        json!(["view", "history"]),
        json!(["status", "approved"]),
        json!(["page", "2"]),
        json!(["per_page", "10"]),
    ] {
        assert!(query.contains(&pair), "{pair} in {query:?}");
    }
    assert_eq!(query.len(), 4, "{query:?}");

    let plain = json_stdout(&backroom(
        &home,
        &["approvals", "list", "--resource", "orders", "--record", "7"],
        None,
    ));
    assert_eq!(
        plain["query"],
        json!([["resource", "orders"], ["record", "7"]]),
        "without --view the contract is today's"
    );
    let withdrawn = json_stdout(&backroom(&home, &["approvals", "withdraw", "a-1"], None));
    assert_eq!(withdrawn["data"], json!({ "id": "a-1", "status": "withdrawn" }));

    let bad_view = backroom(&home, &["approvals", "list", "--view", "all"], None);
    assert_eq!(bad_view.status.code(), Some(2));
    let page_alone = backroom(&home, &["approvals", "list", "--page", "2"], None);
    assert_eq!(page_alone.status.code(), Some(2), "pages belong to a view");
}

#[test]
fn duplicate_prints_the_draft_or_creates_the_merged_copy() {
    let (url, _) = serve();
    let home = home("duplicate");
    login(&home, &url);

    let draft = json_stdout(&backroom(&home, &["duplicate", "products", "7"], None));
    assert_eq!(draft["title"], "Mug 7");
    assert_eq!(draft["data"]["price"], 500, "without --data nothing is written");
    assert!(draft["data"].get("received").is_none());

    let created = json_stdout(&backroom(
        &home,
        &[
            "duplicate",
            "products",
            "7",
            "--data",
            r#"{"name":"Mug 7 (copy)","sku":"MUG-8"}"#,
        ],
        None,
    ));
    assert_eq!(created["data"]["id"], 3);
    assert_eq!(created["data"]["slug"], "products");
    assert_eq!(
        created["data"]["received"],
        json!({ "name": "Mug 7 (copy)", "price": 500, "status": "draft", "slug_of": "products", "sku": "MUG-8" }),
        "--data merges over the draft's data"
    );

    let not_object = backroom(&home, &["duplicate", "products", "7", "--data", "[1]"], None);
    assert_eq!(not_object.status.code(), Some(1));
}

/// `related` pages a relation through the relation route, forwarding `--page`, `--q` and
/// `--sort`; a refusal prints the server's body and exits non-zero. `options --purpose` forwards the
/// purpose.
#[test]
fn related_pages_a_relation_and_options_take_a_purpose() {
    let (url, _) = serve();
    let home = home("related-m16");
    login(&home, &url);
    for cmd in ["related", "tab"] {
        let reply = json_stdout(&backroom(
            &home,
            &[
                cmd,
                "products",
                "4",
                "categories",
                "--filter",
                "status[ne]=x",
                "--filter",
                "tag=y",
            ],
            None,
        ));
        assert_eq!(
            reply["query"],
            json!([["filter[status][ne]", "x"], ["filter[tag]", "y"]])
        );
    }
    let page = json_stdout(&backroom(
        &home,
        &[
            "related",
            "products",
            "4",
            "categories",
            "--page",
            "2",
            "--q",
            "mug",
            "--sort",
            "-name",
        ],
        None,
    ));
    assert_eq!(page["path"], json!(["products", "4", "categories"]));
    assert_eq!(page["query"], json!([["page", "2"], ["q", "mug"], ["sort", "-name"]]));
    let refused = backroom(
        &home,
        &["related", "products", "4", "categories", "--sort", "pivot.position"],
        None,
    );
    assert_eq!(refused.status.code(), Some(3), "a 403 exits 3");
    let body = String::from_utf8_lossy(&refused.stdout);
    assert!(body.contains("You can't sort by `pivot.position`."), "{body}");
    let missing = backroom(&home, &["related", "products", "missing", "categories"], None);
    assert_eq!(missing.status.code(), Some(1), "a 404 exits 1");
    assert!(String::from_utf8_lossy(&missing.stdout).contains("not_found"));

    let options = json_stdout(&backroom(
        &home,
        &["options", "articles", "tags", "--purpose", "set", "--q", "ru"],
        None,
    ));
    assert_eq!(
        options["query"],
        json!([["field", "tags"], ["purpose", "set"], ["q", "ru"]])
    );
}

/// `--with` means `--purpose write`, as `options --help` says: it needs no `--purpose`, sends
/// `purpose=write`, and lets `--id` and `--key` through. Without either, `--id` and `--key` are
/// still usage errors.
#[test]
fn options_with_implies_the_write_purpose() {
    let (url, _) = serve();
    let home = home("options-with");
    login(&home, &url);
    let scoped = json_stdout(&backroom(
        &home,
        &[
            "options",
            "orders",
            "ship_city_id",
            "--with",
            "ship_country_id=3",
            "--id",
            "7",
            "--key",
            "12",
        ],
        None,
    ));
    assert_eq!(
        scoped["query"],
        json!([
            ["field", "ship_city_id"],
            ["purpose", "write"],
            ["id", "7"],
            ["with[ship_country_id]", "3"],
            ["key", "12"]
        ])
    );
    let explicit = json_stdout(&backroom(
        &home,
        &[
            "options",
            "orders",
            "ship_city_id",
            "--purpose",
            "create",
            "--with",
            "ship_country_id=3",
        ],
        None,
    ));
    assert_eq!(
        explicit["query"],
        json!([
            ["field", "ship_city_id"],
            ["purpose", "create"],
            ["with[ship_country_id]", "3"]
        ])
    );
    for flag in ["--id", "--key"] {
        let refused = backroom(&home, &["options", "orders", "ship_city_id", flag, "7"], None);
        assert_eq!(refused.status.code(), Some(2), "{flag}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("needs `--purpose`"),
            "{flag}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
}

#[test]
fn attach_and_detach_post_the_relation_builtins_and_exit_by_the_reply() {
    let (url, _) = serve();
    let home = home("attach-m16");
    login(&home, &url);
    let attached = backroom(&home, &["attach", "products", "4", "categories", "3", "x"], None);
    assert_eq!(attached.status.code(), Some(0));
    let reply = json_stdout(&attached);
    assert_eq!(reply["status"], "completed");
    assert_eq!(
        reply["received"],
        json!({ "target_ids": ["4"], "input": { "ids": ["3", "x"] } }),
        "{reply}"
    );
    // Waiting for a person's approval exits 6, with the key sent.
    let pending = backroom(
        &home,
        &["detach", "products", "4", "categories", "3", "--idempotency-key", "k1"],
        None,
    );
    assert_eq!(pending.status.code(), Some(6));
    let body: Value = serde_json::from_slice(&pending.stdout).unwrap();
    assert_eq!(body["action"], "@detach.categories");
    assert_eq!(
        body["received"],
        json!({ "target_ids": ["4"], "input": { "ids": ["3"] }, "idempotency_key": "k1" })
    );
    // Why it's asked goes beside the input.
    let args = [
        "attach",
        "products",
        "4",
        "categories",
        "3",
        "--reason",
        "They sell mugs too.",
    ];
    let said = json_stdout(&backroom(&home, &args, None));
    assert_eq!(
        said["received"],
        json!({ "target_ids": ["4"], "input": { "ids": ["3"] }, "reason": "They sell mugs too." })
    );
    // A refusal exits 3.
    let refused = backroom(&home, &["detach", "products", "4", "locked", "3"], None);
    assert_eq!(refused.status.code(), Some(3));
    // The dry run posts to the action's dry-run route.
    let dry = json_stdout(&backroom(
        &home,
        &["attach", "products", "4", "categories", "3", "--dry-run"],
        None,
    ));
    assert_eq!(dry["status"], "dry_run");
    assert_eq!(dry["action"], "@attach.categories");
    assert_eq!(
        dry["received"],
        json!({ "target_ids": ["4"], "input": { "ids": ["3"] } })
    );
    // At least one key.
    let none = backroom(&home, &["attach", "products", "4", "categories"], None);
    assert_eq!(none.status.code(), Some(2), "clap refuses a missing key");
}

/// Keys go out as the literal text typed; the kernel canonicalizes them
/// by the target's key type, so `001` on a text-keyed target stays `"001"` (never the number 1).
#[test]
fn relation_keys_go_out_as_the_literal_text_typed() {
    let (url, _) = serve();
    let home = home("attach-literal-m16");
    login(&home, &url);
    let attached = backroom(&home, &["attach", "products", "4", "categories", "001", "3", "x"], None);
    assert_eq!(attached.status.code(), Some(0));
    let reply = json_stdout(&attached);
    assert_eq!(
        reply["received"]["input"],
        json!({ "ids": ["001", "3", "x"] }),
        "{reply}"
    );
}

// --- Upload, --file, download ----------------------------------------------------------------

/// The CLI with `cwd` as its working directory, spawned (stdout and stderr piped).
fn spawn_in(home: &Path, cwd: &Path, args: &[&str]) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_backroom"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env_remove("BACKROOM_URL")
        .env_remove("BACKROOM_TOKEN")
        .env_remove("BACKROOM_PROFILE")
        .env_remove("BACKROOM_API_BASE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn backroom_in(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    spawn_in(home, cwd, args).wait_with_output().unwrap()
}

/// A fresh, empty directory under `home`.
fn empty_dir(home: &Path, name: &str) -> PathBuf {
    let dir = home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The names in `dir`, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn upload_sends_the_text_parts_first_and_prints_the_token() {
    let (url, _) = serve();
    let home = home("upload-m17");
    login(&home, &url);
    let file = home.join("mug.png");
    std::fs::write(&file, b"PNG-BYTES-1").unwrap();
    let path = file.to_str().unwrap();

    // The token alone on stdout, even when piped, unless `--json` is given.
    let output = backroom(&home, &["upload", "products", "image", path], None);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "upl_image");

    let receipt = json_stdout(&backroom(&home, &["upload", "products", "image", path, "--json"], None));
    assert_eq!(receipt["upload"], "upl_image");
    assert_eq!(receipt["name"], "mug.png");
    assert_eq!(receipt["size"], 11);
    assert_eq!(receipt["resource"], "products");

    // A missing file fails before any request.
    let missing = backroom(&home, &["upload", "products", "image", "/nonexistent/m17.png"], None);
    assert_eq!(missing.status.code(), Some(1));
}

#[test]
fn file_flags_upload_first_then_write_the_tokens() {
    let (url, _) = serve();
    let home = home("file-flag-m17");
    login(&home, &url);
    let (image, manual) = (home.join("a.png"), home.join("m.pdf"));
    std::fs::write(&image, b"PNG").unwrap();
    std::fs::write(&manual, b"%PDF").unwrap();
    let image_arg = format!("image={}", image.display());
    let manual_arg = format!("manual={}", manual.display());

    let created = json_stdout(&backroom(
        &home,
        &[
            "create",
            "products",
            "--data",
            r#"{"title":"Mug"}"#,
            "--file",
            &image_arg,
            "--file",
            &manual_arg,
        ],
        None,
    ));
    assert_eq!(
        created["data"]["received"],
        json!({ "title": "Mug", "image": { "upload": "upl_image" }, "manual": { "upload": "upl_manual" } })
    );

    // `--file` alone is a whole body; `update` keeps `--if-version`.
    let updated = json_stdout(&backroom(
        &home,
        &["update", "products", "1", "--file", &image_arg, "--if-version", "v2"],
        None,
    ));
    assert_eq!(updated["data"], json!({ "image": { "upload": "upl_image" } }));
    assert_eq!(updated["if_match"], "\"v2\"");

    // A key is sent as `Idempotency-Key`; with `--file` a real create refuses it (each run uploads
    // a fresh token), before anything is uploaded, while a dry run ignores it.
    let keyed = json_stdout(&backroom(
        &home,
        &[
            "create",
            "products",
            "--data",
            r#"{"title":"Mug"}"#,
            "--idempotency-key",
            "mug-1",
        ],
        None,
    ));
    assert_eq!(keyed["data"]["key"], "mug-1");
    assert_eq!(keyed["data"]["received"], json!({ "title": "Mug" }));
    let unkeyed = json_stdout(&backroom(
        &home,
        &["create", "products", "--data", r#"{"title":"Mug"}"#],
        None,
    ));
    assert!(unkeyed["data"].get("key").is_none(), "{unkeyed}");
    let refused = backroom(
        &home,
        &["create", "products", "--file", &image_arg, "--idempotency-key", "mug-2"],
        None,
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("--file"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let dry = json_stdout(&backroom(
        &home,
        &[
            "create",
            "products",
            "--file",
            &image_arg,
            "--idempotency-key",
            "mug-3",
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(dry["status"], "dry_run", "{dry}");

    // A field in both `--data` and `--file`, a flag without `=`, and a missing file all fail.
    for args in [
        vec![
            "create",
            "products",
            "--data",
            r#"{"image":null}"#,
            "--file",
            &image_arg,
        ],
        vec!["create", "products", "--file", "image"],
        vec!["create", "products", "--file", "image=/nonexistent/m17.png"],
    ] {
        let output = backroom(&home, &args, None);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
    }
}

#[test]
fn download_writes_the_sanitized_name_and_never_overwrites() {
    let (url, _) = serve();
    let home = home("download-m17");
    login(&home, &url);
    let dir = empty_dir(&home, "out");

    let reply = json_stdout(&backroom_in(&home, &dir, &["download", "products", "1", "image"]));
    assert_eq!(reply["bytes"], 9);
    assert_eq!(std::fs::read(dir.join("Mug.png")).unwrap(), b"PNG-BYTES");

    // The same name again: refused, the file untouched.
    let again = backroom_in(&home, &dir, &["download", "products", "1", "image"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&again.stderr).contains("exists"), "{again:?}");
    assert_eq!(std::fs::read(dir.join("Mug.png")).unwrap(), b"PNG-BYTES");

    // `-o` names another path.
    let other = dir.join("copy.bin");
    let reply = json_stdout(&backroom_in(
        &home,
        &dir,
        &["download", "products", "1", "image", "-o", other.to_str().unwrap()],
    ));
    assert_eq!(reply["file"], other.to_str().unwrap());
    assert_eq!(std::fs::read(&other).unwrap(), b"PNG-BYTES");

    // A server name with path segments stays in the directory.
    json_stdout(&backroom_in(&home, &dir, &["download", "products", "1", "evil"]));
    assert_eq!(entries(&dir), ["Mug.png", "copy.bin", "evil.png"]);
    assert!(!home.join("evil.png").exists());

    // A refusal creates nothing.
    let missing = backroom_in(&home, &dir, &["download", "products", "1", "nope"]);
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(entries(&dir), ["Mug.png", "copy.bin", "evil.png"]);
}

// --- Action file inputs and artifacts ---------------------------------------------------------

#[test]
fn run_file_flags_upload_to_the_action_input_then_send_the_tokens() {
    let (url, _) = serve();
    let home = home("run-file-m29");
    login(&home, &url);
    let (a, b, cover) = (home.join("a.pdf"), home.join("b.pdf"), home.join("c.png"));
    for path in [&a, &b, &cover] {
        std::fs::write(path, b"%PDF").unwrap();
    }
    let docs_a = format!("docs={}", a.display());
    let docs_b = format!("docs={}", b.display());
    let cover_arg = format!("cover={}", cover.display());

    // A repeated input collects in order; a single one is an object; `--data` keeps its members.
    let reply = json_stdout(&backroom(
        &home,
        &[
            "run",
            "items",
            "attach_docs",
            "--target",
            "1",
            "--data",
            r#"{"note":"x"}"#,
            "--file",
            &docs_a,
            "--file",
            &docs_b,
            "--file",
            &cover_arg,
        ],
        None,
    ));
    assert_eq!(
        reply["received"]["input"],
        json!({ "note": "x",
                "docs": [{ "upload": "upl_@attach_docs.docs" }, { "upload": "upl_@attach_docs.docs" }],
                "cover": { "upload": "upl_@attach_docs.cover" } })
    );

    // A list input in the schema is an array even with one file.
    let reply = json_stdout(&backroom(
        &home,
        &["run", "items", "attach_docs", "--target", "1", "--file", &docs_a],
        None,
    ));
    assert_eq!(
        reply["received"]["input"],
        json!({ "docs": [{ "upload": "upl_@attach_docs.docs" }] })
    );

    // `Option<Vec<Upload>>` (`["array", "null"]`) and a list known only by its `items` are lists.
    let extras = format!("extras={}", a.display());
    let scans = format!("scans={}", b.display());
    let reply = json_stdout(&backroom(
        &home,
        &[
            "run",
            "items",
            "attach_docs",
            "--target",
            "1",
            "--file",
            &extras,
            "--file",
            &scans,
        ],
        None,
    ));
    assert_eq!(
        reply["received"]["input"],
        json!({ "extras": [{ "upload": "upl_@attach_docs.extras" }], "scans": [{ "upload": "upl_@attach_docs.scans" }] })
    );

    // A page's own action (`page.<id>`) is found in the page, its tabs' action sections included.
    let files = format!("files={}", a.display());
    let reply = json_stdout(&backroom(
        &home,
        &["run", "page.ops", "import_files", "--file", &files],
        None,
    ));
    assert_eq!(
        reply["received"]["input"],
        json!({ "files": [{ "upload": "upl_@import_files.files" }] })
    );

    // `upload`'s help names the action input form.
    let help = backroom(&home, &["upload", "--help"], None);
    assert!(String::from_utf8_lossy(&help.stdout).contains("@<action>.<input>"));

    // A dry run uploads too: it needs the tokens.
    let reply = json_stdout(&backroom(
        &home,
        &[
            "run",
            "items",
            "attach_docs",
            "--target",
            "1",
            "--dry-run",
            "--file",
            &cover_arg,
        ],
        None,
    ));
    assert_eq!(reply["status"], "dry_run");
    assert_eq!(
        reply["received"]["input"],
        json!({ "cover": { "upload": "upl_@attach_docs.cover" } })
    );

    // An input in both `--data` and `--file`, a flag without `=`, and a missing file all fail.
    for args in [
        vec![
            "run",
            "items",
            "attach_docs",
            "--target",
            "1",
            "--data",
            r#"{"docs":[]}"#,
            "--file",
            &docs_a,
        ],
        vec!["run", "items", "attach_docs", "--target", "1", "--file", "docs"],
        vec![
            "run",
            "items",
            "attach_docs",
            "--target",
            "1",
            "--file",
            "docs=/nonexistent/m29.pdf",
        ],
    ] {
        let output = backroom(&home, &args, None);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
    }
}

#[test]
fn artifact_downloads_by_run_approval_or_id_and_never_overwrites() {
    let (url, _) = serve();
    let home = home("artifact-m29");
    login(&home, &url);
    let dir = empty_dir(&home, "out");

    for (kind, name) in [
        ("run", "runs.xlsx"),
        ("approval", "approvals.xlsx"),
        ("artifact", "artifacts.xlsx"),
    ] {
        let reply = json_stdout(&backroom_in(&home, &dir, &["artifact", kind, "1"]));
        assert_eq!(reply["file"], name);
        assert_eq!(
            std::fs::read_to_string(dir.join(name)).unwrap(),
            format!("{}-xlsx", &name[..name.len() - 5])
        );
    }

    // The same name again: refused, the file untouched; `-o` names another path.
    let again = backroom_in(&home, &dir, &["artifact", "run", "1"]);
    assert_eq!(again.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&again.stderr).contains("exists"), "{again:?}");
    let other = dir.join("copy.xlsx");
    json_stdout(&backroom_in(
        &home,
        &dir,
        &["artifact", "run", "1", "-o", other.to_str().unwrap()],
    ));
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "runs-xlsx");

    // A refusal creates nothing; an unknown kind is a usage error.
    let missing = backroom_in(&home, &dir, &["artifact", "run", "2"]);
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(
        entries(&dir),
        ["approvals.xlsx", "artifacts.xlsx", "copy.xlsx", "runs.xlsx"]
    );
    let bad = backroom_in(&home, &dir, &["artifact", "record", "1"]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn download_fails_and_leaves_nothing_when_the_body_ends_short() {
    let (url, _) = serve();
    let home = home("download-short-m17");
    login(&home, &url);
    let dir = empty_dir(&home, "out");
    let target = dir.join("short.png");
    let output = backroom_in(
        &home,
        &dir,
        &["download", "products", "1", "short", "-o", target.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(entries(&dir).is_empty(), "{:?}", entries(&dir));
}

#[test]
fn download_never_overwrites_a_file_that_appears_meanwhile() {
    let (url, hits) = serve();
    let home = home("download-race-m17");
    login(&home, &url);
    let dir = empty_dir(&home, "out");
    let target = dir.join("slow.png");
    let child = spawn_in(
        &home,
        &dir,
        &["download", "products", "1", "slow", "-o", target.to_str().unwrap()],
    );
    // The download has started once its temporary file is in the directory.
    let started = (0..1000).any(|_| {
        if entries(&dir).iter().any(|name| name.starts_with(".backroom-download-")) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        false
    });
    assert!(started, "no temporary file in {dir:?}");
    std::fs::write(&target, b"theirs").unwrap();
    hits.release.store(true, Ordering::SeqCst);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("exists"), "{output:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert_eq!(entries(&dir), ["slow.png"]);
}

// --- `pages` and `page` --------------------------------------------------------------------------

#[test]
fn pages_and_page_read_and_update_sections() {
    let (url, _) = serve();
    let home = home("pages-m17");
    login(&home, &url);

    let pages = json_stdout(&backroom(&home, &["pages"], None));
    assert_eq!(pages, json!([{ "id": "ops", "title": "Ops", "group": "Shop" }]));

    let page = json_stdout(&backroom(&home, &["page", "ops"], None));
    assert_eq!(page["items"][0]["id"], "pending", "{page}");
    assert_eq!(
        page["sections"],
        json!([{ "section": "settings", "title": "Shop settings", "resource": "settings",
                 "data": { "shop_name": "Shop" }, "version": "v1", "editable": true }])
    );
    assert_eq!(page["actions"], json!(["backroom run articles publish"]));

    // `--section` needs `--if-version`; an unknown page and an unknown section fail.
    let unversioned = backroom(
        &home,
        &["page", "ops", "--section", "settings", "--data", r#"{"shop_name":"X"}"#],
        None,
    );
    assert!(!unversioned.status.success());
    assert!(String::from_utf8_lossy(&unversioned.stderr).contains("--if-version"));
    assert!(!backroom(&home, &["page", "nope"], None).status.success());
    let unknown = backroom(
        &home,
        &[
            "page",
            "ops",
            "--section",
            "other",
            "--data",
            "{}",
            "--if-version",
            "v1",
        ],
        None,
    );
    assert!(!unknown.status.success());

    let logo = home.join("logo.png");
    std::fs::write(&logo, b"PNG").unwrap();
    let logo_arg = format!("logo={}", logo.display());
    let saved = json_stdout(&backroom(
        &home,
        &[
            "page",
            "ops",
            "--section",
            "settings",
            "--data",
            r#"{"shop_name":"X"}"#,
            "--file",
            &logo_arg,
            "--if-version",
            "v1",
        ],
        None,
    ));
    assert_eq!(
        saved["data"],
        json!({ "shop_name": "X", "logo": { "upload": "upl_logo" } })
    );
    assert_eq!(saved["if_match"], "\"v1\"");
}

#[test]
fn crud_dry_runs_go_to_the_dry_run_routes_and_upload_nothing() {
    let (url, _) = serve();
    let home = home("crud-dry-run");
    login(&home, &url);
    let file = home.join("photo.png");
    std::fs::write(&file, b"png").expect("file");
    let file_flag = format!("cover={}", file.display());

    let created = json_stdout(&backroom(
        &home,
        &[
            "create",
            "articles",
            "--data",
            r#"{"title":"A"}"#,
            "--file",
            &file_flag,
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(created["method"], "POST");
    assert_eq!(created["received"], json!({ "title": "A" }));
    assert_eq!(created["would_upload"], json!(["would upload photo.png (cover)"]));

    let updated = json_stdout(&backroom(
        &home,
        &[
            "update",
            "articles",
            "1",
            "--data",
            r#"{"title":"B"}"#,
            "--if-version",
            "v2",
            "--dry-run",
        ],
        None,
    ));
    assert_eq!(updated["method"], "PATCH");
    assert_eq!(updated["received"], json!({ "title": "B" }));
    assert!(
        updated["if_match"].as_str().is_some_and(|tag| tag.contains("v2")),
        "{updated}"
    );

    // A dry delete asks nothing, even when piped.
    let deleted = json_stdout(&backroom(&home, &["delete", "articles", "1", "--dry-run"], None));
    assert_eq!(deleted["method"], "DELETE");
}

// ── Browser login and logout ─────────────────────────────────────────────────────────────────────

/// A browser login waiting for its callback: the consent page's address, and the rest of stderr.
struct Waiting {
    child: std::process::Child,
    authorize: url::Url,
    stderr: std::thread::JoinHandle<String>,
}

impl Waiting {
    fn param(&self, name: &str) -> String {
        self.authorize
            .query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap_or_else(|| panic!("no `{name}` in {}", self.authorize))
    }

    /// Plays the browser: a `GET` to the loopback callback with `query` (and `state`, unless the
    /// query names it).
    fn callback(&self, path: &str, query: &[(&str, &str)]) -> reqwest::blocking::Response {
        let redirect = self.param("redirect_uri");
        let base = redirect.trim_end_matches("/callback");
        let mut url = url::Url::parse(&format!("{base}{path}")).unwrap();
        {
            let mut pairs = url.query_pairs_mut();
            if !query.iter().any(|(key, _)| *key == "state") {
                pairs.append_pair("state", &self.param("state"));
            }
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        let _ = rustls::crypto::ring::default_provider().install_default();
        reqwest::blocking::get(url).unwrap()
    }

    fn finish(self) -> (Output, String) {
        let output = self.child.wait_with_output().unwrap();
        (output, self.stderr.join().unwrap())
    }
}

fn browser_login(home: &Path, url: &str, hits: &Hits) -> Waiting {
    use std::io::BufRead as _;
    let mut child = Command::new(env!("CARGO_BIN_EXE_backroom"))
        .args(["login", "--url", url, "--no-browser"])
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env_remove("BACKROOM_URL")
        .env_remove("BACKROOM_TOKEN")
        .env_remove("BACKROOM_PROFILE")
        .env_remove("BACKROOM_API_BASE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (found, address) = std::sync::mpsc::channel();
    let stderr = std::thread::spawn(move || {
        let mut rest = String::new();
        for line in std::io::BufReader::new(stderr).lines() {
            let line = line.unwrap();
            if line.starts_with("http") {
                let _ = found.send(line.clone());
            }
            rest.push_str(&line);
            rest.push('\n');
        }
        rest
    });
    let authorize = address
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the login printed the consent page's address");
    let authorize = url::Url::parse(&authorize).unwrap();
    let waiting = Waiting {
        child,
        authorize,
        stderr,
    };
    *hits.challenge.lock().unwrap() = waiting.param("code_challenge");
    waiting
}

#[test]
fn a_browser_login_saves_an_oauth_profile_that_logout_revokes() {
    let (url, hits) = serve();
    let issuer = format!("{url}/admin");
    let home = home("browser-login");
    let waiting = browser_login(&home, &url, &hits);

    assert!(
        waiting
            .authorize
            .as_str()
            .starts_with(&format!("{url}/admin/authorize?"))
    );
    for (name, value) in [
        ("response_type", "code"),
        ("client_id", "backroom-cli"),
        ("code_challenge_method", "S256"),
        ("scope", "mode:standard"),
    ] {
        assert_eq!(waiting.param(name), value);
    }
    assert_eq!(waiting.param("resource"), format!("{url}/api/admin/v2"));
    assert_eq!(waiting.param("state").len(), 32);
    assert!(waiting.param("redirect_uri").starts_with("http://127.0.0.1:"));

    // Anything but the callback with this login's `state` is turned away, and the login waits on.
    assert_eq!(waiting.callback("/favicon.ico", &[]).status(), 404);
    let forged = waiting.callback(
        "/callback",
        &[("state", "forged"), ("code", "good-code"), ("iss", &issuer)],
    );
    assert_eq!(forged.status(), 404);

    let page = waiting.callback("/callback", &[("code", "good-code"), ("iss", &issuer)]);
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["referrer-policy"], "no-referrer");
    assert!(page.text().unwrap().contains("You can close this tab"));
    let (output, stderr) = waiting.finish();
    assert!(output.status.success(), "stderr: {stderr}");
    let body: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(body["profile"], "default");
    assert_eq!(body["actor"], "agent:1");

    let path = home.join("config/backroom/config.toml");
    let config: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    let profile = &config["profiles"]["default"];
    assert_eq!(profile["token"].as_str(), Some(TOKEN));
    assert_eq!(
        profile["api_base"].as_str(),
        Some(format!("{url}/api/admin/v2").as_str())
    );
    assert_eq!(profile["oauth"].as_bool(), Some(true));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // The profile's `api_base` is what it calls; a `--url` override ignores it.
    let text = std::fs::read_to_string(&path).unwrap();
    let moved = text.replace(&format!("{url}/api/admin/v2"), &format!("{url}/html/api/admin/v2"));
    std::fs::write(&path, moved).unwrap();
    let html = backroom(&home, &["schema", "--refresh"], None);
    assert_eq!(html.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&html.stderr).contains("JSON"));
    let overridden = json_stdout(&backroom(&home, &["--url", &url, "schema", "--refresh"], None));
    assert_eq!(overridden["actor"]["id"], "agent:1");
    // Logout discovers from the stored `api_base`, so put it back.
    std::fs::write(&path, text).unwrap();

    let out = json_stdout(&backroom(&home, &["logout"], None));
    assert_eq!(out, json!({ "profile": "default", "revoked": true }));
    assert_eq!(hits.revoked.load(Ordering::SeqCst), 1);
    assert_eq!(*hits.revoked_at.lock().unwrap(), ["/admin/oauth/revoke"]);
    let config: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    assert!(config.get("current").is_none(), "{config}");
    assert!(config["profiles"].as_table().unwrap().is_empty());
}

#[test]
fn a_callback_without_the_right_issuer_or_with_an_error_fails_the_login() {
    let (url, hits) = serve();
    let issuer = format!("{url}/admin");
    let sibling = format!("{url}/support");
    let cases = [
        ("no-iss", vec![("code", "good-code")], "has no `iss`"),
        (
            "wrong-iss",
            vec![("code", "good-code"), ("iss", "https://evil.example.com")],
            "isn't the panel",
        ),
        // The origin alone, or a sibling panel, isn't this panel's issuer.
        (
            "origin-iss",
            vec![("code", "good-code"), ("iss", &url)],
            "isn't the panel",
        ),
        (
            "sibling-iss",
            vec![("code", "good-code"), ("iss", &sibling)],
            "isn't the panel",
        ),
        (
            "denied",
            vec![("error", "access_denied"), ("iss", &issuer)],
            "access_denied",
        ),
    ];
    for (name, query, message) in cases {
        let home = home(&format!("login-{name}"));
        let waiting = browser_login(&home, &url, &hits);
        let page = waiting.callback("/callback", &query);
        assert_eq!(page.status(), 400, "{name}");
        assert!(page.text().unwrap().contains("Sign-in failed"), "{name}");
        let (output, stderr) = waiting.finish();
        assert_eq!(output.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(message), "{name}: {stderr}");
        assert!(!home.join("config/backroom/config.toml").exists(), "{name}");
    }
}

#[test]
fn discovery_mismatches_stop_the_login_before_any_browser() {
    let (url, hits) = serve();
    for (flaw, message) in [
        (
            "missing",
            "doesn't offer browser login; use `--token-prompt` or `--token-stdin`",
        ),
        ("resource", "`resource`"),
        ("issuer", "`issuer`"),
        ("cross_origin", "`token_endpoint`"),
        ("foreign_api", "`backroom_resources.api`"),
    ] {
        *hits.flaw.lock().unwrap() = flaw;
        let home = home(&format!("discovery-{flaw}"));
        let output = backroom(&home, &["login", "--url", &url, "--no-browser"], None);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{flaw}: {stderr}");
        assert!(stderr.contains(message), "{flaw}: {stderr}");
        assert!(!stderr.contains("/authorize"), "{flaw}: {stderr}");
    }
    // Plain http is refused off this computer before anything is fetched.
    let home = home("discovery-http");
    let output = backroom(
        &home,
        &["login", "--url", "http://panel.example.com", "--no-browser"],
        None,
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("must use https"));
}

#[test]
fn logout_keeps_a_profile_it_could_not_revoke_unless_forced() {
    let (url, hits) = serve();
    let home = home("logout-failed");
    let waiting = browser_login(&home, &url, &hits);
    waiting.callback("/callback", &[("code", "good-code"), ("iss", &format!("{url}/admin"))]);
    assert!(waiting.finish().0.status.success());

    hits.revoke_fails.store(true, Ordering::SeqCst);
    let kept = backroom(&home, &["logout"], None);
    assert_eq!(kept.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&kept.stderr).contains("--force"));
    let profiles = json_stdout(&backroom(&home, &["profile", "list"], None));
    assert_eq!(profiles.as_array().unwrap().len(), 1);

    let forced = backroom(&home, &["logout", "--force"], None);
    assert!(String::from_utf8_lossy(&forced.stderr).contains("may still be active"));
    assert_eq!(json_stdout(&forced), json!({ "profile": "default", "revoked": false }));
    assert_eq!(hits.revoked.load(Ordering::SeqCst), 0);
}

#[test]
fn logout_of_a_pasted_token_profile_says_the_token_lives_on() {
    let (url, hits) = serve();
    let home = home("logout-pasted");
    login(&home, &url);
    let output = backroom(&home, &["logout", "--name", "default"], None);
    assert!(String::from_utf8_lossy(&output.stderr).contains("revoke it on the Tokens page"));
    assert_eq!(json_stdout(&output), json!({ "profile": "default", "revoked": false }));
    assert_eq!(hits.revoked.load(Ordering::SeqCst), 0);
    // The profile file gained no OAuth fields.
    login(&home, &url);
    let text = std::fs::read_to_string(home.join("config/backroom/config.toml")).unwrap();
    assert!(!text.contains("oauth") && !text.contains("api_base"), "{text}");

    let missing = backroom(&home, &["logout", "--name", "nope"], None);
    assert_eq!(missing.status.code(), Some(1));
}

#[test]
fn a_token_flag_and_the_browser_flags_exclude_each_other() {
    let (url, _) = serve();
    let home = home("login-flags");
    for args in [
        ["login", "--url", url.as_str(), "--token-stdin", "--token-prompt"],
        ["login", "--url", url.as_str(), "--token-prompt", "--no-browser"],
    ] {
        assert_eq!(backroom(&home, &args, Some(TOKEN)).status.code(), Some(2));
    }
}

// ── Path issuers ────────────────────────────────────────────────────────────────────────────────

#[test]
fn a_browser_login_to_another_panel_uses_its_issuer_and_api() {
    let (url, hits) = serve();
    let home = home("login-support");
    let panel = format!("{url}/support");
    let waiting = browser_login(&home, &panel, &hits);
    assert!(waiting.authorize.as_str().starts_with(&format!("{panel}/authorize?")));
    assert_eq!(waiting.param("resource"), format!("{url}/api/support/v1"));
    let page = waiting.callback("/callback", &[("code", "good-code"), ("iss", &panel)]);
    assert_eq!(page.status(), 200);
    let (output, stderr) = waiting.finish();
    assert!(output.status.success(), "stderr: {stderr}");

    let path = home.join("config/backroom/config.toml");
    let config: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    let profile = &config["profiles"]["default"];
    assert_eq!(
        profile["api_base"].as_str(),
        Some(format!("{url}/api/support/v1").as_str())
    );
    assert_eq!(profile["oauth"].as_bool(), Some(true));

    let out = json_stdout(&backroom(&home, &["logout"], None));
    assert_eq!(out, json!({ "profile": "default", "revoked": true }));
    assert_eq!(*hits.revoked_at.lock().unwrap(), ["/support/oauth/revoke"]);
}

#[test]
fn a_panel_without_a_bearer_api_has_no_browser_login() {
    let (url, _) = serve();
    let home = home("login-mcponly");
    let output = backroom(
        &home,
        &["login", "--url", &format!("{url}/mcponly"), "--no-browser"],
        None,
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("this panel has no Bearer API"), "{stderr}");
    assert!(!stderr.contains("/authorize"), "{stderr}");
}

#[test]
fn a_lone_root_panel_is_its_origins_issuer() {
    let (url, hits) = serve();
    *hits.flaw.lock().unwrap() = "root";
    let home = home("login-root");
    let waiting = browser_login(&home, &url, &hits);
    assert!(waiting.authorize.as_str().starts_with(&format!("{url}/authorize?")));
    // `/admin`'s issuer is refused: the root panel answers as the origin.
    let page = waiting.callback("/callback", &[("code", "good-code"), ("iss", &url)]);
    assert_eq!(page.status(), 200);
    let (output, stderr) = waiting.finish();
    assert!(output.status.success(), "stderr: {stderr}");
}

#[test]
fn a_pasted_token_with_an_api_base_is_no_oauth_profile() {
    let (url, hits) = serve();
    let home = home("login-api-base");
    let api_base = format!("{url}/api/support/v1");
    let output = backroom(
        &home,
        &["login", "--url", &url, "--api-base", &api_base, "--token-stdin"],
        Some(TOKEN),
    );
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = std::fs::read_to_string(home.join("config/backroom/config.toml")).unwrap();
    let config: toml::Table = text.parse().unwrap();
    let profile = &config["profiles"]["default"];
    assert_eq!(profile["api_base"].as_str(), Some(api_base.as_str()));
    assert!(
        profile.get("oauth").is_none_or(|oauth| oauth.as_bool() == Some(false)),
        "{text}"
    );
    // Logging out forgets it without revoking anything.
    let out = json_stdout(&backroom(&home, &["logout"], None));
    assert_eq!(out, json!({ "profile": "default", "revoked": false }));
    assert_eq!(hits.revoked.load(Ordering::SeqCst), 0);
}

/// A profile saved before panels had their own paths holds the bare origin; its panel, upgraded in place, now sits at
/// `/ops`. Logout finds the issuer from the stored `api_base`, never from the URL.
#[test]
fn a_pre_m26_profile_logs_out_of_its_upgraded_panel() {
    let (url, hits) = serve();
    *hits.flaw.lock().unwrap() = "ops";
    let home = home("logout-pre-m26");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        format!(
            "current = \"default\"\n\n[profiles.default]\nurl = \"{url}\"\ntoken = \"{TOKEN}\"\n\
             api_base = \"{url}/api/admin/v1\"\noauth = true\n"
        ),
    )
    .unwrap();
    let out = json_stdout(&backroom(&home, &["logout"], None));
    assert_eq!(out, json!({ "profile": "default", "revoked": true }));
    assert_eq!(*hits.revoked_at.lock().unwrap(), ["/ops/oauth/revoke"]);
}

/// Logout discovers from the profile's `api_base`: an issuer it lists with a query isn't one,
/// so nothing is revoked and the profile stays.
#[test]
fn logout_refuses_an_issuer_with_a_query() {
    let (url, hits) = serve();
    *hits.flaw.lock().unwrap() = "issuer_query";
    let home = home("logout-issuer-query");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        format!(
            "current = \"default\"\n\n[profiles.default]\nurl = \"{url}\"\ntoken = \"{TOKEN}\"\n\
             api_base = \"{url}/api/admin/v1\"\noauth = true\n"
        ),
    )
    .unwrap();
    let kept = backroom(&home, &["logout"], None);
    let stderr = String::from_utf8_lossy(&kept.stderr);
    assert_eq!(kept.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("`authorization_servers`"), "{stderr}");
    let profiles = json_stdout(&backroom(&home, &["profile", "list"], None));
    assert_eq!(profiles.as_array().unwrap().len(), 1);
    assert_eq!(hits.revoked.load(Ordering::SeqCst), 0);
    assert!(hits.revoked_at.lock().unwrap().is_empty());
}

/// A home whose profile stores `api_base` on `url`'s origin.
fn home_with_base(name: &str, url: &str, api: &str) -> Home {
    let home = home(name);
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        format!("current = \"default\"\n\n[profiles.default]\nurl = \"{url}\"\ntoken = \"{TOKEN}\"\napi_base = \"{url}{api}\"\n"),
    )
    .unwrap();
    home
}

fn stored_base(home: &Path) -> String {
    let text = std::fs::read_to_string(home.join("config/backroom/config.toml")).unwrap();
    let config: toml::Value = toml::from_str(&text).unwrap();
    config["profiles"]["default"]["api_base"].as_str().unwrap().to_owned()
}

/// A profile that stored the previous default API follows the panel's `api_version` answer once,
/// and keeps the new base.
#[test]
fn a_stored_previous_default_base_moves_once_and_is_kept() {
    let (url, hits) = serve();
    let home = home_with_base("moved-v1", &url, "/api/admin/v1");
    let first = backroom(&home, &["schema"], None);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(json_stdout(&first)["actor"]["id"], "agent:1");
    assert!(String::from_utf8_lossy(&first.stderr).contains("moved to"));
    assert_eq!(hits.moved.load(Ordering::SeqCst), 1);
    assert_eq!(stored_base(&home), format!("{url}/api/admin/v2"));
    let second = backroom(&home, &["schema", "--refresh"], None);
    assert!(second.status.success(), "{}", String::from_utf8_lossy(&second.stderr));
    assert_eq!(
        hits.moved.load(Ordering::SeqCst),
        1,
        "the second call goes to v2 directly"
    );
}

/// A keyed create that follows a moved panel sends its key again on the retried exchange.
#[test]
fn a_keyed_create_keeps_its_key_when_it_follows_a_move() {
    let (url, hits) = serve();
    let home = home_with_base("moved-create", &url, "/api/admin/v1");
    let out = backroom(
        &home,
        &[
            "create",
            "articles",
            "--data",
            r#"{"title":"A"}"#,
            "--idempotency-key",
            "moved-1",
        ],
        None,
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(hits.moved.load(Ordering::SeqCst), 1);
    let created = json_stdout(&out);
    assert_eq!(created["data"]["key"], "moved-1", "{created}");
}

/// An app that mounts its own API at `/api/admin/v1` keeps it: the CLI never rewrites a stored
/// base by its path.
#[test]
fn an_apps_own_v1_mount_keeps_its_base() {
    let (url, hits) = serve();
    *hits.flaw.lock().unwrap() = "own_v1";
    let home = home_with_base("own-v1", &url, "/api/admin/v1");
    let out = backroom(&home, &["schema"], None);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(json_stdout(&out)["actor"]["id"], "agent:1");
    assert_eq!(hits.own_v1.load(Ordering::SeqCst), 1, "the app's own v1 mount answered");
    assert_eq!(stored_base(&home), format!("{url}/api/admin/v1"));
}

/// A move is followed once: a panel whose new base answers `api_version` again is an error, not a
/// loop.
#[test]
fn a_move_is_followed_once() {
    let (url, hits) = serve();
    *hits.flaw.lock().unwrap() = "loop";
    let home = home_with_base("moved-loop", &url, "/api/admin/v1");
    let out = backroom(&home, &["--json", "schema"], None);
    assert!(!out.status.success());
    let body: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["error"]["code"], "api_version", "{body}");
    assert_eq!(hits.moved.load(Ordering::SeqCst), 2);
}

/// `run --expect-version` sends `expected_versions`, `list --versions` asks for the rows' versions,
/// and `prefill` prints an action's suggested input.
#[test]
fn expected_versions_list_versions_and_prefill() {
    let (url, _) = serve();
    let home = home("m38-versions");
    login(&home, &url);

    let ran = json_stdout(&backroom(
        &home,
        &[
            "run",
            "orders",
            "ship",
            "--target",
            "17",
            "--target",
            "a=b",
            "--expect-version",
            "17=v1",
            "--expect-version",
            "a=b=v2",
        ],
        None,
    ));
    assert_eq!(ran["received"]["expected_versions"], json!({ "17": "v1", "a=b": "v2" }));
    let plain = json_stdout(&backroom(&home, &["run", "orders", "ship", "--target", "17"], None));
    assert!(plain["received"].get("expected_versions").is_none(), "{plain}");
    let bad = backroom(
        &home,
        &["run", "orders", "ship", "--target", "17", "--expect-version", "17"],
        None,
    );
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("`ID=VERSION`"), "{bad:?}");

    let listed = json_stdout(&backroom(&home, &["list", "orders", "--versions"], None));
    assert!(
        listed["query"].as_array().unwrap().contains(&json!(["versions", "1"])),
        "{listed}"
    );
    let listed = json_stdout(&backroom(&home, &["list", "orders"], None));
    assert!(!listed["query"].to_string().contains("versions"), "{listed}");

    let prefill = json_stdout(&backroom(&home, &["prefill", "orders", "refund", "42"], None));
    assert_eq!(
        prefill,
        json!({ "data": { "amount_cents": 1250, "reason": "orders refund #42" } })
    );
}

/// An action that skipped some targets exits 4 with its outcomes; one that can run on none exits 3
/// and lists each target's reason; a stale request names the records that changed.
#[test]
fn skipped_targets_exit_by_what_ran_and_say_why() {
    let (url, _) = serve();
    let home = home("m38-skips");
    login(&home, &url);

    let some = backroom(
        &home,
        &["run", "orders", "ship-some", "--target", "16", "--target", "17"],
        None,
    );
    assert_eq!(some.status.code(), Some(4), "{some:?}");
    let reply: Value = serde_json::from_slice(&some.stdout).unwrap();
    assert_eq!(reply["outcomes"]["rejected"][0]["id"], "17");

    // Piped, a refusal prints its body (the terminal's message lines are a unit test of `Failure`).
    let none = backroom(
        &home,
        &["run", "orders", "ship-none", "--target", "17", "--target", "18"],
        None,
    );
    assert_eq!(none.status.code(), Some(3), "{none:?}");
    let body: Value = serde_json::from_slice(&none.stdout).unwrap();
    assert_eq!(body["error"]["code"], "nothing_runnable");
    assert_eq!(body["error"]["rejected"][0]["reason"], "Already shipped.");

    let stale = backroom(
        &home,
        &[
            "run",
            "orders",
            "ship-stale",
            "--target",
            "17",
            "--expect-version",
            "17=v1",
        ],
        None,
    );
    assert_eq!(stale.status.code(), Some(1), "{stale:?}");
    let body: Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(
        (body["error"]["code"].clone(), body["error"]["status"].clone()),
        (json!("stale_context"), json!(409))
    );

    let help = backroom(&home, &["run", "--help"], None);
    assert!(String::from_utf8_lossy(&help.stdout).contains("--expect-version <ID=VERSION>"));
    let help = backroom(&home, &["list", "--help"], None);
    assert!(String::from_utf8_lossy(&help.stdout).contains("--versions"));
    let help = backroom(&home, &["prefill", "--help"], None);
    assert!(help.status.success() && String::from_utf8_lossy(&help.stdout).contains("suggests"));
}

// --- `backroom import` ------------------------------------------------------------------------------

const ORDERS: &str = "number,quantity,Notes\nA-1,1,x\nA-2,2,y\n";

/// `backroom import <args…>` in a fresh directory holding `orders.csv`; the output and the directory.
fn import(home: &Path, name: &str, args: &[&str]) -> (Output, PathBuf) {
    let dir = empty_dir(home, name);
    std::fs::write(dir.join("orders.csv"), ORDERS).unwrap();
    let mut all = vec!["import"];
    all.extend_from_slice(args);
    (backroom_in(home, &dir, &all), dir)
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

#[test]
fn import_checks_only_and_exits_by_the_report() {
    let (url, hits) = serve();
    let home = home("import-check-m39");
    login(&home, &url);

    let (clean, dir) = import(&home, "clean", &["imports-clean", "orders.csv", "--check-only"]);
    assert_eq!(code(&clean), 0, "stderr: {}", String::from_utf8_lossy(&clean.stderr));
    let reply: Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!(reply["check"]["result"]["data"]["would_create"], 2, "{reply}");
    assert_eq!(reply["commit"], Value::Null, "{reply}");
    assert_eq!(entries(&dir), ["orders.csv"]);
    // It uploads to the check's file input, then sends only the check.
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["action"], "@import_check");
    assert_eq!(
        sent[0]["body"]["input"],
        json!({ "file": { "upload": "upl_@import_check.file" } })
    );

    // Invalid rows exit 4 and leave the errors file next to the file.
    let (invalid, dir) = import(&home, "invalid", &["imports-invalid", "orders.csv", "--check-only"]);
    assert_eq!(
        code(&invalid),
        4,
        "stderr: {}",
        String::from_utf8_lossy(&invalid.stderr)
    );
    assert_eq!(entries(&dir), ["orders.csv", "orders.csv.errors.csv"]);
    let errors = std::fs::read_to_string(dir.join("orders.csv.errors.csv")).unwrap();
    assert!(errors.contains("r-chk-invalid"), "{errors}");

    // A check that fails exits 5.
    let (failed, _) = import(&home, "failed", &["imports-failed", "orders.csv", "--check-only"]);
    assert_eq!(code(&failed), 5, "stderr: {}", String::from_utf8_lossy(&failed.stderr));
}

#[test]
fn import_sends_its_options_as_the_checks_input() {
    let (url, hits) = serve();
    let home = home("import-options-m39");
    login(&home, &url);
    let (output, _) = import(
        &home,
        "options",
        &[
            "imports-clean",
            "orders.csv",
            "--check-only",
            "--mode",
            "upsert",
            "--format",
            "csv",
            "--delimiter",
            "tab",
            "--map",
            "Order No=number",
            "--map",
            "Qty=quantity",
        ],
    );
    assert_eq!(code(&output), 0, "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(
        sent[0]["body"]["input"],
        json!({ "file": { "upload": "upl_@import_check.file" }, "mode": "upsert", "format": "csv", "delimiter": "\t",
                "columns": { "Order No": "number", "Qty": "quantity" } })
    );
    // `run --file` names a kernel action's input as the server does: one `@`.
    let dir = empty_dir(&home, "run-file");
    std::fs::write(dir.join("orders.csv"), ORDERS).unwrap();
    let run = backroom_in(
        &home,
        &dir,
        &["run", "imports-clean", "@import_check", "--file", "file=orders.csv"],
    );
    assert_eq!(code(&run), 0, "stderr: {}", String::from_utf8_lossy(&run.stderr));
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(
        sent.last().unwrap()["body"]["input"],
        json!({ "file": { "upload": "upl_@import_check.file" } })
    );
    let (bad, _) = import(&home, "bad-map", &["imports-clean", "orders.csv", "--map", "Qty"]);
    assert_eq!(code(&bad), 1);
    assert!(String::from_utf8_lossy(&bad.stderr).contains("`Header=field`"));
}

#[test]
fn import_commits_with_yes_and_exits_by_the_summary() {
    let (url, hits) = serve();
    let home = home("import-commit-m39");
    login(&home, &url);

    let args = ["imports-clean", "orders.csv", "--yes", "--reason", "The spring list."];
    let (clean, dir) = import(&home, "clean", &args);
    assert_eq!(code(&clean), 0, "stderr: {}", String::from_utf8_lossy(&clean.stderr));
    let reply: Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!(reply["commit"]["result"]["data"]["created"], 2, "{reply}");
    assert_eq!(entries(&dir), ["orders.csv"]);
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(sent[1]["action"], "@import");
    assert_eq!(
        sent[1]["body"],
        json!({ "input": { "check": "r-chk-clean" }, "reason": "The spring list." })
    );

    // Rejected rows exit 4; both errors files are saved.
    let (invalid, dir) = import(&home, "invalid", &["imports-invalid", "orders.csv", "--yes"]);
    assert_eq!(
        code(&invalid),
        4,
        "stderr: {}",
        String::from_utf8_lossy(&invalid.stderr)
    );
    assert_eq!(
        entries(&dir),
        ["orders.csv", "orders.csv.commit-errors.csv", "orders.csv.errors.csv"]
    );
    let commit_errors = std::fs::read_to_string(dir.join("orders.csv.commit-errors.csv")).unwrap();
    assert!(commit_errors.contains("r-imp-invalid"), "{commit_errors}");

    // A commit waiting for approval exits 6; a refused one 3, a request refused on its input 3.
    let (approval, _) = import(&home, "approval", &["imports-approval", "orders.csv", "--yes"]);
    assert_eq!(
        code(&approval),
        6,
        "stderr: {}",
        String::from_utf8_lossy(&approval.stderr)
    );
    let reply: Value = serde_json::from_slice(&approval.stdout).unwrap();
    assert_eq!(reply["commit"]["approval_id"], "a9", "{reply}");
    let (refused, _) = import(&home, "refused", &["imports-refused", "orders.csv", "--yes"]);
    assert_eq!(
        code(&refused),
        3,
        "stderr: {}",
        String::from_utf8_lossy(&refused.stderr)
    );
    let (expired, _) = import(&home, "expired", &["imports-expired", "orders.csv", "--yes"]);
    assert_eq!(
        code(&expired),
        3,
        "stderr: {}",
        String::from_utf8_lossy(&expired.stderr)
    );

    // Without `--yes`, a command that can't ask commits nothing.
    let before = hits.imports.lock().unwrap().len();
    let (unasked, _) = import(&home, "unasked", &["imports-clean", "orders.csv"]);
    assert_eq!(code(&unasked), 1);
    assert!(String::from_utf8_lossy(&unasked.stderr).contains("without `--yes`"));
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(sent.len(), before + 1, "only the check: {sent:?}");
}

/// The errors files are named for the format the server reads: it takes only a `.jsonl` name as
/// JSONL, so an `.ndjson` file is CSV unless `--format jsonl` says otherwise.
#[test]
fn import_names_its_errors_files_for_the_format_the_server_reads() {
    let (url, hits) = serve();
    let home = home("import-ndjson-m39");
    login(&home, &url);
    for (name, taken) in [
        ("orders.jsonl", "orders.jsonl.commit-errors.jsonl"),
        ("orders.ndjson", "orders.ndjson.commit-errors.csv"),
    ] {
        let dir = empty_dir(&home, name);
        std::fs::write(dir.join(name), ORDERS).unwrap();
        std::fs::write(dir.join(taken), "mine").unwrap();
        let output = backroom_in(&home, &dir, &["import", "imports-invalid", name, "--yes"]);
        assert_eq!(code(&output), 1, "{name}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(&format!("{taken} exists")),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(hits.imports.lock().unwrap().is_empty(), "nothing is sent");
}

#[test]
fn import_never_overwrites_an_errors_file() {
    let (url, hits) = serve();
    let home = home("import-overwrite-m39");
    login(&home, &url);
    let dir = empty_dir(&home, "taken");
    std::fs::write(dir.join("orders.csv"), ORDERS).unwrap();
    std::fs::write(dir.join("orders.csv.commit-errors.csv"), "mine").unwrap();
    let output = backroom_in(&home, &dir, &["import", "imports-invalid", "orders.csv", "--yes"]);
    assert_eq!(code(&output), 1);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("orders.csv.commit-errors.csv exists"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(hits.imports.lock().unwrap().is_empty(), "nothing is sent");
    assert_eq!(
        std::fs::read_to_string(dir.join("orders.csv.commit-errors.csv")).unwrap(),
        "mine"
    );
}

// --- `--api-base` and `BACKROOM_API_BASE` ---------------------------------------------------------

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn config_bytes(home: &Path) -> Vec<u8> {
    std::fs::read(home.join("config/backroom/config.toml")).unwrap()
}

/// `--url` and `--token` with `--api-base` reach that mount, and only it.
#[test]
fn an_api_base_override_reaches_its_mount() {
    let (url, hits) = serve();
    let home = home("api-base-flag");
    let support = format!("{url}/api/support/v1");
    let out = backroom(
        &home,
        &["--url", &url, "--token", TOKEN, "--api-base", &support, "schema"],
        None,
    );
    assert_eq!(json_stdout(&out)["actor"]["id"], "agent:1");
    assert_eq!(hits.support.load(Ordering::SeqCst), 1);
    assert_eq!(hits.requests.load(Ordering::SeqCst), 1, "nothing else is asked");
}

/// The environment variable alone does the same, and the flag beats it.
#[test]
fn backroom_api_base_alone_works_and_the_flag_beats_it() {
    let (url, hits) = serve();
    let home = home("api-base-env");
    let support = format!("{url}/api/support/v1");
    let env = [("BACKROOM_API_BASE", support.as_str())];
    let out = backroom_env(&home, &["--url", &url, "--token", TOKEN, "schema"], None, &env);
    json_stdout(&out);
    assert_eq!(hits.support.load(Ordering::SeqCst), 1);

    let previous = format!("{url}/api/admin/v1");
    let env = [("BACKROOM_API_BASE", previous.as_str())];
    let out = backroom_env(
        &home,
        &[
            "--url",
            &url,
            "--token",
            TOKEN,
            "--api-base",
            &support,
            "schema",
            "--refresh",
        ],
        None,
        &env,
    );
    json_stdout(&out);
    assert_eq!(hits.support.load(Ordering::SeqCst), 2);
    assert_eq!(
        hits.moved.load(Ordering::SeqCst),
        0,
        "the variable's base is never asked"
    );
}

/// The override beats a profile's stored base and never touches the profile, even when the
/// overridden base answers that the API moved.
#[test]
fn an_override_beats_the_stored_base_and_leaves_the_profile_alone() {
    let (url, hits) = serve();
    let home = home_with_base("api-base-profile", &url, "/api/support/v1");
    let before = config_bytes(&home);
    let admin = format!("{url}/api/admin/v2");
    json_stdout(&backroom(&home, &["--api-base", &admin, "schema"], None));
    assert_eq!(hits.support.load(Ordering::SeqCst), 0, "the stored base isn't asked");
    assert_eq!(config_bytes(&home), before);

    let previous = format!("{url}/api/admin/v1");
    let moved = backroom(&home, &["--api-base", &previous, "schema", "--refresh"], None);
    assert_eq!(json_stdout(&moved)["actor"]["id"], "agent:1");
    assert_eq!(hits.moved.load(Ordering::SeqCst), 1);
    assert_eq!(config_bytes(&home), before, "an overridden base's move isn't saved");
}

/// A base off the panel URL's origin is refused before any request.
#[test]
fn a_cross_origin_override_is_refused_before_any_request() {
    let (url, hits) = serve();
    let home = home("api-base-origin");
    let port = url.rsplit(':').next().unwrap();
    let other_port = if port == "1" { "2" } else { "1" };
    for base in [
        "http://example.com/api/admin/v2".to_owned(),
        format!("http://127.0.0.1:{other_port}/api/admin/v2"),
        format!("https://127.0.0.1:{port}/api/admin/v2"),
        format!("http://user:secret@127.0.0.1:{port}/api/admin/v2"),
        format!("{url}/api/admin/v2?x=1"),
        format!("{url}/api/admin/v2#top"),
        "file:///api/admin/v2".to_owned(),
        "mailto:a@b".to_owned(),
    ] {
        let out = backroom(
            &home,
            &["--url", &url, "--token", TOKEN, "--api-base", &base, "schema"],
            None,
        );
        assert_eq!(out.status.code(), Some(2), "{base}: {}", stderr_of(&out));
        assert!(
            stderr_of(&out).contains("must be on the panel URL's origin"),
            "{base}: {}",
            stderr_of(&out)
        );
        let env = [("BACKROOM_API_BASE", base.as_str())];
        let out = backroom_env(&home, &["--url", &url, "--token", TOKEN, "schema"], None, &env);
        assert_eq!(out.status.code(), Some(2), "{base} (env): {}", stderr_of(&out));
    }
    // An opaque panel URL has no origin to match, not even its own.
    for opaque in ["file:///x", "mailto:a@b"] {
        let out = backroom(
            &home,
            &["--url", opaque, "--token", TOKEN, "--api-base", opaque, "schema"],
            None,
        );
        assert_eq!(out.status.code(), Some(2), "{opaque}: {}", stderr_of(&out));
    }
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0);
}

/// With no config directory, the URL, the token's variable and an override work, and nothing is
/// written.
#[test]
fn an_override_needs_no_config_directory() {
    let (url, hits) = serve();
    let home = home("api-base-no-config");
    let support = format!("{url}/api/support/v1");
    let env = [("BACKROOM_TOKEN", TOKEN), ("BACKROOM_API_BASE", support.as_str())];
    json_stdout(&backroom_env(&home, &["--url", &url, "schema"], None, &env));
    assert_eq!(hits.support.load(Ordering::SeqCst), 1);
    assert!(!home.join("config").exists());
}

/// A pasted token's login keeps a base on the panel's origin, and refuses another one before
/// reading the token or saving anything.
#[test]
fn a_pasted_logins_base_is_checked_before_the_token_is_read() {
    let (url, hits) = serve();
    let home = home("api-base-login-origin");
    let out = backroom(
        &home,
        &[
            "login",
            "--url",
            &url,
            "--api-base",
            "http://example.com/api/admin/v2",
            "--token-stdin",
        ],
        Some(TOKEN),
    );
    assert_eq!(out.status.code(), Some(2), "{}", stderr_of(&out));
    assert!(!home.join("config").exists(), "nothing saved");
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0);
}

/// A browser login learns its base from the panel: an override, from the flag or the
/// environment, is refused before OAuth starts.
#[test]
fn a_browser_login_takes_no_override() {
    let (url, hits) = serve();
    let home = home("api-base-browser");
    let support = format!("{url}/api/support/v1");
    let out = backroom(
        &home,
        &["login", "--url", &url, "--api-base", &support, "--no-browser"],
        None,
    );
    assert_eq!(out.status.code(), Some(2), "{}", stderr_of(&out));
    assert!(
        stderr_of(&out).contains("`--api-base` goes with a pasted token"),
        "{}",
        stderr_of(&out)
    );
    assert!(!stderr_of(&out).contains("BACKROOM_API_BASE"), "{}", stderr_of(&out));
    let env = [("BACKROOM_API_BASE", support.as_str())];
    let out = backroom_env(&home, &["login", "--url", &url, "--no-browser"], None, &env);
    assert_eq!(out.status.code(), Some(2), "{}", stderr_of(&out));
    assert!(
        stderr_of(&out).contains("`BACKROOM_API_BASE` goes with a pasted token"),
        "{}",
        stderr_of(&out)
    );
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0);
    assert!(!home.join("config").exists());
}

/// Two mounts on one panel URL keep their own cached manifests.
#[test]
fn two_bases_on_one_url_keep_their_own_caches() {
    let (url, _) = serve();
    let home = home("api-base-cache");
    let support = format!("{url}/api/support/v1");
    json_stdout(&backroom(&home, &["--url", &url, "--token", TOKEN, "schema"], None));
    json_stdout(&backroom(
        &home,
        &["--url", &url, "--token", TOKEN, "--api-base", &support, "schema"],
        None,
    ));
    let cached = std::fs::read_dir(home.join("cache/backroom")).unwrap().count();
    assert_eq!(cached, 2);
}

/// A login that saves the variable's base says so on stderr; the flag needs no word.
#[test]
fn a_login_says_when_it_saves_the_variables_base() {
    let (url, _) = serve();
    let support = format!("{url}/api/support/v1");
    let home_env = home("api-base-login-env");
    let env = [("BACKROOM_API_BASE", support.as_str())];
    let out = backroom_env(&home_env, &["login", "--url", &url, "--token-stdin"], Some(TOKEN), &env);
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(
        stderr_of(&out).contains("(from BACKROOM_API_BASE); saved to profile `default`"),
        "{}",
        stderr_of(&out)
    );
    assert_eq!(stored_base(&home_env), support);

    // A base the panel moves is saved moved, and the word names the saved one.
    let previous = format!("{url}/api/admin/v1");
    let home_moved = home("api-base-login-moved");
    let env = [("BACKROOM_API_BASE", previous.as_str())];
    let out = backroom_env(
        &home_moved,
        &["login", "--url", &url, "--token-stdin"],
        Some(TOKEN),
        &env,
    );
    assert!(out.status.success(), "{}", stderr_of(&out));
    let saved = stored_base(&home_moved);
    assert_eq!(saved, format!("{url}/api/admin/v2"));
    assert!(
        stderr_of(&out).contains(&format!("using API base `{saved}`")),
        "{}",
        stderr_of(&out)
    );

    let home_flag = home("api-base-login-flag");
    let out = backroom(
        &home_flag,
        &["login", "--url", &url, "--api-base", &support, "--token-stdin"],
        Some(TOKEN),
    );
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(!stderr_of(&out).contains("BACKROOM_API_BASE"), "{}", stderr_of(&out));
    assert_eq!(stored_base(&home_flag), support);
}

// --- the protocol's exchanges: the CLI's halves ------------------------------------------------------

/// The fact checker the server half and the downstream replay use.
#[path = "../../../fixtures/downstream-app/tests/support/facts.rs"]
mod facts;

/// Step `label` of exchange `name` (`crates/backroom-contract/exchanges/`).
fn exchange_step(name: &str, label: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../backroom-contract/exchanges/{name}.json"));
    let exchange: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("the exchange")).expect("JSON");
    exchange["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|step| step["label"] == label)
        .cloned()
        .unwrap_or_else(|| panic!("{name} has no step `{label}`"))
}

/// A reply the mock sends for one request: the status of step `label` of exchange `name`, and a
/// body written here, held to every fact of that step.
struct Scripted {
    method: &'static str,
    path: &'static str,
    status: u16,
    body: String,
    /// A header the request must carry (the reply is `400` without it), as the step sends it.
    requires: Option<(&'static str, String)>,
}

impl Scripted {
    fn requiring(mut self, name: &'static str, value: &str) -> Self {
        self.requires = Some((name, value.to_owned()));
        self
    }
}

fn scripted(name: &str, label: &str, method: &'static str, path: &'static str, body: Value) -> Scripted {
    scripted_with(name, label, method, path, body, &facts::Known::new())
}

/// [`scripted`], with the values the step's facts name (`{api}`).
fn scripted_with(
    name: &str,
    label: &str,
    method: &'static str,
    path: &'static str,
    body: Value,
    known: &facts::Known,
) -> Scripted {
    let step = exchange_step(name, label);
    let text = body.to_string();
    let headers = std::collections::BTreeMap::new();
    let observed = facts::Observed {
        json: &body,
        headers: &headers,
        text: &text,
    };
    for fact in step["facts"].as_array().into_iter().flatten() {
        if let Err(failure) = facts::check(fact, &observed, known) {
            panic!("{name}, step {label}: {failure}");
        }
    }
    Scripted {
        method,
        path,
        status: step["reply"]["status"].as_u64().expect("a status") as u16,
        body: text,
        requires: None,
    }
}

/// A panel that answers each scripted request with its reply, `/schema` (when no reply is scripted
/// for it) as [`serve`]'s does, and anything else `404`; it counts every request.
fn serve_scripted(replies: Vec<Scripted>) -> (String, Arc<Hits>) {
    let hits = Arc::new(Hits::default());
    let replies = Arc::new(replies);
    let state = hits.clone();
    let fallback = move |request: axum::extract::Request| {
        let (replies, hits) = (replies.clone(), state.clone());
        async move {
            let path = request.uri().path().to_owned();
            match replies
                .iter()
                .find(|reply| reply.method == request.method().as_str() && reply.path == path)
            {
                Some(reply)
                    if reply.requires.as_ref().is_some_and(|(name, value)| {
                        request.headers().get(*name).and_then(|held| held.to_str().ok()) != Some(value.as_str())
                    }) =>
                {
                    (StatusCode::BAD_REQUEST, format!("expected {:?}", reply.requires)).into_response()
                }
                Some(reply) => (
                    StatusCode::from_u16(reply.status).expect("a status"),
                    [("content-type", "application/json")],
                    reply.body.clone(),
                )
                    .into_response(),
                None if request.method() == "GET" && path == "/api/admin/v2/schema" => {
                    schema(State(hits), request.headers().clone()).await
                }
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    };
    let app = Router::new()
        .fallback(fallback)
        .layer(axum::middleware::from_fn_with_state(hits.clone(), counted))
        .with_state(hits.clone());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    (url, hits)
}

fn failed_with(output: &Output, code: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("the error body, as JSON")
}

/// `error-bodies`: a backroom error prints its envelope with the status beside the code; the
/// framework's `{"message": …}` body prints as it came.
#[test]
fn the_error_bodies_exchange() {
    let (url, _) = serve_scripted(vec![
        scripted(
            "error-bodies",
            "backroom",
            "GET",
            "/api/admin/v2/resources/no-such-resource",
            json!({ "error": { "code": "not_found", "message": "No such resource.", "trace_id": "0af7651916cd43dd8448eb211c80319c" } }),
        ),
        scripted(
            "error-bodies",
            "framework",
            "DELETE",
            "/api/admin/v2/resources/articles/records/1",
            json!({ "message": "Method Not Allowed" }),
        ),
    ]);
    let home = home("exchange-errors");
    login(&home, &url);
    let missing = failed_with(&backroom(&home, &["list", "no-such-resource"], None), 1);
    assert_eq!(missing["error"]["code"], "not_found");
    assert_eq!(missing["error"]["status"], 404);
    let framework = failed_with(&backroom(&home, &["delete", "articles", "1", "--yes"], None), 1);
    assert_eq!(framework, json!({ "message": "Method Not Allowed" }));
}

/// `too-large`: the value limit's envelope keeps its key and limit; the byte limit's framework body
/// prints as it came.
#[test]
fn the_too_large_exchange() {
    let (url, _) = serve_scripted(vec![
        scripted(
            "too-large",
            "values",
            "PATCH",
            "/api/admin/v2/resources/articles/records/1",
            json!({ "error": { "code": "too_large", "message": "The request holds more than 100000 JSON values.",
                               "key": "error.json_too_large", "params": { "max": 100000 } } }),
        ),
        scripted(
            "too-large",
            "bytes",
            "PATCH",
            "/api/admin/v2/resources/articles/records/2",
            json!({ "message": "The POST data is too large." }),
        ),
    ]);
    let home = home("exchange-too-large");
    login(&home, &url);
    let data = r#"{"title":"x"}"#;
    let values = failed_with(&backroom(&home, &["update", "articles", "1", "--data", data], None), 1);
    assert_eq!(values["error"]["key"], "error.json_too_large");
    assert_eq!(values["error"]["params"]["max"], 100000);
    assert_eq!(values["error"]["status"], 413);
    let bytes = failed_with(&backroom(&home, &["update", "articles", "2", "--data", data], None), 1);
    assert_eq!(bytes, json!({ "message": "The POST data is too large." }));
}

/// `bearer-token`: a token without the `bkrm_` prefix is refused before any request; a wrong one
/// is the server's `401`, a refusal.
#[test]
fn the_bearer_token_exchange() {
    let (url, hits) = serve_scripted(vec![]);
    let home = home("exchange-token");
    let unprefixed = backroom(
        &home,
        &["login", "--url", &url, "--token-stdin"],
        Some("not-a-backroom-token\n"),
    );
    assert_eq!(unprefixed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&unprefixed.stderr).contains("tokens start with `bkrm_`"));
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0, "no request");

    // A wrong token: the exchange's `401`, as the server sends it.
    let (url, hits) = serve_scripted(vec![scripted(
        "bearer-token",
        "unprefixed",
        "GET",
        "/api/admin/v2/schema",
        json!({ "error": { "code": "unauthenticated", "message": "Unauthenticated.", "key": "error.unauthenticated", "params": {} } }),
    )]);
    let wrong = backroom(&home, &["--url", &url, "--token", "bkrm_wrong_secret", "schema"], None);
    let body = failed_with(&wrong, 3);
    assert_eq!(body["error"]["code"], "unauthenticated");
    assert_eq!(body["error"]["status"], 401);
    assert!(hits.requests.load(Ordering::SeqCst) > 0);
}

/// `api-version`: a CLI pointed at the previous mount meets `404 api_version`, moves to
/// `error.params.base` on the same origin and sends the request again, once.
#[test]
fn the_api_version_exchange() {
    let known: facts::Known = [("api".to_owned(), json!("/api/admin/v2"))].into_iter().collect();
    let moved = || {
        json!({ "error": { "code": "api_version", "message": "This API version is no longer served.",
                           "key": "error.api_version", "params": { "base": "/api/admin/v2" } } })
    };
    let (url, hits) = serve_scripted(vec![
        scripted_with(
            "api-version",
            "previous-schema",
            "GET",
            "/api/admin/v1/schema",
            moved(),
            &known,
        ),
        scripted_with(
            "api-version",
            "previous",
            "GET",
            "/api/admin/v1/resources/articles",
            moved(),
            &known,
        ),
        Scripted {
            method: "GET",
            path: "/api/admin/v2/resources/articles",
            status: 200,
            body: json!({ "data": [{ "id": 1, "title": "Moved" }], "page": 1, "per_page": 25, "total": 1 }).to_string(),
            requires: None,
        },
    ]);
    let home = home("exchange-api-version");
    let login = backroom(
        &home,
        &[
            "login",
            "--url",
            &url,
            "--api-base",
            &format!("{url}/api/admin/v1"),
            "--token-stdin",
        ],
        Some(TOKEN),
    );
    assert!(login.status.success(), "{}", stderr_of(&login));
    let listed = backroom(&home, &["list", "articles", "--json"], None);
    assert!(listed.status.success(), "{}", stderr_of(&listed));
    let out: Value = serde_json::from_slice(&listed.stdout).expect("JSON");
    assert_eq!(out["data"][0]["title"], "Moved", "{out}");
    assert!(hits.requests.load(Ordering::SeqCst) >= 2);
}

/// `if-match`: `--if-version` goes out as `If-Match: "<version>"`, and a stale one prints the
/// `409 record_changed` envelope with the current version.
#[test]
fn the_if_match_exchange() {
    let known: facts::Known = [("v2".to_owned(), json!("v2"))].into_iter().collect();
    let (url, _) = serve_scripted(vec![
        scripted_with(
            "if-match",
            "stale",
            "PATCH",
            "/api/admin/v2/resources/articles/records/1",
            json!({ "error": { "code": "record_changed", "message": "This record changed since you read it.",
                               "key": "error.record_changed", "params": {}, "current_version": "v2" } }),
            &known,
        )
        .requiring("if-match", "\"v1\""),
    ]);
    let home = home("exchange-if-match");
    login(&home, &url);
    let stale = backroom(
        &home,
        &[
            "update",
            "articles",
            "1",
            "--data",
            r#"{"title":"Mine"}"#,
            "--if-version",
            "v1",
        ],
        None,
    );
    let body = failed_with(&stale, 1);
    assert_eq!(body["error"]["code"], "record_changed", "{body}");
    assert_eq!(body["error"]["current_version"], "v2", "{body}");
    assert_eq!(body["error"]["status"], 409, "{body}");
}

/// `large-integers`: the CLI prints the digits it received, exactly.
#[test]
fn the_large_integers_exchange() {
    let known: facts::Known = [("integer_field".to_owned(), json!("related_id"))]
        .into_iter()
        .collect();
    let row: Value = serde_json::from_str(
        r#"{"data":{"id":1,"title":"Wide","related_id":9007199254740993},"labels":{},"version":"v1","actions":{}}"#,
    )
    .expect("JSON");
    let (url, _) = serve_scripted(vec![scripted_with(
        "large-integers",
        "read",
        "GET",
        "/api/admin/v2/resources/articles/records/1",
        row,
        &known,
    )]);
    let home = home("exchange-large-integers");
    login(&home, &url);
    let got = backroom(&home, &["get", "articles", "1", "--json"], None);
    assert!(got.status.success(), "{}", stderr_of(&got));
    let out = String::from_utf8_lossy(&got.stdout);
    assert!(out.contains("9007199254740993"), "{out}");
    assert!(!out.contains("9007199254740992"), "{out}");
}

// ── A saved token stays with its panel ───────────────────────────────────────────────────────────

/// A `--url` or `BACKROOM_URL` on another origin never carries the profile's saved token there: the
/// command refuses before any request. An explicit token makes the call stateless, a URL on the
/// profile's own origin keeps working, and an explicit token on the profile's URL is the caller's
/// choice.
#[test]
fn a_foreign_url_never_gets_a_saved_profiles_token() {
    let (url, hits) = serve();
    let (foreign, foreign_hits) = serve();
    let home = home("foreign-url");
    login(&home, &url);

    let refused = |output: &Output, source: &str| {
        assert_eq!(output.status.code(), Some(2), "{}", stderr_of(output));
        let stderr = stderr_of(output);
        assert!(stderr.contains(&format!("`{source}`")), "{stderr}");
        assert!(stderr.contains("profile `default`"), "{stderr}");
        assert!(!stderr.contains(TOKEN), "{stderr}");
    };
    refused(
        &backroom(&home, &["--url", &foreign, "schema", "--refresh"], None),
        "--url",
    );
    refused(
        &backroom(&home, &["schema", "--refresh", "--url", &foreign], None),
        "--url",
    );
    refused(
        &backroom_env(&home, &["schema", "--refresh"], None, &[("BACKROOM_URL", &foreign)]),
        "BACKROOM_URL",
    );
    refused(
        &backroom(&home, &["--url", "https://panel.example.invalid", "schema"], None),
        "--url",
    );
    // Another port on the same host is another origin.
    let port = foreign.rsplit(':').next().unwrap();
    refused(
        &backroom(&home, &["--url", &format!("http://localhost:{port}"), "schema"], None),
        "--url",
    );
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);

    // With its own token the override is stateless and reaches the other panel.
    let schema = json_stdout(&backroom(
        &home,
        &["--url", &foreign, "--token", TOKEN, "schema", "--refresh"],
        None,
    ));
    assert_eq!(schema["actor"]["id"], "agent:1");
    let env = [("BACKROOM_URL", foreign.as_str()), ("BACKROOM_TOKEN", TOKEN)];
    json_stdout(&backroom_env(&home, &["schema", "--refresh"], None, &env));
    assert!(foreign_hits.requests.load(Ordering::SeqCst) >= 2);

    // The profile's own origin, with another path, keeps working; so does an explicit token on
    // the profile's URL.
    let before = hits.requests.load(Ordering::SeqCst);
    json_stdout(&backroom(
        &home,
        &["--url", &format!("{url}/admin"), "schema", "--refresh"],
        None,
    ));
    json_stdout(&backroom(&home, &["--token", TOKEN, "schema", "--refresh"], None));
    assert!(hits.requests.load(Ordering::SeqCst) >= before + 2);
}

/// A pasted token's profile on plain http away from this computer (an intranet panel) has no
/// `https` origin, yet a URL override is still compared by scheme, host and port: a foreign one is
/// refused, the profile's own origin passes the check.
#[test]
fn a_plain_http_intranet_profile_keeps_its_token_too() {
    let (foreign, foreign_hits) = serve();
    let home = home("intranet-profile");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.toml"),
        format!("current = \"intranet\"\n\n[profiles.intranet]\nurl = \"http://intranet.invalid:8080\"\ntoken = \"{TOKEN}\"\n"),
    )
    .unwrap();

    for other in [
        foreign.as_str(),
        "http://other.invalid:8080",
        "http://intranet.invalid:8081",
        "https://intranet.invalid:8080",
    ] {
        let output = backroom(&home, &["--url", other, "schema", "--refresh"], None);
        assert_eq!(output.status.code(), Some(2), "{other}: {}", stderr_of(&output));
        assert!(
            stderr_of(&output).contains("profile `intranet`"),
            "{}",
            stderr_of(&output)
        );
    }
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);

    // The same origin (any path, the host in any case) passes the check and goes on to the
    // network, which has no such host.
    for same in ["http://intranet.invalid:8080/other", "http://INTRANET.invalid:8080"] {
        let output = backroom(&home, &["--url", same, "schema", "--refresh"], None);
        assert_eq!(output.status.code(), Some(1), "{same}: {}", stderr_of(&output));
        assert!(
            !stderr_of(&output).contains("profile `intranet`"),
            "{}",
            stderr_of(&output)
        );
    }
}

/// A saved API base off its profile's own panel (a hand-edited profile, or one an older release
/// saved) is refused before any request: on a command, and on an OAuth profile's logout, which
/// keeps the profile unless `--force` forgets it without contacting anyone.
#[test]
fn a_stored_api_base_off_the_profiles_panel_is_refused() {
    let (url, hits) = serve();
    let (foreign, foreign_hits) = serve();
    let home = home("stored-base");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let with_user = |at: &str| at.replace("127.0.0.1", "ada:pw-s3cret@127.0.0.1");
    for (panel, base) in [
        (url.clone(), format!("{foreign}/api/admin/v2?token=f-s3cret")),
        (url.clone(), format!("{}/api/admin/v2", with_user(&url))),
        (url.clone(), format!("{url}/api/admin/v2?key=q-s3cret")),
        (with_user(&url), format!("{foreign}/api/admin/v2")),
    ] {
        let config = format!(
            "current = \"default\"\n\n[profiles.default]\nurl = \"{panel}\"\ntoken = \"{TOKEN}\"\napi_base = \"{base}\"\noauth = true\n"
        );
        std::fs::write(&path, &config).unwrap();
        // The refusal names origins only: no token, password or query value reaches the terminal.
        let quiet = |stderr: &str| {
            for secret in [TOKEN, "s3cret", "pw-", "?key", "?token", "/api/admin"] {
                assert!(!stderr.contains(secret), "{secret} in {stderr}");
            }
        };
        let schema = backroom(&home, &["schema", "--refresh"], None);
        assert_eq!(schema.status.code(), Some(1), "{base}: {}", stderr_of(&schema));
        let stderr = stderr_of(&schema);
        assert!(
            stderr.contains("profile `default`'s saved API base (on http://127.0.0.1:"),
            "{stderr}"
        );
        quiet(&stderr);

        let logout = backroom(&home, &["logout"], None);
        assert_eq!(logout.status.code(), Some(1), "{base}: {}", stderr_of(&logout));
        assert!(stderr_of(&logout).contains("saved API base"), "{}", stderr_of(&logout));
        quiet(&stderr_of(&logout));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), config, "the profile is kept");

        let forced = backroom(&home, &["logout", "--force"], None);
        assert!(stderr_of(&forced).contains("saved API base"), "{}", stderr_of(&forced));
        quiet(&stderr_of(&forced));
        assert_eq!(json_stdout(&forced), json!({ "profile": "default", "revoked": false }));
    }
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0);
}

/// A pasted token's profile is never revoked by `logout`, which so never uses its saved API base:
/// one off its panel doesn't stop the profile from being forgotten, and nothing is contacted.
#[test]
fn a_pasted_token_profile_with_a_foreign_base_logs_out_without_a_request() {
    let (url, hits) = serve();
    let (foreign, foreign_hits) = serve();
    let home = home("pasted-stored-base");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        format!(
            "current = \"default\"\n\n[profiles.default]\nurl = \"{url}\"\ntoken = \"{TOKEN}\"\napi_base = \"{foreign}/api/admin/v2\"\n"
        ),
    )
    .unwrap();
    let logout = backroom(&home, &["logout"], None);
    assert_eq!(json_stdout(&logout), json!({ "profile": "default", "revoked": false }));
    assert!(
        stderr_of(&logout).contains("revoke it on the Tokens page"),
        "{}",
        stderr_of(&logout)
    );
    assert!(
        !std::fs::read_to_string(&path).unwrap().contains(TOKEN),
        "the profile is forgotten"
    );
    assert_eq!(foreign_hits.requests.load(Ordering::SeqCst), 0);
    assert_eq!(hits.requests.load(Ordering::SeqCst), 0);
}

/// An explicit URL and token make a stateless call: it never reads the config, so a broken one
/// doesn't fail it.
#[test]
fn a_stateless_call_reads_no_config() {
    let (url, _) = serve();
    let home = home("stateless-config");
    let dir = home.join("config/backroom");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "this isn't [toml").unwrap();
    let schema = json_stdout(&backroom(&home, &["--url", &url, "--token", TOKEN, "schema"], None));
    assert_eq!(schema["actor"]["id"], "agent:1");
    let env = [("BACKROOM_URL", url.as_str()), ("BACKROOM_TOKEN", TOKEN)];
    json_stdout(&backroom_env(&home, &["schema", "--refresh"], None, &env));
    // A call that reads profiles still says the config is broken.
    let broken = backroom(&home, &["schema"], None);
    assert_eq!(broken.status.code(), Some(1));
    assert!(stderr_of(&broken).contains("invalid"), "{}", stderr_of(&broken));
}

/// `backroom` names itself in usage as it was run: a renamed copy or a symlink keeps its name.
#[cfg(unix)]
#[test]
fn the_stock_usage_names_the_executable_as_run() {
    let home = home("alias");
    let alias = home.join("panel");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_backroom"), &alias).unwrap();
    let help = Command::new(&alias).arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    assert!(help.contains("\nUsage: panel [OPTIONS] <COMMAND>\n"), "{help}");
    let wrong = Command::new(&alias).arg("bogus").output().unwrap();
    assert_eq!(wrong.status.code(), Some(2));
    assert!(stderr_of(&wrong).contains("Usage: panel "), "{}", stderr_of(&wrong));
}

#[test]
fn page_json_includes_tabs_and_import_commits_existing_check_run() {
    let (url, hits) = serve();
    let home = home("page-tabs-and-import-commit");
    login(&home, &url);

    let page = json_stdout(&backroom(&home, &["page", "ops"], None));
    assert!(page.get("tabs").is_some_and(Value::is_array), "{page}");

    let help = backroom(&home, &["tab", "--help"], None);
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("not a title, SKU or number"), "{help_text}");

    let help = backroom(&home, &["import", "--help"], None);
    let words = String::from_utf8_lossy(&help.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(words.contains("no errors file is saved either"), "{words}");
    assert!(words.contains("`backroom artifact run <id>`"), "{words}");

    let committed = backroom(
        &home,
        &["import", "imports-clean", "--commit", "r-chk-clean", "--yes"],
        None,
    );
    assert_eq!(code(&committed), 0, "stderr: {}", stderr_of(&committed));
    let reply: Value = serde_json::from_slice(&committed.stdout).unwrap();
    assert_eq!(reply["commit"]["result"]["data"]["created"], 2, "{reply}");
    let sent = hits.imports.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "only @import sent (no re-check): {sent:?}");
    assert_eq!(sent[0]["action"], "@import");
    assert_eq!(sent[0]["body"], json!({ "input": { "check": "r-chk-clean" } }));
}
