//! Requests build no explanation: every decision runs its traced body with the no-op collector,
//! which formats nothing. Only `inspect --explain` (and the test probe) builds checks.

use backroom::context::{ActorKind, Surface};
use backroom::testing::explain::{count_checks, explain_probe};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common::{self, token};
use crate::m46_fixtures::{app, runtime, seed};
use crate::m46_support::*;

const API: &str = "/api/admin/v2";

#[laravel::test(app = app)]
async fn requests_build_no_explanation(app: Application) {
    let keys = seed(&app, &[("One", "open", "a", None), ("Two", "open", "a", None)]).await;
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let clerk = token(&app, "user:9", ActorKind::Human, &["clerk"]).await;
    let agent = token(&app, "agent:a", ActorKind::Agent, &["admin"]).await;
    // A shelf with a label: its record carries the labels' set and attach affordances.
    let shelf = app
        .scope(async || {
            common::insert_rows(
                "m46_shelves",
                vec![laravel::db::Values::new().set("title", "north".to_owned())],
            )
            .await?;
            common::insert_rows(
                "m46_labels",
                vec![laravel::db::Values::new().set("name", "cold".to_owned())],
            )
            .await?;
            let shelf: Vec<i64> = laravel::db::table("m46_shelves").pluck::<i64>("id").await?;
            Ok::<_, laravel::Error>(shelf[0].to_string())
        })
        .await
        .expect("shelf");
    let ((), checks) = count_checks(async {
        app.get(format!("{API}/schema")).token(&admin).await.assert_ok();
        let tools = common::mcp_tools(&app, &agent).await;
        assert!(!tools.is_empty());
        // The record reads: the record, its actions and its relation affordances.
        app.get(format!("{API}/resources/tickets/records/{}", keys[0]))
            .token(&admin)
            .await
            .assert_ok();
        let record = app
            .get(format!("{API}/resources/shelves/records/{shelf}"))
            .token(&admin)
            .await;
        record.assert_ok();
        assert!(record.json().to_string().contains("can_attach"), "{}", record.json());
        let got = common::mcp_call(&app, &agent, "tickets_get", json!({ "id": keys[0] })).await;
        assert_eq!(got["data"]["title"], "One", "{got}");
        app.post(format!("{API}/resources/tickets"))
            .token(&admin)
            .json(json!({ "title": "New", "status": "open", "team": "a" }))
            .await
            .assert_status(201);
        app.patch(format!("{API}/resources/tickets/records/{}", keys[0]))
            .token(&admin)
            .json(json!({ "title": "Renamed" }))
            .await
            .assert_ok();
        app.post(format!("{API}/resources/tickets/actions/close"))
            .token(&admin)
            .json(json!({ "target_ids": [keys[0]] }))
            .await
            .assert_ok();
        let receipt = app
            .post(format!("{API}/resources/tickets/actions/refund"))
            .token(&clerk)
            .json(json!({ "target_ids": [keys[0]] }))
            .await;
        receipt.assert_status(202);
        let approval = receipt.json()["approval_id"].as_str().expect("approval").to_owned();
        app.post(format!("{API}/approvals/{approval}/approve"))
            .token(&admin)
            .json(json!({}))
            .await
            .assert_ok();
        app.delete(format!("{API}/resources/tickets/records/{}", keys[1]))
            .token(&admin)
            .await
            .assert_status(204);
    })
    .await;
    assert_eq!(checks, 0, "requests built explanation checks");
}

#[laravel::test(app = app)]
async fn a_capability_snapshot_builds_no_explanation(app: Application) {
    let (snapshot, checks) = count_checks(app.scope(async || {
        let rt = runtime().await;
        let actors: Vec<backroom::inspect::ActorSpec> = ["human:admin", "agent:admin:standard", "human:clerk@api"]
            .iter()
            .map(|spec| spec.parse().expect("actor"))
            .collect();
        backroom::inspect::snapshot(&rt, &actors).await
    }))
    .await;
    snapshot.expect("snapshot");
    assert_eq!(checks, 0);
}

#[laravel::test(app = app)]
async fn an_explanation_builds_checks_and_the_probe_reaches_the_mcp_handler(app: Application) {
    let (_, explained) = count_checks(explain(&app, "tickets", human(&["clerk"]), true, Surface::Web, None)).await;
    assert!(explained > 0, "an explanation builds checks");
    // The MCP handler runs in a task of its own: the counter follows it there.
    let agent = token(&app, "agent:a", ActorKind::Agent, &["admin"]).await;
    let (_, probed) = count_checks(explain_probe(common::mcp_tools(&app, &agent))).await;
    assert!(probed > 0, "the probe's checks inside the MCP handler are counted");
}

/// A check's detail is built only when an explanation asks for it: no detail closure in the
/// kernel just returns a `String` formatted before the call (which every request would pay for).
#[test]
fn details_are_lazy() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut offenders = Vec::new();
    let mut files = vec![root];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).expect("dir") {
                files.push(entry.expect("entry").path());
            }
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("source");
        // `.check(kind, verdict, move || detail)` / `.decides(..., || detail)`: a closure whose
        // whole body is one identifier hands over a value that was built eagerly.
        for (number, line) in text.lines().enumerate() {
            let calls = line.contains(".check(") || line.contains(".decides(");
            if !calls {
                continue;
            }
            if let Some(at) = line.find("|| ") {
                let body = line[at + 3..].trim_end_matches([')', ';', ' ', ',']);
                if !body.is_empty()
                    && body.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !body.starts_with(char::is_uppercase)
                {
                    offenders.push(format!("{}:{}: {}", path.display(), number + 1, line.trim()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "eager details:\n{}", offenders.join("\n"));
}
