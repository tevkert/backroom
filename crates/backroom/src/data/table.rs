//! Table data: cells, plots and columns, and the actors a cell names.

use super::*;

/// A table cell's kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CellKind {
    /// Text.
    Text,
    /// A number read as `format`.
    Number {
        /// How it reads.
        format: Format,
    },
    /// A civil date, `YYYY-MM-DD`.
    Date,
    /// An instant, RFC 3339 in UTC (`Z`); shown in local time.
    Instant,
    /// A value with a tone per value.
    Badge {
        /// `(value, tone)` pairs.
        tones: Vec<(Value, Tone)>,
    },
    /// An actor: `{"kind": "agent", "id": "agent:x"}`.
    Actor,
    /// A record of `resource`, by its key.
    Record {
        /// The target resource's slug.
        resource: String,
    },
    /// A signed change, shown as ▲ or ▼ and its magnitude, toned by `polarity`.
    Delta {
        /// How the magnitude reads.
        format: Format,
        /// Whether a rise is good.
        polarity: Polarity,
    },
    /// A link, as a [`LinkCell`] (`{"label", "href"}`).
    Link,
}

/// A link cell's value. `href` is an `http(s)` URL or a same-origin path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct LinkCell {
    /// What the link reads, 1 to 200 characters.
    pub label: String,
    /// Where it goes.
    pub href: String,
}

impl LinkCell {
    /// A link reading `label` to `href`.
    pub fn new(label: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            href: href.into(),
        }
    }
}

impl From<LinkCell> for Value {
    fn from(link: LinkCell) -> Self {
        serde_json::json!({ "label": link.label, "href": link.href })
    }
}

/// What a table's chart draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlotKind {
    /// Lines.
    Line,
    /// Bars.
    Bars,
    /// Filled areas.
    Area,
    /// A donut of one series.
    Donut,
}

/// A chart drawn from a table's own columns, shown above it. Keys are column keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct TablePlot {
    /// What it draws.
    pub kind: PlotKind,
    /// The x column: a date, an instant, or text.
    pub x: String,
    /// The number columns on the left axis.
    pub series: Vec<String>,
    /// One number column on a right axis.
    pub right_y: Option<String>,
    /// Bars or areas stacked.
    pub stacked: bool,
    /// Number columns the viewer may pick for the left axis instead (includes `series`).
    pub picker: Vec<String>,
}

impl TablePlot {
    fn new(kind: PlotKind, x: impl Into<String>, y: impl Into<String>) -> Self {
        Self {
            kind,
            x: x.into(),
            series: vec![y.into()],
            right_y: None,
            stacked: false,
            picker: Vec::new(),
        }
    }

    /// Lines of `y` over `x`.
    pub fn line(x: impl Into<String>, y: impl Into<String>) -> Self {
        Self::new(PlotKind::Line, x, y)
    }

    /// Bars of `y` over `x`.
    pub fn bars(x: impl Into<String>, y: impl Into<String>) -> Self {
        Self::new(PlotKind::Bars, x, y)
    }

    /// Areas of `y` over `x`.
    pub fn area(x: impl Into<String>, y: impl Into<String>) -> Self {
        Self::new(PlotKind::Area, x, y)
    }

    /// A donut of `y`, a slice per `x`.
    pub fn donut(x: impl Into<String>, y: impl Into<String>) -> Self {
        Self::new(PlotKind::Donut, x, y)
    }

    /// Another series on the left axis.
    #[must_use]
    pub fn series(mut self, key: impl Into<String>) -> Self {
        self.series.push(key.into());
        self
    }

    /// One series on a right axis.
    #[must_use]
    pub fn right_y(mut self, key: impl Into<String>) -> Self {
        self.right_y = Some(key.into());
        self
    }

    /// Stacks bars or areas.
    #[must_use]
    pub const fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// The number columns the viewer may plot on the left axis instead.
    #[must_use]
    pub fn picker<S: Into<String>>(mut self, keys: impl IntoIterator<Item = S>) -> Self {
        self.picker = keys.into_iter().map(Into::into).collect();
        self
    }

    fn validate(&self, columns: &[TableColumn], rows: &[Vec<Value>]) -> Result<(), String> {
        let column = |key: &str| -> Result<(usize, &TableColumn), String> {
            if !plain_key(key) {
                return Err(format!("the chart key `{key}` isn't `[a-z0-9_]` (use `column_key`)"));
            }
            match columns
                .iter()
                .enumerate()
                .filter(|(_, column)| column.key == key)
                .collect::<Vec<_>>()[..]
            {
                [found] => Ok(found),
                [] => Err(format!("the chart names `{key}`, which isn't a column")),
                _ => Err(format!("the chart names `{key}`, which more than one column has")),
            }
        };
        let numeric = |key: &str| -> Result<usize, String> {
            let (index, found) = column(key)?;
            match found.cell {
                CellKind::Number { .. } => Ok(index),
                _ => Err(format!("the chart's `{key}` isn't a number column")),
            }
        };
        let (_, x) = column(&self.x)?;
        if !matches!(x.cell, CellKind::Date | CellKind::Instant | CellKind::Text) {
            return Err(format!(
                "the chart's x `{}` isn't a date, instant or text column",
                self.x
            ));
        }
        if self.series.is_empty() {
            return Err("the chart has no series".to_owned());
        }
        let mut plotted = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for key in self.series.iter().chain(&self.right_y) {
            if !seen.insert(key) {
                return Err(format!("the chart plots `{key}` twice"));
            }
            plotted.push(numeric(key)?);
        }
        if plotted.len() > 8 {
            return Err("a chart has at most 8 series".to_owned());
        }
        let mut picked = std::collections::BTreeSet::new();
        for key in &self.picker {
            if !picked.insert(key) {
                return Err(format!("the chart's picker names `{key}` twice"));
            }
            numeric(key)?;
        }
        if !self.picker.is_empty() {
            if self.picker.len() > 8 {
                return Err("a chart's picker has at most 8 columns".to_owned());
            }
            if self.series.iter().any(|key| !self.picker.contains(key)) {
                return Err("a chart's picker includes every left series".to_owned());
            }
            if self.right_y.as_ref().is_some_and(|key| self.picker.contains(key)) {
                return Err("a chart's picker never includes `right_y`".to_owned());
            }
        }
        if self.stacked && !matches!(self.kind, PlotKind::Bars | PlotKind::Area) {
            return Err("only bars and areas stack".to_owned());
        }
        if self.kind == PlotKind::Donut {
            if self.series.len() != 1 || self.right_y.is_some() {
                return Err("a donut has exactly one series".to_owned());
            }
            if rows.len() > 12 {
                return Err("a donut has at most 12 slices".to_owned());
            }
            // Every column the picker can show is a slice set too.
            let mut shown = vec![plotted[0]];
            for key in &self.picker {
                shown.push(numeric(key)?);
            }
            if rows
                .iter()
                .flat_map(|row| shown.iter().filter_map(|index| Num::from_json(&row[*index])))
                .any(|value| value.is_negative())
            {
                return Err("a donut has no negative values".to_owned());
            }
        }
        Ok(())
    }
}

/// Whether `key` is a key a chart or `column_key` may name: `[a-z0-9_]{1,64}`.
fn plain_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub(super) fn is_false(value: &bool) -> bool {
    !*value
}

/// A table column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct TableColumn {
    /// Stable key.
    pub key: String,
    /// Header.
    pub label: String,
    /// What its cells hold.
    pub cell: CellKind,
}

/// A small table of typed cells.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct TableData {
    /// The columns.
    pub columns: Vec<TableColumn>,
    /// At most the item's row cap (50 unless its widget says), one cell per column
    /// (`null` for none).
    pub rows: Vec<Vec<Value>>,
    /// Shown when there are no rows.
    pub empty_text: Option<String>,
    /// A summary row, one cell per column, outside the row cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<Vec<Value>>,
    /// A chart of the table's own columns, shown above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<TablePlot>,
    /// The viewer may sort the rows by a column (in the browser).
    #[serde(default, skip_serializing_if = "is_false")]
    pub sortable: bool,
    /// The item may be downloaded as CSV.
    #[serde(default, skip_serializing_if = "is_false")]
    pub export_csv: bool,
    /// A link to the whole list the rows were taken from ("View all orders"), in the card's header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<LinkCell>,
    /// Builder mistakes (a bad `column_key`), reported when the data is checked.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) problems: Vec<String>,
}

fn key_of(label: &str) -> String {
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

impl TableData {
    /// No columns yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a column of `kind`. Its key derives from the label; a key an earlier column already
    /// has gets `_2`, `_3`, ….
    #[must_use]
    pub fn column(mut self, label: impl Into<String>, cell: CellKind) -> Self {
        let label = label.into();
        let derived = key_of(&label);
        let base = if derived.is_empty() {
            format!("col_{}", self.columns.len() + 1)
        } else {
            derived
        };
        let taken = |key: &str| self.columns.iter().any(|column| column.key == key);
        let mut key = base.clone();
        let mut n = 2;
        while taken(&key) {
            key = format!("{base}_{n}");
            n += 1;
        }
        self.columns.push(TableColumn { key, label, cell });
        self
    }

    /// A column with the explicit key `key` (`[a-z0-9_]{1,64}`, unique), for a chart
    /// or CSV that names it.
    #[must_use]
    pub fn column_key(mut self, key: impl Into<String>, label: impl Into<String>, cell: CellKind) -> Self {
        let key = key.into();
        if !plain_key(&key) {
            self.problems
                .push(format!("the column key `{key}` isn't `[a-z0-9_]{{1,64}}`"));
        } else if self.columns.iter().any(|column| column.key == key) {
            self.problems.push(format!("the column key `{key}` is taken"));
        }
        self.columns.push(TableColumn {
            key,
            label: label.into(),
            cell,
        });
        self
    }

    /// A column of [`LinkCell`]s.
    #[must_use]
    pub fn link(self, label: impl Into<String>) -> Self {
        self.column(label, CellKind::Link)
    }

    /// The summary row (build it with [`cells!`](crate::cells)).
    #[must_use]
    pub fn totals(mut self, row: Vec<Value>) -> Self {
        self.totals = Some(row);
        self
    }

    /// Draws a chart of the table's columns above it.
    #[must_use]
    pub fn chart(mut self, plot: TablePlot) -> Self {
        self.chart = Some(plot);
        self
    }

    /// The viewer may sort the rows by a column.
    #[must_use]
    pub const fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    /// The item may be downloaded as CSV (under the export permission).
    #[must_use]
    pub const fn export_csv(mut self) -> Self {
        self.export_csv = true;
        self
    }

    /// A text column.
    #[must_use]
    pub fn text(self, label: impl Into<String>) -> Self {
        self.column(label, CellKind::Text)
    }

    /// A number column.
    #[must_use]
    pub fn number(self, label: impl Into<String>, format: Format) -> Self {
        self.column(label, CellKind::Number { format })
    }

    /// A date column.
    #[must_use]
    pub fn date(self, label: impl Into<String>) -> Self {
        self.column(label, CellKind::Date)
    }

    /// An instant column.
    #[must_use]
    pub fn instant(self, label: impl Into<String>) -> Self {
        self.column(label, CellKind::Instant)
    }

    /// An actor column ([`ActorRef`] cells).
    #[must_use]
    pub fn actor(self, label: impl Into<String>) -> Self {
        self.column(label, CellKind::Actor)
    }

    /// A badge column with a tone per value.
    #[must_use]
    pub fn badge<V: Serialize>(self, label: impl Into<String>, tones: impl IntoIterator<Item = (V, Tone)>) -> Self {
        let tones = tones
            .into_iter()
            .map(|(value, tone)| (serde_json::to_value(value).unwrap_or(Value::Null), tone))
            .collect();
        self.column(label, CellKind::Badge { tones })
    }

    /// A column of keys of `resource`'s records, linked when the reader may open them.
    #[must_use]
    pub fn record(self, label: impl Into<String>, resource: impl Into<String>) -> Self {
        self.column(
            label,
            CellKind::Record {
                resource: resource.into(),
            },
        )
    }

    /// A column of signed changes (▲ / ▼), toned by `polarity`.
    #[must_use]
    pub fn delta(self, label: impl Into<String>, format: Format, polarity: Polarity) -> Self {
        self.column(label, CellKind::Delta { format, polarity })
    }

    /// The rows (build each with [`cells!`](crate::cells)).
    #[must_use]
    pub fn rows(mut self, rows: impl IntoIterator<Item = Vec<Value>>) -> Self {
        self.rows = rows.into_iter().collect();
        self
    }

    /// Shown when there are no rows.
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<String>) -> Self {
        self.empty_text = Some(text.into());
        self
    }

    /// A link in the card's header, reading `label`, to the whole list the rows were taken from:
    /// an `http(s)` URL or a same-origin path (a path under the panel's own web path opens in the app).
    #[must_use]
    pub fn more(mut self, label: impl Into<String>, href: impl Into<String>) -> Self {
        self.more = Some(LinkCell::new(label, href));
        self
    }

    /// Checks the table with a cap of `cap` rows.
    pub(crate) fn validate_with_cap(&self, cap: usize) -> Result<(), String> {
        if let Some(problem) = self.problems.first() {
            return Err(problem.clone());
        }
        if self.rows.len() > cap {
            return Err(format!("a table has at most {cap} rows"));
        }
        for (index, column) in self.columns.iter().enumerate() {
            if let CellKind::Number { format } | CellKind::Delta { format, .. } = &column.cell {
                format.validate()?;
            }
            if self.columns[..index].iter().any(|other| other.key == column.key) {
                return Err(format!("two columns have the key `{}`", column.key));
            }
        }
        for row in self.rows.iter().chain(&self.totals) {
            if row.len() != self.columns.len() {
                return Err("a row doesn't have one cell per column".to_owned());
            }
            for (cell, column) in row.iter().zip(&self.columns) {
                if !cell_fits(&column.cell, cell) {
                    return Err(format!("a cell of `{}` doesn't fit its column", column.label));
                }
            }
        }
        if let Some(plot) = &self.chart {
            plot.validate(&self.columns, &self.rows)?;
        }
        if let Some(more) = &self.more
            && !cell_fits(&CellKind::Link, &Value::from(more.clone()))
        {
            return Err("a table's `more` link needs a 1 to 200 character label and an http(s) URL or path".to_owned());
        }
        Ok(())
    }
}

/// `columns` with every key an earlier column already has suffixed `_2`, `_3`, … as
/// [`TableData::column`] does (a table stored by an older release, whose keys could repeat).
pub(crate) fn dedupe_keys(mut columns: Vec<TableColumn>) -> Vec<TableColumn> {
    for index in 1..columns.len() {
        let (earlier, rest) = columns.split_at_mut(index);
        let column = &mut rest[0];
        if !earlier.iter().any(|other| other.key == column.key) {
            continue;
        }
        let base = column.key.clone();
        let mut n = 2;
        let mut key = format!("{base}_{n}");
        while earlier.iter().any(|other| other.key == key) {
            n += 1;
            key = format!("{base}_{n}");
        }
        column.key = key;
    }
    columns
}

/// Whether `value` fits a cell of `kind` (`null` always does).
fn cell_fits(kind: &CellKind, value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    match kind {
        CellKind::Text => value.is_string(),
        CellKind::Number { .. } | CellKind::Delta { .. } => Num::from_json(value).is_some(),
        CellKind::Date => value
            .as_str()
            .is_some_and(|text| text.len() == 10 && text.parse::<Date>().is_ok()),
        CellKind::Instant => value
            .as_str()
            .is_some_and(|text| text.ends_with('Z') && text.parse::<jiff::Timestamp>().is_ok()),
        CellKind::Badge { .. } => !value.is_array() && !value.is_object(),
        CellKind::Actor => serde_json::from_value::<ActorRef>(value.clone()).is_ok(),
        CellKind::Record { .. } => value.is_string() || value.is_i64() || value.is_u64(),
        CellKind::Link => serde_json::from_value::<LinkCell>(value.clone()).is_ok_and(|link| {
            (1..=200).contains(&link.label.chars().count())
                && crate::link::safe_url(&link.href, crate::link::Allowed::Http)
        }),
    }
}

/// An actor in a table cell. Its kind is explicit: IDs are never parsed for a kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ActorRef {
    /// `human`, `agent`, or `service`.
    #[schemars(with = "ActorKindSchema")]
    pub kind: ActorKind,
    /// The actor ID.
    pub id: String,
}

/// The schema of an actor kind (the type itself lives in `context`).
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
#[expect(dead_code, reason = "a schema stand-in only")]
enum ActorKindSchema {
    Human,
    Agent,
    Service,
}

impl ActorRef {
    /// `kind`'s actor `id`.
    pub fn new(kind: ActorKind, id: impl Into<String>) -> Self {
        Self { kind, id: id.into() }
    }
}
