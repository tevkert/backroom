use backroom::prelude::*;
use laravel::db::Json;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub tags: Json<Vec<String>>,
}

#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        f.field(Article::tags).max_entries(3);
    }
}

fn main() {}
