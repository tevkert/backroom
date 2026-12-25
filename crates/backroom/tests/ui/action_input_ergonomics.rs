use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

async fn levels(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new(1_i64, "Low")])
}

async fn suggest(_: &AdminContext, _: Picked<'_, Article>) -> backroom::Result<Prefill> {
    Ok(Prefill::new())
}

/// `options(..)` names one of the `#[input]` parameters.
#[backroom::action(mutating, roles("admin"), options(levle = levels))]
async fn misnamed(targets: Targets<Article>, #[input] level: i64) -> backroom::Result<ActionResponse> {
    let _ = (targets, level);
    Ok(ActionResponse::message("Misnamed."))
}

/// `long_text` goes on a string.
#[backroom::action(mutating, roles("admin"))]
async fn long_number(targets: Targets<Article>, #[input(long_text)] count: i64) -> backroom::Result<ActionResponse> {
    let _ = (targets, count);
    Ok(ActionResponse::message("Long."))
}

/// A standalone action has no record to prefill from.
#[backroom::action(mutating, roles("admin"), standalone(Article), prefill = suggest)]
async fn standalone_prefill(#[input] note: String) -> backroom::Result<ActionResponse> {
    let _ = note;
    Ok(ActionResponse::message("Standalone."))
}

fn main() {}
