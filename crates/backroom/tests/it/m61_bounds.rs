//! A cursor's or an export chunk's bound is the one its page's own read compared: a write landing
//! after the read doesn't move it, a key stored in either case continues where it sorts, and a
//! bound sealed in one database's form doesn't open on another.

use std::sync::atomic::Ordering;

use crate::common;
use crate::m61_fixtures::{self as fx, ProbeState, Probed};

use laravel::testing::prelude::*;
use serde_json::Value;

/// Each test's own probe, so tests sharing a process don't share a pending write.
static INTERLEAVED: ProbeState = ProbeState::new();
static EXPORTED: ProbeState = ProbeState::new();
static MOVED: ProbeState = ProbeState::new();
static UNBOUND: ProbeState = ProbeState::new();
static LISTED: ProbeState = ProbeState::new();

fn app() -> Application {
    common::configure_with(
        fx::panel()
            .resource(Probed::new("interleaved", &INTERLEAVED))
            .resource(Probed::new("exported", &EXPORTED))
            .resource(Probed::new("moved", &MOVED))
            .resource(Probed::new("unbound", &UNBOUND))
            .resource(Probed::new("listed", &LISTED)),
    )
    .create()
}

fn write_after_read(state: &ProbeState, sql: &str) {
    *state.after_read.lock().expect("unpoisoned") = Some(sql.to_owned());
}

fn written(state: &ProbeState) -> bool {
    state.after_read.lock().expect("unpoisoned").is_none()
}

/// Page 1's last row moves after page 1 read it and before its cursor was sealed: page 2 starts
/// after where the row was, not where it went, so the rows between aren't skipped.
#[laravel::test(app = app)]
async fn a_row_moved_after_its_page_was_read_keeps_the_cursor_in_place(app: Application) {
    let stamps = ["01:00", "02:00", "03:00", "04:00"].map(str::to_owned);
    let ids = fx::stamped(&app, &stamps).await;
    let token = fx::admin(&app).await;
    for (sort, row, moved_to, chain) in [
        // Read at 01:00, moved to 03:30: 2 and 3 still follow it, then it shows again.
        ("stamped_at", ids[0], "03:30", [ids[0], ids[1], ids[2], ids[0], ids[3]]),
        // Read at 04:00, moved to 00:30.
        ("-stamped_at", ids[3], "00:30", [ids[3], ids[2], ids[1], ids[0], ids[3]]),
    ] {
        write_after_read(
            &INTERLEAVED,
            &format!("UPDATE m61_items SET stamped_at = '2026-01-01 {moved_to}:00' WHERE id = {{id}}"),
        );
        let read = fx::chain(
            &app,
            &token,
            "interleaved",
            &format!("count=false&per_page=1&sort={sort}"),
        )
        .await;
        assert!(written(&INTERLEAVED), "{sort}: the write ran");
        assert_eq!(read.ids(), chain, "{sort}");
        // Back where it was, for the other direction.
        let stamp = stamps[ids.iter().position(|id| *id == row).expect("a row")].clone();
        fx::statement(
            &app,
            format!("UPDATE m61_items SET stamped_at = '2026-01-01 {stamp}:00' WHERE id = {row}"),
        )
        .await;
    }
}

/// An export longer than one chunk whose bound row (the chunk's last) is deleted after the chunk
/// was read: the next chunk starts after it all the same, so the export reads every row it had.
#[laravel::test(app = app)]
async fn an_export_whose_bound_row_is_deleted_between_chunks_reads_every_row(app: Application) {
    let stamps: Vec<String> = (0..600).map(|n| format!("{:02}:{:02}", n / 60, n % 60)).collect();
    fx::stamped(&app, &stamps).await;
    let token = fx::admin(&app).await;
    // The first export deletes one of the 600 rows after reading it; the second reads the rest.
    for (sort, rows) in [("stamped_at", 600), ("-stamped_at", 599)] {
        write_after_read(&EXPORTED, "DELETE FROM m61_items WHERE id = {id}");
        let response = app
            .get(format!(
                "{}/resources/exported/export?format=jsonl&sort={sort}",
                fx::API
            ))
            .token(&token)
            .await;
        response.assert_ok();
        assert!(written(&EXPORTED), "{sort}: the write ran");
        assert!(EXPORTED.afters.swap(0, Ordering::SeqCst) > 0, "{sort}: keyset chunks");
        let ids: Vec<i64> = response
            .text()
            .lines()
            .map(|line| {
                serde_json::from_str::<Value>(line).expect("a JSON line")["id"]
                    .as_i64()
                    .expect("an id")
            })
            .collect();
        let unique: std::collections::BTreeSet<i64> = ids.iter().copied().collect();
        assert_eq!((ids.len(), unique.len()), (rows, rows), "{sort}");
    }
}

/// A store that says it gives bounds but leaves a chunk without one: the export goes on by offset
/// from the next chunk (every chunk before was full), every row once, rather than ending as if no
/// rows followed.
#[laravel::test(app = app)]
async fn an_export_chunk_without_a_bound_goes_on_by_offset(app: Application) {
    UNBOUND.form.store(3, Ordering::SeqCst);
    let stamps: Vec<String> = (0..600).map(|n| format!("{:02}:{:02}", n / 60, n % 60)).collect();
    fx::stamped(&app, &stamps).await;
    let token = fx::admin(&app).await;
    let response = app
        .get(format!(
            "{}/resources/unbound/export?format=jsonl&sort=stamped_at",
            fx::API
        ))
        .token(&token)
        .await;
    response.assert_ok();
    let ids = fx::exported_ids(&response.text());
    let unique: std::collections::BTreeSet<i64> = ids.iter().copied().collect();
    assert_eq!((ids.len(), unique.len()), (600, 600));
}

/// A store that gives no bounds (only listed values, which can compare differently) exports in
/// offset chunks, every row of a list longer than one.
#[laravel::test(app = app)]
async fn an_export_from_a_store_without_bounds_reads_offset_chunks(app: Application) {
    LISTED.form.store(1, Ordering::SeqCst);
    let stamps: Vec<String> = (0..600).map(|n| format!("{:02}:{:02}", n / 60, n % 60)).collect();
    fx::stamped(&app, &stamps).await;
    let token = fx::admin(&app).await;
    let response = app
        .get(format!(
            "{}/resources/listed/export?format=jsonl&sort=stamped_at",
            fx::API
        ))
        .token(&token)
        .await;
    response.assert_ok();
    let ids: std::collections::BTreeSet<i64> = response
        .text()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("a JSON line")["id"]
                .as_i64()
                .expect("an id")
        })
        .collect();
    assert_eq!(ids.len(), 600);
}

/// Codes keyed by `keys` (stored as spelled), `tier` 1 but for the last, which has none.
async fn codes(app: &Application, keys: &[&str]) {
    let rows = keys
        .iter()
        .enumerate()
        .map(|(n, key)| {
            let tier = if n + 1 == keys.len() { "NULL" } else { "1" };
            format!("('{key}', 'x', {tier}, '{key}')")
        })
        .collect::<Vec<_>>()
        .join(", ");
    fx::statement(
        app,
        format!("INSERT INTO m61_codes (id, label, tier, bin_code) VALUES {rows}"),
    )
    .await;
}

const KEYS: [&str; 5] = [
    "BBBBBBBB-0000-4000-8000-000000000000",
    "aaaaaaaa-0000-4000-8000-000000000000",
    "cccccccc-0000-4000-8000-000000000000",
    "DDDDDDDD-0000-4000-8000-000000000000",
    "eeeeeeee-0000-4000-8000-000000000000",
];

fn code_ids(reply: &Value) -> Vec<String> {
    reply["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_str().expect("an id").to_owned())
        .collect()
}

/// Every cursor page of the codes sorted by `sort`, both directions and two page sizes, is the
/// offset page.
async fn codes_as_offset(app: &Application, token: &str, sort: &str) {
    for sort in [sort.to_owned(), format!("-{sort}")] {
        let query = format!("/resources/codes?count=false&sort={sort}");
        let whole = code_ids(&fx::get(app, token, &format!("{query}&per_page=100")).await);
        assert_eq!(whole.len(), KEYS.len(), "{sort}");
        for per_page in [1, 2] {
            let base = format!("{query}&per_page={per_page}");
            let mut url = base.clone();
            let mut chain = Vec::new();
            loop {
                let reply = fx::get(app, token, &url).await;
                chain.extend(code_ids(&reply));
                match reply.get("next_cursor").and_then(Value::as_str) {
                    Some(cursor) => url = format!("{base}&cursor={cursor}"),
                    None => break,
                }
                assert!(chain.len() <= KEYS.len(), "{sort}: runaway chain");
            }
            assert_eq!(chain, whole, "{sort} per_page={per_page}");
        }
    }
}

/// UUID keys stored in either case (the model reads both; SQLite and a case-sensitive collation
/// compare the text as spelled) continue where they sort.
#[laravel::test(app = app)]
async fn mixed_case_uuid_keys_continue_where_they_sort(app: Application) {
    codes(&app, &KEYS).await;
    codes_as_offset(&app, &fx::admin(&app).await, "id").await;
}

/// The same keys as the tie-breaker of a sort whose values tie.
#[laravel::test(app = app)]
async fn mixed_case_uuid_keys_break_ties_where_they_sort(app: Application) {
    codes(&app, &KEYS).await;
    codes_as_offset(&app, &fx::admin(&app).await, "tier").await;
}

/// A UUID column under a binary collation compares its text as spelled, as SQLite does.
#[laravel::test(app = app)]
async fn a_binary_collated_uuid_column_continues_where_it_sorts(app: Application) {
    crate::only_on!(MySql, "only MySQL gives this column a binary collation");
    codes(&app, &KEYS).await;
    codes_as_offset(&app, &fx::admin(&app).await, "bin_code").await;
}

/// A cursor sealed while the store gave bounds in one database's form doesn't open once it gives
/// them in another's, with the same key and null placement: the stored value it carries would be
/// compared in the wrong representation.
#[laravel::test(app = app)]
async fn a_cursor_sealed_in_one_database_form_doesnt_open_in_another(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let base = "/resources/moved?count=false&per_page=2&sort=rank";
    let first = fx::get(&app, &token, base).await;
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    let url = format!("{}{base}&cursor={cursor}", fx::API);
    MOVED.form.store(2, Ordering::SeqCst);
    let response = app.get(&url).token(&token).await;
    MOVED.form.store(0, Ordering::SeqCst);
    fx::refused(&response, fx::INVALID);
    app.get(&url).token(&token).await.assert_ok();
}

/// Every page the way a client reads it (by cursor, by page number where a reply has none) is
/// the offset page, `resource` sorted by `column` both ways, at page sizes 1 to 3; and at least
/// one page came by cursor.
async fn read_as_offset(app: &Application, token: &str, resource: &str, column: &str, rows: usize) {
    let mut by_cursor = 0;
    for sort in [column.to_owned(), format!("-{column}")] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(app, token, resource, &query).await;
        assert_eq!(whole.len(), rows, "{sort}");
        for per_page in [1, 2, 3] {
            let chain = fx::client_chain(app, token, resource, &format!("{query}&per_page={per_page}")).await;
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
            by_cursor += chain.by_cursor;
        }
    }
    assert!(by_cursor > 0, "no page came by cursor");
}

/// A model column named like what a page selects beside the model's own columns never stands in
/// for it: the cursor bounds by the stored timestamp, not by that column.
#[laravel::test(app = app)]
async fn a_column_named_like_a_bound_doesnt_stand_in_for_it(app: Application) {
    let stamps = ["01:00", "02:00", "03:00"].map(str::to_owned);
    fx::stamped(&app, &stamps).await;
    fx::statement(
        &app,
        "UPDATE m61_items SET backroom_bound_stamped_at = 'zzz'".to_owned(),
    )
    .await;
    read_as_offset(&app, &fx::admin(&app).await, "shadow_items", "stamped_at", 3).await;
}

/// An export by a key whose sort follows other columns too (`sort_by(label, id)`) reads offset
/// chunks: a keyset chunk would bound by the key alone. 600 rows whose labels run against their ids.
#[laravel::test(app = app)]
async fn an_export_by_a_key_sorted_by_other_columns_reads_every_row(app: Application) {
    let rows = (0..600)
        .map(|n| format!("('{:04}', '2026-01-01 00:00:00')", 600 - n))
        .collect::<Vec<_>>()
        .join(", ");
    fx::statement(&app, format!("INSERT INTO m61_items (label, stamped_at) VALUES {rows}")).await;
    let token = fx::admin(&app).await;
    for sort in ["id", "-id"] {
        let response = app
            .get(format!(
                "{}/resources/keyed_items/export?format=jsonl&sort={sort}",
                fx::API
            ))
            .token(&token)
            .await;
        response.assert_ok();
        let ids = fx::exported_ids(&response.text());
        let unique: std::collections::BTreeSet<i64> = ids.iter().copied().collect();
        assert_eq!((ids.len(), unique.len()), (600, 600), "{sort}");
    }
}

/// Inserts one typed item per value of `column` (raw SQL literals) and returns nothing.
async fn typed(app: &Application, column: &str, values: &[&str]) {
    let rows = values
        .iter()
        .map(|value| format!("('x', '2026-01-01 00:00:00', {value})"))
        .collect::<Vec<_>>()
        .join(", ");
    fx::statement(
        app,
        format!("INSERT INTO m61_items (label, stamped_at, {column}) VALUES {rows}"),
    )
    .await;
}

/// The items on a connection that binds times to whole seconds.
fn coarse_app() -> Application {
    common::configure_named(fx::panel(), "m61coarse")
        .with_config(|config, _| {
            let database = config.section_mut::<laravel::config::database::Database>();
            for connection in database.connections.values_mut() {
                connection.time_precision = 0;
            }
        })
        .create()
}

/// Microsecond timestamps on a connection that binds times to whole seconds: a bound with a
/// fraction would bind truncated and repeat or skip rows, so its page goes on by number; a whole
/// second still bounds a cursor.
#[laravel::test(app = coarse_app)]
async fn a_time_finer_than_the_connection_binds_pages_by_number(app: Application) {
    typed(
        &app,
        "fine_at",
        &[
            "'2026-01-01 00:00:00.250000'",
            "'2026-01-01 00:00:00.500000'",
            "'2026-01-01 00:00:00'",
            "'2026-01-01 00:00:01'",
            "'2026-01-01 00:00:00.750000'",
            "NULL",
            "'2026-01-01 00:00:02'",
        ],
    )
    .await;
    read_as_offset(&app, &fx::admin(&app).await, "typed_items", "fine_at", 7).await;
}

/// Floats that aren't finite among finite ones and `NULL`s: JSON can't carry them (they list as
/// `null`), so a page ending on one goes on by number rather than bound by a `NULL`.
#[laravel::test(app = app)]
async fn a_float_that_isnt_finite_pages_by_number(app: Application) {
    crate::skip_on!(MySql, "MySQL can't store a float that isn't finite");
    let (low, high) = match common::driver() {
        laravel::db::Driver::Postgres => ("'-Infinity'", "'Infinity'"),
        _ => ("-9e999", "9e999"),
    };
    for column in ["score", "ratio"] {
        fx::statement(&app, "DELETE FROM m61_items".to_owned()).await;
        typed(&app, column, &[low, low, "0.5", "NULL", high, "1.5", "0.5", low]).await;
        read_as_offset(&app, &fx::admin(&app).await, "typed_items", column, 8).await;
    }
}

/// Unsigned 64-bit values past the signed range bind as unsigned, so their cursors continue.
#[laravel::test(app = app)]
async fn unsigned_values_past_the_signed_range_page_by_cursor(app: Application) {
    crate::only_on!(MySql, "only MySQL has an unsigned 64-bit column");
    typed(
        &app,
        "serial",
        &[
            "18446744073709551615",
            "18446744073709551614",
            "9223372036854775808",
            "9223372036854775807",
            "18446744073709551614",
            "NULL",
        ],
    )
    .await;
    let token = fx::admin(&app).await;
    for sort in ["serial", "-serial"] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(&app, &token, "serial_items", &query).await;
        assert_eq!(whole.len(), 6, "{sort}");
        for per_page in [1, 2] {
            let chain = fx::chain(&app, &token, "serial_items", &format!("{query}&per_page={per_page}")).await;
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
        }
    }
}

/// An enum sort, every page as by offset. MySQL's `ENUM` sorts by its declared order but compares
/// with a bound value by text, so a bound there would skip rows: its pages go on by number.
#[laravel::test(app = app)]
async fn an_enum_sort_reads_every_row(app: Application) {
    typed(
        &app,
        "tone",
        &["'mild'", "'warm'", "'cold'", "'warm'", "'mild'", "NULL", "'cold'"],
    )
    .await;
    let token = fx::admin(&app).await;
    let mysql = common::driver() == laravel::db::Driver::MySql;
    // Read as the enum and as plain text: the column's storage decides, not the model's type.
    for resource in ["tone_items", "tone_texts"] {
        for sort in ["tone", "-tone"] {
            let query = format!("count=false&sort={sort}");
            let whole = fx::whole(&app, &token, resource, &query).await;
            assert_eq!(whole.len(), 7, "{resource} {sort}");
            for per_page in [1, 2, 3] {
                let chain = fx::client_chain(&app, &token, resource, &format!("{query}&per_page={per_page}")).await;
                assert_eq!(chain.ids(), whole, "{resource} {sort} per_page={per_page}");
                assert_eq!(
                    chain.by_cursor == 0,
                    mysql,
                    "{resource} {sort} per_page={per_page}: cursors where they hold"
                );
            }
        }
    }
}

/// A JSON column whose values are strings, which the model reads as text: the database compares
/// the stored JSON (quoted text on SQLite, a JSON type elsewhere), so its pages go on by number.
#[laravel::test(app = app)]
async fn a_json_string_sort_pages_by_number(app: Application) {
    typed(&app, "note", &[r#"'"b"'"#, r#"'"a"'"#, r#"'"c"'"#]).await;
    let token = fx::admin(&app).await;
    for sort in ["note", "-note"] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(&app, &token, "note_items", &query).await;
        assert_eq!(whole.len(), 3, "{sort}");
        let chain = fx::client_chain(&app, &token, "note_items", &format!("{query}&per_page=1")).await;
        assert_eq!(chain.ids(), whole, "{sort}");
        assert_eq!(chain.by_cursor, 0, "{sort}: no cursor over JSON");
    }
}

/// An app on `url` with the test panel and one application key, so its cursors open in another
/// such app, its connection binding times with `precision` digits.
fn on(url: &str, precision: Option<u8>) -> Application {
    common::configure_on(fx::panel(), url)
        .with_config(move |config, _| {
            config.app.key = Some("base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned());
            if let Some(precision) = precision {
                let database = config.section_mut::<laravel::config::database::Database>();
                for connection in database.connections.values_mut() {
                    connection.time_precision = precision;
                }
            }
        })
        .create()
}

/// Closes `app`'s pool, so the scratch database can go.
async fn close(app: Application) {
    let closed: laravel::Result<()> = app
        .scope(async || {
            laravel::db::default_connection()?.close().await;
            Ok(())
        })
        .await;
    drop(closed);
}

/// A scratch database with the test tables and three items labelled `b`, `a` and `c`, the app
/// that made it, an admin's token and the URL of the second page by `label`, by its cursor.
async fn minted() -> (common::scratch::Scratch, Application, String, String) {
    let scratch = common::scratch();
    let app = on(scratch.url(), None);
    app.command("migrate").await.assert_successful();
    fx::statement(
        &app,
        "INSERT INTO m61_items (label, stamped_at) VALUES ('b', '2026-01-01 00:00:00'), \
         ('a', '2026-01-01 00:00:00'), ('c', '2026-01-01 00:00:00')"
            .to_owned(),
    )
    .await;
    let token = fx::admin(&app).await;
    let path = "/resources/items?count=false&sort=label&per_page=1";
    let first = fx::get(&app, &token, path).await;
    let cursor = first["next_cursor"].as_str().expect("a cursor");
    let url = format!("{}{path}&cursor={cursor}", fx::API);
    (scratch, app, token, url)
}

/// A cursor minted before the connection's time precision changed is refused as a cursor, which
/// a client answers by starting over: the same precision still opens it.
#[laravel::test]
async fn a_cursor_from_before_a_precision_change_is_refused() {
    let (scratch, app, token, url) = minted().await;
    let same = on(scratch.url(), None);
    same.get(&url).token(&token).await.assert_ok();
    close(same).await;
    let coarse = on(scratch.url(), Some(0));
    fx::refused(&coarse.get(&url).token(&token).await, fx::INVALID);
    close(coarse).await;
    scratch.drop(app).await;
}

/// A cursor minted before a column became an `ENUM` (sorted by its declared order) is refused as
/// a cursor once the store reads the column's new type.
#[laravel::test]
async fn a_cursor_from_before_a_column_became_an_enum_is_refused() {
    crate::only_on!(MySql, "only MySQL's enum sorts by its declared order here");
    let (scratch, app, token, url) = minted().await;
    fx::statement(
        &app,
        "ALTER TABLE m61_items MODIFY label ENUM('c', 'b', 'a') NOT NULL".to_owned(),
    )
    .await;
    let later = on(scratch.url(), None);
    fx::refused(&later.get(&url).token(&token).await, fx::INVALID);
    close(later).await;
    scratch.drop(app).await;
}

/// A cursor minted on a `NULL` of a text column is refused once the column became an `ENUM`: its
/// bound binds no value, but the column no longer sorts as a comparison reads it.
#[laravel::test]
async fn a_null_bound_from_before_a_column_became_an_enum_is_refused() {
    crate::only_on!(MySql, "only MySQL's enum sorts by its declared order here");
    let scratch = common::scratch();
    let app = on(scratch.url(), None);
    app.command("migrate").await.assert_successful();
    for sql in [
        "ALTER TABLE m61_items MODIFY tone VARCHAR(10) NULL",
        "INSERT INTO m61_items (label, stamped_at, tone) VALUES ('x', '2026-01-01 00:00:00', NULL), \
         ('x', '2026-01-01 00:00:00', 'warm'), ('x', '2026-01-01 00:00:00', 'cold')",
    ] {
        fx::statement(&app, sql.to_owned()).await;
    }
    let token = fx::admin(&app).await;
    let path = "/resources/tone_texts?count=false&sort=tone&per_page=1";
    let first = fx::get(&app, &token, path).await;
    assert!(first["data"][0]["tone"].is_null(), "the page ends on a NULL: {first}");
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    fx::statement(
        &app,
        "ALTER TABLE m61_items MODIFY tone ENUM('warm', 'cold', 'mild') NULL".to_owned(),
    )
    .await;
    let later = on(scratch.url(), None);
    let url = format!("{}{path}&cursor={cursor}", fx::API);
    fx::refused(&later.get(&url).token(&token).await, fx::INVALID);
    close(later).await;
    scratch.drop(app).await;
}
