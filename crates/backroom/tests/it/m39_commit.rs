//! `@import`: the commit loop, its summary and its stops.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::ActorKind;
use backroom::testing::{ImportPoint, WriteWork};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::m39_fixtures::{admin, app, checked, commit, fake_local, id, orders, seed};

#[laravel::test(app = app)]
async fn a_commit_writes_what_its_check_reported(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("A-1", "open", 1, "n"), ("A-2", "open", 2, "n")]).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nA-1,open,1,n\nA-2,paid,2,n\nA-3,open,3,n\nA-4,open,0,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "upsert" })).await;
    assert_eq!(check["status"], "succeeded", "{check}");
    let committed = commit(&app, &admin, check["id"].as_str().unwrap()).await;
    assert_eq!(committed["status"], "succeeded", "{committed}");
    let summary = &committed["result"]["data"];
    crate::common::assert_wire_value("ImportSummary", summary);
    assert_eq!(summary["kind"], "import", "{summary}");
    assert_eq!(
        (
            summary["created"].clone(),
            summary["updated"].clone(),
            summary["unchanged"].clone(),
            summary["rejected"].clone()
        ),
        (json!(1), json!(1), json!(1), json!(1)),
        "{summary}"
    );
    assert_eq!(summary["outcomes"]["rejected"][0]["id"], "row:4", "{summary}");
    assert_eq!(committed["progress"]["skipped"], 1, "{committed}");
    assert_eq!(committed["progress"]["failed"], 0, "{committed}");
    assert_eq!(
        orders(&app).await,
        vec![
            ("A-1".to_owned(), "open".to_owned(), 1),
            ("A-2".to_owned(), "paid".to_owned(), 2),
            ("A-3".to_owned(), "open".to_owned(), 3),
        ]
    );
}

#[laravel::test(app = app)]
async fn rows_a_chunk_left_behind_count_toward_the_next_reads_budget(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    // Each row weighs 74 decoded bytes; a chunk takes one row (its time is up after the first),
    // so each read leaves rows pending for the next.
    let mut file = String::from("number,status,quantity,region\n");
    for n in 1..=10 {
        file.push_str(&format!("P-{n:02},open,1,n\n"));
    }
    let budget = 150;
    let _caps = backroom::testing::lower_import_caps(
        backroom::testing::ImportCaps::new()
            .chunk_bytes(budget)
            .chunk_time(std::time::Duration::ZERO),
    );
    let check = checked(&app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": "create" })).await;
    let committed = commit(&app, &admin, id(&check)).await;
    assert_eq!(committed["result"]["data"]["created"], 10, "{committed}");
    let peak = backroom::testing::import_pending_peak();
    // At most the budget and the one record that crossed it.
    assert!(peak > 0 && peak <= budget + 74, "{peak} bytes pending at once");
}

#[laravel::test(app = app)]
async fn the_chunk_budget_splits_chunks_and_changes_no_count(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let mut runs = Vec::new();
    let mut chunks = Vec::new();
    for (prefix, budget) in [("B", None), ("C", Some(1))] {
        let mut file = String::from("number,status,quantity,region\n");
        for n in 1..=15 {
            file.push_str(&format!("{prefix}-{n:02},open,{},n\n", n % 3));
        }
        let _caps = budget
            .map(|bytes| backroom::testing::lower_import_caps(backroom::testing::ImportCaps::new().chunk_bytes(bytes)));
        let check = checked(&app, &admin, "orders.csv", file.as_bytes(), json!({ "mode": "upsert" })).await;
        let commits = Arc::new(AtomicUsize::new(0));
        let count: WriteWork = {
            let commits = Arc::clone(&commits);
            Arc::new(move || {
                commits.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(()) })
            })
        };
        let points = (0..32).map(|_| (ImportPoint::Committing, Arc::clone(&count))).collect();
        runs.push(backroom::testing::at_import_points(points, commit(&app, &admin, id(&check))).await);
        chunks.push(commits.load(Ordering::SeqCst));
    }
    assert_eq!(chunks, vec![2, 15], "chunks of ten rows; then one row each");
    let (whole, split) = (&runs[0]["result"]["data"], &runs[1]["result"]["data"]);
    assert_eq!(
        (whole["created"].clone(), whole["rejected"].clone()),
        (json!(10), json!(5)),
        "{whole}"
    );
    assert_eq!(
        (split["created"].clone(), split["rejected"].clone()),
        (json!(10), json!(5)),
        "{split}"
    );
    assert_eq!(runs[0]["progress"], runs[1]["progress"], "{} / {}", runs[0], runs[1]);
}

/// `(status, note)` of order `number`.
async fn status_and_note(app: &Application, number: &'static str) -> (String, Option<String>) {
    app.scope(async move || {
        laravel::db::table("m39_orders")
            .select([laravel::db::col("status"), laravel::db::col("note")])
            .filter(laravel::db::col("number").eq(number))
            .first::<(String, Option<String>)>()
            .await
    })
    .await
    .expect("the order")
    .expect("the order exists")
}

#[laravel::test(app = app)]
async fn a_commit_writes_the_columns_its_check_wrote_whatever_the_roles_now(app: Application) {
    let _disk = fake_local(&app).await;
    seed(&app, &[("W-1", "open", 1, "n")]).await;
    let file = b"number,status,note\nW-1,paid,from the file\n";
    // A note the clerk couldn't write at the check stays unwritten after a promotion.
    // The token may act as both roles; the person's live roles decide which it has.
    let clerk = crate::common::token(&app, "user:clerk", ActorKind::Human, &["clerk", "admin"]).await;
    crate::common::register_token_user_in(&app, "user:clerk", &["clerk"]).await;
    let check = checked(&app, &clerk, "orders.csv", file, json!({ "mode": "update" })).await;
    assert_eq!(check["result"]["data"]["columns"], json!(["status"]), "{check}");
    crate::common::register_token_user_in(&app, "user:clerk", &["clerk", "admin"]).await;
    let committed = commit(&app, &clerk, id(&check)).await;
    assert_eq!(committed["result"]["data"]["updated"], 1, "{committed}");
    assert_eq!(status_and_note(&app, "W-1").await, ("paid".to_owned(), None));

    // A note it could write at the check is still sent after a demotion, and the kernel denies
    // the row.
    let file = b"number,status,note\nW-1,shipped,from the file\n";
    let check = checked(&app, &clerk, "orders.csv", file, json!({ "mode": "update" })).await;
    assert_eq!(check["result"]["data"]["columns"], json!(["status", "note"]), "{check}");
    crate::common::register_token_user_in(&app, "user:clerk", &["clerk"]).await;
    let committed = commit(&app, &clerk, id(&check)).await;
    let summary = &committed["result"]["data"];
    assert_eq!(
        (
            summary["updated"].clone(),
            summary["rejected"].clone(),
            summary["denied"].clone()
        ),
        (json!(0), json!(1), json!(1)),
        "{summary}"
    );
    assert_eq!(
        crate::m39_fixtures::audits(&app, "resource.updated", Some("denied")).await,
        1
    );
    assert_eq!(status_and_note(&app, "W-1").await, ("paid".to_owned(), None));
}
