//! The SQL of zoned bucket queries and grouped aggregates, per driver.
//!
//! Every timestamp, offset and split key is bound, and every computed key is grouped by its ordinal,
//! so no parameterized expression is compiled twice (PostgreSQL numbers placeholders afresh each
//! time).

use std::sync::{Mutex, OnceLock};

use laravel::db::{self, AssertSqlSafe, Condition, Driver, Expr, Raw, Value as DbValue, col};

use crate::relations::sql::quote;
use crate::resource::BucketUnit;

/// How a date column holds its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    /// An instant (stored as UTC): shifted onto the panel's clock.
    Instant,
    /// A date, or a civil date-time read as panel-local wall time: never shifted.
    Civil,
}

/// The column `name`, compared under `collation` when one is given (MySQL's exact comparison).
pub(crate) fn column(driver: Driver, name: &str, collation: Option<&str>) -> Expr {
    match collation {
        Some(collation) => db::raw!(AssertSqlSafe(format!("{} COLLATE {collation}", quote(driver, name)))).into(),
        None => col(name),
    }
}

/// The value of `column` SQLite's date functions read: the stored text cut to whole seconds, since
/// SQLite rounds a parsed time to milliseconds (`…:59.999999999` would become the next second).
fn sqlite_seconds(column: &Expr) -> Raw {
    db::raw!("substr({column}, 1, 19)")
}

/// The shift in seconds of each row: one bound offset, or a `CASE` over the segments' starts. Each
/// `CASE` halves the segments, so even centuries of clock changes nest only a few deep (SQLite
/// refuses a deeper expression).
fn shift(column: &Expr, shifts: &[(DbValue<'static>, i64)]) -> Raw {
    if shifts.len() < 2 {
        let offset = shifts.first().map_or(0, |(_, offset)| *offset);
        return db::raw!("{offset}");
    }
    let (before, after) = shifts.split_at(shifts.len() / 2);
    let start = after[0].0.clone();
    let (before, after) = (shift(column, before), shift(column, after));
    db::raw!("CASE WHEN {column} < {start} THEN {before} ELSE {after} END")
}

/// The value bucketed: `column` shifted onto the panel's clock (an instant), or as stored.
fn shifted(driver: Driver, column: &Expr, stored: Stored, shifts: &[(DbValue<'static>, i64)]) -> Expr {
    let seconds = sqlite_seconds(column);
    match (driver, stored) {
        (Driver::Sqlite, Stored::Civil) => seconds.into(),
        (_, Stored::Civil) => column.clone(),
        (Driver::Sqlite, Stored::Instant) => {
            let shift = shift(column, shifts);
            db::raw!("datetime({seconds}, printf('%+d seconds', {shift}))").into()
        }
        (Driver::Postgres, Stored::Instant) => {
            let shift = shift(column, shifts);
            db::raw!("{column} + {shift} * INTERVAL '1 second'").into()
        }
        (Driver::MySql | Driver::MariaDb, Stored::Instant) => {
            let shift = shift(column, shifts);
            db::raw!("{column} + INTERVAL {shift} SECOND").into()
        }
    }
}

/// The bucket key of column `name` as text: `YYYY-MM-DD` for a day, a
/// week's Monday or a month's first day; `YYYY-MM-DDTHH:00:00Z` for a UTC hour (never shifted).
pub(crate) fn bucket_key(
    driver: Driver,
    unit: BucketUnit,
    name: &str,
    stored: Stored,
    shifts: &[(DbValue<'static>, i64)],
) -> Raw {
    let column = &col(name);
    if unit == BucketUnit::Hour {
        return match driver {
            Driver::Postgres => {
                db::raw!("to_char(date_trunc('hour', {column}), 'YYYY-MM-DD\"T\"HH24\":00:00Z\"')")
            }
            Driver::Sqlite => {
                let seconds = sqlite_seconds(column);
                db::raw!("strftime('%Y-%m-%dT%H:00:00Z', {seconds})")
            }
            Driver::MySql | Driver::MariaDb => db::raw!("DATE_FORMAT({column}, '%Y-%m-%dT%H:00:00Z')"),
        };
    }
    let at = shifted(driver, column, stored, shifts);
    match (driver, unit) {
        (Driver::Postgres, BucketUnit::Week) => db::raw!("to_char(date_trunc('week', {at}), 'YYYY-MM-DD')"),
        (Driver::Postgres, BucketUnit::Month) => db::raw!("to_char({at}, 'YYYY-MM-01')"),
        (Driver::Postgres, _) => db::raw!("to_char({at}, 'YYYY-MM-DD')"),
        // `weekday 0` moves on to Sunday (or stays on one); six days back is its Monday.
        (Driver::Sqlite, BucketUnit::Week) => db::raw!("strftime('%Y-%m-%d', {at}, 'weekday 0', '-6 days')"),
        (Driver::Sqlite, BucketUnit::Month) => db::raw!("strftime('%Y-%m-01', {at})"),
        (Driver::Sqlite, _) => db::raw!("strftime('%Y-%m-%d', {at})"),
        (Driver::MySql | Driver::MariaDb, BucketUnit::Week) => {
            db::raw!("DATE_FORMAT(DATE({at}) - INTERVAL WEEKDAY({at}) DAY, '%Y-%m-%d')")
        }
        (Driver::MySql | Driver::MariaDb, BucketUnit::Month) => db::raw!("DATE_FORMAT({at}, '%Y-%m-01')"),
        (Driver::MySql | Driver::MariaDb, _) => db::raw!("DATE_FORMAT({at}, '%Y-%m-%d')"),
    }
}

/// Whether column `by` (`exact` when compared) is one of the ranked `keys`, or null when the null
/// group ranked. With no keys, no `IN ()` is written.
pub(crate) fn ranked(by: &str, exact: &Expr, keys: &[String], null_ranked: bool) -> Condition {
    let null = null_ranked.then(|| col(by).is_null());
    let known = (!keys.is_empty()).then(|| exact.clone().is_in(keys.to_vec()));
    db::any_present([known, null]).unwrap_or_else(|| db::raw!("1 = 0").into())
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

    /// `expr` as `driver` reads it, on a connection that never dials its server.
    fn text(driver: Driver, expr: impl Into<Expr>) -> String {
        use laravel::config::database::{ConnectionConfig, Database};
        let url = match driver {
            Driver::Sqlite => "sqlite::memory:",
            Driver::Postgres => "postgres://u:p@localhost/t",
            Driver::MySql => "mysql://u:p@localhost/t",
            Driver::MariaDb => "mariadb://u:p@localhost/t",
        };
        let manager = laravel::db::DatabaseManager::new(&Database::default(), std::env::temp_dir());
        let connection = manager.connect(ConnectionConfig::new(url)).expect("a connection");
        let sql = connection.table("t").select([expr.into().alias("x")]).to_sql();
        let sql = sql.expect("compiled").text().to_owned();
        let (_, sql) = sql.split_once("select ").expect("a select");
        sql.rsplit_once(" as ").expect("an alias").0.to_owned()
    }

    #[test]
    fn a_shift_is_one_offset_or_cases_over_the_segment_starts() {
        let shifted = |count: usize| text(Driver::MySql, shift(&col("at"), &shifts()[..count]));
        assert_eq!(shifted(0), "?");
        assert_eq!(shifted(1), "?");
        assert_eq!(
            shifted(3),
            "CASE WHEN `at` < ? THEN (?) ELSE (CASE WHEN `at` < ? THEN (?) ELSE (?) END) END"
        );
    }

    #[test]
    fn bucket_keys_read_per_driver() {
        let key = |driver, unit, stored| text(driver, bucket_key(driver, unit, "at", stored, &shifts()[..1]));
        assert_eq!(
            key(Driver::Sqlite, BucketUnit::Day, Stored::Instant),
            "strftime('%Y-%m-%d', (datetime((substr(`at`, 1, 19)), printf('%+d seconds', (?)))))"
        );
        assert_eq!(
            key(Driver::Sqlite, BucketUnit::Week, Stored::Civil),
            "strftime('%Y-%m-%d', (substr(`at`, 1, 19)), 'weekday 0', '-6 days')"
        );
        assert_eq!(
            key(Driver::Postgres, BucketUnit::Month, Stored::Instant),
            "to_char((\"at\" + ($1) * INTERVAL '1 second'), 'YYYY-MM-01')"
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
        let ranked = |keys: &[&str], null| {
            let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
            let exact = column(Driver::MySql, "by", Some("x"));
            text(Driver::MySql, db::expr(ranked("by", &exact, &keys, null)))
        };
        assert_eq!(ranked(&[], false), "(1 = 0)");
        assert_eq!(ranked(&[], true), "(`by` is null)");
        assert_eq!(ranked(&["a", "b"], false), "(`by` COLLATE x in (?, ?))");
        assert_eq!(ranked(&["a", "b"], true), "(`by` COLLATE x in (?, ?) or `by` is null)");
    }
}
