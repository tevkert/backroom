//! Shared test application: SQLite in memory, the backroom provider, a session guard, and a
//! small `articles` resource exercising every kernel rule.
#![allow(dead_code, clippy::new_without_default)]

pub mod explain;
pub mod files;
pub mod scratch;
pub mod wire;
/// The HTTP types under laravel's, for the harness's own tests that build a reply by hand.
#[doc(hidden)]
pub use axum;

pub use backroom_contract as contract;
pub use wire::{
    assert_contract_clean, assert_wire, assert_wire_value, bootstrap_of, wire_override, with_wire_contract,
};

pub use scratch::scratch;

use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::auth::{Authenticatable, RememberToken};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::{self, create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::Sometimes;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub role: String,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct Article {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub internal_notes: Option<String>,
    pub secret_token: Option<String>,
    pub related_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[laravel::input(fills = Article)]
pub struct CreateArticle {
    #[validate(required, max_length(200))]
    pub title: String,
    #[validate(required, one_of(["draft", "in_review", "published"]))]
    pub status: String,
    pub internal_notes: Option<String>,
    pub related_id: Option<i64>,
}

#[laravel::input(fills = Article)]
pub struct UpdateArticle {
    #[validate(max_length(200))]
    pub title: Sometimes<String>,
    #[validate(one_of(["draft", "in_review", "published"]))]
    pub status: Sometimes<String>,
    pub internal_notes: Sometimes<Option<String>>,
    pub related_id: Sometimes<Option<i64>>,
}

pub fn article_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer)
            .read_only()
            .sortable()
            .filterable(),
        FieldDef::new("title", FieldType::String)
            .required()
            .sortable()
            .filterable()
            .searchable(),
        FieldDef::new(
            "status",
            FieldType::Enum(vec!["draft".into(), "in_review".into(), "published".into()]),
        )
        .required()
        .filterable()
        .write_roles(["admin", "editor"]),
        FieldDef::new("internal_notes", FieldType::Text)
            .nullable()
            .filterable()
            .read_roles(["admin"])
            .redact_in_audit(),
        FieldDef::new("related_id", FieldType::Relation(RelationDef::new("articles", "title")))
            .nullable()
            .filterable()
            .human_only(),
        FieldDef::new("created_at", FieldType::Timestamp).read_only().sortable(),
    ]
}

pub struct ArticleResource {
    store: ModelStore<Article>,
}

impl ArticleResource {
    pub fn new() -> Self {
        Self {
            store: ModelStore::read_only(article_fields())
                .with_create::<CreateArticle>()
                .with_update::<UpdateArticle>()
                .with_delete(),
        }
    }
}

impl Resource for ArticleResource {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "articles"
    }
    fn label(&self) -> &'static str {
        "Article"
    }
    fn plural_label(&self) -> &'static str {
        "Articles"
    }
    fn icon(&self) -> Option<&'static str> {
        Some("file-text")
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("title")
    }
    fn fields(&self) -> Vec<FieldDef> {
        article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![
            erase_action(PublishArticle),
            erase_action(FailArticle),
            erase_action(TouchArticle),
            erase_action(PurgeArticle),
        ]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let actor = &ctx.actor;
            Ok(if actor.has_role("admin") {
                Access::Allow
            } else if actor.has_role("moderator") {
                Access::Scope(FilterExpr::ne("status", "published"))
            } else if actor.has_role("badcol") {
                Access::Scope(FilterExpr::eq("nonexistent", "x"))
            } else if actor.has_role("broken") {
                // A buggy policy: an empty conjunction must never act as a tautology.
                Access::Scope(FilterExpr::And(vec![]))
            } else {
                Access::Deny
            })
        })
    }
}

/// A resource that keeps the fail-closed default policy.
pub struct LockedResource {
    store: ModelStore<Article>,
}

impl Resource for LockedResource {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "locked"
    }
    fn label(&self) -> &'static str {
        "Locked"
    }
    fn plural_label(&self) -> &'static str {
        "Locked"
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

/// A non-DB store that can't evaluate `FilterExpr`.
pub struct HealthStore;

impl ResourceStore for HealthStore {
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
            Ok(ListPage::new(
                vec![serde_json::json!({ "id": "db", "status": "ok" })],
                q.page,
                q.per_page,
                Some(1),
            ))
        })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, BackroomError>> {
        Box::pin(async move { Ok((id == "db").then(|| serde_json::json!({ "id": "db", "status": "ok" }))) })
    }
}

pub struct HealthResource;

impl Resource for HealthResource {
    type Store = HealthStore;

    fn slug(&self) -> &'static str {
        "system-health"
    }
    fn label(&self) -> &'static str {
        "System health"
    }
    fn plural_label(&self) -> &'static str {
        "System health"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("status", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &HealthStore
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else if ctx.actor.has_role("ops") {
                // Scoping a store that can't filter must fail closed.
                Access::Scope(FilterExpr::eq("id", "db"))
            } else {
                Access::Deny
            })
        })
    }
}

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("main")
        .brand("Test Ops")
        .admin_roles(["admin"])
        .actor_resolver(|user_id: serde_json::Value| async move {
            let Some(id) = user_id.as_i64() else {
                // A person only a test token names.
                return token_user(user_id).await;
            };
            let user = User::find(id).await?;
            if user.as_ref().is_some_and(|user| user.role == "flaky") {
                return Err(laravel::Error::msg("user store unavailable: private detail"));
            }
            // An explicit outage, as a resolver whose store is down answers.
            if user.as_ref().is_some_and(|user| user.role == "down") {
                return Err(laravel::abort(503));
            }
            Ok(user.filter(|user| user.role != "nobody").map(|user| user_roles(&user)))
        })
        .resource(ArticleResource::new())
        .resource(LockedResource {
            store: ModelStore::read_only(vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String),
            ]),
        })
        .resource(HealthResource)
        .widget(PendingApprovals)
        .resource(OpaqueResource {
            store: ModelStore::read_only(opaque_fields()),
        })
}

fn opaque_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).human_only(),
        FieldDef::new("title", FieldType::String),
    ]
}

/// Readable by every actor, but for its key, which agents never see.
pub struct OpaqueResource {
    store: ModelStore<Article>,
}

impl Resource for OpaqueResource {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "opaque"
    }
    fn label(&self) -> &'static str {
        "Opaque"
    }
    fn plural_label(&self) -> &'static str {
        "Opaque"
    }
    fn fields(&self) -> Vec<FieldDef> {
        opaque_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

pub fn configure() -> ApplicationBuilder {
    configure_with(panel())
}

/// The database the tests run on: `BACKROOM_TEST_DATABASE_URL`, or in-memory SQLite.
pub fn database_url() -> String {
    std::env::var("BACKROOM_TEST_DATABASE_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| "sqlite::memory:".to_owned())
}

/// Which driver [`database_url`] names.
pub fn driver() -> laravel::db::Driver {
    let url = database_url();
    if url.starts_with("postgres") {
        laravel::db::Driver::Postgres
    } else if url.starts_with("mysql") || url.starts_with("mariadb") {
        laravel::db::Driver::MySql
    } else {
        laravel::db::Driver::Sqlite
    }
}

/// The test application around `panel`, in a per-test transaction: on MySQL the
/// session reads committed data from the start, so a root write's preamble never ends the test's
/// transaction; on PostgreSQL a lock wait gives up after 5 s.
pub fn configure_with(panel: BackroomPanel) -> ApplicationBuilder {
    with_test_settings(configure_on(panel, &database_url())).refresh_database()
}

/// [`configure_with`] on a database of its own, for a module that brings its own migration set:
/// `refresh_database` keys its copies by database name, so a second migration set on the shared
/// name would rebuild the shared copies on every switch.
pub fn configure_named(panel: BackroomPanel, label: &str) -> ApplicationBuilder {
    with_test_settings(configure_on(panel, &database_url_for(label))).refresh_database()
}

/// `panel` on a fresh scratch database that commits like production: races, workers
/// and pools that a rolled-back copy can't hold, on whichever database this run tests. Sync, for
/// `#[laravel::test(app = …)]` factories; the database is left for the next run's sweep. The
/// caller runs `migrate`.
pub fn configure_scratch(panel: BackroomPanel) -> ApplicationBuilder {
    configure_on(panel, &scratch().leave())
}

/// [`database_url`] with `_<label>` after its database name; SQLite stays in memory.
pub fn database_url_for(label: &str) -> String {
    let url = database_url();
    if driver() == laravel::db::Driver::Sqlite {
        return url;
    }
    match url.split_once('?') {
        Some((base, query)) => format!("{base}_{label}?{query}"),
        None => format!("{url}_{label}"),
    }
}

/// The connection settings of a test that runs in a rolled-back transaction: on MySQL
/// the session reads committed data from the start, so a root write's preamble never ends the
/// test's transaction; on PostgreSQL a lock wait gives up after 5 s.
pub fn with_test_settings(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder.with_config(|config, _| {
        let database = config.section_mut::<laravel::config::database::Database>();
        for connection in database.connections.values_mut() {
            let init = match driver() {
                laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => {
                    "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED"
                }
                laravel::db::Driver::Postgres => "SET lock_timeout = '5s'",
                laravel::db::Driver::Sqlite => continue,
            };
            *connection = connection.clone().initialize(init).max_connections(4);
        }
    })
}

laravel::db::migrations!(fn migrations = "../backroom/tests/migrations");

/// The test application around `panel` on `database_url`, with the configured pool and no
/// per-test transaction (the caller runs `migrate`).
pub fn configure_on(panel: BackroomPanel, database_url: &str) -> ApplicationBuilder {
    // A human token acts as its live user, so a panel without its own resolver resolves
    // the people test tokens name (`token_users`).
    let panel = if panel.has_actor_resolver() {
        panel
    } else {
        panel.actor_resolver(token_user)
    };
    configure_as_given(panel, database_url)
}

/// The test application around several panels, in a per-test transaction (each panel
/// without its own resolver resolves the people test tokens name).
pub fn configure_panels(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    let panels: Vec<BackroomPanel> = panels
        .into_iter()
        .map(|panel| {
            if panel.has_actor_resolver() {
                panel
            } else {
                panel.actor_resolver(token_user)
            }
        })
        .collect();
    let builder = configure_as_given_all(panels, &database_url());
    with_test_settings(builder).refresh_database()
}

/// [`configure_with`] keeping a panel without an actor resolver as it is.
pub fn configure_without_resolver(panel: BackroomPanel) -> ApplicationBuilder {
    with_test_settings(configure_as_given(panel, &database_url())).refresh_database()
}

/// [`configure_panels`] on `database_url`, with no per-test transaction (the caller runs
/// `migrate`): for a test that commits, such as DDL on MySQL.
pub fn configure_panels_on(panels: Vec<BackroomPanel>, database_url: &str) -> ApplicationBuilder {
    let panels = panels
        .into_iter()
        .map(|panel| {
            if panel.has_actor_resolver() {
                panel
            } else {
                panel.actor_resolver(token_user)
            }
        })
        .collect();
    configure_as_given_all(panels, database_url)
}

fn configure_as_given(panel: BackroomPanel, database_url: &str) -> ApplicationBuilder {
    configure_as_given_all(vec![panel], database_url)
}

fn configure_as_given_all(panels: Vec<BackroomPanel>, database_url: &str) -> ApplicationBuilder {
    // Every JSON reply of the admin API is checked against the wire contract.
    wire::with_wire_contract(unwired(panels, database_url))
}

/// [`configure_with`]'s app around `panel` with the contract `edit`ed from the standard one, for
/// the wire harness's own tests.
pub fn configure_wire_override(panel: BackroomPanel, edit: impl FnOnce(&mut serde_json::Value)) -> ApplicationBuilder {
    let builder = wire::wire_override(unwired(vec![resolving(panel)], &database_url()), edit);
    with_test_settings(builder).refresh_database()
}

/// [`configure_wire_override`], reading `mode` as if `BACKROOM_WIRE_CONTRACT` were set to it.
pub fn configure_wire_mode(
    panel: BackroomPanel,
    mode: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> ApplicationBuilder {
    let builder = wire::wire_with_mode(unwired(vec![resolving(panel)], &database_url()), mode, edit);
    with_test_settings(builder).refresh_database()
}

/// [`configure_wire_override`], recording reply shapes as if `BACKROOM_WIRE_SHAPES=1` were set.
pub fn configure_wire_shapes(panel: BackroomPanel, edit: impl FnOnce(&mut serde_json::Value)) -> ApplicationBuilder {
    let builder = wire::wire_with_shapes(unwired(vec![resolving(panel)], &database_url()), edit);
    with_test_settings(builder).refresh_database()
}

/// `panel`, resolving the people test tokens name unless it has its own resolver.
fn resolving(panel: BackroomPanel) -> BackroomPanel {
    if panel.has_actor_resolver() {
        panel
    } else {
        panel.actor_resolver(token_user)
    }
}

/// The test application without the wire contract check.
fn unwired(panels: Vec<BackroomPanel>, database_url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/../backroom"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", database_url),
            ("SESSION_DRIVER", "memory"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("BCRYPT_ROUNDS", "4"),
        ])
        .with_migrations(migrations())
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/test-login/{id}", test_login);
            });
        })
}

/// Logs a user into the session (test fixture for real cookie + CSRF flows).
async fn test_login(
    laravel::routing::Params(id): laravel::routing::Params<i64>,
    auth: laravel::auth::Auth<User>,
) -> laravel::Result<&'static str> {
    let user = User::find_or_fail(id).await?;
    auth.login(&user).await?;
    Ok("logged in")
}

/// A path segment, percent-encoded as the panel encodes a record key (everything but unreserved
/// characters).
pub fn segment(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The API path of record `id` of resource `slug`, below the mount: `/resources/{slug}/records/{id}`.
pub fn record(slug: &str, id: impl std::fmt::Display) -> String {
    format!("/resources/{slug}/records/{}", segment(&id.to_string()))
}

/// A path below record `id` of resource `slug`: `rest` is joined after the record's path
/// (`record_sub("orders", 7, "files/receipt")`).
pub fn record_sub(slug: &str, id: impl std::fmt::Display, rest: &str) -> String {
    format!("{}/{}", record(slug, id), rest.trim_start_matches('/'))
}

pub fn create() -> Application {
    configure().create()
}

pub async fn user(app: &Application, email: &str, role: &str) -> User {
    let (email, role) = (email.to_owned(), role.to_owned());
    app.scope(async move || {
        // The id a fresh table would give, so tests can name `user:1`.
        let id = laravel::db::table("users").max::<i64>("id").await?.unwrap_or(0) + 1;
        let user = create!(User {
            id: id,
            name: "Test",
            email: email.as_str(),
            password: "password",
            role: role.as_str(),
        })
        .await?;
        sync_ids(&["users"]).await?;
        Ok::<_, laravel::Error>(user)
    })
    .await
    .expect("user created")
}

pub async fn article(app: &Application, title: &str, status: &str) -> Article {
    let (title, status) = (title.to_owned(), status.to_owned());
    app.scope(async move || {
        create!(Article {
            title: title.as_str(),
            status: status.as_str(),
            internal_notes: Some("confidential".to_owned()),
            secret_token: Some("s3cr3t".to_owned()),
        })
        .await
    })
    .await
    .expect("article created")
}

/// A user's roles are its comma-separated `role` (a token helper may write several).
pub fn user_roles(user: &User) -> ResolvedHuman {
    // A `readonly` role makes the person read-only (as in `m21_live_tokens`).
    let roles = user.role.split(',').filter(|role| !role.is_empty());
    let mut human = ResolvedHuman::new(roles.clone().filter(|role| *role != "readonly").map(str::to_owned));
    human.read_only = roles.into_iter().any(|role| role == "readonly");
    human
}

/// The default test resolver: the roles `token_users` holds for the user's actor id.
pub async fn token_user(user_id: serde_json::Value) -> laravel::Result<Option<ResolvedHuman>> {
    let actor_id = backroom::human_actor_id(&user_id);
    let roles = laravel::db::table("token_users")
        .filter(laravel::db::col("actor_id").eq(actor_id))
        .value::<String>("roles")
        .await?;
    Ok(roles.map(|roles| ResolvedHuman::new(roles.split(',').filter(|role| !role.is_empty()).map(str::to_owned))))
}

/// A human token acts as its live user, so the person a token names is made (holding the
/// token's roles) when the test hasn't made them.
pub async fn ensure_token_user(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) {
    if kind != ActorKind::Human {
        return;
    }
    let actor_id = actor_id.to_owned();
    let roles: Vec<String> = roles.iter().map(|role| (*role).to_owned()).collect();
    app.scope(async move || register_token_user(&actor_id, &roles).await)
        .await
        .expect("token user made");
}

/// Changes the live roles of the person `actor_id` names (its `token_users` row, and for
/// `user:<n>` its `users` row), as an app demoting or promoting them would.
#[allow(dead_code)]
pub async fn register_token_user_in(app: &Application, actor_id: &str, roles: &[&str]) {
    let actor_id = actor_id.to_owned();
    let role = roles.join(",");
    app.scope(async move || {
        laravel::db::table("token_users")
            .filter(laravel::db::col("actor_id").eq(actor_id.clone()))
            .update(laravel::db::Values::new().set("roles", role.clone()))
            .await?;
        if let Some(id) = actor_id.strip_prefix("user:").and_then(|id| id.parse::<i64>().ok()) {
            laravel::db::table("users")
                .filter(laravel::db::col("id").eq(id))
                .update(laravel::db::Values::new().set("role", role))
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("roles changed");
}

/// [`ensure_token_user`] inside a scope: a `token_users` row for the default resolver, and for
/// `user:<n>` a `users` row for `panel()`'s, each only when missing.
pub async fn register_token_user<S: AsRef<str>>(actor_id: &str, roles: &[S]) -> laravel::Result<()> {
    let role = roles.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(",");
    let known = laravel::db::table("token_users")
        .filter(laravel::db::col("actor_id").eq(actor_id.to_owned()))
        .exists()
        .await?;
    if !known {
        laravel::db::table("token_users")
            .insert(laravel::db::values! { actor_id: actor_id.to_owned(), roles: role.clone() })
            .await?;
    }
    let Some(id) = actor_id.strip_prefix("user:").and_then(|id| id.parse::<i64>().ok()) else {
        return Ok(());
    };
    if User::find(id).await?.is_none() {
        create!(User {
            id: id,
            name: "Token user",
            email: format!("token-user-{id}@example.com"),
            password: "password",
            role: role.as_str(),
        })
        .await?;
        sync_ids(&["users"]).await?;
    }
    Ok(())
}

pub async fn token(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) -> String {
    token_with(app, actor_id, kind, roles, false).await
}

/// What [`token`] mints for `actor_id`, the person it names made first. An agent asked to hold
/// `admin` is somebody's own agent: no other may hold that role. It does all its owner may, unless
/// the test says less.
#[allow(dead_code)]
pub async fn token_request(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str]) -> MintRequest {
    ensure_token_user(app, actor_id, kind, roles).await;
    let name: String = format!("{actor_id} token").chars().take(128).collect();
    let request = MintRequest::new(name, kind)
        .actor_id(actor_id)
        .roles(roles.iter().copied());
    if kind != ActorKind::Agent || !roles.contains(&"admin") {
        return request;
    }
    let owner = admin_owner(roles);
    ensure_token_user(app, &owner, ActorKind::Human, roles).await;
    request
        .actor_id(admin_agent_id(actor_id, roles))
        .on_behalf_of(owner)
        .access_mode(AccessMode::Full)
}

/// A token that may be read-only.
#[allow(dead_code)]
pub async fn token_with(app: &Application, actor_id: &str, kind: ActorKind, roles: &[&str], read_only: bool) -> String {
    let mut request = token_request(app, actor_id, kind, roles).await;
    if read_only {
        request = request.read_only(true).access_mode(AccessMode::ReadOnly);
    }
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// The person whose agents hold `roles`, `admin` among them: one per set of roles, with a number
/// for an id, which every resolver of a test panel looks up in `users`.
fn admin_owner(roles: &[&str]) -> String {
    let more: u32 = roles
        .iter()
        .filter(|role| **role != "admin")
        .flat_map(|role| role.bytes())
        .map(u32::from)
        .sum();
    format!("user:{}", 900_000 + more)
}

/// The id [`token`] gives the agent it was asked for as `actor_id` with `roles`: an agent holding
/// `admin` is its owner's.
#[allow(dead_code)]
pub fn admin_agent_id(actor_id: &str, roles: &[&str]) -> String {
    let label = actor_id.trim_start_matches("agent:").replace(':', "-");
    format!("agent:{}/{label}", admin_owner(roles))
}

/// The own agent `label` of a person holding `admin`, to mint inside a scope.
#[allow(dead_code)]
pub async fn admin_agent(label: &str) -> backroom::Token {
    let owner = admin_owner(&["admin"]);
    register_token_user(&owner, &["admin"]).await.expect("owner made");
    let id: i64 = owner.trim_start_matches("user:").parse().expect("a number");
    backroom::Token::delegated(id, label)
        .role("admin")
        .mode(AccessMode::Full)
}

/// A token of the own agent of the person whose token is `person`, holding the same roles on the
/// same panel. MCP takes agents only, so a test that follows a person there uses this.
#[allow(dead_code)]
pub async fn agent_of(app: &Application, person: &str) -> String {
    let hash = tokens::hash_token(person);
    app.scope(async move || {
        let stored = |column: &'static str| {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("token_hash").eq(hash.clone()))
                .value::<String>(column)
        };
        let panel = stored("panel").await?.expect("the person's token");
        let id = stored("id").await?.expect("the person's token");
        let token = tokens::find_on(&panel, &id).await?.expect("the person's token");
        let request = MintRequest::new(format!("{} agent", token.actor_id), ActorKind::Agent)
            .label("mcp")
            .roles(token.roles)
            .on_behalf_of(token.actor_id)
            .access_mode(token.access_mode);
        let minted = tokens::mint_trusted_on(&panel, "test", request).await?;
        Ok::<_, BackroomError>(minted.secret.expose().to_owned())
    })
    .await
    .expect("agent token minted")
}

/// The person `user:<owner>`, holding `roles`, and the token of their own `Standard` agent: its
/// destructive writes wait for them, and [`confirm`] answers one.
#[allow(dead_code)]
pub async fn standard_agent(app: &Application, owner: i64, label: &str, roles: &[&str]) -> (User, String) {
    ensure_token_user(app, &format!("user:{owner}"), ActorKind::Human, roles).await;
    let mut token = backroom::Token::delegated(owner, label).mode(AccessMode::Standard);
    for role in roles {
        token = token.role(*role);
    }
    app.scope(async move || {
        let person = User::find(owner).await?.expect("the owner");
        let minted = backroom::panel().await?.mint(token).await?;
        Ok::<_, BackroomError>((person, minted.secret.expose().to_owned()))
    })
    .await
    .expect("agent token minted")
}

/// `owner` confirms what their agent asked, in their own session.
#[allow(dead_code)]
pub async fn confirm(app: &Application, owner: &User, approval: &str) -> laravel::testing::TestResponse {
    app.post(format!("/admin/api/v2/approvals/{approval}/approve"))
        .acting_as(owner)
        .json(serde_json::json!({}))
        .await
}

/// The MCP tools `raw` may use.
#[allow(dead_code)]
pub async fn mcp_tools(app: &Application, raw: &str) -> Vec<serde_json::Value> {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The tools of the person `actor_id` in process, shaped as MCP lists them. The MCP route takes
/// agents only, so what only people may use (the audit log, say) is seen here.
#[allow(dead_code)]
pub async fn person_tools(app: &Application, actor_id: &str, roles: &[&str]) -> Vec<serde_json::Value> {
    let person = Actor::human(actor_id).roles(roles.iter().copied());
    app.scope(async move || {
        let listed = backroom::panel().await?.acting_as(person).tools().list().await?;
        let shaped = |tool: backroom::tools::ToolSpec| {
            serde_json::json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.input_schema,
                "outputSchema": tool.output_schema,
            })
        };
        Ok::<_, BackroomError>(listed.into_iter().map(shaped).collect())
    })
    .await
    .expect("tools listed")
}

/// Calls tool `name` in process as the person `actor_id`; see [`person_tools`].
#[allow(dead_code)]
pub async fn person_call(
    app: &Application,
    actor_id: &str,
    roles: &[&str],
    name: &str,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, BackroomError> {
    let person = Actor::human(actor_id).roles(roles.iter().copied());
    app.scope(async move || {
        let panel = backroom::panel().await?;
        Ok(panel.acting_as(person).tools().call(name, arguments).await?.value)
    })
    .await
}

/// Calls MCP tool `name`; returns its JSON result (or the error envelope).
#[allow(dead_code)]
pub async fn mcp_call(app: &Application, raw: &str, name: &str, arguments: serde_json::Value) -> serde_json::Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    if let Some(structured) = result.get("structuredContent").filter(|value| !value.is_null()) {
        return structured.clone();
    }
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text))
}

/// What MCP must never mention: object `keys`, substrings of any string
/// value, and the extra `calls` (`(tool, arguments)`) to check beside the built-in surfaces;
/// `min_pages`, the fewest pages `pages_list` must list (so the page surfaces are really checked).
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct Mentions {
    pub keys: Vec<String>,
    pub strings: Vec<String>,
    pub calls: Vec<(String, serde_json::Value)>,
    pub min_pages: usize,
}

/// Gathers MCP's `tools/list`, `pages_list`, `pages_get` of every listed page,
/// `widgets` and `mentions.calls` for token `raw`, and fails naming the first JSON path where an
/// object key is one of `mentions.keys` or a string (key or value) contains one of
/// `mentions.strings`. `pages_list` and `widgets`, where `tools/list` offers them, must answer (an
/// error envelope would check nothing; an unlisted one answers as a nonexistent tool, which
/// mentions nothing), and `pages_list` must list at least `mentions.min_pages` pages (none when it
/// isn't offered).
#[allow(dead_code)]
pub async fn assert_mcp_never_mentions(app: &Application, raw: &str, mentions: &Mentions) {
    fn first(value: &serde_json::Value, path: &str, mentions: &Mentions) -> Option<String> {
        let hit = |text: &str| mentions.strings.iter().any(|needle| text.contains(needle.as_str()));
        match value {
            serde_json::Value::Object(object) => object.iter().find_map(|(key, value)| {
                let here = format!("{path}.{key}");
                if mentions.keys.iter().any(|banned| banned == key) || hit(key) {
                    Some(here)
                } else {
                    first(value, &here, mentions)
                }
            }),
            serde_json::Value::Array(items) => items
                .iter()
                .enumerate()
                .find_map(|(index, value)| first(value, &format!("{path}[{index}]"), mentions)),
            serde_json::Value::String(text) if hit(text) => Some(path.to_owned()),
            _ => None,
        }
    }
    let mut surfaces: Vec<(String, serde_json::Value)> = Vec::new();
    let tools = mcp_tools(app, raw).await;
    let offered = |name: &str| tools.iter().any(|tool| tool["name"] == name);
    let listed = if offered("pages_list") {
        let listed = mcp_call(app, raw, "pages_list", serde_json::json!({})).await;
        assert!(listed.get("error").is_none(), "pages_list failed: {listed}");
        listed
    } else {
        serde_json::json!({ "pages": [] })
    };
    let ids: Vec<String> = listed["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| page["id"].as_str().map(str::to_owned))
        .collect();
    assert!(
        ids.len() >= mentions.min_pages,
        "pages_list listed {} pages, fewer than {}: {listed}",
        ids.len(),
        mentions.min_pages
    );
    surfaces.push(("pages_list".to_owned(), listed));
    for id in ids {
        let got = mcp_call(app, raw, "pages_get", serde_json::json!({ "id": id })).await;
        surfaces.push((format!("pages_get({id})"), got));
    }
    if offered("widgets") {
        let widgets = mcp_call(app, raw, "widgets", serde_json::json!({})).await;
        assert!(widgets.get("error").is_none(), "widgets failed: {widgets}");
        surfaces.push(("widgets".to_owned(), widgets));
    }
    surfaces.push(("tools/list".to_owned(), serde_json::Value::Array(tools)));
    for (tool, arguments) in &mentions.calls {
        let reply = mcp_call(app, raw, tool, arguments.clone()).await;
        // A call the caller chose must answer, or it would check nothing.
        assert!(reply.get("error").is_none(), "{tool}({arguments}) failed: {reply}");
        surfaces.push((format!("{tool}({arguments})"), reply));
    }
    for (surface, value) in &surfaces {
        if let Some(path) = first(value, "", mentions) {
            panic!("MCP mentions what it must not at {surface}{path}: {value}");
        }
    }
}

/// [`count`] for a query built at run time.
#[allow(dead_code)]
pub async fn count_sql(app: &Application, sql: String) -> i64 {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .scalar::<i64>()
            .await
    })
    .await
    .expect("count query")
    .unwrap_or(0)
}

pub async fn count(app: &Application, sql: &'static str) -> i64 {
    app.scope(async || laravel::db::default_connection()?.query(sql).scalar::<i64>().await)
        .await
        .expect("count query")
        .unwrap_or(0)
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct PublishInput {
    /// Optional note for the approver.
    pub note: Option<String>,
}

async fn set_column(ids: &[String], column: &str, value: &str) -> Result<u64, BackroomError> {
    let ids: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    Ok(laravel::db::table("articles")
        .filter(laravel::db::col("id").is_in(ids))
        .update(laravel::db::Values::new().set(column, value.to_owned()))
        .await?)
}

/// Mutating, always needs an admin's approval.
pub struct PublishArticle;

impl Action for PublishArticle {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        "publish"
    }
    fn label(&self) -> &'static str {
        "Publish"
    }
    fn description(&self) -> &'static str {
        "Publishes the article."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: vec!["admin".into()],
            ttl_seconds: 3600,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let value: Result<serde_json::Value, BackroomError> = async move {
                let published = set_column(&ids, "status", "published").await?;
                Ok(serde_json::json!({
                    "published": published,
                    "ran_as": { "id": ctx.actor.id, "kind": ctx.actor.kind, "roles": ctx.actor.roles },
                }))
            }
            .await;
            value.map(ActionResponse::from)
        })
    }
}

/// Writes, then fails: its write must roll back.
pub struct FailArticle;

impl Action for FailArticle {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "fail"
    }
    fn label(&self) -> &'static str {
        "Fail"
    }
    fn description(&self) -> &'static str {
        "Always fails after writing."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: vec!["admin".into()],
            ttl_seconds: 3600,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let value: Result<serde_json::Value, BackroomError> = async move {
                set_column(&ids, "title", "half-done").await?;
                if ids.len() > 1 {
                    return Err(BackroomError::Internal("SQLite error: private detail".into()));
                }
                Err(BackroomError::Conflict("the external system refused".into()))
            }
            .await;
            value.map(ActionResponse::from)
        })
    }
}

/// Runs immediately (no approval).
pub struct TouchArticle;

impl Action for TouchArticle {
    type Input = PublishInput;

    fn name(&self) -> &'static str {
        "touch"
    }
    fn label(&self) -> &'static str {
        "Touch"
    }
    fn description(&self) -> &'static str {
        "Marks the article reviewed."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        input: PublishInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let value: Result<serde_json::Value, BackroomError> = async move {
                let status = if input.note.as_deref() == Some("fail") {
                    "bogus"
                } else {
                    "in_review"
                };
                if status == "bogus" {
                    set_column(&ids, "status", status).await?;
                    return Err(BackroomError::invalid("rejected input"));
                }
                let touched = set_column(&ids, "status", status).await?;
                Ok(serde_json::json!({ "touched": touched }))
            }
            .await;
            value.map(ActionResponse::from)
        })
    }
}

/// Destructive, and declares no approval: a `Standard` agent's run waits for its owner.
pub struct PurgeArticle;

impl Action for PurgeArticle {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "purge"
    }
    fn label(&self) -> &'static str {
        "Purge"
    }
    fn description(&self) -> &'static str {
        "Deletes the article."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Destructive
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "moderator"]
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let value: Result<serde_json::Value, BackroomError> = async move {
                let ids: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
                let deleted = laravel::db::table("articles")
                    .filter(laravel::db::col("id").is_in(ids))
                    .delete()
                    .await?;
                Ok(serde_json::json!({ "deleted": deleted }))
            }
            .await;
            value.map(ActionResponse::from)
        })
    }
}

/// A value widget for admins, written by hand (the trait form).
pub struct PendingApprovals;

impl backroom::widget::Widget for PendingApprovals {
    fn id(&self) -> &'static str {
        "pending-approvals"
    }
    fn title(&self) -> &'static str {
        "Pending approvals"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn shape(&self) -> backroom::widget::Shape {
        backroom::widget::Shape::Value
    }
    fn resolve<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _q: &'a backroom::widget::WidgetQuery,
    ) -> BoxFuture<'a, Result<backroom::widget::WidgetData, BackroomError>> {
        Box::pin(async {
            let pending = laravel::db::table("backroom_approvals")
                .filter(laravel::db::col("status").eq("pending"))
                .count()
                .await?;
            Ok(backroom::widget::WidgetData::Value(
                backroom::data::ValueCard::count(pending)
                    .label("Pending")
                    .tone(backroom::widget::Tone::Neutral),
            ))
        })
    }
}

/// `value` without the message keys the envelope adds beside its English (`key`, `params`,
/// `field_keys`), for tests about the English. The m18a tests assert the keys.
pub fn english(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(object) => serde_json::Value::Object(
            object
                .iter()
                .filter(|(name, _)| !matches!(name.as_str(), "key" | "params" | "field_keys"))
                .map(|(name, value)| (name.clone(), english(value)))
                .collect(),
        ),
        serde_json::Value::Array(items) => serde_json::Value::Array(items.iter().map(english).collect()),
        other => other.clone(),
    }
}

/// After rows were inserted with explicit ids, moves PostgreSQL's id sequences past them, so a
/// later insert without an id doesn't collide. MySQL and SQLite move their counters
/// themselves. Call it inside the app's scope.
pub async fn sync_ids(tables: &[&str]) -> laravel::Result<()> {
    let connection = laravel::db::default_connection()?;
    if connection.driver() != laravel::db::Driver::Postgres {
        return Ok(());
    }
    for table in tables {
        // Text ids have no sequence.
        let sequence = connection
            .query(laravel::db::AssertSqlSafe(format!(
                "SELECT pg_get_serial_sequence('\"{table}\"', 'id')"
            )))
            .scalar::<Option<String>>()
            .await?
            .flatten();
        let Some(sequence) = sequence else { continue };
        let sql = format!("SELECT setval('{sequence}', COALESCE((SELECT MAX(id) FROM \"{table}\"), 0) + 1, false)");
        connection.query(laravel::db::AssertSqlSafe(sql)).statement().await?;
    }
    Ok(())
}

/// Inserts `rows` into `table` in order, numbering rows the way a fresh table would.
/// On a server, ids keep counting between tests, so a row that sets no `id` gets the table's
/// largest plus one, as SQLite gives it; PostgreSQL's sequence then moves past the rows. A row
/// that sets its `id` keeps it.
pub async fn insert_rows(table: &str, rows: Vec<laravel::db::Values>) -> laravel::Result<()> {
    let numbered = driver() != laravel::db::Driver::Sqlite
        && laravel::db::default_connection()?
            .schema()
            .has_column(table, "id")
            .await?;
    for row in rows {
        let row = if numbered && !sets_id(&row) {
            let largest = laravel::db::table(table).max::<i64>("id").await?.unwrap_or(0);
            row.set("id", largest + 1)
        } else {
            row
        };
        laravel::db::table(table).insert(row).await?;
    }
    if numbered {
        sync_ids(&[table]).await?;
    }
    Ok(())
}

/// Whether `row` sets the `id` column. `Values` keeps its columns private; its `Debug` names
/// each one (laravel-rust is pinned exactly, so the shape can't shift under the test).
fn sets_id(row: &laravel::db::Values) -> bool {
    format!("{row:?}").contains("qualifiers: [], name: Named(\"id\")")
}

/// `CREATE TABLE IF NOT EXISTS` for a reports table (`id`, `name` and timestamps) in this run's
/// database's dialect, for a named connection a test sets up by hand (it isn't migrated).
pub fn reports_table_sql(table: &str) -> String {
    match driver() {
        laravel::db::Driver::Sqlite => format!(
            "create table if not exists {table} (id integer primary key autoincrement not null, \
             name varchar not null, created_at datetime null, updated_at datetime null)"
        ),
        laravel::db::Driver::Postgres => format!(
            "create table if not exists {table} (id bigserial primary key, name varchar(255) not null, \
             created_at timestamp(0) null, updated_at timestamp(0) null)"
        ),
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => format!(
            "create table if not exists {table} (id bigint auto_increment primary key, \
             name varchar(255) not null, created_at timestamp null, updated_at timestamp null)"
        ),
    }
}

/// An ascending sort's expected `(key, value)` rows, with SQLite's and MySQL's nulls first, as
/// this run's database orders them: PostgreSQL puts nulls last.
pub fn nulls_as_sorted_here(
    rows: Vec<(serde_json::Value, serde_json::Value)>,
) -> Vec<(serde_json::Value, serde_json::Value)> {
    if driver() != laravel::db::Driver::Postgres {
        return rows;
    }
    let (nulls, values): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(_, value)| value.is_null());
    values.into_iter().chain(nulls).collect()
}

/// Returns early from a test that means something on one database only, saying why.
/// `scripts/test-db.sh` counts the `SKIP` lines.
#[macro_export]
macro_rules! only_on {
    ($driver:ident, $reason:expr) => {
        if $crate::driver() != laravel::db::Driver::$driver {
            eprintln!("SKIP {}: {}", module_path!(), $reason);
            return;
        }
    };
}

/// `table`'s indexes, read through the schema inspector (the same on every database).
pub async fn indexes(app: &Application, table: &str) -> Vec<laravel::db::schema::Index> {
    let table = table.to_owned();
    app.scope(async move || laravel::db::default_connection()?.schema().indexes(table).await)
        .await
        .expect("indexes")
}

/// The names of `table`'s indexes.
pub async fn index_names(app: &Application, table: &str) -> Vec<String> {
    indexes(app, table).await.into_iter().map(|index| index.name).collect()
}

/// Whether `table` exists.
pub async fn has_table(app: &Application, table: &str) -> bool {
    let table = table.to_owned();
    app.scope(async move || laravel::db::default_connection()?.schema().has_table(table).await)
        .await
        .expect("has_table")
}

/// Drops `table`'s unique indexes, its primary key aside, through the schema builder (the
/// same change on every database). DDL commits the test's transaction on MySQL, so a
/// caller there runs on [`ddl_app`].
pub async fn drop_unique_indexes(table: &str) -> laravel::Result<()> {
    let connection = laravel::db::default_connection()?;
    let names: Vec<String> = connection
        .schema()
        .indexes(table)
        .await?
        .into_iter()
        .filter(|index| index.unique && !index.primary)
        .map(|index| index.name)
        .collect();
    assert!(!names.is_empty(), "{table} has a unique index");
    connection
        .schema()
        .alter(table, |blueprint| {
            for name in names {
                blueprint.drop_unique(name);
            }
        })
        .await
}

/// The app for a test that runs DDL mid-test: `configure_with(panel)`, except on
/// MySQL, where DDL commits the test's transaction, so a scratch database that [`migrated`]
/// migrates. The scratch database is left to the next run's sweep.
pub fn ddl_app(panel: BackroomPanel) -> Application {
    match driver() {
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => configure_on(panel, scratch().url()).create(),
        _ => configure_with(panel).create(),
    }
}

/// [`ddl_app`] for the default test panel (`common::panel()`).
pub fn create_ddl() -> Application {
    ddl_app(panel())
}

/// [`ddl_app`] for multi-panel tests (`configure_panels`).
pub fn ddl_panels_app(panels: Vec<BackroomPanel>) -> Application {
    match driver() {
        laravel::db::Driver::MySql | laravel::db::Driver::MariaDb => {
            configure_panels_on(panels, scratch().url()).create()
        }
        _ => configure_panels(panels).create(),
    }
}

/// Migrates a [`ddl_app`]'s scratch database; nothing where the app is already migrated.
pub async fn migrated(app: &Application) {
    if matches!(driver(), laravel::db::Driver::MySql | laravel::db::Driver::MariaDb) {
        app.command("migrate").await.assert_successful();
    }
}

/// Skips the test on `$driver`, with the reason on stderr (`SKIP <module>: <reason>`).
#[macro_export]
macro_rules! skip_on {
    ($driver:ident, $reason:expr) => {
        if $crate::driver() == laravel::db::Driver::$driver {
            eprintln!("SKIP {}: {}", module_path!(), $reason);
            return;
        }
    };
}

/// Assert the queries of a draft, excluding session and token handling around it.
pub async fn read_only_draft<F: std::future::Future>(
    app: &Application,
    request: F,
    expected: &[(&str, &str)],
    tables: &[&str],
) -> F::Output {
    use std::sync::{Arc, Mutex};
    let statements = Arc::new(Mutex::new(Vec::new()));
    let recorded = statements.clone();
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if backroom::testing::in_draft() {
                recorded.lock().unwrap().push(query.sql.to_lowercase());
            }
        });
    })
    .await;
    let (result, reads) = backroom::testing::draft_reads(request).await;
    assert!(reads.iter().all(|(_, _, lock)| !lock), "locking store read: {reads:?}");
    for &(table, method) in expected {
        assert!(
            reads.contains(&(table, method, false)),
            "missing {table}.{method}: {reads:?}"
        );
    }
    let sql = statements.lock().unwrap();
    assert!(!sql.is_empty(), "expected reads");
    for statement in sql.iter() {
        assert!(
            statement.trim_start().starts_with("select ")
                && !statement.contains("for update")
                && !statement.contains("for share")
                && tables.iter().any(|name| statement.contains(name)),
            "{statement}"
        );
    }
    result
}

/// Language files as an app embeds them (`laravel::embed!("lang")`), written in the test:
/// `[("ru.json", RU)]`, sorted by name.
pub fn lang(files: &[(&'static str, &str)]) -> laravel::embed::Embedded {
    let files: Vec<(&'static str, &'static [u8])> = files
        .iter()
        .map(|(name, json)| (*name, &*json.as_bytes().to_vec().leak()))
        .collect();
    laravel::embed::Embedded::__new("/nowhere", files.leak())
}

/// What `backroom:lang:export <language>` writes, into a directory of its own: without `--out` the
/// command would write to this crate's `lang`.
pub async fn lang_export(app: &Application, language: &str) -> serde_json::Value {
    use laravel::testing::MakesConsoleRequests;

    let directory = tempfile::tempdir().expect("a directory");
    let file = directory.path().join(format!("{language}.json"));
    app.command(&format!("backroom:lang:export {language} --out {}", file.display()))
        .await
        .assert_successful();
    serde_json::from_str(&std::fs::read_to_string(&file).expect("written")).expect("a language file is JSON")
}
