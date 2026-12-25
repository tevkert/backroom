//! discovery. Authorization-server metadata (RFC 8414), protected-resource metadata
//! (RFC 9728), the `WWW-Authenticate` challenge on `401`s, and the CORS the OAuth endpoints answer
//! with themselves (they live outside `api/*`, so the app's `HandleCors` leaves them alone).

use laravel::http::{HeaderValue, IntoResponse, Response, StatusCode, header};
use serde_json::{Map, Value, json};

use super::resource::Kind;
use crate::PanelRuntime;

/// Adds the challenge to a `401` from `mount` when the panel offers OAuth; anything else
/// passes through.
pub(crate) fn challenge(runtime: &PanelRuntime, mut response: Response, mount: Kind, token_sent: bool) -> Response {
    if response.status() != StatusCode::UNAUTHORIZED || runtime.oauth().is_none() {
        return response;
    }
    let Some(metadata) = super::origin().and_then(|origin| mount.metadata_url(runtime, &origin)) else {
        return response;
    };
    let mut value = format!("Bearer resource_metadata=\"{metadata}\", scope=\"mode:read_only\"");
    if token_sent {
        value.push_str(", error=\"invalid_token\"");
    }
    if let Ok(value) = HeaderValue::from_str(&value) {
        response.headers_mut().insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// The CORS headers every OAuth endpoint and metadata document answers with: any origin,
/// never credentials.
pub(crate) fn with_cors(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, mcp-protocol-version"),
    );
    headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    response
}

/// `OPTIONS` on an OAuth endpoint or document: the preflight answer.
pub(crate) async fn preflight() -> Response {
    with_cors(StatusCode::NO_CONTENT.into_response())
}

/// A public JSON document (`Cache-Control: public, max-age=300`) with CORS.
fn document(body: &Value) -> Response {
    with_cors(
        (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ],
            body.to_string(),
        )
            .into_response(),
    )
}

fn not_found() -> Response {
    with_cors(StatusCode::NOT_FOUND.into_response())
}

/// `GET /.well-known/oauth-authorization-server{web_path}` (path inserted, the
/// root document only for a lone panel at `/`). Fields with no value are left out, never `null`:
/// strict client schemas reject a `null`.
pub(crate) async fn authorization_server(runtime: PanelRuntime) -> Response {
    let (Some(config), Some(origin), Some(issuer), Some(web)) =
        (runtime.oauth(), super::origin(), runtime.issuer(), runtime.web_path())
    else {
        return not_found();
    };
    let web = crate::http::join_path(web, "");
    let methods = json!(["none", "client_secret_post", "client_secret_basic"]);
    let mut body = Map::new();
    body.insert("issuer".into(), json!(issuer));
    body.insert(
        "authorization_endpoint".into(),
        json!(format!("{origin}{web}/authorize")),
    );
    body.insert("token_endpoint".into(), json!(format!("{origin}{web}/oauth/token")));
    if config.registration {
        body.insert(
            "registration_endpoint".into(),
            json!(format!("{origin}{web}/oauth/register")),
        );
    }
    body.insert(
        "revocation_endpoint".into(),
        json!(format!("{origin}{web}/oauth/revoke")),
    );
    body.insert("response_types_supported".into(), json!(["code"]));
    body.insert("grant_types_supported".into(), json!(["authorization_code"]));
    body.insert("code_challenge_methods_supported".into(), json!(["S256"]));
    body.insert("token_endpoint_auth_methods_supported".into(), methods.clone());
    body.insert("revocation_endpoint_auth_methods_supported".into(), methods);
    body.insert("scopes_supported".into(), json!(config.scopes()));
    body.insert("authorization_response_iss_parameter_supported".into(), json!(true));
    // The panel's mounted resources, so a client of one panel finds its own.
    let resources: Map<String, Value> = [("api", Kind::Api), ("mcp", Kind::Mcp)]
        .into_iter()
        .filter_map(|(name, kind)| kind.url(&runtime, &origin).map(|url| (name.to_owned(), json!(url))))
        .collect();
    body.insert("backroom_resources".into(), Value::Object(resources));
    document(&Value::Object(body))
}

/// `GET /.well-known/oauth-protected-resource{mcp path}`.
pub(crate) async fn mcp_resource(runtime: PanelRuntime) -> Response {
    protected_resource(&runtime, Kind::Mcp)
}

/// `GET /.well-known/oauth-protected-resource{api path}`.
pub(crate) async fn api_resource(runtime: PanelRuntime) -> Response {
    protected_resource(&runtime, Kind::Api)
}

fn protected_resource(runtime: &PanelRuntime, kind: Kind) -> Response {
    let (Some(config), Some(origin), Some(issuer)) = (runtime.oauth(), super::origin(), runtime.issuer()) else {
        return not_found();
    };
    let Some(resource) = kind.url(runtime, &origin) else {
        return not_found();
    };
    document(&json!({
        "resource": resource,
        "authorization_servers": [issuer],
        "bearer_methods_supported": ["header"],
        "scopes_supported": config.scopes(),
        "resource_name": runtime.brand(),
    }))
}
