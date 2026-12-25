use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A revision is a whole number, not a string.
#[backroom::action(mutating, roles("admin"), revision = "2")]
async fn archive(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Archived."))
}

/// Not a negative one.
#[backroom::action(mutating, roles("admin"), revision = -1)]
async fn purge(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Purged."))
}

/// Revisions start at 1.
#[backroom::action(mutating, roles("admin"), revision = 0)]
async fn reset(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Reset."))
}

/// And only once.
#[backroom::action(mutating, roles("admin"), revision = 2, revision = 3)]
async fn feature(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Featured."))
}

fn main() {}
