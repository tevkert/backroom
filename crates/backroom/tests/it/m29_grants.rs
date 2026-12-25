//! Over MCP, an artifact's download grant is minted on a single-object read
//! (`runs_get`, `approvals_get`) and never per row of a list (`runs_list`, `approvals_list`). The
//! grant's URL alone serves the artifact. Two layers keep lists grant-free: lists carry no stored
//! result, and `artifacts::url_for` mints only when `single`; this test fails when
//! both go.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m29_fixtures::{self as fx, API, REPORT, run};

/// What the grant prefix of `main` looks like on the test origin.
const GRANTS: &str = "http://localhost/api/admin/files/";

async fn grants(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_oauth_flows WHERE kind = 'download'").await
}

/// A grant URL's path on the test app.
fn grant_path(url: &str) -> String {
    let secret = url.strip_prefix(GRANTS).unwrap_or_else(|| panic!("a grant URL: {url}"));
    format!("/api/admin/files/{secret}")
}

#[laravel::test(app = fx::app)]
async fn lists_mint_no_grant_and_single_reads_do(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let approver_agent = common::agent_of(&app, &approver).await;
    // A queued run and an approved request, each with its artifact.
    let queued = run(&app, &clerk, "export_later", json!({})).await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let pending = run(&app, &clerk, "export_gated", json!({})).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await
        .assert_ok();

    // Lists: no grant, whatever they show.
    for (tool, arguments) in [
        ("runs_list", json!({})),
        ("approvals_list", json!({ "status": "executed" })),
    ] {
        let listed = common::mcp_call(&app, &clerk, tool, arguments).await;
        let rows = listed["data"].as_array().cloned().unwrap_or_default();
        assert!(!rows.is_empty(), "{tool}: {listed}");
        assert!(!listed.to_string().contains(GRANTS), "{tool}: {listed}");
        assert_eq!(grants(&app).await, 0, "{tool}");
    }

    // Single reads: one grant each, and its URL alone serves the artifact.
    let mut minted = 0;
    for (tool, id, name) in [
        ("runs_get", run_id.as_str(), "later.csv"),
        ("approvals_get", approval.as_str(), "gated.csv"),
    ] {
        let shown = common::mcp_call(&app, &clerk, tool, json!({ "id": id })).await;
        let result = &shown["data"]["result"];
        assert_eq!(result["artifact"]["name"], name, "{tool}: {shown}");
        let url = result["download"]["url"].as_str().unwrap_or_default();
        minted += 1;
        assert_eq!(grants(&app).await, minted, "{tool}");
        let served = app.get(grant_path(url)).await;
        assert_eq!(served.status(), 200, "{tool}: {}", served.text());
        assert_eq!(served.text().as_bytes(), REPORT);
    }
    // The approver's single read carries no result, so no grant.
    let seen = common::mcp_call(&app, &approver_agent, "approvals_get", json!({ "id": approval })).await;
    assert!(
        seen["data"]["result"].get("download").is_none_or(Value::is_null),
        "{seen}"
    );
    assert_eq!(grants(&app).await, minted);
}
