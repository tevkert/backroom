//! Explore on every surface: the REST reply, its CSV and its route timeout; `abilities.explore`
//! in the manifest (the same sets the gate admits); the MCP tool, in-process `Toolset` calls and
//! their panel links; and the public constructors, from outside the crate.

use std::collections::BTreeSet;
use std::time::Duration;

use crate::common;
use crate::m40_fixtures::{self as fx, API, aggregate};

use backroom::explore::AggregatesDef;
use backroom::prelude::*;
use backroom::tools::{ToolContent, ToolOutput, Toolset};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// An app-wide request limit of one second, below every Explore budget.
fn limited() -> Application {
    common::configure_with(fx::panel())
        .with_middleware(|middleware, _| {
            middleware.append(laravel::http::middleware::Timeout::after(Duration::from_secs(1)));
        })
        .create()
}

// --- REST ---------------------------------------------------------------------------------------

/// The reply is an item: its own id, no metric, the asked range and no range picker; a `period`
/// when ranged; never cached.
#[laravel::test(app = app)]
async fn the_reply_is_an_item_of_its_own(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let reply = aggregate(&app, &t.admin, "orders", "measure=sum:total&over=placed_at&range=7d").await;
    reply.assert_ok();
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    assert!(reply.header("etag").is_some());
    let item = reply.json()["data"].clone();
    assert_eq!(item["id"], "aggregate:orders");
    assert_eq!(item["kind"], "metric");
    assert_eq!(item["resource"], "orders");
    assert_eq!(item["metric"], Value::Null);
    assert_eq!(item["range"], "7d");
    assert_eq!(item["ranges"], json!([]));
    assert!(item["period"].is_object(), "{item}");
    assert_eq!(item["title"], "Sum of Total");

    let unranged = aggregate(&app, &t.admin, "orders", "measure=count").await.json()["data"].clone();
    assert!(unranged.get("period").is_none_or(Value::is_null), "{unranged}");

    // A list parameter Explore doesn't take.
    for query in [
        "measure=count&page=1",
        "measure=count&per_page=5",
        "measure=count&sort=title",
    ] {
        let refused = aggregate(&app, &t.admin, "orders", query).await;
        refused.assert_status(422);
        assert_eq!(fx::key_of(&refused.json()), "explore.unknown_parameter", "{query}");
    }
}

/// A chart's table exports as CSV; a value doesn't, and `format` is given once.
#[laravel::test(app = app)]
async fn a_charts_table_exports_as_csv(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let csv = aggregate(&app, &t.admin, "orders", "measure=count&by=status&format=csv").await;
    csv.assert_ok();
    assert!(
        csv.header("content-type")
            .is_some_and(|value| value.starts_with("text/csv")),
        "{:?}",
        csv.header("content-type")
    );
    let text = csv.text();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Group,Number of orders by Status");
    assert!(lines.contains(&"Paid,2"), "{text}");
    assert!(lines.contains(&"Empty,1"), "{text}");

    let trend = aggregate(
        &app,
        &t.admin,
        "orders",
        "measure=sum:qty&by=placed_at:day&range=7d&format=csv",
    )
    .await;
    trend.assert_ok();
    assert!(trend.text().starts_with("Date,"), "{}", trend.text());

    // A second `format` is refused, whichever comes first.
    for query in [
        "measure=count&by=status&format=csv&format=json",
        "measure=count&by=status&format=json&format=csv",
    ] {
        let twice = aggregate(&app, &t.admin, "orders", query).await;
        twice.assert_status(422);
        assert_eq!(fx::key_of(&twice.json()), "explore.given_twice", "{query}");
    }

    let value = aggregate(&app, &t.admin, "orders", "measure=count&format=csv").await;
    value.assert_status(400);
    assert_eq!(
        value.json()["error"]["message"],
        "This item can't be downloaded as CSV."
    );
}

/// The route keeps its own request limit, so an app-wide limit below the budget never cuts an
/// Explore request short with a `503`.
#[laravel::test(app = limited)]
async fn the_route_outlasts_an_app_wide_limit(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let pause = backroom::testing::explore_pause();
    let held = Box::pin(aggregate(&app, &t.admin, "orders", "measure=count").into_future());
    let later = Box::pin(async {
        pause.until_waiting(1).await;
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        pause.release(1);
    });
    let (reply, ()) = futures::join!(held, later);
    reply.assert_ok();
    // The app-wide limit still holds elsewhere.
    let listed = app.get(format!("{API}/resources/orders")).token(&t.admin).await;
    listed.assert_ok();
}

// --- Manifest -----------------------------------------------------------------------------------

async fn schema(app: &Application, token: &str) -> Value {
    let reply = app.get(format!("{API}/schema")).token(token).await;
    reply.assert_ok();
    reply.json()
}

fn resource<'a>(schema: &'a Value, slug: &str) -> Option<&'a Value> {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
}

fn explore_of(schema: &Value, slug: &str) -> Option<Value> {
    resource(schema, slug).and_then(|resource| resource["abilities"].get("explore").cloned())
}

/// `abilities.explore` appears exactly when the caller may explore the resource.
#[laravel::test(app = app)]
async fn abilities_explore_appears_for_whoever_may_explore(app: Application) {
    let t = fx::tokens(&app).await;
    let roleless = common::token(&app, "user:nobody", ActorKind::Human, &[]).await;
    let bot = common::token(&app, "agent:feed", ActorKind::Agent, &["bot"]).await;
    let admin = schema(&app, &t.admin).await;
    for slug in ["orders", "people-orders", "narrow-orders", "journal", "probes"] {
        assert!(explore_of(&admin, slug).is_some(), "{slug}");
    }
    for slug in ["off-orders", "ledger", "customers"] {
        assert!(explore_of(&admin, slug).is_none(), "{slug}");
    }
    // The actions' abilities keep their keys beside it.
    let orders = resource(&admin, "orders").expect("orders");
    assert_eq!(orders["abilities"]["get"], true, "{}", orders["abilities"]);

    let journal = explore_of(&admin, "journal").expect("journal");
    assert!(
        !journal["ranges"].as_array().expect("ranges").contains(&json!("all")),
        "{journal}"
    );
    let all = explore_of(&admin, "orders").expect("orders");
    assert!(
        all["ranges"].as_array().expect("ranges").contains(&json!("all")),
        "{all}"
    );
    assert_eq!(all["units"], json!(["hour", "day", "week", "month"]));
    assert_eq!(all["measures"][0], "count");
    let dimension = |name: &str| {
        all["dimensions"]
            .as_array()
            .expect("dimensions")
            .iter()
            .find(|d| d["field"] == name)
            .cloned()
    };
    assert_eq!(
        dimension("placed_at"),
        Some(json!({ "field": "placed_at", "kind": "date", "hourly": true }))
    );
    assert_eq!(
        dimension("status"),
        Some(json!({ "field": "status", "kind": "enum", "split": true }))
    );
    assert_eq!(
        dimension("rush"),
        Some(json!({ "field": "rush", "kind": "bool", "split": true }))
    );
    assert_eq!(
        dimension("country"),
        Some(json!({ "field": "country", "kind": "text", "split": true }))
    );
    assert_eq!(dimension("size"), Some(json!({ "field": "size", "kind": "enum" })));
    assert_eq!(dimension("grade"), None);
    assert_eq!(dimension("placed_on"), None, "not filterable");

    let narrow = explore_of(&admin, "narrow-orders").expect("narrow");
    assert_eq!(
        narrow["measures"],
        json!([
            "count",
            "sum:total",
            "avg:total",
            "min:total",
            "max:total",
            "count_distinct:total"
        ])
    );

    let staff = schema(&app, &t.staff).await;
    assert!(explore_of(&staff, "orders").is_some());
    assert!(explore_of(&staff, "narrow-orders").is_none(), "a role it lacks");
    assert!(explore_of(&staff, "probes").is_none(), "a resource it can't list");
    let nobody = schema(&app, &roleless).await;
    assert!(explore_of(&nobody, "orders").is_none());
    let agent = schema(&app, &t.agent).await;
    assert!(explore_of(&agent, "orders").is_some(), "open to agents");
    let bot = schema(&app, &bot).await;
    assert!(explore_of(&bot, "people-orders").is_none(), "declared `.human_only()`");
}

/// `/schema` asks the policy for `List` no more for Explore: the ability reuses the check the
/// manifest made before describing the resource. The pinned count is the manifest's own checks
/// (each resource, then its relations and widgets); asking again for each of the five resources
/// the admin explores would make it 29.
#[laravel::test(app = app)]
async fn the_schema_asks_for_each_listing_once(app: Application) {
    let t = fx::tokens(&app).await;
    let (reply, steps) =
        backroom::testing::write_steps(app.get(format!("{API}/schema")).token(&t.admin).into_future()).await;
    reply.assert_ok();
    let lists = steps
        .iter()
        .filter(|step| **step == backroom::testing::WriteStep::Authorize(Op::List))
        .count();
    assert_eq!(lists, 24);
}

/// Without declared measures the record key is only counted: its sum, average and bounds are
/// neither offered nor admitted.
#[laravel::test(app = app)]
async fn the_record_key_is_only_counted_by_default(app: Application) {
    let t = fx::tokens(&app).await;
    let orders = explore_of(&schema(&app, &t.admin).await, "orders").expect("orders");
    let measures = &orders["measures"];
    assert!(
        measures
            .as_array()
            .expect("measures")
            .contains(&json!("count_distinct:id")),
        "{measures}"
    );
    for op in ["sum", "avg", "min", "max"] {
        let measure = format!("{op}:id");
        assert!(
            !measures.as_array().expect("measures").contains(&json!(measure)),
            "{measures}"
        );
        let refused = aggregate(&app, &t.admin, "orders", &format!("measure={measure}")).await;
        refused.assert_status(403);
        assert_eq!(refused.json()["error"]["key"], "explore.field_refused");
    }
    aggregate(&app, &t.admin, "orders", "measure=count_distinct:id")
        .await
        .assert_ok();
}

/// The probes with `id` among their declared measures.
fn keyed() -> Application {
    common::configure_with(
        common::panel()
            .discover(fx::MODULE)
            .resource(fx::probes(AggregatesDef::new().measures(["id", "amount"]))),
    )
    .create()
}

/// A declared measure list keeps the record key.
#[laravel::test(app = keyed)]
async fn a_declared_record_key_is_measured(app: Application) {
    let t = fx::tokens(&app).await;
    let probes = explore_of(&schema(&app, &t.admin).await, "probes").expect("probes");
    assert!(
        probes["measures"]
            .as_array()
            .expect("measures")
            .contains(&json!("sum:id")),
        "{probes}"
    );
    aggregate(&app, &t.admin, "probes", "measure=sum:id").await.assert_ok();
}

/// The same orders with nothing said about Explore.
mod solo {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m40_orders")]
    #[derive(Admin)]
    pub struct SoloOrder {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for SoloOrder {
        fn options(o: &mut Options<Self>) {
            o.slug("solo-orders");
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

/// Orders as the one record a settings page edits.
fn settings() -> Application {
    let panel = fx::panel()
        .discover(concat!(module_path!(), "::solo"))
        .page(Page::settings::<solo::SoloOrder>(1));
    common::configure_with(panel).create()
}

/// A resource a settings page edits holds one record, so Explore leaves it out unless it declares
/// `aggregates(..)`: no ability, no tool, and a direct call is refused.
#[laravel::test(app = settings)]
async fn a_settings_resource_isnt_explored_by_default(app: Application) {
    let t = fx::tokens(&app).await;
    let admin_agent = common::agent_of(&app, &t.admin).await;
    let admin = schema(&app, &t.admin).await;
    assert!(explore_of(&admin, "solo-orders").is_none());
    assert!(explore_of(&admin, "orders").is_some());
    let tools = common::mcp_tools(&app, &admin_agent).await;
    assert!(tool(&tools, "solo-orders_aggregate").is_none());
    let refused = aggregate(&app, &t.admin, "solo-orders", "measure=count").await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["key"], "explore.disabled");
}

/// Every field the ability lists in a slot is admitted there, and every other field (and an
/// unknown one) is refused there, for each caller.
#[laravel::test(app = app)]
async fn the_ability_is_exactly_what_the_gate_admits(app: Application) {
    let t = fx::tokens(&app).await;
    let mut checked = 0;
    for (who, token, slug) in [
        ("admin", &t.admin, "orders"),
        ("staff", &t.staff, "orders"),
        ("clerk", &t.clerk, "orders"),
        ("agent", &t.agent, "orders"),
        ("admin", &t.admin, "narrow-orders"),
        ("admin", &t.admin, "probes"),
        ("admin", &t.admin, "journal"),
    ] {
        let schema = schema(&app, token).await;
        let section = resource(&schema, slug).expect("listed");
        let ability = section["abilities"]["explore"].clone();
        let measures: BTreeSet<String> = ability["measures"]
            .as_array()
            .expect("measures")
            .iter()
            .map(|m| m.as_str().expect("a measure").to_owned())
            .collect();
        let dimensions = ability["dimensions"].as_array().expect("dimensions").clone();
        let dates: BTreeSet<String> = dimensions
            .iter()
            .filter(|d| d["kind"] == "date")
            .map(|d| d["field"].as_str().expect("a field").to_owned())
            .collect();
        let others: BTreeSet<String> = dimensions
            .iter()
            .filter(|d| d["kind"] != "date")
            .map(|d| d["field"].as_str().expect("a field").to_owned())
            .collect();
        let mut names: Vec<String> = section["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .filter_map(|f| f["x-admin"]["name"].as_str().map(str::to_owned))
            .collect();
        names.extend(["nope".to_owned(), "secret".to_owned(), "internal".to_owned()]);
        let refused = |reply: &laravel::testing::TestResponse| {
            reply.status().as_u16() == 403 && reply.json()["error"]["key"] == "explore.field_refused"
        };
        let range = "&range=7d";
        for name in &names {
            for op in ["sum", "avg", "min", "max", "count_distinct"] {
                let measure = format!("{op}:{name}");
                let reply = aggregate(&app, token, slug, &format!("measure={measure}&over=placed_at{range}")).await;
                let reply = if refused(&reply) || !dates.contains("placed_at") {
                    aggregate(&app, token, slug, &format!("measure={measure}&range=all")).await
                } else {
                    reply
                };
                assert_eq!(
                    !refused(&reply),
                    measures.contains(&measure),
                    "{who} {slug} {measure}: {}",
                    reply.json()
                );
                checked += 1;
            }
            let by = if dates.contains(name.as_str()) {
                format!("{name}:day")
            } else {
                name.clone()
            };
            let over = dates.iter().next().map(|d| format!("&over={d}")).unwrap_or_default();
            let query = if dates.contains(name.as_str()) {
                format!("measure=count&by={by}{range}")
            } else {
                format!("measure=count&by={by}{over}{range}")
            };
            let reply = aggregate(&app, token, slug, &query).await;
            let listed = others.contains(name.as_str()) || dates.contains(name.as_str());
            assert_eq!(!refused(&reply), listed, "{who} {slug} by={name}: {}", reply.json());
            let reply = aggregate(&app, token, slug, &format!("measure=count&over={name}{range}")).await;
            assert_eq!(
                !refused(&reply),
                dates.contains(name.as_str()),
                "{who} {slug} over={name}: {}",
                reply.json()
            );
            checked += 2;
        }
    }
    assert!(checked > 300, "{checked}");
}

// --- MCP and the Toolset ------------------------------------------------------------------------

fn tool<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name)
}

/// An agent sees the tool unless the resource declares `.human_only()`; a person wherever they may
/// explore. Its enums are the caller's ability, and its description points at `metrics`.
#[laravel::test(app = app)]
async fn the_tool_is_listed_for_whoever_may_explore(app: Application) {
    let t = fx::tokens(&app).await;
    let staff_agent = common::agent_of(&app, &t.staff).await;
    let bot = common::token(&app, "agent:feed", ActorKind::Agent, &["bot"]).await;
    let agent = common::mcp_tools(&app, &t.agent).await;
    let orders = tool(&agent, "orders_aggregate").expect("listed for an agent");
    let description = orders["description"].as_str().expect("a description");
    assert!(description.contains("`metrics`"), "{description}");
    assert!(description.contains("orders_list"), "{description}");
    let schema = &orders["inputSchema"];
    assert_eq!(schema["required"], json!(["measure"]));
    assert_eq!(schema["additionalProperties"], false);
    let ability = explore_of(&schema_of(&app, &t.agent).await, "orders").expect("ability");
    assert_eq!(schema["properties"]["measure"]["enum"], ability["measures"]);
    let by: Vec<String> = schema["properties"]["by"]["items"]["enum"]
        .as_array()
        .expect("by")
        .iter()
        .map(|v| v.as_str().expect("a value").to_owned())
        .collect();
    assert!(
        by.contains(&"status".to_owned()) && by.contains(&"placed_at:week".to_owned()),
        "{by:?}"
    );
    assert!(!by.contains(&"internal".to_owned()), "{by:?}");

    let bots = common::mcp_tools(&app, &bot).await;
    assert!(
        tool(&bots, "people-orders_aggregate").is_none(),
        "declared `.human_only()`"
    );
    let person = schema_of(&app, &t.staff).await;
    assert!(explore_of(&person, "people-orders").is_some(), "a person");
    let agents = common::mcp_tools(&app, &staff_agent).await;
    assert!(
        tool(&agents, "people-orders_aggregate").is_none(),
        "nor for the person's agent"
    );
    assert!(tool(&agents, "off-orders_aggregate").is_none());

    // Called by name while unlisted: Explore is off for this caller, and the tool is answered as a
    // nonexistent one.
    let refused = common::mcp_call(&app, &bot, "people-orders_aggregate", json!({ "measure": "count" })).await;
    assert_eq!(refused["error"]["code"], "not_found", "{refused}");
}

async fn schema_of(app: &Application, token: &str) -> Value {
    schema(app, token).await
}

/// A call answers the item as structured content with a short text table, and refuses an
/// argument it doesn't take.
#[laravel::test(app = app)]
async fn a_tool_call_answers_the_item_and_a_short_table(app: Application) {
    fx::seed_rows(&app, (0..40).map(|i| fx::order("many", i % 35)).collect()).await;
    let t = fx::tokens(&app).await;
    let response = app
        .post("/api/admin/mcp")
        .token(&t.agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "orders_aggregate",
            "arguments": { "measure": "count", "by": ["placed_at:day"], "range": "90d" }
        }}))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    assert_eq!(result["isError"], false, "{result}");
    let item = &result["structuredContent"]["items"][0];
    assert_eq!(item["id"], "aggregate:orders", "{result}");
    let text = result["content"][0]["text"].as_str().expect("text");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() <= 27, "{text}");
    assert!(text.contains("more rows in the structured result"), "{text}");

    let unknown = common::mcp_call(
        &app,
        &t.agent,
        "orders_aggregate",
        json!({ "measure": "count", "page": 1 }),
    )
    .await;
    assert!(unknown.to_string().contains("page"), "{unknown}");
}

/// A list's `within` filter on a date narrows the aggregate as it narrows the list, on REST and
/// on MCP: alone, beside a range on the same date (the two intersect), and as a period with no
/// range of its own (yesterday) inside a range that holds it.
#[laravel::test(app = app)]
async fn a_within_filter_narrows_the_aggregate_as_it_does_the_list(app: Application) {
    let days = [
        ("today", 0),
        ("yesterday", 1),
        ("this week", 3),
        ("this month", 20),
        ("older", 60),
    ];
    fx::seed_rows(
        &app,
        days.iter()
            .map(|&(title, days_ago)| fx::order(title, days_ago))
            .collect(),
    )
    .await;
    let t = fx::tokens(&app).await;
    let value = |reply: &laravel::testing::TestResponse| {
        let body: Value = reply.json();
        assert_eq!(reply.status().as_u16(), 200, "{body}");
        body["data"]["data"]["value"].clone()
    };

    let all = aggregate(&app, &t.admin, "orders", "measure=count").await;
    assert_eq!(value(&all), 5);
    let week = aggregate(&app, &t.admin, "orders", "measure=count&filter[placed_at][within]=7d").await;
    assert_eq!(value(&week), 3, "today, yesterday and three days ago");
    let listed = app
        .get(format!("{API}/resources/orders?filter[placed_at][within]=7d"))
        .token(&t.admin)
        .await;
    assert_eq!(listed.json()["total"], 3, "the list counts the same records");
    let yesterday = aggregate(
        &app,
        &t.admin,
        "orders",
        "measure=count&over=placed_at&range=2d&filter[placed_at][within]=yesterday",
    )
    .await;
    assert_eq!(value(&yesterday), 1, "yesterday, inside the two days that hold it");

    // Beside a longer range on the same date the trend keeps only the filter's days.
    let trend = aggregate(
        &app,
        &t.admin,
        "orders",
        "measure=count&by=placed_at:day&range=30d&filter[placed_at][within]=7d",
    )
    .await;
    let body: Value = trend.json();
    assert_eq!(trend.status().as_u16(), 200, "{body}");
    assert_eq!(body["data"]["data"]["total"], 3, "{body}");
    let unfiltered = aggregate(&app, &t.admin, "orders", "measure=count&by=placed_at:day&range=30d").await;
    assert_eq!(unfiltered.json()["data"]["data"]["total"], 4);

    // A period the filter doesn't know is the filter's error, as on the list.
    let refused = aggregate(
        &app,
        &t.admin,
        "orders",
        "measure=count&filter[placed_at][within]=fortnight",
    )
    .await;
    refused.assert_status(422);
    assert_eq!(fx::key_of(&refused.json()), "filter.within_value");

    // The MCP tool takes the same filter as `orders_list` does.
    let called = common::mcp_call(
        &app,
        &t.agent,
        "orders_aggregate",
        json!({ "measure": "count", "filters": { "placed_at": { "within": "7d" } } }),
    )
    .await;
    assert_eq!(called["items"][0]["data"]["value"], 3, "{called}");
    let yesterday = common::mcp_call(
        &app,
        &t.agent,
        "orders_aggregate",
        json!({ "measure": "count", "filters": { "placed_at": { "within": "yesterday" } } }),
    )
    .await;
    assert_eq!(yesterday["items"][0]["data"]["value"], 1, "{yesterday}");
}

fn link_of(output: &ToolOutput) -> (Option<String>, Vec<String>) {
    let lines = output
        .content
        .iter()
        .filter_map(|content| match content {
            ToolContent::Text(text) => Some(text.clone()),
            _ => None,
        })
        .filter(|text| text.starts_with("Open in panel"))
        .collect();
    (output.value["panel_url"].as_str().map(str::to_owned), lines)
}

/// In process, a person's call links to the Explore tab with the same request; a view-as call
/// doesn't link.
#[laravel::test(app = app)]
async fn an_in_process_call_links_to_the_explore_tab(app: Application) {
    fx::seed(&app).await;
    let (plain, viewing) = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let person = rt.context(Actor::human("user:staff").roles(["staff"]), Surface::Web, "t");
            let viewing = backroom::testing::impersonated(person.clone(), Actor::human("user:admin").roles(["admin"]));
            let args = || {
                json!({ "measure": "sum:total", "by": ["status"], "view": "rushed" })
                    .as_object()
                    .cloned()
                    .unwrap()
            };
            let plain = Toolset::new(&rt, &person).call("orders_aggregate", args()).await?;
            let viewing = Toolset::new(&rt, &viewing).call("orders_aggregate", args()).await?;
            backroom::BackroomResult::Ok((plain, viewing))
        })
        .await
        .unwrap();
    assert!(!plain.is_error, "{plain:?}");
    let url = "http://localhost/admin/resources/orders?view=rushed&explore=1&measure=sum%3Atotal&by=status";
    assert_eq!(
        link_of(&plain),
        (Some(url.to_owned()), vec![format!("Open in panel: {url}")])
    );
    assert!(!viewing.is_error, "{viewing:?}");
    assert_eq!(link_of(&viewing), (None, Vec::new()));
}

// --- Public constructors ------------------------------------------------------------------------

fn declared() -> Application {
    let def = AggregatesDef::new()
        .dimensions(["label", "seen_at"])
        .measures(["amount"])
        .roles(["admin"])
        .per_hour(5)
        .timeout(Duration::from_secs(2));
    common::configure_with(
        common::panel()
            .discover(fx::MODULE)
            .resource(fx::probes(def))
            .explore(|e| e.per_hour(10, 2).concurrent(2)),
    )
    .create()
}

/// The public builders, used from outside the crate: a hand-written resource declares Explore
/// with them, boots and answers; its limit holds.
#[laravel::test(app = declared)]
async fn a_hand_written_resource_declares_explore(app: Application) {
    let _off = AggregatesDef::off();
    let _default = AggregatesDef::default();
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    app.scope(async || {
        common::insert_rows(
            "m40_probes",
            vec![
                laravel::db::Values::new()
                    .set("label", "a".to_owned())
                    .set("amount", 3_i64)
                    .set("seen_at", laravel::time::Timestamp::now()),
            ],
        )
        .await
    })
    .await
    .expect("a probe");
    let reply = aggregate(&app, &admin, "probes", "measure=sum:amount&by=label").await;
    reply.assert_ok();
    assert_eq!(reply.json()["data"]["data"]["series"][0]["values"], json!([3]));
    let refused = aggregate(&app, &admin, "probes", "measure=count&by=id").await;
    refused.assert_status(403);
    let schema = schema(&app, &admin).await;
    let ability = explore_of(&schema, "probes").expect("ability");
    assert_eq!(
        ability["measures"],
        json!([
            "count",
            "sum:amount",
            "avg:amount",
            "min:amount",
            "max:amount",
            "count_distinct:amount"
        ])
    );
    for _ in 0..4 {
        aggregate(&app, &admin, "probes", "measure=count").await.assert_ok();
    }
    aggregate(&app, &admin, "probes", "measure=count")
        .await
        .assert_status(429);
}
