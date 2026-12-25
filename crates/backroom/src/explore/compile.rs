//! Turning an admitted request into the metric the engine computes, with the shape rules: every
//! refusal here may name a field, because each one passed the gate.

use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::metric::{Bucketing, ChartHint, MetricDef, MetricKind, Range};
use crate::resource::{AggregateOp, ErasedResource};
use crate::schema::{FieldDef, FieldType};

use super::gate::{self, MAX_SPLIT_VALUES};
use super::spec::{ExploreSpec, Measure, unit_name};

/// The most points a trend draws per series.
pub(crate) const MAX_POINTS: u64 = 200;
/// The most slices an enum or bool partition counts or sums before the rest fold into "Other".
const ENUM_TOP: u8 = 12;
/// A text partition's slices when `top` isn't given.
const TEXT_PARTITION_TOP: u8 = 10;
/// A text split's series when `top` isn't given.
const TEXT_SPLIT_TOP: u8 = 5;
/// The most series a text split shows.
const MAX_TEXT_SERIES: u8 = 8;

/// A `by` item once its field is known.
enum Grouping<'a> {
    Date(&'a FieldDef, Option<Bucketing>),
    Field(&'a FieldDef),
}

/// The metric `spec` asks for on `res` (its fields already admitted by the gate).
pub(crate) fn compile(ctx: &AdminContext, res: &dyn ErasedResource, spec: &ExploreSpec) -> BackroomResult<MetricDef> {
    let field = |name: &str| res.field(name).ok_or(BackroomError::NotFound);
    let mut date = None;
    let mut other = None;
    for item in &spec.by {
        let field = field(item.field())?;
        let grouping = match item {
            super::spec::Dimension::Date { unit, .. } => Grouping::Date(field, *unit),
            super::spec::Dimension::Field(_) if gate::is_date(field) => Grouping::Date(field, None),
            super::spec::Dimension::Field(_) => Grouping::Field(field),
        };
        let slot = match grouping {
            Grouping::Date(..) => &mut date,
            Grouping::Field(_) => &mut other,
        };
        if slot.is_some() {
            return Err(BackroomError::invalid_field("by", msg!("explore.two_dimensions")));
        }
        *slot = Some(grouping);
    }
    let date = match date {
        Some(Grouping::Date(field, Some(unit))) => Some((field, unit)),
        Some(Grouping::Date(field, None)) => {
            return Err(BackroomError::invalid_field(
                "by",
                msg!("explore.unit_needed", name = field.name),
            ));
        }
        _ => None,
    };
    let other = match other {
        Some(Grouping::Field(field)) => Some(field),
        _ => None,
    };
    let op = spec.measure.op();
    if matches!(op, AggregateOp::Min | AggregateOp::Max) && (date.is_some() || other.is_some()) {
        return Err(BackroomError::invalid_field("measure", msg!("explore.min_max_grouped")));
    }
    // A date dimension is the trend's date; `over` names it or nothing else.
    let over = match (date, spec.over.as_deref()) {
        (Some((field, _)), Some(over)) if over != field.name => {
            return Err(BackroomError::invalid_field("over", msg!("explore.over_is_the_date")));
        }
        (Some((field, _)), _) => Some(field.name.clone()),
        (None, over) => over.map(str::to_owned),
    };
    let range = spec
        .range
        .unwrap_or(if over.is_some() { Range::Days(30) } else { Range::All });
    if range == Range::All && !gate::all_time(res) {
        return Err(BackroomError::invalid_field("range", msg!("explore.large_range")));
    }
    if range != Range::All && over.is_none() {
        return Err(BackroomError::invalid_field("over", msg!("explore.over_needed")));
    }
    let mut def = MetricDef {
        name: "aggregate".to_owned(),
        op,
        column: spec.measure.field().map(str::to_owned),
        // An unranged read has no period: the date column would only narrow it to nothing.
        over: over.filter(|_| range != Range::All),
        ranges: vec![range],
        default_range: range,
        sync_list: true,
        ..MetricDef::default()
    };
    match (date, other) {
        (None, None) => {
            def.kind = MetricKind::Value;
            no_top(spec)?;
        }
        (None, Some(field)) => {
            def.kind = MetricKind::Partition;
            def.split = Some(field.name.clone());
            def.with_table = true;
            def.top = partition_top(spec, op, field, &mut def.chart)?;
        }
        (Some((over, unit)), split) => {
            if range == Range::All {
                return Err(BackroomError::invalid_field("range", msg!("explore.range_needed")));
            }
            if unit == Bucketing::Hourly && over.kind != FieldType::Timestamp {
                return Err(BackroomError::invalid_field(
                    "by",
                    msg!("explore.hour_needs_timestamp", name = over.name),
                ));
            }
            points(range, unit)?;
            def.kind = MetricKind::Trend;
            def.bucket = unit;
            def.with_table = true;
            match split {
                None => no_top(spec)?,
                Some(field) => {
                    def.split = Some(field.name.clone());
                    def.top = split_top(spec, field)?;
                }
            }
        }
    }
    def.label = label(ctx, res, spec, date, other);
    if let Some(problem) = crate::metric::invalid(res, &def) {
        return Err(BackroomError::invalid(msg!("explore.not_computable", reason = problem)));
    }
    Ok(def)
}

fn top_refused(spec: &ExploreSpec) -> BackroomResult<()> {
    match spec.top {
        None => Ok(()),
        Some(_) => Err(BackroomError::invalid_field("top", msg!("explore.top_unused"))),
    }
}

fn no_top(spec: &ExploreSpec) -> BackroomResult<()> {
    top_refused(spec)
}

/// A partition's `top`: text keeps its largest groups (10 by default); an enum or bool counted or
/// summed folds past 12 into "Other"; an average or distinct count shows every value as bars.
fn partition_top(
    spec: &ExploreSpec,
    op: AggregateOp,
    field: &FieldDef,
    chart: &mut Option<ChartHint>,
) -> BackroomResult<Option<u8>> {
    if matches!(field.kind, FieldType::String | FieldType::Text) {
        return Ok(Some(spec.top.unwrap_or(TEXT_PARTITION_TOP)));
    }
    if matches!(op, AggregateOp::Avg | AggregateOp::CountDistinct) {
        if spec.top.is_some() {
            return Err(BackroomError::invalid_field(
                "top",
                msg!("explore.top_every_value", name = field.name),
            ));
        }
        *chart = Some(ChartHint::Horizontal);
        return Ok(None);
    }
    let values = crate::metric::split_values(field).map_or(0, |values| values.len());
    match spec.top {
        Some(top) if !(2..=ENUM_TOP).contains(&top) => Err(BackroomError::invalid_field(
            "top",
            msg!("explore.top_enum", max = ENUM_TOP),
        )),
        Some(top) => Ok(Some(top)),
        None if values > usize::from(ENUM_TOP) => Ok(Some(ENUM_TOP)),
        None => Ok(None),
    }
}

/// A split's `top`: text keeps its largest series (5 by default, at most 8); an enum or bool
/// shows each of its at most eight values.
fn split_top(spec: &ExploreSpec, field: &FieldDef) -> BackroomResult<Option<u8>> {
    if matches!(field.kind, FieldType::String | FieldType::Text) {
        return match spec.top.unwrap_or(TEXT_SPLIT_TOP) {
            top if top > MAX_TEXT_SERIES => Err(BackroomError::invalid_field(
                "top",
                msg!("explore.top_split", max = MAX_TEXT_SERIES),
            )),
            top => Ok(Some(top)),
        };
    }
    if !gate::splits(field) {
        return Err(BackroomError::invalid_field(
            "by",
            msg!("explore.split_too_wide", name = field.name, max = MAX_SPLIT_VALUES),
        ));
    }
    top_refused(spec)?;
    Ok(None)
}

/// The most days `range` spans, whatever today is, so a request is accepted or refused the same
/// way every day.
const fn max_days(range: Range) -> u64 {
    match range {
        Range::Today => 1,
        Range::Days(days) => days as u64,
        Range::Mtd => 31,
        Range::Qtd => 92,
        Range::Ytd => 366,
        Range::All => u64::MAX,
    }
}

/// The most points a series of `unit` over `range` has.
pub(crate) const fn max_points(range: Range, unit: Bucketing) -> u64 {
    let days = max_days(range);
    match unit {
        Bucketing::Hourly => days.saturating_mul(24).saturating_add(1),
        Bucketing::Daily => days,
        Bucketing::Weekly => days.div_ceil(7).saturating_add(1),
        Bucketing::Monthly => days.div_ceil(28).saturating_add(1),
    }
}

/// `422` past 200 points per series, suggesting the finest unit that fits.
fn points(range: Range, unit: Bucketing) -> BackroomResult<()> {
    if max_points(range, unit) <= MAX_POINTS {
        return Ok(());
    }
    Err(BackroomError::invalid_field(
        "by",
        msg!(
            "explore.too_many_points",
            max = MAX_POINTS,
            unit = unit_name(fitting(range))
        ),
    ))
}

/// The finest unit whose points over `range` stay within the limit (months when none does).
fn fitting(range: Range) -> Bucketing {
    [Bucketing::Daily, Bucketing::Weekly]
        .into_iter()
        .find(|&unit| max_points(range, unit) <= MAX_POINTS)
        .unwrap_or(Bucketing::Monthly)
}

/// The card's title in the viewer's language, from the fields' labels and backroom's own words:
/// "Sum of Total by Status, weekly".
fn label(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    spec: &ExploreSpec,
    date: Option<(&FieldDef, Bucketing)>,
    other: Option<&FieldDef>,
) -> String {
    let field_label = |name: &str| {
        res.field(name)
            .map_or_else(|| name.to_owned(), |field| ctx.t(&field.label).to_string())
    };
    let words = |key: &str, values: &[(&str, &str)]| {
        crate::i18n::messages::fill(&ctx.kernel_text(key, None), |name| {
            values
                .iter()
                .find(|(wanted, _)| *wanted == name)
                .map(|(_, value)| (*value).to_owned())
        })
    };
    let mut label = match &spec.measure {
        Measure::Count => {
            let plural = ctx.t(res.plural_label()).to_string();
            let plural = if ctx.lowercase_labels() {
                plural.to_lowercase()
            } else {
                plural
            };
            words("explore.label.count", &[("plural", &plural)])
        }
        Measure::Sum(field) => words("explore.label.sum", &[("field", &field_label(field))]),
        Measure::Avg(field) => words("explore.label.avg", &[("field", &field_label(field))]),
        Measure::CountDistinct(field) => words("explore.label.count_distinct", &[("field", &field_label(field))]),
        Measure::Min(field) => words("explore.label.min", &[("field", &field_label(field))]),
        Measure::Max(field) => words("explore.label.max", &[("field", &field_label(field))]),
    };
    let by = other.or(date.map(|(field, _)| field));
    if let Some(field) = by {
        label = words(
            "explore.label.by",
            &[("label", &label), ("field", &ctx.t(&field.label))],
        );
    }
    if let Some((_, unit)) = date {
        let key = match unit {
            Bucketing::Hourly => "explore.label.hourly",
            Bucketing::Daily => "explore.label.daily",
            Bucketing::Weekly => "explore.label.weekly",
            Bucketing::Monthly => "explore.label.monthly",
        };
        label = words(key, &[("label", &label)]);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_bounded_by_the_range_not_today() {
        let ok = |range, unit| max_points(range, unit) <= MAX_POINTS;
        assert!(ok(Range::Today, Bucketing::Hourly));
        assert!(ok(Range::Days(8), Bucketing::Hourly));
        assert!(!ok(Range::Days(9), Bucketing::Hourly));
        assert!(!ok(Range::Mtd, Bucketing::Hourly));
        assert!(ok(Range::Days(200), Bucketing::Daily));
        assert!(!ok(Range::Days(201), Bucketing::Daily));
        assert!(ok(Range::Qtd, Bucketing::Daily));
        assert!(!ok(Range::Ytd, Bucketing::Daily));
        assert!(ok(Range::Days(730), Bucketing::Weekly));
        assert!(ok(Range::Days(730), Bucketing::Monthly));
    }

    #[test]
    fn too_many_points_suggests_the_finest_unit_that_fits() {
        assert_eq!(fitting(Range::Days(365)), Bucketing::Weekly);
        assert_eq!(fitting(Range::Mtd), Bucketing::Daily);
        assert_eq!(fitting(Range::Days(200)), Bucketing::Daily);
    }
}
