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

/// A widget of comments.
#[backroom::widget(record(Comment::body), roles("admin"))]
async fn chars(_: &AdminContext, comment: Picked<'_, Comment>, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(comment.get(Comment::body).unwrap_or_default().len() as u64))
}

#[backroom::resource]
impl ModelResource for Article {
    fn options(o: &mut Options<Self>) {
        o.widget(chars);
    }
}

fn main() {}
