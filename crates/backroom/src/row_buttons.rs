//! A list row's own buttons: up to three slots beside its `⋯` menu, and how they look.

/// One place among a list row's buttons. It names one item (a row action, a row record link,
/// `@edit` or `@view`), or alternatives of which each row shows the first that applies, such as an
/// action and its opposite: `["put_on_sale", "take_off_sale"]`. A place keeps its width on every
/// row, so the buttons line up; a row none of its items apply to leaves it empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSlot(Vec<String>);

impl RowSlot {
    /// Its items, in the order a row tries them.
    #[must_use]
    pub fn items(&self) -> &[String] {
        &self.0
    }
}

impl From<&str> for RowSlot {
    fn from(item: &str) -> Self {
        Self(vec![item.to_owned()])
    }
}

impl From<String> for RowSlot {
    fn from(item: String) -> Self {
        Self(vec![item])
    }
}

impl<const N: usize> From<[&str; N]> for RowSlot {
    fn from(items: [&str; N]) -> Self {
        Self(items.into_iter().map(str::to_owned).collect())
    }
}

impl<S: Into<String>> From<Vec<S>> for RowSlot {
    fn from(items: Vec<S>) -> Self {
        Self(items.into_iter().map(Into::into).collect())
    }
}

/// How a list row's buttons look (`Options::row_buttons(..)` then `.with_icons()` or
/// `.icons_only()`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RowButtonLook {
    /// Each button shows its label.
    #[default]
    Text,
    /// Each button shows its icon before its label.
    IconAndText,
    /// Each button shows its icon alone, its label as the tooltip and the accessible name. An item
    /// without an icon keeps its label.
    Icon,
}

/// What `Options::row_buttons` takes: a list of slots of one kind (`["publish", "@edit"]`), or a
/// tuple that mixes single items and alternatives (`(["put_on_sale", "take_off_sale"], "@edit")`).
pub trait IntoRowButtons {
    /// The slots, in order.
    fn into_row_slots(self) -> Vec<RowSlot>;
}

impl IntoRowButtons for () {
    fn into_row_slots(self) -> Vec<RowSlot> {
        Vec::new()
    }
}

impl<S: Into<RowSlot>, const N: usize> IntoRowButtons for [S; N] {
    fn into_row_slots(self) -> Vec<RowSlot> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<S: Into<RowSlot>> IntoRowButtons for Vec<S> {
    fn into_row_slots(self) -> Vec<RowSlot> {
        self.into_iter().map(Into::into).collect()
    }
}

impl<A: Into<RowSlot>> IntoRowButtons for (A,) {
    fn into_row_slots(self) -> Vec<RowSlot> {
        vec![self.0.into()]
    }
}

impl<A: Into<RowSlot>, B: Into<RowSlot>> IntoRowButtons for (A, B) {
    fn into_row_slots(self) -> Vec<RowSlot> {
        vec![self.0.into(), self.1.into()]
    }
}

impl<A: Into<RowSlot>, B: Into<RowSlot>, C: Into<RowSlot>> IntoRowButtons for (A, B, C) {
    fn into_row_slots(self) -> Vec<RowSlot> {
        vec![self.0.into(), self.1.into(), self.2.into()]
    }
}

/// The icons an action may name (`#[backroom::action(icon = "check")]`): the resource and link
/// icons, and a few for common actions.
pub const ACTION_ICONS: &[&str] = &[
    "activity",
    "archive",
    "bell",
    "book-open",
    "boxes",
    "check",
    "clock",
    "copy",
    "credit-card",
    "database",
    "download",
    "external-link",
    "eye",
    "file-text",
    "folder",
    "globe",
    "image",
    "link",
    "mail",
    "message-square",
    "package",
    "pencil",
    "percent",
    "refresh-cw",
    "send",
    "settings",
    "shield",
    "shopping-cart",
    "star",
    "tag",
    "trash",
    "user",
    "users",
    "x",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_and_a_tuple_give_the_same_single_slots() {
        let list = ["publish", "@edit"].into_row_slots();
        let tuple = ("publish", "@edit").into_row_slots();
        assert_eq!(list, tuple);
        assert_eq!(list[0].items(), ["publish"]);
    }

    #[test]
    fn a_tuple_mixes_alternatives_and_single_items() {
        let slots = (["put_on_sale", "take_off_sale"], "@edit").into_row_slots();
        assert_eq!(slots[0].items(), ["put_on_sale", "take_off_sale"]);
        assert_eq!(slots[1].items(), ["@edit"]);
    }

    #[test]
    fn every_nav_icon_is_an_action_icon() {
        for icon in crate::link::NAV_ICONS {
            assert!(ACTION_ICONS.contains(icon), "{icon}");
        }
    }

    /// The names in a TypeScript object literal `export const <name> ... = { .. }` (keys only).
    fn keys_of(source: &str, name: &str) -> Vec<String> {
        let start = source.find(&format!("export const {name}")).expect(name);
        let body = &source[start..];
        let open = body.find("= {").expect("an object") + 3;
        let close = body[open..].find("\n}").expect("its end") + open;
        body[open..close]
            .split(',')
            .filter_map(|entry| entry.split_once(':'))
            .map(|(key, _)| key.trim().trim_matches('\'').to_owned())
            .filter(|key| !key.starts_with("..."))
            .collect()
    }

    /// The panel draws every icon boot accepts, and boot accepts every icon the panel draws: a
    /// name only one side knows would pass boot and show nothing, or never pass it.
    #[test]
    fn the_panel_draws_the_icons_boot_accepts() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/lib");
        // A packaged crate ships without the SPA's sources.
        let (Ok(nav), Ok(icons)) = (
            std::fs::read_to_string(ui.join("nav.ts")),
            std::fs::read_to_string(ui.join("icons.ts")),
        ) else {
            return;
        };
        let resource = keys_of(&nav, "resourceIcons");
        let mut drawn: Vec<String> = resource.clone();
        drawn.extend(keys_of(&icons, "actionIcons"));
        drawn.sort();
        drawn.dedup();
        let mut nav_icons: Vec<String> = crate::link::NAV_ICONS.iter().map(|icon| (*icon).to_owned()).collect();
        nav_icons.sort();
        let mut resource = resource;
        resource.sort();
        assert_eq!(resource, nav_icons, "ui/src/lib/nav.ts resourceIcons vs NAV_ICONS");
        let mut accepted: Vec<String> = ACTION_ICONS.iter().map(|icon| (*icon).to_owned()).collect();
        accepted.sort();
        assert_eq!(drawn, accepted, "ui/src/lib/icons.ts actionIcons vs ACTION_ICONS");
    }
}
