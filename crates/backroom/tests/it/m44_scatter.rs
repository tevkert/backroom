//! A scatter widget on the items route: its points, labels and axis formats go out as the wire
//! contract describes them (the harness checks every reply against it).

use crate::common;

use backroom::data::Series;
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

const API: &str = "/api/admin/v2";

/// Price against margin, one series per shelf.
#[backroom::widget(roles("admin"))]
async fn spread(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ChartData> {
    Ok(ChartData::scatter()
        .x_format(Format::currency("EUR"))
        .format(Format::percent())
        .x_label("Price")
        .y_label("Margin")
        .with_series(Series::points(
            "Mugs",
            [
                ScatterPoint::new(Num::Decimal("4.50".into()), 0.4).label("Blue mug"),
                ScatterPoint::new(9, 0.25),
            ],
        ))
        .with_series(Series::points(
            "Cups",
            [ScatterPoint::new(3, 0.5).label("Espresso cup")],
        ))
        .with_table())
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .page(Page::new("charts", "Charts").widget(spread)),
    )
    .create()
}

#[laravel::test(app = app)]
async fn a_scatter_widget_goes_out_as_the_contract_says(app: Application) {
    let admin = common::token(&app, "user:m44-admin", ActorKind::Human, &["admin"]).await;
    let items = app.get(format!("{API}/pages/charts/items")).token(&admin).await;
    items.assert_ok();
    let data = &items.json()["data"][0]["data"];
    assert_eq!(data["chart"], "scatter", "{data}");
    assert_eq!(data["x"], json!({ "type": "number" }));
    assert_eq!(data["x_label"], "Price");
    assert_eq!(data["y_label"], "Margin");
    assert_eq!(data["x_format"]["type"], "currency");
    assert_eq!(
        data["series"][0]["points"][0],
        json!({ "x": "4.50", "y": 0.4, "label": "Blue mug" })
    );
    assert_eq!(data["series"][1]["points"][0]["label"], "Espresso cup");
}
