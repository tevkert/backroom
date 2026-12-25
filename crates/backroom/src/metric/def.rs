//! Defining a metric: its kind, range, bucketing and chart hint.

use super::*;

/// The longest `Days(n)` range and board date period.
pub(crate) const MAX_DAYS: u16 = 730;

/// A metric's time range, in whole days on the panel's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Range {
    /// Today.
    Today,
    /// The last `n` days, today included (1 to 730).
    Days(u16),
    /// Month to date.
    Mtd,
    /// Quarter to date.
    Qtd,
    /// Year to date.
    Ytd,
    /// Every row (unranged value metrics and partitions only).
    All,
}

impl Range {
    /// The wire name: `today`, `30d`, `mtd`, `qtd`, `ytd`, `all`.
    pub fn wire(self) -> String {
        match self {
            Self::Today => "today".to_owned(),
            Self::Days(days) => format!("{days}d"),
            Self::Mtd => "mtd".to_owned(),
            Self::Qtd => "qtd".to_owned(),
            Self::Ytd => "ytd".to_owned(),
            Self::All => "all".to_owned(),
        }
    }

    /// Parses a wire name.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "today" => Some(Self::Today),
            "mtd" => Some(Self::Mtd),
            "qtd" => Some(Self::Qtd),
            "ytd" => Some(Self::Ytd),
            "all" => Some(Self::All),
            other => other
                .strip_suffix('d')
                .and_then(|days| days.parse::<u16>().ok())
                .filter(|days| (1..=MAX_DAYS).contains(days))
                .map(Self::Days),
        }
    }

    /// A short label: `today`, `14 days`, `month to date`, `all time`.
    pub fn label(self) -> String {
        match self {
            Self::Today => "today".to_owned(),
            Self::Days(1) => "1 day".to_owned(),
            Self::Days(days) => format!("{days} days"),
            Self::Mtd => "month to date".to_owned(),
            Self::Qtd => "quarter to date".to_owned(),
            Self::Ytd => "year to date".to_owned(),
            Self::All => "all time".to_owned(),
        }
    }

    /// What a comparison with the previous period reads as: `vs previous 14 days`.
    pub fn compare_label(self) -> String {
        match self {
            Self::Today => "vs yesterday".to_owned(),
            Self::Days(days) => format!("vs previous {}", Self::Days(days).label()),
            Self::Mtd => "vs last month".to_owned(),
            Self::Qtd => "vs last quarter".to_owned(),
            Self::Ytd => "vs last year".to_owned(),
            Self::All => String::new(),
        }
    }

    /// [`compare_label`](Self::compare_label) in `ctx`'s language, from backroom's own
    /// strings (English when the language has no catalog), for a `localized` widget, whose data
    /// the SPA shows as sent.
    pub fn compare_label_for(self, ctx: &crate::AdminContext) -> String {
        match self {
            Self::Today => ctx.kernel_text("chart.vs_yesterday", None),
            Self::Days(days) => ctx.kernel_text("chart.vs_previous_days", Some(u64::from(days))),
            Self::Mtd => ctx.kernel_text("chart.vs_last_month", None),
            Self::Qtd => ctx.kernel_text("chart.vs_last_quarter", None),
            Self::Ytd => ctx.kernel_text("chart.vs_last_year", None),
            Self::All => String::new(),
        }
    }

    /// `[start, end)` of the current period for `today`, or `None` for `All`.
    pub(crate) fn current(self, today: Date) -> Option<(Date, Date)> {
        let tomorrow = today.tomorrow().ok()?;
        let start = match self {
            Self::Today => today,
            Self::Days(days) => today.checked_sub((i64::from(days) - 1).days()).ok()?,
            Self::Mtd => today.first_of_month(),
            Self::Qtd => quarter_start(today)?,
            Self::Ytd => today.first_of_year(),
            Self::All => return None,
        };
        Some((start, tomorrow))
    }

    /// `[start, end)` of the period before the current one.
    pub(crate) fn previous(self, today: Date) -> Option<(Date, Date)> {
        let (start, end) = self.current(today)?;
        let length = start.until(end).ok()?.get_days();
        let previous_start = match self {
            Self::Today | Self::Days(_) => start.checked_sub(length.days()).ok()?,
            Self::Mtd => start.checked_sub(1.month()).ok()?,
            Self::Qtd => start.checked_sub(3.months()).ok()?,
            Self::Ytd => start.checked_sub(1.year()).ok()?,
            Self::All => return None,
        };
        let previous_end = previous_start.checked_add(length.days()).ok()?.min(start);
        Some((previous_start, previous_end))
    }
}

impl Serialize for Range {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.wire().serialize(serializer)
    }
}

impl JsonSchema for Range {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Range".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A range of whole days on the panel's clock: `today`, `Nd` (the last N days, 1–730), `mtd`, `qtd`, `ytd`, or `all`.",
            "pattern": "^(today|mtd|qtd|ytd|all|[0-9]{1,3}d)$"
        })
    }
}

fn quarter_start(day: Date) -> Option<Date> {
    let month = (day.month() - 1) / 3 * 3 + 1;
    Date::new(day.year(), month, 1).ok()
}

/// What a metric shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What a metric shows (`backroom::metric::MetricKind`).")
)]
#[non_exhaustive]
pub enum MetricKind {
    /// One number (with the previous period's when ranged), a sparkline, or progress to a target.
    #[default]
    #[cfg_attr(feature = "wire-contract", schemars(description = "One number."))]
    Value,
    /// A series by day, week, or month (one per value with `split_by`).
    #[cfg_attr(feature = "wire-contract", schemars(description = "A series over time."))]
    Trend,
    /// Shares per value of an enum or bool column: a donut, or horizontal bars.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Shares per value."))]
    Partition,
}

/// How a trend buckets days. On the wire: `day`, `week`, `month`, `hour`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[non_exhaustive]
pub enum Bucketing {
    /// One point per day.
    #[default]
    #[serde(rename = "day")]
    Daily,
    /// One point per ISO week (keyed by its Monday).
    #[serde(rename = "week")]
    Weekly,
    /// One point per month (keyed by its first day).
    #[serde(rename = "month")]
    Monthly,
    /// One point per UTC hour (keyed `YYYY-MM-DDTHH:00:00Z`), labelled on the panel's clock.
    #[serde(rename = "hour")]
    Hourly,
}

/// A presentation hint for a chart metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChartHint {
    /// Lines (trends).
    Line,
    /// A filled area (trends).
    Area,
    /// Bars (trends).
    Bars,
    /// Stacked bars (split trends).
    StackedBars,
    /// Horizontal bars (partitions).
    Horizontal,
}

/// A metric's definition: data only, so a custom resource can build one too (with
/// `..MetricDef::default()`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MetricDef {
    /// Unique per resource; the label's snake case by default.
    pub name: String,
    /// The card's title.
    pub label: String,
    /// Value, Trend, or Partition.
    pub kind: MetricKind,
    /// The aggregate.
    pub op: AggregateOp,
    /// The aggregated column (`None` for counts).
    pub column: Option<String>,
    /// The date column ranges apply to (a trend's date column).
    pub over: Option<String>,
    /// Narrows the rows.
    pub filter: Option<FilterExpr>,
    /// The selectable ranges.
    pub ranges: Vec<Range>,
    /// The range used when none is asked for.
    pub default_range: Range,
    /// A trend's buckets.
    pub bucket: Bucketing,
    /// Also shown on the dashboard.
    pub dashboard: bool,
    /// Why the definition is invalid, reported at boot. The typed builders set it when a filter
    /// doesn't compile; a hand-built definition leaves it `None`.
    pub invalid: Option<String>,
    /// A trend's `split_by` column, or a partition's column (enum or bool).
    pub split: Option<String>,
    /// A partition keeps its `n` largest slices and folds the rest into "Other".
    pub top: Option<u8>,
    /// A trend compares with the previous period.
    pub compare: bool,
    /// A value metric draws a sparkline over its range.
    pub spark: bool,
    /// A value metric shows progress towards this target.
    pub target: Option<Num>,
    /// Whether more is better.
    pub polarity: Polarity,
    /// A presentation hint.
    pub chart: Option<ChartHint>,
    /// How the values read (inferred when `None`).
    pub format: Option<Format>,
    /// The columns the card spans (its default size when `None`).
    pub span: Option<Span>,
    /// The rows the card spans (its default size when `None`).
    pub rows: Option<u8>,
    /// How often the SPA refreshes the card.
    pub poll: Option<Duration>,
    /// `(filter, column)` pairs: on a board with the select filter, `column IN (values)`.
    pub filter_by: Vec<(String, String)>,
    /// On a board with this dates filter, the metric's period is the filter's.
    pub dates_from: Option<String>,
    /// How long a board caches the metric's value.
    pub cache_for: Option<Duration>,
    /// A trend's or partition's table shows below its chart.
    pub with_table: bool,
    /// On the resource list's strip, the metric reads only the list's rows (its
    /// filters, view, search and trash mode).
    pub sync_list: bool,
    /// A trend's header figures (at most four), computed from its buckets.
    pub summaries: Vec<ChartSummary>,
    /// A trend's header figures also read its incomplete buckets: today, the running hour, week
    /// or month, and a week or month the period starts inside (never one that hasn't started).
    pub include_partial: bool,
}

impl Default for MetricDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            label: String::new(),
            kind: MetricKind::Value,
            op: AggregateOp::Count,
            column: None,
            over: None,
            filter: None,
            ranges: vec![Range::All],
            default_range: Range::All,
            bucket: Bucketing::Daily,
            dashboard: false,
            invalid: None,
            split: None,
            top: None,
            compare: false,
            spark: false,
            target: None,
            polarity: Polarity::HigherIsBetter,
            chart: None,
            format: None,
            span: None,
            rows: None,
            poll: None,
            filter_by: Vec::new(),
            dates_from: None,
            cache_for: None,
            with_table: false,
            sync_list: false,
            summaries: Vec::new(),
            include_partial: false,
        }
    }
}

impl MetricDef {
    /// The columns the metric reads: the aggregated one, the date column, the filter's, and the
    /// split or partition column.
    pub fn columns(&self) -> Vec<String> {
        let mut columns: Vec<String> = self
            .column
            .iter()
            .chain(&self.over)
            .chain(&self.split)
            .cloned()
            .collect();
        if let Some(filter) = &self.filter {
            columns.extend(filter.columns().into_iter().map(str::to_owned));
        }
        columns.sort();
        columns.dedup();
        columns
    }

    /// The card's shape.
    pub fn shape(&self) -> Shape {
        match self.kind {
            MetricKind::Value if self.target.is_some() => Shape::Progress,
            MetricKind::Value => Shape::Value,
            MetricKind::Trend | MetricKind::Partition => Shape::Chart,
        }
    }

    /// A partition's slices after folding ("Empty" and "Other" included).
    fn slice_count(&self, res: &dyn ErasedResource) -> usize {
        let values = self
            .split
            .as_deref()
            .and_then(|column| res.field(column))
            .and_then(split_values)
            .map_or(0, |values| values.len());
        match self.top.map(usize::from) {
            Some(top) if values > top => top + 1,
            _ => values,
        }
    }

    /// The size the card takes when it declares none.
    pub(crate) fn default_size(&self, res: &dyn ErasedResource) -> Size {
        match self.kind {
            MetricKind::Value => Size::new(1, 1),
            MetricKind::Trend if self.split.is_some() => Size::new(2, 3),
            MetricKind::Trend => Size::new(1, 2),
            MetricKind::Partition
                if self.op == AggregateOp::Count
                    && self.chart != Some(ChartHint::Horizontal)
                    && self.slice_count(res) <= 6 =>
            {
                Size::new(1, 2)
            }
            MetricKind::Partition => Size::new(2, 3),
        }
    }

    /// The card's size and whether its span was declared (a declared span is checked against the
    /// columns; a default one is clamped).
    pub(crate) fn size(&self, res: &dyn ErasedResource) -> (Size, bool) {
        let default = self.default_size(res);
        (
            Size::of(self.span.unwrap_or(default.span), self.rows.unwrap_or(default.rows)),
            self.span.is_some(),
        )
    }
}

fn snake(label: &str) -> String {
    let mut out = String::new();
    for word in label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push('_');
        }
        out.push_str(&word.to_lowercase());
    }
    out
}

/// A typed metric over model `M`, for a resource file's `metrics()`.
pub struct Metric<M> {
    def: MetricDef,
    ranges_set: bool,
    default_set: bool,
    _model: PhantomData<fn() -> M>,
}

impl<M> Metric<M> {
    fn new(label: &str, kind: MetricKind, op: AggregateOp, column: Option<&'static str>) -> Self {
        Self {
            def: MetricDef {
                name: snake(label),
                label: label.to_owned(),
                kind,
                op,
                column: column.map(str::to_owned),
                ..MetricDef::default()
            },
            ranges_set: false,
            default_set: false,
            _model: PhantomData,
        }
    }

    /// Counts rows.
    pub fn count(label: &str) -> Self {
        Self::new(label, MetricKind::Value, AggregateOp::Count, None)
    }

    /// Sums `column`.
    pub fn sum<T>(label: &str, column: Column<M, T>) -> Self {
        Self::new(label, MetricKind::Value, AggregateOp::Sum, Some(column.name()))
    }

    /// Averages `column`'s non-null values.
    pub fn avg<T>(label: &str, column: Column<M, T>) -> Self {
        Self::new(label, MetricKind::Value, AggregateOp::Avg, Some(column.name()))
    }

    /// How many distinct values `column` holds (any column but JSON storage).
    pub fn count_distinct<T>(label: &str, column: Column<M, T>) -> Self {
        Self::new(
            label,
            MetricKind::Value,
            AggregateOp::CountDistinct,
            Some(column.name()),
        )
    }

    /// The smallest value of `column`.
    pub fn min<T>(label: &str, column: Column<M, T>) -> Self {
        Self::new(label, MetricKind::Value, AggregateOp::Min, Some(column.name()))
    }

    /// The largest value of `column`.
    pub fn max<T>(label: &str, column: Column<M, T>) -> Self {
        Self::new(label, MetricKind::Value, AggregateOp::Max, Some(column.name()))
    }

    /// Counts rows per day of `date` (see [`sum_of`](Self::sum_of), [`avg_of`](Self::avg_of)).
    pub fn trend<T>(label: &str, date: Column<M, T>) -> Self {
        let mut metric = Self::new(label, MetricKind::Trend, AggregateOp::Count, None);
        metric.def.over = Some(date.name().to_owned());
        metric
    }

    /// Counts rows per value of the enum or bool `column` (see [`sum_of`](Self::sum_of)): a donut
    /// with 6 slices or fewer, none negative; horizontal bars otherwise.
    pub fn partition<T>(label: &str, column: Column<M, T>) -> Self {
        let mut metric = Self::new(label, MetricKind::Partition, AggregateOp::Count, None);
        metric.def.split = Some(column.name().to_owned());
        metric
    }

    /// A trend or partition of `column`'s sum.
    #[must_use]
    pub fn sum_of<T>(mut self, column: Column<M, T>) -> Self {
        self.def.op = AggregateOp::Sum;
        self.def.column = Some(column.name().to_owned());
        self
    }

    /// A trend or partition of how many distinct values `column` holds per bucket or
    /// slice (any column but JSON storage).
    #[must_use]
    pub fn distinct_of<T>(mut self, column: Column<M, T>) -> Self {
        self.def.op = AggregateOp::CountDistinct;
        self.def.column = Some(column.name().to_owned());
        self
    }

    /// A trend of `column`'s average per bucket.
    #[must_use]
    pub fn avg_of<T>(mut self, column: Column<M, T>) -> Self {
        self.def.op = AggregateOp::Avg;
        self.def.column = Some(column.name().to_owned());
        self
    }

    /// The date column a value metric's or a partition's ranges apply to.
    #[must_use]
    pub fn over<T>(mut self, date: Column<M, T>) -> Self {
        self.def.over = Some(date.name().to_owned());
        self
    }

    /// Narrows the rows.
    #[must_use]
    pub fn filter(mut self, filter: Clause<M>) -> Self {
        match filter.into_expr() {
            Ok(expr) => self.def.filter = Some(expr),
            Err(error) => self.def.invalid = Some(error),
        }
        self
    }

    /// The selectable ranges (the first is the default unless [`default_range`](Self::default_range)
    /// says otherwise).
    #[must_use]
    pub fn ranges(mut self, ranges: impl IntoIterator<Item = Range>) -> Self {
        self.def.ranges = ranges.into_iter().collect();
        self.ranges_set = true;
        self
    }

    /// The range used when none is asked for.
    #[must_use]
    pub fn default_range(mut self, range: Range) -> Self {
        self.def.default_range = range;
        self.default_set = true;
        self
    }

    /// One point per day (the default).
    #[must_use]
    pub const fn daily(mut self) -> Self {
        self.def.bucket = Bucketing::Daily;
        self
    }

    /// One point per ISO week.
    #[must_use]
    pub const fn weekly(mut self) -> Self {
        self.def.bucket = Bucketing::Weekly;
        self
    }

    /// One point per month.
    #[must_use]
    pub const fn monthly(mut self) -> Self {
        self.def.bucket = Bucketing::Monthly;
        self
    }

    /// One point per hour (UTC hours, labelled on the panel's clock). The date column
    /// must be a timestamp, and every range at most 31 days (`today`, `Nd` up to `31d`, `mtd`).
    #[must_use]
    pub const fn hourly(mut self) -> Self {
        self.def.bucket = Bucketing::Hourly;
        self
    }

    /// One series per value of the enum or bool `column` ("Empty" too when it's nullable), drawn
    /// as stacked bars. One query per value.
    #[must_use]
    pub fn split_by<T>(mut self, column: Column<M, T>) -> Self {
        self.def.split = Some(column.name().to_owned());
        self
    }

    /// A partition keeps its `n` largest slices (2–12) and folds the rest into "Other".
    #[must_use]
    pub const fn top(mut self, n: u8) -> Self {
        self.def.top = Some(n);
        self
    }

    /// A ranged trend also draws the previous period (dashed), with its total and the change.
    #[must_use]
    pub const fn compare_previous(mut self) -> Self {
        self.def.compare = true;
        self
    }

    /// A trend or partition shows its table below the chart.
    #[must_use]
    pub const fn with_table(mut self) -> Self {
        self.def.with_table = true;
        self
    }

    /// A trend's header figures: one to four [`ChartSummary`]s, such as
    /// `.summary((ChartSummary::total(), ChartSummary::avg(), ChartSummary::max()))`. The total is
    /// the period's; the others read the buckets that are complete (not today, the running hour,
    /// week or month, nor a week or month the period starts inside), unless none of those has a
    /// value or [`include_partial`](Self::include_partial) says otherwise. A later call replaces
    /// an earlier one.
    ///
    /// An average trend's `avg()` is its own average over the period (weighted by its rows,
    /// as its header shows without summaries), and it has no `total()`.
    #[must_use]
    pub fn summary(mut self, summaries: impl IntoChartSummaries) -> Self {
        self.def.summaries = summaries.into_chart_summaries();
        self
    }

    /// A trend's [`summary`](Self::summary) figures also read the buckets still running (today,
    /// this hour, week or month) and a week or month the period starts inside, though never one
    /// that hasn't started yet.
    #[must_use]
    pub const fn include_partial(mut self) -> Self {
        self.def.include_partial = true;
        self
    }

    /// A ranged value metric draws a sparkline of the same aggregate over its range.
    #[must_use]
    pub const fn spark(mut self) -> Self {
        self.def.spark = true;
        self
    }

    /// A value metric shows progress towards `target` (above zero).
    #[must_use]
    pub fn target(mut self, target: impl Into<Num>) -> Self {
        self.def.target = Some(target.into());
        self
    }

    /// A lower value is better: colours the change and the progress.
    #[must_use]
    pub const fn lower_is_better(mut self) -> Self {
        self.def.polarity = Polarity::LowerIsBetter;
        self
    }

    /// Draws a trend as lines.
    #[must_use]
    pub const fn line(mut self) -> Self {
        self.def.chart = Some(ChartHint::Line);
        self
    }

    /// Draws a trend as a filled area.
    #[must_use]
    pub const fn area(mut self) -> Self {
        self.def.chart = Some(ChartHint::Area);
        self
    }

    /// Draws a trend as bars.
    #[must_use]
    pub const fn bars(mut self) -> Self {
        self.def.chart = Some(ChartHint::Bars);
        self
    }

    /// Draws a split trend as stacked bars (its default).
    #[must_use]
    pub const fn stacked_bars(mut self) -> Self {
        self.def.chart = Some(ChartHint::StackedBars);
        self
    }

    /// Draws a partition as horizontal bars.
    #[must_use]
    pub const fn horizontal(mut self) -> Self {
        self.def.chart = Some(ChartHint::Horizontal);
        self
    }

    /// How the values read (inferred from the column and the operation otherwise).
    #[must_use]
    pub fn format(mut self, format: Format) -> Self {
        self.def.format = Some(format);
        self
    }

    /// The columns the card spans: a number, or [`Full`](crate::layout::Full).
    #[must_use]
    pub fn span(mut self, span: impl Into<Span>) -> Self {
        self.def.span = Some(span.into());
        self
    }

    /// The rows the card spans (1–12).
    #[must_use]
    pub const fn rows(mut self, rows: u8) -> Self {
        self.def.rows = Some(rows);
        self
    }

    /// Refreshes the card in the SPA every `interval` (at least 5 s).
    #[must_use]
    pub const fn poll(mut self, interval: Duration) -> Self {
        self.def.poll = Some(interval);
        self
    }

    /// On a board with the select filter `name`, only rows whose `column` is one of the
    /// chosen values (an enum, string, integer or bool column).
    #[must_use]
    pub fn filter_by<T>(mut self, name: &str, column: Column<M, T>) -> Self {
        self.def.filter_by.push((name.to_owned(), column.name().to_owned()));
        self
    }

    /// On a board with the dates filter `name`, the metric's period is the filter's (its
    /// range select goes away).
    #[must_use]
    pub fn dates_from(mut self, name: &str) -> Self {
        self.def.dates_from = Some(name.to_owned());
        self
    }

    /// How long a board caches the metric's value (5 s to 24 h).
    #[must_use]
    pub const fn cache_for(mut self, duration: Duration) -> Self {
        self.def.cache_for = Some(duration);
        self
    }

    /// On the resource list, reads only the list's rows: its filters, view, search and
    /// trash mode (the metric strip passes them; elsewhere the metric reads its whole scope).
    #[must_use]
    pub const fn sync_list(mut self) -> Self {
        self.def.sync_list = true;
        self
    }

    /// Also shows the metric on the dashboard.
    #[must_use]
    pub const fn on_dashboard(mut self) -> Self {
        self.def.dashboard = true;
        self
    }

    /// Names the metric (by default the label's snake case).
    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        self.def.name = name.to_owned();
        self
    }

    /// The finished definition: unranged value metrics and partitions are all-time; others
    /// default to 30 days. The default range is the first range unless one was set (boot rejects
    /// one that isn't among the ranges).
    pub fn into_def(self) -> MetricDef {
        let mut def = self.def;
        // An hourly trend's window is bounded by the ranges it declares, so
        // it gets no 30-day default.
        if def.bucket == Bucketing::Hourly && !self.ranges_set && def.invalid.is_none() {
            def.invalid = Some(
                "an hourly trend declares its ranges (at most 31 days each), such as `.ranges([Range::Today, Range::Days(7)])`"
                    .to_owned(),
            );
        }
        if !self.ranges_set {
            def.ranges = if matches!(def.kind, MetricKind::Value | MetricKind::Partition) && def.over.is_none() {
                vec![Range::All]
            } else {
                vec![Range::Days(30)]
            };
        }
        if !self.default_set {
            def.default_range = def.ranges.first().copied().unwrap_or(Range::All);
        }
        def
    }
}

/// A resource file's metrics over model `M`: `metrics![Metric::count("Drafts"), ..]`.
pub struct Metrics<M> {
    list: Vec<MetricDef>,
    _model: PhantomData<fn() -> M>,
}

impl<M> Default for Metrics<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> Metrics<M> {
    /// No metrics.
    pub const fn new() -> Self {
        Self {
            list: Vec::new(),
            _model: PhantomData,
        }
    }

    /// Adds a metric.
    #[must_use]
    pub fn with(mut self, metric: Metric<M>) -> Self {
        self.list.push(metric.into_def());
        self
    }

    /// The definitions.
    pub fn into_defs(self) -> Vec<MetricDef> {
        self.list
    }
}
