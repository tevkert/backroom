//! The English texts a panel declares. `backroom:lang:export` seeds a catalog's
//! `app` with them, and `backroom:lang:check` matches a catalog's `app` against them.
//!
//! It walks the declarations themselves, not an actor's manifest: a manifest leaves out whatever
//! that actor can't see, and a catalog serves every viewer.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::PanelRuntime;
use crate::pages::Block;

/// The keys whose string values are presentation text, in a serialized declaration (a field, an
/// action's input schema).
const TEXT_KEYS: [&str; 10] = [
    "label",
    "plural_label",
    "title",
    "help",
    "placeholder",
    "description",
    "panel",
    // A field's link text (`hints.link_label`).
    "link_label",
    // What an empty value shows (`hints.empty_label`).
    "empty_label",
    // A column's explanation (`hints.tooltip`).
    "tooltip",
];

/// A JSON schema's members that map names to schemas: every value is a schema, whatever its name
/// (a property named `default` or `enum` is no keyword).
const SCHEMA_MAPS: [&str; 3] = ["properties", "patternProperties", "$defs"];

/// A serialized field's members that hold no presentation text (names, keys, values, rules).
const NOT_TEXT: [&str; 7] = [
    "name",
    "default",
    "server",
    "rules",
    "tab",
    "raw_json_reason",
    "read_roles",
];

/// A resource's singular and plural labels, the pair an `app` entry's `count` forms are seeded from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Noun {
    /// The singular label (`Product`).
    pub(crate) one: String,
    /// The plural label (`Products`): the `app` key.
    pub(crate) other: String,
}

/// What a panel declares: the distinct texts, and the resource nouns among them.
#[derive(Debug, Default)]
pub(crate) struct Declared {
    pub(crate) texts: BTreeSet<String>,
    pub(crate) nouns: BTreeSet<Noun>,
}

impl Declared {
    fn add(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.texts.insert(text.to_owned());
        }
    }

    fn opt(&mut self, text: Option<&str>) {
        if let Some(text) = text {
            self.add(text);
        }
    }

    /// Every [`TEXT_KEYS`] string in `value`, at any depth, except under `skip` keys.
    fn walk(&mut self, value: &Value, skip: &[&str]) {
        match value {
            Value::Object(map) => {
                // An upload input's `description` is for agents (people read its `help`).
                let upload = crate::files::action_upload::is_upload_property(value);
                for (key, member) in map {
                    if skip.contains(&key.as_str()) || (upload && key == "description") {
                        continue;
                    }
                    if let (true, Value::Object(schemas)) = (SCHEMA_MAPS.contains(&key.as_str()), member) {
                        for schema in schemas.values() {
                            self.walk(schema, &["const", "default", "enum", "examples"]);
                        }
                        continue;
                    }
                    match member {
                        Value::String(text) if TEXT_KEYS.contains(&key.as_str()) => self.add(text),
                        _ => self.walk(member, &["const", "default", "enum", "examples"]),
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.walk(item, &["const", "default", "enum", "examples"]);
                }
            }
            _ => {}
        }
    }

    /// The labels the SPA makes from names in a JSON schema (`humanLabel`): an enum value with no
    /// titled `oneOf` branch, and a property with no `title`, at any depth.
    fn named(&mut self, schema: &Value) {
        match schema {
            // The wire object's `upload` member is no field anyone reads a label of.
            Value::Object(map)
                if !map.contains_key("items") && crate::files::action_upload::is_upload_property(schema) => {}
            Value::Object(map) => {
                let titled = |value: &str| {
                    map.get("oneOf").and_then(Value::as_array).is_some_and(|branches| {
                        branches
                            .iter()
                            .any(|branch| branch["const"] == value && branch["title"].is_string())
                    })
                };
                for value in map.get("enum").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(value) = value.as_str().filter(|value| !titled(value)) {
                        self.add(&spa_humanize(value));
                    }
                }
                if let Some(properties) = map.get("properties").and_then(Value::as_object) {
                    for (name, property) in properties {
                        if !property["title"].is_string() {
                            self.add(&spa_humanize(name));
                        }
                    }
                }
                for (key, member) in map {
                    if let (true, Value::Object(schemas)) = (SCHEMA_MAPS.contains(&key.as_str()), member) {
                        schemas.values().for_each(|schema| self.named(schema));
                    } else if !["const", "default", "enum", "examples"].contains(&key.as_str()) {
                        self.named(member);
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| self.named(item)),
            _ => {}
        }
    }
}

/// The SPA's `humanize` (`lib/utils.ts`): `-` and `_` runs become a space, a lower-case letter
/// followed by a capital is split, and the first letter is capitalized.
fn spa_humanize(name: &str) -> String {
    let mut spaced = String::with_capacity(name.len() + 4);
    let mut previous: Option<char> = None;
    for c in name.chars() {
        if c == '_' || c == '-' {
            if !spaced.ends_with(' ') {
                spaced.push(' ');
            }
        } else {
            if c.is_ascii_uppercase() && previous.is_some_and(|p| p.is_ascii_lowercase()) {
                spaced.push(' ');
            }
            spaced.push(c);
        }
        previous = Some(c);
    }
    let spaced = spaced.trim();
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The resources' plural labels, whose count forms a language file has under `:count products`.
pub(crate) fn plurals(resources: &[std::sync::Arc<dyn crate::resource::ErasedResource>]) -> BTreeSet<String> {
    resources
        .iter()
        .map(|res| res.plural_label().trim().to_owned())
        .collect()
}

/// The texts `runtime`'s panel declares: the brand, dashboard title and environment label; the
/// assistant's name, welcome and suggestions; each resource's labels,
/// group, fields (labels, help, placeholders, option labels, nested shape labels), tabs and panels,
/// related-list labels, the app's actions (labels, descriptions, confirmations, form fields), filters, views,
/// metrics, record widgets and record links; the dashboard widgets; the sidebar links; and the
/// pages with their sections and board widgets.
pub(crate) fn declared(runtime: &PanelRuntime) -> Declared {
    let mut out = Declared::default();
    out.add(runtime.brand());
    out.opt(runtime.dashboard_title());
    out.opt(runtime.environment().map(|(label, _)| label));
    if let Some(words) = runtime.assistant_words() {
        out.opt(words.name.as_deref());
        out.opt(words.welcome.as_deref());
        for prompt in &words.suggestions {
            out.add(prompt);
        }
    }
    for res in runtime.resources() {
        out.add(res.label());
        out.add(res.plural_label());
        out.nouns.insert(Noun {
            one: res.label().trim().to_owned(),
            other: res.plural_label().trim().to_owned(),
        });
        out.opt(res.group());
        // A group's name is a key, never shown, so neither its declaration nor a field naming it
        // as its panel asks for a translation.
        let layout = res.layout();
        for field in res.fields() {
            let in_group = field
                .panel
                .as_deref()
                .and_then(|name| layout.panel(name))
                .is_some_and(|panel| panel.group);
            let schema = field.json_schema();
            if let Ok(mut value) = serde_json::to_value(field) {
                if let (true, Some(map)) = (in_group, value.as_object_mut()) {
                    map.remove("panel");
                }
                out.walk(&value, &NOT_TEXT);
            }
            out.named(&schema);
        }
        for tab in &layout.tabs {
            out.add(&tab.label);
        }
        for panel in layout.panels.iter().filter(|panel| !panel.group) {
            out.add(&panel.name);
            out.opt(panel.description.as_deref());
        }
        for related in res.related() {
            out.opt(related.label.as_deref());
        }
        // The built-in and import actions' text is backroom's own: the SPA keys it by the
        // action's name.
        let own =
            |action: &dyn crate::action::ErasedAction| action.builtin().is_some() || action.import_stage().is_some();
        for action in res.actions().iter().filter(|action| !own(action.as_ref())) {
            out.add(action.label());
            out.add(action.description());
            out.opt(action.confirm_text());
            out.opt(action.confirm_button());
            // The form's fields: the root's own title and description name the input type.
            if let Ok(schema) = action.input_schema() {
                out.walk(schema, &["title", "description", "$schema", "required", "type"]);
                out.named(schema);
            }
        }
        for filter in res.named_filters() {
            out.add(&filter.label);
            out.opt(filter.help.as_deref());
            for (_, label) in &filter.labels {
                out.add(label);
            }
        }
        for view in res.views() {
            out.add(&view.label);
            out.opt(view.help.as_deref());
        }
        for metric in res.metrics() {
            out.add(&metric.label);
            // A header summary's own label (the default ones are backroom's words).
            for summary in &metric.summaries {
                out.opt(summary.label.as_deref());
            }
        }
        // A row tone's label is the app's text, translated through the app catalog.
        for rule in &res.list_shape().tones {
            if rule.label.key().is_none() {
                out.add(rule.label.english());
            }
        }
        for widget in res.record_widgets() {
            out.add(widget.title());
        }
        for label in res.screens().labels() {
            out.add(label);
        }
        for placed in res.list_widgets() {
            out.add(placed.widget().title());
        }
        for link in res.record_links() {
            out.add(link.label());
        }
    }
    for widget in runtime.widgets() {
        out.add(widget.title());
    }
    // The board filters' labels and option labels.
    let filters = runtime
        .layout()
        .filters
        .iter()
        .chain(runtime.pages().iter().flat_map(|page| page.filters.iter()));
    for filter in filters {
        out.add(&filter.label);
        for (_, label) in filter.options_list() {
            out.add(label);
        }
    }
    for link in runtime.nav() {
        out.add(link.label());
        out.opt(link.group_name());
    }
    for page in runtime.pages() {
        out.add(&page.title);
        out.opt(page.group.as_deref());
        out.opt(page.description.as_deref());
        for block in &page.blocks {
            match block {
                Block::Board(board) => {
                    for widget in &board.widgets {
                        out.add(widget.title());
                    }
                }
                Block::Record(section) => out.add(&section.title),
                Block::Actions(group) => out.opt(group.label.as_deref()),
            }
        }
        // The tabs' labels and the page's own actions' text.
        for (_, label) in &page.tabs {
            out.add(label);
        }
    }
    for owner in runtime.page_owners() {
        for action in owner.actions() {
            out.add(action.label());
            out.add(action.description());
            out.opt(action.confirm_text());
            out.opt(action.confirm_button());
            if let Ok(schema) = action.input_schema() {
                out.walk(schema, &["title", "description", "$schema", "required", "type"]);
                out.named(schema);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_takes_text_keys_and_skips_values() {
        let mut out = Declared::default();
        let field = serde_json::json!({
            "name": "status",
            "label": " Status ",
            "help": "Where the order is.",
            "default": { "label": "not text" },
            "option_labels": [{ "value": "paid", "label": "Paid", "description": "Money is in." }],
            "kind": { "type": "struct", "options": [{ "name": "city", "label": "City" }] },
            "placeholder": "",
        });
        out.walk(&field, &NOT_TEXT);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["City", "Money is in.", "Paid", "Status", "Where the order is."]);
    }

    #[test]
    fn an_empty_label_is_text() {
        let mut out = Declared::default();
        let field = serde_json::json!({ "name": "owner_id", "hints": { "empty_label": "Unassigned" } });
        out.walk(&field, &NOT_TEXT);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["Unassigned"]);
    }

    #[test]
    fn a_tooltip_is_text() {
        let mut out = Declared::default();
        let field = serde_json::json!({ "name": "stock", "hints": { "tooltip": "Units on hand" } });
        out.walk(&field, &NOT_TEXT);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["Units on hand"]);
    }

    #[test]
    fn a_link_label_is_text() {
        let mut out = Declared::default();
        let field = serde_json::json!({ "name": "site", "hints": { "link_label": "Visit", "code_lang": "json" } });
        out.walk(&field, &NOT_TEXT);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["Visit"], "the label, not the language");
    }

    #[test]
    fn names_the_spa_humanizes_are_seeded() {
        let mut out = Declared::default();
        let schema = serde_json::json!({
            "type": "object",
            "enum": ["on_hold", "paid"],
            "oneOf": [{ "const": "paid", "title": "Paid up" }],
            "properties": {
                "metaTitle": { "type": "string" },
                "no-index": { "type": "boolean", "title": "Hidden" },
                "nested": { "type": "object", "title": "Nested", "properties": { "zip_code": {} } },
                "default": { "type": "object", "title": "Fallback", "properties": { "inner_name": {} } },
            },
            "default": { "enum": ["not_text"] },
        });
        out.named(&schema);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["Inner name", "Meta Title", "On hold", "Zip code"]);
    }

    #[test]
    fn a_property_named_like_a_keyword_is_walked() {
        let mut out = Declared::default();
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "default": { "type": "string", "title": "Default choice", "description": "Used when none is set." },
                "enum": { "type": "string", "title": "Listed" },
            },
            "default": { "title": "not text" },
        });
        out.walk(&schema, &["title", "description", "default"]);
        let texts: Vec<&str> = out.texts.iter().map(String::as_str).collect();
        assert_eq!(texts, ["Default choice", "Listed", "Used when none is set."]);
    }
}
