//! Bundled agent skills shipped with the `backroom` crate and synced into an application via
//! `cargo run -- backroom:skills`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The crate version stamped into synced Markdown skill files.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Absolute path to the installed `backroom` crate's version-matched `docs/` directory.
pub fn docs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs")
}

/// A bundled file synced under `.agents/skills/`.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct BundledSkillFile {
    /// Path relative to the target skills directory (e.g. `using-backroom/SKILL.md`).
    pub relative_path: &'static str,
    /// Raw bundled file contents before any version stamp is inserted.
    pub contents: &'static str,
    /// Whether the written file should be marked executable (`0o755` on Unix).
    pub executable: bool,
    /// Whether to insert the `<!-- backroom-skill-version: ... -->` comment after frontmatter.
    pub stamp_version: bool,
}

impl BundledSkillFile {
    /// A file at `relative_path` with `contents`, for [`render`]: `executable` marks it `0o755`,
    /// and `stamp_version` inserts the version comment after its frontmatter.
    #[must_use]
    pub const fn new(
        relative_path: &'static str,
        contents: &'static str,
        executable: bool,
        stamp_version: bool,
    ) -> Self {
        Self {
            relative_path,
            contents,
            executable,
            stamp_version,
        }
    }
}

const FILES: &[BundledSkillFile] = &[
    BundledSkillFile {
        relative_path: "using-backroom/SKILL.md",
        contents: include_str!("../skills/using-backroom/SKILL.md"),
        executable: false,
        stamp_version: true,
    },
    BundledSkillFile {
        relative_path: "using-backroom/scripts/docs-path.sh",
        contents: include_str!("../skills/using-backroom/scripts/docs-path.sh"),
        executable: true,
        stamp_version: false,
    },
    BundledSkillFile {
        relative_path: "upgrading-backroom/SKILL.md",
        contents: include_str!("../skills/upgrading-backroom/SKILL.md"),
        executable: false,
        stamp_version: true,
    },
];

/// Outcome of syncing or checking bundled skills in a target directory.
#[derive(Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SyncReport {
    /// Files newly created during sync.
    pub created: Vec<PathBuf>,
    /// Existing files overwritten because their content or mode drifted.
    pub updated: Vec<PathBuf>,
    /// Files already matching the installed crate's bundled skills.
    pub unchanged: Vec<PathBuf>,
    /// Missing or drifted files reported when running in check-only mode.
    pub stale: Vec<PathBuf>,
}

impl SyncReport {
    /// Returns `true` when check-only mode found no missing or drifted files.
    pub fn is_in_sync(&self) -> bool {
        self.stale.is_empty()
    }
}

/// Render a bundled file's expected contents (stamping `<!-- backroom-skill-version: ... -->`
/// after YAML frontmatter for Markdown skill files, tolerating both LF and CRLF line endings).
pub fn render(file: &BundledSkillFile) -> String {
    render_with_version(file.contents, file.stamp_version, VERSION)
}

fn render_with_version(raw: &str, stamp_version: bool, version: &str) -> String {
    if !stamp_version {
        return raw.to_owned();
    }
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let stamp = format!(
        "<!-- backroom-skill-version: {version} (managed by backroom:skills; edits overwritten on sync) -->{eol}"
    );
    let open = format!("---{eol}");
    let close = format!("{eol}---{eol}");
    if let Some(rest) = raw.strip_prefix(&open)
        && let Some(end) = rest.find(&close)
    {
        let split = open.len() + end + close.len();
        let mut out = String::with_capacity(raw.len() + stamp.len());
        out.push_str(&raw[..split]);
        out.push_str(&stamp);
        out.push_str(&raw[split..]);
        return out;
    }
    format!("{stamp}{raw}")
}

/// Write bundled skills into `target_dir` (e.g. `<app>/.agents/skills`), or check whether the
/// directory already matches without writing when `check_only` is true.
pub fn sync(target_dir: &Path, check_only: bool) -> io::Result<SyncReport> {
    let files: Vec<_> = FILES
        .iter()
        .map(|file| {
            (
                file.relative_path.to_owned(),
                render(file).into_bytes(),
                file.executable,
            )
        })
        .collect();
    sync_files(target_dir, &files, check_only)
}

/// Write each `(relative path, expected bytes, executable)` into `target_dir`, or check it
/// without writing when `check_only` is true: the machinery behind [`sync`], shared with the
/// extension kit's copy that `backroom:extension` keeps.
pub(crate) fn sync_files(
    target_dir: &Path,
    files: &[(String, Vec<u8>, bool)],
    check_only: bool,
) -> io::Result<SyncReport> {
    let mut report = SyncReport::default();

    for (relative_path, expected, executable) in files {
        let (relative_path, executable) = (relative_path.as_str(), *executable);
        let dest = target_dir.join(relative_path);
        let existing = match fs::read(&dest) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => {
                return Err(io::Error::new(
                    err.kind(),
                    format!("reading `{}`: {err}", dest.display()),
                ));
            }
        };
        let mode_ok = existing.is_some() && has_expected_mode(&dest, executable)?;

        if existing.as_deref() == Some(expected.as_slice()) && mode_ok {
            report.unchanged.push(dest);
            continue;
        }

        if check_only {
            report.stale.push(dest);
            continue;
        }

        let parent = dest.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid destination path `{}`", dest.display()),
            )
        })?;
        fs::create_dir_all(parent)?;
        write_atomic(parent, &dest, expected, executable)?;

        if existing.is_some() {
            report.updated.push(dest);
        } else {
            report.created.push(dest);
        }
    }

    Ok(report)
}

/// Write via a sibling temp file + atomic rename so partial writes never truncate a skill and
/// symlinks at `dest` are replaced rather than followed.
fn write_atomic(parent: &Path, dest: &Path, bytes: &[u8], executable: bool) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    apply_mode(tmp.path(), executable)?;
    tmp.persist(dest)
        .map_err(|err| io::Error::new(err.error.kind(), format!("writing `{}`: {}", dest.display(), err.error)))?;
    Ok(())
}

#[cfg(unix)]
fn has_expected_mode(path: &Path, executable: bool) -> io::Result<bool> {
    if !executable {
        return Ok(true);
    }
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(path) {
        Ok(meta) => Ok((meta.permissions().mode() & 0o777) == 0o755),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(io::Error::new(err.kind(), format!("stat `{}`: {err}", path.display()))),
    }
}

#[cfg(not(unix))]
fn has_expected_mode(_path: &Path, _executable: bool) -> io::Result<bool> {
    Ok(true)
}

#[cfg(unix)]
fn apply_mode(path: &Path, executable: bool) -> io::Result<()> {
    if !executable {
        return Ok(());
    }
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)
}

#[cfg(not(unix))]
fn apply_mode(_path: &Path, _executable: bool) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_stamps_version_after_frontmatter_for_lf_and_crlf() {
        let rendered = render(&FILES[0]);
        assert!(rendered.starts_with("---\nname: using-backroom\n"));
        assert!(rendered.contains(&format!("---\n<!-- backroom-skill-version: {VERSION} ")));

        let crlf = "---\r\nname: sample\r\n---\r\n# Body\r\n";
        let rendered_crlf = render_with_version(crlf, true, "0.1.0");
        assert!(rendered_crlf.starts_with("---\r\nname: sample\r\n---\r\n<!-- backroom-skill-version: 0.1.0 "));
    }

    #[test]
    fn sync_creates_is_idempotent_and_detects_drift() {
        let dir = tempfile::tempdir().expect("tempdir");

        // Fresh directory is stale under --check
        let before = sync(dir.path(), true).expect("check");
        assert!(!before.is_in_sync());
        assert_eq!(before.stale.len(), FILES.len());

        // First sync creates all files
        let first = sync(dir.path(), false).expect("sync");
        assert_eq!(first.created.len(), FILES.len());
        assert!(first.updated.is_empty());
        assert!(first.unchanged.is_empty());

        // Check passes immediately after sync
        let check_ok = sync(dir.path(), true).expect("check ok");
        assert!(check_ok.is_in_sync());
        assert_eq!(check_ok.unchanged.len(), FILES.len());

        // Second sync is a no-op
        let second = sync(dir.path(), false).expect("sync 2");
        assert!(second.created.is_empty());
        assert!(second.updated.is_empty());
        assert_eq!(second.unchanged.len(), FILES.len());

        // Manual drift is detected and repaired
        let skill = dir.path().join("using-backroom/SKILL.md");
        fs::write(&skill, "stale content").expect("corrupt");
        let drifted = sync(dir.path(), true).expect("check drift");
        assert_eq!(drifted.stale, vec![skill.clone()]);

        let repaired = sync(dir.path(), false).expect("repair");
        assert_eq!(repaired.updated, vec![skill]);
        assert_eq!(repaired.unchanged.len(), FILES.len() - 1);

        // Non-UTF-8 existing bytes are reported as updated (not created)
        let upgrade_skill = dir.path().join("upgrading-backroom/SKILL.md");
        fs::write(&upgrade_skill, [0xff, 0xfe, 0x00]).expect("corrupt binary");
        let repaired_bin = sync(dir.path(), false).expect("repair binary");
        assert_eq!(repaired_bin.updated, vec![upgrade_skill]);
    }

    #[test]
    fn packaged_upgrade_and_oauth_docs_match_workspace_root() {
        let crate_docs = docs_dir();
        let workspace_docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        if !workspace_docs.is_dir() {
            return;
        }
        for name in ["upgrade.md", "oauth.md"] {
            let root_copy = fs::read_to_string(workspace_docs.join(name)).expect(name);
            let crate_copy = fs::read_to_string(crate_docs.join(name)).expect(name);
            assert_eq!(
                crate_copy, root_copy,
                "crates/backroom/docs/{name} drifted from docs/{name}"
            );
        }
    }
}
