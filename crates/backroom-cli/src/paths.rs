//! Every resource path the CLI sends, below the API base, built in one place: records sit under
//! their own `records/` segment, so a key never reads as a collection route (`count`, `export`).
//! A test keeps literal resource paths out of the other files.

use crate::client::segment;

/// `/resources/{slug}`: the resource's list, and its create.
pub(crate) fn resource(slug: &str) -> String {
    format!("/resources/{}", segment(slug))
}

/// `/resources/{slug}/{op}`: one of the resource's collection routes (`export`, `aggregate`,
/// `dry-run`, ...). `op` is the route's own literal path, never a value.
pub(crate) fn collection(slug: &str, op: &str) -> String {
    format!("{}/{op}", resource(slug))
}

/// `/resources/{slug}/actions/{name}`.
pub(crate) fn action(slug: &str, name: &str) -> String {
    collection(slug, &format!("actions/{}", segment(name)))
}

/// `/resources/{slug}/records/{id}`.
pub(crate) fn record(slug: &str, id: &str) -> String {
    format!("{}/records/{}", resource(slug), segment(id))
}

/// `/resources/{slug}/records/{id}/{rest...}`: one of a record's routes. Each of `rest` is a
/// route word or a value, and is encoded as one segment.
pub(crate) fn record_sub(slug: &str, id: &str, rest: &[&str]) -> String {
    let mut path = record(slug, id);
    for part in rest {
        path.push('/');
        path.push_str(&segment(part));
    }
    path
}

/// `/schema/resources/{slug}`: the resource's part of the manifest.
pub(crate) fn resource_schema(slug: &str) -> String {
    format!("/schema/resources/{}", segment(slug))
}

/// `/schema/pages/{page}`: the page's part of the manifest.
pub(crate) fn page_schema(page: &str) -> String {
    format!("/schema/pages/{}", segment(page))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    #[test]
    fn record_paths_match_the_shared_vectors() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/test/fixtures/panel-urls.json");
        let vectors: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("vectors")).expect("json");
        let records = vectors["records"].as_array().expect("record vectors");
        assert!(records.len() >= 6);
        for vector in records {
            let (slug, id) = (vector["slug"].as_str().unwrap(), vector["id"].as_str().unwrap());
            assert_eq!(record(slug, id), vector["api"].as_str().unwrap(), "{vector}");
            assert_eq!(
                record_sub(slug, id, &["files", "cover"]),
                format!("{}/files/cover", vector["api"].as_str().unwrap()),
                "{vector}"
            );
        }
        assert_eq!(collection("articles", "export"), "/resources/articles/export");
        assert_eq!(action("articles", "@restore"), "/resources/articles/actions/%40restore");
        assert_eq!(
            record_sub("articles", "7", &["relations", "tags"]),
            "/resources/articles/records/7/relations/tags"
        );
    }

    /// The literal resource paths in `text` (a file named `name`), outside comments and tests.
    fn literals(name: &str, text: &str) -> Vec<String> {
        let mut found = Vec::new();
        for (number, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("#[cfg(test)]") {
                break;
            }
            let code = line.split("//").next().unwrap_or_default();
            if code.contains("\"/resources/") || code.contains("/resources/{") {
                found.push(format!("{name}:{}: {}", number + 1, line.trim()));
            }
        }
        found
    }

    #[test]
    fn only_this_file_builds_resource_paths() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&dir).expect("src") {
            let path = entry.expect("entry").path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "paths.rs" || path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            found.extend(literals(&name, &std::fs::read_to_string(&path).expect("source")));
        }
        assert!(found.is_empty(), "build these with `paths`:\n{}", found.join("\n"));
    }

    #[test]
    fn the_scan_finds_a_literal() {
        let text = "fn get() {\n    let path = format!(\"/resources/{}/7\", slug);\n}\n";
        assert_eq!(literals("x.rs", text).len(), 1);
        assert!(
            literals("x.rs", "// see \"/resources/x\"\n").is_empty(),
            "comments are skipped"
        );
        assert!(
            literals("x.rs", "#[cfg(test)]\nconst A: &str = \"/resources/x/7\";\n").is_empty(),
            "tests are skipped"
        );
    }
}
