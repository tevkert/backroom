//! Portable null placement: `.nulls_last()` / `.nulls_first()` put `NULL`s in the same place in
//! both directions on every database, for own and via fields, with the key as the tie-breaker.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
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
impl ModelResource for Vendor {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        o.slug("items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Item::rank).sortable(true).nulls_last();
        f.via("region", Item::vendor_id, Vendor::region)
            .sortable(true)
            .nulls_last();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The same items, with `NULL`s first.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct FirstItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
}

#[backroom::resource]
impl ModelResource for FirstItem {
    fn options(o: &mut Options<Self>) {
        o.slug("first_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(FirstItem::rank).sortable(true).nulls_first();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The same items, in each database's own order.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct NativeItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
}

#[backroom::resource]
impl ModelResource for NativeItem {
    fn options(o: &mut Options<Self>) {
        o.slug("native_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(NativeItem::rank).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// Labels `a`..`f`: ranks 2, none, 1, none, 3, none; vendors in regions `n`, `s`, none, `n`, none, `s`.
async fn seed(app: &Application) {
    app.scope(async || -> laravel::Result<()> {
        common::insert_rows(
            "m38_vendors",
            vec![
                Values::new()
                    .set("name", "North".to_owned())
                    .set("region", "n".to_owned()),
                Values::new()
                    .set("name", "South".to_owned())
                    .set("region", "s".to_owned()),
            ],
        )
        .await?;
        let north = laravel::db::table("m38_vendors")
            .filter(laravel::db::col("region").eq("n"))
            .value::<i64>("id")
            .await?
            .expect("north");
        let south = laravel::db::table("m38_vendors")
            .filter(laravel::db::col("region").eq("s"))
            .value::<i64>("id")
            .await?
            .expect("south");
        let rows = [
            ("a", Some(2), Some(north)),
            ("b", None, Some(south)),
            ("c", Some(1), None),
            ("d", None, Some(north)),
            ("e", Some(3), None),
            ("f", None, Some(south)),
        ];
        common::insert_rows(
            "m38_items",
            rows.into_iter()
                .map(|(label, rank, vendor)| {
                    Values::new()
                        .set("label", label.to_owned())
                        .set("rank", rank)
                        .set("vendor_id", vendor)
                })
                .collect(),
        )
        .await
    })
    .await
    .expect("seed");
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

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// Ties (the `NULL`s) break by key in the sort's direction: inserted in label order, so by label.
#[laravel::test(app = app)]
async fn nulls_last_holds_in_both_directions(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        labels(&app, &token, "/resources/items?sort=rank").await,
        ["c", "a", "e", "b", "d", "f"]
    );
    assert_eq!(
        labels(&app, &token, "/resources/items?sort=-rank").await,
        ["e", "a", "c", "f", "d", "b"]
    );
}

#[laravel::test(app = app)]
async fn nulls_first_holds_in_both_directions(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        labels(&app, &token, "/resources/first_items?sort=rank").await,
        ["b", "d", "f", "c", "a", "e"]
    );
    assert_eq!(
        labels(&app, &token, "/resources/first_items?sort=-rank").await,
        ["f", "d", "b", "e", "a", "c"]
    );
}

/// Without a placement each database keeps its own order: PostgreSQL puts `NULL`s last ascending,
/// the others first.
#[laravel::test(app = app)]
async fn without_a_placement_the_database_keeps_its_own_order(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    let ascending = labels(&app, &token, "/resources/native_items?sort=rank").await;
    let descending = labels(&app, &token, "/resources/native_items?sort=-rank").await;
    if common::driver() == laravel::db::Driver::Postgres {
        assert_eq!(ascending, ["c", "a", "e", "b", "d", "f"]);
        assert_eq!(descending, ["f", "d", "b", "e", "a", "c"]);
    } else {
        assert_eq!(ascending, ["b", "d", "f", "c", "a", "e"]);
        assert_eq!(descending, ["e", "a", "c", "f", "d", "b"]);
    }
}

/// A via field's sort places the rows without a target as declared.
#[laravel::test(app = app)]
async fn a_via_sort_places_missing_targets_last(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        labels(&app, &token, "/resources/items?sort=region").await,
        ["a", "d", "b", "f", "c", "e"]
    );
    assert_eq!(
        labels(&app, &token, "/resources/items?sort=-region").await,
        ["f", "b", "d", "a", "e", "c"]
    );
}

/// Pages across the `NULL` boundary neither repeat nor skip a row.
#[laravel::test(app = app)]
async fn pages_across_the_nulls_repeat_and_skip_nothing(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    let mut seen = Vec::new();
    for page in 1..=3 {
        seen.extend(
            labels(
                &app,
                &token,
                &format!("/resources/items?sort=-rank&per_page=2&page={page}"),
            )
            .await,
        );
    }
    assert_eq!(seen, ["e", "a", "c", "f", "d", "b"]);
}

/// An export by a nullable sort with a placement reads offset chunks (a keyset can't hold a `NULL`)
/// and writes every row once.
#[laravel::test(app = app)]
async fn an_export_by_a_placed_sort_writes_every_row_once(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    let response = app
        .get(format!("{API}/resources/items/export?sort=rank&format=jsonl"))
        .token(&token)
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
    assert_eq!(labels, ["c", "a", "e", "b", "d", "f"], "{body}");
}

/// What a custom store reads: the placement is on the field, not on the sort.
#[laravel::test(app = app)]
async fn the_placement_is_on_the_field(app: Application) {
    let rt = app
        .scope(async || laravel::resolve::<backroom::PanelRegistry>().await)
        .await
        .expect("registry")
        .default_panel()
        .clone();
    let res = rt.resource("items").expect("items");
    assert_eq!(
        res.field("rank").and_then(|field| field.nulls),
        Some(backroom::Nulls::Last)
    );
    assert_eq!(res.field("label").and_then(|field| field.nulls), None);
}
