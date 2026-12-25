//! Value and progress cards, and what colours a change.

use super::*;

/// Whether a higher or a lower value is good: it colours a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// More is better (revenue).
    #[default]
    HigherIsBetter,
    /// Less is better (refunds).
    LowerIsBetter,
}

/// A comparison with an earlier period.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Compare {
    /// What the comparison is, such as "vs previous 30 days".
    pub label: String,
    /// The earlier period's value.
    pub value: Option<Num>,
    /// The change in percent; `None` when the earlier value is zero or missing.
    pub change: Option<f64>,
    /// For charts: the earlier period's values aligned with the categories (the dashed overlay).
    pub values: Option<Vec<Option<Num>>>,
}

/// One number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ValueCard {
    /// The value; `None` means no value (an empty average, minimum, or maximum), shown as "—".
    pub value: Option<Num>,
    /// How it reads.
    pub format: Format,
    /// A sub-caption such as "Waiting for an admin".
    pub label: Option<String>,
    /// Its tone.
    pub tone: Option<Tone>,
    /// The previous period.
    pub compare: Option<Compare>,
    /// A one-series line drawn beside the value, without axes.
    pub spark: Option<ChartData>,
    /// Whether more is better; colours the change.
    pub polarity: Polarity,
}

impl ValueCard {
    /// A number read as `format`.
    pub fn new(value: impl Into<Option<Num>>, format: Format) -> Self {
        Self {
            value: value.into(),
            format,
            label: None,
            tone: None,
            compare: None,
            spark: None,
            polarity: Polarity::HigherIsBetter,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        self.format.validate()?;
        if let Some(value) = &self.value {
            value.validate()?;
        }
        if let Some(compare) = &self.compare {
            compare_valid(compare)?;
        }
        if let Some(spark) = &self.spark {
            spark.validate(true)?;
        }
        Ok(())
    }

    /// A whole count.
    pub fn count(count: u64) -> Self {
        Self::new(Num::from(count), Format::count())
    }

    /// A sub-caption.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A tone.
    #[must_use]
    pub const fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// Compares with an earlier value (the change is computed exactly).
    #[must_use]
    pub fn compare_with(mut self, previous: impl Into<Option<Num>>, label: impl Into<String>) -> Self {
        let previous = previous.into();
        let change = change(self.value.as_ref(), previous.as_ref());
        self.compare = Some(Compare {
            label: label.into(),
            value: previous,
            change,
            values: None,
        });
        self
    }

    /// A sparkline (a one-series line chart).
    #[must_use]
    pub fn spark(mut self, chart: ChartData) -> Self {
        self.spark = Some(chart);
        self
    }

    /// A lower value is better.
    #[must_use]
    pub const fn lower_is_better(mut self) -> Self {
        self.polarity = Polarity::LowerIsBetter;
        self
    }
}

/// Progress towards a target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ProgressCard {
    /// The value; `None` when there is none (an empty average).
    pub value: Option<Num>,
    /// The target (above zero).
    pub target: Num,
    /// How both read.
    pub format: Format,
    /// A sub-caption.
    pub label: Option<String>,
    /// Whether more is better.
    pub polarity: Polarity,
}

impl ProgressCard {
    /// `value` of `target`, read as numbers.
    pub fn new(value: impl Into<Option<Num>>, target: impl Into<Num>) -> Self {
        Self {
            value: value.into(),
            target: target.into(),
            format: Format::number(),
            label: None,
            polarity: Polarity::HigherIsBetter,
        }
    }

    /// How the numbers read.
    #[must_use]
    pub fn format(mut self, format: Format) -> Self {
        self.format = format;
        self
    }

    /// A sub-caption.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A lower value is better.
    #[must_use]
    pub const fn lower_is_better(mut self) -> Self {
        self.polarity = Polarity::LowerIsBetter;
        self
    }
}
