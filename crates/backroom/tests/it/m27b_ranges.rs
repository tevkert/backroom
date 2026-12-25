//! `Days(n)` and board date periods take 1 to 730 days at every place that checks them.

use crate::common::{self, token};

use backroom::prelude::*;
use futures::future::BoxFuture;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::civil;

const API: &str = "/api/admin/v2";

#[model(table = "m27b_range_sales")]
#[derive(Admin)]
pub struct Sale {
    pub id: i64,
    pub amount: i64,
    pub sold_on: civil::Date,
}

#[backroom::resource]
impl ModelResource for Sale {
    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Sales")
                .over(Sale::sold_on)
                .ranges([Range::Days(30), Range::Days(730)])
                .default_range(Range::Days(30))
                .on_dashboard(),
        ]
    }
}

/// Echoes the board period it was given.
#[backroom::widget(roles("admin"), filters("period"), ranges(Days(730)))]
async fn period_echo(_: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let days = q
        .filters()
        .period("period")
        .and_then(|(start, end)| start.until(end).ok())
        .map_or(0, |span| span.get_days());
    Ok(ValueCard::count(u64::try_from(days).unwrap_or_default()))
}

fn panel() -> BackroomPanel {
    common::panel().discover(module_path!()).dashboard(|d| {
        d.filter(BoardFilter::dates("period", "Period").default(Range::Days(730)))
            .widget(period_echo)
            .rest()
    })
}

#[laravel::test]
async fn seven_hundred_thirty_days_are_accepted_and_731_refused_on_requests() {
    let app = common::configure_with(panel()).create();
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;

    let ok = app
        .get(format!("{API}/metrics/sales/sales?range=730d"))
        .token(&admin)
        .await;
    ok.assert_ok();
    let refused = app
        .get(format!("{API}/metrics/sales/sales?range=731d"))
        .token(&admin)
        .await;
    refused.assert_status(422);

    // 2024-01-01..2025-12-30 is 730 days, end inclusive; one more day is refused.
    let widest = app
        .get(format!(
            "{API}/widgets/period-echo?filter[period]=2024-01-01..2025-12-30"
        ))
        .token(&admin)
        .await;
    widest.assert_ok();
    assert_eq!(widest.json()["data"]["data"]["value"], 730, "{}", widest.json());
    let over = app
        .get(format!(
            "{API}/widgets/period-echo?filter[period]=2024-01-01..2025-12-31"
        ))
        .token(&admin)
        .await;
    over.assert_status(422);

    // The board's own default is the widest preset.
    let default = app.get(format!("{API}/widgets/period-echo")).token(&admin).await;
    default.assert_ok();
    assert_eq!(default.json()["data"]["data"]["value"], 730, "{}", default.json());
}

// --- boot ----------------------------------------------------------------------------------------

#[model(table = "m27b_range_boot")]
#[derive(Admin)]
pub struct Booted {
    pub id: i64,
    pub made_on: civil::Date,
}

#[backroom::resource]
impl ModelResource for Booted {}

/// A hand-written widget whose ranges reach the boot validator (the macro checks its own).
struct Wide(&'static [Range]);

impl Widget for Wide {
    fn id(&self) -> &'static str {
        "wide"
    }
    fn title(&self) -> &'static str {
        "Wide"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn shape(&self) -> Shape {
        Shape::Value
    }
    fn ranges(&self) -> &'static [Range] {
        self.0
    }
    fn resolve<'a>(&'a self, _: &'a AdminContext, _: &'a WidgetQuery) -> BoxFuture<'a, backroom::Result<WidgetData>> {
        Box::pin(async { Ok(WidgetData::Value(ValueCard::count(1))) })
    }
}

fn application(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn boot_panel() -> BackroomPanel {
    BackroomPanel::new("m27b")
        .admin_roles(["admin"])
        .discover(module_path!())
}

async fn boot(panel: BackroomPanel) -> Result<(), String> {
    application(panel)
        .create()
        .boot()
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[laravel::test]
async fn widget_and_board_ranges_take_up_to_730_days_at_boot() {
    static OK: [Range; 1] = [Range::Days(730)];
    static OVER: [Range; 1] = [Range::Days(731)];
    boot(boot_panel().dashboard(|d| d.widget(Wide(&OK)).rest()))
        .await
        .expect("730 boots");
    let error = boot(boot_panel().dashboard(|d| d.widget(Wide(&OVER)).rest()))
        .await
        .expect_err("731 is refused");
    assert!(error.contains("must be 1 to 730 days"), "{error}");

    let error = boot(boot_panel().dashboard(|d| {
        d.filter(BoardFilter::dates("period", "Period").default(Range::Days(731)))
            .rest()
    }))
    .await
    .expect_err("a 731-day default is refused");
    assert!(error.contains("1 to 730 days"), "{error}");
}
