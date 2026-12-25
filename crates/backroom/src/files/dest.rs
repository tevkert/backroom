//! Destinations: each configured disk's backend fingerprint, computed from
//! `config.filesystems` at boot without resolving a disk (so `storage::fake` still works), the
//! boot rules of file fields, and the stale-destination and
//! renamed-prefix check.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use laravel::config::filesystems::{DiskConfig, Filesystems};
use laravel::db::{self, col};
use sha2::{Digest, Sha256};

use super::ledger::{self, status};
use super::{FileDef, FilesRuntime};
use crate::PanelRuntime;
use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType};

/// What a configured disk is, as far as file fields care.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// A local disk: its resolved root, whether laravel serves it publicly, and whether it has a
    /// mount.
    Local {
        /// `app.base_path.join(root)`, resolved.
        root: PathBuf,
        /// `public: true`.
        public: bool,
        /// A mount is configured.
        mount: bool,
    },
    /// An S3 disk.
    S3 {
        /// The bucket is empty.
        no_bucket: bool,
        /// `public_url` is set.
        public_url: bool,
    },
    /// A Laravel Cloud disk.
    Cloud {
        /// The bucket is empty.
        no_bucket: bool,
        /// `public_url` is set.
        public_url: bool,
    },
    /// A read-through disk (never a file field's).
    ReadThrough,
}

/// One configured disk: what it is and its fingerprint (`None` for kinds that can't hold files).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiskInfo {
    pub(crate) backend: Backend,
    pub(crate) fingerprint: Option<String>,
}

/// The first 32 hex characters of `sha256(input)`.
pub fn fingerprint(input: &str) -> String {
    let digest = hex::encode(Sha256::digest(input.as_bytes()));
    digest[..32].to_owned()
}

/// A local root, resolved: `base.join(root)`, with its deepest existing ancestor
/// canonicalized (symlinks resolved) and the rest normalized lexically. The directory doesn't
/// have to exist.
pub(crate) fn resolve_root(base: &Path, root: &Path) -> PathBuf {
    let joined = base.join(root);
    for ancestor in joined.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let Ok(canonical) = ancestor.canonicalize() else {
            continue;
        };
        let rest = joined.strip_prefix(ancestor).unwrap_or(Path::new(""));
        return normalize(canonical, rest);
    }
    normalize(PathBuf::new(), &joined)
}

/// `start` with `rest`'s components applied lexically (`.` skipped, `..` pops).
fn normalize(mut start: PathBuf, rest: &Path) -> PathBuf {
    for component in rest.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                start.pop();
            }
            other => start.push(other.as_os_str()),
        }
    }
    start
}

/// Whether two resolved roots equal, contain or sit inside each other, compared
/// ASCII-case-insensitively, component by component.
pub(crate) fn overlap(a: &Path, b: &Path) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Every configured disk, with its fingerprint.
pub(crate) fn disks(filesystems: &Filesystems, base: &Path) -> BTreeMap<String, DiskInfo> {
    filesystems
        .disks
        .iter()
        .map(|(name, config)| (name.clone(), info(config, base)))
        .collect()
}

fn info(config: &DiskConfig, base: &Path) -> DiskInfo {
    match config {
        DiskConfig::Local(local) => {
            let root = resolve_root(base, &local.root);
            let fingerprint = fingerprint(&format!("local\n{}", root.to_string_lossy()));
            DiskInfo {
                backend: Backend::Local {
                    root,
                    public: local.public,
                    mount: local.mount.is_some(),
                },
                fingerprint: Some(fingerprint),
            }
        }
        DiskConfig::S3(s3) => {
            let endpoint = s3.endpoint.clone().unwrap_or_else(|| format!("aws:{}", s3.region));
            DiskInfo {
                backend: Backend::S3 {
                    no_bucket: s3.bucket.is_empty(),
                    public_url: s3.public_url.is_some(),
                },
                fingerprint: (!s3.bucket.is_empty()).then(|| fingerprint(&format!("s3\n{endpoint}\n{}", s3.bucket))),
            }
        }
        DiskConfig::LaravelCloud(cloud) => DiskInfo {
            backend: Backend::Cloud {
                no_bucket: cloud.bucket.is_empty(),
                public_url: cloud.public_url.is_some(),
            },
            fingerprint: (!cloud.bucket.is_empty())
                .then(|| fingerprint(&format!("cloud\n{}\n{}", cloud.endpoint, cloud.bucket))),
        },
        DiskConfig::ReadThrough(_) => DiskInfo {
            backend: Backend::ReadThrough,
            fingerprint: None,
        },
    }
}

/// Whether backroom was built with its `s3` feature (laravel's S3 disks).
const S3_FEATURE: bool = cfg!(feature = "s3");

// --- Boot rules ------------------------------------------------------------------------

/// Why the panel's upload settings can't boot, if they can't: their
/// ranges, and `private_remote(..)` naming a disk that isn't a configured S3 or Cloud disk.
fn settings_problem(files: &FilesRuntime) -> Option<String> {
    if let Some(problem) = files.uploads.problem() {
        return Some(problem);
    }
    for name in &files.uploads.private_remote {
        match files.disks.get(name).map(|disk| &disk.backend) {
            Some(Backend::S3 { .. } | Backend::Cloud { .. }) => {}
            Some(_) => {
                return Some(format!(
                    "uploads: `private_remote(\"{name}\")` names a disk that isn't an S3 or Laravel Cloud disk"
                ));
            }
            None => {
                return Some(format!(
                    "uploads: `private_remote(\"{name}\")` names a disk that `config.filesystems` doesn't define"
                ));
            }
        }
    }
    None
}

/// The file boot checks: each file field that breaks a file rule (record widgets and widget
/// `reads(..)` are checked with the widgets), each action whose upload inputs break an upload rule,
/// and an artifact disk that can't hold artifacts privately (checked when the panel has a file
/// field or an upload input, or names `artifact_disk`). Invalid upload settings are reported alone, since the rest reads them.
pub(crate) fn check(rt: &PanelRuntime) -> Vec<String> {
    let files = rt.files();
    let any_file = rt.resources().iter().any(|res| {
        res.fields()
            .iter()
            .any(|field| matches!(field.kind, FieldType::File(_)))
    });
    if let Some(problem) = settings_problem(files) {
        return vec![problem];
    }
    let mut problems = Vec::new();
    let mut any_upload = false;
    for res in rt.resources().iter().chain(rt.page_owners()) {
        for action in res.actions() {
            any_upload |= !action.upload_inputs().is_empty();
            if let Some(problem) = action_problem(files, action.as_ref()) {
                problems.push(format!(
                    "resource `{}`: action `{}`: {problem}",
                    res.slug(),
                    action.name()
                ));
            }
        }
    }
    // A disk's own problem (its root, origin or privacy) is reported at the first place that uses
    // it, not again for each field on that disk.
    let mut disk_problems: Vec<String> = Vec::new();
    let mut first_use = |problem: &str, def: &FileDef| {
        if destination_problem(files, def).as_deref() != Some(problem) {
            return true;
        }
        if disk_problems.iter().any(|reported| reported == problem) {
            return false;
        }
        disk_problems.push(problem.to_owned());
        true
    };
    if any_file || any_upload || files.uploads.artifact_disk.is_some() {
        let def = files.uploads.artifact_def();
        if let Some(problem) = artifact_problem(files, &def)
            && first_use(&problem, &def)
        {
            problems.push(format!("uploads: artifacts: {problem}"));
        }
    }
    if !any_file {
        return problems;
    }
    for res in rt.resources() {
        for field in res.fields() {
            let FieldType::File(def) = &field.kind else {
                continue;
            };
            if let Some(problem) = field_problem(files, res.as_ref(), field, def)
                && first_use(&problem, def)
            {
                problems.push(format!(
                    "resource `{}`: file field `{}`: {problem}",
                    res.slug(),
                    field.name
                ));
            }
        }
    }
    problems
}

/// Why artifacts can't be stored with `def` (the artifact disk under
/// `<namespace>/artifacts`), if they can't: its disk must be a private destination.
pub(crate) fn artifact_problem(files: &FilesRuntime, def: &FileDef) -> Option<String> {
    destination_problem(files, def)
}

/// Why `action`'s upload inputs can't boot, if they can't.
fn action_problem(files: &FilesRuntime, action: &dyn crate::action::ErasedAction) -> Option<String> {
    use super::action_upload::{plain_name, raw_shape, target_of};
    let uploads = action.upload_inputs();
    let schema = action.input_schema().ok();
    let properties = schema
        .and_then(|schema| schema.get("properties"))
        .and_then(serde_json::Value::as_object);
    // Every `Upload` property is declared (an undeclared one keeps its raw marker).
    if let Some((name, _)) = properties
        .into_iter()
        .flatten()
        .find(|(_, property)| raw_shape(property).is_some())
    {
        return Some(format!(
            "the input `{name}` is an `Upload`; declare it with `uploads({name} = ActionUpload::new(..))`"
        ));
    }
    // Review nit: any action's body may stage an artifact, whose ledger target must fit too.
    if super::action_upload::artifact_target(action.name()).len() > 128 {
        return Some(format!(
            "`@{}#artifact` (its artifacts' target) is longer than 128 characters; shorten the action name",
            action.name()
        ));
    }
    if uploads.is_empty() {
        return None;
    }
    if action.reveals() {
        return Some("an action that reveals a secret can't take upload inputs".to_owned());
    }
    // The kernel's `@import_check` uploads as `@import_check.file`.
    if !plain_name(action.name()) && action.import_stage().is_none() {
        return Some("an action with upload inputs needs a name of [a-z0-9_-]".to_owned());
    }
    for (index, (name, spec)) in uploads.iter().enumerate() {
        if uploads[..index].iter().any(|(other, _)| other == name) {
            return Some(format!("`uploads` names the input `{name}` twice"));
        }
        let property = properties.and_then(|properties| properties.get(*name));
        let Some(property) = property.filter(|property| super::action_upload::is_upload_property(property)) else {
            return Some(format!(
                "`uploads` names `{name}`, which isn't an `Upload`, `Option<Upload>`, `Vec<Upload>` or \
                 `Option<Vec<Upload>>` input"
            ));
        };
        if !plain_name(name) {
            return Some(format!("the upload input `{name}` needs a name of [a-z0-9_-]"));
        }
        if target_of(action.name(), name).len() > 128 {
            return Some(format!(
                "`@{}.{name}` is longer than 128 characters; shorten the action or input name",
                action.name()
            ));
        }
        let multiple = property.pointer("/items/x-admin/file/multiple") == Some(&serde_json::Value::Bool(true));
        let nullable = property
            .get("type")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "null"));
        let shape = if multiple {
            super::action_upload::Shape::List { nullable }
        } else {
            super::action_upload::Shape::Single { nullable }
        };
        let problem = spec.problem(shape).or_else(|| {
            let parent = super::parent_of(&files.uploads.namespace, &spec.def().directory);
            if parent.chars().count() > 255 {
                return Some(format!(
                    "`<namespace>/<directory>` is {} characters; the ledger's `parent` holds at most 255",
                    parent.chars().count()
                ));
            }
            destination_problem(files, spec.def())
        });
        if let Some(problem) = problem {
            return Some(format!("upload input `{name}`: {problem}"));
        }
    }
    None
}

/// Why one file field can't boot, if it can't.
fn field_problem(files: &FilesRuntime, res: &dyn ErasedResource, field: &FieldDef, def: &FileDef) -> Option<String> {
    if let Some(problem) = def.problem() {
        return Some(problem);
    }
    if let Some(problem) = shape_problem(res, field) {
        return Some(problem);
    }
    let parent = super::parent_of(&files.uploads.namespace, &def.directory);
    if parent.chars().count() > 255 {
        return Some(format!(
            "`<namespace>/<directory>` is {} characters; the ledger's `parent` holds at most 255",
            parent.chars().count()
        ));
    }
    destination_problem(files, def)
}

/// What a file field can't be or carry.
fn shape_problem(res: &dyn ErasedResource, field: &FieldDef) -> Option<String> {
    let name = field.name.as_str();
    if field.sortable || field.filterable || field.searchable {
        return Some("a file field can't be sortable, filterable or searchable".to_owned());
    }
    if !field.rules.is_empty() {
        return Some("a file field takes no rules besides `required`".to_owned());
    }
    if field.computed || field.relation_derived.is_some() {
        return Some("a file field must be a column of the resource's model".to_owned());
    }
    // Token consumption and file bookkeeping run only inside the locked attempt.
    if res.atomic_store().is_none() {
        return Some(
            "its resource has no AtomicStore (a ModelStore on the default connection, or \
             Resource::atomic_store()); file fields are written only in the locked write"
                .to_owned(),
        );
    }
    if res.title_field() == Some(name) {
        return Some("a file field can't be the resource's title column; pick a text column".to_owned());
    }
    if res.subtitle_field() == Some(name) {
        return Some("a file field can't be the resource's subtitle column".to_owned());
    }
    if res.field_links().iter().any(|link| link.field() == name) {
        return Some("a file field can't carry a field link".to_owned());
    }
    if let Some(link) = res
        .field_links()
        .iter()
        .find(|link| link.columns().iter().any(|column| column == name))
    {
        return Some(format!(
            "the field link of `{}` reads it; a link never receives a storage key",
            link.field()
        ));
    }
    // Nor a record link's.
    if let Some(link) = res
        .record_links()
        .iter()
        .find(|link| link.columns().iter().any(|column| column == name))
    {
        return Some(format!(
            "the record link `{}` reads it; a link never receives a storage key",
            link.name()
        ));
    }
    if let Some(computed) = res
        .fields()
        .iter()
        .find(|other| other.computed && other.read_gates.iter().any(|gate| gate.column == name))
    {
        return Some(format!(
            "the computed field `{}` reads it; a computed field never receives a storage key",
            computed.name
        ));
    }
    None
}

/// The field's disk, its public origin or privacy, and overlapping roots.
fn destination_problem(files: &FilesRuntime, def: &FileDef) -> Option<String> {
    let name = files.disk_of(def);
    let Some(disk) = files.disks.get(name) else {
        return Some(format!("its disk `{name}` isn't defined in `config.filesystems`"));
    };
    match &disk.backend {
        Backend::ReadThrough => {
            return Some(format!(
                "its disk `{name}` is a read-through disk; pick the disk it writes to"
            ));
        }
        Backend::S3 { no_bucket: true, .. } | Backend::Cloud { no_bucket: true, .. } => {
            return Some(format!("its disk `{name}` has an empty bucket"));
        }
        Backend::S3 { .. } if !S3_FEATURE => {
            return Some(format!(
                "its disk `{name}` is an S3 disk; enable backroom's `s3` feature (it forwards laravel's)"
            ));
        }
        _ => {}
    }
    if def.public {
        let origin = match &disk.backend {
            Backend::Local { public, mount, .. } => *public && *mount,
            Backend::S3 { public_url, .. } | Backend::Cloud { public_url, .. } => *public_url,
            _ => false,
        };
        if !origin {
            return Some(format!(
                "`.public()` needs a disk with a public origin, and `{name}` has none (a local disk needs a mount \
                 and `public: true`; an S3 or Cloud disk needs `public_url`)"
            ));
        }
    } else if let Some(problem) = gated_problem(files, name, &disk.backend) {
        return Some(problem);
    }
    if let Backend::Local { root, .. } = &disk.backend {
        for (other, info) in &files.disks {
            if other == name {
                continue;
            }
            if let Backend::Local { root: other_root, .. } = &info.backend
                && overlap(root, other_root)
            {
                return Some(format!(
                    "the local disk `{other}` overlaps the root of its disk `{name}` (roots are compared \
                     ignoring ASCII case); give each disk its own root"
                ));
            }
        }
    }
    None
}

/// A gated field's disk must be a private destination.
fn gated_problem(files: &FilesRuntime, name: &str, backend: &Backend) -> Option<String> {
    match backend {
        Backend::Local { root, public, .. } => {
            if *public {
                return Some(format!(
                    "its disk `{name}` is `public: true`; a field without `.public()` needs a private disk"
                ));
            }
            for (other, info) in &files.disks {
                if let Backend::Local {
                    root: other_root,
                    public: true,
                    ..
                } = &info.backend
                    && overlap(root, other_root)
                {
                    return Some(format!(
                        "its disk `{name}` shares its root with the public disk `{other}`; a field without \
                         `.public()` needs a private destination"
                    ));
                }
            }
            None
        }
        Backend::S3 { public_url, .. } | Backend::Cloud { public_url, .. } => {
            if !files.uploads.private_remote.iter().any(|declared| declared == name) {
                return Some(format!(
                    "its disk `{name}` is a remote disk backroom can't prove private; declare it with \
                     `uploads(|u| u.private_remote(\"{name}\"))` once its bucket isn't publicly readable"
                ));
            }
            if *public_url {
                return Some(format!(
                    "its disk `{name}` is declared `private_remote` but has a `public_url`"
                ));
            }
            None
        }
        _ => None,
    }
}

// --- Stale destinations and renamed prefixes ----------------------------------

/// What the stale check found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stale {
    /// `(disk, destination, status, count)` of live rows on a pair no configured disk matches.
    pub(crate) pairs: Vec<(String, String, String, i64)>,
    /// `(resource, field, old parent, count)` of live rows under a renamed prefix.
    pub(crate) prefixes: Vec<(String, String, String, i64)>,
    /// Every parent the ledger's rows hold, whatever their status.
    pub(crate) parents: Vec<String>,
}

impl Stale {
    pub(crate) fn is_empty(&self) -> bool {
        self.pairs.is_empty() && self.prefixes.is_empty()
    }

    /// One line per stale pair and old prefix, with their counts.
    pub(crate) fn lines(&self) -> Vec<String> {
        let mut pairs: BTreeMap<(&str, &str), Vec<(i64, &str)>> = BTreeMap::new();
        for (disk, destination, status, count) in &self.pairs {
            pairs.entry((disk, destination)).or_default().push((*count, status));
        }
        let mut lines: Vec<String> = pairs
            .into_iter()
            .map(|((disk, destination), mut counts)| {
                counts.sort_by(|a, b| a.1.cmp(b.1));
                let mut line = format!("disk `{disk}` was bound to fingerprint {destination}; ");
                let parts: Vec<String> = counts
                    .iter()
                    .map(|(count, status)| format!("{count} {status}"))
                    .collect();
                let _ = write!(line, "{} files point there", parts.join(", "));
                line
            })
            .collect();
        for (resource, field, parent, count) in &self.prefixes {
            // An action's input files and artifacts count too.
            let what = match field.strip_prefix('@') {
                Some(target) if target.ends_with("#artifact") => {
                    format!("artifacts of `{resource}@{}`", target.trim_end_matches("#artifact"))
                }
                Some(target) => format!("upload input `{resource}@{target}`"),
                None => format!("file field `{resource}.{field}`"),
            };
            lines.push(format!(
                "{what} has {count} live files under the old prefix `{parent}/`"
            ));
        }
        lines
    }
}

/// The live statuses: `writing`, `ready`, `attached`.
pub(crate) const LIVE: [&str; 3] = [status::WRITING, status::READY, status::ATTACHED];

/// The file fields' current parents, `(resource, field) → parent`, with each action's
/// upload inputs (`@action.input`), of resources and pages. Artifacts have one parent for every
/// action ([`artifact_parent`]).
pub(crate) fn current_parents(rt: &PanelRuntime) -> BTreeMap<(String, String), String> {
    let files = rt.files();
    let mut parents = BTreeMap::new();
    for res in rt.resources() {
        for field in res.fields() {
            if let FieldType::File(def) = &field.kind {
                parents.insert(
                    (res.slug().to_owned(), field.name.clone()),
                    super::parent_of(&files.uploads.namespace, &def.directory),
                );
            }
        }
    }
    for res in rt.resources().iter().chain(rt.page_owners()) {
        for action in res.actions() {
            for (input, spec) in action.upload_inputs() {
                parents.insert(
                    (
                        res.slug().to_owned(),
                        super::action_upload::target_of(action.name(), input),
                    ),
                    super::parent_of(&files.uploads.namespace, &spec.def().directory),
                );
            }
        }
    }
    parents
}

/// The one current parent of every artifact, `<namespace>/artifacts`.
pub(crate) fn artifact_parent(rt: &PanelRuntime) -> String {
    let files = rt.files();
    super::parent_of(&files.uploads.namespace, &files.uploads.artifact_def().directory)
}

/// Counts the live rows on stale pairs and under renamed prefixes: two grouped queries. `None`
/// when the ledger table doesn't exist yet (no rows can be stale).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn find_stale(rt: &PanelRuntime) -> BackroomResult<Option<Stale>> {
    let connection = db::default_connection().map_err(BackroomError::from_laravel)?;
    if !connection
        .schema()
        .has_table(ledger::TABLE)
        .await
        .map_err(BackroomError::from_laravel)?
    {
        return Ok(None);
    }
    let active = rt.files().active_pairs();
    let by_pair: Vec<(String, String, String, i64)> = db::table(ledger::TABLE)
        .select([col("disk"), col("destination"), col("status")])
        .add_select([col("id").count()])
        .filter(col("panel").eq(rt.id().to_owned()) & col("status").is_in(LIVE))
        .group_by([col("disk"), col("destination"), col("status")])
        .get()
        .await?;
    let pairs = by_pair
        .into_iter()
        .filter(|(disk, destination, _, _)| !active.iter().any(|(d, f)| d == disk && f == destination))
        .collect();
    let parents = current_parents(rt);
    let artifacts = artifact_parent(rt);
    let by_parent: Vec<(String, String, String, String, i64)> = db::table(ledger::TABLE)
        .select([col("resource"), col("target"), col("purpose"), col("parent")])
        .add_select([col("id").count()])
        .filter(col("panel").eq(rt.id().to_owned()) & col("status").is_in(LIVE))
        .group_by([col("resource"), col("target"), col("purpose"), col("parent")])
        .get()
        .await?;
    // Pending inputs and live artifacts (`attached`) count like field files.
    let prefixes = by_parent
        .into_iter()
        .filter(|(resource, target, purpose, parent, _)| {
            if purpose == ledger::purpose::ARTIFACT {
                return *parent != artifacts;
            }
            parents
                .get(&(resource.clone(), target.clone()))
                .is_some_and(|current| current != parent)
        })
        .map(|(resource, target, _, parent, count)| (resource, target, parent, count))
        .collect();
    // The parents of every row, so a renamed namespace's keys stay managed;
    // Every panel's, app-wide.
    let parents: Vec<(String, i64)> = db::table(ledger::TABLE)
        .select([col("parent")])
        .add_select([col("id").count()])
        .group_by([col("parent")])
        .get()
        .await?;
    let parents = parents.into_iter().map(|(parent, _)| parent).collect();
    Ok(Some(Stale {
        pairs,
        prefixes,
        parents,
    }))
}

/// Boot's stale check: fails when live rows sit on a stale pair or under a renamed
/// prefix, unless `allow_stale_destinations()`, which logs them instead. A database that can't be
/// read leaves the check to the first upload, consumption, serve or sweep ([`ready`]).
///
/// # Errors
///
/// `Config` naming each stale pair and old prefix with its counts.
pub(crate) async fn check_destinations(rt: &PanelRuntime) -> BackroomResult<()> {
    match find_stale(rt).await {
        Ok(found) => settle(rt, found.unwrap_or_default()),
        Err(error) => {
            tracing::warn!(error = %error, "backroom: the upload ledger couldn't be read at boot; files wait for it");
            Ok(())
        }
    }
}

/// Records a completed stale check: a failure without the override, a warning with it.
fn settle(rt: &PanelRuntime, stale: Stale) -> BackroomResult<()> {
    if !stale.is_empty() {
        if !rt.files().uploads.allow_stale {
            return Err(BackroomError::Config(format!(
                "stale file destinations: {}. Restore the old disk configuration, or set \
                 `uploads(|u| u.allow_stale_destinations())` to leave those files untouched (they are then \
                 never consumed, swept or served)",
                stale.lines().join("; ")
            )));
        }
        for line in stale.lines() {
            tracing::warn!("backroom: {line} (left untouched: allow_stale_destinations)");
        }
    }
    rt.files().remember_namespaces(&stale.parents);
    rt.files().mark_checked();
    Ok(())
}

/// `Ok` once the stale check has passed in this process; otherwise it runs now (a database that
/// was unreadable at boot). Uploads, consumption, serving and the sweeper call it first.
///
/// # Errors
///
/// `503 unavailable` while the ledger can't be read or holds stale rows without the override.
pub(crate) async fn ready(rt: &PanelRuntime) -> BackroomResult<()> {
    if rt.files().checked() {
        return Ok(());
    }
    let unavailable = || BackroomError::Unavailable(msg!("error.files_not_ready"));
    let found = find_stale(rt).await.map_err(|_| unavailable())?;
    settle(rt, found.unwrap_or_default()).map_err(|error| {
        tracing::error!(error = %error, "backroom: files are unavailable");
        unavailable()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_resolve_through_the_deepest_existing_ancestor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = dir.path();
        let resolved = resolve_root(base, Path::new("storage/./app/../app/private"));
        let canonical = base.canonicalize().expect("canonical");
        assert_eq!(resolved, canonical.join("storage/app/private"));
    }

    #[test]
    fn roots_overlap_ignoring_ascii_case() {
        assert!(overlap(Path::new("/srv/Storage/app"), Path::new("/srv/storage/app")));
        assert!(overlap(Path::new("/srv/storage"), Path::new("/srv/storage/app/public")));
        assert!(!overlap(
            Path::new("/srv/storage/app/private"),
            Path::new("/srv/storage/app/public")
        ));
        assert!(!overlap(
            Path::new("/srv/storage/app"),
            Path::new("/srv/storage/application")
        ));
    }

    #[test]
    fn fingerprints_are_32_hex_characters() {
        let print = fingerprint("local\n/srv/storage");
        assert_eq!(print.len(), 32);
        assert_ne!(print, fingerprint("local\n/srv/storage2"));
    }
}
