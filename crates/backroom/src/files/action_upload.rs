//! Action upload inputs: [`Upload`] values, their declaration ([`ActionUpload`]), the
//! wire and sealed forms, and the ledger transitions of a consumed input (consume, release,
//! restore, rebind).
//!
//! A request sends `{ "upload": token }` in an upload slot (the wire form). The kernel consumes the
//! token where it binds the request to an execution, an approval or a run, and replaces it with
//! the sealed form `{ "$backroom_file": id, name, type, size }`, which is what approvals and runs
//! store and what the body's [`Upload`] deserializes from.

use std::borrow::Cow;
use std::sync::Arc;

use bytes::Bytes;
use futures::StreamExt;
use futures::stream::BoxStream;
use laravel::db::{self, Condition, col, values};
use laravel::time::Timestamp;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use super::ledger::{self, purpose, status};
use super::{FileDef, IntoAccepts, is_canonical, key_parent, parent_of, token_hash};
use crate::PanelRuntime;
use crate::action::ErasedAction;
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::resource::ErasedResource;

/// The key of a sealed upload object's file id.
pub(crate) const SEALED_KEY: &str = "$backroom_file";

/// The most files one list input may take.
pub(crate) const MAX_FILES: u16 = 100;

/// How long an immediate run's consumed inputs may stay `attached` before the sweeper takes them
/// (a crash between its commit and their release).
pub(crate) const EXEC_GRACE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// A file an action received: its client name, recorded type and size, and, inside the
/// action's body, its bytes ([`open`](Self::open), [`bytes`](Self::bytes),
/// [`temp_file`](Self::temp_file)).
///
/// An input of type `Upload`, `Option<Upload>`, `Vec<Upload>` or `Option<Vec<Upload>>` is an
/// upload input, declared with `uploads(name = ActionUpload::new(..))` on the action.
#[derive(Clone, PartialEq, Eq)]
pub struct Upload {
    id: String,
    name: String,
    content_type: String,
    size: u64,
    token: Option<String>,
}

impl std::fmt::Debug for Upload {
    /// The name, type and size; never the token or the file's id.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upload")
            .field("name", &self.name)
            .field("content_type", &self.content_type)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Upload {
    /// The client's name for the file, cleaned.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The recorded type (from the input's `Accept`, never the client's).
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// Bytes.
    pub const fn size(&self) -> u64 {
        self.size
    }

    /// An input value sending `receipt`'s token (`{ "upload": token }`), for `Acting::run` with a
    /// typed input and for tests.
    pub fn from_receipt(receipt: &super::UploadReceipt) -> Self {
        Self {
            id: String::new(),
            name: receipt.name.clone(),
            content_type: receipt.content_type.clone(),
            size: receipt.size,
            token: Some(receipt.upload.clone()),
        }
    }

    /// The file ledger row `id` as a body would receive it (an import's commit names its check's
    /// file this way; [`open`](Self::open) still checks the run's binding).
    pub(crate) fn sealed(id: String, name: String, size: u64) -> Self {
        Self {
            id,
            name,
            content_type: String::new(),
            size,
            token: None,
        }
    }

    /// The file's bytes as a stream, capped at [`size`](Self::size). Only inside the body of the
    /// action that received it, while that execution holds it.
    ///
    /// # Errors
    ///
    /// `Invalid` outside the action's body (or for a value without a file); `503` for a storage
    /// error.
    pub async fn open(&self, ctx: &AdminContext) -> BackroomResult<BoxStream<'static, BackroomResult<Bytes>>> {
        let located = self.locate(ctx).await?;
        let disk = laravel::storage::disk(&located.disk).map_err(storage_error)?;
        let file = disk.read_stream(&located.key).await.map_err(storage_error)?;
        let mut left = self.size;
        let stream = file.stream.map(move |chunk| {
            let mut chunk = chunk.map_err(storage_error)?;
            let take = usize::try_from(left).unwrap_or(usize::MAX).min(chunk.len());
            chunk.truncate(take);
            left -= take as u64;
            Ok(chunk)
        });
        Ok(stream.boxed())
    }

    /// The whole file, at most [`size`](Self::size) bytes (see [`open`](Self::open)).
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub async fn bytes(&self, ctx: &AdminContext) -> BackroomResult<Bytes> {
        let located = self.locate(ctx).await?;
        let disk = laravel::storage::disk(&located.disk).map_err(storage_error)?;
        disk.get_with_limit(&located.key, self.size)
            .await
            .map_err(storage_error)
    }

    /// A seekable anonymous temporary file holding the bytes (removed when dropped), for readers
    /// that need `Read + Seek` (a ZIP reader).
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open); `503` when no temporary file can be made.
    pub async fn temp_file(&self, ctx: &AdminContext) -> BackroomResult<std::fs::File> {
        use tokio::io::{AsyncSeekExt, AsyncWriteExt};
        let mut stream = self.open(ctx).await?;
        let file = tokio::task::spawn_blocking(tempfile::tempfile)
            .await
            .map_err(|error| BackroomError::Internal(error.to_string()))?
            .map_err(temp_error)?;
        // Review nit: the writes go through tokio's file (its blocking pool), not this task.
        let mut file = tokio::fs::File::from_std(file);
        while let Some(chunk) = stream.next().await {
            file.write_all(&chunk?).await.map_err(temp_error)?;
        }
        file.flush().await.map_err(temp_error)?;
        file.seek(std::io::SeekFrom::Start(0)).await.map_err(temp_error)?;
        Ok(file.into_std().await)
    }

    /// The ledger row this value names, checked against `ctx`'s binding.
    async fn locate(&self, ctx: &AdminContext) -> BackroomResult<Located> {
        let outside = || BackroomError::invalid(msg!("error.upload_outside_action"));
        let binding = ctx.upload_binding().ok_or_else(outside)?;
        if self.id.is_empty() {
            return Err(outside());
        }
        let rt = crate::panels::runtime(ctx.panel()).await?;
        let res = rt.resource(&binding.resource).ok_or_else(outside)?;
        let action = res.action(&binding.action).ok_or_else(outside)?;
        super::dest::ready(&rt).await?;
        let uploads = action.upload_inputs();
        let targets: Vec<String> = uploads
            .iter()
            .map(|(input, _)| target_of(action.name(), input))
            .collect();
        if targets.is_empty() {
            return Err(outside());
        }
        let row: Option<Row> = db::table(ledger::TABLE)
            .select(Row::columns())
            .filter(
                col("id").eq(self.id.clone())
                    & col("panel").eq(rt.id().to_owned())
                    & col("purpose").eq(purpose::ACTION_INPUT)
                    & col("status").eq(status::ATTACHED)
                    & col("resource").eq(binding.resource.clone())
                    & col("record_key").eq(binding.record_key.clone())
                    & col("target").is_in(targets),
            )
            .first()
            .await?;
        let row = row.ok_or_else(outside)?;
        let (_, spec) = uploads
            .iter()
            .find(|(input, _)| target_of(action.name(), input) == row.target)
            .ok_or_else(outside)?;
        let files = rt.files();
        let disk = files.disk_of(&spec.def);
        let parent = parent_of(&files.uploads.namespace, &spec.def.directory);
        let current = row.disk == disk
            && files.fingerprint_of(disk) == Some(row.destination.as_str())
            && row.parent == parent
            && is_canonical(&row.object_key)
            && key_parent(&row.object_key) == Some(parent.as_str());
        if !current {
            return Err(outside());
        }
        Ok(Located {
            disk: row.disk,
            key: row.object_key,
        })
    }
}

struct Located {
    disk: String,
    key: String,
}

fn storage_error(error: laravel::Error) -> BackroomError {
    tracing::error!(error = %error, "backroom: reading an action's input file failed");
    BackroomError::Unavailable(msg!("error.file_not_stored"))
}

fn temp_error(error: std::io::Error) -> BackroomError {
    super::ingest::no_temp_file(error)
}

#[derive(Clone, Debug, laravel::db::FromRow)]
struct Row {
    id: String,
    target: String,
    disk: String,
    destination: String,
    object_key: String,
    parent: String,
    client_name: String,
    content_type: String,
    size: i64,
}

impl Row {
    fn columns() -> [laravel::db::Expr; 9] {
        [
            col("id"),
            col("target"),
            col("disk"),
            col("destination"),
            col("object_key"),
            col("parent"),
            col("client_name"),
            col("content_type"),
            col("size"),
        ]
    }

    fn metadata(&self) -> Value {
        json!({ "name": self.client_name, "type": self.content_type, "size": self.size })
    }

    fn sealed(&self) -> Value {
        json!({
            SEALED_KEY: self.id,
            "name": self.client_name,
            "type": self.content_type,
            "size": self.size,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    #[serde(rename = "$backroom_file")]
    id: Option<String>,
    name: String,
    #[serde(rename = "type")]
    content_type: String,
    size: u64,
}

impl<'de> Deserialize<'de> for Upload {
    /// The sealed form `{ "$backroom_file", name, type, size }` (what a body receives), or the
    /// metadata form `{ name, type, size }` (what a preview receives; it opens nothing). A wire
    /// object (`{ "upload": … }`) never deserializes.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let shape = Fields::deserialize(deserializer)?;
        Ok(Self {
            id: shape.id.unwrap_or_default(),
            name: shape.name,
            content_type: shape.content_type,
            size: shape.size,
            token: None,
        })
    }
}

impl Serialize for Upload {
    /// `{ "upload": token }` for a value made with [`Upload::from_receipt`]; otherwise
    /// `{ name, type, size }` (never the file's id).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match &self.token {
            Some(token) => json!({ "upload": token }),
            None => json!({ "name": self.name, "type": self.content_type, "size": self.size }),
        };
        value.serialize(serializer)
    }
}

impl JsonSchema for Upload {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Upload")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "object", "x-admin": { "upload": true } })
    }
}

/// How an upload input is declared: what it accepts, its largest file, its disk and
/// directory, and (for a list) how many files it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct ActionUpload {
    pub(crate) def: FileDef,
    max_files: Option<u16>,
    min_files: Option<u16>,
}

impl ActionUpload {
    /// An input accepting `accept` (as `.file(..)` on a field).
    pub fn new(accept: impl IntoAccepts) -> Self {
        Self {
            def: FileDef::new(accept),
            max_files: None,
            min_files: None,
        }
    }

    /// An input accepting PNG, JPEG, GIF or WebP images.
    pub fn image() -> Self {
        Self {
            def: FileDef::image(),
            max_files: None,
            min_files: None,
        }
    }

    /// The largest file, in bytes (default 10 MiB, 1 byte to 2 GiB).
    pub const fn max_size(mut self, bytes: u64) -> Self {
        self.def.max_size = bytes;
        self
    }

    /// The disk (default: the panel's upload disk).
    pub fn disk(mut self, name: impl Into<String>) -> Self {
        self.def.disk = Some(name.into());
        self
    }

    /// The key's directory under the managed namespace (default: none).
    pub fn directory(mut self, directory: impl Into<String>) -> Self {
        self.def.directory = directory.into();
        self
    }

    /// The most files a list input takes (1–100; default 20).
    pub const fn max_files(mut self, n: u16) -> Self {
        self.max_files = Some(n);
        self
    }

    /// The fewest files a list input takes (at most `max_files`; default 1 for `Vec<Upload>`, 0
    /// for `Option<Vec<Upload>>`).
    pub const fn min_files(mut self, n: u16) -> Self {
        self.min_files = Some(n);
        self
    }

    /// The file definition (never public).
    pub(crate) const fn def(&self) -> &FileDef {
        &self.def
    }

    /// The most files, for a list input.
    pub(crate) fn max_files_or_default(&self) -> u16 {
        self.max_files.unwrap_or(20)
    }

    /// The fewest files, for a list input (`optional`: an `Option<Vec<Upload>>`).
    pub(crate) fn min_files_or_default(&self, optional: bool) -> u16 {
        self.min_files.unwrap_or(u16::from(!optional))
    }

    /// Why this declaration can't boot for a `shape` input, apart from its destination.
    pub(crate) fn problem(&self, shape: Shape) -> Option<String> {
        if let Some(problem) = self.def.problem() {
            return Some(problem);
        }
        if self.def.public {
            return Some("an upload input can't be public".to_owned());
        }
        match shape {
            Shape::Single { .. } => {
                if self.max_files.is_some() || self.min_files.is_some() {
                    return Some(
                        "`max_files` and `min_files` are for list inputs (`Vec<Upload>`); this input takes one file"
                            .to_owned(),
                    );
                }
            }
            Shape::List { nullable } => {
                let max = self.max_files_or_default();
                if !(1..=MAX_FILES).contains(&max) {
                    return Some(format!("`max_files` must be 1 to {MAX_FILES}, not {max}"));
                }
                let min = self.min_files_or_default(nullable);
                if min > max {
                    return Some(format!("`min_files` ({min}) is more than `max_files` ({max})"));
                }
            }
        }
        None
    }
}

/// The shape of an upload input's property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `Upload` / `Option<Upload>`.
    Single { nullable: bool },
    /// `Vec<Upload>` / `Option<Vec<Upload>>`.
    List { nullable: bool },
}

/// The ledger `target` of upload input `input` of action `action`: `@action.input`. A kernel
/// action's own leading `@` is dropped (`@import_check.file`).
pub(crate) fn target_of(action: &str, input: &str) -> String {
    format!("@{}.{input}", action.strip_prefix('@').unwrap_or(action))
}

/// The ledger `target` of action `action`'s artifacts: `@action#artifact` (a kernel action's own
/// leading `@` dropped).
pub(crate) fn artifact_target(action: &str) -> String {
    format!("@{}#artifact", action.strip_prefix('@').unwrap_or(action))
}

/// The action an upload target's action segment names on `res`: the action of that name, or the
/// kernel's `@import_check` for `import_check` on a resource that declares imports (boot keeps a
/// user action from taking that name there).
pub(crate) fn upload_action<'a>(res: &'a dyn ErasedResource, name: &str) -> Option<&'a Arc<dyn ErasedAction>> {
    res.action(name).or_else(|| {
        (res.import_config().is_some() && Some(name) == crate::import::CHECK.strip_prefix('@'))
            .then(|| res.action(crate::import::CHECK))
            .flatten()
    })
}

/// Whether `name` is an upload-able action or input name: `[a-z0-9_-]+`.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_marker(schema: &Value) -> bool {
    schema.pointer("/x-admin/upload") == Some(&Value::Bool(true))
}

fn kinds(schema: &Value) -> (Option<&str>, bool) {
    match schema.get("type") {
        Some(Value::String(kind)) => (Some(kind.as_str()), false),
        Some(Value::Array(kinds)) => (
            kinds.iter().filter_map(Value::as_str).find(|kind| *kind != "null"),
            kinds.iter().any(|kind| kind == "null"),
        ),
        _ => (None, false),
    }
}

/// The shape of a raw (profile-normalized, unmarked) property, when it is an upload property.
pub(crate) fn raw_shape(property: &Value) -> Option<Shape> {
    let (kind, nullable) = kinds(property);
    match kind {
        Some("object") if is_marker(property) => Some(Shape::Single { nullable }),
        Some("array") if property.get("items").is_some_and(is_marker) => Some(Shape::List { nullable }),
        _ => None,
    }
}

/// The wire schema of one upload object.
fn wire_object() -> Value {
    json!({
        "type": "object",
        "properties": { "upload": { "type": "string", "pattern": super::TOKEN_PATTERN } },
        "required": ["upload"],
        "additionalProperties": false,
    })
}

/// An upload property's description: the author's text, then where its token comes from (with
/// the owner's slug where the reader knows it, as an MCP tool does).
fn described(authored: Option<&str>, owner: Option<&str>, target: &str, spec: &ActionUpload) -> String {
    let source = match owner {
        Some(owner) => format!("with resource \"{owner}\" and field \"{target}\""),
        None => format!("with field \"{target}\""),
    };
    let token = format!(
        "A token from POST /uploads (MCP: uploads_create) {source}: {}.",
        spec.def.describe()
    );
    match authored {
        Some(text) => format!("{} {token}", text.trim_end()),
        None => token,
    }
}

/// Review (B m3): `schema` (an action's published input schema) with each upload property's
/// description naming its owner `slug` too, so an agent can call `uploads_create` from the
/// description alone.
pub(crate) fn with_owner(mut schema: Value, slug: &str, action: &dyn ErasedAction) -> Value {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return schema;
    };
    for (input, spec) in action.upload_inputs() {
        let Some(property) = properties.get_mut(input) else {
            continue;
        };
        let marker = property.pointer("/items/x-admin").or_else(|| property.get("x-admin"));
        if marker.and_then(|marker| marker.get("kind")) != Some(&Value::from("file")) {
            continue;
        }
        let authored = marker
            .and_then(|marker| marker.get("help"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let target = target_of(action.name(), input);
        property["description"] = described(authored.as_deref(), Some(slug), &target, &spec).into();
    }
    schema
}

/// Replaces each upload property of the canonical `schema` declared in `uploads` with
/// its wire schema (an `{ upload }` object or a list of them) and the SPA's `x-admin` file hints.
/// A property without a declaration (or a declaration without a property) is left for boot to
/// report.
pub(crate) fn mark_uploads(schema: &mut Value, action: &str, uploads: &[(&'static str, ActionUpload)]) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (input, spec) in uploads {
        let Some(property) = properties.get_mut(*input) else {
            continue;
        };
        let Some(shape) = raw_shape(property) else {
            continue;
        };
        let target = target_of(action, input);
        let authored = property.get("description").and_then(Value::as_str).map(str::to_owned);
        // Agents always learn where the token comes from, after the author's own text.
        let description = described(authored.as_deref(), None, &target, spec);
        let mut file = spec.def.admin_json();
        let mut wired = match shape {
            Shape::Single { nullable } => {
                let mut object = wire_object();
                if nullable {
                    object["type"] = json!(["object", "null"]);
                }
                object
            }
            Shape::List { nullable } => {
                file["multiple"] = true.into();
                file["max_files"] = spec.max_files_or_default().into();
                file["min_files"] = spec.min_files_or_default(nullable).into();
                json!({
                    "type": if nullable { json!(["array", "null"]) } else { json!("array") },
                    "items": wire_object(),
                    "minItems": spec.min_files_or_default(nullable),
                    "maxItems": spec.max_files_or_default(),
                })
            }
        };
        wired["description"] = description.into();
        if let Some(title) = property.get("title") {
            wired["title"] = title.clone();
        }
        let mut admin = property
            .get("x-admin")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        admin.remove("upload");
        let mut marker = Map::new();
        marker.insert("kind".to_owned(), "file".into());
        marker.insert("target".to_owned(), target.into());
        marker.insert("file".to_owned(), file);
        // The author's text is the people's help too; the generated text is for agents only.
        if let Some(help) = authored {
            marker.insert("help".to_owned(), help.into());
        }
        match shape {
            // A list's marker sits on `items`, the upload object a reader looks for;
            // the array keeps its other hints (and the counts).
            Shape::List { .. } => {
                wired["items"]["x-admin"] = Value::Object(marker);
                if !admin.is_empty() {
                    wired["x-admin"] = Value::Object(admin);
                }
            }
            Shape::Single { .. } => {
                admin.extend(marker);
                wired["x-admin"] = Value::Object(admin);
            }
        }
        *property = wired;
    }
}

/// Whether a canonical (marked) property is an upload input's.
pub(crate) fn is_upload_property(property: &Value) -> bool {
    let marked = |schema: &Value| {
        schema.pointer("/x-admin/kind") == Some(&json!("file")) && schema.pointer("/x-admin/target").is_some()
    };
    marked(property) || property.get("items").is_some_and(marked)
}

/// The upload objects of `input` with their error paths (`archive`, `pages.3`), per declared
/// upload input. Absent and `null` inputs have none.
fn slots<'a>(action: &dyn ErasedAction, input: &'a Value) -> Vec<(String, String, &'a Value)> {
    let mut slots = Vec::new();
    for (name, _) in action.upload_inputs() {
        match input.get(name) {
            Some(Value::Array(items)) => {
                for (index, item) in items.iter().enumerate() {
                    slots.push((name.to_owned(), format!("{name}.{index}"), item));
                }
            }
            Some(Value::Null) | None => {}
            Some(value) => slots.push((name.to_owned(), name.to_owned(), value)),
        }
    }
    slots
}

fn slots_mut<'a>(action: &dyn ErasedAction, input: &'a mut Value) -> Vec<(String, String, &'a mut Value)> {
    let names: Vec<&'static str> = action.upload_inputs().into_iter().map(|(name, _)| name).collect();
    let mut slots = Vec::new();
    let Some(object) = input.as_object_mut() else {
        return slots;
    };
    for (key, value) in object.iter_mut() {
        if !names.contains(&key.as_str()) {
            continue;
        }
        match value {
            Value::Array(items) => {
                for (index, item) in items.iter_mut().enumerate() {
                    slots.push((key.clone(), format!("{key}.{index}"), item));
                }
            }
            Value::Null => {}
            value => slots.push((key.clone(), key.clone(), value)),
        }
    }
    slots
}

fn wire_token(value: &Value) -> Option<&str> {
    value
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("upload"))
        .and_then(Value::as_str)
}

/// The sealed object's file id, when `value` is exactly a sealed object.
fn sealed_id(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    let shaped = object.len() == 4
        && object.get("name").is_some_and(Value::is_string)
        && object.get("type").is_some_and(Value::is_string)
        && object.get("size").is_some_and(Value::is_u64);
    shaped.then(|| object.get(SEALED_KEY).and_then(Value::as_str)).flatten()
}

/// One token sent in two slots is `422 rule.upload_duplicate` on the second.
///
/// # Errors
///
/// As above.
pub(crate) fn check_duplicates(action: &dyn ErasedAction, input: &Value) -> BackroomResult<()> {
    let mut seen: Vec<&str> = Vec::new();
    for (_, path, value) in slots(action, input) {
        if let Some(token) = wire_token(value) {
            if seen.contains(&token) {
                return Err(BackroomError::invalid_field(path, msg!("rule.upload_duplicate")));
            }
            seen.push(token);
        }
    }
    Ok(())
}

/// A token-shaped stand-in, for validating a sealed input against the wire schema.
const STAND_IN: &str = "upl_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// Validates a stored (sealed) input: every upload slot holds exactly a sealed object
/// (a wire token left unconsumed is the kernel's bug, `500`), and the rest validates as the wire
/// input would.
///
/// # Errors
///
/// `422` as [`ErasedAction::validate_input`]; `500` for an unconsumed or malformed slot.
pub(crate) fn validate_sealed(action: &dyn ErasedAction, input: &Value) -> BackroomResult<()> {
    // An import commit stores the check it was sent with the ticket the kernel froze beside it.
    if action.import_stage() == Some(crate::import::ImportStage::Commit) {
        let mut sent = input.clone();
        if let Some(object) = sent.as_object_mut() {
            object.remove("ticket");
            object.remove("ticket_v2");
        }
        return action.validate_input(&sent);
    }
    if action.upload_inputs().is_empty() {
        return action.validate_input(input);
    }
    let mut wire = input.clone();
    for (_, path, value) in slots_mut(action, &mut wire) {
        if sealed_id(value).is_none() {
            tracing::error!(action = action.name(), input = %path, "backroom: an upload input reached its body unconsumed");
            return Err(BackroomError::Internal(format!(
                "upload input `{path}` of action `{}` wasn't consumed",
                action.name()
            )));
        }
        *value = json!({ "upload": STAND_IN });
    }
    action.validate_input(&wire)
}

/// The file ids of a sealed input, by ledger target.
pub(crate) fn sealed_files(action: &dyn ErasedAction, input: &Value) -> Vec<(String, String)> {
    slots(action, input)
        .into_iter()
        .filter_map(|(name, _, value)| sealed_id(value).map(|id| (target_of(action.name(), &name), id.to_owned())))
        .collect()
}

/// `input` with each sealed (or wire) upload object replaced by `{ name, type, size }`
/// (a wire object, which has no metadata, by `null`), each with `download_url` from `url` (the
/// file id's route) when given. Values that aren't upload objects stay.
pub(crate) fn project_inputs(
    action: Option<&dyn ErasedAction>,
    input: &mut Value,
    url: Option<&dyn Fn(&str) -> String>,
) {
    let project = |value: &mut Value, url: Option<&dyn Fn(&str) -> String>| {
        if let Some(id) = sealed_id(value).map(str::to_owned)
            && let Some(object) = value.as_object_mut()
        {
            object.remove(SEALED_KEY);
            if let Some(url) = url {
                object.insert("download_url".to_owned(), url(&id).into());
            }
        } else if wire_token(value).is_some() {
            *value = Value::Null;
        }
    };
    let Some(action) = action else {
        // The action is gone: any sealed object at the top level or in a list.
        if let Some(object) = input.as_object_mut() {
            for value in object.values_mut() {
                match value {
                    Value::Array(items) => items.iter_mut().for_each(|item| project(item, url)),
                    value => project(value, url),
                }
            }
        }
        return;
    };
    let declared: Vec<&'static str> = action.upload_inputs().into_iter().map(|(name, _)| name).collect();
    for (_, _, value) in slots_mut(action, input) {
        project(value, url);
    }
    // Review (B m2, A n-1): a member the action no longer declares as an upload (an input
    // renamed or dropped since the request was stored) never shows a file's id either, and has
    // no link (the inputs route serves declared inputs only).
    let strip = |value: &mut Value| {
        if sealed_id(value).is_some()
            && let Some(object) = value.as_object_mut()
        {
            object.remove(SEALED_KEY);
        }
    };
    if let Some(object) = input.as_object_mut() {
        object
            .iter_mut()
            .filter(|(key, _)| !declared.contains(&key.as_str()))
            .for_each(|(_, value)| match value {
                Value::Array(items) => items.iter_mut().for_each(strip),
                value => strip(value),
            });
    }
}

/// The consumption predicate of a wire token for `input`, without the status.
fn token_predicate(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    target: &str,
    def: &FileDef,
    token: &str,
    now: Timestamp,
) -> Option<Condition> {
    let files = rt.files();
    let disk = files.disk_of(def).to_owned();
    let destination = files.fingerprint_of(&disk)?.to_owned();
    let record = rt.tenant_of(ctx).record_tenant();
    Some(
        col("token_hash").eq(token_hash(token))
            & col("panel").eq(ctx.panel().to_owned())
            & col("purpose").eq(purpose::ACTION_INPUT)
            & col("actor_kind").eq(ctx.actor.kind.as_str())
            & col("actor_id").eq(ctx.actor.id.clone())
            & match ctx.impersonating() {
                Some(live) => col("impersonation_id").eq(live.id.clone()),
                None => col("impersonation_id").is_null(),
            }
            & col("resource").eq(res.slug())
            & col("target").eq(target.to_owned())
            & col("disk").eq(disk)
            & col("destination").eq(destination)
            & col("deadline").gt(now)
            & match record {
                Some(tenant) => col("tenant").eq(tenant),
                None => col("tenant").is_null(),
            },
    )
}

/// [`token_predicate`] without the deadline (a held token's), for the in-flight check.
fn predicate_again(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    target: &str,
    def: &FileDef,
    token: &str,
) -> Condition {
    // Any deadline: a bound every driver stores (`Timestamp::MIN` is out of PostgreSQL's and
    // MySQL's ranges).
    let any = Timestamp::from_second(946_684_800).unwrap_or(Timestamp::UNIX_EPOCH);
    token_predicate(rt, ctx, res, target, def, token, any).unwrap_or_else(|| col("id").is_null())
}

/// Whether a consumed row still fits its input's current rules, as `write.rs` checks a field's.
fn fits(rt: &PanelRuntime, def: &FileDef, row: &Row) -> bool {
    let parent = parent_of(&rt.files().uploads.namespace, &def.directory);
    let ext = row
        .object_key
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_owned())
        .unwrap_or_default();
    u64::try_from(row.size).is_ok_and(|size| size <= def.max_size)
        && def
            .types()
            .iter()
            .any(|(mime, accepted)| *mime == row.content_type && *accepted == ext)
        && is_canonical(&row.object_key)
        && key_parent(&row.object_key) == Some(parent.as_str())
        && row.parent == parent
}

fn lost(path: &str) -> BackroomError {
    BackroomError::invalid_field(path.to_owned(), msg!("rule.upload_lost"))
}

/// `input` with each wire token resolved read-only to `{ name, type, size }` (a dry run,
/// an approval's preview). Nothing changes state.
///
/// # Errors
///
/// `422 rule.upload_lost` on the first slot whose token wouldn't be consumed now; `503` before the
/// stale check.
pub(crate) async fn describe(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    input: &Value,
) -> BackroomResult<Value> {
    let uploads = action.upload_inputs();
    let mut described = input.clone();
    if uploads.is_empty() || slots(action, input).is_empty() {
        return Ok(described);
    }
    super::dest::ready(rt).await?;
    let now = crate::clock::timestamp();
    for (name, path, value) in slots_mut(action, &mut described) {
        let Some(token) = wire_token(value).map(str::to_owned) else {
            continue;
        };
        let Some((_, spec)) = uploads.iter().find(|(input, _)| *input == name) else {
            continue;
        };
        let target = target_of(action.name(), &name);
        let Some(predicate) = token_predicate(rt, ctx, res, &target, &spec.def, &token, now) else {
            return Err(lost(&path));
        };
        let row: Option<Row> = db::table(ledger::TABLE)
            .select(Row::columns())
            .filter(predicate & col("status").eq(status::READY))
            .first()
            .await?;
        match row {
            Some(row) if fits(rt, &spec.def, &row) => *value = row.metadata(),
            _ => return Err(lost(&path)),
        }
    }
    Ok(described)
}

/// Consumes each wire token of `input` for `ctx`'s actor (`ready → attached`, bound to
/// `record_key`, with `purge_after`), re-checks it against the input's current rules, and replaces
/// it with the sealed object. Runs on the default connection, inside the caller's transaction
/// (a rollback leaves every token `ready`). Returns how many files it consumed.
///
/// # Errors
///
/// `422 rule.upload_lost` on the first slot that can't be consumed; `503` before the stale check.
pub(crate) async fn consume(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    input: &mut Value,
    record_key: &str,
    purge_after: Option<Timestamp>,
) -> BackroomResult<usize> {
    let uploads = action.upload_inputs();
    if uploads.is_empty() || slots(action, input).is_empty() {
        return Ok(0);
    }
    super::dest::ready(rt).await?;
    let now = crate::clock::timestamp();
    let mut consumed = 0;
    for (name, path, value) in slots_mut(action, input) {
        let Some(token) = wire_token(value).map(str::to_owned) else {
            return Err(lost(&path));
        };
        let Some((_, spec)) = uploads.iter().find(|(input, _)| *input == name) else {
            return Err(lost(&path));
        };
        let target = target_of(action.name(), &name);
        let Some(predicate) = token_predicate(rt, ctx, res, &target, &spec.def, &token, now) else {
            return Err(lost(&path));
        };
        let changed = db::table(ledger::TABLE)
            .filter(predicate & col("status").eq(status::READY))
            .update(values! {
                status: status::ATTACHED,
                record_key: record_key.to_owned(),
                attached_at: now,
                purge_after: purge_after,
            })
            .await?;
        if changed != 1 {
            // The same token is held by an immediate run still in flight (or one
            // that just finished): a retry answers `409`, not "lost".
            let held = db::table(ledger::TABLE)
                .filter(
                    predicate_again(rt, ctx, res, &target, &spec.def, &token)
                        & col("status").eq(status::ATTACHED)
                        & col("purge_after").is_not_null(),
                )
                .count()
                .await?;
            if held > 0 {
                return Err(BackroomError::Conflict(msg!("error.upload_in_use")));
            }
            return Err(lost(&path));
        }
        let row: Option<Row> = db::table(ledger::TABLE)
            .select(Row::columns())
            .filter(
                col("token_hash").eq(token_hash(&token))
                    & col("status").eq(status::ATTACHED)
                    & col("record_key").eq(record_key.to_owned()),
            )
            .first()
            .await?;
        match row {
            Some(row) if fits(rt, &spec.def, &row) => *value = row.sealed(),
            _ => return Err(lost(&path)),
        }
        consumed += 1;
    }
    Ok(consumed)
}

fn later(now: Timestamp, by: std::time::Duration) -> Timestamp {
    now.checked_add(by).unwrap_or(Timestamp::MAX)
}

/// When an immediate run's consumed inputs may be swept if never released.
pub(crate) fn exec_purge_after() -> Timestamp {
    later(crate::clock::timestamp(), EXEC_GRACE)
}

/// A fresh `exec:<uuid7>` binding for an immediate run.
pub(crate) fn exec_key() -> String {
    format!("exec:{}", laravel::str::uuid7())
}

/// `approval:<id>`.
pub(crate) fn approval_key(id: &str) -> String {
    format!("approval:{id}")
}

/// `run:<id>`.
pub(crate) fn run_key(id: &str) -> String {
    format!("run:{id}")
}

fn bound(panel: &str, record_key: &str) -> Condition {
    col("panel").eq(panel.to_owned())
        & col("purpose").eq(purpose::ACTION_INPUT)
        & col("status").eq(status::ATTACHED)
        & col("record_key").eq(record_key.to_owned())
}

/// Lets go of every input bound to `record_key` (`attached → discarding`, due now), on
/// the current connection (inside the caller's transaction when there is one). Returns how many.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn release(panel: &str, record_key: &str) -> BackroomResult<u64> {
    let now = crate::clock::timestamp();
    Ok(db::table(ledger::TABLE)
        .filter(bound(panel, record_key))
        .update(values! { status: status::DISCARDING, deadline: now })
        .await?)
}

/// [`release`] by record key alone (an approval's: ids are unique across panels).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn release_bound(record_key: &str) -> BackroomResult<u64> {
    let now = crate::clock::timestamp();
    Ok(db::table(ledger::TABLE)
        .filter(
            col("record_key").eq(record_key.to_owned())
                & col("purpose").eq(purpose::ACTION_INPUT)
                & col("status").eq(status::ATTACHED),
        )
        .update(values! { status: status::DISCARDING, deadline: now })
        .await?)
}

/// [`release`], logged instead of failing (after-commit work).
pub(crate) async fn release_logged(panel: &str, record_key: &str) {
    if let Err(error) = release(panel, record_key).await {
        tracing::warn!(error = %error, record_key, "backroom: releasing an action's input files failed; the sweeper takes them later");
    }
}

/// Gives an immediate run's inputs back (`attached → ready`, unbound), when its
/// work never committed. The deadline stays the token's own.
pub(crate) async fn restore_logged(panel: &str, record_key: &str) {
    let restored = db::table(ledger::TABLE)
        .filter(bound(panel, record_key) & col("purge_after").is_not_null())
        .update(values! {
            status: status::READY,
            record_key: None::<String>,
            attached_at: None::<Timestamp>,
            purge_after: None::<Timestamp>,
        })
        .await;
    if let Err(error) = restored {
        tracing::warn!(error = %error, record_key, "backroom: returning an action's input files failed; the sweeper takes them later");
    }
}

/// Moves every input bound to `from` to `to` (an approval handing off to its run).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn rebind(panel: &str, from: &str, to: &str) -> BackroomResult<u64> {
    Ok(db::table(ledger::TABLE)
        .filter(bound(panel, from))
        .update(values! { record_key: to.to_owned() })
        .await?)
}

/// Whether every sealed file of `input` is still bound to `record_key` (a run's start).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn still_bound(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    input: &Value,
    record_key: &str,
) -> BackroomResult<bool> {
    let files = sealed_files(action, input);
    if files.is_empty() {
        return Ok(true);
    }
    let ids: Vec<String> = files.iter().map(|(_, id)| id.clone()).collect();
    let found: Vec<(String, String)> = db::table(ledger::TABLE)
        .select([col("id"), col("target")])
        .filter(bound(rt.id(), record_key) & col("resource").eq(res.slug()) & col("id").is_in(ids))
        .get()
        .await?;
    Ok(files.iter().all(|(target, id)| {
        found
            .iter()
            .any(|(found_id, found_target)| found_id == id && found_target == target)
    }))
}

/// What the kernel binds an action body to: the execution that holds its inputs.
#[derive(Clone, Debug)]
pub(crate) struct UploadBinding {
    pub(crate) resource: String,
    pub(crate) action: String,
    pub(crate) record_key: String,
}

impl UploadBinding {
    pub(crate) fn new(res: &dyn ErasedResource, action: &dyn ErasedAction, record_key: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            resource: res.slug().to_owned(),
            action: action.name().to_owned(),
            record_key: record_key.into(),
        })
    }
}

/// The metadata of a pending approval's input file `file_id`, when it is one of its
/// stored inputs and still bound to it: `(disk, key, name, type)`.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn approval_input(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    approval_id: &str,
    input: &Value,
    file_id: &str,
) -> BackroomResult<Option<(String, String, String, String)>> {
    let Some((target, _)) = sealed_files(action, input).into_iter().find(|(_, id)| id == file_id) else {
        return Ok(None);
    };
    let row: Option<Row> = db::table(ledger::TABLE)
        .select(Row::columns())
        .filter(
            bound(rt.id(), &approval_key(approval_id))
                & col("id").eq(file_id.to_owned())
                & col("resource").eq(res.slug())
                & col("target").eq(target.clone()),
        )
        .first()
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let uploads = action.upload_inputs();
    let Some((_, spec)) = uploads
        .iter()
        .find(|(name, _)| target_of(action.name(), name) == target)
    else {
        return Ok(None);
    };
    let files = rt.files();
    let disk = files.disk_of(&spec.def);
    let parent = parent_of(&files.uploads.namespace, &spec.def.directory);
    let current = row.disk == disk
        && files.fingerprint_of(disk) == Some(row.destination.as_str())
        && row.parent == parent
        && is_canonical(&row.object_key)
        && key_parent(&row.object_key) == Some(parent.as_str());
    Ok(current.then_some((row.disk, row.object_key, row.client_name, row.content_type)))
}
