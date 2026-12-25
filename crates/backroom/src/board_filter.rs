//! Board filters. The dashboard and each page declare typed filters (a date range and
//! selects); the server parses them from raw query pairs (or MCP's `filters` object), validates
//! them strictly against the filters the actor can see, and hands each item only the ones it reads.
//!
//! ```ignore
//! .dashboard(|d| d
//!     .filter(BoardFilter::dates("period", "Period").default(Range::Days(30)))
//!     .filter(BoardFilter::enum_of::<OrderStatus>("status", "Status").multiple())
//!     .widget(widgets::latest_orders))
//! ```

use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::metric::Range;
use crate::security::{FilterExpr, FilterValue};

/// The most filters a board declares.
pub(crate) const MAX_FILTERS: usize = 8;
/// The most options a select offers.
const MAX_OPTIONS: usize = 100;

/// A filter of a board: a date range, or a select of options.
#[derive(Clone, Debug)]
pub struct BoardFilter {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) kind: Kind,
    pub(crate) default: Option<Default>,
    /// A problem found while building it, reported at boot.
    pub(crate) error: Option<String>,
    /// `.options_with(provider)`: a select's options, per request.
    pub(crate) dynamic: Option<crate::provider::Provider>,
}

/// What a filter chooses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A date range.
    Dates,
    /// A select of `(value, label)` options.
    Select {
        options: Vec<(String, String)>,
        multiple: bool,
    },
}

/// A filter's default.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Default {
    /// A date range preset.
    Range(Range),
    /// Selected values.
    Values(Vec<String>),
}

/// What [`BoardFilter::default`] takes: a [`Range`] for a dates filter, values for a select.
pub trait IntoFilterDefault {
    /// The default.
    fn into_default(self) -> Default;
}

impl IntoFilterDefault for Range {
    fn into_default(self) -> Default {
        Default::Range(self)
    }
}

impl IntoFilterDefault for &str {
    fn into_default(self) -> Default {
        Default::Values(vec![self.to_owned()])
    }
}

impl<const N: usize> IntoFilterDefault for [&str; N] {
    fn into_default(self) -> Default {
        Default::Values(self.iter().map(|value| (*value).to_owned()).collect())
    }
}

impl IntoFilterDefault for Vec<String> {
    fn into_default(self) -> Default {
        Default::Values(self)
    }
}

impl BoardFilter {
    /// A date range: a preset (`30d`, `mtd`, …) or explicit dates, at most 730 days.
    pub fn dates(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: Kind::Dates,
            default: None,
            error: None,
            dynamic: None,
        }
    }

    /// A select; give its options with [`options`](Self::options).
    pub fn select(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: Kind::Select {
                options: Vec::new(),
                multiple: false,
            },
            default: None,
            error: None,
            dynamic: None,
        }
    }

    /// A select whose options are a fieldless enum's variants: values and labels from its serde
    /// names and `JsonSchema` titles, as enum fields read them.
    pub fn enum_of<E: JsonSchema>(name: impl Into<String>, label: impl Into<String>) -> Self {
        let mut filter = Self::select(name, label);
        let schema = serde_json::to_value(schemars::schema_for!(E)).unwrap_or(Value::Null);
        match crate::model_resource::AdminKind::from_schema(&schema) {
            crate::model_resource::AdminKind::Enum(options) => {
                filter = filter.options(options.into_iter().map(|option| {
                    let label = option.label.unwrap_or_else(|| crate::schema::humanize(&option.value));
                    (option.value, label)
                }));
            }
            _ => {
                filter.error = Some(format!(
                    "`{}` isn't a fieldless enum of string values",
                    std::any::type_name::<E>()
                ));
            }
        }
        filter
    }

    /// The select's options, `(value, label)`.
    #[must_use]
    pub fn options<V: Into<String>, L: Into<String>>(mut self, options: impl IntoIterator<Item = (V, L)>) -> Self {
        match &mut self.kind {
            Kind::Select { options: list, .. } => {
                *list = options
                    .into_iter()
                    .map(|(value, label)| (value.into(), label.into()))
                    .collect();
            }
            Kind::Dates => {
                self.error
                    .get_or_insert_with(|| "a dates filter has no options".to_owned());
            }
        }
        self
    }

    /// The select's options, computed per request by `provider` (an async function of
    /// the request's context returning at most 200 [`Choice`](crate::Choice)s, values 1 to 64 of
    /// `A-Za-z0-9_.:-`). Not with [`options`](Self::options). The options are at
    /// `GET /filters/{name}/options` (or `/pages/{page}/filters/{name}/options`) for a viewer who
    /// sees the filter; a value not offered is a `422`.
    #[must_use]
    pub fn options_with<P>(mut self, provider: P) -> Self
    where
        P: for<'a> crate::provider::ChoicesProvider<'a>,
    {
        if self.is_dates() {
            self.error
                .get_or_insert_with(|| "a dates filter has no options".to_owned());
        }
        self.dynamic = Some(crate::provider::Provider::of_choices(provider));
        self
    }

    /// Allows several values in a select.
    #[must_use]
    pub fn multiple(mut self) -> Self {
        match &mut self.kind {
            Kind::Select { multiple, .. } => *multiple = true,
            Kind::Dates => {
                self.error
                    .get_or_insert_with(|| "a dates filter can't be `.multiple()`".to_owned());
            }
        }
        self
    }

    /// The value used when the filter is absent: a [`Range`] for a dates filter, values for a select.
    #[must_use]
    pub fn default(mut self, default: impl IntoFilterDefault) -> Self {
        self.default = Some(default.into_default());
        self
    }

    /// The filter's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) const fn is_dates(&self) -> bool {
        matches!(self.kind, Kind::Dates)
    }

    pub(crate) fn options_list(&self) -> &[(String, String)] {
        match &self.kind {
            Kind::Select { options, .. } => options,
            Kind::Dates => &[],
        }
    }

    pub(crate) const fn is_multiple(&self) -> bool {
        matches!(self.kind, Kind::Select { multiple: true, .. })
    }

    /// Why the filter is wrong, naming it.
    pub(crate) fn invalid(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        let name_ok = (1..=32).contains(&self.name.len())
            && self
                .name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !name_ok {
            return Some("a name is 1 to 32 characters of `a-z`, `0-9` and `_`".to_owned());
        }
        if self.label.trim().is_empty() {
            return Some("its label is empty".to_owned());
        }
        match (&self.kind, &self.default) {
            (Kind::Dates, None) => {}
            (Kind::Dates, Some(Default::Range(range))) => {
                if *range == Range::All {
                    return Some("a dates filter can't default to `all`".to_owned());
                }
                if let Range::Days(days) = range
                    && !(1..=crate::metric::MAX_DAYS).contains(days)
                {
                    return Some("its default range must be 1 to 730 days".to_owned());
                }
            }
            (Kind::Dates, Some(Default::Values(_))) => {
                return Some("a dates filter's default is a `Range`".to_owned());
            }
            (Kind::Select { options, multiple }, default) if self.dynamic.is_some() => {
                if !options.is_empty() {
                    return Some("a select takes `.options` or `.options_with`, not both".to_owned());
                }
                // A provider's default is checked for its form here and against the
                // provider's values on each request (one it doesn't offer doesn't apply).
                match default {
                    None => {}
                    Some(Default::Range(_)) => return Some("a select's default is a list of values".to_owned()),
                    Some(Default::Values(values)) => {
                        if values.is_empty() {
                            return Some("its default lists no values".to_owned());
                        }
                        if !multiple && values.len() > 1 {
                            return Some("a single select defaults to one value".to_owned());
                        }
                        if let Some(value) = values.iter().find(|value| {
                            !(1..=64).contains(&value.len())
                                || !value.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-')
                                })
                        }) {
                            return Some(format!(
                                "its default `{value}` must be 1 to 64 characters of `A-Za-z0-9_.:-`"
                            ));
                        }
                    }
                }
            }
            (Kind::Select { options, multiple }, default) => {
                if !(1..=MAX_OPTIONS).contains(&options.len()) {
                    return Some(format!("a select has 1 to {MAX_OPTIONS} options"));
                }
                for (index, (value, label)) in options.iter().enumerate() {
                    let value_ok = (1..=64).contains(&value.len())
                        && value
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'));
                    if !value_ok {
                        return Some(format!(
                            "the option `{value}` must be 1 to 64 characters of `A-Za-z0-9_.:-`"
                        ));
                    }
                    if label.trim().is_empty() {
                        return Some(format!("the option `{value}` has no label"));
                    }
                    if options[..index].iter().any(|(earlier, _)| earlier == value) {
                        return Some(format!("the option `{value}` is listed twice"));
                    }
                }
                match default {
                    None => {}
                    Some(Default::Range(_)) => return Some("a select's default is a list of values".to_owned()),
                    Some(Default::Values(values)) => {
                        if values.is_empty() {
                            return Some("its default lists no values".to_owned());
                        }
                        if !multiple && values.len() > 1 {
                            return Some("a single select defaults to one value".to_owned());
                        }
                        if let Some(value) = values
                            .iter()
                            .find(|value| !options.iter().any(|(option, _)| option == *value))
                        {
                            return Some(format!("its default `{value}` isn't an option"));
                        }
                    }
                }
            }
        }
        None
    }

    /// The manifest entry.
    pub(crate) fn manifest(&self) -> crate::wire::manifest::BoardFilterEntry {
        use crate::wire::manifest::{
            BoardFilterDefault, BoardFilterEntry, BoardFilterKind, BoardFilterOption, BoardFilterOptions, Dynamic,
        };
        let default = match &self.default {
            None => None,
            Some(Default::Range(range)) => Some(BoardFilterDefault::One(range.wire())),
            Some(Default::Values(values)) if self.is_multiple() => Some(BoardFilterDefault::Several(values.clone())),
            Some(Default::Values(values)) => values.first().cloned().map(BoardFilterDefault::One),
        };
        let options = if self.dynamic.is_some() {
            BoardFilterOptions::Fetched(Dynamic::Dynamic)
        } else {
            BoardFilterOptions::Listed(
                self.options_list()
                    .iter()
                    .map(|(value, label)| BoardFilterOption {
                        value: value.clone(),
                        label: label.clone(),
                    })
                    .collect(),
            )
        };
        BoardFilterEntry {
            name: self.name.clone(),
            label: self.label.clone(),
            kind: if self.is_dates() {
                BoardFilterKind::Dates
            } else {
                BoardFilterKind::Select
            },
            multiple: self.is_multiple(),
            options,
            default,
            presets: self.is_dates().then(|| {
                DATE_PRESETS
                    .into_iter()
                    .map(|name| Range::parse(name).unwrap())
                    .collect()
            }),
        }
    }
}

/// The ranges a dates filter offers, in the panel's order.
pub(crate) const DATE_PRESETS: [&str; 7] = ["today", "7d", "30d", "90d", "mtd", "qtd", "ytd"];

/// Boot checks for a board's filters: each filter, unique names, at most
/// [`MAX_FILTERS`] and one dates filter. `board` names the board in the message.
pub(crate) fn check_board(board: &str, filters: &[BoardFilter]) -> Vec<String> {
    let mut problems = Vec::new();
    if filters.len() > MAX_FILTERS {
        problems.push(format!("{board}: a board has at most {MAX_FILTERS} filters"));
    }
    for (index, filter) in filters.iter().enumerate() {
        if let Some(error) = filter.invalid() {
            problems.push(format!("{board}: filter `{}`: {error}", filter.name));
        } else if filters[..index].iter().any(|earlier| earlier.name == filter.name) {
            problems.push(format!("{board}: the filter `{}` is declared twice", filter.name));
        }
    }
    if filters.iter().filter(|filter| filter.is_dates()).count() > 1 {
        problems.push(format!("{board}: a board has at most one dates filter"));
    }
    problems
}

// --- Values --------------------------------------------------------------------------------

/// A raw value, before it is checked against its filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Raw {
    /// The API's text: a multiple select's values are comma-separated.
    Text(String),
    /// MCP's string: one value, never split.
    Word(String),
    /// Several strings (MCP's multiple select).
    List(Vec<String>),
    /// Cleared: an empty value.
    Clear,
    /// MCP's value of the wrong type, refused only once its name is known to be visible.
    Bad,
}

/// The raw filters of a request, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawFilters(pub(crate) BTreeMap<String, Raw>);

impl RawFilters {
    /// The `filter[name]=…` pairs of a query string. A repeated or nested key is `422` on
    /// `filters`; other parameters are ignored.
    pub(crate) fn from_query(query: Option<&str>) -> BackroomResult<Self> {
        let mut found = BTreeMap::new();
        for (key, value) in form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            let Some(rest) = key.strip_prefix("filter[") else {
                continue;
            };
            let Some(name) = rest.strip_suffix(']').filter(|name| !name.contains(['[', ']'])) else {
                return Err(BackroomError::invalid_field(
                    "filters",
                    msg!("board_filter.malformed_key"),
                ));
            };
            let raw = if value.is_empty() {
                Raw::Clear
            } else {
                Raw::Text(value.into_owned())
            };
            if found.insert(name.to_owned(), raw).is_some() {
                return Err(BackroomError::invalid_field(
                    "filters",
                    msg!("board_filter.repeated", name = name),
                ));
            }
        }
        Ok(Self(found))
    }

    /// MCP's `filters` object: each value a string, an array of strings, or `null` to clear.
    pub(crate) fn from_mcp(value: Option<&Value>) -> BackroomResult<Self> {
        let Some(value) = value.filter(|value| !value.is_null()) else {
            return Ok(Self::default());
        };
        let Some(object) = value.as_object() else {
            return Err(BackroomError::invalid_field("filters", msg!("board_filter.not_object")));
        };
        let mut found = BTreeMap::new();
        for (name, value) in object {
            let raw = match value {
                Value::Null => Raw::Clear,
                Value::String(text) if text.is_empty() => Raw::Clear,
                Value::String(text) => Raw::Word(text.clone()),
                Value::Array(items) if items.is_empty() => Raw::Clear,
                Value::Array(items) => items
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .map_or(Raw::Bad, Raw::List),
                _ => Raw::Bad,
            };
            found.insert(name.clone(), raw);
        }
        Ok(Self(found))
    }

    /// Whether no filter is given.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A canonical value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Canonical {
    /// `[start, end)` in UTC days.
    Period(Date, Date),
    /// Selected values, deduplicated, in option order.
    Values(Vec<String>),
    /// No value (cleared, or absent without a default).
    None,
}

/// The validated filters an item reads: only its declared names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardFilters {
    values: BTreeMap<String, Canonical>,
    /// Each declared name's kind, for the typed clauses.
    kinds: BTreeMap<String, Declared>,
    /// The panel's clock, for date bounds.
    timezone: jiff::tz::TimeZone,
}

impl std::default::Default for BoardFilters {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            kinds: BTreeMap::new(),
            timezone: jiff::tz::TimeZone::UTC,
        }
    }
}

/// What a declared filter is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Declared {
    Dates,
    Select,
}

impl BoardFilters {
    fn get(&self, name: &str) -> Option<&Canonical> {
        let found = self.values.get(name);
        debug_assert!(
            found.is_some(),
            "backroom: the filter `{name}` isn't declared by this widget; add it to `filters(..)`"
        );
        found
    }

    /// The dates filter `name`'s period, `[start, end)` in UTC days, or `None` when not set.
    pub fn period(&self, name: &str) -> Option<(Date, Date)> {
        match self.get(name)? {
            Canonical::Period(start, end) => Some((*start, *end)),
            _ => None,
        }
    }

    /// The select `name`'s values (empty: not set).
    pub fn values(&self, name: &str) -> &[String] {
        match self.get(name) {
            Some(Canonical::Values(values)) => values,
            _ => &[],
        }
    }

    /// The single select `name`'s value.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values(name).first().map(String::as_str)
    }

    /// The select `name`'s values as `T` (an enum).
    ///
    /// # Errors
    ///
    /// A value that doesn't deserialize as `T`.
    pub fn values_as<T: DeserializeOwned>(&self, name: &str) -> BackroomResult<Vec<T>> {
        self.values(name)
            .iter()
            .map(|value| {
                serde_json::from_value(Value::String(value.clone()))
                    .map_err(|error| crate::data::item_bug(format!("the filter `{name}`'s value `{value}`: {error}")))
            })
            .collect()
    }

    /// Only `names` (absent ones are `None`).
    pub(crate) fn only(&self, names: &[&str]) -> Self {
        Self {
            values: names
                .iter()
                .map(|name| {
                    (
                        (*name).to_owned(),
                        self.values.get(*name).cloned().unwrap_or(Canonical::None),
                    )
                })
                .collect(),
            kinds: names
                .iter()
                .filter_map(|name| self.kinds.get(*name).map(|kind| ((*name).to_owned(), *kind)))
                .collect(),
            timezone: self.timezone.clone(),
        }
    }

    /// The dates filter `name` as bounds on `column` (`>=` the first day's start, `<`
    /// the day after the last's), on the panel's clock; `None` when it isn't set.
    ///
    /// # Errors
    ///
    /// An item bug when `name` isn't a dates filter this item declared.
    pub fn date_clause<M, T: DateLike>(
        &self,
        name: &str,
        column: laravel::model::Column<M, T>,
    ) -> BackroomResult<Option<crate::policy::Clause<M>>> {
        if self.kinds.get(name) != Some(&Declared::Dates) {
            return Err(crate::data::item_bug(format!(
                "`{name}` isn't a dates filter this item declares in `filters(..)`"
            )));
        }
        let Some((start, end)) = self.period(name) else {
            return Ok(None);
        };
        let col = column.name().to_owned();
        Ok(Some(crate::policy::Clause::from_expr(FilterExpr::And(vec![
            FilterExpr::Gte {
                col: col.clone(),
                val: FilterValue::Str(T::bound(start, &self.timezone)),
            },
            FilterExpr::Lt {
                col,
                val: FilterValue::Str(T::bound(end, &self.timezone)),
            },
        ]))))
    }

    /// The select `name` as `column IN (values)`; `None` when no value is chosen.
    ///
    /// # Errors
    ///
    /// An item bug when `name` isn't a select filter this item declared.
    pub fn in_clause<M, T>(
        &self,
        name: &str,
        column: laravel::model::Column<M, T>,
    ) -> BackroomResult<Option<crate::policy::Clause<M>>> {
        if self.kinds.get(name) != Some(&Declared::Select) {
            return Err(crate::data::item_bug(format!(
                "`{name}` isn't a select filter this item declares in `filters(..)`"
            )));
        }
        let values = self.values(name);
        if values.is_empty() {
            return Ok(None);
        }
        Ok(Some(crate::policy::Clause::from_expr(FilterExpr::In {
            col: column.name().to_owned(),
            vals: values.iter().cloned().map(FilterValue::Str).collect(),
        })))
    }

    /// Every value, by name (for the cache key).
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&String, &Canonical)> {
        self.values.iter()
    }
}

/// `raw` checked against `visible` (the filters the actor can see on the board), with defaults
/// for absent ones and dates resolved against `today`.
///
/// # Errors
///
/// `422` on `filters` for a name that isn't visible, and on `filters.{name}` for a bad value.
/// The request memo key of the board filter `name`'s provider.
pub(crate) fn options_key(filter: &BoardFilter) -> String {
    // The provider too: the dashboard and a page may each have a filter of this name, with
    // different providers, read by one context.
    let provider = filter.dynamic.as_ref().map_or("", |provider| provider.name);
    format!("board:{}:{provider}", filter.name)
}

/// The options `filter`'s provider offers this request, run once (its values must be 1
/// to 64 of `A-Za-z0-9_.:-`; another is a logged `500`). `None` for a filter without a provider.
///
/// # Errors
///
/// The provider's error, or the value rule's `500`.
pub(crate) async fn resolve_options(
    ctx: &crate::context::AdminContext,
    filter: &BoardFilter,
) -> BackroomResult<Option<std::sync::Arc<Vec<crate::provider::Offered>>>> {
    let Some(provider) = &filter.dynamic else {
        return Ok(None);
    };
    let choices = provider.choices(ctx, &options_key(filter)).await?;
    if let Some(bad) = choices.iter().find(|choice| {
        !choice.value.as_str().is_some_and(|value| {
            (1..=64).contains(&value.len())
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
        })
    }) {
        tracing::error!(provider = provider.name, value = %bad.value, "backroom: a board filter's option provider broke its value rule");
        return Err(BackroomError::Internal(format!(
            "option provider `{}` returned the value {}; values are 1 to 64 of `A-Za-z0-9_.:-`",
            provider.name, bad.value
        )));
    }
    Ok(Some(choices))
}

/// `filter`'s options as `resolve_options` memoised them for this request.
pub(crate) fn offered(
    ctx: &crate::context::AdminContext,
    filter: &BoardFilter,
) -> Option<std::sync::Arc<Vec<crate::provider::Offered>>> {
    filter.dynamic.as_ref()?.resolved(ctx, &options_key(filter))
}

/// `offered` gives a provider filter's resolved options (`resolve_options` ran first);
/// `None` offers nothing.
pub(crate) fn validate(
    raw: &RawFilters,
    visible: &[&BoardFilter],
    today: Date,
    timezone: &jiff::tz::TimeZone,
    offered: &dyn Fn(&BoardFilter) -> Option<std::sync::Arc<Vec<crate::provider::Offered>>>,
) -> BackroomResult<BoardFilters> {
    if let Some(name) = raw
        .0
        .keys()
        .find(|name| !visible.iter().any(|filter| filter.name == **name))
    {
        return Err(BackroomError::invalid_field(
            "filters",
            msg!("board_filter.unknown", name = name),
        ));
    }
    let mut values = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    for filter in visible {
        kinds.insert(
            filter.name.clone(),
            match filter.kind {
                Kind::Dates => Declared::Dates,
                Kind::Select { .. } => Declared::Select,
            },
        );
        let field = format!("filters.{}", filter.name);
        let value = match raw.0.get(&filter.name) {
            Some(Raw::Clear) => Canonical::None,
            Some(Raw::Bad) => return Err(BackroomError::invalid_field(field, msg!("board_filter.wrong_type"))),
            None => match &filter.default {
                None => Canonical::None,
                Some(Default::Range(range)) => {
                    resolve_range(*range, today).map_or(Canonical::None, |(start, end)| Canonical::Period(start, end))
                }
                // A provider's default, resolved before this check: the values it
                // offers, in its order.
                Some(Default::Values(values)) if filter.dynamic.is_some() => Canonical::Values(
                    offered(filter)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|choice| choice.value.as_str())
                        .filter(|value| values.iter().any(|given| given == value))
                        .map(str::to_owned)
                        .collect(),
                ),
                Some(Default::Values(values)) => Canonical::Values(ordered(filter, values)),
            },
            Some(raw) => match &filter.kind {
                Kind::Dates => {
                    let (Raw::Text(text) | Raw::Word(text)) = raw else {
                        return Err(BackroomError::invalid_field(field, msg!("board_filter.wrong_type")));
                    };
                    let (start, end) = parse_dates(text, today)
                        .ok_or_else(|| BackroomError::invalid_field(field.clone(), msg!("board_filter.bad_dates")))?;
                    Canonical::Period(start, end)
                }
                Kind::Select { options, multiple } => {
                    let given: Vec<String> = match raw {
                        Raw::Text(text) if *multiple => text.split(',').map(str::to_owned).collect(),
                        Raw::Text(text) | Raw::Word(text) => vec![text.clone()],
                        Raw::List(_) if !multiple => {
                            return Err(BackroomError::invalid_field(field, msg!("board_filter.single")));
                        }
                        Raw::List(items) => items.clone(),
                        Raw::Clear | Raw::Bad => Vec::new(),
                    };
                    if !multiple && given.len() > 1 {
                        return Err(BackroomError::invalid_field(field, msg!("board_filter.single")));
                    }
                    // A provider's values, resolved before this check (`gate`).
                    if filter.dynamic.is_some() {
                        let choices = offered(filter).unwrap_or_default();
                        if let Some(bad) = given.iter().find(|value| {
                            !choices
                                .iter()
                                .any(|choice| choice.value.as_str() == Some(value.as_str()))
                        }) {
                            return Err(BackroomError::invalid_field(
                                field,
                                msg!("board_filter.not_option", value = bad),
                            ));
                        }
                        let ordered: Vec<String> = choices
                            .iter()
                            .filter_map(|choice| choice.value.as_str())
                            .filter(|value| given.iter().any(|given| given == value))
                            .map(str::to_owned)
                            .collect();
                        values.insert(filter.name.clone(), Canonical::Values(ordered));
                        continue;
                    }
                    if let Some(bad) = given
                        .iter()
                        .find(|value| !options.iter().any(|(option, _)| option == *value))
                    {
                        return Err(BackroomError::invalid_field(
                            field,
                            msg!("board_filter.not_option", value = bad),
                        ));
                    }
                    Canonical::Values(ordered(filter, &given))
                }
            },
        };
        values.insert(filter.name.clone(), value);
    }
    Ok(BoardFilters {
        values,
        kinds,
        timezone: timezone.clone(),
    })
}

mod sealed {
    pub trait Sealed {}
}

/// A column type a dates filter bounds: a date, a date-time or an instant (or an
/// optional one). The bound's form follows the type: a date, local midnight, or the instant the
/// day starts on the panel's clock.
pub trait DateLike: sealed::Sealed {
    #[doc(hidden)]
    fn bound(day: Date, timezone: &jiff::tz::TimeZone) -> String;
}

macro_rules! date_like {
    ($($ty:ty => |$day:ident, $tz:ident| $body:expr;)*) => {$(
        impl sealed::Sealed for $ty {}
        impl sealed::Sealed for Option<$ty> {}
        impl DateLike for $ty {
            fn bound($day: Date, $tz: &jiff::tz::TimeZone) -> String {
                $body
            }
        }
        impl DateLike for Option<$ty> {
            fn bound(day: Date, timezone: &jiff::tz::TimeZone) -> String {
                <$ty as DateLike>::bound(day, timezone)
            }
        }
    )*};
}

date_like! {
    Date => |day, _tz| day.to_string();
    jiff::civil::DateTime => |day, _tz| format!("{day}T00:00:00");
    jiff::Timestamp => |day, tz| crate::metric::day_start(day, tz).to_string();
}

/// `values` deduplicated, in `filter`'s option order.
fn ordered(filter: &BoardFilter, values: &[String]) -> Vec<String> {
    filter
        .options_list()
        .iter()
        .filter(|(option, _)| values.contains(option))
        .map(|(option, _)| option.clone())
        .collect()
}

/// A preset's `[start, end)` for `today` (never `all`).
fn resolve_range(range: Range, today: Date) -> Option<(Date, Date)> {
    if range == Range::All {
        return None;
    }
    range.current(today)
}

/// A dates value: a preset, or `YYYY-MM-DD..YYYY-MM-DD` (end inclusive), 1–730 days.
fn parse_dates(text: &str, today: Date) -> Option<(Date, Date)> {
    // Only `YYYY-MM-DD` (jiff would also take a date-time with an offset).
    let day = |text: &str| -> Option<Date> {
        let shaped = text.len() == 10
            && text.bytes().enumerate().all(|(at, byte)| {
                if at == 4 || at == 7 {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            });
        if shaped { text.parse().ok() } else { None }
    };
    if let Some((start, end)) = text.split_once("..") {
        let start = day(start)?;
        let last = day(end)?;
        if last < start {
            return None;
        }
        let end = last.checked_add(1.day()).ok()?;
        let days = start.until(end).ok()?.get_days();
        return (1..=i32::from(crate::metric::MAX_DAYS))
            .contains(&days)
            .then_some((start, end));
    }
    // Only the canonical spelling (`30d`, not `030d`).
    let range = Range::parse(text).filter(|range| range.wire() == text)?;
    if let Range::Days(days) = range
        && !(1..=crate::metric::MAX_DAYS).contains(&days)
    {
        return None;
    }
    resolve_range(range, today)
}

/// The interval of the same length just before `[start, end)`.
pub(crate) fn previous((start, end): (Date, Date)) -> Option<(Date, Date)> {
    let days = start.until(end).ok()?.get_days();
    Some((start.checked_sub(i64::from(days).days()).ok()?, start))
}

/// The length of `[start, end)` in days.
pub(crate) fn days((start, end): (Date, Date)) -> i32 {
    start.until(end).map_or(0, |span| span.get_days())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn north(_: &crate::context::AdminContext) -> crate::Result<Vec<crate::action::Choice>> {
        Ok(Vec::new())
    }

    async fn south(_: &crate::context::AdminContext) -> crate::Result<Vec<crate::action::Choice>> {
        Ok(Vec::new())
    }

    #[test]
    fn a_memo_key_tells_providers_apart() {
        let region = |board: BoardFilter| options_key(&board);
        let first = region(BoardFilter::select("region", "Region").options_with(north));
        assert_ne!(
            first,
            region(BoardFilter::select("region", "Region").options_with(south))
        );
        assert_eq!(
            first,
            region(BoardFilter::select("region", "Region").options_with(north))
        );
    }

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn dates_parse_presets_and_explicit_ranges() {
        let today = day("2026-12-06");
        assert_eq!(parse_dates("7d", today), Some((day("2026-11-30"), day("2026-12-07"))));
        assert_eq!(
            parse_dates("2026-11-01..2026-11-30", today),
            Some((day("2026-11-01"), day("2026-12-01")))
        );
        assert_eq!(parse_dates("2026-11-30..2026-11-01", today), None);
        assert_eq!(
            parse_dates("2025-01-01..2026-12-01", today),
            Some((day("2025-01-01"), day("2026-12-02"))),
            "700 days fit the 730-day cap"
        );
        assert_eq!(parse_dates("2024-01-01..2026-12-01", today), None);
        assert_eq!(parse_dates("all", today), None);
        assert_eq!(parse_dates("731d", today), None);
        // Only the documented spellings (review: jiff takes date-times, `Range::parse` leading zeros).
        assert_eq!(parse_dates("030d", today), None);
        assert_eq!(parse_dates("2026-11-01T00:00+01:00..2026-11-30", today), None);
        assert_eq!(
            parse_dates("9999-12-31..9999-12-31", today),
            None,
            "an end that can't advance"
        );
        assert_eq!(
            previous((day("2026-11-01"), day("2026-12-01"))),
            Some((day("2026-10-02"), day("2026-11-01")))
        );
    }

    #[test]
    fn queries_refuse_repeated_and_nested_keys() {
        assert!(RawFilters::from_query(Some("filter[a]=1&filter[a]=2")).is_err());
        assert!(RawFilters::from_query(Some("filter[a][eq]=1")).is_err());
        let raw = RawFilters::from_query(Some("filter[a]=&filter[b]=x&range=7d")).unwrap();
        assert_eq!(raw.0.get("a"), Some(&Raw::Clear));
        assert_eq!(raw.0.get("b"), Some(&Raw::Text("x".into())));
        assert_eq!(raw.0.len(), 2);
    }

    #[test]
    fn values_are_canonical_and_checked() {
        let status = BoardFilter::select("status", "Status")
            .options([("a", "A"), ("b", "B"), ("c", "C")])
            .multiple()
            .default(["b"]);
        let today = day("2026-12-06");
        let raw = RawFilters::from_query(Some("filter[status]=c,a,c")).unwrap();
        let values = validate(&raw, &[&status], today, &jiff::tz::TimeZone::UTC, &|_| None).unwrap();
        assert_eq!(values.values("status"), ["a", "c"]);
        let absent = validate(
            &RawFilters::default(),
            &[&status],
            today,
            &jiff::tz::TimeZone::UTC,
            &|_| None,
        )
        .unwrap();
        assert_eq!(absent.values("status"), ["b"]);
        let cleared = validate(
            &RawFilters::from_query(Some("filter[status]=")).unwrap(),
            &[&status],
            today,
            &jiff::tz::TimeZone::UTC,
            &|_| None,
        )
        .unwrap();
        assert!(cleared.values("status").is_empty());
        assert!(
            validate(
                &RawFilters::from_query(Some("filter[status]=z")).unwrap(),
                &[&status],
                today,
                &jiff::tz::TimeZone::UTC,
                &|_| None,
            )
            .is_err()
        );
        assert!(
            validate(
                &RawFilters::from_query(Some("filter[other]=z")).unwrap(),
                &[&status],
                today,
                &jiff::tz::TimeZone::UTC,
                &|_| None,
            )
            .is_err()
        );
        // MCP's string is one value: a comma is never a separator there.
        let mcp = RawFilters::from_mcp(Some(&serde_json::json!({ "status": "a,c" }))).unwrap();
        assert!(validate(&mcp, &[&status], today, &jiff::tz::TimeZone::UTC, &|_| None).is_err());
        let mcp = RawFilters::from_mcp(Some(&serde_json::json!({ "status": "a" }))).unwrap();
        assert_eq!(
            validate(&mcp, &[&status], today, &jiff::tz::TimeZone::UTC, &|_| None)
                .unwrap()
                .values("status"),
            ["a"]
        );
    }
}
