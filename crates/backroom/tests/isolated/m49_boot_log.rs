//! Headless panels at boot: a panel with no `actor_resolver` says its sessions are locked only
//! when it has sessions, and a headless panel says its extensions' files aren't served. It reads the boot log, and a log callsite's interest is cached for the
//! whole process: here no other test reaches that warning while the subscriber is in place.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// An app without `with_auth` or an `actor_resolver`.
fn unguarded(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
}

async fn boot(builder: ApplicationBuilder) -> Result<(), String> {
    builder
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn ops() -> BackroomPanel {
    BackroomPanel::new("Ops")
        .id("ops")
        .api("/api/ops/v2")
        .admin_roles(["admin"])
}

/// A subscriber that keeps every event's fields as text.
struct Capture(std::sync::Arc<std::sync::Mutex<String>>);

impl tracing::field::Visit for Capture {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut Capture(std::sync::Arc::clone(&self.0)));
        self.0.lock().unwrap().push('\n');
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// What booting `panel` (in an app with no session guard) logs.
async fn boot_log(panel: BackroomPanel) -> String {
    let log: std::sync::Arc<std::sync::Mutex<String>> = std::sync::Arc::default();
    let guard = tracing::subscriber::set_default(Capture(std::sync::Arc::clone(&log)));
    boot(unguarded(vec![panel])).await.expect("boots");
    drop(guard);
    log.lock().unwrap().clone()
}

/// An extension nothing renders: its files are what a headless panel doesn't serve.
fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .stylesheet("a.css")
        .element("ext-a-field")
}

/// A panel with no `actor_resolver` locks its sessions: said for a web panel only, since a
/// headless one has none. A headless panel with extensions says their files aren't served.
/// One test, so no other boot logs while the subscriber is in place.
#[laravel::test]
async fn boot_warnings_follow_the_web_path() {
    let locked = "no actor_resolver configured";
    let unserved = "panel `ops` has no web path; its extensions' files aren't served";
    let web = boot_log(ops().extension(ext())).await;
    assert!(web.contains(locked), "{web}");
    assert!(!web.contains(unserved), "{web}");
    let headless = boot_log(ops().no_web()).await;
    assert!(!headless.contains(locked), "{headless}");
    assert!(!headless.contains(unserved), "{headless}");
    let with_extension = boot_log(ops().no_web().extension(ext())).await;
    assert!(with_extension.contains(unserved), "{with_extension}");
    assert!(!with_extension.contains(locked), "{with_extension}");
}
