//! A panel built to reach the branches `inspect --explain` explains: a policy with every rule
//! shape, an `access` hook that reads the surface (and one that fails, overrides and vetoes), an
//! owner rule, duplicate and soft deletes, actions with `can_run`, approval, a queue, a secret and
//! no agents, a hand-written resource, and a tenant-bound panel. Discover with
//! `.discover(m46_fixtures::MODULE)`.

use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::common;

/// This module's path, for `.discover(..)`.
pub const MODULE: &str = module_path!();

/// How often the tickets' `access` hook ran for the support helpers' actor (`inspect:human`) with
/// the `counted` role (only that one, so tests running beside each other, the parity sweep's
/// `user:counted` included, don't count each other's calls).
pub static HOOK_CALLS: AtomicUsize = AtomicUsize::new(0);

/// How often `file`'s `can_run` ran for the support helpers' hypothetical writer (`inspect:human`),
/// so tests running beside each other don't count each other's calls.
pub static CAN_RUN_CALLS: AtomicUsize = AtomicUsize::new(0);

/// The hook's call count so far.
pub fn hook_calls() -> usize {
    HOOK_CALLS.load(Ordering::SeqCst)
}

/// `can_run`'s call count so far.
pub fn can_run_calls() -> usize {
    CAN_RUN_CALLS.load(Ordering::SeqCst)
}

/// A ticket. `team` scopes clerks; `author_id` is the writer's owner key; `secret` is the admins';
/// `note` is hidden on create; `pin` is write-only.
#[model(table = "m46_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub team: String,
    pub author_id: Option<String>,
    pub note: Option<String>,
    pub secret: Option<String>,
    #[serde(skip)]
    pub pin: Option<laravel::hash::PasswordHash>,
    pub deleted_at: Option<Timestamp>,
}

/// `close` refuses a closed ticket.
fn open_only(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status").and_then(Value::as_str) == Some("closed")).then(|| "Already closed.".to_owned())
}

/// Closes tickets.
#[backroom::action(
    mutating,
    roles("admin", "clerk", "writer", "ops"),
    can_run(open_only, Ticket::status)
)]
pub async fn close(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Closed."))
}

/// Refunds a ticket's fee once an admin agrees.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin"), ttl = "1h"))]
pub async fn refund(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Refunded."))
}

/// Rebuilds the ticket index in the background.
#[backroom::action(read_only, roles("admin"), queued, standalone(Ticket))]
pub async fn rebuild() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rebuilt."))
}

/// Hands a person the ticket's access key once.
#[backroom::action(mutating, roles("admin"), reveals)]
pub async fn reveal_key(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Revealed."))
}

/// Something only people do.
#[backroom::action(read_only, roles("admin"), human_only)]
pub async fn escalate(_tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Escalated."))
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn options(o: &mut Options<Self>) {
        o.slug("tickets");
        o.duplicate();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::title);
        f.field(Ticket::status);
        f.field(Ticket::team);
        f.field(Ticket::note).hide_on_create();
        f.field(Ticket::secret).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Ticket::pin).password();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .deny(["banned"], Ops::ALL)
            .allow(["banned", "viewer"], Ops::READ)
            .allow(["ops"], Ops::READ | Ops::UPDATE | Ops::ACTIONS)
            .allow(["vetoed", "boom"], Ops::READ | Ops::UPDATE | Ops::DELETE)
            .allow(["getless", "getboom"], Ops::READ | Ops::UPDATE)
            .scope(["clerk"], Ops::READ | Ops::ACTIONS, field(Ticket::team).eq("a"))
            .allow(["clerk", "blind"], Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .owner(["writer"], Ops::READ | Ops::UPDATE | Ops::ACTIONS, Ticket::author_id)
            .scope(
                ["writer"],
                Ops::READ | Ops::UPDATE | Ops::ACTIONS,
                field(Ticket::team).eq("open"),
            )
    }

    /// Counts its calls for the helpers' `counted` actor. People with `ops` (and not `admin`) update only in the panel; `boom`'s
    /// updates fail; `hooked` reads although no rule lets it; `vetoed` never deletes; `getless` never
    /// reads a ticket and `getboom`'s reads of one fail, although both may update.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let actor = &ctx.actor;
        if actor.id == "inspect:human" && actor.has_role("counted") {
            HOOK_CALLS.fetch_add(1, Ordering::SeqCst);
        }
        if actor.has_role("boom") && op == Op::Update {
            return Err(BackroomError::Internal("the ledger is down".into()));
        }
        if actor.has_role("getboom") && op == Op::Get {
            return Err(BackroomError::Internal("the archive is down".into()));
        }
        if actor.has_role("getless") && op == Op::Get {
            return Ok(Access::Deny);
        }
        if actor.has_role("hooked") && matches!(op, Op::List | Op::Get) {
            return Ok(Access::Allow);
        }
        if actor.has_role("vetoed") && op == Op::Delete {
            return Ok(Access::Deny);
        }
        let ops_only = actor.has_role("ops") && !actor.has_role("admin");
        if ops_only && op == Op::Update && ctx.surface != Surface::Web {
            return Ok(Access::Deny);
        }
        Ok(decided)
    }

    fn actions() -> Actions<Self> {
        actions![close, refund, rebuild, reveal_key, escalate]
    }
}

/// The tickets again, without a hook: a writer's own (by `author_id`) and the `open` team's,
/// a clerk the `a` team's.
#[model(table = "m46_tickets")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub team: String,
    pub author_id: Option<String>,
}

/// `file` refuses a closed memo. A writer reaches only their own memos and the `open` team's, so
/// it is never asked about another memo for one (a hypothetical writer owns none).
fn fileable(ctx: &AdminContext, row: &Row) -> Option<String> {
    if ctx.actor.id == "inspect:human" && ctx.actor.has_role("writer") {
        CAN_RUN_CALLS.fetch_add(1, Ordering::SeqCst);
    }
    if ctx.actor.has_role("writer") && row.get("author_id").and_then(Value::as_str) != Some(ctx.actor.id.as_str()) {
        assert_eq!(
            row.get("team").and_then(Value::as_str),
            Some("open"),
            "`can_run` ran on a row the scope kept out"
        );
    }
    (row.get("status").and_then(Value::as_str) == Some("closed")).then(|| "Already closed.".to_owned())
}

/// Files memos.
#[backroom::action(
    mutating,
    roles("writer", "clerk"),
    can_run(fileable, Memo::status, Memo::team, Memo::author_id)
)]
pub async fn file(_memos: Targets<Memo>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Filed."))
}

#[backroom::resource]
impl ModelResource for Memo {
    fn options(o: &mut Options<Self>) {
        o.slug("memos");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::team).read_only();
        f.human_only(Memo::author_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .owner(["writer"], Ops::READ | Ops::ACTIONS, Memo::author_id)
            .scope(["writer"], Ops::READ | Ops::ACTIONS, field(Memo::team).eq("open"))
            .scope(["clerk"], Ops::READ | Ops::ACTIONS, field(Memo::team).eq("a"))
    }

    fn actions() -> Actions<Self> {
        actions![file]
    }
}

/// A team. `fieldwork` people read teams in the panel only.
#[model(table = "m46_teams")]
#[derive(Admin)]
pub struct Team {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Team {
    fn options(o: &mut Options<Self>) {
        o.slug("teams");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["fieldwork"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(if ctx.actor.has_role("fieldwork") && ctx.surface != Surface::Web {
            Access::Deny
        } else {
            decided
        })
    }
}

/// An assignment shows its team's name, read through the team's own access: so for `fieldwork`
/// only in the panel.
#[model(table = "m46_assignments")]
#[derive(Admin)]
pub struct Assignment {
    pub id: i64,
    pub title: String,
    pub team_id: i64,
    #[belongs_to]
    pub team: BelongsTo<Team>,
}

#[backroom::resource]
impl ModelResource for Assignment {
    fn options(o: &mut Options<Self>) {
        o.slug("assignments");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Assignment::title).redact();
        f.via("team_name", Assignment::team_id, Team::name).label("Team");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["fieldwork"], Ops::READ)
    }
}

/// The same table without its `title` field: create is off.
#[model(table = "m46_gaps")]
#[derive(Admin)]
pub struct Untitled {
    pub id: i64,
    pub title: String,
    pub code: String,
}

#[backroom::resource]
impl ModelResource for Untitled {
    fn options(o: &mut Options<Self>) {
        o.slug("untitled");
    }

    fn fields(f: &mut Fields<Self>) {
        f.remove(Untitled::title);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// `code` read-only: create is off.
#[model(table = "m46_gaps")]
#[derive(Admin)]
pub struct Coded {
    pub id: i64,
    pub title: String,
    pub code: String,
}

#[backroom::resource]
impl ModelResource for Coded {
    fn options(o: &mut Options<Self>) {
        o.slug("coded");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Coded::code).read_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// `code` hidden on create: create is off.
#[model(table = "m46_gaps")]
#[derive(Admin)]
pub struct Hidden {
    pub id: i64,
    pub title: String,
    pub code: String,
}

#[backroom::resource]
impl ModelResource for Hidden {
    fn options(o: &mut Options<Self>) {
        o.slug("hidden");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Hidden::code).hide_on_create();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// `code` skipped by serde: the derive can't edit it, so create is off from the model itself.
#[model(table = "m46_gaps")]
#[derive(Admin)]
pub struct Opaque {
    pub id: i64,
    pub title: String,
    #[serde(skip)]
    pub code: String,
}

#[backroom::resource]
impl ModelResource for Opaque {
    fn options(o: &mut Options<Self>) {
        o.slug("skipped");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A report on the `analytics` connection: no writes.
#[model(connection = "analytics", table = "m46_reports")]
#[derive(Admin)]
pub struct Report {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Report {
    fn options(o: &mut Options<Self>) {
        o.slug("reports");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A label on shelves. `picker` writes shelves' labels but can't list labels.
#[model(table = "m46_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Label {
    fn options(o: &mut Options<Self>) {
        o.slug("labels");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Label::id);
        f.field(Label::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["sorter", "stacker", "editor"], Ops::READ)
    }
}

/// A bin, shown on a shelf's tab.
#[model(table = "m46_bins")]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn options(o: &mut Options<Self>) {
        o.slug("bins");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Bin::id);
        f.field(Bin::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["sorter", "stacker", "picker"], Ops::READ)
    }
}

/// The shelves again, without a hook: `editor` reads every rack but updates only its own (by
/// `author_id`), so their labels are open to a hypothetical editor.
#[model(table = "m46_shelves")]
#[derive(Admin)]
pub struct Rack {
    pub id: i64,
    pub title: String,
    pub author_id: Option<String>,
    #[belongs_to_many(table = "m46_label_rack")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Rack {
    fn options(o: &mut Options<Self>) {
        o.slug("racks");
        // `author_id` is for people, so an agent that reads racks has no such tab.
        o.related_morph("memos", Memo::status, "rack", Memo::author_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Rack::title).read_only();
        f.many(Rack::labels).write_roles(["admin", "editor"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ)
            .owner(["editor"], Ops::UPDATE, Rack::author_id)
    }
}

/// A shelf. Only admins write its title, so `sorter` updates a shelf through its labels alone and
/// `stacker` (who writes neither) not at all; `picker` may write the labels but list none. Its
/// bins are a tab, its slots inline rows only `picker` reaches. People with `stacker` import
/// shelves; `runner` runs `shelve` but opens no shelf. The hook hands `related`, `dated` and
/// `invalid` scopes no store may apply.
#[model(table = "m46_shelves")]
#[derive(Admin)]
pub struct Shelf {
    pub id: i64,
    pub title: String,
    pub stocked_at: Option<Timestamp>,
    pub deleted_at: Option<Timestamp>,
    #[belongs_to_many(table = "m46_label_shelf")]
    pub labels: BelongsToMany<Label>,
    #[belongs_to_many(table = "m46_bin_shelf")]
    pub bins: BelongsToMany<Bin>,
}

#[backroom::resource]
impl ModelResource for Shelf {
    fn options(o: &mut Options<Self>) {
        o.slug("shelves");
        o.import(|i| {
            i.modes(backroom::import::ImportModes::CREATE)
                .roles(["admin", "stacker"])
                .human_only();
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shelf::id);
        f.field(Shelf::title).write_roles(["admin"]);
        f.field(Shelf::stocked_at).read_only();
        f.inline_related("slots", Slot::shelf_id).fields(Slot::name);
        f.many(Shelf::labels).write_roles(["admin", "sorter", "picker"]);
        f.many(Shelf::bins).as_tab().write_roles(["admin", "sorter"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["sorter", "stacker", "picker"], Ops::READ | Ops::UPDATE | Ops::ACTIONS)
            .allow(["related", "dated", "invalid"], Ops::READ)
            .allow(["runner"], Ops::ACTIONS)
    }

    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        let actor = &ctx.actor;
        let scope = if actor.has_role("related") {
            backroom::policy::Clause::<Shelf>::has(Shelf::labels, backroom::policy::Clause::all()).into_expr()
        } else if actor.has_role("dated") {
            backroom::policy::Clause::<Shelf>::before_days(Shelf::stocked_at, 7).into_expr()
        } else if actor.has_role("invalid") {
            Ok(backroom::security::FilterExpr::And(Vec::new()))
        } else {
            return Ok(decided);
        };
        scope.map(Access::Scope).map_err(BackroomError::Internal)
    }

    fn actions() -> Actions<Self> {
        actions![shelve]
    }
}

/// A slot on a shelf, written inline with it.
#[model(table = "m46_slots")]
#[derive(Admin)]
pub struct Slot {
    pub id: i64,
    pub shelf_id: i64,
    pub name: String,
    #[belongs_to]
    pub shelf: BelongsTo<Shelf>,
}

#[backroom::resource]
impl ModelResource for Slot {
    fn options(o: &mut Options<Self>) {
        o.slug("slots");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["picker"], Ops::READ | Ops::WRITE)
    }
}

/// Puts shelves in order.
#[backroom::action(mutating, roles("admin", "sorter", "runner"))]
pub async fn shelve(_shelves: Targets<Shelf>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Shelved."))
}

async fn aisles(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("a", "Aisle A"), Choice::new("b", "Aisle B")])
}

/// Restocks an aisle: the shelving page's own action, with options for its input.
#[backroom::action(standalone, read_only, roles("admin", "sorter"), options(aisle = aisles))]
pub async fn restock(#[input] aisle: String) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Restocked {aisle}.")))
}

/// A hand-written resource whose `access` is its own: admins only.
pub struct Ledger;

impl Resource for Ledger {
    type Store = ModelStore<Ticket>;

    fn slug(&self) -> &'static str {
        "ledger"
    }
    fn label(&self) -> &'static str {
        "Ledger"
    }
    fn plural_label(&self) -> &'static str {
        "Ledger"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("title", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        static STORE: std::sync::OnceLock<ModelStore<Ticket>> = std::sync::OnceLock::new();
        STORE.get_or_init(|| {
            ModelStore::read_only(vec![
                FieldDef::new("id", FieldType::Integer),
                FieldDef::new("title", FieldType::String),
            ])
        })
    }
    fn access<'a>(
        &'a self,
        ctx: &'a AdminContext,
        _op: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        let admin = ctx.actor.has_role("admin");
        Box::pin(async move { Ok(if admin { Access::Allow } else { Access::Deny }) })
    }
}

/// A store that lists nothing and whose every read of one row fails: refused for `refused`, not
/// found for `gone`, and a failure for any other key.
pub struct OfflineStore;

impl ResourceStore for OfflineStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().update(true).delete(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<backroom::FilterExpr>,
    ) -> futures::future::BoxFuture<'a, Result<backroom::ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(backroom::ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<backroom::FilterExpr>,
    ) -> futures::future::BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        // The record's key picks the failure: a refusal, a missing row, or a failure.
        Box::pin(async move {
            Err(match id.as_str() {
                "refused" => BackroomError::Forbidden("store offline".into()),
                "gone" => BackroomError::NotFound,
                _ => BackroomError::Internal("store offline".into()),
            })
        })
    }
}

/// A hand-written resource on [`OfflineStore`]: everyone may read and write it, and no read of a
/// record succeeds.
pub struct Offline;

impl Resource for Offline {
    type Store = OfflineStore;

    fn slug(&self) -> &'static str {
        "offline"
    }
    fn label(&self) -> &'static str {
        "Offline"
    }
    fn plural_label(&self) -> &'static str {
        "Offline"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("title", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &OfflineStore
    }
    fn access<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Op,
    ) -> futures::future::BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// The fixture panel: admins are `admin`.
pub fn panel() -> BackroomPanel {
    common::panel()
        .discover(MODULE)
        .resource(Ledger)
        .resource(Offline)
        .page(Page::new("shelving", "Shelving").standalone_action(restock))
}

/// The test application (`analytics` is an empty in-memory database: nothing here reads it).
pub fn app() -> Application {
    common::configure_with(panel())
        .with_config(|config, _| {
            config.database.add_connection(
                "analytics",
                laravel::config::database::ConnectionConfig::new("sqlite::memory:"),
            );
        })
        .create()
}

/// Seeds tickets `(title, status, team, author_id)`; returns their keys.
pub async fn seed(app: &Application, rows: &[(&str, &str, &str, Option<&str>)]) -> Vec<String> {
    let rows: Vec<laravel::db::Values> = rows
        .iter()
        .map(|(title, status, team, author)| {
            laravel::db::Values::new()
                .set("title", (*title).to_owned())
                .set("status", (*status).to_owned())
                .set("team", (*team).to_owned())
                .set("author_id", author.map(str::to_owned))
        })
        .collect();
    app.scope(async move || {
        common::insert_rows("m46_tickets", rows).await?;
        let keys: Vec<i64> = laravel::db::table("m46_tickets")
            .order_by("id")
            .pluck::<i64>("id")
            .await?;
        Ok::<_, laravel::Error>(keys.into_iter().map(|key| key.to_string()).collect())
    })
    .await
    .expect("tickets seeded")
}

/// The panel's runtime (inside a scope).
pub async fn runtime() -> backroom::PanelRuntime {
    laravel::resolve::<backroom::PanelRegistry>()
        .await
        .map(|registry| registry.default_panel().clone())
        .expect("panel")
}
