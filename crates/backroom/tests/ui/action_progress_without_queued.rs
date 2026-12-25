use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// `Progress` belongs to queued actions only.
#[backroom::action(mutating, roles("admin"))]
async fn archive(articles: Targets<Article>, progress: Progress) -> backroom::Result<ActionResponse> {
    let _ = (articles, progress);
    Ok(ActionResponse::message("Archived."))
}

fn main() {}
