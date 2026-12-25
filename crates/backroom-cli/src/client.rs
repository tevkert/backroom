//! The Bearer API client (`{url}/api/admin/v2`, or a profile's `api_base`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use reqwest::blocking::Client as Http;
use reqwest::blocking::multipart::{Form, Part};
use reqwest::header::{CONTENT_DISPOSITION, ETAG, IF_NONE_MATCH};
use reqwest::{StatusCode, Url};
use serde_json::{Value, json};

/// The `main` panel's default Bearer API path.
const DEFAULT_API: &str = "/api/admin/v2";

/// The default API base for a panel URL.
pub fn api_base(url: &str) -> String {
    // From the URL's origin, not its path (`https://app.test/ops` serves its API under
    // `/api/...`, not `/ops/api/...`).
    match reqwest::Url::parse(url) {
        Ok(parsed) if parsed.has_host() => format!("{}{DEFAULT_API}", parsed.origin().ascii_serialization()),
        _ => format!("{}{DEFAULT_API}", url.trim_end_matches('/')),
    }
}

/// Where `base` answers now: a request to it, which a panel that moved its API answers with the
/// new base. Logout reads a panel's OAuth metadata from it, which names only the current base.
pub fn followed(brand: &crate::Brand, base: &str, token: &str) -> String {
    let Ok(client) = Client::new(brand, base, token) else {
        return base.to_owned();
    };
    let _ = client.get("/schema", &[]);
    client.base()
}

/// A failed call: the server's error envelope or a transport error.
#[derive(Debug)]
pub struct ApiError {
    /// HTTP status (0 for transport errors).
    pub status: u16,
    /// The message to show.
    pub message: String,
    /// The full body, for `--json`.
    pub body: Value,
}

/// An authenticated connection.
pub struct Client {
    http: Http,
    /// The CLI it works for: its download names, cache and the commands it prints.
    brand: crate::Brand,
    base: RefCell<String>,
    token: String,
    /// The base a `404 api_version` moved this client to. A client moves once.
    moved: RefCell<Option<String>>,
}

/// What a conditional GET produced.
pub enum Conditional {
    /// `304 Not Modified`.
    NotModified,
    /// `200` with the body and its `ETag`.
    Fresh(Value, Option<String>),
}

impl Client {
    /// A client for the API at `base` (`{url}/api/admin/v2`, or a profile's `api_base`).
    pub fn new(brand: &crate::Brand, base: &str, token: &str) -> Result<Self, String> {
        Self::build(brand, base, token, true)
    }

    /// A client that follows no redirects, for checking a token a login is about to save
    pub fn checking(brand: &crate::Brand, base: &str, token: &str) -> Result<Self, String> {
        Self::build(brand, base, token, false)
    }

    fn build(brand: &crate::Brand, base: &str, token: &str, follow: bool) -> Result<Self, String> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut builder = Http::builder().user_agent(brand.user_agent());
        if !follow {
            builder = builder.redirect(reqwest::redirect::Policy::none());
        }
        let http = builder.build().map_err(|error| error.to_string())?;
        Ok(Self {
            http,
            brand: brand.clone(),
            base: RefCell::new(base.trim_end_matches('/').to_owned()),
            token: token.to_owned(),
            moved: RefCell::new(None),
        })
    }

    /// The CLI this client works for.
    pub fn brand(&self) -> &crate::Brand {
        &self.brand
    }

    /// The API base requests go to now.
    pub fn base(&self) -> String {
        self.base.borrow().clone()
    }

    /// The base a `404 api_version` moved this client to, if one did.
    pub fn moved(&self) -> Option<String> {
        self.moved.borrow().clone()
    }

    fn send_as(
        &self,
        builder: reqwest::blocking::RequestBuilder,
        json: bool,
    ) -> Result<reqwest::blocking::Response, ApiError> {
        let builder = builder.bearer_auth(&self.token);
        let builder = if json {
            builder.header("accept", "application/json")
        } else {
            builder
        };
        builder.send().map_err(|error| ApiError {
            status: 0,
            message: error.to_string(),
            body: Value::Null,
        })
    }

    /// Sends what `make` builds from the current base. A panel that moved its API answers
    /// `404 api_version` naming the new base's path, without running anything: the client moves to
    /// that path on the same origin and sends the request again, once. Every other `404` is the
    /// request's own error.
    fn exchange(
        &self,
        json: bool,
        make: impl Fn(&str) -> Result<reqwest::blocking::RequestBuilder, ApiError>,
    ) -> Result<reqwest::blocking::Response, ApiError> {
        let response = self.send_as(make(&self.base())?, json)?;
        if response.status() != StatusCode::NOT_FOUND || self.moved.borrow().is_some() {
            return Ok(response);
        }
        let status = response.status();
        let text = response.text().unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let Some(to) = moved_to(&self.base(), &body) else {
            return Err(Self::failure(status, &text));
        };
        *self.base.borrow_mut() = to.clone();
        *self.moved.borrow_mut() = Some(to);
        self.send_as(make(&self.base())?, json)
    }

    fn finish(response: reqwest::blocking::Response) -> Result<Value, ApiError> {
        let status = response.status();
        if status == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        let text = response.text().unwrap_or_default();
        if status.is_success() {
            return serde_json::from_str(&text).map_err(|error| ApiError {
                status: status.as_u16(),
                message: format!("the server's response is not JSON ({error}); check the panel URL"),
                body: Value::Null,
            });
        }
        Err(Self::failure(status, &text))
    }

    /// A non-success answer as the error to show.
    fn failure(status: StatusCode, text: &str) -> ApiError {
        let body: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        // An item route answers its own failure as the item's envelope (`data.error`).
        // The framework's own refusals (a body over its byte limit) carry a top-level `message`.
        let message = body["error"]["message"]
            .as_str()
            .or_else(|| body["data"]["error"]["message"].as_str())
            .or_else(|| body["message"].as_str())
            .map_or_else(|| status.to_string(), str::to_owned);
        ApiError {
            status: status.as_u16(),
            message,
            body,
        }
    }

    /// `GET path`.
    pub fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, ApiError> {
        Self::finish(self.exchange(true, |base| Ok(self.http.get(format!("{base}{path}")).query(query)))?)
    }

    /// `GET path` with `If-None-Match`.
    pub fn get_conditional(&self, path: &str, etag: Option<&str>) -> Result<Conditional, ApiError> {
        let response = self.exchange(true, |base| {
            let builder = self.http.get(format!("{base}{path}"));
            Ok(match etag {
                Some(etag) => builder.header(IF_NONE_MATCH, etag),
                None => builder,
            })
        })?;
        if response.status() == StatusCode::NOT_MODIFIED {
            return Ok(Conditional::NotModified);
        }
        let etag = response
            .headers()
            .get(ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Self::finish(response).map(|body| Conditional::Fresh(body, etag))
    }

    /// `POST path` with a JSON body.
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.post_keyed(path, body, None)
    }

    /// [`Self::post`] with an `Idempotency-Key`, sent again on every attempt of the exchange (a
    /// refreshed sign-in or a moved panel retries with the same key).
    pub fn post_keyed(&self, path: &str, body: &Value, key: Option<&str>) -> Result<Value, ApiError> {
        Self::finish(self.exchange(true, |base| {
            let mut builder = self.http.post(format!("{base}{path}")).json(body);
            if let Some(key) = key {
                builder = builder.header("idempotency-key", key);
            }
            Ok(builder)
        })?)
    }

    /// `PATCH path` with a JSON body, conditional on `version` (`If-Match`) when given.
    pub fn patch(&self, path: &str, body: &Value, version: Option<&str>) -> Result<Value, ApiError> {
        Self::finish(self.exchange(true, |base| {
            Ok(if_match(self.http.patch(format!("{base}{path}")).json(body), version))
        })?)
    }

    /// `DELETE path`, conditional on `version` (`If-Match`) when given.
    pub fn delete(&self, path: &str, version: Option<&str>) -> Result<Value, ApiError> {
        self.delete_keyed(path, version, None, None)
    }

    /// [`Self::delete`] with an `Idempotency-Key` (a delete that waits for its owner
    /// replays its receipt) and why it's asked for (a body only when there is one).
    pub fn delete_keyed(
        &self,
        path: &str,
        version: Option<&str>,
        key: Option<&str>,
        reason: Option<&str>,
    ) -> Result<Value, ApiError> {
        Self::finish(self.exchange(true, |base| {
            let mut builder = self.http.delete(format!("{base}{path}"));
            if let Some(key) = key {
                builder = builder.header("idempotency-key", key);
            }
            if let Some(reason) = reason {
                builder = builder.json(&json!({ "reason": reason }));
            }
            Ok(if_match(builder, version))
        })?)
    }
}

impl Client {
    /// `GET path` streamed into the sink `open` makes once the server accepts (no
    /// `accept: application/json`): a non-success status is the server's error and opens nothing,
    /// and a body that ends early (a failed export) is an error too.
    pub fn stream(
        &self,
        path: &str,
        query: &[(String, String)],
        open: impl FnOnce() -> Result<Box<dyn std::io::Write>, String>,
    ) -> Result<u64, ApiError> {
        let mut response = self.exchange(false, |base| Ok(self.http.get(format!("{base}{path}")).query(query)))?;
        if !response.status().is_success() {
            return Self::finish(response).map(|_| 0);
        }
        let mut sink = open().map_err(|message| ApiError {
            status: 0,
            message,
            body: Value::Null,
        })?;
        std::io::copy(&mut response, &mut sink).map_err(|error| ApiError {
            status: 0,
            message: format!("the export ended early: {error}"),
            body: Value::Null,
        })
    }
}

// Uploads and downloads.

/// How long one upload or download may take (reqwest's blocking default is 30 seconds).
const TRANSFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3600);

/// A local failure (no HTTP status).
fn local(message: String) -> ApiError {
    ApiError {
        status: 0,
        message,
        body: Value::Null,
    }
}

impl Client {
    /// `POST /uploads` as `multipart/form-data`, the text parts (`resource`, `field`) before the
    /// file: the receipt with its single-use `upload` token.
    pub fn upload(&self, resource: &str, field: &str, path: &Path) -> Result<Value, ApiError> {
        Self::finish(self.exchange(true, |base| {
            let file = Part::file(path).map_err(|error| local(format!("can't read {}: {error}", path.display())))?;
            let form = Form::new()
                .text("resource", resource.to_owned())
                .text("field", field.to_owned())
                .part("file", file);
            Ok(self
                .http
                .post(format!("{base}/uploads"))
                .timeout(TRANSFER_TIMEOUT)
                .multipart(form))
        })?)
    }

    /// `GET path` (a file route) into the file `destination` names from the server's
    /// `Content-Disposition`. The body goes into a temporary file in the destination's directory,
    /// which is published only once the byte count equals `Content-Length`, and never over an
    /// existing file ("PATH exists"), one that appeared meanwhile included. Any failure removes
    /// the temporary file. The written path and its size.
    pub fn download(
        &self,
        path: &str,
        destination: impl FnOnce(Option<&str>) -> PathBuf,
    ) -> Result<(PathBuf, u64), ApiError> {
        let mut response = self.exchange(false, |base| {
            Ok(self.http.get(format!("{base}{path}")).timeout(TRANSFER_TIMEOUT))
        })?;
        if !response.status().is_success() {
            return Self::finish(response).map(|_| (PathBuf::new(), 0));
        }
        let disposition = response
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok());
        let target = destination(disposition);
        let exists = || local(format!("{} exists", target.display()));
        if target.symlink_metadata().is_ok() {
            return Err(exists());
        }
        let expected = response
            .content_length()
            .ok_or_else(|| local("the server sent the file without a Content-Length".to_owned()))?;
        let dir = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let mut temp = tempfile::Builder::new()
            .prefix(&format!(".{}-download-", self.brand.bin()))
            .tempfile_in(&dir)
            .map_err(|error| local(format!("can't write in {}: {error}", dir.display())))?;
        let written = std::io::copy(&mut response, temp.as_file_mut())
            .map_err(|error| local(format!("the download ended early: {error}")))?;
        if written != expected {
            return Err(local(format!(
                "the download ended early: {written} of {expected} bytes"
            )));
        }
        temp.as_file()
            .sync_all()
            .map_err(|error| local(format!("can't write {}: {error}", target.display())))?;
        match temp.persist_noclobber(&target) {
            Ok(_) => Ok((target, written)),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Err(exists()),
            Err(error) => Err(local(format!("can't write {}: {}", target.display(), error.error))),
        }
    }
}

fn if_match(builder: reqwest::blocking::RequestBuilder, version: Option<&str>) -> reqwest::blocking::RequestBuilder {
    match version {
        Some(version) => builder.header(reqwest::header::IF_MATCH, format!("\"{version}\"")),
        None => builder,
    }
}

/// The base a `404 api_version` answer moves `base` to: its `error.params.base`, a path, on
/// `base`'s origin. Any other answer, or a base that isn't a plain path, moves nothing.
fn moved_to(base: &str, body: &Value) -> Option<String> {
    if body["error"]["code"] != "api_version" {
        return None;
    }
    let path = body["error"]["params"]["base"].as_str()?;
    if !path.starts_with('/') || path.starts_with("//") || path.contains(['?', '#', '\\']) {
        return None;
    }
    let parsed = reqwest::Url::parse(base).ok().filter(reqwest::Url::has_host)?;
    Some(format!(
        "{}{}",
        parsed.origin().ascii_serialization(),
        path.trim_end_matches('/')
    ))
}

/// Percent-encodes one path segment.
pub fn segment(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// Whether `url`'s host is this computer.
fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The origin of an `https` URL, or of an `http` URL on this computer.
pub(crate) fn origin_of(text: &str) -> Result<String, String> {
    let url = Url::parse(text).map_err(|error| format!("`{text}` isn't a URL: {error}"))?;
    match url.scheme() {
        "https" => {}
        "http" if is_loopback(&url) => {}
        _ => {
            return Err(format!(
                "`{text}` must use https (plain http only on this computer: localhost, 127.0.0.1 or [::1])"
            ));
        }
    }
    Ok(url.origin().ascii_serialization())
}

/// A URL on `origin` with no userinfo, query or fragment, as metadata must name one.
pub(crate) fn same_origin(value: &str, origin: &str, name: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| format!("the panel's `{name}` ({value}) isn't a URL"))?;
    if origin_of(value).ok().as_deref() != Some(origin) {
        return Err(format!("the panel's `{name}` ({value}) isn't on {origin}"));
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(format!(
            "the panel's `{name}` ({value}) carries userinfo, a query or a fragment"
        ));
    }
    Ok(url)
}

/// The `http` or `https` origin of `text` (scheme, host and port, the scheme's default port
/// filled in), or `None` for anything else, such as an opaque origin.
fn tuple_origin(text: &str) -> Option<(String, String, u16)> {
    let url = Url::parse(text).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    Some((url.scheme().to_owned(), host, url.port_or_known_default()?))
}

/// `text`'s scheme, host and port alone, for a message: its userinfo, path and query may hold
/// secrets. Anything that isn't an `http` or `https` URL shows as a placeholder.
pub(crate) fn shown_origin(text: &str) -> String {
    match Url::parse(text) {
        Ok(url) if tuple_origin(text).is_some() => url.origin().ascii_serialization(),
        _ => "(not an http or https URL)".to_owned(),
    }
}

/// Whether `a` and `b` are both `http` or `https` URLs on the same scheme, host and port. A URL
/// whose origin is unknown matches nothing, itself included.
pub(crate) fn same_tuple_origin(a: &str, b: &str) -> bool {
    matches!((tuple_origin(a), tuple_origin(b)), (Some(a), Some(b)) if a == b)
}

/// Checks an API base given with `--api-base` or its environment variable `variable` against
/// the panel URL `url`: an `http` or `https` URL with no userinfo, query or fragment, on `url`'s
/// scheme, host and port. Only the origin is compared (a pasted token's panel may be on plain
/// http), so the override can't send a profile's token to another site.
pub(crate) fn check_api_base(base: &str, url: &str, variable: &str) -> Result<(), String> {
    let wrong = || {
        // An opaque origin serializes as `null`: name the URL itself then.
        let origin = Url::parse(url)
            .ok()
            .filter(|_| tuple_origin(url).is_some())
            .map_or_else(|| url.to_owned(), |parsed| parsed.origin().ascii_serialization());
        format!("`--api-base` (or `{variable}`) must be on the panel URL's origin `{origin}`")
    };
    if base_on_origin(base, url) {
        Ok(())
    } else {
        Err(wrong())
    }
}

/// Whether `base` is an `http` or `https` URL with no userinfo, query or fragment, on `url`'s
/// scheme, host and port: an API base a token for `url`'s panel may go to.
pub(crate) fn base_on_origin(base: &str, url: &str) -> bool {
    let Ok(parsed) = Url::parse(base) else {
        return false;
    };
    let clean = parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none();
    matches!((tuple_origin(base), tuple_origin(url)), (Some(base), Some(url)) if clean && base == url)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_shown_origin_carries_no_credentials_path_or_query() {
        assert_eq!(
            shown_origin("https://ada:pw-secret@Panel.Example:8443/api/v2?key=q-secret#f"),
            "https://panel.example:8443"
        );
        assert_eq!(shown_origin("http://127.0.0.1/x?token=t"), "http://127.0.0.1");
        assert_eq!(shown_origin("ftp://ada:pw@host/"), "(not an http or https URL)");
        assert_eq!(shown_origin("not a url ?key=q"), "(not an http or https URL)");
    }

    #[test]
    fn the_default_base_is_v2() {
        assert_eq!(api_base("https://app.test/ops"), "https://app.test/api/admin/v2");
    }

    #[test]
    fn an_api_version_answer_moves_to_its_path_on_the_same_origin() {
        let moved = |base: &str| json!({ "error": { "code": "api_version", "params": { "base": base } } });
        assert_eq!(
            moved_to("https://app.test/api/admin/v1", &moved("/api/admin/v2")).as_deref(),
            Some("https://app.test/api/admin/v2")
        );
        for refused in [
            "https://elsewhere.test/api",
            "//elsewhere.test/api",
            "api/admin/v2",
            "/a?b",
            "/a#b",
        ] {
            assert_eq!(
                moved_to("https://app.test/api/admin/v1", &moved(refused)),
                None,
                "{refused}"
            );
        }
        let other = json!({ "error": { "code": "not_found", "params": { "base": "/api/admin/v2" } } });
        assert_eq!(moved_to("https://app.test/api/admin/v1", &other), None);
    }

    #[test]
    fn a_failure_says_what_the_server_said() {
        let message = |text: &str| Client::failure(StatusCode::PAYLOAD_TOO_LARGE, text).message;
        let envelope = r#"{"error":{"code":"too_large","message":"The request holds more than 100000 JSON values."}}"#;
        assert_eq!(message(envelope), "The request holds more than 100000 JSON values.");
        let item = r#"{"data":{"error":{"code":"not_found","message":"Gone."}}}"#;
        assert_eq!(message(item), "Gone.");
        // The framework's own refusal, and its debug form (where `error` is the type's name).
        assert_eq!(message(r#"{"message":"Content Too Large"}"#), "Content Too Large");
        assert_eq!(
            message(r#"{"message":"Content Too Large","error":"LengthLimitError"}"#),
            "Content Too Large"
        );
        assert_eq!(message("not json"), "413 Payload Too Large");
    }
}
