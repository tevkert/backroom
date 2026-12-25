//! The wire contract harness checks what it should and leaves alone what it should: a broken
//! reply becomes a `599` that fails the test's own status assertion, the log and the gate's file
//! hold it, and files, pages, `HEAD` and bodiless replies pass through.

use std::panic::{AssertUnwindSafe, catch_unwind};

use backroom::ActorKind;
use laravel::http::{IntoResponse, Json, Response, StatusCode};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::common::wire::{VIOLATION_HEADER, VIOLATION_STATUS};

const API: &str = "/api/admin/v2";

async fn bad() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "oops": 1 }))).into_response()
}

async fn ok_json() -> Response {
    Json(json!({ "fine": true })).into_response()
}

async fn ok_garbage_json() -> Response {
    ([("content-type", "application/json")], "not json at all").into_response()
}

/// A `204` that sends a body anyway, as plain text.
async fn no_content_with_text() -> Response {
    (StatusCode::NO_CONTENT, [("content-type", "text/plain")], "surprise").into_response()
}

/// A JSON reply whose body breaks off while it is read.
async fn cut_off() -> Response {
    let chunks = futures::stream::iter([
        Ok(common::axum::body::Bytes::from_static(b"{\"err")),
        Err(std::io::Error::other("the connection dropped")),
    ]);
    let mut response = common::axum::response::Response::new(common::axum::body::Body::from_stream(chunks));
    *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    response.headers_mut().insert(
        "content-type",
        laravel::http::HeaderValue::from_static("application/json"),
    );
    Response::from_http(response)
}

async fn panics() -> Response {
    panic!("the handler fell over")
}

async fn tagged(laravel::routing::Params(which): laravel::routing::Params<String>) -> Response {
    let data = match which.as_str() {
        "extra" => json!({ "kind": "a", "x": 1, "extra": 2 }),
        "wrong" => json!({ "kind": "a", "x": "one" }),
        _ => json!({ "kind": "b", "y": "fine" }),
    };
    Json(json!({ "data": data })).into_response()
}

/// A widget item as the server sends it; `extra` adds a key no value card has.
async fn widget(laravel::routing::Params(which): laravel::routing::Params<String>) -> Response {
    let mut card = json!({
        "kind": "value", "value": 1, "format": { "type": "number", "decimals": null, "unit": null },
        "label": null, "tone": null, "compare": null, "spark": null, "polarity": "higher_is_better",
    });
    if which == "extra" {
        card["extra"] = json!(2);
    }
    Json(json!({ "data": {
        "id": "w", "kind": "widget", "title": "W", "resource": null, "metric": null, "range": null,
        "ranges": [], "computed_at": "2026-12-03T10:00:00Z", "cached": false, "data": card,
    } }))
    .into_response()
}

/// Adds an `x-routes` entry on both mounts.
fn entry(bundle: &mut Value, method: &str, path: &str, replies: Value) {
    let routes = bundle["x-routes"].as_array_mut().expect("x-routes");
    // Before the catch-all, as a registered route would be.
    let at = routes.len() - 2;
    routes.insert(
        at,
        json!({ "method": method, "path": path, "mount": "both", "replies": replies }),
    );
}

/// The test routes, under the bearer mount (`/api` is the `api` group's prefix).
fn with_test_routes(builder: laravel::foundation::ApplicationBuilder) -> laravel::foundation::ApplicationBuilder {
    builder.with_routing(|routing, _| {
        routing.api(|route| {
            route.get("/admin/v2/__contract/bad", bad);
            route.get("/admin/v2/__contract/unmapped", ok_json);
            route.get("/admin/v2/__contract/empty", ok_json);
            route.get("/admin/v2/__contract/file", ok_garbage_json);
            route.get("/admin/v2/__contract/panic", panics);
            route.get("/admin/v2/__contract/no-content", no_content_with_text);
            route.get("/admin/v2/__contract/cut", cut_off);
            route.get("/admin/v2/__contract/broken-entry", ok_json);
            route.get("/admin/v2/__contract/tagged/{which}", tagged);
            route.get("/admin/v2/__contract/widget/{which}", widget);
            route.get("/admin/v2", ok_json);
        });
        // On the session mount, a page request gets laravel's HTML error page.
        routing.web(|route| {
            route.get("/admin/api/v2/__contract/page-panic", panics);
        });
    })
}

fn contract(bundle: &mut Value) {
    entry(bundle, "GET", "/__contract/bad", json!({ "500": "ErrorEnvelope" }));
    entry(bundle, "GET", "/__contract/empty", json!({ "200": null }));
    entry(bundle, "GET", "/__contract/file", json!({ "200": "*" }));
    entry(bundle, "GET", "/__contract/no-content", json!({ "204": null }));
    entry(bundle, "GET", "/__contract/cut", json!({ "500": "ErrorEnvelope" }));
    entry(bundle, "GET", "/__contract/broken-entry", json!({ "200": 5 }));
    entry(
        bundle,
        "GET",
        "/__contract/tagged/{which}",
        json!({ "200": "TestTagged" }),
    );
    entry(
        bundle,
        "GET",
        "/__contract/widget/{which}",
        json!({ "200": "ItemReply" }),
    );
    let tagged = json!({
        "type": "object",
        "properties": { "data": { "$ref": "#/$defs/TestUnion" } },
        "required": ["data"],
        "unevaluatedProperties": false,
    });
    let union = json!({ "oneOf": [
        {
            "type": "object",
            "properties": { "kind": { "const": "a" }, "x": { "type": "integer" } },
            "required": ["kind", "x"],
            "unevaluatedProperties": false,
        },
        {
            "type": "object",
            "properties": { "kind": { "const": "b" }, "y": { "type": "string" } },
            "required": ["kind", "y"],
            "unevaluatedProperties": false,
        },
    ]});
    bundle["$defs"]["TestTagged"] = tagged;
    bundle["$defs"]["TestUnion"] = union;
}

fn app() -> Application {
    with_test_routes(common::configure_wire_override(common::panel(), contract)).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

#[laravel::test(app = app)]
async fn a_broken_reply_becomes_a_599_that_fails_the_tests_own_status_check(app: Application) {
    let response = app.get(format!("{API}/__contract/bad")).await;
    assert_eq!(response.status().as_u16(), VIOLATION_STATUS);
    assert_eq!(response.header(VIOLATION_HEADER), Some("1"));
    let text = response.text();
    for expected in [
        "GET /api/admin/v2/__contract/bad (bearer mount)",
        "GET /__contract/bad",
        "500 → ErrorEnvelope",
        "at:       /",
        "\"error\"",
        "{\"oops\":1}",
    ] {
        assert!(text.contains(expected), "the diagnostic lacks `{expected}`:\n{text}");
    }
    let asserted = catch_unwind(AssertUnwindSafe(|| {
        response.assert_status(500);
    }));
    let message = asserted.expect_err("the status assertion must fail");
    let message = message
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| message.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default();
    assert!(message.contains("wire contract violation"), "{message}");

    let cleaned = tokio::spawn({
        let app = app.clone();
        async move { common::assert_contract_clean(&app).await }
    })
    .await;
    assert!(cleaned.is_err(), "assert_contract_clean must panic on a violation");
    common::assert_contract_clean(&app).await;
}

#[laravel::test(app = app)]
async fn the_violation_file_records_each_violation(app: Application) {
    // An overridden contract's violations go beside the gate's file, never into it.
    let dir = common::wire::output_dir().join("self-test");
    let before = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
                .collect::<String>()
        })
        .unwrap_or_default();
    app.get(format!("{API}/__contract/bad"))
        .await
        .assert_status(VIOLATION_STATUS);
    let after = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
                .collect::<String>()
        })
        .unwrap_or_default();
    assert!(
        after.len() > before.len() && after.contains("/__contract/bad"),
        "{after}"
    );
}

#[laravel::test(app = app)]
async fn a_status_the_route_doesnt_answer_is_a_violation(app: Application) {
    // `/{*rest}` catches every path, and answers only `404`.
    let response = app.get(format!("{API}/__contract/unmapped")).await;
    response.assert_status(VIOLATION_STATUS);
    let text = response.text();
    assert!(
        text.contains("status 200 not in the contract for ANY /{*rest}"),
        "{text}"
    );
    // A path no entry matches: the mount itself.
    let response = app.get(API).await;
    response.assert_status(VIOLATION_STATUS);
    assert!(
        response.text().contains("route not in the contract"),
        "{}",
        response.text()
    );
}

#[laravel::test(app = app)]
async fn a_bodiless_status_with_a_json_body_is_a_violation(app: Application) {
    let response = app.get(format!("{API}/__contract/empty")).await;
    response.assert_status(VIOLATION_STATUS);
    assert!(
        response.text().contains("this status has no body"),
        "{}",
        response.text()
    );
}

#[laravel::test(app = app)]
async fn files_pages_head_and_bodiless_replies_pass_through(app: Application) {
    let token = admin(&app).await;
    // A route whose reply is any body (`"*"`), even broken JSON.
    app.get(format!("{API}/__contract/file"))
        .await
        .assert_ok()
        .assert_header("content-type", "application/json");
    // A panic for a page: HTML.
    app.get("/admin/api/v2/__contract/page-panic")
        .header("accept", "text/html")
        .await
        .assert_status(500)
        .assert_header_contains("content-type", "text/html");
    // An export.
    app.get(format!("{API}/resources/articles/export?format=csv"))
        .token(&token)
        .await
        .assert_ok()
        .assert_header_contains("content-type", "text/csv");
    // `HEAD`.
    app.request(laravel::http::Method::HEAD, format!("{API}/schema"))
        .token(&token)
        .await
        .assert_ok();
    // `304`.
    let schema = app.get(format!("{API}/schema")).token(&token).await;
    schema.assert_ok();
    let etag = schema.header("etag").expect("the manifest has an ETag").to_owned();
    app.get(format!("{API}/schema"))
        .token(&token)
        .header("if-none-match", etag)
        .await
        .assert_status(304);
    common::assert_contract_clean(&app).await;
}

#[laravel::test(app = app)]
async fn laravels_own_errors_match_laravel_error(app: Application) {
    let token = admin(&app).await;
    // A wrong method reaches the middleware unrendered, so it passes; its rendered body matches.
    let response = app.put(format!("{API}/schema")).token(&token).await;
    response.assert_status(405);
    common::assert_wire(&response.text(), "LaravelError");
    // A panic for a JSON client, with the debug keys.
    let response = app
        .get(format!("{API}/__contract/panic"))
        .header("accept", "application/json")
        .await;
    response.assert_status(500);
    common::assert_wire(&response.text(), "LaravelError");
    common::assert_contract_clean(&app).await;
}

#[laravel::test(app = app)]
async fn a_spoofed_method_is_checked_as_the_method_the_router_sees(app: Application) {
    let token = admin(&app).await;
    let id = common::article(&app, "Original", "draft").await.id;
    // A `POST` to a record's path would be a `405`; spoofed to `PATCH` it updates the record.
    app.post(format!("{API}/resources/articles/records/{id}"))
        .token(&token)
        .header("x-http-method-override", "PATCH")
        .json(json!({ "title": "Spoofed" }))
        .await
        .assert_ok();
    common::assert_contract_clean(&app).await;
}

#[laravel::test(app = app)]
async fn a_union_reports_the_branch_the_value_was_meant_for(app: Application) {
    app.get(format!("{API}/__contract/tagged/fine")).await.assert_ok();
    let response = app.get(format!("{API}/__contract/tagged/extra")).await;
    response.assert_status(VIOLATION_STATUS);
    let text = response.text();
    assert!(
        text.contains("at:       /data (schema #/$defs/TestUnion/oneOf/0/unevaluatedProperties)"),
        "{text}"
    );
    assert!(text.contains("'extra'"), "{text}");
    let response = app.get(format!("{API}/__contract/tagged/wrong")).await;
    response.assert_status(VIOLATION_STATUS);
    let text = response.text();
    assert!(
        text.contains("at:       /data/x (schema #/$defs/TestUnion/oneOf/0/properties/x/type)"),
        "{text}"
    );
}

#[laravel::test(app = app)]
async fn a_widget_cards_extra_key_is_reported_on_the_card_not_its_unions(app: Application) {
    app.get(format!("{API}/__contract/widget/fine")).await.assert_ok();
    let response = app.get(format!("{API}/__contract/widget/extra")).await;
    response.assert_status(VIOLATION_STATUS);
    let text = response.text();
    assert!(text.contains("at:       /data/data ("), "{text}");
    assert!(text.contains("unevaluatedProperties"), "{text}");
    assert!(text.contains("'extra'"), "{text}");
}

fn report_app() -> Application {
    with_test_routes(common::configure_wire_mode(common::panel(), "report", contract)).create()
}

#[laravel::test(app = report_app)]
async fn report_mode_records_without_rewriting(app: Application) {
    let response = app.get(format!("{API}/__contract/bad")).await;
    response.assert_status(500);
    assert_eq!(response.json(), json!({ "oops": 1 }));
    let dir = common::wire::output_dir().join("self-test-report");
    let lines: String = std::fs::read_dir(&dir)
        .expect("the report directory")
        .flatten()
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
        .collect();
    assert!(lines.contains("/api/admin/v2/__contract/bad"), "{lines}");
    common::assert_contract_clean(&app).await;
}

fn shapes_app() -> Application {
    with_test_routes(common::configure_wire_shapes(common::panel(), contract)).create()
}

/// With shapes on, a reply is still checked, and its shape is recorded with the test that sent
/// it: keys in the reply's order, values as their JSON types.
#[laravel::test(app = shapes_app)]
async fn shapes_mode_records_each_replys_keys_in_order_with_its_test(app: Application) {
    let response = app.get(format!("{API}/__contract/widget/fine")).await;
    response.assert_ok();
    common::assert_contract_clean(&app).await;
    let dir = common::wire::output_dir().join("self-test-shapes");
    // This process's file only: an earlier run (another database's, in `scripts/test-db.sh all`)
    // leaves its own file for the same test.
    let own = format!("-{}.jsonl", std::process::id());
    let lines: Vec<Value> = std::fs::read_dir(&dir)
        .expect("the shapes directory")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(&own))
        .flat_map(|entry| {
            std::fs::read_to_string(entry.path())
                .unwrap_or_default()
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .collect::<Vec<_>>()
        })
        .filter(|line| {
            line["test"]
                .as_str()
                .is_some_and(|test| test.contains("shapes_mode_records_each_replys_keys_in_order_with_its_test"))
        })
        .collect();
    assert_eq!(lines.len(), 1, "one shape for the one reply: {lines:?}");
    assert_eq!(lines[0]["route"], "GET /__contract/widget/{which} [bearer]");
    assert_eq!(lines[0]["status"], 200);
    let shape = lines[0]["shape"].as_str().expect("the shape");
    assert!(
        shape.starts_with(r#"{"data":{"id":"s","kind":"s","title":"s","resource":null,"metric":null,"range":null,"ranges":[],"computed_at":"s","cached":"b","data":{"kind":"s","value":"i","#),
        "{shape}"
    );
}

fn misspelled_app() -> Application {
    with_test_routes(common::configure_wire_mode(common::panel(), "reprot", contract)).create()
}

#[laravel::test(app = misspelled_app)]
async fn an_unknown_mode_fails_every_api_request(app: Application) {
    let response = app.get(format!("{API}/__contract/file")).await;
    response.assert_status(VIOLATION_STATUS);
    assert!(
        response.text().contains("BACKROOM_WIRE_CONTRACT is `reprot`"),
        "{}",
        response.text()
    );
}

#[laravel::test(app = app)]
async fn a_bodiless_status_with_a_text_body_is_a_violation(app: Application) {
    let response = app.get(format!("{API}/__contract/no-content")).await;
    response.assert_status(VIOLATION_STATUS);
    assert!(
        response.text().contains("this status has no body"),
        "{}",
        response.text()
    );
}

#[laravel::test(app = app)]
async fn a_broken_table_entry_is_reported_as_itself(app: Application) {
    let response = app.get(format!("{API}/__contract/broken-entry")).await;
    response.assert_status(VIOLATION_STATUS);
    let text = response.text();
    assert!(text.contains("not a reply value: 5"), "{text}");
    assert!(!text.contains("doesn't compile"), "{text}");
}

#[laravel::test(app = report_app)]
async fn report_mode_keeps_the_status_of_a_reply_whose_body_breaks_off(app: Application) {
    let response = app.get(format!("{API}/__contract/cut")).await;
    response.assert_status(500);
    assert_eq!(response.header("content-type"), Some("application/json"));
}

/// The standard app installs the check, and the check sees its replies.
#[laravel::test(app = common::create)]
async fn the_standard_app_checks_its_replies(app: Application) {
    let log = app.resolve::<common::wire::ContractLog>().await;
    let before = log.checked();
    let token = admin(&app).await;
    app.get(format!("{API}/schema")).token(&token).await.assert_ok();
    assert!(
        log.checked() > before,
        "the wire contract didn't see GET /schema: it isn't checking this app's replies"
    );
}

async fn pong() -> Response {
    Json(json!({ "pong": true })).into_response()
}

fn panelless_app() -> Application {
    // An overridden contract, so the deliberate violation stays out of the gate's file.
    common::wire_override(Application::configure(), |_| {})
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/ping", pong);
            });
        })
        .create()
}

/// Without panels the check can't tell the admin API's replies apart, so it says so instead of
/// letting every reply through.
#[laravel::test(app = panelless_app)]
async fn an_app_without_panels_fails_loudly(app: Application) {
    let response = app.get("/api/ping").await;
    response.assert_status(VIOLATION_STATUS);
    assert!(
        response
            .text()
            .contains("the wire contract can't find the app's panels"),
        "{}",
        response.text()
    );
}

/// The gate reads the directories the harness writes: the violations and the report.
#[test]
fn the_gate_script_reads_the_violations_the_harness_writes() {
    let script = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/wire-contract.sh"))
        .expect("scripts/wire-contract.sh");
    for expected in [
        format!("dir=$root/{}", common::wire::VIOLATIONS_DIR),
        format!("report=$root/{}", common::wire::REPORT_DIR),
    ] {
        assert!(
            script.lines().any(|line| line.trim() == expected),
            "scripts/wire-contract.sh doesn't read `{expected}`"
        );
    }
    assert!(
        script
            .lines()
            .any(|line| line.trim() == "root=${BACKROOM_WIRE_CONTRACT_ROOT:-target/wire-contract}"),
        "scripts/wire-contract.sh doesn't default to target/wire-contract"
    );
    let root = std::env::var("BACKROOM_WIRE_CONTRACT_ROOT").unwrap_or_else(|_| "target/wire-contract".to_owned());
    assert!(common::wire::output_dir().ends_with(root));
}

/// `scripts/wire-contract.sh` counts every violation line, says nothing is wrong only when nothing
/// is, and refuses a run that didn't enforce the contract (`scripts/test-wire-contract.sh`).
#[test]
fn the_gate_script_passes_its_cases() {
    let output = std::process::Command::new("bash")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/test-wire-contract.sh"
        ))
        .output()
        .expect("bash runs");
    assert!(
        output.status.success(),
        "scripts/test-wire-contract.sh failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
