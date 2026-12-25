//! The token, registration and revocation endpoints at
//! `{web_path}/oauth/*`. No session, no CSRF, no cookie read; every answer carries the OAuth CORS
//! headers and `no-store`. Errors are RFC 6749 §5.2 `{error, error_description}`.

use laravel::http::{HeaderValue, IntoResponse, Request, Response, StatusCode, header};
use laravel::time::Timestamp;
use serde_json::{Value, json};

use super::clients::{self, AuthMethod, Client};
use super::flows::{self, Flow};
use super::metadata::with_cors;
use super::resource::{self, Kind};
use crate::PanelRuntime;
use crate::context::{ActorKind, BackroomError, Surface};

/// Parameters parsed raw (no trimming), each key with every value it was sent with.
#[derive(Debug, Default)]
pub(crate) struct Params(std::collections::BTreeMap<String, Vec<String>>);

impl Params {
    /// From an `application/x-www-form-urlencoded` string (a body or a query).
    pub(crate) fn parse(raw: &[u8]) -> Self {
        let mut map = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (key, value) in form_urlencoded::parse(raw) {
            map.entry(key.into_owned()).or_default().push(value.into_owned());
        }
        Self(map)
    }

    /// `key`'s one value: `Ok(None)` when absent, `Err` when sent more than once.
    pub(crate) fn one(&self, key: &str) -> Result<Option<&str>, ()> {
        match self.0.get(key).map(Vec::as_slice) {
            None | Some([]) => Ok(None),
            Some([value]) => Ok(Some(value)),
            Some(_) => Err(()),
        }
    }

    /// Whether any key was sent more than once.
    pub(crate) fn any_duplicate(&self) -> bool {
        self.0.values().any(|values| values.len() > 1)
    }
}

/// An OAuth error answer (RFC 6749 §5.2), never cached.
pub(crate) fn error(status: StatusCode, code: &str, description: &str) -> Response {
    let mut response = (
        status,
        laravel::http::Json(json!({ "error": code, "error_description": description })),
    )
        .into_response();
    no_store(&mut response);
    with_cors(response)
}

fn bad(code: &str, description: &str) -> Response {
    error(StatusCode::BAD_REQUEST, code, description)
}

/// `Cache-Control: no-store` and `Pragma: no-cache`.
pub(crate) fn no_store(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
}

/// A database failure as an OAuth answer: `503 temporarily_unavailable` when retrying may help,
/// otherwise `500 server_error` (logged; the body names nothing).
fn failed(error: &BackroomError) -> Response {
    match error {
        BackroomError::Busy => error_with_retry(),
        error => {
            tracing::error!(error = %error, "backroom: an OAuth endpoint failed");
            self::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "The server failed. Retry later.",
            )
        }
    }
}

fn error_with_retry() -> Response {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "temporarily_unavailable",
        "The server is busy. Retry.",
    )
}

/// The raw form body of a `POST` (never the middleware-rewritten input).
fn form(request: &Request) -> Params {
    Params::parse(request.content().map_or(&[][..], |body| &body[..]))
}

// --- Client authentication --------------------------------------------------------

/// The `Authorization: Basic` credentials, percent-decoded (RFC 6749 §2.3.1); `Err` when the
/// header is Basic but malformed.
fn basic(request: &Request) -> Result<Option<(String, String)>, ()> {
    use base64::Engine as _;
    let Some(value) = request.header(header::AUTHORIZATION) else {
        return Ok(None);
    };
    let Some((scheme, encoded)) = value.split_once(' ') else {
        // A bare `Basic` names the scheme without credentials: malformed, not absent.
        return if value.trim().eq_ignore_ascii_case("basic") {
            Err(())
        } else {
            Ok(None)
        };
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(None);
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| ())?;
    let decoded = String::from_utf8(decoded).map_err(|_| ())?;
    let (id, secret) = decoded.split_once(':').ok_or(())?;
    let decode = |part: &str| {
        form_urlencoded::parse(format!("v={part}").as_bytes())
            .next()
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default()
    };
    Ok(Some((decode(id), decode(secret))))
}

/// `401 invalid_client`, with `WWW-Authenticate: Basic` when Basic was used.
fn invalid_client(used_basic: bool) -> Response {
    let mut response = error(
        StatusCode::UNAUTHORIZED,
        "invalid_client",
        "Client authentication failed.",
    );
    if used_basic {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"backroom\""),
        );
    }
    response
}

/// Who the client is (shared with revocation): from Basic, or from the form, one way
/// per request; checked against its registered method and secret.
async fn authenticate_client(rt: &PanelRuntime, request: &Request, params: &Params) -> Result<Client, Response> {
    let mixed = || {
        bad(
            "invalid_request",
            "Send the client's credentials one way: Basic or the form.",
        )
    };
    let duplicate = || bad("invalid_request", "A parameter was sent more than once.");
    let form_id = params.one("client_id").map_err(|()| duplicate())?;
    let form_secret = params.one("client_secret").map_err(|()| duplicate())?;
    let basic = basic(request).map_err(|()| invalid_client(true))?;
    let used_basic = basic.is_some();
    let (id, secret) = match basic {
        Some((id, secret)) => {
            if form_secret.is_some() || form_id.is_some_and(|form_id| form_id != id) {
                return Err(mixed());
            }
            (id, Some(secret))
        }
        None => match form_id {
            Some(id) => (id.to_owned(), form_secret.map(str::to_owned)),
            None => return Err(invalid_client(false)),
        },
    };
    let client = match clients::find(rt.id(), &id).await {
        Ok(Some(client)) => client,
        Ok(None) => return Err(invalid_client(used_basic)),
        Err(error) => return Err(failed(&error)),
    };
    let proven = match (client.method, used_basic, secret.as_deref()) {
        (AuthMethod::None, false, None) => true,
        (AuthMethod::Post, false, Some(secret)) | (AuthMethod::Basic, true, Some(secret)) => {
            client.secret_matches(secret)
        }
        _ => false,
    };
    if !proven {
        return Err(invalid_client(used_basic));
    }
    Ok(client)
}

// --- The token endpoint ------------------------------------------------------------------

/// Whether `verifier` is an RFC 7636 code verifier: 43–128 of `[A-Za-z0-9-._~]`.
fn is_verifier(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

/// `BASE64URL-NOPAD(SHA256(verifier))`.
pub(crate) fn challenge_of(verifier: &str) -> String {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// How an exchange ended inside its transaction: every variant commits.
enum Exchange {
    Minted {
        raw: String,
        expires_in: i64,
        mode: crate::AccessMode,
    },
    Refused(&'static str, &'static str),
}

/// `POST {web_path}/oauth/token`.
pub(crate) async fn token(runtime: PanelRuntime, request: Request) -> Response {
    // Before the app resolves whose token this is: a token reads English.
    crate::i18n::speak("en");
    let Some(config) = runtime.oauth().cloned() else {
        return with_cors(StatusCode::NOT_FOUND.into_response());
    };
    let params = form(&request);
    let client = match authenticate_client(&runtime, &request, &params).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    if params.any_duplicate() {
        return bad("invalid_request", "A parameter was sent more than once.");
    }
    let get = |key: &str| params.one(key).ok().flatten();
    if get("grant_type") != Some("authorization_code") {
        return bad("unsupported_grant_type", "Only authorization_code is supported.");
    }
    let (Some(code), Some(verifier)) = (get("code"), get("code_verifier")) else {
        return bad("invalid_request", "code and code_verifier are required.");
    };
    if !is_verifier(verifier) {
        return bad("invalid_request", "code_verifier must be 43–128 unreserved characters.");
    }
    let Some(origin) = super::origin() else {
        return failed(&BackroomError::Internal("APP_URL no longer qualifies".into()));
    };
    // A sent resource is compared as its kind; one that names nothing here can't match.
    let resource = get("resource").map(|sent| resource::resolve(sent, &origin, &runtime));
    let trace_id = crate::http::trace_id(&request);
    let ask = Ask {
        client: &client,
        code_hash: clients::hash(code),
        verifier,
        redirect_uri: get("redirect_uri"),
        resource,
        config: &config,
        trace_id: &trace_id,
    };
    // The code's client, read before any lock: an exchange never locks another client's code
    // (that would take a client row and then a foreign code, against eviction's order). Read
    // outside the transaction, so MySQL's snapshot there still starts at the quota count.
    // Another panel's code is unknown here, and stays redeemable there.
    let owner = Flow::query()
        .filter(Flow::secret_hash.eq(&ask.code_hash) & Flow::kind.eq(flows::CODE) & Flow::panel.eq(runtime.id()))
        .first()
        .await;
    match owner {
        Ok(Some(row)) if row.client_id.as_deref() == Some(client.id.as_str()) => {}
        Ok(Some(_)) => {
            return bad(
                "invalid_grant",
                "The code doesn't match this client, redirect_uri or code_verifier.",
            );
        }
        Ok(None) => return bad("invalid_grant", "The code is unknown or expired."),
        Err(error) => return failed(&BackroomError::from_laravel(error)),
    }
    let outcome = crate::security::enforce::transaction(Some(None), async || exchange(&runtime, &ask).await).await;
    match outcome {
        Ok(Exchange::Minted { raw, expires_in, mode }) => {
            let mut response = laravel::http::Json(json!({
                "access_token": raw,
                "token_type": "Bearer",
                "expires_in": expires_in,
                "scope": format!("mode:{}", mode.as_str()),
            }))
            .into_response();
            no_store(&mut response);
            with_cors(response)
        }
        Ok(Exchange::Refused(code, description)) => bad(code, description),
        Err(error) => failed(&error),
    }
}

/// One exchange's inputs.
struct Ask<'a> {
    client: &'a Client,
    code_hash: String,
    verifier: &'a str,
    redirect_uri: Option<&'a str>,
    /// `None`: not sent; `Some(None)`: sent, naming no resource of this panel.
    resource: Option<Option<Kind>>,
    config: &'a super::OAuth,
    trace_id: &'a str,
}

/// Inside one transaction.
async fn exchange(rt: &PanelRuntime, ask: &Ask<'_>) -> crate::context::BackroomResult<Exchange> {
    use subtle::ConstantTimeEq;
    let invalid_grant = |description| Ok(Exchange::Refused("invalid_grant", description));
    // Locks in one order everywhere: a registered client's row, then its codes (issuance,
    // eviction and prune take the client first too, so none of them can deadlock with this).
    if !ask.client.builtin && clients::lock(rt.id(), &ask.client.id).await?.is_none() {
        return invalid_grant("The code is unknown or expired.");
    }
    // 3.1: lock and read the code row (on SQLite, a write first takes the writer lock).
    if crate::relations::plan::driver(None)? == laravel::db::Driver::Sqlite {
        laravel::db::table(flows::TABLE)
            .filter(
                laravel::db::col("secret_hash").eq(ask.code_hash.clone())
                    & laravel::db::col("panel").eq(rt.id().to_owned()),
            )
            .update(laravel::db::Values::new().set("consumed_at", laravel::db::col("consumed_at")))
            .await?;
    }
    let row = Flow::query()
        .filter(Flow::secret_hash.eq(&ask.code_hash) & Flow::kind.eq(flows::CODE) & Flow::panel.eq(rt.id()))
        .lock_for_update()
        .first()
        .await?;
    // The clock after the lock wait: a code that expired while this waited is expired.
    let now = crate::clock::timestamp();
    let Some(row) = row.filter(|row| row.expires_at > now) else {
        return invalid_grant("The code is unknown or expired.");
    };
    // 3.2: bindings, before anything is written.
    let challenge = challenge_of(ask.verifier);
    let stored_challenge = row.code_challenge.as_deref().unwrap_or_default();
    let pkce = challenge.len() == stored_challenge.len()
        && bool::from(challenge.as_bytes().ct_eq(stored_challenge.as_bytes()));
    if row.client_id.as_deref() != Some(ask.client.id.as_str())
        || ask
            .redirect_uri
            .is_some_and(|sent| row.redirect_uri.as_deref() != Some(sent))
        || !pkce
    {
        return invalid_grant("The code doesn't match this client, redirect_uri or code_verifier.");
    }
    let burn = async || -> crate::context::BackroomResult<()> {
        Flow::query()
            .filter(Flow::id.eq(&row.id) & Flow::panel.eq(&row.panel) & Flow::consumed_at.is_null())
            .update()
            .consumed_at(now)
            .await?;
        Ok(())
    };
    // 3.3: the resource, from a requester who proved possession.
    let stored_kind = row.resource.as_deref().and_then(Kind::parse);
    if let Some(sent) = ask.resource
        && sent != stored_kind
    {
        burn().await?;
        return Ok(Exchange::Refused(
            "invalid_target",
            "The resource doesn't match the code's.",
        ));
    }
    // 3.4: a replay by a fully bound requester revokes what the code minted.
    if row.consumed_at.is_some() {
        if let Some(token_id) = &row.token_id
            && crate::security::tokens::revoke_oauth(rt, ask.trace_id, token_id).await?
        {
            let ctx = rt.context(crate::approvals::system_actor(), Surface::Api, ask.trace_id);
            let entry = crate::audit::AuditEntry::new("oauth.code_replayed", crate::audit::Outcome::Denied)
                .record(token_id.clone())
                .on_behalf_of(row.owner_id.clone())
                .after(json!({ "oauth_client_id": ask.client.id }));
            crate::audit::record(&ctx, entry).await?;
        }
        return invalid_grant("The code was already used.");
    }
    // 3.5: consumed from here on, whatever follows.
    burn().await?;
    let (Some(owner_id), Some(kind)) = (row.owner_id.clone(), stored_kind) else {
        return invalid_grant("The code is unknown or expired.");
    };
    // 4.1–4.2: the person's lock, then the count (this transaction's first non-locking read).
    crate::security::tokens::lock_oauth_owner(rt.id(), &owner_id).await?;
    let held = crate::security::tokens::count_oauth(rt.id(), &owner_id).await?;
    if held >= u64::from(ask.config.max_per_user) {
        return invalid_grant("The person holds the most app connections allowed.");
    }
    // 4.3: the owner, live, still allowed.
    let Some(user_id) = crate::parse_human_actor_id(&owner_id) else {
        return invalid_grant("The person can no longer authorize this.");
    };
    let owner = match rt.resolve_human(user_id).await {
        Ok(owner) => owner,
        Err(BackroomError::Unauthenticated) => return invalid_grant("The person can no longer authorize this."),
        Err(error) => return Err(error),
    };
    if owner.kind != ActorKind::Human || owner.is_read_only() || !super::authorize::holds_roles(ask.config, &owner) {
        return invalid_grant("The person can no longer authorize this.");
    }
    // 4.4: the mint, from that actor.
    let mode = row
        .access_mode
        .as_deref()
        .and_then(crate::AccessMode::parse)
        .unwrap_or(crate::AccessMode::ReadOnly)
        .min(ask.config.max_mode);
    let ttl = row
        .ttl_seconds
        .and_then(|ttl| u64::try_from(ttl).ok())
        .unwrap_or(3600)
        .min(ask.config.max_ttl_seconds);
    let expires_at = now
        .checked_add(std::time::Duration::from_secs(ttl))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let roles = match &ask.config.roles {
        Some(allowed) => owner
            .roles
            .iter()
            .filter(|role| allowed.contains(role))
            .cloned()
            .collect(),
        None => owner.roles.clone(),
    };
    let ctx = rt.context(owner.clone(), Surface::Api, ask.trace_id);
    let mint = crate::security::tokens::OAuthMint {
        owner: &owner,
        label: ask.client.label(),
        name: row.label.clone().unwrap_or_else(|| ask.client.name.clone()),
        roles,
        mode,
        expires_at,
        client_id: &ask.client.id,
        resource: kind.as_str(),
    };
    let minted = match crate::security::tokens::mint_oauth(&ctx, mint).await {
        Ok(minted) => minted,
        Err(BackroomError::Conflict(_)) => {
            return invalid_grant("This app's identity is held by another principal.");
        }
        Err(error) => return Err(error),
    };
    Flow::query()
        .filter(Flow::id.eq(&row.id))
        .update()
        .token_id(Some(minted.token.id.clone()))
        .await?;
    if !ask.client.builtin {
        clients::StoredClient::query()
            .filter(clients::StoredClient::id.eq(&ask.client.id) & clients::StoredClient::panel.eq(rt.id()))
            .update()
            .last_used_at(Some(now))
            .await?;
    }
    Ok(Exchange::Minted {
        raw: minted.secret.expose().to_owned(),
        expires_in: i64::try_from(ttl).unwrap_or(i64::MAX),
        mode,
    })
}

// --- Revocation --------------------------------------------------------------------------

/// `POST {web_path}/oauth/revoke` (RFC 7009).
pub(crate) async fn revoke(runtime: PanelRuntime, request: Request) -> Response {
    if runtime.oauth().is_none() {
        return with_cors(StatusCode::NOT_FOUND.into_response());
    }
    let params = form(&request);
    let client = match authenticate_client(&runtime, &request, &params).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let Ok(Some(raw)) = params.one("token") else {
        return bad("invalid_request", "token is required, once.");
    };
    let trace_id = crate::http::trace_id(&request);
    let revoked = crate::security::enforce::transaction(Some(None), async || {
        let hash = crate::security::tokens::hash_token(raw);
        // Another panel's token is unknown here (a no-op `200`, RFC 7009).
        let Some(token) = crate::security::tokens::find_by_hash(runtime.id(), &hash).await? else {
            return Ok(());
        };
        if token.oauth_client_id.as_deref() == Some(client.id.as_str()) {
            crate::security::tokens::revoke_oauth(&runtime, &trace_id, &token.id).await?;
        }
        Ok(())
    })
    .await;
    match revoked {
        Ok(()) => {
            let mut response = StatusCode::OK.into_response();
            no_store(&mut response);
            with_cors(response)
        }
        Err(error) => failed(&error),
    }
}

// --- Registration ------------------------------------------------------------------------

/// The registration request body cap.
pub(crate) const REGISTRATION_BYTES: usize = 8 * 1024;

/// The token and revocation form cap: a policy, well above a long valid form (a 512-character
/// redirect URI of four-byte characters, percent-encoded, is 6 KiB of it).
pub(crate) const FORM_BYTES: usize = 16 * 1024;

/// An OAuth endpoint's body cap, answered as an OAuth error (with CORS and `no-store`) whether the
/// body declares its length or not.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OAuthCap(pub(crate) usize);

impl laravel::http::Middleware for OAuthCap {
    async fn handle(&self, request: Request, next: laravel::http::Next) -> laravel::Result<Response> {
        let refuse = || {
            error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "invalid_request",
                &format!("The request body is larger than {} KB.", self.0 / 1024),
            )
        };
        let declared = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
        // A form the method-spoofing middleware read before routing is already in memory.
        let read = request.content().map(|bytes| bytes.len());
        if declared.is_some_and(|length| length > self.0 as u64) || read.is_some_and(|length| length > self.0) {
            return Ok(refuse());
        }
        let stopped = crate::http::json_budget::Stopped::default();
        let cap = self.0;
        let request = Request::from_http(request.into_http().map(|body| {
            crate::http::json_budget::watch(
                laravel::axum::body::Body::new(http_body_util::Limited::new(body, cap)),
                &stopped,
            )
        }));
        let response = next.run(request).await;
        Ok(match stopped.why() {
            Some(crate::http::json_budget::Why::Bytes) => refuse(),
            _ => response,
        })
    }
}

/// What a valid registration asks for.
struct Registration {
    name: String,
    redirect_uris: Vec<String>,
    method: AuthMethod,
}

/// Reads a registration request (RFC 7591 §2); `Err` is the answer.
fn registration(body: &[u8], configured: &[String]) -> Result<Registration, Response> {
    let metadata = |description: &str| bad("invalid_client_metadata", description);
    let redirect = |description: &str| bad("invalid_redirect_uri", description);
    if body.len() > REGISTRATION_BYTES {
        return Err(metadata("The registration is larger than 8 KB."));
    }
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(body) else {
        return Err(metadata("The body must be a JSON object."));
    };
    let uris = match body.get("redirect_uris") {
        Some(Value::Array(uris)) if (1..=5).contains(&uris.len()) => uris,
        _ => return Err(redirect("redirect_uris must list 1–5 URIs.")),
    };
    let mut kept = Vec::new();
    for uri in uris {
        let Some(uri) = uri.as_str().filter(|uri| uri.chars().count() <= 512) else {
            return Err(redirect("Each redirect URI is a string of at most 512 characters."));
        };
        if super::redirect::registrable(uri, configured) && !kept.iter().any(|kept| kept == uri) {
            kept.push(uri.to_owned());
        }
    }
    if kept.is_empty() {
        return Err(redirect(
            "No redirect URI is allowed here: use a loopback URI, or one the panel configured.",
        ));
    }
    let name = match body.get("client_name") {
        None | Some(Value::Null) => "Unnamed app".to_owned(),
        Some(Value::String(name)) => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
                return Err(metadata(
                    "client_name must be 1–100 characters, without control characters.",
                ));
            }
            name.to_owned()
        }
        Some(_) => return Err(metadata("client_name must be a string.")),
    };
    let method = match body.get("token_endpoint_auth_method") {
        None | Some(Value::Null) => AuthMethod::None,
        Some(Value::String(method)) => AuthMethod::parse(method).ok_or_else(|| {
            metadata("token_endpoint_auth_method must be none, client_secret_post or client_secret_basic.")
        })?,
        Some(_) => return Err(metadata("token_endpoint_auth_method must be a string.")),
    };
    match body.get("grant_types") {
        None | Some(Value::Null) => {}
        Some(Value::Array(grants))
            if grants.iter().any(|grant| grant == "authorization_code")
                && grants
                    .iter()
                    .all(|grant| grant == "authorization_code" || grant == "refresh_token") => {}
        Some(_) => return Err(metadata("grant_types must hold authorization_code.")),
    }
    match body.get("response_types") {
        None | Some(Value::Null) => {}
        Some(Value::Array(types)) if types.len() == 1 && types[0] == "code" => {}
        Some(_) => return Err(metadata("response_types must be [\"code\"].")),
    }
    Ok(Registration {
        name,
        redirect_uris: kept,
        method,
    })
}

/// The quota names of registration admission.
const REGISTRATIONS: &str = "oauth_registrations";
const CLIENTS_LOCK: &str = "oauth_clients";

/// Counts one registration under `(panel, system, actor_id, oauth_registrations, hour)`; whether
/// it was below `limit`.
async fn admit(panel: &str, actor_id: &str, window: i64, limit: u32) -> crate::context::BackroomResult<bool> {
    use laravel::db::{col, values};
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: "system",
            actor_id: actor_id.to_owned(),
            name: REGISTRATIONS,
            window_start: window,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    let admitted = laravel::db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(panel.to_owned())
                & col("actor_kind").eq("system")
                & col("actor_id").eq(actor_id.to_owned())
                & col("name").eq(REGISTRATIONS)
                & col("window_start").eq(window)
                & col("count").lt(i64::from(limit)),
        )
        .update(values! { count: col("count") + 1 })
        .await?;
    Ok(admitted > 0)
}

/// `POST {web_path}/oauth/register` (RFC 7591).
pub(crate) async fn register(runtime: PanelRuntime, request: Request) -> Response {
    let Some(config) = runtime.oauth().cloned().filter(|config| config.registration) else {
        return with_cors(StatusCode::NOT_FOUND.into_response());
    };
    let wanted = match registration(
        request.content().map_or(&[][..], |body| &body[..]),
        &config.redirect_uris,
    ) {
        Ok(wanted) => wanted,
        Err(response) => return response,
    };
    let now = crate::clock::timestamp();
    let seconds = now.as_second();
    let window = seconds - seconds.rem_euclid(3600);
    let source = request.ip().to_string();
    // One IPv6 network holds more addresses than any limit, so it counts as one source.
    let network = request.ip_network();
    // Admission commits on its own: a refused or failed registration still counts.
    let admitted = crate::security::enforce::transaction(Some(None), async || {
        Ok(admit(
            runtime.id(),
            &format!("oauth:{network}"),
            window,
            config.registrations_per_source,
        )
        .await?
            && admit(runtime.id(), "oauth", window, config.registrations_per_hour).await?)
    })
    .await;
    match admitted {
        Ok(true) => {}
        Ok(false) => {
            let mut response = error(
                StatusCode::TOO_MANY_REQUESTS,
                "temporarily_unavailable",
                "Too many registrations. Retry later.",
            );
            let retry = (window + 3600 - seconds).max(1).to_string();
            if let Ok(value) = HeaderValue::from_str(&retry) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            return response;
        }
        Err(error) => return failed(&error),
    }
    let trace_id = crate::http::trace_id(&request);
    // At the cap, make room first: each candidate is weighed in its own transaction, which
    // holds one client's locks only and reads its codes after taking its row (so MySQL's
    // snapshot starts behind the lock). The registration below counts again under its lock.
    match clients::StoredClient::query()
        .filter(clients::StoredClient::panel.eq(runtime.id()))
        .count()
        .await
    {
        Ok(held) if held >= u64::from(config.max_clients) => {
            if let Err(error) = evict_one(runtime.id(), now).await {
                return failed(&error);
            }
        }
        Ok(_) => {}
        Err(error) => return failed(&BackroomError::from_laravel(error)),
    }
    let created = crate::security::enforce::transaction(Some(None), async || {
        store_client(&runtime, &config, &wanted, &source, now, &trace_id).await
    })
    .await;
    match created {
        Ok(Some((id, secret))) => {
            let mut body = json!({
                "client_id": id,
                "client_id_issued_at": now.as_second(),
                "client_name": wanted.name,
                "redirect_uris": wanted.redirect_uris,
                "token_endpoint_auth_method": wanted.method.as_str(),
                "grant_types": ["authorization_code"],
                "response_types": ["code"],
            });
            if let Some(secret) = secret {
                body["client_secret"] = json!(secret);
                body["client_secret_expires_at"] = json!(0);
            }
            let mut response = (StatusCode::CREATED, laravel::http::Json(body)).into_response();
            no_store(&mut response);
            with_cors(response)
        }
        Ok(None) => bad("invalid_client_metadata", "Registration is full. Retry later."),
        Err(error) => failed(&error),
    }
}

/// Stores a registered client under the registry's lock, evicting the oldest never-used client
/// with no unexpired code when the registry is full; `None` when nothing can be evicted. The
/// client's id and its secret (secret methods only).
async fn store_client(
    rt: &PanelRuntime,
    config: &super::OAuth,
    wanted: &Registration,
    source: &str,
    now: Timestamp,
    trace_id: &str,
) -> crate::context::BackroomResult<Option<(String, Option<String>)>> {
    use laravel::db::{col, values};
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: rt.id().to_owned(),
            actor_kind: "system",
            actor_id: "oauth",
            name: CLIENTS_LOCK,
            window_start: 0_i64,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    laravel::db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(rt.id().to_owned())
                & col("actor_kind").eq("system")
                & col("actor_id").eq("oauth")
                & col("name").eq(CLIENTS_LOCK)
                & col("window_start").eq(0_i64),
        )
        .update(values! { count: col("count") + 1 })
        .await?;
    let held = clients::StoredClient::query()
        .filter(clients::StoredClient::panel.eq(rt.id()))
        .count()
        .await?;
    if held >= u64::from(config.max_clients) {
        return Ok(None);
    }
    let id = format!("brc_{}", laravel::str::random(32));
    let secret = (wanted.method != AuthMethod::None).then(|| format!("brs_{}", laravel::str::random(48)));
    laravel::model::create!(clients::StoredClient {
        id: id.clone(),
        name: wanted.name.clone(),
        redirect_uris_json: serde_json::to_string(&wanted.redirect_uris).unwrap_or_else(|_| "[]".to_owned()),
        auth_method: wanted.method.as_str().to_owned(),
        secret_hash: secret.as_deref().map(clients::hash),
        source: Some(source.chars().take(64).collect::<String>()),
        created_at: now,
        last_used_at: None::<Timestamp>,
        panel: rt.id().to_owned(),
    })
    .await?;
    let hosts: Vec<String> = wanted
        .redirect_uris
        .iter()
        .map(|uri| super::redirect::display_host(uri))
        .collect();
    let ctx = rt.context(crate::approvals::system_actor(), Surface::Api, trace_id);
    let entry = crate::audit::AuditEntry::new("oauth.client_registered", crate::audit::Outcome::Ok)
        .record(id.clone())
        .title(Some(wanted.name.clone()))
        .after(json!({
            "name": wanted.name,
            "redirect_hosts": hosts,
            "token_endpoint_auth_method": wanted.method.as_str(),
        }));
    crate::audit::record(&ctx, entry).await?;
    Ok(Some((id, secret)))
}

/// Evicts the oldest never-used client older than an hour with no unexpired code,
/// re-checked under its row lock; whether one went. Candidates are paged, so clients holding
/// codes never hide an evictable one behind them.
async fn evict_one(panel: &str, now: Timestamp) -> crate::context::BackroomResult<bool> {
    const PAGE: u64 = 20;
    let hour_ago = now
        .checked_sub(std::time::Duration::from_secs(3600))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let mut skip = 0;
    loop {
        let candidates = clients::StoredClient::query()
            .filter(
                clients::StoredClient::panel.eq(panel)
                    & clients::StoredClient::last_used_at.is_null()
                    & clients::StoredClient::created_at.lt(hour_ago),
            )
            .order_by(clients::StoredClient::created_at.asc())
            .order_by(clients::StoredClient::id.asc())
            .offset(skip)
            .limit(PAGE)
            .get()
            .await?;
        let page = candidates.len() as u64;
        for candidate in candidates {
            let id = candidate.id;
            if crate::security::enforce::transaction(Some(None), async || evict(panel, &id).await).await? {
                return Ok(true);
            }
        }
        if page < PAGE {
            return Ok(false);
        }
        skip += PAGE;
    }
}

/// Evicts client `id` when, under its row lock, it is still never used and holds no live code.
/// Run as its own transaction: the lock is its first statement, so the code check (a plain read,
/// taking no gap locks) is its first consistent read and sees every code issued before the lock
/// (issuance takes the same row). Whether it went.
async fn evict(panel: &str, id: &str) -> crate::context::BackroomResult<bool> {
    let Some(locked) = clients::lock_stored(panel, id).await? else {
        return Ok(false);
    };
    if locked.last_used_at.is_some() || flows::client_has_live_code(panel, id).await? {
        return Ok(false);
    }
    let gone = clients::StoredClient::query()
        .filter(
            clients::StoredClient::id.eq(id)
                & clients::StoredClient::panel.eq(panel)
                & clients::StoredClient::last_used_at.is_null(),
        )
        .delete()
        .await?;
    if gone == 0 {
        return Ok(false);
    }
    Flow::query()
        .filter(Flow::panel.eq(panel) & Flow::client_id.eq(id))
        .delete()
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_keep_duplicates_and_raw_values() {
        let params = Params::parse(b"a=1&b=+x+&a=2&c=");
        assert_eq!(params.one("a"), Err(()));
        assert_eq!(params.one("b"), Ok(Some(" x ")));
        assert_eq!(params.one("c"), Ok(Some("")));
        assert_eq!(params.one("d"), Ok(None));
        assert!(params.any_duplicate());
    }

    #[test]
    fn verifiers_and_challenges_follow_rfc_7636() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert!(is_verifier(verifier));
        assert_eq!(challenge_of(verifier), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(!is_verifier("short"));
        assert!(!is_verifier(&"a".repeat(129)));
        assert!(!is_verifier(&format!("{}!", "a".repeat(43))));
    }

    #[test]
    fn registrations_keep_only_allowed_redirects() {
        let configured = vec!["https://claude.ai/api/mcp/auth_callback".to_owned()];
        let body = br#"{"redirect_uris":["http://127.0.0.1:3000/cb","https://evil.test/cb","https://claude.ai/api/mcp/auth_callback"],"client_name":"  App  "}"#;
        let Ok(wanted) = registration(body, &configured) else {
            panic!("a registration with allowed redirects is refused");
        };
        assert_eq!(wanted.name, "App");
        assert_eq!(wanted.method, AuthMethod::None);
        assert_eq!(
            wanted.redirect_uris,
            ["http://127.0.0.1:3000/cb", "https://claude.ai/api/mcp/auth_callback"]
        );
        assert!(registration(br#"{"redirect_uris":["https://evil.test/cb"]}"#, &configured).is_err());
        assert!(
            registration(
                br#"{"redirect_uris":["http://localhost/cb"],"token_endpoint_auth_method":"private_key_jwt"}"#,
                &configured
            )
            .is_err()
        );
        assert!(
            registration(
                br#"{"redirect_uris":["http://localhost/cb"],"grant_types":["authorization_code","refresh_token"]}"#,
                &configured
            )
            .is_ok()
        );
        assert!(
            registration(
                br#"{"redirect_uris":["http://localhost/cb"],"grant_types":["implicit"]}"#,
                &configured
            )
            .is_err()
        );
    }
}
