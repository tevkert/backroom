use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[model]
#[derive(Admin)]
pub struct Comment {
    pub id: i64,
    pub body: String,
}

/// Hides comments.
#[backroom::action(mutating, roles("admin"))]
async fn hide(_comments: Targets<Comment>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::resource]
impl ModelResource for Article {
    fn actions() -> Actions<Self> {
        actions![hide]
    }
}

fn main() {}
