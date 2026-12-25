//! Boot refuses metric bindings and caches that can't work. Each bad metric lives on its own
//! model in its own module, discovered only by the test that boots it.

use std::time::Duration;

use backroom::prelude::*;
use laravel::testing::prelude::*;

use crate::common;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Small,
    Large,
}

macro_rules! bad_metric {
    ($module:ident, $table:literal, $metric:expr) => {
        pub mod $module {
            use super::*;
            use laravel::model::model;
            use laravel::time::{Timestamp, civil};

            #[model(table = $table)]
            #[derive(Admin)]
            pub struct Thing {
                pub id: i64,
                pub kind: super::Kind,
                pub label: String,
                pub day: civil::Date,
                pub created_at: Timestamp,
                pub updated_at: Timestamp,
            }

            #[backroom::resource]
            impl ModelResource for Thing {
                fn fields(f: &mut Fields<Self>) {
                    f.field(Thing::id);
                    f.field(Thing::kind);
                    f.field(Thing::label);
                    f.field(Thing::day);
                }

                fn metrics() -> Metrics<Self> {
                    metrics![$metric]
                }
            }
        }
    };
}

bad_metric!(
    unranged,
    "m19b_unranged",
    Metric::count("Things").dates_from("period").on_dashboard()
);
bad_metric!(
    compared,
    "m19b_compared",
    Metric::trend("Things", Thing::day)
        .ranges([Range::Days(7)])
        .compare_previous()
        .dates_from("period")
        .on_dashboard()
);
bad_metric!(
    polled,
    "m19b_polled",
    Metric::count("Things")
        .poll(Duration::from_secs(10))
        .cache_for(Duration::from_secs(60))
);
bad_metric!(
    dated_select,
    "m19b_dated_select",
    Metric::count("Things")
        .over(Thing::day)
        .ranges([Range::Days(7)])
        .filter_by("period", Thing::kind)
        .on_dashboard()
);
bad_metric!(
    foreign_option,
    "m19b_foreign_option",
    Metric::count("Things")
        .over(Thing::day)
        .ranges([Range::Days(7)])
        .filter_by("size", Thing::kind)
        .on_dashboard()
);
bad_metric!(
    cached,
    "m19b_cached",
    Metric::count("Things")
        .cache_for(Duration::from_secs(60))
        .on_dashboard()
);

async fn boot_error(module: &str, store: &str, filters: Vec<BoardFilter>) -> String {
    let module = format!("{}::{module}", module_path!());
    let panel = common::panel()
        .discover(module)
        .dashboard(move |d| filters.iter().cloned().fold(d, |d, filter| d.filter(filter)).rest());
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("CACHE_STORE", store),
        ])
        .with_providers(move |providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn period() -> BoardFilter {
    BoardFilter::dates("period", "Period")
}

#[laravel::test]
async fn boot_refuses_bindings_and_caches_that_cant_work() {
    for (module, store, filters, expected) in [
        ("unranged", "memory", vec![period()], "ranged value metric"),
        ("compared", "memory", vec![period()], "compare_previous"),
        ("polled", "memory", vec![], "`poll` can't be shorter than `cache_for`"),
        ("dated_select", "memory", vec![period()], "names a dates filter"),
        (
            "foreign_option",
            "memory",
            vec![BoardFilter::select("size", "Size").options([("small", "Small"), ("huge", "Huge")])],
            "option `huge` isn't a value of `kind`",
        ),
        ("cached", "discard", vec![], "discards values"),
    ] {
        let error = boot_error(module, store, filters).await;
        assert!(error.contains(expected), "{module}: {expected}: {error}");
    }
}
