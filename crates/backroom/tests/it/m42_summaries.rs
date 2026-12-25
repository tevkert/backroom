//! Column summaries: one aggregate over every row the list selects, on `/count?with=summaries`,
//! the list's `with=summaries` and MCP `summaries: true`, only over an exact total, and only for
//! the columns the reader reads.

use crate::m42_fixtures as fx;

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const LATE: &str = "2026-12-10T10:30:00Z";

fn late() -> Application {
    fx::app_at(LATE)
}

async fn seed(app: &Application) {
    fx::purchases(
        app,
        vec![
            fx::row("a")
                .set("total", "10.25")
                .set("budget", "9.00")
                .set("qty", 3_i64)
                .set("weight", 1.5)
                .set("risk", 2_i64)
                .set("customer_id", 1_i64),
            fx::row("b")
                .set("total", "0.75")
                .set("qty", 8_i64)
                .set("weight", 2.5)
                .set("risk", 5_i64)
                .set("status", "paid"),
            fx::row("c")
                .set("total", "4.00")
                .set("budget", "1.00")
                .set("qty", 1_i64),
        ],
    )
    .await;
}

#[laravel::test(app = late)]
async fn summaries_cover_every_listed_row(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    let counted = fx::get(&app, &admin, "/resources/purchases/count?with=summaries").await;
    let summaries = &counted["summaries"];
    assert_eq!(summaries["total"]["op"], "sum");
    assert_eq!(fx::decimal(&summaries["total"]["value"]), "15", "{counted}");
    assert_eq!(summaries["budget"], json!({ "op": "count", "value": 2 }));
    assert_eq!(summaries["qty"], json!({ "op": "max", "value": 8 }));
    assert_eq!(summaries["weight"], json!({ "op": "avg", "value": 2.0 }));
    assert_eq!(summaries["risk"], json!({ "op": "sum", "value": 7 }));
    // Without asking, none.
    let plain = fx::get(&app, &admin, "/resources/purchases/count").await;
    assert!(plain.get("summaries").is_none(), "{plain}");
    // Narrowed by the list's filter.
    let paid = fx::get(
        &app,
        &admin,
        "/resources/purchases/count?with=summaries&filter[status][eq]=paid",
    )
    .await;
    assert_eq!(fx::decimal(&paid["summaries"]["total"]["value"]), "0.75");
    assert_eq!(paid["summaries"]["budget"]["value"], 0);
    // Over no rows: sums are 0, the rest empty.
    let none = fx::get(
        &app,
        &admin,
        "/resources/purchases/count?with=summaries&filter[status][eq]=shipped",
    )
    .await;
    assert_eq!(fx::decimal(&none["summaries"]["total"]["value"]), "0", "{none}");
    assert_eq!(none["summaries"]["qty"]["value"], Value::Null);
    assert_eq!(none["summaries"]["weight"]["value"], Value::Null);
}

#[laravel::test(app = late)]
async fn decimal_sums_stay_exact(app: Application) {
    // A thousand dimes, whose float sum drifts from 100.
    let rows = (0..1000)
        .map(|_| laravel::db::Values::new().set("amount", "0.10"))
        .collect();
    fx::insert(&app, "m42_amounts", rows).await;
    let admin = fx::admin(&app).await;
    let counted = fx::get(&app, &admin, "/resources/amounts/count?with=summaries").await;
    assert_eq!(
        fx::decimal(&counted["summaries"]["amount"]["value"]),
        "100",
        "{counted}"
    );
    // A cent beside a hundred trillion: 17 significant digits, more than a float holds.
    let rows = ["100000000000000.00", "0.01"]
        .into_iter()
        .map(|amount| laravel::db::Values::new().set("amount", amount))
        .collect();
    fx::insert(&app, "m42_amounts", rows).await;
    let counted = fx::get(&app, &admin, "/resources/amounts/count?with=summaries").await;
    assert_eq!(
        fx::decimal(&counted["summaries"]["amount"]["value"]),
        "100000000000100.01",
        "{counted}"
    );
}

async fn count_statements(app: &Application, summaries: bool) -> usize {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let (statements, counted) = fx::statements(app, async move || {
        let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
        let mut request = ListRequest::default();
        request.with_summaries = summaries;
        enforce::list_count(&runtime, &ctx, "purchases", request).await
    })
    .await;
    let counted = counted.expect("counted");
    assert_eq!(counted.summaries.is_some(), summaries);
    statements
}

#[laravel::test(app = late)]
async fn summaries_cost_one_query(app: Application) {
    seed(&app).await;
    // An exact decimal sum on SQLite reads the rows in a second statement.
    let extra = if crate::common::driver() == laravel::db::Driver::Sqlite {
        2
    } else {
        1
    };
    assert_eq!(
        count_statements(&app, true).await,
        count_statements(&app, false).await + extra
    );
}

#[laravel::test(app = late)]
async fn summaries_need_an_exact_total(app: Application) {
    let rows = (0..6)
        .map(|index| fx::row(&format!("c{index}")).set("total", "1.00"))
        .collect();
    fx::purchases(&app, rows).await;
    let admin = fx::admin(&app).await;
    let capped = fx::get(&app, &admin, "/resources/cappeds/count?with=summaries").await;
    assert_eq!(capped["exact"], false);
    assert_eq!(capped["summaries"], json!({}), "{capped}");
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let count = |summaries: bool| {
        let runtime = runtime.clone();
        async move || {
            let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
            let mut request = ListRequest::default();
            request.with_summaries = summaries;
            enforce::list_count(&runtime, &ctx, "cappeds", request).await
        }
    };
    let (with, _) = fx::statements(&app, count(true)).await;
    let (without, _) = fx::statements(&app, count(false)).await;
    assert_eq!(with, without, "no aggregate runs over a capped total");
    app.scope(async || {
        laravel::db::table("m42_orders")
            .filter(laravel::db::col("title").eq("c5"))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    let exact = fx::get(&app, &admin, "/resources/cappeds/count?with=summaries").await;
    assert_eq!(fx::decimal(&exact["summaries"]["total"]["value"]), "5", "{exact}");
    // A list that doesn't count can't tell its total is exact.
    let listed = fx::get(&app, &admin, "/resources/purchases?with=summaries&count=false").await;
    assert_eq!(listed["summaries"], json!({}), "{listed}");
    // A grouped list counts whatever it asked: its total is exact, so are its footers.
    let grouped = fx::get(
        &app,
        &admin,
        "/resources/purchases?group_by=status&with=summaries&count=false",
    )
    .await;
    assert_eq!(grouped["total_exact"], true, "{grouped}");
    let counted = fx::get(&app, &admin, "/resources/purchases/count?with=summaries").await;
    assert_ne!(grouped["summaries"], json!({}), "{grouped}");
    assert_eq!(grouped["summaries"], counted["summaries"], "{grouped}");
}

#[laravel::test(app = late)]
async fn summaries_follow_what_the_reader_reads(app: Application) {
    seed(&app).await;
    let member = fx::member(&app).await;
    let counted = fx::get(&app, &member, "/resources/purchases/count?with=summaries").await;
    assert!(counted["summaries"].get("risk").is_none(), "{counted}");
    assert!(counted["summaries"].get("total").is_some());
    // Nor does the manifest mark it for them.
    let schema = fx::get(&app, &member, "/schema").await;
    let purchases = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "purchases")
        .expect("purchases");
    let hint = |name: &str| {
        purchases["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .map(|field| field["x-admin"]["summary"].clone())
    };
    assert_eq!(hint("total"), Some(json!("sum")));
    assert_eq!(hint("risk"), None, "an unreadable field isn't in the manifest");
    // A scoped reader's totals cover only their rows.
    let scoped = fx::scoped(&app).await;
    let mine = fx::get(&app, &scoped, "/resources/purchases/count?with=summaries").await;
    assert_eq!(fx::decimal(&mine["summaries"]["total"]["value"]), "10.25", "{mine}");
    // `fields=` names the columns summarized.
    let admin = fx::admin(&app).await;
    let some = fx::get(&app, &admin, "/resources/purchases/count?with=summaries&fields=qty").await;
    let names: Vec<&String> = some["summaries"].as_object().expect("summaries").keys().collect();
    assert_eq!(names, ["qty"], "{some}");
}

#[laravel::test(app = late)]
async fn every_surface_answers_the_same_totals(app: Application) {
    seed(&app).await;
    let bot = fx::bot(&app).await;
    let counted = fx::get(&app, &bot, "/resources/purchases/count?with=summaries").await;
    let listed = fx::get(&app, &bot, "/resources/purchases?with=summaries").await;
    assert_eq!(listed["summaries"], counted["summaries"], "{listed}");
    let mcp = crate::common::mcp_call(&app, &bot, "purchases_list", json!({ "summaries": true })).await;
    assert_eq!(mcp["summaries"], counted["summaries"], "{mcp}");
    // Group summaries equal each group's own totals.
    let grouped = fx::get(&app, &bot, "/resources/purchases?group_by=status").await;
    for group in grouped["groups"]["items"].as_array().expect("groups") {
        let status = group["key"].as_str().expect("status");
        let own = fx::get(
            &app,
            &bot,
            &format!("/resources/purchases/count?with=summaries&filter[status][eq]={status}"),
        )
        .await;
        assert_eq!(group["summaries"], own["summaries"], "{status}");
        assert_eq!(group["count"], own["total"], "{status}");
    }
}
