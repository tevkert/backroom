//! Artificial slowness, so the demo behaves like a panel over big or slow data: some lists and
//! widgets take a while, articles stay fast. `DEMO_LATENCY=true` turns it on (`.env.example` does;
//! tests turn it off). The waits are async sleeps, so other requests keep running meanwhile.

use laravel::config::Section;
use laravel::http::{Next, Request, Response, middleware};
use laravel::time::ToSpan;

/// The demo's own settings.
#[derive(Clone, Section)]
pub struct Demo {
    /// Whether some lists and widgets are slow on purpose.
    #[env("DEMO_LATENCY", default = false)]
    pub latency: bool,
    /// How long `rescrape` takes per product, in milliseconds, whatever `DEMO_LATENCY` says (0:
    /// the latency's 400 ms when it is on, none when it is off). The browser CLS check sets it to
    /// watch a run's progress change without slowing the API.
    #[env("DEMO_SCRAPE_MS", default = 0)]
    pub scrape_ms: u64,
    /// Minutes without a request before a changed demo resets itself (0 disables auto-reset).
    #[env("DEMO_RESET_IDLE_MINUTES", default = 0)]
    pub reset_idle_minutes: u64,
    /// How many page views `db:seed` writes, spread over the same 30 days whatever the number.
    #[env("DEMO_PAGE_VIEWS", default = crate::seeders::PAGE_VIEWS)]
    pub page_views: u64,
}

/// How long a list or metric of each resource takes, in milliseconds (articles: none).
const RESOURCES: [(&str, i64); 3] = [("orders", 700), ("products", 150), ("system-health", 400)];

/// The admin API prefixes: the SPA's session API and the Bearer API.
const API_PREFIXES: [&str; 2] = ["/admin/api/v2/", "/api/admin/v2/"];

fn enabled() -> bool {
    laravel::config().section::<Demo>().latency
}

/// Waits `ms` milliseconds when the demo's latency is on.
pub async fn pause(ms: i64) {
    if enabled() {
        laravel::task::sleep(ms.milliseconds()).await;
    }
}

/// Waits for one product's scrape: `DEMO_SCRAPE_MS` when set, else the latency's 400 ms.
pub async fn scrape_pause() {
    match laravel::config().section::<Demo>().scrape_ms {
        0 => pause(400).await,
        ms => laravel::task::sleep(i64::try_from(ms).unwrap_or(i64::MAX).milliseconds()).await,
    }
}

/// The delay for `GET {api}/resources/{slug}` (a list) and `GET {api}/metrics/{slug}[/{name}]`.
fn delay_for(path: &str) -> Option<i64> {
    let rest = API_PREFIXES.iter().find_map(|prefix| path.strip_prefix(prefix))?;
    let slug = match rest.split('/').collect::<Vec<_>>().as_slice() {
        ["resources", slug] | ["metrics", slug] | ["metrics", slug, _] => *slug,
        _ => return None,
    };
    RESOURCES
        .iter()
        .find(|(candidate, _)| *candidate == slug)
        .map(|(_, ms)| *ms)
}

/// Slows the lists and metrics of the resources in [`RESOURCES`].
#[middleware]
pub async fn slow_lists(request: Request, next: Next) -> Response {
    if request.method() == laravel::http::Method::GET
        && let Some(ms) = delay_for(request.uri().path())
    {
        pause(ms).await;
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::delay_for;

    #[test]
    fn only_slow_resources_lists_and_metrics_wait() {
        assert_eq!(delay_for("/admin/api/v2/resources/orders"), Some(700));
        assert_eq!(delay_for("/api/admin/v2/resources/products"), Some(150));
        assert_eq!(delay_for("/admin/api/v2/metrics/orders/revenue"), Some(700));
        assert_eq!(delay_for("/admin/api/v2/resources/system-health"), Some(400));
        assert_eq!(delay_for("/admin/api/v2/resources/articles"), None);
        assert_eq!(
            delay_for("/admin/api/v2/resources/orders/records/A-1"),
            None,
            "a record by key is quick"
        );
        assert_eq!(delay_for("/admin/resources/orders"), None, "the SPA shell is quick");
    }
}
