//! The requester's notice says why stale work didn't run: records that changed keep their
//! sentence, and an action that changed or work requested before an upgrade say so instead.

use laravel::db::col;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::m48_fixtures::*;

/// The title of the latest notice whose `column` is `id`.
async fn title(app: &Application, column: &'static str, id: &str) -> String {
    let id = id.to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_notifications")
            .filter(col(column).eq(id))
            .order_by(col("id").desc())
            .pluck::<String>("title")
            .await
    })
    .await
    .expect("read")
    .into_iter()
    .next()
    .expect("a notice")
}

#[laravel::test]
async fn a_stale_approvals_notice_says_why() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 3).await;
    let worker = worker(&deploys.before).await;
    let missing = pending(&deploys.before, &worker, "ship", &ids[..1], json!({})).await;
    let changed = pending(&deploys.before, &worker, "sweep", &ids[1..2], json!({})).await;
    let modified = pending(&deploys.before, &worker, "ship", &ids[2..], json!({})).await;
    execute(
        &deploys.before,
        format!("UPDATE backroom_approvals SET contract_json = NULL WHERE id = '{missing}'"),
    )
    .await;
    execute(
        &deploys.before,
        format!("UPDATE m48_parcels SET name = 'moved' WHERE id = {}", ids[2]),
    )
    .await;
    let after = deploys.deploy(Source::Parcels, Variant::Destructive).await;
    let admin = admin(after).await;
    for (approval, code) in [
        (&missing, "contract_missing"),
        (&changed, "contract_changed"),
        (&modified, "target_modified"),
    ] {
        let reply = approve(after, &admin, approval).await;
        assert_eq!(reply.status(), 409, "{}", reply.json());
        let stored = stored_approval(after, approval).await;
        assert_eq!(stored.decision_reason.as_deref(), Some(code));
    }
    assert_eq!(
        title(after, "approval_id", &missing).await,
        "Ship on Parcels wasn't run: it was requested before an upgrade"
    );
    assert_eq!(
        title(after, "approval_id", &changed).await,
        "Sweep on Parcels wasn't run: the action changed since it was requested"
    );
    assert_eq!(
        title(after, "approval_id", &modified).await,
        "Ship on Parcels wasn't run: its records changed"
    );
    deploys.drop().await;
}

#[laravel::test]
async fn a_stale_runs_notice_says_why() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 3).await;
    let worker = worker(&deploys.before).await;
    let admin_before = admin(&deploys.before).await;
    let missing = queued(&deploys.before, &worker, "pack", &ids[..1]).await;
    let approval = pending(&deploys.before, &worker, "sweep", &ids[1..2], json!({})).await;
    let moved = approved_run(&deploys.before, &admin_before, &approval).await;
    let changed = queued(&deploys.before, &worker, "pack", &ids[2..]).await;
    execute(
        &deploys.before,
        format!("UPDATE backroom_runs SET contract_json = NULL WHERE id = '{missing}'"),
    )
    .await;
    execute(
        &deploys.before,
        format!("UPDATE m48_parcels SET name = 'moved' WHERE id = {}", ids[1]),
    )
    .await;
    let after = deploys.deploy(Source::Parcels, Variant::Single).await;
    for run in [&missing, &moved, &changed] {
        deliver(after, run).await;
    }
    for (run, code) in [
        (&missing, "contract_missing"),
        (&moved, "stale"),
        (&changed, "contract_changed"),
    ] {
        assert_eq!(error_code(&stored_run(after, run).await), code, "{run}");
    }
    assert_eq!(
        title(after, "run_id", &missing).await,
        "Pack didn't run: it was requested before an upgrade"
    );
    assert_eq!(
        title(after, "run_id", &changed).await,
        "Pack didn't run: the action changed since it was requested"
    );
    assert_eq!(
        title(after, "run_id", &moved).await,
        "Sweep didn't run: its records changed"
    );
    deploys.drop().await;
}
