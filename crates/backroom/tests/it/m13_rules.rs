//! A database unique violation mapped to its field (the base query applies to
//! `unique`), a hand-written resource's `validate` and `after_write` on a store without a database
//! connection, and the error projection on deletes.

use crate::common;

use std::sync::Mutex;

use crate::common::token;
use backroom::prelude::*;
use backroom::{WriteEvent, WriteRows};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m13_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub archived: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Tag::archived).eq(false))
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::name).rules(rules![unique]);
        f.field(Tag::archived).default(false);
    }
}

#[model(table = "m13_pages")]
#[derive(Admin)]
pub struct Sheet {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub owner: String,
    pub handle: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Sheet {
    fn fields(f: &mut Fields<Self>) {
        f.field(Sheet::title).default("Untitled page");
        f.field(Sheet::slug).slug_from(Sheet::title);
        f.field(Sheet::owner).set_on_create(|ctx| ctx.actor.id.clone());
        f.field(Sheet::handle).slug_from(Sheet::owner);
    }
}

/// An in-memory store: no database connection, so no transaction.
#[derive(Default)]
struct MemoStore {
    rows: Mutex<Vec<Value>>,
}

impl MemoStore {
    fn rows(&self) -> Vec<Value> {
        self.rows.lock().unwrap().clone()
    }
}

impl ResourceStore for MemoStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true).delete(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(self.rows(), q.page, q.per_page, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { Ok(self.rows().into_iter().find(|row| row["id"] == id.as_str())) })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut rows = self.rows.lock().unwrap();
            let mut row = data;
            row.insert("id".into(), json!(format!("m{}", rows.len() + 1)));
            row.entry("secret").or_insert(Value::Null);
            let row = Value::Object(row);
            rows.push(row.clone());
            Ok(row)
        })
    }

    fn delete<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            self.rows.lock().unwrap().retain(|row| row["id"] != id.as_str());
            Ok(())
        })
    }
}

struct Memos {
    store: MemoStore,
}

impl Resource for Memos {
    type Store = MemoStore;

    fn slug(&self) -> &'static str {
        "memos"
    }
    fn label(&self) -> &'static str {
        "Memo"
    }
    fn plural_label(&self) -> &'static str {
        "Memos"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("text", FieldType::String).required(),
            FieldDef::new("secret", FieldType::String)
                .nullable()
                .read_roles(["admin"]),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn validate<'a>(
        &'a self,
        _: &'a AdminContext,
        write: &'a WriteRows<'a>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            match write.effective.get("text").and_then(Value::as_str) {
                Some("refused") => Err(BackroomError::invalid_field("text", "Not that text.")),
                Some("secret-refused") => Err(BackroomError::invalid_field("secret", "The secret is wrong.")),
                _ => Ok(()),
            }
        })
    }
    fn after_write<'a>(
        &'a self,
        _: &'a AdminContext,
        event: WriteEvent<'a>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            match event {
                WriteEvent::Created { after } if after["text"] == "boom" => {
                    Err(BackroomError::Internal("the search index is down".into()))
                }
                WriteEvent::Deleted { before } if before["text"] == "guarded" => {
                    Err(BackroomError::invalid_field("secret", "The secret guards it."))
                }
                _ => Ok(()),
            }
        })
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m13r")
            .admin_roles(["admin"])
            .resource(Memos {
                store: MemoStore::default(),
            })
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

fn error(response: &TestResponse) -> Value {
    response.json()["error"].clone()
}

async fn memo(app: &Application, raw: &str, text: &str) -> TestResponse {
    app.post(format!("{API}/resources/memos"))
        .token(raw)
        .json(json!({ "text": text }))
        .await
}

async fn memo_texts(app: &Application, raw: &str) -> Vec<String> {
    let response = app.get(format!("{API}/resources/memos")).token(raw).await;
    response.assert_ok();
    response.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[laravel::test(app = app)]
async fn a_database_unique_violation_is_the_fields_422(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // An archived tag sits outside the base query, so the rule doesn't see it; the index does.
    app.scope(async || {
        laravel::db::default_connection()?
            .query("insert into m13_tags (name, archived, created_at, updated_at) values ('rust', TRUE, '2026-01-01 00:00:00', '2026-01-01 00:00:00')")
            .statement()
            .await
    })
    .await
    .expect("insert");
    let response = app
        .post(format!("{API}/resources/tags"))
        .token(&admin)
        .json(json!({ "name": "rust" }))
        .await;
    response.assert_status(422);
    assert_eq!(
        error(&response)["fields"],
        json!({ "name": ["Already taken."] }),
        "{}",
        response.json()
    );

    let first = app
        .post(format!("{API}/resources/tags"))
        .token(&admin)
        .json(json!({ "name": "go" }))
        .await;
    first.assert_status(201);
    let second = app
        .post(format!("{API}/resources/tags"))
        .token(&admin)
        .json(json!({ "name": "go" }))
        .await;
    second.assert_status(422);
    assert_eq!(error(&second)["fields"], json!({ "name": ["Already taken."] }));
}

#[laravel::test(app = app)]
async fn slugs_derive_from_server_filled_sources(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/sheets"))
        .token(&admin)
        .json(json!({}))
        .await;
    created.assert_status(201);
    let data = created.json()["data"].clone();
    assert_eq!(data["title"], "Untitled page", "{data}");
    assert_eq!(data["slug"], "untitled-page", "from the default title: {data}");
    assert_eq!(data["handle"], "user1", "from the stamped owner: {data}");
    let named = app
        .post(format!("{API}/resources/sheets"))
        .token(&admin)
        .json(json!({ "title": "Hello there" }))
        .await;
    named.assert_status(201);
    assert_eq!(named.json()["data"]["slug"], "hello-there");
}

#[laravel::test(app = app)]
async fn a_hand_written_resource_validates_and_keeps_writes_without_a_transaction(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let writer = token(&app, "user:7", ActorKind::Human, &["writer"]).await;

    let refused = memo(&app, &writer, "refused").await;
    refused.assert_status(422);
    assert_eq!(error(&refused)["fields"], json!({ "text": ["Not that text."] }));
    let hidden = memo(&app, &writer, "secret-refused").await;
    hidden.assert_status(422);
    assert_eq!(error(&hidden)["message"], "The record is invalid.");
    assert!(error(&hidden).get("fields").is_none(), "{}", hidden.json());
    let shown = memo(&app, &admin, "secret-refused").await;
    assert_eq!(
        shown.json()["error"]["fields"],
        json!({ "secret": ["The secret is wrong."] })
    );
    assert!(
        memo_texts(&app, &admin).await.is_empty(),
        "validation runs before the store"
    );

    let boom = memo(&app, &admin, "boom").await;
    boom.assert_status(500);
    assert_eq!(
        memo_texts(&app, &admin).await,
        ["boom"],
        "a store without a connection keeps the write and still returns the error"
    );

    let guarded = memo(&app, &admin, "guarded").await;
    guarded.assert_status(201);
    let id = guarded.json()["data"]["id"].as_str().unwrap().to_owned();
    let deleted = app
        .delete(format!("{API}/resources/memos/records/{id}"))
        .token(&writer)
        .await;
    deleted.assert_status(422);
    assert_eq!(error(&deleted)["message"], "The record is invalid.");
    assert!(
        error(&deleted).get("fields").is_none(),
        "a delete's errors go through the projection: {}",
        deleted.json()
    );
}
