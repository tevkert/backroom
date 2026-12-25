//! Relation eligibility. A belongs-to field with `relatable_scope` or `scoped_by` (a
//! *declared* field) writes only keys in its write-purpose set, `eligible_for_write(field,
//! controller)`: the target's `List ∩ Get` scope and live rows, AND the `relatable_scope` clause,
//! AND `child_col = controller` for `scoped_by`. The same set answers the picker
//! (`purpose=create|set`), the key probe and the locked write. A many field's
//! `relatable_scope` joins [`relations::eligible`](super::eligible)'s set instead.

use std::sync::Arc;

use serde_json::Value;

use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, Trashed};
use crate::resource::{ErasedResource, ListQuery, RelationTerms};
use crate::schema::{FieldDef, FieldType};
use crate::security::{FilterExpr, FilterValue, can_read_field};

/// Whether `field` is a declared belongs-to field (`relatable_scope` or `scoped_by`).
pub(crate) fn declared(field: &FieldDef) -> bool {
    field.relatable.is_some() && field.relation().is_some()
}

/// The boot checks of `relatable_scope`, `scoped_by` and `create_inline` on `res`'s fields, with
/// `lookup` finding a resource by slug: each refused field's name and its first refusal, naming
/// the field and the fix.
pub(crate) fn check(
    res: &dyn ErasedResource,
    lookup: &dyn Fn(&str) -> Option<Arc<dyn ErasedResource>>,
) -> Vec<(String, String)> {
    let mut problems = Vec::new();
    for field in res.fields() {
        let one = || -> Result<(), String> {
            let name = &field.name;
            let fail = |message: String| Err(format!("field `{name}`: {message}"));
            let target = match &field.kind {
                FieldType::Relation(relation) => Some(relation.target_resource.as_str()),
                FieldType::Many(many) => Some(many.target_resource.as_str()),
                _ => None,
            };
            if field.create_inline && target.is_none() {
                return fail("`.create_inline()` goes on belongs-to and many fields; drop it".to_owned());
            }
            let Some(relatable) = &field.relatable else {
                return Ok(());
            };
            if let Some(error) = &relatable.error {
                return fail(error.clone());
            }
            let Some(slug) = target else {
                return fail(
                    "`.relatable_scope(..)` and `.scoped_by(..)` go on belongs-to and many fields; drop them"
                        .to_owned(),
                );
            };
            let Some(target) = lookup(slug) else {
                return fail(format!("it points at `{slug}`, which has no registered resource"));
            };
            let model_of = |model: &crate::relations::ModelRef, what: &str| -> Result<(), String> {
                match target.store().model_type() {
                    Some(id) if id != model.id => Err(format!(
                        "field `{name}`: {what} is a clause on `{}`, but `{name}` points at `{slug}`; write it on the \
                     relation's target model",
                        model.name
                    )),
                    _ => Ok(()),
                }
            };
            if let Some(scope) = &relatable.scope {
                if let Some(model) = &relatable.scope_model {
                    model_of(model, "`relatable_scope`")?;
                }
                if scope.is_opaque_anywhere() {
                    return fail(
                        "`relatable_scope` reads the target's columns, never SQL; use a column clause".to_owned(),
                    );
                }
                if let Some(column) = scope
                    .columns()
                    .into_iter()
                    .find(|column| target.field(column).is_none())
                {
                    return fail(format!(
                        "`relatable_scope` reads `{column}`, which isn't a field of `{slug}`"
                    ));
                }
            }
            if let Some(scoped) = &relatable.scoped_by {
                if matches!(field.kind, FieldType::Many(_)) {
                    return fail(
                        "`.scoped_by(..)` goes on belongs-to fields only: a many relation's kept links would escape \
                     the check when the parent column changes; use `relatable_scope`"
                            .to_owned(),
                    );
                }
                model_of(&scoped.model, "`scoped_by`'s child column")?;
                if target.field(&scoped.child).is_none() {
                    return fail(format!(
                        "`scoped_by` reads `{}`, which isn't a field of `{slug}`",
                        scoped.child
                    ));
                }
                let parent = &scoped.parent;
                let Some(column) = res.field(parent) else {
                    return fail(format!(
                        "`scoped_by` reads `{parent}`, which isn't a field of `{}`",
                        res.slug()
                    ));
                };
                let unfit = if parent == name {
                    Some("the field itself")
                } else if parent == res.id_field() {
                    Some("the key")
                } else if column.computed || column.is_relation_derived() || matches!(column.kind, FieldType::Many(_)) {
                    Some("not a stored column")
                } else if column.is_write_only() || column.kind == FieldType::Password {
                    Some("write-only")
                } else {
                    None
                };
                if let Some(why) = unfit {
                    return fail(format!(
                        "`scoped_by`'s parent column `{parent}` is {why}; use a stored, readable column of `{}`",
                        res.slug()
                    ));
                }
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push((field.name.clone(), problem));
        }
    }
    problems
}

/// The write-purpose set of a declared belongs-to field under one controller value.
pub(crate) struct WriteSet {
    pub(crate) target: Arc<dyn ErasedResource>,
    pub(crate) mode: Trashed,
    pub(crate) scope: Option<FilterExpr>,
    /// The scope's relation predicates, planned for the actor.
    pub(crate) terms: RelationTerms,
}

/// `value` as an operand of `field`'s column, typed by its kind; `None` when it isn't one.
pub(crate) fn operand(field: &FieldDef, value: &Value) -> Option<FilterValue> {
    match (&field.kind, value) {
        (FieldType::Integer, Value::Number(number)) => number.as_i64().map(FilterValue::Int),
        (FieldType::Integer, Value::String(text)) => text.parse().ok().map(FilterValue::Int),
        (FieldType::Uuid, Value::String(text)) => text.parse().ok().map(FilterValue::Uuid),
        (FieldType::String | FieldType::Text | FieldType::Enum(_), Value::String(text)) => {
            Some(FilterValue::Str(text.clone()))
        }
        (FieldType::String | FieldType::Text, Value::Number(number)) => Some(FilterValue::Str(number.to_string())),
        _ => None,
    }
}

/// `operand` for a `scoped_by` child column. One that is itself a belongs-to (the demo's
/// `cities.country_id`) holds its target's key, so the value binds as that key column.
fn child_operand(rt: &PanelRuntime, child: &FieldDef, value: &Value) -> Option<FilterValue> {
    match &child.kind {
        FieldType::Relation(relation) => {
            let target = rt.resource(&relation.target_resource)?;
            operand(target.field(target.id_field())?, value)
        }
        _ => operand(child, value),
    }
}

/// The `relatable_scope` clause of `field`, bound to `target` (its relation predicates pass
/// availability); `Err(())` when one doesn't, so the write purposes are unavailable.
pub(crate) fn clause(rt: &PanelRuntime, field: &FieldDef, target: &str) -> Result<Option<FilterExpr>, ()> {
    let Some(scope) = field.relatable.as_ref().and_then(|relatable| relatable.scope.as_ref()) else {
        return Ok(None);
    };
    if !scope.has_related() {
        return Ok(Some(scope.clone()));
    }
    super::read::bind(rt, scope, target).map(Some).map_err(|_| ())
}

/// [`clause`] with its relation predicates planned for `ctx`'s actor, each correlated with the
/// target's table. `None` when the clause is unavailable or a predicate has no plan for them: then
/// nothing is eligible.
///
/// # Errors
///
/// A plan's error other than a refusal.
pub(crate) async fn scope_terms(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    field: &FieldDef,
    target: &str,
) -> BackroomResult<Option<(Option<FilterExpr>, RelationTerms)>> {
    let Ok(clause) = clause(rt, field, target) else {
        return Ok(None);
    };
    let mut terms = RelationTerms::default();
    // Many predicates in one statement opt out of MySQL's semijoins (`sql::SEMIJOIN_MAX`).
    let no_semijoin = clause.iter().map(super::read::relation_count).sum::<usize>() > super::sql::SEMIJOIN_MAX;
    for node in clause.iter().flat_map(FilterExpr::related_nodes) {
        match super::plan::predicate(rt, ctx, node, None, no_semijoin).await {
            Ok(Some(condition)) => terms.predicates.push((node.clone(), condition)),
            Ok(None) => return Ok(None),
            Err(error) if error.is_forbidden() => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some((clause, terms)))
}

/// The rows of `target` that `query` lists under `scope` and its relation `terms`.
///
/// # Errors
///
/// A store error, or a store that can't apply relation terms (`403`).
pub(crate) async fn list_in(
    ctx: &AdminContext,
    target: &dyn ErasedResource,
    query: ListQuery,
    scope: Option<FilterExpr>,
    terms: &RelationTerms,
) -> BackroomResult<Vec<Value>> {
    if terms.is_empty() {
        return Ok(target.store().list(ctx, query, scope).await?.data);
    }
    target
        .store()
        .list_related(ctx, &query, scope, terms)
        .await?
        .map(|page| page.data)
        .ok_or_else(|| BackroomError::Forbidden("This resource can't apply that filter.".into()))
}

/// `eligible_for_write(field, controller)` for `source`'s declared belongs-to `field`, with
/// `controller` the effective value of its `scoped_by` parent column (ignored without one).
/// `None` when nothing is eligible: the actor can't list or open the target, the clause is
/// unavailable, or the controller is `null` (or doesn't bind to the child column).
///
/// # Errors
///
/// An authorization or store error other than a refusal.
pub(crate) async fn write_set(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    field: &FieldDef,
    controller: Option<&Value>,
) -> BackroomResult<Option<WriteSet>> {
    plan_set(rt, ctx, field, controller, false).await
}

/// A template has no controller yet. Check authority and child readability without
/// constructing or executing a predicate with an invented parent value.
pub(crate) async fn available(rt: &PanelRuntime, ctx: &AdminContext, field: &FieldDef) -> BackroomResult<bool> {
    Ok(plan_set(rt, ctx, field, None, true).await?.is_some())
}

async fn plan_set(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    field: &FieldDef,
    controller: Option<&Value>,
    template: bool,
) -> BackroomResult<Option<WriteSet>> {
    let Some(relation) = field.relation() else {
        return Ok(None);
    };
    let Some(target) = rt.resource(&relation.target_resource).cloned() else {
        return Ok(None);
    };
    let purpose = super::plan::Purpose::Eligible(super::plan::EligibleOp::Set);
    let Some((mode, mut scopes)) = super::plan::target_set(target.as_ref(), ctx, purpose).await? else {
        return Ok(None);
    };
    let Some((clause, terms)) = scope_terms(rt, ctx, field, target.slug()).await? else {
        return Ok(None);
    };
    scopes.extend(clause);
    if let Some(scoped) = field
        .relatable
        .as_ref()
        .and_then(|relatable| relatable.scoped_by.as_ref())
    {
        // A child column the actor can't read is no scope they may use: listing or writing by it
        // would tell its value for every target row.
        let Some(child) = target
            .field(&scoped.child)
            .filter(|child| can_read_field(&ctx.actor, child))
        else {
            return Ok(None);
        };
        if !template {
            let Some(value) = controller
                .filter(|value| !value.is_null())
                .and_then(|value| child_operand(rt, child, value))
            else {
                return Ok(None);
            };
            scopes.push(FilterExpr::Eq {
                col: scoped.child.clone(),
                val: value,
            });
        }
    }
    let scope = match scopes.len() {
        0 => None,
        1 => scopes.pop(),
        _ => Some(FilterExpr::And(scopes)),
    };
    Ok(Some(WriteSet {
        target,
        mode,
        scope,
        terms,
    }))
}

/// Whether `set` holds the record keyed `key`.
///
/// # Errors
///
/// A store error.
pub(crate) async fn contains(ctx: &AdminContext, set: &WriteSet, key: &Value) -> BackroomResult<bool> {
    let target = set.target.as_ref();
    let Some(id) = target.field(target.id_field()) else {
        return Ok(false);
    };
    let Some(key) = operand(id, key) else {
        return Ok(false);
    };
    let query = ListQuery {
        page: 1,
        per_page: 1,
        filter: Some(FilterExpr::Eq {
            col: target.id_field().to_owned(),
            val: key,
        }),
        ..ListQuery::default()
    };
    let rows = list_in(
        &ctx.with_trashed(set.mode),
        target,
        query,
        set.scope.clone(),
        &set.terms,
    )
    .await?;
    Ok(!rows.is_empty())
}

/// Whether `key` is eligible for `field` under `controller` (`false` when nothing is).
///
/// # Errors
///
/// As [`write_set`] and [`contains`].
pub(crate) async fn eligible(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    field: &FieldDef,
    controller: Option<&Value>,
    key: &Value,
) -> BackroomResult<bool> {
    match write_set(rt, ctx, field, controller).await? {
        Some(set) => contains(ctx, &set, key).await,
        None => Ok(false),
    }
}

/// The value of `field`'s `scoped_by` parent column in `row`.
pub(crate) fn controller<'a>(field: &FieldDef, row: &'a serde_json::Map<String, Value>) -> Option<&'a Value> {
    let scoped = field.relatable.as_ref()?.scoped_by.as_ref()?;
    row.get(&scoped.parent)
}

/// Whether the actor reads the target column `field`'s `scoped_by` matches its parent against
/// (true without a `scoped_by`).
fn child_read(rt: &PanelRuntime, ctx: &AdminContext, field: &FieldDef) -> bool {
    let Some(scoped) = field
        .relatable
        .as_ref()
        .and_then(|relatable| relatable.scoped_by.as_ref())
    else {
        return true;
    };
    field
        .relation()
        .and_then(|relation| rt.resource(&relation.target_resource))
        .and_then(|target| target.field(&scoped.child))
        .is_some_and(|child| can_read_field(&ctx.actor, child))
}

/// The options `purpose` values `field` takes for `actor`, `display` first: a declared belongs-to
/// field adds `create` / `set` where the actor may write it on that operation, a many field adds
/// its writes (`create` and `set` in field mode, `attach` in either), and any other field (an
/// undeclared belongs-to field, or one with an option provider) lists for display only. Each
/// write purpose still checks its own gate per request.
pub(crate) fn option_purposes(field: &FieldDef, actor: &crate::context::Actor) -> Vec<&'static str> {
    use crate::schema::{ManyMode, WriteOp};
    use crate::security::can_write_field_on;

    let mut purposes = vec!["display"];
    match &field.kind {
        FieldType::Many(many) => {
            if many.mode == ManyMode::Field {
                purposes.extend(["create", "set"]);
            }
            purposes.push("attach");
        }
        _ if field.options_with.is_none() && declared(field) => {
            if can_write_field_on(actor, field, WriteOp::Create) {
                purposes.push("create");
            }
            if can_write_field_on(actor, field, WriteOp::Update) {
                purposes.push("set");
            }
        }
        _ => {}
    }
    purposes
}

/// The `scoped_by` parent column of `field`, if any.
pub(crate) fn parent(field: &FieldDef) -> Option<&str> {
    Some(field.relatable.as_ref()?.scoped_by.as_ref()?.parent.as_str())
}

/// Whether the actor reads the key and label columns the options list.
pub(crate) fn readable_options(ctx: &AdminContext, target: &dyn ErasedResource, display: &str) -> bool {
    let readable = |name: &str| {
        target
            .field(name)
            .is_some_and(|field| can_read_field(&ctx.actor, field))
    };
    readable(target.id_field()) && readable(display)
}

/// The write-purpose options of `source`'s belongs-to `field` (`purpose` is
/// `create` or `set`). A declared field lists `eligible_for_write` under `args.with`'s controller,
/// after the source op, the source row (`set`: in `Get ∩ Update`, else `404`), the field write and
/// the `with` reads are authorized; `args.key` asks for that one key instead of a search. An
/// undeclared field answers only the key probe, by the target's `Get` scope (its write check).
///
/// # Errors
///
/// `422` naming a wrong argument, `403` / `404` as above, or a store error.
#[allow(
    clippy::too_many_arguments,
    reason = "one request's parts, as `enforce::options_for` takes them"
)]
pub(crate) async fn options(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    source: &dyn ErasedResource,
    field: &FieldDef,
    op: crate::schema::WriteOp,
    args: &crate::security::enforce::OptionsArgs,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<crate::security::enforce::RelationOption>> {
    use crate::i18n::msg;
    use crate::security::enforce::{RelationOption, authorize};
    use crate::security::{Op, can_write_field_on};

    let Some(relation) = field.relation() else {
        return Err(super::options::denied());
    };
    let target = rt
        .resource(&relation.target_resource)
        .cloned()
        .ok_or_else(super::options::denied)?;
    if !readable_options(ctx, target.as_ref(), &relation.display_field) {
        return Err(super::options::denied());
    }
    let option = |row: &serde_json::Map<String, Value>| RelationOption {
        value: row.get(target.id_field()).cloned().unwrap_or(Value::Null),
        label: row.get(&relation.display_field).cloned().unwrap_or(Value::Null),
    };
    // An undeclared field keeps display options; only the key probe takes a write purpose.
    if !declared(field) && args.key.is_none() {
        return Err(BackroomError::invalid_field(
            "purpose",
            crate::i18n::Text::from(format!("`{}` takes `purpose=display` only.", field.name)),
        ));
    }
    let parents: Vec<&str> = parent(field).into_iter().collect();
    // The field's write and its parents' reads, before the arguments are read.
    let actor = &ctx.actor;
    if !can_write_field_on(actor, field, op)
        || !parents
            .iter()
            .all(|name| source.field(name).is_some_and(|column| can_read_field(actor, column)))
    {
        return Err(super::options::denied());
    }
    match (op, &args.id) {
        (crate::schema::WriteOp::Update, None) => {
            return Err(BackroomError::invalid_field("id", msg!("options.set_needs_id")));
        }
        (crate::schema::WriteOp::Create, Some(_)) => {
            return Err(BackroomError::invalid_field("id", msg!("options.create_takes_no_id")));
        }
        _ => {}
    }
    if args.with.len() != parents.len() || args.with.keys().any(|name| !parents.contains(&name.as_str())) {
        let columns = if parents.is_empty() {
            "(none)".to_owned()
        } else {
            parents.join(", ")
        };
        return Err(BackroomError::invalid_field(
            "with",
            msg!("options.with_columns", columns = columns),
        ));
    }
    if !declared(field) {
        // The key probe of an undeclared field is answered by the target's `Get` scope.
        let Some(text) = args.key.as_ref().and_then(key_text) else {
            return Ok(Vec::new());
        };
        return match crate::security::enforce::get_unprojected(target.as_ref(), ctx, &text).await {
            Ok(row) => Ok(row.as_object().map(option).into_iter().collect()),
            Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => Ok(Vec::new()),
            Err(error) => Err(error),
        };
    }
    // Authorization before any controller-dependent query.
    let source_op = match op {
        crate::schema::WriteOp::Create => Op::Create,
        crate::schema::WriteOp::Update => Op::Update,
    };
    let write_scope = authorize(source, ctx, source_op).await?;
    if let Some(id) = &args.id {
        let get = match authorize(source, ctx, Op::Get).await {
            Ok(scope) => scope,
            Err(error) if error.is_forbidden() => return Err(BackroomError::NotFound),
            Err(error) => return Err(error),
        };
        let scope = FilterExpr::and_opt(write_scope, get);
        if source.store().get(ctx, id.clone(), scope).await?.is_none() {
            return Err(BackroomError::NotFound);
        }
    }
    let controller = parents.first().and_then(|name| args.with.get(*name));
    if let (Some(name), Some(value)) = (parents.first(), controller) {
        let scoped = field
            .relatable
            .as_ref()
            .and_then(|relatable| relatable.scoped_by.as_ref());
        let child = scoped.and_then(|scoped| target.field(&scoped.child));
        if !value.is_null() && child.and_then(|child| child_operand(rt, child, value)).is_none() {
            return Err(BackroomError::invalid_field(
                format!("with[{name}]"),
                msg!("options.with_value", name = *name),
            ));
        }
        if value.is_null() {
            return Ok(Vec::new());
        }
    }
    let set = write_set(rt, ctx, field, controller)
        .await?
        .ok_or_else(super::options::denied)?;
    let target_ctx = ctx.with_trashed(set.mode);
    let filter = if let Some(key) = &args.key {
        let id = target.field(target.id_field()).ok_or_else(super::options::denied)?;
        let Some(key) = operand(id, key) else {
            return Ok(Vec::new());
        };
        Some(FilterExpr::Eq {
            col: target.id_field().to_owned(),
            val: key,
        })
    } else {
        match q.map(str::trim).filter(|term| !term.is_empty()) {
            None => None,
            Some(term) => {
                let display = target
                    .field(&relation.display_field)
                    .ok_or_else(super::options::denied)?;
                match super::options::term_filter(display, term) {
                    Some(filter) => Some(filter),
                    None => return Ok(Vec::new()),
                }
            }
        }
    };
    let sort = (crate::security::enforce::can_sort(target.as_ref(), actor, &relation.display_field)
        && target.store().capabilities().sortable)
        .then(|| crate::resource::Sort {
            field: relation.display_field.clone(),
            descending: false,
            by_key: false,
        });
    let query = ListQuery {
        page: 1,
        per_page: limit.clamp(1, 50),
        sort,
        filter,
        ..ListQuery::default()
    };
    let rows = list_in(&target_ctx, target.as_ref(), query, set.scope, &set.terms).await?;
    Ok(rows.iter().filter_map(Value::as_object).map(option).collect())
}

/// A key as the text `get` takes.
fn key_text(key: &Value) -> Option<String> {
    match key {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The manifest hints of `res`'s relation fields in `fields` (the actor's field
/// schemas): `x-admin.picker = { purpose: "write", with }` on a declared belongs-to field, and
/// `x-admin.create_inline` when the actor may create the target with its create form.
pub(crate) async fn publish(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    fields: &mut [crate::wire::manifest::FieldSchema],
) {
    for schema in fields {
        let Some(field) = res.field(&schema.admin.name) else {
            continue;
        };
        // A picker the actor can fill: they read every parent column it is scoped by.
        let parents_read =
            parent(field).is_none_or(|name| res.field(name).is_some_and(|column| can_read_field(&ctx.actor, column)));
        if declared(field) && parents_read && child_read(rt, ctx, field) {
            schema.admin.picker(Some(crate::wire::manifest::PickerHints {
                purpose: "write",
                with: parent(field).into_iter().map(str::to_owned).collect(),
            }));
        }
        // The `purpose` values `GET …/options?field=` takes for it, so a client knows before it
        // asks that a field lists for display only.
        if field.relation().is_some() || matches!(field.kind, FieldType::Many(_)) || field.options_with.is_some() {
            schema.admin.option_purposes(Some(
                option_purposes(field, &ctx.actor)
                    .into_iter()
                    .map(crate::wire::manifest::OptionPurpose::from_name)
                    .collect(),
            ));
        }
        if !field.create_inline {
            continue;
        }
        let slug = match &field.kind {
            FieldType::Relation(relation) => &relation.target_resource,
            FieldType::Many(many) => &many.target_resource,
            _ => continue,
        };
        let Some(target) = rt.resource(slug) else { continue };
        // The SPA creates through the target's manifest entry, which `List` puts there.
        let allowed = async |op| {
            crate::security::enforce::authorize(target.as_ref(), ctx, op)
                .await
                .is_ok()
        };
        let creates = target.store().capabilities().create
            && crate::security::enforce::can_create_with_fields(
                target.as_ref(),
                &ctx.actor,
                &crate::security::enforce::readable_inline(rt, ctx, target.as_ref()).await,
            )
            && allowed(crate::security::Op::Create).await
            && allowed(crate::security::Op::List).await;
        if creates {
            schema.admin.create_inline(Some(true));
        }
    }
}
