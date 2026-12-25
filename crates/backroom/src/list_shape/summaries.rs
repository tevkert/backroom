//! Column summaries and group counts: one aggregate query over a list's rows, as the footer row
//! or one row per group.

use std::collections::BTreeMap;

use laravel::db::{Decode, FromRow, Row};
use laravel::numeric::Decimal;
use serde::Serialize;
use serde_json::Value;

use super::SummaryOp;
use crate::context::{Actor, AdminContext};
use crate::data::Num;
use crate::resource::{BucketUnit, ErasedResource, GroupKey, ListMembership};
use crate::security::can_read_field;

/// One summary query, built only by backroom: the cells over a list's rows (`membership`), as
/// the footer row (`by: None`) or one row per group.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SummarySpec {
    /// Each cell's operation and column.
    pub cells: Vec<(SummaryOp, String)>,
    /// The grouping, or `None` for the footer row.
    pub by: Option<SummaryBy>,
    /// The list's rows. Opaque outside backroom, so only backroom's own store can summarize.
    pub membership: ListMembership,
}

/// How a summary query groups its rows. The kernel narrows the membership to the groups it
/// asks for, so a store only keys each row.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SummaryBy {
    /// By a column's stored value (exact on MySQL's case-insensitive collations).
    Column {
        /// The column.
        column: String,
    },
    /// By a date column's bucket on the panel's clock (`YYYY-MM-DD` of the bucket's first day).
    Bucket {
        /// The date column.
        column: String,
        /// The grain.
        unit: BucketUnit,
        /// The UTC offset (seconds) of each segment of the rows' span, by the instant it starts:
        /// one entry for a date or civil date-time column (0).
        shifts: Vec<(jiff::Timestamp, i32)>,
    },
}

/// One row of [`ResourceStore::summarize_matching`](crate::ResourceStore::summarize_matching).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SummaryRow {
    /// The group (`GroupKey::Value` of the footer row is never read).
    pub key: GroupKey,
    /// The rows.
    pub count: u64,
    /// Each cell's value, in the spec's order: a sum keeps its column's kind (a decimal as its
    /// digits), an average is a float, a count an integer, a smallest or largest value its
    /// column's kind; `None` over no values (a sum is `0` then).
    pub values: Vec<Option<Value>>,
}

impl SummaryRow {
    /// A row of `count` rows and `values`.
    pub const fn new(key: GroupKey, count: u64, values: Vec<Option<Value>>) -> Self {
        Self { key, count, values }
    }
}

/// One column summary on the wire.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct SummaryValue {
    /// The operation.
    pub op: SummaryOp,
    /// The value: a sum or a smallest or largest value in its column's kind (a decimal as its
    /// digits), an average as a float, a count as an integer; `null` over no values.
    pub value: Option<Num>,
}

/// The summaries `actor` reads on `res`'s list: each summarized field it reads, and only the
/// named ones under `fields=`.
pub(crate) fn cells(res: &dyn ErasedResource, actor: &Actor, fields: Option<&[String]>) -> Vec<(SummaryOp, String)> {
    res.fields()
        .iter()
        .filter(|field| can_read_field(actor, field))
        .filter(|field| fields.is_none_or(|fields| fields.contains(&field.name)))
        .filter_map(|field| Some((field.summary?, field.name.clone())))
        .collect()
}

/// A summary row's values by field.
pub(crate) fn values(cells: &[(SummaryOp, String)], values: &[Option<Value>]) -> BTreeMap<String, SummaryValue> {
    cells
        .iter()
        .zip(values)
        .map(|((op, name), value)| {
            (
                name.clone(),
                SummaryValue {
                    op: *op,
                    value: value.as_ref().and_then(Num::from_json),
                },
            )
        })
        .collect()
}

/// The footer row of a list: `cells` over every row of `membership`. Empty when there is
/// nothing to summarize; a store error or a row cap is logged and answers empty, as a capped
/// total does.
pub(crate) async fn footer(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    membership: ListMembership,
    cells: Vec<(SummaryOp, String)>,
) -> BTreeMap<String, SummaryValue> {
    if cells.is_empty() {
        return BTreeMap::new();
    }
    let spec = SummarySpec {
        cells: cells.clone(),
        by: None,
        membership,
    };
    match res.store().summarize_matching(ctx, spec).await {
        Ok(rows) => rows.first().map(|row| values(&cells, &row.values)).unwrap_or_default(),
        Err(error) => {
            tracing::warn!(resource = res.slug(), error = %error, "backroom: a list's column summaries couldn't be computed");
            BTreeMap::new()
        }
    }
}

/// A number column of a summary row, as whichever type the driver returns it in (MySQL sums
/// integers as decimals, SQLite answers integers or reals by value).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cell {
    Null,
    Int(i64),
    Decimal(Decimal),
    Float(f64),
}

impl Cell {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        if let Ok(value) = Option::<i64>::decode(row, index) {
            return Ok(value.map_or(Self::Null, Self::Int));
        }
        if let Ok(value) = Option::<Decimal>::decode(row, index) {
            return Ok(value.map_or(Self::Null, Self::Decimal));
        }
        if let Ok(value) = Option::<f64>::decode(row, index) {
            return Ok(value.map_or(Self::Null, Self::Float));
        }
        // A number stored as text (SQLite keeps a decimal that doesn't fit a real as text).
        let text = Option::<String>::decode(row, index)?;
        Ok(match text {
            None => Self::Null,
            Some(text) => Self::Decimal(
                text.parse()
                    .map_err(|_| laravel::Error::msg(format!("`{text}` isn't a number")))?,
            ),
        })
    }

    /// The value as an integer (a whole decimal or float included).
    pub(crate) fn int(&self) -> Option<i64> {
        match self {
            Self::Null => None,
            Self::Int(value) => Some(*value),
            // Normalized first: PostgreSQL and MySQL answer a whole decimal with its column's
            // scale (`12.00`).
            Self::Decimal(value) => value.normalized().to_string().parse().ok(),
            #[expect(clippy::cast_possible_truncation, reason = "a whole float in range")]
            Self::Float(value) if value.fract() == 0.0 && value.abs() < 9.0e15 => Some(*value as i64),
            Self::Float(_) => None,
        }
    }

    /// The value as a float.
    pub(crate) fn float(&self) -> Option<f64> {
        match self {
            Self::Null => None,
            #[expect(clippy::cast_precision_loss, reason = "a float column's value")]
            Self::Int(value) => Some(*value as f64),
            Self::Decimal(value) => value.to_string().parse().ok(),
            Self::Float(value) => Some(*value),
        }
    }

    /// The value as decimal digits.
    pub(crate) fn decimal(&self) -> Option<String> {
        match self {
            Self::Null => None,
            Self::Int(value) => Some(value.to_string()),
            Self::Decimal(value) => Some(value.normalized().to_string()),
            Self::Float(value) => format!("{value:.14e}")
                .parse::<Decimal>()
                .ok()
                .map(|value| value.normalized().to_string()),
        }
    }
}

/// A key column decoded as text, whatever its type (an integer key, a bool, a UUID).
fn key(row: &Row, index: usize) -> laravel::Result<Option<String>> {
    if let Ok(value) = Option::<String>::decode(row, index) {
        return Ok(value);
    }
    if let Ok(value) = Option::<i64>::decode(row, index) {
        return Ok(value.map(|value| value.to_string()));
    }
    if let Ok(value) = Option::<bool>::decode(row, index) {
        return Ok(value.map(|value| value.to_string()));
    }
    if let Ok(value) = Option::<uuid::Uuid>::decode(row, index) {
        return Ok(value.map(|value| value.to_string()));
    }
    Ok(Option::<Decimal>::decode(row, index)?.map(|value| value.to_string()))
}

/// A summary row of N cells of mixed number types, after `KEYED` key columns (0 or 1).
pub(crate) struct Cells<const KEYED: bool> {
    pub(crate) key: Option<String>,
    pub(crate) cells: Vec<Cell>,
}

impl<const KEYED: bool> FromRow for Cells<KEYED> {
    fn from_row(row: &Row) -> laravel::Result<Self> {
        let start = usize::from(KEYED);
        let key = if KEYED { key(row, 0)? } else { None };
        let cells = (start..row.len())
            .map(|index| Cell::decode(row, index))
            .collect::<laravel::Result<_>>()?;
        Ok(Self { key, cells })
    }
}

/// The key and the decimal columns of one row (the SQLite path that adds decimals in Rust).
pub(crate) struct DecimalCells<const KEYED: bool> {
    pub(crate) key: Option<String>,
    pub(crate) cells: Vec<Option<Decimal>>,
}

impl<const KEYED: bool> FromRow for DecimalCells<KEYED> {
    fn from_row(row: &Row) -> laravel::Result<Self> {
        let start = usize::from(KEYED);
        let key = if KEYED { key(row, 0)? } else { None };
        let cells = (start..row.len())
            .map(|index| Option::<Decimal>::decode(row, index))
            .collect::<laravel::Result<_>>()?;
        Ok(Self { key, cells })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_convert_to_the_column_kind() {
        let half: Decimal = "2.50".parse().unwrap();
        assert_eq!(Cell::Decimal(half.clone()).decimal().as_deref(), Some("2.5"));
        assert_eq!(Cell::Decimal("12".parse().unwrap()).int(), Some(12));
        assert_eq!(Cell::Decimal(half).int(), None);
        assert_eq!(Cell::Float(0.1 + 0.2).decimal().as_deref(), Some("0.3"));
        assert_eq!(Cell::Int(3).float(), Some(3.0));
        assert_eq!(Cell::Null.int(), None);
        // A whole decimal at its column's scale is still whole.
        assert_eq!(Cell::Decimal("12.00".parse().unwrap()).int(), Some(12));
        assert_eq!(Cell::Decimal("-3.000".parse().unwrap()).int(), Some(-3));
        assert_eq!(Cell::Decimal("12.01".parse().unwrap()).int(), None);
    }
}
