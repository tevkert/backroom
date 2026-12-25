use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A record widget isn't on a board: no board filters.
#[backroom::widget(record(Article::title), roles("admin"), filters("period"))]
async fn filtered(_: &AdminContext, _: Picked<'_, Article>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

/// Nor a cache.
#[backroom::widget(record(Article::title), roles("admin"), cache_for = "1m")]
async fn cached(_: &AdminContext, _: Picked<'_, Article>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

/// Nor a stats card; and a stats card takes no size.
#[backroom::widget(roles("admin"), stats = 2, size(2, 1))]
async fn sized(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new())
}

/// A capacity is 1 to 8.
#[backroom::widget(roles("admin"), stats = 9)]
async fn huge(_: &AdminContext, _: WidgetQuery) -> backroom::Result<StatsData> {
    Ok(StatsData::new())
}

/// A cache is 5 s to 24 h.
#[backroom::widget(roles("admin"), cache_for = "2d")]
async fn forever(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

fn main() {}
