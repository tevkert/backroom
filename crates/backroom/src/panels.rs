//! Several panels in one application.
//!
//! Each [`BackroomPanel`](crate::BackroomPanel) stays its own service provider. During `config()`
//! every panel appends what it declared to one shared `Panels` section, so every panel's
//! `register()` sees them all: it validates the mounts before any route exists, and
//! exactly one panel registers what the application has once (migrations, commands, assets, ticks
//! and the [`PanelRegistry`]).
//!
//! A request finds its panel through [`PanelScope`], the outermost middleware of every route
//! group a panel registers, and the [`PanelRuntime`] extractor.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use laravel::http::{IntoResponse, Middleware, Next, Request, Response};
use laravel_http::axum::extract::FromRequestParts;
use laravel_http::axum::http::request::Parts;

use crate::context::{BackroomError, BackroomResult};
use crate::{Blueprint, PanelRuntime};

/// A panel's type-level marker, for resource files of one panel:
///
/// ```ignore
/// pub struct Portal;
/// impl backroom::PanelMarker for Portal { const ID: &'static str = "portal"; }
///
/// #[backroom::resource]
/// impl ModelResource<Portal> for Order { .. }
/// ```
///
/// `()` is the unmarked marker: `impl ModelResource for Order` serves every panel that discovers
/// it and has no marked impl of its own.
pub trait PanelMarker: 'static {
    /// The id of the panel the marked impl belongs to.
    const ID: &'static str;
    /// Whether this is a panel's marker (`false` only for `()`).
    #[doc(hidden)]
    const MARKED: bool = true;
}

impl PanelMarker for () {
    const ID: &'static str = "";
    const MARKED: bool = false;
}

/// The id of the panel an upgraded single-panel application keeps, and the default.
pub const DEFAULT_ID: &str = "main";

/// The default Bearer API and MCP mounts of the `main` panel.
pub(crate) const MAIN_API: &str = "/api/admin/v2";
/// The `main` panel's default Bearer API before records moved under `records/`. It answers
/// `404 api_version` while `main` keeps the default mount, so an old client can't reach a route
/// that now means something else.
pub(crate) const PREVIOUS_MAIN_API: &str = "/api/admin/v1";
pub(crate) const MAIN_MCP: &str = "/api/admin/mcp";

/// The API prefix Backroom assumes: laravel-rust 0.5.0 keeps the app's own private.
pub(crate) const API_PREFIX: &str = "/api";

/// A mount a panel may or may not declare.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mount {
    /// Not set: `main` gets its default, every other panel none.
    #[default]
    Default,
    /// Explicitly off.
    Off,
    /// At this path (as given; normalized when resolved).
    At(String),
}

impl Mount {
    fn resolve(&self, id: &str, main_default: &str) -> Option<String> {
        match self {
            Self::Default if id == DEFAULT_ID => Some(main_default.to_owned()),
            Self::Default | Self::Off => None,
            Self::At(path) => Some(normalize(path)),
        }
    }
}

/// One slash first, none last, none doubled (`/` stays `/`).
pub(crate) fn normalize(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    format!("/{}", parts.join("/"))
}

/// What one panel declared, as `config()` records it.
#[derive(Clone, Debug)]
pub(crate) struct Declared {
    pub(crate) id: String,
    pub(crate) name: String,
    /// The web path as given, or `None` for a headless panel (`.no_web()`).
    pub(crate) web: Option<String>,
    pub(crate) api: Mount,
    pub(crate) mcp: Mount,
    pub(crate) oauth: bool,
    pub(crate) personal_tokens: bool,
}

/// A panel's resolved mounts (declared ones: the environment switches don't change them).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mounts {
    /// The web path (shell, session API, catalogs, OAuth endpoints), or `None` for a headless
    /// panel ([`BackroomPanel::no_web`](crate::BackroomPanel::no_web)).
    pub web: Option<String>,
    /// The Bearer API, when declared.
    pub api: Option<String>,
    /// MCP, when declared.
    pub mcp: Option<String>,
    /// The Bearer API's previous default path, while the panel keeps the default mount.
    pub(crate) previous_api: Option<String>,
}

impl Mounts {
    /// The download-grant prefix: MCP's parent, then `/files` (`/api/admin/mcp` → `/api/admin/files`).
    pub fn grant_prefix(&self) -> Option<String> {
        self.mcp.as_deref().map(grant_prefix_of)
    }
}

pub(crate) fn grant_prefix_of(mcp: &str) -> String {
    let parent = mcp.rsplit_once('/').map_or("", |(parent, _)| parent);
    format!("{parent}/files")
}

/// The authorization-server metadata path of an issuer at `web` (RFC 8414 §3.1 path insertion).
pub(crate) fn authorization_metadata_path(web: &str) -> String {
    if web == "/" {
        "/.well-known/oauth-authorization-server".to_owned()
    } else {
        format!("/.well-known/oauth-authorization-server{web}")
    }
}

/// The protected-resource metadata path of a resource at `path` (RFC 9728 §3.1).
pub(crate) fn resource_metadata_path(path: &str) -> String {
    format!("/.well-known/oauth-protected-resource{path}")
}

/// Every panel's mounts by id, and each configuration problem with its code.
pub(crate) type Validated = (BTreeMap<String, Mounts>, Vec<(&'static str, String)>);

/// The shared configuration section every panel appends to during `config()`.
#[derive(Clone, Default)]
pub(crate) struct Panels {
    pub(crate) declared: Vec<Declared>,
    /// The panels' blueprints, in registration order (duplicates kept for the error).
    pub(crate) blueprints: Arc<Mutex<Vec<Arc<Blueprint>>>>,
    /// Claimed by the one `register()` that registers what exists once.
    pub(crate) shared: Arc<AtomicBool>,
    /// Claimed by the one `boot()` that checks every panel.
    pub(crate) booted: Arc<AtomicBool>,
    /// The validation, computed once.
    validated: Arc<OnceLock<Validated>>,
}

impl Panels {
    /// The default panel's id: `main` when declared, else the first panel's.
    pub(crate) fn default_id(&self) -> &str {
        if self.declared.iter().any(|panel| panel.id == DEFAULT_ID) {
            DEFAULT_ID
        } else {
            self.declared.first().map_or(DEFAULT_ID, |panel| panel.id.as_str())
        }
    }

    /// Every panel's mounts by panel id (a cloned builder is another panel), and every
    /// configuration problem.
    pub(crate) fn validated(&self) -> &Validated {
        self.validated.get_or_init(|| validate(&self.declared))
    }
}

/// The default panel's id for an application's configuration (`main` when no panel runs).
pub(crate) fn default_id(config: &laravel::config::Config) -> Arc<str> {
    config
        .get::<Panels>()
        .map_or_else(|| Arc::from(DEFAULT_ID), |panels| Arc::from(panels.default_id()))
}

fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= 64
        && chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Whether a marker or panel id is well formed (`[a-z][a-z0-9_-]{0,63}`).
pub(crate) fn is_valid_id(id: &str) -> bool {
    valid_id(id)
}

/// A path the router takes literally: each segment of URL-unreserved characters only (no
/// parameters, `:name` segments, queries or fragments, which the router would refuse or capture).
fn literal(path: &str) -> bool {
    path.split('/').all(|segment| {
        segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
    })
}

/// Whether `outer` equals `inner` or is a path-prefix of it.
fn covers(outer: &str, inner: &str) -> bool {
    outer == "/" || outer == inner || inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether a web path at `path` would take over the asset prefix: the prefix itself, a path below
/// it, or one of its ancestors. The root `/` is the exception: its shell is the app's fallback,
/// which runs after the prefix's own.
fn reserves_assets(path: &str) -> bool {
    let prefix = crate::http::ASSET_PREFIX;
    path != "/" && (covers(prefix, path) || covers(path, prefix))
}

/// A mount, as validation compares it.
struct Claim {
    panel: String,
    what: &'static str,
    path: String,
    /// A prefix mount (catch-all routes beneath it), or one exact route.
    prefix: bool,
}

/// Validates every declared panel at once: each panel's mounts (the first panel of
/// each id), and every problem, in check order: the ids, then each panel's paths, then each pair of
/// overlapping claims. A panel whose id is invalid or repeated, or a root `/` among several panels,
/// claims nothing (it would overlap everything); a path that breaks a rule claims nothing either,
/// while the panel's other mounts still do.
pub(crate) fn validate(declared: &[Declared]) -> Validated {
    use crate::boot::codes::{MOUNT, PANEL_ID};

    let mut problems = Vec::new();
    let mut ids: BTreeMap<&str, &str> = BTreeMap::new();
    // Per declared panel: whether it may claim (a valid id, seen for the first time).
    let mut claiming = Vec::with_capacity(declared.len());
    for panel in declared {
        if !valid_id(&panel.id) {
            problems.push((
                PANEL_ID,
                format!(
                    "panel `{}`: the id `{}` must match [a-z][a-z0-9_-]{{0,63}}",
                    panel.name, panel.id
                ),
            ));
            claiming.push(false);
            continue;
        }
        if let Some(other) = ids.insert(&panel.id, &panel.name) {
            problems.push((
                PANEL_ID,
                format!(
                    "panels `{other}` and `{}` share the id `{}`; give one of them `.id(..)`",
                    panel.name, panel.id
                ),
            ));
            claiming.push(false);
            continue;
        }
        claiming.push(true);
    }
    let lone = declared.len() == 1;
    let mut mounts = BTreeMap::new();
    let mut claims: Vec<Claim> = Vec::new();
    for (panel, claiming) in declared.iter().zip(claiming) {
        let web = panel.web.as_deref().map(normalize);
        let api = panel.api.resolve(&panel.id, MAIN_API);
        let mcp = panel.mcp.resolve(&panel.id, MAIN_MCP);
        let previous_api =
            (panel.api == Mount::Default && panel.id == DEFAULT_ID).then(|| PREVIOUS_MAIN_API.to_owned());
        let named = |what: &str, path: &str| format!("panel `{}`: the {what} `{path}`", panel.id);
        // The mounts whose path breaks a rule: reported once each, and claimed by no one.
        let mut broken: Vec<&str> = Vec::new();
        for (what, path) in [
            ("web path", web.as_ref()),
            ("API path", api.as_ref()),
            ("MCP path", mcp.as_ref()),
        ] {
            let Some(path) = path else { continue };
            if !literal(path) {
                problems.push((
                    MOUNT,
                    format!(
                        "{} must be a literal path (letters, digits, `-`, `.`, `_` and `~` in each segment)",
                        named(what, path)
                    ),
                ));
                broken.push(what);
            } else if covers("/.well-known", path) {
                problems.push((MOUNT, format!("{} can't be under /.well-known", named(what, path))));
                broken.push(what);
            } else if what == "web path" && reserves_assets(path) {
                // The panel's own routes would win over the asset prefix's fallback there, and
                // serve its shell (with cookies) for the browser's files and the paths beside them.
                problems.push((
                    MOUNT,
                    format!(
                        "{} can't be, contain or lie under {}, where backroom serves the browser's files",
                        named(what, path),
                        crate::http::ASSET_PREFIX
                    ),
                ));
                broken.push(what);
            }
        }
        for (what, path) in [("API path", api.as_ref()), ("MCP path", mcp.as_ref())] {
            let Some(path) = path else { continue };
            if !broken.contains(&what) && !path.starts_with(&format!("{API_PREFIX}/")) {
                problems.push((MOUNT, format!("{} must be under {API_PREFIX}/", named(what, path))));
                broken.push(what);
            }
        }
        // A headless panel counts as one of the several: a root shell is the app's fallback.
        let root_among_several = web.as_deref() == Some("/") && !lone;
        if root_among_several {
            problems.push((
                MOUNT,
                format!(
                    "panel `{}`: the web path `/` is only for an application with one panel",
                    panel.id
                ),
            ));
        }
        // Each needs the browser: OAuth's issuer, consent page and endpoints live under the web
        // path, and people mint personal tokens in their panel session.
        if panel.oauth && web.is_none() {
            problems.push((
                MOUNT,
                format!(
                    "panel `{}`: .oauth(..) needs a web path (its issuer, consent page and endpoints live \
                     under it); drop .no_web() or .oauth(..)",
                    panel.id
                ),
            ));
        }
        if panel.personal_tokens && web.is_none() {
            problems.push((
                MOUNT,
                format!(
                    "panel `{}`: .personal_tokens(..) needs a web path (people mint them in their panel \
                     session); drop .no_web() or .personal_tokens(..)",
                    panel.id
                ),
            ));
        }
        if (panel.oauth || panel.personal_tokens) && api.is_none() && mcp.is_none() {
            let feature = if panel.oauth {
                ".oauth(..)"
            } else {
                ".personal_tokens(..)"
            };
            problems.push((
                MOUNT,
                format!(
                    "panel `{}`: {feature} needs a Bearer API or MCP mount (`.api(..)` or `.mcp(..)`)",
                    panel.id
                ),
            ));
        }
        if !claiming {
            continue;
        }
        if root_among_several {
            mounts.insert(
                panel.id.clone(),
                Mounts {
                    web,
                    api,
                    mcp,
                    previous_api,
                },
            );
            continue;
        }
        let web_ok = web.as_ref().filter(|_| !broken.contains(&"web path"));
        let api_ok = api.as_ref().filter(|_| !broken.contains(&"API path"));
        let mcp_ok = mcp.as_ref().filter(|_| !broken.contains(&"MCP path"));
        // The lone root panel keeps its own mounts under `/`; its concrete route families
        // stay claimed, so its Bearer API or MCP can't land on its session API.
        if lone && web.as_deref() == Some("/") {
            for (what, path) in [
                ("session API", crate::http::SESSION_API),
                ("previous session API", crate::http::PREVIOUS_SESSION_API),
                ("catalogs", "/lang"),
                ("OAuth endpoints", "/oauth"),
            ] {
                claims.push(Claim {
                    panel: panel.id.clone(),
                    what,
                    path: path.to_owned(),
                    prefix: true,
                });
            }
        } else if let Some(web) = web_ok {
            claims.push(Claim {
                panel: panel.id.clone(),
                what: "web path",
                path: web.clone(),
                prefix: true,
            });
        }
        if let Some(path) = api_ok {
            claims.push(Claim {
                panel: panel.id.clone(),
                what: "API path",
                path: path.clone(),
                prefix: true,
            });
            if let Some(previous) = &previous_api {
                claims.push(Claim {
                    panel: panel.id.clone(),
                    what: "previous API path",
                    path: previous.clone(),
                    prefix: true,
                });
            }
        }
        if let Some(path) = mcp_ok {
            claims.push(Claim {
                panel: panel.id.clone(),
                what: "MCP path",
                path: path.clone(),
                // A prefix too: a resource beneath another panel's MCP resource would share it.
                prefix: true,
            });
            claims.push(Claim {
                panel: panel.id.clone(),
                what: "download-grant prefix",
                path: grant_prefix_of(path),
                prefix: true,
            });
        }
        // OAuth needs a web path (refused above without one), so nothing is claimed without it.
        if panel.oauth && web.is_some() {
            if let Some(web) = web_ok {
                claims.push(Claim {
                    panel: panel.id.clone(),
                    what: "authorization-server metadata",
                    path: authorization_metadata_path(web),
                    prefix: true,
                });
            }
            for path in api_ok.into_iter().chain(mcp_ok) {
                claims.push(Claim {
                    panel: panel.id.clone(),
                    what: "protected-resource metadata",
                    path: resource_metadata_path(path),
                    prefix: true,
                });
            }
        }
        mounts.insert(
            panel.id.clone(),
            Mounts {
                web,
                api,
                mcp,
                previous_api,
            },
        );
    }
    for (i, a) in claims.iter().enumerate() {
        for b in &claims[i + 1..] {
            let clash =
                a.path == b.path || (a.prefix && covers(&a.path, &b.path)) || (b.prefix && covers(&b.path, &a.path));
            if clash {
                problems.push((
                    MOUNT,
                    format!(
                        "panel `{}`'s {} `{}` overlaps panel `{}`'s {} `{}`",
                        a.panel, a.what, a.path, b.panel, b.what, b.path
                    ),
                ));
            }
        }
    }
    (mounts, problems)
}

/// Every panel of the application, by id.
#[derive(Clone)]
pub struct PanelRegistry {
    panels: BTreeMap<String, PanelRuntime>,
    default: String,
    /// Every panel as declared, with its occurrence (`Some(2)`, … for a repeated id), so boot can
    /// report a duplicate's own problems. The first of each id shares its state with the one
    /// `panels` serves, so what boot verifies there reaches requests.
    pub(crate) declared: Vec<(PanelRuntime, Option<usize>)>,
}

impl std::fmt::Debug for PanelRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PanelRegistry")
            .field("panels", &self.panels.keys().collect::<Vec<_>>())
            .field("default", &self.default)
            .finish()
    }
}

impl PanelRegistry {
    pub(crate) fn new(runtimes: Vec<PanelRuntime>, default: &str) -> Self {
        let mut panels = BTreeMap::new();
        let mut declared = Vec::with_capacity(runtimes.len());
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for runtime in runtimes {
            let count = seen.entry(runtime.id().to_owned()).or_default();
            *count += 1;
            let occurrence = (*count > 1).then_some(*count);
            // A duplicate id is a configuration error boot reports; the first one is served.
            if occurrence.is_none() {
                panels.insert(runtime.id().to_owned(), runtime.clone());
            }
            declared.push((runtime, occurrence));
        }
        // A key under any panel's namespace is managed, app-wide, from the start.
        let namespaces: Vec<String> = panels
            .values()
            .map(|runtime: &PanelRuntime| runtime.files().uploads.namespace.clone())
            .collect();
        for runtime in panels.values() {
            runtime.files().remember_namespaces(&namespaces);
        }
        Self {
            panels,
            default: default.to_owned(),
            declared,
        }
    }

    /// The panel `id`.
    pub fn get(&self, id: &str) -> Option<&PanelRuntime> {
        self.panels.get(id)
    }

    /// The default panel: `main`, or the first panel added when none is `main`.
    ///
    /// # Panics
    ///
    /// Never for a registry the application built (it has at least one panel).
    pub fn default_panel(&self) -> &PanelRuntime {
        self.panels
            .get(&self.default)
            .or_else(|| self.panels.values().next())
            .expect("an application's registry has a panel")
    }

    /// Every panel, by id.
    pub fn iter(&self) -> impl Iterator<Item = &PanelRuntime> {
        self.panels.values()
    }

    /// The ids, for messages.
    pub fn ids(&self) -> Vec<&str> {
        self.panels.keys().map(String::as_str).collect()
    }

    /// The panel `id`, or `NotFound`.
    pub fn named(&self, id: &str) -> BackroomResult<&PanelRuntime> {
        self.get(id).ok_or(BackroomError::NotFound)
    }
}

/// The application's panel registry.
pub(crate) async fn registry() -> BackroomResult<PanelRegistry> {
    laravel::container::resolve::<PanelRegistry>()
        .await
        .map(|registry| (*registry).clone())
        .map_err(BackroomError::from_laravel)
}

/// The panel `id` of this application.
pub(crate) async fn runtime(id: &str) -> BackroomResult<PanelRuntime> {
    registry().await?.named(id).cloned()
}

/// The default panel's id, for the runtime-free public helpers: `main` when no panel
/// runs (a database-only scope).
pub(crate) async fn default_panel_id() -> String {
    match laravel::container::resolve::<PanelRegistry>().await {
        Ok(registry) => registry.default_panel().id().to_owned(),
        Err(_) => DEFAULT_ID.to_owned(),
    }
}

/// The panel a request's route belongs to, set by [`PanelScope`].
#[derive(Clone, Debug)]
pub(crate) struct PanelTag(pub(crate) Arc<str>);

/// The outermost middleware of every route group a panel registers: tags the request with the
/// panel's id.
#[derive(Clone, Debug)]
pub struct PanelScope(pub(crate) Arc<str>);

impl Middleware for PanelScope {
    fn handle(&self, mut request: Request, next: Next) -> impl Future<Output = laravel::Result<Response>> + Send {
        let id = Arc::clone(&self.0);
        async move {
            request.extensions_mut().insert(PanelTag(id));
            Ok(next.run(request).await)
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PanelRuntime {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(PanelTag(id)) = parts.extensions.get::<PanelTag>().cloned() else {
            tracing::error!(path = %parts.uri.path(), "backroom: a panel route has no PanelScope");
            return Err(BackroomError::Internal("this route belongs to no panel".to_owned()).into_response());
        };
        let registry = laravel::container::resolve::<PanelRegistry>()
            .await
            .map_err(|error| BackroomError::from_laravel(error).into_response())?;
        registry.get(&id).cloned().ok_or_else(|| {
            tracing::error!(panel = %id, "backroom: a route's panel isn't registered");
            BackroomError::Internal("this route's panel isn't registered".to_owned()).into_response()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(id: &str, web: &str) -> Declared {
        Declared {
            id: id.to_owned(),
            name: id.to_owned(),
            web: Some(web.to_owned()),
            api: Mount::Default,
            mcp: Mount::Default,
            oauth: false,
            personal_tokens: false,
        }
    }

    /// The mounts of panels that validate.
    fn valid(panels: &[Declared]) -> BTreeMap<String, Mounts> {
        let (mounts, problems) = validate(panels);
        assert!(problems.is_empty(), "{problems:?}");
        mounts
    }

    /// The problems of panels that don't.
    fn problems(panels: &[Declared]) -> Vec<String> {
        let (_, problems) = validate(panels);
        assert!(!problems.is_empty(), "the panels validate");
        problems.into_iter().map(|(_, problem)| problem).collect()
    }

    #[test]
    fn main_keeps_its_mounts_and_others_are_session_only() {
        let mounts = valid(&[panel("main", "/admin"), panel("portal", "/portal")]);
        assert_eq!(mounts["main"].api.as_deref(), Some("/api/admin/v2"));
        assert_eq!(mounts["main"].mcp.as_deref(), Some("/api/admin/mcp"));
        assert_eq!(mounts["main"].grant_prefix().as_deref(), Some("/api/admin/files"));
        assert_eq!(mounts["portal"].api, None);
        assert_eq!(mounts["portal"].mcp, None);
        // Only a default Bearer mount keeps answering at its previous path.
        assert_eq!(mounts["main"].previous_api.as_deref(), Some("/api/admin/v1"));
        assert_eq!(mounts["portal"].previous_api, None);
        let mut moved = panel("main", "/admin");
        moved.api = Mount::At("/api/ops/v1".to_owned());
        assert_eq!(valid(&[moved])["main"].previous_api, None);
    }

    /// A panel can't sit at, under or around the asset prefix, whatever its spelling; the root
    /// and paths that only share letters with it can.
    #[test]
    fn the_asset_prefix_is_reserved() {
        for web in [
            "/vendor",
            "/vendor/",
            "/vendor/backroom",
            "/vendor/backroom/",
            "/vendor/backroom/x",
        ] {
            let found = problems(&[panel("main", web)]).join("\n");
            assert!(
                found.contains("panel `main`: the web path `")
                    && found.contains("/vendor/backroom, where backroom serves"),
                "{web}: {found}"
            );
        }
        for web in [
            "/",
            "/admin",
            "/vendors",
            "/vendor-admin",
            "/vendor/backroomx",
            "/vendorx/backroom",
        ] {
            valid(&[panel("main", web)]);
        }
    }

    #[test]
    fn refusals() {
        let refused = |panels: &[Declared], needle: &str| {
            let error = problems(panels).join("\n");
            assert!(error.contains(needle), "{error}");
        };
        refused(&[panel("main", "/admin"), panel("main", "/other")], "share the id");
        // A copy claims nothing, so it doesn't overlap itself.
        assert_eq!(
            problems(&[panel("main", "/admin"), panel("main", "/admin")]).len(),
            1,
            "only the shared id"
        );
        refused(&[panel("Main", "/admin")], "must match");
        refused(
            &[panel("main", "/admin"), panel("support", "/admin/support")],
            "overlaps",
        );
        refused(&[panel("main", "/admin"), panel("support", "/admin")], "overlaps");
        refused(
            &[panel("main", "/"), panel("support", "/support")],
            "only for an application with one panel",
        );
        // A root among several claims nothing, so it's the root rule alone.
        assert_eq!(problems(&[panel("main", "/"), panel("support", "/support")]).len(), 1);
        refused(&[panel("main", "/teams/{org}")], "literal");
        refused(&[panel("main", "/teams/:org")], "literal");
        refused(&[panel("main", "/admin?x=1")], "literal");
        let mut colon = panel("main", "/admin");
        colon.api = Mount::At("/api/:team".to_owned());
        refused(&[colon], "literal");
        refused(&[panel("main", "/.well-known/x")], "/.well-known");
        let mut api = panel("support", "/support");
        api.api = Mount::At("/api/admin".to_owned());
        refused(&[panel("main", "/admin"), api], "overlaps");
        let mut outside = panel("support", "/support");
        outside.api = Mount::At("/internal/v1".to_owned());
        refused(&[outside], "must be under /api/");
        let mut session_only = panel("portal", "/portal");
        session_only.oauth = true;
        refused(&[session_only], "needs a Bearer API or MCP");
        // A second panel at the first panel's generated metadata path.
        let mut oauth = panel("main", "/admin");
        oauth.oauth = true;
        let mut sneaky = panel("support", "/support");
        sneaky.mcp = Mount::At("/api/support/mcp".to_owned());
        valid(&[oauth.clone(), sneaky]);
        refused(
            &[oauth, panel("x", "/.well-known/oauth-authorization-server/admin")],
            "/.well-known",
        );
    }

    /// A panel route without `PanelScope` is a bug, answered `500`.
    #[tokio::test]
    async fn a_route_without_a_panel_scope_is_a_500() {
        let (mut parts, ()) = laravel_http::axum::http::Request::new(()).into_parts();
        let rejection = PanelRuntime::from_request_parts(&mut parts, &())
            .await
            .expect_err("no panel");
        assert_eq!(rejection.status(), 500);
    }

    #[test]
    fn a_lone_root_panel_keeps_its_mounts() {
        let mut root = panel("main", "/");
        root.oauth = true;
        let mounts = valid(&[root]);
        assert_eq!(mounts["main"].web.as_deref(), Some("/"));
        assert_eq!(
            authorization_metadata_path("/"),
            "/.well-known/oauth-authorization-server"
        );
        // Its session API stays claimed.
        let refused = |panels: &[Declared], needle: &str| {
            let error = problems(panels).join("\n");
            assert!(error.contains(needle), "{error}");
        };
        let mut clash = panel("main", "/");
        clash.api = Mount::At("/api/v2".to_owned());
        refused(&[clash], "session API");
        let mut beneath = panel("main", "/");
        beneath.mcp = Mount::At("/api/v2/mcp".to_owned());
        refused(&[beneath], "session API");
        // And so does the previous one, which answers `404 api_version`.
        let mut previous = panel("main", "/");
        previous.api = Mount::At("/api/v1".to_owned());
        refused(&[previous], "previous session API");
    }

    /// Every problem is reported: one panel's invalid path, and an overlap between two others. The
    /// invalid path claims nothing, so it overlaps no one, while its panel's valid mounts still do.
    #[test]
    fn mounts_report_all() {
        let mut bad = panel("main", "/admin/{x}");
        bad.api = Mount::At("/api/shared".to_owned());
        let mut other = panel("other", "/other");
        other.api = Mount::At("/api/shared/v2".to_owned());
        let found = problems(&[
            bad,
            panel("support", "/help"),
            panel("portal", "/help/portal"),
            other,
            panel("x", "/admin"),
        ]);
        assert_eq!(found.len(), 3, "{found:#?}");
        assert!(found[0].contains("panel `main`: the web path `/admin/{x}` must be a literal path"));
        assert!(found[1].contains("panel `main`'s API path `/api/shared` overlaps panel `other`'s API path"));
        assert!(found[2].contains("panel `support`'s web path `/help` overlaps panel `portal`'s web path"));
    }

    /// A panel without a web path.
    fn headless(id: &str) -> Declared {
        Declared {
            web: None,
            api: Mount::At(format!("/api/{id}/v2")),
            ..panel(id, "/unused")
        }
    }

    /// A headless panel claims no web path, so it never overlaps one; its other mounts still do.
    #[test]
    fn a_headless_panel_claims_no_web_path() {
        let mounts = valid(&[panel("main", "/admin"), headless("ops")]);
        assert_eq!(mounts["ops"].web, None);
        assert_eq!(mounts["ops"].api.as_deref(), Some("/api/ops/v2"));
        // A lone headless panel claims none of the root's concrete routes either.
        let mut lone = headless("main");
        lone.api = Mount::At("/api/v2".to_owned());
        valid(&[lone]);
        // Its API still collides with a neighbour's.
        let mut neighbour = panel("desk", "/desk");
        neighbour.api = Mount::At("/api/ops/v2/x".to_owned());
        let found = problems(&[headless("ops"), neighbour]);
        assert!(found[0].contains("overlaps"), "{found:?}");
    }

    /// A root web panel stays the lone panel's, a headless neighbour included.
    #[test]
    fn a_root_web_panel_has_no_headless_neighbour() {
        let found = problems(&[panel("main", "/"), headless("ops")]);
        assert!(
            found[0].contains("the web path `/` is only for an application with one panel"),
            "{found:?}"
        );
        let found = problems(&[headless("ops"), panel("main", "/")]);
        assert!(
            found[0].contains("the web path `/` is only for an application with one panel"),
            "{found:?}"
        );
    }

    /// OAuth and personal tokens need a web path: each refusal names it, both when both are set.
    #[test]
    fn browser_features_need_a_web_path() {
        let mut both = headless("ops");
        both.oauth = true;
        both.personal_tokens = true;
        let found = problems(&[both]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found[0].contains("panel `ops`: .oauth(..) needs a web path"),
            "{found:?}"
        );
        assert!(
            found[1].contains("panel `ops`: .personal_tokens(..) needs a web path"),
            "{found:?}"
        );
    }
}
