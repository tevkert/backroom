//! Page views: a big, append-only table (about 300,000 rows). `large_table()` keeps it cheap:
//! totals stop at 10,000, it sorts by the key, and it stays out of global search. Admins read and
//! export everything; the moderator agent reads paths and statuses, and its exports are bounded.

use backroom::prelude::*;

use crate::models::PageView;

#[backroom::resource]
impl ModelResource for PageView {
    fn options(o: &mut Options<Self>) {
        o.icon("activity").group("Shop").large_table();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(PageView::id);
        f.field(PageView::path);
        f.field(PageView::status).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["moderator"], Ops::READ)
    }

    // Hourly buckets on the panel's clock, distinct visitors, and text grouping.
    fn metrics() -> Metrics<Self> {
        metrics![
            Metric::trend("Views today", PageView::created_at)
                .hourly()
                .ranges([Range::Today, Range::Days(2)])
                .default_range(Range::Today)
                .bars(),
            Metric::count_distinct("Visitors", PageView::user_id)
                .over(PageView::created_at)
                .ranges([Range::Today, Range::Days(7), Range::Days(30)])
                .default_range(Range::Days(7)),
            Metric::partition("Top paths", PageView::path).top(8),
            // A nullable column: views without a referrer show as "Empty", the rest as "Other".
            Metric::trend("Referrers", PageView::created_at)
                .split_by(PageView::referrer)
                .top(5)
                .ranges([Range::Days(14), Range::Days(30)])
                .stacked_bars(),
        ]
    }
}
