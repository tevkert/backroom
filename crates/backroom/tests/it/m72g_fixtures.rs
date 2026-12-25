//! Memos whose `issue` waits for an approver, for the tests of a request's reason, of taking a
//! request back and of what changed since it was made. Discover with `.discover(MODULE)`.

use std::sync::{LazyLock, Mutex};

use backroom::prelude::*;
use backroom::{ApprovalEvent, BackroomPanel};
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common;
use crate::m18b_impersonation::People;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

pub const API: &str = "/api/admin/v2";

/// A memo. Only admins read `internal`, nobody reads `hidden` in the panel, `masked` is written to
/// logs and snapshots as a marker, and approvers don't see a memo whose status is `private`.
#[model(table = "m72g_memos")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub price: Option<Decimal>,
    pub internal: Option<String>,
    #[serde(skip)]
    pub hidden: Option<String>,
    pub masked: Option<String>,
    pub attachment: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::id);
        f.field(Memo::title);
        f.field(Memo::status);
        f.field(Memo::price);
        f.field(Memo::internal).read_roles(["admin"]);
        f.field(Memo::masked).redact();
        f.field(Memo::attachment).file(Accept::PDF).directory("memos");
        f.field(Memo::created_at).hidden();
        f.field(Memo::updated_at).hidden();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::ALL)
            .scope(["approver"], Ops::READ, field(Memo::status).ne("private"))
    }

    /// Someone with the `unsure` role gets an error, not an answer, when asked what they may read.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        if op == Op::Get && ctx.actor.roles.iter().any(|role| role == "unsure") {
            return Err(BackroomError::Conflict("the access service is away".into()));
        }
        Ok(decided)
    }

    fn actions() -> Actions<Self> {
        actions![issue, stamp, shred, crash, later]
    }
}

/// The same memos, deleted for good.
#[model(table = "m72g_memos")]
#[derive(Admin)]
pub struct Scrap {
    pub id: i64,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for Scrap {
    fn options(o: &mut Options<Self>) {
        o.slug("scraps");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::ALL)
    }
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema, Default)]
pub struct IssueInput {
    /// The app's own reason, which the action keeps.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Issues the memos.
#[backroom::action(mutating, roles("admin", "editor"), approval(by("approver")))]
async fn issue(memos: Targets<Memo>, input: IssueInput) -> backroom::Result<ActionResponse> {
    set_status(memos.keys(), input.reason.as_deref().unwrap_or("issued")).await?;
    Ok(ActionResponse::message("Issued."))
}

/// Stamps the memos at once.
#[backroom::action(mutating, roles("admin", "editor"))]
async fn stamp(memos: Targets<Memo>) -> backroom::Result<ActionResponse> {
    set_status(memos.keys(), "stamped").await?;
    Ok(ActionResponse::message("Stamped."))
}

/// Shreds the memos, which nothing brings back.
#[backroom::action(destructive, roles("admin", "editor"))]
async fn shred(memos: Targets<Memo>) -> backroom::Result<ActionResponse> {
    set_status(memos.keys(), "shredded").await?;
    Ok(ActionResponse::message("Shredded."))
}

/// Writes, then fails.
#[backroom::action(mutating, roles("admin", "editor"), approval(by("approver")))]
async fn crash(memos: Targets<Memo>) -> backroom::Result<ActionResponse> {
    set_status(memos.keys(), "half").await?;
    Err(BackroomError::Conflict("the printer refused".into()))
}

/// Issues the memos in the background.
#[backroom::action(
    mutating,
    roles("admin", "editor"),
    queued,
    max_targets = 1_000,
    approval(by("approver"))
)]
async fn later(memos: Targets<Memo>) -> backroom::Result<ActionResponse> {
    set_status(memos.keys(), "later").await?;
    Ok(ActionResponse::message("Issued later."))
}

async fn set_status(ids: Vec<i64>, status: &str) -> backroom::Result<()> {
    laravel::db::table("m72g_memos")
        .filter(col("id").is_in(ids))
        .update(Values::new().set("status", status.to_owned()))
        .await?;
    Ok(())
}

/// Every event the approval hook heard (tests run concurrently: each reads its own requests').
pub static EVENTS: LazyLock<Mutex<Vec<ApprovalEvent>>> = LazyLock::new(Mutex::default);

pub fn panel(writes: bool) -> BackroomPanel {
    common::panel()
        .discover(MODULE)
        .resource(People::new())
        .impersonation::<common::User>(move |i| i.auth_key(common::User::id).roles(["admin"]).writes(writes))
        .on_approval(|event: ApprovalEvent| async move {
            EVENTS.lock().unwrap().push(event);
            Ok(())
        })
}

pub fn app() -> Application {
    common::configure_with(panel(false)).create()
}

pub fn app_writes() -> Application {
    common::configure_with(panel(true)).create()
}

/// On its own database with a real pool, for the tests that race or commit beside the request.
pub fn on_scratch() -> Application {
    common::configure_scratch(panel(false)).create()
}

/// A memo called `title`; its id.
pub async fn memo(app: &Application, title: &str) -> i64 {
    let title = title.to_owned();
    app.scope(async move || {
        let now = laravel::now().timestamp();
        laravel::db::table("m72g_memos")
            .insert_get_id(
                Values::new()
                    .set("title", title)
                    .set("status", "draft")
                    .set("price", "12.50".parse::<Decimal>().unwrap())
                    .set("internal", "for us")
                    .set("hidden", "h")
                    .set("masked", "m")
                    .set("attachment", "memos/a.pdf")
                    .set("created_at", now)
                    .set("updated_at", now),
                "id",
            )
            .await
    })
    .await
    .expect("memo made")
}

/// Sets `column` of memo `id`.
pub async fn set<T: Into<laravel::db::Value<'static>> + Send + 'static>(
    app: &Application,
    id: i64,
    column: &'static str,
    value: T,
) {
    app.scope(async move || {
        laravel::db::table("m72g_memos")
            .filter(col("id").eq(id))
            .update(Values::new().set(column, value))
            .await
    })
    .await
    .expect("memo changed");
}

pub async fn status(app: &Application, id: i64) -> String {
    app.scope(async move || {
        laravel::db::table("m72g_memos")
            .filter(col("id").eq(id))
            .value::<String>("status")
            .await
    })
    .await
    .expect("read")
    .expect("a memo")
}

/// `POST …/memos/actions/{action}` on `ids`, with `extra` beside the targets.
pub async fn run(app: &Application, token: &str, action: &str, ids: &[i64], extra: Value) -> TestResponse {
    let mut body = json!({ "target_ids": ids });
    for (key, value) in extra.as_object().expect("an object") {
        body[key] = value.clone();
    }
    app.post(format!("{API}/resources/memos/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

/// A request that waits: its ID.
pub async fn asked(app: &Application, token: &str, action: &str, ids: &[i64], extra: Value) -> String {
    let reply = run(app, token, action, ids, extra).await;
    assert_eq!(reply.status(), 202, "{}", reply.text());
    reply.json()["approval_id"].as_str().expect("an approval").to_owned()
}

/// `GET /approvals/{id}` as `token`.
pub async fn view(app: &Application, token: &str, id: &str) -> Value {
    let reply = app.get(format!("{API}/approvals/{id}")).token(token).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    reply.json()["data"].clone()
}

/// `POST /approvals/{id}/{verb}` as `token`.
pub async fn decide(app: &Application, token: &str, id: &str, verb: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/{verb}"))
        .token(token)
        .json(json!({}))
        .await
}

pub async fn person(app: &Application, id: &str, role: &str) -> String {
    common::token(app, id, ActorKind::Human, &[role]).await
}

/// The outcomes of the audit rows of `event` about request `id`, oldest first.
pub async fn audited(app: &Application, event: &str, id: &str) -> Vec<String> {
    let (event, id) = (event.to_owned(), id.to_owned());
    app.scope(async move || {
        let rows = laravel::db::table("backroom_audit_logs")
            .select(["outcome"])
            .filter(col("event").eq(event) & col("record_id").eq(id))
            .into_query()
            .select()
            .await?;
        rows.iter()
            .map(|row| row.try_get::<String>(0))
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("audit read")
}
