//! Every key of `#[backroom::action]`, `#[backroom::widget]` and `#[input]`, written by hand. The
//! generated examples come from `backroom-macros/keywords.toml`; these don't, so a key dropped
//! from the table fails here even though its generated example goes with it.

use crate::docs_prelude::*;
use crate::macros_support::*;

#[backroom::action(
    mutating,
    roles("admin", "ops"),
    approval(by("admin"), ttl = "1h"),
    label = "Hold",
    confirm = "Hold these orders?",
    button = "Hold",
    show(row, bulk, detail),
    primary,
    can_run(still_open, Order::status),
    hide_when_refused,
    preview(plan_hold, Order::status),
    max_targets = 100,
    revision = 2,
    sheet,
    icon = "pause",
    options(region = region_choices, regions = region_choices),
    default_all(regions),
    elements(note = "geo-picker"),
    visible_when(note, When::input("mode").eq("full")),
    prefill = suggest_hold,
    on_refusal = skip_and_report,
    freshness = required,
    human_only
)]
pub async fn hold(_orders: Targets<Order>, _input: KeywordInput) -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::action(
    read_only,
    roles("admin"),
    can_run_if(is_open, Order::status),
    queued(queue = "slow", timeout = "15m")
)]
pub async fn recount(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::action(mutating, roles("admin"), show(detail), instant)]
pub async fn touch(_order: One<Order>) -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::action(destructive, roles("admin"), reveals, standalone(Order))]
pub async fn rotate_feed_key() -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::action(read_only, roles("admin"), standalone, uploads(file = ActionUpload::image()))]
pub async fn check_scan(_input: UploadInput) -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::action(mutating, roles("admin"))]
pub async fn annotate(
    _orders: Targets<Order>,
    #[input(label = "Note", help = "Shown to the customer.", long_text)] _note: String,
    #[input(element = "geo-picker")] _place: Option<String>,
    #[input(upload = ActionUpload::image())] _photo: Upload,
) -> backroom::Result<ActionResponse> {
    todo!()
}

#[backroom::widget(
    roles("admin", "ops"),
    unscoped,
    reads(Order::total_cents, Order::placed_on),
    ranges(Days(30), Days(90)),
    default_range(Days(90)),
    poll = "5m",
    size(2, 1),
    title = "Revenue",
    id = "fixed_revenue",
    filters("period"),
    cache_for = "5m",
    can_view = sees_revenue,
    element = "geo-track",
    localized
)]
pub async fn revenue(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<ValueCard> {
    todo!()
}

#[backroom::widget(roles("admin"), human_only, stats = 4)]
pub async fn pulse(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<StatsData> {
    todo!()
}

#[backroom::widget(roles("admin"), max_rows = 100)]
pub async fn recent(_ctx: &AdminContext, _q: WidgetQuery) -> backroom::Result<TableData> {
    todo!()
}

#[backroom::widget(record(Order::id), roles("admin"), reads(Order::total_cents))]
pub async fn order_total(
    _ctx: &AdminContext,
    _order: Picked<'_, Order>,
    _q: WidgetQuery,
) -> backroom::Result<ValueCard> {
    todo!()
}
