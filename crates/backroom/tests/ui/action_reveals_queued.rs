use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
}

/// A secret goes to the person running the action, at once: never to a queued run.
#[backroom::action(mutating, roles("admin"), reveals, queued)]
async fn rotate_key(supplier: One<Supplier>) -> backroom::Result<ActionResponse> {
    let _ = supplier;
    Ok(ActionResponse::message("Key rotated."))
}

fn main() {}
