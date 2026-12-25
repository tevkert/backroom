//! MCP's whole `tools/list` answer for four actors and the whole `tools/call`
//! results of representative calls, pinned before the tools moved out of the MCP handler, so the
//! move is a refactor: names, titles, descriptions, sanitized input schemas, output schemas and
//! annotations stay byte for byte, and each call's structured part, text blocks and `isError` stay
//! as they were (generated values masked). The file shapes are pinned in the crate
//! (`tests/it/m23_golden.rs`). `UPDATE_GOLDEN=1` rewrites the files (only when a change to the
//! tools is meant).

use app::models::{Product, User};
use backroom::ActorKind;
use backroom::security::tokens::{self, MintRequest};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const DIR: &str = "tests/golden";

/// A token for `actor_id` (`kind:name`) with `roles`.
async fn token(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str], read_only: bool) -> String {
    let request = MintRequest::new(format!("{actor_id} golden"), kind)
        .roles(roles.iter().copied())
        .read_only(read_only);
    // `agent:<owner>/<label>` is someone's own agent.
    let request = match actor_id.strip_prefix("agent:").and_then(|id| id.split_once('/')) {
        Some((owner, label)) => request.on_behalf_of(owner).label(label),
        None => request.actor_id(actor_id),
    };
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

async fn tools_list(app: &Application, raw: &str) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

/// Compares `now` with the golden file `name`, or writes it under `UPDATE_GOLDEN=1`.
pub fn golden(name: &str, now: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(DIR).join(name);
    let mut text = serde_json::to_string_pretty(now).expect("JSON");
    text.push('\n');
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("golden directory");
        std::fs::write(&path, text).expect("golden written");
        return;
    }
    let stored = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("the golden file {name}"));
    if stored != text {
        let first = stored
            .lines()
            .zip(text.lines())
            .position(|(was, is)| was != is)
            .unwrap_or_else(|| stored.lines().count().min(text.lines().count()));
        panic!(
            "{name} changed (rerun with UPDATE_GOLDEN=1 to accept), first at line {}:\n  was: {}\n  now: {}",
            first + 1,
            stored.lines().nth(first).unwrap_or("<end>"),
            text.lines().nth(first).unwrap_or("<end>")
        );
    }
}

#[laravel::test(app = crate::common::create)]
async fn mcp_tool_lists_are_unchanged(app: Application) {
    let admin = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin");
    let actors = [
        (
            "agent-of-admin",
            token(
                &app,
                &format!("agent:user:{}/helper", admin.id),
                ActorKind::Agent,
                &["admin"],
                false,
            )
            .await,
        ),
        (
            "agent-moderator",
            token(&app, "agent:moderator-agent", ActorKind::Agent, &["moderator"], false).await,
        ),
        (
            "agent-moderator-read-only",
            token(&app, "agent:reader", ActorKind::Agent, &["moderator"], true).await,
        ),
        (
            "service-ops",
            token(&app, "service:ops-dashboard", ActorKind::Service, &["ops"], false).await,
        ),
    ];
    for (name, raw) in &actors {
        golden(&format!("mcp-tools-{name}.json"), &tools_list(&app, raw).await);
    }
}

// --- Whole `tools/call` results -------------------------------------------------------------------

/// The keys whose values a run generates (ids, versions, trace ids): each distinct value becomes
/// `<key-n>` wherever it appears, in the structured part and in every text block.
const GENERATED: &[&str] = &[
    "trace_id",
    "version",
    "expected_version",
    "current_version",
    "run_id",
    "approval_id",
    "request_id",
    "upload",
    "token",
];

fn collect(value: &Value, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                // A list's rows' versions, by record key.
                if key == "versions" {
                    for version in value.as_object().into_iter().flat_map(serde_json::Map::values) {
                        collect(&json!({ "version": version }), out);
                    }
                    continue;
                }
                if GENERATED.contains(&key.as_str()) {
                    let raw = match value {
                        Value::String(text) => text.clone(),
                        Value::Number(number) => number.to_string(),
                        _ => {
                            collect(value, out);
                            continue;
                        }
                    };
                    if raw.len() > 3 && !out.iter().any(|(seen, _)| *seen == raw) {
                        let n = out
                            .iter()
                            .filter(|(_, name)| name.starts_with(&format!("<{key}-")))
                            .count();
                        out.push((raw, format!("<{key}-{n}>")));
                    }
                } else {
                    collect(value, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
        _ => {}
    }
}

/// A run- and database-independent copy of a result: generated values named, dates and times
/// masked, decimal scale dropped.
fn normalize(result: &Value, extra: &[(String, String)], today: i64) -> Value {
    let mut generated = extra.to_vec();
    collect(result, &mut generated);
    let mut text = result.to_string();
    generated.sort_by_key(|(raw, _)| std::cmp::Reverse(raw.len()));
    for (raw, name) in &generated {
        text = text.replace(raw.as_str(), name);
    }
    let uuid = regex::Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").expect("regex");
    let text = uuid.replace_all(&text, "<uuid>").into_owned();
    let time =
        regex::Regex::new(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?").expect("regex");
    let text = time.replace_all(&text, "<time>");
    // A bare date (a chart's axis, a bucket) is named by how many days before `today` (the frozen
    // clock's day in the panel's time zone, as the charts count days) it is, so a shifted axis shows.
    let date = regex::Regex::new(r"(\d{4})-(\d{2})-(\d{2})").expect("regex");
    let text = date.replace_all(&text, |found: &regex::Captures<'_>| {
        let part = |i: usize| found[i].parse::<i64>().expect("digits");
        format!("<day-{}>", today - days_from_civil(part(1), part(2), part(3)))
    });
    // A decimal column reads back at its scale on PostgreSQL and MySQL ("18.00") and without it on
    // SQLite ("18"): quoted numbers lose trailing zeros (also inside text blocks, where the quotes
    // are escaped).
    let zeros = regex::Regex::new(r#"(\\?")(-?\d+)(?:\.0+|(\.\d*?[1-9])0+)(\\?")"#).expect("regex");
    let text = zeros.replace_all(&text, "$1$2$3$4");
    canonical(serde_json::from_str(&text).expect("still JSON"))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Keys sorted (a JSON column gives a stored value's keys back in each database's own order), and
/// a text block that is the structured part as JSON (the default) named so instead of repeated; a
/// summary text stays as it is.
fn canonical(mut result: Value) -> Value {
    fn sorted(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut entries: Vec<(String, Value)> = map.into_iter().collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                Value::Object(entries.into_iter().map(|(key, value)| (key, sorted(value))).collect())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
            other => other,
        }
    }
    let structured = result.get("structuredContent").cloned();
    if let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut) {
        for block in blocks {
            let same = block["type"] == "text"
                && structured.is_some()
                && block["text"]
                    .as_str()
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    == structured;
            if same {
                block["text"] = json!("<structuredContent as JSON>");
            }
        }
    }
    sorted(result)
}

/// The raw `tools/call` result (`structuredContent`, every `content` block, `isError`).
async fn call(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json();
    body.get("result")
        .cloned()
        .unwrap_or_else(|| json!({ "rpc_error": body["error"] }))
}

#[laravel::test(app = crate::common::create)]
async fn mcp_call_results_are_unchanged(app: Application) {
    // The next 23:30 UTC, when the panel's clock (Europe/Amsterdam) is already on the next day, so
    // a day counted on the wrong clock fails every run, not only in that hour. Ahead of the real
    // time, so the seeded rows stay in the past.
    let real = laravel::time::Timestamp::now().as_second();
    let mut late = real.div_euclid(86_400) * 86_400 + 23 * 3_600 + 30 * 60;
    if late < real {
        late += 86_400;
    }
    app.travel_to(laravel::time::Timestamp::from_second(late).expect("a valid time"));
    // The seeded articles were published at the real time, possibly on an earlier local day.
    app.scope(async || {
        laravel::db::table("articles")
            .filter(laravel::db::col("published_at").is_not_null())
            .update(laravel::db::Values::new().set("published_at", laravel::now().timestamp()))
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("articles published now");
    // The frozen day on the panel's clock, which dates the charts' axes and buckets.
    let today = app
        .scope(async || {
            let date = laravel::now()
                .with_time_zone(backroom::panel().await?.timezone().clone())
                .date();
            Ok::<_, laravel::Error>(days_from_civil(
                date.year().into(),
                date.month().into(),
                date.day().into(),
            ))
        })
        .await
        .expect("the frozen day");
    let admin_id = app
        .scope(async || User::query().filter(User::email.eq("admin@example.com")).first().await)
        .await
        .expect("query")
        .expect("the seeded admin")
        .id;
    let admin = token(
        &app,
        &format!("agent:user:{admin_id}/helper"),
        ActorKind::Agent,
        &["admin"],
        false,
    )
    .await;
    let moderator = token(&app, "agent:moderator-agent", ActorKind::Agent, &["moderator"], false).await;
    let ops = token(&app, "service:ops-dashboard", ActorKind::Service, &["ops"], false).await;
    // A product with a fixed id (a server's ids keep counting after rolled-back tests).
    app.scope(async || {
        let product = create!(Product {
            name: "Stoneware mug",
            sku: "CER-0900",
            price: "18.00".parse::<laravel::numeric::Decimal>()?,
            cost_cents: 610_i64,
            stock: 4_i32,
            active: true,
        })
        .await?;
        laravel::db::table("products")
            .filter(laravel::db::col("id").eq(product.id))
            .update(laravel::db::Values::new().set("id", 900_i64))
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("product created");
    let mut calls: Vec<(&str, Value)> = Vec::new();

    let drafts = call(
        &app,
        &admin,
        "articles_list",
        json!({ "filters": { "status": { "eq": "draft" } } }),
    )
    .await;
    let article = drafts["structuredContent"]["data"][0]["id"].clone();
    let article_key = json!(article.to_string());
    calls.push(("articles_list-filtered", drafts));
    let got = call(&app, &admin, "articles_get", json!({ "id": article })).await;
    calls.push(("articles_get", got));
    calls.push((
        "categories_create-invalid",
        call(&app, &admin, "categories_create", json!({ "name": 7 })).await,
    ));
    calls.push((
        "articles_update-forbidden-field",
        call(
            &app,
            &moderator,
            "articles_update",
            json!({ "id": article, "status": "published" }),
        )
        .await,
    ));
    calls.push((
        "articles_update-stale-version",
        call(
            &app,
            &admin,
            "articles_update",
            json!({ "id": article, "title": "Stale", "expected_version": "0-stale" }),
        )
        .await,
    ));
    let products = call(&app, &admin, "products_list", json!({ "per_page": 2 })).await;
    let product = products["structuredContent"]["data"][0]["id"].clone();
    let product_key = json!(product.to_string());
    calls.push(("products_list-page", products));
    let queued = call(
        &app,
        &ops,
        "products_action_rescrape",
        json!({ "target_ids": [product_key] }),
    )
    .await;
    let run = queued["structuredContent"]["run_id"].clone();
    calls.push(("products_action_rescrape-queued", queued));
    calls.push(("runs_get", call(&app, &ops, "runs_get", json!({ "id": run })).await));
    calls.push((
        "products_action_take_off_sale-dry-run",
        call(
            &app,
            &admin,
            "products_action_take_off_sale",
            json!({ "target_ids": [product_key], "dry_run": true }),
        )
        .await,
    ));
    calls.push((
        "products_action_take_off_sale",
        call(
            &app,
            &admin,
            "products_action_take_off_sale",
            json!({ "target_ids": [product_key] }),
        )
        .await,
    ));
    calls.push((
        "articles_action_publish-approval",
        call(
            &app,
            &moderator,
            "articles_action_publish",
            json!({ "target_ids": [article_key] }),
        )
        .await,
    ));
    calls.push((
        "approvals_list",
        call(&app, &moderator, "approvals_list", json!({})).await,
    ));
    calls.push(("search", call(&app, &admin, "search", json!({ "q": "notes" })).await));
    calls.push((
        "metrics",
        call(&app, &admin, "metrics", json!({ "resource": "articles" })).await,
    ));
    calls.push((
        "widgets",
        call(
            &app,
            &admin,
            "widgets",
            json!({ "ids": ["order-revenue"], "range": "14d" }),
        )
        .await,
    ));
    calls.push((
        "products_widgets",
        call(&app, &admin, "products_widgets", json!({ "id": product })).await,
    ));
    calls.push(("whoami", call(&app, &ops, "whoami", json!({})).await));
    calls.push(("unknown-tool", call(&app, &admin, "nope_list", json!({})).await));
    // An agent acting for the admin, under `standard`.
    let delegated = MintRequest::new("Golden helper", ActorKind::Agent)
        .roles(["admin"])
        .access_mode(backroom::AccessMode::Standard)
        .on_behalf_of(format!("user:{admin_id}"))
        .label("golden");
    let helper = app
        .scope(async move || tokens::mint_trusted("test", delegated).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned();
    calls.push(("whoami-delegated", call(&app, &helper, "whoami", json!({})).await));
    calls.push((
        "articles_update-dry-run",
        call(
            &app,
            &admin,
            "articles_update",
            json!({ "id": article, "title": "Renamed", "dry_run": true }),
        )
        .await,
    ));
    calls.push((
        "articles_delete-dry-run-delegated",
        call(
            &app,
            &helper,
            "articles_delete",
            json!({ "id": article, "dry_run": true }),
        )
        .await,
    ));
    calls.push((
        "articles_delete-confirmation",
        call(&app, &helper, "articles_delete", json!({ "id": article })).await,
    ));

    for (name, result) in &calls {
        golden(&format!("mcp-call-{name}.json"), &normalize(result, &[], today));
    }
}
