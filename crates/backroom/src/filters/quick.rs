//! Quick filters: the few filters a list keeps one click away beside its search. A resource names
//! them (`o.quick_filters(..)`) or boot infers them from what the resource already says about
//! itself, so a zero-config list gets useful ones. Each viewer gets the ones they may filter by,
//! in order; a hidden one leaves its slot empty rather than pulling in another, so the bar doesn't
//! change shape with the viewer's role.

use serde_json::Value;

use super::FilterInput;
use crate::context::Actor;
use crate::relations::Availability;
use crate::resource::ErasedResource;
use crate::schema::{Display, FieldDef, FieldType};

/// The most quick filters a list shows.
pub(crate) const MAX_QUICK_FILTERS: usize = 3;
/// The most toggles inference picks, so a resource with many toggles still gets its status and
/// date.
const MAX_INFERRED_TOGGLES: usize = 2;
/// The most choices of a select inference picks: a longer one reads better in the menu's search.
const MAX_SELECT_CHOICES: usize = 8;
/// The most values of a listed enum inference picks when no subtitle or badge marks the status.
const MAX_ENUM_OPTIONS: usize = 12;

/// `res`'s quick filters, and whether they were inferred (none declared).
pub(crate) fn of(res: &dyn ErasedResource) -> (Vec<String>, bool) {
    match res.quick_filters() {
        Some(names) => (names.to_vec(), false),
        None => (infer(res), true),
    }
}

/// The quick filters a list gets when its resource names none, at most three, in this order:
/// toggles (two at most), one short select, the status-like enum, the date the list sorts by, and
/// only then a listed belongs-to or switch. Via fields, many fields, free text and numbers are
/// never picked: they need typed values, which the filter menu is for.
pub(crate) fn infer(res: &dyn ErasedResource) -> Vec<String> {
    let store = res.store();
    if !store.capabilities().filterable || !store.supports_filter_expr() {
        return Vec::new();
    }
    let mut picked: Vec<String> = Vec::new();
    let mut pick = |name: &str| {
        if picked.len() < MAX_QUICK_FILTERS && !picked.iter().any(|known| known == name) {
            picked.push(name.to_owned());
        }
    };
    let named = res.named_filters();
    for def in named
        .iter()
        .filter(|def| matches!(def.input, FilterInput::Toggle))
        .take(MAX_INFERRED_TOGGLES)
    {
        pick(&def.name);
    }
    if let Some(def) = named
        .iter()
        .find(|def| def.is_select() && def.options_with.is_none() && def.options.len() <= MAX_SELECT_CHOICES)
    {
        pick(&def.name);
    }
    // The list's columns in order: the declared list, else the fields it shows.
    let listed: Vec<&FieldDef> = match res.list_columns() {
        Some(columns) => columns.iter().filter_map(|name| res.field(name)).collect(),
        None => res.fields().iter().filter(|field| field.show_in_list).collect(),
    };
    let own = |field: &FieldDef| field.filterable && !field.computed && !field.is_relation_derived();
    let is_enum = |field: &FieldDef| own(field) && matches!(field.kind, FieldType::Enum(_));
    let status = res
        .subtitle_field()
        .and_then(|name| res.field(name))
        .filter(|field| is_enum(field))
        .or_else(|| {
            listed
                .iter()
                .copied()
                .chain(res.fields())
                .find(|field| is_enum(field) && matches!(field.display, Some(Display::Badge { .. })))
        })
        .or_else(|| {
            listed.iter().copied().find(|field| {
                is_enum(field) && matches!(&field.kind, FieldType::Enum(values) if values.len() <= MAX_ENUM_OPTIONS)
            })
        });
    if let Some(field) = status {
        pick(&field.name);
    }
    let is_date = |field: &FieldDef| {
        own(field) && matches!(field.kind, FieldType::Date | FieldType::Timestamp | FieldType::DateTime)
    };
    let time = res
        .default_sort()
        .and_then(|sort| res.field(&sort.field))
        .filter(|field| is_date(field))
        .or_else(|| listed.iter().copied().find(|field| is_date(field)));
    if let Some(field) = time {
        pick(&field.name);
    }
    for fills in [
        (|field: &FieldDef| matches!(field.kind, FieldType::Relation(_))) as fn(&FieldDef) -> bool,
        |field: &FieldDef| matches!(field.kind, FieldType::Bool),
    ] {
        if let Some(field) = listed.iter().copied().find(|field| own(field) && fills(field)) {
            pick(&field.name);
        }
    }
    picked
}

/// The problems of `res`'s declared quick filters, for boot: more than three, a name that is
/// neither a field nor a named filter, a field that isn't filterable, a name given twice.
pub(crate) fn check(res: &dyn ErasedResource) -> Vec<String> {
    let Some(names) = res.quick_filters() else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    if names.len() > MAX_QUICK_FILTERS {
        problems.push(format!(
            "`quick_filters` names {} filters; a list shows at most {MAX_QUICK_FILTERS}",
            names.len()
        ));
    }
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if seen.contains(&name.as_str()) {
            problems.push(format!("quick filter `{name}` is named twice"));
            continue;
        }
        seen.push(name);
        match res.field(name) {
            Some(field) if !field.filterable => problems.push(format!(
                "quick filter `{name}`: the field isn't filterable; add `.filterable(true)` or leave it out"
            )),
            Some(_) => {}
            None if res.named_filters().iter().any(|def| def.name == *name) => {}
            None => problems.push(format!(
                "quick filter `{name}` isn't a field or a named filter; name a filterable field or a filter from `filters()`"
            )),
        }
    }
    problems
}

/// The quick filters of a resource's manifest entry, for the viewer it was built for: each one a
/// field it publishes with filter operators, or a named filter it publishes. A dropped name leaves
/// its slot empty.
pub(crate) fn published(
    res: &dyn ErasedResource,
    fields: &[crate::wire::manifest::FieldSchema],
    filters: &[crate::wire::manifest::NamedFilter],
) -> Vec<String> {
    let field = |name: &str| {
        fields.iter().any(|field| {
            field.admin.name == name
                && field
                    .admin
                    .filter_operators
                    .as_ref()
                    .is_some_and(|operators| !operators.is_empty())
        })
    };
    let filter = |name: &str| filters.iter().any(|filter| filter.name == name);
    of(res)
        .0
        .into_iter()
        .filter(|name| field(name) || filter(name))
        .collect()
}

/// [`published`] for `inspect`, from the rules rather than a built manifest: the fields `actor`
/// reads and may filter by, and the named filters in `filters` (the ones `actor` may use).
pub(crate) fn for_actor(
    res: &dyn ErasedResource,
    actor: &Actor,
    availability: &Availability,
    filters: &Value,
) -> Vec<String> {
    let field = |name: &str| {
        crate::security::enforce::readable_fields_with(res, actor, availability).any(|field| {
            field.name == name
                && !crate::security::enforce::field_filter_operators(field).is_empty()
                && if matches!(field.kind, FieldType::Many(_)) {
                    availability.filters(&field.name)
                } else if field.is_relation_derived() {
                    availability.via_filter(&field.name).is_some()
                } else {
                    field.filterable
                }
        })
    };
    let filter = |name: &str| {
        filters
            .as_array()
            .into_iter()
            .flatten()
            .any(|filter| filter["name"] == name)
    };
    of(res)
        .0
        .into_iter()
        .filter(|name| field(name) || filter(name))
        .collect()
}
