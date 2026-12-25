use std::collections::BTreeMap;

use backroom::prelude::*;
use laravel::db::Json;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub attributes: Json<BTreeMap<String, String>>,
}

#[backroom::resource]
impl ModelResource for Article {
    fn fields(f: &mut Fields<Self>) {
        f.field(Article::attributes).max_items(3);
    }
}

fn main() {}
