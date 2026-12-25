//! Chart data: its form, axes, series and buckets.

use super::*;

/// A chart's form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChartKind {
    /// Lines.
    Line,
    /// Filled areas.
    Area,
    /// Bars.
    Bar,
    /// A donut of one series.
    Donut,
    /// Dots on two numeric axes.
    Scatter,
}

/// What a chart's x axis shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum XAxis {
    /// Civil dates on the panel's clock, one per bucket.
    Date {
        /// The bucket each category starts.
        bucket: Bucketing,
    },
    /// UTC instants (`2026-12-07T14:00:00Z`), one per bucket, labelled on the panel's clock.
    Instant {
        /// The bucket each category starts.
        bucket: Bucketing,
    },
    /// Labels.
    Category,
    /// Numbers: each point carries its own `x`, read as [`ChartData::x_format`].
    Number,
}

/// What [`ChartData::total`] stands for when it isn't a sum or a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TotalKind {
    /// The period's average (an average trend's, weighted by its rows): every surface names it
    /// "Avg", not "Total".
    Average,
}

/// One point of a scatter series.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ScatterPoint {
    /// Its x value.
    pub x: Num,
    /// Its y value.
    pub y: Num,
    /// What the point is (a product's name), shown in its tooltip and the table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl ScatterPoint {
    /// The point (`x`, `y`).
    pub fn new(x: impl Into<Num>, y: impl Into<Num>) -> Self {
        Self {
            x: x.into(),
            y: y.into(),
            label: None,
        }
    }

    /// What the point is.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// One series of a chart: values aligned with the categories.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Series {
    /// Stable key.
    pub key: String,
    /// Label (legend, tooltip, table).
    pub label: String,
    /// One value per category; `None` is a gap.
    pub values: Vec<Option<Num>>,
    /// A status tone for the series (never a fallback colour).
    pub tone: Option<Tone>,
    /// The series starts hidden (the legend still shows it).
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// A scatter series' points (`values` is then empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<ScatterPoint>,
}

impl Series {
    /// A series named `label`; [`ChartData::with_series`] gives it the next key unless
    /// [`key`](Self::key) set one.
    pub fn new<V: Into<Option<Num>>>(label: impl Into<String>, values: impl IntoIterator<Item = V>) -> Self {
        Self {
            key: String::new(),
            label: label.into(),
            values: values.into_iter().map(Into::into).collect(),
            tone: None,
            hidden: false,
            points: Vec::new(),
        }
    }

    /// A scatter series named `label`.
    pub fn points(label: impl Into<String>, points: impl IntoIterator<Item = ScatterPoint>) -> Self {
        Self {
            key: String::new(),
            label: label.into(),
            values: Vec::new(),
            tone: None,
            hidden: false,
            points: points.into_iter().collect(),
        }
    }

    /// Its stable key.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    /// Its status tone.
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// Starts hidden.
    #[must_use]
    pub const fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
}

/// A chart: columnar series over categories.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ChartData {
    /// The form.
    pub chart: ChartKind,
    /// Bars stack.
    pub stacked: bool,
    /// Bars run horizontally.
    pub horizontal: bool,
    /// The x axis.
    pub x: XAxis,
    /// Civil dates (`2026-12-01`) or labels.
    pub categories: Vec<String>,
    /// The series.
    pub series: Vec<Series>,
    /// How the values read.
    pub format: Format,
    /// The total over the categories.
    pub total: Option<Num>,
    /// What `total` stands for when it isn't a sum or a count (absent for those).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_kind: Option<TotalKind>,
    /// The previous period: `values` aligned with the categories draw as a dashed overlay.
    pub compare: Option<Compare>,
    /// Up to four header figures (they replace `total` in the header).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<ChartStat>,
    /// The chart's table shows below it (never on a sparkline).
    #[serde(default, skip_serializing_if = "is_false")]
    pub with_table: bool,
    /// A line over stacked bars at each category's total.
    #[serde(default, skip_serializing_if = "is_false")]
    pub total_line: bool,
    /// Each category's exact total over every series, hidden ones included (null where every
    /// series is a gap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<Vec<Option<Num>>>,
    /// A tone per category, when the categories are a badged field's values: a donut's slices wear
    /// the badges' colours. Empty for any other chart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tones: Vec<Option<Tone>>,
    /// How a number x axis reads (a scatter's); `format` is the y axis's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_format: Option<Format>,
    /// The x axis' name (a scatter's tooltip and table).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_label: Option<String>,
    /// The y axis' name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_label: Option<String>,
    /// `hide` arguments that matched no series (refused when the item is checked).
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) unmatched_hides: Vec<String>,
    /// `exclude_last_bucket()` was called: the last bucket is still running.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) exclude_last: bool,
    /// `summarize()` (or `summarize_series()`) was called; its figures are in `stats`.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) summarized: bool,
    /// Why the summaries couldn't be computed (refused when the item is checked). The builders
    /// compute them at once, so every path that shows a chart sees its figures, and this is all
    /// that's left to check.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) summary_error: Option<String>,
}

/// One figure in a chart's header, such as "Average 12.4".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ChartStat {
    /// What it is.
    pub label: String,
    /// The value; `None` shows "—".
    pub value: Option<Num>,
    /// How it reads.
    pub format: Format,
    /// Its tone.
    pub tone: Option<Tone>,
}

impl ChartStat {
    /// `value` labelled `label`, read as `format`.
    pub fn new(label: impl Into<String>, value: impl Into<Option<Num>>, format: Format) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            format,
            tone: None,
        }
    }

    /// A tone.
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }
}

/// The scoped reader's buckets: one value per bucket over a period, oldest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Buckets {
    /// How days are bucketed.
    pub bucket: Bucketing,
    /// The first day of each bucket.
    pub days: Vec<String>,
    /// One value per bucket (zero for empty count and sum buckets, `None` for empty averages).
    pub values: Vec<Option<Num>>,
    /// The total over the period (the overall average for averages).
    pub total: Option<Num>,
}

impl ChartData {
    fn new(chart: ChartKind) -> Self {
        Self {
            chart,
            stacked: false,
            horizontal: false,
            x: XAxis::Category,
            categories: Vec::new(),
            series: Vec::new(),
            format: Format::number(),
            total: None,
            total_kind: None,
            compare: None,
            stats: Vec::new(),
            with_table: false,
            total_line: false,
            totals: None,
            tones: Vec::new(),
            x_format: None,
            x_label: None,
            y_label: None,
            unmatched_hides: Vec::new(),
            exclude_last: false,
            summarized: false,
            summary_error: None,
        }
    }

    /// One tone per category (none at all when no category has one).
    pub(crate) fn tones(mut self, tones: Vec<Option<Tone>>) -> Self {
        self.tones = if tones.iter().any(Option::is_some) {
            tones
        } else {
            Vec::new()
        };
        self
    }

    /// A filled area.
    pub fn area() -> Self {
        Self::new(ChartKind::Area)
    }

    /// Lines.
    pub fn line() -> Self {
        Self::new(ChartKind::Line)
    }

    /// Bars.
    pub fn bars() -> Self {
        Self::new(ChartKind::Bar)
    }

    /// A donut (exactly one series, no negative values).
    pub fn donut() -> Self {
        Self::new(ChartKind::Donut)
    }

    /// A scatter chart of [`Series::points`] series (at most 1,000 points in all):
    /// [`x_format`](Self::x_format) reads the x axis, [`format`](Self::format) the y axis.
    pub fn scatter() -> Self {
        let mut chart = Self::new(ChartKind::Scatter);
        chart.x = XAxis::Number;
        chart
    }

    /// How a scatter's x axis reads (a plain number without it, whatever the y axis's format).
    #[must_use]
    pub fn x_format(mut self, format: Format) -> Self {
        self.x_format = Some(format);
        self
    }

    /// The x axis' name.
    #[must_use]
    pub fn x_label(mut self, label: impl Into<String>) -> Self {
        self.x_label = Some(label.into());
        self
    }

    /// The y axis' name.
    #[must_use]
    pub fn y_label(mut self, label: impl Into<String>) -> Self {
        self.y_label = Some(label.into());
        self
    }

    fn dates(mut self, bucket: Bucketing, days: impl IntoIterator<Item = Date>) -> Self {
        self.x = XAxis::Date { bucket };
        self.categories = days.into_iter().map(|day| day.to_string()).collect();
        self
    }

    /// One category per day.
    #[must_use]
    pub fn days(self, days: impl IntoIterator<Item = Date>) -> Self {
        self.dates(Bucketing::Daily, days)
    }

    /// One category per week (each its Monday).
    #[must_use]
    pub fn weeks(self, mondays: impl IntoIterator<Item = Date>) -> Self {
        self.dates(Bucketing::Weekly, mondays)
    }

    /// One category per month (each its first day).
    #[must_use]
    pub fn months(self, firsts: impl IntoIterator<Item = Date>) -> Self {
        self.dates(Bucketing::Monthly, firsts)
    }

    /// Category labels.
    #[must_use]
    pub fn categories<S: Into<String>>(mut self, labels: impl IntoIterator<Item = S>) -> Self {
        self.x = XAxis::Category;
        self.categories = labels.into_iter().map(Into::into).collect();
        self
    }

    /// Adds a series named `label`.
    #[must_use]
    pub fn series<V: Into<Option<Num>>>(
        mut self,
        label: impl Into<String>,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        let label = label.into();
        self.series.push(Series {
            key: format!("s{}", self.series.len() + 1),
            label,
            values: values.into_iter().map(Into::into).collect(),
            tone: None,
            hidden: false,
            points: Vec::new(),
        });
        self
    }

    /// Adds `series`, keyed `sN` (its position) unless it has a key.
    #[must_use]
    pub fn with_series(mut self, mut series: Series) -> Self {
        if series.key.is_empty() {
            series.key = format!("s{}", self.series.len() + 1);
        }
        self.series.push(series);
        self
    }

    /// Starts every series whose key or label is `label_or_key` hidden. Call it after
    /// adding the series: one that matches none fails the item, so a typo can't show everything.
    #[must_use]
    pub fn hide(mut self, label_or_key: impl AsRef<str>) -> Self {
        let wanted = label_or_key.as_ref();
        let mut matched = false;
        for series in &mut self.series {
            if series.key == wanted || series.label == wanted {
                series.hidden = true;
                matched = true;
            }
        }
        if !matched {
            self.unmatched_hides.push(wanted.to_owned());
        }
        self
    }

    /// Draws each category's total as a line over stacked bars (a stacked bar chart of
    /// at least two series).
    #[must_use]
    pub const fn show_total_line(mut self) -> Self {
        self.total_line = true;
        self
    }

    /// Fills `totals` for a total line, exactly (floats add as floats).
    pub(crate) fn fill_totals(&mut self) -> Result<(), String> {
        if !self.total_line || self.chart == ChartKind::Scatter {
            self.totals = None;
            return Ok(());
        }
        let mut totals = Vec::with_capacity(self.categories.len());
        for index in 0..self.categories.len() {
            let mut total: Option<Num> = None;
            for value in self
                .series
                .iter()
                .filter_map(|series| series.values.get(index)?.as_ref())
            {
                total = Some(match total {
                    None => value.clone(),
                    Some(sum) if matches!(sum, Num::Float(_)) || matches!(value, Num::Float(_)) => {
                        Num::Float(sum.as_f64() + value.as_f64())
                    }
                    Some(sum) => exact_sum(&sum, value).ok_or("a total is too large to show exactly")?,
                });
            }
            totals.push(total);
        }
        self.totals = Some(totals);
        Ok(())
    }

    /// The scoped reader's buckets as the x axis, the categories, one series named `label`, and
    /// the total.
    #[must_use]
    pub fn buckets(mut self, label: impl Into<String>, buckets: Buckets) -> Self {
        self.x = if buckets.bucket == Bucketing::Hourly {
            XAxis::Instant { bucket: buckets.bucket }
        } else {
            XAxis::Date { bucket: buckets.bucket }
        };
        self.categories = buckets.days;
        self.total = buckets.total;
        self.series(label, buckets.values)
    }

    /// How the values read.
    #[must_use]
    pub fn format(mut self, format: Format) -> Self {
        self.format = format;
        self
    }

    /// Stacks the bars.
    #[must_use]
    pub const fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// Horizontal bars.
    #[must_use]
    pub const fn horizontal(mut self) -> Self {
        self.horizontal = true;
        self
    }

    /// Shows the chart's table below it.
    #[must_use]
    pub const fn with_table(mut self) -> Self {
        self.with_table = true;
        self
    }

    /// The total shown in the header.
    #[must_use]
    pub fn total(mut self, total: impl Into<Option<Num>>) -> Self {
        self.total = total.into();
        self
    }

    /// Adds a header figure (at most four; they replace the total in the header).
    #[must_use]
    pub fn stat(mut self, label: impl Into<String>, value: impl Into<Option<Num>>, format: Format) -> Self {
        self.stats.push(ChartStat::new(label, value, format));
        self
    }

    /// Adds a header figure built with [`ChartStat`] (for a tone).
    #[must_use]
    pub fn chart_stat(mut self, stat: ChartStat) -> Self {
        self.stats.push(stat);
        self
    }

    /// The header's total is the period's average, not a sum or a count: every surface names it
    /// "Avg". Call it before [`summarize`](Self::summarize).
    #[must_use]
    pub fn average_total(mut self, total: impl Into<Option<Num>>) -> Self {
        if self.summarized {
            self.keep_problem("call average_total() before summarize()");
        }
        self.total = total.into();
        self.total_kind = Some(TotalKind::Average);
        self
    }

    /// The last category is still running (today, this week): [`summarize`](Self::summarize)
    /// leaves it out of the average, median, min, max and percentiles (the total still counts
    /// it), unless it is the only bucket with a value. Call it before `summarize`.
    #[must_use]
    pub fn exclude_last_bucket(mut self) -> Self {
        if self.summarized {
            self.keep_problem("call exclude_last_bucket() before summarize()");
        }
        self.exclude_last = true;
        self
    }

    /// Adds header figures computed from the chart's buckets: one to four [`ChartSummary`]s,
    /// such as `(ChartSummary::total(), ChartSummary::avg(), ChartSummary::p(95))`. Call it once,
    /// after adding the series: a one-series chart reads its series, stacked bars or areas each
    /// category's sum over every series (hidden ones too); several unstacked series need
    /// [`summarize_series`](Self::summarize_series). The figures join any [`stat`](Self::stat)
    /// ones (four in all at most).
    #[must_use]
    pub fn summarize(mut self, summaries: impl IntoChartSummaries) -> Self {
        self.summarize_from(None, &summaries.into_chart_summaries());
        self
    }

    /// [`summarize`](Self::summarize) over the one series keyed `key` (its total is that series'
    /// sum).
    #[must_use]
    pub fn summarize_series(mut self, key: impl Into<String>, summaries: impl IntoChartSummaries) -> Self {
        self.summarize_from(Some(&key.into()), &summaries.into_chart_summaries());
        self
    }

    /// Keeps the first problem the builders ran into, for [`validate`](Self::validate).
    fn keep_problem(&mut self, problem: impl Into<String>) {
        if self.summary_error.is_none() {
            self.summary_error = Some(problem.into());
        }
    }

    fn summarize_from(&mut self, key: Option<&str>, summaries: &[ChartSummary]) {
        if self.summarized {
            self.keep_problem("summarize() can only be called once");
            return;
        }
        self.summarized = true;
        // Computed apart and added whole, so a refused summary leaves no partial figures.
        match self.summary_stats(key, summaries) {
            Ok(stats) => self.stats.extend(stats),
            Err(problem) => self.keep_problem(problem),
        }
    }

    fn summary_stats(&self, key: Option<&str>, summaries: &[ChartSummary]) -> Result<Vec<ChartStat>, String> {
        validate_summaries(summaries)?;
        match self.chart {
            ChartKind::Donut => return Err("a donut shows its total in the ring".to_owned()),
            ChartKind::Scatter => return Err("a scatter chart can't use summarize(); add stat() directly".to_owned()),
            _ => {}
        }
        if self.series.is_empty() {
            return Err("call summarize() after adding series".to_owned());
        }
        for series in &self.series {
            if series.values.len() != self.categories.len() {
                return Err(format!("series `{}` doesn't have one value per category", series.label));
            }
            series.values.iter().flatten().try_for_each(Num::validate)?;
        }
        let average = self.total_kind == Some(TotalKind::Average);
        let (values, period) = match key {
            Some(key) => {
                let mut matched = self.series.iter().filter(|series| series.key == key);
                let series = matched
                    .next()
                    .ok_or_else(|| format!("summarize_series(`{key}`) matches no series"))?;
                if matched.next().is_some() {
                    return Err(format!("summarize_series(`{key}`) matches more than one series"));
                }
                let period = if average {
                    PeriodFigure::AverageBuckets
                } else {
                    PeriodFigure::Buckets
                };
                (series.values.clone(), period)
            }
            None => {
                let values = if self.series.len() == 1 {
                    self.series[0].values.clone()
                } else if self.stacked && self.chart != ChartKind::Line {
                    stacked_values(&self.series, self.categories.len())?
                } else {
                    return Err("a multi-series chart needs summarize_series(key, ...) unless stacked".to_owned());
                };
                let period = if average {
                    PeriodFigure::Average(self.total.as_ref())
                } else {
                    PeriodFigure::Buckets
                };
                (values, period)
            }
        };
        let settled = match values.split_last() {
            Some((_, before)) if self.exclude_last && any_value(before) => before,
            _ => &values[..],
        };
        figures(summaries, &values, settled, period, &self.format)
    }

    pub(super) fn validate(&self, spark: bool) -> Result<(), String> {
        // First, so a scatter or a sparkline reports a misused summary too.
        if let Some(problem) = &self.summary_error {
            return Err(problem.clone());
        }
        if self.exclude_last && !self.summarized {
            return Err("exclude_last_bucket() requires summarize()".to_owned());
        }
        if spark && self.summarized {
            return Err("a sparkline has no header figures".to_owned());
        }
        self.format.validate()?;
        if let Some(wanted) = self.unmatched_hides.first() {
            return Err(format!("hide(`{wanted}`) matches no series"));
        }
        if self.total_line && (self.chart != ChartKind::Bar || !self.stacked || self.series.len() < 2) {
            return Err("a total line needs stacked bars of at least two series".to_owned());
        }
        if let Some(totals) = &self.totals {
            if totals.len() != self.categories.len() {
                return Err("the totals don't have one value per category".to_owned());
            }
            totals.iter().flatten().try_for_each(Num::validate)?;
        }
        if self.series.is_empty() || self.series.len() > 8 {
            return Err("a chart has 1 to 8 series".to_owned());
        }
        if (self.chart == ChartKind::Scatter) != (self.x == XAxis::Number) {
            return Err("a scatter chart, and only a scatter chart, has a number x axis".to_owned());
        }
        if let Some(format) = &self.x_format {
            if self.x != XAxis::Number {
                return Err("only a number x axis has an x format".to_owned());
            }
            format.validate()?;
        }
        if self.chart == ChartKind::Scatter {
            return self.validate_scatter(spark);
        }
        if self.series.iter().any(|series| !series.points.is_empty()) {
            return Err("only a scatter chart's series have points".to_owned());
        }
        if self.categories.len() > 1000 {
            return Err("a chart has at most 1,000 categories".to_owned());
        }
        for series in &self.series {
            if series.values.len() != self.categories.len() {
                return Err(format!("series `{}` doesn't have one value per category", series.label));
            }
            series.values.iter().flatten().try_for_each(Num::validate)?;
        }
        if let Some(total) = &self.total {
            total.validate()?;
        }
        if let Some(compare) = &self.compare {
            compare_valid(compare)?;
            if let Some(values) = &compare.values {
                if values.len() != self.categories.len() {
                    return Err("the comparison doesn't have one value per category".to_owned());
                }
                values.iter().flatten().try_for_each(Num::validate)?;
            }
        }
        if !self.tones.is_empty() && self.tones.len() != self.categories.len() {
            return Err("the tones don't have one entry per category".to_owned());
        }
        if self.chart == ChartKind::Donut {
            if self.series.len() != 1 {
                return Err("a donut has exactly one series".to_owned());
            }
            if self.categories.len() > 12 {
                return Err("a donut has at most 12 slices".to_owned());
            }
            if self.series[0].values.iter().flatten().any(Num::is_negative) {
                return Err("a donut can't show a negative value".to_owned());
            }
        }
        if spark && (self.chart != ChartKind::Line || self.series.len() != 1) {
            return Err("a sparkline is a one-series line chart".to_owned());
        }
        if spark && !self.stats.is_empty() {
            return Err("a sparkline has no header figures".to_owned());
        }
        if spark && self.with_table {
            return Err("a sparkline has no table".to_owned());
        }
        self.validate_stats()
    }

    fn validate_stats(&self) -> Result<(), String> {
        if self.stats.len() > 4 {
            return Err("a chart has at most 4 header figures".to_owned());
        }
        for stat in &self.stats {
            stat.format.validate()?;
            if let Some(value) = &stat.value {
                value.validate()?;
            }
        }
        Ok(())
    }

    /// A scatter's own rules: points only, at most 1,000 of them, and none of the category
    /// charts' extras.
    fn validate_scatter(&self, spark: bool) -> Result<(), String> {
        if spark {
            return Err("a sparkline is a one-series line chart".to_owned());
        }
        if !self.categories.is_empty() {
            return Err("a scatter chart has no categories; give its series points".to_owned());
        }
        let refused = [
            (self.stacked, "stacked"),
            (self.horizontal, "horizontal"),
            (self.total_line, "a total line"),
            (self.total.is_some(), "a total"),
            (self.total_kind.is_some(), "a total kind"),
            (self.totals.is_some(), "totals"),
            (!self.tones.is_empty(), "tones"),
            (self.compare.is_some(), "a comparison"),
        ];
        if let Some((_, what)) = refused.iter().find(|(set, _)| *set) {
            return Err(format!("a scatter chart can't have {what}"));
        }
        let mut count = 0;
        for series in &self.series {
            if !series.values.is_empty() {
                return Err(format!("scatter series `{}` has values; give it points", series.label));
            }
            count += series.points.len();
            for point in &series.points {
                point.x.validate()?;
                point.y.validate()?;
            }
        }
        if count > 1000 {
            return Err("a scatter chart has at most 1,000 points".to_owned());
        }
        self.validate_stats()
    }
}

pub(super) fn compare_valid(compare: &Compare) -> Result<(), String> {
    if let Some(value) = &compare.value {
        value.validate()?;
    }
    if compare.change.is_some_and(|change| !change.is_finite()) {
        return Err("a change isn't finite".to_owned());
    }
    Ok(())
}
