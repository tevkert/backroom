//! Split mounts with identical handlers.
//!
//! * `web` group: the SPA shell (`/admin`, `/admin/{*path}`) and the session API
//!   (`/admin/api/v2/*`), which inherit `EncryptCookies → StartSession → PreventRequestForgery`
//!   and both require a session user that the panel's `actor_resolver` accepts.
//! * `api` group: the Bearer-only API (`/api/admin/v2/*`), which ignores cookies entirely.
//!
//! Both API mounts register the *same* handler functions from `api`; only the authentication
//! middleware differs. Each middleware stores the verified [`AdminContext`] in the request
//! extensions.

pub(crate) mod api;
// The route map `/schema` carries.
pub(crate) mod endpoints;
pub(crate) mod spa;
// The bundle checks `build.rs` runs, compiled here for their tests.
#[cfg(test)]
mod bundle_check;
// The file routes.
pub(crate) mod files;
// The page routes.
pub(crate) mod pages;
// impersonation.
pub(crate) mod impersonation;
// Extension files.
pub(crate) mod extensions;
pub(crate) mod kit;
// The JSON value budget, counted at a body's first read.
pub(crate) mod json_budget;

use laravel::http::{IntoResponse, Next, Request, Response, middleware};
use laravel::routing::Router;

use crate::PanelRuntime;
use crate::context::{Actor, AdminContext, BackroomError, Surface, TracedError};
use crate::security::tokens;

/// Joins a mount prefix and a suffix without doubling the slash (`/` + `/api/v2` = `/api/v2`).
pub fn join_path(prefix: &str, suffix: &str) -> String {
    format!("{}{suffix}", prefix.trim_end_matches('/'))
}

/// Where backroom's browser files are served: the SPA's `app/` files, the extension kit and the
/// extensions' files. Fixed, because the built stylesheet and every extension's kit import name it.
pub(crate) const ASSET_PREFIX: &str = "/vendor/backroom";

/// The session API's path below a panel's web path.
pub const SESSION_API: &str = "/api/v2";

/// The session API's path before records moved under `records/`; it answers `404 api_version`.
pub(crate) const PREVIOUS_SESSION_API: &str = "/api/v1";

/// The session API's base path under web path `web` (`/admin` → `/admin/api/v2`).
pub fn session_api_path(web: &str) -> String {
    join_path(web, SESSION_API)
}

/// Registers `old_prefix` and every path below it, for every method, as one fixed answer:
/// `404 api_version`, naming `new_base`. It reads nothing (no session, token, resource or record),
/// so an old client gets the same answer from any request, and never a route that now means
/// something else.
pub(crate) fn register_previous_api(route: &mut Router, old_prefix: &str, new_base: &str) {
    for path in [old_prefix.to_owned(), join_path(old_prefix, "/{*rest}")] {
        let base = new_base.to_owned();
        route.any(&path, move || {
            let base = base.clone();
            async move { previous_api(&base) }
        });
    }
}

/// The answer under a previous API's prefix.
fn previous_api(new_base: &str) -> Response {
    BackroomError::ApiVersion(crate::i18n::msg!("error.api_version", base = new_base)).into_response()
}

/// Registers the SPA shell routes under `prefix` (in the `web` group), for resolved session
/// users only.
pub fn register_spa_routes(route: &mut Router, prefix: &str) {
    route.get(prefix, spa::index).middleware(authenticate_shell);
    if prefix == "/" {
        // A root panel's shell is the fallback, so public files, `/vendor` assets and
        // every other route win over it. Laravel's fallback handles GET/HEAD only, so other
        // methods get a plain `404` without running the fallback or CSRF middleware.
        route.fallback(spa::index).middleware(authenticate_shell);
    } else {
        route
            .get(&join_path(prefix, "/{*path}"), spa::index)
            .middleware(authenticate_shell);
    }
}

/// Registers the session-authenticated SPA API under `prefix` (in the `web` group).
pub fn register_session_api_routes(route: &mut Router, prefix: &str) {
    route.prefix(prefix).middleware(authenticate_session).group(|route| {
        // The language choice is the session's alone, never the bearer API's.
        route.post("/locale", spa::set_locale);
        // Impersonation is the session's alone too.
        route.post("/impersonation", impersonation::start);
        route.delete("/impersonation", impersonation::stop);
        // Consent is the session's alone (`404` while OAuth is off).
        route.get("/oauth/authorize", crate::oauth::authorize::show);
        route.post("/oauth/authorize", crate::oauth::authorize::decide);
        // The banner is for people (`404` without a provider).
        route.get("/banner", api::banner);
        // The assistant acts for whoever sits at the panel (`404` without one).
        route
            .post("/assistant/messages", crate::assistant::messages)
            .middleware(crate::assistant::forgery);
        api_routes(route);
    });
}

/// `GET {prefix}/lang/{file}`, the registered catalogs, with no middleware group.
pub fn register_catalog_route(route: &mut Router, prefix: &str) {
    route.get(&join_path(prefix, "/lang/{file}"), spa::catalog);
}

/// Registers the Bearer-only API under `prefix` (in the `api` group).
pub fn register_bearer_api_routes(route: &mut Router, prefix: &str) {
    route.prefix(prefix).middleware(authenticate_bearer).group(api_routes);
}

/// The upload route's limits: `LimitUploads` and `LimitBody` (the largest file field's `max_size`
/// plus 64 KiB) and `Timeout` (`uploads.timeout` plus 1 minute).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct UploadLimits {
    /// The form's cap, in bytes.
    pub bytes: u64,
    /// The route's timeout.
    pub timeout: std::time::Duration,
}

impl UploadLimits {
    /// A form cap of `bytes` and a route timeout of `timeout`, for an app that registers the
    /// upload routes itself.
    #[must_use]
    pub const fn new(bytes: u64, timeout: std::time::Duration) -> Self {
        Self { bytes, timeout }
    }
}

/// Registers `POST <prefix>/uploads` on the session mount: it opts out of laravel's
/// `PreventRequestForgery` (which may read a multipart body) for backroom's header-only
/// [`files::upload_forgery`](crate::files::upload_forgery).
pub fn register_session_upload_route(route: &mut Router, prefix: &str, limits: UploadLimits) {
    route
        .prefix(prefix)
        .without_middleware::<laravel::http::middleware::PreventRequestForgery>()
        .middleware(authenticate_session)
        .group(move |route| {
            route
                .post("/uploads", crate::files::upload)
                .middleware(crate::files::upload_forgery)
                .middleware(upload_limit(limits))
                .middleware(upload_body_limit(limits))
                .middleware(upload_timeout(limits));
        });
}

/// Registers `POST <prefix>/uploads` on the bearer mount.
pub fn register_bearer_upload_route(route: &mut Router, prefix: &str, limits: UploadLimits) {
    route
        .prefix(prefix)
        .middleware(authenticate_bearer)
        .group(move |route| {
            route
                .post("/uploads", crate::files::upload)
                .middleware(upload_limit(limits))
                .middleware(upload_body_limit(limits))
                .middleware(upload_timeout(limits));
        });
}

fn upload_limit(limits: UploadLimits) -> laravel::http::middleware::LimitUploads {
    laravel::http::middleware::LimitUploads::bytes(usize::try_from(limits.bytes).unwrap_or(usize::MAX))
}

/// The upload route reads its multipart body directly with `multer` rather than through Laravel's
/// form reader, so Laravel holds the stream to `LimitBody` as well as `LimitUploads`. Keep at
/// least Laravel's 2 MiB default so smaller upload caps don't pre-empt Backroom's own `413`
/// envelope on non-multipart bodies.
fn upload_body_limit(limits: UploadLimits) -> laravel::http::middleware::LimitBody {
    const DEFAULT_BODY: usize = 2 * 1024 * 1024;
    let bytes = usize::try_from(limits.bytes).unwrap_or(usize::MAX).max(DEFAULT_BODY);
    laravel::http::middleware::LimitBody::bytes(bytes)
}

fn upload_timeout(limits: UploadLimits) -> laravel::http::middleware::Timeout {
    laravel::http::middleware::Timeout::after(limits.timeout)
}

/// `Cache-Control: private, no-store` on every reply of a board item or record section route.
#[laravel::http::middleware]
async fn item_no_store(request: laravel::http::Request, next: laravel::http::Next) -> laravel::http::Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// The JSON API, shared verbatim by both mounts.
fn api_routes(route: &mut Router) {
    route.get("/schema", api::schema);
    route.get("/schema/index", api::schema_index);
    route.get("/schema/resources/{slug}", api::schema_resource);
    route.get("/schema/pages/{page}", api::schema_page);
    route.get("/search", api::search);
    route.get("/resources/{slug}", api::list);
    route.post("/resources/{slug}", api::create);
    route.post("/resources/{slug}/evaluate", api::evaluate_create);
    route.post("/resources/{slug}/records/{id}/evaluate", api::evaluate_update);
    route.post("/resources/{slug}/dry-run", api::create_dry_run);
    route.get("/resources/{slug}/records/{id}", api::show);
    route.get("/resources/{slug}/records/{id}/duplicate", api::duplicate);
    route.get("/resources/{slug}/records/{id}/relations/{relation}", api::related);
    route.get("/resources/{slug}/records/{id}/tabs/{tab}", api::tab);
    // Record widgets.
    route.get("/resources/{slug}/records/{id}/widgets", api::record_widgets);
    route.get("/resources/{slug}/records/{id}/widgets/{widget}", api::record_widget);
    // The file routes (`HEAD` is the `GET` route).
    route.get("/resources/{slug}/records/{id}/files/{field}", files::record_file);
    route.patch("/resources/{slug}/records/{id}", api::update);
    route.patch("/resources/{slug}/reorder", api::reorder);
    route.delete("/resources/{slug}/records/{id}", api::destroy);
    route.patch("/resources/{slug}/records/{id}/dry-run", api::update_dry_run);
    route.delete("/resources/{slug}/records/{id}/dry-run", api::destroy_dry_run);
    route.get("/resources/{slug}/options", api::options);
    route.get("/resources/{slug}/filters/{name}/options", api::filter_options);
    route.get("/resources/{slug}/count", api::count);
    // Explore: its own request limit, past the longest budget and its backstop, so an app or group
    // `Timeout` below a budget never answers `503` while statements still run.
    route
        .get("/resources/{slug}/aggregate", api::aggregate)
        .middleware(item_no_store)
        .middleware(laravel::http::middleware::Timeout::after(
            crate::explore::MAX_TIMEOUT + std::time::Duration::from_secs(5),
        ));
    route.get("/resources/{slug}/views", api::views);
    route.get("/badges", api::badges);
    route.get("/resources/{slug}/import-template", api::import_template);
    route.get("/resources/{slug}/export", api::export);
    route.post("/resources/{slug}/actions/{action}", api::run_action);
    route.post("/resources/{slug}/actions/{action}/dry-run", api::dry_run_action);
    route.get(
        "/resources/{slug}/actions/{action}/options/{input}",
        api::action_options,
    );
    route.get("/resources/{slug}/actions/{action}/prefill/{id}", api::action_prefill);
    // The item routes never cache in the browser, errors and masked `404`s included.
    route.get("/widgets", api::widgets).middleware(item_no_store);
    route.get("/widgets/{id}", api::widget).middleware(item_no_store);
    // List widgets.
    route
        .get("/resources/{slug}/list-widgets", api::list_widgets)
        .middleware(item_no_store);
    route
        .get("/resources/{slug}/list-widgets/{id}", api::list_widget)
        .middleware(item_no_store);
    // pages.
    route.get("/pages/{page}/items", pages::items).middleware(item_no_store);
    route.get("/pages/{page}/filters/{name}/options", pages::filter_options);
    route.get("/filters/{name}/options", api::board_filter_options);
    route
        .get("/pages/{page}/items/{item}", pages::item)
        .middleware(item_no_store);
    // One section URL can name a different record for each actor (`Page::record_for`): no
    // browser or proxy may keep one actor's reply for another.
    route
        .get("/pages/{page}/sections/{section}", pages::section)
        .middleware(item_no_store);
    route.patch("/pages/{page}/sections/{section}", pages::update_section);
    route
        .get("/pages/{page}/sections/{section}/files/{field}", pages::section_file)
        .middleware(item_no_store);
    route.get("/metrics/{slug}", api::metrics);
    route.get("/metrics/{slug}/{metric}", api::metric);
    route.get("/governance", api::governance);
    route.get("/approvals", api::approvals_index);
    route.get("/approvals/waiting", api::approvals_waiting);
    route.get("/approvals/{id}", api::approvals_show);
    route.post("/approvals/{id}/approve", api::approve);
    route.post("/approvals/{id}/reject", api::reject);
    route.post("/approvals/{id}/withdraw", api::withdraw);
    // A pending request's input files and the managed artifacts.
    route.get("/approvals/{id}/inputs/{file_id}", files::approval_input);
    route.get("/approvals/{id}/artifact", files::approval_artifact);
    route.get("/runs/{id}/artifact", files::run_artifact);
    route.get("/artifacts/{id}", files::immediate_artifact);
    route.get("/runs", api::runs_index);
    route.get("/runs/{id}", api::runs_show);
    route.post("/runs/{id}/cancel", api::runs_cancel);
    route.get("/inbox", api::inbox);
    route.get("/notifications", api::notifications_index);
    route.post("/notifications", api::notifications_store);
    route.post("/notifications/read-all", api::notifications_read_all);
    route.post("/notifications/{id}/read", api::notifications_read);
    route.get("/audit", api::audit_index);
    route.get("/tokens", api::tokens_index);
    route.post("/tokens", api::tokens_store);
    route.delete("/tokens/{id}", api::tokens_destroy);
    route.post("/tokens/{id}/clear-trip", api::tokens_clear_trip);
    route.post("/tokens/{id}/restore", api::tokens_restore);
    route.get("/guardrails", api::guardrails);
    route.any("/{*rest}", api::not_found);
}

/// The request's trace ID (`x-request-id`), or a fresh one.
pub(crate) fn trace_id(request: &Request) -> String {
    request
        .id()
        .map_or_else(|| laravel::str::uuid7().to_string(), str::to_owned)
}

/// An authentication refusal. It runs before any route's own middleware, so it never caches either
/// (the item routes' `no-store` covers their `401`s too).
fn reject(request: &Request, error: BackroomError) -> Response {
    let mut response = TracedError {
        error,
        trace_id: trace_id(request),
    }
    .into_response();
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// `409 identity_changed`. `back` is `Some` when the screen was a view that ended: then
/// `error.return` is there, the panel the admin goes back to (`null` when it is gone). Without it
/// the screen just starts over where it is.
fn identity_changed(request: &Request, back: Option<Option<String>>) -> Response {
    let body = crate::wire::errors::IdentityChangedEnvelope {
        error: crate::wire::errors::IdentityChangedDetail {
            detail: BackroomError::IdentityChanged.detail(Some(&trace_id(request))),
            back,
        },
    };
    let mut response = (laravel::http::StatusCode::CONFLICT, laravel::http::Json(body)).into_response();
    response.headers_mut().insert(
        laravel::http::header::CACHE_CONTROL,
        laravel::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// A `/schema` (exempt from the identity check) sent with the identity of a view of
/// this panel that ended: the way back, as any other request of that screen gets. It is looked up
/// before the request's own view is, so nothing waits between that view's last read and the
/// handler.
async fn stale_schema(runtime: &PanelRuntime, request: &Request) -> Option<Response> {
    if !impersonation::is_schema(runtime, request) {
        return None;
    }
    way_back(runtime, request).await
}

/// The way back for an API request T refused or found built for another identity.
async fn way_back(runtime: &PanelRuntime, request: &Request) -> Option<Response> {
    let sent = impersonation::sent(request)?;
    match crate::view_as::way_back(runtime, request, &sent).await {
        Ok(Some(back)) => Some(identity_changed(request, Some(back))),
        Ok(None) => None,
        Err(error) => Some(reject(request, error)),
    }
}

/// Authenticates the SPA API from the session (cookies + CSRF are handled by the `web` group).
#[middleware]
pub async fn authenticate_session(runtime: PanelRuntime, mut request: Request, next: Next) -> Response {
    // Read before authentication, which invalidates a session whose user is gone.
    let logged_in = crate::impersonation::logged_in_key(&runtime, &request);
    // Stop of a cross row runs before this panel resolves anyone.
    if impersonation::is_stop(&runtime, &request) {
        // Who is signed in is settled first, so a request with no login is answered without
        // reading its body; then the body (`{"all": true}`) is read here, before the handler would.
        let stopped = match crate::view_as::stop_login(&runtime, &request).await {
            Ok(None) => Ok(crate::view_as::Stop::NotCross),
            Ok(Some(login)) => {
                if let Err(error) = request.load_input().await {
                    return error.into_response();
                }
                let sent = impersonation::sent(&request);
                let all = impersonation::wants_all(&request);
                crate::view_as::stop(&runtime, &request, &login, sent.as_deref(), all, &trace_id(&request)).await
            }
            Err(error) => Err(error),
        };
        match stopped {
            Ok(crate::view_as::Stop::Ended { identity, back }) => {
                let mut response =
                    laravel::http::Json(crate::wire::session::IdentityReturn { identity, back }).into_response();
                response.headers_mut().insert(
                    laravel::http::header::CACHE_CONTROL,
                    laravel::http::HeaderValue::from_static("private, no-store"),
                );
                return response;
            }
            Ok(crate::view_as::Stop::Mismatch) => return reject(&request, BackroomError::IdentityChanged),
            Ok(crate::view_as::Stop::NotCross) => {}
            Err(error) => {
                // A deleted login: its view ends now, while the key read above still names it. A
                // Stop that couldn't end it says so.
                if matches!(error, BackroomError::Unauthenticated)
                    && let Err(failed) =
                        crate::impersonation::end_gone_login(&runtime, logged_in.clone(), &trace_id(&request)).await
                {
                    tracing::warn!(error = %failed, "backroom: ending an impersonation failed");
                    return reject(&request, BackroomError::Busy);
                }
                return reject(&request, error);
            }
        }
    }
    if let Some(response) = stale_schema(&runtime, &request).await {
        return response;
    }
    // A live cross row decides before this panel resolves the login.
    match crate::view_as::context(&runtime, &request, &trace_id(&request)).await {
        Ok(crate::view_as::Cross::Live(ctx)) => {
            if let Err(error) = impersonation::check(&runtime, &request, &ctx) {
                // A screen of an older view that ended, while a newer one is live.
                if matches!(error, BackroomError::IdentityChanged)
                    && let Some(response) = way_back(&runtime, &request).await
                {
                    return response;
                }
                return reject(&request, error);
            }
            return next.run(admitted(request, *ctx)).await;
        }
        Ok(crate::view_as::Cross::Ended { identity, back }) => {
            // The view's own screen goes back, and so does a screen of an older view of this
            // session; anything else just starts over.
            let back = match impersonation::sent(&request) {
                Some(sent) if sent == identity => Some(back),
                Some(_) => match way_back(&runtime, &request).await {
                    Some(response) => return response,
                    None => None,
                },
                None => None,
            };
            return identity_changed(&request, back);
        }
        Ok(crate::view_as::Cross::None) => {}
        Err(error) => return reject(&request, error),
    }
    let user_id = match crate::model_shim::session_user_id(&request).await {
        Ok(Some(user_id)) => user_id,
        Ok(None) => {
            crate::impersonation::login_gone(&runtime, logged_in, &trace_id(&request)).await;
            return reject(&request, BackroomError::Unauthenticated);
        }
        Err(error) => {
            tracing::error!(error = %error, "backroom: session authentication failed (is a session guard registered?)");
            return reject(&request, BackroomError::Unauthenticated);
        }
    };
    match runtime.resolve_session(user_id.clone()).await {
        Ok((actor, locale)) => {
            // The person's language, for `AdminContext::locale` (the session
            // login's, also while impersonating).
            let locale = runtime.web_locale(&request, &user_id, locale).await;
            let admin = runtime
                .context(actor, Surface::Web, trace_id(&request))
                .with_locale(&locale)
                .with_verified_session()
                .with_session_login(crate::impersonation::holds_login(&request, &user_id));
            crate::i18n::speak(admin.laravel_locale());
            // The live impersonation, then the identity the screen was built for.
            let ctx = match impersonation::context(&runtime, &request, admin, false).await {
                Ok(ctx) => ctx,
                Err(error) => return reject(&request, error),
            };
            if let Err(error) = impersonation::check(&runtime, &request, &ctx) {
                // A screen of a view that ended goes back to its source panel.
                if matches!(error, BackroomError::IdentityChanged)
                    && let Some(response) = way_back(&runtime, &request).await
                {
                    return response;
                }
                return reject(&request, error);
            }
            next.run(admitted(request, ctx)).await
        }
        Err(error) => {
            // A login this panel refuses, on a screen of a view that ended.
            if matches!(error, BackroomError::Unauthenticated | BackroomError::Forbidden(_))
                && let Some(response) = way_back(&runtime, &request).await
            {
                return response;
            }
            if matches!(error, BackroomError::Unauthenticated) {
                crate::impersonation::admin_gone(&runtime, &request, &trace_id(&request)).await;
            }
            reject(&request, error)
        }
    }
}

/// `404` for the asset prefix's own directory, `/vendor/backroom` and `/vendor/backroom/`, as
/// global middleware: ahead of the routes, the app's static files and every group, so no cookie is
/// set and a root panel's shell never answers it. The prefix's fallback answers every path below
/// it, but not these two: its wildcard needs a path below the prefix, a route can't end in a slash,
/// and when the app has a `public/vendor/backroom/` directory the static files keep the slash and
/// answer the bare form with a redirect to it.
///
/// The router matches the raw path, but the static files decode it, so other spellings of the
/// same place get the same answer: an encoded letter or slash (`/vendor/%62ackroom/`,
/// `/vendor/backroom%2Fx`), doubled slashes (`//vendor/backroom/x`, `/vendor/backroom//`) and
/// dot segments (`/vendor/backroom/.`). A spelling that lands below the prefix but that the
/// prefix's routes and fallback can't see is `404` too; one that starts with the prefix as
/// written is theirs, and the app's own files below the directory still win.
#[middleware]
pub(crate) async fn asset_root(request: Request, next: Next) -> Response {
    if hits_asset_root(request.uri().path()) {
        return laravel::http::StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// Whether `path` is the asset prefix's directory in any spelling, or a spelling of a path below
/// it that doesn't start with the prefix as written. A plain path costs one comparison.
fn hits_asset_root(path: &str) -> bool {
    let root = |path: &str| {
        path.strip_prefix(ASSET_PREFIX)
            .is_some_and(|rest| rest.bytes().all(|byte| byte == b'/'))
    };
    if !(path.contains('%') || path.contains("//") || path.contains("/.")) {
        return root(path);
    }
    let normal = normalize_path(path);
    root(&normal) || (normal.starts_with(&format!("{ASSET_PREFIX}/")) && !path.starts_with(&format!("{ASSET_PREFIX}/")))
}

/// `path` as the static files read it: percent-decoded once, runs of slashes collapsed, `.`
/// segments dropped and `..` segments applied. A trailing slash is kept.
fn normalize_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|byte| (*byte as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    let decoded = String::from_utf8_lossy(&decoded);
    let mut segments: Vec<&str> = Vec::new();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    let trailing = decoded.ends_with('/') || decoded.ends_with("/.") || decoded.ends_with("/..");
    let mut normal = format!("/{}", segments.join("/"));
    if trailing && normal != "/" {
        normal.push('/');
    }
    normal
}

/// What an Inertia visit to a panel page gets: `409` with the page's own address in
/// `X-Inertia-Location`, which Inertia's client opens as a full page load. It asks for its own page
/// object in the background, so a login that ends at the panel, or a link to it, would otherwise
/// show the panel's HTML in a frame where no script runs.
fn leave_inertia(uri: &laravel::axum::http::Uri) -> Response {
    // One leading slash: `//host` names another site.
    let mut location = format!("/{}", uri.path().trim_start_matches(['/', '\\']));
    if let Some(query) = uri.query() {
        location.push('?');
        location.push_str(query);
    }
    (
        laravel::http::StatusCode::CONFLICT,
        [
            ("x-inertia-location", location),
            ("cache-control", "private, no-store".to_owned()),
        ],
    )
        .into_response()
}

/// Admits resolved session users to the SPA shell. Guests get the framework's unauthenticated
/// response (a redirect to the login page, or `401`); users the resolver refuses get `403`.
#[middleware]
pub async fn authenticate_shell(runtime: PanelRuntime, request: Request, next: Next) -> laravel::Result<Response> {
    // Under a root panel's fallback, an unknown `/.well-known` document (a client's
    // discovery probe) and anything but a page load are plain `404`s, never a sign-in.
    let path = request.uri().path();
    if path == "/.well-known"
        || path.starts_with("/.well-known/")
        || !matches!(
            *request.method(),
            laravel::http::Method::GET | laravel::http::Method::HEAD
        )
    {
        return Err(laravel::abort(404));
    }
    // Before the session is read: every answer below is a page, and this one is the same for anyone.
    if request.headers().contains_key("x-inertia") {
        return Ok(leave_inertia(request.uri()));
    }
    // Read before authentication, which invalidates a session whose user is gone.
    let logged_in = crate::impersonation::logged_in_key(&runtime, &request);
    // A live cross row decides first; one that just ended sends the admin back.
    match crate::view_as::context(&runtime, &request, &trace_id(&request))
        .await
        .map_err(BackroomError::into_laravel)?
    {
        crate::view_as::Cross::Live(ctx) => {
            return Ok(next.run(admitted(request, *ctx)).await);
        }
        // A view that just ended: this panel answers the login first, and only a login it refuses
        // goes back to S, when S admits it (below), so no answer ever loops between the two.
        crate::view_as::Cross::Ended { .. } | crate::view_as::Cross::None => {}
    }
    let user_id = match crate::model_shim::session_user_id(&request).await {
        Ok(Some(user_id)) => user_id,
        Ok(None) => {
            crate::impersonation::login_gone(&runtime, logged_in, &trace_id(&request)).await;
            return Err(crate::model_shim::unauthenticated());
        }
        Err(error) => {
            tracing::error!(error = %error, "backroom: session authentication failed (is a session guard registered?)");
            return Err(crate::model_shim::unauthenticated());
        }
    };
    match runtime.resolve_session(user_id.clone()).await {
        Ok((actor, locale)) => {
            // The shell renders in the person's language.
            let locale = runtime.web_locale(&request, &user_id, locale).await;
            // The shell is the same session login the API admits, so it is built as one: the
            // bootstrap's `schema_etag` must match the manifest `GET /schema` answers, and that
            // manifest offers OAuth consent and personal tokens only to a verified session.
            let admin = runtime
                .context(actor, Surface::Web, trace_id(&request))
                .with_locale(&locale)
                .with_verified_session()
                .with_session_login(crate::impersonation::holds_login(&request, &user_id));
            crate::i18n::speak(admin.laravel_locale());
            // The shell renders as whoever the session is now.
            let ctx = impersonation::context(&runtime, &request, admin, true)
                .await
                .map_err(BackroomError::into_laravel)?;
            Ok(next.run(admitted(request, ctx)).await)
        }
        Err(error @ (BackroomError::Unauthenticated | BackroomError::Forbidden(_))) => {
            // A view that just ended sends the admin back to its source panel.
            if let Some(back) = crate::view_as::shell_way_back(&runtime, &request, &trace_id(&request)).await {
                return Ok(laravel::http::Redirect::to(back).into_response());
            }
            if !matches!(error, BackroomError::Unauthenticated) {
                return Err(error.into_laravel());
            }
            crate::impersonation::admin_gone(&runtime, &request, &trace_id(&request)).await;
            Err(laravel::abort(403))
        }
        Err(error) => Err(error.into_laravel()),
    }
}

/// Authenticates the Bearer API from `Authorization: Bearer bkrm_…` only. Cookies are ignored.
#[middleware]
pub async fn authenticate_bearer(runtime: PanelRuntime, request: Request, next: Next) -> Response {
    bearer(&runtime, request, next, crate::oauth::resource::Kind::Api).await
}

/// [`authenticate_bearer`] for the MCP mount (its own audience and challenge).
#[middleware]
pub async fn authenticate_mcp(runtime: PanelRuntime, request: Request, next: Next) -> Response {
    bearer(&runtime, request, next, crate::oauth::resource::Kind::Mcp).await
}

async fn bearer(runtime: &PanelRuntime, request: Request, next: Next, mount: crate::oauth::resource::Kind) -> Response {
    // Before anything of the app's runs (a delegated token's owner is resolved): a token reads
    // English.
    crate::i18n::speak("en");
    let Some(raw) = request.bearer_token().map(str::to_owned) else {
        let response = reject(&request, BackroomError::Unauthenticated);
        return crate::oauth::metadata::challenge(runtime, response, mount, false);
    };
    match tokens::authenticate_on(runtime, &raw, Some(mount)).await {
        Ok((actor, untripped)) => admit_counted(runtime, request, actor, untripped, next, mount).await,
        Err(error) => {
            let response = reject(&request, error);
            crate::oauth::metadata::challenge(runtime, response, mount, true)
        }
    }
}

/// Admits an authenticated Bearer request with its body's JSON values counted as it is read, and
/// answers `413` when they ran past the budget (MCP's transport refuses a request on its headers
/// before it reads, so a body already over waits for that read).
async fn admit_counted(
    runtime: &PanelRuntime,
    request: Request,
    actor: Actor,
    untripped: crate::AccessMode,
    next: Next,
    mount: crate::oauth::resource::Kind,
) -> Response {
    let trace_id = trace_id(&request);
    let mcp = matches!(mount, crate::oauth::resource::Kind::Mcp);
    let refuse = |trace_id: String| {
        if mcp {
            json_budget::mcp_too_large(json_budget::Why::Values, 0)
        } else {
            json_budget::too_large(trace_id, None)
        }
    };
    let (mut request, stopped) = match json_budget::guard(request) {
        (_, json_budget::Guard::Over) if !mcp => return refuse(trace_id),
        (mut request, json_budget::Guard::Over) => {
            let stopped = json_budget::Stopped::default();
            request
                .extensions_mut()
                .insert(json_budget::RefuseOnRead(stopped.clone()));
            (request, Some(stopped))
        }
        (request, json_budget::Guard::Fits) => (request, None),
        (request, json_budget::Guard::Watching(stopped)) => (request, Some(stopped)),
    };
    if let Some(stopped) = &stopped {
        request.extensions_mut().insert(stopped.clone());
    }
    let ctx = runtime
        .context(actor, Surface::Api, trace_id.clone())
        .untripped_as(untripped);
    let request = admitted(request, ctx);
    let ctx = request.extension::<AdminContext>().cloned();
    // The request is the boundary its refusals count at: an `Acting` call inside it doesn't
    // count its own.
    let response = crate::guardrails::scoped(next.run(request)).await;
    if response.extensions().get::<crate::guardrails::Refused>().is_some()
        && let Some(ctx) = &ctx
    {
        crate::guardrails::charge_refusal(runtime, ctx).await;
    }
    match stopped.and_then(|stopped| stopped.why()) {
        Some(json_budget::Why::Values) => refuse(trace_id),
        _ => response,
    }
}

/// A request whose body is never read, for a handler that needs only its head (headers, route,
/// session): the `Request` extractor would read and parse any body sent along.
pub(crate) struct Unread(pub(crate) Request);

impl<S: Send + Sync> laravel::axum::extract::FromRequest<S> for Unread {
    type Rejection = std::convert::Infallible;

    async fn from_request(request: laravel::axum::extract::Request, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(Request::from_http(request)))
    }
}

/// `request` with its verified context, in that context's language from here on.
fn admitted(mut request: Request, ctx: AdminContext) -> Request {
    crate::i18n::speak(ctx.laravel_locale());
    request.extensions_mut().insert(ctx);
    request
}

/// The verified context the authentication middleware stored.
pub(crate) fn context(request: &Request) -> Result<AdminContext, TracedError> {
    request.extension::<AdminContext>().cloned().ok_or_else(|| TracedError {
        error: BackroomError::Unauthenticated,
        trace_id: trace_id(request),
    })
}

#[cfg(test)]
mod tests {
    use super::{hits_asset_root, join_path, normalize_path};

    #[test]
    fn root_mounts_never_double_the_slash() {
        assert_eq!(join_path("/", "/api/v2"), "/api/v2");
        assert_eq!(join_path("/admin", "/api/v2"), "/admin/api/v2");
        assert_eq!(join_path("/", "/{*path}"), "/{*path}");
    }

    /// Every spelling of the prefix's directory, and every spelling of a path below it that the
    /// prefix's routes can't see, is the directory's `404`; the paths below it as written, and
    /// their encoded file names, are left to the routes and the app's files.
    #[test]
    fn the_asset_root_in_every_spelling() {
        for path in [
            "/vendor/backroom",
            "/vendor/backroom/",
            "/vendor/backroom//",
            "/vendor/backroom///",
            "/vendor/backroom/.",
            "/vendor/backroom/./",
            "/vendor/backroom/%2E",
            "/vendor/backroom/app/..",
            "/vendor/%62ackroom",
            "/vendor/%62ackroom/",
            "/vendor//backroom/",
            "//vendor/backroom",
            "//vendor/backroom/x",
            "/vendor/backroom%2F",
            "/vendor/backroom%2f",
            "/vendor/backroom%2Fx",
            "/vendor/%62ackroom/app/app.js",
        ] {
            assert!(hits_asset_root(path), "{path}");
        }
        for path in [
            "/vendor/backroom/x.txt",
            "/vendor/backroom/x%2Etxt",
            "/vendor/backroom/x%20y.txt",
            "/vendor/backroom/app/app.js",
            "/vendor/backroom/kit/v1/kit.js",
            "/vendor/backroom//x",
            "/vendor/backroomx",
            "/vendor/backroom%2E",
            "/vendor/other/",
            "/admin//x",
            "/",
        ] {
            assert!(!hits_asset_root(path), "{path}");
        }
        assert_eq!(normalize_path("//a/%2e/b//c/../"), "/a/b/");
        assert_eq!(normalize_path("/a%zz"), "/a%zz");
    }
}
