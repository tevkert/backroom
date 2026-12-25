//! Days relative to today: resolved on the panel's clock (Auckland) on every surface that reads a
//! clause, once per request.

use crate::m42_fixtures::{self as fx, API, Purchase};

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use backroom::security::{FilterExpr, FilterValue};
use laravel::testing::prelude::*;
use laravel::time::civil::DateTime;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::Value;

/// 23:30 on 10 December in Auckland (still the 10th in UTC).
const EVENING: &str = "2026-12-10T10:30:00Z";
/// 00:30 on 11 December in Auckland (the 10th in UTC).
const AFTER_MIDNIGHT: &str = "2026-12-10T11:30:00Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("instant")
}

fn local(text: &str) -> DateTime {
    text.parse().expect("date-time")
}

#[backroom::widget(roles("admin"), reads(Purchase::placed_on))]
async fn late_count(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let late = q
        .data::<Purchase>(ctx)
        .count(Some(Clause::lt_today(Purchase::placed_on)))
        .await?;
    Ok(ValueCard::count(late))
}

#[backroom::widget(roles("admin"), reads(Purchase::title, Purchase::placed_on))]
async fn late_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let rows = q
        .data::<Purchase>(ctx)
        .rows(
            &["title"],
            Some(Clause::lt_today(Purchase::placed_on)),
            backroom::Sort::asc("title"),
            10,
        )
        .await?;
    Ok(TableData::new()
        .text("Title")
        .rows(rows.iter().map(|row| cells![row.get(Purchase::title).clone()])))
}

/// Compares with `budget`, which it doesn't declare.
#[backroom::widget(roles("admin"), reads(Purchase::title, Purchase::total))]
async fn over_budget_count(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let over = q
        .data::<Purchase>(ctx)
        .count(Some(Clause::col_gt(Purchase::total, Purchase::budget)))
        .await?;
    Ok(ValueCard::count(over))
}

fn panel() -> BackroomPanel {
    fx::panel()
        .discover(module_path!())
        .dashboard(|d| d.widget(late_count).widget(late_rows).widget(over_budget_count).rest())
}

fn app() -> Application {
    let app = crate::common::configure_with(panel()).create();
    app.travel_to(at(EVENING));
    app
}

/// Rows a minute either side of local midnight on the 9th, 10th and 11th, in each date column.
async fn seed(app: &Application) {
    fx::purchases(
        app,
        vec![
            fx::row("d9").set("placed_on", "2026-12-09"),
            fx::row("d10").set("placed_on", "2026-12-10"),
            fx::row("d11").set("placed_on", "2026-12-11"),
            fx::row("l9").set("placed_local", local("2026-12-09T23:59:00")),
            fx::row("l10").set("placed_local", local("2026-12-10T00:00:00")),
            fx::row("l11").set("placed_local", local("2026-12-11T00:01:00")),
            // 23:59 on the 9th, 00:01 and 23:59 on the 10th, 00:01 on the 11th, Auckland time.
            fx::row("t9").set("placed_at", at("2026-12-09T10:59:00Z")),
            fx::row("t10a").set("placed_at", at("2026-12-09T11:01:00Z")),
            fx::row("t10b").set("placed_at", at("2026-12-10T10:59:00Z")),
            fx::row("t11").set("placed_at", at("2026-12-10T11:01:00Z")),
        ],
    )
    .await;
}

/// Each relative view's rows in the evening of the 10th and just after midnight, Auckland time.
const EDGES: [(&str, &[&str], &[&str]); 5] = [
    ("overdue", &["d9"], &["d10", "d9"]),
    ("due_by_today", &["d10", "d9"], &["d10", "d11", "d9"]),
    ("from_today", &["d10", "d11"], &["d11"]),
    ("local_before_today", &["l9"], &["l10", "l9"]),
    ("placed_today", &["t10a", "t10b"], &["t11"]),
];

#[laravel::test(app = app)]
async fn views_turn_over_at_midnight_on_the_panel_clock(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    for (now, evening) in [(EVENING, true), (AFTER_MIDNIGHT, false)] {
        app.travel_to(at(now));
        let views = fx::get(&app, &admin, "/resources/purchases/views").await;
        for (view, before, after) in EDGES {
            let expected = if evening { before } else { after };
            let listed = fx::sorted_titles(
                &fx::get(&app, &admin, &format!("/resources/purchases?view={view}&per_page=100")).await,
            );
            assert_eq!(listed, expected, "{view} at {now}");
            let counted = fx::get(&app, &admin, &format!("/resources/purchases/count?view={view}")).await;
            assert_eq!(counted["total"], expected.len(), "{view} at {now}");
            let tallied = views["data"]
                .as_array()
                .expect("views")
                .iter()
                .find(|entry| entry["name"] == view)
                .expect("the view");
            assert_eq!(tallied["count"], expected.len(), "{view} at {now}: {views}");
        }
        // The bounds are the ones `within=today` uses.
        for (view, column) in [("placed_today", "placed_at")] {
            let viewed = fx::get(&app, &admin, &format!("/resources/purchases?view={view}&per_page=100")).await;
            let within = fx::get(
                &app,
                &admin,
                &format!("/resources/purchases?filter[{column}][within]=today&per_page=100"),
            )
            .await;
            assert_eq!(
                fx::sorted_titles(&viewed),
                fx::sorted_titles(&within),
                "{view} at {now}"
            );
        }
    }
}

async fn value(app: &Application, token: &str, path: &str) -> (Value, Value) {
    let item = fx::get(app, token, path).await;
    (item["data"]["data"]["value"].clone(), item["data"]["cached"].clone())
}

#[laravel::test(app = app)]
async fn every_surface_resolves_on_the_same_clock(app: Application) {
    seed(&app).await;
    app.travel_to(at(AFTER_MIDNIGHT));
    let admin = fx::admin(&app).await;
    // The 9th and the 10th are overdue on the 11th; a store handed an unresolved day would answer
    // with a server error instead.
    let badges = fx::get(&app, &admin, "/badges").await;
    assert_eq!(badges["data"]["purchases"]["count"], 2, "{badges}");
    let response = app
        .get(format!(
            "{API}/resources/purchases/export?format=jsonl&view=overdue&fields=title"
        ))
        .token(&admin)
        .await;
    response.assert_ok();
    let mut exported: Vec<String> = response
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("a row")["title"]
                .as_str()
                .expect("title")
                .to_owned()
        })
        .collect();
    exported.sort();
    assert_eq!(exported, ["d10", "d9"]);
    assert_eq!(value(&app, &admin, "/metrics/purchases/late").await.0, 2);
    assert_eq!(value(&app, &admin, "/widgets/metric:purchases:late").await.0, 2);
    assert_eq!(value(&app, &admin, "/widgets/late-count").await.0, 2);
    let listed = runtime_list(&app, |request| request.view = Some("overdue".to_owned())).await;
    assert_eq!(listed.expect("listed"), ["d10", "d9"]);
}

#[laravel::test(app = app)]
async fn a_cached_board_metric_is_recomputed_after_midnight(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    app.travel_to(at("2026-12-10T10:59:00Z"));
    assert_eq!(
        value(&app, &admin, "/widgets/metric:purchases:late").await,
        (1.into(), false.into())
    );
    assert_eq!(
        value(&app, &admin, "/widgets/metric:purchases:late").await,
        (1.into(), true.into()),
        "cached within the day"
    );
    app.travel_to(at("2026-12-10T11:01:00Z"));
    assert_eq!(
        value(&app, &admin, "/widgets/metric:purchases:late").await,
        (2.into(), false.into()),
        "a new day on the panel's clock is a new entry"
    );
}

#[laravel::test(app = app)]
async fn a_request_reads_today_once(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    // Ten seconds before midnight, each read of today moves the clock a minute: a second read in
    // one request would land on the 11th.
    app.travel_to(at("2026-12-10T10:59:50Z"));
    let list = |view: &'static str| {
        let app = &app;
        let admin = &admin;
        async move {
            fx::sorted_titles(
                &fx::get(
                    app,
                    admin,
                    &format!("/resources/purchases?view={view}&filter[placed_on][within]=today&per_page=100"),
                )
                .await,
            )
        }
    };
    let step = SignedDuration::from_mins(1);
    // One day for both: today's row is in "from today" and not in "overdue". Read on two days,
    // one of these answers turns.
    let (from_today, overdue) =
        backroom::testing::step_after_each_today(step, async { (list("from_today").await, list("overdue").await) })
            .await;
    assert_eq!(from_today.len(), 1, "{from_today:?}");
    assert!(overdue.is_empty(), "{overdue:?}");
    // The hook reaches the request: the second request reads the next day.
    let days =
        backroom::testing::step_after_each_today(step, async { (list("from_today").await, list("from_today").await) })
            .await;
    assert_eq!(days, (vec!["d10".to_owned()], vec!["d11".to_owned()]));
    // The tones read the request's day too: today's unpaid row lists as today's and isn't
    // overdue, though the clock has passed midnight by the time the tones are evaluated.
    let page = backroom::testing::step_after_each_today(step, async {
        fx::get(
            &app,
            &admin,
            "/resources/purchases?filter[placed_on][within]=today&per_page=100",
        )
        .await
    })
    .await;
    assert_eq!(fx::titles(&page), ["d10"], "{page}");
    assert!(page.get("tones").is_none(), "{page}");
}

/// The titles a Rust caller's list reads, as an admin.
async fn runtime_list(
    app: &Application,
    build: impl FnOnce(&mut ListRequest),
) -> Result<Vec<String>, backroom::BackroomError> {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let mut request = ListRequest::default();
    request.per_page = Some(100);
    build(&mut request);
    app.scope(async || {
        let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
        let page = enforce::list(&runtime, &ctx, "purchases", request).await?;
        let mut titles: Vec<String> = page
            .page
            .data
            .iter()
            .map(|row| row["title"].as_str().expect("title").to_owned())
            .collect();
        titles.sort();
        Ok(titles)
    })
    .await
}

#[laravel::test(app = app)]
async fn a_rust_caller_cannot_send_a_relative_day(app: Application) {
    seed(&app).await;
    let filter = Clause::lt_today(Purchase::placed_on).into_expr().expect("a clause");
    let refused = runtime_list(&app, |request| request.filter = Some(filter))
        .await
        .expect_err("refused");
    assert!(refused.is_forbidden(), "{refused:?}");
}

#[test]
fn builders_compare_with_the_start_of_a_day() {
    let leaf = |clause: Clause<Purchase>| match clause.into_expr().expect("a clause") {
        FilterExpr::Lt {
            col,
            val: FilterValue::Relative(day),
        } => ("lt", col, day.offset_days()),
        FilterExpr::Gte {
            col,
            val: FilterValue::Relative(day),
        } => ("gte", col, day.offset_days()),
        other => panic!("{other:?}"),
    };
    let on = |op: &'static str, days: i16| (op, "placed_on".to_owned(), days);
    let placed = field(Purchase::placed_on);
    assert_eq!(leaf(Clause::lt_today(Purchase::placed_on)), on("lt", 0));
    assert_eq!(leaf(Clause::lte_today(Purchase::placed_on)), on("lt", 1));
    assert_eq!(leaf(Clause::gt_today(Purchase::placed_on)), on("gte", 1));
    assert_eq!(leaf(Clause::gte_today(Purchase::placed_on)), on("gte", 0));
    assert_eq!(leaf(Clause::before_days(Purchase::placed_on, 7)), on("lt", -7));
    assert_eq!(leaf(Clause::after_days(Purchase::placed_on, 7)), on("gte", 8));
    assert_eq!(leaf(placed.before(RelativeDate::days_ago(7))), on("lt", -7));
    assert_eq!(leaf(placed.on_or_before(RelativeDate::days_ago(7))), on("lt", -6));
    assert_eq!(leaf(placed.after(RelativeDate::days_ahead(2))), on("gte", 3));
    assert_eq!(leaf(placed.on_or_after(RelativeDate::days_ahead(2))), on("gte", 2));
    assert_eq!(leaf(placed.before(RelativeDate::days_ago(730))), on("lt", -730));
    let error = placed
        .before(RelativeDate::days_ago(731))
        .into_expr()
        .expect_err("too far");
    assert!(error.contains("730 days"), "{error}");
    // The limit holds for the day written, whose bound may be the day after: 730 days ahead or
    // before stay in reach, 731 don't.
    assert_eq!(leaf(placed.on_or_before(RelativeDate::days_ahead(730))), on("lt", 731));
    assert_eq!(leaf(placed.after(RelativeDate::days_ahead(730))), on("gte", 731));
    assert_eq!(leaf(placed.on_or_before(RelativeDate::days_ago(730))), on("lt", -729));
    for too_far in [
        placed.on_or_before(RelativeDate::days_ago(731)),
        placed.after(RelativeDate::days_ago(731)),
        placed.on_or_before(RelativeDate::days_ahead(731)),
    ] {
        let error = too_far.into_expr().expect_err("too far");
        assert!(error.contains("730 days"), "{error}");
    }
}

#[laravel::test(app = app)]
async fn action_choices_resolve_the_day_they_are_listed(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    for (now, expected) in [(EVENING, &["d10", "d11"][..]), (AFTER_MIDNIGHT, &["d11"][..])] {
        app.travel_to(at(now));
        let choices = fx::get(
            &app,
            &admin,
            "/resources/buyers/actions/assign_upcoming/options/purchase",
        )
        .await;
        let mut labels: Vec<&str> = choices["data"]
            .as_array()
            .expect("choices")
            .iter()
            .map(|choice| choice["label"].as_str().expect("label"))
            .collect();
        labels.sort_unstable();
        assert_eq!(labels, expected, "{now}");
    }
}

#[laravel::test(app = app)]
async fn a_synced_metric_reads_its_list_on_its_windows_day(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    // Ten seconds before midnight, each read of today moves the clock a minute: the list read on
    // a second day would hold the 11th's row only.
    app.travel_to(at("2026-12-10T10:59:50Z"));
    let step = SignedDuration::from_mins(1);
    for path in [
        "/metrics/purchases/listed?view=from_today",
        "/metrics/purchases?view=from_today",
    ] {
        let body = backroom::testing::step_after_each_today(step, fx::get(&app, &admin, path)).await;
        let item = match body["data"].as_array() {
            Some(items) => items
                .iter()
                .find(|item| item["metric"] == "listed")
                .cloned()
                .unwrap_or_else(|| panic!("listed in {body}")),
            None => body["data"].clone(),
        };
        assert_eq!(item["data"]["value"], 2, "{path}: {body}");
    }
}

#[laravel::test(app = app)]
async fn views_and_badges_read_today_once_per_request(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    // Ten seconds before midnight, each read of today moves the clock a minute: a view or badge
    // counted on a second read would count the 11th's rows.
    app.travel_to(at("2026-12-10T10:59:50Z"));
    let views = fx::get(&app, &admin, "/resources/purchases/views").await;
    let badges = fx::get(&app, &admin, "/badges").await;
    assert_eq!(badges["data"]["purchases"]["count"], 1, "{badges}");
    assert_eq!(badges["data"]["ledgers"]["count"], 2, "{badges}");
    let step = SignedDuration::from_mins(1);
    let stepped =
        backroom::testing::step_after_each_today(step, fx::get(&app, &admin, "/resources/purchases/views")).await;
    assert_eq!(stepped, views);
    let stepped = backroom::testing::step_after_each_today(step, fx::get(&app, &admin, "/badges")).await;
    assert_eq!(stepped, badges);
}

#[laravel::test(app = app)]
async fn a_widget_never_reads_rows_on_an_unresolved_day(app: Application) {
    seed(&app).await;
    let admin = fx::admin(&app).await;
    let rows = fx::get(&app, &admin, "/widgets/late-rows").await;
    assert_eq!(rows["data"]["data"]["rows"], serde_json::json!([["d9"]]), "{rows}");
    // A day the kernel failed to resolve is refused as its bug, never read as a literal.
    let response = backroom::testing::leave_relative_days_unresolved(
        app.get(format!("{API}/widgets/late-rows")).token(&admin).into_future(),
    )
    .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 500, "{body}");
}

#[laravel::test(app = app)]
async fn a_widget_compares_only_columns_it_declares(app: Application) {
    let admin = fx::admin(&app).await;
    let log: std::sync::Arc<std::sync::Mutex<String>> = std::sync::Arc::default();
    let guard = tracing::subscriber::set_default(Capture(std::sync::Arc::clone(&log)));
    let response = app.get(format!("{API}/widgets/over-budget-count")).token(&admin).await;
    drop(guard);
    let body: Value = response.json();
    assert_eq!(response.status(), 500, "{body}");
    // The item's bug names the right-hand column it didn't declare.
    let log = log.lock().expect("log").clone();
    assert!(
        log.contains("widget `over-budget-count`: it uses `Purchase.budget`, which isn't declared in `reads(..)`"),
        "{log}"
    );
}

/// A subscriber that keeps every event's fields as text.
struct Capture(std::sync::Arc<std::sync::Mutex<String>>);

impl tracing::field::Visit for Capture {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let mut log = self.0.lock().expect("log");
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
        self.0.lock().expect("log").push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[laravel::test(app = app)]
async fn a_synced_list_widget_reads_its_list_on_its_windows_day(app: Application) {
    seed(&app).await;
    // Ten seconds before midnight in Auckland: a read after a one-minute step falls on the 11th.
    app.travel_to(at("2026-12-10T10:59:50Z"));
    let admin = fx::admin(&app).await;
    let step = SignedDuration::from_mins(1);
    let one = "/resources/ledgers/list-widgets/listed-ledgers?view=from_today";
    let all = "/resources/ledgers/list-widgets?view=from_today";
    // "From today" on the 10th lists d10 and d11.
    assert_eq!(fx::get(&app, &admin, one).await["data"]["data"]["value"], 2);
    let body = backroom::testing::step_after_each_today(step, fx::get(&app, &admin, one)).await;
    assert_eq!(body["data"]["data"]["value"], 2, "{body}");
    let body = backroom::testing::step_after_each_today(step, fx::get(&app, &admin, all)).await;
    let item = body["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == "listed-ledgers"))
        .unwrap_or_else(|| panic!("listed-ledgers in {body}"));
    assert_eq!(item["data"]["value"], 2, "{body}");
}

#[laravel::test(app = app)]
async fn a_run_approved_after_midnight_works_on_the_rows_that_match_then(app: Application) {
    use backroom::approvals::{self, ApprovalStatus};
    use backroom::runs::{self, RunStatus};
    seed(&app).await;
    let d10: i64 = app
        .scope(async || {
            laravel::db::table("m42_orders")
                .filter(laravel::db::col("title").eq("d10"))
                .pluck::<i64>("id")
                .await
        })
        .await
        .expect("ids")[0];
    // Requested at 23:50 on the 10th, Auckland time: "from today" holds d10 and d11.
    app.travel_to(at("2026-12-10T10:50:00Z"));
    let admin = fx::admin(&app).await;
    let requested = app
        .post(format!("{API}/resources/ledgers/actions/stamp_ledgers"))
        .token(&admin)
        .json(serde_json::json!({ "target_query": { "view": "from_today" }, "idempotency_key": "midnight" }))
        .await;
    let requested: Value = requested.json();
    let approval_id = requested["approval_id"]
        .as_str()
        .or_else(|| requested["data"]["approval_id"].as_str())
        .unwrap_or_else(|| panic!("an approval: {requested}"))
        .to_owned();
    // Approved at 00:10 on the 11th: the view now holds d11 only.
    app.travel_to(at("2026-12-10T11:10:00Z"));
    let run_id = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let approver = rt.context(Actor::human("user:m42-approver").roles(["admin"]), Surface::Web, "t");
            let queue = laravel::queue::fake();
            let approved = approvals::approve(&rt, &approver, &approval_id, None).await?;
            assert_eq!(approved.status, ApprovalStatus::Approved);
            drop(queue);
            let run_id = approved.run_id.clone().expect("a run");
            runs::execute(&run_id).await?;
            backroom::BackroomResult::Ok(run_id)
        })
        .await
        .expect("approved and run");
    let run = app
        .scope(async move || runs::find(&run_id).await)
        .await
        .expect("run read")
        .expect("run exists");
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().unwrap_or("{}")).expect("outcomes");
    let stamped: Vec<String> = app
        .scope(async || {
            laravel::db::table("m42_orders")
                .filter(laravel::db::col("note").eq("stamped"))
                .order_by("title")
                .pluck::<String>("title")
                .await
        })
        .await
        .expect("stamped");
    assert_eq!(stamped, ["d11"], "{outcomes}");
    let skipped = outcomes["skipped"].as_array().cloned().unwrap_or_default();
    let d10 = d10.to_string();
    assert!(
        skipped
            .iter()
            .any(|skip| skip["id"] == d10.as_str() && skip["reason"] == "No longer matches."),
        "{outcomes}"
    );
}
