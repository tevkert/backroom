//! `backroom:extension`: an element on the extension kit and its test, the extension's entry
//! module, the kit's synced copy and a `jsconfig.json`.
//!
//! The extension's own directory holds only what the browser loads: `laravel::embed!` serves every
//! script under it. The test and the kit's copy go in `_tests/` and `_kit/` beside it, which no
//! extension id can name (an id starts with a lowercase letter).

use std::io;
use std::path::{Path, PathBuf};

use crate::skills::{self, SyncReport};

/// Which body a screen replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Index,
    Detail,
    /// The create and edit forms' body: a form element whose binding is the whole form.
    Form,
}

/// An element's seam, which picks its template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Field,
    Widget,
    Page,
    Shell,
    Display,
    /// A form element: a panel's or an untitled group's fields, edited as one control.
    Form,
    Screen(Mode),
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::Widget => "widget",
            Self::Page => "page",
            Self::Shell => "shell",
            Self::Display => "display",
            Self::Form => "form",
            Self::Screen(_) => "screen",
        }
    }

    /// A form element or a screen loads lazily, from an entry module of its own.
    pub(crate) fn lazy(self) -> bool {
        matches!(self, Self::Form | Self::Screen(_))
    }

    fn element(self) -> &'static str {
        match self {
            Self::Field => include_str!("templates/field.js"),
            Self::Widget => include_str!("templates/widget.js"),
            Self::Page => include_str!("templates/page.js"),
            Self::Shell => include_str!("templates/shell.js"),
            Self::Display => include_str!("templates/display.js"),
            Self::Form | Self::Screen(Mode::Form) => include_str!("templates/form.js"),
            Self::Screen(Mode::Index) => include_str!("templates/screen-index.js"),
            Self::Screen(Mode::Detail) => include_str!("templates/screen-detail.js"),
        }
    }

    fn test(self) -> &'static str {
        match self {
            Self::Field => include_str!("templates/field.test.mjs"),
            Self::Widget => include_str!("templates/widget.test.mjs"),
            Self::Page => include_str!("templates/page.test.mjs"),
            Self::Shell => include_str!("templates/shell.test.mjs"),
            Self::Display => include_str!("templates/display.test.mjs"),
            Self::Form | Self::Screen(Mode::Form) => include_str!("templates/form.test.mjs"),
            Self::Screen(Mode::Index) => include_str!("templates/screen-index.test.mjs"),
            Self::Screen(Mode::Detail) => include_str!("templates/screen-detail.test.mjs"),
        }
    }

    /// The form template's own words: what the element is, the typing line its spec takes after
    /// `--types`, and the binding its test mounts it under.
    fn form_words(self) -> (&'static str, &'static str, &'static str) {
        if self == Self::Screen(Mode::Form) {
            (
                "create and edit screen, the body of a resource's create and edit forms (`s.create(..)`, `s.edit(..)`),",
                "/** @typedef {import('../_types/<panel>/<resource>.js').FormSpec} Spec */\n\
                 // (`CreateSpec` or `EditSpec` in place of `FormSpec` for an element on one of the two forms.)",
                "null",
            )
        } else {
            (
                "form element, for a panel or an untitled group of a resource's form (`.form_element(..)`),",
                "/** @typedef {import('../_types/<panel>/<resource>.js').BindingSpecs['<panel or group>']} Spec */",
                "'Details'",
            )
        }
    }
}

const KINDS: &str = "`field`, `widget`, `page`, `shell`, `display`, `form` or `screen`";

const JSCONFIG: &str = include_str!("templates/jsconfig.json");

/// Where the kit's files sit in the distribution: `_kit/` holds the kit and every authoring file
/// in this directory.
const KIT_SOURCE_DIR: &str = "kit/v1/";

/// The kit's copy kept under `_kit/`.
pub(crate) const KIT_DIR: &str = "_kit";

/// The generated tests' directory.
const TESTS_DIR: &str = "_tests";

/// What the generator was asked for, checked.
#[derive(Debug, Clone)]
pub(crate) struct Names {
    pub(crate) tag: String,
    pub(crate) id: String,
    pub(crate) kind: Kind,
}

/// The kind `--kind` and `--mode` name, with the message a bad pair exits with.
pub(crate) fn kind(kind: Option<&str>, mode: Option<&str>) -> Result<Kind, String> {
    let kind = match kind {
        None => return Err(format!("Give `--kind {}.", &KINDS[1..])),
        Some("field") => Kind::Field,
        Some("widget") => Kind::Widget,
        Some("page") => Kind::Page,
        Some("shell") => Kind::Shell,
        Some("display") => Kind::Display,
        Some("form") => Kind::Form,
        Some("screen") => {
            return match mode {
                None => Err("Give `--mode index`, `detail` or `form`.".to_owned()),
                Some("index") => Ok(Kind::Screen(Mode::Index)),
                Some("detail") => Ok(Kind::Screen(Mode::Detail)),
                Some("form") => Ok(Kind::Screen(Mode::Form)),
                Some(other) => Err(format!("`--mode {other}` isn't one of `index`, `detail` or `form`.")),
            };
        }
        Some(name) => return Err(format!("`--kind {name}` isn't one of {KINDS}.")),
    };
    if mode.is_some() {
        return Err("`--mode` goes with `--kind screen`.".to_owned());
    }
    Ok(kind)
}

/// Checks the tag, the kind and the extension id (by default the tag's part before its first
/// `-`), with the message a bad one exits with.
pub(crate) fn names(
    tag: &str,
    kind: Option<&str>,
    mode: Option<&str>,
    extension: Option<&str>,
) -> Result<Names, String> {
    if let Some(problem) = crate::extension::tag_problem(tag) {
        return Err(format!("The tag `{tag}` {problem}."));
    }
    let kind = self::kind(kind, mode)?;
    let id = extension.unwrap_or_else(|| tag.split('-').next().unwrap_or(tag));
    if !crate::extension::valid_id(id) {
        return Err(format!(
            "The extension id `{id}` isn't valid: a lowercase letter, then at most 31 lowercase letters, digits or `-`."
        ));
    }
    if !tag.starts_with(&format!("{id}-")) {
        return Err(format!("The tag `{tag}` must start with its extension's id: `{id}-`."));
    }
    Ok(Names {
        tag: tag.to_owned(),
        id: id.to_owned(),
        kind,
    })
}

/// Why the kit can't be copied.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KitError {
    /// This binary was built without the bundle (`npm run build` in `ui/` builds it), or with a
    /// manifest this backroom can't read.
    NotBuilt,
    /// The manifest names a file the generator won't write.
    Invalid(String),
}

/// The kit's files for `_kit/`, each stamped with the crate's version: the kit module and every
/// authoring file beside it, as the embedded distribution manifest lists them.
pub(crate) fn kit_files() -> Result<Vec<(String, Vec<u8>, bool)>, KitError> {
    let manifest = crate::distribution::embedded().ok_or(KitError::NotBuilt)?;
    let sources = kit_sources(&manifest).map_err(KitError::Invalid)?;
    let dist = crate::http::spa::dist();
    sources
        .into_iter()
        .map(|(name, path)| {
            let built = dist.get(&path).ok_or(KitError::NotBuilt)?;
            let mut bytes = format!(
                "// backroom-kit-version: {} (managed by backroom:extension; edits are overwritten)\n",
                skills::VERSION
            )
            .into_bytes();
            bytes.extend_from_slice(built);
            Ok((name, bytes, false))
        })
        .collect()
}

/// `(name in _kit/, path in the crate's dist/)` for the manifest's kit and each authoring file in
/// the kit's directory. Every name must be a plain file name, checked before anything is written,
/// so a manifest can never make the generator write outside `_kit/`.
fn kit_sources(manifest: &crate::distribution::Manifest) -> Result<Vec<(String, String)>, String> {
    use crate::distribution::{FileEntry, crate_path};
    let authoring = manifest.files.iter().filter_map(|file| match file {
        FileEntry::Authoring { path, .. } => Some(path.as_str()),
        _ => None,
    });
    let mut sources = Vec::new();
    for path in std::iter::once(manifest.entries.kit.as_str()).chain(authoring) {
        let Some(in_dist) = crate_path(path) else {
            return Err(format!("`{path}` isn't a public or authoring file"));
        };
        let Some(name) = in_dist.strip_prefix(KIT_SOURCE_DIR) else {
            if path == manifest.entries.kit {
                return Err(format!("the kit `{path}` isn't in `{KIT_SOURCE_DIR}`"));
            }
            continue;
        };
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) || name.contains("..") {
            return Err(format!("`{path}` isn't a plain file name in `{KIT_SOURCE_DIR}`"));
        }
        if sources.iter().any(|(known, _)| known == name) {
            return Err(format!("`{name}` is listed twice"));
        }
        sources.push((name.to_owned(), in_dist.to_owned()));
    }
    Ok(sources)
}

/// Brings `<dir>/_kit/` in line with `kit`, or (`check_only`) reports what differs.
pub(crate) fn sync_kit(dir: &Path, kit: &[(String, Vec<u8>, bool)], check_only: bool) -> io::Result<SyncReport> {
    skills::sync_files(&dir.join(KIT_DIR), kit, check_only)
}

/// What a run did to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Created,
    Updated,
    Unchanged,
    /// An existing file the generator never rewrites (`jsconfig.json`).
    Kept,
}

impl Change {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Created => "created  ",
            Self::Updated => "updated  ",
            Self::Unchanged => "unchanged",
            Self::Kept => "kept     ",
        }
    }
}

/// A run's outcome.
#[derive(Debug)]
pub(crate) enum Generated {
    /// These files exist already; nothing was written.
    Refused(Vec<PathBuf>),
    Written {
        files: Vec<(Change, PathBuf)>,
        /// The entry module existed: its `import` line is the author's to add (or, for a lazy
        /// element, never to add).
        entry: Option<PathBuf>,
    },
}

/// Writes the element, its test, the entry when missing, the kit's copy and `jsconfig.json` when
/// missing, after checking that neither the element nor the test exists.
pub(crate) fn generate(dir: &Path, names: &Names, kit: &[(String, Vec<u8>, bool)]) -> io::Result<Generated> {
    let element = dir.join(&names.id).join(format!("{}.js", names.tag));
    let test = dir.join(TESTS_DIR).join(format!("{}.test.mjs", names.tag));
    let existing: Vec<PathBuf> = [&element, &test]
        .into_iter()
        .filter(|path| path.exists())
        .cloned()
        .collect();
    if !existing.is_empty() {
        return Ok(Generated::Refused(existing));
    }

    let mut files = Vec::new();
    write_new(&element, &fill(names.kind.element(), names))?;
    files.push((Change::Created, element));
    write_new(&test, &fill(names.kind.test(), names))?;
    files.push((Change::Created, test));

    // A lazy element is an entry of its own: the eager entry must never import it.
    let entry = dir.join(&names.id).join(format!("{}.js", names.id));
    let existed = entry.exists();
    if !existed && !names.kind.lazy() {
        write_new(&entry, &format!("import './{}.js'\n", names.tag))?;
        files.push((Change::Created, entry.clone()));
    }

    let report = sync_kit(dir, kit, false)?;
    files.extend(report.created.into_iter().map(|path| (Change::Created, path)));
    files.extend(report.updated.into_iter().map(|path| (Change::Updated, path)));
    files.extend(report.unchanged.into_iter().map(|path| (Change::Unchanged, path)));

    let jsconfig = dir.join("jsconfig.json");
    if jsconfig.exists() {
        files.push((Change::Kept, jsconfig));
    } else {
        write_new(&jsconfig, JSCONFIG)?;
        files.push((Change::Created, jsconfig));
    }

    Ok(Generated::Written {
        files,
        entry: existed.then_some(entry),
    })
}

/// Creates `path` (and its directory); fails if it exists.
fn write_new(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| io::Error::new(error.kind(), format!("writing `{}`: {error}", path.display())))?;
    file.write_all(contents.as_bytes())
}

/// `template` with `{{tag}}`, `{{id}}`, `{{class}}` and `{{kind}}` (and the form template's
/// `{{what}}`, `{{alias}}` and `{{binding}}`) filled in one pass, so a value is never read as a
/// placeholder.
fn fill(template: &str, names: &Names) -> String {
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let value = after.find("}}").and_then(|end| {
            let value = match &after[..end] {
                "tag" => names.tag.clone(),
                "id" => names.id.clone(),
                "class" => class_name(&names.tag),
                "kind" => names.kind.name().to_owned(),
                "what" => names.kind.form_words().0.to_owned(),
                "alias" => names.kind.form_words().1.to_owned(),
                "binding" => names.kind.form_words().2.to_owned(),
                _ => return None,
            };
            Some((value, end))
        });
        match value {
            Some((value, end)) => {
                out.push_str(&value);
                rest = &after[end + 2..];
            }
            None => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `acme-star-rating` → `AcmeStarRating`.
fn class_name(tag: &str) -> String {
    tag.split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// The registration to add: the extension, the seam's line, `build.rs`'s line and how to run the
/// test.
pub(crate) fn instructions(names: &Names) -> Vec<String> {
    let Names { tag, id, kind } = names;
    if kind.lazy() {
        return lazy_instructions(names);
    }
    let register = if *kind == Kind::Shell {
        "shell_element"
    } else {
        "element"
    };
    let mut lines = vec![
        "Register the extension on the panel (or add the element to it):".to_owned(),
        format!(
            "    Extension::new(\"{id}\", laravel::embed!(\"extensions/{id}\")).abi(1).module(\"{id}.js\").{register}(\"{tag}\")"
        ),
    ];
    match kind {
        Kind::Field => lines.extend([
            "Use it for a field:".to_owned(),
            format!("    f.field(Model::column).element(\"{tag}\")"),
        ]),
        Kind::Widget => lines.extend([
            "Use it for a widget:".to_owned(),
            format!("    #[backroom::widget(element = \"{tag}\")]"),
        ]),
        Kind::Page => lines.extend([
            "Use it for a page:".to_owned(),
            format!("    Page::new(\"<id>\", \"<title>\").element(\"{tag}\")"),
        ]),
        Kind::Display => lines.extend([
            "Show a field's or a computed field's value with it:".to_owned(),
            format!("    f.field(Model::column).display_element(\"{tag}\")"),
            format!("    f.computed(\"name\", (Model::column,), compute).display_element(\"{tag}\")"),
        ]),
        Kind::Shell | Kind::Form | Kind::Screen(_) => {}
    }
    lines.extend([
        "So a new or removed file rebuilds the embed, `build.rs` says:".to_owned(),
        "    println!(\"cargo::rerun-if-changed=extensions\");".to_owned(),
        "Run the test (Node 22.15 or later):".to_owned(),
        "    npm i -D jsdom".to_owned(),
        "    node --test \"extensions/_tests/*.test.mjs\"".to_owned(),
    ]);
    lines
}

/// A form element's or a screen's registration: a lazy module, how several share one, the
/// binding or the screen, `build.rs`'s line, the test and the types.
fn lazy_instructions(names: &Names) -> Vec<String> {
    let Names { tag, id, kind } = names;
    let mut lines = vec![
        "Register the extension on the panel (a lazy module loads when a form or a screen needs it):".to_owned(),
        format!(
            "    Extension::new(\"{id}\", laravel::embed!(\"extensions/{id}\")).abi(1).lazy_module(\"{tag}.js\", [\"{tag}\"])"
        ),
        format!(
            "An extension has at most {} entry modules, eager and lazy together, so several elements usually share \
             one lazy module that imports each element's file:",
            crate::extension::MAX_MODULES
        ),
        format!("    .lazy_module(\"{id}-forms.js\", [\"{tag}\", \"{id}-other\"])"),
        "An extension with only lazy modules declares no `.element(..)`.".to_owned(),
    ];
    match kind {
        Kind::Form => lines.extend([
            "Bind it to a panel or an untitled group of a resource's form:".to_owned(),
            format!("    f.panel(\"Pricing\", |f| {{ f.field(Model::price); }}).form_element(\"{tag}\")"),
            format!("    f.group(\"prices\", |f| {{ f.field(Model::price); }}).form_element(\"{tag}\")"),
        ]),
        Kind::Screen(Mode::Index) => lines.extend([
            "Make it a resource's list body (the fields it draws):".to_owned(),
            format!("    o.screens(|s| {{ s.index(\"{tag}\", (Model::a, Model::b)); }});"),
        ]),
        Kind::Screen(Mode::Detail) => lines.extend([
            "Make it a resource's record body:".to_owned(),
            format!("    o.screens(|s| {{ s.detail(\"{tag}\"); }});"),
        ]),
        _ => lines.extend([
            "Make it a resource's create and edit body (the fields it edits):".to_owned(),
            format!("    o.screens(|s| {{ s.create(\"{tag}\", (Model::a, Model::b)); s.edit(\"{tag}\", (Model::a, Model::b)); }});"),
        ]),
    }
    lines.extend([
        "So a new or removed file rebuilds the embed, `build.rs` says:".to_owned(),
        "    println!(\"cargo::rerun-if-changed=extensions\");".to_owned(),
        "Run the test (Node 22.15 or later):".to_owned(),
        "    npm i -D jsdom".to_owned(),
        "    node --test \"extensions/_tests/*.test.mjs\"".to_owned(),
        "Types for the resource (add `--panel <id>` when the app has several panels):".to_owned(),
        "    backroom:extension --types <resource>".to_owned(),
    ]);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tag: &str) -> Names {
        Names {
            tag: tag.to_owned(),
            id: "acme".to_owned(),
            kind: Kind::Widget,
        }
    }

    #[test]
    fn placeholders_fill_in_one_pass() {
        assert_eq!(
            fill(
                "{{tag}} {{id}} {{class}} {{kind}} {{other}} {{",
                &names("acme-star-rating")
            ),
            "acme-star-rating acme AcmeStarRating widget {{other}} {{"
        );
        // A value holding a placeholder's spelling stays as it is.
        assert_eq!(
            fill(
                "{{id}}{{tag}}",
                &Names {
                    id: "{{tag}}".to_owned(),
                    ..names("acme-x")
                }
            ),
            "{{tag}}acme-x"
        );
    }

    /// A manifest with the kit and `authoring` as its authoring files.
    fn manifest_with(kit: &str, authoring: &[&str]) -> crate::distribution::Manifest {
        let sha = "0".repeat(64);
        let mut files: Vec<serde_json::Value> = authoring
            .iter()
            .map(|path| serde_json::json!({ "role": "authoring", "path": path, "size": 0, "sha256": sha, "id": &sha[..16] }))
            .collect();
        files.push(serde_json::json!({ "role": "authoring", "path": "authoring/other/x.d.ts", "size": 0, "sha256": sha, "id": &sha[..16] }));
        serde_json::from_value(serde_json::json!({
            "format": 1, "name": "backroom-ui", "version": "0", "digest": format!("sha256:{sha}"),
            "assetPrefix": "/vendor/backroom",
            "protocol": { "contract": format!("sha256:{sha}"), "bootstrapElement": "b", "kitAbi": 1, "modules": {} },
            "entries": {
                "script": "public/app/app.js", "preload": [], "stylesheet": "public/app/app.css", "fonts": [], "kit": kit,
                "harness": "authoring/kit/v1/testing.js", "declarations": [],
                "snippets": { "theme": "embed/theme.js", "schemaPrefetch": "embed/schema-prefetch.js", "shellExample": "embed/shell.example.html" },
                "catalog": "embed/lang/en.json", "checker": "embed/dist-check.mjs",
                "notices": { "path": "public/app/THIRD-PARTY-NOTICES.txt", "components": [] }
            },
            "files": files
        }))
        .unwrap()
    }

    /// `_kit/` gets the kit and the authoring files beside it, by plain name; a manifest naming a
    /// path that would leave `_kit/` is refused as a whole.
    #[test]
    fn the_kit_comes_from_the_manifest_by_plain_names() {
        let sources = kit_sources(&manifest_with(
            "public/kit/v1/kit.js",
            &["authoring/kit/v1/testing.js", "authoring/kit/v1/abi.d.ts"],
        ))
        .unwrap();
        assert_eq!(
            sources,
            [
                ("kit.js".to_owned(), "kit/v1/kit.js".to_owned()),
                ("testing.js".to_owned(), "kit/v1/testing.js".to_owned()),
                ("abi.d.ts".to_owned(), "kit/v1/abi.d.ts".to_owned()),
            ]
        );
        for bad in [
            "authoring/kit/v1/../x.js",
            "authoring/kit/v1/sub/x.js",
            "authoring/kit/v1/.hidden",
            "authoring/kit/v1/a\\b.js",
        ] {
            let refused = kit_sources(&manifest_with("public/kit/v1/kit.js", &[bad]));
            assert!(refused.is_err(), "{bad}: {refused:?}");
        }
        assert!(kit_sources(&manifest_with("public/app/kit.js", &[])).is_err());
        assert!(kit_sources(&manifest_with("embed/kit.js", &[])).is_err());
    }
}
