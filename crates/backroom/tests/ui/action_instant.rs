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

async fn suggest(_: &AdminContext, _: Picked<'_, Article>) -> backroom::Result<Prefill> {
    Ok(Prefill::new())
}

/// One click can't delete.
#[backroom::action(destructive, roles("admin"), instant)]
async fn purge(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// One click skips the question it asks.
#[backroom::action(mutating, roles("admin"), instant, confirm = "Sure?")]
async fn archive(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// One click skips the preview it shows.
#[backroom::action(mutating, roles("admin"), instant, preview(plan, Article::title))]
async fn retitle(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// One click hands a secret to nobody.
#[backroom::action(mutating, roles("admin"), instant, reveals)]
async fn rotate(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// One click has no form to prefill.
#[backroom::action(mutating, roles("admin"), instant, prefill = suggest)]
async fn touch(_articles: Targets<Article>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
