use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[model]
#[derive(Admin)]
pub struct Comment {
    pub id: i64,
    pub body: String,
}
/// Reads a comment column on an article.
#[backroom::widget(record(Comment::body), roles("admin"))]
async fn chars(_: &AdminContext, _: Picked<'_, Article>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(0))
}

#[backroom::resource]
impl ModelResource for Article {
    fn options(o: &mut Options<Self>) {
        o.widget(chars);
    }
}

fn main() {}
