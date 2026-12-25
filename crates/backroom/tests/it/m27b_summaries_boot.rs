//! Boot refuses a trend's header summaries that its buckets can't compute. Each case lives in its
//! own module, which its panel discovers alone.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

macro_rules! case {
    ($module:ident, $table:literal, $metric:expr) => {
        mod $module {
            use backroom::prelude::*;
            use laravel::model::model;
            use laravel::time::Timestamp;

            #[model(table = $table)]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub status: bool,
                pub quantity: i64,
                pub at: Timestamp,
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

case!(
    good,
    "m27b_summaries_good",
    Metric::trend("Basket", Row::at).avg_of(Row::quantity).summary((
        ChartSummary::avg(),
        ChartSummary::median(),
        ChartSummary::p(95)
    ))
);
case!(
    average_total,
    "m27b_summaries_average_total",
    Metric::trend("Basket", Row::at)
        .avg_of(Row::quantity)
        .summary((ChartSummary::total(), ChartSummary::avg()))
);
case!(
    partition,
    "m27b_summaries_partition",
    Metric::partition("Status", Row::status).summary(ChartSummary::max())
);
case!(
    split_lines,
    "m27b_summaries_split_lines",
    Metric::trend("Rows", Row::at)
        .split_by(Row::status)
        .line()
        .summary(ChartSummary::max())
);
case!(
    partial_alone,
    "m27b_summaries_partial_alone",
    Metric::trend("Rows", Row::at).include_partial()
);
case!(
    percentile,
    "m27b_summaries_percentile",
    Metric::trend("Rows", Row::at).summary(ChartSummary::p(99.999))
);

fn application(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m27b-summaries")
        .admin_roles(["admin"])
        .discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

#[laravel::test]
async fn header_summaries_that_buckets_can_compute_boot() {
    application(concat!(module_path!(), "::good"))
        .create()
        .boot()
        .await
        .expect("boots");
}

#[laravel::test]
async fn header_summaries_that_buckets_cant_compute_fail_boot() {
    for (module, expected) in [
        (
            concat!(module_path!(), "::average_total"),
            "metric `basket`: an average trend has no total; use avg(), median(), min(), max(), or p(…)",
        ),
        (
            concat!(module_path!(), "::partition"),
            "metric `status`: only a trend declares summary()",
        ),
        (
            concat!(module_path!(), "::split_lines"),
            "metric `rows`: a split line trend isn't stacked, so it can't compute bucket summaries",
        ),
        (
            concat!(module_path!(), "::partial_alone"),
            "metric `rows`: include_partial() only applies to a trend with summary()",
        ),
        (
            concat!(module_path!(), "::percentile"),
            "metric `rows`: a percentile takes at most two decimal places (0.01 to 99.99)",
        ),
    ] {
        let error = application(module)
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string();
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
        assert!(error.contains("metric"), "{error}");
    }
}
