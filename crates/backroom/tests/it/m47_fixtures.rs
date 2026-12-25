//! Tenant-bound docs with inline parts, both linking to tenant-bound targets, global tags, and a
//! hand-written global resource over a memory store: what a save's preview shows, and what it must
//! never show.
//!
//! A doc's and a part's `before_save` read the actor's claims: `steal` names a target the hook
//! assigns (another tenant's, in the tests that need one), so tests that run side by side never
//! share it. A doc's `seed_id` is a server value from the `seed` claim. Only admins read a doc's
//! or a part's `secret`, which the hooks write: the stored value again (`same`) or another.

use crate::common;

use std::collections::BTreeMap;
use std::sync::Mutex;

use backroom::ActorKind;
use backroom::claims::ClaimValue;
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use futures::future::BoxFuture;
use laravel::db::Values;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub const MODULE: &str = module_path!();
pub const API: &str = "/api/admin/v2";

fn claimed(ctx: &AdminContext, name: &str) -> Option<i64> {
    match ctx.actor.claim(name) {
        Some(ClaimValue::Int(value)) => Some(*value),
        _ => None,
    }
}

#[model(table = "m47_targets")]
#[derive(Admin)]
pub struct Target {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Target {
    fn options(o: &mut Options<Self>) {
        o.tenant(Target::team_id);
        o.title(Target::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Target::id);
        f.field(Target::name);
    }

    fn policy() -> Policy<Self> {
        // An editor lists every target of its tenant but `Hidden`.
        Policy::admins().scope(["editor", "writer"], Ops::READ, field(Target::name).ne("Hidden"))
    }
}

#[model(table = "m47_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn options(o: &mut Options<Self>) {
        o.global();
        o.title(Tag::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name);
    }

    fn policy() -> Policy<Self> {
        // An editor lists every tag but `Hidden`.
        Policy::admins().scope(["editor"], Ops::READ, field(Tag::name).ne("Hidden"))
    }
}

#[model(table = "m47_docs")]
#[derive(Admin)]
pub struct Doc {
    pub id: i64,
    pub team_id: i64,
    pub title: String,
    pub qty: i64,
    pub total: i64,
    pub target_id: Option<i64>,
    #[belongs_to]
    pub target: BelongsTo<Option<Target>>,
    pub seed_id: Option<i64>,
    #[belongs_to(foreign_key = "seed_id")]
    pub seed: BelongsTo<Option<Target>>,
    pub secret: Option<String>,
    pub note: Option<String>,
    #[belongs_to_many(table = "m47_doc_tag")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Doc {
    fn options(o: &mut Options<Self>) {
        o.tenant(Doc::team_id);
        o.title(Doc::title);
        o.import(|i| {
            i.modes(backroom::import::ImportModes::CREATE).roles(["editor"]);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Doc::id);
        f.field(Doc::team_id);
        f.field(Doc::title);
        f.field(Doc::qty).default(0_i64);
        f.field(Doc::total).write_roles(["admin"]).default(0_i64);
        f.field(Doc::target_id);
        f.field(Doc::seed_id).set_on_create(|ctx| claimed(ctx, "seed"));
        // Only admins read it; the hook writes it.
        f.field(Doc::secret).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Doc::note);
        f.many(Doc::tags).label("Tags");
        f.inline_related("parts", Part::doc_id)
            .fields((Part::label, Part::target_id, Part::qty))
            .order_by(Part::position)
            .label("Parts");
    }

    fn policy() -> Policy<Self> {
        // `writer` and `adder` update docs they can't read.
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .allow(["writer", "adder"], Ops::UPDATE)
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        let qty = save.get(Doc::qty).unwrap_or(0);
        save.set(Doc::total, qty * 10);
        match save.get(Doc::title).as_deref() {
            Some("steal") => save.set(Doc::target_id, claimed(ctx, "steal")),
            Some("keep") => {
                let kept = save.get(Doc::target_id).flatten();
                save.set(Doc::target_id, kept);
            }
            Some("echo") => save.set(Doc::title, "echo".to_owned()),
            _ => {}
        }
        // The note decides the hidden secret: the stored one again, or another; `reveal` copies the
        // stored secret over the note.
        match save.get(Doc::note).flatten().as_deref() {
            Some("same") => save.set(Doc::secret, Some("s3".to_owned())),
            Some("other") => save.set(Doc::secret, Some("other".to_owned())),
            Some("reveal") => {
                let secret = save.get(Doc::secret).flatten();
                save.set(Doc::note, secret);
            }
            _ => {}
        }
        Ok(())
    }
}

#[model(table = "m47_parts")]
#[derive(Admin)]
pub struct Part {
    pub id: i64,
    pub team_id: i64,
    pub doc_id: Option<i64>,
    #[belongs_to]
    pub doc: BelongsTo<Option<Doc>>,
    pub target_id: Option<i64>,
    #[belongs_to]
    pub target: BelongsTo<Option<Target>>,
    pub label: String,
    pub qty: i64,
    pub secret: Option<String>,
    pub position: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Part {
    fn options(o: &mut Options<Self>) {
        o.tenant(Part::team_id);
        o.title(Part::label);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Part::id);
        f.field(Part::team_id);
        f.field(Part::doc_id);
        f.field(Part::target_id);
        f.field(Part::label);
        f.field(Part::qty).default(0_i64);
        f.field(Part::secret).read_roles(["admin"]).write_roles(["admin"]);
        f.field(Part::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::DELETE)
            .allow(["writer"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            // `adder` adds parts but never changes one.
            .allow(["adder"], Ops::READ | Ops::CREATE)
    }

    /// A `writer` or `adder` reaches parts only through their doc, which it can't read.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        let writer_only = ctx.actor.has_any_role(&["writer", "adder"]) && !ctx.actor.has_any_role(&["editor", "admin"]);
        Ok(if writer_only && ctx.inline_parent() != Some("docs") {
            Access::Deny
        } else {
            decided
        })
    }

    async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
        match save.get(Part::label).as_deref() {
            Some("reveal") => {
                let secret = save.get(Part::secret).flatten().unwrap_or_default();
                save.set(Part::label, secret);
            }
            Some("steal") => save.set(Part::target_id, claimed(ctx, "steal")),
            Some("keep") => {
                let kept = save.get(Part::target_id).flatten();
                save.set(Part::target_id, kept);
            }
            Some("echo") => save.set(Part::label, "echo".to_owned()),
            Some("same") => save.set(Part::secret, Some("p3".to_owned())),
            Some("other") => save.set(Part::secret, Some("other".to_owned())),
            _ => {}
        }
        Ok(())
    }
}

/// An in-memory store for the hand-written resource.
#[derive(Default)]
pub struct Memory {
    rows: Mutex<BTreeMap<i64, Value>>,
}

impl Memory {
    fn row(&self, id: &str) -> Option<Value> {
        let id: i64 = id.parse().ok()?;
        self.rows.lock().expect("rows").get(&id).cloned()
    }

    fn insert(&self, data: Row) -> Value {
        let mut rows = self.rows.lock().expect("rows");
        let id = rows.keys().next_back().copied().unwrap_or(0) + 1;
        let mut row = data;
        row.insert("id".into(), json!(id));
        rows.insert(id, Value::Object(row.clone()));
        Value::Object(row)
    }
}

impl ResourceStore for Memory {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true).update(true)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        let data: Vec<Value> = self.rows.lock().expect("rows").values().cloned().collect();
        let total = Some(data.len() as u64);
        Box::pin(async move { Ok(ListPage::new(data, 1, 25, total)) })
    }

    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        if ctx.actor.has_role("read_error") {
            return Box::pin(async { Err(BackroomError::invalid_field("internal_column", "store sentinel")) });
        }
        let row = self.row(&id);
        Box::pin(async move { Ok(row) })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        let row = self.insert(data);
        Box::pin(async move { Ok(row) })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        let row = self.row(&id).ok_or(BackroomError::NotFound);
        Box::pin(async move { row })
    }
}

/// A hand-written global resource over [`Memory`], without transactions: a create takes the
/// unlocked path, with a default as its server value. It doesn't offer "Preview changes".
pub struct Note {
    pub store: Memory,
}

impl Resource for Note {
    type Store = Memory;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        "Notes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("body", FieldType::String),
            FieldDef::new("status", FieldType::String).default_value("draft"),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn tenancy(&self) -> ResourceTenancy {
        ResourceTenancy::Global
    }
    fn preview_changes(&self) -> bool {
        false
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

#[laravel::input(fills = Target)]
pub struct NewShelf {
    pub team_id: i64,
    #[validate(required, max_length(100))]
    pub name: String,
}

fn shelf_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("team_id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String).required(),
    ]
}

/// A hand-written tenant-bound resource over the targets' table: the kernel stamps its tenant
/// column on create, with no server-value function.
pub struct Shelves {
    pub store: ModelStore<Target>,
}

impl Resource for Shelves {
    type Store = ModelStore<Target>;

    fn slug(&self) -> &'static str {
        "shelves"
    }
    fn label(&self) -> &'static str {
        "Shelf"
    }
    fn plural_label(&self) -> &'static str {
        "Shelves"
    }
    fn fields(&self) -> Vec<FieldDef> {
        shelf_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn atomic_store(&self) -> Option<&dyn AtomicStore> {
        Some(&self.store)
    }
    fn tenancy(&self) -> ResourceTenancy {
        ResourceTenancy::Column("team_id")
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("main")
        .admin_roles(["admin"])
        .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
        .resource(Note {
            store: Memory::default(),
        })
        .resource(Shelves {
            store: ModelStore::read_only(shelf_fields()).with_create::<NewShelf>(),
        })
        .discover(MODULE)
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// A token for `id` with `roles` and `claims` (an object of integer claims).
pub async fn agent(app: &Application, id: &str, roles: &[&str], claims: Value) -> String {
    let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

/// Inserts one row into `table` and returns its id.
pub async fn insert(app: &Application, table: &'static str, values: Values) -> i64 {
    app.scope(async || common::insert_rows(table, vec![values]).await)
        .await
        .expect("seeded");
    app.scope(async || laravel::db::table(table).max::<i64>("id").await)
        .await
        .expect("id")
        .expect("a row")
}

/// A target of `team` named `name`.
pub async fn target(app: &Application, team: i64, name: &str) -> i64 {
    insert(app, "m47_targets", Values::new().set("team_id", team).set("name", name)).await
}

/// A doc of `team` titled `title`, linking to `target`.
pub async fn doc(app: &Application, team: i64, title: &str, target: Option<i64>) -> i64 {
    insert(
        app,
        "m47_docs",
        Values::new()
            .set("team_id", team)
            .set("title", title)
            .set("target_id", target)
            .set("secret", "s3"),
    )
    .await
}

/// A part of `doc` (team `team`) labelled `label`, linking to `target`, at `position`.
pub async fn part(app: &Application, team: i64, doc: i64, label: &str, target: Option<i64>, position: i64) -> i64 {
    insert(
        app,
        "m47_parts",
        Values::new()
            .set("team_id", team)
            .set("doc_id", doc)
            .set("target_id", target)
            .set("label", label)
            .set("position", position)
            .set("secret", "p3"),
    )
    .await
}

/// `GET` a doc: its body (asserting `200`).
pub async fn read(app: &Application, token: &str, id: i64) -> Value {
    let response = app.get(format!("{API}/resources/docs/records/{id}")).token(token).await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    body
}

/// The doc's `inline.parts` version.
pub async fn parts_version(app: &Application, token: &str, id: i64) -> String {
    read(app, token, id).await["inline"]["parts"]["version"]
        .as_str()
        .expect("a version")
        .to_owned()
}

/// `PATCH …/records/{id}/dry-run` with `body`: the status and the reply.
pub async fn preview_update(app: &Application, token: &str, id: i64, body: Value) -> (u16, Value) {
    let response = app
        .patch(format!("{API}/resources/docs/records/{id}/dry-run"))
        .token(token)
        .json(&body)
        .await;
    (response.status().as_u16(), response.json())
}

/// `POST …/dry-run` on `slug` with `body`: the status and the reply.
pub async fn preview_create(app: &Application, token: &str, slug: &str, body: Value) -> (u16, Value) {
    let response = app
        .post(format!("{API}/resources/{slug}/dry-run"))
        .token(token)
        .json(&body)
        .await;
    (response.status().as_u16(), response.json())
}

/// The change of `field` in `changes`, if any.
pub fn change<'a>(changes: &'a Value, field: &str) -> Option<&'a Value> {
    changes
        .as_array()
        .and_then(|changes| changes.iter().find(|change| change["field"] == field))
}
