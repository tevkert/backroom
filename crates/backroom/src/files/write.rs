//! File handling in a locked write: **consume upload tokens** and
//! **update the file ledger for the final row**, plus the discards of hard and force
//! deletes. Every ledger statement runs on the default connection, inside the caller's attempt, so
//! a rollback undoes it.

use laravel::db::{self, col, values};
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use super::ledger::{self, status};
use super::serve::{OCTET_STREAM, unmanaged_name};
use super::{FileDef, is_canonical, key_parent, object_hash, parent_of, token_hash};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::resource::Row;
use crate::schema::{FieldDef, FieldType};
use crate::security::enforce;

/// One consumed token: the field, its ledger row, the key and what the uploader sent.
#[derive(Clone, Debug)]
pub(crate) struct Consumed {
    field: String,
    id: String,
    key: String,
    name: String,
    content_type: String,
    size: i64,
}

/// Each write attempt carries its consumed tokens forward to bookkeeping
/// and the resulting file projections to audit.
#[derive(Debug, Default)]
pub(crate) struct FileCarry {
    consumed: Vec<Consumed>,
    before: Map<String, Value>,
    after: Map<String, Value>,
    /// The stored name and size columns the consumed uploads filled.
    meta: Vec<String>,
}

impl FileCarry {
    /// The stored name and size columns the consumed uploads filled, once.
    pub(crate) fn take_meta(&mut self) -> Vec<String> {
        std::mem::take(&mut self.meta)
    }

    /// The audit `before` snapshot with file projections in place of keys.
    pub(crate) fn audit_before(&self, row: Value) -> Value {
        apply(&self.before, row)
    }

    /// The audit `after` snapshot with file projections in place of keys.
    pub(crate) fn audit_after(&self, row: Value) -> Value {
        apply(&self.after, row)
    }
}

/// Puts `projections` into an audit snapshot in place of the entries the redaction kept: a
/// redaction marker stays as it is, and a field the redaction dropped (write-only) stays out
pub(crate) fn apply(projections: &Map<String, Value>, mut row: Value) -> Value {
    if let Value::Object(object) = &mut row {
        for (field, projection) in projections {
            match object.get_mut(field) {
                Some(Value::String(text)) if text == crate::audit::REDACTED => {}
                Some(value) => *value = projection.clone(),
                None => {}
            }
        }
    }
    row
}

/// Whether `res` has a file field.
pub(crate) fn has_files(res: &dyn ErasedResource) -> bool {
    res.fields()
        .iter()
        .any(|field| matches!(field.kind, FieldType::File(_)))
}

fn file_fields(res: &dyn ErasedResource) -> impl Iterator<Item = (&FieldDef, &FileDef)> {
    res.fields().iter().filter_map(|field| match &field.kind {
        FieldType::File(def) => Some((field, def)),
        _ => None,
    })
}

#[derive(laravel::db::FromRow)]
struct Taken {
    id: String,
    object_key: String,
    parent: String,
    client_name: String,
    content_type: String,
    size: i64,
}

fn lost(field: &str) -> BackroomError {
    BackroomError::invalid_field(field, msg!("rule.upload_lost"))
}

fn later(now: Timestamp, by: std::time::Duration) -> Timestamp {
    now.checked_add(by).unwrap_or(Timestamp::MAX)
}

/// For each file field of `write_data` holding `{ upload }`, consumes the token for this
/// actor, resource, field and the field's current disk and destination, re-checks the row against
/// the field's current rules, and puts its key into `write_data` and `effective`. Every failure is
/// the field's one `422`, whatever the cause. `op` picks the stored name's cap.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn consume(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    write_data: &mut Row,
    effective: &mut Row,
    op: crate::schema::WriteOp,
    carry: &mut FileCarry,
    dry: bool,
) -> BackroomResult<()> {
    if !has_files(res) {
        return Ok(());
    }
    // A write that touches a file field waits for the stale check, as uploads,
    // serving and the sweeper do.
    if file_fields(res).any(|(field, _)| write_data.contains_key(&field.name)) {
        super::dest::ready(rt).await?;
    }
    let files = rt.files();
    // A receipt is consumed in the tenant it was taken in (both `NULL` for exempt
    // consumers), and a bound consumer's lands on a row of that tenant.
    let record = rt.tenant_of(ctx).record_tenant();
    if record.is_some()
        && let Some(destination) = crate::tenancy::tenant_of_row(res, &Value::Object(effective.clone()))
        && Some(destination) != record
        && let Some((field, _)) = file_fields(res).find(|(field, _)| write_data.contains_key(&field.name))
    {
        return Err(lost(&field.name));
    }
    for (field, def) in file_fields(res) {
        let Some(token) = write_data
            .get(&field.name)
            .and_then(|value| value.get("upload"))
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        let disk = files.disk_of(def).to_owned();
        let Some(destination) = files.fingerprint_of(&disk).map(str::to_owned) else {
            return Err(lost(&field.name));
        };
        let hash = token_hash(&token);
        let now = crate::clock::timestamp();
        // Another panel's token is as lost as a missing one.
        let ready = col("token_hash").eq(hash.clone())
            & col("panel").eq(ctx.panel().to_owned())
            & col("actor_kind").eq(ctx.actor.kind.as_str())
            & col("actor_id").eq(ctx.actor.id.clone())
            & match ctx.impersonating() {
                Some(live) => col("impersonation_id").eq(live.id.clone()),
                None => col("impersonation_id").is_null(),
            }
            & col("purpose").eq(ledger::purpose::FIELD)
            & col("resource").eq(res.slug())
            & col("target").eq(field.name.clone())
            & col("disk").eq(disk.clone())
            & col("destination").eq(destination)
            & col("status").eq(status::READY)
            & col("deadline").gt(now)
            & match &record {
                Some(tenant) => col("tenant").eq(tenant.clone()),
                None => col("tenant").is_null(),
            };
        let columns = || {
            [
                col("id"),
                col("object_key"),
                col("parent"),
                col("client_name"),
                col("content_type"),
                col("size"),
            ]
        };
        // A dry run only looks the receipt up; it stays `ready`.
        let taken: Option<Taken> = if dry {
            db::table(ledger::TABLE).select(columns()).filter(ready).first().await?
        } else {
            let consumed = db::table(ledger::TABLE)
                .filter(ready)
                .update(values! { status: status::ATTACHED, attached_at: now })
                .await?;
            if consumed != 1 {
                return Err(lost(&field.name));
            }
            db::table(ledger::TABLE)
                .select(columns())
                .filter(col("token_hash").eq(hash) & col("status").eq(status::ATTACHED))
                .first()
                .await?
        };
        let Some(taken) = taken else {
            return Err(lost(&field.name));
        };
        // The field's current rules (a deploy may have narrowed it).
        let parent = parent_of(&files.uploads.namespace, &def.directory);
        let ext = taken
            .object_key
            .rsplit('/')
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .map(|(_, ext)| ext.to_owned())
            .unwrap_or_default();
        let fits = u64::try_from(taken.size).is_ok_and(|size| size <= def.max_size)
            && def
                .types()
                .iter()
                .any(|(mime, accepted)| *mime == taken.content_type && *accepted == ext)
            && is_canonical(&taken.object_key)
            && key_parent(&taken.object_key) == Some(parent.as_str())
            && taken.parent == parent;
        if !fits {
            return Err(lost(&field.name));
        }
        // A dry run reports the file's metadata, never a storage key.
        if dry {
            let described = serde_json::json!({
                "name": taken.client_name,
                "type": taken.content_type,
                "size": taken.size,
            });
            write_data.insert(field.name.clone(), described.clone());
            effective.insert(field.name.clone(), described);
            carry.meta.extend(super::meta::fill(
                field,
                op,
                Some((&taken.client_name, taken.size)),
                write_data,
                effective,
            ));
            continue;
        }
        // The key goes into the write and the effective row.
        write_data.insert(field.name.clone(), Value::from(taken.object_key.clone()));
        effective.insert(field.name.clone(), Value::from(taken.object_key.clone()));
        carry.meta.extend(super::meta::fill(
            field,
            op,
            Some((&taken.client_name, taken.size)),
            write_data,
            effective,
        ));
        carry.consumed.push(Consumed {
            field: field.name.clone(),
            id: taken.id,
            key: taken.object_key,
            name: taken.client_name,
            content_type: taken.content_type,
            size: taken.size,
        });
    }
    Ok(())
}

#[derive(laravel::db::FromRow)]
struct Described {
    client_name: String,
    content_type: String,
    size: i64,
}

/// A file value's audit projection `{ name, type, size }`: a consumed key's from its token, a
/// managed key bound to this record's from the ledger, an unmanaged key as `<label>.<ext>`, and the
/// label placeholder otherwise.
async fn projection(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    field: &FieldDef,
    def: &FileDef,
    value: Option<&Value>,
    record_key: &str,
    consumed: &[Consumed],
) -> BackroomResult<Value> {
    let key = match value {
        Some(Value::String(key)) if !key.is_empty() => key.as_str(),
        _ => return Ok(Value::Null),
    };
    if let Some(taken) = consumed
        .iter()
        .find(|taken| taken.field == field.name && taken.key == key)
    {
        return Ok(json!({ "name": taken.name, "type": taken.content_type, "size": taken.size }));
    }
    let placeholder = || json!({ "name": field.label, "type": OCTET_STREAM, "size": null });
    if !is_canonical(key) {
        return Ok(placeholder());
    }
    let files = rt.files();
    if !files.managed(key) {
        return Ok(json!({ "name": unmanaged_name(&field.label, key), "type": OCTET_STREAM, "size": null }));
    }
    let disk = files.disk_of(def);
    let Some(destination) = files.fingerprint_of(disk) else {
        return Ok(placeholder());
    };
    // Only a row under the field's current parent (a stale row describes nothing).
    let parent = parent_of(&files.uploads.namespace, &def.directory);
    let described: Option<Described> = db::table(ledger::TABLE)
        .select([col("client_name"), col("content_type"), col("size")])
        .filter(
            col("object_hash").eq(object_hash(disk, destination, key))
                & col("panel").eq(rt.id().to_owned())
                & col("status").eq(status::ATTACHED)
                & col("purpose").eq(ledger::purpose::FIELD)
                & col("resource").eq(res.slug())
                & col("target").eq(field.name.clone())
                & col("record_key").eq(record_key.to_owned())
                & col("parent").eq(parent),
        )
        .first()
        .await?;
    Ok(described.map_or_else(
        placeholder,
        |row| json!({ "name": row.client_name, "type": row.content_type, "size": row.size }),
    ))
}

/// Marks the object `key` this record's `field` held `discarding`: only a row bound
/// to this record, field and the field's current disk and destination; 0 rows means backroom
/// didn't store it for this record, so nothing is deleted.
async fn discard_held(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    field: &FieldDef,
    def: &FileDef,
    key: &str,
    record_key: &str,
    now: Timestamp,
) -> BackroomResult<()> {
    if !is_canonical(key) {
        return Ok(());
    }
    let files = rt.files();
    let disk = files.disk_of(def);
    let Some(destination) = files.fingerprint_of(disk) else {
        return Ok(());
    };
    // A stale row (another parent) stays untouched.
    let parent = parent_of(&files.uploads.namespace, &def.directory);
    db::table(ledger::TABLE)
        .filter(
            col("disk").eq(disk.to_owned())
                & col("destination").eq(destination.to_owned())
                & col("object_hash").eq(object_hash(disk, destination, key))
                & col("panel").eq(rt.id().to_owned())
                & col("purpose").eq(ledger::purpose::FIELD)
                & col("resource").eq(res.slug())
                & col("target").eq(field.name.clone())
                & col("record_key").eq(record_key.to_owned())
                & col("status").eq(status::ATTACHED)
                & col("parent").eq(parent),
        )
        .update(values! { status: status::DISCARDING, deadline: later(now, files.uploads.discard_after) })
        .await?;
    Ok(())
}

fn key_of<'a>(row: Option<&'a Value>, field: &str) -> Option<&'a str> {
    row.and_then(|row| row.get(field))
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
}

/// After the final read, build the audit projections first, then each
/// consumed token bound to the canonical record id (or let go of when the final row doesn't hold
/// it), then each `before` key the final row no longer holds let go of (not for `.keep_files()`).
pub(crate) async fn bookkeep(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    before: Option<&Value>,
    final_row: &Value,
    carry: &mut FileCarry,
) -> BackroomResult<()> {
    if !has_files(res) {
        return Ok(());
    }
    // Step 1: the canonical id, from the final row.
    let record_key = final_row
        .get(res.id_field())
        .and_then(enforce::key_text)
        .ok_or_else(|| BackroomError::Internal("a written row has no key".to_owned()))?;
    // Step 2: the projections, before anything is marked.
    for (field, def) in file_fields(res) {
        if let Some(before) = before {
            let value = projection(
                rt,
                res,
                field,
                def,
                before.get(&field.name),
                &record_key,
                &carry.consumed,
            )
            .await?;
            carry.before.insert(field.name.clone(), value);
        }
        let value = projection(
            rt,
            res,
            field,
            def,
            final_row.get(&field.name),
            &record_key,
            &carry.consumed,
        )
        .await?;
        carry.after.insert(field.name.clone(), value);
    }
    let now = crate::clock::timestamp();
    // Step 3: each consumed token.
    for taken in &carry.consumed {
        let held = key_of(Some(final_row), &taken.field) == Some(taken.key.as_str());
        let row = db::table(ledger::TABLE).filter(col("id").eq(taken.id.clone()) & col("status").eq(status::ATTACHED));
        if held {
            row.update(values! { record_key: record_key.clone() }).await?;
        } else {
            row.update(values! {
                status: status::DISCARDING,
                deadline: later(now, rt.files().uploads.discard_after),
            })
            .await?;
        }
    }
    // Step 4: each `before` key the final row no longer holds.
    for (field, def) in file_fields(res) {
        if def.keep {
            continue;
        }
        let Some(old) = key_of(before, &field.name) else {
            continue;
        };
        if key_of(Some(final_row), &field.name) != Some(old) {
            discard_held(rt, res, field, def, old, &record_key, now).await?;
        }
    }
    Ok(())
}

/// The audit projections of a stored row's file fields (audit rows hold `{ name, type,
/// size }`, never the key), for a write that keeps its files (a move to trash, a restore).
pub(crate) async fn projections(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    row: &Value,
) -> BackroomResult<Map<String, Value>> {
    let mut projections = Map::new();
    if !has_files(res) {
        return Ok(projections);
    }
    let Some(record_key) = row.get(res.id_field()).and_then(enforce::key_text) else {
        return Ok(projections);
    };
    for (field, def) in file_fields(res) {
        let value = projection(rt, res, field, def, row.get(&field.name), &record_key, &[]).await?;
        projections.insert(field.name.clone(), value);
    }
    Ok(projections)
}

/// The file fields of `row` that hold a stored key (a non-empty string): what a read shows as
/// `{ name, type, size }`. An upload's metadata (a dry run's) and `null` are already what a read
/// shows.
pub(crate) fn stored_keys(res: &dyn ErasedResource, row: &Map<String, Value>) -> Vec<String> {
    file_fields(res)
        .filter(|(field, _)| key_of_map(row, &field.name).is_some())
        .map(|(field, _)| field.name.clone())
        .collect()
}

fn key_of_map<'a>(row: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    row.get(field).and_then(Value::as_str).filter(|key| !key.is_empty())
}

/// Puts each stored key of `row` ([`stored_keys`]) as a read would show it, described under
/// `record_key` (the row's own record; `None` for one not written yet).
///
/// # Errors
///
/// The ledger's error.
pub(crate) async fn project_stored_keys(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    record_key: Option<&str>,
    row: &mut Map<String, Value>,
) -> BackroomResult<()> {
    for name in stored_keys(res, row) {
        let Some((field, def)) = file_fields(res).find(|(field, _)| field.name == name) else {
            continue;
        };
        let value = projection(rt, res, field, def, row.get(&name), record_key.unwrap_or_default(), &[]).await?;
        row.insert(name, value);
    }
    Ok(())
}

/// A hard or force delete of `before` ("Deletes"): its audit projections, then every
/// non-null file value let go of (not for `.keep_files()`), keyed by the canonical id from
/// `before`. Answers the projections for the audit `before`.
pub(crate) async fn discard_deleted(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    before: &Value,
) -> BackroomResult<Map<String, Value>> {
    let projections = projections(rt, res, before).await?;
    let Some(record_key) = before.get(res.id_field()).and_then(enforce::key_text) else {
        return Ok(projections);
    };
    let now = crate::clock::timestamp();
    for (field, def) in file_fields(res) {
        if def.keep {
            continue;
        }
        if let Some(key) = key_of(Some(before), &field.name) {
            discard_held(rt, res, field, def, key, &record_key, now).await?;
        }
    }
    Ok(projections)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A projection replaces only an entry the redacted snapshot kept; a field
    /// the redaction dropped (write-only) stays out, and the redaction marker stays as it is.
    #[test]
    fn projections_fill_only_what_the_redaction_kept() {
        let mut projections = Map::new();
        projections.insert(
            "image".to_owned(),
            json!({ "name": "a.png", "type": "image/png", "size": 3 }),
        );
        projections.insert(
            "secret".to_owned(),
            json!({ "name": "s.pdf", "type": "application/pdf", "size": 9 }),
        );
        projections.insert(
            "masked".to_owned(),
            json!({ "name": "m.pdf", "type": "application/pdf", "size": 1 }),
        );
        let row = json!({ "name": "Mug", "image": "backroom/products/a.png", "masked": crate::audit::REDACTED });
        let applied = apply(&projections, row);
        assert_eq!(applied["image"]["name"], "a.png");
        assert!(
            applied.get("secret").is_none(),
            "a dropped field stays dropped: {applied}"
        );
        assert_eq!(applied["masked"], crate::audit::REDACTED);
    }
}
