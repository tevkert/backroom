//! The fixture example compiles as written (`tests/m16_fixtures`), boots, and
//! runs — the models, the join row, the migration's unique indexes, the `f.many` declarations, an
//! attach through laravel's `ManyToMany::attach`, and the read-only self-relation.

use crate::common;
use crate::m16_fixtures;

use std::any::TypeId;

use crate::m16_fixtures::{Article, Category, Placement, Product, Tag};
use backroom::model_resource::{DescribedRelation, RelationKind};
use backroom::prelude::*;
use backroom::{AdminModel, ManyMode, RelationDerived};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

const API: &str = "/api/admin/v2";

#[test]
fn the_derive_records_belongs_to_many_relations() {
    let relations = Article::descriptor().relations;
    assert_eq!(
        relations,
        [
            DescribedRelation {
                field: "tags",
                kind: RelationKind::BelongsToMany,
                target: TypeId::of::<Tag>(),
                target_name: "Tag",
            },
            DescribedRelation {
                field: "related_articles",
                kind: RelationKind::BelongsToMany,
                target: TypeId::of::<Article>(),
                target_name: "Article",
            },
        ]
    );
}

#[laravel::test(app = app)]
async fn section_7_1_boots_into_typed_many_hops(app: Application) {
    let rt = app
        .scope(async || {
            laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
        })
        .await
        .expect("runtime");
    // The example's own resources (`m16_fixtures` also holds the query-shape fixtures).
    let section_7_1: Vec<String> = rt
        .relation_lines()
        .into_iter()
        .filter(|line| {
            ["articles.", "categories.", "products."]
                .iter()
                .any(|slug| line.starts_with(slug))
        })
        .collect();
    assert_eq!(
        section_7_1,
        [
            "articles.tags: many field max 20 writable | articles -> article_tag(article_id, tag_id) -> tags",
            "articles.related_articles: many field max 50 read-only | articles -> article_related(article_id, \
             related_id) -> articles",
            "categories.products: many tab max 50 read-only | categories -> category_product(category_id, \
             product_id) -> products",
            "products.categories: many tab max 50 writable pivot [position, created_at] | products -> \
             category_product(product_id, category_id) -> categories",
        ]
    );

    let articles = rt.resource("articles").expect("articles");
    let tags = articles.field("tags").expect("tags");
    let FieldType::Many(many) = &tags.kind else {
        panic!("a many field: {tags:?}");
    };
    assert_eq!(
        (
            many.target_resource.as_str(),
            many.display_field.as_str(),
            many.mode,
            many.max_items
        ),
        ("tags", "name", ManyMode::Field, 20)
    );
    assert!(many.pivot.is_empty() && many.columns.is_empty());
    assert_eq!(tags.relation_derived, Some(RelationDerived::Many));
    assert!(tags.show_in_list && !tags.is_agent_hidden());
    assert!(
        tags.read_only && tags.hide_on_create && tags.hide_on_update,
        "relation writes come with deltas; the field is never a writable column"
    );
    assert!(!tags.sortable && !tags.filterable && !tags.searchable);

    let related = articles.field("related_articles").expect("related_articles");
    assert!(matches!(&related.kind, FieldType::Many(def) if def.target_resource == "articles"));

    let categories = rt
        .resource("products")
        .and_then(|res| res.field("categories"))
        .expect("products.categories");
    let FieldType::Many(def) = &categories.kind else {
        panic!("a many field: {categories:?}");
    };
    assert_eq!(def.mode, ManyMode::Tab);
    let pivot: Vec<_> = def
        .pivot
        .iter()
        .map(|column| {
            (
                column.name.as_str(),
                column.label.as_str(),
                &column.kind,
                column.nullable,
            )
        })
        .collect();
    assert_eq!(
        pivot,
        [
            ("position", "Position", &FieldType::Integer, false),
            ("created_at", "Created at", &FieldType::Timestamp, false),
        ]
    );
    assert_eq!(categories.write_roles, ["admin", "ops"]);
    assert!(!categories.show_in_list && !categories.list_optional);
}

#[laravel::test(app = app)]
async fn section_7_1_attaches_through_laravel(app: Application) {
    app.scope(async || {
        let hello = create!(Article { title: "Hello" }).await?;
        let other = create!(Article { title: "Other" }).await?;
        let rust = create!(Tag { name: "rust" }).await?;
        let laravel_tag = create!(Tag { name: "laravel" }).await?;

        hello.tags().attach([rust.id, laravel_tag.id]).await?;
        let names: Vec<String> = hello
            .tags()
            .query()
            .order_by(Tag::id)
            .get()
            .await?
            .into_iter()
            .map(|tag| tag.name)
            .collect();
        assert_eq!(names, ["rust", "laravel"]);
        assert!(
            hello.tags().attach([rust.id]).await.is_err(),
            "the unconditional unique index refuses a second link"
        );

        hello.related_articles().attach([other.id]).await?;
        let related: Vec<i64> = hello
            .related_articles()
            .query()
            .get()
            .await?
            .into_iter()
            .map(|article| article.id)
            .collect();
        assert_eq!(related, [other.id]);

        let mug = create!(Product { name: "Mug" }).await?;
        let kitchen = create!(Category { name: "Kitchen" }).await?;
        let gifts = create!(Category { name: "Gifts" }).await?;
        mug.categories()
            .attach((&kitchen, joined!(Placement { position: 3 })))
            .await?;
        mug.categories().attach([gifts.id]).await?;
        let positions: Vec<(String, i32)> = mug
            .categories()
            .joined()
            .query(|categories| categories.order_by(Category::id))
            .get()
            .await?
            .into_iter()
            .map(|category| (category.name.clone(), category.join.position))
            .collect();
        assert_eq!(positions, [("Kitchen".to_owned(), 3), ("Gifts".to_owned(), 0)]);
        let products: Vec<String> = kitchen
            .products()
            .query()
            .get()
            .await?
            .into_iter()
            .map(|product| product.name)
            .collect();
        assert_eq!(products, ["Mug"]);
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("attaches");
}

#[laravel::test(app = app)]
async fn many_fields_are_published_but_never_written_as_columns(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/articles"))
        .token(&admin)
        .json(json!({ "title": "Hello" }))
        .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].clone();

    let record = app
        .get(format!("{API}/resources/articles/records/{id}"))
        .token(&admin)
        .await;
    record.assert_ok();
    assert_eq!(record.json()["data"]["title"], "Hello");

    let refused = app
        .patch(format!("{API}/resources/articles/records/{id}"))
        .token(&admin)
        .json(json!({ "tags": [1] }))
        .await;
    assert!(
        refused.status().is_client_error(),
        "a many field isn't a column: {}",
        refused.text()
    );

    let list = app
        .get(format!("{API}/resources/articles?fields=title,tags"))
        .token(&admin)
        .await;
    list.assert_ok();

    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let articles = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "articles")
        .expect("articles")
        .clone();
    let tags = articles["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "tags")
        .expect("the tags field")
        .clone();
    assert_eq!(tags["x-admin"]["kind"], "many", "{tags}");
    assert_eq!(tags["type"], "array", "{tags}");
}
