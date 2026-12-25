use backroom::prelude::*;

/// A widget computes a period, so `All` isn't a range for it.
#[backroom::widget(roles("admin"), ranges(Days(7), All))]
async fn all_time(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// Zero days.
#[backroom::widget(roles("admin"), ranges(Days(0)))]
async fn no_days(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// More than a year.
#[backroom::widget(roles("admin"), ranges(Days(731)))]
async fn too_many_days(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A default outside the ranges.
#[backroom::widget(roles("admin"), ranges(Days(7)), default_range(Mtd))]
async fn default_elsewhere(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

fn main() {}
