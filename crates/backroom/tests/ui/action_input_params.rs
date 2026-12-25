use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Note {
    /// The note.
    pub text: String,
}

/// An input struct or `#[input]` parameters, not both.
#[backroom::action(mutating, roles("admin"))]
async fn mixed(targets: Targets<Article>, input: Note, #[input] urgent: bool) -> backroom::Result<ActionResponse> {
    let _ = (targets, input, urgent);
    Ok(ActionResponse::message("Mixed."))
}

/// Two `#[input]` parameters can't share a name.
#[backroom::action(mutating, roles("admin"))]
async fn twice(targets: Targets<Article>, #[input] note: String, #[input] note: String) -> backroom::Result<ActionResponse> {
    let _ = (targets, note);
    Ok(ActionResponse::message("Twice."))
}

/// `#[input]` marks inputs only.
#[backroom::action(mutating, roles("admin"))]
async fn marked(#[input] targets: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("Marked."))
}

/// `#[input]` takes `label` and `help` only.
#[backroom::action(mutating, roles("admin"))]
async fn titled(targets: Targets<Article>, #[input(title = "Note")] note: String) -> backroom::Result<ActionResponse> {
    let _ = (targets, note);
    Ok(ActionResponse::message("Titled."))
}

fn main() {}
