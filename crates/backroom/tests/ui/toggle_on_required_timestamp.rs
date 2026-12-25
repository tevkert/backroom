use backroom::prelude::*;
use laravel::model::model;
use laravel::time::Timestamp;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub published_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        f.field(Article::published_at).toggle();
    }
}

fn main() {}
