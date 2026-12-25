//! Every read path that doesn't ask for trash leaves trashed rows out. A
//! soft-deleting resource with live and trashed rows in different numbers, read through the
//! scoped widget reader, the metrics, widget record titles, and `with=pending`; each count is
//! exact, so a trashed row that leaked in would change it.

use crate::common;

use crate::common::token;
use backroom::Sort;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.title(Order::number);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS).scope(
            ["north"],
            Ops::READ,
            field(Order::status).eq("pending"),
        )
    }

    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Orders").on_dashboard(),]
    }

    fn actions() -> Actions<Self> {
        actions![flag]
    }
}

/// Flags the order, once an admin approves.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn flag(_order: One<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Flagged."))
}

/// Orders in the reader's scope: their count and their numbers.
#[backroom::widget(roles("admin", "north"), reads(Order::number, Order::status))]
async fn order_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<TableData> {
    let orders = q.data::<Order>(ctx);
    let count = orders.count(None).await?;
    let rows = orders.rows(&["number"], None, Sort::asc("number"), 50).await?;
    Ok(TableData::new()
        .text("Number")
        .number("Count", Format::number())
        .rows(rows.iter().map(|row| cells![row.get(Order::number), Num::from(count)])))
}

/// Every order key ever created (1 to 6) as a record cell: only live ones get a title.
#[backroom::widget(roles("admin"))]
async fn order_links(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    // Every order's key, trashed ones included (ids keep counting between tests on a server).
    let ids = laravel::db::table("m13_orders")
        .order_by("id")
        .pluck::<i64>("id")
        .await?;
    Ok(TableData::new()
        .record("Order", "orders")
        .rows(ids.into_iter().map(|id| cells![id])))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).dashboard(|d| {
        d.widget(order_rows)
            .widget(order_links)
            .metric::<Order>("orders")
            .rest()
    }))
    .create()
}

const API: &str = "/api/admin/v2";

/// Four live orders (three pending) and two trashed (both pending), so a trashed row that leaked
/// into any read changes its count.
async fn seed(app: &Application, admin: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for (number, status) in [
        ("L-1", "pending"),
        ("L-2", "pending"),
        ("L-3", "pending"),
        ("L-4", "shipped"),
        ("T-1", "pending"),
        ("T-2", "pending"),
    ] {
        let created = app
            .post(format!("{API}/resources/orders"))
            .token(admin)
            .json(json!({ "number": number, "status": status }))
            .await;
        created.assert_status(201);
        ids.push(created.json()["data"]["id"].to_string());
    }
    for id in &ids[4..] {
        app.delete(format!("{API}/resources/orders/records/{id}"))
            .token(admin)
            .await
            .assert_status(204);
    }
    ids
}

fn numbers(item: &Value) -> Vec<String> {
    item["data"]["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[laravel::test(app = app)]
async fn the_scoped_widget_reader_leaves_trash_out(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    seed(&app, &admin).await;
    let north = token(&app, "user:2", ActorKind::Human, &["north"]).await;
    for (raw, expected) in [
        (&admin, &["L-1", "L-2", "L-3", "L-4"][..]),
        (&north, &["L-1", "L-2", "L-3"][..]),
    ] {
        let item = app.get(format!("{API}/widgets/order-rows")).token(raw).await;
        item.assert_ok();
        let data = item.json()["data"].clone();
        assert_eq!(numbers(&data), expected, "{data}");
        assert_eq!(data["data"]["rows"][0][1], expected.len(), "the reader's count: {data}");
    }
}

#[laravel::test(app = app)]
async fn metrics_count_live_rows_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    seed(&app, &admin).await;
    let north = token(&app, "user:2", ActorKind::Human, &["north"]).await;
    for (raw, count) in [(&admin, 4), (&north, 3)] {
        let item = app.get(format!("{API}/widgets/metric:orders:orders")).token(raw).await;
        item.assert_ok();
        assert_eq!(item.json()["data"]["data"]["value"], count, "{}", item.text());
        let metric = app.get(format!("{API}/metrics/orders/orders")).token(raw).await;
        metric.assert_ok();
        assert_eq!(metric.json()["data"]["data"]["value"], count, "{}", metric.text());
    }
}

#[laravel::test(app = app)]
async fn record_titles_name_live_records_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ids = seed(&app, &admin).await;
    let item = app.get(format!("{API}/widgets/order-links")).token(&admin).await;
    item.assert_ok();
    let records = item.json()["data"]["records"]["orders"].clone();
    // Keyed by id as text, so sorted here: "100" comes before "99" in the map.
    let mut titled: Vec<&str> = records
        .as_object()
        .expect("titles")
        .values()
        .filter_map(|title| title["title"].as_str())
        .collect();
    titled.sort_unstable();
    assert_eq!(titled, ["L-1", "L-2", "L-3", "L-4"], "{records}");
    for id in &ids[4..] {
        assert!(
            records.get(id.as_str()).is_none(),
            "trashed {id} has no title: {records}"
        );
    }
}

#[laravel::test(app = app)]
async fn with_pending_answers_for_a_live_record_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ids = seed(&app, &admin).await;
    let clerk = token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    // A request on a live order, and one on an order trashed after it was asked for.
    for id in [&ids[0], &ids[3]] {
        app.post(format!("{API}/resources/orders/actions/flag"))
            .token(&clerk)
            .json(json!({ "target_ids": [id] }))
            .await
            .assert_status(202);
    }
    app.delete(format!("{API}/resources/orders/records/{}", ids[3]))
        .token(&admin)
        .await
        .assert_status(204);

    let live = app
        .get(format!("{API}/resources/orders/records/{}?with=pending", ids[0]))
        .token(&admin)
        .await;
    live.assert_ok();
    assert_eq!(live.json()["pending"]["data"].as_array().map(Vec::len), Some(1));
    // The trashed one: not found on a live read, its request included.
    let gone = app
        .get(format!("{API}/resources/orders/records/{}?with=pending", ids[3]))
        .token(&admin)
        .await;
    gone.assert_not_found();
    assert!(!gone.text().contains("approval"), "{}", gone.text());
    let gone = app
        .get(format!("{API}/resources/orders/records/{}?with=pending", ids[3]))
        .token(&clerk)
        .await;
    gone.assert_not_found();
    // Asked for with its trash, the record and its request show to who may see trash.
    let shown = app
        .get(format!(
            "{API}/resources/orders/records/{}?trashed=with&with=pending",
            ids[3]
        ))
        .token(&admin)
        .await;
    shown.assert_ok();
    assert_eq!(shown.json()["pending"]["data"].as_array().map(Vec::len), Some(1));
}
