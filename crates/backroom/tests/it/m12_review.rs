//! Kernel regressions and test gaps: exports, aggregates, action connections and boot checks.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::token;
use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use backroom::{CountQuery, Total};
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// A company (over `vendors`); archived ones are out of every path.
#[model(table = "vendors")]
#[derive(Admin)]
pub struct Firm {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub archived_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Firm {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Firm::archived_at).is_null())
    }

    fn options(o: &mut Options<Self>) {
        o.related(Shade::vendor_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Firm::id);
        f.field(Firm::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot", "pricing"], Ops::READ)
    }
}

/// A part (over `parts`).
#[model(table = "parts")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub status: String,
    pub stock: i64,
    pub owner_email: String,
    pub specs: Option<serde_json::Value>,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Firm>>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn options(o: &mut Options<Self>) {
        o.search((Item::id, Item::name));
        o.per_page([5, 10]);
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((Item::name, Item::owner_email, Item::stock));
        f.field(Item::id);
        f.field(Item::name).sort_by((Item::name, Item::sku));
        f.field(Item::stock).filterable(true).sortable(true);
        f.field(Item::owner_email).read_roles(["admin"]);
        f.field(Item::vendor_id);
        f.computed("sku_lower", (Item::sku,), |(sku,): (String,)| sku.to_lowercase());
    }

    fn filters() -> Filters<Self> {
        filters![
            // An unreadable transparent column beside an opaque operand.
            Filter::toggle("mixed", || {
                field(Item::owner_email).eq("x") & Clause::sql((Item::specs,), Item::specs.path("color").eq("red"))
            })
            .roles(["admin", "pricing"]),
        ]
    }

    fn views() -> Views<Self> {
        views![View::new("low", "Low").filter(field(Item::stock).lt(50_i64))]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["pricing"], Ops::READ)
            .allow(["lister"], Ops::LIST)
            .scope(["cheap"], Ops::LIST, field(Item::stock).lt(100_i64))
            .scope(["cheap"], Ops::EXPORT, field(Item::stock).lt(10_i64))
    }
}

/// Every row is outside its base clause.
#[model(table = "vendors")]
#[derive(Admin)]
pub struct Ghost {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Ghost {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Ghost::id).lt(0_i64))
    }

    fn views() -> Views<Self> {
        views![
            View::new("named", "Named")
                .filter(field(Ghost::name).is_not_null())
                .badge(Tone::Info)
        ]
    }

    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::count("Ghosts"),
            Metric::trend("Arrivals", Ghost::created_at).ranges([Range::Days(30)]),
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Parts again (over `parts`).
#[model(table = "parts")]
#[derive(Admin)]
pub struct Shade {
    pub id: i64,
    pub name: String,
    pub owner_email: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub vendor: BelongsTo<Option<Firm>>,
}

/// Parts again, every one outside the base clause: a related list on firms, and a sort through a
/// column only admins read.
#[backroom::resource]
impl ModelResource for Shade {
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Shade::id).lt(0_i64))
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shade::vendor_id).filterable(true);
        f.field(Shade::owner_email).read_roles(["admin"]);
        f.field(Shade::name).sort_by((Shade::name, Shade::owner_email));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["pricing"], Ops::READ)
    }
}

/// A list searched by integers only (over `hits`).
#[model(table = "hits")]
#[derive(Admin)]
pub struct Counter {
    pub id: i64,
    pub path: String,
    pub status: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Counter {
    fn options(o: &mut Options<Self>) {
        o.search((Counter::id, Counter::status));
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A table that doesn't exist: its badge and view counts fail.
#[model(table = "no_such_table")]
#[derive(Admin)]
pub struct Phantom {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Phantom {
    fn options(o: &mut Options<Self>) {
        o.badge(Tone::Critical);
    }

    fn views() -> Views<Self> {
        views![View::new("any", "Any").filter(field(Phantom::id).gt(0_i64))]
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Moves a firm's name (through the typed loader).
#[backroom::action(mutating, roles("admin"))]
async fn shout_firms(firms: Targets<Firm>) -> backroom::Result<ActionResponse> {
    let models = firms.models().await?;
    Ok(ActionResponse::message(format!("{} shouted", models.len())))
}

/// A store that filters but has no opaque conditions and no typed targets.
struct Plain {
    inner: ModelStore<Firm>,
}

impl ResourceStore for Plain {
    fn capabilities(&self) -> StoreCapabilities {
        self.inner.capabilities()
    }
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        self.inner.list(ctx, q, scope)
    }
    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.inner.get(ctx, id, scope)
    }
    fn supports_filter_expr(&self) -> bool {
        true
    }
    fn db_connection(&self) -> Option<Option<&'static str>> {
        Some(None)
    }
}

fn firm_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).sortable(),
        FieldDef::new("name", FieldType::String),
    ]
}

struct PlainFirms {
    store: Plain,
}

impl Resource for PlainFirms {
    type Store = Plain;

    fn slug(&self) -> &'static str {
        "plain-firms"
    }
    fn label(&self) -> &'static str {
        "Plain firm"
    }
    fn plural_label(&self) -> &'static str {
        "Plain firms"
    }
    fn fields(&self) -> Vec<FieldDef> {
        firm_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![erase_action(shout_firms)]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("opaque") {
                let clause = Clause::<Firm>::sql((Firm::name,), Firm::name.eq("Acme"))
                    .into_expr()
                    .map_err(BackroomError::Config)?;
                Access::Scope(clause)
            } else {
                Access::Allow
            })
        })
    }
}

/// A store with a base clause that doesn't compile.
struct Broken {
    store: ModelStore<Firm>,
}

impl Resource for Broken {
    type Store = ModelStore<Firm>;

    fn slug(&self) -> &'static str {
        "broken"
    }
    fn label(&self) -> &'static str {
        "Broken"
    }
    fn plural_label(&self) -> &'static str {
        "Broken"
    }
    fn fields(&self) -> Vec<FieldDef> {
        broken_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// The firm fields, sortable by name too: a list by a text column whose page could continue by
/// cursor.
fn broken_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).sortable(),
        FieldDef::new("name", FieldType::String).sortable(),
    ]
}

/// A store whose list reports a total but that can't count a predicate.
struct Uncounted;

impl ResourceStore for Uncounted {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true).paginate(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move {
            let start = (q.page - 1) * q.per_page;
            Ok(ListPage::new(
                (start..7.min(start + q.per_page))
                    .map(|id| json!({ "id": id + 1 }))
                    .collect(),
                q.page,
                q.per_page,
                Some(7),
            ))
        })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

struct UncountedResource;

impl Resource for UncountedResource {
    type Store = Uncounted;

    fn slug(&self) -> &'static str {
        "uncounted"
    }
    fn label(&self) -> &'static str {
        "Uncounted"
    }
    fn plural_label(&self) -> &'static str {
        "Uncounted"
    }
    fn per_page_options(&self) -> &'static [u64] {
        &[5]
    }
    fn totals(&self) -> Totals {
        Totals::UpTo(5)
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer).sortable()]
    }
    fn store(&self) -> &Self::Store {
        &Uncounted
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// `Uncounted`, tallying its predicate counts (only `count_is_asked_once` reads it).
struct Tallied {
    counts: AtomicUsize,
}

static TALLIED: Tallied = Tallied {
    counts: AtomicUsize::new(0),
};

impl ResourceStore for Tallied {
    fn capabilities(&self) -> StoreCapabilities {
        Uncounted.capabilities()
    }
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Uncounted.list(ctx, q, scope).await })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
    fn count_matching<'a>(&'a self, _: &'a AdminContext, _: CountQuery) -> BoxFuture<'a, Result<Total, BackroomError>> {
        self.counts.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Total::Unavailable) })
    }
}

struct TalliedResource;

impl Resource for TalliedResource {
    type Store = Tallied;

    fn slug(&self) -> &'static str {
        "tallied"
    }
    fn label(&self) -> &'static str {
        "Tallied"
    }
    fn plural_label(&self) -> &'static str {
        "Tallied"
    }
    fn per_page_options(&self) -> &'static [u64] {
        &[5]
    }
    fn totals(&self) -> Totals {
        Totals::UpTo(5)
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &TALLIED
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m12-review")
            .admin_roles(["admin"])
            .resource(PlainFirms {
                store: Plain {
                    inner: ModelStore::read_only(firm_fields()),
                },
            })
            .resource(Broken {
                store: ModelStore::read_only(broken_fields()).with_base_query(FilterExpr::eq("nope", 1)),
            })
            .resource(UncountedResource)
            .resource(TalliedResource)
            .discover(module_path!()),
    )
    .create()
}

const API: &str = "/api/admin/v2";

fn stamped(values: laravel::db::Values) -> laravel::db::Values {
    values
        .set(
            "created_at",
            "2026-01-01T00:00:00Z"
                .parse::<laravel::time::Timestamp>()
                .expect("timestamp"),
        )
        .set(
            "updated_at",
            "2026-01-01T00:00:00Z"
                .parse::<laravel::time::Timestamp>()
                .expect("timestamp"),
        )
}

async fn seed(app: &Application, items: i64) {
    app.scope(async move || -> laravel::Result<()> {
        for (id, name, archived) in [(1_i64, "Acme", None), (2, "Gone", Some("2025-01-01T00:00:00Z"))] {
            laravel::db::table("vendors")
                .insert(stamped(
                    laravel::db::Values::new()
                        .set("id", id)
                        .set("name", name.to_owned())
                        .set("code", name.to_uppercase())
                        .set(
                            "archived_at",
                            archived.map(|at| at.parse::<laravel::time::Timestamp>().expect("timestamp")),
                        ),
                ))
                .await?;
        }
        for id in 1..=items {
            laravel::db::table("parts")
                .insert(stamped(
                    laravel::db::Values::new()
                        .set("id", id)
                        .set(
                            "name",
                            if id % 2 == 0 {
                                "Even".to_owned()
                            } else {
                                "Odd".to_owned()
                            },
                        )
                        .set("sku", format!("SKU-{id}"))
                        .set("status", "stocked".to_owned())
                        .set("price", "1.00".parse::<laravel::numeric::Decimal>().expect("decimal"))
                        .set("stock", id)
                        .set("active", true)
                        .set("owner_email", format!("o{id}@x.example"))
                        .set("vendor_id", Some(if id % 3 == 0 { 2_i64 } else { 1 })),
                ))
                .await?;
        }
        for (id, path, status) in [(1_i64, "/a", 200_i64), (2, "/b", 404)] {
            laravel::db::table("hits")
                .insert(stamped(
                    laravel::db::Values::new()
                        .set("id", id)
                        .set("path", path.to_owned())
                        .set("status", status),
                ))
                .await?;
        }
        common::sync_ids(&["vendors", "parts", "hits"]).await
    })
    .await
    .expect("seeded");
}

async fn get(app: &Application, raw: &str, path: &str) -> laravel::testing::TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

fn actor(kind: ActorKind, roles: &[&str]) -> Actor {
    Actor::new("user:test", kind).roles(roles.iter().copied())
}

// --- Opus-5: the base clause empties every path ------------------------------------------------

#[laravel::test(app = app)]
async fn an_exclude_all_base_clause_empties_every_path(app: Application) {
    seed(&app, 3).await;
    // A vendor that arrived today: inside the trend's window, outside the base clause.
    app.scope(async move || {
        laravel::db::table("vendors")
            .insert(
                laravel::db::Values::new()
                    .set("name", "New".to_owned())
                    .set("code", "NEW".to_owned())
                    .set("created_at", laravel::now().timestamp())
                    .set("updated_at", laravel::now().timestamp()),
            )
            .await
    })
    .await
    .expect("seeded");
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    assert_eq!(get(&app, &admin, "/resources/ghosts").await.json()["data"], json!([]));
    get(&app, &admin, "/resources/ghosts/records/1")
        .await
        .assert_not_found();
    let metrics = get(&app, &admin, "/metrics/ghosts").await.json();
    // Each metric is an item envelope; its card is `data`.
    let card = |name: &str| {
        metrics["data"]
            .as_array()
            .expect("metrics")
            .iter()
            .find(|item| item["metric"] == name)
            .map(|item| item["data"].clone())
            .unwrap_or_default()
    };
    let ghosts = card("ghosts");
    assert_eq!(ghosts["value"], 0, "{ghosts}");
    let trend = card("arrivals");
    assert_eq!(trend["total"], 0, "{trend}");
    let values = trend["series"][0]["values"].as_array().expect("values");
    assert!(!values.is_empty(), "{trend}");
    assert!(values.iter().all(|value| *value == 0), "every bucket is empty: {trend}");
    let views = get(&app, &admin, "/resources/ghosts/views").await.json();
    assert_eq!(views["data"], json!([{ "name": "named", "count": 0, "exact": true }]));
    let badges = get(&app, &admin, "/badges").await.json();
    assert!(badges["data"].get("ghosts").is_none(), "{badges}");
    let export = get(&app, &admin, "/resources/ghosts/export?format=jsonl").await;
    export.assert_ok();
    assert_eq!(export.text(), "");
    // Labels into a resource with a base clause leave out the rows outside it.
    let items = get(&app, &admin, "/resources/items?per_page=5").await.json();
    assert!(items["labels"]["vendor_id"].get("2").is_none(), "{}", items["labels"]);
    assert_eq!(items["labels"]["vendor_id"]["1"], "Acme");
    // A related list into a resource with an exclude-all base clause lists nothing and counts none,
    // although parts point at the firm.
    let schema = get(&app, &admin, "/schema").await.json();
    let firms = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "firms")
        .expect("firms")
        .clone();
    assert!(
        firms["related"]
            .as_array()
            .expect("related")
            .iter()
            .any(|list| list["resource"] == "shades"),
        "{}",
        firms["related"]
    );
    let related = get(&app, &admin, "/resources/shades?filter[vendor_id][eq]=1&per_page=10")
        .await
        .json();
    assert_eq!(related["data"], json!([]), "{related}");
    let counted = get(&app, &admin, "/resources/shades/count?filter[vendor_id][eq]=1")
        .await
        .json();
    assert_eq!(counted, json!({ "total": 0, "exact": true }));
}

#[laravel::test(app = app)]
async fn a_base_clause_that_doesnt_compile_issues_no_sql(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    let outcome = app
        .scope(async move || {
            laravel::db::listen(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            let ctx = runtime.context(actor(ActorKind::Human, &["admin"]), Surface::Api, "t");
            // By a text column, so the page reads its bounds' catalog facts (on MySQL) after the
            // query compiles, never before.
            let mut request = ListRequest::default();
            request.sort = Some("name".to_owned());
            enforce::list(&runtime, &ctx, "broken", request).await
        })
        .await;
    assert!(matches!(outcome, Err(BackroomError::Forbidden(_))), "{outcome:?}");
    assert_eq!(queries.load(Ordering::SeqCst), 0, "no SQL ran");
}

// --- Opus-5: opaque clauses ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn opaque_clauses_check_every_operand_and_need_store_support(app: Application) {
    seed(&app, 3).await;
    let pricing = token(&app, "user:pricing", ActorKind::Human, &["pricing"]).await;
    let mixed = get(&app, &pricing, "/resources/items?filter[mixed]=true").await;
    mixed.assert_forbidden();
    assert_eq!(mixed.json()["error"]["message"], "You can't filter by `mixed`.");
    let opaque = token(&app, "user:opaque", ActorKind::Human, &["opaque"]).await;
    let refused = get(&app, &opaque, "/resources/plain-firms").await;
    refused.assert_forbidden();
    assert_eq!(
        refused.json()["error"]["message"],
        "This resource can't enforce row scopes."
    );
}

#[laravel::test(app = app)]
async fn typed_loaders_refuse_targets_a_store_cant_check(app: Application) {
    seed(&app, 1).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let run = app
        .post(format!("{API}/resources/plain-firms/actions/shout_firms"))
        .token(&admin)
        .json(json!({ "target_ids": ["1"] }))
        .await;
    run.assert_forbidden();
    assert!(
        run.json()["error"]["message"]
            .as_str()
            .expect("message")
            .contains("weren't checked"),
        "{}",
        run.text()
    );
}

// --- Opus-5: export -----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn custom_sorts_export_in_offset_chunks_with_labels_per_chunk(app: Application) {
    seed(&app, 1_100).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let text = get(&app, &admin, "/resources/items/export?format=jsonl&sort=name")
        .await
        .text();
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("json"))
        .collect();
    assert_eq!(rows.len(), 1_100);
    let keys: Vec<(String, String, i64)> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().expect("name").to_owned(),
                row["sku"].as_str().map(str::to_owned).unwrap_or_default(),
                row["id"].as_i64().expect("id"),
            )
        })
        .collect();
    let mut ids: Vec<i64> = keys.iter().map(|(_, _, id)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 1_100, "no row twice");
    assert!(keys.windows(2).all(|pair| pair[0].0 <= pair[1].0), "sorted by name");
    let last = rows.last().expect("a row");
    let vendor = last["vendor_id"].as_i64().expect("vendor");
    if vendor == 1 {
        assert_eq!(last["_labels"]["vendor_id"], "Acme", "labels in the last chunk: {last}");
    } else {
        assert_eq!(
            last["_labels"]["vendor_id"],
            Value::Null,
            "an archived vendor has no label: {last}"
        );
    }
    let acme = rows
        .iter()
        .rev()
        .find(|row| row["vendor_id"] == 1)
        .expect("an Acme part");
    assert_eq!(acme["_labels"]["vendor_id"], "Acme");
}

#[laravel::test(app = app)]
async fn views_follow_the_list_scope_and_exports_the_export_scope(app: Application) {
    seed(&app, 120).await;
    let cheap = token(&app, "user:cheap", ActorKind::Human, &["cheap"]).await;
    let views = get(&app, &cheap, "/resources/items/views").await.json();
    assert_eq!(views["data"], json!([{ "name": "low", "count": 49, "exact": true }]));
    let export = get(&app, &cheap, "/resources/items/export?format=jsonl&view=low").await;
    export.assert_ok();
    assert_eq!(
        export.text().lines().count(),
        9,
        "Export scope (stock < 10) and the view"
    );
}

// --- Opus-2: the count and the list never disagree ----------------------------------------------

#[laravel::test(app = app)]
async fn a_store_total_is_the_count_too(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let page = get(&app, &admin, "/resources/uncounted").await.json();
    assert_eq!(
        (page["total"].clone(), page["total_exact"].clone()),
        (json!(5), json!(false)),
        "{page}"
    );
    let count = get(&app, &admin, "/resources/uncounted/count").await.json();
    assert_eq!(count, json!({ "total": 5, "exact": false }));
}

// --- The fallback reuses the store total instead of counting again ----------------------------

#[laravel::test(app = app)]
async fn count_is_asked_once(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let before = TALLIED.counts.load(Ordering::SeqCst);
    let count = get(&app, &admin, "/resources/tallied/count").await.json();
    assert_eq!(count, json!({ "total": 5, "exact": false }));
    assert_eq!(
        TALLIED.counts.load(Ordering::SeqCst) - before,
        1,
        "one predicate count per /count"
    );
}

// --- Search runs, and matches nothing when no field takes the term ------------------------------

#[laravel::test(app = app)]
async fn an_integer_only_search_matches_nothing_for_text(app: Application) {
    seed(&app, 0).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let none = get(&app, &admin, "/resources/counters?q=abc").await.json();
    assert_eq!(none["data"], json!([]), "{none}");
    let found = get(&app, &admin, "/resources/counters?q=404").await.json();
    assert_eq!(found["data"].as_array().map(Vec::len), Some(1), "{found}");
}

// --- Relation options need access to the source resource ----------------------------------------

#[laravel::test(app = app)]
async fn options_tools_need_the_source_resource(app: Application) {
    let bot = token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let tools = common::mcp_tools(&app, &bot).await;
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(names.contains(&"firms_list"), "{names:?}");
    assert!(!names.contains(&"items_options"), "{names:?}");
}

// --- A record's fields are checked after the get is authorized ----------------------------------

#[laravel::test(app = app)]
async fn sparse_gets_authorize_before_checking_fields(app: Application) {
    seed(&app, 1).await;
    let lister = token(&app, "user:lister", ActorKind::Human, &["lister"]).await;
    for query in ["fields=", "fields=owner_email", "fields=name"] {
        let response = get(&app, &lister, &format!("/resources/items/records/1?{query}")).await;
        response.assert_forbidden();
        assert_eq!(
            response.json()["error"]["message"],
            "This action is unauthorized.",
            "{query}"
        );
    }
}

// --- `enforce::get` fills computed values --------------------------------------------------------

#[laravel::test(app = app)]
async fn kernel_gets_fill_computed_values(app: Application) {
    seed(&app, 1).await;
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let row = app
        .scope(async || {
            let ctx = runtime.context(actor(ActorKind::Human, &["admin"]), Surface::Api, "t");
            enforce::get(&runtime, &ctx, "items", "1").await
        })
        .await
        .expect("row");
    assert_eq!(row["sku_lower"], "sku-1", "{row}");
}

// --- Inspect filters list columns and marks opaque filters --------------------------------------

#[laravel::test(app = app)]
async fn inspect_reads_like_the_manifest(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = backroom::inspect::inspect(
        &runtime,
        "items",
        backroom::inspect::parse_actor("human:pricing").expect("actor"),
    )
    .await
    .expect("report");
    assert_eq!(report["lists"]["list_columns"], json!(["name", "stock"]));
    let admin = backroom::inspect::inspect(
        &runtime,
        "items",
        backroom::inspect::parse_actor("human:admin").expect("actor"),
    )
    .await
    .expect("report");
    let text = backroom::inspect::render(&admin);
    assert!(text.contains("opaque (reads owner_email, specs)"), "{text}");
    // Sort dependencies show only for a sort the actor may use (`can_sort`).
    let sort_by = |report: &Value| {
        report["lists"]["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["name"] == "name")
            .expect("name")
            .get("sort_by")
            .cloned()
    };
    let shades = |actor: &str| {
        let runtime = runtime.clone();
        let actor = backroom::inspect::parse_actor(actor).expect("actor");
        async move {
            backroom::inspect::inspect(&runtime, "shades", actor)
                .await
                .expect("report")
        }
    };
    assert_eq!(
        sort_by(&shades("human:admin").await),
        Some(json!(["name", "owner_email"]))
    );
    assert_eq!(
        sort_by(&shades("human:pricing").await),
        None,
        "pricing can't read owner_email"
    );
}

// --- MCP offers no sort on a store that can't sort ------------------------------------------------

#[laravel::test(app = app)]
async fn mcp_sort_needs_a_sortable_store(app: Application) {
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let list = tools
        .iter()
        .find(|tool| tool["name"] == "uncounted_list")
        .expect("uncounted_list");
    assert!(list["inputSchema"]["properties"].get("sort").is_none(), "{list}");
}

// --- Opus-6: one resource's failing count doesn't fail the others --------------------------------

#[laravel::test(app = app)]
async fn a_failing_count_drops_only_its_own_badge_and_view(app: Application) {
    seed(&app, 1).await;
    let admin = token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let badges = get(&app, &admin, "/badges").await;
    badges.assert_ok();
    assert!(badges.json()["data"].get("phantoms").is_none());
    let views = get(&app, &admin, "/resources/phantoms/views").await;
    views.assert_ok();
    assert_eq!(
        views.json()["data"],
        json!([{ "name": "any", "count": null, "exact": false }])
    );
}
