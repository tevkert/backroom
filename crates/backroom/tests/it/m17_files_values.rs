//! File read values, and no key on any output. A managed object reads as
//! the ledger's `{ name, type, size, version }`; an application-written key outside the namespace
//! as `<field label>.<ext>`; a namespace key without a full binding, or a non-canonical key, as the
//! placeholder. A sentinel key never reaches a reply, an export, a duplicate draft or MCP.

use backroom::ActorKind;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, attach, png, products, set};

/// The application-written key every output is checked for.
const SENTINEL: &str = "legacy/SENTINEL-7f3a/secret-contract.pdf";

fn version(disk: &str, key: &str) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(format!("{disk}\n{key}").as_bytes()))[..16].to_owned()
}

/// Asserts `text` holds neither the sentinel nor any managed key (`managed`).
fn no_key(what: &str, text: &str, managed: &str) {
    assert!(!text.contains("SENTINEL"), "{what} leaks the sentinel: {text}");
    assert!(!text.contains(managed), "{what} leaks a managed key: {text}");
    assert!(!text.contains("backroom/products"), "{what} leaks the prefix: {text}");
}

#[laravel::test(app = fx::app)]
async fn file_columns_read_as_values_never_as_keys(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let image = png(300);
    let key = attach(&app, &admin, 1, "image", "Red mug.png", &image).await;
    set(&app, 1, "manual", SENTINEL).await;
    // Product 2: a namespace key without a binding, and a non-canonical key.
    set(&app, 2, "image", &key).await;
    set(&app, 2, "manual", "legacy/../x.pdf").await;

    let record = app
        .get(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .await;
    record.assert_ok();
    let data = &record.json()["data"];
    assert_eq!(
        data["image"],
        json!({ "name": "Red mug.png", "type": "image/png", "size": 300, "version": version("local", &key) })
    );
    assert_eq!(
        data["manual"],
        json!({ "name": "Manual.pdf", "type": "application/octet-stream", "size": null, "version": version("local", SENTINEL) })
    );
    assert_eq!(data["sheet"], Value::Null, "an empty column is null");
    no_key("get", &record.text(), &key);

    let other = app
        .get(format!("{API}/resources/products/records/2"))
        .token(&admin)
        .await
        .json();
    assert_eq!(
        other["data"]["image"],
        json!({ "name": "Image", "type": "application/octet-stream", "size": null, "version": version("local", &key) }),
        "a namespace key bound to another record is the placeholder"
    );
    assert_eq!(
        other["data"]["manual"]["name"], "Manual",
        "a non-canonical key is the placeholder"
    );

    let list = app.get(format!("{API}/resources/products?sort=id")).token(&admin).await;
    list.assert_ok();
    assert_eq!(list.json()["data"][0]["image"]["name"], "Red mug.png");
    no_key("list", &list.text(), &key);

    // A write reply.
    let written = app
        .patch(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .json(json!({ "name": "Blue mug" }))
        .await;
    written.assert_ok();
    assert_eq!(written.json()["data"]["image"]["name"], "Red mug.png");
    no_key("a write reply", &written.text(), &key);

    // A raw key sent back is refused without being echoed.
    let refused = app
        .patch(format!("{API}/resources/products/records/1"))
        .token(&admin)
        .json(json!({ "image": key }))
        .await;
    refused.assert_status(422);
    no_key("a 422", &refused.text(), &key);

    // Export: CSV writes the name, JSONL the read value.
    let csv = app
        .get(format!(
            "{API}/resources/products/export?fields=name,image,manual&sort=id"
        ))
        .token(&admin)
        .await;
    csv.assert_ok();
    assert!(csv.text().contains("Red mug.png"), "{}", csv.text());
    assert!(csv.text().contains("Manual.pdf"), "{}", csv.text());
    no_key("CSV", &csv.text(), &key);
    let jsonl = app
        .get(format!(
            "{API}/resources/products/export?fields=name,image,manual&sort=id&format=jsonl"
        ))
        .token(&admin)
        .await;
    jsonl.assert_ok();
    let first: Value = serde_json::from_str(jsonl.text().lines().next().unwrap_or_default()).expect("a line");
    assert_eq!(first["image"]["type"], "image/png", "{first}");
    no_key("JSONL", &jsonl.text(), &key);

    // Duplicate drafts leave file fields out.
    let draft = app
        .get(format!("{API}/resources/products/records/1/duplicate"))
        .token(&admin)
        .await;
    draft.assert_ok();
    for field in ["image", "manual", "sheet"] {
        assert!(draft.json()["data"].get(field).is_none(), "{field} in {}", draft.text());
    }
    no_key("a duplicate draft", &draft.text(), &key);

    // MCP reads.
    let got = common::mcp_call(&app, &admin_agent, "products_get", json!({ "id": 1 })).await;
    assert_eq!(got["data"]["image"]["name"], "Red mug.png", "{got}");
    no_key("MCP get", &got.to_string(), &key);
    let listed = common::mcp_call(&app, &admin_agent, "products_list", json!({})).await;
    no_key("MCP list", &listed.to_string(), &key);
}

#[laravel::test(app = fx::app)]
async fn an_unmanaged_name_never_quotes_the_key(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    for (key, name) in [
        ("legacy/scans/0042.PNG", "Image"),
        ("legacy/scans/noext", "Image"),
        ("legacy/scans/x.webp", "Image.webp"),
        ("single-segment.png", "Image.png"),
    ] {
        set(&app, 1, "image", key).await;
        let data = app
            .get(format!("{API}/resources/products/records/1"))
            .token(&admin)
            .await
            .json();
        assert_eq!(data["data"]["image"]["name"], name, "{key}");
        assert_eq!(data["data"]["image"]["size"], Value::Null, "{key}");
    }
}

/// `backroom:inspect` shows each file field's accepted types, maximum size, disk and
/// destination fingerprint, `public` and `keep_files`, and whether the actor may upload to it.
#[laravel::test(app = fx::app)]
async fn inspect_shows_each_file_field_and_whether_the_actor_may_upload(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let _disk = fx::fake_local(&app).await;
    let destination = fx::local_destination(&app).await;
    let report = app
        .command("backroom:inspect products --kind human --role admin --json")
        .await;
    report.assert_successful();
    let json: Value = serde_json::from_str(report.output()).expect("json");
    let line = |json: &Value, field: &str| {
        json["files"]
            .as_array()
            .and_then(|lines| lines.iter().find(|line| line["field"] == field).cloned())
            .unwrap_or(Value::Null)
    };
    let image = line(&json, "image");
    assert_eq!(
        image["accept"],
        json!(["image/png", "image/jpeg", "image/gif", "image/webp"]),
        "{json}"
    );
    assert_eq!(image["max_size"], 25 * 1024 * 1024);
    assert_eq!(image["disk"], "local");
    assert_eq!(image["destination"], destination.as_str());
    assert_eq!(image["public"], false);
    assert_eq!(image["keep_files"], false);
    assert_eq!(image["upload"], true);
    assert_eq!(line(&json, "manual")["extensions"], json!(["pdf", "csv"]));
    assert_eq!(line(&json, "sheet")["max_size"], 4 * 1024);

    // `ops` reads but never writes: no upload, and `sheet` (read by admins only) isn't listed.
    let ops = app
        .command("backroom:inspect products --kind human --role ops --json")
        .await;
    let ops: Value = serde_json::from_str(ops.output()).expect("json");
    assert_eq!(line(&ops, "image")["upload"], false, "{ops}");
    assert_eq!(line(&ops, "sheet"), Value::Null, "{ops}");

    // The table names the section and the fingerprint.
    let text = app.command("backroom:inspect products --kind human --role admin").await;
    text.assert_successful();
    assert!(text.output().contains("\nFiles"), "{}", text.output());
    assert!(text.output().contains(&destination), "{}", text.output());
}
