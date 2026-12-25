//! The stored sinks: audit diffs and approval snapshots project file
//! values to `{ name, type, size }` at reply time, rows written before file fields (a raw key) included,
//! which read as the label placeholder.

use backroom::ActorKind;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m17_files_fixtures::{self as fx, API, products};

const KEY: &str = "backroom/products/LEGACY-sentinel-key.png";

/// Inserts a fixture row through the builder, so every database gets typed binds (a JSON value, a
/// timestamp) and quoted column names (`before` and `after` are reserved on MySQL).
async fn insert(app: &Application, table: &'static str, values: laravel::db::Values) {
    app.scope(async move || laravel::db::table(table).insert(values).await)
        .await
        .expect("insert");
}

fn at(text: &str) -> laravel::time::Timestamp {
    text.parse().expect("timestamp")
}

fn audit_row(id: &str, record: &str, subject: &str, title: &str) -> laravel::db::Values {
    laravel::db::Values::new()
        .set("id", id.to_owned())
        .set("trace_id", "t".to_owned())
        .set("surface", "api".to_owned())
        .set("actor_id", "user:1".to_owned())
        .set("actor_kind", "human".to_owned())
        .set("event", "update".to_owned())
        .set("resource_slug", "products".to_owned())
        .set("record_id", record.to_owned())
        .set("subject_id", subject.to_owned())
        .set("subject_title", title.to_owned())
        .set("outcome", "ok".to_owned())
        .set("created_at", at("2026-12-01T00:00:00Z"))
}

fn approval_row(
    id: &str,
    key: &str,
    action: &str,
    status: &str,
    requester: &str,
    kind: &str,
    roles: Value,
) -> laravel::db::Values {
    laravel::db::Values::new()
        .set("id", id.to_owned())
        .set("idempotency_key", key.to_owned())
        .set("request_hash", "h".to_owned())
        .set("resource_slug", "products".to_owned())
        .set("action_name", action.to_owned())
        .set("side_effect", "mutating".to_owned())
        .set("target_ids", json!(["1"]))
        .set("target_etag", "e".to_owned())
        .set("input", json!({}))
        .set("approver_roles", json!(["admin"]))
        .set("status", status.to_owned())
        .set("requested_by_id", requester.to_owned())
        .set("requested_by_kind", kind.to_owned())
        .set("requested_roles", roles)
        .set("expires_at", at("2999-01-01T00:00:00Z"))
        .set("created_at", at("2026-12-01T00:00:00Z"))
}

fn placeholder(label: &str) -> Value {
    json!({ "name": label, "type": "application/octet-stream", "size": null })
}

#[laravel::test(app = fx::app)]
async fn audit_rows_project_file_values(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    // A legacy row (a raw key), and a row with a stored projection carrying an extra member.
    let legacy = json!({ "name": "Mug", "image": KEY, "manual": null }).to_string();
    let stored = json!({ "image": { "name": "a.png", "type": "image/png", "size": 3, "key": KEY } }).to_string();
    // A legacy title that was the file column's key; a title the
    // snapshot proves came from the title column; a sparse snapshot (a file field, no title
    // column); a key longer than the 255 characters a title keeps; and an approval-style row whose
    // `record_id` isn't the record. Only the proven title survives.
    let long_key = format!("backroom/products/LEGACY-sentinel-{}.png", "x".repeat(300));
    let long = json!({ "name": "Mug", "image": long_key }).to_string();
    let proven =
        json!({ "name": "Mug", "image": { "name": "a.png", "type": "image/png", "size": 3, "key": KEY } }).to_string();
    let sparse = json!({ "image": { "name": "a.png", "type": "image/png", "size": 3, "key": KEY } }).to_string();
    let long_title: String = long_key.chars().take(255).collect();
    for (id, record, before, after, title) in [
        ("a1", "1", legacy.clone(), legacy, KEY.to_owned()),
        ("a2", "1", "{}".to_owned(), stored, "Mug".to_owned()),
        ("a4", "1", "{}".to_owned(), proven, "Mug".to_owned()),
        ("a5", "1", "{}".to_owned(), sparse, "LEGACY-sentinel-sparse".to_owned()),
        ("a6", "1", long.clone(), long, long_title),
        (
            "a7",
            "approval-9",
            "{}".to_owned(),
            "{}".to_owned(),
            "LEGACY-sentinel-approval".to_owned(),
        ),
    ] {
        let before: Value = serde_json::from_str(&before).expect("json");
        let after: Value = serde_json::from_str(&after).expect("json");
        insert(
            &app,
            "backroom_audit_logs",
            audit_row(id, record, "1", &title)
                .set("before", before)
                .set("after", after),
        )
        .await;
    }
    insert(
        &app,
        "backroom_audit_logs",
        audit_row("a3", "2", "2", "LEGACY-sentinel-title"),
    )
    .await;
    let audit = app.get(format!("{API}/audit?resource=products")).token(&admin).await;
    audit.assert_ok();
    assert!(!audit.text().contains("LEGACY-sentinel"), "{}", audit.text());
    let rows = audit.json()["data"].as_array().cloned().unwrap_or_default();
    let row = |id: &str| rows.iter().find(|row| row["id"] == id).cloned().unwrap_or(Value::Null);
    assert_eq!(row("a1")["after"]["image"], placeholder("Image"), "{}", row("a1"));
    assert_eq!(row("a1")["before"]["image"], placeholder("Image"));
    assert_eq!(row("a1")["after"]["manual"], Value::Null);
    assert_eq!(row("a1")["after"]["name"], "Mug");
    assert_eq!(
        row("a2")["after"]["image"],
        json!({ "name": "a.png", "type": "image/png", "size": 3 })
    );
    assert_eq!(
        row("a1")["subject_title"],
        "Product 1",
        "a key as the title: {}",
        row("a1")
    );
    assert_eq!(row("a3")["subject_title"], "Product 2", "no provenance: {}", row("a3"));
    assert_eq!(
        row("a2")["subject_title"],
        "Product 1",
        "a file projection alone doesn't prove where the title came from: {}",
        row("a2")
    );
    assert_eq!(
        row("a4")["subject_title"],
        "Mug",
        "the title column proves it: {}",
        row("a4")
    );
    assert_eq!(
        row("a5")["subject_title"],
        "Product 1",
        "a sparse snapshot: {}",
        row("a5")
    );
    assert_eq!(
        row("a6")["subject_title"],
        "Product 1",
        "a truncated key: {}",
        row("a6")
    );
    assert_eq!(
        row("a7")["subject_title"],
        "Product 1",
        "the subject, not the approval id: {}",
        row("a7")
    );

    let mcp = common::mcp_call(&app, &admin_agent, "audit_list", json!({ "resource": "products" })).await;
    assert!(!mcp.to_string().contains("LEGACY-sentinel"), "{mcp}");
}

#[laravel::test(app = fx::app)]
async fn approval_snapshots_project_file_values(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let preview = json!({
        "targets": [{ "id": 1, "name": "Mug", "image": KEY }],
        "input": {},
        "changes": [{ "id": "1", "fields": { "image": { "before": KEY, "after": null } } }],
        "changes_columns": ["image"],
    })
    .to_string();
    let preview: Value = serde_json::from_str(&preview).expect("json");
    insert(
        &app,
        "backroom_approvals",
        approval_row("ap1", "k", "publish", "pending", "agent:x", "agent", json!([])).set("diff_preview", preview),
    )
    .await;
    let shown = app.get(format!("{API}/approvals/ap1")).token(&admin).await;
    shown.assert_ok();
    assert!(!shown.text().contains("LEGACY-sentinel"), "{}", shown.text());
    let body = shown.json();
    let preview = &body["data"]["diff_preview"];
    assert_eq!(preview["targets"][0]["image"], placeholder("Image"), "{body}");
    assert_eq!(
        preview["changes"][0]["fields"]["image"]["before"],
        placeholder("Image"),
        "{body}"
    );

    let listed = app.get(format!("{API}/approvals")).token(&admin).await;
    listed.assert_ok();
    assert!(!listed.text().contains("LEGACY-sentinel"), "{}", listed.text());
    let mcp = common::mcp_call(&app, &admin_agent, "approvals_get", json!({ "id": "ap1" })).await;
    assert!(!mcp.to_string().contains("LEGACY-sentinel"), "{mcp}");
}

/// An executed approval's stored `result` (the action's data, a row or rows of the
/// resource) projects its file members too, for the requester who sees it.
#[laravel::test(app = fx::app)]
async fn an_executed_approvals_result_projects_file_values(app: Application) {
    let _disk = fx::fake_local(&app).await;
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let results = [
        (
            "ap2",
            json!({ "result": { "id": 1, "name": "Mug", "image": KEY }, "message": "Done." }),
        ),
        (
            "ap3",
            json!({ "result": [{ "id": 1, "image": KEY }, { "id": 2, "image": null }], "message": "Done." }),
        ),
    ];
    for (id, result) in &results {
        insert(
            &app,
            "backroom_approvals",
            approval_row(
                id,
                &format!("k-{id}"),
                "@restore",
                "executed",
                "user:1",
                "human",
                json!(["admin"]),
            )
            .set("result", result.clone()),
        )
        .await;
    }
    let one = app.get(format!("{API}/approvals/ap2")).token(&admin).await;
    one.assert_ok();
    assert!(!one.text().contains("LEGACY-sentinel"), "{}", one.text());
    assert_eq!(
        one.json()["data"]["result"]["result"]["image"],
        placeholder("Image"),
        "{}",
        one.text()
    );
    assert_eq!(one.json()["data"]["result"]["result"]["name"], "Mug");
    let rows = app.get(format!("{API}/approvals/ap3")).token(&admin).await;
    rows.assert_ok();
    assert!(!rows.text().contains("LEGACY-sentinel"), "{}", rows.text());
    assert_eq!(rows.json()["data"]["result"]["result"][1]["image"], Value::Null);
}

// --- A run's stored `data` --------------------------------------------------------------------------

/// The products again, in a panel of their own, with a queued action whose data is a row.
pub mod queued {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m17_products")]
    #[derive(Admin)]
    pub struct Product {
        pub id: i64,
        pub name: String,
        pub image: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for Product {
        fn fields(f: &mut Fields<Self>) {
            f.field(Product::id);
            f.field(Product::name);
            f.field(Product::image).image().directory("products");
        }

        fn actions() -> Actions<Self> {
            actions![report_later]
        }
    }

    /// In the background: answers the row, raw key and all.
    #[backroom::action(read_only, roles("admin"), queued)]
    async fn report_later(products: Targets<Product>) -> backroom::Result<ActionResponse> {
        let _ = products;
        Ok(ActionResponse::message("Reported.")
            .with_data(serde_json::json!({ "id": 1, "name": "Mug", "image": super::KEY })))
    }

    pub fn app() -> laravel::testing::prelude::Application {
        crate::common::configure_with(crate::common::panel().discover(module_path!())).create()
    }
}

#[laravel::test(app = queued::app)]
async fn a_runs_stored_data_projects_file_values(app: Application) {
    products(&app).await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let reply = app
        .post(format!("{API}/resources/products/actions/report_later"))
        .token(&admin_agent)
        .json(json!({ "target_ids": ["1"], "input": {} }))
        .await;
    reply.assert_status(202);
    let run_id = reply.json()["run_id"].as_str().unwrap_or_default().to_owned();
    let got = common::mcp_call(&app, &admin_agent, "runs_get", json!({ "id": run_id })).await;
    assert_eq!(got["data"]["status"], "succeeded", "{got}");
    assert!(!got.to_string().contains("LEGACY-sentinel"), "{got}");
    assert_eq!(got["data"]["result"]["data"]["image"], placeholder("Image"), "{got}");
    assert_eq!(got["data"]["result"]["data"]["name"], "Mug");
    let http = app.get(format!("{API}/runs/{run_id}")).token(&admin).await;
    assert!(!http.text().contains("LEGACY-sentinel"), "{}", http.text());
}
