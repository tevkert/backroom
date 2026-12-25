//! Belongs-to fields declared sortable or searchable sort and search by their target's title,
//! through the target's relation plan: an actor without that plan gets exactly what an unsortable,
//! unsearchable field gives. A default sort keeps the key; a field nobody declared keeps today's
//! behaviour (no longer inferred sortable).

use crate::common;

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

#[model(table = "m38_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub region: String,
    pub active: bool,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::name).read_roles(["admin", "clerk", "blind", "nokey"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["clerk"], Ops::READ, field(Vendor::region).eq("n"))
            .allow(["noname", "nokey"], Ops::READ)
    }
}

#[model(table = "m38_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub label: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
    pub rank: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        o.slug("items").search((Item::label, Item::vendor_id));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Item::vendor_id)
            .sortable(true)
            .searchable(true)
            .nulls_last()
            .read_roles(["admin", "clerk", "blind", "noname"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "blind", "noname", "nokey"], Ops::READ)
    }
}

/// The same items with the belongs-to left as inferred.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct PlainItem {
    pub id: i64,
    pub label: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for PlainItem {
    fn options(o: &mut Options<Self>) {
        o.slug("plain_items");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The same items, searched by the vendor's name only.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct VendorSearchedItem {
    pub id: i64,
    pub label: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for VendorSearchedItem {
    fn options(o: &mut Options<Self>) {
        o.slug("vendor_searched_items").search((VendorSearchedItem::vendor_id,));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(VendorSearchedItem::vendor_id)
            .searchable(true)
            .read_roles(["admin", "clerk", "blind", "noname"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "blind", "noname", "nokey"], Ops::READ)
    }
}

/// The same items, sorted by the belongs-to by default only.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct DefaultItem {
    pub id: i64,
    pub label: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for DefaultItem {
    fn options(o: &mut Options<Self>) {
        o.slug("default_items")
            .default_sort(DefaultItem::vendor_id, Direction::Asc);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Sorted by the belongs-to by default, and declared sortable.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct BothItem {
    pub id: i64,
    pub label: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
}

#[backroom::resource]
impl ModelResource for BothItem {
    fn options(o: &mut Options<Self>) {
        o.slug("both_items").default_sort(BothItem::vendor_id, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(BothItem::vendor_id).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// Vendors Zeta (`n`), Alpha (`s`), Mid (`n`), inserted in that order so their keys run the other
/// way from their names; items `a`→Zeta, `b`→Alpha, `c`→Mid, `d`→none.
async fn seed(app: &Application) -> Vec<i64> {
    app.scope(async || -> laravel::Result<Vec<i64>> {
        common::insert_rows(
            "m38_vendors",
            [("Zeta", "n"), ("Alpha", "s"), ("Mid", "n")]
                .into_iter()
                .map(|(name, region)| {
                    Values::new()
                        .set("name", name.to_owned())
                        .set("region", region.to_owned())
                })
                .collect(),
        )
        .await?;
        let mut ids = Vec::new();
        for name in ["Zeta", "Alpha", "Mid"] {
            let id = laravel::db::table("m38_vendors")
                .filter(col("name").eq(name))
                .value::<i64>("id")
                .await?
                .expect("a vendor");
            ids.push(id);
        }
        common::insert_rows(
            "m38_items",
            [
                ("a", Some(ids[0])),
                ("b", Some(ids[1])),
                ("c", Some(ids[2])),
                ("d", None),
            ]
            .into_iter()
            .map(|(label, vendor)| Values::new().set("label", label.to_owned()).set("vendor_id", vendor))
            .collect(),
        )
        .await?;
        Ok(ids)
    })
    .await
    .expect("seed")
}

async fn token(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

async fn labels(app: &Application, token: &str, url: &str) -> Vec<String> {
    let response = app.get(format!("{API}{url}")).token(token).await;
    response.assert_ok();
    response.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["label"].as_str().expect("a label").to_owned())
        .collect()
}

fn manifest_field(schema: &Value, slug: &str, name: &str) -> Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .expect("the resource")["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .cloned()
        .unwrap_or(Value::Null)
}

/// What an actor without a plan gets for the field: the unsortable field's `403`, `sortable` and
/// `searchable` absent from the manifest.
async fn assert_like_unsortable(app: &Application, token: &str) {
    let response = app
        .get(format!("{API}/resources/items?sort=vendor_id"))
        .token(token)
        .await;
    response.assert_status(403);
    assert_eq!(response.json()["error"]["message"], "You can't sort by `vendor_id`.");
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    let field = manifest_field(&schema, "items", "vendor_id");
    assert!(field["x-admin"].get("sortable").is_none(), "{field}");
    assert!(field["x-admin"].get("searchable").is_none(), "{field}");
}

#[laravel::test(app = app)]
async fn a_declared_belongs_to_sorts_by_the_targets_title(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    assert_eq!(
        labels(&app, &admin, "/resources/items?sort=vendor_id").await,
        ["b", "c", "a", "d"]
    );
    assert_eq!(
        labels(&app, &admin, "/resources/items?sort=-vendor_id").await,
        ["a", "c", "b", "d"]
    );
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let field = manifest_field(&schema, "items", "vendor_id");
    assert_eq!(field["x-admin"]["sortable"], true, "{field}");
    assert_eq!(field["x-admin"]["searchable"], true, "{field}");
}

#[laravel::test(app = app)]
async fn a_declared_belongs_to_searches_the_title_not_the_key(app: Application) {
    let ids = seed(&app).await;
    let admin = token(&app, "admin").await;
    assert_eq!(labels(&app, &admin, "/resources/items?q=alp").await, ["b"]);
    let key = ids[1].to_string();
    assert!(
        labels(&app, &admin, &format!("/resources/items?q={key}"))
            .await
            .is_empty()
    );
}

/// An unreadable field, the hop and an unreadable via column: no key, no target list, no title:
/// the unsortable field's answers.
#[laravel::test(app = app)]
async fn without_a_plan_the_field_is_unsortable_and_unsearchable(app: Application) {
    seed(&app).await;
    for role in ["blind", "noname", "nokey"] {
        let token = token(&app, role).await;
        assert_like_unsortable(&app, &token).await;
        assert!(
            labels(&app, &token, "/resources/items?q=alp").await.is_empty(),
            "{role}"
        );
    }
}

/// A target outside the actor's `List` scope sorts as `NULL` and never matches a search.
#[laravel::test(app = app)]
async fn a_hidden_target_sorts_as_null_and_matches_nothing(app: Application) {
    seed(&app).await;
    let clerk = token(&app, "clerk").await;
    assert_eq!(
        labels(&app, &clerk, "/resources/items?sort=vendor_id").await,
        ["c", "a", "b", "d"]
    );
    assert!(labels(&app, &clerk, "/resources/items?q=alp").await.is_empty());
    assert_eq!(labels(&app, &clerk, "/resources/items?q=mid").await, ["c"]);
}

/// Not declared: no longer sortable by inference, and searched as before.
#[laravel::test(app = app)]
async fn an_undeclared_belongs_to_isnt_sortable(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    let response = app
        .get(format!("{API}/resources/plain_items?sort=vendor_id"))
        .token(&admin)
        .await;
    response.assert_status(403);
}

/// A default sort by a belongs-to boots and orders by the key; declared sortable too, explicit
/// sorts use the title while the default keeps the key.
#[laravel::test(app = app)]
async fn a_default_sort_keeps_the_key(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    let by_key = labels(&app, &admin, "/resources/default_items").await;
    let both = labels(&app, &admin, "/resources/both_items").await;
    let nulls_first = common::driver() != laravel::db::Driver::Postgres;
    let expected: &[&str] = if nulls_first {
        &["d", "a", "b", "c"]
    } else {
        &["a", "b", "c", "d"]
    };
    assert_eq!(by_key, expected);
    assert_eq!(both, expected);
    let titled = labels(&app, &admin, "/resources/both_items?sort=vendor_id").await;
    let expected: &[&str] = if nulls_first {
        &["d", "b", "c", "a"]
    } else {
        &["b", "c", "a", "d"]
    };
    assert_eq!(titled, expected);
}

/// Export orders a title-sorted belongs-to by its key (a derived sort can't export), and an actor
/// without a plan gets the sort's `403` there too.
#[laravel::test(app = app)]
async fn an_export_orders_by_the_key(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    let response = app
        .get(format!("{API}/resources/items/export?sort=vendor_id&format=jsonl"))
        .token(&admin)
        .await;
    response.assert_ok();
    let body = response.text();
    let labels: Vec<String> = body
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("json")["label"]
                .as_str()
                .expect("label")
                .to_owned()
        })
        .collect();
    // By key, with the field's `nulls_last`.
    assert_eq!(labels, ["a", "b", "c", "d"], "{body}");
    let blind = token(&app, "blind").await;
    app.get(format!("{API}/resources/items/export?sort=vendor_id&format=jsonl"))
        .token(&blind)
        .await
        .assert_status(403);
}

/// Global search runs without relation plans: a title-searched belongs-to isn't in it.
#[laravel::test(app = app)]
async fn global_search_skips_a_title_searched_belongs_to(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    let response = app.get(format!("{API}/search?q=alpha")).token(&admin).await;
    response.assert_ok();
    let hits = response.json();
    let hits = hits["data"].as_array().expect("hits");
    assert!(
        hits.iter()
            .all(|hit| hit["resource"] != "items" && hit["resource"] != "vendor_searched_items"),
        "{hits:?}"
    );
    assert!(hits.iter().any(|hit| hit["resource"] == "vendors"), "{hits:?}");
}

#[laravel::test(app = app)]
async fn a_narrowed_toolset_offers_search_only_for_a_search_it_runs(app: Application) {
    let names = |slug: &'static str| {
        app.scope(async move || {
            let rt = backroom::panel().await.expect("panel runtime");
            let ctx = rt.context(Actor::human("user:admin").roles(["admin"]), Surface::Api, "t");
            backroom::tools::Toolset::new(&rt, &ctx)
                .resources([slug])
                .list()
                .await
                .map(|tools| tools.into_iter().map(|tool| tool.name).collect::<Vec<_>>())
        })
    };
    // Its only search field is a title search, which global search doesn't run.
    let title_only = names("vendor_searched_items").await.expect("tools");
    assert!(!title_only.iter().any(|name| name == "search"), "{title_only:?}");
    let vendors = names("vendors").await.expect("tools");
    assert!(vendors.iter().any(|name| name == "search"), "{vendors:?}");
}

/// `inspect` shows a title read as `by: title`, never among the relation fields.
#[laravel::test(app = app)]
async fn inspect_shows_the_title_read_apart_from_relation_fields(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let actor = Actor::human("user:admin").roles(["admin"]);
        let report = backroom::inspect::inspect(&rt, "items", actor).await.expect("inspect");
        let vendor = report["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["name"] == "vendor_id")
            .cloned()
            .expect("vendor_id");
        assert_eq!(vendor["by"], "title");
        assert_eq!(vendor["sortable"], true);
        assert_eq!(vendor["nulls"], "last");
        let relations = report["relations"].to_string();
        assert!(!relations.contains("vendor_id:"), "{relations}");
    })
    .await;
}

/// `inspect`'s list settings give a title-searched belongs-to the title's search mode, and none to
/// an actor without the target's plan.
#[laravel::test(app = app)]
async fn inspect_names_a_title_search_mode_only_with_a_plan(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let mode = |role: &'static str| {
        let rt = rt.clone();
        app.scope(async move || {
            let actor = Actor::human(format!("user:{role}")).roles([role]);
            let report = backroom::inspect::inspect(&rt, "vendor_searched_items", actor)
                .await
                .expect("inspect");
            let field = report["lists"]["fields"]
                .as_array()
                .unwrap_or_else(|| panic!("list fields in {report}"))
                .iter()
                .find(|field| field["name"] == "vendor_id")
                .cloned()
                .unwrap_or_else(|| panic!("vendor_id in {report}"));
            field.get("search_mode").cloned()
        })
    };
    assert_eq!(mode("admin").await, Some(Value::from("contains")));
    assert_eq!(mode("blind").await, None, "no plan, no title search");
}

/// MCP's list tool offers `q` for a title-searched belongs-to only through the actor's plan (here
/// the only searched field, so no `q` at all without one), and names the title's search mode.
#[laravel::test(app = app)]
async fn the_list_tool_offers_a_title_search_only_with_a_plan(app: Application) {
    let list_schema = async |role: &str| {
        let token = common::agent_of(&app, &token(&app, role).await).await;
        let tools = common::mcp_tools(&app, &token).await;
        tools
            .iter()
            .find(|tool| tool["name"] == "vendor_searched_items_list")
            .unwrap_or_else(|| panic!("{role}: no list tool"))["inputSchema"]
            .clone()
    };
    for role in ["blind", "noname", "nokey"] {
        let schema = list_schema(role).await;
        assert!(schema["properties"].get("q").is_none(), "{role}: {schema}");
    }
    let schema = list_schema("admin").await;
    let q = schema["properties"]["q"]["description"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(q.contains("(contains)") && !q.contains("exact"), "{q}");
}
