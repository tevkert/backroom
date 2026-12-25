//! Record sections and settings: a section is a complete boundary
//! (a sentinel key never leaves the server), reads answer the scoped `Get` with an opaque version and
//! `editable`, writes are the kernel update with a required section version, the static `404`
//! writes no audit row, the operation's `403`, the scope's `404` and the guard's `404` hold during a write-point
//! pause, a section's files are served by its own route, and `pages_update` is the section route.

use std::cell::Cell;

use crate::common;
use crate::m17_files_fixtures::{self as fx, Product};

use backroom::prelude::*;
use backroom::testing::WritePoint;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
/// The settings row's key: it must never leave the server.
const KEY: i64 = 918_273;
const SENTINEL: &str = "918273";

thread_local! {
    /// What `user:mode*` may do now: 0 as the policy says, 1 no `Update`, 2 nothing in scope.
    static MODE: Cell<u8> = const { Cell::new(0) };
}

#[model(table = "m17_settings")]
#[derive(Admin)]
pub struct Setting {
    pub id: i64,
    pub shop_name: String,
    pub support_email: String,
    pub maintenance: bool,
    pub note: String,
}

#[backroom::resource]
impl ModelResource for Setting {
    fn options(o: &mut Options<Self>) {
        o.label("Shop settings").navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Setting::id);
        f.field(Setting::shop_name);
        f.field(Setting::support_email);
        f.field(Setting::maintenance).human_only();
        // Sections and layouts together: a section's manifest carries the resource's layout, projected
        // over what the actor sees (ops can't read `note`, so they get no "Notes" panel).
        f.panel("Notes", |f| {
            f.field(Setting::note).read_roles(["admin"]).human_only();
        })
        .collapsed();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let moded = ctx.actor.id.starts_with("user:mode");
        if !moded {
            return Ok(decided);
        }
        Ok(match (MODE.get(), op) {
            (1, Op::Update) => Access::Deny,
            (2, _) => Access::Scope(FilterExpr::eq("id", -1)),
            _ => decided,
        })
    }
}

/// Counts products, for ops.
#[backroom::widget(roles("admin", "ops"), reads(Product::status))]
async fn shelf(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Product>(ctx).count(None).await?))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(fx::MODULE)
        .discover(module_path!())
        .page(Page::settings::<Setting>(KEY))
        .page(
            Page::new("catalog", "Catalog")
                .record::<Product>(1)
                .section_id("mug")
                .read_only()
                .human_only(),
        )
        .page(
            Page::new("sign", "Sign")
                .record::<Setting>(KEY)
                .section_id("shop")
                .read_only(),
        )
        .page(
            Page::new("mixed", "Mixed")
                .record::<Product>(2)
                .section_id("old")
                .widget(shelf)
                .human_only(),
        )
        .page(
            Page::new("desk", "Desk")
                .record::<Product>(1)
                .section_id("mug")
                .human_only(),
        )
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn seed(app: &Application) {
    fx::execute(
        app,
        format!(
            "INSERT INTO m17_settings (id, shop_name, support_email, maintenance, note) VALUES \
             ({KEY}, 'Shop', 'help@example.com', FALSE, 'internal')"
        ),
    )
    .await;
    fx::products(app).await;
}

async fn human(app: &Application, id: &str, roles: &[&str]) -> String {
    common::token(app, id, ActorKind::Human, roles).await
}

async fn get(app: &Application, raw: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

async fn patch(app: &Application, raw: &str, path: &str, body: Value, version: Option<&str>) -> TestResponse {
    let request = app.patch(format!("{API}{path}")).token(raw).json(body);
    match version {
        Some(version) => request.header("if-match", format!("\"{version}\"")).await,
        None => request.await,
    }
}

fn page<'a>(schema: &'a Value, id: &str) -> &'a Value {
    schema["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == id))
        .unwrap_or(&Value::Null)
}

fn names(fields: &Value) -> Vec<String> {
    fields
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|field| field["x-admin"]["name"].as_str().map(str::to_owned))
        .collect()
}

async fn audits(app: &Application, outcome: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = '{outcome}' AND resource_slug = 'settings'"),
    )
    .await
}

#[laravel::test(app = app)]
async fn the_settings_page_is_a_section_admins_edit(app: Application) {
    seed(&app).await;
    let admin = human(&app, "user:admin", &["admin"]).await;
    let schema = get(&app, &admin, "/schema").await;
    schema.assert_ok();
    assert!(!schema.text().contains(SENTINEL), "the key leaked into /schema");
    let settings = page(&schema.json(), "settings").clone();
    assert_eq!(
        (&settings["title"], &settings["group"], &settings["icon"]),
        (&json!("Shop settings"), &json!("Settings"), &json!("settings")),
        "{settings}"
    );
    let section = &settings["sections"][0];
    assert_eq!(
        (&section["kind"], &section["section"], &section["resource"]),
        (&json!("record"), &json!("settings"), &json!("settings")),
        "{section}"
    );
    assert_eq!(
        names(&section["fields"]),
        ["shop_name", "support_email", "maintenance", "note"]
    );
    assert_eq!(section["abilities"]["update"], true);
    assert_eq!(section["layout"]["panels"][0]["name"], "Notes", "{section}");
    assert_eq!(section["layout"]["panels"][0]["collapsed"], true, "{section}");
    assert!(section["update_schema"]["properties"].get("id").is_none(), "{section}");
    assert!(
        section["update_schema"]["properties"].get("shop_name").is_some(),
        "{section}"
    );

    let read = get(&app, &admin, "/pages/settings/sections/settings").await;
    read.assert_ok();
    assert!(!read.text().contains(SENTINEL), "{}", read.text());
    let body = read.json();
    assert!(body["data"].get("id").is_none(), "{body}");
    assert_eq!(body["data"]["shop_name"], "Shop");
    assert_eq!(body["editable"], true);
    assert!(body.get("links").is_none(), "{body}");
    let version = body["version"].as_str().unwrap_or_default().to_owned();
    assert_eq!(version.len(), 22, "{version}");

    // No version: 422; an altered one: 409; nothing written, no audit row.
    patch(
        &app,
        &admin,
        "/pages/settings/sections/settings",
        json!({ "shop_name": "X" }),
        None,
    )
    .await
    .assert_status(422);
    let altered = format!("{}A", &version[..21]);
    let altered = if altered == version {
        format!("{}B", &version[..21])
    } else {
        altered
    };
    patch(
        &app,
        &admin,
        "/pages/settings/sections/settings",
        json!({ "shop_name": "X" }),
        Some(&altered),
    )
    .await
    .assert_status(409);
    assert_eq!(audits(&app, "ok").await, 0);

    let saved = patch(
        &app,
        &admin,
        "/pages/settings/sections/settings",
        json!({ "shop_name": "Shop 2" }),
        Some(&version),
    )
    .await;
    saved.assert_ok();
    assert!(!saved.text().contains(SENTINEL), "{}", saved.text());
    let reply = saved.json();
    assert_eq!(reply["data"]["shop_name"], "Shop 2", "{reply}");
    assert!(reply["data"].get("id").is_none(), "{reply}");
    assert!(reply.get("links").is_none(), "{reply}");
    assert_eq!(
        (&reply["editable"], &reply["abilities"]["update"]),
        (&json!(true), &json!(true))
    );
    let fresh = reply["version"].as_str().unwrap_or_default().to_owned();
    assert_eq!(fresh.len(), 22);
    assert_ne!(fresh, version);
    assert_eq!(audits(&app, "ok").await, 1, "one resource.updated row");

    // The old version is stale now.
    patch(
        &app,
        &admin,
        "/pages/settings/sections/settings",
        json!({ "shop_name": "Y" }),
        Some(&version),
    )
    .await
    .assert_status(409);
}

#[laravel::test(app = app)]
async fn ops_read_the_section_read_only(app: Application) {
    seed(&app).await;
    let ops = human(&app, "user:ops", &["ops"]).await;
    let schema = get(&app, &ops, "/schema").await.json();
    let section = &page(&schema, "settings")["sections"][0];
    assert_eq!(section["abilities"]["update"], false, "{section}");
    assert_eq!(section["update_schema"], Value::Null, "{section}");
    assert_eq!(names(&section["fields"]), ["shop_name", "support_email", "maintenance"]);
    assert_eq!(section["layout"]["panels"], json!([]), "{section}");
    let read = get(&app, &ops, "/pages/settings/sections/settings").await;
    read.assert_ok();
    assert_eq!(read.json()["editable"], false);
    assert!(read.json()["data"].get("note").is_none());
    // The operation-level `Update` denial is a `403`, with its denied row.
    let version = read.json()["version"].as_str().unwrap_or_default().to_owned();
    patch(
        &app,
        &ops,
        "/pages/settings/sections/settings",
        json!({ "maintenance": true }),
        Some(&version),
    )
    .await
    .assert_forbidden();
    assert_eq!(audits(&app, "denied").await, 1);
}

#[laravel::test(app = app)]
async fn agents_see_the_page_with_agents_and_their_agent_fields(app: Application) {
    seed(&app).await;
    let bot = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let schema = get(&app, &bot, "/schema").await.json();
    let ids: Vec<&str> = schema["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| page["id"].as_str())
        .collect();
    assert_eq!(ids, ["settings", "sign"], "no `.human_only()` page");
    assert_eq!(
        names(&page(&schema, "settings")["sections"][0]["fields"]),
        ["shop_name", "support_email"]
    );
    let listed = common::mcp_call(&app, &bot, "pages_list", json!({})).await;
    assert!(!listed.to_string().contains(SENTINEL), "{listed}");
    assert_eq!(listed["pages"][0]["sections"][0]["section"], "settings", "{listed}");
    let got = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "settings" })).await;
    assert!(!got.to_string().contains(SENTINEL), "{got}");
    let section = &got["sections"][0];
    assert_eq!(section["data"]["shop_name"], "Shop", "{got}");
    assert!(section["data"].get("id").is_none(), "{got}");
    assert_eq!(section["editable"], false, "{got}");
    assert_eq!(section["version"].as_str().map(str::len), Some(22), "{got}");
}

#[laravel::test(app = app)]
async fn pages_update_is_the_section_route(app: Application) {
    seed(&app).await;
    let writer = common::token(&app, "agent:writer", ActorKind::Agent, &["ops"]).await;
    // Ops may only read: the page is listed, the section read-only.
    let tools = common::mcp_tools(&app, &writer).await;
    assert!(
        !tools.iter().any(|tool| tool["name"] == "pages_update"),
        "no section the agent may update"
    );
    let admin = human(&app, "user:admin", &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    // The version covers what its reader sees, so it is the agent's own read.
    let version = get(&app, &admin_agent, "/pages/settings/sections/settings")
        .await
        .json()["version"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // An admin's own agent may update it.
    let missing = common::mcp_call(
        &app,
        &admin_agent,
        "pages_update",
        json!({ "id": "settings", "section": "settings", "data": { "shop_name": "M" } }),
    )
    .await;
    assert_eq!(missing["error"]["code"], "validation_failed", "{missing}");
    let saved = common::mcp_call(
        &app,
        &admin_agent,
        "pages_update",
        json!({ "id": "settings", "section": "settings", "data": { "shop_name": "M" }, "expected_version": version }),
    )
    .await;
    assert!(!saved.to_string().contains(SENTINEL), "{saved}");
    assert_eq!(saved["data"]["shop_name"], "M", "{saved}");
    assert_eq!(saved["editable"], true, "{saved}");
    // Neither a section it sees and nobody writes, nor one kept to people.
    let seen = common::mcp_call(&app, &admin_agent, "pages_get", json!({ "id": "sign" })).await;
    assert_eq!(seen["sections"][0]["data"]["shop_name"], "M", "{seen}");
    for (page, section, field) in [("sign", "shop", "shop_name"), ("catalog", "mug", "name")] {
        let refused = common::mcp_call(
            &app,
            &admin_agent,
            "pages_update",
            json!({ "id": page, "section": section, "data": { field: "N" }, "expected_version": "x" }),
        )
        .await;
        assert_eq!(refused["error"]["code"], "not_found", "{page}: {refused}");
    }
}

#[laravel::test(app = app)]
async fn a_hidden_page_or_section_is_a_static_404_without_audit(app: Application) {
    seed(&app).await;
    let nobody = human(&app, "user:nobody", &["nobody"]).await;
    let refused = patch(
        &app,
        &nobody,
        "/pages/settings/sections/settings",
        json!({ "shop_name": "X" }),
        Some("AAAAAAAAAAAAAAAAAAAAAA"),
    )
    .await;
    refused.assert_not_found();
    assert!(!refused.text().contains("shop_name"), "{}", refused.text());
    get(&app, &nobody, "/pages/settings/sections/settings")
        .await
        .assert_not_found();
    let admin = human(&app, "user:admin", &["admin"]).await;
    // A `.read_only()` section has no write path.
    patch(
        &app,
        &admin,
        "/pages/catalog/sections/mug",
        json!({ "name": "N" }),
        Some("AAAAAAAAAAAAAAAAAAAAAA"),
    )
    .await
    .assert_not_found();
    get(&app, &admin, "/pages/settings/sections/nowhere")
        .await
        .assert_not_found();
    get(&app, &admin, "/pages/nowhere/sections/settings")
        .await
        .assert_not_found();
    assert_eq!(audits(&app, "denied").await, 0);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await,
        0,
        "no audit row at all"
    );
}

/// The static gate (page, block, read-only, key field) runs before the body is
/// parsed and before the version check, on both HTTP and MCP.
#[laravel::test(app = app)]
async fn the_static_gate_comes_before_the_body_and_the_version(app: Application) {
    seed(&app).await;
    let nobody = human(&app, "user:nobody", &["nobody"]).await;
    let admin = human(&app, "user:admin", &["admin"]).await;
    for (who, path) in [
        (&nobody, "/pages/settings/sections/settings"),
        (&admin, "/pages/catalog/sections/mug"),
    ] {
        let array = patch(&app, who, path, json!([1, 2]), Some("AAAAAAAAAAAAAAAAAAAAAA")).await;
        assert_eq!(array.status(), 404, "{path}, an array: {}", array.text());
        let garbled = app
            .patch(format!("{API}{path}"))
            .token(who)
            .header("if-match", "garbled")
            .json(json!({ "name": "N" }))
            .await;
        assert_eq!(garbled.status(), 404, "{path}, a bad version: {}", garbled.text());
    }
    let nobody = common::agent_of(&app, &nobody).await;
    let admin = common::agent_of(&app, &admin).await;
    for (who, id, section) in [
        (&nobody, "settings", "settings"),
        (&admin, "sign", "shop"),
        (&admin, "catalog", "mug"),
    ] {
        let array = common::mcp_call(
            &app,
            who,
            "pages_update",
            json!({ "id": id, "section": section, "data": [1, 2], "expected_version": "x" }),
        )
        .await;
        assert_eq!(array["error"]["code"], "not_found", "{id}, an array: {array}");
        let version = common::mcp_call(
            &app,
            who,
            "pages_update",
            json!({ "id": id, "section": section, "data": { "name": "N" }, "expected_version": 5 }),
        )
        .await;
        assert_eq!(version["error"]["code"], "not_found", "{id}, a bad version: {version}");
    }
}

/// The page tools refuse an argument they don't take.
#[laravel::test(app = app)]
async fn the_page_tools_refuse_unknown_arguments(app: Application) {
    seed(&app).await;
    let admin = human(&app, "user:admin", &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    for (tool, args) in [
        ("pages_list", json!({ "bogus": 1 })),
        ("pages_get", json!({ "id": "settings", "bogus": 1 })),
        (
            "pages_update",
            json!({ "id": "settings", "section": "settings", "data": {}, "expected_version": "x", "bogus": 1 }),
        ),
    ] {
        let result = common::mcp_call(&app, &admin_agent, tool, args).await;
        assert_eq!(result["error"]["code"], "validation_failed", "{tool}: {result}");
        assert!(result["error"]["fields"].get("bogus").is_some(), "{tool}: {result}");
    }
}

/// An out-of-scope first section followed by a widget: the page is listed, the section is `404`,
/// the widget resolves.
#[laravel::test(app = app)]
async fn an_unavailable_section_never_hides_the_page(app: Application) {
    seed(&app).await;
    let ops = human(&app, "user:ops", &["ops"]).await;
    let schema = get(&app, &ops, "/schema").await.json();
    let mixed = page(&schema, "mixed");
    assert_eq!(mixed["sections"][0]["kind"], "record", "{mixed}");
    assert_eq!(mixed["sections"][1]["kind"], "board", "{mixed}");
    get(&app, &ops, "/pages/mixed/sections/old").await.assert_not_found();
    let items = get(&app, &ops, "/pages/mixed/items").await;
    items.assert_ok();
    assert_eq!(items.json()["data"][0]["id"], "shelf");
    // A missing settings row is unavailable too, and the page stays.
    fx::execute(&app, format!("DELETE FROM m17_settings WHERE id = {KEY}")).await;
    let admin = human(&app, "user:admin", &["admin"]).await;
    get(&app, &admin, "/pages/settings/sections/settings")
        .await
        .assert_not_found();
    assert!(!page(&get(&app, &admin, "/schema").await.json(), "settings").is_null());
}

/// A viewer with `Get` but not `List` on products gets the section's inline schema.
#[laravel::test(app = app)]
async fn a_get_only_viewer_gets_the_inline_schema(app: Application) {
    seed(&app).await;
    let editor = human(&app, "user:editor", &["editor"]).await;
    let schema = get(&app, &editor, "/schema").await.json();
    let listed: Vec<&str> = schema["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|res| res["slug"].as_str())
        .collect();
    assert!(!listed.contains(&"products"), "{listed:?}");
    let section = &page(&schema, "desk")["sections"][0];
    assert_eq!(section["resource"], "products", "{section}");
    assert!(names(&section["fields"]).contains(&"name".to_owned()), "{section}");
    assert!(!names(&section["fields"]).contains(&"id".to_owned()), "{section}");
    assert_eq!(section["abilities"]["update"], true, "{section}");
    let read = get(&app, &editor, "/pages/desk/sections/mug").await;
    read.assert_ok();
    let version = read.json()["version"].as_str().unwrap_or_default().to_owned();
    let saved = patch(
        &app,
        &editor,
        "/pages/desk/sections/mug",
        json!({ "name": "Big mug" }),
        Some(&version),
    )
    .await;
    saved.assert_ok();
    assert_eq!(saved.json()["data"]["name"], "Big mug");
}

/// The concurrency cases during a write-point pause (after the row lock, before any policy).
#[laravel::test(app = app)]
async fn write_point_pauses_hold_the_section_checks(app: Application) {
    seed(&app).await;
    let moded = human(&app, "user:mode", &["admin"]).await;
    let version = || async {
        get(&app, &moded, "/pages/settings/sections/settings").await.json()["version"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let set_mode = |mode: u8| -> backroom::testing::WriteWork {
        std::sync::Arc::new(move || {
            Box::pin(async move {
                MODE.set(mode);
                Ok(())
            })
        })
    };
    let path = "/pages/settings/sections/settings";

    // `Update` revoked during the pause: `403`, with its denied row.
    MODE.set(0);
    let v = version().await;
    let revoked = backroom::testing::at_write_point(
        WritePoint::AfterLock,
        set_mode(1),
        patch(&app, &moded, path, json!({ "shop_name": "R" }), Some(&v)),
    )
    .await;
    revoked.assert_forbidden();
    assert_eq!(audits(&app, "denied").await, 1);

    // The row leaves `Update ∩ Get` during the pause: the masking `404`, nothing written.
    MODE.set(0);
    let v = version().await;
    let narrowed = backroom::testing::at_write_point(
        WritePoint::AfterLock,
        set_mode(2),
        patch(&app, &moded, path, json!({ "shop_name": "S" }), Some(&v)),
    )
    .await;
    narrowed.assert_not_found();

    // The guard: the page is withdrawn during the pause: `404`, no retry.
    MODE.set(0);
    let v = version().await;
    let withdraw: backroom::testing::WriteWork = std::sync::Arc::new(|| {
        Box::pin(async {
            backroom::testing::withdraw_page("settings");
            Ok(())
        })
    });
    let (gone, steps) = backroom::testing::write_steps(backroom::testing::at_write_point(
        WritePoint::AfterLock,
        withdraw,
        patch(&app, &moded, path, json!({ "shop_name": "G" }), Some(&v)),
    ))
    .await;
    gone.assert_not_found();
    let attempts = steps
        .iter()
        .filter(|step| matches!(step, backroom::testing::WriteStep::Attempt))
        .count();
    assert_eq!(attempts, 1, "no retry: {steps:?}");
    assert!(steps.contains(&backroom::testing::WriteStep::Guard), "{steps:?}");
    backroom::testing::restore_pages();
    MODE.set(0);
    let row = common::count_sql(
        &app,
        format!("SELECT COUNT(*) FROM m17_settings WHERE shop_name = 'Shop' AND id = {KEY}"),
    )
    .await;
    assert_eq!(row, 1, "nothing was written");
}

/// A section's private file is served by the section route, with no record id; refusals are `404`.
#[laravel::test(app = app)]
async fn a_sections_files_are_served_by_its_own_route(app: Application) {
    let _disk = fx::fake_local(&app).await;
    seed(&app).await;
    let admin = human(&app, "user:admin", &["admin"]).await;
    fx::attach(&app, &admin, 1, "image", "mug.png", &fx::png(64)).await;
    let read = get(&app, &admin, "/pages/catalog/sections/mug").await;
    read.assert_ok();
    assert_eq!(read.json()["data"]["image"]["name"], "mug.png", "{}", read.text());
    assert_eq!(read.json()["editable"], false, "a read-only section");
    let file = get(&app, &admin, "/pages/catalog/sections/mug/files/image").await;
    file.assert_ok();
    file.assert_header("content-length", "64");
    file.assert_header("content-type", "image/png");
    for refused in [
        "/pages/catalog/sections/mug/files/manual",
        "/pages/catalog/sections/mug/files/nothing",
        "/pages/catalog/sections/other/files/image",
    ] {
        get(&app, &admin, refused).await.assert_not_found();
    }
    let nobody = human(&app, "user:nobody", &["nobody"]).await;
    get(&app, &nobody, "/pages/catalog/sections/mug/files/image")
        .await
        .assert_not_found();
}
