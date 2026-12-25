//! Notes: a resource over a store of the app's own, written with laravel's query builder. The
//! panel knows nothing about its table (`table_identity` is the default, `None`).

use backroom::prelude::*;
use laravel::db::{col, values};
use serde_json::{Value, json};

pub struct NoteStore;

fn row(id: String, body: String) -> Value {
    json!({ "id": id, "body": body })
}

async fn load(id: &str) -> Result<Option<Value>, BackroomError> {
    let found: Option<(String, String)> = laravel::db::table("notes")
        .select([col("id"), col("body")])
        .filter(col("id").eq(id.to_owned()))
        .first()
        .await?;
    Ok(found.map(|(id, body)| row(id, body)))
}

fn body_of(input: &Row) -> Result<String, BackroomError> {
    match input.get("body").and_then(Value::as_str) {
        Some(body) if !body.trim().is_empty() => Ok(body.to_owned()),
        _ => Err(BackroomError::invalid_field("body", "A note needs a body.")),
    }
}

impl ResourceStore for NoteStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .create(true)
            .update(true)
            .delete(true)
            .paginate(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        query: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let found: Vec<(String, String)> = laravel::db::table("notes")
                .select([col("id"), col("body")])
                .order_by(col("id").asc())
                .get()
                .await?;
            let all: Vec<Value> = found.into_iter().map(|(id, body)| row(id, body)).collect();
            let total = all.len() as u64;
            let skip = (query.page.saturating_sub(1) * query.per_page) as usize;
            let data = all.into_iter().skip(skip).take(query.per_page as usize).collect();
            Ok(ListPage::new(data, query.page, query.per_page, Some(total)))
        })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { load(&id).await })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        input: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let body = body_of(&input)?;
            let id = laravel::str::uuid7().to_string();
            laravel::db::table("notes")
                .insert(values! { id: id.clone(), body: body.clone() })
                .await?;
            Ok(row(id, body))
        })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        input: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let body = body_of(&input)?;
            let changed = laravel::db::table("notes")
                .filter(col("id").eq(id.clone()))
                .update(values! { body: body.clone() })
                .await?;
            if changed == 0 {
                return Err(BackroomError::NotFound);
            }
            Ok(row(id, body))
        })
    }

    fn delete<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            laravel::db::table("notes").filter(col("id").eq(id)).delete().await?;
            Ok(())
        })
    }
}

/// Notes as a resource: admins and ops people read and write them.
pub struct NotesResource;

impl Resource for NotesResource {
    type Store = NoteStore;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        "Notes"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("body")
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("body", FieldType::String)
                .required()
                .element("note-field"),
        ]
    }
    fn store(&self) -> &Self::Store {
        &NoteStore
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_any_role(&["admin", "ops"]) {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}
