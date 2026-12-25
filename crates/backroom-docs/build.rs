//! Finds every fenced block in backroom's README and packaged guides, matches each Rust block with
//! its entry in `blocks.toml`, and writes the compiled ones into `$OUT_DIR/gen/` inside the small
//! set of contexts the classification names. It also writes `$OUT_DIR/manifest.json`, which
//! `scripts/docs-check` reads: this is the only code that parses the Markdown.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

use serde_json::{Value, json};

/// Fence words that make an info string Rust on their own (rustdoc's attributes).
const RUSTDOC_ATTRIBUTES: &[&str] = &[
    "ignore",
    "no_run",
    "compile_fail",
    "should_panic",
    "edition2015",
    "edition2018",
    "edition2021",
    "edition2024",
];

const CONTEXTS: &[&str] = &[
    "file",
    "items",
    "resource",
    "fields",
    "options",
    "panel",
    "providers",
    "expr",
    "async",
    "starter",
];

const TARGETS: &[&str] = &["lib", "items_2", "tests"];

/// The models a wrapped block may name: the demo's and the guides' own.
const MODELS: &[&str] = &[
    "User",
    "Category",
    "Tag",
    "Article",
    "Supplier",
    "Country",
    "City",
    "Note",
    "ShopSettings",
    "Product",
    "Order",
    "RefundRequest",
    "PageView",
    "OrderLine",
    "Invoice",
    "Ticket",
    "Employee",
    "Project",
    "Shop",
    "Ledger",
    "Payment",
    "Chapter",
    "TenantSettings",
    "Settings",
];

/// A fragment's unused binding or import isn't a documentation bug, but a dropped `Result` or a
/// future nobody awaits is: the reader's copy would silently do nothing.
const LINTS: &str = "#[allow(unused_variables, unused_imports, unused_mut, unused_assignments, unused_macros, dead_code, clippy::all, clippy::pedantic)]\n#[deny(unused_must_use)]";

/// The guide whose blocks the starter check assembles into a project.
const STARTER_GUIDE: &str = "crates/backroom/docs/getting-started.md";

struct Block {
    path: String,
    heading: String,
    fence_line: usize,
    body_start: usize,
    info: String,
    rust: bool,
    text: String,
}

impl Block {
    fn first(&self) -> &str {
        self.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
    }

    /// A Rust identifier for the block, unique across files: its path without the extension,
    /// with every other character made `_`, and its fence line. (Two `SKILL.md` files in
    /// different directories get different keys.)
    fn key(&self) -> String {
        let path = self.path.strip_suffix(".md").unwrap_or(&self.path);
        let path = path.strip_prefix("crates/backroom/").unwrap_or(path);
        let name = path.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        format!("{name}_{}", self.fence_line)
    }

    /// The file a starter block names on its first line (`// src/main.rs`, `# Cargo.toml`).
    fn file_marker(&self) -> Option<&str> {
        let first = self.text.lines().next()?.trim_end();
        let name = first.strip_prefix("// ").or_else(|| first.strip_prefix("# "))?;
        let ok = !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-/".contains(c))
            && [".rs", ".toml", ".example"].iter().any(|e| name.ends_with(e));
        ok.then_some(name)
    }

    fn marker(&self) -> String {
        let mut out = String::from("DocKey");
        for part in self.key().split('_') {
            let mut chars = part.chars();
            if let Some(c) = chars.next() {
                out.push(c.to_ascii_uppercase());
                out.extend(chars);
            }
        }
        out
    }

    fn place(&self) -> String {
        format!("{}:{} ({})", self.path, self.fence_line, self.heading)
    }
}

/// One `[[block]]` entry of `blocks.toml`.
#[derive(Clone)]
struct Entry {
    index: usize,
    at: String,
    heading: String,
    first: String,
    nth: usize,
    status: String,
    context: Option<String>,
    model: Option<String>,
    group: Option<String>,
    module: Option<String>,
    target: String,
    ty: Option<String>,
    inputs: String,
    ret: Option<String>,
    sync: bool,
    imports: Option<String>,
    copy_of: Option<Value>,
    reason: Option<String>,
    try_context: Option<String>,
    never: bool,
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.join("../..").canonicalize().expect("the workspace root");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    let mut sources = vec![root.join("README.md")];
    for dir in ["crates/backroom/docs", "crates/backroom/skills"] {
        markdown_files(&root.join(dir), &mut sources);
    }
    sources.sort();
    for watched in [
        "README.md",
        "crates/backroom/Cargo.toml",
        "crates/backroom-docs/blocks.toml",
        "crates/backroom-docs/src/fixture.rs",
        "crates/backroom-macros/keywords.toml",
        "examples/demo-app/src/models.rs",
    ] {
        println!("cargo::rerun-if-changed={}", root.join(watched).display());
    }
    println!("cargo::rerun-if-env-changed=BACKROOM_DOCS_TRY");

    let mut blocks = Vec::new();
    let mut scanned = Vec::new();
    let mut errors = Vec::new();
    for file in &sources {
        println!("cargo::rerun-if-changed={}", file.display());
        let rel = file
            .strip_prefix(&root)
            .expect("inside the workspace")
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("reading {rel}: {e}"));
        blocks.extend(fences(&rel, &text, &mut errors));
        scanned.push(rel);
    }

    let table = fs::read_to_string(manifest_dir.join("blocks.toml")).expect("blocks.toml");
    let entries = parse_entries(&table);

    // Match every Rust block with exactly one entry, by file, heading, first line and order.
    let mut by_key: BTreeMap<(String, String, String), Vec<usize>> = BTreeMap::new();
    for (i, block) in blocks.iter().enumerate().filter(|(_, b)| b.rust) {
        by_key
            .entry((block.path.clone(), block.heading.clone(), block.first().to_string()))
            .or_default()
            .push(i);
    }
    let mut matched: BTreeMap<usize, usize> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for entry in &entries {
        let key = (entry.at.clone(), entry.heading.clone(), entry.first.clone());
        match by_key.get(&key).and_then(|found| found.get(entry.nth - 1)) {
            Some(&block) if taken.insert((key.clone(), entry.nth)) => {
                matched.insert(block, entry.index);
            }
            Some(_) => errors.push(format!(
                "blocks.toml entry {}: matches the same block as an earlier entry ({} / {:?})",
                entry.index + 1,
                entry.at,
                entry.first
            )),
            None => errors.push(format!(
                "missing example: blocks.toml entry {} names a block that isn't there: {} ({}), first line {:?}{}",
                entry.index + 1,
                entry.at,
                entry.heading,
                entry.first,
                if entry.nth > 1 {
                    format!(", nth = {}", entry.nth)
                } else {
                    String::new()
                }
            )),
        }
        check_entry(entry, &mut errors);
    }
    for (key, found) in &by_key {
        for (n, &block) in found.iter().enumerate() {
            if !matched.contains_key(&block) {
                let b = &blocks[block];
                errors.push(format!(
                    "unclassified: {}: a Rust block with no entry in blocks.toml (first line {:?}{})",
                    b.place(),
                    key.2,
                    if found.len() > 1 {
                        format!(", nth = {}", n + 1)
                    } else {
                        String::new()
                    }
                ));
            }
        }
    }

    // Generate each compiled block into its target, grouped blocks into one module per group.
    let gen_dir = out_dir.join("gen");
    fs::create_dir_all(&gen_dir).expect("creating gen/");

    write_if_changed(&gen_dir.join("macros.rs"), &keyword_examples(&root));

    let try_key = env::var("BACKROOM_DOCS_TRY").unwrap_or_default();
    let mut pieces: BTreeMap<String, Vec<Piece>> = BTreeMap::new();
    let mut defined: Vec<(String, usize)> = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        let Some(entry) = matched.get(&i).map(|&e| &entries[e]) else {
            continue;
        };
        let context = entry.context.clone().unwrap_or_default();
        if entry.status == "compiled" && context == "starter" {
            // The starter check builds only the guide's blocks that name a file; anywhere else
            // `starter` would compile the block nowhere.
            if block.path != STARTER_GUIDE {
                errors.push(format!(
                    "{}: `context = \"starter\"` is only for {STARTER_GUIDE}'s starter files",
                    block.place()
                ));
            } else if block.file_marker().is_none() {
                errors.push(format!(
                    "{}: a starter block names its file on its first line (`// src/main.rs`)",
                    block.place()
                ));
            }
        }
        if entry.status == "compiled" && context != "starter" {
            if context == "file" && entry.group.is_some() {
                errors.push(format!(
                    "{}: a `file` block can't be grouped (a group sees the prelude)",
                    block.place()
                ));
            }
            generate(&mut pieces, i, block, entry, &context, &entry.target);
            if entry.target == "lib" && matches!(context.as_str(), "file" | "items") {
                defined.extend(definitions(block, entry).into_iter().map(|d| (d, i)));
            }
        }
        if !try_key.is_empty() && try_key == format!("{}:{}", block.path, block.fence_line) {
            let context = entry.try_context.clone().unwrap_or_else(|| "items".into());
            let tried = Entry {
                group: None,
                module: None,
                ..entry.clone()
            };
            generate(&mut pieces, i, block, &tried, &context, "try");
        }
    }
    let mut generated: BTreeMap<usize, Value> = BTreeMap::new();
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for target in TARGETS.iter().chain(["try"].iter()) {
        let name = format!("{target}.rs");
        let (text, lines) = assemble(pieces.get(&name).map(Vec::as_slice).unwrap_or_default());
        for (block, from, line, to) in lines {
            generated.insert(
                block,
                json!({ "file": name, "from": from, "line": line, "lines": blocks[block].text.lines().count(), "to": to }),
            );
        }
        files.insert(name, text);
    }
    let mut records = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        let mut record = json!({
            "path": block.path,
            "heading": block.heading,
            "fence_line": block.fence_line,
            "body_start": block.body_start,
            "info": block.info,
            "rust": block.rust,
            "first": block.first(),
            "text": block.text,
        });
        if let Some(entry) = matched.get(&i).map(|&e| &entries[e]) {
            record["entry"] = json!(entry.index + 1);
            record["status"] = json!(entry.status);
            record["context"] = json!(entry.context);
            record["reason"] = json!(entry.reason);
            record["try"] = json!(entry.try_context);
            record["never"] = json!(entry.never);
            record["copy_of"] = entry.copy_of.clone().unwrap_or(Value::Null);
            record["key"] = json!(format!("{}:{}", block.path, block.fence_line));
        }
        if let Some(g) = generated.get(&i) {
            record["generated"] = g.clone();
        }
        records.push(record);
    }

    // A fixture stub may only stand in for a name no compiled block defines; otherwise a caller
    // would bind to the stub and the guide's own definition could change unnoticed.
    let fixture = fs::read_to_string(manifest_dir.join("src/fixture.rs")).expect("src/fixture.rs");
    let stubs = stub_paths(&fixture);
    for (path, block) in &defined {
        if stubs.contains(path) {
            errors.push(format!(
                "fixture stub `{path}` would hide {}: remove the stub and group its callers with the block",
                blocks[*block].place()
            ));
        }
    }

    for (name, text) in &files {
        write_if_changed(&gen_dir.join(name), text);
    }

    let manifest = json!({
        "root": root.to_string_lossy(),
        "scanned": scanned,
        "blocks": records,
        "errors": errors,
    });
    write_if_changed(
        &out_dir.join("manifest.json"),
        &serde_json::to_string_pretty(&manifest).expect("manifest JSON"),
    );

    if !errors.is_empty() {
        for error in &errors {
            println!("cargo::warning={error}");
        }
        panic!(
            "the guides' Rust blocks don't match blocks.toml:\n  {}",
            errors.join("\n  ")
        );
    }
}

/// Every `*.md` file under `dir`, recursively.
fn markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    println!("cargo::rerun-if-changed={}", dir.display());
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            markdown_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

/// The fenced blocks of one Markdown file, as a CommonMark parser with GitHub's extensions finds
/// them: in block quotes and list items, with tabs, and never an indented code block (which can't
/// carry an info string). A fence the document ends inside (CommonMark closes it there, or where
/// its container ends) is an error: everything after it would silently stop being Markdown.
fn fences(path: &str, text: &str, errors: &mut Vec<String>) -> Vec<Block> {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

    let line_of = |offset: usize| text[..offset].matches('\n').count() + 1;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM;
    let mut blocks = Vec::new();
    let mut heading = String::new();
    let mut containers = 0usize; // block quotes and list items around the current event
    let mut open: Option<(String, usize, std::ops::Range<usize>)> = None; // info, fence line, range
    let mut body = String::new();
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item) => containers += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) => containers -= 1,
            // A section's heading, as written (code spans and all), outside quotes and lists.
            Event::Start(Tag::Heading { .. }) if containers == 0 => {
                let first = text[range].lines().next().unwrap_or("").trim();
                heading = first
                    .trim_start_matches('#')
                    .trim()
                    .trim_end_matches('#')
                    .trim()
                    .to_string();
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                open = Some((info.to_string(), line_of(range.start), range));
                body.clear();
            }
            Event::Text(t) if open.is_some() => body.push_str(&t),
            Event::End(TagEnd::CodeBlock) => {
                let Some((info, fence_line, range)) = open.take() else {
                    continue;
                };
                if !closed(&text[range]) {
                    errors.push(format!(
                        "{path}:{fence_line} ({heading}): the fence opened here (`{info}`) is never closed"
                    ));
                }
                let text = body.strip_suffix('\n').unwrap_or(&body).to_string();
                blocks.push(Block {
                    path: path.to_string(),
                    heading: heading.clone(),
                    fence_line,
                    body_start: fence_line + 1,
                    rust: is_rust(&info),
                    info,
                    text,
                });
            }
            _ => {}
        }
    }
    blocks
}

/// Whether a fenced block's source ends with a closing fence: its last line, past any quote
/// markers and indentation, is a run of the opening fence's character at least as long.
fn closed(source: &str) -> bool {
    let mut lines = source.trim_end_matches(['\n', '\r']).lines();
    let opening = lines.next().unwrap_or("").trim_start_matches([' ', '\t', '>']);
    let Some(last) = lines.last() else { return false };
    let Some(ch) = opening.chars().next() else { return false };
    let len = opening.chars().take_while(|c| *c == ch).count();
    let last = last.trim_start_matches([' ', '\t', '>']);
    let run = last.chars().take_while(|c| *c == ch).count();
    run >= len && last[run..].trim().is_empty()
}

/// Whether a fence's info string makes it Rust: any word `rust` or `rs` (in any case, words split
/// on spaces and commas, so `no_run,rust` and `Rust` count), or only rustdoc's own attributes
/// (`ignore`, `no_run`, …), which rustdoc treats as Rust.
fn is_rust(info: &str) -> bool {
    let words: Vec<String> = info
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.iter().any(|w| w == "rust" || w == "rs") {
        return true;
    }
    !words.is_empty() && words.iter().all(|w| RUSTDOC_ATTRIBUTES.contains(&w.as_str()))
}

fn parse_entries(table: &str) -> Vec<Entry> {
    let doc: toml::Table = table.parse().unwrap_or_else(|e| panic!("blocks.toml: {e}"));
    let list = doc.get("block").and_then(|b| b.as_array()).cloned().unwrap_or_default();
    let text = |t: &toml::Table, k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
    list.iter()
        .enumerate()
        .map(|(index, v)| {
            let t = v
                .as_table()
                .unwrap_or_else(|| panic!("blocks.toml entry {}: not a table", index + 1));
            for key in t.keys() {
                assert!(
                    [
                        "at", "heading", "first", "nth", "status", "context", "model", "group", "module", "target",
                        "type", "inputs", "return", "sync", "imports", "copy_of", "from", "through", "reason", "try",
                        "never",
                    ]
                    .contains(&key.as_str()),
                    "blocks.toml entry {}: unknown key `{key}`",
                    index + 1
                );
            }
            let copy_of = text(t, "copy_of")
                .map(|file| json!({ "file": file, "from": text(t, "from"), "through": text(t, "through") }));
            Entry {
                index,
                at: text(t, "at").unwrap_or_default(),
                heading: text(t, "heading").unwrap_or_default(),
                first: text(t, "first").unwrap_or_default(),
                nth: t
                    .get("nth")
                    .and_then(|v| v.as_integer())
                    .map_or(1, |n| n.max(1) as usize),
                status: text(t, "status").unwrap_or_else(|| "compiled".into()),
                context: text(t, "context"),
                model: text(t, "model"),
                group: text(t, "group"),
                module: text(t, "module"),
                target: text(t, "target").unwrap_or_else(|| "lib".into()),
                ty: text(t, "type"),
                inputs: text(t, "inputs").unwrap_or_default(),
                ret: text(t, "return"),
                sync: t.get("sync").and_then(|v| v.as_bool()).unwrap_or(false),
                imports: text(t, "imports"),
                copy_of,
                reason: text(t, "reason"),
                try_context: text(t, "try"),
                never: t.get("never").and_then(|v| v.as_bool()).unwrap_or(false),
            }
        })
        .collect()
}

fn check_entry(entry: &Entry, errors: &mut Vec<String>) {
    let at = format!(
        "blocks.toml entry {} ({}, {:?})",
        entry.index + 1,
        entry.at,
        entry.first
    );
    match entry.status.as_str() {
        "compiled" => match entry.context.as_deref() {
            None => errors.push(format!("{at}: a compiled block needs a `context`")),
            Some(c) => check_context(&at, c, "", entry, errors),
        },
        "illustrative" | "deferred" => {
            if entry.reason.is_none() {
                errors.push(format!("{at}: an exemption needs a `reason`"));
            }
            if entry.try_context.is_some() == entry.never {
                errors.push(format!(
                    "{at}: an exemption takes either `try = \"<context>\"` or `never = true`"
                ));
            }
            // A `try` is generated like a compiled block, so it needs what that context needs;
            // the starter is built by its own check, never tried here.
            match entry.try_context.as_deref() {
                Some("starter") => errors.push(format!(
                    "{at}: `try = \"starter\"` can't be tried; the starter check builds the guide's files"
                )),
                Some(c) => check_context(&at, c, " in `try`", entry, errors),
                None => {}
            }
        }
        other => errors.push(format!("{at}: unknown status `{other}`")),
    }
    if entry.imports.is_some()
        && (entry.context.as_deref() == Some("file") || entry.try_context.as_deref() == Some("file"))
    {
        errors.push(format!(
            "{at}: a `file` block gets nothing injected, `imports` included; the block writes its own `use`"
        ));
    }
    if let Some(model) = &entry.model
        && !MODELS.contains(&model.as_str())
    {
        errors.push(format!("{at}: unknown model `{model}`"));
    }
    if !TARGETS.contains(&entry.target.as_str()) {
        errors.push(format!("{at}: unknown target `{}`", entry.target));
    }
    if let Some(module) = &entry.module
        && !module
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        errors.push(format!("{at}: `module` is a module name (`{module}`)"));
    }
    if let Some(group) = &entry.group
        && !group.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        errors.push(format!("{at}: unknown group `{group}` (letters, digits and `_` only)"));
    }
}

/// What a block needs to be generated in `context` (a compiled one's, or the context its `try`
/// names).
fn check_context(at: &str, context: &str, how: &str, entry: &Entry, errors: &mut Vec<String>) {
    match context {
        c if !CONTEXTS.contains(&c) => errors.push(format!("{at}: unknown context `{c}`{how}")),
        c @ ("resource" | "fields" | "options") if entry.model.is_none() => {
            errors.push(format!("{at}: a `{c}` block needs a `model`{how}"));
        }
        "expr" if entry.ty.is_none() => errors.push(format!("{at}: an `expr` block needs a `type`{how}")),
        _ => {}
    }
}

/// One block's generated text, before the files are assembled.
struct Piece {
    block: usize,
    group: Option<(String, String)>,
    head: String,
    body: String,
    tail: String,
}

/// Wraps `block` in `context` for `target`'s file.
fn generate(
    pieces: &mut BTreeMap<String, Vec<Piece>>,
    index: usize,
    block: &Block,
    entry: &Entry,
    context: &str,
    target: &str,
) {
    let key = block.key();
    let model = entry.model.clone().unwrap_or_default();
    let marker = block.marker();
    let (open, close) = match context {
        "resource" | "fields" | "options" => {
            let head = format!(
                "pub struct {marker};\nimpl backroom::PanelMarker for {marker} {{ const ID: &'static str = \"doc-{}\"; }}\n#[backroom::resource]\nimpl ModelResource<{marker}> for {model} {{\n",
                key.replace('_', "-")
            );
            match context {
                "fields" => (
                    format!("{head}fn fields(f: &mut Fields<Self>) {{\n"),
                    "}\n}\n".to_string(),
                ),
                "options" => (
                    format!("{head}fn options(o: &mut Options<Self>) {{\n"),
                    "}\n}\n".to_string(),
                ),
                _ => (head, "}\n".to_string()),
            }
        }
        "panel" if block.first().starts_with('.') => (
            format!("pub fn b_{key}(panel: BackroomPanel) -> BackroomPanel {{\npanel\n"),
            "}\n".to_string(),
        ),
        "panel" => (format!("pub fn b_{key}() -> BackroomPanel {{\n"), "}\n".to_string()),
        "providers" => (
            format!("pub fn b_{key}(providers: &mut laravel::foundation::Providers) {{\n"),
            "}\n".to_string(),
        ),
        "expr" => (
            format!("pub fn b_{key}() -> {} {{\n", entry.ty.clone().unwrap_or_default()),
            "}\n".to_string(),
        ),
        "async" => {
            let asyncness = if entry.sync { "" } else { "async " };
            match &entry.ret {
                Some(ret) => (
                    format!("pub {asyncness}fn b_{key}({}) -> {ret} {{\n", entry.inputs),
                    "}\n".to_string(),
                ),
                None => (
                    format!(
                        "pub {asyncness}fn b_{key}({}) -> backroom::Result<()> {{\n",
                        entry.inputs
                    ),
                    "Ok(())\n}\n".to_string(),
                ),
            }
        }
        _ => (String::new(), String::new()),
    };
    let comment = format!("// {}:{} ({})\n", block.path, block.fence_line, block.heading);
    let group = entry
        .group
        .clone()
        .map(|g| (g, entry.module.clone().unwrap_or_default()));
    let imports = entry
        .imports
        .as_ref()
        .map(|i| format!("use {i};\n"))
        .unwrap_or_default();
    let (head, tail) = if group.is_some() {
        (format!("{comment}{open}"), format!("{close}{imports}"))
    } else {
        let prelude = if context == "file" {
            ""
        } else {
            "use crate::docs_prelude::*;\n"
        };
        let module = entry.module.clone().unwrap_or_else(|| format!("b_{key}"));
        (
            format!("{comment}{LINTS}\npub mod {module} {{\n{open}"),
            format!("{close}{prelude}{imports}}}\n"),
        )
    };
    let mut body = block.text.clone();
    body.push('\n');
    pieces.entry(format!("{target}.rs")).or_default().push(Piece {
        block: index,
        group,
        head,
        body,
        tail,
    });
}

/// Assembles one generated file: ungrouped blocks first, then one module per group (with a
/// nested module per `module`, which re-exports the fixture's module of that name so stubs the
/// guides never define stay reachable). Returns the text and, for each block, the first line of
/// its piece (wrapper included), of its body, and the last line of its piece.
fn assemble(pieces: &[Piece]) -> (String, Vec<(usize, usize, usize, usize)>) {
    let mut text = String::new();
    let mut lines = Vec::new();
    let push = |text: &mut String, piece: &Piece, lines: &mut Vec<(usize, usize, usize, usize)>| {
        let from = text.lines().count() + 1;
        text.push_str(&piece.head);
        let body = text.lines().count() + 1;
        text.push_str(&piece.body);
        text.push_str(&piece.tail);
        lines.push((piece.block, from, body, text.lines().count()));
    };
    for piece in pieces.iter().filter(|p| p.group.is_none()) {
        push(&mut text, piece, &mut lines);
    }
    let mut groups: BTreeMap<&str, BTreeMap<&str, Vec<&Piece>>> = BTreeMap::new();
    for piece in pieces {
        if let Some((group, module)) = &piece.group {
            groups.entry(group).or_default().entry(module).or_default().push(piece);
        }
    }
    for (group, modules) in groups {
        let _ = write!(
            text,
            "// group {group}\n{LINTS}\npub mod g_{group} {{\nuse crate::docs_prelude::*;\n"
        );
        for (module, members) in modules {
            if !module.is_empty() {
                let _ = write!(
                    text,
                    "pub mod {module} {{\npub use crate::fixture::{module}::*;\nuse crate::docs_prelude::*;\n"
                );
            }
            for piece in members {
                push(&mut text, piece, &mut lines);
            }
            if !module.is_empty() {
                text.push_str("}\n");
            }
        }
        text.push_str("}\n");
    }
    (text, lines)
}

/// The paths a compiled block defines at its top level (`name`, or `module::name`).
fn definitions(block: &Block, entry: &Entry) -> Vec<String> {
    let Ok(file) = syn::parse_file(&block.text) else {
        return Vec::new();
    };
    let prefix = match (&entry.group, &entry.module) {
        (Some(_), Some(module)) => format!("{module}::"),
        _ => String::new(),
    };
    file.items
        .iter()
        .filter_map(item_name)
        .map(|n| format!("{prefix}{n}"))
        .collect()
}

fn item_name(item: &syn::Item) -> Option<String> {
    Some(match item {
        syn::Item::Fn(f) => f.sig.ident.to_string(),
        syn::Item::Struct(s) => s.ident.to_string(),
        syn::Item::Enum(e) => e.ident.to_string(),
        syn::Item::Const(c) => c.ident.to_string(),
        syn::Item::Static(s) => s.ident.to_string(),
        syn::Item::Type(t) => t.ident.to_string(),
        syn::Item::Mod(m) => m.ident.to_string(),
        syn::Item::Trait(t) => t.ident.to_string(),
        syn::Item::Union(u) => u.ident.to_string(),
        _ => return None,
    })
}

/// The fixture's stubs: its top-level items, and the items of its top-level modules as
/// `module::name`.
fn stub_paths(fixture: &str) -> BTreeSet<String> {
    let file = syn::parse_file(fixture).expect("src/fixture.rs parses");
    let mut out = BTreeSet::new();
    for item in &file.items {
        if let syn::Item::Mod(m) = item
            && let Some((_, items)) = &m.content
        {
            for inner in items {
                if let Some(name) = item_name(inner) {
                    out.insert(format!("{}::{name}", m.ident));
                }
            }
        } else if let Some(name) = item_name(item) {
            out.insert(name);
        }
    }
    out
}

/// One compiled example per key of `backroom-macros/keywords.toml`: each key's `example` in an
/// action, a widget or an `#[input]` parameter, with the other keys it needs (`with`).
fn keyword_examples(root: &Path) -> String {
    let path = root.join("crates/backroom-macros/keywords.toml");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let doc: toml::Table = text.parse().unwrap_or_else(|e| panic!("keywords.toml: {e}"));
    let keys = |attribute: &str| -> Vec<toml::Table> {
        doc.get(attribute)
            .and_then(|a| a.get("key"))
            .and_then(|k| k.as_array())
            .unwrap_or_else(|| panic!("keywords.toml: no `[[{attribute}.key]]`"))
            .iter()
            .map(|k| k.as_table().expect("a key table").clone())
            .collect()
    };
    let field = |key: &toml::Table, name: &str| key.get(name).and_then(|v| v.as_str()).map(str::to_string);
    let mut out = String::from("// Generated by build.rs from crates/backroom-macros/keywords.toml.\n\n");
    for key in keys("action") {
        let name = field(&key, "key").expect("key");
        let mut args = Vec::new();
        if !["read_only", "mutating", "destructive"].contains(&name.as_str()) {
            args.push("mutating".to_string());
        }
        if name != "roles" {
            args.push("roles(\"admin\")".to_string());
        }
        args.push(field(&key, "example").expect("example"));
        args.extend(field(&key, "with"));
        let params = field(&key, "params").unwrap_or_else(|| "_orders: Targets<Order>, _input: KeywordInput".into());
        out += &format!(
            "#[backroom::action({})]\npub async fn action_{name}({params}) -> backroom::Result<ActionResponse> {{\n    todo!()\n}}\n\n",
            args.join(", ")
        );
    }
    for key in keys("widget") {
        let name = field(&key, "key").expect("key");
        let mut args = Vec::new();
        if name != "roles" {
            args.push("roles(\"admin\")".to_string());
        }
        args.push(field(&key, "example").expect("example"));
        args.extend(field(&key, "with"));
        let params = field(&key, "params").unwrap_or_else(|| "_ctx: &AdminContext, _q: WidgetQuery".into());
        let returns = field(&key, "returns").unwrap_or_else(|| "ValueCard".into());
        out += &format!(
            "#[backroom::widget({})]\npub async fn widget_{name}({params}) -> backroom::Result<{returns}> {{\n    todo!()\n}}\n\n",
            args.join(", ")
        );
    }
    for key in keys("input") {
        let name = field(&key, "key").expect("key");
        let example = field(&key, "example").expect("example");
        let param = field(&key, "params").unwrap_or_else(|| format!("#[input({example})] _value: String"));
        out += &format!(
            "#[backroom::action(mutating, roles(\"admin\"))]\npub async fn input_{name}(_orders: Targets<Order>, {param}) -> backroom::Result<ActionResponse> {{\n    todo!()\n}}\n\n"
        );
    }
    out
}

fn write_if_changed(path: &Path, text: &str) {
    if fs::read_to_string(path).ok().as_deref() != Some(text) {
        fs::write(path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
    }
}
