//! Board filters (parsing, the gate, widgets and metric bindings), the per-caller item cache,
//! and the stats card, chart header stats and delta cells.

use std::sync::atomic::{AtomicI64, Ordering};

use crate::common::{self, token, token_with};

use backroom::prelude::*;
use backroom::{Surface, testing};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, civil};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const WEB: &str = "/admin/api/v2";

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Open,
    Won,
    Lost,
}

#[model(table = "m19b_deals")]
#[derive(Admin)]
pub struct Deal {
    pub id: i64,
    pub tenant: String,
    pub stage: Stage,
    pub amount: i64,
    pub closed_on: civil::Date,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Deal {
    fn fields(f: &mut Fields<Self>) {
        f.field(Deal::id);
        f.field(Deal::tenant);
        f.field(Deal::stage);
        f.field(Deal::amount);
        f.field(Deal::closed_on);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ)
            .scope(["north"], Ops::READ, field(Deal::tenant).eq("north"))
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            // Both bindings: the stage narrows every read, the period comes from the board.
            Metric::count("Deals")
                .over(Deal::closed_on)
                .ranges([Range::Days(7), Range::Days(30)])
                .default_range(Range::Days(30))
                .spark()
                .filter_by("stage", Deal::stage)
                .dates_from("period")
                .on_dashboard(),
            // Unbound: keeps its own ranges.
            Metric::count("Unbound")
                .over(Deal::closed_on)
                .ranges([Range::Days(7), Range::Days(30)])
                .default_range(Range::Days(30))
                .on_dashboard(),
            // A split read under the stage binding.
            Metric::partition("Stage mix", Deal::stage)
                .over(Deal::closed_on)
                .ranges([Range::Days(366)])
                .filter_by("stage", Deal::stage)
                .on_dashboard(),
        ]
    }
}

/// The rows in the board's period and stages, inside the reader's scope.
#[backroom::widget(
    roles("admin", "ops", "north"),
    reads(Deal::tenant, Deal::stage, Deal::closed_on),
    filters("period", "stage")
)]
async fn deal_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let mut clause = None;
    if let Some((start, end)) = q.filters().period("period") {
        clause = Some(field(Deal::closed_on).ge(start) & field(Deal::closed_on).lt(end));
    }
    let stages: Vec<Stage> = q.filters().values_as("stage")?;
    if !stages.is_empty() {
        let only = field(Deal::stage).is_in(stages);
        clause = Some(match clause {
            Some(clause) => clause & only,
            None => only,
        });
    }
    let rows = q
        .data::<Deal>(ctx)
        .rows(&["tenant", "stage"], clause, backroom::Sort::asc("tenant"), 50)
        .await?;
    Ok(TableData::new().text("Tenant").text("Stage").rows(
        rows.iter()
            .map(|row| cells![row.get(Deal::tenant), row.get(Deal::stage)]),
    ))
}

/// What the widget sees of the filters, as text.
#[backroom::widget(roles("admin", "ops", "north"), unscoped, filters("stage", "region", "period"))]
async fn echo_filters(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    let period = q
        .filters()
        .period("period")
        .map_or_else(|| "none".to_owned(), |(start, end)| format!("{start}..{end}"));
    Ok(KeyValueData::new()
        .entry("stage", q.filters().values("stage").join(","), None)
        .entry("region", q.filters().value("region").unwrap_or("none"), None)
        .entry("period", period, None))
}

/// Read only by admins: its filter is hidden from everyone else.
#[backroom::widget(roles("admin"), filters("secret"))]
async fn admin_secret(_: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.filters().values("secret").len() as u64))
}

static COMPUTED: AtomicI64 = AtomicI64::new(1);

/// A new number on every computation, so a hit shows as a repeat.
#[backroom::widget(roles("admin", "ops", "north"), reads(Deal::tenant), cache_for = "1m")]
async fn cached_count(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    // Through the scoped reader, so a scope applies.
    let _rows = q.data::<Deal>(ctx).count(None).await?;
    Ok(ValueCard::count(COMPUTED.fetch_add(1, Ordering::SeqCst) as u64))
}

/// Cached, and reads the stage: its filter values are part of its key.
#[backroom::widget(roles("admin"), filters("stage"), cache_for = "1m")]
async fn cached_stage(_: &AdminContext, q: WidgetQuery) -> backroom::Result<KeyValueData> {
    Ok(KeyValueData::new()
        .entry("run", Num::Int(COMPUTED.fetch_add(1, Ordering::SeqCst)), None)
        .entry("stages", q.filters().values("stage").join(","), None))
}

static FAIL_NEXT: AtomicI64 = AtomicI64::new(0);

/// Fails while `FAIL_NEXT` is set.
#[backroom::widget(roles("admin"), cache_for = "1m")]
async fn flaky_cached(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    if FAIL_NEXT.load(Ordering::SeqCst) > 0 {
        return Err(BackroomError::Internal("flaky".into()));
    }
    Ok(ValueCard::count(COMPUTED.fetch_add(1, Ordering::SeqCst) as u64))
}

/// Two figures.
#[backroom::widget(roles("admin"), unscoped, stats = 2)]
async fn pulse(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new()
        .stat("One", ValueCard::count(1))
        .stat("Two", ValueCard::count(2).compare_with(Num::Int(1), "vs before")))
}

/// One more figure than its capacity.
#[backroom::widget(roles("admin"), stats = 1)]
async fn overfull(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new()
        .stat("One", ValueCard::count(1))
        .stat("Two", ValueCard::count(2)))
}

/// Header figures and a delta column.
#[backroom::widget(roles("admin"))]
async fn chips(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ChartData> {
    Ok(ChartData::bars()
        .categories(["a", "b"])
        .series("Count", [Num::Int(1), Num::Int(2)])
        .stat("Today", Num::Int(2), Format::count())
        .chart_stat(ChartStat::new("Week", Num::Int(3), Format::count()).tone(Tone::Positive)))
}

/// Five header figures: one too many.
#[backroom::widget(roles("admin"))]
async fn too_many_chips(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ChartData> {
    let mut chart = ChartData::bars().categories(["a"]).series("Count", [Num::Int(1)]);
    for label in ["a", "b", "c", "d", "e"] {
        chart = chart.stat(label, Num::Int(1), Format::count());
    }
    Ok(chart)
}

/// Signed changes.
#[backroom::widget(roles("admin"))]
async fn deltas(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new()
        .text("Name")
        .delta("Change", Format::percent(), Polarity::LowerIsBetter)
        .rows([cells!["a", 4], cells!["b", Value::Null]]))
}

fn stage_filter() -> BoardFilter {
    BoardFilter::enum_of::<Stage>("stage", "Stage").multiple()
}

fn panel() -> BackroomPanel {
    common::panel().discover(module_path!()).dashboard(dashboard)
}

fn dashboard(d: DashboardBuilder) -> DashboardBuilder {
    {
        d.filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
            .filter(stage_filter())
            .filter(BoardFilter::select("region", "Region").options([("north", "North"), ("south", "South")]))
            .filter(BoardFilter::select("secret", "Secret").options([("x", "X")]))
            .widget(deal_rows)
            .widget(echo_filters)
            .widget(admin_secret)
            .widget(cached_count)
            .widget(cached_stage)
            .widget(flaky_cached)
            .widget(pulse)
            .widget(overfull)
            .widget(chips)
            .widget(too_many_chips)
            .widget(deltas)
            .rest()
    }
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn admin(app: &Application) -> String {
    token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn deal(app: &Application, admin: &str, tenant: &str, stage: &str, closed_on: &str) {
    app.post(format!("{API}/resources/deals"))
        .token(admin)
        .json(json!({ "tenant": tenant, "stage": stage, "amount": 10, "closed_on": closed_on }))
        .await
        .assert_status(201);
}

/// Six deals: north and south, across stages, in March 2026 (today is the 31st).
async fn seed(app: &Application) -> String {
    let admin = admin(app).await;
    app.travel_to("2026-03-31T12:00:00Z".parse::<Timestamp>().expect("time"));
    for (tenant, stage, day) in [
        ("north", "open", "2026-03-30"),
        ("north", "won", "2026-03-20"),
        ("north", "lost", "2026-02-10"),
        ("south", "won", "2026-03-29"),
        ("south", "open", "2026-03-05"),
        ("south", "won", "2026-03-02"),
    ] {
        deal(app, &admin, tenant, stage, day).await;
    }
    admin
}

async fn get(app: &Application, raw: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

fn entry<'a>(item: &'a Value, label: &str) -> &'a Value {
    item["data"]["entries"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["label"] == label))
        .map_or(&Value::Null, |entry| &entry["value"])
}

fn tenants(item: &Value) -> Vec<String> {
    item["data"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| format!("{}:{}", row[0].as_str().unwrap_or("?"), row[1].as_str().unwrap_or("?")))
        .collect()
}

fn field_keys(body: &Value) -> Vec<String> {
    body["error"]["field_keys"]
        .as_object()
        .map(|keys| keys.keys().cloned().collect())
        .unwrap_or_default()
}

// --- Parsing and the gate ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn bad_filter_values_are_422_on_their_field(app: Application) {
    let admin = seed(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    for (query, field) in [
        ("filter[nope]=1", "filters"),
        ("filter[stage]=won&filter[stage]=open", "filters"),
        ("filter[stage][eq]=won", "filters"),
        ("filter[stage]=closed", "filters.stage"),
        ("filter[region]=north,south", "filters.region"),
        ("filter[period]=2026-03-10..2026-03-01", "filters.period"),
        ("filter[period]=2024-01-01..2026-03-01", "filters.period"),
        ("filter[period]=all", "filters.period"),
        ("filter[period]=yesterday", "filters.period"),
    ] {
        let reply = get(&app, &admin, &format!("/widgets?{query}")).await;
        reply.assert_status(422);
        assert_eq!(field_keys(&reply.json()), [field], "{query}: {}", reply.json());
        assert_eq!(
            reply.header("cache-control"),
            Some("private, no-store"),
            "{query}: errors are no-store too"
        );
    }
    // MCP: a value of the wrong type, and a filters member that isn't an object.
    for (filters, field) in [(json!({ "stage": 5 }), "filters.stage"), (json!(["won"]), "filters")] {
        let reply = common::mcp_call(&app, &admin_agent, "widgets", json!({ "filters": filters })).await;
        assert!(reply.to_string().contains(field), "{reply}");
    }
}

#[laravel::test(app = app)]
async fn absent_means_the_default_and_empty_clears(app: Application) {
    let admin = seed(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let echo = |raw: Value| raw["data"].clone();
    // Absent: the period's 30 days; no stage or region.
    let item = echo(get(&app, &admin, "/widgets/echo-filters").await.json());
    assert_eq!(entry(&item, "period"), "2026-03-02..2026-04-01");
    assert_eq!(entry(&item, "stage"), "");
    assert_eq!(entry(&item, "region"), "none");
    // Cleared: no period at all.
    let item = echo(get(&app, &admin, "/widgets/echo-filters?filter[period]=").await.json());
    assert_eq!(entry(&item, "period"), "none");
    // Canonical: deduplicated, in the enum's option order.
    let item = echo(
        get(
            &app,
            &admin,
            "/widgets/echo-filters?filter[stage]=lost,open,lost&filter[period]=2026-03-01..2026-03-10",
        )
        .await
        .json(),
    );
    assert_eq!(entry(&item, "stage"), "open,lost");
    assert_eq!(
        entry(&item, "period"),
        "2026-03-01..2026-03-11",
        "the end is inclusive on the wire"
    );
    // MCP: null and [] clear, a list selects.
    let mcp = common::mcp_call(
        &app,
        &admin_agent,
        "widgets",
        json!({ "ids": ["echo-filters"], "filters": { "period": null, "stage": ["won"] } }),
    )
    .await;
    assert_eq!(entry(&mcp["items"][0], "period"), "none", "{mcp}");
    assert_eq!(entry(&mcp["items"][0], "stage"), "won");
    assert!(
        mcp["filters"].as_array().is_some_and(|filters| filters.len() == 3),
        "every filter but the one of a widget kept to people: {mcp}"
    );
}

#[laravel::test(app = app)]
async fn a_filter_no_visible_item_reads_is_hidden_and_unknown(app: Application) {
    let _ = seed(&app).await;
    let north = token(&app, "user:n", ActorKind::Human, &["north"]).await;
    let north_agent = common::agent_of(&app, &north).await;
    let schema = get(&app, &north, "/schema").await.json();
    let names: Vec<&str> = schema["dashboard"]["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .filter_map(|filter| filter["name"].as_str())
        .collect();
    assert_eq!(names, ["period", "stage", "region"], "no `secret`: {schema}");
    // The hidden name is the same 422 as an unknown one, also on a single item that doesn't read it.
    for path in ["/widgets?filter[secret]=x", "/widgets/echo-filters?filter[secret]=x"] {
        let reply = get(&app, &north, path).await;
        reply.assert_status(422);
        assert_eq!(field_keys(&reply.json()), ["filters"], "{path}");
    }
    // On MCP, a hidden name's value is never type-checked: the name answers first.
    let reply = common::mcp_call(&app, &north_agent, "widgets", json!({ "filters": { "secret": 5 } })).await;
    assert!(
        reply.to_string().contains("filters") && !reply.to_string().contains("filters.secret"),
        "{reply}"
    );
    let admin = admin(&app).await;
    let seen = get(&app, &admin, "/widgets/admin-secret?filter[secret]=x").await.json();
    assert_eq!(seen["data"]["data"]["value"], 1, "{seen}");
}

#[laravel::test(app = app)]
async fn widget_filters_narrow_inside_the_scope(app: Application) {
    let admin = seed(&app).await;
    let rows = get(&app, &admin, "/widgets/deal-rows?filter[stage]=won").await.json();
    assert_eq!(
        tenants(&rows["data"]),
        ["north:won", "south:won", "south:won"],
        "won in the last 30 days: {rows}"
    );
    // The north reader filtering on a stage south has never sees only its own rows.
    let north = token(&app, "user:n", ActorKind::Human, &["north"]).await;
    let rows = get(&app, &north, "/widgets/deal-rows?filter[stage]=won&filter[period]=")
        .await
        .json();
    assert_eq!(tenants(&rows["data"]), ["north:won"], "{rows}");
    // The manifest lists what each item reads.
    let schema = get(&app, &admin, "/schema").await.json();
    let item = schema["dashboard"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == "deal-rows")
        .cloned()
        .expect("deal-rows");
    assert_eq!(item["filters"], json!(["period", "stage"]));
}

// --- Metric bindings ---------------------------------------------------------------------------

fn item<'a>(items: &'a Value, id: &str) -> &'a Value {
    items
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .unwrap_or(&Value::Null)
}

#[laravel::test(app = app)]
async fn metrics_bind_the_stage_and_the_period(app: Application) {
    let admin = seed(&app).await;
    // The board period, 2026-03-01..2026-03-31: five deals; won ones: three.
    let all = get(&app, &admin, "/widgets?filter[period]=2026-03-01..2026-03-31")
        .await
        .json();
    let deals = item(&all["data"], "metric:deals:deals");
    assert_eq!(deals["data"]["value"], 5, "{deals}");
    assert_eq!(
        deals["period"],
        json!({ "start": "2026-03-01", "end": "2026-03-31", "timezone": "UTC" })
    );
    assert_eq!(deals["range"], Value::Null);
    assert_eq!(deals["ranges"], json!([]));
    assert_eq!(deals["data"]["compare"]["label"], "vs previous 31 days");
    assert_eq!(deals["data"]["compare"]["value"], 1, "February's deal: {deals}");
    let won = get(
        &app,
        &admin,
        "/widgets?filter[period]=2026-03-01..2026-03-31&filter[stage]=won",
    )
    .await
    .json();
    let deals = item(&won["data"], "metric:deals:deals");
    assert_eq!(deals["data"]["value"], 3, "{deals}");
    assert_eq!(
        deals["data"]["compare"]["value"], 0,
        "the previous period is filtered too"
    );
    let spark: i64 = deals["data"]["spark"]["series"][0]["values"]
        .as_array()
        .expect("spark")
        .iter()
        .filter_map(Value::as_i64)
        .sum();
    assert_eq!(spark, 3, "the sparkline is filtered too");
    // The split: only `won` has rows.
    let mix = item(&won["data"], "metric:deals:stage_mix");
    assert_eq!(mix["data"]["series"][0]["values"], json!([0, 3, 0]), "{mix}");
    // The unbound metric keeps its own range and ignores the stage.
    let unbound = item(&won["data"], "metric:deals:unbound");
    assert_eq!(unbound["range"], "30d");
    assert_eq!(unbound["data"]["value"], 5, "{unbound}");
    // The manifest offers the bound metric no range.
    let schema = get(&app, &admin, "/schema").await.json();
    let manifest = item(&schema["dashboard"]["items"], "metric:deals:deals");
    assert_eq!(manifest["ranges"], json!([]));
    assert_eq!(manifest["filters"], json!(["stage", "period"]));
}

#[laravel::test(app = app)]
async fn a_bound_metric_refuses_a_range_alone_and_ignores_it_in_a_batch(app: Application) {
    let admin = seed(&app).await;
    let reply = get(&app, &admin, "/widgets/metric:deals:deals?range=7d").await;
    reply.assert_status(422);
    assert_eq!(field_keys(&reply.json()), ["range"]);
    let batch = get(&app, &admin, "/widgets?range=7d").await.json();
    assert_eq!(item(&batch["data"], "metric:deals:unbound")["range"], "7d");
    let bound = item(&batch["data"], "metric:deals:deals");
    assert_eq!(bound["range"], Value::Null);
    assert_eq!(
        bound["period"]["start"], "2026-03-02",
        "the board's 30-day default: {bound}"
    );
    // Cleared: the metric's own default range.
    let cleared = get(&app, &admin, "/widgets/metric:deals:deals?filter[period]=")
        .await
        .json();
    assert_eq!(cleared["data"]["range"], "30d", "{cleared}");
    assert_eq!(cleared["data"]["ranges"], json!([]));
    // The resource's own metrics ignore board filters.
    let own = get(&app, &admin, "/metrics/deals/deals").await.json();
    assert_eq!(own["data"]["range"], "30d", "{own}");
}

// --- The cache -------------------------------------------------------------------------------------

async fn counted(app: &Application, raw: &str, query: &str) -> (i64, bool, Value) {
    let reply = get(app, raw, &format!("/widgets/cached-count{query}")).await;
    reply.assert_ok();
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    let body = reply.json();
    (
        body["data"]["data"]["value"].as_i64().expect("a value"),
        body["data"]["cached"].as_bool().expect("cached"),
        body["data"]["computed_at"].clone(),
    )
}

#[laravel::test(app = app)]
async fn an_unrestricted_caller_hits_its_own_entry(app: Application) {
    let admin = seed(&app).await;
    let (first, cached, at) = counted(&app, &admin, "").await;
    assert!(!cached);
    let (second, cached, again) = counted(&app, &admin, "").await;
    assert_eq!((second, cached), (first, true), "a hit");
    assert_eq!(again, at, "the stored computed_at");
    // Refresh recomputes and refills; the next read hits the new value.
    let (fresh, cached, _) = counted(&app, &admin, "?fresh=1").await;
    assert!(fresh != first && !cached);
    assert_eq!(counted(&app, &admin, "").await.0, fresh);
    // `fresh` takes exactly one item, on the single-item route only.
    get(&app, &admin, "/widgets?fresh=1").await.assert_status(422);
    get(&app, &admin, "/widgets?ids=cached-count&fresh=1")
        .await
        .assert_status(422);
    get(&app, &admin, "/widgets/cached-count?fresh=yes")
        .await
        .assert_status(422);
    // The polled interval follows the cache.
    let schema = get(&app, &admin, "/schema").await.json();
    let manifest = item(&schema["dashboard"]["items"], "cached-count");
    assert_eq!(manifest["cache_secs"], 60);
}

#[laravel::test(app = app)]
async fn each_caller_dimension_has_its_own_entry(app: Application) {
    let admin = seed(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let base = counted(&app, &admin, "").await.0;
    // Another person, two tokens of one agent with the same roles, a read-only token.
    let other = token(&app, "user:other", ActorKind::Human, &["admin"]).await;
    let agent_a = token(&app, "agent:x", ActorKind::Agent, &["ops"]).await;
    let agent_b = token(&app, "agent:x", ActorKind::Agent, &["ops"]).await;
    let read_only = token_with(&app, "agent:x", ActorKind::Agent, &["ops"], true).await;
    let mut seen = vec![base];
    for raw in [&other, &agent_a, &agent_b, &read_only, &admin_agent] {
        let value = counted(&app, raw, "").await.0;
        assert!(!seen.contains(&value), "a separate entry: {value} in {seen:?}");
        seen.push(value);
        assert_eq!(counted(&app, raw, "").await.0, value, "and it hits");
    }
    // Another surface (MCP) with the same token.
    let mcp = common::mcp_call(&app, &admin_agent, "widgets", json!({ "ids": ["cached-count"] })).await;
    let value = mcp["items"][0]["data"]["value"].as_i64().expect("value");
    assert!(!seen.contains(&value), "MCP has its own entry: {mcp}");
    // The filters and the day move the key.
    let (_, cached, _) = counted(&app, &admin, "?filter[region]=north").await;
    assert!(cached, "`cached-count` reads no filter, so they're not in its key");
    app.travel_to("2026-04-01T00:00:01Z".parse::<Timestamp>().expect("time"));
    let (next_day, cached, _) = counted(&app, &admin, "").await;
    assert!(!cached && next_day != base, "a new UTC day is a miss");
}

#[laravel::test(app = app)]
async fn a_restricted_or_impersonated_caller_computes_live(app: Application) {
    let admin = seed(&app).await;
    let base = counted(&app, &admin, "").await.0;
    let north = token(&app, "user:n", ActorKind::Human, &["north"]).await;
    let (first, cached, _) = counted(&app, &north, "").await;
    assert!(!cached && first != base);
    let (second, cached, _) = counted(&app, &north, "").await;
    assert!(
        !cached && second != first,
        "a scoped caller never reads or writes the cache"
    );
    // Viewing as someone computes live too.
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let result = app
        .scope(async move || {
            let admin = Actor::human("user:admin").roles(["admin"]);
            let ctx = rt.context(admin.clone(), Surface::Api, "trace");
            let warm = backroom::widget::resolve_one(&rt, &ctx, "cached-count", None).await?;
            let again = backroom::widget::resolve_one(&rt, &ctx, "cached-count", None).await?;
            let viewed = testing::impersonated(rt.context(admin.clone(), Surface::Api, "trace"), admin);
            let live = backroom::widget::resolve_one(&rt, &viewed, "cached-count", None).await?;
            Ok::<_, BackroomError>((warm.cached, again.cached, live.cached))
        })
        .await
        .expect("resolved");
    assert_eq!(result, (false, true, false));
}

#[laravel::test(app = app)]
async fn filter_values_and_read_only_have_their_own_entries(app: Application) {
    let admin = seed(&app).await;
    let run = |body: Value| {
        assert!(body["data"]["cached"].is_boolean(), "{body}");
        (entry(&body["data"], "run").clone(), body["data"]["cached"].clone())
    };
    let first = run(get(&app, &admin, "/widgets/cached-stage?filter[stage]=won,open")
        .await
        .json());
    assert_eq!(first.1, false);
    let same = run(get(&app, &admin, "/widgets/cached-stage?filter[stage]=open,won,open")
        .await
        .json());
    assert_eq!(same, (first.0.clone(), json!(true)), "a canonical equivalent hits");
    let other = run(get(&app, &admin, "/widgets/cached-stage?filter[stage]=won")
        .await
        .json());
    assert!(other.1 == false && other.0 != first.0, "another value misses");
    let none = run(get(&app, &admin, "/widgets/cached-stage").await.json());
    assert!(none.1 == false && none.0 != other.0, "no value misses too");
    // The same token id, read-only or not.
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let result = app
        .scope(async move || {
            let actor = |read_only| {
                Actor::agent("agent:x")
                    .roles(["admin"])
                    .token("t-1")
                    .access_mode(AccessMode::from_read_only(read_only))
            };
            let writer = rt.context(actor(false), Surface::Api, "trace");
            let reader = rt.context(actor(true), Surface::Api, "trace");
            let warm = backroom::widget::resolve_one(&rt, &writer, "cached-count", None).await?;
            let again = backroom::widget::resolve_one(&rt, &writer, "cached-count", None).await?;
            let read_only = backroom::widget::resolve_one(&rt, &reader, "cached-count", None).await?;
            Ok::<_, BackroomError>((warm.cached, again.cached, read_only.cached))
        })
        .await
        .expect("resolved");
    assert_eq!(result, (false, true, false), "read_only is its own dimension");
}

#[laravel::test(app = app)]
async fn fresh_takes_one_flag_and_refusals_never_cache(app: Application) {
    let admin = seed(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    for query in ["fresh=", "fresh=true", "fresh=1&fresh=1", "fresh=0"] {
        let reply = get(&app, &admin, &format!("/widgets/cached-count?{query}")).await;
        reply.assert_status(422);
        assert_eq!(field_keys(&reply.json()), ["fresh"], "{query}");
    }
    // MCP counts the ids as given: a repeated id is two items.
    let ids = json!(["cached-count", "cached-count"]);
    let reply = common::mcp_call(&app, &admin_agent, "widgets", json!({ "ids": ids, "fresh": true })).await;
    assert!(reply.to_string().contains("fresh"), "{reply}");
    // An authentication refusal carries no-store on both mounts.
    for path in [
        format!("{API}/widgets/cached-count"),
        format!("{WEB}/widgets/cached-count"),
    ] {
        let reply = app.get(path.clone()).header("accept", "application/json").await;
        reply.assert_status(401);
        assert_eq!(reply.header("cache-control"), Some("private, no-store"), "{path}");
    }
}

#[laravel::test(app = app)]
async fn the_locale_has_its_own_entry(app: Application) {
    seed(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let result = app
        .scope(async move || {
            let admin = Actor::human("user:admin").roles(["admin"]);
            let english = rt.context(admin.clone(), Surface::Api, "trace");
            let first = backroom::widget::resolve_one(&rt, &english, "cached-count", None).await?;
            let russian = testing::localized(rt.context(admin.clone(), Surface::Api, "trace"), "ru");
            let other = backroom::widget::resolve_one(&rt, &russian, "cached-count", None).await?;
            let again = backroom::widget::resolve_one(&rt, &russian, "cached-count", None).await?;
            Ok::<_, BackroomError>((first, other, again))
        })
        .await
        .expect("resolved");
    let (first, other, again) = result;
    assert!(!other.cached, "another locale misses");
    assert_ne!(json!(first.outcome), json!(other.outcome));
    assert!(again.cached, "and then hits its own entry");
}

#[laravel::test(app = app)]
async fn checks_run_before_the_cache_and_errors_are_never_stored(app: Application) {
    let admin = seed(&app).await;
    let ops = token(&app, "user:ops", ActorKind::Human, &["ops"]).await;
    let _ = counted(&app, &ops, "").await;
    // A role without the widget is 404, cache or no cache.
    let none = token(&app, "user:ops", ActorKind::Human, &["viewer"]).await;
    let reply = get(&app, &none, "/widgets/cached-count").await;
    reply.assert_not_found();
    assert_eq!(
        reply.header("cache-control"),
        Some("private, no-store"),
        "a masked 404 is no-store"
    );
    // An error isn't stored: the next call computes.
    FAIL_NEXT.store(1, Ordering::SeqCst);
    let failed = get(&app, &admin, "/widgets/flaky-cached").await;
    assert_eq!(failed.status().as_u16(), 500);
    FAIL_NEXT.store(0, Ordering::SeqCst);
    let ok = get(&app, &admin, "/widgets/flaky-cached").await.json();
    assert_eq!(ok["data"]["cached"], false, "{ok}");
}

// --- Shapes --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn stats_cards_chips_and_deltas(app: Application) {
    let admin = seed(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let stats = get(&app, &admin, "/widgets/pulse").await.json();
    assert_eq!(stats["data"]["data"]["kind"], "stats");
    assert_eq!(
        stats["data"]["data"]["stats"][1]["card"]["compare"]["label"],
        "vs before"
    );
    let schema = get(&app, &admin, "/schema").await.json();
    let manifest = item(&schema["dashboard"]["items"], "pulse");
    assert_eq!(
        (manifest["stats"].clone(), manifest["span"].clone()),
        (json!(2), json!("full"))
    );
    // More entries than the capacity, or more than four chips, is the item's data error.
    for id in ["overfull", "too-many-chips"] {
        let reply = get(&app, &admin, &format!("/widgets/{id}")).await;
        assert_eq!(reply.status().as_u16(), 500, "{id}: {}", reply.json());
    }
    let chip_reply = get(&app, &admin, "/widgets/chips").await.json();
    assert_eq!(
        chip_reply["data"]["data"]["stats"][1]["tone"], "positive",
        "{chip_reply}"
    );
    let delta_reply = get(&app, &admin, "/widgets/deltas").await.json();
    assert_eq!(
        delta_reply["data"]["data"]["columns"][1]["cell"],
        json!({ "type": "delta", "format": { "type": "percent", "decimals": null }, "polarity": "lower_is_better" }),
        "{delta_reply}"
    );
    let mcp = common::mcp_call(&app, &admin_agent, "widgets", json!({ "ids": ["pulse"] })).await;
    assert_eq!(mcp["items"][0]["data"]["kind"], "stats", "{mcp}");
}

#[test]
fn stored_views_round_trip_the_new_shapes() {
    use backroom::view::StoredView;
    let shapes = [
        WidgetData::Stats(StatsData::new().stat("One", ValueCard::count(1))),
        WidgetData::Chart(ChartData::bars().categories(["a"]).series("Count", [Num::Int(1)]).stat(
            "Today",
            Num::Int(1),
            Format::count(),
        )),
        WidgetData::Table(
            TableData::new()
                .delta("Change", Format::number(), Polarity::HigherIsBetter)
                .rows([cells![Num::Decimal("1.5".into())]]),
        ),
    ];
    for data in shapes {
        assert_eq!(StoredView::encode(&data).decode(), Some(data.clone()));
    }
    // A chart stored before header figures still reads.
    let chart = StoredView::encode(&WidgetData::Chart(
        ChartData::bars().categories(["a"]).series("x", [Num::Int(1)]),
    ));
    assert!(!chart.as_value().to_string().contains("stats"));
    assert!(chart.decode().is_some());
}

// --- Pages and the bearer API ----------------------------------------------------------------------

#[backroom::widget(roles("admin"), unscoped, filters("stage"))]
async fn page_stage(_: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.filters().values("stage").len() as u64))
}

fn paged() -> Application {
    common::configure_with(
        common::panel().discover(module_path!()).dashboard(dashboard).page(
            Page::new("deals", "Deals")
                .filter(stage_filter())
                .widget(page_stage)
                .metric::<Deal>("deals"),
        ),
    )
    .create()
}

#[laravel::test(app = paged)]
async fn page_items_take_filters_on_every_surface(app: Application) {
    let admin = admin(&app).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let reply = get(&app, &admin, "/pages/deals/items/page-stage?filter[stage]=won,lost").await;
    reply.assert_ok();
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    assert_eq!(reply.json()["data"]["data"]["value"], 2);
    get(&app, &admin, "/pages/deals/items?filter[stage]=nope")
        .await
        .assert_status(422);
    get(&app, &admin, "/pages/deals/items?ids=page-stage&fresh=1")
        .await
        .assert_status(422);
    // A page that isn't there stays a 404, whatever filters or flags were sent.
    for query in ["filter[stage]=nope", "filter[stage]=a&filter[stage]=b", "fresh=yes"] {
        get(&app, &admin, &format!("/pages/nope/items?{query}"))
            .await
            .assert_status(404);
        get(&app, &admin, &format!("/pages/nope/items/page-stage?{query}"))
            .await
            .assert_status(404);
    }
    for args in [
        json!({ "id": "nope", "filters": 3 }),
        json!({ "id": "nope", "range": 5 }),
    ] {
        let mcp = common::mcp_call(&app, &admin_agent, "pages_get", args).await;
        assert!(mcp.to_string().contains("not_found"), "{mcp}");
    }
    // A range that isn't a string answers after the filters, as a bad range does.
    let args = json!({ "id": "deals", "range": 5, "filters": { "stage": "nope" } });
    let mcp = common::mcp_call(&app, &admin_agent, "pages_get", args).await;
    assert!(mcp.to_string().contains("filters.stage"), "{mcp}");
    // `deals` binds `period` too, but the page has no such filter: that binding is inactive.
    let items = get(&app, &admin, "/pages/deals/items").await.json();
    assert_eq!(item(&items["data"], "metric:deals:deals")["range"], "30d", "{items}");
    let schema = get(&app, &admin, "/schema").await.json();
    let page = schema["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == "deals"))
        .cloned()
        .expect("page");
    assert_eq!(page["filters"][0]["name"], "stage");
    let mcp = common::mcp_call(
        &app,
        &admin_agent,
        "pages_get",
        json!({ "id": "deals", "items": ["page-stage"], "filters": { "stage": ["won"] } }),
    )
    .await;
    assert_eq!(mcp["items"][0]["data"]["value"], 1, "{mcp}");
    assert_eq!(mcp["filters"][0]["name"], "stage");
    let list = common::mcp_call(&app, &admin_agent, "pages_list", json!({})).await;
    assert_eq!(list["pages"][0]["filters"][0]["name"], "stage", "{list}");
    // The session mount answers the same.
    let person = common::user(&app, "admin@example.com", "admin").await;
    let session = app
        .get(format!("{WEB}/pages/deals/items/page-stage?filter[stage]=won"))
        .acting_as(&person)
        .header("accept", "application/json")
        .await;
    session.assert_ok();
    assert_eq!(session.json()["data"]["data"]["value"], 1);
}

// --- boot checks ------------------------------------------------------------------------------------

async fn boot_error(panel: BackroomPanel, store: &str) -> String {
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

/// A panel with no resources and just the boot tests' widgets, so only `build`'s problems show.
fn board(build: impl Fn(DashboardBuilder) -> DashboardBuilder + Send + Sync + 'static) -> BackroomPanel {
    common::panel()
        .discover("it::m19b_none")
        .dashboard(move |d| build(d).rest())
}

#[backroom::widget(roles("admin"), stats = 3)]
async fn three(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new())
}

#[backroom::widget(roles("admin"), filters("period"), poll = "10s", cache_for = "5s")]
async fn period_reader(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

#[laravel::test]
async fn boot_refuses_bad_boards() {
    let period = || BoardFilter::dates("period", "Period");
    for (panel, expected) in [
        (
            board(move |d| d.filter(period()).filter(period()).widget(period_reader)),
            "declared twice",
        ),
        (
            board(move |d| {
                d.filter(period())
                    .filter(BoardFilter::dates("other", "Other"))
                    .widget(period_reader)
            }),
            "at most one dates filter",
        ),
        (
            board(move |d| {
                d.filter(period())
                    .filter(BoardFilter::select("region", "Region").options([("a b", "A")]))
                    .widget(period_reader)
            }),
            "region",
        ),
        (
            board(move |d| d.filter(period()).filter(stage_filter()).widget(period_reader)),
            "no item reads the filter `stage`",
        ),
        (board(|d| d.widget(period_reader)), "which the board doesn't declare"),
        (
            board(move |d| d.filter(period()).widget(period_reader).widget(three).span(2)),
            "stats card",
        ),
    ] {
        let error = boot_error(panel, "memory").await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
    // A cache over a store that keeps nothing.
    let error = boot_error(board(move |d| d.filter(period()).widget(period_reader)), "discard").await;
    assert!(error.contains("discards values"), "{error}");
    // A page whose only block is a record still has its filters checked.
    let bare = common::panel()
        .discover(module_path!())
        .dashboard(dashboard)
        .page(Page::new("bare", "Bare").filter(period()).record::<Deal>(1));
    let error = boot_error(bare, "memory").await;
    assert!(
        error.contains("page `bare`") && error.contains("no item reads the filter `period`"),
        "{error}"
    );
}
