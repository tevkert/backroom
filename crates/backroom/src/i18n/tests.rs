//! Source scans that keep the server's English in one table.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::messages::{self, MESSAGES};

/// Every `.rs` file under `src/`, with its text up to its `#[cfg(test)] mod tests` (tests may
/// write any English).
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    files
        .into_iter()
        .filter(|path| path.file_name().is_none_or(|name| name != "tests.rs"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("a readable source");
            let text = match text.find("#[cfg(test)]\nmod tests") {
                Some(end) => text[..end].to_owned(),
                None => text,
            };
            let name = path
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            (name, text)
        })
        .collect()
}

/// Every `msg!` key is in the table (an unknown one would render as its key).
#[test]
fn every_msg_key_is_in_the_table() {
    let pattern = regex::Regex::new(r#"(?:msg!|fixed)\(\s*"([^"]+)""#).expect("a regex");
    let mut used = BTreeSet::new();
    for (file, text) in sources() {
        if file == "i18n/mod.rs" {
            continue;
        }
        for found in pattern.captures_iter(&text) {
            let key = found[1].to_owned();
            assert!(
                messages::template(&key).is_some(),
                "{file}: `{key}` isn't in i18n/messages.rs"
            );
            used.insert(key);
        }
    }
    // Keys the kernel uses outside `msg!`: fixed-text variants built without `fixed` and the upload
    // route's hand-written envelope.
    let indirect = ["error.", "rule.shape.", "error.upload_too_large"];
    for (key, _) in MESSAGES {
        assert!(
            used.contains(*key) || indirect.iter().any(|prefix| key.starts_with(prefix)),
            "`{key}` is in the table but nothing sends it"
        );
    }
}

/// A placeholder a template names is one its `msg!` call sites can fill; a `Count` template
/// takes `count`.
#[test]
fn count_templates_take_count() {
    for (key, template) in MESSAGES {
        if let messages::Template::Count(one, other) = template {
            assert!(messages::placeholders(one).contains(&"count".to_owned()), "{key}");
            assert!(messages::placeholders(other).contains(&"count".to_owned()), "{key}");
        }
    }
}

/// The error constructors that still pass a string literal instead of `msg!`. The list may
/// only shrink: keying one removes its line from `plain_allowlist.txt`, and a new literal fails.
#[test]
fn plain_error_literals_only_shrink() {
    let pattern = regex::Regex::new(
        r#"(?x)
        (?: Forbidden | Conflict | Gone | Unavailable | invalid | refuse | forbidden )
        \( \s* (?: format!\( \s* )? "((?:[^"\\]|\\.)*)"
        | invalid_field\( [^,()]* (?:\([^()]*\))? [^,()]* , \s* (?: format!\( \s* )? "((?:[^"\\]|\\.)*)"
        "#,
    )
    .expect("a regex");
    let mut found = BTreeSet::new();
    for (file, text) in sources() {
        for capture in pattern.captures_iter(&text) {
            let literal = capture.get(1).or_else(|| capture.get(2)).expect("a literal").as_str();
            if literal.chars().any(char::is_alphabetic) {
                found.insert(format!("{file}: {literal}"));
            }
        }
    }
    let allowed: BTreeSet<String> = include_str!("plain_allowlist.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    let new: Vec<&String> = found.difference(&allowed).collect();
    let gone: Vec<&String> = allowed.difference(&found).collect();
    assert!(
        new.is_empty(),
        "error literals not keyed with msg! (key them, or add to i18n/plain_allowlist.txt with a reason):\n{}",
        new.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n")
    );
    assert!(
        gone.is_empty(),
        "keyed now; remove from i18n/plain_allowlist.txt:\n{}",
        gone.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n")
    );
}

/// The SPA's keys (`en.json`) and the server's (`messages.rs`) are disjoint, and `en.json`'s
/// header is English's.
#[test]
fn the_two_english_sources_are_disjoint() {
    for (key, _) in MESSAGES {
        assert!(
            !super::catalog::EN_STRINGS.contains_key(*key),
            "`{key}` is in both lang/en.json and i18n/messages.rs"
        );
    }
    let en: serde_json::Value = serde_json::from_str(super::catalog::EN_JSON).expect("en.json");
    assert_eq!(en["locale"], "en");
    assert_eq!(en["name"], "English");
    for (key, value) in super::catalog::EN_STRINGS.iter() {
        assert!(key.contains('.'), "`{key}` is dotted");
        let ok = value.is_string()
            || value
                .as_object()
                .is_some_and(|forms| forms.contains_key("other") && forms.values().all(serde_json::Value::is_string));
        assert!(ok, "`{key}`: a string or a plural object with `other`");
    }
}
