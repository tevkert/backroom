//! What `build.rs` knows about the built browser bundle (`dist/` and `dist-compressed/`): a
//! fingerprint of every file in them, and whether each script and stylesheet has its precompressed
//! siblings. `build.rs` includes this file as a module of its own; the library compiles it only for
//! its tests.
//!
//! The fingerprint exists for build caches. `laravel::embed!` reads the directories when the crate
//! compiles, but the compiler's list of the files a build read doesn't name them, so a cache keyed
//! by that list (`sccache`) can hand back a binary built from an empty or older `dist/`. `build.rs`
//! writes the fingerprint into `OUT_DIR`, and `spa.rs` includes that file: adding, changing or
//! removing a bundle file changes a file the compiler did read.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sha2::Digest;

/// Every file under `dirs` (each may be missing), as `<dir name>/<relative path>`, sorted.
fn files(dirs: &[&Path]) -> Vec<(String, PathBuf)> {
    fn walk(at: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(at) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = format!("{prefix}/{name}");
            if path.is_dir() {
                walk(&path, &rel, out);
            } else {
                out.push((rel, path));
            }
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        let label = dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        walk(dir, &label, &mut out);
    }
    out.sort();
    out
}

/// A SHA-256 over every file under `dirs`: its path and its bytes, in path order. It changes when a
/// file is added, changed or removed, and is the same for the same files.
pub(crate) fn fingerprint(dirs: &[&Path]) -> String {
    let mut digest = sha2::Sha256::new();
    let mut count = 0usize;
    for (rel, path) in files(dirs) {
        let bytes = std::fs::read(&path).unwrap_or_default();
        digest.update(rel.as_bytes());
        digest.update([0]);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(&bytes);
        count += 1;
    }
    let mut text = format!("{count} files ");
    for byte in digest.finalize() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The problems with the precompressed siblings of a built bundle in `dist` / `compressed`: each
/// script and stylesheet under `dist/app/` needs its `.br` and `.gz` in `compressed/app/`. When
/// `dist/distribution.json` is there, each script and stylesheet must be the bytes its record
/// lists, and each sibling the bytes of the encoding with its own path and coding in that record,
/// so a stale raw file or two swapped siblings fail as well as a missing one. Nothing to check when
/// the bundle isn't built (no `dist/app/app.js`): a headless build embeds no UI at all.
pub(crate) fn precompressed_problems(dist: &Path, compressed: &Path) -> Vec<String> {
    if !dist.join("app/app.js").is_file() {
        return Vec::new();
    }
    let mut problems = Vec::new();
    let manifest = match std::fs::read_to_string(dist.join("distribution.json")) {
        Err(_) => None,
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(manifest) => Some(manifest),
            Err(error) => {
                problems.push(format!("dist/distribution.json isn't JSON: {error}"));
                return problems;
            }
        },
    };
    if let Some(manifest) = &manifest {
        let mut listed: Vec<String> = manifest
            .get("files")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|file| file.get("path").and_then(serde_json::Value::as_str))
            .filter_map(|path| path.strip_prefix("public/app/"))
            .filter(|name| !name.contains('/') && (name.ends_with(".js") || name.ends_with(".css")))
            .map(str::to_owned)
            .collect();
        listed.sort();
        for name in listed {
            if !dist.join("app").join(&name).is_file() {
                problems.push(format!(
                    "dist/distribution.json lists public/app/{name}, which is missing from dist/app/"
                ));
            }
        }
    }
    let Ok(entries) = std::fs::read_dir(dist.join("app")) else {
        return problems;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".js") || name.ends_with(".css"))
        .collect();
    names.sort();
    for name in names {
        let record = manifest
            .as_ref()
            .map(|manifest| record_of(manifest, &format!("public/app/{name}")));
        if let Some(record) = &record {
            match record {
                None => problems.push(format!("dist/distribution.json lists no public/app/{name}")),
                Some(record) => {
                    let bytes = std::fs::read(dist.join("app").join(&name)).unwrap_or_default();
                    let hash = hex(&sha2::Sha256::digest(&bytes));
                    if record.get("sha256").and_then(serde_json::Value::as_str) != Some(hash.as_str()) {
                        problems.push(format!(
                            "dist/app/{name} isn't the file dist/distribution.json lists (sha256 {hash})"
                        ));
                    }
                }
            }
        }
        for (suffix, coding) in [(".br", "br"), (".gz", "gzip")] {
            let sibling = compressed.join("app").join(format!("{name}{suffix}"));
            let Ok(bytes) = std::fs::read(&sibling) else {
                problems.push(format!(
                    "dist/app/{name} has no {suffix} sibling at {}",
                    sibling.display()
                ));
                continue;
            };
            // Without a record the raw file's problem above already says what's wrong.
            let Some(Some(record)) = &record else {
                continue;
            };
            let hash = hex(&sha2::Sha256::digest(&bytes));
            let path = format!("public/app/{name}{suffix}");
            let listed = record
                .get("encodings")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .find(|encoding| encoding.get("coding").and_then(serde_json::Value::as_str) == Some(coding))
                .filter(|encoding| encoding.get("path").and_then(serde_json::Value::as_str) == Some(path.as_str()))
                .and_then(|encoding| encoding.get("sha256").and_then(serde_json::Value::as_str));
            if listed != Some(hash.as_str()) {
                problems.push(format!(
                    "dist-compressed/app/{name}{suffix} isn't the file dist/distribution.json lists (sha256 {hash})"
                ));
            }
        }
    }
    problems
}

/// The manifest's record of the file at `path`, from its `files` list.
fn record_of<'a>(manifest: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    manifest
        .get("files")?
        .as_array()?
        .iter()
        .find(|file| file.get("path").and_then(serde_json::Value::as_str) == Some(path))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("backroom-bundle-check-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Empty, populated, changed and emptied again: each state has its own fingerprint, and the
    /// same files give the same one.
    #[test]
    fn the_fingerprint_follows_every_file() {
        let root = scratch("fingerprint");
        let dist = root.join("dist");
        let compressed = root.join("dist-compressed");
        let of = || fingerprint(&[&dist, &compressed]);

        let missing = of();
        std::fs::create_dir_all(&dist).unwrap();
        let empty = of();
        assert_eq!(missing, empty, "a missing directory is an empty one");
        assert!(empty.starts_with("0 files "), "{empty}");

        put(&dist.join("app/app.js"), b"console.log(1)");
        put(&compressed.join("app/app.js.br"), b"br");
        let populated = of();
        assert_ne!(populated, empty);
        assert!(populated.starts_with("2 files "), "{populated}");
        assert_eq!(of(), populated, "the same files, the same fingerprint");

        put(&dist.join("app/app.js"), b"console.log(2)");
        let changed = of();
        assert_ne!(changed, populated, "a changed byte");

        put(&dist.join("app/core-AbCd1234.js"), b"");
        let added = of();
        assert_ne!(added, changed, "an added empty file");

        std::fs::remove_file(dist.join("app/core-AbCd1234.js")).unwrap();
        assert_eq!(of(), changed, "removing it again");

        // The same bytes under another name, or moved between the two directories.
        std::fs::rename(compressed.join("app/app.js.br"), compressed.join("app/app.css.br")).unwrap();
        assert_ne!(of(), changed, "a renamed file");

        std::fs::remove_dir_all(&dist).unwrap();
        std::fs::remove_dir_all(&compressed).unwrap();
        assert_eq!(of(), empty, "removed");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A built bundle needs `.br` and `.gz` beside each script and stylesheet, as the manifest lists
    /// them; an unbuilt one (a headless app, a fresh checkout) needs nothing.
    #[test]
    fn a_built_bundle_needs_its_precompressed_siblings() {
        let root = scratch("siblings");
        let dist = root.join("dist");
        let compressed = root.join("dist-compressed");
        assert!(precompressed_problems(&dist, &compressed).is_empty(), "no dist at all");
        put(&dist.join("distribution.json"), b"{}");
        put(&dist.join("app/inter-latin.woff2"), b"font");
        assert!(
            precompressed_problems(&dist, &compressed).is_empty(),
            "no app.js: not built"
        );

        put(&dist.join("app/app.js"), b"js");
        put(&dist.join("app/app.css"), b"css");
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 6, "{problems:?}");
        assert!(problems[0].contains("lists no public/app/app.css"), "{problems:?}");

        // Without a manifest only the siblings are checked.
        std::fs::remove_file(dist.join("distribution.json")).unwrap();
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(
            problems[0].contains("dist/app/app.css has no .br sibling"),
            "{problems:?}"
        );

        write_manifest(&dist, &compressed, &["app.js", "app.css"]);
        assert!(precompressed_problems(&dist, &compressed).is_empty());

        // A sibling left over from another build: its bytes aren't the ones the manifest lists.
        put(&compressed.join("app/app.js.br"), b"stale");
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("app.js.br isn't the file"), "{problems:?}");

        // A missing chunk sibling, and the chunk missing from the manifest.
        put(&dist.join("app/core-AbCd1234.js"), b"core");
        put(&compressed.join("app/app.js.br"), b"compressed app.js.br");
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems.iter().all(|problem| problem.contains("core-AbCd1234.js")),
            "{problems:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each file is checked against its own record: the hash of another file somewhere in the
    /// manifest isn't enough.
    #[test]
    fn each_file_matches_its_own_record() {
        let root = scratch("records");
        let dist = root.join("dist");
        let compressed = root.join("dist-compressed");
        put(&dist.join("app/app.js"), b"js");
        put(&dist.join("app/app.css"), b"css");
        write_manifest(&dist, &compressed, &["app.js", "app.css"]);
        assert!(precompressed_problems(&dist, &compressed).is_empty());

        // The two `.br` siblings swapped: both hashes are in the manifest, under the other path.
        let js = std::fs::read(compressed.join("app/app.js.br")).unwrap();
        let css = std::fs::read(compressed.join("app/app.css.br")).unwrap();
        put(&compressed.join("app/app.js.br"), &css);
        put(&compressed.join("app/app.css.br"), &js);
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("app.css.br isn't the file"), "{problems:?}");
        assert!(problems[1].contains("app.js.br isn't the file"), "{problems:?}");
        put(&compressed.join("app/app.js.br"), &js);
        put(&compressed.join("app/app.css.br"), &css);

        // A `.br` sibling with the `.gz` one's bytes: the hash is listed, for the other coding.
        let gz = std::fs::read(compressed.join("app/app.js.gz")).unwrap();
        put(&compressed.join("app/app.js.br"), &gz);
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("app.js.br isn't the file"), "{problems:?}");
        put(&compressed.join("app/app.js.br"), &js);

        // A rebuilt raw file with the old manifest and siblings.
        put(&dist.join("app/app.js"), b"js, rebuilt");
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("dist/app/app.js isn't the file"), "{problems:?}");

        // A manifest-listed chunk removed along with its compressed siblings.
        put(&dist.join("app/app.js"), b"js, whole");
        put(&dist.join("app/chunk-aaa.js"), b"chunk, whole");
        write_manifest(&dist, &compressed, &["app.js", "app.css", "chunk-aaa.js"]);
        std::fs::remove_file(dist.join("app/chunk-aaa.js")).unwrap();
        std::fs::remove_file(compressed.join("app/chunk-aaa.js.br")).unwrap();
        std::fs::remove_file(compressed.join("app/chunk-aaa.js.gz")).unwrap();
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("public/app/chunk-aaa.js, which is missing"),
            "{problems:?}"
        );

        // A manifest that isn't JSON.
        put(&dist.join("distribution.json"), b"{");
        let problems = precompressed_problems(&dist, &compressed);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("isn't JSON"), "{problems:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Writes each of `names`' siblings and a `distribution.json` that lists them as the UI build
    /// does.
    fn write_manifest(dist: &Path, compressed: &Path, names: &[&str]) {
        let sha = |bytes: &[u8]| hex(&sha2::Sha256::digest(bytes));
        let mut files = Vec::new();
        for name in names {
            let raw = std::fs::read(dist.join("app").join(name)).unwrap();
            let mut encodings = Vec::new();
            for (suffix, coding) in [(".br", "br"), (".gz", "gzip")] {
                let bytes = format!("compressed {name}{suffix}");
                put(
                    &compressed.join("app").join(format!("{name}{suffix}")),
                    bytes.as_bytes(),
                );
                encodings.push(serde_json::json!({
                    "coding": coding,
                    "path": format!("public/app/{name}{suffix}"),
                    "sha256": sha(bytes.as_bytes()),
                }));
            }
            files.push(serde_json::json!({
                "path": format!("public/app/{name}"),
                "sha256": sha(&raw),
                "encodings": encodings,
            }));
        }
        let manifest = serde_json::json!({ "format": 1, "files": files });
        put(&dist.join("distribution.json"), manifest.to_string().as_bytes());
    }
}
