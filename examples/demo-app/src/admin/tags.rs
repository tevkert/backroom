//! Tags: labels on articles. Admins manage them; moderators (people and the moderator agent)
//! read them, so the tags field, its `has` filter and the "Has a featured tag" toggle work for them.

use backroom::prelude::*;

use crate::models::Tag;

#[backroom::resource]
impl ModelResource for Tag {
    fn options(o: &mut Options<Self>) {
        o.icon("tag").group("Content").title(Tag::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Tag::id);
        f.field(Tag::name).rules(rules![unique, max_length(40)]);
        // Admins switch a tag's Featured flag right in the list.
        f.field(Tag::featured)
            .help("Featured tags are the ones the shop page shows.")
            .editable_on_index();
        f.field(Tag::color).color();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["moderator"], Ops::READ)
    }
}
