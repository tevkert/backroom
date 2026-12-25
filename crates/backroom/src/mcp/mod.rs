//! The MCP server: `rmcp` stateless Streamable HTTP, mounted Bearer-only at `/api/admin/mcp`.
//!
//! `rmcp` runs handlers in `tokio::spawn`ed tasks, which drop Laravel's task-local context. The
//! route handler therefore captures `laravel::context::Context::current()` and the verified
//! [`AdminContext`] into the request's extensions; `rmcp` hands the request `Parts` to the
//! handler, which re-enters the context with `Context::scope` before touching the database.

pub mod handler;

use std::sync::Arc;

use laravel::axum::extract::Request as HttpRequest;
use laravel::context::Context;
use laravel::http::{HeaderMap, IntoResponse, Method, Next, Request, Response, middleware};
use laravel::routing::Router;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tower::ServiceExt;

use crate::context::{AdminContext, BackroomError, Surface};
use crate::http::json_budget;
use crate::i18n::msg;
use crate::tools::Asked;

/// What the route handler passes to the `rmcp` handler through the request extensions.
#[derive(Clone)]
pub(crate) struct McpBridge {
    pub(crate) laravel: Context,
    pub(crate) admin: AdminContext,
    /// The narrowing the request's headers ask for.
    pub(crate) asked: Asked,
    /// The test's file points and upload probe, for the spawned handler.
    #[cfg(feature = "testing")]
    pub(crate) files: crate::testing::FileScopes,
    /// A test's explanation counter, for the spawned handler.
    #[cfg(feature = "testing")]
    pub(crate) checks: crate::testing::CheckScope,
}

/// Registers the Bearer-only MCP endpoint at `path` (in the `api` group), with `limit` on its body
/// (`body_limit` of the panel's `mcp_inline`).
pub fn register_mcp_routes(route: &mut Router, path: &str, limit: laravel::http::middleware::LimitBody) {
    // `no_store` wraps the Bearer check, so its refusals (`401`) are no-store too.
    route.middleware(no_store).group(|route| {
        route
            .on(&[Method::GET, Method::POST, Method::DELETE], path, serve)
            .middleware(crate::http::authenticate_mcp)
            .middleware(limit);
    });
}

/// `Cache-Control: private, no-store` on every reply of the MCP route, authentication failures
/// included.
#[middleware]
async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// Bridges one HTTP request into `rmcp`; every reply is `Cache-Control: private, no-store`.
pub async fn serve(request: HttpRequest) -> Response {
    let mut response = bridge(request).await;
    // Any reply may carry a secret (a reveal) or records: nothing may keep it.
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

async fn bridge(request: HttpRequest) -> Response {
    let Some(mut admin) = request.extensions().get::<AdminContext>().cloned() else {
        return BackroomError::Unauthenticated.into_response();
    };
    let Some(laravel) = Context::current() else {
        return BackroomError::Internal("no application context".into()).into_response();
    };
    admin.surface = Surface::Mcp;
    let asked = match asked(request.headers()) {
        Ok(asked) => asked,
        Err(error) => return crate::http::api::traced(&admin)(error).into_response(),
    };
    let inline = mcp_inline(&admin).await;
    // The route's byte cap fails a body sent without a length while the transport reads it, and
    // the transport answers any body error `500`: watch for that cap, to answer the `413` it is.
    // A body a global middleware already read past the value budget fails when first read.
    let stopped = request
        .extensions()
        .get::<json_budget::Stopped>()
        .cloned()
        .unwrap_or_default();
    let mut request = match request.extensions().get::<json_budget::RefuseOnRead>().cloned() {
        Some(json_budget::RefuseOnRead(refused)) => request.map(|_| json_budget::refusing_body(&refused)),
        None => request.map(|body| json_budget::watch(body, &stopped)),
    };
    request.extensions_mut().insert(McpBridge {
        laravel,
        admin,
        asked,
        #[cfg(feature = "testing")]
        files: crate::testing::capture_file_scopes(),
        #[cfg(feature = "testing")]
        checks: crate::testing::capture_check_scope(),
    });
    let service = StreamableHttpService::new(
        || Ok(handler::BackroomMcp),
        Arc::new(NeverSessionManager::default()),
        config(&laravel::config().app.url, inline),
    );
    let response = match service.oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    };
    match stopped.why() {
        Some(json_budget::Why::Bytes) => json_budget::mcp_too_large(json_budget::Why::Bytes, byte_limit(inline)),
        _ => response,
    }
}

/// The slugs of the resources and pages (`page.{id}`) whose tools the request wants.
const RESOURCES: &str = "x-backroom-resources";
/// Whether the request wants only the tools that neither write nor defer.
const READ_ONLY: &str = "x-backroom-read-only";
/// The most slugs one request names.
const MAX_SLUGS: usize = 64;
/// The longest slug.
const MAX_SLUG: usize = 64;

/// The narrowing `headers` ask for, read by its form alone: what the slugs name is only looked at
/// once the caller is known, and never changes this answer.
///
/// # Errors
///
/// `400` for a header that isn't written as it should be.
fn asked(headers: &HeaderMap) -> Result<Asked, BackroomError> {
    let mut asked = Asked::default();
    for value in headers.get_all(RESOURCES) {
        let slugs = asked.resources.get_or_insert_default();
        let refused = || BackroomError::BadRequest(msg!("mcp.resources_header", max = MAX_SLUGS));
        for slug in value.to_str().map_err(|_| refused())?.split(',') {
            let slug = slug.trim_matches([' ', '\t']);
            if slug.is_empty() || slug.len() > MAX_SLUG || !slug.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err(refused());
            }
            slugs.insert(slug.to_owned());
            if slugs.len() > MAX_SLUGS {
                return Err(refused());
            }
        }
    }
    let mut read_only = None;
    for value in headers.get_all(READ_ONLY) {
        let refused = || BackroomError::BadRequest(msg!("mcp.read_only_header"));
        let said = match value.to_str().map_err(|_| refused())?.trim() {
            "1" => true,
            "0" => false,
            word if word.eq_ignore_ascii_case("true") => true,
            word if word.eq_ignore_ascii_case("false") => false,
            _ => return Err(refused()),
        };
        if read_only.is_some_and(|before| before != said) {
            return Err(refused());
        }
        read_only = Some(said);
    }
    asked.read_only = read_only == Some(true);
    Ok(asked)
}

/// Stateless JSON responses, `Host` restricted to `APP_URL`'s host, and `Origin` validation
/// enforced (absent `Origin` passes for native MCP clients; browsers must match `APP_URL`).
fn config(app_url: &str, mcp_inline: u64) -> StreamableHttpServerConfig {
    let (origin, hosts) = origin_and_hosts(app_url);
    let default = StreamableHttpServerConfig::default();
    // Rmcp's limit, raised from the one calculation.
    let max = default.max_request_body_bytes.max(encoded_limit(mcp_inline));
    default
        .with_max_request_body_bytes(max)
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(hosts)
        .with_allowed_origins([origin])
        .enforce_origin_validation()
}

/// The exact allowed origin (always with a port: rmcp 3.12 treats a portless entry as matching
/// any port) and the allowed `Host` values for `APP_URL`.
fn origin_and_hosts(app_url: &str) -> (String, Vec<String>) {
    let uri: laravel::axum::http::Uri = app_url
        .parse()
        .unwrap_or_else(|_| laravel::axum::http::Uri::from_static("http://localhost"));
    let scheme = uri.scheme_str().unwrap_or("http").to_owned();
    let host = uri.host().unwrap_or("localhost").to_owned();
    let port = uri.port_u16().unwrap_or(if scheme == "https" { 443 } else { 80 });
    let mut hosts = vec![host.clone(), format!("{host}:{port}")];
    if let Some(authority) = uri
        .authority()
        .map(|authority| authority.as_str().rsplit('@').next().unwrap_or_default().to_owned())
    {
        hosts.push(authority);
    }
    hosts.sort();
    hosts.dedup();
    (format!("{scheme}://{host}:{port}"), hosts)
}

// --- The body limits, from one calculation ---------------------------------------------

/// The largest JSON-RPC body that carries `mcp_inline` decoded bytes as base64:
/// `4 × ⌈mcp_inline / 3⌉ + 64 KiB` (the envelope).
pub(crate) fn encoded_limit(mcp_inline: u64) -> usize {
    let encoded = mcp_inline.div_ceil(3).saturating_mul(4).saturating_add(64 * 1024);
    usize::try_from(encoded).unwrap_or(usize::MAX)
}

/// laravel's limit on the MCP route: `(2 MiB).max(encoded)`.
pub(crate) fn body_limit(mcp_inline: u64) -> laravel::http::middleware::LimitBody {
    laravel::http::middleware::LimitBody::bytes(byte_limit(mcp_inline))
}

/// [`body_limit`]'s bytes.
fn byte_limit(mcp_inline: u64) -> usize {
    (2 * 1024 * 1024).max(encoded_limit(mcp_inline))
}

/// The panel's `mcp_inline` (its default when the runtime can't be resolved).
async fn mcp_inline(ctx: &AdminContext) -> u64 {
    match ctx.runtime().await {
        Ok(rt) => rt.files().uploads.mcp_inline,
        Err(_) => crate::files::Uploads::default().mcp_inline,
    }
}

#[cfg(test)]
mod tests {
    use super::origin_and_hosts;

    // The transport limits from one calculation.
    #[test]
    fn body_limits_come_from_one_calculation() {
        let inline: u64 = 4 * 1024 * 1024;
        let encoded = 4 * inline.div_ceil(3) as usize + 64 * 1024;
        assert_eq!(super::encoded_limit(inline), encoded);
        assert_eq!(
            super::body_limit(inline),
            laravel::http::middleware::LimitBody::bytes((2 * 1024 * 1024).max(encoded))
        );
        assert_eq!(
            super::body_limit(1024),
            laravel::http::middleware::LimitBody::bytes(2 * 1024 * 1024)
        );
        let default = super::StreamableHttpServerConfig::default().max_request_body_bytes;
        assert_eq!(
            super::config("http://localhost", inline).max_request_body_bytes,
            default.max(encoded)
        );
        assert_eq!(super::config("http://localhost", 1024).max_request_body_bytes, default);
    }

    #[test]
    fn origins_always_carry_a_port() {
        let (origin, hosts) = origin_and_hosts("https://admin.example.com/path");
        assert_eq!(origin, "https://admin.example.com:443");
        assert!(hosts.contains(&"admin.example.com".to_owned()) && hosts.contains(&"admin.example.com:443".to_owned()));
        assert_eq!(origin_and_hosts("http://localhost:8080").0, "http://localhost:8080");
        let (origin, hosts) = origin_and_hosts("http://[::1]:3000");
        assert_eq!(origin, "http://[::1]:3000");
        assert!(hosts.contains(&"[::1]".to_owned()), "{hosts:?}");
    }
}
