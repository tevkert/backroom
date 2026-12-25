//! The JSON value budget: counted at a body's first read on the session API, the bearer API and
//! MCP; the OAuth endpoints' own caps; the routes that never read a body; and what each refusal
//! looks like and leaves untouched.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use backroom::{ActorKind, MAX_JSON_VALUES};
use bytes::Bytes;
use laravel::axum::body::{Body, HttpBody};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tower::ServiceExt;

use backroom::security::tokens::MintRequest;
use base64::Engine as _;

use crate::common;
use crate::m17_files_fixtures as fx;

const BEARER: &str = "/api/admin/v2";
const SESSION: &str = "/admin/api/v2";
const MCP: &str = "/api/admin/mcp";

// --- bodies -----------------------------------------------------------------------------------------

/// `{"junk":[0,0,…]}` with `values` values in all (the object, the array and the zeros).
fn junk(values: usize) -> String {
    format!(r#"{{"junk":[{}]}}"#, vec!["0"; values - 2].join(","))
}

/// `[0,0,…]` with `values` values in all.
fn dense(values: usize) -> String {
    format!("[{}]", vec!["0"; values - 1].join(","))
}

/// Bytes handed to whoever reads a body, so a test can see how much was read.
#[derive(Clone, Default)]
struct Read(Arc<AtomicUsize>);

impl Read {
    fn bytes(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

/// A body sent in frames: without a length (as a chunked upload), or with its exact length.
struct Frames {
    frames: VecDeque<Bytes>,
    exact: Option<u64>,
    delay: Duration,
    sleeping: Option<Pin<Box<tokio::time::Sleep>>>,
    read: Read,
}

impl HttpBody for Frames {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        if !self.delay.is_zero() {
            let delay = self.delay;
            let sleeping = self.sleeping.get_or_insert_with(|| Box::pin(tokio::time::sleep(delay)));
            if sleeping.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.sleeping = None;
        }
        match self.frames.pop_front() {
            Some(bytes) => {
                self.read.0.fetch_add(bytes.len(), Ordering::SeqCst);
                Poll::Ready(Some(Ok(http_body::Frame::data(bytes))))
            }
            None => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.frames.is_empty() && self.sleeping.is_none() && self.delay.is_zero()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.exact
            .map_or_else(http_body::SizeHint::default, http_body::SizeHint::with_exact)
    }
}

/// A body that hands out one frame, then fails as a dropped connection would.
struct Failing(Option<Bytes>);

impl HttpBody for Failing {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        Poll::Ready(Some(match self.0.take() {
            Some(bytes) => Ok(http_body::Frame::data(bytes)),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "the client went away",
            )),
        }))
    }
}

fn frames_of(text: &str, size: usize, exact: bool, delay: Duration) -> (Body, Read) {
    let bytes = Bytes::copy_from_slice(text.as_bytes());
    let frames = (0..bytes.len())
        .step_by(size.max(1))
        .map(|at| bytes.slice(at..(at + size).min(bytes.len())))
        .collect();
    let read = Read::default();
    let body = Frames {
        frames,
        exact: exact.then_some(bytes.len() as u64),
        delay,
        sleeping: None,
        read: read.clone(),
    };
    (Body::new(body), read)
}

/// `text` in 64 KiB frames with no length.
fn chunked(text: &str) -> Body {
    frames_of(text, 64 * 1024, false, Duration::ZERO).0
}

/// [`chunked`] for bytes that needn't be UTF-8.
fn chunked_bytes(bytes: &[u8]) -> Body {
    let frames: Vec<Result<Bytes, std::convert::Infallible>> =
        bytes.chunks(64 * 1024).map(Bytes::copy_from_slice).map(Ok).collect();
    Body::from_stream(futures::stream::iter(frames))
}

/// `text` with its exact length, counting what is read of it.
fn counted(text: &str) -> (Body, Read) {
    frames_of(text, 64 * 1024, true, Duration::ZERO)
}

// --- sending ----------------------------------------------------------------------------------------

struct Reply {
    status: u16,
    headers: laravel::http::HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

/// Sends one request through the whole application, as a server would.
async fn send(app: &Application, method: &str, uri: &str, headers: &[(&str, &str)], body: Body) -> Reply {
    let mut request = laravel::axum::http::Request::builder().method(method).uri(uri);
    let mut has_host = false;
    for (name, value) in headers {
        has_host |= name.eq_ignore_ascii_case("host");
        request = request.header(*name, *value);
    }
    if !has_host {
        request = request.header("host", "localhost");
    }
    let mut request = request.body(body).expect("a request");
    request
        .extensions_mut()
        .insert(laravel::axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))));
    let response = app.clone().into_router().oneshot(request).await.expect("a response");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = laravel::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    Reply {
        status,
        headers,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

fn bearer_headers(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("authorization", format!("Bearer {token}")),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ]
}

fn borrowed<'a>(headers: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    headers.iter().map(|(name, value)| (*name, value.as_str())).collect()
}

/// The `413 too_large` envelope, uncacheable.
fn assert_too_large(reply: &Reply) {
    assert_eq!(reply.status, 413, "{}", reply.text);
    let body = reply.json();
    assert_eq!(body["error"]["code"], "too_large", "{}", reply.text);
    assert_eq!(body["error"]["key"], "error.json_too_large");
    assert_eq!(body["error"]["params"]["max"], MAX_JSON_VALUES);
    assert!(body["error"]["trace_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
}

fn assert_not_too_large(reply: &Reply) {
    assert_ne!(reply.status, 413, "{}", reply.text);
    assert_ne!(reply.status, 599, "{}", reply.text);
}

async fn admin_token(app: &Application) -> String {
    common::token(app, "agent:admin", ActorKind::Agent, &["admin"]).await
}

async fn draft(app: &Application) -> i64 {
    common::article(app, "Draft", "draft").await.id
}

async fn title_of(app: &Application, id: i64) -> String {
    app.scope(async move || common::Article::find(id).await)
        .await
        .expect("the article is read")
        .expect("the article exists")
        .title
}

fn app() -> Application {
    common::create()
}

// --- the boundary -----------------------------------------------------------------------------------

/// Under the length bound the body isn't counted; at the budget it is counted and passes; one value
/// more is refused, whatever the body's shape.
#[laravel::test(app = app)]
async fn at_the_budget_and_one_past(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let headers = bearer_headers(&token);
    let url = format!("{BEARER}/resources/articles/records/{id}");
    // 99,869 values: 199,744 bytes, which the bound lets through unread.
    let skipped = junk(99_869);
    assert_eq!(skipped.len(), 199_744);
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(skipped)).await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    // 100,000 values: counted (the bound can't prove it), and within the budget.
    let at = junk(100_000);
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(at)).await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    // 100,001: refused.
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await;
    assert_too_large(&reply);
    // An object of 99,999 members holds 100,000 values (keys don't count); one member more is over.
    let members = |n: usize| {
        format!(
            "{{{}}}",
            (0..n).map(|i| format!(r#""{i}":0"#)).collect::<Vec<_>>().join(",")
        )
    };
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(members(99_999))).await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(members(100_000))).await;
    assert_too_large(&reply);
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// The bound uses the body's own size, never its `Content-Length` header.
#[laravel::test(app = app)]
async fn a_lying_length_is_counted(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let mut headers = bearer_headers(&token);
    headers.push(("content-length", "10".to_owned()));
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await;
    assert_too_large(&reply);
}

/// Bodies sent without a length are counted as they arrive: in any framing, cut short, deep, wide
/// or made of empty containers, duplicates or empty strings.
#[laravel::test(app = app)]
async fn unknown_lengths_and_shapes(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let headers = bearer_headers(&token);
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let patch = async |body: Body| send(&app, "PATCH", &url, &borrowed(&headers), body).await;

    for size in [257, 997, 4096, 64 * 1024] {
        let (body, _) = frames_of(&junk(100_000), size, false, Duration::ZERO);
        assert_eq!(patch(body).await.status, 422, "frames of {size}");
        let (body, _) = frames_of(&junk(100_001), size, false, Duration::ZERO);
        assert_too_large(&patch(body).await);
    }
    // Cut short: over the budget it is refused, under it the parser's `400` stays.
    let cut = |values: usize| format!(r#"{{"junk":[{}"#, vec!["0"; values - 2].join(","));
    assert_too_large(&patch(Body::from(cut(100_001))).await);
    assert_eq!(patch(Body::from(cut(1_000))).await.status, 400);
    // 200 open arrays and 99,801 zeros: 100,001 values in 199,801 bytes, known length or not.
    let deep = format!("{}{}", "[".repeat(200), vec!["0"; 99_801].join(","));
    assert_too_large(&patch(Body::from(deep.clone())).await);
    assert_too_large(&patch(chunked(&deep)).await);
    // Past 256 levels the counter gives up, and the parser refuses the depth as before.
    let nested = format!("{}{}", "[".repeat(100_001), "]".repeat(100_001));
    assert_eq!(patch(Body::from(nested)).await.status, 400);
    // 200 levels, then a wide tail: counted through the depth.
    let tail = format!("{}{}{}", "[".repeat(200), vec!["0"; 100_000].join(","), "]".repeat(200));
    assert_too_large(&patch(Body::from(tail)).await);
    // Empty containers, duplicate members and empty strings count one each.
    let empties = format!(r#"{{"junk":[{}]}}"#, vec!["[]"; 99_999].join(","));
    assert_too_large(&patch(Body::from(empties)).await);
    let objects = format!(r#"{{"junk":[{}]}}"#, vec!["{}"; 99_999].join(","));
    assert_too_large(&patch(Body::from(objects)).await);
    let duplicates = format!("{{{}}}", vec![r#""a":0"#; 100_000].join(","));
    assert_too_large(&patch(Body::from(duplicates)).await);
    let blanks = format!("[{}]", vec![r#""""#; 100_000].join(","));
    assert_too_large(&patch(Body::from(blanks)).await);
    let spaces = format!("[{}]", vec![r#""   ""#; 100_000].join(","));
    assert_too_large(&patch(Body::from(spaces)).await);
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// A counted body reaches the parser byte for byte: quoted punctuation, escapes and surrogate
/// pairs come out as they went in.
#[laravel::test(app = app)]
async fn a_counted_body_is_passed_on_unchanged(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let headers = bearer_headers(&token);
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let title = "[,{,:,}] \"q\" \\ é 😀";
    let escaped = r#"[,{,:,}] \"q\" \\ é 😀"#;
    // Padding past the bound, so the counter runs over the whole body.
    let body = format!(r#"{{"title":"{escaped}"{}}}"#, " ".repeat(300_000));
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), chunked(&body)).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    assert_eq!(title_of(&app, id).await, title);
    // Escaped strings, long integers and large numbers count one each.
    let tokens = [
        r#""\"\\\u0041\ud83d\ude00""#,
        "1234567890123456789",
        "1e308",
        r#""[,{,:,}]""#,
    ];
    let mixed = |values: usize| {
        let items: Vec<&str> = (0..values - 2).map(|i| tokens[i % tokens.len()]).collect();
        format!(r#"{{"junk":[{}]}}"#, items.join(","))
    };
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(mixed(100_000))).await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(mixed(100_001))).await;
    assert_too_large(&reply);
}

/// Whatever the media type: `text/plain` (parsed by the handler anyway), a form, `multipart/mixed`.
/// Only `multipart/form-data` is left to its own limits.
#[laravel::test(app = app)]
async fn media_types(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let url = format!("{BEARER}/resources/articles/records/{id}");
    for content_type in [
        "text/plain",
        "application/x-www-form-urlencoded",
        "multipart/mixed; boundary=x",
    ] {
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("content-type", content_type.to_owned()),
            ("accept", "application/json".to_owned()),
        ];
        let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await;
        assert_too_large(&reply);
    }
    let headers = [
        ("authorization", format!("Bearer {token}")),
        ("content-type", "multipart/form-data; boundary=x".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await;
    assert_not_too_large(&reply);
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// Which byte comes first decides between malformed and over: a syntax error before the excess
/// keeps its `400`, one after it is past the refusal. The counter counts through what it doesn't
/// check (UTF-8, number range, surrogates).
#[laravel::test(app = app)]
async fn malformed_and_lax_bodies(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let headers = bearer_headers(&token);
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let patch = async |body: Vec<u8>| send(&app, "PATCH", &url, &borrowed(&headers), Body::from(body)).await;
    let zeros = vec!["0"; 100_001].join(",");
    let before = format!("[x,{zeros}]").into_bytes();
    assert_eq!(patch(before).await.status, 400);
    let after = format!("[{zeros},x]").into_bytes();
    assert_too_large(&patch(after).await);
    // Control bytes, a form feed and a BOM are syntax errors before the excess.
    for prefix in [&b"[\"\x01\","[..], b"\x0c[", b"\xef\xbb\xbf["] {
        let body = [prefix, zeros.as_bytes(), b"]"].concat();
        assert_eq!(patch(body).await.status, 400, "{prefix:?}");
    }
    // `0x7F` is no control byte: counted through.
    assert_too_large(&patch([&b"[\"\x7f\","[..], zeros.as_bytes(), b"]"].concat()).await);
    // The lax classes before an excess: refused for the excess.
    for prefix in [&br#"["\ud800","#[..], b"[1e99999,", b"[\"\xff\","] {
        assert_too_large(&patch([prefix, zeros.as_bytes(), b"]"].concat()).await);
    }
    let deep = format!("{}{zeros}{}", "[".repeat(200), "]".repeat(200)).into_bytes();
    assert_too_large(&patch(deep).await);
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// The values the counter counts through but the parsers refuse: a lone surrogate, invalid UTF-8,
/// a number out of range, and nesting between the parsers' 128 levels and the counter's 256.
fn lax_values() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("a lone surrogate", br#""\ud800""#.to_vec()),
        ("invalid UTF-8", b"\"\xff\"".to_vec()),
        ("a number out of range", b"1e99999".to_vec()),
        (
            "150 nested arrays",
            format!("{}{}", "[".repeat(150), "]".repeat(150)).into_bytes(),
        ),
        (
            "150 nested objects",
            format!("{}1{}", r#"{"a":"#.repeat(150), "}".repeat(150)).into_bytes(),
        ),
    ]
}

/// `{prefix}{value}{padding}{suffix}`: with padding past the length bound and sent without a
/// length, the counter runs over the whole body; without either, the bound skips it.
fn lax_body(prefix: &[u8], value: &[u8], suffix: &[u8], counted: bool) -> Body {
    let pad = if counted { " ".repeat(200_000) } else { String::new() };
    let body = [prefix, value, pad.as_bytes(), suffix].concat();
    if counted {
        chunked_bytes(&body)
    } else {
        Body::from(body)
    }
}

/// The status and error code a reply carries (MCP's JSON-RPC error code, or its plain text).
fn verdict(reply: &Reply) -> (u16, String) {
    let body = reply.json();
    let code = body["error"]["code"].clone();
    (
        reply.status,
        if code.is_null() {
            reply.text.chars().take(40).collect()
        } else {
            code.to_string()
        },
    )
}

/// Under the budget the counter passes those bodies on untouched, and each reader refuses them
/// exactly as it does when the counter never runs: the request's input (`application/json`), the
/// handler's own parse (`text/plain`), and MCP.
#[laravel::test(app = app)]
async fn lax_bodies_under_the_budget_keep_their_replies(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let url = format!("{BEARER}/resources/articles/records/{id}");
    for content_type in ["application/json", "text/plain"] {
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("content-type", content_type.to_owned()),
            ("accept", "application/json".to_owned()),
        ];
        for (what, value) in lax_values() {
            let mut replies = Vec::new();
            for counted in [false, true] {
                let body = lax_body(br#"{"title":"#, &value, b"}", counted);
                replies.push(verdict(&send(&app, "PATCH", &url, &borrowed(&headers), body).await));
            }
            assert!(matches!(replies[0].0, 400 | 422), "{content_type}, {what}: {replies:?}");
            assert_eq!(replies[0], replies[1], "{content_type}, {what}");
        }
    }
    let headers = mcp_headers(&token);
    let prefix = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"articles_list","arguments":{"q":"#;
    for (what, value) in lax_values() {
        let mut replies = Vec::new();
        for counted in [false, true] {
            let body = lax_body(prefix, &value, b"}}}", counted);
            replies.push(verdict(&send(&app, "POST", MCP, &borrowed(&headers), body).await));
        }
        assert_ne!(replies[0].0, 413, "MCP, {what}: {replies:?}");
        assert_eq!(replies[0], replies[1], "MCP, {what}");
    }
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// serde_json reads the member below as embedded JSON text, whose depth its own limit of 128 once
/// didn't count. Two layers are harmless on any release, and refused from the one that counts them.
fn embedded(layers: usize) -> String {
    (0..layers).fold("1".to_owned(), |inner, _| {
        let text = format!("{}{inner}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#)
    })
}

/// JSON embedded in embedded JSON is a malformed body on every surface that parses one.
#[laravel::test(app = app)]
async fn embedded_json_does_not_nest(app: Application) {
    assert!(serde_json::from_str::<Value>(&embedded(2)).is_err());
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let body = format!(r#"{{"title":{}}}"#, embedded(2));
    let reply = send(
        &app,
        "PATCH",
        &url,
        &borrowed(&bearer_headers(&token)),
        Body::from(body),
    )
    .await;
    assert_eq!(reply.status, 400, "{}", reply.text);
    let call = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"articles_list","arguments":{{"q":{}}}}}}}"#,
        embedded(2)
    );
    let reply = send(&app, "POST", MCP, &borrowed(&mcp_headers(&token)), Body::from(call)).await;
    let answer: Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    let browser = sign_in(&app).await;
    let reply = app
        .patch(format!("{SESSION}/resources/articles/records/{id}"))
        .with_cookies_from(&browser.login)
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(format!(r#"{{"title":{}}}"#, embedded(2)))
        .await;
    assert_eq!(reply.status(), 400, "{}", reply.text());
    assert_eq!(title_of(&app, id).await, "Draft");
}

fn timed_app() -> Application {
    common::configure_with(common::panel())
        .with_middleware(|middleware, _| {
            middleware.append(laravel::http::middleware::Timeout::after(Duration::from_secs(1)));
        })
        .create()
}

/// The counter starts no read of its own: a delayed body is still bounded by the route's timeout.
#[laravel::test(app = timed_app)]
async fn a_delayed_body_keeps_its_timeout(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let headers = bearer_headers(&token);
    let url = format!("{BEARER}/resources/articles/records/{id}");
    let ok = r#"{"title":"Slow but fine"}"#;
    let (body, _) = frames_of(ok, 10, false, Duration::from_millis(100));
    assert_eq!(send(&app, "PATCH", &url, &borrowed(&headers), body).await.status, 200);
    let (body, _) = frames_of(ok, 10, false, Duration::from_millis(700));
    assert_eq!(send(&app, "PATCH", &url, &borrowed(&headers), body).await.status, 503);
    let started = std::time::Instant::now();
    let reply = send(&app, "PATCH", &url, &borrowed(&headers), chunked(&junk(100_001))).await;
    assert_too_large(&reply);
    assert!(started.elapsed() < Duration::from_secs(1));
}

// --- the session API --------------------------------------------------------------------------------

struct Browser {
    login: TestResponse,
    cookies: String,
    csrf: String,
}

async fn sign_in(app: &Application) -> Browser {
    let admin = common::user(app, "admin@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let schema = app.get(format!("{SESSION}/schema")).with_cookies_from(&login).await;
    schema.assert_ok();
    let csrf = schema.cookie("XSRF-TOKEN").expect("an XSRF-TOKEN cookie");
    let cookies = login
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next().map(str::to_owned))
        .collect::<Vec<_>>()
        .join("; ");
    Browser { login, cookies, csrf }
}

/// The session API counts before the CSRF check reads a cross-site body, and its refusal keeps the
/// cookies the session middleware set.
#[laravel::test(app = app)]
async fn the_session_api(app: Application) {
    let id = draft(&app).await;
    let browser = sign_in(&app).await;
    let url = format!("{SESSION}/resources/articles/records/{id}");
    let same_origin = app
        .patch(&url)
        .with_cookies_from(&browser.login)
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(junk(100_001))
        .await;
    assert_eq!(same_origin.status(), 413, "{}", same_origin.text());
    assert_eq!(same_origin.json()["error"]["code"], "too_large");
    assert!(same_origin.headers().get_all("set-cookie").iter().count() > 0);
    assert_eq!(same_origin.header("cache-control"), Some("private, no-store"));

    let send_as = async |site: Option<&str>, token: bool, content_type: &str, body: String| {
        let mut headers = vec![
            ("cookie", browser.cookies.clone()),
            ("content-type", content_type.to_owned()),
            ("accept", "application/json".to_owned()),
        ];
        if let Some(site) = site {
            headers.push(("sec-fetch-site", site.to_owned()));
        }
        if token {
            headers.push(("x-csrf-token", browser.csrf.clone()));
        }
        send(&app, "PATCH", &url, &borrowed(&headers), Body::from(body)).await
    };
    assert_too_large(&send_as(Some("cross-site"), true, "application/json", junk(100_001)).await);
    assert_too_large(&send_as(Some("cross-site"), false, "application/json", junk(100_001)).await);
    assert_too_large(&send_as(None, false, "application/json", junk(100_001)).await);
    // Under the budget, the CSRF check keeps its refusal; a `text/plain` body it doesn't read.
    let refused = send_as(Some("cross-site"), false, "application/json", junk(10)).await;
    assert!(matches!(refused.status, 403 | 419), "{}", refused.text);
    let plain = send_as(Some("cross-site"), false, "text/plain", junk(100_001)).await;
    assert!(matches!(plain.status, 403 | 419), "{}", plain.text);
    let mut headers = vec![
        ("cookie", browser.cookies.clone()),
        ("sec-fetch-site", "cross-site".to_owned()),
        ("content-type", "text/plain".to_owned()),
    ];
    headers.push(("accept", "application/json".to_owned()));
    let (body, read) = counted(&junk(100_001));
    let plain = send(&app, "PATCH", &url, &borrowed(&headers), body).await;
    assert!(matches!(plain.status, 403 | 419), "{}", plain.text);
    assert_eq!(read.bytes(), 0);

    // Signed out: authentication answers before anything reads the body.
    let (body, read) = counted(&junk(100_001));
    let signed_out = send(
        &app,
        "PATCH",
        &url,
        &[("sec-fetch-site", "same-origin"), ("content-type", "application/json")],
        body,
    )
    .await;
    assert_eq!(signed_out.status, 401, "{}", signed_out.text);
    assert_eq!(read.bytes(), 0);
    // A posted form of declared length is read by a global middleware before routing: it is
    // counted from those bytes, before the session or the forgery check ran.
    let over = junk(100_001);
    let length = over.len().to_string();
    let form = send(
        &app,
        "POST",
        &format!("{SESSION}/resources/articles"),
        &[
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/x-www-form-urlencoded"),
            ("content-length", &length),
            ("accept", "application/json"),
        ],
        Body::from(over),
    )
    .await;
    assert_too_large(&form);
    assert!(form.headers.get("set-cookie").is_none());
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// Whoever reads first, the counter sees each byte before it does: after a refusal nothing past
/// the excess was handed out, on the bearer API, past the session's forgery check (a cross-site
/// body) and past the impersonation stop (which reads before it knows who is signed in).
#[laravel::test(app = app)]
async fn reading_stops_at_the_excess(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let browser = sign_in(&app).await;
    let over = junk(100_001);
    let tail = format!("{over}{}", " ".repeat(1 << 20));
    let session = |site: &str| {
        vec![
            ("cookie", browser.cookies.clone()),
            ("sec-fetch-site", site.to_owned()),
            ("content-type", "application/json".to_owned()),
            ("accept", "application/json".to_owned()),
        ]
    };
    let cases = [
        (
            "PATCH",
            format!("{BEARER}/resources/articles/records/{id}"),
            bearer_headers(&token),
        ),
        (
            "PATCH",
            format!("{SESSION}/resources/articles/records/{id}"),
            session("cross-site"),
        ),
        ("DELETE", format!("{SESSION}/impersonation"), session("same-origin")),
    ];
    for (method, url, headers) in &cases {
        let (body, read) = frames_of(&tail, 4096, false, Duration::ZERO);
        let reply = send(&app, method, url, &borrowed(headers), body).await;
        assert_too_large(&reply);
        assert!(
            read.bytes() < over.len() + 4096,
            "{method} {url}: {} bytes read",
            read.bytes()
        );
    }
    // MCP: the transport reads, and stops at the excess too.
    let call = mcp_call(100_001);
    let (body, read) = frames_of(&format!("{call}{}", " ".repeat(1 << 20)), 4096, false, Duration::ZERO);
    let reply = send(&app, "POST", MCP, &borrowed(&mcp_headers(&token)), body).await;
    assert_mcp_too_large(&reply, "JSON values");
    assert!(read.bytes() < call.len() + 4096, "MCP: {} bytes read", read.bytes());
}

fn host_routes_app() -> Application {
    common::configure_with(common::panel())
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/host/echo", echo);
                route.post("/admin/api/v2x", echo);
                route.post("/admin/api/v2/host-echo", echo);
            });
        })
        .create()
}

async fn echo(request: laravel::http::Request) -> String {
    format!("{} bytes", request.content().map_or(0, |bytes| bytes.len()))
}

/// The guard matches the routed pattern under each session API, on segment boundaries; other
/// routes in the `web` group are the host's.
#[laravel::test(app = host_routes_app)]
async fn only_the_session_api_is_counted(app: Application) {
    let browser = sign_in(&app).await;
    let headers = [
        ("cookie", browser.cookies.clone()),
        ("sec-fetch-site", "same-origin".to_owned()),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    for path in ["/host/echo", "/admin/api/v2x"] {
        let reply = send(&app, "POST", path, &borrowed(&headers), Body::from(junk(100_001))).await;
        assert_eq!(reply.status, 200, "{path}: {}", reply.text);
    }
    let reply = send(
        &app,
        "POST",
        "/admin/api/v2/host-echo",
        &borrowed(&headers),
        Body::from(junk(100_001)),
    )
    .await;
    assert_too_large(&reply);
}

fn root_app() -> Application {
    common::configure_with(common::panel().web_path("/"))
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/host/echo", echo);
            });
        })
        .create()
}

#[laravel::test(app = root_app)]
async fn a_root_panel_counts_its_session_api(app: Application) {
    let id = draft(&app).await;
    let browser = sign_in_at(&app, "/api/v2").await;
    let headers = [
        ("cookie", browser),
        ("sec-fetch-site", "same-origin".to_owned()),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    let url = format!("/api/v2/resources/articles/records/{id}");
    assert_too_large(&send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await);
    let reply = send(
        &app,
        "POST",
        "/host/echo",
        &borrowed(&headers),
        Body::from(junk(100_001)),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    // The root panel's shell, at its fallback, reads no body.
    for path in ["/", "/resources/articles"] {
        let (body, read) = counted(&dense(1_000_000));
        let reply = send(&app, "GET", path, &[("cookie", headers[0].1.as_str())], body).await;
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(read.bytes(), 0, "{path}");
    }
}

async fn sign_in_at(app: &Application, api: &str) -> String {
    let admin = common::user(app, "admin@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", admin.id)).await;
    login.assert_ok();
    let schema = app.get(format!("{api}/schema")).with_cookies_from(&login).await;
    schema.assert_ok();
    login
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next().map(str::to_owned))
        .collect::<Vec<_>>()
        .join("; ")
}

// --- bearer and MCP ---------------------------------------------------------------------------------

/// No token: `401` with nothing read.
#[laravel::test(app = app)]
async fn bearer_authentication_comes_first(app: Application) {
    let id = draft(&app).await;
    let (body, read) = counted(&junk(100_001));
    let reply = send(
        &app,
        "PATCH",
        &format!("{BEARER}/resources/articles/records/{id}"),
        &[("content-type", "application/json")],
        body,
    )
    .await;
    assert_eq!(reply.status, 401, "{}", reply.text);
    assert_eq!(read.bytes(), 0);
    // A form read before routing, already over the budget: still `401`, not the `413`.
    let over = junk(100_001);
    let length = over.len().to_string();
    let reply = send(
        &app,
        "POST",
        &format!("{BEARER}/resources/articles"),
        &[
            ("content-type", "application/x-www-form-urlencoded"),
            ("content-length", &length),
        ],
        Body::from(over),
    )
    .await;
    assert_eq!(reply.status, 401, "{}", reply.text);
}

/// The headless panel `ops`, with the articles resource.
fn ops_panel() -> backroom::BackroomPanel {
    headless_panel("ops")
}

/// A headless panel `id` at `/api/{id}/v2` and `/api/{id}/mcp`, with the articles resource.
fn headless_panel(id: &str) -> backroom::BackroomPanel {
    backroom::BackroomPanel::new(id)
        .id(id)
        .no_web()
        .api(format!("/api/{id}/v2"))
        .mcp(format!("/api/{id}/mcp"))
        .admin_roles(["admin"])
        .discover(module_path!())
        .resource(common::ArticleResource::new())
}

fn mixed_app() -> Application {
    common::configure_panels(vec![common::panel(), ops_panel()]).create()
}

/// A headless panel first, both as declared and by id (`acme` sorts before `admin`).
fn headless_first_app() -> Application {
    common::configure_panels(vec![headless_panel("acme"), common::panel()]).create()
}

/// No web panel at all, and a host `web` route.
fn all_headless_app() -> Application {
    common::configure_panels(vec![ops_panel()])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/host/echo", echo);
            });
        })
        .create()
}

/// With the headless panel declared first, the web panel's session API is still counted.
#[laravel::test(app = headless_first_app)]
async fn the_panel_order_does_not_matter(app: Application) {
    let id = draft(&app).await;
    let browser = sign_in(&app).await;
    let headers = [
        ("cookie", browser.cookies.clone()),
        ("sec-fetch-site", "same-origin".to_owned()),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    let url = format!("{SESSION}/resources/articles/records/{id}");
    assert_too_large(&send(&app, "PATCH", &url, &borrowed(&headers), Body::from(junk(100_001))).await);
    let token = token_on(&app, "acme").await;
    let url = format!("/api/acme/v2/resources/articles/records/{id}");
    assert_too_large(
        &send(
            &app,
            "PATCH",
            &url,
            &borrowed(&bearer_headers(&token)),
            Body::from(junk(100_001)),
        )
        .await,
    );
}

/// An app whose only panel is headless counts its Bearer API and MCP, and leaves its own `web`
/// routes alone.
#[laravel::test(app = all_headless_app)]
async fn an_all_headless_app_is_counted(app: Application) {
    let id = draft(&app).await;
    let token = ops_token(&app).await;
    let agent = common::agent_of(&app, &token).await;
    let url = format!("/api/ops/v2/resources/articles/records/{id}");
    assert_too_large(
        &send(
            &app,
            "PATCH",
            &url,
            &borrowed(&bearer_headers(&token)),
            Body::from(junk(100_001)),
        )
        .await,
    );
    let reply = send(
        &app,
        "POST",
        "/api/ops/mcp",
        &borrowed(&mcp_headers(&agent)),
        Body::from(mcp_call(100_001)),
    )
    .await;
    assert_mcp_too_large(&reply, "JSON values");
    let reply = send(
        &app,
        "POST",
        "/host/echo",
        &[("content-type", "application/json"), ("sec-fetch-site", "same-origin")],
        Body::from(junk(100_001)),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    assert_eq!(reply.text, format!("{} bytes", junk(100_001).len()));
}

fn self_mounted_app() -> Application {
    common::configure_with(common::panel())
        .with_routing(|routing, _| {
            routing.web(|route| {
                backroom::http::register_session_api_routes(route, "/console/api/v2");
            });
        })
        .create()
}

/// Backroom's session routes an app mounts itself, at a prefix no panel names, are counted too.
#[laravel::test(app = self_mounted_app)]
async fn session_routes_an_app_mounts_itself_are_counted(app: Application) {
    let id = draft(&app).await;
    let browser = sign_in(&app).await;
    let headers = [
        ("cookie", browser.cookies.clone()),
        ("sec-fetch-site", "cross-site".to_owned()),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    let over = junk(100_001);
    let tail = format!("{over}{}", " ".repeat(1 << 20));
    for (method, url) in [
        ("PATCH", format!("/console/api/v2/resources/articles/records/{id}")),
        ("DELETE", "/console/api/v2/impersonation".to_owned()),
    ] {
        let (body, read) = frames_of(&tail, 4096, false, Duration::ZERO);
        let reply = send(&app, method, &url, &borrowed(&headers), body).await;
        assert_eq!(reply.status, 413, "{method} {url}: {}", reply.text);
        assert!(
            read.bytes() < over.len() + 4096,
            "{method} {url}: {} bytes read",
            read.bytes()
        );
    }
    assert_eq!(title_of(&app, id).await, "Draft");
}

/// A panel without a web path is counted on its bearer API and MCP like any other.
#[laravel::test(app = mixed_app)]
async fn a_headless_panel_is_counted(app: Application) {
    let id = draft(&app).await;
    let token = ops_token(&app).await;
    let agent = common::agent_of(&app, &token).await;
    let url = format!("/api/ops/v2/resources/articles/records/{id}");
    let reply = send(
        &app,
        "PATCH",
        &url,
        &borrowed(&bearer_headers(&token)),
        Body::from(junk(100_001)),
    )
    .await;
    assert_too_large(&reply);
    let reply = send(
        &app,
        "PATCH",
        &url,
        &borrowed(&bearer_headers(&token)),
        Body::from(junk(100_000)),
    )
    .await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    let reply = send(
        &app,
        "POST",
        "/api/ops/mcp",
        &borrowed(&mcp_headers(&agent)),
        Body::from(mcp_call(100_001)),
    )
    .await;
    assert_mcp_too_large(&reply, "JSON values");
    // The web panel beside it is counted as before.
    let main = admin_token(&app).await;
    let url = format!("{BEARER}/resources/articles/records/{id}");
    assert_too_large(
        &send(
            &app,
            "PATCH",
            &url,
            &borrowed(&bearer_headers(&main)),
            Body::from(junk(100_001)),
        )
        .await,
    );
    assert_eq!(title_of(&app, id).await, "Draft");
}

fn mcp_headers(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("authorization", format!("Bearer {token}")),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json, text/event-stream".to_owned()),
    ]
}

/// A `tools/call` holding `values` values in all.
fn mcp_call(values: usize) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"articles_list","arguments":{{"junk":[{}]}}}}}}"#,
        vec!["0"; values - 8].join(",")
    )
}

fn assert_mcp_too_large(reply: &Reply, says: &str) {
    assert_eq!(reply.status, 413, "{}", reply.text);
    assert!(
        reply
            .header("content-type")
            .is_some_and(|value| value.starts_with("text/plain"))
    );
    assert_eq!(reply.header("cache-control"), Some("private, no-store"));
    assert!(
        reply.text.starts_with("Payload Too Large: request body "),
        "{}",
        reply.text
    );
    assert!(reply.text.contains(says), "{}", reply.text);
}

/// MCP counts the whole envelope; its transport's header checks still answer before any read; a
/// chunked body past the byte cap is the `413` it is, not a `500`.
#[laravel::test(app = app)]
async fn mcp(app: Application) {
    let token = admin_token(&app).await;
    let headers = mcp_headers(&token);
    let reply = send(&app, "POST", MCP, &borrowed(&headers), Body::from(mcp_call(100_000))).await;
    assert_not_too_large(&reply);
    let reply = send(&app, "POST", MCP, &borrowed(&headers), Body::from(mcp_call(100_001))).await;
    assert_mcp_too_large(&reply, "holds more than 100000 JSON values");
    // Header refusals first, with nothing read; also for a body already read past the budget.
    let mut wrong_accept = headers.clone();
    wrong_accept[2].1 = "text/html".to_owned();
    let (body, read) = counted(&mcp_call(100_001));
    let reply = send(&app, "POST", MCP, &borrowed(&wrong_accept), body).await;
    assert_eq!(reply.status, 406, "{}", reply.text);
    assert_eq!(read.bytes(), 0);
    let mut foreign = headers.clone();
    foreign.push(("origin", "https://elsewhere.example".to_owned()));
    let (body, read) = counted(&mcp_call(100_001));
    let reply = send(&app, "POST", MCP, &borrowed(&foreign), body).await;
    assert_eq!(reply.status, 403, "{}", reply.text);
    assert_eq!(read.bytes(), 0);
    // A form of declared length is read before routing, so it is already over the budget when the
    // transport looks at its headers; their refusals still come first.
    let preloaded = mcp_call(100_001);
    let mut form = headers.clone();
    form[1].1 = "application/x-www-form-urlencoded".to_owned();
    form.push(("content-length", preloaded.len().to_string()));
    let reply = send(&app, "POST", MCP, &borrowed(&form), Body::from(preloaded.clone())).await;
    assert_eq!(reply.status, 415, "{}", reply.text);
    form[2].1 = "text/html".to_owned();
    let reply = send(&app, "POST", MCP, &borrowed(&form), Body::from(preloaded)).await;
    assert_eq!(reply.status, 406, "{}", reply.text);
    // Past the byte cap (2 MiB at the default `mcp_inline`) without a length.
    let big = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"articles_list","arguments":{{"q":"{}"}}}}}}"#,
        "x".repeat(3 << 20)
    );
    let reply = send(&app, "POST", MCP, &borrowed(&headers), chunked(&big)).await;
    assert_mcp_too_large(&reply, "exceeds 2097152 bytes");
    // Over both: the frame that crosses decides. 3 MiB of spaces, then an excess of values.
    let both = format!("{}{}", " ".repeat(3 << 20), mcp_call(100_001));
    let (one, _) = frames_of(&both, both.len(), false, Duration::ZERO);
    assert_mcp_too_large(&send(&app, "POST", MCP, &borrowed(&headers), one).await, "JSON values");
    assert_mcp_too_large(
        &send(&app, "POST", MCP, &borrowed(&headers), chunked(&both)).await,
        "bytes",
    );
    // A body that fails for another reason keeps the transport's own reply.
    let broken = Body::new(Failing(Some(Bytes::from_static(br#"{"jsonrpc":"2.0","#))));
    let reply = send(&app, "POST", MCP, &borrowed(&headers), broken).await;
    assert_eq!(reply.status, 500, "{}", reply.text);
    // Below the budget the lax classes keep the transport's own reply.
    let lax = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"articles_list","arguments":{"q":"\ud800"}}}"#;
    assert_not_too_large(&send(&app, "POST", MCP, &borrowed(&headers), Body::from(lax)).await);
}

/// A host middleware that reads every JSON body before routing, as an app's own logging or
/// signature check might.
struct ReadsFirst;

impl laravel::http::Middleware for ReadsFirst {
    async fn handle(
        &self,
        mut request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        if request
            .header("content-type")
            .is_some_and(|value| value.starts_with("application/json"))
        {
            request.load_input().await?;
        }
        Ok(next.run(request).await)
    }
}

fn reads_first_app() -> Application {
    common::configure_with(common::panel())
        .with_middleware(|middleware, _| {
            middleware.append(ReadsFirst);
        })
        .create()
}

/// A body the host already read past the budget: the API refuses it at once; MCP lets its
/// transport's header checks answer first, then refuses it when the transport reads.
#[laravel::test(app = reads_first_app)]
async fn a_body_the_host_read_first(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let url = format!("{BEARER}/resources/articles/records/{id}");
    assert_too_large(
        &send(
            &app,
            "PATCH",
            &url,
            &borrowed(&bearer_headers(&token)),
            Body::from(junk(100_001)),
        )
        .await,
    );
    let headers = mcp_headers(&token);
    let reply = send(&app, "POST", MCP, &borrowed(&headers), Body::from(mcp_call(100_001))).await;
    assert_mcp_too_large(&reply, "JSON values");
    let mut wrong_accept = headers.clone();
    wrong_accept[2].1 = "text/html".to_owned();
    let reply = send(
        &app,
        "POST",
        MCP,
        &borrowed(&wrong_accept),
        Body::from(mcp_call(100_001)),
    )
    .await;
    assert_eq!(reply.status, 406, "{}", reply.text);
    let reply = send(&app, "POST", MCP, &borrowed(&headers), Body::from(mcp_call(1_000))).await;
    assert_not_too_large(&reply);
}

fn default_inline() -> Application {
    common::configure_with(fx::panel(|u| u)).create()
}

fn eight_mib_inline() -> Application {
    common::configure_with(fx::panel(|u| u.mcp_inline(8 * 1024 * 1024))).create()
}

/// An upload through MCP of `size` bytes, sent without a length so it is counted throughout.
async fn upload_inline(app: &Application, size: usize) -> Value {
    let _disk = fx::fake_local(app).await;
    let token = common::token(app, "agent:uploader", ActorKind::Agent, &["admin"]).await;
    let data = base64::engine::general_purpose::STANDARD.encode(fx::png(size));
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "uploads_create",
        "arguments": { "resource": "products", "field": "image", "file": { "name": "big.png", "mimeType": "image/png", "data": data } } } })
    .to_string();
    let reply = send(app, "POST", MCP, &borrowed(&mcp_headers(&token)), chunked(&body)).await;
    assert_eq!(reply.status, 200, "{}", &reply.text[..reply.text.len().min(300)]);
    let result = reply.json()["result"].clone();
    assert_eq!(result["isError"], false, "{}", result["structuredContent"]);
    result
}

/// The largest inline file still fits: its contents are one string, one value.
#[laravel::test(app = default_inline)]
async fn an_inline_file_at_the_default_cap_fits(app: Application) {
    let result = upload_inline(&app, 1024 * 1024).await;
    assert_eq!(result["structuredContent"]["size"], 1024 * 1024);
}

#[laravel::test(app = eight_mib_inline)]
async fn an_inline_file_at_a_raised_cap_fits(app: Application) {
    let result = upload_inline(&app, 8 * 1024 * 1024).await;
    assert_eq!(result["structuredContent"]["size"], 8 * 1024 * 1024);
}

// --- OAuth ------------------------------------------------------------------------------------------

fn oauth_app() -> Application {
    common::configure_with(common::panel().oauth(|o| o)).create()
}

fn closed_oauth_app() -> Application {
    common::configure_with(common::panel().oauth(|o| o.registration(false))).create()
}

/// Every OAuth cap answers as OAuth does: `invalid_request`, CORS, `no-store`, whether the length
/// is declared (above any framework limit too) or not.
async fn oauth_caps(app: &Application, registration: bool) {
    let oauth_413 = |reply: &Reply, kb: usize| {
        assert_eq!(reply.status, 413, "{}", reply.text);
        assert_eq!(reply.json()["error"], "invalid_request", "{}", reply.text);
        assert_eq!(
            reply.json()["error_description"],
            format!("The request body is larger than {kb} KB.")
        );
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    };
    let origin = ("origin", "https://client.example");
    let json_type = ("content-type", "application/json");
    let form_type = ("content-type", "application/x-www-form-urlencoded");
    // Bodies of exactly `bytes` bytes.
    let register = |bytes: usize| {
        let empty = r#"{"redirect_uris":["http://127.0.0.1/cb"],"client_name":""}"#;
        let name = "x".repeat(bytes - empty.len());
        let body = format!(r#"{{"redirect_uris":["http://127.0.0.1/cb"],"client_name":"{name}"}}"#);
        assert_eq!(body.len(), bytes);
        body
    };
    let form = |bytes: usize| {
        let empty = "grant_type=authorization_code&code=";
        format!("{empty}{}", "x".repeat(bytes - empty.len()))
    };

    // Declared over the cap, and over the framework's own limits: refused on the header. Before
    // routing the framework reads a posted form within its limit, and peeks at a multipart body,
    // to look for a method override.
    for (path, kind, length, kb, unread) in [
        ("/admin/oauth/register", json_type, 8 * 1024 + 1, 8, true),
        ("/admin/oauth/register", json_type, 3 << 20, 8, true),
        ("/admin/oauth/token", form_type, 16 * 1024 + 1, 16, false),
        ("/admin/oauth/token", form_type, 3 << 20, 16, true),
        (
            "/admin/oauth/revoke",
            ("content-type", "multipart/form-data; boundary=x"),
            20 << 20,
            16,
            false,
        ),
    ] {
        let length = length.to_string();
        let (body, read) = counted("x");
        let reply = send(app, "POST", path, &[origin, kind, ("content-length", &length)], body).await;
        oauth_413(&reply, kb);
        if unread {
            assert_eq!(read.bytes(), 0, "{path} {length}");
        }
    }
    // Chunked over the cap.
    let reply = send(
        app,
        "POST",
        "/admin/oauth/register",
        &[origin, json_type],
        chunked(&register(9_000)),
    )
    .await;
    oauth_413(&reply, 8);
    for path in ["/admin/oauth/token", "/admin/oauth/revoke"] {
        let reply = send(app, "POST", path, &[origin, form_type], chunked(&form(17_000))).await;
        oauth_413(&reply, 16);
    }
    // Within the caps the handlers answer as before, with their CORS.
    let reply = send(
        app,
        "POST",
        "/admin/oauth/register",
        &[origin, json_type],
        Body::from(register(8 * 1024)),
    )
    .await;
    // The handler reads all of it, and refuses the long name on its own.
    assert_eq!(reply.status, if registration { 400 } else { 404 }, "{}", reply.text);
    if registration {
        assert_eq!(reply.json()["error"], "invalid_client_metadata");
    }
    let reply = send(
        app,
        "POST",
        "/admin/oauth/token",
        &[origin, form_type],
        Body::from(form(15_000)),
    )
    .await;
    assert_eq!(reply.status, 401, "{}", reply.text);
    assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
}

#[laravel::test(app = oauth_app)]
async fn oauth_endpoints_cap_their_bodies(app: Application) {
    oauth_caps(&app, true).await;
    // A long valid token form reaches the handler: a 512-character redirect URI of four-byte
    // characters, a long `resource`, a `client_secret`, the longest verifier.
    let encode = |text: &str| -> String { text.bytes().map(|byte| format!("%{byte:02X}")).collect() };
    let redirect = format!("http://127.0.0.1/{}", "😀".repeat(495));
    let resource = format!("http://localhost/{}", "r".repeat(1_000));
    let form = format!(
        "grant_type=authorization_code&code={}&code_verifier={}&client_id=brc_{}&client_secret={}&redirect_uri={}&resource={}",
        "c".repeat(50),
        "v".repeat(128),
        "i".repeat(60),
        "s".repeat(50),
        encode(&redirect),
        encode(&resource),
    );
    assert!(form.len() > 9_000 && form.len() < 16 * 1024, "{}", form.len());
    let reply = send(
        &app,
        "POST",
        "/admin/oauth/token",
        &[("content-type", "application/x-www-form-urlencoded")],
        Body::from(form),
    )
    .await;
    assert_ne!(reply.status, 413, "{}", reply.text);
}

/// Registration off: the cap still answers first, before the `404`.
#[laravel::test(app = closed_oauth_app)]
async fn oauth_caps_with_registration_off(app: Application) {
    oauth_caps(&app, false).await;
}

// --- routes that never read a body ------------------------------------------------------------------

fn every_route_app() -> Application {
    common::configure_panels(vec![
        common::panel().oauth(|o| o).extension(
            backroom::Extension::new("ext", laravel::embed!("tests/m32_ext"))
                .abi(1)
                .module("a.js")
                .element("ext-a-field"),
        ),
        backroom::BackroomPanel::new("ops")
            .id("ops")
            .no_web()
            .api("/api/ops/v2")
            .mcp("/api/ops/mcp")
            .admin_roles(["admin"])
            .discover(module_path!()),
    ])
    .create()
}

/// Every route Backroom registers is counted (under a session API, behind the bearer check), capped
/// (the OAuth endpoints) or reads no body at all; a route in none of these fails here. A route
/// counts as counted by its middleware, not its path: a session route must run the value guard
/// first in its group, a Bearer or MCP route the bearer check.
#[laravel::test(app = every_route_app)]
async fn every_route_is_counted_capped_or_unread(app: Application) {
    let browser = sign_in(&app).await;
    let under_session = |path: &str| {
        path.strip_prefix(SESSION)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let guarded = |middleware: &[String]| {
        let session = middleware
            .first()
            .is_some_and(|first| first.ends_with("::json_budget::SessionJsonGuard"));
        let bearer = middleware
            .iter()
            .any(|name| name == "backroom::http::authenticate_bearer" || name == "backroom::http::authenticate_mcp");
        (session, bearer)
    };
    let capped = ["/admin/oauth/token", "/admin/oauth/register", "/admin/oauth/revoke"];
    // The routes that read nothing, with a path to send to each, signed in where it needs that.
    let unread: &[(&str, &str, bool)] = &[
        ("/vendor/backroom/app/{file}", "/vendor/backroom/app/app.js", false),
        (
            "/vendor/backroom/kit/v1/kit.js",
            "/vendor/backroom/kit/v1/kit.js",
            false,
        ),
        ("/vendor/backroom/{fallback}", "/vendor/backroom/unknown", false),
        (
            "/vendor/backroom/ext/main/{ext}/{*path}",
            "/vendor/backroom/ext/main/ext/a.js",
            false,
        ),
        ("/api/admin/files/{secret}", "/api/admin/files/nope", false),
        ("/api/ops/files/{secret}", "/api/ops/files/nope", false),
        ("/admin", "/admin", true),
        ("/admin/{*path}", "/admin/resources/articles", true),
        ("/admin/lang/{file}", "/admin/lang/en.json", false),
        ("/admin/api/v1", "/admin/api/v1", false),
        ("/admin/api/v1/{*rest}", "/admin/api/v1/schema", false),
        ("/api/admin/v1", "/api/admin/v1", false),
        ("/api/admin/v1/{*rest}", "/api/admin/v1/schema", false),
        (
            "/.well-known/oauth-authorization-server/admin",
            "/.well-known/oauth-authorization-server/admin",
            false,
        ),
        (
            "/.well-known/oauth-protected-resource/api/admin/mcp",
            "/.well-known/oauth-protected-resource/api/admin/mcp",
            false,
        ),
        (
            "/.well-known/oauth-protected-resource/api/admin/v2",
            "/.well-known/oauth-protected-resource/api/admin/v2",
            false,
        ),
    ];
    // The test login and the framework's own routes.
    let harness = ["/test-login/{id}", "/_workflow/resume", "/api/{fallback}"];
    let mut unclassified = Vec::new();
    for route in app.routes().iter() {
        let uri = route.uri.as_str();
        let (session, bearer) = guarded(&route.middleware);
        if (under_session(uri) && session)
            || bearer
            || capped.contains(&uri)
            || harness.contains(&uri)
            || unread.iter().any(|(pattern, ..)| *pattern == uri)
        {
            continue;
        }
        unclassified.push(format!("{:?} {uri} {:?}", route.methods, route.middleware));
    }
    assert!(
        unclassified.is_empty(),
        "routes neither counted, capped nor unread: {unclassified:#?}"
    );
    for (_, path, signed_in) in unread {
        let (body, read) = counted(&dense(1_000_000));
        let mut headers = vec![("content-type", "application/json".to_owned())];
        if *signed_in {
            headers.push(("cookie", browser.cookies.clone()));
        }
        let reply = send(&app, "GET", path, &borrowed(&headers), body).await;
        assert_ne!(reply.status, 599, "{path}: {}", reply.text);
        assert_eq!(read.bytes(), 0, "{path} read the body ({})", reply.status);
    }
    // And each counted mount refuses an over-budget body.
    let main = admin_token(&app).await;
    let ops = ops_token(&app).await;
    let session = [
        ("cookie", browser.cookies.clone()),
        ("sec-fetch-site", "same-origin".to_owned()),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json".to_owned()),
    ];
    let url = format!("{SESSION}/resources/articles");
    assert_too_large(&send(&app, "POST", &url, &borrowed(&session), Body::from(junk(100_001))).await);
    for (api, token) in [(BEARER, &main), ("/api/ops/v2", &ops)] {
        let url = format!("{api}/resources/articles");
        let reply = send(
            &app,
            "POST",
            &url,
            &borrowed(&bearer_headers(token)),
            Body::from(junk(100_001)),
        )
        .await;
        assert_too_large(&reply);
    }
    let ops = common::agent_of(&app, &ops).await;
    for (mcp, token) in [(MCP, &main), ("/api/ops/mcp", &ops)] {
        let reply = send(
            &app,
            "POST",
            mcp,
            &borrowed(&mcp_headers(token)),
            Body::from(mcp_call(100_001)),
        )
        .await;
        assert_mcp_too_large(&reply, "JSON values");
    }
}

/// An admin's token on the headless panel `ops`.
async fn ops_token(app: &Application) -> String {
    token_on(app, "ops").await
}

/// An admin token on the headless panel `panel`.
async fn token_on(app: &Application, panel: &'static str) -> String {
    common::ensure_token_user(app, "user:ops", ActorKind::Human, &["admin"]).await;
    let request = MintRequest::new("ops", ActorKind::Human)
        .actor_id("user:ops")
        .roles(["admin"]);
    app.scope(async move || backroom::security::tokens::mint_trusted_on(panel, "test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

// --- uploads ----------------------------------------------------------------------------------------

/// An upload that isn't a form fails on its type before anything reads it; one a global middleware
/// read past the budget gets the API's `413`, which the upload route's contract allows.
#[laravel::test(app = app)]
async fn uploads_that_are_not_forms(app: Application) {
    let token = admin_token(&app).await;
    let (body, read) = counted(&junk(100_001));
    let reply = send(
        &app,
        "POST",
        &format!("{BEARER}/uploads"),
        &borrowed(&bearer_headers(&token)),
        body,
    )
    .await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    assert_eq!(read.bytes(), 0);
    let over = junk(100_001);
    let headers = [
        ("authorization", format!("Bearer {token}")),
        ("content-type", "application/x-www-form-urlencoded".to_owned()),
        ("content-length", over.len().to_string()),
        ("accept", "application/json".to_owned()),
    ];
    let reply = send(
        &app,
        "POST",
        &format!("{BEARER}/uploads"),
        &borrowed(&headers),
        Body::from(over),
    )
    .await;
    assert_too_large(&reply);
}

// --- nothing happens --------------------------------------------------------------------------------

async fn tallies(app: &Application) -> Vec<(&'static str, i64)> {
    let mut out = Vec::new();
    for table in [
        "articles",
        "backroom_approvals",
        "backroom_runs",
        "backroom_notifications",
        "backroom_tokens",
        "backroom_audit_logs",
        "backroom_uploads",
    ] {
        out.push((
            table,
            common::count_sql(app, format!("SELECT COUNT(*) FROM {table}")).await,
        ));
    }
    out
}

/// No refused request runs its operation: no row, approval, run, notice, token, audit row or
/// upload, on either API (authentication's own bookkeeping aside).
#[laravel::test(app = app)]
async fn a_refusal_runs_nothing(app: Application) {
    let id = draft(&app).await;
    let token = admin_token(&app).await;
    let browser = sign_in(&app).await;
    let person = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let agent = common::agent_of(&app, &person).await;
    let before = tallies(&app).await;
    let operations = [
        ("POST", "/resources/articles".to_owned()),
        ("PATCH", format!("/resources/articles/records/{id}")),
        ("POST", "/resources/articles/actions/touch".to_owned()),
        ("POST", "/resources/articles/actions/publish".to_owned()),
        ("POST", "/notifications".to_owned()),
        ("POST", "/tokens".to_owned()),
    ];
    for (method, path) in &operations {
        let bearer = send(
            &app,
            method,
            &format!("{BEARER}{path}"),
            &borrowed(&bearer_headers(&token)),
            Body::from(junk(100_001)),
        )
        .await;
        assert_too_large(&bearer);
        let headers = [
            ("cookie", browser.cookies.clone()),
            ("sec-fetch-site", "same-origin".to_owned()),
            ("content-type", "application/json".to_owned()),
            ("accept", "application/json".to_owned()),
        ];
        let session = send(
            &app,
            method,
            &format!("{SESSION}{path}"),
            &borrowed(&headers),
            Body::from(junk(100_001)),
        )
        .await;
        assert_too_large(&session);
    }
    // MCP writes, by an admin's own agent.
    let zeros = vec!["0"; 100_000].join(",");
    let call = |name: &str, arguments: String| {
        format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
        )
    };
    let writes = [
        call(
            "articles_update",
            format!(r#"{{"id":"{id}","title":"Changed","junk":[{zeros}]}}"#),
        ),
        call(
            "articles_create",
            format!(r#"{{"title":"New","status":"draft","junk":[{zeros}]}}"#),
        ),
    ];
    for write in writes {
        let reply = send(&app, "POST", MCP, &borrowed(&mcp_headers(&agent)), Body::from(write)).await;
        assert_mcp_too_large(&reply, "JSON values");
    }
    assert_eq!(tallies(&app).await, before);
    assert_eq!(title_of(&app, id).await, "Draft");
    // The same update under the budget is a real write.
    let update = call("articles_update", format!(r#"{{"id":"{id}","title":"Changed"}}"#));
    let reply = send(&app, "POST", MCP, &borrowed(&mcp_headers(&agent)), Body::from(update)).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    assert_eq!(title_of(&app, id).await, "Changed");
}

/// An API client learns the budget from `/schema`'s conventions.
#[laravel::test(app = app)]
async fn the_schema_states_the_budget(app: Application) {
    let token = admin_token(&app).await;
    let schema = app.get(format!("{BEARER}/schema")).token(&token).await;
    schema.assert_ok();
    let errors = schema.json()["conventions"]["errors"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let budget = MAX_JSON_VALUES.to_string();
    let written = format!("{},{}", &budget[..budget.len() - 3], &budget[budget.len() - 3..]);
    assert!(errors.contains(&format!("more than {written} JSON values")), "{errors}");
    assert!(errors.contains("`413 too_large`"), "{errors}");
}
