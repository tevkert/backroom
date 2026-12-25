//! The batch `human_only` flag and `write.old`.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::Value;

const API: &str = "/api/admin/v2";

#[model(table = "m28a_notes")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub body: Option<String>,
    pub status: String,
    pub secret: Option<String>,
}

#[backroom::resource]
impl ModelResource for Note {
    fn fields(f: &mut Fields<Self>) {
        f.field(Note::body);
        f.panel("State", |f| {
            // A flag only: `secret` stays out of the panel and in column order.
            f.human_only((Note::body, Note::secret));
            // The batch patch takes this call's position.
            f.field(Note::status).help("Open or closed.");
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        let old = write.old(Note::status);
        if write.op() == WriteOp::Create && old.is_some() {
            return Err(Invalid::record("a create has no old value").into());
        }
        if old.as_deref() == Some("closed") && write.get(Note::status).as_deref() != Some("closed") {
            return Err(Invalid::field(Note::status, "Closed notes stay closed.").into());
        }
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn notes(app: &Application, raw: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(raw).await;
    schema.assert_ok();
    schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "notes")
        .cloned()
        .unwrap_or_else(|| panic!("notes in {}", schema.json()))
}

fn names(resource: &Value) -> Vec<String> {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| field["x-admin"]["name"].as_str().expect("name").to_owned())
        .collect()
}

fn field<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("{name} in {resource}"))
}

#[laravel::test(app = app)]
async fn a_batch_flag_keeps_fields_to_people_without_placing_them(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent = token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;

    let seen = notes(&app, &admin).await;
    assert_eq!(
        names(&seen),
        ["body", "status", "id", "title", "secret"],
        "`f.field` places; the batch flag leaves `secret` in column order"
    );
    assert_eq!(field(&seen, "status")["x-admin"]["panel"], "State");
    assert_eq!(field(&seen, "status")["description"], "Open or closed.");
    assert!(
        field(&seen, "secret")["x-admin"]["panel"].is_null(),
        "a batch flag inside a panel doesn't move the field into it"
    );

    let by_agent = notes(&app, &agent).await;
    assert_eq!(names(&by_agent), ["status", "id", "title"]);

    let made = app
        .post(format!("{API}/resources/notes"))
        .token(&admin)
        .json(json!({ "title": "Mine", "status": "open" }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.json());
    let id = made.json()["data"]["id"].clone();
    let retitled = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&agent)
        .json(json!({ "title": "From a bot" }))
        .await;
    assert_eq!(
        retitled.status(),
        200,
        "`title` is the agent's to write: {}",
        retitled.json()
    );
    let noted = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&agent)
        .json(json!({ "body": "From a bot" }))
        .await;
    assert_eq!(noted.status(), 422, "`body` is unknown to agents: {}", noted.json());
}

#[laravel::test(app = app)]
async fn old_is_none_on_create_and_the_stored_value_on_update(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let created = app
        .post(format!("{API}/resources/notes"))
        .token(&admin)
        .json(json!({ "title": "One", "status": "closed" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.json());
    let id = created.json()["data"]["id"].clone();

    let reopened = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&admin)
        .json(json!({ "status": "open" }))
        .await;
    assert_eq!(reopened.status(), 422, "{}", reopened.json());
    assert_eq!(
        reopened.json()["error"]["fields"]["status"][0],
        "Closed notes stay closed."
    );
    let retitled = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&admin)
        .json(json!({ "title": "Two" }))
        .await;
    assert_eq!(
        retitled.status(),
        200,
        "`get` is the value after the write: {}",
        retitled.json()
    );
}
