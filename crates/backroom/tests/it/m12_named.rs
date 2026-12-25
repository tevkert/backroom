//! On a named connection: read-only actions run in a transaction on their targets'
//! connection, and an approved one never leaves its approval `executing`. The named connection
//! `analytics` is its own scratch database, apart from the default connection's.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// A report that lives on the `analytics` connection.
#[model(connection = "analytics")]
#[derive(Admin)]
pub struct Report {
    pub id: i64,
    pub name: String,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Report {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Report::archived_at).is_null())
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![read_reports, archive_and_read, fail_later]
    }
}

/// Reads the checked reports (on the analytics connection's transaction).
#[backroom::action(read_only, roles("admin"))]
async fn read_reports(reports: Targets<Report>) -> backroom::Result<ActionResponse> {
    let models = reports.models().await?;
    Ok(ActionResponse::message(format!("{} read", models.len())))
}

/// Archives the first target, then loads the targets: the archived one has left the base clause,
/// so the load fails and the archive rolls back with the rest of the run.
#[backroom::action(read_only, roles("admin"))]
async fn archive_and_read(reports: Targets<Report>) -> backroom::Result<ActionResponse> {
    let first = reports.keys()[0];
    laravel::db::connection("analytics")?
        .table("reports")
        .filter(laravel::db::col("id").eq(first))
        .update(
            laravel::db::Values::new().set(
                "archived_at",
                "2026-01-01T00:00:00Z"
                    .parse::<laravel::time::Timestamp>()
                    .expect("timestamp"),
            ),
        )
        .await?;
    let models = reports.models().await?;
    Ok(ActionResponse::message(format!("{} read", models.len())))
}

/// Fails after an approver agrees.
#[backroom::action(read_only, roles("admin"), approval(by("approver")))]
async fn fail_later(reports: Targets<Report>) -> backroom::Result<ActionResponse> {
    let _ = reports.models().await?;
    Err(BackroomError::Internal("the warehouse is down".into()))
}

fn app() -> Application {
    let archived = match common::driver() {
        laravel::db::Driver::Sqlite => "alter table reports add column archived_at datetime null",
        laravel::db::Driver::Postgres => "alter table reports add column archived_at timestamp(0) null",
        _ => "alter table reports add column archived_at timestamp null",
    };
    let analytics = common::scratch()
        .with_sql(vec![common::reports_table_sql("reports"), archived.to_owned()])
        .leave();
    common::configure_with(
        BackroomPanel::new("m12-named")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .with_config(move |config, _| {
        config.database.add_connection(
            "analytics",
            laravel::config::database::ConnectionConfig::new(analytics.clone()),
        );
    })
    .create()
}

const API: &str = "/api/admin/v2";

/// The `analytics` database's rows (its table is made with the scratch database, in [`app`]).
async fn reports(app: &Application) {
    app.scope(async || -> laravel::Result<()> {
        let analytics = laravel::db::connection("analytics")?;
        for name in ["Q1", "Q2"] {
            analytics
                .table("reports")
                .insert(
                    laravel::db::Values::new()
                        .set("name", name.to_owned())
                        .set(
                            "created_at",
                            "2026-01-01T00:00:00Z"
                                .parse::<laravel::time::Timestamp>()
                                .expect("timestamp"),
                        )
                        .set(
                            "updated_at",
                            "2026-01-01T00:00:00Z"
                                .parse::<laravel::time::Timestamp>()
                                .expect("timestamp"),
                        ),
                )
                .await?;
        }
        Ok(())
    })
    .await
    .expect("reports");
}

#[laravel::test(app = app)]
async fn read_only_actions_check_targets_on_their_connection(app: Application) {
    reports(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let run = |action: &'static str| {
        let app = &app;
        let admin = admin.clone();
        async move {
            app.post(format!("{API}/resources/reports/actions/{action}"))
                .token(&admin)
                .json(json!({ "target_ids": ["1", "2"] }))
                .await
        }
    };
    let read = run("read_reports").await;
    read.assert_ok();
    assert_eq!(read.json()["message"], "2 read");

    // A target that leaves the base clause during the run is caught in that transaction, and
    // the archive rolls back with it.
    run("archive_and_read").await.assert_not_found();
    let rows = app.get(format!("{API}/resources/reports")).token(&admin).await.json();
    assert_eq!(rows["total"], 2, "the archive rolled back: {rows}");
}

#[laravel::test(app = app)]
async fn an_approved_read_only_action_that_fails_ends_failed(app: Application) {
    reports(&app).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let requested = app
        .post(format!("{API}/resources/reports/actions/fail_later"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"] }))
        .await;
    requested.assert_status(202);
    let id = requested.json()["approval_id"]
        .as_str()
        .expect("approval id")
        .to_owned();
    let approver = token(&app, "user:approver", ActorKind::Human, &["approver"]).await;
    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 500, "{}", approved.text());
    let approval = app.get(format!("{API}/approvals/{id}")).token(&admin).await.json();
    assert_eq!(approval["data"]["status"], "failed", "never left executing: {approval}");
    let audit = app
        .get(format!("{API}/audit?event=approval.executed"))
        .token(&admin)
        .await
        .json();
    let outcomes: Vec<&Value> = audit["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| &row["outcome"])
        .collect();
    assert_eq!(outcomes, [&json!("error")], "{audit}");
}
