//! Civil columns on a panel off UTC. A `Date` column and a `DateTime` column (panel
//! wall time) bucket as stored, with no shift, by day, week and month.

use crate::common;

use backroom::metric::Bucketing;
use backroom::prelude::*;
use backroom::widget::BucketOp;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, DateTime};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m27b_civil_sales")]
#[derive(Admin)]
pub struct CivilSale {
    pub id: i64,
    pub amount: i64,
    pub sold_on: Date,
    pub sold_at: DateTime,
}

#[backroom::resource]
impl ModelResource for CivilSale {}

/// `(by sold_on, by sold_at)` sums of `amount` per `bucket`, as `days|values|total` each.
async fn sums(ctx: &AdminContext, q: &WidgetQuery, bucket: Bucketing) -> backroom::Result<String> {
    let period = q.period().expect("a ranged widget has a period");
    let sales = q.data::<CivilSale>(ctx);
    let mut parts = Vec::new();
    for over in [CivilSale::sold_on.name(), CivilSale::sold_at.name()] {
        let buckets = if over == "sold_on" {
            sales
                .aggregate_buckets(
                    BucketOp::Sum,
                    CivilSale::amount,
                    CivilSale::sold_on,
                    bucket,
                    period,
                    None,
                )
                .await?
        } else {
            sales
                .aggregate_buckets(
                    BucketOp::Sum,
                    CivilSale::amount,
                    CivilSale::sold_at,
                    bucket,
                    period,
                    None,
                )
                .await?
        };
        parts.push(json!([buckets.days, buckets.values, buckets.total]).to_string());
    }
    Ok(parts.join(" "))
}

macro_rules! civil_widget {
    ($name:ident, $bucket:expr) => {
        #[backroom::widget(
            roles("admin"),
            reads(CivilSale::amount, CivilSale::sold_on, CivilSale::sold_at),
            ranges(Days(14))
        )]
        async fn $name(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
            let mut card = ValueCard::count(0);
            card.label = Some(sums(ctx, &q, $bucket).await?);
            Ok(card)
        }
    };
}

civil_widget!(civil_days, Bucketing::Daily);
civil_widget!(civil_weeks, Bucketing::Weekly);
civil_widget!(civil_months, Bucketing::Monthly);

/// A count per day over the date column, through the plain count path.
#[backroom::widget(roles("admin"), reads(CivilSale::sold_on), ranges(Days(14)))]
async fn civil_counts(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ChartData> {
    let period = q.period().expect("a ranged widget has a period");
    let buckets = q
        .data::<CivilSale>(ctx)
        .count_buckets(CivilSale::sold_on, Bucketing::Daily, period, None)
        .await?;
    Ok(ChartData::bars().buckets("Sales", buckets))
}

#[laravel::test]
async fn civil_columns_bucket_as_stored_on_a_zoned_panel() {
    let panel = common::panel()
        .discover(module_path!())
        .timezone(jiff::tz::TimeZone::get("Asia/Tokyo").expect("zone"))
        .dashboard(|d| {
            d.widget(civil_days)
                .widget(civil_weeks)
                .widget(civil_months)
                .widget(civil_counts)
                .rest()
        });
    let app = common::configure_with(panel).create();
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    // Tokyo's today, and rows on it and on the two days before, late in the evening: a shift
    // to or from UTC would move each into another day.
    let today = app
        .scope(async || {
            Ok::<_, laravel::Error>(
                laravel::now()
                    .with_time_zone(jiff::tz::TimeZone::get("Asia/Tokyo").expect("zone"))
                    .date(),
            )
        })
        .await
        .expect("today");
    let day = |back: i64| today.checked_sub(jiff::Span::new().days(back)).expect("day");
    let rows: Vec<Values> = [(0, 1), (1, 10), (1, 100), (2, 1000)]
        .iter()
        .map(|(back, amount)| {
            Values::new()
                .set("amount", *amount)
                .set("sold_on", day(*back))
                .set("sold_at", day(*back).at(23, 30, 0, 0))
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_civil_sales", rows).await)
        .await
        .expect("seed");

    let get = |widget: &'static str| {
        let app = &app;
        let admin = &admin;
        async move {
            let response = app.get(format!("{API}/widgets/{widget}")).token(admin).await;
            let body: Value = response.json();
            assert_eq!(response.status(), 200, "{widget}: {body}");
            body["data"]["data"].clone()
        }
    };
    let days = get("civil-days").await;
    let label = days["label"].as_str().unwrap_or_else(|| panic!("{days}")).to_owned();
    let (by_date, by_time) = label.split_once(' ').expect("two parts");
    for (column, part) in [("sold_on", by_date), ("sold_at", by_time)] {
        let parsed: Value = serde_json::from_str(part).expect("json");
        let keys = parsed[0].as_array().expect("days");
        assert_eq!(keys.len(), 14, "{column}: {parsed}");
        assert_eq!(keys.last(), Some(&json!(today.to_string())), "{column}: {parsed}");
        let values: Vec<String> = parsed[1]
            .as_array()
            .expect("values")
            .iter()
            .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
            .collect();
        assert_eq!(values[11..], ["1000", "110", "1"], "{column}: {parsed}");
        assert_eq!(parsed[2].to_string().trim_matches('"'), "1111", "{column}: {parsed}");
    }
    for widget in ["civil-weeks", "civil-months"] {
        let data = get(widget).await;
        let label = data["label"].as_str().unwrap_or_else(|| panic!("{widget}: {data}"));
        for part in label.split(' ') {
            let parsed: Value = serde_json::from_str(part).expect("json");
            assert_eq!(parsed[2].to_string().trim_matches('"'), "1111", "{widget}: {parsed}");
        }
    }
    let counts = get("civil-counts").await;
    assert_eq!(
        counts["series"][0]["values"].as_array().map(Vec::len),
        Some(14),
        "{counts}"
    );
    assert_eq!(counts["total"], json!(4), "{counts}");
}
