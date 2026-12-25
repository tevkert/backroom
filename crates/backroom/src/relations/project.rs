//! One projection of relation payloads, and the audit rows of relation changes.
//!
//! [`project`] is the only way a stored list of related keys reaches a viewer: audit reads (here,
//! through [`audit_rows`]), approval previews, stored results, immediate replies
//! and dry runs. It keeps a key only when, **now**, the viewer may `Get` the parent (scoped, in its
//! current trash state), reads the relation field, has `T`'s display set (live rows only,
//! as many keys are) with `T`'s key readable, and the key is in that set. Hidden keys are
//! dropped with no count. Titles come only from `T`'s display field, when the viewer reads it and
//! it isn't redacted in audit.
//!
//! Audit rows of `relation.attached` / `relation.detached` store `{ "relation", "ids" }`, never
//! titles; a `.redact()` field, or an outcome other than `ok`, stores `{ "relation" }` only. When a
//! viewer can see nothing of a row, it reads [`HIDDEN`] (`after: { "redacted": HIDDEN }`) with its
//! event, actor, time and parent subject as stored, and no keys and no count. Rows are never
//! dropped, so pages and totals stay every reader's.

#![allow(
    dead_code,
    reason = "approval previews, stored results and replies use only some of these"
)]

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::eligible;
use super::plan::{Purpose, plan, target_set};
use crate::PanelRuntime;
use crate::audit::{AuditEntry, AuditLog, Outcome};
use crate::context::{AdminContext, BackroomResult};
use crate::resource::{ErasedResource, ListQuery};
use crate::schema::{FieldType, ManyDef};
use crate::security::enforce::{self, key_text, key_value};
use crate::security::{FilterExpr, can_read_field};

/// The event of keys attached to a parent's many field.
pub(crate) const ATTACHED: &str = "relation.attached";
/// The event of keys detached from a parent's many field.
pub(crate) const DETACHED: &str = "relation.detached";
/// What a relation audit row reads when the viewer can see nothing of it.
pub(crate) const HIDDEN: &str = "Changed related items you can't see";

/// The most keys one target read asks for.
const BATCH: usize = 100;

/// What a viewer may see of a stored list of related keys: the visible keys, in stored order and
/// without duplicates, and the titles of those whose title the viewer reads (by key text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Projected {
    pub(crate) keys: Vec<Value>,
    pub(crate) titles: BTreeMap<String, Value>,
}

/// The relation `rel` of the parent `parent_id` of `parent_slug` as `ctx`'s actor may see it now:
/// the many field's target and definition, or `None` when the actor may not `Get` the parent, can't
/// read the field, or has no display plan for it.
async fn sight<'a>(
    rt: &'a PanelRuntime,
    ctx: &AdminContext,
    parent_slug: &str,
    parent_id: &Value,
    rel: &str,
) -> BackroomResult<Option<(&'a dyn ErasedResource, &'a ManyDef)>> {
    let Some(res) = rt.resource(parent_slug).map(AsRef::as_ref) else {
        return Ok(None);
    };
    let Some(field) = res.field(rel) else {
        return Ok(None);
    };
    let FieldType::Many(many) = &field.kind else {
        return Ok(None);
    };
    if !can_read_field(&ctx.actor, field) {
        return Ok(None);
    }
    let Some(decl) = eligible::decl(rt, res, rel) else {
        return Ok(None);
    };
    match plan(rt, ctx, decl, Purpose::Display).await {
        Ok(Some(_)) => {}
        Ok(None) => return Ok(None),
        Err(error) if error.is_forbidden() => return Ok(None),
        Err(error) => return Err(error),
    }
    let Some(parent) = key_text(parent_id) else {
        return Ok(None);
    };
    if !enforce::visible_keys(res, ctx, std::slice::from_ref(parent_id))
        .await
        .contains(&parent)
    {
        return Ok(None);
    }
    let Some(target) = rt.resource(decl.target()).map(AsRef::as_ref) else {
        return Ok(None);
    };
    Ok(Some((target, many)))
}

/// **The one projection**: the keys among `keys` of the relation `rel` of the parent
/// `parent_id` of `parent_slug` that `ctx`'s actor may see now, with the titles it may read.
/// Nothing is visible when the actor may not `Get` the parent, can't read the field, or has no
/// display plan; hidden keys are dropped with no count.
///
/// # Errors
///
/// A scope or clause that doesn't compile, an access hook's error, or the target store's.
pub(crate) async fn project(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    parent_slug: &str,
    parent_id: &Value,
    rel: &str,
    keys: &[Value],
) -> BackroomResult<Projected> {
    match sight(rt, ctx, parent_slug, parent_id, rel).await? {
        Some((target, many)) => visible(ctx, target, many, keys).await,
        None => Ok(Projected::default()),
    }
}

/// The keys among `keys` in `target`'s live display set for `ctx`'s actor, and their titles.
async fn visible(
    ctx: &AdminContext,
    target: &dyn ErasedResource,
    many: &ManyDef,
    keys: &[Value],
) -> BackroomResult<Projected> {
    if keys.is_empty() {
        return Ok(Projected::default());
    }
    let actor = &ctx.actor;
    let readable = |name: &str| target.field(name).filter(|field| can_read_field(actor, field));
    let Some(key) = readable(target.id_field()) else {
        return Ok(Projected::default());
    };
    // Titles never come from a field the audit log masks or never shows.
    let display = readable(&many.display_field).filter(|field| !field.redact_in_audit && !field.is_write_only());
    let Some((mode, scopes)) = target_set(target, ctx, Purpose::Display).await? else {
        return Ok(Projected::default());
    };
    let scope = match scopes.len() {
        0 => None,
        1 => scopes.into_iter().next(),
        _ => Some(FilterExpr::And(scopes)),
    };
    let mut wanted: Vec<(String, Value)> = Vec::new();
    for value in keys {
        if let (Some(text), Some(_)) = (key_text(value), key_value(value))
            && !wanted.iter().any(|(seen, _)| *seen == text)
        {
            wanted.push((text, value.clone()));
        }
    }
    let read = ctx.with_trashed(mode);
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    for batch in wanted.chunks(BATCH) {
        let query = ListQuery {
            page: 1,
            per_page: batch.len() as u64,
            filter: Some(FilterExpr::In {
                col: key.name.clone(),
                vals: batch.iter().filter_map(|(_, value)| key_value(value)).collect(),
            }),
            ..ListQuery::default()
        };
        for row in target.store().list(&read, query, scope.clone()).await?.data {
            if let Some(text) = row.get(&key.name).and_then(key_text) {
                let title = display.and_then(|field| row.get(&field.name)).cloned();
                found.insert(text, title.unwrap_or(Value::Null));
            }
        }
    }
    let mut projected = Projected::default();
    for (text, value) in wanted {
        let Some(title) = found.remove(&text) else {
            continue;
        };
        projected.keys.push(value);
        if !title.is_null() {
            projected.titles.insert(text, title);
        }
    }
    Ok(projected)
}

/// The audit entry of a change to the many field `rel` of the parent row `parent` of `res`:
/// `relation.attached` when `attached`, else `relation.detached`, about the parent, storing
/// `{ "relation", "ids" }` with no titles. A `.redact()` field stores `{ "relation" }` only, and so
/// does any outcome other than `ok` (denials store no ids).
pub(crate) fn audit_entry(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    rel: &str,
    parent: &Value,
    attached: bool,
    outcome: Outcome,
    keys: &[Value],
) -> AuditEntry {
    let redacted = res.field(rel).is_none_or(|field| field.redact_in_audit);
    let mut payload = json!({ "relation": rel });
    if outcome == Outcome::Ok && !redacted {
        payload["ids"] = Value::Array(keys.to_vec());
    }
    let mut entry = AuditEntry::new(if attached { ATTACHED } else { DETACHED }, outcome)
        .resource(res.slug())
        .title(crate::audit::safe_title(rt, res, parent))
        .after(payload);
    if let Some(id) = parent.get(res.id_field()).and_then(key_text) {
        entry = entry.record(id.clone()).subject(id);
    }
    entry
}

/// The placeholder `after` of a relation audit row the viewer can see nothing of.
fn hidden() -> Value {
    json!({ "redacted": HIDDEN })
}

/// Projects every `relation.*` row of an audit page for `ctx`'s actor, in place: the
/// keys it may see now (with titles), the stored `{ "relation" }` when there were no ids to show
/// and it may see the relation, else the placeholder. Rows stay; a projection that fails shows the
/// placeholder (logged).
pub(crate) async fn audit_rows(rt: &PanelRuntime, ctx: &AdminContext, rows: &mut [AuditLog]) {
    for row in rows
        .iter_mut()
        .filter(|row| row.event == ATTACHED || row.event == DETACHED)
    {
        let after = match audit_row(rt, ctx, row).await {
            Ok(Some(after)) => after,
            Ok(None) => hidden(),
            Err(error) => {
                tracing::warn!(audit = %row.id, %error, "backroom: a relation audit row couldn't be projected; it shows as hidden");
                hidden()
            }
        };
        row.before = None;
        row.after = Some(after);
    }
}

/// What `ctx`'s actor sees of one relation audit row's `after`, or `None` for the placeholder.
async fn audit_row(rt: &PanelRuntime, ctx: &AdminContext, row: &AuditLog) -> BackroomResult<Option<Value>> {
    let stored = row.after.as_ref().and_then(Value::as_object);
    let (Some(slug), Some(subject), Some(rel)) = (
        row.resource_slug.as_deref(),
        row.subject_id.as_deref(),
        stored.and_then(|after| after.get("relation")).and_then(Value::as_str),
    ) else {
        return Ok(None);
    };
    let parent = Value::String(subject.to_owned());
    let Some((target, many)) = sight(rt, ctx, slug, &parent, rel).await? else {
        return Ok(None);
    };
    let mut after = Map::new();
    after.insert("relation".to_owned(), rel.into());
    let Some(ids) = stored.and_then(|after| after.get("ids")).and_then(Value::as_array) else {
        // A redacted field or a denial stored no ids: the relation alone, as stored.
        return Ok(Some(Value::Object(after)));
    };
    let projected = visible(ctx, target, many, ids).await?;
    if projected.keys.is_empty() {
        return Ok(None);
    }
    after.insert("ids".to_owned(), Value::Array(projected.keys));
    after.insert(
        "titles".to_owned(),
        Value::Object(projected.titles.into_iter().collect()),
    );
    Ok(Some(Value::Object(after)))
}
