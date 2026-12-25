//! Which language a person on the web surface sees.

use super::catalog::Languages;

/// The cookie the Account menu's language choice sets.
pub const COOKIE: &str = "backroom_locale";

/// The resolved locale: the first of the viewer's choice (`cookie`), the app's per-user
/// value (`user`), the browser's `Accept-Language`, and the panel default that names a registered
/// locale or `en`.
pub fn resolve(
    languages: &Languages,
    cookie: Option<&str>,
    user: Option<&str>,
    accept_language: Option<&str>,
) -> String {
    cookie
        .and_then(|locale| languages.known(locale))
        .or_else(|| user.and_then(|locale| languages.known(locale)))
        .or_else(|| accept_language.and_then(|header| best_match(languages, header)))
        .unwrap_or_else(|| languages.default_locale())
        .to_owned()
}

/// The best registered match for an `Accept-Language` header: by `q` (highest first, `q=0`
/// excluded, ties in header order), each range tried as the exact tag, then its language subtag
/// (`pt-BR` → `pt`); case-insensitive. `*` matches nothing in particular.
pub fn best_match<'a>(languages: &'a Languages, header: &str) -> Option<&'a str> {
    // `q=0` ranges: never chosen, not even through another range's language subtag.
    let mut excluded: Vec<&str> = Vec::new();
    let mut ranges: Vec<(f32, usize, &str)> = header
        .split(',')
        .enumerate()
        .filter_map(|(index, part)| {
            let mut pieces = part.split(';');
            let tag = pieces.next()?.trim();
            if tag.is_empty() || tag == "*" {
                return None;
            }
            let mut q = 1.0_f32;
            for parameter in pieces {
                if let Some((name, value)) = parameter.split_once('=')
                    && name.trim().eq_ignore_ascii_case("q")
                {
                    q = value.trim().parse().ok().filter(|q: &f32| (0.0..=1.0).contains(q))?;
                }
            }
            if q == 0.0 {
                excluded.push(tag);
                return None;
            }
            Some((q, index, tag))
        })
        .collect();
    ranges.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let allowed = |locale: &&str| !excluded.iter().any(|tag| tag.eq_ignore_ascii_case(locale));
    ranges.into_iter().find_map(|(_, _, tag)| {
        languages.known(tag).filter(allowed).or_else(|| {
            tag.split_once('-')
                .and_then(|(language, _)| languages.known(language))
                .filter(allowed)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn languages() -> Languages {
        let catalog = |locale: &str| format!(r#"{{ "locale": "{locale}", "name": "{locale}" }}"#);
        Languages::new(&[catalog("ru"), catalog("pt"), catalog("de-CH")], None).unwrap()
    }

    #[test]
    fn the_order_is_cookie_user_browser_default() {
        let languages = languages();
        assert_eq!(resolve(&languages, Some("ru"), Some("pt"), Some("de-CH")), "ru");
        assert_eq!(resolve(&languages, Some("xx"), Some("pt"), Some("de-CH")), "pt");
        assert_eq!(resolve(&languages, None, Some("xx"), Some("de-CH")), "de-CH");
        assert_eq!(resolve(&languages, None, None, Some("fr")), "en");
        assert_eq!(resolve(&languages, None, None, None), "en");
        let defaulted = Languages::new(&[r#"{ "locale": "ru", "name": "ru" }"#.to_owned()], Some("ru")).unwrap();
        assert_eq!(resolve(&defaulted, None, None, Some("fr")), "ru");
        assert_eq!(
            resolve(&defaulted, Some("en"), None, None),
            "en",
            "English is always known"
        );
    }

    #[test]
    fn accept_language_honours_q_case_and_subtags() {
        let languages = languages();
        assert_eq!(best_match(&languages, "fr, ru;q=0.5, pt;q=0.9"), Some("pt"));
        assert_eq!(best_match(&languages, "RU"), Some("ru"));
        assert_eq!(best_match(&languages, "pt-BR"), Some("pt"), "the language subtag");
        assert_eq!(
            best_match(&languages, "de-ch"),
            Some("de-CH"),
            "case-insensitive exact tag"
        );
        assert_eq!(best_match(&languages, "ru;q=0, pt;q=0.1"), Some("pt"), "q=0 excludes");
        assert_eq!(best_match(&languages, "ru;q=0"), None);
        assert_eq!(best_match(&languages, "*"), None);
        assert_eq!(best_match(&languages, "ru;q=2"), None, "an invalid q drops the range");
        assert_eq!(best_match(&languages, "en-US, ru"), Some("en"));
        assert_eq!(
            best_match(&languages, "pt-BR, pt;q=0, ru;q=0.5"),
            Some("ru"),
            "an excluded language isn't reached through a subtag"
        );
    }

    #[test]
    fn a_tag_is_what_intl_accepts() {
        for good in ["ru", "pt-BR", "zh-Hant-TW", "sr-Latn", "es-419", "de-CH-1996", "fil"] {
            assert!(crate::i18n::catalog::is_tag(good), "{good}");
        }
        for bad in [
            "pt-BR-BR",
            "uk-u",
            "en-x-private",
            "de-1996-1996",
            "r",
            "ru-",
            "ru_RU",
            "e1",
            "abcd-RU",
            "en-US-a-bc",
        ] {
            assert!(!crate::i18n::catalog::is_tag(bad), "{bad}");
        }
    }
}
