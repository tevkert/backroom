//! A draft uses ordinary scoped reads. It never enters the write or preview pipeline.
use super::*;
use crate::{draft::DraftValues, fields::when, wire::evaluation::*};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn declared(res: &dyn ErasedResource) -> bool {
    !res.draft_displays().is_empty() || res.fields().iter().any(|f| f.dependent.is_some() || relative(f))
}
fn relative(field: &FieldDef) -> bool {
    field.conditions().any(|(_, e)| e.has_relative())
}

pub(super) fn defaults(res: &dyn ErasedResource, ctx: &AdminContext) -> Row {
    res.fields()
        .iter()
        .filter(|f| can_read_field(&ctx.actor, f) && f.server.is_none())
        .filter_map(|f| Some((f.name.clone(), f.default.clone()?)))
        .collect()
}

pub(super) fn scalar(f: &FieldDef, op: WriteOp, v: &mut Value) -> Result<(), Text> {
    if when::is_empty(Some(v)) {
        *v = Value::Null;
        return Ok(());
    }
    if f.kind == FieldType::Integer
        && let Some(n) = whole_number(v)
    {
        *v = n
    }
    let mut field = f.clone();
    field.rules.clear();
    field.display = None;
    check_value(&field, op, v)?;
    if let Some((lo, hi)) = field.int_range
        && v.as_i64().is_none_or(|i| i < lo || i > hi)
    {
        return Err(msg!("rule.type_mismatch"));
    }
    Ok(())
}

pub(crate) async fn plans(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Option<Evaluation> {
    if !declared(res) {
        return None;
    }
    let create = plan(rt, ctx, res, WriteOp::Create).await.ok().map(|(p, _)| p);
    let update = plan(rt, ctx, res, WriteOp::Update).await.ok().map(|(p, _)| p);
    (create.is_some() || update.is_some()).then_some(Evaluation { create, update })
}

async fn plan(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
) -> BackroomResult<(EvaluationPlan, Option<FilterExpr>)> {
    if !declared(res) || ctx.actor.is_read_only() {
        return Err(BackroomError::NotFound);
    }
    let actor = &ctx.actor;
    let caps = res.store().capabilities();
    let inline = readable_inline(rt, ctx, res).await;
    let scope = match op {
        WriteOp::Create if caps.create && can_create_with_fields(res, actor, &inline) => {
            draft_create(res, ctx).await?;
            None
        }
        WriteOp::Update if caps.update => FilterExpr::and_opt(
            authorize(res, ctx, Op::Update).await?,
            authorize(res, ctx, Op::Get).await?,
        ),
        _ => return Err(BackroomError::NotFound),
    };
    let mut available = BTreeSet::new();
    for f in res.fields().iter().filter(|f| can_read_field(actor, f)) {
        if f.relation().is_none() || crate::relations::writable::available(rt, ctx, f).await? {
            available.insert(f.name.as_str());
        }
    }
    let mut triggers = Vec::new();
    let mut choices = Vec::new();
    let mut derived = Vec::new();
    let mut dated = false;
    for f in res
        .fields()
        .iter()
        .filter(|f| available.contains(f.name.as_str()) && !f.hidden_on(op))
    {
        if let Some(p) = &f.dependent
            && can_write_field_on(actor, f, op)
            && p.reads.iter().all(|n| available.contains(n))
        {
            let depends_on: Vec<String> = p.reads.iter().map(|s| s.to_string()).collect();
            triggers.extend(depends_on.clone());
            choices.push(ChoicePlan {
                field: f.name.clone(),
                depends_on,
            });
        }
        if f.is_conditional()
            && f.conditions()
                .flat_map(|(_, e)| when::controllers(e))
                .all(|n| available.contains(n))
        {
            dated |= relative(f);
            for name in f.conditions().flat_map(|(_, e)| when::controllers(e)) {
                if res.field(name).is_some_and(|c| {
                    can_write_field_on(actor, c, op)
                        && !c.kind.is_json()
                        && !matches!(
                            c.kind,
                            FieldType::File(_) | FieldType::Many(_) | FieldType::Password | FieldType::Inline(_)
                        )
                }) {
                    triggers.push(name.to_owned());
                }
            }
        }
    }
    let layout = res.layout();
    'display: for d in res.draft_displays() {
        if !can_read_field(actor, &d.field) || !d.reads.iter().all(|n| available.contains(n)) {
            continue;
        }
        let mut depends_on: Vec<String> = d
            .reads
            .iter()
            .filter(|n| op == WriteOp::Update || res.field(n).is_some_and(|f| f.server.is_none()))
            .map(|s| s.to_string())
            .collect();
        for l in &d.lines {
            let Some(FieldType::Inline(def)) = res
                .field(l.name)
                .filter(|f| inline.contains(l.name) && !f.hidden_on(op))
                .map(|f| &f.kind)
            else {
                continue 'display;
            };
            let Some(child) = rt.resource(&def.child) else {
                continue 'display;
            };
            let through = ctx.through_inline(res.slug());
            for &n in &l.reads {
                let Some(f) = child.field(n).filter(|f| can_read_field(actor, f)) else {
                    continue 'display;
                };
                if f.relation().is_some() && !crate::relations::writable::available(rt, &through, f).await? {
                    continue 'display;
                }
            }
            depends_on.push(l.name.to_owned());
        }
        triggers.extend(depends_on.clone());
        derived.push(DisplayPlan {
            name: d.field.name.clone(),
            label: d.field.label.clone(),
            depends_on,
            tab: layout.tab_of(&d.field).map(str::to_owned),
            panel: d.field.panel.clone(),
        });
    }
    if choices.is_empty() && derived.is_empty() && !dated {
        return Err(BackroomError::NotFound);
    }
    let mut unique = BTreeSet::new();
    triggers.retain(|n| unique.insert(n.clone()));
    Ok((
        EvaluationPlan {
            evaluates_on: triggers,
            choices,
            derived,
        },
        scope,
    ))
}

pub(crate) fn states(
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    op: WriteOp,
    row: &Row,
    stored: Option<&Row>,
) -> Vec<ConditionState> {
    let lookup = |n: &str| res.field(n);
    res.fields()
        .iter()
        .filter(|f| {
            f.is_conditional()
                && can_read_field(&ctx.actor, f)
                && !f.hidden_on(op)
                && f.conditions()
                    .flat_map(|(_, e)| when::controllers(e))
                    .all(|n| res.field(n).is_some_and(|c| can_read_field(&ctx.actor, c)))
        })
        .map(|f| {
            let f = when::resolved(ctx, res.fields(), f);
            let visible = f
                .visible_when
                .as_ref()
                .is_none_or(|e| when::holds(e, &lookup, row).unwrap_or(true));
            let readonly = f
                .readonly_when
                .as_ref()
                .is_some_and(|e| when::holds(e, &lookup, stored.unwrap_or(row)).unwrap_or(true));
            let required = visible
                && (f.required
                    || f.required_when
                        .as_ref()
                        .is_some_and(|e| when::holds(e, &lookup, row).unwrap_or(false)));
            ConditionState {
                field: f.name.clone(),
                visible_when: f.visible_when.as_ref().map(Into::into),
                readonly_when: f.readonly_when.as_ref().map(Into::into),
                required_when: f.required_when.as_ref().map(Into::into),
                visible,
                readonly,
                required,
            }
        })
        .collect()
}

pub(crate) async fn evaluate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: Option<&str>,
    expected: Option<&str>,
    data: Row,
) -> BackroomResult<EvaluationReply> {
    let read = async {
        let res = resource(rt, slug)?.as_ref();
        let ctx = &ctx.with_trashed(crate::context::Trashed::Without).fresh_form();
        let op = if id.is_some() { WriteOp::Update } else { WriteOp::Create };
        let (plan, scope) = plan(rt, ctx, res, op).await.map_err(|error| match error {
            BackroomError::Forbidden(_) => BackroomError::NotFound,
            other => other,
        })?;
        let before = if let Some(id) = id {
            let mut row = res
                .store()
                .get(ctx, id.into(), scope)
                .await?
                .ok_or(BackroomError::NotFound)?;
            check_version(rt, ctx, res, &row, expected).await?;
            crate::tenancy::LinkGuard::new(rt, ctx, res)
                .hide(ctx, std::slice::from_mut(&mut row))
                .await?;
            Some(row)
        } else {
            if expected.is_some() {
                return Err(BackroomError::invalid(msg!("refusal.draft_version")));
            }
            None
        };
        let stored = before.as_ref().and_then(Value::as_object);
        let mut row = stored.cloned().unwrap_or_else(|| defaults(res, ctx));
        let mut bodies = Row::new();
        for (name, mut value) in data {
            let field = res
                .field(&name)
                .filter(|_| plan.evaluates_on.contains(&name))
                .ok_or_else(|| BackroomError::invalid_field(name.clone(), msg!("rule.unknown_field")))?;
            if matches!(field.kind, FieldType::Inline(_)) {
                bodies.insert(name, value);
                continue;
            }
            if !can_write_field_on(&ctx.actor, field, op) {
                return Err(forbidden_fields(res, [name]));
            }
            scalar(field, op, &mut value).map_err(|m| BackroomError::invalid_field(name.clone(), m))?;
            row.insert(name, value);
        }
        let mut inline = BTreeMap::new();
        for name in &plan.evaluates_on {
            if res.field(name).is_some_and(|f| matches!(f.kind, FieldType::Inline(_))) {
                inline.insert(
                    name.as_str(),
                    inline::evaluate_rows(rt, ctx, res, name, bodies.get(name), before.as_ref()).await?,
                );
            }
        }
        let mut choices = Vec::new();
        let mut derived = Vec::new();
        for entry in plan.choices {
            let p = res
                .field(&entry.field)
                .and_then(|f| f.dependent.as_ref())
                .expect("projected provider");
            let options = if draft_eligible(rt, ctx, res, &p.reads, &row).await? {
                p.choices(ctx, slug, &entry.field, &row).await?.as_ref().clone()
            } else {
                Vec::new()
            };
            choices.push(DraftChoices {
                field: entry.field,
                options,
            });
        }
        for display in plan.derived {
            let d = res
                .draft_displays()
                .iter()
                .find(|d| d.field.name == display.name)
                .expect("projected display");
            let mut draft = DraftValues::project(ctx, &d.reads, &row);
            let mut valid = draft_eligible(rt, ctx, res, &d.reads, &row).await?;
            for l in &d.lines {
                let Some(Some(rows)) = inline.get(l.name) else {
                    valid = false;
                    break;
                };
                let Some(FieldType::Inline(def)) = res.field(l.name).map(|f| &f.kind) else {
                    unreachable!()
                };
                let child = resource(rt, &def.child)?;
                let through = ctx.through_inline(res.slug());
                for line in rows {
                    if !draft_eligible(rt, &through, child.as_ref(), &l.reads, line).await? {
                        valid = false;
                        break;
                    }
                }
                draft.lines.insert(
                    l.name.to_owned(),
                    rows.iter().map(|r| DraftValues::project(ctx, &l.reads, r)).collect(),
                );
            }
            let value = if valid {
                (d.call)(ctx, &draft)
                    .await
                    .map_err(|_| crate::draft::broken(&display.name))?
            } else {
                None
            };
            derived.push(DraftDisplay {
                name: display.name,
                value,
            });
        }
        Ok(EvaluationReply {
            today: ctx.today().to_string(),
            choices,
            derived,
            conditions: states(ctx, res, op, &row, stored),
        })
    };
    #[cfg(feature = "testing")]
    let read = crate::testing::IN_DRAFT.scope((), read);
    read.await
}

pub(crate) fn compare_days(
    ctx: &AdminContext,
    old: Vec<ConditionState>,
    conditions: Vec<ConditionState>,
) -> BackroomResult<()> {
    let decisions = |c: &ConditionState| (c.visible, c.readonly, c.required);
    if old.iter().map(decisions).ne(conditions.iter().map(decisions)) {
        return Err(BackroomError::FormDayChanged {
            today: ctx.today().to_string(),
            conditions,
        });
    }
    Ok(())
}

pub(super) fn review(
    ctx: &AdminContext,
    anchor: Option<&str>,
    res: &dyn ErasedResource,
    op: WriteOp,
    submitted: &Row,
    before: Option<&Value>,
    readable: Option<&Value>,
) -> BackroomResult<()> {
    let Some(previous) = ctx.reviewed_day(anchor)? else {
        return Ok(());
    };
    if !res.fields().iter().any(relative) {
        return Ok(());
    }
    for field in res
        .fields()
        .iter()
        .filter(|f| can_read_field(&ctx.actor, f) && !f.hidden_on(op))
    {
        for (_, expr) in field.conditions() {
            previous.check_form_bounds(expr)?;
        }
    }
    let stored = readable.and_then(Value::as_object);
    let mut row = if before.is_some() {
        stored.cloned().unwrap_or_default()
    } else {
        defaults(res, ctx)
    };
    row.extend(submitted.clone());
    let projected = |day: &AdminContext| {
        states(day, res, op, &row, stored)
            .into_iter()
            .filter(|state| {
                let f = res.field(&state.field).expect("projected field");
                relative(f)
                    && f.conditions().all(|(which, e)| {
                        when::controllers(e).iter().all(|&n| {
                            before.is_none()
                                || (which != "readonly_when" && submitted.contains_key(n))
                                || stored.is_some_and(|s| s.get(n) == before.and_then(|b| b.get(n)))
                        })
                    })
            })
            .collect()
    };
    compare_days(ctx, projected(&previous), projected(ctx))
}
