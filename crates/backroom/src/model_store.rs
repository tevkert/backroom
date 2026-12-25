//! `ModelStore<M>`: a `ResourceStore` over a `laravel` model.
//!
//! * Rows are projected from `M::META.columns[i].value(&row)` for declared fields only, so models
//!   need no `Serialize` impl and undeclared columns (password hashes, secrets) never leave the
//!   store.
//! * `FilterExpr` compiles into parameterized `laravel::db::Condition`s; any column absent from
//!   `M::META.columns` is rejected.
//! * Writes go exclusively through typed `Fill` inputs (`with_create` / `with_update`), so model
//!   hooks, `PasswordHash`, and `Encrypted` columns are never bypassed.

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::Arc;

use futures::future::BoxFuture;
use laravel::db::{self, Condition, Expr, Value as DbValue, col};
use laravel::model::{Fill, Model};
use laravel::validation::{Validate, ValidationError};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::model_shim;
use crate::resource::{
    AggregateOp, AggregateRows, Bucket, BucketSpec, CheckedTargets, CountQuery, Group, GroupSpec, KeyedBucket,
    ListMembership, ListPage, ListQuery, RelationSide, RelationSideRequest, RelationTerms, ResourceStore, Row, Search,
    StoreCapabilities, Total,
};
use crate::schema::{FieldDef, FieldType, SearchMode};
use crate::security::{ColumnOp, FilterExpr, FilterValue};

mod decimal;

type CreateFn<M> = Arc<dyn Fn(Row) -> BoxFuture<'static, Result<M, BackroomError>> + Send + Sync>;
type UpdateFn<M> = Arc<dyn for<'a> Fn(&'a mut M, Row) -> BoxFuture<'a, Result<(), BackroomError>> + Send + Sync>;

/// A computed field's value from a state row (`None` when a read doesn't decode).
pub(crate) type ComputeFn = Arc<dyn Fn(&Map<String, Value>) -> Option<Value> + Send + Sync>;

/// A computed field the store fills on request.
#[derive(Clone)]
pub(crate) struct Computed {
    pub(crate) name: String,
    pub(crate) compute: ComputeFn,
    /// Logged once per field when the closure panics or a read doesn't decode.
    pub(crate) logged: Arc<std::sync::atomic::AtomicBool>,
}

/// The trash slot of the shared read constructor. The plain read path never reads trash
/// state, so every store it builds has [`TrashSlot::None`]; soft-delete modes set their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TrashSlot {
    /// No soft-delete column: nothing to exclude.
    #[default]
    None,
    /// The soft-delete column: `ctx.trashed()` decides what reads see (live rows by default).
    Column(&'static str),
}

impl TrashSlot {
    /// The condition the slot adds for `ctx`, if any: `IS NULL` for live rows (the default),
    /// nothing for `with`, `IS NOT NULL` for `only`. With `alias`, the column is qualified by it.
    fn condition(&self, ctx: &AdminContext, alias: Option<&str>) -> BackroomResult<Option<Condition>> {
        use crate::context::Trashed;

        match self {
            Self::None => Ok(None),
            Self::Column(column) => Ok(match ctx.trashed() {
                Trashed::Without => Some(at(alias, column).is_null()),
                Trashed::With => None,
                Trashed::Only => Some(at(alias, column).is_not_null()),
            }),
        }
    }
}

/// A store backed by the model `M`.
pub struct ModelStore<M: Model> {
    fields: Vec<FieldDef>,
    create: Option<CreateFn<M>>,
    update: Option<UpdateFn<M>>,
    delete: bool,
    /// The resource's static base clause (`ModelResource::base_query`), compiled per query.
    base: Option<FilterExpr>,
    trash: TrashSlot,
    /// Each relation field's storage kind, captured before its kind became `Relation`.
    key_kinds: BTreeMap<String, FieldType>,
    /// Every model column's kind from `#[derive(Admin)]`, declared as a field or not.
    columns: BTreeMap<String, FieldType>,
    /// A hand-written store's relation fields: each target key's kind, linked at boot.
    linked: std::sync::OnceLock<BTreeMap<String, FieldType>>,
    /// The table's columns MySQL or MariaDB sorts by their declared order (`ENUM`, `SET`), per
    /// connection and database the model was read through, read from the catalog the first time a
    /// list there asks for a bound.
    declared_order: std::sync::Mutex<DeclaredOrder>,
    scales: tokio::sync::OnceCell<BTreeMap<String, Option<u32>>>,
    computed: Vec<Computed>,
    /// Sets the soft-delete column through the model (its `updating` hooks run).
    stamp_trash: Option<UpdateFn<M>>,
    /// The columns the model's own Rust types prove can't hold `NULL` (not `Option<T>`): filled
    /// only for a derived model's store, so a field reused or renamed on another model's store
    /// never carries this guarantee across. Empty means unknown.
    not_null: Arc<std::collections::BTreeSet<&'static str>>,
    _model: PhantomData<fn() -> M>,
}

impl<M: Model> ModelStore<M> {
    /// A read-only store exposing `fields` (list, get, count, and export only).
    pub fn read_only(fields: Vec<FieldDef>) -> Self {
        Self {
            fields,
            create: None,
            update: None,
            delete: false,
            base: None,
            trash: TrashSlot::None,
            key_kinds: BTreeMap::new(),
            columns: BTreeMap::new(),
            linked: std::sync::OnceLock::new(),
            declared_order: std::sync::Mutex::default(),
            scales: Default::default(),
            computed: Vec::new(),
            stamp_trash: None,
            not_null: Arc::default(),
            _model: PhantomData,
        }
    }

    /// A static base clause for a hand-written resource's store (resource files use
    /// `ModelResource::base_query`). Not checked at boot: a clause that doesn't compile fails each
    /// read before any SQL runs.
    #[doc(hidden)]
    #[must_use]
    pub fn with_base_query(mut self, base: FilterExpr) -> Self {
        self.base = Some(base);
        self
    }

    /// Sets the static base clause, the relation storage kinds, every column's kind, and the
    /// computed fields of a derived resource.
    pub(crate) fn with_derived(
        mut self,
        base: Option<FilterExpr>,
        key_kinds: BTreeMap<String, FieldType>,
        columns: BTreeMap<String, FieldType>,
        computed: Vec<Computed>,
    ) -> Self {
        self.base = base;
        self.key_kinds = key_kinds;
        self.columns = columns;
        self.computed = computed;
        self
    }

    /// The conditions every read starts from, in order: the trash slot, then the base clause.
    /// With `alias`, every column is qualified by it (a relation subquery's target).
    fn base_conditions(&self, ctx: &AdminContext, alias: Option<&str>) -> BackroomResult<Vec<Condition>> {
        let mut conditions = Vec::new();
        if let Some(trash) = self.trash.condition(ctx, alias)? {
            conditions.push(trash);
        }
        if let Some(base) = &self.base {
            conditions.push(self.compile(base, alias)?);
        }
        Ok(conditions)
    }

    /// The one constructor every read goes through: the model's table and connection, the trash
    /// slot, then the base clause. A compile error propagates and no SQL is issued.
    fn query(&self, ctx: &AdminContext) -> BackroomResult<laravel::db::Builder<M>> {
        let mut query = model_shim::query::<M>();
        for condition in self.base_conditions(ctx, None)? {
            query = query.filter(condition);
        }
        Ok(query)
    }

    /// [`query`](Self::query) with `filter` (the scope and the user filter, already ANDed) and the
    /// search.
    fn filtered(
        &self,
        ctx: &AdminContext,
        filter: Option<&FilterExpr>,
        search: Option<&Search>,
    ) -> BackroomResult<laravel::db::Builder<M>> {
        self.filtered_with(ctx, filter, search, None)
    }

    /// [`filtered`](Self::filtered), with a relation search's alternatives ORed into the
    /// search.
    fn filtered_with(
        &self,
        ctx: &AdminContext,
        filter: Option<&FilterExpr>,
        search: Option<&Search>,
        terms: Option<&RelationTerms>,
    ) -> BackroomResult<laravel::db::Builder<M>> {
        let mut query = self.query(ctx)?;
        let related = terms.map_or(&[][..], |terms| terms.predicates.as_slice());
        if let Some(filter) = filter {
            query = query.filter(self.compile_with(filter, None, related)?);
        }
        if let Some(search) = search.filter(|search| !search.term.is_empty()) {
            query = query.filter(self.search_condition(search, terms)?);
        }
        if let Some(membership) = terms.and_then(|terms| terms.membership.as_ref()) {
            query = query.filter(membership.clone());
        }
        Ok(query)
    }

    /// [`filtered_with`](Self::filtered_with) over a resource list's rows, as
    /// `count_related` reads them.
    fn members(&self, ctx: &AdminContext, membership: &ListMembership) -> BackroomResult<laravel::db::Builder<M>> {
        self.filtered_with(
            ctx,
            membership.filter.as_ref(),
            membership.search.as_ref(),
            Some(&membership.terms),
        )
    }

    /// `op` over `column` of the rows `query` reads (counts go through `count`).
    async fn aggregate_on(
        &self,
        query: laravel::db::Builder<M>,
        op: AggregateOp,
        column: String,
    ) -> BackroomResult<Option<Value>> {
        let kind = self
            .fields
            .iter()
            .find(|field| field.name == column)
            .map(|field| field.kind.clone())
            .ok_or(BackroomError::Unsupported("aggregate"))?;
        let column = Self::column(&column)?;
        if op == AggregateOp::Sum
            && matches!(kind, FieldType::Decimal)
            && let Some(sum) = self
                .exact_sum(column, async |proof| {
                    let (kind, digits, bad) = query
                        .clone()
                        .select_column(proof.select())
                        .get::<(String, Option<String>, i64)>()
                        .await
                        .ok()?
                        .into_iter()
                        .next()?;
                    proof.value(&kind, digits, bad)
                })
                .await
        {
            return Ok(sum);
        }
        // `COUNT(DISTINCT ..)`, exact on MySQL text; never a min or max below.
        if op == AggregateOp::CountDistinct {
            let driver = crate::relations::plan::driver(M::META.connection)?;
            let collation = if crate::grouped_sql::is_text(&kind) {
                crate::grouped_sql::exact_collation(M::META.connection).await?
            } else {
                None
            };
            let raw = crate::model_store_grouped::distinct(driver, column, &kind, collation)?;
            let found: Vec<(i64,)> = query.select_column(raw).get().await?;
            return Ok(Some(Value::from(found.first().map_or(0, |(count,)| *count))));
        }
        Ok(match (op, kind) {
            // Counts go through `count`; this only aggregates a column.
            (AggregateOp::Count, _) => return Err(BackroomError::Unsupported("aggregate")),
            (AggregateOp::Avg, _) => query.avg(column).await?.map(Value::from),
            (op, FieldType::Integer) => match op {
                AggregateOp::Sum => query.sum::<i64>(column).await.map_err(sum_error)?,
                AggregateOp::Min => query.min::<i64>(column).await?,
                _ => query.max::<i64>(column).await?,
            }
            .map(Value::from),
            (op, FieldType::Float) => match op {
                AggregateOp::Sum => query.sum::<f64>(column).await?,
                AggregateOp::Min => query.min::<f64>(column).await?,
                _ => query.max::<f64>(column).await?,
            }
            .map(Value::from),
            (op, FieldType::Decimal) => match op {
                AggregateOp::Sum => query.sum::<laravel::numeric::Decimal>(column).await?,
                AggregateOp::Min => query.min::<laravel::numeric::Decimal>(column).await?,
                _ => query.max::<laravel::numeric::Decimal>(column).await?,
            }
            .map(|value| Value::String(value.to_string())),
            _ => return Err(BackroomError::Unsupported("aggregate")),
        })
    }

    /// A `sum` reads `SUM(column)` and `COUNT(key)` in one select, so a concurrent write can't
    /// split "no rows" from "rows without values"; other aggregates don't need the count.
    async fn aggregate_rows_on(
        &self,
        query: laravel::db::Builder<M>,
        op: AggregateOp,
        column: String,
    ) -> BackroomResult<AggregateRows> {
        // A distinct count of 0 says whether any row matched (progress over no
        // rows has no value); a count only then.
        if op == AggregateOp::CountDistinct {
            let value = self.aggregate_on(query.clone(), op, column).await?;
            let rows = match value.as_ref().and_then(Value::as_u64) {
                Some(0) => Some(query.count().await?),
                _ => None,
            };
            return Ok((value, rows));
        }
        if op != AggregateOp::Sum {
            return Ok((self.aggregate_on(query, op, column).await?, None));
        }
        let kind = self
            .fields
            .iter()
            .find(|field| field.name == column)
            .map(|field| field.kind.clone())
            .ok_or(BackroomError::Unsupported("aggregate"))?;
        let column = Self::column(&column)?;
        if matches!(kind, FieldType::Decimal)
            && let Some(sum) = self
                .exact_sum(column, async |proof| {
                    let (kind, digits, bad, count) = query
                        .clone()
                        .select_column(proof.select())
                        .add_select([col(M::META.key.name()).count()])
                        .get::<(String, Option<String>, i64, i64)>()
                        .await
                        .ok()?
                        .into_iter()
                        .next()?;
                    Some((proof.value(&kind, digits, bad)?, Some(count.try_into().ok()?)))
                })
                .await
        {
            return Ok(sum);
        }
        let summed = query
            .select_column(col(column).sum())
            .add_select([col(M::META.key.name()).count()]);
        let rows = |count: i64| Some(u64::try_from(count).unwrap_or_default());
        Ok(match kind {
            FieldType::Integer => {
                let found: Vec<(Option<i64>, i64)> = summed.get().await.map_err(sum_error)?;
                let (sum, count) = found.into_iter().next().unwrap_or((None, 0));
                (sum.map(Value::from), rows(count))
            }
            FieldType::Float => {
                let found: Vec<(Option<f64>, i64)> = summed.get().await?;
                let (sum, count) = found.into_iter().next().unwrap_or((None, 0));
                (sum.map(Value::from), rows(count))
            }
            FieldType::Decimal => {
                let found: Vec<(Option<laravel::numeric::Decimal>, i64)> = summed.get().await?;
                let (sum, count) = found.into_iter().next().unwrap_or((None, 0));
                (sum.map(|sum| Value::String(sum.to_string())), rows(count))
            }
            _ => return Err(BackroomError::Unsupported("aggregate")),
        })
    }

    /// Whether the column `name` holds text in the database: a text or enum field, or a relation
    /// whose target key is text. MySQL compares such a column case-insensitively, so grouping by it
    /// uses the exact collation.
    fn text_key(&self, name: &str) -> bool {
        self.bind_kind(name).is_some_and(crate::grouped_sql::is_text)
    }

    /// The kind a value of column `name` binds as: a relation binds as its key's
    /// storage kind, or the target key's kind linked at boot; a column the resource doesn't declare
    /// as the model's kind. `None` (a hand-written store's undeclared column) keeps text as text.
    fn bind_kind(&self, name: &str) -> Option<&FieldType> {
        match self.field(name).map(|field| &field.kind) {
            Some(kind @ FieldType::Relation(_)) => Some(
                self.key_kinds
                    .get(name)
                    .or_else(|| self.columns.get(name))
                    .or_else(|| self.linked.get().and_then(|linked| linked.get(name)))
                    .unwrap_or(kind),
            ),
            Some(kind) => Some(kind),
            None => self.columns.get(name),
        }
    }

    /// One typed predicate per searchable field (by the field kind's search rule); a term no field takes
    /// matches nothing.
    fn search_condition(&self, search: &Search, terms: Option<&RelationTerms>) -> BackroomResult<Condition> {
        let related = terms.filter(|terms| terms.searched);
        if search.fields.is_empty() && related.is_none() {
            return Err(BackroomError::Forbidden("No searchable fields are available.".into()));
        }
        let term = search.term.as_str();
        let mut conditions = Vec::new();
        for name in &search.fields {
            let Some(field) = self.field(name) else {
                return Err(BackroomError::Forbidden(format!("Unknown column `{name}`.").into()));
            };
            if field.computed {
                for column in &field.search_in {
                    if let Some(source) = self.field(column) {
                        conditions.extend(self.search_one(source, term, None)?);
                    }
                }
            } else {
                conditions.extend(self.search_one(field, term, None)?);
            }
        }
        if let Some(terms) = related {
            conditions.extend(terms.search.iter().cloned());
        }
        Ok(db::any(conditions))
    }

    /// The predicate `field` contributes for `term`, or `None` when the term isn't a value of its
    /// kind (the field is then skipped, never compared as the wrong type). With `alias`, the column
    /// is qualified by it.
    fn search_one(&self, field: &FieldDef, term: &str, alias: Option<&str>) -> BackroomResult<Option<Condition>> {
        let column = at(alias, Self::column(&field.name)?);
        let kind = self.bind_kind(&field.name).unwrap_or(&field.kind);
        Ok(match kind {
            FieldType::String | FieldType::Text => Some(match field.search_mode {
                SearchMode::Auto | SearchMode::Contains => column.contains(term),
                SearchMode::Prefix => column.starts_with(term),
                SearchMode::Exact => column.eq(DbValue::Text(Some(term.to_owned().into()))),
            }),
            FieldType::Integer => term
                .parse::<i64>()
                .ok()
                .map(|int| column.eq(DbValue::BigInteger(Some(int)))),
            FieldType::Decimal => term
                .parse::<laravel::numeric::Decimal>()
                .ok()
                .map(|decimal| column.eq(DbValue::Decimal(Some(std::borrow::Cow::Owned(decimal))))),
            FieldType::Uuid => term
                .parse::<uuid::Uuid>()
                .ok()
                .map(|uuid| column.eq(DbValue::Uuid(Some(uuid)))),
            FieldType::Enum(values) => values
                .iter()
                .find(|value| {
                    value.eq_ignore_ascii_case(term)
                        || field
                            .option_label(value)
                            .is_some_and(|label| label.to_lowercase() == term.to_lowercase())
                })
                .map(|value| column.eq(DbValue::Text(Some(value.clone().into())))),
            FieldType::Relation(_) => coerce(&field.name, Some(kind), &FilterValue::Str(term.to_owned()))
                .ok()
                .flatten()
                .map(|value| column.eq(value)),
            _ => None,
        })
    }

    /// The `ORDER BY` of `sort` and its tie-breakers `then`, ending with the key in the sort's
    /// direction (so tied values never repeat or skip rows across pages).
    fn orders(
        &self,
        sort: Option<&crate::resource::Sort>,
        then: &[crate::resource::Sort],
    ) -> BackroomResult<Vec<laravel::db::Order>> {
        self.orders_placed(sort, then, true)
    }

    /// [`orders`](Self::orders), with each field's placement of `NULL`s only when `placed`: a
    /// read whose rows are all `NULL` or all values there orders the same without it. Every
    /// term orders in its own direction; the key comes once, last, unless a term ordered by it.
    fn orders_placed(
        &self,
        sort: Option<&crate::resource::Sort>,
        then: &[crate::resource::Sort],
        placed: bool,
    ) -> BackroomResult<Vec<laravel::db::Order>> {
        let key = M::META.key.name();
        let Some(sort) = sort else {
            return Ok(vec![col(key).desc()]);
        };
        let mut orders = Vec::new();
        let mut keyed = false;
        for term in std::iter::once(sort).chain(then) {
            let exprs: Vec<String> = match self.field(&term.field) {
                Some(field) if !field.sort_order.is_empty() => field.sort_order.clone(),
                _ => vec![term.field.clone()],
            };
            let nulls = self.field(&term.field).and_then(|field| field.nulls).filter(|_| placed);
            let driver = match nulls {
                Some(_) => Some(crate::relations::plan::driver(M::META.connection)?),
                None => None,
            };
            for expr in &exprs {
                let column = expr.split_once("->").map_or(expr.as_str(), |(column, _)| column);
                Self::column(column)?;
                orders.extend(null_placed(col(expr), term.descending, nulls, driver));
            }
            keyed |= exprs.iter().any(|expr| expr == key);
        }
        if !keyed {
            orders.push(if sort.descending {
                col(key).desc()
            } else {
                col(key).asc()
            });
        }
        Ok(orders)
    }

    /// The `ORDER BY` of a derived sort (its correlated rendering), then the key in the same
    /// direction; [`orders`](Self::orders) otherwise.
    fn orders_with(
        &self,
        sort: Option<&crate::resource::Sort>,
        then: &[crate::resource::Sort],
        terms: Option<&RelationTerms>,
    ) -> BackroomResult<Vec<laravel::db::Order>> {
        match terms.and_then(|terms| terms.sort.as_ref()) {
            Some((expr, descending)) => {
                let key = col(M::META.key.name());
                let nulls = sort
                    .and_then(|sort| self.field(&sort.field))
                    .and_then(|field| field.nulls);
                let driver = match nulls {
                    Some(_) => Some(crate::relations::plan::driver(M::META.connection)?),
                    None => None,
                };
                let mut orders = null_placed(expr.clone(), *descending, nulls, driver);
                orders.push(if *descending { key.desc() } else { key.asc() });
                Ok(orders)
            }
            None => self.orders(sort, then),
        }
    }

    /// A grouped list's order: the grouped column itself (empty values last in both directions),
    /// then the sort, then the key. A sort by the grouped column only sets the groups' direction:
    /// within a group the value is constant, so the key orders the rows.
    /// `collation` orders a text key exactly (MySQL's case-insensitive collations would interleave
    /// `ab` and `AB`, which the page's runs and the group counts tell apart).
    fn grouped_orders(
        &self,
        group: Option<&crate::resource::GroupOrder>,
        sort: Option<&crate::resource::Sort>,
        then: &[crate::resource::Sort],
        terms: Option<&RelationTerms>,
        collation: Option<&str>,
    ) -> BackroomResult<Vec<laravel::db::Order>> {
        let Some(group) = group else {
            return self.orders_with(sort, then, terms);
        };
        let column = Self::column(&group.field)?;
        let driver = crate::relations::plan::driver(M::META.connection)?;
        let key = match collation {
            Some(collation) => Expr::from(db::raw!(db::AssertSqlSafe(crate::grouped_sql::column(
                driver,
                column,
                Some(collation)
            )))),
            None => col(column),
        };
        let mut orders = null_placed(key, group.descending, Some(crate::schema::Nulls::Last), Some(driver));
        match sort {
            // Within a group the value is constant: the tie-breakers, then the key, order the rows.
            Some(sort) if sort.field == group.field && then.is_empty() => {
                let key = col(M::META.key.name());
                orders.push(if sort.descending { key.desc() } else { key.asc() });
            }
            _ => orders.extend(self.orders_with(sort, then, terms)?),
        }
        Ok(orders)
    }

    /// The ordered query of `q` under `scope` and a keyset `bound`, with relation terms when there
    /// are any, and its page and stride (the shared body of [`list`](ResourceStore::list),
    /// [`list_related`](ResourceStore::list_related) and
    /// [`list_keys_related`](ResourceStore::list_keys_related)).
    fn page_query(
        &self,
        ctx: &AdminContext,
        q: &ListQuery,
        scope: Option<FilterExpr>,
        terms: Option<&RelationTerms>,
        collation: Option<&str>,
        bound: Option<Condition>,
    ) -> BackroomResult<(laravel::db::Builder<M>, u64, u64)> {
        let filter = FilterExpr::and_opt(q.filter.clone(), scope);
        let mut query = self.filtered_with(ctx, filter.as_ref(), q.search.as_ref(), terms)?;
        // A bound's rows are all `NULL` or all values in the sort column, or the database places
        // its nulls natively (see `keyset`): the placement's `IS NULL` term would only keep an
        // index from giving the order.
        let orders = match bound {
            Some(bound) => {
                query = query.filter(bound);
                self.orders_placed(q.sort.as_ref(), &[], false)?
            }
            None => self.grouped_orders(q.group.as_ref(), q.sort.as_ref(), &q.then_sort, terms, collation)?,
        };
        for order in orders {
            query = query.order_by(order);
        }
        Ok((query, q.page.max(1), q.per_page.max(1)))
    }

    /// Reads one page of [`page_query`](Self::page_query): one extra row with `peek`, the rows
    /// past `after` with a keyset bound. A bound split in two (see [`keyset`](Self::keyset)) reads
    /// its first part, then the second only for the rows the first came short of, so the page and
    /// its extra row are the same rows one read would give.
    async fn read_page(
        &self,
        ctx: &AdminContext,
        q: &ListQuery,
        scope: Option<FilterExpr>,
        terms: Option<&RelationTerms>,
    ) -> BackroomResult<ListPage<Value>> {
        let collation = match &q.group {
            Some(group) if self.text_key(&group.field) => {
                crate::grouped_sql::exact_collation(M::META.connection).await?
            }
            _ => None,
        };
        let driver = crate::relations::plan::driver(M::META.connection)?;
        let ordered = match (q.bounds || q.after.is_some()) && self.bounds_text(q.sort.as_ref()) {
            true => {
                // The page's own query compiles first: one that can't (a base clause naming an
                // unknown column, say) issues no SQL at all.
                let (_compiled, _, _) = self.page_query(ctx, q, scope.clone(), terms, collation, None)?;
                self.declared_order(driver).await?
            }
            false => Arc::default(),
        };
        let bounds = match &q.after {
            Some(after) => {
                // A bound holds one sort column's value: it can't follow tie-breakers.
                if terms.is_some_and(|terms| terms.sort.is_some()) || q.group.is_some() || !q.then_sort.is_empty() {
                    return Err(BackroomError::Forbidden(
                        "This resource can't apply that keyset.".into(),
                    ));
                }
                self.keyset(q.sort.as_ref(), after, &ordered)?
                    .into_iter()
                    .map(Some)
                    .collect()
            }
            None => vec![None],
        };
        // Only a page a cursor or an export chunk follows from reads its bounds.
        let captured = match q.bounds && q.then_sort.is_empty() {
            true => self.captured(driver, q.sort.as_ref()),
            false => Vec::new(),
        };
        let mut models = Vec::new();
        let mut stored = Vec::new();
        let mut shape = (q.page.max(1), q.per_page.max(1));
        for bound in bounds {
            let (query, page, per_page) = self.page_query(ctx, q, scope.clone(), terms, collation, bound)?;
            shape = (page, per_page);
            let offset = if q.after.is_some() {
                0
            } else {
                (page - 1).saturating_mul(per_page)
            };
            let limit = if q.peek { per_page + 1 } else { per_page };
            let wanted = limit.saturating_sub(models.len() as u64);
            if wanted == 0 {
                break;
            }
            let query = query.offset(offset).limit(wanted);
            if captured.is_empty() {
                models.extend(query.get().await.map_err(sum_error)?);
                continue;
            }
            // The page's rows and, in the same statement, the stored values its bounds carry.
            let qualified = |name: &str| col(format!("{}.{name}", M::META.table));
            let (first, rest) = M::META
                .columns
                .split_first()
                .ok_or(BackroomError::Unsupported("keyset"))?;
            let plain = query.select_column(qualified(first.name)).add_select(
                rest.iter()
                    .map(|column| qualified(column.name).alias(column.name))
                    .chain(captured.iter().flat_map(Capture::selections))
                    .collect::<Vec<_>>(),
            );
            for row in plain.into_query().select().await.map_err(sum_error)? {
                models.push(M::from_row(&row).map_err(sum_error)?);
                stored.push(captured.iter().map(|capture| capture.read(&row)).collect::<Vec<_>>());
            }
        }
        let (page, per_page) = shape;
        let mut bounds = Vec::new();
        if q.bounds && q.then_sort.is_empty() {
            bounds = self.bounds(
                q.sort.as_ref(),
                &models,
                &captured,
                &stored,
                &ordered,
                Self::time_precision()?,
            );
        }
        let data: Vec<Value> = models.iter().map(|model| self.row(model)).collect();
        let mut page = ListPage::new(data, page, per_page, None);
        page.bounds = bounds;
        Ok(page)
    }

    /// The columns of the model's table that MySQL and MariaDB sort by their declared order
    /// (`ENUM`, `SET`) but compare with a value by its text, so a bound on one doesn't follow the
    /// order: read from the catalog once per store (a change to a column's type is seen at the
    /// next start, as the models that read it are). None on the other databases.
    async fn declared_order(
        &self,
        driver: laravel::db::Driver,
    ) -> BackroomResult<Arc<std::collections::BTreeSet<String>>> {
        if !matches!(driver, laravel::db::Driver::MySql | laravel::db::Driver::MariaDb) {
            return Ok(Arc::default());
        }
        // The connection as this task resolves it (`using_connection` can point the default at
        // another), so a set read through one database never answers for another.
        let connection = match M::META.connection {
            Some(name) => laravel::db::connection(name)?,
            None => laravel::db::default_connection()?,
        };
        let place = (connection.name().to_owned(), configured_database(&connection));
        let cached = self
            .declared_order
            .lock()
            .ok()
            .and_then(|cache| cache.get(&place).cloned());
        if let Some(columns) = cached {
            return Ok(columns);
        }
        let (schema, table) = match M::META.table.split_once('.') {
            Some((schema, table)) => (Some(schema), table),
            None => (None, M::META.table),
        };
        let rows = connection
            .query(DECLARED_ORDER)
            .bind(DbValue::Text(schema.map(|schema| schema.to_owned().into())))
            .bind(DbValue::Text(Some(table.to_owned().into())))
            .select()
            .await
            .map_err(sum_error)?;
        let columns = rows
            .iter()
            .map(|row| row.try_get::<String>(0))
            .collect::<laravel::Result<std::collections::BTreeSet<_>>>()
            .map_err(sum_error)?;
        let columns = Arc::new(columns);
        if let Ok(mut cache) = self.declared_order.lock() {
            cache.entry(place).or_insert_with(|| Arc::clone(&columns));
        }
        Ok(columns)
    }

    /// Whether a bound in `sort`'s order holds a column the model reads as text (the key or the
    /// sort column), the only way a model reads an `ENUM` or `SET` column.
    fn bounds_text(&self, sort: Option<&crate::resource::Sort>) -> bool {
        let sort = sort.and_then(|sort| Self::column(&sort.field).ok());
        [Some(M::META.key.name()), sort].into_iter().flatten().any(|column| {
            matches!(
                self.bind_kind(column),
                None | Some(FieldType::String | FieldType::Text | FieldType::Enum(_))
            )
        })
    }

    /// The fractional digits of a second the model's connection binds a time with.
    fn time_precision() -> BackroomResult<u8> {
        let connection = match M::META.connection {
            Some(name) => laravel::db::connection(name)?,
            None => laravel::db::default_connection()?,
        };
        Ok(connection.configuration().time_precision)
    }

    /// The columns of a bound after a row of `sort`'s order that this database compares as stored
    /// rather than as the model reads them (see [`stored_bound`]): the key, then the sort column,
    /// selected after the model's columns.
    fn captured(&self, driver: laravel::db::Driver, sort: Option<&crate::resource::Sort>) -> Vec<Capture> {
        let key = M::META.key.name();
        let sort = sort
            .filter(|sort| sort.field != key)
            .and_then(|sort| Self::column(&sort.field).ok());
        // Aliases no model column has, so the model's own columns read as themselves.
        let mut prefix = String::from("backroom_bound_");
        while M::META
            .columns
            .iter()
            .any(|column| column.name.starts_with(prefix.as_str()))
        {
            prefix.insert(0, '_');
        }
        let mut at = M::META.columns.len();
        let mut captured = Vec::new();
        for column in [Some(key), sort].into_iter().flatten() {
            if !stored_bound(driver, self.bind_kind(column)) {
                continue;
            }
            captured.push(Capture {
                driver,
                column: column.to_owned(),
                qualified: format!("{}.{}", M::META.table, column),
                kind: self.bind_kind(column).cloned(),
                alias: format!("{prefix}{}", captured.len()),
                at,
            });
            at += Capture::width(driver);
        }
        captured
    }

    /// The keyset bound after each model: each column `captured` names as it read it stored, the
    /// others as the model holds them. `None` for a model whose bound wouldn't compare exactly: a
    /// column sorted by its declared order (`ordered`, a MySQL or MariaDB `ENUM` or `SET`, which a
    /// comparison with a value reads as text), a JSON column (the database compares the stored
    /// JSON, quoted text or a JSON type, never the scalar it holds), a stored cell that can't be
    /// one (a blob, a float that isn't finite), a float the JSON can't carry, or a time with more
    /// fractional digits than the connection binds (`precision`).
    fn bounds(
        &self,
        sort: Option<&crate::resource::Sort>,
        models: &[M],
        captured: &[Capture],
        stored: &[Vec<Option<Value>>],
        ordered: &std::collections::BTreeSet<String>,
        precision: u8,
    ) -> Vec<Option<crate::resource::Keyset>> {
        let key = M::META.key.name();
        let sort = sort
            .filter(|sort| sort.field != key)
            .map(|sort| Self::column(&sort.field).unwrap_or(&sort.field));
        let value = |index: usize, model: &M, column: &str| -> Option<Value> {
            if ordered.contains(column) {
                return None;
            }
            let held = (M::META.columns.iter().find(|field| field.name == column)?.value)(model);
            if matches!(held, DbValue::Json(_)) {
                return None;
            }
            if let Some(at) = captured.iter().position(|capture| capture.column == column) {
                return stored.get(index)?.get(at)?.clone();
            }
            match held {
                DbValue::Double(Some(float)) if !float.is_finite() => return None,
                DbValue::Real(Some(float)) if !float.is_finite() => return None,
                _ => {}
            }
            let listed = bound_json(&held);
            if !listed.is_null() {
                listed_bound(self.bind_kind(column), &listed, precision)?;
            }
            Some(listed)
        };
        models
            .iter()
            .enumerate()
            .map(|(index, model)| {
                let key = value(index, model, key)?;
                let sorted = match sort {
                    Some(column) => Some(value(index, model, column)?),
                    None => None,
                };
                Some(crate::resource::Keyset::stored(sorted, key))
            })
            .collect()
    }

    /// The keyset bound `after` in the order of `sort`, where `(sort > v) OR (sort = v AND key > k)`
    /// (flipped for descending) is the core and `key > k` alone bounds a key sort.
    ///
    /// A sort column can hold `NULL`s, which the `ORDER BY` places first or last (natively or by
    /// `FieldDef::nulls`) and which no comparison matches: a bound on a value lets the nulls after
    /// it through, and a bound on a `NULL` (`Some(Value::Null)`) walks the remaining nulls by key,
    /// then lets every value after them through. Only a column the model's Rust types prove
    /// non-null drops the nulls' arm. The core also carries a redundant `sort >= v`, so the
    /// database can range-search an index on the sort column.
    ///
    /// SQLite and PostgreSQL scan the whole index for a bound whose nulls' arm is an `OR` (a value
    /// with the nulls after it, a `NULL` with the values after it), where each arm alone is a
    /// range search; MySQL and MariaDB range-search the `OR`. A placement the database doesn't
    /// follow natively adds an `IS NULL` order term, which no plain index serves. So the bound
    /// comes back as its two arms, in the order the rows follow, for
    /// [`read_page`](Self::read_page) to read one after the other, except under a native
    /// placement on MySQL and MariaDB. Each read then holds only `NULL`s or only values in the
    /// sort column, or has no `IS NULL` term to begin with, and orders without one.
    ///
    /// A bound this store can't apply as given (a value that doesn't bind exactly, as `bounds`
    /// declines to give one, or a column sorted by its declared order, `ordered`) is refused as
    /// the list cursor that carried it, a cursor minted before the store's settings changed.
    fn keyset(
        &self,
        sort: Option<&crate::resource::Sort>,
        after: &crate::resource::Keyset,
        ordered: &std::collections::BTreeSet<String>,
    ) -> BackroomResult<Vec<Condition>> {
        let key = M::META.key.name();
        let descending = sort.is_none_or(|sort| sort.descending);
        let precision = Self::time_precision()?;
        let refused = || BackroomError::invalid_field("cursor", msg!("refusal.cursor_invalid"));
        let bind = |name: &str, value: &Value| -> BackroomResult<DbValue<'static>> {
            if value.is_null() {
                return Err(refused());
            }
            listed_bound(self.bind_kind(name), value, precision).ok_or_else(refused)
        };
        let driver = crate::relations::plan::driver(M::META.connection)?;
        // A bound this store gave (`ListPage::bounds`) holds the stored value of each column it
        // reads as stored, which binds as it is; anything else binds as a listed value.
        let bind_bound = |name: &str, value: &Value| -> BackroomResult<DbValue<'static>> {
            if ordered.contains(name) {
                return Err(refused());
            }
            match as_stored(value) {
                Some(stored) if after.stored && stored_bound(driver, self.bind_kind(name)) => Ok(stored),
                _ => bind(name, value),
            }
        };
        let key_value = bind_bound(key, &after.key)?;
        let (Some(sort), Some(value)) = (sort.filter(|sort| sort.field != key), &after.value) else {
            return Ok(vec![keyset_predicate(key, key_value, None, descending)]);
        };
        let column = Self::column(&sort.field)?;
        // Checked before the value: a bound on a `NULL` binds nothing, but its column must still
        // sort as the comparison reads it.
        if ordered.contains(column) {
            return Err(refused());
        }
        let nulls = self.field(&sort.field).and_then(|field| field.nulls);
        let placed = nulls_first(driver, descending, nulls);
        let bound = SortBound {
            column,
            value: match value {
                Value::Null => None,
                value => Some(bind_bound(column, value)?),
            },
            nulls_first: placed,
            not_null: self.not_null.contains(column),
        };
        let split = matches!(driver, laravel::db::Driver::Sqlite | laravel::db::Driver::Postgres)
            || placed != nulls_first(driver, descending, None);
        Ok(keyset_phases(key, key_value, bound, descending, split))
    }

    /// Enables `create` through the typed fill input `C` (e.g. a `#[laravel::input(fills = M)]`
    /// struct). Input is deserialized and validated before the model is created.
    #[must_use]
    pub fn with_create<C>(mut self) -> Self
    where
        C: DeserializeOwned + Validate + Fill<M> + Send + Sync + 'static,
    {
        self.create = Some(Arc::new(|row: Row| {
            Box::pin(async move {
                let input: C = decode_input(row)?;
                validate_input(&input).await?;
                model_shim::create_fill::<M>(input).await.map_err(write_error)
            })
        }));
        self
    }

    /// Enables `update` through the typed fill input `U` (use `Sometimes<T>` fields for partial
    /// updates).
    #[must_use]
    pub fn with_update<U>(mut self) -> Self
    where
        U: DeserializeOwned + Validate + Fill<M> + Send + Sync + 'static,
    {
        self.update = Some(Arc::new(|model: &mut M, row: Row| {
            Box::pin(async move {
                let input: U = decode_input(row)?;
                validate_input(&input).await?;
                model_shim::update_fill(model, input).await.map_err(write_error)
            })
        }));
        self
    }

    /// A store for a `#[derive(Admin)]` model: writes go column by column through the model's
    /// typed write function (so model hooks, `PasswordHash`, and `Encrypted` columns still run),
    /// mapping the API's column names to Rust fields with `rust_fields`.
    pub(crate) fn derived(
        fields: Vec<FieldDef>,
        rust_fields: Vec<(&'static str, &'static str)>,
        create: bool,
        update: bool,
        delete: bool,
    ) -> Self
    where
        M: crate::model_resource::AdminModel,
    {
        let rust_fields: Arc<[(&'static str, &'static str)]> = rust_fields.into();
        let mut store = Self::read_only(fields);
        store.not_null = Arc::new(crate::model_resource::infer::not_null_columns::<M>());
        if create {
            let rust_fields = Arc::clone(&rust_fields);
            store.create = Some(Arc::new(move |row: Row| {
                let rust_fields = Arc::clone(&rust_fields);
                Box::pin(async move {
                    let mut builder = model_shim::create_builder::<M>();
                    for (column, value) in row {
                        builder = write_column::<M, _>(builder, &rust_fields, &column, value)?;
                    }
                    builder.await.map_err(write_error)
                })
            }));
        }
        if update {
            store.update = Some(Arc::new(move |model: &mut M, row: Row| {
                let rust_fields = Arc::clone(&rust_fields);
                Box::pin(async move {
                    let mut builder = model_shim::update_builder(model);
                    for (column, value) in row {
                        builder = write_column::<M, _>(builder, &rust_fields, &column, value)?;
                    }
                    builder.await.map_err(write_error)
                })
            }));
        }
        store.delete = delete;
        store
    }

    /// Makes `column` (a nullable timestamp) the soft-delete column of a derived model: reads see
    /// live rows unless the context asks for trash, `row()` always carries it, and `trash` /
    /// `restore` set it through the model's typed write function.
    pub(crate) fn with_soft_deletes(
        mut self,
        column: &'static str,
        rust_fields: &[(&'static str, &'static str)],
    ) -> Self
    where
        M: crate::model_resource::AdminModel,
    {
        let rust_fields: Arc<[(&'static str, &'static str)]> = rust_fields.into();
        self.trash = TrashSlot::Column(column);
        self.stamp_trash = Some(Arc::new(move |model: &mut M, row: Row| {
            let rust_fields = Arc::clone(&rust_fields);
            Box::pin(async move {
                let mut builder = model_shim::update_builder(model);
                for (column, value) in row {
                    builder = write_column::<M, _>(builder, &rust_fields, &column, value)?;
                }
                builder.await.map_err(write_error)
            })
        }));
        self
    }

    /// The soft-delete column, if the model has one.
    const fn trash_column(&self) -> Option<&'static str> {
        match self.trash {
            TrashSlot::Column(column) => Some(column),
            TrashSlot::None => None,
        }
    }

    /// Locks the row with key `id` in `mode` inside `scope`, sets the soft-delete column to
    /// `value`, and verifies the new state against the locked key (re-read with trash visible and
    /// no scope). Returns the persisted row.
    async fn set_trash(
        &self,
        ctx: &AdminContext,
        id: &str,
        scope: Option<&FilterExpr>,
        mode: crate::context::Trashed,
        value: Value,
    ) -> Result<Value, BackroomError> {
        let (Some(column), Some(stamp)) = (self.trash_column(), &self.stamp_trash) else {
            return Err(BackroomError::Unsupported("soft deletes"));
        };
        let locked = ctx.with_trashed(mode);
        let mut model = self
            .scoped_key_query(&locked, id, scope)?
            .lock_for_update()
            .first()
            .await?
            .ok_or(BackroomError::NotFound)?;
        let expect_trashed = !value.is_null();
        let mut row = Row::new();
        row.insert(column.to_owned(), value);
        stamp(&mut model, row).await?;
        let both = ctx.with_trashed(crate::context::Trashed::With);
        let fresh = self.scoped_key_query(&both, id, None)?.first().await?;
        let fresh = fresh.map(|model| self.row(&model));
        match fresh {
            Some(row) if row.get(column).is_some_and(|value| !value.is_null()) == expect_trashed => Ok(row),
            _ => Err(BackroomError::Internal(
                "the model's hooks kept the record from changing state".to_owned(),
            )),
        }
    }

    /// Enables `delete` (through the model, so its hooks run).
    #[must_use]
    pub const fn with_delete(mut self) -> Self {
        self.delete = true;
        self
    }

    fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// The `M::META` column named `name`, or a `403` (unknown columns never reach SQL).
    fn column(name: &str) -> Result<&'static str, BackroomError> {
        M::META
            .columns
            .iter()
            .find(|column| column.name == name)
            .map(|column| column.name)
            .ok_or_else(|| BackroomError::Forbidden(format!("Unknown column `{name}`.").into()))
    }

    /// Compiles a `FilterExpr` into a parameterized condition.
    ///
    /// With `alias` (a relation subquery's target), every transparent operand's column is
    /// qualified by it, and every opaque operand `X` is isolated as `alias.key IN (SELECT key FROM
    /// T WHERE X)`: the inner `FROM` has only `T`, under its real name, so `X` means what it
    /// means in `T`'s own list. Without one, the SQL is exactly what it always was.
    fn compile(&self, expr: &FilterExpr, alias: Option<&str>) -> Result<Condition, BackroomError> {
        self.compile_with(expr, alias, &[])
    }

    /// [`compile`](Self::compile), with each relation predicate replaced by its condition
    /// in `related`, which the kernel planned and rendered (`EXISTS (..)`, correlated with this
    /// table or `alias`). A relation predicate not in `related` is refused: no store compiles one
    /// on its own.
    fn compile_with(
        &self,
        expr: &FilterExpr,
        alias: Option<&str>,
        related: &[(FilterExpr, Condition)],
    ) -> Result<Condition, BackroomError> {
        let bind =
            |name: &str, value: &FilterValue| -> Result<(&'static str, Option<DbValue<'static>>), BackroomError> {
                let column = Self::column(name)?;
                Ok((column, coerce(name, self.bind_kind(name), value)?))
            };
        Ok(match expr {
            FilterExpr::Eq { col: name, val } => match bind(name, val)? {
                (column, None) => at(alias, column).is_null(),
                (column, Some(value)) => at(alias, column).eq(value),
            },
            FilterExpr::Ne { col: name, val } => match bind(name, val)? {
                (column, None) => at(alias, column).is_not_null(),
                (column, Some(value)) => at(alias, column).ne(value),
            },
            FilterExpr::In { col: name, vals } => {
                let column = Self::column(name)?;
                let kind = self.bind_kind(name);
                let values: Vec<DbValue<'static>> = vals
                    .iter()
                    .map(|value| {
                        coerce(name, kind, value)?
                            .ok_or_else(|| BackroomError::invalid_field(name.clone(), "`in` lists can't hold null."))
                    })
                    .collect::<Result<_, _>>()?;
                if values.is_empty() {
                    return Err(BackroomError::Forbidden("Empty `in` lists are rejected.".into()));
                }
                at(alias, column).is_in(values)
            }
            FilterExpr::Gt { col: name, val } => ordered(bind(name, val)?, |c, v| at(alias, c).gt(v))?,
            FilterExpr::Gte { col: name, val } => ordered(bind(name, val)?, |c, v| at(alias, c).ge(v))?,
            FilterExpr::Lt { col: name, val } => ordered(bind(name, val)?, |c, v| at(alias, c).lt(v))?,
            FilterExpr::Lte { col: name, val } => ordered(bind(name, val)?, |c, v| at(alias, c).le(v))?,
            FilterExpr::Contains { col: name, val } => at(alias, Self::column(name)?).contains(val),
            FilterExpr::IsNull { col: name, is_null } => {
                let column = at(alias, Self::column(name)?);
                if *is_null {
                    column.is_null()
                } else {
                    column.is_not_null()
                }
            }
            FilterExpr::And(items) | FilterExpr::Or(items) => {
                if items.is_empty() {
                    return Err(BackroomError::Forbidden("Empty scope expressions are rejected.".into()));
                }
                let conditions = items
                    .iter()
                    .map(|item| self.compile_with(item, alias, related))
                    .collect::<Result<Vec<_>, _>>()?;
                if matches!(expr, FilterExpr::And(_)) {
                    db::all(conditions)
                } else {
                    db::any(conditions)
                }
            }
            FilterExpr::Sql(sql) => {
                if sql.reads().is_empty() && sql.symbolic_rule().is_none() {
                    return Err(BackroomError::Forbidden(
                        "An opaque condition must declare the columns it reads."
                            .to_owned()
                            .into(),
                    ));
                }
                for read in sql.reads() {
                    Self::column(read)?;
                }
                match alias {
                    None => sql.condition().clone(),
                    Some(alias) => {
                        let key = M::META.key.name();
                        let isolated = db::table(M::META.table).select([key]).filter(sql.condition().clone());
                        at(Some(alias), key).is_in(isolated)
                    }
                }
            }
            FilterExpr::Columns { left, op, right } => {
                // Every clause reaching the store compiles here (and boot compiles the static
                // ones), so a developer's comparison of two columns that don't compare the same
                // way on every database is refused once, here.
                if let Some(problem) = crate::security::columns::incomparable(self.field(left), *op, self.field(right))
                {
                    tracing::error!(%problem, "backroom: a clause compares columns that don't compare");
                    return Err(BackroomError::Forbidden(crate::i18n::msg!(
                        "refusal.columns_compare",
                        problem = problem
                    )));
                }
                let (left, right) = (at(alias, Self::column(left)?), at(alias, Self::column(right)?));
                match op {
                    ColumnOp::Eq => left.eq(right),
                    ColumnOp::Ne => left.ne(right),
                    ColumnOp::Lt => left.lt(right),
                    ColumnOp::Lte => left.le(right),
                    ColumnOp::Gt => left.gt(right),
                    ColumnOp::Gte => left.ge(right),
                }
            }
            FilterExpr::Related { .. } => related
                .iter()
                .find(|(node, _)| node == expr)
                .map(|(_, condition)| condition.clone())
                .ok_or_else(|| BackroomError::Forbidden("This resource can't apply that filter.".into()))?,
        })
    }

    /// Whether `expr` compiles for this store (a boot check; no SQL runs).
    pub(crate) fn check_compiles(&self, expr: &FilterExpr) -> Result<(), BackroomError> {
        // Relation predicates are the target's to compile (`relations::check` resolves them
        // and refuses them where they can't go); here they stand for any condition.
        let related: Vec<(FilterExpr, Condition)> = expr
            .related_nodes()
            .into_iter()
            .map(|node| (node.clone(), db::all(Vec::<Condition>::new())))
            .collect();
        self.compile_with(expr, None, &related).map(drop)
    }

    fn compile_opt(&self, expr: Option<&FilterExpr>) -> Result<Option<Condition>, BackroomError> {
        expr.map(|expr| self.compile(expr, None)).transpose()
    }

    /// The row with key `id` inside `scope`. Scope compilation errors propagate as-is; only an
    /// unparseable key is `NotFound`.
    fn scoped_key_query(
        &self,
        ctx: &AdminContext,
        id: &str,
        scope: Option<&FilterExpr>,
    ) -> Result<laravel::db::Builder<M>, BackroomError> {
        let mut query = self.query(ctx)?;
        let scope = self.compile_opt(scope)?;
        let key = parse_key::<M::Key>(id)?;
        query = query.filter(col(M::META.key.name()).eq(key));
        if let Some(scope) = scope {
            query = query.filter(scope);
        }
        Ok(query)
    }

    /// Projects a model onto its declared fields (plus the key), as JSON.
    fn row(&self, model: &M) -> Value {
        let key = M::META.key.name();
        let mut row = Map::new();
        for column in M::META.columns {
            // The key and the soft-delete column (the trash marker) are always in the state row; the
            // kernel's projection strips them for actors who can't read them.
            if column.name == key
                || Some(column.name) == self.trash_column()
                || self.field(column.name).is_some_and(|field| !field.is_write_only())
            {
                row.insert(column.name.to_owned(), db_value_to_json(&(column.value)(model)));
            }
        }
        Value::Object(row)
    }

    /// The model with key `id`, for a declared write hook: read through the store's query
    /// constructor (so the base clause and the trash slot apply), with no actor scope. Called
    /// inside the write's transaction, after the row was authorized and locked.
    pub(crate) async fn typed_by_key(&self, ctx: &AdminContext, id: &str) -> Result<Option<M>, BackroomError> {
        match self.scoped_key_query(ctx, id, None) {
            Err(BackroomError::NotFound) => Ok(None),
            query => Ok(query?.first().await?),
        }
    }

    fn key_string(model: &M) -> String {
        M::META.key.get(model).to_string()
    }

    /// Fails with `403` (rolling back the surrounding transaction) unless the row with `id`
    /// satisfies `scope` and the base clause (checked whenever either exists).
    async fn assert_in_scope(
        &self,
        ctx: &AdminContext,
        id: &str,
        scope: Option<&FilterExpr>,
    ) -> Result<(), BackroomError> {
        #[cfg(feature = "testing")]
        crate::testing::write_step(crate::testing::WriteStep::AssertInScope);
        if scope.is_none() && self.base.is_none() && self.trash == TrashSlot::None {
            return Ok(());
        }
        let visible = self.scoped_key_query(ctx, id, scope)?.exists().await?;
        if visible {
            Ok(())
        } else {
            Err(BackroomError::Forbidden(msg!("refusal.leaves_scope")))
        }
    }
}

/// An integer `SUM` that doesn't fit in an `i64` is a clean, traced item error, never a wrong
/// number; any other error passes through. SQLite raises "integer overflow"; PostgreSQL and MySQL
/// sum integers as a decimal, which laravel then refuses to decode as an `i64`.
pub(crate) fn sum_error(error: laravel::Error) -> BackroomError {
    let text = error.to_string();
    if text.contains("integer overflow") || text.contains("doesn't fit in an i64") {
        BackroomError::invalid("The sum is too large to show exactly.")
    } else {
        BackroomError::from(error)
    }
}

impl<M: Model> ResourceStore for ModelStore<M> {
    fn capabilities(&self) -> StoreCapabilities {
        let writable = self.create.is_some() || self.update.is_some() || self.delete;
        StoreCapabilities {
            read_only: !writable,
            create: self.create.is_some(),
            update: self.update.is_some(),
            delete: self.delete,
            sortable: true,
            filterable: true,
            searchable: true,
            paginate: true,
            count: true,
            aggregate: true,
            list_keys: true,
        }
    }

    /// A page of rows, without a total (the kernel asks [`count_matching`] for one). With
    /// `peek`, one extra row at the requested stride; with `after`, the rows past that bound.
    ///
    /// [`count_matching`]: ResourceStore::count_matching
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { self.read_page(ctx, &q, scope, None).await })
    }

    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "get", false);
        Box::pin(async move {
            let query = match self.scoped_key_query(ctx, &id, scope.as_ref()) {
                Err(BackroomError::NotFound) => return Ok(None),
                query => query?,
            };
            Ok(query.first().await?.map(|model| self.row(&model)))
        })
    }

    fn get_for_update<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "get_for_update", true);
        Box::pin(async move {
            let query = match self.scoped_key_query(ctx, &id, scope.as_ref()) {
                Err(BackroomError::NotFound) => return Ok(None),
                query => query?,
            };
            Ok(query.lock_for_update().first().await?.map(|model| self.row(&model)))
        })
    }

    /// The per-key path's results, 500 keys per statement: the base clause and the scope compile
    /// first (their errors are the per-key path's), a key that doesn't parse is `None`, and each
    /// row lands at every position of its key.
    fn get_many<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: &'a [String],
        scope: Option<FilterExpr>,
        lock: bool,
    ) -> BoxFuture<'a, Result<Vec<Option<Value>>, BackroomError>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "get_many", lock);
        Box::pin(async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let base = self.query(ctx)?;
            let scope = self.compile_opt(scope.as_ref())?;
            let keys: Vec<Option<M::Key>> = ids.iter().map(|id| parse_key::<M::Key>(id).ok()).collect();
            let mut wanted: Vec<M::Key> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for key in keys.iter().flatten() {
                if seen.insert(key.clone()) {
                    wanted.push(key.clone());
                }
            }
            let mut found: std::collections::HashMap<M::Key, Value> = std::collections::HashMap::new();
            for chunk in wanted.chunks(crate::resource::KEY_CHUNK) {
                let mut query = base.clone().filter(M::META.key.is_in(chunk.to_vec()));
                if let Some(scope) = &scope {
                    query = query.filter(scope.clone());
                }
                if lock {
                    // In key order, so two writers locking overlapping sets take the locks in the
                    // same order.
                    query = query.order_by(col(M::META.key.name()).asc()).lock_for_update();
                }
                for model in query.get().await? {
                    found.insert(M::META.key.get(&model).clone(), self.row(&model));
                }
            }
            Ok(keys
                .iter()
                .map(|key| key.as_ref().and_then(|key| found.get(key).cloned()))
                .collect())
        })
    }

    /// `SELECT key … ORDER BY key LIMIT limit` under the filter, the search, the scope, the base
    /// clause, and the trash slot.
    fn list_keys<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<String>, BackroomError>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "list_keys", false);
        Box::pin(async move {
            let filter = FilterExpr::and_opt(q.filter.clone(), scope);
            let key = M::META.key.name();
            let keys: Vec<M::Key> = self
                .filtered(ctx, filter.as_ref(), q.search.as_ref())?
                .order_by(col(key).asc())
                .limit(limit)
                .pluck(M::META.key)
                .await?;
            Ok(keys.iter().map(ToString::to_string).collect())
        })
    }

    fn count<'a>(
        &'a self,
        ctx: &'a AdminContext,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<u64, BackroomError>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "count", false);
        Box::pin(async move { Ok(self.filtered(ctx, filter.as_ref(), None)?.count().await?) })
    }

    /// Counts at most `cap + 1` rows (a derived-table count), so a capped total costs at most the
    /// cap's scan.
    fn count_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: CountQuery,
    ) -> BoxFuture<'a, Result<Total, BackroomError>> {
        Box::pin(async move {
            let query = self.filtered(ctx, q.filter.as_ref(), q.search.as_ref())?;
            let counted = match q.cap {
                Some(cap) => query.limit(cap.saturating_add(1)).count().await?,
                None => query.count().await?,
            };
            Ok(Total::capped(counted, q.cap))
        })
    }

    fn supports_peek(&self) -> bool {
        true
    }

    fn supports_keyset(&self) -> bool {
        true
    }

    fn supports_null_keyset(&self) -> bool {
        true
    }

    fn null_placement(&self, field: &FieldDef, descending: bool) -> Option<bool> {
        let driver = crate::relations::plan::driver(M::META.connection).ok()?;
        Some(nulls_first(driver, descending, field.nulls))
    }

    fn bound_form(&self) -> Option<String> {
        let driver = match crate::relations::plan::driver(M::META.connection).ok()? {
            laravel::db::Driver::Sqlite => "sqlite",
            laravel::db::Driver::Postgres => "pgsql",
            laravel::db::Driver::MySql => "mysql",
            laravel::db::Driver::MariaDb => "mariadb",
        };
        // A bound with a finer fraction than the connection binds doesn't bound at all, so a
        // cursor minted under one precision doesn't open under another.
        Some(format!("{driver};time_precision={}", Self::time_precision().ok()?))
    }

    fn supports_sql_conditions(&self) -> bool {
        true
    }

    fn fill_computed<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        rows: &'a mut [Value],
        names: &'a [String],
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            let wanted: Vec<&Computed> = self
                .computed
                .iter()
                .filter(|computed| names.contains(&computed.name))
                .collect();
            if wanted.is_empty() {
                return Ok(());
            }
            for row in rows.iter_mut() {
                let Value::Object(object) = row else {
                    continue;
                };
                let values: Vec<(String, Value)> = wanted
                    .iter()
                    .map(|computed| (computed.name.clone(), compute_one(computed, object)))
                    .collect();
                object.extend(values);
            }
            Ok(())
        })
    }

    fn checked_targets<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: &'a [String],
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<CheckedTargets>, BackroomError>> {
        Box::pin(async move {
            // Every key must parse (the run's targets were all found); the loaders add their own.
            for id in ids {
                parse_key::<M::Key>(id)?;
            }
            let mut conditions = self.base_conditions(ctx, None)?;
            if let Some(scope) = self.compile_opt(scope.as_ref())? {
                conditions.push(scope);
            }
            Ok(Some(CheckedTargets::new(db::all(conditions))))
        })
    }

    fn query_predicate(
        &self,
        ctx: &AdminContext,
        q: &ListQuery,
        terms: &RelationTerms,
    ) -> Result<Option<Condition>, BackroomError> {
        let _ = ctx;
        let mut conditions = Vec::new();
        // Relation predicates bind from `terms`, derived search alternatives join the
        // search, and the relation route's membership is one more condition.
        if let Some(filter) = &q.filter {
            conditions.push(self.compile_with(filter, None, &terms.predicates)?);
        }
        if let Some(search) = q.search.as_ref().filter(|search| !search.term.is_empty()) {
            conditions.push(self.search_condition(search, Some(terms))?);
        }
        if let Some(membership) = &terms.membership {
            conditions.push(membership.clone());
        }
        Ok(Some(db::all(conditions)))
    }

    /// The target set of a relation subquery from the same pieces as every read: the
    /// trash slot (from `ctx.trashed()`), the base clause, then the scopes, each qualified by the
    /// plan's alias; the feature clause and the search term apart. No SQL runs.
    fn relation_side(
        &self,
        ctx: &AdminContext,
        request: &RelationSideRequest<'_>,
    ) -> Result<Option<RelationSide>, BackroomError> {
        let alias = Some(request.alias);
        let mut conditions = self.base_conditions(ctx, alias)?;
        for scope in request.scopes {
            conditions.push(self.compile(scope, alias)?);
        }
        let feature = request
            .feature
            .map(|feature| self.compile_with(feature, alias, request.related))
            .transpose()?;
        let search = match request.search {
            None => None,
            Some((name, term)) => {
                let field = self
                    .field(name)
                    .ok_or_else(|| BackroomError::Forbidden(format!("Unknown column `{name}`.").into()))?;
                Some(self.search_one(field, term, alias)?)
            }
        };
        Ok(Some(RelationSide {
            condition: db::all(conditions),
            feature,
            search,
        }))
    }

    fn list_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a ListQuery,
        scope: Option<FilterExpr>,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<ListPage<Value>>, BackroomError>> {
        Box::pin(async move { Ok(Some(self.read_page(ctx, q, scope, Some(terms)).await?)) })
    }

    /// As [`count_matching`](ResourceStore::count_matching), with the relation search ORed in.
    fn count_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a CountQuery,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<Total>, BackroomError>> {
        Box::pin(async move {
            let query = self.filtered_with(ctx, q.filter.as_ref(), q.search.as_ref(), Some(terms))?;
            let counted = match q.cap {
                Some(cap) => query.limit(cap.saturating_add(1)).count().await?,
                None => query.count().await?,
            };
            Ok(Some(Total::capped(counted, q.cap)))
        })
    }

    fn list_keys_related<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: &'a ListQuery,
        scope: Option<FilterExpr>,
        limit: u64,
        terms: &'a RelationTerms,
    ) -> BoxFuture<'a, Result<Option<Vec<String>>, BackroomError>> {
        Box::pin(async move {
            // As `list_keys`: `ORDER BY key LIMIT limit`, with the relation predicates and search.
            let filter = FilterExpr::and_opt(q.filter.clone(), scope);
            let keys: Vec<M::Key> = self
                .filtered_with(ctx, filter.as_ref(), q.search.as_ref(), Some(terms))?
                .order_by(col(M::META.key.name()).asc())
                .limit(limit)
                .pluck(M::META.key)
                .await?;
            Ok(Some(keys.iter().map(ToString::to_string).collect()))
        })
    }

    fn aggregate<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move {
            let query = self.filtered(ctx, filter.as_ref(), None)?;
            self.aggregate_on(query, op, column).await
        })
    }

    fn aggregate_with_rows<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<AggregateRows, BackroomError>> {
        Box::pin(async move {
            let query = self.filtered(ctx, filter.as_ref(), None)?;
            self.aggregate_rows_on(query, op, column).await
        })
    }

    /// As [`aggregate_with_rows`](ResourceStore::aggregate_with_rows), over a list's rows.
    fn aggregate_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: String,
        membership: &'a ListMembership,
    ) -> BoxFuture<'a, Result<AggregateRows, BackroomError>> {
        Box::pin(async move {
            let query = self.members(ctx, membership)?;
            self.aggregate_rows_on(query, op, column).await
        })
    }

    fn buckets<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: Option<String>,
        date_column: String,
        filter: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Vec<Bucket>, BackroomError>> {
        Box::pin(async move {
            let every = ListMembership::default();
            self.buckets_matching(ctx, op, column, date_column, filter, &every)
                .await
        })
    }

    /// As [`buckets`](ResourceStore::buckets), over a list's rows (every row for an
    /// empty membership).
    fn buckets_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        op: AggregateOp,
        column: Option<String>,
        date_column: String,
        filter: Option<FilterExpr>,
        membership: &'a ListMembership,
    ) -> BoxFuture<'a, Result<Vec<Bucket>, BackroomError>> {
        use laravel::db::col;
        use laravel::time::civil::Date;

        Box::pin(async move {
            let query = self.members(ctx, &membership.narrowed(filter))?;
            let date_column = Self::column(&date_column)?;
            let column = column.map(|column| Self::column(&column)).transpose()?;
            let day = col(date_column).date();
            let grouped = query.select_column(day.clone()).group_by([day]);
            let day_text = |date: Date| date.to_string();
            match (op, column) {
                (AggregateOp::Count, _) => {
                    let rows: Vec<(Date, i64)> = grouped.add_select([col(date_column).count()]).get().await?;
                    Ok(rows
                        .into_iter()
                        .map(|(date, count)| Bucket {
                            day: day_text(date),
                            value: Value::from(count),
                            count: u64::try_from(count).unwrap_or_default(),
                        })
                        .collect())
                }
                (AggregateOp::Sum | AggregateOp::Avg, Some(column)) => {
                    let kind = self
                        .fields
                        .iter()
                        .find(|field| field.name == column)
                        .map(|field| field.kind.clone());
                    if matches!(kind, Some(FieldType::Decimal))
                        && let Some(buckets) = self
                            .exact_sum(column, async |proof| {
                                grouped
                                    .clone()
                                    .add_select([proof.select()])
                                    .add_select([col(column).count()])
                                    .get::<(Date, String, Option<String>, i64, i64)>()
                                    .await
                                    .ok()?
                                    .into_iter()
                                    .map(|(day, kind, digits, bad, count)| {
                                        Some(Bucket {
                                            day: day_text(day),
                                            value: proof
                                                .value(&kind, digits, bad)?
                                                .unwrap_or_else(|| Value::String("0".into())),
                                            count: count.try_into().ok()?,
                                        })
                                    })
                                    .collect::<Option<Vec<_>>>()
                            })
                            .await
                    {
                        return Ok(buckets);
                    }
                    let grouped = grouped.add_select([col(column).sum(), col(column).count()]);
                    let bucket = |date: Date, value: Value, count: i64| Bucket {
                        day: day_text(date),
                        value,
                        count: u64::try_from(count).unwrap_or_default(),
                    };
                    Ok(match kind {
                        Some(FieldType::Integer) => grouped
                            .get::<(Date, Option<i64>, i64)>()
                            .await
                            .map_err(sum_error)?
                            .into_iter()
                            .map(|(date, sum, count)| bucket(date, Value::from(sum.unwrap_or(0)), count))
                            .collect(),
                        Some(FieldType::Float) => grouped
                            .get::<(Date, Option<f64>, i64)>()
                            .await?
                            .into_iter()
                            .map(|(date, sum, count)| bucket(date, Value::from(sum.unwrap_or(0.0)), count))
                            .collect(),
                        Some(FieldType::Decimal) => grouped
                            .get::<(Date, Option<laravel::numeric::Decimal>, i64)>()
                            .await?
                            .into_iter()
                            .map(|(date, sum, count)| {
                                let sum = sum.map_or_else(|| "0".to_owned(), |sum| sum.to_string());
                                bucket(date, Value::String(sum), count)
                            })
                            .collect(),
                        _ => return Err(BackroomError::Unsupported("buckets")),
                    })
                }
                _ => Err(BackroomError::Unsupported("buckets")),
            }
        })
    }

    /// One query per window, keys grouped by ordinal (`model_store_grouped`).
    fn buckets_at<'a>(
        &'a self,
        ctx: &'a AdminContext,
        spec: BucketSpec,
    ) -> BoxFuture<'a, Result<Vec<KeyedBucket>, BackroomError>> {
        use crate::model_store_grouped as grouped;
        Box::pin(async move {
            let driver = crate::relations::plan::driver(M::META.connection)?;
            let over = Self::column(&spec.over)?;
            let kind_of = |name: &str| {
                self.fields
                    .iter()
                    .find(|field| field.name == name)
                    .map(|field| &field.kind)
            };
            let stored = grouped::stored(kind_of(over).ok_or(BackroomError::Unsupported("buckets_at"))?)?;
            // A civil column (a date, or panel wall time) is never shifted: its segments' starts,
            // instants, would neither bind to it nor be read.
            let mut shifts = Vec::with_capacity(spec.shifts.len());
            if stored == crate::grouped_sql::Stored::Instant {
                for (start, offset) in &spec.shifts {
                    let bound = coerce(over, self.bind_kind(over), &FilterValue::Str(start.to_string()))?
                        .ok_or(BackroomError::Unsupported("buckets_at"))?;
                    shifts.push((bound, i64::from(*offset)));
                }
            }
            let column = spec.column.as_deref().map(Self::column).transpose()?;
            let column_kind = column.and_then(kind_of);
            let by = spec.split.as_ref().map(|split| Self::column(&split.by)).transpose()?;
            let by_text = by.is_some_and(|by| self.text_key(by));
            let distinct_text =
                spec.op == AggregateOp::CountDistinct && column_kind.is_some_and(crate::grouped_sql::is_text);
            let collation = if by_text || distinct_text {
                crate::grouped_sql::exact_collation(M::META.connection).await?
            } else {
                None
            };
            let plan = grouped::plan(driver, spec.op, column.zip(column_kind), collation)?;
            let (keys, only_ranked) = grouped::bucket_keys(
                driver,
                &spec,
                over,
                stored,
                &shifts,
                by.map(|by| (by, by_text)),
                collation,
            );
            let count = keys.len();
            // Within a list's rows, its search and relation terms included.
            let mut query = match &spec.membership {
                Some(list) => self.members(ctx, &list.narrowed(spec.filter.clone()))?,
                None => self.filtered(ctx, spec.filter.as_ref(), None)?,
            };
            if let Some(only) = only_ranked {
                query = query.filter(only);
            }
            let mut keys = keys.into_iter();
            let first = keys.next().ok_or(BackroomError::Unsupported("buckets_at"))?;
            let mut query = query.select_column(first);
            for key in keys {
                query = query.add_select([laravel::db::Expr::from(key)]);
            }
            let (_, rows_cap) = grouped::caps();
            let rows = grouped::run(query, plan, count, rows_cap, rows_cap, || {
                BackroomError::invalid(crate::i18n::msg!("metric.too_many_buckets"))
            })
            .await?;
            Ok(rows
                .into_iter()
                .filter_map(|(keys, value, count)| grouped::keyed(keys, value, count))
                .collect())
        })
    }

    /// Every group of `spec.by` in one query (exact keys on MySQL).
    fn grouped_aggregate<'a>(
        &'a self,
        ctx: &'a AdminContext,
        spec: GroupSpec,
    ) -> BoxFuture<'a, Result<Vec<Group>, BackroomError>> {
        use crate::model_store_grouped as grouped;
        Box::pin(async move {
            let driver = crate::relations::plan::driver(M::META.connection)?;
            let kind_of = |name: &str| {
                self.fields
                    .iter()
                    .find(|field| field.name == name)
                    .map(|field| &field.kind)
            };
            let by = Self::column(&spec.by)?;
            let by_kind = kind_of(by).ok_or(BackroomError::Unsupported("grouped_aggregate"))?;
            if by_kind.is_json() {
                return Err(BackroomError::invalid(crate::i18n::msg!(
                    "metric.json_group",
                    column = by
                )));
            }
            let by_text = self.text_key(by);
            let column = spec.column.as_deref().map(Self::column).transpose()?;
            let column_kind = column.and_then(kind_of);
            let distinct_text =
                spec.op == AggregateOp::CountDistinct && column_kind.is_some_and(crate::grouped_sql::is_text);
            let collation = if by_text || distinct_text {
                crate::grouped_sql::exact_collation(M::META.connection).await?
            } else {
                None
            };
            let plan = grouped::plan(driver, spec.op, column.zip(column_kind), collation)?;
            let key = grouped::group_key(driver, &spec, by, by_text, collation);
            let query = match &spec.membership {
                Some(list) => self.members(ctx, &list.narrowed(spec.filter.clone()))?,
                None => self.filtered(ctx, spec.filter.as_ref(), None)?,
            }
            .select_column(key);
            let (groups_cap, rows_cap) = grouped::caps();
            let rows = grouped::run(query, plan, 1, groups_cap, rows_cap, grouped::groups_capped(by)).await?;
            Ok(rows
                .into_iter()
                .map(|(keys, value, count)| grouped::group(keys, value, count))
                .collect())
        })
    }

    /// The column summaries of a list in one query (`model_store_grouped::summarize`), keyed by a
    /// column (exact on MySQL) or a zoned date bucket.
    fn summarize_matching<'a>(
        &'a self,
        ctx: &'a AdminContext,
        spec: crate::list_shape::SummarySpec,
    ) -> BoxFuture<'a, Result<Vec<crate::list_shape::SummaryRow>, BackroomError>> {
        use crate::list_shape::SummaryBy;
        use crate::model_store_grouped as grouped;
        Box::pin(async move {
            let driver = crate::relations::plan::driver(M::META.connection)?;
            let kind_of = |name: &str| {
                self.fields
                    .iter()
                    .find(|field| field.name == name)
                    .map(|field| &field.kind)
            };
            let mut cells = Vec::with_capacity(spec.cells.len());
            for (op, name) in &spec.cells {
                let column = Self::column(name)?;
                let kind = kind_of(column).ok_or(BackroomError::Unsupported("summarize_matching"))?;
                cells.push(grouped::SummaryCell { op: *op, column, kind });
            }
            let base = self.members(ctx, &spec.membership)?;
            let (groups_cap, _) = grouped::caps();
            let capped = || {
                BackroomError::invalid(crate::i18n::msg!(
                    "metric.too_many_groups",
                    column = "group_by",
                    max = groups_cap
                ))
            };
            match &spec.by {
                None => grouped::summarize(base, None, driver, &cells, capped).await,
                Some(SummaryBy::Column { column }) => {
                    let by = Self::column(column)?;
                    let kind = kind_of(by).ok_or(BackroomError::Unsupported("summarize_matching"))?;
                    if kind.is_json() {
                        return Err(BackroomError::Unsupported("summarize_matching"));
                    }
                    let collation = if self.text_key(by) {
                        crate::grouped_sql::exact_collation(M::META.connection).await?
                    } else {
                        None
                    };
                    let key = || {
                        let mut sql = crate::grouped_sql::Sql::new();
                        sql.sql(&crate::grouped_sql::column(driver, by, collation));
                        sql.finish()
                    };
                    grouped::summarize(base, Some([key(), key()]), driver, &cells, capped).await
                }
                Some(SummaryBy::Bucket { column, unit, shifts }) => {
                    let over = Self::column(column)?;
                    let stored =
                        grouped::stored(kind_of(over).ok_or(BackroomError::Unsupported("summarize_matching"))?)?;
                    let mut bound = Vec::with_capacity(shifts.len());
                    if stored == crate::grouped_sql::Stored::Instant {
                        for (start, offset) in shifts {
                            let value = coerce(over, self.bind_kind(over), &FilterValue::Str(start.to_string()))?
                                .ok_or(BackroomError::Unsupported("summarize_matching"))?;
                            bound.push((value, i64::from(*offset)));
                        }
                    }
                    let quoted = crate::relations::sql::quote(driver, over);
                    let key = || {
                        let mut sql = crate::grouped_sql::Sql::new();
                        crate::grouped_sql::bucket_key(&mut sql, driver, *unit, &quoted, stored, &bound);
                        sql.finish()
                    };
                    grouped::summarize(base, Some([key(), key()]), driver, &cells, capped).await
                }
            }
        })
    }

    fn create<'a>(
        &'a self,
        ctx: &'a AdminContext,
        data: Row,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let create = self.create.as_ref().ok_or(BackroomError::Unsupported("create"))?;
            let model = create(data).await?;
            let id = Self::key_string(&model);
            self.assert_in_scope(ctx, &id, scope.as_ref()).await?;
            let fresh = self.scoped_key_query(ctx, &id, None)?.first().await?;
            Ok(fresh.map_or_else(|| self.row(&model), |fresh| self.row(&fresh)))
        })
    }

    fn update<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        data: Row,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let update = self.update.as_ref().ok_or(BackroomError::Unsupported("update"))?;
            let query = self.scoped_key_query(ctx, &id, scope.as_ref())?;
            let mut model = query.lock_for_update().first().await?.ok_or(BackroomError::NotFound)?;
            update(&mut model, data).await?;
            self.assert_in_scope(ctx, &id, scope.as_ref()).await?;
            let fresh = self
                .scoped_key_query(ctx, &id, None)?
                .first()
                .await?
                .ok_or(BackroomError::NotFound)?;
            Ok(self.row(&fresh))
        })
    }

    fn delete<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            if !self.delete {
                return Err(BackroomError::Unsupported("delete"));
            }
            let query = self.scoped_key_query(ctx, &id, scope.as_ref())?;
            let model = query.lock_for_update().first().await?.ok_or(BackroomError::NotFound)?;
            model_shim::delete(model).await.map_err(delete_error)?;
            Ok(())
        })
    }

    fn soft_delete_column(&self) -> Option<&str> {
        self.trash_column()
    }

    fn trash<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let now = serde_json::to_value(crate::clock::timestamp()).unwrap_or(Value::Null);
            self.set_trash(ctx, &id, scope.as_ref(), crate::context::Trashed::Without, now)
                .await
        })
    }

    fn restore<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            self.set_trash(ctx, &id, scope.as_ref(), crate::context::Trashed::Only, Value::Null)
                .await
        })
    }

    fn purge<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            if self.trash_column().is_none() {
                return Err(BackroomError::Unsupported("soft deletes"));
            }
            let trashed = ctx.with_trashed(crate::context::Trashed::Only);
            let model = self
                .scoped_key_query(&trashed, &id, scope.as_ref())?
                .lock_for_update()
                .first()
                .await?
                .ok_or(BackroomError::NotFound)?;
            model_shim::delete(model).await.map_err(delete_error)?;
            let both = ctx.with_trashed(crate::context::Trashed::With);
            if self.scoped_key_query(&both, &id, None)?.exists().await? {
                return Err(BackroomError::Internal(
                    "the model's hooks kept the record from changing state".to_owned(),
                ));
            }
            Ok(())
        })
    }

    fn check_clause(&self, expr: &FilterExpr) -> Result<(), BackroomError> {
        self.check_compiles(expr)
    }

    fn supports_filter_expr(&self) -> bool {
        true
    }

    fn supports_column_compare(&self) -> bool {
        true
    }

    fn supports_grouping(&self) -> bool {
        true
    }

    fn db_connection(&self) -> Option<Option<&'static str>> {
        Some(M::META.connection)
    }

    fn table_identity(&self) -> Option<String> {
        Some(format!("{}:{}", M::META.connection.unwrap_or(""), M::META.table))
    }

    // The route decoder, and the key's own text back.
    fn decodes_key(&self, id: &str) -> Option<bool> {
        Some(parse_key::<M::Key>(id).is_ok_and(|key| key.to_string() == id))
    }

    fn model_type(&self) -> Option<std::any::TypeId> {
        Some(std::any::TypeId::of::<M>())
    }

    fn model_ref(&self) -> Option<crate::relations::ModelRef> {
        Some(crate::relations::ModelRef::of::<M>())
    }

    fn link_key_kinds(&self, kinds: BTreeMap<String, FieldType>) {
        let _ = self.linked.set(kinds);
    }

    fn check(&self, fields: &[FieldDef], problems: &mut crate::boot::Problems) {
        // Every declared field the model lacks; the list comparison only once they all exist.
        let missing = |name: &str| !M::META.columns.iter().any(|column| column.name == name);
        let mut any = false;
        for field in fields
            .iter()
            .chain(&self.fields)
            .filter(|field| !field.computed && !field.is_relation_derived() && missing(&field.name))
        {
            any = true;
            problems.push(
                crate::boot::codes::STORE,
                format!(
                    "field `{}` is not a column of model `{}` (table `{}`)",
                    field.name,
                    M::META.name,
                    M::META.table
                ),
            );
        }
        if !any && let Err(error) = self.validate_fields(fields) {
            problems.push(crate::boot::codes::STORE, error);
        }
    }

    fn validate_fields(&self, fields: &[FieldDef]) -> Result<(), String> {
        let missing = |name: &str| !M::META.columns.iter().any(|column| column.name == name);
        if let Some(field) = fields
            .iter()
            .chain(&self.fields)
            .find(|field| !field.computed && !field.is_relation_derived() && missing(&field.name))
        {
            return Err(format!(
                "field `{}` is not a column of model `{}` (table `{}`)",
                field.name,
                M::META.name,
                M::META.table
            ));
        }
        if fields != self.fields.as_slice() {
            let differs = |a: &[FieldDef], b: &[FieldDef]| {
                a.iter()
                    .find(|field| !b.contains(field))
                    .map(|field| field.name.clone())
            };
            let name = differs(fields, &self.fields)
                .or_else(|| differs(&self.fields, fields))
                .unwrap_or_else(|| "(order)".to_owned());
            return Err(format!(
                "field `{name}` differs between `Resource::fields()` and the `ModelStore` field list; pass the same list to both"
            ));
        }
        Ok(())
    }
}

// --- The locked write pipeline -----------------------------------------------------

/// A model store's locked writes. `DerivedResource` hands it to the kernel only on the default
/// connection; a hand-written resource that returns it promises the same.
impl<M: Model> crate::resource::AtomicStore for ModelStore<M> {
    /// The shared lock statement (`relations::sql::lock_key`): SQLite's `UPDATE <t> SET <k> = <k>
    /// WHERE 0`, or the row's `SELECT … FOR UPDATE`. A key that doesn't parse locks nothing.
    fn lock_row<'a>(&'a self, _ctx: &'a AdminContext, id: &'a str) -> BoxFuture<'a, BackroomResult<()>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "lock_row", true);
        Box::pin(async move {
            let Ok(key) = parse_key::<M::Key>(id) else {
                return Ok(());
            };
            Box::pin(crate::relations::sql::lock_key(
                M::META.table,
                M::META.key.name(),
                M::META.connection,
                Some(laravel::db::IntoExpr::into_expr(key)),
            ))
            .await
        })
    }

    fn read_locked<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, BackroomResult<Option<Value>>> {
        #[cfg(feature = "testing")]
        crate::testing::draft_read(M::META.table, "read_locked", true);
        self.get_for_update(ctx, id.to_owned(), scope)
    }

    fn create_unchecked<'a>(&'a self, _ctx: &'a AdminContext, data: Row) -> BoxFuture<'a, BackroomResult<String>> {
        Box::pin(async move {
            let create = self.create.as_ref().ok_or(BackroomError::Unsupported("create"))?;
            let model = create(data).await?;
            Ok(Self::key_string(&model))
        })
    }

    fn update_unchecked<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: &'a str,
        data: Row,
    ) -> BoxFuture<'a, BackroomResult<()>> {
        Box::pin(async move {
            let update = self.update.as_ref().ok_or(BackroomError::Unsupported("update"))?;
            let query = self.scoped_key_query(ctx, id, None)?;
            let mut model = query.lock_for_update().first().await?.ok_or(BackroomError::NotFound)?;
            update(&mut model, data).await
        })
    }

    fn physical_keys<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        id: &'a str,
        columns: &'a [String],
    ) -> BoxFuture<'a, BackroomResult<Option<Vec<Option<String>>>>> {
        Box::pin(async move {
            let Ok(key) = parse_key::<M::Key>(id) else {
                return Ok(None);
            };
            let table = match M::META.connection {
                Some(name) => db::table(M::META.table).connection(name),
                None => db::table(M::META.table),
            };
            let rows = table
                .filter(col(M::META.key.name()).eq(db::IntoExpr::into_expr(key)))
                .select(columns.iter().map(|column| col(column.as_str())).collect::<Vec<_>>())
                .lock_for_update()
                .into_query()
                .select()
                .await?;
            let Some(row) = rows.first() else {
                return Ok(None);
            };
            Ok(Some(
                (0..columns.len()).map(|index| canonical_key(row, index)).collect(),
            ))
        })
    }

    fn physical_tenants<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        ids: &'a [String],
        column: &'a str,
    ) -> BoxFuture<'a, BackroomResult<std::collections::BTreeMap<String, Option<String>>>> {
        Box::pin(async move {
            let keys: Vec<M::Key> = ids.iter().filter_map(|id| parse_key::<M::Key>(id).ok()).collect();
            let mut found = std::collections::BTreeMap::new();
            for batch in keys.chunks(100) {
                let table = match M::META.connection {
                    Some(name) => db::table(M::META.table).connection(name),
                    None => db::table(M::META.table),
                };
                let rows = table
                    .filter(
                        col(M::META.key.name())
                            .is_in(batch.iter().cloned().map(db::IntoExpr::into_expr).collect::<Vec<_>>()),
                    )
                    .select([col(M::META.key.name()), col(column)])
                    // On the writer: a lagging replica could miss a row the writer already holds.
                    .use_write_connection()
                    .into_query()
                    .select()
                    .await?;
                for row in &rows {
                    if let Some(key) = canonical_key(row, 0) {
                        found.insert(key, canonical_key(row, 1));
                    }
                }
            }
            Ok(found)
        })
    }

    /// The table's row with key `id`, with no base clause, scope or trash filter.
    /// A key that doesn't parse is no row.
    fn row_exists<'a>(&'a self, _ctx: &'a AdminContext, id: &'a str) -> BoxFuture<'a, BackroomResult<Option<bool>>> {
        Box::pin(async move {
            let Ok(key) = parse_key::<M::Key>(id) else {
                return Ok(Some(false));
            };
            let table = match M::META.connection {
                Some(name) => db::table(M::META.table).connection(name),
                None => db::table(M::META.table),
            };
            let key_name = M::META.key.name();
            let rows = table
                .filter(col(key_name).eq(db::IntoExpr::into_expr(key)))
                .select([col(key_name)])
                .into_query()
                .select()
                .await?;
            Ok(Some(!rows.is_empty()))
        })
    }
}

/// A stored key as canonical text: an integer as `i:<n>`, a UUID (native or canonical
/// text) as `u:<uuid>`, other text as `s:<text>` (a link key; never a tenant); `None` for null or
/// anything else.
fn canonical_key(row: &db::Row, index: usize) -> Option<String> {
    if let Ok(int) = row.try_get::<Option<i64>>(index) {
        return int.map(|int| format!("i:{int}"));
    }
    if let Ok(uuid) = row.try_get::<Option<uuid::Uuid>>(index) {
        return uuid.map(|uuid| format!("u:{}", uuid.hyphenated()));
    }
    let text = row.try_get::<Option<String>>(index).ok()??;
    Some(match text.parse::<uuid::Uuid>() {
        Ok(uuid) if uuid.hyphenated().to_string() == text => format!("u:{text}"),
        _ => format!("s:{text}"),
    })
}

/// A computed value from a state row: `null` (logged once per field) when the closure panics or a
/// read doesn't decode.
fn compute_one(computed: &Computed, row: &Map<String, Value>) -> Value {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (computed.compute)(row)));
    match outcome {
        Ok(Some(value)) => value,
        failed => {
            if !computed.logged.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let why = if failed.is_err() {
                    "panicked"
                } else {
                    "couldn't decode a read"
                };
                tracing::error!(field = %computed.name, "backroom: computed field {why}; the value is null");
            }
            Value::Null
        }
    }
}

/// Parses a route or relation ID into a key type. The literal text is tried first, so a string
/// key is never JSON-unquoted (`"\"a\""` stays `"a"` with its quotes); numeric keys parse from
/// their digits. Only a number is parsed: an ID comes from a request, and parsing it as any JSON
/// would build a tree of whatever it holds, which the request's value count never saw (it was one
/// string there).
pub(crate) fn parse_key<K: DeserializeOwned>(id: &str) -> Result<K, BackroomError> {
    serde_json::from_value::<K>(Value::String(id.to_owned()))
        .or_else(|_| {
            serde_json::from_str::<serde_json::Number>(id)
                .and_then(|number| serde_json::from_value::<K>(Value::Number(number)))
        })
        .map_err(|_| BackroomError::NotFound)
}

/// The column `column`, qualified by `alias` when there is one.
fn at(alias: Option<&str>, column: &str) -> Expr {
    match alias {
        Some(alias) => col(format!("{alias}.{column}")),
        None => col(column),
    }
}

fn ordered(
    (column, value): (&'static str, Option<DbValue<'static>>),
    compare: impl FnOnce(&'static str, DbValue<'static>) -> Condition,
) -> Result<Condition, BackroomError> {
    value
        .map(|value| compare(column, value))
        .ok_or_else(|| BackroomError::invalid("Ordered comparisons can't use null."))
}

/// Whether `value` binds to a `kind` column exactly as given: the store's own binding
/// ([`coerce`]) in a strict mode, where a value's kind must match its field's (`"7"` never binds
/// to an integer column, `7` never to a text one).
pub(crate) fn binds_losslessly(name: &str, kind: &FieldType, value: &FilterValue) -> bool {
    let kinds_match = match (kind, value) {
        (_, FilterValue::Null) => true,
        (FieldType::Integer, value) => matches!(value, FilterValue::Int(_)),
        // An integer binds to a float column only when the float holds it exactly.
        (FieldType::Float, value) => {
            matches!(value, FilterValue::Int(int) if int.unsigned_abs() <= 1 << 53)
                || matches!(value, FilterValue::Float(float) if float.is_finite())
        }
        (FieldType::Bool, value) => matches!(value, FilterValue::Bool(_)),
        (FieldType::String | FieldType::Text | FieldType::Enum(_), value) => matches!(value, FilterValue::Str(_)),
        (FieldType::Uuid, value) => matches!(value, FilterValue::Uuid(_) | FilterValue::Str(_)),
        (FieldType::Relation(_), value) => {
            matches!(value, FilterValue::Int(_) | FilterValue::Str(_) | FilterValue::Uuid(_))
        }
        // SQLite compares decimals as doubles, so a decimal operand has at most 15 significant
        // digits, which a double tells apart.
        (FieldType::Decimal, value) => matches!(value, FilterValue::Str(raw) if double_exact(raw)),
        (FieldType::Timestamp | FieldType::Date | FieldType::DateTime | FieldType::Time, value) => {
            matches!(value, FilterValue::Str(_))
        }
        _ => false,
    };
    kinds_match && coerce(name, Some(kind), value).is_ok()
}

/// Whether a plain decimal (`-12.50`) has at most 15 significant digits.
fn double_exact(raw: &str) -> bool {
    let digits: String = raw
        .strip_prefix('-')
        .unwrap_or(raw)
        .chars()
        .filter(|c| *c != '.')
        .collect();
    let significant = digits.trim_start_matches('0').trim_end_matches('0');
    digits.chars().all(|c| c.is_ascii_digit()) && raw.matches('.').count() <= 1 && significant.len() <= 15
}

/// Binds a filter value with the type its field declares (query strings arrive as text).
/// Unparseable text for a typed field is a `422`, never a silent text comparison.
///
/// A typed value (a policy's `Int`, `Uuid`, `Bool` or `Float`) converts to the field's kind or is
/// a `422`: an integer against a text column binds as its digits, a UUID against an
/// integer column is refused.
///
/// A relation of no known key kind (a custom store) binds text as an integer or UUID only in
/// canonical form (`"7"`, lowercase hyphenated UUIDs), so text keys like `"02138"` keep matching
/// exactly. A column of no known kind binds strings as text; policies pass `FilterValue::Uuid` /
/// `Int` for native types.
fn coerce(
    name: &str,
    kind: Option<&FieldType>,
    value: &FilterValue,
) -> Result<Option<DbValue<'static>>, BackroomError> {
    let text = |text: &str| DbValue::Text(Some(text.to_owned().into()));
    let invalid =
        |expected: &str| BackroomError::invalid_field(format!("filter.{name}"), format!("Must be {expected}."));
    Ok(Some(match (kind, value) {
        (_, FilterValue::Null) => return Ok(None),
        (_, FilterValue::Relative(_)) => {
            return Err(BackroomError::Internal(
                "an unresolved relative date reached the store".to_owned(),
            ));
        }
        (_, FilterValue::Float(float)) if !float.is_finite() => return Err(invalid("a finite number")),
        (Some(FieldType::Integer), FilterValue::Str(raw)) => {
            DbValue::BigInteger(Some(raw.parse::<i64>().map_err(|_| invalid("an integer"))?))
        }
        (Some(FieldType::Float), FilterValue::Str(raw)) => match raw.parse::<f64>() {
            Ok(float) if float.is_finite() => DbValue::Double(Some(float)),
            _ => return Err(invalid("a finite number")),
        },
        (Some(FieldType::Bool), FilterValue::Str(raw)) => match raw.as_str() {
            "true" | "1" => DbValue::Boolean(Some(true)),
            "false" | "0" => DbValue::Boolean(Some(false)),
            _ => return Err(invalid("true or false")),
        },
        (Some(FieldType::Timestamp), FilterValue::Str(raw)) => DbValue::Timestamp(Some(
            raw.parse::<laravel::time::Timestamp>()
                .map_err(|_| invalid("an ISO-8601 date-time"))?,
        )),
        (Some(FieldType::Date), FilterValue::Str(raw)) => DbValue::Date(Some(
            raw.parse::<laravel::time::civil::Date>()
                .map_err(|_| invalid("an ISO-8601 date"))?,
        )),
        (Some(FieldType::Decimal), FilterValue::Str(raw)) => DbValue::Decimal(Some(std::borrow::Cow::Owned(
            raw.parse::<laravel::numeric::Decimal>()
                .map_err(|_| invalid("a decimal number"))?,
        ))),
        (Some(FieldType::Time), FilterValue::Str(raw)) if crate::schema::is_civil_time(raw) => {
            DbValue::Time(Some(raw.parse().map_err(|_| invalid("a time (HH:MM[:SS])"))?))
        }
        (Some(FieldType::Time), FilterValue::Str(_)) => return Err(invalid("a time (HH:MM[:SS])")),
        (Some(FieldType::DateTime), FilterValue::Str(raw)) if crate::schema::is_civil_datetime(raw) => {
            DbValue::DateTime(Some(raw.parse().map_err(|_| invalid("a date and time with no zone"))?))
        }
        (Some(FieldType::DateTime), FilterValue::Str(_)) => return Err(invalid("a date and time with no zone")),
        (Some(FieldType::Uuid), FilterValue::Str(raw)) => {
            DbValue::Uuid(Some(raw.parse::<uuid::Uuid>().map_err(|_| invalid("a UUID"))?))
        }
        (Some(FieldType::Relation(_)), FilterValue::Str(raw)) => {
            match (raw.parse::<i64>(), raw.parse::<uuid::Uuid>()) {
                (Ok(int), _) if int.to_string() == *raw => DbValue::BigInteger(Some(int)),
                (_, Ok(uuid)) if uuid.hyphenated().to_string() == *raw => DbValue::Uuid(Some(uuid)),
                _ => text(raw),
            }
        }
        // A typed value (a policy's) converts to the column's kind or is refused.
        (Some(FieldType::String | FieldType::Text | FieldType::Enum(_)), typed) => match typed {
            FilterValue::Str(raw) => text(raw),
            FilterValue::Int(int) => text(&int.to_string()),
            FilterValue::Uuid(uuid) => text(&uuid.hyphenated().to_string()),
            _ => {
                return Err(BackroomError::invalid_field(
                    format!("filter.{name}"),
                    msg!("rule.shape.text"),
                ));
            }
        },
        (Some(FieldType::Integer), typed) => match typed {
            FilterValue::Int(int) => DbValue::BigInteger(Some(*int)),
            FilterValue::Bool(flag) => DbValue::BigInteger(Some(i64::from(*flag))),
            #[allow(clippy::cast_possible_truncation)]
            FilterValue::Float(float) if float.fract() == 0.0 && float.abs() < 9.0e15 => {
                DbValue::BigInteger(Some(*float as i64))
            }
            _ => return Err(invalid("an integer")),
        },
        (Some(FieldType::Float), typed) => match typed {
            #[allow(clippy::cast_precision_loss)]
            FilterValue::Int(int) => DbValue::Double(Some(*int as f64)),
            FilterValue::Float(float) => DbValue::Double(Some(*float)),
            _ => return Err(invalid("a finite number")),
        },
        (Some(FieldType::Decimal), typed) => match typed {
            FilterValue::Int(int) => DbValue::Decimal(Some(std::borrow::Cow::Owned(
                int.to_string().parse().map_err(|_| invalid("a decimal number"))?,
            ))),
            FilterValue::Float(float) => DbValue::Decimal(Some(std::borrow::Cow::Owned(
                float.to_string().parse().map_err(|_| invalid("a decimal number"))?,
            ))),
            _ => return Err(invalid("a decimal number")),
        },
        (Some(FieldType::Bool), typed) => match typed {
            FilterValue::Bool(flag) => DbValue::Boolean(Some(*flag)),
            FilterValue::Int(int @ (0 | 1)) => DbValue::Boolean(Some(*int == 1)),
            _ => return Err(invalid("true or false")),
        },
        (Some(FieldType::Uuid), typed) => match typed {
            FilterValue::Uuid(uuid) => DbValue::Uuid(Some(*uuid)),
            _ => return Err(invalid("a UUID")),
        },
        (Some(FieldType::Timestamp), _) => return Err(invalid("an ISO-8601 date-time")),
        (Some(FieldType::Date), _) => return Err(invalid("an ISO-8601 date")),
        (Some(FieldType::Time), _) => return Err(invalid("a time (HH:MM[:SS])")),
        (Some(FieldType::DateTime), _) => return Err(invalid("a date and time with no zone")),
        (_, FilterValue::Uuid(uuid)) => DbValue::Uuid(Some(*uuid)),
        (_, FilterValue::Bool(flag)) => DbValue::Boolean(Some(*flag)),
        (_, FilterValue::Int(int)) => DbValue::BigInteger(Some(*int)),
        (_, FilterValue::Float(float)) => DbValue::Double(Some(*float)),
        (_, FilterValue::Str(raw)) => text(raw),
    }))
}

/// Each table's columns sorted by their declared order, by connection name and configured
/// database.
type DeclaredOrder = BTreeMap<(String, Option<String>), Arc<std::collections::BTreeSet<String>>>;

/// The database `connection` is configured to open (a URL's path, or MySQL's `database`), when it
/// names one.
fn configured_database(connection: &laravel::db::Connection) -> Option<String> {
    match &connection.configuration().source {
        laravel::config::database::Source::Url(url) => {
            let path = url.split(['?', '#']).next()?.split_once("://")?.1.split_once('/')?.1;
            Some(path.to_owned())
        }
        #[cfg(feature = "database-mysql")]
        laravel::config::database::Source::MySql(options) | laravel::config::database::Source::MariaDb(options) => {
            options.database.clone()
        }
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// The columns of a MySQL or MariaDB table that sort by their declared order (in the table's
/// schema, or the current database).
const DECLARED_ORDER: &str = "SELECT CAST(COLUMN_NAME AS CHAR) FROM information_schema.columns \
     WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? AND DATA_TYPE IN ('enum', 'set')";

/// A value as the model holds it, as its keyset bound's JSON: a single-precision float as the
/// double it widens to, which is what the database compares. Never through `serde_json`'s own
/// `f32` conversion, which with its `arbitrary_precision` feature writes the shortest decimal
/// that reads back as the `f32` (`0.1` for `0.1_f32`), a different double.
fn bound_json(held: &DbValue<'_>) -> Value {
    match held {
        DbValue::Real(Some(float)) => {
            serde_json::Number::from_f64(f64::from(*float)).map_or(Value::Null, Value::Number)
        }
        held => db_value_to_json(held),
    }
}

/// Converts a column value to JSON without requiring `Serialize` on the model.
pub(crate) fn db_value_to_json(value: &DbValue<'_>) -> Value {
    fn json<T: serde::Serialize>(value: T) -> Value {
        serde_json::to_value(value).unwrap_or(Value::Null)
    }
    match value {
        DbValue::Boolean(value) => json(value),
        DbValue::SmallInteger(value) => json(value),
        DbValue::Integer(value) => json(value),
        DbValue::BigInteger(value) => json(value),
        DbValue::UnsignedInteger(value) => json(value),
        DbValue::Real(value) => json(value),
        DbValue::Double(value) => json(value),
        DbValue::Text(value) => json(value),
        DbValue::Binary(value) => value
            .as_ref()
            .map_or(Value::Null, |bytes| Value::String(hex::encode(bytes))),
        DbValue::Date(value) => json(value),
        DbValue::Time(value) => json(value),
        DbValue::DateTime(value) => json(value),
        DbValue::Timestamp(value) => json(value),
        DbValue::Decimal(value) => value
            .as_ref()
            .map_or(Value::Null, |decimal| Value::String(decimal.to_string())),
        DbValue::Json(value) => json(value),
        DbValue::Uuid(value) => json(value),
        DbValue::Ulid(value) => json(value.map(|ulid| ulid.to_string())),
        DbValue::Vector(value) => json(value),
        // `Value` is non-exhaustive; unknown future variants never leak raw bytes.
        _ => Value::Null,
    }
}

/// Sets one API column on a derived model's create or update.
fn write_column<M: crate::model_resource::AdminModel, S: model_shim::Sink<M>>(
    sink: S,
    rust_fields: &[(&'static str, &'static str)],
    column: &str,
    value: Value,
) -> Result<S, BackroomError> {
    use crate::model_resource::WriteError;

    let field = rust_fields
        .iter()
        .find(|(name, _)| *name == column)
        .map(|(_, field)| *field)
        .ok_or_else(|| BackroomError::invalid_field(column.to_owned(), msg!("rule.unknown_field")))?;
    M::write(sink, field, value).map_err(|error| match error {
        // A decode failure after the kernel's checks passed (a hand-written
        // `Deserialize`, `deny_unknown_fields` disagreeing with the schema).
        WriteError::Decode(message) => {
            tracing::debug!(column, error = %message, "backroom: a checked value didn't decode");
            BackroomError::invalid_field(column.to_owned(), msg!("rule.type_mismatch"))
        }
        WriteError::NotWritable => BackroomError::ForbiddenFields {
            message: msg!("refusal.change_field", field = column),
            fields: BTreeMap::from([(column.to_owned(), vec![msg!("refusal.field")])]),
        },
        WriteError::Unknown => BackroomError::invalid_field(column.to_owned(), msg!("rule.unknown_field")),
    })
}

fn decode_input<T: DeserializeOwned>(row: Row) -> Result<T, BackroomError> {
    serde_json::from_value(Value::Object(row))
        .map_err(|error| BackroomError::invalid(format!("Invalid input: {error}")))
}

async fn validate_input<T: Validate + Sync>(input: &T) -> Result<(), BackroomError> {
    match input.validate().await {
        Ok(()) => Ok(()),
        Err(ValidationError::Invalid(invalid)) => {
            let fields: BTreeMap<String, Vec<crate::i18n::Text>> = invalid
                .errors()
                .iter()
                .map(|(field, messages)| {
                    (
                        field.clone(),
                        messages.iter().map(|message| message.as_str().into()).collect(),
                    )
                })
                .collect();
            Err(BackroomError::Validation {
                message: crate::i18n::msg!("error.validation_failed"),
                fields,
            })
        }
        Err(ValidationError::Failed(error)) => Err(BackroomError::from_laravel(error)),
    }
}

/// A delete that a foreign key refuses: other rows still refer to the record, which is the
/// person's to resolve (`409`), not a server fault.
fn delete_error(error: laravel::Error) -> BackroomError {
    if is_foreign_key_refusal(&error) {
        BackroomError::Conflict(crate::i18n::msg!("error.still_referenced"))
    } else {
        BackroomError::from_laravel(error)
    }
}

/// A relation's detach that a foreign key refuses: other rows still refer to a link being removed
/// (a pivot row with its own dependants), which is the person's to resolve (`409`), like a delete.
pub(crate) fn detach_error(error: laravel::Error) -> BackroomError {
    if is_foreign_key_refusal(&error) {
        BackroomError::Conflict(crate::i18n::msg!("error.link_still_referenced"))
    } else {
        BackroomError::from_laravel(error)
    }
}

/// Whether `error` is a foreign key's refusal. `laravel`'s own classification decides first.
/// SQLite reports an immediate foreign key's refusal of a delete under the trigger constraint's
/// extended code (`1811`), which `laravel` doesn't classify; a trigger's `RAISE` shares that code,
/// so only SQLite's exact foreign key message counts with it, and a trigger's message that merely
/// starts the same way stays the server fault it is.
fn is_foreign_key_refusal(error: &laravel::Error) -> bool {
    db::is_foreign_key_violation(error)
        || error
            .downcast_ref::<laravel::db::DatabaseError>()
            .and_then(laravel::db::DatabaseError::as_server_error)
            .is_some_and(|server| {
                server.code.as_deref() == Some(SQLITE_CONSTRAINT_TRIGGER)
                    && server.message == "FOREIGN KEY constraint failed"
            })
}

/// SQLite's extended result code `SQLITE_CONSTRAINT_TRIGGER`, as `laravel` reports it.
const SQLITE_CONSTRAINT_TRIGGER: &str = "1811";

fn write_error(error: laravel::Error) -> BackroomError {
    if db::is_unique_violation(&error) {
        unique_conflict(&error)
    } else {
        BackroomError::from_laravel(error)
    }
}

/// A unique violation with what the driver says about the index: its name (PostgreSQL's
/// `constraint()`, MySQL's `for key '…'` message) or its columns (SQLite's message).
fn unique_conflict(error: &laravel::Error) -> BackroomError {
    let server = error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(laravel::db::DatabaseError::as_server_error);
    let constraint = server.and_then(|server| server.constraint.clone());
    let message = server.map(|server| server.message.as_str()).unwrap_or_default();
    let (named, columns) = violation_details(message);
    BackroomError::UniqueConflict {
        constraint: constraint.or(named),
        columns,
    }
}

/// The index name in MySQL's `Duplicate entry '…' for key '<name>'` (MySQL 8 prefixes the
/// table: `'<table>.<name>'`), or the columns in SQLite's `UNIQUE constraint failed: t.a, t.b`.
fn violation_details(message: &str) -> (Option<String>, Vec<String>) {
    if let Some(rest) = message.strip_prefix("Duplicate entry '")
        && let Some(at) = rest.rfind("' for key '")
        && let Some(key) = rest[at + 11..].strip_suffix('\'')
        && !key.is_empty()
        && !key.contains('\'')
    {
        let name = key.split_once('.').map_or(key, |(_, name)| name);
        return (Some(name.to_owned()), Vec::new());
    }
    if let Some(list) = message.strip_prefix("UNIQUE constraint failed: ") {
        let columns = list
            .split(", ")
            .map(|column| column.rsplit('.').next().unwrap_or(column).trim().to_owned())
            .collect();
        return (None, columns);
    }
    (None, Vec::new())
}

/// A keyset bound's sort column: the last row's value there (`None` for a SQL `NULL`), where the
/// order puts the column's nulls, and whether the column can't hold one.
pub(crate) struct SortBound<'a> {
    pub(crate) column: &'a str,
    pub(crate) value: Option<DbValue<'static>>,
    pub(crate) nulls_first: bool,
    pub(crate) not_null: bool,
}

/// The rows after a keyset bound (see [`ModelStore::keyset`]), the key running in the sort's
/// direction: `key op k` alone without a sort column. With one, a value `v` gives
/// `s op= v AND (s op v OR (s = v AND key op k))`, plus `OR s IS NULL` when nulls come after and the
/// column may hold them; a `NULL` gives `s IS NULL AND key op k`, plus `OR s IS NOT NULL` when nulls
/// come first. No comparison matches a `NULL`, so each arm reaches the nulls only on purpose.
pub(crate) fn keyset_predicate(
    key: &str,
    key_value: DbValue<'static>,
    sort: Option<SortBound<'_>>,
    descending: bool,
) -> Condition {
    let beyond = |name: &str, value: DbValue<'static>| {
        if descending {
            col(name).lt(value)
        } else {
            col(name).gt(value)
        }
    };
    let key_after = beyond(key, key_value);
    let Some(sort) = sort else {
        return key_after;
    };
    let column = sort.column;
    let Some(value) = sort.value else {
        let tied = col(column).is_null() & key_after;
        return if sort.nulls_first {
            tied | col(column).is_not_null()
        } else {
            tied
        };
    };
    let from = if descending {
        col(column).le(value.clone())
    } else {
        col(column).ge(value.clone())
    };
    let past = from & (beyond(column, value.clone()) | (col(column).eq(value) & key_after));
    if sort.nulls_first || sort.not_null {
        past
    } else {
        past | col(column).is_null()
    }
}

/// Whether a keyset bound on a column of `kind` carries the value as stored, read in the page's
/// own statement, rather than as the model decodes it: where rebinding the decoded value wouldn't
/// compare the way the `ORDER BY` compares the stored one.
///
/// SQLite compares what each cell holds, and its decoders read several spellings of a date, a
/// time, a timestamp or a UUID (`2026-01-01 01:00:00` and `…T01:00:00+00:00`, other offsets,
/// numbers of seconds or days, unpadded fields, either case) while the encoders write one; a
/// decimal stored as a float reads back rounded, a double read by an `f32` field too, and an
/// integer as a boolean. Only its strings and integers read back as stored. MySQL and MariaDB
/// read any non-zero integer as true, and compare a UUID by its collation, which may tell case
/// apart. PostgreSQL's types and MySQL's others read back exactly (an `f32` field doesn't load
/// from a double column there).
fn stored_bound(driver: laravel::db::Driver, kind: Option<&FieldType>) -> bool {
    use laravel::db::Driver;
    match driver {
        Driver::Sqlite => !matches!(kind, Some(FieldType::String | FieldType::Text | FieldType::Integer)),
        Driver::Postgres => false,
        Driver::MySql | Driver::MariaDb => matches!(kind, Some(FieldType::Bool | FieldType::Uuid)),
    }
}

/// A stored value of a bound (a string, an integer or a float), as it binds.
fn as_stored(value: &Value) -> Option<DbValue<'static>> {
    match value {
        Value::String(text) => Some(DbValue::Text(Some(text.clone().into()))),
        Value::Number(number) => Some(match (number.as_i64(), number.as_u64()) {
            (Some(int), _) => DbValue::BigInteger(Some(int)),
            (None, Some(unsigned)) => DbValue::UnsignedInteger(Some(unsigned)),
            (None, None) => DbValue::Double(number.as_f64()),
        }),
        _ => None,
    }
}

/// A listed value of a bound (as the model's row reads it, a cursor's payload or a custom
/// store's row) as it binds against a column of `kind`, parsed by that kind's own type; `None`
/// when it can't bind exactly: a time with more fractional digits than the connection binds
/// (`precision`), or a value of no scalar shape.
fn listed_bound(kind: Option<&FieldType>, value: &Value, precision: u8) -> Option<DbValue<'static>> {
    let fits = |nanos: i32| nanos.rem_euclid(10_i32.pow(9 - u32::from(precision.min(9)))) == 0;
    Some(match value {
        Value::Bool(flag) => DbValue::Boolean(Some(*flag)),
        Value::Number(number) => match (number.as_i64(), number.as_u64(), kind) {
            #[allow(clippy::cast_precision_loss)]
            (Some(int), _, Some(FieldType::Float)) => DbValue::Double(Some(int as f64)),
            (Some(int), _, _) => DbValue::BigInteger(Some(int)),
            (None, Some(unsigned), _) => DbValue::UnsignedInteger(Some(unsigned)),
            (None, None, _) => DbValue::Double(Some(number.as_f64().filter(|float| float.is_finite())?)),
        },
        Value::String(text) => match kind {
            Some(FieldType::Timestamp) => {
                let at = text.parse::<laravel::time::Timestamp>().ok()?;
                fits(at.subsec_nanosecond()).then_some(DbValue::Timestamp(Some(at)))?
            }
            Some(FieldType::DateTime) => {
                let at = text.parse::<laravel::time::civil::DateTime>().ok()?;
                fits(at.subsec_nanosecond()).then_some(DbValue::DateTime(Some(at)))?
            }
            Some(FieldType::Time) => {
                let at = text.parse::<laravel::time::civil::Time>().ok()?;
                fits(at.subsec_nanosecond()).then_some(DbValue::Time(Some(at)))?
            }
            Some(FieldType::Date) => DbValue::Date(Some(text.parse().ok()?)),
            Some(FieldType::Uuid) => DbValue::Uuid(Some(text.parse().ok()?)),
            Some(FieldType::Decimal) => DbValue::Decimal(Some(std::borrow::Cow::Owned(text.parse().ok()?))),
            // A relation of no known key kind, as a filter binds it: a canonical UUID as one.
            Some(FieldType::Relation(_)) => match text.parse::<uuid::Uuid>() {
                Ok(uuid) if uuid.hyphenated().to_string() == *text => DbValue::Uuid(Some(uuid)),
                _ => DbValue::Text(Some(text.clone().into())),
            },
            _ => DbValue::Text(Some(text.clone().into())),
        },
        _ => return None,
    })
}

/// A column a page reads as stored beside its rows, for their keyset bounds.
struct Capture {
    driver: laravel::db::Driver,
    column: String,
    qualified: String,
    kind: Option<FieldType>,
    /// The name its selections are aliased by (no model column's), and their first position in
    /// the row: they're read by position, so no column of the model can stand in for them.
    alias: String,
    at: usize,
}

impl Capture {
    /// How many selections it adds: on SQLite the cell's storage class and the cell; elsewhere
    /// the column.
    fn width(driver: laravel::db::Driver) -> usize {
        if driver == laravel::db::Driver::Sqlite { 2 } else { 1 }
    }

    /// What the page's statement selects for it, after the model's columns.
    fn selections(&self) -> Vec<laravel::db::Selection> {
        let cell = col(self.qualified.clone()).alias(self.alias.clone());
        if self.driver != laravel::db::Driver::Sqlite {
            return vec![cell];
        }
        let quoted = self
            .qualified
            .split('.')
            .map(|part| format!("\"{}\"", part.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(".");
        vec![
            db::raw!(db::AssertSqlSafe(format!("typeof({quoted})"))).alias(format!("{}_class", self.alias)),
            cell,
        ]
    }

    /// The stored value it read from `row`: `Some(Value::Null)` for a `NULL`, `None` for a cell
    /// that can't be a bound (a blob, a float that isn't finite).
    fn read(&self, row: &db::Row) -> Option<Value> {
        let at = self.at;
        if self.driver != laravel::db::Driver::Sqlite {
            return match &self.kind {
                Some(FieldType::Bool) => Some(row.try_get::<Option<i64>>(at).ok()?.map_or(Value::Null, Value::from)),
                _ => Some(row.try_get::<Option<String>>(at).ok()?.map_or(Value::Null, Value::from)),
            };
        }
        let cell = at + 1;
        match row.try_get::<String>(at).ok()?.as_str() {
            "null" => Some(Value::Null),
            "text" => row.try_get::<String>(cell).ok().map(Value::from),
            "integer" => row.try_get::<i64>(cell).ok().map(Value::from),
            "real" => serde_json::Number::from_f64(row.try_get::<f64>(cell).ok()?).map(Value::Number),
            _ => None,
        }
    }
}

/// [`keyset_predicate`] over a sort column, as one condition, or with `split` as its two arms in
/// the order the rows follow when the bound has a nulls' arm: a value's rows past it, then the
/// nulls after them; or a `NULL`'s remaining nulls by key, then the values after them.
pub(crate) fn keyset_phases(
    key: &str,
    key_value: DbValue<'static>,
    sort: SortBound<'_>,
    descending: bool,
    split: bool,
) -> Vec<Condition> {
    let column = sort.column;
    let arm = match &sort.value {
        Some(_) if split && !sort.nulls_first && !sort.not_null => col(column).is_null(),
        None if split && sort.nulls_first => col(column).is_not_null(),
        _ => return vec![keyset_predicate(key, key_value, Some(sort), descending)],
    };
    // The bound without its nulls' arm.
    let first = SortBound {
        nulls_first: false,
        not_null: true,
        ..sort
    };
    let first = keyset_predicate(key, key_value, Some(first), descending);
    vec![first, arm]
}

/// Whether a sort puts `NULL`s before every value: where `nulls` says, else where `driver` puts
/// them natively (SQLite, MySQL and MariaDB order `NULL` below every value, PostgreSQL above).
pub(crate) fn nulls_first(driver: laravel::db::Driver, descending: bool, nulls: Option<crate::schema::Nulls>) -> bool {
    match nulls {
        Some(crate::schema::Nulls::First) => true,
        Some(crate::schema::Nulls::Last) => false,
        None => !matches!(driver, laravel::db::Driver::Postgres) != descending,
    }
}

/// The `ORDER BY` terms that sort by `expr` (descending when `descending`) with its `NULL`s where
/// `nulls` puts them on `driver`: SQLite, MySQL and MariaDB order `NULL` below every value,
/// PostgreSQL above. Where that already puts them in place the sort is `expr` alone; otherwise an
/// `(expr IS NULL)` term goes first, built from the expression itself so its bindings (a
/// correlated subquery's scope values) come along. Booleans sort false before true everywhere, so
/// that term ascending puts `NULL`s last.
pub(crate) fn null_placed(
    expr: Expr,
    descending: bool,
    nulls: Option<crate::schema::Nulls>,
    driver: Option<laravel::db::Driver>,
) -> Vec<laravel::db::Order> {
    let direct = |expr: Expr| if descending { expr.desc() } else { expr.asc() };
    let (Some(placement), Some(driver)) = (nulls, driver) else {
        return vec![direct(expr)];
    };
    let want_first = nulls_first(driver, descending, Some(placement));
    if nulls_first(driver, descending, None) == want_first {
        return vec![direct(expr)];
    }
    let is_null = laravel::db::IntoExpr::into_expr(expr.clone().is_null());
    let placed = if want_first { is_null.desc() } else { is_null.asc() };
    vec![placed, direct(expr)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each term of `orders` as `(is the IS NULL term, descending)`.
    fn shape(orders: &[laravel::db::Order]) -> Vec<(bool, bool)> {
        orders
            .iter()
            .map(|order| {
                let debug = format!("{order:?}");
                (debug.contains("Condition(Null("), debug.contains("direction: Desc"))
            })
            .collect()
    }

    #[test]
    fn null_placement_adds_a_term_only_where_the_driver_disagrees() {
        use crate::schema::Nulls::{First, Last};
        use laravel::db::Driver::{MariaDb, MySql, Postgres, Sqlite};

        let placed = |driver, descending, nulls| shape(&null_placed(col("x"), descending, Some(nulls), Some(driver)));
        // NULL is the smallest value on SQLite, MySQL and MariaDB.
        for driver in [Sqlite, MySql, MariaDb] {
            assert_eq!(
                placed(driver, false, Last),
                [(true, false), (false, false)],
                "{driver:?}"
            );
            assert_eq!(placed(driver, true, Last), [(false, true)], "{driver:?}");
            assert_eq!(placed(driver, false, First), [(false, false)], "{driver:?}");
            assert_eq!(placed(driver, true, First), [(true, true), (false, true)], "{driver:?}");
        }
        // And the largest on PostgreSQL.
        assert_eq!(placed(Postgres, false, Last), [(false, false)]);
        assert_eq!(placed(Postgres, true, Last), [(true, false), (false, true)]);
        assert_eq!(placed(Postgres, false, First), [(true, true), (false, false)]);
        assert_eq!(placed(Postgres, true, First), [(false, true)]);
        // No placement: the expression alone.
        assert_eq!(
            shape(&null_placed(col("x"), true, None, Some(Postgres))),
            [(false, true)]
        );
    }

    /// The `ORDER BY` each driver's grammar compiles the placements to, on a connection that never
    /// dials its server.
    #[test]
    fn null_placement_compiles_on_every_driver() {
        use crate::schema::Nulls::{First, Last};
        use laravel::config::database::{ConnectionConfig, Database};

        let manager = laravel::db::DatabaseManager::new(&Database::default(), std::env::temp_dir());
        let order_by_with = |url: &str, descending: bool, nulls: Option<crate::schema::Nulls>| {
            let connection = manager.connect(ConnectionConfig::new(url)).expect("a connection");
            let driver = connection.driver();
            let mut query = connection.table("t");
            for order in null_placed(col("x"), descending, nulls, Some(driver)) {
                query = query.order_by(order);
            }
            let sql = query.to_sql().expect("compiled").text().to_owned();
            sql.split_once(" order by ")
                .map(|(_, order)| order.to_owned())
                .expect("an order by")
        };
        let order_by = |url: &str, descending: bool, nulls| order_by_with(url, descending, Some(nulls));
        let smallest = [
            ("sqlite::memory:", '`'),
            ("mysql://u:p@127.0.0.1:1/x", '`'),
            ("mariadb://u:p@127.0.0.1:1/x", '`'),
        ];
        for (url, q) in smallest {
            let x = format!("{q}x{q}");
            assert_eq!(
                order_by(url, false, Last),
                format!("({x} is null) asc, {x} asc"),
                "{url}"
            );
            assert_eq!(order_by(url, true, Last), format!("{x} desc"), "{url}");
            assert_eq!(order_by(url, false, First), format!("{x} asc"), "{url}");
            assert_eq!(
                order_by(url, true, First),
                format!("({x} is null) desc, {x} desc"),
                "{url}"
            );
            assert_eq!(order_by_with(url, false, None), format!("{x} asc"), "{url}");
            assert_eq!(order_by_with(url, true, None), format!("{x} desc"), "{url}");
        }
        let pg = "postgres://u:p@127.0.0.1:1/x";
        assert_eq!(order_by(pg, false, Last), "\"x\" asc");
        assert_eq!(order_by(pg, true, Last), "(\"x\" is null) asc, \"x\" desc");
        assert_eq!(order_by(pg, false, First), "(\"x\" is null) desc, \"x\" asc");
        assert_eq!(order_by(pg, true, First), "\"x\" desc");
        assert_eq!(order_by_with(pg, false, None), "\"x\" asc");
        assert_eq!(order_by_with(pg, true, None), "\"x\" desc");
    }

    #[test]
    fn nulls_first_follows_the_placement_then_the_driver() {
        use crate::schema::Nulls::{First, Last};
        use laravel::db::Driver::{MariaDb, MySql, Postgres, Sqlite};

        for driver in [Sqlite, MySql, MariaDb, Postgres] {
            for descending in [false, true] {
                assert!(nulls_first(driver, descending, Some(First)), "{driver:?}");
                assert!(!nulls_first(driver, descending, Some(Last)), "{driver:?}");
            }
        }
        for driver in [Sqlite, MySql, MariaDb] {
            assert!(nulls_first(driver, false, None), "{driver:?}");
            assert!(!nulls_first(driver, true, None), "{driver:?}");
        }
        assert!(!nulls_first(Postgres, false, None));
        assert!(nulls_first(Postgres, true, None));
    }

    /// The `WHERE` each keyset row compiles to, with its bindings, on a connection that never
    /// dials its server.
    #[test]
    fn keyset_predicates_compile_row_by_row() {
        use laravel::config::database::{ConnectionConfig, Database};

        let manager = laravel::db::DatabaseManager::new(&Database::default(), std::env::temp_dir());
        let connection = manager
            .connect(ConnectionConfig::new("sqlite::memory:"))
            .expect("a connection");
        let compiled = |sort: Option<SortBound<'_>>, descending: bool| {
            let condition = keyset_predicate("id", DbValue::BigInteger(Some(7)), sort, descending);
            let sql = connection.table("t").filter(condition).to_sql().expect("compiled");
            let text = sql
                .text()
                .split_once(" where ")
                .map(|(_, w)| w.to_owned())
                .expect("a where");
            (text, format!("{:?}", sql.bindings()))
        };
        let bound = |value: Option<i64>, nulls_first, not_null| SortBound {
            column: "s",
            value: value.map(|value| DbValue::BigInteger(Some(value))),
            nulls_first,
            not_null,
        };
        // The key alone.
        assert_eq!(compiled(None, true).0, "`id` < ?");
        assert_eq!(compiled(None, false).0, "`id` > ?");
        let core = |op: &str, op_eq: &str| format!("`s` {op_eq} ? and (`s` {op} ? or (`s` = ? and `id` {op} ?))");
        // A column known not null.
        assert_eq!(compiled(Some(bound(Some(3), false, true)), false).0, core(">", ">="));
        assert_eq!(compiled(Some(bound(Some(3), false, true)), true).0, core("<", "<="));
        // Nulls after, the column may hold them.
        assert_eq!(
            compiled(Some(bound(Some(3), false, false)), false).0,
            format!("({}) or `s` is null", core(">", ">="))
        );
        assert_eq!(
            compiled(Some(bound(Some(3), false, false)), true).0,
            format!("({}) or `s` is null", core("<", "<="))
        );
        // Nulls before, already passed.
        assert_eq!(compiled(Some(bound(Some(3), true, false)), false).0, core(">", ">="));
        assert_eq!(compiled(Some(bound(Some(3), true, true)), true).0, core("<", "<="));
        // A NULL bound, nulls after: the remaining nulls by key.
        assert_eq!(
            compiled(Some(bound(None, false, false)), false).0,
            "`s` is null and `id` > ?"
        );
        assert_eq!(
            compiled(Some(bound(None, false, true)), true).0,
            "`s` is null and `id` < ?"
        );
        // A NULL bound, nulls before: the remaining nulls, then every value.
        assert_eq!(
            compiled(Some(bound(None, true, false)), false).0,
            "(`s` is null and `id` > ?) or `s` is not null"
        );
        assert_eq!(
            compiled(Some(bound(None, true, false)), true).0,
            "(`s` is null and `id` < ?) or `s` is not null"
        );
        // The value binds three times, the key once.
        let (_, bindings) = compiled(Some(bound(Some(3), false, false)), false);
        assert_eq!(bindings.matches("3").count(), 3, "{bindings}");
        assert_eq!(bindings.matches("7").count(), 1, "{bindings}");
    }

    #[test]
    fn a_split_bound_reads_its_arms_in_row_order() {
        use laravel::config::database::{ConnectionConfig, Database};

        let manager = laravel::db::DatabaseManager::new(&Database::default(), std::env::temp_dir());
        let connection = manager
            .connect(ConnectionConfig::new("sqlite::memory:"))
            .expect("a connection");
        let phases = |value: Option<i64>, nulls_first, not_null, descending, split| {
            let sort = SortBound {
                column: "s",
                value: value.map(|value| DbValue::BigInteger(Some(value))),
                nulls_first,
                not_null,
            };
            keyset_phases("id", DbValue::BigInteger(Some(7)), sort, descending, split)
                .into_iter()
                .map(|condition| {
                    let sql = connection.table("t").filter(condition).to_sql().expect("compiled");
                    sql.text().split_once(" where ").expect("a where").1.to_owned()
                })
                .collect::<Vec<_>>()
        };
        let core = "`s` >= ? and (`s` > ? or (`s` = ? and `id` > ?))";
        // Nulls after: the values past the bound, then the nulls after them.
        assert_eq!(phases(Some(3), false, false, false, true), [core, "`s` is null"]);
        // A NULL bound, nulls before: the remaining nulls by key, then the values after them.
        assert_eq!(
            phases(None, true, false, false, true),
            ["`s` is null and `id` > ?", "`s` is not null"]
        );
        // Rows without a nulls' arm, and any row unsplit, stay one condition.
        assert_eq!(phases(Some(3), false, true, false, true), [core]);
        assert_eq!(phases(Some(3), true, false, false, true), [core]);
        assert_eq!(phases(None, false, false, false, true), ["`s` is null and `id` > ?"]);
        assert_eq!(
            phases(Some(3), false, false, false, false),
            [format!("({core}) or `s` is null")]
        );
        assert_eq!(
            phases(None, true, false, false, false),
            ["(`s` is null and `id` > ?) or `s` is not null"]
        );
    }

    #[test]
    fn the_null_term_keeps_the_expressions_bindings() {
        let bound = laravel::db::table("t").select([col("v")]).filter(col("k").eq(7_i64));
        let expr = laravel::db::IntoExpr::into_expr(bound);
        let orders = null_placed(
            expr,
            false,
            Some(crate::schema::Nulls::Last),
            Some(laravel::db::Driver::Sqlite),
        );
        assert_eq!(orders.len(), 2);
        for order in &orders {
            assert!(format!("{order:?}").contains("BigInteger(Some(7))"), "{order:?}");
        }
    }

    #[test]
    fn unique_violations_name_their_index_or_columns() {
        assert_eq!(
            violation_details("Duplicate entry 'a@b.c' for key 'users.users_email_unique'"),
            (Some("users_email_unique".to_owned()), Vec::new())
        );
        assert_eq!(
            violation_details("Duplicate entry 'x' for key 'products_sku_unique'"),
            (Some("products_sku_unique".to_owned()), Vec::new())
        );
        assert_eq!(
            violation_details("Duplicate entry 'it's' for key 'odd"),
            (None, Vec::new()),
            "an unparsable message gives no name"
        );
        assert_eq!(
            violation_details("UNIQUE constraint failed: products.supplier_id, products.sku"),
            (None, vec!["supplier_id".to_owned(), "sku".to_owned()])
        );
        assert_eq!(violation_details("something else"), (None, Vec::new()));
    }

    #[test]
    fn string_keys_are_taken_literally() {
        assert_eq!(parse_key::<String>("\"a\"").unwrap(), "\"a\"");
        assert_eq!(parse_key::<String>("42").unwrap(), "42");
        assert_eq!(parse_key::<i64>("42").unwrap(), 42);
        assert!(parse_key::<i64>("\"42\"").is_err());
        assert!(parse_key::<i64>("4x").is_err());
    }

    #[test]
    fn typed_filter_values_never_fall_back_to_text() {
        let integer = Some(&FieldType::Integer);
        assert!(coerce("id", integer, &FilterValue::Str("abc".into())).is_err());
        assert!(coerce("n", Some(&FieldType::Float), &FilterValue::Str("NaN".into())).is_err());
        assert!(coerce("b", Some(&FieldType::Bool), &FilterValue::Str("yes".into())).is_err());
        assert_eq!(
            coerce("id", integer, &FilterValue::Str("7".into())).unwrap(),
            Some(DbValue::BigInteger(Some(7)))
        );
        let uuid = "67e55044-10b1-426f-9247-bb680e5fe0c8";
        let relation = FieldType::Relation(crate::schema::RelationDef::new("t", "name"));
        assert!(matches!(
            coerce("fk", Some(&relation), &FilterValue::Str(uuid.into())).unwrap(),
            Some(DbValue::Uuid(Some(_)))
        ));
        assert!(matches!(
            coerce("fk", Some(&relation), &FilterValue::Str("7".into())).unwrap(),
            Some(DbValue::BigInteger(Some(7)))
        ));
    }

    #[test]
    fn typed_values_convert_to_the_column_kind_or_are_refused() {
        let ok = |kind: FieldType, value: FilterValue| coerce("c", Some(&kind), &value).expect("converts");
        let refused = |kind: FieldType, value: FilterValue| coerce("c", Some(&kind), &value).is_err();
        assert_eq!(
            ok(FieldType::String, FilterValue::Int(2138)),
            Some(DbValue::Text(Some("2138".to_owned().into())))
        );
        assert_eq!(
            ok(FieldType::Text, FilterValue::Uuid(uuid::Uuid::nil())),
            Some(DbValue::Text(Some(uuid::Uuid::nil().hyphenated().to_string().into())))
        );
        assert_eq!(
            ok(FieldType::Integer, FilterValue::Bool(true)),
            Some(DbValue::BigInteger(Some(1)))
        );
        assert_eq!(
            ok(FieldType::Integer, FilterValue::Float(3.0)),
            Some(DbValue::BigInteger(Some(3)))
        );
        assert_eq!(
            ok(FieldType::Float, FilterValue::Int(3)),
            Some(DbValue::Double(Some(3.0)))
        );
        assert_eq!(
            ok(FieldType::Bool, FilterValue::Int(0)),
            Some(DbValue::Boolean(Some(false)))
        );
        assert!(refused(FieldType::Integer, FilterValue::Uuid(uuid::Uuid::nil())));
        assert!(refused(FieldType::Integer, FilterValue::Float(3.5)));
        assert!(refused(FieldType::String, FilterValue::Bool(true)));
        assert!(refused(FieldType::Bool, FilterValue::Int(2)));
        assert!(refused(FieldType::Uuid, FilterValue::Int(7)));
        assert!(refused(FieldType::Date, FilterValue::Int(7)));
    }

    #[test]
    fn non_canonical_and_undeclared_text_stays_text() {
        let text = |raw: &str| Some(DbValue::Text(Some(raw.to_owned().into())));
        let relation = FieldType::Relation(crate::schema::RelationDef::new("t", "name"));
        for raw in ["02138", "+7", "67E55044-10B1-426F-9247-BB680E5FE0C8"] {
            assert_eq!(
                coerce("fk", Some(&relation), &FilterValue::Str(raw.into())).unwrap(),
                text(raw)
            );
        }
        for raw in ["02138", "2138", "67e55044-10b1-426f-9247-bb680e5fe0c8"] {
            assert_eq!(
                coerce("tenant_code", None, &FilterValue::Str(raw.into())).unwrap(),
                text(raw)
            );
        }
        let uuid: uuid::Uuid = "67e55044-10b1-426f-9247-bb680e5fe0c8".parse().unwrap();
        assert_eq!(
            coerce("tenant_id", None, &FilterValue::Uuid(uuid)).unwrap(),
            Some(DbValue::Uuid(Some(uuid)))
        );
    }

    /// A single-precision value bounds as the double it widens to, whichever way `serde_json`
    /// writes floats: not the shortest decimal that reads back as the `f32`, the double its
    /// `arbitrary_precision` feature would give.
    #[test]
    fn a_single_precision_bound_is_the_double_it_widens_to() {
        for float in [0.1_f32, -3.3, 1.0e-7, 16_777_217.0, f32::MIN_POSITIVE, f32::MAX] {
            let bound = bound_json(&DbValue::Real(Some(float)));
            let widened = f64::from(float);
            assert_eq!(bound.as_f64().map(f64::to_bits), Some(widened.to_bits()), "{float}");
            assert_eq!(
                serde_json::from_str::<f64>(&bound.to_string()).map(f64::to_bits).ok(),
                Some(widened.to_bits()),
                "{float}: its JSON reads back as the widened double"
            );
        }
        assert_eq!(bound_json(&DbValue::Real(None)), Value::Null);
    }
}
