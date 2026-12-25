//! Column comparisons against what a store can run: a row tone is evaluated in memory, so a store
//! that can't compare two columns still tones its rows, while a filter or scope comparing two
//! columns on that store is refused before any query; a scope comparing two text columns, which
//! each database orders differently, is refused at the one place clauses compile.

use crate::common;
use crate::m42_fixtures::{self as fx, API};

use backroom::RowToneRule;
use backroom::prelude::*;
use backroom::security::enforce;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A store that filters but can't compare one column with another.
struct PlainStore;

fn plain_rows() -> Vec<Value> {
    vec![
        json!({ "id": 1, "a": 1, "b": 2 }),
        json!({ "id": 2, "a": 3, "b": 2 }),
        json!({ "id": 3, "a": null, "b": 1 }),
    ]
}

impl ResourceStore for PlainStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .paginate(true)
            .count(true)
            .filterable(true)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(plain_rows(), q.page, q.per_page, Some(3))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }

    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, Result<u64, BackroomError>> {
        Box::pin(async { Ok(3) })
    }
}

fn a_under_b() -> FilterExpr {
    FilterExpr::Columns {
        left: "a".into(),
        op: ColumnOp::Lt,
        right: "b".into(),
    }
}

struct PlainResource;

impl Resource for PlainResource {
    type Store = PlainStore;

    fn slug(&self) -> &'static str {
        "m42_plain"
    }
    fn label(&self) -> &'static str {
        "Plain"
    }
    fn plural_label(&self) -> &'static str {
        "Plains"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("a", FieldType::Integer).filterable(),
            FieldDef::new("b", FieldType::Integer).filterable(),
        ]
    }
    fn row_tones(&self) -> Vec<RowToneRule> {
        vec![RowToneRule::new(a_under_b(), Tone::Warning, "A under B")]
    }
    fn store(&self) -> &Self::Store {
        &PlainStore
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let scoped = ctx.actor.roles.iter().any(|role| role == "scoped");
        Box::pin(async move {
            Ok(if scoped {
                Access::Scope(a_under_b())
            } else {
                Access::Allow
            })
        })
    }
}

fn app() -> Application {
    common::configure_with(fx::panel().resource(PlainResource)).create()
}

#[laravel::test(app = app)]
async fn a_store_that_cant_compare_columns_still_tones_its_rows(app: Application) {
    let admin = fx::admin(&app).await;
    let body = fx::get(&app, &admin, "/resources/m42_plain").await;
    assert_eq!(
        body["tones"],
        json!({ "1": { "tone": "warning", "label": "A under B" } }),
        "{body}"
    );
}

#[laravel::test(app = app)]
async fn a_column_comparison_that_store_cant_run_is_refused(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let res = runtime.resource("m42_plain").expect("registered");
    let mut query = ListQuery::default();
    query.filter = Some(a_under_b());
    let refused = enforce::check_store(res.as_ref(), &query).expect_err("refused");
    assert!(matches!(refused, BackroomError::Forbidden(_)), "{refused:?}");
    // The same comparison as a row scope is refused rather than dropped.
    let scoped = fx::scoped(&app).await;
    let response = app.get(format!("{API}/resources/m42_plain")).token(&scoped).await;
    assert_eq!(response.status(), 403, "{}", response.text());
}

#[laravel::test(app = fx::app)]
async fn a_scope_ordering_two_text_columns_is_refused_when_it_compiles(app: Application) {
    let scoped = fx::scoped(&app).await;
    let response = app.get(format!("{API}/resources/goods")).token(&scoped).await;
    assert_eq!(response.status(), 403, "{}", response.text());
    // The admin, unscoped, lists them.
    let admin = fx::admin(&app).await;
    fx::get(&app, &admin, "/resources/goods").await;
}

// --- A relative day the kernel failed to resolve never reaches a store -------------------------

static PROBE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn probed() {
    PROBE_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// A store that records every read it is asked for.
struct ProbeStore;

impl ResourceStore for ProbeStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .paginate(true)
            .count(true)
            .filterable(true)
            .aggregate(true)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        probed();
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }

    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, Result<u64, BackroomError>> {
        probed();
        Box::pin(async { Ok(0) })
    }

    fn buckets<'a>(
        &'a self,
        _: &'a AdminContext,
        _: AggregateOp,
        _: Option<String>,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Vec<backroom::resource::Bucket>, BackroomError>> {
        probed();
        Box::pin(async { Ok(Vec::new()) })
    }
}

struct ProbeResource;

impl Resource for ProbeResource {
    type Store = ProbeStore;

    fn slug(&self) -> &'static str {
        "m42_probe"
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("placed_on", FieldType::Date).filterable(),
        ]
    }
    fn metrics(&self) -> Vec<backroom::metric::MetricDef> {
        use crate::m42_fixtures::Purchase;
        vec![
            Metric::<Purchase>::count("Late")
                .filter(Clause::lt_today(Purchase::placed_on))
                .into_def(),
            Metric::<Purchase>::trend("Placed", Purchase::placed_on)
                .filter(Clause::lt_today(Purchase::placed_on))
                .into_def(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &ProbeStore
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// On UTC, so a trend reads the store's own day buckets.
fn probe_app() -> Application {
    common::configure_with(common::panel().resource(ProbeResource)).create()
}

#[laravel::test(app = probe_app)]
async fn an_unresolved_relative_day_is_refused_before_any_store_read(app: Application) {
    let admin = common::token(&app, "user:m42-admin", ActorKind::Human, &["admin"]).await;
    // Resolved, both metrics read the store.
    let body = fx::get(&app, &admin, "/metrics/m42_probe").await;
    let resolved = PROBE_CALLS.load(std::sync::atomic::Ordering::SeqCst);
    assert!(resolved >= 2, "{resolved} reads: {body}");
    // Left unresolved, each is refused as the kernel's bug, and the store is never asked.
    let body = backroom::testing::leave_relative_days_unresolved(fx::get(&app, &admin, "/metrics/m42_probe")).await;
    assert_eq!(
        PROBE_CALLS.load(std::sync::atomic::Ordering::SeqCst),
        resolved,
        "{body}"
    );
    let items = body["data"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{body}");
    for item in items {
        assert!(item["error"].is_object(), "{item}");
    }
}

// --- A hand-written store that names a model is a widget source too ----------------------------

/// A model no resource of the panel owns but [`RowsProbe`]'s store names.
#[laravel::model::model(table = "m42_rows_probe")]
pub struct ProbeRow {
    pub id: i64,
    pub placed_on: Option<laravel::time::civil::Date>,
}

static ROWS_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A store that sorts, names [`ProbeRow`] as its model and records each list read.
struct RowsProbeStore;

impl ResourceStore for RowsProbeStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
            .read_only(true)
            .paginate(true)
            .count(true)
            .filterable(true)
            .sortable(true)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn model_type(&self) -> Option<std::any::TypeId> {
        Some(std::any::TypeId::of::<ProbeRow>())
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        ROWS_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }

    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, Result<u64, BackroomError>> {
        Box::pin(async { Ok(0) })
    }
}

struct RowsProbe;

impl Resource for RowsProbe {
    type Store = RowsProbeStore;

    fn slug(&self) -> &'static str {
        "m42_rows_probe"
    }
    fn label(&self) -> &'static str {
        "Rows probe"
    }
    fn plural_label(&self) -> &'static str {
        "Rows probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("placed_on", FieldType::Date).filterable().sortable(),
        ]
    }
    fn store(&self) -> &Self::Store {
        &RowsProbeStore
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

#[backroom::widget(roles("admin"), reads(ProbeRow::placed_on))]
async fn probe_rows(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let rows = q
        .data::<ProbeRow>(ctx)
        .rows(
            &["placed_on"],
            Some(Clause::lt_today(ProbeRow::placed_on)),
            backroom::Sort::asc("placed_on"),
            5,
        )
        .await?;
    Ok(ValueCard::count(rows.len() as u64))
}

fn rows_probe_app() -> Application {
    common::configure_with(
        common::panel()
            .resource(RowsProbe)
            .dashboard(|d| d.widget(probe_rows).rest()),
    )
    .create()
}

#[laravel::test(app = rows_probe_app)]
async fn a_widget_over_a_hand_written_store_never_reads_rows_on_an_unresolved_day(app: Application) {
    let admin = common::token(&app, "user:m42-admin", ActorKind::Human, &["admin"]).await;
    // Resolved, the widget reads the store's rows.
    let body = fx::get(&app, &admin, "/widgets/probe-rows").await;
    let resolved = ROWS_CALLS.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(resolved, 1, "{body}");
    // Left unresolved, the read is refused as the kernel's bug, and the store is never asked.
    let response = backroom::testing::leave_relative_days_unresolved(
        app.get(format!("{API}/widgets/probe-rows")).token(&admin).into_future(),
    )
    .await;
    assert_eq!(response.status(), 500, "{}", response.text());
    assert_eq!(ROWS_CALLS.load(std::sync::atomic::Ordering::SeqCst), resolved);
}
