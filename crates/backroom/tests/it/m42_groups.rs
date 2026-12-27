//! List grouping: the grouped column orders the list first (empty values last, both ways), each
//! page carries its runs, and each run's count covers the whole list in one query, only when the
//! list's total is exact. The gate answers one refusal for every field it can't group by.

use crate::m42_fixtures::{self as fx, API};

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const LATE: &str = "2026-12-10T10:30:00Z";

fn at(text: &str) -> laravel::time::Timestamp {
    text.parse().expect("instant")
}

fn late() -> Application {
    fx::app_at(LATE)
}

/// 21 rows over three buyers and none, with titles that order differently from their keys.
async fn seed_buyers(app: &Application) -> Vec<i64> {
    let buyers = fx::buyers(app, &["Zed", "Amy", "Bob"]).await;
    let mut rows = Vec::new();
    for index in 0..21_usize {
        let title = format!("t{:02}", (index * 8) % 21);
        let row = fx::row(&title).set("paid", index % 2 == 0);
        rows.push(match index % 4 {
            3 => row,
            buyer => row.set("customer_id", buyers[buyer]),
        });
    }
    fx::purchases(app, rows).await;
    buyers
}

/// Every page of `query` with `per_page`, in order.
async fn walk(app: &Application, token: &str, query: &str, per_page: u64) -> Vec<Value> {
    let mut pages = Vec::new();
    for page in 1.. {
        let body = fx::get(
            app,
            token,
            &format!("/resources/purchases?{query}&per_page={per_page}&page={page}"),
        )
        .await;
        let more = body["has_more"] == true;
        pages.push(body);
        if !more {
            break;
        }
    }
    pages
}

fn rank(key: &Value) -> (u8, i64) {
    match key {
        Value::Null => (1, 0),
        key => (0, key.as_i64().expect("an integer key")),
    }
}

#[laravel::test(app = late)]
async fn groups_order_the_list_and_every_row_shows_once(app: Application) {
    seed_buyers(&app).await;
    // Rewriting the even rows moves them to the end of a PostgreSQL table, so rows a sort ties
    // on no longer come back in key order unless the key orders them.
    app.scope(async || {
        laravel::db::table("m42_orders")
            .filter(laravel::db::col("paid").eq(true))
            .update(laravel::db::Values::new().set("qty", 1_i64))
            .await
    })
    .await
    .expect("rewritten");
    let admin = fx::admin(&app).await;
    for (query, descending) in [
        ("group_by=customer_id&sort=title", false),
        ("group_by=customer_id&sort=-customer_id", true),
    ] {
        let pages = walk(&app, &admin, query, 4).await;
        let mut seen = Vec::new();
        let mut keys = Vec::new();
        for body in &pages {
            assert_eq!(body["groups"]["by"], "customer_id");
            assert_eq!(body["groups"]["descending"], descending, "{query}");
            let rows = body["data"].as_array().expect("rows");
            // The runs cover the page's rows, in order.
            let mut covered = 0;
            for group in body["groups"]["items"].as_array().expect("groups") {
                assert_eq!(group["from"], covered, "{body}");
                let len = group["len"].as_u64().expect("len");
                for row in &rows[covered as usize..(covered + len) as usize] {
                    assert_eq!(row["customer_id"], group["key"], "{body}");
                }
                covered += len;
            }
            assert_eq!(covered as usize, rows.len());
            for row in rows {
                seen.push(row["id"].as_i64().expect("id"));
                keys.push((
                    row["customer_id"].clone(),
                    row["title"].as_str().expect("title").to_owned(),
                ));
            }
        }
        let mut unique = seen.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 21, "{query}: each row once");
        assert_eq!(seen.len(), 21, "{query}: no row twice");
        // Keys in order, the empty group last either way; titles ascending within a group.
        for (at, pair) in keys.windows(2).enumerate() {
            let (a, b) = (rank(&pair[0].0), rank(&pair[1].0));
            if a.0 != b.0 {
                assert!(a.0 < b.0, "{query}: the empty group comes last: {pair:?}");
            } else if a.1 != b.1 {
                assert_eq!(a.1 > b.1, descending, "{query}: {pair:?}");
            } else if !descending {
                assert!(pair[0].1 < pair[1].1, "{query}: {pair:?}");
            } else {
                // Sorted by the grouped column itself: the key orders a group's rows, in the
                // sort's direction, as it breaks the same ties in the ungrouped list.
                assert!(seen[at] > seen[at + 1], "{query}: {pair:?}");
            }
        }
    }
}

#[laravel::test(app = late)]
async fn each_group_counts_the_whole_list(app: Application) {
    let buyers = seed_buyers(&app).await;
    let admin = fx::admin(&app).await;
    let pages = walk(&app, &admin, "group_by=customer_id", 4).await;
    let mut counts: std::collections::BTreeMap<String, Vec<Value>> = std::collections::BTreeMap::new();
    for body in &pages {
        for group in body["groups"]["items"].as_array().expect("groups") {
            counts
                .entry(group["key"].to_string())
                .or_default()
                .push(group["count"].clone());
        }
    }
    for buyer in &buyers {
        let expected = fx::get(
            &app,
            &admin,
            &format!("/resources/purchases/count?filter[customer_id][eq]={buyer}"),
        )
        .await["total"]
            .clone();
        let found = &counts[&buyer.to_string()];
        assert!(
            found.iter().all(|count| *count == expected),
            "{buyer}: {found:?} vs {expected}"
        );
    }
    let empty = fx::get(
        &app,
        &admin,
        "/resources/purchases/count?filter[customer_id][null]=true",
    )
    .await;
    assert!(
        counts["null"].iter().all(|count| *count == empty["total"]),
        "{counts:?}"
    );
    // A group spanning two pages has the same full count on both.
    assert!(counts.values().any(|found| found.len() > 1));
}

async fn grouped_statements(
    app: &Application,
    group_by: Option<&'static str>,
    count: bool,
) -> (usize, enforce::ListPage) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let (statements, page) = fx::statements(app, async move || {
        let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
        let mut request = ListRequest::default();
        request.per_page = Some(7);
        request.count = Some(count);
        request.group_by = group_by.map(str::to_owned);
        enforce::list(&runtime, &ctx, "purchases", request).await
    })
    .await;
    (statements, page.expect("listed"))
}

#[laravel::test(app = late)]
async fn a_grouped_page_costs_one_count_and_one_group_query(app: Application) {
    seed_buyers(&app).await;
    // The group query reads the summaries too: on SQLite an exact decimal sum reads rows.
    let group_query = if crate::common::driver() == laravel::db::Driver::Sqlite {
        2
    } else {
        1
    };
    for by in ["customer_id", "paid", "placed_on:month"] {
        let (plain, _) = grouped_statements(&app, None, false).await;
        let (grouped, page) = grouped_statements(&app, Some(by), false).await;
        assert!(page.groups.is_some());
        assert_eq!(grouped, plain + 1 + group_query, "{by}, count=false");
        let (plain, _) = grouped_statements(&app, None, true).await;
        let (grouped, _) = grouped_statements(&app, Some(by), true).await;
        assert_eq!(grouped, plain + group_query, "{by}, count=true");
    }
}

#[laravel::test(app = late)]
async fn counts_stay_inside_the_readers_scope(app: Application) {
    let buyers = fx::buyers(&app, &["One"]).await;
    assert_eq!(buyers[0], 1, "the scoped role reads buyer 1's purchases");
    fx::purchases(
        &app,
        vec![
            fx::row("mine paid").set("customer_id", 1_i64).set("paid", true),
            fx::row("mine unpaid").set("customer_id", 1_i64),
            fx::row("other paid").set("paid", true),
            fx::row("other paid 2").set("paid", true),
        ],
    )
    .await;
    let scoped = fx::scoped(&app).await;
    let body = fx::get(&app, &scoped, "/resources/purchases?group_by=paid").await;
    let counts: Vec<(Value, Value)> = body["groups"]["items"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| (group["key"].clone(), group["count"].clone()))
        .collect();
    assert_eq!(counts, [(json!(false), json!(1)), (json!(true), json!(1))], "{body}");
    // A search narrows them too.
    let body = fx::get(
        &app,
        &fx::admin(&app).await,
        "/resources/purchases?group_by=paid&q=other",
    )
    .await;
    assert_eq!(body["groups"]["items"][0]["count"], 2, "{body}");
}

#[laravel::test(app = late)]
async fn date_groups_bucket_on_the_panels_clock(app: Application) {
    // Midnight on Monday 7 December in Auckland is 11:00 UTC on Sunday the 6th; 1 December's is
    // 11:00 UTC on 30 November.
    fx::purchases(
        &app,
        vec![
            fx::row("sun late")
                .set("placed_at", at("2026-12-06T10:59:00Z"))
                .set("placed_on", "2026-11-30"),
            fx::row("mon early")
                .set("placed_at", at("2026-12-06T11:01:00Z"))
                .set("placed_on", "2026-12-01"),
            fx::row("nov late")
                .set("placed_at", at("2026-11-30T10:59:00Z"))
                .set("placed_on", "2026-12-07"),
            fx::row("dec early").set("placed_at", at("2026-11-30T11:01:00Z")),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    let runs = |body: &Value| -> Vec<(Value, Vec<String>, Value)> {
        let titles = fx::titles(body);
        body["groups"]["items"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|group| {
                let from = group["from"].as_u64().expect("from") as usize;
                let len = group["len"].as_u64().expect("len") as usize;
                (
                    group["key"].clone(),
                    titles[from..from + len].to_vec(),
                    group["count"].clone(),
                )
            })
            .collect()
    };
    let weeks = fx::get(
        &app,
        &admin,
        "/resources/purchases?group_by=placed_at:week&sort=placed_at",
    )
    .await;
    assert_eq!(
        runs(&weeks),
        [
            (
                json!("2026-11-30"),
                vec!["nov late".to_owned(), "dec early".to_owned(), "sun late".to_owned()],
                json!(3)
            ),
            (json!("2026-12-07"), vec!["mon early".to_owned()], json!(1)),
        ],
        "{weeks}"
    );
    let months = fx::get(
        &app,
        &admin,
        "/resources/purchases?group_by=placed_at:month&sort=placed_at",
    )
    .await;
    assert_eq!(
        runs(&months),
        [
            (json!("2026-11-01"), vec!["nov late".to_owned()], json!(1)),
            (
                json!("2026-12-01"),
                vec!["dec early".to_owned(), "sun late".to_owned(), "mon early".to_owned()],
                json!(3)
            ),
        ],
        "{months}"
    );
    // A date column groups by its own day; the empty group last with its count.
    let days = fx::get(&app, &admin, "/resources/purchases?group_by=placed_on:week&sort=title").await;
    assert_eq!(
        runs(&days),
        [
            // The group orders by the stored day itself, then by the sort.
            (
                json!("2026-11-30"),
                vec!["sun late".to_owned(), "mon early".to_owned()],
                json!(2)
            ),
            (json!("2026-12-07"), vec!["nov late".to_owned()], json!(1)),
            (Value::Null, vec!["dec early".to_owned()], json!(1)),
        ],
        "{days}"
    );
}

/// A page of groups can span centuries, with two clock changes in every year of them.
#[laravel::test(app = late)]
async fn date_groups_far_apart_keep_the_offset_of_their_day(app: Application) {
    // MySQL's TIMESTAMP ends in January 2038.
    let far = match crate::common::driver() {
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => 2037,
        _ => 2400,
    };
    // Midnight in Auckland is 12:00 UTC in July and 11:00 UTC in December.
    let mut rows = Vec::new();
    let mut days = Vec::new();
    for year in [1980, 2008, far] {
        for (utc, day) in [
            ("07-09T11:59:00Z", "07-09"),
            ("07-09T12:01:00Z", "07-10"),
            ("12-09T10:59:00Z", "12-09"),
            ("12-09T11:01:00Z", "12-10"),
        ] {
            rows.push(fx::row(&format!("{year}-{day}")).set("placed_at", at(&format!("{year}-{utc}"))));
            days.push(json!({ "key": format!("{year}-{day}"), "count": 1 }));
        }
    }
    fx::purchases(&app, rows).await;
    let admin = fx::admin(&app).await;
    let path = "/resources/purchases?group_by=placed_at:day&sort=placed_at&per_page=50";
    let body = fx::get(&app, &admin, path).await;
    let found: Vec<Value> = body["groups"]["items"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| json!({ "key": group["key"], "count": group["count"] }))
        .collect();
    assert_eq!(found, days, "{body}");
}

async fn refusal(app: &Application, token: &str, query: &str) -> (u16, String) {
    let response = app.get(format!("{API}/resources/purchases?{query}")).token(token).await;
    let mut body: Value = response.json();
    body["error"]["trace_id"] = Value::Null;
    (response.status().as_u16(), body.to_string())
}

#[laravel::test(app = late)]
async fn the_gate_answers_one_refusal_for_every_field_it_cant_group_by(app: Application) {
    let admin = fx::admin(&app).await;
    let member = fx::member(&app).await;
    let bot = fx::bot(&app).await;
    let (status, undeclared) = refusal(&app, &member, "group_by=title").await;
    assert_eq!(status, 403, "{undeclared}");
    assert!(undeclared.contains("You can't group by `title`."), "{undeclared}");
    let same = |name: &str| {
        undeclared
            .replace("`title`", &format!("`{name}`"))
            .replace("\"title\"", &format!("\"{name}\""))
    };
    // Unknown, unreadable (a role, an agent) and undeclared all answer alike (boot refuses an
    // unfilterable one).
    assert_eq!(refusal(&app, &member, "group_by=nope").await, (403, same("nope")));
    assert_eq!(
        refusal(&app, &member, "group_by=placed_local:day").await,
        (403, same("placed_local"))
    );
    assert_eq!(refusal(&app, &bot, "group_by=risk").await, (403, same("risk")));
    assert_eq!(refusal(&app, &member, "group_by=budget").await, (403, same("budget")));
    // Spelling and units are 422s.
    assert_eq!(refusal(&app, &admin, "group_by=status:year").await.0, 422);
    assert_eq!(refusal(&app, &admin, "group_by=placed_on").await.0, 422);
    assert_eq!(refusal(&app, &admin, "group_by=status:day").await.0, 422);
    // An empty value groups nothing.
    let body = fx::get(&app, &admin, "/resources/purchases?group_by=").await;
    assert!(body.get("groups").is_none());
    // Counts ignore it; a tab refuses it as any key it doesn't know.
    let counted = fx::get(&app, &admin, "/resources/purchases/count?group_by=nope").await;
    assert!(counted.get("total").is_some());
    let buyer = fx::buyers(&app, &["Ann"]).await[0];
    let tab = app
        .get(format!(
            "{API}/resources/buyers/records/{buyer}/tabs/purchases?group_by=status"
        ))
        .token(&admin)
        .await;
    tab.assert_status(422);
}

#[laravel::test(app = late)]
async fn an_actor_who_cant_list_learns_nothing_from_group_by(app: Application) {
    let nobody = crate::common::token(&app, "user:m42-nobody", ActorKind::Human, &[]).await;
    let asked = [
        "group_by=placed_on",
        "group_by=status:day",
        "group_by=nope",
        "group_by=a%20b",
        // Purchases don't soft-delete: the trash refusal would tell that.
        "trashed=only",
    ];
    // REST: the plain refusal of the list itself, whatever `group_by` says.
    let plain = refusal(&app, &nobody, "").await;
    assert_eq!(plain.0, 403, "{}", plain.1);
    assert!(plain.1.contains("This action is unauthorized."), "{}", plain.1);
    for query in asked {
        assert_eq!(refusal(&app, &nobody, query).await, plain, "{query}");
    }
    // MCP: the same answer with or without it.
    let agent = crate::common::token(&app, "agent:m42-nobody", ActorKind::Agent, &[]).await;
    let (app_ref, agent_ref) = (&app, &agent);
    let call = |arguments: Value| async move {
        let mut answer = crate::common::mcp_call(app_ref, agent_ref, "purchases_list", arguments).await;
        answer["error"]["trace_id"] = Value::Null;
        answer
    };
    let plain = call(json!({})).await;
    for group_by in ["placed_on", "status:day", "nope", "a b"] {
        assert_eq!(call(json!({ "group_by": group_by })).await, plain, "{group_by}");
    }
    assert_eq!(call(json!({ "trashed": "only" })).await, plain, "trashed");
    // A Rust caller.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let refused = |group_by: Option<&'static str>, trashed: Option<Trashed>| {
        let runtime = runtime.clone();
        app.scope(async move || {
            let ctx = runtime.context(Actor::human("user:m42-nobody"), Surface::Api, "t");
            let mut request = ListRequest::default();
            request.group_by = group_by.map(str::to_owned);
            request.trashed = trashed;
            enforce::list(&runtime, &ctx, "purchases", request)
                .await
                .map(drop)
                .map_err(|error| error.to_string())
        })
    };
    let plain = refused(None, None).await;
    assert!(plain.is_err());
    for group_by in ["placed_on", "status:day", "nope", "a b"] {
        assert_eq!(refused(Some(group_by), None).await, plain, "{group_by}");
    }
    assert_eq!(refused(None, Some(Trashed::Only)).await, plain, "trashed");
    // The count answers as the list does.
    let nobody_ref = &nobody;
    let count = |query: &'static str| async move {
        let response = app_ref
            .get(format!("{API}/resources/purchases/count?{query}"))
            .token(nobody_ref)
            .await;
        let mut body: Value = response.json();
        body["error"]["trace_id"] = Value::Null;
        (response.status().as_u16(), body)
    };
    assert_eq!(count("trashed=only").await, count("").await);
}

#[laravel::test(app = late)]
async fn a_text_key_groups_by_its_exact_spelling(app: Application) {
    // MySQL compares the code case-insensitively; the groups, their order and their counts
    // don't. Interleaved, so an order that ties the two spellings would split their runs.
    app.scope(async || {
        crate::common::insert_rows(
            "m42_brands",
            vec![laravel::db::Values::new().set("code", "ab").set("name", "Abbey")],
        )
        .await
    })
    .await
    .expect("brand");
    let rows = ["ab", "AB", "ab", "AB", "AB"]
        .iter()
        .enumerate()
        .map(|(index, code)| {
            laravel::db::Values::new()
                .set("title", format!("g{index}"))
                .set("brand_code", *code)
        })
        .collect();
    fx::insert(&app, "m42_goods", rows).await;
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/goods?group_by=brand_code&per_page=50").await;
    let groups: Vec<(Value, Value, Value)> = body["groups"]["items"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| (group["key"].clone(), group["len"].clone(), group["count"].clone()))
        .collect();
    let mut sorted = groups.clone();
    sorted.sort_by_key(|(key, _, _)| key.to_string());
    assert_eq!(
        sorted,
        [(json!("AB"), json!(3), json!(3)), (json!("ab"), json!(2), json!(2))],
        "{body}"
    );
}

#[laravel::test(app = late)]
async fn counts_need_an_exact_total(app: Application) {
    let rows = (0..6).map(|index| fx::row(&format!("c{index}"))).collect();
    fx::purchases(&app, rows).await;
    let admin = fx::admin(&app).await;
    // Six rows over a cap of five: no counts, and no group query (one statement for the count).
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let list = |count: bool| {
        let runtime = runtime.clone();
        async move || {
            let ctx = runtime.context(Actor::human("user:m42-admin").roles(["admin"]), Surface::Api, "t");
            let mut request = ListRequest::default();
            request.count = Some(count);
            request.group_by = Some("status".to_owned());
            enforce::list(&runtime, &ctx, "cappeds", request).await
        }
    };
    // MySQL reads its server version once per process to pick the exact collation a text key
    // groups by: read it before counting.
    list(false)().await.expect("listed");
    let (capped, page) = fx::statements(&app, list(false)).await;
    let page = page.expect("listed");
    let groups = page.groups.expect("groups");
    assert!(groups.items.iter().all(|group| group.count.is_none()));
    assert!(!page.total_exact);
    let body = fx::get(&app, &admin, "/resources/cappeds?group_by=status&count=false").await;
    assert_eq!(body["groups"]["items"][0]["count"], Value::Null, "{body}");
    // Five rows: counted.
    app.scope(async || {
        laravel::db::table("m42_orders")
            .filter(laravel::db::col("title").eq("c5"))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    let (exact, page) = fx::statements(&app, list(false)).await;
    let groups = page.expect("listed").groups.expect("groups");
    assert_eq!(groups.items[0].count, Some(5));
    let group_query = if crate::common::driver() == laravel::db::Driver::Sqlite {
        2
    } else {
        1
    };
    assert_eq!(
        exact,
        capped + group_query,
        "the group query runs only over an exact total"
    );
}

#[laravel::test(app = late)]
async fn a_failed_group_query_leaves_the_list_standing(app: Application) {
    fx::purchases(
        &app,
        vec![
            fx::row("a"),
            fx::row("b").set("status", "paid"),
            fx::row("c").set("status", "shipped"),
        ],
    )
    .await;
    let admin = fx::admin(&app).await;
    let _caps = backroom::testing::lower_group_caps(1, 1);
    let body = fx::get(&app, &admin, "/resources/purchases?group_by=status").await;
    assert_eq!(body["data"].as_array().map(Vec::len), Some(3));
    let items = body["groups"]["items"].as_array().expect("groups");
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|group| group["count"].is_null()), "{body}");
}

#[laravel::test(app = late)]
async fn a_grouped_field_stays_in_trimmed_rows_with_its_labels(app: Application) {
    let buyer = fx::buyers(&app, &["Ann"]).await[0];
    fx::purchases(&app, vec![fx::row("a").set("customer_id", buyer)]).await;
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/purchases?group_by=customer_id&fields=total").await;
    assert_eq!(body["data"][0]["customer_id"], buyer, "{body}");
    assert_eq!(body["labels"]["customer_id"][buyer.to_string()], "Ann", "{body}");
    assert_eq!(body["groups"]["items"][0]["key"], buyer);
}
