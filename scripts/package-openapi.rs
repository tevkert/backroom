//! Run from a standalone SQLite application linked only to the extracted packages.
use laravel::testing::prelude::*;
use serde_json::Value;

fn references(doc: &Value, node: &Value) {
    match node {
        Value::Array(values) => values.iter().for_each(|v| references(doc, v)),
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref") {
                let pointer = reference.as_str().unwrap().strip_prefix('#').unwrap();
                assert!(doc.pointer(pointer).is_some(), "{pointer}");
            }
            map.values().for_each(|v| references(doc, v));
        }
        _ => {}
    }
}

#[laravel::test]
async fn installed_openapi() {
    let app = fixture::configure_headless()
        .for_testing(std::env::current_dir().unwrap())
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_KEY", "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="),
            ("DATABASE_URL", "sqlite::memory:"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
        ])
        .create();
    app.command("migrate").await.assert_successful();
    let result = app
        .command("backroom:openapi --surface api --kind agent --role ops")
        .await;
    result.assert_successful();
    let doc: Value = serde_json::from_str(result.output()).unwrap();
    assert_eq!(doc["openapi"], "3.1.0");
    assert!(doc["paths"]["/resources/shipments"]["get"].is_object());
    assert!(doc["components"]["schemas"]["ListReply"].is_object());
    references(&doc, &doc);
}
