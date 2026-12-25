use backroom::prelude::*;

/// A role list that denies everyone.
#[backroom::widget(roles())]
async fn nobody(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

fn main() {}
