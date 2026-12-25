//! Books with chapters ordered per book (`o.reorderable(position).within(book_id)`), categories
//! ordered as one list on a 32-bit position, the roles that reach them differently, and the
//! helpers the `m44_*` modules share.

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub const MODULE: &str = module_path!();
pub const API: &str = "/api/admin/v2";

#[model(table = "m44_books")]
#[derive(Admin)]
pub struct Book {
    pub id: i64,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for Book {
    fn fields(f: &mut Fields<Self>) {
        f.field(Book::title);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Book::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(ROLES, Ops::READ)
    }
}

/// Every role but `admin`.
pub const ROLES: [&str; 8] = [
    "editor", "reader", "scoped", "fixed", "nopos", "creator", "blind", "unopened",
];

#[model(table = "m44_chapters")]
#[derive(Admin)]
pub struct Chapter {
    pub id: i64,
    pub book_id: Option<i64>,
    #[belongs_to]
    pub book: BelongsTo<Option<Book>>,
    pub title: String,
    pub position: i64,
}

#[backroom::resource]
impl ModelResource for Chapter {
    fn fields(f: &mut Fields<Self>) {
        f.field(Chapter::id);
        // `blind` moves chapters but never reads which book they're in.
        f.field(Chapter::book_id).read_roles([
            "admin", "editor", "reader", "scoped", "fixed", "nopos", "creator", "unopened",
        ]);
        f.field(Chapter::title);
        // `nopos` updates chapters but never their place.
        f.field(Chapter::position)
            .write_roles(["admin", "editor", "scoped", "fixed", "creator", "blind", "unopened"]);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Chapter::title);
        o.default_sort(Chapter::position, Direction::Asc);
        o.reorderable(Chapter::position).within(Chapter::book_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor", "nopos", "blind"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            .allow(["reader"], Ops::READ)
            // `unopened` lists and moves chapters but never opens one.
            .allow(["unopened"], Ops::LIST | Ops::UPDATE)
            // `creator` creates and updates but lists nothing.
            .allow(["creator"], Ops::GET | Ops::CREATE | Ops::UPDATE)
            // `scoped` never sees a chapter titled `hidden`.
            .scope(
                ["scoped"],
                Ops::READ | Ops::CREATE | Ops::UPDATE,
                field(Chapter::title).ne("hidden"),
            )
            // `fixed` sees every chapter and moves all but those titled `fixed`.
            .allow(["fixed"], Ops::READ | Ops::CREATE)
            .scope(["fixed"], Ops::UPDATE, field(Chapter::title).ne("fixed"))
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Chapter::title).as_deref() == Some("frozen") && write.changed(Chapter::position) {
            return Err(BackroomError::Forbidden("Frozen chapters stay put.".into()));
        }
        Ok(())
    }
}

#[model(table = "m44_categories")]
#[derive(Admin)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub position: i32,
}

#[backroom::resource]
impl ModelResource for Category {
    fn fields(f: &mut Fields<Self>) {
        f.field(Category::name);
        f.field(Category::position);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Category::name);
        o.default_sort(Category::position, Direction::Asc);
        o.reorderable(Category::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }
}

pub fn panel() -> BackroomPanel {
    common::panel().discover(MODULE)
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// Inserts `rows` into `table` and returns their ids, in order.
pub async fn insert(app: &Application, table: &'static str, rows: Vec<Values>) -> Vec<i64> {
    let count = rows.len();
    app.scope(async || common::insert_rows(table, rows).await)
        .await
        .expect("seeded");
    let ids: Vec<i64> = app
        .scope(async || laravel::db::table(table).order_by("id").pluck::<i64>("id").await)
        .await
        .expect("ids");
    ids[ids.len() - count..].to_vec()
}

/// A book titled `title` with chapters `(title, position)`; its id and the chapters' ids.
pub async fn book(app: &Application, title: &str, chapters: &[(&str, i64)]) -> (i64, Vec<i64>) {
    let id = insert(app, "m44_books", vec![Values::new().set("title", title)]).await[0];
    let rows: Vec<Values> = chapters
        .iter()
        .map(|(title, position)| {
            Values::new()
                .set("book_id", id)
                .set("title", *title)
                .set("position", *position)
        })
        .collect();
    let chapters = if rows.is_empty() {
        Vec::new()
    } else {
        insert(app, "m44_chapters", rows).await
    };
    (id, chapters)
}

/// The stored chapters of `book` in list order (position, then key): `(id, title, position)`.
pub async fn chapters(app: &Application, book: i64) -> Vec<(i64, String, i64)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Stored {
            id: i64,
            title: String,
            position: i64,
        }
        let rows = laravel::db::table("m44_chapters")
            .filter(laravel::db::col("book_id").eq(book))
            .order_by("position")
            .order_by("id")
            .get::<Stored>()
            .await?;
        Ok::<_, laravel::Error>(rows.into_iter().map(|row| (row.id, row.title, row.position)).collect())
    })
    .await
    .expect("chapters")
}

/// The titles of `book`'s chapters in list order.
pub async fn titles(app: &Application, book: i64) -> Vec<String> {
    chapters(app, book)
        .await
        .into_iter()
        .map(|(_, title, _)| title)
        .collect()
}

pub async fn token(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:m44-{role}"), ActorKind::Human, &[role]).await
}

pub async fn agent(app: &Application, role: &str) -> String {
    common::token(app, &format!("agent:m44-{role}"), ActorKind::Agent, &[role]).await
}

/// `PATCH {API}/resources/{slug}/reorder` with `body` (and `If-Match: version`): the status and
/// the reply.
pub async fn reorder(app: &Application, token: &str, slug: &str, body: Value, version: Option<&str>) -> (u16, Value) {
    let mut request = app
        .patch(format!("{API}/resources/{slug}/reorder"))
        .token(token)
        .json(&body);
    if let Some(version) = version {
        request = request.header("if-match", format!("\"{version}\""));
    }
    let response = request.await;
    (response.status().as_u16(), response.json())
}

/// Moves chapter `id` right after `after` (`None`: to the top).
pub async fn after(app: &Application, token: &str, id: i64, after: Option<i64>) -> (u16, Value) {
    reorder(app, token, "chapters", json!({ "id": id, "after": after }), None).await
}

/// Moves chapter `id` right before `before` (`None`: to the bottom).
pub async fn before(app: &Application, token: &str, id: i64, before: Option<i64>) -> (u16, Value) {
    reorder(app, token, "chapters", json!({ "id": id, "before": before }), None).await
}

/// The record's version for `token`.
pub async fn version(app: &Application, token: &str, slug: &str, id: i64) -> String {
    let response = app
        .get(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    body["version"].as_str().expect("a version").to_owned()
}

/// Every audit row, sorted: `(event, outcome, resource, record_id)`.
pub async fn audits(app: &Application) -> Vec<(String, String, String, Option<String>)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Audit {
            event: String,
            outcome: String,
            resource_slug: Option<String>,
            record_id: Option<String>,
        }
        let rows = laravel::db::table("backroom_audit_logs").get::<Audit>().await?;
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(|row| {
                (
                    row.event,
                    row.outcome,
                    row.resource_slug.unwrap_or_default(),
                    row.record_id,
                )
            })
            .collect();
        rows.sort();
        Ok::<_, laravel::Error>(rows)
    })
    .await
    .expect("audits")
}

/// Deletes every audit row.
pub async fn clear_audits(app: &Application) {
    app.scope(async || laravel::db::table("backroom_audit_logs").delete().await)
        .await
        .expect("cleared");
}
