//! What an Explore request asks for, and its syntax checks: none of them looks at a field, so a
//! refusal here tells the caller nothing about the resource.

use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;

use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::metric::{Bucketing, Range};

/// The most `by` items.
pub(crate) const MAX_BY: usize = 2;
/// The largest `top`.
pub(crate) const MAX_TOP: u8 = 20;

/// One aggregate over at most two dimensions. The list's own parameters travel beside it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExploreSpec {
    /// What is computed.
    #[serde(deserialize_with = "measure")]
    pub(crate) measure: Measure,
    /// What it is grouped by: a date (with its unit) and one other field, at most.
    #[serde(default, deserialize_with = "dimensions")]
    pub(crate) by: Vec<Dimension>,
    /// The date field a range applies to (the date dimension when there is one).
    #[serde(default)]
    pub(crate) over: Option<String>,
    /// The period (`30d` with a date, `all` otherwise, when not given).
    #[serde(default, deserialize_with = "range")]
    pub(crate) range: Option<Range>,
    /// How many groups of a text field show (or an enum's largest groups, with "Other").
    #[serde(default, deserialize_with = "top")]
    pub(crate) top: Option<u8>,
}

/// The aggregate and its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Measure {
    Count,
    Sum(String),
    Avg(String),
    CountDistinct(String),
    Min(String),
    Max(String),
}

impl Measure {
    /// The measured field (`None` for a count).
    pub(crate) fn field(&self) -> Option<&str> {
        match self {
            Self::Count => None,
            Self::Sum(field) | Self::Avg(field) | Self::CountDistinct(field) | Self::Min(field) | Self::Max(field) => {
                Some(field)
            }
        }
    }

    /// The store's operation.
    pub(crate) const fn op(&self) -> crate::resource::AggregateOp {
        use crate::resource::AggregateOp;
        match self {
            Self::Count => AggregateOp::Count,
            Self::Sum(_) => AggregateOp::Sum,
            Self::Avg(_) => AggregateOp::Avg,
            Self::CountDistinct(_) => AggregateOp::CountDistinct,
            Self::Min(_) => AggregateOp::Min,
            Self::Max(_) => AggregateOp::Max,
        }
    }

    /// The operation's wire prefix.
    pub(crate) const fn prefix(&self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Sum(_) => "sum",
            Self::Avg(_) => "avg",
            Self::CountDistinct(_) => "count_distinct",
            Self::Min(_) => "min",
            Self::Max(_) => "max",
        }
    }
}

impl FromStr for Measure {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        if text == "count" {
            return Ok(Self::Count);
        }
        let (op, field) = text.split_once(':').ok_or(())?;
        if !plain_name(field) {
            return Err(());
        }
        let field = field.to_owned();
        Ok(match op {
            "sum" => Self::Sum(field),
            "avg" => Self::Avg(field),
            "count_distinct" => Self::CountDistinct(field),
            "min" => Self::Min(field),
            "max" => Self::Max(field),
            _ => return Err(()),
        })
    }
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.field() {
            None => f.write_str("count"),
            Some(field) => write!(f, "{}:{field}", self.prefix()),
        }
    }
}

/// One `by` item. A bare field is only known to be a date once it passes the gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Dimension {
    Field(String),
    Date { field: String, unit: Option<Bucketing> },
}

impl Dimension {
    /// The field grouped by.
    pub(crate) fn field(&self) -> &str {
        match self {
            Self::Field(field) | Self::Date { field, .. } => field,
        }
    }
}

impl FromStr for Dimension {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        match text.split_once(':') {
            None if plain_name(text) => Ok(Self::Field(text.to_owned())),
            Some((field, unit)) if plain_name(field) => Ok(Self::Date {
                field: field.to_owned(),
                unit: Some(unit_of(unit).ok_or(())?),
            }),
            _ => Err(()),
        }
    }
}

impl fmt::Display for Dimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Field(field) | Self::Date { field, unit: None } => f.write_str(field),
            Self::Date {
                field,
                unit: Some(unit),
            } => write!(f, "{field}:{}", unit_name(*unit)),
        }
    }
}

/// A unit's wire name.
pub(crate) const fn unit_name(unit: Bucketing) -> &'static str {
    match unit {
        Bucketing::Hourly => "hour",
        Bucketing::Weekly => "week",
        Bucketing::Monthly => "month",
        Bucketing::Daily => "day",
    }
}

/// A unit from its wire name.
pub(crate) fn unit_of(text: &str) -> Option<Bucketing> {
    match text {
        "hour" => Some(Bucketing::Hourly),
        "day" => Some(Bucketing::Daily),
        "week" => Some(Bucketing::Weekly),
        "month" => Some(Bucketing::Monthly),
        _ => None,
    }
}

/// A field name as a caller writes it: no separator and nothing empty. Whether it names a field
/// is the gate's question.
fn plain_name(text: &str) -> bool {
    !text.is_empty() && text.len() <= 128 && !text.contains(':') && !text.chars().any(char::is_whitespace)
}

/// The spec keys a surface takes.
pub(crate) const SPEC_KEYS: [&str; 5] = ["measure", "by", "over", "range", "top"];

fn bad_measure() -> BackroomError {
    BackroomError::invalid_field("measure", msg!("explore.measure_shape"))
}

fn bad_by() -> BackroomError {
    BackroomError::invalid_field("by", msg!("explore.by_shape"))
}

fn too_many_by() -> BackroomError {
    BackroomError::invalid_field("by", msg!("explore.by_count", max = MAX_BY))
}

fn bad_top() -> BackroomError {
    BackroomError::invalid_field("top", msg!("explore.top_range", max = MAX_TOP))
}

fn bad_range() -> BackroomError {
    BackroomError::invalid_field("range", msg!("explore.range_shape"))
}

/// `422` for a key no surface takes.
pub(crate) fn unknown_parameter(key: &str) -> BackroomError {
    BackroomError::invalid_field(key, msg!("explore.unknown_parameter", name = key))
}

impl ExploreSpec {
    /// The spec from a query string's spec pairs (`by` repeats). Any other key is the caller's
    /// to sort out first.
    pub(crate) fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> BackroomResult<Self> {
        let mut measure = None;
        let mut by = Vec::new();
        let mut over = None;
        let mut range = None;
        let mut top = None;
        let once = |slot: bool, key: &str| {
            if slot {
                Err(BackroomError::invalid_field(
                    key,
                    msg!("explore.given_twice", name = key),
                ))
            } else {
                Ok(())
            }
        };
        for (key, value) in pairs {
            match key {
                "measure" => {
                    once(measure.is_some(), key)?;
                    measure = Some(value.parse::<Measure>().map_err(|()| bad_measure())?);
                }
                "by" => {
                    // `by=a,b` reads as two items, so a form that joins them works too.
                    for item in value.split(',') {
                        by.push(item.parse::<Dimension>().map_err(|()| bad_by())?);
                    }
                }
                "over" => {
                    once(over.is_some(), key)?;
                    if !plain_name(value) {
                        return Err(BackroomError::invalid_field("over", msg!("explore.over_shape")));
                    }
                    over = Some(value.to_owned());
                }
                "range" => {
                    once(range.is_some(), key)?;
                    range = Some(Range::parse(value).ok_or_else(bad_range)?);
                }
                "top" => {
                    once(top.is_some(), key)?;
                    top = Some(
                        value
                            .parse::<u8>()
                            .ok()
                            .filter(|top| (1..=MAX_TOP).contains(top))
                            .ok_or_else(bad_top)?,
                    );
                }
                other => return Err(unknown_parameter(other)),
            }
        }
        let spec = Self {
            measure: measure.ok_or_else(|| BackroomError::invalid_field("measure", msg!("explore.measure_shape")))?,
            by,
            over,
            range,
            top,
        };
        spec.checked()
    }

    /// The spec from a tool call's spec arguments (`deny_unknown_fields`).
    pub(crate) fn from_json(args: serde_json::Map<String, serde_json::Value>) -> BackroomResult<Self> {
        if let Some(key) = args.keys().find(|key| !SPEC_KEYS.contains(&key.as_str())) {
            return Err(unknown_parameter(key));
        }
        // Each key is checked on its own first, so the error names the argument at fault.
        let field = |key: &str| args.get(key).filter(|value| !value.is_null());
        match field("measure") {
            None => return Err(bad_measure()),
            Some(value) if value.as_str().and_then(|text| text.parse::<Measure>().ok()).is_none() => {
                return Err(bad_measure());
            }
            Some(_) => {}
        }
        if let Some(by) = field("by") {
            let items = by.as_array().ok_or_else(bad_by)?;
            if items.len() > MAX_BY {
                return Err(too_many_by());
            }
            if items
                .iter()
                .any(|item| item.as_str().and_then(|text| text.parse::<Dimension>().ok()).is_none())
            {
                return Err(bad_by());
            }
        }
        if field("over").is_some_and(|over| !over.as_str().is_some_and(plain_name)) {
            return Err(BackroomError::invalid_field("over", msg!("explore.over_shape")));
        }
        if field("range").is_some_and(|range| range.as_str().and_then(Range::parse).is_none()) {
            return Err(bad_range());
        }
        if field("top").is_some_and(|top| !top.as_u64().is_some_and(|top| (1..=u64::from(MAX_TOP)).contains(&top))) {
            return Err(bad_top());
        }
        let args: serde_json::Map<String, serde_json::Value> =
            args.into_iter().filter(|(_, value)| !value.is_null()).collect();
        let spec: Self = serde_json::from_value(serde_json::Value::Object(args)).map_err(|_| bad_measure())?;
        spec.checked()
    }

    /// The checks every surface shares.
    fn checked(self) -> BackroomResult<Self> {
        if self.by.len() > MAX_BY {
            return Err(too_many_by());
        }
        Ok(self)
    }
}

fn measure<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Measure, D::Error> {
    let text = <String as serde::Deserialize>::deserialize(deserializer)?;
    text.parse().map_err(|()| D::Error::custom("measure"))
}

fn dimensions<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Dimension>, D::Error> {
    let items = <Vec<String> as serde::Deserialize>::deserialize(deserializer)?;
    items
        .iter()
        .map(|item| item.parse().map_err(|()| D::Error::custom("by")))
        .collect()
}

fn range<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Range>, D::Error> {
    let text = <String as serde::Deserialize>::deserialize(deserializer)?;
    Range::parse(&text).map(Some).ok_or_else(|| D::Error::custom("range"))
}

fn top<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u8>, D::Error> {
    let top = <u8 as serde::Deserialize>::deserialize(deserializer)?;
    if (1..=MAX_TOP).contains(&top) {
        Ok(Some(top))
    } else {
        Err(D::Error::custom("top"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field_of(error: &BackroomError) -> String {
        match error {
            BackroomError::Validation { fields, .. } => fields.keys().next().cloned().unwrap_or_default(),
            other => panic!("not a 422: {other:?}"),
        }
    }

    #[test]
    fn measures_and_dimensions_read_and_write_one_spelling() {
        for text in [
            "count",
            "sum:total",
            "avg:total",
            "count_distinct:email",
            "min:total",
            "max:total",
        ] {
            assert_eq!(text.parse::<Measure>().expect(text).to_string(), text);
        }
        for text in ["", "sum", "sum:", "median:total", "count:total", "sum:a:b", "sum:a b"] {
            assert!(text.parse::<Measure>().is_err(), "{text}");
        }
        assert_eq!("status".parse(), Ok(Dimension::Field("status".to_owned())));
        assert_eq!(
            "created_at:week".parse(),
            Ok(Dimension::Date {
                field: "created_at".to_owned(),
                unit: Some(Bucketing::Weekly)
            })
        );
        for text in [
            "created_at:hour",
            "created_at:day",
            "created_at:week",
            "created_at:month",
            "status",
        ] {
            assert_eq!(text.parse::<Dimension>().expect(text).to_string(), text);
        }
        for text in ["", "created_at:year", ":day", "a:b:c", "a b"] {
            assert!(text.parse::<Dimension>().is_err(), "{text}");
        }
    }

    #[test]
    fn query_pairs_are_checked_before_any_field() {
        let spec = ExploreSpec::from_pairs([
            ("measure", "sum:total"),
            ("by", "status"),
            ("by", "created_at:week"),
            ("range", "90d"),
            ("top", "8"),
            ("over", "created_at"),
        ])
        .expect("parses");
        assert_eq!(spec.measure, Measure::Sum("total".to_owned()));
        assert_eq!(spec.by.len(), 2);
        assert_eq!(spec.range, Some(Range::Days(90)));
        assert_eq!(spec.top, Some(8));
        let joined = ExploreSpec::from_pairs([("measure", "count"), ("by", "status,created_at:day")]).expect("joined");
        assert_eq!(joined.by.len(), 2);
        for (pairs, field) in [
            (vec![("by", "status")], "measure"),
            (vec![("measure", "sum")], "measure"),
            (vec![("measure", "count"), ("by", "a"), ("by", "b"), ("by", "c")], "by"),
            (vec![("measure", "count"), ("by", "a:year")], "by"),
            (vec![("measure", "count"), ("range", "731d")], "range"),
            (vec![("measure", "count"), ("top", "0")], "top"),
            (vec![("measure", "count"), ("top", "21")], "top"),
            (vec![("measure", "count"), ("page", "1")], "page"),
            (vec![("measure", "count"), ("measure", "count")], "measure"),
        ] {
            let error = ExploreSpec::from_pairs(pairs.clone()).expect_err(&format!("{pairs:?}"));
            assert_eq!(field_of(&error), field, "{pairs:?}");
        }
    }

    #[test]
    fn tool_arguments_deny_unknown_keys_and_check_each() {
        let args = |value: serde_json::Value| value.as_object().cloned().expect("an object");
        let spec = ExploreSpec::from_json(args(json!({
            "measure": "avg:total", "by": ["created_at:day", "status"], "range": "30d", "top": 5, "over": null
        })))
        .expect("parses");
        assert_eq!(spec.measure, Measure::Avg("total".to_owned()));
        assert_eq!(spec.top, Some(5));
        for (value, field) in [
            (json!({}), "measure"),
            (json!({ "measure": 3 }), "measure"),
            (json!({ "measure": "count", "by": "status" }), "by"),
            (json!({ "measure": "count", "by": ["a", "b", "c"] }), "by"),
            (json!({ "measure": "count", "range": "forever" }), "range"),
            (json!({ "measure": "count", "top": 21 }), "top"),
            (json!({ "measure": "count", "top": "5" }), "top"),
            (json!({ "measure": "count", "over": "a:b" }), "over"),
            (json!({ "measure": "count", "page": 1 }), "page"),
        ] {
            let error = ExploreSpec::from_json(args(value.clone())).expect_err(&value.to_string());
            assert_eq!(field_of(&error), field, "{value}");
        }
    }
}
