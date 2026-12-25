use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct Import {
    pub archive: Upload,
}

/// An input declares its upload once, in `uploads(..)` or in `#[input(upload = ..)]`.
#[backroom::action(mutating, roles("admin"), uploads(scan = ActionUpload::new(Accept::PDF)))]
async fn twice(
    targets: Targets<Article>,
    #[input(upload = ActionUpload::new(Accept::PDF))] scan: Upload,
) -> backroom::Result<ActionResponse> {
    let _ = (targets, scan);
    Ok(ActionResponse::message("Twice."))
}

/// `uploads(..)` names properties of an input, and this action has none.
#[backroom::action(mutating, roles("admin"), uploads(archive = ActionUpload::new(Accept::ZIP)))]
async fn no_input(targets: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("No input."))
}

/// A secret goes to a person at once; an upload input is never part of such an action.
#[backroom::action(mutating, roles("admin"), reveals, uploads(archive = ActionUpload::new(Accept::ZIP)))]
async fn reveals_upload(targets: Targets<Article>, input: Import) -> backroom::Result<ActionResponse> {
    let _ = (targets, input);
    Ok(ActionResponse::message("Revealed."))
}

/// `#[input(upload = ..)]` on a `reveals` action.
#[backroom::action(mutating, roles("admin"), reveals)]
async fn reveals_sugar(
    targets: Targets<Article>,
    #[input(upload = ActionUpload::new(Accept::ZIP))] archive: Upload,
) -> backroom::Result<ActionResponse> {
    let _ = (targets, archive);
    Ok(ActionResponse::message("Revealed."))
}

/// `uploads(..)` names an `#[input]` parameter that isn't there.
#[backroom::action(mutating, roles("admin"), uploads(scans = ActionUpload::new(Accept::PDF)))]
async fn unknown(targets: Targets<Article>, #[input] scan: Upload) -> backroom::Result<ActionResponse> {
    let _ = (targets, scan);
    Ok(ActionResponse::message("Unknown."))
}

/// `upload` goes only on an input parameter.
#[backroom::action(mutating, roles("admin"))]
async fn on_targets(
    #[input(upload = ActionUpload::new(Accept::PDF))] targets: Targets<Article>,
) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("On targets."))
}

fn main() {}
