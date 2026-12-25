use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

fn plan(_: &AdminContext, _: &Row, _: &Value) -> Value {
    Value::Null
}

/// A standalone action has no records to preview.
#[backroom::action(read_only, roles("admin"), standalone(Article), preview(plan, Article::title))]
async fn sync() -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
