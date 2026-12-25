//! The boot checks of inline child-row fields (`f.inline_related`): every problem of every inline
//! field of a resource, collected.

use super::*;
use crate::schema::{Display, FieldDef, FieldType, InlineDef, Rule};

/// The child column kinds a row edits: scalars and belongs-to keys.
fn allowed_kind(kind: &FieldType) -> std::result::Result<(), &'static str> {
    match kind {
        FieldType::String
        | FieldType::Text
        | FieldType::Integer
        | FieldType::Float
        | FieldType::Decimal
        | FieldType::Bool
        | FieldType::Enum(_)
        | FieldType::Date
        | FieldType::Time
        | FieldType::DateTime
        | FieldType::Timestamp
        | FieldType::Uuid
        | FieldType::Relation(_) => Ok(()),
        FieldType::File(_) => Err("a file field"),
        FieldType::Many(_) => Err("a many field"),
        FieldType::Password => Err("a password"),
        FieldType::RawJson => Err("raw JSON"),
        FieldType::Inline(_) => Err("an inline field"),
        _ => Err("a shaped field"),
    }
}

/// The resource `def` names as its child: `.target(..)`, else the one resource of its model.
fn child_of<'a>(rt: &'a PanelRuntime, def: &InlineDef) -> std::result::Result<&'a Arc<dyn ErasedResource>, String> {
    let Some(model) = def.model else {
        return Err("inline fields are declared with `f.inline_related` on a model resource".to_owned());
    };
    let short = model.name.rsplit("::").next().unwrap_or(model.name);
    if let Some(target) = &def.target {
        return match rt.resource(target) {
            Some(child) if child.store().model_type() == Some(model.id) => Ok(child),
            Some(_) => Err(format!("`.target(\"{target}\")` isn't a resource of `{short}`")),
            None => Err(format!("`.target(\"{target}\")` isn't a resource on this panel")),
        };
    }
    let mut found = rt
        .resources()
        .iter()
        .filter(|res| res.store().model_type() == Some(model.id));
    match (found.next(), found.next()) {
        (Some(child), None) => Ok(child),
        (None, _) => Err(format!("`{short}` isn't registered as a resource on this panel")),
        (Some(_), Some(_)) => Err(format!(
            "`{short}` has several resources on this panel; name one with `.target(\"slug\")`"
        )),
    }
}

/// Whether some field of `child` names `name` in one of its conditions.
fn controls(child: &dyn ErasedResource, name: &str) -> bool {
    child
        .fields()
        .iter()
        .flat_map(FieldDef::conditions)
        .any(|(_, when)| crate::fields::when::controllers(when).contains(&name))
}

/// Whether some field of `child` is scoped by `name` (`.scoped_by(name, ..)`).
fn scopes(child: &dyn ErasedResource, name: &str) -> bool {
    child.fields().iter().any(|field| {
        field
            .relatable
            .as_ref()
            .and_then(|relatable| relatable.scoped_by.as_ref())
            .is_some_and(|scoped| scoped.parent == name)
    })
}

/// Whether a row may write `field` on create or on update. Its read and write roles need no role
/// in common: an actor holds several, so separate lists are each met by one of them.
fn writable_on_some_op(field: &FieldDef) -> bool {
    !field.hide_on_create || !(field.hide_on_update || field.read_only_on_update)
}

/// Whether `field` takes its choices from another field (`.scoped_by(..)`).
fn scoped(field: &FieldDef) -> bool {
    field
        .relatable
        .as_ref()
        .is_some_and(|relatable| relatable.scoped_by.is_some())
}

impl PanelRuntime {
    /// Every problem of `res`'s inline fields, each a sentence starting with the field.
    pub(super) fn inline_problems(&self, res: &dyn ErasedResource) -> Vec<String> {
        let mut problems = Vec::new();
        let inline: Vec<(&FieldDef, &InlineDef)> = res
            .fields()
            .iter()
            .filter_map(|field| match &field.kind {
                FieldType::Inline(def) => Some((field, &**def)),
                _ => None,
            })
            .collect();
        // One level deep, the parent side: a resource that is some inline field's child has none itself.
        let is_child = |slug: &str| {
            self.resources().iter().any(|other| {
                other
                    .fields()
                    .iter()
                    .any(|field| matches!(&field.kind, FieldType::Inline(def) if def.child == slug))
            })
        };
        let mut models = Vec::new();
        for (field, def) in &inline {
            let name = &field.name;
            let mut push = |problem: String| problems.push(format!("inline field `{name}`: {problem}"));
            if res.model_info().is_none() {
                push("inline fields are declared with `f.inline_related` on a model resource".to_owned());
                continue;
            }
            // The field itself: not a list or export column, not conditional.
            if field.show_in_list
                || field.list_optional
                || res
                    .list_columns()
                    .is_some_and(|columns| columns.iter().any(|c| c == name))
            {
                push("it can't be a list column".to_owned());
            }
            if res
                .export_columns()
                .is_some_and(|columns| columns.iter().any(|c| c == name))
            {
                push("it can't be an export column".to_owned());
            }
            if field.is_conditional() || controls(res, name) {
                push("it can't be conditional or control a condition".to_owned());
            }
            // The row limit.
            if !(1..=InlineDef::MAX_ITEMS).contains(&def.max_items) {
                push(format!(
                    "`.max_items(..)` is 1 to {}, not {}",
                    InlineDef::MAX_ITEMS,
                    def.max_items
                ));
            }
            // The child resource.
            let child = match child_of(self, def) {
                Ok(child) => child.as_ref(),
                Err(problem) => {
                    push(problem);
                    continue;
                }
            };
            let slug = res.slug();
            let child_slug = child.slug();
            // One inline field per child model.
            if let Some(model) = def.model {
                if models.contains(&model.id) {
                    push(format!("another inline field of `{slug}` already edits `{child_slug}`"));
                }
                models.push(model.id);
            }
            // One write: both model resources on the default connection.
            let default_connection =
                |res: &dyn ErasedResource| res.atomic_store().is_some() && res.store().db_connection() == Some(None);
            if !default_connection(res) || !default_connection(child) {
                push(format!(
                    "`{slug}` and `{child_slug}` must both be model resources on the default connection to share one write"
                ));
            }
            // One level deep: not its own child, and a child without inline fields.
            if child_slug == slug {
                push("a resource can't be its own inline child".to_owned());
            }
            if child.fields().iter().any(|f| matches!(f.kind, FieldType::Inline(_))) {
                push(format!(
                    "`{child_slug}` has inline fields itself; inline rows are one level deep"
                ));
            }
            if is_child(slug) {
                push(format!(
                    "`{slug}` is another resource's inline child; inline rows are one level deep"
                ));
            }
            let key = child.id_field();
            // The foreign key: the child's relation to this resource.
            match child.field(&def.fk) {
                None => push(format!("`{}` isn't a field of `{child_slug}`", def.fk)),
                Some(fk) => {
                    if fk.relation().is_none_or(|relation| relation.target_resource != slug) || fk.computed {
                        push(format!("`{}` isn't a relation to `{slug}`", def.fk));
                    }
                    if fk.name == key {
                        push(format!("`{}` is the key of `{child_slug}`", def.fk));
                    }
                    if fk.server.is_some() {
                        push(format!("`{}` is a server value; the inline write sets it", def.fk));
                    }
                    if def.fields.contains(&def.fk) {
                        push(format!(
                            "`.fields(..)` names the foreign key `{}`; the inline write sets it",
                            def.fk
                        ));
                    }
                }
            }
            // The order column.
            if let Some(order_by) = &def.order_by {
                match child.field(order_by) {
                    None => push(format!(
                        "`.order_by(..)` names `{order_by}`, which isn't a field of `{child_slug}`"
                    )),
                    Some(column) => {
                        let why = if column.name == key {
                            Some("is the key")
                        } else if column.name == def.fk {
                            Some("is the foreign key")
                        } else if column.kind != FieldType::Integer {
                            Some("isn't an integer column")
                        } else if column.computed || column.is_relation_derived() {
                            Some("isn't a stored column")
                        } else if column.read_only {
                            Some("is read-only")
                        } else if column.server.is_some() {
                            Some("is a server value")
                        } else if column.is_conditional() || controls(child, order_by) {
                            Some("has or controls a condition")
                        } else if def.fields.contains(order_by) {
                            Some("is also in `.fields(..)`")
                        } else if column
                            .rules
                            .iter()
                            .any(|rule| matches!(rule.rule, Rule::Unique { .. } | Rule::UniqueWithin { .. }))
                        {
                            Some("has a `unique` rule, which renumbering would trip")
                        } else {
                            None
                        };
                        if let Some(why) = why {
                            push(format!("`.order_by(..)` names `{order_by}`, which {why}"));
                        }
                    }
                }
            }
            // A child ordered within its parent takes its positions from the form: appended one
            // by one, a new parent's rows would be counted in no partition, its key not written yet.
            if let Some(reorder) = child.reorder()
                && reorder.within.as_deref() == Some(def.fk.as_str())
                && def.order_by.as_deref() != Some(reorder.column.as_str())
            {
                push(format!(
                    "`{child_slug}` is reorderable within `{}`, so the inline field must declare `.order_by({})`",
                    def.fk, reorder.column
                ));
            }
            // The columns a row edits.
            if def.fields.is_empty() || def.fields.len() > InlineDef::MAX_FIELDS {
                push(format!(
                    "a row edits 1 to {} columns, not {}",
                    InlineDef::MAX_FIELDS,
                    def.fields.len()
                ));
            }
            for (index, column) in def.fields.iter().enumerate() {
                if def.fields[..index].contains(column) {
                    push(format!("`.fields(..)` names `{column}` twice"));
                    continue;
                }
                let Some(child_field) = child.field(column) else {
                    push(format!("`{column}` isn't a field of `{child_slug}`"));
                    continue;
                };
                let why = if *column == key {
                    Some("is the key".to_owned())
                } else if child_field.computed || child_field.is_relation_derived() {
                    Some("isn't a stored column".to_owned())
                } else if let Err(kind) = allowed_kind(&child_field.kind) {
                    Some(format!("is {kind}, which a row can't edit"))
                } else if child_field.display == Some(Display::Markdown) {
                    Some("is markdown, which a row can't edit".to_owned())
                } else if child_field.is_write_only() {
                    Some("is write-only".to_owned())
                } else if child_field.read_only || child_field.is_stamped() || !writable_on_some_op(child_field) {
                    Some("isn't writable".to_owned())
                } else if child_field.dependent.is_some()
                    || child
                        .fields()
                        .iter()
                        .any(|f| f.dependent.as_ref().is_some_and(|p| p.reads.contains(&column.as_str())))
                {
                    Some("uses dependent options, which inline rows cannot evaluate".to_owned())
                } else if child_field.is_conditional() {
                    Some("has a condition, which a row can't evaluate".to_owned())
                } else if controls(child, column) {
                    Some("controls a condition, which a row can't evaluate".to_owned())
                } else if scopes(child, column) {
                    Some("scopes another field's choices (`scoped_by`), which a row can't evaluate".to_owned())
                } else if scoped(child_field) {
                    Some("takes its choices from another field (`scoped_by`), which a row can't evaluate".to_owned())
                } else {
                    None
                };
                if let Some(why) = why {
                    push(format!("`{column}` {why}"));
                }
            }
            // A generated child key, and every column the child's create requires covered.
            if child.field(key).is_some_and(|key| !key.read_only) {
                push(format!(
                    "`{child_slug}`'s key is supplied by the caller; a child's key must be generated"
                ));
            }
            for required in child
                .fields()
                .iter()
                .filter(|f| f.required && f.visible_when.is_none() && f.name != key)
            {
                let covered = def.fields.contains(&required.name)
                    || required.filled_by_server(crate::schema::WriteOp::Create)
                    || required.name == def.fk
                    || def.order_by.as_ref() == Some(&required.name);
                if !covered {
                    push(format!(
                        "`{child_slug}` requires `{}` on create; add it to `.fields(..)` or fill it on the server",
                        required.name
                    ));
                }
            }
            // Tenancy: both bound to the same kind of tenant, or neither.
            let tenant = |res: &dyn ErasedResource| match res.declared_tenancy() {
                crate::tenancy::Declared::Column { kind, .. } => Some(kind),
                _ => None,
            };
            match (tenant(res), tenant(child)) {
                (Some(parent), Some(child)) if parent != child => {
                    push(format!(
                        "`{slug}` and `{child_slug}` have tenant columns of different kinds"
                    ));
                }
                (Some(_), None) => push(format!(
                    "`{slug}` is tenant-bound and `{child_slug}` isn't; both or neither must be"
                )),
                (None, Some(_)) => push(format!(
                    "`{child_slug}` is tenant-bound and `{slug}` isn't; both or neither must be"
                )),
                _ => {}
            }
        }
        problems
    }
}
