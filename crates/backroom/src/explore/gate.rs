//! Who may explore a resource, and which fields they may name in which slot. The manifest's
//! `abilities.explore` and the tools' enums are built from the same predicates as the gate, so
//! the clients never offer a combination the gate refuses for a field reason.

use crate::PanelRuntime;
use crate::context::{Actor, AdminContext, BackroomError};
use crate::i18n::msg;
use crate::metric::{Bucketing, Range};
use crate::resource::{AggregateOp, ErasedResource};
use crate::schema::{FieldDef, FieldType};
use crate::security::{Op, can_read_field, enforce};
use crate::wire::manifest::{ExploreAbility, ExploreDimension, ExploreDimensionKind};

use super::Declared;

/// The most values (with "Empty") an enum may have to group by at all.
pub(crate) const MAX_ENUM_VALUES: usize = 24;
/// The most values (with "Empty") an enum or bool may have beside a date.
pub(crate) const MAX_SPLIT_VALUES: usize = 8;

/// Where a field is named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// The measured field of this operation.
    Measure(AggregateOp),
    /// A `by` item without a unit: a date or another field.
    By,
    /// A `by` item with a unit: a date.
    Date,
    /// `over`: a date.
    Over,
}

/// Whether the resource offers Explore at all, whoever asks (the store and the declaration).
pub(crate) fn offered(res: &dyn ErasedResource) -> bool {
    let def = res.aggregates();
    let capabilities = res.store().capabilities();
    def.declared != Declared::Off
        && !def.contradicted
        && capabilities.count
        && capabilities.aggregate
        && res.store().supports_filter_expr()
        && (res.store().db_connection().is_some() || def.declared == Declared::On)
        && !(res.large_table() && def.dimensions.is_none())
}

/// Whether `actor` may explore `res` (the declaration's roles and `human_only`). A resource
/// a settings page edits holds one record, so it is left out unless it declares `aggregates(..)`.
pub(crate) fn enabled(rt: &PanelRuntime, res: &dyn ErasedResource, actor: &Actor) -> bool {
    let def = res.aggregates();
    offered(res)
        && !(def.declared == Declared::Default && rt.is_settings(res.slug()))
        && (actor.is_human() || !def.human_only)
        && (def.roles.is_empty() || actor.has_any_role(&def.roles))
}

/// The refusal of a field, the same for every reason and every slot.
pub(crate) fn refused(name: &str) -> BackroomError {
    BackroomError::Forbidden(msg!("explore.field_refused", name = name))
}

/// The refusal of the whole resource, the same for every reason.
pub(crate) fn disabled(res: &dyn ErasedResource) -> BackroomError {
    BackroomError::Forbidden(msg!("explore.disabled", name = res.plural_label()))
}

/// What every slot asks of a field: the actor reads it, and it is a plain stored column.
fn common(actor: &Actor, field: &FieldDef) -> bool {
    can_read_field(actor, field)
        && !field.computed
        && !field.is_relation_derived()
        && !field.redact_in_audit
        && !field.is_write_only()
        && !matches!(field.kind, FieldType::Many(_) | FieldType::File(_) | FieldType::RawJson)
        && !field.kind.is_json()
}

/// The values an enum or bool groups into, "Empty" included.
fn values(field: &FieldDef) -> Option<usize> {
    let count = match &field.kind {
        FieldType::Enum(options) => options.len(),
        FieldType::Bool => 2,
        _ => return None,
    };
    Some(count + usize::from(field.nullable))
}

/// Whether a field is a date dimension.
pub(crate) const fn is_date(field: &FieldDef) -> bool {
    matches!(field.kind, FieldType::Date | FieldType::DateTime | FieldType::Timestamp)
}

/// Whether a field groups as a non-date dimension.
fn is_grouping(field: &FieldDef) -> bool {
    match field.kind {
        FieldType::String | FieldType::Text => true,
        FieldType::Enum(_) | FieldType::Bool => values(field).is_some_and(|values| values <= MAX_ENUM_VALUES),
        _ => false,
    }
}

/// Whether a measure operation reads this kind of field.
fn measures_kind(op: AggregateOp, kind: &FieldType) -> bool {
    let numeric = matches!(kind, FieldType::Integer | FieldType::Float | FieldType::Decimal);
    match op {
        AggregateOp::Sum | AggregateOp::Avg | AggregateOp::Min | AggregateOp::Max => numeric,
        AggregateOp::CountDistinct => {
            numeric
                || matches!(
                    kind,
                    FieldType::String
                        | FieldType::Text
                        | FieldType::Enum(_)
                        | FieldType::Bool
                        | FieldType::Date
                        | FieldType::DateTime
                        | FieldType::Timestamp
                        | FieldType::Relation(_)
                )
        }
        _ => false,
    }
}

fn listed(list: Option<&Vec<String>>, name: &str) -> bool {
    list.is_none_or(|list| list.iter().any(|item| item == name))
}

/// The field `name` when `actor` may name it in `slot` of `res`.
pub(crate) fn eligible<'a>(res: &'a dyn ErasedResource, actor: &Actor, name: &str, slot: Slot) -> Option<&'a FieldDef> {
    let field = res.field(name)?;
    if !common(actor, field) {
        return None;
    }
    let def = res.aggregates();
    let fits = match slot {
        // Without declared measures, the record key is only counted: its sum, average and bounds
        // mean nothing.
        Slot::Measure(op) => {
            listed(def.measures.as_ref(), name)
                && measures_kind(op, &field.kind)
                && (def.measures.is_some() || op == AggregateOp::CountDistinct || name != res.id_field())
        }
        Slot::By => dimension(def, field) && (is_date(field) || is_grouping(field)),
        Slot::Date | Slot::Over => dimension(def, field) && is_date(field),
    };
    fits.then_some(field)
}

/// A dimension is filterable (grouping by it equals filtering by each of its values) and listed.
fn dimension(def: &super::AggregatesDef, field: &FieldDef) -> bool {
    field.filterable && listed(def.dimensions.as_ref(), &field.name)
}

/// The presets the range picker offers.
pub(crate) fn ranges(res: &dyn ErasedResource) -> Vec<Range> {
    let mut ranges = vec![
        Range::Today,
        Range::Days(7),
        Range::Days(30),
        Range::Days(90),
        Range::Days(180),
        Range::Days(365),
        Range::Mtd,
        Range::Qtd,
        Range::Ytd,
    ];
    if all_time(res) {
        ranges.push(Range::All);
    }
    ranges
}

/// Whether `range=all` is allowed: always, except on a large table that didn't say so.
pub(crate) fn all_time(res: &dyn ErasedResource) -> bool {
    !res.large_table() || res.aggregates().all_time
}

/// What `ctx`'s actor may explore on `res`, or `None` when they may not (Explore off for them, or
/// they can't list the resource).
pub(crate) async fn ability(rt: &PanelRuntime, res: &dyn ErasedResource, ctx: &AdminContext) -> Option<ExploreAbility> {
    if !enabled(rt, res, &ctx.actor) || enforce::authorize(res, ctx, Op::List).await.is_err() {
        return None;
    }
    Some(ability_for(res, &ctx.actor))
}

/// [`ability`] once the actor is known to be enabled.
pub(crate) fn ability_for(res: &dyn ErasedResource, actor: &Actor) -> ExploreAbility {
    let mut measures = vec!["count".to_owned()];
    for field in res.fields() {
        for (op, prefix) in [
            (AggregateOp::Sum, "sum"),
            (AggregateOp::Avg, "avg"),
            (AggregateOp::Min, "min"),
            (AggregateOp::Max, "max"),
            (AggregateOp::CountDistinct, "count_distinct"),
        ] {
            if eligible(res, actor, &field.name, Slot::Measure(op)).is_some() {
                measures.push(format!("{prefix}:{}", field.name));
            }
        }
    }
    let mut dimensions = Vec::new();
    let mut hourly = false;
    for field in res.fields() {
        let Some(field) = eligible(res, actor, &field.name, Slot::By) else {
            continue;
        };
        let kind = match field.kind {
            FieldType::Date | FieldType::DateTime | FieldType::Timestamp => ExploreDimensionKind::Date,
            FieldType::Enum(_) => ExploreDimensionKind::Enum,
            FieldType::Bool => ExploreDimensionKind::Bool,
            _ => ExploreDimensionKind::Text,
        };
        let date = kind == ExploreDimensionKind::Date;
        let timestamp = field.kind == FieldType::Timestamp;
        hourly |= timestamp;
        dimensions.push(ExploreDimension {
            field: field.name.clone(),
            kind,
            hourly: timestamp,
            split: !date && splits(field),
        });
    }
    let mut units = Vec::new();
    if dimensions
        .iter()
        .any(|dimension| dimension.kind == ExploreDimensionKind::Date)
    {
        if hourly {
            units.push(Bucketing::Hourly);
        }
        units.extend([Bucketing::Daily, Bucketing::Weekly, Bucketing::Monthly]);
    }
    ExploreAbility {
        measures,
        dimensions,
        units,
        ranges: ranges(res),
    }
}

/// Whether a non-date dimension may sit beside a date: text always, an enum or bool with at most
/// eight values ("Empty" included).
pub(crate) fn splits(field: &FieldDef) -> bool {
    values(field).is_none_or(|values| values <= MAX_SPLIT_VALUES)
}

/// One warning for each of the panel's limits (people's, agents') a resource's `per_hour` is above,
/// logged at boot: the lower of the two applies, so it never raises the panel's.
pub(crate) fn per_hour_warnings(def: &super::AggregatesDef, panel: &super::Explore) -> Vec<String> {
    let Some(own) = def.per_hour else {
        return Vec::new();
    };
    [("people", panel.hourly(true)), ("agents", panel.hourly(false))]
        .into_iter()
        .filter(|&(_, limit)| own > limit)
        .map(|(whose, limit)| {
            format!("`per_hour({own})` is above the panel's Explore limit for {whose} ({limit} an hour), which applies instead")
        })
        .collect()
}

/// What's wrong with `res`'s Explore declaration, checked at boot (every problem, not the first).
pub(crate) fn problems(res: &dyn ErasedResource) -> Vec<String> {
    let def = res.aggregates();
    let mut problems = Vec::new();
    if def.contradicted {
        problems.push("both `aggregates(..)` and `aggregates_off()` are declared".to_owned());
    }
    if def.declared == Declared::Off {
        return problems;
    }
    let plain = |field: &FieldDef| {
        !field.computed
            && !field.is_relation_derived()
            && !field.redact_in_audit
            && !field.is_write_only()
            && !matches!(field.kind, FieldType::Many(_) | FieldType::File(_) | FieldType::RawJson)
            && !field.kind.is_json()
    };
    for name in def.dimensions.iter().flatten() {
        match res.field(name) {
            None => problems.push(format!("dimension `{name}` isn't a field")),
            Some(field) if !plain(field) || !(is_date(field) || is_grouping(field)) => problems.push(format!(
                "dimension `{name}` can't be grouped by: give a date, a bool, a text field or an enum of at most \
                 {MAX_ENUM_VALUES} values (\"Empty\" included) that isn't computed, redacted or JSON"
            )),
            Some(field) if !field.filterable => problems.push(format!(
                "dimension `{name}` isn't filterable (grouping by it would reveal what filtering by it can't); \
                 mark it `.filterable()`"
            )),
            Some(_) => {}
        }
    }
    for name in def.measures.iter().flatten() {
        match res.field(name) {
            None => problems.push(format!("measure `{name}` isn't a field")),
            Some(field) if !plain(field) || !measures_kind(AggregateOp::CountDistinct, &field.kind) => {
                problems.push(format!(
                    "measure `{name}` can't be measured: give a number, or a field whose distinct values count"
                ));
            }
            Some(_) => {}
        }
    }
    if let Some(timeout) = def.timeout
        && !(super::MIN_TIMEOUT..=super::MAX_TIMEOUT).contains(&timeout)
    {
        problems.push("`timeout` takes 100 ms to 20 s".to_owned());
    }
    if def.per_hour == Some(0) {
        problems.push("`per_hour` must be at least 1 (use `aggregates_off()` to turn Explore off)".to_owned());
    }
    let mut seen: Vec<&str> = Vec::new();
    for role in &def.roles {
        if role.trim().is_empty() {
            problems.push("`roles` has an empty role".to_owned());
        } else if seen.contains(&role.as_str()) {
            problems.push(format!("`roles` lists `{role}` twice"));
        } else {
            seen.push(role);
        }
    }
    let capabilities = res.store().capabilities();
    if def.declared == Declared::On
        && !(capabilities.count && capabilities.aggregate && res.store().supports_filter_expr())
    {
        problems.push("`aggregates(..)` needs a store that counts, aggregates and filters".to_owned());
    }
    if def.all_time && !res.large_table() {
        problems
            .push("`all_time()` applies to `large_table()` resources (others allow `range=all` already)".to_owned());
    }
    if res.large_table() && def.declared == Declared::On && def.dimensions.is_none() {
        problems.push("a `large_table()` resource needs `dimensions(..)` to explore".to_owned());
    }
    // Without a date to range over and without `range=all`, every request would be refused.
    if res.large_table()
        && !def.all_time
        && def
            .dimensions
            .as_ref()
            .is_some_and(|names| !names.iter().any(|name| res.field(name).is_some_and(is_date)))
    {
        problems.push(
            "a `large_table()` resource needs a date among its `dimensions(..)`, or `all_time()`, to explore"
                .to_owned(),
        );
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ManyDef, ManyMode};

    #[test]
    fn a_resource_limit_above_the_panels_is_warned_about() {
        let panel = super::super::Explore::default().per_hour(100, 10);
        let def = |n| super::super::AggregatesDef::new().per_hour(n);
        assert!(per_hour_warnings(&super::super::AggregatesDef::new(), &panel).is_empty());
        assert!(per_hour_warnings(&def(10), &panel).is_empty());
        let agents = per_hour_warnings(&def(50), &panel);
        assert_eq!(agents.len(), 1, "{agents:?}");
        assert!(
            agents[0].contains("`per_hour(50)`") && agents[0].contains("for agents (10 an hour)"),
            "{agents:?}"
        );
        assert_eq!(
            per_hour_warnings(&def(100), &panel),
            agents.iter().map(|w| w.replace("(50)", "(100)")).collect::<Vec<_>>()
        );
        let both = per_hour_warnings(&def(101), &panel);
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(
            both[0].contains("`per_hour(101)`") && both[0].contains("for people (100 an hour)"),
            "{both:?}"
        );
        assert!(both[1].contains("for agents (10 an hour)"), "{both:?}");
    }

    /// Kinds no integration fixture carries cheaply: a many-to-many and a file field never pass the
    /// common gate, filterable and readable or not.
    #[test]
    fn many_and_file_fields_are_never_eligible() {
        let admin = Actor::human("user:admin").roles(["admin"]);
        let many = FieldDef::new(
            "tags",
            FieldType::Many(ManyDef {
                target_resource: "tags".to_owned(),
                display_field: "name".to_owned(),
                mode: ManyMode::Field,
                max_items: 10,
                pivot: Vec::new(),
                columns: Vec::new(),
            }),
        )
        .filterable();
        let file = FieldDef::new(
            "manual",
            FieldType::File(crate::files::FileDef::new(crate::files::Accept::PDF)),
        )
        .filterable();
        let plain = FieldDef::new("title", FieldType::String).filterable();
        assert!(common(&admin, &plain));
        assert!(!common(&admin, &many));
        assert!(!common(&admin, &file));
    }
}
