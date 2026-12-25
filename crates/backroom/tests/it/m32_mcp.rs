//! No extension key reaches MCP. Record sections first: `pages_list` / `pages_get`
//! carry a record section's `update_schema` through `sanitize_for_mcp`, so neither `x-admin.element`
//! nor any other SPA hint reaches an agent (every hint used to leak to a caller who
//! may update the section).

use crate::common;

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The settings row's key.
const KEY: i64 = 32_001;

#[model(table = "m17_settings")]
#[derive(Admin)]
pub struct M32Setting {
    pub id: i64,
    pub shop_name: String,
    pub support_email: String,
    pub maintenance: bool,
    pub note: String,
}

#[backroom::resource]
impl ModelResource for M32Setting {
    fn options(o: &mut Options<Self>) {
        o.label("Shop settings").navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M32Setting::id);
        // An SPA-only hint on the section's field: MCP must never carry it.
        f.field(M32Setting::shop_name).placeholder("The shop's name");
        f.field(M32Setting::support_email);
        f.field(M32Setting::maintenance);
        f.field(M32Setting::note);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .page(Page::new("desk", "Desk").record::<M32Setting>(KEY).section_id("shop"))
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn seed(app: &Application) {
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
    .expect("the settings row");
}

/// The first JSON path under `value` whose object key starts with `x-admin`.
fn admin_key(value: &Value, path: &str) -> Option<String> {
    match value {
        Value::Object(object) => object.iter().find_map(|(key, value)| {
            let here = format!("{path}.{key}");
            if key.starts_with("x-admin") {
                Some(here)
            } else {
                admin_key(value, &here)
            }
        }),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, value)| admin_key(value, &format!("{path}[{index}]"))),
        _ => None,
    }
}

/// A human who may update the section reads its `update_schema` over MCP without any SPA hint;
/// the session API (`/schema`) still carries them.
#[laravel::test(app = app)]
async fn page_section_schemas_reach_mcp_without_spa_hints(app: Application) {
    seed(&app).await;
    let human = common::token(&app, "user:m32-admin", ActorKind::Human, &["admin"]).await;
    let human_agent = common::agent_of(&app, &human).await;

    let schema = app.get("/api/admin/v2/schema").token(&human).await.json();
    let desk = schema["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|page| page["id"] == "desk")
        .cloned();
    let desk = desk.unwrap_or_else(|| panic!("the desk page: {schema}"));
    assert!(admin_key(&desk, "desk").is_some(), "the SPA keeps its hints: {desk}");

    let listed = common::mcp_call(&app, &human_agent, "pages_list", json!({})).await;
    let section = &listed["pages"][0]["sections"][0];
    assert!(
        section["update_schema"]["properties"].get("shop_name").is_some(),
        "{listed}"
    );
    assert_eq!(admin_key(&listed, "pages_list"), None, "{listed}");

    let got = common::mcp_call(&app, &human_agent, "pages_get", json!({ "id": "desk" })).await;
    let section = &got["sections"][0];
    assert!(
        section["update_schema"]["properties"].get("shop_name").is_some(),
        "{got}"
    );
    assert_eq!(section["data"]["shop_name"], "Shop", "{got}");
    assert_eq!(admin_key(&got, "pages_get"), None, "{got}");

    // An agent that may not update gets `null`, as before.
    let bot = common::token(&app, "agent:m32-ops", ActorKind::Agent, &["admin"]).await;
    let got = common::mcp_call(&app, &bot, "pages_get", json!({ "id": "desk" })).await;
    assert_eq!(admin_key(&got, "pages_get"), None, "{got}");
}
