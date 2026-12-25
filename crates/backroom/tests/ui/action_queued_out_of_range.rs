use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A run's start window must outlast the first re-dispatch.
#[backroom::action(mutating, roles("admin"), queued(start_within = "2m"))]
async fn archive(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Archived."))
}

/// A body may run for 24 hours at most.
#[backroom::action(mutating, roles("admin"), queued(timeout = "2d"))]
async fn purge(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Purged."))
}

fn main() {}
