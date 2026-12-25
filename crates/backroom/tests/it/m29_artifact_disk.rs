//! A panel without file fields or upload inputs boots without checking the
//! artifact disk, so staging checks it: on a public disk the body fails `500` before its work
//! commits, and nothing is reserved or charged.

use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m29_fixtures::{API, REPORT};

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Tally {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Tally {
    fn actions() -> Actions<Self> {
        actions![write_then_export]
    }
}

/// Writes a row, then stages a report.
#[backroom::action(mutating, roles("admin"), standalone(Tally))]
async fn write_then_export(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    create!(Tally {
        title: "written",
        mode: None::<String>
    })
    .await?;
    let staged = ctx.stage_artifact("tally.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

fn app() -> Application {
    // Artifacts on the public disk: no file field or upload input makes boot check it.
    common::configure_with(common::panel().discover(module_path!()).uploads(|u| u.disk("public"))).create()
}

#[laravel::test(app = app)]
async fn staging_on_a_public_disk_fails_before_the_work_commits(app: Application) {
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let ran = app
        .post(format!("{API}/resources/tallies/actions/write_then_export"))
        .token(&admin)
        .json(json!({ "input": {} }))
        .await;
    assert_eq!(ran.status(), 500, "{}", ran.text());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM m28b_jobs").await, 0);
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_uploads").await, 0);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        0
    );
}
