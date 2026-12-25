//! The APIs moved to `v2` with the record routes, so an old client can't land on a route that now
//! means something else: every request under a previous prefix answers one fixed
//! `404 api_version` naming the new base, without reading a session, token or record. An app's
//! own Bearer mount is the app's to version, so nothing answers beside it.

use backroom::prelude::*;
use laravel::db::values;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, record};

const API: &str = "/api/admin/v2";
const SESSION: &str = "/admin/api/v2";

#[model(table = "m45_notes")]
#[derive(Admin)]
pub struct VersionNote {
    #[key]
    pub key: String,
    pub title: String,
    pub attachment: Option<String>,
}

#[backroom::resource]
impl ModelResource for VersionNote {
    fn options(o: &mut Options<Self>) {
        o.slug("versionnotes");
        o.duplicate();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(VersionNote::key);
        f.field(VersionNote::title);
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

fn custom_mount() -> Application {
    common::configure_with(common::panel().api("/api/ops/v1").discover(module_path!())).create()
}

fn root() -> Application {
    common::configure_with(common::panel().web_path("/").discover(module_path!())).create()
}

/// Sends `method` to `path` with no credentials.
async fn send(app: &Application, method: &str, path: &str) -> laravel::testing::TestResponse {
    match method {
        "GET" => app.get(path).await,
        "POST" => app.post(path).json(json!({})).await,
        "PATCH" => app.patch(path).json(json!({ "title": "moved" })).await,
        "DELETE" => app.delete(path).await,
        _ => unreachable!("{method}"),
    }
}

/// Asserts the fixed answer naming `base`.
fn assert_moved(reply: &laravel::testing::TestResponse, base: &str, what: &str) {
    assert_eq!(reply.status(), 404, "{what}: {}", reply.text());
    let body = reply.json();
    assert_eq!(body["error"]["code"], "api_version", "{what}: {body}");
    assert_eq!(
        body["error"]["message"],
        format!("This API moved to {base}. Update the client."),
        "{what}: {body}"
    );
    assert_eq!(body["error"]["key"], "error.api_version", "{what}: {body}");
    assert_eq!(body["error"]["params"], json!({ "base": base }), "{what}: {body}");
}

async fn note(app: &Application, key: &str) {
    let key = key.to_owned();
    app.scope(async move || {
        laravel::db::table("m45_notes")
            .insert(values! { key: key.as_str(), title: format!("note {key}") })
            .await
    })
    .await
    .expect("note inserted");
}

async fn title(app: &Application, raw: &str, key: &str) -> Value {
    let reply = app
        .get(format!("{API}{}", record("versionnotes", key)))
        .token(raw)
        .await;
    reply.assert_ok();
    reply.json()["data"]["title"].clone()
}

#[laravel::test(app = app)]
async fn every_request_under_a_previous_prefix_answers_api_version(app: Application) {
    for (old, base) in [("/admin/api/v1", SESSION), ("/api/admin/v1", API)] {
        for rest in ["", "/", "/resources/versionnotes/7", "/no/such/route"] {
            for method in ["GET", "POST", "PATCH", "DELETE"] {
                let path = format!("{old}{rest}");
                let reply = send(&app, method, &path).await;
                assert_moved(&reply, base, &format!("{method} {path}"));
            }
        }
    }
    // A session's request gets the same answer: no CSRF check, no sign-in.
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let reply = app.post("/admin/api/v1/locale").acting_as(&ada).json(json!({})).await;
    assert_moved(&reply, SESSION, "a signed-in POST");
    // And a token's.
    let raw = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let reply = app.get("/api/admin/v1/schema").token(&raw).await;
    assert_moved(&reply, API, "a token's GET");
}

/// What an old client sends for records keyed like the new namespace's words reaches nothing.
#[laravel::test(app = app)]
async fn an_old_clients_record_request_never_lands_on_a_new_route(app: Application) {
    for key in ["records", "dry-run", "duplicate", "widgets"] {
        note(&app, key).await;
    }
    let raw = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // Before the move these were a preview of an update and a delete of record `records`; now
    // they would be an update and a delete of record `dry-run`.
    for (method, path) in [
        ("PATCH", "/resources/versionnotes/records/dry-run"),
        ("DELETE", "/resources/versionnotes/records/dry-run"),
        ("GET", "/resources/versionnotes/records/duplicate"),
        ("GET", "/resources/versionnotes/records/widgets"),
    ] {
        let path = format!("/api/admin/v1{path}");
        let reply = match method {
            "PATCH" => {
                app.patch(&path)
                    .token(&raw)
                    .header("if-match", "*")
                    .json(json!({ "title": "moved" }))
                    .await
            }
            "DELETE" => app.delete(&path).token(&raw).header("if-match", "*").await,
            _ => app.get(&path).token(&raw).await,
        };
        assert_moved(&reply, API, &format!("{method} {path}"));
    }
    for key in ["records", "dry-run", "duplicate", "widgets"] {
        assert_eq!(title(&app, &raw, key).await, format!("note {key}"), "{key} unchanged");
    }
}

#[laravel::test(app = custom_mount)]
async fn an_apps_own_mount_is_the_apps_to_version(app: Application) {
    let raw = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = app.get("/api/ops/v1/schema").token(&raw).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    note(&app, "records").await;
    let got = app
        .get(format!("/api/ops/v1{}", record("versionnotes", "records")))
        .token(&raw)
        .await;
    assert_eq!(
        got.status(),
        200,
        "the routes at the app's path are v2's: {}",
        got.text()
    );
    // Nothing answers at the default's previous path: it isn't this panel's.
    let old = app.get("/api/admin/v1/schema").token(&raw).await;
    assert_eq!(old.status(), 404, "{}", old.text());
    assert_ne!(old.json()["error"]["code"], "api_version", "{}", old.text());
    // The session API is the panel's own, so its previous prefix still answers.
    assert_moved(&app.get("/admin/api/v1/schema").await, SESSION, "the session API");
}

#[laravel::test(app = root)]
async fn a_root_panels_previous_session_api_answers_api_version(app: Application) {
    assert_moved(&app.get("/api/v1/schema").await, "/api/v2", "GET /api/v1/schema");
    assert_moved(
        &app.post("/api/v1/resources/versionnotes").json(json!({})).await,
        "/api/v2",
        "POST",
    );
}

async fn boot_error(panels: Vec<BackroomPanel>) -> String {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[tokio::test]
async fn another_panel_cant_take_the_previous_default_api_path() {
    let error = boot_error(vec![
        BackroomPanel::new("main").web_path("/admin"),
        BackroomPanel::new("ops")
            .id("ops")
            .web_path("/ops")
            .api("/api/admin/v1"),
    ])
    .await;
    assert!(
        error.contains(
            "panel `main`'s previous API path `/api/admin/v1` overlaps panel `ops`'s API path `/api/admin/v1`"
        ),
        "{error}"
    );
}
