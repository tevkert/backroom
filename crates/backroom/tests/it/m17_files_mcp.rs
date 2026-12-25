//! MCP uploads and reads. `uploads_create` takes base64 up to
//! `mcp_inline` and refuses one decoded byte more with `too_large`; a request above the default
//! body limits passes through the real MCP mount; `{slug}_file` answers with `image` content or a
//! `blob` up to the cap and `too_large` above it, decided from metadata.

use std::sync::Arc;

use backroom::ActorKind;
use backroom::testing::{FilePoint, RaceWork, at_file_point, upload_probe};
use base64::Engine as _;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, attach, pdf, png, products, set};

fn work(
    f: impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync + 'static,
) -> RaceWork {
    Arc::new(f)
}

/// MCP carries at most 1 KiB inline.
fn small_inline() -> Application {
    common::configure_with(fx::panel(|u| u.mcp_inline(1024))).create()
}

/// MCP carries 4 MiB inline (above laravel's and rmcp's default body limits once encoded).
fn large_inline() -> Application {
    common::configure_with(fx::panel(|u| u.mcp_inline(4 * 1024 * 1024))).create()
}

/// The raw `tools/call` result.
async fn call(app: &Application, token: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

fn names(tools: &[Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn upload_args(field: &str, name: &str, bytes: &[u8]) -> Value {
    json!({ "resource": "products", "field": field, "file": { "name": name, "mimeType": "image/png", "data": b64(bytes) } })
}

// --- uploads_create ---------------------------------------------------------------------------------

#[laravel::test(app = fx::app)]
async fn uploads_create_is_listed_only_to_uploaders(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let ops = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let reader = common::token_with(&app, "user:2", ActorKind::Human, &["admin"], true).await;
    let reader_agent = common::agent_of(&app, &reader).await;
    assert!(names(&common::mcp_tools(&app, &admin_agent).await).contains(&"uploads_create".to_owned()));
    assert!(!names(&common::mcp_tools(&app, &ops).await).contains(&"uploads_create".to_owned()));
    assert!(!names(&common::mcp_tools(&app, &reader_agent).await).contains(&"uploads_create".to_owned()));
}

#[laravel::test(app = fx::app)]
async fn uploads_create_ingests_base64_and_answers_the_receipt(app: Application) {
    let disk = fx::fake_local(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let result = call(
        &app,
        &admin_agent,
        "uploads_create",
        upload_args("image", "Mug.png", &png(500)),
    )
    .await;
    assert_eq!(result["isError"], false, "{result}");
    let receipt = &result["structuredContent"];
    assert!(
        receipt["upload"]
            .as_str()
            .is_some_and(|token| token.starts_with("upl_")),
        "{receipt}"
    );
    assert_eq!(receipt["name"], "Mug.png");
    assert_eq!(receipt["type"], "image/png");
    assert_eq!(receipt["size"], 500);
    let rows = fx::ledger(&app).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "ready");
    disk.assert_exists(&rows[0].3).await;

    // The tool authorizes as the route does: a field outside the resource is `422`.
    let refused = call(
        &app,
        &admin_agent,
        "uploads_create",
        upload_args("nope", "a.png", &png(10)),
    )
    .await;
    assert_eq!(refused["isError"], true);
    assert_eq!(
        refused["structuredContent"]["error"]["code"], "validation_failed",
        "{refused}"
    );
    // Malformed base64 is `422` on `file`.
    let bad = call(
        &app,
        &admin_agent,
        "uploads_create",
        json!({ "resource": "products", "field": "image", "file": { "name": "a.png", "data": "***" } }),
    )
    .await;
    assert_eq!(bad["isError"], true, "{bad}");
    assert!(bad["structuredContent"]["error"]["fields"]["file"].is_array(), "{bad}");
}

#[laravel::test(app = small_inline)]
async fn one_decoded_byte_over_the_cap_is_too_large(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let at_cap = call(
        &app,
        &admin_agent,
        "uploads_create",
        upload_args("image", "a.png", &png(1024)),
    )
    .await;
    assert_eq!(at_cap["isError"], false, "{at_cap}");

    let (over, probe) = upload_probe(
        0,
        None,
        call(
            &app,
            &admin_agent,
            "uploads_create",
            upload_args("image", "b.png", &png(1025)),
        ),
    )
    .await;
    assert_eq!(over["isError"], true, "{over}");
    let error = &over["structuredContent"]["error"];
    assert_eq!(error["code"], "too_large");
    assert_eq!(error["size"], 1025);
    assert_eq!(error["limit"], 1024);
    assert_eq!(error["exact"], true);
    assert_eq!(error["route"], "/api/admin/v2/uploads");
    assert_eq!(
        error["message"],
        "The file is 1025 bytes; MCP carries at most 1024 inline. Use the HTTP route with the same token."
    );
    assert!(error["trace_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(probe.temp_files(), 0, "nothing decoded");
    assert_eq!(fx::ledger(&app).await.len(), 1);
}

#[laravel::test(app = large_inline)]
async fn a_request_above_the_default_body_limits_passes_the_real_mount(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    // 4 MiB decoded is about 5.6 MB encoded: above laravel's 2 MiB and rmcp's 4 MiB defaults.
    let result = call(
        &app,
        &admin_agent,
        "uploads_create",
        upload_args("image", "big.png", &png(4 * 1024 * 1024)),
    )
    .await;
    assert_eq!(result["isError"], false, "{}", result["structuredContent"]);
    assert_eq!(result["structuredContent"]["size"], 4 * 1024 * 1024);
}

// --- {slug}_file ------------------------------------------------------------------------------------

#[laravel::test(app = small_inline)]
async fn products_file_answers_image_content_or_a_blob_up_to_the_cap(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let image = png(600);
    let key = attach(&app, &admin, 1, "image", "Mug.png", &image).await;
    let manual = pdf();
    attach(&app, &admin, 1, "sheet", "Manual.pdf", &manual).await;

    let result = call(
        &app,
        &admin_agent,
        "products_file",
        json!({ "id": 1, "field": "image" }),
    )
    .await;
    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(result["structuredContent"]["name"], "Mug.png");
    assert_eq!(result["structuredContent"]["type"], "image/png");
    let block = result["content"]
        .as_array()
        .and_then(|blocks| blocks.iter().find(|block| block["type"] == "image").cloned())
        .unwrap_or(Value::Null);
    assert_eq!(block["mimeType"], "image/png", "{result}");
    assert_eq!(block["data"], b64(&image));
    assert!(!result.to_string().contains(&key), "no key in {result}");

    let result = call(
        &app,
        &admin_agent,
        "products_file",
        json!({ "id": 1, "field": "sheet" }),
    )
    .await;
    let block = result["content"]
        .as_array()
        .and_then(|blocks| blocks.iter().find(|block| block["type"] == "resource").cloned())
        .unwrap_or(Value::Null);
    assert_eq!(
        block["resource"]["uri"], "backroom://files/products/1/sheet",
        "{result}"
    );
    assert_eq!(block["resource"]["blob"], b64(&manual));
    assert_eq!(block["resource"]["mimeType"], "application/octet-stream");

    // Above the cap: `too_large` from the metadata, with the object's real size.
    let big = png(2000);
    let (writer, bytes) = (disk.clone(), big.clone());
    app.scope(async move || writer.put("legacy/big.png", bytes).await)
        .await
        .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;
    let result = call(
        &app,
        &admin_agent,
        "products_file",
        json!({ "id": 2, "field": "image" }),
    )
    .await;
    assert_eq!(result["isError"], true);
    let error = &result["structuredContent"]["error"];
    assert_eq!(error["code"], "too_large", "{result}");
    assert_eq!(error["size"], 2000);
    assert_eq!(error["limit"], 1024);
    assert_eq!(error["exact"], true);
    assert_eq!(error["route"], "/api/admin/v2/resources/products/records/2/files/image");
}

#[laravel::test(app = small_inline)]
async fn an_object_that_grows_after_its_metadata_is_too_large_inexactly(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let (writer, small) = (disk.clone(), png(100));
    app.scope(async move || writer.put("legacy/grows.png", small).await)
        .await
        .expect("written");
    set(&app, 1, "image", "legacy/grows.png").await;
    let (app2, disk2) = (app.clone(), disk.clone());
    let grow = work(move || {
        let (app, disk) = (app2.clone(), disk2.clone());
        Box::pin(async move {
            app.scope(async move || disk.put("legacy/grows.png", png(3000)).await)
                .await
                .expect("grown");
        })
    });
    let result = at_file_point(
        FilePoint::AfterLocate,
        grow,
        call(
            &app,
            &admin_agent,
            "products_file",
            json!({ "id": 1, "field": "image" }),
        ),
    )
    .await;
    let error = &result["structuredContent"]["error"];
    assert_eq!(error["code"], "too_large", "{result}");
    assert_eq!(error["exact"], false);
    assert!(error["size"].as_u64().is_some_and(|size| size > 1024), "{error}");
}

#[laravel::test(app = fx::app)]
async fn products_file_is_listed_by_readability_and_refuses_as_the_route(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let ops = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let nobody = common::token(&app, "user:9", ActorKind::Human, &["outsider"]).await;
    let nobody_agent = common::agent_of(&app, &nobody).await;
    assert!(names(&common::mcp_tools(&app, &ops).await).contains(&"products_file".to_owned()));
    assert!(!names(&common::mcp_tools(&app, &nobody_agent).await).contains(&"products_file".to_owned()));

    attach(&app, &admin, 2, "image", "a.png", &png(64)).await;
    for (token, args) in [
        (&ops, json!({ "id": 2, "field": "image" })),
        (&admin_agent, json!({ "id": 1, "field": "image" })),
        (&admin_agent, json!({ "id": 1, "field": "nope" })),
        (&ops, json!({ "id": 1, "field": "manual" })),
    ] {
        let result = call(&app, token, "products_file", args.clone()).await;
        assert_eq!(result["isError"], true, "{args}: {result}");
        assert_eq!(
            result["structuredContent"]["error"]["code"], "not_found",
            "{args}: {result}"
        );
    }
}
