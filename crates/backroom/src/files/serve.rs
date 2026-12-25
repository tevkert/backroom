//! Serving files: one authorized lookup, [`locate`], shared by the HTTP routes and
//! MCP's `{slug}_file`, and [`open`], which opens the object inside the handler so every storage
//! error goes through backroom's error mapping. Every refusal is the same `404`.

use std::collections::HashMap;

use laravel::db::{self, col};
use serde_json::{Value, json};

use super::config::INLINE_TYPES;
use super::hooks::{Point, point};
use super::ledger::{self, status};
use super::{FileDef, is_canonical, key_parent, object_hash, parent_of};
use crate::PanelRuntime;
use crate::context::{AdminContext, BackroomError, BackroomResult, Trashed};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType};
use crate::security::{Op, can_read_field, enforce};

/// The type of everything that isn't a managed inline image.
pub(crate) const OCTET_STREAM: &str = "application/octet-stream";

/// What holds the file.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Holder<'a> {
    /// A record, read as `GET /resources/{slug}/records/{id}` reads it.
    Record {
        /// The resource.
        slug: &'a str,
        /// The record id, as addressed.
        id: &'a str,
    },
}

/// How the key is bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    /// Under the managed namespace, with a full ledger binding: the ledger's name, type and size.
    Managed {
        /// The client's file name.
        name: String,
        /// The recorded type.
        content_type: String,
    },
    /// Outside the namespace (written by application code): `<field label>.<ext>`.
    Unmanaged {
        /// A download name derived from the field label and extension.
        name: String,
    },
}

/// A file [`locate`] authorized.
#[derive(Clone, Debug)]
pub(crate) struct Located {
    /// The disk name.
    pub(crate) disk: String,
    /// The canonical key (never shown to anyone).
    pub(crate) key: String,
    /// How it is bound.
    pub(crate) binding: Binding,
}

impl Located {
    /// The file name for `Content-Disposition`.
    pub(crate) fn name(&self) -> &str {
        match &self.binding {
            Binding::Managed { name, .. } | Binding::Unmanaged { name } => name,
        }
    }

    /// Whether it is shown inline: a managed PNG, JPEG, GIF or WebP, without `?download=1`.
    pub(crate) fn inline(&self, download: bool) -> bool {
        !download
            && matches!(&self.binding, Binding::Managed { content_type, .. }
                if INLINE_TYPES.contains(&content_type.as_str()))
    }

    /// The `Content-Type`: the recorded type when inline, else `application/octet-stream`.
    pub(crate) fn content_type(&self, download: bool) -> &str {
        match &self.binding {
            Binding::Managed { content_type, .. } if self.inline(download) => content_type,
            _ => OCTET_STREAM,
        }
    }
}

/// An unmanaged key's name: `<label>.<ext>` when the key's extension matches
/// `[a-z0-9]{1,8}`, else `<label>`. Never the key or a segment of it.
pub(crate) fn unmanaged_name(label: &str, key: &str) -> String {
    let file = key.rsplit('/').next().unwrap_or_default();
    let ext = file.rsplit_once('.').map(|(_, ext)| ext).filter(|ext| {
        (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    match ext {
        Some(ext) => format!("{label}.{ext}"),
        None => label.to_owned(),
    }
}

/// The one authorized lookup. Every refusal is [`BackroomError::NotFound`]; only
/// the database's errors and the `503` of an unchecked destination pass through.
///
/// # Errors
///
/// `404` for every refusal; the database's error; `503` while the stale check can't run.
pub(crate) async fn locate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    holder: Holder<'_>,
    field: &str,
    trashed: Trashed,
) -> BackroomResult<Located> {
    let Holder::Record { slug, id } = holder;
    match lookup(rt, ctx, slug, id, field, trashed).await {
        Ok(Some(located)) => Ok(located),
        Ok(None) => Err(BackroomError::NotFound),
        Err(error) => Err(uniform(error)),
    }
}

/// A refusal becomes the `404`; an outage stays what it is.
fn uniform(error: BackroomError) -> BackroomError {
    match error {
        BackroomError::Unavailable(_) | BackroomError::Busy | BackroomError::Internal(_) => error,
        _ => BackroomError::NotFound,
    }
}

async fn lookup(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    id: &str,
    name: &str,
    trashed: Trashed,
) -> BackroomResult<Option<Located>> {
    // 1. The slug is known.
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    // 2. A file field the actor can read.
    let Some(field) = res.field(name) else {
        return Ok(None);
    };
    let FieldType::File(def) = &field.kind else {
        return Ok(None);
    };
    if !can_read_field(&ctx.actor, field) {
        return Ok(None);
    }
    // 3. The record, as `GET /resources/{slug}/records/{id}?fields=<field>&trashed=…` reads it.
    let scope = enforce::authorize(res, ctx, Op::Get).await?;
    let (mode, scope) = match trashed {
        Trashed::Without => (trashed, scope),
        _ => enforce::trash_scope(res, ctx, Op::Get, trashed).await?,
    };
    let read = ctx.with_trashed(mode);
    let Some(row) = res.store().get(&read, id.to_owned(), scope).await? else {
        return Ok(None);
    };
    // 4. Not null.
    let Some(key) = row.get(name).and_then(Value::as_str).filter(|key| !key.is_empty()) else {
        return Ok(None);
    };
    // 5. Canonical.
    if !is_canonical(key) {
        return Ok(None);
    }
    let files = rt.files();
    let disk = files.disk_of(def).to_owned();
    // Check for stale bindings first. The ledger remembers every namespace
    // so a key under a renamed one is managed, and bound, too.
    super::dest::ready(rt).await?;
    if !files.managed(key) {
        let name = unmanaged_name(&field.label, key);
        return Ok(Some(Located {
            disk,
            key: key.to_owned(),
            binding: Binding::Unmanaged { name },
        }));
    }
    let record_key = row.get(res.id_field()).map(crate::widget::key_text).unwrap_or_default();
    let binding = bind(rt, slug, name, def, &disk, key, &record_key).await?;
    Ok(binding.map(|binding| Located {
        disk,
        key: key.to_owned(),
        binding,
    }))
}

/// The full ledger binding of a namespace key: an `attached` row with this disk name, its
/// active destination, this object hash, resource, field, canonical record id, and the field's
/// current prefix.
async fn bind(
    rt: &PanelRuntime,
    slug: &str,
    field: &str,
    def: &FileDef,
    disk: &str,
    key: &str,
    record_key: &str,
) -> BackroomResult<Option<Binding>> {
    let files = rt.files();
    let Some(destination) = files.fingerprint_of(disk) else {
        return Ok(None);
    };
    let parent = parent_of(&files.uploads.namespace, &def.directory);
    if key_parent(key) != Some(parent.as_str()) {
        return Ok(None);
    }
    let row: Option<(String, String)> = db::table(ledger::TABLE)
        .select([col("client_name"), col("content_type")])
        .filter(
            col("object_hash").eq(object_hash(disk, destination, key))
                & col("panel").eq(rt.id().to_owned())
                & col("status").eq(status::ATTACHED)
                & col("purpose").eq(ledger::purpose::FIELD)
                & col("disk").eq(disk)
                & col("destination").eq(destination)
                & col("object_key").eq(key)
                & col("resource").eq(slug)
                & col("target").eq(field)
                & col("record_key").eq(record_key)
                & col("parent").eq(parent.as_str()),
        )
        .first()
        .await?;
    Ok(row.map(|(name, content_type)| Binding::Managed { name, content_type }))
}

/// An opened object: its size, and its bytes unless this is a `HEAD`.
pub(crate) struct Opened {
    /// The size from the storage metadata.
    pub(crate) size: u64,
    /// The byte stream (`None` for `HEAD`).
    pub(crate) stream: Option<laravel::storage::ByteStream>,
}

/// Opens `located` (`HEAD`: its metadata only). `NotFound` and laravel's `InvalidPath` are the
/// uniform `404`; any other storage error is `503`.
///
/// # Errors
///
/// `404` or `503` as above.
pub(crate) async fn open(located: &Located, head: bool) -> BackroomResult<Opened> {
    point(Point::AfterLocate).await;
    let disk = laravel::storage::disk(&located.disk).map_err(outage)?;
    if head {
        let metadata = disk.metadata(&located.key).await.map_err(storage)?;
        return Ok(Opened {
            size: metadata.size,
            stream: None,
        });
    }
    let file = disk.read_stream(&located.key).await.map_err(storage)?;
    Ok(Opened {
        size: file.metadata.size,
        stream: Some(file.stream),
    })
}

/// What MCP's `{slug}_file` carries.
pub(crate) enum Inline {
    /// The bytes, up to the cap, and the size from the metadata.
    Bytes(bytes::Bytes, u64),
    /// Above the cap: the real size (`exact`), or a lower bound above it (the growth race).
    TooLarge {
        /// The size.
        size: u64,
        /// Whether `size` is the object's metadata.
        exact: bool,
    },
}

/// Reads `located` for MCP: its metadata first, before any byte; `too_large` above `limit`; then
/// at most `limit` bytes (an object that grew past it since is `too_large`, inexactly).
///
/// # Errors
///
/// The uniform `404` for a missing object or a key laravel refuses; `503` for an outage.
pub(crate) async fn read_inline(located: &Located, limit: u64) -> BackroomResult<Inline> {
    let disk = laravel::storage::disk(&located.disk).map_err(outage)?;
    let metadata = disk.metadata(&located.key).await.map_err(storage)?;
    point(Point::AfterLocate).await;
    if metadata.size > limit {
        return Ok(Inline::TooLarge {
            size: metadata.size,
            exact: true,
        });
    }
    match disk.get_with_limit(&located.key, limit).await {
        Ok(bytes) => Ok(Inline::Bytes(bytes, metadata.size)),
        Err(error) if error.is::<laravel::storage::TooLarge>() => Ok(Inline::TooLarge {
            size: metadata.size.max(limit.saturating_add(1)),
            exact: false,
        }),
        Err(error) => Err(storage(error)),
    }
}

impl Located {
    /// The read value for a located file of `size` bytes (managed: the recorded name and
    /// type; unmanaged: `<label>.<ext>`, `application/octet-stream`, no size).
    pub(crate) fn read_value(&self, size: u64) -> Value {
        let version = super::version(&self.disk, &self.key);
        match &self.binding {
            Binding::Managed { name, content_type } => {
                json!({ "name": name, "type": content_type, "size": size, "version": version })
            }
            Binding::Unmanaged { name } => {
                json!({ "name": name, "type": OCTET_STREAM, "size": null, "version": version })
            }
        }
    }
}

fn storage(error: laravel::Error) -> BackroomError {
    if error.is::<laravel::storage::NotFound>() || error.is::<laravel::storage::InvalidPath>() {
        BackroomError::NotFound
    } else {
        outage(error)
    }
}

fn outage(error: laravel::Error) -> BackroomError {
    tracing::error!(error = %error, "backroom: a file couldn't be opened");
    BackroomError::Unavailable(msg!("error.files_unavailable"))
}

/// `Content-Disposition` (RFC 6266): `filename="…"` folded to printable ASCII (anything else, and
/// `"`, `\`, `/` and `%`, becomes `_`), plus `filename*=UTF-8''…` when that changed the name.
pub(crate) fn disposition(inline: bool, name: &str) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '/' | '%') || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut value = format!("{kind}; filename=\"{fallback}\"");
    if fallback != name {
        value.push_str("; filename*=UTF-8''");
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
                value.push(char::from(byte));
            } else {
                value.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    value
}

/// The read value of a key without a full binding, or of a non-canonical key:
/// `{ name: <label>, type: application/octet-stream, size: null, version }`.
fn placeholder(label: &str, disk: &str, key: &str) -> Value {
    json!({ "name": label, "type": OCTET_STREAM, "size": null, "version": super::version(disk, key) })
}

/// One file value waiting for its ledger binding.
struct Pending {
    row: usize,
    field: usize,
    disk: String,
    key: String,
    hash: String,
    record_key: Option<String>,
}

#[derive(laravel::db::FromRow)]
struct Bound {
    object_hash: String,
    resource: String,
    target: String,
    record_key: Option<String>,
    client_name: String,
    content_type: String,
    size: i64,
}

/// Replaces each file column of `rows` (state rows of `res`, keyed by `res.id_field()`) with its
/// read value: an empty column is `null`; a managed object is the ledger's `{ name, type,
/// size, version }` (plus `url` for a `.public()` image); an unmanaged key is `<label>.<ext>`;
/// anything else is the placeholder. One ledger query per call, batched by object hash. Never
/// fails: a ledger that can't be read leaves the placeholders, so no key ever reaches an output.
///
/// Boxed: every read path awaits it, and an inline future would grow all of theirs.
pub(crate) fn read_values<'a>(
    ctx: &'a AdminContext,
    res: &'a dyn ErasedResource,
    rows: &'a mut [Value],
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
    Box::pin(read_values_inline(ctx, res, rows))
}

async fn read_values_inline(ctx: &AdminContext, res: &dyn ErasedResource, rows: &mut [Value]) {
    if !res
        .fields()
        .iter()
        .any(|field| matches!(field.kind, FieldType::File(_)))
    {
        return;
    }
    let fields: Vec<(&FieldDef, &FileDef)> = res
        .fields()
        .iter()
        .filter_map(|field| match &field.kind {
            FieldType::File(def) => Some((field, def)),
            _ => None,
        })
        .collect();
    if fields.is_empty() || rows.is_empty() {
        return;
    }
    let rt = match ctx.runtime().await {
        Ok(rt) => Some(rt),
        Err(error) => {
            tracing::error!(error = %error, "backroom: file values without the runtime are placeholders");
            None
        }
    };
    let mut pending = Vec::new();
    for (index, row) in rows.iter_mut().enumerate() {
        let record_key = row.get(res.id_field()).and_then(enforce::key_text);
        let Value::Object(object) = row else { continue };
        for (at, (field, def)) in fields.iter().enumerate() {
            let Some(value) = object.get_mut(&field.name) else {
                continue;
            };
            let key = match value {
                Value::String(key) if !key.is_empty() => key.clone(),
                Value::Null | Value::String(_) => {
                    *value = Value::Null;
                    continue;
                }
                _ => {
                    *value = json!({ "name": field.label, "type": OCTET_STREAM, "size": null, "version": "" });
                    continue;
                }
            };
            let Some(rt) = rt.as_ref() else {
                *value = placeholder(&field.label, def.disk.as_deref().unwrap_or_default(), &key);
                continue;
            };
            let files = rt.files();
            let disk = files.disk_of(def).to_owned();
            *value = placeholder(&field.label, &disk, &key);
            if !is_canonical(&key) {
                continue;
            }
            // A key under a renamed namespace stays managed (the placeholder).
            if !files.managed(&key) {
                value["name"] = Value::from(unmanaged_name(&field.label, &key));
                continue;
            }
            let parent = parent_of(&files.uploads.namespace, &def.directory);
            let Some(destination) = files
                .fingerprint_of(&disk)
                .filter(|_| key_parent(&key) == Some(&parent))
            else {
                continue;
            };
            pending.push(Pending {
                row: index,
                field: at,
                hash: object_hash(&disk, destination, &key),
                disk,
                key,
                record_key: record_key.clone(),
            });
        }
    }
    if pending.is_empty() {
        return;
    }
    let mut hashes: Vec<String> = pending.iter().map(|item| item.hash.clone()).collect();
    hashes.sort();
    hashes.dedup();
    let bound: Vec<Bound> = match db::table(ledger::TABLE)
        .select([
            col("object_hash"),
            col("resource"),
            col("target"),
            col("record_key"),
            col("client_name"),
            col("content_type"),
            col("size"),
        ])
        .filter(
            col("object_hash").is_in(hashes)
                & col("panel").eq(ctx.panel().to_owned())
                & col("status").eq(status::ATTACHED)
                & col("purpose").eq(ledger::purpose::FIELD),
        )
        .get()
        .await
    {
        Ok(bound) => bound,
        Err(error) => {
            tracing::error!(error = %error, "backroom: file values couldn't be bound; placeholders sent");
            return;
        }
    };
    let by_hash: HashMap<&str, &Bound> = bound.iter().map(|row| (row.object_hash.as_str(), row)).collect();
    for item in pending {
        let (field, def) = fields[item.field];
        let Some(row) = by_hash.get(item.hash.as_str()) else {
            continue;
        };
        if row.resource != res.slug()
            || row.target != field.name
            || row.record_key.is_none()
            || row.record_key != item.record_key
        {
            continue;
        }
        let mut value = json!({
            "name": row.client_name,
            "type": row.content_type,
            "size": row.size,
            "version": super::version(&item.disk, &item.key),
        });
        if def.public && def.image {
            match public_url(&item.disk, &item.key).await {
                Ok(url) => value["url"] = Value::from(url),
                Err(error) => tracing::warn!(error = %error, "backroom: a public image has no URL"),
            }
        }
        rows[item.row][&field.name] = value;
    }
}

async fn public_url(disk: &str, key: &str) -> laravel::Result<String> {
    laravel::storage::disk(disk)?.url(key).await
}

/// A stored file value as audit and approval replies show it: `{ name, type, size }` from
/// a stored projection (nothing else it may carry), `null` as itself, the redaction marker as
/// itself, and anything else (a raw key in a row an older release wrote) as the label placeholder.
fn stored_value(label: &str, value: &Value) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::String(text) if text == crate::audit::REDACTED => value.clone(),
        Value::Object(object) => match object.get("name").and_then(Value::as_str) {
            Some(name) => json!({
                "name": name,
                "type": object.get("type").and_then(Value::as_str).unwrap_or(OCTET_STREAM),
                "size": object.get("size").and_then(Value::as_u64),
            }),
            None => json!({ "name": label, "type": OCTET_STREAM, "size": null }),
        },
        _ => json!({ "name": label, "type": OCTET_STREAM, "size": null }),
    }
}

/// Projects the file fields of a stored row (an audit `before` / `after`, an approval snapshot)
/// in place: see [`stored_value`]. Other members are left as they are.
pub(crate) fn project_stored(fields: &[FieldDef], row: &mut Value) {
    let Value::Object(object) = row else { return };
    for field in fields.iter().filter(|field| matches!(field.kind, FieldType::File(_))) {
        if let Some(value) = object.get_mut(&field.name) {
            *value = stored_value(&field.label, value);
        }
    }
}

/// Projects the file columns of an approval's planned changes (`[{ id, fields: { col: { before,
/// after } } }]`) in place.
pub(crate) fn project_changes(fields: &[FieldDef], changes: &mut Value) {
    let Value::Array(changes) = changes else { return };
    for change in changes {
        let Some(Value::Object(columns)) = change.get_mut("fields") else {
            continue;
        };
        for field in fields.iter().filter(|field| matches!(field.kind, FieldType::File(_))) {
            let Some(Value::Object(sides)) = columns.get_mut(&field.name) else {
                continue;
            };
            for side in ["before", "after"] {
                if let Some(value) = sides.get_mut(side) {
                    *value = stored_value(&field.label, value);
                }
            }
        }
    }
}

/// Projects every file value of an approval's `diff_preview` (targets and planned changes).
pub(crate) fn project_preview(fields: &[FieldDef], preview: &mut Value) {
    if let Some(Value::Array(targets)) = preview.get_mut("targets") {
        for target in targets {
            project_stored(fields, target);
        }
    }
    if let Some(changes) = preview.get_mut("changes") {
        project_changes(fields, changes);
    }
}

/// Projects the file members of a stored action payload in place (`row | [row]`: an executed
/// approval's `result`, a run's `data`). An action returning resource rows must never
/// expose a storage key. Members named like a
/// file field are projected whatever the action put there (fail closed).
pub(crate) fn project_result(fields: &[FieldDef], payload: Option<&mut Value>) {
    match payload {
        Some(Value::Array(rows)) => {
            for row in rows {
                project_stored(fields, row);
            }
        }
        Some(row @ Value::Object(_)) => project_stored(fields, row),
        _ => {}
    }
}

/// The CSV cell of a file read value: its `name` (`null` stays empty).
pub(crate) fn csv_name(value: &Value) -> Value {
    value.get("name").cloned().unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmanaged_names_never_quote_the_key() {
        assert_eq!(unmanaged_name("Contract", "legacy/abc/secret-name.pdf"), "Contract.pdf");
        assert_eq!(unmanaged_name("Image", "a/b.PNG"), "Image");
        assert_eq!(unmanaged_name("Image", "a/b.toolongext"), "Image");
        assert_eq!(unmanaged_name("Image", "a/noext"), "Image");
        assert_eq!(unmanaged_name("Image", "a/.png"), "Image.png");
    }

    #[test]
    fn dispositions_fold_to_ascii_and_add_the_utf8_name() {
        assert_eq!(disposition(true, "red mug.png"), "inline; filename=\"red mug.png\"");
        assert_eq!(
            disposition(false, "café \"x\".pdf"),
            "attachment; filename=\"caf_ _x_.pdf\"; filename*=UTF-8''caf%C3%A9%20%22x%22.pdf"
        );
        assert_eq!(
            disposition(false, "a/b%c.txt"),
            "attachment; filename=\"a_b_c.txt\"; filename*=UTF-8''a%2Fb%25c.txt"
        );
    }

    #[test]
    fn only_managed_images_are_inline() {
        let managed = |content_type: &str| Located {
            disk: "local".into(),
            key: "backroom/x.png".into(),
            binding: Binding::Managed {
                name: "x".into(),
                content_type: content_type.into(),
            },
        };
        assert!(managed("image/png").inline(false));
        assert_eq!(managed("image/webp").content_type(false), "image/webp");
        assert!(!managed("image/png").inline(true));
        assert_eq!(managed("image/png").content_type(true), OCTET_STREAM);
        assert!(!managed("application/pdf").inline(false));
        assert_eq!(managed("application/pdf").content_type(false), OCTET_STREAM);
        let unmanaged = Located {
            disk: "local".into(),
            key: "legacy/x.png".into(),
            binding: Binding::Unmanaged {
                name: "Image.png".into(),
            },
        };
        assert!(!unmanaged.inline(false));
        assert_eq!(unmanaged.content_type(false), OCTET_STREAM);
    }
}
