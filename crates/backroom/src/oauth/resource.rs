//! The panel's two resources (MCP and the Bearer API), each only while it is mounted,
//! and the canonical form a `resource` parameter is compared in. The paths are the
//! panel's own.

use url::Url;

use crate::PanelRuntime;

/// One of the panel's resources, as code and token rows store it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The panel's MCP endpoint (`/api/admin/mcp` for `main`).
    Mcp,
    /// The panel's Bearer API (`/api/admin/v2` for `main`).
    Api,
}

impl Kind {
    /// The stored value.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Mcp => "mcp",
            Self::Api => "api",
        }
    }

    /// The stored value read back.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "mcp" => Some(Self::Mcp),
            "api" => Some(Self::Api),
            _ => None,
        }
    }

    /// This resource's path in `rt`, when declared and switched on.
    pub(crate) fn path(self, rt: &PanelRuntime) -> Option<String> {
        match self {
            Self::Mcp => rt.mcp_path(),
            Self::Api => rt.api_path(),
        }
    }

    /// Whether `rt` mounts this resource.
    pub(crate) fn mounted(self, rt: &PanelRuntime) -> bool {
        self.path(rt).is_some()
    }

    /// The resource's URL under `origin`, when mounted.
    pub(crate) fn url(self, rt: &PanelRuntime, origin: &str) -> Option<String> {
        self.path(rt).map(|path| format!("{origin}{path}"))
    }

    /// The protected-resource metadata URL for this resource (RFC 9728 §3.1, path inserted), when
    /// mounted.
    pub(crate) fn metadata_url(self, rt: &PanelRuntime, origin: &str) -> Option<String> {
        self.path(rt)
            .map(|path| format!("{origin}{}", crate::panels::resource_metadata_path(&path)))
    }
}

/// `resource` resolved to a mounted resource of panel `rt`: parsed, scheme and host lower-cased
/// (by the parser), the default port dropped (by the parser), one trailing `/` dropped, no
/// fragment, query or userinfo. `None` names another server, another panel or an unmounted surface.
///
/// The Bearer API's previous default path names the Bearer API too, while it is mounted at the
/// default: tokens store the kind, not the path, so a client that still names the old resource
/// keeps its tokens and can be authorized again for it.
pub(crate) fn resolve(resource: &str, origin: &str, rt: &PanelRuntime) -> Option<Kind> {
    let previous_api = rt.api_path().and(rt.mounts().previous_api);
    resolve_among(resource, origin, |kind| kind.path(rt), previous_api.as_deref())
}

/// [`resolve`] with each kind's mounted path, and the Bearer API's previous path, given.
fn resolve_among(
    resource: &str,
    origin: &str,
    path_of: impl Fn(Kind) -> Option<String>,
    previous_api: Option<&str>,
) -> Option<Kind> {
    let url = Url::parse(resource).ok()?;
    if url.fragment().is_some() || url.query().is_some() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.origin().ascii_serialization() != origin {
        return None;
    }
    let path = url.path();
    let path = path.strip_suffix('/').unwrap_or(path);
    [Kind::Mcp, Kind::Api]
        .into_iter()
        .find(|kind| path_of(*kind).as_deref() == Some(path))
        .or_else(|| (previous_api == Some(path)).then_some(Kind::Api))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_resolve_in_canonical_form_only_on_this_origin() {
        let origin = "https://panel.test";
        let main = |kind: Kind| {
            Some(match kind {
                Kind::Mcp => "/api/admin/mcp".to_owned(),
                Kind::Api => "/api/admin/v2".to_owned(),
            })
        };
        let resolve = |resource: &str, origin: &str| resolve_among(resource, origin, main, Some("/api/admin/v1"));
        assert_eq!(
            resolve_among(
                "https://panel.test/api/admin/mcp",
                origin,
                |kind| main(kind).filter(|_| kind == Kind::Api),
                None
            ),
            None
        );
        assert_eq!(
            resolve_among(
                "https://panel.test/api/support/mcp",
                origin,
                |kind| Some(format!("/api/support/{}", if kind == Kind::Mcp { "mcp" } else { "v1" })),
                None
            ),
            Some(Kind::Mcp),
            "another panel's paths"
        );
        assert_eq!(resolve("https://panel.test/api/admin/mcp", origin), Some(Kind::Mcp));
        assert_eq!(
            resolve("HTTPS://PANEL.test:443/api/admin/mcp/", origin),
            Some(Kind::Mcp)
        );
        assert_eq!(resolve("https://panel.test/api/admin/v2", origin), Some(Kind::Api));
        assert_eq!(
            resolve("https://panel.test/api/admin/v1", origin),
            Some(Kind::Api),
            "the previous default names the Bearer API"
        );
        assert_eq!(
            resolve_among("https://panel.test/api/admin/v1", origin, main, None),
            None,
            "only while the panel keeps the default mount"
        );
        assert_eq!(resolve("https://other.test/api/admin/mcp", origin), None);
        assert_eq!(resolve("https://panel.test/api/admin/mcp#x", origin), None);
        assert_eq!(resolve("https://panel.test/api/admin/mcp//", origin), None);
        assert_eq!(resolve("https://panel.test/api/admin", origin), None);
    }
}
