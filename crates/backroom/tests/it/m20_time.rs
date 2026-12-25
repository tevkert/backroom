//! Timestamps are UTC with no zone on all three databases, whatever the server's own
//! zone (the test servers in `docker/test-databases.yml` run at UTC+14, so a date taken in the
//! server's zone lands on the next day). Day buckets and periods split at 00:00:00 UTC.

use crate::common;

use backroom::ActorKind;
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m20_ticks")]
#[derive(Admin)]
pub struct Tick {
    pub id: i64,
    pub label: String,
    pub at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Tick {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tick::label);
        f.field(Tick::at);
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::trend("Ticks", Tick::at).ranges([Range::Days(3)]),
            Metric::count("Today").over(Tick::at).ranges([Range::Today]),
        ]
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// The card of metric `name`.
fn metric(list: &Value, name: &str) -> Value {
    list.as_array()
        .expect("metrics")
        .iter()
        .find(|item| item["metric"] == name)
        .unwrap_or_else(|| panic!("no metric {name}: {list}"))["data"]
        .clone()
}

#[laravel::test(app = app)]
async fn day_buckets_split_at_midnight_utc(app: Application) {
    app.travel_to(at("2026-03-20T12:00:00Z"));
    app.scope(async || {
        let tick = |label: &str, time: &str| {
            Values::new()
                .set("label", label.to_owned())
                .set("at", at(time))
                .set("created_at", at(time))
                .set("updated_at", at(time))
        };
        common::insert_rows(
            "m20_ticks",
            vec![
                tick("last second", "2026-03-19T23:59:59Z"),
                tick("first second", "2026-03-20T00:00:00Z"),
            ],
        )
        .await
    })
    .await
    .expect("seed");
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let response = app.get(format!("{API}/metrics/ticks")).token(&admin).await;
    response.assert_ok();
    let all = response.json()["data"].clone();
    let ticks = metric(&all, "ticks");
    assert_eq!(
        ticks["categories"],
        json!(["2026-03-18", "2026-03-19", "2026-03-20"]),
        "{ticks}"
    );
    assert_eq!(ticks["series"][0]["values"], json!([0, 1, 1]), "{ticks}");
    assert_eq!(metric(&all, "today")["value"], 1, "only 00:00:00 is today");
}

#[laravel::test(app = app)]
async fn a_timestamp_reads_back_as_written(app: Application) {
    app.travel_to(at("2026-03-20T23:30:00Z"));
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/ticks"))
        .token(&admin)
        .json(json!({ "label": "late", "at": "2026-03-20T23:59:59Z" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_i64().expect("id");
    let read = app
        .get(format!("{API}/resources/ticks/records/{id}"))
        .token(&admin)
        .await;
    read.assert_ok();
    let row = read.json()["data"].clone();
    assert_eq!(row["at"].as_str().map(at), Some(at("2026-03-20T23:59:59Z")), "{row}");
    // Stamped by backroom from Rust (the travelled clock), never by a database default.
    let stamped: Timestamp = app
        .scope(async move || {
            laravel::db::table("m20_ticks")
                .filter(laravel::db::col("id").eq(id))
                .value::<Timestamp>("created_at")
                .await
        })
        .await
        .expect("created_at")
        .expect("a row");
    assert_eq!(stamped, at("2026-03-20T23:30:00Z"));
}
