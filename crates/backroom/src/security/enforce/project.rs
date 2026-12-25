//! What the actor may read: row projection, relation labels, record versions and record titles.

use super::*;

/// Strips every field `actor` may not read, the key field included.
pub fn project(res: &dyn ErasedResource, actor: &Actor, row: Value) -> Value {
    let Value::Object(object) = row else {
        return Value::Null;
    };
    let projected: Map<String, Value> = object
        .into_iter()
        .filter(|(name, _)| res.field(name).is_some_and(|field| can_read_field(actor, field)))
        .collect();
    Value::Object(projected)
}

/// The fields `actor` may read. `S`-local: relation-derived fields aren't among them,
/// since whether an actor reads one depends on the target; see `readable_fields_with`.
pub fn readable_fields<'a>(res: &'a dyn ErasedResource, actor: &'a Actor) -> impl Iterator<Item = &'a FieldDef> + 'a {
    res.fields()
        .iter()
        .filter(move |field| !field.is_relation_derived() && can_read_field(actor, field))
}

/// [`readable_fields`], with the relation-derived fields `availability` lets `actor` use, in
/// field order.
pub(crate) fn readable_fields_with<'a>(
    res: &'a dyn ErasedResource,
    actor: &'a Actor,
    availability: &'a crate::relations::Availability,
) -> impl Iterator<Item = &'a FieldDef> + 'a {
    res.fields()
        .iter()
        .filter(move |field| availability.reads(actor, field))
}

/// A field the actor may read and that carries `flag` (anti-side-channel rule): unknown,
/// hidden, and unflagged fields are all the same `403`.
pub(crate) fn usable_field<'a>(
    res: &'a dyn ErasedResource,
    actor: &Actor,
    name: &str,
    flag: fn(&FieldDef) -> bool,
    verb: &str,
) -> BackroomResult<&'a FieldDef> {
    match res.field(name) {
        Some(field) if flag(field) && can_read_field(actor, field) => Ok(field),
        Some(field) if verb == "filter" && plainly_unfilterable(actor, field) => Err(unfilterable(name)),
        _ => Err(BackroomError::Forbidden(
            format!("You can't {verb} by `{name}`.").into(),
        )),
    }
}

/// Whether `field` is a column the actor reads that just isn't filterable: saying so tells them
/// nothing the schema doesn't, and points them at what they can filter by.
pub(crate) fn plainly_unfilterable(actor: &Actor, field: &FieldDef) -> bool {
    !field.filterable
        && can_read_field(actor, field)
        && !field.is_relation_derived()
        && !matches!(field.kind, FieldType::Many(_))
}

/// The refusal of a filter on a readable column that isn't filterable.
pub(crate) fn unfilterable(name: &str) -> BackroomError {
    BackroomError::Forbidden(msg!("refusal.filter_unfilterable", name = name))
}

/// For each readable belongs-to field, the related records' display values by id
/// (`{"author_id": {"1": "Jane Doe"}}`).
pub type Labels = std::collections::BTreeMap<String, std::collections::BTreeMap<String, Value>>;

/// A list page with its relation labels.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "`GET /resources/{slug}` and a record's tab: a list page with its relation labels\n(`backroom::enforce::ListResponse`).",
        rename = "ListReply"
    )
)]
#[non_exhaustive]
pub struct ListResponse {
    /// The page.
    #[serde(flatten)]
    #[cfg_attr(feature = "wire-contract", schemars(description = "1-based page."))]
    pub page: ListPage,
    /// The relation labels for the page's rows.
    pub labels: Labels,
    /// Each row's `version` by key (the value a read of the record answers), to send back as an
    /// action's `expected_versions`: for agents and services, and for people who ask
    /// (`versions=1`). Absent when the reader can't read the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<std::collections::BTreeMap<String, String>>,
    /// With `with=summaries`: the column summaries over every row the list selects, by field;
    /// empty when the total isn't exact (or wasn't counted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summaries: Option<std::collections::BTreeMap<String, crate::list_shape::SummaryValue>>,
    /// An opaque cursor for the next page of the same list, when there is one: send it back as
    /// `cursor` (never with `page`). Absent past the last page, on a list that can't continue from
    /// a cursor, and without an application key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "String",
            description = "An opaque cursor for the next page of the same list, when there is one."
        )
    )]
    pub next_cursor: Option<String>,
}

/// A relation field whose labels the actor may see: the target's `Op::List` scope and readable key
/// and display fields.
pub(crate) struct LabelSource {
    pub(crate) field: String,
    target: Arc<dyn ErasedResource>,
    scope: Option<FilterExpr>,
    display: String,
    /// The target's own trash mode: trashed targets are named only for actors with trash access
    /// on that target, never because of the page's mode.
    trashed: crate::context::Trashed,
}

pub(crate) async fn label_sources(rt: &PanelRuntime, ctx: &AdminContext, res: &dyn ErasedResource) -> Vec<LabelSource> {
    let mut sources = Vec::new();
    // A field-mode many field's keys are labelled like a belongs-to key (its values are in
    // a row only when the actor has a plan for it).
    let many = res.fields().iter().filter_map(|field| match &field.kind {
        FieldType::Many(many) if many.mode == crate::schema::ManyMode::Field && can_read_field(&ctx.actor, field) => {
            Some((field, many.target_resource.as_str(), many.display_field.as_str()))
        }
        _ => None,
    });
    let belongs_to = readable_fields(res, &ctx.actor).filter_map(|field| {
        field.relation().map(|relation| {
            (
                field,
                relation.target_resource.as_str(),
                relation.display_field.as_str(),
            )
        })
    });
    for (field, target_resource, display_field) in belongs_to.chain(many) {
        let Some(target) = rt.resource(target_resource) else {
            continue;
        };
        let readable = |name: &str| {
            target
                .field(name)
                .is_some_and(|field| can_read_field(&ctx.actor, field))
        };
        if !readable(target.id_field()) || !readable(display_field) || !target.store().supports_filter_expr() {
            continue;
        }
        let with_trash = if target.store().soft_delete_column().is_some() {
            trash_scope(target.as_ref(), ctx, Op::List, crate::context::Trashed::With)
                .await
                .ok()
        } else {
            None
        };
        let found = match with_trash {
            Some(found) => Some(found),
            None => authorize(target.as_ref(), ctx, Op::List)
                .await
                .ok()
                .map(|scope| (crate::context::Trashed::Without, scope)),
        };
        if let Some((trashed, scope)) = found {
            sources.push(LabelSource {
                field: field.name.clone(),
                target: Arc::clone(target),
                scope,
                display: display_field.to_owned(),
                trashed,
            });
        }
    }
    sources
}

/// A key as the label map's string key (`1`, `"a"` → `a`).
pub(crate) fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A key as a typed filter value (`7` stays an integer).
pub(crate) fn key_value(value: &Value) -> Option<crate::security::FilterValue> {
    match value {
        Value::String(text) => Some(crate::security::FilterValue::Str(text.clone())),
        Value::Number(number) => Some(match number.as_i64() {
            Some(int) => crate::security::FilterValue::Int(int),
            // Unsigned ids past `i64::MAX`; the store parses the text into the key's type.
            None => crate::security::FilterValue::Str(number.to_string()),
        }),
        _ => None,
    }
}

/// The most ids one label query asks for.
pub(super) const LABEL_BATCH: usize = 100;

pub(crate) async fn lookup_labels(
    ctx: &AdminContext,
    sources: &[LabelSource],
    rows: &[Value],
) -> BackroomResult<Labels> {
    let mut labels = Labels::new();
    for source in sources {
        let ids: std::collections::BTreeMap<String, crate::security::FilterValue> = rows
            .iter()
            .filter_map(|row| row.get(&source.field))
            // A many field's value is a list of keys.
            .flat_map(|value| match value {
                Value::Array(items) => items.iter().collect::<Vec<_>>(),
                value => vec![value],
            })
            .filter_map(|value| Some((key_text(value)?, key_value(value)?)))
            .collect();
        let ids: Vec<crate::security::FilterValue> = ids.into_values().collect();
        let key = source.target.id_field();
        for batch in ids.chunks(LABEL_BATCH) {
            let query = ListQuery {
                page: 1,
                per_page: batch.len() as u64,
                filter: Some(FilterExpr::In {
                    col: key.to_owned(),
                    vals: batch.to_vec(),
                }),
                ..ListQuery::default()
            };
            let target_ctx = ctx.with_trashed(source.trashed);
            let found = source
                .target
                .store()
                .list(&target_ctx, query, source.scope.clone())
                .await?
                .data;
            let entry = labels.entry(source.field.clone()).or_default();
            for row in found {
                if let (Some(id), Some(label)) = (row.get(key).and_then(key_text), row.get(&source.display)) {
                    entry.insert(id, label.clone());
                }
            }
        }
    }
    Ok(labels)
}

/// The relation labels of `rows` (rows of `res`) that `ctx`'s actor may see.
///
/// # Errors
///
/// Returns a target store's error.
pub async fn labels(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    rows: &[Value],
) -> BackroomResult<Labels> {
    lookup_labels(ctx, &label_sources(rt, ctx, res).await, rows).await
}

/// [`list`] with the page's relation labels.
///
/// # Errors
///
/// As [`list`].
pub async fn list_labelled(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    request: ListRequest,
) -> BackroomResult<ListResponse> {
    let res = resource(rt, slug)?.as_ref();
    // Agents and services always read the versions they may act on; people ask for them.
    let versions = request.versions || !ctx.actor.is_human();
    let row_actions = request.with_row_actions;
    let summaries = request.with_summaries;
    let mut listed = cursor::listed(rt, res, ctx, request).await?;
    listed.versions = versions;
    listed.row_actions = row_actions;
    listed.summaries = summaries;
    let mut page = read_page(rt, res, listed).await?;
    let labels = labels(rt, ctx, res, &page.page.data).await?;
    let versions = page.versions.take();
    let summaries = page.summaries.take();
    let next_cursor = page.next_cursor.take();
    Ok(ListResponse {
        page,
        labels,
        versions,
        summaries,
        next_cursor,
    })
}

/// Hash a supplied state row after applying field permissions. This synchronous helper
/// cannot check the tenant of linked records. Use a read reply's version for write preconditions.
pub fn version(res: &dyn ErasedResource, actor: &Actor, row: &Value) -> String {
    projected_version(res, &project(res, actor, row.clone()))
}

/// Mask links on a copy. The original state remains available to hooks and frozen work.
pub(crate) async fn visible_version(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    row: &Value,
) -> BackroomResult<String> {
    let mut visible = row.clone();
    crate::tenancy::LinkGuard::new(rt, ctx, res)
        .hide(ctx, std::slice::from_mut(&mut visible))
        .await?;
    Ok(version(res, &ctx.actor, &visible))
}

/// [`version`] of a row that is already projected for the actor (computed fields dropped, in
/// defence: store rows never carry them).
pub(super) fn projected_version(res: &dyn ErasedResource, projected: &Value) -> String {
    let stored = match projected {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(name, _)| {
                    !res.field(name).is_some_and(|field| {
                        field.computed || field.is_relation_derived() || matches!(field.kind, FieldType::Many(_))
                    })
                })
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    };
    let mut hash = crate::schema::canonical::canonical_hash(&stored);
    hash.truncate(32);
    hash
}

/// The titles of a target resource's records that widget table cells name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecordTitles {
    /// The actor can't list the target or read its key: every key is suppressed (`null`).
    pub suppressed: bool,
    /// Title and link by key.
    pub titles: std::collections::BTreeMap<String, crate::data::RecordTitle>,
}

/// The titles of records `ids` of resource `slug` for widget `Record` cells, in two batched
/// queries: `key IN (..)` in the target's `Op::List` scope (a title only when the actor may read
/// both the key and the title field), and the same in its `Op::Get` scope for `link`. When the
/// actor can't list the target or read its key, every key is suppressed: a raw key is never shown
/// to someone who couldn't read it.
///
/// # Errors
///
/// Returns a store's error.
pub(crate) async fn record_titles(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    ids: &[Value],
    export: bool,
) -> BackroomResult<RecordTitles> {
    use crate::data::RecordTitle;
    use crate::security::FilterValue;

    let suppressed = RecordTitles {
        suppressed: true,
        titles: std::collections::BTreeMap::new(),
    };
    let Some(res) = rt.resource(slug) else {
        return Ok(suppressed);
    };
    let res = res.as_ref();
    let key = res.id_field();
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field));
    if !readable(key) {
        return Ok(suppressed);
    }
    let mut list_scope = match authorize(res, ctx, Op::List).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Ok(suppressed),
        Err(error) => return Err(error),
    };
    // A CSV shows only keys in the list and export scopes of the record's resource.
    if export {
        match authorize(res, ctx, Op::Export).await {
            Ok(scope) => list_scope = FilterExpr::and_opt(list_scope, scope),
            Err(error) if error.is_forbidden() => return Ok(suppressed),
            Err(error) => return Err(error),
        }
    }
    let mut titles = std::collections::BTreeMap::new();
    // A store that can't filter by key can't tell a key in scope from one outside it,
    // so every key is masked (fail closed).
    if !res.store().supports_filter_expr() {
        return Ok(suppressed);
    }
    let vals: Vec<FilterValue> = ids
        .iter()
        .filter_map(|id| match id {
            Value::String(text) => Some(FilterValue::Str(text.clone())),
            Value::Number(number) => Some(
                number
                    .as_i64()
                    .map_or_else(|| FilterValue::Str(number.to_string()), FilterValue::Int),
            ),
            _ => None,
        })
        .collect();
    // Links only: a CSV has none, so it never asks the `Get` scope (whose store fault would
    // otherwise fail an export the list and export scopes allow).
    let get_scope = if export {
        None
    } else {
        authorize(res, ctx, Op::Get).await.ok()
    };
    let title_field = res.title_field().filter(|title| readable(title));
    // In batches no store caps, so no title is silently dropped.
    for batch in vals.chunks(MAX_PER_PAGE as usize) {
        let keys = |scope: Option<FilterExpr>| ListQuery {
            page: 1,
            per_page: batch.len() as u64,
            sort: None,
            then_sort: Vec::new(),
            filter: FilterExpr::and_opt(
                scope,
                Some(FilterExpr::In {
                    col: key.to_owned(),
                    vals: batch.to_vec(),
                }),
            ),
            search: None,
            // The batch is the whole answer: no total, no next page.
            peek: false,
            after: None,
            group: None,
            bounds: false,
        };
        let listed = res.store().list(ctx, keys(list_scope.clone()), None).await?;
        for row in &listed.data {
            let Some(id) = row.get(key) else { continue };
            let title = title_field
                .and_then(|field| row.get(field))
                .and_then(|value| match value {
                    Value::Null => None,
                    Value::String(text) => Some(text.clone()),
                    other => Some(other.to_string()),
                })
                // An empty title reads as none, so the key shows instead.
                .filter(|title| !title.trim().is_empty());
            titles.insert(crate::widget::key_text(id), RecordTitle { title, link: false });
        }
        if let Some(get_scope) = &get_scope {
            let gettable = res.store().list(ctx, keys(get_scope.clone()), None).await?;
            for row in &gettable.data {
                if let Some(entry) = row.get(key).and_then(|id| titles.get_mut(&crate::widget::key_text(id))) {
                    entry.link = true;
                }
            }
        }
    }
    Ok(RecordTitles {
        suppressed: false,
        titles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn label_keys_keep_unsigned_ids_beyond_i64() {
        use crate::security::FilterValue;
        assert_eq!(key_value(&json!(7)), Some(FilterValue::Int(7)));
        assert_eq!(
            key_value(&json!(u64::MAX)),
            Some(FilterValue::Str(u64::MAX.to_string()))
        );
        assert_eq!(key_text(&json!(u64::MAX)), Some(u64::MAX.to_string()));
    }
}
