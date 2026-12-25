//! Actions are targeted, so a request must name at least one record.

use crate::common;

use crate::common::token;
use backroom::ActorKind;
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn an_action_request_without_targets_is_rejected(app: Application) {
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let response = app
        .post("/api/admin/v2/resources/articles/actions/publish")
        .token(&admin)
        .json(json!({ "target_ids": [], "input": {} }))
        .await;
    response.assert_status(422);
    assert!(
        response.json()["error"]["fields"]["target_ids"].is_array(),
        "{}",
        response.text()
    );
    assert_eq!(common::count(&app, "select count(*) from backroom_approvals").await, 0);
}
