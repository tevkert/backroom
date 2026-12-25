//! Redaction: a value the requester can't read back never reaches anything an import stores.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{self, API, admin, app, checked, checked_on, commit, commit_on, fake_local, id, seed};

/// The orders again, whose `note` (written) and `status` (only read) are redacted in audit.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct RedactedOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub note: Option<String>,
    pub region: String,
}

#[backroom::resource]
impl ModelResource for RedactedOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("redacted_orders");
        o.import(|i| {
            i.modes(ImportModes::UPDATE)
                .match_on(RedactedOrder::number)
                .roles(["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(RedactedOrder::number).filterable(true).rules(rules![unique]);
        f.field(RedactedOrder::quantity).rules(rules![min(1)]);
        f.field(RedactedOrder::note).redact();
        f.field(RedactedOrder::status).redact().read_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn redacting_app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

/// Every text cell of every row of `table`.
async fn dump(app: &Application, table: &'static str) -> String {
    let rows = app
        .scope(async move || {
            laravel::db::default_connection()?
                .query(laravel::db::AssertSqlSafe(format!("SELECT * FROM {table}")))
                .select()
                .await
        })
        .await
        .expect("the table");
    let mut text = String::new();
    for row in rows {
        for column in 0..row.len() {
            if let Ok(Some(cell)) = row.try_get::<Option<String>>(column) {
                text.push_str(&cell);
                text.push('\n');
            }
        }
    }
    text
}

/// The run's errors file.
async fn artifact(app: &Application, token: &str, run: &Value) -> String {
    let response = app.get(format!("{API}/runs/{}/artifact", id(run))).token(token).await;
    response.assert_ok();
    response.text()
}

#[laravel::test(app = app)]
async fn a_write_only_value_is_never_stored_by_an_import(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("K-1", "open", 1, "n"), ("K-2", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    for (format, file) in [
        (
            "csv",
            "number,quantity,pin\nK-1,0,marker-pin-csv-1\nK-2,2,marker-pin-csv-2\n".to_owned(),
        ),
        (
            "jsonl",
            concat!(
                r#"{"number":"K-1","quantity":0,"pin":"marker-pin-jsonl-1"}"#,
                "\n",
                r#"{"number":"K-2","quantity":3,"pin":"marker-pin-jsonl-2"}"#,
                "\n"
            )
            .to_owned(),
        ),
    ] {
        let check = checked(
            &app,
            &admin,
            &format!("pins.{format}"),
            file.as_bytes(),
            json!({ "mode": "update" }),
        )
        .await;
        assert_eq!(check["status"], "succeeded", "{check}");
        assert_eq!(check["result"]["data"]["invalid"], 1, "{check}");
        let committed = commit(&app, &admin, id(&check)).await;
        assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
        for run in [&check, &committed] {
            let errors = artifact(&app, &admin, run).await;
            assert!(!errors.contains("marker-"), "{format}: {errors}");
            assert!(errors.contains("pin"), "`_redacted` names the field: {errors}");
            assert!(!run.to_string().contains("marker-"), "{run}");
        }
    }
    for table in [
        "backroom_runs",
        "backroom_audit_logs",
        "backroom_approvals",
        "backroom_notifications",
    ] {
        let stored = dump(&app, table).await;
        assert!(!stored.contains("marker-"), "{table}: {stored}");
        if table != "backroom_approvals" && table != "backroom_notifications" {
            assert!(stored.contains("pins."), "the dump reads the rows: {table}");
        }
    }
}

#[laravel::test(app = redacting_app)]
async fn a_value_redacted_in_audit_is_never_echoed(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("V-1", "open", 1, "n"), ("V-2", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    for (format, file) in [
        (
            "csv",
            "number,quantity,note,status\nV-1,0,marker-note-csv,marker-status-csv\nV-2,2,marker-note-ok,open\n"
                .to_owned(),
        ),
        (
            "jsonl",
            concat!(
                r#"{"number":"V-1","quantity":0,"note":"marker-note-jsonl","status":"marker-status-jsonl"}"#,
                "\n",
                r#"{"number":"V-2","quantity":3,"note":"marker-note-ok2","status":"open"}"#,
                "\n"
            )
            .to_owned(),
        ),
    ] {
        let check = checked_on(
            &app,
            &admin,
            "redacted_orders",
            &format!("redacted.{format}"),
            file.as_bytes(),
            json!({ "mode": "update" }),
        )
        .await;
        let report = &check["result"]["data"];
        assert_eq!(
            (report["invalid"].clone(), report["would_update"].clone()),
            (json!(1), json!(1)),
            "{check}"
        );
        let committed = commit_on(&app, &admin, "redacted_orders", id(&check)).await;
        assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
        for run in [&check, &committed] {
            let errors = artifact(&app, &admin, run).await;
            assert!(!errors.contains("marker-"), "{format}: {errors}");
            assert!(
                errors.contains("note") && errors.contains("status"),
                "`_redacted` names both fields: {errors}"
            );
            assert!(!run.to_string().contains("marker-"), "{run}");
        }
    }
}
