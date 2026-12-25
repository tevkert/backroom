//! The showcase's test apps: the app as `order_ops::configure_with` builds it, seeded once per
//! database copy and checked against the wire contract, so every admin API reply in these tests is
//! held to the same contract as backroom's own. Each test takes its app from here
//! (`#[laravel::test(app = crate::common::create)]`).

use backroom::Token;
use backroom_test_support as support;
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use order_ops::Extensions;
use order_ops::models::{Order, Product, User};
use serde_json::{Value, json};

/// The database the showcase's tests use: `BACKROOM_TEST_DATABASE_URL` with `_ops` after its
/// database name (other suites borrow the plain name), or in-memory SQLite.
pub fn database_url() -> String {
    support::database_url_for("ops")
}

/// Which database this run tests.
pub fn driver() -> laravel::db::Driver {
    support::driver()
}

/// The app with the current extensions.
pub fn create() -> Application {
    configure().create()
}

/// The app with the frozen extensions and the legacy bindings.
#[cfg(feature = "compat")]
pub fn create_frozen() -> Application {
    configure_with(Extensions::Frozen).create()
}

pub fn configure() -> ApplicationBuilder {
    configure_with(Extensions::Current)
}

/// The app in `mode`, seeded, in a per-test transaction.
pub fn configure_with(mode: Extensions) -> ApplicationBuilder {
    support::with_wire_contract(
        support::with_test_settings(builder(mode, &database_url()))
            .refresh_database()
            .seed_once(order_ops::seeders::database),
    )
}

/// The app on `url`, a scratch database whose writes commit (a race needs two sessions to see
/// each other's rows): nothing migrated or seeded until the test runs the commands.
pub fn configure_on(url: &str) -> ApplicationBuilder {
    support::with_wire_contract(support::with_test_settings(builder(Extensions::Current, url)))
}

pub fn native() -> Application {
    support::with_wire_contract(
        support::with_test_settings(configured(Extensions::Current, &database_url(), true))
            .refresh_database()
            .seed_once(order_ops::seeders::database),
    )
    .create()
}

fn builder(mode: Extensions, url: &str) -> ApplicationBuilder {
    configured(mode, url, false)
}

fn configured(mode: Extensions, url: &str, native: bool) -> ApplicationBuilder {
    order_ops::app::configure_mode(mode, native)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_URL", "http://localhost"),
            ("DATABASE_URL", url),
            ("SESSION_DRIVER", "memory"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("BCRYPT_ROUNDS", "4"),
        ])
}

/// The session API a person's browser uses.
pub const SESSION: &str = "/admin/api/v2";
/// The token API.
pub const API: &str = "/api/admin/v2";

/// A seeded person, by email.
pub async fn user(app: &Application, email: &'static str) -> User {
    app.scope(async move || User::query().filter(User::email.eq(email)).first().await)
        .await
        .expect("query")
        .unwrap_or_else(|| panic!("the seeded {email}"))
}

/// A seeded order, by number, as stored now.
pub async fn order(app: &Application, number: &str) -> Order {
    let number = number.to_owned();
    app.scope(async move || Order::query().filter(Order::number.eq(number)).first().await)
        .await
        .expect("query")
        .expect("the seeded order")
}

/// A seeded product, by SKU.
pub async fn product(app: &Application, sku: &'static str) -> Product {
    app.scope(async move || Product::query().filter(Product::sku.eq(sku)).first().await)
        .await
        .expect("query")
        .unwrap_or_else(|| panic!("the seeded {sku}"))
}

/// A person signed in to the panel in a browser: their session, and the identity the SPA sends
/// with each write.
pub struct Person {
    pub user: User,
    identity: String,
}

impl Person {
    pub async fn sign_in(app: &Application, email: &'static str) -> Self {
        let user = user(app, email).await;
        let schema = app
            .get(format!("{SESSION}/schema"))
            .acting_as(&user)
            .header("accept", "application/json")
            .await;
        schema.assert_ok();
        let identity = schema.json()["identity"].as_str().expect("an identity").to_owned();
        Self { user, identity }
    }

    /// The session request `request`, as the SPA sends it.
    pub fn send(&self, request: TestRequest) -> TestRequest {
        request
            .acting_as(&self.user)
            .header("accept", "application/json")
            .header("sec-fetch-site", "same-origin")
            .header("x-backroom-identity", &self.identity)
    }

    pub async fn get(&self, app: &Application, path: &str) -> TestResponse {
        self.send(app.get(format!("{SESSION}{path}"))).await
    }

    pub async fn post(&self, app: &Application, path: &str, body: Value) -> TestResponse {
        self.send(app.post(format!("{SESSION}{path}"))).json(body).await
    }

    pub async fn patch(&self, app: &Application, path: &str, body: Value) -> TestResponse {
        self.send(app.patch(format!("{SESSION}{path}"))).json(body).await
    }
}

/// A person signed in through the login form, as a browser is: their cookies, so the session
/// holds state between requests (viewing as someone else).
pub struct Browser {
    pub user: User,
    signed_in: TestResponse,
}

impl Browser {
    pub async fn sign_in(app: &Application, email: &'static str) -> Self {
        let user = user(app, email).await;
        let form = app.get("/login").await;
        form.assert_ok();
        let text = form.text();
        let start = text.find(r#"name="_token" value=""#).expect("the form's token") + r#"name="_token" value=""#.len();
        let token = text[start..start + text[start..].find('"').expect("its end")].to_owned();
        let signed_in = app
            .post("/login")
            .with_cookies_from(&form)
            .form(json!({ "_token": token, "email": email, "password": "password" }))
            .await;
        signed_in.assert_redirect_to("/admin");
        Self { user, signed_in }
    }

    /// The identity the session API reports now (it changes while viewing as someone else).
    pub async fn identity(&self, app: &Application) -> String {
        let schema = app
            .get(format!("{SESSION}/schema"))
            .with_cookies_from(&self.signed_in)
            .header("accept", "application/json")
            .await;
        schema.assert_ok();
        schema.json()["identity"].as_str().expect("an identity").to_owned()
    }

    /// `request` with this browser's cookies.
    pub fn send(&self, request: TestRequest) -> TestRequest {
        request.with_cookies_from(&self.signed_in)
    }

    /// `request` as the SPA sends a session API call, under `identity`.
    pub fn api(&self, request: TestRequest, identity: &str) -> TestRequest {
        request
            .with_cookies_from(&self.signed_in)
            .header("accept", "application/json")
            .header("sec-fetch-site", "same-origin")
            .header("x-backroom-identity", identity)
    }
}

/// A token's secret.
pub async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// The ops assistant's token: an agent with the dispatcher's role.
pub async fn assistant(app: &Application) -> String {
    mint(app, Token::agent("ops-assistant").role("dispatcher")).await
}

/// A token for the person `email`, with `role` (the panel resolves no roles for a token, so it
/// carries the person's).
pub async fn person_token(app: &Application, email: &'static str, role: &str) -> String {
    let person = user(app, email).await;
    mint(app, Token::human(person.id).role(role)).await
}

/// The reply of MCP tool `name` with `arguments`, as the agent `raw` calls it.
pub async fn mcp(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}

/// The MCP tools the agent `raw` is offered.
pub async fn mcp_tools(app: &Application, raw: &str) -> Vec<Value> {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The record path of `order`.
pub fn record(order: &Order) -> String {
    format!("/resources/orders/records/{}", order.id)
}
