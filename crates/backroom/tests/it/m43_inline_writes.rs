//! The inline write: creates, updates, deletes and moves of child rows in the parent's one
//! write, the parent's hooks seeing them, the child's own stages and errors, audit, rollback and
//! dry runs.

use crate::common;
use crate::m43_fixtures as fx;

use laravel::testing::prelude::*;
use serde_json::json;

fn app() -> Application {
    fx::app()
}

#[laravel::test(app = app)]
async fn a_create_writes_the_parent_and_its_rows_in_order(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (status, body) = fx::create(
        &app,
        &admin,
        json!({
            "title": "Three",
            "lines": { "rows": [
                { "sku": "a", "quantity": 1, "unit_cents": 100 },
                { "sku": "b", "quantity": 2, "unit_cents": 100 },
                { "sku": "c", "quantity": 3, "unit_cents": 100 },
            ] },
        }),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let id = body["data"]["id"].as_i64().expect("id");
    let lines = fx::stored(&app, id).await;
    let shape: Vec<(Option<String>, i64, Option<i64>)> = lines
        .iter()
        .map(|(_, sku, quantity, position)| (sku.clone(), *quantity, *position))
        .collect();
    assert_eq!(
        shape,
        vec![
            (Some("a".into()), 1, Some(1)),
            (Some("b".into()), 2, Some(2)),
            (Some("c".into()), 3, Some(3)),
        ]
    );
    // The parent's hook saw the drafts.
    assert_eq!(body["data"]["total_cents"], 600, "{body}");
    assert_eq!(body["data"]["seen"], "3 lines, 0 removed", "{body}");
    // The reply carries the rows and their version.
    let rows = body["inline"]["lines"]["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3, "{body}");
    assert_eq!(rows[0]["sku"], "a");
    assert_eq!(rows[2]["position"], 3);
    assert!(rows[0].get("secret").is_some(), "an admin reads the secret: {body}");
    assert!(body["inline"]["lines"]["version"].is_string(), "{body}");
    assert!(
        body["inline"]["memos"]["rows"].as_array().is_some_and(Vec::is_empty),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn an_update_keeps_changes_adds_and_omits_rows(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(
        &app,
        "Edit",
        &[("a", 1, 100, Some(1)), ("b", 1, 100, Some(2)), ("c", 1, 100, Some(3))],
    )
    .await;
    let version = fx::lines_version(&app, &admin, id).await;
    fx::clear_audits(&app).await;
    let (status, body) = fx::patch(
        &app,
        &admin,
        id,
        json!({ "lines": fx::set(json!([
            { "id": lines[0] },
            { "id": lines[1], "quantity": 5 },
            { "sku": "d", "quantity": 2, "unit_cents": 50 },
        ]), Some(&version)) }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let stored = fx::stored(&app, id).await;
    assert_eq!(
        stored,
        vec![
            (lines[0], Some("a".into()), 1, Some(1)),
            (lines[1], Some("b".into()), 5, Some(2)),
            (stored[2].0, Some("d".into()), 2, Some(3)),
        ],
        "c is deleted, d appended at the next position"
    );
    assert_eq!(body["data"]["total_cents"], 100 + 500 + 100, "{body}");
    assert_eq!(body["data"]["seen"], "3 lines, 1 removed", "{body}");
    // The kept, unchanged row wrote nothing and left no audit row.
    let audits = fx::audits(&app).await;
    let events: Vec<(String, String, Option<String>)> = audits
        .iter()
        .map(|(event, _, resource, record, _)| (event.clone(), resource.clone(), record.clone()))
        .collect();
    assert_eq!(
        events,
        vec![
            ("resource.created".into(), "lines".into(), Some(stored[2].0.to_string())),
            ("resource.deleted".into(), "lines".into(), Some(lines[2].to_string())),
            ("resource.updated".into(), "invoices".into(), Some(id.to_string())),
            ("resource.updated".into(), "lines".into(), Some(lines[1].to_string())),
        ],
        "{audits:?}"
    );
    let traces: std::collections::BTreeSet<_> = audits.iter().map(|row| row.4.clone()).collect();
    assert_eq!(traces.len(), 1, "one trace id: {audits:?}");
    assert!(traces.iter().all(Option::is_some));
}

#[laravel::test(app = app)]
async fn a_body_without_lines_leaves_them_and_still_answers_them(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, _) = fx::invoice(&app, "Plain", &[("a", 2, 100, Some(1))]).await;
    let (status, body) = fx::patch(&app, &admin, id, json!({ "title": "Renamed" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["seen"], "none", "{body}");
    assert_eq!(body["inline"]["lines"]["rows"][0]["sku"], "a", "{body}");
    assert_eq!(fx::stored(&app, id).await.len(), 1);
}

/// The `(event, resource, record)` of every audit row with outcome `ok`.
async fn written(app: &Application) -> Vec<(String, String, Option<String>)> {
    fx::audits(app)
        .await
        .into_iter()
        .filter(|row| row.1 == "ok")
        .map(|(event, _, resource, record, _)| (event, resource, record))
        .collect()
}

fn updated(id: i64) -> (String, String, Option<String>) {
    ("resource.updated".into(), "lines".into(), Some(id.to_string()))
}

#[laravel::test(app = app)]
async fn a_move_writes_only_the_moved_row_when_there_is_room(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(
        &app,
        "Gaps",
        &[("a", 1, 1, Some(10)), ("b", 1, 1, Some(20)), ("c", 1, 1, Some(30))],
    )
    .await;
    let version = fx::lines_version(&app, &admin, id).await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[2] }, { "id": lines[1] }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let skus: Vec<&str> = body["inline"]["lines"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["sku"].as_str().expect("sku"))
        .collect();
    assert_eq!(skus, ["a", "c", "b"]);
    let lines_written: Vec<_> = written(&app).await.into_iter().filter(|row| row.1 == "lines").collect();
    assert_eq!(lines_written.len(), 1, "one row moved: {lines_written:?}");

    // Without room, the plan renumbers what it must, and the order holds.
    let (dense, dense_lines) = fx::invoice(
        &app,
        "Dense",
        &[("d", 1, 1, Some(1)), ("e", 1, 1, Some(2)), ("f", 1, 1, Some(3))],
    )
    .await;
    let version = fx::lines_version(&app, &admin, dense).await;
    let rows = json!([{ "id": dense_lines[2] }, { "id": dense_lines[0] }, { "id": dense_lines[1] }]);
    let (status, body) = fx::patch(&app, &admin, dense, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let skus: Vec<&str> = body["inline"]["lines"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["sku"].as_str().expect("sku"))
        .collect();
    assert_eq!(skus, ["f", "d", "e"]);
}

#[laravel::test(app = app)]
async fn a_role_that_cant_reorder_still_deletes_a_middle_row(app: Application) {
    let remover = fx::token(&app, "remover").await;
    let (id, lines) = fx::invoice(
        &app,
        "Middle",
        &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2)), ("c", 1, 1, Some(3))],
    )
    .await;
    let version = fx::lines_version(&app, &remover, id).await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[2] }]);
    let (status, body) = fx::patch(&app, &remover, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let lines_written: Vec<_> = written(&app).await.into_iter().filter(|row| row.1 == "lines").collect();
    assert_eq!(
        lines_written,
        vec![("resource.deleted".into(), "lines".into(), Some(lines[1].to_string()))],
        "no other row is renumbered"
    );
    // Swapping two rows is a reorder: refused.
    let version = fx::lines_version(&app, &remover, id).await;
    let rows = json!([{ "id": lines[2] }, { "id": lines[0] }]);
    let (status, body) = fx::patch(&app, &remover, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["message"], "You can't reorder Lines.", "{body}");
    assert_eq!(
        body["error"]["fields"],
        json!({ "lines": ["You can't change this field."] }),
        "{body}"
    );
    // Numbering rows that had no position keeps their order: not a reorder either.
    let (id, lines) = fx::invoice(
        &app,
        "Unnumbered",
        &[("a", 1, 1, Some(1)), ("b", 1, 1, None), ("c", 1, 1, None)],
    )
    .await;
    let version = fx::lines_version(&app, &remover, id).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[2] }]);
    let (status, body) = fx::patch(&app, &remover, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        fx::stored(&app, id).await.iter().map(|row| row.3).collect::<Vec<_>>(),
        [Some(1), Some(2)]
    );
}

#[laravel::test(app = app)]
async fn rows_without_a_position_and_an_appended_one_are_the_only_rows_written(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(
        &app,
        "Nulls",
        &[("a", 1, 1, Some(1)), ("b", 1, 1, None), ("c", 1, 1, None)],
    )
    .await;
    let version = fx::lines_version(&app, &admin, id).await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": lines[0] }, { "id": lines[1] }, { "id": lines[2] }, { "sku": "d" }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    let mut lines_written: Vec<_> = written(&app).await.into_iter().filter(|row| row.1 == "lines").collect();
    lines_written.retain(|row| row.0 == "resource.updated");
    assert_eq!(lines_written, vec![updated(lines[1]), updated(lines[2])]);
    let positions: Vec<Option<i64>> = fx::stored(&app, id).await.into_iter().map(|row| row.3).collect();
    assert_eq!(positions, [Some(1), Some(2), Some(3), Some(4)]);
}

#[laravel::test(app = app)]
async fn an_empty_set_deletes_every_row_only_with_the_version(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, _) = fx::invoice(&app, "Empty", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": { "rows": [] } })).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"]["code"], "record_changed", "{body}");
    assert_eq!(fx::stored(&app, id).await.len(), 2);
    let version = fx::lines_version(&app, &admin, id).await;
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(json!([]), Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    assert!(fx::stored(&app, id).await.is_empty());
    assert_eq!(body["data"]["total_cents"], 0);
    assert_eq!(body["data"]["seen"], "0 lines, 2 removed");
}

#[laravel::test(app = app)]
async fn an_omitted_soft_deleting_row_goes_to_trash(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, _) = fx::invoice(&app, "Memos", &[]).await;
    let memos = fx::insert(
        &app,
        "m43_memos",
        vec![
            laravel::db::Values::new().set("invoice_id", id).set("body", "keep"),
            laravel::db::Values::new().set("invoice_id", id).set("body", "drop"),
        ],
    )
    .await;
    let version = fx::record(&app, &admin, id).await["inline"]["memos"]["version"]
        .as_str()
        .expect("version")
        .to_owned();
    let rows = json!([{ "id": memos[0] }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "memos": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["inline"]["memos"]["rows"].as_array().map(Vec::len),
        Some(1),
        "{body}"
    );
    let trashed = common::count_sql(
        &app,
        format!(
            "select count(*) from m43_memos where id = {} and deleted_at is not null",
            memos[1]
        ),
    )
    .await;
    assert_eq!(trashed, 1, "in trash, not gone");
}

#[laravel::test(app = app)]
async fn the_parent_is_written_once_with_its_total(app: Application) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Total", &[("a", 2, 150, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let updates = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&updates);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            let sql = query.sql.to_lowercase();
            // (`where 0` is SQLite's write lock, which changes nothing.)
            if sql.starts_with("update") && sql.contains("m43_invoices") && !sql.ends_with("where 0") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    fx::clear_audits(&app).await;
    let rows = json!([{ "id": lines[0], "quantity": 4 }, { "sku": "b", "quantity": 1, "unit_cents": 25 }]);
    let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["total_cents"], 4 * 150 + 25, "{body}");
    assert_eq!(updates.load(Ordering::SeqCst), 1, "one parent UPDATE");
    let after = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(laravel::db::col("resource_slug").eq("invoices"))
                .value::<String>("after")
                .await
        })
        .await
        .expect("audit")
        .expect("a parent row");
    let after: serde_json::Value = serde_json::from_str(&after).expect("json");
    assert_eq!(after["total_cents"], 625, "{after}");
}

#[laravel::test(app = app)]
async fn validate_sees_the_rows(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (status, body) = fx::create(&app, &admin, json!({ "title": "needs-lines", "lines": { "rows": [] } })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["error"]["message"], "An invoice needs one line.", "{body}");
    let (status, body) = fx::create(
        &app,
        &admin,
        json!({ "title": "needs-lines", "lines": { "rows": [{ "sku": "a" }] } }),
    )
    .await;
    assert_eq!(status, 201, "{body}");
}

#[laravel::test(app = app)]
async fn a_rows_errors_land_under_its_index(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Errors", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let cases = [
        // The child's `validate`.
        (
            json!([{ "id": lines[0] }, { "id": lines[1], "quantity": 101 }]),
            json!([1, "quantity"]),
            "Too many.",
        ),
        // The child's `before_save`.
        (
            json!([{ "id": lines[0] }, { "sku": "z", "quantity": 13 }]),
            json!([1, "quantity"]),
            "Unlucky.",
        ),
        // A child record rule: `sku` is unique.
        (
            json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "a" }]),
            json!([2, "sku"]),
            "Already taken.",
        ),
        // Swapping two kept rows' unique values in one write meets the rule row by row.
        (
            json!([{ "id": lines[0], "sku": "b" }, { "id": lines[1], "sku": "a" }]),
            json!([0, "sku"]),
            "Already taken.",
        ),
    ];
    for (rows, path, message) in cases {
        let (status, body) = fx::patch(
            &app,
            &admin,
            id,
            json!({ "lines": fx::set(rows.clone(), Some(&version)) }),
        )
        .await;
        assert_eq!(status, 422, "{rows}: {body}");
        let paths = fx::paths(&body);
        assert_eq!(paths.len(), 1, "{body}");
        assert_eq!(paths[0]["field"], "lines", "{body}");
        assert_eq!(paths[0]["path"], path, "{body}");
        assert_eq!(common::english(&paths[0]["message"]), json!(message), "{body}");
        assert_eq!(
            body["error"]["fields"]["lines"],
            json!(["1 problem in this field."]),
            "{body}"
        );
    }
    // Nothing was written.
    let stored = fx::stored(&app, id).await;
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].2, 1);
}

#[laravel::test(app = app)]
async fn a_failing_child_hook_rolls_back_the_parent_and_every_row(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Rollback", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let rows = json!([{ "id": lines[0], "quantity": 9 }, { "sku": "fine" }, { "sku": "explode" }]);
    let (status, body) = fx::patch(
        &app,
        &admin,
        id,
        json!({ "title": "Changed", "lines": fx::set(rows, Some(&version)) }),
    )
    .await;
    assert_eq!(status, 500, "{body}");
    let stored = fx::stored(&app, id).await;
    assert_eq!(stored, vec![(lines[0], Some("a".into()), 1, Some(1))]);
    assert_eq!(fx::record(&app, &admin, id).await["data"]["title"], "Rollback");
}

#[laravel::test(app = app)]
async fn a_dry_run_counts_the_rows_and_writes_nothing(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Dry", &[("a", 1, 1, Some(1)), ("b", 1, 1, Some(2))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let rows = json!([{ "id": lines[0], "quantity": 3 }, { "sku": "c" }, { "sku": "d" }]);
    let response = app
        .patch(format!("{}/resources/invoices/records/{id}/dry-run", fx::API))
        .token(&admin)
        .json(json!({ "lines": fx::set(rows, Some(&version)) }))
        .await;
    let body: serde_json::Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let changes = body["changes"].as_array().expect("changes");
    let lines_change = changes.iter().find(|change| change["field"] == "lines").expect("lines");
    assert_eq!(
        (
            &lines_change["create"],
            &lines_change["update"],
            &lines_change["delete"]
        ),
        (&json!(2), &json!(1), &json!(1)),
        "{body}"
    );
    assert_eq!(fx::stored(&app, id).await.len(), 2);
    // A child record rule speaks in a dry run of an update.
    let rows = json!([{ "id": lines[0] }, { "id": lines[1] }, { "sku": "a" }]);
    let response = app
        .patch(format!("{}/resources/invoices/records/{id}/dry-run", fx::API))
        .token(&admin)
        .json(json!({ "lines": fx::set(rows, Some(&version)) }))
        .await;
    let body: serde_json::Value = response.json();
    assert_eq!(response.status(), 422, "{body}");
    assert_eq!(fx::paths(&body)[0]["path"], json!([2, "sku"]), "{body}");
    // A create's dry run counts its rows.
    let response = app
        .post(format!("{}/resources/invoices/dry-run", fx::API))
        .token(&admin)
        .json(json!({ "title": "New", "lines": { "rows": [{ "sku": "x" }] } }))
        .await;
    let body: serde_json::Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let lines_change = body["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["field"] == "lines")
        .expect("the lines' change");
    assert_eq!(
        (
            &lines_change["create"],
            &lines_change["update"],
            &lines_change["delete"]
        ),
        (&json!(1), &json!(0), &json!(0)),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn each_child_op_is_authorized_once_and_unchanged_rows_cost_nothing(app: Application) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let admin = common::token(&app, fx::COUNTED, backroom::prelude::ActorKind::Human, &["admin"]).await;
    let statements = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&statements);
    app.scope(async move || {
        laravel::db::listen(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
    })
    .await;
    // One run per size: the same ops (create, update, delete), many or few rows.
    let mut costs = Vec::new();
    for size in [3_usize, 40] {
        let specs: Vec<(String, i64, i64, Option<i64>)> = (0..size)
            .map(|at| (format!("s{size}-{at}"), 1, 1, Some(i64::try_from(at).unwrap() + 1)))
            .collect();
        let borrowed: Vec<(&str, i64, i64, Option<i64>)> =
            specs.iter().map(|(sku, q, u, p)| (sku.as_str(), *q, *u, *p)).collect();
        let (id, lines) = fx::invoice(&app, &format!("Size {size}"), &borrowed).await;
        let version = fx::lines_version(&app, &admin, id).await;
        // Every row but the last two kept unchanged, one changed, one omitted, one new.
        let mut rows: Vec<serde_json::Value> = lines[..size - 2].iter().map(|line| json!({ "id": line })).collect();
        rows.push(json!({ "id": lines[size - 2], "quantity": 7 }));
        rows.push(json!({ "sku": format!("new-{size}") }));
        fx::reset_access();
        let before = statements.load(Ordering::SeqCst);
        let (status, body) = fx::patch(
            &app,
            &admin,
            id,
            json!({ "lines": fx::set(json!(rows), Some(&version)) }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        costs.push((fx::line_access(), statements.load(Ordering::SeqCst) - before));
    }
    assert_eq!(
        costs[0], costs[1],
        "the cost doesn't grow with unchanged rows: {costs:?}"
    );
    // One authorization each for list (the set, and the reply's read), create, update, get (the
    // changed row's read) and delete; a token's owner ceiling asks `access` once more for each.
    assert_eq!(costs[0].0, 6 * 2, "{costs:?}");
}

#[laravel::test(app = app)]
async fn a_body_with_rows_and_a_many_delta_writes_both(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Both", &[("a", 1, 100, Some(1))]).await;
    let products = fx::products(&app, &["Widget"]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    let (status, body) = fx::patch(
        &app,
        &admin,
        id,
        json!({
            "lines": fx::set(json!([{ "id": lines[0] }, { "sku": "b", "quantity": 2, "unit_cents": 50 }]), Some(&version)),
            "products": { "add": [products[0]] },
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        fx::stored(&app, id).await.len(),
        2,
        "the new row is written beside the delta"
    );
    assert_eq!(body["data"]["products"], json!([products[0]]), "{body}");
    assert_eq!(
        body["data"]["total_cents"], 200,
        "the parent's hook saw the rows: {body}"
    );
}

#[laravel::test(app = app)]
async fn a_rows_hook_cant_move_it_to_another_parent(app: Application) {
    let admin = fx::token(&app, "admin").await;
    let (id, lines) = fx::invoice(&app, "Stay", &[("a", 1, 1, Some(1))]).await;
    let version = fx::lines_version(&app, &admin, id).await;
    // A kept row's `before_save` sets its foreign key; so does a new row's.
    for rows in [
        json!([{ "id": lines[0], "sku": "reparent" }]),
        json!([{ "id": lines[0] }, { "sku": "reparent" }]),
    ] {
        let (status, body) = fx::patch(&app, &admin, id, json!({ "lines": fx::set(rows, Some(&version)) })).await;
        assert_eq!(status, 500, "{body}");
        assert_eq!(
            fx::stored(&app, id).await,
            vec![(lines[0], Some("a".into()), 1, Some(1))]
        );
    }
}
