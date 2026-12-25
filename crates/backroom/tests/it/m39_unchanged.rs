//! Unchanged rows: an export re-imported writes nothing, the signal stays inside the import
//! loop, and a field the actor can't read is never compared.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m39_fixtures::{self, API, admin, app, audits, checked, checked_on, commit, commit_on, fake_local, id};

/// The orders again, whose `note` is redacted in audit.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct RedactedNoteOrder {
    pub id: i64,
    pub number: String,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for RedactedNoteOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("redacted_note_orders");
        o.import(|i| {
            i.modes(ImportModes::UPDATE)
                .match_on(RedactedNoteOrder::number)
                .roles(["admin"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(RedactedNoteOrder::number)
            .filterable(true)
            .rules(rules![unique]);
        f.field(RedactedNoteOrder::note).redact();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn redacting_app() -> Application {
    common::configure_with(m39_fixtures::panel().discover(module_path!())).create()
}

/// Seeds three orders with every kind of value an export has to bring back unchanged: a text
/// stored as `""`, a decimal with a trailing zero, a timestamp and a boolean.
async fn seed_full(app: &Application) -> Vec<i64> {
    app.scope(async || {
        let shipped: laravel::time::Timestamp = "2026-03-01T10:30:00Z".parse().expect("a timestamp");
        let mut ids = Vec::new();
        for (number, total, note, paid) in [
            ("R-1", "12.50", "", true),
            ("R-2", "3.00", "a note", false),
            ("R-3", "0.10", "", true),
        ] {
            let total: laravel::numeric::Decimal = total.parse().expect("a decimal");
            ids.push(
                laravel::db::table("m39_orders")
                    .insert_get_id(
                        laravel::db::values! {
                            number: number,
                            status: "open",
                            quantity: 2_i64,
                            total: total,
                            note: note,
                            paid: paid,
                            shipped_at: shipped,
                            secret: "s",
                            region: "n",
                        },
                        "id",
                    )
                    .await?,
            );
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("seeded orders")
}

/// Exports the orders as `format` (with `fields` when given).
async fn export(app: &Application, token: &str, format: &str, fields: Option<&str>) -> String {
    let fields = fields.map_or_else(String::new, |fields| format!("&fields={fields}"));
    let response = app
        .get(format!("{API}/resources/orders/export?format={format}{fields}"))
        .token(token)
        .await;
    response.assert_ok();
    response.text()
}

/// Changes order `id`'s status behind the export's back, so one row of a re-import writes.
async fn touch(app: &Application, id: i64) {
    app.scope(async move || {
        laravel::db::table("m39_orders")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { status: "moved" })
            .await
    })
    .await
    .expect("touched");
}

async fn round_trip(app: &Application, format: &str, fields: Option<&str>) {
    let ids = seed_full(app).await;
    let admin = admin(app).await;
    let file = export(app, &admin, format, fields).await;
    touch(app, ids[2]).await;
    let skips = backroom::testing::import_skips();
    let check = checked(
        app,
        &admin,
        &format!("orders.{format}"),
        file.as_bytes(),
        json!({ "mode": "update" }),
    )
    .await;
    assert_eq!(check["status"], "succeeded", "{check}");
    let report = &check["result"]["data"];
    assert_eq!(
        (
            report["unchanged"].clone(),
            report["would_update"].clone(),
            report["invalid"].clone()
        ),
        (json!(2), json!(1), json!(0)),
        "{format}: {report}\n{file}"
    );
    let ignored: Vec<&str> = report["ignored_columns"]
        .as_array()
        .expect("ignored columns")
        .iter()
        .map(|column| column["column"].as_str().expect("a column"))
        .collect();
    assert!(ignored.contains(&"id"), "the key is ignored, not refused: {report}");
    let committed = commit(app, &admin, id(&check)).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    let summary = &committed["result"]["data"];
    assert_eq!(
        (summary["unchanged"].clone(), summary["updated"].clone()),
        (json!(2), json!(1)),
        "{summary}"
    );
    assert_eq!(
        audits(app, "resource.updated", None).await,
        1,
        "only the touched row writes"
    );
    assert_eq!(
        backroom::testing::import_skips() - skips,
        4,
        "two skips in the check, two in the commit"
    );
}

#[laravel::test(app = app)]
async fn an_exported_csv_reimports_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    round_trip(
        &app,
        "csv",
        Some("id,number,status,quantity,total,note,paid,shipped_at,secret,region"),
    )
    .await;
}

#[laravel::test(app = app)]
async fn an_exported_jsonl_reimports_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    round_trip(&app, "jsonl", None).await;
}

/// A file needn't write a value as the export does: `12.5` is the stored `12.50`, `3` is `3.00`.
#[laravel::test(app = app)]
async fn an_equal_value_written_differently_is_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    seed_full(&app).await;
    let admin = admin(&app).await;
    let file = b"number,total\nR-1,12.5\nR-2,3\nR-3,0.1\n";
    let check = checked(&app, &admin, "totals.csv", file, json!({ "mode": "update" })).await;
    let report = &check["result"]["data"];
    assert_eq!(
        (report["unchanged"].clone(), report["would_update"].clone()),
        (json!(3), json!(0)),
        "{report}"
    );
}

#[laravel::test(app = app)]
async fn the_unchanged_signal_never_leaves_the_import_loop(app: Application) {
    let _disk = fake_local(&app).await;
    let ids = seed_full(&app).await;
    let admin = admin(&app).await;
    touch(&app, ids[2]).await;
    let file = b"number,status\nR-1,open\nR-2,open\nR-3,open\n";
    let skips = backroom::testing::import_skips();
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "update" })).await;
    assert_eq!(check["result"]["data"]["unchanged"], 2, "{check}");
    let committed = commit(&app, &admin, id(&check)).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    assert_eq!(committed["result"]["data"]["unchanged"], 2, "{committed}");
    assert_eq!(backroom::testing::import_skips() - skips, 4);
    assert_eq!(audits(&app, "resource.updated", None).await, 1);
    assert_eq!(audits(&app, "resource.updated", Some("denied")).await, 0);
    // The same value through a single `PATCH` takes the plain path, which always writes.
    let patched = app
        .patch(format!("{API}/resources/orders/records/{}", ids[0]))
        .token(&admin)
        .json(json!({ "status": "open" }))
        .await;
    assert_eq!(patched.status(), 200, "{}", patched.json());
    assert_eq!(audits(&app, "resource.updated", None).await, 2);
    assert_eq!(backroom::testing::import_skips() - skips, 4);
}

#[laravel::test(app = app)]
async fn a_write_only_field_is_never_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    // Only a write-only field can be written without being read (`can_write_field`), so it is the
    // one field that could make "unchanged" an oracle for a hidden value: the same pin again
    // still writes.
    seed_full(&app).await;
    let admin = admin(&app).await;
    let pins = b"number,pin\nR-1,secret-pin-1\nR-2,secret-pin-2\n";
    for _ in 0..2 {
        let check = checked(&app, &admin, "pins.csv", pins, json!({ "mode": "update" })).await;
        let report = &check["result"]["data"];
        assert_eq!(
            (report["unchanged"].clone(), report["would_update"].clone()),
            (json!(0), json!(2)),
            "{report}"
        );
        let committed = commit(&app, &admin, id(&check)).await;
        let summary = &committed["result"]["data"];
        assert_eq!(
            (summary["unchanged"].clone(), summary["updated"].clone()),
            (json!(0), json!(2)),
            "{summary}"
        );
    }
}

#[laravel::test(app = redacting_app)]
async fn a_field_redacted_in_audit_is_never_unchanged(app: Application) {
    let _disk = fake_local(&app).await;
    // Its value never reaches an audit row, so the import never compares it either: the same
    // note again still writes.
    seed_full(&app).await;
    let admin = admin(&app).await;
    let notes = b"number,note\nR-2,a note\n";
    let check = checked_on(
        &app,
        &admin,
        "redacted_note_orders",
        "notes.csv",
        notes,
        json!({ "mode": "update" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        (report["unchanged"].clone(), report["would_update"].clone()),
        (json!(0), json!(1)),
        "{report}"
    );
    let committed = commit_on(&app, &admin, "redacted_note_orders", id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (summary["unchanged"].clone(), summary["updated"].clone()),
        (json!(0), json!(1)),
        "{summary}"
    );
}

#[laravel::test(app = app)]
async fn a_jsonl_null_and_empty_text_are_two_values(app: Application) {
    let _disk = fake_local(&app).await;
    // `R-1`'s note is stored as `""`, `Z-1`'s as `NULL`; a JSONL line says which it means.
    seed_full(&app).await;
    crate::m39_fixtures::seed(&app, &[("Z-1", "open", 1, "n")]).await;
    let admin = admin(&app).await;
    let file = concat!(
        r#"{"number":"R-1","note":null}"#,
        "\n",
        r#"{"number":"Z-1","note":""}"#,
        "\n"
    );
    let check = checked(
        &app,
        &admin,
        "notes.jsonl",
        file.as_bytes(),
        json!({ "mode": "update" }),
    )
    .await;
    let report = &check["result"]["data"];
    assert_eq!(
        (report["unchanged"].clone(), report["would_update"].clone()),
        (json!(0), json!(2)),
        "{report}"
    );
    let committed = commit(&app, &admin, id(&check)).await;
    assert_eq!(committed["result"]["data"]["updated"], 2, "{committed}");
    let notes = app
        .scope(async || {
            laravel::db::table("m39_orders")
                .select([laravel::db::col("number"), laravel::db::col("note")])
                .filter(laravel::db::col("number").is_in(["R-1", "Z-1"]))
                .order_by(laravel::db::col("number").asc())
                .get::<(String, Option<String>)>()
                .await
        })
        .await
        .expect("the notes");
    assert_eq!(
        notes,
        vec![("R-1".to_owned(), None), ("Z-1".to_owned(), Some(String::new()))]
    );
}
