//! Headless panels at boot: the features that need a browser session are refused (in either
//! builder order), a headless panel needs no session guard, and element references are checked
//! for what the panel itself declares.

use crate::common::{self, User};
use crate::m49_fixtures as f;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// An app without `with_auth`: no session guard at all.
fn unguarded(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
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

/// The boot error of `panels` in the usual test app (with a session guard).
async fn refused(panels: Vec<BackroomPanel>) -> String {
    boot(common::configure_panels(panels))
        .await
        .expect_err("booting should fail")
}

fn ops() -> BackroomPanel {
    BackroomPanel::new("Ops")
        .id("ops")
        .api("/api/ops/v2")
        .admin_roles(["admin"])
}

/// Each feature that needs a browser session is refused with its own message, whichever
/// of `.no_web()` and the feature is called first.
#[laravel::test]
async fn browser_features_are_refused_on_a_headless_panel() {
    let cases: Vec<(&str, BackroomPanel, BackroomPanel, &str)> = vec![
        (
            "oauth",
            ops().no_web().oauth(|o| o),
            ops().oauth(|o| o).no_web(),
            "panel `ops`: .oauth(..) needs a web path (its issuer, consent page and endpoints live under it); drop .no_web() or .oauth(..)",
        ),
        (
            "personal tokens",
            ops().no_web().personal_tokens(|p| p),
            ops().personal_tokens(|p| p).no_web(),
            "panel `ops`: .personal_tokens(..) needs a web path (people mint them in their panel session); drop .no_web() or .personal_tokens(..)",
        ),
        (
            "impersonation",
            ops().no_web().impersonation::<User>(|i| i.auth_key(User::id)),
            ops().impersonation::<User>(|i| i.auth_key(User::id)).no_web(),
            ".impersonation(..) needs a web path (an admin starts and stops it in their panel session)",
        ),
        (
            "view-as",
            ops().no_web().view_as_from::<User>(["main"]),
            ops().view_as_from::<User>(["main"]).no_web(),
            "panel `ops`: .view_as_from(..) needs a web path (the view opens in this panel's browser session)",
        ),
    ];
    for (case, first, second, needle) in cases {
        for panel in [first, second] {
            let error = refused(vec![common::panel(), panel]).await;
            assert!(error.contains(needle), "{case}: {needle} in {error}");
        }
    }
    // A panel with both browser token features gets both problems.
    let error = refused(vec![ops().no_web().oauth(|o| o).personal_tokens(|p| p)]).await;
    assert!(error.contains(".oauth(..) needs a web path"), "{error}");
    assert!(error.contains(".personal_tokens(..) needs a web path"), "{error}");
}

/// A web panel's view-as can't name a headless target, and says why.
#[laravel::test]
async fn view_as_cant_open_a_headless_panel() {
    let main = common::panel().impersonation::<User>(|i| i.auth_key(User::id).target_panels(["ops"]));
    let error = refused(vec![main, ops().no_web()]).await;
    assert!(
        error.contains(
            "panel `main`: view-as can't open panel `ops`, which has no web path; drop it from target_panels(..)"
        ),
        "{error}"
    );
    assert!(!error.contains("doesn't list `main` in `view_as_from`"), "{error}");
}

/// A headless panel needs no session guard: it boots without one, and its impersonation is
/// refused once, for the web path it lacks.
#[laravel::test]
async fn a_headless_panel_needs_no_session_guard() {
    boot(unguarded(vec![f::ops()]))
        .await
        .expect("boots without a session guard");
    let error = boot(unguarded(vec![
        ops().no_web().impersonation::<User>(|i| i.auth_key(User::id)),
    ]))
    .await
    .expect_err("impersonation is refused");
    assert!(error.contains(".impersonation(..) needs a web path"), "{error}");
    assert!(!error.contains("session guard"), "{error}");
}

/// The fixture extension (`tests/m32_ext`): `ext-a-field` for seams, `ext-tour` for the shell.
fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-a-field")
        .shell_element("ext-tour")
}

/// Resources whose fields name elements.
pub mod elements {
    /// A field with a seam element.
    pub mod plain {
        use backroom::prelude::*;
        use laravel::model::model;

        pub const MODULE: &str = module_path!();

        #[model(table = "m17_settings")]
        #[derive(Admin)]
        pub struct M49Shop {
            pub id: i64,
            pub shop_name: String,
        }

        #[backroom::resource]
        impl ModelResource for M49Shop {
            fn fields(f: &mut Fields<Self>) {
                f.field(M49Shop::id);
                f.field(M49Shop::shop_name).element("ext-a-field");
            }

            fn policy() -> Policy<Self> {
                Policy::admins()
            }
        }
    }

    /// A seam naming a shell tag.
    pub mod shell {
        use backroom::prelude::*;
        use laravel::model::model;

        pub const MODULE: &str = module_path!();

        #[model(table = "m17_settings")]
        #[derive(Admin)]
        pub struct M49Tour {
            pub id: i64,
            pub shop_name: String,
        }

        #[backroom::resource]
        impl ModelResource for M49Tour {
            fn fields(f: &mut Fields<Self>) {
                f.field(M49Tour::id);
                f.field(M49Tour::shop_name).element("ext-tour");
            }

            fn policy() -> Policy<Self> {
                Policy::admins()
            }
        }
    }

    /// An element on a password field.
    pub mod password {
        use backroom::prelude::*;
        use laravel::model::model;

        pub const MODULE: &str = module_path!();

        #[model(table = "m17_settings")]
        #[derive(Admin)]
        pub struct M49Secret {
            pub id: i64,
            #[serde(skip)]
            pub pin: laravel::hash::PasswordHash,
        }

        #[backroom::resource]
        impl ModelResource for M49Secret {
            fn fields(f: &mut Fields<Self>) {
                f.field(M49Secret::id);
                f.field(M49Secret::pin).password().element("ext-a-field");
            }

            fn policy() -> Policy<Self> {
                Policy::admins()
            }
        }
    }
}

fn web(module: &str) -> BackroomPanel {
    BackroomPanel::new("Shop")
        .id("shop")
        .web_path("/shop")
        .admin_roles(["admin"])
        .discover(module)
}

fn headless(module: &str) -> BackroomPanel {
    ops().no_web().discover(module)
}

/// A headless panel renders no element, so a tag no extension on it declares is fine; what
/// the panel itself declares wrongly, and the rules that hold whatever the mount, are still
/// refused.
#[laravel::test]
async fn a_headless_panel_checks_only_what_it_declares() {
    // The same resource: on a web panel with the extension, on a headless one without.
    boot(unguarded(vec![
        web(elements::plain::MODULE).extension(ext()),
        headless(elements::plain::MODULE),
    ]))
    .await
    .expect("boots");
    // Without it on the web panel, still refused there.
    let error = boot(unguarded(vec![
        web(elements::plain::MODULE),
        headless(elements::plain::MODULE),
    ]))
    .await
    .expect_err("the web panel declares no element");
    assert!(error.contains("which no extension on this panel declares"), "{error}");
    assert!(error.contains("shop"), "{error}");
    // A password keeps backroom's input on a headless panel too.
    let error = boot(unguarded(vec![headless(elements::password::MODULE)]))
        .await
        .expect_err("a password element");
    assert!(error.contains("a password field keeps backroom's input"), "{error}");
    // A seam naming a tag its own extension declares as a shell element.
    let error = boot(unguarded(vec![headless(elements::shell::MODULE).extension(ext())]))
        .await
        .expect_err("a shell tag in a seam");
    assert!(error.contains("declares as a shell element"), "{error}");
    // An extension that can't load is refused whatever the mount.
    let error = boot(unguarded(vec![ops().no_web().extension(ext().module("missing.js"))]))
        .await
        .expect_err("a missing module");
    assert!(
        error.contains("module `missing.js` isn't in its embedded files"),
        "{error}"
    );
}
