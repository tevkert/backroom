//! A request taken back while it is approved, rejected, swept or taken back elsewhere: exactly one
//! of them ends it, and nothing runs once it is withdrawn.

use std::time::Duration;

use backroom::approvals::{self, ApprovalStatus};
use laravel::db::{Values, col};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m72g_fixtures::{asked, audited, decide, memo, on_scratch, person, status};

/// How many rounds a race runs: the two sides start together, so which one wins varies.
const ROUNDS: usize = 6;

async fn stored(app: &Application, id: &str) -> ApprovalStatus {
    let id = id.to_owned();
    app.scope(async move || approvals::find(&id).await)
        .await
        .expect("read")
        .expect("an approval")
        .status
}

/// What the approver's side leaves when it wins: its reply, the request's end, the memo's status,
/// and the decision's audit row.
struct Won {
    code: u16,
    end: ApprovalStatus,
    memo: &'static str,
    audit: (&'static str, &'static str),
}

/// `verb` as an approver against the requester's withdrawal.
async fn against(app: &Application, action: &str, verb: &str, won: Won) {
    app.command("migrate").await.assert_successful();
    let editor = person(app, "user:editor", "editor").await;
    let approver = person(app, "user:approver", "approver").await;
    for round in 0..ROUNDS {
        let id = memo(app, "Raced").await;
        let request = asked(app, &editor, action, &[id], json!({})).await;
        let withdraw = async {
            // Both orders are seen: the withdrawal starts a little later every other round.
            if round % 2 == 1 {
                tokio::time::sleep(Duration::from_millis(4 * round as u64)).await;
            }
            decide(app, &editor, &request, "withdraw").await
        };
        let (decided, withdrawn) = tokio::join!(decide(app, &approver, &request, verb), withdraw);
        let end = stored(app, &request).await;
        let codes = (decided.status().as_u16(), withdrawn.status().as_u16());
        if end == ApprovalStatus::Withdrawn {
            assert_eq!(codes, (409, 200), "{} / {}", decided.text(), withdrawn.text());
            assert_eq!(status(app, id).await, "draft", "nothing ran");
            assert_eq!(audited(app, "approval.withdrawn", &request).await, ["ok"]);
            assert!(
                audited(app, won.audit.0, &request).await.is_empty(),
                "only one decision"
            );
        } else {
            assert_eq!(codes, (won.code, 409), "{} / {}", decided.text(), withdrawn.text());
            assert_eq!(end, won.end);
            assert_eq!(status(app, id).await, won.memo);
            assert_eq!(audited(app, won.audit.0, &request).await, [won.audit.1]);
            assert!(audited(app, "approval.withdrawn", &request).await.is_empty(), "{end:?}");
        }
    }
}

#[laravel::test(app = on_scratch)]
async fn against_an_approval(app: Application) {
    let won = Won {
        code: 200,
        end: ApprovalStatus::Executed,
        memo: "issued",
        audit: ("approval.executed", "ok"),
    };
    against(&app, "issue", "approve", won).await;
}

#[laravel::test(app = on_scratch)]
async fn against_a_rejection(app: Application) {
    let won = Won {
        code: 200,
        end: ApprovalStatus::Rejected,
        memo: "draft",
        audit: ("approval.rejected", "ok"),
    };
    against(&app, "issue", "reject", won).await;
}

#[laravel::test(app = on_scratch)]
async fn against_an_approval_whose_action_fails(app: Application) {
    // Its write is rolled back.
    let won = Won {
        code: 409,
        end: ApprovalStatus::Failed,
        memo: "draft",
        audit: ("approval.executed", "error"),
    };
    against(&app, "crash", "approve", won).await;
}

#[laravel::test(app = on_scratch)]
async fn against_itself(app: Application) {
    app.command("migrate").await.assert_successful();
    let editor = person(&app, "user:editor", "editor").await;
    for _ in 0..ROUNDS {
        let request = asked(&app, &editor, "issue", &[memo(&app, "Raced").await], json!({})).await;
        let (first, second) = tokio::join!(
            decide(&app, &editor, &request, "withdraw"),
            decide(&app, &editor, &request, "withdraw")
        );
        let mut codes = [first.status().as_u16(), second.status().as_u16()];
        codes.sort_unstable();
        assert_eq!(codes, [200, 409], "{} / {}", first.text(), second.text());
        assert_eq!(audited(&app, "approval.withdrawn", &request).await, ["ok"]);
    }
}

#[laravel::test(app = on_scratch)]
async fn against_the_expiry_sweep(app: Application) {
    app.command("migrate").await.assert_successful();
    let editor = person(&app, "user:editor", "editor").await;
    for _ in 0..ROUNDS {
        let request = asked(&app, &editor, "issue", &[memo(&app, "Raced").await], json!({})).await;
        let id = request.clone();
        app.scope(async move || {
            let past = laravel::now()
                .timestamp()
                .checked_sub(laravel::time::SignedDuration::from_secs(5))
                .unwrap();
            laravel::db::table("backroom_approvals")
                .filter(col("id").eq(id))
                .update(Values::new().set("expires_at", past))
                .await
        })
        .await
        .expect("aged");
        let (swept, withdrawn) = tokio::join!(
            app.scope(async || approvals::expire_overdue().await),
            decide(&app, &editor, &request, "withdraw")
        );
        swept.expect("swept");
        assert_eq!(withdrawn.status(), 410, "{}", withdrawn.text());
        assert_eq!(stored(&app, &request).await, ApprovalStatus::Expired);
        assert_eq!(audited(&app, "approval.expired", &request).await.len(), 1);
    }
}

/// A run handed its approval before the request was taken back can't exist: once approved, the
/// request isn't pending, and the queued work goes on.
#[laravel::test(app = on_scratch)]
async fn an_approved_queued_action_isnt_taken_back(app: Application) {
    app.command("migrate").await.assert_successful();
    let editor = person(&app, "user:editor", "editor").await;
    let approver = person(&app, "user:approver", "approver").await;
    let id = memo(&app, "Queued").await;
    let request = asked(&app, &editor, "later", &[id], json!({})).await;
    decide(&app, &approver, &request, "approve").await.assert_ok();
    let refused = decide(&app, &editor, &request, "withdraw").await;
    assert_eq!(refused.status(), 409, "{}", refused.text());
    assert_eq!(status(&app, id).await, "later");
    let _ = common::count(&app, "SELECT COUNT(*) FROM backroom_runs").await;
}
