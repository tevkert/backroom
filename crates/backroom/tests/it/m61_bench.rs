//! Keyset query plans and timings over a large table: run by hand, once per database, with
//! `--ignored --nocapture`; it prints a plan table and a time table.
//!
//! 200,000 items with 19,500 `NULL` ranks (one run of 10,000 ids, the rest scattered), 36 ties
//! per rank and 4 per stamp, indexed on `(rank, id)` and `(stamped_at, id)`. For the key, the
//! stamp and the rank (native, `NULL`s first, `NULL`s last), ascending and descending, it reads the
//! page after a few positions by cursor and by offset, and explains the cursor read: a bound in
//! the middle of the non-null rows, at the last row before the other kind (non-null before
//! `NULL`s or the other way round), inside the `NULL` run, and page 1 (no bound).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common;
use crate::m61_fixtures as fx;

use laravel::db::{AssertSqlSafe, Driver, Values};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

const ROWS: i64 = 200_000;
const PER_PAGE: u64 = 25;
const RUNS: usize = 5;

/// A list read the database ran: its SQL, its bindings' types and how long it took.
#[derive(Clone)]
struct Read {
    sql: String,
    types: Vec<&'static str>,
    elapsed: Duration,
}

type Log = Arc<Mutex<Vec<Read>>>;
type Case = (&'static str, &'static str, Vec<(&'static str, u64)>);

async fn load(app: &Application) {
    app.command("migrate").await.assert_successful();
    app.scope(async || {
        let base: Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
        let mut id = 1;
        while id <= ROWS {
            let rows: Vec<Values> = (id..(id + 1000).min(ROWS + 1))
                .map(|id| {
                    let null = (100_001..=110_000).contains(&id) || id % 20 == 7;
                    let rank = (!null).then_some((id * 7919) % 5000);
                    let stamp = base
                        .checked_add(laravel::time::SignedDuration::from_mins((id * 37) % 50_000))
                        .expect("a stamp");
                    Values::new()
                        .set("id", id)
                        .set("label", format!("item {id}"))
                        .set("rank", rank)
                        .set("alt_rank", rank)
                        .set("stamped_at", stamp)
                })
                .collect();
            laravel::db::table("m61_items").insert(rows).await?;
            id += 1000;
        }
        let connection = laravel::db::default_connection()?;
        // `rank` is a reserved word on MySQL.
        let rank = match connection.driver() {
            Driver::MySql | Driver::MariaDb => "`rank`",
            _ => "\"rank\"",
        };
        let mut statements = vec![
            format!("CREATE INDEX m61_items_rank_id ON m61_items ({rank}, id)"),
            "CREATE INDEX m61_items_stamped_id ON m61_items (stamped_at, id)".to_owned(),
        ];
        statements.push(
            match connection.driver() {
                Driver::Sqlite => "ANALYZE",
                Driver::Postgres => "ANALYZE m61_items",
                _ => "ANALYZE TABLE m61_items",
            }
            .to_owned(),
        );
        for sql in statements {
            connection.query(AssertSqlSafe(sql)).unprepared().await?;
        }
        common::sync_ids(&["m61_items"]).await
    })
    .await
    .expect("load");
}

/// The list reads among what ran since `log` was cleared (two where the store splits a bound).
fn list_reads(log: &Log) -> Vec<Read> {
    let reads = log.lock().expect("log");
    let list: Vec<Read> = reads
        .iter()
        .filter(|read| {
            let sql = read.sql.to_lowercase();
            sql.starts_with("select") && sql.contains("m61_items") && sql.contains("order by")
        })
        .cloned()
        .collect();
    assert!(!list.is_empty(), "a list read");
    list
}

/// The reply at `url`, with the list reads it ran.
async fn read(app: &Application, token: &str, log: &Log, url: &str) -> (Value, Vec<Read>) {
    log.lock().expect("log").clear();
    let reply = fx::get(app, token, url).await;
    (reply, list_reads(log))
}

/// The median time of `RUNS` reads of `url` (both parts of a split read together).
async fn timed(app: &Application, token: &str, log: &Log, url: &str) -> Duration {
    let mut times = Vec::new();
    for _ in 0..RUNS {
        times.push(read(app, token, log, url).await.1.iter().map(|read| read.elapsed).sum());
    }
    times.sort();
    times[RUNS / 2]
}

/// `sql` with its placeholders replaced by `values` (SQL literals), in order.
fn inlined(sql: &str, driver: Driver, values: &[String]) -> String {
    match driver {
        Driver::Postgres => {
            let mut out = sql.to_owned();
            for (n, value) in values.iter().enumerate().rev() {
                out = out.replace(&format!("${}", n + 1), value);
            }
            out
        }
        _ => {
            let mut values = values.iter();
            sql.chars()
                .map(|c| match c {
                    '?' => values.next().expect("a value per placeholder").clone(),
                    c => c.to_string(),
                })
                .collect()
        }
    }
}

/// How the database finds the rows of `sql`: a range search on an index, an index scan or a table
/// scan; with the plan's lines.
async fn plan(app: &Application, sql: String) -> (&'static str, String) {
    app.scope(async move || {
        let connection = laravel::db::default_connection()?;
        let driver = connection.driver();
        let explain = match driver {
            Driver::Sqlite => format!("EXPLAIN QUERY PLAN {sql}"),
            Driver::Postgres => format!("EXPLAIN {sql}"),
            _ => format!("EXPLAIN FORMAT=TRADITIONAL {sql}"),
        };
        let rows = connection.query(AssertSqlSafe(explain)).select().await?;
        let lines: Vec<String> = rows
            .iter()
            .map(|row| match driver {
                Driver::Sqlite => row.try_get::<String>("detail").unwrap_or_default(),
                Driver::Postgres => row.try_get::<String>("QUERY PLAN").unwrap_or_default(),
                _ => format!(
                    "{} {} key={}",
                    row.try_get::<Option<String>>("table")
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                    row.try_get::<Option<String>>("type").ok().flatten().unwrap_or_default(),
                    row.try_get::<Option<String>>("key").ok().flatten().unwrap_or_default(),
                ),
            })
            .collect();
        let text = lines.join(" | ");
        let class = match driver {
            Driver::Sqlite => {
                if lines.iter().any(|l| {
                    l.starts_with("SEARCH m61_items USING INDEX") || l.contains("(rowid>") || l.contains("(rowid<")
                }) {
                    "range"
                } else if lines
                    .iter()
                    .any(|l| l.contains("USING INDEX") || l.contains("USING COVERING INDEX"))
                {
                    "index scan"
                } else {
                    "table scan"
                }
            }
            Driver::Postgres => {
                if text.contains("Seq Scan") {
                    "table scan"
                } else if text.contains("Index Cond") {
                    "range"
                } else {
                    "index scan"
                }
            }
            _ => {
                if lines.iter().any(|l| l.contains(" range ") || l.contains(" ref ")) {
                    "range"
                } else if lines.iter().any(|l| l.contains(" index ")) {
                    "index scan"
                } else {
                    "table scan"
                }
            }
        };
        Ok::<_, laravel::Error>((class, text))
    })
    .await
    .expect("explain")
}

/// The SQL literal of `column` on row `id`.
fn literal(column: &str, id: i64, row: &Value) -> String {
    match column {
        "id" => id.to_string(),
        "rank" => row["rank"].as_i64().expect("a rank").to_string(),
        _ => format!("(SELECT {column} FROM m61_items WHERE id = {id})"),
    }
}

#[laravel::test]
#[ignore = "a benchmark: run by hand with --ignored --nocapture"]
async fn keyset_plans_and_times() {
    let scratch = common::scratch();
    let app = common::configure_on(fx::panel(), scratch.url()).create();
    load(&app).await;
    let log: Log = Arc::default();
    let driver = common::driver();
    {
        let log = log.clone();
        app.scope(async move || {
            laravel::db::listen(move |query| {
                log.lock().expect("log").push(Read {
                    sql: query.sql.clone(),
                    types: query.bindings.iter().map(|b| b.type_name).collect(),
                    elapsed: *query.elapsed,
                });
            });
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("listen");
    }
    let token = fx::admin(&app).await;
    let nulls = common::count(&app, "SELECT COUNT(*) FROM m61_items WHERE alt_rank IS NULL").await as u64;
    let non_null = ROWS as u64 - nulls;
    assert_eq!((nulls % PER_PAGE, non_null % PER_PAGE), (0, 0));

    // (resource, sort, [(position, the page whose last row is the bound)])
    let mut cases: Vec<Case> = Vec::new();
    let mid = ROWS as u64 / PER_PAGE / 2;
    for sort in ["id", "-id", "stamped_at", "-stamped_at"] {
        cases.push(("items", sort, vec![("page 1", 0), ("middle", mid)]));
    }
    for slug in ["items", "first_items", "last_items"] {
        for sort in ["rank", "-rank"] {
            let (first, _) = read(
                &app,
                &token,
                &log,
                &format!("/resources/{slug}?count=false&per_page=1&sort={sort}"),
            )
            .await;
            let nulls_first = first["data"][0]["rank"].is_null();
            let positions = if nulls_first {
                vec![
                    ("page 1", 0),
                    ("in the nulls", nulls / 2 / PER_PAGE),
                    ("last null", nulls / PER_PAGE),
                    ("middle", (nulls + non_null / 2) / PER_PAGE),
                ]
            } else {
                vec![
                    ("page 1", 0),
                    ("middle", non_null / 2 / PER_PAGE),
                    ("last non-null", non_null / PER_PAGE),
                    ("in the nulls", (non_null + nulls / 2) / PER_PAGE),
                ]
            };
            cases.push((slug, sort, positions));
        }
    }

    let mut plans = Vec::new();
    let mut times = Vec::new();
    for (slug, sort, positions) in cases {
        let base = format!("/resources/{slug}?count=false&per_page={PER_PAGE}&sort={sort}");
        for (position, page) in positions {
            let column = sort.trim_start_matches('-');
            let (cursor_url, offset_url, bound) = if page == 0 {
                (format!("{base}&page=1"), format!("{base}&page=1"), None)
            } else {
                let (reply, _) = read(&app, &token, &log, &format!("{base}&page={page}")).await;
                let cursor = reply["next_cursor"].as_str().expect("a cursor").to_owned();
                let last = reply["data"].as_array().expect("rows").last().expect("a row").clone();
                (
                    format!("{base}&cursor={cursor}"),
                    format!("{base}&page={}", page + 1),
                    Some(last),
                )
            };
            let (by_cursor, cursor_reads) = read(&app, &token, &log, &cursor_url).await;
            let (by_offset, _) = read(&app, &token, &log, &offset_url).await;
            assert_eq!(fx::ids(&by_cursor), fx::ids(&by_offset), "{slug} {sort} {position}");
            let mut classes = Vec::new();
            let mut texts = Vec::new();
            for cursor_read in &cursor_reads {
                // A bound binds the key, or the sort value three times and the key.
                let values: Vec<String> = match (&bound, cursor_read.types.len()) {
                    (_, 0) | (None, _) => Vec::new(),
                    (Some(last), 1) => vec![last["id"].as_i64().expect("an id").to_string()],
                    (Some(last), 4) => {
                        let id = last["id"].as_i64().expect("an id");
                        let value = literal(column, id, last);
                        vec![value.clone(), value.clone(), value, id.to_string()]
                    }
                    _ => panic!("{}: {:?}", cursor_read.sql, cursor_read.types),
                };
                let (class, text) = plan(&app, inlined(&cursor_read.sql, driver, &values)).await;
                classes.push(class);
                texts.push(text);
            }
            let class = classes.join(" + ");
            let text = texts.join(" ;; ");
            plans.push(format!("{slug:<12} {sort:<12} {position:<14} {class:<10} {text}"));
            let cursor_time = timed(&app, &token, &log, &cursor_url).await;
            let offset_time = timed(&app, &token, &log, &offset_url).await;
            times.push(format!(
                "{slug:<12} {sort:<12} {position:<14} cursor {:>9.3} ms  offset {:>9.3} ms",
                cursor_time.as_secs_f64() * 1000.0,
                offset_time.as_secs_f64() * 1000.0
            ));
        }
    }
    println!(
        "plans ({driver:?}):\n{}\n\ntimes ({driver:?}, median of {RUNS}):\n{}",
        plans.join("\n"),
        times.join("\n")
    );
    scratch.drop(app).await;
}
