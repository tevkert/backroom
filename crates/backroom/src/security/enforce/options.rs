//! Relation and provider options: what a picker offers, and checking a written value against it.

use super::*;

/// One relation-picker option.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One relation-picker option (`backroom::security::enforce::RelationOption`).")
)]
#[non_exhaustive]
pub struct RelationOption {
    /// The target's key.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The target's key, in its JSON type.")
    )]
    pub value: Value,
    /// The target's display field.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The target's display field, in its JSON type.")
    )]
    pub label: Value,
}

/// What relation options are for (the options route's `purpose`): the display set (`display`, the
/// default, for filters and pickers that only show), or a write's eligible set (`create`, `set`,
/// `attach`). Belongs-to fields take only `display`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OptionsPurpose {
    /// The live display set.
    #[default]
    Display,
    /// The eligible set of a create's many field.
    Create,
    /// The eligible set of an update's many field (field mode).
    Set,
    /// The eligible set of an attach (field or tab mode).
    Attach,
}

/// The rest of an options request: the source row, the `scoped_by` controllers
/// and one exact key.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct OptionsArgs {
    /// The source row (`purpose=set` of a declared belongs-to field; refused for `create`).
    pub id: Option<String>,
    /// The field's `scoped_by` parent values (`with[<parent_col>]`), exactly its columns.
    pub with: std::collections::BTreeMap<String, Value>,
    /// One exact key (the inline-create probe), instead of `q`.
    pub key: Option<Value>,
}

impl OptionsPurpose {
    /// The purpose `text` names.
    ///
    /// # Errors
    ///
    /// `422` for any other text.
    pub fn parse(text: &str) -> BackroomResult<Self> {
        match text {
            "display" => Ok(Self::Display),
            "create" => Ok(Self::Create),
            "set" => Ok(Self::Set),
            "attach" => Ok(Self::Attach),
            _ => Err(BackroomError::invalid_field("purpose", msg!("options.purpose"))),
        }
    }

    /// The purpose of an options request: `text` as [`Self::parse`] reads it, where `write` (the
    /// manifest's `picker.purpose`) is `set` with a record `id` and `create` without one. With no
    /// `text`, a request that sends `with` values means the same `write`, so the scope it names is
    /// applied rather than refused; anything else is `display`.
    ///
    /// # Errors
    ///
    /// `422` for an unknown purpose.
    pub fn resolve(text: Option<&str>, has_id: bool, has_with: bool) -> BackroomResult<Self> {
        let write = || if has_id { Self::Set } else { Self::Create };
        match text {
            Some("write") => Ok(write()),
            Some(text) => Self::parse(text),
            None if has_with => Ok(write()),
            None => Ok(Self::Display),
        }
    }

    /// The write whose eligible set this purpose lists (`None` for `display`).
    pub(crate) const fn eligible_op(self) -> Option<crate::relations::plan::EligibleOp> {
        use crate::relations::plan::EligibleOp;
        match self {
            Self::Display => None,
            Self::Create => Some(EligibleOp::Create),
            Self::Set => Some(EligibleOp::Set),
            Self::Attach => Some(EligibleOp::Attach),
        }
    }
}

/// Options for the relation field `field` of resource `slug`, searched by `q`: [`options_for`]
/// with `purpose=display`.
///
/// # Errors
///
/// As [`options_for`].
pub async fn options(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    q: Option<&str>,
    limit: u64,
) -> BackroomResult<Vec<RelationOption>> {
    options_for(
        rt,
        ctx,
        slug,
        field,
        OptionsPurpose::Display,
        q,
        limit,
        &OptionsArgs::default(),
    )
    .await
}

/// Whether `ctx`'s actor may see the provider's options of `field`: they write it on
/// create (holding `Create`) or on update (holding `Update`). Checked before the provider runs.
///
/// # Errors
///
/// A policy's own error (a refusal is `false`).
pub(crate) async fn field_options_gate(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    field: &FieldDef,
) -> BackroomResult<bool> {
    for (op, write) in [
        (Op::Create, crate::schema::WriteOp::Create),
        (Op::Update, crate::schema::WriteOp::Update),
    ] {
        if !can_write_field_on(&ctx.actor, field, write) {
            continue;
        }
        match authorize(res, ctx, op).await {
            Ok(_) => return Ok(true),
            Err(error) if error.is_forbidden() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// On a create, and on an update that changes it, a field with an option provider
/// takes only an offered value (`null` passes). The value is the effective one: a default or a
/// server value counts as much as a sent one. `422` `rule.not_offered` on each other field.
///
/// # Errors
///
/// The `422`, or the provider's error.
pub(super) async fn offered_values(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    rows: &WriteRows<'_>,
    readable: Option<&Value>,
) -> BackroomResult<()> {
    validate_options(res.fields(), &ctx.actor, rows, readable, |field, provider| async move {
        provider
            .choices(ctx, &format!("field:{}.{}", res.slug(), field.name))
            .await
    })
    .await
}

async fn validate_options<'a, F>(
    definitions: &'a [FieldDef],
    actor: &Actor,
    rows: &WriteRows<'_>,
    readable: Option<&Value>,
    lookup: impl Fn(&'a FieldDef, &'a crate::provider::Provider) -> F,
) -> BackroomResult<()>
where
    F: Future<Output = BackroomResult<Arc<Vec<crate::provider::Offered>>>>,
{
    let mut fields: std::collections::BTreeMap<String, Vec<crate::i18n::Text>> = std::collections::BTreeMap::new();
    for field in definitions {
        let Some(provider) = &field.options_with else {
            continue;
        };
        let Some(value) = rows.effective.get(&field.name).filter(|value| !value.is_null()) else {
            continue;
        };
        if rows.before.is_some_and(|before| {
            before.get(&field.name) == Some(value)
                && (!rows.submitted.contains_key(&field.name)
                    || (can_read_field(actor, field) && readable.and_then(|row| row.get(&field.name)) == Some(value)))
        }) {
            continue;
        }
        let choices = lookup(field, provider).await?;
        if !crate::provider::offered(&choices, value) {
            fields
                .entry(field.name.clone())
                .or_default()
                .push(msg!("rule.not_offered"));
        }
    }
    if fields.is_empty() {
        Ok(())
    } else {
        Err(BackroomError::Validation {
            message: msg!("error.validation_failed"),
            fields,
        })
    }
}

/// Options for the relation field `field` of resource `slug` for `purpose`, searched by `q`.
///
/// A belongs-to field enforces the *target* resource's `Op::List` scope; the actor must be able to
/// read the source field and both the target's key and display field (`403` otherwise), and at
/// most 50 options come back. Its only purpose is `display` (another is `422`).
///
/// A many field lists the display set (`display`) or the eligible set (`create`, `set`,
/// `attach`, gated by `relations::eligible`), at most `limit` (1–200); its labels are the keys when
/// the display field is unreadable.
///
/// # Errors
///
/// `403` as above, `422` for a write purpose on a belongs-to field, or a store's error.
#[allow(
    clippy::too_many_arguments,
    reason = "one request's parts, as every surface sends them"
)]
pub async fn options_for(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    purpose: OptionsPurpose,
    q: Option<&str>,
    limit: u64,
    args: &OptionsArgs,
) -> BackroomResult<Vec<RelationOption>> {
    let source = resource(rt, slug)?.as_ref();
    // `key` or a search, never both; the write arguments need a write purpose.
    if args.key.is_some() && q.is_some_and(|q| !q.trim().is_empty()) {
        return Err(BackroomError::invalid_field("key", msg!("options.key_and_q")));
    }
    if purpose == OptionsPurpose::Display {
        let sent = [
            ("id", args.id.is_some()),
            ("with", !args.with.is_empty()),
            ("key", args.key.is_some()),
        ];
        if let Some((name, _)) = sent.into_iter().find(|(_, sent)| *sent) {
            return Err(BackroomError::invalid_field(
                name,
                msg!("options.write_argument", name = name),
            ));
        }
    }
    let mut source_access = false;
    for op in [Op::List, Op::Get, Op::Create, Op::Update] {
        if authorize(source, ctx, op).await.is_ok() {
            source_access = true;
            break;
        }
    }
    if !source_access {
        return Err(BackroomError::forbidden());
    }
    // A request that names no field is a missing argument, not a hidden relation.
    if field.trim().is_empty() {
        return Err(BackroomError::invalid_field("field", msg!("options.field_required")));
    }
    // A field with an option provider, for a caller who may write it.
    if let Some(candidate) = source.field(field)
        && let Some(provider) = &candidate.options_with
    {
        let unknown = || BackroomError::Forbidden(format!("`{field}` is not a relation you can read.").into());
        if !field_options_gate(source, ctx, candidate).await? {
            return Err(unknown());
        }
        if purpose != OptionsPurpose::Display {
            return Err(BackroomError::invalid_field(
                "purpose",
                format!("`{field}` takes `purpose=display` only."),
            ));
        }
        let limit = usize::try_from(limit.clamp(1, crate::provider::MAX_CHOICES as u64)).unwrap_or(20);
        let choices = provider
            .choices(ctx, &format!("field:{}.{field}", source.slug()))
            .await?;
        return Ok(crate::provider::searched(&choices, q, limit)
            .into_iter()
            .map(|choice| RelationOption {
                value: choice.value,
                label: Value::String(choice.label),
            })
            .collect());
    }
    // A many field's options, by purpose.
    if let Some(candidate) = source.field(field)
        && let FieldType::Many(many) = &candidate.kind
    {
        if !args.with.is_empty() {
            return Err(BackroomError::invalid_field(
                "with",
                msg!("options.with_columns", columns = "(none)"),
            ));
        }
        return crate::relations::many_options(rt, ctx, source, candidate, many, purpose, q, limit, args.key.as_ref())
            .await;
    }
    let relation = source
        .field(field)
        .filter(|candidate| can_read_field(&ctx.actor, candidate))
        .and_then(|candidate| candidate.relation())
        .ok_or_else(|| BackroomError::Forbidden(format!("`{field}` is not a relation you can read.").into()))?;
    // A belongs-to field's write purposes (a declared field's eligible set, or any
    // field's key probe); an undeclared field's options are otherwise for display only, its writes
    // keeping the `Get` check.
    if let Some(op) = match purpose {
        OptionsPurpose::Display => None,
        OptionsPurpose::Create => Some(WriteOp::Create),
        OptionsPurpose::Set => Some(WriteOp::Update),
        OptionsPurpose::Attach => {
            return Err(BackroomError::invalid_field(
                "purpose",
                format!("`{field}` takes `purpose=display` only."),
            ));
        }
    } {
        let candidate = source.field(field).ok_or_else(crate::relations::options::denied)?;
        return crate::relations::writable::options(rt, ctx, source, candidate, op, args, q, limit).await;
    }
    let target = resource(rt, &relation.target_resource)?.as_ref();
    let readable = |name: &str| {
        target
            .field(name)
            .is_some_and(|field| can_read_field(&ctx.actor, field))
    };
    if !readable(target.id_field()) || !readable(&relation.display_field) {
        return Err(BackroomError::Forbidden(
            "You can't read this relation's options.".into(),
        ));
    }
    let scope = authorize(target, ctx, Op::List).await?;
    let filter = q
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| FilterExpr::Contains {
            col: relation.display_field.clone(),
            val: q.to_owned(),
        });
    // By the display field only when the actor may sort by it (else newest keys first); no total.
    let sort =
        (can_sort(target, &ctx.actor, &relation.display_field) && target.store().capabilities().sortable).then(|| {
            Sort {
                field: relation.display_field.clone(),
                descending: false,
                by_key: false,
            }
        });
    let query = ListQuery {
        page: 1,
        per_page: limit.clamp(1, 50),
        sort,
        filter,
        ..ListQuery::default()
    };
    let needle = q.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let limit = usize::try_from(query.per_page).unwrap_or(50);
    let capabilities = target.store().capabilities();
    let label_text = |label: &Value| match label {
        Value::String(text) => text.to_lowercase(),
        other => other.to_string().to_lowercase(),
    };
    let mut query = query;
    let mut options = Vec::new();
    for page in 1..=OPTION_PAGES {
        query.page = page;
        let rows = target.store().list(ctx, query.clone(), scope.clone()).await?.data;
        let exhausted = (rows.len() as u64) < query.per_page;
        options.extend(
            rows.into_iter()
                .map(|row| RelationOption {
                    value: row.get(target.id_field()).cloned().unwrap_or(Value::Null),
                    label: row.get(&relation.display_field).cloned().unwrap_or(Value::Null),
                })
                .filter(|option| {
                    needle
                        .as_ref()
                        .is_none_or(|needle| label_text(&option.label).contains(needle))
                }),
        );
        let store_filtered = needle.is_none() || capabilities.filterable;
        if options.len() >= limit || exhausted || store_filtered || !capabilities.paginate {
            break;
        }
    }
    options.truncate(limit);
    Ok(options)
}

/// How many pages relation options scan when the target store can't filter by label.
const OPTION_PAGES: u64 = 20;

/// Check the group as a unit. A retained input must be backed by the same
/// projected row as the comparison. A blind caller supplying everything never
/// learns whether their tuple matched the stored one.
#[allow(clippy::too_many_arguments)]
pub(super) async fn dependent_values(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    row: &Row,
    baseline: Option<&Row>,
    readable: Option<&Value>,
    submitted: &Row,
    writes: &Row,
    final_check: bool,
) -> BackroomResult<()> {
    let mut errors = std::collections::BTreeMap::new();
    for target in res.fields() {
        let Some(p) = &target.dependent else { continue };
        let group = || std::iter::once(target.name.as_str()).chain(p.reads.iter().copied());
        let visible = |n: &str| {
            res.field(n).is_some_and(|f| can_read_field(&ctx.actor, f))
                && readable.is_some_and(|r| r.get(n) == baseline.and_then(|b| b.get(n)))
        };
        if let Some(before) = baseline {
            // A nullable selection can be absent until the store returns it as null.
            // There is then no membership to recheck, even on a blind create.
            if final_check && row.get(&target.name).is_none_or(Value::is_null) {
                continue;
            }
            let changed = |n: &str| {
                if final_check {
                    let field = res.field(n).expect("bound choice group");
                    return stored_form(field, row.get(n)) != stored_form(field, before.get(n));
                }
                row.get(n) != before.get(n) || submitted.get(n).is_some_and(|v| Some(v) != before.get(n))
            };
            let touched = group().any(|n| submitted.contains_key(n) || writes.contains_key(n));
            if !final_check && !touched {
                continue;
            }
            if !final_check && group().any(|n| !submitted.contains_key(n) && !visible(n)) {
                return Err(BackroomError::Forbidden(msg!("refusal.controller_field")));
            }
            if (final_check || group().all(visible)) && !group().any(changed) {
                continue;
            }
            if final_check
                && (readable.is_none() || group().any(|n| !res.field(n).is_some_and(|f| can_read_field(&ctx.actor, f))))
            {
                return Err(BackroomError::Forbidden(msg!("refusal.controller_field")));
            }
        }
        let Some(value) = row.get(&target.name).filter(|v| !v.is_null()) else {
            continue;
        };
        if !draft_eligible(rt, ctx, res, &p.reads, row).await?
            || !crate::provider::offered(&p.choices(ctx, res.slug(), &target.name, row).await?, value)
        {
            errors.insert(
                target.name.clone(),
                vec![if final_check {
                    msg!("rule.changed_while_saving")
                } else {
                    msg!("rule.not_offered")
                }],
            );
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

pub(super) async fn draft_eligible(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    reads: &[&str],
    row: &Row,
) -> BackroomResult<bool> {
    use crate::relations::writable;
    for &name in reads {
        let Some(field) = res.field(name).filter(|f| can_read_field(&ctx.actor, f)) else {
            return Ok(false);
        };
        if field.relation().is_some() {
            let Some(key) = row.get(name).filter(|v| !v.is_null()) else {
                return Ok(false);
            };
            if !writable::eligible(rt, ctx, field, writable::controller(field, row), key).await? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // HTTP authorization normally refuses the write first. Give the validator
    // a readable row directly to isolate its independent column check.
    #[tokio::test]
    async fn an_equal_retired_option_still_needs_the_field_read() {
        let mut field = FieldDef::new("warehouse", FieldType::String).read_roles(["admin"]);
        field.options_with = Some(crate::provider::Provider::of(|_: &AdminContext| async {
            Ok(Vec::<(String, String)>::new())
        }));
        let actor = Actor::human("worker").roles(["worker"]);
        let row = json!({"warehouse":"retired"});
        let data = row.as_object().unwrap();
        let rows = WriteRows::plain(WriteOp::Update, data, data, Some(&row));
        let error = validate_options(&[field], &actor, &rows, Some(&row), |_, _| {
            std::future::ready(Ok(Arc::new(vec![])))
        })
        .await
        .unwrap_err();
        assert_eq!(error.status().as_u16(), 422);
        assert!(error.fields().unwrap().contains_key("warehouse"));
    }
}
