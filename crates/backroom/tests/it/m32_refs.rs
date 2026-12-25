//! An element reference is checked at boot. Each site that
//! names a tag no extension on its panel declares (though another panel's does) is a boot error
//! naming the site; so are `elements(..)` naming a non-property, `.element(..)` on a password field,
//! and an element on a stats card.

use crate::m32_manifest::{self, M32Shop, plain, strip};

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// Every tag this module and `m32_manifest` reference.
const TAGS: &[&str] = &[
    "ext-a-field",
    "ext-shout",
    "ext-location",
    "ext-reason",
    "ext-files",
    "ext-strip",
    "ext-tile",
    "ext-list",
    "ext-page",
    "ext-board",
    "ext-ping",
];

/// The fixture extension declaring every tag but `missing`.
fn declaring_all_but(missing: &str) -> Extension {
    TAGS.iter().filter(|tag| **tag != missing).fold(
        Extension::new("ext", laravel::embed!("tests/m32_ext"))
            .abi(1)
            .module("a.js"),
        |extension, tag| extension.element(*tag),
    )
}

fn boot_app(panels: Vec<BackroomPanel>) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
}

async fn boot(panels: Vec<BackroomPanel>) -> Result<(), String> {
    boot_app(panels)
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn panel(id: &str) -> BackroomPanel {
    BackroomPanel::new(format!("m32 {id}"))
        .id(id)
        .web_path(format!("/{id}"))
        .admin_roles(["admin"])
}

/// A board-only widget with an element.
#[backroom::widget(roles("admin"), element = "ext-board")]
pub async fn board(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(6))
}

/// A page-owned action whose input has an element.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn ping(#[input(element = "ext-ping")] host: String) -> backroom::Result<ActionResponse> {
    let _ = host;
    Ok(ActionResponse::message("Pong."))
}

/// The `m32_manifest` sites (fields, computed field, resource action inputs in both macro forms and
/// on a list upload, record and list widgets, a dashboard widget, a page) plus a page board widget
/// and a page owner's action input.
fn sites(id: &str, extension: Extension) -> BackroomPanel {
    panel(id)
        .discover("it_m32::m32_manifest")
        .extension(extension)
        .dashboard(|d| d.widget(strip).widget(plain))
        .page(
            Page::new("bench", "Bench")
                .element("ext-page")
                .widget(board)
                .record::<M32Shop>(32_002)
                .section_id("shop"),
        )
        .page(Page::new("tools", "Tools").standalone_action(ping))
}

/// Each tag in `TAGS` and the site that names it.
const SITES: [(&str, &str); 11] = [
    ("ext-a-field", "field `shop_name` of resource `m32-shops`"),
    ("ext-shout", "field `shout` of resource `m32-shops`"),
    ("ext-location", "input `location` of action `relocate` of `m32-shops`"),
    ("ext-reason", "input `reason` of action `hold` of `m32-shops`"),
    ("ext-files", "input `files` of action `attach` of `m32-shops`"),
    ("ext-tile", "record widget `shop-tile` of resource `m32-shops`"),
    ("ext-list", "list widget `shop-count` of resource `m32-shops`"),
    ("ext-strip", "widget `strip`"),
    ("ext-page", "page `bench`"),
    ("ext-board", "widget `board` on page `bench`"),
    ("ext-ping", "input `host` of action `ping` of `page.tools`"),
];

#[laravel::test]
async fn every_site_names_a_declared_element() {
    boot(vec![sites("main", declaring_all_but(""))])
        .await
        .expect("every tag declared");
    for (tag, site) in SITES {
        // Declared on the other panel, which boots; this panel's own extension decides.
        let error = boot(vec![
            sites("main", declaring_all_but(tag)),
            panel("ops").extension(m32_manifest::full()),
        ])
        .await
        .expect_err(tag);
        assert!(
            error.contains(&format!(
                "{site} uses element `{tag}`, which no extension on this panel declares; add `.element(\"{tag}\")`"
            )),
            "{tag}: {error}"
        );
        assert!(error.contains("main"), "the panel is named: {error}");
        assert!(!error.contains('\n'), "{tag}: one problem: {error}");
    }
    // An extension declaring none of them: every site is reported.
    let none = Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-other");
    let error = boot(vec![sites("main", none)]).await.expect_err("none declared");
    assert!(
        error.contains(&format!("failed with {} configuration problems:", SITES.len())),
        "{error}"
    );
    for (tag, site) in SITES {
        assert!(
            error.contains(&format!("{site} uses element `{tag}`")),
            "{tag}: {error}"
        );
    }
    // No extension at all: the same error.
    let error = boot(vec![
        panel("main")
            .discover("it_m32::m32_manifest")
            .dashboard(|d| d.widget(plain)),
    ])
    .await
    .expect_err("no extension");
    assert!(error.contains("uses element `ext-"), "{error}");
}

pub mod not_a_property {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m17_settings")]
    #[derive(Admin)]
    pub struct M32Stray {
        pub id: i64,
        pub shop_name: String,
    }

    #[backroom::resource]
    impl ModelResource for M32Stray {
        fn actions() -> Actions<Self> {
            actions![rename]
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[derive(serde::Deserialize, schemars::JsonSchema)]
    pub struct RenameInput {
        pub name: String,
    }

    /// `elements` names `title`, which the input doesn't have.
    #[backroom::action(mutating, roles("admin"), elements(title = "ext-a-field"))]
    async fn rename(_: Targets<M32Stray>, input: RenameInput) -> backroom::Result<ActionResponse> {
        let _ = input.name;
        Ok(ActionResponse::message("Renamed."))
    }
}

pub mod password {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m17_settings")]
    #[derive(Admin)]
    pub struct M32Secret {
        pub id: i64,
        #[serde(skip)]
        pub pin: laravel::hash::PasswordHash,
    }

    #[backroom::resource]
    impl ModelResource for M32Secret {
        fn fields(f: &mut Fields<Self>) {
            f.field(M32Secret::id);
            f.field(M32Secret::pin).password().element("ext-a-field");
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }
}

pub mod stats_list {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m17_settings")]
    #[derive(Admin)]
    pub struct M32Tally {
        pub id: i64,
        pub shop_name: String,
    }

    #[backroom::resource]
    impl ModelResource for M32Tally {
        fn options(o: &mut Options<Self>) {
            o.list_widget(tally);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[backroom::widget(roles("admin"), stats = 1, element = "ext-a-field")]
    pub async fn tally(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
        Ok(StatsData::new())
    }
}

/// A dashboard stats card with an element.
#[backroom::widget(roles("admin"), stats = 1, element = "ext-a-field")]
pub async fn pulse(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new())
}

fn one(module: &str) -> BackroomPanel {
    panel("main")
        .discover(format!("it_m32::m32_refs::{module}"))
        .extension(crate::m32_boot::ext())
}

#[laravel::test]
async fn elements_must_name_input_properties() {
    let error = boot(vec![one("not_a_property")]).await.expect_err("non-property");
    assert!(
        error.contains("action `rename` of `m32-strays`: `elements` names `title`, which isn't an input property"),
        "{error}"
    );
}

#[laravel::test]
async fn a_password_keeps_backrooms_input() {
    let error = boot(vec![one("password")]).await.expect_err("password");
    assert!(
        error.contains("field `pin` of resource `m32-secrets`: a password field keeps backroom's input"),
        "{error}"
    );
}

/// A stats card of each kind refuses an element (a record widget is never one: the macro refuses
/// `stats` with `record(..)`).
#[laravel::test]
async fn a_stats_card_has_no_single_body() {
    let stats = "is a stats card, which has no single body for an element";
    let error = boot(vec![one("stats_list")]).await.expect_err("list");
    assert!(
        error.contains(&format!("list widget `tally` of resource `m32-tallies` {stats}")),
        "{error}"
    );
    assert!(!error.contains("declares as a shell element"), "{error}");
    let error = boot(vec![panel("main").extension(crate::m32_boot::ext()).widget(pulse)])
        .await
        .expect_err("dashboard");
    assert!(error.contains(&format!("widget `pulse` {stats}")), "{error}");
    assert!(!error.contains("declares as a shell element"), "{error}");
    let error = boot(vec![
        panel("main")
            .extension(crate::m32_boot::ext())
            .page(Page::new("p", "P").widget(pulse)),
    ])
    .await
    .expect_err("board");
    assert!(
        error.contains(&format!("widget `pulse` on page `p` {stats}")),
        "{error}"
    );
}

pub mod inline_group {
    use backroom::prelude::*;

    #[derive(serde::Deserialize, schemars::JsonSchema)]
    pub struct Spot {
        pub location: String,
    }

    #[backroom::action(standalone, mutating, roles("admin"), elements(location = "ext-location"))]
    pub async fn pin(input: Spot) -> backroom::Result<ActionResponse> {
        let _ = input.location;
        Ok(ActionResponse::message("Pinned."))
    }

    #[backroom::action(standalone, mutating, roles("admin"), elements(location = "ext-location"))]
    pub async fn mark(input: Spot) -> backroom::Result<ActionResponse> {
        let _ = input.location;
        Ok(ActionResponse::message("Marked."))
    }

    #[backroom::action(standalone, mutating, roles("admin"))]
    pub async fn plain(input: Spot) -> backroom::Result<ActionResponse> {
        let _ = input.location;
        Ok(ActionResponse::message("Plain."))
    }
}

/// One inline form renders each input once, so the group's actions name the same elements.
#[laravel::test]
async fn inline_actions_share_their_elements() {
    let page = |second: &str| {
        let page = Page::new("spots", "Spots").standalone_action(inline_group::pin);
        let page = match second {
            "mark" => page.standalone_action(inline_group::mark),
            _ => page.standalone_action(inline_group::plain),
        };
        page.actions_inline(["pin", second])
    };
    let error = boot(vec![panel("main").extension(declaring_all_but("")).page(page("plain"))])
        .await
        .expect_err("different elements");
    assert!(
        error.contains("share one input form; `pin` and `plain` render their inputs with different elements"),
        "{error}"
    );
    boot(vec![panel("main").extension(declaring_all_but("")).page(page("mark"))])
        .await
        .expect("alike elements boot");
}

/// The fixture extension declaring every tag, `shell` as a shell element.
fn declaring_as_shell(shell: &str) -> Extension {
    TAGS.iter().fold(
        Extension::new("ext", laravel::embed!("tests/m32_ext"))
            .abi(1)
            .module("a.js"),
        |extension, tag| {
            if *tag == shell {
                extension.shell_element(*tag)
            } else {
                extension.element(*tag)
            }
        },
    )
}

/// Every seam site that names a shell element is refused, naming the site,
/// the tag and the declaring extension.
#[laravel::test]
async fn every_site_refuses_a_shell_element() {
    for (tag, site) in SITES {
        let error = boot(vec![sites("main", declaring_as_shell(tag))]).await.expect_err(tag);
        assert!(
            error.contains(&format!(
                "{site} uses element `{tag}`, which extension `ext` declares as a shell element"
            )),
            "{tag}: {error}"
        );
        assert!(error.contains("backroom panel `main`:"), "the panel is named: {error}");
    }
}

/// The stats-card check runs before the shell-element check, so a stats card naming a shell element reports that it
/// has no single body, not the shell element.
#[laravel::test]
async fn a_stats_card_naming_a_shell_element_reports_d21() {
    let shell = || {
        Extension::new("ext", laravel::embed!("tests/m32_ext"))
            .abi(1)
            .module("a.js")
            .shell_element("ext-a-field")
    };
    let stats = "is a stats card, which has no single body for an element";
    let error = boot(vec![
        panel("main")
            .discover("it_m32::m32_refs::stats_list")
            .extension(shell()),
    ])
    .await
    .expect_err("list");
    assert!(
        error.contains(&format!("list widget `tally` of resource `m32-tallies` {stats}")),
        "{error}"
    );
    assert!(!error.contains("declares as a shell element"), "{error}");
    let error = boot(vec![panel("main").extension(shell()).widget(pulse)])
        .await
        .expect_err("dashboard");
    assert!(error.contains(&format!("widget `pulse` {stats}")), "{error}");
    assert!(!error.contains("declares as a shell element"), "{error}");
}
