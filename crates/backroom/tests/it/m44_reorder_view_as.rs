//! A view-as session that may not write offers no reorder handle; one that may write does.

use crate::common::{self, User};

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[model(table = "m44_categories")]
#[derive(Admin)]
pub struct Aisle {
    pub id: i64,
    pub name: String,
    pub position: i32,
}

#[backroom::resource]
impl ModelResource for Aisle {
    fn options(o: &mut Options<Self>) {
        o.title(Aisle::name);
        o.reorderable(Aisle::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member"], Ops::READ | Ops::UPDATE)
    }
}

/// The people one may view the panel as.
struct People {
    store: ModelStore<User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
    ]
}

impl Resource for People {
    type Store = ModelStore<User>;

    fn slug(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> &'static str {
        "Person"
    }
    fn plural_label(&self) -> &'static str {
        "People"
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        let admin = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if admin { Access::Allow } else { Access::Deny }) })
    }
}

fn panel(writes: bool) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(People {
            store: ModelStore::read_only(people_fields()),
        })
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]).writes(writes))
}

fn read_only_app() -> Application {
    common::configure_with(panel(false)).create()
}

fn writing_app() -> Application {
    common::configure_with(panel(true)).create()
}

const SESSION: &str = "/admin/api/v2";

/// The aisles' manifest entry as an admin sees it viewing the panel as a member.
async fn viewed_as(app: &Application) -> Value {
    let admin = common::user(app, "lena-44@example.com", "admin").await;
    let member = common::user(app, "mia-44@example.com", "member").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let identity = |response: &laravel::testing::TestResponse| response.json()["identity"].as_str().map(str::to_owned);
    let schema = app.get(format!("{SESSION}/schema")).with_cookies_from(&login).await;
    let current = identity(&schema).expect("identity");
    let started = app
        .post(format!("{SESSION}/impersonation"))
        .with_cookies_from(&login)
        .header("sec-fetch-site", "same-origin")
        .header("x-backroom-identity", &current)
        .json(json!({ "record_id": member.id.to_string() }))
        .await;
    started.assert_ok();
    let current = identity(&started).expect("new identity");
    let schema = app
        .get(format!("{SESSION}/schema"))
        .with_cookies_from(&login)
        .header("x-backroom-identity", &current)
        .await;
    schema.assert_ok();
    let schema = schema.json();
    assert_eq!(schema["actor"]["roles"], json!(["member"]), "viewing as the member");
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|resource| resource["slug"] == "aisles"))
        .cloned()
        .expect("the aisles")
}

#[laravel::test(app = read_only_app)]
async fn a_read_only_view_offers_no_reorder(app: Application) {
    let aisles = viewed_as(&app).await;
    assert!(aisles["reorder"].is_null(), "{}", aisles["reorder"]);
}

#[laravel::test(app = writing_app)]
async fn a_writing_view_offers_the_reorder(app: Application) {
    let aisles = viewed_as(&app).await;
    assert_eq!(aisles["reorder"]["column"], "position", "{}", aisles["reorder"]);
}
