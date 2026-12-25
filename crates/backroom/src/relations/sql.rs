//! The one query builder of relation plans: it owns every alias, join and
//! correlation, and renders a [`RelationPlan`] in exactly one of its two renderings.
//!
//! - **Correlated** (inside the source's own query): [`sort_expr`] and [`exists`].
//! - **Batched** (uncorrelated, at most [`MAX_BATCH`] keys): [`batch`] / [`fetch`] for via values,
//!   counts, sums and many keys, [`one_parent_keys`] / [`fetch_one`] for one record, [`search_in`]
//!   for search, and [`membership`] for a many tab.
//!
//! Hop targets and pivots read under aliases from a reserved namespace (`__br_r1`, `__br_r2`,
//! `__br_p1`), never equal to a table name of the statement. The only raw SQL is `COALESCE(..)`
//! and `ROW_NUMBER() OVER (..)`, which laravel's builder doesn't model: their identifiers go
//! through [`quote`], and no value is ever interpolated (they hold none; keys and limits are bound).

#![allow(
    dead_code,
    reason = "the readers (list, count, sort, search, predicates, tabs) use only some of these"
)]

use std::collections::{BTreeMap, BTreeSet};

use laravel::db::{self, AssertSqlSafe, Builder, Condition, Driver, Expr, Raw, Row, Value as DbValue, col};
use serde_json::Value;

use super::paths::{Decl, HopKind};
use super::plan::{Link, Reads, RelationPlan};
use crate::context::{BackroomError, BackroomResult};
use crate::resource::ErasedResource;
use crate::schema::FieldType;

/// The reserved alias of the first hop's target.
pub(crate) const R1: &str = "__br_r1";
/// The reserved alias of the second hop's target.
pub(crate) const R2: &str = "__br_r2";
/// The reserved alias of a many hop's pivot.
pub(crate) const P1: &str = "__br_p1";
/// The reserved alias of the many-keys window's derived table.
const WINDOW: &str = "__br_w";

/// The selected column names of the batched rendering.
const K: &str = "__br_k";
const V: &str = "__br_v";
const N: &str = "__br_n";

/// The most parent keys one batched query binds.
pub(crate) const MAX_BATCH: usize = 500;

/// Hands out aliases from the reserved namespace: each is distinct from every table name of the
/// statement and from every alias already handed out, compared case-insensitively (SQLite and
/// MySQL fold identifier case). On a collision the alias takes a counter: `__br_r1_2`, `__br_r1_3`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Aliases {
    taken: Vec<String>,
}

impl Aliases {
    /// An allocator for a statement over `tables`.
    pub(crate) fn new<S: Into<String>>(tables: impl IntoIterator<Item = S>) -> Self {
        Self {
            taken: tables.into_iter().map(Into::into).collect(),
        }
    }

    /// An allocator for `decl`'s statement: its source, every hop target and every pivot.
    pub(crate) fn for_decl(decl: &Decl) -> Self {
        Self::new(Layout::tables(decl))
    }

    /// Marks `name` (a table or an outer alias) as taken.
    pub(crate) fn reserve(&mut self, name: impl Into<String>) {
        let name = name.into();
        if !self.is_taken(&name) {
            self.taken.push(name);
        }
    }

    fn is_taken(&self, name: &str) -> bool {
        self.taken.iter().any(|taken| taken.eq_ignore_ascii_case(name))
    }

    /// The first free alias of `base`: `base` itself, else `base_2`, `base_3`, …
    pub(crate) fn alloc(&mut self, base: &str) -> String {
        let mut candidate = base.to_owned();
        let mut counter = 1_u32;
        while self.is_taken(&candidate) {
            counter += 1;
            candidate = format!("{base}_{counter}");
        }
        self.taken.push(candidate.clone());
        candidate
    }
}

/// The aliases of one declaration's statement: the source's qualifier, then each hop's target and
/// pivot aliases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) source: String,
    pub(crate) tables: Vec<&'static str>,
    pub(crate) hops: Vec<HopLayout>,
}

/// One hop's aliases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HopLayout {
    pub(crate) alias: String,
    pub(crate) pivot: Option<String>,
}

impl Layout {
    /// Every table name `decl`'s statement names: the source, each hop target and each pivot.
    pub(crate) fn tables(decl: &Decl) -> Vec<&'static str> {
        let mut tables = Vec::new();
        if let Some(first) = decl.hops.first() {
            tables.push(first.source_model.table);
        }
        for hop in &decl.hops {
            tables.push(hop.target_model.table);
            if let HopKind::Many(pivot) = &hop.kind {
                tables.push(pivot.table);
            }
        }
        tables
    }

    /// Allocates `decl`'s aliases from `aliases`, correlating with `source` (the source table, or
    /// an outer plan's alias).
    pub(crate) fn allocate(decl: &Decl, source: &str, aliases: &mut Aliases) -> Self {
        let tables = Self::tables(decl);
        for table in &tables {
            aliases.reserve(*table);
        }
        aliases.reserve(source);
        let hops = decl
            .hops
            .iter()
            .enumerate()
            .map(|(index, hop)| HopLayout {
                alias: aliases.alloc(if index == 0 { R1 } else { R2 }),
                pivot: matches!(hop.kind, HopKind::Many(_)).then(|| aliases.alloc(P1)),
            })
            .collect();
        Self {
            source: source.to_owned(),
            tables,
            hops,
        }
    }

    /// The boot assertion: the source's qualifier and every alias are pairwise distinct, and
    /// no alias equals a table name of the statement.
    ///
    /// # Errors
    ///
    /// Names the colliding names.
    pub(crate) fn check(&self) -> Result<(), String> {
        let mut qualifiers: Vec<&str> = vec![self.source.as_str()];
        for hop in &self.hops {
            qualifiers.push(&hop.alias);
            qualifiers.extend(hop.pivot.as_deref());
        }
        for (index, name) in qualifiers.iter().enumerate() {
            if let Some(other) = qualifiers[index + 1..]
                .iter()
                .find(|other| other.eq_ignore_ascii_case(name))
            {
                return Err(format!("`{name}` and `{other}` qualify two sides of one statement"));
            }
            if index > 0
                && let Some(table) = self.tables.iter().find(|table| table.eq_ignore_ascii_case(name))
            {
                return Err(format!("the alias `{name}` shadows the table `{table}`"));
            }
        }
        Ok(())
    }

    /// The aliases, in order (each target, then its pivot).
    pub(crate) fn aliases(&self) -> Vec<String> {
        let mut aliases = Vec::new();
        for hop in &self.hops {
            aliases.push(hop.alias.clone());
            aliases.extend(hop.pivot.clone());
        }
        aliases
    }
}

/// The boot assertion for one declared plan: its static layout (the same allocation every request
/// makes) qualifies every side distinctly.
///
/// # Errors
///
/// A boot error naming the declaration.
pub(crate) fn check_decl(decl: &Decl) -> Result<(), String> {
    let source = decl.hops.first().map_or("", |hop| hop.source_model.table);
    Layout::allocate(decl, source, &mut Aliases::for_decl(decl))
        .check()
        .map_err(|error| format!("`{}`: {error} (a backroom bug; please report it)", decl.id))
}

/// How a key binds and decodes: the key field's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyKind {
    Integer,
    Uuid,
    Text,
}

impl KeyKind {
    /// The kind of `res`'s key field.
    pub(crate) fn of(res: &dyn ErasedResource) -> Self {
        match res.field(res.id_field()).map(|field| &field.kind) {
            Some(FieldType::Integer) => Self::Integer,
            Some(FieldType::Uuid) => Self::Uuid,
            _ => Self::Text,
        }
    }

    /// The field kind a value bound as this kind takes.
    pub(crate) fn field_type(self) -> FieldType {
        match self {
            Self::Integer => FieldType::Integer,
            Self::Uuid => FieldType::Uuid,
            Self::Text => FieldType::String,
        }
    }

    /// `key` bound as this kind, or `None` when it can't be one (it then matches nothing).
    pub(crate) fn bind(self, key: &Value) -> Option<DbValue<'static>> {
        match (self, key) {
            (Self::Integer, Value::Number(number)) => number.as_i64().map(|int| DbValue::BigInteger(Some(int))),
            (Self::Integer, Value::String(text)) => text
                .parse::<i64>()
                .ok()
                .filter(|int| int.to_string() == *text)
                .map(|int| DbValue::BigInteger(Some(int))),
            (Self::Uuid, Value::String(text)) => text.parse::<uuid::Uuid>().ok().map(|uuid| DbValue::Uuid(Some(uuid))),
            (Self::Text, Value::String(text)) => Some(DbValue::Text(Some(text.clone().into()))),
            (Self::Text, Value::Number(number)) => Some(DbValue::Text(Some(number.to_string().into()))),
            _ => None,
        }
    }

    /// The key in column `index` of `row`, as JSON (`None` for SQL `NULL`).
    pub(crate) fn decode(self, row: &Row, index: usize) -> laravel::Result<Option<Value>> {
        Ok(match self {
            Self::Integer => row.try_get::<Option<i64>>(index)?.map(Value::from),
            Self::Uuid => row
                .try_get::<Option<uuid::Uuid>>(index)?
                .map(|uuid| Value::String(uuid.hyphenated().to_string())),
            Self::Text => row.try_get::<Option<String>>(index)?.map(Value::String),
        })
    }
}

/// `identifier` (optionally `alias.column`) quoted for `driver`, each part on its own, doubling any
/// quote character inside: backticks on SQLite (which reads an unresolved double-quoted name as a
/// string), MySQL and MariaDB, double quotes on PostgreSQL. Only for the raw SQL pieces; everything
/// else goes through laravel's builder, which quotes the same way.
pub(crate) fn quote(driver: Driver, identifier: &str) -> String {
    let mark = match driver {
        Driver::Postgres => '"',
        Driver::MySql | Driver::MariaDb | Driver::Sqlite => '`',
    };
    let mut quoted = String::with_capacity(identifier.len() + 4);
    for (index, part) in identifier.split('.').enumerate() {
        if index > 0 {
            quoted.push('.');
        }
        quoted.push(mark);
        for c in part.chars() {
            if c == mark {
                quoted.push(mark);
            }
            quoted.push(c);
        }
        quoted.push(mark);
    }
    quoted
}

/// `COALESCE(SUM(column), 0)`: an empty sum orders as it shows.
fn coalesced_sum(driver: Driver, column: &str) -> Raw {
    db::raw!(AssertSqlSafe(format!("COALESCE(SUM({}), 0)", quote(driver, column))))
}

/// `ROW_NUMBER() OVER (PARTITION BY partition ORDER BY order)` (laravel's `row_number` is
/// crate-private).
fn row_number(driver: Driver, partition: &str, order: &str) -> Raw {
    db::raw!(AssertSqlSafe(format!(
        "ROW_NUMBER() OVER (PARTITION BY {} ORDER BY {})",
        quote(driver, partition),
        quote(driver, order)
    )))
}

fn qualified(qualifier: &str, column: &str) -> String {
    format!("{qualifier}.{column}")
}

fn aliased(table: &str, alias: &str) -> String {
    format!("{table} as {alias}")
}

/// The hop chain with every hop's target set `Cn` and `F`, uncorrelated and selecting nothing yet:
/// `FROM T1 r1 [JOIN T2 r2 ON r2.key = r1.fk2]`, or `FROM P p1 JOIN T r1 ON r1.key =
/// p1.related_col`.
fn chain(plan: &RelationPlan) -> BackroomResult<Builder> {
    let first = &plan.hops[0];
    let target = &first.target;
    let mut query = match (&first.link, &first.pivot) {
        (Link::Many, Some(pivot)) => db::table(aliased(pivot.table, &pivot.alias)).join(
            aliased(target.table, &target.alias),
            col(qualified(&target.alias, target.key)).eq(col(qualified(&pivot.alias, pivot.related_col))),
        ),
        (Link::Many, None) => return Err(BackroomError::Internal("a many hop without a pivot".to_owned())),
        _ => db::table(aliased(target.table, &target.alias)),
    };
    for pair in plan.hops.windows(2) {
        let (previous, hop) = (&pair[0].target, &pair[1]);
        let Link::BelongsTo { fk } = hop.link else {
            return Err(BackroomError::Internal("only belongs-to hops chain".to_owned()));
        };
        query = query.join(
            aliased(hop.target.table, &hop.target.alias),
            col(qualified(&hop.target.alias, hop.target.key)).eq(col(qualified(&previous.alias, fk))),
        );
    }
    for hop in &plan.hops {
        query = query.filter(hop.condition.clone());
    }
    if let Some(feature) = &plan.feature {
        query = query.filter(feature.clone());
    }
    Ok(on_connection(plan, query))
}

fn on_connection(plan: &RelationPlan, query: Builder) -> Builder {
    match plan.connection {
        Some(name) => query.connection(name),
        None => query,
    }
}

/// The first hop's correlation, `(inner, outer)`: `(r1.key, src.fk)` for belongs-to, `(r1.fk,
/// src.key)` for has-many, `(p1.parent_col, src.key)` for many. The batched rendering keys its
/// rows by `inner`.
fn correlation(plan: &RelationPlan) -> BackroomResult<(String, String)> {
    let first = &plan.hops[0];
    let source = &plan.source;
    Ok(match (&first.link, &first.pivot) {
        (Link::BelongsTo { fk }, _) => (
            qualified(&first.target.alias, first.target.key),
            qualified(&source.qualifier, fk),
        ),
        (Link::HasMany { fk }, _) => (
            qualified(&first.target.alias, fk),
            qualified(&source.qualifier, source.key),
        ),
        (Link::Many, Some(pivot)) => (
            qualified(&pivot.alias, pivot.parent_col),
            qualified(&source.qualifier, source.key),
        ),
        (Link::Many, None) => return Err(BackroomError::Internal("a many hop without a pivot".to_owned())),
    })
}

/// The kind of the keys the batched rendering is keyed by: the first target's key for belongs-to
/// (the parents' FK values), the source's key otherwise.
fn batch_key_kind(plan: &RelationPlan) -> KeyKind {
    match plan.hops[0].link {
        Link::BelongsTo { .. } => plan.hops[0].target.key_kind,
        Link::HasMany { .. } | Link::Many => plan.source.key_kind,
    }
}

/// The column the plan reads at the end: the via or summed column, or the last target's key.
fn value_column(plan: &RelationPlan) -> String {
    let last = &plan.last().target;
    match &plan.reads {
        Reads::Via { column, .. } | Reads::Sum { column, .. } => qualified(&last.alias, column),
        Reads::Count | Reads::Keys { .. } => qualified(&last.alias, last.key),
    }
}

// --- The correlated rendering ----------------------------------------------------------------------

/// The sort expression of a via, count or sum field, correlated with the source's own query:
/// `(SELECT r1.col FROM T1 r1 WHERE r1.key = src.fk AND C1)`, `(SELECT COUNT(*) …)` (already `0`
/// on no rows) or `(SELECT COALESCE(SUM(r1.col), 0) …)`. A row outside the target set sorts as
/// `NULL` (via) or `0` (aggregates).
///
/// # Errors
///
/// A many field (its keys don't sort), or a broken plan.
pub(crate) fn sort_expr(plan: &RelationPlan) -> BackroomResult<Expr> {
    let (inner, outer) = correlation(plan)?;
    let query = chain(plan)?.filter(col(inner).eq(col(outer)));
    let value = value_column(plan);
    let query = match &plan.reads {
        Reads::Via { .. } => query.select([col(value)]),
        Reads::Count => query.select([col("*").count()]),
        Reads::Sum { .. } => query.select([coalesced_sum(plan.driver, &value)]),
        Reads::Keys { .. } => return Err(BackroomError::Unsupported("sorting by a many field")),
    };
    Ok(db::expr(query))
}

/// The most relation `EXISTS` one statement keeps flattenable (see [`exists`]).
pub(crate) const SEMIJOIN_MAX: usize = 4;

/// `EXISTS (SELECT 1 FROM <the hops> WHERE <correlation> AND C1 [AND C2] AND F)` (`has`,
/// `Clause::has`, `Clause::related`), or its negation: `NOT EXISTS (..)` for `doesnt_have` /
/// `has_none`, and `src.fk IS NULL OR NOT EXISTS (..)` for a negated `Clause::related`.
///
/// `no_semijoin` (a statement with more than [`SEMIJOIN_MAX`] of them) opts the subquery out of
/// MySQL's semijoin flattening: planning ten flattened `EXISTS` takes seconds, and each one more
/// about ten times longer. PostgreSQL and SQLite read the hint as a comment.
///
/// # Errors
///
/// A broken plan.
pub(crate) fn exists(plan: &RelationPlan, negate: bool, no_semijoin: bool) -> BackroomResult<Condition> {
    let (inner, outer) = correlation(plan)?;
    let one = if no_semijoin {
        db::raw!("/*+ NO_SEMIJOIN() */ 1")
    } else {
        db::raw!("1")
    };
    let query = chain(plan)?.filter(col(inner).eq(col(&outer))).select([one]);
    let exists = db::exists(query);
    Ok(match (negate, &plan.hops[0].link) {
        (false, _) => exists,
        (true, Link::BelongsTo { .. }) => col(outer).is_null() | !exists,
        (true, _) => !exists,
    })
}

// --- The batched rendering -------------------------------------------------------------------------

/// The batched query over `keys` (at most [`MAX_BATCH`]; the caller chunks), selecting `(k, v)`:
///
/// - via: `SELECT r1.key AS k, rN.col AS v FROM T1 r1 [JOIN T2 r2 ..] WHERE r1.key IN (:fks) AND
///   C1 [AND C2]`, keyed by the parents' FK (the **first-hop key**);
/// - count / sum: `SELECT r1.fk AS k, COUNT(*) / SUM(r1.col) AS v .. WHERE r1.fk IN (:keys) AND C1
///   [AND F] GROUP BY r1.fk` (many: by `p1.parent_col`); a missing `k` is `0`;
/// - many keys: the same `FROM` and `WHERE`, numbered by `ROW_NUMBER() OVER (PARTITION BY
///   p1.parent_col ORDER BY r1.key)`, keeping rows numbered `≤ max_items + 1`, ordered by `(k, n)`.
///
/// `None` when no key can bind (nothing to read).
///
/// # Errors
///
/// A broken plan.
pub(crate) fn batch(plan: &RelationPlan, keys: &[Value]) -> BackroomResult<Option<Builder>> {
    let kind = batch_key_kind(plan);
    let bound: Vec<DbValue<'static>> = keys.iter().filter_map(|key| kind.bind(key)).collect();
    if bound.is_empty() {
        return Ok(None);
    }
    let (inner, _) = correlation(plan)?;
    let value = value_column(plan);
    let base = chain(plan)?.filter(col(&inner).is_in(bound));
    Ok(Some(match &plan.reads {
        Reads::Via { .. } => base.select((col(&inner).alias(K), col(&value).alias(V))),
        Reads::Count => base
            .select((col(&inner).alias(K), col("*").count().alias(V)))
            .group_by([col(&inner)]),
        Reads::Sum { .. } => base
            .select((col(&inner).alias(K), col(&value).sum().alias(V)))
            .group_by([col(&inner)]),
        Reads::Keys { max_items } => windowed(plan, base, *max_items, &inner, &value),
    }))
}

/// The many-keys window over `base` (the hop chain, already filtered): `base` numbered by
/// `ROW_NUMBER() OVER (PARTITION BY inner ORDER BY value)`, keeping rows numbered `≤ max_items +
/// 1`, ordered by `(k, n)`.
fn windowed(plan: &RelationPlan, base: Builder, max_items: u32, inner: &str, value: &str) -> Builder {
    let numbered = base.select((
        col(inner).alias(K),
        col(value).alias(V),
        row_number(plan.driver, inner, value).alias(N),
    ));
    let mut aliases = Aliases::new(plan.aliases().into_iter().map(str::to_owned));
    for hop in &plan.hops {
        aliases.reserve(hop.target.table);
        if let Some(pivot) = &hop.pivot {
            aliases.reserve(pivot.table);
        }
    }
    aliases.reserve(plan.source.qualifier.clone());
    let window = aliases.alloc(WINDOW);
    let query = db::table(db::sub(numbered, window.clone()))
        .select((col(qualified(&window, K)), col(qualified(&window, V))))
        .filter(col(qualified(&window, N)).le(i64::from(max_items) + 1))
        .order_by(col(qualified(&window, K)).asc())
        .order_by(col(qualified(&window, N)).asc());
    on_connection(plan, query)
}

/// The async boot check's probe of the many-keys window: the window exactly as
/// [`batch`] writes it, over every parent, with `LIMIT 0`. It reads no rows; it fails only where
/// the database has no window functions (SQLite < 3.25, MySQL < 8).
///
/// # Errors
///
/// A plan that doesn't read keys.
pub(crate) fn window_probe(plan: &RelationPlan) -> BackroomResult<Builder> {
    let Reads::Keys { max_items } = plan.reads else {
        return Err(BackroomError::Unsupported(
            "probing the window of a field that isn't many",
        ));
    };
    let (inner, _) = correlation(plan)?;
    let value = value_column(plan);
    Ok(windowed(plan, chain(plan)?, max_items, &inner, &value).limit(0))
}

/// A many field's keys for one parent (a record read): `.. WHERE p1.parent_col = :parent AND C1
/// ORDER BY r1.key LIMIT max_items + 1`. `None` when the parent's key can't bind.
///
/// # Errors
///
/// A plan that doesn't read keys.
pub(crate) fn one_parent_keys(plan: &RelationPlan, parent: &Value) -> BackroomResult<Option<Builder>> {
    let Reads::Keys { max_items } = plan.reads else {
        return Err(BackroomError::Unsupported("reading keys of a field that isn't many"));
    };
    let Some(bound) = plan.source.key_kind.bind(parent) else {
        return Ok(None);
    };
    let (inner, _) = correlation(plan)?;
    let value = value_column(plan);
    Ok(Some(
        chain(plan)?
            .filter(col(inner).eq(bound))
            .select([col(&value).alias(V)])
            .order_by(col(&value).asc())
            .limit(u64::from(max_items) + 1),
    ))
}

/// A via field's search term as an uncorrelated `IN`: `src.fk IN (SELECT r1.key FROM T1 r1 [JOIN
/// T2 r2 ..] WHERE C1 [AND C2] AND <term on rN.col>)`. A two-hop search returns **first-hop
/// keys**, matched against the source's FK. `None` when the term isn't a value of the column's
/// kind (the field matches nothing).
///
/// # Errors
///
/// A plan built without a search term, or over a hop that isn't belongs-to.
pub(crate) fn search_in(plan: &RelationPlan) -> BackroomResult<Option<Condition>> {
    let Some(search) = &plan.search else {
        return Err(BackroomError::Internal("a relation search without a term".to_owned()));
    };
    if !matches!(plan.hops[0].link, Link::BelongsTo { .. }) {
        return Err(BackroomError::Unsupported("relation search"));
    }
    let Some(term) = search else {
        return Ok(None);
    };
    let (inner, outer) = correlation(plan)?;
    let query = chain(plan)?.filter(term.clone()).select([col(inner)]);
    Ok(Some(col(outer).is_in(query)))
}

/// A many tab's membership, for `T`'s own list query as the outer query: `T.key IN (SELECT
/// p1.related_col FROM P p1 WHERE p1.parent_col = :parent)`. `T`'s list applies its own target
/// set. `None` when the parent's key can't bind.
///
/// # Errors
///
/// A plan that isn't over a many hop.
pub(crate) fn membership(plan: &RelationPlan, parent: &Value) -> BackroomResult<Option<Condition>> {
    let hop = &plan.hops[0];
    let (Link::Many, Some(pivot)) = (&hop.link, &hop.pivot) else {
        return Err(BackroomError::Unsupported("a tab over a relation that isn't many"));
    };
    let Some(bound) = plan.source.key_kind.bind(parent) else {
        return Ok(None);
    };
    let query = on_connection(
        plan,
        db::table(aliased(pivot.table, &pivot.alias))
            .select([col(qualified(&pivot.alias, pivot.related_col))])
            .filter(col(qualified(&pivot.alias, pivot.parent_col)).eq(bound)),
    );
    Ok(Some(col(qualified(hop.target.table, hop.target.key)).is_in(query)))
}

/// What one batched read found, keyed by the key's text (`enforce::key_text`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Filled {
    /// Via: the value for each FK whose target is in the set (absent means `null`). Count and sum:
    /// a number for every bindable key (`0` when none). Many: the keys (at most `max_items`) for
    /// every bindable parent.
    pub(crate) values: BTreeMap<String, Value>,
    /// Many: the parents with more than `max_items` keys.
    pub(crate) truncated: BTreeSet<String>,
}

/// Runs the batched rendering over `keys` (chunks of [`MAX_BATCH`], one query each), and maps the
/// rows back to the keys in Rust.
///
/// # Errors
///
/// A database error, or a sum too large to show exactly (the `sum_error`).
pub(crate) async fn fetch(plan: &RelationPlan, keys: &[Value]) -> BackroomResult<Filled> {
    let kind = batch_key_kind(plan);
    let mut wanted: Vec<Value> = Vec::new();
    let mut seen = BTreeSet::new();
    for key in keys {
        if kind.bind(key).is_some()
            && let Some(text) = crate::security::enforce::key_text(key)
            && seen.insert(text)
        {
            wanted.push(key.clone());
        }
    }
    let mut filled = Filled::default();
    for chunk in wanted.chunks(MAX_BATCH) {
        let Some(query) = batch(plan, chunk)? else {
            continue;
        };
        let rows = query
            .into_query()
            .select()
            .await
            .map_err(|error| failure(plan, error))?;
        for row in &rows {
            let Some(key) = kind
                .decode(row, 0)?
                .as_ref()
                .and_then(crate::security::enforce::key_text)
            else {
                continue;
            };
            match &plan.reads {
                Reads::Via { kind, .. } => {
                    filled.values.insert(key, decode_value(row, 1, kind)?);
                }
                Reads::Count => {
                    filled.values.insert(key, Value::from(row.try_get::<i64>(1)?));
                }
                Reads::Sum { kind, .. } => {
                    filled.values.insert(key, decode_sum(row, 1, kind)?);
                }
                Reads::Keys { max_items } => {
                    let value = plan.last().target.key_kind.decode(row, 1)?.unwrap_or(Value::Null);
                    let entry = filled
                        .values
                        .entry(key.clone())
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(list) = entry {
                        if list.len() < *max_items as usize {
                            list.push(value);
                        } else {
                            filled.truncated.insert(key);
                        }
                    }
                }
            }
        }
    }
    let empty = match &plan.reads {
        Reads::Via { .. } => None,
        Reads::Count => Some(Value::from(0)),
        Reads::Sum { kind, .. } => Some(zero_sum(kind)),
        Reads::Keys { .. } => Some(Value::Array(Vec::new())),
    };
    if let Some(empty) = empty {
        for text in seen {
            filled.values.entry(text).or_insert_with(|| empty.clone());
        }
    }
    Ok(filled)
}

/// A many field's keys for one parent, and whether there were more than `max_items`.
///
/// # Errors
///
/// A database error, or a plan that doesn't read keys.
pub(crate) async fn fetch_one(plan: &RelationPlan, parent: &Value) -> BackroomResult<(Vec<Value>, bool)> {
    let Reads::Keys { max_items } = plan.reads else {
        return Err(BackroomError::Unsupported("reading keys of a field that isn't many"));
    };
    let Some(query) = one_parent_keys(plan, parent)? else {
        return Ok((Vec::new(), false));
    };
    let kind = plan.last().target.key_kind;
    let mut keys = Vec::new();
    for row in query.into_query().select().await? {
        keys.push(kind.decode(&row, 0)?.unwrap_or(Value::Null));
    }
    let truncated = keys.len() > max_items as usize;
    keys.truncate(max_items as usize);
    Ok((keys, truncated))
}

/// A batched read's error: a sum's overflow is the clean `sum_error`.
fn failure(plan: &RelationPlan, error: laravel::Error) -> BackroomError {
    match plan.reads {
        Reads::Sum { .. } => sum_error(error),
        _ => BackroomError::from(error),
    }
}

pub(crate) use crate::model_store::sum_error;

/// An empty sum of `kind`, as aggregates show it: `0`, `0.0` or `"0"`.
fn zero_sum(kind: &FieldType) -> Value {
    match kind {
        FieldType::Float => Value::from(0.0),
        FieldType::Decimal => Value::String("0".to_owned()),
        _ => Value::from(0),
    }
}

/// A sum in column `index`, decoded as the `ModelStore::aggregate` does: an integer sum as
/// `Option<i64>` (a JSON integer; `sum_error` past `i64`), a decimal sum as an exact string, a
/// float sum as a number. An empty sum is `0`.
///
/// # Errors
///
/// A sum too large to show exactly, or a value of another type.
pub(crate) fn decode_sum(row: &Row, index: usize, kind: &FieldType) -> BackroomResult<Value> {
    Ok(match kind {
        FieldType::Float => row
            .try_get::<Option<f64>>(index)?
            .map_or_else(|| zero_sum(kind), Value::from),
        FieldType::Decimal => row
            .try_get::<Option<laravel::numeric::Decimal>>(index)?
            .map_or_else(|| zero_sum(kind), |sum| Value::String(sum.to_string())),
        _ => row
            .try_get::<Option<i64>>(index)
            .map_err(sum_error)?
            .map_or_else(|| zero_sum(kind), Value::from),
    })
}

/// A via value in column `index`, decoded by the target field's kind and shown as the target's own
/// rows show it.
///
/// # Errors
///
/// A value that doesn't decode as the field's kind.
pub(crate) fn decode_value(row: &Row, index: usize, kind: &FieldType) -> BackroomResult<Value> {
    use crate::model_store::db_value_to_json;
    use laravel::time::Timestamp;
    use laravel::time::civil::{Date, DateTime, Time};

    fn shown<T: Into<DbValue<'static>>>(value: Option<T>) -> Value {
        value.map_or(Value::Null, |value| db_value_to_json(&value.into()))
    }

    Ok(match kind {
        FieldType::Integer => shown(row.try_get::<Option<i64>>(index)?),
        FieldType::Float => shown(row.try_get::<Option<f64>>(index)?),
        FieldType::Bool => shown(row.try_get::<Option<bool>>(index)?),
        FieldType::Decimal => row
            .try_get::<Option<laravel::numeric::Decimal>>(index)?
            .map_or(Value::Null, |decimal| Value::String(decimal.to_string())),
        FieldType::Uuid => row
            .try_get::<Option<uuid::Uuid>>(index)?
            .map_or(Value::Null, |uuid| Value::String(uuid.hyphenated().to_string())),
        FieldType::Timestamp => shown(row.try_get::<Option<Timestamp>>(index)?),
        FieldType::Date => shown(row.try_get::<Option<Date>>(index)?),
        FieldType::Time => shown(row.try_get::<Option<Time>>(index)?),
        FieldType::DateTime => shown(row.try_get::<Option<DateTime>>(index)?),
        FieldType::RawJson => row.try_get::<Option<Value>>(index)?.unwrap_or(Value::Null),
        FieldType::Relation(_) => match row.try_get::<Option<i64>>(index) {
            Ok(key) => shown(key),
            Err(_) => shown(row.try_get::<Option<String>>(index)?),
        },
        FieldType::Many(_) | FieldType::Inline(_) => Value::Null,
        // A file column holds its key as text (projected before any reply).
        FieldType::String | FieldType::Text | FieldType::Enum(_) | FieldType::Password | FieldType::File(_) => {
            shown(row.try_get::<Option<String>>(index)?)
        }
        // The five shapes are JSON in storage, like raw JSON.
        FieldType::Tags(_)
        | FieldType::MultiSelect(_)
        | FieldType::KeyValue(_)
        | FieldType::Struct(_)
        | FieldType::Repeater(_) => row.try_get::<Option<Value>>(index)?.unwrap_or(Value::Null),
    })
}

// --- The change planner's reads and the pivot writes -----------------------------------------

/// The many hop of an eligible plan: its target under its alias and its pivot.
fn many_hop(plan: &RelationPlan) -> BackroomResult<(&super::plan::TableRef, &super::plan::PivotRef)> {
    let hop = &plan.hops[0];
    match (&hop.link, &hop.pivot) {
        (Link::Many, Some(pivot)) if plan.hops.len() == 1 => Ok((&hop.target, pivot)),
        _ => Err(BackroomError::Unsupported("writing a relation that isn't many")),
    }
}

/// Which of `keys` are in the plan's target set (for an eligible plan: the eligible set), by key,
/// ascending: `SELECT r1.key FROM T r1 WHERE C1 [AND F] AND r1.key IN (:keys) ORDER BY r1.key` (`F`:
/// a many field's `relatable_scope`). With
/// `lock`, the rows are locked in that order (`FOR UPDATE` on PostgreSQL and MySQL; SQLite already
/// holds the write lock). Keys that can't bind match nothing.
///
/// # Errors
///
/// A plan that isn't over one many hop, or the database's error.
pub(crate) async fn targets_in_set(plan: &RelationPlan, keys: &[Value], lock: bool) -> BackroomResult<Vec<Value>> {
    let (target, _) = many_hop(plan)?;
    let bound: Vec<DbValue<'static>> = keys.iter().filter_map(|key| target.key_kind.bind(key)).collect();
    if bound.is_empty() {
        return Ok(Vec::new());
    }
    let key = qualified(&target.alias, target.key);
    let mut query = db::table(aliased(target.table, &target.alias)).filter(plan.hops[0].condition.clone());
    if let Some(feature) = &plan.feature {
        query = query.filter(feature.clone());
    }
    let mut query = on_connection(
        plan,
        query
            .filter(col(&key).is_in(bound))
            .select([col(&key)])
            .order_by(col(&key).asc()),
    );
    if lock {
        query = query.lock_for_update();
    }
    let mut found = Vec::new();
    for row in query.into_query().select().await? {
        if let Some(key) = target.key_kind.decode(&row, 0)? {
            found.push(key);
        }
    }
    Ok(found)
}

/// Which of `keys` are linked to `parent` through the plan's pivot (whatever the target set):
/// `SELECT related_col FROM P WHERE parent_col = :parent AND related_col IN (:keys)`. With `lock`
/// (a read under a write's locks), a locking read: `FOR UPDATE` on PostgreSQL and MySQL, so the
/// membership a write was planned on can't change before it is written
/// (SQLite already holds the write lock).
///
/// # Errors
///
/// A plan that isn't over one many hop, or the database's error.
pub(crate) async fn linked(
    plan: &RelationPlan,
    parent: &Value,
    keys: &[Value],
    lock: bool,
) -> BackroomResult<Vec<Value>> {
    let (target, pivot) = many_hop(plan)?;
    let bound: Vec<DbValue<'static>> = keys.iter().filter_map(|key| target.key_kind.bind(key)).collect();
    let Some(parent) = plan.source.key_kind.bind(parent) else {
        return Ok(Vec::new());
    };
    if bound.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = on_connection(
        plan,
        db::table(pivot.table)
            .filter(col(pivot.parent_col).eq(parent))
            .filter(col(pivot.related_col).is_in(bound))
            .select([col(pivot.related_col)]),
    );
    if lock {
        query = query.lock_for_update();
    }
    let mut found = Vec::new();
    for row in query.into_query().select().await? {
        if let Some(key) = target.key_kind.decode(&row, 0)? {
            found.push(key);
        }
    }
    Ok(found)
}

/// Every key linked to `parent` through the plan's pivot, whatever the target set (a
/// physical read, so the far ends a hook added are seen however the target scopes its rows).
///
/// # Errors
///
/// A plan that isn't over one many hop, or the database's error.
pub(crate) async fn pivot_keys(plan: &RelationPlan, parent: &Value) -> BackroomResult<Vec<Value>> {
    let (target, pivot) = many_hop(plan)?;
    let Some(parent) = plan.source.key_kind.bind(parent) else {
        return Ok(Vec::new());
    };
    let query = on_connection(
        plan,
        db::table(pivot.table)
            .filter(col(pivot.parent_col).eq(parent))
            .select([col(pivot.related_col)]),
    );
    let mut found = Vec::new();
    for row in query.into_query().select().await? {
        if let Some(key) = target.key_kind.decode(&row, 0)? {
            found.push(key);
        }
    }
    Ok(found)
}

/// Every key linked to row `parent` of `source` through `decl`'s pivot (a one-hop
/// many declaration to `target`), read physically: no plan, so no actor's scope narrows it.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn pivot_keys_raw(
    decl: &Decl,
    source: &dyn ErasedResource,
    target: &dyn ErasedResource,
    parent: &str,
) -> BackroomResult<Vec<Value>> {
    let Some(HopKind::Many(pivot)) = decl.hops.first().map(|hop| &hop.kind) else {
        return Ok(Vec::new());
    };
    let Some(parent) = KeyKind::of(source).bind(&Value::String(parent.to_owned())) else {
        return Ok(Vec::new());
    };
    let target = KeyKind::of(target);
    let mut query = db::table(pivot.table)
        .filter(col(pivot.parent_column).eq(parent))
        .select([col(pivot.related_column)]);
    if let Some(name) = decl.connection {
        query = query.connection(name);
    }
    let mut found = Vec::new();
    for row in query.into_query().select().await? {
        if let Some(key) = target.decode(&row, 0)? {
            found.push(key);
        }
    }
    Ok(found)
}

/// Inserts the link `parent` → `key` into the plan's pivot, with the join row's timestamps
/// (`now`). The other join-row columns take their database defaults (boot refused required ones).
///
/// # Errors
///
/// A key that doesn't bind, or the database's error (a unique violation included, which the caller
/// reads as a relation race).
pub(crate) async fn insert_link(
    plan: &RelationPlan,
    timestamps: [Option<&'static str>; 2],
    parent: &Value,
    key: &Value,
) -> Result<(), laravel::Error> {
    let (target, pivot) = many_hop(plan).map_err(BackroomError::into_laravel)?;
    let unbound = || BackroomError::Internal("a link key that doesn't bind".to_owned()).into_laravel();
    let parent = plan.source.key_kind.bind(parent).ok_or_else(unbound)?;
    let key = target.key_kind.bind(key).ok_or_else(unbound)?;
    let mut values = db::Values::new()
        .set(pivot.parent_col, parent)
        .set(pivot.related_col, key);
    let now = crate::clock::timestamp();
    for column in timestamps.into_iter().flatten() {
        values = values.set(column, now);
    }
    on_connection(plan, db::table(pivot.table)).insert(values).await?;
    Ok(())
}

/// Deletes the links `parent` → `keys` from the plan's pivot, answering how many rows went.
///
/// # Errors
///
/// A plan that isn't over one many hop, a `409` when a foreign key refuses the delete (other rows
/// refer to a pivot row), or the database's error.
pub(crate) async fn delete_links(plan: &RelationPlan, parent: &Value, keys: &[Value]) -> BackroomResult<u64> {
    let (target, pivot) = many_hop(plan)?;
    let bound: Vec<DbValue<'static>> = keys.iter().filter_map(|key| target.key_kind.bind(key)).collect();
    let Some(parent) = plan.source.key_kind.bind(parent) else {
        return Ok(0);
    };
    if bound.is_empty() {
        return Ok(0);
    }
    on_connection(
        plan,
        db::table(pivot.table)
            .filter(col(pivot.parent_col).eq(parent))
            .filter(col(pivot.related_col).is_in(bound)),
    )
    .delete()
    .await
    .map_err(crate::model_store::detach_error)
}

/// The parent lock of a relation write on the parent `id` of `decl`'s source, whose key binds as
/// `kind`, taken first in the root, on every dialect, before any policy is evaluated
/// and before the parent is read. It is [`lock_key`]'s statement.
///
/// # Errors
///
/// The database's error (busy, or a lock wait timeout, when the wait runs out).
pub(crate) async fn lock_source_row(decl: &Decl, kind: KeyKind, id: &Value) -> BackroomResult<()> {
    let (table, key) = match decl.hops.first() {
        Some(first) => (first.source_model.table, first.source_model.key),
        None => ("", ""),
    };
    let bound = decl
        .hops
        .first()
        .and_then(|_| kind.bind(id))
        .map(db::IntoExpr::into_expr);
    lock_key(table, key, decl.connection, bound).await
}

// --- One lock statement for the parent lock and `AtomicStore::lock_row` ---------------

/// The write lock on the row with key `bound` (a bound key value) of `table` (key column `key`) on `connection`,
/// reading nothing first, not even a policy (nothing when `bound` is `None`):
///
/// - SQLite: `UPDATE <t> SET <k> = <k> WHERE 0`, issued before the transaction's first read: it
///   takes the database write lock (waiting out another writer) while touching no row, so it fires
///   no trigger and changes nothing;
/// - PostgreSQL, MySQL and MariaDB: `SELECT <k> FROM <t> WHERE <k> = :id FOR UPDATE`, the row lock,
///   with no scope (a row outside the actor's scope, or none, is found by the read that follows,
///   under the policy evaluated after this lock).
///
/// # Errors
///
/// The database's error (busy, or a lock wait timeout, when the wait runs out).
pub(crate) async fn lock_key(
    table: &str,
    key: &str,
    connection: Option<&'static str>,
    bound: Option<db::Expr>,
) -> BackroomResult<()> {
    let driver = super::plan::driver(connection)?;
    #[cfg(feature = "testing")]
    let driver = crate::testing::relation_driver().unwrap_or(driver);
    let Some(bound) = bound else {
        return Ok(());
    };
    let query = match connection {
        Some(name) => db::table(table).connection(name),
        None => db::table(table),
    };
    if driver == Driver::Sqlite {
        #[cfg(feature = "testing")]
        crate::testing::relation_step(crate::testing::RelationStep::ParentLock(format!(
            "UPDATE {table} SET {key} = {key} WHERE 0"
        )));
        query
            .filter(db::raw!("0"))
            .update(db::Values::new().set(key, col(key)))
            .await?;
        return Ok(());
    }
    #[cfg(feature = "testing")]
    crate::testing::relation_step(crate::testing::RelationStep::ParentLock(format!(
        "SELECT {key} FROM {table} WHERE {key} = :id FOR UPDATE"
    )));
    query
        .filter(col(key).eq(bound))
        .select([col(key)])
        .lock_for_update()
        .into_query()
        .select()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_skip_every_table_and_every_alias_handed_out() {
        let mut aliases = Aliases::new(["orders", "__br_r1", "__BR_R1_2"]);
        assert_eq!(
            aliases.alloc(R1),
            "__br_r1_3",
            "case-insensitive, as SQLite and MySQL fold case"
        );
        assert_eq!(aliases.alloc(R1), "__br_r1_4");
        assert_eq!(aliases.alloc(R2), "__br_r2");
        assert_eq!(aliases.alloc(P1), "__br_p1");
        aliases.reserve("__br_p1_2");
        assert_eq!(aliases.alloc(P1), "__br_p1_3");
    }

    #[test]
    fn the_boot_assertion_refuses_shadowing_and_repeats() {
        let layout = |source: &str, tables: Vec<&'static str>, hops: Vec<(&str, Option<&str>)>| Layout {
            source: source.to_owned(),
            tables,
            hops: hops
                .into_iter()
                .map(|(alias, pivot)| HopLayout {
                    alias: alias.to_owned(),
                    pivot: pivot.map(str::to_owned),
                })
                .collect(),
        };
        assert_eq!(
            layout("orders", vec!["orders", "goods"], vec![("__br_r1", None)]).check(),
            Ok(())
        );
        assert_eq!(
            layout("__br_r1", vec!["__br_r1", "goods"], vec![("__br_r1", None)]).check(),
            Err("`__br_r1` and `__br_r1` qualify two sides of one statement".to_owned())
        );
        assert_eq!(
            layout("orders", vec!["orders", "__br_r1"], vec![("__br_r1", None)]).check(),
            Err("the alias `__br_r1` shadows the table `__br_r1`".to_owned())
        );
        assert_eq!(
            layout(
                "docs",
                vec!["docs", "labels", "doc_label"],
                vec![("__br_r1", Some("__BR_R1"))]
            )
            .check(),
            Err("`__br_r1` and `__BR_R1` qualify two sides of one statement".to_owned())
        );
    }

    #[test]
    fn identifiers_are_quoted_per_dialect_part_by_part() {
        assert_eq!(quote(Driver::Sqlite, "__br_r1.name"), "`__br_r1`.`name`");
        assert_eq!(quote(Driver::MySql, "a`b.c"), "`a``b`.`c`");
        assert_eq!(quote(Driver::Postgres, "__br_p1.tag_id"), "\"__br_p1\".\"tag_id\"");
        assert_eq!(quote(Driver::Postgres, "we\"ird"), "\"we\"\"ird\"");
    }

    #[test]
    fn keys_bind_only_as_their_kind() {
        assert_eq!(
            KeyKind::Integer.bind(&Value::from(7)),
            Some(DbValue::BigInteger(Some(7)))
        );
        assert_eq!(
            KeyKind::Integer.bind(&Value::from("7")),
            Some(DbValue::BigInteger(Some(7)))
        );
        assert_eq!(KeyKind::Integer.bind(&Value::from("07")), None, "only canonical text");
        assert_eq!(KeyKind::Integer.bind(&Value::Null), None);
        assert_eq!(KeyKind::Uuid.bind(&Value::from("not a uuid")), None);
        assert_eq!(
            KeyKind::Text.bind(&Value::from(12)),
            Some(DbValue::Text(Some("12".into())))
        );
    }
}
