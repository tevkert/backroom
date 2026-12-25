//! Status moves only through the three declared actions: confirm, dispatch (approved by a
//! supervisor) and cancel. An approval whose order moved meanwhile ends stale, and two moves of
//! the same order can't both apply.

use backroom::approvals::{Approval, ApprovalStatus};
use backroom::audit::{AuditLog, Outcome};
use backroom::{AccessMode, Token};
use laravel::testing::prelude::*;
use order_ops::models::Status;
use serde_json::{Value, json};

use crate::common::{self, API, Person};

/// Runs `action` on order `number` as `person`.
async fn run(app: &Application, person: &Person, action: &str, number: &str) -> (u16, Value) {
    let order = common::order(app, number).await;
    let response = person
        .post(
            app,
            &format!("/resources/orders/actions/{action}"),
            json!({ "target_ids": [order.id.to_string()] }),
        )
        .await;
    (response.status().as_u16(), response.json())
}

async fn approval(app: &Application, id: &str) -> Approval {
    let id = id.to_owned();
    app.scope(async move || Approval::query().filter(Approval::id.eq(id)).first().await)
        .await
        .expect("query")
        .expect("the approval")
}

/// How many completed `action` runs the audit log holds.
async fn runs(app: &Application, action: &'static str) -> usize {
    app.scope(async move || AuditLog::query().filter(AuditLog::action_name.eq(action)).get().await)
        .await
        .expect("audit")
        .into_iter()
        .filter(|entry| entry.outcome == Outcome::Ok)
        .count()
}

#[laravel::test(app = common::create)]
async fn confirm_moves_only_a_pending_order(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let (status, reply) = run(&app, &dina, "confirm", "OP-1003").await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["status"], "completed", "{reply}");
    assert_eq!(common::order(&app, "OP-1003").await.status, Status::Confirmed);

    let (status, reply) = run(&app, &dina, "confirm", "OP-1004").await;
    assert_ne!(status, 200, "{reply}");
    assert!(reply.to_string().contains("Not while Status is Confirmed."), "{reply}");
    assert_eq!(common::order(&app, "OP-1004").await.status, Status::Confirmed);
    let (_, reply) = run(&app, &dina, "dispatch", "OP-1001").await;
    assert!(reply.to_string().contains("Not while Status is Pending."), "{reply}");
    let (_, reply) = run(&app, &dina, "cancel", "OP-1011").await;
    assert!(reply.to_string().contains("Not while Status is Dispatched."), "{reply}");
}

#[laravel::test(app = common::create)]
async fn dispatch_waits_for_a_supervisor_and_runs_once_sam_approves(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let ada = Person::sign_in(&app, "ada@example.com").await;
    let sam = Person::sign_in(&app, "sam@example.com").await;
    let agent = common::assistant(&app).await;

    let mut requests = Vec::new();
    for (person, number) in [(&dina, "OP-1004"), (&ada, "OP-1005")] {
        let (status, reply) = run(&app, person, "dispatch", number).await;
        assert_eq!(status, 202, "{reply}");
        assert_eq!(reply["status"], "pending_approval", "{reply}");
        assert_eq!(reply["approver_roles"], json!(["supervisor"]), "{reply}");
        assert_eq!(common::order(&app, number).await.status, Status::Confirmed);
        requests.push((reply["approval_id"].as_str().expect("an approval").to_owned(), number));
    }
    let order = common::order(&app, "OP-1007").await;
    let asked = app
        .post(format!("{API}/resources/orders/actions/dispatch"))
        .token(&agent)
        .json(json!({ "target_ids": [order.id.to_string()] }))
        .await;
    assert_eq!(asked.status(), 202, "{}", asked.text());
    assert_eq!(asked.json()["status"], "pending_approval");
    requests.push((
        asked.json()["approval_id"].as_str().expect("an approval").to_owned(),
        "OP-1007",
    ));

    // Neither the requester nor an admin approves it: it needs a supervisor.
    let (id, number) = &requests[0];
    for person in [&dina, &ada] {
        let refused = person.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
        assert_eq!(refused.status(), 403, "{}", refused.text());
    }
    assert_eq!(common::order(&app, number).await.status, Status::Confirmed);

    for (id, number) in &requests {
        let approved = sam
            .post(
                &app,
                &format!("/approvals/{id}/approve"),
                json!({ "reason": "Truck's here." }),
            )
            .await;
        assert_eq!(approved.status(), 200, "{}", approved.text());
        assert_eq!(approved.json()["data"]["status"], "executed", "{}", approved.text());
        assert_eq!(common::order(&app, number).await.status, Status::Dispatched, "{number}");
        let decided = approval(&app, id).await;
        assert_eq!(
            decided.approved_by_id.as_deref(),
            Some(format!("user:{}", sam.user.id).as_str())
        );
    }
}

#[laravel::test(app = common::create)]
async fn dispatch_requested_under_a_different_destination_is_stale(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let sam = Person::sign_in(&app, "sam@example.com").await;
    let (_, reply) = run(&app, &dina, "dispatch", "OP-1005").await;
    let id = reply["approval_id"].as_str().expect("an approval").to_owned();
    // Model an outstanding request from the previous deployment, preserving every
    // other part of the stored contract and the actual approval and its target.
    let pending = approval(&app, &id).await;
    let mut previous: Value = serde_json::from_str(&pending.contract_json.unwrap()).unwrap();
    assert_eq!(previous["transition"]["to"]["value"], "dispatched");
    previous["transition"]["to"]["value"] = json!("cancelled");
    app.scope(async move || {
        Approval::query()
            .filter(Approval::id.eq(pending.id))
            .update()
            .contract_json(Some(previous.to_string()))
            .await
    })
    .await
    .unwrap();
    let response = sam.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(response.status(), 409, "{}", response.text());
    assert!(response.text().contains("contract_changed"), "{}", response.text());
    assert_eq!(approval(&app, &id).await.status, ApprovalStatus::Stale);
    assert_eq!(common::order(&app, "OP-1005").await.status, Status::Confirmed);
}

#[laravel::test(app = common::create)]
async fn approving_a_dispatch_whose_order_was_cancelled_ends_it_stale(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let sam = Person::sign_in(&app, "sam@example.com").await;
    let (_, reply) = run(&app, &dina, "dispatch", "OP-1005").await;
    let id = reply["approval_id"].as_str().expect("an approval").to_owned();
    let (status, reply) = run(&app, &sam, "cancel", "OP-1005").await;
    assert_eq!(status, 200, "{reply}");
    let dispatched = runs(&app, "dispatch").await;

    let approved = sam.post(&app, &format!("/approvals/{id}/approve"), json!({})).await;
    assert_eq!(approved.status(), 409, "{}", approved.text());
    assert!(
        approved.json()["error"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("target_modified: ")),
        "{}",
        approved.text()
    );
    assert_eq!(approval(&app, &id).await.status, ApprovalStatus::Stale);
    assert_eq!(common::order(&app, "OP-1005").await.status, Status::Cancelled);
    assert_eq!(runs(&app, "dispatch").await, dispatched, "no dispatch ran");
}

#[laravel::test(app = common::create)]
async fn the_agents_cancel_waits_for_the_person_it_acts_for(app: Application) {
    let dina = common::user(&app, "dina@example.com").await.id;
    let agent = common::mint(
        &app,
        Token::delegated(dina, "helper")
            .role("dispatcher")
            .mode(AccessMode::Standard),
    )
    .await;
    let order = common::order(&app, "OP-1009").await;
    let asked = app
        .post(format!("{API}/resources/orders/actions/cancel"))
        .token(&agent)
        .json(json!({ "target_ids": [order.id.to_string()] }))
        .await;
    assert_eq!(asked.status(), 202, "{}", asked.text());
    assert_eq!(asked.json()["status"], "pending_approval");
    assert_eq!(
        asked.json()["confirm_by"],
        json!(format!("user:{dina}")),
        "{}",
        asked.text()
    );
    assert_eq!(asked.json()["approver_roles"], json!([]), "{}", asked.text());
    assert_eq!(common::order(&app, "OP-1009").await.status, Status::Pending);
}

#[laravel::test(app = common::create)]
async fn a_transition_from_a_status_the_order_left_changes_nothing(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let order = common::order(&app, "OP-1003").await;
    let key = order.id;
    let (status, reply) = backroom::testing::before_transition_guard(
        move || async move {
            laravel::db::table("orders")
                .filter(laravel::db::col("id").eq(key))
                .update(laravel::db::values! {status: "cancelled"})
                .await
                .unwrap();
        },
        run(&app, &dina, "confirm", "OP-1003"),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["result"], json!({"updated":0,"total":1,"status":"cancelled"}));
    assert!(
        reply.to_string().contains("Already moved: Status is now Cancelled."),
        "{reply}"
    );
    let after = common::order(&app, "OP-1003").await;
    assert_eq!(after.status, Status::Cancelled);
    assert_eq!(after.updated_at, order.updated_at, "the row wasn't written");
}

#[laravel::test(app = common::create)]
async fn a_dry_run_or_a_run_against_an_old_version_is_stale(app: Application) {
    let dina = Person::sign_in(&app, "dina@example.com").await;
    let order = common::order(&app, "OP-1003").await;
    let id = order.id.to_string();
    for path in [
        "/resources/orders/actions/confirm/dry-run",
        "/resources/orders/actions/confirm",
    ] {
        let response = dina
            .post(
                &app,
                path,
                json!({ "target_ids": [id], "expected_versions": { id.clone(): "not-the-version" } }),
            )
            .await;
        assert_eq!(response.status(), 409, "{path}: {}", response.text());
        assert_eq!(
            response.json()["error"]["code"],
            "stale_context",
            "{path}: {}",
            response.text()
        );
    }
    assert_eq!(common::order(&app, "OP-1003").await.status, Status::Pending);
}

#[laravel::test(app = common::create)]
async fn the_board_previews_and_confirms_the_same_version(app: Application) {
    let ada = Person::sign_in(&app, "ada@example.com").await;
    let order = common::order(&app, "OP-1003").await;
    let id = order.id.to_string();
    let page = ada.get(&app, crate::replies::BOARD).await.assert_ok().json();
    let version = page["versions"][&id].as_str().expect("board version");
    let body = json!({"target_ids":[id], "expected_versions":{id.clone():version}});
    let mut preview = ada
        .post(&app, "/resources/orders/actions/confirm/dry-run", body.clone())
        .await
        .assert_ok()
        .json();
    assert_eq!(common::order(&app, "OP-1003").await.status, Status::Pending);
    assert_eq!(preview["changes"][0]["id"], id);
    preview["changes"][0]["id"] = json!("1");
    crate::golden::check("confirm-preview.json", &crate::golden::mask("orders", preview));
    let moved = ada
        .post(&app, "/resources/orders/actions/confirm", body)
        .await
        .assert_ok()
        .json();
    assert_eq!(moved["result"]["updated"], 1);
    assert_eq!(common::order(&app, "OP-1003").await.status, Status::Confirmed);
}
