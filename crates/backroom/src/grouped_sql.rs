//! The SQL of zoned bucket queries and grouped aggregates, per driver.
//!
//! `db::raw!` takes static SQL around bound values, and these expressions depend on the driver,
//! the column and the number of offset segments. [`Sql`] builds a [`Raw`] from SQL fragments it
//! interns (a finite set: drivers × units × quoted column names × segment counts × collations;
//! never a value) and from bound values. Every timestamp, offset and split key is bound, and every
//! computed key is grouped by its ordinal, so no parameterized expression is compiled twice
//! (PostgreSQL numbers placeholders afresh each time).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use laravel::db::{Driver, Raw, Value as DbValue};

use crate::relations::sql::quote;
use crate::resource::BucketUnit;

/// `text` as a `&'static str`, leaked once per distinct fragment.
fn intern(text: &str) -> &'static str {
    static FRAGMENTS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut set = FRAGMENTS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = set.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

/// A [`Raw`] built from SQL fragments and bound values.
pub(crate) struct Sql {
    raw: Raw,
    /// The SQL text written so far, values as `?` (for tests and messages only).
    text: String,
}

impl Sql {
    pub(crate) fn new() -> Self {
        Self {
            raw: Raw::__template(),
            text: String::new(),
        }
    }

    /// Appends SQL that backroom wrote (never a value).
    pub(crate) fn sql(&mut self, fragment: &str) -> &mut Self {
        if !fragment.is_empty() {
            self.raw.__sql(intern(fragment));
            self.text.push_str(fragment);
        }
        self
    }

    /// Appends a bound value.
    pub(crate) fn value(&mut self, value: DbValue<'static>) -> &mut Self {
        self.raw.__value(value);
        self.text.push('?');
        self
    }

    pub(crate) fn finish(self) -> Raw {
        self.raw
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

/// How a date column holds its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    /// An instant (stored as UTC): shifted onto the panel's clock.
    Instant,
    /// A date, or a civil date-time read as panel-local wall time: never shifted.
    Civil,
}

/// `column` quoted for `driver`, with `COLLATE collation` when one is given (MySQL's exact
/// comparison).
pub(crate) fn column(driver: Driver, name: &str, collation: Option<&str>) -> String {
    match collation {
        Some(collation) => format!("{} COLLATE {collation}", quote(driver, name)),
        None => quote(driver, name),
    }
}

/// The value of `column` SQLite's date functions read: the stored text cut to whole seconds, since
/// SQLite rounds a parsed time to milliseconds (`…:59.999999999` would become the next second).
fn sqlite_seconds(column: &str) -> String {
    format!("substr({column}, 1, 19)")
}

/// The shift in seconds of each row: one bound offset, or a `CASE` over the segments' starts.
fn shift(sql: &mut Sql, column: &str, shifts: &[(DbValue<'static>, i64)]) {
    match shifts {
        [] => {
            sql.value(DbValue::BigInteger(Some(0)));
        }
        [(_, only)] => {
            sql.value(DbValue::BigInteger(Some(*only)));
        }
        [first, rest @ ..] => {
            sql.sql("CASE");
            let mut previous = first.1;
            for (start, offset) in rest {
                sql.sql(&format!(" WHEN {column} < "))
                    .value(start.clone())
                    .sql(" THEN ")
                    .value(DbValue::BigInteger(Some(previous)));
                previous = *offset;
            }
            sql.sql(" ELSE ").value(DbValue::BigInteger(Some(previous))).sql(" END");
        }
    }
}

/// The value bucketed: `column` shifted onto the panel's clock (an instant), or as stored.
fn shifted(sql: &mut Sql, driver: Driver, column: &str, stored: Stored, shifts: &[(DbValue<'static>, i64)]) {
    match (driver, stored) {
        (Driver::Sqlite, Stored::Civil) => {
            sql.sql(&sqlite_seconds(column));
        }
        (Driver::Sqlite, Stored::Instant) => {
            sql.sql(&format!("datetime({}, printf('%+d seconds', ", sqlite_seconds(column)));
            shift(sql, column, shifts);
            sql.sql("))");
        }
        (Driver::Postgres, Stored::Instant) => {
            sql.sql(&format!("({column} + ("));
            shift(sql, column, shifts);
            sql.sql(") * INTERVAL '1 second')");
        }
        (Driver::MySql | Driver::MariaDb, Stored::Instant) => {
            sql.sql(&format!("({column} + INTERVAL ("));
            shift(sql, column, shifts);
            sql.sql(") SECOND)");
        }
        (_, Stored::Civil) => {
            sql.sql(column);
        }
    }
}

/// The bucket key of `column` (already quoted) as text: `YYYY-MM-DD` for a day, a
/// week's Monday or a month's first day; `YYYY-MM-DDTHH:00:00Z` for a UTC hour (never shifted).
pub(crate) fn bucket_key(
    sql: &mut Sql,
    driver: Driver,
    unit: BucketUnit,
    column: &str,
    stored: Stored,
    shifts: &[(DbValue<'static>, i64)],
) {
    let postgres = driver == Driver::Postgres;
    let sqlite = driver == Driver::Sqlite;
    match unit {
        BucketUnit::Hour => {
            if postgres {
                sql.sql(&format!(
                    "to_char(date_trunc('hour', {column}), 'YYYY-MM-DD\"T\"HH24\":00:00Z\"')"
                ));
            } else if sqlite {
                sql.sql(&format!("strftime('%Y-%m-%dT%H:00:00Z', {})", sqlite_seconds(column)));
            } else {
                sql.sql(&format!("DATE_FORMAT({column}, '%Y-%m-%dT%H:00:00Z')"));
            }
        }
        BucketUnit::Day | BucketUnit::Month => {
            let (pg, my, lite) = if unit == BucketUnit::Day {
                ("'YYYY-MM-DD'", "'%Y-%m-%d'", "'%Y-%m-%d'")
            } else {
                ("'YYYY-MM-01'", "'%Y-%m-01'", "'%Y-%m-01'")
            };
            if postgres {
                sql.sql("to_char(");
                shifted(sql, driver, column, stored, shifts);
                sql.sql(&format!(", {pg})"));
            } else if sqlite {
                sql.sql(&format!("strftime({lite}, "));
                shifted(sql, driver, column, stored, shifts);
                sql.sql(")");
            } else {
                sql.sql("DATE_FORMAT(");
                shifted(sql, driver, column, stored, shifts);
                sql.sql(&format!(", {my})"));
            }
        }
        BucketUnit::Week => {
            if postgres {
                sql.sql("to_char(date_trunc('week', ");
                shifted(sql, driver, column, stored, shifts);
                sql.sql("), 'YYYY-MM-DD')");
            } else if sqlite {
                // `weekday 0` moves on to Sunday (or stays on one); six days back is its Monday.
                sql.sql("strftime('%Y-%m-%d', ");
                shifted(sql, driver, column, stored, shifts);
                sql.sql(", 'weekday 0', '-6 days')");
            } else {
                sql.sql("DATE_FORMAT(DATE(");
                shifted(sql, driver, column, stored, shifts);
                sql.sql(") - INTERVAL WEEKDAY(");
                shifted(sql, driver, column, stored, shifts);
                sql.sql(") DAY, '%Y-%m-%d')");
            }
        }
    }
}

/// Whether `by` is one of the ranked `keys` (or null, when the null group ranked).
/// With no keys, no `IN ()` is written.
pub(crate) fn ranked(sql: &mut Sql, by: &str, by_exact: &str, keys: &[String], null_ranked: bool) {
    match (keys.is_empty(), null_ranked) {
        (true, true) => {
            sql.sql(&format!("{by} IS NULL"));
        }
        (true, false) => {
            sql.sql("1 = 0");
        }
        (false, null) => {
            sql.sql(&format!("({by_exact} IN ("));
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    sql.sql(", ");
                }
                sql.value(DbValue::Text(Some(key.clone().into())));
            }
            sql.sql(")");
            if null {
                sql.sql(&format!(" OR {by} IS NULL"));
            }
            sql.sql(")");
        }
    }
}

/// The exact (binary, NO PAD where the server has one) collation of the MySQL-family
/// connection `connection` (the default for `None`), read once per connection; `None` elsewhere.
pub(crate) async fn exact_collation(connection: Option<&str>) -> crate::BackroomResult<Option<&'static str>> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, &'static str>>> = OnceLock::new();
    let handle = match connection {
        Some(name) => laravel::db::connection(name)?,
        None => laravel::db::default_connection()?,
    };
    let driver = handle.driver();
    if !matches!(driver, Driver::MySql | Driver::MariaDb) {
        return Ok(None);
    }
    let key = connection.unwrap_or("").to_owned();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return Ok(Some(found));
    }
    let version = handle
        .query("SELECT VERSION()")
        .scalar::<String>()
        .await?
        .unwrap_or_default();
    let collation = crate::storage::exact_collation(&version, driver == Driver::MariaDb);
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, collation);
    Ok(Some(collation))
}

/// Whether a column of `kind` compares as text (and takes MySQL's exact collation).
pub(crate) const fn is_text(kind: &crate::schema::FieldType) -> bool {
    matches!(
        kind,
        crate::schema::FieldType::String | crate::schema::FieldType::Text | crate::schema::FieldType::Enum(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shifts() -> Vec<(DbValue<'static>, i64)> {
        vec![
            (DbValue::Text(Some("a".into())), 3600),
            (DbValue::Text(Some("b".into())), 7200),
            (DbValue::Text(Some("c".into())), 3600),
        ]
    }

    #[test]
    fn a_shift_is_one_offset_or_a_case_over_segment_starts() {
        let mut sql = Sql::new();
        shift(&mut sql, "`at`", &shifts()[..1]);
        assert_eq!(sql.text(), "?");
        let mut sql = Sql::new();
        shift(&mut sql, "`at`", &shifts());
        assert_eq!(sql.text(), "CASE WHEN `at` < ? THEN ? WHEN `at` < ? THEN ? ELSE ? END");
    }

    #[test]
    fn bucket_keys_read_per_driver() {
        let key = |driver, unit, stored| {
            let mut sql = Sql::new();
            bucket_key(&mut sql, driver, unit, &quote(driver, "at"), stored, &shifts()[..1]);
            sql.text().to_owned()
        };
        assert_eq!(
            key(Driver::Sqlite, BucketUnit::Day, Stored::Instant),
            "strftime('%Y-%m-%d', datetime(substr(`at`, 1, 19), printf('%+d seconds', ?)))"
        );
        assert_eq!(
            key(Driver::Sqlite, BucketUnit::Week, Stored::Civil),
            "strftime('%Y-%m-%d', substr(`at`, 1, 19), 'weekday 0', '-6 days')"
        );
        assert_eq!(
            key(Driver::Postgres, BucketUnit::Month, Stored::Instant),
            "to_char((\"at\" + (?) * INTERVAL '1 second'), 'YYYY-MM-01')"
        );
        assert_eq!(
            key(Driver::MySql, BucketUnit::Week, Stored::Instant),
            "DATE_FORMAT(DATE((`at` + INTERVAL (?) SECOND)) - INTERVAL WEEKDAY((`at` + INTERVAL (?) SECOND)) DAY, '%Y-%m-%d')"
        );
        assert_eq!(
            key(Driver::Postgres, BucketUnit::Hour, Stored::Instant),
            "to_char(date_trunc('hour', \"at\"), 'YYYY-MM-DD\"T\"HH24\":00:00Z\"')"
        );
        assert_eq!(
            key(Driver::MySql, BucketUnit::Day, Stored::Civil),
            "DATE_FORMAT(`at`, '%Y-%m-%d')"
        );
    }

    #[test]
    fn a_ranking_never_writes_an_empty_in_list() {
        let ranked_text = |keys: &[String], null| {
            let mut sql = Sql::new();
            ranked(&mut sql, "`by`", "`by` COLLATE x", keys, null);
            sql.text().to_owned()
        };
        assert_eq!(ranked_text(&[], false), "1 = 0");
        assert_eq!(ranked_text(&[], true), "`by` IS NULL");
        assert_eq!(
            ranked_text(&["a".into(), "b".into()], true),
            "(`by` COLLATE x IN (?, ?) OR `by` IS NULL)"
        );
    }

    #[test]
    fn fragments_are_interned_once() {
        let a = intern("SUM(`x`)");
        let b = intern(&String::from("SUM(`x`)"));
        assert!(std::ptr::eq(a, b));
    }
}
