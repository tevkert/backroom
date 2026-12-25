use backroom::prelude::*;

/// Nobody named who may see it.
#[backroom::widget(unscoped)]
async fn nameless(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

fn main() {}
