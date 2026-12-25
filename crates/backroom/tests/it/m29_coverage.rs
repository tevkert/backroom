//! The upload and artifact paths the first suite left untested.
//!
//! - An approved queued action's files move from the approval to its run (`rebind`), and a run
//!   or an approval whose file was taken away is refused (`refusal.input_gone`).
//! - A crashed immediate run's `exec:*` files are swept once `purge_after` passed, never before;
//!   a file field's `attached` row never is.
//! - `Upload` opens only inside the body holding it, never a metadata-only value.
//! - `stage_artifact` refuses a file over `max_artifact_size`, a bad content type, and a call
//!   outside a body.
//! - `Accept::ZIP` and `Accept::XLSX` classify a resource's file field as an action input's.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::common;
use crate::m29_fixtures::{self as fx, API, wire};

#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for Ledger {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![peek, export_big, export_badly, import_reviewed, import_later]
    }
}

/// A resource whose file field takes an archive or a workbook.
#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Archive {
    pub id: i64,
    pub name: String,
    pub manual: Option<String>,
}

#[backroom::resource]
impl ModelResource for Archive {
    fn fields(f: &mut Fields<Self>) {
        f.field(Archive::id);
        f.field(Archive::name);
        f.field(Archive::manual)
            .file([Accept::ZIP, Accept::XLSX])
            .directory("archives");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Opens its file through a metadata-only value: refused.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Ledger), uploads(file = fx::price_list()))]
async fn peek(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let metadata: Upload = serde_json::from_value(json!({
        "name": file.name(),
        "type": file.content_type(),
        "size": file.size(),
    }))
    .map_err(|error| BackroomError::Internal(error.to_string()))?;
    let bytes = metadata.bytes(ctx).await?;
    Ok(ActionResponse::message(format!("read {} bytes", bytes.len())))
}

/// Stages more than the panel's 16-byte `max_artifact_size`.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Ledger))]
async fn export_big(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("big.csv", "text/csv", vec![b'a'; 17]).await?;
    Ok(ActionResponse::message("Exported.").artifact(staged))
}

/// Stages a file with a content type that isn't one.
#[backroom::action(read_only, roles("admin", "clerk"), standalone(Ledger))]
async fn export_badly(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let staged = ctx.stage_artifact("a.csv", "csv", b"a".to_vec()).await?;
    Ok(ActionResponse::message("Exported.").artifact(staged))
}

/// Queued once an admin approves it.
#[backroom::action(
    mutating,
    roles("admin", "clerk"),
    standalone(Ledger),
    approval(by("admin")),
    queued,
    uploads(file = fx::price_list())
)]
async fn import_reviewed(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    Ok(ActionResponse::message(format!(
        "reviewed import of {} bytes",
        bytes.len()
    )))
}

/// Queued directly.
#[backroom::action(mutating, roles("admin", "clerk"), standalone(Ledger), queued, uploads(file = fx::price_list()))]
async fn import_later(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?;
    Ok(ActionResponse::message(format!("imported {} bytes later", bytes.len())))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .uploads(|u| u.max_artifact_size(16))
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

/// On its own scratch database, queueing on the `database` driver: a run waits for a worker.
async fn queued_app() -> Application {
    let app = common::configure_on(panel(), &common::scratch().leave())
        .with_envs([("QUEUE_CONNECTION", "database")])
        .create();
    app.command("migrate").await.assert_successful();
    app
}

const CSV: &[u8] = b"sku,price\nA-1,1\n";

async fn upload(app: &Application, token: &str, resource: &str, field: &str, name: &str, bytes: &[u8]) -> TestResponse {
    crate::m17_files_fixtures::post(
        app,
        token,
        crate::m17_files_fixtures::upload_form(resource, field, name, bytes),
    )
    .await
}

async fn token_for(app: &Application, token: &str, field: &str) -> String {
    let response = upload(app, token, "ledgers", field, "prices.csv", CSV).await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("a token").to_owned()
}

async fn run(app: &Application, token: &str, action: &str, input: Value) -> TestResponse {
    app.post(format!("{API}/resources/ledgers/actions/{action}"))
        .token(token)
        .json(json!({ "input": input }))
        .await
}

fn key(response: &TestResponse) -> Value {
    response.json()["error"]["key"].clone()
}

/// Moves every action input row away from what holds it: the files are gone.
async fn take_files_away(app: &Application) {
    crate::m17_files_fixtures::execute(
        app,
        "UPDATE backroom_uploads SET status = 'discarding' WHERE purpose = 'action_input'".to_owned(),
    )
    .await;
}

async fn runtime(app: &Application) -> backroom::PanelRuntime {
    app.resolve::<backroom::PanelRegistry>().await.default_panel().clone()
}

// --- Approval → run, and files taken away -------------------------------------------------------

#[laravel::test(app = app)]
async fn an_approved_queued_action_hands_its_file_to_the_run(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let token = token_for(&app, &clerk, "@import_reviewed.file").await;
    let pending = run(&app, &clerk, "import_reviewed", json!({ "file": wire(&token) })).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    let rows = fx::rows(&app, "action_input").await;
    assert_eq!(rows[0].2, Some(format!("approval:{approval}")));

    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    approved.assert_ok();
    let run_id = approved.json()["data"]["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a run: {}", approved.json()))
        .to_owned();
    // The test queue is `sync`: the run already ran, reading the file the approval held.
    let shown = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await;
    let view = shown.json()["data"].clone();
    assert_eq!(view["status"], "succeeded", "{view}");
    assert_eq!(
        view["result"]["message"],
        format!("reviewed import of {} bytes", CSV.len())
    );
    let rows = fx::rows(&app, "action_input").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "discarding");
    assert_eq!(rows[0].2, Some(format!("run:{run_id}")), "rebound to the run");
}

#[laravel::test(app = app)]
async fn an_approval_whose_file_is_gone_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let approver = fx::approver(&app).await;
    let token = token_for(&app, &clerk, "@import_reviewed.file").await;
    let pending = run(&app, &clerk, "import_reviewed", json!({ "file": wire(&token) })).await;
    pending.assert_status(202);
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    take_files_away(&app).await;
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    // The approver sees the generic refusal (it may name records they can't see); the approval
    // keeps the reason.
    assert_eq!(key(&approved), "refusal.no_longer_allowed", "{}", approved.text());
    approved.assert_status(403);
    let reason: Option<String> = app
        .scope(async move || {
            laravel::db::table("backroom_approvals")
                .filter(laravel::db::col("id").eq(approval))
                .value::<Option<String>>("decision_reason")
                .await
        })
        .await
        .expect("read")
        .flatten();
    assert_eq!(reason.as_deref(), Some("An input file is no longer available."));
}

#[laravel::test]
async fn a_queued_run_whose_file_is_gone_is_denied() {
    let app = queued_app().await;
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@import_later.file").await;
    let queued = run(&app, &clerk, "import_later", json!({ "file": wire(&token) })).await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    take_files_away(&app).await;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let view = app.get(format!("{API}/runs/{run_id}")).token(&clerk).await.json()["data"].clone();
    assert_eq!(view["error"]["key"], "refusal.input_gone", "{view}");
    assert_ne!(view["status"], "succeeded", "{view}");
}

// --- The sweeper and `attached` rows -------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_crashed_runs_files_are_swept_after_purge_after_and_a_fields_never(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let crashed = token_for(&app, &clerk, "@peek.file").await;
    let field = token_for(&app, &clerk, "@peek.file").await;
    assert_ne!(crashed, field);
    let now = Timestamp::now();
    let purge_after = now.checked_add(SignedDuration::from_hours(24)).expect("in range");
    let past = now.checked_sub(SignedDuration::from_hours(48)).expect("in range");
    let ids: Vec<String> = app
        .scope(async || {
            laravel::db::table("backroom_uploads")
                .filter(laravel::db::col("purpose").eq("action_input"))
                .order_by(laravel::db::col("created_at").asc())
                .order_by(laravel::db::col("id").asc())
                .pluck::<String>("id")
                .await
        })
        .await
        .expect("ids");
    let (crashed_id, field_id) = (ids[0].clone(), ids[1].clone());
    // A process that died inside an immediate run's body: its file stays bound to `exec:*`.
    // And a file field's `attached` row, with every timestamp behind it.
    app.scope(async move || {
        laravel::db::table("backroom_uploads")
            .filter(laravel::db::col("id").eq(crashed_id))
            .update(laravel::db::values! {
                status: "attached",
                record_key: "exec:01900000-0000-7000-8000-000000000000",
                attached_at: now,
                purge_after: purge_after,
            })
            .await?;
        laravel::db::table("backroom_uploads")
            .filter(laravel::db::col("id").eq(field_id))
            .update(laravel::db::values! {
                purpose: "field",
                status: "attached",
                record_key: "ledgers:1",
                attached_at: past,
                deadline: past,
                purge_after: past,
            })
            .await
    })
    .await
    .expect("rows set");
    let attached = async || {
        let mut rows: Vec<(String, String)> = fx::rows(&app, "action_input")
            .await
            .into_iter()
            .chain(fx::rows(&app, "field").await)
            .map(|(status, _, key)| (status, key.unwrap_or_default()))
            .collect();
        rows.sort();
        rows
    };
    let rt = runtime(&app).await;
    let sweep_at = async |at: Timestamp| {
        let rt = rt.clone();
        app.scope(async move || backroom::files::sweep(&rt, at, 100).await)
            .await
            .expect("swept")
    };
    // An hour before `purge_after`: nothing.
    sweep_at(
        purge_after
            .checked_sub(SignedDuration::from_hours(1))
            .expect("in range"),
    )
    .await;
    assert_eq!(
        attached().await,
        [
            (
                "attached".to_owned(),
                "exec:01900000-0000-7000-8000-000000000000".to_owned()
            ),
            ("attached".to_owned(), "ledgers:1".to_owned()),
        ]
    );
    // An hour after: the crashed run's file goes; the field's stays.
    sweep_at(
        purge_after
            .checked_add(SignedDuration::from_hours(1))
            .expect("in range"),
    )
    .await;
    assert_eq!(attached().await, [("attached".to_owned(), "ledgers:1".to_owned())]);
}

// --- `Upload` and `stage_artifact` outside their place --------------------------------------------

#[laravel::test(app = app)]
async fn an_upload_opens_only_inside_its_body(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let token = token_for(&app, &clerk, "@peek.file").await;
    // Inside the body, a metadata-only value opens nothing; the work rolls back.
    let peeked = run(&app, &clerk, "peek", json!({ "file": wire(&token) })).await;
    assert_eq!(key(&peeked), "error.upload_outside_action", "{}", peeked.text());
    peeked.assert_status(422);
    assert_eq!(fx::input_statuses(&app).await, ["ready"]);

    // Outside any body, even the sealed value of a real row opens nothing.
    let id: String = app
        .scope(async || {
            laravel::db::table("backroom_uploads")
                .filter(laravel::db::col("purpose").eq("action_input"))
                .value::<String>("id")
                .await
        })
        .await
        .expect("read")
        .expect("a row");
    let sealed: Upload = serde_json::from_value(json!({
        "$backroom_file": id,
        "name": "prices.csv",
        "type": "text/csv",
        "size": CSV.len(),
    }))
    .expect("a sealed value");
    let rt = runtime(&app).await;
    let outcomes = app
        .scope(async move || {
            let actor = Actor::human("user:1").roles(["admin"]);
            let ctx = rt.context(actor, Surface::Api, "m29-outside");
            let opened = sealed.open(&ctx).await.err();
            let read = sealed.bytes(&ctx).await.err();
            let copied = sealed.temp_file(&ctx).await.err();
            let staged = ctx.stage_artifact("a.csv", "text/csv", b"a".to_vec()).await.err();
            Ok::<_, BackroomError>(
                [opened, read, copied, staged]
                    .into_iter()
                    .map(|error| {
                        error
                            .and_then(|error| error.message_key())
                            .map(|key| key.key.to_owned())
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .await
        .expect("ran");
    assert_eq!(outcomes, vec![Some("error.upload_outside_action".to_owned()); 4]);
}

#[laravel::test(app = app)]
async fn a_staged_artifact_over_the_limit_or_of_no_type_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let clerk = fx::clerk(&app).await;
    let big = run(&app, &clerk, "export_big", json!({})).await;
    assert_eq!(key(&big), "error.artifact_too_large", "{}", big.text());
    big.assert_status(422);
    let badly = run(&app, &clerk, "export_badly", json!({})).await;
    assert_eq!(key(&badly), "error.artifact_type", "{}", badly.text());
    badly.assert_status(422);
    assert!(fx::rows(&app, "artifact").await.is_empty());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_artifacts").await, 0);
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'upload_bytes'").await,
        0
    );
}

// --- `Accept::ZIP` and `Accept::XLSX` on a file field --------------------------------------------

#[laravel::test(app = app)]
async fn a_file_field_takes_an_archive_or_a_workbook_by_their_rules(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let archive = fx::zip(&[("prices.csv", b"sku,price\n".as_slice())]);
    let zipped = upload(&app, &admin, "archives", "manual", "prices.zip", &archive).await;
    zipped.assert_status(201);
    assert_eq!(zipped.json()["type"], "application/zip", "{}", zipped.text());
    let book = upload(&app, &admin, "archives", "manual", "book.xlsx", &fx::xlsx()).await;
    book.assert_status(201);
    assert_eq!(
        book.json()["type"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    // A ZIP named as a workbook, and bytes that are no archive, are refused.
    upload(&app, &admin, "archives", "manual", "book.xlsx", &archive)
        .await
        .assert_status(422);
    upload(&app, &admin, "archives", "manual", "fake.zip", b"not a zip at all")
        .await
        .assert_status(422);
    assert_eq!(fx::rows(&app, "field").await.len(), 2);
}
