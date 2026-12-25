use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
    pub paid: bool,
}

#[backroom::resource]
impl ModelResource for Article {
    fn options(o: &mut Options<Self>) {
        // A column name as a string, and a one-column "tuple" without its comma, are not columns.
        o.search((Article::title, "body"));
    }

    fn fields(f: &mut Fields<Self>) {
        // A computed field returns a value backroom can show.
        f.computed("tags", (Article::title,), |(title,): (String,)| vec![title]);
        // A label picked from literals is fine.
        f.computed("state", (Article::paid,), |(paid,): (bool,)| if paid { "Paid" } else { "Open" });
    }
}

/// An `#[input]` without a JSON Schema.
#[backroom::action(mutating, roles("admin"))]
async fn reprice(targets: Targets<Article>, #[input] price: laravel::numeric::Decimal) -> backroom::Result<ActionResponse> {
    let _ = (targets, price);
    Ok(ActionResponse::message("Repriced."))
}

/// A plain function where a widget goes.
async fn not_a_widget(_: &AdminContext, _: WidgetQuery) -> backroom::Result<ValueCard> {
    unimplemented!()
}

/// A marker type that isn't a resource (a model resource is found by `.discover(..)`).
struct Orders;

fn main() {
    let _ = BackroomPanel::new("Ops").resource(Orders);
    let _ = BackroomPanel::new("Ops").widget(not_a_widget);
}
