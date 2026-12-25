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

fn page(_: &AdminContext, comment: Picked<'_, Comment>) -> Option<Link> {
    Some(Link::external(format!("https://example.com/{}", comment.get(Comment::id)?)))
}

#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        f.field(Article::title).link(page, Article::title);
    }
}

fn main() {}
