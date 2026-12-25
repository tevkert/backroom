//! Browser login and logout: OAuth 2.1's authorization code with PKCE, a loopback
//! redirect, and RFC 7009 revocation.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::Engine as _;
use reqwest::Url;
use reqwest::blocking::Client as Http;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::client::{origin_of, same_origin};

/// The panel's built-in client for this CLI.
pub const CLIENT_ID: &str = "backroom-cli";
/// The web path a bare origin means.
const DEFAULT_WEB: &str = "/admin";
const NO_API: &str = "this panel has no Bearer API";
const DEADLINE: Duration = Duration::from_secs(300);
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST: usize = 16 * 1024;
const NO_OAUTH: &str = "this panel doesn't offer browser login; use `--token-prompt` or `--token-stdin`";
/// RFC 7636 §4.1's unreserved characters.
const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/// A panel's validated OAuth endpoints.
pub struct Panel {
    /// The panel's issuer: its origin and web path.
    pub issuer: String,
    /// The Bearer API's resource identifier, used as the profile's `api_base`.
    pub resource: String,
    authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
}

/// What a browser login produced.
pub struct Login {
    /// The minted token.
    pub token: String,
    /// The API base to save with it.
    pub api_base: String,
}

/// An HTTP client for OAuth requests: they carry credentials, so they follow no redirects.
pub fn http(brand: &crate::Brand) -> Result<Http, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Http::builder()
        .user_agent(brand.user_agent())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())
}

fn fetch(http: &Http, url: &str) -> Result<Value, String> {
    let response = http
        .get(url)
        .header("accept", "application/json")
        .send()
        .map_err(|error| format!("couldn't reach the panel: {error}"))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(NO_OAUTH.to_owned());
    }
    if !status.is_success() {
        return Err(format!("{url} answered {status}"));
    }
    response
        .json()
        .map_err(|error| format!("{url} isn't a JSON document: {error}"))
}

fn field<'a>(document: &'a Value, name: &str) -> Result<&'a str, String> {
    document[name]
        .as_str()
        .ok_or_else(|| format!("the panel's metadata has no `{name}`"))
}

/// The endpoint `name`, which must share the panel's origin.
fn endpoint(document: &Value, name: &str, origin: &str) -> Result<String, String> {
    let value = field(document, name)?;
    if origin_of(value).ok().as_deref() != Some(origin) {
        return Err(format!("the panel's `{name}` ({value}) isn't on {origin}"));
    }
    Ok(value.to_owned())
}

/// The path a well-known URL inserts for `url` (RFC 8414 §3.1, RFC 9728 §3.1): its parsed path,
/// without a trailing `/` (empty for a root issuer or resource).
fn path_of(url: &str) -> Result<String, String> {
    let parsed = Url::parse(url).map_err(|_| format!("`{url}` isn't a URL"))?;
    Ok(parsed.path().trim_end_matches('/').to_owned())
}

/// The issuer `issuer`'s authorization-server metadata (RFC 8414 §3.1: the path inserted after
/// the well-known prefix), checked: its `issuer` is `issuer`, it offers S256, and its endpoints
/// are on `origin`.
fn authorization_server(http: &Http, origin: &str, issuer: &str) -> Result<(Value, Panel), String> {
    let path = path_of(issuer)?;
    let metadata = fetch(http, &format!("{origin}/.well-known/oauth-authorization-server{path}"))?;
    let named = field(&metadata, "issuer")?;
    if named != issuer {
        return Err(format!("the panel's `issuer` ({named}) isn't {issuer}"));
    }
    let methods = metadata["code_challenge_methods_supported"].as_array();
    if !methods.is_some_and(|methods| methods.iter().any(|method| method.as_str() == Some("S256"))) {
        return Err("the panel's `code_challenge_methods_supported` doesn't include S256".to_owned());
    }
    let revocation_endpoint = match metadata.get("revocation_endpoint") {
        Some(_) => Some(endpoint(&metadata, "revocation_endpoint", origin)?),
        None => None,
    };
    let panel = Panel {
        authorization_endpoint: endpoint(&metadata, "authorization_endpoint", origin)?,
        token_endpoint: endpoint(&metadata, "token_endpoint", origin)?,
        revocation_endpoint,
        resource: String::new(),
        issuer: issuer.to_owned(),
    };
    Ok((metadata, panel))
}

/// The protected-resource metadata of `resource` (RFC 9728 §3.1), checked: it names `resource`
/// exactly; returns its `authorization_servers`.
fn protected_resource(http: &Http, origin: &str, resource: &str) -> Result<Vec<String>, String> {
    let path = path_of(resource)?;
    let document = fetch(http, &format!("{origin}/.well-known/oauth-protected-resource{path}"))?;
    let named = field(&document, "resource")?;
    if named != resource {
        return Err(format!("the panel's `resource` ({named}) isn't {resource}"));
    }
    Ok(document["authorization_servers"]
        .as_array()
        .map(|servers| {
            servers
                .iter()
                .filter_map(|server| server.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// The issuers a login URL may name: its origin and path; a bare origin means the
/// default `/admin`, then a lone panel at `/`.
fn issuers_of(url: &str) -> Result<(String, Vec<String>), String> {
    let origin = origin_of(url)?;
    let parsed = Url::parse(url).map_err(|error| format!("`{url}` isn't a URL: {error}"))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(format!("`{url}` may not carry userinfo, a query or a fragment"));
    }
    let path = parsed.path().trim_end_matches('/');
    let issuers = if path.is_empty() {
        vec![format!("{origin}{DEFAULT_WEB}"), origin.clone()]
    } else {
        vec![format!("{origin}{path}")]
    };
    Ok((origin, issuers))
}

/// Finds and validates the panel at `url`: its path-inserted authorization-server
/// metadata (whose `issuer` is the URL), the Bearer API it lists in `backroom_resources`, and
/// that API's protected-resource metadata.
pub fn discover(http: &Http, url: &str) -> Result<Panel, String> {
    let (origin, issuers) = issuers_of(url)?;
    let mut found = Err(NO_OAUTH.to_owned());
    for issuer in &issuers {
        found = authorization_server(http, &origin, issuer);
        if !matches!(&found, Err(error) if error == NO_OAUTH) {
            break;
        }
    }
    let (metadata, mut panel) = found?;
    let api = metadata["backroom_resources"]["api"]
        .as_str()
        .ok_or_else(|| NO_API.to_owned())?;
    same_origin(api, &origin, "backroom_resources.api")?;
    let resource = api.to_owned();
    let servers = protected_resource(http, &origin, &resource)?;
    if !servers.iter().any(|server| server == &panel.issuer) {
        return Err(format!(
            "the panel's `authorization_servers` don't include {}",
            panel.issuer
        ));
    }
    panel.resource = resource;
    Ok(panel)
}

/// Finds the panel a profile's `api_base` belongs to (logout): the API's
/// protected-resource metadata, which must name it exactly, then its same-origin issuer's
/// metadata.
pub fn discover_from_api(http: &Http, api_base: &str) -> Result<Panel, String> {
    let origin = origin_of(api_base)?;
    same_origin(api_base, &origin, "api_base")?;
    let resource = api_base.to_owned();
    let servers = protected_resource(http, &origin, &resource)?;
    let issuer = servers
        .iter()
        .find(|server| origin_of(server).ok().as_deref() == Some(origin.as_str()))
        .ok_or_else(|| format!("the panel's `authorization_servers` name no issuer on {origin}"))?;
    same_origin(issuer, &origin, "authorization_servers")?;
    let (_, mut panel) = authorization_server(http, &origin, issuer)?;
    panel.resource = resource;
    Ok(panel)
}

/// `len` random unreserved characters (rejection sampling keeps them uniform).
fn random_text(len: usize) -> Result<String, String> {
    let limit = u8::try_from(UNRESERVED.len() * 3).unwrap_or(u8::MAX);
    let mut text = String::with_capacity(len);
    while text.len() < len {
        let mut bytes = [0u8; 64];
        getrandom::fill(&mut bytes).map_err(|error| format!("no randomness available: {error}"))?;
        for byte in bytes {
            if byte < limit && text.len() < len {
                text.push(char::from(UNRESERVED[usize::from(byte) % UNRESERVED.len()]));
            }
        }
    }
    Ok(text)
}

/// `BASE64URL-NOPAD(SHA256(verifier))`.
fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Runs the browser login against the panel at `url`.
pub fn login(brand: &crate::Brand, url: &str, open: bool) -> Result<Login, String> {
    let http = http(brand)?;
    let panel = discover(&http, url)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| format!("can't listen on 127.0.0.1: {error}"))?;
    listener.set_nonblocking(true).map_err(|error| error.to_string())?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let verifier = random_text(64)?;
    let state = random_text(32)?;

    let mut authorize = Url::parse(&panel.authorization_endpoint).map_err(|error| error.to_string())?;
    authorize
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("code_challenge", &challenge(&verifier))
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("scope", "mode:standard")
        .append_pair("resource", &panel.resource);
    let authorize = authorize.to_string();
    eprintln!("Open this page to sign in and allow access:\n{authorize}");
    if open && !open_browser(&authorize) {
        eprintln!("(couldn't open a browser; open the page yourself)");
    }

    let code = wait(brand, &listener, &state, &panel.issuer)?;
    let response = http
        .post(&panel.token_endpoint)
        .header("accept", "application/json")
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", CLIENT_ID),
            ("resource", panel.resource.as_str()),
        ])
        .send()
        .map_err(|error| format!("couldn't reach the panel: {error}"))?;
    let status = response.status();
    let body: Value = response.json().unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(format!("the panel refused the sign-in: {}", oauth_error(&body, status)));
    }
    let token = body["access_token"]
        .as_str()
        .ok_or_else(|| "the panel's token response has no `access_token`".to_owned())?;
    Ok(Login {
        token: token.to_owned(),
        api_base: panel.resource,
    })
}

fn oauth_error(body: &Value, status: reqwest::StatusCode) -> String {
    match (body["error"].as_str(), body["error_description"].as_str()) {
        (Some(code), Some(description)) => format!("{description} ({code})"),
        (Some(code), None) => code.to_owned(),
        _ => status.to_string(),
    }
}

/// Revokes a browser login's token (RFC 7009) at the panel serving `api_base`. An error means the
/// token may still be active.
pub fn revoke(brand: &crate::Brand, api_base: &str, token: &str) -> Result<(), String> {
    let http = http(brand)?;
    let panel = discover_from_api(&http, api_base)?;
    let endpoint = panel
        .revocation_endpoint
        .ok_or_else(|| "the panel's metadata has no `revocation_endpoint`".to_owned())?;
    let response = http
        .post(&endpoint)
        .header("accept", "application/json")
        .form(&[("token", token), ("client_id", CLIENT_ID)])
        .send()
        .map_err(|error| format!("couldn't reach the panel: {error}"))?;
    let status = response.status();
    if status == reqwest::StatusCode::OK {
        return Ok(());
    }
    let body: Value = response.json().unwrap_or(Value::Null);
    Err(format!("the panel answered {}", oauth_error(&body, status)))
}

/// Opens `url` in the default browser, passing it as one argument and never through a shell.
fn open_browser(url: &str) -> bool {
    if origin_of(url).is_err() || url.chars().any(char::is_control) {
        return false;
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler").arg(url);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// Waits for the browser's redirect and returns the code.
fn wait(brand: &crate::Brand, listener: &TcpListener, state: &str, issuer: &str) -> Result<String, String> {
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => {
                // Each connection gets at most `READ_TIMEOUT` in all, and never past the deadline.
                let until = (Instant::now() + READ_TIMEOUT).min(deadline);
                if let Some(result) = answer(brand, stream, state, issuer, until) {
                    return result;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("the local listener failed: {error}")),
        }
    }
    Err(format!(
        "no answer from the browser within 5 minutes; run `{} login` again",
        brand.bin()
    ))
}

/// The request line's target, from at most `MAX_REQUEST` bytes of headers read before `until`.
fn read_target(stream: &mut TcpStream, until: Instant) -> Option<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
        let left = until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 || bytes.len() + read > MAX_REQUEST {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    let mut parts = text.lines().next()?.split(' ');
    let (method, target) = (parts.next()?, parts.next()?);
    (method == "GET").then(|| target.to_owned())
}

/// Answers one connection: `None` keeps waiting (anything but the callback with our `state`).
fn answer(
    brand: &crate::Brand,
    mut stream: TcpStream,
    state: &str,
    issuer: &str,
    until: Instant,
) -> Option<Result<String, String>> {
    let title = brand.shown_name();
    let configured = stream.set_nonblocking(false).is_ok();
    let target = configured.then(|| read_target(&mut stream, until)).flatten();
    // The answer is written within what is left of the connection's budget (at least a moment).
    let left = until
        .checked_duration_since(Instant::now())
        .unwrap_or_default()
        .max(Duration::from_millis(100));
    let _ = stream.set_write_timeout(Some(left));
    let callback = target
        .filter(|target| target == "/callback" || target.starts_with("/callback?"))
        .and_then(|target| Url::parse(&format!("http://127.0.0.1{target}")).ok());
    let Some(callback) = callback else {
        respond(&mut stream, title, "404 Not Found", "Not found.");
        return None;
    };
    let values = |name: &str| -> Vec<String> {
        callback
            .query_pairs()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .collect()
    };
    // Only this login's callback, with one `state`, is answered at all.
    if values("state") != [state] {
        respond(&mut stream, title, "404 Not Found", "Not found.");
        return None;
    }
    let result = callback_result(
        &values("iss"),
        &values("code"),
        &values("error"),
        &values("error_description"),
        issuer,
    );
    match &result {
        Ok(_) => respond(&mut stream, title, "200 OK", "Signed in. You can close this tab."),
        Err(message) => respond(
            &mut stream,
            title,
            "400 Bad Request",
            &format!("Sign-in failed: {message}"),
        ),
    }
    Some(result)
}

/// The code of a callback that carries one `iss` (the issuer) and exactly one of a nonempty
/// `code` or an `error`; anything else fails the login.
fn callback_result(
    iss: &[String],
    code: &[String],
    error: &[String],
    description: &[String],
    issuer: &str,
) -> Result<String, String> {
    if iss.len() > 1 || code.len() > 1 || error.len() > 1 || description.len() > 1 {
        return Err("the panel's answer repeats a parameter".to_owned());
    }
    // The issuer first (RFC 9207): an answer from elsewhere is never read as the panel's, even
    // a refusal.
    match iss {
        [] => return Err("the panel's answer has no `iss`".to_owned()),
        [iss] if iss != issuer => return Err(format!("the answer's `iss` ({iss}) isn't the panel ({issuer})")),
        _ => {}
    }
    if let [error] = error {
        if !code.is_empty() {
            return Err("the panel's answer carries both a code and an error".to_owned());
        }
        return Err(match description {
            [description] => format!("the panel refused the sign-in: {description} ({error})"),
            _ => format!("the panel refused the sign-in ({error})"),
        });
    }
    match code {
        [code] if !code.is_empty() => Ok(code.clone()),
        _ => Err("the panel's answer has no `code`".to_owned()),
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&#39;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// Writes the callback's page, titled with the CLI's name (HTML-escaped: a display name is text).
fn respond(stream: &mut TcpStream, title: &str, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{}</title><p style=\"font-family:system-ui;margin:3em\">{}</p>",
        escape(title),
        escape(text)
    );
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nreferrer-policy: no-referrer\r\ncache-control: no-store\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_matches_rfc_7636() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifiers_are_long_and_unreserved() {
        let verifier = random_text(64).unwrap();
        assert_eq!(verifier.len(), 64);
        assert!(verifier.bytes().all(|byte| UNRESERVED.contains(&byte)));
        assert_ne!(verifier, random_text(64).unwrap());
    }

    /// The inserted path is the URL's own, whatever spelling its origin has.
    #[test]
    fn well_known_paths_come_from_the_parsed_url() {
        assert_eq!(path_of("https://Panel.Example.com:443/support").unwrap(), "/support");
        assert_eq!(path_of("https://panel.example.com/").unwrap(), "");
        assert_eq!(path_of("https://panel.example.com").unwrap(), "");
        assert_eq!(path_of("http://localhost:8080/api/admin/v1/").unwrap(), "/api/admin/v1");
    }

    #[test]
    fn origins_need_https_or_this_computer() {
        assert_eq!(
            origin_of("https://Panel.Example.com:443/x").unwrap(),
            "https://panel.example.com"
        );
        assert_eq!(origin_of("http://127.0.0.1:8080/").unwrap(), "http://127.0.0.1:8080");
        assert_eq!(origin_of("http://localhost").unwrap(), "http://localhost");
        assert!(origin_of("http://[::1]:3000").is_ok());
        assert!(origin_of("http://panel.example.com").is_err());
        assert!(origin_of("ftp://127.0.0.1").is_err());
    }

    #[test]
    fn login_urls_name_their_issuer() {
        let (origin, issuers) = issuers_of("https://panel.example.com").unwrap();
        assert_eq!(origin, "https://panel.example.com");
        assert_eq!(
            issuers,
            ["https://panel.example.com/admin", "https://panel.example.com"]
        );
        let (_, issuers) = issuers_of("https://panel.example.com/support/").unwrap();
        assert_eq!(issuers, ["https://panel.example.com/support"]);
        assert!(issuers_of("https://panel.example.com/admin?x=1").is_err());
    }

    #[test]
    fn callbacks_must_be_unambiguous() {
        let one = |text: &str| vec![text.to_owned()];
        let issuer = "https://panel.example.com";
        let none: Vec<String> = Vec::new();
        assert_eq!(
            callback_result(&one(issuer), &one("c"), &none, &none, issuer),
            Ok("c".to_owned())
        );
        let twice = vec!["c".to_owned(), "d".to_owned()];
        assert!(callback_result(&one(issuer), &twice, &none, &none, issuer).is_err());
        let issuers = vec![issuer.to_owned(), "https://evil.example.com".to_owned()];
        assert!(callback_result(&issuers, &one("c"), &none, &none, issuer).is_err());
        assert!(callback_result(&one(issuer), &one(""), &none, &none, issuer).is_err());
        assert!(callback_result(&one(issuer), &one("c"), &one("access_denied"), &none, issuer).is_err());
        assert!(callback_result(&none, &one("c"), &none, &none, issuer).is_err());
        // A refusal without the panel's `iss` is an issuer failure, not the panel's refusal.
        let foreign = callback_result(&none, &none, &one("access_denied"), &none, issuer).unwrap_err();
        assert!(foreign.contains("`iss`"), "{foreign}");
    }

    #[test]
    fn errors_are_escaped() {
        assert_eq!(
            escape("<b>\"x\" & 'y'</b>"),
            "&lt;b&gt;&quot;x&quot; &amp; &#39;y&#39;&lt;/b&gt;"
        );
    }

    /// The page a browser sees after signing in, as `brand` titles it.
    fn callback_page(brand: &crate::Brand) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        respond(&mut server, brand.shown_name(), "200 OK", "Signed in.");
        drop(server);
        let mut page = String::new();
        client.read_to_string(&mut page).unwrap();
        page
    }

    #[test]
    fn the_callback_page_is_titled_with_the_cli_name_escaped() {
        assert!(callback_page(&crate::Brand::backroom()).contains("<title>backroom</title>"));
        let acme = crate::Brand::new("acme").display_name("<Acme & Co>");
        let page = callback_page(&acme);
        assert!(page.contains("<title>&lt;Acme &amp; Co&gt;</title>"), "{page}");
        assert!(!page.contains("backroom"), "{page}");
    }
}
