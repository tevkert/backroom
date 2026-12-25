//! The async boot check of relations: every pivot's table, a writable
//! pivot's unconditional unique index on its two key columns, and the many-keys window once per
//! connection.
//!
//! - **Fresh databases.** A missing pivot table, or a database boot can't reach, leaves the
//!   relation **unverified**: boot passes (so `migrate` can run), and [`ready`] answers `503
//!   unavailable` until a later check passes.
//! - **The index.** A writable relation's pivot that exists without a qualifying index fails boot,
//!   with the migration line that fixes it. An index qualifies when it is unique, complete (not
//!   partial, valid), checked at once (on PostgreSQL, not a deferrable constraint), has no
//!   expression or prefix part, and covers exactly the two key columns, in either order. Each dialect reads its own catalog ([`catalog_query`]).
//! - **Read-only relations** read their pivot but never write it, so they need the table and not
//!   the index.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use laravel::db::{Connection, Driver, Row, Value as DbValue};

use super::DeclId;
use super::paths::{Decl, Feature, HopKind, Pivot};
use crate::PanelRuntime;
use crate::context::{BackroomError, BackroomResult};

/// What the checks found for one relation's pivot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PivotStatus {
    /// The table exists and, for a writable relation, has a qualifying unique index.
    Verified,
    /// The table is missing, or the database couldn't be read: writes wait ([`ready`]).
    Unverified,
    /// The table exists without a qualifying unique index (boot fails on it).
    Missing,
}

impl PivotStatus {
    /// `verified`, `unverified` or `missing`.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unverified => "unverified",
            Self::Missing => "missing",
        }
    }
}

/// The checks' results, kept on the runtime: each pivot relation's status, and whether the
/// many-keys window ran on each connection.
#[derive(Debug, Default)]
pub(crate) struct Readiness {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    pivots: BTreeMap<DeclId, PivotStatus>,
    /// By connection name (`None` for the default): `true` once the window ran, `false` when it
    /// failed.
    windows: BTreeMap<Option<&'static str>, bool>,
}

impl Readiness {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The status of `id`'s pivot, or `None` when it has none (or wasn't checked yet).
    pub(crate) fn status(&self, id: &DeclId) -> Option<PivotStatus> {
        self.state().pivots.get(id).copied()
    }

    /// Whether the many-keys window ran on `connection`: `None` when it wasn't probed.
    pub(crate) fn window(&self, connection: Option<&str>) -> Option<bool> {
        self.state()
            .windows
            .iter()
            .find(|(name, _)| **name == connection)
            .map(|(_, ran)| *ran)
    }

    fn set(&self, id: &DeclId, status: PivotStatus) {
        self.state().pivots.insert(id.clone(), status);
    }

    fn set_window(&self, connection: Option<&'static str>, ran: bool) {
        self.state().windows.insert(connection, ran);
    }
}

/// The pivot `decl` reads through, and whether `decl` writes it.
fn pivot_of(decl: &Decl) -> Option<(&Pivot, bool)> {
    let pivot = decl.hops.iter().find_map(|hop| match &hop.kind {
        HopKind::Many(pivot) => Some(pivot),
        HopKind::BelongsTo { .. } | HopKind::HasMany { .. } => None,
    })?;
    Some((pivot, matches!(decl.feature, Feature::Many { writable: true, .. })))
}

fn connection(name: Option<&str>) -> laravel::Result<Connection> {
    match name {
        Some(name) => laravel::db::connection(name),
        None => laravel::db::default_connection(),
    }
}

/// [`check_db_all`] as one `Config` error listing every problem.
///
/// # Errors
///
/// A writable pivot whose table exists without a qualifying unique index, or a database
/// without window functions: `Config`, naming the relation and the fix.
#[cfg(feature = "testing")]
pub(crate) async fn check_db(rt: &PanelRuntime) -> BackroomResult<()> {
    let problems: Vec<crate::boot::BootProblem> = check_db_all(rt)
        .await
        .into_iter()
        .map(|(code, message)| crate::boot::BootProblem::new(Vec::new(), code, message))
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Config(crate::boot::render_panel(&problems)))
    }
}

/// The async boot check: every pivot relation's table (and a writable one's index), then the
/// many-keys window once per connection a many field reads. Unreachable databases and missing
/// tables leave relations unverified, without failing boot. Each problem with its code: a writable
/// pivot whose table exists without a qualifying unique index, and each connection without
/// window functions, naming the relation and the fix.
pub(crate) async fn check_db_all(rt: &PanelRuntime) -> Vec<(&'static str, String)> {
    let mut problems = Vec::new();
    let readiness = rt.relation_readiness();
    for decl in rt.relations().iter() {
        let Some((pivot, writable)) = pivot_of(decl) else {
            continue;
        };
        match check_pivot(decl, pivot, writable).await {
            Checked::Verified => readiness.set(&decl.id, PivotStatus::Verified),
            Checked::Unverified(why) => {
                tracing::warn!(
                    relation = %decl.id,
                    table = pivot.table,
                    reason = %why,
                    "backroom: relation pivot unverified; writes to it answer 503 until it is ready"
                );
                readiness.set(&decl.id, PivotStatus::Unverified);
            }
            Checked::Missing(message) => {
                readiness.set(&decl.id, PivotStatus::Missing);
                problems.push((crate::boot::codes::PIVOT, message));
            }
        }
    }
    for message in check_windows(rt).await {
        problems.push((crate::boot::codes::WINDOW_FUNCTIONS, message));
    }
    problems
}

/// Whether `decl`'s pivot is ready for a write: `Ok` once verified; otherwise the check runs again
/// (so a `migrate` after boot makes it pass).
///
/// # Errors
///
/// `503 unavailable` while the table is missing, the database can't be read, or the table has no
/// qualifying unique index (logged with the migration line).
pub(crate) async fn ready(rt: &PanelRuntime, decl: &Decl) -> BackroomResult<()> {
    let Some((pivot, writable)) = pivot_of(decl) else {
        return Ok(());
    };
    let readiness = rt.relation_readiness();
    if readiness.status(&decl.id) == Some(PivotStatus::Verified) {
        return Ok(());
    }
    let status = match check_pivot(decl, pivot, writable).await {
        Checked::Verified => PivotStatus::Verified,
        Checked::Unverified(why) => {
            tracing::warn!(relation = %decl.id, table = pivot.table, reason = %why, "backroom: relation pivot not ready");
            PivotStatus::Unverified
        }
        Checked::Missing(message) => {
            tracing::error!(relation = %decl.id, "backroom: {message}");
            PivotStatus::Missing
        }
    };
    readiness.set(&decl.id, status);
    if status == PivotStatus::Verified {
        Ok(())
    } else {
        Err(BackroomError::Unavailable(
            format!(
                "`{}` isn't available yet: its table isn't ready. Run the migrations, then retry.",
                decl.id
            )
            .into(),
        ))
    }
}

/// What one pivot check found.
enum Checked {
    Verified,
    /// Why it couldn't be verified (for the log).
    Unverified(String),
    /// The boot error.
    Missing(String),
}

async fn check_pivot(decl: &Decl, pivot: &Pivot, writable: bool) -> Checked {
    let db = match connection(decl.connection) {
        Ok(db) => db,
        Err(error) => return Checked::Unverified(error.to_string()),
    };
    match db.schema().has_table(pivot.table).await {
        Ok(true) => {}
        Ok(false) => return Checked::Unverified(format!("the table `{}` doesn't exist", pivot.table)),
        Err(error) => return Checked::Unverified(error.to_string()),
    }
    if !writable {
        return Checked::Verified;
    }
    let indexes = match read_indexes(&db, pivot.table).await {
        Ok(indexes) => indexes,
        Err(error) => return Checked::Unverified(error.to_string()),
    };
    match judge(&indexes, db.driver(), pivot.parent_column, pivot.related_column) {
        Ok(()) => Checked::Verified,
        Err(near_misses) => Checked::Missing(refusal(decl, pivot, &near_misses)),
    }
}

/// Boot's refusal of a writable pivot without a qualifying index, with why each near miss (an
/// index on either key column) doesn't count.
fn refusal(decl: &Decl, pivot: &Pivot, near_misses: &[String]) -> String {
    let (parent, related) = (pivot.parent_column, pivot.related_column);
    let mut message = format!(
        "`{}` writes the pivot `{}`, which has no unconditional unique index on exactly `{parent}` and \
         `{related}`; add `table.unique([\"{parent}\", \"{related}\"])` to its migration",
        decl.id, pivot.table
    );
    if !near_misses.is_empty() {
        message.push_str(&format!(" ({})", near_misses.join("; ")));
    }
    message
}

// --- The window probe ------------------------------------------------------------------------------

/// What probing one connection's window found.
enum Probed {
    Ran,
    /// Not run: a table is missing or the database can't be reached (why, for the log).
    Skipped(String),
    /// The boot error.
    Failed(String),
}

/// The many-keys window, once per connection a many field reads: the refusal of
/// each connection that has none.
async fn check_windows(rt: &PanelRuntime) -> Vec<String> {
    let mut problems = Vec::new();
    let readiness = rt.relation_readiness();
    let mut skipped: BTreeMap<Option<&'static str>, String> = BTreeMap::new();
    for decl in rt.relations().iter() {
        if !matches!(decl.feature, Feature::Many { .. }) || readiness.window(decl.connection).is_some() {
            continue;
        }
        match probe_window(rt, decl).await {
            Probed::Ran => {
                readiness.set_window(decl.connection, true);
                skipped.remove(&decl.connection);
            }
            Probed::Skipped(why) => {
                skipped.insert(decl.connection, why);
            }
            Probed::Failed(message) => {
                readiness.set_window(decl.connection, false);
                skipped.remove(&decl.connection);
                problems.push(message);
            }
        }
    }
    for (name, why) in skipped {
        tracing::warn!(
            connection = name.unwrap_or("default"),
            reason = %why,
            "backroom: the window-function check didn't run; many fields need SQLite 3.25+, MySQL 8+ or PostgreSQL"
        );
    }
    problems
}

/// Runs `decl`'s many-keys window with `LIMIT 0`, once its pivot and target tables exist.
async fn probe_window(rt: &PanelRuntime, decl: &Decl) -> Probed {
    let Some((pivot, _)) = pivot_of(decl) else {
        return Probed::Skipped(format!("`{}` has no pivot", decl.id));
    };
    let db = match connection(decl.connection) {
        Ok(db) => db,
        Err(error) => return Probed::Skipped(error.to_string()),
    };
    let Some(target) = decl.hops.last().map(|hop| hop.target_model.table) else {
        return Probed::Skipped(format!("`{}` has no hops", decl.id));
    };
    for table in [pivot.table, target] {
        match db.schema().has_table(table).await {
            Ok(true) => {}
            Ok(false) => return Probed::Skipped(format!("the table `{table}` doesn't exist")),
            Err(error) => return Probed::Skipped(error.to_string()),
        }
    }
    let query = match super::plan::unrestricted(rt, decl).and_then(|plan| super::sql::window_probe(&plan)) {
        Ok(query) => query,
        Err(error) => return Probed::Skipped(error.to_string()),
    };
    let Err(error) = query.into_query().select().await else {
        return Probed::Ran;
    };
    // A dropped connection isn't a missing feature: only a database that still answers fails boot.
    if !matches!(db.schema().has_table(pivot.table).await, Ok(true)) {
        return Probed::Skipped(error.to_string());
    }
    Probed::Failed(no_windows(decl, &error.to_string()))
}

/// Boot's refusal of a database without window functions.
fn no_windows(decl: &Decl, error: &str) -> String {
    format!(
        "`{}` reads its keys with a window function (`ROW_NUMBER() OVER`), which the `{}` connection's database \
         doesn't support; many fields need SQLite 3.25 or later, MySQL 8 or later, or PostgreSQL ({error})",
        decl.id,
        decl.connection.unwrap_or("default")
    )
}

// --- The catalogs ----------------------------------------------------------------------------------

/// One index as a catalog reports it, reduced to what decides whether it qualifies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogIndex {
    pub(crate) name: String,
    /// Unique (`indisunique`, `unique = 1` with origin `u`/`c`/`pk`, `NON_UNIQUE = 0`).
    pub(crate) unique: bool,
    /// Usable (PostgreSQL: `indisvalid AND indisready AND indislive`; always on the others).
    pub(crate) usable: bool,
    /// Its uniqueness is checked only at commit (PostgreSQL: `NOT indimmediate`, a deferrable
    /// constraint; never on the others).
    pub(crate) deferred: bool,
    /// Partial (`indpred`, `partial = 1`).
    pub(crate) partial: bool,
    /// Has an expression part (`indexprs`, a `0` key, `cid < 0`, a `NULL` column name).
    pub(crate) expression: bool,
    /// Indexes a column prefix (MySQL `SUB_PART`).
    pub(crate) prefix: bool,
    /// The named columns, in index order.
    pub(crate) columns: Vec<String>,
}

impl CatalogIndex {
    fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            unique: true,
            usable: true,
            deferred: false,
            partial: false,
            expression: false,
            prefix: false,
            columns: Vec::new(),
        }
    }

    /// Why the index doesn't count for the pair, or `None` when it does.
    fn refusal(&self, same: impl Fn(&str, &str) -> bool, parent: &str, related: &str) -> Option<String> {
        if !self.unique {
            return Some("it isn't unique".to_owned());
        }
        if !self.usable {
            return Some("it is invalid or still being built".to_owned());
        }
        // A pivot write needs the duplicate insert to fail at once (its
        // relation race), not at commit.
        if self.deferred {
            return Some("it is deferrable, so a duplicate fails only at commit".to_owned());
        }
        if self.partial {
            return Some("it is partial".to_owned());
        }
        if self.expression {
            return Some("it has an expression part".to_owned());
        }
        if self.prefix {
            return Some("it indexes a column prefix".to_owned());
        }
        let exact = match self.columns.as_slice() {
            [a, b] => (same(a, parent) && same(b, related)) || (same(a, related) && same(b, parent)),
            _ => false,
        };
        if exact {
            return None;
        }
        let columns: Vec<String> = self.columns.iter().map(|column| format!("`{column}`")).collect();
        Some(format!("its columns are {}", columns.join(", ")))
    }
}

/// `Ok` when one of `indexes` qualifies for `(parent, related)`; otherwise why each index on either
/// key column doesn't, by index name. PostgreSQL compares column names exactly; SQLite and MySQL,
/// whose column names ignore case, ignore it.
pub(crate) fn judge(indexes: &[CatalogIndex], driver: Driver, parent: &str, related: &str) -> Result<(), Vec<String>> {
    let same = |a: &str, b: &str| match driver {
        Driver::Postgres => a == b,
        Driver::MySql | Driver::MariaDb | Driver::Sqlite => a.eq_ignore_ascii_case(b),
    };
    let mut near_misses = Vec::new();
    let mut sorted: Vec<&CatalogIndex> = indexes.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    for index in sorted {
        match index.refusal(same, parent, related) {
            None => return Ok(()),
            Some(why) => {
                if index
                    .columns
                    .iter()
                    .any(|column| same(column, parent) || same(column, related))
                {
                    near_misses.push(format!("`{}` doesn't count: {why}", index.name));
                }
            }
        }
    }
    Err(near_misses)
}

/// The catalog query that lists `table`'s indexes, and its bound values (`None` binds `NULL`):
///
/// - PostgreSQL: `pg_index` joined to its key columns, one row per key part (a `0` part, an
///   expression, has no column name), for `to_regclass(<quoted table>)`;
/// - MySQL and MariaDB: `information_schema.statistics`, one row per key part, for the table in
///   its schema (or the current database);
/// - SQLite: `pragma_index_list(<table>[, <schema>])`, one row per index; each index's parts then
///   come from [`sqlite_parts_query`].
pub(crate) fn catalog_query(driver: Driver, table: &str) -> (&'static str, Vec<Option<String>>) {
    let (schema, name) = split(table);
    match driver {
        Driver::Postgres => (POSTGRES_INDEXES, vec![Some(super::sql::quote(driver, table))]),
        Driver::MySql | Driver::MariaDb => (MYSQL_INDEXES, vec![schema.map(str::to_owned), Some(name.to_owned())]),
        Driver::Sqlite => match schema {
            Some(schema) => (SQLITE_INDEXES_IN, vec![Some(name.to_owned()), Some(schema.to_owned())]),
            None => (SQLITE_INDEXES, vec![Some(name.to_owned())]),
        },
    }
}

/// SQLite's query of one index's parts (`cid`, `name`), with its bound values.
pub(crate) fn sqlite_parts_query(table: &str, index: &str) -> (&'static str, Vec<Option<String>>) {
    match split(table).0 {
        Some(schema) => (SQLITE_PARTS_IN, vec![Some(index.to_owned()), Some(schema.to_owned())]),
        None => (SQLITE_PARTS, vec![Some(index.to_owned())]),
    }
}

/// `schema.table` into its schema and name.
fn split(table: &str) -> (Option<&str>, &str) {
    match table.split_once('.') {
        Some((schema, name)) => (Some(schema), name),
        None => (None, table),
    }
}

const POSTGRES_INDEXES: &str = "SELECT c.relname::text, i.indisunique, (i.indisvalid AND i.indisready AND i.indislive), \
     (i.indpred IS NOT NULL), (i.indexprs IS NOT NULL), i.indimmediate, a.attname::text \
     FROM pg_index i \
     JOIN pg_class c ON c.oid = i.indexrelid \
     CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
     LEFT JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum AND k.attnum > 0 \
     WHERE i.indrelid = to_regclass($1) \
     ORDER BY c.relname, k.ord";

const MYSQL_INDEXES: &str = "SELECT CAST(INDEX_NAME AS CHAR), CAST(NON_UNIQUE AS SIGNED), CAST(SUB_PART AS SIGNED), \
     CAST(COLUMN_NAME AS CHAR) \
     FROM information_schema.statistics \
     WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? \
     ORDER BY INDEX_NAME, SEQ_IN_INDEX";

const SQLITE_INDEXES: &str = "SELECT name, \"unique\", origin, partial FROM pragma_index_list(?)";
const SQLITE_INDEXES_IN: &str = "SELECT name, \"unique\", origin, partial FROM pragma_index_list(?, ?)";
const SQLITE_PARTS: &str = "SELECT cid, name FROM pragma_index_info(?) ORDER BY seqno";
const SQLITE_PARTS_IN: &str = "SELECT cid, name FROM pragma_index_info(?, ?) ORDER BY seqno";

/// One PostgreSQL catalog row: an index key part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PostgresPart {
    pub(crate) index: String,
    pub(crate) unique: bool,
    /// `indisvalid AND indisready AND indislive`.
    pub(crate) usable: bool,
    /// `indpred IS NOT NULL`.
    pub(crate) partial: bool,
    /// `indexprs IS NOT NULL`.
    pub(crate) expressions: bool,
    /// `indimmediate`: uniqueness is checked at each statement, not deferred to the commit.
    pub(crate) immediate: bool,
    /// The part's column, `None` for an expression part (`indkey` `0`).
    pub(crate) column: Option<String>,
}

/// PostgreSQL's parts, grouped into indexes (the rows come ordered by index name).
pub(crate) fn postgres_indexes(parts: &[PostgresPart]) -> Vec<CatalogIndex> {
    let mut indexes: Vec<CatalogIndex> = Vec::new();
    for part in parts {
        if indexes.last().is_none_or(|index| index.name != part.index) {
            let mut index = CatalogIndex::new(&part.index);
            index.unique = part.unique;
            index.usable = part.usable;
            index.deferred = !part.immediate;
            index.partial = part.partial;
            index.expression = part.expressions;
            indexes.push(index);
        }
        if let Some(index) = indexes.last_mut() {
            match &part.column {
                Some(column) => index.columns.push(column.clone()),
                None => index.expression = true,
            }
        }
    }
    indexes
}

/// One MySQL `information_schema.statistics` row: an index key part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MySqlPart {
    pub(crate) index: String,
    pub(crate) non_unique: i64,
    pub(crate) sub_part: Option<i64>,
    /// `NULL` for a functional key part.
    pub(crate) column: Option<String>,
}

/// MySQL's parts, grouped into indexes (the rows come ordered by index name).
pub(crate) fn mysql_indexes(parts: &[MySqlPart]) -> Vec<CatalogIndex> {
    let mut indexes: Vec<CatalogIndex> = Vec::new();
    for part in parts {
        if indexes.last().is_none_or(|index| index.name != part.index) {
            indexes.push(CatalogIndex::new(&part.index));
        }
        if let Some(index) = indexes.last_mut() {
            index.unique &= part.non_unique == 0;
            index.prefix |= part.sub_part.is_some();
            match &part.column {
                Some(column) => index.columns.push(column.clone()),
                None => index.expression = true,
            }
        }
    }
    indexes
}

/// One SQLite `pragma_index_list` row, with its `pragma_index_info` parts (`cid`, `name`).
pub(crate) fn sqlite_index(
    name: &str,
    unique: bool,
    origin: &str,
    partial: bool,
    parts: &[(i64, Option<String>)],
) -> CatalogIndex {
    let mut index = CatalogIndex::new(name);
    index.unique = unique && matches!(origin, "u" | "c" | "pk");
    index.partial = partial;
    for (cid, column) in parts {
        // `-2` is an expression, `-1` the rowid: neither is a key column.
        match column {
            Some(column) if *cid >= 0 => index.columns.push(column.clone()),
            _ => index.expression = true,
        }
    }
    index
}

/// `table`'s indexes, read from the connection's catalog.
async fn read_indexes(db: &Connection, table: &str) -> laravel::Result<Vec<CatalogIndex>> {
    let driver = db.driver();
    let rows = select(db, catalog_query(driver, table)).await?;
    match driver {
        Driver::Postgres => {
            let parts = rows
                .iter()
                .map(|row| {
                    Ok(PostgresPart {
                        index: row.try_get(0)?,
                        unique: row.try_get(1)?,
                        usable: row.try_get(2)?,
                        partial: row.try_get(3)?,
                        expressions: row.try_get(4)?,
                        immediate: row.try_get(5)?,
                        column: row.try_get(6)?,
                    })
                })
                .collect::<laravel::Result<Vec<_>>>()?;
            Ok(postgres_indexes(&parts))
        }
        Driver::MySql | Driver::MariaDb => {
            let parts = rows
                .iter()
                .map(|row| {
                    Ok(MySqlPart {
                        index: row.try_get(0)?,
                        non_unique: row.try_get(1)?,
                        sub_part: row.try_get(2)?,
                        column: row.try_get(3)?,
                    })
                })
                .collect::<laravel::Result<Vec<_>>>()?;
            Ok(mysql_indexes(&parts))
        }
        Driver::Sqlite => {
            let mut indexes = Vec::new();
            for row in &rows {
                let name: String = row.try_get(0)?;
                let unique: i64 = row.try_get(1)?;
                let origin: String = row.try_get(2)?;
                let partial: i64 = row.try_get(3)?;
                let parts = select(db, sqlite_parts_query(table, &name))
                    .await?
                    .iter()
                    .map(|part| Ok((part.try_get::<i64>(0)?, part.try_get::<Option<String>>(1)?)))
                    .collect::<laravel::Result<Vec<_>>>()?;
                indexes.push(sqlite_index(&name, unique == 1, &origin, partial == 1, &parts));
            }
            Ok(indexes)
        }
    }
}

async fn select(db: &Connection, (sql, binds): (&'static str, Vec<Option<String>>)) -> laravel::Result<Vec<Row>> {
    let mut query = db.query(sql);
    for bind in binds {
        query = query.bind(DbValue::Text(bind.map(Into::into)));
    }
    query.select().await
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAIR: (&str, &str) = ("product_id", "category_id");

    fn judged(indexes: &[CatalogIndex], driver: Driver) -> Result<(), Vec<String>> {
        judge(indexes, driver, PAIR.0, PAIR.1)
    }

    fn pg(index: &str, column: Option<&str>) -> PostgresPart {
        PostgresPart {
            index: index.to_owned(),
            unique: true,
            usable: true,
            partial: false,
            expressions: false,
            immediate: true,
            column: column.map(str::to_owned),
        }
    }

    fn pg_pair(index: &str, edit: impl Fn(&mut PostgresPart)) -> Vec<PostgresPart> {
        let mut parts = vec![pg(index, Some("product_id")), pg(index, Some("category_id"))];
        parts.iter_mut().for_each(edit);
        parts
    }

    fn my(index: &str, column: Option<&str>) -> MySqlPart {
        MySqlPart {
            index: index.to_owned(),
            non_unique: 0,
            sub_part: None,
            column: column.map(str::to_owned),
        }
    }

    #[test]
    fn the_catalog_queries_name_every_condition() {
        let (sql, binds) = catalog_query(Driver::Postgres, "category_product");
        assert_eq!(
            sql,
            "SELECT c.relname::text, i.indisunique, (i.indisvalid AND i.indisready AND i.indislive), \
             (i.indpred IS NOT NULL), (i.indexprs IS NOT NULL), i.indimmediate, a.attname::text \
             FROM pg_index i \
             JOIN pg_class c ON c.oid = i.indexrelid \
             CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
             LEFT JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum AND k.attnum > 0 \
             WHERE i.indrelid = to_regclass($1) \
             ORDER BY c.relname, k.ord"
        );
        assert_eq!(binds, [Some("\"category_product\"".to_owned())]);
        let (_, binds) = catalog_query(Driver::Postgres, "shop.category_product");
        assert_eq!(binds, [Some("\"shop\".\"category_product\"".to_owned())]);

        let (sql, binds) = catalog_query(Driver::MySql, "category_product");
        assert_eq!(
            sql,
            "SELECT CAST(INDEX_NAME AS CHAR), CAST(NON_UNIQUE AS SIGNED), CAST(SUB_PART AS SIGNED), \
             CAST(COLUMN_NAME AS CHAR) \
             FROM information_schema.statistics \
             WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? \
             ORDER BY INDEX_NAME, SEQ_IN_INDEX"
        );
        assert_eq!(binds, [None, Some("category_product".to_owned())]);
        let (_, binds) = catalog_query(Driver::MariaDb, "shop.category_product");
        assert_eq!(binds, [Some("shop".to_owned()), Some("category_product".to_owned())]);

        assert_eq!(
            catalog_query(Driver::Sqlite, "category_product"),
            (
                "SELECT name, \"unique\", origin, partial FROM pragma_index_list(?)",
                vec![Some("category_product".to_owned())]
            )
        );
        assert_eq!(
            sqlite_parts_query("aux.category_product", "pair"),
            (
                "SELECT cid, name FROM pragma_index_info(?, ?) ORDER BY seqno",
                vec![Some("pair".to_owned()), Some("aux".to_owned())]
            )
        );
    }

    /// A deferrable unique constraint checks duplicates only at commit, so a
    /// concurrent attach could commit a second link where the write protocol needs an immediate
    /// unique violation (its relation race). The rows are what the catalog query returns for
    /// `UNIQUE (product_id, category_id)` and for the same constraint `DEFERRABLE INITIALLY
    /// DEFERRED` (or `INITIALLY IMMEDIATE`: `indimmediate` is false for both).
    #[test]
    fn postgres_counts_only_an_immediate_unique_pair_index() {
        let row = |index: &str, immediate: bool, column: &str| PostgresPart {
            index: index.to_owned(),
            unique: true,
            usable: true,
            partial: false,
            expressions: false,
            immediate,
            column: Some(column.to_owned()),
        };
        let immediate = [
            row("category_product_pair_unique", true, "product_id"),
            row("category_product_pair_unique", true, "category_id"),
        ];
        assert_eq!(judged(&postgres_indexes(&immediate), Driver::Postgres), Ok(()));
        let deferred = [
            row("category_product_pair_unique", false, "product_id"),
            row("category_product_pair_unique", false, "category_id"),
        ];
        assert_eq!(
            judged(&postgres_indexes(&deferred), Driver::Postgres),
            Err(vec![
                "`category_product_pair_unique` doesn't count: it is deferrable, so a duplicate fails only at \
                 commit"
                    .to_owned()
            ])
        );
    }

    #[test]
    fn postgres_counts_only_a_valid_complete_unique_pair_index() {
        let accepted = postgres_indexes(&pg_pair("pair", |_| {}));
        assert_eq!(judged(&accepted, Driver::Postgres), Ok(()));
        let reversed = postgres_indexes(&[pg("pair", Some("category_id")), pg("pair", Some("product_id"))]);
        assert_eq!(judged(&reversed, Driver::Postgres), Ok(()));

        let refused = |parts: Vec<PostgresPart>| judged(&postgres_indexes(&parts), Driver::Postgres);
        assert_eq!(
            refused(pg_pair("pair", |part| part.usable = false)),
            Err(vec![
                "`pair` doesn't count: it is invalid or still being built".to_owned()
            ])
        );
        assert_eq!(
            refused(pg_pair("pair", |part| part.partial = true)),
            Err(vec!["`pair` doesn't count: it is partial".to_owned()])
        );
        assert_eq!(
            refused(pg_pair("pair", |part| part.unique = false)),
            Err(vec!["`pair` doesn't count: it isn't unique".to_owned()])
        );
        // `(product_id, lower(category_id))`: an expression part has key `0` and no column.
        assert_eq!(
            refused(vec![pg("expr", Some("product_id")), pg("expr", None)]),
            Err(vec!["`expr` doesn't count: it has an expression part".to_owned()])
        );
        assert_eq!(
            refused(pg_pair("expr", |part| part.expressions = true)),
            Err(vec!["`expr` doesn't count: it has an expression part".to_owned()])
        );
        let mut three = pg_pair("three", |_| {});
        three.push(pg("three", Some("position")));
        assert_eq!(
            refused(three),
            Err(vec![
                "`three` doesn't count: its columns are `product_id`, `category_id`, `position`".to_owned()
            ])
        );
        // Names are exact on PostgreSQL.
        assert_eq!(
            refused(vec![pg("pair", Some("Product_Id")), pg("pair", Some("category_id"))]),
            Err(vec![
                "`pair` doesn't count: its columns are `Product_Id`, `category_id`".to_owned()
            ])
        );
        // An index on neither key column isn't a near miss.
        assert_eq!(refused(vec![pg("name_unique", Some("name"))]), Err(vec![]));
        // One qualifying index is enough.
        let mut both = pg_pair("a_partial", |part| part.partial = true);
        both.extend(pg_pair("b_pair", |_| {}));
        assert_eq!(refused(both), Ok(()));
    }

    #[test]
    fn mysql_counts_only_a_whole_column_unique_pair_index() {
        let accepted = mysql_indexes(&[my("pair", Some("product_id")), my("pair", Some("category_id"))]);
        assert_eq!(judged(&accepted, Driver::MySql), Ok(()));
        let primary = mysql_indexes(&[my("PRIMARY", Some("CATEGORY_ID")), my("PRIMARY", Some("product_id"))]);
        assert_eq!(judged(&primary, Driver::MySql), Ok(()));

        let refused = |parts: Vec<MySqlPart>| judged(&mysql_indexes(&parts), Driver::MySql);
        let mut prefix = my("prefix", Some("category_id"));
        prefix.sub_part = Some(8);
        assert_eq!(
            refused(vec![my("prefix", Some("product_id")), prefix]),
            Err(vec!["`prefix` doesn't count: it indexes a column prefix".to_owned()])
        );
        assert_eq!(
            refused(vec![my("functional", Some("product_id")), my("functional", None)]),
            Err(vec!["`functional` doesn't count: it has an expression part".to_owned()])
        );
        let mut plain = vec![my("plain", Some("product_id")), my("plain", Some("category_id"))];
        plain.iter_mut().for_each(|part| part.non_unique = 1);
        assert_eq!(
            refused(plain),
            Err(vec!["`plain` doesn't count: it isn't unique".to_owned()])
        );
        assert_eq!(
            refused(vec![
                my("three", Some("product_id")),
                my("three", Some("category_id")),
                my("three", Some("position")),
            ]),
            Err(vec![
                "`three` doesn't count: its columns are `product_id`, `category_id`, `position`".to_owned()
            ])
        );
    }

    #[test]
    fn sqlite_counts_unique_constraints_indexes_and_composite_keys() {
        let parts = [(0, Some("product_id".to_owned())), (1, Some("category_id".to_owned()))];
        for origin in ["u", "c", "pk"] {
            let index = sqlite_index("pair", true, origin, false, &parts);
            assert_eq!(judged(&[index], Driver::Sqlite), Ok(()), "origin {origin}");
        }
        let refused = |index: CatalogIndex| judged(&[index], Driver::Sqlite);
        assert_eq!(
            refused(sqlite_index("pair", true, "c", true, &parts)),
            Err(vec!["`pair` doesn't count: it is partial".to_owned()])
        );
        assert_eq!(
            refused(sqlite_index("pair", false, "c", false, &parts)),
            Err(vec!["`pair` doesn't count: it isn't unique".to_owned()])
        );
        assert_eq!(
            refused(sqlite_index(
                "expr",
                true,
                "c",
                false,
                &[(0, Some("product_id".to_owned())), (-2, None)]
            )),
            Err(vec!["`expr` doesn't count: it has an expression part".to_owned()])
        );
    }

    #[test]
    fn the_window_refusal_names_the_requirement() {
        let decl = Decl {
            id: DeclId::new("articles", "tags"),
            feature: Feature::Many {
                writable: true,
                human_only: false,
                hide_on_create: false,
                mode: crate::schema::ManyMode::Field,
                max_items: 50,
                pivot: Vec::new(),
                approval: crate::relations::approval::RuleChoice::Default,
            },
            hops: Vec::new(),
            connection: None,
            intent: crate::relations::Intent::default(),
        };
        assert_eq!(
            no_windows(&decl, "near \"(\": syntax error"),
            "`articles.tags` reads its keys with a window function (`ROW_NUMBER() OVER`), which the `default` \
             connection's database doesn't support; many fields need SQLite 3.25 or later, MySQL 8 or later, or \
             PostgreSQL (near \"(\": syntax error)"
        );
    }
}
