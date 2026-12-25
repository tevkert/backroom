//! `.element(..)` reaches the SPA manifest: `x-admin.element` on a resource field's
//! read, create and update schemas, a computed field, a page record section, and action inputs (both
//! macro forms, list uploads on the array); `element` on dashboard, page board, list strip and
//! record strip items and on pages; absent when unset. MCP never carries any of it.

use crate::common;

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const KEY: i64 = 32_002;

/// The fixture extension, declaring every element this module uses.
pub fn full() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .stylesheet("a.css")
        .element("ext-a-field")
        .element("ext-shout")
        .element("ext-location")
        .element("ext-reason")
        .element("ext-files")
        .element("ext-strip")
        .element("ext-tile")
        .element("ext-list")
        .element("ext-page")
        .element("ext-unused")
}

#[model(table = "m17_settings")]
#[derive(Admin)]
pub struct M32Shop {
    pub id: i64,
    pub shop_name: String,
    pub support_email: String,
    pub maintenance: bool,
    pub note: String,
}

#[backroom::resource]
impl ModelResource for M32Shop {
    fn options(o: &mut Options<Self>) {
        o.label("Shops");
        o.widget(shop_tile);
        o.list_widget(shop_count);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M32Shop::id);
        f.field(M32Shop::shop_name).element("ext-a-field");
        f.field(M32Shop::support_email);
        f.field(M32Shop::maintenance);
        f.field(M32Shop::note);
        f.computed("shout", (M32Shop::shop_name,), |(name,): (String,)| name.to_uppercase())
            .element("ext-shout");
    }

    fn actions() -> Actions<Self> {
        actions![relocate, hold, attach]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct RelocateInput {
    pub location: String,
    pub note: Option<String>,
}

/// Moves the shop (the struct form: `elements(..)`).
#[backroom::action(mutating, roles("admin"), elements(location = "ext-location"))]
async fn relocate(_: Targets<M32Shop>, input: RelocateInput) -> backroom::Result<ActionResponse> {
    let _ = (input.location, input.note);
    Ok(ActionResponse::message("Moved."))
}

/// Holds the shop (the parameter form: `#[input(element = ..)]`).
#[backroom::action(mutating, roles("admin"))]
async fn hold(
    _: Targets<M32Shop>,
    #[input(element = "ext-reason", help = "Why")] reason: String,
    #[input] until: Option<String>,
) -> backroom::Result<ActionResponse> {
    let _ = (reason, until);
    Ok(ActionResponse::message("Held."))
}

/// Attaches files (a list upload with an element).
#[backroom::action(mutating, roles("admin"))]
async fn attach(
    _: Targets<M32Shop>,
    #[input(upload = ActionUpload::new(Accept::PDF), element = "ext-files")] files: Vec<Upload>,
) -> backroom::Result<ActionResponse> {
    let _ = files;
    Ok(ActionResponse::message("Attached."))
}

/// A dashboard and page-board widget with an element.
#[backroom::widget(roles("admin"), unscoped, element = "ext-strip")]
pub async fn strip(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(3))
}

/// A widget without one.
#[backroom::widget(roles("admin"), unscoped)]
pub async fn plain(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A record widget with an element.
#[backroom::widget(record(M32Shop::shop_name), roles("admin"), element = "ext-tile")]
pub async fn shop_tile(_: &AdminContext, _: Picked<'_, M32Shop>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(4))
}

/// A list widget with an element.
#[backroom::widget(roles("admin"), element = "ext-list")]
pub async fn shop_count(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(5))
}

pub fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .extension(full())
        .dashboard(|d| d.widget(strip).widget(plain).rest())
        .page(
            Page::new("bench", "Bench")
                .element("ext-page")
                .widget(strip)
                .record::<M32Shop>(KEY)
                .section_id("shop"),
        )
        .page(Page::new("desk", "Desk").widget(plain))
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

pub async fn seed(app: &Application) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(format!(
                "INSERT INTO m17_settings (id, shop_name, support_email, maintenance, note) VALUES \
                 ({KEY}, 'Shop', 'help@example.com', FALSE, 'internal')"
            )))
            .statement()
            .await
    })
    .await
    .expect("the shop row");
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry[key] == value)
        .unwrap_or_else(|| panic!("`{key}` = `{value}` in {list}"))
}

#[laravel::test(app = app)]
async fn fields_and_inputs_carry_their_element(app: Application) {
    seed(&app).await;
    let admin = common::token(&app, "user:m32-manifest", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let shops = find(&schema["resources"], "slug", "m32-shops");
    let field = |name: &str| {
        shops["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|field| field["x-admin"]["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} in {shops}"))
    };
    // The field's one schema serves read, create and update forms (its nested `create_schema`
    // overrides validation only).
    let name = field("shop_name");
    assert_eq!(name["x-admin"]["element"], "ext-a-field", "{name}");
    assert!(
        field("support_email")["x-admin"].get("element").is_none(),
        "unset is absent"
    );
    assert_eq!(field("shout")["x-admin"]["element"], "ext-shout");

    let action = |name: &str| find(&shops["actions"], "name", name).clone();
    let moved = action("relocate");
    assert_eq!(
        moved["input_schema"]["properties"]["location"]["x-admin"]["element"],
        "ext-location"
    );
    assert!(
        moved["input_schema"]["properties"]["note"]
            .get("x-admin")
            .is_none_or(|admin| admin.get("element").is_none())
    );
    let held = action("hold");
    assert_eq!(
        held["input_schema"]["properties"]["reason"]["x-admin"]["element"],
        "ext-reason"
    );
    // A list upload: the element on the array, the file marker on `items`.
    let files = &action("attach")["input_schema"]["properties"]["files"];
    assert_eq!(files["x-admin"]["element"], "ext-files", "{files}");
    assert_eq!(files["items"]["x-admin"]["kind"], "file", "{files}");
    assert!(files["items"]["x-admin"].get("element").is_none(), "{files}");

    // A page record section's schemas use the same writer.
    let bench = find(&schema["pages"], "id", "bench");
    let section = find(&bench["sections"], "section", "shop");
    let section_field = section["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|field| field["x-admin"]["name"] == "shop_name")
        .unwrap_or_else(|| panic!("{section}"));
    assert_eq!(section_field["x-admin"]["element"], "ext-a-field", "{section}");
}

#[laravel::test(app = app)]
async fn items_and_pages_carry_their_element(app: Application) {
    seed(&app).await;
    let admin = common::token(&app, "user:m32-manifest", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let dashboard = &schema["dashboard"]["items"];
    assert_eq!(find(dashboard, "id", "strip")["element"], "ext-strip", "{dashboard}");
    assert!(find(dashboard, "id", "plain").get("element").is_none(), "{dashboard}");

    let bench = find(&schema["pages"], "id", "bench");
    assert_eq!(bench["element"], "ext-page", "{bench}");
    let desk = find(&schema["pages"], "id", "desk");
    assert!(desk.get("element").is_none(), "{desk}");
    let board = bench["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|section| section["kind"] == "board")
        .unwrap_or_else(|| panic!("a board: {bench}"));
    assert_eq!(find(&board["items"], "id", "strip")["element"], "ext-strip", "{board}");

    let shops = find(&schema["resources"], "slug", "m32-shops");
    assert_eq!(
        find(&shops["list_widgets"], "id", "shop-count")["element"],
        "ext-list",
        "{shops}"
    );
    assert_eq!(
        find(&shops["record_widgets"], "id", "shop-tile")["element"],
        "ext-tile",
        "{shops}"
    );
}

/// Nothing about extensions reaches MCP, for a human who may update the record section.
#[laravel::test(app = app)]
async fn mcp_never_mentions_an_element(app: Application) {
    seed(&app).await;
    let admin = common::token(&app, "user:m32-mcp", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let bot = common::token(&app, "agent:m32-mcp", ActorKind::Agent, &["admin"]).await;
    let tags: Vec<String> = [
        "ext-a-field",
        "ext-shout",
        "ext-location",
        "ext-reason",
        "ext-files",
        "ext-strip",
        "ext-tile",
        "ext-list",
        "ext-page",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = |suffix: &str| {
        tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .find(|name| name.starts_with("m32") && name.ends_with(suffix))
            .unwrap_or_else(|| panic!("an m32 `{suffix}` tool"))
            .to_owned()
    };
    let (get, widgets) = (tool("_get"), tool("_widgets"));
    for raw in [&admin_agent, &bot] {
        common::assert_mcp_never_mentions(
            &app,
            raw,
            &common::Mentions {
                keys: vec!["element".to_owned()],
                strings: tags.clone(),
                calls: vec![
                    (get.clone(), json!({ "id": KEY })),
                    (widgets.clone(), json!({ "id": KEY })),
                ],
                min_pages: 1,
            },
        )
        .await;
    }
}

/// A caller who sees no page checks no page surface, so `min_pages` fails it
/// (an error envelope fails it too: `m32_mentions`).
#[laravel::test(app = app)]
#[should_panic(expected = "pages_list listed 0 pages, fewer than 1")]
async fn mcp_never_mentions_refuses_too_few_pages(app: Application) {
    seed(&app).await;
    let nobody = common::token(&app, "user:m32-nobody", ActorKind::Human, &[]).await;
    let nobody_agent = common::agent_of(&app, &nobody).await;
    common::assert_mcp_never_mentions(
        &app,
        &nobody_agent,
        &common::Mentions {
            min_pages: 1,
            ..Default::default()
        },
    )
    .await;
}
