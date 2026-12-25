//! The fixture's test application, its people and tokens, and a client that records the requests
//! it sends (`generate`) or plays a recording back (`replay`).

#![allow(dead_code)]

pub mod facts;
pub mod script;
pub mod tamper;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use backroom::{AccessMode, Token};
use fixture::models::User;
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// The bearer API.
pub const API: &str = "/api/admin/v2";
/// The MCP endpoint.
pub const MCP: &str = "/api/admin/mcp";

/// One key for every app the state passes through: tokens and sessions outlive a deploy.
pub const APP_KEY: &str = "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// Where the generated state starts: a whole second, as SQLite and MySQL store them.
pub fn t0() -> Timestamp {
    "2030-01-15T09:00:00Z".parse().expect("a valid time")
}

/// The fixture application on `database_url`, with `base` as its base path (its storage under
/// `base/storage`).
pub fn app_on(database_url: &str, base: &Path) -> ApplicationBuilder {
    with_test_env(fixture::configure(), database_url, base)
}

/// The headless application (the operations panel alone) on `database_url`, like [`app_on`].
pub fn headless_on(database_url: &str, base: &Path) -> ApplicationBuilder {
    with_test_env(fixture::configure_headless(), database_url, base)
}

fn with_test_env(builder: ApplicationBuilder, database_url: &str, base: &Path) -> ApplicationBuilder {
    std::fs::create_dir_all(base).expect("the base path");
    builder.for_testing(base).with_envs([
        ("APP_ENV", "testing"),
        ("APP_KEY", APP_KEY),
        ("APP_URL", "http://localhost"),
        ("DATABASE_URL", database_url),
        ("SESSION_DRIVER", "memory"),
        ("CACHE_STORE", "memory"),
        ("QUEUE_CONNECTION", "sync"),
        ("BCRYPT_ROUNDS", "4"),
    ])
}

/// A fresh directory of this name under the temp directory, unique to this call: tests that run
/// as threads of one process never share one.
pub fn scratch_dir(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("downstream-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// The admin (user 1, who approves), the ops person (user 2, who owns a delegated agent) and a
/// second admin (user 3, who approves what the first asked for: nobody approves their own request).
pub struct People {
    pub admin: User,
    pub ops: User,
    pub approver: User,
}

pub async fn people(app: &Application) -> People {
    app.scope(async || {
        let admin = create!(User {
            id: 1,
            name: "Ada Admin",
            email: "admin@example.com",
            password: "password",
            role: "admin",
        })
        .await?;
        let ops = create!(User {
            id: 2,
            name: "Otto Ops",
            email: "ops@example.com",
            password: "password",
            role: "ops",
        })
        .await?;
        let approver = create!(User {
            id: 3,
            name: "Alex Approver",
            email: "approver@example.com",
            password: "password",
            role: "admin",
        })
        .await?;
        Ok::<_, laravel::Error>(People { admin, ops, approver })
    })
    .await
    .expect("people")
}

/// Mints `token` from trusted code; returns its secret.
pub async fn mint(app: &Application, token: Token) -> String {
    app.scope(async move || {
        let minted = backroom::panel().await?.mint(token).await?;
        Ok::<_, backroom::BackroomError>(minted.secret.expose().to_owned())
    })
    .await
    .expect("token minted")
}

/// The tokens the scripts use, by alias: `admin` (the admin as a person), `agent` (an ops agent),
/// `delegate` (a `standard` agent acting for the ops person) and `approver` (the second admin).
pub async fn tokens(app: &Application) -> BTreeMap<String, String> {
    let mut tokens = BTreeMap::new();
    tokens.insert("admin".to_owned(), mint(app, Token::human(1).role("admin")).await);
    // A state recorded before the second admin existed has no user 3, and its scripts never
    // asked for an approver.
    let approver = app
        .scope(async || User::find(3).await)
        .await
        .expect("the approver lookup");
    if approver.is_some() {
        tokens.insert("approver".to_owned(), mint(app, Token::human(3).role("admin")).await);
    }
    tokens.insert(
        "agent".to_owned(),
        mint(app, Token::agent("dispatcher").role("ops")).await,
    );
    tokens.insert(
        "delegate".to_owned(),
        mint(
            app,
            Token::delegated(2, "helper").role("ops").mode(AccessMode::Standard),
        )
        .await,
    );
    tokens
}

/// A multipart body: `(content type, bytes)`.
pub fn multipart(parts: &[Part]) -> (String, Vec<u8>) {
    const BOUNDARY: &str = "downstream-fixture-boundary";
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        match part {
            Part::Text(name, value) => {
                body.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes());
                body.extend_from_slice(value.as_bytes());
            }
            Part::File(name, file_name, content_type, bytes) => {
                body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\n\
                         Content-Type: {content_type}\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(bytes);
            }
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

/// A multipart part.
#[derive(Clone, Debug)]
pub enum Part {
    /// `(name, value)`.
    Text(String, String),
    /// `(name, file name, content type, bytes)`.
    File(String, String, String, Vec<u8>),
}

impl Part {
    pub fn text(name: &str, value: &str) -> Self {
        Self::Text(name.to_owned(), value.to_owned())
    }

    pub fn file(name: &str, file_name: &str, content_type: &str, bytes: &[u8]) -> Self {
        Self::File(
            name.to_owned(),
            file_name.to_owned(),
            content_type.to_owned(),
            bytes.to_vec(),
        )
    }
}

/// A request body.
#[derive(Clone, Debug)]
pub enum Body {
    None,
    Json(Value),
    Multipart(Vec<Part>),
}

/// What a reply was: its status, its error code, its JSON, its body and its headers (names
/// lower-cased).
#[derive(Clone, Debug)]
pub struct Reply {
    pub status: u16,
    pub code: Option<String>,
    pub json: Value,
    pub text: String,
    pub headers: BTreeMap<String, String>,
}

impl Reply {
    fn of(response: &TestResponse) -> Self {
        let text = response.text();
        let json = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        let code = json.pointer("/error/code").and_then(Value::as_str).map(str::to_owned);
        Self {
            status: response.status().as_u16(),
            code,
            json,
            text,
            headers: headers_of(response),
        }
    }

    /// The JSON at `pointer`, as a string (a number is written out).
    pub fn at(&self, pointer: &str) -> Option<String> {
        match self.json.pointer(pointer)? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }

    fn observed(&self) -> facts::Observed<'_> {
        facts::Observed {
            json: &self.json,
            headers: &self.headers,
            text: &self.text,
        }
    }
}

fn headers_of(response: &TestResponse) -> BTreeMap<String, String> {
    response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_ascii_lowercase(),
                value.to_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// What an MCP call answered, as replay compares it.
pub fn mcp_outcome(json: &Value) -> Value {
    let error = json.get("error").filter(|error| !error.is_null());
    let is_error = json
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    json!({
        "status": json.get("http_status").cloned().unwrap_or(Value::Null),
        "error": error.and_then(|error| error.get("code")).cloned().unwrap_or(Value::Null),
        "is_error": is_error,
        "code": if is_error {
            json.pointer("/result/structuredContent/error/code").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        },
    })
}

/// [`facts::fill_text`] over every string in a request's JSON: a request sends captured values as
/// text, as a recording has always sent them.
fn fill_json(value: &Value, known: &facts::Known) -> Result<Value, String> {
    Ok(match value {
        Value::String(text) => Value::String(facts::fill_text(text, known)?),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| fill_json(item, known))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                out.insert(key.clone(), fill_json(item, known)?);
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

/// What a scripted event expects, declared by the script rather than read off the reply.
#[derive(Clone, Debug)]
enum Declared {
    Http { status: u16, code: Option<String> },
    Mcp(Value),
}

impl Declared {
    /// The recording's `expect`.
    fn expect(&self) -> Value {
        match self {
            Self::Http { status, code } => json!({ "status": status, "code": code, "declared": true }),
            Self::Mcp(outcome) => {
                let mut outcome = outcome.clone();
                outcome["declared"] = json!(true);
                outcome
            }
        }
    }
}

/// The MCP outcome of a successful call.
fn mcp_ok() -> Value {
    json!({ "status": 200, "error": null, "is_error": false, "code": null })
}

/// A client that sends requests to an app and, when recording, writes each one down as an event
/// a later release can play back (`replay`). Paths, headers and bodies are templates: `{token:x}`
/// is a token by alias and `{name}` a value captured from an earlier reply.
///
/// Running a script ([`Client::script`]), every event has a label and a declared outcome, and its
/// facts are checked as it runs; what failed is collected in [`Client::failures`].
pub struct Client<'a> {
    app: &'a Application,
    known: facts::Known,
    events: Vec<Value>,
    files: Option<PathBuf>,
    uploads: BTreeMap<String, Value>,
    script: bool,
    failures: Vec<String>,
    tamper: Option<tamper::Active>,
    /// The event in flight's label, for the tamper hooks.
    current: Option<String>,
    /// The last event's label: the script ran up to it.
    last: Option<String>,
}

impl<'a> Client<'a> {
    /// A client for `app` with `tokens` by alias; recording writes uploaded files into `files`.
    pub fn new(app: &'a Application, tokens: &BTreeMap<String, String>, files: Option<PathBuf>) -> Self {
        let known = tokens
            .iter()
            .map(|(alias, secret)| (format!("token:{alias}"), Value::String(secret.clone())))
            .collect();
        if let Some(files) = &files {
            std::fs::create_dir_all(files).expect("the recording's files");
        }
        Self {
            app,
            known,
            events: Vec::new(),
            files,
            uploads: BTreeMap::new(),
            script: false,
            failures: Vec::new(),
            tamper: None,
            current: None,
            last: None,
        }
    }

    /// Runs as the client script: every event must be labelled and declare its outcome.
    pub fn script(mut self) -> Self {
        self.script = true;
        self
    }

    /// Changes what one labelled event sends or receives, to show the facts catch it.
    pub fn tamper(mut self, tamper: tamper::Tamper) -> Self {
        self.tamper = Some(tamper::Active::new(tamper));
        self
    }

    /// The value captured as `name`, as text.
    pub fn captured(&self, name: &str) -> Option<String> {
        self.known.get(name).map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    }

    /// Every declared outcome and fact that didn't hold, as `<label>: <what>`.
    pub fn failures(&self) -> &[String] {
        &self.failures
    }

    /// The label of the last event sent.
    pub fn last_label(&self) -> Option<&str> {
        self.last.as_deref()
    }

    /// The files the script uploaded, by the label of the event that sent them.
    pub fn uploads(&self) -> &BTreeMap<String, Value> {
        &self.uploads
    }

    /// One request as `token` (an alias), recorded with its outcome. Chain `.label(..)`,
    /// `.status(..)`, `.code(..)` and `.facts(..)` before awaiting it.
    pub fn http<'c>(
        &'c mut self,
        method: &str,
        path: &str,
        token: &str,
        headers: &[(&str, &str)],
        body: Body,
        captures: &[(&str, &str)],
    ) -> HttpCall<'c, 'a> {
        HttpCall {
            client: self,
            method: method.to_owned(),
            path: path.to_owned(),
            token: token.to_owned(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body,
            captures: captures
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            label: None,
            declared: None,
            facts: Vec::new(),
        }
    }

    /// One MCP JSON-RPC request as `token`. Chain `.label(..)`, `.ok()`, `.tool_error(..)` or
    /// `.rpc_error(..)`, and `.facts(..)` before awaiting it.
    pub fn mcp<'c>(&'c mut self, token: &str, request: Value, captures: &[(&str, &str)]) -> McpCall<'c, 'a> {
        McpCall {
            client: self,
            token: token.to_owned(),
            request,
            captures: captures
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            label: None,
            declared: None,
            facts: Vec::new(),
        }
    }

    /// Records a delivery of the queued run captured as `run` and delivers it.
    pub async fn deliver(&mut self, run: &str) {
        let event = json!({ "kind": "deliver", "run": format!("{{{run}}}") });
        self.play_delivery(&event).await.expect("a known run");
        self.events.push(event);
    }

    /// The recording.
    pub fn events(&self) -> &[Value] {
        &self.events
    }

    async fn play_delivery(&mut self, event: &Value) -> Result<(), String> {
        let run = facts::fill_text(event["run"].as_str().unwrap_or_default(), &self.known)?;
        self.app
            .scope(async move || backroom::runs::execute(&run).await)
            .await
            .map_err(|error| format!("delivery failed: {error}"))
    }

    fn capture(&mut self, event: &Value, json: &Value) {
        if let Some(captures) = event["captures"].as_object() {
            for (name, pointer) in captures {
                if let Some(value) = facts::capture(json, pointer.as_str().unwrap_or_default())
                    && (value.is_string() || value.is_number())
                {
                    self.known.insert(name.clone(), value);
                }
            }
        }
    }

    /// Checks a scripted event as it runs: its declared outcome, then its facts.
    fn check_scripted(
        &mut self,
        label: &str,
        declared: &Declared,
        reply: &Reply,
        mcp: Option<(&Value, &Value)>,
        facts: &[Value],
    ) {
        match declared {
            Declared::Http { status, code } => {
                if (reply.status, reply.code.as_ref()) != (*status, code.as_ref()) {
                    self.failures.push(format!(
                        "{label}: status: declared {status} {}, found {} {}",
                        code.as_deref().unwrap_or(""),
                        reply.status,
                        reply.code.as_deref().unwrap_or("")
                    ));
                    return;
                }
            }
            Declared::Mcp(outcome) => {
                let (request, json) = mcp.unwrap_or((&Value::Null, &Value::Null));
                let now = mcp_outcome(json);
                if !declared_mcp_holds(request, outcome, json) {
                    self.failures
                        .push(format!("{label}: outcome: declared {outcome}, found {now}"));
                    return;
                }
            }
        }
        for fact in facts {
            if let Err(failure) = facts::check(fact, &reply.observed(), &self.known) {
                self.failures.push(format!("{label}: {failure}"));
            }
        }
    }

    async fn send(&mut self, event: &Value, body: &Body) -> Result<Reply, String> {
        let method = event["method"].as_str().unwrap_or("GET");
        let mut path = facts::fill_text(event["path"].as_str().unwrap_or_default(), &self.known)?;
        let mut json_body = match body {
            Body::Json(value) => Some(fill_json(value, &self.known)?),
            _ => None,
        };
        if let (Some(tamper), Some(label)) = (self.tamper.as_mut(), self.current.as_deref()) {
            tamper.request(label, &mut path, &mut json_body);
        }
        let mut request = match method {
            "GET" => self.app.get(path),
            "POST" => self.app.post(path),
            "PATCH" => self.app.patch(path),
            "PUT" => self.app.put(path),
            "DELETE" => self.app.delete(path),
            other => return Err(format!("unknown method {other}")),
        };
        if let Some(headers) = event["headers"].as_object() {
            for (name, value) in headers {
                request = request.header(name, facts::fill_text(value.as_str().unwrap_or_default(), &self.known)?);
            }
        }
        request = match body {
            Body::None => request,
            Body::Json(_) => request.json(json_body.unwrap_or(Value::Null)),
            Body::Multipart(parts) => {
                let mut filled = Vec::new();
                for part in parts {
                    filled.push(match part {
                        Part::Text(name, value) => Part::Text(name.clone(), facts::fill_text(value, &self.known)?),
                        other => other.clone(),
                    });
                }
                let (content_type, bytes) = multipart(&filled);
                request.header("content-type", content_type).body(bytes)
            }
        };
        let mut reply = Reply::of(&request.await);
        if let (Some(tamper), Some(label)) = (self.tamper.as_mut(), self.current.as_deref())
            && tamper.reply(label, &mut reply.status, &mut reply.json)
        {
            reply.text = reply.json.to_string();
            reply.code = reply
                .json
                .pointer("/error/code")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        self.capture(event, &reply.json);
        Ok(reply)
    }

    async fn send_mcp(&mut self, event: &Value) -> Result<(Value, Reply), String> {
        let token = self
            .known
            .get(&format!("token:{}", event["token"].as_str().unwrap_or_default()))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or("an unknown token")?;
        let request = fill_json(&event["request"], &self.known)?;
        // Recordings never name a path; a test may, to reach a route that isn't there.
        let path = event["path"].as_str().unwrap_or(MCP);
        // The JSON body sets its own `accept`; MCP needs both types named after it.
        let response = self
            .app
            .post(path)
            .token(&token)
            .json(request)
            .header("accept", "application/json, text/event-stream")
            .await;
        let mut reply = Reply::of(&response);
        if let (Some(tamper), Some(label)) = (self.tamper.as_mut(), self.current.as_deref())
            && tamper.reply(label, &mut reply.status, &mut reply.json)
        {
            reply.text = reply.json.to_string();
        }
        let mut json = reply.json.clone();
        if !json.is_object() {
            json = json!({});
        }
        json["http_status"] = json!(reply.status);
        json["http_body_head"] = json!(head(&reply.text));
        self.capture(event, &json);
        Ok((json, reply))
    }

    /// Plays `events` (a recording, with its files in `files`); returns one line per event and
    /// how many broke. A recording with facts has each event's facts checked too, and an event
    /// whose facts fail is one break, its line naming each.
    pub async fn replay(&mut self, events: &[Value], files: &Path) -> (Vec<String>, usize) {
        let mut lines = Vec::new();
        let mut breaks = 0;
        if !events.iter().any(|event| event.get("facts").is_some()) {
            lines.push("info   recorded without facts: request compatibility only".to_owned());
        }
        for (n, event) in events.iter().enumerate() {
            let what = event["label"].as_str().map_or_else(|| describe(event), str::to_owned);
            self.current = event["label"].as_str().map(str::to_owned);
            let declared = event["expect"]["declared"] == true;
            let outcome = match event["kind"].as_str() {
                Some("http") => {
                    let body = match &event["body"] {
                        Value::Null => Ok(Body::None),
                        body if body.get("json").is_some() => Ok(Body::Json(body["json"].clone())),
                        body => {
                            let mut parts = Vec::new();
                            for part in body["multipart"].as_array().cloned().unwrap_or_default() {
                                let name = part["name"].as_str().unwrap_or_default();
                                parts.push(match part.get("file").and_then(Value::as_str) {
                                    Some(stored) => Part::file(
                                        name,
                                        part["file_name"].as_str().unwrap_or_default(),
                                        part["content_type"].as_str().unwrap_or_default(),
                                        &std::fs::read(files.join(stored)).unwrap_or_default(),
                                    ),
                                    None => Part::text(name, part["value"].as_str().unwrap_or_default()),
                                });
                            }
                            Ok::<_, String>(Body::Multipart(parts))
                        }
                    };
                    match body {
                        Ok(body) => self.send(event, &body).await.map(|reply| {
                            let expected = &event["expect"];
                            let was = (
                                expected["status"].as_u64().unwrap_or(0) as u16,
                                expected["code"].as_str(),
                            );
                            let now = (reply.status, reply.code.as_deref());
                            let verdict = if declared {
                                compare_declared_http(was, now, &reply.text)
                            } else {
                                compare_http(was, now, &reply.text)
                            };
                            (verdict, Some(reply))
                        }),
                        Err(error) => Err(error),
                    }
                }
                Some("mcp") => self
                    .send_mcp(event)
                    .await
                    .map(|(json, reply)| {
                        let verdict = if declared {
                            compare_declared_mcp(&event["request"], &event["expect"], &json)
                        } else {
                            compare_mcp(&event["request"], &event["expect"], &json)
                        };
                        (verdict, Some(reply))
                    }),
                Some("deliver") => self.play_delivery(event).await.map(|()| (Verdict::Same, None)),
                Some("travel") => Ok((Verdict::Same, None)),
                other => Err(format!("unknown event kind {other:?}")),
            };
            let outcome = outcome.map(|(verdict, reply)| match (verdict, reply) {
                (Verdict::Same, Some(reply)) => self.replay_facts(event, &reply),
                (verdict, _) => (verdict, Vec::new()),
            });
            match outcome {
                Ok((verdict, notes)) => {
                    for note in notes {
                        lines.push(format!("info   #{n} {what}: {note}"));
                    }
                    lines.push(match verdict {
                        Verdict::Same => format!("ok     #{n} {what}"),
                        Verdict::Info(why) => format!("info   #{n} {what}: {why}"),
                        Verdict::Break(why) => {
                            breaks += 1;
                            format!("BREAK  #{n} {what}: {why}")
                        }
                    });
                }
                Err(missing) => {
                    breaks += 1;
                    lines.push(format!(
                        "BREAK  #{n} {what}: skipped (depends on `{missing}`, which an earlier step didn't capture)"
                    ));
                }
            }
        }
        self.current = None;
        (lines, breaks)
    }

    /// The replay's check of a recorded event's facts: a fact this harness's lint refuses isn't
    /// checked (a note says so); every failed one goes into one break.
    fn replay_facts(&self, event: &Value, reply: &Reply) -> (Verdict, Vec<String>) {
        let path = event["path"].as_str().unwrap_or_default();
        let mut notes = Vec::new();
        let mut failed = Vec::new();
        for fact in event["facts"].as_array().into_iter().flatten() {
            if let Err(rule) = facts::lint(fact, path) {
                notes.push(format!("fact {} not checked: {rule}", facts::describe(fact)));
                continue;
            }
            if let Err(failure) = facts::check(fact, &reply.observed(), &self.known) {
                failed.push(failure.to_string());
            }
        }
        match failed.len() {
            0 => (Verdict::Same, notes),
            1 => (Verdict::Break(format!("1 fact failed: {}", failed[0])), notes),
            n => (
                Verdict::Break(format!("{n} facts failed: {}", failed.join("; "))),
                notes,
            ),
        }
    }
}

/// An HTTP request being built; awaiting it sends it.
pub struct HttpCall<'c, 'a> {
    client: &'c mut Client<'a>,
    method: String,
    path: String,
    token: String,
    headers: Vec<(String, String)>,
    body: Body,
    captures: Vec<(String, String)>,
    label: Option<String>,
    declared: Option<(u16, Option<String>)>,
    facts: Vec<Value>,
}

impl HttpCall<'_, '_> {
    /// The event's name in reports, unique within a script.
    pub fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    /// The status this event must answer.
    pub fn status(mut self, status: u16) -> Self {
        self.declared = Some((status, self.declared.and_then(|(_, code)| code)));
        self
    }

    /// The error code this event must answer, with [`HttpCall::status`].
    pub fn code(mut self, code: &str) -> Self {
        let status = self.declared.as_ref().map_or(0, |(status, _)| *status);
        self.declared = Some((status, Some(code.to_owned())));
        self
    }

    /// Facts this event's reply must hold.
    pub fn facts(mut self, facts: impl IntoIterator<Item = Value>) -> Self {
        self.facts.extend(facts);
        self
    }

    async fn run(self) -> Reply {
        let Self {
            client,
            method,
            path,
            token,
            headers,
            body,
            captures,
            label,
            declared,
            facts,
        } = self;
        let declared = declared.map(|(status, code)| Declared::Http { status, code });
        if client.script {
            assert!(label.is_some(), "a scripted request needs a label: {method} {path}");
            assert!(
                declared.is_some(),
                "{}: a scripted request declares its status",
                label.as_deref().unwrap_or("")
            );
            for fact in &facts {
                if let Err(rule) = facts::lint(fact, &path) {
                    panic!(
                        "{}: the fact {} is refused: {rule}",
                        label.as_deref().unwrap_or(""),
                        facts::describe(fact)
                    );
                }
            }
        }
        let mut recorded_headers = serde_json::Map::new();
        recorded_headers.insert("Authorization".to_owned(), json!(format!("Bearer {{token:{token}}}")));
        for (name, value) in &headers {
            recorded_headers.insert(name.clone(), json!(value));
        }
        let recorded_body = match &body {
            Body::None => Value::Null,
            Body::Json(value) => json!({ "json": value }),
            Body::Multipart(parts) => {
                let mut described = Vec::new();
                for part in parts {
                    described.push(match part {
                        Part::Text(name, value) => json!({ "name": name, "value": value }),
                        Part::File(name, file_name, content_type, bytes) => {
                            let n = client.events.len();
                            let stored = format!("{n}.bin");
                            if let Some(files) = &client.files {
                                std::fs::write(files.join(&stored), bytes).expect("a recorded file");
                            }
                            if let Some(label) = &label {
                                client.uploads.insert(
                                    label.clone(),
                                    json!({ "content_type": content_type, "text": String::from_utf8_lossy(bytes) }),
                                );
                            }
                            json!({ "name": name, "file_name": file_name, "content_type": content_type, "file": stored })
                        }
                    });
                }
                json!({ "multipart": described })
            }
        };
        let mut event = json!({ "kind": "http" });
        if let Some(label) = &label {
            event["label"] = json!(label);
        }
        event["method"] = json!(method);
        event["path"] = json!(path);
        event["headers"] = Value::Object(recorded_headers);
        event["body"] = recorded_body;
        event["captures"] = Value::Object(
            captures
                .iter()
                .map(|(name, pointer)| (name.clone(), json!(pointer)))
                .collect(),
        );
        client.current = label.clone();
        let reply = client
            .send(&event, &body)
            .await
            .expect("a recorded request names only known values");
        client.current = None;
        if let (Some(label), Some(declared)) = (&label, &declared) {
            client.check_scripted(label, declared, &reply, None, &facts);
        }
        event["expect"] = match &declared {
            Some(declared) => declared.expect(),
            None => json!({ "status": reply.status, "code": reply.code }),
        };
        if !facts.is_empty() {
            event["facts"] = Value::Array(facts);
        }
        client.last = label;
        client.events.push(event);
        reply
    }
}

impl<'c, 'a: 'c> std::future::IntoFuture for HttpCall<'c, 'a> {
    type Output = Reply;
    type IntoFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Reply> + 'c>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

/// An MCP request being built; awaiting it sends it.
pub struct McpCall<'c, 'a> {
    client: &'c mut Client<'a>,
    token: String,
    request: Value,
    captures: Vec<(String, String)>,
    label: Option<String>,
    declared: Option<Value>,
    facts: Vec<Value>,
}

impl McpCall<'_, '_> {
    /// The event's name in reports, unique within a script.
    pub fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    /// The call succeeds: transport `200`, no JSON-RPC error, no tool error.
    pub fn ok(mut self) -> Self {
        self.declared = Some(mcp_ok());
        self
    }

    /// The tool answers an error with `code` (transport `200`, `isError`).
    pub fn tool_error(mut self, code: &str) -> Self {
        self.declared = Some(json!({ "status": 200, "error": null, "is_error": true, "code": code }));
        self
    }

    /// The server answers a JSON-RPC error with `code` (transport `200`).
    pub fn rpc_error(mut self, code: i64) -> Self {
        self.declared = Some(json!({ "status": 200, "error": code, "is_error": false, "code": null }));
        self
    }

    /// Facts this event's JSON-RPC reply must hold.
    pub fn facts(mut self, facts: impl IntoIterator<Item = Value>) -> Self {
        self.facts.extend(facts);
        self
    }

    async fn run(self) -> Value {
        let Self {
            client,
            token,
            request,
            captures,
            label,
            declared,
            facts,
        } = self;
        if client.script {
            assert!(label.is_some(), "a scripted MCP request needs a label: {request}");
            assert!(
                declared.is_some(),
                "{}: a scripted request declares its outcome",
                label.as_deref().unwrap_or("")
            );
            for fact in &facts {
                if let Err(rule) = facts::lint(fact, "") {
                    panic!(
                        "{}: the fact {} is refused: {rule}",
                        label.as_deref().unwrap_or(""),
                        facts::describe(fact)
                    );
                }
            }
        }
        let mut event = json!({ "kind": "mcp" });
        if let Some(label) = &label {
            event["label"] = json!(label);
        }
        event["token"] = json!(token);
        event["request"] = request;
        event["captures"] = Value::Object(
            captures
                .iter()
                .map(|(name, pointer)| (name.clone(), json!(pointer)))
                .collect(),
        );
        client.current = label.clone();
        let (json, reply) = client
            .send_mcp(&event)
            .await
            .expect("a recorded request names only known values");
        client.current = None;
        let declared = declared.map(Declared::Mcp);
        if let (Some(label), Some(declared)) = (&label, &declared) {
            client.check_scripted(label, declared, &reply, Some((&event["request"], &json)), &facts);
        }
        event["expect"] = match &declared {
            Some(declared) => declared.expect(),
            None => mcp_outcome(&json),
        };
        if !facts.is_empty() {
            event["facts"] = Value::Array(facts);
        }
        client.last = label;
        client.events.push(event);
        json
    }
}

impl<'c, 'a: 'c> std::future::IntoFuture for McpCall<'c, 'a> {
    type Output = Value;
    type IntoFuture = std::pin::Pin<Box<dyn std::future::Future<Output = Value> + 'c>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

/// What replaying one event found.
#[derive(Debug)]
pub enum Verdict {
    Same,
    Info(String),
    Break(String),
}

/// The first 120 characters of a reply's body, on one line, for a report.
fn head(text: &str) -> String {
    let line: String = text.chars().take(120).collect();
    line.replace(['\n', '\r'], " ")
}

/// A recorded request succeeded when it answered 2xx; anything else is a failure, and a failure
/// is the same only with the same code.
pub fn compare_http(was: (u16, Option<&str>), now: (u16, Option<&str>), body: &str) -> Verdict {
    let ok = |status: u16| (200..300).contains(&status);
    match (ok(was.0), ok(now.0)) {
        (true, true) => Verdict::Same,
        (true, false) => Verdict::Break(format!(
            "was {}, now {} {}: {}",
            was.0,
            now.0,
            now.1.unwrap_or(""),
            head(body)
        )),
        (false, true) => Verdict::Info(format!("was {} {}, now {}", was.0, was.1.unwrap_or(""), now.0)),
        (false, false) if was.1 == now.1 => Verdict::Same,
        (false, false) => Verdict::Break(format!(
            "was {} {}, now {} {}",
            was.0,
            was.1.unwrap_or(""),
            now.0,
            now.1.unwrap_or("")
        )),
    }
}

/// The replay's verdict on an event its script declared: the declared answer, exactly, as the
/// script itself checks it. A recording without declarations only knows what one release
/// answered, so a refusal that now succeeds is a loosening (`info`); a declaration is what a client
/// relies on, so a declared refusal that now succeeds, or a declared `202` that is now a `200`,
/// breaks.
pub fn compare_declared_http(was: (u16, Option<&str>), now: (u16, Option<&str>), body: &str) -> Verdict {
    if was == now {
        return Verdict::Same;
    }
    Verdict::Break(format!(
        "declared {} {}, now {} {}: {}",
        was.0,
        was.1.unwrap_or(""),
        now.0,
        now.1.unwrap_or(""),
        head(body)
    ))
}

/// [`compare_declared_http`] for MCP: the declared outcome (transport status, JSON-RPC error, tool
/// error and its code), exactly.
pub fn compare_declared_mcp(request: &Value, was: &Value, json: &Value) -> Verdict {
    let now = mcp_outcome(json);
    let mut was = was.clone();
    if let Some(map) = was.as_object_mut() {
        map.remove("declared");
    }
    if declared_mcp_holds(request, &was, json) {
        return Verdict::Same;
    }
    Verdict::Break(format!(
        "declared {was}, now {now}: HTTP {} {}",
        now["status"],
        json["http_body_head"].as_str().unwrap_or("")
    ))
}

/// Whether MCP `request`'s reply `json` is the declared outcome: the same outcome, and, when the
/// declaration is a success, a reply that is one (a call's `result`, no JSON-RPC `error` of any
/// shape), as an undeclared replay holds it. A notification needs no reply body.
pub fn declared_mcp_holds(request: &Value, declared: &Value, json: &Value) -> bool {
    let mut declared = declared.clone();
    if let Some(map) = declared.as_object_mut() {
        map.remove("declared");
    }
    let now = mcp_outcome(json);
    now == declared
        && (!mcp_succeeded(request, &declared, None)
            || (mcp_succeeded(request, &now, Some(&json["result"]))
                && json.get("error").is_none_or(Value::is_null)))
}

/// Whether an MCP exchange succeeded, for the recording and the replay alike: a 2xx without a
/// JSON-RPC `error` or a tool error, and, for a call, a `result`. A notification (a request without
/// an `id`) gets no reply body, so it needs none. `result` is the reply's `result`, or `None` when
/// it isn't known: a recording keeps only the outcome, and its success stands.
pub fn mcp_succeeded(request: &Value, outcome: &Value, result: Option<&Value>) -> bool {
    let notification = request.get("id").is_none();
    outcome["status"]
        .as_u64()
        .is_some_and(|status| (200..300).contains(&status))
        && outcome["error"].is_null()
        && !outcome["is_error"].as_bool().unwrap_or(false)
        && (notification || result.is_none_or(Value::is_object))
}

/// The replay's verdict on MCP `request`, recorded as `was`, now answering `json`: a success
/// either way is the same, a failure is the same only as the recorded one.
pub fn compare_mcp(request: &Value, was: &Value, json: &Value) -> Verdict {
    let now = mcp_outcome(json);
    let ok_now = mcp_succeeded(request, &now, Some(&json["result"]));
    let ok_was = mcp_succeeded(request, was, None);
    let mut was = was.clone();
    if let Some(map) = was.as_object_mut() {
        map.remove("declared");
    }
    match (ok_was, ok_now) {
        (true, true) => Verdict::Same,
        (false, true) => Verdict::Info(format!("was {was}, now succeeds")),
        (false, false) if now == was => Verdict::Same,
        _ => Verdict::Break(format!(
            "was {was}, now {now}: HTTP {} {}",
            now["status"],
            json["http_body_head"].as_str().unwrap_or("")
        )),
    }
}

fn describe(event: &Value) -> String {
    match event["kind"].as_str() {
        Some("http") => format!(
            "{} {}",
            event["method"].as_str().unwrap_or(""),
            event["path"].as_str().unwrap_or("")
        ),
        Some("mcp") => format!(
            "mcp {} {}",
            event["request"]["method"].as_str().unwrap_or(""),
            event["request"]["params"]["name"].as_str().unwrap_or("")
        ),
        Some("deliver") => format!("deliver {}", event["run"].as_str().unwrap_or("")),
        _ => event.to_string(),
    }
}
