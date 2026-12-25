//! The ops assistant: an agent with the dispatcher's role. It writes an order's notes, is refused
//! the status and the quantity by name, and asks for a dispatch that Sam approves; Ada reads every
//! decision in the audit trail. The same exercise through MCP and through the token API.

use laravel::testing::prelude::*;
use order_ops::models::Status;
use serde_json::{Value, json};

use crate::common::{self, API, Person};

/// One surface the agent works through.
#[derive(Clone, Copy, Debug)]
enum Surface {
    Mcp,
    Http,
}

/// What a write or run came to: its status (`200`, `202`, `403`, …) and its reply.
async fn update(app: &Application, raw: &str, surface: Surface, id: i64, values: Value) -> (u16, Value) {
    match surface {
        Surface::Mcp => {
            let mut arguments = values;
            arguments["id"] = json!(id.to_string());
            let reply = common::mcp(app, raw, "orders_update", arguments).await;
            let content = reply["structuredContent"].clone();
            let status = if reply["isError"] == true {
                match content["error"]["code"].as_str() {
                    Some("forbidden") => 403,
                    _ => 422,
                }
            } else {
                200
            };
            (status, content)
        }
        Surface::Http => {
            let response = app
                .patch(format!("{API}/resources/orders/records/{id}"))
                .token(raw)
                .json(values)
                .await;
            (response.status().as_u16(), response.json())
        }
    }
}

async fn dispatch(app: &Application, raw: &str, surface: Surface, id: i64) -> Value {
    match surface {
        Surface::Mcp => {
            let reply = common::mcp(
                app,
                raw,
                "orders_action_dispatch",
                json!({ "target_ids": [id.to_string()] }),
            )
            .await;
            reply["structuredContent"].clone()
        }
        Surface::Http => {
            let response = app
                .post(format!("{API}/resources/orders/actions/dispatch"))
                .token(raw)
                .json(json!({ "target_ids": [id.to_string()] }))
                .await;
            assert_eq!(response.status(), 202, "{}", response.text());
            response.json()
        }
    }
}

#[laravel::test(app = common::create)]
async fn the_agent_is_offered_the_note_and_dispatch(app: Application) {
    let agent = common::assistant(&app).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(names.contains(&"orders_action_dispatch"), "{names:?}");
    let update = tools
        .iter()
        .find(|tool| tool["name"] == "orders_update")
        .expect("orders_update");
    let properties = update["inputSchema"]["properties"].as_object().expect("properties");
    assert!(properties.contains_key("notes"), "{update}");
    for refused in ["status", "quantity"] {
        assert!(!properties.contains_key(refused), "{update}");
    }
}

async fn exercise(app: &Application, surface: Surface) {
    let agent = common::assistant(app).await;
    let sam = Person::sign_in(app, "sam@example.com").await;
    let ada = Person::sign_in(app, "ada@example.com").await;
    let order = common::order(app, "OP-1007").await;

    let (status, reply) = update(app, &agent, surface, order.id, json!({ "notes": "Dock 4 after 14:00" })).await;
    assert_eq!(status, 200, "{surface:?}: {reply}");
    for (field, value, label) in [
        ("status", json!("dispatched"), "Status"),
        ("quantity", json!(5), "Quantity"),
    ] {
        let (status, reply) = update(app, &agent, surface, order.id, json!({ field: value })).await;
        assert_eq!(status, 403, "{surface:?} {field}: {reply}");
        assert_eq!(
            reply["error"]["message"],
            format!("You can't change {label}."),
            "{surface:?}: {reply}"
        );
        assert!(reply["error"]["fields"].get(field).is_some(), "{surface:?}: {reply}");
    }
    let asked = dispatch(app, &agent, surface, order.id).await;
    assert_eq!(asked["status"], "pending_approval", "{surface:?}: {asked}");
    assert_eq!(common::order(app, "OP-1007").await.status, Status::Confirmed);

    let id = asked["approval_id"].as_str().expect("an approval");
    let approved = sam.post(app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let after = common::order(app, "OP-1007").await;
    assert_eq!(after.status, Status::Dispatched);
    assert_eq!(after.notes.as_deref(), Some("Dock 4 after 14:00"));

    // Ada's audit trail of the order: the note, the two refusals (each naming its field), the
    // request, and the run Sam's approval executed.
    let trail = ada
        .get(app, &format!("/audit?resource=orders&subject={}", order.id))
        .await
        .assert_ok()
        .json();
    let entries = trail["data"].as_array().expect("entries").clone();
    let agents: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["actor_id"] == "agent:ops-assistant")
        .collect();
    let has = |event: &str, outcome: &str| {
        agents
            .iter()
            .any(|entry| entry["event"].as_str().is_some_and(|e| e.starts_with(event)) && entry["outcome"] == outcome)
    };
    assert!(has("resource.updated", "ok"), "{surface:?}: {trail}");
    for field in ["status", "quantity"] {
        assert!(
            agents.iter().any(|entry| entry["outcome"] == "denied"
                && entry["after"]["fields"]
                    .as_array()
                    .is_some_and(|fields| fields.contains(&json!(field)))),
            "{surface:?}: a refusal naming {field}: {trail}"
        );
    }
    assert!(has("approval.requested", "pending_approval"), "{surface:?}: {trail}");
    // The run: Sam's approval executed the agent's request.
    let sam_id = format!("user:{}", sam.user.id);
    assert!(
        entries.iter().any(|entry| entry["event"] == "approval.executed"
            && entry["action_name"] == "dispatch"
            && entry["outcome"] == "ok"
            && entry["requested_by_id"] == "agent:ops-assistant"
            && entry["approved_by_id"] == sam_id.as_str()),
        "{surface:?}: the agent's dispatch, approved by Sam and run: {trail}"
    );
}

#[laravel::test(app = common::create)]
async fn the_agent_through_mcp(app: Application) {
    exercise(&app, Surface::Mcp).await;
}

#[laravel::test(app = common::create)]
async fn the_agent_through_the_token_api(app: Application) {
    exercise(&app, Surface::Http).await;
}
