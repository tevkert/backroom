//! Null-aware keyset predicates: paging a list by its cursors returns exactly the offset order,
//! through ties and `NULL`s, for every sort, direction, placement and page size.

use crate::common;
use crate::m61_fixtures::{self as fx, ProbeState, Probed};

use laravel::testing::prelude::*;

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// Every sort × direction × placement × page size: the cursor chain's pages are the offset pages
/// (full until the last), numbered 1, 2, 3, ….
#[laravel::test(app = app)]
async fn cursor_pages_are_the_offset_pages(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    for slug in ["items", "first_items", "last_items"] {
        for sort in [
            "",
            "id",
            "-id",
            "rank",
            "-rank",
            "label",
            "-label",
            "stamped_at",
            "-stamped_at",
        ] {
            let query = if sort.is_empty() {
                "count=false".to_owned()
            } else {
                format!("count=false&sort={sort}")
            };
            let whole = fx::whole(&app, &token, slug, &query).await;
            assert_eq!(whole.len(), 14, "{slug} {sort}");
            for per_page in [1_usize, 2, 3, 7] {
                let chain = fx::chain(&app, &token, slug, &format!("{query}&per_page={per_page}")).await;
                let context = format!("{slug} sort={sort} per_page={per_page}");
                assert_eq!(chain.ids(), whole, "{context}");
                let pages = whole.len().div_ceil(per_page);
                assert_eq!(chain.numbers, (1..=pages as u64).collect::<Vec<_>>(), "{context}");
                for (n, page) in chain.pages.iter().enumerate() {
                    let offset = fx::ids(
                        &fx::get(
                            &app,
                            &token,
                            &format!("/resources/{slug}?{query}&per_page={per_page}&page={}", n + 1),
                        )
                        .await,
                    );
                    assert_eq!(page, &offset, "{context} page {}", n + 1);
                }
            }
        }
    }
}

/// A resource that declares `rank` as not accepting `null` input still pages through the `NULL`s
/// its column holds: the input setting doesn't drop the predicate's `NULL` arm.
#[laravel::test(app = app)]
async fn a_non_nullable_declaration_still_pages_through_nulls(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    for sort in ["rank", "-rank"] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(&app, &token, "strict_items", &query).await;
        assert_eq!(whole.len(), 14);
        for per_page in [1, 2, 3] {
            let chain = fx::chain(&app, &token, "strict_items", &format!("{query}&per_page={per_page}")).await;
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
        }
    }
}

fn reused_app() -> Application {
    let claimed = backroom::model_resource::infer::<fx::Claimed>()
        .expect("inferred")
        .fields;
    // `Claimed`'s non-`Option` `rank`, reused as is over the items' nullable `rank`.
    let mut reused = backroom::model_resource::infer::<fx::Item>().expect("inferred").fields;
    reused.retain(|field| field.name != "rank");
    let mut rank = claimed.iter().find(|field| field.name == "rank").expect("rank").clone();
    rank.sortable = true;
    reused.push(rank.clone());
    // And renamed over the items' nullable `alt_rank`.
    let mut renamed = backroom::model_resource::infer::<fx::Item>().expect("inferred").fields;
    renamed.retain(|field| field.name != "alt_rank");
    let mut alt = rank;
    alt.name = "alt_rank".to_owned();
    renamed.push(alt);
    common::configure_with(
        common::panel()
            .resource(Probed::plain("reused", reused))
            .resource(Probed::plain("renamed", renamed)),
    )
    .create()
}

/// A field reused from a model whose Rust type says the column can't be `NULL`, on a hand-built
/// store of a model whose column can, carries no such guarantee: its list pages through the nulls.
#[laravel::test(app = reused_app)]
async fn a_reused_field_carries_no_storage_guarantee(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    for (slug, column) in [("reused", "rank"), ("renamed", "alt_rank")] {
        for sort in [column.to_owned(), format!("-{column}")] {
            let query = format!("count=false&sort={sort}");
            let whole = fx::whole(&app, &token, slug, &query).await;
            assert_eq!(whole.len(), 14, "{slug}");
            for per_page in [1, 2, 3] {
                let chain = fx::chain(&app, &token, slug, &format!("{query}&per_page={per_page}")).await;
                assert_eq!(chain.ids(), whole, "{slug} {sort} per_page={per_page}");
            }
        }
    }
}

static REFUSING: ProbeState = ProbeState::new();
static SWITCHING: ProbeState = ProbeState::new();
static STRIPPED: ProbeState = ProbeState::new();

fn probed_app() -> Application {
    REFUSING.null_ok.store(false, std::sync::atomic::Ordering::SeqCst);
    STRIPPED.damage.store(1, std::sync::atomic::Ordering::SeqCst);
    common::configure_with(
        common::panel()
            .resource(Probed::new("refusing", &REFUSING))
            .resource(Probed::new("switching", &SWITCHING))
            .resource(Probed::new("stripped", &STRIPPED)),
    )
    .create()
}

/// A custom store that doesn't read `NULL` bounds is never handed one: a page that ends on a
/// `NULL` sort value has no cursor, and the list pages on by offset.
#[laravel::test(app = probed_app)]
async fn a_store_without_null_bounds_gets_no_null_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    // Ascending by rank with `NULL`s last on PostgreSQL and first elsewhere: one of these orders
    // ends a 2-row page on a `NULL` either way.
    let mut ended_on_null = 0;
    for sort in ["rank", "-rank"] {
        let whole = fx::whole(&app, &token, "refusing", &format!("count=false&sort={sort}")).await;
        let mut url = format!("/resources/refusing?count=false&sort={sort}&per_page=2");
        let mut seen = Vec::new();
        for page in 1..=7 {
            let reply = fx::get(&app, &token, &url).await;
            seen.extend(fx::ids(&reply));
            let last = reply["data"].as_array().unwrap().last().cloned().unwrap();
            if !reply["has_more"].as_bool().unwrap() {
                break;
            }
            match reply.get("next_cursor").and_then(|cursor| cursor.as_str()) {
                Some(cursor) => {
                    assert!(!last["rank"].is_null(), "a cursor at a NULL: {reply}");
                    url = format!("/resources/refusing?count=false&sort={sort}&per_page=2&cursor={cursor}");
                }
                None => {
                    assert!(last["rank"].is_null(), "no cursor at a value: {reply}");
                    ended_on_null += 1;
                    url = format!(
                        "/resources/refusing?count=false&sort={sort}&per_page=2&page={}",
                        page + 1
                    );
                }
            }
        }
        assert_eq!(seen, whole, "{sort}");
    }
    assert!(ended_on_null > 0, "no page ended on a NULL");
}

/// A `NULL` bound minted while the store read them is refused once it doesn't: the binding is the
/// same (same placement), so only that check can refuse it, and the store never sees it.
#[laravel::test(app = probed_app)]
async fn a_null_cursor_is_refused_once_the_store_stops_reading_them(app: Application) {
    use std::sync::atomic::Ordering;
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    SWITCHING.null_ok.store(true, Ordering::SeqCst);
    // One row a page, by rank, until a page ends on a `NULL` and has its cursor.
    let mut url = "/resources/switching?count=false&sort=rank&per_page=1".to_owned();
    let cursor = loop {
        let reply = fx::get(&app, &token, &url).await;
        let cursor = reply["next_cursor"].as_str().expect("a cursor").to_owned();
        if reply["data"][0]["rank"].is_null() {
            break cursor;
        }
        url = format!("/resources/switching?count=false&sort=rank&per_page=1&cursor={cursor}");
    };
    SWITCHING.null_ok.store(false, Ordering::SeqCst);
    let lists = SWITCHING.lists();
    let response = app
        .get(format!(
            "{}/resources/switching?count=false&sort=rank&per_page=1&cursor={cursor}",
            fx::API
        ))
        .token(&token)
        .await;
    fx::refused(&response, fx::INVALID);
    assert_eq!(SWITCHING.lists(), lists, "the store read a refused cursor");
    // The same cursor reads again once the store does.
    SWITCHING.null_ok.store(true, Ordering::SeqCst);
    fx::get(
        &app,
        &token,
        &format!("/resources/switching?count=false&sort=rank&per_page=1&cursor={cursor}"),
    )
    .await;
}

/// A row without the sort column at all (not a `NULL`) can't be a bound: no cursor.
#[laravel::test(app = probed_app)]
async fn a_row_without_the_sort_column_mints_nothing(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let reply = fx::get(&app, &token, "/resources/stripped?count=false&sort=rank&per_page=2").await;
    assert_eq!(reply["has_more"], true, "{reply}");
    assert!(reply.get("next_cursor").is_none(), "{reply}");
    // Sorted by the key, the same rows still mint one.
    let reply = fx::get(&app, &token, "/resources/stripped?count=false&per_page=2").await;
    assert!(reply["next_cursor"].is_string(), "{reply}");
}

/// The model store reports each driver's own placement for a field without one, and the declared
/// one otherwise.
#[laravel::test(app = app)]
async fn the_model_store_reports_the_effective_placement(app: Application) {
    let rt = app
        .scope(async || laravel::resolve::<backroom::PanelRegistry>().await)
        .await
        .expect("registry")
        .default_panel()
        .clone();
    let placement = |slug: &str, descending: bool| {
        let res = rt.resource(slug).expect("resource");
        let field = res.field("rank").expect("rank").clone();
        res.store().null_placement(&field, descending)
    };
    let smallest = common::driver() != laravel::db::Driver::Postgres;
    assert_eq!(placement("items", false), Some(smallest));
    assert_eq!(placement("items", true), Some(!smallest));
    for descending in [false, true] {
        assert_eq!(placement("first_items", descending), Some(true));
        assert_eq!(placement("last_items", descending), Some(false));
    }
}

/// A bound with a nulls' arm reads its two arms one after the other: SQLite and PostgreSQL would
/// scan the index for the `OR`, and a placement the database doesn't follow natively would sort.
/// Only MySQL and MariaDB under their own placement read it whole. Either way the page is the
/// offset page.
#[laravel::test(app = app)]
async fn a_bound_with_a_nulls_arm_reads_in_two_parts_where_the_index_needs_it(app: Application) {
    use std::sync::{Arc, Mutex};

    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let reads: Arc<Mutex<Vec<String>>> = Arc::default();
    {
        let reads = reads.clone();
        app.scope(async move || {
            laravel::db::listen(move |query| {
                let sql = query.sql.to_lowercase();
                if sql.starts_with("select") && sql.contains("m61_items") && sql.contains("order by") {
                    reads.lock().expect("reads").push(sql);
                }
            });
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("listen");
    }
    let splits = matches!(
        common::driver(),
        laravel::db::Driver::Sqlite | laravel::db::Driver::Postgres
    );
    for sort in ["rank", "-rank"] {
        let mut native = None;
        for slug in ["items", "first_items", "last_items"] {
            let query = format!("count=false&sort={sort}");
            let whole = fx::get(&app, &token, &format!("/resources/{slug}?{query}&per_page=100")).await;
            let ranks: Vec<bool> = whole["data"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["rank"].is_null())
                .collect();
            let nulls_first = ranks[0];
            let native = *native.get_or_insert(nulls_first);
            // Page 1 ends one row before the other kind starts, so page 2 crosses into it.
            let boundary = ranks.iter().position(|null| *null != nulls_first).expect("both kinds");
            let per_page = boundary - 1;
            let base = format!("/resources/{slug}?{query}&per_page={per_page}");
            let first = fx::get(&app, &token, &format!("{base}&page=1")).await;
            let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
            reads.lock().expect("reads").clear();
            let by_cursor = fx::get(&app, &token, &format!("{base}&cursor={cursor}")).await;
            let read = reads.lock().expect("reads").clone();
            let by_offset = fx::get(&app, &token, &format!("{base}&page=2")).await;
            let context = format!("{slug} sort={sort} per_page={per_page}");
            assert_eq!(fx::ids(&by_cursor), fx::ids(&by_offset), "{context}");
            assert_eq!(by_cursor["has_more"], by_offset["has_more"], "{context}");
            let expected = if splits || nulls_first != native { 2 } else { 1 };
            assert_eq!(read.len(), expected, "{context}: {read:?}");
            // Each read holds only `NULL`s or only values in `rank`, or the database places them
            // itself: no `IS NULL` order term keeps the index from giving the order.
            for sql in &read {
                let order = sql.rsplit_once("order by").expect("an order").1;
                assert!(!order.contains("is null"), "{context}: {sql}");
            }
        }
    }
}
