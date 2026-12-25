//! The store's page of list rows is `ListPage<T>` (formerly
//! `resource::Page<T>`), exported from the prelude and the crate root, with `map`. A custom store
//! implementing `list` with it compiles and lists.

use crate::common;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

const API: &str = "/api/admin/v2";

/// A store whose rows are built as typed values, then mapped to JSON with `ListPage::map`.
pub struct Planets;

impl ResourceStore for Planets {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<serde_json::Value>, BackroomError>> {
        Box::pin(async move {
            let typed: backroom::ListPage<(&str, u32)> =
                backroom::resource::ListPage::new(vec![("mercury", 1), ("venus", 2)], q.page, q.per_page, Some(2));
            Ok(typed.map(|(name, order)| json!({ "id": name, "order": order })))
        })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, BackroomError>> {
        Box::pin(async move { Ok((id == "venus").then(|| json!({ "id": "venus", "order": 2 }))) })
    }
}

pub struct PlanetResource;

impl Resource for PlanetResource {
    type Store = Planets;

    fn slug(&self) -> &'static str {
        "m17-planets"
    }
    fn label(&self) -> &'static str {
        "Planet"
    }
    fn plural_label(&self) -> &'static str {
        "Planets"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("order", FieldType::Integer),
        ]
    }
    fn store(&self) -> &Self::Store {
        &Planets
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn app() -> Application {
    common::configure_with(common::panel().resource(PlanetResource)).create()
}

#[laravel::test(app = app)]
async fn a_custom_store_lists_through_list_page(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let reply = app.get(format!("{API}/resources/m17-planets")).token(&admin).await;
    assert_eq!(reply.status().as_u16(), 200, "{}", reply.text());
    let body: serde_json::Value = reply.json();
    assert_eq!(body["data"][0]["id"], "mercury", "{body}");
    assert_eq!(body["data"][1]["order"], 2, "{body}");
}
