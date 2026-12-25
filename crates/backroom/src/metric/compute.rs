//! Computing a metric: its period and buckets, aggregation, trends, partitions and comparisons.

use super::*;

/// The period a metric reads: its range resolved against one `today`, or the period of
/// the board's dates filter it binds. Resolved once in the gate and passed into the computation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Window {
    /// The range shown (`None` when bound to a dates filter).
    pub(crate) range: Option<Range>,
    /// `[start, end)` of the current period (`None` for `All`).
    pub(crate) current: Option<(Date, Date)>,
    /// `[start, end)` of the period compared with.
    pub(crate) previous: Option<(Date, Date)>,
    /// What the comparison reads as.
    pub(crate) compare_label: String,
    /// Bound to a dates filter's value: the board's period, not a range.
    pub(crate) bound: bool,
    /// The day the window was resolved on; a metric's relative dates resolve on it too, so its
    /// cache key (which holds this day) determines them.
    pub(crate) today: Date,
    /// The moment the window was resolved: which hours of an hourly trend have ended. Read once
    /// with `today`, never again during the computation.
    pub(crate) now: jiff::Timestamp,
}

impl Window {
    /// `range` for `today`.
    pub(crate) fn of(range: Range, today: Date) -> Self {
        Self {
            range: Some(range),
            current: range.current(today),
            previous: range.previous(today),
            compare_label: range.compare_label(),
            bound: false,
            today,
            now: crate::clock::timestamp(),
        }
    }

    /// A dates filter's `[start, end)`, compared with the equal-length interval just before it.
    pub(crate) fn bound(period: (Date, Date), today: Date) -> Self {
        let days = u16::try_from(crate::board_filter::days(period)).unwrap_or(MAX_DAYS);
        Self {
            range: None,
            current: Some(period),
            previous: crate::board_filter::previous(period),
            compare_label: Range::Days(days).compare_label(),
            bound: true,
            today,
            now: crate::clock::timestamp(),
        }
    }

    /// A bound metric whose filter is cleared: its own default range, still offering no ranges.
    pub(crate) fn cleared(range: Range, today: Date) -> Self {
        Self {
            bound: true,
            ..Self::of(range, today)
        }
    }

    /// The UTC hour (hours since the epoch) `def`'s figures depend on: an hourly trend's header
    /// figures leave out the running hour, so they change on the hour, not only at midnight.
    pub(crate) fn summary_hour(&self, def: &MetricDef) -> Option<i64> {
        (def.kind == MetricKind::Trend
            && def.bucket == Bucketing::Hourly
            && !def.summaries.is_empty()
            && !def.include_partial)
            .then(|| self.now.as_second().div_euclid(3600))
    }
}

/// Today on the panel's clock.
pub(crate) fn today(rt: &PanelRuntime) -> Date {
    today_in(rt.timezone())
}

/// Today in `tz`.
pub(crate) fn today_in(tz: &jiff::tz::TimeZone) -> Date {
    let now = crate::clock::now();
    #[cfg(feature = "testing")]
    let now = now.checked_add(crate::testing::today_step()).unwrap_or(now);
    now.with_time_zone(tz.clone()).date()
}

/// The bound of `day` as `column`'s type expects it, on the panel's clock `tz`: a
/// date as is; a civil date-time (panel-local wall time) at midnight; an instant at the UTC
/// moment `day` starts in `tz`.
pub(crate) fn bound(res: &dyn ErasedResource, column: &str, day: Date, tz: &jiff::tz::TimeZone) -> String {
    bound_for(res.field(column).map(|field| &field.kind), day, tz)
}

/// [`bound`] for a column of `kind`.
pub(crate) fn bound_for(kind: Option<&FieldType>, day: Date, tz: &jiff::tz::TimeZone) -> String {
    match kind {
        Some(FieldType::Date) => day.to_string(),
        Some(FieldType::DateTime) => format!("{day}T00:00:00"),
        _ => day_start(day, tz).to_string(),
    }
}

/// The instant `day` starts in `tz` (a midnight lost in a gap resolves to the first
/// moment after it, as jiff's compatible disambiguation does).
pub(crate) fn day_start(day: Date, tz: &jiff::tz::TimeZone) -> jiff::Timestamp {
    let midnight = day.at(0, 0, 0, 0);
    tz.to_timestamp(midnight)
        .or_else(|_| jiff::tz::TimeZone::UTC.to_timestamp(midnight))
        .unwrap_or_default()
}

/// `over` within `[start, end)` on the clock `tz`.
pub(crate) fn period_filter(
    res: &dyn ErasedResource,
    over: &str,
    (start, end): (Date, Date),
    tz: &jiff::tz::TimeZone,
) -> FilterExpr {
    FilterExpr::And(vec![
        FilterExpr::Gte {
            col: over.to_owned(),
            val: FilterValue::Str(bound(res, over, start, tz)),
        },
        FilterExpr::Lt {
            col: over.to_owned(),
            val: FilterValue::Str(bound(res, over, end, tz)),
        },
    ])
}

/// The rows of `def` within `period` (or all of them), inside `scope`.
fn rows(
    res: &dyn ErasedResource,
    def: &MetricDef,
    scope: Option<FilterExpr>,
    period: Option<(Date, Date)>,
    tz: &jiff::tz::TimeZone,
) -> Option<FilterExpr> {
    let filter = FilterExpr::and_opt(scope, def.filter.clone());
    match (&def.over, period) {
        (Some(over), Some(period)) => FilterExpr::and_opt(filter, Some(period_filter(res, over, period, tz))),
        _ => filter,
    }
}

/// `op` over `column` (or a count) for the rows `filter` matches, within a list's rows when `list`
/// is set.
pub(crate) async fn value_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: Option<&str>,
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<Option<Num>> {
    match (column, op) {
        (None, _) | (_, AggregateOp::Count) => Ok(Some(Num::from(count_in(res, ctx, filter, list).await?))),
        (Some(column), op) => {
            let (value, rows) = aggregate_rows_in(res, ctx, op, column.to_owned(), filter, list).await?;
            let value = value.unwrap_or(Value::Null);
            // SQL sums both no rows and rows without values to `NULL`: only the first is 0. A
            // store that doesn't say how many rows matched gets 0 for both.
            if value.is_null() && op == AggregateOp::Sum && rows.is_none_or(|rows| rows == 0) {
                return Ok(Some(empty_sum(res, column)));
            }
            if value.is_null() {
                return Ok(None);
            }
            Num::from_json(&value)
                .map(Some)
                .ok_or_else(|| data::item_bug(format!("the store returned `{value}` for a number")))
        }
    }
}

/// Refuses a clause still holding a relative day before it reaches the store: every metric
/// resolves its filter on entry ([`compute_in`]) and every widget query its clause, so one here is
/// a kernel bug.
fn guard(filter: Option<&FilterExpr>, list: Option<&ListMembership>) -> BackroomResult<()> {
    crate::security::relative::refuse_unresolved(filter)?;
    crate::security::relative::refuse_unresolved(list.and_then(|list| list.filter.as_ref()))
}

/// The rows `filter` matches, counted within a list's rows when `list` is set.
pub(crate) async fn count_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<u64> {
    guard(filter.as_ref(), list)?;
    match list {
        None => res.store().count(ctx, filter).await,
        Some(list) => enforce::count_members(res, ctx, &list.narrowed(filter))
            .await
            .map_err(|error| in_list(res, error)),
    }
}

/// `aggregate_with_rows`, or `aggregate_matching` within a list's rows.
async fn aggregate_rows_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: String,
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<AggregateRows> {
    guard(filter.as_ref(), list)?;
    match list {
        None => res.store().aggregate_with_rows(ctx, op, column, filter).await,
        Some(list) => res
            .store()
            .aggregate_matching(ctx, op, column, &list.narrowed(filter))
            .await
            .map_err(|error| in_list(res, error)),
    }
}

/// A store that can't read within a list is the item's bug (it was synced to a list
/// its store can't narrow), not an unsupported request.
fn in_list(res: &dyn ErasedResource, error: BackroomError) -> BackroomError {
    match error {
        BackroomError::Unsupported(what) => data::item_bug(format!(
            "the store of `{}` can't read within its list (`{what}`)",
            res.slug()
        )),
        other => other,
    }
}

/// A sum over no rows: `0` (`"0"` for a decimal column, which sums as a string).
fn empty_sum(res: &dyn ErasedResource, column: &str) -> Num {
    if res.field(column).is_some_and(|field| field.kind == FieldType::Decimal) {
        Num::Decimal("0".to_owned())
    } else {
        Num::Int(0)
    }
}

/// How `def`'s values read: `.format(..)`, else the column's currency display, else by operation.
fn format_of(res: &dyn ErasedResource, def: &MetricDef) -> Format {
    if let Some(format) = &def.format {
        return format.clone();
    }
    let display = def
        .column
        .as_deref()
        .and_then(|column| res.field(column))
        .and_then(|field| field.display.clone());
    match (display, def.op) {
        // A distinct count counts values, whatever their column shows.
        (Some(Display::Currency { code, minor_units }), op)
            if !matches!(op, AggregateOp::Count | AggregateOp::CountDistinct) =>
        {
            Format::Currency { code, minor_units }
        }
        (_, AggregateOp::Count | AggregateOp::CountDistinct) => Format::count(),
        _ => Format::number(),
    }
}

fn is_decimal_column(res: &dyn ErasedResource, column: Option<&str>) -> bool {
    column
        .and_then(|column| res.field(column))
        .is_some_and(|field| field.kind == FieldType::Decimal)
}

/// Per-bucket values of `op` over `[period)` for the rows `filter` matches (the period is applied
/// here), and the total; within a list's rows when `list` is set.
#[expect(clippy::too_many_arguments, reason = "the store's bucket query, spelled out")]
pub(crate) async fn buckets_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: Option<&str>,
    over: &str,
    bucket: Bucketing,
    period: (Date, Date),
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<data::Buckets> {
    guard(filter.as_ref(), list)?;
    let filter = FilterExpr::and_opt(filter, Some(period_filter(res, over, period, ctx.timezone())));
    // Hours, distinct counts and any panel off UTC take one zoned query per window.
    if bucket == Bucketing::Hourly || op == AggregateOp::CountDistinct || ctx.timezone_name() != "UTC" {
        return zoned_buckets(res, ctx, op, column, over, bucket, period, filter, list).await;
    }
    let (column, over) = (column.map(str::to_owned), over.to_owned());
    let days = match list {
        None => res.store().buckets(ctx, op, column.clone(), over, filter).await?,
        Some(list) => res
            .store()
            .buckets_matching(ctx, op, column.clone(), over, filter, list)
            .await
            .map_err(|error| in_list(res, error))?,
    };
    let column = column.as_deref();
    let (points, total) = roll_up(op, is_decimal_column(res, column), bucket, period, &days)?;
    Ok(data::Buckets {
        bucket,
        days: points.iter().map(|(day, _)| day.to_string()).collect(),
        values: points.into_iter().map(|(_, value)| value).collect(),
        total,
    })
}

/// The most days an hourly window spans.
pub(crate) const MAX_HOURLY_DAYS: i32 = 31;

/// Whether `range` never spans more than [`MAX_HOURLY_DAYS`].
pub(super) const fn fits_hours(range: Range) -> bool {
    match range {
        Range::Today | Range::Mtd => true,
        Range::Days(days) => days as i32 <= MAX_HOURLY_DAYS,
        _ => false,
    }
}

/// The offset segments of `tz` over `[start, end)`: the window's start with its offset,
/// then each transition inside the window (offsets in whole seconds).
pub(crate) fn shifts(
    tz: &jiff::tz::TimeZone,
    start: jiff::Timestamp,
    end: jiff::Timestamp,
) -> Vec<(jiff::Timestamp, i32)> {
    let mut segments = vec![(start, tz.to_offset(start).seconds())];
    for transition in tz.following(start) {
        let at = transition.timestamp();
        if at >= end {
            break;
        }
        let offset = transition.offset().seconds();
        if segments.last().is_some_and(|(_, previous)| *previous == offset) {
            continue;
        }
        segments.push((at, offset));
    }
    segments
}

/// The UTC hour `at` falls in.
fn hour_of(at: jiff::Timestamp) -> jiff::Timestamp {
    let seconds = at.as_second();
    jiff::Timestamp::from_second(seconds - seconds.rem_euclid(3600)).unwrap_or(at)
}

/// A UTC hour's key, `YYYY-MM-DDTHH:00:00Z`.
pub(crate) fn hour_key(at: jiff::Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:00:00Z").to_string()
}

/// `buckets_of` as one [`ResourceStore::buckets_at`] query per window, then every
/// bucket of the window filled (zero for counts and sums, `None` for empty averages).
#[expect(clippy::too_many_arguments, reason = "the store's bucket query, spelled out")]
async fn zoned_buckets(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: Option<&str>,
    over: &str,
    bucket: Bucketing,
    period: (Date, Date),
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<data::Buckets> {
    let (keys, found) = zoned_rows(res, ctx, op, column, over, bucket, period, filter.clone(), None, list).await?;
    let (values, sum, count) = fill(op, is_decimal_column(res, column), &keys, found.iter())?;
    // A distinct count over the window is its own query: distinct values don't add up.
    let total = if op == AggregateOp::CountDistinct {
        value_in(res, ctx, op, column, filter, list).await?
    } else {
        finish(op, sum, count)
    };
    Ok(data::Buckets {
        bucket,
        days: keys,
        values,
        total,
    })
}

/// The zoned query's bucket keys over the window, in order, and the rows the store found
/// (`filter` already holds the period).
#[expect(clippy::too_many_arguments, reason = "the store's bucket query, spelled out")]
async fn zoned_rows(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: Option<&str>,
    over: &str,
    bucket: Bucketing,
    (start, end): (Date, Date),
    filter: Option<FilterExpr>,
    split: Option<crate::resource::SplitSpec>,
    list: Option<&ListMembership>,
) -> BackroomResult<(Vec<String>, Vec<crate::resource::KeyedBucket>)> {
    let tz = ctx.timezone();
    if bucket == Bucketing::Hourly && crate::board_filter::days((start, end)) > MAX_HOURLY_DAYS {
        return Err(BackroomError::invalid(crate::i18n::msg!(
            "metric.hourly_span",
            max = MAX_HOURLY_DAYS
        )));
    }
    let (from, to) = (day_start(start, tz), day_start(end, tz));
    let instant = res.field(over).is_some_and(|field| field.kind == FieldType::Timestamp);
    if bucket == Bucketing::Hourly && !instant {
        return Err(BackroomError::invalid(crate::i18n::msg!(
            "metric.hourly_not_timestamp",
            column = over
        )));
    }
    let unit = match bucket {
        Bucketing::Hourly => crate::resource::BucketUnit::Hour,
        Bucketing::Weekly => crate::resource::BucketUnit::Week,
        Bucketing::Monthly => crate::resource::BucketUnit::Month,
        _ => crate::resource::BucketUnit::Day,
    };
    let spec = crate::resource::BucketSpec {
        op,
        column: column.map(str::to_owned),
        over: over.to_owned(),
        unit,
        shifts: if instant { shifts(tz, from, to) } else { vec![(from, 0)] },
        filter,
        split,
        membership: list.cloned(),
    };
    guard(spec.filter.as_ref(), list)?;
    let found = res
        .store()
        .buckets_at(ctx, spec)
        .await
        .map_err(|error| if list.is_some() { in_list(res, error) } else { error })?;
    // Every key of the window, in order.
    let mut keys = Vec::new();
    if bucket == Bucketing::Hourly {
        let mut at = hour_of(from);
        while at < to {
            keys.push(hour_key(at));
            let Ok(next) = at.checked_add(jiff::SignedDuration::from_hours(1)) else {
                break;
            };
            at = next;
        }
    } else {
        let mut day = start;
        while day < end {
            let key = bucket_of(bucket, day).to_string();
            if keys.last() != Some(&key) {
                keys.push(key);
            }
            let Ok(next) = day.tomorrow() else { break };
            day = next;
        }
    }
    Ok((keys, found))
}

/// One value per key of `keys` from the rows `found` (zero for counts and sums, `None` for an
/// empty average), with the exact sum and count over them all.
fn fill<'a>(
    op: AggregateOp,
    decimal: bool,
    keys: &[String],
    found: impl Iterator<Item = &'a crate::resource::KeyedBucket>,
) -> BackroomResult<(Vec<Option<Num>>, Sum, u64)> {
    let by_key: BTreeMap<&str, &crate::resource::KeyedBucket> =
        found.map(|bucket| (bucket.bucket.as_str(), bucket)).collect();
    let zero = Sum {
        decimal,
        ..Sum::default()
    };
    let mut total = (zero, 0_u64);
    let mut values = Vec::with_capacity(keys.len());
    for key in keys {
        let mut sum = zero;
        let mut count = 0;
        if let Some(found) = by_key.get(key.as_str()) {
            sum.add(&found.value)?;
            count = found.count;
        }
        total.0.add(&serde_json::to_value(sum.num()).unwrap_or(Value::Null))?;
        total.1 += count;
        values.push(finish(op, sum, count));
    }
    Ok((values, total.0, total.1))
}

/// `def` over `range`, inside `scope` (the caller's `Op::List` scope, from [`visible_scoped`]).
pub(crate) async fn compute(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
) -> BackroomResult<WidgetData> {
    compute_in(res, ctx, def, window, scope, None).await
}

/// [`compute`], within a list's rows when `list` is set (a synced metric on the list's
/// strip; its scope is then the membership's).
pub(crate) async fn compute_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<WidgetData> {
    // A relative day in the metric's filter resolves once, on the window's day (which the item's
    // cache key holds), before any path below reads the filter.
    let resolved;
    let def = if def.filter.as_ref().is_some_and(FilterExpr::has_relative) {
        resolved = MetricDef {
            filter: crate::security::relative::resolve_opt(res, def.filter.clone(), window.today, ctx.timezone()),
            ..def.clone()
        };
        &resolved
    } else {
        def
    };
    let format = format_of(res, def);
    let data = match def.kind {
        MetricKind::Value => {
            let current_period = window.current;
            let filter = rows(res, def, scope.clone(), current_period, ctx.timezone());
            if let Some(target) = &def.target {
                // Progress over no rows has no value ("—"), whatever the operation.
                let value = match (def.column.as_deref(), def.op) {
                    (None, _) | (_, AggregateOp::Count) => {
                        let count = count_in(res, ctx, filter, list).await?;
                        (count > 0).then(|| Num::from(count))
                    }
                    (Some(column), AggregateOp::Sum) => {
                        // The sum and its row count are read together where the store can; a
                        // store that only aggregates (no count) leaves the count unknown, and
                        // then a sum with a value has rows. No value, or a known count of no
                        // rows, is empty.
                        let (value, matched) =
                            aggregate_rows_in(res, ctx, AggregateOp::Sum, column.to_owned(), filter, list).await?;
                        match (value.filter(|value| !value.is_null()), matched) {
                            (None, _) | (Some(_), Some(0)) => None,
                            (Some(value), _) => {
                                Some(Num::from_json(&value).ok_or_else(|| {
                                    data::item_bug(format!("the store returned `{value}` for a number"))
                                })?)
                            }
                        }
                    }
                    // `COUNT(DISTINCT ..)` is 0 over no rows; a known count of no rows
                    // is no value. The count comes with the aggregate where the store reads it, so a
                    // store that aggregates but can't count still answers (an unknown count keeps 0).
                    (Some(column), AggregateOp::CountDistinct) => {
                        let (value, matched) =
                            aggregate_rows_in(res, ctx, AggregateOp::CountDistinct, column.to_owned(), filter, list)
                                .await?;
                        match (value.filter(|value| !value.is_null()), matched) {
                            (None, _) | (Some(_), Some(0)) => None,
                            (Some(value), _) => {
                                Some(Num::from_json(&value).ok_or_else(|| {
                                    data::item_bug(format!("the store returned `{value}` for a number"))
                                })?)
                            }
                        }
                    }
                    (Some(column), op) => value_in(res, ctx, op, Some(column), filter, list).await?,
                };
                return WidgetData::Progress(ProgressCard {
                    value,
                    target: target.clone(),
                    format,
                    label: None,
                    polarity: def.polarity,
                })
                .checked(def.shape());
            }
            let current = value_in(res, ctx, def.op, def.column.as_deref(), filter, list).await?;
            let mut card = ValueCard::new(current, format.clone());
            card.polarity = def.polarity;
            if let Some(period) = window.previous {
                let previous = value_in(
                    res,
                    ctx,
                    def.op,
                    def.column.as_deref(),
                    rows(res, def, scope.clone(), Some(period), ctx.timezone()),
                    list,
                )
                .await?;
                card = card.compare_with(previous, window.compare_label.clone());
            }
            if def.spark
                && let (Some(period), Some(over)) = (current_period, def.over.as_deref())
            {
                let days = period.0.until(period.1).map_or(0, |span| span.get_days());
                let bucket = if days > 92 { Bucketing::Weekly } else { Bucketing::Daily };
                let filter = FilterExpr::and_opt(scope, def.filter.clone());
                let buckets = buckets_in(
                    res,
                    ctx,
                    def.op,
                    def.column.as_deref(),
                    over,
                    bucket,
                    period,
                    filter,
                    list,
                )
                .await?;
                card = card.spark(ChartData::line().buckets(def.label.clone(), buckets).format(format));
            }
            WidgetData::Value(card)
        }
        // Boxed: a trend's future is the largest here, and a debug build copies it through every
        // caller's frame (an agent's tool call among them) unless it lives on the heap.
        MetricKind::Trend => Box::pin(trend(res, ctx, def, window, scope, format, list)).await?,
        MetricKind::Partition => partition(res, ctx, def, window, scope, format, list).await?,
    };
    let data = match data {
        WidgetData::Chart(chart) if def.with_table => WidgetData::Chart(chart.with_table()),
        other => other,
    };
    data.checked(def.shape())
}

async fn trend(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
    format: Format,
    list: Option<&ListMembership>,
) -> BackroomResult<WidgetData> {
    let period = window
        .current
        .ok_or_else(|| BackroomError::invalid_field("range", "A trend needs a range."))?;
    let over = def.over.as_deref().ok_or(BackroomError::Unsupported("buckets"))?;
    let base = FilterExpr::and_opt(scope, def.filter.clone());
    let column = def.column.as_deref();
    let mut chart = ChartData::area().format(format);
    // Hours are instants, labelled on the panel's clock; the split paths keep this axis.
    chart.x = if def.bucket == Bucketing::Hourly {
        XAxis::Instant { bucket: def.bucket }
    } else {
        XAxis::Date { bucket: def.bucket }
    };
    if let Some(split) = def.split.as_deref().and_then(|column| res.field(column))
        && text_split(split)
    {
        text_trend(res, ctx, def, &split.name, period, base, &mut chart, list).await?;
    } else if let Some(split) = def.split.as_deref().and_then(|column| res.field(column)) {
        let values = split_values(split).unwrap_or_default();
        let mut total: Option<Num> = (def.op != AggregateOp::Avg).then_some(Num::Int(0));
        let distinct = def.op == AggregateOp::CountDistinct;
        for (condition, key, label) in values {
            let filter = FilterExpr::and_opt(base.clone(), Some(condition));
            let buckets = buckets_in(res, ctx, def.op, column, over, def.bucket, period, filter, list).await?;
            chart.categories.clone_from(&buckets.days);
            total = match (total, &buckets.total) {
                (Some(sum), Some(part)) => Some(exact_add(&sum, part)?),
                (sum, _) => sum,
            };
            let tone = badge_tone(split, &key);
            chart.series.push(Series {
                key,
                label,
                values: buckets.values,
                tone,
                hidden: false,
                points: Vec::new(),
            });
        }
        // A value counted in two groups is one distinct value over the window.
        chart.total = if distinct {
            let window = FilterExpr::and_opt(base, Some(period_filter(res, over, period, ctx.timezone())));
            value_in(res, ctx, def.op, column, window, list).await?
        } else {
            total
        };
        chart.chart = ChartKind::Bar;
        chart.stacked = true;
    } else {
        let buckets = buckets_in(res, ctx, def.op, column, over, def.bucket, period, base.clone(), list).await?;
        chart = chart.buckets(def.label.clone(), buckets);
        if def.compare
            && let Some(previous_period) = window.previous
        {
            let previous = buckets_in(res, ctx, def.op, column, over, def.bucket, previous_period, base, list).await?;
            let values = (0..chart.categories.len())
                .map(|index| previous.values.get(index).cloned().flatten())
                .collect();
            chart.compare = Some(Compare {
                label: window.compare_label.clone(),
                change: data::change(chart.total.as_ref(), previous.total.as_ref()),
                value: previous.total,
                values: Some(values),
            });
            chart.chart = ChartKind::Line;
        }
    }
    match def.chart {
        Some(ChartHint::Line) => chart.chart = ChartKind::Line,
        Some(ChartHint::Area) => chart.chart = ChartKind::Area,
        Some(ChartHint::Bars) => chart.chart = ChartKind::Bar,
        Some(ChartHint::StackedBars) => {
            chart.chart = ChartKind::Bar;
            chart.stacked = true;
        }
        Some(ChartHint::Horizontal) | None => {}
    }
    // An average trend's total is its average over the period: every surface names it "Avg".
    if def.op == AggregateOp::Avg && def.split.is_none() {
        chart.total_kind = Some(TotalKind::Average);
    }
    if !def.summaries.is_empty() {
        chart.stats = trend_figures(def, window, period, ctx.timezone(), &chart)?;
    }
    Ok(WidgetData::Chart(chart))
}

/// Whether a trend's bucket has started, and whether it is complete: it ended before the
/// window's clock (today, or the moment for hours) and lies wholly inside the period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BucketState {
    pub(crate) started: bool,
    pub(crate) complete: bool,
}

/// The state of the bucket `category` starts, bucketed by `bucket` over `[start, end)` in `tz`.
pub(crate) fn bucket_state(
    bucket: Bucketing,
    category: &str,
    (start, end): (Date, Date),
    window: &Window,
    tz: &jiff::tz::TimeZone,
) -> BucketState {
    // A category that doesn't parse can't be placed in time, so it counts as it is.
    let unknown = BucketState {
        started: true,
        complete: true,
    };
    if bucket == Bucketing::Hourly {
        let Ok(at) = category.parse::<jiff::Timestamp>() else {
            return unknown;
        };
        let Ok(until) = at.checked_add(jiff::SignedDuration::from_hours(1)) else {
            return unknown;
        };
        // A zone off by a fraction of an hour starts and ends the period inside a UTC hour.
        let (from, to) = (day_start(start, tz), day_start(end, tz));
        return BucketState {
            started: at <= window.now,
            complete: until <= window.now && at >= from && until <= to,
        };
    }
    let Ok(first) = category.parse::<Date>() else {
        return unknown;
    };
    let next = match bucket {
        Bucketing::Weekly => first.checked_add(7.days()),
        Bucketing::Monthly => first.first_of_month().checked_add(1.month()),
        _ => first.tomorrow(),
    };
    let Ok(next) = next else { return unknown };
    BucketState {
        started: first <= window.today,
        complete: next <= window.today && first >= start && next <= end,
    }
}

/// A trend's header figures, from the buckets it already has (no query): the period's total, and
/// the others over its complete buckets, or over every bucket that has started when it asks to
/// include partial ones or no complete bucket has a value.
fn trend_figures(
    def: &MetricDef,
    window: &Window,
    period: (Date, Date),
    tz: &jiff::tz::TimeZone,
    chart: &ChartData,
) -> BackroomResult<Vec<data::ChartStat>> {
    let all = match chart.series.as_slice() {
        [series] => series.values.clone(),
        // A split trend stacks: each bucket is the sum of its groups, hidden ones too.
        series => data::stacked_values(series, chart.categories.len()).map_err(BackroomError::invalid)?,
    };
    let states: Vec<BucketState> = chart
        .categories
        .iter()
        .map(|category| bucket_state(def.bucket, category, period, window, tz))
        .collect();
    let observed = data::kept(&all, |index| states[index].started);
    let settled = if def.include_partial {
        observed
    } else {
        let complete = data::kept(&all, |index| states[index].complete);
        if data::any_value(&complete) { complete } else { observed }
    };
    let figure = if def.op == AggregateOp::Avg {
        data::PeriodFigure::Average(chart.total.as_ref())
    } else {
        data::PeriodFigure::Total(chart.total.as_ref())
    };
    data::figures(&def.summaries, &all, &settled, figure, &chart.format).map_err(BackroomError::invalid)
}

async fn partition(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
    format: Format,
    list: Option<&ListMembership>,
) -> BackroomResult<WidgetData> {
    let field = def
        .split
        .as_deref()
        .and_then(|column| res.field(column))
        .ok_or(BackroomError::Unsupported("partition"))?;
    let base = rows(res, def, scope, window.current, ctx.timezone());
    if text_split(field) {
        return text_partition(res, ctx, def, &field.name, base, format, list).await;
    }
    if matches!(def.op, AggregateOp::Avg | AggregateOp::CountDistinct) {
        return every_value_partition(res, ctx, def, field, base, format, list).await;
    }
    let mut slices = Vec::new();
    for (condition, key, label) in split_values(field).unwrap_or_default() {
        let filter = FilterExpr::and_opt(base.clone(), Some(condition));
        let value = value_in(res, ctx, def.op, def.column.as_deref(), filter, list)
            .await?
            .unwrap_or(Num::Int(0));
        slices.push((label, value, badge_tone(field, &key)));
    }
    let total = slices
        .iter()
        .try_fold(Num::Int(0), |sum, (_, value, _)| exact_add(&sum, value))?;
    if let Some(top) = def.top.map(usize::from)
        && slices.len() > top
    {
        slices.sort_by(|(_, a, _), (_, b, _)| compare(b, a));
        let rest = slices.split_off(top);
        let other = rest
            .iter()
            .try_fold(Num::Int(0), |sum, (_, value, _)| exact_add(&sum, value))?;
        slices.push(("Other".to_owned(), other, None));
    }
    let negative = slices.iter().any(|(_, value, _)| value.is_negative());
    let donut = def.chart != Some(ChartHint::Horizontal) && slices.len() <= 6 && !negative;
    let chart = if donut {
        ChartData::donut()
    } else {
        ChartData::bars().horizontal()
    };
    let mut labels = Vec::with_capacity(slices.len());
    let mut values = Vec::with_capacity(slices.len());
    let mut tones = Vec::with_capacity(slices.len());
    for (label, value, tone) in slices {
        labels.push(label);
        values.push(value);
        tones.push(tone);
    }
    Ok(WidgetData::Chart(
        chart
            .categories(labels)
            .tones(tones)
            .series(def.label.clone(), values)
            .format(format)
            .total(total),
    ))
}

/// An average or a distinct count per enum or bool value, as horizontal bars with every value
/// shown: neither folds into an "Other" or adds up to a total, so an empty value's average stays
/// empty, and the distinct count's total is the whole window's (a value seen under two slices is
/// one value).
async fn every_value_partition(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    field: &FieldDef,
    base: Option<FilterExpr>,
    format: Format,
    list: Option<&ListMembership>,
) -> BackroomResult<WidgetData> {
    let column = def.column.as_deref();
    let mut labels = Vec::new();
    let mut values = Vec::new();
    let mut tones = Vec::new();
    for (condition, key, label) in split_values(field).unwrap_or_default() {
        let filter = FilterExpr::and_opt(base.clone(), Some(condition));
        values.push(value_in(res, ctx, def.op, column, filter, list).await?);
        labels.push(label);
        tones.push(badge_tone(field, &key));
    }
    let total = match def.op {
        AggregateOp::CountDistinct => value_in(res, ctx, def.op, column, base, list).await?,
        _ => None,
    };
    let mut chart = ChartData::bars()
        .horizontal()
        .categories(labels)
        .tones(tones)
        .series(def.label.clone(), values)
        .format(format);
    chart.total = total;
    Ok(WidgetData::Chart(chart))
}

/// `by`'s groups over `filter`, ranked: value descending (exact), then key by UTF-8
/// bytes, with `Null` after every value at an equal metric and an empty average last.
async fn ranked_groups(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: AggregateOp,
    column: Option<&str>,
    by: &str,
    filter: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> BackroomResult<Ranked> {
    let spec = crate::resource::GroupSpec {
        op,
        column: column.map(str::to_owned),
        by: by.to_owned(),
        filter,
        membership: list.cloned(),
    };
    let decimal = is_decimal_column(res, column);
    let mut ranked = Vec::new();
    guard(spec.filter.as_ref(), list)?;
    let groups = res
        .store()
        .grouped_aggregate(ctx, spec)
        .await
        .map_err(|error| if list.is_some() { in_list(res, error) } else { error })?;
    for group in groups {
        let mut sum = Sum {
            decimal,
            ..Sum::default()
        };
        sum.add(&group.value)?;
        ranked.push((group.key, finish(op, sum, group.count)));
    }
    ranked.sort_by(|(key_a, a), (key_b, b)| {
        let by_value = match (a, b) {
            (Some(a), Some(b)) => compare(b, a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        // `GroupKey` orders `Value` (by bytes) before `Null`.
        by_value.then_with(|| key_a.cmp(key_b))
    });
    Ok(ranked)
}

/// Ranked groups: each key with its value (`None` for an empty average).
type Ranked = Vec<(GroupKey, Option<Num>)>;

/// The groups a text column shows in `n` slots, and the rest. `Other` takes a slot
/// when there is a remainder and the operation adds up (count and sum); otherwise the rest are
/// left out.
fn shown(op: AggregateOp, n: u8, mut ranked: Ranked) -> (Ranked, Option<Ranked>) {
    let n = usize::from(n);
    if ranked.len() <= n {
        return (ranked, None);
    }
    if matches!(op, AggregateOp::Count | AggregateOp::Sum) {
        let rest = ranked.split_off(n - 1);
        (ranked, Some(rest))
    } else {
        ranked.truncate(n);
        (ranked, None)
    }
}

/// A group's label: its value, "Empty" or "Other".
fn group_label(key: &GroupKey) -> String {
    match key {
        GroupKey::Value(value) => value.clone(),
        GroupKey::Null => "Empty".to_owned(),
        GroupKey::Other => "Other".to_owned(),
    }
}

/// The badge tone `field` gives `value`, so a series split by a badged field wears the same
/// colour as the badge in the list.
fn badge_tone(field: &FieldDef, value: &str) -> Option<crate::widget::Tone> {
    match &field.display {
        Some(Display::Badge { tones }) => tones
            .iter()
            .find(|(candidate, _)| candidate.as_str() == Some(value))
            .map(|(_, tone)| *tone),
        _ => None,
    }
}

/// A group's series key, kept apart from any value: `v:` and the value, `empty` or `other`.
fn group_series_key(key: &GroupKey) -> String {
    match key {
        GroupKey::Value(value) => format!("v:{value}"),
        GroupKey::Null => "empty".to_owned(),
        GroupKey::Other => "other".to_owned(),
    }
}

/// The exact sum of `values` (an empty average counts as nothing).
fn exact_total<'a>(values: impl IntoIterator<Item = &'a Option<Num>>) -> BackroomResult<Num> {
    values
        .into_iter()
        .flatten()
        .try_fold(Num::Int(0), |sum, value| exact_add(&sum, value))
}

/// A text partition from one grouped read: the top groups, then `Other` (the exact
/// sum of every group not shown) for counts and sums.
async fn text_partition(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    by: &str,
    base: Option<FilterExpr>,
    format: Format,
    list: Option<&ListMembership>,
) -> BackroomResult<WidgetData> {
    let column = def.column.as_deref();
    let ranked = ranked_groups(res, ctx, def.op, column, by, base.clone(), list).await?;
    let total = match def.op {
        // A decimal sum of no groups is the decimal `"0"`, as the store's own sum would be.
        AggregateOp::Count | AggregateOp::Sum => Some(match exact_total(ranked.iter().map(|(_, value)| value))? {
            Num::Int(0) if def.op == AggregateOp::Sum && is_decimal_column(res, column) => Num::Decimal("0".to_owned()),
            total => total,
        }),
        AggregateOp::CountDistinct => value_in(res, ctx, def.op, column, base, list).await?,
        _ => None,
    };
    let (mut slices, rest) = shown(def.op, def.top.unwrap_or(MAX_TEXT_SLICES), ranked);
    if let Some(rest) = rest {
        let other = exact_total(rest.iter().map(|(_, value)| value))?;
        slices.push((GroupKey::Other, Some(other)));
    }
    let negative = slices
        .iter()
        .any(|(_, value)| value.as_ref().is_some_and(Num::is_negative));
    let donut = def.chart != Some(ChartHint::Horizontal) && slices.len() <= 12 && !negative;
    let chart = if donut {
        ChartData::donut()
    } else {
        ChartData::bars().horizontal()
    };
    let labels: Vec<String> = slices.iter().map(|(key, _)| group_label(key)).collect();
    let values: Vec<Option<Num>> = slices.into_iter().map(|(_, value)| value).collect();
    let mut chart = chart
        .categories(labels)
        .series(def.label.clone(), values)
        .format(format);
    chart.total = total;
    Ok(WidgetData::Chart(chart))
}

/// A text split trend: the window's groups ranked, then one bucketed read split by
/// the shown keys, with `Other` as each bucket's exact remainder for counts and sums.
#[expect(clippy::too_many_arguments, reason = "the store's bucket query, spelled out")]
async fn text_trend(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    by: &str,
    period: (Date, Date),
    base: Option<FilterExpr>,
    chart: &mut ChartData,
    list: Option<&ListMembership>,
) -> BackroomResult<()> {
    let over = def.over.as_deref().ok_or(BackroomError::Unsupported("buckets"))?;
    let column = def.column.as_deref();
    let filter = FilterExpr::and_opt(base, Some(period_filter(res, over, period, ctx.timezone())));
    let ranked = ranked_groups(res, ctx, def.op, column, by, filter.clone(), list).await?;
    let (shown_groups, rest) = shown(def.op, def.top.unwrap_or(MAX_TEXT_SERIES), ranked);
    let other = rest.is_some();
    let split = crate::resource::SplitSpec {
        by: by.to_owned(),
        keys: shown_groups
            .iter()
            .filter_map(|(key, _)| match key {
                GroupKey::Value(value) => Some(value.clone()),
                _ => None,
            })
            .collect(),
        null_ranked: shown_groups.iter().any(|(key, _)| *key == GroupKey::Null),
        other,
    };
    let (keys, found) = zoned_rows(
        res,
        ctx,
        def.op,
        column,
        over,
        def.bucket,
        period,
        filter.clone(),
        Some(split),
        list,
    )
    .await?;
    let decimal = is_decimal_column(res, column);
    let mut series_keys: Vec<GroupKey> = shown_groups.into_iter().map(|(key, _)| key).collect();
    if other {
        series_keys.push(GroupKey::Other);
    }
    let mut total = (
        Sum {
            decimal,
            ..Sum::default()
        },
        0_u64,
    );
    // An empty window has no groups: one series of zeros (or empty averages) keeps the chart valid.
    if series_keys.is_empty() {
        let (values, _, _) = fill(def.op, decimal, &keys, std::iter::empty())?;
        chart.series.push(Series {
            key: "s1".to_owned(),
            label: def.label.clone(),
            values,
            tone: None,
            hidden: false,
            points: Vec::new(),
        });
    }
    let field = res.field(by);
    for key in &series_keys {
        let rows = found.iter().filter(|row| row.group.as_ref() == Some(key));
        let (values, sum, count) = fill(def.op, decimal, &keys, rows)?;
        total.0.add(&serde_json::to_value(sum.num()).unwrap_or(Value::Null))?;
        total.1 += count;
        let tone = match (field, key) {
            (Some(field), GroupKey::Value(value)) => badge_tone(field, value),
            _ => None,
        };
        chart.series.push(Series {
            key: group_series_key(key),
            label: group_label(key),
            values,
            tone,
            hidden: false,
            points: Vec::new(),
        });
    }
    chart.categories = keys;
    chart.total = match def.op {
        AggregateOp::Count | AggregateOp::Sum => finish(def.op, total.0, total.1),
        AggregateOp::CountDistinct => value_in(res, ctx, def.op, column, filter, list).await?,
        _ => None,
    };
    chart.chart = ChartKind::Bar;
    chart.stacked = true;
    Ok(())
}

/// Orders two numbers, exactly where both are exact.
fn compare(a: &Num, b: &Num) -> Ordering {
    a.cmp_exact(b)
}

/// `a + b`: exact for integers and decimals (an error past `i128`), rounded for floats.
fn exact_add(a: &Num, b: &Num) -> BackroomResult<Num> {
    a.exact_add(b).map_err(BackroomError::invalid)
}

/// The error past exact range.
fn too_large() -> BackroomError {
    BackroomError::invalid("The sum is too large to show exactly.")
}

pub(crate) fn bucket_of(bucket: Bucketing, day: Date) -> Date {
    match bucket {
        Bucketing::Daily => day,
        Bucketing::Weekly => day
            .checked_sub(i64::from(day.weekday().to_monday_zero_offset()).days())
            .unwrap_or(day),
        Bucketing::Monthly => day.first_of_month(),
        // Hours never roll up from days (they take the zoned path).
        Bucketing::Hourly => day,
    }
}

/// A running sum that stays exact: integers as `i128`, decimals as scaled `i128`, and an error
/// past `i128` instead of a float. Float columns sum as floats (a rounded operation).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sum {
    integer: i128,
    float: f64,
    scale: u32,
    decimal: bool,
    floats: bool,
}

impl Sum {
    /// An empty decimal sum ("0").
    pub(crate) fn decimal() -> Self {
        Self {
            decimal: true,
            ..Self::default()
        }
    }

    pub(crate) fn add(&mut self, value: &Value) -> BackroomResult<()> {
        match value {
            Value::Number(number) if number.is_i64() || number.is_u64() => {
                let value = number
                    .as_i64()
                    .map_or_else(|| i128::from(number.as_u64().unwrap_or(0)), i128::from);
                if self.floats {
                    #[expect(clippy::cast_precision_loss, reason = "a float sum is rounded")]
                    let value = value as f64;
                    self.float += value;
                } else {
                    let scaled = value
                        .checked_mul(10_i128.checked_pow(self.scale).ok_or_else(too_large)?)
                        .ok_or_else(too_large)?;
                    self.integer = self.integer.checked_add(scaled).ok_or_else(too_large)?;
                }
            }
            Value::Number(number) => {
                if !self.floats {
                    self.float = self.exact_f64();
                    self.floats = true;
                }
                self.float += number.as_f64().unwrap_or(0.0);
            }
            Value::String(text) => {
                self.decimal = true;
                if self.floats {
                    self.float += text.parse::<f64>().unwrap_or(0.0);
                } else {
                    self.add_exact(text).ok_or_else(too_large)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Adds a decimal string exactly; `None` when it doesn't fit.
    fn add_exact(&mut self, text: &str) -> Option<()> {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let scale = u32::try_from(fraction.len()).ok()?;
        let mut integer = self.integer;
        let mut current = self.scale;
        if scale > current {
            integer = integer.checked_mul(10_i128.checked_pow(scale - current)?)?;
            current = scale;
        }
        let digits: i128 = format!("{whole}{fraction}").parse().ok()?;
        let digits = digits.checked_mul(10_i128.checked_pow(current - scale)?)?;
        self.integer = integer.checked_add(digits)?;
        self.scale = current;
        Some(())
    }

    fn exact_f64(self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "only for a float sum, which is rounded")]
        let exact = self.integer as f64 / 10_f64.powi(i32::try_from(self.scale).unwrap_or(0));
        exact
    }

    fn as_f64(self) -> f64 {
        if self.floats { self.float } else { self.exact_f64() }
    }

    pub(crate) fn num(self) -> Num {
        if self.floats {
            return Num::Float(self.float);
        }
        data::from_scaled(self.integer, self.scale, self.decimal)
    }
}

/// One value per bucket, keyed by the bucket's first day.
type Points = Vec<(Date, Option<Num>)>;

/// Values per bucket over `[start, end)` (missing days count as zero rows) and the total.
pub(crate) fn roll_up(
    op: AggregateOp,
    decimal: bool,
    bucket: Bucketing,
    (start, end): (Date, Date),
    days: &[crate::resource::Bucket],
) -> BackroomResult<(Points, Option<Num>)> {
    // An empty decimal bucket is still a decimal ("0"), like the filled ones.
    let zero = Sum {
        decimal,
        ..Sum::default()
    };
    let by_day: BTreeMap<&str, &crate::resource::Bucket> =
        days.iter().map(|bucket| (bucket.day.as_str(), bucket)).collect();
    let mut buckets: BTreeMap<Date, (Sum, u64)> = BTreeMap::new();
    let mut day = start;
    while day < end {
        let entry = buckets.entry(bucket_of(bucket, day)).or_insert((zero, 0));
        if let Some(found) = by_day.get(day.to_string().as_str()) {
            entry.0.add(&found.value)?;
            entry.1 += found.count;
        }
        let Ok(next) = day.tomorrow() else { break };
        day = next;
    }
    let mut total = (zero, 0_u64);
    let mut points = Vec::new();
    for (key, (sum, count)) in buckets {
        total.0.add(&serde_json::to_value(sum.num()).unwrap_or(Value::Null))?;
        total.1 += count;
        points.push((key, finish(op, sum, count)));
    }
    Ok((points, finish(op, total.0, total.1)))
}

fn finish(op: AggregateOp, sum: Sum, count: u64) -> Option<Num> {
    match op {
        AggregateOp::Avg if count == 0 => None,
        #[expect(clippy::cast_precision_loss, reason = "an average is a float")]
        AggregateOp::Avg => Some(Num::Float(sum.as_f64() / count as f64)),
        AggregateOp::Count => Some(Num::from(count)),
        _ => Some(sum.num()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().expect("date")
    }

    fn bucket(day: &str, value: Value, count: u64) -> crate::resource::Bucket {
        crate::resource::Bucket {
            day: day.into(),
            value,
            count,
        }
    }

    #[test]
    fn a_split_series_wears_its_badge_tone() {
        use crate::widget::Tone;
        let mut status = FieldDef::new("status", FieldType::Enum(vec!["paid".into(), "refunded".into()]));
        assert_eq!(badge_tone(&status, "paid"), None, "no badge, no tone");
        status.display = Some(Display::Badge {
            tones: vec![("paid".into(), Tone::Positive), ("refunded".into(), Tone::Critical)],
        });
        assert_eq!(badge_tone(&status, "paid"), Some(Tone::Positive));
        assert_eq!(badge_tone(&status, "refunded"), Some(Tone::Critical));
        assert_eq!(
            badge_tone(&status, "pending"),
            None,
            "a value without a tone keeps the palette"
        );
    }

    #[test]
    fn ranges_are_whole_utc_days_with_clamped_previous_periods() {
        let today = day("2026-03-31");
        assert_eq!(
            Range::Today.current(today),
            Some((day("2026-03-31"), day("2026-04-01")))
        );
        assert_eq!(
            Range::Days(7).current(today),
            Some((day("2026-03-25"), day("2026-04-01")))
        );
        assert_eq!(
            Range::Days(7).previous(today),
            Some((day("2026-03-18"), day("2026-03-25")))
        );
        assert_eq!(Range::Mtd.current(today), Some((day("2026-03-01"), day("2026-04-01"))));
        assert_eq!(
            Range::Mtd.previous(today),
            Some((day("2026-02-01"), day("2026-03-01"))),
            "31 days from February 1 is clamped to March 1"
        );
        assert_eq!(
            Range::Qtd.current(day("2026-05-10")),
            Some((day("2026-04-01"), day("2026-05-11")))
        );
        assert_eq!(
            Range::Ytd.previous(day("2024-02-29")),
            Some((day("2023-01-01"), day("2023-03-02"))),
            "the same 60 days, from the previous year's start"
        );
        assert_eq!(Range::All.current(today), None);
        assert_eq!(Range::parse("30d"), Some(Range::Days(30)));
        assert_eq!(Range::parse("0d"), None);
        assert_eq!(Range::parse("730d"), Some(Range::Days(730)));
        assert_eq!(Range::parse("731d"), None);
        assert_eq!(Range::Days(14).compare_label(), "vs previous 14 days");
    }

    #[test]
    fn sums_stay_exact_and_averages_use_non_null_counts() {
        let mut sum = Sum::default();
        sum.add(&Value::String("10.25".into())).unwrap();
        sum.add(&Value::String("0.5".into())).unwrap();
        assert_eq!(sum.num(), Num::Decimal("10.75".into()));
        let days = [
            bucket("2026-03-02", Value::from(10), 1),
            bucket("2026-03-03", Value::from(0), 9),
        ];
        let period = (day("2026-03-02"), day("2026-03-09"));
        let (points, total) = roll_up(AggregateOp::Count, false, Bucketing::Weekly, period, &days).unwrap();
        assert_eq!(points, [(day("2026-03-02"), Some(Num::Int(10)))]);
        assert_eq!(total, Some(Num::Int(10)));
        let (points, _) = roll_up(AggregateOp::Avg, false, Bucketing::Weekly, period, &days).unwrap();
        assert_eq!(points[0].1, Some(Num::Float(1.0)), "10 / 10 values");
    }

    #[test]
    fn sums_past_i128_are_errors_never_floats() {
        let mut sum = Sum::default();
        sum.add(&Value::String("100000000000000000000000000000000000000".into()))
            .unwrap();
        assert!(
            sum.add(&Value::String("100000000000000000000000000000000000000.5".into()))
                .is_err()
        );
        let mut ints = Sum::default();
        for _ in 0..4 {
            ints.add(&Value::from(i64::MAX)).unwrap();
        }
        assert_eq!(ints.num(), Num::Decimal((i128::from(i64::MAX) * 4).to_string()));
        // A weekly roll-up whose scaled decimal sum passes i128 is an item error.
        let huge = "5000000000000000000000000000000000000.0"; // 5e36, scaled 5e37: fits alone
        let days = [
            bucket("2026-03-02", Value::String(huge.into()), 1),
            bucket("2026-03-03", Value::String(huge.into()), 1),
            bucket("2026-03-04", Value::String(huge.into()), 1),
            bucket("2026-03-05", Value::String(huge.into()), 1),
        ];
        let error = roll_up(
            AggregateOp::Sum,
            true,
            Bucketing::Weekly,
            (day("2026-03-02"), day("2026-03-09")),
            &days,
        )
        .expect_err("past i128");
        assert!(error.to_string().contains("too large to show exactly"), "{error}");
        // So is a partition's "Other" past i128.
        let other = [
            Num::Decimal(huge.into()),
            Num::Decimal(huge.into()),
            Num::Decimal(huge.into()),
            Num::Decimal(huge.into()),
        ]
        .iter()
        .try_fold(Num::Int(0), |sum, value| exact_add(&sum, value));
        assert!(other.is_err());
    }

    #[test]
    fn decimal_trends_fill_empty_buckets_with_decimal_zeros() {
        let days = [bucket("2026-03-03", Value::String("2.50".into()), 1)];
        let (points, total) = roll_up(
            AggregateOp::Sum,
            true,
            Bucketing::Daily,
            (day("2026-03-02"), day("2026-03-04")),
            &days,
        )
        .unwrap();
        assert_eq!(points[0].1, Some(Num::Decimal("0".into())));
        assert_eq!(points[1].1, Some(Num::Decimal("2.50".into())));
        assert_eq!(total, Some(Num::Decimal("2.50".into())));
        let (points, total) = roll_up(
            AggregateOp::Sum,
            true,
            Bucketing::Daily,
            (day("2026-03-05"), day("2026-03-06")),
            &[],
        )
        .unwrap();
        assert_eq!(points[0].1, Some(Num::Decimal("0".into())));
        assert_eq!(total, Some(Num::Decimal("0".into())));
    }

    #[test]
    fn a_set_default_range_is_kept_for_boot_to_check() {
        struct Model;
        let first = Metric::<Model>::count("Drafts")
            .ranges([Range::Days(7), Range::Days(30)])
            .into_def();
        assert_eq!(first.default_range, Range::Days(7));
        let set = Metric::<Model>::count("Drafts")
            .ranges([Range::Days(7), Range::Days(30)])
            .default_range(Range::Days(30))
            .into_def();
        assert_eq!(set.default_range, Range::Days(30));
        let elsewhere = Metric::<Model>::count("Drafts")
            .ranges([Range::Days(7)])
            .default_range(Range::Mtd)
            .into_def();
        assert_eq!(elsewhere.default_range, Range::Mtd, "not silently replaced");
        let all = Metric::<Model>::count("Total")
            .ranges([Range::Days(7), Range::All])
            .default_range(Range::All)
            .into_def();
        assert_eq!(all.default_range, Range::All);
    }

    #[test]
    fn exact_ordering_picks_the_largest_slices() {
        let mut values = [
            Num::Decimal("1.10".into()),
            Num::Int(3),
            Num::Decimal("1.2".into()),
            Num::Float(0.5),
        ];
        values.sort_by(|a, b| compare(b, a));
        assert_eq!(
            values,
            [
                Num::Int(3),
                Num::Decimal("1.2".into()),
                Num::Decimal("1.10".into()),
                Num::Float(0.5)
            ]
        );
    }

    fn window_at(today: &str, now: &str) -> Window {
        let today = day(today);
        Window {
            range: Some(Range::Today),
            current: Range::Today.current(today),
            previous: Range::Today.previous(today),
            compare_label: String::new(),
            bound: false,
            today,
            now: now.parse().expect("an instant"),
        }
    }

    const fn state(started: bool, complete: bool) -> BucketState {
        BucketState { started, complete }
    }

    /// Days and hours: today and the running hour have started but aren't complete; later ones
    /// haven't started.
    #[test]
    fn days_and_hours_complete_once_they_end() {
        let utc = jiff::tz::TimeZone::UTC;
        let window = window_at("2026-12-07", "2026-12-07T10:30:00Z");
        let period = (day("2026-12-01"), day("2026-12-08"));
        let daily = |category| bucket_state(Bucketing::Daily, category, period, &window, &utc);
        assert_eq!(daily("2026-12-06"), state(true, true));
        assert_eq!(daily("2026-12-07"), state(true, false), "today is running");
        let today = (day("2026-12-07"), day("2026-12-08"));
        let hourly = |category| bucket_state(Bucketing::Hourly, category, today, &window, &utc);
        assert_eq!(hourly("2026-12-07T09:00:00Z"), state(true, true));
        assert_eq!(hourly("2026-12-07T10:00:00Z"), state(true, false), "the running hour");
        assert_eq!(
            hourly("2026-12-07T11:00:00Z"),
            state(false, false),
            "a zero-filled future hour"
        );
        assert_eq!(hourly("2026-12-07T23:00:00Z"), state(false, false));
        // A board period wholly ahead has nothing started.
        let ahead = (day("2027-01-01"), day("2027-01-31"));
        assert_eq!(
            bucket_state(Bucketing::Daily, "2027-01-02", ahead, &window, &utc),
            state(false, false)
        );
    }

    /// A zone off by half an hour starts the period halfway through a UTC hour: that first hour
    /// is a part, as is the last.
    #[test]
    fn a_fractional_zone_leaves_out_its_part_hours() {
        let kolkata = jiff::tz::TimeZone::get("Asia/Kolkata").expect("the zone");
        let window = window_at("2026-12-08", "2026-12-08T12:00:00Z");
        // December 7 in Kolkata is 18:30Z on the 6th to 18:30Z on the 7th.
        let period = (day("2026-12-07"), day("2026-12-08"));
        let hourly = |category| bucket_state(Bucketing::Hourly, category, period, &window, &kolkata);
        assert_eq!(
            hourly("2026-12-06T18:00:00Z"),
            state(true, false),
            "the leading part hour"
        );
        assert_eq!(hourly("2026-12-06T19:00:00Z"), state(true, true));
        assert_eq!(hourly("2026-12-07T17:00:00Z"), state(true, true));
        assert_eq!(
            hourly("2026-12-07T18:00:00Z"),
            state(true, false),
            "the trailing part hour"
        );
    }

    /// Hours across a DST change are plain UTC hours: the repeated local hour is two complete
    /// hours, each its own bucket.
    #[test]
    fn hours_across_a_dst_change_are_utc_hours() {
        let berlin = jiff::tz::TimeZone::get("Europe/Berlin").expect("the zone");
        let window = window_at("2026-10-26", "2026-10-26T12:00:00Z");
        // October 25 in Berlin has 25 hours: 22:00Z on the 24th to 23:00Z on the 25th.
        let period = (day("2026-10-25"), day("2026-10-26"));
        let hourly = |category| bucket_state(Bucketing::Hourly, category, period, &window, &berlin);
        assert_eq!(hourly("2026-10-24T22:00:00Z"), state(true, true));
        assert_eq!(hourly("2026-10-25T00:00:00Z"), state(true, true));
        assert_eq!(hourly("2026-10-25T01:00:00Z"), state(true, true));
        assert_eq!(hourly("2026-10-25T22:00:00Z"), state(true, true));
        assert_eq!(
            hourly("2026-10-25T23:00:00Z"),
            state(true, false),
            "past the period's end"
        );
    }

    /// Weeks and months: one the period starts inside is a part, as is the running one.
    #[test]
    fn weeks_and_months_complete_inside_the_period() {
        let utc = jiff::tz::TimeZone::UTC;
        // Thursday December 10; the period starts on Wednesday September 12.
        let window = window_at("2026-12-10", "2026-12-10T08:00:00Z");
        let period = (day("2026-09-12"), day("2026-12-11"));
        let weekly = |category| bucket_state(Bucketing::Weekly, category, period, &window, &utc);
        assert_eq!(weekly("2026-09-07"), state(true, false), "the leading part week");
        assert_eq!(weekly("2026-09-14"), state(true, true));
        assert_eq!(weekly("2026-11-30"), state(true, true), "ended on Sunday");
        assert_eq!(weekly("2026-12-07"), state(true, false), "the running week");
        let monthly = |category| bucket_state(Bucketing::Monthly, category, period, &window, &utc);
        assert_eq!(monthly("2026-09-01"), state(true, false), "the leading part month");
        assert_eq!(monthly("2026-10-01"), state(true, true));
        assert_eq!(monthly("2026-11-01"), state(true, true));
        assert_eq!(monthly("2026-12-01"), state(true, false), "the running month");
        // A board period that ends inside a week leaves that week a part too.
        let bound = (day("2026-11-01"), day("2026-11-19"));
        assert_eq!(
            bucket_state(Bucketing::Weekly, "2026-11-16", bound, &window, &utc),
            state(true, false)
        );
    }

    #[test]
    fn an_hourly_trend_with_figures_keys_its_cache_by_the_hour() {
        struct Model;
        let window = window_at("2026-12-07", "2026-12-07T10:30:00Z");
        let def = |metric: Metric<Model>| metric.into_def();
        let plain = def(Metric::<Model>::count("Orders").hourly().ranges([Range::Today]));
        assert_eq!(
            window.summary_hour(&plain),
            None,
            "no figures, nothing changes on the hour"
        );
        let summed = MetricDef {
            kind: MetricKind::Trend,
            summaries: vec![ChartSummary::max()],
            ..plain.clone()
        };
        let hour = window.summary_hour(&summed).expect("an hour");
        assert_eq!(
            hour,
            "2026-12-07T10:00:00Z".parse::<jiff::Timestamp>().unwrap().as_second() / 3600
        );
        let later = window_at("2026-12-07", "2026-12-07T11:00:00Z");
        assert_ne!(later.summary_hour(&summed), Some(hour));
        let partial = MetricDef {
            include_partial: true,
            ..summed.clone()
        };
        assert_eq!(
            window.summary_hour(&partial),
            None,
            "the running hour counts: only the day matters"
        );
        let daily = MetricDef {
            bucket: Bucketing::Daily,
            ..summed
        };
        assert_eq!(
            window.summary_hour(&daily),
            None,
            "days change with the day already in the key"
        );
    }
}
