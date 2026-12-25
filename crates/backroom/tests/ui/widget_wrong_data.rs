use backroom::prelude::*;

/// Returns text instead of a card.
#[backroom::widget(roles("admin"))]
async fn text(_: &AdminContext, _: WidgetQuery) -> backroom::Result<String> {
    Ok("12 €".to_owned())
}

fn main() {}
