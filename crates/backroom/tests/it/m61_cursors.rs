//! Sealed, bound list cursors through the kernel and HTTP: chaining, the binding, the refusals and
//! their order, eligibility, and the readers that ignore a cursor.

use std::sync::atomic::Ordering;

use crate::common;
use crate::m61_fixtures::{self as fx, ProbeState, Probed};

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::db::Values;
use laravel::testing::prelude::*;
use serde_json::Value;

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// On MySQL, the test panel with a second connection, `other`, to a scratch database whose
/// `m61_items.tone` is text, holding three rows.
fn two_databases() -> Application {
    let builder = common::configure_with(fx::panel());
    if common::driver() != laravel::db::Driver::MySql {
        return builder.create();
    }
    let other = common::scratch()
        .with_sql(vec![
            "CREATE TABLE m61_items (id BIGINT AUTO_INCREMENT PRIMARY KEY, label VARCHAR(255) NOT NULL, \
             tone VARCHAR(10) NULL)"
                .to_owned(),
            "INSERT INTO m61_items (label, tone) VALUES ('x', 'mild'), ('x', 'warm'), ('x', 'cold')".to_owned(),
        ])
        .leave();
    builder
        .with_config(move |config, _| {
            config
                .database
                .add_connection("other", laravel::config::database::ConnectionConfig::new(other.clone()));
        })
        .create()
}

fn admin_actor() -> Actor {
    Actor::human("user:admin").roles(["admin"])
}

/// A request for `per_page` rows by `sort`, without a count.
fn request(sort: &str, per_page: u64, cursor: Option<String>) -> ListRequest {
    let mut request = ListRequest::default();
    request.sort = Some(sort.to_owned()).filter(|sort| !sort.is_empty());
    request.per_page = Some(per_page);
    request.count = Some(false);
    request.cursor = cursor;
    request
}

fn page_ids(rows: &[Value]) -> Vec<i64> {
    rows.iter().map(|row| row["id"].as_i64().expect("an id")).collect()
}

/// `enforce::list` hands its cursor on the page, and `ResourceHandle::list` on the reply; both
/// chain through the offset order, numbering the pages 1, 2, 3.
#[laravel::test(app = app)]
async fn the_kernel_and_the_handle_chain_by_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let whole = fx::whole(&app, &token, "items", "count=false&sort=-rank").await;
    let (direct, handled) = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let ctx = rt.context(admin_actor(), Surface::Api, "t");
            let mut direct = (Vec::new(), Vec::new());
            let mut cursor = None;
            loop {
                let page = enforce::list(&rt, &ctx, "items", request("-rank", 4, cursor.take())).await?;
                // The cursor carries the bounds; the reply doesn't.
                assert!(page.page.bounds.is_empty(), "the kernel's reply carries no bounds");
                direct.0.extend(page_ids(&page.page.data));
                direct.1.push(page.page.page);
                match page.next_cursor {
                    Some(next) => cursor = Some(next),
                    None => {
                        assert!(!page.has_more);
                        break;
                    }
                }
            }
            let acting = rt.acting_as(admin_actor());
            let mut handled = (Vec::new(), Vec::new());
            loop {
                let reply = acting
                    .resource("items")
                    .list(request("-rank", 4, cursor.take()))
                    .await?;
                assert!(
                    reply.page.page.bounds.is_empty(),
                    "the handle's reply carries no bounds"
                );
                handled.0.extend(page_ids(&reply.page.page.data));
                handled.1.push(reply.page.page.page);
                match reply.next_cursor {
                    Some(next) => cursor = Some(next),
                    None => break,
                }
            }
            Ok::<_, BackroomError>((direct, handled))
        })
        .await
        .expect("listed");
    assert_eq!(direct.0, whole);
    assert_eq!(direct.1, [1, 2, 3, 4]);
    assert_eq!(handled, direct);
}

/// A view pages by cursor in its own membership and its own default sort.
#[laravel::test(app = app)]
async fn a_view_pages_by_cursor_in_its_own_order(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    for view in ["ranked", "red"] {
        let whole = fx::whole(&app, &token, "shaped_items", &format!("count=false&view={view}")).await;
        assert!(whole.len() >= 3, "{view}: {whole:?}");
        for per_page in [1, 2, 3] {
            let chain = fx::chain(
                &app,
                &token,
                "shaped_items",
                &format!("count=false&view={view}&per_page={per_page}"),
            )
            .await;
            assert_eq!(chain.ids(), whole, "{view} per_page={per_page}");
        }
    }
    // The view's own sort: by stamp, newest first, not the resource's default.
    let ranked = fx::get(
        &app,
        &token,
        "/resources/shaped_items?count=false&view=ranked&per_page=100",
    )
    .await;
    let stamps: Vec<&str> = ranked["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["stamped_at"].as_str().unwrap())
        .collect();
    assert!(stamps.windows(2).all(|pair| pair[0] >= pair[1]), "{stamps:?}");
}

/// The cursor of the first page of `/resources/{slug}?{query}`.
async fn first_cursor(app: &Application, token: &str, slug: &str, query: &str) -> String {
    let reply = fx::get(app, token, &format!("/resources/{slug}?{query}")).await;
    reply["next_cursor"].as_str().expect("a cursor").to_owned()
}

async fn send(app: &Application, token: &str, url: &str) -> laravel::testing::TestResponse {
    app.get(format!("{}{url}", fx::API)).token(token).await
}

/// A cursor works only for the list that minted it: another actor, filter, named-filter input,
/// sort, search, page size, view or resource answers `422` on `cursor`.
#[laravel::test(app = app)]
async fn a_cursor_is_bound_to_its_list(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let other = common::token(&app, "user:other", ActorKind::Human, &["admin"]).await;
    let base = "count=false&sort=rank&per_page=2";
    let cursor = first_cursor(&app, &token, "shaped_items", base).await;
    // The same list takes it.
    send(&app, &token, &format!("/resources/shaped_items?{base}&cursor={cursor}"))
        .await
        .assert_ok();
    for (who, url) in [
        (&other, format!("/resources/shaped_items?{base}&cursor={cursor}")),
        (
            &token,
            format!("/resources/shaped_items?{base}&filter[stamped_at][gte]=2026-01-01&cursor={cursor}"),
        ),
        (
            &token,
            format!("/resources/shaped_items?count=false&sort=-rank&per_page=2&cursor={cursor}"),
        ),
        (
            &token,
            format!("/resources/shaped_items?count=false&sort=rank&per_page=3&cursor={cursor}"),
        ),
        (&token, format!("/resources/shaped_items?{base}&q=b&cursor={cursor}")),
        (
            &token,
            format!("/resources/shaped_items?{base}&view=red&cursor={cursor}"),
        ),
        (&token, format!("/resources/items?{base}&cursor={cursor}")),
    ] {
        fx::refused(&send(&app, who, &url).await, fx::INVALID);
    }
    // An opaque named filter's clause reads the same for every input: its input binds it.
    let red = "count=false&sort=rank&per_page=1&filter[tint]=red";
    let cursor = first_cursor(&app, &token, "shaped_items", red).await;
    send(&app, &token, &format!("/resources/shaped_items?{red}&cursor={cursor}"))
        .await
        .assert_ok();
    let blue = "count=false&sort=rank&per_page=1&filter[tint]=blue";
    fx::refused(
        &send(&app, &token, &format!("/resources/shaped_items?{blue}&cursor={cursor}")).await,
        fx::INVALID,
    );
    // A changed byte anywhere.
    let bytes = cursor.as_bytes();
    for at in [0, 1, 100, 384, 385] {
        let mut changed = bytes.to_vec();
        changed[at] = if changed[at] == b'A' { b'B' } else { b'A' };
        let changed = String::from_utf8(changed).unwrap();
        fx::refused(
            &send(&app, &token, &format!("/resources/shaped_items?{red}&cursor={changed}")).await,
            fx::INVALID,
        );
    }
}

/// `cursor` with `page` is refused whatever `page` holds and in either order, before the page's
/// own value is read; a token of the wrong length or content is refused as invalid.
#[laravel::test(app = app)]
async fn cursor_parameters_are_strict(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let base = "count=false&per_page=2";
    let cursor = first_cursor(&app, &token, "items", base).await;
    for page in ["1", "0", "abc", "", "2"] {
        for url in [
            format!("/resources/items?{base}&page={page}&cursor={cursor}"),
            format!("/resources/items?{base}&cursor={cursor}&page={page}"),
        ] {
            fx::refused(&send(&app, &token, &url).await, fx::WITH_PAGE);
        }
    }
    let changed = format!("{}{}", &cursor[..385], if cursor.ends_with('A') { 'B' } else { 'A' });
    for bad in [
        String::new(),
        cursor[..385].to_owned(),
        changed,
        format!("{cursor}A"),
        "A".repeat(1024),
        "A".repeat(1025),
        "%FF".repeat(386),
    ] {
        fx::refused(
            &send(&app, &token, &format!("/resources/items?{base}&cursor={bad}")).await,
            fx::INVALID,
        );
    }
}

/// A list that can't continue from a cursor never hands one out and refuses one with `422`, not
/// `403`: grouped, a relation-derived or title sort, a JSON path, a computed sort, a field sorted
/// by other columns, a key sorted by other columns. A static view with an opaque clause and an
/// opaque named filter stay eligible.
#[laravel::test(app = app)]
async fn ineligible_lists_neither_give_nor_take_cursors(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let cursor = first_cursor(&app, &token, "shaped_items", "count=false&per_page=2").await;
    for (slug, query) in [
        ("shaped_items", "group_by=stamped_at:day"),
        ("shaped_items", "sort=vendor_name"),
        ("shaped_items", "sort=vendor_id"),
        ("shaped_items", "sort=color"),
        ("shaped_items", "sort=shout"),
        ("shaped_items", "sort=label"),
        ("keyed_items", "sort=id"),
        ("keyed_items", "sort=-id"),
    ] {
        let url = format!("/resources/{slug}?count=false&per_page=2&{query}");
        let reply = fx::get(&app, &token, &url).await;
        assert_eq!(reply["has_more"], true, "{url}: {reply}");
        assert!(reply.get("next_cursor").is_none(), "{url}: {reply}");
        fx::refused(
            &send(&app, &token, &format!("{url}&cursor={cursor}")).await,
            fx::UNAVAILABLE,
        );
    }
    for query in ["view=red&per_page=1", "filter[tint]=blue&per_page=2"] {
        let reply = fx::get(&app, &token, &format!("/resources/shaped_items?count=false&{query}")).await;
        assert!(reply["next_cursor"].is_string(), "{query}: {reply}");
    }
}

/// Every cursor is the same length whatever it holds, two cursors for one row differ, and a page
/// whose last row doesn't fit the block has none: exactly 254 bytes of payload fit, 255 don't.
#[laravel::test(app = app)]
async fn cursors_have_one_length_and_a_payload_limit(app: Application) {
    let token = fx::admin(&app).await;
    app.scope(async || {
        common::insert_rows(
            "m61_items",
            ["aa", "ab", "ac"]
                .into_iter()
                .map(|label| {
                    let stamp: laravel::time::Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
                    Values::new().set("label", label.to_owned()).set("stamped_at", stamp)
                })
                .collect(),
        )
        .await
    })
    .await
    .expect("rows");
    let rows = fx::get(&app, &token, "/resources/items?count=false&sort=id&per_page=100").await;
    let middle = rows["data"][1]["id"].as_i64().unwrap();
    // `{"k":<id>,"p":2,"v":"<label>"}` is 19 bytes and the id's digits besides the label.
    let room = 254 - 19 - middle.to_string().len();
    let page = "/resources/items?count=false&sort=label&per_page=2";
    let mut lengths = Vec::new();
    for length in [2, 100, room] {
        relabel(&app, middle, length).await;
        let one = fx::get(&app, &token, page).await;
        let two = fx::get(&app, &token, page).await;
        assert_eq!(one["data"][1]["id"], middle, "{one}");
        let (one, two) = (
            one["next_cursor"].as_str().unwrap(),
            two["next_cursor"].as_str().unwrap(),
        );
        assert_ne!(one, two, "salted");
        lengths.push(one.len());
        // And it reads the page after.
        let next = fx::get(&app, &token, &format!("{page}&cursor={one}")).await;
        assert_eq!(next["data"].as_array().unwrap().len(), 1, "{next}");
    }
    assert_eq!(lengths, [386, 386, 386]);
    relabel(&app, middle, room + 1).await;
    let over = fx::get(&app, &token, page).await;
    assert_eq!(over["has_more"], true, "{over}");
    assert!(over.get("next_cursor").is_none(), "{over}");
}

/// Gives row `id` a label of `length` bytes that sorts between `ab` and `ac`.
async fn relabel(app: &Application, id: i64, length: usize) {
    let label = format!("ab{}", "b".repeat(length - 2));
    app.scope(async move || {
        laravel::db::table("m61_items")
            .filter(laravel::db::col("id").eq(id))
            .update(Values::new().set("label", label))
            .await
    })
    .await
    .expect("relabelled");
}

/// Rows inserted ahead of the reader don't shift the next page: offset paging repeats a row, the
/// cursor doesn't.
#[laravel::test(app = app)]
async fn rows_inserted_ahead_dont_shift_the_next_page(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let first = fx::get(&app, &token, "/resources/items?count=false&per_page=5").await;
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let seen = fx::ids(&first);
    app.scope(async || {
        let stamp: laravel::time::Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        common::insert_rows(
            "m61_items",
            vec![Values::new().set("label", "new".to_owned()).set("stamped_at", stamp)],
        )
        .await
    })
    .await
    .expect("inserted");
    let by_offset = fx::ids(&fx::get(&app, &token, "/resources/items?count=false&per_page=5&page=2").await);
    let by_cursor = fx::ids(
        &fx::get(
            &app,
            &token,
            &format!("/resources/items?count=false&per_page=5&cursor={cursor}"),
        )
        .await,
    );
    assert!(
        by_offset.iter().any(|id| seen.contains(id)),
        "offset paging shifted: {by_offset:?}"
    );
    assert!(by_cursor.iter().all(|id| !seen.contains(id)), "{by_cursor:?}");
    assert!(by_cursor.iter().all(|id| id < seen.last().unwrap()), "{by_cursor:?}");
}

/// A cursor carries no permission: once its actor can't list, it gets the list's own `403`.
#[laravel::test(app = app)]
async fn a_cursor_grants_nothing(app: Application) {
    fx::seed(&app).await;
    let token = common::token(&app, "user:temp", ActorKind::Human, &["admin"]).await;
    let cursor = first_cursor(&app, &token, "items", "count=false&per_page=2").await;
    common::register_token_user_in(&app, "user:temp", &["nobody"]).await;
    send(
        &app,
        &token,
        &format!("/resources/items?count=false&per_page=2&cursor={cursor}"),
    )
    .await
    .assert_status(403);
}

/// Counts, view counts and exports read the list's query but ignore a cursor, and a `page` beside
/// it, malformed or not.
#[laravel::test(app = app)]
async fn other_readers_ignore_a_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let cursor = first_cursor(&app, &token, "shaped_items", "count=false&per_page=2").await;
    for path in ["count", "views", "export?format=jsonl"] {
        let joiner = if path.contains('?') { '&' } else { '?' };
        for extra in [
            format!("cursor={cursor}"),
            format!("cursor={cursor}&page=abc"),
            "cursor=junk&page=".to_owned(),
        ] {
            send(&app, &token, &format!("/resources/shaped_items/{path}{joiner}{extra}"))
                .await
                .assert_ok();
        }
    }
    let count = send(&app, &token, &format!("/resources/shaped_items/count?cursor={cursor}")).await;
    assert_eq!(count.json()["total"], 14, "{}", count.json());
}

static COUNTED: ProbeState = ProbeState::new();
static PLACED: ProbeState = ProbeState::new();
static BOOLEAN: ProbeState = ProbeState::new();
static OPTED_OUT: ProbeState = ProbeState::new();
static WRAPPED: ProbeState = ProbeState::new();
static EXACT: ProbeState = ProbeState::new();

fn probed_app() -> Application {
    BOOLEAN.damage.store(2, Ordering::SeqCst);
    OPTED_OUT.null_ok.store(false, Ordering::SeqCst);
    WRAPPED.form.store(1, Ordering::SeqCst);
    EXACT.form.store(1, Ordering::SeqCst);
    EXACT.exact.store(true, Ordering::SeqCst);
    // `rank` declared non-nullable over a column that holds `NULL`s, on a store that can't bound
    // by one.
    let mut opted_out = Probed::new("opted_out", &OPTED_OUT);
    for field in &mut opted_out.fields {
        if field.name == "rank" {
            field.nullable = false;
        }
    }
    common::configure_with(
        common::panel()
            .resource(Probed::new("counted", &COUNTED))
            .resource(Probed::new("placed", &PLACED))
            .resource(Probed::new("boolean", &BOOLEAN))
            .resource(opted_out)
            .resource(Probed::new("wrapped", &WRAPPED))
            .resource(Probed::new("exact", &EXACT)),
    )
    .create()
}

/// An export sorted by a column the schema calls non-nullable, from a store that can't bound by a
/// `NULL`, reads offset chunks: every row of a list longer than one chunk, `NULL`s included.
#[laravel::test(app = probed_app)]
async fn an_export_from_a_store_without_null_bounds_reads_every_row(app: Application) {
    app.scope(async move || {
        common::insert_rows(
            "m61_items",
            (0..600_i64)
                .map(|n| {
                    let stamp: laravel::time::Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
                    // `NULL`s past one chunk, so the chunk's last row holds one either way they sort.
                    Values::new()
                        .set("label", format!("row {n}"))
                        .set("rank", (n >= 550).then_some(n % 7))
                        .set("stamped_at", stamp)
                })
                .collect(),
        )
        .await
    })
    .await
    .expect("seed");
    let token = fx::admin(&app).await;
    let response = send(&app, &token, "/resources/opted_out/export?format=jsonl&sort=rank").await;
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

/// A store over the model store that gives no bounds of its own and doesn't say its listed values
/// bound exactly gets no cursors: a listed timestamp isn't the text SQLite stores and compares
/// (`2026-01-01 01:00:00`). Its list goes on by page number, every row once.
#[laravel::test(app = probed_app)]
async fn a_store_without_exact_bounds_pages_by_number(app: Application) {
    let stamps = ["01:00", "02:00", "02:00", "03:00", "04:00"].map(str::to_owned);
    fx::stamped(&app, &stamps).await;
    let token = fx::admin(&app).await;
    for sort in ["stamped_at", "-stamped_at"] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(&app, &token, "wrapped", &query).await;
        assert_eq!(whole.len(), stamps.len(), "{sort}");
        for per_page in [1, 2] {
            let chain = fx::client_chain(&app, &token, "wrapped", &format!("{query}&per_page={per_page}")).await;
            assert_eq!(chain.by_cursor, 0, "{sort} per_page={per_page}: no cursor");
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
        }
    }
}

/// A store that says its listed values bound exactly pages by cursor over them.
#[laravel::test(app = probed_app)]
async fn a_store_with_exact_listed_values_pages_by_them(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    for sort in ["rank", "-rank", "label"] {
        let query = format!("count=false&sort={sort}");
        let whole = fx::whole(&app, &token, "exact", &query).await;
        for per_page in [1, 3] {
            let chain = fx::chain(&app, &token, "exact", &format!("{query}&per_page={per_page}")).await;
            assert!(chain.by_cursor > 0, "{sort} per_page={per_page}");
            assert_eq!(chain.ids(), whole, "{sort} per_page={per_page}");
        }
    }
}

/// No refusal reaches the store.
#[laravel::test(app = probed_app)]
async fn a_refused_cursor_never_reads_the_store(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let base = "count=false&sort=rank&per_page=2";
    let cursor = first_cursor(&app, &token, "counted", base).await;
    let before = COUNTED.lists();
    for (url, message) in [
        (
            format!("/resources/counted?{base}&page=2&cursor={cursor}"),
            fx::WITH_PAGE,
        ),
        (
            format!("/resources/counted?{base}&cursor={}", &cursor[..385]),
            fx::INVALID,
        ),
        (
            format!("/resources/counted?count=false&sort=-rank&per_page=2&cursor={cursor}"),
            fx::INVALID,
        ),
    ] {
        fx::refused(&send(&app, &token, &url).await, message);
    }
    assert_eq!(COUNTED.lists(), before);
    send(&app, &token, &format!("/resources/counted?{base}&cursor={cursor}"))
        .await
        .assert_ok();
    assert_eq!(COUNTED.lists(), before + 1);
}

/// The placement the store says is in effect binds the cursor: one minted while it put `NULL`s
/// first is refused once it puts them last.
#[laravel::test(app = probed_app)]
async fn the_effective_placement_binds_the_cursor(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let base = "count=false&sort=rank&per_page=2";
    PLACED.placement.store(1, Ordering::SeqCst);
    let cursor = first_cursor(&app, &token, "placed", base).await;
    send(&app, &token, &format!("/resources/placed?{base}&cursor={cursor}"))
        .await
        .assert_ok();
    PLACED.placement.store(2, Ordering::SeqCst);
    fx::refused(
        &send(&app, &token, &format!("/resources/placed?{base}&cursor={cursor}")).await,
        fx::INVALID,
    );
}

/// A row whose key is a boolean can't be a bound.
#[laravel::test(app = probed_app)]
async fn a_boolean_key_mints_nothing(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let reply = fx::get(&app, &token, "/resources/boolean?count=false&per_page=2").await;
    assert_eq!(reply["has_more"], true, "{reply}");
    assert!(reply.get("next_cursor").is_none(), "{reply}");
}

const KEY: &str = "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// The same resource declaring a placement with the same effective order here.
fn declared_panel() -> BackroomPanel {
    let mut fields = backroom::model_resource::infer::<fx::Item>().expect("inferred").fields;
    let smallest = common::driver() != laravel::db::Driver::Postgres;
    for field in &mut fields {
        if field.name == "rank" {
            field.sortable = true;
            field.nulls = Some(if smallest {
                backroom::Nulls::First
            } else {
                backroom::Nulls::Last
            });
        }
    }
    common::panel().resource(Probed::plain("declared", fields))
}

fn native_panel() -> BackroomPanel {
    let mut fields = backroom::model_resource::infer::<fx::Item>().expect("inferred").fields;
    for field in &mut fields {
        if field.name == "rank" {
            field.sortable = true;
        }
    }
    common::panel().resource(Probed::plain("declared", fields))
}

fn declared_native_app() -> Application {
    common::configure_with(native_panel())
        .with_envs([("APP_KEY", KEY)])
        .create()
}

/// Declaring a placement ends the cursors minted before, even when the order stays the same (the
/// declaration and the effective placement are both bound): a cursor minted under the native
/// declaration, sent to the same resource declaring the same order, is refused.
#[laravel::test(app = declared_native_app)]
async fn a_changed_declaration_ends_the_cursor(app: Application) {
    fx::seed(&app).await;
    let request = || request("rank", 2, None);
    let cursor = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let ctx = rt.context(admin_actor(), Surface::Api, "t");
            let page = enforce::list(&rt, &ctx, "declared", request()).await?;
            // The same app takes it back.
            let mut again = request();
            again.cursor.clone_from(&page.next_cursor);
            enforce::list(&rt, &ctx, "declared", again).await?;
            Ok::<_, BackroomError>(page.next_cursor.expect("a cursor"))
        })
        .await
        .expect("listed");
    // Another application with the same key, whose resource declares the same order. It refuses
    // before reading anything, so it needs no rows of its own.
    let declared = common::configure_with(declared_panel())
        .with_envs([("APP_KEY", KEY)])
        .create();
    let refused = declared
        .scope(async move || {
            let rt = backroom::panel().await?;
            let ctx = rt.context(admin_actor(), Surface::Api, "t");
            let mut sent = request();
            sent.cursor = Some(cursor);
            Ok::<_, BackroomError>(enforce::list(&rt, &ctx, "declared", sent).await)
        })
        .await
        .expect("scoped");
    let Err(BackroomError::Validation { fields, .. }) = refused else {
        panic!("not refused: {refused:?}");
    };
    assert_eq!(
        common::english(&serde_json::json!(fields["cursor"])),
        serde_json::json!([fx::INVALID])
    );
}

fn keyless_app() -> Application {
    common::configure_with(fx::panel())
        .with_envs([("APP_KEY", "")])
        .create()
}

/// Without an application key nothing mints a cursor, and one sent is refused; nothing fails.
#[laravel::test(app = keyless_app)]
async fn without_an_app_key_lists_page_by_offset(app: Application) {
    fx::seed(&app).await;
    let token = fx::admin(&app).await;
    let reply = fx::get(&app, &token, "/resources/items?count=false&per_page=2").await;
    assert_eq!(reply["has_more"], true);
    assert!(reply.get("next_cursor").is_none(), "{reply}");
    fx::refused(
        &send(
            &app,
            &token,
            &format!("/resources/items?count=false&per_page=2&cursor={}", "A".repeat(386)),
        )
        .await,
        fx::UNAVAILABLE,
    );
}

/// A store reads which of its columns sort by their declared order once per database: listed
/// through a database whose `tone` is text, then through the test database, whose `tone` is an
/// `ENUM`, the second still goes on by page number.
#[laravel::test(app = two_databases)]
async fn the_enum_catalog_is_read_per_database(app: Application) {
    crate::only_on!(MySql, "only MySQL's enum sorts by its declared order here");
    fx::statement(
        &app,
        "INSERT INTO m61_items (label, stamped_at, tone) VALUES ('x', '2026-01-01 00:00:00', 'mild'), \
         ('x', '2026-01-01 00:00:00', 'warm'), ('x', '2026-01-01 00:00:00', 'cold')"
            .to_owned(),
    )
    .await;
    let (text, enumerated) = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let ctx = rt.context(admin_actor(), Surface::Api, "t");
            // Boxed: the list's future is too large for a test thread's stack inside another.
            let text = laravel::db::using_connection(
                "other",
                Box::pin(enforce::list(&rt, &ctx, "tone_texts", request("tone", 1, None))),
            )
            .await?;
            let enumerated = Box::pin(enforce::list(&rt, &ctx, "tone_texts", request("tone", 1, None))).await?;
            Ok::<_, BackroomError>((text, enumerated))
        })
        .await
        .expect("listed");
    assert!(text.has_more && text.next_cursor.is_some(), "a text column bounds");
    assert!(
        enumerated.has_more && enumerated.next_cursor.is_none(),
        "an ENUM column pages by number"
    );
}
