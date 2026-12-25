//! A belongs-to declared sortable and searchable whose target has no title column a plan can read
//! keeps sorting and searching by its key: boot passes, nothing about it is a new error.

use crate::common;

use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::db::{Values, col};
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// A target with no text column: no title field.
#[model(table = "m38_marks")]
#[derive(Admin)]
pub struct Mark {
    pub id: i64,
}

#[backroom::resource]
impl ModelResource for Mark {
    fn options(o: &mut Options<Self>) {
        o.slug("marks");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A target whose title is redacted.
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
        f.field(Vendor::name).redact();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m38_tasks")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Task {
    fn options(o: &mut Options<Self>) {
        o.slug("tasks").search((Task::title, Task::vendor_id));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Task::vendor_id).sortable(true).searchable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// `m38_bookings.vendor_id` pointed at marks (no title).
#[model(table = "m38_bookings")]
#[derive(Admin)]
pub struct Booking {
    pub id: i64,
    pub guest: String,
    pub nights: i64,
    pub rate: i64,
    pub status: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Mark>>,
}

#[backroom::resource]
impl ModelResource for Booking {
    fn options(o: &mut Options<Self>) {
        o.slug("bookings").search((Booking::guest, Booking::vendor_id));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Booking::vendor_id).sortable(true).searchable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A target whose title is a JSON column.
#[model(table = "m38_items")]
#[derive(Admin)]
pub struct MetaItem {
    pub id: i64,
    pub label: String,
    pub meta: Option<serde_json::Value>,
}

#[backroom::resource]
impl ModelResource for MetaItem {
    fn options(o: &mut Options<Self>) {
        o.slug("meta_items").title(MetaItem::meta);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// `m38_tasks.vendor_id` pointed at items titled by JSON.
#[model(table = "m38_tasks")]
#[derive(Admin)]
pub struct JsonTask {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<MetaItem>>,
}

#[backroom::resource]
impl ModelResource for JsonTask {
    fn options(o: &mut Options<Self>) {
        // Searched by the belongs-to alone: a match on the task's own key can't stand in for one.
        o.slug("json_tasks").search((JsonTask::vendor_id,));
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(JsonTask::vendor_id).sortable(true).searchable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn ids(app: &Application, token: &str, url: &str) -> Vec<Value> {
    let response = app.get(format!("{API}{url}")).token(token).await;
    response.assert_ok();
    response.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["vendor_id"].clone())
        .collect()
}

/// Vendors `Zeta` then `Alpha` (keys in the other order from names), a task on each; marks 1 and 2,
/// a booking on each.
async fn seed(app: &Application) -> (i64, i64) {
    app.scope(async || -> laravel::Result<(i64, i64)> {
        common::insert_rows(
            "m38_vendors",
            ["Zeta", "Alpha"]
                .into_iter()
                .map(|name| Values::new().set("name", name.to_owned()).set("region", "n".to_owned()))
                .collect(),
        )
        .await?;
        let id = async |name: &str| {
            laravel::db::table("m38_vendors")
                .filter(col("name").eq(name))
                .value::<i64>("id")
                .await
                .map(|id| id.expect("a vendor"))
        };
        let (zeta, alpha) = (id("Zeta").await?, id("Alpha").await?);
        common::insert_rows(
            "m38_tasks",
            [(zeta, "first"), (alpha, "second")]
                .into_iter()
                .map(|(vendor, title)| {
                    Values::new()
                        .set("title", title.to_owned())
                        .set("status", "open".to_owned())
                        .set("vendor_id", vendor)
                })
                .collect(),
        )
        .await?;
        common::insert_rows("m38_marks", vec![Values::new().set("note", "x".to_owned()); 2]).await?;
        let marks: Vec<i64> = laravel::db::table("m38_marks")
            .order_by(col("id").asc())
            .pluck::<i64>("id")
            .await?;
        common::insert_rows(
            "m38_bookings",
            marks
                .iter()
                .rev()
                .map(|mark| {
                    Values::new()
                        .set("guest", "g".to_owned())
                        .set("nights", 1_i64)
                        .set("rate", 1_i64)
                        .set("status", "new".to_owned())
                        .set("vendor_id", *mark)
                })
                .collect(),
        )
        .await?;
        Ok((zeta, alpha))
    })
    .await
    .expect("seed")
}

/// A redacted title: by key, and an exact key search still matches.
#[laravel::test(app = app)]
async fn a_redacted_title_keeps_the_key(app: Application) {
    let (zeta, alpha) = seed(&app).await;
    let token = admin(&app).await;
    assert_eq!(
        ids(&app, &token, "/resources/tasks?sort=vendor_id").await,
        [json!(zeta), json!(alpha)]
    );
    assert_eq!(
        ids(&app, &token, &format!("/resources/tasks?q={alpha}")).await,
        [json!(alpha)]
    );
    assert!(ids(&app, &token, "/resources/tasks?q=alp").await.is_empty());
}

/// A JSON title: by key. The items' JSON runs the other way from their keys, so an order by it
/// would show, and the tasks are searched by the belongs-to alone.
#[laravel::test(app = app)]
async fn a_json_title_keeps_the_key(app: Application) {
    let (first, second) = app
        .scope(async || -> laravel::Result<(i64, i64)> {
            common::insert_rows(
                "m38_items",
                [("one", "zz"), ("two", "aa")]
                    .into_iter()
                    .map(|(label, meta)| {
                        Values::new()
                            .set("label", label.to_owned())
                            .set("meta", json!({ "k": meta }))
                    })
                    .collect(),
            )
            .await?;
            let id = async |label: &str| {
                laravel::db::table("m38_items")
                    .filter(col("label").eq(label))
                    .value::<i64>("id")
                    .await
                    .map(|id| id.expect("an item"))
            };
            let (first, second) = (id("one").await?, id("two").await?);
            common::insert_rows(
                "m38_tasks",
                [(first, "j1"), (second, "j2")]
                    .into_iter()
                    .map(|(item, title)| {
                        Values::new()
                            .set("title", title.to_owned())
                            .set("status", "open".to_owned())
                            .set("vendor_id", item)
                    })
                    .collect(),
            )
            .await?;
            Ok((first, second))
        })
        .await
        .expect("seed");
    assert!(first < second);
    let token = admin(&app).await;
    assert_eq!(
        ids(&app, &token, "/resources/json_tasks?sort=vendor_id").await,
        [json!(first), json!(second)]
    );
    assert_eq!(
        ids(&app, &token, "/resources/json_tasks?sort=-vendor_id").await,
        [json!(second), json!(first)]
    );
    assert_eq!(
        ids(&app, &token, &format!("/resources/json_tasks?q={second}")).await,
        [json!(second)]
    );
}

/// A target without a title field: by key.
#[laravel::test(app = app)]
async fn a_target_without_a_title_keeps_the_key(app: Application) {
    seed(&app).await;
    let token = admin(&app).await;
    let sorted = ids(&app, &token, "/resources/bookings?sort=vendor_id").await;
    let mut keys: Vec<i64> = sorted.iter().map(|id| id.as_i64().expect("a key")).collect();
    let unsorted = keys.clone();
    keys.sort_unstable();
    assert_eq!(keys, unsorted, "by key");
}

/// `inspect` says which one a field reads; the title reads never show among relation fields.
#[laravel::test(app = app)]
async fn inspect_says_title_or_key(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let actor = Actor::human("user:admin").roles(["admin"]);
        let tasks = backroom::inspect::inspect(&rt, "tasks", actor.clone())
            .await
            .expect("inspect");
        let field = |report: &Value, name: &str| {
            report["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .find(|field| field["name"] == name)
                .cloned()
                .expect("the field")
        };
        assert_eq!(field(&tasks, "vendor_id")["by"], "key");
        assert!(
            tasks["relations"].as_array().is_none_or(Vec::is_empty),
            "{}",
            tasks["relations"]
        );
        for slug in ["bookings", "json_tasks"] {
            let report = backroom::inspect::inspect(&rt, slug, actor.clone())
                .await
                .expect("inspect");
            assert_eq!(field(&report, "vendor_id")["by"], "key", "{slug}");
        }
    })
    .await;
}

/// A key fallback is a plain key field under every gate, the plan-free ones included: the `S`-local
/// `validate_list` and `can_sort` sort by it, and global search matches its key.
#[laravel::test(app = app)]
async fn a_key_fallback_sorts_and_searches_as_an_own_field(app: Application) {
    seed(&app).await;
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let ctx = rt.context(Actor::human("user:admin").roles(["admin"]), Surface::Api, "t");
    let res = rt.resource("bookings").expect("bookings");
    let mut request = ListRequest::default();
    request.sort = Some("vendor_id".into());
    let query = enforce::validate_list(res.as_ref(), &ctx, request).expect("sortable by its key");
    assert_eq!(query.sort.map(|sort| sort.field), Some("vendor_id".to_owned()));
    assert!(enforce::can_sort(res.as_ref(), &ctx.actor, "vendor_id"));

    // A mark whose key is long enough to search for (global search needs two characters), and a
    // booking on it.
    const MARK: i64 = 9871;
    app.scope(async || -> laravel::Result<()> {
        common::insert_rows(
            "m38_marks",
            vec![Values::new().set("id", MARK).set("note", "y".to_owned())],
        )
        .await?;
        common::insert_rows(
            "m38_bookings",
            vec![
                Values::new()
                    .set("guest", "h".to_owned())
                    .set("nights", 1_i64)
                    .set("rate", 1_i64)
                    .set("status", "new".to_owned())
                    .set("vendor_id", MARK),
            ],
        )
        .await
    })
    .await
    .expect("a mark");
    let token = admin(&app).await;
    let response = app
        .get(format!("{API}/resources/bookings?filters[vendor_id][eq]={MARK}"))
        .token(&token)
        .await;
    response.assert_ok();
    let booking = response.json()["data"][0]["id"].clone();
    assert!(booking.is_i64(), "{booking}");
    let response = app.get(format!("{API}/search?q={MARK}")).token(&token).await;
    response.assert_ok();
    let hits = response.json();
    let hits = hits["data"].as_array().expect("hits");
    assert!(
        hits.iter()
            .any(|hit| hit["resource"] == "bookings" && hit["id"] == booking),
        "booking {booking} by its mark: {hits:?}"
    );
}
