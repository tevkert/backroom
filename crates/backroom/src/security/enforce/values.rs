//! A write's values: the refusal rule, server values, value and record rules, and the errors the
//! actor may see.

use super::*;

/// The write schemas an actor is given: `abilities.create` (the full create gate, with
/// `can_create_with_fields`) and `abilities.update`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WriteGates {
    create: bool,
    update: bool,
}

impl WriteGates {
    /// Gates from what the caller already authorized: whether the actor is given the create and
    /// the update schemas.
    pub(super) const fn new(create: bool, update: bool) -> Self {
        Self { create, update }
    }

    /// The gates `ctx`'s actor holds on `res`.
    pub(crate) async fn of(res: &dyn ErasedResource, ctx: &AdminContext) -> Self {
        #[cfg(feature = "testing")]
        crate::testing::write_step(crate::testing::WriteStep::Gates);
        let abilities = abilities(res, ctx).await;
        Self {
            create: abilities.create,
            update: abilities.update,
        }
    }

    /// Whether `field` is known to `actor`: in the read schema, or in a
    /// write schema the actor is given.
    pub(crate) fn knows(self, actor: &Actor, field: &FieldDef) -> bool {
        can_read_field(actor, field)
            || (self.create && can_write_field_on(actor, field, WriteOp::Create))
            || (self.update && can_write_field_on(actor, field, WriteOp::Update))
    }
}

/// Whether `field` is known to `ctx`'s actor: it appears in the read schema, or in a create or
/// update schema the actor is given. Unknown keys are `422 Unknown field.`; known keys a write
/// doesn't accept are `403` with `fields`.
pub async fn known_field(res: &dyn ErasedResource, ctx: &AdminContext, field: &FieldDef) -> bool {
    WriteGates::of(res, ctx).await.knows(&ctx.actor, field)
}

/// The default `422` message.
pub(super) fn invalid_message() -> Text {
    msg!("error.validation_failed")
}

/// What replaces a field error the actor may not see.
fn record_invalid() -> Text {
    msg!("error.record_invalid")
}

/// Removes from a `422` or a field `403` every field the actor doesn't know, so no error names a
/// field the actor can't see. A `422` that loses fields says "The record is invalid."; a `403`
/// that loses all of them becomes a plain `403`, and one that loses some names the rest. `check_writes`' own answers never pass through
/// it (they echo the caller's keys).
pub(crate) fn project_errors(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    gates: &WriteGates,
    error: BackroomError,
) -> BackroomError {
    let known = |name: &str| res.field(name).is_some_and(|field| gates.knows(&ctx.actor, field));
    match error {
        BackroomError::Validation { message, fields } => {
            let total = fields.len();
            let kept: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> =
                fields.into_iter().filter(|(name, _)| known(name)).collect();
            let message = if (kept.is_empty() && total > 0) || (kept.len() < total && message == invalid_message()) {
                record_invalid()
            } else {
                message
            };
            BackroomError::Validation { message, fields: kept }
        }
        // Nested errors are kept or dropped by their owning field alone.
        BackroomError::ValidationPaths(report) => project_report(*report, known),
        // A refusal that names only known fields keeps its own message (an inline row's refusal
        // carries its child's); one that loses a field is reworded over the rest.
        BackroomError::ForbiddenFields { message, fields } => {
            let total = fields.len();
            let kept: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> =
                fields.into_iter().filter(|(name, _)| known(name)).collect();
            if kept.is_empty() {
                BackroomError::forbidden()
            } else if kept.len() == total {
                BackroomError::ForbiddenFields { message, fields: kept }
            } else {
                forbidden_fields(res, kept.into_keys())
            }
        }
        other => other,
    }
}

/// The `403` naming `names`: "You can't change Status." for one, "You can't change these
/// fields." for several.
pub(super) fn forbidden_fields(res: &dyn ErasedResource, names: impl IntoIterator<Item = String>) -> BackroomError {
    let fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = names
        .into_iter()
        .map(|name| (name, vec![msg!("refusal.field")]))
        .collect();
    let message = match fields.keys().next() {
        Some(only) if fields.len() == 1 => {
            let label = res.field(only).map_or(only.as_str(), |field| field.label.as_str());
            msg!("refusal.change_field", field = crate::i18n::app(label))
        }
        _ => msg!("refusal.change_fields"),
    };
    BackroomError::ForbiddenFields { message, fields }
}

/// The one refusal rule for a write's keys, then the value checks.
///
/// 1. Any key unknown to the actor (a typo, not a field, unreadable, in no write schema): `422`
///    `Unknown field.` for every such key, unaudited.
/// 2. Else any known key this write doesn't accept: `403` with `fields` listing every one,
///    audited by the caller.
/// 3. Else type, rule and relation-target errors: one `422` with every failing field.
///
/// A generated slug sent as `null` or `""` on create counts as omitted.
pub(super) async fn check_writes(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    gates: &WriteGates,
    op: WriteOp,
    mut data: Row,
) -> BackroomResult<Row> {
    let actor = &ctx.actor;
    let unknown: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = data
        .keys()
        .filter(|name| !res.field(name).is_some_and(|field| gates.knows(actor, field)))
        .map(|name| (name.clone(), vec![msg!("rule.unknown_field")]))
        .collect();
    if !unknown.is_empty() {
        return Err(BackroomError::Validation {
            message: invalid_message(),
            fields: unknown,
        });
    }
    let refused: Vec<String> = data
        .keys()
        .filter(|name| {
            res.field(name)
                .is_some_and(|field| !can_write_field_on(actor, field, op))
        })
        .cloned()
        .collect();
    if !refused.is_empty() {
        return Err(forbidden_fields(res, refused));
    }
    if op == WriteOp::Create {
        data.retain(|name, value| {
            let generated = res
                .field(name)
                .is_some_and(|field| matches!(field.server, Some(crate::schema::ServerValue::SlugFrom { .. })));
            !(generated && (value.is_null() || value.as_str() == Some("")))
        });
    }
    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    let mut paths = Vec::new();
    for (name, value) in &mut data {
        let Some(field) = res.field(name) else { continue };
        if let Some(whole) = whole_number(value)
            && field.kind == crate::schema::FieldType::Integer
        {
            *value = whole;
        }
        let value = &*value;
        // Every problem of a shaped value, by path.
        if !value.is_null()
            && let Some(shape) = field.kind.shape()
        {
            shape_problems(name, shape, value, &mut errors, &mut paths);
            continue;
        }
        if let Err(message) = check_value(field, op, value) {
            errors.entry(name.clone()).or_default().push(message);
            continue;
        }
        // A declared field's key is checked against `eligible_for_write` once the
        // effective controller is known ([`relation_writes`]).
        if let Some(relation) = field.relation()
            && !value.is_null()
            && !crate::relations::writable::declared(field)
        {
            let invalid = msg!("rule.relation_invalid");
            let id = match value {
                Value::String(id) => id.clone(),
                Value::Number(id) => id.to_string(),
                _ => {
                    errors.entry(name.clone()).or_default().push(invalid.clone());
                    continue;
                }
            };
            let Some(target) = rt.resource(&relation.target_resource) else {
                errors.entry(name.clone()).or_default().push(invalid.clone());
                continue;
            };
            #[cfg(feature = "testing")]
            crate::testing::write_step(crate::testing::WriteStep::Lookup(name.clone()));
            match get_unprojected(target.as_ref(), ctx, &id).await {
                Ok(_) => {}
                Err(BackroomError::NotFound) => errors.entry(name.clone()).or_default().push(invalid.clone()),
                Err(error) if error.is_forbidden() => errors.entry(name.clone()).or_default().push(invalid.clone()),
                Err(error) => return Err(error),
            }
        }
    }
    if errors.is_empty() {
        Ok(data)
    } else {
        Err(invalid_with_paths(invalid_message(), errors, paths))
    }
}

/// `data` with the server's values for `op`: on create, omitted `default` / `default_with` /
/// `slug_from` fields filled in and every `set_on_create` / `set_on_save` field set; on update,
/// every `set_on_save` field set, and the names filled. Each value is checked like a written one;
/// a failure is a `422` on its field.
pub(super) fn server_values(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: WriteOp,
    data: &Row,
) -> BackroomResult<(Row, Vec<String>)> {
    #[cfg(feature = "testing")]
    crate::testing::write_step(crate::testing::WriteStep::ServerValues);
    let mut filled = data.clone();
    let mut names = Vec::new();
    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for field in server_fields(res) {
        let Some(value) = server_value(res, ctx, field, op, data, &filled)? else {
            continue;
        };
        match server_value_problem(res, field, op, &value) {
            Some(message) if field.kind.is_shaped() => return Err(shaped_server_value(field, &message)),
            Some(message) => errors.entry(field.name.clone()).or_default().push(message.into()),
            None => {
                filled.insert(field.name.clone(), value);
                names.push(field.name.clone());
            }
        }
    }
    invalid_unless_empty(errors).map(|()| (filled, names))
}

/// The fields in the order their server values are computed: slugs last, as a `slug_from` source
/// may itself be filled (a default or a stamp).
fn server_fields(res: &dyn ErasedResource) -> Vec<&FieldDef> {
    let mut fields: Vec<&FieldDef> = res.fields().iter().collect();
    fields.sort_by_key(|field| matches!(field.server, Some(crate::schema::ServerValue::SlugFrom { .. })));
    fields
}

/// `field`'s server value for `op`, if it gets one, with `data` the submitted row and `filled` the
/// values so far. An actor-key value refuses a keyless actor on a plain column and a key that
/// doesn't decode.
fn server_value(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    field: &FieldDef,
    op: WriteOp,
    data: &Row,
    filled: &Row,
) -> BackroomResult<Option<Value>> {
    use crate::schema::{ActorKeyOn, ServerValue};

    let name = &field.name;
    if let Some(ServerValue::ActorKey { on, overridable }) = &field.server {
        let due = match op {
            WriteOp::Create => !(*overridable && data.contains_key(name)),
            WriteOp::Update => *on == ActorKeyOn::Save && !*overridable,
        };
        if !due {
            return Ok(None);
        }
        let decode = res
            .actor_key(name)
            .ok_or_else(|| BackroomError::Internal(format!("`{name}` has no actor-key decoder")))?;
        return match decode(&ctx.actor) {
            crate::policy::ActorKey::Key(key) => Ok(Some(key)),
            crate::policy::ActorKey::Keyless if field.nullable => Ok(Some(Value::Null)),
            crate::policy::ActorKey::Keyless | crate::policy::ActorKey::Undecodable => {
                Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.no_actor_key")))
            }
        };
    }
    let computed = || res.value_fns().get(name).map(|value| value(ctx));
    Ok(match (&field.server, op) {
        (Some(ServerValue::SetOnSave), _) | (Some(ServerValue::SetOnCreate), WriteOp::Create) => computed(),
        (_, WriteOp::Update) => None,
        _ if data.contains_key(name) => None,
        (Some(ServerValue::DefaultWith), WriteOp::Create) => computed(),
        (Some(ServerValue::SlugFrom { source, ascii }), WriteOp::Create) => {
            use laravel::str::Str;
            filled
                .get(source)
                .and_then(Value::as_str)
                .map(|text| if *ascii { text.ascii().slug() } else { text.slug() })
                .filter(|slug| !slug.is_empty())
                .map(Value::String)
        }
        (_, WriteOp::Create) => field.default.clone(),
    })
}

/// What is wrong with `value` as `field`'s server value, checked like a written one.
fn server_value_problem(res: &dyn ErasedResource, field: &FieldDef, op: WriteOp, value: &Value) -> Option<String> {
    if value.is_null() && !field.nullable {
        return Some("Set automatically, but there is no value for you here.".to_owned());
    }
    check_value(field, op, value).err().map(|message| match &field.server {
        Some(crate::schema::ServerValue::SlugFrom { source, .. }) => {
            format!("Generated from {}: {message}", source_label(res, source))
        }
        _ => message.into(),
    })
}

/// `Ok`, or the `422` with `errors`.
pub(super) fn invalid_unless_empty(
    errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
) -> BackroomResult<()> {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: invalid_message(),
            fields: errors,
        })
    }
}

// --- Server values are generated before conditions and validated afterwards ---

/// `data` with every server value for `op` filled in, unchecked, and the names filled.
pub(super) fn generate_server_values(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: WriteOp,
    data: &Row,
) -> BackroomResult<(Row, Vec<String>)> {
    #[cfg(feature = "testing")]
    crate::testing::write_step(crate::testing::WriteStep::ServerValues);
    let mut filled = data.clone();
    let mut generated = Vec::new();
    for field in server_fields(res) {
        // An actor-key stamp can refuse the write here.
        if let Some(value) = server_value(res, ctx, field, op, data, &filled)? {
            filled.insert(field.name.clone(), value);
            generated.push(field.name.clone());
        }
    }
    Ok((filled, generated))
}

/// The server values `generated` still in `write_data` (uploads and conditions may change them),
/// checked like written ones; a failure is a `422` on its field.
pub(super) fn check_server_values(
    res: &dyn ErasedResource,
    op: WriteOp,
    write_data: &Row,
    generated: &[String],
) -> BackroomResult<()> {
    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for name in generated {
        let (Some(field), Some(value)) = (res.field(name), write_data.get(name)) else {
            continue;
        };
        if let Some(message) = server_value_problem(res, field, op, value) {
            if field.kind.is_shaped() {
                return Err(shaped_server_value(field, &message));
            }
            errors.entry(name.clone()).or_default().push(message.into());
        }
    }
    invalid_unless_empty(errors)
}

// A server value or `default_with` result that breaks a shaped field's
// constraints is a programming error, not the actor's.
/// The `500` for a shaped field's server value that breaks its constraints; the log names the
/// field and the rule.
fn shaped_server_value(field: &FieldDef, message: &str) -> BackroomError {
    tracing::error!(
        field = %field.name,
        problem = %message,
        "backroom: a server value breaks its shaped field's constraints"
    );
    BackroomError::Internal(format!(
        "the server value of `{}` breaks its constraints: {message}",
        field.name
    ))
}

/// The label of a `slug_from` source.
fn source_label(res: &dyn ErasedResource, source: &str) -> String {
    res.field(source).map_or_else(
        || crate::schema::rules::column_label(source),
        |field| field.label.clone(),
    )
}

/// Every required field must hold a value on create, whoever supplied it.
pub(super) fn missing_required(res: &dyn ErasedResource, data: &Row) -> BackroomResult<()> {
    let missing: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = res
        .fields()
        .iter()
        // The condition check handles required conditional fields.
        .filter(|field| field.required && field.visible_when.is_none())
        .filter(|field| {
            data.get(&field.name)
                .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        })
        .map(|field| {
            let message = match &field.server {
                Some(crate::schema::ServerValue::SlugFrom { source, .. }) => {
                    let label = source_label(res, source);
                    // Plain until keyed: its labels are lowercased into the sentence.
                    Text::plain(format!(
                        "Generated from {label}, which is empty. Enter a {} or a {}.",
                        field.label.to_lowercase(),
                        label.to_lowercase()
                    ))
                }
                _ => msg!("rule.required"),
            };
            (field.name.clone(), vec![message])
        })
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: invalid_message(),
            fields: missing,
        })
    }
}

/// A JSON value as a filter bound.
fn filter_value(value: &Value) -> Option<crate::security::FilterValue> {
    use crate::security::FilterValue;

    Some(match value {
        Value::String(text) => FilterValue::Str(text.clone()),
        Value::Bool(flag) => FilterValue::Bool(*flag),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(int), _) => FilterValue::Int(int),
            (None, Some(float)) => FilterValue::Float(float),
            _ => return None,
        },
        _ => return None,
    })
}

/// Runs the `unique` / `unique_within` rules inside the write's transaction: no other record
/// (trashed ones included, whatever the actor's scope; the base query still applies) holds the
/// value with the same `within` values. Skipped when the value or a `within` value is `null`, and
/// on update when none of them changed.
pub(super) async fn record_rules(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    rows: &WriteRows<'_>,
    id: Option<&str>,
    readable: Option<&Value>,
) -> BackroomResult<()> {
    use crate::schema::Rule;

    offered_values(res, ctx, rows, readable).await?;
    let mut errors: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for field in res.fields() {
        for rule in field.rules.iter().filter(|rule| rule.applies(Some(rows.op))) {
            let within: &[String] = match &rule.rule {
                Rule::Unique { .. } => &[],
                Rule::UniqueWithin { columns, .. } => columns,
                _ => continue,
            };
            // Within the record's tenant, unless `across_tenants`.
            let tenant = rule.rule.tenant_member(res, &field.name);
            let members: Vec<&str> = std::iter::once(field.name.as_str())
                .chain(within.iter().map(String::as_str))
                .chain(tenant.as_deref())
                .collect();
            let value_of = |name: &str| rows.effective.get(name).unwrap_or(&Value::Null);
            if members.iter().any(|name| value_of(name).is_null()) {
                continue;
            }
            if let Some(before) = rows.before
                && members
                    .iter()
                    .all(|name| before.get(*name).unwrap_or(&Value::Null) == value_of(name))
            {
                continue;
            }
            let bounds: Option<Vec<crate::security::FilterValue>> =
                members.iter().map(|name| filter_value(value_of(name))).collect();
            let Some(bounds) = bounds else {
                // A value that can't be compared (boot refuses JSON, password, and boolean members)
                // never narrows the check to the remaining members: the rule is skipped.
                tracing::warn!(resource = res.slug(), field = %field.name, "backroom: a unique rule member can't be compared; the rule was skipped");
                continue;
            };
            let mut filter: Vec<FilterExpr> = members
                .iter()
                .zip(bounds)
                .map(|(name, bound)| FilterExpr::Eq {
                    col: (*name).to_owned(),
                    val: bound,
                })
                .collect();
            if let Some(id) = id {
                filter.push(FilterExpr::Ne {
                    col: res.id_field().to_owned(),
                    val: crate::security::FilterValue::Str(id.to_owned()),
                });
            }
            let everything = ctx.with_trashed(crate::context::Trashed::With);
            let taken = res.store().count(&everything, Some(FilterExpr::And(filter))).await? > 0;
            if taken {
                errors
                    .entry(field.name.clone())
                    .or_default()
                    .push(crate::schema::rules::taken());
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: invalid_message(),
            fields: errors,
        })
    }
}

/// A store write's unique violation as the field `422` of the one `unique` rule whose index it
/// hit (by name, or on SQLite by its columns); any other violation stays `409`.
pub(super) fn unique_violation(res: &dyn ErasedResource, error: BackroomError) -> BackroomError {
    use crate::schema::Rule;

    let BackroomError::UniqueConflict { constraint, columns } = &error else {
        return error;
    };
    let mut matches = Vec::new();
    for field in res.fields() {
        for rule in &field.rules {
            let (index, within): (&Option<String>, &[String]) = match &rule.rule {
                Rule::Unique { index, .. } => (index, &[]),
                Rule::UniqueWithin { columns, index, .. } => (index, columns),
                _ => continue,
            };
            let by_name = constraint.is_some() && constraint == index;
            let by_columns = constraint.is_none() && !columns.is_empty() && {
                let tenant = rule.rule.tenant_member(res, &field.name);
                let mut expected: Vec<&str> = within.iter().map(String::as_str).collect();
                expected.extend(tenant.as_deref());
                expected.push(&field.name);
                expected.sort_unstable();
                let mut found: Vec<&str> = columns.iter().map(String::as_str).collect();
                found.sort_unstable();
                expected == found
            };
            if (by_name || by_columns) && !matches.contains(&field.name) {
                matches.push(field.name.clone());
            }
        }
    }
    match matches.as_slice() {
        [only] => BackroomError::invalid_field(only.clone(), crate::schema::rules::taken()),
        _ => error,
    }
}

/// A float token with no fractional part (`2.0`), as the integer JSON Schema says it is.
pub(super) fn whole_number(value: &Value) -> Option<Value> {
    let float = value.as_f64().filter(|_| value.is_f64())?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "checked to be whole and within i64 range"
    )]
    let int = float as i64;
    (float.fract() == 0.0 && float.abs() < 9.0e15).then(|| Value::from(int))
}

/// Checks a written value against its `FieldDef` type and the rules for `op`, whatever the
/// store's own input accepts. A required field can't be `null`, required text can't be an empty
/// string either, and no required field can be created as one.
pub(crate) fn check_value(field: &FieldDef, op: WriteOp, value: &Value) -> Result<(), Text> {
    // A conditional field is required only while shown, checked with its condition.
    let required = field.required && field.visible_when.is_none();
    if value.is_null() {
        return if required {
            Err(msg!("rule.required"))
        } else if field.nullable {
            Ok(())
        } else {
            Err(msg!("rule.not_null"))
        };
    }
    if value.as_str() == Some("") && ((op == WriteOp::Create && required) || field.refuses_blank()) {
        return Err(msg!("rule.required"));
    }
    let text = value.as_str();
    let valid = match &field.kind {
        FieldType::String | FieldType::Text => text.is_some(),
        FieldType::Integer => value.is_i64() || value.is_u64(),
        FieldType::Float => value.is_number(),
        FieldType::Bool => value.is_boolean(),
        FieldType::Enum(values) => text.is_some_and(|text| values.iter().any(|allowed| allowed == text)),
        FieldType::Timestamp => text.is_some_and(|text| text.parse::<jiff::Timestamp>().is_ok()),
        FieldType::Date => text.is_some_and(|text| text.parse::<jiff::civil::Date>().is_ok()),
        FieldType::Uuid => text.is_some_and(|text| text.parse::<uuid::Uuid>().is_ok()),
        FieldType::Decimal => text.is_some_and(|text| text.parse::<laravel::numeric::Decimal>().is_ok()),
        FieldType::Time => text.is_some_and(crate::schema::is_civil_time),
        FieldType::DateTime => text.is_some_and(crate::schema::is_civil_datetime),
        FieldType::Password => match text {
            Some(text) if text.is_empty() || text.len() > laravel::hash::MAX_PASSWORD_BYTES => {
                return Err(msg!("rule.password_length", count = laravel::hash::MAX_PASSWORD_BYTES));
            }
            Some(_) => true,
            None => false,
        },
        FieldType::RawJson => true,
        FieldType::Relation(_) => text.is_some() || value.is_i64() || value.is_u64(),
        // A many field is never a column value: its writes are deltas.
        FieldType::Many(_) => false,
        // Inline rows are never a column value: the inline stages check them.
        FieldType::Inline(_) => false,
        // Checked against the constraint tree below.
        FieldType::Tags(_)
        | FieldType::MultiSelect(_)
        | FieldType::KeyValue(_)
        | FieldType::Struct(_)
        | FieldType::Repeater(_) => true,
        // Only `{ upload }` (`null` is handled above).
        FieldType::File(_) => return crate::files::check_value(value),
    };
    if !valid {
        if let FieldType::Enum(values) = &field.kind {
            // Labels are presentation: the field takes values, listed with their labels.
            let choices: Vec<String> = values
                .iter()
                .map(|value| match field.option_label(value) {
                    Some(label) => format!("{value} ({label})"),
                    None => value.clone(),
                })
                .collect();
            return Err(msg!("rule.choices", choices = choices.join(", ")));
        }
        return Err(msg!("rule.type_mismatch"));
    }
    if field.display == Some(crate::schema::Display::Color) && !text.is_some_and(crate::schema::is_hex_color) {
        return Err(msg!("rule.color"));
    }
    for rule in field.rules.iter().filter(|rule| rule.applies(Some(op))) {
        if let (crate::schema::rules::Rule::OneOf(values), false) = (&rule.rule, field.option_labels.is_empty())
            && !values.contains(value)
        {
            // `.choices` list their values with their labels, as an enum's do.
            let choices: Vec<String> = values
                .iter()
                .map(|allowed| {
                    let key = allowed.as_str().map_or_else(|| allowed.to_string(), str::to_owned);
                    match field.option_label(&key) {
                        Some(label) => format!("{key} ({label})"),
                        None => key,
                    }
                })
                .collect();
            return Err(msg!("rule.choices", choices = choices.join(", ")));
        }
        rule.rule.check(value, field.kind == FieldType::Decimal)?;
    }
    // A shaped value's every problem, in one message (static defaults and server
    // values; writes report them by path in `check_writes`).
    if let Some(shape) = field.kind.shape() {
        let problems = crate::fields::shape::check(shape, value);
        if let [(path, message)] = problems.as_slice()
            && path.is_empty()
        {
            return Err(message.clone());
        }
        if !problems.is_empty() {
            let lines: Vec<String> = problems
                .iter()
                .map(|(path, message)| {
                    if path.is_empty() {
                        message.to_string()
                    } else {
                        format!("{}: {message}", crate::fields::display_path(&field.name, path))
                    }
                })
                .collect();
            return Err(Text::plain(lines.join(" ")));
        }
    }
    Ok(())
}

// A write's shaped value, by path.
/// The summary a field with nested problems carries in `fields`: "3 problems in this field."
pub(super) fn problems_summary(count: usize) -> Text {
    msg!("rule.problems", count = count)
}

/// Adds `value`'s problems against `shape` to `errors` (the value itself) and `paths` (nested,
/// with one summary message in `errors`). Whether there were any.
fn shape_problems(
    name: &str,
    shape: &crate::fields::shape::Constraints,
    value: &Value,
    errors: &mut std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
    paths: &mut Vec<crate::fields::FieldError>,
) -> bool {
    let problems = crate::fields::shape::check(shape, value);
    let nested = problems.iter().filter(|(path, _)| !path.is_empty()).count();
    for (path, message) in &problems {
        if path.is_empty() {
            errors.entry(name.to_owned()).or_default().push(message.clone());
        } else {
            paths.push(crate::fields::FieldError {
                field: name.to_owned(),
                path: path.clone(),
                message: message.clone(),
            });
        }
    }
    if nested > 0 {
        errors
            .entry(name.to_owned())
            .or_default()
            .push(problems_summary(nested));
    }
    !problems.is_empty()
}

/// A `422` with paths, keeping only what is under a field `known` accepts. A field's
/// nested errors go with it; "The record is invalid." replaces what was dropped, as for
/// `Validation`; with no path left it is a plain `Validation`.
fn project_report(report: crate::fields::PathReport, known: impl Fn(&str) -> bool) -> BackroomError {
    let crate::fields::PathReport { message, fields, paths } = report;
    let total = fields.len();
    let kept: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> =
        fields.into_iter().filter(|(name, _)| known(name)).collect();
    let paths: Vec<crate::fields::FieldError> = paths.into_iter().filter(|error| known(&error.field)).collect();
    let message = if (kept.is_empty() && total > 0) || (kept.len() < total && message == invalid_message()) {
        record_invalid()
    } else {
        message
    };
    invalid_with_paths(message, kept, paths)
}

/// The `422` for `errors`, with `paths` when a nested problem is among them (the only producer
/// of `BackroomError::ValidationPaths`).
pub(super) fn invalid_with_paths(
    message: crate::i18n::Text,
    fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>>,
    paths: Vec<crate::fields::FieldError>,
) -> BackroomError {
    if paths.is_empty() {
        BackroomError::Validation { message, fields }
    } else {
        BackroomError::ValidationPaths(Box::new(crate::fields::PathReport { message, fields, paths }))
    }
}

pub(super) fn record_id(res: &dyn ErasedResource, row: &Value) -> String {
    match row.get(res.id_field()) {
        Some(Value::String(id)) => id.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_errors_are_projected_by_their_owning_field() {
        use crate::fields::{FieldError, PathReport, PathSegment};

        let report = || PathReport {
            message: invalid_message(),
            fields: std::collections::BTreeMap::from([
                ("variants".to_owned(), vec!["2 problems in this field.".into()]),
                ("secret".to_owned(), vec!["1 problem in this field.".into()]),
            ]),
            paths: vec![
                FieldError {
                    field: "variants".into(),
                    path: vec![PathSegment::Index(3), PathSegment::Key("sku".into())],
                    message: "Too long: at most 64 characters.".into(),
                },
                FieldError {
                    field: "variants".into(),
                    path: vec![PathSegment::Index(1)],
                    message: "Unknown field: extra.".into(),
                },
                FieldError {
                    field: "secret".into(),
                    path: vec![PathSegment::Key("a.b".into())],
                    message: "Must be text.".into(),
                },
            ],
        };
        // A field the actor can't know is dropped with every nested path, and the record-level
        // message replaces the summary.
        let BackroomError::ValidationPaths(kept) = project_report(report(), |name| name == "variants") else {
            panic!("paths survive under a known field");
        };
        assert_eq!(kept.message, record_invalid());
        assert_eq!(kept.fields.keys().collect::<Vec<_>>(), ["variants"]);
        assert_eq!(kept.paths.len(), 2);
        assert!(kept.paths.iter().all(|error| error.field == "variants"));
        // Nothing nested left: a plain `Validation` with no `paths` key.
        let dropped = project_report(report(), |name| name == "name");
        assert!(
            matches!(&dropped, BackroomError::Validation { message, fields } if *message == record_invalid() && fields.is_empty())
        );
        assert!(dropped.envelope(None)["error"].get("paths").is_none());
        // Everything known: unchanged.
        let all = project_report(report(), |_| true);
        assert_eq!(
            all.envelope(None)["error"]["paths"][0]["path"],
            serde_json::json!([3, "sku"])
        );
        assert_eq!(all.envelope(None)["error"]["message"], "The given data was invalid.");
    }
}
