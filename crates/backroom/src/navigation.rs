//! How a panel lays out its navigation, and the keys of its navigation groups.
//!
//! A group's key is derived from its raw (untranslated) name, so it is the same for every viewer
//! and language. Two declared groups with the same key are a boot error, and an app group can
//! never take the keys of the default group (`resources`) or of Governance (`governance`).

/// Where the panel's navigation goes: the sidebar (the default) or a bar across the top.
/// The mobile drawer is the same in both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(
        description = "A navigation layout other than the sidebar (`backroom::navigation::NavStyle`).",
        rename_all = "snake_case"
    )
)]
pub enum NavStyle {
    /// A sidebar on the left (the default).
    #[default]
    #[cfg_attr(feature = "wire-contract", schemars(skip))]
    Sidebar,
    /// A horizontal bar across the top: groups of two or more entries become menus.
    #[cfg_attr(feature = "wire-contract", schemars(description = "A bar across the top."))]
    TopBar,
}

impl NavStyle {
    /// `manifest.panel.navigation`: absent for the sidebar.
    pub(crate) const fn wire(self) -> Option<&'static str> {
        match self {
            Self::Sidebar => None,
            Self::TopBar => Some("top_bar"),
        }
    }
}

/// The keys of the default group and of Governance, which no app group can take.
const RESERVED: [&str; 2] = ["resources", "governance"];

/// The slug of a group name: lower-case, each run of characters that are neither alphabetic nor
/// numeric becomes `-`, trimmed at both ends; `group` when nothing is left.
fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut dash = false;
    for c in name.to_lowercase().chars() {
        if c.is_alphabetic() || c.is_numeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    if out.is_empty() { "group".to_owned() } else { out }
}

/// A declared group's key: its slug, with `-2` when the slug is a reserved key.
pub(crate) fn group_key(name: &str) -> String {
    let slug = slug(name);
    if RESERVED.contains(&slug.as_str()) {
        format!("{slug}-2")
    } else {
        slug
    }
}

/// The boot errors for distinct group names with the same key: one per name that clashes with an
/// earlier one. An empty name is the default group (as the SPA reads it), so it has no key of its
/// own and clashes with nothing.
pub(crate) fn key_clashes<'a>(groups: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen: Vec<(String, &str)> = Vec::new();
    let mut clashes = Vec::new();
    for name in groups.into_iter().filter(|name| !name.is_empty()) {
        let key = group_key(name);
        if seen.iter().any(|(_, seen_name)| *seen_name == name) {
            continue;
        }
        if let Some((_, other)) = seen
            .iter()
            .find(|(seen_key, seen_name)| *seen_key == key && *seen_name != name)
        {
            clashes.push(format!(
                "navigation groups \"{other}\" and \"{name}\" have the same key `{key}`; rename one"
            ));
        }
        seen.push((key, name));
    }
    clashes
}

/// `manifest.panel.group_keys`: each group the viewer's resources, pages and nav links name (in
/// that order), with its key. Only what this viewer's manifest holds, so no hidden group is named;
/// an empty name is the default group, whose key is fixed.
pub(crate) fn manifest_keys<'a>(groups: impl IntoIterator<Item = &'a str>) -> crate::wire::manifest::GroupKeys {
    let mut keys = crate::wire::manifest::GroupKeys::default();
    for group in groups {
        keys.insert(group);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_keep_letters_and_digits_in_any_script() {
        assert_eq!(slug("Shop"), "shop");
        assert_eq!(slug("  Shop & Orders!! "), "shop-orders");
        assert_eq!(slug("Магазин 2"), "магазин-2");
        assert_eq!(slug("Café—Bar"), "café-bar");
        assert_eq!(slug("!!!"), "group");
        assert_eq!(slug(""), "group");
    }

    #[test]
    fn reserved_keys_always_get_a_suffix() {
        assert_eq!(group_key("Resources"), "resources-2");
        assert_eq!(group_key("governance"), "governance-2");
        assert_eq!(group_key("Help"), "help");
    }

    #[test]
    fn clashes_name_both_groups() {
        assert!(
            key_clashes(["Shop", "Help", "Shop"]).is_empty(),
            "the same name twice is one group"
        );
        let clashes = key_clashes(["Shop", "shop!"]);
        let [clash] = clashes.as_slice() else {
            panic!("one clash: {clashes:?}")
        };
        assert!(
            clash.contains("\"Shop\" and \"shop!\"") && clash.contains("`shop`"),
            "{clash}"
        );
        assert!(
            !key_clashes(["Resources", "Resources 2"]).is_empty(),
            "keys, not slugs, must differ"
        );
        assert_eq!(
            key_clashes(["Shop", "shop!", "Help", "help?", "shop!"]).len(),
            2,
            "each clashing name once, every clash"
        );
    }
}
