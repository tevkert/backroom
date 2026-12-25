//! Uploading for an action's input (`@action.input`).

use backroom::prelude::*;
use backroom::{AccessMode, Token};
use laravel::testing::prelude::*;

use crate::common;
use crate::m29_fixtures::{self as fx, upload, xlsx};

fn key_of(response: &laravel::testing::TestResponse) -> String {
    response.json()["error"]["key"].as_str().unwrap_or_default().to_owned()
}

#[laravel::test(app = fx::app)]
async fn an_action_input_takes_an_upload_and_records_its_purpose(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let response = upload(&app, &clerk, "@import.file", "book.xlsx", &xlsx()).await;
    response.assert_status(201);
    let rows = fx::rows(&app, "action_input").await;
    assert_eq!(rows, vec![("ready".to_owned(), "@import.file".to_owned(), None)]);
    assert!(fx::rows(&app, "field").await.is_empty());
}

#[laravel::test(app = fx::app)]
async fn a_target_that_doesnt_parse_or_name_an_input_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    for target in [
        "@import",
        "@Import.file",
        "@import.",
        "@.file",
        "@import.file.x",
        "@import.nope",
        "@export.file",
    ] {
        let response = upload(&app, &admin, target, "a.csv", b"a,b\n").await;
        response.assert_status(422);
        assert!(
            response.json()["error"]["fields"]["field"].is_array(),
            "{target}: {}",
            response.json()
        );
    }
    upload(&app, &admin, "@nope.file", "a.csv", b"a,b\n")
        .await
        .assert_status(404);
    upload(&app, &admin, "@import.file", "a.csv", b"a,b\n")
        .await
        .assert_status(201);
    // An unknown owner is the uniform `404`.
    crate::m17_files_fixtures::post(
        &app,
        &admin,
        crate::m17_files_fixtures::upload_form("page.nowhere", "@import.file", "a.csv", b"a,b\n"),
    )
    .await
    .assert_status(404);
}

#[laravel::test(app = fx::app)]
async fn a_read_only_actor_or_an_actor_without_the_action_is_refused_and_audited(app: Application) {
    fx::fake_local(&app).await;
    let read_only = common::token_with(&app, "agent:reader", ActorKind::Agent, &["clerk"], true).await;
    let refused = upload(&app, &read_only, "@import.file", "a.csv", b"a,b\n").await;
    refused.assert_status(403);
    assert_eq!(key_of(&refused), "refusal.upload_read_only");

    let stranger = common::token(&app, "agent:stranger", ActorKind::Agent, &["viewer"]).await;
    upload(&app, &stranger, "@import.file", "a.csv", b"a,b\n")
        .await
        .assert_status(403);

    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'file.uploaded' AND outcome = 'denied'"
        )
        .await,
        2
    );
    assert!(fx::rows(&app, "action_input").await.is_empty());
}

#[laravel::test(app = fx::app)]
async fn a_standard_agent_may_upload_for_an_action(app: Application) {
    fx::fake_local(&app).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel
                .mint(
                    Token::delegated(ada.id, "careful")
                        .roles(["admin"])
                        .mode(AccessMode::Standard),
                )
                .await?
                .acting;
            acting.upload("items", "@import.file", "a.csv", b"a,b\n".to_vec()).await
        })
        .await
        .expect("uploaded");
    assert!(receipt.upload.starts_with("upl_"));
}

#[laravel::test(app = fx::app)]
async fn uploads_create_is_listed_for_an_actor_with_only_action_inputs(app: Application) {
    // The resource has no file field: only its actions take files.
    let clerk = fx::clerk(&app).await;
    let names: Vec<String> = common::mcp_tools(&app, &clerk)
        .await
        .into_iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(names.contains(&"uploads_create".to_owned()), "{names:?}");
    let stranger = common::token(&app, "agent:stranger", ActorKind::Agent, &["viewer"]).await;
    let names: Vec<String> = common::mcp_tools(&app, &stranger)
        .await
        .into_iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(!names.contains(&"uploads_create".to_owned()), "{names:?}");
}

#[laravel::test(app = fx::app)]
async fn the_form_limit_counts_action_inputs(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    // 900 KiB: over the 64 KiB-of-overhead route cap without a file field, under the input's 1 MiB.
    let mut csv = b"sku,price\n".to_vec();
    csv.resize(900 * 1024, b'a');
    upload(&app, &admin, "@import.file", "big.csv", &csv)
        .await
        .assert_status(201);
}
