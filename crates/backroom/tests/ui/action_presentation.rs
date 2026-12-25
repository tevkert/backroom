use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A primary action that never shows on a record page.
#[backroom::action(read_only, roles("admin"), show(row), primary)]
async fn row_only(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
