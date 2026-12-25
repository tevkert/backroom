//! A page action's artifact answers only while the page and the
//! action still admit its requester. Losing the page (here, its role) turns the download into the
//! uniform `404`, and its runs and approvals project no stored result, even though the action
//! itself still allows the actor. Two layers decide it, both in `runs::entitled_to_output` (which
//! downloads, runs and approvals share): the page preflight, and the page owner's `access` that
//! `authorize_action` consults; these tests fail when both go.

use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m29_fixtures::{self as fx, API, REPORT};

/// Stages the report from a page's own action (anyone the page admits with `clerk`).
#[backroom::action(standalone, read_only, roles("admin", "clerk"))]
async fn page_export(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("page.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// The same, queued.
#[backroom::action(standalone, read_only, roles("admin", "clerk"), queued)]
async fn page_export_later(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("later.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

/// The same, after an admin's approval.
#[backroom::action(standalone, read_only, roles("admin", "clerk"), approval(by("admin")))]
async fn page_export_gated(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("gated.csv", "text/csv", REPORT.to_vec()).await?;
    Ok(ActionResponse::message("Report ready").artifact(staged))
}

fn app() -> Application {
    common::configure_with(
        fx::panel(|u| u).page(
            Page::new("reports", "Reports")
                .roles(["pager"])
                .standalone_action(page_export)
                .standalone_action(page_export_later)
                .standalone_action(page_export_gated),
        ),
    )
    .create()
}

async fn grants(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_oauth_flows WHERE kind = 'download'").await
}

/// Review (N, A n-2): a requester the page no longer admits reads its runs and approvals without
/// their stored result: no artifact metadata, no download, and over MCP no grant.
#[laravel::test(app = app)]
async fn a_requester_who_lost_the_page_sees_no_stored_artifact(app: Application) {
    fx::fake_local(&app).await;
    let pager = common::token(&app, "user:7", ActorKind::Human, &["clerk", "pager"]).await;
    let pager_agent = common::agent_of(&app, &pager).await;
    let approver = fx::approver(&app).await;
    let queued = app
        .post(format!("{API}/resources/page.reports/actions/page_export_later"))
        .token(&pager)
        .json(json!({ "input": {} }))
        .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let pending = app
        .post(format!("{API}/resources/page.reports/actions/page_export_gated"))
        .token(&pager)
        .json(json!({ "input": {} }))
        .await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await
        .assert_ok();
    // Admitted: the results carry their artifacts.
    let run = app.get(format!("{API}/runs/{run_id}")).token(&pager).await.json();
    assert_eq!(run["data"]["result"]["artifact"]["name"], "later.csv", "{run}");
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&pager)
        .await
        .json();
    assert_eq!(shown["data"]["result"]["artifact"]["name"], "gated.csv", "{shown}");

    common::register_token_user_in(&app, "user:7", &["clerk"]).await;
    let run = app.get(format!("{API}/runs/{run_id}")).token(&pager).await.json();
    assert!(run["data"]["result"].is_null(), "{run}");
    let shown = app
        .get(format!("{API}/approvals/{approval}"))
        .token(&pager)
        .await
        .json();
    assert!(shown["data"]["result"].is_null(), "{shown}");
    for (tool, id) in [("runs_get", run_id.as_str()), ("approvals_get", approval.as_str())] {
        let read = common::mcp_call(&app, &pager_agent, tool, json!({ "id": id })).await;
        assert!(read["data"]["result"].is_null(), "{tool}: {read}");
    }
    assert_eq!(grants(&app).await, 0);
}

#[laravel::test(app = app)]
async fn a_page_artifact_follows_the_pages_admission(app: Application) {
    fx::fake_local(&app).await;
    let pager = common::token(&app, "user:7", ActorKind::Human, &["clerk", "pager"]).await;
    let ran = app
        .post(format!("{API}/resources/page.reports/actions/page_export"))
        .token(&pager)
        .json(json!({ "input": {} }))
        .await;
    ran.assert_ok();
    let url = ran.json()["download"]["url"]
        .as_str()
        .expect("a download url")
        .to_owned();
    assert!(url.starts_with(&format!("{API}/artifacts/")), "{url}");
    let served = app.get(&url).token(&pager).await;
    served.assert_ok();
    assert_eq!(served.text().as_bytes(), REPORT);

    // The page no longer admits them; the action's own roles still do (a person's roles are
    // read live).
    common::register_token_user_in(&app, "user:7", &["clerk"]).await;
    app.post(format!("{API}/resources/page.reports/actions/page_export"))
        .token(&pager)
        .json(json!({ "input": {} }))
        .await
        .assert_status(404);
    app.get(&url).token(&pager).await.assert_status(404);
    app.request(laravel::http::Method::HEAD, &url)
        .token(&pager)
        .await
        .assert_status(404);

    // Admitted again, it serves again: the page decided, not the artifact's lifetime.
    common::register_token_user_in(&app, "user:7", &["clerk", "pager"]).await;
    app.get(&url).token(&pager).await.assert_ok();
}
