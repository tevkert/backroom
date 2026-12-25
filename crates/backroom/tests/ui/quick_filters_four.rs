use backroom::prelude::*;
use laravel::model::model;

#[model]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub status: String,
    pub urgent: bool,
    pub points: i64,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn options(o: &mut Options<Self>) {
        o.quick_filters((Ticket::status, Ticket::urgent, Ticket::points, "hot"));
    }
}

fn main() {}
