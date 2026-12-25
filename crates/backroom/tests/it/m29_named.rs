//! An immediate action whose store is a named connection consumes
//! its input files in a default-connection commit of their own before the action's transaction,
//! and settles them after it on every exit:
//!
//! - a failing body or a refused target gives them back (`ready`), and an unkeyed retry succeeds;
//! - a committed body releases them (`discarding`), and a keyed retry replays without them;
//! - a body that succeeded before a fault laravel can't confirm releases them too;
//! - an unkeyed retry while the first request holds them is `409 error.upload_in_use`.
//!
//! The app and its `side` connection are scratch databases on every server (real commits, and a
//! second request on its own connection).

use std::sync::LazyLock;

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::common;
use crate::m29_fixtures::{self as fx, API, wire};

#[model(table = "m29_side_notes", connection = "side")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Note {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![load, stamp]
    }
}

/// `hold`'s gate: the body says it entered, then waits to be let go.
struct Gate {
    entered: Notify,
    release: Notify,
}

static GATE: LazyLock<Gate> = LazyLock::new(|| Gate {
    entered: Notify::new(),
    release: Notify::new(),
});

/// Reads the file; `scenario` `fail` then fails, `hold` waits at the gate.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Note), uploads(file = fx::price_list()))]
async fn load(
    ctx: &AdminContext,
    #[input] file: Upload,
    #[input] scenario: String,
) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    match scenario.as_str() {
        "fail" => Err(BackroomError::invalid_field("file", "The list has no prices.")),
        "hold" => {
            GATE.entered.notify_one();
            GATE.release.notified().await;
            Ok(ActionResponse::message(format!("loaded {} bytes", bytes.len())))
        }
        _ => Ok(ActionResponse::message(format!("loaded {} bytes", bytes.len()))),
    }
}

/// A row action that reads the file.
#[backroom::action(read_only, roles("admin", "clerk"), uploads(file = fx::price_list()))]
async fn stamp(ctx: &AdminContext, notes: Targets<Note>, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    Ok(ActionResponse::message(format!(
        "stamped {} notes with {} bytes",
        notes.len(),
        bytes.len()
    )))
}

fn panel() -> BackroomPanel {
    common::panel().discover(module_path!())
}

/// The app on a scratch database, its `side` connection on another; migrated, with the `side`
/// table and the fake `local` disk.
async fn app() -> Application {
    let side = common::scratch()
        .with_sql(vec![common::reports_table_sql("m29_side_notes")])
        .leave();
    let app = common::configure_scratch(panel())
        .with_config(move |config, _| {
            config
                .database
                .add_connection("side", laravel::config::database::ConnectionConfig::new(side.clone()));
        })
        .create();
    app.command("migrate").await.assert_successful();
    fx::fake_local(&app).await;
    app
}

async fn upload(app: &Application, token: &str, field: &str) -> String {
    let response = crate::m17_files_fixtures::post(
        app,
        token,
        crate::m17_files_fixtures::upload_form("notes", field, "prices.csv", b"sku,price\nA-1,1\n"),
    )
    .await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("a token").to_owned()
}

async fn load_http(app: &Application, token: &str, upload: &str, scenario: &str, key: Option<&str>) -> TestResponse {
    let mut body = json!({ "input": { "file": wire(upload), "scenario": scenario } });
    if let Some(key) = key {
        body["idempotency_key"] = json!(key);
    }
    app.post(format!("{API}/resources/notes/actions/load"))
        .token(token)
        .json(body)
        .await
}

fn code(response: &TestResponse) -> Value {
    response.json()["error"]["code"].clone()
}

#[laravel::test]
async fn a_failing_body_gives_the_file_back_and_a_retry_succeeds() {
    let app = app().await;
    let clerk = fx::clerk(&app).await;
    let token = upload(&app, &clerk, "@load.file").await;
    let failed = load_http(&app, &clerk, &token, "fail", None).await;
    failed.assert_status(422);
    assert_eq!(fx::input_statuses(&app).await, ["ready"], "{}", failed.text());
    let rows = fx::rows(&app, "action_input").await;
    assert_eq!(rows[0].2, None, "unbound again");

    let retry = load_http(&app, &clerk, &token, "ok", None).await;
    retry.assert_status(200);
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test]
async fn a_committed_body_releases_the_file_and_a_keyed_retry_replays_without_it() {
    let app = app().await;
    let clerk = fx::clerk(&app).await;
    let token = upload(&app, &clerk, "@load.file").await;
    let first = load_http(&app, &clerk, &token, "ok", Some("side-1")).await;
    first.assert_status(200);
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);

    // The same key and token: the receipt answers; the file isn't looked at again.
    let retry = load_http(&app, &clerk, &token, "ok", Some("side-1")).await;
    assert_eq!(code(&retry), "already_ran", "{}", retry.text());
    retry.assert_status(409);
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test]
async fn a_body_that_succeeded_before_an_unconfirmed_end_releases_the_file() {
    // The body succeeded, then the work failed in a way laravel can't
    // confirm rolled back (`Ended::Unknown`): the files are released, never left pinned.
    let app = app().await;
    let clerk = fx::clerk(&app).await;
    let token = upload(&app, &clerk, "@load.file").await;
    backroom::testing::fail_after_body(true);
    let response = load_http(&app, &clerk, &token, "ok", None).await;
    backroom::testing::fail_after_body(false);
    response.assert_status(503);
    assert_eq!(fx::input_statuses(&app).await, ["discarding"], "{}", response.text());
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test]
async fn a_refused_target_gives_the_file_back() {
    let app = app().await;
    let clerk = fx::clerk(&app).await;
    let token = upload(&app, &clerk, "@stamp.file").await;
    let refused = app
        .post(format!("{API}/resources/notes/actions/stamp"))
        .token(&clerk)
        .json(json!({ "target_ids": ["424242"], "input": { "file": wire(&token) } }))
        .await;
    refused.assert_status(404);
    assert_eq!(fx::input_statuses(&app).await, ["ready"], "{}", refused.text());
    assert_eq!(fx::attached_inputs(&app).await, 0);
}

#[laravel::test]
async fn an_unkeyed_retry_while_the_first_holds_the_file_is_in_use() {
    let app = app().await;
    let clerk = fx::clerk(&app).await;
    let token = upload(&app, &clerk, "@load.file").await;

    let entered = GATE.entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    let first = tokio::spawn({
        let (app, clerk, token) = (app.clone(), clerk.clone(), token.clone());
        async move {
            let response = load_http(&app, &clerk, &token, "hold", None).await;
            (response.status().as_u16(), response.json())
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), entered.as_mut())
        .await
        .expect("the first body started");

    let second = load_http(&app, &clerk, &token, "ok", None).await;
    assert_eq!(
        second.json()["error"]["key"],
        "error.upload_in_use",
        "{}",
        second.text()
    );
    second.assert_status(409);

    GATE.release.notify_one();
    let (status, reply) = first.await.expect("joined");
    assert_eq!(status, 200, "{reply}");
    assert_eq!(fx::input_statuses(&app).await, ["discarding"]);
}
