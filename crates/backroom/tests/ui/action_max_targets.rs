use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// All matching runs in the background only.
#[backroom::action(mutating, roles("admin"), max_targets = 500)]
async fn archive(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Archived."))
}

/// At most 1,000.
#[backroom::action(mutating, roles("admin"), queued, max_targets = 5_000)]
async fn purge(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Purged."))
}

/// Only actions on records take a cap.
#[backroom::action(mutating, roles("admin"), queued, max_targets = 200)]
async fn feature(article: One<Article>) -> backroom::Result<ActionResponse> {
    let _ = article;
    Ok(ActionResponse::message("Featured."))
}

fn main() {}
