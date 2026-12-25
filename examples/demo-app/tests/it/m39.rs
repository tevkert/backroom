//! The demo's import: `fixtures/orders.csv` checked, then committed through the HTTP API, ending
//! with one digest notice for the import's orders.

use backroom::Token;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

fn seeded() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn post(app: &Application, raw: &str, path: &str, body: Value) -> (u16, Value) {
    let response = app.post(format!("{API}{path}")).token(raw).json(body).await;
    (response.status().as_u16(), response.json())
}

async fn get(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

/// `fixtures/orders.csv`, written for a fresh demo database, with its products `1`–`3` mapped to
/// the seeded products' ids (a database server's ids keep counting across tests).
async fn sample(app: &Application) -> String {
    let ids: Vec<i64> = app
        .scope(async || {
            laravel::db::table("products")
                .order_by("id")
                .limit(3)
                .pluck::<i64>("id")
                .await
        })
        .await
        .expect("the seeded products");
    include_str!("../../fixtures/orders.csv")
        .lines()
        .enumerate()
        .map(|(at, line)| {
            let mut cells: Vec<String> = line.split(',').map(str::to_owned).collect();
            if at > 0 {
                let n: usize = cells[1].parse().expect("a product number");
                cells[1] = ids[n - 1].to_string();
            }
            cells.join(",") + "\n"
        })
        .collect()
}

#[laravel::test(app = seeded)]
async fn the_sample_file_imports_with_one_digest(app: Application) {
    let ada = mint(&app, Token::human(1).role("admin")).await;
    let csv = sample(&app).await;
    let token = crate::m29::upload(&app, &ada, "orders", "@import_check.file", "orders.csv", csv.as_bytes()).await;
    let (status, receipt) = post(
        &app,
        &ada,
        "/resources/orders/actions/@import_check",
        json!({ "input": { "file": { "upload": token }, "mode": "upsert" } }),
    )
    .await;
    assert_eq!(status, 202, "{receipt}");
    let check = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = get(&app, &ada, &format!("/runs/{check}")).await;
    let report = &run["data"]["result"]["data"];
    assert_eq!(run["data"]["status"], "succeeded", "{run}");
    assert_eq!(
        (&report["would_create"], &report["invalid"]),
        (&json!(3), &json!(1)),
        "{report}"
    );
    assert_eq!(report["sample_errors"][0]["field"], "quantity", "{report}");

    let (status, receipt) = post(
        &app,
        &ada,
        "/resources/orders/actions/@import",
        json!({ "input": { "check": check } }),
    )
    .await;
    assert_eq!(status, 202, "{receipt}");
    let commit = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = get(&app, &ada, &format!("/runs/{commit}")).await;
    let summary = &run["data"]["result"]["data"];
    assert_eq!(run["data"]["status"], "succeeded", "{run}");
    assert_eq!(
        (&summary["created"], &summary["rejected"]),
        (&json!(3), &json!(1)),
        "{summary}"
    );
    assert_eq!(summary["after_import"], "ok", "{summary}");

    // One digest, and no "Large order" notice for an imported row.
    let notices = get(&app, &ada, "/notifications").await;
    let titles: Vec<&str> = notices["data"]
        .as_array()
        .expect("notifications")
        .iter()
        .filter_map(|notice| notice["title"].as_str())
        .collect();
    assert_eq!(
        titles
            .iter()
            .filter(|title| title.starts_with("Imported orders.csv"))
            .count(),
        1,
        "{titles:?}"
    );
    assert!(
        titles.contains(&"Imported orders.csv: 3 orders created, 0 updated"),
        "{titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title.starts_with("Large order")),
        "{titles:?}"
    );

    // Re-importing an order in upsert updates it: `number` is the match column, which a create
    // writes and an update leaves alone.
    let line = csv.lines().nth(1).expect("IMP-1001's line");
    let changed = line.replacen(",2,0,", ",5,0,", 1);
    assert_ne!(changed, line);
    let again = format!("{}\n{changed}\n", csv.lines().next().expect("the header"));
    let token = crate::m29::upload(
        &app,
        &ada,
        "orders",
        "@import_check.file",
        "again.csv",
        again.as_bytes(),
    )
    .await;
    let (status, receipt) = post(
        &app,
        &ada,
        "/resources/orders/actions/@import_check",
        json!({ "input": { "file": { "upload": token }, "mode": "upsert" } }),
    )
    .await;
    assert_eq!(status, 202, "{receipt}");
    let check = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = get(&app, &ada, &format!("/runs/{check}")).await;
    let report = &run["data"]["result"]["data"];
    assert_eq!(
        (&report["would_update"], &report["would_create"], &report["invalid"]),
        (&json!(1), &json!(0), &json!(0)),
        "{report}"
    );
    let (status, receipt) = post(
        &app,
        &ada,
        "/resources/orders/actions/@import",
        json!({ "input": { "check": check } }),
    )
    .await;
    assert_eq!(status, 202, "{receipt}");
    let commit = receipt["run_id"].as_str().expect("a run").to_owned();
    let run = get(&app, &ada, &format!("/runs/{commit}")).await;
    let summary = &run["data"]["result"]["data"];
    assert_eq!(
        (&summary["updated"], &summary["rejected"]),
        (&json!(1), &json!(0)),
        "{summary}"
    );
    let quantities: Vec<i64> = app
        .scope(async || {
            laravel::db::table("orders")
                .filter(laravel::db::col("number").eq("IMP-1001"))
                .pluck::<i64>("quantity")
                .await
        })
        .await
        .expect("IMP-1001");
    assert_eq!(quantities, vec![5]);
}
