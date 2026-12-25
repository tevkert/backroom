//! `@import_check`: the report, row by row.

use laravel::testing::prelude::*;
use serde_json::json;

use crate::m39_fixtures::{API, admin, app, checked, fake_local, orders, seed};

#[laravel::test(app = app)]
async fn a_check_reports_what_an_upsert_would_do_and_writes_nothing(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("A-1", "open", 1, "n"), ("A-2", "open", 2, "n")]).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nA-1,open,1,n\nA-2,paid,2,n\nA-3,open,3,n\nA-4,open,0,n\n";
    let run = checked(&app, &admin, "orders.csv", file, json!({ "mode": "upsert" })).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    let report = &run["result"]["data"];
    crate::common::assert_wire_value("ImportReport", report);
    assert_eq!(report["kind"], "import_check", "{report}");
    assert_eq!(report["rows"], 4, "{report}");
    assert_eq!(
        (
            report["would_create"].clone(),
            report["would_update"].clone(),
            report["unchanged"].clone(),
            report["invalid"].clone()
        ),
        (json!(1), json!(1), json!(1), json!(1)),
        "{report}"
    );
    assert_eq!(report["sample_errors"][0]["field"], "quantity", "{report}");
    assert_eq!(report["errors_file"], true, "{report}");
    assert_eq!(
        orders(&app).await,
        vec![
            ("A-1".to_owned(), "open".to_owned(), 1),
            ("A-2".to_owned(), "open".to_owned(), 2)
        ]
    );
}

#[laravel::test(app = app)]
async fn an_errors_file_neutralizes_formulas(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = "number,status,quantity,region\n=N-1,=SUM(A1),0,n\n+N-2,@cmd,0,n\n-N-3,\"\tx\",0,n\n";
    let check = checked(&app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": "create" })).await;
    assert_eq!(check["result"]["data"]["invalid"], 3, "{check}");
    let errors = app
        .get(format!("{API}/runs/{}/artifact", check["id"].as_str().unwrap()))
        .token(&admin)
        .await;
    errors.assert_ok();
    let text = errors.text();
    for cell in ["'=N-1", "'=SUM(A1)", "'+N-2", "'@cmd", "'-N-3", "'\tx"] {
        assert!(text.contains(cell), "{cell:?} in {text}");
    }
    for line in text.lines().skip(1) {
        for cell in line.split(',') {
            let cell = cell.trim_start_matches('"');
            assert!(!cell.starts_with(['=', '+', '@', '\t', '\r']), "{cell:?} in {text}");
        }
    }
}

#[laravel::test(app = app)]
async fn a_short_record_takes_empty_cells_and_a_long_one_is_a_parse_error(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region,note\nS-1,open,1,n\nS-2,open,1,n,a,extra\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "create" })).await;
    let report = &check["result"]["data"];
    assert_eq!(report["would_create"], 1, "{report}");
    assert_eq!(report["sample_errors"][0]["code"], "parse", "{report}");
    assert_eq!(report["sample_errors"][0]["row"], 2, "{report}");
}

#[laravel::test(app = app)]
async fn a_header_of_more_than_256_columns_is_refused(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let header: Vec<String> = (0..257).map(|n| format!("c{n}")).collect();
    let file = format!("{}\n", header.join(","));
    let check = checked(&app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": "create" })).await;
    assert_eq!(check["status"], "failed", "{check}");
    assert_eq!(check["error"]["code"], "validation_failed", "{check}");
}

/// A Russian catalog with the import report's words, the panel's default language.
const RU: &str = r#"{
    "backroom.import.checked": "Проверено строк: :count; с ошибками: :invalid.",
    "backroom.import.imported": "Импортировано строк: :count; создано: :created.",
    "backroom.import.view.row": "Строка", "backroom.import.view.rows": "Строки"
}"#;

fn russian_app() -> Application {
    crate::common::configure_with(
        crate::m39_fixtures::panel()
            .language("ru")
            .translations(crate::common::lang(&[("ru.json", RU)]))
            .default_locale("ru"),
    )
    .create()
}

/// A run keeps its words: the check writes its message and its view's labels in the language of
/// the person who asked for it, since the board shows them as stored.
#[laravel::test(app = russian_app)]
async fn the_reports_words_are_the_requesters_language(app: Application) {
    let _disk = fake_local(&app).await;
    let user = crate::common::user(&app, "ru@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", user.id)).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    let csrf = schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    let file = b"number,status,quantity,region\nR-1,open,0,n\nR-2,open,2,n\n";
    let (content_type, body) = crate::m39_fixtures::form("orders", "@import_check.file", "orders.csv", file);
    let upload = app
        .post("/admin/api/v2/uploads")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .header("content-type", content_type)
        .body(body)
        .await;
    assert_eq!(upload.status(), 201, "{}", upload.json());
    let input = json!({ "file": { "upload": upload.json()["upload"] }, "mode": "create" });
    let act = |action: &'static str, input: serde_json::Value| {
        app.post(format!("/admin/api/v2/resources/orders/actions/{action}"))
            .with_cookies_from(&login)
            .header("x-csrf-token", &csrf)
            .json(json!({ "input": input }))
    };
    let ran = async |queued: laravel::testing::TestResponse| {
        assert_eq!(queued.status(), 202, "{}", queued.json());
        let id = queued.json()["run_id"].as_str().expect("a run").to_owned();
        let run = app
            .get(format!("/admin/api/v2/runs/{id}"))
            .with_cookies_from(&login)
            .await;
        run.assert_ok();
        run.json()["data"].clone()
    };
    let check = ran(act("@import_check", input).await).await;
    let result = &check["result"];
    assert_eq!(result["message"], "Проверено строк: 2; с ошибками: 1.", "{result}");
    assert_eq!(result["view"]["data"]["columns"][0]["label"], "Строка", "{result}");
    // A word the app's file lacks is backroom's own Russian.
    assert_eq!(result["view"]["data"]["columns"][1]["label"], "Поле", "{result}");
    let commit = ran(act("@import", json!({ "check": check["id"] })).await).await;
    let result = &commit["result"];
    assert_eq!(result["message"], "Импортировано строк: 2; создано: 1.", "{result}");
    assert_eq!(result["view"]["data"]["entries"][0]["label"], "Строки", "{result}");

    // A token's run is English, whatever the panel's default.
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nR-3,open,0,n\nR-4,open,2,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "create" })).await;
    assert_eq!(
        check["result"]["message"], "Checked 2 rows: 1 to create, 0 to update, 0 unchanged, 1 with errors.",
        "{check}"
    );
}

#[laravel::test(app = app)]
async fn empty_csv_cell_uses_default_on_create_only(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    // `paid` is a non-nullable bool with `.default(false)`; `quantity` has no default.
    let file = b"number,status,quantity,region,paid\nDEF-1,open,2,n,\nDEF-2,open,,n,true\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "create" })).await;
    let report = &check["result"]["data"];
    assert_eq!(report["would_create"], 1, "{report}");
    assert_eq!(report["invalid"], 1, "{report}");
    assert_eq!(report["sample_errors"][0]["row"], 2, "{report}");
    assert_eq!(report["sample_errors"][0]["field"], "quantity", "{report}");

    let committed = crate::m39_fixtures::commit(&app, &admin, crate::m39_fixtures::id(&check)).await;
    assert_eq!(committed["result"]["data"]["created"], 1, "{committed}");
    assert_eq!(committed["result"]["data"]["rejected"], 1, "{committed}");

    // On CSV update, an empty cell on a non-nullable defaulted column is still rejected (never silently resets to default).
    let upd_file = b"number,paid\nDEF-1,\n";
    let upd_check = checked(&app, &admin, "orders.csv", upd_file, json!({ "mode": "update" })).await;
    assert_eq!(upd_check["result"]["data"]["invalid"], 1, "{upd_check}");
    assert_eq!(
        upd_check["result"]["data"]["sample_errors"][0]["field"], "paid",
        "{upd_check}"
    );

    // In JSONL create, an explicit `null` on a non-nullable defaulted column is still rejected.
    let jsonl = b"{\"number\":\"DEF-3\",\"status\":\"open\",\"quantity\":1,\"region\":\"n\",\"paid\":null}\n";
    let jsonl_check = checked(&app, &admin, "orders.jsonl", jsonl, json!({ "mode": "create" })).await;
    assert_eq!(jsonl_check["result"]["data"]["invalid"], 1, "{jsonl_check}");
    assert_eq!(
        jsonl_check["result"]["data"]["sample_errors"][0]["field"], "paid",
        "{jsonl_check}"
    );
}

#[laravel::test(app = app)]
async fn duplicate_unique_value_in_same_file_fails_at_check(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nDUP-1,open,1,n\nDUP-1,open,2,n\nDUP-2,open,3,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "create" })).await;
    let report = &check["result"]["data"];
    assert_eq!(report["would_create"], 2, "{report}");
    assert_eq!(report["invalid"], 1, "{report}");
    assert_eq!(report["sample_errors"][0]["row"], 2, "{report}");
    assert_eq!(report["sample_errors"][0]["field"], "number", "{report}");
    assert_eq!(report["sample_errors"][0]["code"], "exists", "{report}");

    let committed = crate::m39_fixtures::commit(&app, &admin, crate::m39_fixtures::id(&check)).await;
    assert_eq!(committed["result"]["data"]["created"], 2, "{committed}");
    assert_eq!(committed["result"]["data"]["rejected"], 1, "{committed}");
}
