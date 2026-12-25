//! Browser login (PKCE) and MCP OAuth 2.1. A small authorization server that hands out the
//! panel's own delegated tokens: a consent page in the person's session issues one-time
//! codes, the token endpoint exchanges a code and its PKCE verifier for a `bkrm_…` token bound to
//! the resource it was asked for, and discovery documents point MCP clients at all of it.
//!
//! Off unless [`BackroomPanel::oauth`](crate::BackroomPanel::oauth) is called; download grants
//!  are the one part every panel gets.

use crate::AccessMode;

/// The panel's OAuth configuration. Off unless configured.
#[derive(Clone, Debug)]
pub struct OAuth {
    pub(crate) max_mode: AccessMode,
    pub(crate) max_ttl_seconds: u64,
    pub(crate) max_per_user: u32,
    pub(crate) roles: Option<Vec<String>>,
    pub(crate) redirect_uris: Vec<String>,
    pub(crate) registration: bool,
    pub(crate) max_clients: u32,
    pub(crate) registrations_per_hour: u32,
    pub(crate) registrations_per_source: u32,
}

impl Default for OAuth {
    fn default() -> Self {
        Self {
            max_mode: AccessMode::Full,
            max_ttl_seconds: 30 * 86_400,
            max_per_user: 20,
            roles: None,
            redirect_uris: Vec::new(),
            registration: true,
            max_clients: 500,
            registrations_per_hour: 30,
            registrations_per_source: 5,
        }
    }
}

impl OAuth {
    /// The most an authorized app may do (default [`AccessMode::Full`]). The person chooses among
    /// the modes up to it on the consent page, which starts with what the app asked for, else
    /// [`AccessMode::Standard`].
    #[must_use]
    pub const fn max_mode(mut self, mode: AccessMode) -> Self {
        self.max_mode = mode;
        self
    }

    /// The longest lifetime a person may choose (default 30 days; 1 hour to 366 days).
    #[must_use]
    pub const fn max_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.max_ttl_seconds = ttl.as_secs();
        self
    }

    /// The most active OAuth tokens one person may hold (default 20; 1 to 100).
    #[must_use]
    pub const fn max_per_user(mut self, n: u32) -> Self {
        self.max_per_user = n;
        self
    }

    /// Who may authorize apps: people holding one of these roles (default: anyone the actor
    /// resolver admits). An empty list is a boot error.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Redirect URIs beyond loopback that clients may register and use, matched exactly
    /// (absolute; `http` only on a loopback host; custom schemes allowed).
    #[must_use]
    pub fn redirect_uris<S: Into<String>>(mut self, uris: impl IntoIterator<Item = S>) -> Self {
        self.redirect_uris = uris.into_iter().map(Into::into).collect();
        self
    }

    /// Whether MCP clients may register themselves (RFC 7591; default true).
    #[must_use]
    pub const fn registration(mut self, on: bool) -> Self {
        self.registration = on;
        self
    }

    /// The most registered clients kept (default 500; 1 to 10 000).
    #[must_use]
    pub const fn max_clients(mut self, n: u32) -> Self {
        self.max_clients = n;
        self
    }

    /// Registrations per hour from all sources (default 30; 1 to 1 000).
    #[must_use]
    pub const fn registrations_per_hour(mut self, n: u32) -> Self {
        self.registrations_per_hour = n;
        self
    }

    /// Registrations per hour from one client: an IPv4 address or an IPv6 `/64` network (default
    /// 5; 1 to 100).
    #[must_use]
    pub const fn registrations_per_source(mut self, n: u32) -> Self {
        self.registrations_per_source = n;
        self
    }

    /// Why boot refuses this configuration (one problem at a time).
    pub(crate) fn problem(&self, app_url: &str) -> Option<String> {
        if let Err(problem) = origin_of(app_url) {
            return Some(format!("oauth: APP_URL {problem}"));
        }
        if !(3600..=366 * 86_400).contains(&self.max_ttl_seconds) {
            return Some("oauth: `.max_ttl(..)` takes 1 hour to 366 days".to_owned());
        }
        if !(1..=100).contains(&self.max_per_user) {
            return Some("oauth: `.max_per_user(..)` takes 1 to 100".to_owned());
        }
        if self.roles.as_ref().is_some_and(Vec::is_empty) {
            return Some("oauth: `.roles(..)` names no role".to_owned());
        }
        if !(1..=10_000).contains(&self.max_clients) {
            return Some("oauth: `.max_clients(..)` takes 1 to 10 000".to_owned());
        }
        if !(1..=1_000).contains(&self.registrations_per_hour) {
            return Some("oauth: `.registrations_per_hour(..)` takes 1 to 1 000".to_owned());
        }
        if !(1..=100).contains(&self.registrations_per_source) {
            return Some("oauth: `.registrations_per_source(..)` takes 1 to 100".to_owned());
        }
        self.redirect_uris.iter().find_map(|uri| {
            redirect::configured_problem(uri).map(|problem| format!("oauth: redirect URI `{uri}` {problem}"))
        })
    }

    /// The modes an app may be granted, lowest first.
    pub(crate) fn modes(&self) -> Vec<AccessMode> {
        [AccessMode::ReadOnly, AccessMode::Standard, AccessMode::Full]
            .into_iter()
            .filter(|mode| *mode <= self.max_mode)
            .collect()
    }

    /// `scopes_supported`: `mode:<mode>` for each grantable mode.
    pub(crate) fn scopes(&self) -> Vec<String> {
        self.modes()
            .iter()
            .map(|mode| format!("mode:{}", mode.as_str()))
            .collect()
    }
}

/// The panel's origin from `APP_URL`: `https`, or `http` on a loopback host; no path
/// beyond `/`, no userinfo, query or fragment. Serialized per WHATWG (default port omitted).
pub(crate) fn origin_of(app_url: &str) -> Result<String, &'static str> {
    let url = url::Url::parse(app_url).map_err(|_| "is not an absolute URL")?;
    match url.scheme() {
        "https" => {}
        "http" if redirect::is_loopback(&url) => {}
        _ => return Err("must be https (or http on localhost)"),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("may not carry userinfo");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("may not carry a query or fragment");
    }
    if !matches!(url.path(), "" | "/") {
        return Err("may not carry a path");
    }
    Ok(url.origin().ascii_serialization())
}

/// The panel's origin now, when `APP_URL` qualifies.
pub(crate) fn origin() -> Option<String> {
    origin_of(&laravel::config().app.url).ok()
}

pub(crate) mod authorize;
pub(crate) mod clients;
pub(crate) mod endpoints;
pub(crate) mod flows;
pub(crate) mod grants;
pub(crate) mod metadata;
pub(crate) mod redirect;
pub(crate) mod resource;

/// Registers a panel's OAuth endpoints under its web path and its discovery documents:
/// the path-inserted authorization-server metadata, and a protected-resource document
/// for each declared resource that is switched on.
pub(crate) fn register_routes(
    route: &mut laravel::routing::Router,
    mounts: &crate::panels::Mounts,
    settings: &crate::BackroomConfig,
) {
    // Boot refuses OAuth on a panel without a web path, so it registers no routes.
    let Some(web) = mounts.web.as_deref() else {
        return;
    };
    let mut documents = vec![(crate::panels::authorization_metadata_path(web), Doc::Server)];
    if let Some(mcp) = mounts.mcp.as_deref().filter(|_| settings.mcp_enabled) {
        documents.push((crate::panels::resource_metadata_path(mcp), Doc::Mcp));
    }
    if let Some(api) = mounts.api.as_deref().filter(|_| settings.api_enabled) {
        documents.push((crate::panels::resource_metadata_path(api), Doc::Api));
    }
    for (path, handler) in documents {
        match handler {
            Doc::Server => route.get(&path, metadata::authorization_server),
            Doc::Mcp => route.get(&path, metadata::mcp_resource),
            Doc::Api => route.get(&path, metadata::api_resource),
        };
        route.options(&path, metadata::preflight);
    }
    let at = |suffix: &str| crate::http::join_path(web, suffix);
    // Each endpoint caps its own body and answers an OAuth error with CORS: the framework's
    // limits are switched off here, since they would answer first, without either.
    let body = laravel::http::middleware::LimitBody::none();
    let uploads = laravel::http::middleware::LimitUploads::none();
    let form = endpoints::OAuthCap(endpoints::FORM_BYTES);
    let registration = endpoints::OAuthCap(endpoints::REGISTRATION_BYTES);
    route
        .post(&at("/oauth/token"), endpoints::token)
        .middleware(form)
        .middleware(body)
        .middleware(uploads);
    route
        .post(&at("/oauth/register"), endpoints::register)
        .middleware(registration)
        .middleware(body)
        .middleware(uploads);
    route
        .post(&at("/oauth/revoke"), endpoints::revoke)
        .middleware(form)
        .middleware(body)
        .middleware(uploads);
    for suffix in ["/oauth/token", "/oauth/register", "/oauth/revoke"] {
        route.options(&at(suffix), metadata::preflight);
    }
}

/// What [`prune`] deleted.
#[derive(Debug, Default)]
pub(crate) struct Pruned {
    pub(crate) flows: u64,
    pub(crate) windows: u64,
    pub(crate) clients: u64,
}

/// `backroom:prune`: codes and grants a day past their expiry; registration and code
/// windows older than an hour; never-used clients older than 24 hours, and clients idle since
/// `cutoff` with no active token, each only without an unexpired code (re-checked under the
/// client's row lock).
pub(crate) async fn prune(cutoff: laravel::time::Timestamp) -> crate::context::BackroomResult<Pruned> {
    use laravel::db::col;
    let now = crate::clock::timestamp();
    let ago = |seconds: u64| {
        now.checked_sub(std::time::Duration::from_secs(seconds))
            .map_err(|error| crate::context::BackroomError::Internal(error.to_string()))
    };
    let flows = flows::Flow::query()
        .filter(flows::Flow::expires_at.lt(ago(86_400)?))
        .delete()
        .await?;
    let hour = now.as_second() - now.as_second().rem_euclid(3600);
    let windows = laravel::db::table(crate::runs::QUOTAS_TABLE)
        .filter(col("name").is_in(vec!["oauth_registrations", "oauth_codes"]) & col("window_start").lt(hour - 3600))
        .delete()
        .await?;
    let never_used = clients::StoredClient::query()
        .filter(clients::StoredClient::last_used_at.is_null() & clients::StoredClient::created_at.lt(ago(86_400)?))
        .get()
        .await?;
    let idle = clients::StoredClient::query()
        .filter(clients::StoredClient::last_used_at.lt(cutoff))
        .get()
        .await?;
    let day_ago = ago(86_400)?;
    let mut removed = 0;
    for client in never_used.into_iter().chain(idle) {
        let (id, panel) = (client.id, client.panel);
        let gone = crate::security::enforce::transaction(Some(None), async || {
            // The lock first, so the reads after it (the transaction's first consistent reads)
            // see an exchange that just used it.
            let Some(locked) = clients::lock_stored(&panel, &id).await? else {
                return Ok(false);
            };
            let stale = match locked.last_used_at {
                None => locked.created_at < day_ago,
                Some(used) => used < cutoff,
            };
            if !stale
                || flows::client_has_live_code(&panel, &id).await?
                || crate::security::tokens::client_has_active(&panel, &id).await?
            {
                return Ok(false);
            }
            flows::Flow::query()
                .filter(flows::Flow::panel.eq(&panel) & flows::Flow::client_id.eq(&id))
                .delete()
                .await?;
            Ok(clients::StoredClient::query()
                .filter(clients::StoredClient::panel.eq(&panel) & clients::StoredClient::id.eq(&id))
                .delete()
                .await?
                > 0)
        })
        .await?;
        removed += u64::from(gone);
    }
    Ok(Pruned {
        flows,
        windows,
        clients: removed,
    })
}

#[derive(Clone, Copy)]
enum Doc {
    Server,
    Mcp,
    Api,
}
