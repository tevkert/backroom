use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub gift: bool,
    pub gift_message: String,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::gift_message)
            .visible_when(field(Order::gift).eq(true))
            .clear_when_hidden();
    }
}

fn main() {}
