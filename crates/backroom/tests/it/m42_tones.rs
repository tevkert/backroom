//! Row tones: the first matching rule tints a row, in memory, with no extra query; a rule reading
//! a column the reader can't read doesn't apply for them; a tone marks exactly the rows the view
//! with the same clause lists; labels arrive in the reader's language on every surface.

use crate::m42_fixtures::{self as fx, API};

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// 23:30 on 10 December in Auckland.
const LATE: &str = "2026-12-10T10:30:00Z";

fn late() -> Application {
    fx::app_at(LATE)
}

fn late_russian() -> Application {
    let app = fx::russian_app();
    app.travel_to(LATE.parse::<laravel::time::Timestamp>().expect("time"));
    app
}

fn tone(body: &Value, id: i64) -> Value {
    body["tones"].get(id.to_string()).cloned().unwrap_or(Value::Null)
}

#[laravel::test(app = late)]
async fn the_first_matching_rule_tints_a_row(app: Application) {
    let ids = fx::purchases(
        &app,
        vec![
            fx::row("Risky shipped").set("risk", 7_i64).set("status", "shipped"),
            fx::row("Shipped").set("status", "shipped").set("paid", true),
            fx::row("Overdue").set("placed_on", "2026-12-09"),
            fx::row("Over budget")
                .set("total", "10.00")
                .set("budget", "5.00")
                .set("paid", true),
            fx::row("Plain").set("paid", true),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/purchases?per_page=50").await;
    assert_eq!(tone(&body, ids[0]), json!({ "tone": "critical", "label": "High risk" }));
    assert_eq!(tone(&body, ids[1]), json!({ "tone": "positive", "label": "Shipped" }));
    assert_eq!(tone(&body, ids[2]), json!({ "tone": "warning", "label": "Overdue" }));
    assert_eq!(tone(&body, ids[3]), json!({ "tone": "info", "label": "Over budget" }));
    assert_eq!(tone(&body, ids[4]), Value::Null, "a row no rule matches is absent");
    assert_eq!(body["tones"].as_object().map(serde_json::Map::len), Some(4));
    // A page no rule matches leaves `tones` out.
    let plain = fx::get(&app, &admin, "/resources/purchases?q=Plain").await;
    assert!(plain.get("tones").is_none(), "{plain}");
}

async fn page_statements(app: &Application, title: &'static str) -> usize {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let (count, page) = fx::statements(app, async move || {
        let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
        let mut request = ListRequest::default();
        request.per_page = Some(25);
        request.search = Some(title.to_owned());
        enforce::list(&runtime, &ctx, "purchases", request).await
    })
    .await;
    let page = page.expect("listed");
    assert_eq!(page.page.data.len(), 25);
    count
}

#[laravel::test(app = late)]
async fn tones_cost_no_query(app: Application) {
    let mut rows = Vec::new();
    for index in 0..25 {
        rows.push(
            fx::row(&format!("toned {index}"))
                .set("status", "shipped")
                .set("risk", 9_i64),
        );
        rows.push(fx::row(&format!("plain {index}")).set("paid", true));
    }
    fx::purchases(&app, rows).await;
    let toned = page_statements(&app, "toned").await;
    let plain = page_statements(&app, "plain").await;
    assert_eq!(
        toned, plain,
        "a page whose every row is toned costs what an untoned page does"
    );
}

#[laravel::test(app = late)]
async fn a_rule_reading_a_hidden_column_never_applies(app: Application) {
    let ids = fx::purchases(
        &app,
        vec![
            fx::row("Both")
                .set("risk", 9_i64)
                .set("status", "shipped")
                .set("paid", true),
            fx::row("Hidden only").set("risk", 9_i64).set("paid", true),
            fx::row("Neither").set("paid", true),
            fx::row("Risk over quantity")
                .set("risk", 3_i64)
                .set("qty", 1_i64)
                .set("paid", true),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    let member = fx::member(&app).await;
    let bot = fx::bot(&app).await;
    let full = fx::get(&app, &admin, "/resources/purchases").await;
    assert_eq!(tone(&full, ids[0])["label"], "High risk");
    assert_eq!(tone(&full, ids[1])["label"], "High risk");
    assert_eq!(tone(&full, ids[3])["label"], "Risk over quantity");
    for token in [&member, &bot] {
        let body = fx::get(&app, token, "/resources/purchases").await;
        // The next rule a reader may use decides; the hidden one says nothing.
        assert_eq!(tone(&body, ids[0])["label"], "Shipped", "{body}");
        assert_eq!(tone(&body, ids[1]), Value::Null, "{body}");
        assert_eq!(tone(&body, ids[2]), Value::Null, "{body}");
        // A rule comparing a readable column with a hidden one is out of reach too.
        assert_eq!(tone(&body, ids[3]), Value::Null, "{body}");
    }
    // A reader who can't read the key can't tell the rows apart: no tones at all.
    let shipped = fx::get(&app, &admin, "/resources/ledgers").await;
    assert_eq!(tone(&shipped, ids[0])["label"], "Shipped", "{shipped}");
    for token in [&member, &bot] {
        let body = fx::get(&app, token, "/resources/ledgers").await;
        assert!(body.get("tones").is_none(), "{body}");
    }
    // Whatever the hidden column holds, the reader's reply doesn't move.
    let before = app
        .get(format!("{API}/resources/purchases"))
        .token(&member)
        .await
        .text();
    for title in ["Hidden only", "Risk over quantity"] {
        app.scope(async || {
            laravel::db::table("m42_orders")
                .filter(laravel::db::col("title").eq(title))
                .update(laravel::db::Values::new().set("risk", laravel::db::Value::BigInteger(None)))
                .await
        })
        .await
        .expect("updated");
    }
    let after = app
        .get(format!("{API}/resources/purchases"))
        .token(&member)
        .await
        .text();
    assert_eq!(before, after);
}

/// The labels a view lists, by title.
async fn listed(app: &Application, token: &str, view: &str) -> Vec<String> {
    fx::sorted_titles(&fx::get(app, token, &format!("/resources/purchases?view={view}&per_page=100")).await)
}

#[laravel::test(app = late)]
async fn a_tone_marks_exactly_the_rows_its_view_lists(app: Application) {
    fx::purchases(
        &app,
        vec![
            // Relative days on the panel's clock: the 10th is today in Auckland.
            fx::row("yesterday unpaid").set("placed_on", "2026-12-09"),
            fx::row("yesterday paid")
                .set("placed_on", "2026-12-09")
                .set("paid", true),
            fx::row("today unpaid").set("placed_on", "2026-12-10"),
            fx::row("no day").set("paid", false),
            // Decimals by value, whatever their scale.
            fx::row("same value")
                .set("total", "10.50")
                .set("budget", "10.5")
                .set("paid", true),
            fx::row("one cent over")
                .set("total", "10.51")
                .set("budget", "10.50")
                .set("paid", true),
            fx::row("ten over nine")
                .set("total", "10.00")
                .set("budget", "9.99")
                .set("paid", true),
            fx::row("no budget").set("total", "10.00").set("paid", true),
            fx::row("under")
                .set("total", "1.00")
                .set("budget", "100.00")
                .set("paid", true),
            fx::row("risky").set("risk", 5_i64).set("paid", true),
            fx::row("almost risky").set("risk", 4_i64).set("paid", true),
            fx::row("shipped").set("status", "shipped").set("paid", true),
            fx::row("paid status").set("status", "paid").set("paid", true),
            // A comparison with an empty side matches nothing, `col_ne` included.
            fx::row("off cap").set("qty", 2_i64).set("cap", 3_i64).set("paid", true),
            fx::row("at cap").set("qty", 3_i64).set("cap", 3_i64).set("paid", true),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/purchases?per_page=100").await;
    let rules = [
        ("high_risk", "High risk"),
        ("overdue", "Overdue"),
        ("over_budget", "Over budget"),
        ("shipped", "Shipped"),
        ("not_cap", "Off cap"),
        ("risk_over_qty", "Risk over quantity"),
    ];
    let mut views = Vec::new();
    for (view, label) in rules {
        views.push((listed(&app, &admin, view).await, label));
    }
    for row in body["data"].as_array().expect("rows") {
        let title = row["title"].as_str().expect("title");
        let expected = views
            .iter()
            .find(|(titles, _)| titles.iter().any(|listed| listed == title))
            .map(|(_, label)| *label);
        let got = body["tones"]
            .get(row["id"].to_string())
            .map(|tone| tone["label"].as_str().expect("label"));
        assert_eq!(got, expected, "{title}");
    }
    // The fixture exercises each rule.
    assert_eq!(views[1].0, ["yesterday unpaid"]);
    assert_eq!(views[2].0, ["one cent over", "ten over nine"]);
    assert_eq!(views[4].0, ["off cap"]);
}

#[laravel::test(app = late)]
async fn tabs_mcp_and_rust_callers_carry_tones(app: Application) {
    let buyer = fx::buyers(&app, &["Ann"]).await[0];
    let ids = fx::purchases(
        &app,
        vec![fx::row("Shipped").set("status", "shipped").set("customer_id", buyer)],
    )
    .await;
    let admin = fx::admin(&app).await;
    let tab = fx::get(
        &app,
        &admin,
        &format!("/resources/buyers/records/{buyer}/tabs/purchases"),
    )
    .await;
    assert_eq!(tone(&tab, ids[0])["label"], "Shipped", "{tab}");
    // MCP.
    let bot = fx::bot(&app).await;
    let listed = crate::common::mcp_call(&app, &bot, "purchases_list", json!({})).await;
    assert_eq!(tone(&listed, ids[0])["label"], "Shipped", "{listed}");
    // A Rust caller.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let page = app
        .scope(async || {
            let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
            enforce::list(&runtime, &ctx, "purchases", ListRequest::default()).await
        })
        .await
        .expect("listed");
    assert_eq!(page.tones[&ids[0].to_string()].label, "Shipped");
}

/// A label is written in the reader's language: the panel's `app` entry for it, as the panel
/// translates the app's other text. A bearer token reads the English.
#[laravel::test(app = late_russian)]
async fn labels_arrive_in_the_readers_language(app: Application) {
    let ids = fx::purchases(&app, vec![fx::row("Late").set("placed_on", "2026-12-01")]).await;
    let user = crate::common::user(&app, "m42-ru@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", user.id)).await;
    login.assert_ok();
    let session = app
        .get("/admin/api/v2/resources/purchases")
        .with_cookies_from(&login)
        .await;
    session.assert_ok();
    assert_eq!(
        tone(&session.json(), ids[0])["label"],
        "Просрочен",
        "{}",
        session.text()
    );
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/purchases").await;
    assert_eq!(tone(&body, ids[0])["label"], "Overdue", "{body}");
}
