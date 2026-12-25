//! Explore: one read-only aggregate per request (a measure over at most one date and one other
//! field), over exactly the rows the actor's own list returns.
//!
//! A resource declares it with `o.aggregates(|a| ..)` (or [`Resource::aggregates`] on a
//! hand-written resource) and the panel sets its cost limits with
//! [`BackroomPanel::explore`](crate::BackroomPanel::explore). Database-backed resources have it by
//! default; `.human_only()` keeps it to people.
//!
//! [`Resource::aggregates`]: crate::resource::Resource::aggregates

use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use crate::model_resource::IntoColumns;

mod compile;
pub(crate) mod gate;
pub(crate) mod quota;
pub(crate) mod run;
pub(crate) mod spec;

pub(crate) use gate::ability;
pub(crate) use run::{Ask, run};

/// The shortest timeout a resource may set.
pub(crate) const MIN_TIMEOUT: Duration = Duration::from_millis(100);
/// The longest timeout a resource may set: below laravel-http's 30 s request limit, so every
/// budget ends in a `too_slow` answer first.
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(20);
/// The default timeout.
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// How a resource's Explore was declared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Declared {
    /// Nothing said: on for database stores, with the default policy.
    #[default]
    Default,
    /// `aggregates(..)` (or [`AggregatesDef::new`]).
    On,
    /// `aggregates_off()` (or [`AggregatesDef::off`]).
    Off,
}

/// A resource's Explore policy: which fields it groups and measures, who may ask, and its limits.
/// Built with [`AggregatesDef::new`] (or [`AggregatesDef::off`]) and its builder methods; a
/// resource that says nothing has [`AggregatesDef::default`], the default policy.
///
/// ```
/// # use backroom::explore::AggregatesDef;
/// # use std::time::Duration;
/// let def = AggregatesDef::new()
///     .dimensions(["status", "created_at"])
///     .measures(["total"])
///     .roles(["admin"])
///     .per_hour(120)
///     .timeout(Duration::from_secs(3));
/// # let _ = def;
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct AggregatesDef {
    pub(crate) declared: Declared,
    pub(crate) dimensions: Option<Vec<String>>,
    pub(crate) measures: Option<Vec<String>>,
    pub(crate) roles: Vec<String>,
    pub(crate) human_only: bool,
    pub(crate) per_hour: Option<u32>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) all_time: bool,
    /// Both `aggregates(..)` and `aggregates_off()` were declared (a boot problem).
    pub(crate) contradicted: bool,
}

impl AggregatesDef {
    /// An explicit declaration: on, even for a store that isn't a database (which must then
    /// implement the list-narrowed reads).
    pub fn new() -> Self {
        Self {
            declared: Declared::On,
            ..Self::default()
        }
    }

    /// No Explore on this resource.
    pub fn off() -> Self {
        Self {
            declared: Declared::Off,
            ..Self::default()
        }
    }

    /// The fields it may group by (default: every eligible filterable field). Each must be
    /// filterable.
    pub fn dimensions<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.dimensions = Some(fields.into_iter().map(Into::into).collect());
        self
    }

    /// The fields it may measure (default: every eligible field); `count` is always offered.
    pub fn measures<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.measures = Some(fields.into_iter().map(Into::into).collect());
        self
    }

    /// Only actors with one of these roles may explore (default: anyone who may list).
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// Keeps Explore to people on this resource: agents and services can't aggregate it.
    pub const fn human_only(mut self) -> Self {
        self.human_only = true;
        self
    }

    /// A tighter hourly limit for this resource, on the same per-actor counter as the panel's
    /// (see [`Explore::per_hour`]).
    pub const fn per_hour(mut self, requests: u32) -> Self {
        self.per_hour = Some(requests);
        self
    }

    /// How long one request may run (100 ms to 20 s, default 5 s).
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// On a `large_table()` resource, allow `range=all`: the owner says the dimensions are
    /// indexed.
    pub const fn all_time(mut self) -> Self {
        self.all_time = true;
        self
    }

    /// The request budget.
    pub(crate) fn budget(&self) -> Duration {
        self.timeout.unwrap_or(DEFAULT_TIMEOUT)
    }
}

/// The typed form of [`AggregatesDef`] that `o.aggregates(|a| ..)` hands a resource file, which
/// names fields as columns.
#[non_exhaustive]
#[must_use]
pub struct Aggregates<M> {
    pub(crate) def: AggregatesDef,
    _model: PhantomData<fn() -> M>,
}

impl<M> std::fmt::Debug for Aggregates<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Aggregates").field(&self.def).finish()
    }
}

impl<M> Aggregates<M> {
    pub(crate) fn new() -> Self {
        Self {
            def: AggregatesDef::new(),
            _model: PhantomData,
        }
    }

    /// See [`AggregatesDef::dimensions`].
    pub fn dimensions(mut self, columns: impl IntoColumns<M>) -> Self {
        self.def = self.def.dimensions(columns.column_names());
        self
    }

    /// See [`AggregatesDef::measures`].
    pub fn measures(mut self, columns: impl IntoColumns<M>) -> Self {
        self.def = self.def.measures(columns.column_names());
        self
    }

    /// See [`AggregatesDef::roles`].
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.def = self.def.roles(roles);
        self
    }

    /// See [`AggregatesDef::human_only`].
    pub fn human_only(mut self) -> Self {
        self.def = self.def.human_only();
        self
    }

    /// See [`AggregatesDef::per_hour`].
    pub fn per_hour(mut self, requests: u32) -> Self {
        self.def = self.def.per_hour(requests);
        self
    }

    /// See [`AggregatesDef::timeout`].
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.def = self.def.timeout(timeout);
        self
    }

    /// See [`AggregatesDef::all_time`].
    pub fn all_time(mut self) -> Self {
        self.def = self.def.all_time();
        self
    }
}

/// The panel's Explore limits: `BackroomPanel::explore(|e| e.per_hour(1000, 60).concurrent(4))`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct Explore {
    pub(crate) people_per_hour: u32,
    pub(crate) agents_per_hour: u32,
    pub(crate) concurrent: u32,
}

impl Default for Explore {
    fn default() -> Self {
        Self {
            people_per_hour: 1000,
            agents_per_hour: 60,
            concurrent: 4,
        }
    }
}

impl Explore {
    /// Requests per clock hour for a person, then for an agent or service (default 1,000 and
    /// 60). Every request that reaches the database counts, a revalidation included.
    pub const fn per_hour(mut self, people: u32, agents: u32) -> Self {
        self.people_per_hour = people;
        self.agents_per_hour = agents;
        self
    }

    /// Requests running at once in this process, panel-wide (default 4, at least 1).
    pub const fn concurrent(mut self, requests: u32) -> Self {
        self.concurrent = if requests == 0 { 1 } else { requests };
        self
    }

    /// The hourly limit of a person (`human`) or an agent or service.
    pub(crate) const fn hourly(&self, human: bool) -> u32 {
        if human {
            self.people_per_hour
        } else {
            self.agents_per_hour
        }
    }
}

/// Explore at run time: the panel's limits and its process permits.
#[derive(Debug)]
pub(crate) struct ExploreRuntime {
    pub(crate) settings: Explore,
    pub(crate) concurrent: Arc<Semaphore>,
    pub(crate) actors: crate::permits::ActorPermits,
}

impl ExploreRuntime {
    pub(crate) fn new(settings: Explore) -> Self {
        let permits = usize::try_from(settings.concurrent).unwrap_or(1).max(1);
        Self {
            settings,
            concurrent: Arc::new(Semaphore::new(permits)),
            actors: crate::permits::ActorPermits::default(),
        }
    }
}

/// A computed chart as CSV: its category column, then one column per series, then a `Total`
/// line when the chart has a total. Numbers are written as they are (they can't start a
/// formula); every label goes through the CSV neutralization. `None` for a value card.
pub(crate) fn csv(item: &crate::data::ItemResult) -> Option<(String, usize)> {
    use crate::security::enforce::{csv_field, csv_line};
    use serde_json::Value;
    let crate::data::WidgetData::Chart(chart) = item.data()? else {
        return None;
    };
    let number = |value: Option<&crate::data::Num>| match value.map(serde_json::to_value) {
        Some(Ok(Value::Number(number))) => number.to_string(),
        Some(Ok(Value::String(digits))) => digits,
        _ => String::new(),
    };
    let first = match chart.x {
        crate::data::XAxis::Date { .. } | crate::data::XAxis::Instant { .. } => "Date",
        crate::data::XAxis::Category | crate::data::XAxis::Number => "Group",
    };
    let mut out = csv_line(
        std::iter::once(Value::from(first)).chain(chart.series.iter().map(|series| Value::from(series.label.clone()))),
    );
    for (index, category) in chart.categories.iter().enumerate() {
        let mut cells = vec![csv_field(Value::from(category.clone()))];
        cells.extend(
            chart
                .series
                .iter()
                .map(|series| number(series.values.get(index).and_then(Option::as_ref))),
        );
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    if chart.series.len() == 1
        && let Some(total) = &chart.total
    {
        let name = if chart.total_kind == Some(crate::data::TotalKind::Average) {
            "Avg"
        } else {
            "Total"
        };
        out.push_str(&format!("{name},{}\n", number(Some(total))));
    }
    Some((out, chart.categories.len()))
}

/// A person explores with two requests at once (a superseded one may still be finishing), an
/// agent or service with one.
pub(crate) const fn slots(human: bool) -> u32 {
    if human { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chart's CSV ends with its total, named "Avg" when it is an average.
    #[test]
    fn a_csv_names_an_average_total() {
        use crate::data::{ChartData, ItemKind, ItemOutcome, ItemResult, Num, WidgetData};
        let item = |chart: ChartData| ItemResult {
            id: "basket".into(),
            kind: ItemKind::Metric,
            title: "Basket size".into(),
            resource: None,
            metric: None,
            tab: None,
            range: None,
            ranges: Vec::new(),
            period: None,
            computed_at: "2026-12-03T10:04:00Z".parse().expect("a time"),
            cached: false,
            outcome: ItemOutcome::Data(WidgetData::Chart(chart)),
            actors: None,
            records: None,
            localized: false,
        };
        let chart = || ChartData::area().categories(["a"]).series("Basket", [Num::Int(2)]);
        let (text, _) = csv(&item(chart().average_total(Num::Float(2.5)))).expect("a chart");
        assert!(text.ends_with("Avg,2.5\n"), "{text}");
        let (text, _) = csv(&item(chart().total(Num::Int(2)))).expect("a chart");
        assert!(text.ends_with("Total,2\n"), "{text}");
    }

    #[test]
    fn the_builders_are_the_only_way_to_set_a_policy() {
        let def = AggregatesDef::new()
            .dimensions(["status"])
            .measures(["total"])
            .roles(["admin"])
            .human_only()
            .per_hour(5)
            .timeout(Duration::from_secs(2))
            .all_time();
        assert_eq!(def.declared, Declared::On);
        assert_eq!(def.dimensions.as_deref(), Some(&["status".to_owned()][..]));
        assert_eq!(def.measures.as_deref(), Some(&["total".to_owned()][..]));
        assert_eq!(def.roles, ["admin"]);
        assert!(def.human_only && def.all_time);
        assert_eq!(def.per_hour, Some(5));
        assert_eq!(def.budget(), Duration::from_secs(2));
        assert_eq!(AggregatesDef::off().declared, Declared::Off);
        let default = AggregatesDef::default();
        assert_eq!(default.declared, Declared::Default);
        assert_eq!(default.budget(), DEFAULT_TIMEOUT);
        assert!(!default.human_only);
        let explore = Explore::default().per_hour(10, 2).concurrent(0);
        assert_eq!(
            (explore.hourly(true), explore.hourly(false), explore.concurrent),
            (10, 2, 1)
        );
    }
}
