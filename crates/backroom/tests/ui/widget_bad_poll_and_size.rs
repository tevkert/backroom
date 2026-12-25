use backroom::prelude::*;

/// Faster than 5 s.
#[backroom::widget(roles("admin"), poll = "2s")]
async fn too_fast(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// Not a duration.
#[backroom::widget(roles("admin"), poll = "often")]
async fn vague(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// No columns.
#[backroom::widget(roles("admin"), size(0, 2))]
async fn narrow(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// Too tall.
#[backroom::widget(roles("admin"), size(full, 13))]
async fn tall(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// `unscoped` takes nothing.
#[backroom::widget(roles("admin"), unscoped(everyone))]
async fn open(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A row cap is 1 to 500.
#[backroom::widget(roles("admin"), max_rows = 501)]
async fn huge(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new())
}

/// Nor zero.
#[backroom::widget(roles("admin"), max_rows = 0)]
async fn empty(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new())
}

fn main() {}
