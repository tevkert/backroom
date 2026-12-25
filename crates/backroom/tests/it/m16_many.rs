//! The many-to-many read paths. The eligible set and its one gate
//! (`relations::eligible`), the `relations` sidecar on records and write replies,
//! the relation route `GET …/{id}/relations/{rel}`, options with `purpose`, MCP
//! `{slug}_related` and `{slug}_options`, many-field export cells and duplicate, and the
//! manifest's many tabs (the tab's Detach is tested with the built-ins).
//!
//! The CLI is a client of the Bearer API: the bodies asserted here with tokens are the ones it
//! prints, and `backroom-cli`'s own tests pin how `related` and `options --purpose` forward.

use crate::common;
use crate::m16_fixtures;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsToMany, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// A post of a tenant (`editor` and `blind` see tenant 1 only), with topics.
#[model(table = "m16_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    #[belongs_to_many(table = "post_topic")]
    pub topics: BelongsToMany<Topic>,
}

/// Every role that writes posts' topics.
const WRITERS: [&str; 5] = ["admin", "editor", "blind", "svc", "bot"];

#[backroom::resource]
impl ModelResource for Post {
    fn options(o: &mut Options<Self>) {
        o.duplicate();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Post::id);
        f.field(Post::title);
        f.field(Post::tenant_id);
        f.many(Post::topics).show_on_index().write_roles(WRITERS).max_items(3);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(
                ["editor", "blind"],
                Ops::READ | Ops::WRITE,
                field(Post::tenant_id).eq(1),
            )
            .allow(["viewer"], Ops::READ)
            .allow(["svc", "bot"], Ops::READ | Ops::WRITE)
    }
}

/// A topic: `hidden` ones are outside everyone's `List` but admins'; `blue` is listable but not
/// openable (`Get`) for the non-admin roles, so the eligible set is smaller than the display set.
/// `blind` can't read the name (labels are keys), and the service `svc` can't read the key.
#[model(table = "m16_topics")]
#[derive(Admin)]
pub struct Topic {
    pub id: i64,
    pub name: String,
    pub hidden: bool,
    pub deleted_at: Option<Timestamp>,
}

const TOPIC_ROLES: [&str; 5] = ["editor", "viewer", "blind", "svc", "bot"];

#[backroom::resource]
impl ModelResource for Topic {
    fn filters() -> Filters<Self> {
        filters![Filter::new("shade", |s: String| field(Topic::name).eq(s)).agent()]
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Topic::id)
            .read_roles(["admin", "editor", "viewer", "blind", "bot"]);
        f.field(Topic::name)
            .filterable(true)
            .searchable(true)
            .sortable(true)
            .read_roles(["admin", "editor", "viewer", "bot"]);
        f.field(Topic::hidden);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(TOPIC_ROLES, Ops::LIST, field(Topic::hidden).eq(false))
            .scope(
                TOPIC_ROLES,
                Ops::GET,
                field(Topic::hidden).eq(false) & field(Topic::name).ne("blue"),
            )
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16-many")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// | topic | name | |
/// | 1 | red | |
/// | 2 | blue | not openable by non-admins |
/// | 3 | `a;b\c` | |
/// | 4 | hidden | hidden |
/// | 5 | gone | in trash |
/// | 6 | `=cmd` | |
/// | 12 | twelve | |
/// | 112 | one-twelve | |
///
/// Posts: 1 First (tenant 1) → 1, 2, 3, 4, 5; 2 Second (1) → 1, 12, 112; 3 Third (2) → 1;
/// 4 Fourth (1) → 6. Products: 1 Mugs-and-cups → categories 1 (position 2), 2 (position 1).
async fn seed(app: &Application) {
    app.scope(async || {
        let trashed: Timestamp = "2025-01-01T00:00:00Z".parse().expect("timestamp");
        let topic = |id: i64, name: &str, hidden: bool, deleted: bool| {
            Values::new()
                .set("id", id)
                .set("name", name.to_owned())
                .set("hidden", hidden)
                .set("deleted_at", deleted.then_some(trashed))
        };
        insert(
            "m16_topics",
            vec![
                topic(1, "red", false, false),
                topic(2, "blue", false, false),
                topic(3, "a;b\\c", false, false),
                topic(4, "hidden", true, false),
                topic(5, "gone", false, true),
                topic(6, "=cmd", false, false),
                topic(12, "twelve", false, false),
                topic(112, "one-twelve", false, false),
            ],
        )
        .await;
        let post = |title: &str, tenant: i64| Values::new().set("title", title.to_owned()).set("tenant_id", tenant);
        insert(
            "m16_posts",
            vec![post("First", 1), post("Second", 1), post("Third", 2), post("Fourth", 1)],
        )
        .await;
        let links = [
            (1, 1),
            (1, 2),
            (1, 3),
            (1, 4),
            (1, 5),
            (2, 1),
            (2, 12),
            (2, 112),
            (3, 1),
            (4, 6),
        ];
        insert(
            "post_topic",
            links
                .iter()
                .map(|(post, topic)| Values::new().set("post_id", *post).set("topic_id", *topic))
                .collect(),
        )
        .await;
        insert(
            "m16_products",
            vec![Values::new().set("name", "Mugs and cups".to_owned())],
        )
        .await;
        insert(
            "m16_categories",
            vec![
                Values::new().set("name", "Mugs".to_owned()),
                Values::new().set("name", "Cups".to_owned()),
            ],
        )
        .await;
        let at: Timestamp = "2026-01-02T03:04:05Z".parse().expect("timestamp");
        insert(
            "category_product",
            vec![
                Values::new()
                    .set("product_id", 1_i64)
                    .set("category_id", 1_i64)
                    .set("position", 2_i64)
                    .set("created_at", at),
                Values::new()
                    .set("product_id", 1_i64)
                    .set("category_id", 2_i64)
                    .set("position", 1_i64)
                    .set("created_at", at),
            ],
        )
        .await;
    })
    .await;
}

struct Tokens {
    admin: String,
    editor: String,
    viewer: String,
    blind: String,
    bot: String,
    service: String,
}

async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        editor: common::token(app, "user:editor", ActorKind::Human, &["editor"]).await,
        viewer: common::token(app, "user:viewer", ActorKind::Human, &["viewer"]).await,
        blind: common::token(app, "user:blind", ActorKind::Human, &["blind"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["bot"]).await,
        service: common::token(app, "service:sync", ActorKind::Service, &["svc"]).await,
    }
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// The refusal message of a `GET`, with its status.
async fn refused(app: &Application, token: &str, path: &str, status: u16) -> String {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_status(status);
    response.json()["error"]["message"]
        .as_str()
        .expect("an error message")
        .to_owned()
}

/// The options' values, sorted.
fn values(options: &Value) -> Vec<i64> {
    let mut found: Vec<i64> = options["data"]
        .as_array()
        .expect("options")
        .iter()
        .map(|option| option["value"].as_i64().expect("an integer key"))
        .collect();
    found.sort_unstable();
    found
}

/// The rows' keys, in order.
fn keys(page: &Value) -> Vec<i64> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("a key"))
        .collect()
}

fn resource<'a>(schema: &'a Value, slug: &str) -> Option<&'a Value> {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
}

fn tool<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name)
}

const OPTIONS_DENIED: &str = "You can't read this relation's options.";

// --- Options with `purpose` -------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn options_list_the_display_set_or_the_eligible_set_by_purpose(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let options = |purpose: &str| format!("/resources/posts/options?field=topics&purpose={purpose}");

    // `display` (the default) is the live display set; write purposes are the eligible set, which
    // leaves out `blue` (listable, not openable).
    let display = get(&app, &t.editor, "/resources/posts/options?field=topics").await;
    assert_eq!(values(&display), [1, 2, 3, 6, 12, 112]);
    assert_eq!(
        values(&get(&app, &t.editor, &options("display")).await),
        [1, 2, 3, 6, 12, 112]
    );
    for purpose in ["create", "set", "attach"] {
        assert_eq!(
            values(&get(&app, &t.editor, &options(purpose)).await),
            [1, 3, 6, 12, 112],
            "{purpose}"
        );
    }
    let red = display["data"]
        .as_array()
        .expect("options")
        .iter()
        .find(|option| option["value"] == 1)
        .expect("red");
    assert_eq!(red["label"], "red");
    // Admins see hidden topics, never trashed ones.
    assert_eq!(
        values(&get(&app, &t.admin, &options("set")).await),
        [1, 2, 3, 4, 6, 12, 112]
    );
    assert_eq!(
        values(&get(&app, &t.admin, &options("display")).await),
        [1, 2, 3, 4, 6, 12, 112]
    );
    // A search narrows either set.
    let searched = get(&app, &t.editor, &format!("{}&q=re", options("set"))).await;
    assert_eq!(values(&searched), [1]);

    // A read-only viewer reads the display set and no write purpose.
    assert_eq!(
        values(&get(&app, &t.viewer, &options("display")).await),
        [1, 2, 3, 6, 12, 112]
    );
    for purpose in ["create", "set", "attach"] {
        assert_eq!(refused(&app, &t.viewer, &options(purpose), 403).await, OPTIONS_DENIED);
    }
    // An unknown purpose is malformed.
    refused(&app, &t.editor, &options("everything"), 422).await;
}

#[laravel::test(app = app)]
async fn belongs_to_options_accept_only_display_and_keep_their_fixed_limit(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    app.scope(async || {
        let goods = (1..=60)
            .map(|n| {
                Values::new()
                    .set("name", format!("Good {n}"))
                    .set("code", "G".to_owned())
                    .set("stock", 1_i64)
                    .set("hidden", false)
            })
            .collect();
        insert("m16_goods", goods).await;
    })
    .await;
    let display = get(&app, &t.admin, "/resources/orders/options?field=good_id&limit=100").await;
    assert_eq!(
        display["data"].as_array().expect("options").len(),
        50,
        "belongs-to stays at 50"
    );
    let display = get(
        &app,
        &t.admin,
        "/resources/orders/options?field=good_id&purpose=display&limit=7",
    )
    .await;
    assert_eq!(display["data"].as_array().expect("options").len(), 7);
    for purpose in ["create", "set", "attach"] {
        refused(
            &app,
            &t.admin,
            &format!("/resources/orders/options?field=good_id&purpose={purpose}"),
            422,
        )
        .await;
    }
}

#[laravel::test(app = app)]
async fn many_options_honour_limit_from_1_to_200(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    app.scope(async || {
        let topics = (1000..1250)
            .map(|id| {
                Values::new()
                    .set("id", id)
                    .set("name", format!("topic {id}"))
                    .set("hidden", false)
            })
            .collect();
        insert("m16_topics", topics).await;
    })
    .await;
    let count = |options: Value| options["data"].as_array().expect("options").len();
    for (limit, expected) in [("1", 1), ("0", 1), ("120", 120), ("200", 200), ("500", 200)] {
        for purpose in ["display", "set"] {
            let path = format!("/resources/posts/options?field=topics&purpose={purpose}&limit={limit}");
            assert_eq!(
                count(get(&app, &t.admin, &path).await),
                expected,
                "{purpose} limit={limit}"
            );
        }
    }
    // MCP follows the same limit, up to 200.
    let mcp = common::mcp_call(
        &app,
        &t.bot,
        "posts_options",
        json!({ "field": "topics", "purpose": "attach", "limit": 200 }),
    )
    .await;
    assert_eq!(count(mcp), 200);
}

#[laravel::test(app = app)]
async fn labels_never_gate_and_key_only_search_is_typed(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `blind` can't read topic names: the options' labels are their keys, and writes aren't blocked.
    let set = get(&app, &t.blind, "/resources/posts/options?field=topics&purpose=set").await;
    assert_eq!(values(&set), [1, 3, 6, 12, 112]);
    for option in set["data"].as_array().expect("options") {
        assert_eq!(option["label"], option["value"], "{option}");
    }
    // Key-only search on an integer key is an exact typed match: `12` isn't `112`, and `abc`
    // matches nothing (never a substring search on the key).
    let twelve = get(&app, &t.blind, "/resources/posts/options?field=topics&q=12").await;
    assert_eq!(values(&twelve), [12]);
    let none = get(&app, &t.blind, "/resources/posts/options?field=topics&q=abc").await;
    assert_eq!(values(&none), Vec::<i64>::new());
    // The name never leaks: no search by it either.
    let red = get(
        &app,
        &t.blind,
        "/resources/posts/options?field=topics&purpose=set&q=red",
    )
    .await;
    assert_eq!(values(&red), Vec::<i64>::new());
    // A reader of names searches them as text.
    let twelve = get(&app, &t.editor, "/resources/posts/options?field=topics&q=twelve").await;
    assert_eq!(values(&twelve), [12, 112]);

    // The record: keys without labels, and the affordances.
    let record = get(&app, &t.blind, "/resources/posts/records/1").await;
    assert_eq!(record["data"]["topics"], json!([1, 2, 3]));
    assert!(record["labels"].get("topics").is_none(), "{record}");
    assert_eq!(record["relations"]["topics"]["selected"], json!([1, 3]));
    assert_eq!(record["relations"]["topics"]["can_edit"], true);
}

// --- One gate ----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_service_without_the_target_key_sees_nothing_of_the_relation(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `svc` may write the field and list and open topics, but can't read their key.
    for purpose in ["display", "create", "set", "attach"] {
        assert_eq!(
            refused(
                &app,
                &t.service,
                &format!("/resources/posts/options?field=topics&purpose={purpose}"),
                403
            )
            .await,
            OPTIONS_DENIED,
            "{purpose}"
        );
    }
    let record = get(&app, &t.service, "/resources/posts/records/1").await;
    assert!(record["data"].get("topics").is_none(), "{record}");
    assert!(record.get("relations").is_none(), "{record}");
    assert_eq!(
        refused(&app, &t.service, "/resources/posts/records/1/relations/topics", 403).await,
        "You can't read `topics`."
    );
    let schema = get(&app, &t.service, "/schema").await;
    let posts = resource(&schema, "posts").expect("posts");
    assert!(
        !posts["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .any(|field| field["x-admin"]["name"] == "topics"),
        "{posts}"
    );
    let tools = common::mcp_tools(&app, &t.service).await;
    assert!(tool(&tools, "posts_related").is_none(), "no relation to page");
    if let Some(options) = tool(&tools, "posts_options") {
        assert!(
            !options["inputSchema"]["properties"]["field"]["enum"]
                .as_array()
                .is_some_and(|fields| fields.contains(&json!("topics"))),
            "{options}"
        );
    }
    let create = tool(&tools, "posts_create").expect("posts_create");
    assert!(create["inputSchema"]["properties"].get("topics").is_none(), "{create}");
    let called = common::mcp_call(
        &app,
        &t.service,
        "posts_options",
        json!({ "field": "topics", "purpose": "set" }),
    )
    .await;
    // The service is offered no `posts_options`, so the call is a nonexistent tool's.
    assert!(tool(&tools, "posts_options").is_none(), "{tools:?}");
    assert_eq!(called["error"]["code"], "not_found", "{called}");
}

// --- The `relations` sidecar ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn records_and_write_replies_carry_per_viewer_affordances(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;

    // The editor's eligible attached keys leave out `blue`; the value shows the display set.
    let record = get(&app, &t.editor, "/resources/posts/records/1").await;
    assert_eq!(record["data"]["topics"], json!([1, 2, 3]));
    assert!(record.get("truncated").is_none(), "{record}");
    assert_eq!(
        record["relations"]["topics"],
        json!({
            "selected": [1, 3],
            "selected_truncated": false,
            "can_edit": true,
            "can_attach": true,
            "can_detach": true,
            "approval": null
        })
    );
    // An admin's eligible attached keys are 1–4: over `max_items` (3).
    let record = get(&app, &t.admin, "/resources/posts/records/1").await;
    assert_eq!(record["data"]["topics"], json!([1, 2, 3]));
    assert_eq!(record["truncated"], json!(["topics"]));
    assert_eq!(record["relations"]["topics"]["selected"], json!([1, 2, 3]));
    assert_eq!(record["relations"]["topics"]["selected_truncated"], true);
    // A reader who can't write gets the affordances, all false, and no `selected`.
    let record = get(&app, &t.viewer, "/resources/posts/records/1").await;
    assert_eq!(
        record["relations"]["topics"],
        json!({ "can_edit": false, "can_attach": false, "can_detach": false, "approval": null })
    );
    // `fields=` keeps the sidecar to the fields named.
    let record = get(&app, &t.editor, "/resources/posts/records/1?fields=title").await;
    assert!(record.get("relations").is_none(), "{record}");

    // A write reply carries the same sidecar, outside the version.
    let before = get(&app, &t.editor, "/resources/posts/records/2").await;
    let response = app
        .patch(format!("{API}/resources/posts/records/2"))
        .token(&t.editor)
        .json(json!({ "title": "Second (edited)" }))
        .await;
    response.assert_ok();
    let written = response.json();
    assert_eq!(written["relations"]["topics"]["selected"], json!([1, 12, 112]));
    assert_eq!(written["relations"]["topics"]["can_edit"], true);
    let after = get(&app, &t.editor, "/resources/posts/records/2").await;
    assert_eq!(written["version"], after["version"]);
    assert_ne!(before["version"], after["version"]);

    // A tab: never `can_edit` (field mode only), attach and detach by the eligibility gate's prerequisites.
    let product = get(&app, &t.admin, "/resources/products/records/1").await;
    assert_eq!(
        product["relations"]["categories"],
        json!({ "can_edit": false, "can_attach": true, "can_detach": true, "approval": null })
    );
    // The read-only inverse side affords nothing.
    let category = get(&app, &t.admin, "/resources/categories/records/1").await;
    assert_eq!(
        category["relations"]["products"],
        json!({ "can_edit": false, "can_attach": false, "can_detach": false, "approval": null })
    );
}

// --- The relation route -----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_relation_route_pages_members_as_the_target_lists_them(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let route = "/resources/posts/records/1/relations/topics";

    // An admin pages a field-mode relation past `max_items` (3): members 1–4, live only.
    let first = get(&app, &t.admin, &format!("{route}?per_page=2")).await;
    assert_eq!(keys(&first), [4, 3]);
    assert_eq!(first["total"], 4);
    assert_eq!(first["has_more"], true);
    let second = get(&app, &t.admin, &format!("{route}?per_page=2&page=2")).await;
    assert_eq!(keys(&second), [2, 1]);
    assert_eq!(second["has_more"], false);
    assert_eq!(first["relations"]["topics"]["can_attach"], true);
    assert_eq!(first["relations"]["topics"]["selected"], json!([1, 2, 3]));
    assert_eq!(first["pivot"], json!({}));

    let filtered = get(
        &app,
        &t.admin,
        &format!("{route}?filter[name][in]=blue,red,=cmd&filter[name][ne]=blue&q=re&sort=name&filter[shade]=red"),
    )
    .await;
    assert_eq!(keys(&filtered), [1]);
    assert_eq!(filtered["total"], 1);
    let outside = get(&app, &t.admin, &format!("{route}?filter[name]=%3Dcmd")).await;
    assert_eq!(outside["total"], 0);
    refused(&app, &t.admin, &format!("{route}?filter[pivot.position]=1"), 403).await;
    // The editor's members are what `topics` lists for them.
    let editor = get(&app, &t.editor, route).await;
    assert_eq!(keys(&editor), [3, 2, 1]);
    assert_eq!(editor["total"], 3);
    // `q`, `sort` and `fields` are the target's own.
    let searched = get(&app, &t.editor, &format!("{route}?q=red")).await;
    assert_eq!(keys(&searched), [1]);
    let sorted = get(&app, &t.editor, &format!("{route}?sort=name")).await;
    assert_eq!(keys(&sorted), [3, 2, 1], "`a;b\\c`, blue, red");
    let trimmed = get(&app, &t.editor, &format!("{route}?fields=hidden")).await;
    assert_eq!(trimmed["data"][0]["hidden"], false);
    assert!(trimmed["data"][0].get("deleted_at").is_none(), "{trimmed}");
    assert_eq!(
        refused(&app, &t.editor, &format!("{route}?sort=nope"), 403).await,
        "You can't sort by `nope`."
    );

    // The parent loads under the source's `Get` scope: out of scope and missing are both 404.
    refused(&app, &t.editor, "/resources/posts/records/3/relations/topics", 404).await;
    refused(&app, &t.admin, "/resources/posts/records/99/relations/topics", 404).await;
    // An unknown name, an own column and an absent relation are the unknown name's 403.
    assert_eq!(
        refused(&app, &t.admin, "/resources/posts/records/1/relations/nope", 403).await,
        "You can't read `nope`."
    );
    assert_eq!(
        refused(&app, &t.admin, "/resources/posts/records/1/relations/title", 403).await,
        "You can't read `title`."
    );
    // Membership is fixed. A child filter still needs a filterable field.
    refused(&app, &t.admin, &format!("{route}?filter[id]=2"), 403).await;
    refused(&app, &t.admin, &format!("{route}?parent=2"), 422).await;
}

#[laravel::test(app = app)]
async fn a_tab_reply_carries_its_pivot_columns_and_refuses_pivot_sorts(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let route = "/resources/products/records/1/relations/categories";
    let page = get(&app, &t.admin, route).await;
    assert_eq!(keys(&page), [2, 1]);
    assert_eq!(page["pivot"]["1"]["position"], 2);
    assert_eq!(page["pivot"]["2"]["position"], 1);
    assert_eq!(page["pivot"]["1"]["created_at"], "2026-01-02T03:04:05Z");
    assert_eq!(page["relations"]["categories"]["can_edit"], false);
    assert_eq!(page["relations"]["categories"]["can_attach"], true);
    assert_eq!(
        refused(&app, &t.admin, &format!("{route}?sort=pivot.position"), 403).await,
        "You can't sort by `pivot.position`."
    );
    assert_eq!(
        refused(&app, &t.admin, &format!("{route}?sort=-pivot.position"), 403).await,
        "You can't sort by `pivot.position`."
    );
    // The read-only inverse side reads the same pivot rows.
    let inverse = get(&app, &t.admin, "/resources/categories/records/1/relations/products").await;
    assert_eq!(keys(&inverse), [1]);
    assert_eq!(
        inverse["pivot"],
        json!({}),
        "the inverse side declares no pivot columns"
    );
}

/// `fields=` trims the rows, not the sidecars: `pivot` and `row_actions`
/// are read by the page's target keys before the trim, whatever `fields=` names.
#[laravel::test(app = app)]
async fn fields_on_the_relation_route_keep_its_pivot_and_row_actions(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let route = "/resources/products/records/1/relations/categories";
    let full = get(&app, &t.admin, route).await;
    assert_eq!(full["pivot"]["1"]["position"], 2, "{full}");
    assert!(full["row_actions"]["1"].is_object(), "{full}");
    for fields in ["name", "id"] {
        let trimmed = get(&app, &t.admin, &format!("{route}?fields={fields}")).await;
        assert_eq!(trimmed["pivot"], full["pivot"], "fields={fields}: {trimmed}");
        assert_eq!(
            trimmed["row_actions"], full["row_actions"],
            "fields={fields}: {trimmed}"
        );
    }
}

// --- MCP --------------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn mcp_pages_relations_and_serves_options_by_purpose(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let tools = common::mcp_tools(&app, &t.bot).await;
    let related = tool(&tools, "posts_related").expect("posts_related");
    let properties = &related["inputSchema"]["properties"];
    assert_eq!(properties["relation"]["enum"], json!(["topics"]));
    for key in ["id", "page", "per_page", "q", "sort", "fields"] {
        assert!(properties.get(key).is_some(), "{key}: {related}");
    }
    assert_eq!(related["inputSchema"]["additionalProperties"], false);
    assert_eq!(properties["filters"]["type"], "object");
    let filtered = common::mcp_call(&app,&t.bot,"posts_related",json!({"id":1,"relation":"topics","sort":"","fields":["id","id"],"filters":{"name":{"ne":"blue"},"shade":"red"}})).await;
    assert_eq!(keys(&filtered), [1], "{filtered}");
    let options = tool(&tools, "posts_options").expect("posts_options");
    let properties = &options["inputSchema"]["properties"];
    assert_eq!(properties["field"]["enum"], json!(["topics"]));
    assert_eq!(
        properties["purpose"]["enum"],
        json!(["display", "create", "set", "attach", "write"])
    );
    // The field's own purposes, before a call refuses one.
    let purpose = properties["purpose"]["description"].as_str().unwrap_or_default();
    assert!(purpose.contains("`topics`: display, create, set, attach"), "{purpose}");
    assert_eq!(properties["limit"]["maximum"], 200);

    let page = common::mcp_call(
        &app,
        &t.bot,
        "posts_related",
        json!({ "id": 1, "relation": "topics", "per_page": 2, "sort": "name" }),
    )
    .await;
    assert_eq!(keys(&page), [3, 2]);
    assert_eq!(page["total"], 3);
    assert_eq!(page["relations"]["topics"]["selected"], json!([1, 3]));
    let set = common::mcp_call(
        &app,
        &t.bot,
        "posts_options",
        json!({ "field": "topics", "purpose": "set", "q": "re" }),
    )
    .await;
    assert_eq!(values(&set), [1]);
    let refused = common::mcp_call(
        &app,
        &t.bot,
        "posts_related",
        json!({ "id": 1, "relation": "topics", "sort": "pivot.x" }),
    )
    .await;
    assert!(
        refused.to_string().contains("You can't sort by `pivot.x`."),
        "{refused}"
    );
    let unknown = common::mcp_call(
        &app,
        &t.bot,
        "posts_related",
        json!({ "id": 1, "relation": "topics", "view": "x" }),
    )
    .await;
    assert!(unknown.to_string().contains("Unknown argument"), "{unknown}");
}

// --- Export and duplicate ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn exports_write_many_fields_as_joined_labels_and_key_lists(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let csv = app
        .get(format!("{API}/resources/posts/export?fields=title,topics&sort=id"))
        .token(&t.admin)
        .await;
    csv.assert_ok();
    assert_eq!(
        csv.text(),
        "title,topics\nFirst,red; blue; a\\;b\\\\c; …\nSecond,red; twelve; one-twelve\nThird,red\nFourth,'=cmd\n"
    );
    let jsonl = app
        .get(format!(
            "{API}/resources/posts/export?fields=title,topics&sort=id&format=jsonl"
        ))
        .token(&t.admin)
        .await;
    jsonl.assert_ok();
    let lines: Vec<Value> = jsonl
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();
    assert_eq!(
        lines[0],
        json!({
            "title": "First",
            "topics": [{ "id": 1, "title": "red" }, { "id": 2, "title": "blue" }, { "id": 3, "title": "a;b\\c" }],
            "topics_truncated": true
        })
    );
    assert_eq!(
        lines[2],
        json!({ "title": "Third", "topics": [{ "id": 1, "title": "red" }] })
    );
    // Without a readable display field, the labels are the keys.
    let csv = app
        .get(format!("{API}/resources/posts/export?fields=title,topics&sort=id"))
        .token(&t.blind)
        .await;
    csv.assert_ok();
    assert_eq!(csv.text(), "title,topics\nFirst,1; 2; 3\nSecond,1; 12; 112\nFourth,6\n");
    // A readable field-mode many field is a default column; a tab isn't a column at all.
    let csv = app
        .get(format!("{API}/resources/posts/export?sort=id"))
        .token(&t.editor)
        .await;
    csv.assert_ok();
    assert_eq!(csv.text().lines().next(), Some("id,title,tenant_id,topics"));
    let products = app
        .get(format!("{API}/resources/products/export"))
        .token(&t.admin)
        .await;
    products.assert_ok();
    assert!(
        !products
            .text()
            .lines()
            .next()
            .unwrap_or_default()
            .contains("categories")
    );
    refused(&app, &t.admin, "/resources/products/export?fields=name,categories", 422).await;
}

#[laravel::test(app = app)]
async fn a_duplicate_starts_with_no_links(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let draft = get(&app, &t.editor, "/resources/posts/records/1/duplicate").await;
    assert_eq!(draft["data"]["title"], "First");
    assert!(draft["data"].get("topics").is_none(), "{draft}");
    assert!(draft["labels"].get("topics").is_none(), "{draft}");
}

// --- The manifest's many tabs -----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_manifest_lists_many_tabs_without_per_parent_affordances(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    let schema = get(&app, &t.admin, "/schema").await;
    let products = resource(&schema, "products").expect("products");
    assert_eq!(
        products["related"],
        json!([{
            "key": "many.categories",
            "kind": "many",
            "relation": "categories",
            "resource": "categories",
            "field": "categories",
            "label": "Categories",
            "columns": null
        }])
    );
    // A field-mode many field is a field, not a tab.
    let posts = resource(&schema, "posts").expect("posts");
    assert_eq!(posts["related"], json!([]));
    let text = schema.to_string();
    for affordance in ["can_attach", "selected_truncated", "can_detach"] {
        assert!(!text.contains(affordance), "{affordance} is per parent");
    }
}
