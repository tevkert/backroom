use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
    pub author_id: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        // On a nullable column the value is already an `Option`: name the key type.
        f.field(Article::author_id).default_with(|ctx| ctx.actor.user_key());
    }
}

fn main() {}
