//! Impersonation: who and whom, the database row,
//! the routes and the identity check, what an impersonation may do, and its audit.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::common::{self, User};
use backroom::prelude::*;
use futures::future::BoxFuture;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/admin/api/v2";
const HEADER: &str = "x-backroom-identity";

/// The people resource over the test app's `users`: admins see everyone; `support` people
/// everyone but rows named `Hidden`.
pub struct People {
    store: ModelStore<User>,
}

fn people_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("email", FieldType::String),
        FieldDef::new("role", FieldType::String),
    ]
}

impl People {
    pub(crate) fn new() -> Self {
        Self {
            store: ModelStore::read_only(people_fields()),
        }
    }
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
    fn title_field(&self) -> Option<&'static str> {
        Some("name")
    }
    fn fields(&self) -> Vec<FieldDef> {
        people_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let actor = &ctx.actor;
            Ok(if actor.has_role("admin") {
                Access::Allow
            } else if actor.has_role("support") {
                Access::Scope(FilterExpr::ne("name", "Hidden"))
            } else {
                Access::Deny
            })
        })
    }
}

pub(crate) fn panel(writes: bool) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin", "support"]).writes(writes))
}

fn app() -> Application {
    common::configure_with(panel(false)).create()
}

fn ddl_app() -> Application {
    common::ddl_app(panel(false))
}

fn app_writes() -> Application {
    common::configure_with(panel(true)).create()
}

/// A browser: its session cookies and the identity its screen was built for.
pub(crate) struct Browser {
    pub(crate) login: TestResponse,
    pub(crate) identity: String,
}

impl Browser {
    pub(crate) async fn sign_in(app: &Application, user: &User) -> Self {
        let login = app.post(format!("/test-login/{}", user.id)).await;
        login.assert_ok();
        let mut browser = Self {
            login,
            identity: String::new(),
        };
        browser.refresh(app).await;
        browser
    }

    /// Reads the identity `/schema` reports now.
    pub(crate) async fn refresh(&mut self, app: &Application) -> Value {
        let schema = app.get(format!("{API}/schema")).with_cookies_from(&self.login).await;
        schema.assert_ok();
        let body = schema.json();
        self.identity = body["identity"].as_str().expect("an identity").to_owned();
        body
    }

    pub(crate) fn get(&self, app: &Application, path: &str) -> laravel::testing::TestRequest {
        app.get(format!("{API}{path}"))
            .with_cookies_from(&self.login)
            .header(HEADER, &self.identity)
    }

    pub(crate) fn send(&self, request: laravel::testing::TestRequest) -> laravel::testing::TestRequest {
        request
            .with_cookies_from(&self.login)
            .header("sec-fetch-site", "same-origin")
            .header(HEADER, &self.identity)
    }

    pub(crate) fn post(&self, app: &Application, path: &str, body: Value) -> laravel::testing::TestRequest {
        self.send(app.post(format!("{API}{path}"))).json(body)
    }

    pub(crate) fn patch(&self, app: &Application, path: &str, body: Value) -> laravel::testing::TestRequest {
        self.send(app.patch(format!("{API}{path}"))).json(body)
    }

    /// Starts viewing as `target`; the browser takes the new identity.
    pub(crate) async fn view_as(&mut self, app: &Application, target: &User) -> TestResponse {
        let started = self
            .post(app, "/impersonation", json!({ "record_id": target.id.to_string() }))
            .await;
        if started.status() == 200 {
            self.identity = started.json()["identity"]
                .as_str()
                .expect("the new identity")
                .to_owned();
        }
        started
    }

    pub(crate) async fn stop(&mut self, app: &Application) -> TestResponse {
        let stopped = self.send(app.delete(format!("{API}/impersonation"))).await;
        if stopped.status() == 200 {
            self.identity = stopped.json()["identity"]
                .as_str()
                .expect("the identity after")
                .to_owned();
        }
        stopped
    }
}

/// Whoever an admin views as is resolved in the admin's language, on the page and in the API: only
/// the admin's own login is read before their language is known.
#[laravel::test]
async fn the_viewed_person_is_resolved_in_the_admins_language() {
    type Heard = Arc<std::sync::Mutex<Vec<(Value, String)>>>;
    let heard = Heard::default();
    let noting = heard.clone();
    let panel = panel(false)
        .language("ru")
        .locale_resolver(|_| async { Ok(Some("ru".to_owned())) })
        .actor_resolver(move |user_id| {
            let said = (user_id.clone(), laravel::lang::locale());
            noting.lock().expect("heard").push(said);
            async move {
                let user = User::find(user_id.as_i64().unwrap_or_default()).await?;
                Ok(user.map(|user| ResolvedHuman::new([user.role])))
            }
        });
    let app = common::configure_with(panel).create();
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "editor").await;
    let mut browser = Browser::sign_in(&app, &ada).await;
    browser.view_as(&app, &mia).await.assert_ok();
    for path in ["/admin", "/admin/api/v2/schema"] {
        heard.lock().expect("heard").clear();
        let request = app.get(path).with_cookies_from(&browser.login);
        request.header(HEADER, &browser.identity).await.assert_ok();
        let heard = std::mem::take(&mut *heard.lock().expect("heard"));
        let of_mia: Vec<_> = heard.iter().filter(|(id, _)| *id == json!(mia.id)).collect();
        assert!(
            !of_mia.is_empty() && of_mia.iter().all(|(_, locale)| locale == "ru"),
            "{path}: {heard:?}"
        );
    }
}

pub(crate) fn key_of(response: &TestResponse) -> Value {
    response.json()["error"]["key"].clone()
}

pub(crate) async fn rows(app: &Application, sql: &str) -> i64 {
    common::count_sql(app, sql.to_owned()).await
}

async fn rename(app: &Application, user: &User, name: &str) {
    let (id, name) = (user.id, name.to_owned());
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("name", name))
            .await
    })
    .await
    .expect("renamed");
}

pub(crate) async fn set_role(app: &Application, user: &User, role: &str) {
    let (id, role) = (user.id, role.to_owned());
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::Values::new().set("role", role))
            .await
    })
    .await
    .expect("role set");
}

pub(crate) async fn audit_rows(app: &Application, event: &str) -> Vec<Value> {
    let event = event.to_owned();
    app.scope(async move || {
        backroom::audit::AuditLog::query()
            .filter(backroom::audit::AuditLog::event.eq(event))
            .get()
            .await
    })
    .await
    .expect("audit rows")
    .into_iter()
    .map(|row| serde_json::to_value(row).expect("a row"))
    .collect()
}

pub(crate) async fn boot_error(panel: BackroomPanel, auth: bool) -> String {
    let builder = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        });
    let builder = if auth {
        builder.with_auth(|auth, _| {
            auth.session::<laravel::model::Users<User>>();
        })
    } else {
        builder
    };
    builder
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// The declaration's boot checks.
#[tokio::test]
async fn boot_needs_the_user_resource_its_key_and_a_session_guard() {
    let without_resource = common::panel().impersonation::<User>(|i| i.auth_key(User::id));
    let error = boot_error(without_resource, true).await;
    assert!(error.contains("has no registered resource"), "{error}");

    let without_key = common::panel().resource(People::new()).impersonation::<User>(|i| i);
    let error = boot_error(without_key, true).await;
    assert!(error.contains("auth_key"), "{error}");

    let without_guard = common::panel()
        .resource(People::new())
        .impersonation::<User>(|i| i.auth_key(User::id));
    let error = boot_error(without_guard, false).await;
    assert!(error.contains("session guard"), "{error}");
}

/// Start, the identities, stop, and the lifecycle rows.
#[laravel::test(app = app)]
async fn start_and_stop_switch_the_identity_and_write_one_event_each(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    let own = browser.identity.clone();

    // The shell's bootstrap carries the same identity.
    let shell = app.get("/admin").with_cookies_from(&browser.login).await;
    assert!(shell.text().contains(&format!("\"identity\":\"{own}\"")));

    let started = browser.view_as(&app, &mia).await;
    started.assert_ok();
    assert_ne!(browser.identity, own);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL"
        )
        .await,
        1
    );
    let events = audit_rows(&app, "impersonation.started").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["actor_id"], format!("user:{}", lena.id));
    assert_eq!(events[0]["impersonator_id"], Value::Null);
    assert_eq!(events[0]["surface"], "web");
    assert_eq!(events[0]["resource_slug"], "people");
    assert_eq!(events[0]["subject_id"], mia.id.to_string());
    assert_eq!(events[0]["after"]["target"], format!("user:{}", mia.id));

    // The manifest is the person's, with who is really there.
    let schema = app.get(format!("{API}/schema")).with_cookies_from(&browser.login).await;
    let body = schema.json();
    assert_eq!(body["identity"], browser.identity.as_str());
    assert_eq!(body["actor"]["id"], format!("user:{}", mia.id));
    assert_eq!(body["actor"]["impersonated_by"]["id"], format!("user:{}", lena.id));
    assert_eq!(body["actor"]["impersonation"]["read_only"], true);
    assert_eq!(body["actor"]["can_impersonate"], false);
    assert_eq!(body["actor"]["can_manage_tokens"], false);
    // The ETag varies with the identity.
    let mine = app
        .get(format!("{API}/schema"))
        .with_cookies_from(&Browser::sign_in(&app, &lena).await.login)
        .await;
    assert_ne!(mine.header("etag"), schema.header("etag"));

    // A second start is refused while one is live.
    let again = browser.view_as(&app, &mia).await;
    again.assert_status(409);
    assert_eq!(key_of(&again), "impersonation.already");

    let stopped = browser.stop(&app).await;
    stopped.assert_ok();
    assert_eq!(browser.identity, own);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'stopped' AND live_key IS NULL"
        )
        .await,
        1
    );
    let events = audit_rows(&app, "impersonation.stopped").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["after"]["minutes"], 0);
    // Back as the admin, the old screen's identity is refused.
    let schema = browser.refresh(&app).await;
    assert_eq!(schema["actor"]["id"], format!("user:{}", lena.id));
    assert_eq!(schema["actor"]["impersonated_by"], Value::Null);
    // Stopping with nothing live writes nothing.
    browser.stop(&app).await.assert_ok();
    assert_eq!(audit_rows(&app, "impersonation.stopped").await.len(), 1);
}

/// Who may start, as whom, and through which door.
#[laravel::test(app = app)]
async fn start_refuses_with_its_envelope(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let sam = common::user(&app, "sam@example.com", "support").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let hidden = common::user(&app, "hidden@example.com", "moderator").await;
    rename(&app, &hidden, "Hidden").await;
    let lena_browser = Browser::sign_in(&app, &lena).await;

    // The admin themself, a privileged target (admin or an impersonating role).
    for target in [&lena, &ada, &sam] {
        let refused = lena_browser
            .post(&app, "/impersonation", json!({ "record_id": target.id.to_string() }))
            .await;
        refused.assert_status(403);
        assert_eq!(key_of(&refused), "impersonation.target_not_allowed");
    }
    // A missing or malformed record is `404`.
    for key in ["999999", "abc"] {
        lena_browser
            .post(&app, "/impersonation", json!({ "record_id": key }))
            .await
            .assert_status(404);
    }
    // Out of the admin's scope: `404`, not "not allowed".
    let sam_browser = Browser::sign_in(&app, &sam).await;
    sam_browser
        .post(&app, "/impersonation", json!({ "record_id": hidden.id.to_string() }))
        .await
        .assert_status(404);
    // Someone without an impersonating role.
    let mia_browser = Browser::sign_in(&app, &mia).await;
    let refused = mia_browser
        .post(&app, "/impersonation", json!({ "record_id": hidden.id.to_string() }))
        .await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "impersonation.not_permitted");
    // A stale identity, or none: `409`, nothing inserted.
    let stale = lena_browser
        .send(app.post(format!("{API}/impersonation")))
        .header(HEADER, "0000000000000000")
        .json(json!({ "record_id": mia.id.to_string() }))
        .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["code"], "identity_changed");
    app.post(format!("{API}/impersonation"))
        .with_cookies_from(&lena_browser.login)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_status(409);
    // A cross-site request without a token is the framework's `403` `TokenMismatch`.
    app.post(format!("{API}/impersonation"))
        .with_cookies_from(&lena_browser.login)
        .header("sec-fetch-site", "cross-site")
        .header(HEADER, &lena_browser.identity)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_status(403)
        .assert_header("x-csrf-error", "token-mismatch");
    // A request-guard user, with no session login or another session login: no session login.
    let guarded = app
        .post(format!("{API}/impersonation"))
        .acting_as(&lena)
        .header("sec-fetch-site", "same-origin")
        .header(HEADER, &lena_browser.identity)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await;
    guarded.assert_status(403);
    assert_eq!(key_of(&guarded), "impersonation.no_session");
    let mixed = mia_browser
        .send(app.post(format!("{API}/impersonation")))
        .acting_as(&lena)
        .header(HEADER, &lena_browser.identity)
        .json(json!({ "record_id": hidden.id.to_string() }))
        .await;
    mixed.assert_status(403);
    assert_eq!(key_of(&mixed), "impersonation.no_session");
    // Not on the bearer API.
    let token = common::token(&app, &format!("user:{}", lena.id), ActorKind::Human, &["admin"]).await;
    app.post("/api/admin/v2/impersonation")
        .token(&token)
        .json(json!({ "record_id": mia.id.to_string() }))
        .await
        .assert_status(404);
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_impersonations").await, 0);
}

/// `can_be_impersonated` replaces the default rule, narrowing or widening it.
#[tokio::test]
async fn the_apps_check_narrows_and_widens() {
    let narrow = common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People::new())
            .impersonation::<User>(|i| {
                i.auth_key(User::id)
                    .can_be_impersonated(|_admin, target| async move { Ok(!target.has_role("moderator")) })
            }),
    )
    .create();
    let lena = common::user(&narrow, "lena@example.com", "admin").await;
    let mia = common::user(&narrow, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&narrow, &lena).await;
    let refused = browser.view_as(&narrow, &mia).await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "impersonation.target_not_allowed");

    let wide = common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People::new())
            .impersonation::<User>(|i| i.auth_key(User::id).can_be_impersonated(|_, _| async { Ok(true) })),
    )
    .create();
    let lena = common::user(&wide, "lena@example.com", "admin").await;
    let ada = common::user(&wide, "ada@example.com", "admin").await;
    let mut browser = Browser::sign_in(&wide, &lena).await;
    browser.view_as(&wide, &ada).await.assert_ok();
    // Never the admin themself.
    browser.stop(&wide).await.assert_ok();
    browser.view_as(&wide, &lena).await.assert_status(403);
}

/// The list sidecar, the record flag and the manifest's.
#[laravel::test(app = app)]
async fn the_button_shows_only_where_a_start_would_pass(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let viv = common::user(&app, "viv@example.com", "viewer").await;
    let browser = Browser::sign_in(&app, &lena).await;

    let list = browser.get(&app, "/resources/people").await;
    list.assert_ok();
    let mut ids: Vec<String> = serde_json::from_value(list.json()["impersonatable"].clone()).expect("ids");
    ids.sort();
    let mut expected = vec![mia.id.to_string(), viv.id.to_string()];
    expected.sort();
    assert_eq!(ids, expected);
    let articles = browser.get(&app, "/resources/articles").await;
    assert!(articles.json().get("impersonatable").is_none());

    let record = browser
        .get(&app, &format!("/resources/people/records/{}", mia.id))
        .await;
    assert_eq!(record.json()["can_impersonate"], true);
    let record = browser
        .get(&app, &format!("/resources/people/records/{}", ada.id))
        .await;
    assert_eq!(record.json()["can_impersonate"], false);
    let schema = browser.get(&app, "/schema").await;
    assert_eq!(schema.json()["actor"]["can_impersonate"], true);
    let mia_browser = Browser::sign_in(&app, &mia).await;
    assert_eq!(
        mia_browser.get(&app, "/schema").await.json()["actor"]["can_impersonate"],
        false
    );
}

/// With `roles_from`, the sidecar resolves the page's people in one query.
#[tokio::test]
async fn the_sidecar_resolves_a_page_in_one_query() {
    let app = common::configure_with(panel(false).roles_from(User::role)).create();
    let lena = common::user(&app, "lena@example.com", "admin").await;
    for n in 0..6 {
        common::user(&app, &format!("p{n}@example.com"), "moderator").await;
    }
    let browser = Browser::sign_in(&app, &lena).await;
    let statements = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&statements);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains("\"users\"") || query.sql.contains("`users`") || query.sql.contains(" users") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    let list = browser.get(&app, "/resources/people").await;
    list.assert_ok();
    assert_eq!(list.json()["impersonatable"].as_array().map(Vec::len), Some(6));
    // The list, its count, the session login's own resolution and one batch: never one per row.
    let seen = statements.load(Ordering::SeqCst);
    assert!(seen <= 5, "{seen} statements on users");
}

/// The identity check before dispatch, and the bearer API untouched.
#[laravel::test(app = app)]
async fn every_session_request_carries_its_identity(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    let own = browser.identity.clone();
    browser.view_as(&app, &mia).await.assert_ok();

    browser.get(&app, "/resources/articles").await.assert_ok();
    let stale = app
        .get(format!("{API}/resources/articles"))
        .with_cookies_from(&browser.login)
        .header(HEADER, &own)
        .await;
    stale.assert_status(409);
    assert_eq!(stale.json()["error"]["key"], "error.identity_changed");
    app.get(format!("{API}/resources/articles"))
        .with_cookies_from(&browser.login)
        .await
        .assert_status(409);
    // A request-guard user never resolves an impersonation: it needs no identity.
    app.get(format!("{API}/resources/articles"))
        .acting_as(&lena)
        .await
        .assert_ok();
    // A `GET` the browser loads itself carries it in the query.
    app.get(format!("{API}/resources/articles?identity={}", browser.identity))
        .with_cookies_from(&browser.login)
        .await
        .assert_ok();
    app.get(format!("{API}/resources/articles?identity={own}"))
        .with_cookies_from(&browser.login)
        .await
        .assert_status(409);
    // Only a `GET` may.
    app.patch(format!(
        "{API}/resources/articles/records/{}?identity={}",
        article.id, browser.identity
    ))
    .with_cookies_from(&browser.login)
    .header("sec-fetch-site", "same-origin")
    .json(json!({ "title": "x" }))
    .await
    .assert_status(409);
    // `/schema` reports the identity whatever was sent.
    app.get(format!("{API}/schema"))
        .with_cookies_from(&browser.login)
        .header(HEADER, &own)
        .await
        .assert_ok();
    // The bearer API never reads the session: the token's actor, cookies or not.
    let token = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let bearer = app
        .get("/api/admin/v2/schema")
        .with_cookies_from(&browser.login)
        .token(&token)
        .await;
    bearer.assert_ok();
    assert_eq!(
        bearer.json()["actor"]["id"],
        common::admin_agent_id("agent:bot", &["admin"]).as_str()
    );
}

/// Read-only impersonation, the never-list, and abilities unchanged.
#[laravel::test(app = app)]
async fn read_only_impersonation_refuses_at_execution(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mia_own = Browser::sign_in(&app, &mia).await;
    let own_record = mia_own
        .get(&app, &format!("/resources/articles/records/{}", article.id))
        .await;
    own_record.assert_ok();

    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let record = browser
        .get(&app, &format!("/resources/articles/records/{}", article.id))
        .await;
    record.assert_ok();
    // The person's buttons less what this session can't run: every action that writes is left
    // out, as a run would refuse it (the person's own page offers them).
    let own = own_record.json()["actions"].clone();
    assert_eq!(
        own,
        json!({ "fail": null, "publish": null, "purge": null, "touch": null })
    );
    assert_eq!(record.json()["actions"], json!({}));
    assert_eq!(
        browser.get(&app, "/schema").await.json()["resources"],
        mia_own.get(&app, "/schema").await.json()["resources"]
    );

    let edit = browser
        .patch(
            &app,
            &format!("/resources/articles/records/{}", article.id),
            json!({ "title": "Edited" }),
        )
        .await;
    edit.assert_status(403);
    assert_eq!(key_of(&edit), "impersonation.read_only");
    let create = browser
        .post(
            &app,
            "/resources/articles",
            json!({ "title": "New", "status": "draft" }),
        )
        .await;
    assert_eq!(key_of(&create), "impersonation.read_only");
    let delete = browser
        .send(app.delete(format!("{API}/resources/articles/records/{}", article.id)))
        .await;
    assert_eq!(key_of(&delete), "impersonation.read_only");
    let touch = browser
        .post(
            &app,
            "/resources/articles/actions/touch",
            json!({ "target_ids": [article.id.to_string()], "input": {} }),
        )
        .await;
    touch.assert_status(403);
    assert_eq!(key_of(&touch), "impersonation.read_only");
    // Never while impersonating: an approval request, tokens, notice receipts, exports.
    let publish = browser
        .post(
            &app,
            "/resources/articles/actions/publish",
            json!({ "target_ids": [article.id.to_string()], "input": {} }),
        )
        .await;
    publish.assert_status(403);
    assert_eq!(key_of(&publish), "impersonation.not_allowed");
    for refused in [
        browser.get(&app, "/tokens").await,
        browser.post(&app, "/notifications/read-all", json!({})).await,
        browser.get(&app, "/resources/articles/export").await,
    ] {
        refused.assert_status(403);
        assert_eq!(key_of(&refused), "impersonation.not_allowed");
    }
    // The language belongs to the viewer.
    browser
        .post(&app, "/locale", json!({ "locale": null }))
        .await
        .assert_status(204);
    // Nothing changed.
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM articles WHERE title = 'Draft'").await,
        1
    );
    // The person's own session is unchanged.
    mia_own
        .patch(
            &app,
            &format!("/resources/articles/records/{}", article.id),
            json!({ "title": "Mine" }),
        )
        .await
        .assert_ok();
}

/// With `writes(true)` changes run as the person and name both people.
#[laravel::test(app = app_writes)]
async fn writes_name_both_people(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    assert_eq!(
        browser.get(&app, "/schema").await.json()["actor"]["impersonation"]["read_only"],
        false
    );

    browser
        .patch(
            &app,
            &format!("/resources/articles/records/{}", article.id),
            json!({ "title": "Edited" }),
        )
        .await
        .assert_ok();
    browser
        .send(app.delete(format!("{API}/resources/articles/records/{}", article.id)))
        .await
        .assert_status(204);
    for event in ["resource.updated", "resource.deleted"] {
        let rows = audit_rows(&app, event).await;
        assert_eq!(rows.len(), 1, "{event}");
        assert_eq!(rows[0]["actor_id"], format!("user:{}", mia.id));
        assert_eq!(rows[0]["impersonator_id"], format!("user:{}", lena.id));
    }
    // A keyed action's receipt belongs to this impersonation.
    let other = common::article(&app, "Other", "draft").await;
    browser
        .send(app.post(format!("{API}/resources/articles/actions/touch")))
        .json(json!({ "target_ids": [other.id.to_string()], "input": {}, "idempotency_key": "k-1" }))
        .await
        .assert_ok();
    // Under a kind no actor has: no real actor id can collide with it, and it fits the column.
    assert_eq!(
        common::count_sql(
            &app,
            "SELECT COUNT(*) FROM backroom_action_keys WHERE actor_kind = 'impersonation' AND length(actor_id) = 36"
                .to_owned()
        )
        .await,
        1
    );
    assert_eq!(
        common::count_sql(
            &app,
            format!(
                "SELECT COUNT(*) FROM backroom_action_keys WHERE actor_id = 'user:{}'",
                mia.id
            )
        )
        .await,
        0,
        "never the person's own receipts"
    );
    // The audit filters.
    let audit = Browser::sign_in(&app, &lena).await;
    let impersonated = audit.get(&app, "/audit?impersonated=true").await;
    impersonated.assert_ok();
    let events: Vec<String> = impersonated.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["event"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(
        events.iter().all(|event| !event.starts_with("impersonation.")),
        "{events:?}"
    );
    assert!(events.contains(&"resource.updated".to_owned()));
    let by_lena = audit.get(&app, &format!("/audit?impersonator=user:{}", lena.id)).await;
    let body = by_lena.json();
    let events: Vec<&str> = body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["event"].as_str())
        .collect();
    assert!(events.contains(&"impersonation.started"), "{events:?}");
    assert!(events.contains(&"resource.updated"), "{events:?}");
    assert!(body["actors"].to_string().contains(&format!("user:{}", lena.id)));
    audit.get(&app, "/audit?impersonated=maybe").await.assert_status(422);
}

/// Each end reason ends the row once, and the old screen gets `409`.
#[laravel::test(app = app)]
async fn each_end_reason_ends_the_row_once(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;

    // `target_not_allowed`: the person gains an impersonating role.
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    set_role(&app, &mia, "support").await;
    browser.get(&app, "/resources/articles").await.assert_status(409);
    set_role(&app, &mia, "moderator").await;

    // `target_unavailable`: the person's row is out of reach (renamed, for a support admin).
    let sam = common::user(&app, "sam@example.com", "support").await;
    let mut support = Browser::sign_in(&app, &sam).await;
    support.view_as(&app, &mia).await.assert_ok();
    rename(&app, &mia, "Hidden").await;
    support.get(&app, "/resources/articles").await.assert_status(409);
    rename(&app, &mia, "Test").await;

    // `admin_lost_access`: the admin loses the role, then no longer resolves.
    browser.refresh(&app).await;
    browser.view_as(&app, &mia).await.assert_ok();
    set_role(&app, &lena, "moderator").await;
    browser.get(&app, "/resources/articles").await.assert_status(409);
    set_role(&app, &lena, "admin").await;
    browser.refresh(&app).await;
    browser.view_as(&app, &mia).await.assert_ok();
    set_role(&app, &lena, "nobody").await;
    browser.get(&app, "/resources/articles").await.assert_status(401);
    set_role(&app, &lena, "admin").await;

    // `stopped` even when the person is gone: no other reason first.
    browser.refresh(&app).await;
    browser.view_as(&app, &mia).await.assert_ok();
    app.scope(async || {
        laravel::db::table("users")
            .filter(laravel::db::col("email").eq("mia@example.com"))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    browser.stop(&app).await.assert_ok();

    for (reason, expected) in [
        ("admin_lost_access", 2),
        ("stopped", 1),
        ("target_not_allowed", 1),
        ("target_unavailable", 1),
    ] {
        let found = rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = '{reason}'"),
        )
        .await;
        assert_eq!(found, expected, "{reason}");
    }
    assert_eq!(audit_rows(&app, "impersonation.ended").await.len(), 4);
    assert_eq!(audit_rows(&app, "impersonation.stopped").await.len(), 1);
    // The `admin_lost_access` row of an admin who no longer resolved names the stored admin.
    let ended = audit_rows(&app, "impersonation.ended").await;
    assert!(
        ended
            .iter()
            .all(|row| row["actor_id"] == format!("user:{}", lena.id) || row["actor_id"] == format!("user:{}", sam.id))
    );
}

/// Expiry ends the row once, however many requests see it, and the sweep.
#[laravel::test(app = app)]
async fn expiry_ends_the_row_once(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();

    let later = laravel::now()
        .timestamp()
        .checked_add(std::time::Duration::from_secs(2 * 3600))
        .expect("later");
    let (first, second) = backroom::testing::travel_to(later, async {
        futures::join!(
            browser.get(&app, "/resources/articles").into_future(),
            browser.get(&app, "/resources/articles").into_future()
        )
    })
    .await;
    first.assert_status(409);
    second.assert_status(409);
    assert_eq!(audit_rows(&app, "impersonation.ended").await.len(), 1);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'ttl'"
        )
        .await,
        1
    );

    // The sweep ends abandoned rows past their expiry and leaves live ones.
    let mut other = Browser::sign_in(&app, &lena).await;
    other.view_as(&app, &mia).await.assert_ok();
    let runtime = app.scope(async || backroom::panel().await).await.expect("runtime");
    let ended = app
        .scope(async move || backroom::impersonation::sweep(&runtime, 500).await)
        .await
        .expect("swept");
    assert_eq!(ended, 0);
    let runtime = app.scope(async || backroom::panel().await).await.expect("runtime");
    let ended = backroom::testing::travel_to(
        later,
        app.scope(async move || backroom::impersonation::sweep(&runtime, 500).await),
    )
    .await
    .expect("swept");
    assert_eq!(ended, 1);
    app.command("backroom:impersonations:sweep").await.assert_successful();
}

/// Two Starts in one session at once leave one live row.
#[laravel::test(app = app)]
async fn concurrent_starts_leave_one_live_row(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let viv = common::user(&app, "viv@example.com", "viewer").await;
    let browser = Browser::sign_in(&app, &lena).await;
    let (a, b) = futures::join!(
        browser
            .post(&app, "/impersonation", json!({ "record_id": mia.id.to_string() }))
            .into_future(),
        browser
            .post(&app, "/impersonation", json!({ "record_id": viv.id.to_string() }))
            .into_future()
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL"
        )
        .await,
        1
    );
    assert_eq!(audit_rows(&app, "impersonation.started").await.len(), 1);
}

/// A stale Stop can't end a newer impersonation, and the old screen stays
/// refused after a stop.
#[laravel::test(app = app)]
async fn a_stale_stop_ends_nothing(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let viv = common::user(&app, "viv@example.com", "viewer").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let first = browser.identity.clone();
    browser.stop(&app).await.assert_ok();
    browser.view_as(&app, &viv).await.assert_ok();

    let stale = app
        .delete(format!("{API}/impersonation"))
        .with_cookies_from(&browser.login)
        .header("sec-fetch-site", "same-origin")
        .header(HEADER, &first)
        .await;
    stale.assert_status(409);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL"
        )
        .await,
        1
    );
    // The first screen's writes never run as anyone.
    app.get(format!("{API}/resources/articles"))
        .with_cookies_from(&browser.login)
        .header(HEADER, &first)
        .await
        .assert_status(409);
}

/// A transition whose audit row can't be written leaves nothing behind.
#[laravel::test(app = ddl_app)]
async fn a_failed_audit_insert_rolls_the_start_back(app: Application) {
    common::migrated(&app).await;
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    app.scope(async || {
        laravel::db::default_connection()?
            .query("ALTER TABLE backroom_audit_logs RENAME TO m18b_audit_away")
            .statement()
            .await
    })
    .await
    .expect("renamed");
    let failed = browser.view_as(&app, &mia).await;
    assert!(failed.status().is_server_error(), "{}", failed.status());
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_impersonations").await, 0);
}

/// An approval says why it can't be decided while impersonating.
#[laravel::test(app = app)]
async fn approvals_cant_be_decided_while_impersonating(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mia_own = Browser::sign_in(&app, &mia).await;
    let requested = mia_own
        .post(
            &app,
            "/resources/articles/actions/publish",
            json!({ "target_ids": [article.id.to_string()], "input": {} }),
        )
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();

    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let shown = browser.get(&app, &format!("/approvals/{approval}")).await;
    shown.assert_ok();
    assert_eq!(shown.json()["data"]["decision"]["reason_code"], "impersonating");
    let decided = browser
        .post(&app, &format!("/approvals/{approval}/approve"), json!({}))
        .await;
    decided.assert_status(403);
    assert_eq!(key_of(&decided), "impersonation.not_allowed");
}

/// The waiting badge reads nothing while impersonating, even someone who could decide.
#[tokio::test]
async fn the_badge_is_zero_while_impersonating_an_approver() {
    let wide = common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People::new())
            .impersonation::<User>(|i| i.auth_key(User::id).can_be_impersonated(|_, _| async { Ok(true) })),
    )
    .create();
    let lena = common::user(&wide, "lena@example.com", "admin").await;
    let ada = common::user(&wide, "ada@example.com", "admin").await;
    let mia = common::user(&wide, "mia@example.com", "moderator").await;
    let article = common::article(&wide, "Draft", "draft").await;
    Browser::sign_in(&wide, &mia)
        .await
        .post(
            &wide,
            "/resources/articles/actions/publish",
            json!({ "target_ids": [article.id.to_string()], "input": {} }),
        )
        .await
        .assert_status(202);
    let mut browser = Browser::sign_in(&wide, &lena).await;
    assert_eq!(browser.get(&wide, "/approvals/waiting").await.json()["count"], 1);
    browser.view_as(&wide, &ada).await.assert_ok();
    assert_eq!(browser.get(&wide, "/approvals/waiting").await.json()["count"], 0);
    let ada_own = Browser::sign_in(&wide, &ada).await;
    assert_eq!(ada_own.get(&wide, "/approvals/waiting").await.json()["count"], 1);
}

/// A row that allows changes is read again after the target's re-check, so a Stop (or
/// the TTL) landing while an app's `can_be_impersonated` runs never lets the request write.
#[tokio::test]
async fn a_stop_during_the_target_check_refuses_the_write() {
    static ARMED: AtomicBool = AtomicBool::new(false);
    let app = common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People::new())
            .impersonation::<User>(|i| {
                i.auth_key(User::id)
                    .writes(true)
                    .can_be_impersonated(|_admin, target| async move {
                        if ARMED.swap(false, Ordering::SeqCst) {
                            // Another tab's Stop, committed while this check runs.
                            laravel::db::table("backroom_impersonations")
                                .filter(laravel::db::col("live_key").is_not_null())
                                .update(
                                    laravel::db::Values::new()
                                        .set("live_key", Option::<String>::None)
                                        .set("end_reason", "stopped"),
                                )
                                .await?;
                        }
                        Ok(!target.has_role("admin"))
                    })
            }),
    )
    .create();
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    ARMED.store(true, Ordering::SeqCst);
    let late = browser
        .patch(
            &app,
            &format!("/resources/articles/records/{}", article.id),
            json!({ "title": "Late" }),
        )
        .await;
    late.assert_status(409);
    assert_eq!(key_of(&late), "error.identity_changed");
    assert_eq!(
        rows(
            &app,
            &format!(
                "SELECT COUNT(*) FROM articles WHERE id = {} AND title = 'Draft'",
                article.id
            )
        )
        .await,
        1,
        "nothing was written as the person"
    );
}

/// A row whose TTL passes while an app's `can_be_impersonated` runs ends through the
/// audited `ttl` transition, and the write is refused.
#[tokio::test]
async fn the_ttl_passing_during_the_target_check_ends_the_row() {
    static EXPIRE: AtomicBool = AtomicBool::new(false);
    let app = common::configure_with(
        common::panel()
            .discover(module_path!())
            .resource(People::new())
            .impersonation::<User>(|i| {
                i.auth_key(User::id)
                    .writes(true)
                    .can_be_impersonated(|_admin, target| async move {
                        if EXPIRE.swap(false, Ordering::SeqCst) {
                            laravel::db::table("backroom_impersonations")
                                .filter(laravel::db::col("live_key").is_not_null())
                                .update(
                                    laravel::db::Values::new().set("expires_at", laravel::time::Timestamp::UNIX_EPOCH),
                                )
                                .await?;
                        }
                        Ok(!target.has_role("admin"))
                    })
            }),
    )
    .create();
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let article = common::article(&app, "Draft", "draft").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    EXPIRE.store(true, Ordering::SeqCst);
    let late = browser
        .patch(
            &app,
            &format!("/resources/articles/records/{}", article.id),
            json!({ "title": "Late" }),
        )
        .await;
    late.assert_status(409);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NULL AND end_reason = 'ttl'"
        )
        .await,
        1,
        "the row ended with `ttl` at once"
    );
    assert_eq!(
        audit_rows(&app, "impersonation.ended").await.len(),
        1,
        "and the end is audited"
    );
}

/// When the admin's own login can't be loaded any more (the user was deleted), the
/// session's live row ends at once with `admin_lost_access`, named for the stored admin.
#[laravel::test(app = app)]
async fn a_deleted_admin_ends_the_row(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    app.scope(async || {
        laravel::db::table("users")
            .filter(laravel::db::col("email").eq("lena@example.com"))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    browser.get(&app, "/resources/articles").await.assert_status(401);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE end_reason = 'admin_lost_access' AND live_key IS NULL"
        )
        .await,
        1
    );
    let ended = audit_rows(&app, "impersonation.ended").await;
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["actor_id"], format!("user:{}", lena.id));
}

/// `login_changed` names the admin who started the row, not the session's new login.
#[laravel::test(app = app)]
async fn login_changed_names_the_admin_who_started(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    // The session's row was Ada's (the test session store can't keep one session across logins).
    let ada_id = format!("user:{}", ada.id);
    let stored = ada_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_impersonations")
            .filter(laravel::db::col("live_key").is_not_null())
            .update(
                laravel::db::Values::new()
                    .set("login_id", stored.clone())
                    .set("impersonator_id", stored),
            )
            .await
    })
    .await
    .expect("updated");
    browser.get(&app, "/resources/articles").await.assert_status(409);
    let ended = audit_rows(&app, "impersonation.ended").await;
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["actor_id"], ada_id, "the admin who started it");
    assert_eq!(ended[0]["after"]["reason"], "login_changed");
}

/// A request-guard user the panel refuses never ends the browser session's row.
#[laravel::test(app = app)]
async fn a_refused_request_guard_user_leaves_the_session_row_alone(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let nobody = common::user(&app, "nobody@example.com", "nobody").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let guarded = app
        .get(format!("{API}/resources/articles"))
        .with_cookies_from(&browser.login)
        .acting_as(&nobody)
        .await;
    // Refused as unknown to the panel: the path that ends a session login's row.
    guarded.assert_status(401);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL"
        )
        .await,
        1,
        "the browser's view as Mia goes on"
    );
    browser.get(&app, "/resources/articles").await.assert_ok();
}

/// The same `users` rows as another user model: a request guard for it sets the same ids.
#[laravel::model::model(table = "users")]
#[derive(laravel::auth::Authenticatable)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: laravel::hash::PasswordHash,
    pub role: String,
    #[serde(skip)]
    pub remember_token: Option<laravel::auth::RememberToken>,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

/// A request-guard user of another model with the session login's id never takes
/// over the browser's view as someone, and leaves its row alone.
#[laravel::test(app = app)]
async fn another_models_request_user_never_inherits_the_view(app: Application) {
    let lena = common::user(&app, "lena@example.com", "admin").await;
    let mia = common::user(&app, "mia@example.com", "moderator").await;
    let mut browser = Browser::sign_in(&app, &lena).await;
    browser.view_as(&app, &mia).await.assert_ok();
    let member = Member::find(lena.id).await.expect("query").expect("the same row");
    let other = browser.get(&app, "/schema").acting_as(&member).await;
    assert!(
        other.json()["actor"]["impersonated_by"].is_null(),
        "a `Member` request user is not Lena's session login: {}",
        other.text()
    );
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_impersonations WHERE live_key IS NOT NULL"
        )
        .await,
        1,
        "the browser's view as Mia goes on"
    );
    browser.get(&app, "/resources/articles").await.assert_ok();
}

/// The public token API takes the context, so code handed one while someone is
/// viewed as can't mint or revoke tokens as them.
#[laravel::test(app = app)]
async fn the_public_token_api_refuses_while_viewing_as(app: Application) {
    let errors = app
        .scope(async || {
            let runtime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .unwrap();
            let human = |id: &str| Actor::human(id).roles(["admin"]);
            let ctx = backroom::testing::impersonated(
                runtime.context(human("user:2"), Surface::Web, "test"),
                human("user:1"),
            );
            let admins = ["admin".to_owned()];
            let request = backroom::security::tokens::MintRequest::new("as someone", ActorKind::Agent)
                .actor_id("agent:m")
                .read_only(true);
            let minted = backroom::security::tokens::mint(&ctx, &admins, request)
                .await
                .unwrap_err();
            let revoked = backroom::security::tokens::revoke(&ctx, &admins, "any")
                .await
                .unwrap_err();
            [minted, revoked]
        })
        .await;
    for error in errors {
        assert_eq!(error.status(), 403);
        assert!(
            error.to_string().contains("impersonation") || format!("{error:?}").contains("impersonation.not_allowed"),
            "{error:?}"
        );
    }
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_tokens").await, 0);
}
