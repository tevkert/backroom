//! One message at the top of every page of a panel, from its own endpoint
//! (`GET {apiBase}/banner`), never from `/schema`, so a banner change never resets the SPA's cache.
//!
//! ```no_run
//! # use backroom::{AdminContext, Banner, BackroomPanel, Tone};
//! async fn maintenance(ctx: &AdminContext) -> backroom::Result<Option<Banner>> {
//!     Ok(Some(
//!         Banner::new("maint-2026-12", Tone::Warning, "Maintenance **Sunday 02:00 UTC**.")
//!             .link("Status page", "https://status.example.com"),
//!     ))
//! }
//! BackroomPanel::new("admin").banner(maintenance);
//! ```

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;

use crate::context::{AdminContext, BackroomResult};
use crate::link::{Allowed, safe_url};
use crate::widget::Tone;

/// How long a provider may take before the banner is skipped.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(2);
/// The longest message, in characters.
pub(crate) const MAX_MESSAGE: usize = 500;
/// The longest id, in bytes (ASCII only).
pub(crate) const MAX_ID: usize = 64;
/// The longest link label, in characters.
pub(crate) const MAX_LABEL: usize = 40;

/// A banner: an id (its dismissal key), a tone, a Markdown message and an optional link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    id: String,
    tone: Tone,
    message: String,
    link: Option<(String, String)>,
    dismissible: bool,
}

impl Banner {
    /// A dismissible banner. `id` (1–64 of `[A-Za-z0-9._-]`) is what a dismissal remembers: give a
    /// new message a new id to show it again. `message` is Markdown (no raw HTML), 1–500 characters.
    pub fn new(id: impl Into<String>, tone: Tone, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            tone,
            message: message.into(),
            link: None,
            dismissible: true,
        }
    }

    /// A link after the message: `href` is a path on this host or an `http(s)` URL (an absolute URL
    /// opens in a new tab), `label` 1–40 characters.
    #[must_use]
    pub fn link(mut self, label: impl Into<String>, href: impl Into<String>) -> Self {
        self.link = Some((label.into(), href.into()));
        self
    }

    /// Not dismissible: it shows until the provider stops returning it.
    #[must_use]
    pub fn persistent(mut self) -> Self {
        self.dismissible = false;
        self
    }

    /// The wire form, or `None` when the id or message is out of bounds; a bad link is dropped.
    /// Each problem is logged.
    pub(crate) fn wire(&self, panel: &str) -> Option<crate::wire::inbox::Banner> {
        let id_ok = (1..=MAX_ID).contains(&self.id.len())
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !id_ok {
            tracing::warn!(
                panel,
                "backroom: a banner's id must be 1–64 of [A-Za-z0-9._-]; not shown"
            );
            return None;
        }
        let message = self.message.trim();
        if message.is_empty() || message.chars().count() > MAX_MESSAGE {
            tracing::warn!(panel, id = %self.id, "backroom: a banner's message takes 1–500 characters; not shown");
            return None;
        }
        let link = self.link.as_ref().and_then(|(label, href)| {
            let label = label.trim();
            if label.is_empty() || label.chars().count() > MAX_LABEL {
                tracing::warn!(panel, id = %self.id, "backroom: a banner link's label takes 1–40 characters; link dropped");
                None
            } else if !safe_url(href, Allowed::Http) {
                tracing::warn!(panel, id = %self.id, "backroom: a banner link must be a path on this host or an http(s) URL; link dropped");
                None
            } else {
                Some(crate::wire::inbox::BannerLink {
                    label: label.to_owned(),
                    href: href.clone(),
                })
            }
        });
        Some(crate::wire::inbox::Banner {
            id: self.id.clone(),
            tone: self.tone,
            message: message.to_owned(),
            link,
            dismissible: self.dismissible,
        })
    }
}

/// An async function of the request's context returning the banner to show, if any:
/// `async fn banner(ctx: &AdminContext) -> backroom::Result<Option<Banner>>`.
pub trait BannerProvider<'a>: Send + Sync + 'static {
    /// The provider's future.
    type Future: Future<Output = BackroomResult<Option<Banner>>> + Send + 'a;
    /// Runs the provider.
    fn provide(&self, ctx: &'a AdminContext) -> Self::Future;
}

impl<'a, F, Fut> BannerProvider<'a> for F
where
    F: Fn(&'a AdminContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BackroomResult<Option<Banner>>> + Send + 'a,
{
    type Future = Fut;

    fn provide(&self, ctx: &'a AdminContext) -> Fut {
        self(ctx)
    }
}

/// A provider, erased.
pub(crate) type BannerFn =
    Arc<dyn for<'a> Fn(&'a AdminContext) -> BoxFuture<'a, BackroomResult<Option<Banner>>> + Send + Sync>;

/// Erases `provider`.
pub(crate) fn erase<P>(provider: P) -> BannerFn
where
    P: for<'a> BannerProvider<'a>,
{
    let provider = Arc::new(provider);
    Arc::new(move |ctx| {
        let provider = provider.clone();
        Box::pin(async move { provider.provide(ctx).await })
    })
}

/// The banner for `ctx`, as the wire's `banner` value: `null` without one, or when the provider
/// errs, panics or takes longer than [`TIMEOUT`] (each logged).
pub(crate) async fn evaluate(
    provider: &BannerFn,
    panel: &str,
    ctx: &AdminContext,
) -> Option<crate::wire::inbox::Banner> {
    let run = AssertUnwindSafe(provider(ctx)).catch_unwind();
    match tokio::time::timeout(TIMEOUT, run).await {
        Ok(Ok(Ok(Some(banner)))) => banner.wire(panel),
        Ok(Ok(Ok(None))) => None,
        Ok(Ok(Err(error))) => {
            tracing::warn!(panel, error = %error, "backroom: the banner provider failed; no banner");
            None
        }
        Ok(Err(_)) => {
            tracing::warn!(panel, "backroom: the banner provider panicked; no banner");
            None
        }
        Err(_) => {
            tracing::warn!(panel, "backroom: the banner provider took longer than 2 s; no banner");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds() {
        let ok = Banner::new("a.b-c_1", Tone::Info, "  Hi **there**  ");
        assert_eq!(ok.wire("main").unwrap().message, "Hi **there**");
        assert!(ok.wire("main").unwrap().dismissible);
        assert!(Banner::new("", Tone::Info, "x").wire("main").is_none());
        assert!(Banner::new("a b", Tone::Info, "x").wire("main").is_none());
        assert!(Banner::new("é", Tone::Info, "x").wire("main").is_none());
        assert!(Banner::new("x".repeat(65), Tone::Info, "x").wire("main").is_none());
        assert!(Banner::new("x".repeat(64), Tone::Info, "x").wire("main").is_some());
        assert!(Banner::new("a", Tone::Info, "   ").wire("main").is_none());
        assert!(Banner::new("a", Tone::Info, "й".repeat(500)).wire("main").is_some());
        assert!(Banner::new("a", Tone::Info, "й".repeat(501)).wire("main").is_none());
        let link = |label: &str, href: &str| {
            Banner::new("a", Tone::Info, "x")
                .link(label, href)
                .wire("main")
                .and_then(|banner| serde_json::to_value(banner).ok())
                .unwrap()["link"]
                .clone()
        };
        assert_eq!(
            link("Status", "https://status.example.com")["href"],
            "https://status.example.com"
        );
        assert_eq!(link("Docs", "/docs")["href"], "/docs");
        assert_eq!(link("Old", "http://example.com")["href"], "http://example.com");
        assert!(link("Bad", "javascript:alert(1)").is_null());
        assert!(link("Bad", "//evil.com").is_null());
        assert!(link("", "/docs").is_null());
        assert!(link(&"x".repeat(41), "/docs").is_null());
        assert!(
            !Banner::new("a", Tone::Critical, "x")
                .persistent()
                .wire("main")
                .unwrap()
                .dismissible
        );
    }
}
