//! The app's stylesheets (boot checks, order, nonce, escaping) and nav link targets
//! (`new_tab` on the wire, the boot refusal on list links), and the manifest's explicit flags.

use crate::common::{self, User};
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::Value;

/// A record a list nav link can name.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Note {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Note {
        fn fields(f: &mut Fields<Self>) {
            f.field(Note::status).filterable(true);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(move |providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn bare() -> BackroomPanel {
    BackroomPanel::new("shell").admin_roles(["admin"]).discover(fx::MODULE)
}

#[laravel::test]
async fn stylesheets_are_checked_at_boot() {
    for url in [
        "http://cdn.example.com/a.css",
        "//cdn.example.com/a.css",
        "javascript:alert(1)",
        "/a b.css",
        "",
    ] {
        let error = boot_error(bare().stylesheet(url)).await;
        assert!(
            error.contains("stylesheet") && error.contains("https URL"),
            "{url}: {error}"
        );
    }
    let error = boot_error(bare().stylesheet("/a.css").stylesheet("/a.css")).await;
    assert!(error.contains("stylesheet `/a.css` is added twice"), "{error}");
    let five = (0..5).fold(bare(), |panel, i| panel.stylesheet(format!("/{i}.css")));
    let error = boot_error(five).await;
    assert!(error.contains("at most 4 stylesheets"), "{error}");
}

#[laravel::test]
async fn a_list_nav_link_cant_open_a_new_tab() {
    let error =
        boot_error(bare().nav(NavLink::list::<fx::Note>("Drafts", field(fx::Note::status).eq("draft")).new_tab()))
            .await;
    assert!(
        error.contains("nav link `Drafts`") && error.contains("drop `.new_tab()`"),
        "{error}"
    );
}

fn styled() -> Application {
    common::configure_with(
        common::panel()
            .discover(fx::MODULE)
            .stylesheet("/brand/theme.css")
            .stylesheet("https://cdn.example.com/x.css?a=1&b=\"2\"")
            .nav(NavLink::external("Docs", "https://docs.example.com"))
            .nav(NavLink::external("Shop", "https://shop.example.com").same_tab())
            .nav(NavLink::path("Horizon", "/horizon"))
            .nav(NavLink::path("Reports", "/reports").new_tab())
            .nav(NavLink::list::<fx::Note>("Drafts", field(fx::Note::status).eq("draft")))
            .nav(NavLink::list::<fx::Note>("Live", field(fx::Note::status).eq("live")).same_tab()),
    )
    .create()
}

/// In order, after the bundle's CSS and the shell's scripts, nonced, escaped.
#[laravel::test(app = styled)]
async fn the_shell_links_the_apps_stylesheets(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let shell = app.get("/admin").acting_as(&admin).await;
    shell.assert_ok();
    let html = shell.text();
    let first = html
        .find(r#"<link rel="stylesheet" href="/brand/theme.css""#)
        .unwrap_or_else(|| panic!("{html}"));
    let second = html
        .find(r#"href="https://cdn.example.com/x.css?a=1&amp;b=&quot;2&quot;""#)
        .unwrap_or_else(|| panic!("{html}"));
    assert!(first < second, "{html}");
    assert!(html[first..].contains("data-backroom-stylesheet"), "{html}");
    let bootstrap = html.find("backroom-bootstrap").expect("bootstrap");
    assert!(bootstrap < first, "after the shell's own scripts: {html}");
    if let Some(bundle) = html.find("app.css?id=") {
        assert!(bundle < first, "after the bundle's CSS: {html}");
    }
}

/// `new_tab` on the wire for each kind, `external` kept.
#[laravel::test(app = styled)]
async fn nav_links_say_where_they_open(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let schema = app.get("/admin/api/v2/schema").acting_as(&admin).await.json();
    let nav = schema["nav"].as_array().expect("nav").clone();
    let by_label = |label: &str| -> Value {
        nav.iter()
            .find(|item| item["label"] == label)
            .cloned()
            .unwrap_or_else(|| panic!("{label}: {nav:?}"))
    };
    for (label, external, new_tab) in [
        ("Docs", true, true),
        ("Shop", true, false),
        ("Horizon", false, false),
        ("Reports", false, true),
        ("Drafts", false, false),
        ("Live", false, false),
    ] {
        let item = by_label(label);
        assert_eq!(item["external"], external, "{item}");
        assert_eq!(item["new_tab"], new_tab, "{item}");
    }
}

/// Always explicit booleans.
#[laravel::test(app = styled)]
async fn the_manifest_says_whether_approvals_and_a_banner_exist(app: Application) {
    let admin: User = common::user(&app, "admin@example.com", "admin").await;
    let schema = app.get("/admin/api/v2/schema").acting_as(&admin).await.json();
    assert_eq!(schema["panel"]["has_approvals"], true, "main has a Bearer API and MCP");
    assert_eq!(schema["panel"]["has_banner"], false);
}
