//! Text grouping: exact keys on every database
//! (case, accents and trailing spaces apart), the ranking (value, then bytes, `Null` last at a
//! tie), `top(n)` slots with `Other` for counts and sums, per-bucket remainders, the group cap and
//! the boot refusals.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

mod hits {
    use super::*;

    #[model(table = "m27b_hits")]
    #[derive(Admin)]
    pub struct Hit {
        pub id: i64,
        pub channel: Option<String>,
        pub amount: i64,
        pub at: Timestamp,
        pub meta: Option<serde_json::Value>,
        pub flagged: bool,
    }

    #[backroom::resource]
    impl ModelResource for Hit {
        fn metrics() -> Metrics<Self> {
            metrics![
                Metric::partition("Mix", Hit::channel).top(20),
                Metric::partition("Top three", Hit::channel).top(3),
                Metric::partition("Top one", Hit::channel).top(1),
                Metric::partition("Amounts", Hit::channel).sum_of(Hit::amount).top(3),
                Metric::partition("Averages", Hit::channel).avg_of(Hit::amount).top(2),
                Metric::partition("Distinct", Hit::channel)
                    .distinct_of(Hit::amount)
                    .top(2),
                Metric::count_distinct("Channels", Hit::channel),
                Metric::trend("By channel", Hit::at)
                    .sum_of(Hit::amount)
                    .split_by(Hit::channel)
                    .top(2)
                    .ranges([Range::Days(3)]),
                Metric::trend("Average by channel", Hit::at)
                    .avg_of(Hit::amount)
                    .split_by(Hit::channel)
                    .top(2)
                    .ranges([Range::Days(3)]),
                Metric::trend("Lone", Hit::at)
                    .split_by(Hit::channel)
                    .top(1)
                    .ranges([Range::Days(3)]),
                // A bool split's distinct total, and hourly splits' axis.
                Metric::trend("Distinct by flag", Hit::at)
                    .distinct_of(Hit::channel)
                    .split_by(Hit::flagged)
                    .ranges([Range::Days(3)]),
                Metric::trend("Hourly by flag", Hit::at)
                    .hourly()
                    .split_by(Hit::flagged)
                    .ranges([Range::Days(2)]),
                Metric::trend("Hourly by channel", Hit::at)
                    .hourly()
                    .split_by(Hit::channel)
                    .top(2)
                    .ranges([Range::Days(2)]),
            ]
        }
    }
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn app() -> (Application, String) {
    let app = common::configure_with(common::panel().discover(concat!(module_path!(), "::hits"))).create();
    app.travel_to("2026-03-10T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    (app, admin)
}

/// Rows of `(channel, amount, at)`.
async fn seed(app: &Application, rows: &[(Option<&str>, i64, &str)]) {
    let rows: Vec<Values> = rows
        .iter()
        .map(|(channel, amount, at)| {
            Values::new()
                .set("channel", channel.map(str::to_owned))
                .set("amount", *amount)
                .set("at", at.parse::<Timestamp>().expect("timestamp"))
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_hits", rows).await)
        .await
        .expect("seed");
}

/// The metric `name`'s item envelope over `range` (empty for the default).
async fn metric(app: &Application, admin: &str, name: &str, range: &str) -> Value {
    let response = app
        .get(format!("{API}/metrics/hits/{name}?range={range}"))
        .token(admin)
        .await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{name}: {body}");
    body["data"].clone()
}

/// A chart's `(categories, first series' values, total)`.
fn chart(item: &Value) -> (Vec<String>, Vec<Value>, Value) {
    let data = &item["data"];
    let categories = data["categories"]
        .as_array()
        .unwrap_or_else(|| panic!("categories: {item}"))
        .iter()
        .map(|c| c.as_str().expect("text").to_owned())
        .collect();
    (
        categories,
        data["series"][0]["values"].as_array().expect("values").clone(),
        data["total"].clone(),
    )
}

fn hits(channel: Option<&'static str>, count: usize) -> Vec<(Option<&'static str>, i64, &'static str)> {
    vec![(channel, 1, "2026-03-09T12:00:00Z"); count]
}

/// Case, accents and a trailing space are distinct keys, on MySQL too (its exact collation).
#[laravel::test]
async fn spellings_that_differ_by_case_accent_or_space_are_apart() {
    let (app, admin) = app().await;
    let mut rows = Vec::new();
    for (channel, count) in [("Foo", 2), ("foo", 2), ("föo", 2), ("a", 1), ("a ", 1)] {
        rows.extend(hits(Some(channel), count));
    }
    seed(&app, &rows).await;
    let (labels, values, total) = chart(&metric(&app, &admin, "mix", "").await);
    // Value descending, then bytes: `F` (0x46) < `f` (0x66); `foo` < `föo`; `a` < `a `.
    assert_eq!(labels, ["Foo", "foo", "föo", "a", "a "]);
    assert_eq!(values, [json!(2), json!(2), json!(2), json!(1), json!(1)]);
    assert_eq!(total, json!(8));
    let distinct = metric(&app, &admin, "channels", "").await;
    assert_eq!(distinct["data"]["value"], 5, "{distinct}");
}

/// `top(3)` with a remainder shows two keys and `Other`; a value spelled "Other" stays a key.
#[laravel::test]
async fn other_takes_a_slot_beside_a_value_spelled_other() {
    let (app, admin) = app().await;
    let mut rows = Vec::new();
    for (channel, count) in [("Other", 5), ("web", 4), ("mail", 2), ("ads", 1)] {
        rows.extend(hits(Some(channel), count));
    }
    seed(&app, &rows).await;
    let item = metric(&app, &admin, "top_three", "").await;
    let (labels, values, total) = chart(&item);
    assert_eq!(labels, ["Other", "web", "Other"], "{item}");
    assert_eq!(values, [json!(5), json!(4), json!(3)]);
    assert_eq!(total, json!(12));
    assert_eq!(item["data"]["chart"], "donut", "{item}");
}

/// The null group ranks like any key, after the values at an equal metric.
#[laravel::test]
async fn the_null_group_ranks_in_and_out_of_the_top() {
    let (app, admin) = app().await;
    let mut rows = hits(None, 3);
    rows.extend(hits(Some("web"), 3));
    rows.extend(hits(Some("mail"), 1));
    rows.extend(hits(Some("ads"), 1));
    seed(&app, &rows).await;
    let (labels, values, _) = chart(&metric(&app, &admin, "top_three", "").await);
    assert_eq!(labels, ["web", "Empty", "Other"], "Null after web at 3");
    assert_eq!(values, [json!(3), json!(3), json!(2)]);

    // Out of the top: three named groups above it.
    let (app, admin) = app_again().await;
    let mut rows = hits(Some("web"), 4);
    rows.extend(hits(Some("mail"), 3));
    rows.extend(hits(Some("ads"), 2));
    rows.extend(hits(None, 1));
    seed(&app, &rows).await;
    let (labels, values, _) = chart(&metric(&app, &admin, "top_three", "").await);
    assert_eq!(labels, ["web", "mail", "Other"]);
    assert_eq!(
        values,
        [json!(4), json!(3), json!(3)],
        "Other: ads 2 and the null group's 1"
    );
}

async fn app_again() -> (Application, String) {
    app().await
}

/// `top(1)` with a remainder is all `Other` (no `IN ()`); a top made only of `Null` splits by it.
#[laravel::test]
async fn top_one_and_a_null_only_ranking() {
    let (app, admin) = app().await;
    let mut rows = hits(Some("web"), 2);
    rows.extend(hits(Some("mail"), 1));
    seed(&app, &rows).await;
    let (labels, values, total) = chart(&metric(&app, &admin, "top_one", "").await);
    assert_eq!(labels, ["Other"]);
    assert_eq!(values, [json!(3)]);
    assert_eq!(total, json!(3));
    // The trend with `top(1)`: one series, the remainder per bucket.
    let item = metric(&app, &admin, "lone", "3d").await;
    let series = item["data"]["series"].as_array().expect("series").clone();
    assert_eq!(series.len(), 1, "{item}");
    assert_eq!(series[0]["key"], "other");
    assert_eq!(series[0]["values"], json!([0, 3, 0]), "{item}");

    // The null group is the only one shown (`top(2)` keeps one slot for `Other` on a sum), so
    // the split has no keys and reads `by IS NULL` (review: two values, so `Other` is needed).
    let (app, admin) = app_again().await;
    let mut rows = hits(None, 2);
    rows.extend(hits(Some("web"), 1));
    rows.extend(hits(Some("mail"), 1));
    seed(&app, &rows).await;
    let item = metric(&app, &admin, "by_channel", "3d").await;
    let keys: Vec<&str> = item["data"]["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(|series| series["key"].as_str().expect("key"))
        .collect();
    assert_eq!(keys, ["empty", "other"], "{item}");
    assert_eq!(item["data"]["series"][0]["values"], json!([0, 2, 0]));
    assert_eq!(item["data"]["series"][1]["values"], json!([0, 2, 0]));
}

/// Sums: `Other` per bucket is that bucket's exact remainder, even where the remainders cancel
/// over the window; the total adds every series.
#[laravel::test]
async fn per_bucket_remainders_survive_a_window_that_cancels() {
    let (app, admin) = app().await;
    seed(
        &app,
        &[
            (Some("web"), 100, "2026-03-08T12:00:00Z"),
            (Some("mail"), 50, "2026-03-09T12:00:00Z"),
            (Some("plus"), 5, "2026-03-08T12:00:00Z"),
            (Some("minus"), -5, "2026-03-09T12:00:00Z"),
        ],
    )
    .await;
    let item = metric(&app, &admin, "by_channel", "3d").await;
    let data = &item["data"];
    assert_eq!(
        data["categories"],
        json!(["2026-03-08", "2026-03-09", "2026-03-10"]),
        "{item}"
    );
    let series: Vec<(String, Value)> = data["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(|series| {
            (
                series["key"].as_str().expect("key").to_owned(),
                series["values"].clone(),
            )
        })
        .collect();
    assert_eq!(
        series,
        [
            ("v:web".to_owned(), json!([100, 0, 0])),
            ("other".to_owned(), json!([5, 45, 0])),
        ],
        "top(2): web and Other (mail 50, plus 5, minus -5)"
    );
    assert_eq!(data["total"], json!(150));
    assert_eq!(data["stacked"], true);
}

/// Averages and distinct counts show `n` keys and no `Other`.
#[laravel::test]
async fn averages_and_distinct_counts_have_no_other() {
    let (app, admin) = app().await;
    seed(
        &app,
        &[
            (Some("web"), 10, "2026-03-09T12:00:00Z"),
            (Some("web"), 20, "2026-03-09T12:00:00Z"),
            (Some("mail"), 40, "2026-03-09T12:00:00Z"),
            (Some("ads"), 1, "2026-03-09T12:00:00Z"),
        ],
    )
    .await;
    let item = metric(&app, &admin, "averages", "").await;
    let (labels, values, total) = chart(&item);
    assert_eq!(labels, ["mail", "web"], "{item}");
    assert_eq!(values, [json!(40.0), json!(15.0)]);
    assert_eq!(total, Value::Null, "an average has no total");

    let item = metric(&app, &admin, "distinct", "").await;
    let (labels, values, total) = chart(&item);
    assert_eq!(labels, ["web", "ads"], "{item}");
    assert_eq!(values, [json!(2), json!(1)]);
    assert_eq!(total, json!(4), "the window's own distinct count");

    let item = metric(&app, &admin, "average_by_channel", "3d").await;
    let keys: Vec<&str> = item["data"]["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(|series| series["key"].as_str().expect("key"))
        .collect();
    assert_eq!(keys, ["v:mail", "v:web"], "{item}");
    assert_eq!(item["data"]["total"], Value::Null);
}

/// More groups than the cap is an item error naming the column.
#[laravel::test]
async fn too_many_groups_is_an_item_error() {
    let (app, admin) = app().await;
    let mut rows = hits(Some("a"), 1);
    rows.extend(hits(Some("b"), 1));
    rows.extend(hits(Some("c"), 1));
    seed(&app, &rows).await;
    let _caps = backroom::testing::lower_group_caps(2, 200_000);
    let response = app.get(format!("{API}/metrics/hits/mix?range=")).token(&admin).await;
    let body = response.json();
    assert_eq!(body["error"]["key"], "metric.too_many_groups", "{body}");
    assert_eq!(
        body["error"]["params"],
        json!({ "column": "channel", "max": 2 }),
        "{body}"
    );
}

/// Inspect names the panel's clock and what each metric computes.
#[laravel::test]
async fn inspect_names_the_clock_and_each_metric_kind() {
    let (app, _) = app().await;
    let run = app
        .command("backroom:inspect hits --kind human --role admin --json")
        .await;
    run.assert_successful();
    let report: Value = serde_json::from_str(run.output().trim()).expect("JSON");
    assert_eq!(report["timezone"], "UTC", "{report}");
    let metric = |name: &str| {
        report["metrics"]
            .as_array()
            .expect("metrics")
            .iter()
            .find(|metric| metric["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {report}"))
    };
    let hourly = metric("hourly_by_channel");
    assert_eq!(hourly["bucket"], "hour", "{hourly}");
    assert_eq!(hourly["split"], "channel", "{hourly}");
    assert_eq!(hourly["top"], 2, "{hourly}");
    assert_eq!(metric("channels")["op"], "count_distinct");
    assert!(metric("mix")["bucket"].is_null());
    let text = app.command("backroom:inspect hits --kind human --role admin").await;
    text.assert_successful();
    let out = text.output();
    assert!(out.contains("panel clock UTC"), "{out}");
    assert!(out.contains("count; hourly; split by channel top 2"), "{out}");
    assert!(out.contains("count_distinct(channel)"), "{out}");
    assert!(out.contains("count; by channel top 20"), "{out}");
}

// --- boot ----------------------------------------------------------------------------------------

mod bad {
    use super::*;

    #[model(table = "m27b_hits")]
    #[derive(Admin)]
    pub struct Bad {
        pub id: i64,
        pub channel: Option<String>,
        pub amount: i64,
        pub at: Timestamp,
        pub meta: Option<serde_json::Value>,
    }

    pub static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[backroom::resource]
    impl ModelResource for Bad {
        fn metrics() -> Metrics<Self> {
            match CASE.load(std::sync::atomic::Ordering::SeqCst) {
                0 => metrics![Metric::partition("No top", Bad::channel)],
                1 => metrics![Metric::partition("Too many", Bad::channel).top(21)],
                2 => metrics![
                    Metric::trend("Wide split", Bad::at)
                        .split_by(Bad::channel)
                        .top(9)
                        .ranges([Range::Days(7)])
                ],
                3 => metrics![Metric::partition("Zero", Bad::channel).top(0)],
                4 => metrics![
                    Metric::trend("No top split", Bad::at)
                        .split_by(Bad::channel)
                        .ranges([Range::Days(7)])
                ],
                5 => metrics![Metric::partition("Json", Bad::meta)],
                _ => metrics![Metric::partition("Fine", Bad::channel).top(20)],
            }
        }
    }
}

use bad::CASE;

#[laravel::test]
async fn text_columns_need_a_top_within_bounds_at_boot() {
    for (case, expected) in [
        (0, "is text, so give `.top(n)` (1 to 20)"),
        (1, "`.top(n)` takes 1 to 20 for the text column `channel`"),
        (2, "`.top(n)` takes 1 to 8 for the text column `channel`"),
        (3, "`.top(n)` takes 1 to 20 for the text column `channel`"),
        (4, "is text, so give `.top(n)` (1 to 8)"),
        (5, "is stored as JSON, so it can't split or partition"),
    ] {
        CASE.store(case, std::sync::atomic::Ordering::SeqCst);
        let error = boot().await.expect_err("refused");
        assert!(error.contains(expected), "case {case}: {error}");
    }
    CASE.store(99, std::sync::atomic::Ordering::SeqCst);
    boot().await.expect("a text partition with top(20) boots");
}

async fn boot() -> Result<(), String> {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("m27b-groups")
                    .admin_roles(["admin"])
                    .discover(concat!(module_path!(), "::bad")),
            );
        })
        .create()
        .boot()
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// One channel seen with and without the flag is one distinct channel over the window.
#[laravel::test]
async fn a_bool_splits_distinct_total_counts_each_value_once() {
    let (app, admin) = app().await;
    let rows: Vec<Values> = [("web", true), ("web", false), ("app", false)]
        .iter()
        .map(|(channel, flagged)| {
            Values::new()
                .set("channel", (*channel).to_owned())
                .set("amount", 1_i64)
                .set("at", "2026-03-09T12:00:00Z".parse::<Timestamp>().expect("timestamp"))
                .set("flagged", *flagged)
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_hits", rows).await)
        .await
        .expect("seed");
    let item = metric(&app, &admin, "distinct_by_flag", "3d").await;
    let series: Vec<Value> = item["data"]["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(|series| series["values"][1].clone())
        .collect();
    assert_eq!(series, [json!(1), json!(2)], "yes: web; no: web and app: {item}");
    assert_eq!(item["data"]["total"], json!(2), "web and app: {item}");
}

/// Hourly splits plot instants, and an empty window is a valid empty chart.
#[laravel::test]
async fn hourly_splits_are_instants_and_empty_splits_are_charts() {
    let (app, admin) = app().await;
    for name in ["hourly_by_flag", "hourly_by_channel"] {
        let item = metric(&app, &admin, name, "2d").await;
        assert_eq!(item["data"]["x"]["type"], "instant", "{name}: {item}");
        assert_eq!(
            item["data"]["categories"].as_array().map(Vec::len),
            Some(48),
            "{name}: {item}"
        );
    }
    // Nothing in the window: one series of zeros, not an error.
    for (name, range) in [("lone", "3d"), ("by_channel", "3d"), ("hourly_by_channel", "2d")] {
        let item = metric(&app, &admin, name, range).await;
        assert!(item.get("error").is_none(), "{name}: {item}");
        assert_eq!(
            item["data"]["series"].as_array().map(Vec::len),
            Some(1),
            "{name}: {item}"
        );
    }
}
