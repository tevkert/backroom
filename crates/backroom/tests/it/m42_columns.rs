//! Column comparisons: a clause comparing two columns of a row selects the same rows on every
//! database (nulls on either side never match), and a reader who can't read either column can't
//! use it.

use crate::m42_fixtures::{self as fx, API};

use backroom::prelude::*;
use backroom::security::FilterExpr;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;
use serde_json::Value;

async fn view(app: &Application, token: &str, name: &str) -> Vec<String> {
    fx::sorted_titles(&fx::get(app, token, &format!("/resources/purchases?view={name}&per_page=100")).await)
}

#[laravel::test(app = fx::app)]
async fn each_operator_selects_the_same_rows_everywhere(app: Application) {
    fx::purchases(
        &app,
        vec![
            fx::row("q5c3").set("qty", 5_i64).set("cap", 3_i64),
            fx::row("q5c5").set("qty", 5_i64).set("cap", 5_i64),
            fx::row("q3c5").set("qty", 3_i64).set("cap", 5_i64),
            fx::row("q5cnull").set("qty", 5_i64),
            fx::row("t10b9.99").set("total", "10.00").set("budget", "9.99"),
            fx::row("t10.5b10.50").set("total", "10.5").set("budget", "10.50"),
            fx::row("t1b2").set("total", "1.00").set("budget", "2.00"),
            fx::row("w2.5t2.25").set("weight", 2.5).set("total", "2.25"),
            fx::row("w2t2").set("weight", 2.0).set("total", "2.00"),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    assert_eq!(view(&app, &admin, "over_cap").await, ["q5c3"]);
    assert_eq!(view(&app, &admin, "at_cap").await, ["q5c5"]);
    assert_eq!(view(&app, &admin, "under_cap").await, ["q3c5"]);
    // A null on either side never matches, `col_ne` included.
    assert_eq!(view(&app, &admin, "not_cap").await, ["q3c5", "q5c3"]);
    // Decimals by value, whatever their scale.
    assert_eq!(view(&app, &admin, "over_budget").await, ["t10b9.99"]);
    assert_eq!(view(&app, &admin, "within_budget").await, ["t10.5b10.50", "t1b2"]);
    assert_eq!(view(&app, &admin, "budget_reached").await, ["t10.5b10.50", "t10b9.99"]);
    // A float against a decimal.
    assert_eq!(view(&app, &admin, "heavier_than_total").await, ["w2.5t2.25"]);
}

async fn refused(app: &Application, token: &str, path: &str) -> (u16, Value) {
    let response = app.get(format!("{API}{path}")).token(token).await;
    let mut body: Value = response.json();
    body["error"]["trace_id"] = Value::Null;
    (response.status().as_u16(), body)
}

#[laravel::test(app = fx::app)]
async fn a_comparison_with_a_hidden_column_is_out_of_reach(app: Application) {
    fx::purchases(&app, vec![fx::row("a").set("qty", 1_i64).set("risk", 9_i64)]).await;
    let admin = fx::admin(&app).await;
    let member = fx::member(&app).await;
    let bot = fx::bot(&app).await;
    assert_eq!(view(&app, &admin, "risk_over_qty").await, ["a"]);
    for token in [&member, &bot] {
        let (status, hidden) = refused(&app, token, "/resources/purchases?view=risk_over_qty").await;
        let (_, unknown) = refused(&app, token, "/resources/purchases?view=nope").await;
        assert_eq!(status, 403);
        assert_eq!(
            hidden.to_string().replace("risk_over_qty", "nope"),
            unknown.to_string(),
            "a view the reader can't use answers as an unknown one"
        );
        let views = fx::get(&app, token, "/resources/purchases/views").await;
        assert!(!views.to_string().contains("risk_over_qty"), "{views}");
    }
    // A Rust caller's comparison naming a hidden column answers as an unknown field does.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let columns = |right: &str| {
        serde_json::from_value::<FilterExpr>(serde_json::json!({
            "op": "columns", "left": "qty", "cmp": "lt", "right": right
        }))
        .expect("a comparison")
    };
    let hidden = answer(&app, &runtime, columns("risk")).await;
    let unknown = answer(&app, &runtime, columns("nope")).await;
    assert_eq!(hidden.replace("risk", "nope"), unknown);
}

async fn answer(app: &Application, runtime: &backroom::PanelRuntime, filter: FilterExpr) -> String {
    app.scope(async || {
        let ctx = runtime.context(Actor::human("user:m42-member").roles(["member"]), Surface::Api, "t");
        let mut request = ListRequest::default();
        request.filter = Some(filter);
        enforce::list(runtime, &ctx, "purchases", request)
            .await
            .expect_err("refused")
            .to_string()
    })
    .await
}
