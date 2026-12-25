//! `shell_element` / `shell_element_for` reach the viewer's manifest
//! (`panel.shell_elements`, in registration order, role-filtered, never for agents, absent when
//! none) and the bootstrap (every tag, through the elements writer); a seam that names a shell tag, or a
//! fifth shell element, is a boot error.

use crate::common;
use crate::common::user;

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// The fixture extension: one shell element for everyone, one for admins, and a seam tag.
pub fn guide() -> Extension {
    Extension::new("a", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .shell_element("a-tour")
        .shell_element_for("a-inbox", ["admin", "ops"])
        .element("a-field")
}

/// A second extension, registered after the first: its shell element mounts last.
pub fn second() -> Extension {
    Extension::new("b", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .shell_element_for("b-ops", ["ops"])
}

/// A board widget, so the panel has a page.
#[backroom::widget(roles("admin"), unscoped)]
pub async fn m33_count(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(3))
}

pub fn panel() -> BackroomPanel {
    common::panel()
        .extension(guide())
        .extension(second())
        .page(Page::new("desk", "Desk").widget(m33_count))
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

fn plain_app() -> Application {
    common::configure().create()
}

async fn schema(app: &Application, token: &str) -> (Value, String) {
    let reply = app.get(format!("{API}/schema")).token(token).await;
    reply.assert_ok();
    let etag = reply.header("etag").expect("an ETag").to_owned();
    (reply.json(), etag)
}

#[laravel::test(app = app)]
async fn the_manifest_lists_the_viewers_shell_elements(app: Application) {
    let admin = common::token(&app, "user:m33-admin", ActorKind::Human, &["admin"]).await;
    let ops = common::token(&app, "user:m33-ops", ActorKind::Human, &["ops"]).await;
    let both = common::token(&app, "user:m33-both", ActorKind::Human, &["ops", "admin"]).await;
    let plain = common::token(&app, "user:m33-plain", ActorKind::Human, &["viewer"]).await;
    let bot = common::token(&app, "agent:m33-bot", ActorKind::Agent, &["admin", "ops"]).await;
    let service = common::token(&app, "service:m33-sync", ActorKind::Service, &["ops"]).await;

    let (body, etag) = schema(&app, &admin).await;
    assert_eq!(body["panel"]["shell_elements"], json!(["a-tour", "a-inbox"]));
    // Configuration only: the same viewer reads the same revision.
    assert_eq!(schema(&app, &admin).await.1, etag);
    assert_eq!(
        schema(&app, &ops).await.0["panel"]["shell_elements"],
        json!(["a-tour", "a-inbox", "b-ops"])
    );
    assert_eq!(
        schema(&app, &both).await.0["panel"]["shell_elements"],
        json!(["a-tour", "a-inbox", "b-ops"])
    );
    assert_eq!(
        schema(&app, &plain).await.0["panel"]["shell_elements"],
        json!(["a-tour"])
    );
    // Agents don't use the SPA.
    let agent = schema(&app, &bot).await.0;
    assert!(agent["panel"].get("shell_elements").is_none(), "{}", agent["panel"]);
    // Nor do services: only humans get shell elements.
    let service = schema(&app, &service).await.0;
    assert!(service["panel"].get("shell_elements").is_none(), "{}", service["panel"]);
}

#[laravel::test(app = plain_app)]
async fn no_shell_element_no_key(app: Application) {
    let admin = common::token(&app, "user:m33-admin", ActorKind::Human, &["admin"]).await;
    let body = schema(&app, &admin).await.0;
    assert!(body["panel"].get("shell_elements").is_none(), "{}", body["panel"]);
}

fn bootstrap(html: &str) -> Value {
    common::bootstrap_of(html)
}

/// The bootstrap lists every declared tag, whoever views it (the elements writer, unchanged).
#[laravel::test(app = app)]
async fn the_bootstrap_lists_every_shell_tag(app: Application) {
    let viewer = user(&app, "viewer@example.com", "viewer").await;
    let html = app.get("/admin").acting_as(&viewer).await.assert_ok().text();
    let extensions = &bootstrap(&html)["extensions"];
    assert_eq!(extensions[0]["elements"], json!(["a-tour", "a-inbox", "a-field"]));
    assert_eq!(extensions[1]["elements"], json!(["b-ops"]));
}

pub mod wrong {
    //! Seams that name a shell tag.
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m17_settings")]
    #[derive(Admin)]
    pub struct M33Shop {
        pub id: i64,
        pub shop_name: String,
    }

    #[backroom::resource]
    impl ModelResource for M33Shop {
        fn fields(f: &mut Fields<Self>) {
            f.field(M33Shop::id);
            f.field(M33Shop::shop_name).element("a-tour");
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }
    }

    #[backroom::widget(roles("admin"), element = "a-inbox")]
    pub async fn m33_tile(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }
}

async fn boot(panel: BackroomPanel) -> Result<(), String> {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn bare(id: &str) -> BackroomPanel {
    BackroomPanel::new(format!("m33 {id}"))
        .id(id)
        .web_path(format!("/{id}"))
        .admin_roles(["admin"])
}

/// A field, a dashboard widget or a page that names a shell tag is refused, naming the
/// site and the declaring extension; so are an empty role list and a fifth shell element.
#[laravel::test]
async fn a_seam_may_not_use_a_shell_element() {
    let field = boot(
        bare("main")
            .discover("it_m33::m33_shell_elements::wrong")
            .extension(guide()),
    )
    .await
    .expect_err("a field names a shell tag");
    assert!(
        field.contains(
            "field `shop_name` of resource `m33-shops` uses element `a-tour`, which extension `a` declares as a shell element"
        ),
        "{field}"
    );
    assert!(field.contains("backroom panel `main`:"), "the panel is named: {field}");

    let widget = boot(bare("main").extension(guide()).dashboard(|d| d.widget(wrong::m33_tile)))
        .await
        .expect_err("a widget names a shell tag");
    assert!(
        widget.contains("widget `m33-tile` uses element `a-inbox`, which extension `a` declares as a shell element"),
        "{widget}"
    );

    let page = boot(
        bare("main")
            .extension(guide())
            .page(Page::new("tour", "Tour").element("a-tour").widget(m33_count)),
    )
    .await
    .expect_err("a page names a shell tag");
    assert!(
        page.contains("page `tour` uses element `a-tour`, which extension `a` declares as a shell element"),
        "{page}"
    );

    let none: [&str; 0] = [];
    let roles = boot(
        bare("main").extension(
            Extension::new("a", laravel::embed!("tests/m32_ext"))
                .abi(1)
                .module("a.js")
                .shell_element_for("a-inbox", none),
        ),
    )
    .await
    .expect_err("no role");
    assert!(
        roles.contains("`shell_element_for(\"a-inbox\", [])` names no role"),
        "{roles}"
    );

    let five = Extension::new("c", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .shell_element("c-one")
        .shell_element("c-two");
    let error = boot(bare("main").extension(guide()).extension(second()).extension(five))
        .await
        .expect_err("five shell elements");
    assert!(
        error.contains("extension `c`: shell element `c-two` is the panel's 5th; at most 4"),
        "{error}"
    );

    // An extension with only shell tags boots.
    boot(bare("main").extension(second())).await.expect("only shell tags");
}
