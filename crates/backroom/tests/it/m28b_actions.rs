//! Action inputs: `#[input]`
//! parameters, conditional inputs and `default_all`.

use crate::common;

use backroom::Keys;
use backroom::approvals::ApprovalStatus;
use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
use laravel::db::col;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Job {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Job {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![hold, export, export_later, export_gated]
    }
}

/// Two inputs as parameters, one optional and labelled.
#[backroom::action(mutating, roles("admin"))]
async fn hold(
    jobs: Targets<Job>,
    #[input] reason: String,
    #[input(label = "Notify the customer", help = "Sends the reason by email.")] notify: Option<bool>,
) -> backroom::Result<ActionResponse> {
    let keys = jobs.keys();
    let held = Job::query()
        .filter(Job::id.is_in(keys))
        .update()
        .title(format!("held: {reason}"))
        .await?;
    Ok(ActionResponse::message(format!(
        "Held {held} ({reason}, notify: {notify:?})."
    )))
}

/// How much an export holds.
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Totals only.
    Summary,
    /// Every row.
    Full,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ExportInput {
    /// How much to export.
    pub mode: Mode,
    /// Columns to add.
    pub detail: Option<String>,
    /// Regions to include.
    #[serde(default)]
    pub regions: Vec<String>,
}

async fn regions(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("eu", "Europe"), Choice::new("us", "Americas")])
}

/// `detail` only with a full export; every region picked to start with.
#[backroom::action(
    read_only,
    roles("admin", "worker"),
    options(regions = regions),
    visible_when(detail, When::input("mode").eq("full")),
    default_all(regions)
)]
async fn export(jobs: Targets<Job>, input: ExportInput) -> backroom::Result<ActionResponse> {
    let _ = jobs;
    Ok(ActionResponse::message(format!(
        "Exported ({:?}, {}).",
        input.detail,
        input.regions.join(",")
    )))
}

/// The same inputs, queued.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    queued,
    visible_when(detail, When::input("mode").eq("full"))
)]
async fn export_later(jobs: Targets<Job>, input: ExportInput) -> backroom::Result<ActionResponse> {
    let _ = (jobs, input);
    Ok(ActionResponse::message("Exported later."))
}

/// The same inputs, once an admin approves.
#[backroom::action(
    mutating,
    roles("admin", "worker"),
    approval(by("admin")),
    visible_when(detail, When::input("mode").eq("full"))
)]
async fn export_gated(jobs: Targets<Job>, input: ExportInput) -> backroom::Result<ActionResponse> {
    let _ = (jobs, input);
    Ok(ActionResponse::message("Exported after approval."))
}

fn summary() -> ExportInput {
    ExportInput {
        mode: Mode::Summary,
        detail: None,
        regions: Vec::new(),
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn job(app: &Application) -> i64 {
    app.scope(async || {
        Ok::<_, laravel::Error>(
            create!(Job {
                title: "a",
                mode: None::<String>
            })
            .await?
            .id,
        )
    })
    .await
    .expect("a job")
}

async fn hold_schema(app: &Application, raw: &str) -> Value {
    action_schema(app, raw, "hold").await
}

async fn action_schema(app: &Application, raw: &str, name: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(raw).await;
    schema.assert_ok();
    let resources = schema.json()["resources"].clone();
    let jobs = resources
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "jobs")
        .cloned()
        .expect("jobs");
    jobs["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["name"] == name)
        .cloned()
        .expect("the action")
}

#[laravel::test(app = app)]
async fn input_parameters_make_one_canonical_input(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = hold_schema(&app, &admin).await["input_schema"].clone();
    assert_eq!(schema["type"], "object", "{schema}");
    assert_eq!(schema["required"], json!(["reason"]), "{schema}");
    assert_eq!(schema["additionalProperties"], false, "{schema}");
    assert_eq!(
        schema["properties"]["notify"]["title"], "Notify the customer",
        "{schema}"
    );
    assert_eq!(
        schema["properties"]["notify"]["description"], "Sends the reason by email.",
        "{schema}"
    );

    let id = job(&app).await;
    let ran = app
        .post(format!("{API}/resources/jobs/actions/hold"))
        .token(&admin)
        .json(json!({ "target_ids": [id.to_string()], "input": { "reason": "stock", "notify": true } }))
        .await;
    ran.assert_ok();
    assert_eq!(
        ran.json()["message"],
        "Held 1 (stock, notify: Some(true)).",
        "{}",
        ran.json()
    );

    let missing = app
        .post(format!("{API}/resources/jobs/actions/hold"))
        .token(&admin)
        .json(json!({ "target_ids": [id.to_string()], "input": { "notify": false } }))
        .await;
    missing.assert_status(422);
}

#[laravel::test(app = app)]
async fn conditional_inputs_are_published(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let schema = action_schema(&app, &admin, "export").await["input_schema"].clone();
    let detail = &schema["properties"]["detail"];
    assert_eq!(
        detail["x-admin"]["visible_when"],
        json!({ "op": "eq", "col": "mode", "val": "full" }),
        "{schema}"
    );
    assert_eq!(
        detail["description"], "Columns to add. Only used when Mode is full.",
        "{schema}"
    );
    assert_eq!(
        schema["properties"]["regions"]["x-admin"]["default_all"], true,
        "{schema}"
    );
    assert!(
        schema["properties"]["mode"]["x-admin"]["visible_when"].is_null(),
        "{schema}"
    );
}

#[laravel::test(app = app)]
async fn a_hidden_input_sent_is_refused_by_run_and_dry_run(app: Application) {
    let worker = common::token(&app, "agent:exporter", ActorKind::Agent, &["worker"]).await;
    let id = job(&app).await;
    let path = format!("{API}/resources/jobs/actions/export");
    for detail in [json!("totals"), Value::Null] {
        let body = json!({ "target_ids": [id.to_string()], "input": { "mode": "summary", "detail": detail } });
        for url in [format!("{path}/dry-run"), path.clone()] {
            let refused = app.post(&url).token(&worker).json(body.clone()).await;
            refused.assert_status(422);
            let fields = refused.json()["error"]["fields"].clone();
            let message = fields["detail"][0].as_str().unwrap_or_default().to_owned();
            assert!(message.starts_with("Only used when "), "{url}: {fields}");
        }
    }
    // Omitted, it runs; shown, it may hold a value or `null`.
    let ran = app
        .post(&path)
        .token(&worker)
        .json(json!({ "target_ids": [id.to_string()], "input": { "mode": "summary", "regions": ["eu"] } }))
        .await;
    ran.assert_ok();
    assert_eq!(ran.json()["message"], "Exported (None, eu).", "{}", ran.json());
    for detail in [json!("totals"), Value::Null] {
        app.post(&path)
            .token(&worker)
            .json(json!({ "target_ids": [id.to_string()], "input": { "mode": "full", "detail": detail } }))
            .await
            .assert_ok();
    }
    // The condition check runs before the options check: a hidden input and a value no provider
    // offers is the hidden input's `422` (and the options one is never reached).
    let both = app
        .post(&path)
        .token(&worker)
        .json(json!({ "target_ids": [id.to_string()], "input": { "mode": "summary", "detail": "x", "regions": ["mars"] } }))
        .await;
    both.assert_status(422);
    let fields = both.json()["error"]["fields"].clone();
    assert!(fields["detail"].is_array() && fields["regions"].is_null(), "{fields}");
}

#[laravel::test(app = app)]
async fn a_queued_run_whose_stored_input_holds_a_hidden_input_is_denied(app: Application) {
    let id = job(&app).await;
    let run_id = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("later").role("worker")).await?.acting;
            let queue = laravel::queue::fake();
            let receipt = bot
                .run(export_later, Keys::<Job>(vec![id]), summary())
                .await?
                .queued()?;
            laravel::db::table("backroom_runs")
                .filter(col("id").eq(receipt.run_id.clone()))
                .update(laravel::db::Values::new().set(
                    "input_json",
                    r#"{"mode":"summary","detail":null,"regions":[]}"#.to_owned(),
                ))
                .await?;
            drop(queue);
            runs::execute(&receipt.run_id).await?;
            Ok::<_, BackroomError>(receipt.run_id)
        })
        .await
        .unwrap();
    let run = app
        .scope(async move || runs::find(&run_id).await)
        .await
        .unwrap()
        .expect("run");
    assert_eq!(run.status, RunStatus::Denied);
    let error = run.error_json.unwrap_or_default();
    assert!(error.contains("An input is no longer valid."), "{error}");
}

#[laravel::test(app = app)]
async fn an_approval_whose_stored_input_holds_a_hidden_input_is_rejected(app: Application) {
    let id = job(&app).await;
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let admin_id = admin.id;
    let (status, reason, outcome) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("asker").role("worker")).await?.acting;
            let receipt = bot
                .run(export_gated, Keys::<Job>(vec![id]), summary())
                .await?
                .pending()?;
            laravel::db::table("backroom_approvals")
                .filter(col("id").eq(receipt.approval_id.to_string()))
                .update(
                    laravel::db::Values::new().set("input", json!({ "mode": "summary", "detail": "x", "regions": [] })),
                )
                .await?;
            let person = panel.user(admin_id).await?;
            let outcome = person.approve(receipt.approval_id.as_str(), None).await;
            let approval = backroom::approvals::find(&receipt.approval_id)
                .await?
                .expect("approval");
            Ok::<_, BackroomError>((approval.status, approval.decision_reason, outcome))
        })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(BackroomError::Forbidden(_))), "{outcome:?}");
    assert_eq!(status, ApprovalStatus::Rejected);
    assert_eq!(reason.as_deref(), Some("An input is no longer valid."));
}
