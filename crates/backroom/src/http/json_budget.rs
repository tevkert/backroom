//! A bound on the number of JSON values one request body may hold, enforced while the body is
//! first read, whoever reads it.
//!
//! A byte limit bounds the transfer, not the tree a parser builds from it: two megabytes of
//! `[0,0,…]` hold a million values, and each reader (the framework's input, the CSRF check, the
//! handler's own `serde_json::Value`, MCP's transport) would build a tree of them. So the body is
//! wrapped in a counter that runs as the reader polls it and fails the poll at the first value
//! past the budget. The counter reads nothing on its own, so the reader keeps deciding when the
//! read starts (inside the route's timeout, or not). The failed poll turns into whatever error the
//! reader makes of a broken body; [`Stopped`] remembers why, and the response boundary that set the
//! guard answers `413` in its place.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::task::{Context, Poll};

use bytes::Bytes;
use laravel::axum::body::{Body, HttpBody};
use laravel::http::{IntoResponse, Middleware, Next, Request, Response};

use crate::context::BackroomError;

/// The most JSON values one request body may hold: the root, every array, object, string, number,
/// `true`, `false` and `null`, and repeated members each time they appear. Object keys don't count
/// (the framework caps their bytes).
pub const MAX_JSON_VALUES: u64 = 100_000;

/// The deepest nesting the counter follows. Past it the counter gives up and lets the parsers
/// refuse the body (they stop at 128).
const MAX_DEPTH: u16 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Num {
    Minus,
    Zero,
    Int,
    Dot,
    Frac,
    Exp,
    ExpSign,
    ExpDigits,
}

impl Num {
    const fn ends(self) -> bool {
        matches!(self, Self::Zero | Self::Int | Self::Frac | Self::ExpDigits)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Value,
    ArrayFirst,
    ObjectFirst,
    Key,
    Colon,
    After,
    Str {
        key: bool,
    },
    Escape {
        key: bool,
    },
    Hex {
        key: bool,
        left: u8,
    },
    Literal {
        word: &'static [u8],
        at: u8,
    },
    Number(Num),
    Done,
    /// The body isn't JSON (or nests past `MAX_DEPTH`): counting stops and the reader reports it.
    Pass,
    Exceeded,
}

/// Counts the JSON values of a body chunk by chunk, in fixed memory.
///
/// Its grammar is serde_json's, byte for byte, except that it doesn't check UTF-8, number range or
/// surrogate pairs: on such a body it keeps counting, and the parser refuses it later. On any other
/// syntax error it gives up (`Pass`); the parser then stops at the same byte, having built no more
/// values than were counted.
#[derive(Clone, Debug)]
pub(crate) struct Counter {
    budget: u64,
    count: u64,
    stack: [u64; 4],
    depth: u16,
    state: State,
}

impl Counter {
    pub(crate) const fn new(budget: u64) -> Self {
        Self {
            budget,
            count: 0,
            stack: [0; 4],
            depth: 0,
            state: State::Value,
        }
    }

    pub(crate) const fn exceeded(&self) -> bool {
        matches!(self.state, State::Exceeded)
    }

    #[cfg(test)]
    pub(crate) const fn passed(&self) -> bool {
        matches!(self.state, State::Pass)
    }

    #[cfg(test)]
    pub(crate) const fn count(&self) -> u64 {
        self.count
    }

    /// Whether the bytes fed so far are one complete JSON text.
    #[cfg(test)]
    pub(crate) const fn accepts(&self) -> bool {
        match self.state {
            State::Done => true,
            State::Number(num) => num.ends() && self.depth == 0,
            _ => false,
        }
    }

    fn top_is_object(&self) -> bool {
        let at = usize::from(self.depth - 1);
        self.stack[at / 64] & (1 << (at % 64)) != 0
    }

    fn push(&mut self, object: bool) -> bool {
        if self.depth >= MAX_DEPTH {
            return false;
        }
        let at = usize::from(self.depth);
        if object {
            self.stack[at / 64] |= 1 << (at % 64);
        } else {
            self.stack[at / 64] &= !(1 << (at % 64));
        }
        self.depth += 1;
        true
    }

    fn complete(&mut self) {
        self.state = if self.depth == 0 { State::Done } else { State::After };
    }

    fn start(&mut self, byte: u8) -> State {
        if !matches!(byte, b'{' | b'[' | b'"' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9') {
            return State::Pass;
        }
        if self.count >= self.budget {
            return State::Exceeded;
        }
        self.count += 1;
        match byte {
            b'{' if self.push(true) => State::ObjectFirst,
            b'[' if self.push(false) => State::ArrayFirst,
            b'{' | b'[' => State::Pass,
            b'"' => State::Str { key: false },
            b't' => State::Literal { word: b"rue", at: 0 },
            b'f' => State::Literal { word: b"alse", at: 0 },
            b'n' => State::Literal { word: b"ull", at: 0 },
            b'-' => State::Number(Num::Minus),
            b'0' => State::Number(Num::Zero),
            _ => State::Number(Num::Int),
        }
    }

    /// Feeds the next bytes. Stops at the first value past the budget, or where the bytes stop
    /// being JSON.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            let byte = bytes[i];
            match self.state {
                State::Pass | State::Exceeded => return,
                State::Str { key } => {
                    // A string's ordinary bytes in one scan; only a quote, a backslash or a control
                    // byte (which JSON forbids unescaped) changes the state.
                    match bytes[i..].iter().position(|&b| b == b'"' || b == b'\\' || b < 0x20) {
                        None => return,
                        Some(at) => {
                            i += at;
                            match bytes[i] {
                                b'\\' => self.state = State::Escape { key },
                                b'"' if key => self.state = State::Colon,
                                b'"' => self.complete(),
                                _ => {
                                    self.state = State::Pass;
                                    return;
                                }
                            }
                        }
                    }
                }
                State::Escape { key } => match byte {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => self.state = State::Str { key },
                    b'u' => self.state = State::Hex { key, left: 4 },
                    _ => {
                        self.state = State::Pass;
                        return;
                    }
                },
                State::Hex { key, left } => {
                    if !byte.is_ascii_hexdigit() {
                        self.state = State::Pass;
                        return;
                    }
                    self.state = if left == 1 {
                        State::Str { key }
                    } else {
                        State::Hex { key, left: left - 1 }
                    };
                }
                State::Literal { word, at } => {
                    if word[usize::from(at)] != byte {
                        self.state = State::Pass;
                        return;
                    }
                    if usize::from(at) + 1 == word.len() {
                        self.complete();
                    } else {
                        self.state = State::Literal { word, at: at + 1 };
                    }
                }
                State::Number(num) => {
                    let next = match (num, byte) {
                        (Num::Minus, b'0') => Some(Num::Zero),
                        (Num::Minus | Num::Int, b'1'..=b'9') | (Num::Int, b'0') => Some(Num::Int),
                        (Num::Zero | Num::Int, b'.') => Some(Num::Dot),
                        (Num::Dot | Num::Frac, b'0'..=b'9') => Some(Num::Frac),
                        (Num::Zero | Num::Int | Num::Frac, b'e' | b'E') => Some(Num::Exp),
                        (Num::Exp, b'+' | b'-') => Some(Num::ExpSign),
                        (Num::Exp | Num::ExpSign | Num::ExpDigits, b'0'..=b'9') => Some(Num::ExpDigits),
                        _ => None,
                    };
                    match next {
                        Some(next) => self.state = State::Number(next),
                        None if num.ends() => {
                            // The byte that ended the number is read again as what follows it.
                            self.complete();
                            continue;
                        }
                        None => {
                            self.state = State::Pass;
                            return;
                        }
                    }
                }
                _ if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') => {}
                State::Value => self.state = self.start(byte),
                State::ArrayFirst if byte == b']' => {
                    self.depth -= 1;
                    self.complete();
                }
                State::ArrayFirst => self.state = self.start(byte),
                State::ObjectFirst if byte == b'}' => {
                    self.depth -= 1;
                    self.complete();
                }
                State::ObjectFirst | State::Key => {
                    self.state = if byte == b'"' {
                        State::Str { key: true }
                    } else {
                        State::Pass
                    };
                }
                State::Colon => self.state = if byte == b':' { State::Value } else { State::Pass },
                State::After => match (byte, self.top_is_object()) {
                    (b',', false) => self.state = State::Value,
                    (b',', true) => self.state = State::Key,
                    (b']', false) | (b'}', true) => {
                        self.depth -= 1;
                        self.complete();
                    }
                    _ => self.state = State::Pass,
                },
                State::Done => self.state = State::Pass,
            }
            if matches!(self.state, State::Exceeded | State::Pass) {
                return;
            }
            i += 1;
        }
    }
}

/// The most values `length` bytes of JSON can hold, a complete text or one cut short with up to
/// `MAX_DEPTH` containers open: every value but the root follows its array's `[`, a `,` or a `:`,
/// so `length >= 2 * values - 1 - open`.
pub(crate) const fn most_values(length: u64) -> u64 {
    length.div_ceil(2) + MAX_DEPTH as u64 / 2
}

/// Why a guarded body stopped: nothing yet, too many values, or past a byte cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Why {
    Values = 1,
    Bytes = 2,
}

/// Set when a guarded or watched body stops, so the response boundary can answer `413` whatever
/// the reader made of the error. The first reason recorded stays: when a body crosses both limits,
/// the one its reader polled into first wins.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stopped(Arc<AtomicU8>);

impl Stopped {
    pub(crate) fn why(&self) -> Option<Why> {
        match self.0.load(Ordering::SeqCst) {
            1 => Some(Why::Values),
            2 => Some(Why::Bytes),
            _ => None,
        }
    }

    pub(crate) fn set(&self, why: Why) {
        let _ = self
            .0
            .compare_exchange(0, why as u8, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// The error a guarded body ends with.
#[derive(Debug)]
struct TooManyValues;

impl std::fmt::Display for TooManyValues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the JSON body holds more than {MAX_JSON_VALUES} values")
    }
}

impl std::error::Error for TooManyValues {}

/// A body that counts its JSON values as it is read, and fails at the first one past the budget.
struct Guarded {
    /// `None` once the counter stopped it: the inner body is never polled again.
    inner: Option<Body>,
    counter: Counter,
    stopped: Stopped,
}

impl HttpBody for Guarded {
    type Data = Bytes;
    type Error = laravel::axum::BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        let Some(inner) = this.inner.as_mut() else {
            return Poll::Ready(Some(Err(Box::new(TooManyValues))));
        };
        match Pin::new(inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                // Trailers and other frames carry no JSON.
                if let Some(data) = frame.data_ref() {
                    this.counter.feed(data);
                    if this.counter.exceeded() {
                        this.inner = None;
                        this.stopped.set(Why::Values);
                        return Poll::Ready(Some(Err(Box::new(TooManyValues))));
                    }
                }
                Poll::Ready(Some(Ok(frame)))
            }
            other => other.map(|frame| frame.map(|result| result.map_err(Into::into))),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.as_ref().is_none_or(HttpBody::is_end_stream)
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.as_ref().map(HttpBody::size_hint).unwrap_or_default()
    }
}

/// A body already known to be over the budget (read before routing), which fails when first
/// polled: a reader that refuses the request on its headers first keeps that answer.
struct Refused {
    stopped: Stopped,
}

impl HttpBody for Refused {
    type Data = Bytes;
    type Error = laravel::axum::BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        self.stopped.set(Why::Values);
        Poll::Ready(Some(Err(Box::new(TooManyValues))))
    }
}

/// A body that notices a byte cap's error passing through it, which its reader would otherwise
/// report as a broken body (MCP's transport answers `500`).
struct Watched {
    inner: Body,
    stopped: Stopped,
}

impl HttpBody for Watched {
    type Data = Bytes;
    type Error = laravel::axum::BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        match Pin::new(&mut self.inner).poll_frame(cx) {
            Poll::Ready(Some(Err(error))) => {
                let source: &(dyn std::error::Error + 'static) = &error;
                if std::iter::successors(Some(source), |&error| error.source())
                    .any(<dyn std::error::Error>::is::<http_body_util::LengthLimitError>)
                {
                    self.stopped.set(Why::Bytes);
                }
                Poll::Ready(Some(Err(error.into())))
            }
            other => other.map(|frame| frame.map(|result| result.map_err(Into::into))),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

/// Wraps `body` so that a byte cap's error inside it is recorded in `stopped`.
pub(crate) fn watch(body: Body, stopped: &Stopped) -> Body {
    Body::new(Watched {
        inner: body,
        stopped: stopped.clone(),
    })
}

/// Whether the body is a `multipart/form-data` form, exactly as the framework decides it: the
/// first `Content-Type`'s media type, trimmed and lowercased. Its own limits hold it.
fn is_multipart_form(headers: &laravel::http::HeaderMap) -> bool {
    headers
        .get(laravel::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("multipart/form-data"))
}

/// What [`guard`] found.
pub(crate) enum Guard {
    /// A global middleware already read the body, and its bytes hold too many values.
    Over,
    /// Nothing to watch: the body was already read and fits, it's a multipart form, or its own
    /// size proves it fits.
    Fits,
    /// The body is counted as it's read; `Stopped` says whether it stopped.
    Watching(Stopped),
}

/// Wraps the request's body in a counter, unless it needs none.
pub(crate) fn guard(request: Request) -> (Request, Guard) {
    if let Some(bytes) = request.content() {
        let found = if over_budget(bytes) { Guard::Over } else { Guard::Fits };
        return (request, found);
    }
    if is_multipart_form(request.headers()) {
        return (request, Guard::Fits);
    }
    let stopped = Stopped::default();
    let (parts, body) = request.into_http().into_parts();
    // The body's own size, never the `Content-Length` header: a fixed-length body knows its
    // length, and a streamed one has no upper bound and is always counted.
    if body
        .size_hint()
        .upper()
        .is_some_and(|length| most_values(length) <= MAX_JSON_VALUES)
    {
        return (
            Request::from_http(laravel::axum::extract::Request::from_parts(parts, body)),
            Guard::Fits,
        );
    }
    let body = Body::new(Guarded {
        inner: Some(body),
        counter: Counter::new(MAX_JSON_VALUES),
        stopped: stopped.clone(),
    });
    (
        Request::from_http(laravel::axum::extract::Request::from_parts(parts, body)),
        Guard::Watching(stopped),
    )
}

/// Left in the request's extensions when a global middleware already read a body over the budget
/// and the reader checks headers before it reads (MCP's transport): the bridge then hands that
/// reader a body which fails when first polled, so the header checks keep answering first.
#[derive(Clone, Debug)]
pub(crate) struct RefuseOnRead(pub(crate) Stopped);

/// The body [`RefuseOnRead`] asks for.
pub(crate) fn refusing_body(stopped: &Stopped) -> Body {
    Body::new(Refused {
        stopped: stopped.clone(),
    })
}

/// Whether bytes already read hold more values than the budget.
pub(crate) fn over_budget(bytes: &[u8]) -> bool {
    if most_values(bytes.len() as u64) <= MAX_JSON_VALUES {
        return false;
    }
    let mut counter = Counter::new(MAX_JSON_VALUES);
    counter.feed(bytes);
    counter.exceeded()
}

/// The API's `413`, keeping the cookies the session middleware set on the response it replaces.
pub(crate) fn too_large(trace_id: String, replaced: Option<&Response>) -> Response {
    let mut response = crate::context::TracedError {
        error: BackroomError::TooLarge(crate::i18n::msg!("error.json_too_large", max = MAX_JSON_VALUES)),
        trace_id,
    }
    .into_response();
    if let Some(replaced) = replaced {
        for cookie in replaced.headers().get_all(laravel::http::header::SET_COOKIE) {
            response
                .headers_mut()
                .append(laravel::http::header::SET_COOKIE, cookie.clone());
        }
    }
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// MCP's `413`: plain text, as the transport's own (it answers before any JSON-RPC exists).
pub(crate) fn mcp_too_large(why: Why, byte_limit: usize) -> Response {
    let text = match why {
        Why::Bytes => format!("Payload Too Large: request body exceeds {byte_limit} bytes"),
        Why::Values => format!("Payload Too Large: request body holds more than {MAX_JSON_VALUES} JSON values"),
    };
    let mut response = (laravel::http::StatusCode::PAYLOAD_TOO_LARGE, text).into_response();
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// Runs first in the `web` group: counts the JSON values of a body sent to a panel's session API,
/// before `PreventRequestForgery`, the impersonation stop or the handler parses it. It matches the
/// routed path's pattern, so a request no route under the session API matched is left alone, and
/// any route Backroom's own handler serves, so session routes an app mounts itself at another
/// prefix are counted too.
#[derive(Clone, Debug)]
pub(crate) struct SessionJsonGuard {
    prefixes: Arc<[String]>,
}

impl SessionJsonGuard {
    /// A guard for these session API base paths (`/admin/api/v2`).
    pub(crate) fn new(prefixes: Vec<String>) -> Self {
        Self {
            prefixes: prefixes.into(),
        }
    }

    fn applies(&self, request: &Request) -> bool {
        let Some(route) = request.current_route() else {
            return false;
        };
        under_any(&self.prefixes, route.uri()) || is_backrooms(route.handler())
    }
}

/// Whether a route's handler (its Rust path) is one of Backroom's.
fn is_backrooms(handler: &str) -> bool {
    handler.starts_with(concat!(env!("CARGO_CRATE_NAME"), "::"))
}

/// Whether `path` is one of `prefixes` or below one, on a segment boundary.
fn under_any(prefixes: &[String], path: &str) -> bool {
    prefixes.iter().any(|prefix| {
        path.strip_prefix(prefix.trim_end_matches('/'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

impl Middleware for SessionJsonGuard {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if !self.applies(&request) {
            return Ok(next.run(request).await);
        }
        let trace_id = super::trace_id(&request);
        Ok(match guard(request) {
            (_, Guard::Over) => too_large(trace_id, None),
            (request, Guard::Fits) => next.run(request).await,
            (request, Guard::Watching(stopped)) => {
                let response = next.run(request).await;
                match stopped.why() {
                    Some(Why::Values) => too_large(trace_id, Some(&response)),
                    _ => response,
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
