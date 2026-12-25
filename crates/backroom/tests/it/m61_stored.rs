//! A keyset bound compares the way the list's `ORDER BY` compares the stored value: a row stored
//! in a spelling the model reads but doesn't write (SQLite's `CURRENT_TIMESTAMP` text, an unpadded
//! date, an upper-case UUID, a float-rounded decimal, a boolean `2`) continues its list from where
//! it sorts, not from where its decoded value would.

use crate::common;
use crate::m61_fixtures as fx;

use laravel::testing::prelude::*;

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// Inserts one row per `value` of `column` (raw SQL literals, stored as the database keeps them),
/// and returns their ids in insertion order.
async fn insert(app: &Application, column: &str, values: &[&str]) -> Vec<i64> {
    let (columns, stamp) = match column {
        "stamped_at" => ("stamped_at".to_owned(), String::new()),
        _ => (format!("stamped_at, {column}"), "'2026-01-01 00:00:00', ".to_owned()),
    };
    let rows = values
        .iter()
        .map(|value| format!("('x', {stamp}{value})"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO m61_items (label, {columns}) VALUES {rows}");
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("insert");
    let first = common::count_sql(app, "SELECT MIN(id) FROM m61_items WHERE label = 'x'".to_owned()).await;
    (first..first + values.len() as i64).collect()
}

/// Every page of the cursor chain, both directions and two page sizes, is the offset page.
async fn pages_as_offset(app: &Application, token: &str, column: &str, rows: usize) {
    for sort in [column.to_owned(), format!("-{column}")] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(app, token, "typed_items", &query).await;
        assert_eq!(whole.len(), rows, "{sort}");
        for per_page in [1, 2] {
            let chain = fx::chain(app, token, "typed_items", &format!("{query}&per_page={per_page}")).await;
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
        }
    }
}

/// Three same-day timestamps in SQLite's `CURRENT_TIMESTAMP` text, besides two in other spellings
/// the model reads: page 2 of one row each way is the middle row of the three, as offset says.
#[laravel::test(app = app)]
async fn stored_timestamp_text_continues_where_it_sorts(app: Application) {
    let ids = insert(
        &app,
        "stamped_at",
        &[
            "'2026-01-01 01:00:00'",
            "'2026-01-01 02:00:00'",
            "'2026-01-01 03:00:00'",
        ],
    )
    .await;
    let token = fx::admin(&app).await;
    for (sort, middle) in [("stamped_at", ids[1]), ("-stamped_at", ids[1])] {
        let base = format!("/resources/typed_items?count=false&per_page=1&sort={sort}");
        let first = fx::get(&app, &token, &base).await;
        let cursor = first["next_cursor"].as_str().expect("a cursor");
        let second = fx::get(&app, &token, &format!("{base}&cursor={cursor}")).await;
        assert_eq!(fx::ids(&second), [middle], "{sort}");
    }
    pages_as_offset(&app, &token, "stamped_at", 3).await;
    // Other spellings the model reads among them (an offset, a `T`), sorted as stored.
    insert(
        &app,
        "stamped_at",
        &["'2026-01-01T00:30:00+00:00'", "'2026-01-01T05:00:00+04:00'"],
    )
    .await;
    pages_as_offset(&app, &token, "stamped_at", 5).await;
}

#[laravel::test(app = app)]
async fn stored_datetime_text_continues_where_it_sorts(app: Application) {
    insert(
        &app,
        "local_at",
        &[
            "'2026-01-01 01:00:00'",
            "'2026-01-01T02:00:00'",
            "'2026-01-01 03:00:00'",
            "'2026-01-01 02:30:00'",
        ],
    )
    .await;
    pages_as_offset(&app, &fx::admin(&app).await, "local_at", 4).await;
}

#[laravel::test(app = app)]
async fn stored_date_text_continues_where_it_sorts(app: Application) {
    insert(
        &app,
        "day",
        &["'2026-1-5'", "'2026-01-03'", "'2026-01-04'", "'2026-01-06'"],
    )
    .await;
    pages_as_offset(&app, &fx::admin(&app).await, "day", 4).await;
}

#[laravel::test(app = app)]
async fn stored_time_text_continues_where_it_sorts(app: Application) {
    insert(&app, "opens", &["'1:00'", "'02:00:00'", "'03:00:00.5'", "'00:30:00'"]).await;
    pages_as_offset(&app, &fx::admin(&app).await, "opens", 4).await;
}

#[laravel::test(app = app)]
async fn stored_uuid_case_continues_where_it_sorts(app: Application) {
    insert(
        &app,
        "code",
        &[
            "'BBBBBBBB-0000-4000-8000-000000000000'",
            "'aaaaaaaa-0000-4000-8000-000000000000'",
            "'cccccccc-0000-4000-8000-000000000000'",
            "'DDDDDDDD-0000-4000-8000-000000000000'",
        ],
    )
    .await;
    pages_as_offset(&app, &fx::admin(&app).await, "code", 4).await;
}

#[laravel::test(app = app)]
async fn stored_float_decimal_continues_where_it_sorts(app: Application) {
    insert(
        &app,
        "amount",
        &["0.30000000000000004", "0.3", "0.2", "0.30000000000000004"],
    )
    .await;
    pages_as_offset(&app, &fx::admin(&app).await, "amount", 4).await;
}

/// A single-precision float column with ties and `NULL`s. SQLite keeps a double the model rounds
/// to `f32`, so the listed 0.1 isn't the stored one; PostgreSQL's `real` and MySQL's `FLOAT` hold
/// the `f32` itself.
#[laravel::test(app = app)]
async fn stored_single_float_continues_where_it_sorts(app: Application) {
    insert(
        &app,
        "ratio",
        &["0.1", "0.1", "0.2", "NULL", "0.2", "0.1", "NULL", "0.30000001"],
    )
    .await;
    pages_as_offset(&app, &fx::admin(&app).await, "ratio", 8).await;
}

/// A boolean column holding `2`, which the model reads as true (PostgreSQL's boolean holds only
/// true and false).
#[laravel::test(app = app)]
async fn stored_boolean_integer_continues_where_it_sorts(app: Application) {
    let values = match common::driver() {
        laravel::db::Driver::Postgres => ["true", "true", "true", "false", "true"],
        _ => ["2", "1", "2", "0", "1"],
    };
    insert(&app, "flag", &values).await;
    pages_as_offset(&app, &fx::admin(&app).await, "flag", 5).await;
}

/// An export longer than one chunk, sorted by timestamps stored as SQLite's `CURRENT_TIMESTAMP`
/// text, reads every row once: its keyset chunks bound by the stored value too.
#[laravel::test(app = app)]
async fn an_export_by_stored_timestamp_text_reads_every_row(app: Application) {
    let stamps: Vec<String> = (0..600)
        .map(|n| format!("'2026-01-01 {:02}:{:02}:00'", n / 60, n % 60))
        .collect();
    let stamps: Vec<&str> = stamps.iter().map(String::as_str).collect();
    insert(&app, "stamped_at", &stamps).await;
    let token = fx::admin(&app).await;
    for sort in ["stamped_at", "-stamped_at"] {
        let response = app
            .get(format!(
                "{}/resources/typed_items/export?format=jsonl&sort={sort}",
                fx::API
            ))
            .token(&token)
            .await;
        response.assert_ok();
        let ids: Vec<i64> = response
            .text()
            .lines()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line).expect("a JSON line")["id"]
                    .as_i64()
                    .expect("an id")
            })
            .collect();
        let unique: std::collections::BTreeSet<i64> = ids.iter().copied().collect();
        assert_eq!((ids.len(), unique.len()), (600, 600), "{sort}");
    }
}
