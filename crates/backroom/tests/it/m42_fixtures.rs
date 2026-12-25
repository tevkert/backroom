//! The list-shape fixtures: purchases with every column kind a tone, a group or a footer reads,
//! their buyers, and the helpers the `m42_*` modules share. The panel runs on Auckland's clock
//! (UTC+13 in December), so a day on the panel's clock and a UTC day disagree for half the day.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime, Time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MODULE: &str = module_path!();
pub const API: &str = "/api/admin/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    New,
    Paid,
    Shipped,
}

#[model(table = "m42_customers")]
#[derive(Admin)]
pub struct Buyer {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Buyer {
    fn fields(f: &mut Fields<Self>) {
        f.field(Buyer::id);
        f.field(Buyer::name);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Buyer::name);
        o.related(Purchase::customer_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member", "scoped", "bot"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![assign_upcoming]
    }
}

/// Links buyers to a purchase placed today or later: its choices resolve the day when listed.
#[backroom::action(
    mutating,
    roles("admin"),
    options(purchase = options_from::<Purchase>(Clause::gte_today(Purchase::placed_on)))
)]
async fn assign_upcoming(_buyers: Targets<Buyer>, #[input] purchase: i64) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Picked {purchase}.")))
}

#[model(table = "m42_orders")]
#[derive(Admin)]
pub struct Purchase {
    pub id: i64,
    pub title: String,
    pub status: Stage,
    pub paid: bool,
    pub customer_id: Option<i64>,
    #[belongs_to]
    pub customer: BelongsTo<Option<Buyer>>,
    pub placed_on: Option<Date>,
    pub placed_local: Option<DateTime>,
    pub placed_at: Option<Timestamp>,
    pub total: Decimal,
    pub budget: Option<Decimal>,
    pub qty: i64,
    pub cap: Option<i64>,
    pub weight: Option<f64>,
    pub risk: Option<i64>,
    pub opens: Option<Time>,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Purchase {
    fn fields(f: &mut Fields<Self>) {
        f.field(Purchase::id);
        f.field(Purchase::title);
        f.field(Purchase::status).filterable(true);
        f.field(Purchase::paid).filterable(true);
        f.field(Purchase::customer_id).filterable(true).sortable(true);
        f.field(Purchase::placed_on).filterable(true);
        f.field(Purchase::placed_local).filterable(true).read_roles(["admin"]);
        f.field(Purchase::placed_at).filterable(true);
        f.field(Purchase::total).filterable(true).summary(SummaryOp::Sum);
        f.field(Purchase::budget).summary(SummaryOp::Count);
        f.field(Purchase::qty).filterable(true).summary(SummaryOp::Max);
        f.field(Purchase::cap);
        f.field(Purchase::weight).summary(SummaryOp::Avg);
        f.field(Purchase::risk).read_roles(["admin"]).summary(SummaryOp::Sum);
        f.field(Purchase::opens);
        f.field(Purchase::note);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Purchase::title);
        o.group_by((
            Purchase::status,
            Purchase::paid,
            Purchase::customer_id,
            Purchase::placed_on,
            Purchase::placed_at,
            Purchase::placed_local,
        ));
        o.default_group_by(Purchase::status);
        o.row_tone(field(Purchase::risk).ge(5_i64), Tone::Critical, "High risk");
        o.row_tone(
            Clause::lt_today(Purchase::placed_on) & field(Purchase::paid).eq(false),
            Tone::Warning,
            "Overdue",
        );
        o.row_tone(
            Clause::col_gt(Purchase::total, Purchase::budget),
            Tone::Info,
            "Over budget",
        );
        o.row_tone(field(Purchase::status).eq(Stage::Shipped), Tone::Positive, "Shipped");
        o.row_tone(Clause::col_ne(Purchase::qty, Purchase::cap), Tone::Neutral, "Off cap");
        // A readable column against a hidden one: the rule is out of reach as a whole.
        o.row_tone(
            Clause::col_lt(Purchase::qty, Purchase::risk),
            Tone::Info,
            "Risk over quantity",
        );
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Late")
                .filter(Clause::lt_today(Purchase::placed_on) & field(Purchase::paid).eq(false))
                .cache_for(std::time::Duration::from_secs(300))
                .on_dashboard(),
            Metric::count("Listed").sync_list(),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("overdue", "Overdue")
                .filter(Clause::lt_today(Purchase::placed_on) & field(Purchase::paid).eq(false))
                .badge(Tone::Warning),
            View::new("from_today", "From today").filter(Clause::gte_today(Purchase::placed_on)),
            View::new("over_budget", "Over budget").filter(Clause::col_gt(Purchase::total, Purchase::budget)),
            View::new("high_risk", "High risk").filter(field(Purchase::risk).ge(5_i64)),
            View::new("shipped", "Shipped").filter(field(Purchase::status).eq(Stage::Shipped)),
            View::new("placed_today", "Placed today").filter(
                Clause::gte_today(Purchase::placed_at) & field(Purchase::placed_at).before(RelativeDate::days_ahead(1))
            ),
            View::new("due_by_today", "Due by today")
                .filter(field(Purchase::placed_on).on_or_before(RelativeDate::today())),
            View::new("local_before_today", "Local before today").filter(Clause::lt_today(Purchase::placed_local)),
            View::new("over_cap", "Over cap").filter(Clause::col_gt(Purchase::qty, Purchase::cap)),
            View::new("at_cap", "At cap").filter(Clause::col_eq(Purchase::qty, Purchase::cap)),
            View::new("not_cap", "Not cap").filter(Clause::col_ne(Purchase::qty, Purchase::cap)),
            View::new("under_cap", "Under cap").filter(Clause::col_lt(Purchase::qty, Purchase::cap)),
            View::new("within_budget", "Within budget").filter(Clause::col_lte(Purchase::total, Purchase::budget)),
            View::new("budget_reached", "Budget reached").filter(Clause::col_gte(Purchase::total, Purchase::budget)),
            View::new("heavier_than_total", "Heavier than total")
                .filter(Clause::col_gt(Purchase::weight, Purchase::total)),
            View::new("risk_over_qty", "Risk over quantity").filter(Clause::col_gt(Purchase::risk, Purchase::qty)),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member", "bot"], Ops::READ).scope(
            ["scoped"],
            Ops::READ,
            field(Purchase::customer_id).eq(1_i64),
        )
    }
}

/// The same rows with a capped total (5), so a sixth matching row makes it inexact.
#[model(table = "m42_orders")]
#[derive(Admin)]
pub struct Capped {
    pub id: i64,
    pub title: String,
    pub status: Stage,
    pub total: Decimal,
}

#[backroom::resource]
impl ModelResource for Capped {
    fn fields(f: &mut Fields<Self>) {
        f.field(Capped::status).filterable(true);
        f.field(Capped::total).summary(SummaryOp::Sum);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Capped::title);
        o.per_page([5]);
        o.totals(Totals::UpTo(5));
        o.group_by(Capped::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The purchases again, with a key only admins read: a reader who can't tell the rows apart gets
/// no tones at all.
#[model(table = "m42_orders")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub title: String,
    pub status: Stage,
    pub placed_on: Option<Date>,
}

#[backroom::resource]
impl ModelResource for Ledger {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ledger::id).read_roles(["admin"]);
        f.field(Ledger::title);
        f.field(Ledger::status);
        f.field(Ledger::placed_on).filterable(true);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Ledger::title);
        o.list_widget(listed_ledgers).sync_list();
        o.row_tone(field(Ledger::status).eq(Stage::Shipped), Tone::Positive, "Shipped");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member", "bot"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![stamp_ledgers]
    }

    fn views() -> Views<Self> {
        views![
            View::new("from_today", "From today")
                .filter(Clause::gte_today(Ledger::placed_on))
                .badge(Tone::Info),
        ]
    }
}

/// Notes "stamped" on each ledger row, once another admin approves.
#[backroom::action(mutating, roles("admin"), queued, max_targets = 1_000, approval(by("admin")))]
async fn stamp_ledgers(ledgers: Targets<Ledger>) -> backroom::Result<ActionResponse> {
    for chunk in ledgers.chunks(50) {
        chunk
            .run(async move |rows: Vec<Ledger>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m42_orders")
                    .filter(laravel::db::col("id").is_in(ids))
                    .update(Values::new().set("note", "stamped"))
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Stamped."))
}

/// The rows of the ledger list it sits above.
#[backroom::widget(roles("admin"), reads(Ledger::title))]
async fn listed_ledgers(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Ledger>(ctx).within_list().count(None).await?))
}

#[model(table = "m42_brands")]
#[derive(Admin)]
pub struct Brand {
    #[key]
    pub code: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Brand {
    fn options(o: &mut Options<Self>) {
        o.title(Brand::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Goods keyed to their brand by a text code, which MySQL compares case-insensitively.
#[model(table = "m42_goods")]
#[derive(Admin)]
pub struct Good {
    pub id: i64,
    pub title: String,
    pub brand_code: Option<String>,
    #[belongs_to(foreign_key = "brand_code")]
    pub brand: BelongsTo<Option<Brand>>,
}

#[backroom::resource]
impl ModelResource for Good {
    fn fields(f: &mut Fields<Self>) {
        f.field(Good::brand_code).filterable(true);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Good::title);
        o.group_by(Good::brand_code);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["scoped"], Ops::READ)
    }

    /// A scope ordering two text columns, which boot can't see: it comes from a hook.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        if ctx.actor.roles.iter().any(|role| role == "scoped") {
            return Ok(Access::Scope(
                Clause::col_lt(Good::title, Good::brand_code)
                    .into_expr()
                    .map_err(BackroomError::Internal)?,
            ));
        }
        Ok(decided)
    }
}

#[model(table = "m42_amounts")]
#[derive(Admin)]
pub struct Amount {
    pub id: i64,
    pub amount: Decimal,
}

#[backroom::resource]
impl ModelResource for Amount {
    fn fields(f: &mut Fields<Self>) {
        f.field(Amount::amount).summary(SummaryOp::Sum);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

pub fn auckland() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("Pacific/Auckland").expect("zone")
}

const RU: &str = r#"{ "Overdue": "Просрочен" }"#;

/// The panel on Auckland's clock.
pub fn panel() -> BackroomPanel {
    common::panel()
        .discover(MODULE)
        .timezone(auckland())
        .language("ru")
        .translations(common::lang(&[("ru.json", RU)]))
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// [`app`] speaking Russian by default.
pub fn russian_app() -> Application {
    common::configure_with(panel().default_locale("ru")).create()
}

/// [`app`] at `now` (UTC).
pub fn app_at(now: &str) -> Application {
    let app = app();
    app.travel_to(now.parse::<Timestamp>().expect("time"));
    app
}

/// A purchase titled `title`, with `values` on top of the defaults.
pub fn row(title: &str) -> Values {
    Values::new()
        .set("title", title)
        .set("status", "new")
        .set("paid", false)
        .set("total", "0")
        .set("qty", 0_i64)
}

/// Inserts `rows` into `table` and returns their ids, in order.
pub async fn insert(app: &Application, table: &'static str, rows: Vec<Values>) -> Vec<i64> {
    let count = rows.len();
    app.scope(async || common::insert_rows(table, rows).await)
        .await
        .expect("seeded");
    let ids: Vec<i64> = app
        .scope(async || laravel::db::table(table).order_by("id").pluck::<i64>("id").await)
        .await
        .expect("ids");
    ids[ids.len() - count..].to_vec()
}

pub async fn purchases(app: &Application, rows: Vec<Values>) -> Vec<i64> {
    insert(app, "m42_orders", rows).await
}

pub async fn buyers(app: &Application, names: &[&str]) -> Vec<i64> {
    insert(
        app,
        "m42_customers",
        names.iter().map(|name| Values::new().set("name", *name)).collect(),
    )
    .await
}

pub async fn admin(app: &Application) -> String {
    common::token(app, "user:m42-admin", ActorKind::Human, &["admin"]).await
}

pub async fn member(app: &Application) -> String {
    common::token(app, "user:m42-member", ActorKind::Human, &["member"]).await
}

pub async fn scoped(app: &Application) -> String {
    common::token(app, "user:m42-scoped", ActorKind::Human, &["scoped"]).await
}

pub async fn bot(app: &Application) -> String {
    common::token(app, "agent:m42-bot", ActorKind::Agent, &["bot"]).await
}

/// `GET {API}{path}` as `token`, which must answer `200`.
pub async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{path}: {body}");
    body
}

/// The titles of a list reply's rows, in order.
pub fn titles(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["title"].as_str().expect("title").to_owned())
        .collect()
}

/// The titles of a list reply's rows, sorted.
pub fn sorted_titles(body: &Value) -> Vec<String> {
    let mut titles = titles(body);
    titles.sort();
    titles
}

/// A decimal string without its trailing zeros: SQLite keeps `1.10` as `1.1`.
pub fn decimal(value: &Value) -> String {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("a decimal string, got {value}"));
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text.to_owned()
    }
}

/// The SQL statements `fut` runs.
pub async fn statements<T>(app: &Application, fut: impl AsyncFnOnce() -> T) -> (usize, T) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    let value = app
        .scope(async move || {
            laravel::db::listen(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            fut().await
        })
        .await;
    (queries.load(Ordering::SeqCst), value)
}
