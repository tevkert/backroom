use backroom::prelude::*;
use laravel::model::model;

#[model]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for Article {}

fn main() {}
