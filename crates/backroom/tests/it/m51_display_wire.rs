//! Display elements on the wire: `x-admin.display_element` reaches the manifest exactly as
//! declared, and nothing else moves. Two resources over the same table, one with display
//! elements and one without, answer the same lists, records, CSV and MCP; a computed value with a
//! display element keeps its source columns' read gates, for people and agents.

use crate::common::{self, token};

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// Where an issue is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum M51Status {
    Open,
    Waiting,
    Closed,
}

/// The fields both resources share; `shown` adds the display elements.
macro_rules! issue_fields {
    ($f:ident, $model:ident, $shown:expr) => {{
        $f.list(($model::number, $model::status, "summary", $model::quantity));
        $f.field($model::id);
        $f.field($model::number).sortable(true).searchable(true);
        let status = $f.field($model::status).filterable(true).sortable(true);
        if $shown {
            status.display_element("ext-status");
        }
        $f.field($model::priority);
        // A staff-only source that agents may read.
        $f.field($model::customer_email)
            .read_roles(["admin", "ops"])
            .optional_on_index();
        $f.field($model::quantity).sortable(true);
        let summary = $f
            .computed(
                "summary",
                ($model::status, $model::customer_email, $model::quantity),
                |(status, email, quantity): (M51Status, String, i64)| {
                    json!({
                        "status": status,
                        "domain": email.rsplit_once('@').map(|(_, domain)| domain.to_owned()),
                        "quantity": quantity,
                    })
                },
            )
            .label("Summary");
        if $shown {
            summary.display_element(DisplayElement::new("ext-summary").min_width(11.3));
        }
    }};
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M51Plain {
    pub id: i64,
    pub number: String,
    pub status: M51Status,
    pub priority: Option<M51Status>,
    pub customer_email: String,
    pub quantity: i64,
    pub gift: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M51Plain {
    fn options(o: &mut Options<Self>) {
        o.slug("m51-plain");
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M51Plain, false);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "viewer", "bot"], Ops::READ)
    }
}

#[model(table = "issues")]
#[derive(Admin)]
pub struct M51Shown {
    pub id: i64,
    pub number: String,
    pub status: M51Status,
    pub priority: Option<M51Status>,
    pub customer_email: String,
    pub quantity: i64,
    pub gift: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M51Shown {
    fn options(o: &mut Options<Self>) {
        o.slug("m51-shown");
    }

    fn fields(f: &mut Fields<Self>) {
        issue_fields!(f, M51Shown, true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "viewer", "bot"], Ops::READ)
    }
}

fn extension() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("ext-status")
        .element("ext-summary")
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m51-wire")
            .admin_roles(["admin"])
            .discover(module_path!())
            .extension(extension()),
    )
    .create()
}

async fn seed(app: &Application, admin: &str) -> Vec<i64> {
    let mut ids = Vec::new();
    for (number, status, email, quantity) in [
        ("A-3", "open", "a@north.example", 3),
        ("A-1", "closed", "b@south.example", 12),
        ("A-2", "waiting", "c@north.example", 7),
    ] {
        let response = app
            .post(format!("{API}/resources/m51-plain"))
            .token(admin)
            .json(json!({
                "number": number,
                "status": status,
                "customer_email": email,
                "quantity": quantity,
                "gift": false,
            }))
            .await;
        response.assert_status(201);
        ids.push(response.json()["data"]["id"].as_i64().expect("id"));
    }
    ids
}

fn field<'a>(schema: &'a Value, slug: &str, name: &str) -> Option<&'a Value> {
    schema["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|resource| resource["slug"] == slug)
        .unwrap_or_else(|| panic!("{slug} in the schema"))["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|field| field["x-admin"]["name"] == name)
}

/// `value` with every `display_element` key removed and the `shown` resource's names read as the
/// `plain` one's, so the two resources compare.
fn as_plain(value: &Value) -> Value {
    let rename = |text: &str| text.replace("shown", "plain").replace("Shown", "Plain");
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| key.as_str() != "display_element")
                .map(|(key, value)| (rename(key), as_plain(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(as_plain).collect()),
        Value::String(text) => Value::String(rename(text)),
        other => other.clone(),
    }
}

#[laravel::test(app = app)]
async fn the_manifest_carries_the_display_element_as_declared(app: Application) {
    let admin = token(&app, "user:m51-admin", ActorKind::Human, &["admin"]).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let status = field(&schema, "m51-shown", "status").expect("status");
    assert_eq!(
        status["x-admin"]["display_element"],
        json!({ "tag": "ext-status" }),
        "{status}"
    );
    let summary = field(&schema, "m51-shown", "summary").expect("summary");
    // An exact decimal: an `f32` would widen 11.3 on the wire.
    assert_eq!(
        summary["x-admin"]["display_element"],
        json!({ "tag": "ext-summary", "min_width": 11.3 }),
        "{summary}"
    );
    assert_eq!(
        serde_json::to_string(&summary["x-admin"]["display_element"]).expect("json"),
        r#"{"tag":"ext-summary","min_width":11.3}"#
    );
    for name in ["status", "summary", "number"] {
        let plain = field(&schema, "m51-plain", name).expect(name);
        assert!(plain["x-admin"].get("display_element").is_none(), "{plain}");
    }
    // Nothing else in the field's schema moves.
    let plain = field(&schema, "m51-plain", "summary").expect("summary");
    assert_eq!(as_plain(summary), *plain);
}

#[laravel::test(app = app)]
async fn lists_records_csv_and_mcp_are_unchanged(app: Application) {
    let admin = token(&app, "user:m51-admin", ActorKind::Human, &["admin"]).await;
    let ids = seed(&app, &admin).await;
    let get = async |path: String| app.get(path).token(&admin).await;
    for query in [
        "",
        "?sort=status",
        "?sort=-number",
        "?filter[status]=open",
        "?search=A-2",
        "?fields=summary",
        "?sort=quantity&per_page=2&page=2",
    ] {
        let plain = get(format!("{API}/resources/m51-plain{query}")).await;
        let shown = get(format!("{API}/resources/m51-shown{query}")).await;
        plain.assert_ok();
        shown.assert_ok();
        assert_eq!(as_plain(&shown.json()), plain.json(), "list {query:?}");
    }
    for id in &ids {
        let plain = get(format!("{API}/resources/m51-plain/records/{id}")).await.json();
        let shown = get(format!("{API}/resources/m51-shown/records/{id}")).await.json();
        assert!(plain["data"]["summary"].is_object(), "{plain}");
        assert_eq!(as_plain(&shown), plain, "record {id}");
    }
    let plain = get(format!("{API}/resources/m51-plain/export?format=csv")).await;
    let shown = get(format!("{API}/resources/m51-shown/export?format=csv")).await;
    plain.assert_ok();
    assert_eq!(shown.text(), plain.text(), "CSV bytes");

    // A staff agent, who reads the computed value.
    let bot = token(&app, "agent:m51-staff-bot", ActorKind::Agent, &["ops"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} in {tools:?}"))
    };
    for suffix in ["list", "get"] {
        assert_eq!(
            as_plain(&tool(&format!("m51-shown_{suffix}"))),
            tool(&format!("m51-plain_{suffix}")),
            "{suffix}"
        );
    }
    let plain = common::mcp_call(&app, &bot, "m51-plain_list", json!({ "sort": "number" })).await;
    let shown = common::mcp_call(&app, &bot, "m51-shown_list", json!({ "sort": "number" })).await;
    assert_eq!(as_plain(&shown), plain, "MCP list");
    let plain = common::mcp_call(&app, &bot, "m51-plain_get", json!({ "id": ids[0] })).await;
    let shown = common::mcp_call(&app, &bot, "m51-shown_get", json!({ "id": ids[0] })).await;
    assert!(plain["data"]["summary"].is_object(), "{plain}");
    assert_eq!(as_plain(&shown), plain, "MCP get");
    let text = serde_json::to_string(&tools).expect("tools");
    assert!(
        !text.contains("display_element") && !text.contains("ext-summary"),
        "{text}"
    );
}

#[laravel::test(app = app)]
async fn a_computed_display_keeps_its_sources_gates(app: Application) {
    let admin = token(&app, "user:m51-admin", ActorKind::Human, &["admin"]).await;
    let ids = seed(&app, &admin).await;
    let id = ids[0];
    let ops = token(&app, "user:m51-ops", ActorKind::Human, &["ops"]).await;
    let staff_bot = token(&app, "agent:m51-staff-bot", ActorKind::Agent, &["ops"]).await;
    let viewer = token(&app, "user:m51-viewer", ActorKind::Human, &["viewer"]).await;
    let bot = token(&app, "agent:m51-bot", ActorKind::Agent, &["bot"]).await;

    // Hiding the sources from `fields=` keeps the value: it is computed from the row.
    let trimmed = app
        .get(format!("{API}/resources/m51-shown/records/{id}?fields=summary"))
        .token(&ops)
        .await
        .json();
    assert_eq!(trimmed["data"]["summary"]["quantity"], 3, "{trimmed}");
    assert!(trimmed["data"].get("customer_email").is_none(), "{trimmed}");

    // A staff reader, person and agent: present on every surface.
    for (who, raw) in [("ops", &ops), ("staff agent", &staff_bot)] {
        let schema = app.get(format!("{API}/schema")).token(raw).await.json();
        assert!(field(&schema, "m51-shown", "summary").is_some(), "{who}: manifest");
        let list = app.get(format!("{API}/resources/m51-shown")).token(raw).await.json();
        assert!(list["data"][0]["summary"].is_object(), "{who}: list {list}");
        let record = app
            .get(format!("{API}/resources/m51-shown/records/{id}"))
            .token(raw)
            .await
            .json();
        assert!(record["data"]["summary"].is_object(), "{who}: record {record}");
        let csv = app
            .get(format!("{API}/resources/m51-shown/export?format=csv"))
            .token(raw)
            .await
            .text();
        let header: Vec<&str> = csv.lines().next().unwrap_or_default().split(',').collect();
        assert!(header.contains(&"summary"), "{who}: {csv}");
        app.get(format!("{API}/resources/m51-shown?fields=summary"))
            .token(raw)
            .await
            .assert_ok();
    }
    let listed = common::mcp_call(&app, &staff_bot, "m51-shown_list", json!({})).await;
    assert!(listed["data"][0]["summary"].is_object(), "MCP list: {listed}");
    let got = common::mcp_call(&app, &staff_bot, "m51-shown_get", json!({ "id": id })).await;
    assert!(got["data"]["summary"].is_object(), "MCP get: {got}");

    // Without the source's role, person and agent: absent from each, and asking is refused.
    for (who, raw) in [("viewer", &viewer), ("agent", &bot)] {
        let schema = app.get(format!("{API}/schema")).token(raw).await.json();
        assert!(field(&schema, "m51-shown", "summary").is_none(), "{who}: manifest");
        assert!(
            field(&schema, "m51-shown", "status").is_some(),
            "{who}: still reads the resource"
        );
        let list = app.get(format!("{API}/resources/m51-shown")).token(raw).await.json();
        assert!(list["data"][0].get("summary").is_none(), "{who}: list {list}");
        assert!(list["data"][0].get("number").is_some(), "{who}: list {list}");
        let record = app
            .get(format!("{API}/resources/m51-shown/records/{id}"))
            .token(raw)
            .await
            .json();
        assert!(record["data"].get("summary").is_none(), "{who}: record {record}");
        let csv = app
            .get(format!("{API}/resources/m51-shown/export?format=csv"))
            .token(raw)
            .await
            .text();
        let header: Vec<&str> = csv.lines().next().unwrap_or_default().split(',').collect();
        assert!(header.contains(&"number"), "{who}: {csv}");
        assert!(
            !header.contains(&"summary") && !csv.contains("north.example"),
            "{who}: {csv}"
        );
        app.get(format!("{API}/resources/m51-shown?fields=summary"))
            .token(raw)
            .await
            .assert_forbidden();
    }
    let listed = common::mcp_call(&app, &bot, "m51-shown_list", json!({})).await;
    assert!(listed["data"][0].get("summary").is_none(), "MCP list: {listed}");
    let got = common::mcp_call(&app, &bot, "m51-shown_get", json!({ "id": id })).await;
    assert!(got["data"].get("summary").is_none(), "MCP get: {got}");
}
