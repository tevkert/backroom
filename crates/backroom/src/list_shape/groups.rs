//! Grouping a list page: the `group_by` request and its gate, each row's group key, the runs of
//! equal keys, and each group's count and summaries over the whole list.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use super::summaries::{SummaryBy, SummarySpec, SummaryValue};
use super::{GroupUnit, dated};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::resource::{ErasedResource, GroupKey, ListMembership};
use crate::schema::{FieldDef, FieldType};
use crate::security::{FilterExpr, FilterValue, can_read_field};

/// A `group_by` request: the field, and a date field's unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupRequest {
    pub(crate) field: String,
    pub(crate) unit: Option<GroupUnit>,
}

/// `field` or `field:unit`, `None` for an empty value; `Err` for any other spelling.
pub(crate) fn parse(text: &str) -> Result<Option<GroupRequest>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (field, unit) = match text.split_once(':') {
        Some((field, unit)) => (field, Some(GroupUnit::parse(unit).ok_or(())?)),
        None => (text, None),
    };
    let plain = !field.is_empty()
        && field
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    if !plain {
        return Err(());
    }
    Ok(Some(GroupRequest {
        field: field.to_owned(),
        unit,
    }))
}

/// The grouping `text` asks of `res`'s list, as `actor` may use it: `422` for a spelling that
/// isn't `field[:unit]` or a unit that doesn't fit the field, and one `403` for every field the
/// list can't be grouped by (undeclared, unknown, unreadable or unfilterable alike).
pub(crate) fn gate(
    res: &dyn ErasedResource,
    actor: &Actor,
    text: Option<&str>,
) -> BackroomResult<Option<GroupRequest>> {
    let Some(text) = text else { return Ok(None) };
    let asked = parse(text).map_err(|()| BackroomError::invalid_field("group_by", msg!("list.group_by_syntax")))?;
    let Some(asked) = asked else { return Ok(None) };
    let field = res
        .field(&asked.field)
        .filter(|field| res.list_shape().groups_by(&field.name) && field.filterable && can_read_field(actor, field))
        .ok_or_else(|| BackroomError::Forbidden(msg!("refusal.group_by", name = asked.field)))?;
    if dated(field) && asked.unit.is_none() {
        return Err(BackroomError::invalid_field(
            "group_by",
            msg!("list.group_by_unit", name = asked.field),
        ));
    }
    if !dated(field) && asked.unit.is_some() {
        return Err(BackroomError::invalid_field(
            "group_by",
            msg!("list.group_by_no_unit", name = asked.field),
        ));
    }
    Ok(Some(asked))
}

/// The groupings `actor` may ask of `res`'s list, as the manifest offers them.
pub(crate) fn options(res: &dyn ErasedResource, actor: &Actor) -> Vec<GroupOption> {
    res.list_shape()
        .group_by
        .iter()
        .filter_map(|name| res.field(name))
        .filter(|field| field.filterable && can_read_field(actor, field))
        .map(|field| GroupOption {
            field: field.name.clone(),
            units: if dated(field) {
                GroupUnit::ALL.to_vec()
            } else {
                Vec::new()
            },
        })
        .collect()
}

/// One grouping a list offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct GroupOption {
    /// The field.
    pub field: String,
    /// A date field's units; empty for any other field.
    pub units: Vec<GroupUnit>,
}

/// A group's key on the wire: the enum's stored value, the bool, the belongs-to key, or a date
/// bucket's first day (`YYYY-MM-DD`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[non_exhaustive]
pub enum GroupValue {
    /// A bool.
    Bool(bool),
    /// An integer key.
    Int(i64),
    /// A string value or key, or a date bucket's first day.
    Text(String),
}

/// A grouped page's groups.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ListGroups {
    /// The field grouped by.
    pub by: String,
    /// A date field's unit.
    pub unit: Option<GroupUnit>,
    /// Whether the groups run from the largest key.
    pub descending: bool,
    /// The page's runs of rows with the same key, in order.
    pub items: Vec<ListGroup>,
}

/// One run of a grouped page.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ListGroup {
    /// The key; `null` for the rows without a value.
    pub key: Option<GroupValue>,
    /// The run's first row, as an index into the page's `data`.
    pub from: u32,
    /// How many of the page's rows the run holds.
    pub len: u32,
    /// The group's rows over the whole list; `null` when the list's total isn't exact or the
    /// count failed.
    pub count: Option<u64>,
    /// The group's column summaries over the whole list, by field.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub summaries: BTreeMap<String, SummaryValue>,
}

/// The day a date value falls on, on the panel's clock `tz` for an instant.
fn day_of(kind: &FieldType, value: &Value, tz: &jiff::tz::TimeZone) -> Option<jiff::civil::Date> {
    let text = value.as_str()?;
    match kind {
        FieldType::Date => text.get(..10)?.parse().ok(),
        FieldType::DateTime => text
            .parse::<jiff::civil::DateTime>()
            .ok()
            .map(|at| at.date())
            .or_else(|| text.get(..10)?.parse().ok()),
        FieldType::Timestamp => text.parse::<jiff::Timestamp>().ok().map(|at| tz.to_datetime(at).date()),
        _ => None,
    }
}

/// The first day of the bucket after the one starting on `day`.
fn bucket_end(unit: GroupUnit, day: jiff::civil::Date) -> jiff::civil::Date {
    use jiff::ToSpan;
    let next = match unit {
        GroupUnit::Day => day.checked_add(1.day()),
        GroupUnit::Week => day.checked_add(7.days()),
        GroupUnit::Month => day.first_of_month().checked_add(1.month()),
    };
    next.unwrap_or(day)
}

/// `row`'s group key by `field` (a date's bucket by `unit`, on the clock `tz`); `None` for an
/// empty value.
pub(crate) fn key_of(
    field: &FieldDef,
    unit: Option<GroupUnit>,
    row: &Value,
    tz: &jiff::tz::TimeZone,
) -> Option<GroupValue> {
    let value = row.get(&field.name).filter(|value| !value.is_null())?;
    if dated(field) {
        let day = day_of(&field.kind, value, tz)?;
        let bucket = crate::metric::bucket_of(unit.unwrap_or(GroupUnit::Day).bucketing(), day);
        return Some(GroupValue::Text(bucket.to_string()));
    }
    match (&field.kind, value) {
        (FieldType::Bool, Value::Bool(flag)) => Some(GroupValue::Bool(*flag)),
        (FieldType::Bool, Value::Number(number)) => Some(GroupValue::Bool(number.as_i64() != Some(0))),
        (_, Value::Number(number)) => match number.as_i64() {
            Some(int) => Some(GroupValue::Int(int)),
            None => Some(GroupValue::Text(number.to_string())),
        },
        (_, Value::String(text)) => Some(GroupValue::Text(text.clone())),
        (_, Value::Bool(flag)) => Some(GroupValue::Bool(*flag)),
        _ => None,
    }
}

/// One run of equal keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) key: Option<GroupValue>,
    pub(crate) from: u32,
    pub(crate) len: u32,
}

/// The runs of consecutive equal keys.
pub(crate) fn runs(keys: &[Option<GroupValue>]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (index, key) in keys.iter().enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        match runs.last_mut() {
            Some(run) if run.key == *key => run.len += 1,
            _ => runs.push(Run {
                key: key.clone(),
                from: index,
                len: 1,
            }),
        }
    }
    runs
}

/// A key as the store's group query spells it back: a bool as `true` / `false`, a number as its
/// digits.
fn spelled(key: &GroupValue) -> String {
    match key {
        GroupValue::Bool(flag) => flag.to_string(),
        GroupValue::Int(int) => int.to_string(),
        GroupValue::Text(text) => text.clone(),
    }
}

/// A store key read back for a column of `kind` (drivers spell bools as `1`, `t` or `true`).
fn read_back(kind: &FieldType, key: &str) -> String {
    match (kind, key) {
        (FieldType::Bool, "1" | "t" | "true" | "TRUE") => "true".to_owned(),
        (FieldType::Bool, "0" | "f" | "false" | "FALSE") => "false".to_owned(),
        // A date bucket key from a driver that adds a time.
        (FieldType::Date | FieldType::DateTime | FieldType::Timestamp, key) => key.get(..10).unwrap_or(key).to_owned(),
        _ => key.to_owned(),
    }
}

fn filter_value(key: &GroupValue) -> FilterValue {
    match key {
        GroupValue::Bool(flag) => FilterValue::Bool(*flag),
        GroupValue::Int(int) => FilterValue::Int(*int),
        GroupValue::Text(text) => FilterValue::Str(text.clone()),
    }
}

/// The rows of the page's groups (`keys`), and how the group query keys them.
fn group_query(
    res: &dyn ErasedResource,
    field: &FieldDef,
    unit: Option<GroupUnit>,
    keys: &[Option<GroupValue>],
    tz: &jiff::tz::TimeZone,
) -> Option<(FilterExpr, SummaryBy)> {
    let column = field.name.clone();
    let mut present: Vec<&GroupValue> = keys.iter().flatten().collect();
    present.sort_by_key(|key| spelled(key));
    present.dedup();
    let empty = keys.iter().any(Option::is_none);
    let null = FilterExpr::IsNull {
        col: column.clone(),
        is_null: true,
    };
    let either = |filter: Option<FilterExpr>| match (filter, empty) {
        (Some(filter), true) => FilterExpr::Or(vec![filter, null.clone()]),
        (Some(filter), false) => filter,
        (None, _) => null.clone(),
    };
    if dated(field) {
        let unit = unit?;
        let days: Vec<jiff::civil::Date> = present
            .iter()
            .filter_map(|key| match key {
                GroupValue::Text(text) => text.parse().ok(),
                _ => None,
            })
            .collect();
        let range = days.iter().min().zip(days.iter().max());
        let filter = range
            .map(|(first, last)| crate::metric::period_filter(res, &column, (*first, bucket_end(unit, *last)), tz));
        let shifts = match (range, &field.kind) {
            (Some((first, last)), FieldType::Timestamp) => crate::metric::shifts(
                tz,
                crate::metric::day_start(*first, tz),
                crate::metric::day_start(bucket_end(unit, *last), tz),
            ),
            (Some((first, _)), _) => vec![(crate::metric::day_start(*first, tz), 0)],
            (None, _) => vec![(jiff::Timestamp::UNIX_EPOCH, 0)],
        };
        return Some((
            either(filter),
            SummaryBy::Bucket {
                column,
                unit: unit.bucket_unit(),
                shifts,
            },
        ));
    }
    let filter = (!present.is_empty()).then(|| FilterExpr::In {
        col: column.clone(),
        vals: present.iter().map(|key| filter_value(key)).collect(),
    });
    Some((either(filter), SummaryBy::Column { column }))
}

/// The page's groups: its runs, and, when `exact` (the list's total is exact), each group's
/// count and summaries over the whole list in one query. A failed group query leaves every count
/// `null` and is logged; it never fails the list.
#[expect(clippy::too_many_arguments, reason = "the page's grouping, spelled out")]
pub(crate) async fn page_groups(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    asked: &GroupRequest,
    descending: bool,
    rows: &[Value],
    membership: Option<&ListMembership>,
    exact: bool,
    cells: Vec<(super::SummaryOp, String)>,
    hid_keys: bool,
) -> ListGroups {
    let tz = ctx.timezone();
    let field = res.field(&asked.field);
    let keys: Vec<Option<GroupValue>> = match field {
        Some(field) => rows.iter().map(|row| key_of(field, asked.unit, row, tz)).collect(),
        None => vec![None; rows.len()],
    };
    let mut items: Vec<ListGroup> = runs(&keys)
        .into_iter()
        .map(|run| ListGroup {
            key: run.key,
            from: run.from,
            len: run.len,
            count: None,
            summaries: BTreeMap::new(),
        })
        .collect();
    if let (Some(field), Some(membership), true, false) = (field, membership, exact, rows.is_empty())
        && let Some((narrowing, by)) = group_query(res, field, asked.unit, &keys, tz)
    {
        let spec = SummarySpec {
            cells: cells.clone(),
            by: Some(by),
            membership: membership.narrowed(Some(narrowing)),
        };
        match res.store().summarize_matching(ctx, spec).await {
            Ok(found) => {
                let found: BTreeMap<Option<String>, super::summaries::SummaryRow> = found
                    .into_iter()
                    .filter_map(|row| match &row.key {
                        GroupKey::Value(key) => Some((Some(read_back(&field.kind, key.as_str())), row)),
                        GroupKey::Null => Some((None, row)),
                        _ => None,
                    })
                    .collect();
                for item in &mut items {
                    // Rows whose key the tenancy guard hid read as empty here, but the store
                    // counted them under their key: the empty group's numbers would be wrong.
                    if hid_keys && item.key.is_none() {
                        continue;
                    }
                    let spelled = item.key.as_ref().map(spelled);
                    match found.get(&spelled) {
                        Some(row) => {
                            item.count = Some(row.count);
                            item.summaries = super::summaries::values(&cells, &row.values);
                        }
                        // The page holds the group, so the list does: a group the query missed
                        // (a key the driver spells otherwise) answers no count rather than 0.
                        None => item.count = None,
                    }
                }
            }
            Err(error) => {
                tracing::warn!(resource = res.slug(), error = %error, "backroom: a list page's group counts couldn't be computed");
            }
        }
    }
    ListGroups {
        by: asked.field.clone(),
        unit: asked.unit,
        descending,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_parses_a_field_and_a_unit() {
        assert_eq!(parse(""), Ok(None));
        assert_eq!(
            parse("placed_on:month"),
            Ok(Some(GroupRequest {
                field: "placed_on".into(),
                unit: Some(GroupUnit::Month)
            }))
        );
        assert_eq!(parse("status:year"), Err(()));
        assert_eq!(parse(":day"), Err(()));
        assert_eq!(parse("a b"), Err(()));
    }

    #[test]
    fn runs_split_on_each_key_change() {
        let a = Some(GroupValue::Text("a".into()));
        let b = Some(GroupValue::Text("A".into()));
        let found = runs(&[a.clone(), a.clone(), b, a, None]);
        let lengths: Vec<(u32, u32)> = found.iter().map(|run| (run.from, run.len)).collect();
        assert_eq!(lengths, vec![(0, 2), (2, 1), (3, 1), (4, 1)]);
    }

    #[test]
    fn instants_bucket_on_the_panel_clock() {
        let field = FieldDef::new("placed_at", FieldType::Timestamp);
        let tz = jiff::tz::TimeZone::get("Europe/Helsinki").unwrap();
        let row = serde_json::json!({"placed_at": "2026-11-30T22:30:00Z"});
        // 00:30 on 1 December in Helsinki: December's bucket, not November's.
        assert_eq!(
            key_of(&field, Some(GroupUnit::Month), &row, &tz),
            Some(GroupValue::Text("2026-12-01".into()))
        );
        // 2026-12-10 is a Thursday: its week starts on Monday the 7th.
        let row = serde_json::json!({"placed_at": "2026-12-10T08:00:00Z"});
        assert_eq!(
            key_of(&field, Some(GroupUnit::Week), &row, &tz),
            Some(GroupValue::Text("2026-12-07".into()))
        );
    }
}
