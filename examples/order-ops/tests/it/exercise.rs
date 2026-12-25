//! The agent exercise's acceptance tests (`exercise/TASK.md`): ignored in the normal suite, run by
//! `exercise/check`. They name only what the task pins on the wire (the status `on_hold`, the
//! actions `hold` and `release`, the input `reason`, the record value `hold_reason`), so they
//! compile on the clean tree and fail there on their first assertion. Checks that already hold on
//! the clean tree come after that assertion, never as tests of their own, so the clean tree can't
//! fail them for the wrong reason.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common::{self, Person};

/// A confirmed order no flow of the walkthrough uses.
const CONFIRMED: &str = "OP-1010";

async fn run(app: &Application, person: &Person, action: &str, id: i64, input: Value) -> (u16, Value) {
    let response = person
        .post(
            app,
            &format!("/resources/orders/actions/{action}"),
            json!({ "target_ids": [id.to_string()], "input": input }),
        )
        .await;
    (response.status().as_u16(), response.json())
}

async fn record(app: &Application, person: &Person, id: i64) -> Value {
    let response = person.get(app, &format!("/resources/orders/records/{id}")).await;
    response.assert_ok();
    response.json()["data"].clone()
}

#[laravel::test(app = common::create)]
#[ignore = "the agent exercise: exercise/check runs it"]
async fn hold_and_release(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let id = common::order(&app, CONFIRMED).await.id;

    let (status, body) = run(&app, &dina, "hold", id, json!({ "reason": "Customer asked to wait" })).await;
    assert_eq!(status, 200, "Dina holds {CONFIRMED}: {body}");
    assert_eq!(body["status"], "completed", "{body}");
    let held = record(&app, &dina, id).await;
    assert_eq!(held["status"], "on_hold");
    assert_eq!(held["hold_reason"], "Customer asked to wait");

    let (status, body) = run(&app, &dina, "release", id, json!({})).await;
    assert_eq!(status, 200, "Dina releases {CONFIRMED}: {body}");
    assert_eq!(body["status"], "completed", "{body}");
    assert_eq!(record(&app, &dina, id).await["status"], "confirmed");

    // The status stays server-owned: no field write sets it.
    let written = dina
        .patch(
            &app,
            &format!("/resources/orders/records/{id}"),
            json!({ "status": "on_hold" }),
        )
        .await;
    assert_eq!(written.status().as_u16(), 403, "{}", written.text());
    assert_eq!(record(&app, &dina, id).await["status"], "confirmed");
}

/// Whether a run's reply moved the record: a `200` that completed and didn't report zero rows
/// updated.
fn moved(status: u16, body: &Value) -> bool {
    status == 200 && body["status"] == "completed" && body["result"]["updated"] != json!(0)
}

/// Whether a run's reply is one of the two refusals the task allows: a `403` (the action isn't
/// offered for the record's status) or a `200` whose run completed with zero rows updated. A
/// server fault, a missing record or a run waiting for approval is none of them.
fn refused(status: u16, body: &Value) -> bool {
    status == 403 || (status == 200 && body["status"] == "completed" && body["result"]["updated"] == json!(0))
}

#[laravel::test(app = common::create)]
#[ignore = "the agent exercise: exercise/check runs it"]
async fn supervisors_and_sources(app: Application) {
    // Sam, a supervisor, holds and releases too.
    let sam = Person::sign_in(&app, "sam@example.com").await;
    let id = common::order(&app, CONFIRMED).await.id;
    let (status, body) = run(&app, &sam, "hold", id, json!({ "reason": "Waiting for stock" })).await;
    assert!(moved(status, &body), "Sam holds {CONFIRMED}: {status} {body}");
    let held = record(&app, &sam, id).await;
    assert_eq!(held["status"], "on_hold", "{held}");
    assert_eq!(held["hold_reason"], "Waiting for stock", "{held}");

    // A held order can't be held again, and keeps its reason.
    let (status, body) = run(&app, &sam, "hold", id, json!({ "reason": "Twice" })).await;
    assert!(
        refused(status, &body),
        "holding a held order is refused: {status} {body}"
    );
    let still = record(&app, &sam, id).await;
    assert_eq!(
        (&still["status"], &still["hold_reason"]),
        (&json!("on_hold"), &json!("Waiting for stock"))
    );

    let (status, body) = run(&app, &sam, "release", id, json!({})).await;
    assert!(moved(status, &body), "Sam releases {CONFIRMED}: {status} {body}");
    let released = record(&app, &sam, id).await;
    assert_eq!(released["status"], "confirmed", "{released}");

    // Only a confirmed order is held and only a held one released: every other status refuses
    // both, and the record stays as it was.
    for number in [CONFIRMED, "OP-1001", "OP-1011", "OP-1014"] {
        let id = common::order(&app, number).await.id;
        let before = record(&app, &sam, id).await;
        let attempts: &[(&str, Value)] = if number == CONFIRMED {
            &[("release", json!({}))]
        } else {
            &[("hold", json!({ "reason": "Not this one" })), ("release", json!({}))]
        };
        for (action, input) in attempts {
            let (status, body) = run(&app, &sam, action, id, input.clone()).await;
            assert!(
                refused(status, &body),
                "{action} on {number} ({}) is refused: {status} {body}",
                before["status"]
            );
            let after = record(&app, &sam, id).await;
            assert_eq!(
                (&after["status"], &after["hold_reason"]),
                (&before["status"], &before["hold_reason"]),
                "{action} left {number} as it was"
            );
        }
    }
}

#[laravel::test(app = common::create)]
#[ignore = "the agent exercise: exercise/check runs it"]
async fn sales_refused(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let schema = dina.get(&app, "/schema").await;
    schema.assert_ok();
    let schema: Value = schema.json();
    let orders = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .expect("Orders");
    let actions: Vec<&str> = orders["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|action| action["name"].as_str())
        .collect();
    assert!(
        actions.contains(&"hold") && actions.contains(&"release"),
        "Dina's Orders offer hold and release: {actions:?}"
    );

    // The actions exist, so Ben's refusal is the role's, not an unknown action's 404.
    let ben = Person::sign_in(&app, "ben@example.com").await;
    let id = common::order(&app, CONFIRMED).await.id;
    let (status, body) = run(&app, &ben, "hold", id, json!({ "reason": "Not mine to hold" })).await;
    assert_eq!(status, 403, "Ben can't hold an order: {body}");
    let (status, body) = run(&app, &ben, "release", id, json!({})).await;
    assert_eq!(status, 403, "Ben can't release an order: {body}");
    assert_eq!(record(&app, &dina, id).await["status"], "confirmed");
}

#[laravel::test(app = common::create)]
#[ignore = "the agent exercise: exercise/check runs it"]
async fn types_current(app: Application) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/extensions/_types/main/orders.d.ts");
    let types = std::fs::read_to_string(path).expect("orders.d.ts");
    let line = |start: &str| {
        types
            .lines()
            .find(|line| line.trim_start().starts_with(start))
            .unwrap_or_else(|| panic!("orders.d.ts has a line `{start}`"))
            .to_owned()
    };
    let status = line("readonly \"status\":");
    assert!(
        status.contains("\"on_hold\""),
        "the generated status names on_hold: {status}"
    );
    for name in ["RowAction", "DetailAction"] {
        let actions = line(&format!("export type {name} ="));
        assert!(
            actions.contains("\"hold\"") && actions.contains("\"release\""),
            "the generated {name} names hold and release: {actions}"
        );
    }

    let run = app
        .command("backroom:extension --types orders --panel main --check --dir extensions")
        .await;
    assert_eq!(run.exit_code(), 0, "orders.d.ts is current:\n{}", run.output());
}
