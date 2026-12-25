//! The text the server writes in the viewer's language. `AdminContext::t` looks up app
//! text by its English; a `localized` widget's kernel words (a comparison phrase) come from
//! backroom's own strings, so the SPA looks up nothing in that item's data.

use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use icu_locale_core::Locale;
use icu_plurals::{PluralCategory, PluralRules};
use serde_json::Value;

use super::catalog::{Catalog, EN_STRINGS};

/// App text in the viewer's language, from [`AdminContext::t`](crate::AdminContext::t): the
/// catalog's entry for the English, or the English.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Localized<'a>(Cow<'a, str>);

impl Localized<'_> {
    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for Localized<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Localized<'_> {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Localized<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Localized<'_>> for String {
    fn from(text: Localized<'_>) -> Self {
        text.0.into_owned()
    }
}

/// `english` in `catalog`, as the SPA's `appText` looks it up: the `app` entry's text when it's a
/// string, its `label` when it's an object, else the English.
pub(crate) fn app_text<'a>(catalog: Option<&'a Catalog>, english: &'a str) -> Localized<'a> {
    let entry = catalog.and_then(|catalog| catalog.app.get(english));
    let text = match entry {
        Some(Value::String(text)) => Some(text.as_str()),
        Some(Value::Object(object)) => object.get("label").and_then(Value::as_str),
        _ => None,
    };
    Localized(Cow::Borrowed(text.unwrap_or(english)))
}

/// backroom's text `key` in `catalog` (English when it has none), with `{count}` filled in and,
/// for a plural object, the form CLDR selects for `count` in the catalog's language.
pub(crate) fn kernel_text(catalog: Option<&Catalog>, key: &str, count: Option<u64>) -> String {
    let own = catalog.and_then(|catalog| {
        let value = catalog.strings.get(key)?;
        form(value, &catalog.locale, count)
    });
    let text = own
        .or_else(|| EN_STRINGS.get(key).and_then(|value| form(value, "en", count)))
        .unwrap_or_else(|| key.to_owned());
    super::messages::fill(&text, |name| {
        (name == "count").then(|| count.map(|n| n.to_string())).flatten()
    })
}

/// A keyed `text` in `catalog`'s language: the catalog's entry for its key with its params filled
/// in (a plural entry's form chosen by `count`), or its English when the catalog has no entry or
/// the text has no key. Text the server keeps (a run's message and view) is read later without the
/// SPA's lookup, so it is written in the requester's language when it is made.
pub(crate) fn localize(catalog: Option<&Catalog>, text: &super::Text) -> String {
    let own = text.key().and_then(|key| {
        let catalog = catalog?;
        let count = key.params.get("count").and_then(Value::as_u64);
        let template = form(catalog.strings.get(key.key)?, &catalog.locale, count)?;
        Some(super::messages::fill(&template, |name| {
            key.params.get(name).map(super::messages::param_text)
        }))
    });
    own.unwrap_or_else(|| text.english().to_owned())
}

/// A string as is, or a plural object's form for `count` (its `other` when it lacks that one).
fn form(value: &Value, locale: &str, count: Option<u64>) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Object(forms) => {
            let category = count.map_or("other", |n| category(locale, n));
            // A form for this very number (`=0`) wins over its category's.
            count
                .and_then(|n| forms.get(&format!("={n}")))
                .or_else(|| forms.get(category))
                .or_else(|| forms.get("other"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        }
        _ => None,
    }
}

/// The cardinal plural category of `n` in `locale` (CLDR, through ICU4X's compiled data), `other`
/// for a locale ICU can't parse.
pub(crate) fn category(locale: &str, n: u64) -> &'static str {
    let Ok(parsed) = Locale::try_from_str(locale) else {
        return "other";
    };
    let Ok(rules) = PluralRules::try_new_cardinal((&parsed).into()) else {
        return "other";
    };
    name(rules.category_for(n))
}

/// Every category numbers have in `locale`, by the same data.
pub(crate) fn categories(locale: &str) -> Vec<&'static str> {
    let rules = Locale::try_from_str(&locale.replace('_', "-"))
        .ok()
        .and_then(|parsed| PluralRules::try_new_cardinal((&parsed).into()).ok());
    let used: Vec<_> = rules.iter().flat_map(PluralRules::categories).map(name).collect();
    let mut categories = super::catalog::CATEGORIES.to_vec();
    categories.retain(|category| used.contains(category));
    categories
}

const fn name(category: PluralCategory) -> &'static str {
    match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_follow_cldr() {
        assert_eq!(category("en", 1), "one");
        assert_eq!(category("en", 14), "other");
        assert_eq!(category("ru", 21), "one");
        assert_eq!(category("ru", 3), "few");
        assert_eq!(category("ru", 14), "many");
        assert_eq!(category("pt-BR", 0), "one");
        assert_eq!(category("not a tag!", 1), "other");
    }

    #[test]
    fn kernel_text_falls_back_to_english() {
        assert_eq!(
            kernel_text(None, "chart.vs_previous_days", Some(1)),
            "vs previous 1 day"
        );
        assert_eq!(
            kernel_text(None, "chart.vs_previous_days", Some(14)),
            "vs previous 14 days"
        );
        assert_eq!(kernel_text(None, "chart.other", None), "Other");
    }

    #[test]
    fn a_form_for_the_very_number_wins() {
        let forms =
            serde_json::json!({ "=0": "none", "=1": "just one", "one": "{count} row", "other": "{count} rows" });
        let of = |n| form(&forms, "en", Some(n)).unwrap();
        assert_eq!(
            (of(0).as_str(), of(1).as_str(), of(2).as_str()),
            ("none", "just one", "{count} rows")
        );
        assert_eq!(form(&forms, "en", None).unwrap(), "{count} rows");
    }
}
