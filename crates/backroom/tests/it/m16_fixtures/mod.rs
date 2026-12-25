//! Relation fixture models: the documented example as written (only the tables are prefixed `m16_`, since the
//! shared test migrations already have `articles`, `tags` and `categories`). Use it with
//! `use crate::m16_fixtures;` next to `use crate::common;`; the panel discovers it with
//! `.discover(m16_fixtures::MODULE)` next to `.discover(module_path!())`.
#![allow(dead_code)]

use backroom::prelude::*;
use laravel::model::{BelongsTo, BelongsToMany, join_row, model};
use laravel::time::Timestamp;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

#[model(table = "m16_articles")]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
    #[belongs_to_many(table = "article_related", related_join_key = "related_id")]
    pub related_articles: BelongsToMany<Article>,
}

#[model(table = "m16_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    #[default]
    pub featured: bool, // migration: boolean, default false
}

#[model(table = "m16_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    #[belongs_to_many]
    pub categories: BelongsToMany<Category, Placement>,
}

#[model(table = "m16_categories")]
#[derive(Admin)]
pub struct Category {
    pub id: i64,
    pub name: String,
    #[belongs_to_many]
    pub products: BelongsToMany<Product, Placement>,
}

#[join_row(table = "category_product")]
pub struct Placement {
    #[default]
    pub position: i32, // migration: integer, default 0
    pub created_at: Timestamp,
}

// admin/articles.rs
#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        f.many(Article::tags).show_on_index().max_items(20);
        f.many(Article::related_articles).read_only(); // self-relation: read-only
        // Agents see which rows a predicate keeps; lists combine a view with a chip.
        f.field(Article::id);
        f.field(Article::title).filterable(true);
    }

    // The example filter and view: relation predicates in static clauses.
    fn filters() -> Filters<Self> {
        filters![
            Filter::toggle("featured_tag", || Clause::has(
                Article::tags,
                field(Tag::featured).eq(true)
            ))
            .label("Has a featured tag")
            .agent(),
        ]
    }

    fn views() -> Views<Self> {
        views![
            View::new("untagged", "Untagged")
                .filter(Clause::doesnt_have(Article::tags, Clause::all()))
                .badge(Tone::Warning)
        ]
    }

    // `writer` lists articles and the tags it may see (not `secret`); `blind` lists articles but
    // not tags, so every relation filter and view over tags is unavailable to it.
    fn policy() -> Policy<Self> {
        Policy::admins().allow(TAG_READERS, Ops::READ)
    }
}

/// The roles reading articles in the predicate example.
pub const TAG_READERS: [&str; 2] = ["writer", "blind"];

// admin/tags.rs
#[backroom::resource]
impl ModelResource for Tag {
    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name);
        f.field(Tag::featured);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["writer"], Ops::LIST | Ops::GET, field(Tag::name).ne("secret"))
    }
}

// admin/products.rs: a tab, the writable side of `category_product`
#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.many(Product::categories)
            .as_tab()
            .pivot((Placement::position, Placement::created_at))
            .write_roles(["admin", "ops"]);
    }
}

// admin/categories.rs: the inverse side, read-only (one writable declaration per pivot)
#[backroom::resource]
impl ModelResource for Category {
    fn fields(f: &mut Fields<Self>) {
        f.many(Category::products).as_tab().read_only();
    }
}

// --- Query-shape fixtures (the plan and its SQL) -------------------------------------------------
//
// Roles: `admin` reads everything; `staff` reads inside scopes (hidden goods, `secret` suppliers,
// hidden notes and other tenants' labels are out); `keeper` is staff with trash access on suppliers
// and goods; `nolist` may open goods but not list them. Agents read only `agent_read` fields.

/// Every non-admin reading role.
pub const READERS: [&str; 3] = ["staff", "keeper", "nolist"];

#[model(table = "m16_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub region: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::id);
        f.field(Supplier::name);
        f.field(Supplier::region);
        f.count("goods", Good::supplier_id);
        f.sum("units", Good::supplier_id, Good::stock);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(READERS, Ops::LIST | Ops::GET, field(Supplier::region).ne("secret"))
            .allow(["keeper"], Ops::RESTORE)
    }
}

#[model(table = "m16_goods")]
#[derive(Admin)]
pub struct Good {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub stock: i64,
    pub hidden: bool,
    pub supplier_id: Option<i64>,
    pub deleted_at: Option<Timestamp>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
}

#[backroom::resource]
impl ModelResource for Good {
    fn fields(f: &mut Fields<Self>) {
        f.field(Good::id);
        f.field(Good::name).human_only();
        f.field(Good::code).read_roles(["admin"]);
        f.field(Good::stock);
        f.field(Good::supplier_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["staff", "keeper"], Ops::LIST | Ops::GET, field(Good::hidden).eq(false))
            .allow(["keeper"], Ops::RESTORE)
            .allow(["nolist"], Ops::GET)
    }
}

#[model(table = "m16_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub good_id: Option<i64>,
    #[belongs_to]
    pub good: BelongsTo<Option<Good>>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::good_id);
        f.via("good_name", Order::good_id, Good::name)
            .sortable(true)
            .searchable(true);
        f.via("good_code", Order::good_id, Good::code);
        f.via("supplier_name", (Order::good_id, Good::supplier_id), Supplier::name)
            .sortable(true)
            .searchable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(READERS, Ops::READ)
    }
}

/// Docs ↔ labels through `doc_label`, whose rows carry their own `tenant_id`: an unqualified
/// `tenant_id` is ambiguous next to the label's.
#[model(table = "m16_docs")]
#[derive(Admin)]
pub struct Doc {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "doc_label")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Doc {
    fn fields(f: &mut Fields<Self>) {
        f.many(Doc::labels).read_only();
        f.count("label_count", Doc::labels);
        f.count("featured_labels", Doc::labels)
            .filter(field(Label::featured).eq(true));
        f.sum("label_weight", Doc::labels, Label::weight).human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(READERS, Ops::LIST | Ops::GET)
    }
}

#[model(table = "m16_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub tenant_id: i64,
    pub featured: bool,
    pub weight: i64,
}

#[backroom::resource]
impl ModelResource for Label {
    fn fields(f: &mut Fields<Self>) {
        f.field(Label::id);
        f.field(Label::name);
        f.field(Label::featured);
        f.field(Label::tenant_id);
    }

    fn policy() -> Policy<Self> {
        // An opaque scope written against the label's own (unqualified) column; `Get` is narrower
        // than `List` (no `blue`), so the eligible set is smaller than the display set.
        let tenant = || Clause::sql((Label::tenant_id,), laravel::db::col("tenant_id").eq(1));
        Policy::admins().scope(READERS, Ops::LIST, tenant()).scope(
            READERS,
            Ops::GET,
            tenant() & field(Label::name).ne("blue"),
        )
    }
}

/// A read-only self many-to-many with a scoped target, and a small `max_items` for the window.
#[model(table = "m16_notes")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub hidden: bool,
    #[belongs_to_many(table = "note_links", related_join_key = "linked_id")]
    pub links: BelongsToMany<Note>,
}

#[backroom::resource]
impl ModelResource for Note {
    fn fields(f: &mut Fields<Self>) {
        f.field(Note::id);
        f.many(Note::links).read_only().max_items(2);
        f.count("link_count", Note::links);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(READERS, Ops::LIST | Ops::GET, field(Note::hidden).eq(false))
    }
}

/// A source table literally named `__br_r1`: the allocator skips to `__br_r1_2`.
#[model(table = "__br_r1")]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub name: String,
    pub good_id: Option<i64>,
    #[belongs_to]
    pub good: BelongsTo<Option<Good>>,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn fields(f: &mut Fields<Self>) {
        f.via("good_name", Bin::good_id, Good::name);
        f.count("slots", Slot::bin_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(READERS, Ops::LIST | Ops::GET)
    }
}

#[model(table = "m16_slots")]
#[derive(Admin)]
pub struct Slot {
    pub id: i64,
    pub name: String,
    pub bin_id: Option<i64>,
    #[belongs_to]
    pub bin: BelongsTo<Option<Bin>>,
}

#[backroom::resource]
impl ModelResource for Slot {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(READERS, Ops::LIST | Ops::GET)
    }
}
