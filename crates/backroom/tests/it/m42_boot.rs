//! Boot checks of the list shape: row tones, grouping, column summaries, column comparisons and
//! days relative to today. Each problem names the resource and the rule.

use std::cell::Cell;

use backroom::prelude::*;
use backroom::security::{FilterExpr, FilterValue};
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    ToneText,
    ToneContains,
    ToneSql,
    ToneLabels,
    NineTones,
    GroupBy,
    DefaultDateWithoutUnit,
    DefaultEnumWithUnit,
    DefaultNotListed,
    Summaries,
    SummariesWithoutTotals,
    Comparisons,
    RelativeOnNumber,
    RelativeScope,
    RelativeBase,
    RelativeVisibleWhen,
    ToneOrdering,
    RelativeEquality,
    ScopeTextComparison,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

#[model(table = "m42_boot_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub note: Option<String>,
    pub phase: Phase,
    pub side: Side,
    pub paid: bool,
    pub flagged: bool,
    pub qty: i64,
    pub placed_on: Option<Date>,
    pub placed_at: Option<Timestamp>,
}

fn case() -> Case {
    CASE.get()
}

#[backroom::resource]
impl ModelResource for Item {
    fn base_query() -> Option<Clause<Self>> {
        (case() == Case::RelativeBase).then(|| Clause::lt_today(Item::placed_on))
    }

    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::Summaries => {
                f.field(Item::title).summary(SummaryOp::Sum);
                f.field(Item::placed_on).summary(SummaryOp::Avg);
                f.field(Item::note).summary(SummaryOp::Count);
            }
            Case::SummariesWithoutTotals => {
                f.field(Item::qty).summary(SummaryOp::Sum);
            }
            Case::GroupBy => {
                f.field(Item::flagged).filterable(false);
            }
            Case::RelativeVisibleWhen => {
                f.field(Item::note).visible_when(Clause::gte_today(Item::placed_on));
            }
            _ => {
                f.field(Item::qty).summary(SummaryOp::Sum);
            }
        }
    }

    fn options(o: &mut Options<Self>) {
        match case() {
            Case::Valid => {
                o.group_by((Item::phase, Item::paid, Item::placed_on));
                o.default_group_by((Item::placed_on, GroupUnit::Week));
                o.row_tone(Clause::lt_today(Item::placed_on), Tone::Warning, "Late");
                o.row_tone(Clause::col_eq(Item::paid, Item::flagged), Tone::Info, "Settled");
            }
            Case::ToneText => {
                o.row_tone(field(Item::title).eq("x"), Tone::Info, "Text");
            }
            Case::ToneContains => {
                o.row_tone(
                    Clause::from_expr(FilterExpr::Contains {
                        col: "title".into(),
                        val: "x".into(),
                    }),
                    Tone::Info,
                    "Contains",
                );
            }
            Case::ToneSql => {
                o.row_tone(Clause::sql((Item::qty,), Item::qty.eq(1)), Tone::Info, "Sql");
            }
            Case::ToneLabels => {
                o.row_tone(field(Item::paid).eq(true), Tone::Info, " ");
                o.row_tone(field(Item::paid).eq(false), Tone::Info, "x".repeat(61));
            }
            Case::NineTones => {
                for qty in 0..9_i64 {
                    o.row_tone(field(Item::qty).eq(qty), Tone::Info, "Qty");
                }
            }
            Case::GroupBy => {
                o.group_by((Item::title, Item::phase, Item::phase, Item::flagged));
            }
            Case::DefaultDateWithoutUnit => {
                o.group_by((Item::placed_on,));
                o.default_group_by(Item::placed_on);
            }
            Case::DefaultEnumWithUnit => {
                o.group_by((Item::phase,));
                o.default_group_by((Item::phase, GroupUnit::Day));
            }
            Case::DefaultNotListed => {
                o.group_by((Item::phase,));
                o.default_group_by(Item::paid);
            }
            Case::SummariesWithoutTotals => {
                o.totals(backroom::Totals::Off);
            }
            Case::ToneOrdering => {
                for (col, val) in [
                    ("phase", FilterValue::Str("open".into())),
                    ("paid", FilterValue::Bool(false)),
                ] {
                    o.row_tone(
                        Clause::from_expr(FilterExpr::Gt { col: col.into(), val }),
                        Tone::Info,
                        "Ordered",
                    );
                }
            }
            _ => {}
        }
    }

    fn views() -> Views<Self> {
        match case() {
            Case::Comparisons => views![
                View::new("text", "Text").filter(Clause::col_eq(Item::title, Item::note)),
                View::new("kinds", "Kinds").filter(Clause::col_lt(Item::qty, Item::placed_on)),
                View::new("itself", "Itself").filter(Clause::col_eq(Item::qty, Item::qty)),
                View::new("bools", "Bools").filter(Clause::col_lt(Item::paid, Item::flagged)),
                View::new("enums", "Enums").filter(Clause::col_eq(Item::phase, Item::side)),
            ],
            Case::RelativeOnNumber => views![View::new("number", "Number").filter(Clause::from_expr(FilterExpr::Lt {
                col: "qty".into(),
                val: FilterValue::Relative(RelativeDate::today()),
            }))],
            Case::RelativeEquality => views![
                View::new("number", "Number").filter(Clause::from_expr(FilterExpr::Eq {
                    col: "qty".into(),
                    val: FilterValue::Relative(RelativeDate::today()),
                })),
                View::new("numbers", "Numbers").filter(Clause::from_expr(FilterExpr::In {
                    col: "qty".into(),
                    vals: vec![FilterValue::Relative(RelativeDate::today())],
                })),
            ],
            _ => views![View::new("late", "Late").filter(Clause::lt_today(Item::placed_on))],
        }
    }

    fn policy() -> Policy<Self> {
        let policy = Policy::admins();
        match case() {
            Case::RelativeScope => policy.scope(["clerk"], Ops::READ, Clause::lt_today(Item::placed_on)),
            Case::ScopeTextComparison => policy.scope(["clerk"], Ops::READ, Clause::col_lt(Item::title, Item::note)),
            _ => policy,
        }
    }
}

fn application() -> ApplicationBuilder {
    let panel = BackroomPanel::new("m42")
        .admin_roles(["admin"])
        .discover(module_path!());
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application()
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn has(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_valid_list_shape_boots() {
    CASE.set(Case::Valid);
    application().create().boot().await.expect("boots");
}

#[laravel::test]
async fn tones_evaluate_only_what_the_page_can_tell() {
    has(&boot_error(Case::ToneText).await, "row_tone #1: `title` is text");
    has(
        &boot_error(Case::ToneContains).await,
        "row_tone #1: `contains` matches text",
    );
    has(&boot_error(Case::ToneSql).await, "row_tone #1: an opaque `Clause::sql`");
    let labels = boot_error(Case::ToneLabels).await;
    has(&labels, "row_tone #1: its label is empty");
    has(&labels, "row_tone #2: its label is over 60 characters");
    has(&boot_error(Case::NineTones).await, "row_tone: at most 8 rules, not 9");
}

#[laravel::test]
async fn groups_are_bounded_stored_columns() {
    let error = boot_error(Case::GroupBy).await;
    has(
        &error,
        "group_by: `title` isn't an enum, a bool, a belongs-to key or a date",
    );
    has(&error, "group_by: `phase` is listed twice");
    has(&error, "group_by: `flagged` isn't filterable");
    has(
        &boot_error(Case::DefaultDateWithoutUnit).await,
        "default_group_by: `placed_on` is a date, so give it a unit",
    );
    has(
        &boot_error(Case::DefaultEnumWithUnit).await,
        "default_group_by: `phase` isn't a date, so it takes no unit",
    );
    has(
        &boot_error(Case::DefaultNotListed).await,
        "default_group_by: `paid` isn't one of the list's `group_by` columns",
    );
}

#[laravel::test]
async fn summaries_read_numbers_on_a_counted_list() {
    let error = boot_error(Case::Summaries).await;
    has(&error, "field `title`: `Sum` needs a number column");
    has(&error, "field `placed_on`: `Avg` needs a number column");
    assert!(!error.contains("field `note`"), "`Count` counts any column: {error}");
    has(
        &boot_error(Case::SummariesWithoutTotals).await,
        "a `Totals::Off` resource never counts one",
    );
}

#[laravel::test]
async fn comparisons_need_comparable_columns() {
    let error = boot_error(Case::Comparisons).await;
    has(&error, "view `text`: `title` is text");
    has(
        &error,
        "view `kinds`: `qty` and `placed_on` hold different kinds of value",
    );
    has(&error, "view `itself`: compares `qty` with itself");
    has(&error, "view `bools`: `paid` and `flagged` compare only for equality");
    has(&error, "view `enums`: `phase` and `side` hold different kinds of value");
}

#[laravel::test]
async fn relative_days_stay_where_a_request_resolves_them() {
    has(
        &boot_error(Case::RelativeOnNumber).await,
        "`qty` isn't a date, date-time or timestamp",
    );
    has(
        &boot_error(Case::RelativeScope).await,
        "can't be used in a policy scope",
    );
    has(
        &boot_error(Case::RelativeBase).await,
        "base_query: a day relative to today",
    );
    CASE.set(Case::RelativeVisibleWhen);
    application()
        .create()
        .boot()
        .await
        .expect("form dates resolve on the server");
}

#[laravel::test]
async fn tones_order_only_what_every_database_orders_alike() {
    let error = boot_error(Case::ToneOrdering).await;
    has(&error, "row_tone #1: `phase` orders differently on each database");
    has(&error, "row_tone #2: `paid` orders differently on each database");
}

#[laravel::test]
async fn a_relative_day_compares_only_with_a_date_whatever_the_operator() {
    let error = boot_error(Case::RelativeEquality).await;
    has(&error, "view `number`: `qty` isn't a date");
    has(&error, "view `numbers`: `qty` isn't a date");
}

#[laravel::test]
async fn a_scope_comparing_text_columns_is_refused() {
    has(&boot_error(Case::ScopeTextComparison).await, "`title` is text");
}
