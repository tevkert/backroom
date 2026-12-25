//! A language's catalog: what the SPA reads of the panel's translations, built from Laravel's
//! language files (`files.rs`) and served as an immutable file.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use serde_json::{Map, Value};
use sha2::Digest;

use super::files;
use super::messages::{self, MESSAGES, Template};

/// The SPA's English (`lang/panel/en.json`), embedded so a fresh clone builds without Node.
pub const EN_JSON: &str = include_str!("../../lang/panel/en.json");

/// The `Intl.PluralRules` categories a plural object may name.
pub const CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// One language the panel offers: its header, its maps, and the file the SPA gets.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Catalog {
    /// The BCP 47 tag, the file's identity.
    pub locale: String,
    /// The language's own name, for the language menu.
    pub name: String,
    /// Whether the SPA may lowercase an app label inside a sentence.
    pub lowercase_labels: bool,
    /// backroom's text by key: a string or a plural object.
    pub strings: Map<String, Value>,
    /// The app's text by its English.
    pub app: Map<String, Value>,
    /// The file's bytes, served as is.
    pub source: Arc<str>,
    /// The first 16 hex characters of the file's SHA-256.
    pub hash: String,
    /// The language as the app writes it (`pt_BR`), for Laravel's own translations.
    pub(crate) spelling: String,
    /// What in the language files won't work as written.
    pub(crate) notes: Vec<String>,
}

impl Catalog {
    /// Parses and checks a catalog file (with its boot errors).
    ///
    /// # Errors
    ///
    /// Why the file isn't a catalog.
    pub fn parse(source: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(source).map_err(|error| format!("invalid JSON: {error}"))?;
        let Value::Object(mut object) = value else {
            return Err("a catalog is a JSON object".to_owned());
        };
        let locale = match object.remove("locale") {
            Some(Value::String(locale)) => locale,
            Some(_) => return Err("`locale` must be a string".to_owned()),
            None => return Err("`locale` is missing".to_owned()),
        };
        if !is_tag(&locale) {
            return Err(format!("`{locale}` isn't a BCP 47 language tag"));
        }
        let at = |message: String| format!("`{locale}`: {message}");
        let name = match object.remove("name") {
            Some(Value::String(name)) if !name.trim().is_empty() => name,
            Some(_) => return Err(at("`name` must be a non-empty string".to_owned())),
            None => return Err(at("`name` is missing".to_owned())),
        };
        let lowercase_labels = match object.remove("lowercase_labels") {
            None => true,
            Some(Value::Bool(flag)) => flag,
            Some(_) => return Err(at("`lowercase_labels` must be true or false".to_owned())),
        };
        let strings = match object.remove("strings") {
            None => Map::new(),
            Some(Value::Object(strings)) => strings,
            Some(_) => return Err(at("`strings` must be an object".to_owned())),
        };
        for (key, value) in &strings {
            check_entry(value).map_err(|problem| at(format!("`strings.{key}`: {problem}")))?;
        }
        let app = match object.remove("app") {
            None => Map::new(),
            Some(Value::Object(app)) => app,
            Some(_) => return Err(at("`app` must be an object".to_owned())),
        };
        for (english, value) in &app {
            check_app(value).map_err(|problem| at(format!("`app[{english:?}]`: {problem}")))?;
        }
        if let Some(unknown) = object.keys().next() {
            return Err(at(format!("unknown member `{unknown}`")));
        }
        Ok(Self {
            spelling: locale.clone(),
            locale,
            name,
            lowercase_labels,
            strings,
            app,
            source: Arc::from(source),
            hash: hash_of(source),
            notes: Vec::new(),
        })
    }

    /// A catalog from its parts, with the file they make.
    pub(crate) fn build(
        locale: &str,
        spelling: &str,
        name: &str,
        lowercase_labels: bool,
        strings: Map<String, Value>,
        app: Map<String, Value>,
        notes: Vec<String>,
    ) -> Self {
        let source = serde_json::json!({
            "locale": locale,
            "name": name,
            "lowercase_labels": lowercase_labels,
            "strings": strings,
            "app": app,
        })
        .to_string();
        Self {
            locale: locale.to_owned(),
            name: name.to_owned(),
            lowercase_labels,
            strings,
            app,
            hash: hash_of(&source),
            source: Arc::from(source),
            spelling: spelling.to_owned(),
            notes,
        }
    }

    /// The file name the catalog route serves it under: `{locale}.{hash}.json`.
    pub fn file_name(&self) -> String {
        format!("{}.{}.json", self.locale, self.hash)
    }

    /// What boot logs as warnings: keys neither English source has, and placeholders a
    /// translation uses that its English lacks, per plural form.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings: Vec<String> = self
            .notes
            .iter()
            .map(|note| format!("`{}`: {note}", self.locale))
            .collect();
        for (key, value) in &self.strings {
            let Some(allowed) = english_placeholders(key) else {
                warnings.push(format!("`{}`: unknown key `{key}`", self.locale));
                continue;
            };
            for (form, text) in forms(value) {
                for name in messages::placeholders(text) {
                    if !allowed.contains(&name) {
                        let form = form.map_or_else(String::new, |form| format!(" ({form})"));
                        warnings.push(format!(
                            "`{}`: `{key}`{form} uses `{{{name}}}`, which its English doesn't have",
                            self.locale
                        ));
                    }
                }
            }
        }
        warnings
    }
}

/// The first 16 hex characters of the SHA-256 of a catalog's file.
fn hash_of(source: &str) -> String {
    hex::encode(sha2::Sha256::digest(source.as_bytes()))[..16].to_owned()
}

/// Whether `form` names a plural form: a category, or one number (`=0`).
fn is_form(form: &str) -> bool {
    CATEGORIES.contains(&form)
        || form
            .strip_prefix('=')
            .is_some_and(|number| number.parse::<fixed_decimal::Decimal>().is_ok())
}

/// A translation: a string, or a plural object of strings by form, with `other`.
pub(crate) fn check_entry(value: &Value) -> Result<(), String> {
    match value {
        Value::String(_) => Ok(()),
        Value::Object(forms) => check_plural(forms),
        _ => Err("a value is a string or a plural object".to_owned()),
    }
}

fn check_plural(forms: &Map<String, Value>) -> Result<(), String> {
    for (category, text) in forms {
        if !is_form(category) {
            return Err(format!("`{category}` isn't a plural category or a number such as `=0`"));
        }
        if !text.is_string() {
            return Err(format!("the `{category}` form must be a string"));
        }
    }
    if forms.contains_key("other") {
        Ok(())
    } else {
        Err("a plural object must contain `other`".to_owned())
    }
}

/// An `app` value: a string, or `{ "label": …, "count": <plural object> }`.
fn check_app(value: &Value) -> Result<(), String> {
    match value {
        Value::String(_) => Ok(()),
        Value::Object(entry) => {
            if let Some(unknown) = entry.keys().find(|key| *key != "label" && *key != "count") {
                return Err(format!("unknown member `{unknown}`"));
            }
            if entry.get("label").is_some_and(|label| !label.is_string()) {
                return Err("`label` must be a string".to_owned());
            }
            match entry.get("count") {
                None => Ok(()),
                Some(Value::Object(forms)) => check_plural(forms).map_err(|problem| format!("`count`: {problem}")),
                Some(_) => Err("`count` must be a plural object".to_owned()),
            }
        }
        _ => Err("a value is a string or a `{ label, count }` object".to_owned()),
    }
}

/// A value's forms: one unnamed form for a string, each category's for a plural object.
fn forms(value: &Value) -> Vec<(Option<&str>, &str)> {
    match value {
        Value::String(text) => vec![(None, text.as_str())],
        Value::Object(forms) => forms
            .iter()
            .filter_map(|(category, text)| Some((Some(category.as_str()), text.as_str()?)))
            .collect(),
        _ => Vec::new(),
    }
}

/// A BCP 47 language tag that every `Intl` constructor in the SPA accepts: a language (2–3 or
/// 5–8 letters), then an optional script (4 letters), an optional region (2 letters or 3 digits)
/// and distinct variants (5–8 letters or digits, or 4 starting with a digit). Extensions and
/// private use aren't languages a catalog names.
pub fn is_tag(tag: &str) -> bool {
    let alpha =
        |part: &str, lengths: &[usize]| lengths.contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphabetic());
    let mut parts = tag.split('-').peekable();
    if !parts
        .next()
        .is_some_and(|language| alpha(language, &[2, 3, 5, 6, 7, 8]))
    {
        return false;
    }
    parts.next_if(|part| alpha(part, &[4]));
    parts.next_if(|part| alpha(part, &[2]) || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit())));
    let mut variants = Vec::new();
    for part in parts {
        let variant = part.chars().all(|c| c.is_ascii_alphanumeric())
            && ((5..=8).contains(&part.len()) || (part.len() == 4 && part.starts_with(|c: char| c.is_ascii_digit())));
        let lower = part.to_ascii_lowercase();
        if !variant || variants.contains(&lower) {
            return false;
        }
        variants.push(lower);
    }
    true
}

/// The BCP 47 tag of a language as Laravel may write it: `pt-BR` for `pt_BR`. `russian` is a valid
/// tag, but Laravel and browsers know no such language.
pub(crate) fn tag_of(language: &str) -> Option<String> {
    let tag = language.replace('_', "-");
    if !is_tag(&tag) || tag.split('-').next().is_some_and(|language| language.len() > 3) {
        return None;
    }
    Some(if tag.eq_ignore_ascii_case("en") {
        "en".to_owned()
    } else {
        tag
    })
}

/// The SPA's English strings (`en.json`'s `strings`).
pub(crate) static EN_STRINGS: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    let value: Value = serde_json::from_str(EN_JSON).expect("backroom: lang/panel/en.json is JSON");
    match value.get("strings") {
        Some(Value::Object(strings)) => strings.clone(),
        _ => Map::new(),
    }
});

/// The placeholders `key`'s English uses across its forms, from whichever English source has it;
/// `None` for a key neither has.
fn english_placeholders(key: &str) -> Option<BTreeSet<String>> {
    if let Some(value) = EN_STRINGS.get(key) {
        return Some(
            forms(value)
                .into_iter()
                .flat_map(|(_, text)| messages::placeholders(text))
                .collect(),
        );
    }
    messages::template(key).map(|template| match template {
        Template::One(text) => messages::placeholders(text).into_iter().collect(),
        Template::Count(one, other) => messages::placeholders(one)
            .into_iter()
            .chain(messages::placeholders(other))
            .collect(),
    })
}

/// `key`'s English from whichever source has it, with plural forms as an object.
pub(crate) fn english(key: &str) -> Option<Value> {
    EN_STRINGS
        .get(key)
        .cloned()
        .or_else(|| messages::template(key).map(template_value))
}

fn template_value(template: Template) -> Value {
    match template {
        Template::One(text) => Value::String(text.to_owned()),
        Template::Count(one, other) => serde_json::json!({ "one": one, "other": other }),
    }
}

/// Every key either English source has, sorted: the SPA's, then the server's.
pub fn english_keys() -> BTreeMap<String, Value> {
    let mut keys: BTreeMap<String, Value> = EN_STRINGS
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (key, template) in MESSAGES {
        keys.insert((*key).to_owned(), template_value(*template));
    }
    keys
}

/// The panel's languages: English, every registered catalog, and the default.
#[derive(Clone, Debug)]
pub struct Languages {
    catalogs: Vec<Arc<Catalog>>,
    default: String,
}

impl Languages {
    /// Parses catalog files and checks the default.
    ///
    /// # Errors
    ///
    /// The first problem.
    pub fn new(sources: &[String], default: Option<&str>) -> Result<Self, String> {
        let catalogs = sources
            .iter()
            .enumerate()
            .map(|(index, source)| {
                Catalog::parse(source).map_err(|problem| format!("language #{}: {problem}", index + 1))
            })
            .collect::<Vec<_>>();
        Self::of(catalogs, default).map_err(|mut problems| problems.swap_remove(0))
    }

    /// The languages a panel names, from Laravel's language files, with every boot error. The
    /// default is the panel's, else the app's own language when the panel offers it.
    pub(crate) fn load(
        languages: &[String],
        default: Option<&str>,
        app_locale: &str,
        sources: files::Sources<'_>,
        plurals: &BTreeSet<String>,
    ) -> Result<Self, Vec<String>> {
        let catalogs = languages
            .iter()
            .map(|language| Self::read(language, sources, plurals))
            .collect();
        let mut loaded = Self::of(catalogs, default)?;
        if default.is_none()
            && let Some(own) = loaded.known(app_locale)
        {
            loaded.default = own.to_owned();
        }
        Ok(loaded)
    }

    /// One language of the panel's, named as `BackroomPanel::language` takes it.
    fn read(language: &str, sources: files::Sources<'_>, plurals: &BTreeSet<String>) -> Result<Catalog, String> {
        let language = language.trim();
        if language.starts_with('{') {
            return Err(
                "`.language(..)` takes a language's code, such as `ru`, not a catalog's text. Its translations \
                 belong in Laravel's own file, `lang/ru.json`: move the old file out of `lang`, then run \
                 `backroom:lang:export ru --from <the old file>`"
                    .to_owned(),
            );
        }
        let tag =
            tag_of(language).ok_or_else(|| format!("`{language}` isn't a language's code, such as `ru` or `pt_BR`"))?;
        if tag == "en" {
            return Err("language `en` is built in; name other languages".to_owned());
        }
        let (lines, own) = sources
            .lines(language)
            .map_err(|problem| format!("language `{language}`: {problem}"))?;
        if lines.is_empty() && !own {
            return Err(format!(
                "language `{language}` has no translations: there is no `{}`, and backroom ships none. To start \
                 one, write `{{}}` into that file and run `backroom:lang:export {language}`, with `--from <file>` \
                 for a catalog from before backroom used Laravel's files",
                sources.directory.join(format!("{language}.json")).display()
            ));
        }
        let mut catalog = files::compile(&tag, language, &lines, plurals);
        if !own {
            catalog.notes.push(format!(
                "the app has no translations of its own: there is no `{}`. If the app runs without its `lang` \
                 directory, embed it with `.translations(laravel::embed!(\"lang\"))`",
                sources.directory.join(format!("{language}.json")).display()
            ));
        }
        Ok(catalog)
    }

    /// `catalogs` as the panel's languages, or every reason they can't be. The default is checked
    /// only when every catalog is sound, since a default naming a broken one would read as
    /// unregistered.
    fn of(found: Vec<Result<Catalog, String>>, default: Option<&str>) -> Result<Self, Vec<String>> {
        let mut catalogs: Vec<Arc<Catalog>> = Vec::new();
        let mut problems = Vec::new();
        for catalog in found {
            let catalog = match catalog {
                Ok(catalog) => catalog,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            if catalog.locale.eq_ignore_ascii_case("en") {
                problems.push("language `en` is built in; register other languages".to_owned());
                continue;
            }
            if catalogs
                .iter()
                .any(|seen| seen.locale.eq_ignore_ascii_case(&catalog.locale))
            {
                problems.push(format!("language `{}` is registered twice", catalog.locale));
                continue;
            }
            catalogs.push(Arc::new(catalog));
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let mut languages = Self {
            catalogs,
            default: "en".to_owned(),
        };
        if let Some(default) = default {
            languages.default = languages
                .known(default)
                .ok_or_else(|| vec![format!("default_locale `{default}` isn't a registered language")])?
                .to_owned();
        }
        Ok(languages)
    }

    /// The registered catalogs, in registration order.
    pub fn catalogs(&self) -> &[Arc<Catalog>] {
        &self.catalogs
    }

    /// The panel default (`en` unless set).
    pub fn default_locale(&self) -> &str {
        &self.default
    }

    /// The catalog for `locale` (in any case, with `-` or `_`), if registered.
    pub fn catalog(&self, locale: &str) -> Option<&Arc<Catalog>> {
        let locale = files::normalize(locale);
        self.catalogs
            .iter()
            .find(|catalog| files::normalize(&catalog.locale) == locale)
    }

    /// `locale` as registered (its canonical spelling), or `en`; `None` when neither.
    pub fn known(&self, locale: &str) -> Option<&str> {
        if locale.eq_ignore_ascii_case("en") {
            Some("en")
        } else {
            self.catalog(locale).map(|catalog| catalog.locale.as_str())
        }
    }

    /// `locale` as Laravel names it: the spelling the app registered, or `en`.
    pub(crate) fn spelling(&self, locale: Option<&str>) -> &str {
        locale
            .and_then(|locale| self.catalog(locale))
            .map_or("en", |catalog| catalog.spelling.as_str())
    }

    /// Whether only English exists.
    pub fn only_english(&self) -> bool {
        self.catalogs.is_empty()
    }

    /// The language menu's entries: English, then each catalog (`{ locale, name }`).
    pub fn menu(&self) -> Vec<Value> {
        self.choices()
            .into_iter()
            .map(|choice| serde_json::to_value(choice).unwrap())
            .collect()
    }
    pub(crate) fn choices(&self) -> Vec<crate::wire::bootstrap::LocaleChoice> {
        use crate::wire::bootstrap::LocaleChoice;
        std::iter::once(LocaleChoice {
            locale: "en".into(),
            name: "English".into(),
        })
        .chain(self.catalogs.iter().map(|catalog| LocaleChoice {
            locale: catalog.locale.clone(),
            name: catalog.name.clone(),
        }))
        .collect()
    }

    /// The catalog route's file (`{locale}.{hash}.json`), if it names a registered catalog.
    pub fn file(&self, file: &str) -> Option<&Arc<Catalog>> {
        let stem = file.strip_suffix(".json")?;
        let (locale, hash) = stem.rsplit_once('.')?;
        self.catalogs
            .iter()
            .find(|catalog| catalog.locale == locale && catalog.hash == hash)
    }
}

impl Default for Languages {
    fn default() -> Self {
        Self {
            catalogs: Vec::new(),
            default: "en".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(strings: &str) -> String {
        format!(r#"{{ "locale": "ru", "name": "Русский", "strings": {strings} }}"#)
    }

    #[test]
    fn boot_errors() {
        let fails = |source: &str, says: &str| {
            let problem = Catalog::parse(source).expect_err(source);
            assert!(problem.contains(says), "{problem} / {says}");
        };
        fails("{", "invalid JSON");
        fails(r#"{ "name": "x" }"#, "`locale` is missing");
        fails(r#"{ "locale": "ru" }"#, "`name` is missing");
        fails(r#"{ "locale": "r_u", "name": "x" }"#, "BCP 47");
        fails(
            &catalog(r#"{ "rule.problems": { "one": "x" } }"#),
            "must contain `other`",
        );
        fails(
            &catalog(r#"{ "rule.problems": { "lots": "x", "other": "y" } }"#),
            "plural category",
        );
        fails(
            r#"{ "locale": "ru", "name": "x", "app": { "Products": { "count": { "one": "x" } } } }"#,
            "`other`",
        );
        let ru = catalog("{}");
        assert!(
            Languages::new(&[ru.clone(), ru.clone()], None)
                .unwrap_err()
                .contains("twice")
        );
        assert!(
            Languages::new(std::slice::from_ref(&ru), Some("de"))
                .unwrap_err()
                .contains("default_locale")
        );
        assert_eq!(Languages::new(&[ru], Some("RU")).unwrap().default_locale(), "ru");
        assert!(Languages::new(&[catalog("{}").replace("\"ru\"", "\"en\"")], None).is_err());
    }

    #[test]
    fn warnings_name_unknown_keys_and_extra_placeholders_per_form() {
        let ru = Catalog::parse(&catalog(
            r#"{ "nope.key": "x", "rule.max_length": "Не больше {count} {extra}.",
                 "rule.problems": { "one": "{count} ошибка", "few": "{count} {bad}", "other": "{count}" } }"#,
        ))
        .unwrap();
        let warnings = ru.warnings();
        assert!(
            warnings.iter().any(|w| w.contains("unknown key `nope.key`")),
            "{warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("`rule.max_length` uses `{extra}`")),
            "{warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("`rule.problems` (few) uses `{bad}`")),
            "{warnings:?}"
        );
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn files_are_named_by_locale_and_hash() {
        let languages = Languages::new(&[catalog("{}")], None).unwrap();
        let ru = &languages.catalogs()[0];
        assert_eq!(ru.hash.len(), 16);
        assert!(languages.file(&ru.file_name()).is_some());
        assert!(languages.file(&format!("ru.{}.json", "0".repeat(16))).is_none());
        assert!(languages.file("ru.json").is_none());
        assert!(languages.file(&format!("en.{}.json", ru.hash)).is_none());
        assert_eq!(languages.known("RU"), Some("ru"));
        assert_eq!(languages.known("de"), None);
    }
}
