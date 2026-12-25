//! Boolean key-value maps,
//! `ManyPatch::columns`, `f.related`, `Filter::select` and `BackroomPanel::menu_order`.

use std::collections::BTreeMap;

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::db::{Json, Values};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

#[model(table = "m28a_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub score: i64,
    pub flags: Option<Json<BTreeMap<String, bool>>>,
    #[belongs_to_many(table = "m28a_post_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Post {
    fn options(o: &mut Options<Self>) {
        o.group("Content");
    }

    fn fields(f: &mut Fields<Self>) {
        f.many(Post::tags).as_tab().columns((Tag::name, Tag::color));
        f.related(Comment::post_id).label("Talk");
    }

    fn filters() -> Filters<Self> {
        filters![Filter::select(
            "band",
            [
                ("low", "Under 10", field(Post::score).lt(10)),
                ("high", "10 and up", field(Post::score).ge(10)),
            ],
        )]
    }
}

#[model(table = "m28a_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub slug: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn options(o: &mut Options<Self>) {
        o.group("Taxonomy");
    }
}

#[model(table = "m28a_comments")]
#[derive(Admin)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub body: String,
    #[belongs_to]
    pub post: BelongsTo<Post>,
}

#[backroom::resource]
impl ModelResource for Comment {
    fn options(o: &mut Options<Self>) {
        o.group("Content");
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).menu_order(["Taxonomy"])).create()
}

async fn schema(app: &Application, raw: &str) -> Value {
    let response = app.get(format!("{API}/schema")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn resource<'a>(schema: &'a Value, slug: &str) -> &'a Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("{slug} in {schema}"))
}

fn admin_of<'a>(resource: &'a Value, name: &str) -> &'a Value {
    &resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("{name} in {resource}"))["x-admin"]
}

#[laravel::test(app = app)]
async fn boolean_maps_are_key_value_fields(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = schema(&app, &admin).await;
    assert_eq!(admin_of(resource(&schema, "posts"), "flags")["kind"], "key_value");

    let made = app
        .post(format!("{API}/resources/posts"))
        .token(&admin)
        .json(json!({ "title": "One", "score": 1, "flags": { "beta": true, "dark": false } }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.json());
    assert_eq!(made.json()["data"]["flags"], json!({ "beta": true, "dark": false }));
    let wrong = app
        .post(format!("{API}/resources/posts"))
        .token(&admin)
        .json(json!({ "title": "Two", "score": 1, "flags": { "beta": "yes" } }))
        .await;
    assert_eq!(wrong.status(), 422, "{}", wrong.json());
}

#[laravel::test(app = app)]
async fn many_tab_columns_related_lists_and_menu_order_are_published(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = schema(&app, &admin).await;
    let posts = resource(&schema, "posts");
    assert_eq!(admin_of(posts, "tags")["many"]["columns"], json!(["name", "color"]));
    let related = posts["related"].as_array().expect("related");
    assert_eq!(related.len(), 2, "{related:?}");
    assert_eq!(related[0]["label"], "Talk", "`f.related`'s list");
    assert_eq!(related[0]["resource"], "comments", "{related:?}");
    assert_eq!(related[1]["key"], "many.tags");
    assert_eq!(
        related[1]["columns"],
        json!(["name", "color"]),
        "the many tab's columns"
    );
    assert_eq!(schema["panel"]["menu_order"], json!(["Taxonomy"]));
}

#[laravel::test(app = app)]
async fn a_select_filter_applies_the_chosen_options_clause(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.scope(async || {
        common::insert_rows(
            "m28a_posts",
            vec![
                Values::new().set("title", "Low").set("score", 3),
                Values::new().set("title", "High").set("score", 30),
            ],
        )
        .await
    })
    .await
    .expect("rows");

    let schema = schema(&app, &admin).await;
    let band = resource(&schema, "posts")["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .find(|filter| filter["name"] == "band")
        .cloned()
        .expect("band");
    assert_eq!(band["input_schema"]["enum"], json!(["low", "high"]));
    assert_eq!(
        band["input_schema"]["oneOf"][1],
        json!({ "const": "high", "title": "10 and up" })
    );

    let titles = |query: &'static str| {
        let (app, admin) = (&app, admin.clone());
        async move {
            let response = app.get(format!("{API}/resources/posts?{query}")).token(&admin).await;
            (response.status(), response.json())
        }
    };
    let (status, low) = titles("filter[band]=low").await;
    assert_eq!(status, 200, "{low}");
    assert_eq!(low["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(low["data"][0]["title"], "Low");
    let (_, high) = titles("filter[band]=high").await;
    assert_eq!(high["data"][0]["title"], "High");
    let (status, unknown) = titles("filter[band]=middle").await;
    assert_eq!(status, 422, "an unknown key is a bad filter value: {unknown}");
}
