//! `navigation` in the manifest, `group_keys` (per viewer, reserved suffixes,
//! the boot refusal on a clash) and `nav[].key` (the declaration index, for every viewer).

use crate::common::{self, User};
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RU: &str = r#"{ "Shop": "Магазин", "Ops": "Операции" }"#;

/// A resource and a page with navigation groups, for the boot check's other sources.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Shelf {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    #[backroom::resource]
    impl ModelResource for Shelf {
        fn options(o: &mut Options<Self>) {
            o.group("Shop");
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[backroom::widget(roles("admin"))]
    pub async fn tile(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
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
    BackroomPanel::new("nav").admin_roles(["admin"])
}

async fn schema(app: &Application, user: &User) -> (Value, String) {
    let response = app.get("/admin/api/v2/schema").acting_as(user).await;
    response.assert_ok();
    let etag = response.header("etag").expect("an ETag").to_owned();
    (response.json(), etag)
}

fn sidebar_app() -> Application {
    common::configure_with(common::panel()).create()
}

fn explicit_sidebar_app() -> Application {
    common::configure_with(common::panel().navigation(NavStyle::Sidebar)).create()
}

fn top_bar_app() -> Application {
    common::configure_with(common::panel().navigation(NavStyle::TopBar)).create()
}

#[laravel::test(app = sidebar_app)]
async fn the_sidebar_is_the_default_and_has_no_key(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (schema, _) = schema(&app, &admin).await;
    assert!(schema["panel"].get("navigation").is_none(), "{}", schema["panel"]);
    assert_eq!(NavStyle::default(), NavStyle::Sidebar);
}

#[laravel::test(app = explicit_sidebar_app)]
async fn an_explicit_sidebar_has_no_key_either(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (schema, _) = schema(&app, &admin).await;
    assert!(schema["panel"].get("navigation").is_none(), "{}", schema["panel"]);
}

#[laravel::test(app = top_bar_app)]
async fn the_top_bar_is_on_the_wire_and_the_etag_is_stable(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (first, etag) = schema(&app, &admin).await;
    assert_eq!(first["panel"]["navigation"], "top_bar");
    let (second, again) = schema(&app, &admin).await;
    assert_eq!(etag, again);
    assert_eq!(first, second);
}

/// Names that slug alike are refused at boot, naming both.
#[laravel::test]
async fn groups_that_slug_alike_are_refused_at_boot() {
    let error = boot_error(
        bare()
            .nav(NavLink::path("A", "/a").group("Shop"))
            .nav(NavLink::path("B", "/b").group("shop!")),
    )
    .await;
    assert!(
        error.contains("\"Shop\"") && error.contains("\"shop!\"") && error.contains("`shop`"),
        "{error}"
    );
    // A reserved name and the suffixed form an app wrote itself.
    let error = boot_error(
        bare()
            .nav(NavLink::path("A", "/a").group("Resources"))
            .nav(NavLink::path("B", "/b").group("resources 2")),
    )
    .await;
    assert!(error.contains("`resources-2`"), "{error}");
    // The same name twice is one group.
    let app = common::configure_with(
        common::panel()
            .nav(NavLink::path("A", "/a").group("Shop"))
            .nav(NavLink::path("B", "/b").group("Shop")),
    )
    .create();
    app.boot().await.expect("one group, declared twice");
}

/// A resource's group and a page's group are checked against each other.
#[laravel::test]
async fn a_resource_group_and_a_page_group_with_the_same_key_are_refused() {
    let error = boot_error(
        bare()
            .discover(fx::MODULE)
            .page(Page::new("shop-page", "Shop page").group("shop!").widget(fx::tile)),
    )
    .await;
    assert!(error.contains("\"Shop\"") && error.contains("\"shop!\""), "{error}");
}

fn empty_group_app() -> Application {
    common::configure_with(
        common::panel()
            .nav(NavLink::path("Loose", "/loose").group(""))
            .nav(NavLink::path("Named", "/named").group("Group")),
    )
    .create()
}

/// An empty group name is the default group (as the SPA reads it): no key of its
/// own, and no clash with a group whose key is `group`.
#[laravel::test(app = empty_group_app)]
async fn an_empty_group_is_the_default_group(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (schema, _) = schema(&app, &admin).await;
    assert_eq!(schema["panel"]["group_keys"], json!({ "Group": "group" }));
}

fn grouped() -> BackroomPanel {
    common::panel()
        .language("ru")
        .translations(common::lang(&[("ru.json", RU)]))
        .nav(NavLink::path("Governance link", "/g").group("Governance"))
        .nav(NavLink::path("Ops board", "/ops").group("Ops").roles(["ops"]))
        .nav(NavLink::path("Shop front", "/shop").group("Shop"))
        .nav(NavLink::path("Resources link", "/r").group("Resources"))
        .nav(NavLink::path("Café", "/cafe").group("Café & Bar"))
}

fn grouped_app() -> Application {
    common::configure_with(grouped()).create()
}

#[laravel::test(app = grouped_app)]
async fn group_keys_and_nav_keys(app: Application) {
    let ops = common::user(&app, "ops@example.com", "ops").await;
    let viewer = common::user(&app, "viewer@example.com", "viewer").await;
    let (for_ops, _) = schema(&app, &ops).await;
    let (for_viewer, _) = schema(&app, &viewer).await;

    // Reserved names always get the suffix; other names are slugs of the raw string.
    assert_eq!(for_ops["panel"]["group_keys"]["Governance"], "governance-2");
    assert_eq!(for_ops["panel"]["group_keys"]["Resources"], "resources-2");
    assert_eq!(for_ops["panel"]["group_keys"]["Café & Bar"], "café-bar");
    assert_eq!(for_ops["panel"]["group_keys"]["Ops"], "ops");

    // A group the viewer can't see isn't listed.
    assert!(
        for_viewer["panel"]["group_keys"].get("Ops").is_none(),
        "{}",
        for_viewer["panel"]
    );
    assert_eq!(for_viewer["panel"]["group_keys"]["Shop"], "shop");

    // Each link's key is its declaration index, whoever looks.
    let keys = |schema: &Value| -> Vec<(String, String)> {
        schema["nav"]
            .as_array()
            .expect("nav")
            .iter()
            .map(|item| {
                (
                    item["label"].as_str().unwrap().to_owned(),
                    item["key"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let (ops_keys, viewer_keys) = (keys(&for_ops), keys(&for_viewer));
    assert!(
        ops_keys.contains(&("Ops board".to_owned(), "1".to_owned())),
        "{ops_keys:?}"
    );
    assert!(
        ops_keys.contains(&("Shop front".to_owned(), "2".to_owned())),
        "{ops_keys:?}"
    );
    assert!(
        viewer_keys.contains(&("Shop front".to_owned(), "2".to_owned())),
        "{viewer_keys:?}"
    );
    assert!(
        viewer_keys.contains(&("Café".to_owned(), "4".to_owned())),
        "{viewer_keys:?}"
    );
    assert!(
        !viewer_keys.iter().any(|(label, _)| label == "Ops board"),
        "{viewer_keys:?}"
    );

    // The same keys in another language.
    let russian = app
        .get("/admin/api/v2/schema")
        .acting_as(&ops)
        .header("accept-language", "ru")
        .await;
    russian.assert_ok();
    let russian = russian.json();
    assert_eq!(russian["panel"]["group_keys"], for_ops["panel"]["group_keys"]);
    assert_eq!(keys(&russian), ops_keys);
    assert_eq!(
        for_ops["panel"]["group_keys"],
        json!({
            "Governance": "governance-2",
            "Ops": "ops",
            "Shop": "shop",
            "Resources": "resources-2",
            "Café & Bar": "café-bar",
        })
    );
}
