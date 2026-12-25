//! List columns and sparse fieldsets, computed fields, and enum labels.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// Where a ticket is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum IssueStatus {
    #[schemars(title = "Open")]
    Open,
    /// Waiting for the customer.
    #[schemars(title = "Awaiting reply")]
    Waiting,
    Closed,
}

#[model]
#[derive(Admin)]
pub struct Issue {
    pub id: i64,
    pub number: String,
    pub status: IssueStatus,
    pub priority: Option<IssueStatus>,
    pub customer_email: String,
    pub quantity: i64,
    pub gift: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Issue {
    fn fields(f: &mut Fields<Self>) {
        f.list((Issue::number, Issue::status, "customer_domain", Issue::quantity));
        f.field(Issue::id);
        f.field(Issue::number);
        f.field(Issue::status)
            .labels([(IssueStatus::Closed, "Done")])
            .create_rules(rules![one_of(["open", "waiting"])]);
        f.field(Issue::priority);
        f.field(Issue::customer_email)
            .read_roles(["admin", "ops"])
            .optional_on_index();
        f.field(Issue::gift).optional_on_index();
        f.field(Issue::quantity);
        f.computed("customer_domain", (Issue::customer_email,), |(email,): (String,)| {
            email
                .rsplit_once('@')
                .map(|(_, domain)| domain.to_owned())
                .unwrap_or_default()
        })
        .label("Customer domain")
        .sort_by((Issue::customer_email,))
        .search_in((Issue::customer_email,));
        f.computed("bulk", (Issue::quantity,), |(quantity,): (i64,)| quantity >= 10)
            .show_on_index();
        f.computed("boom", (Issue::quantity,), |(_quantity,): (i64,)| -> String {
            panic!("boom")
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "pricing", "bot"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![close_issues]
    }
}

fn small(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("quantity").and_then(Value::as_i64) == Some(0)).then(|| "Nothing to close.".to_owned())
}

/// Closes the issues once an approver agrees.
#[backroom::action(mutating, roles("admin"), approval(by("approver")), can_run(small, Issue::quantity))]
async fn close_issues(issues: Targets<Issue>) -> backroom::Result<ActionResponse> {
    let models = issues.models().await?;
    Ok(ActionResponse::message(format!("{} closed", models.len())))
}

/// Many conventional columns: six fill the inferred slots, the rest are optional.
#[model]
#[derive(Admin)]
pub struct Gizmo {
    pub id: i64,
    pub name: String,
    pub kind: IssueStatus,
    pub state: IssueStatus,
    pub on: bool,
    pub off: bool,
    pub x_at: Timestamp,
    pub y_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Gizmo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Gizmo::y_at).show_on_index();
        f.field(Gizmo::kind).hide_on_index();
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m12-columns")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn issue(app: &Application, admin: &str, number: &str, quantity: i64) -> Value {
    let response = app
        .post(format!("{API}/resources/issues"))
        .token(admin)
        .json(json!({
            "number": number,
            "status": "open",
            "customer_email": format!("{number}@shop.example"),
            "quantity": quantity,
            "gift": false,
        }))
        .await;
    response.assert_status(201);
    response.json()["data"].clone()
}

fn resource(schema: &Value, slug: &str) -> Value {
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .cloned()
        .unwrap_or(Value::Null)
}

fn field(resource: &Value, name: &str) -> Value {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = app)]
async fn inferred_slots_come_after_the_patches(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let gizmos = runtime.resource("gizmos").expect("gizmos");
    let state = |name: &str| {
        let field = gizmos.field(name).expect(name);
        (field.show_in_list, field.list_optional)
    };
    for shown in ["id", "name", "state", "on", "off", "x_at", "y_at"] {
        assert_eq!(state(shown), (true, false), "{shown}");
    }
    for optional in ["created_at", "updated_at"] {
        assert_eq!(state(optional), (false, true), "{optional}");
    }
    assert_eq!(state("kind"), (false, false));
    assert_eq!(gizmos.list_columns(), None);
    let issues = runtime.resource("issues").expect("issues");
    assert_eq!(
        issues.list_columns().map(<[String]>::to_vec),
        Some(vec![
            "number".to_owned(),
            "status".into(),
            "customer_domain".into(),
            "quantity".into()
        ])
    );
    let optional = |name: &str| issues.field(name).expect(name).list_optional;
    assert!(optional("customer_email") && optional("gift") && optional("boom"));
    assert!(
        !issues.field("bulk").expect("bulk").show_in_list,
        "`f.list` is exact: a field it doesn't name is hidden unless it's optional"
    );
    assert!(!issues.field("id").expect("id").show_in_list && !optional("id"));
}

#[laravel::test(app = app)]
async fn list_columns_and_computed_fields_follow_the_viewer(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    issue(&app, &admin, "I-1", 12).await;
    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    let ops = token(&app, "user:ops", ActorKind::Human, &["ops"]).await;
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let service = token(&app, "service:bot", ActorKind::Service, &["bot"]).await;

    let ops_rows = app.get(format!("{API}/resources/issues")).token(&ops).await.json();
    assert_eq!(ops_rows["data"][0]["customer_domain"], "shop.example", "{ops_rows}");
    assert_eq!(ops_rows["data"][0]["boom"], Value::Null, "a panicking closure is null");
    let pricing_rows = app.get(format!("{API}/resources/issues")).token(&pricing).await.json();
    assert!(
        pricing_rows["data"][0].get("customer_domain").is_none(),
        "{pricing_rows}"
    );
    for raw in [&bot, &service] {
        let rows = app.get(format!("{API}/resources/issues")).token(raw).await.json();
        assert!(rows["data"][0].get("customer_domain").is_none(), "{rows}");
        assert_eq!(rows["data"][0]["bulk"], true, "{rows}");
    }

    let schema = app.get(format!("{API}/schema")).token(&pricing).await.json();
    let issues = resource(&schema, "issues");
    assert_eq!(issues["list_columns"], json!(["number", "status", "quantity"]));
    assert!(field(&issues, "customer_domain").is_null());
    let schema = app.get(format!("{API}/schema")).token(&ops).await.json();
    let issues = resource(&schema, "issues");
    let domain = field(&issues, "customer_domain");
    assert_eq!(domain["x-admin"]["computed"], true);
    assert_eq!(domain["x-admin"]["read_only"], true);
    assert_eq!(domain["x-admin"]["sortable"], true);
    assert_eq!(
        issues["list_columns"],
        json!(["number", "status", "customer_domain", "quantity"])
    );

    let sorted = app
        .get(format!("{API}/resources/issues?sort=-customer_domain"))
        .token(&ops)
        .await;
    sorted.assert_ok();
    app.get(format!("{API}/resources/issues?sort=customer_domain"))
        .token(&pricing)
        .await
        .assert_forbidden();
    let searched = app
        .get(format!("{API}/resources/issues?q=shop.example"))
        .token(&ops)
        .await
        .json();
    assert_eq!(searched["data"].as_array().map(Vec::len), Some(1), "{searched}");
}

#[laravel::test(app = app)]
async fn sparse_fieldsets_trim_after_versions_and_actions(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let id = issue(&app, &admin, "I-2", 3).await["id"].clone();
    let full = app
        .get(format!("{API}/resources/issues/records/{id}"))
        .token(&admin)
        .await
        .json();
    let trimmed = app
        .get(format!("{API}/resources/issues/records/{id}?fields=status"))
        .token(&admin)
        .await
        .json();
    assert_eq!(trimmed["version"], full["version"]);
    assert_eq!(trimmed["actions"], full["actions"]);
    assert_eq!(
        trimmed["actions"]["close_issues"],
        Value::Null,
        "can_run reads a trimmed column"
    );
    let keys: Vec<&str> = trimmed["data"]
        .as_object()
        .expect("data")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "status"], "the key (also the title here) stays");

    let list = app
        .get(format!("{API}/resources/issues?fields=quantity,customer_domain"))
        .token(&admin)
        .await
        .json();
    let row = list["data"][0].as_object().expect("row");
    assert!(row.contains_key("customer_domain") && row.contains_key("quantity") && row.contains_key("id"));
    assert!(!row.contains_key("bulk") && !row.contains_key("status"), "{row:?}");

    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    for path in ["fields=customer_email", "fields=nope"] {
        let refused = app.get(format!("{API}/resources/issues?{path}")).token(&pricing).await;
        refused.assert_forbidden();
        assert!(
            refused.json()["error"]["message"]
                .as_str()
                .expect("message")
                .starts_with("You can't read")
        );
    }
    app.get(format!("{API}/resources/issues?fields="))
        .token(&admin)
        .await
        .assert_status(422);
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let mcp = common::mcp_call(&app, &bot, "issues_get", json!({ "id": id, "fields": ["quantity"] })).await;
    let keys: Vec<&str> = mcp["data"]
        .as_object()
        .expect("data")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "quantity"], "{mcp}");
}

#[laravel::test(app = app)]
async fn computed_values_never_make_an_approval_stale(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let id = issue(&app, &admin, "I-3", 4).await["id"].clone();
    let requested = app
        .post(format!("{API}/resources/issues/actions/close_issues"))
        .token(&admin)
        .json(json!({ "target_ids": [id.to_string()] }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"].as_str().expect("id").to_owned();
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    approved.assert_ok();
    assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
    // The approve reply carries no free-form result; the requester's view does.
    let shown = app.get(format!("{API}/approvals/{approval}")).token(&admin).await;
    assert_eq!(
        shown.json()["data"]["result"]["message"],
        "1 closed",
        "{}",
        shown.text()
    );
}

#[laravel::test(app = app)]
async fn enum_labels_publish_the_effective_titled_enum(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let schema = app.get(format!("{API}/schema")).token(&admin).await.json();
    let issues = resource(&schema, "issues");
    let status = field(&issues, "status");
    // `schemars` lists the undocumented variant first.
    assert_eq!(status["enum"], json!(["closed", "open", "waiting"]));
    assert_eq!(
        status["oneOf"],
        json!([
            { "const": "closed", "title": "Done" },
            { "const": "open", "title": "Open" },
            { "const": "waiting", "title": "Awaiting reply", "description": "Waiting for the customer." },
        ])
    );
    let create = &status["x-admin"]["create_schema"];
    assert_eq!(create["enum"], json!(["open", "waiting"]), "{create}");
    assert_eq!(create["oneOf"].as_array().map(Vec::len), Some(2), "{create}");
    let priority = field(&issues, "priority");
    assert_eq!(priority["enum"], json!(["closed", "open", "waiting", null]));
    assert_eq!(priority["oneOf"][3], json!({ "type": "null" }));

    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "issues_list")
        .expect("issues_list");
    let operand = &list["inputSchema"]["properties"]["filters"]["properties"]["status"]["properties"]["in"]["items"];
    assert_eq!(operand["enum"], json!(["closed", "open", "waiting"]), "{operand}");
    // A filter takes the values alone: their titles stand where one is written.
    assert!(operand.get("oneOf").is_none(), "{operand}");
    let admin_tools = common::mcp_tools(&app, &admin_agent).await;
    let update = admin_tools
        .iter()
        .find(|tool| tool["name"] == "issues_update")
        .expect("issues_update");
    assert_eq!(
        update["inputSchema"]["properties"]["status"]["oneOf"][0]["title"],
        "Done"
    );

    let refused = app
        .post(format!("{API}/resources/issues"))
        .token(&admin)
        .json(json!({ "number": "I-9", "status": "lost", "customer_email": "a@b.c", "quantity": 1, "gift": false }))
        .await;
    refused.assert_status(422);
    let message = refused.json()["error"]["fields"]["status"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        message.contains("waiting (Awaiting reply)") && message.contains("closed (Done)"),
        "{message}"
    );
}
