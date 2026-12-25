//! An action's structured result (`ActionResponse::view`): its checks, its stored form,
//! and its per-viewer projection.
//!
//! [`WidgetData`] is serialize-only, so results that are kept (a run's, an approval's) hold a
//! [`StoredView`]: a versioned, tagged copy of the widget data shapes with every number as exact text.
//! [`StoredView::decode`] reads it back and re-validates it, and fails closed: an unknown version,
//! shape or number form is "unavailable", never a guess.
//!
//! Record cells are projected per viewer (`project`): each `Record` column's keys are looked up
//! in one batch under the viewer's `Get` scope, and a key the viewer can't open becomes `null`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::PanelRuntime;
use crate::action::{Download, Visit, WithheldReveal};
use crate::actors::ActorNames;
use crate::context::{ActorKind, AdminContext, Surface};
use crate::data::{
    ActorRef, CellKind, ChartData, ChartKind, ChartStat, Compare, Format, KeyValueData, KeyValueEntry, LinkCell, Num,
    Polarity, ProgressCard, RecordTitle, RecordTitlesBySlug, Series, Stat, StatsData, TableColumn, TableData,
    TablePlot, ValueCard, WidgetData, XAxis,
};
use crate::metric::Bucketing;
use crate::security::Op;
use crate::security::can_read_field;
use crate::security::enforce::authorize;
use crate::widget::Tone;

/// The stored form's version.
const VERSION: u64 = 1;

/// Shown in place of a stored view that can't be read back.
pub const VIEW_UNAVAILABLE: &str = "This result can't be displayed.";

/// A response as it is kept: what the action reported, with the view in its stored form and a
/// [`WithheldReveal`] in place of any secret. Never holds a secret's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct StoredResult {
    /// The message.
    pub message: Option<String>,
    /// Its tone.
    pub tone: Tone,
    /// Data for API and agent callers.
    pub data: Value,
    /// The structured result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<StoredView>,
    /// A record to open next.
    pub visit: Option<Visit>,
    /// A file to fetch.
    pub download: Option<Download>,
    /// A link to open next.
    pub open: Option<Value>,
    /// The secret that was shown, without its value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revealed: Option<WithheldReveal>,
    /// The artifact the action staged (its id, route kind and name), never a URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<crate::files::StoredArtifact>,
}

/// A view as it is stored: `{"v": 1, "data": {"kind": "<shape>", "body": {..}}}`, numbers as
/// tagged exact text (`{"int": "12"}`, `{"dec": "12.50"}`, `{"float": "0.25"}`), table cells
/// tagged by type. It holds the JSON as read, so a stored result with a view this version can't
/// read still parses; [`decode`](Self::decode) is where it fails, closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StoredView(Value);

impl StoredView {
    /// The stored form of `data`.
    pub fn encode(data: &WidgetData) -> Self {
        let body = StoredData::of(data);
        Self(serde_json::json!({
            "v": VERSION,
            "data": serde_json::to_value(body).unwrap_or(Value::Null),
        }))
    }

    /// The data back, re-validated as the response was; `None` (logged) for an unknown version,
    /// shape, or number form, or data that no longer validates.
    pub fn decode(&self) -> Option<WidgetData> {
        let decoded = self.read();
        if let Err(problem) = &decoded {
            tracing::warn!(problem = %problem, "backroom: a stored action view can't be read back; it shows as unavailable");
        }
        decoded.ok()
    }

    fn read(&self) -> Result<WidgetData, String> {
        let object = self.0.as_object().ok_or("the stored view isn't an object")?;
        if object.len() != 2 || object.get("v").and_then(Value::as_u64) != Some(VERSION) {
            return Err(format!("the stored view isn't version {VERSION}"));
        }
        let data = object.get("data").cloned().ok_or("the stored view has no data")?;
        let stored: StoredData = serde_json::from_value(data).map_err(|error| error.to_string())?;
        let data = stored.into_data()?;
        data.validate()?;
        Ok(data)
    }

    /// The JSON as stored.
    pub const fn as_value(&self) -> &Value {
        &self.0
    }
}

// --- The stored shapes ----------------------------------------------------------------------------

/// A number as exact text, tagged by its form.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum StoredNum {
    /// A JSON integer's digits (`i64` or `u64`).
    Int(String),
    /// An exact decimal's digits.
    Dec(String),
    /// A finite float's shortest round-trip text.
    Float(String),
}

impl StoredNum {
    fn of(num: &Num) -> Self {
        match num {
            Num::Int(value) => Self::Int(value.to_string()),
            Num::Decimal(text) => Self::Dec(text.clone()),
            Num::Float(value) => Self::Float(value.to_string()),
        }
    }

    fn into_num(self) -> Result<Num, String> {
        match self {
            Self::Int(text) => text
                .parse::<i64>()
                .map(Num::Int)
                .map_err(|_| format!("`{text}` isn't an integer")),
            Self::Dec(text) => {
                let num = Num::Decimal(text);
                num.validate()?;
                Ok(num)
            }
            Self::Float(text) => float(&text).map(Num::Float),
        }
    }
}

fn float(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("`{text}` isn't a finite number"))
}

fn nums(values: &[Option<Num>]) -> Vec<Option<StoredNum>> {
    values.iter().map(|value| value.as_ref().map(StoredNum::of)).collect()
}

fn into_nums(values: Vec<Option<StoredNum>>) -> Result<Vec<Option<Num>>, String> {
    values
        .into_iter()
        .map(|value| value.map(StoredNum::into_num).transpose())
        .collect()
}

fn into_num(value: Option<StoredNum>) -> Result<Option<Num>, String> {
    value.map(StoredNum::into_num).transpose()
}

/// A table cell (or a key-value entry's value), tagged by its JSON type; numbers as exact text.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum StoredCell {
    /// `null`.
    Null,
    /// A JSON number.
    Num(StoredNum),
    /// A string.
    Text(String),
    /// A boolean.
    Bool(bool),
    /// An array or object (an actor cell).
    Json(Value),
}

impl StoredCell {
    fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::String(text) => Self::Text(text.clone()),
            Value::Number(number) => Self::Num(if let Some(int) = number.as_i64() {
                StoredNum::Int(int.to_string())
            } else if let Some(unsigned) = number.as_u64() {
                StoredNum::Int(unsigned.to_string())
            } else {
                StoredNum::Float(number.as_f64().unwrap_or_default().to_string())
            }),
            Value::Array(_) | Value::Object(_) => Self::Json(value.clone()),
        }
    }

    fn into_value(self) -> Result<Value, String> {
        Ok(match self {
            Self::Null => Value::Null,
            Self::Bool(flag) => Value::Bool(flag),
            Self::Text(text) => Value::String(text),
            Self::Num(StoredNum::Int(text)) => match text.parse::<i64>() {
                Ok(int) => Value::from(int),
                Err(_) => Value::from(text.parse::<u64>().map_err(|_| format!("`{text}` isn't an integer"))?),
            },
            Self::Num(StoredNum::Float(text)) => serde_json::Number::from_f64(float(&text)?)
                .map(Value::Number)
                .ok_or_else(|| format!("`{text}` isn't a finite number"))?,
            Self::Num(StoredNum::Dec(_)) => return Err("a cell holds a decimal outside a string".to_owned()),
            Self::Json(value) if value.is_array() || value.is_object() => value,
            Self::Json(_) => return Err("a tagged JSON cell holds a scalar".to_owned()),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCompare {
    label: String,
    value: Option<StoredNum>,
    change: Option<String>,
    values: Option<Vec<Option<StoredNum>>>,
}

impl StoredCompare {
    fn of(compare: &Compare) -> Self {
        Self {
            label: compare.label.clone(),
            value: compare.value.as_ref().map(StoredNum::of),
            change: compare.change.map(|change| change.to_string()),
            values: compare.values.as_deref().map(nums),
        }
    }

    fn into_compare(self) -> Result<Compare, String> {
        Ok(Compare {
            label: self.label,
            value: into_num(self.value)?,
            change: self.change.as_deref().map(float).transpose()?,
            values: self.values.map(into_nums).transpose()?,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredValueCard {
    value: Option<StoredNum>,
    format: Format,
    label: Option<String>,
    tone: Option<Tone>,
    compare: Option<StoredCompare>,
    spark: Option<StoredChart>,
    polarity: Polarity,
}

impl StoredValueCard {
    fn of(card: &ValueCard) -> Self {
        Self {
            value: card.value.as_ref().map(StoredNum::of),
            format: card.format.clone(),
            label: card.label.clone(),
            tone: card.tone,
            compare: card.compare.as_ref().map(StoredCompare::of),
            spark: card.spark.as_ref().map(StoredChart::of),
            polarity: card.polarity,
        }
    }

    fn into_card(self) -> Result<ValueCard, String> {
        Ok(ValueCard {
            value: into_num(self.value)?,
            format: self.format,
            label: self.label,
            tone: self.tone,
            compare: self.compare.map(StoredCompare::into_compare).transpose()?,
            spark: self.spark.map(StoredChart::into_chart).transpose()?,
            polarity: self.polarity,
        })
    }
}

/// A chart's header figure.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredChartStat {
    label: String,
    value: Option<StoredNum>,
    format: Format,
    tone: Option<Tone>,
}

/// A stats card's entry.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredStat {
    title: String,
    card: StoredValueCard,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredStats {
    stats: Vec<StoredStat>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum StoredBucket {
    Day,
    Week,
    Month,
    Hour,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum StoredAxis {
    Date {
        bucket: StoredBucket,
    },
    Instant {
        bucket: StoredBucket,
    },
    Category,
    /// A scatter's numbers.
    Number,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPoint {
    x: StoredNum,
    y: StoredNum,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSeries {
    key: String,
    label: String,
    values: Vec<Option<StoredNum>>,
    tone: Option<Tone>,
    /// Series stored before start shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
    /// A scatter series' points; series stored before have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    points: Vec<StoredPoint>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredChart {
    chart: ChartKind,
    stacked: bool,
    horizontal: bool,
    x: StoredAxis,
    categories: Vec<String>,
    series: Vec<StoredSeries>,
    format: Format,
    total: Option<StoredNum>,
    /// What the total stands for; charts stored before have a plain total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    total_kind: Option<crate::data::TotalKind>,
    compare: Option<StoredCompare>,
    /// Charts stored before header figures read as having none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stats: Vec<StoredChartStat>,
    /// Charts stored before read as without a table.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    with_table: bool,
    /// Charts an older release stored have no total line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    total_line: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    totals: Option<Vec<Option<StoredNum>>>,
    /// A scatter's x format and the axes' names; charts stored before have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x_format: Option<Format>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    y_label: Option<String>,
}

const fn stored_bucket(bucket: Bucketing) -> StoredBucket {
    match bucket {
        Bucketing::Weekly => StoredBucket::Week,
        Bucketing::Monthly => StoredBucket::Month,
        Bucketing::Hourly => StoredBucket::Hour,
        _ => StoredBucket::Day,
    }
}

const fn bucketing(bucket: StoredBucket) -> Bucketing {
    match bucket {
        StoredBucket::Day => Bucketing::Daily,
        StoredBucket::Week => Bucketing::Weekly,
        StoredBucket::Month => Bucketing::Monthly,
        StoredBucket::Hour => Bucketing::Hourly,
    }
}

impl StoredChart {
    fn of(chart: &ChartData) -> Self {
        Self {
            chart: chart.chart,
            stacked: chart.stacked,
            horizontal: chart.horizontal,
            x: match chart.x {
                XAxis::Date { bucket } => StoredAxis::Date {
                    bucket: stored_bucket(bucket),
                },
                XAxis::Instant { bucket } => StoredAxis::Instant {
                    bucket: stored_bucket(bucket),
                },
                XAxis::Category => StoredAxis::Category,
                XAxis::Number => StoredAxis::Number,
            },
            categories: chart.categories.clone(),
            series: chart
                .series
                .iter()
                .map(|series| StoredSeries {
                    key: series.key.clone(),
                    label: series.label.clone(),
                    values: nums(&series.values),
                    tone: series.tone,
                    hidden: series.hidden,
                    points: series
                        .points
                        .iter()
                        .map(|point| StoredPoint {
                            x: StoredNum::of(&point.x),
                            y: StoredNum::of(&point.y),
                            label: point.label.clone(),
                        })
                        .collect(),
                })
                .collect(),
            format: chart.format.clone(),
            total: chart.total.as_ref().map(StoredNum::of),
            total_kind: chart.total_kind,
            compare: chart.compare.as_ref().map(StoredCompare::of),
            stats: chart
                .stats
                .iter()
                .map(|stat| StoredChartStat {
                    label: stat.label.clone(),
                    value: stat.value.as_ref().map(StoredNum::of),
                    format: stat.format.clone(),
                    tone: stat.tone,
                })
                .collect(),
            with_table: chart.with_table,
            total_line: chart.total_line,
            totals: chart.totals.as_deref().map(nums),
            x_format: chart.x_format.clone(),
            x_label: chart.x_label.clone(),
            y_label: chart.y_label.clone(),
        }
    }

    fn into_chart(self) -> Result<ChartData, String> {
        Ok(ChartData {
            chart: self.chart,
            stacked: self.stacked,
            horizontal: self.horizontal,
            x: match self.x {
                StoredAxis::Date { bucket } => XAxis::Date {
                    bucket: bucketing(bucket),
                },
                StoredAxis::Instant { bucket } => XAxis::Instant {
                    bucket: bucketing(bucket),
                },
                StoredAxis::Category => XAxis::Category,
                StoredAxis::Number => XAxis::Number,
            },
            categories: self.categories,
            series: self
                .series
                .into_iter()
                .map(|series| {
                    Ok(Series {
                        key: series.key,
                        label: series.label,
                        values: into_nums(series.values)?,
                        tone: series.tone,
                        hidden: series.hidden,
                        points: series
                            .points
                            .into_iter()
                            .map(|point| {
                                Ok(crate::data::ScatterPoint {
                                    x: point.x.into_num()?,
                                    y: point.y.into_num()?,
                                    label: point.label,
                                })
                            })
                            .collect::<Result<_, String>>()?,
                    })
                })
                .collect::<Result<_, String>>()?,
            format: self.format,
            total: into_num(self.total)?,
            total_kind: self.total_kind,
            compare: self.compare.map(StoredCompare::into_compare).transpose()?,
            stats: self
                .stats
                .into_iter()
                .map(|stat| {
                    Ok(ChartStat {
                        label: stat.label,
                        value: into_num(stat.value)?,
                        format: stat.format,
                        tone: stat.tone,
                    })
                })
                .collect::<Result<_, String>>()?,
            with_table: self.with_table,
            total_line: self.total_line,
            totals: self.totals.map(into_nums).transpose()?,
            tones: Vec::new(),
            x_format: self.x_format,
            x_label: self.x_label,
            y_label: self.y_label,
            unmatched_hides: Vec::new(),
            // A stored chart's summaries are already among its stats.
            exclude_last: false,
            summarized: false,
            summary_error: None,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredProgress {
    value: Option<StoredNum>,
    target: StoredNum,
    format: Format,
    label: Option<String>,
    polarity: Polarity,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum StoredCellKind {
    Text,
    Number {
        format: Format,
    },
    Date,
    Instant,
    Badge {
        tones: Vec<(StoredCell, Tone)>,
    },
    Actor,
    Record {
        resource: String,
    },
    Delta {
        format: Format,
        polarity: Polarity,
    },
    /// A link cell.
    Link,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredColumn {
    key: String,
    label: String,
    cell: StoredCellKind,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredTable {
    columns: Vec<StoredColumn>,
    rows: Vec<Vec<StoredCell>>,
    empty_text: Option<String>,
    /// Tables stored before have none of these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    totals: Option<Vec<StoredCell>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chart: Option<TablePlot>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    sortable: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    export_csv: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    more: Option<LinkCell>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEntry {
    label: String,
    value: StoredCell,
    format: Option<Format>,
    tone: Option<Tone>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    code: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredKeyValue {
    entries: Vec<StoredEntry>,
}

/// The shapes, adjacently tagged: `{"kind": "table", "body": {..}}`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "snake_case", deny_unknown_fields)]
enum StoredData {
    Value(StoredValueCard),
    Chart(StoredChart),
    Progress(StoredProgress),
    Table(StoredTable),
    KeyValue(StoredKeyValue),
    Stats(StoredStats),
}

fn cells(values: &[Value]) -> Vec<StoredCell> {
    values.iter().map(StoredCell::of).collect()
}

fn into_values(cells: Vec<StoredCell>) -> Result<Vec<Value>, String> {
    cells.into_iter().map(StoredCell::into_value).collect()
}

impl StoredData {
    fn of(data: &WidgetData) -> Self {
        match data {
            WidgetData::Value(card) => Self::Value(StoredValueCard::of(card)),
            WidgetData::Stats(data) => Self::Stats(StoredStats {
                stats: data
                    .stats
                    .iter()
                    .map(|stat| StoredStat {
                        title: stat.title.clone(),
                        card: StoredValueCard::of(&stat.card),
                    })
                    .collect(),
            }),
            WidgetData::Chart(chart) => Self::Chart(StoredChart::of(chart)),
            WidgetData::Progress(card) => Self::Progress(StoredProgress {
                value: card.value.as_ref().map(StoredNum::of),
                target: StoredNum::of(&card.target),
                format: card.format.clone(),
                label: card.label.clone(),
                polarity: card.polarity,
            }),
            WidgetData::Table(table) => Self::Table(StoredTable {
                columns: table
                    .columns
                    .iter()
                    .map(|column| StoredColumn {
                        key: column.key.clone(),
                        label: column.label.clone(),
                        cell: match &column.cell {
                            CellKind::Text => StoredCellKind::Text,
                            CellKind::Number { format } => StoredCellKind::Number { format: format.clone() },
                            CellKind::Date => StoredCellKind::Date,
                            CellKind::Instant => StoredCellKind::Instant,
                            CellKind::Badge { tones } => StoredCellKind::Badge {
                                tones: tones
                                    .iter()
                                    .map(|(value, tone)| (StoredCell::of(value), *tone))
                                    .collect(),
                            },
                            CellKind::Actor => StoredCellKind::Actor,
                            CellKind::Record { resource } => StoredCellKind::Record {
                                resource: resource.clone(),
                            },
                            CellKind::Delta { format, polarity } => StoredCellKind::Delta {
                                format: format.clone(),
                                polarity: *polarity,
                            },
                            CellKind::Link => StoredCellKind::Link,
                        },
                    })
                    .collect(),
                rows: table.rows.iter().map(|row| cells(row)).collect(),
                empty_text: table.empty_text.clone(),
                totals: table.totals.as_deref().map(cells),
                chart: table.chart.clone(),
                sortable: table.sortable,
                export_csv: table.export_csv,
                more: table.more.clone(),
            }),
            WidgetData::KeyValue(data) => Self::KeyValue(StoredKeyValue {
                entries: data
                    .entries
                    .iter()
                    .map(|entry| StoredEntry {
                        label: entry.label.clone(),
                        value: StoredCell::of(&entry.value),
                        format: entry.format.clone(),
                        tone: entry.tone,
                        code: entry.code,
                    })
                    .collect(),
            }),
        }
    }

    fn into_data(self) -> Result<WidgetData, String> {
        Ok(match self {
            Self::Value(card) => WidgetData::Value(card.into_card()?),
            Self::Stats(data) => WidgetData::Stats(StatsData {
                stats: data
                    .stats
                    .into_iter()
                    .map(|stat| {
                        Ok(Stat {
                            title: stat.title,
                            card: stat.card.into_card()?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            }),
            Self::Chart(chart) => WidgetData::Chart(chart.into_chart()?),
            Self::Progress(card) => WidgetData::Progress(ProgressCard {
                value: into_num(card.value)?,
                target: card.target.into_num()?,
                format: card.format,
                label: card.label,
                polarity: card.polarity,
            }),
            Self::Table(table) => WidgetData::Table(TableData {
                // A table an older release stored may repeat a key (two `Amount` columns): it gets the
                // builder's suffixes, so it still reads back.
                columns: crate::data::dedupe_keys(
                    table
                        .columns
                        .into_iter()
                        .map(|column| {
                            Ok(TableColumn {
                                key: column.key,
                                label: column.label,
                                cell: match column.cell {
                                    StoredCellKind::Text => CellKind::Text,
                                    StoredCellKind::Number { format } => CellKind::Number { format },
                                    StoredCellKind::Date => CellKind::Date,
                                    StoredCellKind::Instant => CellKind::Instant,
                                    StoredCellKind::Badge { tones } => CellKind::Badge {
                                        tones: tones
                                            .into_iter()
                                            .map(|(value, tone)| Ok((value.into_value()?, tone)))
                                            .collect::<Result<_, String>>()?,
                                    },
                                    StoredCellKind::Actor => CellKind::Actor,
                                    StoredCellKind::Record { resource } => CellKind::Record { resource },
                                    StoredCellKind::Delta { format, polarity } => CellKind::Delta { format, polarity },
                                    StoredCellKind::Link => CellKind::Link,
                                },
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?,
                ),
                rows: table.rows.into_iter().map(into_values).collect::<Result<_, String>>()?,
                empty_text: table.empty_text,
                totals: table.totals.map(into_values).transpose()?,
                chart: table.chart,
                sortable: table.sortable,
                export_csv: table.export_csv,
                more: table.more,
                problems: Vec::new(),
            }),
            Self::KeyValue(data) => WidgetData::KeyValue(KeyValueData {
                entries: data
                    .entries
                    .into_iter()
                    .map(|entry| {
                        Ok(KeyValueEntry {
                            label: entry.label,
                            value: entry.value.into_value()?,
                            format: entry.format,
                            tone: entry.tone,
                            code: entry.code,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            }),
        })
    }
}

// --- Checks and projection ------------------------------------------------------------------------

/// Why `view` can't be shown: [`WidgetData::validate`]'s reasons, or a `Record` column naming a
/// resource the panel doesn't register.
pub(crate) fn problem(rt: &PanelRuntime, view: &WidgetData) -> Option<String> {
    if let Err(problem) = view.validate() {
        return Some(problem);
    }
    let WidgetData::Table(table) = view else {
        return None;
    };
    table.columns.iter().find_map(|column| match &column.cell {
        CellKind::Record { resource } if rt.resource(resource).is_none() => Some(format!(
            "the column `{}` links records of `{resource}`, which isn't a registered resource",
            column.label
        )),
        _ => None,
    })
}

/// A view as a viewer gets it: the data with each record cell the viewer can't open set to
/// `null`, the titles of the records it can (`{ slug: { key: { title, link: true } } }`), and on
/// the session SPA the names of the actors in actor cells.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A structured result as the viewer gets it (`backroom::view::ViewWire`).")
)]
#[non_exhaustive]
pub struct ViewWire {
    /// The data, projected.
    pub data: WidgetData,
    /// The records the viewer may open, by resource slug then key.
    pub records: RecordTitlesBySlug,
    /// Actor names (the session SPA only).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wire-contract", schemars(with = "ActorNames"))]
    pub actors: Option<ActorNames>,
}

/// Projects `data` for `ctx`'s viewer: one batched key lookup per `Record` column resource under
/// the viewer's `Get` scope (the key field readable); a key it doesn't find becomes `null`.
pub(crate) async fn project(rt: &PanelRuntime, ctx: &AdminContext, mut data: WidgetData) -> ViewWire {
    let mut records = RecordTitlesBySlug::new();
    let mut actors = None;
    if let WidgetData::Table(table) = &mut data {
        let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut people: Vec<(ActorKind, String)> = Vec::new();
        for (index, column) in table.columns.iter().enumerate() {
            for row in table.rows.iter().chain(&table.totals) {
                let Some(cell) = row.get(index).filter(|cell| !cell.is_null()) else {
                    continue;
                };
                match &column.cell {
                    CellKind::Record { resource } => {
                        if let Some(key) = crate::security::enforce::key_text(cell) {
                            let keys = keys.entry(resource.clone()).or_default();
                            if !keys.contains(&key) {
                                keys.push(key);
                            }
                        }
                    }
                    CellKind::Actor => {
                        if let Ok(actor) = serde_json::from_value::<ActorRef>(cell.clone())
                            && !people.contains(&(actor.kind, actor.id.clone()))
                        {
                            people.push((actor.kind, actor.id));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (slug, keys) in keys {
            let found = openable(rt, ctx, &slug, &keys).await;
            records.insert(slug, found);
        }
        for (index, column) in table.columns.iter().enumerate() {
            let CellKind::Record { resource } = &column.cell else {
                continue;
            };
            let found = records.get(resource);
            for row in table.rows.iter_mut().chain(table.totals.iter_mut()) {
                if let Some(cell) = row.get_mut(index) {
                    let open = crate::security::enforce::key_text(cell)
                        .is_some_and(|key| found.is_some_and(|found| found.contains_key(&key)));
                    if !open {
                        *cell = Value::Null;
                    }
                }
            }
        }
        records.retain(|_, found| !found.is_empty());
        if ctx.surface == Surface::Web && !people.is_empty() {
            actors = Some(crate::actors::names(rt, &people).await);
        }
    }
    ViewWire { data, records, actors }
}

/// The records of `slug` among `keys` that `ctx`'s viewer may open (its `Get` scope finds them
/// and it reads the key), with their titles where it reads the title field. Nothing on any
/// refusal or error (logged): every cell then shows as `null`.
async fn openable(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, keys: &[String]) -> BTreeMap<String, RecordTitle> {
    let mut found = BTreeMap::new();
    let Some(res) = rt.resource(slug) else {
        return found;
    };
    let res = res.as_ref();
    let readable = |name: &str| res.field(name).is_some_and(|field| can_read_field(&ctx.actor, field));
    if !readable(res.id_field()) {
        return found;
    }
    let scope = match authorize(res, ctx, Op::Get).await {
        Ok(scope) => scope,
        Err(error) => {
            if !error.is_forbidden() {
                tracing::error!(error = %error, resource = slug, "backroom: an action view's record lookup failed");
            }
            return found;
        }
    };
    let rows = match res.store().get_many(ctx, keys, scope, false).await {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(error = %error, resource = slug, "backroom: an action view's record lookup failed");
            return found;
        }
    };
    let title_field = res.title_field().filter(|field| readable(field));
    for (key, row) in keys.iter().zip(rows) {
        let Some(row) = row else {
            continue;
        };
        let title = title_field.and_then(|field| match row.get(field) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        });
        found.insert(key.clone(), RecordTitle { title, link: true });
    }
    found
}

/// Replaces a stored result's `view` (its stored form) with the view as `ctx`'s viewer gets it:
/// `null` when there is none, and `null` with `view_unavailable: true` when it can't be read
/// back.
pub(crate) async fn project_stored(rt: &PanelRuntime, ctx: &AdminContext, object: &mut serde_json::Map<String, Value>) {
    let stored = object.remove("view").unwrap_or(Value::Null);
    if stored.is_null() {
        object.insert("view".to_owned(), Value::Null);
        return;
    }
    let decoded = serde_json::from_value::<StoredView>(stored)
        .ok()
        .and_then(|view| view.decode());
    match decoded {
        Some(data) => {
            let wire = project(rt, ctx, data).await;
            object.insert("view".to_owned(), serde_json::to_value(wire).unwrap_or(Value::Null));
        }
        None => {
            object.insert("view".to_owned(), Value::Null);
            object.insert("view_unavailable".to_owned(), Value::Bool(true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{ActorRef, Buckets, IntoWidgetData};
    use crate::widget::Tone;

    /// A scatter's points, labels and axis formats survive storage.
    #[test]
    fn a_stored_scatter_round_trips() {
        round_trip(WidgetData::Chart(
            ChartData::scatter()
                .x_format(crate::data::Format::currency("EUR"))
                .x_label("Price")
                .y_label("Margin")
                .with_series(crate::data::Series::points(
                    "Mugs",
                    [
                        crate::data::ScatterPoint::new(Num::Decimal("4.50".into()), 1.5).label("Blue"),
                        crate::data::ScatterPoint::new(3, 2),
                    ],
                ))
                .with_table(),
        ));
    }

    /// A stored chart keeps its summary figures (already among its stats) and what its total
    /// stands for, and still validates when read back.
    #[test]
    fn a_stored_chart_keeps_its_summaries_and_total_kind() {
        let chart = ChartData::area()
            .days([date("2026-12-01"), date("2026-12-02"), date("2026-12-03")])
            .series("Basket", [Num::Float(2.0), Num::Float(4.0), Num::Float(9.0)])
            .average_total(Num::Float(2.5))
            .exclude_last_bucket()
            .summarize((
                crate::data::ChartSummary::avg(),
                crate::data::ChartSummary::max().label("Peak day"),
            ));
        let data = WidgetData::Chart(chart);
        data.validate().expect("the fixture validates");
        let text = serde_json::to_string(&StoredView::encode(&data)).unwrap();
        let read: StoredView = serde_json::from_str(&text).unwrap();
        let Some(WidgetData::Chart(read)) = read.decode() else {
            panic!("a chart: {text}");
        };
        let WidgetData::Chart(sent) = &data else { unreachable!() };
        assert_eq!(read.stats, sent.stats, "{text}");
        assert_eq!(
            read.stats[1].value,
            Some(Num::Float(4.0)),
            "the running last bucket is left out"
        );
        assert_eq!(read.total_kind, Some(crate::data::TotalKind::Average));
        assert_eq!(WidgetData::Chart(read).validate(), Ok(()));
        // A chart stored before has a plain total.
        let plain = StoredView::encode(&WidgetData::Chart(
            ChartData::line().categories(["a"]).series("x", [Num::Int(1)]),
        ));
        assert!(!serde_json::to_string(&plain).unwrap().contains("total_kind"));
    }

    fn round_trip(data: WidgetData) {
        data.validate().expect("the fixture validates");
        let stored = StoredView::encode(&data);
        // Through text, as a run stores it.
        let text = serde_json::to_string(&stored).unwrap();
        let read: StoredView = serde_json::from_str(&text).unwrap();
        assert_eq!(read.decode(), Some(data), "{text}");
    }

    fn date(text: &str) -> jiff::civil::Date {
        text.parse().unwrap()
    }

    #[test]
    fn every_m14_shape_round_trips_exactly() {
        let spark = ChartData::line()
            .days([date("2026-12-01"), date("2026-12-02")])
            .series("Orders", [Num::Int(3), Num::Float(4.25)]);
        round_trip(
            ValueCard::new(Num::Decimal("12345678901234567890.125".into()), Format::currency("EUR"))
                .label("Revenue")
                .compare_with(Num::Int(-7), "vs last month")
                .spark(spark.clone())
                .into_widget_data(),
        );
        round_trip(ValueCard::new(None, Format::percent()).into_widget_data());
        round_trip(ValueCard::count(u64::MAX).into_widget_data());
        let mut bars = ChartData::bars()
            .categories(["a", "b", "c"])
            .series("One", [Some(Num::Int(1)), None, Some(Num::Float(0.1))])
            .series(
                "Two",
                [Num::Decimal("0.30".into()), Num::Int(i64::MIN), Num::Float(1e300)],
            )
            .total(Num::Decimal("9.99".into()));
        bars.series[0].tone = Some(Tone::Positive);
        bars.stacked = true;
        bars.compare = Some(Compare {
            label: "vs last week".into(),
            value: Some(Num::Int(4)),
            change: Some(-12.5),
            values: Some(vec![Some(Num::Int(1)), None, Some(Num::Decimal("2.5".into()))]),
        });
        round_trip(bars.into_widget_data());
        round_trip(
            ChartData::area()
                .buckets(
                    "Signups",
                    Buckets {
                        bucket: Bucketing::Weekly,
                        days: vec!["2026-11-30".into(), "2026-12-07".into()],
                        values: vec![Some(Num::Int(2)), None],
                        total: Some(Num::Int(2)),
                    },
                )
                .into_widget_data(),
        );
        round_trip(
            ChartData::donut()
                .months([date("2026-11-01"), date("2026-12-01")])
                .series("Share", [Num::Int(1), Num::Int(2)])
                .into_widget_data(),
        );
        round_trip(
            ProgressCard::new(Num::Float(0.5), Num::Decimal("1.50".into()))
                .format(Format::number().decimals(2).unit("kg"))
                .label("Picked")
                .lower_is_better()
                .into_widget_data(),
        );
        round_trip(
            TableData::new()
                .text("Name")
                .number("Amount", Format::currency("USD").minor_units())
                .date("Day")
                .instant("At")
                .badge("Status", [("open", Tone::Info), ("late", Tone::Critical)])
                .badge("Flag", [(true, Tone::Positive), (false, Tone::Neutral)])
                .actor("Who")
                .record("Order", "orders")
                .rows([
                    crate::cells![
                        "a",
                        12,
                        "2026-12-04",
                        "2026-12-04T10:00:00Z",
                        "open",
                        true,
                        ActorRef::new(ActorKind::Agent, "agent:bot"),
                        u64::MAX
                    ],
                    vec![
                        Value::Null,
                        serde_json::json!(0.25),
                        Value::Null,
                        Value::Null,
                        Value::Null,
                        Value::Null,
                        Value::Null,
                        serde_json::json!("ord_1"),
                    ],
                    crate::cells![
                        "b",
                        "12.50",
                        "2026-12-05",
                        "2026-12-04T10:00:01Z",
                        "late",
                        false,
                        ActorRef::new(ActorKind::Human, "1"),
                        -3
                    ],
                ])
                .empty_text("Nothing")
                .into_widget_data(),
        );
        round_trip(TableData::new().text("Empty").into_widget_data());
        round_trip(
            TableData::new()
                .text("Order")
                .rows([crate::cells!["A-1"]])
                .more("View all orders", "/portal/resources/orders")
                .into_widget_data(),
        );
        round_trip(
            KeyValueData::new()
                .entry("Name", "Ada", None)
                .entry("Active", true, Some(Tone::Positive))
                .entry("Nothing", Value::Null, None)
                .number("Total", Num::Decimal("100.10".into()), Format::currency("EUR"), None)
                .number("Ratio", Num::Float(0.333), Format::percent(), Some(Tone::Warning))
                .into_widget_data(),
        );
    }

    fn stored_table() -> Value {
        StoredView::encode(
            &TableData::new()
                .number("Short by", Format::number())
                .rows([crate::cells![2]])
                .into_widget_data(),
        )
        .as_value()
        .clone()
    }

    fn decodes(value: Value) -> bool {
        serde_json::from_value::<StoredView>(value)
            .ok()
            .and_then(|view| view.decode())
            .is_some()
    }

    /// A table an older release stored with two columns of one key still reads back, with
    /// the builder's suffix on the second.
    #[test]
    fn a_stored_table_with_repeated_keys_reads_back() {
        let mut view = StoredView::encode(
            &TableData::new()
                .number("Amount", Format::number())
                .number("Amount", Format::number())
                .number("Amount", Format::number())
                .rows([crate::cells![1, 2, 3]])
                .into_widget_data(),
        )
        .as_value()
        .clone();
        for column in view["data"]["body"]["columns"].as_array_mut().unwrap() {
            column["key"] = serde_json::json!("amount");
        }
        let decoded = serde_json::from_value::<StoredView>(view)
            .ok()
            .and_then(|view| view.decode())
            .expect("it reads back");
        let WidgetData::Table(table) = decoded else {
            panic!("a table")
        };
        let keys: Vec<&str> = table.columns.iter().map(|column| column.key.as_str()).collect();
        assert_eq!(keys, ["amount", "amount_2", "amount_3"]);
    }

    #[test]
    fn decoding_fails_closed() {
        let good = stored_table();
        assert!(decodes(good.clone()));
        assert_eq!(
            good["data"]["body"]["rows"][0][0],
            serde_json::json!({ "num": { "int": "2" } })
        );
        type Edit = fn(&mut Value);
        let edits: Vec<(&str, Edit)> = vec![
            ("a newer version", |view| view["v"] = serde_json::json!(2)),
            ("no version", |view| {
                view.as_object_mut().unwrap().remove("v");
            }),
            ("an extra key", |view| view["extra"] = serde_json::json!(1)),
            ("an unknown shape", |view| {
                view["data"]["kind"] = serde_json::json!("hologram")
            }),
            ("an unknown field", |view| {
                view["data"]["body"]["colour"] = serde_json::json!("red")
            }),
            ("a float as a number", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "num": { "int": 2.5 } });
            }),
            ("a bare number", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!(2)
            }),
            ("an integer that isn't one", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "num": { "int": "2.5" } });
            }),
            ("an unknown number form", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "num": { "hex": "ff" } });
            }),
            ("a decimal cell", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "num": { "dec": "1.5" } });
            }),
            ("a cell that no longer fits", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "text": "two" });
            }),
            ("a scalar tagged as JSON", |view| {
                view["data"]["body"]["rows"][0][0] = serde_json::json!({ "json": 2 });
            }),
            ("not an object", |view| *view = serde_json::json!([1])),
        ];
        for (case, edit) in edits {
            let mut view = good.clone();
            edit(&mut view);
            assert!(!decodes(view), "{case}");
        }
        // A value card whose float is NaN text, a progress target at zero.
        let card = StoredView::encode(&ValueCard::new(Num::Float(1.5), Format::number()).into_widget_data());
        let mut nan = card.as_value().clone();
        nan["data"]["body"]["value"] = serde_json::json!({ "float": "NaN" });
        assert!(!decodes(nan));
        let progress = StoredView::encode(&ProgressCard::new(Num::Int(1), Num::Int(2)).into_widget_data());
        let mut zero = progress.as_value().clone();
        zero["data"]["body"]["target"] = serde_json::json!({ "int": "0" });
        assert!(!decodes(zero), "re-validated as the response was");
    }

    #[test]
    fn a_stored_result_keeps_a_view_it_cant_read() {
        let result: StoredResult = serde_json::from_value(serde_json::json!({
            "message": "Done.",
            "tone": "positive",
            "data": null,
            "view": { "v": 99, "data": {} },
            "visit": null,
            "download": null,
            "open": null,
        }))
        .unwrap();
        assert!(result.view.is_some_and(|view| view.decode().is_none()));
    }
}
