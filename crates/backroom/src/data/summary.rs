//! A chart's header summaries: its total, and the average, median, smallest, largest or a
//! percentile of its buckets, computed exactly from the buckets the chart already has (no query).

use super::*;

/// A header figure computed from a chart's buckets: [`total`](Self::total),
/// [`avg`](Self::avg), [`median`](Self::median), [`min`](Self::min), [`max`](Self::max) or a
/// percentile ([`p`](Self::p)).
///
/// A chart's total is the whole period's figure (its sum, count, or distinct count). The others
/// read the chart's buckets, one value per day, week, month or hour, so `max()` is the busiest
/// bucket, not the largest row. (A list column's footer, [`SummaryOp`](crate::SummaryOp), reads
/// rows instead.)
///
/// ```
/// use backroom::data::ChartSummary;
/// use backroom::Tone;
///
/// let peak = ChartSummary::max().label("Peak day").tone(Tone::Positive);
/// let p95 = ChartSummary::p(95);
/// let p99_5 = ChartSummary::p(99.5);
/// # let _ = (peak, p95, p99_5);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSummary {
    pub(crate) kind: SummaryKind,
    pub(crate) label: Option<String>,
    pub(crate) tone: Option<Tone>,
    pub(crate) format: Option<Format>,
}

/// What a [`ChartSummary`] computes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SummaryKind {
    Total,
    Avg,
    Median,
    Min,
    Max,
    Percentile(f64),
}

/// The basis points (hundredths of a percent) the median reads.
const MEDIAN: u32 = 5000;

impl ChartSummary {
    const fn of(kind: SummaryKind) -> Self {
        Self {
            kind,
            label: None,
            tone: None,
            format: None,
        }
    }

    /// The period's total: its sum or count (a distinct count over the whole period, not the sum
    /// of the buckets'). Labelled "Total".
    pub const fn total() -> Self {
        Self::of(SummaryKind::Total)
    }

    /// The average bucket (an average trend's own average, weighted by its rows). Labelled "Avg".
    pub const fn avg() -> Self {
        Self::of(SummaryKind::Avg)
    }

    /// The median bucket. Labelled "Median".
    pub const fn median() -> Self {
        Self::of(SummaryKind::Median)
    }

    /// The smallest bucket. Labelled "Min".
    pub const fn min() -> Self {
        Self::of(SummaryKind::Min)
    }

    /// The largest bucket. Labelled "Max".
    pub const fn max() -> Self {
        Self::of(SummaryKind::Max)
    }

    /// The `p`th percentile of the buckets (`0.01` to `99.99`, with at most two decimal places),
    /// interpolated between the two nearest buckets as spreadsheets do. Labelled `p95`, `p99.5`.
    pub fn p(p: impl Into<f64>) -> Self {
        Self::of(SummaryKind::Percentile(p.into()))
    }

    /// Its label (instead of "Avg", "Max", `p95`, ...).
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Its tone.
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// How it reads (by default the chart's format; an average, median or percentile of whole
    /// counts shows one decimal).
    #[must_use]
    pub fn format(mut self, format: Format) -> Self {
        self.format = Some(format);
        self
    }

    /// Whether it is the period's total.
    pub(crate) const fn is_total(&self) -> bool {
        matches!(self.kind, SummaryKind::Total)
    }

    /// Its label: the one it was given, else its kind's.
    pub(crate) fn effective_label(&self) -> String {
        self.label.clone().unwrap_or_else(|| match self.kind {
            SummaryKind::Total => "Total".to_owned(),
            SummaryKind::Avg => "Avg".to_owned(),
            SummaryKind::Median => "Median".to_owned(),
            SummaryKind::Min => "Min".to_owned(),
            SummaryKind::Max => "Max".to_owned(),
            SummaryKind::Percentile(p) => percentile_label(nearest_basis_points(p)),
        })
    }

    /// How its figure reads on a chart read as `chart`.
    fn format_on(&self, chart: &Format) -> Format {
        if let Some(format) = &self.format {
            return format.clone();
        }
        match (self.kind, chart) {
            // An average or a percentile of whole counts falls between them.
            (
                SummaryKind::Avg | SummaryKind::Median | SummaryKind::Percentile(_),
                Format::Number {
                    decimals: Some(0),
                    unit,
                },
            ) => Format::Number {
                decimals: Some(1),
                unit: unit.clone(),
            },
            _ => chart.clone(),
        }
    }
}

/// `p` in basis points, rounded (only for a label; [`basis_points`] validates).
fn nearest_basis_points(p: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=10000"
    )]
    let points = (p * 100.0).round().clamp(0.0, 10_000.0) as u32;
    points
}

/// The shortest name of a percentile in basis points: `p95`, `p99.5`, `p99.95`.
fn percentile_label(points: u32) -> String {
    let (whole, fraction) = (points / 100, points % 100);
    match fraction {
        0 => format!("p{whole}"),
        _ if fraction % 10 == 0 => format!("p{whole}.{}", fraction / 10),
        _ => format!("p{whole}.{fraction:02}"),
    }
}

/// A percentile in whole basis points (`1` to `9999`), or why it isn't one.
fn basis_points(p: f64) -> Result<u32, String> {
    if !(p.is_finite() && p > 0.0 && p < 100.0) {
        return Err("a percentile must be between 0 and 100 (exclusive)".to_owned());
    }
    let scaled = p * 100.0;
    let points = scaled.round();
    // More digits would round onto a neighbour's name (`p(99.999)` would read "p100").
    if (scaled - points).abs() > 1e-6 || !(1.0..=9999.0).contains(&points) {
        return Err("a percentile takes at most two decimal places (0.01 to 99.99)".to_owned());
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "1 to 9999")]
    Ok(points as u32)
}

/// Why `summary` can't be shown, whatever its chart.
pub(crate) fn validate_summary(summary: &ChartSummary) -> Result<(), String> {
    if let SummaryKind::Percentile(p) = summary.kind {
        basis_points(p)?;
    }
    if let Some(format) = &summary.format {
        format.validate()?;
    }
    if summary.label.as_deref().is_some_and(|label| label.trim().is_empty()) {
        return Err("a header summary label can't be empty".to_owned());
    }
    Ok(())
}

/// Why `summaries` can't be shown together: more than four, one invalid, or two with one label.
pub(crate) fn validate_summaries(summaries: &[ChartSummary]) -> Result<(), String> {
    if summaries.len() > 4 {
        return Err("a chart has at most 4 header figures".to_owned());
    }
    let mut seen = Vec::with_capacity(summaries.len());
    for summary in summaries {
        validate_summary(summary)?;
        let label = summary.effective_label();
        if seen.contains(&label) {
            return Err(format!("duplicate header summary `{label}`"));
        }
        seen.push(label);
    }
    Ok(())
}

/// What a chart's total stands for, which decides what `total()` and `avg()` read.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PeriodFigure<'a> {
    /// A custom chart's buckets: the total is their exact sum, the average their mean.
    Buckets,
    /// Buckets of averages (a custom chart whose total is an average): no total; the average is
    /// the buckets' mean.
    AverageBuckets,
    /// A metric's period total (a sum, count, or whole-window distinct count).
    Total(Option<&'a Num>),
    /// An average metric's own average over the period, weighted by its rows: `avg()` reads it
    /// (never a different, unweighted mean of the buckets), and there is no total.
    Average(Option<&'a Num>),
}

/// Why a chart of averages can't show a total.
pub(crate) const NO_AVERAGE_TOTAL: &str = "an average trend has no total; use avg(), median(), min(), max(), or p(…)";

/// The header figures `summaries` compute: `total()` from `period` (or the exact sum of every
/// bucket in `all`), the others from the non-empty buckets of `settled` (the buckets that are
/// complete), each read as `format` unless it says otherwise.
pub(crate) fn figures(
    summaries: &[ChartSummary],
    all: &[Option<Num>],
    settled: &[Option<Num>],
    period: PeriodFigure<'_>,
    format: &Format,
) -> Result<Vec<ChartStat>, String> {
    let mut sorted: Vec<&Num> = settled.iter().flatten().collect();
    sorted.sort_by(|a, b| a.cmp_exact(b));
    summaries
        .iter()
        .map(|summary| {
            let value = match summary.kind {
                SummaryKind::Total => match period {
                    PeriodFigure::Buckets => sum(all.iter().flatten())?,
                    PeriodFigure::Total(total) => total.cloned(),
                    PeriodFigure::AverageBuckets | PeriodFigure::Average(_) => return Err(NO_AVERAGE_TOTAL.to_owned()),
                },
                SummaryKind::Avg => match period {
                    PeriodFigure::Average(average) => average.cloned(),
                    _ => mean(&sorted)?,
                },
                SummaryKind::Min => sorted.first().map(|value| (*value).clone()),
                SummaryKind::Max => sorted.last().map(|value| (*value).clone()),
                SummaryKind::Median => percentile(&sorted, MEDIAN)?,
                SummaryKind::Percentile(p) => percentile(&sorted, basis_points(p)?)?,
            };
            Ok(ChartStat {
                label: summary.effective_label(),
                value,
                format: summary.format_on(format),
                tone: summary.tone,
            })
        })
        .collect()
}

/// The exact sum of `values` (rounded once a float is among them); `None` for no values.
fn sum<'a>(values: impl Iterator<Item = &'a Num>) -> Result<Option<Num>, String> {
    let mut total: Option<Num> = None;
    for value in values {
        total = Some(match total {
            None => value.clone(),
            Some(sum) => sum
                .exact_add(value)
                .map_err(|_| "the sum is too large to show exactly".to_owned())?,
        });
    }
    Ok(total)
}

/// The mean of `values`: their sum, exact where it fits, divided as a float.
fn mean(values: &[&Num]) -> Result<Option<Num>, String> {
    if values.is_empty() {
        return Ok(None);
    }
    // Past exact range the float sum is close enough: the mean is rounded anyway.
    let total = sum(values.iter().copied()).ok().flatten().map_or_else(
        || values.iter().map(|value| value.as_f64()).sum(),
        |total| total.as_f64(),
    );
    #[expect(clippy::cast_precision_loss, reason = "a mean is a float")]
    let mean = total / values.len() as f64;
    finite(mean).map(Some)
}

/// The percentile at `points` basis points of the ascending `sorted` (the R-7 rule): the value at
/// rank `points × (n − 1) / 10000`, exact where the rank is whole and interpolated between the
/// two neighbours otherwise. The rank is integer arithmetic, so `p(29)` of 101 buckets is exactly
/// the 30th, with no float drift.
fn percentile(sorted: &[&Num], points: u32) -> Result<Option<Num>, String> {
    let Some(last) = sorted.len().checked_sub(1) else {
        return Ok(None);
    };
    let rank = u128::from(points) * last as u128;
    let (index, rest) = (rank / 10_000, rank % 10_000);
    let index = usize::try_from(index).map_err(|_| "a chart has too many buckets".to_owned())?;
    if rest == 0 {
        return Ok(Some(sorted[index].clone()));
    }
    #[expect(clippy::cast_precision_loss, reason = "below 10000")]
    let weight = rest as f64 / 10_000.0;
    let (low, high) = (sorted[index].as_f64(), sorted[index + 1].as_f64());
    // A weighted mean of the two never leaves them (and never overflows the way `high − low`
    // can across zero); the clamp keeps rounding from stepping past either.
    let value = (low * (1.0 - weight) + high * weight).clamp(low.min(high), low.max(high));
    finite(value).map(Some)
}

fn finite(value: f64) -> Result<Num, String> {
    if value.is_finite() {
        Ok(Num::Float(value))
    } else {
        Err("the summary isn't finite".to_owned())
    }
}

/// Each category's exact sum over every series, hidden ones included (`None` where every series
/// is a gap): the buckets of a stacked chart.
pub(crate) fn stacked_values(series: &[Series], categories: usize) -> Result<Vec<Option<Num>>, String> {
    (0..categories)
        .map(|index| sum(series.iter().filter_map(|series| series.values.get(index)?.as_ref())))
        .collect()
}

/// `values` at the positions `keep` accepts.
pub(crate) fn kept(values: &[Option<Num>], keep: impl Fn(usize) -> bool) -> Vec<Option<Num>> {
    values
        .iter()
        .enumerate()
        .filter(|(index, _)| keep(*index))
        .map(|(_, value)| value.clone())
        .collect()
}

/// Whether any of `values` has a value.
pub(crate) fn any_value(values: &[Option<Num>]) -> bool {
    values.iter().any(Option::is_some)
}

mod private {
    pub trait Sealed {}
}

/// The argument of [`Metric::summary`](crate::Metric::summary) and
/// [`ChartData::summarize`](crate::data::ChartData::summarize): one to four [`ChartSummary`]s,
/// alone, in a tuple, or in an array. Five don't compile.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be used as chart header summaries",
    label = "a chart shows 1 to 4 header summaries"
)]
pub trait IntoChartSummaries: private::Sealed {
    /// The summaries, in order.
    fn into_chart_summaries(self) -> Vec<ChartSummary>;
}

impl private::Sealed for ChartSummary {}
impl private::Sealed for (ChartSummary,) {}
impl private::Sealed for (ChartSummary, ChartSummary) {}
impl private::Sealed for (ChartSummary, ChartSummary, ChartSummary) {}
impl private::Sealed for (ChartSummary, ChartSummary, ChartSummary, ChartSummary) {}
impl private::Sealed for [ChartSummary; 1] {}
impl private::Sealed for [ChartSummary; 2] {}
impl private::Sealed for [ChartSummary; 3] {}
impl private::Sealed for [ChartSummary; 4] {}

impl IntoChartSummaries for ChartSummary {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        vec![self]
    }
}

// Four at most: the tuples and arrays stop there, so a fifth doesn't compile.
impl IntoChartSummaries for (ChartSummary,) {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        vec![self.0]
    }
}

impl IntoChartSummaries for (ChartSummary, ChartSummary) {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        vec![self.0, self.1]
    }
}

impl IntoChartSummaries for (ChartSummary, ChartSummary, ChartSummary) {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        vec![self.0, self.1, self.2]
    }
}

impl IntoChartSummaries for (ChartSummary, ChartSummary, ChartSummary, ChartSummary) {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        vec![self.0, self.1, self.2, self.3]
    }
}

impl IntoChartSummaries for [ChartSummary; 1] {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        self.into()
    }
}

impl IntoChartSummaries for [ChartSummary; 2] {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        self.into()
    }
}

impl IntoChartSummaries for [ChartSummary; 3] {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        self.into()
    }
}

impl IntoChartSummaries for [ChartSummary; 4] {
    fn into_chart_summaries(self) -> Vec<ChartSummary> {
        self.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(values: &[i64]) -> Vec<Option<Num>> {
        values.iter().map(|value| Some(Num::Int(*value))).collect()
    }

    /// The figures of `summaries` over `values`, all of them settled, as a custom chart sums.
    fn over(summaries: &[ChartSummary], values: &[Option<Num>]) -> Vec<Option<Num>> {
        figures(summaries, values, values, PeriodFigure::Buckets, &Format::count())
            .unwrap()
            .into_iter()
            .map(|stat| stat.value)
            .collect()
    }

    fn one(summary: ChartSummary, values: &[Option<Num>]) -> Option<Num> {
        over(&[summary], values).remove(0)
    }

    #[test]
    fn exact_ordering_reads_digits_past_i128_and_2_pow_53() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let big = |text: &str| Num::Decimal(text.into());
        // 2^53 + 1 and 2^53 are one float apart from nothing: exact digits tell them apart.
        assert_eq!(
            big("9007199254740993").cmp_exact(&Num::Int(9_007_199_254_740_992)),
            Greater
        );
        // Past i128, by length and then by digit.
        let huge = "1".repeat(60);
        assert_eq!(big(&huge).cmp_exact(&big(&format!("{huge}.5"))), Less);
        assert_eq!(big(&format!("-{huge}")).cmp_exact(&big("-1")), Less);
        assert_eq!(big(&format!("-{huge}")).cmp_exact(&big(&format!("-{huge}.1"))), Greater);
        // Trailing and leading zeros, and a negative zero, compare by value.
        assert_eq!(big("1.50").cmp_exact(&big("01.5")), Equal);
        assert_eq!(big("-0.00").cmp_exact(&Num::Int(0)), Equal);
        assert_eq!(big("0.05").cmp_exact(&big("0.5")), Less);
        assert_eq!(big("-2").cmp_exact(&big("1")), Less);
        // A float compares as a float.
        assert_eq!(Num::Float(0.5).cmp_exact(&big("0.25")), Greater);
        assert_eq!(Num::Float(-0.0).cmp_exact(&Num::Float(0.0)), Less, "total order");
    }

    #[test]
    fn exact_addition_is_an_error_past_i128_never_a_float() {
        let max = Num::Decimal(i128::MAX.to_string());
        assert!(max.exact_add(&Num::Int(1)).is_err());
        assert_eq!(
            Num::Decimal("0.1".into()).exact_add(&Num::Decimal("0.2".into())),
            Ok(Num::Decimal("0.3".into()))
        );
        assert_eq!(Num::Int(1).exact_add(&Num::Float(0.5)), Ok(Num::Float(1.5)));
        let too_large = figures(
            &[ChartSummary::total()],
            &[Some(max.clone()), Some(max)],
            &[],
            PeriodFigure::Buckets,
            &Format::number(),
        );
        assert_eq!(too_large, Err("the sum is too large to show exactly".to_owned()));
    }

    #[test]
    fn percentiles_follow_r7_with_exact_ranks() {
        let empty: Vec<Option<Num>> = Vec::new();
        assert_eq!(one(ChartSummary::median(), &empty), None);
        assert_eq!(one(ChartSummary::p(95), &empty), None);
        assert_eq!(one(ChartSummary::median(), &ints(&[7])), Some(Num::Int(7)));
        assert_eq!(one(ChartSummary::p(99.99), &ints(&[7])), Some(Num::Int(7)));
        assert_eq!(one(ChartSummary::median(), &ints(&[1, 2])), Some(Num::Float(1.5)));
        assert_eq!(one(ChartSummary::median(), &ints(&[4, 1, 3, 2])), Some(Num::Float(2.5)));
        // An odd count's median is the middle value itself, exact.
        assert_eq!(one(ChartSummary::median(), &ints(&[5, 1, 4, 2, 3])), Some(Num::Int(3)));
        let ten: Vec<Option<Num>> = ints(&(1..=10).collect::<Vec<_>>());
        assert_eq!(one(ChartSummary::p(25), &ten), Some(Num::Float(3.25)));
        assert_eq!(one(ChartSummary::p(75), &ten), Some(Num::Float(7.75)));
        let near = |value: Option<Num>, expected: f64| {
            let value = value.expect("a value").as_f64();
            assert!((value - expected).abs() < 1e-12, "{value} isn't {expected}");
        };
        near(one(ChartSummary::p(95), &ten), 9.55);
        near(one(ChartSummary::p(1), &ten), 1.09);
        near(one(ChartSummary::p(0.01), &ten), 1.0009);
        // `p(50)` is the median, by the same path.
        assert_eq!(one(ChartSummary::p(50), &ten), one(ChartSummary::median(), &ten));
        // 101 buckets: p29's rank is exactly 29 (a float rank would drift off it).
        let hundred: Vec<Option<Num>> = ints(&(0..=100).collect::<Vec<_>>());
        assert_eq!(one(ChartSummary::p(29), &hundred), Some(Num::Int(29)));
        assert_eq!(one(ChartSummary::p(99.5), &hundred), Some(Num::Float(99.5)));
        // Exact decimals at a whole rank stay exact.
        let money = [
            Some(Num::Decimal("90071992547409.93".into())),
            None,
            Some(Num::Decimal("1.10".into())),
            Some(Num::Decimal("3".into())),
        ];
        assert_eq!(one(ChartSummary::median(), &money), Some(Num::Decimal("3".into())));
        assert_eq!(
            one(ChartSummary::max(), &money),
            Some(Num::Decimal("90071992547409.93".into()))
        );
        assert_eq!(one(ChartSummary::min(), &money), Some(Num::Decimal("1.10".into())));
    }

    #[test]
    fn interpolating_between_huge_floats_never_overflows() {
        let values = [Some(Num::Float(f64::MAX)), Some(Num::Float(f64::MAX))];
        assert_eq!(one(ChartSummary::median(), &values), Some(Num::Float(f64::MAX)));
        let spread = [Some(Num::Float(-f64::MAX)), Some(Num::Float(f64::MAX))];
        assert_eq!(one(ChartSummary::median(), &spread), Some(Num::Float(0.0)));
        assert!(one(ChartSummary::p(99.99), &spread).is_some_and(|value| value.as_f64().is_finite()));
    }

    #[test]
    fn the_average_divides_an_exact_sum_and_skips_gaps() {
        let values = [Some(Num::Int(1)), None, Some(Num::Int(2)), Some(Num::Int(6))];
        assert_eq!(one(ChartSummary::avg(), &values), Some(Num::Float(3.0)));
        assert_eq!(one(ChartSummary::avg(), &[None, None]), None, "all gaps");
        assert_eq!(one(ChartSummary::total(), &[None, None]), None);
        // Past i128 the mean falls back to a float sum rather than failing.
        let max = Num::Decimal(i128::MAX.to_string());
        assert!(one(ChartSummary::avg(), &[Some(max.clone()), Some(max)]).is_some());
    }

    #[test]
    fn labels_name_each_kind_and_the_shortest_percentile() {
        let labels: Vec<String> = [
            ChartSummary::total(),
            ChartSummary::avg(),
            ChartSummary::median(),
            ChartSummary::min(),
            ChartSummary::max(),
            ChartSummary::p(95),
            ChartSummary::p(99.5),
            ChartSummary::p(99.95),
            ChartSummary::p(0.01),
            ChartSummary::p(50_u8),
            ChartSummary::p(5_u32),
            ChartSummary::p(12.5_f32),
            ChartSummary::max().label("Peak day"),
        ]
        .iter()
        .map(ChartSummary::effective_label)
        .collect();
        assert_eq!(
            labels,
            [
                "Total", "Avg", "Median", "Min", "Max", "p95", "p99.5", "p99.95", "p0.01", "p50", "p5", "p12.5",
                "Peak day"
            ]
        );
    }

    #[test]
    fn percentiles_take_two_decimal_places_inside_0_and_100() {
        let problem = |summary: ChartSummary| validate_summary(&summary).err();
        let range = Some("a percentile must be between 0 and 100 (exclusive)".to_owned());
        let places = Some("a percentile takes at most two decimal places (0.01 to 99.99)".to_owned());
        assert_eq!(problem(ChartSummary::p(0)), range);
        assert_eq!(problem(ChartSummary::p(100)), range);
        assert_eq!(problem(ChartSummary::p(-5)), range);
        assert_eq!(problem(ChartSummary::p(f64::NAN)), range);
        assert_eq!(problem(ChartSummary::p(f64::INFINITY)), range);
        // These would round onto "p100" and "p0".
        assert_eq!(problem(ChartSummary::p(99.999)), places);
        assert_eq!(problem(ChartSummary::p(0.001)), places);
        assert_eq!(problem(ChartSummary::p(0.01)), None);
        assert_eq!(problem(ChartSummary::p(99.99)), None);
        assert_eq!(
            problem(ChartSummary::p(0.07)),
            None,
            "0.07 × 100 isn't exactly 7 as a float"
        );
        assert_eq!(
            problem(ChartSummary::avg().label("  ")),
            Some("a header summary label can't be empty".to_owned())
        );
        assert!(
            problem(ChartSummary::avg().format(Format::currency("eur")))
                .is_some_and(|error| error.contains("currency"))
        );
    }

    #[test]
    fn a_set_holds_four_figures_with_distinct_labels() {
        let five = [
            ChartSummary::total(),
            ChartSummary::avg(),
            ChartSummary::min(),
            ChartSummary::max(),
            ChartSummary::median(),
        ];
        assert_eq!(
            validate_summaries(&five),
            Err("a chart has at most 4 header figures".to_owned())
        );
        assert_eq!(
            validate_summaries(&[ChartSummary::median(), ChartSummary::p(50).label("Median")]),
            Err("duplicate header summary `Median`".to_owned())
        );
        assert_eq!(
            validate_summaries(&[ChartSummary::median(), ChartSummary::p(50)]),
            Ok(())
        );
    }

    #[test]
    fn an_average_of_whole_counts_shows_a_decimal_and_keeps_its_unit() {
        let kg = Format::count().unit("kg");
        let stats = figures(
            &[
                ChartSummary::total(),
                ChartSummary::avg(),
                ChartSummary::p(90),
                ChartSummary::max().format(Format::compact()),
            ],
            &ints(&[1, 2]),
            &ints(&[1, 2]),
            PeriodFigure::Buckets,
            &kg,
        )
        .unwrap();
        let formats: Vec<&Format> = stats.iter().map(|stat| &stat.format).collect();
        let one_decimal = Format::Number {
            decimals: Some(1),
            unit: Some("kg".into()),
        };
        assert_eq!(formats, [&kg, &one_decimal, &one_decimal, &Format::compact()]);
        // Money, or a number without fixed decimals, reads as the chart does.
        let euros = Format::currency("EUR").minor_units();
        let stats = figures(
            &[ChartSummary::avg()],
            &ints(&[1]),
            &ints(&[1]),
            PeriodFigure::Buckets,
            &euros,
        )
        .unwrap();
        assert_eq!(stats[0].format, euros);
    }

    #[test]
    fn a_metric_total_is_the_periods_and_an_average_trend_has_only_its_own_average() {
        let values = ints(&[2, 4]);
        let total = Num::Int(99);
        let stats = figures(
            &[ChartSummary::total(), ChartSummary::avg()],
            &values,
            &values,
            PeriodFigure::Total(Some(&total)),
            &Format::count(),
        )
        .unwrap();
        assert_eq!(stats[0].value, Some(total), "the period's total, not the buckets' sum");
        assert_eq!(stats[1].value, Some(Num::Float(3.0)));
        let weighted = Num::Float(2.5);
        let stats = figures(
            &[ChartSummary::avg()],
            &values,
            &values,
            PeriodFigure::Average(Some(&weighted)),
            &Format::number(),
        )
        .unwrap();
        assert_eq!(stats[0].value, Some(weighted), "never the unweighted 3.0");
        assert_eq!(
            figures(
                &[ChartSummary::total()],
                &values,
                &values,
                PeriodFigure::Average(None),
                &Format::number()
            ),
            Err(NO_AVERAGE_TOTAL.to_owned())
        );
    }
}
