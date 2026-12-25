//! The file shapes: MCP's whole `tools/call` results for a file read (inline image, blob,
//! `too_large`) and `uploads_create` (a receipt, `too_large`), pinned before the tools moved out of
//! the MCP handler. They need a fake disk and a small inline cap, so they live here on the file
//! fixture; the demo pins the other calls (`examples/demo-app/tests/it/mcp_golden.rs`).
//! `UPDATE_GOLDEN=1` rewrites the files.

use backroom::ActorKind;
use base64::Engine as _;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, attach, pdf, png, products, set};

/// The keys whose values a run generates: each distinct value becomes `<key-n>` wherever it appears.
const GENERATED: &[&str] = &["download_url", "trace_id", "upload", "version"];

fn small_inline() -> Application {
    common::configure_with(fx::panel(|u| u.mcp_inline(1024))).create()
}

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

fn collect(value: &Value, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(raw) if GENERATED.contains(&key.as_str()) => {
                        if !out.iter().any(|(seen, _)| seen == raw) {
                            let n = out
                                .iter()
                                .filter(|(_, name)| name.starts_with(&format!("<{key}-")))
                                .count();
                            out.push((raw.to_owned(), format!("<{key}-{n}>")));
                        }
                    }
                    _ => collect(value, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
        _ => {}
    }
}

/// A run-independent copy: generated values named (also inside text blocks), times masked, keys
/// sorted, and a text block that is the structured part as JSON named so.
fn normalize(result: &Value) -> Value {
    let mut generated = Vec::new();
    collect(result, &mut generated);
    let mut text = result.to_string();
    for (raw, name) in &generated {
        text = text.replace(raw.as_str(), name);
    }
    let time = regex::Regex::new(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z").expect("regex");
    let text = time.replace_all(&text, "<time>");
    let mut result: Value = serde_json::from_str(&text).expect("still JSON");
    let structured = result.get("structuredContent").cloned();
    if let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut) {
        for block in blocks {
            let parsed = block["text"]
                .as_str()
                .and_then(|text| serde_json::from_str::<Value>(text).ok());
            if block["type"] == "text" && structured.is_some() && parsed == structured {
                block["text"] = json!("<structuredContent as JSON>");
            }
        }
    }
    sorted(result)
}

fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(key, value)| (key, sorted(value))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn golden(name: &str, now: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    let mut text = serde_json::to_string_pretty(now).expect("JSON");
    text.push('\n');
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("golden directory");
        std::fs::write(&path, text).expect("golden written");
        return;
    }
    let stored = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("the golden file {name}"));
    assert!(
        stored == text,
        "{name} changed (rerun with UPDATE_GOLDEN=1 to accept):\n{text}"
    );
}

fn upload_args(name: &str, bytes: &[u8]) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    json!({ "resource": "products", "field": "image", "file": { "name": name, "mimeType": "image/png", "data": data } })
}

#[laravel::test(app = small_inline)]
async fn mcp_file_results_are_unchanged(app: Application) {
    let disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    attach(&app, &admin, 1, "image", "Mug.png", &png(600)).await;
    attach(&app, &admin, 1, "sheet", "Manual.pdf", &pdf()).await;
    let (writer, bytes) = (disk.clone(), png(2000));
    app.scope(async move || writer.put("legacy/big.png", bytes).await)
        .await
        .expect("written");
    set(&app, 2, "image", "legacy/big.png").await;

    let calls = [
        (
            "file-image",
            call(
                &app,
                &admin_agent,
                "products_file",
                json!({ "id": 1, "field": "image" }),
            )
            .await,
        ),
        (
            "file-blob",
            call(
                &app,
                &admin_agent,
                "products_file",
                json!({ "id": 1, "field": "sheet" }),
            )
            .await,
        ),
        (
            "file-too-large",
            call(
                &app,
                &admin_agent,
                "products_file",
                json!({ "id": 2, "field": "image" }),
            )
            .await,
        ),
        (
            "upload",
            call(&app, &admin_agent, "uploads_create", upload_args("a.png", &png(500))).await,
        ),
        (
            "upload-too-large",
            call(&app, &admin_agent, "uploads_create", upload_args("b.png", &png(1025))).await,
        ),
    ];
    for (name, result) in &calls {
        golden(&format!("m23-mcp-call-{name}.json"), &normalize(result));
    }

    // In-process: the same bytes MCP carries as base64, and the same error flag.
    let mcp_bytes = |result: &Value| -> Option<Vec<u8>> {
        let block = result["content"]
            .as_array()?
            .iter()
            .find(|block| block["type"] != "text")?;
        let data = block["data"].as_str().or_else(|| block["resource"]["blob"].as_str())?;
        base64::engine::general_purpose::STANDARD.decode(data).ok()
    };
    for (name, id, field) in [
        ("file-image", 1, "image"),
        ("file-blob", 1, "sheet"),
        ("file-too-large", 2, "image"),
    ] {
        let output = app
            .scope(async || {
                let acting = backroom::panel().await?.acting_as(admin_actor());
                Box::pin(
                    acting
                        .tools()
                        .call("products_file", json!({ "id": id, "field": field })),
                )
                .await
            })
            .await
            .expect("in-process call");
        let mcp = &calls.iter().find(|(call, _)| *call == name).expect("pinned").1;
        assert_eq!(output.is_error, mcp["isError"] == true, "{name}");
        let bytes = output.content.iter().find_map(|content| match content {
            backroom::tools::ToolContent::Image { bytes, .. } | backroom::tools::ToolContent::File { bytes, .. } => {
                Some(bytes.clone())
            }
            _ => None,
        });
        assert_eq!(bytes, mcp_bytes(mcp), "{name}");
    }
}

fn admin_actor() -> backroom::Actor {
    backroom::Actor::human("user:1").roles(["admin"])
}
