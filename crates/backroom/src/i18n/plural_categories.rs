//! The cardinal plural categories of common languages, by primary language subtag.
//!
//! Generated from CLDR 48 (ICU 78's `Intl.PluralRules(locale).resolvedOptions().pluralCategories`).
//! `backroom:lang:check` uses it to report plural objects missing a category; the SPA selects forms
//! with the browser's own `Intl.PluralRules`, so a stale row only changes what the check reports.

/// `(primary subtag, categories)`, sorted by subtag; each list in CLDR order and ending in `other`.
pub const TABLE: &[(&str, &[&str])] = &[
    ("af", &["one", "other"]),
    ("am", &["one", "other"]),
    ("ar", &["zero", "one", "two", "few", "many", "other"]),
    ("az", &["one", "other"]),
    ("be", &["one", "few", "many", "other"]),
    ("bg", &["one", "other"]),
    ("bn", &["one", "other"]),
    ("bs", &["one", "few", "other"]),
    ("ca", &["one", "many", "other"]),
    ("cs", &["one", "few", "many", "other"]),
    ("cy", &["zero", "one", "two", "few", "many", "other"]),
    ("da", &["one", "other"]),
    ("de", &["one", "other"]),
    ("el", &["one", "other"]),
    ("en", &["one", "other"]),
    ("es", &["one", "many", "other"]),
    ("et", &["one", "other"]),
    ("eu", &["one", "other"]),
    ("fa", &["one", "other"]),
    ("fi", &["one", "other"]),
    ("fil", &["one", "other"]),
    ("fr", &["one", "many", "other"]),
    ("ga", &["one", "two", "few", "many", "other"]),
    ("gl", &["one", "other"]),
    ("gu", &["one", "other"]),
    ("he", &["one", "two", "other"]),
    ("hi", &["one", "other"]),
    ("hr", &["one", "few", "other"]),
    ("hu", &["one", "other"]),
    ("hy", &["one", "other"]),
    ("id", &["other"]),
    ("is", &["one", "other"]),
    ("it", &["one", "many", "other"]),
    ("ja", &["other"]),
    ("ka", &["one", "other"]),
    ("kk", &["one", "other"]),
    ("km", &["other"]),
    ("kn", &["one", "other"]),
    ("ko", &["other"]),
    ("lt", &["one", "few", "many", "other"]),
    ("lv", &["zero", "one", "other"]),
    ("mk", &["one", "other"]),
    ("ml", &["one", "other"]),
    ("mn", &["one", "other"]),
    ("mr", &["one", "other"]),
    ("ms", &["other"]),
    ("mt", &["one", "two", "few", "many", "other"]),
    ("my", &["other"]),
    ("nb", &["one", "other"]),
    ("ne", &["one", "other"]),
    ("nl", &["one", "other"]),
    ("no", &["one", "other"]),
    ("pa", &["one", "other"]),
    ("pl", &["one", "few", "many", "other"]),
    ("pt", &["one", "many", "other"]),
    ("ro", &["one", "few", "other"]),
    ("ru", &["one", "few", "many", "other"]),
    ("si", &["one", "other"]),
    ("sk", &["one", "few", "many", "other"]),
    ("sl", &["one", "two", "few", "other"]),
    ("sq", &["one", "other"]),
    ("sr", &["one", "few", "other"]),
    ("sv", &["one", "other"]),
    ("sw", &["one", "other"]),
    ("ta", &["one", "other"]),
    ("te", &["one", "other"]),
    ("th", &["other"]),
    ("tr", &["one", "other"]),
    ("uk", &["one", "few", "many", "other"]),
    ("ur", &["one", "other"]),
    ("uz", &["one", "other"]),
    ("vi", &["other"]),
    ("zh", &["other"]),
    ("zu", &["one", "other"]),
];

/// The categories `locale` needs (by its primary subtag, case-insensitive), or `None` when the
/// table doesn't know the language.
pub fn categories(locale: &str) -> Option<&'static [&'static str]> {
    let primary = locale.split(['-', '_']).next()?.to_ascii_lowercase();
    TABLE
        .binary_search_by(|(tag, _)| (*tag).cmp(primary.as_str()))
        .ok()
        .map(|index| TABLE[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_ends_in_other() {
        assert!(
            TABLE.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "sorted, no duplicates"
        );
        for (tag, categories) in TABLE {
            assert_eq!(categories.last(), Some(&"other"), "{tag}");
        }
    }

    #[test]
    fn lookups_use_the_primary_subtag() {
        assert_eq!(categories("ru"), Some(&["one", "few", "many", "other"][..]));
        assert_eq!(categories("pt-BR"), Some(&["one", "many", "other"][..]));
        assert_eq!(categories("EN"), Some(&["one", "other"][..]));
        assert_eq!(categories("ja"), Some(&["other"][..]));
        assert_eq!(categories("tlh"), None);
    }
}
