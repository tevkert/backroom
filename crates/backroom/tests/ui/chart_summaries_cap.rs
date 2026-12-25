use backroom::data::ChartSummary;
use backroom::prelude::*;
use laravel::model::model;
use laravel::time::Timestamp;

#[model]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub opened_at: Timestamp,
}

fn main() {
    let five = (
        ChartSummary::total(),
        ChartSummary::avg(),
        ChartSummary::median(),
        ChartSummary::min(),
        ChartSummary::max(),
    );
    let _ = Metric::<Ticket>::trend("Tickets", Ticket::opened_at).summary(five);
    let _ = Metric::<Ticket>::trend("Tickets", Ticket::opened_at).summary(());
    let _ = ChartData::line().summarize([
        ChartSummary::total(),
        ChartSummary::avg(),
        ChartSummary::median(),
        ChartSummary::min(),
        ChartSummary::max(),
    ]);
}
