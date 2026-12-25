//! The typed helpers: `ColumnSort` and
//! `rows_typed`, `Clause::all_of`, and `BoardFilters::date_clause` / `in_clause` on the panel's
//! clock.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

const API: &str = "/api/admin/v2";

#[model(table = "m27b_visits")]
#[derive(Admin)]
pub struct Seen {
    pub id: i64,
    pub visitor: String,
    pub price: laravel::numeric::Decimal,
    pub at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Seen {}

/// The two newest visits by `at`, typed: their visitors as the card's label.
#[backroom::widget(roles("admin"), reads(Seen::at, Seen::visitor))]
async fn newest(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let rows = q
        .data::<Seen>(ctx)
        .rows_typed((Seen::visitor, Seen::at), None, ColumnSort::desc(Seen::at), 2)
        .await?;
    let names: Vec<String> = rows.iter().filter_map(|row| row.get(Seen::visitor)).collect();
    let mut card = ValueCard::count(names.len() as u64);
    card.label = Some(names.join(","));
    Ok(card)
}

/// Sorted by `visitor`, a declared column the list doesn't offer for sorting: allowed.
#[backroom::widget(roles("admin"), reads(Seen::visitor))]
async fn by_visitor(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let rows = q
        .data::<Seen>(ctx)
        .rows_typed((Seen::visitor,), None, ColumnSort::asc(Seen::visitor), 2)
        .await?;
    Ok(ValueCard::count(rows.len() as u64))
}

/// `all_of([])` is every row; `all_of([a, b])` both.
#[backroom::widget(roles("admin"), reads(Seen::visitor))]
async fn everyone(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let scoped = q.data::<Seen>(ctx);
    let all = scoped.count(Some(Clause::all_of([]))).await?;
    let both = scoped
        .count(Some(Clause::all_of([
            field(Seen::visitor).ne("a".to_owned()),
            field(Seen::visitor).ne("b".to_owned()),
        ])))
        .await?;
    Ok(ValueCard::count(all * 100 + both))
}

/// Visits within the board period and the chosen visitors.
#[backroom::widget(roles("admin"), reads(Seen::at, Seen::visitor), filters("period", "who"))]
async fn chosen(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let filters = q.filters();
    let clause = Clause::all_of(
        [
            filters.date_clause("period", Seen::at)?,
            filters.in_clause("who", Seen::visitor)?,
        ]
        .into_iter()
        .flatten(),
    );
    Ok(ValueCard::count(q.data::<Seen>(ctx).count(Some(clause)).await?))
}

/// A dates clause asked of the select filter: an item bug.
#[backroom::widget(roles("admin"), reads(Seen::at), filters("who"))]
async fn mixed_up(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let clause = q.filters().date_clause("who", Seen::at)?;
    Ok(ValueCard::count(q.data::<Seen>(ctx).count(clause).await?))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .timezone(jiff::tz::TimeZone::get("Europe/Amsterdam").expect("zone"))
        .dashboard(|d| {
            d.filter(BoardFilter::dates("period", "Period"))
                .filter(
                    BoardFilter::select("who", "Who")
                        .options([("a", "A"), ("b", "B"), ("c", "C")])
                        .multiple(),
                )
                .widget(newest)
                .widget(everyone)
                .widget(chosen)
                .widget(mixed_up)
                .widget(by_visitor)
                .rest()
        })
}

async fn seed(app: &Application, rows: &[(&str, &str)]) {
    let rows: Vec<Values> = rows
        .iter()
        .map(|(visitor, at)| {
            Values::new()
                .set("visitor", (*visitor).to_owned())
                .set("price", "1.00".parse::<laravel::numeric::Decimal>().expect("decimal"))
                .set("at", at.parse::<Timestamp>().expect("timestamp"))
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_visits", rows).await)
        .await
        .expect("seed");
}

async fn item(app: &Application, admin: &str, widget: &str, query: &str) -> Value {
    let response = app.get(format!("{API}/widgets/{widget}?{query}")).token(admin).await;
    response.json()["data"].clone()
}

#[laravel::test]
async fn typed_rows_all_of_and_board_clauses() {
    let app = common::configure_with(panel()).create();
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    seed(
        &app,
        &[
            ("a", "2026-03-28T22:30:00Z"), // 23:30 CET on the 28th: outside
            ("b", "2026-03-28T23:30:00Z"), // 00:30 CET on the 29th: inside
            ("c", "2026-03-29T21:59:59Z"), // 23:59:59 CEST on the 29th: inside
            ("a", "2026-03-29T22:00:00Z"), // 00:00 CEST on the 30th: outside
        ],
    )
    .await;

    let typed = item(&app, &admin, "newest", "").await;
    assert_eq!(typed["data"]["label"], "a,c", "{typed}");

    let folded = item(&app, &admin, "everyone", "").await;
    assert_eq!(
        folded["data"]["value"], 401,
        "all_of([]) = 4, all_of([≠a, ≠b]) = 1: {folded}"
    );

    // The 29th on Amsterdam's clock, then only `b` and `c`, then only `a`.
    let day = "filter[period]=2026-03-29..2026-03-29";
    assert_eq!(item(&app, &admin, "chosen", day).await["data"]["value"], 2);
    let some = item(&app, &admin, "chosen", &format!("{day}&filter[who]=c")).await;
    assert_eq!(some["data"]["value"], 1, "{some}");
    let none = item(&app, &admin, "chosen", &format!("{day}&filter[who]=a")).await;
    assert_eq!(none["data"]["value"], 0, "{none}");
    // Neither filter set: every row.
    assert_eq!(item(&app, &admin, "chosen", "").await["data"]["value"], 4);

    // A dates clause of a select: an item bug, never a filter that reads every row.
    let bug = item(&app, &admin, "mixed-up", "").await;
    assert!(bug["data"].is_null(), "{bug}");
    assert_eq!(bug["error"]["code"], "internal_error", "{bug}");

    // `sortable` is the list's offer, not a read check; a declared column sorts.
    let sorted = item(&app, &admin, "by-visitor", "").await;
    assert_eq!(sorted["data"]["value"], 2, "{sorted}");
}
