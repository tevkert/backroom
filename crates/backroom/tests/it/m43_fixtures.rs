//! Invoices with inline lines (ordered, with a unique `sku`, a hidden `secret` and a code fixed
//! after create) and inline memos (soft-deleting, unordered, at most three); soft-deleting binders
//! with inline sheets whose foreign key and position only admins read; the roles that reach them
//! differently, and the helpers the `m43_*` modules share.

use crate::common;

use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

pub const MODULE: &str = module_path!();
pub const API: &str = "/api/admin/v2";

/// The actor whose calls of the lines' `access` are counted.
pub const COUNTED: &str = "user:m43-counted";

/// How often the lines' `access` ran for [`COUNTED`] since [`reset_access`].
pub static LINE_ACCESS: AtomicUsize = AtomicUsize::new(0);

pub fn reset_access() {
    LINE_ACCESS.store(0, Ordering::SeqCst);
}

pub fn line_access() -> usize {
    LINE_ACCESS.load(Ordering::SeqCst)
}

/// The actors whose calls of the lines' `access` and `before_save` are witnessed: those whose id
/// starts with this. The tests of a binary run side by side, so each witnessing test uses its own
/// actor and takes only that actor's calls.
pub const WITNESS: &str = "user:m43-witness";

/// What the lines' `access` (`"access <op>"`) and `before_save` (`"before_save"`) saw as the
/// context's inline parent, with the witnessed actor that called them.
pub static WITNESSED: std::sync::Mutex<Vec<(String, String, Option<String>)>> = std::sync::Mutex::new(Vec::new());

fn witness(ctx: &AdminContext, what: String) {
    if ctx.actor.id.starts_with(WITNESS) {
        WITNESSED.lock().expect("witnessed").push((
            ctx.actor.id.to_string(),
            what,
            ctx.inline_parent().map(str::to_owned),
        ));
    }
}

/// Takes what was witnessed so far for `actor`, leaving other actors' calls in place.
pub fn witnessed(actor: &str) -> Vec<(String, Option<String>)> {
    let mut all = WITNESSED.lock().expect("witnessed");
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *all).into_iter().partition(|(by, ..)| by == actor);
    *all = rest;
    mine.into_iter().map(|(_, what, parent)| (what, parent)).collect()
}

#[model(table = "m43_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::name);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Product::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(ROLES, Ops::READ)
    }
}

/// Every role but `admin`.
pub const ROLES: [&str; 8] = [
    "clerk", "appender", "keeper", "scoped", "reader", "remover", "liner", "trimmer",
];

#[model(table = "m43_invoices")]
#[derive(Admin)]
pub struct Invoice {
    pub id: i64,
    pub title: String,
    pub total_cents: i64,
    pub seen: Option<String>,
    #[belongs_to_many(table = "m43_invoice_product")]
    pub products: BelongsToMany<Product>,
}

#[backroom::resource]
impl ModelResource for Invoice {
    fn fields(f: &mut Fields<Self>) {
        f.field(Invoice::id);
        // `liner` writes the invoice's rows and nothing else of it.
        f.field(Invoice::title)
            .write_roles(["admin", "clerk", "appender", "keeper", "scoped", "reader", "remover"]);
        f.field(Invoice::total_cents).write_roles(["admin"]).default(0_i64);
        f.field(Invoice::seen).read_only();
        f.inline_related("lines", Line::invoice_id)
            .fields((
                Line::sku,
                Line::product_id,
                Line::quantity,
                Line::unit_cents,
                Line::secret,
                Line::code,
            ))
            .order_by(Line::position)
            .label("Lines");
        f.inline_related("memos", Memo::invoice_id).max_items(3).label("Memos");
        f.many(Invoice::products).label("Products");
    }

    fn options(o: &mut Options<Self>) {
        o.title(Invoice::title);
    }

    fn policy() -> Policy<Self> {
        // `blind` writes invoices but reaches neither their lines nor their memos.
        Policy::admins()
            .allow(ROLES, Ops::READ | Ops::CREATE | Ops::UPDATE)
            .allow(["blind"], Ops::READ | Ops::CREATE | Ops::UPDATE)
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Invoice::title).as_deref() == Some("needs-lines")
            && write.children::<Line>().is_some_and(|lines| lines.is_empty())
        {
            return Err(Invalid::record("An invoice needs one line.").into());
        }
        Ok(())
    }

    async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        let drafts = save.children::<Line>().map(|lines| {
            let total: i64 = lines
                .iter()
                .map(|line| line.get(Line::quantity).unwrap_or(0) * line.get(Line::unit_cents).unwrap_or(0))
                .sum();
            (total, format!("{} lines, {} removed", lines.len(), lines.removed()))
        });
        let seen = match drafts {
            None => "none".to_owned(),
            Some((total, seen)) => {
                save.set(Invoice::total_cents, total);
                seen
            }
        };
        save.set(Invoice::seen, Some(seen));
        Ok(())
    }
}

#[model(table = "m43_lines")]
#[derive(Admin)]
pub struct Line {
    pub id: i64,
    pub invoice_id: Option<i64>,
    #[belongs_to]
    pub invoice: BelongsTo<Option<Invoice>>,
    pub product_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Option<Product>>,
    pub sku: Option<String>,
    pub quantity: i64,
    pub unit_cents: i64,
    pub position: Option<i64>,
    pub secret: Option<String>,
    pub code: Option<String>,
}

#[backroom::resource]
impl ModelResource for Line {
    fn fields(f: &mut Fields<Self>) {
        f.field(Line::id);
        f.field(Line::invoice_id);
        f.field(Line::product_id);
        f.field(Line::sku).rules(rules![unique]);
        f.field(Line::quantity).default(1_i64);
        f.field(Line::unit_cents)
            .default(0_i64)
            .write_roles(["admin", "clerk", "appender", "scoped", "remover"]);
        f.field(Line::position).write_roles(["admin", "clerk", "scoped"]);
        f.field(Line::secret).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Line::code).read_only_on_update();
    }

    fn options(o: &mut Options<Self>) {
        o.title(Line::sku);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(
                ["clerk", "remover"],
                Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE,
            )
            .allow(["appender", "liner"], Ops::READ | Ops::CREATE)
            .allow(["keeper"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            .allow(["reader"], Ops::READ)
            // `trimmer` deletes every row but a pinned one.
            .allow(["trimmer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            .scope(["trimmer"], Ops::DELETE, field(Line::sku).ne("pinned"))
            .scope(
                ["scoped"],
                Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE,
                field(Line::sku).ne("hidden"),
            )
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        // Counted for one actor only: the tests of a binary run side by side.
        if ctx.actor.id == COUNTED {
            LINE_ACCESS.fetch_add(1, Ordering::SeqCst);
        }
        witness(ctx, format!("access {op:?}"));
        // `remover` may delete but never create.
        if op == Op::Create && ctx.actor.roles.iter().any(|role| role == "remover") {
            return Ok(Access::Deny);
        }
        Ok(decided)
    }

    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if write.get(Line::quantity).is_some_and(|quantity| quantity > 100) {
            return Err(Invalid::field(Line::quantity, "Too many.").into());
        }
        if write.get(Line::sku).flatten().as_deref() == Some("leak") {
            return Err(Invalid::field(Line::secret, "The secret is wrong.").into());
        }
        if write.get(Line::sku).flatten().as_deref() == Some("frozen") {
            return Err(BackroomError::Forbidden("Lines are frozen.".into()));
        }
        Ok(())
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        witness(ctx, "before_save".to_owned());
        if save.get(Line::quantity) == Some(13) {
            return Err(Invalid::field(Line::quantity, "Unlucky.").into());
        }
        if save.get(Line::sku).flatten().as_deref() == Some("double") {
            let quantity = save.get(Line::quantity).unwrap_or(0);
            save.set(Line::quantity, quantity * 2);
        }
        if save.get(Line::sku).flatten().as_deref() == Some("reparent") {
            save.set(Line::invoice_id, Some(999_999_i64));
        }
        // A toolset the hook builds lists the lines as a direct call would.
        if save.get(Line::sku).flatten().as_deref() == Some("toolset") {
            let rt = backroom::panel().await?;
            backroom::tools::Toolset::new(&rt, ctx)
                .call("lines_list", serde_json::Map::new())
                .await?;
        }
        Ok(())
    }

    async fn after_create(_ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        if record.sku.as_deref() == Some("explode") {
            return Err(BackroomError::Internal("boom".into()));
        }
        Ok(())
    }

    /// A line renamed `bump` writes its invoice: a child hook that takes the parent's row lock
    /// after its own.
    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        if after.sku.as_deref() == Some("bump")
            && let Some(invoice) = after.invoice_id
        {
            laravel::db::table("m43_invoices")
                .filter(laravel::db::col("id").eq(invoice))
                .update(Values::new().set("seen", "bumped"))
                .await
                .map_err(BackroomError::from_laravel)?;
        }
        Ok(())
    }
}

#[model(table = "m43_memos")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub invoice_id: Option<i64>,
    #[belongs_to]
    pub invoice: BelongsTo<Option<Invoice>>,
    pub body: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::id);
        // Read but not filterable: the hints don't name it.
        f.field(Memo::invoice_id).filterable(false);
        f.field(Memo::body);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Memo::body);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(ROLES, Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
    }
}

#[model(table = "m43_binders")]
#[derive(Admin)]
pub struct Binder {
    pub id: i64,
    pub title: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Binder {
    fn fields(f: &mut Fields<Self>) {
        f.field(Binder::title);
        f.inline_related("sheets", Sheet::binder_id)
            .fields(Sheet::body)
            .order_by(Sheet::rank)
            .label("Sheets");
    }

    fn options(o: &mut Options<Self>) {
        o.title(Binder::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
    }
}

/// A binder's sheet: only admins read which binder it's in and its place there.
#[model(table = "m43_sheets")]
#[derive(Admin)]
pub struct Sheet {
    pub id: i64,
    pub binder_id: Option<i64>,
    #[belongs_to]
    pub binder: BelongsTo<Option<Binder>>,
    pub body: String,
    pub rank: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Sheet {
    fn fields(f: &mut Fields<Self>) {
        f.field(Sheet::binder_id).read_roles(["admin"]).filterable(true);
        f.field(Sheet::body);
        f.field(Sheet::rank).read_roles(["admin"]);
    }

    fn options(o: &mut Options<Self>) {
        o.title(Sheet::body);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["clerk"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
    }
}

/// A binder titled `title` with sheets `bodies` (ranked 1, 2, ..); its id and the sheets' ids.
pub async fn binder(app: &Application, title: &str, bodies: &[&str]) -> (i64, Vec<i64>) {
    let id = insert(app, "m43_binders", vec![Values::new().set("title", title)]).await[0];
    let rows: Vec<Values> = bodies
        .iter()
        .zip(1_i64..)
        .map(|(body, rank)| Values::new().set("binder_id", id).set("body", *body).set("rank", rank))
        .collect();
    let sheets = if rows.is_empty() {
        Vec::new()
    } else {
        insert(app, "m43_sheets", rows).await
    };
    (id, sheets)
}

/// The stored sheets of `binder`, in id order: `(id, body)`.
pub async fn sheets(app: &Application, binder: i64) -> Vec<(i64, String)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Stored {
            id: i64,
            body: String,
        }
        let rows = laravel::db::table("m43_sheets")
            .filter(laravel::db::col("binder_id").eq(binder))
            .order_by("id")
            .get::<Stored>()
            .await?;
        Ok::<_, laravel::Error>(rows.into_iter().map(|row| (row.id, row.body)).collect())
    })
    .await
    .expect("sheets")
}

pub fn panel() -> BackroomPanel {
    common::panel().discover(MODULE)
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// Inserts `rows` into `table` and returns their ids, in order.
pub async fn insert(app: &Application, table: &'static str, rows: Vec<Values>) -> Vec<i64> {
    let count = rows.len();
    app.scope(async || common::insert_rows(table, rows).await)
        .await
        .expect("seeded");
    let ids: Vec<i64> = app
        .scope(async || laravel::db::table(table).order_by("id").pluck::<i64>("id").await)
        .await
        .expect("ids");
    ids[ids.len() - count..].to_vec()
}

/// An invoice titled `title` with lines `(sku, quantity, unit_cents, position)`; its id and the
/// lines' ids.
pub async fn invoice(app: &Application, title: &str, lines: &[(&str, i64, i64, Option<i64>)]) -> (i64, Vec<i64>) {
    let id = insert(app, "m43_invoices", vec![Values::new().set("title", title)]).await[0];
    let rows = lines
        .iter()
        .map(|(sku, quantity, unit, position)| {
            Values::new()
                .set("invoice_id", id)
                .set("sku", *sku)
                .set("quantity", *quantity)
                .set("unit_cents", *unit)
                .set("position", *position)
        })
        .collect::<Vec<_>>();
    let lines = if rows.is_empty() {
        Vec::new()
    } else {
        insert(app, "m43_lines", rows).await
    };
    (id, lines)
}

pub async fn products(app: &Application, names: &[&str]) -> Vec<i64> {
    insert(
        app,
        "m43_products",
        names.iter().map(|name| Values::new().set("name", *name)).collect(),
    )
    .await
}

pub async fn token(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:m43-{role}"), ActorKind::Human, &[role]).await
}

pub async fn agent(app: &Application, role: &str) -> String {
    common::token(app, &format!("agent:m43-{role}"), ActorKind::Agent, &[role]).await
}

/// `GET {API}/resources/invoices/records/{id}` as `token`.
pub async fn record(app: &Application, token: &str, id: i64) -> Value {
    let response = app
        .get(format!("{API}/resources/invoices/records/{id}"))
        .token(token)
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    body
}

/// The record's `inline.lines` version.
pub async fn lines_version(app: &Application, token: &str, id: i64) -> String {
    record(app, token, id).await["inline"]["lines"]["version"]
        .as_str()
        .expect("a version")
        .to_owned()
}

/// `PATCH` the invoice with `body`: the status and the reply.
pub async fn patch(app: &Application, token: &str, id: i64, body: Value) -> (u16, Value) {
    let response = app
        .patch(format!("{API}/resources/invoices/records/{id}"))
        .token(token)
        .json(&body)
        .await;
    (response.status().as_u16(), response.json())
}

/// `POST` an invoice with `body`: the status and the reply.
pub async fn create(app: &Application, token: &str, body: Value) -> (u16, Value) {
    let response = app
        .post(format!("{API}/resources/invoices"))
        .token(token)
        .json(&body)
        .await;
    (response.status().as_u16(), response.json())
}

/// The stored lines of `invoice`, in id order: `(id, sku, quantity, position)`.
pub async fn stored(app: &Application, invoice: i64) -> Vec<(i64, Option<String>, i64, Option<i64>)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Stored {
            id: i64,
            sku: Option<String>,
            quantity: i64,
            position: Option<i64>,
        }
        let rows = laravel::db::table("m43_lines")
            .filter(laravel::db::col("invoice_id").eq(invoice))
            .order_by("id")
            .get::<Stored>()
            .await?;
        Ok::<_, laravel::Error>(
            rows.into_iter()
                .map(|row| (row.id, row.sku, row.quantity, row.position))
                .collect(),
        )
    })
    .await
    .expect("lines")
}

/// Every audit row, sorted: `(event, outcome, resource, record_id, trace_id)`. Their keys are
/// time-ordered only to the millisecond, so a test clears them first ([`clear_audits`]).
pub async fn audits(app: &Application) -> Vec<(String, String, String, Option<String>, Option<String>)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Audit {
            event: String,
            outcome: String,
            resource_slug: Option<String>,
            record_id: Option<String>,
            trace_id: Option<String>,
        }
        let rows = laravel::db::table("backroom_audit_logs").get::<Audit>().await?;
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(|row| {
                (
                    row.event,
                    row.outcome,
                    row.resource_slug.unwrap_or_default(),
                    row.record_id,
                    row.trace_id,
                )
            })
            .collect();
        rows.sort();
        Ok::<_, laravel::Error>(rows)
    })
    .await
    .expect("audits")
}

/// Deletes every audit row.
pub async fn clear_audits(app: &Application) {
    app.scope(async || laravel::db::table("backroom_audit_logs").delete().await)
        .await
        .expect("cleared");
}

/// `{ rows, version }` with `version` when given.
pub fn set(rows: Value, version: Option<&str>) -> Value {
    match version {
        Some(version) => json!({ "rows": rows, "version": version }),
        None => json!({ "rows": rows }),
    }
}

/// The `paths` of a `422` (its `errors.paths`, or the body's `paths`).
pub fn paths(body: &Value) -> Vec<Value> {
    body.pointer("/error/paths")
        .or_else(|| body.get("paths"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}
