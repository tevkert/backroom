//! Agent guardrails: rolling budgets on how much a non-human caller may change, per-action
//! throttles, and a circuit breaker that freezes a token to read-only once a budget runs out.
//!
//! An agent (and, with `.services(true)`, a service) is charged when it writes: one mutation
//! and the records it touches, reserved at one seam per entry point outside any transaction, the
//! rest charged from the locked write's own plan before it writes. Each budget
//! is a two-window weighted counter in `backroom_quotas`. A spent budget answers `429
//! budget_exceeded`; a tripping one also narrows the token's mode in `backroom_tokens`
//! (`tripped_mode`), which only a person (or the local console) clears.

mod counter;
mod deny;
mod trip;

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::PanelRuntime;
use crate::context::{AccessMode, Actor, ActorKind};

pub(crate) use counter::usage;
pub(crate) use counter::{Ask, Key, admit, charge_model_refusal, charge_refusal, fresh_token, meter, write_authority};
pub(crate) use deny::{Refused, bounded, paid_scope, scoped};
#[cfg(feature = "ai")]
pub(crate) use trip::narrowed_now;
pub(crate) use trip::{
    can_clear, clear_trip, clear_trip_trusted, narrowed, prune, prune_key_claims, trip_state, tripped_count,
};

/// The four `backroom_tokens` columns the circuit breaker keeps.
pub(crate) const TRIP_COLUMNS: [&str; 4] = ["tripped_mode", "tripped_at", "tripped_reason", "tripped_trace"];

/// A panel's agent guardrails (`BackroomPanel::guardrails`): rolling hourly budgets for every
/// agent token (services too with [`services`](Self::services)), and a burst of refusals
/// that trips the breaker. A tripped token is frozen to [`AccessMode::ReadOnly`] until a person
/// clears it. Every budget is off until set.
///
/// ```
/// use backroom::BackroomPanel;
///
/// let panel = BackroomPanel::new("main").guardrails(|g| {
///     g.mutations_per_hour(100)
///         .targets_per_hour(500)
///         .denied_burst(15, std::time::Duration::from_secs(600))
///         .notify_roles(["admin"])
/// });
/// ```
#[derive(Clone, Debug, Default)]
pub struct Guardrails {
    pub(crate) mutations_per_hour: Option<u32>,
    pub(crate) targets_per_hour: Option<u32>,
    pub(crate) denied_burst: Option<(u32, Duration)>,
    pub(crate) notify_roles: Vec<String>,
    pub(crate) services: bool,
    pub(crate) per_owner: bool,
}

impl Guardrails {
    /// The most writes (creates, updates, deletes, moves, page saves and action calls) one token
    /// makes in a rolling hour. Spending it trips the token.
    #[must_use]
    pub const fn mutations_per_hour(mut self, limit: u32) -> Self {
        self.mutations_per_hour = Some(limit);
        self
    }

    /// The most records one token's writes touch in a rolling hour (an action counts its
    /// targets, an import its rows, a create or update its inline rows and links too). Spending it
    /// trips the token.
    #[must_use]
    pub const fn targets_per_hour(mut self, limit: u32) -> Self {
        self.targets_per_hour = Some(limit);
        self
    }

    /// Trips a token refused `count` times (`403`) within `window` (one minute to one hour).
    #[must_use]
    pub const fn denied_burst(mut self, count: u32, window: Duration) -> Self {
        self.denied_burst = Some((count, window));
        self
    }

    /// Who hears of a trip, beside the person the token acts for.
    #[must_use]
    pub fn notify_roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.notify_roles.extend(roles.into_iter().map(Into::into));
        self
    }

    /// Whether service tokens are budgeted too (default `false`: agents only).
    #[must_use]
    pub const fn services(mut self, on: bool) -> Self {
        self.services = on;
        self
    }

    /// Whether the agents one person delegates to also share the hourly budgets between them
    /// (default `false`: each token has its own).
    #[must_use]
    pub const fn per_owner(mut self, on: bool) -> Self {
        self.per_owner = on;
        self
    }

    /// The configuration, one line each (the console's `backroom:guardrails`).
    pub(crate) fn describe(&self) -> Vec<String> {
        let budget = |limit: Option<u32>| limit.map_or_else(|| "off".to_owned(), |limit| format!("{limit} per hour"));
        let mut lines = vec![
            format!("mutations_per_hour  {}", budget(self.mutations_per_hour)),
            format!("targets_per_hour    {}", budget(self.targets_per_hour)),
            format!(
                "denied_burst        {}",
                self.denied_burst.map_or_else(
                    || "off".to_owned(),
                    |(count, window)| format!("{count} per {} s", window.as_secs())
                )
            ),
            "on_trip             freeze (read_only)".to_owned(),
            format!(
                "services            {}",
                if self.services { "budgeted" } else { "exempt" }
            ),
            format!(
                "per_owner           {}",
                if self.per_owner { "shared" } else { "per token" }
            ),
        ];
        if !self.notify_roles.is_empty() {
            lines.push(format!("notify_roles        {}", self.notify_roles.join(", ")));
        }
        lines
    }

    /// What boot refuses.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.mutations_per_hour == Some(0) {
            problems.push("mutations_per_hour: the budget is at least 1".to_owned());
        }
        if self.targets_per_hour == Some(0) {
            problems.push("targets_per_hour: the budget is at least 1".to_owned());
        }
        if let Some((count, window)) = self.denied_burst {
            if count == 0 {
                problems.push("denied_burst: the count is at least 1".to_owned());
            }
            if !(60..=3600).contains(&window.as_secs()) || window.subsec_nanos() != 0 {
                problems.push("denied_burst: the window is whole seconds from one minute to one hour".to_owned());
            }
        }
        if self
            .notify_roles
            .iter()
            .any(|role| role.trim().is_empty() || role.trim() != role)
        {
            problems.push("notify_roles: a role is a non-blank name without surrounding spaces".to_owned());
        }
        problems
    }
}

/// A per-action throttle (`#[backroom::action(budget = "10/hour")]` or
/// [`Action::budget`](crate::Action::budget)): how often one agent may call the action in a
/// rolling hour or day. Over it the call is `429 budget_exceeded`; with [`trips`](Self::trips)
/// it also trips the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActionBudget {
    limit: u32,
    window: u32,
    trips: bool,
}

impl ActionBudget {
    /// `limit` calls per rolling hour.
    pub const fn per_hour(limit: u32) -> Self {
        Self {
            limit,
            window: 3600,
            trips: false,
        }
    }

    /// `limit` calls per rolling day.
    pub const fn per_day(limit: u32) -> Self {
        Self {
            limit,
            window: 86_400,
            trips: false,
        }
    }

    /// Also trips the token's circuit breaker when spent.
    #[must_use]
    pub const fn trips(mut self) -> Self {
        self.trips = true;
        self
    }

    /// The calls it allows per window.
    pub const fn limit(self) -> u32 {
        self.limit
    }

    /// The window, in seconds (3,600 or 86,400).
    pub const fn window_seconds(self) -> u32 {
        self.window
    }

    /// Whether spending it trips the token.
    pub const fn is_tripping(self) -> bool {
        self.trips
    }

    /// `<n>/hour` or `<n>/day`, `n` a whole number from 1: what the action macro's `budget`
    /// takes.
    ///
    /// # Errors
    ///
    /// What is wrong with `text`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let shape = || format!("`{text}` isn't a budget: write `<n>/hour` or `<n>/day`, like `10/hour`");
        let (count, unit) = text.split_once('/').ok_or_else(shape)?;
        if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(shape());
        }
        let limit: u32 = count.parse().map_err(|_| shape())?;
        if limit == 0 {
            return Err("a budget allows at least 1 call".to_owned());
        }
        match unit {
            "hour" => Ok(Self::per_hour(limit)),
            "day" => Ok(Self::per_day(limit)),
            _ => Err(shape()),
        }
    }
}

/// A trip, as a token's JSON shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A token's tripped circuit breaker (`backroom::guardrails::TrippedSummary`).")
)]
#[non_exhaustive]
pub struct TrippedSummary {
    /// The mode the token acts in until a person clears the trip: `read_only`.
    pub mode: AccessMode,
    /// When.
    #[cfg_attr(feature = "wire-contract", schemars(with = "crate::IsoTimestamp"))]
    pub at: laravel::time::Timestamp,
    /// The budget that ran out (`mutations_per_hour`, `targets_per_hour`, `denied_burst`,
    /// `action:<resource>.<action>`, or an `owner.` one).
    pub reason: String,
}

/// One budget, as `whoami` and `GET /guardrails` show it: approximate, since a two-window
/// counter weighs the previous window by how much of it still falls within the rolling one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One guardrail budget and how much of it is used (`backroom::guardrails::BudgetUse`).")
)]
#[non_exhaustive]
pub struct BudgetUse {
    /// The budget (`mutations_per_hour`, `targets_per_hour`, `denied_burst`, or an `owner.` one).
    pub name: String,
    /// Its size.
    pub limit: u64,
    /// What the rolling window holds now (approximate).
    pub used: u64,
    /// The rolling window, in seconds.
    pub window_seconds: u64,
}

/// The caller's guardrails: its trip and its budgets (MCP `whoami`, `GET /guardrails`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "The caller's guardrails (`backroom::guardrails::GuardrailsView`).")
)]
#[non_exhaustive]
pub struct GuardrailsView {
    /// The caller's tripped circuit breaker, if any.
    pub tripped: Option<TrippedSummary>,
    /// The panel budgets that apply to the caller (empty for a person, or when none is set).
    pub budgets: Vec<BudgetUse>,
}

/// Who a guarded call is charged to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Subject {
    /// A token: its counters, and a trip on its row.
    Token(String),
    /// An actor without a token (an application's `acting_as`): counted and refused, never
    /// tripped, since nothing stores a trip for it.
    Actor(ActorKind, String),
}

impl Subject {
    /// The `(actor_kind, actor_id)` its counters are kept under.
    pub(crate) fn key(&self) -> (&'static str, String) {
        match self {
            Self::Token(id) => ("token", id.clone()),
            Self::Actor(ActorKind::Service, id) => ("actor.service", id.clone()),
            Self::Actor(_, id) => ("actor.agent", id.clone()),
        }
    }
}

impl PanelRuntime {
    /// The panel's guardrails, if it sets any.
    pub(crate) fn guardrails(&self) -> Option<&Guardrails> {
        self.blueprint.guardrails.as_ref()
    }
}

/// Who `actor`'s guarded calls are charged to: agents, and services when the panel says so;
/// never a person.
pub(crate) fn subject(rt: &PanelRuntime, actor: &Actor) -> Option<Subject> {
    let services = rt.guardrails().is_some_and(|g| g.services);
    match actor.kind {
        ActorKind::Human => None,
        ActorKind::Service if !services => None,
        kind => Some(match &actor.token_id {
            Some(id) => Subject::Token(id.clone()),
            None => Subject::Actor(kind, actor.id.clone()),
        }),
    }
}

/// The `backroom_quotas` name of action `action` on `slug`'s throttle with a `window`-second
/// window: a hash of the two names, each prefixed by its length so no two pairs collide, and of
/// the window, so changing it starts a fresh count.
pub(crate) fn action_bucket(slug: &str, action: &str, window: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in [slug, action] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher.update(window.to_be_bytes());
    format!("a:{}", &hex::encode(hasher.finalize())[..8])
}

/// What a throttle's refusal and trip call it: `action:<slug>.<action>`, at most 128 characters
/// (the trip's stored reason).
pub(crate) fn action_label(slug: &str, action: &str) -> String {
    format!("action:{slug}.{action}").chars().take(128).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_parse_strictly() {
        assert_eq!(ActionBudget::parse("10/hour"), Ok(ActionBudget::per_hour(10)));
        assert_eq!(ActionBudget::parse("3/day"), Ok(ActionBudget::per_day(3)));
        for bad in [
            "0/hour",
            "10/minute",
            "10",
            "/hour",
            "-1/hour",
            "+1/hour",
            "1 /hour",
            "99999999999/hour",
        ] {
            assert!(ActionBudget::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn action_buckets_separate_pairs_and_windows() {
        let a = action_bucket("ab", "c", 3600);
        assert_eq!(a.len(), 10);
        assert_ne!(a, action_bucket("a", "bc", 3600));
        assert_ne!(a, action_bucket("ab", "c", 86_400));
        assert_eq!(a, action_bucket("ab", "c", 3600));
    }

    #[test]
    fn boot_refuses_empty_budgets() {
        let g = Guardrails::default()
            .mutations_per_hour(0)
            .denied_burst(0, Duration::from_secs(30))
            .notify_roles([" admin"]);
        let problems = g.problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(Guardrails::default().mutations_per_hour(1).problems().is_empty());
        assert!(
            Guardrails::default()
                .denied_burst(1, Duration::from_secs(3600))
                .problems()
                .is_empty()
        );
        assert_eq!(
            Guardrails::default()
                .denied_burst(1, Duration::from_secs(3601))
                .problems()
                .len(),
            1
        );
    }
}
