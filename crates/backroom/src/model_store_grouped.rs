//! `ModelStore`'s zoned bucket queries and grouped aggregates.

use laravel::db::{Builder, Decode, Driver, Raw, Value as DbValue};
use serde_json::Value;

use crate::context::{BackroomError, BackroomResult};
use crate::grouped_sql::{self, Sql, Stored};
use crate::i18n::msg;
use crate::relations::sql::quote;
use crate::resource::{AggregateOp, BucketSpec, Group, GroupKey, GroupSpec, KeyedBucket};
use crate::schema::FieldType;

/// The most groups a grouped aggregate reads.
pub(crate) const MAX_GROUPS: usize = 50_000;
/// The most rows a SQLite decimal sum reads to add in Rust.
pub(crate) const MAX_DECIMAL_ROWS: usize = 200_000;

/// The caps, lowered by tests (`testing::lower_group_caps`).
pub(crate) fn caps() -> (usize, usize) {
    #[cfg(feature = "testing")]
    if let Some(caps) = crate::testing::group_caps() {
        return caps;
    }
    (MAX_GROUPS, MAX_DECIMAL_ROWS)
}

fn too_many_groups(column: &str) -> BackroomError {
    BackroomError::invalid(msg!("metric.too_many_groups", column = column, max = caps().0))
}

fn too_many_rows() -> BackroomError {
    BackroomError::invalid(msg!("metric.too_many_rows", max = caps().1))
}

/// What one group or bucket row holds before it becomes a [`Value`].
enum Agg {
    /// `COUNT(*)` or `COUNT(DISTINCT ..)`: the value is the count.
    Count,
    /// `SUM(col)` and `COUNT(col)` of an integer column.
    Integer,
    /// … of a float column.
    Float,
    /// … of a decimal column, summed in SQL (PostgreSQL, MySQL).
    Decimal,
    /// … of a decimal column on SQLite: the rows, added in Rust.
    DecimalRows,
}

/// The parts of one query: the driver, the aggregate's SQL and what it decodes as.
pub(crate) struct Plan {
    agg: Agg,
    /// The value and count columns (none for `DecimalRows`, which selects the column itself).
    selects: Vec<Raw>,
}

/// The aggregate of `op` over `column` (of `kind`) on `driver`, with MySQL's `collation` for a
/// distinct text column.
pub(crate) fn plan(
    driver: Driver,
    op: AggregateOp,
    column: Option<(&str, &FieldType)>,
    collation: Option<&str>,
) -> BackroomResult<Plan> {
    let raw = |text: String| {
        let mut sql = Sql::new();
        sql.sql(&text);
        sql.finish()
    };
    Ok(match (op, column) {
        (AggregateOp::Count, _) => Plan {
            agg: Agg::Count,
            selects: vec![raw("COUNT(*)".into()), raw("COUNT(*)".into())],
        },
        (AggregateOp::CountDistinct, Some((name, kind))) => Plan {
            agg: Agg::Count,
            selects: vec![
                distinct(driver, name, kind, collation)?,
                distinct(driver, name, kind, collation)?,
            ],
        },
        (AggregateOp::Sum | AggregateOp::Avg, Some((name, kind))) => {
            let quoted = quote(driver, name);
            let agg = match kind {
                FieldType::Integer => Agg::Integer,
                FieldType::Float => Agg::Float,
                FieldType::Decimal if driver == Driver::Sqlite => Agg::DecimalRows,
                FieldType::Decimal => Agg::Decimal,
                _ => return Err(BackroomError::Unsupported("buckets_at")),
            };
            let selects = if matches!(agg, Agg::DecimalRows) {
                vec![raw(quoted)]
            } else {
                vec![raw(format!("SUM({quoted})")), raw(format!("COUNT({quoted})"))]
            };
            Plan { agg, selects }
        }
        _ => return Err(BackroomError::Unsupported("buckets_at")),
    })
}

/// `COUNT(DISTINCT column)`, under MySQL's exact `collation` for text; refused for a
/// JSON-stored column (PostgreSQL has no equality on `json`).
pub(crate) fn distinct(driver: Driver, name: &str, kind: &FieldType, collation: Option<&str>) -> BackroomResult<Raw> {
    if kind.is_json() {
        return Err(BackroomError::invalid(msg!("metric.json_distinct", column = name)));
    }
    let exact = grouped_sql::column(driver, name, collation.filter(|_| grouped_sql::is_text(kind)));
    let mut sql = Sql::new();
    sql.sql(&format!("COUNT(DISTINCT {exact})"));
    Ok(sql.finish())
}

/// A sum that stays exact across rows (the metric's accumulator), keyed by the group columns.
struct Exact {
    sum: crate::metric::Sum,
    count: u64,
}

/// Runs `query` (its key columns already selected: `keys` of them, grouped by ordinal unless the
/// plan adds rows in Rust) and returns `(keys, value, count)` per group.
pub(crate) async fn run(
    query: Builder,
    plan: Plan,
    keys: usize,
    cap: usize,
    rows_cap: usize,
    capped: impl Fn() -> BackroomError,
) -> BackroomResult<Vec<(Vec<Option<String>>, Value, u64)>> {
    let Plan { agg, selects } = plan;
    let mut query = query;
    for (index, select) in selects.into_iter().enumerate() {
        query = query.add_select([select.alias(format!("m27b_v{index}"))]);
    }
    let grouped = !matches!(agg, Agg::DecimalRows);
    if grouped {
        let ordinals: Vec<Raw> = (1..=keys)
            .map(|ordinal| {
                let mut sql = Sql::new();
                sql.sql(&ordinal.to_string());
                sql.finish()
            })
            .collect();
        query = query.group_by(ordinals);
    }
    // The SQLite decimal path reads rows, not groups: its limit is the row cap.
    let limit = u64::try_from(if grouped { cap } else { rows_cap })
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let query = query.limit(limit);
    let rows: Vec<(Vec<Option<String>>, Value, u64)> = match agg {
        Agg::Count => fetch::<i64>(query, keys)
            .await?
            .into_iter()
            .map(|(keys, value, count)| {
                let value = value.unwrap_or(0);
                (
                    keys,
                    Value::from(value),
                    u64::try_from(count.max(value)).unwrap_or_default(),
                )
            })
            .collect(),
        Agg::Integer => fetch::<i64>(query, keys)
            .await
            .map_err(crate::model_store::sum_error)?
            .into_iter()
            .map(|(keys, sum, count)| {
                (
                    keys,
                    Value::from(sum.unwrap_or(0)),
                    u64::try_from(count).unwrap_or_default(),
                )
            })
            .collect(),
        Agg::Float => fetch::<f64>(query, keys)
            .await?
            .into_iter()
            .map(|(keys, sum, count)| {
                (
                    keys,
                    Value::from(sum.unwrap_or(0.0)),
                    u64::try_from(count).unwrap_or_default(),
                )
            })
            .collect(),
        Agg::Decimal => fetch::<laravel::numeric::Decimal>(query, keys)
            .await?
            .into_iter()
            .map(|(keys, sum, count)| {
                let sum = sum.map_or_else(|| "0".to_owned(), |sum| sum.to_string());
                (keys, Value::String(sum), u64::try_from(count).unwrap_or_default())
            })
            .collect(),
        Agg::DecimalRows => {
            let rows = fetch_rows(query, keys).await?;
            if rows.len() > rows_cap {
                return Err(too_many_rows());
            }
            let mut sums: std::collections::BTreeMap<Vec<Option<String>>, Exact> = std::collections::BTreeMap::new();
            for (keys, value) in rows {
                let entry = sums.entry(keys).or_insert_with(|| Exact {
                    sum: crate::metric::Sum::decimal(),
                    count: 0,
                });
                if let Some(value) = value {
                    entry.sum.add(&Value::String(value.to_string()))?;
                    entry.count += 1;
                }
            }
            if sums.len() > cap {
                return Err(capped());
            }
            return Ok(sums
                .into_iter()
                .map(|(keys, exact)| {
                    let value = serde_json::to_value(exact.sum.num()).unwrap_or(Value::Null);
                    (keys, value, exact.count)
                })
                .collect());
        }
    };
    if rows.len() > cap {
        return Err(capped());
    }
    Ok(rows)
}

/// The rows of a grouped query: `keys` text key columns, then a value and a count.
async fn fetch<T: Decode + Send + 'static>(
    query: Builder,
    keys: usize,
) -> laravel::Result<Vec<(Vec<Option<String>>, Option<T>, i64)>> {
    Ok(match keys {
        1 => query
            .get::<(Option<String>, Option<T>, i64)>()
            .await?
            .into_iter()
            .map(|(a, value, count)| (vec![a], value, count))
            .collect(),
        2 => query
            .get::<(Option<String>, Option<String>, Option<T>, i64)>()
            .await?
            .into_iter()
            .map(|(a, b, value, count)| (vec![a, b], value, count))
            .collect(),
        _ => query
            .get::<(Option<String>, i64, Option<String>, Option<T>, i64)>()
            .await?
            .into_iter()
            .map(|(a, t, k, value, count)| (vec![a, Some(t.to_string()), k], value, count))
            .collect(),
    })
}

/// The ungrouped rows of a SQLite decimal sum: `keys` key columns, then the column.
async fn fetch_rows(
    query: Builder,
    keys: usize,
) -> laravel::Result<Vec<(Vec<Option<String>>, Option<laravel::numeric::Decimal>)>> {
    Ok(match keys {
        1 => query
            .get::<(Option<String>, Option<laravel::numeric::Decimal>)>()
            .await?
            .into_iter()
            .map(|(a, value)| (vec![a], value))
            .collect(),
        2 => query
            .get::<(Option<String>, Option<String>, Option<laravel::numeric::Decimal>)>()
            .await?
            .into_iter()
            .map(|(a, b, value)| (vec![a, b], value))
            .collect(),
        _ => query
            .get::<(Option<String>, i64, Option<String>, Option<laravel::numeric::Decimal>)>()
            .await?
            .into_iter()
            .map(|(a, t, k, value)| (vec![a, Some(t.to_string()), k], value))
            .collect(),
    })
}

/// How the date column `kind` is bucketed.
pub(crate) fn stored(kind: &FieldType) -> BackroomResult<Stored> {
    match kind {
        FieldType::Timestamp => Ok(Stored::Instant),
        FieldType::Date | FieldType::DateTime => Ok(Stored::Civil),
        _ => Err(BackroomError::Unsupported("buckets_at")),
    }
}

/// The select of `spec`'s key columns (`b`, and `t`, `k` when split).
pub(crate) fn bucket_keys(
    driver: Driver,
    spec: &BucketSpec,
    over: &str,
    stored: Stored,
    shifts: &[(DbValue<'static>, i64)],
    by: Option<(&str, bool)>,
    collation: Option<&str>,
) -> (Vec<Raw>, Option<Raw>) {
    let mut keys = Vec::new();
    let mut key = Sql::new();
    grouped_sql::bucket_key(&mut key, driver, spec.unit, &quote(driver, over), stored, shifts);
    keys.push(key.finish());
    let mut only_ranked = None;
    if let (Some(split), Some((by, text))) = (&spec.split, by) {
        let by_q = quote(driver, by);
        let by_exact = grouped_sql::column(driver, by, collation.filter(|_| text));
        let mut flag = Sql::new();
        flag.sql("CASE WHEN ");
        grouped_sql::ranked(&mut flag, &by_q, &by_exact, &split.keys, split.null_ranked);
        flag.sql(" THEN 1 ELSE 0 END");
        let mut value = Sql::new();
        value.sql("CASE WHEN ");
        grouped_sql::ranked(&mut value, &by_q, &by_exact, &split.keys, split.null_ranked);
        value.sql(&format!(" THEN {by_exact} END"));
        keys.push(flag.finish());
        keys.push(value.finish());
        if !split.other {
            let mut only = Sql::new();
            grouped_sql::ranked(&mut only, &by_q, &by_exact, &split.keys, split.null_ranked);
            only_ranked = Some(only.finish());
        }
    }
    (keys, only_ranked)
}

/// The group key of a split row (`t`, `k`): a ranked value, the null group, or the remainder.
pub(crate) fn split_key(flag: Option<&str>, value: Option<String>) -> GroupKey {
    match (flag, value) {
        (Some("0"), _) => GroupKey::Other,
        (_, Some(value)) => GroupKey::Value(value),
        (_, None) => GroupKey::Null,
    }
}

/// A bucket row as a [`KeyedBucket`].
pub(crate) fn keyed(keys: Vec<Option<String>>, value: Value, count: u64) -> Option<KeyedBucket> {
    let mut keys = keys.into_iter();
    let bucket = keys.next()??;
    let group = match (keys.next(), keys.next()) {
        (Some(flag), Some(value)) => Some(split_key(flag.as_deref(), value)),
        _ => None,
    };
    Some(KeyedBucket::new(bucket, group, value, count))
}

/// A group row as a [`Group`].
pub(crate) fn group(keys: Vec<Option<String>>, value: Value, count: u64) -> Group {
    let key = keys
        .into_iter()
        .next()
        .flatten()
        .map_or(GroupKey::Null, GroupKey::Value);
    Group::new(key, value, count)
}

/// `spec`'s single key column for a grouped aggregate (`by`, exact on MySQL).
pub(crate) fn group_key(driver: Driver, spec: &GroupSpec, by: &str, text: bool, collation: Option<&str>) -> Raw {
    let mut sql = Sql::new();
    let _ = spec;
    sql.sql(&grouped_sql::column(driver, by, collation.filter(|_| text)));
    sql.finish()
}

pub(crate) fn groups_capped(column: &str) -> impl Fn() -> BackroomError + '_ {
    move || too_many_groups(column)
}

/// One summary cell of a list: its operation and the column (of `kind`) it reads.
pub(crate) struct SummaryCell<'a> {
    pub(crate) op: crate::list_shape::SummaryOp,
    pub(crate) column: &'a str,
    pub(crate) kind: &'a FieldType,
}

/// Where a cell's value comes from in the summary row.
enum Slot {
    /// `COUNT(c)` at this column.
    Count(usize),
    /// `SUM(c)` at this column.
    Sum(usize),
    /// `SUM(c)` and `COUNT(c)` at these columns.
    Avg(usize, usize),
    /// `MIN(c)` or `MAX(c)` at this column.
    Extreme(usize),
    /// The exact sum of a SQLite decimal column, added in Rust from the row read (its index
    /// there), as a sum or an average.
    Rows(usize, bool),
}

pub(crate) fn raw_sql(text: &str) -> Raw {
    let mut sql = Sql::new();
    sql.sql(text);
    sql.finish()
}

/// A number cell as its column's kind: an integer, a float, or a decimal's digits.
fn as_kind(kind: &FieldType, cell: &crate::list_shape::summaries::Cell) -> Option<Value> {
    match kind {
        // A sum past `i64` comes back as a decimal (PostgreSQL's `numeric`, MySQL's `DECIMAL`):
        // its digits, rather than no value.
        FieldType::Integer => cell
            .int()
            .map(Value::from)
            .or_else(|| cell.decimal().map(Value::String)),
        FieldType::Float => cell.float().map(Value::from),
        _ => cell.decimal().map(Value::String),
    }
}

/// The summary rows of `cells` over `base` (the list's rows), keyed by `key` when grouped:
/// one query, plus one row read on SQLite when a decimal sum or average is among the cells. More
/// than the group cap's groups, or the row cap's rows on the SQLite path, is an error.
pub(crate) async fn summarize<M: laravel::model::Model>(
    base: Builder<M>,
    key: Option<[Raw; 2]>,
    driver: Driver,
    cells: &[SummaryCell<'_>],
    capped: impl Fn() -> BackroomError,
) -> BackroomResult<Vec<crate::list_shape::SummaryRow>> {
    use crate::list_shape::SummaryOp;
    use crate::list_shape::summaries::{Cell, Cells, DecimalCells, SummaryRow};

    let (groups_cap, rows_cap) = caps();
    let keyed = key.is_some();
    // A key is a SQL expression with bound values, so the row read gets its own copy.
    let mut selects: Vec<Raw> = vec![raw_sql("COUNT(*)")];
    let mut decimals: Vec<&str> = Vec::new();
    let mut slots = Vec::with_capacity(cells.len());
    for cell in cells {
        let quoted = quote(driver, cell.column);
        let sqlite_decimal = driver == Driver::Sqlite && matches!(cell.kind, FieldType::Decimal);
        let slot = match cell.op {
            SummaryOp::Count => {
                selects.push(raw_sql(&format!("COUNT({quoted})")));
                Slot::Count(selects.len() - 1)
            }
            SummaryOp::Sum | SummaryOp::Avg if sqlite_decimal => {
                let at = match decimals.iter().position(|column| *column == cell.column) {
                    Some(at) => at,
                    None => {
                        decimals.push(cell.column);
                        decimals.len() - 1
                    }
                };
                Slot::Rows(at, cell.op == SummaryOp::Avg)
            }
            SummaryOp::Sum => {
                selects.push(raw_sql(&format!("SUM({quoted})")));
                Slot::Sum(selects.len() - 1)
            }
            SummaryOp::Avg => {
                selects.push(raw_sql(&format!("SUM({quoted})")));
                selects.push(raw_sql(&format!("COUNT({quoted})")));
                Slot::Avg(selects.len() - 2, selects.len() - 1)
            }
            SummaryOp::Min | SummaryOp::Max => {
                let function = if cell.op == SummaryOp::Min { "MIN" } else { "MAX" };
                selects.push(raw_sql(&format!("{function}({quoted})")));
                Slot::Extreme(selects.len() - 1)
            }
        };
        slots.push(slot);
    }
    // The aggregate query: the key (a constant for the footer row, so both shapes decode alike),
    // the row count, then the cells.
    let (key, key_again) = match key {
        Some([key, again]) => (Some(key), Some(again)),
        None => (None, None),
    };
    let mut query = base.clone().select_column(key.unwrap_or_else(|| raw_sql("1")));
    for (index, select) in selects.into_iter().enumerate() {
        query = query.add_select([select.alias(format!("summary_v{index}"))]);
    }
    if keyed {
        query = query.group_by([raw_sql("1")]);
    }
    let limit = u64::try_from(groups_cap).unwrap_or(u64::MAX).saturating_add(1);
    let rows: Vec<Cells<true>> = query.limit(limit).get().await.map_err(crate::model_store::sum_error)?;
    if rows.len() > groups_cap {
        return Err(capped());
    }
    // The SQLite decimal row read, added exactly in Rust.
    let mut exact: std::collections::BTreeMap<Option<String>, Vec<Exact>> = std::collections::BTreeMap::new();
    if !decimals.is_empty() {
        let mut read = base.select_column(key_again.unwrap_or_else(|| raw_sql("1")));
        for column in &decimals {
            read = read.add_select([raw_sql(&quote(driver, column))]);
        }
        let limit = u64::try_from(rows_cap).unwrap_or(u64::MAX).saturating_add(1);
        let found: Vec<DecimalCells<true>> = read.limit(limit).get().await?;
        if found.len() > rows_cap {
            return Err(too_many_rows());
        }
        for row in found {
            let key = if keyed { row.key } else { None };
            let sums = exact.entry(key).or_insert_with(|| {
                decimals
                    .iter()
                    .map(|_| Exact {
                        sum: crate::metric::Sum::decimal(),
                        count: 0,
                    })
                    .collect()
            });
            for (sum, value) in sums.iter_mut().zip(row.cells) {
                if let Some(value) = value {
                    sum.sum.add(&Value::String(value.to_string()))?;
                    sum.count += 1;
                }
            }
        }
    }
    let mut summaries = Vec::with_capacity(rows.len());
    for row in rows {
        let key = if keyed { row.key } else { None };
        let count = row.cells.first().and_then(Cell::int).unwrap_or(0);
        let at = |index: usize| row.cells.get(index).cloned().unwrap_or(Cell::Null);
        let values = cells
            .iter()
            .zip(&slots)
            .map(|(cell, slot)| match slot {
                Slot::Count(index) => Some(Value::from(at(*index).int().unwrap_or(0))),
                Slot::Sum(index) => match at(*index) {
                    Cell::Null => Some(match cell.kind {
                        FieldType::Integer => Value::from(0),
                        FieldType::Float => Value::from(0.0),
                        _ => Value::String("0".to_owned()),
                    }),
                    sum => as_kind(cell.kind, &sum),
                },
                Slot::Avg(sum, values) => {
                    let values = at(*values).int().unwrap_or(0);
                    #[expect(clippy::cast_precision_loss, reason = "an average is a float")]
                    let average = at(*sum).float().map(|sum| sum / values as f64);
                    average.filter(|_| values > 0).map(Value::from)
                }
                Slot::Extreme(index) => as_kind(cell.kind, &at(*index)),
                Slot::Rows(index, average) => {
                    let found = exact.get(&key).and_then(|sums| sums.get(*index));
                    let (sum, values) = found.map_or_else(
                        || (crate::metric::Sum::decimal().num(), 0),
                        |found| (found.sum.num(), found.count),
                    );
                    if *average {
                        #[expect(clippy::cast_precision_loss, reason = "an average is a float")]
                        let average = (values > 0).then(|| sum.as_f64() / values as f64);
                        average.map(Value::from)
                    } else {
                        serde_json::to_value(sum).ok()
                    }
                }
            })
            .collect();
        let key = match key {
            Some(key) => GroupKey::Value(key),
            None => GroupKey::Null,
        };
        summaries.push(SummaryRow::new(key, u64::try_from(count).unwrap_or_default(), values));
    }
    Ok(summaries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list_shape::summaries::Cell;

    #[test]
    fn an_integer_sum_past_i64_keeps_its_digits() {
        let past: laravel::numeric::Decimal = "9223372036854775808".parse().unwrap();
        assert_eq!(
            as_kind(&FieldType::Integer, &Cell::Decimal(past)),
            Some(Value::String("9223372036854775808".into()))
        );
        assert_eq!(
            crate::data::Num::from_json(&Value::String("9223372036854775808".into())),
            Some(crate::data::Num::Decimal("9223372036854775808".into()))
        );
        assert_eq!(
            as_kind(&FieldType::Integer, &Cell::Decimal("12.00".parse().unwrap())),
            Some(Value::from(12))
        );
        assert_eq!(as_kind(&FieldType::Integer, &Cell::Null), None);
    }
}
