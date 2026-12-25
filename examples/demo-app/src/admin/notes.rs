//! Notes on orders and products. A note's subject is polymorphic: `subject_type` says
//! `order` or `product`, and `subject_id` holds the key as text (a UUID or an integer). Each
//! order's and product's page lists its notes in a tab.

use backroom::prelude::*;

use crate::models::Note;

#[backroom::resource]
impl ModelResource for Note {
    fn options(o: &mut Options<Self>) {
        o.icon("sticky-note")
            .group("Shop")
            .title(Note::body)
            // What the note is about shows beside it in search, so a hit on "product" says why.
            .subtitle(Note::subject_type)
            .default_sort(Note::created_at, Direction::Desc)
            .navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Note::subject_type)
            .label("About")
            .rules(rules![one_of(["order", "product"])]);
        f.field(Note::subject_id).label("Record");
        f.field(Note::body).label("Note").text().rules(rules![max_length(500)]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ | Ops::CREATE)
    }
}
