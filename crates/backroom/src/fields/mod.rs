//! Rich and reactive form fields.
//!
//! - [`shape`]: structured values (tags, multi-select, key-value, struct, repeater): the shape
//!   profile, the one constraint model, validation with structured error paths, and the JSON
//!   Schema generated from it.
//! - [`when`]: dependent fields (`visible_when`): the subset, the operand domain, the
//!   descriptions and the boot checks.
//! - [`layout`]: tabs, panels and spans, the placement rules and the manifest's projection.

pub mod layout;
pub mod shape;
pub mod when;

use serde::{Deserialize, Serialize};

/// One step of a path inside a field's value: an array index or an object key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One step of a path inside a field's value (`backroom::fields::PathSegment`).")
)]
#[non_exhaustive]
pub enum PathSegment {
    /// An index into an array.
    Index(u32),
    /// A key of an object (any string).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A key of an object."))]
    Key(String),
}

/// A problem with a value, under its owning field. The owning `field` is kept until after
/// authorization, so `project_errors` keeps or drops an error by its field alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FieldError {
    /// The top-level field.
    pub field: String,
    /// Where inside the field's value (empty: the value itself).
    pub path: Vec<PathSegment>,
    /// What is wrong.
    pub message: crate::i18n::Text,
}

impl FieldError {
    /// What is wrong (`message`) at `path` inside `field`'s value (an empty path: the value
    /// itself).
    pub fn new(field: impl Into<String>, path: Vec<PathSegment>, message: impl Into<crate::i18n::Text>) -> Self {
        Self {
            field: field.into(),
            path,
            message: message.into(),
        }
    }
}

/// A `422` with nested paths (`BackroomError::ValidationPaths`): today's envelope, plus `paths`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PathReport {
    /// The summary message.
    pub message: crate::i18n::Text,
    /// Field-level messages (a field with nested problems carries one summary message).
    pub fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
    /// The nested problems.
    pub paths: Vec<FieldError>,
}

impl PathReport {
    /// A summary `message`, the field-level messages, and the nested problems.
    pub fn new(
        message: impl Into<crate::i18n::Text>,
        fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
        paths: Vec<FieldError>,
    ) -> Self {
        Self {
            message: message.into(),
            fields,
            paths,
        }
    }
}

/// The fix every patch a shaped field can't take names.
pub const RAW_JSON_FIX: &str = "add `.raw_json()` to keep the raw JSON field";

/// The boot checks on a resource's fields, each naming the field and the fix.
///
/// # Errors
///
/// The first problem found.
pub fn check_resource(res: &dyn crate::resource::ErasedResource) -> Result<(), String> {
    check_resource_all(res)
        .into_iter()
        .next()
        .map_or(Ok(()), |(_, problem)| Err(problem))
}

/// Every problem [`check_resource`] would find, in its order: per field, then the form layout's
/// first, then the conditions, per field. A problem with a patch a shaped field can't take comes
/// with the field's name: boot skips that field's other checks, which the same patch would trip.
pub(crate) fn check_resource_all(res: &dyn crate::resource::ErasedResource) -> Vec<(Option<String>, String)> {
    let mut problems: Vec<(Option<String>, String)> = Vec::new();
    for field in res.fields() {
        if let Err((shape, problem)) = check_field(res, field) {
            problems.push((shape.then(|| field.name.clone()), problem));
        }
    }
    // The layout: tabs, panels, spans and the aside (the rest is caught as the resource is built).
    if let Err(problem) = layout::check(res) {
        problems.push((None, problem));
    }
    // Conditions.
    problems.extend(when::check_all(res).into_iter().map(|(_, problem)| (None, problem)));
    for field in res.fields().iter().filter(|field| field.editable_on_index) {
        if let Some(reason) = editable_on_index_problem(res, field) {
            problems.push((None, format!("field `{}`: `.editable_on_index()` {reason}", field.name)));
        }
    }
    problems
}

/// Why `field` can't be edited in the list, if it can't: the list's switch and menu write one
/// column of a row in place, so the field is a small choice the list shows, that a person may
/// update on its own, with nothing else on the row depending on it.
fn editable_on_index_problem(
    res: &dyn crate::resource::ErasedResource,
    field: &crate::schema::FieldDef,
) -> Option<&'static str> {
    use crate::schema::FieldType;

    let name = field.name.as_str();
    let controls = res.fields().iter().any(|other| {
        other
            .conditions()
            .any(|(_, clause)| when::controllers(clause).contains(&name))
            || other
                .relatable
                .as_ref()
                .and_then(|relatable| relatable.scoped_by.as_ref())
                .is_some_and(|scoped| scoped.parent == name)
    });
    // An integer with `.choices(..)` is a small enum on the wire: its values and their labels.
    let values = match &field.kind {
        FieldType::Bool => 0,
        FieldType::Enum(values) => values.len(),
        FieldType::Integer if !field.option_labels.is_empty() => field.option_labels.len(),
        _ => return Some("goes on a boolean, an enum, or an integer with `.choices(..)`"),
    };
    if values > 6 {
        return Some("takes at most 6 values; this field has more");
    }
    if field.read_only || field.read_only_on_update {
        Some("needs a field people may update; this one is read-only")
    } else if field.server.is_some() {
        Some("needs a field people write; the server sets this one")
    } else if field.computed || field.is_relation_derived() {
        Some("needs a stored column; this one is derived")
    } else if field.hide_on_update {
        Some("needs a field the update form has; this one is hidden on update")
    } else if !field.show_in_list && !field.list_optional {
        Some("needs a list column; this field isn't one")
    } else if field.conditions().next().is_some() {
        Some("can't go on a field with a condition (`visible_when`, `readonly_when` or `required_when`)")
    } else if controls {
        Some("can't go on a field another field's condition or `scoped_by` reads")
    } else if res.title_field() == Some(name) {
        Some("can't go on the title field, whose cell opens the record")
    } else {
        None
    }
}

/// One field's checks of [`check_resource`], stopping at its first problem; `true` with a shape
/// problem.
fn check_field(
    res: &dyn crate::resource::ErasedResource,
    field: &crate::schema::FieldDef,
) -> std::result::Result<(), (bool, String)> {
    use crate::schema::Rule;

    {
        let name = &field.name;
        // Patches a shaped field can't take.
        if field.kind.is_shaped() {
            let refused = if field.sortable {
                Some("`sortable`")
            } else if field.filterable {
                Some("`filterable`")
            } else if field.searchable {
                Some("`searchable`")
            } else if field
                .rules
                .iter()
                .any(|rule| matches!(rule.rule, Rule::Unique { .. } | Rule::UniqueWithin { .. }))
            {
                Some("`unique`")
            } else if !field.rules.is_empty() {
                Some("`rules![..]`")
            } else if field.display.is_some() {
                Some("a display hint")
            } else {
                None
            };
            if let Some(refused) = refused {
                return Err((
                    true,
                    format!("field `{name}`: {refused} doesn't go on a shaped field; {RAW_JSON_FIX}"),
                ));
            }
        }
        // A toggle nobody may write.
        if field.toggle
            && matches!(
                field.server,
                Some(crate::schema::ServerValue::SetOnCreate | crate::schema::ServerValue::SetOnSave)
            )
        {
            return Err((
                false,
                format!(
                    "field `{name}`: `.toggle()` is a switch people turn, and `{}` fills it in so nobody may write it; \
                     drop one of them",
                    field.server.as_ref().map_or("", crate::schema::ServerValue::name)
                ),
            ));
        }
        // A foreign key linked to a resource has a picker; `.choices` are for plain
        // integers (its labels are the only option labels a relation can carry).
        if matches!(field.kind, crate::schema::FieldType::Relation(_)) && !field.option_labels.is_empty() {
            return Err((
                false,
                format!("`.choices` goes on integer fields, and `{name}` isn't one (a relation's key has a picker)"),
            ));
        }
        // The same for a provider.
        if matches!(field.kind, crate::schema::FieldType::Relation(_)) && field.options_with.is_some() {
            return Err((
                false,
                format!(
                    "`.options_with` goes on text and integer fields, and `{name}` isn't one (a relation's key has a \
                     picker)"
                ),
            ));
        }
        for rule in &field.rules {
            if let Rule::UniqueWithin { columns, .. } = &rule.rule
                && let Some(column) = columns
                    .iter()
                    .find(|column| res.field(column).is_some_and(|within| within.kind.is_shaped()))
            {
                return Err((
                    true,
                    format!(
                        "field `{name}`: `unique_within` can't name `{column}`, a shaped field; {RAW_JSON_FIX} on \
                         `{column}`"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// `variants[3].sku`, quoting keys that aren't plain identifiers (`attributes["a.b"]`).
pub fn display_path(field: &str, path: &[PathSegment]) -> String {
    let mut text = field.to_owned();
    for segment in path {
        match segment {
            PathSegment::Index(index) => text.push_str(&format!("[{index}]")),
            PathSegment::Key(key) => {
                let plain = key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if plain {
                    text.push('.');
                    text.push_str(key);
                } else {
                    text.push_str(&format!("[{}]", serde_json::Value::String(key.clone())));
                }
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_display_with_quoted_keys() {
        let path = [
            PathSegment::Index(3),
            PathSegment::Key("sku".into()),
            PathSegment::Key("a.b".into()),
        ];
        assert_eq!(display_path("variants", &path), r#"variants[3].sku["a.b"]"#);
        assert_eq!(
            serde_json::to_value(&path).unwrap(),
            serde_json::json!([3, "sku", "a.b"])
        );
    }
}
