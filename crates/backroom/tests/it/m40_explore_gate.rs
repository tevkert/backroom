//! Explore's gate: what a caller may aggregate, in which order the checks run, and that every
//! answer is a fold of the list the caller could read.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::common;
use crate::m40_fixtures::{self as fx, API, aggregate, untraced};

use backroom::prelude::ActorKind;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// Room for the derivability sweep's thousands of calls.
fn roomy() -> Application {
    common::configure_with(fx::panel().explore(|e| e.per_hour(1_000_000, 1_000_000))).create()
}

// --- Derivability -------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Count,
    Sum,
    Avg,
    Distinct,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug)]
enum By {
    None,
    Field(&'static str),
    Day,
    DaySplit(&'static str),
}

const MEASURES: [(&str, Op, Option<&str>); 7] = [
    ("count", Op::Count, None),
    ("sum:total", Op::Sum, Some("total")),
    ("avg:total", Op::Avg, Some("total")),
    ("count_distinct:email", Op::Distinct, Some("email")),
    ("sum:qty", Op::Sum, Some("qty")),
    ("min:qty", Op::Min, Some("qty")),
    ("max:qty", Op::Max, Some("qty")),
];

const SHAPES: [By; 6] = [
    By::None,
    By::Field("status"),
    By::Field("rush"),
    By::Field("country"),
    By::Day,
    By::DaySplit("status"),
];

const NARROWERS: [&str; 3] = ["filter[country]=NL", "view=rushed", "q=alpha"];
const TRASHED: [&str; 3] = ["", "trashed=with", "trashed=only"];

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => Some(s.parse().expect("a decimal string")),
        Value::Null => None,
        other => panic!("not a number: {other}"),
    }
}

fn day_number(at: &str) -> i64 {
    at.parse::<Timestamp>()
        .expect("a timestamp")
        .as_second()
        .div_euclid(86_400)
}

/// How the reply labels a grouping value.
fn label(field: &str, value: &Value) -> String {
    match value {
        Value::Null => "Empty".to_owned(),
        Value::Bool(true) => "Yes".to_owned(),
        Value::Bool(false) => "No".to_owned(),
        Value::String(s) if field == "status" => {
            let mut chars = s.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
        Value::String(s) => s.clone(),
        other => panic!("not a grouping value: {other}"),
    }
}

/// The measure over `rows`, as a fold of what the list showed.
fn fold(op: Op, field: Option<&str>, rows: &[&Value]) -> Option<f64> {
    let values = || {
        rows.iter()
            .map(|row| number(&row[field.expect("a field")]).expect("a value"))
    };
    match op {
        Op::Count => Some(rows.len() as f64),
        Op::Sum => Some(values().sum()),
        Op::Avg => (!rows.is_empty()).then(|| values().sum::<f64>() / rows.len() as f64),
        Op::Min => values().reduce(f64::min),
        Op::Max => values().reduce(f64::max),
        Op::Distinct => {
            let field = field.expect("a field");
            let distinct: BTreeSet<String> = rows
                .iter()
                .filter(|row| !row[field].is_null())
                .map(|row| row[field].to_string())
                .collect();
            Some(distinct.len() as f64)
        }
    }
}

/// What an empty group shows: nothing to average, nothing to count.
fn empty(op: Op) -> Option<f64> {
    match op {
        Op::Count | Op::Distinct | Op::Sum => Some(0.0),
        Op::Avg | Op::Min | Op::Max => None,
    }
}

fn same(got: Option<f64>, want: Option<f64>, context: &str) {
    match (got, want) {
        (None, None) => {}
        (Some(got), Some(want)) => assert!((got - want).abs() < 1e-6, "{context}: got {got}, want {want}"),
        _ => panic!("{context}: got {got:?}, want {want:?}"),
    }
}

async fn list_rows(app: &Application, token: &str, list: &str) -> (u16, Value) {
    let reply = app
        .get(format!("{API}/resources/orders?per_page=100&{list}"))
        .token(token)
        .await;
    (reply.status().as_u16(), reply.json())
}

/// Checks one aggregate reply against the fold of `rows`.
fn check(data: &Value, op: Op, field: Option<&str>, by: By, rows: &[&Value], context: &str) {
    match by {
        By::None => {
            assert_eq!(data["kind"], "value", "{context}: {data}");
            same(number(&data["value"]), fold(op, field, rows), context);
        }
        By::Field(dimension) => {
            assert_eq!(data["kind"], "chart", "{context}: {data}");
            let mut groups: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
            for row in rows {
                groups.entry(label(dimension, &row[dimension])).or_default().push(row);
            }
            let categories: Vec<String> = data["categories"]
                .as_array()
                .expect("categories")
                .iter()
                .map(|c| c.as_str().expect("a label").to_owned())
                .collect();
            let values = data["series"][0]["values"].as_array().expect("values");
            for (category, value) in categories.iter().zip(values) {
                let want = groups.get(category).map_or(empty(op), |rows| fold(op, field, rows));
                same(number(value), want, &format!("{context} [{category}]"));
            }
            for group in groups.keys() {
                assert!(categories.contains(group), "{context}: {group} missing from {data}");
            }
            let total = number(&data["total"]);
            match op {
                Op::Avg => assert_eq!(total, None, "{context}"),
                _ => same(total, fold(op, field, rows), &format!("{context} total")),
            }
        }
        By::Day | By::DaySplit(_) => {
            assert_eq!(data["kind"], "chart", "{context}: {data}");
            let days: Vec<&str> = data["categories"]
                .as_array()
                .expect("categories")
                .iter()
                .map(|c| c.as_str().expect("a day"))
                .collect();
            let mut cells: BTreeMap<(String, String), Vec<&Value>> = BTreeMap::new();
            for row in rows {
                let day = row["placed_at"].as_str().expect("placed_at")[..10].to_owned();
                let series = match by {
                    By::DaySplit(split) => label(split, &row[split]),
                    _ => String::new(),
                };
                assert!(days.contains(&day.as_str()), "{context}: {day} outside {days:?}");
                cells.entry((series, day)).or_default().push(row);
            }
            let series = data["series"].as_array().expect("series");
            let mut seen = BTreeSet::new();
            for line in series {
                let name = match by {
                    By::DaySplit(_) => line["label"].as_str().expect("a label").to_owned(),
                    _ => String::new(),
                };
                for (day, value) in days.iter().zip(line["values"].as_array().expect("values")) {
                    let key = (name.clone(), (*day).to_owned());
                    let want = cells.get(&key).map_or(empty(op), |rows| fold(op, field, rows));
                    same(number(value), want, &format!("{context} [{name} {day}]"));
                    seen.insert(key);
                }
            }
            for key in cells.keys() {
                assert!(seen.contains(key), "{context}: {key:?} missing from {data}");
            }
        }
    }
}

/// Every value Explore returns is a fold of the rows the same caller's list returns with the same
/// filter, view, search and trash mode, for every measure, shape and range, and for an admin,
/// a staff member, an owner, a row-scoped person and an agent.
#[laravel::test(app = roomy)]
async fn every_aggregate_is_a_fold_of_the_callers_list(app: Application) {
    fx::seed(&app).await;
    let t = fx::tokens(&app).await;
    let today = Timestamp::now().as_second().div_euclid(86_400);
    let actors = [
        ("admin", &t.admin),
        ("staff", &t.staff),
        ("clerk", &t.clerk),
        ("rusher", &t.rusher),
        ("agent", &t.agent),
    ];
    let mut lists: HashMap<(String, String), (u16, Value)> = HashMap::new();
    let mut checked = 0;
    for (who, token) in actors {
        let mut case = 0;
        for (measure, op, field) in MEASURES {
            for by in SHAPES {
                let grouped = !matches!(by, By::None);
                if grouped && matches!(op, Op::Min | Op::Max) {
                    continue;
                }
                let ranges: &[Option<i64>] = match by {
                    By::Day | By::DaySplit(_) => &[Some(7), Some(30)],
                    _ => &[None, Some(7), Some(30)],
                };
                for &range in ranges {
                    case += 1;
                    for narrower in ["", NARROWERS[case % NARROWERS.len()]] {
                        for trashed in TRASHED {
                            let list: String = [narrower, trashed]
                                .into_iter()
                                .filter(|p| !p.is_empty())
                                .collect::<Vec<_>>()
                                .join("&");
                            let mut query = format!("measure={measure}");
                            match by {
                                By::None => {}
                                By::Field(f) => query.push_str(&format!("&by={f}")),
                                By::Day => query.push_str("&by=placed_at:day"),
                                By::DaySplit(f) => query.push_str(&format!("&by=placed_at:day,{f}")),
                            }
                            if let Some(days) = range {
                                if matches!(by, By::None | By::Field(_)) {
                                    query.push_str("&over=placed_at");
                                }
                                query.push_str(&format!("&range={days}d"));
                            }
                            if !list.is_empty() {
                                query.push('&');
                                query.push_str(&list);
                            }
                            let context = format!("{who}: {query}");
                            let key = (who.to_owned(), list.clone());
                            if !lists.contains_key(&key) {
                                let fetched = list_rows(&app, token, &list).await;
                                lists.insert(key.clone(), fetched);
                            }
                            let (list_status, listed) = &lists[&key];
                            let reply = aggregate(&app, token, "orders", &query).await;
                            let body: Value = reply.json();
                            if *list_status != 200 {
                                assert_eq!(reply.status().as_u16(), *list_status, "{context}: {body}");
                                assert_eq!(untraced(&body), untraced(listed), "{context}");
                                continue;
                            }
                            assert_eq!(reply.status().as_u16(), 200, "{context}: {body}");
                            let rows: Vec<&Value> = listed["data"]
                                .as_array()
                                .expect("rows")
                                .iter()
                                .filter(|row| {
                                    range.is_none_or(|days| {
                                        today - day_number(row["placed_at"].as_str().expect("placed_at")) < days
                                    })
                                })
                                .collect();
                            check(&body["data"]["data"], op, field, by, &rows, &context);
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 1_000, "only {checked} aggregates checked");
}

// --- The uniform refusal ------------------------------------------------------------------------

/// The refusal for `field`, with the field's name taken out.
fn refusal(body: &Value, field: &str) -> String {
    untraced(body)
        .replace(&format!("`{field}`"), "`?`")
        .replace(&format!("{{\"name\":\"{field}\"}}"), "{\"name\":\"?\"}")
}

/// One refusal for every reason a field can't be used, in every slot that can name it: the same
/// bytes as for a field that doesn't exist.
#[laravel::test(app = app)]
async fn every_field_refusal_is_the_same_in_every_slot(app: Application) {
    let t = fx::tokens(&app).await;
    let reference = aggregate(&app, &t.admin, "orders", "measure=count_distinct:nope").await;
    reference.assert_status(403);
    let reference = refusal(&reference.json(), "nope");
    assert!(reference.contains("explore.field_refused"), "{reference}");
    assert!(
        reference.contains("You can't aggregate or group by `?`."),
        "{reference}"
    );

    let measure = |op: &str, f: &str| format!("measure={op}:{f}");
    let by = |f: &str| format!("measure=count&by={f}");
    let over = |f: &str| format!("measure=count&over={f}&range=7d");
    let cases: Vec<(&str, &str, &str, String, &str)> = vec![
        // Unknown.
        ("unknown", &t.admin, "orders", measure("count_distinct", "nope"), "nope"),
        ("unknown", &t.admin, "orders", measure("sum", "nope"), "nope"),
        ("unknown", &t.admin, "orders", by("nope"), "nope"),
        ("unknown", &t.admin, "orders", over("nope"), "nope"),
        // Unreadable to this person.
        ("read_roles", &t.staff, "orders", measure("sum", "secret"), "secret"),
        (
            "read_roles",
            &t.staff,
            "orders",
            measure("count_distinct", "note"),
            "note",
        ),
        ("read_roles", &t.staff, "orders", by("note"), "note"),
        // Unreadable to this agent.
        ("human_only", &t.agent, "orders", measure("sum", "internal"), "internal"),
        (
            "human_only",
            &t.agent,
            "orders",
            measure("count_distinct", "internal"),
            "internal",
        ),
        // Outside the declared allow-lists.
        ("allow-list", &t.admin, "narrow-orders", measure("sum", "qty"), "qty"),
        ("allow-list", &t.admin, "narrow-orders", by("rush"), "rush"),
        // Not filterable.
        ("filterable", &t.admin, "orders", by("title"), "title"),
        ("filterable", &t.admin, "orders", by("email"), "email"),
        ("filterable", &t.admin, "orders", over("placed_on"), "placed_on"),
        (
            "filterable",
            &t.admin,
            "orders",
            "measure=count&by=placed_on:day&range=7d".to_owned(),
            "placed_on",
        ),
        // Computed.
        ("computed", &t.admin, "orders", measure("sum", "double"), "double"),
        ("computed", &t.admin, "orders", by("double"), "double"),
        // Relation-derived.
        (
            "via",
            &t.admin,
            "orders",
            measure("count_distinct", "customer_name"),
            "customer_name",
        ),
        ("via", &t.admin, "orders", by("customer_name"), "customer_name"),
        // JSON.
        (
            "json",
            &t.admin,
            "orders",
            measure("count_distinct", "payload"),
            "payload",
        ),
        ("json", &t.admin, "orders", by("payload"), "payload"),
        ("json", &t.admin, "probes", measure("count_distinct", "blob"), "blob"),
        // Password.
        (
            "password",
            &t.admin,
            "probes",
            measure("count_distinct", "secret"),
            "secret",
        ),
        ("password", &t.admin, "probes", by("secret"), "secret"),
        // Redacted in the audit log.
        ("redact", &t.admin, "orders", measure("count_distinct", "code"), "code"),
        ("redact", &t.admin, "orders", by("code"), "code"),
        // Kinds a dimension never takes.
        ("relation", &t.admin, "orders", by("customer_id"), "customer_id"),
        ("relation", &t.admin, "probes", by("customer_id"), "customer_id"),
        ("uuid", &t.admin, "probes", by("token"), "token"),
        ("time", &t.admin, "probes", by("opened"), "opened"),
        ("number", &t.admin, "orders", by("qty"), "qty"),
        ("25 values", &t.admin, "orders", by("grade"), "grade"),
        ("not a date", &t.admin, "orders", over("qty"), "qty"),
        ("not a date", &t.admin, "orders", over("status"), "status"),
        (
            "not a date",
            &t.admin,
            "orders",
            "measure=count&by=status:day&range=7d".to_owned(),
            "status",
        ),
        // A measure the kind can't take.
        ("kind", &t.admin, "orders", measure("sum", "title"), "title"),
        ("kind", &t.admin, "orders", measure("avg", "placed_at"), "placed_at"),
    ];
    for (reason, token, slug, query, field) in cases {
        let reply = aggregate(&app, token, slug, &query).await;
        let body: Value = reply.json();
        assert_eq!(reply.status().as_u16(), 403, "{reason}: {slug}?{query}: {body}");
        assert_eq!(refusal(&body, field), reference, "{reason}: {slug}?{query}");
    }
}

/// The same field in every slot gives the same bytes, without any rewriting.
#[laravel::test(app = app)]
async fn one_field_refused_in_three_slots_is_byte_identical(app: Application) {
    let t = fx::tokens(&app).await;
    let mut bodies = BTreeSet::new();
    for query in [
        "measure=count_distinct:secret",
        "measure=sum:secret",
        "measure=count&by=secret",
        "measure=count&over=secret&range=7d",
    ] {
        let reply = aggregate(&app, &t.staff, "orders", query).await;
        reply.assert_status(403);
        bodies.insert(untraced(&reply.json()));
    }
    assert_eq!(bodies.len(), 1, "{bodies:?}");
}

// --- Steps 1 and 2 ------------------------------------------------------------------------------

/// A resource the caller can't list answers like one that doesn't exist.
#[laravel::test(app = app)]
async fn an_unlistable_resource_is_not_found(app: Application) {
    let t = fx::tokens(&app).await;
    let hidden = aggregate(&app, &t.staff, "probes", "measure=count").await;
    hidden.assert_status(404);
    let missing = aggregate(&app, &t.staff, "probez", "measure=count").await;
    missing.assert_status(404);
    assert_eq!(
        untraced(&hidden.json()).replace("probes", "?"),
        untraced(&missing.json()).replace("probez", "?")
    );
}

/// Explore off, a missing role, an agent where it is `.human_only()` and a large table without
/// dimensions all give the resource's one refusal.
#[laravel::test(app = app)]
async fn explore_off_for_the_caller_is_one_refusal(app: Application) {
    let t = fx::tokens(&app).await;
    let bot = common::token(&app, "agent:feed", ActorKind::Agent, &["bot"]).await;
    for (token, slug, plural) in [
        (&t.staff, "off-orders", "Off orders"),
        (&t.staff, "narrow-orders", "Narrow orders"),
        (&bot, "people-orders", "People orders"),
        (&t.admin, "ledger", "Ledgers"),
    ] {
        let reply = aggregate(&app, token, slug, "measure=count").await;
        let body: Value = reply.json();
        assert_eq!(reply.status().as_u16(), 403, "{slug}: {body}");
        assert_eq!(body["error"]["key"], "explore.disabled", "{slug}: {body}");
        assert_eq!(
            body["error"]["message"],
            format!("You can't explore {plural}."),
            "{slug}: {body}"
        );
    }
    // The same resources answer when Explore is on for the caller.
    for (token, slug, query) in [
        (&t.admin, "narrow-orders", "measure=count"),
        (&t.staff, "people-orders", "measure=count"),
        (&t.admin, "journal", "measure=count&over=booked_at&range=7d"),
    ] {
        aggregate(&app, token, slug, query).await.assert_ok();
    }
    // A large table takes no all-time range unless it says so.
    let reply = aggregate(&app, &t.admin, "journal", "measure=count").await;
    reply.assert_status(422);
    assert_eq!(
        reply.json()["error"]["field_keys"]["range"][0]["key"],
        "explore.large_range",
        "{}",
        reply.json()
    );
}

// --- Step 5: the list's own refusals ------------------------------------------------------------

/// A list parameter the list would refuse gives exactly the list's refusal.
#[laravel::test(app = app)]
async fn list_refusals_are_the_lists_own(app: Application) {
    let t = fx::tokens(&app).await;
    for (token, list) in [
        (&t.staff, "filter[secret]=7"),
        (&t.agent, "filter[internal]=3"),
        (&t.staff, "view=nope"),
        (&t.staff, "trashed=maybe"),
        (&t.clerk, "trashed=only"),
        (&t.staff, "filter[qty][op=1"),
        (&t.staff, "filter[qty][near]=1"),
    ] {
        let listed = app.get(format!("{API}/resources/orders?{list}")).token(token).await;
        let explored = aggregate(&app, token, "orders", &format!("measure=count&{list}")).await;
        assert_ne!(listed.status().as_u16(), 200, "{list}: {}", listed.json());
        assert_eq!(explored.status(), listed.status(), "{list}: {}", explored.json());
        assert_eq!(untraced(&explored.json()), untraced(&listed.json()), "{list}");
    }
}

// --- Order --------------------------------------------------------------------------------------

/// A refused field answers before the list parameters are looked at, a syntax error answers
/// before anything else, and Explore being off answers before any field.
#[laravel::test(app = app)]
async fn the_checks_run_in_order(app: Application) {
    let t = fx::tokens(&app).await;
    let field_refused = |reply: &laravel::testing::TestResponse| {
        assert_eq!(reply.status().as_u16(), 403, "{}", reply.json());
        assert_eq!(
            reply.json()["error"]["key"],
            "explore.field_refused",
            "{}",
            reply.json()
        );
    };
    // Step 3 before step 5, the deferred syntax error included.
    for list in ["filter[qty][op=1", "filter[secret]=7", "view=nope", "trashed=maybe"] {
        let reply = aggregate(&app, &t.staff, "orders", &format!("measure=sum:secret&{list}")).await;
        field_refused(&reply);
    }
    // Step 0 before everything.
    for (slug, query) in [
        ("orders", "measure=bogus&by=secret&filter[secret]=7"),
        ("orders", "measure=count&by=secret&page=1"),
        ("orders", "measure=count&measure=sum:qty&by=secret"),
        ("probez", "measure=bogus"),
        ("probes", "measure=count&top=99"),
    ] {
        let reply = aggregate(&app, &t.staff, slug, query).await;
        assert_eq!(reply.status().as_u16(), 422, "{slug}?{query}: {}", reply.json());
    }
    // Step 1 before step 2 and step 3.
    aggregate(&app, &t.staff, "probes", "measure=sum:nope")
        .await
        .assert_status(404);
    // Step 2 before step 3.
    let bot = common::token(&app, "agent:feed", ActorKind::Agent, &["bot"]).await;
    let reply = aggregate(&app, &bot, "people-orders", "measure=sum:nope&by=title").await;
    reply.assert_status(403);
    assert_eq!(reply.json()["error"]["key"], "explore.disabled");
    // Step 3 before step 4: a refused field beats a shape the gate would refuse.
    let reply = aggregate(&app, &t.staff, "orders", "measure=min:secret&by=status").await;
    field_refused(&reply);
    // A field that passed may be named by step 4.
    let reply = aggregate(&app, &t.staff, "orders", "measure=min:qty&by=status").await;
    reply.assert_status(422);
}
