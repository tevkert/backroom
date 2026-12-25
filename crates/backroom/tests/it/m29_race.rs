//! A same-key retry while the first request still holds its token. It runs on all
//! three databases, each request on its own connection (`common::scratch()`).

use std::sync::{Arc, Mutex};

use backroom::approvals::ActionRequest;
use backroom::{ActionOutcome, BackroomError, BackroomResult, Token};
use laravel::testing::prelude::*;
use serde_json::json;

use crate::common;
use crate::m29_fixtures::{self as fx, API, GATE, token_for, wire};

async fn race_app() -> Application {
    let app = common::configure_scratch(fx::panel(|u| u)).create();
    app.command("migrate").await.assert_successful();
    app
}

#[laravel::test]
async fn a_same_key_retry_in_flight_is_a_conflict_not_a_lost_upload() {
    let app = race_app().await;
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import_held.file", "prices.csv", b"a,b\n").await;
    let body = json!({ "input": { "file": wire(&token) }, "idempotency_key": "held-1" });
    let path = format!("{API}/resources/items/actions/import_held");

    let entered = GATE.entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    let first = tokio::spawn({
        let (app, clerk, path, body) = (app.clone(), clerk.clone(), path.clone(), body.clone());
        async move {
            let response = app.post(&path).token(&clerk).json(body).await;
            (response.status().as_u16(), response.json())
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), entered.as_mut())
        .await
        .expect("the first body started");

    // The retry, while the first holds the key and the token: PostgreSQL and MySQL wait on the
    // key's row, SQLite on its one writer. The first is let go while the retry waits.
    let second = tokio::spawn({
        let (app, clerk, path, body) = (app.clone(), clerk.clone(), path.clone(), body.clone());
        async move {
            let response = app.post(&path).token(&clerk).json(body).await;
            (response.status().as_u16(), response.json())
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    GATE.release.notify_one();
    let (status, reply) = first.await.expect("joined");
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = second.await.expect("joined");
    // Never a lost upload: the key's answer (it already ran, or is still running), or SQLite's
    // `busy` when its writer stayed taken past the busy timeout. The client retries the same.
    let code = reply["error"]["code"].as_str().unwrap_or_default().to_owned();
    assert!(
        matches!(
            (status, code.as_str()),
            (409, "already_ran" | "in_progress") | (503, "busy")
        ),
        "{status}: {reply}"
    );
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
}

/// Review (N, A m-4): two copies of a keyed approval request with the same token. The second
/// copy runs to its end at the first copy's claim point, so the first finds its token consumed:
/// it answers the second's approval, never `422 upload_lost`.
#[laravel::test]
async fn a_keyed_approval_request_whose_token_the_winner_took_replays() {
    let app = race_app().await;
    fx::fake_local(&app).await;
    let (first, second) = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let bot = panel.mint(Token::agent("clerk").role("clerk")).await?.acting;
            let receipt = bot
                .upload("items", "@import_gated.file", "prices.csv", b"a,b\n".to_vec())
                .await?;
            let request = ActionRequest::standalone()
                .input(json!({ "file": { "upload": receipt.upload } }))
                .idempotency_key("gated-1");
            let slot: Arc<Mutex<Option<BackroomResult<ActionOutcome>>>> = Arc::default();
            let (bot2, request2, slot2) = (bot.clone(), request.clone(), Arc::clone(&slot));
            let first = backroom::testing::before_claim(
                move || async move {
                    let outcome = bot2.resource("items").run("import_gated", request2).await;
                    *slot2.lock().unwrap() = Some(outcome);
                },
                bot.resource("items").run("import_gated", request.clone()),
            )
            .await;
            let second = slot.lock().unwrap().take().expect("the second copy ran first");
            Ok::<_, BackroomError>((first, second))
        })
        .await
        .expect("both ran");
    let second = second.expect("the second copy asked").pending().expect("pending");
    let first = first.expect("the first copy replays").pending().expect("pending");
    assert_eq!(first.approval_id, second.approval_id, "one approval for both");
    assert_eq!(fx::input_statuses(&app).await, ["attached"]);
}
