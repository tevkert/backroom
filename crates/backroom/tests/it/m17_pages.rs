//! Pages: the manifest lists only the pages and blocks each
//! actor may see (`.roles` narrows, `.human_only()` hides from agents, hidden blocks are omitted, a page with
//! nothing visible is omitted); `/pages/{page}/items[/{item}]` serve a page's own board items, and
//! hidden ones are `404`; the dashboard never serves a page item; MCP `pages_list` / `pages_get`.

use crate::common;

use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::id);
        f.field(Product::name);
        f.field(Product::status);
    }

    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Products")]
    }

    fn actions() -> Actions<Self> {
        actions![check_import]
    }

    fn policy() -> Policy<Self> {
        // Runners run the import check without listing products.
        Policy::admins()
            .allow(["ops"], Ops::READ)
            .allow(["runner"], Ops::ACTIONS)
    }
}

/// Checks the nightly import.
#[backroom::action(read_only, roles("admin", "runner"), standalone(Product))]
async fn check_import() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Checked."))
}

/// Counts the products, for ops and admins.
#[backroom::widget(roles("admin", "ops"), reads(Product::status))]
async fn ops_count(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(q.data::<Product>(ctx).count(None).await?))
}

/// For admins only.
#[backroom::widget(roles("admin"))]
async fn admin_only(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(7))
}

/// On the dashboard (and the same function on no page).
#[backroom::widget(roles("admin", "ops"))]
async fn on_dashboard(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

fn operations() -> Page {
    Page::new("operations", "Operations")
        .group("Shop")
        .icon("activity")
        .description("Day-to-day shop operations.")
        .columns(3)
        .action::<Product>("check_import")
        .widget(ops_count)
        .metric::<Product>("products")
        .span(2)
        .widget(admin_only)
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .widget(on_dashboard)
        .page(operations())
        .page(
            Page::new("vault", "Vault")
                .roles(["admin"])
                .human_only()
                .widget(ops_count),
        )
        .page(
            Page::new("admin-board", "Admin board")
                .navigation(false)
                .widget(admin_only),
        )
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn seed(app: &Application) {
    app.scope(async || {
        create!(Product {
            name: "Mug",
            status: "active"
        })
        .await
    })
    .await
    .expect("product created");
}

async fn schema(app: &Application, raw: &str) -> Value {
    let response = app.get(format!("{API}/schema")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn page_ids(schema: &Value) -> Vec<String> {
    schema["pages"]
        .as_array()
        .map(|pages| {
            pages
                .iter()
                .filter_map(|page| page["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn page<'a>(schema: &'a Value, id: &str) -> &'a Value {
    schema["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == id))
        .unwrap_or(&Value::Null)
}

fn item_ids(page: &Value) -> Vec<String> {
    page["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|section| section["items"].as_array().cloned().unwrap_or_default())
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect()
}

#[laravel::test(app = app)]
async fn the_manifest_lists_what_each_actor_may_see(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let ops = common::token(&app, "user:ops", ActorKind::Human, &["ops"]).await;
    let bot = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let admin_bot = common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;

    let full = schema(&app, &admin).await;
    assert_eq!(
        page_ids(&full),
        ["operations", "vault", "admin-board"],
        "{}",
        full["pages"]
    );
    let operations = page(&full, "operations");
    assert_eq!(
        (
            &operations["title"],
            &operations["group"],
            &operations["icon"],
            &operations["nav"],
            &operations["columns"]
        ),
        (
            &json!("Operations"),
            &json!("Shop"),
            &json!("activity"),
            &json!(true),
            &json!(3)
        ),
        "{operations}"
    );
    assert_eq!(operations["actions"].as_array().map(Vec::len), Some(1), "{operations}");
    assert_eq!(
        (
            &operations["actions"][0]["resource"],
            &operations["actions"][0]["action"]
        ),
        (&json!("products"), &json!("check_import"))
    );
    assert_eq!(operations["sections"][0]["kind"], "board");
    assert_eq!(operations["sections"][0]["columns"], 3);
    assert_eq!(
        item_ids(operations),
        ["ops-count", "metric:products:products", "admin-only"]
    );
    assert_eq!(operations["sections"][0]["items"][1]["span"], 2);
    assert_eq!(page(&full, "admin-board")["nav"], false);

    // Ops: no Vault (`.roles`), no Admin board (nothing visible), no admin-only item or action.
    let narrowed = schema(&app, &ops).await;
    assert_eq!(page_ids(&narrowed), ["operations"]);
    let operations = page(&narrowed, "operations");
    assert_eq!(item_ids(operations), ["ops-count", "metric:products:products"]);
    assert_eq!(operations["actions"], json!([]));

    // Agents: no `.human_only()` page.
    assert_eq!(page_ids(&schema(&app, &bot).await), ["operations"]);
    assert_eq!(page_ids(&schema(&app, &admin_bot).await), ["operations"]);
}

#[laravel::test(app = app)]
async fn page_items_resolve_and_hidden_ones_are_404(app: Application) {
    seed(&app).await;
    let ops = common::token(&app, "user:ops", ActorKind::Human, &["ops"]).await;
    let all = app.get(format!("{API}/pages/operations/items")).token(&ops).await;
    all.assert_ok();
    let ids: Vec<Value> = all.json()["data"]
        .as_array()
        .map(|items| items.iter().map(|item| item["id"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(ids, [json!("ops-count"), json!("metric:products:products")]);
    assert_eq!(all.json()["data"][0]["data"]["value"], 1);

    let one = app
        .get(format!("{API}/pages/operations/items/ops-count"))
        .token(&ops)
        .await;
    one.assert_ok();
    assert_eq!(one.json()["data"]["id"], "ops-count");
    for hidden in [
        "/pages/operations/items/admin-only",
        "/pages/vault/items",
        "/pages/vault/items/ops-count",
        "/pages/admin-board/items",
        "/pages/nowhere/items",
    ] {
        app.get(format!("{API}{hidden}")).token(&ops).await.assert_not_found();
    }
}

#[laravel::test(app = app)]
async fn the_dashboard_never_serves_a_page_item(app: Application) {
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let full = schema(&app, &admin).await;
    let dashboard: Vec<&str> = full["dashboard"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["id"].as_str())
        .filter(|id| !id.starts_with("governance:"))
        .collect();
    assert_eq!(dashboard, ["pending-approvals", "on-dashboard"]);
    let widgets = app.get(format!("{API}/widgets")).token(&admin).await;
    widgets.assert_ok();
    assert!(!widgets.text().contains("ops-count"), "{}", widgets.text());
    app.get(format!("{API}/widgets/ops-count"))
        .token(&admin)
        .await
        .assert_not_found();
    app.get(format!("{API}/pages/operations/items/on-dashboard"))
        .token(&admin)
        .await
        .assert_not_found();
}

#[laravel::test(app = app)]
async fn mcp_lists_and_reads_pages(app: Application) {
    seed(&app).await;
    let bot = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(
        names.contains(&"pages_list") && names.contains(&"pages_get"),
        "{names:?}"
    );
    assert!(!names.contains(&"pages_update"), "no editable section: {names:?}");

    let listed = common::mcp_call(&app, &bot, "pages_list", json!({})).await;
    let pages = listed["pages"].as_array().cloned().unwrap_or_default();
    assert_eq!(pages.len(), 1, "{listed}");
    assert_eq!(pages[0]["id"], "operations");
    assert_eq!(pages[0]["description"], "Day-to-day shop operations.");
    assert_eq!(pages[0]["actions"], json!([]), "{listed}");
    let items = pages[0]["items"].as_array().cloned().unwrap_or_default();
    assert_eq!(items.len(), 2, "{listed}");
    assert!(
        items[0]
            .as_str()
            .is_some_and(|line| line.starts_with("ops-count: Ops count")),
        "{listed}"
    );

    let got = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "operations" })).await;
    assert_eq!(got["id"], "operations", "{got}");
    assert_eq!(got["items"][0]["id"], "ops-count", "{got}");
    assert_eq!(got["items"][0]["data"]["value"], 1, "{got}");
    assert!(got["items"][0].get("actors").is_none(), "{got}");
    let some = common::mcp_call(
        &app,
        &bot,
        "pages_get",
        json!({ "id": "operations", "items": ["metric:products:products"] }),
    )
    .await;
    assert_eq!(some["items"].as_array().map(Vec::len), Some(1), "{some}");
    let hidden = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "vault" })).await;
    assert_eq!(hidden["error"]["code"], "not_found", "{hidden}");

    let admin_bot = common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let listed = common::mcp_call(&app, &admin_bot, "pages_list", json!({})).await;
    assert_eq!(
        listed["pages"][0]["actions"],
        json!(["products_action_check_import"]),
        "{listed}"
    );
}

/// Refreshes the price list.
#[backroom::action(read_only, roles("ops"), standalone)]
async fn refresh_prices() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Refreshed."))
}

/// Rebuilds everything.
#[backroom::action(read_only, roles("admin"), standalone)]
async fn rebuild() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rebuilt."))
}

/// `pages_get` lists the page's visible tabs as `pages_list` does, a tab of only actions among
/// them, and leaves out a tab the caller sees nothing of.
#[laravel::test]
async fn mcp_reads_a_pages_tabs() {
    let panel = common::panel()
        .discover(module_path!())
        .page(
            Page::new("desk", "Desk")
                .standalone_action(refresh_prices)
                .standalone_action(rebuild)
                .tab("counts", "Counts", |tab| {
                    tab.widget(ops_count).metric::<Product>("products")
                })
                .tab("prices", "Prices", |tab| tab.actions_inline(["refresh_prices"]))
                .tab("system", "System", |tab| tab.actions_inline(["rebuild"])),
        )
        .page(operations());
    let app = common::configure_with(panel).create();
    seed(&app).await;
    let bot = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;

    let got = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "desk" })).await;
    let tool = got["actions"][0]["tool"]
        .as_str()
        .expect("the action's tool")
        .to_owned();
    assert!(tool.ends_with("refresh_prices"), "{got}");
    assert_eq!(
        got["tabs"],
        json!([
            { "id": "counts", "label": "Counts", "items": ["ops-count", "metric:products:products"], "sections": [] },
            { "id": "prices", "label": "Prices", "items": [], "sections": [], "actions": [tool] },
        ]),
        "{got}"
    );
    // Asking for only one of two visible items still keeps the full visible tab list intact.
    let some = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "desk", "items": ["ops-count"] })).await;
    assert_eq!(some["items"].as_array().map(Vec::len), Some(1), "{some}");
    assert_eq!(some["tabs"], got["tabs"], "{some}");

    let listed = common::mcp_call(&app, &bot, "pages_list", json!({})).await;
    let desk = listed["pages"]
        .as_array()
        .and_then(|pages| pages.iter().find(|page| page["id"] == "desk"))
        .expect("the desk page");
    assert_eq!(desk["tabs"], got["tabs"], "{listed}");

    // A page without tabs says nothing of them.
    let plain = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "operations" })).await;
    assert!(plain.get("tabs").is_none(), "{plain}");
}

/// The page carries the authorized schemas of its header actions, so a viewer who
/// may run the action but not list the resource still gets the button.
#[laravel::test(app = app)]
async fn header_actions_carry_their_schemas(app: Application) {
    seed(&app).await;
    let runner = common::token(&app, "user:runner", ActorKind::Human, &["runner"]).await;
    let schema = schema(&app, &runner).await;
    assert!(
        !schema["resources"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|res| res["slug"] == "products"),
        "no List: products are not in the manifest"
    );
    let action = &page(&schema, "operations")["actions"][0];
    assert_eq!(action["resource"], "products", "{action}");
    assert_eq!(action["action"], "check_import", "{action}");
    assert_eq!(action["schema"]["name"], "check_import", "{action}");
    assert_eq!(action["schema"]["label"], "Check import", "{action}");
    assert!(action["schema"]["input_schema"].is_object(), "{action}");
    assert_eq!(action["resource_label"], "Product", "{action}");
    assert_eq!(action["resource_plural_label"], "Products", "{action}");
}
