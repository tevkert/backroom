use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

/// A standalone action has no targets to skip.
#[backroom::action(mutating, roles("admin"), standalone(Article), on_refusal = skip_and_report)]
async fn alone() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Alone."))
}

/// One record: nothing to skip.
#[backroom::action(mutating, roles("admin"), on_refusal = skip_and_report)]
async fn one(article: One<Article>) -> backroom::Result<ActionResponse> {
    let _ = article;
    Ok(ActionResponse::message("One."))
}

/// A secret goes to a person only when every target passes.
#[backroom::action(mutating, roles("admin"), reveals, on_refusal = skip_and_report)]
async fn secret(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Secret."))
}

/// A word the attribute doesn't know.
#[backroom::action(mutating, roles("admin"), on_refusal = skip)]
async fn misspelt(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Misspelt."))
}

/// A standalone action has no targets to read first.
#[backroom::action(mutating, roles("admin"), standalone(Article), freshness = required)]
async fn fresh_alone() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Alone."))
}

/// `freshness` is `optional` or `required`.
#[backroom::action(mutating, roles("admin"), freshness = always)]
async fn always(articles: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = articles;
    Ok(ActionResponse::message("Always."))
}

fn main() {}
