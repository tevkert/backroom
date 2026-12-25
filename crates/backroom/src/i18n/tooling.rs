//! What `backroom:lang:export` writes and what `backroom:lang:check` reports, as
//! functions over language files (the commands in `commands.rs` only read files and print).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::{Map, Value};

use super::catalog::{self, CATEGORIES, Catalog};
use super::declared::{Declared, Noun};
use super::files::{self, LOWERCASE, Lines, NAME, PREFIX};
use super::{messages, plural_categories, server};

/// The categories `locale` needs, and whether its plural rules are known (else only `other`).
fn needed(locale: &str) -> (Vec<&'static str>, bool) {
    if let Some(categories) = plural_categories::categories(locale) {
        return (categories.to_vec(), true);
    }
    let categories = server::categories(locale);
    if categories.len() > 1 {
        (categories, true)
    } else {
        (vec!["other"], false)
    }
}

/// A plural object with the categories `locale` needs: `one` from `one`, the rest from `other`.
fn seeded_forms(locale: &str, one: &str, other: &str) -> Value {
    let (categories, _) = needed(locale);
    let forms: Map<String, Value> = categories
        .iter()
        .map(|category| {
            let text = if *category == "one" { one } else { other };
            ((*category).to_owned(), Value::String(text.to_owned()))
        })
        .collect();
    Value::Object(forms)
}

/// Every entry of a language file, untranslated ones too.
pub(crate) type Entries = BTreeMap<String, Value>;

/// The entries of the language file `json`.
///
/// # Errors
///
/// It isn't one.
pub(crate) fn entries(json: &str) -> Result<Entries, String> {
    files::parse(json.as_bytes())?;
    serde_json::from_str(json).map_err(|error| error.to_string())
}

/// The translations `--from` brings: a language file's, or an old catalog's as a language file has
/// them, with what to tell about those it couldn't take over. What backroom ships in the same words
/// is left out, and so are texts still in English, which the old export wrote for every text to
/// translate. `nouns` are the resource labels of every panel, which may share the catalog.
///
/// # Errors
///
/// The file is neither, or an old catalog of another language.
pub(crate) fn translations(json: &str, locale: &str, nouns: &BTreeSet<Noun>) -> Result<(Lines, Vec<String>), String> {
    if !files::is_old_catalog(json.as_bytes()) {
        return Ok((files::parse(json.as_bytes())?, Vec::new()));
    }
    let old = Catalog::parse(json)?;
    if files::normalize(&old.locale) != files::normalize(locale) {
        return Err(format!("is a `{}` catalog, not `{locale}`", old.locale));
    }
    let (mut lines, mut lost) = (Lines::new(), Vec::new());
    for (key, value) in &old.strings {
        let Some(english) = catalog::english(key) else {
            lost.push(format!("`{key}`: backroom no longer has this text"));
            continue;
        };
        let form = |category: &str| english.get(category).unwrap_or(&english).as_str().unwrap_or_default();
        if is_seed(value, form("one"), form("other")) {
            continue;
        }
        let Some(value) = files::translated(value.clone()) else {
            lost.push(without_other(key, value));
            continue;
        };
        let native = files::to_native(&value);
        if shows(&files::from_native(key, &native, &english, &mut Vec::new())) == shows(&value) {
            lines.insert(format!("{PREFIX}{key}"), native);
        } else {
            lost.push(format!(
                "`{key}`: {value} can't be written in a language file. It may use only the placeholders its \
                 English has, each followed by something else than a letter, a digit or `_`"
            ));
        }
    }
    if old.name != old.locale {
        lines.insert(NAME.to_owned(), Value::String(old.name.clone()));
    }
    lines.insert(LOWERCASE.to_owned(), Value::String(old.lowercase_labels.to_string()));
    // A regional catalog keeps them: the app's file of the broader language may say something else.
    if files::is_shipped(locale) {
        let shipped = files::shipped(locale);
        lines.retain(|key, value| shipped.get(key) != Some(value));
    }
    // A count label is found by the plural, so forms that sit on a singular move to each plural it
    // has, unless that has its own: the panel read those first. Two that differ under one key are
    // named.
    let (mut on_plurals, mut on_singulars) = (Vec::new(), Vec::new());
    let mut english_texts = 0;
    for (english, entry) in &old.app {
        if let Some(label) = entry.as_str().or_else(|| entry["label"].as_str()) {
            let own = english.strip_prefix(PREFIX);
            if label == english {
                english_texts += 1;
            } else if own.is_some_and(|key| catalog::english(key).is_some()) || [NAME, LOWERCASE].contains(&&**english)
            {
                lost.push(format!(
                    "`{english}`: this key is one of the panel's own texts, so the app's text can't keep it"
                ));
            } else {
                lines.insert(english.clone(), Value::String(label.to_owned()));
            }
        }
        let Some(count) = entry.get("count") else { continue };
        let of_label: Vec<&Noun> = nouns
            .iter()
            .filter(|noun| [&noun.one, &noun.other].contains(&english))
            .collect();
        if of_label.iter().any(|noun| is_seed(count, &noun.one, &noun.other)) {
            continue;
        }
        let Some(count) = files::translated(count.clone()) else {
            if !is_seed(count, "", "") {
                lost.push(without_other(english, count));
            }
            continue;
        };
        let forms = files::map_forms(&count, |_, noun| format!(":count {noun}"));
        if of_label.is_empty() {
            lost.push(format!(
                "`{english}`: no resource has this plural label, so nothing uses its count forms; they are \
                 under `{}`",
                files::count_key(english)
            ));
        }
        if of_label.is_empty() || of_label.iter().any(|noun| &noun.other == english) {
            on_plurals.push((english, forms.clone()));
        }
        for noun in of_label.iter().filter(|noun| &noun.other != english) {
            on_singulars.push((&noun.other, forms.clone()));
        }
    }
    if english_texts > 0 {
        lost.push(format!(
            "{english_texts} of the app's texts were still in English, and are left to translate"
        ));
    }
    for (plural, forms) in on_plurals.into_iter().chain(on_singulars) {
        let key = files::count_key(plural);
        if lines.get(&key).is_some_and(|there| *there != forms) {
            lost.push(format!(
                "`{plural}`: its count forms differ from another entry's under `{key}`, which was kept"
            ));
        } else {
            lines.insert(key, forms);
        }
    }
    lines.retain(|_, value| value.as_str() != Some(""));
    Ok((lines, lost))
}

/// Whether `value` is what the old export wrote for a text to translate: the English of `one` in the
/// category `one`, and of `other` in every other. Empty forms say nothing.
fn is_seed(value: &Value, one: &str, other: &str) -> bool {
    let seed = |text: &Value, english: &str| text.as_str().is_some_and(|text| text.is_empty() || text == english);
    match value {
        Value::Object(forms) => forms
            .iter()
            .all(|(category, text)| seed(text, if category == "one" { one } else { other })),
        text => seed(text, other),
    }
}

/// What to say of plural forms whose `other` is empty.
fn without_other(key: &str, forms: &Value) -> String {
    format!("`{key}`: {forms} has an empty `other`, so Laravel takes it as untranslated")
}

/// What the panel makes of `value`: its text with every placeholder marked and every escaped brace
/// written out.
fn shows(value: &Value) -> Value {
    files::map_forms(value, |_, text| {
        messages::fill(text, |name| Some(format!("\u{1}{name}\u{2}")))
    })
}

/// What an export adds to a language file.
pub(crate) struct Export<'a> {
    pub(crate) locale: &'a str,
    /// The file's entries now.
    pub(crate) existing: Entries,
    /// What the panel already finds, in any file.
    pub(crate) found: &'a Lines,
    /// The translations `--from` brings.
    pub(crate) from: Lines,
    /// Every text of the panel's own, also those a shipped language has.
    pub(crate) all: bool,
}

/// An exported language file.
#[derive(Debug)]
pub(crate) struct Exported {
    /// The file's text, as `lang:publish` writes it.
    pub(crate) text: String,
    /// Entries the file didn't have.
    pub(crate) added: usize,
    /// Entries translated from `--from`, new or until then untranslated.
    pub(crate) taken: usize,
    /// The keys `--from` translates in other words than the file, whose own were kept.
    pub(crate) kept: Vec<String>,
}

/// Whether an entry has no translation yet, as Laravel sees it: plural forms need their `other`.
fn untranslated(value: &Value) -> bool {
    value.get("other").unwrap_or(value).as_str() == Some("")
}

/// The panel's own texts as an export writes them for a language that has none: in English, since
/// their keys don't say it.
fn panel_texts(locale: &str) -> Lines {
    let mut panel: Lines = catalog::english_keys()
        .into_iter()
        .map(|(key, english)| {
            let english = match &english {
                Value::Object(forms) => {
                    let text = |category: &str| forms.get(category).and_then(Value::as_str).unwrap_or_default();
                    seeded_forms(locale, text("one"), text("other"))
                }
                _ => english,
            };
            (format!("{PREFIX}{key}"), files::to_native(&english))
        })
        .collect();
    panel.insert(NAME.to_owned(), Value::String(String::new()));
    panel.insert(LOWERCASE.to_owned(), Value::String("true".to_owned()));
    panel
}

impl Export<'_> {
    /// The file with what the panel lacks: the declared texts untranslated, as `lang:publish` adds
    /// Laravel's, and the panel's own texts in English, since their keys don't say it. A translation
    /// that is there is never changed.
    pub(crate) fn run(self, declared: &Declared) -> Exported {
        let Self {
            locale,
            mut existing,
            found,
            from,
            all,
        } = self;
        let before = existing.len();
        let panel = panel_texts(locale);
        let shipped = files::shipped(locale);
        // What an export without `--from` writes for the panel is no one's translation yet.
        let written = |key: &str| shipped.get(key).or_else(|| panel.get(key));
        let (mut taken, mut kept) = (0, Vec::new());
        for (key, value) in from {
            match existing.get_mut(&key) {
                Some(there) if *there == value => {}
                Some(there) if untranslated(there) || written(&key) == Some(there) => {
                    *there = value;
                    taken += 1;
                }
                Some(_) => kept.push(key),
                None => {
                    existing.insert(key, value);
                    taken += 1;
                }
            }
        }
        let empty = || Value::String(String::new());
        for text in &declared.texts {
            if !found.contains_key(text) {
                existing.entry(text.clone()).or_insert_with(empty);
            }
        }
        for noun in &declared.nouns {
            let key = files::count_key(&noun.other);
            if !found.contains_key(&key) {
                existing.entry(key).or_insert_with(|| seeded_forms(locale, "", ""));
            }
        }
        for (key, english) in panel {
            match found.get(&key) {
                Some(_) if !all => {}
                translated => {
                    existing
                        .entry(key)
                        .or_insert_with(|| translated.cloned().unwrap_or(english));
                }
            }
        }
        Exported {
            text: write(&existing),
            added: existing.len() - before,
            taken,
            kept,
        }
    }
}

/// A language file's text, exactly as `lang:publish` writes it, so running one after the other
/// moves nothing: in alphabetical order whatever the case, forms for one number first and then the
/// categories, four spaces, and a last newline.
fn write(entries: &Entries) -> String {
    let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let mut sorted: Vec<(&String, &Value)> = entries.iter().collect();
    sorted.sort_by(|(a, _), (b, _)| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    let mut out = String::from("{");
    for (index, (key, value)) in sorted.into_iter().enumerate() {
        let _ = write!(out, "{}\n    {}: ", if index == 0 { "" } else { "," }, quoted(key));
        match value {
            Value::Object(forms) if forms.is_empty() => out.push_str("{}"),
            Value::Object(forms) => {
                let mut forms: Vec<(&String, &Value)> = forms.iter().collect();
                forms.sort_by(|(a, _), (b, _)| compare_forms(a, b));
                out.push('{');
                for (index, (form, text)) in forms.into_iter().enumerate() {
                    let comma = if index == 0 { "" } else { "," };
                    let _ = write!(out, "{comma}\n        {}: {text}", quoted(form));
                }
                out.push_str("\n    }");
            }
            other => {
                let _ = write!(out, "{other}");
            }
        }
    }
    out.push_str(if entries.is_empty() { "}\n" } else { "\n}\n" });
    out
}

fn compare_forms(a: &str, b: &str) -> Ordering {
    let number = |form: &str| form.strip_prefix('=').and_then(|number| number.parse::<f64>().ok());
    let category = |form: &str| CATEGORIES.iter().position(|category| *category == form);
    match (number(a), number(b)) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => category(a).cmp(&category(b)),
    }
}

/// What `backroom:lang:check` finds in one language.
#[derive(Debug, Default)]
pub(crate) struct Report {
    pub(crate) locale: String,
    /// The panel's own texts the language lacks.
    pub(crate) missing: Vec<String>,
    /// What boot warns about: unknown keys, and placeholders the English doesn't have.
    pub(crate) notes: Vec<String>,
    /// Placeholders a translation leaves out, per plural form.
    pub(crate) placeholders: Vec<String>,
    /// Declared texts with no translation.
    pub(crate) missing_app: Vec<String>,
    /// Plural objects missing a category the locale needs.
    pub(crate) categories: Vec<String>,
    /// Whether the plural table knew the language (else only `other` was checked).
    pub(crate) known_plurals: bool,
}

impl Report {
    /// Whether anything is missing (what `--strict` fails on).
    pub(crate) fn missing_anything(&self) -> bool {
        !self.missing.is_empty() || !self.missing_app.is_empty() || !self.categories.is_empty()
    }

    /// The report as the command prints it.
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{}:", self.locale);
        let sections: [(&str, &[String]); 5] = [
            ("missing panel texts", &self.missing),
            ("problems", &self.notes),
            ("placeholders left out", &self.placeholders),
            ("plural forms missing a category", &self.categories),
            ("declared texts with no translation", &self.missing_app),
        ];
        for (title, lines) in sections {
            if lines.is_empty() {
                continue;
            }
            let _ = writeln!(out, "  {title} ({}):", lines.len());
            for line in lines {
                let _ = writeln!(out, "    {line}");
            }
        }
        if sections.iter().all(|(_, lines)| lines.is_empty()) {
            out.push_str("  complete\n");
        }
        if !self.known_plurals {
            let _ = writeln!(
                out,
                "  (backroom's plural table doesn't know `{}`: only `other` was checked)",
                self.locale
            );
        }
        out
    }
}

/// The placeholders each form of `value` uses.
fn form_placeholders(value: &Value) -> Vec<(Option<&str>, BTreeSet<String>)> {
    let set = |text: &str| messages::placeholders(text).into_iter().collect::<BTreeSet<_>>();
    match value {
        Value::String(text) => vec![(None, set(text))],
        Value::Object(forms) => forms
            .iter()
            .filter_map(|(category, text)| Some((Some(category.as_str()), set(text.as_str()?))))
            .collect(),
        _ => Vec::new(),
    }
}

/// `backroom:lang:check` for one language.
pub(crate) fn check(catalog: &Catalog, declared: &Declared) -> Report {
    let (needed, known_plurals) = needed(&catalog.locale);
    let mut report = Report {
        locale: catalog.locale.clone(),
        notes: catalog.notes.clone(),
        known_plurals,
        ..Report::default()
    };
    let missing_categories = |key: &str, value: &Value, report: &mut Report| {
        // A plain text is the same for every number, as `other` alone is.
        let has = |category: &str| value.get(category).is_some() || (value.is_string() && category == "other");
        let absent: Vec<&str> = needed.iter().copied().filter(|category| !has(category)).collect();
        if !absent.is_empty() {
            report.categories.push(format!("`{key}`: no {}", absent.join(", ")));
        }
    };
    // Without a name, the language menu shows the code.
    if catalog.name == catalog.locale {
        report.missing.push(NAME.to_owned());
    }
    for (key, english_value) in &catalog::english_keys() {
        let native = format!("{PREFIX}{key}");
        let Some(value) = catalog.strings.get(key) else {
            report.missing.push(native);
            continue;
        };
        let english_names: BTreeSet<String> = form_placeholders(english_value)
            .into_iter()
            .flat_map(|(_, names)| names)
            .collect();
        for (form, names) in form_placeholders(value) {
            let at = form.map_or_else(|| format!("`{native}`"), |form| format!("`{native}` ({form})"));
            // A form may leave out the number its plural category already says.
            for name in english_names.difference(&names).filter(|name| *name != "count") {
                report.placeholders.push(format!("{at} leaves out `:{name}`"));
            }
        }
        if english_value.is_object() {
            missing_categories(&native, value, &mut report);
        }
    }
    let label = |text: &str| match catalog.app.get(text) {
        Some(Value::Object(entry)) => entry.contains_key("label"),
        entry => entry.is_some(),
    };
    report.missing_app = declared.texts.iter().filter(|text| !label(text)).cloned().collect();
    for noun in &declared.nouns {
        let key = files::count_key(&noun.other);
        match catalog.app.get(&noun.other).and_then(|entry| entry.get("count")) {
            Some(count) => missing_categories(&key, count, &mut report),
            None => report.missing_app.push(key),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn declared() -> Declared {
        let mut declared = Declared::default();
        for text in ["Products", "Product", "Shop"] {
            declared.texts.insert(text.to_owned());
        }
        declared.nouns.insert(Noun {
            one: "Product".to_owned(),
            other: "Products".to_owned(),
        });
        declared
    }

    fn export(locale: &str, existing: &str, from: Lines, all: bool) -> Exported {
        let existing = entries(existing).expect("a language file");
        let mut found = files::shipped(locale);
        found.extend(files::parse(&serde_json::to_vec(&existing).unwrap()).unwrap());
        Export {
            locale,
            existing,
            found: &found,
            from,
            all,
        }
        .run(&declared())
    }

    /// The panel's languages as `json` in `locale`'s file makes them, over the shipped texts.
    fn catalog(locale: &str, json: &str) -> Catalog {
        let mut lines = files::shipped(locale);
        lines.extend(files::parse(json.as_bytes()).unwrap());
        files::compile(locale, locale, &lines, &BTreeSet::from(["Products".to_owned()]))
    }

    #[test]
    fn an_unshipped_language_gets_every_text_with_its_plural_forms() {
        let exported = export("pl", "{}", Lines::new(), false);
        let written = entries(&exported.text).unwrap();
        assert_eq!(written[NAME], "", "for the translator to write");
        assert_eq!(written[LOWERCASE], "true");
        let english = catalog::english_keys();
        assert!(
            english
                .keys()
                .all(|key| written.contains_key(&format!("{PREFIX}{key}")))
        );
        assert_eq!(
            written["backroom.rule.problems"],
            json!({
                "one": ":count problem in this field.",
                "few": ":count problems in this field.",
                "many": ":count problems in this field.",
                "other": ":count problems in this field.",
            })
        );
        // The app's own texts say their English in the key, so they are left to translate.
        assert_eq!(written["Shop"], "");
        assert_eq!(
            written[":count products"],
            json!({ "one": "", "few": "", "many": "", "other": "" })
        );
        assert_eq!(exported.added, written.len());

        let report = check(&catalog("pl", &exported.text), &declared());
        assert_eq!(report.missing, [NAME]);
        assert!(report.notes.is_empty(), "{}", report.render());
        assert_eq!(report.missing_app, ["Product", "Products", "Shop", ":count products"]);
    }

    #[test]
    fn a_shipped_language_gets_the_apps_texts_only_unless_asked() {
        let exported = export("ru", "{}", Lines::new(), false);
        let written = entries(&exported.text).unwrap();
        assert_eq!(
            written.keys().collect::<Vec<_>>(),
            [":count products", "Product", "Products", "Shop"]
        );
        let all = entries(&export("ru", "{}", Lines::new(), true).text).unwrap();
        assert_eq!(all.len(), written.len() + catalog::english_keys().len() + 2);
        assert_eq!(
            all["backroom.error.not_found"],
            files::shipped("ru")["backroom.error.not_found"]
        );
    }

    #[test]
    fn a_translation_that_is_there_stays_and_a_second_run_changes_nothing() {
        // As `lang:publish` leaves a file: sorted whatever the case, a number's form first.
        let file = "{\n    \"apples\": {\n        \"=0\": \"нет яблок\",\n        \"one\": \":count яблоко\",\n        \
                    \"other\": \":count яблока\"\n    },\n    \"Shop\": \"Лавка\",\n    \"The :attribute field is \
                    required.\": \"\"\n}\n";
        let first = export("ru", file, Lines::new(), false);
        let written = entries(&first.text).unwrap();
        assert_eq!(written["Shop"], "Лавка");
        assert_eq!(written["The :attribute field is required."], "");
        assert!(
            first.text.contains("\"=0\": \"нет яблок\",\n        \"one\""),
            "{}",
            first.text
        );
        let second = export("ru", &first.text, Lines::new(), false);
        assert_eq!((second.added, &second.text), (0, &first.text));
        // The file's own layout is what the export writes: nothing of it moves.
        assert_eq!(write(&entries(file).unwrap()), file);
    }

    const OLD: &str = r#"{ "locale": "ru", "name": "Русский", "lowercase_labels": true,
        "strings": { "error.not_found": "Ничего нет.", "shell.gone": "Старое",
            "rule.problems": { "one": "{count} беда", "few": "{count} беды", "many": "{count} бед", "other": "{count} беды" } },
        "app": { "Shop": "Магазин", "Old": "Старое",
            "Product": { "label": "Товар", "count": { "one": "товар", "few": "товара", "many": "товаров", "other": "товара" } } } }"#;

    #[test]
    fn an_old_catalog_moves_over_with_what_was_lost() {
        assert!(entries(OLD).unwrap_err().contains("old format"));
        let (from, lost) = translations(OLD, "ru", &declared().nouns).unwrap();
        assert_eq!(lost, ["`shell.gone`: backroom no longer has this text"]);
        assert!(
            !from.contains_key(NAME),
            "what backroom ships in the same words is left out"
        );
        let exported = export("ru", r#"{ "Shop": "", "Old": "Своё" }"#, from, false);
        assert_eq!((exported.taken, exported.added), (5, 5));
        let written = entries(&exported.text).unwrap();
        assert_eq!(written["Shop"], "Магазин", "an untranslated entry is filled");
        assert_eq!(written["Old"], "Своё", "a translated one stays");
        assert_eq!(written["Product"], "Товар");
        assert_eq!(written["backroom.error.not_found"], "Ничего нет.");
        assert_eq!(written["backroom.rule.problems"]["few"], ":count беды");
        // Forms that sat on the singular label count under the plural, where the panel looks.
        assert_eq!(written[":count products"]["many"], ":count товаров");
        assert!(
            translations(OLD, "de", &declared().nouns)
                .unwrap_err()
                .contains("`ru` catalog")
        );
    }

    /// The old export wrote the English for whatever had no translation yet. Brought over as if
    /// someone had written it, it would hide the Russian backroom ships.
    #[test]
    fn what_an_old_catalog_left_in_english_is_not_a_translation() {
        let old = r#"{ "locale": "ru", "name": "ru",
            "strings": { "error.not_found": "Not found.", "shell.loading": "Загружаем {brand}",
                "rule.problems": { "one": "{count} problem in this field.", "few": "{count} problems in this field.",
                    "many": "{count} problems in this field.", "other": "{count} problems in this field." } },
            "app": { "Shop": "Shop",
                "Products": { "label": "Products", "count": { "one": "Product", "few": "Products", "many": "Products", "other": "Products" } } } }"#;
        assert_eq!(catalog::english("error.not_found").unwrap(), "Not found.");
        let (lines, lost) = translations(old, "ru", &declared().nouns).unwrap();
        assert_eq!(
            lines.keys().collect::<Vec<_>>(),
            ["backroom.shell.loading"],
            "{lines:?}"
        );
        assert_eq!(
            lost,
            ["2 of the app's texts were still in English, and are left to translate"]
        );
    }

    /// `:countTsd` would be another placeholder, so a text a language file can't say the same way
    /// is named instead of written.
    #[test]
    fn a_text_a_language_file_would_change_is_reported() {
        let old = r#"{ "locale": "de", "name": "Deutsch", "strings": {
            "rule.problems": { "one": "{count} Fehler", "other": "{count}Tsd. Fehler" },
            "shell.loading": "{brand}: {{lädt}} um 10:30", "error.not_found": "Kein {thing}." } }"#;
        let (lines, lost) = translations(old, "de", &BTreeSet::new()).unwrap();
        assert_eq!(lines["backroom.shell.loading"], ":brand: {lädt} um 10:30");
        assert_eq!(
            lines.keys().collect::<Vec<_>>(),
            [LOWERCASE, NAME, "backroom.shell.loading"]
        );
        assert_eq!(lost.len(), 2, "{lost:?}");
        assert!(
            lost[0].starts_with("`rule.problems`") && lost[1].starts_with("`error.not_found`"),
            "{lost:?}"
        );
    }

    /// Forms on a resource's two labels, or under a key an app's text has, can't both be kept.
    #[test]
    fn count_forms_that_lose_are_reported_and_empty_ones_left_out() {
        let old = r#"{ "locale": "ru", "name": "ru",
            "strings": { "rule.problems": { "one": "{count} беда", "other": "" } }, "app": {
            "Product": { "count": { "other": "штук" } }, "Products": { "count": { "other": "товаров" } },
            "Shop": { "count": { "one": "", "other": "" } },
            "Boxes": { "count": { "one": "коробка", "other": "" } } } }"#;
        let (lines, lost) = translations(old, "ru", &declared().nouns).unwrap();
        assert_eq!(
            serde_json::to_value(&lines).unwrap(),
            json!({ ":count products": { "other": ":count товаров" } })
        );
        assert!(lost.len() == 3 && lost[2].contains("differ"), "{lost:?}");
        assert!(
            lost[..2].iter().all(|text| text.contains("empty `other`")) && lost[1].contains("Boxes"),
            "{lost:?}"
        );
        let old = r#"{ "locale": "ru", "name": "ru", "app": {
            ":count products": "Своё", "Products": { "count": { "other": "товаров" } } } }"#;
        let (lines, lost) = translations(old, "ru", &declared().nouns).unwrap();
        assert_eq!(lines[":count products"], "Своё");
        assert_eq!(lost.len(), 1, "{lost:?}");
    }

    /// The app's text for a key of the panel's own would become what the panel says.
    #[test]
    fn an_apps_text_never_takes_a_panels_key() {
        for key in ["backroom.error.not_found", NAME] {
            let old = json!({ "locale": "ru", "name": "ru", "app": { key: "Своё" } }).to_string();
            let (lines, lost) = translations(&old, "ru", &BTreeSet::new()).unwrap();
            assert!(lines.is_empty(), "{lines:?}");
            assert_eq!(lost.len(), 1, "{lost:?}");
        }
    }

    /// Some translations are spelled like the English: only what the old export wrote is left out.
    #[test]
    fn a_translation_spelled_like_the_english_moves() {
        let nouns = BTreeSet::from([Noun {
            one: "Computer".to_owned(),
            other: "Computers".to_owned(),
        }]);
        let old = r#"{ "locale": "de", "name": "Deutsch", "app": { "Computers": {
            "label": "Rechner", "count": { "one": "Computer", "other": "Computer" } } } }"#;
        let (lines, lost) = translations(old, "de", &nouns).unwrap();
        assert_eq!(
            lines[":count computers"],
            json!({ "one": ":count Computer", "other": ":count Computer" })
        );
        assert!(lost.is_empty(), "{lost:?}");
    }

    /// The panel found the forms of a singular for every resource that has it.
    #[test]
    fn a_singulars_forms_move_to_each_of_its_plurals() {
        let noun = |one: &str, other: &str| Noun {
            one: one.to_owned(),
            other: other.to_owned(),
        };
        let nouns = [
            noun("Person", "People"),
            noun("Person", "Persons"),
            noun("Body", "Person"),
        ]
        .into();
        let old = r#"{ "locale": "de", "name": "Deutsch", "app": { "Person": { "count": { "other": "Leute" } } } }"#;
        let (lines, lost) = translations(old, "de", &nouns).unwrap();
        for key in [":count people", ":count persons", ":count person"] {
            assert_eq!(lines[key], json!({ "other": ":count Leute" }), "{key}");
        }
        assert!(lost.is_empty(), "{lost:?}");
    }

    /// The app's own Russian may differ, and the region's file has to win over it.
    #[test]
    fn a_region_keeps_a_text_backroom_ships_in_the_broader_language() {
        let shipped = files::shipped("ru")["backroom.error.not_found"].clone();
        for (locale, kept) in [("ru", false), ("ru-RU", true)] {
            let old = json!({ "locale": locale, "name": "Русский", "strings": { "error.not_found": shipped } });
            let (lines, _) = translations(&old.to_string(), locale, &BTreeSet::new()).unwrap();
            assert_eq!(lines.contains_key("backroom.error.not_found"), kept, "{locale}");
        }
    }

    #[test]
    fn a_language_the_table_lacks_gets_its_plural_forms() {
        for spelling in ["br", "br-FR", "br_FR"] {
            assert_eq!(needed(spelling), (vec!["one", "two", "few", "many", "other"], true));
        }
        assert_eq!(needed("tlh"), (vec!["other"], false));
    }

    /// Someone may export first and only then bring the old catalog: the English and the defaults the
    /// first export wrote give way, and a translation of the file's own is kept and named.
    #[test]
    fn an_old_catalog_moves_into_a_file_exported_before() {
        let first = export(
            "de",
            r#"{ "Shop": "Laden", "Product": { "one": "x", "other": "" } }"#,
            Lines::new(),
            false,
        );
        let old = r#"{ "locale": "de", "name": "Deutsch", "lowercase_labels": false,
            "strings": { "error.not_found": "Nichts da.",
                "rule.problems": { "one": "{count} Fehler", "other": "{count} Fehler" } },
            "app": { "Shop": "Geschäft", "Product": "Produkt" } }"#;
        let (from, lost) = translations(old, "de", &BTreeSet::new()).unwrap();
        assert!(lost.is_empty(), "{lost:?}");
        let second = export("de", &first.text, from, false);
        assert_eq!((second.taken, second.added), (5, 0));
        assert_eq!(second.kept, ["Shop"]);
        let written = entries(&second.text).unwrap();
        assert_eq!(written["backroom.error.not_found"], "Nichts da.");
        assert_eq!(written["backroom.rule.problems"]["one"], ":count Fehler");
        assert_eq!(
            (&written[LOWERCASE], &written[NAME]),
            (&json!("false"), &json!("Deutsch"))
        );
        assert_eq!(
            (&written["Shop"], &written["Product"]),
            (&json!("Laden"), &json!("Produkt"))
        );

        // The same for the texts backroom ships, once `--all` wrote them.
        let all = export("ru", "{}", Lines::new(), true);
        let from = Lines::from([("backroom.error.not_found".to_owned(), json!("Пусто."))]);
        let second = export("ru", &all.text, from, false);
        assert_eq!((second.taken, second.kept.len()), (1, 0));
    }

    #[test]
    fn check_reports_a_plain_text_where_the_language_has_forms() {
        let plain = r#"{ "backroom.rule.problems": ":count проблем", "backroom.error.not_found": "Нет." }"#;
        let report = check(&catalog("ru", plain), &Declared::default());
        assert_eq!(report.categories, ["`backroom.rule.problems`: no one, few, many"]);
    }

    #[test]
    fn count_forms_no_resource_uses_are_reported() {
        let old = r#"{ "locale": "ru", "name": "ru", "app": { "Boxes": { "count": { "other": "коробок" } } } }"#;
        let (lines, lost) = translations(old, "ru", &declared().nouns).unwrap();
        assert_eq!(lines[":count boxes"], json!({ "other": ":count коробок" }));
        assert!(
            lost.len() == 1 && lost[0].contains("no resource has this plural label"),
            "{lost:?}"
        );
    }

    #[test]
    fn labels_that_share_a_count_key_are_reported() {
        let source = |second: &str| {
            format!(
                r#"{{ "locale": "ru", "name": "Русский", "app": {{
                    "Orders": {{ "count": {{ "other": "заказов" }} }}, "ORDERS": {{ "count": {{ "other": "{second}" }} }},
                    "backroom.error.not_found": "Моё" }}, "strings": {{ "error.not_found": "Ничего нет." }} }}"#
            )
        };
        let nouns: BTreeSet<Noun> = ["Orders", "ORDERS"]
            .map(|other| Noun {
                one: "Order".to_owned(),
                other: other.to_owned(),
            })
            .into();
        let (lines, lost) = translations(&source("приказов"), "ru", &nouns).unwrap();
        let kept = lines[":count orders"]["other"].as_str().unwrap();
        assert!(
            [":count заказов", ":count приказов"].contains(&kept),
            "one of them: {kept}"
        );
        assert_eq!(lines["backroom.error.not_found"], "Ничего нет.");
        assert_eq!(lost.len(), 2, "{lost:?}");
        assert!(
            lost[0].contains("the panel's own texts") && lost[1].contains("`:count orders`"),
            "{lost:?}"
        );
        assert_eq!(translations(&source("заказов"), "ru", &nouns).unwrap().1.len(), 1);
    }

    #[test]
    fn check_reports_each_class() {
        let json = r#"{ "backroom.error.not_found": "Не найдено :thing.", "backroom.shell.gone": "Старое",
            "backroom.rule.max_length": "Слишком длинно.", "backroom.shell.loading": "Загрузка…", "backroom.rule.problems": { "one": ":count беда", "other": ":count бед" },
            "Mail footer": "Подпись", "Products": "Товары", ":count products": { "one": ":count товар", "other": "товаров :count" } }"#;
        let report = check(&catalog("ru", json), &declared());
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        assert_eq!(
            report.notes,
            [
                "`backroom.error.not_found` uses `:thing`, which its English doesn't have",
                "unknown key `backroom.shell.gone`",
                "`:count products` (other) doesn't start with `:count`; the panel writes the number first",
            ]
        );
        assert_eq!(report.placeholders, ["`backroom.shell.loading` leaves out `:brand`"]);
        assert_eq!(
            report.categories,
            [
                "`backroom.rule.problems`: no few, many",
                "`:count products`: no few, many"
            ]
        );
        assert_eq!(report.missing_app, ["Product", "Shop"]);
        assert!(report.known_plurals && report.missing_anything());
        assert!(report.render().contains("problems (3):\n"), "{}", report.render());

        let klingon = check(&catalog("tlh", "{}"), &Declared::default());
        assert!(!klingon.known_plurals);
        assert!(klingon.missing.contains(&"backroom.error.forbidden".to_owned()));
        assert!(klingon.render().contains("only `other` was checked"));
    }
}
