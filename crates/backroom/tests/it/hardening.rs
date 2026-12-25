//! Regression tests for early kernel hardening fixes.

use crate::common;

use crate::common::{article, count, token, user};
use backroom::BackroomResult;
use backroom::prelude::*;
use backroom::security::enforce;
use backroom::security::tokens::{self, MintRequest};
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

fn actor(id: &str, kind: ActorKind, roles: &[&str]) -> Actor {
    Actor::new(id, kind).roles(roles.iter().copied())
}

#[laravel::test(app = common::create)]
async fn key_fields_follow_field_permissions(app: Application) {
    article(&app, "Hello", "draft").await;
    let agent = token(&app, "agent:any", ActorKind::Agent, &[]).await;
    app.get(format!("{API}/resources/opaque"))
        .token(&agent)
        .await
        .assert_ok()
        .assert_json_path("data.0.title", "Hello")
        .assert_json_missing_path("data.0.id");

    let human = token(&app, "user:1", ActorKind::Human, &[]).await;
    app.get(format!("{API}/resources/opaque"))
        .token(&human)
        .await
        .assert_ok()
        .assert_json_path_where("data.0.id", |id: i64| id > 0);
}

#[laravel::test(app = common::create)]
async fn scope_compilation_errors_are_never_masked_as_not_found(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let raw = token(&app, "user:9", ActorKind::Human, &["badcol"]).await;
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_forbidden();
    app.get(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .await
        .assert_forbidden();
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .json(json!({ "title": "x" }))
        .await
        .assert_forbidden();
    app.delete(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&raw)
        .await
        .assert_forbidden();
}

#[laravel::test(app = common::create)]
async fn typed_filters_reject_unparseable_values(app: Application) {
    article(&app, "One", "draft").await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    for query in [
        "filter[id][lt]=abc",
        "filter[id]=1.5",
        "filter[status][in]=",
        "filter[title][null]=banana",
    ] {
        app.get(format!("{API}/resources/articles?{query}"))
            .token(&admin)
            .await
            .assert_unprocessable();
    }
    app.get(format!("{API}/resources/articles?filter[id][gte]=1"))
        .token(&admin)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1);
}

#[laravel::test(app = common::create)]
async fn submitted_relation_ids_respect_the_target_scope(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let other = article(&app, "Other draft", "draft").await;
    let published = article(&app, "Live", "published").await;
    let moderator = token(&app, "user:7", ActorKind::Human, &["moderator"]).await;
    let url = format!("{API}/resources/articles/records/{}", draft.id);

    app.patch(&url)
        .token(&moderator)
        .json(json!({ "related_id": published.id }))
        .await
        .assert_unprocessable()
        .assert_json_path("error.fields.related_id.0", "The selected record is invalid.");
    app.patch(&url)
        .token(&moderator)
        .json(json!({ "related_id": 999_999 }))
        .await
        .assert_unprocessable();
    app.patch(&url)
        .token(&moderator)
        .json(json!({ "related_id": other.id }))
        .await
        .assert_ok()
        .assert_json_path("data.related_id", other.id);
}

#[laravel::test(app = common::create_ddl)]
async fn a_failed_audit_insert_rolls_the_write_back(app: Application) {
    common::migrated(&app).await;
    let draft = article(&app, "Draft", "draft").await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.scope(async || {
        laravel::db::default_connection()?
            .query("DROP TABLE backroom_audit_logs")
            .statement()
            .await
    })
    .await
    .expect("audit table dropped");
    app.patch(format!("{API}/resources/articles/records/{}", draft.id))
        .token(&admin)
        .json(json!({ "title": "Unaudited" }))
        .await
        .assert_server_error();
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Draft'").await,
        1
    );
}

#[laravel::test(app = common::create)]
async fn counts_apply_the_list_scope_and_field_rules(app: Application) {
    article(&app, "A", "draft").await;
    article(&app, "B", "in_review").await;
    article(&app, "C", "published").await;
    let counts: BackroomResult<(u64, u64, bool, bool)> = app
        .scope(async || {
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("runtime");
            let moderator = runtime.context(actor("user:7", ActorKind::Human, &["moderator"]), Surface::System, "t");
            let agent = runtime.context(actor("agent:m", ActorKind::Agent, &["moderator"]), Surface::System, "t");
            let all = enforce::count(&runtime, &moderator, "articles", None).await?;
            let drafts = enforce::count(
                &runtime,
                &moderator,
                "articles",
                Some(FilterExpr::eq("status", "draft")),
            )
            .await?;
            let hidden = enforce::count(
                &runtime,
                &agent,
                "articles",
                Some(FilterExpr::eq("internal_notes", "x")),
            )
            .await
            .is_err();
            let empty = enforce::count(&runtime, &moderator, "articles", Some(FilterExpr::Or(vec![])))
                .await
                .is_err();
            Ok((all, drafts, hidden, empty))
        })
        .await;
    assert_eq!(counts.expect("counts"), (2, 1, true, true));
}

#[laravel::test(app = common::create)]
async fn token_minting_enforces_the_policy(app: Application) {
    let outcomes: Vec<bool> = app
        .scope(async || {
            let admins = vec!["admin".to_owned()];
            let request = |actor_id: &str, kind: ActorKind, roles: &[&str]| {
                MintRequest::new("t", kind)
                    .actor_id(actor_id)
                    .roles(roles.iter().copied())
            };
            let human = actor("user:1", ActorKind::Human, &["admin", "moderator"]);
            let agent = actor("agent:root", ActorKind::Agent, &["admin", "moderator"]);
            let mut read_only = human.clone();
            read_only.access_mode = AccessMode::from_read_only(true);
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .unwrap();
            let [human, agent, read_only] =
                [human, agent, read_only].map(|actor| runtime.context(actor, Surface::Api, "test"));
            vec![
                tokens::mint(&human, &admins, request("agent:m", ActorKind::Agent, &["moderator"]))
                    .await
                    .is_ok(),
                tokens::mint(&human, &admins, request("agent:m", ActorKind::Agent, &["superuser"]))
                    .await
                    .is_ok(),
                tokens::mint(&human, &admins, request("user:2", ActorKind::Human, &["admin"]))
                    .await
                    .is_ok(),
                tokens::mint(&human, &admins, request("user:1", ActorKind::Human, &["admin"]))
                    .await
                    .is_ok(),
                tokens::mint(&agent, &admins, request("agent:m", ActorKind::Agent, &["moderator"]))
                    .await
                    .is_ok(),
                tokens::mint(&read_only, &admins, request("agent:m", ActorKind::Agent, &[]))
                    .await
                    .is_ok(),
            ]
        })
        .await;
    assert_eq!(outcomes, [true, false, false, true, false, false]);
}

#[laravel::test(app = common::create)]
async fn the_spa_shell_requires_a_resolved_session(app: Application) {
    let response = app.get("/admin").await;
    assert!(
        matches!(response.status().as_u16(), 401 | 302),
        "guests must not get the shell: {}",
        response.status()
    );
    assert!(!response.text().contains("backroom-bootstrap"));

    let stranger = user(&app, "nobody@example.com", "nobody").await;
    app.get("/admin").acting_as(&stranger).await.assert_forbidden();
    app.get("/admin/api/v2/schema")
        .acting_as(&stranger)
        .await
        .assert_unauthorized();

    let admin = user(&app, "admin@example.com", "admin").await;
    app.get("/admin/resources/articles")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_see("backroom-bootstrap");
}

#[laravel::test(app = common::create)]
async fn index_names_fit_mysql_identifier_limits(app: Application) {
    let tables = app
        .scope(async || laravel::db::default_connection()?.schema().tables().await)
        .await
        .expect("tables");
    let mut names = Vec::new();
    for table in tables.iter().filter(|table| table.name.starts_with("backroom_")) {
        names.extend(common::index_names(&app, &table.name).await);
    }
    assert!(!names.is_empty());
    for name in names {
        assert!(name.len() <= 64, "`{name}` is {} characters", name.len());
    }
}

struct DriftResource {
    store: ModelStore<common::Article>,
}

impl Resource for DriftResource {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "drift"
    }
    fn label(&self) -> &'static str {
        "Drift"
    }
    fn plural_label(&self) -> &'static str {
        "Drift"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("title", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

struct NamedStore;

impl ResourceStore for NamedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, BackroomResult<ListPage<serde_json::Value>>> {
        Box::pin(async { Err(BackroomError::Unsupported("list")) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, BackroomResult<Option<serde_json::Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn db_connection(&self) -> Option<Option<&'static str>> {
        Some(Some("reporting"))
    }
}

struct NamedResource;

impl Resource for NamedResource {
    type Store = NamedStore;

    fn slug(&self) -> &'static str {
        "named"
    }
    fn label(&self) -> &'static str {
        "Named"
    }
    fn plural_label(&self) -> &'static str {
        "Named"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &NamedStore
    }
}

async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn resource_and_store_field_lists_must_match() {
    let error = boot_error(BackroomPanel::new("drift").resource(DriftResource {
        store: ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]),
    }))
    .await;
    assert!(error.contains("title"), "{error}");
}

#[laravel::test]
async fn resource_and_store_field_types_must_match() {
    let error = boot_error(BackroomPanel::new("drift").resource(DriftResource {
        store: ModelStore::read_only(vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("title", FieldType::String),
        ]),
    }))
    .await;
    assert!(error.contains("`id`"), "{error}");
}

#[laravel::test]
async fn the_shell_treats_a_missing_session_guard_as_unauthenticated() {
    let app = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(common::panel());
        })
        .create();
    app.get("/admin").await.assert_unauthorized();
    app.get("/admin/api/v2/schema").await.assert_unauthorized();
}

#[laravel::test]
async fn writable_stores_on_named_connections_are_refused() {
    let error = boot_error(BackroomPanel::new("named").resource(NamedResource)).await;
    assert!(error.contains("reporting"), "{error}");
}
