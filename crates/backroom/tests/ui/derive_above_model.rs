use backroom::Admin;
use laravel::model::model;

#[derive(Admin)]
#[model]
pub struct Article {
    pub id: i64,
    pub title: String,
}

fn main() {}
