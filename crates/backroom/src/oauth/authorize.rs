//! The consent API behind the SPA's `{web_path}/authorize` page, in the session group.
//! `GET {web_path}/api/v2/oauth/authorize?<query>` validates the request and describes it;
//! `POST` with the same query decides it. Both parse the **raw** query (duplicates refused, values
//! untrimmed), and every redirect is built here, never by the page.

use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use serde_json::{Value, json};

use super::clients::{self, Client};
use super::endpoints::{Params, no_store};
use super::flows::{self, Flow};
use super::redirect;
use super::resource::{self, Kind};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, TracedError};
use crate::i18n::msg;
use crate::{AccessMode, PanelRuntime};

/// How long a code lives.
const CODE_SECONDS: u64 = 120;
/// Codes one person may issue an hour.
const CODES_PER_HOUR: i64 = 20;
/// The quota name of the code rate.
const CODES_QUOTA: &str = "oauth_codes";
/// The default lifetime offered: 30 days, or less when the panel caps it lower.
const DEFAULT_TTL_SECONDS: u64 = 30 * 86_400;

/// Whether `actor` holds one of the configured `roles` (any actor when none are configured).
pub(crate) fn holds_roles(config: &super::OAuth, actor: &Actor) -> bool {
    config.roles.as_ref().is_none_or(|roles| actor.has_any_role(roles))
}

/// `oauth_policy`, the per-person limit aside: a person in their own verified session, not
/// read-only, holding one of `roles` when configured. Not impersonating comes first.
fn policy(config: &super::OAuth, ctx: &AdminContext) -> Result<(), BackroomError> {
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Never)?;
    if !ctx.in_verified_session() {
        return Err(BackroomError::Forbidden(msg!("refusal.oauth_not_allowed")));
    }
    if ctx.actor.is_read_only() {
        return Err(BackroomError::Forbidden(msg!("refusal.read_only")));
    }
    if !holds_roles(config, &ctx.actor) {
        return Err(BackroomError::Forbidden(msg!("refusal.oauth_not_allowed")));
    }
    Ok(())
}

/// The manifest's `actor.oauth`: OAuth is on and the policy passes, the limit aside.
pub(crate) fn allowed(rt: &PanelRuntime, ctx: &AdminContext) -> bool {
    rt.oauth().is_some_and(|config| policy(config, ctx).is_ok())
}

/// A request that passed the query checks.
struct Valid {
    client: Client,
    redirect_uri: String,
    state: Option<String>,
    challenge: String,
    kind: Kind,
    requested_mode: AccessMode,
    /// The panel's issuer, sent back as `iss`.
    issuer: String,
}

impl Valid {
    /// The redirect carrying `params`, then `state` (when sent) and `iss`.
    fn redirect(&self, params: &[(&str, &str)]) -> String {
        redirect_to(&self.redirect_uri, params, self.state.as_deref(), &self.issuer)
    }

    /// The `access_denied` redirect.
    fn denied(&self) -> String {
        self.redirect(&[
            ("error", "access_denied"),
            ("error_description", "The person denied the request."),
        ])
    }
}

fn redirect_to(redirect_uri: &str, params: &[(&str, &str)], state: Option<&str>, issuer: &str) -> String {
    let mut all: Vec<(&str, &str)> = params.to_vec();
    if let Some(state) = state {
        all.push(("state", state));
    }
    all.push(("iss", issuer));
    redirect::with_params(redirect_uri, &all)
}

/// A JSON answer that is never cached.
fn answer(status: StatusCode, body: &impl serde::Serialize) -> Response {
    let mut response = (status, Json(body)).into_response();
    no_store(&mut response);
    response
}

/// `200 {redirect}`: the page follows it.
fn follow(redirect: String) -> Response {
    answer(StatusCode::OK, &crate::wire::session::OAuthRedirect { redirect })
}

/// `400`, never a redirect.
fn bad_request(code: &str, message: crate::i18n::Text, trace_id: &str) -> Response {
    use crate::wire::errors::{OAuthBadRequest, OAuthBadRequestDetail};
    let key = message.key();
    let error = OAuthBadRequestDetail {
        code: code.to_owned(),
        message: message.english().to_owned(),
        trace_id: trace_id.to_owned(),
        key: key.map(|key| key.key),
        params: key.map(|key| key.params.clone()),
    };
    answer(StatusCode::BAD_REQUEST, &OAuthBadRequest { error })
}

/// Whether `challenge` is an S256 challenge: 43 base64url characters.
fn is_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// The mode `scope` preselects: its one `mode:<mode>` token when that names a mode, capped at
/// `max_mode`; otherwise `Standard` (capped). Tokens are counted before they are read, so a name
/// nobody knows beside `mode:full` still leaves it unclear what was asked for.
fn requested_mode(scope: Option<&str>, max_mode: AccessMode) -> AccessMode {
    let mut named = scope
        .unwrap_or_default()
        .split(' ')
        .filter_map(|token| token.strip_prefix("mode:"));
    match (named.next(), named.next()) {
        (Some(one), None) => AccessMode::parse(one),
        _ => None,
    }
    .unwrap_or(AccessMode::Standard)
    .min(max_mode)
}

/// The query checks on the raw query: the client and its redirect.
async fn validate(
    rt: &PanelRuntime,
    config: &super::OAuth,
    request: &Request,
    trace_id: &str,
) -> Result<Valid, Response> {
    let params = Params::parse(request.uri().query().unwrap_or_default().as_bytes());
    let invalid_client = || bad_request("oauth_invalid_client", msg!("refusal.oauth_invalid_client"), trace_id);
    let Ok(Some(client_id)) = params.one("client_id") else {
        return Err(invalid_client());
    };
    let client = match clients::find(rt.id(), client_id).await {
        Ok(Some(client)) => client,
        Ok(None) => return Err(invalid_client()),
        Err(error) => {
            return Err(TracedError {
                error,
                trace_id: trace_id.to_owned(),
            }
            .into_response());
        }
    };
    let Ok(Some(redirect_uri)) = params.one("redirect_uri") else {
        return Err(bad_request(
            "oauth_invalid_redirect",
            msg!("refusal.oauth_invalid_redirect"),
            trace_id,
        ));
    };
    if !client.allows_redirect(redirect_uri, &config.redirect_uris) {
        return Err(bad_request(
            "oauth_invalid_redirect",
            msg!("refusal.oauth_invalid_redirect"),
            trace_id,
        ));
    }
    let (Some(origin), Some(issuer)) = (super::origin(), rt.issuer()) else {
        return Err(TracedError {
            error: BackroomError::Internal("APP_URL no longer qualifies".into()),
            trace_id: trace_id.to_owned(),
        }
        .into_response());
    };
    // Past those checks, everything else answers through the redirect.
    let state = params
        .one("state")
        .ok()
        .flatten()
        .filter(|state| state.chars().count() <= 512);
    let fail = |code: &str, description: &str| {
        Err(follow(redirect_to(
            redirect_uri,
            &[("error", code), ("error_description", description)],
            state,
            &issuer,
        )))
    };
    if params.any_duplicate() {
        return fail("invalid_request", "A parameter was sent more than once.");
    }
    let get = |key: &str| params.one(key).ok().flatten();
    if get("response_type") != Some("code") {
        return fail("unsupported_response_type", "Only response_type=code is supported.");
    }
    let Some(challenge) = get("code_challenge").filter(|challenge| is_challenge(challenge)) else {
        return fail("invalid_request", "A PKCE code_challenge (S256) is required.");
    };
    if get("code_challenge_method") != Some("S256") {
        return fail("invalid_request", "code_challenge_method must be S256.");
    }
    if get("state").is_some() && state.is_none() {
        return fail("invalid_request", "state is longer than 512 characters.");
    }
    let kind = match get("resource") {
        Some(sent) => resource::resolve(sent, &origin, rt),
        None if client.builtin => Some(Kind::Api).filter(|kind| kind.mounted(rt)),
        None => Some(Kind::Mcp).filter(|kind| kind.mounted(rt)),
    };
    let Some(kind) = kind else {
        return fail("invalid_target", "The resource isn't served here.");
    };
    Ok(Valid {
        requested_mode: requested_mode(get("scope"), config.max_mode),
        state: state.map(str::to_owned),
        challenge: challenge.to_owned(),
        redirect_uri: redirect_uri.to_owned(),
        client,
        kind,
        issuer,
    })
}

impl Valid {
    /// This request with the built-in client's name in the viewer's language, as the page shows
    /// it and the defaulted token name, the minted token's title and a refusal's audit title keep it.
    fn localized(self, ctx: &AdminContext) -> Self {
        Self {
            client: self.client.localized(ctx),
            ..self
        }
    }
}

/// The refusal, with the `access_denied` redirect the page's Cancel follows.
fn refused(error: BackroomError, valid: &Valid, trace_id: &str) -> Response {
    let body = crate::wire::errors::OAuthRefusal {
        error: error.detail(Some(trace_id)),
        cancel_redirect: valid.denied(),
    };
    answer(error.status(), &body)
}

fn traced(error: BackroomError, trace_id: &str) -> Response {
    TracedError {
        error,
        trace_id: trace_id.to_owned(),
    }
    .into_response()
}

/// `GET {web_path}/api/v2/oauth/authorize`.
pub(crate) async fn show(runtime: PanelRuntime, request: Request) -> Response {
    let ctx = match crate::http::context(&request) {
        Ok(ctx) => ctx,
        Err(error) => return error.into_response(),
    };
    let trace_id = ctx.trace_id.clone();
    let Some(config) = runtime.oauth() else {
        return traced(BackroomError::NotFound, &trace_id);
    };
    let valid = match validate(&runtime, config, &request, &trace_id).await {
        Ok(valid) => valid.localized(&ctx),
        Err(response) => return response,
    };
    if let Err(error) = policy(config, &ctx) {
        return refused(error, &valid, &trace_id);
    }
    let active = match crate::security::tokens::count_oauth(ctx.panel(), &ctx.actor.id).await {
        Ok(active) => active,
        Err(error) => return traced(error, &trace_id),
    };
    let max_ttl = config.max_ttl_seconds;
    use crate::wire::session::{OAuthClient, OAuthClientKind, OAuthConsent, OAuthResource};
    let consent = OAuthConsent {
        client: OAuthClient {
            id: valid.client.id.clone(),
            name: valid.client.name.clone(),
            kind: if valid.client.builtin {
                OAuthClientKind::Cli
            } else {
                OAuthClientKind::Registered
            },
        },
        redirect_host: redirect::display_host(&valid.redirect_uri),
        loopback: redirect::is_loopback_redirect(&valid.redirect_uri),
        resource_kind: match valid.kind {
            Kind::Mcp => OAuthResource::Mcp,
            Kind::Api => OAuthResource::Api,
        },
        requested_mode: valid.requested_mode,
        max_mode: config.max_mode,
        modes: config.modes(),
        max_ttl_seconds: max_ttl,
        default_ttl_seconds: DEFAULT_TTL_SECONDS.min(max_ttl),
        active_count: active,
        max_per_user: config.max_per_user,
        brand: runtime.brand().to_owned(),
        cancel_redirect: valid.denied(),
    };
    answer(StatusCode::OK, &consent)
}

/// What Allow asks for, settled.
struct Choice {
    mode: AccessMode,
    ttl_seconds: u64,
    name: String,
}

/// The body's fields (`422` when out of range), defaulted from the request.
fn choice(
    body: &serde_json::Map<String, Value>,
    config: &super::OAuth,
    valid: &Valid,
) -> Result<Choice, BackroomError> {
    let mode = match body.get("access_mode") {
        None | Some(Value::Null) => valid.requested_mode,
        Some(Value::String(mode)) => match AccessMode::parse(mode) {
            Some(mode) if mode <= config.max_mode => mode,
            _ => {
                return Err(BackroomError::invalid_field(
                    "access_mode",
                    msg!("rule.token_mode_cap", mode = config.max_mode.as_str()),
                ));
            }
        },
        Some(_) => {
            return Err(BackroomError::invalid_field(
                "access_mode",
                msg!("rule.token_mode_cap", mode = config.max_mode.as_str()),
            ));
        }
    };
    let ttl_seconds = match body.get("ttl_seconds") {
        None | Some(Value::Null) => DEFAULT_TTL_SECONDS.min(config.max_ttl_seconds),
        Some(value) => match value.as_u64() {
            Some(ttl) if (3600..=config.max_ttl_seconds).contains(&ttl) => ttl,
            _ => {
                return Err(BackroomError::invalid_field(
                    "ttl_seconds",
                    msg!("rule.oauth_ttl", days = config.max_ttl_seconds.div_ceil(86_400)),
                ));
            }
        },
    };
    let name = match body.get("name") {
        None | Some(Value::Null) => valid.client.name.chars().take(100).collect(),
        Some(Value::String(name)) => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
                return Err(BackroomError::invalid_field("name", msg!("rule.oauth_name")));
            }
            name.to_owned()
        }
        Some(_) => return Err(BackroomError::invalid_field("name", msg!("rule.oauth_name"))),
    };
    Ok(Choice {
        mode,
        ttl_seconds,
        name,
    })
}

/// `POST {web_path}/api/v2/oauth/authorize`.
pub(crate) async fn decide(runtime: PanelRuntime, request: Request) -> Response {
    let ctx = match crate::http::context(&request) {
        Ok(ctx) => ctx,
        Err(error) => return error.into_response(),
    };
    let trace_id = ctx.trace_id.clone();
    let Some(config) = runtime.oauth() else {
        return traced(BackroomError::NotFound, &trace_id);
    };
    let valid = match validate(&runtime, config, &request, &trace_id).await {
        Ok(valid) => valid.localized(&ctx),
        Err(response) => return response,
    };
    let body = match crate::http::api::json_object(&request) {
        Ok(body) => body,
        Err(error) => return traced(error, &trace_id),
    };
    let host = redirect::display_host(&valid.redirect_uri);
    match body.get("decision").and_then(Value::as_str) {
        Some("deny") => {
            // Any authenticated session may say no (impersonating included).
            let entry = crate::audit::AuditEntry::new("oauth.denied", crate::audit::Outcome::Denied)
                .record(valid.client.id.clone())
                .title(Some(valid.client.name.clone()))
                .after(json!({ "oauth_client_id": valid.client.id, "redirect_host": host }));
            if let Err(error) = crate::audit::record(&ctx, entry).await {
                return traced(error, &trace_id);
            }
            follow(valid.denied())
        }
        Some("allow") => allow(config, &ctx, &valid, &body, &host).await,
        _ => traced(
            BackroomError::invalid_field("decision", msg!("rule.oauth_decision")),
            &trace_id,
        ),
    }
}

/// Allow: the policy, the limit, the fields, the code rate, then the code.
async fn allow(
    config: &super::OAuth,
    ctx: &AdminContext,
    valid: &Valid,
    body: &serde_json::Map<String, Value>,
    host: &str,
) -> Response {
    let trace_id = ctx.trace_id.as_str();
    if let Err(error) = policy(config, ctx) {
        return refused(error, valid, trace_id);
    }
    match crate::security::tokens::count_oauth(ctx.panel(), &ctx.actor.id).await {
        Ok(active) if active >= u64::from(config.max_per_user) => {
            let error = BackroomError::Forbidden(msg!("refusal.oauth_limit", max = config.max_per_user));
            return refused(error, valid, trace_id);
        }
        Ok(_) => {}
        Err(error) => return traced(error, trace_id),
    }
    let choice = match choice(body, config, valid) {
        Ok(choice) => choice,
        Err(error) => return traced(error, trace_id),
    };
    let code = laravel::str::random(48);
    let issued =
        crate::security::enforce::transaction(Some(None), async || issue(ctx, valid, &choice, &code, host).await).await;
    match issued {
        Ok(true) => follow(valid.redirect(&[("code", &code)])),
        Ok(false) => bad_request("oauth_invalid_client", msg!("refusal.oauth_invalid_client"), trace_id),
        Err(error) => traced(error, trace_id),
    }
}

/// Counts one code against the person's hourly rate (`429` over it), locks a registered client's
/// row (eviction takes it too), stores the code and records `oauth.authorized`. `false`
/// when the client was evicted meanwhile.
async fn issue(
    ctx: &AdminContext,
    valid: &Valid,
    choice: &Choice,
    code: &str,
    host: &str,
) -> crate::context::BackroomResult<bool> {
    use laravel::db::{col, values};
    let now = crate::clock::timestamp();
    let seconds = now.as_second();
    let window = seconds - seconds.rem_euclid(3600);
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: ctx.panel().to_owned(),
            actor_kind: ActorKind::Human.as_str(),
            actor_id: ctx.actor.id.clone(),
            name: CODES_QUOTA,
            window_start: window,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    let admitted = laravel::db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(ctx.panel().to_owned())
                & col("actor_kind").eq(ActorKind::Human.as_str())
                & col("actor_id").eq(ctx.actor.id.clone())
                & col("name").eq(CODES_QUOTA)
                & col("window_start").eq(window)
                & col("count").lt(CODES_PER_HOUR),
        )
        .update(values! { count: col("count") + 1 })
        .await?;
    if admitted == 0 {
        return Err(BackroomError::RateLimited);
    }
    if !valid.client.builtin && clients::lock(ctx.panel(), &valid.client.id).await?.is_none() {
        return Ok(false);
    }
    let expires_at = now
        .checked_add(std::time::Duration::from_secs(CODE_SECONDS))
        .map_err(|error| BackroomError::Internal(error.to_string()))?;
    laravel::model::create!(Flow {
        id: laravel::str::uuid7().to_string(),
        kind: flows::CODE.to_owned(),
        secret_hash: clients::hash(code),
        client_id: Some(valid.client.id.clone()),
        redirect_uri: Some(valid.redirect_uri.clone()),
        code_challenge: Some(valid.challenge.clone()),
        resource: Some(valid.kind.as_str().to_owned()),
        owner_id: Some(ctx.actor.id.clone()),
        access_mode: Some(choice.mode.as_str().to_owned()),
        ttl_seconds: Some(i64::try_from(choice.ttl_seconds).unwrap_or(i64::MAX)),
        label: Some(choice.name.clone()),
        token_id: None::<String>,
        target_json: None::<String>,
        expires_at,
        consumed_at: None::<laravel::time::Timestamp>,
        created_at: now,
        panel: ctx.panel().to_owned(),
    })
    .await?;
    let entry = crate::audit::AuditEntry::new("oauth.authorized", crate::audit::Outcome::Ok)
        .record(valid.client.id.clone())
        .title(Some(choice.name.clone()))
        .after(json!({
            "oauth_client_id": valid.client.id,
            "access_mode": choice.mode,
            "ttl_seconds": choice.ttl_seconds,
            "resource": valid.kind.as_str(),
            "redirect_host": host,
        }));
    crate::audit::record(ctx, entry).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_mode_token_preselects() {
        let max = AccessMode::Full;
        assert_eq!(requested_mode(Some("mode:read_only"), max), AccessMode::ReadOnly);
        assert_eq!(requested_mode(Some("openid mode:standard"), max), AccessMode::Standard);
        assert_eq!(requested_mode(Some("mode:full"), max), AccessMode::Full);
        assert_eq!(
            requested_mode(Some("mode:full"), AccessMode::Standard),
            AccessMode::Standard
        );
        for unclear in [
            "mode:read_only mode:full",
            "mode:auto mode:full",
            "mode:full mode:full",
            "mode:auto",
            "mode:",
        ] {
            assert_eq!(requested_mode(Some(unclear), max), AccessMode::Standard, "{unclear}");
        }
        assert_eq!(requested_mode(None, max), AccessMode::Standard);
        assert_eq!(requested_mode(None, AccessMode::ReadOnly), AccessMode::ReadOnly);
    }

    #[test]
    fn challenges_are_43_base64url_characters() {
        assert!(is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-c"));
        assert!(!is_challenge("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw+cM"));
    }
}
