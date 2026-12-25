use crate::common;
use backroom::prelude::*;
use laravel::{
    db::{self, AssertSqlSafe},
    model::model,
    numeric::Decimal,
    testing::prelude::*,
    time::civil::Date,
};
use serde_json::Value;
use std::sync::{Arc, Mutex};

#[model(table = "m67_amounts")]
#[derive(Admin)]
pub struct Amount {
    pub id: i64,
    pub day: Date,
    pub a: Option<Decimal>,
    pub b: Option<Decimal>,
    pub c: Option<Decimal>,
    pub n: Option<Decimal>,
}
#[backroom::resource]
impl ModelResource for Amount {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::sum("A", Amount::a),
            Metric::sum("Listed A", Amount::a).sync_list(),
            Metric::trend("Daily A", Amount::day)
                .sum_of(Amount::a)
                .ranges([Range::Today]),
            Metric::sum("B", Amount::b),
            Metric::sum("Listed B", Amount::b).sync_list(),
            Metric::trend("Daily B", Amount::day)
                .sum_of(Amount::b)
                .ranges([Range::Today]),
            Metric::sum("C", Amount::c),
            Metric::sum("Listed C", Amount::c).sync_list(),
            Metric::trend("Daily C", Amount::day)
                .sum_of(Amount::c)
                .ranges([Range::Today]),
        ]
    }
}
fn app() -> Application {
    let url = common::scratch().with_sql(vec![
        "CREATE TABLE m67_amounts (id BIGINT PRIMARY KEY, day DATE NOT NULL, a DECIMAL(18,2), b DECIMAL(18,4), c DECIMAL(18,15), n NUMERIC)".into()
    ]).leave();
    common::configure_on(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .discover(module_path!()),
        &url,
    )
    .create()
}

async fn seed(column: &str, values: &[&str]) {
    let conn = db::default_connection().unwrap();
    conn.query("DELETE FROM m67_amounts").statement().await.unwrap();
    let day = &laravel::time::Timestamp::now().to_string()[..10];
    for (id, value) in values.iter().enumerate() {
        conn.query(AssertSqlSafe(format!(
            "INSERT INTO m67_amounts (id,day,{column}) VALUES ({id},'{day}',{value})"
        )))
        .statement()
        .await
        .unwrap();
    }
}

fn digits(v: &Value) -> Option<String> {
    v.as_str()
        .map(|text| text.parse::<Decimal>().unwrap().normalized().to_string())
}

#[laravel::test(app = app)]
async fn sums_counts_and_metrics(app: Application) {
    app.command("migrate").await.assert_successful();
    let token = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    for (column, values, expected) in [
        (
            "a",
            &["9999999999999.99", "0.01", "0.01"][..],
            Some("10000000000000.01"),
        ),
        ("a", &["0.29", "0.29", "0.29"], Some("0.87")),
        ("a", &["0.10", "0.20", "NULL"], Some("0.3")),
        ("a", &["-1.10", "-0.20"], Some("-1.3")),
        ("b", &["1234.5678"], Some("1234.5678")),
        ("c", &["0.123456789012345"], Some("0.123456789012345")),
        ("a", &[], None),
        ("a", &["NULL", "NULL"], None),
    ] {
        app.scope(async || {
            seed(column, values).await;
            let rt = backroom::panel().await.unwrap();
            let ctx = rt.context(Actor::human("user:admin").roles(["admin"]), Surface::Api, "test");
            let store = rt.resource("amounts").unwrap().store();
            let log = Arc::new(Mutex::new(Vec::new()));
            let queries = log.clone();
            db::listen(move |q| queries.lock().unwrap().push(q.sql.clone()));
            let sum = store
                .aggregate(&ctx, AggregateOp::Sum, column.into(), None)
                .await
                .unwrap();
            assert_eq!(
                sum.as_ref().and_then(digits).as_deref(),
                expected,
                "aggregate {values:?} {sum:?}"
            );
            let (total, count) = store
                .aggregate_with_rows(&ctx, AggregateOp::Sum, column.into(), None)
                .await
                .unwrap();
            assert_eq!(total, sum);
            assert_eq!(count, Some(values.len() as u64));
            let n = values.iter().filter(|v| **v != "NULL").count() as u64;
            for op in [AggregateOp::Sum, AggregateOp::Avg] {
                let rows = store
                    .buckets(&ctx, op, Some(column.into()), "day".into(), None)
                    .await
                    .unwrap();
                assert_eq!(rows.len(), usize::from(!values.is_empty()));
                if let Some(row) = rows.first() {
                    assert_eq!(row.count, n);
                    assert_eq!(digits(&row.value).as_deref(), Some(expected.unwrap_or("0")));
                }
            }
            if common::driver() == db::Driver::Sqlite {
                let queries = log.lock().unwrap();
                assert_eq!(
                    queries.iter().filter(|sql| sql.to_lowercase().contains("sum(")).count(),
                    4,
                    "{queries:?}"
                );
            }
            let avg = store
                .aggregate(&ctx, AggregateOp::Avg, column.into(), None)
                .await
                .unwrap();
            if let Some(sum) = expected {
                let target = sum.parse::<f64>().unwrap() / n as f64;
                assert!((avg.unwrap().as_f64().unwrap() - target).abs() <= 1e-12 * target.abs().max(1.0));
            } else {
                assert_eq!(avg, None);
            }
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
        let reply = app.get("/api/admin/v2/metrics/amounts").token(&token).await;
        reply.assert_ok();
        let body = reply.json();
        let data = |name: &str| {
            &body["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["metric"] == name)
                .unwrap()["data"]
        };
        for name in [column.to_string(), format!("listed_{column}")] {
            let value = &data(&name)["value"];
            let expected = if values.is_empty() { Some("0") } else { expected };
            assert_eq!(digits(value).as_deref(), expected, "{name} {body}");
            assert_eq!(value.is_null(), expected.is_none());
        }
        let chart = data(&format!("daily_{column}"));
        let point = &chart["series"][0]["values"][0];
        assert_eq!(digits(point).as_deref(), Some(expected.unwrap_or("0")), "{chart}");
    }
}

#[derive(Clone, Default)]
struct Warnings(Arc<std::sync::atomic::AtomicUsize>);
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Warnings {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "backroom::model_store::decimal"
            && *event.metadata().level() == tracing::Level::WARN
        {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[laravel::test(app = app)]
async fn unproven_sums_keep_the_native_result_or_error(app: Application) {
    use tracing_subscriber::prelude::*;
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(warnings.clone()));
    let sqlite = common::driver() == db::Driver::Sqlite;
    let mut cases = vec![("a", &["0.29"][..]), ("n", &["1", "2"])];
    // The other engines enforce precision and scale on insert. Only SQLite
    // can store these values in this decimal column.
    if sqlite {
        cases.extend([
            ("a", &["0.125"][..]),
            ("a", &["0.005", "0.005"]),
            ("a", &["10000000000000.5"]),
            ("a", &["92233720368547759"]),
            ("a", &["-9223372036854775808"]),
            ("a", &["92233720368547758", "92233720368547758"]),
            ("a", &["92233720368547758", "92233720368547758", "-92233720368547758"]),
            ("a", &["9223372036854775807", "1"]),
            ("a", &["'oops'"]),
        ]);
    }
    app.scope(async || {
        let rt = backroom::panel().await.unwrap();
        let ctx = rt.context(Actor::human("user:admin").roles(["admin"]), Surface::Api, "test");
        let store = rt.resource("amounts").unwrap().store();
        for (index, (column, values)) in cases.into_iter().enumerate() {
            seed(column, values).await;
            let native = db::table("m67_amounts")
                .sum::<Decimal>(column)
                .await
                .map(|sum| sum.map(|x| Value::String(x.to_string())))
                .map_err(BackroomError::from_laravel);
            let one = store.aggregate(&ctx, AggregateOp::Sum, column.into(), None).await;
            let with_rows = store
                .aggregate_with_rows(&ctx, AggregateOp::Sum, column.into(), None)
                .await
                .map(|row| row.0);
            let daily = store
                .buckets(&ctx, AggregateOp::Sum, Some(column.into()), "day".into(), None)
                .await
                .map(|rows| Some(rows[0].value.clone()));
            for actual in [one, with_rows, daily] {
                // Diagnostics include the SQL, which differs by the extra count and grouping.
                let diagnostic =
                    |error: &BackroomError| format!("{error:?}").split(" (Connection:").next().unwrap().to_owned();
                assert_eq!(
                    actual.as_ref().map_err(diagnostic),
                    native.as_ref().map_err(diagnostic),
                    "{values:?}"
                );
            }
            assert_eq!(
                warnings.0.load(std::sync::atomic::Ordering::Relaxed),
                if sqlite { index.min(2) } else { 0 },
                "{values:?}"
            );
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}
