//! Cancel-safe, single-flight idle reset for hosted demos.
//!
//! When `DEMO_RESET_IDLE_MINUTES` is non-zero, any successful request that can change data records a
//! dirty timestamp in memory and on the `local` disk, and ensures a single lightweight watcher task
//! is running while dirty. Every request, reads included, counts as activity: once nobody has asked
//! for anything for the idle window (or the demo has stayed dirty through a long stretch of
//! continuous use), one detached background task runs `demo:reset --force` without holding a
//! request-scoped lock, so client disconnects can never trigger concurrent resets. An idle window
//! shorter than the host's own hibernation delay therefore resets the container while it is still
//! awake, and the next visitor finds it clean.
//!
//! While a reset is in flight, requests that need the database briefly wait for it to finish; the
//! login page and static files don't.
//!
//! Because `local` storage can persist across container hibernation, an expired marker found on
//! wake triggers one detached reset; a drop guard ensures `in_flight` always clears even if the
//! reset task fails or panics, and failures back off before retrying.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laravel::http::{Method, Next, Request, Response, middleware};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

/// Object key on the `local` disk holding the dirty timestamps when storage persists across boots.
pub const MARKER_KEY: &str = "demo-meta/dirty.json";

/// Minimum seconds between persisting updated `last_write` timestamps during active editing.
const PERSIST_INTERVAL_SECS: i64 = 60;

/// Minimum seconds to wait before retrying after a failed reset attempt.
const RETRY_BACKOFF_SECS: i64 = 60;

/// How often the awake-only watcher checks whether a dirty container is due for reset.
const WATCH_INTERVAL: Duration = Duration::from_secs(60);

/// The shortest continuous use, in seconds, after which a dirty container resets even though people
/// are still active, so a short idle window never cuts a visit short.
const MIN_MAX_DIRTY_SECS: i64 = 1800;

/// The platform's health check. A probe is nobody's visit, so it doesn't count as activity.
const HEALTH_PATH: &str = "/up";

/// Maximum time an HTTP request waits for an in-flight background reset before continuing.
const WAIT_FOR_RESET_CAP: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Marker {
    first_write: i64,
    last_write: i64,
}

#[derive(Debug, Default)]
struct State {
    loaded: bool,
    marker: Option<Marker>,
    last_persisted: Option<i64>,
}

struct Coordinator {
    in_flight: AtomicBool,
    watcher_running: AtomicBool,
    /// When a failed reset may run again, or 0 when the last one didn't fail.
    next_retry_at: AtomicI64,
    /// When a visitor last asked for anything, or 0 before this process's first request.
    last_activity: AtomicI64,
    done: watch::Sender<u64>,
}

struct InFlightGuard;

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let c = coord();
        c.in_flight.store(false, Ordering::Release);
        c.done
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }
}

struct WatcherGuard;

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        coord().watcher_running.store(false, Ordering::Release);
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static COORD: OnceLock<Coordinator> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn coord() -> &'static Coordinator {
    COORD.get_or_init(|| {
        let (done, _rx) = watch::channel(0u64);
        Coordinator {
            in_flight: AtomicBool::new(false),
            watcher_running: AtomicBool::new(false),
            next_retry_at: AtomicI64::new(0),
            last_activity: AtomicI64::new(0),
            done,
        }
    })
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Whether nobody has used the demo for the idle window, or it has been dirty for too long. After
/// a restart `last_activity` is 0 and the marker's last write stands in for it.
fn due_for_reset(now: i64, marker: Marker, last_activity: i64, idle_secs: i64) -> bool {
    let max_dirty_secs = idle_secs.saturating_mul(4).max(MIN_MAX_DIRTY_SECS);
    let last_seen = marker.last_write.max(last_activity);
    now.saturating_sub(last_seen) >= idle_secs || now.saturating_sub(marker.first_write) >= max_dirty_secs
}

/// Whether `method` + `path` represents a write that can mutate demo data.
fn is_mutating(method: &Method, path: &str) -> bool {
    if !matches!(*method, Method::POST | Method::PUT | Method::PATCH | Method::DELETE) {
        return false;
    }
    !matches!(path, "/login" | "/logout") && !is_read_only_check(path)
}

/// Whether `path` is one of the panel's checks, which answer what a write would do without doing it.
/// The whole route is matched, not just its end, so an action that happens to be named `evaluate`
/// still counts as a write.
fn is_read_only_check(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    matches!(
        segments.as_slice(),
        [.., "resources", _, "evaluate" | "dry-run"]
            | [.., "resources", _, "records", _, "evaluate" | "dry-run"]
            | [.., "resources", _, "actions", _, "dry-run"]
    )
}

/// Whether a request is answered without the database, so it needn't wait for a reset. `/` reads the
/// signed-in person, and copes with the reset by itself (`http::home`).
fn is_public(method: &Method, path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
        && (matches!(path, "/" | "/login" | HEALTH_PATH) || path.starts_with("/vendor/") || path.starts_with("/brand/"))
}

async fn load_marker() -> Option<Marker> {
    let disk = laravel::storage::disk("local").ok()?;
    let bytes = disk.get(MARKER_KEY).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn save_marker(marker: Marker) {
    let Ok(disk) = laravel::storage::disk("local") else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec(&marker) else {
        return;
    };
    if let Err(error) = disk.put(MARKER_KEY, bytes).await {
        tracing::warn!(%error, "demo reset: failed to persist dirty marker");
    }
}

/// Removes the dirty marker from the `local` disk and clears in-memory state.
pub async fn clear_marker() {
    if let Ok(disk) = laravel::storage::disk("local") {
        let _ = disk.delete(MARKER_KEY).await;
    }
    let mut guard = state().lock().await;
    guard.loaded = true;
    guard.marker = None;
    guard.last_persisted = None;
}

/// Clears the in-memory cache so tests start with a fresh view of the `local` disk.
pub async fn clear_memory() {
    let mut guard = state().lock().await;
    *guard = State::default();
    coord().next_retry_at.store(0, Ordering::Release);
    coord().last_activity.store(0, Ordering::Release);
}

/// When a visitor last asked for anything, in Unix seconds (0 before the first request).
pub fn last_activity() -> i64 {
    coord().last_activity.load(Ordering::Acquire)
}

/// Whether a background reset is currently running.
pub fn is_in_flight() -> bool {
    coord().in_flight.load(Ordering::Acquire)
}

/// Starts the reset when it is due, and returns a receiver that ticks when it completes. The caller
/// holds the state lock, so no request can slip in between the decision and the start.
fn trigger_if_due(marker: Marker, idle_secs: i64) -> Option<watch::Receiver<u64>> {
    let c = coord();
    let now = now_secs();
    let retry_at = c.next_retry_at.load(Ordering::Acquire);
    // A failed reset may have left the database half built: retry it however busy the visitors are.
    let due = if retry_at > 0 {
        now >= retry_at
    } else {
        due_for_reset(now, marker, last_activity(), idle_secs)
    };
    due.then(|| trigger_reset_detached_with(crate::console::run_reset_steps))
}

/// Starts at most one detached reset task using `runner`, preserving the Laravel application
/// context so blocking work and storage cleanup never panic for a missing context.
pub fn trigger_reset_detached_with<F>(runner: F) -> watch::Receiver<u64>
where
    F: FnOnce() -> laravel::Result<()> + Send + 'static,
{
    let c = coord();
    let rx = c.done.subscribe();
    if c.in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        drop(laravel::task::spawn(async move {
            let _guard = InFlightGuard;
            let result = laravel::task::spawn_blocking(runner).await;
            match result {
                Ok(Ok(())) => {
                    clear_marker().await;
                    coord().next_retry_at.store(0, Ordering::Release);
                    tracing::info!("demo reset: restored seeded state");
                }
                Ok(Err(error)) => {
                    coord()
                        .next_retry_at
                        .store(now_secs().saturating_add(RETRY_BACKOFF_SECS), Ordering::Release);
                    tracing::error!(%error, "demo reset: failed to restore seeded state");
                }
                Err(error) => {
                    coord()
                        .next_retry_at
                        .store(now_secs().saturating_add(RETRY_BACKOFF_SECS), Ordering::Release);
                    tracing::error!(%error, "demo reset: blocking reset task failed");
                }
            }
        }));
    }
    rx
}

/// Waits briefly for an in-flight background reset to finish so requests don't race `migrate:fresh`.
pub async fn wait_if_resetting(mut rx: watch::Receiver<u64>) {
    if !coord().in_flight.load(Ordering::Acquire) {
        return;
    }
    let _ = tokio::time::timeout(WAIT_FOR_RESET_CAP, async {
        while coord().in_flight.load(Ordering::Acquire) {
            if rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
}

/// Spawns a single lightweight watcher while the demo is dirty so a long-lived container resets
/// automatically in the background without blocking an incoming request on wake.
fn spawn_watcher(idle_secs: i64) {
    if coord()
        .watcher_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    drop(laravel::task::spawn(async move {
        let _guard = WatcherGuard;
        loop {
            tokio::time::sleep(WATCH_INTERVAL).await;
            let started = {
                let guard = state().lock().await;
                let Some(marker) = guard.marker else {
                    return;
                };
                trigger_if_due(marker, idle_secs)
            };
            if let Some(rx) = started {
                wait_if_resetting(rx).await;
            }
        }
    }));
}

/// Notes a visitor's request that arrived at `now` and starts the reset if one was already due.
/// Returns what to wait on while a reset is in flight.
async fn check_in(idle_secs: i64, now: i64) -> Option<watch::Receiver<u64>> {
    let mut guard = state().lock().await;
    if !guard.loaded {
        guard.marker = load_marker().await;
        guard.loaded = true;
    }
    let started = if is_in_flight() {
        Some(coord().done.subscribe())
    } else {
        guard.marker.and_then(|marker| trigger_if_due(marker, idle_secs))
    };
    // Only now: this request must not hide how long the demo was idle before it.
    coord().last_activity.fetch_max(now, Ordering::AcqRel);
    // A marker left by an earlier process has no watcher yet.
    if guard.marker.is_some() {
        spawn_watcher(idle_secs);
    }
    started
}

/// Checks if a delayed reset is in flight or due before serving `request`, and marks the demo
/// dirty after any successful mutating request.
#[middleware]
pub async fn idle_reset(request: Request, next: Next) -> Response {
    let idle_minutes = laravel::config().section::<crate::latency::Demo>().reset_idle_minutes;
    if idle_minutes == 0 {
        return next.run(request).await;
    }
    let idle_secs = i64::try_from(idle_minutes).unwrap_or(i64::MAX).saturating_mul(60);
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    if path == HEALTH_PATH {
        return next.run(request).await;
    }

    let arrived = now_secs();
    let public = is_public(&method, &path);
    if public {
        // Detached, so the page doesn't wait for the marker to be read from the disk either.
        drop(laravel::task::spawn(async move {
            check_in(idle_secs, arrived).await;
        }));
    } else if let Some(rx) = check_in(idle_secs, arrived).await {
        wait_if_resetting(rx).await;
    }

    let response = next.run(request).await;
    let now = now_secs();
    // A slow request's visitor was here until it ended. A public page leaves this to its detached
    // check, which would otherwise find the idle time before it already erased.
    if !public {
        coord().last_activity.fetch_max(now, Ordering::AcqRel);
    }

    if is_mutating(&method, &path) && (response.status().is_success() || response.status().is_redirection()) {
        let to_persist = {
            let mut guard = state().lock().await;
            let marker = match guard.marker {
                Some(existing) => Marker {
                    first_write: existing.first_write,
                    last_write: now,
                },
                None => Marker {
                    first_write: now,
                    last_write: now,
                },
            };
            guard.marker = Some(marker);
            let should_persist = guard
                .last_persisted
                .is_none_or(|prev| now.saturating_sub(prev) >= PERSIST_INTERVAL_SECS);
            if should_persist {
                guard.last_persisted = Some(now);
                Some(marker)
            } else {
                None
            }
        };
        spawn_watcher(idle_secs);
        if let Some(marker) = to_persist {
            save_marker(marker).await;
        }
    }

    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutating_detection_skips_reads_and_auth_routes() {
        assert!(!is_mutating(&Method::GET, "/admin/api/v2/resources/orders"));
        assert!(!is_mutating(&Method::HEAD, "/admin"));
        assert!(!is_mutating(&Method::POST, "/login"));
        assert!(!is_mutating(&Method::POST, "/logout"));
        for read_only in [
            "/admin/api/v2/resources/orders/evaluate",
            "/admin/api/v2/resources/orders/records/1/evaluate",
            "/admin/api/v2/resources/orders/dry-run",
            "/api/admin/v2/resources/orders/records/1/dry-run",
            "/admin/api/v2/resources/orders/actions/cancel/dry-run",
        ] {
            assert!(!is_mutating(&Method::POST, read_only), "{read_only}");
        }
        assert!(!is_mutating(
            &Method::PATCH,
            "/admin/api/v2/resources/orders/records/1/dry-run"
        ));
        // Actions and records with such names are written to like any other.
        for write in [
            "/admin/api/v2/resources/orders/actions/evaluate",
            "/admin/api/v2/resources/orders/actions/dry-run",
        ] {
            assert!(is_mutating(&Method::POST, write), "{write}");
        }
        assert!(is_mutating(
            &Method::DELETE,
            "/admin/api/v2/resources/orders/records/dry-run"
        ));
        assert!(is_mutating(&Method::POST, "/admin/api/v2/resources/articles"));
        assert!(is_mutating(
            &Method::PATCH,
            "/admin/api/v2/resources/articles/records/1"
        ));
        assert!(is_mutating(&Method::PUT, "/admin/api/v2/resources/articles/records/1"));
        assert!(is_mutating(
            &Method::DELETE,
            "/admin/api/v2/resources/articles/records/1"
        ));
    }

    #[test]
    fn only_pages_without_the_database_skip_the_wait() {
        for path in ["/", "/login", "/up", "/vendor/backroom/app/app.js", "/brand/logo.svg"] {
            assert!(is_public(&Method::GET, path), "{path}");
        }
        assert!(!is_public(&Method::POST, "/login"), "signing in reads the database");
        for path in ["/admin", "/admin/api/v2/schema", "/vendor", "/logins"] {
            assert!(!is_public(&Method::GET, path), "{path}");
        }
    }

    #[test]
    fn reset_waits_for_the_last_request_of_any_kind() {
        let idle = 180;
        let marker = Marker {
            first_write: 1000,
            last_write: 1000,
        };
        // Without any activity on record (a restarted process), the last write counts.
        assert!(!due_for_reset(1179, marker, 0, idle));
        assert!(due_for_reset(1180, marker, 0, idle));
        // Reading keeps the reset away.
        assert!(!due_for_reset(1180, marker, 1100, idle));
        assert!(!due_for_reset(1279, marker, 1100, idle));
        assert!(due_for_reset(1280, marker, 1100, idle));
    }

    #[test]
    fn continuous_use_resets_after_the_dirty_limit() {
        let marker = Marker {
            first_write: 1000,
            last_write: 1000,
        };
        // Four times a short idle window would cut a visit short: 30 minutes is the least.
        assert!(!due_for_reset(2799, marker, 2799, 180));
        assert!(due_for_reset(2800, marker, 2800, 180));
        // A longer window keeps its four times.
        assert!(!due_for_reset(8199, marker, 8199, 1800));
        assert!(due_for_reset(8200, marker, 8200, 1800));
    }
}
