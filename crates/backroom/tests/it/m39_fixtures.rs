//! Governed bulk imports: an `orders` resource that imports in every mode, matched on its unique
//! `number`, and helpers to upload a file, run the check and the commit, and read their runs.
//! Discover with `.discover(m39_fixtures::MODULE)`.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::db::col;
use laravel::model::model;
use laravel::numeric::Decimal;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

/// The bearer API mount.
pub const API: &str = "/api/admin/v2";

/// An order: `number` is unique; clerks write only the `n` region's orders; `secret` is the
/// admins'; `note` is read-only to clerks; `pin` is write-only.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub total: Option<Decimal>,
    pub note: Option<String>,
    pub paid: bool,
    pub shipped_at: Option<Timestamp>,
    pub secret: Option<String>,
    pub region: String,
    #[serde(skip)]
    pub pin: Option<laravel::hash::PasswordHash>,
    pub meta: Option<Value>,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.slug("orders");
        o.import(|i| {
            i.modes(ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT)
                .match_on(Order::number)
                .roles(["admin", "clerk"])
                .chunk(10)
                .human_only();
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Order::number).filterable(true).rules(rules![unique]);
        f.field(Order::quantity).rules(rules![min(1)]);
        f.field(Order::paid).default(false);
        f.field(Order::note).write_roles(["admin"]);
        f.field(Order::secret).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Order::pin).password();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["clerk"], Ops::READ)
            .scope(["clerk"], Ops::WRITE, field(Order::region).eq("n"))
    }

    /// `user:grant*` writes the `n` region's orders while `m39_grants` names them, read on every
    /// check (a table another session changes), and nothing once it doesn't.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let actor = ctx.actor.id.clone();
        if !actor.starts_with("user:grant") || matches!(op, Op::Get | Op::List) {
            return Ok(decided);
        }
        let granted = laravel::db::table("m39_grants")
            .filter(col("actor").eq(actor))
            .count()
            .await?;
        Ok(if granted > 0 {
            Access::Scope(FilterExpr::eq("region", "n"))
        } else {
            Access::Deny
        })
    }
}

/// The panel with this module's resource.
pub fn panel() -> BackroomPanel {
    common::panel().discover(MODULE)
}

/// The test application.
pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// Fakes laravel's default `local` disk for `app`, where uploads and artifacts go (hold it for
/// the test).
pub async fn fake_local(app: &Application) -> laravel::storage::FakeDisk {
    app.scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked")
}

/// An admin's bearer token (`user:1`).
pub async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// A clerk's bearer token (`user:clerk`).
pub async fn clerk(app: &Application) -> String {
    common::token(app, "user:clerk", ActorKind::Human, &["clerk"]).await
}

/// Seeds orders `(number, status, quantity, region)`; returns their ids.
pub async fn seed(app: &Application, rows: &[(&str, &str, i64, &str)]) -> Vec<i64> {
    let rows: Vec<(String, String, i64, String)> = rows
        .iter()
        .map(|(number, status, quantity, region)| {
            (
                (*number).to_owned(),
                (*status).to_owned(),
                *quantity,
                (*region).to_owned(),
            )
        })
        .collect();
    app.scope(async move || {
        let mut ids = Vec::new();
        for (number, status, quantity, region) in rows {
            ids.push(
                laravel::db::table("m39_orders")
                    .insert_get_id(
                        laravel::db::values! {
                            number: number,
                            status: status,
                            quantity: quantity,
                            region: region,
                            paid: false,
                        },
                        "id",
                    )
                    .await?,
            );
        }
        Ok::<_, laravel::Error>(ids)
    })
    .await
    .expect("seeded orders")
}

/// The orders as `(number, status, quantity)`, by number.
pub async fn orders(app: &Application) -> Vec<(String, String, i64)> {
    app.scope(async || {
        laravel::db::table("m39_orders")
            .select([col("number"), col("status"), col("quantity")])
            .order_by(col("number").asc())
            .get::<(String, String, i64)>()
            .await
    })
    .await
    .expect("orders")
}

/// `multipart/form-data` of an upload of `bytes` as `name` to `field` of `slug`.
pub fn form(slug: &str, field: &str, name: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    const BOUNDARY: &str = "m39-boundary-5c2e";
    let mut body = Vec::new();
    for (part, value) in [("resource", slug), ("field", field)] {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{part}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

/// Posts an upload of `bytes` as `name` to `field` of `slug`.
pub async fn post_upload(
    app: &Application,
    token: &str,
    slug: &str,
    field: &str,
    name: &str,
    bytes: &[u8],
) -> TestResponse {
    let (content_type, body) = form(slug, field, name, bytes);
    app.post(format!("{API}/uploads"))
        .token(token)
        .header("content-type", content_type)
        .body(body)
        .await
}

/// Uploads `bytes` as `name` for `slug`'s check; returns the upload's token.
pub async fn upload_to(app: &Application, token: &str, slug: &str, name: &str, bytes: &[u8]) -> String {
    let response = post_upload(app, token, slug, "@import_check.file", name, bytes).await;
    assert_eq!(response.status(), 201, "{}", response.json());
    response.json()["upload"].as_str().expect("an upload token").to_owned()
}

/// Uploads `bytes` as `name` for the orders' check; returns the upload's token.
pub async fn upload(app: &Application, token: &str, name: &str, bytes: &[u8]) -> String {
    upload_to(app, token, "orders", name, bytes).await
}

/// Runs `action` of `slug` with `input`.
pub async fn act_on(app: &Application, token: &str, slug: &str, action: &str, input: Value) -> TestResponse {
    app.post(format!("{API}/resources/{slug}/actions/{action}"))
        .token(token)
        .json(json!({ "input": input }))
        .await
}

/// Runs `action` of `orders` with `input`.
pub async fn act(app: &Application, token: &str, action: &str, input: Value) -> TestResponse {
    act_on(app, token, "orders", action, input).await
}

/// Uploads `bytes` as `name` and runs `slug`'s check with `input` (plus the file).
pub async fn check_on(
    app: &Application,
    token: &str,
    slug: &str,
    name: &str,
    bytes: &[u8],
    mut input: Value,
) -> TestResponse {
    let upload = upload_to(app, token, slug, name, bytes).await;
    input["file"] = json!({ "upload": upload });
    act_on(app, token, slug, "@import_check", input).await
}

/// Uploads `bytes` as `name` and runs the orders' check with `input` (plus the file).
pub async fn check(app: &Application, token: &str, name: &str, bytes: &[u8], input: Value) -> TestResponse {
    check_on(app, token, "orders", name, bytes, input).await
}

/// The run `id` as `token` sees it.
pub async fn run(app: &Application, token: &str, id: &str) -> Value {
    let response = app.get(format!("{API}/runs/{id}")).token(token).await;
    response.assert_ok();
    response.json()["data"].clone()
}

/// The run id of a queued reply.
pub fn run_id(reply: &TestResponse) -> String {
    let body = reply.json();
    body["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a run receipt: {body}"))
        .to_owned()
}

/// Checks `bytes` on `slug` and returns the finished check run as `token` sees it.
pub async fn checked_on(app: &Application, token: &str, slug: &str, name: &str, bytes: &[u8], input: Value) -> Value {
    let reply = check_on(app, token, slug, name, bytes, input).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    run(app, token, &run_id(&reply)).await
}

/// Checks `bytes` on the orders and returns the finished check run as `token` sees it.
pub async fn checked(app: &Application, token: &str, name: &str, bytes: &[u8], input: Value) -> Value {
    checked_on(app, token, "orders", name, bytes, input).await
}

/// Requests a commit of check `check` on `slug`.
pub async fn request_commit(app: &Application, token: &str, slug: &str, check: &str) -> TestResponse {
    act_on(app, token, slug, "@import", json!({ "check": check })).await
}

/// Commits check `check` on `slug` as `token`; returns the finished run as `token` sees it.
pub async fn commit_on(app: &Application, token: &str, slug: &str, check: &str) -> Value {
    let reply = request_commit(app, token, slug, check).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    run(app, token, &run_id(&reply)).await
}

/// Commits check `check` on the orders as `token`; returns the finished run as `token` sees it.
pub async fn commit(app: &Application, token: &str, check: &str) -> Value {
    commit_on(app, token, "orders", check).await
}

/// The run's id.
pub fn id(run: &Value) -> &str {
    run["id"].as_str().unwrap_or_else(|| panic!("a run: {run}"))
}

/// How many audit rows have `event` (and, with `Some`, `outcome`).
pub async fn audits(app: &Application, event: &str, outcome: Option<&str>) -> i64 {
    let outcome = outcome.map_or_else(String::new, |outcome| format!(" AND outcome = '{outcome}'"));
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE event = '{event}'{outcome}"),
    )
    .await
}

/// The orders' row count.
pub async fn order_count(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM m39_orders").await
}
