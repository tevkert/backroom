//! `Acting::upload` goes through `files::ingest` (the same
//! ledger row as the route), and inside an application transaction it is `409`, first, leaving
//! no row and no object once the outer transaction rolls back.

use std::sync::{Arc, Mutex};

use backroom::testing::{FilePoint, RaceWork, at_file_point, upload_probe};
use backroom::{Actor, BackroomError};
use base64::Engine as _;
use laravel::testing::prelude::*;
use serde_json::json;
use tokio::sync::Notify;

use crate::common;
use crate::m17_files_fixtures::{self as fx, png};

fn admin() -> Actor {
    Actor::human("user:1").roles(["admin"])
}

#[laravel::test(app = fx::app)]
async fn acting_upload_ingests_like_the_route(app: Application) {
    let disk = fx::fake_local(&app).await;
    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            panel
                .acting_as(admin())
                .upload("products", "image", "Mug.png", png(300))
                .await
        })
        .await
        .expect("uploaded");
    assert!(receipt.upload.starts_with("upl_"));
    assert_eq!(
        (receipt.name.as_str(), receipt.content_type.as_str(), receipt.size),
        ("Mug.png", "image/png", 300)
    );
    let rows = fx::ledger(&app).await;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].0.as_str(), rows[0].1.as_str()), ("ready", "local"));
    assert!(rows[0].3.starts_with("backroom/products/"), "{}", rows[0].3);
    disk.assert_exists(&rows[0].3).await;
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded' AND outcome = 'ok'"
        )
        .await,
        1
    );

    // It authorizes as the route does.
    let refused = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            panel
                .acting_as(admin())
                .upload("products", "nope", "a.png", png(10))
                .await
        })
        .await;
    assert_eq!(refused.unwrap_err().status(), 422);
}

/// One `Admission` for every surface. With the agent's slot held by an HTTP
/// upload (paused at `FilePoint::AfterBytes`), MCP `uploads_create` and `Acting::upload` are
/// `429` at once, and no temporary file is created.
#[laravel::test(app = fx::app)]
async fn one_admission_holds_for_every_surface(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let minted = app
        .scope(async || backroom::panel().await?.mint(common::admin_agent("bot").await).await)
        .await
        .expect("minted");
    let (agent, bot) = (minted.secret.expose().to_owned(), minted.acting);
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (reached2, release2) = (Arc::clone(&reached), Arc::clone(&release));
    let hold: RaceWork = Arc::new(move || {
        let (reached, release) = (Arc::clone(&reached2), Arc::clone(&release2));
        Box::pin(async move {
            reached.notify_one();
            release.notified().await;
        })
    });
    let first = at_file_point(
        FilePoint::AfterBytes,
        hold,
        fx::post(&app, &agent, fx::upload_form("products", "sheet", "a.pdf", &fx::pdf())),
    );
    let others = async {
        reached.notified().await;
        let data = base64::engine::general_purpose::STANDARD.encode(png(64));
        let ((mcp, acting), probe) = upload_probe(0, None, async {
            let mcp = common::mcp_call(
                &app,
                &agent,
                "uploads_create",
                json!({ "resource": "products", "field": "image", "file": { "name": "b.png", "data": data } }),
            )
            .await;
            let acting = app
                .scope(async || bot.upload("products", "image", "c.png", png(64)).await)
                .await;
            (mcp, acting)
        })
        .await;
        release.notify_one();
        (mcp, acting, probe)
    };
    let (first, (mcp, acting, probe)) = tokio::join!(first, others);
    first.assert_status(201);
    assert_eq!(mcp["error"]["code"], "rate_limited", "{mcp}");
    assert_eq!(acting.unwrap_err().status(), 429);
    assert_eq!(probe.temp_files(), 0);
    assert_eq!(fx::ledger(&app).await.len(), 1);
}

#[laravel::test(app = fx::app)]
async fn acting_upload_inside_a_transaction_is_409_and_leaves_nothing(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let inside = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.acting_as(admin());
            let slot: Arc<Mutex<Option<backroom::Result<backroom::files::UploadReceipt>>>> = Arc::default();
            let kept = Arc::clone(&slot);
            let rolled_back = laravel::db::transaction(async move |_| {
                let outcome = Box::pin(acting.upload("products", "image", "a.png", png(64))).await;
                *kept.lock().unwrap() = Some(outcome);
                Err::<(), _>(laravel::Error::msg("roll the outer transaction back"))
            })
            .await;
            assert!(rolled_back.is_err());
            let inside = slot.lock().unwrap().take().expect("ran inside");
            Ok::<_, BackroomError>(inside)
        })
        .await
        .expect("scoped");
    match inside {
        Err(BackroomError::Conflict(message)) => {
            assert_eq!(message, "Uploads can't run inside a database transaction.");
        }
        other => panic!("expected a 409, got {other:?}"),
    }
    assert!(fx::ledger(&app).await.is_empty(), "no ledger row");
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await,
        0,
        "refused before any authorization"
    );
}
