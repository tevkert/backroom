//! A queued run checks its response before it publishes. A response the
//! kernel refuses fails the run `bad_response` and stores (and charges) no artifact.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;

use crate::common;
use crate::m29_fixtures::{self as fx, API, REPORT};

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Sheet {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Sheet {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![export_with_a_bad_link]
    }
}

/// Stages a report, then answers a link to a resource that doesn't exist.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Sheet), queued)]
async fn export_with_a_bad_link(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("sheet.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready")
        .artifact(staged)
        .visit("nowhere", 1))
}

fn app() -> Application {
    common::configure_with(fx::panel(|u| u).discover(module_path!())).create()
}

#[laravel::test(app = app)]
async fn a_refused_response_publishes_nothing(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let queued = app
        .post(format!("{API}/resources/sheets/actions/export_with_a_bad_link"))
        .token(&clerk)
        .json(serde_json::json!({ "input": {} }))
        .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let view = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await.json()["data"].clone();
    assert_eq!(view["status"], "failed", "{view}");
    assert_eq!(view["error"]["code"], "bad_response", "{view}");
    assert!(fx::rows(&app, "artifact").await.is_empty());
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        0
    );
}
