//! Idempotency keys for record create: the first request with a key creates the record and claims
//! the key in one transaction; a retry with the same key and body answers that record as the
//! caller reads it now, writing nothing, running no hook and charging nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::common;
use crate::m17_files_fixtures as fx;
use crate::m43_fixtures as m43;
use backroom::prelude::*;
use backroom::testing::{WritePoint, WriteWork};
use laravel::model::model;
use laravel::testing::{TestResponse, prelude::*};
use laravel::time::Timestamp;
use serde_json::{Value, json};
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";
pub(crate) const MODULE: &str = module_path!();

/// The keyed reply of a write the caller can't read.
fn saved_without_data() -> Value {
    json!({ "saved": true, "id": null, "data": null })
}

/// How many times each title's `before_save` and `after_create` ran, and its after-commit work
/// (titles are unique per test: the tests of a binary run side by side).
static PREPARED: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
static CREATED: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
static COMMITTED: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

fn bump(counter: &Mutex<Option<HashMap<String, u32>>>, title: &str) {
    let mut seen = counter.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *seen
        .get_or_insert_with(HashMap::new)
        .entry(title.to_owned())
        .or_default() += 1;
}

fn seen(counter: &Mutex<Option<HashMap<String, u32>>>, title: &str) -> u32 {
    let seen = counter.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    seen.as_ref().and_then(|seen| seen.get(title).copied()).unwrap_or(0)
}

/// Notes: soft-deleted, with a `writer` who reads only the ones that aren't hidden, a `blind`
/// role that creates and reads nothing, a `before_save` hook, and an `after_create` hook with
/// after-commit work.
#[model(table = "m72e_notes")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Note {
    fn fields(f: &mut Fields<Self>) {
        f.field(Note::id);
        f.field(Note::title);
        f.field(Note::status).default("open");
    }

    fn options(o: &mut Options<Self>) {
        o.title(Note::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["writer"], Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .scope(["writer"], Ops::READ, field(Note::status).ne("hidden"))
            .allow(["blind"], Ops::CREATE)
            .allow(["reader"], Ops::READ)
    }

    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        if let Some(title) = save.get(Note::title) {
            bump(&PREPARED, &title);
        }
        Ok(())
    }

    async fn after_create(ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        bump(&CREATED, &record.title);
        if record.title == "nest-keyed" {
            // A keyed create from inside a kernel write, under a key that would replay.
            let rt = backroom::panel().await?;
            let mut data = backroom::Row::new();
            data.insert("title".into(), Value::from("nest-held"));
            backroom::security::enforce::create_keyed(&rt, ctx, "notes", data, Some("k-nest-held")).await?;
        }
        let title = record.title.clone();
        laravel::db::after_commit(move || async move {
            bump(&COMMITTED, &title);
            Ok(())
        })
        .await?;
        Ok(())
    }
}

/// The same table, with a business column named `idempotency_key` (and one named `dry_run` is
/// left to the tools' own test of that guard).
#[model(table = "m72e_notes")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub idempotency_key: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::id);
        f.field(Ticket::title);
        f.field(Ticket::status).default("open");
        f.field(Ticket::idempotency_key);
    }

    fn options(o: &mut Options<Self>) {
        o.slug("tickets");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A document with an attachment, for a create that consumes an upload.
#[model(table = "m72d_documents")]
#[derive(Admin)]
pub struct Document {
    pub id: i64,
    pub title: String,
    pub linked: bool,
    pub attachment: Option<String>,
    pub attachment_name: Option<String>,
    pub attachment_size: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Document {
    fn fields(f: &mut Fields<Self>) {
        f.field(Document::id);
        f.field(Document::title);
        f.field(Document::attachment)
            .file(Accept::PDF)
            .store_original_name(Document::attachment_name)
            .store_size(Document::attachment_size);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

pub fn panel() -> BackroomPanel {
    common::panel().discover(MODULE).discover(m43::MODULE).uploads(|u| u)
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

/// A scratch database for the tests whose work commits (after-commit work, races, charges).
async fn booted(panel: BackroomPanel) -> Application {
    let app = common::configure_scratch(panel).create();
    app.command("migrate").await.assert_successful();
    app
}

async fn writer(app: &Application, id: &str) -> String {
    common::token(app, id, ActorKind::Human, &["writer"]).await
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

async fn create(app: &Application, token: &str, slug: &str, key: Option<&str>, body: Value) -> TestResponse {
    let request = app.post(format!("{API}/resources/{slug}")).token(token);
    match key {
        Some(key) => request.header("Idempotency-Key", key).json(body).await,
        None => request.json(body).await,
    }
}

fn replayed(response: &TestResponse) -> bool {
    response.header("backroom-replayed") == Some("true")
}

async fn count(app: &Application, sql: String) -> i64 {
    common::count_sql(app, sql).await
}

async fn notes_titled(app: &Application, title: &str) -> i64 {
    count(app, format!("SELECT COUNT(*) FROM m72e_notes WHERE title = '{title}'")).await
}

async fn keys(app: &Application, key: &str) -> i64 {
    count(
        app,
        format!(
            "SELECT COUNT(*) FROM backroom_action_keys WHERE action_name = '@create' AND idempotency_key = '{key}'"
        ),
    )
    .await
}

async fn sql(app: &Application, statement: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(statement))
            .unprepared()
            .await
    })
    .await
    .expect("statement");
}

fn row(value: Value) -> backroom::Row {
    value.as_object().cloned().expect("an object")
}

// --- Replay ----------------------------------------------------------------------------------------

#[laravel::test]
async fn a_retry_answers_the_record_its_key_created_and_runs_nothing_again() {
    let app = booted(panel()).await;
    let token = writer(&app, "user:7").await;
    let body = json!({ "title": "replayed-once" });
    let first = create(&app, &token, "notes", Some("order-1"), body.clone()).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    assert!(!replayed(&first), "the first request is no replay");
    let id = first.json()["data"]["id"].clone();

    let retry = create(&app, &token, "notes", Some("order-1"), body.clone()).await;
    assert_eq!(retry.status(), 201, "{}", retry.text());
    assert!(replayed(&retry));
    assert_eq!(retry.json()["data"]["id"], id);
    assert_eq!(retry.json()["data"]["title"], "replayed-once");
    assert_eq!(notes_titled(&app, "replayed-once").await, 1);
    assert_eq!(seen(&PREPARED, "replayed-once"), 1, "before_save ran once");
    assert_eq!(seen(&CREATED, "replayed-once"), 1, "after_create ran once");
    assert_eq!(seen(&COMMITTED, "replayed-once"), 1, "its after-commit work ran once");
    assert_eq!(
        count(
            &app,
            format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.created' AND record_id = '{id}'")
        )
        .await,
        1
    );
    assert_eq!(keys(&app, "order-1").await, 1);

    // The replay reads the record as it is now.
    let renamed = app
        .patch(format!("{API}/resources/notes/records/{id}"))
        .token(&token)
        .json(json!({ "status": "done" }))
        .await;
    assert_eq!(renamed.status(), 200, "{}", renamed.text());
    let again = create(&app, &token, "notes", Some("order-1"), body).await;
    assert_eq!(again.status(), 201, "{}", again.text());
    assert!(replayed(&again));
    assert_eq!(again.json()["data"]["status"], "done");
    assert_eq!(again.json()["version"], renamed.json()["version"]);

    // Without a key, nothing is claimed and each request creates.
    for _ in 0..2 {
        create(&app, &token, "notes", None, json!({ "title": "unkeyed" }))
            .await
            .assert_status(201);
    }
    assert_eq!(notes_titled(&app, "unkeyed").await, 2);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_action_keys".to_owned()).await,
        1
    );
}

#[laravel::test(app = app)]
async fn inline_rows_and_links_are_written_once(app: Application) {
    let token = admin(&app).await;
    let products = m43::products(&app, &["linked-once"]).await;
    let body = json!({
        "title": "inline-once",
        "lines": m43::set(json!([{ "sku": "l1", "quantity": 1, "unit_cents": 5 }, { "sku": "l2", "quantity": 2, "unit_cents": 5 }]), None),
        "products": { "add": [products[0]] },
    });
    let first = create(&app, &token, "invoices", Some("inv-1"), body.clone()).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    let id = first.json()["data"]["id"].as_i64().expect("an id");
    let retry = create(&app, &token, "invoices", Some("inv-1"), body).await;
    assert_eq!(retry.status(), 201, "{}", retry.text());
    assert!(replayed(&retry));
    assert_eq!(retry.json()["data"]["id"], id);
    assert_eq!(
        retry.json()["inline"]["lines"]["rows"].as_array().map(Vec::len),
        Some(2),
        "{}",
        retry.json()
    );
    assert_eq!(m43::stored(&app, id).await.len(), 2);
    assert_eq!(
        count(
            &app,
            format!("SELECT COUNT(*) FROM m43_invoice_product WHERE invoice_id = {id}")
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM m43_invoices WHERE title = 'inline-once'".to_owned()
        )
        .await,
        1
    );
}

#[laravel::test]
async fn an_upload_consumed_by_the_first_request_replays_instead_of_failing() {
    let app = booted(panel()).await;
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let uploaded = fx::post(
        &app,
        &token,
        fx::upload_form("documents", "attachment", "kept.pdf", &fx::pdf()),
    )
    .await;
    uploaded.assert_status(201);
    let upload = uploaded.json()["upload"].as_str().expect("a token").to_owned();
    let body = json!({ "title": "with-file", "linked": false, "attachment": { "upload": upload } });
    let first = create(&app, &token, "documents", Some("doc-1"), body.clone()).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    let retry = create(&app, &token, "documents", Some("doc-1"), body.clone()).await;
    assert_eq!(retry.status(), 201, "{}", retry.text());
    assert!(replayed(&retry));
    assert_eq!(retry.json()["data"]["id"], first.json()["data"]["id"]);
    // Without the key, the same body is a second create, and its token is spent.
    let unkeyed = create(&app, &token, "documents", None, body).await;
    assert_eq!(unkeyed.status(), 422, "{}", unkeyed.text());
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM m72d_documents WHERE title = 'with-file'".to_owned()
        )
        .await,
        1
    );
}

// --- Conflicts and malformed keys -----------------------------------------------------------------

#[laravel::test(app = app)]
async fn another_body_or_tenant_under_the_key_is_a_conflict(app: Application) {
    let token = writer(&app, "user:8").await;
    let first = create(
        &app,
        &token,
        "notes",
        Some("k-conflict"),
        json!({ "title": "a", "status": "open" }),
    )
    .await;
    assert_eq!(first.status(), 201, "{}", first.text());
    // The same fields in another order are the same request.
    let reordered = create(
        &app,
        &token,
        "notes",
        Some("k-conflict"),
        json!({ "status": "open", "title": "a" }),
    )
    .await;
    assert_eq!(reordered.status(), 201, "{}", reordered.text());
    assert!(replayed(&reordered));
    let other = create(
        &app,
        &token,
        "notes",
        Some("k-conflict"),
        json!({ "title": "b", "status": "open" }),
    )
    .await;
    assert_eq!(other.status(), 409, "{}", other.text());
    assert_eq!(other.json()["error"]["code"], "conflict");
    let reused = other.json()["error"]["message"].clone();
    assert_eq!(notes_titled(&app, "b").await, 0);

    // A key claimed under another tenant says nothing of this request.
    sql(
        &app,
        "UPDATE backroom_action_keys SET tenant = 'i:999' WHERE idempotency_key = 'k-conflict'".to_owned(),
    )
    .await;
    let tenant = create(
        &app,
        &token,
        "notes",
        Some("k-conflict"),
        json!({ "title": "a", "status": "open" }),
    )
    .await;
    assert_eq!(tenant.status(), 409, "{}", tenant.text());
    assert_eq!(tenant.json()["error"]["code"], "conflict");
    assert_ne!(tenant.json()["error"]["message"], reused);
    assert_eq!(notes_titled(&app, "a").await, 1);

    // Inline rows keep their order in the request's hash.
    let admin = admin(&app).await;
    let rows = |first: &str, second: &str| json!({ "title": "ordered", "lines": m43::set(json!([{ "sku": first }, { "sku": second }]), None) });
    create(&app, &admin, "invoices", Some("k-rows"), rows("r1", "r2"))
        .await
        .assert_status(201);
    let swapped = create(&app, &admin, "invoices", Some("k-rows"), rows("r2", "r1")).await;
    assert_eq!(swapped.status(), 409, "{}", swapped.text());
}

#[laravel::test(app = app)]
async fn a_malformed_key_is_refused_before_anything_is_written(app: Application) {
    let token = writer(&app, "user:9").await;
    let long = "k".repeat(129);
    for key in ["", long.as_str(), "a b", "a\tb"] {
        let refused = create(&app, &token, "notes", Some(key), json!({ "title": "malformed" })).await;
        assert_eq!(refused.status(), 422, "{key:?}: {}", refused.text());
        assert!(
            refused.json()["error"]["fields"]["Idempotency-Key"].is_array(),
            "{}",
            refused.text()
        );
    }
    let longest = "k".repeat(128);
    create(&app, &token, "notes", Some(&longest), json!({ "title": "longest" }))
        .await
        .assert_status(201);
    assert_eq!(notes_titled(&app, "malformed").await, 0);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM backroom_action_keys".to_owned()).await,
        1
    );

    // A store that can't claim the key with the record refuses the key, not the create.
    let admin = admin(&app).await;
    let before = count(&app, "SELECT COUNT(*) FROM articles".to_owned()).await;
    let refused = create(
        &app,
        &admin,
        "articles",
        Some("k-articles"),
        json!({ "title": "keyed", "status": "draft" }),
    )
    .await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert!(refused.json()["error"]["fields"]["idempotency_key"].is_array());
    assert_eq!(count(&app, "SELECT COUNT(*) FROM articles".to_owned()).await, before);
    create(
        &app,
        &admin,
        "articles",
        None,
        json!({ "title": "plain", "status": "draft" }),
    )
    .await
    .assert_status(201);
}

// --- Authority first -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_caller_refused_now_gets_the_refusal_not_the_replay(app: Application) {
    let token = writer(&app, "user:10").await;
    let body = json!({ "title": "authority" });
    create(&app, &token, "notes", Some("k-auth"), body.clone())
        .await
        .assert_status(201);

    // The same person, who may no longer create.
    common::register_token_user_in(&app, "user:10", &["reader"]).await;
    let refused = create(&app, &token, "notes", Some("k-auth"), body.clone()).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.created' AND outcome = 'denied'"
                .to_owned()
        )
        .await,
        1
    );

    // A read-only token of the same person.
    common::register_token_user_in(&app, "user:10", &["writer"]).await;
    let read_only = common::token_with(&app, "user:10", ActorKind::Human, &["writer"], true).await;
    let refused = create(&app, &read_only, "notes", Some("k-auth"), body.clone()).await;
    assert_eq!(refused.status(), 403, "{}", refused.text());

    // Allowed again, the key answers its record.
    let again = create(&app, &token, "notes", Some("k-auth"), body).await;
    assert_eq!(again.status(), 201, "{}", again.text());
    assert!(replayed(&again));
    assert_eq!(notes_titled(&app, "authority").await, 1);
}

#[laravel::test]
async fn a_retained_context_of_a_tripped_token_gets_no_replay() {
    let app = booted(panel()).await;
    let minted = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("tripped").await)
                .await
        })
        .await
        .expect("minted");
    let (id, acting) = (minted.record.id.clone(), Arc::new(minted.acting));
    let ctx = {
        let acting = Arc::clone(&acting);
        app.scope(async move || acting.context().await).await.expect("context")
    };
    let first = {
        let ctx = ctx.clone();
        app.scope(async move || {
            let rt = backroom::panel().await?;
            backroom::security::enforce::create_keyed(
                &rt,
                &ctx,
                "notes",
                row(json!({ "title": "trip" })),
                Some("k-trip"),
            )
            .await
        })
        .await
    };
    assert!(first.is_ok(), "{first:?}");
    sql(
        &app,
        format!("UPDATE backroom_tokens SET tripped_mode = 'read_only', tripped_reason = 'mutations_per_hour', tripped_trace = 'by-hand' WHERE id = '{id}'"),
    )
    .await;
    let retry = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            backroom::security::enforce::create_keyed(
                &rt,
                &ctx,
                "notes",
                row(json!({ "title": "trip" })),
                Some("k-trip"),
            )
            .await
        })
        .await;
    assert!(matches!(retry, Err(BackroomError::Forbidden(_))), "{retry:?}");
}

// --- Replies the caller can't read -----------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_replay_the_caller_cant_read_is_saved_without_data(app: Application) {
    // Created by a role that reads nothing.
    let blind = common::token(&app, "user:11", ActorKind::Human, &["blind"]).await;
    let first = create(&app, &blind, "notes", Some("k-blind"), json!({ "title": "blind" })).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    assert_eq!(first.json(), saved_without_data());
    let retry = create(&app, &blind, "notes", Some("k-blind"), json!({ "title": "blind" })).await;
    assert_eq!(retry.status(), 201, "{}", retry.text());
    assert!(replayed(&retry));
    assert_eq!(retry.json(), saved_without_data());
    assert_eq!(notes_titled(&app, "blind").await, 1);

    // Readable when created, then moved out of the writer's read scope, then into trash.
    let token = writer(&app, "user:12").await;
    let admin = admin(&app).await;
    let body = json!({ "title": "moved" });
    let first = create(&app, &token, "notes", Some("k-moved"), body.clone()).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    let id = first.json()["data"]["id"].clone();
    app.patch(format!("{API}/resources/notes/records/{id}"))
        .token(&admin)
        .json(json!({ "status": "hidden" }))
        .await
        .assert_ok();
    let hidden = create(&app, &token, "notes", Some("k-moved"), body.clone()).await;
    assert_eq!(hidden.status(), 201, "{}", hidden.text());
    assert!(replayed(&hidden));
    assert_eq!(hidden.json(), saved_without_data());

    let first = create(&app, &token, "notes", Some("k-trashed"), json!({ "title": "trashed" })).await;
    assert_eq!(first.status(), 201, "{}", first.text());
    let id = first.json()["data"]["id"].clone();
    app.delete(format!("{API}/resources/notes/records/{id}"))
        .token(&admin)
        .await
        .assert_status(204);
    let trashed = create(&app, &token, "notes", Some("k-trashed"), json!({ "title": "trashed" })).await;
    assert_eq!(trashed.status(), 201, "{}", trashed.text());
    assert!(replayed(&trashed));
    assert_eq!(trashed.json(), saved_without_data());
    assert_eq!(notes_titled(&app, "trashed").await, 1);
}

// --- Races -----------------------------------------------------------------------------------------

/// Work that stops at its write point until `go` is notified, telling `at` it arrived.
fn pause(at: Arc<Notify>, go: Arc<Notify>) -> WriteWork {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    Arc::new(move || {
        let (at, go, done) = (Arc::clone(&at), Arc::clone(&go), Arc::clone(&done));
        Box::pin(async move {
            if !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
                at.notify_one();
                go.notified().await;
            }
            Ok(())
        })
    })
}

/// A keyed note create through `acting`, stopping at `point` (if any) until `go`.
async fn keyed_in_process(
    app: &Application,
    acting: Arc<Acting>,
    title: &'static str,
    point: Option<(WritePoint, WriteWork)>,
) -> Result<backroom::security::enforce::Written, BackroomError> {
    app.scope(async move || {
        let rt = backroom::panel().await?;
        let ctx = acting.context().await?;
        let create = backroom::security::enforce::create_keyed(
            &rt,
            &ctx,
            "notes",
            row(json!({ "title": title })),
            Some("k-race"),
        );
        Ok::<_, BackroomError>(match point {
            Some((point, work)) => backroom::testing::at_write_point(point, work, create).await,
            None => create.await,
        })
    })
    .await
    .expect("ran")
}

async fn minted(app: &Application, name: &'static str) -> Arc<Acting> {
    let minted = app
        .scope(async move || backroom::panel().await?.mint(common::admin_agent(name).await).await)
        .await
        .expect("minted");
    Arc::new(minted.acting)
}

async fn denied_creates(app: &Application) -> i64 {
    count(
        app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.created' AND outcome = 'denied'".to_owned(),
    )
    .await
}

/// A request that passed the key lookup before the first request with its key committed claims
/// the key first in its transaction, so it rolls back before any hook and answers the replay.
#[laravel::test]
async fn a_request_that_missed_the_lookup_rolls_back_before_its_hooks_and_replays() {
    let app = booted(panel()).await;
    let acting = minted(&app, "racer").await;
    let (paused, resume) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let late = keyed_in_process(
        &app,
        Arc::clone(&acting),
        "race-lookup",
        Some((WritePoint::BeforeLock, pause(Arc::clone(&paused), Arc::clone(&resume)))),
    );
    let first = async {
        paused.notified().await;
        let first = keyed_in_process(&app, Arc::clone(&acting), "race-lookup", None).await;
        resume.notify_one();
        first
    };
    let (late, first) = tokio::join!(late, first);
    let (late, first) = (late.expect("the late request"), first.expect("the first request"));
    assert!(!first.is_replayed());
    assert!(late.is_replayed());
    assert_eq!(late.data["id"], first.data["id"]);
    assert_eq!(notes_titled(&app, "race-lookup").await, 1);
    assert_eq!(seen(&PREPARED, "race-lookup"), 1, "the late request ran no before_save");
    assert_eq!(seen(&CREATED, "race-lookup"), 1, "the late request ran no hook");
    assert_eq!(denied_creates(&app).await, 0);
    assert_eq!(keys(&app, "k-race").await, 1);
}

/// A request that reaches the key while the first holds it waits for the first to commit, then
/// answers its replay.
#[laravel::test]
async fn a_request_that_waits_on_the_claim_answers_the_replay() {
    let app = booted(panel()).await;
    let acting = minted(&app, "waiter").await;
    let (paused, resume) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let first = keyed_in_process(
        &app,
        Arc::clone(&acting),
        "race-claim",
        Some((WritePoint::AfterLock, pause(Arc::clone(&paused), Arc::clone(&resume)))),
    );
    let waiting = async {
        paused.notified().await;
        // Let the second request reach the claim (or SQLite's writer lock) before the first
        // commits.
        let resumer = async {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            resume.notify_one();
        };
        let (second, ()) = tokio::join!(keyed_in_process(&app, Arc::clone(&acting), "race-claim", None), resumer);
        second
    };
    let (first, second) = tokio::join!(first, waiting);
    let (first, second) = (first.expect("the first request"), second.expect("the waiting request"));
    assert!(!first.is_replayed());
    assert!(second.is_replayed());
    assert_eq!(second.data["id"], first.data["id"]);
    assert_eq!(notes_titled(&app, "race-claim").await, 1);
    assert_eq!(
        seen(&PREPARED, "race-claim"),
        1,
        "the waiting request ran no before_save"
    );
    assert_eq!(seen(&CREATED, "race-claim"), 1);
    assert_eq!(denied_creates(&app).await, 0);
}

// --- Guardrails ------------------------------------------------------------------------------------

#[laravel::test]
async fn a_replay_charges_nothing_even_after_the_charge_dedup_expired() {
    let app = booted(panel().guardrails(|g| g.mutations_per_hour(1))).await;
    let token = common::token(&app, "agent:metered", ActorKind::Agent, &["admin"]).await;
    let body = json!({ "title": "metered" });
    create(&app, &token, "notes", Some("k-metered"), body.clone())
        .await
        .assert_status(201);
    // The guardrail's own record of the keyed call lasts two days; the ledger far longer.
    sql(&app, "DELETE FROM backroom_quotas WHERE name LIKE 'g.key:%'".to_owned()).await;
    let retry = create(&app, &token, "notes", Some("k-metered"), body).await;
    assert_eq!(retry.status(), 201, "{}", retry.text());
    assert!(replayed(&retry));
    assert_eq!(
        count(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'g.mut'".to_owned()
        )
        .await,
        1
    );
    // The budget itself still holds for a new request.
    let spent = create(&app, &token, "notes", Some("k-other"), json!({ "title": "over" })).await;
    assert_eq!(spent.status(), 429, "{}", spent.text());
}

/// Two requests with one key and one body that are both past the key lookup share one guardrail
/// charge: under a budget of one write, the second is admitted on the first's charge and answers
/// its replay, and the budget counts one write.
#[laravel::test]
async fn concurrent_requests_with_one_key_share_one_charge() {
    let app = booted(panel().guardrails(|g| g.mutations_per_hour(1))).await;
    let acting = minted(&app, "sharer").await;
    let (paused, resume) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let late = keyed_in_process(
        &app,
        Arc::clone(&acting),
        "race-shared",
        Some((WritePoint::BeforeLock, pause(Arc::clone(&paused), Arc::clone(&resume)))),
    );
    let first = async {
        paused.notified().await;
        let first = keyed_in_process(&app, Arc::clone(&acting), "race-shared", None).await;
        resume.notify_one();
        first
    };
    let (late, first) = tokio::join!(late, first);
    let first = first.expect("admitted on the late request's charge");
    let late = late.expect("the late request");
    assert!(!first.is_replayed());
    assert!(late.is_replayed());
    assert_eq!(notes_titled(&app, "race-shared").await, 1);
    assert_eq!(
        count(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'g.mut'".to_owned()
        )
        .await,
        1
    );
}

// --- What leaves no key behind ---------------------------------------------------------------------

/// A create that fails rolls its claim back with it: the key is free for the next request, whatever
/// its body.
#[laravel::test(app = app)]
async fn a_create_that_failed_leaves_its_key_free(app: Application) {
    let token = writer(&app, "user:14").await;
    let refused = create(&app, &token, "notes", Some("k-failed"), json!({ "status": "open" })).await;
    assert_eq!(refused.status(), 422, "{}", refused.text());
    assert_eq!(keys(&app, "k-failed").await, 0);
    let created = create(
        &app,
        &token,
        "notes",
        Some("k-failed"),
        json!({ "title": "failed-first" }),
    )
    .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    assert!(!replayed(&created));
    assert_eq!(keys(&app, "k-failed").await, 1);
}

/// A keyed create from a hook is refused as any nested kernel write is, even when its key would
/// only replay.
#[laravel::test(app = app)]
async fn a_keyed_create_inside_a_kernel_write_is_refused(app: Application) {
    let token = writer(&app, "user:16").await;
    let held = create(
        &app,
        &token,
        "notes",
        Some("k-nest-held"),
        json!({ "title": "nest-held" }),
    )
    .await;
    assert_eq!(held.status(), 201, "{}", held.text());
    let nested = create(&app, &token, "notes", None, json!({ "title": "nest-keyed" })).await;
    assert_eq!(nested.status(), 500, "{}", nested.text());
    assert_eq!(notes_titled(&app, "nest-keyed").await, 0);
    assert_eq!(notes_titled(&app, "nest-held").await, 1);
}

#[laravel::test(app = app)]
async fn a_pruned_create_key_creates_again(app: Application) {
    let token = writer(&app, "user:13").await;
    let body = json!({ "title": "pruned" });
    create(&app, &token, "notes", Some("k-pruned"), body.clone())
        .await
        .assert_status(201);
    app.scope(async || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(std::time::Duration::from_secs(91 * 24 * 3600))
            .unwrap();
        laravel::db::table("backroom_action_keys")
            .filter(laravel::db::col("idempotency_key").eq("k-pruned"))
            .update(laravel::db::values! { created_at: old })
            .await
    })
    .await
    .expect("aged");
    app.command("backroom:prune").await.assert_successful();
    assert_eq!(keys(&app, "k-pruned").await, 0);
    let again = create(&app, &token, "notes", Some("k-pruned"), body).await;
    assert_eq!(again.status(), 201, "{}", again.text());
    assert!(!replayed(&again));
    assert_eq!(notes_titled(&app, "pruned").await, 2);
}

/// A key the ledger no longer holds is a new request to the guardrails too: `backroom:prune`
/// takes the guardrail's claim on the call with the ledger row, so the second create is charged,
/// though the guardrails keep their own claims two days.
#[laravel::test]
async fn a_pruned_create_key_is_charged_again() {
    let app = booted(panel().guardrails(|g| g.mutations_per_hour(5))).await;
    let token = common::token(&app, "agent:pruned", ActorKind::Agent, &["admin"]).await;
    let body = json!({ "title": "pruned-charged" });
    let spent = async || {
        count(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'g.mut'".to_owned(),
        )
        .await
    };
    create(&app, &token, "notes", Some("k-pruned-charged"), body.clone())
        .await
        .assert_status(201);
    assert_eq!(spent().await, 1);
    // A day and a half ago: past `--days 1`, within the guardrails' own two days.
    app.scope(async || {
        let old = laravel::now()
            .timestamp()
            .checked_sub(std::time::Duration::from_secs(36 * 3600))
            .unwrap();
        laravel::db::table("backroom_action_keys")
            .filter(laravel::db::col("idempotency_key").eq("k-pruned-charged"))
            .update(laravel::db::values! { created_at: old })
            .await?;
        laravel::db::table("backroom_quotas")
            .filter(laravel::db::col("name").starts_with("g.key:"))
            .update(laravel::db::values! { count: old.as_second() })
            .await
    })
    .await
    .expect("aged");
    app.command("backroom:prune --days 1").await.assert_successful();
    assert_eq!(keys(&app, "k-pruned-charged").await, 0);
    let again = create(&app, &token, "notes", Some("k-pruned-charged"), body).await;
    assert_eq!(again.status(), 201, "{}", again.text());
    assert!(!replayed(&again));
    assert_eq!(notes_titled(&app, "pruned-charged").await, 2);
    assert_eq!(spent().await, 2, "the second create is charged");
}

// --- Acting -----------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn acting_creates_take_a_key_and_updates_refuse_one(app: Application) {
    let outcome = app
        .scope(async move || {
            let acting = backroom::panel()
                .await?
                .mint(common::admin_agent("acting").await)
                .await?
                .acting;
            let typed = || {
                acting
                    .create::<Note>()
                    .set(Note::title, "acting-typed")
                    .idempotency_key("act-1")
            };
            let first = typed().send().await?;
            let again = typed().send().await?;
            let handle = acting.resource("notes");
            let by_slug = handle.create_keyed(json!({ "title": "acting-slug" }), "act-2").await?;
            let by_slug_again = handle.create_keyed(json!({ "title": "acting-slug" }), "act-2").await?;
            let note = Note::find(first.data["id"].as_i64().expect("an id"))
                .await?
                .expect("the note");
            let update = acting
                .update(&note)
                .set(Note::title, "renamed")
                .idempotency_key("act-3")
                .send()
                .await;
            Ok::<_, BackroomError>((first, again, by_slug, by_slug_again, update))
        })
        .await
        .expect("acting");
    let (first, again, by_slug, by_slug_again, update) = outcome;
    assert!(!first.is_replayed());
    assert!(again.is_replayed());
    assert_eq!(again.data["id"], first.data["id"]);
    assert!(!by_slug.is_replayed());
    assert!(by_slug_again.is_replayed());
    assert_eq!(by_slug_again.data["id"], by_slug.data["id"]);
    assert!(
        matches!(&update, Err(error) if error.code() == "validation_failed"),
        "{update:?}"
    );
    assert_eq!(notes_titled(&app, "acting-typed").await, 1);
    assert_eq!(notes_titled(&app, "acting-slug").await, 1);
    assert_eq!(notes_titled(&app, "renamed").await, 0);
}
