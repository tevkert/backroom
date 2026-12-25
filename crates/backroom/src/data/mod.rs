//! Typed, exact widget and metric data: how a number reads ([`Format`]), numbers on the wire
//! ([`Num`]), the cards a dashboard item shows ([`WidgetData`]), and the item envelope every
//! surface returns ([`ItemResult`]).
//!
//! Integers beyond 2^53 and decimals stay exact from the store to every surface: [`Num`] keeps
//! them as JSON integers or decimal strings, [`plain`] formats them from their digits, and the
//! SPA formats them from the same digits. Floats appear only for operations that are rounded by
//! nature (averages, float sums, the change in percent).

use std::collections::BTreeMap;

use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::context::{ActorKind, BackroomError, BackroomResult};
use crate::metric::{Bucketing, Range};
use crate::schema::profile::IsoTimestamp;
use crate::widget::Tone;

mod cards;
mod chart;
mod num;
mod summary;
mod table;

pub use cards::*;
pub use chart::*;
pub use num::*;
pub(crate) use summary::*;
pub use summary::{ChartSummary, IntoChartSummaries};
pub use table::*;

/// One labelled value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct KeyValueEntry {
    /// The label.
    pub label: String,
    /// The value (text, or a number read with `format`).
    pub value: Value,
    /// How a number reads.
    pub format: Option<Format>,
    /// Its tone.
    pub tone: Option<Tone>,
    /// The value is code (text shown preformatted), at most 64 KiB.
    #[serde(default, skip_serializing_if = "is_false")]
    pub code: bool,
}

/// Labelled values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct KeyValueData {
    /// At most 50 entries.
    pub entries: Vec<KeyValueEntry>,
}

impl KeyValueData {
    /// No entries yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an entry.
    #[must_use]
    pub fn entry(mut self, label: impl Into<String>, value: impl Serialize, tone: Option<Tone>) -> Self {
        self.entries.push(KeyValueEntry {
            label: label.into(),
            value: serde_json::to_value(value).unwrap_or(Value::Null),
            format: None,
            tone,
            code: false,
        });
        self
    }

    /// Adds `text` shown as code (preformatted, at most 64 KiB).
    #[must_use]
    pub fn code(mut self, label: impl Into<String>, text: impl Into<String>) -> Self {
        self.entries.push(KeyValueEntry {
            label: label.into(),
            value: Value::String(text.into()),
            format: None,
            tone: None,
            code: true,
        });
        self
    }

    /// Adds a number read as `format`.
    #[must_use]
    pub fn number(mut self, label: impl Into<String>, value: Num, format: Format, tone: Option<Tone>) -> Self {
        self.entries.push(KeyValueEntry {
            label: label.into(),
            value: serde_json::to_value(value).unwrap_or(Value::Null),
            format: Some(format),
            tone,
            code: false,
        });
        self
    }
}

/// What a dashboard item shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum WidgetData {
    /// One number.
    Value(ValueCard),
    /// A chart.
    Chart(ChartData),
    /// Progress towards a target.
    Progress(ProgressCard),
    /// A small table.
    Table(TableData),
    /// Labelled values.
    KeyValue(KeyValueData),
    /// Several titled numbers in one full-width card.
    Stats(StatsData),
}

/// A stats card: up to its declared capacity of titled value cards.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct StatsData {
    /// The entries, in order (at most 8, and at most the widget's capacity).
    pub stats: Vec<Stat>,
}

/// One entry of a stats card.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Stat {
    /// Its title.
    pub title: String,
    /// Its value, comparison, sub-caption, tone and sparkline.
    pub card: ValueCard,
}

impl StatsData {
    /// No entries yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `card` under `title`.
    #[must_use]
    pub fn stat(mut self, title: impl Into<String>, card: ValueCard) -> Self {
        self.stats.push(Stat {
            title: title.into(),
            card,
        });
        self
    }
}

/// A card's shape: its placeholder and default size follow from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Shape {
    /// A value card.
    Value,
    /// A chart.
    Chart,
    /// A progress card.
    Progress,
    /// A table.
    Table,
    /// Key-value pairs.
    KeyValue,
    /// A stats card.
    Stats,
}

impl WidgetData {
    /// The card's shape.
    pub const fn shape(&self) -> Shape {
        match self {
            Self::Value(_) => Shape::Value,
            Self::Chart(_) => Shape::Chart,
            Self::Progress(_) => Shape::Progress,
            Self::Table(_) => Shape::Table,
            Self::KeyValue(_) => Shape::KeyValue,
            Self::Stats(_) => Shape::Stats,
        }
    }

    /// Why the data can't be shown: a non-finite float or a malformed decimal, a bad currency
    /// code, misaligned series, too many series, categories, rows, or entries, a malformed donut
    /// or sparkline, a progress target at or below zero, or a cell that doesn't fit its column.
    ///
    /// # Errors
    ///
    /// The reason, for the widget author.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_cap(50)
    }

    /// [`validate`](Self::validate) with a table cap of `cap` rows.
    ///
    /// # Errors
    ///
    /// The reason, for the widget author.
    pub fn validate_with_cap(&self, cap: usize) -> Result<(), String> {
        match self {
            Self::Value(card) => card.validate(),
            Self::Stats(data) => {
                if data.stats.len() > 8 {
                    return Err("a stats card has at most 8 entries".to_owned());
                }
                data.stats.iter().try_for_each(|stat| stat.card.validate())
            }
            Self::Chart(chart) => chart.validate(false),
            Self::Progress(card) => {
                card.format.validate()?;
                card.target.validate()?;
                if let Some(value) = &card.value {
                    value.validate()?;
                }
                if card.target.is_negative() || card.target.is_zero() {
                    return Err("a progress target must be above zero".to_owned());
                }
                Ok(())
            }
            Self::Table(table) => table.validate_with_cap(cap),
            Self::KeyValue(data) => {
                if data.entries.len() > 50 {
                    return Err("a key-value card has at most 50 entries".to_owned());
                }
                for entry in &data.entries {
                    if entry.code && !entry.value.as_str().is_some_and(|text| text.len() <= 64 * 1024) {
                        return Err(format!("`{}` is code: text of at most 64 KiB", entry.label));
                    }
                    if let Some(format) = &entry.format {
                        format.validate()?;
                        if Num::from_json(&entry.value).is_none() && !entry.value.is_null() {
                            return Err(format!("`{}` has a format but isn't a number", entry.label));
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Validates the data as an item of `shape` (the error a resolve reports).
    pub(crate) fn checked(self, shape: Shape) -> BackroomResult<Self> {
        self.checked_with_cap(shape, 50)
    }

    /// [`checked`](Self::checked) with a table cap of `cap` rows.
    pub(crate) fn checked_with_cap(mut self, shape: Shape, cap: usize) -> BackroomResult<Self> {
        if let Self::Chart(chart) = &mut self {
            chart.fill_totals().map_err(item_bug)?;
        }
        if self.shape() != shape {
            return Err(item_bug(format!(
                "returned {:?} data but its shape is {shape:?}",
                self.shape()
            )));
        }
        self.validate_with_cap(cap).map_err(item_bug)?;
        Ok(self)
    }
}

/// An item author's bug: logged, and shown as an error with a trace ID.
pub(crate) fn item_bug(message: impl Into<String>) -> BackroomError {
    let message = message.into();
    tracing::error!(problem = %message, "backroom: a widget or metric produced invalid data");
    BackroomError::Internal(message)
}

/// The data types a widget function may return; the macro reads the shape from it.
pub trait IntoWidgetData {
    /// The card's shape.
    const SHAPE: Shape;
    /// The data.
    fn into_widget_data(self) -> WidgetData;
}

macro_rules! into_widget_data {
    ($($kind:ident => $variant:ident),*) => {
        $(impl IntoWidgetData for $kind {
            const SHAPE: Shape = Shape::$variant;
            fn into_widget_data(self) -> WidgetData {
                WidgetData::$variant(self)
            }
        })*
    };
}

into_widget_data!(ValueCard => Value, ChartData => Chart, ProgressCard => Progress, TableData => Table, KeyValueData => KeyValue, StatsData => Stats);

/// Builds a table row: each cell through `serde_json::to_value`, so timestamps, dates, numbers,
/// decimals, and [`ActorRef`]s all work.
#[macro_export]
macro_rules! cells {
    ($($cell:expr),* $(,)?) => {
        vec![$($crate::__private::serde_json::to_value(&$cell).unwrap_or($crate::__private::serde_json::Value::Null)),*]
    };
}

/// An item of the dashboard universe: a widget or a dashboard metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A widget.
    Widget,
    /// A resource metric.
    Metric,
}

/// The error object of the error envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ErrorBody {
    /// A stable code such as `not_found`.
    pub code: String,
    /// A message for people.
    pub message: String,
    /// The message's key, when it has one (the SPA translates it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The key's params.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
    /// The request's trace ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl ErrorBody {
    /// `error`'s envelope body, with `trace_id`.
    pub fn of(error: &BackroomError, trace_id: &str) -> Self {
        let key = error.message_key();
        Self {
            code: error.code().to_owned(),
            message: error.public_message(),
            params: key.as_ref().map(|key| {
                key.params
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), value.clone()))
                    .collect()
            }),
            key: key.map(|key| key.key.to_owned()),
            trace_id: Some(trace_id.to_owned()),
        }
    }
}

/// An item's data, or its error.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "built once per item and serialized; boxing buys nothing"
)]
pub enum ItemOutcome {
    /// The data.
    Data(WidgetData),
    /// Why there is none.
    Error(ErrorBody),
}

/// A record's title and whether the reader may open it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct RecordTitle {
    /// The title, when the reader may read it.
    pub title: Option<String>,
    /// Whether the reader may open the record.
    pub link: bool,
}

/// Record titles by resource slug, then key.
pub type RecordTitlesBySlug = BTreeMap<String, BTreeMap<String, RecordTitle>>;

/// An item's resolved period in UTC days, both ends inclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct ItemPeriod {
    /// The first day (`YYYY-MM-DD`).
    pub start: String,
    /// The last day (`YYYY-MM-DD`), inclusive.
    pub end: String,
    /// The panel clock the days are on (an IANA name, `UTC` by default).
    pub timezone: String,
}

impl ItemPeriod {
    /// The inclusive form of `[start, end)` on the clock `timezone`.
    pub(crate) fn of((start, end): (jiff::civil::Date, jiff::civil::Date), timezone: &str) -> Option<Self> {
        let last = end.yesterday().ok()?;
        Some(Self {
            start: start.to_string(),
            end: last.to_string(),
            timezone: timezone.to_owned(),
        })
    }
}

/// One dashboard item, resolved: the same envelope on every surface.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct ItemResult {
    /// `widget-id`, or `metric:{slug}:{name}`.
    pub id: String,
    /// Widget or metric.
    pub kind: ItemKind,
    /// The title.
    pub title: String,
    /// A metric's resource.
    pub resource: Option<String>,
    /// A metric's name.
    pub metric: Option<String>,
    /// On a page, the id of the tab whose board holds the item (absent for the page's own
    /// boards and on the dashboard), so a reader of the page needn't match items to tabs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    /// The range shown.
    pub range: Option<Range>,
    /// The ranges offered.
    pub ranges: Vec<Range>,
    /// The resolved period of a ranged or date-bound item, both ends inclusive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<ItemPeriod>,
    /// When the data was computed.
    pub computed_at: IsoTimestamp,
    /// The data came from the cache.
    pub cached: bool,
    /// `data`, or `error`.
    #[serde(flatten)]
    pub outcome: ItemOutcome,
    /// Display names of the actors in the item's tables (the session SPA only).
    #[schemars(skip)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actors: Option<crate::actors::ActorNames>,
    /// Titles of the records in the item's tables, by resource and key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<RecordTitlesBySlug>,
    /// The widget wrote its data in the viewer's language, so it's shown as sent, with no lookups
    /// (omitted when false; `#[backroom::widget(localized)]`).
    #[serde(skip_serializing_if = "is_false")]
    pub localized: bool,
}

impl ItemResult {
    /// The data, when the item has some.
    pub const fn data(&self) -> Option<&WidgetData> {
        match &self.outcome {
            ItemOutcome::Data(data) => Some(data),
            ItemOutcome::Error(_) => None,
        }
    }
}

/// The MCP `widgets` output: the items and the dashboard's filters the caller can see.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct BoardItemsOutput {
    /// The items.
    pub items: Vec<ItemResult>,
    /// `{name, label, kind, multiple, options, default}` per filter.
    pub filters: Vec<Value>,
}

/// A list of items (the MCP `widgets` and `metrics` output).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct ItemsOutput {
    /// The items.
    pub items: Vec<ItemResult>,
}

/// When an item was computed: now.
pub(crate) fn now() -> IsoTimestamp {
    IsoTimestamp::from(crate::clock::timestamp())
}

/// One line per item for a text summary (MCP), without locale and exact:
/// `Order revenue (14 days): 1234.56 EUR, +12.3 % vs previous 14 days`.
pub fn summary_line(item: &ItemResult) -> String {
    let range = match (&item.range, &item.period) {
        (Some(range), _) => format!(" ({})", range.label()),
        // A date-bound item names its period.
        (None, Some(period)) => format!(" ({} – {})", period.start, period.end),
        (None, None) => String::new(),
    };
    let head = format!("{}{range}", item.title);
    match &item.outcome {
        ItemOutcome::Error(error) => format!(
            "{head}: error{}",
            error
                .trace_id
                .as_ref()
                .map(|trace| format!(" (trace {trace})"))
                .unwrap_or_default()
        ),
        ItemOutcome::Data(data) => format!("{head}: {}", data_summary(data)),
    }
}

fn signed(change: f64) -> String {
    if change >= 0.0 {
        format!("+{change:.1} %")
    } else {
        format!("{change:.1} %")
    }
}

fn data_summary(data: &WidgetData) -> String {
    let value = |value: Option<&Num>, format: &Format| {
        value.map_or_else(|| "no value".to_owned(), |value| plain(value, format))
    };
    let card_text = |card: &ValueCard| {
        let mut text = value(card.value.as_ref(), &card.format);
        if let Some(compare) = &card.compare
            && let Some(change) = compare.change
        {
            text.push_str(&format!(", {} {}", signed(change), compare.label));
        }
        text
    };
    match data {
        WidgetData::Value(card) => card_text(card),
        WidgetData::Stats(data) => data
            .stats
            .iter()
            .map(|stat| format!("{} {}", stat.title, card_text(&stat.card)))
            .collect::<Vec<_>>()
            .join("; "),
        WidgetData::Progress(card) => format!(
            "{} of {}",
            value(card.value.as_ref(), &card.format),
            plain(&card.target, &card.format)
        ),
        WidgetData::Chart(chart) => {
            let buckets = match chart.x {
                XAxis::Date { bucket } => format!(
                    "{} {} buckets",
                    chart.categories.len(),
                    match bucket {
                        Bucketing::Daily => "daily",
                        Bucketing::Weekly => "weekly",
                        Bucketing::Monthly => "monthly",
                        _ => "hourly",
                    }
                ),
                XAxis::Instant { .. } => format!("{} hourly buckets", chart.categories.len()),
                XAxis::Category => format!("{} categories", chart.categories.len()),
                XAxis::Number => String::new(),
            };
            let mut text = if chart.x == XAxis::Number {
                let points: usize = chart.series.iter().map(|series| series.points.len()).sum();
                format!("scatter: {points} points in {} series", chart.series.len())
            } else {
                format!("{buckets} × {} series", chart.series.len())
            };
            // The header figures stand in for the total, as they do in the header.
            if let Some(total) = chart.total.as_ref().filter(|_| chart.stats.is_empty()) {
                let name = if chart.total_kind == Some(TotalKind::Average) {
                    "avg"
                } else {
                    "total"
                };
                text.push_str(&format!(", {name} {}", plain(total, &chart.format)));
            }
            for stat in &chart.stats {
                text.push_str(&format!(
                    ", {} {}",
                    stat.label,
                    value(stat.value.as_ref(), &stat.format)
                ));
            }
            text
        }
        WidgetData::Table(table) => format!("{} rows", table.rows.len()),
        WidgetData::KeyValue(data) => format!("{} entries", data.entries.len()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn scatter(points: usize) -> ChartData {
        ChartData::scatter()
            .x_format(Format::currency("EUR"))
            .x_label("Price")
            .y_label("Margin")
            .with_series(Series::points(
                "Mugs",
                (0..points).map(|index| ScatterPoint::new(i64::try_from(index).unwrap_or(0), 2).label("a")),
            ))
    }

    /// A scatter's rules: points on a number axis only, at most 1,000 in all, finite, and none of
    /// the category charts' extras; header figures and the table are allowed.
    #[test]
    fn a_scatter_is_points_on_a_number_axis() {
        assert_eq!(scatter(3).validate(false), Ok(()));
        assert_eq!(scatter(1000).validate(false), Ok(()));
        assert_eq!(
            scatter(1001).validate(false),
            Err("a scatter chart has at most 1,000 points".to_owned())
        );
        let split = ChartData::scatter()
            .with_series(Series::points("a", (0..600).map(|x| ScatterPoint::new(x, 1))))
            .with_series(Series::points("b", (0..401).map(|x| ScatterPoint::new(x, 1))));
        assert!(split.validate(false).is_err(), "the cap is over every series");
        let fine = scatter(2).stat("Points", Num::Int(2), Format::number()).with_table();
        assert_eq!(fine.validate(false), Ok(()));
        assert!(scatter(2).validate(true).is_err(), "no sparkline");
        let refused: [(ChartData, &str); 7] = [
            (scatter(2).stacked(), "stacked"),
            (scatter(2).horizontal(), "horizontal"),
            (scatter(2).total(Num::Int(1)), "a total"),
            (scatter(2).tones(vec![Some(Tone::Positive)]), "tones"),
            (
                ChartData {
                    totals: Some(Vec::new()),
                    ..scatter(2)
                },
                "totals",
            ),
            (
                ChartData {
                    compare: Some(Compare {
                        label: "Before".to_owned(),
                        value: None,
                        change: None,
                        values: None,
                    }),
                    ..scatter(2)
                },
                "a comparison",
            ),
            (
                ChartData {
                    total_line: true,
                    ..scatter(2)
                },
                "",
            ),
        ];
        for (chart, what) in refused {
            let error = chart.validate(false).expect_err(what);
            assert!(error.contains(what), "{what}: {error}");
        }
        let with_categories = ChartData {
            categories: vec!["x".to_owned()],
            ..scatter(2)
        };
        assert!(with_categories.validate(false).is_err());
        let with_values = ChartData::scatter().series("a", [Num::Int(1)]);
        assert!(with_values.validate(false).is_err(), "a scatter series has no values");
        let infinite = ChartData::scatter().with_series(Series::points("a", [ScatterPoint::new(f64::INFINITY, 1)]));
        assert!(infinite.validate(false).is_err(), "every number is finite");
        let points_on_a_line = ChartData::line()
            .categories(["a"])
            .with_series(Series::points("a", [ScatterPoint::new(1, 1)]));
        assert!(points_on_a_line.validate(false).is_err(), "only a scatter has points");
        let number_line = ChartData {
            x: XAxis::Number,
            ..ChartData::line()
        }
        .with_series(Series::points("a", [ScatterPoint::new(1, 1)]));
        assert!(number_line.validate(false).is_err(), "only a scatter has a number axis");
        let formatted_line = ChartData::line()
            .categories(["a"])
            .series("a", [Num::Int(1)])
            .x_format(Format::number());
        assert!(
            formatted_line.validate(false).is_err(),
            "only a number axis has an x format"
        );
        assert_eq!(
            ChartData::scatter()
                .with_series(Series::points("a", []))
                .validate(false),
            Ok(())
        );
    }

    /// The wire form round-trips, and the summary counts points.
    #[test]
    fn a_scatter_round_trips_and_summarizes() {
        let chart = scatter(3);
        let json = serde_json::to_value(&chart).unwrap();
        assert_eq!(json["x"], json!({ "type": "number" }));
        assert_eq!(json["chart"], "scatter");
        assert_eq!(json["series"][0]["points"][0], json!({ "x": 0, "y": 2, "label": "a" }));
        assert!(
            json["series"][0]
                .get("values")
                .is_some_and(|values| values == &json!([]))
        );
        let back: ChartData = serde_json::from_value(json).unwrap();
        assert_eq!(back, chart);
        let two = scatter(3).with_series(Series::points("b", [ScatterPoint::new(1, 1)]));
        assert_eq!(data_summary(&WidgetData::Chart(two)), "scatter: 4 points in 2 series");
    }

    /// A table's `more` link takes what a link cell takes: a short label and a URL or a path.
    #[test]
    fn a_tables_more_link_is_checked_like_a_link_cell() {
        let table = || TableData::new().text("Order").rows([crate::cells!["A-1"]]);
        assert!(
            table()
                .more("View all orders", "/admin/resources/orders")
                .validate_with_cap(50)
                .is_ok()
        );
        assert!(
            table()
                .more("View all", "https://example.com/orders")
                .validate_with_cap(50)
                .is_ok()
        );
        for (label, href) in [
            ("", "/orders"),
            ("View all", "javascript:alert(1)"),
            ("View all", "//evil.example"),
        ] {
            assert!(
                table().more(label, href).validate_with_cap(50).is_err(),
                "{label:?} {href:?}"
            );
        }
        let json = serde_json::to_value(table().more("View all orders", "/orders")).unwrap();
        assert_eq!(
            json["more"],
            serde_json::json!({ "label": "View all orders", "href": "/orders" })
        );
        assert!(
            serde_json::to_value(table()).unwrap().get("more").is_none(),
            "absent when unset"
        );
    }

    /// `with_series` keys by position unless keyed; `hide` marks by key or label and a
    /// miss fails the item.
    #[test]
    fn series_start_hidden_by_key_or_label() {
        let chart = ChartData::bars()
            .with_series(Series::new("Paid", [Some(Num::from(1_i64))]))
            .with_series(Series::new("Due", [Some(Num::from(2_i64))]).key("due").hidden())
            .series("Late", [Some(Num::from(3_i64))])
            .hide("s1")
            .categories(["a"]);
        let keys: Vec<(&str, bool)> = chart.series.iter().map(|s| (s.key.as_str(), s.hidden)).collect();
        assert_eq!(keys, [("s1", true), ("due", true), ("s3", false)]);
        assert!(chart.validate(false).is_ok());
        let wire = serde_json::to_value(&chart).expect("json");
        assert_eq!(wire["series"][0]["hidden"], true);
        assert!(wire["series"][2].get("hidden").is_none(), "false is left out: {wire}");

        let typo = ChartData::bars()
            .series("Paid", [Some(Num::from(1_i64))])
            .categories(["a"])
            .hide("paid");
        assert_eq!(typo.validate(false).unwrap_err(), "hide(`paid`) matches no series");
    }

    /// A donut's slices carry their categories' tones; none at all is left out of the JSON, and a
    /// list that doesn't match the categories is refused.
    #[test]
    fn category_tones_go_out_only_when_one_is_set() {
        let one = || [Some(Num::from(1_i64)), Some(Num::from(2_i64))];
        let toned = ChartData::donut()
            .categories(["Paid", "Refunded"])
            .series("Orders", one())
            .tones(vec![Some(Tone::Positive), Some(Tone::Critical)]);
        assert!(toned.validate(false).is_ok());
        assert_eq!(
            serde_json::to_value(&toned).expect("json")["tones"],
            json!(["positive", "critical"])
        );

        let plain = ChartData::donut()
            .categories(["a", "b"])
            .series("Orders", one())
            .tones(vec![None, None]);
        assert!(plain.tones.is_empty());
        assert!(serde_json::to_value(&plain).expect("json").get("tones").is_none());

        let short = ChartData::donut()
            .categories(["a", "b"])
            .series("Orders", one())
            .tones(vec![Some(Tone::Info)]);
        assert_eq!(
            short.validate(false).unwrap_err(),
            "the tones don't have one entry per category"
        );
    }

    /// Totals are exact over every series (hidden too), `None` where all are gaps, and
    /// only on stacked bars of two or more series.
    #[test]
    fn a_total_line_sums_each_category_exactly() {
        let cents = |text: &str| Some(Num::Decimal(text.to_owned()));
        let data = WidgetData::Chart(
            ChartData::bars()
                .stacked()
                .categories(["a", "b", "c"])
                .series("x", [cents("0.10"), None, Some(Num::from(i64::MAX))])
                .with_series(Series::new("y", [cents("0.20"), None, Some(Num::from(1_i64))]).hidden())
                .show_total_line(),
        );
        let WidgetData::Chart(chart) = data.checked(Shape::Chart).expect("valid") else {
            unreachable!()
        };
        // Past `i64` stays exact (as digits).
        assert_eq!(
            chart.totals,
            Some(vec![
                cents("0.30"),
                None,
                Some(Num::Decimal("9223372036854775808".to_owned()))
            ])
        );

        for refused in [
            ChartData::line()
                .categories(["a"])
                .series("x", [Some(Num::from(1_i64))])
                .series("y", [Some(Num::from(1_i64))]),
            ChartData::bars()
                .categories(["a"])
                .series("x", [Some(Num::from(1_i64))])
                .series("y", [Some(Num::from(1_i64))]),
            ChartData::bars()
                .stacked()
                .categories(["a"])
                .series("x", [Some(Num::from(1_i64))]),
        ] {
            let refused = WidgetData::Chart(refused.show_total_line()).checked(Shape::Chart);
            assert!(
                matches!(refused, Err(BackroomError::Internal(ref m)) if m.contains("total line")),
                "{refused:?}"
            );
        }
    }

    /// Every plot refusal, and a plot that passes.
    #[test]
    fn a_table_plot_refuses_what_it_cannot_draw() {
        let table = || {
            TableData::new()
                .date("Day")
                .text("Region")
                .number("Revenue", Format::number())
                .number("Orders", Format::number())
                .number("Refunds", Format::number())
                .rows([
                    crate::cells!["2026-12-01", "North", 10, 2, -1],
                    crate::cells!["2026-12-02", "South", 12, 3, 0],
                ])
        };
        let check = |plot: TablePlot| table().chart(plot).validate_with_cap(50);
        assert_eq!(
            check(
                TablePlot::bars("day", "revenue")
                    .right_y("orders")
                    .picker(["revenue", "refunds"])
            ),
            Ok(())
        );
        let refused = [
            (TablePlot::bars("day", "region"), "isn't a number column"),
            (
                TablePlot::bars("revenue", "orders"),
                "isn't a date, instant or text column",
            ),
            (TablePlot::bars("day", "Revenue"), "isn't `[a-z0-9_]`"),
            (TablePlot::bars("day", "missing"), "missing"),
            (
                TablePlot::bars("day", "revenue").series("revenue"),
                "plots `revenue` twice",
            ),
            (
                TablePlot::bars("day", "revenue").right_y("revenue"),
                "plots `revenue` twice",
            ),
            (
                TablePlot::bars("day", "revenue").picker(["revenue", "revenue"]),
                "names `revenue` twice",
            ),
            (
                TablePlot::bars("day", "revenue").picker(["orders"]),
                "includes every left series",
            ),
            (
                TablePlot::bars("day", "revenue")
                    .right_y("orders")
                    .picker(["revenue", "orders"]),
                "never includes `right_y`",
            ),
            (TablePlot::line("day", "revenue").stacked(), "only bars and areas stack"),
            (
                TablePlot::donut("region", "revenue").series("orders"),
                "exactly one series",
            ),
            (TablePlot::donut("region", "refunds"), "no negative values"),
            (
                TablePlot::donut("region", "revenue").picker(["revenue", "refunds"]),
                "no negative values",
            ),
        ];
        for (plot, expected) in refused {
            let error = check(plot.clone()).expect_err(expected);
            assert!(error.contains(expected), "{plot:?}: {error}");
        }
        // Nine distinct number columns: the cap, not a repeat, refuses it.
        let wide = (1..=9).fold(TableData::new().date("Day"), |table, n| {
            table.number(format!("N{n}"), Format::number())
        });
        let many = (2..=9).fold(TablePlot::line("day", "n1"), |plot, n| plot.series(format!("n{n}")));
        let error = wide.chart(many).validate_with_cap(50).expect_err("over the cap");
        assert!(error.contains("at most 8 series"), "{error}");
    }

    #[test]
    fn conversions_are_lossless() {
        assert_eq!(Num::from(u64::MAX), Num::Decimal(u64::MAX.to_string()));
        assert_eq!(Num::from(7_u64), Num::Int(7));
        let big = i128::from(i64::MAX) * 5;
        assert_eq!(
            Num::from(big),
            Num::Decimal(big.to_string()),
            "every digit of an i128 sum"
        );
        assert!(Num::Float(f64::NAN).validate().is_err());
        assert!(Num::Decimal("1.2.3".into()).validate().is_err());
        assert_eq!(Num::from_json(&json!("12.50")), Some(Num::Decimal("12.50".into())));
        assert_eq!(
            Num::from_json(&json!(u64::MAX)),
            Some(Num::Decimal(u64::MAX.to_string()))
        );
        assert_eq!(Num::from_json(&json!("x")), None);
        assert_eq!(Num::from_json(&Value::Null), None);
        let decimal: laravel::numeric::Decimal = "12.50".parse().unwrap();
        assert!(matches!(Num::from(decimal), Num::Decimal(_)));
    }

    #[test]
    fn change_is_none_against_zero() {
        assert_eq!(change(Some(&Num::Int(5)), Some(&Num::Int(0))), None);
        assert_eq!(change(Some(&Num::Int(5)), None), None);
        assert_eq!(change(Some(&Num::Int(15)), Some(&Num::Int(10))), Some(50.0));
        assert_eq!(
            change(Some(&Num::Decimal("1.5".into())), Some(&Num::Decimal("2".into()))),
            Some(-25.0)
        );
        assert_eq!(change(Some(&Num::Int(-5)), Some(&Num::Int(-10))), Some(50.0));
    }

    #[test]
    fn plain_is_exact_for_large_minor_units() {
        let euros = Format::currency("EUR").minor_units();
        assert_eq!(plain(&Num::Int(9_007_199_254_740_993), &euros), "90071992547409.93 EUR");
        assert_eq!(plain(&Num::Int(5), &euros), "0.05 EUR");
        assert_eq!(plain(&Num::Int(-1234), &euros), "-12.34 EUR");
        assert_eq!(
            plain(&Num::Decimal("12.5".into()), &Format::currency("EUR")),
            "12.5 EUR"
        );
        assert_eq!(
            plain(&Num::Int(1500), &Format::currency("JPY").minor_units()),
            "1500 JPY"
        );
        assert_eq!(plain(&Num::Decimal("0.255".into()), &Format::percent()), "25.5 %");
        assert_eq!(plain(&Num::Float(0.25), &Format::percent().decimals(1)), "25.0 %");
        assert_eq!(plain(&Num::Int(12), &Format::number().unit("kg")), "12 kg");
        assert_eq!(plain(&Num::Int(90), &Format::seconds()), "90 s");
        // Rounded values (averages) show the currency's own minor digits.
        assert_eq!(
            plain(&Num::Float(1500.4), &Format::currency("JPY").minor_units()),
            "1500 JPY"
        );
        assert_eq!(plain(&Num::Float(1.5), &Format::currency("KWD")), "1.500 KWD");
        assert_eq!(
            plain(&Num::Float(1234.5), &Format::currency("EUR").minor_units()),
            "12.35 EUR"
        );
        let tiny = format!("0.{}1", "0".repeat(45));
        assert!(!Num::Decimal(tiny).is_zero(), "exact past i128");
        assert!(Num::Decimal(format!("-0.{}", "0".repeat(45))).is_zero());
        let thirty = "123456789012345678901234567890";
        assert_eq!(plain(&Num::Decimal(thirty.into()), &Format::number()), thirty);
    }

    #[test]
    fn validation_rejects_each_malformed_card() {
        let chart = ChartData::line()
            .categories(["a", "b"])
            .series("A", [Num::Int(1), Num::Int(2)]);
        assert!(WidgetData::Chart(chart.clone()).validate().is_ok());
        let short = ChartData::line().categories(["a", "b"]).series("A", [Num::Int(1)]);
        assert!(WidgetData::Chart(short).validate().is_err(), "misaligned series");
        assert!(
            WidgetData::Chart(ChartData::line().categories(["a"]))
                .validate()
                .is_err(),
            "no series"
        );
        let mut nine = ChartData::line().categories(["a"]);
        for index in 0..9 {
            nine = nine.series(format!("s{index}"), [Num::Int(1)]);
        }
        assert!(WidgetData::Chart(nine).validate().is_err(), "nine series");
        let many = ChartData::bars()
            .categories((0..1001).map(|index| index.to_string()))
            .series("A", (0..1001).map(|_| Num::Int(1)));
        assert!(WidgetData::Chart(many).validate().is_err(), "too many categories");
        let negative = ChartData::donut().categories(["a"]).series("A", [Num::Int(-1)]);
        assert!(WidgetData::Chart(negative).validate().is_err(), "negative slice");
        let two = ChartData::donut()
            .categories(["a"])
            .series("A", [Num::Int(1)])
            .series("B", [Num::Int(1)]);
        assert!(WidgetData::Chart(two).validate().is_err(), "two-series donut");
        let thirteen = ChartData::donut()
            .categories((0..13).map(|index| index.to_string()))
            .series("A", (0..13).map(|_| Num::Int(1)));
        assert!(WidgetData::Chart(thirteen).validate().is_err(), "13 slices");
        let mut misaligned = chart.clone();
        misaligned.compare = Some(Compare {
            label: "x".into(),
            value: None,
            change: None,
            values: Some(vec![None]),
        });
        assert!(
            WidgetData::Chart(misaligned).validate().is_err(),
            "compare.values misaligned"
        );
        let bad_spark = ValueCard::count(1).spark(ChartData::bars().categories(["a"]).series("A", [Num::Int(1)]));
        assert!(WidgetData::Value(bad_spark).validate().is_err(), "spark isn't a line");
        let nan = ValueCard::new(Num::Float(f64::INFINITY), Format::number());
        assert!(WidgetData::Value(nan).validate().is_err());
        let code = ValueCard::new(Num::Int(1), Format::currency("eur"));
        assert!(WidgetData::Value(code).validate().is_err(), "lowercase code");
        let nested = TableData::new()
            .number("Total", Format::currency("EURO"))
            .rows([cells![1]]);
        assert!(WidgetData::Table(nested).validate().is_err(), "nested format");
        assert!(
            WidgetData::Progress(ProgressCard::new(Num::Int(1), 0))
                .validate()
                .is_err()
        );
        assert!(WidgetData::Progress(ProgressCard::new(None, -1)).validate().is_err());
        let wide = TableData::new().text("A").rows([cells!["x", "y"]]);
        assert!(WidgetData::Table(wide).validate().is_err(), "row length");
        let long = TableData::new().text("A").rows((0..51).map(|_| cells!["x"]));
        assert!(WidgetData::Table(long).validate().is_err(), "51 rows");
        let mut entries = KeyValueData::new();
        for index in 0..51 {
            entries = entries.entry(index.to_string(), "x", None);
        }
        assert!(WidgetData::KeyValue(entries).validate().is_err(), "51 entries");
    }

    #[test]
    fn cells_must_fit_their_columns() {
        let table = |cell: CellKind, value: Value| {
            WidgetData::Table(TableData::new().column("A", cell).rows([vec![value]])).validate()
        };
        assert!(table(CellKind::Text, json!("x")).is_ok());
        assert!(table(CellKind::Text, json!(1)).is_err());
        assert!(
            table(
                CellKind::Number {
                    format: Format::number()
                },
                json!("1.50")
            )
            .is_ok()
        );
        assert!(
            table(
                CellKind::Number {
                    format: Format::number()
                },
                json!("abc")
            )
            .is_err()
        );
        assert!(table(CellKind::Date, json!("2026-12-01")).is_ok());
        assert!(table(CellKind::Date, json!("2026-12-01T00:00:00Z")).is_err());
        assert!(table(CellKind::Instant, json!("2026-12-01T10:00:00Z")).is_ok());
        assert!(table(CellKind::Instant, json!("2026-12-01T10:00:00+01:00")).is_err());
        assert!(table(CellKind::Badge { tones: vec![] }, json!("paid")).is_ok());
        assert!(table(CellKind::Badge { tones: vec![] }, json!(["paid"])).is_err());
        assert!(table(CellKind::Actor, json!({ "kind": "agent", "id": "agent:x" })).is_ok());
        assert!(
            table(CellKind::Actor, json!("user:1")).is_err(),
            "ids are never parsed for a kind"
        );
        assert!(
            table(
                CellKind::Record {
                    resource: "orders".into()
                },
                json!(7)
            )
            .is_ok()
        );
        assert!(
            table(
                CellKind::Record {
                    resource: "orders".into()
                },
                json!(1.5)
            )
            .is_err()
        );
        assert!(table(CellKind::Text, Value::Null).is_ok());
    }

    #[test]
    fn cards_serialize_to_the_pinned_wire_shapes() {
        let card = ValueCard::new(Num::Int(123_456), Format::currency("EUR").minor_units())
            .compare_with(Num::Int(100_000), "vs previous 30 days");
        assert_eq!(
            serde_json::to_value(WidgetData::Value(card)).unwrap(),
            json!({ "kind": "value", "value": 123_456, "format": { "type": "currency", "code": "EUR", "minor_units": true },
                    "label": null, "tone": null, "compare": { "label": "vs previous 30 days", "value": 100_000, "change": 23.456, "values": null },
                    "spark": null, "polarity": "higher_is_better" })
        );
        let chart = ChartData::bars()
            .stacked()
            .categories(["Paid"])
            .series("Orders", [Num::Decimal("1.50".into())]);
        assert_eq!(
            serde_json::to_value(WidgetData::Chart(chart)).unwrap(),
            json!({ "kind": "chart", "chart": "bar", "stacked": true, "horizontal": false, "x": { "type": "category" },
                    "categories": ["Paid"], "series": [{ "key": "s1", "label": "Orders", "values": ["1.50"], "tone": null }],
                    "format": { "type": "number", "decimals": null, "unit": null }, "total": null, "compare": null })
        );
        let monday: Date = "2026-11-30".parse().unwrap();
        for (chart, bucket) in [
            (ChartData::line().days([monday]), "day"),
            (ChartData::line().weeks([monday]), "week"),
            (ChartData::line().months([monday]), "month"),
        ] {
            let chart = serde_json::to_value(WidgetData::Chart(chart)).unwrap();
            assert_eq!(
                chart["x"],
                json!({ "type": "date", "bucket": bucket }),
                "the bucket names on the wire"
            );
        }
        let progress = ProgressCard::new(None, 10).lower_is_better();
        assert_eq!(
            serde_json::to_value(WidgetData::Progress(progress)).unwrap(),
            json!({ "kind": "progress", "value": null, "target": 10, "format": { "type": "number", "decimals": null, "unit": null }, "label": null, "polarity": "lower_is_better" })
        );
        let table = TableData::new()
            .actor("Actor")
            .record("Order", "orders")
            .rows([cells![ActorRef::new(ActorKind::Agent, "agent:x"), "A-1"]]);
        assert_eq!(
            serde_json::to_value(WidgetData::Table(table)).unwrap(),
            json!({ "kind": "table", "columns": [
                { "key": "actor", "label": "Actor", "cell": { "type": "actor" } },
                { "key": "order", "label": "Order", "cell": { "type": "record", "resource": "orders" } }
            ], "rows": [[{ "kind": "agent", "id": "agent:x" }, "A-1"]], "empty_text": null })
        );
        let entries = KeyValueData::new().entry("Database", "ok", Some(Tone::Positive));
        assert_eq!(
            serde_json::to_value(WidgetData::KeyValue(entries)).unwrap(),
            json!({ "kind": "key_value", "entries": [{ "label": "Database", "value": "ok", "format": null, "tone": "positive" }] })
        );
    }

    #[test]
    fn summaries_name_stats_chips_and_a_bound_period() {
        let mut item = ItemResult {
            id: "pulse".into(),
            kind: ItemKind::Widget,
            title: "Pulse".into(),
            resource: None,
            metric: None,
            tab: None,
            range: None,
            ranges: Vec::new(),
            period: Some(ItemPeriod {
                start: "2026-03-01".into(),
                end: "2026-03-31".into(),
                timezone: "UTC".into(),
            }),
            computed_at: "2026-12-03T10:04:00Z".parse().unwrap(),
            cached: true,
            outcome: ItemOutcome::Data(WidgetData::Stats(
                StatsData::new()
                    .stat("One", ValueCard::count(1))
                    .stat("Two", ValueCard::count(2).compare_with(Num::Int(1), "vs before")),
            )),
            actors: None,
            records: None,
            localized: false,
        };
        assert_eq!(
            summary_line(&item),
            "Pulse (2026-03-01 – 2026-03-31): One 1; Two 2, +100.0 % vs before"
        );
        item.outcome = ItemOutcome::Data(WidgetData::Chart(
            ChartData::bars()
                .categories(["a"])
                .series("x", [Num::Int(1)])
                .stat("Today", Num::Int(4), Format::count()),
        ));
        assert!(summary_line(&item).ends_with(", Today 4"), "{}", summary_line(&item));
        // Five chips, or chips on a sparkline, don't validate.
        let mut chart = ChartData::line().categories(["a"]).series("x", [Num::Int(1)]);
        for label in ["a", "b", "c", "d", "e"] {
            chart = chart.stat(label, Num::Int(1), Format::count());
        }
        assert!(WidgetData::Chart(chart.clone()).validate().is_err());
        assert!(WidgetData::Value(ValueCard::count(1).spark(chart)).validate().is_err());
        let nine = (0..9).fold(StatsData::new(), |data, index| {
            data.stat(index.to_string(), ValueCard::count(1))
        });
        assert!(WidgetData::Stats(nine).validate().is_err());
    }

    #[test]
    fn the_envelope_flattens_its_outcome_and_publishes_no_actors() {
        let item = ItemResult {
            id: "metric:orders:revenue".into(),
            kind: ItemKind::Metric,
            title: "Revenue".into(),
            resource: Some("orders".into()),
            metric: Some("revenue".into()),
            tab: None,
            range: Some(Range::Days(30)),
            ranges: vec![Range::Days(7), Range::Days(30)],
            period: None,
            computed_at: "2026-12-03T10:04:00Z".parse().unwrap(),
            cached: false,
            outcome: ItemOutcome::Data(WidgetData::Value(ValueCard::count(3))),
            actors: Some(crate::actors::ActorNames::default()),
            records: None,
            localized: false,
        };
        let value = serde_json::to_value(&item).unwrap();
        assert_eq!(value["range"], "30d");
        assert_eq!(value["data"]["kind"], "value");
        assert!(value.get("records").is_none());
        assert!(value.get("localized").is_none(), "omitted when false");
        let failed = ItemResult {
            outcome: ItemOutcome::Error(ErrorBody::of(&BackroomError::NotFound, "t-1")),
            actors: None,
            ..item
        };
        let value = serde_json::to_value(&failed).unwrap();
        assert_eq!(
            value["error"],
            json!({ "code": "not_found", "message": "Not found.", "key": "error.not_found", "params": {}, "trace_id": "t-1" })
        );
        assert!(value.get("data").is_none() && value.get("actors").is_none());
        let schema = schemars::schema_for!(ItemsOutput).to_value();
        let text = schema.to_string();
        assert!(
            !text.contains("\"actors\""),
            "the published schema has no `actors`: {text}"
        );
        assert!(text.contains("\"records\""));
    }

    fn days(count: usize) -> Vec<String> {
        (1..=count).map(|day| format!("2026-12-{day:02}")).collect()
    }

    fn values(chart: &ChartData) -> Vec<(String, Option<Num>)> {
        chart
            .stats
            .iter()
            .map(|stat| (stat.label.clone(), stat.value.clone()))
            .collect()
    }

    /// One series: the total is every bucket's exact sum, the others leave out a running last
    /// bucket.
    #[test]
    fn summarize_computes_header_figures_at_once() {
        let chart = ChartData::line()
            .categories(days(4))
            .series(
                "Revenue",
                [Some(Num::Int(10)), None, Some(Num::Int(30)), Some(Num::Int(1))],
            )
            .format(Format::count())
            .exclude_last_bucket()
            .summarize((
                ChartSummary::total(),
                ChartSummary::avg(),
                ChartSummary::min(),
                ChartSummary::max(),
            ));
        assert_eq!(chart.validate(false), Ok(()));
        assert_eq!(
            values(&chart),
            [
                ("Total".to_owned(), Some(Num::Int(41))),
                ("Avg".to_owned(), Some(Num::Float(20.0))),
                ("Min".to_owned(), Some(Num::Int(10))),
                ("Max".to_owned(), Some(Num::Int(30))),
            ]
        );
        // Only the last bucket has a value: it is all there is, so it counts.
        let sparse = ChartData::bars()
            .categories(days(3))
            .series("Revenue", [None, None, Some(Num::Int(5))])
            .exclude_last_bucket()
            .summarize(ChartSummary::max());
        assert_eq!(values(&sparse), [("Max".to_owned(), Some(Num::Int(5)))]);
        // No values at all: "—".
        let empty = ChartData::bars()
            .categories(days(2))
            .series("Revenue", [None::<Num>, None])
            .summarize([ChartSummary::total(), ChartSummary::median()]);
        assert_eq!(
            values(&empty),
            [("Total".to_owned(), None), ("Median".to_owned(), None)]
        );
    }

    /// Stacked bars read each category's sum over every series, hidden ones too; unstacked
    /// series name one with `summarize_series`, whose total is that series' own sum.
    #[test]
    fn stacked_charts_sum_their_series_and_others_pick_one() {
        let stacked = ChartData::bars()
            .stacked()
            .categories(days(2))
            .series("Paid", [Num::Int(1), Num::Int(2)])
            .series("Refunded", [Num::Int(10), Num::Int(20)])
            .hide("Refunded")
            .summarize((ChartSummary::total(), ChartSummary::max()));
        assert_eq!(stacked.validate(false), Ok(()));
        assert_eq!(
            values(&stacked),
            [
                ("Total".to_owned(), Some(Num::Int(33))),
                ("Max".to_owned(), Some(Num::Int(22)))
            ]
        );
        let lines = || {
            ChartData::line()
                .categories(days(2))
                .series("Paid", [Num::Int(1), Num::Int(2)])
                .with_series(Series::new("Refunded", [Num::Int(10), Num::Int(20)]).key("refunded"))
        };
        assert_eq!(
            lines().summarize(ChartSummary::total()).validate(false),
            Err("a multi-series chart needs summarize_series(key, ...) unless stacked".to_owned())
        );
        // Stacked lines don't stack on screen, so they need a series too.
        assert!(
            lines()
                .stacked()
                .summarize(ChartSummary::total())
                .validate(false)
                .is_err()
        );
        let one = lines().summarize_series("refunded", ChartSummary::total());
        assert_eq!(one.validate(false), Ok(()));
        assert_eq!(values(&one), [("Total".to_owned(), Some(Num::Int(30)))]);
        assert_eq!(
            lines().summarize_series("nope", ChartSummary::total()).validate(false),
            Err("summarize_series(`nope`) matches no series".to_owned())
        );
        let twice = lines()
            .with_series(Series::new("Again", [Num::Int(1), Num::Int(1)]).key("refunded"))
            .summarize_series("refunded", ChartSummary::total());
        assert_eq!(
            twice.validate(false),
            Err("summarize_series(`refunded`) matches more than one series".to_owned())
        );
    }

    /// Every misuse is kept and refused when the chart is checked, whichever path checks it.
    #[test]
    fn misused_summaries_are_refused_when_checked() {
        let line = || {
            ChartData::line()
                .categories(days(2))
                .series("x", [Num::Int(1), Num::Int(2)])
        };
        let refused = |chart: ChartData| chart.validate(false).err().unwrap_or_default();
        assert_eq!(
            refused(ChartData::line().categories(days(2)).summarize(ChartSummary::total())),
            "call summarize() after adding series"
        );
        assert_eq!(
            refused(line().summarize(ChartSummary::total()).summarize(ChartSummary::max())),
            "summarize() can only be called once"
        );
        assert_eq!(
            refused(line().summarize(ChartSummary::total()).exclude_last_bucket()),
            "call exclude_last_bucket() before summarize()"
        );
        assert_eq!(
            refused(line().exclude_last_bucket()),
            "exclude_last_bucket() requires summarize()"
        );
        assert_eq!(
            refused(
                ChartData::donut()
                    .categories(["a"])
                    .series("x", [Num::Int(1)])
                    .summarize(ChartSummary::total())
            ),
            "a donut shows its total in the ring"
        );
        // Checked before a scatter's own rules return.
        assert_eq!(
            refused(scatter(2).summarize(ChartSummary::max())),
            "a scatter chart can't use summarize(); add stat() directly"
        );
        assert_eq!(
            refused(line().summarize(ChartSummary::p(100))),
            "a percentile must be between 0 and 100 (exclusive)"
        );
        // Four figures in all, `stat` ones included.
        let crowded = line()
            .stat("a", Num::Int(1), Format::count())
            .stat("b", Num::Int(1), Format::count())
            .summarize((ChartSummary::total(), ChartSummary::avg(), ChartSummary::max()));
        assert_eq!(refused(crowded), "a chart has at most 4 header figures");
        // A misaligned series fails whole: no figure is added.
        let misaligned = ChartData::line()
            .categories(days(3))
            .series("x", [Num::Int(1), Num::Int(2)])
            .summarize(ChartSummary::total());
        assert!(misaligned.stats.is_empty());
        assert_eq!(refused(misaligned), "series `x` doesn't have one value per category");
        // A sparkline has no header figures, summarized or not.
        let spark = line().summarize(ChartSummary::max());
        assert_eq!(
            WidgetData::Value(ValueCard::count(1).spark(spark.clone())).validate(),
            Err("a sparkline has no header figures".to_owned())
        );
        assert!(
            WidgetData::Chart(spark).checked(Shape::Chart).is_ok(),
            "on a chart they are its header figures"
        );
    }

    /// A chart whose total is an average names it so on the wire; `avg()` reads that average and
    /// `total()` is refused.
    #[test]
    fn an_average_total_is_marked_and_summarized_as_one() {
        let chart = ChartData::area()
            .categories(days(2))
            .series("Basket", [Num::Float(2.0), Num::Float(4.0)])
            .average_total(Num::Float(2.5));
        let wire = serde_json::to_value(WidgetData::Chart(chart.clone())).unwrap();
        assert_eq!(wire["total_kind"], json!("average"));
        assert_eq!(wire["total"], json!(2.5));
        let plain = serde_json::to_value(WidgetData::Chart(
            ChartData::area().categories(["a"]).series("x", [Num::Int(1)]),
        ))
        .unwrap();
        assert!(plain.get("total_kind").is_none(), "absent for a plain total");
        let averaged = chart.clone().summarize((ChartSummary::avg(), ChartSummary::max()));
        assert_eq!(
            values(&averaged),
            [
                ("Avg".to_owned(), Some(Num::Float(2.5))),
                ("Max".to_owned(), Some(Num::Float(4.0)))
            ]
        );
        assert_eq!(
            chart.clone().summarize(ChartSummary::total()).validate(false),
            Err(NO_AVERAGE_TOTAL.to_owned())
        );
        assert_eq!(
            chart
                .summarize(ChartSummary::max())
                .average_total(Num::Int(1))
                .validate(false),
            Err("call average_total() before summarize()".to_owned())
        );
        let mut scatter = scatter(1);
        scatter.total_kind = Some(TotalKind::Average);
        assert_eq!(
            scatter.validate(false),
            Err("a scatter chart can't have a total kind".to_owned())
        );
    }

    /// The text summary names an average as one and never repeats the total before the figures
    /// that stand in for it.
    #[test]
    fn the_text_summary_names_averages_and_shows_figures_once() {
        let line = |data: ChartData| {
            let item = ItemResult {
                id: "trend".into(),
                kind: ItemKind::Widget,
                title: "Trend".into(),
                resource: None,
                metric: None,
                tab: None,
                range: None,
                ranges: Vec::new(),
                period: None,
                computed_at: "2026-12-03T10:04:00Z".parse().unwrap(),
                cached: false,
                outcome: ItemOutcome::Data(WidgetData::Chart(data)),
                actors: None,
                records: None,
                localized: false,
            };
            summary_line(&item)
        };
        let chart = || {
            ChartData::line()
                .categories(["a", "b"])
                .series("x", [Num::Int(2), Num::Int(4)])
                .format(Format::count())
        };
        assert_eq!(
            line(chart().total(Num::Int(6))),
            "Trend: 2 categories × 1 series, total 6"
        );
        assert_eq!(
            line(chart().average_total(Num::Float(3.0))),
            "Trend: 2 categories × 1 series, avg 3"
        );
        assert_eq!(
            line(
                chart()
                    .total(Num::Int(6))
                    .summarize((ChartSummary::total(), ChartSummary::max()))
            ),
            "Trend: 2 categories × 1 series, Total 6, Max 4"
        );
    }
}
