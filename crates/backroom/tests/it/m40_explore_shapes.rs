//! Explore's shapes: what each request compiles to, the shapes it refuses, the points rule, the
//! per-value enum bars, the engine's caps, belongs-to search, and the declaration's boot checks.

use std::time::Duration;

use crate::common;
use crate::m40_fixtures::{self as fx, Row, aggregate, key_of, order};

use backroom::explore::AggregatesDef;
use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde_json::Value;

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

async fn ok(app: &Application, token: &str, slug: &str, query: &str) -> Value {
    let reply = aggregate(app, token, slug, query).await;
    let body: Value = reply.json();
    assert_eq!(reply.status().as_u16(), 200, "{slug}?{query}: {body}");
    body["data"].clone()
}

fn labels(data: &Value) -> Vec<String> {
    data["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .map(|c| c.as_str().expect("a label").to_owned())
        .collect()
}

fn series_labels(data: &Value) -> Vec<String> {
    data["series"]
        .as_array()
        .expect("series")
        .iter()
        .map(|s| s["label"].as_str().expect("a label").to_owned())
        .collect()
}

/// Twelve countries, so a text partition keeps ten and folds the rest into "Other".
fn countries() -> Vec<Row> {
    const COUNTRIES: [&str; 12] = ["AA", "BB", "CC", "DD", "EE", "FF", "GG", "HH", "II", "JJ", "KK", "LL"];
    let mut rows = Vec::new();
    for (i, country) in COUNTRIES.into_iter().enumerate() {
        // The first countries have more rows, so the top ten are fixed.
        for _ in 0..(COUNTRIES.len() - i) {
            rows.push(Row {
                country: Some(country),
                ..order("row", 1 + (i as i64 % 3))
            });
        }
    }
    rows.push(Row {
        country: None,
        ..order("none", 1)
    });
    rows
}

/// Each shape compiles to its kind of card, with the defaults the spec gives.
#[laravel::test(app = app)]
async fn each_shape_compiles_to_its_card(app: Application) {
    fx::seed_rows(&app, countries()).await;
    let t = fx::tokens(&app).await;
    let admin = &t.admin;

    // A value: all time unless a date is named, then 30 days.
    let data = ok(&app, admin, "orders", "measure=count").await;
    assert_eq!(data["kind"], "metric");
    assert_eq!(data["ranges"], serde_json::json!([]));
    assert_eq!(data["range"], "all");
    assert_eq!(data["data"]["kind"], "value");
    assert_eq!(data["data"]["value"], 79);
    let data = ok(&app, admin, "orders", "measure=count&over=placed_at").await;
    assert_eq!(data["range"], "30d");
    assert!(data["data"]["compare"].is_object(), "{data}");

    // An enum partition counted: a donut with a table, "Empty" included.
    let data = ok(&app, admin, "orders", "measure=count&by=status").await["data"].clone();
    assert_eq!(data["chart"], "donut");
    assert_eq!(data["with_table"], true);
    assert_eq!(labels(&data), ["Placed", "Paid", "Shipped", "Refunded", "Empty"]);

    // A bool partition.
    let data = ok(&app, admin, "orders", "measure=sum:qty&by=rush").await["data"].clone();
    assert_eq!(data["kind"], "chart");
    assert_eq!(data["with_table"], true);

    // A text partition shows ten slices by default, "Other" taking the last.
    let data = ok(&app, admin, "orders", "measure=count&by=country").await["data"].clone();
    assert_eq!(
        labels(&data),
        ["AA", "BB", "CC", "DD", "EE", "FF", "GG", "HH", "II", "Other"]
    );
    let data = ok(&app, admin, "orders", "measure=count&by=country&top=3").await["data"].clone();
    assert_eq!(labels(&data), ["AA", "BB", "Other"]);

    // A trend, daily over a week.
    let data = ok(&app, admin, "orders", "measure=count&by=placed_at:day&range=7d").await;
    assert_eq!(data["range"], "7d");
    let chart = &data["data"];
    assert_eq!(chart["x"]["type"], "date");
    assert_eq!(chart["x"]["bucket"], "day");
    assert_eq!(labels(chart).len(), 7);
    assert_eq!(chart["with_table"], true);

    // A date dimension defaults to 30 days.
    let data = ok(&app, admin, "orders", "measure=count&by=placed_at:week").await;
    assert_eq!(data["range"], "30d");

    // An enum split shows each value as a series.
    let data = ok(&app, admin, "orders", "measure=count&by=placed_at:day,status&range=7d").await["data"].clone();
    assert_eq!(series_labels(&data), ["Placed", "Paid", "Shipped", "Refunded", "Empty"]);
    assert_eq!(data["stacked"], true);

    // A text split shows five series by default, "Other" taking the last.
    let data = ok(&app, admin, "orders", "measure=count&by=placed_at:day,country&range=7d").await["data"].clone();
    assert_eq!(series_labels(&data), ["AA", "BB", "CC", "DD", "Other"]);
    let data = ok(
        &app,
        admin,
        "orders",
        "measure=count&by=placed_at:day,country&range=7d&top=8",
    )
    .await["data"]
        .clone();
    assert_eq!(series_labels(&data).len(), 8);

    // `by` takes the date first or second.
    let first = ok(&app, admin, "orders", "measure=count&by=status,placed_at:day&range=7d").await;
    let second = ok(&app, admin, "orders", "measure=count&by=placed_at:day,status&range=7d").await;
    assert_eq!(first["data"], second["data"]);
}

/// Every shape the spec refuses, with its key.
#[laravel::test(app = app)]
async fn refused_shapes_name_their_reason(app: Application) {
    let t = fx::tokens(&app).await;
    for (slug, query, key) in [
        (
            "orders",
            "measure=count&by=placed_at:day,placed_at:week&range=7d",
            "explore.two_dimensions",
        ),
        ("orders", "measure=count&by=status,rush", "explore.two_dimensions"),
        ("orders", "measure=min:qty&by=status", "explore.min_max_grouped"),
        (
            "orders",
            "measure=max:qty&by=placed_at:day&range=7d",
            "explore.min_max_grouped",
        ),
        (
            "orders",
            "measure=count&by=placed_at:day,size&range=7d",
            "explore.split_too_wide",
        ),
        ("orders", "measure=count&by=country&top=21", "explore.top_range"),
        ("orders", "measure=count&by=country&top=0", "explore.top_range"),
        (
            "orders",
            "measure=count&by=placed_at:day,country&range=7d&top=9",
            "explore.top_split",
        ),
        ("orders", "measure=avg:total&by=status&top=3", "explore.top_every_value"),
        (
            "orders",
            "measure=count_distinct:email&by=status&top=3",
            "explore.top_every_value",
        ),
        ("orders", "measure=count&by=status&top=1", "explore.top_enum"),
        ("orders", "measure=count&by=size&top=13", "explore.top_enum"),
        ("orders", "measure=count&top=3", "explore.top_unused"),
        (
            "orders",
            "measure=count&by=placed_at:day,status&range=7d&top=3",
            "explore.top_unused",
        ),
        (
            "orders",
            "measure=count&by=placed_at:day&range=all",
            "explore.range_needed",
        ),
        ("orders", "measure=count&range=7d", "explore.over_needed"),
        ("orders", "measure=count&by=status&range=7d", "explore.over_needed"),
        ("orders", "measure=count&by=placed_at&range=7d", "explore.unit_needed"),
        (
            "people-orders",
            "measure=count&by=placed_on:hour&range=today",
            "explore.hour_needs_timestamp",
        ),
        (
            "people-orders",
            "measure=count&by=placed_at:day&over=placed_on&range=7d",
            "explore.over_is_the_date",
        ),
    ] {
        let reply = aggregate(&app, &t.admin, slug, query).await;
        let body: Value = reply.json();
        assert_eq!(reply.status().as_u16(), 422, "{query}: {body}");
        assert_eq!(key_of(&body), key, "{query}: {body}");
    }
}

/// The points rule, row by row: a series draws at most 200 points whatever today is.
#[laravel::test(app = app)]
async fn a_series_draws_at_most_two_hundred_points(app: Application) {
    let t = fx::tokens(&app).await;
    for (by, range, admitted) in [
        ("placed_at:hour", "today", true),
        ("placed_at:hour", "8d", true),
        ("placed_at:hour", "9d", false),
        ("placed_at:hour", "mtd", false),
        ("placed_at:day", "200d", true),
        ("placed_at:day", "201d", false),
        ("placed_at:day", "ytd", false),
        ("placed_at:week", "ytd", true),
        ("placed_at:week", "730d", true),
        ("placed_at:month", "730d", true),
    ] {
        let query = format!("measure=count&by={by}&range={range}");
        let reply = aggregate(&app, &t.admin, "orders", &query).await;
        let body: Value = reply.json();
        if admitted {
            assert_eq!(reply.status().as_u16(), 200, "{query}: {body}");
            let points = body["data"]["data"]["categories"].as_array().expect("points").len();
            assert!(points <= 200, "{query}: {points}");
        } else {
            assert_eq!(reply.status().as_u16(), 422, "{query}: {body}");
            assert_eq!(key_of(&body), "explore.too_many_points", "{query}: {body}");
        }
    }
}

/// Fifteen sizes, two of them (`n` and `o`) without rows; one email spans sizes `a` and `b`.
fn sizes() -> Vec<Row> {
    const SIZES: [&str; 13] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m"];
    const EMAILS: [&str; 13] = [
        "a@x.test", "a@x.test", "c@x.test", "d@x.test", "e@x.test", "f@x.test", "g@x.test", "h@x.test", "i@x.test",
        "j@x.test", "k@x.test", "l@x.test", "m@x.test",
    ];
    const TOTALS: [&str; 13] = [
        "1.00", "2.00", "3.00", "4.00", "5.00", "6.00", "7.00", "8.00", "9.00", "10.00", "11.00", "12.00", "13.00",
    ];
    let mut rows: Vec<Row> = (0..SIZES.len())
        .map(|i| Row {
            size: Some(SIZES[i]),
            email: EMAILS[i],
            total: TOTALS[i],
            ..order("sized", 1)
        })
        .collect();
    rows.push(Row {
        size: Some("a"),
        email: "z@x.test",
        total: "3.00",
        ..order("sized again", 2)
    });
    rows.push(Row {
        size: None,
        email: "n@x.test",
        total: "4.00",
        ..order("unsized", 2)
    });
    rows
}

/// An average or distinct count over an enum with more than twelve values shows every value as a
/// horizontal bar, with no "Other": an average's empty values are `null` and its total is `null`;
/// a distinct count's empty values are 0 and its total counts the window, not the slices. Counts
/// and sums still fold past twelve.
#[laravel::test(app = app)]
async fn averages_and_distinct_counts_show_every_enum_value(app: Application) {
    fx::seed_rows(&app, sizes()).await;
    let t = fx::tokens(&app).await;
    let every: Vec<String> = "ABCDEFGHIJKLMNO"
        .chars()
        .map(String::from)
        .chain(["Empty".to_owned()])
        .collect();

    let data = ok(&app, &t.admin, "orders", "measure=avg:total&by=size").await["data"].clone();
    assert_eq!(data["chart"], "bar");
    assert_eq!(data["horizontal"], true);
    assert_eq!(labels(&data), every);
    let values = data["series"][0]["values"].as_array().expect("values").clone();
    assert_eq!(values[0], 2.0, "a: (1 + 3) / 2");
    assert_eq!(values[1], 2.0);
    assert_eq!(values[13], Value::Null, "n has no rows");
    assert_eq!(values[14], Value::Null, "o has no rows");
    assert_eq!(values[15], 4.0, "Empty");
    assert_eq!(data["total"], Value::Null);

    let data = ok(&app, &t.admin, "orders", "measure=count_distinct:email&by=size").await["data"].clone();
    assert_eq!(data["horizontal"], true);
    assert_eq!(labels(&data), every);
    let values = data["series"][0]["values"].as_array().expect("values").clone();
    assert_eq!(values[0], 2, "a: two emails");
    assert_eq!(values[13], 0);
    assert_eq!(values[14], 0);
    let slices: i64 = values.iter().map(|v| v.as_i64().expect("a count")).sum();
    // 13 emails on sized rows plus z and n, with a@x.test on both `a` and `b`.
    assert_eq!(data["total"], 14);
    assert!(slices > 14, "{slices}");

    for measure in ["count", "sum:total"] {
        let data = ok(&app, &t.admin, "orders", &format!("measure={measure}&by=size")).await["data"].clone();
        let got = labels(&data);
        assert_eq!(got.len(), 13, "{measure}: {got:?}");
        assert_eq!(got[12], "Other", "{measure}: {got:?}");
    }

    // Averages and distinct counts don't add up, so their splits aren't stacked.
    for (measure, stacked) in [
        ("avg:total", false),
        ("count_distinct:email", false),
        ("count", true),
        ("sum:qty", true),
    ] {
        let data = ok(
            &app,
            &t.admin,
            "orders",
            &format!("measure={measure}&by=placed_at:day,status&range=7d"),
        )
        .await["data"]
            .clone();
        assert_eq!(data["stacked"], stacked, "{measure}");
    }
}

/// The engine's caps answer as they do for a declared metric.
#[laravel::test(app = app)]
async fn the_group_caps_hold(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    {
        let _caps = backroom::testing::lower_group_caps(2, 1_000);
        let reply = aggregate(&app, &t.admin, "orders", "measure=count&by=country").await;
        reply.assert_status(422);
        assert_eq!(key_of(&reply.json()), "metric.too_many_groups", "{}", reply.json());
    }
    if common::driver() == laravel::db::Driver::Sqlite {
        let _caps = backroom::testing::lower_group_caps(1_000, 2);
        let reply = aggregate(&app, &t.admin, "orders", "measure=sum:total&by=country").await;
        reply.assert_status(422);
        assert_eq!(key_of(&reply.json()), "metric.too_many_rows", "{}", reply.json());
    }
}

// --- Search over a belongs-to title -------------------------------------------------------------

mod searched {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};
    use laravel::time::Timestamp;

    use crate::m40_fixtures::{Customer, Stage};

    #[model(table = "m40_orders")]
    #[derive(Admin)]
    pub struct SearchedOrder {
        pub id: i64,
        pub title: String,
        pub status: Option<Stage>,
        pub country: Option<String>,
        pub total: laravel::numeric::Decimal,
        pub placed_at: Timestamp,
        pub customer_id: Option<i64>,
        #[belongs_to]
        pub customer: BelongsTo<Option<Customer>>,
    }

    #[backroom::resource]
    impl ModelResource for SearchedOrder {
        fn options(o: &mut Options<Self>) {
            o.slug("searched-orders")
                .search((SearchedOrder::title, SearchedOrder::customer_id));
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(SearchedOrder::country).filterable(true);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

fn searched_app() -> Application {
    common::configure_with(fx::panel().discover(concat!(module_path!(), "::searched"))).create()
}

/// A search that matches a belongs-to target's title reaches every read path.
#[laravel::test(app = searched_app)]
async fn a_belongs_to_title_search_reaches_every_read(app: Application) {
    fx::seed(&app).await;
    let acme = app
        .scope(async || {
            common::insert_rows(
                "m40_customers",
                vec![laravel::db::Values::new().set("name", "Acme".to_owned())],
            )
            .await?;
            laravel::db::table("m40_customers").value::<i64>("id").await
        })
        .await
        .expect("a customer")
        .expect("an id");
    app.scope(async move || {
        laravel::db::table("m40_orders")
            .filter(laravel::db::col("title").like("alpha%"))
            .update(laravel::db::Values::new().set("customer_id", acme))
            .await
    })
    .await
    .expect("linked");
    let t = fx::tokens(&app).await;
    let listed = app
        .get(format!("{}/resources/searched-orders?q=acme", fx::API))
        .token(&t.admin)
        .await;
    listed.assert_ok();
    let rows = listed.json()["data"].as_array().expect("rows").len() as u64;
    assert_eq!(rows, 4, "{}", listed.json());
    for query in [
        "measure=count",
        "measure=count&by=status",
        "measure=count&by=country",
        "measure=count&by=placed_at:day&range=30d",
        "measure=count&by=placed_at:day,status&range=30d",
        "measure=count&by=placed_at:day,country&range=30d",
    ] {
        let data = ok(&app, &t.admin, "searched-orders", &format!("{query}&q=acme")).await["data"].clone();
        let total = match data["kind"].as_str() {
            Some("value") => data["value"].as_u64(),
            _ => data["total"].as_u64(),
        };
        assert_eq!(total, Some(rows), "{query}: {data}");
    }
}

// --- Boot -------------------------------------------------------------------------------------

/// Declarations that boot or don't, each discovered alone.
mod cases {
    macro_rules! case {
        ($module:ident, |$o:ident| $options:block) => {
            pub mod $module {
                #[allow(unused_imports)]
                use backroom::prelude::*;
                use laravel::model::model;

                #[model(table = "m40_orders")]
                #[derive(Admin)]
                pub struct Row {
                    pub id: i64,
                    pub title: String,
                    pub status: Option<crate::m40_fixtures::Stage>,
                    pub size: Option<crate::m40_fixtures::Size>,
                    pub total: laravel::numeric::Decimal,
                    pub placed_at: laravel::time::Timestamp,
                }

                #[backroom::resource]
                impl ModelResource for Row {
                    fn options($o: &mut Options<Self>) $options
                }
            }
        };
    }

    /// A large table whose status and placement date are filterable again.
    macro_rules! large_case {
        ($module:ident, |$a:ident| $aggregates:expr) => {
            pub mod $module {
                use backroom::prelude::*;
                use laravel::model::model;

                #[model(table = "m40_orders")]
                #[derive(Admin)]
                pub struct Row {
                    pub id: i64,
                    pub status: Option<crate::m40_fixtures::Stage>,
                    pub placed_at: laravel::time::Timestamp,
                }

                #[backroom::resource]
                impl ModelResource for Row {
                    fn options(o: &mut Options<Self>) {
                        o.large_table().aggregates(|$a| $aggregates);
                    }

                    fn fields(f: &mut Fields<Self>) {
                        f.field(Row::status).filterable(true);
                        f.field(Row::placed_at).filterable(true);
                    }
                }
            }
        };
    }

    case!(contradicted, |o| {
        o.aggregates(|a| a).aggregates_off();
    });
    case!(large_without_dimensions, |o| {
        o.large_table().aggregates(|a| a);
    });
    large_case!(large_without_a_date, |a| a.dimensions((Row::status,)));
    large_case!(large_with_a_date, |a| a.dimensions((Row::status, Row::placed_at)));
    large_case!(large_all_time, |a| a.dimensions((Row::status,)).all_time());
    case!(unfilterable_dimension, |o| {
        o.aggregates(|a| a.dimensions((Row::title,)));
    });
    case!(declared_fine, |o| {
        o.aggregates(|a| {
            a.dimensions((Row::status, Row::placed_at))
                .measures((Row::total,))
                .roles(["admin"])
                .per_hour(5)
                .timeout(std::time::Duration::from_secs(2))
        });
    });

    case!(per_hour_above_agents, |o| {
        o.aggregates(|a| a.per_hour(100));
    });
    case!(per_hour_above_both, |o| {
        o.aggregates(|a| a.per_hour(5_000));
    });

    macro_rules! metric_case {
        ($module:ident, $metric:expr) => {
            pub mod $module {
                use backroom::prelude::*;
                use laravel::model::model;

                #[model(table = "m40_orders")]
                #[derive(Admin)]
                pub struct Row {
                    pub id: i64,
                    pub status: Option<crate::m40_fixtures::Stage>,
                    pub size: Option<crate::m40_fixtures::Size>,
                    pub total: laravel::numeric::Decimal,
                }

                #[backroom::resource]
                impl ModelResource for Row {
                    fn metrics() -> Metrics<Self> {
                        metrics![$metric]
                    }
                }
            }
        };
    }

    metric_case!(
        avg_bars,
        Metric::partition("Average by size", Row::size)
            .avg_of(Row::total)
            .horizontal()
    );
    metric_case!(
        avg_donut,
        Metric::partition("Average by status", Row::status).avg_of(Row::total)
    );
    metric_case!(
        avg_top,
        Metric::partition("Average by status", Row::status)
            .avg_of(Row::total)
            .horizontal()
            .top(3)
    );
    metric_case!(
        distinct_bars,
        Metric::partition("Distinct by size", Row::size)
            .distinct_of(Row::total)
            .horizontal()
    );
}

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn boot_panel() -> BackroomPanel {
    BackroomPanel::new("m40-boot").admin_roles(["admin"])
}

async fn boot_error(panel: BackroomPanel) -> String {
    boot_app(panel)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn boots(panel: BackroomPanel) {
    boot_app(panel).create().boot().await.expect("boots");
}

/// A subscriber that keeps every event's fields as text.
struct Capture(std::sync::Arc<std::sync::Mutex<String>>);

impl tracing::field::Visit for Capture {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let mut log = self.0.lock().unwrap();
        log.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut Capture(std::sync::Arc::clone(&self.0)));
        self.0.lock().unwrap().push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// What booting `panel` logs, line by line.
async fn boot_log(panel: BackroomPanel) -> Vec<String> {
    let log: std::sync::Arc<std::sync::Mutex<String>> = std::sync::Arc::default();
    let guard = tracing::subscriber::set_default(Capture(std::sync::Arc::clone(&log)));
    boots(panel).await;
    drop(guard);
    let log = log.lock().unwrap().clone();
    log.lines()
        .filter(|line| line.contains("per_hour("))
        .map(str::to_owned)
        .collect()
}

/// A resource's `per_hour` above the panel's limits is logged at boot once for each limit it
/// exceeds (1,000 an hour for people and 60 for agents by default), naming which.
#[laravel::test]
async fn boot_warns_about_each_panel_limit_a_resource_exceeds() {
    let module =
        |case: &str| -> &'static str { Box::leak(format!("{}::cases::{case}", module_path!()).into_boxed_str()) };
    let agents = boot_log(boot_panel().discover(module("per_hour_above_agents"))).await;
    assert_eq!(agents.len(), 1, "{agents:?}");
    assert!(
        agents[0].contains("`per_hour(100)`") && agents[0].contains("for agents (60 an hour)"),
        "{agents:?}"
    );
    let both = boot_log(boot_panel().discover(module("per_hour_above_both"))).await;
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both[0].contains("for people (1000 an hour)"), "{both:?}");
    assert!(both[1].contains("for agents (60 an hour)"), "{both:?}");
    assert!(
        boot_log(boot_panel().discover(module("declared_fine")))
            .await
            .is_empty()
    );
}

/// A declared per-value average passes boot; without `.horizontal()`, or with `.top(n)`, it doesn't.
#[laravel::test]
async fn a_declared_average_partition_needs_horizontal_bars_and_no_top() {
    let module = |case: &str| format!("{}::cases::{case}", module_path!());
    for case in ["avg_bars", "distinct_bars"] {
        boots(boot_panel().discover(Box::leak(module(case).into_boxed_str()))).await;
    }
    let error = boot_error(boot_panel().discover(Box::leak(module("avg_donut").into_boxed_str()))).await;
    assert!(error.contains("need `.horizontal()` and no `.top(n)`"), "{error}");
    boot_error(boot_panel().discover(Box::leak(module("avg_top").into_boxed_str()))).await;
}

/// Every problem in an Explore declaration, all reported at once.
#[laravel::test]
async fn explore_declarations_are_checked_at_boot() {
    let module =
        |case: &str| -> &'static str { Box::leak(format!("{}::cases::{case}", module_path!()).into_boxed_str()) };
    for (case, message) in [
        (
            "contradicted",
            "both `aggregates(..)` and `aggregates_off()` are declared",
        ),
        (
            "large_without_dimensions",
            "a `large_table()` resource needs `dimensions(..)` to explore",
        ),
        (
            "large_without_a_date",
            "a `large_table()` resource needs a date among its `dimensions(..)`, or `all_time()`",
        ),
        ("unfilterable_dimension", "dimension `title` isn't filterable"),
    ] {
        let error = boot_error(boot_panel().discover(module(case))).await;
        assert!(error.contains(message), "{case}: {error}");
    }
    for case in ["declared_fine", "large_with_a_date", "large_all_time"] {
        boots(boot_panel().discover(module(case))).await;
    }

    let unfilterable: Vec<FieldDef> = fx::probe_fields()
        .into_iter()
        .map(|field| {
            if field.name == "label" {
                FieldDef::new("label", FieldType::String)
            } else {
                field
            }
        })
        .collect();
    let declared = AggregatesDef::new()
        .dimensions(["nope", "token", "opened", "label", "seen_at"])
        .measures(["ghost", "blob", "amount"])
        .roles(["admin", "", "admin"])
        .per_hour(0)
        .timeout(Duration::from_millis(50))
        .all_time();
    let error = boot_error(boot_panel().resource(fx::probes_with(unfilterable, declared))).await;
    for message in [
        "dimension `nope` isn't a field",
        "dimension `token` can't be grouped by",
        "dimension `opened` can't be grouped by",
        "dimension `label` isn't filterable",
        "measure `ghost` isn't a field",
        "measure `blob` can't be measured",
        "`timeout` takes 100 ms to 20 s",
        "`per_hour` must be at least 1",
        "`roles` has an empty role",
        "`roles` lists `admin` twice",
        "`all_time()` applies to `large_table()` resources",
    ] {
        assert!(error.contains(message), "{message}: {error}");
    }
    assert!(!error.contains("seen_at"), "{error}");
    assert!(!error.contains("`amount`"), "{error}");

    let too_long = AggregatesDef::new().timeout(Duration::from_secs(21));
    let error = boot_error(boot_panel().resource(fx::probes(too_long))).await;
    assert!(error.contains("`timeout` takes 100 ms to 20 s"), "{error}");

    let error = boot_error(boot_panel().resource(Health)).await;
    assert!(
        error.contains("`aggregates(..)` needs a store that counts, aggregates and filters"),
        "{error}"
    );
}

/// A store that can't count or filter, with Explore declared on it.
struct Health;

impl Resource for Health {
    type Store = common::HealthStore;

    fn slug(&self) -> &'static str {
        "health"
    }
    fn label(&self) -> &'static str {
        "Check"
    }
    fn plural_label(&self) -> &'static str {
        "Checks"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("status", FieldType::String).filterable(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &common::HealthStore
    }
    fn aggregates(&self) -> AggregatesDef {
        AggregatesDef::new()
    }
}
