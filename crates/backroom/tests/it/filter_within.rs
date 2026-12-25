//! `within`: a relative period on the panel's clock (`filter[at][within]=7d`), on dates, civil
//! date-times and timestamps alike, through lists, counts, exports and MCP. Every other field
//! refuses it before it becomes bounds, and a notification's stored list link never takes it.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime, Time, date};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "within_groups")]
#[derive(Admin)]
pub struct WithinGroup {
    pub id: i64,
    pub name: String,
}

#[model(table = "within_events")]
#[derive(Admin)]
pub struct WithinEvent {
    pub id: i64,
    pub title: String,
    pub qty: i64,
    pub day: Option<Date>,
    pub local_at: Option<DateTime>,
    pub at: Option<Timestamp>,
    pub opens: Option<Time>,
    pub group_id: Option<i64>,
    #[belongs_to]
    pub group: BelongsTo<Option<WithinGroup>>,
}

#[backroom::resource]
impl ModelResource for WithinGroup {
    fn fields(f: &mut Fields<Self>) {
        f.field(WithinGroup::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for WithinEvent {
    fn fields(f: &mut Fields<Self>) {
        f.field(WithinEvent::id);
        f.field(WithinEvent::title);
        f.field(WithinEvent::qty).filterable(true);
        f.field(WithinEvent::day).filterable(true);
        f.field(WithinEvent::local_at).filterable(true);
        f.field(WithinEvent::at).filterable(true);
        f.field(WithinEvent::opens).filterable(true);
        f.field(WithinEvent::group_id);
        f.via("group_name", WithinEvent::group_id, WithinGroup::name)
            .filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn paris() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("Europe/Paris").expect("zone")
}

/// A panel on Paris's clock, at `now` (UTC).
fn app_at(now: &str) -> Application {
    let panel = common::panel()
        .discover(module_path!())
        .timezone(paris())
        .agent_notifications(|n| n.from(["admin"]).to(["admin"]));
    let app = common::configure_with(panel).create();
    app.travel_to(now.parse::<Timestamp>().expect("time"));
    app
}

fn instant(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// Rows named by what they hold: `title`, and one of the three columns set.
async fn seed(app: &Application, rows: Vec<(&str, Values)>) {
    let rows = rows
        .into_iter()
        .map(|(title, values)| values.set("title", title).set("qty", 1_i64))
        .collect();
    app.scope(async || common::insert_rows("within_events", rows).await)
        .await
        .expect("seed");
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// The titles a list query matches, sorted.
async fn titles(app: &Application, token: &str, query: &str) -> Vec<String> {
    let response = app
        .get(format!("{API}/resources/within-events?{query}&per_page=100"))
        .token(token)
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{query}: {body}");
    let mut titles: Vec<String> = body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["title"].as_str().expect("title").to_owned())
        .collect();
    titles.sort();
    titles
}

/// 10:00 on 9 December 2026 in Paris: the last 7 days are 3–9 December, Paris time.
const NOW: &str = "2026-12-09T09:00:00Z";

#[laravel::test]
async fn within_covers_whole_days_on_the_panel_clock() {
    let app = app_at(NOW);
    seed(
        &app,
        vec![
            // Dates are calendar days, as stored.
            ("day-before", Values::new().set("day", date(2026, 12, 2))),
            ("day-first", Values::new().set("day", date(2026, 12, 3))),
            ("day-today", Values::new().set("day", date(2026, 12, 9))),
            ("day-tomorrow", Values::new().set("day", date(2026, 12, 10))),
            // Civil date-times are Paris wall time, as stored.
            (
                "local-before",
                Values::new().set("local_at", date(2026, 12, 2).at(23, 59, 0, 0)),
            ),
            (
                "local-first",
                Values::new().set("local_at", date(2026, 12, 3).at(0, 0, 0, 0)),
            ),
            (
                "local-today",
                Values::new().set("local_at", date(2026, 12, 9).at(23, 59, 0, 0)),
            ),
            (
                "local-tomorrow",
                Values::new().set("local_at", date(2026, 12, 10).at(0, 0, 0, 0)),
            ),
            // Instants: 3 December starts at 23:00 UTC on the 2nd in Paris.
            ("at-before", Values::new().set("at", instant("2026-12-02T22:59:00Z"))),
            ("at-first", Values::new().set("at", instant("2026-12-02T23:30:00Z"))),
            ("at-today", Values::new().set("at", instant("2026-12-09T22:30:00Z"))),
            ("at-tomorrow", Values::new().set("at", instant("2026-12-09T23:30:00Z"))),
        ],
    )
    .await;
    let admin = admin(&app).await;
    assert_eq!(
        titles(&app, &admin, "filter[day][within]=7d").await,
        ["day-first", "day-today"]
    );
    assert_eq!(
        titles(&app, &admin, "filter[local_at][within]=7d").await,
        ["local-first", "local-today"]
    );
    assert_eq!(
        titles(&app, &admin, "filter[at][within]=7d").await,
        ["at-first", "at-today"]
    );
    assert_eq!(titles(&app, &admin, "filter[day][within]=today").await, ["day-today"]);
    assert_eq!(titles(&app, &admin, "filter[at][within]=today").await, ["at-today"]);
    assert_eq!(
        titles(&app, &admin, "filter[day][within]=mtd").await,
        ["day-before", "day-first", "day-today"]
    );
    // Yesterday is the 8th: nothing was seeded on it.
    assert!(titles(&app, &admin, "filter[at][within]=yesterday").await.is_empty());
    assert_eq!(
        titles(&app, &admin, "filter[at][within]=1d").await,
        titles(&app, &admin, "filter[at][within]=today").await
    );

    // The same period counts and exports the same rows.
    let count = app
        .get(format!("{API}/resources/within-events/count?filter[at][within]=7d"))
        .token(&admin)
        .await;
    assert_eq!(count.json()["total"], 2, "{}", count.text());
    let export = app
        .get(format!(
            "{API}/resources/within-events/export?format=jsonl&filter[at][within]=7d"
        ))
        .token(&admin)
        .await;
    export.assert_ok();
    let mut exported: Vec<String> = export
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("line")["title"]
                .as_str()
                .expect("title")
                .to_owned()
        })
        .collect();
    exported.sort();
    assert_eq!(exported, ["at-first", "at-today"]);
    let csv = app
        .get(format!(
            "{API}/resources/within-events/export?format=csv&filter[day][within]=7d"
        ))
        .token(&admin)
        .await;
    csv.assert_ok();
    let text = csv.text();
    assert!(text.contains("day-first") && text.contains("day-today"), "{text}");
    assert!(!text.contains("day-before") && !text.contains("day-tomorrow"), "{text}");

    // MCP takes the same token, as text.
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let listed = common::mcp_call(
        &app,
        &bot,
        "within-events_list",
        json!({ "filters": { "local_at": { "within": "7d" } } }),
    )
    .await;
    assert_eq!(listed["total"], 2, "{listed}");
}

/// Last month in Paris crosses the October clock change: October starts at 22:00 UTC (summer
/// time) and November at 23:00 UTC (winter time).
#[laravel::test]
async fn last_month_follows_the_clock_change() {
    let app = app_at("2026-11-05T11:00:00Z");
    seed(
        &app,
        vec![
            ("sept", Values::new().set("at", instant("2026-09-30T21:30:00Z"))),
            ("oct-first", Values::new().set("at", instant("2026-09-30T22:30:00Z"))),
            ("oct-last", Values::new().set("at", instant("2026-10-31T22:30:00Z"))),
            ("nov", Values::new().set("at", instant("2026-10-31T23:30:00Z"))),
        ],
    )
    .await;
    let admin = admin(&app).await;
    assert_eq!(
        titles(&app, &admin, "filter[at][within]=last_month").await,
        ["oct-first", "oct-last"]
    );
    assert_eq!(titles(&app, &admin, "filter[at][within]=mtd").await, ["nov"]);
}

#[laravel::test]
async fn within_refuses_bad_tokens_and_other_fields() {
    let app = app_at(NOW);
    let admin = admin(&app).await;
    let refused = |query: String| {
        let app = &app;
        let admin = admin.clone();
        async move {
            let response = app
                .get(format!("{API}/resources/within-events?{query}"))
                .token(&admin)
                .await;
            let body: Value = response.json();
            assert_eq!(response.status(), 422, "{query}: {body}");
            body
        }
    };
    for token in ["all", "0d", "731d", "07d", "7D", "", "%207d", "-1d", "last_week"] {
        let body = refused(format!("filter[at][within]={token}")).await;
        assert!(
            body["error"]["fields"]["filter.at"][0]
                .as_str()
                .is_some_and(|message| message.contains("`within` takes")),
            "{token}: {body}"
        );
    }
    // A number and a time of day compare with `gte` / `lt` too: `within` must not reach them as
    // bounds.
    for field in ["qty", "opens"] {
        let body = refused(format!("filter[{field}][within]=7d")).await;
        let message = body["error"]["fields"][format!("filter.{field}")][0]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(message.starts_with("`within` isn't available here"), "{field}: {body}");
        assert!(
            !message.contains("within,") && !message.ends_with("within."),
            "{field}: {body}"
        );
    }
    let via = refused("filter[group_name][within]=7d".to_owned()).await;
    assert_eq!(
        via["error"]["fields"]["filter.group_name"][0], "`within` isn't available here; use one of: eq, in.",
        "{via}"
    );

    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let number = common::mcp_call(
        &app,
        &bot,
        "within-events_list",
        json!({ "filters": { "at": { "within": 7 } } }),
    )
    .await;
    assert_eq!(number["error"]["code"], "validation_failed", "{number}");
    let on_qty = common::mcp_call(
        &app,
        &bot,
        "within-events_list",
        json!({ "filters": { "qty": { "within": "7d" } } }),
    )
    .await;
    assert_eq!(on_qty["error"]["code"], "validation_failed", "{on_qty}");
}

#[laravel::test]
async fn operators_and_schemas_publish_within_where_it_applies() {
    let app = app_at(NOW);
    let admin = admin(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let resource = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "within-events")
        .expect("within-events")
        .clone();
    let operators = |name: &str| {
        resource["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .map(|field| field["x-admin"]["filter_operators"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        operators("day"),
        json!(["eq", "gt", "gte", "lt", "lte", "within", "null"])
    );
    for name in ["local_at", "at"] {
        assert_eq!(
            operators(name),
            json!(["gt", "gte", "lt", "lte", "within", "null"]),
            "{name}"
        );
    }
    assert_eq!(operators("opens"), json!(["eq", "gt", "gte", "lt", "lte", "null"]));
    assert_eq!(operators("group_name"), json!(["eq", "in"]));
    assert!(
        schema["conventions"]["list"]["filter[{field}][{op}]={value}"]
            .as_str()
            .is_some_and(|text| text.contains("within")),
        "{}",
        schema["conventions"]
    );

    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "within-events_list")
        .expect("within-events_list");
    let filters = &list["inputSchema"]["properties"]["filters"]["properties"];
    for name in ["day", "local_at", "at"] {
        assert_eq!(
            filters[name]["properties"]["within"],
            json!({ "type": "string", "pattern": "^(today|yesterday|mtd|qtd|ytd|last_month|[1-9][0-9]{0,2}d)$" }),
            "{name}"
        );
    }
    for name in ["opens", "qty", "group_name"] {
        assert!(filters[name]["properties"].get("within").is_none(), "{name}");
    }
}

#[laravel::test]
async fn a_notification_link_takes_absolute_comparisons_only() {
    let app = app_at(NOW);
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let post = |filters: Value| {
        app.post(format!("{API}/notifications")).token(&bot).json(json!({
            "to_roles": ["admin"],
            "title": "Recent events",
            "link": { "resource": "within-events", "filters": filters },
        }))
    };
    let relative = post(json!({ "at": { "within": "7d" } })).await;
    let body: Value = relative.json();
    assert_eq!(relative.status(), 422, "{body}");
    assert!(
        body["error"]["fields"]["link.filters"][0]
            .as_str()
            .is_some_and(|message| message.contains("absolute comparisons")),
        "{body}"
    );
    post(json!({ "at": { "gte": "2026-12-03T00:00:00Z" } }))
        .await
        .assert_status(201);
}
