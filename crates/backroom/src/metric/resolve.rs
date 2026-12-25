//! Resolving a metric for a viewer: the columns it may read, the board filters it binds, and the
//! values a split or partition takes.

use super::*;

/// The values a split or partition column takes, each with the condition that selects it and its
/// label: enum options in order, `Yes` / `No` for a bool, and `Empty` for a nullable column.
/// `None` for any other column.
pub(crate) fn split_values(field: &FieldDef) -> Option<Vec<(FilterExpr, String, String)>> {
    let col = field.name.clone();
    let mut values: Vec<(FilterExpr, String, String)> = match &field.kind {
        FieldType::Enum(options) => options
            .iter()
            .map(|option| {
                (
                    FilterExpr::eq(col.clone(), FilterValue::Str(option.clone())),
                    option.clone(),
                    // The field's own label (its type's titles or `.labels(..)`), else the humanized value.
                    field
                        .option_label(option)
                        .map_or_else(|| crate::schema::humanize(option), str::to_owned),
                )
            })
            .collect(),
        FieldType::Bool => vec![
            (FilterExpr::eq(col.clone(), true), "true".to_owned(), "Yes".to_owned()),
            (FilterExpr::eq(col.clone(), false), "false".to_owned(), "No".to_owned()),
        ],
        _ => return None,
    };
    if field.nullable {
        values.push((
            FilterExpr::IsNull { col, is_null: true },
            "empty".to_owned(),
            "Empty".to_owned(),
        ));
    }
    Some(values)
}

/// Why a metric definition can't work on `res`, checked at boot.
pub(crate) fn invalid(res: &dyn ErasedResource, def: &MetricDef) -> Option<String> {
    let numeric = |kind: &FieldType| matches!(kind, FieldType::Integer | FieldType::Float | FieldType::Decimal);
    let dated = |kind: &FieldType| matches!(kind, FieldType::Timestamp | FieldType::Date | FieldType::DateTime);
    let capabilities = res.store().capabilities();
    if let Some(error) = &def.invalid {
        return Some(error.clone());
    }
    if let Some(problem) = def
        .filter
        .as_ref()
        .and_then(|filter| crate::security::columns::clause_problem(res, filter))
    {
        return Some(format!("its filter {problem}"));
    }
    for column in def.columns() {
        match res.field(&column) {
            None => return Some(format!("`{column}` isn't a field")),
            Some(field) if field.is_write_only() || field.redact_in_audit => {
                return Some(format!(
                    "`{column}` is write-only or redacted, so a metric can't read it"
                ));
            }
            Some(_) => {}
        }
    }
    if let Some(column) = &def.column {
        match res.field(column) {
            None => return Some(format!("`{column}` isn't a field")),
            // Any column but JSON storage, which PostgreSQL can't compare.
            Some(field) if def.op == AggregateOp::CountDistinct && field.kind.is_json() => {
                return Some(format!(
                    "`{column}` is stored as JSON, so its values can't be counted distinctly"
                ));
            }
            Some(_) if def.op == AggregateOp::CountDistinct => {}
            Some(field) if !numeric(&field.kind) => {
                return Some(format!("`{column}` isn't a number, so it can't be summed or averaged"));
            }
            Some(_) => {}
        }
    } else if def.op != AggregateOp::Count {
        return Some("give the column to aggregate".to_owned());
    }
    if let Some(over) = &def.over {
        match res.field(over) {
            None => return Some(format!("`{over}` isn't a field")),
            Some(field) if !dated(&field.kind) => return Some(format!("`{over}` isn't a date or time")),
            Some(_) => {}
        }
    }
    if def.kind == MetricKind::Trend && def.over.is_none() {
        return Some("a trend needs a date column".to_owned());
    }
    if def.kind == MetricKind::Trend && matches!(def.op, AggregateOp::Min | AggregateOp::Max) {
        return Some("a trend counts, sums, or averages".to_owned());
    }
    // Hours need an instant and a window of at most 31 days.
    if def.bucket == Bucketing::Hourly {
        if def.kind != MetricKind::Trend {
            return Some("only a trend is hourly".to_owned());
        }
        if def
            .over
            .as_deref()
            .and_then(|over| res.field(over))
            .is_none_or(|field| field.kind != FieldType::Timestamp)
        {
            return Some(
                "an hourly trend needs a timestamp column (a date or civil date-time has no hours)".to_owned(),
            );
        }
        if let Some(range) = def.ranges.iter().find(|range| !fits_hours(**range)) {
            return Some(format!(
                "hourly metric: range `{}` can exceed {MAX_HOURLY_DAYS} days of hours; declare ranges such as `today`, `7d` or `mtd`",
                range.wire()
            ));
        }
    }
    if let Some(problem) = matrix(res, def) {
        return Some(problem);
    }
    if let Some(problem) = invalid_summaries(def) {
        return Some(problem);
    }
    if def.ranges.is_empty() {
        return Some("give at least one range".to_owned());
    }
    let mut seen = Vec::new();
    for range in &def.ranges {
        if seen.contains(range) {
            return Some(format!("the range `{}` is listed twice", range.wire()));
        }
        seen.push(*range);
        if matches!(range, Range::Days(days) if !(1..=MAX_DAYS).contains(days)) {
            return Some("`Days(n)` takes 1 to 730".to_owned());
        }
        let all = *range == Range::All;
        if all && (def.kind == MetricKind::Trend || def.over.is_some()) {
            return Some("`All` is only for metrics without a date column".to_owned());
        }
        if !all && def.over.is_none() {
            return Some("a ranged metric needs `.over(date_column)`".to_owned());
        }
    }
    if !def.ranges.contains(&def.default_range) {
        return Some("the default range must be one of the ranges".to_owned());
    }
    if let Some(filter) = &def.filter
        && let Err(error) = filter.validate()
    {
        return Some(error.public_message());
    }
    if def.poll.is_some_and(|poll| poll < Duration::from_secs(5)) {
        return Some("`poll` must be at least 5 seconds".to_owned());
    }
    if def.dates_from.is_some() {
        let ranged = def.over.is_some();
        let fits = match def.kind {
            MetricKind::Value => ranged,
            MetricKind::Trend => true,
            MetricKind::Partition => ranged,
        };
        if !fits {
            return Some("`dates_from` needs a ranged value metric, a trend, or a ranged partition".to_owned());
        }
        if def.kind == MetricKind::Trend && def.compare {
            return Some(
                "`dates_from` can't go with `.compare_previous()`: calendar buckets of two periods don't line up"
                    .to_owned(),
            );
        }
    }
    let mut bound = Vec::new();
    for (name, _) in &def.filter_by {
        if bound.contains(name) || def.dates_from.as_ref() == Some(name) {
            return Some(format!("the filter `{name}` is bound twice"));
        }
        bound.push(name.clone());
    }
    if let Some(cache_for) = def.cache_for
        && !(crate::item_cache::MIN..=crate::item_cache::MAX).contains(&cache_for)
    {
        return Some("`cache_for` takes 5 seconds to 24 hours".to_owned());
    }
    if let (Some(poll), Some(cache_for)) = (def.poll, def.cache_for)
        && poll < cache_for
    {
        return Some("`poll` can't be shorter than `cache_for`".to_owned());
    }
    if def.span == Some(Span::Cols(0)) {
        return Some("`span` must be at least 1".to_owned());
    }
    if def.rows.is_some_and(|rows| !(1..=12).contains(&rows)) {
        return Some("`rows` takes 1 to 12".to_owned());
    }
    if def.op == AggregateOp::Count && def.kind != MetricKind::Trend && !capabilities.count {
        return Some("the store can't count".to_owned());
    }
    if (def.op != AggregateOp::Count || def.kind == MetricKind::Trend || def.spark) && !capabilities.aggregate {
        return Some("the store can't aggregate".to_owned());
    }
    if (def.filter.is_some() || def.over.is_some() || def.split.is_some()) && !res.store().supports_filter_expr() {
        return Some("the store can't filter".to_owned());
    }
    None
}

/// Why a metric's header summaries can't be computed from its buckets.
fn invalid_summaries(def: &MetricDef) -> Option<String> {
    let trend = def.kind == MetricKind::Trend;
    if !def.summaries.is_empty() && !trend {
        return Some("only a trend declares summary()".to_owned());
    }
    if def.include_partial && (!trend || def.summaries.is_empty()) {
        return Some("include_partial() only applies to a trend with summary()".to_owned());
    }
    if def.summaries.is_empty() {
        return None;
    }
    if let Err(problem) = data::validate_summaries(&def.summaries) {
        return Some(problem);
    }
    let split = def.split.is_some();
    if def.op == AggregateOp::Avg {
        // Each series averages its own rows: their bucket values don't add up to the bucket's.
        if split {
            return Some("a split average trend can't combine series averages into one bucket value".to_owned());
        }
        if def.summaries.iter().any(ChartSummary::is_total) {
            return Some(data::NO_AVERAGE_TOTAL.to_owned());
        }
    }
    // Separate lines don't stack, so no one bucket value stands for them all.
    if split && def.chart == Some(ChartHint::Line) {
        return Some("a split line trend isn't stacked, so it can't compute bucket summaries".to_owned());
    }
    // A value seen in two groups counts once in the bucket, so the groups' counts don't add up.
    if split && def.op == AggregateOp::CountDistinct && !def.summaries.iter().all(ChartSummary::is_total) {
        return Some("a distinct-count split trend can't sum bucket groups; only total() applies".to_owned());
    }
    None
}

/// The most slices a text partition shows (`Other` among them).
pub(super) const MAX_TEXT_SLICES: u8 = 20;
/// The most series a text split shows (`Other` among them).
pub(super) const MAX_TEXT_SERIES: u8 = 8;

/// A text column (and its email and URL kinds) splits and partitions by its values.
pub(super) fn text_split(field: &FieldDef) -> bool {
    matches!(field.kind, FieldType::String | FieldType::Text)
}

/// Why an enum or bool `field` can't split or partition as declared.
fn enum_split(
    column: &str,
    field: &FieldDef,
    trend: bool,
    partition: bool,
    top: Option<u8>,
    every_value: bool,
) -> Option<String> {
    let Some(values) = split_values(field) else {
        return Some(format!(
            "`{column}` isn't an enum, bool or text field, so it can't split or partition"
        ));
    };
    if trend && values.len() > 8 {
        return Some(format!(
            "`{column}` has {} values (\"Empty\" included); a split takes at most 8",
            values.len()
        ));
    }
    if partition && top.is_none() && !every_value && values.len() > 12 {
        return Some(format!(
            "`{column}` has {} values; a partition takes at most 12 (or 24 with `.top(n)`)",
            values.len()
        ));
    }
    if partition && values.len() > 24 {
        return Some(format!(
            "`{column}` has {} values; a partition takes at most 24",
            values.len()
        ));
    }
    None
}

/// The operator and capability matrix.
fn matrix(res: &dyn ErasedResource, def: &MetricDef) -> Option<String> {
    let value = def.kind == MetricKind::Value;
    let trend = def.kind == MetricKind::Trend;
    let partition = def.kind == MetricKind::Partition;
    let text = def
        .split
        .as_deref()
        .and_then(|column| res.field(column))
        .is_some_and(text_split);
    // An average or a distinct count doesn't split into shares, but horizontal bars with every
    // value shown (no top and no "Other") read it per value.
    let every_value = partition
        && def.chart == Some(ChartHint::Horizontal)
        && def.top.is_none()
        && matches!(def.op, AggregateOp::Avg | AggregateOp::CountDistinct);
    if let Some(column) = &def.split {
        let field = res.field(column)?;
        if field.kind.is_json() {
            return Some(format!("`{column}` is stored as JSON, so it can't split or partition"));
        }
        if value {
            return Some("`split_by` applies to trends".to_owned());
        }
        // A text column groups by its values, and only its `top(n)` show.
        if text {
            let most = if partition { MAX_TEXT_SLICES } else { MAX_TEXT_SERIES };
            match def.top {
                None => return Some(format!("`{column}` is text, so give `.top(n)` (1 to {most})")),
                Some(top) if !(1..=most).contains(&top) => {
                    return Some(format!("`.top(n)` takes 1 to {most} for the text column `{column}`"));
                }
                Some(_) => {}
            }
            if partition
                && !matches!(
                    def.op,
                    AggregateOp::Count | AggregateOp::Sum | AggregateOp::Avg | AggregateOp::CountDistinct
                )
            {
                return Some("a text partition counts, sums, averages or counts distinct values".to_owned());
            }
        } else if let Some(problem) = enum_split(column, field, trend, partition, def.top, every_value) {
            return Some(problem);
        }
    }
    if partition && !text && !every_value && !matches!(def.op, AggregateOp::Count | AggregateOp::Sum) {
        return Some(
            "a partition counts or sums (an average doesn't split into shares); averages and distinct counts \
             need `.horizontal()` and no `.top(n)`"
                .to_owned(),
        );
    }
    if let Some(top) = def.top
        && !text
    {
        if !partition {
            return Some("`.top(n)` applies to partitions and text splits".to_owned());
        }
        if !(2..=12).contains(&top) {
            return Some("`.top(n)` takes 2 to 12".to_owned());
        }
    }
    if def.compare {
        if !trend {
            return Some("`.compare_previous()` applies to trends".to_owned());
        }
        if def.split.is_some() {
            return Some("`.compare_previous()` can't be combined with `split_by`".to_owned());
        }
        if matches!(def.chart, Some(ChartHint::Bars | ChartHint::StackedBars)) {
            return Some("`.compare_previous()` draws lines or areas; drop `.bars()`".to_owned());
        }
    }
    // A table under a chart; a value metric (with or without a sparkline) has none.
    if def.with_table && value {
        return Some(if def.spark {
            "`.with_table()` doesn't apply to a sparkline".to_owned()
        } else {
            "`.with_table()` applies to trends and partitions".to_owned()
        });
    }
    if def.spark {
        if !value {
            return Some("`.spark()` applies to value metrics".to_owned());
        }
        if matches!(def.op, AggregateOp::Min | AggregateOp::Max) {
            return Some("`.spark()` counts, sums, or averages (buckets have no min or max)".to_owned());
        }
        if def.target.is_some() {
            return Some("`.spark()` can't be combined with `.target(n)`".to_owned());
        }
        if def.over.is_none() || def.ranges.contains(&Range::All) {
            return Some("`.spark()` needs `.over(date)` and no `All` range".to_owned());
        }
    }
    if let Some(target) = &def.target {
        if !value {
            return Some("`.target(n)` applies to value metrics".to_owned());
        }
        if target.validate().is_err() || target.is_negative() || target.is_zero() {
            return Some("`.target(n)` must be above zero and finite".to_owned());
        }
    }
    if def.polarity == Polarity::LowerIsBetter && !value {
        return Some("`.lower_is_better()` applies to value metrics and progress".to_owned());
    }
    match def.chart {
        Some(ChartHint::StackedBars) if !(trend && def.split.is_some()) => {
            Some("`.stacked_bars()` needs `split_by`".to_owned())
        }
        Some(ChartHint::Horizontal) if !partition => Some("`.horizontal()` applies to partitions".to_owned()),
        Some(ChartHint::Line | ChartHint::Area | ChartHint::Bars) if !trend => {
            Some("`.line()`, `.area()` and `.bars()` apply to trends".to_owned())
        }
        _ => None,
    }
}

/// The metrics `ctx`'s actor may see on `res`: it may list the resource and read every column a
/// metric uses. A refused `Op::List` means none; discovery uses this.
pub(crate) async fn visible<'a>(res: &'a dyn ErasedResource, ctx: &AdminContext) -> Vec<&'a MetricDef> {
    visible_scoped(res, ctx).await.map(|(_, defs)| defs).unwrap_or_default()
}

/// [`visible`] with the `Op::List` scope the metrics compute in. A refused `Op::List` means none;
/// any other policy or store error is returned.
pub(crate) async fn visible_scoped<'a>(
    res: &'a dyn ErasedResource,
    ctx: &AdminContext,
) -> BackroomResult<(Option<FilterExpr>, Vec<&'a MetricDef>)> {
    if res.metrics().is_empty() {
        return Ok((None, Vec::new()));
    }
    let scope = match authorize(res, ctx, Op::List).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Ok((None, Vec::new())),
        Err(error) => return Err(error),
    };
    let defs = res.metrics().iter().filter(|def| readable(res, ctx, def)).collect();
    Ok((scope, defs))
}

fn readable(res: &dyn ErasedResource, ctx: &AdminContext, def: &MetricDef) -> bool {
    def.columns()
        .iter()
        .all(|column| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field)))
}

// --- A metric binds board filters.

/// `def`'s select bindings active on a board with `filters`: `(filter name, column)`.
pub(crate) fn active_selects<'d>(
    def: &'d MetricDef,
    filters: &[crate::board_filter::BoardFilter],
) -> impl Iterator<Item = (&'d str, &'d str)> {
    let names: Vec<String> = filters.iter().map(|filter| filter.name().to_owned()).collect();
    def.filter_by
        .iter()
        .filter(move |(name, _)| names.contains(name))
        .map(|(name, column)| (name.as_str(), column.as_str()))
}

/// `def`'s dates binding when active on a board with `filters`.
pub(crate) fn active_dates<'d>(def: &'d MetricDef, filters: &[crate::board_filter::BoardFilter]) -> Option<&'d str> {
    def.dates_from
        .as_deref()
        .filter(|name| filters.iter().any(|filter| filter.name() == *name))
}

/// Whether the actor may read every column of `def`'s active select bindings.
pub(crate) fn bindings_readable(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    filters: &[crate::board_filter::BoardFilter],
) -> bool {
    active_selects(def, filters)
        .all(|(_, column)| res.field(column).is_some_and(|field| can_read_field(&ctx.actor, field)))
}

/// A filter option as `field`'s value, by the list filters' per-type rules (`None`: it doesn't
/// parse for that type).
pub(crate) fn bind_value(field: &FieldDef, text: &str) -> Option<FilterValue> {
    match &field.kind {
        FieldType::Enum(options) => options
            .iter()
            .any(|option| option == text)
            .then(|| FilterValue::Str(text.to_owned())),
        FieldType::String | FieldType::Text => Some(FilterValue::Str(text.to_owned())),
        FieldType::Integer => text
            .parse::<i64>()
            .ok()
            .filter(|int| int.to_string() == text)
            .map(FilterValue::Int),
        FieldType::Bool => match text {
            "true" | "1" => Some(FilterValue::Bool(true)),
            "false" | "0" => Some(FilterValue::Bool(false)),
            _ => None,
        },
        _ => None,
    }
}

/// The `column IN (values)` condition of each of `def`'s active select bindings with a value (a
/// cleared filter adds none), ANDed.
pub(crate) fn bound_conditions(
    res: &dyn ErasedResource,
    def: &MetricDef,
    board: &[crate::board_filter::BoardFilter],
    values: &crate::board_filter::BoardFilters,
) -> BackroomResult<Option<FilterExpr>> {
    let mut conditions = Vec::new();
    for (name, column) in active_selects(def, board) {
        let chosen = values.values(name);
        if chosen.is_empty() {
            continue;
        }
        let field = res
            .field(column)
            .ok_or_else(|| data::item_bug(format!("`{column}` isn't a field")))?;
        let vals = chosen
            .iter()
            .map(|text| {
                bind_value(field, text)
                    .ok_or_else(|| data::item_bug(format!("the option `{text}` doesn't parse for `{column}`")))
            })
            .collect::<BackroomResult<Vec<_>>>()?;
        conditions.push(FilterExpr::In {
            col: column.to_owned(),
            vals,
        });
    }
    Ok(match conditions.len() {
        0 => None,
        1 => conditions.pop(),
        _ => Some(FilterExpr::And(conditions)),
    })
}

/// Why `def`'s bindings can't work on a board with `filters` (boot).
pub(crate) fn invalid_bindings(
    res: &dyn ErasedResource,
    def: &MetricDef,
    filters: &[crate::board_filter::BoardFilter],
) -> Option<String> {
    for (name, column) in active_selects(def, filters) {
        let filter = filters.iter().find(|filter| filter.name() == name)?;
        if filter.is_dates() {
            return Some(format!(
                "`filter_by(\"{name}\", ..)` names a dates filter; use `dates_from`"
            ));
        }
        let Some(field) = res.field(column) else {
            return Some(format!("`{column}` isn't a field"));
        };
        if field.is_write_only() || field.redact_in_audit {
            return Some(format!(
                "`{column}` is write-only or redacted, so a filter can't bind it"
            ));
        }
        if let Some((value, _)) = filter
            .options_list()
            .iter()
            .find(|(value, _)| bind_value(field, value).is_none())
        {
            return Some(format!(
                "the filter `{name}`'s option `{value}` isn't a value of `{column}`"
            ));
        }
        if !res.store().supports_filter_expr() {
            return Some("its store can't filter, so `filter_by` can't apply".to_owned());
        }
    }
    if let Some(name) = active_dates(def, filters) {
        let filter = filters.iter().find(|filter| filter.name() == name)?;
        if !filter.is_dates() {
            return Some(format!(
                "`dates_from(\"{name}\")` names a select filter; use `filter_by`"
            ));
        }
    }
    None
}

pub(crate) fn parse_range(range: Option<&str>) -> BackroomResult<Option<Range>> {
    match range {
        None | Some("") => Ok(None),
        Some(text) => Range::parse(text)
            .map(Some)
            .ok_or_else(|| BackroomError::invalid_field("range", "Use `today`, `30d`, `mtd`, `qtd`, `ytd`, or `all`.")),
    }
}

/// The metrics `ctx`'s actor may see on resource `slug`, each in `range` when it offers it and in
/// its default otherwise. A metric that fails carries its error.
///
/// # Errors
///
/// `404` for an unknown resource or one the actor can't list, `422` for a range name that
/// doesn't parse, or the policy's error.
pub async fn resolve_all(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    range: Option<&str>,
) -> BackroomResult<Vec<ItemResult>> {
    resolve_all_in(rt, ctx, slug, range, enforce::ListRequest::default()).await
}

/// [`resolve_all`] with the list's parameters, which only `sync_list` metrics read.
/// They are validated as `{slug}/list` validates them (and refused the same way), once, when a
/// synced metric is among those the actor sees.
///
/// # Errors
///
/// As [`resolve_all`], or the list's refusal.
pub(crate) async fn resolve_all_in(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    range: Option<&str>,
    list: enforce::ListRequest,
) -> BackroomResult<Vec<ItemResult>> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let scope = match authorize(res, ctx, Op::List).await {
        Ok(scope) => scope,
        Err(error) if error.is_forbidden() => return Err(BackroomError::NotFound),
        Err(error) => return Err(error),
    };
    let asked = parse_range(range)?;
    let today = today(rt);
    let defs: Vec<&MetricDef> = res.metrics().iter().filter(|def| readable(res, ctx, def)).collect();
    let synced = match defs.iter().any(|def| def.sync_list) {
        true => Some(Synced::of(rt, res, ctx, list, today).await?),
        false => None,
    };
    let mut pending: Vec<BoxFuture<'_, ItemResult>> = Vec::new();
    for def in defs {
        let range = asked
            .filter(|range| def.ranges.contains(range))
            .unwrap_or(def.default_range);
        let scope = scope.clone();
        let synced = synced.as_ref().filter(|_| def.sync_list);
        pending.push(Box::pin(async move {
            let window = Window::of(range, today);
            match synced {
                Some(synced) => item_in(res, &synced.ctx, def, &window, None, Some(&synced.membership)).await,
                None => item(res, ctx, def, &window, scope).await,
            }
        }));
    }
    Ok(futures::stream::iter(pending).buffered(4).collect().await)
}

/// A list's validated rows, as a synced item reads them: the list's context (its trash
/// mode) and its membership.
pub(crate) struct Synced {
    /// The request's context in the list's trash mode.
    pub(crate) ctx: AdminContext,
    /// The list's rows.
    pub(crate) membership: ListMembership,
}

impl Synced {
    /// `request` validated by the full `{slug}/list` validation (refused the same way), its
    /// relative days resolved on `today`: the day the item's window was built on, so the list and
    /// the window agree across midnight.
    pub(crate) async fn of(
        rt: &PanelRuntime,
        res: &dyn ErasedResource,
        ctx: &AdminContext,
        mut request: enforce::ListRequest,
        today: jiff::civil::Date,
    ) -> BackroomResult<Self> {
        request.today = Some(today);
        let listed = enforce::validate_list_query(rt, res, ctx, request).await?;
        Ok(Self {
            membership: listed.membership(),
            ctx: listed.ctx,
        })
    }
}

/// One metric (`404` when the actor may not see it, then `422` for a range it doesn't offer, then
/// the metric's own error).
///
/// # Errors
///
/// `404`, `422`, or the metric's error.
pub async fn resolve(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    name: &str,
    range: Option<&str>,
) -> BackroomResult<ItemResult> {
    resolve_in(rt, ctx, slug, name, range, enforce::ListRequest::default()).await
}

/// [`resolve`] with the list's parameters, which only a `sync_list` metric reads
/// (validated as `{slug}/list` validates them, after the metric's `404` and the range's `422`).
///
/// # Errors
///
/// As [`resolve`], or the list's refusal.
pub(crate) async fn resolve_in(
    rt: &PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    name: &str,
    range: Option<&str>,
    list: enforce::ListRequest,
) -> BackroomResult<ItemResult> {
    let res = enforce::resource(rt, slug)?.as_ref();
    let (scope, defs) = visible_scoped(res, ctx).await?;
    let def = defs
        .into_iter()
        .find(|def| def.name == name)
        .ok_or(BackroomError::NotFound)?;
    let window = Window::of(offered(def, parse_range(range)?)?, today(rt));
    let data = if def.sync_list {
        let synced = Synced::of(rt, res, ctx, list, window.today).await?;
        compute_in(res, &synced.ctx, def, &window, None, Some(&synced.membership)).await?
    } else {
        compute(res, ctx, def, &window, scope).await?
    };
    Ok(envelope(
        res,
        def,
        &window,
        ItemOutcome::Data(data),
        ctx.timezone_name(),
    ))
}

/// The range `def` shows for `asked` (`422` when it doesn't offer it).
pub(crate) fn offered(def: &MetricDef, asked: Option<Range>) -> BackroomResult<Range> {
    match asked {
        None => Ok(def.default_range),
        Some(range) if def.ranges.contains(&range) => Ok(range),
        Some(_) => Err(BackroomError::invalid_field(
            "range",
            "This metric doesn't offer that range.",
        )),
    }
}

/// `def` over `range` in its envelope; a failure becomes the envelope's error.
pub(crate) async fn item(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
) -> ItemResult {
    item_in(res, ctx, def, window, scope, None).await
}

/// [`item`], within a list's rows when `list` is set.
async fn item_in(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    def: &MetricDef,
    window: &Window,
    scope: Option<FilterExpr>,
    list: Option<&ListMembership>,
) -> ItemResult {
    let outcome = match compute_in(res, ctx, def, window, scope, list).await {
        Ok(data) => ItemOutcome::Data(data),
        Err(error) => ItemOutcome::Error(ErrorBody::of(&error, &ctx.trace_id)),
    };
    envelope(res, def, window, outcome, ctx.timezone_name())
}

/// `def`'s envelope around `outcome`. A date-bound metric shows no range and offers none.
pub(crate) fn envelope(
    res: &dyn ErasedResource,
    def: &MetricDef,
    window: &Window,
    outcome: ItemOutcome,
    timezone: &str,
) -> ItemResult {
    ItemResult {
        id: format!("metric:{}:{}", res.slug(), def.name),
        kind: ItemKind::Metric,
        title: def.label.clone(),
        resource: Some(res.slug().to_owned()),
        metric: Some(def.name.clone()),
        tab: None,
        range: window.range,
        ranges: if window.bound { Vec::new() } else { def.ranges.clone() },
        period: window.current.and_then(|period| data::ItemPeriod::of(period, timezone)),
        computed_at: data::now(),
        cached: false,
        outcome,
        actors: None,
        records: None,
        localized: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Order;

    fn trend() -> MetricDef {
        let mut def = MetricDef {
            kind: MetricKind::Trend,
            over: Some("placed_on".to_owned()),
            ..MetricDef::default()
        };
        def.summaries = vec![ChartSummary::total(), ChartSummary::avg()];
        def
    }

    /// Every way a trend's header summaries can't be computed from its buckets is refused at boot.
    #[test]
    fn header_summaries_are_checked_against_the_metric() {
        assert_eq!(invalid_summaries(&trend()), None);
        let refused = |def: MetricDef| invalid_summaries(&def).unwrap_or_default();
        let value = MetricDef {
            kind: MetricKind::Value,
            ..trend()
        };
        assert_eq!(refused(value), "only a trend declares summary()");
        let partition = MetricDef {
            kind: MetricKind::Partition,
            ..trend()
        };
        assert_eq!(refused(partition), "only a trend declares summary()");
        let bare = MetricDef {
            include_partial: true,
            summaries: Vec::new(),
            ..trend()
        };
        assert_eq!(
            refused(bare),
            "include_partial() only applies to a trend with summary()"
        );
        let value_partial = MetricDef {
            kind: MetricKind::Value,
            include_partial: true,
            summaries: Vec::new(),
            ..trend()
        };
        assert_eq!(
            refused(value_partial),
            "include_partial() only applies to a trend with summary()"
        );
        // A hand-built definition can hold five; boot counts them.
        let five = MetricDef {
            summaries: vec![
                ChartSummary::total(),
                ChartSummary::avg(),
                ChartSummary::min(),
                ChartSummary::max(),
                ChartSummary::median(),
            ],
            ..trend()
        };
        assert_eq!(refused(five), "a chart has at most 4 header figures");
        let percentile = MetricDef {
            summaries: vec![ChartSummary::p(99.999)],
            ..trend()
        };
        assert_eq!(
            refused(percentile),
            "a percentile takes at most two decimal places (0.01 to 99.99)"
        );
        let twice = MetricDef {
            summaries: vec![ChartSummary::max(), ChartSummary::min().label("Max")],
            ..trend()
        };
        assert_eq!(refused(twice), "duplicate header summary `Max`");
        let blank = MetricDef {
            summaries: vec![ChartSummary::max().label("")],
            ..trend()
        };
        assert_eq!(refused(blank), "a header summary label can't be empty");
        let average = MetricDef {
            op: AggregateOp::Avg,
            column: Some("quantity".to_owned()),
            ..trend()
        };
        assert_eq!(
            refused(average.clone()),
            "an average trend has no total; use avg(), median(), min(), max(), or p(…)"
        );
        let average_figures = MetricDef {
            summaries: vec![ChartSummary::avg(), ChartSummary::p(95)],
            ..average.clone()
        };
        assert_eq!(invalid_summaries(&average_figures), None);
        let split_average = MetricDef {
            split: Some("status".to_owned()),
            ..average_figures
        };
        assert_eq!(
            refused(split_average),
            "a split average trend can't combine series averages into one bucket value"
        );
        let split_lines = MetricDef {
            split: Some("status".to_owned()),
            chart: Some(ChartHint::Line),
            ..trend()
        };
        assert_eq!(
            refused(split_lines),
            "a split line trend isn't stacked, so it can't compute bucket summaries"
        );
        let split_bars = MetricDef {
            split: Some("status".to_owned()),
            chart: Some(ChartHint::Area),
            ..trend()
        };
        assert_eq!(invalid_summaries(&split_bars), None, "stacked areas add up");
        let distinct = MetricDef {
            op: AggregateOp::CountDistinct,
            column: Some("email".to_owned()),
            split: Some("status".to_owned()),
            ..trend()
        };
        assert_eq!(
            refused(distinct.clone()),
            "a distinct-count split trend can't sum bucket groups; only total() applies"
        );
        let distinct_total = MetricDef {
            summaries: vec![ChartSummary::total()],
            ..distinct
        };
        assert_eq!(invalid_summaries(&distinct_total), None);
        // The builder sets the same fields.
        let built = Metric::<Order>::count("Orders")
            .summary((ChartSummary::max(), ChartSummary::p(95)))
            .include_partial()
            .into_def();
        assert_eq!(built.summaries, [ChartSummary::max(), ChartSummary::p(95)]);
        assert!(built.include_partial);
        let replaced = Metric::<Order>::count("Orders")
            .summary(ChartSummary::max())
            .summary([ChartSummary::min()])
            .into_def();
        assert_eq!(replaced.summaries, [ChartSummary::min()], "a later call replaces");
    }
}
