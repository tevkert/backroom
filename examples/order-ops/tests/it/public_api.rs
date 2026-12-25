//! The showcase is built the way any application is: of backroom's crates it depends on
//! `backroom` alone, with none of its test-only features, and every `backroom::` name its source
//! uses is one an application is told about, in `reference.md` or the prelude.

use std::collections::BTreeSet;
use std::path::Path;

const SHOWCASE: &str = env!("CARGO_MANIFEST_DIR");

/// Names the scan finds that aren't items, each with its reason.
const ALLOWED: [(&str, &str); 1] = [("prelude", "the prelude module itself (`use backroom::prelude::*`)")];

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn the_dependencies_are_an_applications() {
    let manifest = read(format!("{SHOWCASE}/Cargo.toml"));
    let workspace = read(format!("{SHOWCASE}/../../Cargo.toml"));
    let problems = dependency_problems(&manifest, &workspace);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_dependency_check_sees_features_and_other_backroom_crates() {
    let workspace = "[workspace.dependencies]\nsupport = { package = \"backroom-test-support\", path = \"x\" }\n";
    let cases = [
        (
            "backroom = { path = \"x\", features = [\"testing\"] }",
            "enables `testing`",
        ),
        ("backroom-test-support = { path = \"x\" }", "backroom-test-support"),
        (
            "helpers = { package = \"backroom-test-support\", path = \"x\" }",
            "backroom-test-support",
        ),
        ("support.workspace = true", "backroom-test-support"),
        ("backroom-macros = \"0.1\"", "backroom-macros"),
    ];
    for (line, expected) in cases {
        let manifest = format!("[dependencies]\n{line}\n");
        let problems = dependency_problems(&manifest, workspace);
        assert!(
            problems.iter().any(|problem| problem.contains(expected)),
            "{line}: {problems:?}"
        );
    }
    let own = "[dependencies]\nbackroom = { path = \"x\" }\n[features]\nextra = [\"backroom/wire-contract\"]\n";
    assert_eq!(dependency_problems(own, workspace).len(), 1);
    let fine = "[dependencies]\nbackroom = { path = \"x\", features = [\"database-sqlite\"] }\nserde = \"1\"\n";
    assert_eq!(dependency_problems(fine, workspace), Vec::<String>::new());
}

/// What in `manifest` (a `Cargo.toml`, with its workspace's in `workspace`) an application
/// wouldn't have: a test-only feature of backroom's, from a dependency or a feature of its own,
/// or a backroom crate other than `backroom` itself, under any name.
fn dependency_problems(manifest: &str, workspace: &str) -> Vec<String> {
    let manifest: toml::Table = toml::from_str(manifest).expect("Cargo.toml");
    let workspace: toml::Table = toml::from_str(workspace).expect("the workspace's Cargo.toml");
    let shared = workspace
        .get("workspace")
        .and_then(|table| table.get("dependencies"))
        .and_then(toml::Value::as_table);
    let forbidden = ["testing", "wire-contract"];
    let mut problems = Vec::new();
    let empty = toml::Table::new();
    let dependencies = manifest
        .get("dependencies")
        .and_then(toml::Value::as_table)
        .unwrap_or(&empty);
    for (name, dependency) in dependencies {
        // A workspace dependency names its package in the workspace's table.
        let inherited = dependency
            .get("workspace")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false)
            .then(|| shared.and_then(|table| table.get(name)))
            .flatten();
        let package = [Some(dependency), inherited]
            .into_iter()
            .flatten()
            .find_map(|entry| entry.get("package").and_then(toml::Value::as_str))
            .unwrap_or(name);
        if package.starts_with("backroom") && package != "backroom" {
            problems.push(format!(
                "[dependencies] {name} is {package}, which an application doesn't depend on"
            ));
        }
        let features: Vec<&str> = [Some(dependency), inherited]
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.get("features").and_then(toml::Value::as_array))
            .flatten()
            .filter_map(toml::Value::as_str)
            .collect();
        for feature in forbidden {
            if features.contains(&feature) {
                problems.push(format!(
                    "[dependencies] {name} enables `{feature}`, which only tests may"
                ));
            }
        }
    }
    // A feature of the showcase's own can't turn one on either.
    if let Some(own) = manifest.get("features").and_then(toml::Value::as_table) {
        for (name, enables) in own {
            for enabled in enables.as_array().into_iter().flatten().filter_map(toml::Value::as_str) {
                if forbidden
                    .iter()
                    .any(|feature| enabled.ends_with(&format!("/{feature}")))
                {
                    problems.push(format!("the feature `{name}` enables `{enabled}`"));
                }
            }
        }
    }
    problems
}

/// The items `text` names through `backroom::` paths: the last segment of each path, every member
/// of a `{..}` group, with the path as written.
fn backroom_names(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(at) = text[from..].find("backroom::") {
        let start = from + at;
        from = start + "backroom::".len();
        if start > 0 && (ident(bytes[start - 1]) || bytes[start - 1] == b':') {
            continue;
        }
        let mut end = from;
        while end < bytes.len() && (ident(bytes[end]) || bytes[end] == b':') {
            end += 1;
        }
        let path = &text[start..end];
        if text[end..].starts_with('{') {
            let close = text[end..].find('}').map_or(text.len(), |close| end + close);
            for member in text[end + 1..close].split(',') {
                let member = member.split(" as ").next().unwrap_or("").trim();
                let name = member.rsplit("::").next().unwrap_or("");
                if !name.is_empty() && name != "self" && name != "*" {
                    found.push((name.to_owned(), format!("{path}{{{member}}}")));
                }
            }
        } else {
            let name = path.trim_end_matches(':').rsplit("::").next().unwrap_or("");
            if !name.is_empty() {
                found.push((name.to_owned(), path.trim_end_matches(':').to_owned()));
            }
        }
    }
    found
}

/// Every name the prelude exports (each `pub use` member, under its alias when it has one).
fn prelude_names(lib: &str) -> BTreeSet<String> {
    let start = lib.find("pub mod prelude {").expect("the prelude module");
    let body = &lib[start..start + lib[start..].find("\n}\n").expect("its end")];
    let mut names = BTreeSet::new();
    for statement in body.split("pub use ").skip(1) {
        let statement = statement.split(';').next().unwrap_or("");
        let members = match (statement.find('{'), statement.rfind('}')) {
            (Some(open), Some(close)) => statement[open + 1..close].to_owned(),
            _ => statement.to_owned(),
        };
        for member in members.split(',') {
            let member = member.trim();
            let name = member.rsplit(" as ").next().unwrap_or(member);
            let name = name.rsplit("::").next().unwrap_or(name).trim();
            if !name.is_empty() {
                names.insert(name.to_owned());
            }
        }
    }
    names
}

/// Whether `name` appears as a word inside a code span of the reference.
fn documented(reference: &str, name: &str) -> bool {
    reference.split('`').skip(1).step_by(2).any(|span| {
        span.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word == name)
    })
}

fn rust_files(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, into);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
}

#[test]
fn every_backroom_name_the_source_uses_is_documented_or_in_the_prelude() {
    let backroom = format!("{SHOWCASE}/../../crates/backroom");
    let reference = read(format!("{backroom}/docs/reference.md"));
    let prelude = prelude_names(&read(format!("{backroom}/src/lib.rs")));
    assert!(
        prelude.contains("ModelResource") && prelude.contains("ActionResponse"),
        "the prelude parse: {prelude:?}"
    );

    let mut files = Vec::new();
    for dir in ["src", "database"] {
        rust_files(&Path::new(SHOWCASE).join(dir), &mut files);
    }
    files.sort();
    let mut seen = 0;
    let mut missing = Vec::new();
    for file in &files {
        for (name, path) in backroom_names(&read(file)) {
            seen += 1;
            let allowed = ALLOWED.iter().any(|(allowed, _)| *allowed == name);
            if !allowed && !prelude.contains(&name) && !documented(&reference, &name) {
                let file = file.strip_prefix(SHOWCASE).unwrap_or(file).display().to_string();
                missing.push(format!("{file}: `{path}`"));
            }
        }
    }
    assert!(seen > 10, "the scan found only {seen} backroom paths");
    assert!(
        missing.is_empty(),
        "backroom names neither reference.md nor the prelude documents:\n{}",
        missing.join("\n")
    );
}

#[test]
fn the_scan_reads_groups_aliases_and_paths() {
    let names = backroom_names(
        "use backroom::fields::{FieldError, PathSegment as Step};\n#[backroom::resource]\nlet p = backroom::panel().await; my_backroom::Nope; crate::backroom::Nope;",
    );
    let names: Vec<&str> = names.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["FieldError", "PathSegment", "resource", "panel"]);
    assert!(documented("- `FieldError::new(field, path, message)`", "FieldError"));
    assert!(!documented("FieldError outside a span", "FieldError"));
}
