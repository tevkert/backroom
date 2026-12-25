//! Declaration errors and protection across registrations of the same table.

use super::*;

/// Whether a field is writable on update by some caller.
fn update_writable(field: &FieldDef) -> bool {
    let server_owned = matches!(
        field.server,
        Some(ServerValue::SetOnCreate | ServerValue::SetOnSave | ServerValue::ActorKey { overridable: false, .. })
    );
    !(field.read_only || field.read_only_on_update || server_owned || field.computed)
}

/// Whether a field gets a server value on update.
fn written_on_update(field: &FieldDef) -> bool {
    matches!(
        field.server,
        Some(
            ServerValue::SetOnSave
                | ServerValue::ActorKey {
                    on: crate::schema::ActorKeyOn::Save,
                    ..
                }
        )
    )
}

/// The resource-level problems of `res`'s transitions.
pub(crate) fn problems(res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    let transitions = res.transitions();
    if transitions.is_empty() {
        return problems;
    }
    let mut columns = BTreeSet::new();
    let mut actions = BTreeSet::new();
    for transition in transitions {
        let column = transition.column;
        if !columns.insert(column) {
            problems.push(format!("`{column}` has two `transitions(..)` declarations; keep one"));
        }
        if let Some(why) = column_problem(res, column) {
            problems.push(format!("the transition column `{column}` {why}"));
            continue;
        }
        let field = res.field(column);
        for edge in &transition.edges {
            let name = edge.action;
            if !actions.insert(name) {
                problems.push(format!(
                    "the action `{name}` is bound to a transition twice; bind it once"
                ));
            }
            for problem in &edge.problems {
                problems.push(format!("the transition of `{name}`: {problem}"));
            }
            match res
                .actions()
                .iter()
                .find(|action| action.name() == name && action.builtin().is_none() && action.import_stage().is_none())
            {
                None => problems.push(format!(
                    "the transition names the action `{name}`, which isn't in this resource's `actions()`"
                )),
                Some(action) => {
                    if let Some(why) = action_problem(action.as_ref()) {
                        problems.push(format!("the action `{name}` can't be bound to a transition: {why}"));
                    }
                }
            }
            if edge.from.is_empty() {
                problems.push(format!(
                    "the transition of `{name}` has no source; add `.from(..)`, `.from_null()` or `.from_actor()`"
                ));
            }
            if edge.to.len() != 1 {
                problems.push(format!(
                    "the transition of `{name}` needs exactly one destination: `.to(..)`, `.to_null()` or `.to_actor()`"
                ));
                continue;
            }
            let to = edge.destination();
            if edge.from.contains(to) {
                problems.push(format!("the transition of `{name}` moves from where it moves to"));
            }
            let nullable = field.is_some_and(|field| field.nullable);
            if !nullable && (edge.from.contains(&Endpoint::Null) || to == &Endpoint::Null) {
                problems.push(format!(
                    "the transition of `{name}` names an empty value, but `{column}` isn't nullable"
                ));
            }
            if edge.involves_actor()
                && !field.is_some_and(|field| {
                    matches!(
                        field.kind,
                        FieldType::Integer | FieldType::Uuid | FieldType::String | FieldType::Relation(_)
                    )
                })
            {
                problems.push(format!(
                    "the transition of `{name}` names the actor, which needs an integer, UUID, string or relation key column"
                ));
            }
            if let Some(field) = field {
                // A row may still hold a blank from before the field was required, and a transition
                // may move it out of there.
                let mut source = field.clone();
                source.required = false;
                let ends = edge.from.iter().map(|from| (&source, from));
                for (field, endpoint) in ends.chain(edge.to.iter().map(|to| (field, to))) {
                    let value = match endpoint {
                        Endpoint::Value(value) => value,
                        // Required text has no empty state to move to. Another required column may
                        // be cleared this way: a claim queue's release clears its assignee.
                        Endpoint::Null if nullable && field.refuses_blank() => &serde_json::Value::Null,
                        Endpoint::Null | Endpoint::Actor => continue,
                    };
                    let refused = crate::security::enforce::check_value(field, crate::schema::WriteOp::Update, value)
                        .err()
                        .map(|text| text.english().to_owned());
                    if let Some(why) = refused {
                        problems.push(format!(
                            "the transition of `{name}` names the value {value}, which `{column}` refuses: {why}"
                        ));
                    }
                }
            }
        }
    }
    problems
}

/// Why `column` of `res` can't carry transitions.
fn column_problem(res: &dyn ErasedResource, column: &str) -> Option<String> {
    let Some(field) = res.field(column) else {
        return Some("isn't a field of the resource".to_owned());
    };
    if column == res.id_field() {
        return Some("is the key".to_owned());
    }
    if res.declared_tenancy().column() == Some(column) {
        return Some("is the tenant column".to_owned());
    }
    if res.store().soft_delete_column() == Some(column) {
        return Some("is the soft-delete column".to_owned());
    }
    if res.reorder().is_some_and(|reorder| reorder.column == column) {
        return Some("is the reorder column".to_owned());
    }
    if matches!(column, "created_at" | "updated_at") || field.stamp {
        return Some("is a timestamp the model manages".to_owned());
    }
    if field.computed || field.is_relation_derived() {
        return Some("is computed or relation-derived".to_owned());
    }
    if field.file_meta_of.is_some() {
        return Some("holds a file's stored name or size, which only its uploads set".to_owned());
    }
    if !matches!(
        field.kind,
        FieldType::Enum(_)
            | FieldType::String
            | FieldType::Integer
            | FieldType::Bool
            | FieldType::Uuid
            | FieldType::Relation(_)
    ) {
        return Some(
            "isn't an enum, string, integer, boolean, UUID or relation key column, whose values compare exactly"
                .to_owned(),
        );
    }
    if field.opened {
        return Some("is opened with `.writable()`; only its actions may change it".to_owned());
    }
    if update_writable(field) || field.editable_on_index {
        return Some(
            "is writable on update; make it `read_only()` or `read_only_on_update()`, so only its actions change it"
                .to_owned(),
        );
    }
    if written_on_update(field) {
        return Some("gets a server value on every save; only its actions may change it".to_owned());
    }
    None
}

/// Why `action` can't be bound.
fn action_problem(action: &dyn ErasedAction) -> Option<&'static str> {
    if action.target() == crate::action::ActionTarget::Standalone {
        return Some("it is standalone (it has no records to move)");
    }
    if action.side_effect() == crate::action::SideEffect::ReadOnly {
        return Some("it is read-only");
    }
    if action.reveals() {
        return Some("it reveals a secret");
    }
    if action.instant() {
        return Some("it is instant, and a transition shows a preview");
    }
    None
}

/// Panel-level checks over every registration of a table, in every panel: an inline `order_by`
/// column of a child that is bound, and another registration that writes a bound column. Fills
/// each registration's protected columns.
pub(crate) fn check_tables(registry: &crate::panels::PanelRegistry, default_connection: &str) -> Vec<String> {
    let identity = |res: &Arc<dyn ErasedResource>| {
        res.store()
            .table_identity()
            .map(|table| crate::tenancy::same_table(&table, default_connection).to_lowercase())
    };
    // table -> (bound column -> the resource that binds it)
    let mut bound: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for rt in registry.iter() {
        for res in rt.resources() {
            let Some(table) = identity(res) else {
                continue;
            };
            for transition in res.transitions() {
                bound
                    .entry(table.clone())
                    .or_default()
                    .entry(transition.column.to_owned())
                    .or_insert_with(|| res.slug().to_owned());
            }
        }
    }
    let mut problems = Vec::new();
    for rt in registry.iter() {
        for res in rt.resources() {
            // An inline field orders its child rows itself.
            for field in res.fields() {
                if let FieldType::Inline(def) = &field.kind
                    && let Some(order_by) = &def.order_by
                    && let Some(child) = rt.resource(&def.child)
                    && identity(child)
                        .and_then(|table| bound.get(&table))
                        .is_some_and(|columns| columns.contains_key(order_by))
                {
                    problems.push(format!(
                        "`{}`: the inline field `{}` orders `{}` by `{order_by}`, which is a transition column; \
                         only its actions may change it",
                        res.slug(),
                        field.name,
                        def.child
                    ));
                }
            }
            let Some(table) = identity(res) else {
                continue;
            };
            let Some(columns) = bound.get(&table) else {
                continue;
            };
            if let Some(cell) = res.protected_cell() {
                let _ = cell.set(columns.keys().cloned().collect());
            }
            // Transition actions update the column directly. They bypass validation
            // of both the new value and selections that depend on it.
            for field in res.fields() {
                if let Some(provider) = &field.dependent {
                    if columns.contains_key(&field.name) {
                        problems.push(format!(
                            "`{}`: transition column `{}` cannot have dependent choices",
                            res.slug(),
                            field.name
                        ));
                    }
                    for &column in &provider.reads {
                        if columns.contains_key(column) {
                            problems.push(format!(
                                "`{}`: dependent choices for `{}` cannot depend on transition column `{column}`",
                                res.slug(),
                                field.name
                            ));
                        }
                    }
                }
            }
            for (column, owner) in columns {
                if res.transitions().iter().any(|transition| transition.column == column) {
                    continue;
                }
                if res.reorder().is_some_and(|r| r.column == *column)
                    || res.store().soft_delete_column() == Some(column.as_str())
                    || res.field(column).is_some_and(|field| {
                        field.opened || update_writable(field) || field.editable_on_index || written_on_update(field)
                    })
                {
                    problems.push(format!(
                        "`{}` writes `{column}` on update, but `{owner}` binds it to transitions on the same table; \
                         make it `read_only()` there too",
                        res.slug()
                    ));
                }
            }
        }
    }
    problems
}
