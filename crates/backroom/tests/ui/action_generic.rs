use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Note<T> {
    /// The note.
    pub text: T,
}

/// A standalone action names its model, so it can't be generic.
#[backroom::action(mutating, roles("admin"), standalone(Article))]
async fn sweep<M: Send + Sync + 'static>() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Swept."))
}

/// A page's own action has no model at all.
#[backroom::action(mutating, roles("admin"), standalone)]
async fn rebuild<T: Send + Sync + 'static>() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rebuilt."))
}

/// No lifetime parameters.
#[backroom::action(mutating, roles("admin"))]
async fn tidy<'a, M: laravel::model::Model>(targets: Targets<M>) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("Tidied."))
}

/// No const parameters.
#[backroom::action(mutating, roles("admin"))]
async fn trim<M: laravel::model::Model, const N: usize>(targets: Targets<M>) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("Trimmed."))
}

/// The input's schema is published once per action.
#[backroom::action(mutating, roles("admin"))]
async fn annotate<M: laravel::model::Model>(targets: Targets<M>, note: Note<M>) -> backroom::Result<ActionResponse> {
    let _ = (targets, note);
    Ok(ActionResponse::message("Annotated."))
}

fn main() {}
