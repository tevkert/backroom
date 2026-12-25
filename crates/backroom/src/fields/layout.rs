//! The form layout. Tabs, panels with columns, spans and an aside; the placement rules, the
//! boot checks of a layout, and the manifest's per-actor projection.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::schema::FieldDef;

/// The most tabs a resource declares.
pub const MAX_TABS: usize = 8;
/// The longest tab name, in characters.
pub const MAX_TAB_NAME: usize = 40;
/// A panel's columns when it doesn't say (and an untitled card's).
pub const DEFAULT_COLUMNS: u8 = 2;
/// The most columns a panel has.
pub const MAX_COLUMNS: u8 = 4;

/// How many of its panel's columns a field spans: `x-admin.span` is `1`–`4` or `"full"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldSpan {
    /// That many columns (1 to the panel's columns).
    Cols(u8),
    /// The panel's whole width.
    Full,
}

impl Serialize for FieldSpan {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Cols(n) => serializer.serialize_u8(*n),
            Self::Full => serializer.serialize_str("full"),
        }
    }
}

impl<'de> Deserialize<'de> for FieldSpan {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(text) if text == "full" => Ok(Self::Full),
            Value::Number(n) => n
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .map(Self::Cols)
                .ok_or_else(|| serde::de::Error::custom("a span is 1-4 or \"full\"")),
            _ => Err(serde::de::Error::custom("a span is 1-4 or \"full\"")),
        }
    }
}

/// A tab of the form and the detail page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A tab of the form and the record page (`backroom::fields::layout::FormTab`).")
)]
#[non_exhaustive]
pub struct FormTab {
    /// The slugified name, unique per resource (`x-admin.tab`, the detail page's `field:<key>`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The slugified name."))]
    pub key: String,
    /// The name as declared.
    pub label: String,
}

impl FormTab {
    /// A tab `key` (the slugified name fields and panels name) titled `label`.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
        }
    }
}

/// A panel (titled) or a group (untitled) of fields on a grid.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "wire-contract", schemars(description = "A panel (titled) or a group (untitled) of fields (`backroom::fields::layout::FormPanel`).", transform = crate::wire::as_reply))]
#[non_exhaustive]
pub struct FormPanel {
    /// The panel's name, or the group's key; unique per resource (`x-admin.panel`).
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The panel's name, or the group's key.")
    )]
    pub name: String,
    /// The tab key it belongs to; `None` at the top level (an aside, or a resource without tabs).
    #[cfg_attr(feature = "wire-contract", schemars(description = "The tab key it belongs to."))]
    pub tab: Option<String>,
    /// Grid columns, 1–4.
    pub columns: u8,
    /// In the right-hand column, on every tab.
    #[cfg_attr(feature = "wire-contract", schemars(description = "In the right-hand column."))]
    pub aside: bool,
    /// Starts closed.
    pub collapsed: bool,
    /// Starts open and can be closed (published only when set).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "Starts open and can be closed (present only when it can).")
    )]
    pub collapsible: bool,
    /// Text under the heading.
    pub description: Option<String>,
    /// An untitled, borderless field grid: `name` is its key, never shown or translated.
    /// Published only when set, so a reader that predates groups draws it as a panel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            extend("const" = true),
            description = "An untitled field grid whose name is a key, never shown (present only when it is one)."
        )
    )]
    pub group: bool,
    /// Its place in a row of stacks; `None` outside rows. Published only when set, so a reader
    /// that predates rows draws the row's panels one under the other, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "RowPlace",
            description = "Its place in a row of stacks (present only inside a row)."
        )
    )]
    pub row: Option<RowPlace>,
    /// The extension element that edits the panel's or group's fields on the create and edit
    /// forms, under backroom's form (declared with `.form_element(tag)`). Published only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "wire-contract",
        schemars(
            with = "String",
            description = "The form element that edits this panel's fields (present only when set)."
        )
    )]
    pub form_element: Option<String>,
}

impl FormPanel {
    /// A panel `name` with the defaults: two columns, at the top level, open.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            tab: None,
            columns: DEFAULT_COLUMNS,
            aside: false,
            collapsed: false,
            collapsible: false,
            description: None,
            group: false,
            row: None,
            form_element: None,
        }
    }

    /// A group `key`: an untitled field grid, with a panel's defaults (two columns, at the top
    /// level). Its fields name the key as their panel.
    pub fn group(key: impl Into<String>) -> Self {
        Self {
            group: true,
            ..Self::new(key)
        }
    }

    /// The tab it belongs to, by key.
    #[must_use]
    pub fn tab(mut self, key: impl Into<String>) -> Self {
        self.tab = Some(key.into());
        self
    }

    /// Grid columns, 1–4.
    #[must_use]
    pub fn columns(mut self, columns: u8) -> Self {
        self.columns = columns;
        self
    }

    /// In the right-hand column.
    #[must_use]
    pub fn aside(mut self, aside: bool) -> Self {
        self.aside = aside;
        self
    }

    /// Starts closed.
    #[must_use]
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    /// Starts open and can be closed.
    #[must_use]
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }

    /// Text under the heading.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// In the row `key`, in its stack `stack` (0, 1 or 2, left to right), which takes `weight`
    /// (1–3) shares of the row's width. Every panel of one row is listed together, stack by stack.
    #[must_use]
    pub fn row(mut self, key: impl Into<String>, stack: u8, weight: u8) -> Self {
        self.row = Some(RowPlace::new(key, stack, weight));
        self
    }

    /// Edited on the create and edit forms by the extension element `tag` (declared with
    /// `Extension::element` or `Extension::lazy_module`), which gets the panel's fields through a
    /// checked form object; backroom keeps the draft, the saves and the standard fields to fall
    /// back to.
    #[must_use]
    pub fn form_element(mut self, tag: impl Into<String>) -> Self {
        self.form_element = Some(tag.into());
        self
    }
}

/// Where a panel or group sits in a row: the row's key, its stack (0, 1 or 2, in source order)
/// and the stack's weight (1–3), the shares of the row's width it takes once the row is wide
/// enough to show its stacks side by side.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "A panel's place in a row of stacks (`backroom::fields::layout::RowPlace`).",
        transform = crate::wire::as_reply
    )
)]
#[non_exhaustive]
pub struct RowPlace {
    /// The row's key, shared by every panel of the row.
    #[cfg_attr(feature = "wire-contract", schemars(description = "The row's key."))]
    pub key: String,
    /// The stack, counted from 0 in source order; a person sees the stacks they can see,
    /// numbered without gaps.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(range(min = 0, max = 2), description = "The stack, from 0, in order.")
    )]
    pub stack: u8,
    /// The stack's shares of the row's width.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(range(min = 1, max = 3), description = "The stack's shares of the row's width.")
    )]
    pub weight: u8,
    /// Whether backroom made the key up (`row-N`, for `f.row`): such a key is renumbered per
    /// person over the rows they can see, so it never shows that a row is hidden from them. An
    /// author's key stays as written.
    #[serde(skip)]
    generated: bool,
}

// Equal by what is published: whether backroom made the key up doesn't make two places differ,
// so a row declared with `f.row` equals the same row built by hand.
impl PartialEq for RowPlace {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.stack == other.stack && self.weight == other.weight
    }
}

impl Eq for RowPlace {}

impl RowPlace {
    /// A place in the row `key`: stack `stack` (from 0), `weight` shares of the row's width.
    pub fn new(key: impl Into<String>, stack: u8, weight: u8) -> Self {
        Self {
            key: key.into(),
            stack,
            weight,
            generated: false,
        }
    }
}

/// A resource's tabs and panels. A field's tab and span are on its [`FieldDef`]
/// (`tab`, `span`), its panel in `FieldDef::panel`. Empty for a resource without tabs or
/// declared panels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FormLayout {
    /// The tabs, in order.
    pub tabs: Vec<FormTab>,
    /// The panels, in display order.
    pub panels: Vec<FormPanel>,
}

impl FormLayout {
    /// The tabs and the panels, each in order.
    pub fn new(tabs: Vec<FormTab>, panels: Vec<FormPanel>) -> Self {
        Self { tabs, panels }
    }

    /// The panel `name`.
    pub fn panel(&self, name: &str) -> Option<&FormPanel> {
        self.panels.iter().find(|panel| panel.name == name)
    }

    /// The tab `field` shows in: its own, else its panel's, else (with tabs, outside an aside)
    /// the first tab.
    pub fn tab_of<'a>(&'a self, field: &'a FieldDef) -> Option<&'a str> {
        if let Some(tab) = &field.tab {
            return Some(tab);
        }
        let panel = field.panel.as_deref().and_then(|name| self.panel(name));
        if let Some(panel) = panel {
            if panel.aside {
                return None;
            }
            if let Some(tab) = &panel.tab {
                return Some(tab);
            }
        }
        self.tabs.first().map(|tab| tab.key.as_str())
    }
}

/// `name` slugified: lower case, runs of other characters as one `-`, none at either end.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

// --- the resource file's declarations ------------------------------------------------------------

/// A panel as `Fields::panel` declares it.
#[derive(Clone, Debug)]
pub(crate) struct PanelDecl {
    pub(crate) name: String,
    /// The tab's name, when declared inside `f.tab`.
    pub(crate) tab: Option<String>,
    pub(crate) columns: Option<u8>,
    pub(crate) aside: bool,
    pub(crate) collapsed: bool,
    pub(crate) collapsible: bool,
    pub(crate) description: Option<String>,
    /// Declared with `f.group`.
    pub(crate) group: bool,
    /// Inside `f.row`: the row's number (from 1, over the resource), the stack and its weight.
    pub(crate) row: Option<(usize, u8, u8)>,
    /// `.form_element(tag)`.
    pub(crate) form_element: Option<String>,
    /// A second, different `.form_element(tag)` on the same panel, reported at boot: the patch
    /// that sets it holds only this declaration.
    pub(crate) form_element_clash: Option<String>,
}

impl PanelDecl {
    /// A panel or group `name` declared in the tab `tab` (by name), at the place `row`, with the
    /// defaults otherwise.
    pub(crate) fn new(name: &str, tab: Option<&String>, group: bool, row: Option<(usize, u8, u8)>) -> Self {
        Self {
            name: name.to_owned(),
            tab: tab.cloned(),
            columns: None,
            aside: false,
            collapsed: false,
            collapsible: false,
            description: None,
            group,
            row,
            form_element: None,
            form_element_clash: None,
        }
    }

    /// Binds `tag` as the panel's form element; a different tag than an earlier one is kept as a
    /// clash for boot.
    pub(crate) fn bind(&mut self, tag: String) {
        match &self.form_element {
            Some(earlier) if *earlier != tag => {
                if self.form_element_clash.is_none() {
                    self.form_element_clash = Some(tag);
                }
            }
            _ => self.form_element = Some(tag),
        }
    }
}

/// What `Fields::tab`, `Fields::panel`, `Fields::group` and `Fields::row` declared, in order,
/// with the nesting mistakes kept for boot.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayoutDecl {
    pub(crate) tabs: Vec<String>,
    pub(crate) panels: Vec<PanelDecl>,
    pub(crate) errors: Vec<String>,
    /// How many rows `f.row` opened, so each gets the next number.
    pub(crate) rows: usize,
}

impl LayoutDecl {
    /// The first panel bound to two form elements, as a boot error.
    pub(crate) fn clash(&self) -> Option<String> {
        self.panels.iter().find_map(|decl| {
            let (Some(first), Some(second)) = (&decl.form_element, &decl.form_element_clash) else {
                return None;
            };
            let what = if decl.group { "group" } else { "panel" };
            Some(format!(
                "the {what} \"{}\" is bound to `{first}` and to `{second}`; keep one `.form_element(..)`",
                decl.name
            ))
        })
    }

    /// The layout: a top-level panel that isn't aside goes to the
    /// first tab, after that tab's own panels; asides come last.
    pub(crate) fn build(&self) -> FormLayout {
        let tabs: Vec<FormTab> = self
            .tabs
            .iter()
            .map(|name| FormTab {
                key: slug(name),
                label: name.clone(),
            })
            .collect();
        let first = tabs.first().map(|tab| tab.key.clone());
        let panel = |decl: &PanelDecl, tab: Option<String>| FormPanel {
            name: decl.name.clone(),
            tab,
            columns: decl.columns.unwrap_or(DEFAULT_COLUMNS),
            aside: decl.aside,
            collapsed: decl.collapsed,
            collapsible: decl.collapsible,
            description: decl.description.clone(),
            group: decl.group,
            row: decl.row.map(|(number, stack, weight)| RowPlace {
                key: format!("row-{number}"),
                stack,
                weight,
                generated: true,
            }),
            form_element: decl.form_element.clone(),
        };
        // A row's panels are declared one after another, so every rule below keeps them together.
        let mut panels = Vec::new();
        for (index, tab) in tabs.iter().enumerate() {
            for decl in &self.panels {
                if decl.tab.as_deref().map(slug).as_deref() == Some(tab.key.as_str()) {
                    panels.push(panel(decl, Some(tab.key.clone())));
                }
            }
            if index == 0 {
                for decl in self.panels.iter().filter(|decl| decl.tab.is_none() && !decl.aside) {
                    panels.push(panel(decl, Some(tab.key.clone())));
                }
            }
        }
        if first.is_none() {
            for decl in self.panels.iter().filter(|decl| !decl.aside) {
                panels.push(panel(decl, None));
            }
        }
        // An aside is top-level; one declared inside a tab keeps that tab, and boot refuses it.
        for decl in self.panels.iter().filter(|decl| decl.aside) {
            panels.push(panel(decl, decl.tab.as_deref().map(slug)));
        }
        FormLayout { tabs, panels }
    }
}

/// Sets every field's `tab` by the layout's placement rules (orphans join the first tab).
pub(crate) fn place(layout: &FormLayout, fields: &mut [FieldDef]) {
    for field in fields {
        let tab = layout.tab_of(field).map(str::to_owned);
        field.tab = tab;
    }
}

// --- Boot checks ----------------------------------------------------------------------------------

/// The layout checks on `res`'s layout and fields, each naming the fix.
///
/// # Errors
///
/// The first problem found.
pub(crate) fn check(res: &dyn crate::resource::ErasedResource) -> Result<(), String> {
    check_layout(&res.layout(), res.fields())
}

/// The longest group or row key, in characters.
pub(crate) const MAX_KEY: usize = 40;

/// Whether `key` can name a group or a row: a lower-case letter, then up to 39 lower-case
/// letters, digits, `-` and `_`. Such a key is safe as an HTML attribute value, a CSS selector
/// and an element's binding name without escaping.
pub(crate) fn is_key(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(chars.next(), Some('a'..='z'))
        && key.len() <= MAX_KEY
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '-' | '_'))
}

/// Why `key` can't name a group.
pub(crate) fn not_a_key(key: &str) -> String {
    format!(
        "the group key \"{key}\" isn't a key: use lower-case letters, digits, `-` and `_`, starting with a letter \
         (at most {MAX_KEY})"
    )
}

/// `the panel "X"` or `the group "k"`, for messages.
fn what(panel: &FormPanel) -> String {
    if panel.group {
        format!("the group \"{}\"", panel.name)
    } else {
        format!("the panel \"{}\"", panel.name)
    }
}

/// `the tab "Label"` for the key `tab`, or `the top level`.
pub(crate) fn tab_name(layout: &FormLayout, tab: Option<&str>) -> String {
    match tab {
        Some(key) => {
            let label = layout
                .tabs
                .iter()
                .find(|candidate| candidate.key == key)
                .map_or(key, |tab| tab.label.as_str());
            format!("the tab \"{label}\"")
        }
        None => "the top level".to_owned(),
    }
}

fn check_layout(layout: &FormLayout, fields: &[FieldDef]) -> Result<(), String> {
    // Tab names.
    if layout.tabs.len() > MAX_TABS {
        return Err(format!(
            "{} tabs, and a resource has at most {MAX_TABS}; merge some",
            layout.tabs.len()
        ));
    }
    for (index, tab) in layout.tabs.iter().enumerate() {
        let label = &tab.label;
        if label.trim().is_empty() || tab.key.is_empty() {
            return Err("a tab has an empty name; name it".to_owned());
        }
        if label.chars().count() > MAX_TAB_NAME {
            return Err(format!(
                "the tab name \"{label}\" is over {MAX_TAB_NAME} characters; shorten it"
            ));
        }
        for earlier in &layout.tabs[..index] {
            if earlier.label == *label {
                return Err(format!("the tab \"{label}\" is declared twice; declare it once"));
            }
            if earlier.key == tab.key {
                return Err(format!(
                    "the tabs \"{}\" and \"{label}\" both become `{}` as keys; rename one",
                    earlier.label, tab.key
                ));
            }
        }
    }
    // Panels and groups.
    for (index, panel) in layout.panels.iter().enumerate() {
        let name = &panel.name;
        let holds_field = || fields.iter().any(|field| field.panel.as_deref() == Some(name.as_str()));
        if let Some(earlier) = layout.panels[..index].iter().find(|earlier| earlier.name == *name) {
            return Err(match (earlier.group, panel.group) {
                (false, false) => format!(
                    "the panel \"{name}\" is declared twice (panel names are unique across tabs and the top level); \
                     rename one"
                ),
                (true, true) => format!("the group \"{name}\" is declared twice; declare it once"),
                _ => format!("the group \"{name}\" has the same name as the panel \"{name}\"; rename one"),
            });
        }
        // A field whose panel is "" is drawn in the untitled card, outside any row, so a row leaf
        // needs a name its fields can point at. A group gets its own message: an empty key isn't a key.
        if panel.row.is_some() && !panel.group && name.is_empty() {
            return Err(
                "a panel in a row has an empty name, so its fields would be drawn outside the row; name the panel, \
                 or use a group (`f.group(\"key\", ..)`, `FormPanel::group(\"key\")`) for untitled fields"
                    .to_owned(),
            );
        }
        if let Some(tab) = &panel.tab
            && !layout.tabs.iter().any(|candidate| candidate.key == *tab)
        {
            return Err(format!(
                "{} is on the tab `{tab}`, and no tab has that key; use a tab's key, or drop the panel's tab",
                what(panel)
            ));
        }
        if panel.group && !is_key(name) {
            return Err(not_a_key(name));
        }
        if let Some(row) = &panel.row
            && !is_key(&row.key)
        {
            return Err(format!(
                "{} is in the row \"{}\", which isn't a key: use lower-case letters, digits, `-` and `_`, starting \
                 with a letter (at most {MAX_KEY})",
                what(panel),
                row.key
            ));
        }
        if !(1..=MAX_COLUMNS).contains(&panel.columns) {
            return Err(format!(
                "{} has `columns({})`, and a panel has 1 to {MAX_COLUMNS}",
                what(panel),
                panel.columns
            ));
        }
        // A group is a bare grid: nothing about it is shown but its fields.
        if panel.group {
            let setting = if panel.aside {
                Some("`.aside()`")
            } else if panel.collapsed {
                Some("`.collapsed()`")
            } else if panel.collapsible {
                Some("`.collapsible()`")
            } else if panel.description.is_some() {
                Some("a description")
            } else {
                None
            };
            if let Some(setting) = setting {
                return Err(format!(
                    "the group \"{name}\" has {setting}; a group has no heading, so use a panel for that"
                ));
            }
        }
        // Before the aside-in-tab check, so an aside in a row (which may sit in a tab) is told why.
        if panel.aside && panel.row.is_some() {
            return Err(format!(
                "{} is `.aside()` inside a row; an aside shows on every tab beside the main column, so declare it \
                 at the top level",
                what(panel)
            ));
        }
        if panel.collapsed && panel.collapsible {
            return Err(format!(
                "the panel \"{name}\" is both `.collapsed()` (starts closed) and `.collapsible()` (starts open); keep one"
            ));
        }
        // The aside.
        if panel.aside {
            if let Some(tab) = &panel.tab {
                let label = layout
                    .tabs
                    .iter()
                    .find(|candidate| candidate.key == *tab)
                    .map_or(tab.as_str(), |tab| tab.label.as_str());
                return Err(format!(
                    "the panel \"{name}\" is `.aside()` inside the tab \"{label}\"; an aside shows on every tab, \
                     so declare it at the top level"
                ));
            }
            if !holds_field() {
                return Err(format!(
                    "the aside panel \"{name}\" holds no field; put a field in it or drop it"
                ));
            }
        }
        // An empty group or row panel would draw nothing, or a hole in its row.
        if (panel.group || panel.row.is_some()) && !holds_field() {
            return Err(format!("{} holds no field; put a field in it or drop it", what(panel)));
        }
    }
    check_rows(layout)?;
    // A field's own tab is one the layout declares: the browser draws a field on no tab otherwise,
    // and an error on it would switch the form to a tab that isn't there.
    for field in fields {
        let Some(own) = field.tab.as_deref() else { continue };
        if !layout.tabs.iter().any(|tab| tab.key == own) {
            let fix = if layout.tabs.is_empty() {
                "the layout declares no tabs, so drop the field's tab"
            } else {
                "use a tab's key, or drop the field's tab"
            };
            return Err(format!(
                "field `{}` is on the tab `{own}`, and no tab has that key; {fix}",
                field.name
            ));
        }
    }
    // A group's or row panel's fields show on its tab, so a field can't name another one.
    for field in fields {
        let (Some(own), Some(panel)) = (
            field.tab.as_deref(),
            field.panel.as_deref().and_then(|name| layout.panel(name)),
        ) else {
            continue;
        };
        if (panel.group || panel.row.is_some()) && panel.tab.as_deref() != Some(own) {
            return Err(format!(
                "field `{}` names {}, and its {} \"{}\" is on {}; drop the field's tab or move the {}",
                field.name,
                tab_name(layout, Some(own)),
                if panel.group { "group" } else { "panel" },
                panel.name,
                tab_name(layout, panel.tab.as_deref()),
                if panel.group { "group" } else { "panel" },
            ));
        }
    }
    // Spans.
    for field in fields {
        let Some(FieldSpan::Cols(n)) = field.span else {
            continue;
        };
        let panel = field.panel.as_deref().and_then(|name| layout.panel(name));
        let columns = panel.map_or(DEFAULT_COLUMNS, |panel| panel.columns);
        if n == 0 {
            return Err(format!(
                "field `{}`: `span(0)`; a field spans 1 to its panel's columns, or use `span_full()`",
                field.name
            ));
        }
        if n > columns {
            let place = match (panel, field.panel.as_deref()) {
                (Some(panel), _) if panel.group => format!("its group \"{}\"", panel.name),
                (_, Some(name)) => format!("its panel \"{name}\""),
                (_, None) => "its card".to_owned(),
            };
            return Err(format!(
                "field `{}`: `span({n})` is wider than {place} ({columns} columns); lower it, use `span_full()`, or \
                 raise the panel's `columns`",
                field.name
            ));
        }
    }
    Ok(())
}

/// Rows are main content listed together: one run of `panels` per row, its stacks 0, 1(, 2) in
/// order, one weight per stack, all on one tab.
fn check_rows(layout: &FormLayout) -> Result<(), String> {
    // First that each row is one run, so a split row isn't reported as a short one.
    let mut runs: Vec<&str> = Vec::new();
    for (index, panel) in layout.panels.iter().enumerate() {
        let Some(row) = &panel.row else { continue };
        let continues = index > 0
            && layout.panels[index - 1]
                .row
                .as_ref()
                .is_some_and(|previous| previous.key == row.key);
        if !continues {
            if runs.contains(&row.key.as_str()) {
                return Err(format!(
                    "the row \"{}\" is split: {} sits apart from the rest of its row; list a row's panels together",
                    row.key,
                    what(panel)
                ));
            }
            runs.push(&row.key);
        }
    }
    let mut index = 0;
    while index < layout.panels.len() {
        let Some(row) = &layout.panels[index].row else {
            index += 1;
            continue;
        };
        let key = row.key.as_str();
        let start = index;
        let mut stack = 0_u8;
        let mut weight = None;
        while let Some(panel) = layout.panels.get(index) {
            let Some(place) = panel.row.as_ref().filter(|place| place.key == key) else {
                break;
            };
            if !(1..=3).contains(&place.weight) {
                return Err(format!(
                    "{} sits in a row's stack with weight {}; a weight is 1 to 3",
                    what(panel),
                    place.weight
                ));
            }
            if panel.tab != layout.panels[start].tab {
                return Err(format!(
                    "the row \"{key}\" spans {} and {}; a row sits on one tab",
                    tab_name(layout, layout.panels[start].tab.as_deref()),
                    tab_name(layout, panel.tab.as_deref())
                ));
            }
            if index == start {
                if place.stack != 0 {
                    return Err(format!(
                        "the row \"{key}\" starts with stack {}; its stacks run 0, 1 and 2, in order",
                        place.stack
                    ));
                }
            } else if stack.checked_add(1) == Some(place.stack) {
                stack = place.stack;
                weight = None;
            } else if place.stack != stack {
                return Err(format!(
                    "{} is in stack {} of the row \"{key}\" after stack {stack}; its stacks run 0, 1 and 2, in order, \
                     each listed once",
                    what(panel),
                    place.stack
                ));
            }
            match weight {
                Some(earlier) if earlier != place.weight => {
                    return Err(format!(
                        "stack {stack} of the row \"{key}\" has weights {earlier} and {}; give its panels one weight",
                        place.weight
                    ));
                }
                _ => weight = Some(place.weight),
            }
            index += 1;
        }
        let stacks = usize::from(stack) + 1;
        if !(2..=3).contains(&stacks) {
            return Err(format!(
                "the row \"{key}\" has {stacks} stack{}, and a row has 2 or 3; add stacks, or use the panels without a \
                 row",
                if stacks == 1 { "" } else { "s" }
            ));
        }
    }
    Ok(())
}

// --- the manifest --------------------------------------------------------------------------

/// The actor's layout: what [`project`] publishes, typed, for the manifest and `inspect`.
#[derive(Clone, Debug)]
pub(crate) struct Projected<'a> {
    /// The tabs holding one of the actor's fields.
    pub(crate) tabs: Vec<&'a FormTab>,
    /// The panels and groups holding one of the actor's fields, with their rows as the actor
    /// sees them.
    pub(crate) panels: Vec<FormPanel>,
    /// Whether the form gets the wide column: an aside, a 3–4 column panel or a row of two or
    /// more stacks remains.
    pub(crate) wide: bool,
}

/// `layout` as the actor holding `fields` sees it. A panel or group stays when it holds one of
/// the fields. In each row, the surviving stacks are numbered again from 0, and a row left with
/// one stack loses `row` (its panels take the full width); backroom's own row keys are numbered
/// again over the rows that remain. So nothing published shows that a stack or a row is hidden.
pub(crate) fn projected<'a>(layout: &'a FormLayout, fields: &[&FieldDef]) -> Projected<'a> {
    let holds_panel = |name: &str| fields.iter().any(|field| field.panel.as_deref() == Some(name));
    let mut panels: Vec<FormPanel> = layout
        .panels
        .iter()
        .filter(|panel| holds_panel(&panel.name))
        .cloned()
        .collect();
    let mut generated = 0;
    let mut index = 0;
    while index < panels.len() {
        let Some(key) = panels[index].row.as_ref().map(|row| row.key.clone()) else {
            index += 1;
            continue;
        };
        let end = index
            + panels[index..]
                .iter()
                .take_while(|panel| panel.row.as_ref().is_some_and(|row| row.key == key))
                .count();
        let mut declared: Vec<u8> = panels[index..end]
            .iter()
            .filter_map(|panel| panel.row.as_ref().map(|row| row.stack))
            .collect();
        declared.dedup();
        if declared.len() < 2 {
            for panel in &mut panels[index..end] {
                panel.row = None;
            }
        } else {
            let renamed = panels[index].row.as_ref().is_some_and(|row| row.generated).then(|| {
                generated += 1;
                format!("row-{generated}")
            });
            for panel in &mut panels[index..end] {
                if let Some(row) = &mut panel.row {
                    let stack = declared
                        .iter()
                        .position(|stack| *stack == row.stack)
                        .unwrap_or_default();
                    row.stack = u8::try_from(stack).unwrap_or(u8::MAX);
                    if let Some(key) = &renamed {
                        row.key.clone_from(key);
                    }
                }
            }
        }
        index = end;
    }
    let tabs: Vec<&FormTab> = layout
        .tabs
        .iter()
        .filter(|tab| {
            fields
                .iter()
                .any(|field| layout.tab_of(field) == Some(tab.key.as_str()))
        })
        .collect();
    let wide = panels
        .iter()
        .any(|panel| panel.aside || panel.columns >= 3 || panel.row.is_some());
    Projected { tabs, panels, wide }
}

/// The narrowest a stack gets before a row's stacks sit one under the other, in rem: below it a
/// stack's labels and inputs wrap badly.
pub(crate) const STACK_MIN_REM: u32 = 14;

/// The container width (rem) from which a row of stacks with these `weights` sits side by side:
/// the narrowest stack gets [`STACK_MIN_REM`], and each gap between stacks takes 1 rem. The
/// browser bundle keeps one container-query class per value this can reach.
pub(crate) fn threshold_rem(weights: &[u8]) -> u32 {
    let total: u32 = weights.iter().copied().map(u32::from).sum();
    let least = weights.iter().copied().min().map_or(1, u32::from).max(1);
    let gaps = u32::try_from(weights.len().saturating_sub(1)).unwrap_or_default();
    STACK_MIN_REM * total / least + gaps
}

/// `layout` as the actor's manifest lists it: only tabs and panels holding a field in `fields`
/// (the actor's manifest fields), rows as the actor sees them, and `wide` when an aside, a 3–4
/// column panel or a row of two or more stacks remains.
pub fn project(layout: &FormLayout, fields: &[&FieldDef]) -> Value {
    serde_json::to_value(manifest(layout, fields)).unwrap()
}

pub(crate) fn manifest(layout: &FormLayout, fields: &[&FieldDef]) -> crate::wire::manifest::FormLayout {
    let Projected { tabs, panels, wide } = projected(layout, fields);
    crate::wire::manifest::FormLayout {
        tabs: tabs.into_iter().cloned().collect(),
        panels,
        wide,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::FieldType;
    use serde_json::json;

    fn decl(name: &str, tab: Option<&str>) -> PanelDecl {
        PanelDecl::new(name, tab.map(str::to_owned).as_ref(), false, None)
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Catalog"), "catalog");
        assert_eq!(slug("  Shipping & Returns! "), "shipping-returns");
        assert_eq!(slug("Prix d'été"), "prix-d-été");
        assert_eq!(slug("!!"), "");
    }

    #[test]
    fn top_level_panels_join_the_first_tab_after_its_own_and_asides_come_last() {
        let mut aside = decl("Status", None);
        aside.aside = true;
        let layout = LayoutDecl {
            tabs: vec!["Catalog".into(), "Attributes".into()],
            panels: vec![
                decl("Internal", None),
                aside,
                decl("Basics", Some("Catalog")),
                decl("More", Some("Attributes")),
            ],
            ..LayoutDecl::default()
        }
        .build();
        let order: Vec<(&str, Option<&str>)> = layout
            .panels
            .iter()
            .map(|panel| (panel.name.as_str(), panel.tab.as_deref()))
            .collect();
        assert_eq!(
            order,
            [
                ("Basics", Some("catalog")),
                ("Internal", Some("catalog")),
                ("More", Some("attributes")),
                ("Status", None),
            ]
        );
    }

    #[test]
    fn projection_keeps_only_what_holds_a_field_and_orphans_join_the_first_tab() {
        let layout = LayoutDecl {
            tabs: vec!["Catalog".into(), "Secret".into()],
            panels: vec![decl("Basics", Some("Catalog")), decl("Hidden", Some("Secret"))],
            ..LayoutDecl::default()
        }
        .build();
        let mut name = FieldDef::new("name", FieldType::String);
        name.panel = Some("Basics".into());
        let orphan = FieldDef::new("orphan", FieldType::String);
        assert_eq!(layout.tab_of(&orphan), Some("catalog"));
        let projected = project(&layout, &[&name, &orphan]);
        assert_eq!(projected["tabs"], json!([{ "key": "catalog", "label": "Catalog" }]));
        assert_eq!(projected["panels"].as_array().map(Vec::len), Some(1));
        assert_eq!(projected["wide"], false);
    }

    fn leaf(name: &str, tab: Option<&str>, row: usize, stack: u8, weight: u8) -> PanelDecl {
        PanelDecl::new(name, tab.map(str::to_owned).as_ref(), false, Some((row, stack, weight)))
    }

    fn group(name: &str, tab: Option<&str>, row: Option<(usize, u8, u8)>) -> PanelDecl {
        PanelDecl::new(name, tab.map(str::to_owned).as_ref(), true, row)
    }

    /// A panel's name, tab, row place (key, stack, weight) and whether it is a group.
    type Place = (String, Option<String>, Option<(String, u8, u8)>, bool);

    /// Each panel's [`Place`], in order.
    fn places(layout: &FormLayout) -> Vec<Place> {
        layout
            .panels
            .iter()
            .map(|panel| {
                (
                    panel.name.clone(),
                    panel.tab.clone(),
                    panel.row.as_ref().map(|row| (row.key.clone(), row.stack, row.weight)),
                    panel.group,
                )
            })
            .collect()
    }

    fn at(name: &str, tab: Option<&str>, row: Option<(&str, u8, u8)>, group: bool) -> Place {
        (
            name.to_owned(),
            tab.map(str::to_owned),
            row.map(|(key, stack, weight)| (key.to_owned(), stack, weight)),
            group,
        )
    }

    #[test]
    fn rows_keep_their_panels_together_wherever_they_are_declared() {
        let mut aside = decl("Status", None);
        aside.aside = true;
        // A top-level row with tabs joins the first tab after the tab's own panels; a row in a
        // later tab stays there; asides come last.
        let layout = LayoutDecl {
            tabs: vec!["Catalog".into(), "Attributes".into()],
            panels: vec![
                leaf("Pricing", None, 1, 0, 3),
                group("restock", None, Some((1, 0, 3))),
                leaf("Inventory", None, 1, 1, 2),
                aside,
                decl("Basics", Some("Catalog")),
                group("loose", Some("Catalog"), None),
                leaf("Size", Some("Attributes"), 2, 0, 1),
                leaf("Colour", Some("Attributes"), 2, 1, 1),
            ],
            ..LayoutDecl::default()
        }
        .build();
        assert_eq!(
            places(&layout),
            [
                at("Basics", Some("catalog"), None, false),
                at("loose", Some("catalog"), None, true),
                at("Pricing", Some("catalog"), Some(("row-1", 0, 3)), false),
                at("restock", Some("catalog"), Some(("row-1", 0, 3)), true),
                at("Inventory", Some("catalog"), Some(("row-1", 1, 2)), false),
                at("Size", Some("attributes"), Some(("row-2", 0, 1)), false),
                at("Colour", Some("attributes"), Some(("row-2", 1, 1)), false),
                at("Status", None, None, false),
            ]
        );
        // Without tabs, everything stays in declaration order.
        let layout = LayoutDecl {
            panels: vec![
                decl("Basics", None),
                leaf("Pricing", None, 1, 0, 1),
                leaf("Inventory", None, 1, 1, 1),
                group("notes", None, None),
            ],
            ..LayoutDecl::default()
        }
        .build();
        assert_eq!(
            places(&layout),
            [
                at("Basics", None, None, false),
                at("Pricing", None, Some(("row-1", 0, 1)), false),
                at("Inventory", None, Some(("row-1", 1, 1)), false),
                at("notes", None, None, true),
            ]
        );
    }

    fn placed(name: &str, panel: &str) -> FieldDef {
        let mut field = FieldDef::new(name, FieldType::String);
        field.panel = Some(panel.to_owned());
        field
    }

    /// A three-stack generated row (`a` | `b` | `c`), then a two-stack one (`d` | `e`), and a
    /// hand-built row (`f` | `g`).
    fn three_rows() -> FormLayout {
        let mut layout = LayoutDecl {
            panels: vec![
                leaf("a", None, 1, 0, 3),
                leaf("b", None, 1, 1, 2),
                leaf("c", None, 1, 2, 1),
                leaf("d", None, 2, 0, 1),
                leaf("e", None, 2, 1, 1),
            ],
            ..LayoutDecl::default()
        }
        .build();
        layout.panels.push(FormPanel::new("f").row("prices", 0, 1));
        layout.panels.push(FormPanel::new("g").row("prices", 1, 2));
        layout
    }

    fn rows_of(projected: &Value) -> Vec<(String, Value)> {
        projected["panels"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|panel| {
                (
                    panel["name"].as_str().unwrap_or_default().to_owned(),
                    panel["row"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn a_hidden_stack_or_row_leaves_no_trace_in_the_projection() {
        let layout = three_rows();
        let fields: Vec<FieldDef> = ["a", "b", "c", "d", "e", "f", "g"]
            .iter()
            .map(|name| placed(name, name))
            .collect();
        let pick = |names: &[&str]| -> Vec<&FieldDef> {
            fields
                .iter()
                .filter(|field| names.contains(&field.name.as_str()))
                .collect()
        };
        // Stack 0 of three hidden: the survivors are numbered 0 and 1 again.
        let projected = project(&layout, &pick(&["b", "c", "d", "e"]));
        assert_eq!(
            rows_of(&projected),
            [
                ("b".to_owned(), json!({ "key": "row-1", "stack": 0, "weight": 2 })),
                ("c".to_owned(), json!({ "key": "row-1", "stack": 1, "weight": 1 })),
                ("d".to_owned(), json!({ "key": "row-2", "stack": 0, "weight": 1 })),
                ("e".to_owned(), json!({ "key": "row-2", "stack": 1, "weight": 1 })),
            ]
        );
        assert_eq!(projected["wide"], true);
        // The first row hidden: the second is published as `row-1`; the author's key stays.
        let projected = project(&layout, &pick(&["d", "e", "f", "g"]));
        assert_eq!(
            rows_of(&projected),
            [
                ("d".to_owned(), json!({ "key": "row-1", "stack": 0, "weight": 1 })),
                ("e".to_owned(), json!({ "key": "row-1", "stack": 1, "weight": 1 })),
                ("f".to_owned(), json!({ "key": "prices", "stack": 0, "weight": 1 })),
                ("g".to_owned(), json!({ "key": "prices", "stack": 1, "weight": 2 })),
            ]
        );
        // One stack left of each: no `row` at all, so no key is spent, and `wide` follows (no
        // aside and no 3–4 column panel here, so only a row could make it wide).
        let projected = project(&layout, &pick(&["a", "e", "f"]));
        assert_eq!(
            rows_of(&projected),
            [
                ("a".to_owned(), Value::Null),
                ("e".to_owned(), Value::Null),
                ("f".to_owned(), Value::Null),
            ]
        );
        assert!(
            projected["panels"][0].get("row").is_none(),
            "an absent row isn't `null`"
        );
        assert_eq!(projected["wide"], false);
        // A row left with one stack before one that keeps two: the survivor is `row-1`.
        let projected = project(&layout, &pick(&["a", "d", "e"]));
        assert_eq!(projected["panels"][1]["row"]["key"], "row-1");
        assert_eq!(projected["wide"], true);
    }

    #[test]
    fn a_group_without_a_visible_field_is_dropped_and_an_unconfigured_layout_is_unchanged() {
        let layout = FormLayout::new(Vec::new(), vec![FormPanel::new("Basics"), FormPanel::group("restock")]);
        let name = placed("name", "Basics");
        let projected = project(&layout, &[&name]);
        assert_eq!(
            projected,
            json!({ "tabs": [], "panels": [{ "name": "Basics", "tab": null, "columns": 2, "aside": false,
                    "collapsed": false, "description": null }], "wide": false })
        );
        let cutoff = placed("cutoff", "restock");
        let projected = project(&layout, &[&name, &cutoff]);
        assert_eq!(projected["panels"][1]["group"], true);
        assert_eq!(
            project(&FormLayout::default(), &[&name]),
            json!({ "tabs": [], "panels": [], "wide": false })
        );
    }

    /// `check_layout`'s message for `panels` with one field in each panel (or as given).
    fn refused(tabs: &[&str], panels: Vec<FormPanel>, fields: Vec<FieldDef>) -> String {
        let tabs = tabs.iter().map(|name| FormTab::new(slug(name), *name)).collect();
        let fields = if fields.is_empty() {
            panels
                .iter()
                .map(|panel| placed(&format!("in_{}", panel.name), &panel.name))
                .collect()
        } else {
            fields
        };
        match check_layout(&FormLayout::new(tabs, panels), &fields) {
            Ok(()) => "accepted".to_owned(),
            Err(message) => message,
        }
    }

    fn row(name: &str, key: &str, stack: u8, weight: u8) -> FormPanel {
        FormPanel::new(name).row(key, stack, weight)
    }

    #[test]
    fn hand_built_rows_are_checked() {
        let fine = vec![row("a", "r", 0, 2), row("b", "r", 0, 2), row("c", "r", 1, 1)];
        assert_eq!(refused(&[], fine, Vec::new()), "accepted");
        let cases: Vec<(Vec<FormPanel>, &str)> = vec![
            (
                vec![row("a", "r", 0, 1), FormPanel::new("x"), row("b", "r", 1, 1)],
                "the row \"r\" is split: the panel \"b\" sits apart from the rest of its row; list a row's panels together",
            ),
            (
                vec![row("a", "r", 1, 1), row("b", "r", 0, 1)],
                "the row \"r\" starts with stack 1; its stacks run 0, 1 and 2, in order",
            ),
            (
                vec![row("a", "r", 0, 1), row("b", "r", 2, 1)],
                "the panel \"b\" is in stack 2 of the row \"r\" after stack 0; its stacks run 0, 1 and 2, in order, each \
                 listed once",
            ),
            (
                vec![row("a", "r", 0, 1), row("b", "r", 1, 1), row("c", "r", 0, 1)],
                "the panel \"c\" is in stack 0 of the row \"r\" after stack 1; its stacks run 0, 1 and 2, in order, each \
                 listed once",
            ),
            (
                vec![row("a", "r", 0, 1)],
                "the row \"r\" has 1 stack, and a row has 2 or 3; add stacks, or use the panels without a row",
            ),
            (
                vec![
                    row("a", "r", 0, 1),
                    row("b", "r", 1, 1),
                    row("c", "r", 2, 1),
                    row("d", "r", 3, 1),
                ],
                "the row \"r\" has 4 stacks, and a row has 2 or 3; add stacks, or use the panels without a row",
            ),
            (
                vec![row("a", "r", 0, 1), row("b", "r", 0, 2), row("c", "r", 1, 1)],
                "stack 0 of the row \"r\" has weights 1 and 2; give its panels one weight",
            ),
            (
                vec![row("a", "r", 0, 0), row("b", "r", 1, 1)],
                "the panel \"a\" sits in a row's stack with weight 0; a weight is 1 to 3",
            ),
            (
                vec![row("a", "r", 0, 1), row("b", "r", 1, 4)],
                "the panel \"b\" sits in a row's stack with weight 4; a weight is 1 to 3",
            ),
            (
                vec![row("a", "r", 0, 1), row("b", "r", 1, 1).aside(true)],
                "the panel \"b\" is `.aside()` inside a row; an aside shows on every tab beside the main column, so \
                 declare it at the top level",
            ),
            (
                vec![FormPanel::group("Re stock")],
                "the group key \"Re stock\" isn't a key: use lower-case letters, digits, `-` and `_`, starting with a \
                 letter (at most 40)",
            ),
            (
                vec![row("a", "Prices", 0, 1), row("b", "Prices", 1, 1)],
                "the panel \"a\" is in the row \"Prices\", which isn't a key: use lower-case letters, digits, `-` and \
                 `_`, starting with a letter (at most 40)",
            ),
            (
                vec![FormPanel::new("k"), FormPanel::group("k")],
                "the group \"k\" has the same name as the panel \"k\"; rename one",
            ),
            (
                vec![FormPanel::group("k"), FormPanel::new("k")],
                "the group \"k\" has the same name as the panel \"k\"; rename one",
            ),
            (
                vec![FormPanel::group("k"), FormPanel::group("k")],
                "the group \"k\" is declared twice; declare it once",
            ),
            (
                vec![FormPanel::group("k").description("Text")],
                "the group \"k\" has a description; a group has no heading, so use a panel for that",
            ),
            (
                vec![FormPanel::group("k").collapsed(true)],
                "the group \"k\" has `.collapsed()`; a group has no heading, so use a panel for that",
            ),
            (
                vec![FormPanel::group("k").collapsible(true)],
                "the group \"k\" has `.collapsible()`; a group has no heading, so use a panel for that",
            ),
            (
                vec![FormPanel::group("k").aside(true)],
                "the group \"k\" has `.aside()`; a group has no heading, so use a panel for that",
            ),
        ];
        for (panels, message) in cases {
            assert_eq!(refused(&[], panels, Vec::new()), message);
        }
        // An aside panel in a row on a tab is told about the row, not the tab.
        assert_eq!(
            refused(
                &["Catalog"],
                vec![
                    row("a", "r", 0, 1).tab("catalog"),
                    row("b", "r", 1, 1).tab("catalog").aside(true)
                ],
                Vec::new()
            ),
            "the panel \"b\" is `.aside()` inside a row; an aside shows on every tab beside the main column, so declare \
             it at the top level"
        );
        assert_eq!(
            refused(
                &["Catalog", "More"],
                vec![row("a", "r", 0, 1).tab("catalog"), row("b", "r", 1, 1).tab("more")],
                Vec::new()
            ),
            "the row \"r\" spans the tab \"Catalog\" and the tab \"More\"; a row sits on one tab"
        );
    }

    #[test]
    fn hand_built_groups_and_row_panels_hold_their_fields_on_their_tab() {
        let tabs = ["Catalog", "More"];
        assert_eq!(
            refused(
                &[],
                vec![FormPanel::group("k"), FormPanel::new("x")],
                vec![placed("name", "x")]
            ),
            "the group \"k\" holds no field; put a field in it or drop it"
        );
        assert_eq!(
            refused(
                &[],
                vec![row("a", "r", 0, 1), row("b", "r", 1, 1)],
                vec![placed("name", "a")]
            ),
            "the panel \"b\" holds no field; put a field in it or drop it"
        );
        // A plain panel holding nothing stays accepted, as before rows and groups.
        assert_eq!(
            refused(
                &[],
                vec![FormPanel::new("x"), FormPanel::new("y")],
                vec![placed("name", "x")]
            ),
            "accepted"
        );
        let mut field = placed("cutoff", "k");
        field.tab = Some("more".to_owned());
        assert_eq!(
            refused(&tabs, vec![FormPanel::group("k").tab("catalog")], vec![field.clone()]),
            "field `cutoff` names the tab \"More\", and its group \"k\" is on the tab \"Catalog\"; drop the field's tab \
             or move the group"
        );
        field.panel = Some("a".to_owned());
        assert_eq!(
            refused(
                &tabs,
                vec![row("a", "r", 0, 1).tab("catalog"), row("b", "r", 1, 1).tab("catalog")],
                vec![field.clone(), placed("other", "b")]
            ),
            "field `cutoff` names the tab \"More\", and its panel \"a\" is on the tab \"Catalog\"; drop the field's tab \
             or move the panel"
        );
        // A plain panel keeps the field's own tab winning.
        field.panel = Some("x".to_owned());
        assert_eq!(
            refused(&tabs, vec![FormPanel::new("x").tab("catalog")], vec![field]),
            "accepted"
        );
        let mut wide = placed("notes", "k");
        wide.span = Some(FieldSpan::Cols(3));
        assert_eq!(
            refused(&[], vec![FormPanel::group("k")], vec![wide]),
            "field `notes`: `span(3)` is wider than its group \"k\" (2 columns); lower it, use `span_full()`, or raise \
             the panel's `columns`"
        );
    }

    #[test]
    fn a_hand_built_row_of_many_stacks_is_refused_without_overflowing() {
        // Stacks 0 to 255 run in order, so the counter reaches the top of its range; the panel
        // after them goes back to 0, which is out of order, not an overflow.
        let mut panels: Vec<FormPanel> = (0..=255_u8)
            .map(|stack| row(&format!("p{stack}"), "r", stack, 1))
            .collect();
        panels.push(row("back", "r", 0, 1));
        assert_eq!(
            refused(&[], panels, Vec::new()),
            "the panel \"back\" is in stack 0 of the row \"r\" after stack 255; its stacks run 0, 1 and 2, in order, \
             each listed once"
        );
    }

    #[test]
    fn a_panel_on_a_tab_no_tab_has_is_refused() {
        assert_eq!(
            refused(&["Main"], vec![FormPanel::new("Billing").tab("billing")], Vec::new()),
            "the panel \"Billing\" is on the tab `billing`, and no tab has that key; use a tab's key, or drop the \
             panel's tab"
        );
        assert_eq!(
            refused(&[], vec![FormPanel::group("restock").tab("main")], Vec::new()),
            "the group \"restock\" is on the tab `main`, and no tab has that key; use a tab's key, or drop the \
             panel's tab"
        );
        assert_eq!(
            refused(&["Main"], vec![FormPanel::new("Billing").tab("main")], Vec::new()),
            "accepted"
        );
    }

    #[test]
    fn a_field_on_a_tab_no_tab_has_is_refused() {
        let on = |name: &str, tab: &str| {
            let mut field = FieldDef::new(name, FieldType::String);
            field.tab = Some(tab.to_owned());
            field
        };
        assert_eq!(
            refused(
                &["Main", "Audit"],
                Vec::new(),
                vec![on("name", "main"), on("code", "man")]
            ),
            "field `code` is on the tab `man`, and no tab has that key; use a tab's key, or drop the field's tab"
        );
        assert_eq!(
            refused(&[], Vec::new(), vec![on("code", "main")]),
            "field `code` is on the tab `main`, and no tab has that key; the layout declares no tabs, so drop \
             the field's tab"
        );
        assert_eq!(
            refused(
                &["Main", "Audit"],
                Vec::new(),
                vec![on("name", "main"), on("code", "audit")]
            ),
            "accepted"
        );
    }

    #[test]
    fn a_row_panel_or_a_group_needs_a_name() {
        assert_eq!(
            refused(&[], vec![row("", "prices", 0, 1), row("b", "prices", 1, 1)], Vec::new()),
            "a panel in a row has an empty name, so its fields would be drawn outside the row; name the panel, or \
             use a group (`f.group(\"key\", ..)`, `FormPanel::group(\"key\")`) for untitled fields"
        );
        // A group with no key is refused as a key, in a row or not.
        let group = FormPanel::group("").row("prices", 0, 1);
        assert_eq!(
            refused(&[], vec![group, row("b", "prices", 1, 1)], Vec::new()),
            not_a_key("")
        );
        assert_eq!(refused(&[], vec![FormPanel::group("")], Vec::new()), not_a_key(""));
        // Outside rows an untitled panel stays as it was: its fields join the untitled card.
        assert_eq!(refused(&[], vec![FormPanel::new("")], Vec::new()), "accepted");
    }

    #[test]
    fn a_declared_row_equals_the_same_row_by_hand() {
        let layout = LayoutDecl {
            panels: vec![leaf("Pricing", None, 1, 0, 3), leaf("Inventory", None, 1, 1, 2)],
            ..LayoutDecl::default()
        }
        .build();
        let by_hand = FormLayout::new(
            Vec::new(),
            vec![
                FormPanel::new("Pricing").row("row-1", 0, 3),
                FormPanel::new("Inventory").row("row-1", 1, 2),
            ],
        );
        assert!(layout.panels[0].row.as_ref().is_some_and(|row| row.generated));
        assert_eq!(layout, by_hand);
    }

    #[test]
    fn row_thresholds_are_the_reachable_set() {
        let mut seen = std::collections::BTreeSet::new();
        for a in 1..=3 {
            for b in 1..=3 {
                seen.insert(threshold_rem(&[a, b]));
                for c in 1..=3 {
                    seen.insert(threshold_rem(&[a, b, c]));
                }
            }
        }
        // The browser bundle's table has exactly these (`ROW_AT` in `ui/src/forms/Layout.tsx`).
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            [29, 36, 43, 44, 51, 57, 58, 72, 86, 100]
        );
        assert_eq!(threshold_rem(&[3, 2]), 36);
        assert_eq!(threshold_rem(&[2, 1]), 43);
        assert_eq!(threshold_rem(&[3, 2, 1]), 86);
    }

    #[test]
    fn spans_serialize_as_a_number_or_full() {
        assert_eq!(serde_json::to_value(FieldSpan::Cols(2)).ok(), Some(json!(2)));
        assert_eq!(serde_json::to_value(FieldSpan::Full).ok(), Some(json!("full")));
        assert_eq!(
            serde_json::from_value::<FieldSpan>(json!("full")).ok(),
            Some(FieldSpan::Full)
        );
    }

    /// The same tag twice binds once; a second tag is a clash, reported with the first.
    #[test]
    fn a_panel_binds_one_form_element() {
        let mut copy = leaf("Copy", None, 0, 0, 1);
        copy.bind("x-copy".to_owned());
        copy.bind("x-copy".to_owned());
        let mut words = group("words", None, None);
        words.bind("x-words".to_owned());
        let layout = LayoutDecl {
            panels: vec![copy.clone(), words.clone()],
            ..LayoutDecl::default()
        };
        assert_eq!(layout.clash(), None);
        let built = layout.build();
        let bound: Vec<_> = built.panels.iter().map(|panel| panel.form_element.as_deref()).collect();
        assert_eq!(bound, [Some("x-copy"), Some("x-words")]);
        words.bind("x-other".to_owned());
        words.bind("x-third".to_owned());
        let layout = LayoutDecl {
            panels: vec![copy, words],
            ..LayoutDecl::default()
        };
        assert_eq!(
            layout.clash().as_deref(),
            Some("the group \"words\" is bound to `x-words` and to `x-other`; keep one `.form_element(..)`")
        );
        // The manifest key is absent on an unbound panel.
        let plain = serde_json::to_value(FormPanel::new("Plain")).expect("json");
        assert!(plain.get("form_element").is_none(), "{plain}");
        let bound = serde_json::to_value(FormPanel::group("g").form_element("x-g")).expect("json");
        assert_eq!(bound["form_element"], "x-g");
    }
}
