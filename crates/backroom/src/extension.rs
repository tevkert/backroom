//! extensions. An [`Extension`] is the app's own JavaScript (Custom Elements) and CSS,
//! embedded with `laravel::embed!`, which a panel serves from `/vendor/backroom/ext/{panel}/{ext}/`
//! and loads with the page nonce. Fields, action inputs, widgets and pages name a declared element
//! with `.element("…")`; the SPA mounts it in place of its built-in UI and falls back to that UI
//! while the element is undefined or broken.
//!
//! An extension is trusted code: it runs in the panel's origin with the viewer's session. The kernel
//! still authorizes every byte it reads or writes.

use std::sync::Arc;

use laravel::embed::Embedded;

use crate::boot::{ExtensionCheckContext, Problems};

/// A boot check an app adds with [`Extension::check`].
pub(crate) type CheckHook = Arc<dyn Fn(&ExtensionCheckContext<'_>, &mut Problems) + Send + Sync>;

/// The ABI version this backroom speaks.
pub const ABI: u32 = 1;

pub(crate) const MAX_MODULES: usize = 4;
pub(crate) const MAX_STYLESHEETS: usize = 4;
pub(crate) const MAX_TAGS: usize = 32;
/// Shell elements mount on every screen, so a panel has at most four.
pub(crate) const MAX_SHELL: usize = 4;
const MAX_PATH: usize = 256;
const MAX_TAG: usize = 64;
const MAX_ID: usize = 32;

/// The eight names the HTML spec reserves for itself.
const RESERVED_TAGS: [&str; 8] = [
    "annotation-xml",
    "color-profile",
    "font-face",
    "font-face-src",
    "font-face-uri",
    "font-face-format",
    "font-face-name",
    "missing-glyph",
];

/// An extension: embedded ES modules and stylesheets that define Custom Elements.
///
/// ```ignore
/// let geo = Extension::new("geo", laravel::embed!("extensions/geo"))
///     .abi(1)
///     .module("geo.js")
///     .stylesheet("geo.css")
///     .element("geo-picker");
/// BackroomPanel::new("Shop").extension(geo)
/// ```
#[derive(Clone)]
pub struct Extension {
    pub(crate) id: String,
    pub(crate) files: Embedded,
    pub(crate) abi: Option<u32>,
    pub(crate) modules: Vec<String>,
    /// Entry modules the SPA loads only when a form needs one of their elements.
    pub(crate) lazy_modules: Vec<LazyModule>,
    pub(crate) stylesheets: Vec<String>,
    pub(crate) tags: Vec<DeclaredTag>,
    /// The app's boot checks, in the order they were added.
    pub(crate) checks: Vec<CheckHook>,
}

impl std::fmt::Debug for Extension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extension")
            .field("id", &self.id)
            .field("files", &self.files)
            .field("abi", &self.abi)
            .field("modules", &self.modules)
            .field("lazy_modules", &self.lazy_modules)
            .field("stylesheets", &self.stylesheets)
            .field("tags", &self.tags)
            .field("checks", &self.checks.len())
            .finish()
    }
}

/// A declared tag and what may use it.
#[derive(Clone, Debug)]
pub(crate) struct DeclaredTag {
    pub(crate) tag: String,
    pub(crate) kind: TagKind,
    /// The lazy entry module that defines it, when one does.
    pub(crate) lazy: Option<String>,
}

/// An entry module the shell doesn't load: the SPA loads it when a form needs one of `tags`.
#[derive(Clone, Debug)]
pub(crate) struct LazyModule {
    pub(crate) path: String,
    pub(crate) tags: Vec<String>,
}

/// What a declared tag is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TagKind {
    /// A field, action input, widget or page element (`.element(tag)`).
    Seam,
    /// A shell element, mounted once per signed-in screen (`.shell_element(tag)`). `roles` is
    /// `None` for every signed-in human, or the roles that see it (`.shell_element_for`).
    Shell { roles: Option<Vec<String>> },
}

impl Extension {
    /// An extension `id` (`[a-z][a-z0-9-]{0,31}`) over `files`, from `laravel::embed!("dir")`.
    #[must_use]
    pub fn new(id: impl Into<String>, files: Embedded) -> Self {
        Self {
            id: id.into(),
            files,
            abi: None,
            modules: Vec::new(),
            lazy_modules: Vec::new(),
            stylesheets: Vec::new(),
            tags: Vec::new(),
            checks: Vec::new(),
        }
    }

    /// The ABI version the extension is written against. Required; `1` is the only one.
    #[must_use]
    pub fn abi(mut self, version: u32) -> Self {
        self.abi = Some(version);
        self
    }

    /// An entry module (`.js` / `.mjs`), loaded on every page of the panel (repeatable; at most 4
    /// entries, eager and lazy together). Never import an entry, eager or lazy, from another
    /// module: it loads again under another URL and runs twice. Share code through a module that
    /// isn't an entry.
    #[must_use]
    pub fn module(mut self, path: impl Into<String>) -> Self {
        self.modules.push(path.into());
        self
    }

    /// An entry module (`.js` / `.mjs`) the shell doesn't load: the SPA loads it, once per page
    /// and with the page's nonce, when a create or edit form uses one of `tags` as its
    /// `.form_element(..)`, so other pages never download it. It declares `tags` (named
    /// `<id>-…`), which only form elements may use. Eager and lazy entries count together (at most
    /// 4); never import an entry from another module.
    ///
    /// ```ignore
    /// Extension::new("shop", laravel::embed!("extensions/shop"))
    ///     .abi(1)
    ///     .lazy_module("pricing.js", ["shop-pricing"])
    /// ```
    #[must_use]
    pub fn lazy_module<I, S>(mut self, path: impl Into<String>, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let path = path.into();
        let tags: Vec<String> = tags.into_iter().map(Into::into).collect();
        for tag in &tags {
            self.tags.push(DeclaredTag {
                tag: tag.clone(),
                kind: TagKind::Seam,
                lazy: Some(path.clone()),
            });
        }
        self.lazy_modules.push(LazyModule { path, tags });
        self
    }

    /// A stylesheet (`.css`) the extension's elements adopt in their shadow roots, through
    /// `host.stylesheets` (repeatable, at most 4).
    #[must_use]
    pub fn stylesheet(mut self, path: impl Into<String>) -> Self {
        self.stylesheets.push(path.into());
        self
    }

    /// A Custom Element the modules define, named `<id>-…`, that fields, action inputs, widgets and
    /// pages may use with `.element(tag)` (at most 32 per extension).
    #[must_use]
    pub fn element(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(DeclaredTag {
            tag: tag.into(),
            kind: TagKind::Seam,
            lazy: None,
        });
        self
    }

    /// A Custom Element the modules define, named `<id>-…`, that backroom mounts once on every
    /// signed-in screen, outside the page (a tour, a copilot). It survives navigation and remounts
    /// when the viewer's authorization revision changes. Every signed-in human gets it;
    /// non-human actors (agents, services) never do.
    #[must_use]
    pub fn shell_element(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(DeclaredTag {
            tag: tag.into(),
            kind: TagKind::Shell { roles: None },
            lazy: None,
        });
        self
    }

    /// [`shell_element`](Self::shell_element) for people holding any of `roles` only. This
    /// decides what the SPA mounts and is **not authorization**: the module is public, and
    /// everything the element reads goes through the kernel's checks.
    #[must_use]
    pub fn shell_element_for<I, S>(mut self, tag: impl Into<String>, roles: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut folded: Vec<String> = Vec::new();
        for role in roles {
            let role = role.into();
            if !folded.contains(&role) {
                folded.push(role);
            }
        }
        self.tags.push(DeclaredTag {
            tag: tag.into(),
            kind: TagKind::Shell { roles: Some(folded) },
            lazy: None,
        });
        self
    }

    /// A boot check of your own, run once for each panel the extension is on, after the panel's
    /// own checks: `cx` names the panel's resources, pages and widgets, and each problem you push
    /// is listed under ``extension `id` ``. Calling it again adds another check. It doesn't run
    /// when the extension's own declaration (id, ABI, files, tags) or the panel's resources or
    /// pages already failed. Read only the configuration here, never the database.
    ///
    /// ```ignore
    /// Extension::new("tour", laravel::embed!("extensions/tour"))
    ///     .abi(1)
    ///     .check(|cx, problems| {
    ///         if !cx.resources().contains(&"orders") {
    ///             problems.push("tour", "the tour points at `orders`, which this panel doesn't have");
    ///         }
    ///     })
    /// ```
    #[must_use]
    pub fn check(mut self, hook: impl Fn(&ExtensionCheckContext<'_>, &mut Problems) + Send + Sync + 'static) -> Self {
        self.checks.push(Arc::new(hook));
        self
    }

    /// The extension's id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn file(&self, path: &str) -> Option<&'static [u8]> {
        self.files.get(path)
    }
}

/// A missing tag reference.
#[derive(Debug)]
pub(crate) enum Missing {
    Undeclared,
    /// The tag is a shell element, declared by this extension.
    WrongKind {
        extension: String,
    },
}

/// The declared tag `tag` on this panel, when a seam may use it.
pub(crate) fn seam_tag<'a>(extensions: &'a [Extension], tag: &str) -> Result<&'a DeclaredTag, Missing> {
    let (extension, declared) = extensions
        .iter()
        .flat_map(|extension| extension.tags.iter().map(move |declared| (extension, declared)))
        .find(|(_, declared)| declared.tag == tag)
        .ok_or(Missing::Undeclared)?;
    match declared.kind {
        TagKind::Seam => Ok(declared),
        TagKind::Shell { .. } => Err(Missing::WrongKind {
            extension: extension.id.clone(),
        }),
    }
}

/// The panel's shell elements, in registration order, with who sees each.
pub(crate) fn shell_tags(extensions: &[Extension]) -> impl Iterator<Item = (&str, Option<&[String]>)> {
    extensions
        .iter()
        .flat_map(|extension| &extension.tags)
        .filter_map(|declared| match &declared.kind {
            TagKind::Shell { roles } => Some((declared.tag.as_str(), roles.as_deref())),
            TagKind::Seam => None,
        })
}

/// Whether `id` is a valid extension id: `[a-z][a-z0-9-]{0,31}`.
pub(crate) fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= MAX_ID
        && chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Why `tag` isn't a valid custom-element name, if it isn't. The macros repeat this
/// check at compile time.
#[must_use]
pub fn tag_problem(tag: &str) -> Option<&'static str> {
    if tag.len() > MAX_TAG {
        return Some("is longer than 64 bytes");
    }
    let mut chars = tag.chars();
    if !chars.next().is_some_and(|first| first.is_ascii_lowercase()) {
        return Some("must start with a lowercase letter");
    }
    if !tag
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some("may use only lowercase letters, digits and `-`");
    }
    if !tag.contains('-') {
        return Some("needs a `-`, as every custom element name does");
    }
    if RESERVED_TAGS.contains(&tag) {
        return Some("is a name HTML reserves");
    }
    None
}

/// Why `path` can't be an extension file path, if it can't: laravel's plain-path
/// rule (no empty or dot-leading segment, no `\` or `:`), then `[A-Za-z0-9._/-]` only, no leading
/// `/`, at most 256 bytes. Such a path needs no URL-encoding.
pub(crate) fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() || path.len() > MAX_PATH {
        return Some("takes 1 to 256 bytes");
    }
    if !path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Some("may use only letters, digits, `.`, `_`, `-` and `/`");
    }
    if !is_plain_path(path) {
        return Some("must be a plain relative path (no empty, `.` or `..` segment, no leading `/`)");
    }
    None
}

/// laravel's `embed::is_plain_path`, which `laravel::embed` doesn't re-export.
pub(crate) fn is_plain_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']))
}

/// Whether `path` names a servable extension file type.
pub(crate) fn is_module(path: &str) -> bool {
    path.ends_with(".js") || path.ends_with(".mjs")
}

/// The first of [`check_all`]'s problems.
#[cfg(test)]
pub(crate) fn check(extensions: &[Extension]) -> Result<(), String> {
    check_all(extensions)
        .into_iter()
        .next()
        .map_or(Ok(()), |(_, problem)| Err(problem))
}

/// The extensions' own boot checks: ids, ABI, files and tags, each extension's first problem
/// (with its index), then the shell-element cap (no index). The element references are checked
/// with the panel's resources and pages.
pub(crate) fn check_all(extensions: &[Extension]) -> Vec<(Option<usize>, String)> {
    let mut problems = Vec::new();
    for (index, extension) in extensions.iter().enumerate() {
        let one = || -> Result<(), String> {
            let id = &extension.id;
            if !valid_id(id) {
                return Err(format!(
                    "extension `{id}`: an id is 1 to 32 of `a-z`, `0-9` and `-`, starting with a letter"
                ));
            }
            if extensions[..index].iter().any(|other| &other.id == id) {
                return Err(format!("extension `{id}` is registered twice"));
            }
            match extension.abi {
                None => return Err(format!("extension `{id}`: declare the ABI version with `.abi(1)`")),
                Some(ABI) => {}
                Some(other) => {
                    return Err(format!(
                        "extension `{id}`: ABI {other} isn't supported; this backroom speaks ABI {ABI}"
                    ));
                }
            }
            check_files(extension)?;
            check_tags(extension, &extensions[..index])
        };
        if let Err(problem) = one() {
            problems.push((Some(index), problem));
        }
    }
    // The first shell element over the cap, in registration order, names its extension.
    let over = extensions
        .iter()
        .flat_map(|extension| {
            extension
                .tags
                .iter()
                .filter(|declared| matches!(declared.kind, TagKind::Shell { .. }))
                .map(move |declared| (&extension.id, &declared.tag))
        })
        .nth(MAX_SHELL);
    if let Some((id, tag)) = over {
        problems.push((
            None,
            format!(
                "extension `{id}`: shell element `{tag}` is the panel's {}th; at most {MAX_SHELL}, since \
                 each one mounts on every screen",
                MAX_SHELL + 1
            ),
        ));
    }
    problems
}

fn check_files(extension: &Extension) -> Result<(), String> {
    let id = &extension.id;
    if extension.modules.is_empty() && extension.lazy_modules.is_empty() {
        return Err(format!(
            "extension `{id}`: add an entry module with `.module(\"{id}.js\")` or `.lazy_module(..)`"
        ));
    }
    if extension.modules.len() + extension.lazy_modules.len() > MAX_MODULES {
        return Err(format!(
            "extension `{id}`: at most {MAX_MODULES} modules, eager and lazy together"
        ));
    }
    if extension.stylesheets.len() > MAX_STYLESHEETS {
        return Err(format!("extension `{id}`: at most {MAX_STYLESHEETS} stylesheets"));
    }
    let files = extension
        .modules
        .iter()
        .chain(extension.lazy_modules.iter().map(|lazy| &lazy.path))
        .map(|path| ("module", path))
        .chain(extension.stylesheets.iter().map(|path| ("stylesheet", path)));
    let mut seen: Vec<&str> = Vec::new();
    for (kind, path) in files {
        if let Some(problem) = path_problem(path) {
            return Err(format!("extension `{id}`: {kind} `{path}` {problem}"));
        }
        let suffix_ok = if kind == "module" {
            is_module(path)
        } else {
            path.ends_with(".css")
        };
        if !suffix_ok {
            let wanted = if kind == "module" { "`.js` or `.mjs`" } else { "`.css`" };
            return Err(format!("extension `{id}`: {kind} `{path}` must end in {wanted}"));
        }
        if seen.contains(&path.as_str()) {
            return Err(format!("extension `{id}`: `{path}` is listed twice"));
        }
        seen.push(path);
        if extension.file(path).is_none() {
            return Err(format!(
                "extension `{id}`: {kind} `{path}` isn't in its embedded files (a new file needs \
                 `cargo::rerun-if-changed` on the directory in the app's `build.rs`)"
            ));
        }
    }
    Ok(())
}

fn check_tags(extension: &Extension, earlier: &[Extension]) -> Result<(), String> {
    let id = &extension.id;
    if extension.tags.is_empty() || extension.tags.len() > MAX_TAGS {
        return Err(format!("extension `{id}`: declare 1 to {MAX_TAGS} elements"));
    }
    if let Some(lazy) = extension.lazy_modules.iter().find(|lazy| lazy.tags.is_empty()) {
        return Err(format!(
            "extension `{id}`: lazy module `{}` declares no element; name the elements it defines",
            lazy.path
        ));
    }
    // Nothing would define an element no entry loads.
    if extension.modules.is_empty()
        && let Some(declared) = extension.tags.iter().find(|declared| declared.lazy.is_none())
    {
        return Err(format!(
            "extension `{id}` declares element `{}` but has no eager module to define it; add an eager \
             `.module(..)` or declare it in `.lazy_module(..)`",
            declared.tag
        ));
    }
    let prefix = format!("{id}-");
    for (index, declared) in extension.tags.iter().enumerate() {
        let tag = &declared.tag;
        if let Some(problem) = tag_problem(tag) {
            return Err(format!("extension `{id}`: element `{tag}` {problem}"));
        }
        if !tag.starts_with(&prefix) {
            return Err(format!("extension `{id}`: element `{tag}` must start with `{prefix}`"));
        }
        if extension.tags[..index].iter().any(|other| &other.tag == tag) {
            return Err(format!("extension `{id}`: element `{tag}` is declared twice"));
        }
        // `shell_element_for` names at least one role, none of them blank.
        if let TagKind::Shell { roles: Some(roles) } = &declared.kind {
            if roles.is_empty() {
                return Err(format!(
                    "extension `{id}`: `shell_element_for(\"{tag}\", [])` names no role; use \
                     `shell_element(\"{tag}\")` for every viewer"
                ));
            }
            if roles.iter().any(|role| role.trim().is_empty()) {
                return Err(format!("extension `{id}`: shell element `{tag}` names an empty role"));
            }
        }
        // The prefix alone doesn't make tags unique (`geo` and `geo-map` may both declare
        // `geo-map-picker`).
        if let Some(other) = earlier
            .iter()
            .find(|other| other.tags.iter().any(|theirs| &theirs.tag == tag))
        {
            return Err(format!(
                "element `{tag}` is declared by extensions `{}` and `{id}`",
                other.id
            ));
        }
    }
    Ok(())
}

/// Where an element is referenced: one per attach point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Site {
    /// A field or computed field of a resource.
    Field { resource: String, field: String },
    /// The element that renders a field's value read-only (`.display_element(..)`).
    Display { resource: String, field: String },
    /// An input property of an action of a resource or page owner (`page.{id}`).
    Input {
        owner: String,
        action: String,
        input: String,
    },
    /// A list widget of a resource.
    ListWidget { resource: String, widget: String },
    /// A record widget of a resource.
    RecordWidget { resource: String, widget: String },
    /// A dashboard widget.
    Widget { widget: String },
    /// A widget on a page's board.
    PageWidget { page: String, widget: String },
    /// A page's body.
    Page { page: String },
    /// The element that edits a panel's or group's fields on a resource's forms.
    FormElement {
        resource: String,
        panel: String,
        group: bool,
    },
    /// A resource's custom body of its list, record page, create or edit form.
    Screen {
        resource: String,
        mode: crate::screens::ScreenMode,
    },
}

impl std::fmt::Display for Site {
    /// The boot error's wording: "field `location` of resource `shops`".
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Field { resource, field } => write!(f, "field `{field}` of resource `{resource}`"),
            Self::Display { resource, field } => {
                write!(f, "display element of field `{field}` of resource `{resource}`")
            }
            Self::Input { owner, action, input } => write!(f, "input `{input}` of action `{action}` of `{owner}`"),
            Self::ListWidget { resource, widget } => write!(f, "list widget `{widget}` of resource `{resource}`"),
            Self::RecordWidget { resource, widget } => write!(f, "record widget `{widget}` of resource `{resource}`"),
            Self::Widget { widget } => write!(f, "widget `{widget}`"),
            Self::PageWidget { page, widget } => write!(f, "widget `{widget}` on page `{page}`"),
            Self::Page { page } => write!(f, "page `{page}`"),
            Self::FormElement { resource, panel, group } => {
                let what = if *group { "group" } else { "panel" };
                write!(f, "form element of {what} `{panel}` of resource `{resource}`")
            }
            Self::Screen { resource, mode } => write!(f, "{} screen of resource `{resource}`", mode.name()),
        }
    }
}

impl Site {
    /// `inspect`'s short form: `field shops.location`, `action shops.relocate.location`.
    pub(crate) fn short(&self) -> String {
        match self {
            Self::Field { resource, field } => format!("field {resource}.{field}"),
            Self::Display { resource, field } => format!("display {resource}.{field}"),
            Self::Input { owner, action, input } => format!("action {owner}.{action}.{input}"),
            Self::ListWidget { resource, widget } => format!("list widget {resource}.{widget}"),
            Self::RecordWidget { resource, widget } => format!("record widget {resource}.{widget}"),
            Self::Widget { widget } => format!("widget {widget}"),
            Self::PageWidget { page, widget } => format!("page widget {page}.{widget}"),
            Self::Page { page } => format!("page {page}"),
            Self::FormElement { resource, panel, .. } => format!("form {resource}.{panel}"),
            Self::Screen { resource, mode } => format!("screen {resource}.{}", mode.name()),
        }
    }

    /// The site as another use of a tag: "the control of field `stock` of resource `products`".
    fn as_use(&self) -> String {
        match self {
            Self::Field { .. } | Self::Input { .. } => format!("the control of {self}"),
            Self::Display { .. } | Self::FormElement { .. } | Self::Screen { .. } => format!("the {self}"),
            _ => format!("the body of {self}"),
        }
    }
}

/// Every element reference on the panel, in check order: resource fields, list and record widgets,
/// action inputs (resources, then page owners), dashboard widgets, then pages and their boards.
pub(crate) fn uses(rt: &crate::PanelRuntime) -> Vec<(Site, String)> {
    let mut uses = Vec::new();
    for res in rt.resources() {
        let resource = res.slug().to_owned();
        for field in res.fields() {
            if let Some(tag) = &field.element {
                let site = Site::Field {
                    resource: resource.clone(),
                    field: field.name.clone(),
                };
                uses.push((site, tag.clone()));
            }
            if let Some(display) = &field.display_element {
                let site = Site::Display {
                    resource: resource.clone(),
                    field: field.name.clone(),
                };
                uses.push((site, display.tag.clone()));
            }
        }
        for placed in res.list_widgets() {
            if let Some(tag) = placed.widget.element() {
                let site = Site::ListWidget {
                    resource: resource.clone(),
                    widget: placed.widget.id().to_owned(),
                };
                uses.push((site, tag.to_owned()));
            }
        }
        for record in res.record_widgets() {
            if let Some(tag) = record.element() {
                let site = Site::RecordWidget {
                    resource: resource.clone(),
                    widget: record.id().to_owned(),
                };
                uses.push((site, tag.to_owned()));
            }
        }
        for (panel, tag) in form_elements(&res.layout()) {
            let site = Site::FormElement {
                resource: resource.clone(),
                panel: panel.name.clone(),
                group: panel.group,
            };
            uses.push((site, tag));
        }
        for mode in crate::screens::ScreenMode::ALL {
            // A mode declared twice is its own problem; its first tag stands for it.
            if let Some(tag) = res.screens().tags(mode).first() {
                let site = Site::Screen {
                    resource: resource.clone(),
                    mode,
                };
                uses.push((site, (*tag).to_owned()));
            }
        }
    }
    for res in rt.resources().iter().chain(rt.page_owners()) {
        for action in res.actions() {
            for (input, tag) in action.input_elements() {
                let site = Site::Input {
                    owner: res.slug().to_owned(),
                    action: action.name().to_owned(),
                    input: (*input).to_owned(),
                };
                uses.push((site, (*tag).to_owned()));
            }
        }
    }
    for widget in rt.widgets() {
        if let Some(tag) = widget.element() {
            uses.push((
                Site::Widget {
                    widget: widget.id().to_owned(),
                },
                tag.to_owned(),
            ));
        }
    }
    for page in rt.pages() {
        if let Some(tag) = &page.element {
            uses.push((Site::Page { page: page.id.clone() }, tag.clone()));
        }
        for board in page.boards() {
            for placed in board.widgets {
                if let Some(tag) = placed.element() {
                    let site = Site::PageWidget {
                        page: page.id.clone(),
                        widget: placed.id().to_owned(),
                    };
                    uses.push((site, tag.to_owned()));
                }
            }
        }
    }
    uses
}

/// The reference checks, once the panel's resources, actions, widgets and pages are known: no
/// element on a password field, `elements` naming input properties each once, no element on a
/// stats card, then each referenced tag declared on this panel.
pub(crate) fn check_references(rt: &crate::PanelRuntime) -> Vec<String> {
    let mut problems = Vec::new();
    // At most one problem per site: the first rule it breaks, in the order above.
    let mut reported: Vec<Site> = Vec::new();
    for res in rt.resources() {
        let slug = res.slug();
        for field in res.fields() {
            // A password keeps backroom's write-only input.
            if field.element.is_some() && field.is_write_only() {
                problems.push(format!(
                    "field `{}` of resource `{slug}`: a password field keeps backroom's input; drop `.element(..)`",
                    field.name
                ));
                reported.push(Site::Field {
                    resource: slug.to_owned(),
                    field: field.name.clone(),
                });
            }
            // A display element replaces only a plain value: the fields whose value is a link, a
            // file, chips, rows or an editor keep backroom's own.
            if let Some(display) = &field.display_element
                && let Some(why) = display_refusal(res.title_field(), res.id_field(), field, display)
            {
                let site = Site::Display {
                    resource: slug.to_owned(),
                    field: field.name.clone(),
                };
                problems.push(format!("{site}: {why}"));
                reported.push(site);
            }
        }
        // A form element edits a main panel's or group's fields that a form shows, each one a
        // value the form holds as a single scalar.
        let key = res.id_field();
        let layout = res.layout();
        for (panel, _) in form_elements(&layout) {
            let site = Site::FormElement {
                resource: slug.to_owned(),
                panel: panel.name.clone(),
                group: panel.group,
            };
            let what = if panel.group { "group" } else { "panel" };
            let members: Vec<&crate::schema::FieldDef> = res
                .fields()
                .iter()
                .filter(|field| field.panel.as_deref() == Some(panel.name.as_str()) && drawn_on_a_form(field, key))
                .collect();
            // One element edits its members in one place: fields whose own tabs differ would draw
            // the panel, and mount an element, on each of those tabs. Each form counts only the
            // members it shows, so fields on two tabs that never share a form are fine.
            let split = [crate::screens::ScreenMode::Create, crate::screens::ScreenMode::Edit]
                .into_iter()
                .find_map(|mode| {
                    let mut tabs: Vec<Option<&str>> = Vec::new();
                    for field in &members {
                        let tab = layout.tab_of(field);
                        if crate::screens::off_the_form(field, mode, key).is_none() && !tabs.contains(&tab) {
                            tabs.push(tab);
                        }
                    }
                    match tabs[..] {
                        [first, second, ..] => Some((mode, first, second)),
                        _ => None,
                    }
                });
            let problem = if panel.aside {
                Some(format!(
                    "{site}: an aside shows read-only values beside the form; bind a main panel or group"
                ))
            } else if !panel.group && panel.name.is_empty() {
                // A field whose panel is "" is drawn in the untitled card, which no element binds.
                Some(format!(
                    "{site}: a panel with an empty name draws its fields in the untitled card, which no element \
                     binds; name the panel, or bind an untitled group (`f.group(\"key\", ..)`, \
                     `FormPanel::group(\"key\")`)"
                ))
            } else if let Some((mode, first, second)) = split {
                Some(format!(
                    "{site}: on the {} form its fields are on {} and on {}, and one element edits them in one \
                     place; drop the fields' own tabs, or split the {what}",
                    if mode == crate::screens::ScreenMode::Create {
                        "create"
                    } else {
                        "edit"
                    },
                    crate::fields::layout::tab_name(&layout, first),
                    crate::fields::layout::tab_name(&layout, second),
                ))
            } else if members.is_empty() {
                Some(format!(
                    "{site} holds no field the create or edit form shows; put fields in it or drop \
                     `.form_element(..)`"
                ))
            } else {
                members.iter().find_map(|field| {
                    member_refusal(field).map(|why| {
                        format!(
                            "{site}: field `{}` is {why}; move it out of the {what} or drop `.form_element(..)`",
                            field.name
                        )
                    })
                })
            };
            if let Some(problem) = problem {
                problems.push(problem);
                reported.push(site);
            }
        }
        // A screen's fields: declared once per mode, each a field a list or that form carries.
        for (mode, problem) in crate::screens::problems(res.as_ref()) {
            problems.push(problem);
            reported.push(Site::Screen {
                resource: slug.to_owned(),
                mode,
            });
        }
    }
    for res in rt.resources().iter().chain(rt.page_owners()) {
        let slug = res.slug();
        for action in res.actions() {
            let elements = action.input_elements();
            let properties = action
                .input_schema()
                .ok()
                .and_then(|schema| schema.get("properties"))
                .and_then(serde_json::Value::as_object);
            for (index, (input, _)) in elements.iter().enumerate() {
                let action_name = action.name();
                let site = Site::Input {
                    owner: slug.to_owned(),
                    action: action_name.to_owned(),
                    input: (*input).to_owned(),
                };
                // `elements` names input properties, each once.
                let problem = if elements[..index].iter().any(|(seen, _)| seen == input) {
                    format!("action `{action_name}` of `{slug}`: `elements` names the input `{input}` twice")
                } else if !properties.is_some_and(|properties| properties.contains_key(*input)) {
                    format!(
                        "action `{action_name}` of `{slug}`: `elements` names `{input}`, which isn't an input \
                         property"
                    )
                } else {
                    continue;
                };
                if !reported.contains(&site) {
                    problems.push(problem);
                    reported.push(site);
                }
            }
        }
    }
    // A stats card is one body per cell, with no single body to replace.
    let mut stats = |site: Site, widget: &dyn crate::widget::Widget| {
        if widget.element().is_some() && widget.shape() == crate::data::Shape::Stats {
            problems.push(format!(
                "{site} is a stats card, which has no single body for an element; use a `value`, `chart`, \
                 `table` or `key_value` widget"
            ));
            reported.push(site);
        }
    };
    for res in rt.resources() {
        let resource = res.slug().to_owned();
        for placed in res.list_widgets() {
            let widget = placed.widget.id().to_owned();
            stats(
                Site::ListWidget {
                    resource: resource.clone(),
                    widget,
                },
                placed.widget.as_ref(),
            );
        }
        for record in res.record_widgets() {
            let widget = record.id().to_owned();
            stats(
                Site::RecordWidget {
                    resource: resource.clone(),
                    widget,
                },
                record.as_ref(),
            );
        }
    }
    for widget in rt.widgets() {
        stats(
            Site::Widget {
                widget: widget.id().to_owned(),
            },
            widget.as_ref(),
        );
    }
    for page in rt.pages() {
        for board in page.boards() {
            for placed in board.widgets {
                let site = Site::PageWidget {
                    page: page.id.clone(),
                    widget: placed.id().to_owned(),
                };
                stats(site, placed.as_ref());
            }
        }
    }
    // Each tag is declared by an extension on this panel. A headless panel renders no
    // tag, so an undeclared one is harmless there; a tag declared as the wrong kind is still a
    // mistake between two things this panel registered.
    let renders = rt.web_path().is_some();
    let uses = uses(rt);
    // A form element and a create or edit screen get a form object, an index screen a page of
    // rows, a detail screen a record, which no other use's element expects: each such tag serves
    // its role only. One problem per tag, naming its first other use.
    let mut clashed: Vec<String> = Vec::new();
    for (site, tag) in &uses {
        let Some(mine) = role(site) else { continue };
        if clashed.contains(tag) {
            continue;
        }
        let other = uses
            .iter()
            .find(|(other, other_tag)| other_tag == tag && role(other) != Some(mine));
        // A binding already refused for its fields says nothing more here, and leaves the tag's
        // other uses to the checks below.
        if let Some((other, _)) = other
            && !reported.contains(site)
        {
            problems.push(format!(
                "element `{tag}` is the {site} and also {}; use two tags",
                other.as_use()
            ));
            reported.push(site.clone());
            clashed.push(tag.clone());
        }
    }
    // A display element gets a value's props, a seam element a control's (or a widget's, a
    // page's): one tag can't be both, whichever of them the element was written for.
    for (site, tag) in &uses {
        if !matches!(site, Site::Display { .. }) || reported.contains(site) || clashed.contains(tag) {
            continue;
        }
        let other = uses.iter().find(|(other, other_tag)| {
            other_tag == tag && !matches!(other, Site::Display { .. }) && role(other).is_none()
        });
        if let Some((other, _)) = other {
            let role = match other {
                Site::Field { .. } => "the control of",
                _ => "the element of",
            };
            problems.push(format!(
                "element `{tag}` is used as the {site} and as {role} {other}; use two tags"
            ));
            reported.push(site.clone());
        }
    }
    for (site, tag) in uses {
        if reported.contains(&site) || clashed.contains(&tag) {
            continue;
        }
        let form = matches!(site, Site::FormElement { .. } | Site::Screen { .. });
        match seam_tag(rt.extensions(), &tag) {
            // A lazy module loads only for a form or a screen that uses one of its tags.
            Ok(declared) if !form && declared.lazy.is_some() => {
                let extension = rt
                    .extensions()
                    .iter()
                    .find(|extension| extension.tags.iter().any(|theirs| theirs.tag == tag))
                    .map_or("", |extension| extension.id.as_str());
                problems.push(format!(
                    "{site} uses element `{tag}`, which extension `{extension}` loads lazily; lazy \
                     elements serve form elements and screens only, so declare it with `.element(..)` and \
                     an eager `.module(..)`"
                ));
            }
            Ok(_) => {}
            Err(Missing::Undeclared) if !renders => {}
            Err(Missing::Undeclared) if form => {
                problems.push(format!(
                    "{site} uses element `{tag}`, which no extension on this panel declares; add \
                     `.element(\"{tag}\")` or `.lazy_module(.., [\"{tag}\"])` to its `Extension`"
                ));
            }
            Err(Missing::Undeclared) => {
                problems.push(format!(
                    "{site} uses element `{tag}`, which no extension on this panel declares; add \
                     `.element(\"{tag}\")` to its `Extension`"
                ));
            }
            // A shell element's props differ from a seam's.
            Err(Missing::WrongKind { extension }) => {
                problems.push(format!(
                    "{site} uses element `{tag}`, which extension `{extension}` declares as a shell \
                     element; a shell element can't be used here (declare a separate tag with \
                     `.element(..)`)"
                ));
            }
        }
    }
    problems
}

/// The role a tag's element plays at `site`, for the uses that hand it something only that role
/// expects: a form (a form element, a create or edit screen), a page of rows (an index screen) or a
/// record (a detail screen). `None` for every other use.
fn role(site: &Site) -> Option<u8> {
    use crate::screens::ScreenMode;
    match site {
        Site::FormElement { .. }
        | Site::Screen {
            mode: ScreenMode::Create | ScreenMode::Edit,
            ..
        } => Some(0),
        Site::Screen {
            mode: ScreenMode::Index,
            ..
        } => Some(1),
        Site::Screen {
            mode: ScreenMode::Detail,
            ..
        } => Some(2),
        _ => None,
    }
}

/// The panels and groups of `layout` bound to a form element, each once, with the tag.
pub(crate) fn form_elements(
    layout: &crate::fields::layout::FormLayout,
) -> Vec<(crate::fields::layout::FormPanel, String)> {
    let mut out: Vec<(crate::fields::layout::FormPanel, String)> = Vec::new();
    for panel in &layout.panels {
        if let Some(tag) = &panel.form_element
            && !out.iter().any(|(seen, _)| seen.name == panel.name)
        {
            out.push((panel.clone(), tag.clone()));
        }
    }
    out
}

/// Whether `field` is a value backroom derives (computed, `via`, `count`, `sum`): never a form
/// field, so never a form element's member.
fn derived(field: &crate::schema::FieldDef) -> bool {
    use crate::schema::RelationDerived;
    field.computed
        || matches!(
            field.relation_derived,
            Some(RelationDerived::Via | RelationDerived::Count | RelationDerived::Sum)
        )
}

/// Whether `field` (of a resource keyed by `key`) can show on the create form or the edit form.
pub(crate) fn on_a_form(field: &crate::schema::FieldDef, key: &str) -> bool {
    !derived(field) && ((!field.hide_on_create && !field.read_only) || (!field.hide_on_update && field.name != key))
}

/// Whether `field` is drawn on a create or edit form: a form field, or a relation the form edits
/// with its own control (a many field kept as a value, an inline field). A model's many field is
/// read-only and hidden as a column, which says nothing about its picker on the form.
fn drawn_on_a_form(field: &crate::schema::FieldDef, key: &str) -> bool {
    use crate::schema::{FieldType, ManyMode, RelationDerived};
    on_a_form(field, key)
        || field.relation_derived == Some(RelationDerived::Inline)
        || matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Field)
}

/// Why `field` can't be a form element's member, if it can't: its value isn't one scalar the
/// element could set the way the standard control does.
pub(crate) fn member_refusal(field: &crate::schema::FieldDef) -> Option<&'static str> {
    use crate::schema::{FieldType, RelationDerived};
    Some(if field.is_write_only() {
        "a password, which keeps backroom's write-only input"
    } else if matches!(field.kind, FieldType::File(_)) {
        "a file, which keeps backroom's upload control"
    } else if matches!(field.kind, FieldType::Many(_)) || field.relation_derived == Some(RelationDerived::Many) {
        "a many field, which keeps its chips and picker"
    } else if matches!(field.kind, FieldType::Inline(_)) || field.relation_derived == Some(RelationDerived::Inline) {
        "an inline field, whose rows keep their editor"
    } else if matches!(
        field.kind,
        FieldType::Tags(_)
            | FieldType::MultiSelect(_)
            | FieldType::KeyValue(_)
            | FieldType::Struct(_)
            | FieldType::Repeater(_)
    ) {
        "a structured value, which keeps its editor"
    } else if matches!(field.kind, FieldType::RawJson) {
        "raw JSON, which keeps its text editor"
    } else if field.relation().is_some() && field.create_inline {
        "a picker with inline create, which stays backroom's in this version (or drop `.create_inline()`)"
    } else {
        return None;
    })
}

/// Why `field` (of a resource titled by `title`, keyed by `key`) can't take display element
/// `display`, if it can't.
fn display_refusal(
    title: Option<&str>,
    key: &str,
    field: &crate::schema::FieldDef,
    display: &crate::schema::DisplayElement,
) -> Option<String> {
    use crate::schema::{FieldType, RelationDerived};
    let why = if field.is_write_only() {
        "a write-only field (a password) is never shown; drop `.display_element(..)`"
    } else if matches!(field.kind, FieldType::File(_)) {
        "a file keeps backroom's file cell (image, name and download)"
    } else if field.relation().is_some() {
        "a relation shows its target's title and link; put the element on a computed field instead"
    } else if matches!(field.kind, FieldType::Many(_)) || field.relation_derived == Some(RelationDerived::Many) {
        "a many field shows its chips"
    } else if matches!(field.kind, FieldType::Inline(_)) || field.relation_derived == Some(RelationDerived::Inline) {
        "an inline field shows its rows' table"
    } else if field.relation_derived.is_some() {
        "a relation-derived value isn't supported yet; use a computed field"
    } else if title == Some(field.name.as_str()) {
        "the title is the record's link in every list"
    } else if title.is_none() && key == field.name {
        "without a title field, the key is the record's link in every list; set a title field or drop \
         `.display_element(..)`"
    } else if field.editable_on_index {
        "a list cell edited in place shows its editor; drop `.editable_on_index()` or the display element"
    } else {
        return display.size_problem();
    };
    Some(why.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    static FILES: &[(&str, &[u8])] = &[("a.css", b"a{}"), ("a.js", b"export {}"), ("b.js", b"")];

    fn files() -> Embedded {
        Embedded::__new("tests/m32_ext", FILES)
    }

    fn geo() -> Extension {
        Extension::new("geo", files())
            .abi(1)
            .module("a.js")
            .element("geo-picker")
    }

    #[test]
    fn tag_grammar_and_reserved_names() {
        assert_eq!(tag_problem("geo-picker"), None);
        assert_eq!(tag_problem("geo-2d-map"), None);
        for bad in [
            "geo",
            "Geo-picker",
            "geo_picker",
            "1geo-x",
            "-geo",
            "font-face",
            "missing-glyph",
            "geo-é",
        ] {
            assert!(tag_problem(bad).is_some(), "{bad}");
        }
        assert!(tag_problem(&format!("geo-{}", "a".repeat(61))).is_some());
        assert_eq!(tag_problem(&format!("geo-{}", "a".repeat(60))), None);
    }

    #[test]
    fn paths_are_plain_and_need_no_encoding() {
        assert_eq!(path_problem("geo.js"), None);
        assert_eq!(path_problem("lib/geo-map_2.mjs"), None);
        for bad in [
            "",
            "/geo.js",
            "../geo.js",
            "a/../geo.js",
            "a//b.js",
            ".hidden.js",
            "a\\b.js",
            "a:b.js",
            "my geo.js",
            "geo%2e.js",
            "geo?.js",
            "geo#.js",
            "géo.js",
            "a\0.js",
        ] {
            assert!(path_problem(bad).is_some(), "{bad:?}");
        }
        assert!(path_problem(&"a".repeat(257)).is_some());
    }

    #[test]
    fn the_rules_in_order() {
        assert_eq!(check(&[geo()]), Ok(()));
        let err = |extensions: &[Extension]| check(extensions).unwrap_err();
        assert!(err(&[Extension::new("Geo", files()).abi(1)]).contains("an id is 1 to 32"));
        assert!(err(&[Extension::new("g".repeat(33), files()).abi(1)]).contains("an id is 1 to 32"));
        assert!(err(&[geo(), geo()]).contains("registered twice"));
        assert!(err(&[Extension::new("geo", files()).module("a.js").element("geo-x")]).contains("`.abi(1)`"));
        assert!(err(&[geo().abi(2)]).contains("ABI 2 isn't supported"));
        assert!(err(&[Extension::new("geo", files()).abi(1).element("geo-x")]).contains("entry module"));
        assert!(err(&[geo().module("missing.js")]).contains("isn't in its embedded files"));
        assert!(err(&[geo().module("a.css")]).contains("must end in"));
        assert!(err(&[geo().stylesheet("a.js")]).contains("must end in `.css`"));
        assert!(err(&[geo().module("a.js")]).contains("listed twice"));
        assert!(err(&[geo().module("../a.js")]).contains("plain relative path"));
        let five = (0..4).fold(geo(), |extension, _| extension.module("b.js"));
        assert!(err(&[five]).contains("at most 4 modules"));
        assert!(err(&[geo().element("geo-picker")]).contains("declared twice"));
        assert!(err(&[geo().element("map-picker")]).contains("must start with `geo-`"));
        assert!(err(&[geo().element("geo")]).contains("needs a `-`"));
        let many = (0..32).fold(geo(), |extension, n| extension.element(format!("geo-x{n}")));
        assert!(err(&[many]).contains("1 to 32 elements"));
        let none = Extension::new("geo", files()).abi(1).module("a.js");
        assert!(err(&[none]).contains("1 to 32 elements"));
    }

    /// `geo` and `geo-map` may both declare `geo-map-picker`; boot refuses it.
    #[test]
    fn tags_are_unique_across_the_panels_extensions() {
        let first = geo().element("geo-map-picker");
        let second = Extension::new("geo-map", files())
            .abi(1)
            .module("a.js")
            .element("geo-map-picker");
        let error = check(&[first, second]).unwrap_err();
        assert!(
            error.contains("`geo-map-picker` is declared by extensions `geo` and `geo-map`"),
            "{error}"
        );
    }

    #[test]
    fn seam_tags_are_found_across_extensions() {
        let extensions = [
            geo(),
            Extension::new("map", files()).abi(1).module("a.js").element("map-view"),
        ];
        assert!(seam_tag(&extensions, "map-view").is_ok());
        assert!(matches!(seam_tag(&extensions, "map-nope"), Err(Missing::Undeclared)));
    }

    /// A shell tag is declared, but no seam may use it.
    #[test]
    fn a_shell_tag_is_the_wrong_kind_for_a_seam() {
        let extensions = [geo().shell_element("geo-tour")];
        let Err(Missing::WrongKind { extension }) = seam_tag(&extensions, "geo-tour") else {
            panic!("a shell tag must be refused to a seam");
        };
        assert_eq!(extension, "geo");
        assert!(seam_tag(&extensions, "geo-picker").is_ok());
    }

    /// Shell tags share the tag rules; `shell_element_for` needs a role;
    /// four per panel; an extension with only shell tags boots.
    #[test]
    fn shell_elements_are_checked() {
        let only_shell = Extension::new("geo", files())
            .abi(1)
            .module("a.js")
            .shell_element("geo-tour");
        assert_eq!(check(&[only_shell]), Ok(()));
        let err = |extensions: &[Extension]| check(extensions).unwrap_err();
        assert!(err(&[geo().shell_element("tour-geo")]).contains("must start with `geo-`"));
        assert!(err(&[geo().shell_element("geo-picker")]).contains("declared twice"));
        let none: [&str; 0] = [];
        assert!(err(&[geo().shell_element_for("geo-inbox", none)]).contains("names no role"));
        assert!(err(&[geo().shell_element_for("geo-inbox", ["admin", " "])]).contains("an empty role"));
        let four = (0..4).fold(geo(), |extension, n| extension.shell_element(format!("geo-s{n}")));
        assert_eq!(check(std::slice::from_ref(&four)), Ok(()));
        let other = Extension::new("map", files())
            .abi(1)
            .module("a.js")
            .shell_element("map-tour");
        assert!(
            err(&[four, other]).contains("extension `map`: shell element `map-tour` is the panel's 5th; at most 4")
        );
    }

    /// Duplicate roles fold, in order; `shell_element` admits every human.
    #[test]
    fn shell_roles_fold() {
        let extension = geo()
            .shell_element_for("geo-inbox", ["admin", "ops", "admin"])
            .shell_element("geo-tour");
        let shell: Vec<_> = shell_tags(std::slice::from_ref(&extension)).collect();
        assert_eq!(
            shell,
            [
                ("geo-inbox", Some(&["admin".to_owned(), "ops".to_owned()][..])),
                ("geo-tour", None)
            ]
        );
    }

    #[test]
    fn debug_counts_the_checks_and_clone_keeps_them() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let extension = geo()
            .check(move |_, _| {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
            .check(|_, problems| problems.push("tour", "no"));
        let debug = format!("{extension:?}");
        assert!(debug.contains("checks: 2"), "{debug}");
        let copy = extension.clone();
        let context = ExtensionCheckContext {
            panel: "main",
            extension: "geo",
            resources: Vec::new(),
            pages: Vec::new(),
            widgets: Vec::new(),
        };
        let mut problems = Problems::new();
        for hook in &copy.checks {
            hook(&context, &mut problems);
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(problems.len(), 1);
    }

    /// Every field kind a display element can't take, in the order checked, and the ones it can.
    #[test]
    fn display_refusals() {
        use crate::schema::{DisplayElement, FieldDef, FieldType, ManyDef, ManyMode, RelationDef, RelationDerived};
        let tag = DisplayElement::new("x-show");
        let refused = |title: Option<&str>, field: &FieldDef| display_refusal(title, "id", field, &tag);
        let plain = FieldDef::new("status", FieldType::String);
        assert_eq!(refused(Some("title"), &plain), None);
        let cases: Vec<(FieldDef, &str)> = vec![
            (
                FieldDef::new("secret", FieldType::Password),
                "a write-only field (a password)",
            ),
            (
                FieldDef::new(
                    "photo",
                    FieldType::File(crate::files::FileDef::new(crate::files::Accept::PDF)),
                ),
                "a file keeps backroom's file cell",
            ),
            (
                FieldDef::new("owner_id", FieldType::Relation(RelationDef::new("owners", "name"))),
                "a relation shows its target's title",
            ),
            (
                {
                    let mut many = FieldDef::new(
                        "tags",
                        FieldType::Many(ManyDef {
                            target_resource: "tags".to_owned(),
                            display_field: "name".to_owned(),
                            mode: ManyMode::Field,
                            max_items: 10,
                            pivot: Vec::new(),
                            columns: Vec::new(),
                        }),
                    );
                    many.relation_derived = Some(RelationDerived::Many);
                    many
                },
                "a many field shows its chips",
            ),
            (
                {
                    let mut inline = FieldDef::new("lines", FieldType::RawJson);
                    inline.relation_derived = Some(RelationDerived::Inline);
                    inline
                },
                "an inline field shows its rows' table",
            ),
            (
                {
                    let mut via = FieldDef::new("owner_name", FieldType::String);
                    via.relation_derived = Some(RelationDerived::Via);
                    via
                },
                "a relation-derived value isn't supported yet",
            ),
            (
                {
                    let mut count = FieldDef::new("lines_count", FieldType::Integer);
                    count.relation_derived = Some(RelationDerived::Count);
                    count
                },
                "a relation-derived value isn't supported yet",
            ),
            (
                FieldDef::new("title", FieldType::String),
                "the title is the record's link",
            ),
            (
                FieldDef::new("priority", FieldType::Integer).editable_on_index(),
                "a list cell edited in place shows its editor",
            ),
        ];
        for (field, why) in &cases {
            let problem = refused(Some("title"), field).unwrap_or_else(|| panic!("{} allowed", field.name));
            assert!(problem.contains(why), "{}: {problem}", field.name);
        }
        // The key: refused only when it is the title.
        let key = FieldDef::new("id", FieldType::Integer);
        assert_eq!(refused(Some("title"), &key), None);
        let problem = refused(None, &key).expect("the key without a title");
        assert!(
            problem.contains("without a title field, the key is the record's link"),
            "{problem}"
        );
        // A write-only file still reads as write-only: the first case wins.
        let mut both = FieldDef::new("secret", FieldType::Password);
        both.editable_on_index = true;
        assert!(refused(None, &both).unwrap().contains("write-only"));
        // Sizing bounds.
        for (display, ok) in [
            (DisplayElement::new("x").min_width(2.0), true),
            (DisplayElement::new("x").min_width(40.0).grow(10.0), true),
            (DisplayElement::new("x").grow(0.0), true),
            (DisplayElement::new("x").min_width(1.9), false),
            (DisplayElement::new("x").min_width(40.1), false),
            (DisplayElement::new("x").min_width(f64::NAN), false),
            (DisplayElement::new("x").grow(-0.1), false),
            (DisplayElement::new("x").grow(10.1), false),
            (DisplayElement::new("x").grow(f64::INFINITY), false),
        ] {
            assert_eq!(
                display_refusal(Some("title"), "id", &plain, &display).is_none(),
                ok,
                "{display:?}"
            );
        }
    }
    /// Every field kind a form element can't take as a member, and the scalars it can.
    #[test]
    fn member_refusals() {
        use crate::schema::{FieldDef, FieldType, ManyDef, ManyMode, RelationDef, RelationDerived};
        for field in [
            FieldDef::new("title", FieldType::String),
            FieldDef::new("price", FieldType::Decimal),
            FieldDef::new("owner_id", FieldType::Relation(RelationDef::new("owners", "name"))),
        ] {
            assert_eq!(member_refusal(&field), None, "{}", field.name);
        }
        let shape: Box<crate::fields::shape::Constraints> =
            Box::new(serde_json::from_value(serde_json::json!({ "type": "string" })).expect("a node"));
        let many = FieldType::Many(ManyDef {
            target_resource: "tags".to_owned(),
            display_field: "name".to_owned(),
            mode: ManyMode::Field,
            max_items: 10,
            pivot: Vec::new(),
            columns: Vec::new(),
        });
        let derived = |kind: RelationDerived| {
            let mut field = FieldDef::new("rows", FieldType::String);
            field.relation_derived = Some(kind);
            field
        };
        let mut inline_create = FieldDef::new("owner_id", FieldType::Relation(RelationDef::new("owners", "name")));
        inline_create.create_inline = true;
        let cases: Vec<(FieldDef, &str)> = vec![
            (FieldDef::new("secret", FieldType::Password), "a password"),
            (
                FieldDef::new(
                    "photo",
                    FieldType::File(crate::files::FileDef::new(crate::files::Accept::PDF)),
                ),
                "a file",
            ),
            (FieldDef::new("tags", many), "a many field"),
            (derived(RelationDerived::Many), "a many field"),
            (derived(RelationDerived::Inline), "an inline field"),
            (
                FieldDef::new("labels", FieldType::Tags(shape.clone())),
                "a structured value",
            ),
            (
                FieldDef::new("roles", FieldType::MultiSelect(shape.clone())),
                "a structured value",
            ),
            (
                FieldDef::new("meta", FieldType::KeyValue(shape.clone())),
                "a structured value",
            ),
            (
                FieldDef::new("dims", FieldType::Struct(shape.clone())),
                "a structured value",
            ),
            (FieldDef::new("steps", FieldType::Repeater(shape)), "a structured value"),
            (FieldDef::new("specs", FieldType::RawJson), "raw JSON"),
            (inline_create, "a picker with inline create"),
        ];
        for (field, why) in &cases {
            let problem = member_refusal(field).unwrap_or_else(|| panic!("{} allowed", field.name));
            assert!(problem.starts_with(why), "{}: {problem}", field.name);
        }
    }

    /// A value backroom derives never shows on a form; the key shows on edit only.
    #[test]
    fn what_a_form_shows() {
        use crate::schema::{FieldDef, FieldType, RelationDerived};
        let plain = FieldDef::new("title", FieldType::String);
        assert!(on_a_form(&plain, "id"));
        assert!(!on_a_form(&FieldDef::new("id", FieldType::Integer).read_only(), "id"));
        assert!(on_a_form(&FieldDef::new("note", FieldType::String).read_only(), "id"));
        let mut hidden = FieldDef::new("note", FieldType::String);
        hidden.hide_on_create = true;
        assert!(on_a_form(&hidden, "id"));
        hidden.hide_on_update = true;
        assert!(!on_a_form(&hidden, "id"));
        let mut computed = FieldDef::new("shout", FieldType::String);
        computed.computed = true;
        assert!(!on_a_form(&computed, "id"));
        for kind in [RelationDerived::Via, RelationDerived::Count, RelationDerived::Sum] {
            let mut derived = FieldDef::new("n", FieldType::Integer);
            derived.relation_derived = Some(kind);
            assert!(!on_a_form(&derived, "id"));
        }
    }
}
