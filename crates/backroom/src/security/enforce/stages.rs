//! The locked write pipeline's later stages: upload tokens, conditional fields, relation writes and
//! file bookkeeping.

use super::*;

/// On an update, a triggered conditional field whose condition reads a
/// stored value (the body omits a controller) or whose stored value decides a clear or a `422`
/// (`clear_when_hidden`, `required`) needs `Op::Get` and the field reads of every controller and,
/// when sent, cleared or required, of the field itself. A body that sends a
/// `readonly_when` field needs them for its controllers, even when every controller is sent; one
/// that touches a `required_when` field or a controller of it needs them for the controllers and
/// the field. Decided from the body's keys only, so the refusal is the same whatever the row
/// holds. `Ok(true)` when the rule applied (the row read then takes `Get`'s scope too).
pub(super) async fn condition_authority(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    submitted: &Row,
) -> BackroomResult<bool> {
    let actor = &ctx.actor;
    let mut applies = false;
    let mut lacking = false;
    let mut named = std::collections::BTreeSet::new();
    for x in res.fields() {
        for (which, condition) in x.conditions() {
            let controllers = crate::fields::when::controllers(condition);
            let sent = submitted.contains_key(&x.name);
            let touched = controllers.iter().any(|controller| submitted.contains_key(*controller));
            // Whether the rule applies, and whether it needs the field's own read.
            let needs_self = match which {
                "visible_when" => {
                    if !sent && !touched {
                        continue;
                    }
                    let omits = controllers
                        .iter()
                        .any(|controller| !submitted.contains_key(*controller));
                    let decides = x.clear_when_hidden || x.required;
                    if !omits && !decides {
                        continue;
                    }
                    sent || decides
                }
                "readonly_when" if sent => false,
                "required_when" if sent || touched => true,
                _ => continue,
            };
            applies = true;
            for controller in &controllers {
                if submitted.contains_key(*controller) {
                    named.insert((*controller).to_owned());
                }
                if !res.field(controller).is_some_and(|field| can_read_field(actor, field)) {
                    lacking = true;
                }
            }
            if sent {
                named.insert(x.name.clone());
            }
            if needs_self && !can_read_field(actor, x) {
                lacking = true;
            }
        }
    }
    // A body that sends a `scoped_by` parent column and not the field keeps the stored
    // key, which must then fit: it needs the reads of both, named by what was sent. One that sends
    // the field and not its parent is checked against the stored parent, which it then needs to
    // read (else whether the key fits would tell the parent).
    for x in res.fields().iter().filter(|x| crate::relations::writable::declared(x)) {
        let Some(parent) = crate::relations::writable::parent(x) else {
            continue;
        };
        let parent_readable = res.field(parent).is_some_and(|field| can_read_field(actor, field));
        match (submitted.contains_key(parent), submitted.contains_key(&x.name)) {
            (true, false) => {
                applies = true;
                named.insert(parent.to_owned());
                if !can_read_field(actor, x) || !parent_readable {
                    lacking = true;
                }
            }
            (false, true) => {
                applies = true;
                named.insert(x.name.clone());
                if !parent_readable {
                    lacking = true;
                }
            }
            _ => {}
        }
    }
    for target in res.fields() {
        let Some(p) = &target.dependent else { continue };
        let group = || std::iter::once(target.name.as_str()).chain(p.reads.iter().copied());
        if group().any(|n| submitted.contains_key(n)) && group().any(|n| !submitted.contains_key(n)) {
            applies = true;
            lacking |= group().any(|n| !res.field(n).is_some_and(|f| can_read_field(actor, f)));
        }
    }
    if !applies {
        return Ok(false);
    }
    if !lacking {
        match authorize(res, ctx, Op::Get).await {
            Ok(_) => {}
            Err(error) if error.is_forbidden() => lacking = true,
            Err(error) => return Err(error),
        }
    }
    if !lacking {
        return Ok(true);
    }
    Err(if named.is_empty() {
        BackroomError::Forbidden(msg!("refusal.controller_field"))
    } else {
        BackroomError::ForbiddenFields {
            message: msg!("refusal.controller_field"),
            fields: named
                .into_iter()
                .map(|name| (name, vec![msg!("refusal.controller_field")]))
                .collect(),
        }
    })
}

/// Consumes upload tokens into `write_data` and the effective row, recording what it
/// consumed in `carry`.
#[allow(clippy::too_many_arguments)]
pub(super) async fn w6_tokens(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
    write_data: &mut Row,
    effective: &mut Row,
    carry: &mut WriteCarry,
    dry: bool,
) -> BackroomResult<()> {
    // Token consumption works the same on create and update (only a stored name's cap differs).
    // A dry run checks them without consuming them.
    crate::files::write::consume(rt, ctx, res, write_data, effective, op, &mut carry.files, dry).await
}

/// For each triggered conditional field (every one on create, on update one
/// whose field or a controller the body sends), on the effective row: a value sent while hidden is
/// `422`; `clear_when_hidden` writes `null` into `write_data` and the effective row (refused with
/// the `403` when the actor can't write the field); a shown required field must have a value.
/// `carry` records cleared and required fields for the final check. Then
/// `readonly_when` and `required_when` ([`w7_writes`]).
#[allow(clippy::unused_async, clippy::too_many_arguments)]
pub(super) async fn w7_conditions(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
    submitted: &Row,
    before: Option<&Row>,
    readable: Option<&Value>,
    write_data: &mut Row,
    effective: &mut Row,
    carry: &mut WriteCarry,
) -> BackroomResult<()> {
    use crate::fields::when;

    let field = |name: &str| res.field(name);
    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    if let (Some(stored), Some(visible)) = (before, readable) {
        for x in res.fields() {
            for (kind, condition) in x.conditions() {
                let controllers = when::controllers(condition);
                let touched = submitted.contains_key(&x.name)
                    || (kind != "readonly_when" && controllers.iter().any(|c| submitted.contains_key(*c)));
                // Only read-only conditions use the stored value even when
                // the caller supplies a replacement for the masked link.
                if touched
                    && controllers.iter().any(|c| {
                        (kind == "readonly_when" || !submitted.contains_key(*c)) && stored.get(*c) != visible.get(*c)
                    })
                {
                    return Err(BackroomError::Forbidden(msg!("refusal.controller_field")));
                }
            }
        }
    }
    let mut refused = Vec::new();
    for x in res.fields() {
        let x = &*when::resolved(ctx, res.fields(), x);
        let Some(condition) = &x.visible_when else {
            continue;
        };
        let triggered = op == WriteOp::Create
            || submitted.contains_key(&x.name)
            || when::controllers(condition)
                .iter()
                .any(|controller| submitted.contains_key(*controller));
        if !triggered {
            continue;
        }
        match when::holds(condition, &field, effective) {
            Err(controller) => {
                let messages = errors.entry(controller).or_default();
                if messages.is_empty() {
                    messages.push(when::INVALID_OPERAND.into());
                }
            }
            Ok(false) => {
                if submitted.get(&x.name).is_some_and(|value| !value.is_null()) {
                    errors
                        .entry(x.name.clone())
                        .or_default()
                        .push(when::hidden_message(condition, &field).into());
                } else if x.clear_when_hidden && effective.get(&x.name).is_some_and(|value| !value.is_null()) {
                    if !can_write_field_on(&ctx.actor, x, op) {
                        refused.push(x.name.clone());
                        continue;
                    }
                    write_data.insert(x.name.clone(), Value::Null);
                    effective.insert(x.name.clone(), Value::Null);
                    carry.cleared.push(x.name.clone());
                }
            }
            Ok(true) if x.required => {
                if effective
                    .get(&x.name)
                    .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
                {
                    errors.entry(x.name.clone()).or_default().push(msg!("rule.required"));
                } else {
                    carry.required_set.push(x.name.clone());
                }
            }
            Ok(true) => {}
        }
    }
    let visible = |field: &FieldDef| {
        can_read_field(&ctx.actor, field)
            && readable.is_some_and(|row| row.get(&field.name) == before.and_then(|stored| stored.get(&field.name)))
    };
    w7_writes(
        Some(ctx),
        res,
        submitted,
        before,
        effective,
        carry,
        &mut errors,
        &visible,
    );
    #[cfg(feature = "testing")]
    if res.fields().iter().any(FieldDef::is_conditional) {
        crate::testing::write_step(crate::testing::WriteStep::Cleared(carry.cleared.clone()));
    }
    if !refused.is_empty() {
        return Err(forbidden_fields(res, refused));
    }
    if !errors.is_empty() {
        return Err(BackroomError::Validation {
            message: invalid_message(),
            fields: errors,
        });
    }
    Ok(())
}

/// Evaluate write conditions (`before` is the stored row on update), adding to `errors`.
/// - `readonly_when`: on update, while the clause holds on the stored row `before`, a sent
///   value that differs from the stored one is `422` "Read-only while …"; such a field goes into
///   `carry.readonly_held` for the final check whether or not it was sent. On create, while the clause holds on
///   the effective row, a sent value other than the field's default is the same `422`.
/// - `required_when`: on create, or on an update that touches the field or changes a
///   controller from its stored value, a field whose clause (and `visible_when`, if any) holds on
///   the effective row needs a value (`rule.required`); a set one goes into `carry.required_set`.
#[allow(clippy::too_many_arguments)]
fn w7_writes(
    ctx: Option<&AdminContext>,
    res: &dyn ErasedResource,
    submitted: &Row,
    before: Option<&Row>,
    effective: &Row,
    carry: &mut WriteCarry,
    errors: &mut std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
    visible: &impl Fn(&FieldDef) -> bool,
) {
    use crate::fields::when;

    let field = |name: &str| res.field(name);
    let invalid = |errors: &mut std::collections::BTreeMap<String, Vec<crate::i18n::Text>>, controller: String| {
        let messages = errors.entry(controller).or_default();
        if messages.is_empty() {
            messages.push(when::INVALID_OPERAND.into());
        }
    };
    for x in res.fields() {
        let resolved = ctx.map(|c| when::resolved(c, res.fields(), x));
        let x = resolved.as_deref().unwrap_or(x);
        if let Some(condition) = &x.readonly_when {
            let (row, baseline) = match before {
                Some(stored) => (stored, stored.get(&x.name)),
                None => (effective, x.default.as_ref()),
            };
            match when::holds(condition, &field, row) {
                // A stored controller outside its domain: the field stays as stored.
                Err(controller) if before.is_some() => {
                    carry.readonly_held.push(x.name.clone());
                    if submitted.contains_key(&x.name)
                        && ((before.is_some() && !visible(x))
                            || stored_form(x, submitted.get(&x.name)) != stored_form(x, baseline))
                    {
                        invalid(errors, controller);
                    }
                }
                Err(controller) => invalid(errors, controller),
                Ok(true) => {
                    if before.is_some() {
                        carry.readonly_held.push(x.name.clone());
                    }
                    if submitted.contains_key(&x.name)
                        && ((before.is_some() && !visible(x))
                            || stored_form(x, submitted.get(&x.name)) != stored_form(x, baseline))
                    {
                        errors
                            .entry(x.name.clone())
                            .or_default()
                            .push(when::readonly_message(condition, &field).into());
                    }
                }
                Ok(false) => {}
            }
        }
        if let Some(condition) = &x.required_when {
            let triggered = match before {
                None => true,
                Some(stored) => {
                    submitted.contains_key(&x.name)
                        || when::controllers(condition).into_iter().any(|controller| {
                            submitted.contains_key(controller)
                                && field(controller).is_some_and(|c| {
                                    !visible(c)
                                        || stored_form(c, submitted.get(controller))
                                            != stored_form(c, stored.get(controller))
                                })
                        })
                }
            };
            if !triggered {
                continue;
            }
            let shown = x
                .visible_when
                .as_ref()
                .map_or(Ok(true), |visible| when::holds(visible, &field, effective));
            match shown.and_then(|shown| Ok(shown && when::holds(condition, &field, effective)?)) {
                Err(controller) => invalid(errors, controller),
                Ok(true) if when::is_empty(effective.get(&x.name)) => {
                    errors.entry(x.name.clone()).or_default().push(msg!("rule.required"));
                }
                Ok(true) => carry.required_set.push(x.name.clone()),
                Ok(false) => {}
            }
        }
    }
}

/// A value as its column stores it, decoded into the Rust type backroom
/// maps the field's kind to, and back to JSON, so `1` and `1.0` for a float, or two spellings of
/// one instant, compare equal. A value that doesn't decode is compared as it is.
pub(super) fn stored_form(field: &FieldDef, value: Option<&Value>) -> Value {
    fn through<T: serde::de::DeserializeOwned + serde::Serialize>(value: &Value) -> Option<Value> {
        serde_json::from_value::<T>(value.clone())
            .ok()
            .and_then(|typed| serde_json::to_value(typed).ok())
    }
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Value::Null;
    };
    let normal = match &field.kind {
        FieldType::Integer => value
            .as_i64()
            .map(Value::from)
            .or_else(|| value.as_u64().map(Value::from)),
        // Decode at the model's precision before comparing with the reread row.
        FieldType::Float if field.single_precision => serde_json::from_value::<f32>(value.clone())
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| Value::from(f64::from(v))),
        FieldType::Float => value.as_f64().map(Value::from),
        FieldType::Timestamp => through::<laravel::time::Timestamp>(value),
        FieldType::Date => through::<laravel::time::civil::Date>(value),
        FieldType::Time => through::<laravel::time::civil::Time>(value),
        FieldType::DateTime => through::<laravel::time::civil::DateTime>(value),
        FieldType::Uuid => through::<uuid::Uuid>(value),
        // Drivers can read the same amount back with a different scale. Ignore
        // trailing zeros for equality only, keeping every significant digit.
        FieldType::Decimal => serde_json::from_value::<laravel::numeric::Decimal>(value.clone())
            .ok()
            .map(|amount| Value::String(amount.normalized().to_string())),
        _ => None,
    };
    normal.unwrap_or_else(|| value.clone())
}

/// Each declared belongs-to field's key, when written (a create's default
/// included) or retained by a body that sends its `scoped_by` parent column, must be in
/// `eligible_for_write` under the effective controller: `422 rule.relation_invalid` for a written
/// key (the same whether the target is hidden, out of scope or mismatched), "No longer fits …"
/// for a retained one. A `null` key passes.
pub(super) async fn relation_writes(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    submitted: &Row,
    before: Option<&Row>,
    effective: &Row,
) -> BackroomResult<()> {
    use crate::relations::writable;

    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for field in res.fields().iter().filter(|field| writable::declared(field)) {
        let written = submitted.contains_key(&field.name);
        let parent = writable::parent(field);
        let retained = !written && before.is_some() && parent.is_some_and(|parent| submitted.contains_key(parent));
        if !(written || retained || before.is_none()) {
            continue;
        }
        let Some(key) = effective.get(&field.name).filter(|key| !key.is_null()) else {
            continue;
        };
        if writable::eligible(rt, ctx, field, writable::controller(field, effective), key).await? {
            continue;
        }
        let message = match parent.and_then(|parent| res.field(parent)).filter(|_| retained) {
            Some(parent) => msg!("rule.no_longer_fits", parent = parent.label.clone()),
            None => msg!("rule.relation_invalid"),
        };
        errors.entry(field.name.clone()).or_default().push(message);
    }
    invalid_unless_empty(errors)
}

/// After all hooks, a declared belongs-to field whose final key or controller
/// differs from the stored row (every one on create) must still be eligible, else `422
/// rule.changed_while_saving`, keyed on the fields the actor reads when the final row is
/// `readable`.
pub(super) async fn w10_relations(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    before: Option<&Value>,
    final_row: &Value,
    readable: bool,
) -> BackroomResult<()> {
    use crate::relations::writable;

    let Some(row) = final_row.as_object() else {
        return Ok(());
    };
    let mut changed = Vec::new();
    for field in res.fields().iter().filter(|field| writable::declared(field)) {
        let moved = |name: &str| {
            res.field(name).is_none_or(|column| {
                stored_form(column, before.and_then(|before| before.get(name))) != stored_form(column, row.get(name))
            })
        };
        if before.is_some() && !moved(&field.name) && writable::parent(field).is_none_or(|parent| !moved(parent)) {
            continue;
        }
        let Some(key) = row.get(&field.name).filter(|key| !key.is_null()) else {
            continue;
        };
        if !writable::eligible(rt, ctx, field, writable::controller(field, row), key).await? {
            changed.push(field);
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    let fields = changed
        .into_iter()
        .filter(|field| readable && can_read_field(&ctx.actor, field))
        .map(|field| (field.name.clone(), vec![msg!("rule.changed_while_saving")]))
        .collect();
    Err(BackroomError::Validation {
        message: invalid_message(),
        fields,
    })
}

/// [`w10_relations`] on a store that isn't atomic (`create_unlocked`, `update_unlocked`): the row
/// `id` re-read in the write's transaction after the hooks, readable when the actor's `Get` scope
/// holds it.
///
/// # Errors
///
/// As [`w10_relations`], or the store's error.
pub(super) async fn w10_relations_unlocked(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    before: Option<&Value>,
    id: &str,
) -> BackroomResult<()> {
    if !res.fields().iter().any(crate::relations::writable::declared) {
        return Ok(());
    }
    let Some(final_row) = res.store().get(ctx, id.to_owned(), None).await? else {
        return Ok(());
    };
    let readable = match authorize(res, ctx, Op::Get).await {
        Ok(scope) => res.store().get(ctx, id.to_owned(), scope).await?.is_some(),
        Err(error) if error.is_forbidden() => false,
        Err(error) => return Err(error),
    };
    w10_relations(rt, ctx, res, before, &final_row, readable).await
}

/// The `readonly_when` fields whose clause holds on `stored` (or can't be decided
/// there), for the delta-only branch's final check.
pub(super) fn readonly_held(ctx: &AdminContext, res: &dyn ErasedResource, stored: &Row) -> Vec<String> {
    let field = |name: &str| res.field(name);
    res.fields()
        .iter()
        .filter(|x| {
            crate::fields::when::resolved(ctx, res.fields(), x)
                .readonly_when
                .as_ref()
                .is_some_and(|when| crate::fields::when::holds(when, &field, stored).unwrap_or(true))
        })
        .map(|x| x.name.clone())
        .collect()
}

/// Check that controllers are unchanged between `reference` (the initial
/// effective row, or the delta-only branch's locked `before`) and the final row, compared in their
/// stored form. A change is `Internal` (`"Server error."`), naming no field; the sentence goes to
/// the server log only.
pub(super) fn w10_controllers(res: &dyn ErasedResource, reference: &Row, final_row: &Value) -> BackroomResult<()> {
    let controllers: std::collections::BTreeSet<&str> = res
        .fields()
        .iter()
        .flat_map(FieldDef::conditions)
        .flat_map(|(_, when)| crate::fields::when::controllers(when))
        .collect();
    for name in controllers {
        let Some(field) = res.field(name) else { continue };
        if stored_form(field, reference.get(name)) != stored_form(field, final_row.get(name)) {
            return Err(BackroomError::Internal(format!(
                "the database changed a form condition while saving: `{}.{name}`",
                res.slug()
            )));
        }
    }
    Ok(())
}

/// Check triggered dependents on the final row: each cleared field is still
/// `null`, each required field that was set is still set, and each `readonly_when`
/// field whose clause held on the stored row `before` still has its stored value. Otherwise a
/// `422`: keyed on the dependents the actor can read when the final row is `readable`, with no
/// keys otherwise.
pub(super) fn w10_dependents(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    final_row: &Value,
    readable: bool,
    carry: &WriteCarry,
    before: Option<&Value>,
) -> BackroomResult<()> {
    let empty = |name: &str| {
        final_row
            .get(name)
            .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
    };
    let changed: Vec<&String> = carry
        .cleared
        .iter()
        .filter(|name| final_row.get(name.as_str()).is_some_and(|value| !value.is_null()))
        .chain(carry.required_set.iter().filter(|name| empty(name)))
        .chain(carry.readonly_held.iter().filter(|name| {
            res.field(name).is_some_and(|field| {
                stored_form(field, before.and_then(|row| row.get(name.as_str())))
                    != stored_form(field, final_row.get(name.as_str()))
            })
        }))
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let fields = if readable {
        changed
            .into_iter()
            .filter(|name| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field)))
            .map(|name| (name.clone(), vec![msg!("rule.changed_while_saving")]))
            .collect()
    } else {
        std::collections::BTreeMap::new()
    };
    Err(BackroomError::Validation {
        message: invalid_message(),
        fields,
    })
}

/// File bookkeeping compares the locked `before` with the final row, keyed by the
/// canonical record id. Nothing writes the parent after the final checks.
pub(super) async fn w11_files(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    before: Option<&Value>,
    final_row: &Value,
    id: &str,
    carry: &mut WriteCarry,
) -> BackroomResult<()> {
    // The ledger uses `key_text` of the final row's key, which is `id`.
    let _ = (ctx, id);
    crate::files::write::bookkeep(rt, res, before, final_row, &mut carry.files).await
}

/// The resource's `before_save` hook runs after conditions and before validation. Its
/// values go into `write_data` and `effective`, and join `generated` for validation as server
/// values. A declared belongs-to key it changes is checked like a submitted one, at once (a dry
/// run skips the final checks), and so is every declared belongs-to whose `scoped_by` parent column it
/// changes. It runs in dry runs too; every caller is inside a transaction that a
/// dry run rolls back.
///
/// # Errors
///
/// The hook's own error (`Invalid` is a `422`), `500` for a column it may not set, and
/// [`relation_writes`]' `422`. Answers the names the hook set.
#[allow(clippy::too_many_arguments)]
pub(super) async fn before_save(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
    submitted: &Row,
    before: Option<&Row>,
    write_data: &mut Row,
    effective: &mut Row,
    generated: &mut Vec<String>,
    dry_run: bool,
    children: Option<std::sync::Arc<crate::model_resource::InlineDrafts>>,
) -> BackroomResult<Vec<String>> {
    if !res.has_before_save() {
        return Ok(Vec::new());
    }
    let before_value = before.map(|row| Value::Object(row.clone()));
    let mut save =
        crate::model_resource::SaveRows::new(op, submitted, effective, before_value.as_ref(), dry_run, children);
    res.before_save_write(ctx, &mut save).await?;
    let set = save.into_set();
    if set.is_empty() {
        return Ok(Vec::new());
    }
    let names: Vec<String> = set.keys().cloned().collect();
    let mut after = effective.clone();
    after.extend(set.clone());
    let mut keys = Row::new();
    for (name, value) in set {
        if let Some(why) = unsettable(Some(ctx), res, op, &name, &after) {
            let problem = format!("`before_save` of `{}` sets `{name}`, which {why}", res.slug());
            tracing::error!("backroom: {problem}");
            return Err(BackroomError::Internal(problem));
        }
        let checked = res.field(&name).is_some_and(crate::relations::writable::declared)
            || res
                .fields()
                .iter()
                .any(|field| crate::relations::writable::parent(field) == Some(name.as_str()));
        if checked && effective.get(&name) != Some(&value) {
            keys.insert(name.clone(), value.clone());
        }
        write_data.insert(name.clone(), value.clone());
        effective.insert(name.clone(), value);
        if !generated.contains(&name) {
            generated.push(name);
        }
    }
    if !keys.is_empty() {
        relation_writes(rt, ctx, res, &keys, before, effective).await?;
    }
    Ok(names)
}

/// Why `before_save` may not set `name` on a write whose effective row becomes `after`, if it may
/// not.
fn unsettable(
    ctx: Option<&AdminContext>,
    res: &dyn ErasedResource,
    op: WriteOp,
    name: &str,
    after: &Row,
) -> Option<&'static str> {
    use crate::fields::when;
    use crate::schema::ServerValue;

    let Some(field) = res.field(name) else {
        return Some("isn't a field");
    };
    let resolved = ctx.map(|c| when::resolved(c, res.fields(), field));
    let field = resolved.as_deref().unwrap_or(field);
    if op == WriteOp::Update && crate::transitions::protected(res, name) {
        return Some("is a transition's column; it changes only through its actions");
    }
    if name == res.id_field() {
        return Some("is the key");
    }
    if res.declared_tenancy().column() == Some(name) {
        return Some("is the tenant column");
    }
    if res.store().soft_delete_column() == Some(name) {
        return Some("is the soft-delete column");
    }
    if matches!(
        field.server,
        Some(
            ServerValue::SetOnCreate
                | ServerValue::SetOnSave
                | ServerValue::SlugFrom { .. }
                | ServerValue::ActorKey { .. }
        )
    ) {
        return Some("a server value stamps");
    }
    if matches!(field.kind, FieldType::Inline(_)) {
        return Some("isn't a stored column");
    }
    if field.computed || field.is_relation_derived() {
        return Some("is computed or relation-derived");
    }
    if matches!(field.kind, FieldType::Many(_) | FieldType::File(_)) {
        return Some("is a many or file field");
    }
    if field.file_meta_of.is_some() {
        return Some("holds a file's stored name or size, which only its uploads set");
    }
    let controls = res.fields().iter().any(|other| {
        [&other.visible_when, &other.readonly_when, &other.required_when]
            .into_iter()
            .flatten()
            .any(|condition| when::controllers(condition).contains(&name))
    });
    if controls {
        return Some("controls a condition");
    }
    if let Some(visible) = &field.visible_when {
        let lookup = |column: &str| res.field(column);
        if !when::holds(visible, &lookup, after).unwrap_or(false) {
            return Some("is hidden by its condition");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::unsettable;
    use crate::context::AdminContext;
    use crate::resource::{ListPage, ListQuery, Resource, ResourceStore, StoreCapabilities};
    use crate::schema::{FieldDef, FieldType, ManyDef, ManyMode, RelationDerived};
    use crate::{BackroomError, BoxFuture, FilterExpr};
    use serde_json::Value;

    struct Store;

    impl ResourceStore for Store {
        fn capabilities(&self) -> StoreCapabilities {
            StoreCapabilities::default()
        }

        fn list<'a>(
            &'a self,
            _: &'a AdminContext,
            q: ListQuery,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
            Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, None)) })
        }

        fn get<'a>(
            &'a self,
            _: &'a AdminContext,
            _: String,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
            Box::pin(async { Ok(None) })
        }

        fn soft_delete_column(&self) -> Option<&str> {
            Some("deleted_at")
        }
    }

    struct Fake(Vec<FieldDef>);

    impl Resource for Fake {
        type Store = Store;

        fn slug(&self) -> &'static str {
            "fakes"
        }
        fn label(&self) -> &'static str {
            "Fake"
        }
        fn plural_label(&self) -> &'static str {
            "Fakes"
        }
        fn fields(&self) -> Vec<FieldDef> {
            self.0.clone()
        }
        fn store(&self) -> &Self::Store {
            &Store
        }
    }

    #[laravel::model::model]
    #[derive(crate::Admin)]
    pub struct Reading {
        pub id: i64,
        pub ratio: f32,
        pub score: f64,
    }

    #[test]
    fn final_float_controller_keeps_the_models_precision() {
        use serde_json::json;
        let compare = |column: &str, stored: f64| {
            let mut fields = crate::model_resource::infer::<Reading>().unwrap().fields;
            let mut note = FieldDef::new("note", FieldType::String);
            note.visible_when = Some(FilterExpr::IsNull {
                col: column.into(),
                is_null: false,
            });
            fields.push(note);
            let res = crate::resource::erase(Fake(fields));
            let submitted = json!({(column): 0.1});
            super::w10_controllers(res.as_ref(), submitted.as_object().unwrap(), &json!({(column): stored}))
        };
        let widened = f64::from(0.1_f32);
        assert!(compare("ratio", widened).is_ok());
        assert!(compare("ratio", f64::from(0.1_f32.next_up())).is_err());
        assert!(compare("score", widened).is_err());
    }

    #[test]
    fn final_decimal_controller_ignores_only_scale() {
        use serde_json::json;
        let mut note = FieldDef::new("note", FieldType::String);
        note.visible_when = Some(FilterExpr::IsNull {
            col: "budget".into(),
            is_null: false,
        });
        let res = crate::resource::erase(Fake(vec![FieldDef::new("budget", FieldType::Decimal), note]));
        let submitted = json!({"budget":"1.50"});
        let compare =
            |budget| super::w10_controllers(res.as_ref(), submitted.as_object().unwrap(), &json!({"budget":budget}));
        assert!(compare("1.5").is_ok());
        assert!(compare("1.500").is_ok());
        assert!(compare("1.51").is_err());
        assert!(compare("1.50000000000000000001").is_err());
    }

    #[test]
    fn equality_only_preserves_readable_condition_values() {
        use serde_json::json;
        let mut note = FieldDef::new("note", FieldType::String);
        note.readonly_when = Some(FilterExpr::eq("held", true));
        let mut detail = FieldDef::new("detail", FieldType::String);
        detail.required_when = Some(FilterExpr::eq("held", true));
        let res = crate::resource::erase(Fake(vec![FieldDef::new("held", FieldType::Bool), note, detail]));
        for visible in [true, false] {
            let before = json!({"held":true,"note":"same","detail":null});
            let stored = before.as_object().unwrap();
            let mut errors = std::collections::BTreeMap::new();
            super::w7_writes(
                None,
                res.as_ref(),
                json!({"note":"same","held":true}).as_object().unwrap(),
                Some(stored),
                stored,
                &mut super::WriteCarry::default(),
                &mut errors,
                &|_| visible,
            );
            assert_eq!(errors.contains_key("note"), !visible);
            assert_eq!(errors.contains_key("detail"), !visible);
            let invalid = json!({"held":"invalid","note":"same"});
            let stored = invalid.as_object().unwrap();
            errors.clear();
            super::w7_writes(
                None,
                res.as_ref(),
                json!({"note":"same"}).as_object().unwrap(),
                Some(stored),
                stored,
                &mut super::WriteCarry::default(),
                &mut errors,
                &|_| visible,
            );
            assert_eq!(errors.contains_key("held"), !visible);
        }
    }

    #[test]
    fn current_contract_fields_are_all_reportable() {
        let res = crate::resource::erase(Fake(vec![FieldDef::new("id", FieldType::Integer)]));
        let attach = crate::relations::builtin::test_attach(None);
        for action in [crate::lifecycle::delete_request(false), &attach] {
            let contract = crate::contract::Contract::current(res.as_ref(), action);
            let value: Value = serde_json::from_str(&contract.json()).unwrap();
            if action.name() == "@attach.tags" {
                assert_eq!(value["relation"], "field:tags");
            }
            for key in value.as_object().unwrap().keys() {
                assert!(crate::contract::COMPARED.contains(&key.as_str()), "{key}");
            }
        }
    }

    #[test]
    fn the_hook_may_not_set_a_column_another_stage_owns() {
        let mut words = FieldDef::new("words", FieldType::Integer);
        words.computed = true;
        let mut vendors = FieldDef::new("vendor_count", FieldType::Integer);
        vendors.relation_derived = Some(RelationDerived::Count);
        let tags = FieldDef::new(
            "tags",
            FieldType::Many(ManyDef {
                target_resource: "tags".to_owned(),
                display_field: "name".to_owned(),
                mode: ManyMode::Field,
                max_items: 10,
                pivot: Vec::new(),
                columns: Vec::new(),
            }),
        );
        let doc = FieldDef::new(
            "doc",
            FieldType::File(crate::files::FileDef::new(crate::files::Accept::PDF)),
        );
        let res = crate::resource::erase(Fake(vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("title", FieldType::String),
            FieldDef::new("deleted_at", FieldType::Timestamp).nullable(),
            words,
            vendors,
            tags,
            doc,
        ]));
        let after = crate::Row::new();
        let why = |name: &str| unsettable(None, res.as_ref(), crate::schema::WriteOp::Update, name, &after);
        assert_eq!(why("title"), None);
        assert_eq!(why("deleted_at"), Some("is the soft-delete column"));
        assert_eq!(why("words"), Some("is computed or relation-derived"));
        assert_eq!(why("vendor_count"), Some("is computed or relation-derived"));
        assert_eq!(why("tags"), Some("is a many or file field"));
        assert_eq!(why("doc"), Some("is a many or file field"));
    }
}
