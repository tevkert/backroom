//! The embedded SPA shell and pre-compressed asset server.
//!
//! Built JS/CSS assets under `/vendor/backroom/app/*` are served by [`asset`] with ahead-of-time
//! Brotli/Gzip negotiation (`Vary: Accept-Encoding`, per-representation ETags, and `immutable`
//! caching when `?id=<hash>` matches). No other file of `dist/` is served: the rest of the prefix
//! is [`not_found`]. This module also renders the shell for `/admin` and `/admin/{*path}`,
//! injecting a secret-free bootstrap object.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use bytes::Bytes;
use futures::FutureExt;
use laravel::embed::Embedded;
use laravel::http::{HeaderValue, IntoResponse, Method, Request, Response, StatusCode, header};
use sha2::Digest;

use crate::PanelRuntime;
use crate::wire::bootstrap::{Bootstrap, Environment, FirstBanner, PanelChoice};

/// A fingerprint of every file in `dist/` and `dist-compressed/`, which `build.rs` writes. The
/// compiler records the files a build includes, and build caches (`sccache`) key on that list, but
/// `laravel::embed!` reads its directory without adding the files to it: including this file makes
/// any change to the bundle a change the caches see, so a cached build never embeds another bundle.
const BUNDLE_FINGERPRINT: &str = include_str!(concat!(env!("OUT_DIR"), "/dist.fingerprint"));

/// The built SPA (`crates/backroom/dist`), embedded at compile time.
pub fn dist() -> Embedded {
    // Read here so the fingerprint, and with it the bundle's files, stay among the build's inputs.
    let _ = BUNDLE_FINGERPRINT;
    laravel::embed!("dist")
}

/// Pre-compressed `.br` and `.gz` siblings (`crates/backroom/dist-compressed`), embedded
/// separately from [`dist`]: they are representations of a file, never files of their own.
fn dist_compressed() -> Embedded {
    laravel::embed!("dist-compressed")
}

/// `404` for any other path under the asset prefix, with no session, so no cookie.
pub async fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

/// `GET /admin` and `GET /admin/{*path}`: the SPA shell.
///
/// It runs under a strict Content Security Policy: the bootstrap object is JSON data
/// (`<script type="application/json">`), and the one inline script (the theme, applied before the
/// first paint) and the bundle's tags carry the request's nonce from
/// [`laravel::view::use_csp_nonce`], when the app sets one.
pub async fn index(runtime: PanelRuntime, super::Unread(request): super::Unread) -> Response {
    // Only a panel with a web path registers this route.
    let Some(web_path) = runtime.web_path() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let nonce = laravel::view::csp_nonce();
    let dist = dist();
    // The locale `authenticate_shell` resolved.
    let locale = request
        .extension::<crate::context::AdminContext>()
        .map_or_else(|| "en".to_owned(), |ctx| ctx.locale().to_owned());
    let languages = runtime.languages();
    let catalog = languages.catalog(&locale);
    let catalog = catalog.map(AsRef::as_ref);
    let loading = loading_label(catalog, runtime.brand());
    let shell = shell_for(dist.get(BUNDLE_JS).is_some(), || {
        // The tab title in the shell's language too, so it doesn't flash the English brand.
        built_shell(
            brand_in(catalog, runtime.brand()),
            &locale,
            &loading,
            nonce.as_deref(),
            &ShellAssets::served(&locale),
        )
    });
    // The identity this page was built for; persisted caches are keyed by it too.
    let identity = request
        .extension::<crate::context::AdminContext>()
        .map(|ctx| crate::impersonation::identity_of(&runtime, ctx));
    // The panels this person may enter, when there is a choice. The banner is read
    // alongside it, so the first frame already has it: read later, it would push the page down.
    // The schema's ETag too, so a tab that holds this schema already skips the request.
    let (panels, banner, schema_etag) = futures::join!(
        switcher(&runtime, &request, &locale),
        first_banner(&runtime, &request),
        schema_etag(&runtime, &request)
    );
    // The panel's extension modules and what the SPA needs to mount their elements.
    let (modules, extensions) = super::extensions::shell(&runtime);
    let bootstrap = Bootstrap {
        panel: runtime.id().to_owned(),
        api_base: super::session_api_path(web_path),
        assets_base: super::ASSET_PREFIX,
        web_path: web_path.to_owned(),
        brand: runtime.brand().to_owned(),
        logout_url: runtime.logout_path().map(str::to_owned),
        logo: runtime.logo().map(str::to_owned),
        accent: runtime.accent().map(str::to_owned),
        environment: runtime.environment().map(|(label, warning)| Environment {
            label: label.to_owned(),
            warning,
        }),
        session_key: session_key(&request, identity.as_deref()),
        identity,
        schema_etag,
        // The language, the menu, the catalog to fetch, and the spinner's label.
        catalog_url: catalog.map(|catalog| super::join_path(web_path, &format!("/lang/{}", catalog.file_name()))),
        locale,
        locales: languages.choices(),
        loading_label: loading,
        panels,
        banner,
        extensions,
    };
    (
        [
            ("content-type", "text/html; charset=utf-8"),
            // Personalized (the bootstrap carries the viewer's language).
            ("cache-control", "private, no-store"),
            // Never framed, and the consent page's query never leaks as a referrer.
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            // A CSP the app sets later replaces this one, and must carry `frame-ancestors`.
            ("content-security-policy", "frame-ancestors 'none'"),
        ],
        inject_bootstrap(&shell, &bootstrap, runtime.stylesheets(), &modules, nonce.as_deref()),
    )
        .into_response()
}

/// The panel's banner for this person as `GET /banner` would answer it, `{ body, etag }`, so the
/// SPA renders it with its first frame and revalidates it with that ETag. `None` without a
/// provider or a signed-in person.
async fn first_banner(runtime: &PanelRuntime, request: &laravel::http::Request) -> Option<FirstBanner> {
    let provider = runtime.banner()?;
    let ctx = request.extension::<crate::context::AdminContext>()?;
    let banner = crate::banner::evaluate(provider, runtime.id(), ctx).await;
    let body = crate::wire::inbox::BannerReply { banner };
    let etag = super::api::etag_of(&serde_json::to_value(&body).unwrap_or_default());
    Some(FirstBanner { body, etag })
}

/// The `ETag` `GET /schema` would answer this person with now. `None` without a signed-in person.
async fn schema_etag(runtime: &PanelRuntime, request: &laravel::http::Request) -> Option<String> {
    let ctx = request.extension::<crate::context::AdminContext>()?;
    Some(super::api::schema_etag(runtime, ctx).await)
}

/// How long the panel switcher waits for another panel's `actor_resolver`.
const SWITCHER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// `[{ id, name, webPath, current }]` for the panels whose `actor_resolver` admits this
/// session's login, when more than one does; `None` (nothing disclosed) with one panel, while
/// impersonating or viewing as someone here, while the session has a live impersonation or view
/// row on any panel (or that can't be read), or without a login.
///
/// Another panel runs only its [`PanelRuntime::resolve_session`] (never the shell's sign-in path,
/// which can end impersonations or views): concurrently, each bounded. A refusal leaves it out
/// quietly; an error, a timeout or a panic leaves it out and is logged. `name` is each panel's brand
/// in `locale`, through its own catalog.
async fn switcher(runtime: &PanelRuntime, request: &laravel::http::Request, locale: &str) -> Option<Vec<PanelChoice>> {
    let ctx = request.extension::<crate::context::AdminContext>()?;
    if ctx.impersonating().is_some() {
        return None;
    }
    let registry = crate::panels::registry().await.ok()?;
    // One panel with a browser shell: nothing to switch to. A headless panel has none to open.
    registry.iter().filter(|panel| panel.web_path().is_some()).nth(1)?;
    let now = crate::clock::timestamp();
    for panel in registry.iter().filter(|panel| crate::view_as::watches(panel)) {
        match crate::impersonation::live_row(panel.id(), request).await {
            // An expired row is ended by that panel's next request; it no longer holds the session.
            Ok(Some(row)) if row.expires_at > now => return None,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(panel = %panel.id(), error = %error, "backroom: reading live views failed; no panel switcher");
                return None;
            }
        }
    }
    let login = crate::model_shim::session_user_id(request).await.ok().flatten()?;
    let checks = registry.iter().filter(|panel| panel.web_path().is_some()).map(|panel| {
        let login = login.clone();
        async move {
            if panel.id() == runtime.id() {
                return Some(panel);
            }
            let resolved = std::panic::AssertUnwindSafe(panel.resolve_session(login)).catch_unwind();
            match admission(tokio::time::timeout(SWITCHER_TIMEOUT, resolved).await.ok()) {
                Ok(admitted) => admitted.then_some(panel),
                Err(why) => {
                    tracing::warn!(panel = %panel.id(), "backroom: a panel's actor_resolver {why}; left out of the panel switcher");
                    None
                }
            }
        }
    });
    let admitted: Vec<&PanelRuntime> = futures::future::join_all(checks).await.into_iter().flatten().collect();
    if admitted.len() < 2 {
        return None;
    }
    Some(
        admitted
            .into_iter()
            .filter_map(|panel| {
                Some(PanelChoice {
                    id: panel.id().to_owned(),
                    name: brand_in(panel.languages().catalog(locale).map(AsRef::as_ref), panel.brand()).to_owned(),
                    web_path: panel.web_path()?.to_owned(),
                    current: panel.id() == runtime.id(),
                })
            })
            .collect(),
    )
}

/// Whether another panel's resolver admitted the login: `Ok(true)` admitted, `Ok(false)` refused
/// (left out quietly: most people aren't on every panel), `Err(why)` broken (left out with a
/// warning). `outcome` is `None` on a timeout, `Some(Err(_))` on a panic.
fn admission<T>(outcome: Option<std::thread::Result<crate::context::BackroomResult<T>>>) -> Result<bool, String> {
    use crate::context::BackroomError;
    match outcome {
        Some(Ok(Ok(_))) => Ok(true),
        Some(Ok(Err(BackroomError::Unauthenticated | BackroomError::Forbidden(_)))) => Ok(false),
        Some(Ok(Err(error))) => Err(format!("failed ({error})")),
        Some(Err(_)) => Err("panicked".to_owned()),
        None => Err("took longer than 2 s".to_owned()),
    }
}

/// The spinner's accessible name, "Loading {brand}…" in `catalog`'s language (English
/// without one), with the brand translated through its `app` map.
fn loading_label(catalog: Option<&crate::i18n::Catalog>, brand: &str) -> String {
    let english = || {
        crate::i18n::catalog::EN_STRINGS
            .get("shell.loading")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Loading {brand}…")
            .to_owned()
    };
    let template = catalog
        .and_then(|catalog| catalog.strings.get("shell.loading"))
        .and_then(serde_json::Value::as_str)
        .map_or_else(english, str::to_owned);
    let brand = brand_in(catalog, brand);
    crate::i18n::messages::fill(&template, |name| (name == "brand").then(|| brand.to_owned()))
}

/// The brand through `catalog`'s `app` map (as the SPA's `appText` reads it), else as declared.
fn brand_in<'a>(catalog: Option<&'a crate::i18n::Catalog>, brand: &'a str) -> &'a str {
    catalog
        .and_then(|catalog| catalog.app.get(brand))
        .and_then(|entry| {
            entry
                .as_str()
                .or_else(|| entry.get("label").and_then(serde_json::Value::as_str))
        })
        .unwrap_or(brand)
}

/// `GET {web_path}/lang/{file}`: a registered catalog as `{locale}.{hash}.json`,
/// outside the `web` group (no session, no cookies), cached for a year.
pub async fn catalog(
    laravel::routing::Params(file): laravel::routing::Params<String>,
    runtime: PanelRuntime,
) -> Response {
    let languages = runtime.languages();
    match languages.file(&file) {
        Some(catalog) => (
            [
                ("content-type", "application/json; charset=utf-8"),
                ("cache-control", "public, max-age=31536000, immutable"),
            ],
            catalog.source.to_string(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `POST {apiBase}/locale` on the session API: `{ "locale": "ru" }` sets the
/// `backroom_locale` cookie for a year; `{ "locale": null }` clears it ("Browser default").
pub async fn set_locale(runtime: PanelRuntime, request: laravel::http::Request) -> Response {
    let traced = |error: crate::context::BackroomError| {
        crate::context::TracedError {
            error,
            trace_id: super::trace_id(&request),
        }
        .into_response()
    };
    let body = match super::api::json_object(&request) {
        Ok(body) => body,
        Err(error) => return traced(error),
    };
    // Only a panel with a web path serves the session API.
    let Some(path) = runtime.web_path().map(str::to_owned) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cookie = |value: &str| laravel::cookie::Cookie::new(crate::i18n::locale::COOKIE, value).path(path.clone());
    match body.get("locale") {
        Some(serde_json::Value::Null) => StatusCode::NO_CONTENT.into_response().without_cookie(cookie("")),
        Some(serde_json::Value::String(locale)) => match runtime.languages().known(locale) {
            Some(locale) => StatusCode::NO_CONTENT.into_response().with_cookie(
                cookie(locale)
                    .max_age(laravel::time::ToSpan::days(365))
                    .same_site(laravel::cookie::SameSite::Lax)
                    .http_only(true),
            ),
            None => traced(crate::context::BackroomError::invalid_field(
                "locale",
                crate::i18n::msg!("rule.locale_unknown"),
            )),
        },
        _ => traced(crate::context::BackroomError::invalid_field(
            "locale",
            crate::i18n::msg!("rule.locale_unknown"),
        )),
    }
}

/// A truncated hash of the session id: the session half of the SPA's list-cache identity.
/// It never reveals the id itself.
fn session_key(request: &laravel::http::Request, identity: Option<&str>) -> Option<String> {
    use sha2::Digest;

    let id = request.session().ok()?.id();
    let identity = identity.unwrap_or("");
    let mut digest = hex::encode(sha2::Sha256::digest(format!("backroom-session:{id}:{identity}")));
    digest.truncate(16);
    Some(digest)
}

/// `GET /vendor/backroom/app/{file}`: serves built SPA assets with ahead-of-time Brotli (`.br`)
/// and Gzip (`.gz`) content negotiation, strong per-representation ETags, `Vary: Accept-Encoding`,
/// and `immutable` caching when `?id=<hash>` matches the uncompressed asset's content hash.
///
/// An application override in `public/vendor/backroom/app/{file}` takes precedence over the
/// embedded bundle (served uncompressed so stale pre-compressed bytes never shadow an override).
/// Likewise, when `APP_DEBUG` is on and `crates/backroom/dist` exists on disk, assets are read
/// fresh from disk and served uncompressed so mid-rebuild edits can never pair a fresh `?id=` with
/// a stale compressed sibling.
pub async fn asset(
    laravel::routing::Params(file): laravel::routing::Params<String>,
    super::Unread(request): super::Unread,
) -> Response {
    if !is_plain_asset_name(&file) {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_built(&BuiltDir::APP, &file, &request)
}

/// A directory of the built UI (`dist/<dir>`, `dist-compressed/<dir>`) and how its files are cached.
pub(super) struct BuiltDir {
    /// The directory under `dist/`, `dist-compressed/` and `public/vendor/backroom/`.
    pub dir: &'static str,
    /// Whether `?id=<hash>` makes a file `immutable`.
    pub versioned: bool,
    /// `Cache-Control` without a matching `?id=`.
    pub cache_control: &'static str,
    /// Whether to send `X-Content-Type-Options: nosniff`.
    pub nosniff: bool,
}

impl BuiltDir {
    const APP: BuiltDir = BuiltDir {
        dir: "app",
        versioned: true,
        cache_control: "no-cache",
        nosniff: false,
    };
}

/// Serves `file` of `built` as [`asset`] does: the application's override, then the debug disk
/// copy, then the embedded bytes with their pre-compressed siblings by negotiation.
pub(super) fn serve_built(built: &BuiltDir, file: &str, request: &Request) -> Response {
    let dir = built.dir;
    let config = laravel::config();
    let Some(resolved) = resolve_raw_asset(dir, file, &config.app.base_path, config.app.debug) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let (br_bytes, gz_bytes) = if resolved.allow_precompressed {
        let compressed = dist_compressed();
        (
            compressed.get(&format!("{dir}/{file}.br")),
            compressed.get(&format!("{dir}/{file}.gz")),
        )
    } else {
        (None, None)
    };

    let Some(selected) = negotiate_encoding(request, br_bytes.is_some(), gz_bytes.is_some()) else {
        let mut response = StatusCode::NOT_ACCEPTABLE.into_response();
        response
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        return response;
    };

    let (encoding, body_bytes, etag_hash): (Option<&'static str>, Cow<'static, [u8]>, String) = match selected {
        Encoding::Br => {
            let bytes = br_bytes.expect("negotiated br is available");
            let hash = cached_embedded_hash(&format!("compressed:{dir}/{file}.br"), bytes);
            (Some("br"), Cow::Borrowed(bytes), hash)
        }
        Encoding::Gzip => {
            let bytes = gz_bytes.expect("negotiated gzip is available");
            let hash = cached_embedded_hash(&format!("compressed:{dir}/{file}.gz"), bytes);
            (Some("gzip"), Cow::Borrowed(bytes), hash)
        }
        Encoding::Identity => (None, resolved.bytes, resolved.raw_hash.clone()),
    };

    let etag_value = format!("\"{etag_hash}\"");
    let etag = HeaderValue::from_str(&etag_value).expect("valid ETag header");

    let versioned = built.versioned
        && request
            .uri()
            .query()
            .is_some_and(|query| query.split('&').any(|pair| pair == format!("id={}", resolved.raw_hash)));
    // A chunk the SPA imports by a content-hashed name, as this binary embeds it: a changed chunk
    // always has another name, so its URL needs no `?id=` to be cached for good.
    let immutable = resolved.embedded
        && built.dir == BuiltDir::APP.dir
        && crate::distribution::immutable_app_files().contains(file);
    let cache_control = if versioned || immutable {
        "public, max-age=31536000, immutable"
    } else {
        built.cache_control
    };

    let fresh = request
        .headers()
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .any(|value| if_none_match_matches(value.as_bytes(), etag_value.as_bytes()));
    if fresh {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        let headers = response.headers_mut();
        headers.insert(header::ETAG, etag);
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
        headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        return response;
    }

    let len = body_bytes.len();
    let mut response = if *request.method() == Method::HEAD {
        StatusCode::OK.into_response()
    } else {
        let bytes = match body_bytes {
            Cow::Borrowed(slice) => Bytes::from_static(slice),
            Cow::Owned(vec) => Bytes::from(vec),
        };
        bytes.into_response()
    };
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(asset_content_type(file)));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    headers.insert(header::ETAG, etag);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Some(enc) = encoding {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(enc));
    }
    if built.nosniff {
        headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    }
    response
}

struct ResolvedAsset {
    bytes: Cow<'static, [u8]>,
    raw_hash: String,
    allow_precompressed: bool,
    /// The bytes compiled into this binary (not an application override or the debug disk copy).
    embedded: bool,
}

fn resolve_raw_asset(dir: &str, file: &str, base_path: &Path, debug: bool) -> Option<ResolvedAsset> {
    let app_override = base_path
        .join(format!("public{}", super::ASSET_PREFIX))
        .join(dir)
        .join(file);
    if let Ok(bytes) = std::fs::read(&app_override) {
        let raw_hash = asset_hash(&bytes);
        return Some(ResolvedAsset {
            bytes: Cow::Owned(bytes),
            raw_hash,
            allow_precompressed: false,
            embedded: false,
        });
    }

    // Mirror `laravel::embed!`: when `APP_DEBUG` is on and `dist` exists on disk, read fresh
    // from disk (uncompressed) so edits never mismatch compile-time compressed siblings.
    if debug {
        let dist_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
        if dist_dir.is_dir() {
            let bytes = std::fs::read(dist_dir.join(dir).join(file)).ok()?;
            let raw_hash = asset_hash(&bytes);
            return Some(ResolvedAsset {
                bytes: Cow::Owned(bytes),
                raw_hash,
                allow_precompressed: false,
                embedded: false,
            });
        }
    }

    let embedded_key = format!("{dir}/{file}");
    let bytes = dist().get(&embedded_key)?;
    let raw_hash = cached_embedded_hash(&format!("raw:{embedded_key}"), bytes);
    Some(ResolvedAsset {
        bytes: Cow::Borrowed(bytes),
        raw_hash,
        allow_precompressed: !debug,
        embedded: true,
    })
}

/// Computes the `?id=<hash>` URL for a built SPA asset using the same lookup as [`asset`], so
/// application overrides and debug disk edits always receive a matching cache-busting query.
fn asset_url_for(file: &str) -> String {
    let config = laravel::config();
    let resolved = resolve_raw_asset("app", file, &config.app.base_path, config.app.debug);
    app_url(file, resolved.as_ref().map(|resolved| resolved.raw_hash.as_str()))
}

/// The URL of a file under `app/`, with `?id=` when its hash is known.
fn app_url(file: &str, id: Option<&str>) -> String {
    match id {
        Some(id) => format!("{}/app/{file}?id={id}", super::ASSET_PREFIX),
        None => format!("{}/app/{file}", super::ASSET_PREFIX),
    }
}

fn is_plain_asset_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

fn asset_content_type(file: &str) -> &'static str {
    if file.ends_with(".js") || file.ends_with(".mjs") {
        "text/javascript; charset=utf-8"
    } else if file.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if file.ends_with(".svg") {
        "image/svg+xml"
    } else if file.ends_with(".woff2") {
        "font/woff2"
    } else if file.ends_with(".woff") {
        "font/woff"
    } else if file.ends_with(".png") {
        "image/png"
    } else if file.ends_with(".webp") {
        "image/webp"
    } else if file.ends_with(".avif") {
        "image/avif"
    } else if file.ends_with(".gif") {
        "image/gif"
    } else if file.ends_with(".jpg") || file.ends_with(".jpeg") {
        "image/jpeg"
    } else if file.ends_with(".ico") {
        "image/x-icon"
    } else if file.ends_with(".wasm") {
        "application/wasm"
    } else if file.ends_with(".json") || file.ends_with(".map") {
        "application/json; charset=utf-8"
    } else if file.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

/// Matches `laravel_core::embed::hash`: first 8 bytes of SHA-256 as lowercase hex.
pub(super) fn asset_hash(contents: &[u8]) -> String {
    hex::encode(&sha2::Sha256::digest(contents)[..8])
}

/// Lazily caches hashes of immutable compile-time embedded bytes so requests never re-hash them.
pub(super) fn cached_embedded_hash(key: &str, contents: &'static [u8]) -> String {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(existing) = guard.get(key)
    {
        return existing.clone();
    }
    let computed = asset_hash(contents);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key.to_owned(), computed.clone());
    }
    computed
}

/// Quote-aware RFC 9110 §13.1.2 `If-None-Match` comparison over raw header bytes so valid
/// `obs-text` in one tag never drops other tags on the same line, and commas inside quotes never
/// split a tag.
pub(super) fn if_none_match_matches(bytes: &[u8], current_etag: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'*' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j == bytes.len() || bytes[j] == b',' {
                return true;
            }
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        let start = i;
        if bytes[i..].starts_with(b"W/") {
            i += 2;
        }
        if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let token = &bytes[start..i];
            let strong = token.strip_prefix(b"W/").unwrap_or(token);
            if strong == current_etag {
                return true;
            }
        } else {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Br,
    Gzip,
    Identity,
}

fn negotiate_encoding(request: &Request, has_br: bool, has_gzip: bool) -> Option<Encoding> {
    let header_values = request
        .headers()
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    parse_accept_encoding(&header_values, has_br, has_gzip)
}

/// RFC 9110 §12.5.3 content-coding negotiation across the actually available representations
/// (`br`, `gzip`, `identity`). Honors explicit `q=0` exclusions (including `identity;q=0` and
/// `*;q=0`), ranks available codings by quality (preferring `br` > `gzip` > `identity` on ties),
/// and returns `None` (`406 Not Acceptable`) when the client refuses every available representation.
fn parse_accept_encoding(header: &str, has_br: bool, has_gzip: bool) -> Option<Encoding> {
    if header.trim().is_empty() {
        return Some(Encoding::Identity);
    }

    let mut br: Option<f32> = None;
    let mut gzip: Option<f32> = None;
    let mut identity: Option<f32> = None;
    let mut wildcard: Option<f32> = None;

    for raw_item in header.split(',') {
        let mut parts = raw_item.split(';');
        let coding = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        if coding.is_empty() {
            continue;
        }
        let mut q: f32 = 1.0;
        let mut valid = true;
        for param in parts {
            let Some((k, v)) = param.split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("q") {
                match parse_qvalue(v.trim()) {
                    Some(parsed) => q = parsed,
                    None => valid = false,
                }
            }
        }
        if !valid {
            continue;
        }
        match coding.as_str() {
            "br" => br = Some(br.map_or(q, |cur| cur.max(q))),
            "gzip" | "x-gzip" => gzip = Some(gzip.map_or(q, |cur| cur.max(q))),
            "identity" => identity = Some(identity.map_or(q, |cur| cur.max(q))),
            "*" => wildcard = Some(wildcard.map_or(q, |cur| cur.max(q))),
            _ => {}
        }
    }

    let br_q = if has_br { br.or(wildcard).unwrap_or(0.0) } else { 0.0 };
    let gzip_q = if has_gzip {
        gzip.or(wildcard).unwrap_or(0.0)
    } else {
        0.0
    };
    // Per RFC 9110 §12.5.3, `identity` is acceptable unless explicitly excluded (`identity;q=0` or `*;q=0`).
    let id_q = identity.or(wildcard).unwrap_or(0.001);

    let candidates = [
        (Encoding::Br, br_q),
        (Encoding::Gzip, gzip_q),
        (Encoding::Identity, id_q),
    ];
    candidates
        .into_iter()
        .filter(|(_, q)| *q > 0.0)
        .max_by(|(a_enc, a_q), (b_enc, b_q)| {
            a_q.total_cmp(b_q).then_with(|| {
                let rank = |e: &Encoding| match e {
                    Encoding::Br => 2,
                    Encoding::Gzip => 1,
                    Encoding::Identity => 0,
                };
                rank(a_enc).cmp(&rank(b_enc))
            })
        })
        .map(|(enc, _)| enc)
}

/// Strict RFC 9110 §12.4.2 qvalue grammar: `( "0" [ "." 0*3DIGIT ] ) / ( "1" [ "." 0*3("0") ] )`.
fn parse_qvalue(s: &str) -> Option<f32> {
    let bytes = s.as_bytes();
    match bytes.first().copied()? {
        b'0' => {
            if bytes.len() == 1 {
                return Some(0.0);
            }
            if bytes[1] != b'.' || bytes.len() > 5 || !bytes[2..].iter().all(u8::is_ascii_digit) {
                return None;
            }
            s.parse::<f32>().ok()
        }
        b'1' => {
            if bytes.len() == 1 {
                return Some(1.0);
            }
            if bytes[1] != b'.' || bytes.len() > 5 || !bytes[2..].iter().all(|&b| b == b'0') {
                return None;
            }
            Some(1.0)
        }
        _ => None,
    }
}

/// The Vite bundle (`ui/` builds into `dist/app/` and `dist-compressed/app/`, which git ignores).
const BUNDLE_JS: &str = "app/app.js";
const BUNDLE_JS_FILE: &str = "app.js";
const BUNDLE_CSS_FILE: &str = "app.css";

/// The page served when this binary was built without the bundle (a git or path dependency whose
/// checkout never ran the UI build): it says how to build it. In English, since the catalogs come
/// with the bundle. It still gets the bootstrap, so everything that reads the shell's bootstrap
/// works without a build. Never served as a file.
const UNBUILT_SHELL: &str = include_str!("shell/unbuilt.html");

/// Whether this binary embeds the browser bundle.
pub(crate) fn bundle_built() -> bool {
    dist().get(BUNDLE_JS).is_some()
}

/// The shell to send: the built one when the bundle is embedded, else the page that explains it
/// isn't.
fn shell_for(built: bool, render: impl FnOnce() -> String) -> String {
    if built { render() } else { UNBUILT_SHELL.to_owned() }
}

/// The element the SPA reads its bootstrap object from (`ui/src/api/client.ts`).
const BOOTSTRAP_ID: &str = "backroom-bootstrap";

/// Applies the saved theme (`ui/src/lib/theme.ts`) before the first paint, so a dark page never
/// flashes light. The SPA applies it again when it starts, so a page whose CSP blocks this script
/// only loses the head start. The file is the script exactly as inlined (no trailing newline), and
/// the UI build ships the same bytes to other servers, so a CSP hash of it matches both.
const THEME_SCRIPT: &str = include_str!("shell/theme.js");

/// Starts the first `GET {apiBase}/schema` request as soon as the shell parses so it overlaps with
/// `app.js` download and execution (`ui/src/api/client.ts::loadManifest` adopts the matching
/// promise once). Scoped inside an IIFE so no temporary variables leak onto `window`, carried in
/// its own `<script>` tag so `THEME_SCRIPT`'s CSP hash stays unchanged, and listens on the
/// `backroom` `BroadcastChannel` before fetching so an identity change invalidates the handle.
const PREFETCH_SCHEMA_SCRIPT: &str = include_str!("shell/schema-prefetch.js");

/// ` nonce="…"`, or nothing without a nonce.
fn nonce_attr(nonce: Option<&str>) -> String {
    nonce
        .map(|nonce| format!(" nonce=\"{}\"", escape_html(nonce)))
        .unwrap_or_default()
}

/// The bundle's URLs a shell links: the stylesheet, the script, the fonts to preload and the chunks
/// the script loads up front.
struct ShellAssets {
    stylesheet: String,
    script: String,
    fonts: Vec<String>,
    /// `modulepreload`ed beside the script, so they download with it instead of after it.
    modules: Vec<String>,
}

impl ShellAssets {
    /// The URLs this server serves. Each carries its file's `?id=<hash>` from the same lookup
    /// [`asset`] uses, so cached responses are `immutable` and application overrides match.
    fn served(locale: &str) -> Self {
        Self {
            stylesheet: asset_url_for(BUNDLE_CSS_FILE),
            script: asset_url_for(BUNDLE_JS_FILE),
            fonts: font_urls(locale),
            modules: preload_urls(),
        }
    }
}

/// The chunks the embedded `app.js` loads up front, by URL (a chunk's name holds its content hash,
/// so it needs no `?id=`). None while another `app.js` is served (an application override, or the
/// debug disk copy): its chunks may have other names.
fn preload_urls() -> Vec<String> {
    let config = laravel::config();
    let embedded = resolve_raw_asset("app", BUNDLE_JS_FILE, &config.app.base_path, config.app.debug)
        .is_some_and(|resolved| resolved.embedded);
    if !embedded {
        return Vec::new();
    }
    crate::distribution::preload_app_files()
        .iter()
        .map(|file| app_url(file, None))
        .collect()
}

/// The HTML shell around the built bundle, linking `assets`. Until the first render (which waits
/// for the catalog) `#root` holds a spinner with no text: its name is `loading` (the label).
fn built_shell(brand: &str, locale: &str, loading: &str, nonce: Option<&str>, assets: &ShellAssets) -> String {
    let fonts: String = assets
        .fonts
        .iter()
        .map(|url| {
            format!(
                "<link rel=\"preload\" href=\"{}\" as=\"font\" type=\"font/woff2\" crossorigin>",
                escape_html(url)
            )
        })
        .collect();
    let nonce = nonce_attr(nonce);
    let modules: String = assets
        .modules
        .iter()
        .map(|url| format!("<link rel=\"modulepreload\" href=\"{}\"{nonce}>", escape_html(url)))
        .collect();
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title>{fonts}{modules}<link rel=\"stylesheet\" href=\"{}\"{nonce}></head>\
         <body><div id=\"root\"><div class=\"br-boot\" role=\"status\" aria-label=\"{}\"><span class=\"br-boot-spinner\"></span></div></div>\
         <script type=\"module\" src=\"{}\"{nonce}></script></body></html>",
        escape_html(locale),
        escape_html(brand),
        escape_html(&assets.stylesheet),
        escape_html(loading),
        escape_html(&assets.script)
    )
}

/// The webfont `app.css` declares for Latin text, and the one for Cyrillic.
const FONT_LATIN: &str = "inter-latin.woff2";
const FONT_CYRILLIC: &str = "inter-cyrillic.woff2";

/// Languages whose interface text is Cyrillic, so their pages need the Cyrillic font from the start.
const CYRILLIC_LANGUAGES: [&str; 8] = ["ru", "uk", "be", "bg", "sr", "mk", "kk", "ky"];

/// The fonts the first render needs: the Latin face always, and the Cyrillic one too in a Cyrillic
/// language. The shell preloads them, so they are fetched alongside `app.js` rather than after the
/// stylesheet is applied, and text doesn't reflow when the fallback face is swapped out. The URLs
/// are exactly the stylesheet's (`?id=<hash>`), so the preloaded response is the one the
/// stylesheet uses. A build without the fonts preloads none.
fn font_urls(locale: &str) -> Vec<String> {
    let language = locale.split(['-', '_']).next().unwrap_or(locale).to_ascii_lowercase();
    let cyrillic = CYRILLIC_LANGUAGES.contains(&language.as_str());
    let config = laravel::config();
    [FONT_LATIN, FONT_CYRILLIC]
        .into_iter()
        .filter(|file| *file == FONT_LATIN || cyrillic)
        .filter_map(|file| {
            let resolved = resolve_raw_asset("app", file, &config.app.base_path, config.app.debug)?;
            Some(app_url(file, Some(&resolved.raw_hash)))
        })
        .collect()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Inserts `noindex, nofollow`, the bootstrap object as JSON data and the theme and prefetch
/// scripts with `nonce` before the shell's first stylesheet (or before `</head>`, or at the start):
/// an inline script after a stylesheet waits for it to load, so this way the schema request starts
/// while `app.css` is still downloading. Then, before `</head>`, the app's stylesheets (after
/// `app.css`) and one `async` module tag per extension entry module, nonced like `app.js`, so
/// neither the SPA nor an extension waits for the other. The JSON escapes `<`, `>`, and `&`, so it
/// can never close its element.
fn inject_bootstrap(
    html: &str,
    bootstrap: &impl serde::Serialize,
    stylesheets: &[String],
    modules: &[String],
    nonce: Option<&str>,
) -> String {
    let payload = serde_json::to_string(bootstrap)
        .unwrap_or_default()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    let nonce = nonce_attr(nonce);
    let sheets: String = stylesheets
        .iter()
        .map(|url| {
            format!(
                "<link rel=\"stylesheet\" href=\"{}\"{nonce} data-backroom-stylesheet>",
                escape_html(url)
            )
        })
        .collect();
    let scripts: String = modules
        .iter()
        .map(|url| {
            format!(
                "<script type=\"module\" async src=\"{}\"{nonce}></script>",
                escape_html(url)
            )
        })
        .collect();
    let early = format!(
        "<meta name=\"robots\" content=\"noindex, nofollow\">\
         <script type=\"application/json\" id=\"{BOOTSTRAP_ID}\">{payload}</script>\
         <script{nonce}>{THEME_SCRIPT}</script>\
         <script{nonce}>{PREFETCH_SCHEMA_SCRIPT}</script>"
    );
    let late = format!("{sheets}{scripts}");
    let head_end = html.find("</head>");
    let first_sheet = html
        .find("<link rel=\"stylesheet\"")
        .filter(|at| head_end.is_none_or(|end| *at < end));
    match (first_sheet, head_end) {
        (Some(sheet), Some(end)) => format!("{}{early}{}{late}{}", &html[..sheet], &html[sheet..end], &html[end..]),
        (None, Some(end)) => format!("{}{early}{late}{}", &html[..end], &html[end..]),
        (_, None) => format!("{early}{late}{html}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_shell_runs_under_a_strict_csp() {
        let html = inject_bootstrap(
            "<html><head></head><body></body></html>",
            &json!({ "brand": "</script><script>alert(1)</script>" }),
            &[],
            &["/vendor/backroom/ext/main/geo/geo.js?id=0123456789abcdef".to_owned()],
            Some("n0nce"),
        );
        assert!(
            html.contains(r#"<script type="module" async src="/vendor/backroom/ext/main/geo/geo.js?id=0123456789abcdef" nonce="n0nce"></script>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<script type="application/json" id="backroom-bootstrap">"#),
            "{html}"
        );
        assert!(!html.contains("window.__BACKROOM__"), "no executable bootstrap: {html}");
        assert!(!html.contains("</script><script>"), "{html}");
        assert!(
            html.contains(r#"<meta name="robots" content="noindex, nofollow">"#),
            "{html}"
        );
        assert!(
            html.contains(&format!("<script nonce=\"n0nce\">{THEME_SCRIPT}</script>")),
            "theme script keeps its own tag and CSP hash: {html}"
        );
        assert!(
            html.contains("<script nonce=\"n0nce\">(function(){") && html.contains("__backroomSchemaPrefetch"),
            "prefetch script is IIFE-scoped in its own nonced tag: {html}"
        );
        // Every remaining inline script carries the nonce.
        for (index, _) in html.match_indices("<script") {
            let tag = &html[index..index + html[index..].find('>').unwrap()];
            assert!(
                tag.contains("type=\"application/json\"") || tag.contains("src=") || tag.contains("nonce=\"n0nce\""),
                "{tag}"
            );
        }
        let payload_start = html.find("id=\"backroom-bootstrap\">").unwrap() + "id=\"backroom-bootstrap\">".len();
        let payload_end = payload_start + html[payload_start..].find("</script>").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&html[payload_start..payload_end]).unwrap();
        assert_eq!(parsed["brand"], "</script><script>alert(1)</script>");
    }

    /// The shell's inline scripts are the files in `shell/`, byte for byte: these are the hashes of
    /// the scripts as they were inlined before they moved into files, so moving them changed nothing
    /// and any later edit shows up here (and in a server's CSP hash of them).
    #[test]
    fn the_snippets_keep_their_bytes() {
        let sha = |text: &str| hex::encode(sha2::Sha256::digest(text.as_bytes()));
        assert_eq!(
            sha(THEME_SCRIPT),
            "3eaaac5862c3481c12d5b49a75b682ede5f0ba41045ffe102b0c4693a19a34be"
        );
        assert_eq!(
            sha(PREFETCH_SCHEMA_SCRIPT),
            "e074529ddc1aa10f7df7b908602940ef467b7da7f385667b90d5631558cc2a30"
        );
        for snippet in [THEME_SCRIPT, PREFETCH_SCHEMA_SCRIPT] {
            assert!(
                !snippet.ends_with(char::is_whitespace) && !snippet.starts_with(char::is_whitespace),
                "a snippet file must hold the script alone, without a trailing newline: {snippet:?}"
            );
        }
    }

    /// The shell links exactly the URLs it is given, escaped, with the nonce on the stylesheet and
    /// the module but not on the font preloads.
    #[test]
    fn the_shell_links_the_given_urls() {
        let assets = ShellAssets {
            stylesheet: "/s.css?id=1&x".to_owned(),
            script: "/a.js?id=2".to_owned(),
            fonts: vec!["/f1.woff2?id=3".to_owned(), "/f2\"<.woff2".to_owned()],
            modules: vec!["/core-AbCd1234.js".to_owned()],
        };
        let html = built_shell("B<r>and", "ru", "Loading", Some("n0nce"), &assets);
        assert!(html.contains(r#"<html lang="ru">"#), "{html}");
        assert!(html.contains("<title>B&lt;r&gt;and</title>"), "{html}");
        assert!(
            html.contains(r#"<link rel="stylesheet" href="/s.css?id=1&amp;x" nonce="n0nce">"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<script type="module" src="/a.js?id=2" nonce="n0nce"></script>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<link rel="preload" href="/f1.woff2?id=3" as="font" type="font/woff2" crossorigin><link rel="preload" href="/f2&quot;&lt;.woff2" as="font" type="font/woff2" crossorigin><link rel="modulepreload" href="/core-AbCd1234.js" nonce="n0nce"><link rel="stylesheet""#),
            "{html}"
        );
        let none = built_shell(
            "B",
            "en",
            "L",
            None,
            &ShellAssets {
                fonts: vec![],
                modules: vec![],
                ..assets
            },
        );
        assert!(!none.contains("nonce=") && !none.contains("preload"), "{none}");
    }

    /// Without a known hash (the file isn't built) a URL is the plain path under the prefix.
    #[test]
    fn app_urls_sit_under_the_asset_prefix() {
        assert_eq!(app_url("app.css", None), "/vendor/backroom/app/app.css");
        assert_eq!(
            app_url("app.js", Some("0123456789abcdef")),
            "/vendor/backroom/app/app.js?id=0123456789abcdef"
        );
        assert_eq!(super::super::ASSET_PREFIX, "/vendor/backroom");
    }

    /// The shell a second server serves, rendered here by the functions that render the real one:
    /// a change to the shell's structure changes this file. Placeholders stand for the files' ids
    /// and the nonce. `UPDATE_GOLDEN=1` rewrites it.
    #[test]
    fn the_example_shell_is_the_real_one() {
        let brand = "Backroom";
        let locale = "en";
        let loading = loading_label(None, brand);
        let assets = ShellAssets {
            stylesheet: app_url(BUNDLE_CSS_FILE, Some("{{app.css}}")),
            script: app_url(BUNDLE_JS_FILE, Some("{{app.js}}")),
            fonts: vec![app_url(FONT_LATIN, Some("{{inter-latin.woff2}}"))],
            // The chunks' names change with every build: the guide says where their preloads go.
            modules: vec![],
        };
        let shell = built_shell(brand, locale, &loading, Some("{{nonce}}"), &assets);
        let bootstrap = Bootstrap {
            panel: "main".to_owned(),
            api_base: "/admin/api/v2".to_owned(),
            assets_base: super::super::ASSET_PREFIX,
            web_path: "/admin".to_owned(),
            brand: brand.to_owned(),
            logout_url: Some("/logout".to_owned()),
            logo: None,
            accent: None,
            environment: None,
            session_key: Some("{{session_key}}".to_owned()),
            identity: Some("{{identity}}".to_owned()),
            schema_etag: Some("{{schema_etag}}".to_owned()),
            locale: locale.to_owned(),
            locales: vec![crate::wire::bootstrap::LocaleChoice {
                locale: "en".into(),
                name: "English".into(),
            }],
            catalog_url: None,
            loading_label: loading,
            panels: None,
            banner: None,
            extensions: None,
        };
        let rendered = inject_bootstrap(&shell, &bootstrap, &[], &[], Some("{{nonce}}"));
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http/shell/example.html");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&path, &rendered).unwrap();
            return;
        }
        let golden = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            golden == rendered,
            "src/http/shell/example.html is stale: run `UPDATE_GOLDEN=1 cargo test -p backroom --lib the_example_shell` and review its diff\n{rendered}"
        );
    }

    /// Without the bundle the shell is the page that says how to build it, with the bootstrap, so
    /// everything that reads the shell's bootstrap works on a clean checkout.
    #[test]
    fn an_unbuilt_bundle_explains_itself() {
        let page = shell_for(false, || panic!("no bundle, no built shell"));
        assert!(page == UNBUILT_SHELL);
        assert!(
            page.contains("<code>cd ui &amp;&amp; npm ci &amp;&amp; npm run build</code>")
                && page.contains("then rebuild your app"),
            "{page}"
        );
        let html = inject_bootstrap(&page, &json!({ "brand": "B" }), &[], &[], None);
        assert!(
            html.contains(r#"<script type="application/json" id="backroom-bootstrap">{"brand":"B"}</script>"#),
            "{html}"
        );
        assert!(shell_for(true, || "built".to_owned()) == "built");
    }

    /// The embedding guide lists the languages that preload the Cyrillic font, for a server that
    /// renders its own shell; it must name exactly the ones this shell does.
    #[test]
    fn the_embedding_guide_names_the_cyrillic_languages() {
        let guide = include_str!("../../docs/embedding.md");
        let line = guide
            .lines()
            .find(|line| line.contains("`inter-cyrillic.woff2` too for"))
            .expect("the guide's font preload rule");
        let (_, list) = line.split_once("too for").expect("the language list");
        let (list, _) = list.split_once('(').unwrap_or((list, ""));
        let named: Vec<&str> = list.split('`').skip(1).step_by(2).collect();
        assert_eq!(named, CYRILLIC_LANGUAGES, "{line}");
    }

    #[test]
    fn bootstrap_is_injected_and_escaped() {
        let html = inject_bootstrap(
            "<html><head></head></html>",
            &json!({ "brand": "</script><x>" }),
            &[],
            &[],
            None,
        );
        assert!(html.contains("backroom-bootstrap"));
        assert!(!html.contains("</script><x>"));
        assert!(!html.contains("nonce="), "no nonce, no attribute: {html}");
        assert!(html.find("backroom-bootstrap").unwrap() < html.find("</head>").unwrap());
    }

    /// A refusal leaves a panel out quietly; an error, a panic or a timeout warns.
    #[test]
    fn only_a_broken_resolver_warns() {
        use crate::context::BackroomError;
        let panic: Box<dyn std::any::Any + Send> = Box::new("bug");
        assert_eq!(admission(Some(Ok(Ok(())))), Ok(true));
        assert_eq!(
            admission::<()>(Some(Ok(Err(BackroomError::Unauthenticated)))),
            Ok(false)
        );
        assert_eq!(admission::<()>(Some(Ok(Err(BackroomError::forbidden())))), Ok(false));
        let failed = admission::<()>(Some(Ok(Err(BackroomError::Internal("down".to_owned())))));
        assert!(
            failed.as_ref().is_err_and(|why| why.starts_with("failed")),
            "{failed:?}"
        );
        assert_eq!(admission::<()>(Some(Err(panic))), Err("panicked".to_owned()));
        assert_eq!(admission::<()>(None), Err("took longer than 2 s".to_owned()));
    }

    /// The app's stylesheets, in order, after `app.css`, nonced and escaped.
    #[test]
    fn stylesheets_follow_the_bundle() {
        let html = inject_bootstrap(
            "<html><head><link rel=\"stylesheet\" href=\"/vendor/backroom/app/app.css\"></head></html>",
            &json!({}),
            &[
                "/brand/a.css".to_owned(),
                "https://cdn.example.com/b.css?x=\"<y>".to_owned(),
            ],
            &[],
            Some("n0nce"),
        );
        let app = html.find("app.css").unwrap();
        let prefetch = html.find("__backroomSchemaPrefetch").unwrap();
        let first = html.find("/brand/a.css").unwrap();
        let second = html.find("cdn.example.com").unwrap();
        // The prefetch runs before any stylesheet can hold it up.
        assert!(prefetch < app && app < first && first < second, "{html}");
        assert!(
            html.contains(r#"<link rel="stylesheet" href="/brand/a.css" nonce="n0nce" data-backroom-stylesheet>"#),
            "{html}"
        );
        assert!(html.contains("b.css?x=&quot;&lt;y&gt;\" nonce"), "{html}");
        assert!(!html.contains("<y>"), "{html}");
    }

    /// The extension modules come last, after the app's stylesheets, `async`, nonced and
    /// escaped, in order.
    #[test]
    fn extension_modules_follow_the_stylesheets() {
        let html = inject_bootstrap(
            "<html><head></head></html>",
            &json!({}),
            &["/brand/a.css".to_owned()],
            &[
                "/vendor/backroom/ext/main/a/a.js?id=1".to_owned(),
                "/x\"<y>.js".to_owned(),
            ],
            Some("n0nce"),
        );
        let sheet = html.find("/brand/a.css").unwrap();
        let first = html.find("/ext/main/a/a.js").unwrap();
        let second = html.find("/x&quot;").unwrap();
        assert!(sheet < first && first < second, "{html}");
        assert!(
            html.contains(
                r#"<script type="module" async src="/vendor/backroom/ext/main/a/a.js?id=1" nonce="n0nce"></script>"#
            ),
            "{html}"
        );
        assert!(!html.contains("<y>"), "{html}");
        let none = inject_bootstrap("<html><head></head></html>", &json!({}), &[], &[], None);
        assert!(!none.contains("type=\"module\""), "{none}");
    }

    #[test]
    fn accept_encoding_negotiation_respects_quality_availability_and_exclusions() {
        assert_eq!(parse_accept_encoding("", true, true), Some(Encoding::Identity));
        assert_eq!(
            parse_accept_encoding("gzip, deflate, br", true, true),
            Some(Encoding::Br)
        );
        assert_eq!(
            parse_accept_encoding("gzip, deflate, br", false, true),
            Some(Encoding::Gzip)
        );
        assert_eq!(
            parse_accept_encoding("gzip, deflate, br", false, false),
            Some(Encoding::Identity)
        );
        assert_eq!(parse_accept_encoding("gzip, deflate", true, true), Some(Encoding::Gzip));
        assert_eq!(parse_accept_encoding("x-gzip", true, true), Some(Encoding::Gzip));
        assert_eq!(parse_accept_encoding("br;q=0, gzip", true, true), Some(Encoding::Gzip));
        assert_eq!(
            parse_accept_encoding("br;q=0, gzip;q=0", true, true),
            Some(Encoding::Identity)
        );
        assert_eq!(
            parse_accept_encoding("br;q=0.5, gzip;q=1.0", true, true),
            Some(Encoding::Gzip)
        );
        assert_eq!(
            parse_accept_encoding("br;q=0.8, gzip;q=0.8", true, true),
            Some(Encoding::Br)
        );
        assert_eq!(
            parse_accept_encoding("identity;q=1.0, br;q=0.5", true, true),
            Some(Encoding::Identity)
        );
        assert_eq!(parse_accept_encoding("*;q=0", true, true), None);
        assert_eq!(
            parse_accept_encoding("br;q=0, gzip;q=0, identity;q=0", true, true),
            None
        );
        assert_eq!(parse_accept_encoding("br, identity;q=0", false, false), None);
        assert_eq!(parse_accept_encoding("br;q=0, *", true, true), Some(Encoding::Gzip));
        assert_eq!(
            parse_accept_encoding("br;q=1e0, gzip", true, true),
            Some(Encoding::Gzip)
        );
        assert_eq!(
            parse_accept_encoding("zstd, deflate", true, true),
            Some(Encoding::Identity)
        );
    }

    #[test]
    fn if_none_match_is_quote_aware() {
        assert!(if_none_match_matches(b"*", b"\"abc\""));
        assert!(if_none_match_matches(b"\"abc\"", b"\"abc\""));
        assert!(if_none_match_matches(b"W/\"abc\"", b"\"abc\""));
        assert!(if_none_match_matches(b"\"other\", \"abc\"", b"\"abc\""));
        assert!(
            if_none_match_matches(b"\"\xfe\", \"abc\"", b"\"abc\""),
            "obs-text in sibling tag keeps matching"
        );
        assert!(
            !if_none_match_matches(b"\"a,*,b\"", b"\"abc\""),
            "comma-star inside quotes is not wildcard"
        );
        assert!(!if_none_match_matches(b"\"other\"", b"\"abc\""));
    }
}
