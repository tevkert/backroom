use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

fn titled(_: &AdminContext, row: &Row) -> bool {
    row.get("title").is_some()
}

fn never(_: &AdminContext, _: &Row) -> Option<String> {
    None
}

/// A check and a predicate together: which one decides?
#[backroom::action(
    mutating,
    roles("admin"),
    can_run(never, Article::title),
    can_run_if(titled, Article::title)
)]
async fn both(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// A standalone action has no records for a predicate either.
#[backroom::action(read_only, roles("admin"), standalone(Article), can_run_if(titled, Article::title))]
async fn sync() -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
