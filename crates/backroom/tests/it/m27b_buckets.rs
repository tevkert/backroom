//! The panel's clock and zoned bucket queries:
//! day, week, month and hour buckets across offset changes, half- and quarter-hour zones, SQLite's
//! fractional seconds, distinct counts per bucket and over the window, and exact decimal sums.

use crate::common;

use backroom::metric::Bucketing;
use backroom::prelude::*;
use backroom::widget::BucketOp;
use laravel::db::Values;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m27b_visits")]
#[derive(Admin)]
pub struct Visit {
    pub id: i64,
    pub visitor: String,
    pub price: Decimal,
    pub at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Visit {
    fn fields(f: &mut Fields<Self>) {
        f.field(Visit::price).currency("EUR");
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::partition("Prices", Visit::visitor).sum_of(Visit::price).top(3),
            Metric::count_distinct("Distinct prices", Visit::price),
            Metric::count_distinct("Visitor goal", Visit::visitor).target(10),
            Metric::<Visit>::count("Visits today")
                .over(Visit::at)
                .ranges([Range::Today]),
            // Header summaries: hours, days, weeks and months, an average, a split.
            Metric::trend("Hourly visits", Visit::at)
                .hourly()
                .ranges([Range::Today])
                .summary((ChartSummary::total(), ChartSummary::avg(), ChartSummary::max())),
            Metric::trend("Hourly so far", Visit::at)
                .hourly()
                .ranges([Range::Today])
                .summary((ChartSummary::avg(), ChartSummary::max()))
                .include_partial(),
            Metric::trend("Daily visits", Visit::at)
                .ranges([Range::Days(7), Range::Today])
                .compare_previous()
                .summary((
                    ChartSummary::total(),
                    ChartSummary::avg(),
                    ChartSummary::max(),
                    ChartSummary::median(),
                )),
            Metric::trend("Weekly revenue", Visit::at)
                .sum_of(Visit::price)
                .weekly()
                .ranges([Range::Days(30)])
                .summary((ChartSummary::total(), ChartSummary::max(), ChartSummary::min())),
            Metric::trend("Monthly revenue", Visit::at)
                .sum_of(Visit::price)
                .monthly()
                .ranges([Range::Days(90)])
                .summary(ChartSummary::min().label("Quietest month")),
            Metric::trend("Average price", Visit::at)
                .avg_of(Visit::price)
                .ranges([Range::Days(7)]),
            Metric::trend("Average price figures", Visit::at)
                .avg_of(Visit::price)
                .ranges([Range::Days(7)])
                .summary((ChartSummary::avg(), ChartSummary::max())),
            Metric::trend("Visits by visitor", Visit::at)
                .split_by(Visit::visitor)
                .top(3)
                .ranges([Range::Days(7)])
                .summary((ChartSummary::total(), ChartSummary::max())),
            Metric::trend("Visits in period", Visit::at)
                .ranges([Range::Days(7)])
                .dates_from("period")
                .on_dashboard()
                .summary((ChartSummary::total(), ChartSummary::max())),
        ]
    }
}

fn period(q: &WidgetQuery) -> backroom::Result<(laravel::time::civil::Date, laravel::time::civil::Date)> {
    q.filters()
        .period("period")
        .ok_or_else(|| BackroomError::invalid("give a period"))
}

macro_rules! bucket_widget {
    ($name:ident, $bucket:expr) => {
        #[backroom::widget(roles("admin"), reads(Visit::at), filters("period"))]
        async fn $name(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
            let buckets = q
                .data::<Visit>(ctx)
                .count_buckets(Visit::at, $bucket, period(&q)?, None)
                .await?;
            Ok(ChartData::bars().buckets("Visits", buckets))
        }
    };
}

bucket_widget!(by_day, Bucketing::Daily);
bucket_widget!(by_week, Bucketing::Weekly);
bucket_widget!(by_month, Bucketing::Monthly);
bucket_widget!(by_hour, Bucketing::Hourly);

/// Distinct visitors per day.
#[backroom::widget(roles("admin"), reads(Visit::at, Visit::visitor), filters("period"))]
async fn visitors(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let buckets = q
        .data::<Visit>(ctx)
        .aggregate_buckets(
            BucketOp::CountDistinct,
            Visit::visitor,
            Visit::at,
            Bucketing::Daily,
            period(&q)?,
            None,
        )
        .await?;
    Ok(ChartData::bars().buckets("Visitors", buckets))
}

/// Revenue per day, a decimal sum.
#[backroom::widget(roles("admin"), reads(Visit::at, Visit::price), filters("period"))]
async fn revenue(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let buckets = q
        .data::<Visit>(ctx)
        .aggregate_buckets(
            BucketOp::Sum,
            Visit::price,
            Visit::at,
            Bucketing::Daily,
            period(&q)?,
            None,
        )
        .await?;
    Ok(ChartData::bars().buckets("Revenue", buckets))
}

fn panel(zone: &str) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .timezone(jiff::tz::TimeZone::get(zone).expect("zone"))
        .dashboard(|d| {
            d.filter(BoardFilter::dates("period", "Period").default(Range::Days(7)))
                .widget(by_day)
                .widget(by_week)
                .widget(by_month)
                .widget(by_hour)
                .widget(visitors)
                .widget(revenue)
                .rest()
        })
}

async fn seed(app: &Application, rows: &[(&str, &str, &str)]) {
    let rows: Vec<Values> = rows
        .iter()
        .map(|(visitor, price, at)| {
            Values::new()
                .set("visitor", (*visitor).to_owned())
                .set("price", price.parse::<Decimal>().expect("decimal"))
                .set("at", at.parse::<Timestamp>().expect("timestamp"))
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_visits", rows).await)
        .await
        .expect("seed");
}

/// The chart of `widget` over `from..to` (end inclusive): `(categories, values, total)`.
async fn chart(app: &Application, admin: &str, widget: &str, from: &str, to: &str) -> (Vec<String>, Vec<Value>, Value) {
    let response = app
        .get(format!("{API}/widgets/{widget}?filter[period]={from}..{to}"))
        .token(admin)
        .await;
    response.assert_ok();
    let body = response.json();
    let data = &body["data"]["data"];
    assert!(data.is_object(), "{widget}: {body}");
    let categories = data["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .map(|c| c.as_str().expect("text").to_owned())
        .collect();
    (
        categories,
        data["series"][0]["values"].as_array().expect("values").clone(),
        data["total"].clone(),
    )
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// Amsterdam springs forward on 2026-03-29 at 01:00 UTC (CET +1 → CEST +2).
#[laravel::test]
async fn days_follow_the_panel_clock_across_spring_forward() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            // 23:59:59.999999999 on the 28th in Amsterdam (SQLite would round it into the 29th).
            ("a", "1.10", "2026-03-28T22:59:59.999999999Z"),
            ("a", "2.20", "2026-03-28T23:00:00Z"), // 00:00 on the 29th
            ("a", "3.30", "2026-03-29T21:59:59Z"), // 23:59:59 CEST on the 29th
            ("b", "4.40", "2026-03-29T22:00:00Z"), // 00:00 CEST on the 30th
        ],
    )
    .await;
    let (days, values, total) = chart(&app, &admin, "by-day", "2026-03-28", "2026-03-30").await;
    assert_eq!(days, ["2026-03-28", "2026-03-29", "2026-03-30"]);
    assert_eq!(values, [json!(1), json!(2), json!(1)]);
    assert_eq!(total, json!(4));

    // Distinct visitors: one a day, but two over the window (never a sum of the days).
    let (_, values, total) = chart(&app, &admin, "visitors", "2026-03-28", "2026-03-30").await;
    assert_eq!(values, [json!(1), json!(1), json!(1)]);
    assert_eq!(total, json!(2));

    // Decimal sums are exact per bucket.
    let (_, values, total) = chart(&app, &admin, "revenue", "2026-03-28", "2026-03-30").await;
    assert_eq!(decimals(&values), ["1.1", "5.5", "4.4"]);
    assert_eq!(decimal(&total), "11");

    // The schema says which clock the days are on (a custom widget's envelope has no period).
    let body = app.get(format!("{API}/schema")).token(&admin).await.json();
    assert_eq!(body["panel"]["timezone"], "Europe/Amsterdam", "{body}");
}

/// Amsterdam falls back on 2026-10-25 at 01:00 UTC: that day has 25 hours, each its own bucket.
#[laravel::test]
async fn an_autumn_day_has_twenty_five_hourly_buckets() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "1", "2026-10-25T00:30:00Z"), // 02:30 CEST
            ("a", "1", "2026-10-25T01:30:00Z"), // 02:30 CET, the repeated hour
            ("b", "1", "2026-10-25T01:45:00Z"),
        ],
    )
    .await;
    let (hours, values, total) = chart(&app, &admin, "by-hour", "2026-10-25", "2026-10-25").await;
    assert_eq!(hours.len(), 25, "{hours:?}");
    assert_eq!(hours.first().map(String::as_str), Some("2026-10-24T22:00:00Z"));
    assert_eq!(hours.last().map(String::as_str), Some("2026-10-25T22:00:00Z"));
    let at = |hour: &str| values[hours.iter().position(|h| h == hour).expect("hour")].clone();
    assert_eq!(at("2026-10-25T00:00:00Z"), json!(1));
    assert_eq!(at("2026-10-25T01:00:00Z"), json!(2));
    assert_eq!(total, json!(3));

    // More than 31 days of hours is refused.
    let response = app
        .get(format!("{API}/widgets/by-hour?filter[period]=2026-10-01..2026-11-01"))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(body["data"]["error"]["key"], "metric.hourly_span", "{body}");
    assert_eq!(body["data"]["error"]["params"]["max"], 31, "{body}");
}

/// Week and month keys on the panel's clock, with rows a nanosecond before each boundary.
#[laravel::test]
async fn weeks_and_months_split_at_local_boundaries() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            // Sunday 2026-03-01 23:59:59.999999999 CET, then Monday 00:00.
            ("a", "1", "2026-03-01T22:59:59.999999999Z"),
            ("a", "1", "2026-03-01T23:00:00Z"),
            // 2026-03-31 23:59:59.999999999 CEST, then 1 April 00:00.
            ("a", "1", "2026-03-31T21:59:59.999999999Z"),
            ("a", "1", "2026-03-31T22:00:00Z"),
        ],
    )
    .await;
    let (weeks, values, _) = chart(&app, &admin, "by-week", "2026-02-23", "2026-03-08").await;
    assert_eq!(weeks, ["2026-02-23", "2026-03-02"]);
    assert_eq!(values, [json!(1), json!(1)]);
    let (months, values, _) = chart(&app, &admin, "by-month", "2026-03-01", "2026-04-30").await;
    assert_eq!(months, ["2026-03-01", "2026-04-01"]);
    assert_eq!(values, [json!(3), json!(1)]);
}

/// Half- and quarter-hour zones keep their own midnights.
#[laravel::test]
async fn half_and_quarter_hour_zones_keep_their_midnights() {
    for (zone, before, after) in [
        ("Asia/Kolkata", "2026-03-01T18:29:59Z", "2026-03-01T18:30:00Z"),
        ("Asia/Kathmandu", "2026-03-01T18:14:59Z", "2026-03-01T18:15:00Z"),
    ] {
        let app = common::configure_with(panel(zone)).create();
        let admin = admin(&app).await;
        seed(&app, &[("a", "1", before), ("a", "1", after)]).await;
        let (days, values, _) = chart(&app, &admin, "by-day", "2026-03-01", "2026-03-02").await;
        assert_eq!(days, ["2026-03-01", "2026-03-02"], "{zone}");
        assert_eq!(values, [json!(1), json!(1)], "{zone}");
    }
}

/// On SQLite a decimal sum adds the values SQLite returns, exactly (SQL `SUM` is a float sum there).
/// The row cap bounds the rows SQLite reads, the group cap the groups they make. Three
/// rows in one group are under both caps; three groups are past the group cap.
#[laravel::test]
async fn sqlite_decimal_groups_take_the_row_cap_for_rows() {
    crate::only_on!(Sqlite, "only SQLite adds decimal rows in Rust");
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(&app, &[("a", "0.10", "2026-03-10T12:00:00Z"); 3]).await;
    let _caps = backroom::testing::lower_group_caps(2, 200);
    let response = app
        .get(format!("{API}/metrics/visits/prices?range="))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{body}");
    assert_eq!(decimal(&body["data"]["data"]["total"]), "0.3", "{body}");
    seed(
        &app,
        &[("b", "1", "2026-03-10T12:00:00Z"), ("c", "1", "2026-03-10T12:00:00Z")],
    )
    .await;
    let response = app
        .get(format!("{API}/metrics/visits/prices?range="))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(body["error"]["key"], "metric.too_many_groups", "{body}");
    assert_eq!(body["error"]["params"]["max"], 2, "{body}");
}

/// A decimal text partition over no rows totals the decimal `"0"`, never the integer 0.
#[laravel::test]
async fn an_empty_decimal_partition_totals_a_decimal_zero() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    let body = app
        .get(format!("{API}/metrics/visits/prices?range="))
        .token(&admin)
        .await
        .json();
    assert_eq!(decimal(&body["data"]["data"]["total"]), "0", "{body}");
}

/// "today" is the panel clock's day, across UTC midnight, and the item's period
/// says which clock it's on.
#[laravel::test]
async fn today_is_the_panel_clocks_day_and_the_period_names_it() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    // 00:30 on 11 March in Amsterdam, still the 10th in UTC.
    app.travel_to("2026-03-10T23:30:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "1", "2026-03-10T22:50:00Z"), // 23:50 on the 10th in Amsterdam
            ("b", "1", "2026-03-10T23:10:00Z"), // 00:10 on the 11th
        ],
    )
    .await;
    let body = app
        .get(format!("{API}/metrics/visits/visits_today?range=today"))
        .token(&admin)
        .await
        .json();
    assert_eq!(body["data"]["data"]["value"], 1, "{body}");
    assert_eq!(
        body["data"]["period"],
        json!({ "start": "2026-03-11", "end": "2026-03-11", "timezone": "Europe/Amsterdam" }),
        "{body}"
    );
}

/// Progress over no rows has no value, a distinct count's too.
#[laravel::test]
async fn distinct_progress_over_no_rows_has_no_value() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    let goal = |app: &Application, admin: &str| {
        let request = app
            .get(format!("{API}/metrics/visits/visitor_goal?range="))
            .token(admin);
        async move { request.await.json() }
    };
    let empty = goal(&app, &admin).await;
    assert_eq!(empty["data"]["data"]["kind"], "progress", "{empty}");
    assert!(empty["data"]["data"]["value"].is_null(), "{empty}");
    seed(
        &app,
        &[("a", "1", "2026-03-10T12:00:00Z"), ("a", "1", "2026-03-11T12:00:00Z")],
    )
    .await;
    let one = goal(&app, &admin).await;
    assert_eq!(one["data"]["data"]["value"], 1, "{one}");
}

/// A distinct count of a currency column counts values; it isn't money.
#[laravel::test]
async fn a_distinct_count_of_a_currency_column_is_a_count() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "0.10", "2026-03-10T12:00:00Z"),
            ("b", "0.20", "2026-03-10T12:00:00Z"),
        ],
    )
    .await;
    let response = app
        .get(format!("{API}/metrics/visits/distinct_prices?range="))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{body}");
    assert_eq!(body["data"]["data"]["value"], 2, "{body}");
    let format = &body["data"]["data"]["format"];
    assert_eq!(format["type"], "number", "{body}");
    assert_eq!(format["decimals"], 0, "{body}");
    // The sum of the same column stays money.
    let sums = app
        .get(format!("{API}/metrics/visits/prices?range="))
        .token(&admin)
        .await
        .json();
    assert_eq!(sums["data"]["data"]["format"]["type"], "currency", "{sums}");
}

#[laravel::test]
async fn decimal_sums_add_exactly_on_every_database() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    // A float sum of 1,000 × 0.10 is 99.9999999999986; an exact one is 100.
    let mut rows = vec![("a", "0.10", "2026-03-10T12:00:00Z"); 1_000];
    rows.push(("a", "0.20", "2026-03-11T12:00:00Z"));
    rows.push(("a", "0.10", "2026-03-11T12:00:00Z"));
    rows.push(("a", "123.45", "2026-03-12T12:00:00Z"));
    rows.push(("a", "-123.45", "2026-03-12T12:00:00Z"));
    seed(&app, &rows).await;
    let (_, values, total) = chart(&app, &admin, "revenue", "2026-03-10", "2026-03-12").await;
    assert_eq!(decimals(&values), ["100", "0.3", "0"]);
    assert_eq!(decimal(&total), "100.3");
}

/// A decimal string without its trailing zeros: the scale a database reports differs (SQLite keeps
/// `1.10` as `1.1`), the value doesn't. A float or a missing value fails.
fn decimal(value: &serde_json::Value) -> String {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("a decimal string, got {value}"));
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text.to_owned()
    }
}

fn decimals(values: &[serde_json::Value]) -> Vec<String> {
    values.iter().map(decimal).collect()
}

/// SQLite adds decimals row by row (its `SUM` is a float sum), under a cap on the rows read.
#[laravel::test]
async fn sqlite_decimal_rows_past_the_cap_are_an_item_error() {
    crate::only_on!(Sqlite, "only SQLite adds decimal rows in Rust");
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    let admin = admin(&app).await;
    seed(&app, &[("a", "1.00", "2026-03-10T12:00:00Z"); 4]).await;
    let _caps = backroom::testing::lower_group_caps(50_000, 3);
    let response = app
        .get(format!("{API}/widgets/revenue?filter[period]=2026-03-10..2026-03-10"))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(body["data"]["error"]["key"], "metric.too_many_rows", "{body}");
    assert_eq!(body["data"]["error"]["params"]["max"], 3, "{body}");
}

/// A metric's chart (`data.data`), fetched at `path`.
async fn metric_chart(app: &Application, admin: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(admin).await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{path}: {body}");
    let data = body["data"]["data"].clone();
    assert_eq!(data["kind"], "chart", "{path}: {body}");
    data
}

/// The header figures of a chart: `(label, value)`.
fn figures(chart: &Value) -> Vec<(String, Value)> {
    chart["stats"]
        .as_array()
        .unwrap_or_else(|| panic!("stats: {chart}"))
        .iter()
        .map(|stat| {
            (
                stat["label"].as_str().expect("a label").to_owned(),
                stat["value"].clone(),
            )
        })
        .collect()
}

fn float(value: &Value) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("a number, got {value}"))
}

/// Hourly figures leave out the running hour and every zero-filled hour still ahead (they would
/// drag the average down); `include_partial` takes in the running hour, never the ones ahead.
#[laravel::test]
async fn hourly_figures_leave_out_the_running_and_future_hours() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    // 11:30 in Amsterdam: hours 00:00–10:00 have ended, 11:00 is running, 12:00–23:00 are ahead.
    app.travel_to("2026-03-12T10:30:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    let mut rows = vec![("a", "1", "2026-03-12T08:15:00Z")];
    rows.extend([("a", "1", "2026-03-12T09:10:00Z"); 2]);
    rows.extend([("a", "1", "2026-03-12T10:05:00Z"); 5]);
    seed(&app, &rows).await;
    let chart = metric_chart(&app, &admin, "/metrics/visits/hourly_visits?range=today").await;
    assert_eq!(chart["categories"].as_array().map(Vec::len), Some(24), "{chart}");
    let stats = figures(&chart);
    assert_eq!(stats[0], ("Total".to_owned(), json!(8)), "the whole day's total");
    assert_eq!(stats[1].0, "Avg");
    assert!(
        (float(&stats[1].1) - 3.0 / 11.0).abs() < 1e-9,
        "11 ended hours: {chart}"
    );
    assert_eq!(
        stats[2],
        ("Max".to_owned(), json!(2)),
        "the running hour's 5 isn't over"
    );
    // An average of counts shows a decimal; the total and max read as counts.
    assert_eq!(
        chart["stats"][1]["format"],
        json!({ "type": "number", "decimals": 1, "unit": null })
    );
    assert_eq!(
        chart["stats"][0]["format"],
        json!({ "type": "number", "decimals": 0, "unit": null })
    );
    assert!(chart.get("total_kind").is_none(), "a count's total is a total: {chart}");

    let so_far = metric_chart(&app, &admin, "/metrics/visits/hourly_so_far?range=today").await;
    let stats = figures(&so_far);
    assert!(
        (float(&stats[0].1) - 8.0 / 12.0).abs() < 1e-9,
        "12 started hours, none ahead: {so_far}"
    );
    assert_eq!(stats[1], ("Max".to_owned(), json!(5)));
}

/// Daily figures: today is left out of the bucket figures but not the total, the previous period
/// never counts, and a one-day range falls back to today rather than to nothing.
#[laravel::test]
async fn daily_figures_leave_out_today_and_ignore_the_comparison() {
    let app = common::configure_with(panel("UTC")).create();
    app.travel_to("2026-03-12T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    let mut rows = vec![("a", "1", "2026-03-10T09:00:00Z"); 3];
    rows.push(("a", "1", "2026-03-11T09:00:00Z"));
    rows.extend([("a", "1", "2026-03-12T09:00:00Z"); 10]);
    // The previous period's busy day draws behind the chart; it isn't one of its buckets.
    rows.extend([("a", "1", "2026-03-02T09:00:00Z"); 20]);
    seed(&app, &rows).await;
    let chart = metric_chart(&app, &admin, "/metrics/visits/daily_visits?range=7d").await;
    assert!(chart["compare"]["values"].is_array(), "{chart}");
    let stats = figures(&chart);
    assert_eq!(stats[0], ("Total".to_owned(), json!(14)));
    assert!((float(&stats[1].1) - 4.0 / 6.0).abs() < 1e-9, "six ended days: {chart}");
    assert_eq!(stats[2], ("Max".to_owned(), json!(3)));
    assert_eq!(stats[3], ("Median".to_owned(), json!(0.0)));

    let today = metric_chart(&app, &admin, "/metrics/visits/daily_visits?range=today").await;
    let stats = figures(&today);
    assert_eq!(stats[0], ("Total".to_owned(), json!(10)));
    assert_eq!(
        stats[1],
        ("Avg".to_owned(), json!(10.0)),
        "only today has started: {today}"
    );
    assert_eq!(stats[2], ("Max".to_owned(), json!(10)));
    assert_eq!(stats[3], ("Median".to_owned(), json!(10)));
}

/// Weeks and months: the part the range starts inside and the running one are left out; the
/// total is the whole period's, exact.
#[laravel::test]
async fn weekly_and_monthly_figures_leave_out_part_periods() {
    let app = common::configure_with(panel("Europe/Amsterdam")).create();
    // Thursday 12 March: 30 days start on Wednesday 11 February, 90 days on 13 December.
    app.travel_to("2026-03-12T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "1.00", "2025-12-20T12:00:00Z"),
            ("a", "40.00", "2026-01-05T12:00:00Z"),
            ("a", "30.00", "2026-02-05T12:00:00Z"),
            ("a", "100.00", "2026-02-11T12:00:00Z"),
            ("a", "5.00", "2026-02-17T12:00:00Z"),
            ("a", "7.50", "2026-02-24T12:00:00Z"),
            ("a", "6.00", "2026-03-03T12:00:00Z"),
            ("a", "70.00", "2026-03-10T12:00:00Z"),
        ],
    )
    .await;
    let weekly = metric_chart(&app, &admin, "/metrics/visits/weekly_revenue?range=30d").await;
    assert_eq!(weekly["categories"][0], "2026-02-09", "{weekly}");
    let stats = figures(&weekly);
    assert_eq!(stats[0].0, "Total");
    assert_eq!(decimal(&stats[0].1), "188.5");
    assert_eq!(stats[1].0, "Max");
    assert_eq!(
        decimal(&stats[1].1),
        "7.5",
        "not the part week's 100 nor the running week's 70"
    );
    assert_eq!(decimal(&stats[2].1), "5");
    assert_eq!(weekly["stats"][1]["format"]["type"], "currency", "{weekly}");

    let monthly = metric_chart(&app, &admin, "/metrics/visits/monthly_revenue?range=90d").await;
    let stats = figures(&monthly);
    assert_eq!(stats[0].0, "Quietest month");
    assert_eq!(decimal(&stats[0].1), "40", "January; not December's part month");
}

/// A header figure's own label is the app's text, so a translator sees it in the exported
/// catalog; the default names are backroom's words and aren't.
#[laravel::test]
async fn a_summary_label_is_exported_for_translation() {
    let app = common::configure_with(panel("UTC")).create();
    let texts = common::lang_export(&app, "de").await;
    assert_eq!(texts["Quietest month"], "");
    assert!(texts.get("Max").is_none(), "{texts}");
}

/// An average trend's total is its average, and says so; `avg()` is that same average, weighted
/// by its rows (3.25), never the mean of the buckets' averages (5.5).
#[laravel::test]
async fn an_average_trend_names_its_total_and_averages_by_rows() {
    let app = common::configure_with(panel("UTC")).create();
    app.travel_to("2026-03-12T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "1", "2026-03-10T09:00:00Z"),
            ("a", "1", "2026-03-10T10:00:00Z"),
            ("a", "1", "2026-03-10T11:00:00Z"),
            ("a", "10", "2026-03-11T09:00:00Z"),
        ],
    )
    .await;
    let plain = metric_chart(&app, &admin, "/metrics/visits/average_price?range=7d").await;
    assert_eq!(plain["total_kind"], "average", "{plain}");
    assert_eq!(float(&plain["total"]), 3.25);
    assert!(plain.get("stats").is_none(), "{plain}");
    let summed = metric_chart(&app, &admin, "/metrics/visits/average_price_figures?range=7d").await;
    let stats = figures(&summed);
    assert_eq!(stats[0].0, "Avg");
    assert_eq!(float(&stats[0].1), 3.25, "{summed}");
    assert_eq!(float(&summed["total"]), 3.25);
    assert_eq!(stats[1].0, "Max");
    assert_eq!(float(&stats[1].1), 10.0);
}

/// A split trend's buckets stack: each is the sum of its groups.
#[laravel::test]
async fn a_split_trend_sums_its_groups_per_bucket() {
    let app = common::configure_with(panel("UTC")).create();
    app.travel_to("2026-03-12T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    seed(
        &app,
        &[
            ("a", "1", "2026-03-10T09:00:00Z"),
            ("a", "1", "2026-03-10T10:00:00Z"),
            ("b", "1", "2026-03-10T11:00:00Z"),
            ("a", "1", "2026-03-11T09:00:00Z"),
        ],
    )
    .await;
    let chart = metric_chart(&app, &admin, "/metrics/visits/visits_by_visitor?range=7d").await;
    assert_eq!(chart["series"].as_array().map(Vec::len), Some(2), "{chart}");
    assert_eq!(
        figures(&chart),
        [("Total".to_owned(), json!(4)), ("Max".to_owned(), json!(3))]
    );
}

/// A board period wholly ahead has no bucket that has started: the total is the period's (0) and
/// the bucket figures have nothing to read.
#[laravel::test]
async fn a_future_board_period_has_no_bucket_figures() {
    let app = common::configure_with(panel("UTC")).create();
    app.travel_to("2026-03-12T12:00:00Z".parse::<Timestamp>().expect("time"));
    let admin = admin(&app).await;
    seed(&app, &[("a", "1", "2026-03-10T09:00:00Z")]).await;
    let response = app
        .get(format!(
            "{API}/widgets/metric:visits:visits_in_period?filter[period]=2027-01-01..2027-01-10"
        ))
        .token(&admin)
        .await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let chart = &body["data"]["data"];
    assert_eq!(chart["categories"].as_array().map(Vec::len), Some(10), "{body}");
    assert_eq!(
        figures(chart),
        [("Total".to_owned(), json!(0)), ("Max".to_owned(), Value::Null)]
    );
}
