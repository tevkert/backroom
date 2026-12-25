use crate::common;
use backroom::prelude::*;
use laravel::{
    model::{BelongsTo, create, model},
    testing::prelude::*,
};
use serde_json::{Value, json};

#[model(table = "m28b_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub country: String,
    pub city: String,
    pub active: bool,
    pub secret: Option<String>,
}
#[backroom::resource]
impl ModelResource for Supplier {
    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::country).read_roles(["admin"]);
    }
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ)
    }
}

#[model(table = "m28b_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub supplier_id: Option<i64>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
}
#[backroom::resource]
impl ModelResource for Product {
    fn options(o: &mut Options<Self>) {
        o.large_table();
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::name).searchable(true).filterable(true).sortable(true);
        f.field(Product::supplier_id).filterable(true);
        f.via("country", Product::supplier_id, Supplier::country)
            .sortable(true)
            .filterable(true);
    }
    fn views() -> Views<Self> {
        views![
            View::new("compact", "Compact").list_columns(Product::name),
            View::new("location", "Location").list_columns("country"),
            View::new("private", "Private").roles(["admin"])
        ]
    }
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk", "staff"], Ops::READ)
    }
}
fn list(id: &str) -> ResourceList {
    ResourceList::new(id, "products")
}
fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .discover(module_path!())
            .dashboard(|d| {
                d.resource_list(
                    list("matches")
                        .view("compact")
                        .label("Matches")
                        .per_page(1)
                        .sort("-id")
                        .filter("name", "eq", "A & B"),
                )
                .resource_list(list("sort").sort("-country"))
                .resource_list(list("condition").filter("country", "eq", "ES"))
                .resource_list(list("private").view("private"))
                .resource_list(list("projection").view("location").columns(["country"]))
                .resource_list(list("both").columns(["country", "name"]))
                .resource_list(list("inherited").view("location"))
            })
            .page(Page::new("other", "Other").resource_list(list("matches").columns(["name"]))),
    )
    .create()
}
#[laravel::test(app=app)]
async fn live_projection_keeps_list_only_boards_and_never_broadens_conditions(app: Application) {
    for (id, role) in [("user:1", "admin"), ("user:2", "clerk"), ("user:3", "staff")] {
        let token = common::token(&app, id, ActorKind::Human, &[role]).await;
        let schema = app.get("/api/admin/v2/schema").token(&token).await.assert_ok().json();
        let lists = schema["dashboard"]["resource_lists"].as_array().unwrap();
        let ids: Vec<_> = lists.iter().map(|l| l["id"].as_str().unwrap()).collect();
        if role == "admin" {
            assert_eq!(
                ids,
                [
                    "matches",
                    "sort",
                    "condition",
                    "private",
                    "projection",
                    "both",
                    "inherited"
                ]
            );
            assert_eq!(lists.last().unwrap()["columns"], json!(["country"]));
        } else {
            assert_eq!(ids, ["matches", "both", "inherited"]);
            assert!(lists[2].get("columns").is_none());
            assert_eq!(lists[2]["query"], "view=location");
            assert_eq!(lists[1]["columns"], json!(["name"]));
        }
        let first = &lists[0];
        assert_eq!(first["label"], "Matches");
        assert_eq!(first["columns"], json!(["name"]));
        assert_eq!(first["per_page"], 1);
        assert_eq!(first["search"], true);
        assert_eq!(
            schema["pages"][0]["sections"][0]["resource_lists"][0]["id"], "matches",
            "{}",
            schema["pages"]
        );
    }
}
#[laravel::test(app=app)]
async fn list_query_round_trips_and_pages(app: Application) {
    app.scope(async || {
        for name in ["A & B", "A & B", "Different"] {
            create!(Product {
                name: name,
                supplier_id: None::<i64>
            })
            .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = app.get("/api/admin/v2/schema").token(&token).await.assert_ok().json();
    let query = schema["dashboard"]["resource_lists"][0]["query"].as_str().unwrap();
    assert_eq!(query, "view=compact&sort=-id&filter%5Bname%5D%5Beq%5D=A+%26+B");
    let get = async |suffix: &str| {
        app.get(format!(
            "/api/admin/v2/resources/products?{query}&per_page=1&count=false{suffix}"
        ))
        .token(&token)
        .await
        .assert_ok()
        .json()
    };
    let first = get("").await;
    let next = first["next_cursor"].as_str().unwrap();
    let second = get(&format!("&cursor={next}")).await;
    assert_eq!(second["data"], get("&page=2").await["data"]);
    assert_ne!(first["data"], second["data"]);
    assert_eq!(second["data"][0]["name"], "A & B");
}

#[laravel::test]
async fn bad_boards_fail_at_boot() {
    for bad in [
        ResourceList::new("bad", "missing"),
        list("bad").view("nope"),
        list("bad").sort("missing"),
        list("bad").filter("name", "neq", "x"),
        list("bad").filter("supplier_id", "gt", "1"),
        list("bad").filter("country", "ne", "FR"),
        list("bad").columns(["nope"]),
        list("bad").per_page(0),
        list("bad").per_page(51),
        list("one"),
    ] {
        let panel = BackroomPanel::new("main")
            .admin_roles(["admin"])
            .discover(module_path!())
            .dashboard(move |d| d.resource_list(list("one")).resource_list(bad));
        let err = common::configure_with(panel)
            .create()
            .boot()
            .await
            .expect_err("bad list")
            .to_string();
        assert!(err.contains("resource list"), "{err}");
    }
    let panel = BackroomPanel::new("main")
        .admin_roles(["admin"])
        .discover(module_path!())
        .page(Page::new("bad", "Bad").resource_list(list("bad")).rows(2));
    assert!(common::configure_with(panel).create().boot().await.is_err());
}
fn plain() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .discover(module_path!())
            .dashboard(|d| d),
    )
    .create()
}
#[laravel::test(app=plain)]
async fn no_resource_lists_keeps_the_empty_board_bytes(app: Application) {
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let reply = app.get("/api/admin/v2/schema").token(&token).await;
    let etag = reply.header("etag").unwrap();
    let board: Value = reply.json()["dashboard"].clone();
    assert_eq!(
        board,
        json!({"columns":4,"flow":"dense","poll":null,"filters":[],"items":[]})
    );
    app.get("/api/admin/v2/schema")
        .token(&token)
        .header("If-None-Match", etag)
        .await
        .assert_status(304);
}
