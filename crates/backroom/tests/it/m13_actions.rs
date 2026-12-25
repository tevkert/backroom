//! Action responses and inputs: `ActionResponse::open` / `visit_list` with the one URL-safety
//! check and a stored, per-viewer audience; `LongText` and `Code` inputs.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model(table = "m13_parts")]
#[derive(Admin)]
pub struct Part {
    pub id: i64,
    pub vendor: i64,
    pub sku: String,
    pub label: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Part {
    fn fields(f: &mut Fields<Self>) {
        f.field(Part::id);
        f.field(Part::vendor).filterable(true);
        f.field(Part::sku);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![refund_now, refund, insecure, pending, either, notes]
    }
}

/// Refunds the part at once.
#[backroom::action(mutating, roles("admin", "clerk"))]
async fn refund_now(part: One<Part>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Refund started.").open(Link::external(format!(
        "https://payments.example.com/refunds/{}",
        part.key()
    ))))
}

/// Refunds the part, once an admin approves.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn refund(part: One<Part>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Refund started.").open(Link::external(format!(
        "https://payments.example.com/refunds/{}?signed=secret",
        part.key()
    ))))
}

/// Links an insecure page.
#[backroom::action(mutating, roles("admin"))]
async fn insecure(_parts: Targets<Part>) -> backroom::Result<ActionResponse> {
    Part::query().update().label("touched").await?;
    Ok(ActionResponse::message("Done.").open(Link::external("http://insecure.example.com")))
}

/// Opens the first vendor's parts.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Part))]
async fn pending() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Checked.").visit_list::<Part>(field(Part::vendor).eq(1)))
}

/// Opens a list no URL can hold.
#[backroom::action(read_only, roles("admin"), standalone(Part))]
async fn either() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Checked.").visit_list::<Part>(field(Part::vendor).eq(1) | field(Part::vendor).eq(2)))
}

#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct NotesInput {
    /// A note for the approving admin.
    pub note: Option<LongText>,
    /// One part per line.
    pub csv: Code,
}

/// Takes notes.
#[backroom::action(read_only, roles("admin"), standalone(Part))]
async fn notes(input: NotesInput) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!(
        "{} lines, note: {}",
        input.csv.lines().count(),
        input.note.as_deref().unwrap_or("none")
    )))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m13a")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

async fn part(app: &Application, admin: &str, vendor: i64, sku: &str) -> Value {
    let response = app
        .post(format!("{API}/resources/parts"))
        .token(admin)
        .json(json!({ "vendor": vendor, "sku": sku, "label": sku }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].clone()
}

async fn run(app: &Application, raw: &str, action: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}/resources/parts/actions/{action}"))
        .token(raw)
        .json(body)
        .await
}

#[laravel::test(app = app)]
async fn immediate_results_carry_open(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = part(&app, &admin, 1, "A").await;
    let response = run(&app, &admin, "refund_now", json!({ "target_ids": [id.to_string()] })).await;
    response.assert_ok();
    assert_eq!(
        response.json()["open"],
        json!({ "href": format!("https://payments.example.com/refunds/{id}"), "external": true, "spa": null })
    );
    let clerk = token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    let mcp = common::mcp_call(
        &app,
        &clerk,
        "parts_action_refund_now",
        json!({ "target_ids": [id.to_string()] }),
    )
    .await;
    assert_eq!(mcp["open"]["external"], true, "{mcp}");

    let list = run(&app, &admin, "pending", json!({})).await;
    list.assert_ok();
    assert_eq!(
        list.json()["open"],
        json!({
            "href": "/admin/resources/parts?filter[vendor][eq]=1",
            "external": false,
            "spa": "/resources/parts?filter[vendor][eq]=1",
        }),
        "the web path is prepended once"
    );
}

#[laravel::test(app = app)]
async fn unsafe_or_unresolvable_links_roll_the_action_back(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let id = part(&app, &admin, 1, "A").await;
    let unsafe_link = run(&app, &admin, "insecure", json!({ "target_ids": [id.to_string()] })).await;
    unsafe_link.assert_status(500);
    assert_eq!(
        common::count(&app, "select count(*) from m13_parts where label = 'touched'").await,
        0,
        "the action's writes rolled back"
    );
    run(&app, &admin, "either", json!({})).await.assert_status(500);
}

#[laravel::test(app = app)]
async fn stored_external_links_reach_only_the_requester(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let other = token(&app, "user:2", ActorKind::Human, &["admin"]).await;
    let clerk = token(&app, "agent:clerk", ActorKind::Agent, &["clerk"]).await;
    let id = part(&app, &admin, 1, "A").await;
    let receipt = run(&app, &clerk, "refund", json!({ "target_ids": [id.to_string()] })).await;
    receipt.assert_status(202);
    let approval = receipt.json()["approval_id"].as_str().unwrap().to_owned();
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    approved.assert_ok();
    let href = format!("https://payments.example.com/refunds/{id}?signed=secret");
    // The approve reply carries no free-form result, and the approver never sees it.
    assert_eq!(
        approved.json()["data"]["result"],
        Value::Null,
        "not in the approve reply"
    );
    let seen_by = |raw: String| {
        let app = &app;
        let approval = approval.clone();
        async move {
            let response = app.get(format!("{API}/approvals/{approval}")).token(&raw).await;
            response.assert_ok();
            response.json()["data"]["result"]["open"].clone()
        }
    };
    assert_eq!(seen_by(clerk.clone()).await["href"], href, "the requester sees it");
    assert_eq!(seen_by(admin).await, Value::Null, "the approver doesn't");
    assert_eq!(seen_by(other).await, Value::Null, "another admin doesn't");
}

#[laravel::test(app = app)]
async fn long_text_and_code_inputs_keep_their_kind_for_the_spa_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let manifest = app.get(format!("{API}/schema")).token(&admin).await;
    let parts = manifest.json()["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "parts")
        .cloned()
        .unwrap();
    let action = parts["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["name"] == "notes")
        .cloned()
        .unwrap();
    let properties = &action["input_schema"]["properties"];
    assert_eq!(properties["csv"]["x-admin"]["kind"], "code", "{properties}");
    assert_eq!(properties["note"]["x-admin"]["kind"], "text", "{properties}");
    assert_eq!(properties["csv"]["type"], "string");

    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = tools.iter().find(|tool| tool["name"] == "parts_action_notes").unwrap();
    let text = tool["inputSchema"].to_string();
    assert!(!text.contains("x-admin"), "agents see plain strings: {text}");

    let ran = run(
        &app,
        &admin,
        "notes",
        json!({ "input": { "csv": "a,1\nb,2", "note": "Ready." } }),
    )
    .await;
    ran.assert_ok();
    assert_eq!(ran.json()["message"], "2 lines, note: Ready.");
}
