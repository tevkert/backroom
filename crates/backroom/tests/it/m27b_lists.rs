//! List widgets and filter-synced KPIs: a synced
//! strip reads exactly the list's rows (filter, view, search, trash), an unsynced one ignores the
//! list's parameters, the `list:{slug}` cache and its bypass, `within_list` refusals, synced
//! metrics, and the MCP tool.

use crate::common;

use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::metric::Bucketing;
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

mod tickets {
    use super::*;

    #[model(table = "m27b_tickets")]
    #[derive(Admin)]
    pub struct Ticket {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub points: i64,
        pub opened_at: Timestamp,
        pub created_at: Option<Timestamp>,
        pub updated_at: Option<Timestamp>,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Ticket {
        fn options(o: &mut Options<Self>) {
            o.search((Ticket::title,));
            o.list_widget(synced).sync_list();
            o.list_widget(unsynced);
            o.list_widget(cached).sync_list();
            o.list_widget(stray);
            o.list_widget(elsewhere).sync_list();
            o.list_widget(shared);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Ticket::id);
            f.field(Ticket::title);
            f.field(Ticket::status);
            f.field(Ticket::points).sortable(true);
            f.field(Ticket::opened_at).sortable(true);
        }

        fn filters() -> Filters<Self> {
            filters![Filter::new("state", |status: String| field(Ticket::status).eq(status)).agent()]
        }

        fn views() -> Views<Self> {
            views![View::new("big", "Big").filter(field(Ticket::points).ge(5_i64)).agent()]
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn metrics() -> Metrics<Self> {
            metrics![Metric::count("Listed").sync_list(), Metric::count("Everything"),]
        }
    }
}

use tickets::Ticket;

const MARCH: (&str, &str) = ("2026-03-01", "2026-04-01");

fn march() -> (laravel::time::civil::Date, laravel::time::civil::Date) {
    (MARCH.0.parse().expect("date"), MARCH.1.parse().expect("date"))
}

/// Every reader within the list: `count|sum|bucket total|row ids|typed row ids`.
#[backroom::widget(roles("admin"), reads(Ticket::id, Ticket::points, Ticket::opened_at))]
async fn synced(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let scoped = q.data::<Ticket>(ctx).within_list();
    let count = scoped.count(None).await?;
    let sum = scoped.aggregate(AggregateOp::Sum, Ticket::points, None).await?;
    let buckets = scoped
        .count_buckets(Ticket::opened_at, Bucketing::Daily, march(), None)
        .await?;
    let ids = |rows: Vec<backroom::widget::ScopedRow<Ticket>>| {
        let mut ids: Vec<i64> = rows.iter().filter_map(|row| row.get(Ticket::id)).collect();
        ids.sort_unstable();
        ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")
    };
    let rows = scoped.rows(&["id"], None, backroom::Sort::asc("id"), 50).await?;
    let typed = scoped
        .rows_typed((Ticket::id,), None, ColumnSort::asc(Ticket::opened_at), 50)
        .await?;
    let mut card = ValueCard::count(count);
    card.label = Some(format!(
        "{count}|{}|{}|{}|{}",
        sum.map_or_else(|| "null".to_owned(), |sum| json!(sum).to_string()),
        buckets
            .total
            .map_or_else(|| "null".to_owned(), |total| json!(total).to_string()),
        ids(rows),
        ids(typed),
    ));
    Ok(card)
}

/// Every row, whatever the list shows.
#[backroom::widget(roles("admin"), reads(Ticket::id))]
async fn unsynced(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Ticket>(ctx).count(None).await?))
}

static CACHED: AtomicUsize = AtomicUsize::new(0);

/// A cached synced count.
#[backroom::widget(roles("admin"), cache_for = "5m", reads(Ticket::id))]
async fn cached(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    CACHED.fetch_add(1, Ordering::SeqCst);
    Ok(ValueCard::count(q.data::<Ticket>(ctx).within_list().count(None).await?))
}

/// A cached unsynced count, on both resources' lists.
#[backroom::widget(roles("admin"), cache_for = "5m", reads(Ticket::id))]
async fn shared(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Ticket>(ctx).count(None).await?))
}

/// `within_list()` on an unsynced placement: a bug.
#[backroom::widget(roles("admin"), reads(Ticket::id))]
async fn stray(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Ticket>(ctx).within_list().count(None).await?))
}

mod others {
    use super::*;

    #[model(table = "m27b_visits")]
    #[derive(Admin)]
    pub struct Stamp {
        pub id: i64,
        pub visitor: String,
        pub price: laravel::numeric::Decimal,
        pub at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Stamp {
        fn options(o: &mut Options<Self>) {
            o.list_widget(super::shared);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

use others::Stamp;

/// `within_list()` for another model than the list's: a bug.
#[backroom::widget(roles("admin"), reads(Ticket::id, Stamp::id))]
async fn elsewhere(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Stamp>(ctx).within_list().count(None).await?))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .dashboard(|d| d.widget(cached).widget(synced).widget(shared).rest())
}

/// Rows of `(title, status, points, opened day, trashed)`.
async fn seed(app: &Application) {
    let rows = [
        ("alpha one", "open", 3, "2026-03-02", false),
        ("alpha two", "open", 8, "2026-03-03", false),
        ("beta", "closed", 5, "2026-03-03", false),
        ("gamma", "open", 1, "2026-03-04", true),
        ("alpha gone", "closed", 13, "2026-03-05", true),
    ];
    let rows: Vec<Values> = rows
        .iter()
        .map(|(title, status, points, day, trashed)| {
            let at: Timestamp = format!("{day}T12:00:00Z").parse().expect("time");
            Values::new()
                .set("title", (*title).to_owned())
                .set("status", (*status).to_owned())
                .set("points", *points)
                .set("opened_at", at)
                .set("deleted_at", trashed.then_some(at))
        })
        .collect();
    app.scope(async || common::insert_rows("m27b_tickets", rows).await)
        .await
        .expect("seed");
}

async fn setup() -> (Application, String) {
    let app = common::configure_with(panel()).create();
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    seed(&app).await;
    (app, admin)
}

/// `{slug}/list`'s ids and point total for `query`.
async fn listed(app: &Application, admin: &str, query: &str) -> (Vec<i64>, i64) {
    let response = app
        .get(format!("{API}/resources/tickets?{query}&per_page=100"))
        .token(admin)
        .await;
    let body = response.json();
    assert_eq!(response.status(), 200, "{query}: {body}");
    let rows = body["data"].as_array().unwrap_or_else(|| panic!("{query}: {body}"));
    let mut ids: Vec<i64> = rows.iter().map(|row| row["id"].as_i64().expect("id")).collect();
    ids.sort_unstable();
    let points = rows.iter().map(|row| row["points"].as_i64().expect("points")).sum();
    (ids, points)
}

async fn list_widget(app: &Application, admin: &str, id: &str, query: &str) -> Value {
    let response = app
        .get(format!("{API}/resources/tickets/list-widgets/{id}?{query}"))
        .token(admin)
        .await;
    response.json()["data"].clone()
}

#[laravel::test]
async fn a_synced_strip_reads_exactly_the_lists_rows() {
    let (app, admin) = setup().await;
    for query in [
        "",
        "filter[state]=open",
        "view=big",
        "q=alpha",
        "trashed=only",
        "trashed=with",
        "filter[state]=closed&trashed=with&q=alpha",
    ] {
        let (ids, points) = listed(&app, &admin, query).await;
        let item = list_widget(&app, &admin, "synced", query).await;
        let ids = ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        let sum = if ids.is_empty() {
            "0".to_owned()
        } else {
            points.to_string()
        };
        let count = if ids.is_empty() { 0 } else { ids.split(',').count() };
        assert_eq!(
            item["data"]["label"],
            format!("{count}|{sum}|{count}|{ids}|{ids}"),
            "{query}: {item}"
        );
        // The unsynced item ignores the list's parameters.
        let all = list_widget(&app, &admin, "unsynced", query).await;
        assert_eq!(all["data"]["value"], 3, "{query}: {all}");
    }
    // A refused list query is refused the same way as on the list.
    let bad = app
        .get(format!("{API}/resources/tickets/list-widgets/synced?view=nope"))
        .token(&admin)
        .await;
    let listed_bad = app
        .get(format!("{API}/resources/tickets?view=nope"))
        .token(&admin)
        .await;
    assert_eq!(bad.status(), listed_bad.status(), "{}", bad.json());
    // The strip resolves the visible ones in order (the two bugs fail as items).
    let strip = app
        .get(format!("{API}/resources/tickets/list-widgets?filter[state]=open"))
        .token(&admin)
        .await
        .json();
    let ids: Vec<&str> = strip["data"]
        .as_array()
        .unwrap_or_else(|| panic!("{strip}"))
        .iter()
        .map(|item| item["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        ["synced", "unsynced", "cached", "stray", "elsewhere", "shared"],
        "{strip}"
    );
}

#[laravel::test]
async fn within_list_is_a_bug_off_a_synced_placement_of_the_lists_model() {
    let (app, admin) = setup().await;
    for id in ["stray", "elsewhere"] {
        let item = list_widget(&app, &admin, id, "").await;
        assert!(item["data"].is_null(), "{id}: {item}");
        assert_eq!(item["error"]["code"], "internal_error", "{id}: {item}");
    }
    // The synced widget on the dashboard: no list there.
    let dashboard = app.get(format!("{API}/widgets/synced")).token(&admin).await.json();
    assert_eq!(dashboard["data"]["error"]["code"], "internal_error", "{dashboard}");
}

#[laravel::test]
async fn list_widgets_cache_on_their_own_board_and_bypass_with_any_predicate() {
    let (app, admin) = setup().await;
    let calls = || CACHED.load(Ordering::SeqCst);
    // The dashboard and the list are two boards: a warm dashboard entry of the same widget never
    // answers the list (review: `shared` succeeds on both, so a shared key would hit).
    let board = app.get(format!("{API}/widgets/shared")).token(&admin).await.json();
    assert_eq!(board["data"]["data"]["value"], 3, "{board}");
    let warm = app.get(format!("{API}/widgets/shared")).token(&admin).await.json();
    assert_eq!(warm["data"]["cached"], true, "{warm}");
    let listed = list_widget(&app, &admin, "shared", "").await;
    assert_eq!(listed["cached"], false, "the list's own entry: {listed}");
    assert_eq!(list_widget(&app, &admin, "shared", "").await["cached"], true);
    // The dashboard copy of `cached` fails (no list) and never seeds the list's entry.
    let first = list_widget(&app, &admin, "cached", "").await;
    assert_eq!(first["cached"], false, "{first}");
    assert_eq!(first["data"]["value"], 3, "{first}");
    let before = calls();
    let second = list_widget(&app, &admin, "cached", "").await;
    assert_eq!(second["cached"], true, "{second}");
    assert_eq!(calls(), before, "served from the cache");
    for query in ["filter[state]=open", "view=big", "q=alpha", "trashed=with"] {
        let item = list_widget(&app, &admin, "cached", query).await;
        assert_eq!(item["cached"], false, "{query}: {item}");
        let again = list_widget(&app, &admin, "cached", query).await;
        assert_eq!(again["cached"], false, "{query} bypasses the cache: {again}");
    }
}

#[laravel::test]
async fn synced_metrics_read_the_list_and_others_ignore_it() {
    let (app, admin) = setup().await;
    let metric = |name: &'static str, query: &'static str| {
        let app = &app;
        let admin = &admin;
        async move {
            app.get(format!("{API}/metrics/tickets/{name}?{query}"))
                .token(admin)
                .await
                .json()["data"]["data"]["value"]
                .clone()
        }
    };
    assert_eq!(metric("listed", "").await, 3);
    assert_eq!(metric("listed", "filter[state]=open").await, 2);
    assert_eq!(metric("listed", "trashed=only").await, 2);
    assert_eq!(metric("everything", "filter[state]=open").await, 3);
}

#[laravel::test]
async fn the_mcp_tool_takes_the_lists_arguments() {
    let (app, _) = setup().await;
    let agent = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &agent).await;
    assert!(
        tools.iter().any(|tool| tool["name"] == "tickets_list_widgets"),
        "{:?}",
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or("?"))
            .collect::<Vec<_>>()
    );
    let result = common::mcp_call(
        &app,
        &agent,
        "tickets_list_widgets",
        json!({ "id": "synced", "filters": { "state": "open" }, "q": "alpha" }),
    )
    .await;
    let item = &result["items"][0];
    assert_eq!(item["data"]["value"], 2, "{result}");
    // `metrics` with list arguments needs `resource`.
    let refused = common::mcp_call(&app, &agent, "metrics", json!({ "filters": { "state": "open" } })).await;
    assert!(refused.to_string().contains("synced metrics"), "{refused}");
    let listed = common::mcp_call(
        &app,
        &agent,
        "metrics",
        json!({ "resource": "tickets", "name": "listed", "filters": { "state": "open" } }),
    )
    .await;
    assert!(listed.to_string().contains("\"value\":2"), "{listed}");
}

#[laravel::test]
async fn list_widget_entries_are_per_actor_and_per_resource() {
    let (app, admin) = setup().await;
    let other = common::token(&app, "user:other", ActorKind::Human, &["admin"]).await;
    // `shared`, not `cached`: another test counts `cached`'s computations.
    let first = list_widget(&app, &admin, "shared", "").await;
    assert_eq!(first["cached"], false, "{first}");
    assert_eq!(list_widget(&app, &admin, "shared", "").await["cached"], true);
    // Another actor never reads the first actor's entry.
    let theirs = list_widget(&app, &other, "shared", "").await;
    assert_eq!(theirs["cached"], false, "{theirs}");
    // One widget on two resources' lists: two entries.
    let stamps = app
        .get(format!("{API}/resources/stamps/list-widgets/shared"))
        .token(&admin)
        .await
        .json()["data"]
        .clone();
    assert_eq!(stamps["cached"], false, "{stamps}");
    assert_eq!(stamps["data"]["value"], 3, "{stamps}");
    assert_eq!(list_widget(&app, &admin, "shared", "").await["cached"], true);
}

#[laravel::test]
async fn the_list_widgets_tool_follows_narrowing() {
    let (app, _) = setup().await;
    let minted = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("m27b-narrow").await)
                .await
        })
        .await
        .expect("minted");
    let names = |tools: Vec<backroom::tools::ToolSpec>| tools.into_iter().map(|tool| tool.name).collect::<Vec<_>>();
    let open = app
        .scope(async || minted.acting.tools().list().await)
        .await
        .expect("list");
    assert!(names(open).contains(&"tickets_list_widgets".to_owned()));
    let read_only = app
        .scope(async || minted.acting.tools().read_only().list().await)
        .await
        .expect("list");
    assert!(
        names(read_only).contains(&"tickets_list_widgets".to_owned()),
        "a read tool stays under read_only()"
    );
    let narrowed = app
        .scope(async || minted.acting.tools().resources(["stamps"]).list().await)
        .await
        .expect("list");
    let narrowed = names(narrowed);
    assert!(!narrowed.contains(&"tickets_list_widgets".to_owned()), "{narrowed:?}");
    assert!(narrowed.contains(&"stamps_list".to_owned()), "{narrowed:?}");
    let chosen = app
        .scope(async || minted.acting.tools().resources(["tickets"]).list().await)
        .await
        .expect("list");
    assert!(names(chosen).contains(&"tickets_list_widgets".to_owned()));
    let refused = app
        .scope(async || {
            minted
                .acting
                .tools()
                .resources(["stamps"])
                .call("tickets_list_widgets", json!({}))
                .await
        })
        .await;
    assert!(
        refused.as_ref().is_err() || refused.as_ref().is_ok_and(|output| output.is_error),
        "{refused:?}"
    );
}
