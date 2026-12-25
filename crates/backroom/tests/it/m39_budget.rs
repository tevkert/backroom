//! What a report stores: its size budget, and a result no file projection touches.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{self, act_on, admin, checked_on, commit_on, fake_local, id, upload_to};

/// A record of 32 text cells, and a file field named like the report's own `file`.
#[model(table = "m39_wide")]
#[derive(Admin)]
pub struct Wide {
    pub id: i64,
    pub code: String,
    pub file: Option<String>,
    pub c01: Option<String>,
    pub c02: Option<String>,
    pub c03: Option<String>,
    pub c04: Option<String>,
    pub c05: Option<String>,
    pub c06: Option<String>,
    pub c07: Option<String>,
    pub c08: Option<String>,
    pub c09: Option<String>,
    pub c10: Option<String>,
    pub c11: Option<String>,
    pub c12: Option<String>,
    pub c13: Option<String>,
    pub c14: Option<String>,
    pub c15: Option<String>,
    pub c16: Option<String>,
    pub c17: Option<String>,
    pub c18: Option<String>,
    pub c19: Option<String>,
    pub c20: Option<String>,
    pub c21: Option<String>,
    pub c22: Option<String>,
    pub c23: Option<String>,
    pub c24: Option<String>,
    pub c25: Option<String>,
    pub c26: Option<String>,
    pub c27: Option<String>,
    pub c28: Option<String>,
    pub c29: Option<String>,
    pub c30: Option<String>,
    pub c31: Option<String>,
    pub c32: Option<String>,
}

#[backroom::resource]
impl ModelResource for Wide {
    fn options(o: &mut Options<Self>) {
        o.slug("wide");
        o.import(|i| {
            i.modes(ImportModes::UPSERT).match_on(Wide::code).roles(["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Wide::code).filterable(true).rules(rules![unique]);
        f.field(Wide::file).file(Accept::PDF);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

/// `rows` JSONL lines, each setting `code` and every text cell to a long value tagged `tag`.
fn wide_file(rows: usize, tag: &str) -> String {
    let mut file = String::new();
    for row in 1..=rows {
        let mut line = serde_json::Map::new();
        line.insert("code".to_owned(), json!(format!("W-{row:02}")));
        for cell in 1..=32 {
            line.insert(format!("c{cell:02}"), json!(format!("{tag}{}", "x".repeat(300))));
        }
        file.push_str(&Value::Object(line).to_string());
        file.push('\n');
    }
    file
}

/// The stored result of run `id`, as its bytes.
async fn stored_result(app: &Application, id: &str) -> String {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(laravel::db::col("id").eq(id))
            .value::<String>("result_json")
            .await
    })
    .await
    .expect("the run")
    .expect("a result")
}

#[laravel::test(app = app)]
async fn a_report_stays_inside_its_budget(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let created = checked_on(
        &app,
        &admin,
        "wide",
        "wide.jsonl",
        wide_file(20, "a").as_bytes(),
        json!({}),
    )
    .await;
    let committed = commit_on(&app, &admin, "wide", id(&created)).await;
    assert_eq!(committed["result"]["data"]["created"], 20, "{committed}");
    let check = checked_on(
        &app,
        &admin,
        "wide",
        "wide.jsonl",
        wide_file(20, "b").as_bytes(),
        json!({}),
    )
    .await;
    assert_eq!(check["status"], "succeeded", "{check}");
    let report = &check["result"]["data"];
    assert_eq!(report["would_update"], 20, "{report}");
    assert_eq!(report["samples_truncated"], true, "{report}");
    common::assert_wire_value("ImportReport", report);
    let stored = stored_result(&app, id(&check)).await;
    assert!(stored.len() <= 56 * 1024, "{} bytes", stored.len());
}

#[laravel::test(app = app)]
async fn a_columns_map_has_a_size_cap(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let upload = upload_to(&app, &admin, "wide", "wide.jsonl", wide_file(1, "a").as_bytes()).await;
    let columns: serde_json::Map<String, Value> = (0..256)
        .map(|n| (format!("{n:03}{}", "h".repeat(70)), json!("code")))
        .collect();
    let reply = act_on(
        &app,
        &admin,
        "wide",
        "@import_check",
        json!({ "file": { "upload": upload }, "columns": columns }),
    )
    .await;
    assert_eq!(reply.status(), 422, "{}", reply.json());
    assert!(
        reply.json()["error"]["fields"]["columns"].is_array(),
        "{}",
        reply.json()
    );
}

#[laravel::test(app = app)]
async fn a_report_is_stored_as_written_next_to_a_file_field_named_file(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let check = checked_on(
        &app,
        &admin,
        "wide",
        "wide.jsonl",
        wide_file(1, "a").as_bytes(),
        json!({}),
    )
    .await;
    let report = &check["result"]["data"];
    common::assert_wire_value("ImportReport", report);
    assert_eq!(report["file"]["name"], "wide.jsonl", "{report}");
    assert!(report["file"]["sha256"].is_string(), "{report}");
    let committed = commit_on(&app, &admin, "wide", id(&check)).await;
    common::assert_wire_value("ImportSummary", &committed["result"]["data"]);
    assert_eq!(committed["result"]["data"]["file"]["name"], "wide.jsonl", "{committed}");
}
