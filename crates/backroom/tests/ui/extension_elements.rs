use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct Move {
    pub location: String,
}

/// A widget's tag needs a `-`.
#[backroom::widget(roles("admin"), element = "picker")]
pub async fn no_dash(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// A reserved name.
#[backroom::widget(roles("admin"), element = "font-face")]
pub async fn reserved(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// An element is a string literal.
#[backroom::widget(roles("admin"), element = geo_picker)]
pub async fn not_a_string(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(1))
}

/// Uppercase in `elements(..)`.
#[backroom::action(mutating, roles("admin"), elements(location = "Geo-Picker"))]
async fn uppercase(targets: Targets<Article>, input: Move) -> backroom::Result<ActionResponse> {
    let _ = (targets, input);
    Ok(ActionResponse::message("Moved."))
}

/// Uppercase in `#[input(element = ..)]`.
#[backroom::action(mutating, roles("admin"))]
async fn sugar(targets: Targets<Article>, #[input(element = "geo_picker")] location: String) -> backroom::Result<ActionResponse> {
    let _ = (targets, location);
    Ok(ActionResponse::message("Moved."))
}

/// An input named twice in `elements(..)`.
#[backroom::action(mutating, roles("admin"), elements(location = "geo-picker", location = "geo-map"))]
async fn twice(targets: Targets<Article>, input: Move) -> backroom::Result<ActionResponse> {
    let _ = (targets, input);
    Ok(ActionResponse::message("Moved."))
}

/// An input named in `elements(..)` and in `#[input(element = ..)]`.
#[backroom::action(mutating, roles("admin"), elements(location = "geo-picker"))]
async fn both(targets: Targets<Article>, #[input(element = "geo-map")] location: String) -> backroom::Result<ActionResponse> {
    let _ = (targets, location);
    Ok(ActionResponse::message("Moved."))
}

/// `elements(..)` on an action without input.
#[backroom::action(mutating, roles("admin"), elements(location = "geo-picker"))]
async fn no_input(targets: Targets<Article>) -> backroom::Result<ActionResponse> {
    let _ = targets;
    Ok(ActionResponse::message("Moved."))
}

/// `elements(..)` names an `#[input]` parameter that isn't there.
#[backroom::action(mutating, roles("admin"), elements(place = "geo-picker"))]
async fn unknown(targets: Targets<Article>, #[input] location: String) -> backroom::Result<ActionResponse> {
    let _ = (targets, location);
    Ok(ActionResponse::message("Moved."))
}

fn main() {}
