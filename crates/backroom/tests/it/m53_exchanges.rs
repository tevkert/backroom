//! The server half of the protocol's exchanges: each file under `backroom-contract/exchanges/` is
//! played against the real application, on each mount it names, and every step's status, headers
//! and facts must hold. The facts go through the downstream fixture's checker, the same file its
//! replay uses, so there is one checker.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use backroom::ActorKind;
use backroom::prelude::*;
use laravel::axum::body::Body;
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use crate::common;
use crate::common::{Article, UpdateArticle};

#[path = "../../../../fixtures/downstream-app/tests/support/facts.rs"]
mod facts;

use facts::{Known, Observed};
#[path = "../../../backroom-contract/tests/support/openapi.rs"]
mod openapi;

const BEARER: &str = "/api/admin/v2";
const PREVIOUS_BEARER: &str = "/api/admin/v1";
const SESSION: &str = "/admin/api/v2";
const PREVIOUS_SESSION: &str = "/admin/api/v1";
const MCP: &str = "/api/admin/mcp";
const OAUTH: &str = "/admin/oauth";

fn contract_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../backroom-contract")
}

fn exchange(name: &str) -> Value {
    let path = contract_dir().join("exchanges").join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

// --- the apps ---------------------------------------------------------------------------------------

/// The articles' `related_id` column as a plain integer: a `bigint` that can hold more than a
/// double keeps exactly.
struct LargeIntegers {
    store: ModelStore<Article>,
}

fn large_integer_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("title", FieldType::String).required(),
        FieldDef::new("related_id", FieldType::Integer).nullable(),
    ]
}

impl Resource for LargeIntegers {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        "large-integers"
    }
    fn label(&self) -> &'static str {
        "Large integer"
    }
    fn plural_label(&self) -> &'static str {
        "Large integers"
    }
    fn fields(&self) -> Vec<FieldDef> {
        large_integer_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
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
    common::configure_with(common::panel().resource(LargeIntegers {
        store: ModelStore::read_only(large_integer_fields()).with_update::<UpdateArticle>(),
    }))
    .create()
}

fn oauth_app() -> Application {
    common::configure_with(common::panel().oauth(|oauth| oauth)).create()
}

// --- a reply ----------------------------------------------------------------------------------------

struct Reply {
    status: u16,
    headers: BTreeMap<String, String>,
    cookies: Vec<(String, String)>,
    text: String,
    json: Value,
}

/// Sends one request through the whole application, as a server would: no header is added but
/// `host` and, for a body, its length.
async fn send(app: &Application, method: &str, uri: &str, headers: &[(String, String)], body: Vec<u8>) -> Reply {
    let mut request = laravel::axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost");
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    if !body.is_empty() {
        request = request.header("content-length", body.len().to_string());
    }
    let mut request = request.body(Body::from(body)).expect("a request");
    request
        .extensions_mut()
        .insert(laravel::axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))));
    let response = app.clone().into_router().oneshot(request).await.expect("a response");
    let status = response.status().as_u16();
    let mut headers = BTreeMap::new();
    let mut cookies = Vec::new();
    for (name, value) in response.headers() {
        let value = value.to_str().unwrap_or_default().to_owned();
        if name.as_str() == "set-cookie" {
            if let Some((cookie, rest)) = value.split_once('=') {
                let value = rest.split(';').next().unwrap_or_default();
                cookies.push((cookie.to_owned(), value.to_owned()));
            }
            continue;
        }
        headers
            .entry(name.as_str().to_owned())
            .and_modify(|held: &mut String| {
                held.push_str(", ");
                held.push_str(&value);
            })
            .or_insert(value);
    }
    let bytes = laravel::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        cookies,
        text,
        json,
    }
}

// --- the host ---------------------------------------------------------------------------------------

/// What the host keeps between steps: the captured and filled values, a bearer token, the token of
/// the agent that calls MCP (which takes no person's), and a browser's cookies.
struct Host {
    known: Known,
    token: String,
    agent: String,
    cookies: BTreeMap<String, String>,
}

impl Host {
    fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.known.insert(name.to_owned(), value.into());
    }

    fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The headers a mount's client sends unasked.
    fn defaults(&self, mount: &str, credentials: bool) -> Vec<(String, String)> {
        let mut headers = vec![("accept".to_owned(), "application/json".to_owned())];
        match mount {
            "bearer" if credentials => headers.push(("authorization".to_owned(), format!("Bearer {}", self.token))),
            "mcp" => {
                headers[0].1 = "application/json, text/event-stream".to_owned();
                if credentials {
                    headers.push(("authorization".to_owned(), format!("Bearer {}", self.agent)));
                }
            }
            "session" => {
                headers.push(("sec-fetch-site".to_owned(), "same-origin".to_owned()));
                if credentials {
                    headers.push(("cookie".to_owned(), self.cookie_header()));
                    if let Some(csrf) = self.cookies.get("XSRF-TOKEN") {
                        headers.push(("x-csrf-token".to_owned(), decode(csrf)));
                    }
                }
            }
            _ => {}
        }
        headers
    }
}

/// A fresh address: one test may play several exchanges against one database.
fn email(name: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{name}-{n}@example.com")
}

fn short(text: &str) -> String {
    text.chars().take(400).collect()
}

fn decode(cookie: &str) -> String {
    form_urlencoded::parse(format!("v={cookie}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// Signs a person in through the test login and reads `/schema` once, so the browser holds its
/// session and CSRF cookies.
async fn browser(app: &Application, name: &str) -> BTreeMap<String, String> {
    let user = common::user(app, &email(name), "admin").await;
    let login = send(
        app,
        "POST",
        &format!("/test-login/{}", user.id),
        &[("sec-fetch-site".to_owned(), "same-origin".to_owned())],
        Vec::new(),
    )
    .await;
    assert_eq!(login.status, 200, "{}", short(&login.text));
    let mut cookies: BTreeMap<String, String> = login.cookies.into_iter().collect();
    let cookie = cookies
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    let schema = send(
        app,
        "GET",
        &format!("{SESSION}/schema"),
        &[
            ("cookie".to_owned(), cookie),
            ("accept".to_owned(), "application/json".to_owned()),
        ],
        Vec::new(),
    )
    .await;
    assert_eq!(schema.status, 200, "{}", short(&schema.text));
    cookies.extend(schema.cookies);
    assert!(cookies.contains_key("XSRF-TOKEN"), "an XSRF-TOKEN cookie");
    cookies
}

/// The state each `setup` name stands for, and the values the exchange's placeholders take here.
async fn set_up(app: &Application, host: &mut Host, setup: &[Value]) {
    for name in setup.iter().filter_map(Value::as_str) {
        match name {
            "a record" | "a record with an integer field" => {
                let article = common::article(app, "Exchange draft", "draft").await;
                host.set("id", article.id);
                host.set("integer_resource", "large-integers");
                host.set("integer_field", "related_id");
            }
            "an identity this session no longer has" => {
                // Another session's identity: what a screen holds after the session's own
                // identity moved on.
                let other = browser(app, "elsewhere").await;
                let mut elsewhere = Host {
                    known: Known::new(),
                    token: String::new(),
                    agent: String::new(),
                    cookies: other,
                };
                elsewhere.cookies.remove("XSRF-TOKEN");
                let schema = send(
                    app,
                    "GET",
                    &format!("{SESSION}/schema"),
                    &elsewhere.defaults("session", true),
                    Vec::new(),
                )
                .await;
                let identity = schema.json["identity"].as_str().expect("an identity").to_owned();
                host.set("stale_identity", identity);
            }
            "OAuth enabled" => {
                let metadata = send(
                    app,
                    "GET",
                    "/.well-known/oauth-authorization-server/admin",
                    &[],
                    Vec::new(),
                )
                .await;
                assert_eq!(metadata.status, 200, "an app with OAuth: {}", short(&metadata.text));
            }
            "an action that runs directly" => host.set("direct_action", "touch"),
            "an action that needs approval" => host.set("approval_action", "publish"),
            "an agent, and a tool it isn't listed" => {
                host.token = common::token(app, "agent:exchanges", ActorKind::Agent, &["moderator"]).await;
                host.agent.clone_from(&host.token);
                host.set("list_tool", "articles_list");
                host.set("unlisted_tool", "locked_list");
            }
            other => panic!("no setup for `{other}`"),
        }
    }
}

/// The bodies too large to commit, made on demand.
fn generated(name: &str) -> Option<String> {
    let zeros = |n: usize| vec!["0"; n].join(",");
    let limit = usize::try_from(backroom::MAX_JSON_VALUES).expect("the limit fits");
    Some(match name {
        // The object, the array and its zeros: one value more than the limit.
        "over_budget_json" => format!(r#"{{"junk":[{}]}}"#, zeros(limit - 1)),
        "over_budget_mcp" => format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"articles_list","arguments":{{"junk":[{}]}}}}}}"#,
            zeros(limit - 7)
        ),
        "over_registration_bytes" => format!(
            r#"{{"redirect_uris":["http://127.0.0.1/cb"],"client_name":"{}"}}"#,
            "x".repeat(9 * 1024)
        ),
        "over_byte_limit" => format!(r#"{{"title":"{}"}}"#, "x".repeat(3 << 20)),
        _ => return None,
    })
}

/// Fills the templates in a request body's keys and values: a value that is one template takes the
/// captured value with its type.
fn fill_body(value: &Value, known: &Known) -> Result<Value, String> {
    Ok(match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, item) in map {
                out.insert(facts::fill_text(key, known)?, fill_body(item, known)?);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| fill_body(item, known))
                .collect::<Result<_, _>>()?,
        ),
        other => facts::fill_value(other, known)?,
    })
}

/// Plays exchange `name` on `mount`; panics with every step that disagreed.
async fn play(app: &Application, name: &str, mount: &str) {
    let failures = failures(app, &exchange(name), mount).await;
    assert!(
        failures.is_empty(),
        "exchange {name} on {mount}:\n{}",
        failures.join("\n")
    );
}

/// Plays `exchange` on `mount` up to the first step that disagreed; returns what disagreed there.
async fn failures(app: &Application, exchange: &Value, mount: &str) -> Vec<String> {
    let name = exchange["name"].as_str().unwrap_or("?");
    let mounts: Vec<&str> = exchange["mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    assert!(mounts.contains(&mount), "{name} isn't played on {mount}");
    let raw = exchange.to_string();

    let person = common::user(app, &email("bearer"), "admin").await;
    let token = common::token(app, &format!("user:{}", person.id), ActorKind::Human, &["admin"]).await;
    let mut host = Host {
        known: Known::new(),
        agent: common::agent_of(app, &token).await,
        token,
        cookies: BTreeMap::new(),
    };
    for (key, value) in [
        ("resource", "articles"),
        ("field", "title"),
        ("value", "Exchanged"),
        ("other_value", "Exchanged again"),
        ("nullable_field", "internal_notes"),
        ("note", "A note"),
        ("key", "exchange-key-1"),
        ("missing_resource", "no-such-resource"),
        ("missing_tool", "no_such_tool"),
        ("unknown_argument", "no_such_argument"),
        ("stale_csrf", "a-token-from-another-session"),
        ("mcp", MCP),
        ("oauth", OAUTH),
    ] {
        host.set(key, value);
    }
    let (api, previous) = if mount == "session" {
        (SESSION, PREVIOUS_SESSION)
    } else {
        (BEARER, PREVIOUS_BEARER)
    };
    host.set("api", api);
    host.set("previous_api", previous);
    if mount == "session" {
        host.cookies = browser(app, "exchanges").await;
    }
    for generator in [
        "over_budget_json",
        "over_budget_mcp",
        "over_registration_bytes",
        "over_byte_limit",
    ] {
        if raw.contains(&format!("{{{generator}}}")) {
            host.set(generator, generated(generator).expect("a generator"));
        }
    }
    set_up(
        app,
        &mut host,
        exchange["setup"].as_array().map(Vec::as_slice).unwrap_or_default(),
    )
    .await;
    host.set(
        "token_without_prefix",
        host.token.strip_prefix("bkrm_").unwrap_or(&host.token).to_owned(),
    );

    for step in exchange["steps"].as_array().into_iter().flatten() {
        let label = step["label"].as_str().unwrap_or("?");
        // A step the downstream scenario plays: its request and facts must be the event's
        // (`every_exchange_is_played`).
        if step.get("scenario").is_some() {
            continue;
        }
        let failures = play_step(app, &mut host, name, step, mount).await;
        if !failures.is_empty() {
            return failures
                .into_iter()
                .map(|failure| format!("step {label}: {failure}"))
                .collect();
        }
    }
    Vec::new()
}

async fn play_step(app: &Application, host: &mut Host, exchange: &str, step: &Value, mount: &str) -> Vec<String> {
    let known = host.known.clone();
    let fill = |text: &str| facts::fill_text(text, &known).unwrap_or_else(|name| panic!("no value for `{name}`"));
    let mount = step["mount"].as_str().unwrap_or(mount);
    let credentials = step["credentials"].as_bool().unwrap_or(true);
    let request = &step["request"];
    let method = request["method"].as_str().expect("a method");
    let path = fill(request["path"].as_str().expect("a path"));

    let mut headers = host.defaults(mount, credentials);
    let mut body = Vec::new();
    if let Some(template) = request.get("json") {
        let filled = fill_body(template, &known).unwrap_or_else(|name| panic!("no value for `{name}`"));
        body = serde_json::to_vec(&filled).expect("a body");
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    } else if let Some(template) = request["body"].as_str() {
        body = fill(template).into_bytes();
    }
    if let Some(kind) = request["content_type"].as_str() {
        headers.retain(|(name, _)| name != "content-type");
        headers.push(("content-type".to_owned(), kind.to_owned()));
    }
    for (name, value) in request["headers"].as_object().into_iter().flatten() {
        let name = name.to_ascii_lowercase();
        headers.retain(|(held, _)| *held != name);
        headers.push((name, fill(value.as_str().expect("a header value"))));
    }

    let contract = if mount == "bearer" && path.starts_with(&format!("{BEARER}/")) {
        static DOCUMENT: std::sync::LazyLock<openapi::Document> = std::sync::LazyLock::new(|| {
            let doc = openapi::Document::new(
                backroom::__wire::openapi::generic(&common::contract::bundle()["$defs"]).unwrap(),
            );
            doc.structure();
            doc
        });
        let doc = &*DOCUMENT;
        let label = step["label"].as_str().unwrap();
        let header = |key: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str())
        };
        let auth = header("authorization");
        match (exchange, label) {
            ("bearer-token", "none") => assert!(auth.is_none()),
            ("bearer-token", "unprefixed") => assert!(!auth.unwrap().starts_with("Bearer bkrm_")),
            _ => assert!(auth.is_some_and(|s| s.starts_with("Bearer bkrm_"))),
        }
        let operation = if (exchange, label) == ("error-bodies", "framework") {
            assert_eq!(method, "DELETE");
            assert_eq!(path, format!("{BEARER}/schema"));
            assert!(doc.doc["paths"]["/schema"].get("delete").is_none());
            None
        } else {
            let data;
            let input = if body.is_empty() {
                None
            } else {
                data = serde_json::from_slice(&body).expect("JSON request");
                Some((header("content-type").unwrap().split(';').next().unwrap(), &data))
            };
            if matches!((exchange, label), ("too-large", "values" | "bytes")) {
                assert_eq!(step["reply"]["status"], 413);
            }
            let weak = (exchange, label) == ("if-match", "weak");
            if weak {
                assert_eq!(step["reply"]["status"], 422);
            }
            Some(doc.request(method, &path, &headers, input, weak))
        };
        Some((doc, operation))
    } else {
        None
    };
    let reply = send(app, method, &path, &headers, body).await;
    if let Some((doc, operation)) = contract {
        let media = reply.headers.get("content-type").map_or("", String::as_str);
        if let Some(operation) = operation {
            doc.reply(operation, reply.status, media, reply.text.as_bytes());
        } else {
            assert_eq!(reply.status, 405);
            assert!(media.starts_with("application/json"));
            doc.validate(
                &doc.doc["components"]["schemas"]["LaravelError"],
                &serde_json::from_str(&reply.text).unwrap(),
            );
        }
    }
    for (name, value) in &reply.cookies {
        host.cookies.insert(name.clone(), value.clone());
    }

    let mut failures = Vec::new();
    let declared = step["reply"]["status"].as_u64().expect("a declared status") as u16;
    if reply.status != declared {
        failures.push(format!(
            "status: declared {declared}, found {}: {}",
            reply.status,
            short(&reply.text)
        ));
        return failures;
    }
    for (name, pointer) in step["capture"].as_object().into_iter().flatten() {
        let pointer = pointer.as_str().expect("a capture");
        let value = match pointer.strip_prefix("header:") {
            Some(header) => reply.headers.get(header).cloned().map(Value::String),
            None => facts::capture(&reply.json, pointer),
        };
        match value {
            Some(value) => host.set(name, value),
            None => failures.push(format!("capture {name}: nothing at {pointer}")),
        }
    }
    let known = host.known.clone();
    for (name, want) in step["reply"]["headers"].as_object().into_iter().flatten() {
        let want =
            facts::fill_text(want.as_str().expect("a header"), &known).unwrap_or_else(|name| format!("{{{name}}}"));
        let found = reply.headers.get(&name.to_ascii_lowercase());
        if found != Some(&want) {
            failures.push(format!("header {name}: declared {want}, found {found:?}"));
        }
    }
    let observed = Observed {
        json: &reply.json,
        headers: &reply.headers,
        text: &reply.text,
    };
    for fact in step["facts"].as_array().into_iter().flatten() {
        if let Err(rule) = facts::lint(fact, &path) {
            failures.push(format!("{}: the lint refuses it: {rule}", facts::describe(fact)));
            continue;
        }
        if let Err(failure) = facts::check(fact, &observed, &known) {
            failures.push(failure.to_string());
        }
    }
    failures
}

// --- the exchanges ----------------------------------------------------------------------------------

macro_rules! exchanges {
    ($($test:ident: $name:literal on $mount:literal with $app:path;)*) => {
        $(
            #[laravel::test(app = $app)]
            async fn $test(app: Application) {
                play(&app, $name, $mount).await;
            }
        )*

        /// Every exchange and mount a test here plays.
        const PLAYED: &[(&str, &str)] = &[$(($name, $mount)),*];
    };
}

exchanges! {
    if_match_on_the_bearer_api: "if-match" on "bearer" with app;
    if_match_on_the_session_api: "if-match" on "session" with app;
    revalidate_on_the_bearer_api: "revalidate" on "bearer" with app;
    revalidate_on_the_session_api: "revalidate" on "session" with app;
    identity_changed: "identity-changed" on "session" with app;
    signed_out: "signed-out" on "session" with app;
    csrf_mismatch: "csrf-mismatch" on "session" with app;
    api_version_on_the_bearer_api: "api-version" on "bearer" with app;
    api_version_on_the_session_api: "api-version" on "session" with app;
    error_bodies: "error-bodies" on "bearer" with app;
    too_large: "too-large" on "bearer" with oauth_app;
    bearer_token: "bearer-token" on "bearer" with app;
    a_large_integer_round_trips: "large-integers" on "bearer" with app;
    nulls: "nulls" on "bearer" with app;
    action_outcomes: "action-outcomes" on "bearer" with app;
    mcp_errors: "mcp-errors" on "mcp" with app;
}

/// Each exchange file is played here on every mount it names, and each step the scenario plays
/// is the request a scenario event sends, with facts the event checks.
#[test]
fn every_exchange_is_played() {
    let dir = contract_dir().join("exchanges");
    let mut files = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).expect("the exchanges") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("a name")
            .to_owned();
        assert_eq!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("json"),
            "{}",
            path.display()
        );
        files.insert(name);
    }
    let played: BTreeSet<String> = PLAYED.iter().map(|(name, _)| (*name).to_owned()).collect();
    assert_eq!(
        files, played,
        "an exchange file without a test here, or a test without its file"
    );

    let source = |path: &str| std::fs::read_to_string(contract_dir().join(path)).expect("a client suite");
    let spa_reads = named_after(&source("../../ui/test/spa/protocol.mjs"), &["exchange("]);
    let cli_reads = named_after(
        &source("../backroom-cli/tests/cli.rs"),
        &["exchange_step(", "scripted(", "scripted_with("],
    );
    let scenario_path = contract_dir().join("../../fixtures/downstream-app/tests/golden/scenario.json");
    let scenario: Value = serde_json::from_str(&std::fs::read_to_string(&scenario_path).expect("the scenario golden"))
        .expect("the scenario");
    let events: BTreeMap<&str, &Value> = scenario["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| Some((event["label"].as_str()?, event)))
        .collect();
    for name in &files {
        let exchange = exchange(name);
        for mount in exchange["mounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            assert!(
                PLAYED.contains(&(name.as_str(), mount)),
                "{name} isn't played on {mount}"
            );
        }
        assert!(exchange["clients"].is_object(), "{name} says what each client does");
        // Each client half is held to by its suite, or listed as unchecked: never both, never
        // neither, so a published claim isn't silently unverified.
        let unchecked: BTreeSet<&str> = exchange["unchecked"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for (client, read) in [("spa", &spa_reads), ("cli", &cli_reads)] {
            let claimed = exchange["clients"].get(client).is_some();
            let checked = read.contains(name.as_str());
            assert!(
                !checked || claimed,
                "{name}: the {client} suite reads it, but it says nothing about the {client}"
            );
            if claimed {
                assert!(
                    checked != unchecked.contains(client),
                    "{name}: its {client} half is {} but {} in `unchecked`",
                    if checked {
                        "checked by the suite"
                    } else {
                        "read by no test"
                    },
                    if checked { "listed" } else { "not listed" },
                );
            }
        }
        for client in &unchecked {
            assert!(
                exchange["clients"].get(*client).is_some(),
                "{name}: `unchecked` names {client}"
            );
        }
        // A capture the exchange names, as the scenario names it: the scenario event that plays
        // the capturing step captures the same pointer under its own name.
        let mut renames = BTreeMap::new();
        for step in exchange["steps"].as_array().into_iter().flatten() {
            let Some(scenario) = step.get("scenario") else {
                continue;
            };
            let step_label = step["label"].as_str().unwrap_or("?");
            let label = scenario
                .as_str()
                .unwrap_or_else(|| panic!("{name}, step {step_label}: `scenario` names an event"));
            let event = events
                .get(label)
                .unwrap_or_else(|| panic!("{name}: the scenario has no event `{label}`"));
            let mut differs = played_alike(step, event);
            for (mine, pointer) in step["capture"].as_object().into_iter().flatten() {
                let theirs = event["captures"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .find(|(_, at)| *at == pointer)
                    .map(|(theirs, _)| theirs.clone());
                match theirs {
                    Some(theirs) => {
                        renames.insert(mine.clone(), theirs);
                    }
                    None => differs.push(format!("the scenario doesn't capture `{mine}` ({pointer})")),
                }
            }
            differs.extend(facts_carried(step, event, &renames));
            assert!(
                differs.is_empty(),
                "{name}, step {step_label} isn't what the scenario's `{label}` plays: {}",
                differs.join("; ")
            );
        }
    }
}

/// The exchanges a client suite reads: the quoted name after each of `calls` in `source`.
fn named_after(source: &str, calls: &[&str]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for call in calls {
        for (at, _) in source.match_indices(call) {
            let rest = source[at + call.len()..].trim_start();
            let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            if let Some(end) = rest[1..].find(quote) {
                names.insert(rest[1..=end].to_owned());
            }
        }
    }
    names
}

/// How the step an exchange leaves to the scenario differs from the event that plays it: the
/// method, the declared status, the path (a placeholder segment on either side matches any) and
/// the body's keys must agree, so the step names the request the scenario really sends.
fn played_alike(step: &Value, event: &Value) -> Vec<String> {
    let mut differs = Vec::new();
    let request = &step["request"];
    if request["method"] != event["method"] {
        differs.push(format!("method {} vs {}", request["method"], event["method"]));
    }
    if step["reply"]["status"] != event["expect"]["status"] {
        differs.push(format!(
            "status {} vs {}",
            step["reply"]["status"], event["expect"]["status"]
        ));
    }
    let placeholder = |segment: &str| segment.starts_with('{') && segment.ends_with('}');
    let path = |value: &Value| -> Vec<String> {
        let text = value.as_str().unwrap_or_default();
        text.split('?')
            .next()
            .unwrap_or_default()
            .split('/')
            .map(str::to_owned)
            .collect()
    };
    let (mine, theirs) = (path(&request["path"]), path(&event["path"]));
    if mine.len() != theirs.len()
        || mine
            .iter()
            .zip(&theirs)
            .any(|(a, b)| a != b && !placeholder(a) && !placeholder(b))
    {
        differs.push(format!("path {} vs {}", request["path"], event["path"]));
    }
    let keys = |body: &Value| -> BTreeSet<String> {
        body.as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| key.clone())
            .collect()
    };
    let (sent, played) = (keys(&request["json"]), keys(&event["body"]["json"]));
    if sent != played {
        differs.push(format!("body keys {sent:?} vs {played:?}"));
    }
    differs
}

/// The facts of a step the scenario plays that its event doesn't check. The exchange publishes
/// them, but only the scenario runs them against a server, so each must be one of the event's
/// own facts (the step's captures renamed to the scenario's).
fn facts_carried(step: &Value, event: &Value, renames: &BTreeMap<String, String>) -> Vec<String> {
    fn renamed(value: &Value, renames: &BTreeMap<String, String>) -> Value {
        match value {
            Value::String(text) => {
                let mut text = text.clone();
                for (mine, theirs) in renames {
                    text = text.replace(&format!("{{{mine}}}"), &format!("{{{theirs}}}"));
                }
                Value::String(text)
            }
            Value::Array(items) => Value::Array(items.iter().map(|item| renamed(item, renames)).collect()),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), renamed(item, renames)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    let checked = event["facts"].as_array().map(Vec::as_slice).unwrap_or_default();
    step["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|fact| renamed(fact, renames))
        .filter(|fact| !checked.contains(fact))
        .map(|fact| format!("the scenario doesn't check {fact}"))
        .collect()
}

/// The shared fact vectors, through the same checker file.
#[test]
fn fact_cases() {
    let path = contract_dir().join("facts.json");
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("facts.json")).expect("the cases");
    let wrong = facts::run_cases(&cases);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(cases["checks"].as_array().is_some_and(|checks| checks.len() > 30));
}

/// The large integer round trip, apart from the exchange: exact digits both ways on every database.
#[laravel::test(app = app)]
async fn the_large_integer_is_stored_exactly(app: Application) {
    let article = common::article(&app, "Wide", "draft").await;
    let token = common::token(&app, "agent:wide", ActorKind::Agent, &["admin"]).await;
    let wide: i64 = (1 << 53) + 1;
    app.patch(format!("{BEARER}/resources/large-integers/records/{}", article.id))
        .token(&token)
        .json(json!({ "related_id": wide }))
        .await
        .assert_ok();
    let stored = app
        .scope(async move || common::Article::find(article.id).await)
        .await
        .expect("the article is read")
        .expect("the article exists");
    assert_eq!(stored.related_id, Some(wide));
}

/// The runner notices a reply that differs from the exchange: a status, a header and a fact each
/// declared wrong fail their step.
#[laravel::test(app = app)]
async fn the_runner_notices_a_wrong_reply(app: Application) {
    let wrong = |edit: &dyn Fn(&mut Value)| {
        let mut exchange = exchange("if-match");
        edit(&mut exchange["steps"][0]);
        exchange
    };
    for (what, exchange) in [
        ("status", wrong(&|step| step["reply"]["status"] = json!(201))),
        (
            "header",
            wrong(&|step| step["reply"]["headers"]["etag"] = json!("\"not-{v1}\"")),
        ),
        (
            "fact",
            wrong(&|step| step["facts"] = json!([{ "at": "/version", "not": "{v1}" }])),
        ),
    ] {
        let failures = failures(&app, &exchange, "bearer").await;
        assert!(
            failures.len() == 1 && failures[0].starts_with("step read: "),
            "{what}: {failures:?}"
        );
    }
    assert!(failures(&app, &exchange("if-match"), "bearer").await.is_empty());
}

/// The large integer's facts hold only for a JSON integer: a server that sent the digits as a
/// string would pass `is` (the field is a key, which compares as text) but not `type`.
#[test]
fn a_large_integer_sent_as_text_fails_the_exchange() {
    let exchange = exchange("large-integers");
    let known: facts::Known = [("integer_field".to_owned(), json!("related_id"))]
        .into_iter()
        .collect();
    let headers = BTreeMap::new();
    for label in ["write", "read"] {
        let step = exchange["steps"]
            .as_array()
            .and_then(|steps| steps.iter().find(|step| step["label"] == label))
            .expect("the step");
        let failed = |json: &Value| {
            let observed = facts::Observed {
                json,
                headers: &headers,
                text: "",
            };
            step["facts"]
                .as_array()
                .expect("facts")
                .iter()
                .filter(|fact| facts::check(fact, &observed, &known).is_err())
                .count()
        };
        let digits: Value = serde_json::from_str("{\"data\":{\"related_id\":9007199254740993}}").expect("json");
        assert_eq!(failed(&digits), 0, "{label}");
        assert!(
            failed(&json!({ "data": { "related_id": "9007199254740993" } })) > 0,
            "{label}"
        );
    }
}

#[laravel::test(app=app)]
async fn openapi_preserves_integers_above_the_javascript_precision_limit(app: Application) {
    let article = common::article(&app, "Wide", "draft").await;
    let token = common::token(&app, "agent:wide", ActorKind::Agent, &["admin"]).await;
    let run = app
        .command("backroom:openapi --surface api --kind human --role admin")
        .await;
    run.assert_successful();
    let doc = openapi::Document::new(serde_json::from_str(run.output()).unwrap());
    let uri = format!("{BEARER}/resources/large-integers/records/{}", article.id);
    let wide: i64 = (1 << 53) + 1;
    let input = json!({"related_id":wide});
    let op = doc.request("PATCH", &uri, &[], Some(("application/json", &input)), false);
    let reply = app.patch(&uri).token(&token).json(input).await;
    reply.assert_ok();
    assert_eq!(reply.json()["data"]["related_id"].as_i64(), Some(wide));
    doc.reply(op, 200, reply.header("content-type").unwrap(), reply.text().as_bytes());
}
