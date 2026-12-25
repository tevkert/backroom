//! Relation predicates (the filter operators, one prepared query
//! without the runs seams, and `has` / `has_none`).
//!
//! - The fixture example (`featured_tag`, `untagged` on `m16_fixtures`' articles ↔ tags) through the API,
//!   MCP and the kernel: a relation view's list, `/count`, `/views` count and badge select the same
//!   rows; a view or filter unavailable to an actor is absent from all of them and named gets the
//!   existing `403`.
//! - The wire operators `has` / `has_none` on a many field, and their shared operand schema.
//! - Has-many and belongs-to predicates, `NOT EXISTS` and `fk IS NULL OR NOT EXISTS` with null keys,
//!   depth 2, readability of inner columns (recursively), and the run-time refusals (an access hook, an
//!   input-taking filter, a `filter_with` view).
//!
//! The CLI is a client of the Bearer API: `--filter "tags[has]=3,7"` is `filter[tags][has]=3,7`
//! (pinned in `backroom-cli`), whose bodies are the ones asserted here with tokens.

use crate::common;
use crate::m16_fixtures;

use crate::m16_fixtures::{Article, Tag};
use backroom::PanelRuntime;
use backroom::prelude::*;
use backroom::relations::probe;
use backroom::security::enforce::{self, ListRequest};
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

/// The roles that read shelves and items inside their scopes (no hidden rows). `intern` can't read
/// an item's `stock`; `sneaky` reaches a `filter_with` branch boot's sample build doesn't.
const SHELF_READERS: [&str; 3] = ["clerk", "intern", "sneaky"];

#[model(table = "m16_shelves")]
#[derive(Admin)]
pub struct Shelf {
    pub id: i64,
    pub name: String,
    pub hidden: bool,
}

#[backroom::resource]
impl ModelResource for Shelf {
    fn options(o: &mut Options<Self>) {
        o.slug("shelves");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shelf::id);
        f.field(Shelf::name);
    }

    fn views() -> Views<Self> {
        views![
            View::new("stocked", "Stocked").filter(Clause::has(Item::shelf_id, field(Item::stock).gt(0))),
            View::new("empty", "Empty").filter(Clause::doesnt_have(Item::shelf_id, Clause::all())),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(SHELF_READERS, Ops::LIST | Ops::GET, field(Shelf::hidden).eq(false))
            .allow(["hooked"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        if ctx.actor.has_any_role(&["hooked"]) {
            let scope = Clause::<Shelf>::has(Item::shelf_id, Clause::all())
                .into_expr()
                .map_err(BackroomError::Config)?;
            return Ok(Access::Scope(scope));
        }
        let _ = op;
        Ok(decided)
    }
}

#[model(table = "m16_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub stock: i64,
    pub hidden: bool,
    pub shelf_id: Option<i64>,
    #[belongs_to]
    pub shelf: BelongsTo<Option<Shelf>>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::stock).read_roles(["admin", "clerk", "sneaky"]);
    }

    fn filters() -> Filters<Self> {
        filters![
            // Depth 2: the item's shelf holds an item with more than 10 in stock.
            Filter::toggle("on_busy_shelf", || {
                Clause::related(
                    Item::shelf_id,
                    Clause::<Shelf>::has(Item::shelf_id, field(Item::stock).gt(10)),
                )
            }),
            // An input-taking filter whose relation branch boot's samples (the minimum, else 0)
            // don't reach: it is refused at run time.
            Filter::new("near", |stock: i64| {
                if stock == 42 {
                    Clause::related(Item::shelf_id, field(Shelf::name).eq("A"))
                } else {
                    field(Item::stock).ge(stock)
                }
            }),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("shelved", "Shelved").filter(Clause::related(Item::shelf_id, Clause::<Shelf>::all())),
            View::new("unshelved", "Unshelved").filter(Clause::not_related(Item::shelf_id, Clause::<Shelf>::all())),
            // A per-viewer clause: only `sneaky` gets a relation node, which boot can't reach.
            View::new("mine", "Mine").filter_with((Item::name,), |ctx: &AdminContext| {
                Some(if ctx.actor.has_any_role(&["sneaky"]) {
                    Clause::related(Item::shelf_id, field(Shelf::name).eq("A"))
                } else {
                    field(Item::name).ne("nobody")
                })
            }),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(SHELF_READERS, Ops::LIST | Ops::GET, field(Item::hidden).eq(false))
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// Tags 1 rust (featured), 2 go, 3 secret (featured; hidden from `writer`). Articles:
///
/// | article | tags |
/// | 1 One | rust |
/// | 2 Two | go |
/// | 3 Three | secret |
/// | 4 Four | — |
/// | 5 Five | rust, go |
async fn seed_articles() {
    let tag = |name: &str, featured: bool| Values::new().set("name", name.to_owned()).set("featured", featured);
    insert(
        "m16_tags",
        vec![tag("rust", true), tag("go", false), tag("secret", true)],
    )
    .await;
    insert(
        "m16_articles",
        ["One", "Two", "Three", "Four", "Five"]
            .iter()
            .map(|title| Values::new().set("title", (*title).to_owned()))
            .collect(),
    )
    .await;
    insert(
        "article_tag",
        [(1, 1), (2, 2), (3, 3), (5, 1), (5, 2)]
            .iter()
            .map(|(article, tag)| Values::new().set("article_id", *article).set("tag_id", *tag))
            .collect(),
    )
    .await;
}

/// Shelves and items (`h` = hidden from the scoped roles):
///
/// | shelf | | item | stock | shelf |
/// | 1 A | | 1 a1 | 5 | 1 |
/// | 2 B | | 2 a2 | 0 | 1 |
/// | 3 H (h) | | 3 b1 | 0 | 2 |
/// | 4 Empty | | 4 h1 | 20 | 3 |
/// | 5 G | | 5 a3 (h) | 30 | 1 |
/// | | | 6 loose | 3 | — |
/// | | | 7 b2 | 12 | 2 |
/// | | | 8 g1 (h) | 1 | 5 |
async fn seed_shelves() {
    let shelf = |name: &str, hidden: bool| Values::new().set("name", name.to_owned()).set("hidden", hidden);
    insert(
        "m16_shelves",
        vec![
            shelf("A", false),
            shelf("B", false),
            shelf("H", true),
            shelf("Empty", false),
            shelf("G", false),
        ],
    )
    .await;
    let item = |name: &str, stock: i64, hidden: bool, shelf: Option<i64>| {
        Values::new()
            .set("name", name.to_owned())
            .set("stock", stock)
            .set("hidden", hidden)
            .set("shelf_id", shelf)
    };
    insert(
        "m16_items",
        vec![
            item("a1", 5, false, Some(1)),
            item("a2", 0, false, Some(1)),
            item("b1", 0, false, Some(2)),
            item("h1", 20, false, Some(3)),
            item("a3", 30, true, Some(1)),
            item("loose", 3, false, None),
            item("b2", 12, false, Some(2)),
            item("g1", 1, true, Some(5)),
        ],
    )
    .await;
}

async fn seed(app: &Application) {
    app.scope(async || {
        seed_articles().await;
        seed_shelves().await;
    })
    .await;
}

struct Tokens {
    admin: String,
    writer: String,
    blind: String,
    bot: String,
    clerk: String,
    intern: String,
    hooked: String,
    sneaky: String,
}

async fn tokens(app: &Application) -> Tokens {
    Tokens {
        admin: common::token(app, "user:admin", ActorKind::Human, &["admin"]).await,
        writer: common::token(app, "user:writer", ActorKind::Human, &["writer"]).await,
        blind: common::token(app, "user:blind", ActorKind::Human, &["blind"]).await,
        bot: common::token(app, "agent:bot", ActorKind::Agent, &["writer"]).await,
        clerk: common::token(app, "user:clerk", ActorKind::Human, &["clerk"]).await,
        intern: common::token(app, "user:intern", ActorKind::Human, &["intern"]).await,
        hooked: common::token(app, "user:hooked", ActorKind::Human, &["hooked"]).await,
        sneaky: common::token(app, "user:sneaky", ActorKind::Human, &["sneaky"]).await,
    }
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// The refusal of a `GET`, with its status: the message (and the field errors of a `422`).
async fn refused(app: &Application, token: &str, path: &str, status: u16) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_status(status);
    response.json()["error"].clone()
}

async fn refused_message(app: &Application, token: &str, path: &str, status: u16) -> String {
    refused(app, token, path, status).await["message"]
        .as_str()
        .expect("an error message")
        .to_owned()
}

/// The sorted keys of a page's rows.
fn ids(page: &Value) -> Vec<i64> {
    let mut ids: Vec<i64> = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("id"))
        .collect();
    ids.sort_unstable();
    ids
}

async fn listed(app: &Application, token: &str, slug: &str, query: &str) -> Vec<i64> {
    ids(&get(app, token, &format!("/resources/{slug}?per_page=100&{query}")).await)
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .unwrap_or_else(|| panic!("no resource {slug}"))
}

fn names(items: &Value) -> Vec<String> {
    items
        .as_array()
        .expect("a list")
        .iter()
        .map(|item| item["name"].as_str().expect("a name").to_owned())
        .collect()
}

fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

async fn runtime(app: &Application) -> PanelRuntime {
    app.scope(async || {
        laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
    })
    .await
    .expect("runtime")
}

fn person(rt: &PanelRuntime, role: &str) -> AdminContext {
    rt.context(Actor::human(format!("user:{role}")).roles([role]), Surface::Api, "t")
}

// --- The constructors and `FilterExpr::Related` -------------------------------------------------------

#[test]
fn constructors_build_related_nodes_that_serialize_and_never_deserialize() {
    let featured = Clause::has(Article::tags, field(Tag::featured).eq(true))
        .into_expr()
        .expect("a clause");
    let FilterExpr::Related { negate, inner, .. } = &featured else {
        panic!("a relation node: {featured:?}");
    };
    assert!(!negate);
    assert_eq!(inner.as_deref(), Some(&FilterExpr::eq("featured", true)));
    let json = serde_json::to_value(&featured).expect("serializes for inspect");
    assert_eq!(json["op"], "related", "{json}");
    assert_eq!(json["negate"], false, "{json}");
    assert_eq!(json["inner"]["op"], "eq", "{json}");
    assert!(
        json["decl"].as_str().is_some_and(|decl| decl.ends_with("tags")),
        "{json}"
    );
    assert!(
        serde_json::from_value::<FilterExpr>(json).is_err(),
        "relation nodes never deserialize"
    );

    // `Clause::all()` is the empty clause: `inner` is `None`, never `And([])`.
    let untagged = Clause::doesnt_have(Article::tags, Clause::all())
        .into_expr()
        .expect("a clause");
    assert!(
        matches!(
            &untagged,
            FilterExpr::Related {
                negate: true,
                inner: None,
                ..
            }
        ),
        "{untagged:?}"
    );
    // On its own it is no filter at all.
    assert!(Clause::<Article>::all().into_expr().is_err());
    // `all` narrows nothing when combined.
    assert_eq!(
        (Clause::<Article>::all() & field(Article::title).eq("x")).into_expr(),
        Ok(FilterExpr::eq("title", "x"))
    );

    // Depth ≤ 2.
    let depth_two = Clause::related(Item::shelf_id, Clause::<Shelf>::has(Item::shelf_id, Clause::all()));
    assert!(depth_two.into_expr().is_ok());
    let depth_three = Clause::related(
        Item::shelf_id,
        Clause::<Shelf>::has(Item::shelf_id, Clause::related(Item::shelf_id, Clause::<Shelf>::all())),
    );
    let error = depth_three.into_expr().expect_err("depth 3 is refused");
    assert!(error.contains("two"), "{error}");

    // Never a policy scope, not even the bare `Clause::all()`.
    let scoped = Policy::<Article>::admins().scope(["x"], Ops::LIST, Clause::has(Article::tags, Clause::all()));
    assert!(scoped.error().is_some_and(|error| error.contains("relation predicate")));
    let everything = Policy::<Article>::admins().scope(["x"], Ops::LIST, Clause::all());
    assert!(everything.error().is_some_and(|error| error.contains("Clause::all()")));
}

// --- One prepared query -----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_relation_view_selects_the_same_rows_in_its_list_count_views_count_and_badge(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    for (token, rows) in [(&t.admin, vec![4]), (&t.writer, vec![3, 4])] {
        let page = get(&app, token, "/resources/articles?view=untagged&per_page=100").await;
        assert_eq!(
            ids(&page),
            rows,
            "absent tags (the hidden `secret`) are ignored by `doesnt_have`"
        );
        let total = rows.len() as u64;
        assert_eq!(page["total"], total);
        let counted = get(&app, token, "/resources/articles/count?view=untagged").await;
        assert_eq!(counted["total"], total);
        let views = get(&app, token, "/resources/articles/views").await;
        let untagged = views["data"]
            .as_array()
            .expect("views")
            .iter()
            .find(|view| view["name"] == "untagged")
            .expect("the untagged view's count");
        assert_eq!(untagged["count"], total);
        let badges = get(&app, token, "/badges").await;
        assert_eq!(badges["data"]["articles"]["count"], total, "{badges}");
        assert_eq!(badges["data"]["articles"]["view"], "untagged");
    }
    for (token, rows) in [(&t.admin, vec![1, 3, 5]), (&t.writer, vec![1, 5])] {
        assert_eq!(listed(&app, token, "articles", "filter[featured_tag]=true").await, rows);
        let counted = get(&app, token, "/resources/articles/count?filter[featured_tag]=true").await;
        assert_eq!(counted["total"], rows.len() as u64);
    }
    // Combined with a view, an own-field chip and search.
    assert_eq!(
        listed(&app, &t.writer, "articles", "view=untagged&filter[title][ne]=Four").await,
        [3]
    );
    assert_eq!(
        listed(&app, &t.admin, "articles", "filter[featured_tag]=true&q=Fiv").await,
        [5]
    );
}

#[laravel::test(app = app)]
async fn a_view_or_filter_over_an_unlistable_target_is_absent_everywhere(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `blind` lists articles but not tags.
    assert_eq!(listed(&app, &t.blind, "articles", "").await, [1, 2, 3, 4, 5]);
    assert_eq!(
        refused_message(&app, &t.blind, "/resources/articles?view=untagged", 403).await,
        "You can't use view `untagged`."
    );
    assert_eq!(
        refused_message(&app, &t.blind, "/resources/articles/count?view=untagged", 403).await,
        "You can't use view `untagged`."
    );
    assert_eq!(
        refused_message(&app, &t.blind, "/resources/articles?filter[featured_tag]=true", 403).await,
        "You can't filter by `featured_tag`."
    );
    assert_eq!(
        refused_message(&app, &t.blind, "/resources/articles?filter[tags][has]=1", 403).await,
        "You can't filter by `tags`."
    );
    let views = get(&app, &t.blind, "/resources/articles/views").await;
    assert_eq!(views["data"], json!([]), "no count for an unavailable view");
    let badges = get(&app, &t.blind, "/badges").await;
    assert!(badges["data"].get("articles").is_none(), "{badges}");
    let schema = get(&app, &t.blind, "/schema").await;
    let articles = resource(&schema, "articles");
    assert!(names(&articles["views"]).is_empty(), "{}", articles["views"]);
    assert!(names(&articles["filters"]).is_empty(), "{}", articles["filters"]);
    assert_eq!(articles["badge"], Value::Null);
    assert!(!articles["home"].as_str().unwrap_or_default().contains("untagged"));

    // The same keys for an actor who may use them.
    let schema = get(&app, &t.writer, "/schema").await;
    let articles = resource(&schema, "articles");
    assert_eq!(names(&articles["views"]), ["untagged"]);
    assert_eq!(names(&articles["filters"]), ["featured_tag"]);
    assert_eq!(articles["badge"]["view"], "untagged");
    let tags = articles["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "tags")
        .expect("the tags field");
    assert_eq!(tags["x-admin"]["relation_kind"], "many");
}

#[laravel::test(app = app)]
async fn the_sync_validation_refuses_relation_terms_with_the_unknown_name_403(app: Application) {
    let rt = runtime(&app).await;
    let res = rt.resource("articles").expect("articles");
    let admin = person(&rt, "admin");
    for (request, message) in [
        (
            {
                let mut list_request = ListRequest::default();
                list_request.view = Some("untagged".into());
                list_request
            },
            "You can't use view `untagged`.",
        ),
        (
            {
                let mut list_request = ListRequest::default();
                list_request.inputs = vec![("featured_tag".into(), json!(true))];
                list_request
            },
            "You can't filter by `featured_tag`.",
        ),
        (
            {
                let mut list_request = ListRequest::default();
                list_request.conditions = vec![{
                    let mut condition = enforce::Condition::default();
                    condition.field = "tags".into();
                    condition.op = Some("has".into());
                    condition.value = json!([1]);
                    condition.explicit_op = true;
                    condition
                }];
                list_request
            },
            "You can't filter by `tags`.",
        ),
    ] {
        let error = enforce::validate_list(res.as_ref(), &admin, request).expect_err("refused");
        assert_eq!(error.to_string(), message);
    }
}

#[laravel::test(app = app)]
async fn the_checked_query_rebuilds_its_predicate_under_any_context(app: Application) {
    seed(&app).await;
    let rt = runtime(&app).await;
    app.scope(async move || {
        let untagged = || {
            let mut list_request = ListRequest::default();
            list_request.view = Some("untagged".into());
            list_request
        };
        let writer = person(&rt, "writer");
        let admin = person(&rt, "admin");
        let blind = person(&rt, "blind");
        // The two list seams: the keys `list_keys_related` selects (in key order, as
        // `list_keys`), and the predicate `ListScope::predicate` rebuilds, under the validating
        // context and under another one.
        assert_eq!(
            probe::keys_related(&rt, &writer, "articles", untagged(), 100)
                .await
                .expect("keys"),
            ["3", "4"]
        );
        assert_eq!(
            probe::predicate_keys(&rt, &writer, &writer, "articles", untagged())
                .await
                .expect("predicate"),
            [json!(3), json!(4)]
        );
        assert_eq!(
            probe::predicate_keys(&rt, &writer, &admin, "articles", untagged())
                .await
                .expect("predicate"),
            [json!(4)],
            "rebuilt under the admin, the secret tag is no longer absent"
        );
        let lost = probe::predicate_keys(&rt, &writer, &blind, "articles", untagged())
            .await
            .expect_err("a context that can't list tags can't rebuild it");
        assert!(lost.is_forbidden(), "{lost}");
    })
    .await;
}

// --- `has` and `has_none` on a many field -------------------------------------------------------------

#[laravel::test(app = app)]
async fn has_and_has_none_take_keys_of_the_target(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    assert_eq!(
        listed(&app, &t.admin, "articles", "filter[tags][has]=2,3").await,
        [2, 3, 5]
    );
    assert_eq!(
        listed(&app, &t.writer, "articles", "filter[tags][has]=2,3").await,
        [2, 5]
    );
    assert_eq!(
        listed(&app, &t.admin, "articles", "filter[tags][has_none]=1").await,
        [2, 3, 4]
    );
    assert_eq!(
        listed(&app, &t.writer, "articles", "filter[tags][has_none]=3").await,
        [1, 2, 3, 4, 5],
        "a hidden key is never matched"
    );
    assert_eq!(
        listed(&app, &t.writer, "articles", "filter[tags][has]=3").await,
        Vec::<i64>::new()
    );
    let counted = get(&app, &t.admin, "/resources/articles/count?filter[tags][has]=2,3").await;
    assert_eq!(counted["total"], 3);

    // Only `has` and `has_none`, with 1–100 keys.
    let error = refused(&app, &t.admin, "/resources/articles?filter[tags][eq]=1", 422).await;
    assert_eq!(
        error["fields"]["filter.tags"][0],
        "`eq` isn't available here; use one of: has, has_none."
    );
    refused(&app, &t.admin, "/resources/articles?filter[tags][has]=", 422).await;
    let many = (1..=101).map(|key| key.to_string()).collect::<Vec<_>>().join(",");
    refused(
        &app,
        &t.admin,
        &format!("/resources/articles?filter[tags][has]={many}"),
        422,
    )
    .await;

    // MCP: the operand schema comes from the one shared function.
    let tools = common::mcp_tools(&app, &t.bot).await;
    let list = &tool(&tools, "articles_list")["inputSchema"]["properties"];
    let tags = &list["filters"]["properties"]["tags"]["properties"];
    for op in ["has", "has_none"] {
        assert_eq!(tags[op]["type"], "array", "{tags}");
        assert_eq!(tags[op]["minItems"], 1, "{tags}");
        assert_eq!(tags[op]["maxItems"], 100, "{tags}");
    }
    let rt = runtime(&app).await;
    let articles = rt.resource("articles").expect("articles");
    let field = articles.field("tags").expect("the tags field");
    assert_eq!(
        backroom::schema::operand_schema(field, "has"),
        Some(json!({ "type": "array", "items": { "type": ["integer", "string"] }, "minItems": 1, "maxItems": 100 }))
    );
    assert_eq!(enforce::filter_operators(&field.kind), ["has", "has_none"]);
    let result = common::mcp_call(
        &app,
        &t.bot,
        "articles_list",
        json!({ "filters": { "tags": { "has": [2] } } }),
    )
    .await;
    assert_eq!(ids(&result), [2, 5], "{result}");
    let result = common::mcp_call(
        &app,
        &t.bot,
        "articles_list",
        json!({ "filters": { "featured_tag": true } }),
    )
    .await;
    assert_eq!(ids(&result), [1, 5], "{result}");
    assert!(
        list["view"]
            .get("enum")
            .is_none_or(|views| !views.to_string().contains("untagged")),
        "`untagged` isn't `.agent()`: {}",
        list["view"]
    );
}

// --- Has-many, belongs-to, null keys, depth 2, readability ------------------------------------------

#[laravel::test(app = app)]
async fn has_many_and_belongs_to_predicates_treat_absent_rows_as_nonexistent(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    assert_eq!(listed(&app, &t.admin, "shelves", "view=stocked").await, [1, 2, 3, 5]);
    assert_eq!(listed(&app, &t.clerk, "shelves", "view=stocked").await, [1, 2]);
    assert_eq!(listed(&app, &t.admin, "shelves", "view=empty").await, [4]);
    assert_eq!(
        listed(&app, &t.clerk, "shelves", "view=empty").await,
        [4, 5],
        "shelf G's only item is hidden"
    );

    assert_eq!(
        listed(&app, &t.admin, "items", "view=shelved").await,
        [1, 2, 3, 4, 5, 7, 8]
    );
    assert_eq!(listed(&app, &t.admin, "items", "view=unshelved").await, [6]);
    assert_eq!(listed(&app, &t.clerk, "items", "view=shelved").await, [1, 2, 3, 7]);
    assert_eq!(
        listed(&app, &t.clerk, "items", "view=unshelved").await,
        [4, 6],
        "`fk IS NULL OR NOT EXISTS`: record 6 has no shelf, record 4's is hidden"
    );

    // Depth 2: the item's shelf holds an item with more than 10 in stock.
    assert_eq!(
        listed(&app, &t.admin, "items", "filter[on_busy_shelf]=true").await,
        [1, 2, 3, 4, 5, 7]
    );
    assert_eq!(
        listed(&app, &t.clerk, "items", "filter[on_busy_shelf]=true").await,
        [3, 7]
    );
}

#[laravel::test(app = app)]
async fn r3_covers_every_inner_column_at_every_depth(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // `intern` can't read an item's `stock`.
    assert_eq!(
        refused_message(&app, &t.intern, "/resources/shelves?view=stocked", 403).await,
        "You can't use view `stocked`."
    );
    assert_eq!(listed(&app, &t.intern, "shelves", "view=empty").await, [4, 5]);
    assert_eq!(
        refused_message(&app, &t.intern, "/resources/items?filter[on_busy_shelf]=true", 403).await,
        "You can't filter by `on_busy_shelf`."
    );
    let views = get(&app, &t.intern, "/resources/shelves/views").await;
    assert_eq!(names(&views["data"]), ["empty"]);
    let schema = get(&app, &t.intern, "/schema").await;
    assert_eq!(names(&resource(&schema, "shelves")["views"]), ["empty"]);
    assert!(
        names(&resource(&schema, "items")["filters"])
            .iter()
            .all(|name| name != "on_busy_shelf")
    );
}

#[laravel::test(app = app)]
async fn relation_nodes_built_at_run_time_or_returned_by_a_hook_are_refused(app: Application) {
    seed(&app).await;
    let t = tokens(&app).await;
    // An access hook returning a relation predicate.
    assert_eq!(
        refused_message(&app, &t.hooked, "/resources/shelves", 403).await,
        "This resource can't enforce row scopes."
    );
    // An input-taking filter whose input reaches a relation branch.
    assert_eq!(listed(&app, &t.clerk, "items", "filter[near]=5").await, [1, 4, 7]);
    assert_eq!(
        refused_message(&app, &t.clerk, "/resources/items?filter[near]=42", 403).await,
        "You can't filter by `near`."
    );
    // A `filter_with` view returning one for this viewer.
    assert_eq!(listed(&app, &t.clerk, "items", "view=mine").await, [1, 2, 3, 4, 6, 7]);
    assert_eq!(
        refused_message(&app, &t.sneaky, "/resources/items?view=mine", 403).await,
        "You can't use view `mine`."
    );
}
