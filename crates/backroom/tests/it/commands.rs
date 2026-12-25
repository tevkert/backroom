//! Artisan commands: token minting/revocation and pruning.

use crate::common;

use crate::common::{article, count};
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn tokens_are_minted_and_revoked_from_the_console(app: Application) {
    let minted = app
        .command("backroom:token agent:bot --kind agent --role moderator --expires-in-days 7")
        .await;
    minted.assert_successful().assert_output_contains("bkrm_");
    app.assert_database_has(
        "backroom_tokens",
        json!({ "actor_id": "agent:bot", "actor_kind": "agent", "roles": "[\"moderator\"]" }),
    )
    .await;

    app.command("backroom:token agent:bot --expires-in-days 0")
        .await
        .assert_failed();
    app.command("backroom:token agent:bot --kind robot")
        .await
        .assert_failed();

    let id: String = app
        .scope(async || laravel::db::table("backroom_tokens").value("id").await)
        .await
        .expect("query")
        .expect("token");
    app.command(&format!("backroom:token-revoke {id}"))
        .await
        .assert_successful();
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE revoked_at IS NOT NULL"
        )
        .await,
        1
    );
    app.command(&format!("backroom:token-revoke {id}"))
        .await
        .assert_successful();

    // One row per change, written by the console.
    for event in ["token.minted", "token.revoked"] {
        app.assert_database_has(
            "backroom_audit_logs",
            json!({ "event": event, "actor_id": "console", "actor_kind": "service", "surface": "cli", "record_id": id }),
        )
        .await;
    }
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await, 2);
}

#[laravel::test(app = common::create)]
async fn prune_expires_overdue_approvals_and_drops_old_history(app: Application) {
    let draft = article(&app, "Draft", "draft").await;
    let admin = common::token(&app, "user:1", backroom::ActorKind::Human, &["admin"]).await;
    app.patch(format!("/api/admin/v2/resources/articles/records/{}", draft.id))
        .token(&admin)
        .json(json!({ "title": "Audited" }))
        .await
        .assert_ok();
    app.scope(async || {
        let long_ago: laravel::time::Timestamp = "2000-01-01T00:00:00Z".parse().expect("timestamp");
        laravel::db::table("backroom_approvals")
            .insert(
                laravel::db::Values::new()
                    .set("id", "a1".to_owned())
                    .set("idempotency_key", "k".to_owned())
                    .set("request_hash", "h".to_owned())
                    .set("resource_slug", "articles".to_owned())
                    .set("action_name", "publish".to_owned())
                    .set("side_effect", "mutating".to_owned())
                    .set("target_ids", serde_json::json!([]))
                    .set("target_etag", "e".to_owned())
                    .set("input", serde_json::json!({}))
                    .set("approver_roles", serde_json::json!(["admin"]))
                    .set("status", "pending".to_owned())
                    .set("requested_by_id", "agent:x".to_owned())
                    .set("requested_by_kind", "agent".to_owned())
                    .set("requested_roles", serde_json::json!([]))
                    .set("expires_at", long_ago)
                    .set("created_at", long_ago),
            )
            .await
    })
    .await
    .expect("seeded");

    app.command("backroom:prune --days 30").await.assert_successful();
    // Decided approvals are pruned by when they were decided: expired just now, kept.
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_approvals WHERE id = 'a1' AND status = 'expired'"
        )
        .await,
        1
    );
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await,
        2,
        "the update and the expiry"
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'approval.expired' AND outcome = 'expired'"
        )
        .await,
        1
    );
    app.command("backroom:prune --days 0").await.assert_failed();
}

#[laravel::test(app = common::create)]
async fn the_reference_answers_from_the_console(app: Application) {
    app.command("backroom:docs DashboardBuilder")
        .await
        .assert_successful()
        .assert_output_contains("pub const fn columns(self, columns: u8) -> Self")
        .assert_output_contains("### `DashboardBuilder`");
    app.command("backroom:docs")
        .await
        .assert_successful()
        .assert_output_contains("BackroomPanel, ");
    app.command("backroom:docs Sprocket").await.assert_failed();
}
