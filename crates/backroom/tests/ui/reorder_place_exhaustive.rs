use backroom::Place;

/// A place is built as before, but a `match` on it needs a `_` arm.
fn describe(place: &Place) -> &'static str {
    match place {
        Place::After(_) => "after",
        Place::Before(_) => "before",
    }
}

fn main() {
    let _ = describe(&Place::After(None));
}
