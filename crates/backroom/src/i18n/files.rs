//! Laravel's translation files, as the panel reads them.
//!
//! An app keeps one file per language, `lang/ru.json`, for its pages, its mail, Laravel's messages
//! and the panel. Its keys are the English texts of the app, and `backroom.*` for the panel's own
//! texts: the same English word needs another translation in another place ("Order" the purchase,
//! "Order" the sort), and a key per place keeps them apart. The browser gets a [`Catalog`] built
//! from it, whose placeholders are `{name}` where the file writes `:name`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use laravel::embed::Embedded;
use serde_json::{Map, Value};

use super::catalog::{self, Catalog};
use super::messages;

/// What the keys of the panel's own texts start with.
pub(crate) const PREFIX: &str = "backroom.";
/// The language's own name, for the language menu.
pub(crate) const NAME: &str = "backroom.language.name";
/// `"false"` in a language whose nouns keep their capital inside a sentence.
pub(crate) const LOWERCASE: &str = "backroom.language.lowercase_labels";

/// The languages backroom ships the panel's own texts in.
const SHIPPED: [(&str, &str); 1] = [("ru", include_str!("../../lang/panel/ru.json"))];

/// A language file's translations by key, without the empty ones (an empty text is untranslated).
pub(crate) type Lines = BTreeMap<String, Value>;

/// The spelling languages are compared by, so `pt-br` is `pt_BR`.
pub(crate) fn normalize(locale: &str) -> String {
    locale.replace('_', "-").to_ascii_lowercase()
}

/// The language and the broader ones it belongs to, broadest first: `pt`, `pt-BR`.
fn chain(locale: &str) -> Vec<&str> {
    let mut tags: Vec<&str> =
        std::iter::successors(Some(locale), |tag| tag.rfind(['_', '-']).map(|end| &tag[..end])).collect();
    tags.reverse();
    tags
}

/// Whether backroom ships the panel's texts in `locale` itself, not only in a broader language.
pub(crate) fn is_shipped(locale: &str) -> bool {
    SHIPPED
        .iter()
        .any(|(language, _)| normalize(language) == normalize(locale))
}

/// The panel's own texts backroom ships for `locale` or a language it belongs to.
pub(crate) fn shipped(locale: &str) -> Lines {
    let mut lines = Lines::new();
    for tag in chain(locale) {
        for (language, json) in SHIPPED {
            if normalize(language) == normalize(tag) {
                lines.extend(parse(json.as_bytes()).expect("a shipped language file is valid"));
            }
        }
    }
    lines
}

/// A language file's translations.
///
/// # Errors
///
/// What Laravel refuses in it too: invalid JSON, or a translation that is neither a text nor an
/// object of plural forms with `other`.
pub(crate) fn parse(json: &[u8]) -> Result<Lines, String> {
    if is_old_catalog(json) {
        return Err(
            "is a catalog in backroom's old format, which Laravel refuses. Move it out of `lang`, then run \
             `backroom:lang:export <language> --from <the old file>`"
                .to_owned(),
        );
    }
    let entries: BTreeMap<String, Value> =
        serde_json::from_slice(json).map_err(|error| format!("isn't a JSON object of translations: {error}"))?;
    let mut lines = Lines::new();
    for (key, value) in entries {
        catalog::check_entry(&value)
            .map_err(|problem| format!("translates `{key}` with an invalid value: {problem}"))?;
        if let Some(value) = translated(value) {
            lines.insert(key, value);
        }
    }
    Ok(lines)
}

/// Whether `json` is a catalog of backroom's from before Laravel had language files: its translations
/// sit under `strings` and `app`, beside the `locale` they are in. A language file may have texts
/// with those keys too, so one that Laravel reads is an old catalog only if it is a sound one.
pub(crate) fn is_old_catalog(json: &[u8]) -> bool {
    let Ok(Value::Object(entries)) = serde_json::from_slice(json) else {
        return false;
    };
    let Some(locale) = entries.get("locale").and_then(Value::as_str) else {
        return false;
    };
    if entries.values().all(|value| catalog::check_entry(value).is_ok()) {
        let sound = std::str::from_utf8(json).is_ok_and(|json| Catalog::parse(json).is_ok());
        return sound && catalog::tag_of(locale).is_some();
    }
    let member = |name: &str| entries.get(name);
    member("strings").or(member("app")).is_some_and(Value::is_object)
        || member("lowercase_labels").is_some_and(Value::is_boolean)
}

/// `value` without its empty forms; `None` when that leaves it untranslated.
pub(crate) fn translated(value: Value) -> Option<Value> {
    match value {
        Value::String(text) => (!text.is_empty()).then_some(Value::String(text)),
        Value::Object(forms) => {
            let forms: Map<String, Value> = forms
                .into_iter()
                .filter(|(_, text)| text.as_str().is_some_and(|text| !text.is_empty()))
                .collect();
            forms.contains_key("other").then_some(Value::Object(forms))
        }
        _ => None,
    }
}

/// Where a panel's translations come from, besides the shipped ones.
#[derive(Clone, Copy)]
pub(crate) struct Sources<'a> {
    /// The directories embedded in the binary, in the order they were given.
    pub(crate) embedded: &'a [Embedded],
    /// The app's `lang` directory.
    pub(crate) directory: &'a Path,
    /// `APP_DEBUG`: embedded files are read from where they came from.
    pub(crate) debug: bool,
}

impl Sources<'_> {
    /// `locale`'s translations from every source, and whether the app has any file for it. A more
    /// specific language wins over a broader one, then the app's directory over the embedded ones,
    /// and those over the shipped texts.
    ///
    /// # Errors
    ///
    /// The file that can't be read or isn't a language file.
    pub(crate) fn lines(&self, locale: &str) -> Result<(Lines, bool), String> {
        let on_disk = self.on_disk()?;
        let embedded: Vec<_> = self
            .embedded
            .iter()
            .flat_map(|directory| crate::model_shim::embedded_files(directory, self.debug))
            .collect();
        let (mut lines, mut own) = (Lines::new(), false);
        for tag in chain(locale) {
            for (language, json) in SHIPPED {
                if normalize(language) == normalize(tag) {
                    lines.extend(parse(json.as_bytes())?);
                }
            }
            for (name, json) in &embedded {
                if locale_of(name).is_some_and(|language| normalize(language) == normalize(tag)) {
                    lines.extend(parse(json).map_err(|problem| format!("the embedded `{name}` {problem}"))?);
                    own = true;
                }
            }
            for path in on_disk.get(&normalize(tag)).into_iter().flatten() {
                let read = std::fs::read(path).map_err(|error| format!("can't be read: {error}"));
                let found = read.and_then(|json| parse(&json));
                lines.extend(found.map_err(|problem| format!("`{}` {problem}", path.display()))?);
                own = true;
            }
        }
        Ok((lines, own))
    }

    /// The files of the app's directory by the language each is named after, sorted by name.
    fn on_disk(&self) -> Result<BTreeMap<String, Vec<std::path::PathBuf>>, String> {
        let unreadable = |error: std::io::Error| format!("`{}` can't be read: {error}", self.directory.display());
        let mut files: BTreeMap<String, Vec<_>> = BTreeMap::new();
        let entries = match std::fs::read_dir(self.directory) {
            Ok(entries) => entries,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(files);
            }
            Err(error) => return Err(unreadable(error)),
        };
        for entry in entries {
            let name = entry.map_err(unreadable)?.file_name();
            if let Some(locale) = name.to_str().and_then(locale_of) {
                files
                    .entry(normalize(locale))
                    .or_default()
                    .push(self.directory.join(&name));
            }
        }
        files.values_mut().for_each(|paths| paths.sort());
        Ok(files)
    }

    /// The file of the app's directory that translates into `locale`, as it is spelled there.
    pub(crate) fn file(&self, locale: &str) -> Result<Option<std::path::PathBuf>, String> {
        Ok(self
            .on_disk()?
            .remove(&normalize(locale))
            .map(|mut paths| paths.remove(0)))
    }
}

/// The language a file is named after: `ru` for `ru.json`.
fn locale_of(file: &str) -> Option<&str> {
    file.strip_suffix(".json").filter(|_| !file.starts_with('.'))
}

/// The key of a resource's plural label after a number, `:count products`: the English the panel
/// shows, and what `lang::choice!(n, ":count product", ":count products")` looks up.
pub(crate) fn count_key(plural: &str) -> String {
    format!(":count {}", plural.trim().to_lowercase())
}

/// A language's catalog from its translations, and what in them won't work as written. `plurals` are
/// the plural labels of the panel's resources.
pub(crate) fn compile(locale: &str, spelling: &str, lines: &Lines, plurals: &BTreeSet<String>) -> Catalog {
    let mut notes = Vec::new();
    let mut strings = BTreeMap::new();
    let mut app: BTreeMap<String, Value> = BTreeMap::new();
    for (key, value) in lines {
        if key == NAME || key == LOWERCASE {
            continue;
        }
        if let Some(own) = key.strip_prefix(PREFIX) {
            if let Some(english) = catalog::english(own) {
                strings.insert(own.to_owned(), from_native(key, value, &english, &mut notes));
                continue;
            }
            if own
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._".contains(&b))
            {
                notes.push(format!("unknown key `{key}`"));
            }
        }
        // A plain lookup of a text with plural forms takes its `other`, as in Laravel.
        if let Some(text) = value.as_str().or_else(|| value["other"].as_str()) {
            app.insert(key.clone(), Value::String(text.to_owned()));
        }
    }
    for plural in plurals {
        let key = count_key(plural);
        let Some(value) = lines.get(&key) else { continue };
        let count = nouns(&key, value, &mut notes);
        let mut entry = Map::new();
        if let Some(label) = app.remove(plural) {
            entry.insert("label".to_owned(), label);
        }
        entry.insert("count".to_owned(), count);
        app.insert(plural.clone(), Value::Object(entry));
    }
    let text = |key: &str| lines.get(key).and_then(Value::as_str);
    Catalog::build(
        locale,
        spelling,
        text(NAME).unwrap_or(locale),
        text(LOWERCASE) != Some("false"),
        strings.into_iter().collect(),
        app.into_iter().collect(),
        notes,
    )
}

/// The nouns of a count label: each form without the number, which the panel writes before it.
fn nouns(key: &str, value: &Value, notes: &mut Vec<String>) -> Value {
    let mut noun = |form: &str, text: &str| {
        let rest = text
            .strip_prefix(":count")
            .filter(|rest| word(rest).is_empty())
            .map(str::trim_start);
        Value::String(rest.map_or_else(
            || {
                notes.push(format!(
                    "`{key}` ({form}) doesn't start with `:count`; the panel writes the number first"
                ));
                without_count(text)
            },
            str::to_owned,
        ))
    };
    let forms: Map<String, Value> = match value {
        Value::Object(forms) => forms
            .iter()
            .filter(|(form, _)| !form.starts_with('='))
            .filter_map(|(form, text)| Some((form.clone(), noun(form, text.as_str()?))))
            .collect(),
        other => Map::from_iter([("other".to_owned(), noun("other", other.as_str().unwrap_or_default()))]),
    };
    Value::Object(forms)
}

/// `text` without its `:count`, which other words may start with.
fn without_count(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(":count") {
        let after = &rest[at + ":count".len()..];
        let end = if word(after).is_empty() {
            at
        } else {
            rest.len() - after.len()
        };
        out.push_str(&rest[..end]);
        rest = after;
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// Applies `change` to a text or to each of its plural forms.
pub(crate) fn map_forms(value: &Value, mut change: impl FnMut(Option<&str>, &str) -> String) -> Value {
    match value {
        Value::Object(forms) => Value::Object(
            forms
                .iter()
                .map(|(form, text)| {
                    let text = change(Some(form), text.as_str().unwrap_or_default());
                    (form.clone(), Value::String(text))
                })
                .collect(),
        ),
        other => Value::String(change(None, other.as_str().unwrap_or_default())),
    }
}

/// A panel text as a language file writes it: `:name` for `{name}`, and plain braces.
pub(crate) fn to_native(value: &Value) -> Value {
    map_forms(value, |_, text| native(text))
}

fn native(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let mark = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(mark) {
            out.push_str(mark);
            rest = after;
        } else if let (true, Some((name, after))) = (mark == "{", rest.split_once('}'))
            && !name.is_empty()
            && word(name) == name
        {
            out.push(':');
            out.push_str(name);
            rest = after;
        } else {
            out.push_str(mark);
        }
    }
    out.push_str(rest);
    out
}

/// What follows a colon in a panel text's English, by how Laravel reads it: letters, digits and `_`
/// as far as they go.
struct Names {
    /// The placeholders, and those an English text writes straight against a word: `countk` is
    /// `{count}k`.
    known: BTreeMap<String, String>,
    /// Words after a colon that are no placeholder: `day` in `field:day`.
    literal: BTreeSet<String>,
}

impl Names {
    fn of(english: &Value) -> Self {
        let mut names = Self {
            known: BTreeMap::new(),
            literal: BTreeSet::new(),
        };
        map_forms(english, |_, text| {
            for name in messages::placeholders(text) {
                names.known.insert(name.clone(), format!("{{{name}}}"));
            }
            String::new()
        });
        let placeholders: Vec<String> = names.known.keys().cloned().collect();
        map_forms(english, |_, text| {
            for word in words(&native(text)) {
                if names.known.contains_key(word) {
                    continue;
                }
                let glued = placeholders
                    .iter()
                    .filter(|name| {
                        word.starts_with(name.as_str()) && text.contains(&format!("{{{name}}}{}", &word[name.len()..]))
                    })
                    .max_by_key(|name| name.len());
                match glued {
                    Some(name) => {
                        names
                            .known
                            .insert(word.to_owned(), format!("{{{name}}}{}", &word[name.len()..]));
                    }
                    None => {
                        names.literal.insert(word.to_owned());
                    }
                }
            }
            String::new()
        });
        names
    }
}

/// The word after each colon of `text` that has one.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(':')
        .map(|(at, _)| word(&text[at + 1..]))
        .filter(|word| !word.is_empty())
}

/// The letters, digits and `_` that `text` starts with.
fn word(text: &str) -> &str {
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    &text[..end]
}

/// `value`, the panel text `key` as a language file writes it, as the browser reads it.
pub(crate) fn from_native(key: &str, value: &Value, english: &Value, notes: &mut Vec<String>) -> Value {
    let names = Names::of(english);
    map_forms(value, |form, text| {
        let at = form.map_or_else(|| format!("`{key}`"), |form| format!("`{key}` ({form})"));
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find([':', '{', '}']) {
            out.push_str(&rest[..start]);
            let mark = &rest[start..=start];
            rest = &rest[start + 1..];
            if mark != ":" {
                out.push_str(mark);
                out.push_str(mark);
                continue;
            }
            let word = word(rest);
            match names.known.get(word) {
                Some(placeholder) => {
                    out.push_str(placeholder);
                    rest = &rest[word.len()..];
                }
                None => {
                    // In `HH:MM` the colon is text: a placeholder doesn't follow a letter or digit.
                    let glued = out.ends_with(|before: char| before.is_alphanumeric());
                    out.push(':');
                    if names.known.contains_key(&word.to_ascii_lowercase()) {
                        notes.push(format!(
                            "{at} uses `:{word}`; the panel fills in `:{}` only",
                            word.to_ascii_lowercase()
                        ));
                    } else if !glued
                        && word.starts_with(|first: char| first.is_ascii_alphabetic())
                        && !names.literal.contains(word)
                    {
                        notes.push(format!("{at} uses `:{word}`, which its English doesn't have"));
                    }
                }
            }
        }
        out.push_str(rest);
        out
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn panel(locale: &str, lines: &Lines, plurals: &[&str]) -> Catalog {
        let plurals = plurals.iter().map(|plural| (*plural).to_owned()).collect();
        compile(locale, locale, lines, &plurals)
    }

    fn lines(json: Value) -> Lines {
        parse(json.to_string().as_bytes()).unwrap()
    }

    /// An embedded directory whose source isn't there, as in production.
    fn embedded(files: &[(&'static str, &'static str)]) -> Embedded {
        let files: Vec<(&'static str, &'static [u8])> =
            files.iter().map(|(name, json)| (*name, json.as_bytes())).collect();
        Embedded::__new("/nowhere", files.leak())
    }

    /// While `APP_DEBUG` is on, an embedded file is read from where it came from, as Laravel does, so
    /// an edit shows without a build.
    #[test]
    fn debug_reads_an_embedded_file_from_its_source() {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("ru.json"), r#"{ "Shop": "Лавка" }"#).unwrap();
        let at: &'static str = source.path().to_str().unwrap().to_owned().leak();
        let built: Vec<(&'static str, &'static [u8])> = vec![("ru.json", r#"{ "Shop": "Магазин" }"#.as_bytes())];
        let embedded = [Embedded::__new(at, built.leak())];
        for (debug, shop) in [(true, "Лавка"), (false, "Магазин")] {
            let sources = Sources {
                embedded: &embedded,
                directory: Path::new("/nowhere"),
                debug,
            };
            assert_eq!(sources.lines("ru").unwrap().0["Shop"], shop);
        }
    }

    /// `:counts` is another word to Laravel, which would show it as written.
    #[test]
    fn a_word_that_only_starts_like_the_count_is_no_count() {
        let catalog = panel(
            "ru",
            &lines(json!({ ":count products": { "other": ":counts товар" } })),
            &["Products"],
        );
        assert_eq!(catalog.notes.len(), 1, "{:?}", catalog.notes);
        assert!(
            catalog.notes[0].contains("doesn't start with `:count`"),
            "{:?}",
            catalog.notes
        );
        assert_eq!(catalog.app["Products"]["count"]["other"], ":counts товар");
        assert_eq!(without_count("всего :count :counts"), "всего  :counts");
    }

    /// The numbers Laravel reads after `=`, and no others: it refuses to start on those.
    #[test]
    fn a_form_for_a_number_is_a_decimal() {
        let read = |form: &str| parse(json!({ "seats": { form: "a", "other": "b" } }).to_string().as_bytes());
        for good in ["=0", "=-1", "=+1", "=1.5", "=1e2", "=.5"] {
            assert!(read(good).is_ok(), "{good}");
        }
        for bad in ["=", "=-", "=inf", "=-inf", "=NaN", "=1.2.3", "=x"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_catalog_in_the_old_format_says_how_to_move_it() {
        let old = r#"{ "locale": "ru", "name": "Русский", "strings": { "error.not_found": "Нет." } }"#;
        assert!(parse(old.as_bytes()).unwrap_err().contains("--from"));
        // Two texts of an app's can have these keys.
        assert!(parse(r#"{ "locale": "Язык", "app": "Приложение" }"#.as_bytes()).is_ok());
        assert!(parse(r#"{ "locale": "Язык", "app": { "other": "приложения" } }"#.as_bytes()).is_ok());
        // Another entry's mistake is what the file is refused for.
        let broken = r#"{ "locale": "Sprache", "app": "App", "seats": { "one": "Sitz" } }"#;
        assert!(parse(broken.as_bytes()).unwrap_err().contains("`seats`"));
        // An old catalog with nothing translated yet.
        assert!(is_old_catalog(r#"{ "locale": "ru", "name": "Русский" }"#.as_bytes()));
    }

    /// Every text of the panel's own reads the same after a language file held it, so an export
    /// loses nothing: its placeholders, literal braces and colons.
    #[test]
    fn every_panel_text_survives_a_language_file() {
        for (key, english) in catalog::english_keys() {
            let mut notes = Vec::new();
            assert_eq!(from_native(&key, &to_native(&english), &english, &mut notes), english);
            assert_eq!(notes, [""; 0], "{key}");
        }
        for (language, json) in SHIPPED {
            let lines = parse(json.as_bytes()).unwrap();
            let catalog = panel(language, &lines, &[]);
            assert_eq!(catalog.notes, [""; 0], "{language}");
            assert_eq!(catalog.warnings(), [""; 0], "{language}");
            for (key, value) in &catalog.strings {
                assert_eq!(&to_native(value), &lines[&format!("{PREFIX}{key}")], "{language} {key}");
            }
        }
    }

    #[test]
    fn a_shipped_language_has_every_panel_text() {
        for (language, json) in SHIPPED {
            let lines = parse(json.as_bytes()).unwrap();
            let own: BTreeSet<String> = catalog::english_keys()
                .into_keys()
                .map(|key| format!("{PREFIX}{key}"))
                .chain([NAME.to_owned(), LOWERCASE.to_owned()])
                .collect();
            assert_eq!(lines.into_keys().collect::<BTreeSet<_>>(), own, "{language}");
        }
    }

    #[test]
    fn placeholders_are_the_englishs_own() {
        let read = |english: &str, text: &str| {
            let mut notes = Vec::new();
            let value = from_native("k", &json!(text), &json!(english), &mut notes);
            (value.as_str().unwrap().to_owned(), notes)
        };
        assert_eq!(
            native("{count}k+ of {{n}} for {{{name}}}"),
            ":countk+ of {n} for {:name}"
        );
        assert_eq!(read("{count}k+", ":countk+").0, "{count}k+");
        assert_eq!(read("{{{name}}}", "{:name}").0, "{{{name}}}");
        assert_eq!(read("{resource}_get", "tool :resource_get").0, "tool {resource}_get");
        // A colon that no placeholder follows is text.
        assert_eq!(
            read("Like user:42 at {time}", "user:42, HH:MM, :time"),
            ("user:42, HH:MM, {time}".into(), Vec::new())
        );
        // Laravel's `:Name` isn't filled in here, and an unknown name is likely a slip.
        let (text, notes) = read("By {name}", ":Name :nmae");
        assert_eq!(text, ":Name :nmae");
        assert_eq!(notes.len(), 2, "{notes:?}");
        // A longer word is not the placeholder it starts with.
        assert_eq!(read("{count} rows", ":counter").1.len(), 1);
    }

    #[test]
    fn a_language_file_is_what_laravel_reads() {
        for (json, says) in [
            (r#"["x"]"#, "isn't a JSON object"),
            (r#"{ "a": 1 }"#, "`a`"),
            (r#"{ "a": { "one": "x" } }"#, "`other`"),
            (r#"{ "a": { "lots": "x", "other": "y" } }"#, "`lots`"),
        ] {
            let problem = parse(json.as_bytes()).expect_err(json);
            assert!(problem.contains(says), "{problem}");
        }
        let lines = lines(json!({ "empty": "", "gone": { "one": "x", "other": "" },
            "forms": { "=0": "none", "few": "", "other": "many" } }));
        assert_eq!(
            lines,
            Lines::from([("forms".to_owned(), json!({ "=0": "none", "other": "many" }))])
        );
    }

    #[test]
    fn the_browser_gets_labels_counts_and_plain_texts() {
        let catalog = panel(
            "ru",
            &lines(json!({
                NAME: "Русский", LOWERCASE: "false",
                "Orders": "Заказы", ":count orders": { "=0": "нет", "one": ":count заказ", "other": ":count заказа" },
                ":count users": ":count чел.",
                "apples": { "one": "яблоко", "other": "яблок" }, "Hi, :name": "Привет, :name",
            })),
            &["Orders", "Users", "Products"],
        );
        assert_eq!((catalog.name.as_str(), catalog.lowercase_labels), ("Русский", false));
        assert_eq!(
            catalog.app["Orders"],
            json!({ "label": "Заказы", "count": { "one": "заказ", "other": "заказа" } })
        );
        assert_eq!(catalog.app["Users"], json!({ "count": { "other": "чел." } }));
        assert_eq!(catalog.app["apples"], "яблок");
        assert_eq!(
            catalog.app["Hi, :name"], "Привет, :name",
            "an app's text is left as written"
        );
        assert!(!catalog.app.contains_key("Products"));
        assert_eq!(catalog.notes, [""; 0]);
    }

    #[test]
    fn the_nearest_language_wins_then_the_nearest_source() {
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, json: &str| std::fs::write(directory.path().join(name), json).unwrap();
        file("pt.json", r#"{ "a": "app pt", "b": "app pt", "c": "" }"#);
        file("pt_BR.json", r#"{ "d": "app br" }"#);
        std::fs::create_dir(directory.path().join("panel")).unwrap();
        let first = embedded(&[
            ("pt-br.json", r#"{ "a": "first br" }"#),
            ("pt.json", r#"{ "b": "x", "c": "first pt" }"#),
        ]);
        let second = embedded(&[
            ("pt.json", r#"{ "c": "second pt", "e": "second pt" }"#),
            ("sub/pt.json", "nonsense"),
        ]);
        let sources = Sources {
            embedded: &[first, second],
            directory: directory.path(),
            debug: false,
        };
        let (read, own) = sources.lines("pt-BR").unwrap();
        assert!(own);
        assert_eq!(
            read,
            lines(json!({ "a": "first br", "b": "app pt", "c": "second pt", "d": "app br", "e": "second pt" }))
        );
        assert_eq!(
            sources.file("pt-BR").unwrap(),
            Some(directory.path().join("pt_BR.json"))
        );
        assert_eq!(
            sources.lines("pt_PT").unwrap().0["a"],
            "app pt",
            "the broader language's"
        );
        assert_eq!(sources.lines("de").unwrap(), (Lines::new(), false));
        // Shipped, and the app's word over it.
        assert_eq!(sources.lines("ru").unwrap().0, shipped("ru"));
        file("ru.json", r#"{ "backroom.error.not_found": "Нет такого." }"#);
        let ru = sources.lines("ru").unwrap().0;
        assert_eq!(ru["backroom.error.not_found"], "Нет такого.");
        assert_eq!(ru.len(), shipped("ru").len());
        file("de.json", "{ not json");
        let problem = sources.lines("de").unwrap_err();
        assert!(problem.contains("de.json"), "{problem}");
        // No directory at all is no translations.
        let nowhere = Sources {
            embedded: &[],
            directory: Path::new("/nowhere/lang"),
            debug: false,
        };
        assert_eq!(nowhere.lines("de").unwrap(), (Lines::new(), false));
    }
}
