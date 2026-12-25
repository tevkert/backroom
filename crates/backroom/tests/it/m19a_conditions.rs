//! Dependent fields in the kernel: the rule, the write pipeline's
//! controller and dependent checks, refusals and their order, no value oracle, the rule under
//! the lock, and the parity fixture. Like `w_pipeline`, each test has its own file-backed SQLite
//! database with a real pool, so two requests' transactions overlap.
//!
//! The bearer API and MCP are asserted here; the session API's leg is at the end, with the other
//! surfaces.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use backroom::fields::when;
use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use backroom::testing::{WritePoint, WriteStep, WriteWork};
use laravel::db::{Values, col};
use laravel::model::{BelongsToMany, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

const API: &str = "/api/admin/v2";

// --- fixtures -------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    Pending,
    #[schemars(title = "Refunded")]
    Refunded,
    Shipped,
}

#[model(table = "c_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {}

/// An order: a gift message used only for gifts (cleared when hidden), a note only admins read, a
/// refund reason required when refunded, and controllers of each kind the subset takes.
#[model(table = "c_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub title: String,
    pub tenant_id: i64,
    pub gift: bool,
    pub gift_message: Option<String>,
    pub extra_note: Option<String>,
    pub status: OrderStatus,
    pub refund_reason: Option<String>,
    pub weight: Option<f64>,
    pub handling: Option<String>,
    pub wrapped: Option<bool>,
    pub wrap_note: Option<String>,
    pub priority: Option<i32>,
    pub rush_note: Option<String>,
    pub vip: Option<bool>,
    pub vip_note: Option<String>,
    /// A wide integer that only a presence clause reads.
    pub serial: Option<i64>,
    pub serial_note: Option<String>,
    #[belongs_to_many(table = "c_order_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::title);
        f.field(Order::tenant_id).default(1);
        f.field(Order::gift).default(false);
        f.field(Order::gift_message)
            .write_roles(["admin"])
            .visible_when(field(Order::gift).eq(true))
            .clear_when_hidden();
        f.field(Order::extra_note)
            .read_roles(["admin"])
            .visible_when(field(Order::gift).eq(true));
        f.field(Order::status).default(OrderStatus::Pending);
        f.field(Order::refund_reason)
            .write_roles(["admin"])
            .visible_when(field(Order::status).eq(OrderStatus::Refunded))
            .required(true);
        f.field(Order::handling)
            .visible_when(field(Order::weight).is_not_null());
        f.field(Order::wrap_note).visible_when(field(Order::wrapped).eq(true));
        f.field(Order::rush_note)
            .visible_when(field(Order::priority).is_in([1, 2]));
        // A controller nobody writes, and one hidden on create.
        f.field(Order::priority).hide_on_create();
        f.field(Order::vip).label("VIP").read_only();
        f.field(Order::vip_note).visible_when(field(Order::vip).eq(true));
        f.field(Order::serial);
        f.field(Order::serial_note)
            .visible_when(field(Order::serial).is_not_null());
        f.many(Order::tags).write_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::WRITE)
    }

    /// `user:writer*`: writes anywhere, reads tenant 1. `user:scoped*`: tenant 1 for everything.
    /// `user:blind*`: writes, never reads. `user:grant*`: reads what `c_grants` says now.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let id = ctx.actor.id.clone();
        let reading = matches!(op, Op::Get | Op::List);
        if id.starts_with("user:writer") {
            return Ok(if reading { tenant(1) } else { Access::Allow });
        }
        if id.starts_with("user:scoped") {
            return Ok(tenant(1));
        }
        if id.starts_with("user:blind") {
            return Ok(if reading { Access::Deny } else { Access::Allow });
        }
        if id.starts_with("user:grant") {
            return Ok(match (mode(&id).await?.as_deref(), reading) {
                (Some("tenant2"), true) => tenant(2),
                _ => Access::Allow,
            });
        }
        Ok(decided)
    }

    /// Hooks keyed by the title they write: `late` flips the `gift` controller, `vanish` deletes
    /// the row, `flip-away` flips `gift` and moves the row to tenant 2, `away` only moves it.
    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        let row = || laravel::db::table("c_orders").filter(col("id").eq(after.id));
        match after.title.as_str() {
            "late" => {
                row().update(Values::new().set("gift", !after.gift)).await?;
            }
            "vanish" => {
                row().delete().await?;
            }
            "flip-away" => {
                row()
                    .update(Values::new().set("gift", !after.gift).set("tenant_id", 2_i64))
                    .await?;
            }
            "away" => {
                row().update(Values::new().set("tenant_id", 2_i64)).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A tag attached to `relabel` flips its `gift` controller (a delta-only write, V4).
    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        if parent.title == "relabel" {
            laravel::db::table("c_orders")
                .filter(col("id").eq(parent.id))
                .update(Values::new().set("gift", !parent.gift))
                .await?;
        }
        Ok(())
    }
}

/// A non-nullable text controller with a declared default, and a dependent
/// required while it is set.
#[model(table = "c_codes")]
#[derive(Admin)]
pub struct Coded {
    pub id: i64,
    pub title: String,
    pub code: String,
    pub code_note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Coded {
    fn fields(f: &mut Fields<Self>) {
        f.field(Coded::title);
        f.field(Coded::code).default("abc");
        f.field(Coded::code_note)
            .visible_when(field(Coded::code).is_not_null())
            .required(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

fn tenant(id: i64) -> Access {
    Access::Scope(FilterExpr::eq("tenant_id", id))
}

/// The mode `c_grants` gives `actor` now, if any.
async fn mode(actor: &str) -> Result<Option<String>, BackroomError> {
    let rows = laravel::db::table("c_grants")
        .select(["mode"])
        .filter(col("actor").eq(actor.to_owned()))
        .into_query()
        .select()
        .await?;
    match rows.first() {
        Some(row) => Ok(Some(row.try_get::<String>(0)?)),
        None => Ok(None),
    }
}

fn app() -> Application {
    common::configure_scratch(
        BackroomPanel::new("m19a-conditions")
            // Phase D: every session user is an admin (the session API legs).
            .actor_resolver(|user_id: Value| async move {
                Ok(Some(
                    common::token_user(user_id)
                        .await?
                        .unwrap_or_else(|| ResolvedHuman::new(["admin"])),
                ))
            })
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

/// Migrates and seeds: 1 `one` (a gift with a message), 2 `two` (no gift), both tenant 1 and
/// differing only in what a clerk can't read; 3 `three` and 4 `four` alike in tenant 2; 5 `relabel`
/// (a gift); tags 1 and 2; `user:grant` reads everything. Returns an admin's token.
async fn setup(app: &Application) -> String {
    use laravel::testing::MakesConsoleRequests;

    app.command("migrate").await.assert_successful();
    app.scope(async || {
        for (title, tenant, gift, message, extra) in [
            ("one", 1_i64, true, Some("hello"), "secret-a"),
            ("two", 1, false, None, "secret-b"),
            ("three", 2, true, Some("hello"), "secret-a"),
            ("four", 2, false, None, "secret-b"),
            ("relabel", 1, true, Some("hello"), "secret-a"),
        ] {
            laravel::db::table("c_orders")
                .insert(
                    Values::new()
                        .set("title", title.to_owned())
                        .set("tenant_id", tenant)
                        .set("gift", gift)
                        .set("gift_message", message.map(str::to_owned))
                        .set("extra_note", extra.to_owned()),
                )
                .await?;
        }
        for name in ["one", "two"] {
            laravel::db::table("c_tags")
                .insert(Values::new().set("name", name.to_owned()))
                .await?;
        }
        laravel::db::table("c_grants")
            .insert(
                Values::new()
                    .set("actor", "user:grant".to_owned())
                    .set("mode", "all".to_owned()),
            )
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seed");
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn patch(app: &Application, token: &str, id: i64, body: Value, version: Option<&str>) -> TestResponse {
    let request = app
        .patch(format!("{API}/resources/orders/records/{id}"))
        .token(token)
        .json(body);
    match version {
        Some(version) => request.header("if-match", version).await,
        None => request.await,
    }
}

async fn create(app: &Application, token: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/orders"))
        .token(token)
        .json(body)
        .await
}

/// One order as stored (the columns the tests read).
async fn stored(app: &Application, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table("c_orders")
            .select([
                "title",
                "tenant_id",
                "gift",
                "gift_message",
                "status",
                "refund_reason",
                "weight",
                "wrapped",
            ])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let Some(row) = rows.first() else {
            return Ok::<_, laravel::Error>(Value::Null);
        };
        Ok(json!({
            "title": row.try_get::<String>(0)?,
            "tenant_id": row.try_get::<i64>(1)?,
            "gift": row.try_get::<bool>(2)?,
            "gift_message": row.try_get::<Option<String>>(3)?,
            "status": row.try_get::<String>(4)?,
            "refund_reason": row.try_get::<Option<String>>(5)?,
            "weight": row.try_get::<Option<f64>>(6)?,
            "wrapped": row.try_get::<Option<bool>>(7)?,
        }))
    })
    .await
    .expect("stored row")
}

async fn order_count(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM c_orders").await
}

/// The audit rows of `event` on orders, oldest first: `{ outcome, actor, before, after }`.
async fn audits(app: &Application, event: &'static str) -> Vec<Value> {
    app.scope(async move || {
        let rows = laravel::db::table("backroom_audit_logs")
            .select(["outcome", "actor_id", "before", "after"])
            .filter(col("event").eq(event.to_owned()))
            .filter(col("resource_slug").eq("orders".to_owned()))
            .order_by(col("id").asc())
            .into_query()
            .select()
            .await?;
        // JSON columns decode as JSON on every database (text on SQLite, `json` on servers).
        let json = |value: Option<Value>| value.unwrap_or(Value::Null);
        rows.iter()
            .map(|row| {
                Ok(json!({
                    "outcome": row.try_get::<String>(0)?,
                    "actor": row.try_get::<String>(1)?,
                    "before": json(row.try_get::<Option<Value>>(2)?),
                    "after": json(row.try_get::<Option<Value>>(3)?),
                }))
            })
            .collect::<laravel::Result<Vec<_>>>()
    })
    .await
    .expect("audit rows")
}

async fn denials(app: &Application, actor: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied' AND actor_id = '{actor}'"),
    )
    .await
}

async fn links(app: &Application, order: i64) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM c_order_tag WHERE order_id = {order}"),
    )
    .await
}

/// A response with its trace id taken out, for byte-identical comparisons.
fn untraced(response: &TestResponse) -> (u16, Value) {
    let mut body = response.json();
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    (response.status().as_u16(), body)
}

/// Asserts the standard `500`: "Server error.", no field named.
fn assert_server_error(response: &TestResponse) {
    response.assert_status(500);
    let error = &response.json()["error"];
    assert_eq!(error["message"], "Server error.", "{}", response.text());
    assert!(error.get("fields").is_none(), "{}", response.text());
}

fn work<F, Fut>(f: F) -> WriteWork
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = backroom::Result<()>> + Send + 'static,
{
    Arc::new(move || Box::pin(f()))
}

const WAIT: Duration = Duration::from_millis(400);

async fn within(wait: impl Future<Output = ()>, what: &str) -> backroom::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .map_err(|_| BackroomError::Internal(format!("timed out waiting for {what}")))
}

/// `w_pipeline`'s barrier between a write holding the row lock and a second write on that row.
#[derive(Clone, Default)]
struct Hold {
    locked: Arc<Notify>,
    arrived: Arc<Notify>,
    passed: Arc<AtomicBool>,
}

impl Hold {
    fn holder(&self) -> WriteWork {
        let this = self.clone();
        Arc::new(move || {
            let this = this.clone();
            Box::pin(async move {
                this.locked.notify_one();
                within(this.arrived.notified(), "the waiter at BeforeLock").await?;
                tokio::time::sleep(WAIT).await;
                if this.passed.load(Ordering::SeqCst) {
                    return Err(BackroomError::Internal(
                        "the waiter passed the lock while it was held".into(),
                    ));
                }
                Ok(())
            })
        })
    }

    async fn after_locked<F: Future>(&self, request: F) -> F::Output {
        within(self.locked.notified(), "the holder to hold the lock")
            .await
            .expect("the holder holds the lock");
        let this = self.clone();
        let arrive = work(move || {
            let this = this.clone();
            async move {
                this.arrived.notify_one();
                Ok(())
            }
        });
        let passed = Arc::clone(&self.passed);
        let pass = work(move || {
            let passed = Arc::clone(&passed);
            async move {
                passed.store(true, Ordering::SeqCst);
                Ok(())
            }
        });
        backroom::testing::at_write_points(
            vec![(WritePoint::BeforeLock, arrive), (WritePoint::AfterLock, pass)],
            request,
        )
        .await
    }

    async fn holding<F: Future>(&self, request: F) -> F::Output {
        backroom::testing::at_write_point(WritePoint::BeforeCommit, self.holder(), request).await
    }
}

// --- The rule -------------------------------------------------------------------------------------

/// 8(a): a value for a hidden field is `422` "Only used when Gift is Yes." on the bearer API and
/// MCP; `null` is accepted.
#[laravel::test(app = app)]
async fn a_value_for_a_hidden_field_is_refused_and_null_is_accepted(app: Application) {
    let admin = setup(&app).await;
    let refused = patch(&app, &admin, 2, json!({ "gift_message": "Happy birthday" }), None).await;
    refused.assert_status(422);
    assert_eq!(
        common::english(&untraced(&refused).1),
        json!({ "error": {
            "code": "validation_failed",
            "message": "The given data was invalid.",
            "fields": { "gift_message": ["Only used when Gift is Yes."] },
        } })
    );
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let result = common::mcp_call(
        &app,
        &bot,
        "orders_update",
        json!({ "id": 2, "gift_message": "Happy birthday" }),
    )
    .await;
    assert_eq!(result["error"]["code"], "validation_failed", "{result}");
    assert_eq!(
        result["error"]["fields"],
        json!({ "gift_message": ["Only used when Gift is Yes."] })
    );
    patch(&app, &admin, 2, json!({ "gift_message": null }), None)
        .await
        .assert_ok();
    assert_eq!(stored(&app, 2).await["gift_message"], Value::Null);
}

/// 8(b): a shown required field whose effective value is `null` or `""` is `422`, also when only
/// the controller was sent.
#[laravel::test(app = app)]
async fn a_shown_required_field_needs_a_value_even_when_only_the_controller_is_sent(app: Application) {
    let admin = setup(&app).await;
    for body in [
        json!({ "status": "refunded" }),
        json!({ "status": "refunded", "refund_reason": "" }),
        json!({ "status": "refunded", "refund_reason": null }),
    ] {
        let response = patch(&app, &admin, 1, body.clone(), None).await;
        response.assert_status(422);
        assert_eq!(
            response.json()["error"]["fields"],
            json!({ "refund_reason": ["This field is required."] }),
            "{body}"
        );
    }
    patch(
        &app,
        &admin,
        1,
        json!({ "status": "refunded", "refund_reason": "Broken" }),
        None,
    )
    .await
    .assert_ok();
    // Already refunded: emptying the reason alone is refused too.
    let emptied = patch(&app, &admin, 1, json!({ "refund_reason": "" }), None).await;
    emptied.assert_status(422);
    assert_eq!(stored(&app, 1).await["refund_reason"], "Broken");
}

/// 8(c): `clear_when_hidden` nulls the field when a write hides it, and `resource.updated` shows it
/// changed.
#[laravel::test(app = app)]
async fn clear_when_hidden_nulls_the_field_and_the_audit_shows_it(app: Application) {
    let admin = setup(&app).await;
    let response = patch(&app, &admin, 1, json!({ "gift": false }), None).await;
    response.assert_ok();
    assert_eq!(
        response.json()["data"]["gift_message"],
        Value::Null,
        "{}",
        response.text()
    );
    assert_eq!(stored(&app, 1).await["gift_message"], Value::Null);
    let updated = audits(&app, "resource.updated").await;
    assert_eq!(updated.len(), 1, "{updated:?}");
    assert_eq!(updated[0]["before"]["gift_message"], "hello");
    assert_eq!(updated[0]["after"]["gift_message"], Value::Null);
}

/// 8(d): an update that sends neither the field nor a controller never checks it, so legacy
/// hidden-but-set data survives.
#[laravel::test(app = app)]
async fn an_unrelated_edit_never_checks_legacy_hidden_data(app: Application) {
    let admin = setup(&app).await;
    app.scope(async || {
        laravel::db::table("c_orders")
            .filter(col("id").eq(2_i64))
            .update(
                Values::new()
                    .set("gift_message", "legacy".to_owned())
                    .set("status", "refunded".to_owned()),
            )
            .await
    })
    .await
    .expect("legacy row");
    patch(&app, &admin, 2, json!({ "title": "renamed" }), None)
        .await
        .assert_ok();
    let row = stored(&app, 2).await;
    assert_eq!(
        (&row["title"], &row["gift_message"], &row["refund_reason"]),
        (&json!("renamed"), &json!("legacy"), &Value::Null)
    );
}

/// 8(e): the write schemas don't list a conditional field as required and keep it nullable,
/// `required_when_visible` is published, and `abilities.create` ignores the field.
#[laravel::test(app = app)]
async fn schemas_keep_conditional_fields_optional_and_nullable(app: Application) {
    let admin = setup(&app).await;
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let schema = app.get(format!("{API}/schema")).token(&clerk).await.json();
    let orders = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .cloned()
        .expect("orders");
    let reason = orders["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "refund_reason")
        .cloned()
        .expect("refund_reason");
    assert_eq!(reason["x-admin"]["required"], false);
    assert_eq!(reason["x-admin"]["required_when_visible"], true);
    assert_eq!(reason["x-admin"]["clear_when_hidden"], false);
    assert_eq!(
        reason["x-admin"]["visible_when"],
        json!({ "op": "eq", "col": "status", "val": "refunded" })
    );
    assert_eq!(
        orders["abilities"]["create"], true,
        "the clerk can't write the conditional required field, and can still create: {orders}"
    );
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    for name in ["orders_create", "orders_update"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name}"));
        let input = &tool["inputSchema"];
        let required: Vec<&str> = input["required"]
            .as_array()
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        assert!(!required.contains(&"refund_reason"), "{name}: {input}");
        let types = input["properties"]["refund_reason"].to_string();
        assert!(types.contains("null"), "{name} keeps it nullable: {types}");
    }
    let _ = admin;
}

/// 8(f): an omitted controller on create is its declared default (`gift`: `false`).
#[laravel::test(app = app)]
async fn an_omitted_controller_uses_its_declared_default_on_create(app: Application) {
    let admin = setup(&app).await;
    let before = order_count(&app).await;
    let refused = create(
        &app,
        &admin,
        json!({ "title": "new", "wrapped": false, "gift_message": "Hi" }),
    )
    .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["fields"],
        json!({ "gift_message": ["Only used when Gift is Yes."] })
    );
    create(
        &app,
        &admin,
        json!({ "title": "new", "wrapped": false, "gift": true, "gift_message": "Hi" }),
    )
    .await
    .assert_status(201);
    assert_eq!(order_count(&app).await, before + 1);
}

// --- A hook that changes a controller -----------------------------------------------------------------

/// An unrelated PATCH whose trigger flips a controller answers `500` and rolls back.
#[laravel::test(app = app)]
async fn an_unrelated_edit_whose_trigger_flips_a_controller_is_a_server_error(app: Application) {
    crate::skip_on!(MySql, "a MySQL trigger can't update its own table");
    let admin = setup(&app).await;
    let response = patch(&app, &admin, 1, json!({ "title": "flip" }), None).await;
    assert_server_error(&response);
    let row = stored(&app, 1).await;
    assert_eq!((&row["title"], &row["gift"]), (&json!("one"), &json!(true)));
}

/// A late hook that changes a controller answers `500` and rolls back.
#[laravel::test(app = app)]
async fn a_late_hook_that_changes_a_controller_is_a_server_error(app: Application) {
    let admin = setup(&app).await;
    let response = patch(&app, &admin, 1, json!({ "title": "late" }), None).await;
    assert_server_error(&response);
    assert_eq!(stored(&app, 1).await["title"], "one");
}

/// An omitted controller backed by a SQL `DEFAULT TRUE` answers `500` on create; sent, it commits.
#[laravel::test(app = app)]
async fn an_omitted_controller_with_a_sql_default_is_a_server_error_on_create(app: Application) {
    let admin = setup(&app).await;
    let before = order_count(&app).await;
    assert_server_error(&create(&app, &admin, json!({ "title": "defaulted" })).await);
    assert_eq!(order_count(&app).await, before, "rolled back");
    let created = create(&app, &admin, json!({ "title": "sent", "wrapped": true })).await;
    created.assert_status(201);
    assert_eq!(order_count(&app).await, before + 1);
}

/// A trigger that restores a cleared value answers `422` keyed on the dependent, and rolls back;
/// when the final row fails the scoped `Get`, the same case answers the generic `422` with no keys.
#[laravel::test(app = app)]
async fn a_trigger_that_restores_a_cleared_value_is_refused(app: Application) {
    crate::skip_on!(MySql, "a MySQL trigger can't update its own table");
    let admin = setup(&app).await;
    let response = patch(&app, &admin, 1, json!({ "gift": false, "title": "restore" }), None).await;
    response.assert_status(422);
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "gift_message": ["The database changed this field while saving, so nothing was saved."] })
    );
    let row = stored(&app, 1).await;
    assert_eq!(
        (&row["title"], &row["gift"], &row["gift_message"]),
        (&json!("one"), &json!(true), &json!("hello"))
    );
    let writer = common::token(&app, "user:writer", ActorKind::Human, &["admin"]).await;
    let away = patch(
        &app,
        &writer,
        1,
        json!({ "gift": false, "title": "restore-away" }),
        None,
    )
    .await;
    away.assert_status(422);
    // The generic `422` names no key: an empty `fields` map isn't rendered.
    assert_eq!(
        common::english(&untraced(&away).1),
        json!({ "error": {
            "code": "validation_failed",
            "message": "The given data was invalid.",
        } })
    );
    assert_eq!(stored(&app, 1).await["tenant_id"], 1, "rolled back");
}

/// A hook that deletes the row answers `500` and rolls back.
#[laravel::test(app = app)]
async fn a_hook_that_deletes_the_row_is_a_server_error(app: Application) {
    let admin = setup(&app).await;
    assert_server_error(&patch(&app, &admin, 1, json!({ "title": "vanish" }), None).await);
    assert_eq!(stored(&app, 1).await["title"], "one");
}

/// The codec round trip, with no trigger: a `Float` controller sent as `1` (read back as `1.0`)
/// and an enum controller compare equal in their stored form, and the write commits.
#[laravel::test(app = app)]
async fn the_storage_codec_compares_a_float_and_an_enum_as_stored(app: Application) {
    let admin = setup(&app).await;
    let response = patch(
        &app,
        &admin,
        1,
        json!({ "weight": 1, "handling": "Fragile", "status": "shipped" }),
        None,
    )
    .await;
    response.assert_ok();
    let row = stored(&app, 1).await;
    assert_eq!((&row["weight"], &row["status"]), (&json!(1.0), &json!("shipped")));
}

/// The order: a hook that both flips a controller and moves the row out of the `Update` scope
/// answers the controller-changed `500`, not the write-scope `403`.
#[laravel::test(app = app)]
async fn a_controller_flip_wins_over_leaving_the_update_scope(app: Application) {
    let _ = setup(&app).await;
    let scoped = common::token(&app, "user:scoped", ActorKind::Human, &["admin"]).await;
    assert_server_error(&patch(&app, &scoped, 1, json!({ "title": "flip-away" }), None).await);
    assert_eq!(stored(&app, 1).await["tenant_id"], 1);
}

/// The conditional case: a delta-only write whose relation hook changes a
/// controller answers the controller-changed `500` against the locked `before`, and rolls back; the save doesn't run.
#[laravel::test(app = app)]
async fn w6_9c_a_relation_hook_that_changes_a_controller_on_a_delta_only_write_is_a_server_error(app: Application) {
    let admin = setup(&app).await;
    let (response, steps) =
        backroom::testing::write_steps(patch(&app, &admin, 5, json!({ "tags": { "add": [1] } }), None)).await;
    assert_server_error(&response);
    assert!(
        !steps.iter().any(|step| matches!(step, WriteStep::Cleared(_))),
        "the clearing step doesn't run on a delta-only write: {steps:?}"
    );
    assert_eq!(links(&app, 5).await, 0, "the delta rolled back");
    assert_eq!(stored(&app, 5).await["gift"], true);
    // Without the hook's change, a delta-only write commits.
    patch(&app, &admin, 1, json!({ "tags": { "add": [1] } }), None)
        .await
        .assert_ok();
    assert_eq!(links(&app, 1).await, 1);
}

// --- Refusals and order ---------------------------------------------------------------------------

/// An actor who may write `gift` but not `gift_message`, hiding a set `gift_message` that clears
/// when hidden, gets `403` with a denied row, and nothing is written.
#[laravel::test(app = app)]
async fn a_clear_the_actor_cant_make_is_refused(app: Application) {
    let _ = setup(&app).await;
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let response = patch(&app, &clerk, 1, json!({ "gift": false }), None).await;
    response.assert_status(403);
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "gift_message": ["You can't change this field."] })
    );
    assert_eq!(denials(&app, "user:clerk").await, 1);
    let row = stored(&app, 1).await;
    assert_eq!((&row["gift"], &row["gift_message"]), (&json!(true), &json!("hello")));
}

/// A stale form gets `409` before any condition `422`.
#[laravel::test(app = app)]
async fn w6_6_a_stale_version_answers_409_before_a_condition_422(app: Application) {
    let admin = setup(&app).await;
    let stale = app
        .get(format!("{API}/resources/orders/records/2"))
        .token(&admin)
        .await
        .json()["version"]
        .as_str()
        .expect("version")
        .to_owned();
    patch(&app, &admin, 2, json!({ "title": "moved on" }), None)
        .await
        .assert_ok();
    let response = patch(&app, &admin, 2, json!({ "gift_message": "Hi" }), Some(&stale)).await;
    response.assert_status(409);
    assert_eq!(response.json()["error"]["code"], "record_changed");
    patch(&app, &admin, 2, json!({ "gift_message": "Hi" }), None)
        .await
        .assert_status(422);
}

// --- No value oracle ------------------------------------------------------------------------------

/// Two requests on the paired rows, as `(status, body without the trace id)`.
async fn paired(app: &Application, token: &str, ids: [i64; 2], body: Value) -> [(u16, Value); 2] {
    let first = patch(app, token, ids[0], body.clone(), None).await;
    let second = patch(app, token, ids[1], body, None).await;
    [untraced(&first), untraced(&second)]
}

/// A dependent-only write (the field, no controller) by an actor without `Op::Get` is the same
/// `403` whatever the row holds, audited as denied, for a clearing field and a plain one.
#[laravel::test(app = app)]
async fn a_write_that_reads_a_stored_controller_needs_get_whatever_the_row_holds(app: Application) {
    let _ = setup(&app).await;
    let blind = common::token(&app, "user:blind", ActorKind::Human, &["admin"]).await;
    for body in [json!({ "gift_message": "Hi" }), json!({ "extra_note": "Hi" })] {
        let [first, second] = paired(&app, &blind, [1, 2], body.clone()).await;
        assert_eq!(first, second, "{body}");
        assert_eq!(first.0, 403, "{first:?}");
        assert_eq!(
            first.1["error"]["message"],
            "You can't change this here: it decides whether another field is used."
        );
    }
    assert_eq!(denials(&app, "user:blind").await, 4);
    assert_eq!(stored(&app, 1).await["gift_message"], "hello");
}

/// A row outside `Op::Get` is the masking `404`, the same for both rows.
#[laravel::test(app = app)]
async fn a_row_outside_get_is_masked_whatever_it_holds(app: Application) {
    let _ = setup(&app).await;
    let writer = common::token(&app, "user:writer", ActorKind::Human, &["admin"]).await;
    let [first, second] = paired(&app, &writer, [3, 4], json!({ "gift_message": "Hi" })).await;
    assert_eq!(first, second);
    assert_eq!(first.0, 404, "{first:?}");
}

/// `Get` lost during the write (the database-backed policy flipped at `AfterLock`): the masking
/// `404` at the read, the same for both rows.
#[laravel::test(app = app)]
async fn losing_get_during_the_write_masks_the_row(app: Application) {
    let _ = setup(&app).await;
    let grantee = common::token(&app, "user:grant", ActorKind::Human, &["admin"]).await;
    let mut answers = Vec::new();
    for id in [1, 2] {
        let flip = work(|| async {
            laravel::db::table("c_grants")
                .filter(col("actor").eq("user:grant".to_owned()))
                .update(Values::new().set("mode", "tenant2".to_owned()))
                .await?;
            Ok(())
        });
        let response = backroom::testing::at_write_point(
            WritePoint::AfterLock,
            flip,
            patch(&app, &grantee, id, json!({ "gift_message": "Hi" }), None),
        )
        .await;
        answers.push(untraced(&response));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0].0, 404, "{:?}", answers[0]);
}

/// The controller-changed check on paired rows whose dependents the clerk can't read differ: both the same `500`.
#[laravel::test(app = app)]
async fn a_controller_flip_answers_the_same_500_whatever_the_dependents_hold(app: Application) {
    crate::skip_on!(MySql, "a MySQL trigger can't update its own table");
    let _ = setup(&app).await;
    let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
    let [first, second] = paired(&app, &clerk, [1, 2], json!({ "title": "flip" })).await;
    assert_eq!(first, second);
    assert_eq!(first.0, 500, "{first:?}");
}

/// A hook that moves the row out of the actor's `Get` scope gets the "saved, no data" reply, with
/// no denied audit row.
#[laravel::test(app = app)]
async fn a_hook_that_moves_the_row_out_of_get_answers_the_receipt(app: Application) {
    let _ = setup(&app).await;
    let writer = common::token(&app, "user:writer", ActorKind::Human, &["admin"]).await;
    let response = patch(&app, &writer, 1, json!({ "title": "away" }), None).await;
    response.assert_ok();
    assert_eq!(response.json(), json!({ "saved": true, "id": null, "data": null }));
    assert_eq!(denials(&app, "user:writer").await, 0);
    assert_eq!(stored(&app, 1).await["tenant_id"], 2);
}

// --- Under the lock -------------------------------------------------------------------------------

/// Writer A sets `gift = false` and holds the lock; a PATCH of `gift_message` waits at
/// `BeforeLock`, and once A commits it answers `422`, evaluated on A's committed row.
#[laravel::test(app = app)]
async fn a_condition_is_evaluated_on_the_row_committed_while_waiting(app: Application) {
    let admin = setup(&app).await;
    let other = common::token(&app, "user:other", ActorKind::Human, &["admin"]).await;
    // Warm both tokens, so neither refreshes `last_used_at` under the other's writer lock.
    for token in [&admin, &other] {
        app.get(format!("{API}/resources/orders/records/1"))
            .token(token)
            .await
            .assert_ok();
    }
    let hold = Hold::default();
    let (a, b) = tokio::join!(
        hold.holding(patch(&app, &admin, 1, json!({ "gift": false }), None)),
        hold.after_locked(patch(&app, &other, 1, json!({ "gift_message": "Later" }), None)),
    );
    a.assert_ok();
    b.assert_status(422);
    assert_eq!(
        b.json()["error"]["fields"],
        json!({ "gift_message": ["Only used when Gift is Yes."] })
    );
}

/// The cleared values: the first attempt clears `gift_message`, fails busy at
/// `BeforeCommit`; an outside commit empties the message; the second attempt clears nothing.
#[laravel::test(app = app)]
async fn w6_4_a_retry_never_reuses_the_first_attempts_clears(app: Application) {
    let admin = setup(&app).await;
    let outside = app.clone();
    let between = work(move || {
        let outside = outside.clone();
        async move {
            tokio::spawn(async move {
                outside
                    .scope(async || {
                        laravel::db::table("c_orders")
                            .filter(col("id").eq(1_i64))
                            .update(Values::new().set("gift_message", None::<String>))
                            .await
                    })
                    .await
            })
            .await
            .map_err(|error| BackroomError::Internal(error.to_string()))??;
            Ok(())
        }
    });
    let busy = work(|| async { Err(BackroomError::Busy) });
    let (response, steps) = backroom::testing::write_steps(backroom::testing::at_write_points(
        vec![(WritePoint::BeforeCommit, busy), (WritePoint::BeforeLock, between)],
        patch(&app, &admin, 1, json!({ "gift": false }), None),
    ))
    .await;
    response.assert_ok();
    let cleared: Vec<Vec<String>> = steps
        .iter()
        .filter_map(|step| match step {
            WriteStep::Cleared(names) => Some(names.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(cleared, [vec!["gift_message".to_owned()], vec![]], "{steps:?}");
    let updated = audits(&app, "resource.updated").await;
    assert_eq!(updated.len(), 1, "{updated:?}");
    assert_eq!(updated[0]["before"]["gift_message"], Value::Null);
}

// --- `inspect` -------------------------------------------------------------------------------------

/// `inspect` prints each condition in column names and stored values, with what follows from it.
#[laravel::test(app = app)]
async fn inspect_prints_each_condition(app: Application) {
    let _ = setup(&app).await;
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = app
        .scope(async move || {
            backroom::inspect::inspect(
                &runtime,
                "orders",
                backroom::inspect::parse_actor("human:admin").expect("actor"),
            )
            .await
        })
        .await
        .expect("report");
    let text = backroom::inspect::render(&report);
    for line in [
        "    `gift_message`: shown when gift = true; cleared when hidden\n",
        "    `refund_reason`: shown when status = refunded; required then\n",
        "    `handling`: shown when weight is set\n",
        "    `rush_note`: shown when priority in [1, 2]\n",
    ] {
        assert!(text.contains(line), "{line:?} in:\n{text}");
    }
}

// --- Parity ---------------------------------------------------------------------------------------

/// The fixture `ui/test/fixtures/conditions.json` (shared with `when.ts`), through
/// `fields::when::decode` + `holds`.
#[test]
fn the_parity_fixture_holds_in_rust() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/test/fixtures/conditions.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
    let controllers: Vec<FieldDef> = fixture["controllers"]
        .as_object()
        .expect("controllers")
        .iter()
        .map(|(name, spec)| {
            let kind = match spec["kind"].as_str() {
                Some("bool") => FieldType::Bool,
                Some("enum") => FieldType::Enum(
                    spec["values"]
                        .as_array()
                        .expect("values")
                        .iter()
                        .map(|value| value.as_str().expect("a value").to_owned())
                        .collect(),
                ),
                Some("integer") => FieldType::Integer,
                Some("date") => FieldType::Date,
                Some("date-time") => FieldType::Timestamp,
                Some("date-time-local") => FieldType::DateTime,
                _ => FieldType::String,
            };
            let mut def = FieldDef::new(name.clone(), kind);
            if let Some(range) = spec.get("int_range") {
                def.int_range = Some((range["min"].as_i64().expect("min"), range["max"].as_i64().expect("max")));
            }
            def
        })
        .collect();
    let field = |name: &str| controllers.iter().find(|def| def.name == name);
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 30);
    for case in cases {
        let clause: FilterExpr = serde_json::from_value(case["clause"].clone()).expect("clause");
        let mut row = case["defaults"].as_object().cloned().unwrap_or_default();
        row.extend(case["row"].as_object().cloned().expect("row"));
        let got = match when::holds(&clause, &field, &row) {
            Ok(result) => Value::Bool(result),
            Err(_) => json!("invalid"),
        };
        assert_eq!(got, case["expect"], "{}", case["name"]);
    }
}

// --- Conditions on the surfaces --------------------------------------------------------------------------

/// The orders resource as `token` sees it on `/schema`, and one of its fields by name.
async fn orders_schema(app: &Application, token: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "orders")
        .cloned()
        .expect("orders")
}

fn field_of<'a>(resource: &'a Value, name: &str) -> &'a Value {
    resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("{name} in {resource}"))
}

/// The sentence each conditional field's description carries.
const SENTENCES: [(&str, &str); 6] = [
    (
        "gift_message",
        "Only used when Gift is Yes. Cleared when it stops being used.",
    ),
    ("refund_reason", "Only used when Status is Refunded. Required then."),
    ("handling", "Only used when Weight is set."),
    ("wrap_note", "Only used when Wrapped is Yes."),
    ("rush_note", "Only used when Priority is one of: 1, 2."),
    ("vip_note", "Only used when VIP is Yes."),
];

/// `/schema`'s field schemas (read, `create_schema`, `update_schema`) and MCP's create and
/// update tools describe each condition with the controller's label and option titles, also when the
/// controller is read-only (`vip`) or hidden on create (`priority`), so it isn't in the write body.
/// An integer controller publishes its range; no other field does.
#[laravel::test(app = app)]
async fn descriptions_name_each_condition_on_every_surface(app: Application) {
    let admin = setup(&app).await;
    let orders = orders_schema(&app, &admin).await;
    for (name, sentence) in SENTENCES {
        let field = field_of(&orders, name);
        assert_eq!(field["description"], sentence, "{name}: {field}");
        for key in ["create_schema", "update_schema"] {
            if let Some(write) = field["x-admin"].get(key) {
                assert_eq!(write["description"], sentence, "{name} {key}: {write}");
            }
        }
    }
    assert_eq!(
        field_of(&orders, "priority")["x-admin"]["int_range"],
        json!({ "min": i32::MIN, "max": i32::MAX })
    );
    for name in ["gift", "status", "title", "rush_note"] {
        assert!(field_of(&orders, name)["x-admin"].get("int_range").is_none(), "{name}");
    }
    assert!(field_of(&orders, "title").get("description").is_none());

    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    for tool_name in ["orders_create", "orders_update"] {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == tool_name)
            .unwrap_or_else(|| panic!("{tool_name}"));
        let properties = &tool["inputSchema"]["properties"];
        for (name, sentence) in SENTENCES {
            if let Some(property) = properties.get(name) {
                assert_eq!(property["description"], sentence, "{tool_name} {name}: {property}");
            }
        }
        assert!(properties.get("vip").is_none(), "{tool_name}: {properties}");
    }
    let create = &tools
        .iter()
        .find(|tool| tool["name"] == "orders_create")
        .expect("create")["inputSchema"];
    assert!(create["properties"].get("priority").is_none(), "{create}");
    assert_eq!(
        create["properties"]["rush_note"]["description"],
        "Only used when Priority is one of: 1, 2."
    );
    // The read tools' data schema (`data_schema`) carries it too.
    let get = &tools.iter().find(|tool| tool["name"] == "orders_get").expect("get")["outputSchema"]["properties"]["data"]
        ["properties"];
    assert_eq!(get["vip_note"]["description"], "Only used when VIP is Yes.", "{get}");
}

/// Conditions on the session API: the SPA's mount answers the same `422` as the bearer API.
#[laravel::test(app = app)]
async fn the_session_api_answers_the_conditions_422(app: Application) {
    let _ = setup(&app).await;
    let person = common::user(&app, "orders@example.com", "admin").await;
    let login = app.post(format!("/test-login/{}", person.id)).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    let csrf = schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    let refused = app
        .patch("/admin/api/v2/resources/orders/records/2")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "gift_message": "Happy birthday" }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        common::english(&untraced(&refused).1),
        json!({ "error": {
            "code": "validation_failed",
            "message": "The given data was invalid.",
            "fields": { "gift_message": ["Only used when Gift is Yes."] },
        } })
    );
    let required = app
        .patch("/admin/api/v2/resources/orders/records/1")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "status": "refunded" }))
        .await;
    required.assert_status(422);
    assert_eq!(
        untraced(&required).1["error"]["fields"],
        json!({ "refund_reason": ["This field is required."] })
    );
}

/// A presence clause reads emptiness only, so a wide integer (past 2^53) set on
/// its controller writes and shows its dependent, and the controller's schema has no `int_range`
/// (published only for comparison controllers, which are bounded to 32 bits).
#[laravel::test(app = app)]
async fn a_presence_clause_never_decodes_a_wide_controller(app: Application) {
    let admin = setup(&app).await;
    let created = create(
        &app,
        &admin,
        // `wrapped` has a SQL default, so a create sends it.
        json!({ "title": "wide", "wrapped": true, "serial": 1_800_000_000_000_000_000_i64, "serial_note": "shown" }),
    )
    .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_i64().expect("id");
    patch(&app, &admin, id, json!({ "serial_note": "still shown" }), None)
        .await
        .assert_ok();
    patch(
        &app,
        &admin,
        id,
        json!({ "serial": null, "serial_note": "hidden" }),
        None,
    )
    .await
    .assert_status(422);
    let orders = orders_schema(&app, &admin).await;
    let serial = orders["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "serial")
        .cloned()
        .expect("serial");
    assert_eq!(serial["x-admin"].get("int_range"), None, "{serial}");
    let priority = orders["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == "priority")
        .cloned()
        .expect("priority");
    assert!(
        priority["x-admin"]["int_range"].is_object(),
        "a comparison controller keeps it: {priority}"
    );
}

/// What the kernel answers for the bodies the SPA sends when a text controller
/// with a declared default is cleared. Sent as `""` (the SPA's body now), the controller reads as
/// empty, so its dependent is hidden and never asked for; the only error is the controller's own
/// (a non-nullable text field can't be created empty), on the field the user cleared. Left out
/// (the SPA's body before the fix) the default applies, and the kernel asks for a dependent the
/// form had hidden.
#[laravel::test(app = app)]
async fn a_cleared_controller_with_a_default_reads_as_sent(app: Application) {
    let admin = setup(&app).await;
    let codes = |body: Value| app.post(format!("{API}/resources/codeds")).token(&admin).json(body);
    let cleared = codes(json!({ "title": "t", "code": "" })).await;
    cleared.assert_status(422);
    assert_eq!(
        cleared.json()["error"]["fields"],
        json!({ "code": ["This field is required."] }),
        "{}",
        cleared.json()
    );
    let omitted = codes(json!({ "title": "t" })).await;
    omitted.assert_status(422);
    assert_eq!(
        omitted.json()["error"]["fields"],
        json!({ "code_note": ["This field is required."] }),
        "{}",
        omitted.json()
    );
    codes(json!({ "title": "t", "code": "x", "code_note": "n" }))
        .await
        .assert_status(201);
}
