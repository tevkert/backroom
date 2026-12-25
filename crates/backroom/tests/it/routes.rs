//! Route mount smoke tests — split `web` / `api` mounts, no `/api/api` prefix, Bearer-only
//! API, SPA shell, and boot-time schema validation.

use crate::common;

use crate::common::{token, user};
use backroom::prelude::*;
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn the_spa_shell_is_served_with_a_secret_free_bootstrap(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    for path in ["/admin", "/admin/resources/articles/records/7"] {
        let response = app.get(path).acting_as(&admin).await;
        response
            .assert_ok()
            .assert_see("id=\"backroom-bootstrap\"")
            .assert_see("/admin/api/v2")
            .assert_see("Test Ops");
        assert_eq!(
            response.header("cache-control"),
            Some("private, no-store"),
            "the shell is personalized"
        );
    }
    // Nothing of the build but the browser's files is served, and the rest of the prefix sets no
    // cookie.
    let stub = app.get("/vendor/backroom/index.html").await;
    stub.assert_not_found();
    assert_eq!(stub.header("set-cookie"), None);
}

#[laravel::test(app = common::create)]
async fn the_session_api_lives_in_the_web_group(app: Application) {
    app.get("/admin/api/v2/schema")
        .await
        .assert_unauthorized()
        .assert_json_path("error.code", "unauthenticated");

    let admin = user(&app, "admin@example.com", "admin").await;
    let schema = app.get("/admin/api/v2/schema").acting_as(&admin).await;
    schema
        .assert_ok()
        .assert_json_path("actor.kind", "human")
        .assert_json_path("actor.id", format!("user:{}", admin.id))
        .assert_json_path("actor.is_admin", true)
        .assert_json_path("resources.0.slug", "articles");

    // Unknown API paths are JSON 404s, not the SPA shell.
    app.get("/admin/api/v2/nope")
        .acting_as(&admin)
        .await
        .assert_not_found()
        .assert_json_path("error.code", "not_found");

    let stranger = user(&app, "nobody@example.com", "nobody").await;
    app.get("/admin/api/v2/schema")
        .acting_as(&stranger)
        .await
        .assert_unauthorized();
}

#[laravel::test(app = common::create)]
async fn the_bearer_api_lives_in_the_api_group_and_ignores_sessions(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    // A logged-in browser user gets nothing from the Bearer-only mount.
    app.get("/api/admin/v2/schema")
        .acting_as(&admin)
        .await
        .assert_unauthorized();

    let raw = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    app.get("/api/admin/v2/schema")
        .token(&raw)
        .await
        .assert_ok()
        .assert_json_path("actor.kind", "agent")
        .assert_json_path("actor.id", "agent:moderator");

    // No double prefix, and tokens don't authenticate the session mount.
    app.get("/api/api/admin/v2/schema").token(&raw).await.assert_not_found();
    app.get("/admin/api/v2/schema").token(&raw).await.assert_unauthorized();
}

struct TypoResource {
    store: ModelStore<common::Article>,
}

impl Resource for TypoResource {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "typo"
    }
    fn label(&self) -> &'static str {
        "Typo"
    }
    fn plural_label(&self) -> &'static str {
        "Typos"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("titel", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

#[laravel::test]
async fn unknown_model_columns_stop_the_application_from_booting() {
    let panel = BackroomPanel::new("typo").resource(TypoResource {
        store: ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
    });
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("titel"), "{error}");
}
