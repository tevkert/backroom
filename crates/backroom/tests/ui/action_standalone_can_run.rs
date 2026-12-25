use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

fn never(_: &AdminContext, _: &Row) -> Option<String> {
    None
}

/// A standalone action has no records to check.
#[backroom::action(read_only, roles("admin"), standalone(Article), can_run(never, Article::title))]
async fn sync() -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
