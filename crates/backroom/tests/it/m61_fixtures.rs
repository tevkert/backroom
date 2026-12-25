//! The `m61_items` table, its resources, and a probing store for the list cursor tests.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime, Time};
use serde_json::Value;

pub const API: &str = "/api/admin/v2";

/// The test panel with this module's item resources.
pub fn panel() -> BackroomPanel {
    common::panel().discover(module_path!())
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
    pub alt_rank: Option<i64>,
    pub color: Option<String>,
    pub stamped_at: Timestamp,
    pub meta: Option<laravel::db::Json<Value>>,
    pub deleted_at: Option<Timestamp>,
}

/// The fields every item resource sorts by.
fn sortable(f: &mut Fields<Item>) {
    f.field(Item::label).sortable(true);
    f.field(Item::stamped_at).sortable(true);
    f.field(Item::alt_rank).sortable(true);
}

/// `rank` in each database's own order.
#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        o.slug("items");
    }

    fn fields(f: &mut Fields<Self>) {
        sortable(f);
        f.field(Item::rank).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct FirstItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
    pub stamped_at: Timestamp,
}

/// `rank` with `NULL`s first.
#[backroom::resource]
impl ModelResource for FirstItem {
    fn options(o: &mut Options<Self>) {
        o.slug("first_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(FirstItem::label).sortable(true);
        f.field(FirstItem::stamped_at).sortable(true);
        f.field(FirstItem::rank).sortable(true).nulls_first();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct LastItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
    pub stamped_at: Timestamp,
}

/// `rank` with `NULL`s last.
#[backroom::resource]
impl ModelResource for LastItem {
    fn options(o: &mut Options<Self>) {
        o.slug("last_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(LastItem::label).sortable(true);
        f.field(LastItem::stamped_at).sortable(true);
        f.field(LastItem::rank).sortable(true).nulls_last();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct TypedItem {
    pub id: i64,
    pub label: String,
    pub stamped_at: Timestamp,
    pub day: Option<Date>,
    pub local_at: Option<DateTime>,
    pub opens: Option<Time>,
    pub code: Option<Uuid>,
    pub amount: Option<Decimal>,
    pub flag: Option<bool>,
    pub ratio: Option<f32>,
    pub score: Option<f64>,
    pub fine_at: Option<Timestamp>,
}

/// A sort column of each kind whose stored spelling can differ from the one the model writes.
#[backroom::resource]
impl ModelResource for TypedItem {
    fn options(o: &mut Options<Self>) {
        o.slug("typed_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TypedItem::label);
        f.field(TypedItem::stamped_at).sortable(true);
        f.field(TypedItem::day).sortable(true);
        f.field(TypedItem::local_at).sortable(true);
        f.field(TypedItem::opens).sortable(true);
        f.field(TypedItem::code).sortable(true);
        f.field(TypedItem::amount).sortable(true);
        f.field(TypedItem::flag).sortable(true);
        f.field(TypedItem::ratio).sortable(true);
        f.field(TypedItem::score).sortable(true);
        f.field(TypedItem::fine_at).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct StrictItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
}

/// `rank` declared as not accepting `null` input, over a column that holds `NULL`s.
#[backroom::resource]
impl ModelResource for StrictItem {
    fn options(o: &mut Options<Self>) {
        o.slug("strict_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(StrictItem::rank).sortable(true).nullable(false);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct ShadowItem {
    pub id: i64,
    pub label: String,
    pub stamped_at: Timestamp,
    pub backroom_bound_stamped_at: Option<String>,
}

/// A model with a column named like what a page reads beside its rows.
#[backroom::resource]
impl ModelResource for ShadowItem {
    fn options(o: &mut Options<Self>) {
        o.slug("shadow_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ShadowItem::label);
        f.field(ShadowItem::stamped_at).sortable(true);
        f.field(ShadowItem::backroom_bound_stamped_at);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct SerialItem {
    pub id: i64,
    pub label: String,
    pub serial: Option<u64>,
}

/// An unsigned 64-bit column.
#[backroom::resource]
impl ModelResource for SerialItem {
    fn options(o: &mut Options<Self>) {
        o.slug("serial_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(SerialItem::label);
        f.field(SerialItem::serial).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Warm,
    Cold,
    Mild,
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct ToneItem {
    pub id: i64,
    pub label: String,
    pub tone: Option<Tone>,
}

/// An enum column.
#[backroom::resource]
impl ModelResource for ToneItem {
    fn options(o: &mut Options<Self>) {
        o.slug("tone_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ToneItem::label);
        f.field(ToneItem::tone).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct ToneText {
    pub id: i64,
    pub label: String,
    pub tone: Option<String>,
}

/// The enum column read as text.
#[backroom::resource]
impl ModelResource for ToneText {
    fn options(o: &mut Options<Self>) {
        o.slug("tone_texts");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ToneText::label);
        f.field(ToneText::tone).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A JSON string the model reads as its text.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::db::Json)]
#[serde(transparent)]
pub struct Note(pub String);

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct NoteItem {
    pub id: i64,
    pub label: String,
    pub note: Option<Note>,
}

/// A JSON column whose values are strings.
#[backroom::resource]
impl ModelResource for NoteItem {
    fn options(o: &mut Options<Self>) {
        o.slug("note_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(NoteItem::label);
        f.field(NoteItem::note).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_codes")]
#[derive(Admin)]
pub struct Code {
    pub id: Uuid,
    pub label: String,
    pub tier: Option<i64>,
    pub bin_code: Option<Uuid>,
}

/// Keyed by UUIDs stored in either case.
#[backroom::resource]
impl ModelResource for Code {
    fn options(o: &mut Options<Self>) {
        o.slug("codes");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Code::id).sortable(true);
        f.field(Code::label);
        f.field(Code::tier).sortable(true);
        f.field(Code::bin_code).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A model that claims `rank` is never `NULL`: never registered (its rows wouldn't load), only
/// inferred, so its fields can be reused on another model's store.
#[model(table = "m61_items")]
#[derive(Admin)]
pub struct Claimed {
    pub id: i64,
    pub label: String,
    pub rank: i64,
}

#[model(table = "m61_vendors")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn options(o: &mut Options<Self>) {
        o.slug("item_vendors");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct ShapedItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
    pub color: Option<String>,
    pub vendor_id: Option<i64>,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Vendor>>,
    pub stamped_at: Timestamp,
    pub meta: Option<laravel::db::Json<Value>>,
}

/// One list for every shape of sort, grouping, view and named filter a cursor meets.
#[backroom::resource]
impl ModelResource for ShapedItem {
    fn options(o: &mut Options<Self>) {
        o.slug("shaped_items")
            .search((ShapedItem::label,))
            .group_by(ShapedItem::stamped_at);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(ShapedItem::rank).sortable(true);
        f.field(ShapedItem::stamped_at).sortable(true).filterable(true);
        f.field(ShapedItem::label)
            .sortable(true)
            .filterable(true)
            .sort_by((ShapedItem::label, ShapedItem::color));
        f.field(ShapedItem::color)
            .sortable(true)
            .sort_by_path(ShapedItem::meta, "n");
        f.field(ShapedItem::vendor_id).sortable(true);
        f.via("vendor_name", ShapedItem::vendor_id, Vendor::name).sortable(true);
        f.computed("shout", (ShapedItem::rank,), |(rank,): (Option<i64>,)| {
            rank.map(|rank| rank * 10)
        })
        .sort_by((ShapedItem::rank,));
    }

    fn filters() -> Filters<Self> {
        filters![Filter::new("tint", |color: String| {
            Clause::sql((ShapedItem::color,), ShapedItem::color.eq(color))
        })]
    }

    fn views() -> Views<Self> {
        views![
            View::new("ranked", "Ranked")
                .filter(field(ShapedItem::rank).is_not_null())
                .sort(ShapedItem::stamped_at, Direction::Desc),
            View::new("red", "Red").filter(Clause::sql(
                (ShapedItem::color,),
                ShapedItem::color.eq("red".to_owned())
            )),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct KeyedItem {
    pub id: i64,
    pub label: String,
}

/// A key whose sort follows other columns too.
#[backroom::resource]
impl ModelResource for KeyedItem {
    fn options(o: &mut Options<Self>) {
        o.slug("keyed_items");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(KeyedItem::id)
            .sortable(true)
            .sort_by((KeyedItem::label, KeyedItem::id));
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct BigItem {
    pub id: i64,
    pub label: String,
}

/// A large table: its manifest entry hints at cursor paging.
#[backroom::resource]
impl ModelResource for BigItem {
    fn options(o: &mut Options<Self>) {
        o.slug("big_items").large_table();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// What a [`Probe`] store does, shared with its test.
pub struct ProbeState {
    /// Whether the store reads a bound on a `NULL` sort value.
    pub null_ok: AtomicBool,
    /// The placement the store reports: 0 the model store's, 1 first, 2 last.
    pub placement: AtomicU8,
    /// How many times `list` ran.
    pub lists: AtomicUsize,
    /// How many of those reads started after a keyset bound.
    pub afters: AtomicUsize,
    /// Rows lose this column (1 `rank`), or have a boolean key (2).
    pub damage: AtomicU8,
    /// The form of the model store's bounds the probe passes on: 0 its own, 1 none (its pages
    /// carry listed values only), 2 another database's, 3 its own but its pages carry none.
    pub form: AtomicU8,
    /// SQL the next `list` runs once, right after its read, with `{id}` the id of the page's last
    /// row (the one a cursor or the next export chunk starts after): a write that lands between
    /// the read and anything done with its rows.
    pub after_read: Mutex<Option<String>>,
    /// Whether the store says its listed values bound a keyset exactly.
    pub exact: AtomicBool,
}

impl ProbeState {
    pub const fn new() -> Self {
        Self {
            null_ok: AtomicBool::new(true),
            placement: AtomicU8::new(0),
            lists: AtomicUsize::new(0),
            afters: AtomicUsize::new(0),
            damage: AtomicU8::new(0),
            form: AtomicU8::new(0),
            after_read: Mutex::new(None),
            exact: AtomicBool::new(false),
        }
    }

    pub fn lists(&self) -> usize {
        self.lists.load(Ordering::SeqCst)
    }
}

impl Default for ProbeState {
    fn default() -> Self {
        Self::new()
    }
}

/// A custom store over the items' model store that changes only what its [`ProbeState`] says, and
/// fails loudly if it's ever handed a `NULL` bound it didn't ask for.
pub struct Probe {
    inner: ModelStore<Item>,
    state: &'static ProbeState,
}

impl ResourceStore for Probe {
    fn capabilities(&self) -> StoreCapabilities {
        self.inner.capabilities()
    }

    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            self.state.lists.fetch_add(1, Ordering::SeqCst);
            if q.after.is_some() {
                self.state.afters.fetch_add(1, Ordering::SeqCst);
            }
            let null_bound = q
                .after
                .as_ref()
                .is_some_and(|after| after.value.as_ref().is_some_and(Value::is_null));
            assert!(
                !null_bound || self.state.null_ok.load(Ordering::SeqCst),
                "handed a NULL bound it can't read"
            );
            let per_page = usize::try_from(q.per_page).unwrap_or(usize::MAX);
            let mut page = self.inner.list(ctx, q, scope).await?;
            let write = self.state.after_read.lock().expect("unpoisoned").take();
            if let (Some(sql), Some(last)) = (write, page.data.get(per_page.min(page.data.len()).wrapping_sub(1))) {
                let sql = sql.replace("{id}", &last["id"].to_string());
                let db = laravel::db::default_connection().expect("a connection");
                db.query(laravel::db::AssertSqlSafe(sql))
                    .statement()
                    .await
                    .expect("the write after the read");
            }
            if matches!(self.state.form.load(Ordering::SeqCst), 1 | 3) {
                page.bounds.clear();
            }
            match self.state.damage.load(Ordering::SeqCst) {
                1 => {
                    for row in &mut page.data {
                        row.as_object_mut().expect("an object").remove("rank");
                    }
                }
                2 => {
                    for row in &mut page.data {
                        row["id"] = Value::Bool(true);
                    }
                }
                _ => {}
            }
            Ok(page)
        })
    }

    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.inner.get(ctx, id, scope)
    }

    fn count<'a>(
        &'a self,
        ctx: &'a AdminContext,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<u64, BackroomError>> {
        self.inner.count(ctx, filter)
    }

    fn supports_filter_expr(&self) -> bool {
        self.inner.supports_filter_expr()
    }

    fn db_connection(&self) -> Option<Option<&'static str>> {
        self.inner.db_connection()
    }

    fn link_key_kinds(&self, kinds: std::collections::BTreeMap<String, FieldType>) {
        self.inner.link_key_kinds(kinds);
    }

    fn supports_peek(&self) -> bool {
        true
    }

    fn supports_keyset(&self) -> bool {
        true
    }

    fn supports_null_keyset(&self) -> bool {
        self.state.null_ok.load(Ordering::SeqCst)
    }

    fn keyset_by_listed_values(&self) -> bool {
        self.state.exact.load(Ordering::SeqCst)
    }

    fn bound_form(&self) -> Option<String> {
        match self.state.form.load(Ordering::SeqCst) {
            1 => None,
            2 => Some("elsewhere".to_owned()),
            _ => self.inner.bound_form(),
        }
    }

    fn null_placement(&self, field: &FieldDef, descending: bool) -> Option<bool> {
        match self.state.placement.load(Ordering::SeqCst) {
            1 => Some(true),
            2 => Some(false),
            _ => self.inner.null_placement(field, descending),
        }
    }
}

/// A hand-written resource over [`Probe`].
pub struct Probed {
    pub slug: &'static str,
    pub fields: Vec<FieldDef>,
    pub store: Probe,
}

impl Probed {
    /// The items' inferred fields, `rank`, `label`, `alt_rank` and `stamped_at` sortable, over a
    /// probe sharing `state`.
    pub fn new(slug: &'static str, state: &'static ProbeState) -> Self {
        let mut fields = backroom::model_resource::infer::<Item>().expect("inferred").fields;
        for field in &mut fields {
            if ["rank", "label", "alt_rank", "stamped_at"].contains(&field.name.as_str()) {
                field.sortable = true;
            }
        }
        Self {
            slug,
            store: Probe {
                inner: ModelStore::<Item>::read_only(fields.clone()),
                state,
            },
            fields,
        }
    }

    /// A probed resource whose store is a plain read-only model store over `fields`.
    pub fn plain(slug: &'static str, fields: Vec<FieldDef>) -> Plain {
        Plain {
            slug,
            store: ModelStore::<Item>::read_only(fields.clone()),
            fields,
        }
    }
}

impl Resource for Probed {
    type Store = Probe;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Item"
    }
    fn plural_label(&self) -> &'static str {
        "Items"
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// A hand-written resource over a read-only model store of the items.
pub struct Plain {
    pub slug: &'static str,
    pub fields: Vec<FieldDef>,
    pub store: ModelStore<Item>,
}

impl Resource for Plain {
    type Store = ModelStore<Item>;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Item"
    }
    fn plural_label(&self) -> &'static str {
        "Items"
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// Fourteen items: labels with ties, ranks with ties and a run of `NULL`s (ids 5 and 6) besides
/// scattered ones, stamps with ties; `alt_rank` mirrors `rank`.
pub async fn seed(app: &Application) {
    let rows: [(&str, Option<i64>, &str); 14] = [
        ("b", Some(3), "2026-01-01T00:00:00Z"),
        ("a", None, "2026-01-02T00:00:00Z"),
        ("b", Some(1), "2026-01-01T00:00:00Z"),
        ("c", Some(3), "2026-01-03T00:00:00Z"),
        ("a", None, "2026-01-02T00:00:00Z"),
        ("b", None, "2026-01-01T00:00:00Z"),
        ("c", Some(2), "2026-01-03T00:00:00Z"),
        ("a", Some(3), "2026-01-02T00:00:00Z"),
        ("b", None, "2026-01-01T00:00:00Z"),
        ("c", Some(1), "2026-01-03T00:00:00Z"),
        ("a", Some(2), "2026-01-02T00:00:00Z"),
        ("b", None, "2026-01-01T00:00:00Z"),
        ("c", Some(2), "2026-01-03T00:00:00Z"),
        ("a", None, "2026-01-02T00:00:00Z"),
    ];
    app.scope(async move || {
        common::insert_rows(
            "m61_items",
            rows.into_iter()
                .map(|(label, rank, stamp)| {
                    let stamp: Timestamp = stamp.parse().expect("timestamp");
                    Values::new()
                        .set("label", label.to_owned())
                        .set("rank", rank)
                        .set("alt_rank", rank)
                        .set("color", if rank == Some(3) { "red" } else { "blue" }.to_owned())
                        .set("stamped_at", stamp)
                })
                .collect(),
        )
        .await
    })
    .await
    .expect("seed");
}

/// An admin's bearer token.
pub async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// The list reply at `url` (under the API root), which must be `200`.
pub async fn get(app: &Application, token: &str, url: &str) -> Value {
    let response = app.get(format!("{API}{url}")).token(token).await;
    response.assert_ok();
    response.json()
}

/// The ids of a reply's rows.
pub fn ids(reply: &Value) -> Vec<i64> {
    reply["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect()
}

/// One list read by cursor from page 1 to the end: every page's ids and its `page`.
pub struct Chain {
    pub pages: Vec<Vec<i64>>,
    pub numbers: Vec<u64>,
    /// How many of the pages were read by cursor.
    pub by_cursor: usize,
}

impl Chain {
    pub fn ids(&self) -> Vec<i64> {
        self.pages.concat()
    }
}

/// Follows `next_cursor` from `/resources/{slug}?{query}`: each reply sends one exactly when
/// `has_more` is set.
pub async fn chain(app: &Application, token: &str, slug: &str, query: &str) -> Chain {
    let base = format!("/resources/{slug}?{query}");
    let mut url = base.clone();
    let mut chain = Chain {
        pages: Vec::new(),
        numbers: Vec::new(),
        by_cursor: 0,
    };
    loop {
        let reply = get(app, token, &url).await;
        chain.pages.push(ids(&reply));
        chain.numbers.push(reply["page"].as_u64().expect("a page"));
        let more = reply["has_more"].as_bool().expect("has_more");
        match reply.get("next_cursor").and_then(Value::as_str) {
            Some(cursor) => {
                assert!(more, "{url}: a cursor past the last page");
                url = format!("{base}&cursor={cursor}");
                chain.by_cursor += 1;
            }
            None => {
                assert!(!more, "{url}: no cursor while more rows follow");
                return chain;
            }
        }
        assert!(chain.pages.len() < 100, "{url}: runaway chain");
    }
}

/// Reads `/resources/{slug}?{query}` to the end as a client does: by `next_cursor` where a reply
/// sends one, by the next page number where it answers `has_more` without one.
pub async fn client_chain(app: &Application, token: &str, slug: &str, query: &str) -> Chain {
    let base = format!("/resources/{slug}?{query}");
    let mut url = base.clone();
    let mut chain = Chain {
        pages: Vec::new(),
        numbers: Vec::new(),
        by_cursor: 0,
    };
    loop {
        let reply = get(app, token, &url).await;
        chain.pages.push(ids(&reply));
        let page = reply["page"].as_u64().expect("a page");
        chain.numbers.push(page);
        match (
            reply.get("next_cursor").and_then(Value::as_str),
            reply["has_more"].as_bool(),
        ) {
            (Some(cursor), _) => {
                url = format!("{base}&cursor={cursor}");
                chain.by_cursor += 1;
            }
            (None, Some(true)) => url = format!("{base}&page={}", page + 1),
            (None, _) => return chain,
        }
        assert!(chain.pages.len() < 100, "{url}: runaway chain");
    }
}

/// Runs `sql` in the test's transaction.
pub async fn statement(app: &Application, sql: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("statement");
}

/// One item per `stamps` (`HH:MM` on one day, stored as `YYYY-MM-DD HH:MM:SS` text where the
/// database keeps text), and their ids in order.
pub async fn stamped(app: &Application, stamps: &[String]) -> Vec<i64> {
    let rows = stamps
        .iter()
        .map(|stamp| format!("('x', '2026-01-01 {stamp}:00')"))
        .collect::<Vec<_>>()
        .join(", ");
    statement(app, format!("INSERT INTO m61_items (label, stamped_at) VALUES {rows}")).await;
    let first = common::count_sql(app, "SELECT MIN(id) FROM m61_items".to_owned()).await;
    (first..first + stamps.len() as i64).collect()
}

/// The ids of an export's JSON lines.
pub fn exported_ids(text: &str) -> Vec<i64> {
    text.lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("a JSON line")["id"]
                .as_i64()
                .expect("an id")
        })
        .collect()
}

/// The whole list at `/resources/{slug}?{query}` in one offset page.
pub async fn whole(app: &Application, token: &str, slug: &str, query: &str) -> Vec<i64> {
    ids(&get(app, token, &format!("/resources/{slug}?{query}&per_page=100")).await)
}

/// The `422` on `cursor` with `message`.
pub fn refused(response: &laravel::testing::TestResponse, message: &str) {
    response.assert_status(422);
    let body = response.json();
    assert_eq!(body["error"]["code"], "validation_failed", "{body}");
    assert_eq!(
        common::english(&body["error"]["fields"]["cursor"][0]),
        message,
        "{body}"
    );
}

pub const WITH_PAGE: &str = "Send `cursor` or `page`, not both.";
pub const UNAVAILABLE: &str = "This list can't continue from a cursor; use `page`.";
pub const INVALID: &str = "This list position no longer applies; start again from the first page.";
