use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// One record can't fill a bulk bar.
#[backroom::action(read_only, roles("admin"), show(bulk))]
async fn one(_article: One<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
