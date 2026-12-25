//! The upload kernel: one function, [`ingest`], does everything after authorization and
//! ingress, for every surface (the HTTP route, MCP `uploads_create`, `Acting::upload`): the
//! temporary file, classification, the end-of-form check, storage admission (the hourly quota), the
//! reservation, the bounded storage write, and publication.

use std::time::Duration;

use base64::Engine as _;
use bytes::Bytes;
use futures::{Stream, StreamExt};
use laravel::db::{self, col, values};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::OwnedSemaphorePermit;

use super::ledger::{self, status};
use super::{FileDef, TEXT_TYPE};
use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::schema::{FieldType, WriteOp};
use crate::security::enforce;
use crate::security::{can_read_field, can_write_field_on};

/// The audit event of an upload.
const EVENT: &str = "file.uploaded";
/// The quota's name in `backroom_quotas`.
pub(crate) const QUOTA: &str = "upload_bytes";
/// How much of the file classification reads.
const HEAD: usize = 8 * 1024;
/// The chunk size of the storage write.
const CHUNK: usize = 64 * 1024;

/// The ingress permits of one upload: one of the process's `concurrent` and one of
/// the actor's own `per_actor`. `ingest` takes it by value and drops it only after its
/// temporary file is gone.
pub struct Admission {
    _ingress: OwnedSemaphorePermit,
    _actor: OwnedSemaphorePermit,
}

impl std::fmt::Debug for Admission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Admission").finish_non_exhaustive()
    }
}

/// Admits one upload of `actor` to ingress, taking both permits at once. Without a free permit
/// the answer is `429 rate_limited` at once (the caller adds `Retry-After: 1`), unaudited, and
/// no byte of the file is read.
///
/// # Errors
///
/// `RateLimited` when either semaphore has no free permit.
pub fn admit(rt: &PanelRuntime, actor: &Actor) -> BackroomResult<Admission> {
    let files = rt.files();
    let ingress = std::sync::Arc::clone(&files.ingress)
        .try_acquire_owned()
        .map_err(|_| BackroomError::RateLimited)?;
    let key = format!("{}:{}", actor.kind.as_str(), actor.id);
    let actor = files
        .actor_permits(&key, files.uploads.slots(actor.is_human()))
        .try_acquire_owned()
        .map_err(|_| BackroomError::RateLimited)?;
    Ok(Admission {
        _ingress: ingress,
        _actor: actor,
    })
}

/// What a client gets for a published upload: the single-use token (shown only
/// here), the cleaned name, the recorded type, the size and when the token expires.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "`POST /uploads`: a published upload (`backroom::files::ingest::UploadReceipt`).")
)]
#[non_exhaustive]
pub struct UploadReceipt {
    /// `upl_` and 43 base64url characters.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The single-use token, `upl_` and 43 base64url characters.")
    )]
    pub upload: String,
    /// The client's name for the file, cleaned.
    pub name: String,
    /// The recorded type (from the field's `Accept`, never the client's).
    #[serde(rename = "type")]
    #[cfg_attr(feature = "wire-contract", schemars(description = "The recorded type."))]
    pub content_type: String,
    /// Bytes.
    pub size: u64,
    /// When the token expires unused.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub expires_at: Timestamp,
}

/// An authorized upload target: a file field of a resource, or an action's upload input.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) slug: String,
    /// The ledger's `target`: the field, or `@action.input`.
    pub(crate) field: String,
    /// The ledger's `purpose` (`field` or `action_input`).
    pub(crate) purpose: &'static str,
    pub(crate) def: FileDef,
    /// The field is redacted (or write-only): the upload's audit row masks the file's name and
    /// size, as the record's own rows do.
    pub(crate) redacted: bool,
}

/// `@<action>.<input>` as its two segments (each `[a-z0-9_-]+`); `None` for anything else.
fn action_input(field: &str) -> Option<(&str, &str)> {
    let (action, input) = field.strip_prefix('@')?.split_once('.')?;
    (super::action_upload::plain_name(action) && super::action_upload::plain_name(input)).then_some((action, input))
}

/// Checks access to an upload for `slug` / `@action.input`. With `audit`, a refusal writes its denied row;
/// without it (discovery) nothing is written.
async fn authorize_input(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    audit: bool,
) -> BackroomResult<Target> {
    let Some((name, input)) = action_input(field) else {
        return Err(BackroomError::invalid_field("field", msg!("rule.unknown_field")));
    };
    let res = enforce::action_owner(rt, slug)?;
    crate::page_actions::preflight(rt, ctx, slug, name).await?;
    let action = super::action_upload::upload_action(res.as_ref(), name).ok_or(BackroomError::NotFound)?;
    let action = action.as_ref();
    crate::impersonation::gate(ctx, crate::approvals::upload_gate(action, ctx))?;
    if ctx.actor.is_read_only() {
        if audit {
            audit::record_denied(ctx, denied(slug, field, "read_only")).await;
        }
        return Err(BackroomError::Forbidden(
            ctx.read_only_refusal(msg!("refusal.upload_read_only")),
        ));
    }
    // What discovery requires of the action (`action_available`), so an upload is never
    // accepted for an action the actor can't see.
    let available = action.input_schema().is_ok()
        && match crate::approvals::authorize_action(res.as_ref(), action, ctx).await {
            Ok(_) => {
                action.target() == crate::action::ActionTarget::Standalone
                    || enforce::authorize(res.as_ref(), ctx, crate::security::Op::Get)
                        .await
                        .is_ok()
            }
            Err(_) => false,
        };
    if !available {
        if audit {
            audit::record_denied(ctx, denied(slug, field, "forbidden")).await;
        }
        return Err(BackroomError::forbidden());
    }
    let Some((_, spec)) = action
        .upload_inputs()
        .into_iter()
        .find(|(declared, _)| *declared == input)
    else {
        return Err(BackroomError::invalid_field("field", msg!("rule.unknown_field")));
    };
    Ok(Target {
        slug: slug.to_owned(),
        field: super::action_upload::target_of(action.name(), input),
        purpose: ledger::purpose::ACTION_INPUT,
        def: spec.def().clone(),
        redacted: false,
    })
}

fn denied(slug: &str, field: &str, code: &str) -> AuditEntry {
    AuditEntry::new(EVENT, Outcome::Denied)
        .resource(slug)
        .after(json!({ "field": field, "code": code }))
}

/// `409` when the default connection is already inside a transaction: the reservation must
/// be a real commit. It is the check, worded for uploads.
///
/// # Errors
///
/// `Conflict` inside a transaction; the database's error.
pub(crate) async fn refuse_inside_transaction() -> BackroomResult<()> {
    match crate::approvals::refuse_inside_transaction().await {
        Err(BackroomError::Conflict(_)) => Err(BackroomError::Conflict(
            "Uploads can't run inside a database transaction.".into(),
        )),
        other => other,
    }
}

/// Authorizes `ctx`'s actor to upload to `slug.field` (data-independent, never `Op::List`):
/// an unknown slug is `404`; a read-only actor `403` (audited); a field that isn't a file field the
/// actor knows `422 Unknown field.`; a field the actor can't write on create or update `403`
/// (audited).
///
/// # Errors
///
/// As above.
pub(crate) async fn authorize(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
) -> BackroomResult<Target> {
    if field.starts_with('@') {
        return authorize_input(rt, ctx, slug, field, true).await;
    }
    crate::impersonation::gate(ctx, crate::impersonation::Gate::Write)?;
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    let actor = &ctx.actor;
    if actor.is_read_only() {
        audit::record_denied(ctx, denied(slug, field, "read_only")).await;
        return Err(BackroomError::Forbidden(
            ctx.read_only_refusal(msg!("refusal.upload_read_only")),
        ));
    }
    let abilities = enforce::abilities(res, ctx).await;
    let writable = |def: &crate::schema::FieldDef| {
        (abilities.create && can_write_field_on(actor, def, WriteOp::Create))
            || (abilities.update && can_write_field_on(actor, def, WriteOp::Update))
    };
    let found = res.field(field).and_then(|def| match &def.kind {
        FieldType::File(file) if can_read_field(actor, def) || writable(def) => Some((def, file)),
        _ => None,
    });
    let Some((def, file)) = found else {
        return Err(BackroomError::invalid_field("field", msg!("rule.unknown_field")));
    };
    if !writable(def) {
        audit::record_denied(ctx, denied(slug, field, "forbidden")).await;
        return Err(BackroomError::forbidden());
    }
    Ok(Target {
        slug: slug.to_owned(),
        field: field.to_owned(),
        purpose: ledger::purpose::FIELD,
        def: file.clone(),
        redacted: def.redact_in_audit || def.is_write_only(),
    })
}

/// Whether `ctx`'s actor may upload to some file field of a resource whose slug `keep` takes
/// (when `uploads_create` is listed; `keep` is a toolset's narrowing):
/// [`authorize`]'s checks, without its audit rows.
pub(crate) async fn can_upload_where(rt: &PanelRuntime, ctx: &AdminContext, keep: impl Fn(&str) -> bool) -> bool {
    let actor = &ctx.actor;
    if actor.is_read_only() {
        return false;
    }
    // An action's upload input, on a resource or a page's owner.
    for res in rt.resources().iter().chain(rt.page_owners()) {
        if !keep(res.slug()) {
            continue;
        }
        for action in res.actions() {
            for (input, _) in action.upload_inputs() {
                let field = super::action_upload::target_of(action.name(), input);
                if authorize_input(rt, ctx, res.slug(), &field, false).await.is_ok() {
                    return true;
                }
            }
        }
    }
    for res in rt.resources() {
        let res = res.as_ref();
        if !keep(res.slug()) {
            continue;
        }
        if !res
            .fields()
            .iter()
            .any(|field| matches!(field.kind, FieldType::File(_)))
        {
            continue;
        }
        let abilities = enforce::abilities(res, ctx).await;
        let writable = res.fields().iter().any(|def| {
            matches!(def.kind, FieldType::File(_))
                && ((abilities.create && can_write_field_on(actor, def, WriteOp::Create))
                    || (abilities.update && can_write_field_on(actor, def, WriteOp::Update)))
        });
        if writable {
            return true;
        }
    }
    false
}

/// `backroom:inspect`'s file lines: each file field `ctx`'s actor reads or writes, with its
/// accepted types, maximum size, disk and destination fingerprint, `public`, `keep_files`, and
/// whether the actor may upload to it ([`authorize`]'s checks, without its audit rows).
pub(crate) async fn inspect_lines(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
) -> Vec<serde_json::Value> {
    let actor = &ctx.actor;
    let abilities = enforce::abilities(res, ctx).await;
    let mut lines = Vec::new();
    for def in res.fields() {
        let FieldType::File(file) = &def.kind else {
            continue;
        };
        let writable = !actor.is_read_only()
            && ((abilities.create && can_write_field_on(actor, def, WriteOp::Create))
                || (abilities.update && can_write_field_on(actor, def, WriteOp::Update)));
        if !writable && !can_read_field(actor, def) {
            continue;
        }
        let disk = rt.files().disk_of(file);
        let mut line = file.admin_json();
        line["field"] = def.name.clone().into();
        line["disk"] = disk.into();
        line["destination"] = rt.files().fingerprint_of(disk).into();
        line["keep_files"] = file.keep.into();
        line["upload"] = writable.into();
        lines.push(line);
    }
    lines
}

/// `backroom:inspect`'s lines for `res`'s action upload inputs (a resource's or a page
/// owner's): `target`, accepted types, `max_size`, files, disk, destination fingerprint, and
/// whether `ctx`'s actor may upload to it ([`authorize`]'s checks, without its audit rows).
pub(crate) async fn input_lines(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
) -> Vec<serde_json::Value> {
    let mut lines = Vec::new();
    for action in res.actions() {
        for (input, spec) in action.upload_inputs() {
            let target = super::action_upload::target_of(action.name(), input);
            let disk = rt.files().disk_of(spec.def());
            let mut line = spec.def().admin_json();
            line["target"] = target.clone().into();
            line["max_files"] = spec.max_files_or_default().into();
            line["disk"] = disk.into();
            line["destination"] = rt.files().fingerprint_of(disk).into();
            line["upload"] = authorize_input(rt, ctx, res.slug(), &target, false)
                .await
                .is_ok()
                .into();
            lines.push(line);
        }
    }
    lines
}

/// The client's name for the file, cleaned: control characters removed, cut to 255
/// characters at a character boundary, `"file"` when empty.
pub(crate) fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).take(255).collect();
    if cleaned.is_empty() { "file".to_owned() } else { cleaned }
}

/// A byte count in the largest binary unit that divides it ("5 MiB"), for messages.
pub(crate) fn human_size(bytes: u64) -> String {
    use super::{GiB, KiB, MiB};
    for (unit, name) in [(GiB, "GiB"), (MiB, "MiB"), (KiB, "KiB")] {
        if bytes >= unit && bytes.is_multiple_of(unit) {
            return format!("{} {name}", bytes / unit);
        }
    }
    format!("{bytes} bytes")
}

fn refuse(message: impl Into<crate::i18n::Text>) -> BackroomError {
    BackroomError::invalid_field("file", message)
}

/// The client's extension, case-folded (`""` without one).
fn client_extension(client_name: &str) -> String {
    client_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Classifies the file's first bytes against `def`: a signature decides images and PDFs;
/// a text entry needs no signature at all and the client's extension in its list. A ZIP
/// or an XLSX is the local-header magic and the client's extension, never `infer`'s answer (which
/// reads an OOXML zip as DOCX or XLSX by its first entries); an XLSX's central directory is
/// checked at the end ([`xlsx_directory`]).
fn classify(def: &FileDef, head: &[u8], client_name: &str) -> Result<(&'static str, String), BackroomError> {
    let signature = infer::get(head).map(|kind| kind.mime_type());
    let pdf = head.starts_with(b"%PDF-");
    let ext = client_extension(client_name);
    let local = head.starts_with(b"PK\x03\x04");
    let empty_zip = head.starts_with(b"PK\x05\x06");
    for (mime, key_ext) in def.types() {
        let matched = match mime {
            "application/pdf" => pdf,
            super::config::ZIP_TYPE => (local || empty_zip) && ext == "zip",
            super::config::XLSX_TYPE => local && ext == "xlsx",
            TEXT_TYPE => false,
            _ => signature == Some(mime),
        };
        if matched {
            return Ok((mime, key_ext));
        }
    }
    if signature.is_none() && !pdf && !local && !empty_zip && def.text_extensions().contains(&ext.as_str()) {
        return Ok((TEXT_TYPE, ext));
    }
    Err(refuse(format!("The file must be {}.", def.describe())))
}

/// The most central-directory entries an XLSX may have.
const XLSX_ENTRIES: usize = 4096;
/// The largest central directory an XLSX may have.
const XLSX_DIRECTORY: u64 = 1024 * 1024;
/// The end-of-central-directory record's fixed size.
const EOCD: usize = 22;

/// Whether a spooled `.xlsx` of `size` bytes is a workbook, read from its central
/// directory only (nothing is inflated): an end-of-central-directory record in the last
/// `22 + 65,535` bytes, not ZIP64, one disk, at most 4,096 entries and 1 MiB of directory, an
/// entry named `[Content_Types].xml` and one under `xl/`. Leaves the file's position anywhere.
async fn xlsx_directory(file: &mut tokio::fs::File, size: u64) -> std::io::Result<bool> {
    let tail_len = size.min((EOCD + 65_535) as u64);
    let tail_start = size - tail_len;
    let mut tail = vec![0_u8; usize::try_from(tail_len).unwrap_or(0)];
    file.seek(std::io::SeekFrom::Start(tail_start)).await?;
    file.read_exact(&mut tail).await?;
    let Some(directory) = eocd(&tail, tail_start) else {
        return Ok(false);
    };
    let mut bytes = vec![0_u8; usize::try_from(directory.size).unwrap_or(0)];
    file.seek(std::io::SeekFrom::Start(directory.offset)).await?;
    file.read_exact(&mut bytes).await?;
    Ok(workbook_entries(&bytes, directory.entries))
}

/// Where an archive's central directory is.
#[derive(Debug, PartialEq, Eq)]
struct Directory {
    offset: u64,
    size: u64,
    entries: usize,
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The central directory named by the last end-of-central-directory record in `tail` (the file's
/// last bytes, starting at `tail_start`), when it is a plain single-disk archive within the
/// bounds: a ZIP64 marker, a split archive or a directory past the record refuses.
fn eocd(tail: &[u8], tail_start: u64) -> Option<Directory> {
    if tail.len() < EOCD {
        return None;
    }
    let at = (0..=tail.len() - EOCD).rev().find(|&at| {
        tail[at..].starts_with(b"PK\x05\x06") && at + EOCD + usize::from(le16(tail, at + 20)) == tail.len()
    })?;
    let (disk, cd_disk) = (le16(tail, at + 4), le16(tail, at + 6));
    let (on_disk, total) = (le16(tail, at + 8), le16(tail, at + 10));
    let (size, offset) = (le32(tail, at + 12), le32(tail, at + 16));
    if disk != 0 || cd_disk != 0 || on_disk != total || total == 0xFFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF
    {
        return None;
    }
    let entries = usize::from(total);
    let (size, offset) = (u64::from(size), u64::from(offset));
    let record = tail_start + at as u64;
    if entries == 0 || entries > XLSX_ENTRIES || size > XLSX_DIRECTORY || offset.checked_add(size)? > record {
        return None;
    }
    Some(Directory { offset, size, entries })
}

/// Whether the central directory `bytes` holds exactly `entries` well-formed headers, each inside
/// the directory and together filling it, among them `[Content_Types].xml` and a name under `xl/`, and no macro project
/// (`xl/vbaProject.bin`: that is `.xlsm`).
fn workbook_entries(bytes: &[u8], entries: usize) -> bool {
    let (mut at, mut types, mut workbook) = (0_usize, false, false);
    for _ in 0..entries {
        let Some(fixed) = at.checked_add(46).filter(|end| *end <= bytes.len()) else {
            return false;
        };
        if !bytes[at..].starts_with(b"PK\x01\x02") {
            return false;
        }
        let name_len = usize::from(le16(bytes, at + 28));
        let extra = usize::from(le16(bytes, at + 30));
        let comment = usize::from(le16(bytes, at + 32));
        let Some(end) = fixed
            .checked_add(name_len)
            .and_then(|end| end.checked_add(extra))
            .and_then(|end| end.checked_add(comment))
            .filter(|end| *end <= bytes.len())
        else {
            return false;
        };
        let name = &bytes[fixed..fixed + name_len];
        if name.eq_ignore_ascii_case(b"xl/vbaProject.bin") {
            return false;
        }
        types |= name == b"[Content_Types].xml";
        workbook |= name.starts_with(b"xl/");
        at = end;
    }
    // Review nit: the headers fill the directory exactly; bytes after the last one are refused.
    types && workbook && at == bytes.len()
}

/// `503`: no temporary file could be made (shared by action files and artifacts).
pub(crate) fn no_temp_file(error: std::io::Error) -> BackroomError {
    BackroomError::Unavailable(format!("No temporary file: {error}").into())
}

/// A streaming UTF-8 check: valid UTF-8 without a NUL, across chunk boundaries.
#[derive(Default)]
struct Utf8 {
    pending: Vec<u8>,
    failed: bool,
}

impl Utf8 {
    fn feed(&mut self, chunk: &[u8]) {
        if self.failed {
            return;
        }
        if chunk.contains(&0) {
            self.failed = true;
            return;
        }
        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(chunk);
        match std::str::from_utf8(&data) {
            Ok(_) => {}
            Err(error) if error.error_len().is_none() => {
                self.pending = data[error.valid_up_to()..].to_vec();
            }
            Err(_) => self.failed = true,
        }
    }

    fn ok_at_end(&self) -> bool {
        !self.failed && self.pending.is_empty()
    }
}

/// The spooled file: its temporary file (removed when dropped), size, recorded type and key
/// extension.
struct Spooled {
    file: tokio::fs::File,
    size: u64,
    content_type: &'static str,
    ext: String,
}

/// Streams `bytes` into a new temporary file, classifying the first 8 KiB and checking
/// text on every chunk. Stops with `422` on `file` at the first refusal; the stream's own errors
/// (a malformed form, a trailing part, a stream over the route's cap) pass through.
async fn spool<S>(def: &FileDef, client_name: &str, mut bytes: S) -> BackroomResult<Spooled>
where
    S: Stream<Item = BackroomResult<Bytes>> + Send + Unpin,
{
    let std_file = tokio::task::spawn_blocking(tempfile::tempfile)
        .await
        .map_err(|error| BackroomError::Internal(error.to_string()))?
        .map_err(no_temp_file)?;
    #[cfg(feature = "testing")]
    crate::testing::note_temp_file();
    let mut file = tokio::fs::File::from_std(std_file);
    let io = |error: std::io::Error| BackroomError::Unavailable(format!("The temporary file failed: {error}").into());
    let mut size: u64 = 0;
    let mut head: Vec<u8> = Vec::with_capacity(HEAD);
    let mut kind: Option<(&'static str, String)> = None;
    let mut text = Utf8::default();
    while let Some(chunk) = bytes.next().await {
        let chunk = chunk?;
        size = size.saturating_add(chunk.len() as u64);
        if size > def.max_size {
            return Err(refuse(msg!("rule.file_too_large", size = human_size(def.max_size))));
        }
        if head.len() < HEAD {
            let take = (HEAD - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        text.feed(&chunk);
        if kind.is_none() && head.len() >= HEAD {
            kind = Some(classify(def, &head, client_name)?);
        }
        if matches!(&kind, Some((TEXT_TYPE, _))) && text.failed {
            return Err(refuse(msg!("rule.file_text")));
        }
        file.write_all(&chunk).await.map_err(io)?;
    }
    if size == 0 {
        return Err(refuse(msg!("rule.file_empty")));
    }
    let (content_type, ext) = match kind {
        Some(kind) => kind,
        None => classify(def, &head, client_name)?,
    };
    if content_type == TEXT_TYPE && !text.ok_at_end() {
        return Err(refuse(msg!("rule.file_text")));
    }
    file.flush().await.map_err(io)?;
    if content_type == super::config::XLSX_TYPE && !xlsx_directory(&mut file, size).await.map_err(io)? {
        return Err(refuse(format!("The file must be {}.", def.describe())));
    }
    file.seek(std::io::SeekFrom::Start(0)).await.map_err(io)?;
    #[cfg(feature = "testing")]
    crate::testing::note_temp_bytes(size);
    Ok(Spooled {
        file,
        size,
        content_type,
        ext,
    })
}

/// The start of the clock hour around `now`, in unix seconds.
pub(crate) fn hour_of(now: Timestamp) -> i64 {
    let seconds = now.as_second();
    seconds - seconds.rem_euclid(3600)
}

/// Admits `size` bytes to `ctx`'s actor's hourly quota, in its own root transaction,
/// retried up to 3 times when the database is busy.
pub(crate) async fn charge(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    field: &str,
    size: u64,
) -> BackroomResult<()> {
    // Nothing to admit. An empty action artifact gets here: MySQL counts only changed rows, so a
    // `count + 0` update would read as a refusal there.
    if size == 0 {
        return Ok(());
    }
    let actor = &ctx.actor;
    let limit = i64::try_from(rt.files().uploads.hourly(actor.is_human())).unwrap_or(i64::MAX);
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    let over = || async {
        audit::record_denied(ctx, denied(slug, field, "rate_limited")).await;
        Err(BackroomError::RateLimited)
    };
    if size > limit {
        return over().await;
    }
    let window = hour_of(crate::clock::timestamp());
    let mut left = 3;
    loop {
        left -= 1;
        #[cfg(feature = "testing")]
        let forced = crate::testing::forced_busy();
        #[cfg(not(feature = "testing"))]
        let forced = false;
        let result = if forced {
            Err(BackroomError::Busy)
        } else {
            enforce::transaction(Some(None), async || {
                crate::storage::ensure_row(
                    crate::runs::QUOTAS_TABLE,
                    values! {
                        panel: rt.id().to_owned(),
                        actor_kind: actor.kind.as_str(),
                        actor_id: actor.id.clone(),
                        name: QUOTA,
                        window_start: window,
                        count: 0_i64,
                    },
                    &crate::runs::QUOTA_KEY,
                    "count",
                )
                .await?;
                // `size` is at least 1 (an empty file returned above), so a matching row always
                // changes and MySQL's changed-row count is its matched-row count.
                let admitted = db::table(crate::runs::QUOTAS_TABLE)
                    .filter(
                        col("panel").eq(rt.id().to_owned())
                            & col("actor_kind").eq(actor.kind.as_str())
                            & col("actor_id").eq(actor.id.clone())
                            & col("name").eq(QUOTA)
                            & col("window_start").eq(window)
                            & col("count").le(limit - size),
                    )
                    .update(values! { count: col("count") + size })
                    .await?;
                Ok(admitted > 0)
            })
            .await
        };
        match result {
            Ok(true) => return Ok(()),
            Ok(false) => return over().await,
            Err(BackroomError::Busy) if left > 0 => {}
            Err(BackroomError::Busy) => {
                return Err(BackroomError::Unavailable(msg!("error.upload_busy")));
            }
            Err(error) => return Err(error),
        }
    }
}

/// How many bytes `ctx`'s actor may still store this clock hour, read
/// only (an artifact's staging checks it; its publication charges).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn headroom(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<u64> {
    let actor = &ctx.actor;
    let limit = rt.files().uploads.hourly(actor.is_human());
    let window = hour_of(crate::clock::timestamp());
    let used: Option<i64> = db::table(crate::runs::QUOTAS_TABLE)
        .filter(
            col("panel").eq(rt.id().to_owned())
                & col("actor_kind").eq(actor.kind.as_str())
                & col("actor_id").eq(actor.id.clone())
                & col("name").eq(QUOTA)
                & col("window_start").eq(window),
        )
        .value("count")
        .await?;
    Ok(limit.saturating_sub(u64::try_from(used.unwrap_or(0)).unwrap_or(0)))
}

/// A new token: `upl_` and 32 random bytes, base64url-encoded.
fn new_token() -> BackroomResult<String> {
    let seed = laravel::str::random(64);
    let bytes = Sha256::digest(seed.as_bytes());
    Ok(format!(
        "upl_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    ))
}

/// The SHA-256 hex of a token, as the ledger stores it.
pub(crate) fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// The storage write's bound: `uploads.timeout` (a test may shorten it).
pub(crate) fn write_bound(rt: &PanelRuntime) -> Duration {
    #[cfg(feature = "testing")]
    if let Some(timeout) = crate::testing::write_timeout() {
        return timeout;
    }
    rt.files().uploads.timeout
}

fn later(now: Timestamp, by: Duration) -> Timestamp {
    now.checked_add(by).unwrap_or(Timestamp::MAX)
}

/// One reserved ledger row.
struct Reserved {
    id: String,
    token: String,
    key: String,
}

/// The `writing` row, in a root transaction that commits before any byte is written.
async fn reserve(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    target: &Target,
    disk: &str,
    destination: &str,
    name: &str,
    spooled: &Spooled,
) -> BackroomResult<Reserved> {
    let files = rt.files();
    let parent = super::parent_of(&files.uploads.namespace, &target.def.directory);
    let size = i64::try_from(spooled.size).unwrap_or(i64::MAX);
    let mut attempts = 3;
    loop {
        attempts -= 1;
        let random = laravel::str::random(40);
        let key = format!("{parent}/{random}.{}", spooled.ext);
        let token = new_token()?;
        let id = laravel::str::uuid7().to_string();
        let now = crate::clock::timestamp();
        let row = values! {
            id: id.clone(),
            panel: rt.id().to_owned(),
            token_hash: token_hash(&token),
            actor_kind: ctx.actor.kind.as_str(),
            actor_id: ctx.actor.id.clone(),
            resource: target.slug.clone(),
            target: target.field.clone(),
            purpose: target.purpose,
            disk: disk.to_owned(),
            destination: destination.to_owned(),
            object_key: key.clone(),
            parent: parent.clone(),
            object_hash: super::object_hash(disk, destination, &key),
            client_name: name.to_owned(),
            content_type: spooled.content_type,
            size: size,
            status: status::WRITING,
            tombstone: false,
            claim: 0_i64,
            created_at: now,
            deadline: later(now, write_bound(rt)),
            // A token minted while impersonating is that impersonation's alone.
            impersonation_id: ctx.impersonating().map(|live| live.id.clone()),
            // The uploader's tenant (`NULL` for exempt uploaders).
            tenant: rt.tenant_of(ctx).record_tenant(),
        };
        let inserted = enforce::transaction(Some(None), async || {
            db::table(ledger::TABLE).insert(row).await?;
            Ok(())
        })
        .await;
        match inserted {
            Ok(()) => return Ok(Reserved { id, token, key }),
            // A key or token collision (in practice never) draws new ones.
            Err(BackroomError::UniqueConflict { .. }) if attempts > 0 => {}
            Err(error) => return Err(error),
        }
    }
}

/// The temporary file as a stream of chunks for the storage write; `hold` (a test's) runs before
/// the first chunk.
pub(crate) fn chunks(
    file: tokio::fs::File,
    hold: Option<super::hooks::Work>,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static {
    futures::stream::unfold((file, hold), |(mut file, hold)| async move {
        if let Some(work) = hold {
            work().await;
        }
        let mut buffer = vec![0_u8; CHUNK];
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(read) => {
                buffer.truncate(read);
                Some((Ok(Bytes::from(buffer)), (file, None)))
            }
            Err(error) => Some((Err(error), (file, None))),
        }
    })
}

fn unavailable(error: impl std::fmt::Display) -> BackroomError {
    tracing::error!(error = %error, "backroom: storing an upload failed");
    BackroomError::Unavailable(msg!("error.file_not_stored"))
}

/// Uploads `bytes` as `client_name` to `target` for `ctx`'s actor, holding `admission`.
/// `bytes` ends where the form ends (the HTTP route's end-of-form check yields an error
/// for a trailing part).
///
/// # Errors
///
/// `422` on `file` (too large, empty, not accepted), the stream's own errors, `429` for the hourly
/// quota, `503` for a storage error, the write bound, a lost publication or a busy database.
pub(crate) async fn ingest<S>(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    admission: Admission,
    target: &Target,
    client_name: &str,
    bytes: S,
) -> BackroomResult<UploadReceipt>
where
    S: Stream<Item = BackroomResult<Bytes>> + Send + Unpin,
{
    // Declared first, so it drops last: after the temporary file is gone.
    let _admission = admission;
    super::dest::ready(rt).await?;
    let name = clean_name(client_name);
    let spooled = spool(&target.def, &name, bytes).await?;
    charge(rt, ctx, &target.slug, &target.field, spooled.size).await?;
    let disk_name = rt.files().disk_of(&target.def).to_owned();
    let destination = rt
        .files()
        .fingerprint_of(&disk_name)
        .ok_or_else(|| unavailable(format!("disk `{disk_name}` has no destination")))?
        .to_owned();
    let reserved = reserve(rt, ctx, target, &disk_name, &destination, &name, &spooled).await?;
    super::hooks::point(super::hooks::Point::AfterReserve).await;
    let Spooled {
        file,
        size,
        content_type,
        ..
    } = spooled;
    let disk = laravel::storage::disk(&disk_name).map_err(unavailable)?;
    let hold = super::hooks::work(super::hooks::Point::DuringWrite);
    match tokio::time::timeout(write_bound(rt), disk.write_stream(&reserved.key, chunks(file, hold))).await {
        Ok(Ok(())) => {}
        // The row stays `writing`: the sweeper claims it as a tombstone.
        Ok(Err(error)) => return Err(unavailable(error)),
        Err(_) => return Err(unavailable("the storage write timed out")),
    }
    super::hooks::point(super::hooks::Point::AfterBytes).await;
    super::hooks::point(super::hooks::Point::BeforePublish).await;
    let entry = AuditEntry::new(EVENT, Outcome::Ok)
        .resource(target.slug.clone())
        .after(if target.redacted {
            json!({
                "field": target.field,
                "name": crate::audit::REDACTED,
                "type": content_type,
                "size": crate::audit::REDACTED,
            })
        } else {
            json!({
                "field": target.field,
                "name": name,
                "type": content_type,
                "size": size,
            })
        });
    let published = enforce::transaction(Some(None), async || {
        // The lock first, then a fresh clock, so a wait for the database that
        // crosses the deadline loses the publication.
        crate::relations::sql::lock_key(
            ledger::TABLE,
            "id",
            None,
            Some(laravel::db::IntoExpr::into_expr(reserved.id.clone())),
        )
        .await?;
        let now = crate::clock::timestamp();
        let expires_at = later(now, rt.files().uploads.ttl);
        let won = db::table(ledger::TABLE)
            .filter(
                col("id").eq(reserved.id.clone())
                    & col("panel").eq(rt.id().to_owned())
                    & col("status").eq(status::WRITING)
                    & col("claim").eq(0_i64)
                    & col("deadline").gt(now),
            )
            .update(values! { status: status::READY, deadline: expires_at })
            .await?;
        if won == 0 {
            return Ok(None);
        }
        audit::record(ctx, entry.clone()).await?;
        Ok(Some(expires_at))
    })
    .await?;
    let Some(expires_at) = published else {
        if let Err(error) = disk.delete(&reserved.key).await {
            tracing::warn!(error = %error, "backroom: deleting an unpublished upload failed; the sweeper retries");
        }
        return Err(BackroomError::Unavailable(msg!("error.upload_timeout")));
    };
    Ok(UploadReceipt {
        upload: reserved.token,
        name,
        content_type: content_type.to_owned(),
        size,
        expires_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_checks_straddle_chunks() {
        let text = "naïve,ü\n".as_bytes();
        let mut check = Utf8::default();
        for byte in text {
            check.feed(std::slice::from_ref(byte));
        }
        assert!(check.ok_at_end());
        let mut cut = Utf8::default();
        cut.feed(&text[..3]);
        assert!(!cut.ok_at_end(), "an incomplete sequence at the end fails");
        let mut nul = Utf8::default();
        nul.feed(b"a\0b");
        assert!(!nul.ok_at_end());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("re\u{7}port.pdf"), "report.pdf");
        assert_eq!(clean_name("\u{1}"), "file");
        assert_eq!(clean_name(&"é".repeat(300)).chars().count(), 255);
    }

    /// One central-directory header naming `name`, with no extra field or comment.
    fn header(name: &[u8]) -> Vec<u8> {
        let mut header = b"PK\x01\x02".to_vec();
        header.resize(46, 0);
        header[28..30].copy_from_slice(&u16::try_from(name.len()).expect("short").to_le_bytes());
        header.extend_from_slice(name);
        header
    }

    #[test]
    fn a_workbook_directory_ends_with_its_last_header() {
        let mut directory = header(b"[Content_Types].xml");
        directory.extend(header(b"xl/workbook.xml"));
        assert!(workbook_entries(&directory, 2));
        // One header fewer than the directory holds, or bytes after the last one.
        assert!(!workbook_entries(&directory, 1));
        let mut padded = directory.clone();
        padded.extend_from_slice(b"PAD!");
        assert!(!workbook_entries(&padded, 2));
        let mut macros = directory;
        macros.extend(header(b"xl/vbaProject.bin"));
        assert!(!workbook_entries(&macros, 3));
    }

    #[test]
    fn sizes_read_in_binary_units() {
        assert_eq!(human_size(5 * super::super::MiB), "5 MiB");
        assert_eq!(human_size(1500), "1500 bytes");
    }
}
