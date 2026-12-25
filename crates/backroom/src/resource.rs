//! The public `Resource` / `ResourceStore` traits and their type-erased runtime form.

use std::sync::Arc;

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::action::ErasedAction;
use crate::context::{AdminContext, BackroomError};
use crate::schema::{FieldDef, FieldType};
use crate::security::{Access, FilterExpr, Op};

/// A JSON object row.
pub type Row = Map<String, Value>;

/// An admin resource: fields, a store, a policy, and resource-scoped actions.
#[diagnostic::on_unimplemented(
    message = "`{Self}` isn't a hand-written resource",
    label = "`.resource(..)` takes a value implementing `Resource`",
    note = "a model with `#[derive(Admin)]` and a `#[backroom::resource] impl ModelResource` needs no `.resource(..)`: `.discover(module_path!())` on the panel finds it",
    note = "`.resource(..)` is for a type that implements `Resource` with a `ModelStore` or its own `ResourceStore`"
)]
pub trait Resource: Send + Sync + 'static {
    /// The backing store.
    type Store: ResourceStore;

    /// URL / tool slug, such as `articles`.
    fn slug(&self) -> &'static str;
    /// Singular label.
    fn label(&self) -> &'static str;
    /// Plural label.
    fn plural_label(&self) -> &'static str;
    /// The key field. Defaults to `id`.
    fn id_field(&self) -> &'static str {
        "id"
    }
    /// The SPA's navigation icon: `activity`, `bell`, `boxes`, `credit-card`, `database`,
    /// `file-text`, `folder`, `globe`, `image`, `mail`, `message-square`, `package`, `settings`,
    /// `shield`, `shopping-cart`, `tag`, `user`, or `users`. Others fall back to `database`.
    fn icon(&self) -> Option<&'static str> {
        None
    }
    /// The field the SPA uses as a record's title, such as `title` or `name`.
    fn title_field(&self) -> Option<&'static str> {
        None
    }
    /// The sort a list uses when the request names none (applied only when the actor may sort by
    /// that field).
    fn default_sort(&self) -> Option<Sort> {
        None
    }
    /// The default sort and its tie-breakers, in order: the first is
    /// [`default_sort`](Self::default_sort), and each later one orders the rows the ones before
    /// it leave tied (the key comes last either way). Defaults to the default sort alone.
    ///
    /// Only a list that uses the default sort gets the tie-breakers, in
    /// [`ListQuery::then_sort`]; a store that ignores that field orders by the first alone.
    fn default_sorts(&self) -> Vec<Sort> {
        self.default_sort().into_iter().collect()
    }
    /// The per-page choices; the first is the default. Each is 1–100.
    fn per_page_options(&self) -> &'static [u64] {
        &[25, 50, 100]
    }
    /// The navigation group, such as `Content` (none: "Resources").
    fn group(&self) -> Option<&'static str> {
        None
    }
    /// The resource's place inside its navigation group: items sort by ascending weight, and
    /// equal weights keep their usual order (resources by slug, then nav links, then pages).
    fn nav_order(&self) -> i32 {
        0
    }
    /// Whether the sidebar lists the resource (⌘K always does).
    fn display_in_navigation(&self) -> bool {
        true
    }
    /// The field shown under a record's title in global search.
    fn subtitle_field(&self) -> Option<&'static str> {
        None
    }
    /// Whether global search covers the resource.
    fn globally_searchable(&self) -> bool {
        true
    }
    /// Whether the create and edit forms offer "Preview changes", which runs the save's dry run
    /// (and so `before_save`) on each click. Hiding it doesn't refuse the dry-run routes.
    fn preview_changes(&self) -> bool {
        true
    }
    /// The has-many lists on a record's page: other resources' records whose relation field
    /// points at the record.
    fn related(&self) -> Vec<RelatedList> {
        Vec::new()
    }
    /// The metrics shown above the list (and, when asked, on the dashboard).
    fn metrics(&self) -> Vec<crate::metric::MetricDef> {
        Vec::new()
    }
    /// Explore's policy for this resource (default: on for database stores, for people, over
    /// every eligible field). Return [`AggregatesDef::off`](crate::explore::AggregatesDef::off)
    /// to turn it off, or [`AggregatesDef::new`](crate::explore::AggregatesDef::new) to declare
    /// it, which a store that isn't a database needs.
    fn aggregates(&self) -> crate::explore::AggregatesDef {
        crate::explore::AggregatesDef::default()
    }
    /// The import declaration (`None`: no imports). A resource that returns one also appends
    /// [`crate::import::actions`] of it to [`Resource::actions`]; boot reports one that doesn't.
    fn import_config(&self) -> Option<crate::import::ImportConfig> {
        None
    }
    /// How lists report totals (default: exact up to 100,000).
    fn totals(&self) -> Totals {
        Totals::default()
    }
    /// The list's columns, in order, when the resource names them exactly.
    fn list_columns(&self) -> Option<Vec<String>> {
        None
    }
    /// Up to three places each list row shows as a button beside its `⋯` menu, in order: each a
    /// row action's name, a record link's name, `@edit` or `@view`, or alternatives of which a row
    /// shows the first that applies (see `Options::row_buttons`).
    fn row_buttons(&self) -> Vec<crate::row_buttons::RowSlot> {
        Vec::new()
    }
    /// How the row buttons look (see `Options::row_buttons`).
    fn row_button_look(&self) -> crate::row_buttons::RowButtonLook {
        crate::row_buttons::RowButtonLook::Text
    }
    /// The list's reorder declaration (`Options::reorderable` on a model resource); a hand-written
    /// resource has none.
    fn reorder(&self) -> Option<crate::reorder::Reorder> {
        None
    }
    /// The list's row tones, tried in order (see `Options::row_tone`).
    fn row_tones(&self) -> Vec<crate::list_shape::RowToneRule> {
        Vec::new()
    }
    /// The columns the list may be grouped by (see `Options::group_by`).
    fn group_by(&self) -> Vec<String> {
        Vec::new()
    }
    /// The grouping the panel opens the list with, as a request spells it (`status`,
    /// `placed_on:month`; see `Options::default_group_by`).
    fn default_group_by(&self) -> Option<String> {
        None
    }
    /// Default columns for exports that omit `?fields=` (`None` = all readable non-tab fields).
    ///
    /// A default, not an access rule: a caller may still name any column it reads with
    /// `?fields=`, and the default is cut down to the caller's readable fields.
    fn export_columns(&self) -> Option<Vec<String>> {
        None
    }
    /// The row limit of a non-human caller's export (`None`: agents and services stream like
    /// people).
    fn agent_export_limit(&self) -> Option<u64> {
        Some(DEFAULT_AGENT_EXPORT_LIMIT)
    }
    /// The list's quick filters, in order: up to three filterable fields (a hand-written resource
    /// has no named filters). `None` lets boot infer them; `Some(vec![])` shows none.
    fn quick_filters(&self) -> Option<Vec<String>> {
        None
    }
    /// The resource's fields.
    fn fields(&self) -> Vec<FieldDef>;
    /// The backing store.
    fn store(&self) -> &Self::Store;
    /// How this resource relates to the panel's tenancy (required under tenancy).
    fn tenancy(&self) -> crate::tenancy::ResourceTenancy {
        crate::tenancy::ResourceTenancy::Unset
    }

    /// Fail-closed default: callers must explicitly return `Allow` or `Scope(FilterExpr)`.
    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let _ = (ctx, op);
        Box::pin(async { Ok(Access::Deny) })
    }
    /// Targeted actions, which live exclusively on their owning resource (build them with
    /// [`action::erase`](crate::action::erase)).
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        Vec::new()
    }
    /// Checks a create or update inside its transaction, after the kernel's own checks; an error
    /// rolls the write back (field messages go through the kernel's error projection).
    fn validate<'a>(&'a self, ctx: &'a AdminContext, write: &'a WriteRows<'a>) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, write);
        Box::pin(async { Ok(()) })
    }
    /// Completes a create or update before the kernel checks and stores it: set derived columns
    /// with [`SaveRows::set`](crate::SaveRows::set). It runs where a model resource's
    /// `ModelResource::before_save` runs (dry runs included, rolled back) and under the same rules;
    /// return `true` from [`has_before_save`](Self::has_before_save) for it to run.
    ///
    /// On a store that isn't atomic, a create runs it outside any transaction, before the one that
    /// stores the record: what it writes elsewhere stays even when the create then fails. Dry runs
    /// and updates run it inside their transaction.
    fn before_save<'a>(
        &'a self,
        ctx: &'a AdminContext,
        save: &'a mut crate::model_resource::SaveRows,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, save);
        Box::pin(async { Ok(()) })
    }
    /// Whether [`before_save`](Self::before_save) does anything (`false` skips it, and the copy
    /// of the rows it would take).
    fn has_before_save(&self) -> bool {
        false
    }
    /// Runs after a create, update, or delete, inside its transaction (for stores with a database
    /// connection): an error rolls the write and its audit row back. A store without a connection
    /// has no transaction, so the write stays and the error is still returned.
    fn after_write<'a>(&'a self, ctx: &'a AdminContext, event: WriteEvent<'a>) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, event);
        Box::pin(async { Ok(()) })
    }
    // --- The locked write pipeline
    /// The store as an [`AtomicStore`], when it is one: a borrow of the same object as
    /// [`store`](Self::store) (`Some(self.store())` for a store that implements the trait). Creates
    /// and updates then run the kernel's locked write pipeline; `None` (the default) keeps the
    /// unlocked one.
    fn atomic_store(&self) -> Option<&dyn AtomicStore> {
        None
    }
    /// The form's tabs and panels (empty by default). Fields name theirs in `FieldDef::tab`,
    /// `FieldDef::panel` and `FieldDef::span`.
    fn layout(&self) -> crate::fields::layout::FormLayout {
        crate::fields::layout::FormLayout::default()
    }

    /// Boot-time checks of your own, reported with backroom's: push each problem, and boot lists
    /// it under this resource (``backroom panel `main`: resource `orders`: …``). Runs once per boot,
    /// after backroom's own checks of the resource's fields. Read only the configuration here,
    /// never the database. The default finds nothing.
    fn check(&self, problems: &mut crate::boot::Problems) {
        let _ = problems;
    }
}

use crate::context::BackroomResult;
use crate::model_resource::{Hooks, ValueFns, WriteEvent, WriteRows};

/// No server-value functions.
static NO_VALUE_FNS: std::sync::LazyLock<ValueFns> = std::sync::LazyLock::new(ValueFns::new);

/// Where a resource's rows live.
///
/// Stores return *unprojected* rows (every declared field). The security kernel strips the
/// fields the actor may not read.
///
/// `scope` is the policy's clause for the actor, and `ListQuery::filter` is one too: a store
/// returns only the rows it allows. `FilterExpr`, `FilterValue`, `GroupKey` and `Op` are
/// `#[non_exhaustive]`, so a store that translates them has a `_` arm, and that arm must refuse
/// with `BackroomError::Unsupported`: a later release may add a predicate, and a `_` arm that
/// drops it or allows lets rows through the scope.
pub trait ResourceStore: Send + Sync + 'static {
    /// What the store can do.
    fn capabilities(&self) -> StoreCapabilities;

    /// A page of rows matching `q` and `scope`.
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>>;

    /// One row by key, within `scope`.
    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>>;

    /// Like [`get`](Self::get), but locks the row until the surrounding transaction ends where the
    /// database supports row locks. Approval execution re-verifies targets with it.
    fn get_for_update<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        self.get(ctx, id, scope)
    }

    /// The rows with keys `ids` inside `scope`, in `ids` order (`None` where a key is missing,
    /// out of scope, or not a key), locked like [`get_for_update`](Self::get_for_update) when
    /// `lock` is set. The default calls [`get`](Self::get) / `get_for_update` per key, so its
    /// results and errors are exactly the per-key path's; `ModelStore` reads 500 keys per
    /// statement.
    fn get_many<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: &'a [String],
        scope: Option<FilterExpr>,
        lock: bool,
    ) -> BoxFuture<'a, Result<Vec<Option<Value>>, BackroomError>> {
        Box::pin(async move {
            let mut rows = Vec::with_capacity(ids.len());
            for id in ids {
                rows.push(if lock {
                    self.get_for_update(ctx, id.clone(), scope.clone()).await?
                } else {
                    self.get(ctx, id.clone(), scope.clone()).await?
                });
            }
            Ok(rows)
        })
    }

    /// The keys of at most `limit` rows matching `q`'s filter and search inside `scope`, ordered
    /// by key: the bounded key selection "all matching" actions run on. Advertised by
    /// [`StoreCapabilities::list_keys`]; the default is `Unsupported`.
    fn list_keys<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<String>, BackroomError>> {
        let _ = (ctx, q, scope, limit);
        Box::pin(async { Err(BackroomError::Unsupported("list_keys")) })
    }

    /// Counts rows matching `filter` (already combined with the scope by the kernel).
    fn count<'a>(&'a self, _: &'a AdminContext, _: Option<FilterExpr>) -> BoxFuture<'a, Result<u64, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("count")) })
    }

    /// `op` (`sum`, `avg`, `min`, or `max`) over `column` for the rows `filter` matches (already
    /// combined with the scope by the kernel); `None` when no row matches.
    fn aggregate<'a>(
        &'a self,
        _: &'a AdminContext,
        _: AggregateOp,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("aggregate")) })
    }

    /// [`aggregate`](Self::aggregate) and the number of rows `filter` matches, read together (one
    /// query), so a `sum` can tell no rows (`0`) from rows without a value in `column` (no
    /// value). The default calls `aggregate` and doesn't know the count (`None`); a `sum` it
    /// returns no value for is then `0`.
    fn aggregate_with_rows<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<AggregateRows, BackroomError>> {
        Box::pin(async move { Ok((self.aggregate(ctx, op, column, filter).await?, None)) })
    }

    /// Per UTC day of `date_column`: the row count (`Count`), or the sum and non-null count of
    /// `column` (`Sum`, `Avg`), for the rows `filter` matches. Days without rows are left out.
    fn buckets<'a>(
        &'a self,
        _: &'a AdminContext,
        _: AggregateOp,
        _: Option<String>,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Vec<Bucket>, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("buckets")) })
    }

    /// `spec`'s buckets in one query per window, exact across the clock's offset changes;
    /// buckets without rows are left out.
    fn buckets_at<'a>(
        &'a self,
        _: &'a AdminContext,
        _: BucketSpec,
    ) -> BoxFuture<'a, Result<Vec<KeyedBucket>, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("buckets_at")) })
    }

    /// Every group of `spec.by` with its aggregate, in one query.
    fn grouped_aggregate<'a>(
        &'a self,
        _: &'a AdminContext,
        _: GroupSpec,
    ) -> BoxFuture<'a, Result<Vec<Group>, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("grouped_aggregate")) })
    }

    /// Creates a row; the post-write row must satisfy `scope` or the write rolls back with `403`.
    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("create")) })
    }

    /// Updates a row inside `scope`; the post-write row must still satisfy `scope`.
    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("update")) })
    }

    /// Deletes a row inside `scope` (out of scope: `404`).
    fn delete<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("delete")) })
    }

    /// The soft-delete column, when deleting moves records to trash. Its value is always in the
    /// rows the store returns (the trash marker), declared field or not.
    fn soft_delete_column(&self) -> Option<&str> {
        None
    }

    /// Moves the live row with key `id` inside `scope` to trash (sets the soft-delete column to
    /// now) and returns the persisted row, verified against the locked key.
    fn trash<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("trash")) })
    }

    /// Restores the trashed row with key `id` inside `scope` and returns the persisted row,
    /// verified against the locked key.
    fn restore<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("restore")) })
    }

    /// Deletes the trashed row with key `id` inside `scope` for good (the model's `deleting` hook
    /// runs), verifying that it's gone.
    fn purge<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async { Err(BackroomError::Unsupported("force_delete")) })
    }

    /// Non-DB stores that can't evaluate a `FilterExpr` return `false`, and the kernel then
    /// fails closed with `Deny` whenever a policy returns `Access::Scope`.
    fn supports_filter_expr(&self) -> bool {
        false
    }

    /// Whether the store compiles [`FilterExpr::Columns`] (one column against another of the same
    /// row). Boot refuses a declared clause holding one on a store that can't, and a list request
    /// reaching one gets `403`.
    fn supports_column_compare(&self) -> bool {
        false
    }

    /// Whether the store orders a list by [`ListQuery::group`] first and answers
    /// [`summarize_matching`](Self::summarize_matching). Boot refuses `group_by` and column
    /// summaries on a store that can't.
    fn supports_grouping(&self) -> bool {
        false
    }

    /// Whether `expr` compiles for this store, each operand bound to its column's type
    /// (no SQL runs). Relation predicates stand for any condition. Only database stores can tell.
    #[doc(hidden)]
    fn check_clause(&self, _: &FilterExpr) -> Result<(), BackroomError> {
        Err(BackroomError::Unsupported("checking a clause"))
    }

    /// `Some(connection)` for database stores (`Some(None)` is the default connection), so the
    /// kernel can wrap writes and their audit rows in one transaction.
    fn db_connection(&self) -> Option<Option<&'static str>> {
        None
    }

    /// The physical table this store reads (`connection:table`), so boot can refuse two
    /// resources over one table with different tenancy. `None` when the store doesn't say.
    ///
    /// It also names the store's source in the contract that deferred work (a pending approval, a
    /// queued run) freezes: work requested before the resource was pointed at another table ends
    /// `stale` instead of running against other rows. A store that returns `None` is identified
    /// by its key field alone, so repointing its slug at another store goes unnoticed.
    fn table_identity(&self) -> Option<String> {
        None
    }

    /// Whether `id` is one of this store's keys in its canonical text,
    /// decoded as the store decodes route ids; `None` when the store doesn't say (boot then falls
    /// back to the key field's type).
    fn decodes_key(&self, _id: &str) -> Option<bool> {
        None
    }

    /// The model behind the store, if any: discovered resources link belongs-to fields to it.
    fn model_type(&self) -> Option<std::any::TypeId> {
        None
    }

    /// The facts of the model behind the store, if any: a belongs-to field's title sort reads its
    /// target through them.
    #[doc(hidden)]
    fn model_ref(&self) -> Option<crate::relations::ModelRef> {
        None
    }

    /// Checked at boot: every declared field must exist in the store.
    fn validate_fields(&self, fields: &[FieldDef]) -> Result<(), String> {
        let _ = fields;
        Ok(())
    }

    /// Boot's check of the store with the resource's `fields`: push every problem, and boot lists
    /// it under the resource. The default reports [`validate_fields`](Self::validate_fields)'s
    /// error; override this one to report several. Read only the configuration here, never the
    /// database.
    fn check(&self, fields: &[FieldDef], problems: &mut crate::boot::Problems) {
        if let Err(error) = self.validate_fields(fields) {
            problems.push(crate::boot::codes::STORE, error);
        }
    }

    /// Called once at boot with each relation field's target key kind (`Integer`, `Uuid` or
    /// `String`), so a store binds relation values by it. The default ignores them.
    #[doc(hidden)]
    fn link_key_kinds(&self, kinds: std::collections::BTreeMap<String, FieldType>) {
        let _ = kinds;
    }

    /// A total for the rows a validated predicate matches.
    ///
    /// The default can't bound the work: without a search and with `capabilities().count`, it runs
    /// [`count`](Self::count) and only caps the *reported* number (`AtLeast(cap)` past the cap);
    /// otherwise it is [`Total::Unavailable`].
    fn count_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: CountQuery,
    ) -> BoxFuture<'a, Result<Total, BackroomError>> {
        Box::pin(async move {
            if q.search.is_some() || !self.capabilities().count {
                return Ok(Total::Unavailable);
            }
            let n = self.count(ctx, q.filter).await?;
            Ok(Total::capped(n, q.cap))
        })
    }

    /// Whether the store honours [`ListQuery::peek`] (one extra row, so `has_more` is exact).
    fn supports_peek(&self) -> bool {
        false
    }

    /// Whether the store honours [`ListQuery::after`] (keyset reads, for streamed exports and list
    /// cursors).
    fn supports_keyset(&self) -> bool {
        false
    }

    /// Whether [`ListQuery::after`] may carry `Some(Value::Null)` for a sort column's SQL `NULL`,
    /// placed where the store's `ORDER BY` puts nulls. A store that answers `false` is never handed
    /// one: a list page whose last row has a `NULL` sort value then has no cursor.
    fn supports_null_keyset(&self) -> bool {
        false
    }

    /// Whether the store's order puts `field`'s `NULL`s first in that direction, or `None` when it
    /// can't tell. Binds a list cursor to the placement in effect, so a cursor minted under one
    /// placement isn't read under another.
    #[doc(hidden)]
    fn null_placement(&self, field: &FieldDef, descending: bool) -> Option<bool> {
        let _ = (field, descending);
        None
    }

    /// Whether a row's key and sort value as [`list`](Self::list) returns them, read back as
    /// [`ListQuery::after`], compare exactly the way the store's own order compares the row: no
    /// rounding, no other spelling of the same value, no collation that tells apart what the order
    /// doesn't. Only then does a list from the store get cursors and an export from it read
    /// keyset chunks; otherwise (the default, `false`) lists go on by page number and exports by
    /// offset chunks.
    fn keyset_by_listed_values(&self) -> bool {
        false
    }

    /// The form a store's keyset bounds are in when its pages carry them ([`ListPage::bounds`]):
    /// the values as the database stored and compared them, in the representation of the
    /// database named here, with the settings that decide how it compares one (the precision it
    /// binds times with). `None`, the default: the store gives no bounds of its own. A list
    /// cursor is bound to it, so a cursor never reaches a store that compares in another form or
    /// under other settings.
    #[doc(hidden)]
    fn bound_form(&self) -> Option<String> {
        None
    }

    /// Whether the store can apply opaque conditions ([`FilterExpr::Sql`]).
    fn supports_sql_conditions(&self) -> bool {
        false
    }

    /// Fills the computed fields `names` into `rows` (store rows, in place). The default fills
    /// nothing.
    fn fill_computed<'a>(
        &'a self,
        ctx: &'a AdminContext,
        rows: &'a mut [Value],
        names: &'a [String],
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        let _ = (ctx, rows, names);
        Box::pin(async { Ok(()) })
    }

    /// The checked-target predicate for `ids` under `scope` (the scope, the base clause, and the
    /// trash slot; the loaders add their own keys), as a condition the typed action loaders
    /// (`Targets::models`, `One::model`) can apply. `None` (the default) makes them refuse: they
    /// are only for derived models.
    fn checked_targets<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: &'a [String],
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<CheckedTargets>, BackroomError>> {
        let _ = (ctx, ids, scope);
        Box::pin(async { Ok(None) })
    }

    /// The row predicate of `q` (its filter and search, no keys, sort or page) as a condition
    /// on the store's own table, which narrows [`CheckedTargets`] to an "all matching" run's
    /// frozen query. `None` (the default): stores without typed targets.
    ///
    /// `terms` are the query's relation terms as its validation built them (relation
    /// predicates in the filter, derived search alternatives, a membership condition); empty
    /// terms give the own-column predicate.
    #[doc(hidden)]
    fn query_predicate(
        &self,
        ctx: &AdminContext,
        q: &ListQuery,
        terms: &RelationTerms,
    ) -> Result<Option<laravel::db::Condition>, BackroomError> {
        let _ = (ctx, q, terms);
        Ok(None)
    }

    /// One side of a relation plan: this store's target set for a relation
    /// subquery, with every column qualified by `request`'s alias. `None` (the default) means the
    /// store can't be a relation target; relation plans then refuse it.
    #[doc(hidden)]
    fn relation_side(
        &self,
        ctx: &AdminContext,
        request: &RelationSideRequest<'_>,
    ) -> Result<Option<RelationSide>, BackroomError> {
        let _ = (ctx, request);
        Ok(None)
    }

    /// [`list`](Self::list) with relation terms: a derived sort and derived search
    /// alternatives, under the same authorized source `scope`. `None` (the default) means the store
    /// can't apply relation terms; the kernel then refuses the request with `403`.
    #[doc(hidden)]
    fn list_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a ListQuery,
        scope: Option<FilterExpr>,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<ListPage<Value>>, BackroomError>> {
        let _ = (ctx, q, scope, terms);
        Box::pin(async { Ok(None) })
    }

    /// [`count_matching`](Self::count_matching) with relation terms. As `CountQuery`'s
    /// contract says, the kernel has already ANDed the authorized source scope into `q.filter`.
    /// `None` (the default): as [`list_related`](Self::list_related).
    #[doc(hidden)]
    fn count_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a CountQuery,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<Total>, BackroomError>> {
        let _ = (ctx, q, terms);
        Box::pin(async { Ok(None) })
    }

    /// [`list_keys`](Self::list_keys) with relation terms: the keys of at most `limit`
    /// rows [`list_related`](Self::list_related) would list under the same `scope`, ordered by key
    /// as `list_keys` orders them (the all-matching selection and membership checks; a derived
    /// sort doesn't change the selection). `None` (the default): as `list_related`.
    #[doc(hidden)]
    fn list_keys_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a ListQuery,
        scope: Option<FilterExpr>,
        limit: u64,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<Vec<String>>, BackroomError>> {
        let _ = (ctx, q, scope, limit, terms);
        Box::pin(async { Ok(None) })
    }

    /// [`aggregate_with_rows`](Self::aggregate_with_rows) over the rows of a resource
    /// list, as the kernel checked it (its scope, filter, view, search, relation terms and any
    /// narrowing, all in `membership`). The default is `Unsupported`.
    fn aggregate_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        membership: &'a ListMembership,
    ) -> BoxFuture<'a, Result<AggregateRows, BackroomError>> {
        let _ = (ctx, op, column, membership);
        Box::pin(async { Err(BackroomError::Unsupported("aggregate_matching")) })
    }

    /// [`buckets`](Self::buckets) over the rows of a resource list (`membership`) that
    /// `filter` also matches. The default is `Unsupported`.
    fn buckets_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: Option<String>,
        date_column: String,
        filter: Option<FilterExpr>,
        membership: &'a ListMembership,
    ) -> BoxFuture<'a, Result<Vec<Bucket>, BackroomError>> {
        let _ = (ctx, op, column, date_column, filter, membership);
        Box::pin(async { Err(BackroomError::Unsupported("buckets_matching")) })
    }

    /// The column summaries of a list, as its footer row (`spec.by: None`) or one row per group,
    /// in one query (two on SQLite with an exact decimal sum or average). Only backroom's own
    /// store can implement it: the membership is opaque outside backroom. A store that answers
    /// it also answers [`supports_grouping`](Self::supports_grouping). The default is
    /// `Unsupported`.
    fn summarize_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        spec: crate::list_shape::SummarySpec,
    ) -> BoxFuture<'a, Result<Vec<crate::list_shape::SummaryRow>, BackroomError>> {
        let _ = (ctx, spec);
        Box::pin(async { Err(BackroomError::Unsupported("summarize_matching")) })
    }
}

/// The rows of a resource list, as the kernel validated its query (the trash-adjusted
/// `Op::List` scope and the filter, view and named filters, the search, and the relation terms).
/// Opaque: only the kernel builds one, from the full list validation, so a widget or metric synced
/// to a list reads exactly the rows the list shows.
#[derive(Clone, Debug, Default)]
pub struct ListMembership {
    /// The scope ANDed with the list's filter (and any narrowing).
    pub(crate) filter: Option<FilterExpr>,
    /// The list's search.
    pub(crate) search: Option<Search>,
    /// The list's relation terms (no derived sort: membership never orders).
    pub(crate) terms: RelationTerms,
}

impl ListMembership {
    /// The same rows, also matching `filter`.
    #[must_use]
    pub(crate) fn narrowed(&self, filter: Option<FilterExpr>) -> Self {
        Self {
            filter: FilterExpr::and_opt(self.filter.clone(), filter),
            ..self.clone()
        }
    }
}

/// The relation terms of a list or count: what a request asks of relation-derived
/// fields, compiled by the kernel from relation plans. Opaque: only the kernel builds one, and
/// only `ModelStore` applies it.
#[derive(Clone, Default)]
pub struct RelationTerms {
    /// A derived sort: the correlated sort expression, and whether it descends.
    pub(crate) sort: Option<(laravel::db::Expr, bool)>,
    /// Derived search alternatives, ORed with the own fields' search predicates.
    pub(crate) search: Vec<laravel::db::Condition>,
    /// Whether a search names derived fields at all (their alternatives may all be empty, when the
    /// term isn't a value of their kinds: they then match nothing).
    pub(crate) searched: bool,
    /// The relation predicates of the query's filter, each with its `EXISTS` condition
    /// correlated with the source table: the store compiles each node to its condition.
    pub(crate) predicates: Vec<(FilterExpr, laravel::db::Condition)>,
    /// The relation route's membership term, `T.key IN (SELECT p.related FROM P p WHERE
    /// p.parent = :parent)`, for the checked parent. Only the kernel builds it; no client sends it.
    pub(crate) membership: Option<laravel::db::Condition>,
}

impl RelationTerms {
    /// Whether the terms ask nothing of the store.
    pub(crate) fn is_empty(&self) -> bool {
        self.sort.is_none() && !self.searched && self.predicates.is_empty() && self.membership.is_none()
    }

    /// Whether the terms change which rows match (a count must apply them).
    pub(crate) fn narrows(&self) -> bool {
        self.searched || !self.predicates.is_empty() || self.membership.is_some()
    }
}

impl std::fmt::Debug for RelationTerms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelationTerms(..)")
    }
}

/// A total for the rows a predicate matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Total {
    /// Exactly this many.
    Exact(u64),
    /// At least this many (the cap).
    AtLeast(u64),
    /// The store can't count this predicate.
    Unavailable,
}

impl Total {
    /// `n` as a total under `cap`: `AtLeast(cap)` past it.
    pub const fn capped(n: u64, cap: Option<u64>) -> Self {
        match cap {
            Some(cap) if n > cap => Self::AtLeast(cap),
            _ => Self::Exact(n),
        }
    }

    /// The number, when there is one.
    pub const fn value(self) -> Option<u64> {
        match self {
            Self::Exact(n) | Self::AtLeast(n) => Some(n),
            Self::Unavailable => None,
        }
    }

    /// Whether the number is exact.
    pub const fn is_exact(self) -> bool {
        matches!(self, Self::Exact(_))
    }
}

/// The predicate a count takes: the same one a list uses (the scope and filter, already ANDed by
/// the kernel, and the search), and the cap.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CountQuery {
    /// The scope and filter.
    pub filter: Option<FilterExpr>,
    /// The search.
    pub search: Option<Search>,
    /// Count at most this many (more is `AtLeast(cap)`).
    pub cap: Option<u64>,
}

/// How a resource reports list totals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", content = "cap", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Totals {
    /// Count every matching row.
    Exact,
    /// Count up to this many, then report "n+".
    UpTo(u64),
    /// Don't count.
    Off,
}

impl Default for Totals {
    fn default() -> Self {
        Self::UpTo(DEFAULT_TOTALS_CAP)
    }
}

impl Totals {
    /// The cap a count takes (`None` for exact counts).
    pub const fn cap(self) -> Option<u64> {
        match self {
            Self::UpTo(cap) => Some(cap),
            Self::Exact | Self::Off => None,
        }
    }

    /// The manifest's `totals`: `{ "mode", "cap" }`.
    pub fn manifest(self) -> Value {
        serde_json::to_value(self.entry()).unwrap()
    }

    pub(crate) fn entry(self) -> crate::wire::manifest::TotalsManifest {
        use crate::wire::manifest::{TotalsManifest, TotalsMode};
        let mode = match self {
            Self::Exact => TotalsMode::Exact,
            Self::UpTo(_) => TotalsMode::UpTo,
            Self::Off => TotalsMode::Off,
        };
        TotalsManifest { mode, cap: self.cap() }
    }
}

/// The default totals cap: below it lists show exact totals, above it `100,000+`.
pub const DEFAULT_TOTALS_CAP: u64 = 100_000;

/// The default row limit of a non-human caller's export.
pub const DEFAULT_AGENT_EXPORT_LIMIT: u64 = 10_000;

/// A keyset bound: read the rows after this one in the list's order (the sort column's value,
/// absent when the sort is the key, then the key).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Keyset {
    /// The sort column's value in the last row read (`None` when the list is sorted by the key).
    pub value: Option<Value>,
    /// The last row's key.
    pub key: Value,
    /// Whether the key and value are a bound the store gave ([`ListPage::bounds`], in its
    /// [`bound_form`](ResourceStore::bound_form)) rather than the row's listed values.
    #[doc(hidden)]
    pub stored: bool,
}

impl Keyset {
    /// A bound a store gave from what its database stored ([`ListPage::bounds`]).
    pub(crate) fn stored(value: Option<Value>, key: Value) -> Self {
        Self {
            value,
            key,
            stored: true,
        }
    }

    /// A bound from a row's listed values.
    pub(crate) fn listed(value: Option<Value>, key: Value) -> Self {
        Self {
            value,
            key,
            stored: false,
        }
    }
}

/// The predicate an action's typed loaders apply: the scope, the base clause, and the trash slot
/// the targets passed in the action's transaction. The loaders AND their own keys (500 per
/// statement) and lock the rows only in a direct action. Opaque.
#[derive(Clone)]
pub struct CheckedTargets {
    /// The non-key predicate.
    pub(crate) predicate: laravel::db::Condition,
    /// Whether the loaders lock the rows (`FOR UPDATE`): set for direct actions, whose kernel
    /// checks don't hold row locks of their own.
    pub(crate) lock: bool,
    /// The run a queued body's targets belong to (`None` in direct actions).
    pub(crate) run: Option<Arc<crate::runs::RunHandle>>,
    /// An "all matching" run's frozen query: its unlocked loads apply it in the requester's `List`
    /// scope as of each load ([`approvals::loadable`](crate::approvals::loadable)).
    pub(crate) listed: Option<Arc<crate::approvals::Relisted>>,
}

impl CheckedTargets {
    /// The checked predicate, unlocked and outside a run.
    pub(crate) const fn new(predicate: laravel::db::Condition) -> Self {
        Self {
            predicate,
            lock: false,
            run: None,
            listed: None,
        }
    }

    /// Loads the models with `keys` under the predicate, 500 keys per statement, locked when
    /// [`lock`](Self::lock) is set.
    pub(crate) async fn load<M: laravel::model::Model>(&self, keys: &[M::Key]) -> Result<Vec<M>, BackroomError> {
        let mut models = Vec::with_capacity(keys.len());
        for chunk in keys.chunks(KEY_CHUNK) {
            let mut query =
                crate::model_shim::query::<M>().filter(self.predicate.clone() & M::META.key.is_in(chunk.to_vec()));
            if self.lock {
                query = query.lock_for_update();
            }
            models.extend(query.get().await?);
        }
        Ok(models)
    }
}

/// How many keys one `key IN (..)` statement takes.
pub(crate) const KEY_CHUNK: usize = 500;

impl std::fmt::Debug for CheckedTargets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedTargets")
            .field("lock", &self.lock)
            .field("run", &self.run.is_some())
            .field("listed", &self.listed.is_some())
            .finish_non_exhaustive()
    }
}

// Relation plans (`relations::plan`) ----------------------------------------------------------

/// What a relation plan asks of one target store. Only the kernel builds one.
#[doc(hidden)]
#[derive(Debug)]
pub struct RelationSideRequest<'a> {
    /// The alias the plan owns for this table; every column is qualified by it.
    pub(crate) alias: &'a str,
    /// The authorized scopes, ANDed: `Op::List`'s, and `Op::Get`'s for an eligible set.
    pub(crate) scopes: &'a [FilterExpr],
    /// The feature clause `F` (a count's filter, a predicate's inner clause), compiled apart.
    pub(crate) feature: Option<&'a FilterExpr>,
    /// A search term on one field (a via column), compiled apart: `(field, term)`.
    pub(crate) search: Option<(&'a str, &'a str)>,
    /// The relation predicates nested in `feature` (depth 2), each with its condition,
    /// which the kernel planned and rendered against `alias`.
    pub(crate) related: &'a [(FilterExpr, laravel::db::Condition)],
}

/// One target side of a relation plan, compiled: the target set `C` (trash slot, base clause and
/// scopes), the feature clause `F` and the search term, each alias-qualified with opaque operands
/// isolated. Opaque.
#[doc(hidden)]
#[derive(Clone)]
pub struct RelationSide {
    pub(crate) condition: laravel::db::Condition,
    pub(crate) feature: Option<laravel::db::Condition>,
    /// `Some(None)` when a search was asked for and the term isn't a value of the field's kind (it
    /// matches nothing).
    pub(crate) search: Option<Option<laravel::db::Condition>>,
}

impl std::fmt::Debug for RelationSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelationSide(..)")
    }
}

/// What a store supports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What a store supports (`backroom::resource::StoreCapabilities`).")
)]
#[non_exhaustive]
pub struct StoreCapabilities {
    /// No writes at all.
    pub read_only: bool,
    /// Supports `create`.
    pub create: bool,
    /// Supports `update`.
    pub update: bool,
    /// Supports `delete`.
    pub delete: bool,
    /// Honors `ListQuery::sort`.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Honors a sort."))]
    pub sortable: bool,
    /// Honors `ListQuery::filter`.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Honors a filter."))]
    pub filterable: bool,
    /// Honors `ListQuery::search`.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Honors a search."))]
    pub searchable: bool,
    /// Honors pagination.
    pub paginate: bool,
    /// Supports `count`.
    pub count: bool,
    /// Supports `aggregate` and `buckets` (metric sums, averages, extremes, and trends).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Supports aggregates and buckets.")
    )]
    pub aggregate: bool,
    /// Supports [`ResourceStore::list_keys`] (actions on all matching records).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Lists the keys of every matching row.")
    )]
    pub list_keys: bool,
}

/// Setters chained from `StoreCapabilities::default()`, which supports nothing:
/// `StoreCapabilities::default().paginate(true).count(true)`.
impl StoreCapabilities {
    /// Whether the store refuses every write.
    #[must_use]
    pub const fn read_only(mut self, on: bool) -> Self {
        self.read_only = on;
        self
    }

    /// Whether it creates rows.
    #[must_use]
    pub const fn create(mut self, on: bool) -> Self {
        self.create = on;
        self
    }

    /// Whether it updates rows.
    #[must_use]
    pub const fn update(mut self, on: bool) -> Self {
        self.update = on;
        self
    }

    /// Whether it deletes rows.
    #[must_use]
    pub const fn delete(mut self, on: bool) -> Self {
        self.delete = on;
        self
    }

    /// Whether it honors a sort.
    #[must_use]
    pub const fn sortable(mut self, on: bool) -> Self {
        self.sortable = on;
        self
    }

    /// Whether it honors a filter.
    #[must_use]
    pub const fn filterable(mut self, on: bool) -> Self {
        self.filterable = on;
        self
    }

    /// Whether it honors a search.
    #[must_use]
    pub const fn searchable(mut self, on: bool) -> Self {
        self.searchable = on;
        self
    }

    /// Whether it pages.
    #[must_use]
    pub const fn paginate(mut self, on: bool) -> Self {
        self.paginate = on;
        self
    }

    /// Whether it counts matching rows.
    #[must_use]
    pub const fn count(mut self, on: bool) -> Self {
        self.count = on;
        self
    }

    /// Whether it supports aggregates and buckets.
    #[must_use]
    pub const fn aggregate(mut self, on: bool) -> Self {
        self.aggregate = on;
        self
    }

    /// Whether it lists the keys of every matching row.
    #[must_use]
    pub const fn list_keys(mut self, on: bool) -> Self {
        self.list_keys = on;
        self
    }
}

/// An aggregate's value (`None` when no row matches) and, when the store knows it, how many rows
/// matched ([`ResourceStore::aggregate_with_rows`]).
pub type AggregateRows = (Option<Value>, Option<u64>);

/// An aggregate a metric computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AggregateOp {
    /// Rows.
    Count,
    /// The sum of a column.
    Sum,
    /// The average of a column's non-null values.
    Avg,
    /// The smallest value.
    Min,
    /// The largest value.
    Max,
    /// How many distinct non-null values a column holds (`COUNT(DISTINCT ..)`).
    CountDistinct,
}

/// The grain of a bucket query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BucketUnit {
    /// UTC hours (`YYYY-MM-DDTHH:00:00Z`), never shifted.
    Hour,
    /// Days on the panel's clock (`YYYY-MM-DD`).
    Day,
    /// ISO weeks on the panel's clock, keyed by their Monday.
    Week,
    /// Months on the panel's clock, keyed by their first day.
    Month,
}

/// One bucket query over a window, built only by backroom.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BucketSpec {
    /// What each bucket aggregates.
    pub op: AggregateOp,
    /// The aggregated column (`None` for `Count`).
    pub column: Option<String>,
    /// The date column.
    pub over: String,
    /// The grain.
    pub unit: BucketUnit,
    /// The UTC offset (seconds) of each segment of the window, by the instant it starts: the
    /// first entry is the window's start. One entry for a date or civil date-time column (0).
    pub shifts: Vec<(jiff::Timestamp, i32)>,
    /// The rows (the scope, the item's filter, and the window), already ANDed.
    pub filter: Option<FilterExpr>,
    /// A split by a column's ranked keys.
    pub split: Option<SplitSpec>,
    /// Within a list's rows (a synced widget or metric).
    pub membership: Option<ListMembership>,
}

/// A bucket query's split by `by`'s ranked `keys`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SplitSpec {
    /// The column split by.
    pub by: String,
    /// The ranked values (not the null group).
    pub keys: Vec<String>,
    /// The null group ranked.
    pub null_ranked: bool,
    /// The rows outside the ranked keys come back as [`GroupKey::Other`] (else they're left out).
    pub other: bool,
}

/// A group's key, kept structural so a value spelled "Other" and the remainder never
/// meet.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum GroupKey {
    /// A value.
    Value(String),
    /// SQL `NULL`.
    Null,
    /// Every value outside the ranked keys.
    Other,
}

/// One bucket of [`ResourceStore::buckets_at`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct KeyedBucket {
    /// `YYYY-MM-DD` (a day, a week's Monday, a month's first day) or `YYYY-MM-DDTHH:00:00Z`.
    pub bucket: String,
    /// The split group, when the query is split.
    pub group: Option<GroupKey>,
    /// The count, or the sum (for sums and averages), or the distinct count.
    pub value: Value,
    /// Rows, or non-null values for sums and averages.
    pub count: u64,
}

impl KeyedBucket {
    /// A bucket of `value` over `count` rows.
    pub fn new(bucket: impl Into<String>, group: Option<GroupKey>, value: Value, count: u64) -> Self {
        Self {
            bucket: bucket.into(),
            group,
            value,
            count,
        }
    }
}

/// One grouped aggregate, built only by backroom.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GroupSpec {
    /// What each group aggregates.
    pub op: AggregateOp,
    /// The aggregated column (`None` for `Count`).
    pub column: Option<String>,
    /// The column grouped by.
    pub by: String,
    /// The rows, already ANDed.
    pub filter: Option<FilterExpr>,
    /// Within a list's rows (a synced widget or metric).
    pub membership: Option<ListMembership>,
}

/// One group of [`ResourceStore::grouped_aggregate`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Group {
    /// The key.
    pub key: GroupKey,
    /// The count, the sum (for sums and averages), or the distinct count.
    pub value: Value,
    /// Rows, or non-null values for sums and averages.
    pub count: u64,
}

impl Group {
    /// A group of `value` over `count` rows.
    pub const fn new(key: GroupKey, value: Value, count: u64) -> Self {
        Self { key, value, count }
    }
}

/// One UTC day of a trend: the day (`YYYY-MM-DD`), its aggregate, and how many rows (for averages,
/// how many non-null values) it covers.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Bucket {
    /// The day.
    pub day: String,
    /// The count, or the sum (for sums and averages).
    pub value: Value,
    /// Rows, or non-null values for sums and averages.
    pub count: u64,
}

impl Bucket {
    /// Day `day` (`YYYY-MM-DD`) with its aggregate `value` over `count` rows: what a custom
    /// store's `buckets` and `buckets_matching` return.
    pub fn new(day: impl Into<String>, value: Value, count: u64) -> Self {
        Self {
            day: day.into(),
            value,
            count,
        }
    }
}

/// A validated list request. The kernel has already checked every referenced field is readable
/// by the actor and flagged for the operation.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ListQuery {
    /// 1-based page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Optional ordering.
    pub sort: Option<Sort>,
    /// The default sort's tie-breakers ([`Resource::default_sorts`] after the first), when the
    /// list uses the default sort: rows `sort` leaves tied order by these next, then by the key.
    /// Empty for any other sort. Never with `after` or `bounds`.
    pub then_sort: Vec<Sort>,
    /// Optional user filter (ANDed with the scope by the store).
    pub filter: Option<FilterExpr>,
    /// Optional free-text search.
    pub search: Option<Search>,
    /// Read one extra row (`per_page + 1`, at the requested stride) so `has_more` is exact; only
    /// stores with [`ResourceStore::supports_peek`] honour it.
    pub peek: bool,
    /// Read the rows after this bound in the list's order (stores with
    /// [`ResourceStore::supports_keyset`]); the page is then ignored.
    pub after: Option<Keyset>,
    /// Order by this column first, so each group's rows are contiguous (stores with
    /// [`ResourceStore::supports_grouping`]). Never with `after`.
    pub group: Option<GroupOrder>,
    /// Give each row's keyset bound in [`ListPage::bounds`] (stores with a `bound_form`): a
    /// cursor or the next export chunk follows from this page.
    #[doc(hidden)]
    pub bounds: bool,
}

/// A grouped list's first order: the stored column itself (never a field's custom sort order or
/// a belongs-to's title), empty values last in both directions.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GroupOrder {
    /// The column.
    pub field: String,
    /// Whether the groups run from the largest value.
    pub descending: bool,
}

impl GroupOrder {
    /// The order by `field`.
    pub fn new(field: impl Into<String>, descending: bool) -> Self {
        Self {
            field: field.into(),
            descending,
        }
    }
}

/// A has-many list: the records of `resource` whose relation field `field` equals the parent's
/// key. The field must be a relation to the parent resource, on a store that filters and pages.
///
/// With [`latest`](Self::latest) it is a latest-child panel instead: the one child the
/// child list `filter[<field>][eq]=<key>&sort=-<latest>&per_page=1` returns.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RelatedList {
    /// The child resource's slug.
    pub resource: String,
    /// The child's relation field that points at the parent.
    pub field: String,
    /// A latest panel's order column on the child (newest first); `None` for a tab.
    pub latest: Option<String>,
    /// The child's columns the tab or panel shows (at most 6); `None` for the default.
    pub columns: Option<Vec<String>>,
    /// The declared label; `None` for the default.
    pub label: Option<String>,
    /// A declaration boot refuses (a column of another model), found while resolving it.
    #[serde(skip)]
    pub(crate) refused: Option<String>,
    /// The tab's id (`GET /resources/{slug}/records/{id}/tabs/{tab}`): a morph tab's own id,
    /// `.name(..)`, else the child's slug (`{slug}-latest` for a latest panel), with `-{field}`
    /// appended when two lists of that kind share a child. Set at boot.
    pub tab: String,
    /// The declared `.name(..)`.
    pub name: Option<String>,
    /// A polymorphic tab's discriminator column and value (`field` is its id column).
    pub morph: Option<MorphTab>,
    /// The static clause on the child that narrows the list (`.filter(..)`).
    #[serde(skip)]
    pub filter: Option<crate::security::FilterExpr>,
    /// A through tab's intermediate (`field` is then the child's column to it).
    #[serde(skip)]
    pub through: Option<Through>,
}

/// A through tab's intermediate: the child rows whose `field` points at an intermediate row whose
/// own `field` here points at the parent. Declared with `Options::related_through`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Through {
    /// The intermediate resource's slug.
    pub resource: String,
    /// The intermediate's belongs-to field to the parent.
    pub field: String,
    /// The relation predicate from the child's column to the intermediate.
    pub(crate) decl: crate::relations::DeclId,
}

/// Each list's tab id: a morph tab's own, `.name(..)`, else the child's slug
/// (`{slug}-latest` for a latest panel), with `-{field}` appended when two such lists of one kind
/// share a child. Boot refuses a repeated id.
pub(crate) fn assign_tab_ids(lists: &mut [RelatedList]) {
    let derived = |list: &RelatedList| list.morph.is_none() && list.name.is_none();
    let bases: Vec<Option<String>> = lists
        .iter()
        .map(|list| {
            derived(list).then(|| {
                if list.latest.is_some() {
                    format!("{}-latest", list.resource)
                } else {
                    list.resource.clone()
                }
            })
        })
        .collect();
    for (index, list) in lists.iter_mut().enumerate() {
        if let Some(name) = &list.name {
            list.tab = name.clone();
            continue;
        }
        let Some(base) = &bases[index] else {
            continue;
        };
        let shared = bases.iter().filter(|other| other.as_ref() == Some(base)).count() > 1;
        let id = if shared {
            format!("{base}-{}", list.field)
        } else {
            base.clone()
        };
        // A derived id is a route segment: other characters (a dotted slug) become `-`.
        list.tab = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
    }
}

/// A polymorphic tab's match: the child rows whose `discriminator` equals `value` (and
/// whose id column, the list's `field`, equals the parent's key).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MorphTab {
    /// The child's discriminator column (a string column).
    pub discriminator: String,
    /// The literal it equals for this parent resource.
    pub value: String,
}

impl RelatedList {
    /// The records of `resource` whose `field` is the parent's key.
    pub fn new(resource: impl Into<String>, field: impl Into<String>) -> Self {
        Self {
            resource: resource.into(),
            field: field.into(),
            latest: None,
            columns: None,
            label: None,
            refused: None,
            tab: String::new(),
            name: None,
            morph: None,
            filter: None,
            through: None,
        }
    }

    /// Whether the list reads through the tab route (a morph, filtered or through
    /// list): its rows aren't the child list's `filter[<field>][eq]=<key>`.
    pub fn uses_tab_route(&self) -> bool {
        self.morph.is_some() || self.filter.is_some() || self.through.is_some()
    }

    /// Makes it a latest-child panel ordered by the child's field `column`, newest first.
    #[must_use]
    pub fn latest(mut self, column: impl Into<String>) -> Self {
        self.latest = Some(column.into());
        self
    }

    /// The child's fields it shows, at most 6.
    #[must_use]
    pub fn columns<S: Into<String>>(mut self, columns: impl IntoIterator<Item = S>) -> Self {
        self.columns = Some(columns.into_iter().map(Into::into).collect());
        self
    }

    /// Its label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Its key on the parent's record page: `related.<resource>.<field>` for a tab,
    /// `latest.<resource>.<field>` for a latest panel; `tab.<tab>` for a named, morph or
    /// filtered one (several may share a child's field).
    pub fn key(&self) -> String {
        if self.name.is_some() || self.uses_tab_route() {
            return format!("tab.{}", self.tab);
        }
        let kind = if self.latest.is_some() { "latest" } else { "related" };
        format!("{kind}.{}.{}", self.resource, self.field)
    }

    /// A latest panel's child-list query, with `{key}` for the parent's key;
    /// none for a morph or filtered panel, which reads through the tab route.
    pub fn query_template(&self) -> Option<String> {
        if self.uses_tab_route() {
            return None;
        }
        self.latest
            .as_ref()
            .map(|column| format!("filter[{}][eq]={{key}}&sort=-{column}&per_page=1", self.field))
    }
}

/// A sort direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

/// Ordering on one field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Sort {
    /// Field name.
    pub field: String,
    /// Descending order.
    pub descending: bool,
    /// A resource's default sort by a belongs-to field: by its stored key even where explicit
    /// sorts use the target's title (a default order never changes under an app).
    #[serde(skip)]
    pub(crate) by_key: bool,
}

impl Sort {
    /// Ascending by `field`.
    pub fn asc(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            descending: false,
            by_key: false,
        }
    }

    /// Descending by `field`.
    pub fn desc(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            descending: true,
            by_key: false,
        }
    }

    /// `title` / `-title`.
    pub fn spec(&self) -> String {
        if self.descending {
            format!("-{}", self.field)
        } else {
            self.field.clone()
        }
    }

    /// Parses `title` / `-title`.
    pub fn parse(spec: &str) -> Option<Self> {
        let (field, descending) = match spec.strip_prefix('-') {
            Some(field) => (field, true),
            None => (spec, false),
        };
        (!field.is_empty()).then(|| Self {
            field: field.to_owned(),
            descending,
            by_key: false,
        })
    }
}

/// A free-text search over fields the actor may read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Search {
    /// The search term.
    pub term: String,
    /// The fields to search (searchable ∩ readable).
    pub fields: Vec<String>,
}

/// One page of rows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ListPage<T> {
    /// The rows.
    pub data: Vec<T>,
    /// 1-based page.
    pub page: u64,
    /// Rows per page.
    pub per_page: u64,
    /// Total matching rows, when the store can count.
    pub total: Option<u64>,
    /// The keyset bound after each row, read in the same statement as the rows, when the query
    /// asks for them ([`ListQuery::bounds`]) and the store gives them
    /// ([`ResourceStore::bound_form`]): empty otherwise. `None` for a row whose values can't bound
    /// a keyset exactly (a float that isn't finite, a time finer than the connection binds), after
    /// which the list goes on by page.
    #[doc(hidden)]
    #[serde(skip)]
    pub bounds: Vec<Option<Keyset>>,
}

impl<T> ListPage<T> {
    /// Page `page` (1-based) of `per_page` rows, with the total when the store counted.
    pub fn new(data: Vec<T>, page: u64, per_page: u64, total: Option<u64>) -> Self {
        Self {
            data,
            page,
            per_page,
            total,
            bounds: Vec::new(),
        }
    }

    /// Maps the rows.
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> ListPage<U> {
        ListPage {
            data: self.data.into_iter().map(f).collect(),
            page: self.page,
            per_page: self.per_page,
            total: self.total,
            bounds: self.bounds,
        }
    }
}

// --- The locked write pipeline -----------------------------------------------------

/// A store whose writes the kernel can lock, re-read and replay atomically.
///
/// By implementing it, a store promises that every method runs on the **default connection**,
/// inside the kernel's transaction (no separate pool, autocommit or side channel), that an error
/// after a write rolls back everything the store did in the attempt, and that the unchecked writes
/// map a unique violation as [`create`](ResourceStore::create) / [`update`](ResourceStore::update)
/// do. Register it with [`Resource::atomic_store`].
pub trait AtomicStore: ResourceStore {
    /// Takes `id`'s write lock without reading anything first, held until the transaction ends.
    /// A missing row may lock nothing; the read that follows finds that out.
    fn lock_row<'a>(&'a self, ctx: &'a AdminContext, id: &'a str) -> BoxFuture<'a, BackroomResult<()>>;
    /// Reads `id` under `scope`, under that lock, in the current transaction.
    fn read_locked<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, BackroomResult<Option<Value>>>;
    /// Inserts `data` and returns the new row's canonical id: no post-write scope check, no reload
    /// (the kernel's final re-read does both).
    fn create_unchecked<'a>(&'a self, ctx: &'a AdminContext, data: Row) -> BoxFuture<'a, BackroomResult<String>>;
    /// Updates the locked row `id` with `data`: no post-write scope check, no reload (the kernel's
    /// final re-read does both).
    fn update_unchecked<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
        data: Row,
    ) -> BoxFuture<'a, BackroomResult<()>>;
    /// Whether a row `id` is stored at all, outside any scope and the resource's base clause, in
    /// the current transaction: how the kernel tells a row a hook deleted (a server error) from one
    /// it moved outside the base clause (`403`) when its own write can't read it back. `None`
    /// (the default): unknown, and a resource with a base clause answers the `403`.
    fn row_exists<'a>(&'a self, ctx: &'a AdminContext, id: &'a str) -> BoxFuture<'a, BackroomResult<Option<bool>>> {
        let _ = (ctx, id);
        Box::pin(async { Ok(None) })
    }
    /// The stored keys in `columns` of row `id` as canonical tenant text (`i:7`,
    /// `u:<uuid>`; `None` for null or another kind), read physically: in the current
    /// transaction, outside the base clause, any scope and the trash filter, locking the row where
    /// the store locks. `Ok(None)` when no row has the key. The default refuses: a tenant-bound
    /// store must answer it.
    fn physical_keys<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
        columns: &'a [String],
    ) -> BoxFuture<'a, BackroomResult<Option<Vec<Option<String>>>>> {
        let _ = (ctx, id, columns);
        Box::pin(async { Err(BackroomError::Unsupported("reading tenant keys physically")) })
    }
    /// For each row among `ids` that exists, its key and its `column`, both as
    /// canonical text, read physically like [`physical_keys`](Self::physical_keys) but without
    /// locking. The default asks [`physical_keys`](Self::physical_keys) once per key.
    fn physical_tenants<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: &'a [String],
        column: &'a str,
    ) -> BoxFuture<'a, BackroomResult<std::collections::BTreeMap<String, Option<String>>>> {
        Box::pin(async move {
            let columns = [column.to_owned()];
            let mut found = std::collections::BTreeMap::new();
            for id in ids {
                if let Some(keys) = self.physical_keys(ctx, id, &columns).await? {
                    found.insert(crate::tenancy::canonical_id(id), keys.into_iter().next().flatten());
                }
            }
            Ok(found)
        })
    }
}

/// A resource after registration: object-safe and operating on JSON.
pub trait ErasedResource: Send + Sync + 'static {
    #[doc(hidden)]
    fn draft_displays(&self) -> &[crate::draft::Display] {
        &[]
    }
    /// See [`Resource::slug`].
    fn slug(&self) -> &str;
    /// See [`Resource::label`].
    fn label(&self) -> &str;
    /// See [`Resource::plural_label`].
    fn plural_label(&self) -> &str;
    /// See [`Resource::id_field`].
    fn id_field(&self) -> &str;
    /// See [`Resource::icon`].
    fn icon(&self) -> Option<&str>;
    /// See [`Resource::title_field`].
    fn title_field(&self) -> Option<&str>;
    /// See [`Resource::default_sort`].
    fn default_sort(&self) -> Option<Sort> {
        None
    }
    /// See [`Resource::default_sorts`].
    fn default_sorts(&self) -> Vec<Sort> {
        self.default_sort().into_iter().collect()
    }
    /// See [`Resource::per_page_options`].
    fn per_page_options(&self) -> &[u64] {
        &[25, 50, 100]
    }
    /// See [`Resource::group`].
    fn group(&self) -> Option<&str> {
        None
    }
    /// See [`Resource::nav_order`].
    fn nav_order(&self) -> i32;
    /// See [`Resource::display_in_navigation`].
    fn display_in_navigation(&self) -> bool {
        true
    }
    /// See [`Resource::subtitle_field`].
    fn subtitle_field(&self) -> Option<&str> {
        None
    }
    /// See [`Resource::globally_searchable`].
    fn globally_searchable(&self) -> bool {
        true
    }
    /// See [`Resource::preview_changes`].
    fn preview_changes(&self) -> bool {
        true
    }
    /// The fields, captured once at registration.
    fn fields(&self) -> &[FieldDef];
    /// Looks up a declared field.
    fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields().iter().find(|field| field.name == name)
    }
    /// See [`Resource::access`].
    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>>;
    /// [`access`](Self::access), recording why into `trace` for `inspect --explain`. The default
    /// reports the decision's verdict only: the resource's reasons are its own.
    #[doc(hidden)]
    fn access_explained<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: Op,
        trace: &'a mut crate::explain::Explain,
    ) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            let decided = self.access(ctx, op.clone()).await;
            crate::explain::opaque_access(trace, &op, &decided);
            decided
        })
    }
    /// The store, type-erased.
    fn store(&self) -> &dyn ResourceStore;
    /// The actions, captured once at registration.
    fn actions(&self) -> &[Arc<dyn ErasedAction>];
    /// Looks up an action by name.
    fn action(&self, name: &str) -> Option<&Arc<dyn ErasedAction>> {
        self.actions().iter().find(|action| action.name() == name)
    }
    /// The `#[derive(Admin)]` model behind the resource, if any.
    fn model_info(&self) -> Option<&crate::model_resource::ModelInfo> {
        None
    }
    /// The has-many lists on a record's page.
    fn related(&self) -> &[RelatedList] {
        &[]
    }
    /// The metrics.
    fn metrics(&self) -> &[crate::metric::MetricDef] {
        &[]
    }
    /// See [`Resource::aggregates`].
    #[doc(hidden)]
    fn aggregates(&self) -> &crate::explore::AggregatesDef {
        static DEFAULT: std::sync::LazyLock<crate::explore::AggregatesDef> =
            std::sync::LazyLock::new(crate::explore::AggregatesDef::default);
        &DEFAULT
    }
    /// The resource's import declaration. A custom resource that returns one also appends
    /// [`crate::import::actions`] to its actions.
    fn import_config(&self) -> Option<&crate::import::ImportConfig> {
        None
    }
    /// See [`Resource::totals`].
    fn totals(&self) -> Totals {
        Totals::default()
    }
    /// See [`Resource::list_columns`].
    fn list_columns(&self) -> Option<&[String]> {
        None
    }
    /// See [`Resource::row_buttons`].
    fn row_buttons(&self) -> &[crate::row_buttons::RowSlot] {
        &[]
    }
    /// See [`Resource::row_button_look`].
    fn row_button_look(&self) -> crate::row_buttons::RowButtonLook {
        crate::row_buttons::RowButtonLook::Text
    }
    /// Every reorder declaration, in order (boot refuses more than one); see
    /// [`Resource::reorder`].
    fn reorders(&self) -> &[crate::reorder::Reorder] {
        &[]
    }
    /// The list's reorder declaration.
    fn reorder(&self) -> Option<&crate::reorder::Reorder> {
        self.reorders().first()
    }
    /// The list's row tones and groupings ([`Resource::row_tones`], [`Resource::group_by`],
    /// [`Resource::default_group_by`]).
    fn list_shape(&self) -> &crate::list_shape::ListShape {
        crate::list_shape::ListShape::empty()
    }
    /// Default columns for exports that omit `?fields=` (`None` = all readable non-tab fields).
    /// See [`Resource::export_columns`].
    fn export_columns(&self) -> Option<&[String]>;
    /// See [`Resource::agent_export_limit`].
    fn agent_export_limit(&self) -> Option<u64> {
        Some(DEFAULT_AGENT_EXPORT_LIMIT)
    }
    /// The static base clause every read and write path starts from
    /// (`ModelResource::base_query`), evaluated once at registration.
    fn base_query(&self) -> Option<FilterExpr> {
        None
    }
    /// Whether global search was set explicitly (a `large_table()` resource is skipped unless it
    /// says `global_search(true)`).
    fn large_table(&self) -> bool {
        false
    }
    /// Whether the resource has a dynamic `access` hook (its row scopes may change without the
    /// manifest changing).
    fn has_access_hook(&self) -> bool {
        false
    }
    /// Why the store doesn't do a write it otherwise would, as the resource's build decided it
    /// (`inspect --explain` names the column or the connection).
    #[doc(hidden)]
    fn write_gaps(&self) -> &[crate::model_resource::WriteGap] {
        &[]
    }
    /// The resource's tenancy declaration, with its column's key kind.
    fn declared_tenancy(&self) -> crate::tenancy::Declared {
        crate::tenancy::Declared::Unset
    }
    /// Where boot freezes the panel's tenancy (`None`: a resource tenancy never reaches).
    fn tenancy_cell(&self) -> Option<&std::sync::OnceLock<Arc<crate::tenancy::Settled>>> {
        None
    }
    /// The tenant column the kernel stamps on create without a server-value function: a
    /// hand-written resource's, which [`erase`] marked as a server value its store never declared.
    #[doc(hidden)]
    fn kernel_stamped_tenant(&self) -> Option<&str> {
        None
    }
    /// The page whose actions this internal resource owns (`None` for every resource
    /// an app declares).
    #[doc(hidden)]
    fn page_owner(&self) -> Option<&str> {
        None
    }
    /// The named filters (`ModelResource::filters`).
    fn named_filters(&self) -> &[crate::filters::FilterDef] {
        &[]
    }
    /// The preset views (`ModelResource::views`).
    fn views(&self) -> &[crate::filters::ViewDef] {
        &[]
    }
    /// The whole-resource navigation badge (`o.badge`).
    fn badge(&self) -> Option<crate::widget::Tone> {
        None
    }
    /// The declared quick filters (`o.quick_filters`, [`Resource::quick_filters`]); `None` lets
    /// boot infer them.
    fn quick_filters(&self) -> Option<&[String]> {
        None
    }
    /// The default filters (`o.default_filters`): single-field comparisons, ANDed.
    fn default_filters(&self) -> Option<&FilterExpr> {
        None
    }
    /// A configuration error found while building the resource, reported at boot.
    fn config_error(&self) -> Option<&str> {
        None
    }
    /// Pushes this resource's configuration problems at boot (under the resource). The default
    /// reports [`config_error`](Self::config_error).
    fn check(&self, problems: &mut crate::boot::Problems) {
        if let Some(error) = self.config_error() {
            problems.push(crate::boot::codes::RESOURCE_CONFIG, error);
        }
    }
    /// The columns `o.duplicate().except(..)` leaves out of a copy, when the resource offers
    /// duplicating (`None`: it doesn't).
    fn duplicate(&self) -> Option<&[&'static str]> {
        None
    }
    /// The relation fields a resource file declares (`f.via`, `f.count`, `f.sum`, `f.many`), which
    /// boot resolves into the relation registry.
    #[doc(hidden)]
    fn relation_decls(&self) -> &[crate::relations::Declared] {
        &[]
    }
    /// The server-value functions (`default_with`, `set_on_create`, `set_on_save`), by field.
    fn value_fns(&self) -> &ValueFns {
        &NO_VALUE_FNS
    }
    /// The actor-key decoder of `field` (`default_actor_key`, `stamp_actor_on_*`).
    #[doc(hidden)]
    fn actor_key(&self, field: &str) -> Option<crate::policy::ActorKeyFn> {
        let _ = field;
        None
    }
    /// The write hooks a resource file declares (typed models are loaded only for these).
    fn hooks(&self) -> Hooks {
        Hooks::NONE
    }
    /// The field links (`f.field(..).link(..)`), checked at registration.
    fn field_links(&self) -> &[crate::link::FieldLink] {
        &[]
    }
    // Record widgets.
    /// The record widgets (`o.widget(..)`), in declaration order, checked at registration.
    fn record_widgets(&self) -> &[Arc<dyn crate::record_widget::ErasedRecordWidget>] {
        &[]
    }
    // Record links.
    /// The record links (`o.link(..)`), in declaration order, checked at registration.
    fn record_links(&self) -> &[crate::link::RecordLink] {
        &[]
    }
    /// The list widgets (`o.list_widget(..)`), in declaration order, checked at
    /// registration.
    fn list_widgets(&self) -> &[crate::list_widget::ListWidget] {
        &[]
    }
    /// The custom bodies (`o.screens(..)`): only model resources declare them.
    #[doc(hidden)]
    fn screens(&self) -> &crate::screens::ScreenDecl {
        &crate::screens::NONE
    }
    /// The declared transitions (`o.transitions(..)`): only model resources declare them.
    #[doc(hidden)]
    fn transitions(&self) -> &[crate::transitions::Transition] {
        &[]
    }
    /// Where boot records the columns any registration of this resource's table binds to
    /// transitions (`None`: a store whose writes the kernel doesn't make column by column).
    #[doc(hidden)]
    fn protected_cell(&self) -> Option<&std::sync::OnceLock<Vec<String>>> {
        None
    }
    /// See [`Resource::validate`].
    fn validate_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        write: &'a WriteRows<'a>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, write);
        Box::pin(async { Ok(()) })
    }
    /// Whether the resource has a `before_save` hook.
    fn has_before_save(&self) -> bool {
        false
    }
    /// Runs the resource's `before_save` hook on `save`.
    fn before_save_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        save: &'a mut crate::model_resource::SaveRows,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, save);
        Box::pin(async { Ok(()) })
    }
    /// The typed model with key `id`, for a declared after-hook: read inside the write's
    /// transaction through the store's query constructor, with no actor scope.
    fn load_typed<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
    ) -> BoxFuture<'a, BackroomResult<Option<Box<dyn std::any::Any + Send>>>> {
        let _ = (ctx, id);
        Box::pin(async { Ok(None) })
    }
    /// See [`Resource::after_write`]; `typed_before` is the model [`load_typed`](Self::load_typed)
    /// read before an update or delete.
    fn after_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        event: WriteEvent<'a>,
        typed_before: Option<Box<dyn std::any::Any + Send>>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        let _ = (ctx, event, typed_before);
        Box::pin(async { Ok(()) })
    }
    /// See [`Resource::atomic_store`]: the same object as [`store`](Self::store), when it is atomic.
    fn atomic_store(&self) -> Option<&dyn AtomicStore> {
        None
    }
    /// See [`Resource::layout`].
    fn layout(&self) -> crate::fields::layout::FormLayout {
        crate::fields::layout::FormLayout::default()
    }
}

struct Erased<R: Resource> {
    protected: std::sync::OnceLock<Vec<String>>,
    inner: R,
    tenancy: std::sync::OnceLock<Arc<crate::tenancy::Settled>>,
    /// The key kind of the tenant field `erase` found qualifying and marked.
    tenant_kind: Option<crate::tenancy::TenantKind>,
    fields: Vec<FieldDef>,
    actions: Vec<Arc<dyn ErasedAction>>,
    related: Vec<RelatedList>,
    metrics: Vec<crate::metric::MetricDef>,
    aggregates: crate::explore::AggregatesDef,
    import: Option<crate::import::ImportConfig>,
    list_columns: Option<Vec<String>>,
    row_buttons: Vec<crate::row_buttons::RowSlot>,
    row_button_look: crate::row_buttons::RowButtonLook,
    reorder: Vec<crate::reorder::Reorder>,
    list_shape: crate::list_shape::ListShape,
    export_columns: Option<Vec<String>>,
    quick_filters: Option<Vec<String>>,
}

impl<R: Resource> ErasedResource for Erased<R> {
    fn protected_cell(&self) -> Option<&std::sync::OnceLock<Vec<String>>> {
        Some(&self.protected)
    }

    fn slug(&self) -> &str {
        self.inner.slug()
    }

    fn check(&self, problems: &mut crate::boot::Problems) {
        // Fully qualified: an inherent `check` on the app's type is never the hook.
        <R as Resource>::check(&self.inner, problems);
    }

    fn label(&self) -> &str {
        self.inner.label()
    }

    fn plural_label(&self) -> &str {
        self.inner.plural_label()
    }

    fn id_field(&self) -> &str {
        self.inner.id_field()
    }

    fn icon(&self) -> Option<&str> {
        self.inner.icon()
    }

    fn title_field(&self) -> Option<&str> {
        self.inner.title_field()
    }

    fn default_sort(&self) -> Option<Sort> {
        self.inner.default_sort()
    }

    fn default_sorts(&self) -> Vec<Sort> {
        self.inner.default_sorts()
    }

    fn per_page_options(&self) -> &[u64] {
        self.inner.per_page_options()
    }

    fn group(&self) -> Option<&str> {
        self.inner.group()
    }

    fn nav_order(&self) -> i32 {
        self.inner.nav_order()
    }

    fn display_in_navigation(&self) -> bool {
        self.inner.display_in_navigation()
    }

    fn subtitle_field(&self) -> Option<&str> {
        self.inner.subtitle_field()
    }

    fn globally_searchable(&self) -> bool {
        self.inner.globally_searchable()
    }

    fn preview_changes(&self) -> bool {
        self.inner.preview_changes()
    }

    fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        self.inner.access(ctx, op)
    }

    fn store(&self) -> &dyn ResourceStore {
        self.inner.store()
    }

    fn actions(&self) -> &[Arc<dyn ErasedAction>] {
        &self.actions
    }

    fn related(&self) -> &[RelatedList] {
        &self.related
    }

    fn metrics(&self) -> &[crate::metric::MetricDef] {
        &self.metrics
    }

    fn aggregates(&self) -> &crate::explore::AggregatesDef {
        &self.aggregates
    }
    fn import_config(&self) -> Option<&crate::import::ImportConfig> {
        self.import.as_ref()
    }

    fn totals(&self) -> Totals {
        self.inner.totals()
    }

    fn list_columns(&self) -> Option<&[String]> {
        self.list_columns.as_deref()
    }

    fn row_buttons(&self) -> &[crate::row_buttons::RowSlot] {
        &self.row_buttons
    }
    fn row_button_look(&self) -> crate::row_buttons::RowButtonLook {
        self.row_button_look
    }

    fn reorders(&self) -> &[crate::reorder::Reorder] {
        &self.reorder
    }

    fn list_shape(&self) -> &crate::list_shape::ListShape {
        &self.list_shape
    }

    fn export_columns(&self) -> Option<&[String]> {
        self.export_columns.as_deref()
    }

    fn quick_filters(&self) -> Option<&[String]> {
        self.quick_filters.as_deref()
    }

    fn agent_export_limit(&self) -> Option<u64> {
        self.inner.agent_export_limit()
    }

    /// A hand-written resource decides access in code, which may read the actor's current data.
    fn has_access_hook(&self) -> bool {
        true
    }

    fn declared_tenancy(&self) -> crate::tenancy::Declared {
        match self.inner.tenancy() {
            crate::tenancy::ResourceTenancy::Unset => crate::tenancy::Declared::Unset,
            crate::tenancy::ResourceTenancy::Global => crate::tenancy::Declared::Global,
            // Only a field `erase` qualified and marked; any other is refused at boot.
            crate::tenancy::ResourceTenancy::Column(column) => crate::tenancy::Declared::Column {
                column: column.to_owned(),
                kind: self.tenant_kind,
            },
        }
    }

    fn tenancy_cell(&self) -> Option<&std::sync::OnceLock<Arc<crate::tenancy::Settled>>> {
        Some(&self.tenancy)
    }

    fn kernel_stamped_tenant(&self) -> Option<&str> {
        match self.inner.tenancy() {
            crate::tenancy::ResourceTenancy::Column(column) if self.tenant_kind.is_some() => Some(column),
            _ => None,
        }
    }
    fn validate_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        write: &'a WriteRows<'a>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        self.inner.validate(ctx, write)
    }

    fn has_before_save(&self) -> bool {
        self.inner.has_before_save()
    }

    fn before_save_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        save: &'a mut crate::model_resource::SaveRows,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        self.inner.before_save(ctx, save)
    }

    fn after_write<'a>(
        &'a self,
        ctx: &'a AdminContext,
        event: WriteEvent<'a>,
        _typed_before: Option<Box<dyn std::any::Any + Send>>,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        self.inner.after_write(ctx, event)
    }

    fn atomic_store(&self) -> Option<&dyn AtomicStore> {
        self.inner.atomic_store()
    }
    fn layout(&self) -> crate::fields::layout::FormLayout {
        self.inner.layout()
    }
}

/// Erases a resource for registration.
pub fn erase<R: Resource>(resource: R) -> Arc<dyn ErasedResource> {
    let mut fields = resource.fields();
    let mut tenant_kind = None;
    // The kernel stamps a hand-written tenant column on create, so the field is
    // a server value nobody writes (the create schema and `abilities.create` then leave it out).
    // A hand-written relation field has no key kind, so only an integer or UUID field qualifies;
    // any other field stays as declared and boot refuses it.
    if let crate::tenancy::ResourceTenancy::Column(column) = resource.tenancy()
        && let Some(field) = fields.iter_mut().find(|field| {
            field.name == column
                && field.name != resource.id_field()
                && field.read_only
                && !field.nullable
                && !field.computed
                && field.server.is_none()
                && field.default.is_none()
                && !field.is_conditional()
                && !field.clear_when_hidden
                && field.write_roles.is_empty()
                && crate::tenancy::kind_of(&field.kind).is_some()
        })
    {
        field.server = Some(crate::schema::ServerValue::SetOnCreate);
        tenant_kind = crate::tenancy::kind_of(&field.kind);
    }
    let actions = resource.actions();
    // A hand-written resource's lists get their tab ids as a model resource's do.
    let mut related = resource.related();
    if related.iter().any(|list| list.tab.is_empty()) {
        assign_tab_ids(&mut related);
    }
    let metrics = resource.metrics();
    let aggregates = resource.aggregates();
    let import = resource.import_config();
    let list_columns = resource.list_columns();
    let row_buttons = resource.row_buttons();
    let row_button_look = resource.row_button_look();
    let reorder: Vec<crate::reorder::Reorder> = resource.reorder().into_iter().collect();
    if let Some(reorder) = reorder.first()
        && let Some(field) = fields.iter_mut().find(|field| field.name == reorder.column)
    {
        field.reorder_fill = true;
    }
    let list_shape = crate::list_shape::ListShape {
        tones: resource.row_tones(),
        group_by: resource.group_by(),
        default_group_by: resource.default_group_by(),
    };
    let export_columns = resource.export_columns();
    let quick_filters = resource.quick_filters();
    Arc::new(Erased {
        protected: std::sync::OnceLock::new(),
        inner: resource,
        tenancy: std::sync::OnceLock::new(),
        tenant_kind,
        fields,
        actions,
        related,
        metrics,
        aggregates,
        import,
        list_columns,
        row_buttons,
        row_button_look,
        reorder,
        list_shape,
        export_columns,
        quick_filters,
    })
}
