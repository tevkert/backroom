//! Files: file and image fields, the upload ledger and its managed namespace, uploads
//! through one kernel function (`ingest`), safe serving through one authorized lookup
//! (`locate`), and the sweeper.
//!
//! A string column holds a storage key; `f.field(col).image()` or `.file(accept)` makes it a file
//! field. Bytes reach it only through single-use upload tokens. No storage key ever reaches an
//! output: replies carry `{ name, type, size, version, url? }`.

pub(crate) mod action_upload;
#[doc(hidden)]
pub mod artifacts;
pub(crate) mod config;
pub(crate) mod dest;
pub(crate) mod ingest;
#[doc(hidden)]
pub mod ledger;
pub(crate) mod meta;
pub(crate) mod serve;
mod status;
mod sweep;
mod upload;
// Upload tokens, file bookkeeping and delete discards.
pub(crate) mod write;

pub use self::action_upload::{ActionUpload, Upload};
pub use self::artifacts::{StagedArtifact, StoredArtifact};
pub use self::ingest::{Admission, UploadReceipt, admit};
pub(crate) use self::ingest::{
    authorize, can_upload_where, ingest, input_lines, inspect_lines, refuse_inside_transaction, token_hash,
};
pub(crate) use self::serve::{project_changes, project_preview, project_result, project_stored, read_values};
pub use self::status::{FilesStatus, status};
#[doc(hidden)]
pub use self::sweep::selection_sql;
pub use self::sweep::{Swept, sweep};
pub(crate) use self::upload::{canonical_tail, decoded, decoded_len, form_limit, too_large, xsrf_matches};
pub use self::upload::{upload, upload_forgery};

pub use self::config::{Accept, FileDef, GiB, IntoAccepts, KiB, MiB, Uploads, XLSX_TYPE};
pub(crate) use self::config::{FORM_OVERHEAD, TEXT_TYPE};
#[doc(hidden)]
pub use self::dest::fingerprint;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use laravel::config::filesystems::Filesystems;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

/// The table a file binding's ownership is keyed by: the bare table name, case-folded, without
/// its connection, schema or quotes. Two tables of one name on different connections or schemas
/// count as one, which can only refuse more.
pub(crate) fn owned_table(identity: &str) -> String {
    let table = identity.split_once(':').map_or(identity, |(_, table)| table);
    let table = table.rsplit('.').next().unwrap_or(table);
    table
        .trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'))
        .to_lowercase()
}

/// The other resource over `res`'s table whose uploads a hard delete through `res` would leave
/// behind: one that stores a file's name or size there and doesn't keep its files on delete.
/// Such a delete is refused, so a row's file is only ever let go of by the resource that owns it.
pub(crate) fn owner_elsewhere<'a>(
    rt: &'a crate::PanelRuntime,
    res: &dyn crate::resource::ErasedResource,
) -> Option<&'a Arc<dyn crate::resource::ErasedResource>> {
    let table = owned_table(&res.store().table_identity()?);
    rt.resources().iter().find(|other| {
        other.slug() != res.slug()
            && other
                .store()
                .table_identity()
                .is_some_and(|identity| owned_table(&identity) == table)
            && other.fields().iter().any(|field| {
                field.file_meta_of.as_ref().is_some_and(|file| {
                    other
                        .field(file)
                        .is_some_and(|file| matches!(&file.kind, crate::schema::FieldType::File(def) if !def.keep))
                })
            })
    })
}

/// The resource that stores a file's original name or size owns the file's column and the columns
/// it stores into. Discovery leaves them out of every other discovered resource over the table; a
/// resource registered by hand that declares one is refused here, naming both. Columns compare
/// case-insensitively.
pub(crate) fn check_meta_owners(registry: &crate::panels::PanelRegistry) -> Vec<String> {
    let identity =
        |res: &Arc<dyn crate::resource::ErasedResource>| res.store().table_identity().map(|table| owned_table(&table));
    let mut problems = Vec::new();
    for rt in registry.iter() {
        // table -> (column -> (owning resource, file field)).
        let mut owned: BTreeMap<String, BTreeMap<String, (String, String)>> = BTreeMap::new();
        for res in rt.resources() {
            let Some(table) = identity(res) else {
                continue;
            };
            for field in res.fields() {
                if let Some(file) = &field.file_meta_of {
                    let columns = owned.entry(table.clone()).or_default();
                    for column in [file, &field.name] {
                        columns
                            .entry(column.to_lowercase())
                            .or_insert_with(|| (res.slug().to_owned(), file.clone()));
                    }
                }
            }
        }
        for res in rt.resources() {
            let Some(columns) = identity(res).and_then(|table| owned.get(&table)) else {
                continue;
            };
            for field in res.fields() {
                let Some((owner, file)) = columns.get(&field.name.to_lowercase()) else {
                    continue;
                };
                if owner != res.slug() {
                    problems.push(format!(
                        "`{}` declares the field `{}`, but `{owner}` owns that column: it stores the \
                         original name or size of its file `{file}`, so the file's column and the \
                         columns holding its name and size are `{owner}`'s alone, and other resources \
                         over the same table leave them out",
                        res.slug(),
                        field.name
                    ));
                }
            }
        }
    }
    problems
}

/// A table with a managed file column belongs to one panel. When a panel's resource
/// over a table (by connection and table) declares a file field, another panel's resource over
/// that table is refused, whatever fields it shows: one problem per such resource, naming both
/// panels, resources and the table.
pub(crate) fn check_file_owners(registry: &crate::panels::PanelRegistry, default_connection: &str) -> Vec<String> {
    use crate::schema::FieldType;

    // A model naming the default connection and one leaving it implicit read the same table, and
    // so do two spellings of one name (SQLite and MySQL on some systems fold case): compared
    // case-insensitively, which can only refuse more.
    let identity = |res: &Arc<dyn crate::resource::ErasedResource>| {
        res.store()
            .table_identity()
            .map(|table| crate::tenancy::same_table(&table, default_connection).to_lowercase())
    };

    // table -> (panel, resource, file column) of the first file field seen.
    let mut owners: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut problems = Vec::new();
    for rt in registry.iter() {
        for res in rt.resources() {
            let Some(table) = identity(res) else {
                continue;
            };
            if let Some(field) = res
                .fields()
                .iter()
                .find(|field| matches!(field.kind, FieldType::File(_)))
            {
                owners
                    .entry(table)
                    .or_insert_with(|| (rt.id().to_owned(), res.slug().to_owned(), field.name.clone()));
            }
        }
    }
    for rt in registry.iter() {
        for res in rt.resources() {
            let Some(table) = identity(res) else {
                continue;
            };
            if let Some((panel, slug, column)) = owners.get(&table)
                && panel != rt.id()
            {
                problems.push(format!(
                    "table `{table}` has the managed file column `{column}` in panel `{panel}` (resource \
                     `{slug}`), so panel `{}` can't have a resource over it (`{}`); a table with \
                     managed files belongs to one panel",
                    rt.id(),
                    res.slug()
                ));
            }
        }
    }
    problems
}

/// The panel's files at run time: the upload settings, each configured disk's fingerprint, the
/// ingress semaphores, and whether the stale check passed.
pub(crate) struct FilesRuntime {
    pub(crate) uploads: Uploads,
    /// The disk of fields without `.disk(..)`: `uploads.disk`, else laravel's default disk.
    pub(crate) default_disk: String,
    pub(crate) disks: BTreeMap<String, dest::DiskInfo>,
    /// `uploads.concurrent` permits for the whole process.
    pub(crate) ingress: Arc<Semaphore>,
    /// Each actor's own permits (`per_actor`, halved for non-humans), by `kind:id`.
    actors: crate::permits::ActorPermits,
    checked: AtomicBool,
    /// Every namespace the ledger has held keys under (the first segments of its
    /// rows' parents, lowercased), recorded by the stale check. A key under one stays managed after
    /// the namespace is renamed.
    namespaces: Mutex<Vec<String>>,
}

impl std::fmt::Debug for FilesRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilesRuntime")
            .field("default_disk", &self.default_disk)
            .field("disks", &self.disks)
            .finish_non_exhaustive()
    }
}

impl FilesRuntime {
    /// The runtime for `uploads` over `filesystems`, with local roots resolved against `base`.
    /// No disk is resolved, so storage fakes installed later still apply.
    pub(crate) fn new(uploads: Uploads, filesystems: &Filesystems, base: &Path) -> Self {
        let default_disk = uploads.disk.clone().unwrap_or_else(|| filesystems.default.clone());
        let permits = usize::try_from(uploads.concurrent).unwrap_or(1);
        Self {
            default_disk,
            disks: dest::disks(filesystems, base),
            ingress: Arc::new(Semaphore::new(permits)),
            actors: crate::permits::ActorPermits::default(),
            checked: AtomicBool::new(false),
            namespaces: Mutex::new(Vec::new()),
            uploads,
        }
    }

    /// Whether `key` is a managed key: under the namespace, or under any namespace the
    /// ledger has held keys under (a renamed one). Before the stale check has passed, every key
    /// counts as managed, so nothing is served or named as unmanaged on a guess.
    pub(crate) fn managed(&self, key: &str) -> bool {
        if under_namespace(key, &self.uploads.namespace) || !self.checked() {
            return true;
        }
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|namespace| under_namespace(key, namespace))
    }

    /// Records the namespaces of the ledger's parents (the stale check's read).
    pub(crate) fn remember_namespaces(&self, parents: &[String]) {
        let mut namespaces = self.namespaces.lock().unwrap_or_else(PoisonError::into_inner);
        for parent in parents {
            let Some(first) = parent.split('/').next().filter(|first| !first.is_empty()) else {
                continue;
            };
            let first = first.to_ascii_lowercase();
            if !namespaces.contains(&first) {
                namespaces.push(first);
            }
        }
    }

    /// The disk a file field writes to.
    pub(crate) fn disk_of<'a>(&'a self, def: &'a FileDef) -> &'a str {
        def.disk.as_deref().unwrap_or(&self.default_disk)
    }

    /// The fingerprint of disk `name`, when it is configured and can hold files.
    pub(crate) fn fingerprint_of(&self, name: &str) -> Option<&str> {
        self.disks.get(name).and_then(|disk| disk.fingerprint.as_deref())
    }

    /// The active `(disk, fingerprint)` pairs: the configured disks'.
    pub(crate) fn active_pairs(&self) -> Vec<(String, String)> {
        self.disks
            .iter()
            .filter_map(|(name, disk)| disk.fingerprint.clone().map(|print| (name.clone(), print)))
            .collect()
    }

    /// The per-actor semaphore of `key`, created on first use. Idle ones are dropped once the map
    /// grows past 1,024 entries.
    pub(crate) fn actor_permits(&self, key: &str, slots: u32) -> Arc<Semaphore> {
        self.actors.get(key, slots)
    }

    /// Whether the stale check passed in this process.
    pub(crate) fn checked(&self) -> bool {
        self.checked.load(Ordering::Acquire)
    }

    pub(crate) fn mark_checked(&self) {
        self.checked.store(true, Ordering::Release);
    }
}

/// The write value's token pattern: `upl_` and 43 base64url characters.
pub(crate) const TOKEN_PATTERN: &str = "^upl_[A-Za-z0-9_-]{43}$";

/// laravel's own temporary-file prefix (`storage/local.rs`), never a key segment.
const LARAVEL_TEMP_PREFIX: &str = ".laravel-storage-";

/// Whether `token` has the token's shape.
pub(crate) fn token_shaped(token: &str) -> bool {
    token.len() == 47
        && token.starts_with("upl_")
        && token[4..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether a key segment is acceptable: non-empty, not `.` or `..`, no backslash, no control
/// character, not laravel's temporary-file prefix.
fn segment_ok(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.starts_with(LARAVEL_TEMP_PREFIX)
        && !segment.chars().any(|c| c == '\\' || c.is_ascii_control())
}

/// Whether `key` is canonical: relative, no empty, `.` or `..` segment, no backslash, no
/// leading `/`, no control character (U+0000–U+001F, U+007F), and no segment starting with
/// `.laravel-storage-`. backroom refuses other keys instead of normalizing them.
pub fn is_canonical(key: &str) -> bool {
    !key.is_empty() && !key.starts_with('/') && key.split('/').all(segment_ok)
}

/// Whether `key` is under the managed `namespace`: its first segment, compared
/// ASCII-case-insensitively.
pub fn under_namespace(key: &str, namespace: &str) -> bool {
    key.split('/')
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case(namespace))
}

/// Why `directory` can't be a file field's directory, if it can't.
pub(crate) fn directory_problem(directory: &str) -> Option<String> {
    if directory.is_empty() {
        return None;
    }
    if directory.starts_with('/') || !directory.split('/').all(segment_ok) {
        return Some(format!(
            "the directory `{}` must be relative, with no empty, `.` or `..` segment, backslash, control \
             character or `.laravel-storage-` prefix",
            directory.escape_default()
        ));
    }
    None
}

/// The key's parent as the ledger records it: `<namespace>` or `<namespace>/<directory>`.
pub(crate) fn parent_of(namespace: &str, directory: &str) -> String {
    if directory.is_empty() {
        namespace.to_owned()
    } else {
        format!("{namespace}/{directory}")
    }
}

/// The key's parent (everything before the last `/`), if it has one.
pub(crate) fn key_parent(key: &str) -> Option<&str> {
    key.rsplit_once('/').map(|(parent, _)| parent)
}

/// The `422` for a file field's value that isn't `{ upload }` or `null`.
pub(crate) const SHAPE_MESSAGE: &str = "Upload the file first (POST /uploads) and send { \"upload\": token }, or null.";

/// The shape check of a file field's non-null write value: only
/// `{ "upload": "upl_…" }`. A read value sent back unchanged is refused too. The locked write
/// ("consume upload tokens", [`write::consume`]) then consumes the token inside the attempt.
pub(crate) fn check_value(value: &serde_json::Value) -> Result<(), crate::i18n::Text> {
    let token = value
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("upload"))
        .and_then(serde_json::Value::as_str);
    match token {
        Some(token) if token_shaped(token) => Ok(()),
        _ => Err(SHAPE_MESSAGE.into()),
    }
}

/// A file value's `version`: the first 16 hex characters of `sha256(disk + "\n" + key)`.
/// It is never the key, and it changes when the file does.
pub fn version(disk: &str, key: &str) -> String {
    let digest = Sha256::digest(format!("{disk}\n{key}").as_bytes());
    hex::encode(digest)[..16].to_owned()
}

/// The ledger's `object_hash`: SHA-256 hex of `disk + "\n" + destination + "\n" + key`.
pub(crate) fn object_hash(disk: &str, destination: &str, key: &str) -> String {
    hex::encode(Sha256::digest(format!("{disk}\n{destination}\n{key}").as_bytes()))
}

/// The test points of uploads, sweeps and serves (`backroom::testing::FilePoint`); no-ops
/// without the `testing` feature.
pub(crate) mod hooks {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;

    /// A test's work at a point.
    pub(crate) type Work = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

    /// A point (mirrors `testing::FilePoint`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Point {
        AfterReserve,
        DuringWrite,
        AfterBytes,
        BeforePublish,
        AfterClaim,
        AfterLocate,
    }

    #[cfg(feature = "testing")]
    const fn public(point: Point) -> crate::testing::FilePoint {
        use crate::testing::FilePoint;
        match point {
            Point::AfterReserve => FilePoint::AfterReserve,
            Point::DuringWrite => FilePoint::DuringWrite,
            Point::AfterBytes => FilePoint::AfterBytes,
            Point::BeforePublish => FilePoint::BeforePublish,
            Point::AfterClaim => FilePoint::AfterClaim,
            Point::AfterLocate => FilePoint::AfterLocate,
        }
    }

    /// The work a test set for `point`, taken once.
    #[cfg(feature = "testing")]
    pub(crate) fn work(point: Point) -> Option<Work> {
        crate::testing::file_point_work(public(point))
    }

    /// The work a test set for `point` (none without the `testing` feature).
    #[cfg(not(feature = "testing"))]
    pub(crate) const fn work(_: Point) -> Option<Work> {
        None
    }

    /// Runs the work a test set for `point`, if any.
    pub(crate) async fn point(point: Point) {
        if let Some(work) = work(point) {
            work().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_keys_refuse_every_odd_form() {
        assert!(is_canonical("backroom/products/abc.png"));
        assert!(is_canonical("legacy.png"));
        for key in [
            "",
            "/backroom/a.png",
            "backroom//a.png",
            "backroom/./a.png",
            "backroom/../a.png",
            "backroom\\a.png",
            "backroom/a\u{7}.png",
            "backroom/a\u{7f}.png",
            "backroom/.laravel-storage-123",
            "backroom/",
        ] {
            assert!(!is_canonical(key), "{key:?}");
        }
    }

    #[test]
    fn the_namespace_matches_its_first_segment_in_any_case() {
        assert!(under_namespace("backroom/a.png", "backroom"));
        assert!(under_namespace("BackRoom/a.png", "backroom"));
        assert!(!under_namespace("backroomx/a.png", "backroom"));
        assert!(!under_namespace("other/backroom/a.png", "backroom"));
    }

    #[test]
    fn versions_are_sixteen_hex_characters_and_never_the_key() {
        let version = version("public", "backroom/a.png");
        assert_eq!(version.len(), 16);
        assert!(version.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(version, super::version("local", "backroom/a.png"));
    }

    #[test]
    fn tokens_have_one_shape() {
        let token = format!("upl_{}", "A".repeat(43));
        assert!(token_shaped(&token));
        assert!(!token_shaped(&format!("upl_{}", "A".repeat(42))));
        assert!(!token_shaped(&format!("upx_{}", "A".repeat(43))));
        assert!(!token_shaped(&format!("upl_{}+", "A".repeat(42))));
    }
}
