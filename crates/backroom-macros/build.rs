//! Generates the attribute keys from `keywords.toml`: one enum per attribute, the lookup the
//! parsers do first, and the "expected …" message built from the table.
//!
//! The table is read with a small parser instead of the `toml` crate, so that apps building
//! backroom compile no extra dependency for it. It accepts what the file uses: comments, `[name]`
//! and `[[name.key]]` headers, and `key = value` lines whose value is a string (`"…"` with `\"`
//! and `\\` escapes, or `'…'`) or a one-line array of strings. Anything else stops the build. A
//! unit test compares its result with the `toml` crate's.

use std::fmt::Write as _;
use std::path::Path;

struct Key {
    key: String,
    forms: Vec<String>,
    example: String,
}

struct Attribute {
    name: String,
    lead: String,
    last: String,
    keys: Vec<Key>,
}

enum Value {
    Text(String),
    List(Vec<String>),
}

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let path = Path::new(&dir).join("keywords.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let attributes = parse(&text).unwrap_or_else(|(line, why)| panic!("keywords.toml:{line}: {why}"));
    for name in ["action", "widget", "input"] {
        assert!(
            attributes.iter().any(|a| a.name == name),
            "keywords.toml: no `[{name}]` table"
        );
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("keywords.rs");
    std::fs::write(&out, generate(&attributes)).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

fn parse(text: &str) -> Result<Vec<Attribute>, (usize, String)> {
    let mut attributes: Vec<Attribute> = Vec::new();
    // Where `key = value` lines go: the attribute's own table, or its newest key.
    let mut in_key = false;
    for (n, raw) in text.lines().enumerate() {
        let line_no = n + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
            let (name, rest) = header
                .split_once('.')
                .ok_or((line_no, format!("`[[{header}]]` isn't `[[<attribute>.key]]`")))?;
            if rest != "key" {
                return Err((line_no, format!("`[[{header}]]` isn't `[[<attribute>.key]]`")));
            }
            let attribute = attributes
                .iter_mut()
                .find(|a| a.name == name)
                .ok_or((line_no, format!("`[[{header}]]` before `[{name}]`")))?;
            attribute.keys.push(Key {
                key: String::new(),
                forms: Vec::new(),
                example: String::new(),
            });
            in_key = true;
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if attributes.iter().any(|a| a.name == name) {
                return Err((line_no, format!("`[{name}]` twice")));
            }
            attributes.push(Attribute {
                name: name.to_owned(),
                lead: String::new(),
                last: String::new(),
                keys: Vec::new(),
            });
            in_key = false;
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or((line_no, "expected `name = value`".to_owned()))?;
        let name = name.trim();
        let value = value_of(value.trim()).map_err(|why| (line_no, why))?;
        let attribute = attributes
            .last_mut()
            .ok_or((line_no, "a value before any `[attribute]`".to_owned()))?;
        match (in_key, name, value) {
            (false, "lead", Value::Text(text)) => attribute.lead = text,
            (false, "last", Value::Text(text)) => attribute.last = text,
            (true, "key", Value::Text(text)) => current(attribute).key = text,
            (true, "forms", Value::List(list)) => current(attribute).forms = list,
            (true, "example", Value::Text(text)) => current(attribute).example = text,
            // Read by the examples crate, not by the parser.
            (true, "with" | "params" | "returns", Value::Text(_)) => {}
            _ => return Err((line_no, format!("unexpected `{name}` here"))),
        }
    }
    for attribute in &attributes {
        for key in &attribute.keys {
            if key.key.is_empty() || key.forms.is_empty() || key.example.is_empty() {
                return Err((
                    0,
                    format!("a `[[{}.key]]` lacks `key`, `forms` or `example`", attribute.name),
                ));
            }
        }
    }
    Ok(attributes)
}

fn current(attribute: &mut Attribute) -> &mut Key {
    attribute.keys.last_mut().expect("a key table was opened")
}

/// A string or a one-line array of strings, then nothing but an optional comment.
fn value_of(text: &str) -> Result<Value, String> {
    if let Some(rest) = text.strip_prefix('[') {
        let mut items = Vec::new();
        let mut rest = rest.trim_start();
        loop {
            if let Some(after) = rest.strip_prefix(']') {
                ensure_end(after)?;
                return Ok(Value::List(items));
            }
            let (item, after) = string_of(rest)?;
            items.push(item);
            rest = after.trim_start();
            if let Some(after) = rest.strip_prefix(',') {
                rest = after.trim_start();
            } else if !rest.starts_with(']') {
                return Err(format!("expected `,` or `]` in `{text}`"));
            }
        }
    }
    let (item, after) = string_of(text)?;
    ensure_end(after)?;
    Ok(Value::Text(item))
}

fn ensure_end(rest: &str) -> Result<(), String> {
    let rest = rest.trim_start();
    if rest.is_empty() || rest.starts_with('#') {
        Ok(())
    } else {
        Err(format!("unexpected `{rest}`"))
    }
}

/// A `"…"` or `'…'` string at the start of `text`, and what follows it.
fn string_of(text: &str) -> Result<(String, &str), String> {
    if let Some(rest) = text.strip_prefix('\'') {
        let end = rest.find('\'').ok_or(format!("unclosed `'` in `{text}`"))?;
        return Ok((rest[..end].to_owned(), &rest[end + 1..]));
    }
    let rest = text
        .strip_prefix('"')
        .ok_or(format!("expected a string, found `{text}`"))?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &rest[i + 1..])),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                _ => return Err(format!("only `\\\"` and `\\\\` escapes are read, in `{text}`")),
            },
            c => out.push(c),
        }
    }
    Err(format!("unclosed `\"` in `{text}`"))
}

fn camel(key: &str) -> String {
    key.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

fn generate(attributes: &[Attribute]) -> String {
    let mut out = String::from(
        "// Generated by build.rs from keywords.toml.\n\n\
         /// An attribute's table as read: its lead, its last joiner, and each key's forms and example.\n\
         #[cfg(test)]\n\
         pub(crate) type Table = (&'static str, &'static str, &'static [(&'static str, &'static [&'static str], &'static str)]);\n\n",
    );
    for attribute in attributes {
        let ty = format!("{}Key", camel(&attribute.name));
        let upper = attribute.name.to_uppercase();
        let forms: Vec<String> = attribute
            .keys
            .iter()
            .flat_map(|key| key.forms.iter().map(|form| format!("`{form}`")))
            .collect();
        let message = match forms.split_last() {
            Some((last, [])) => format!("{}{last}", attribute.lead),
            Some((last, rest)) => format!("{}{}{}{last}", attribute.lead, rest.join(", "), attribute.last),
            None => attribute.lead.clone(),
        };
        let _ = writeln!(out, "/// The keys of `#[{}(..)]`.", attribute.name);
        let _ = writeln!(out, "#[derive(Clone, Copy, Debug, PartialEq, Eq)]");
        let _ = writeln!(out, "pub(crate) enum {ty} {{");
        for key in &attribute.keys {
            let _ = writeln!(out, "    {},", camel(&key.key));
        }
        let _ = writeln!(out, "}}\n\nimpl {ty} {{");
        let _ = writeln!(
            out,
            "    pub(crate) fn from_ident(ident: &str) -> Option<Self> {{\n        match ident {{"
        );
        for key in &attribute.keys {
            let _ = writeln!(out, "            {:?} => Some(Self::{}),", key.key, camel(&key.key));
        }
        let _ = writeln!(out, "            _ => None,\n        }}\n    }}\n}}\n");
        let _ = writeln!(out, "pub(crate) const {upper}_EXPECTED: &str = {message:?};\n");
        let _ = writeln!(out, "#[cfg(test)]\npub(crate) const {upper}_TABLE: Table = (");
        let _ = writeln!(out, "    {:?},\n    {:?},\n    &[", attribute.lead, attribute.last);
        for key in &attribute.keys {
            let _ = writeln!(out, "        ({:?}, &{:?}, {:?}),", key.key, key.forms, key.example);
        }
        let _ = writeln!(out, "    ],\n);\n");
    }
    out
}
