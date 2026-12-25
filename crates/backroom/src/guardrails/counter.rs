//! Admission: every charged budget of one call, in one transaction outside the caller's, under a
//! fixed lock order, all or nothing; and the reservation that charge becomes.
//!
//! A budget is a two-window weighted counter: the current fixed window's count plus the previous
//! window's, weighted by how much of it still falls within the rolling window. It approximates a
//! rolling window without a row per call.
//!
//! A call is charged once at its seam (one write and its root record), after a write's token has
//! had its trip read fresh. The rest of its size is charged by the locked write itself, from the
//! plan it is about to carry out (the links it adds and removes, the inline rows it creates,
//! updates and deletes, the rows a move renumbers), before any of it is written: [`meter`].
//!
//! A budget limits the harm an agent can do; it is no bill. So a charge is never taken back: a
//! call that fails after its admission keeps it, an attempt a write makes again pays again, and a
//! concurrent duplicate under one idempotency claim rides on the first call's standing charge. A
//! call can be overcharged, never run uncharged. The one call charged nothing is the one refused
//! before admission (`422`, bigger than a whole budget).

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::future::BoxFuture;
use laravel::db::{self, col, values};

use super::deny::Cover;
use super::{Subject, action_bucket, subject};
use crate::PanelRuntime;
use crate::context::{AccessMode, AdminContext, BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::security::tokens::TokenRecord;

/// The longest a charge waits for a connection beside an application's open transaction.
const WAIT: Duration = Duration::from_secs(5);

/// What one call costs at its seam.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ask<'a> {
    /// Writes (0 or 1).
    pub(crate) mutations: u64,
    /// Records touched, as far as the seam knows them (the locked write meters the rest).
    pub(crate) targets: u64,
    /// The action called, with its throttle.
    pub(crate) action: Option<(&'a str, &'a str, crate::ActionBudget)>,
    /// The call's ledger identity: a concurrent duplicate of a call already charged is charged
    /// nothing.
    pub(crate) key: Option<Key<'a>>,
    /// A refusal (`403`) for the `denied_burst` budget.
    pub(crate) refusal: bool,
    /// The refused call was a model's own ([`charge_model_refusal`]).
    pub(crate) by_model: bool,
    /// A write: the token's trip is read fresh before anything is charged, and the call meters
    /// its plan.
    pub(crate) write: bool,
}

/// A keyed call's ledger identity: the same key with another request body is another call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Key<'a> {
    pub(crate) slug: &'a str,
    pub(crate) action: &'a str,
    pub(crate) key: &'a str,
    pub(crate) request_hash: &'a str,
}

/// One budget a call is charged against.
#[derive(Clone, Debug)]
pub(super) struct Dim {
    actor_kind: &'static str,
    actor_id: String,
    /// Its `backroom_quotas` name.
    name: String,
    /// What a refusal and a trip call it.
    budget: String,
    limit: i64,
    window: i64,
    cost: i64,
    /// Whether spending it trips the token.
    trips: bool,
    /// A panel budget (`g.`): one a call made inside work its principal already paid for isn't
    /// charged again.
    general: bool,
}

/// A refusal inside a charge's transaction (it rolls the earlier increments back).
#[derive(Clone, Debug)]
pub(super) struct Over {
    dim: Dim,
    window_start: i64,
    retry_after: u64,
}

impl std::fmt::Display for Over {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the {} budget is spent", self.dim.budget)
    }
}

impl std::error::Error for Over {}

impl Over {
    /// What [`trip::refused`](super::trip::refused) records and answers.
    fn spent(&self) -> super::trip::Spent {
        super::trip::Spent {
            budget: self.dim.budget.clone(),
            bucket: self.dim.name.clone(),
            owner: self.dim.actor_kind == "owner",
            window_start: self.window_start,
            limit: self.dim.limit,
            retry_after: self.retry_after,
            trips: self.dim.trips,
        }
    }
}

/// The fixed window `now` falls in, for windows of `length` seconds: its start, and how far
/// into it `now` is.
const fn window_of(now: i64, length: i64) -> (i64, i64) {
    let into = now.rem_euclid(length);
    (now - into, into)
}

/// The previous window's count, weighted by the share of it the rolling window still covers
/// (floored, as the admission's check reads it).
fn weighted(previous: i64, length: i64, into: i64) -> i64 {
    let share = i128::from(previous) * i128::from(length - into) / i128::from(length);
    i64::try_from(share).unwrap_or(i64::MAX)
}

/// The latest offset into a window of `length` at which `count` from the window before weighs
/// `left` or less: `floor(count · (length − at) / length) ≤ left` holds exactly when
/// `at ≥ length − floor(((left + 1) · length − 1) / count)`.
fn fades_at(count: i64, left: i64, length: i64) -> i64 {
    if count <= 0 || left >= count {
        return 0;
    }
    let tail = (i128::from(left) + 1) * i128::from(length) - 1;
    let tail = i64::try_from(tail / i128::from(count)).unwrap_or(length).min(length);
    length - tail
}

/// The seconds until a call costing `cost` fits a budget of `limit` whose current window holds
/// `current` and whose previous one held `previous`, `into` seconds into a window of `length`:
/// the earliest second at which the floored weight leaves room, at most `length`, at least 1.
pub(super) fn retry_after(limit: i64, cost: i64, previous: i64, current: i64, length: i64, into: i64) -> u64 {
    let room = limit - cost;
    let wait = if room < 0 {
        length
    } else if current <= room {
        // The previous window's weight has to fall to `room - current`.
        fades_at(previous, room - current, length).max(into + 1) - into
    } else {
        // Only the next window helps, where this one's count is the weighted one.
        (length - into) + fades_at(current, room, length)
    };
    u64::try_from(wait.clamp(1, length)).unwrap_or(1)
}

/// The budgets `ask` charges for `who`, in lock order: the panel budgets of a write even at no
/// cost yet (its plan may charge them), a refusal's `denied_burst`, and the action's throttle.
fn dims(rt: &PanelRuntime, ctx: &AdminContext, who: &Subject, ask: &Ask<'_>) -> Vec<Dim> {
    let (kind, id) = who.key();
    let mut dims = Vec::new();
    let mut panel = |actor_kind: &'static str, actor_id: &str, prefix: &str| {
        let Some(g) = rt.guardrails() else {
            return;
        };
        for (name, budget, limit, cost) in [
            ("g.mut", "mutations_per_hour", g.mutations_per_hour, ask.mutations),
            ("g.tgt", "targets_per_hour", g.targets_per_hour, ask.targets),
        ] {
            if let Some(limit) = limit
                && (cost > 0 || ask.write)
            {
                dims.push(Dim {
                    actor_kind,
                    actor_id: actor_id.to_owned(),
                    name: name.to_owned(),
                    budget: format!("{prefix}{budget}"),
                    limit: i64::from(limit),
                    window: 3600,
                    cost: i64::try_from(cost).unwrap_or(i64::MAX),
                    trips: true,
                    general: true,
                });
            }
        }
        if ask.refusal
            && prefix.is_empty()
            && let Some((count, window)) = g.denied_burst
        {
            dims.push(Dim {
                actor_kind,
                actor_id: actor_id.to_owned(),
                name: "g.deny".to_owned(),
                budget: "denied_burst".to_owned(),
                limit: i64::from(count),
                window: i64::try_from(window.as_secs()).unwrap_or(3600).clamp(60, 3600),
                cost: 1,
                trips: true,
                general: true,
            });
        }
    };
    panel(kind, &id, "");
    // A person's delegated agents share the owner's budgets too.
    if rt.guardrails().is_some_and(|g| g.per_owner)
        && let Some(owner) = &ctx.actor.on_behalf_of
    {
        panel("owner", owner, "owner.");
    }
    if let Some((slug, action, budget)) = ask.action {
        dims.push(Dim {
            actor_kind: kind,
            actor_id: id,
            budget: super::action_label(slug, action),
            name: action_bucket(slug, action, budget.window_seconds()),
            limit: i64::from(budget.limit()),
            window: i64::from(budget.window_seconds()),
            cost: 1,
            trips: budget.is_tripping(),
            general: false,
        });
    }
    // One order for every caller, so two calls that share budgets can't deadlock.
    dims.sort_by(|a, b| (a.actor_kind, &a.actor_id, &a.name).cmp(&(b.actor_kind, &b.actor_id, &b.name)));
    dims
}

/// One budget as a reservation holds it.
#[derive(Clone, Debug)]
struct Held {
    dim: Dim,
    /// What the seam charged.
    upfront: i64,
}

/// The idempotency claim a call makes.
#[derive(Clone, Debug)]
struct Claim {
    actor_kind: &'static str,
    actor_id: String,
    name: String,
}

/// What a reservation holds while its call runs.
#[derive(Debug, Default)]
struct State {
    held: Vec<Held>,
    /// The largest plan each part of the call charged (mutations, targets): what the call
    /// weighs against a whole budget. Every attempt is charged; this only sizes the call.
    parts: BTreeMap<String, (u64, u64)>,
    /// A budget the plan found spent: recorded (and tripped) once the write is over.
    spent: Option<super::trip::Spent>,
}

/// A charged call's meter: what it holds, and what the locked write charges to it.
pub(crate) struct Meter {
    rt: PanelRuntime,
    ctx: AdminContext,
    who: Subject,
    state: Mutex<State>,
}

impl Meter {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One call's charge: run its work with [`run`](Self::run), then [`finish`](Self::finish) it.
/// Nothing a reservation charged is ever taken back: a call that fails, or that a caller rolls
/// back on a database where the charge committed on its own, keeps it.
#[must_use]
pub(crate) struct Reservation {
    cover: Option<Cover>,
    /// The meter this call charges and settles; a scope inside other work leaves that work's.
    meter: Option<Arc<Meter>>,
}

impl Reservation {
    /// Nothing charged, and no principal to cover (a read-only actor, a read).
    const fn none() -> Self {
        Self {
            cover: None,
            meter: None,
        }
    }

    /// Nothing charged, and the work admits `token` (if any) under the cover it runs inside.
    fn admission(token: Option<&str>) -> Self {
        Self {
            cover: token.map(Cover::admission),
            meter: None,
        }
    }

    /// The cover of a write's work `ctx`'s principal already paid for (a run's worker, an approved
    /// request's execution), with `ctx` reloaded as committed for it: it admits `ctx`'s token, and
    /// for a principal the guardrails count, nothing more is charged at its seams and its locked
    /// writes meter their plans as a direct call's body does.
    pub(super) fn paid(rt: &PanelRuntime, ctx: &AdminContext) -> Self {
        let token = ctx.actor.token_id.as_deref();
        let Some(who) = subject(rt, &ctx.actor) else {
            return Self::admission(token);
        };
        let ask = Ask {
            write: true,
            ..Ask::default()
        };
        let held = dims(rt, ctx, &who, &ask)
            .into_iter()
            .filter(|dim| dim.general)
            .map(|dim| Held { upfront: 0, dim })
            .collect();
        let meter = Meter {
            rt: rt.clone(),
            ctx: ctx.clone(),
            who: who.clone(),
            state: Mutex::new(State {
                held,
                ..State::default()
            }),
        };
        let meter = Arc::new(meter);
        Self {
            cover: Some(Cover::new(who, Arc::clone(&meter), token)),
            meter: Some(meter),
        }
    }

    /// Runs `work` under this call's cover: inside it the same principal isn't charged the panel
    /// budgets again, a write by a token it admitted checks only the trips the work made, and the
    /// locked write meters its plan to this reservation.
    pub(crate) async fn run<F: Future>(&self, work: F) -> F::Output {
        match &self.cover {
            Some(cover) => super::deny::covered(cover.clone(), work).await,
            None => work.await,
        }
    }

    /// Ends the call: a budget its plan found spent is recorded (and trips the token) now, outside
    /// the write that rolled back. Failures are logged.
    pub(crate) fn finish(self) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let Some(meter) = self.meter else {
                return;
            };
            let spent = meter.state().spent.take();
            if let Some(spent) = spent {
                let _ = super::trip::refused(&meter.rt, &meter.ctx, &meter.who, spent).await;
            }
        })
    }
}

/// Charges part `part` of the locked write this task runs, from its plan, before it writes:
/// `mutations` writes and `targets` records more than the seam reserved. Every attempt that plans
/// is charged afresh (an attempt the write makes again pays again, unless the attempt before it
/// rolled its charge back with it); a call with no reservation (a person, a dry run, work already
/// paid for) charges nothing.
///
/// # Errors
///
/// `422 budget_cost_exceeds_limit` when the call would cost more than a budget holds at all;
/// `429 budget_exceeded` when a budget is spent (recorded, and tripping, once the write is over);
/// or the database's error.
pub(crate) fn meter(part: String, mutations: u64, targets: u64) -> BoxFuture<'static, BackroomResult<()>> {
    Box::pin(async move {
        let Some(meter) = super::deny::meter() else {
            return Ok(());
        };
        let charges: Vec<(Dim, i64)> = {
            let mut state = meter.state();
            let entry = state.parts.entry(part).or_default();
            entry.0 = entry.0.max(mutations);
            entry.1 = entry.1.max(targets);
            let planned = |name: &str, parts: &BTreeMap<String, (u64, u64)>| -> i64 {
                let total: u64 = parts
                    .values()
                    .map(|(mutations, targets)| if name == "g.mut" { *mutations } else { *targets })
                    .sum();
                i64::try_from(total).unwrap_or(i64::MAX)
            };
            let this =
                |name: &str| i64::try_from(if name == "g.mut" { mutations } else { targets }).unwrap_or(i64::MAX);
            // A call bigger than a budget is refused whole, before anything more is charged.
            for held in state.held.iter().filter(|held| held.dim.general) {
                let size = held.upfront.saturating_add(planned(&held.dim.name, &state.parts));
                if size > held.dim.limit {
                    return Err(BackroomError::BudgetCostExceedsLimit {
                        budget: held.dim.budget.clone(),
                        limit: u64::try_from(held.dim.limit).unwrap_or(0),
                        cost: u64::try_from(size).unwrap_or(u64::MAX),
                    });
                }
            }
            state
                .held
                .iter()
                .filter(|held| held.dim.general)
                .map(|held| (held.dim.clone(), this(&held.dim.name)))
                .filter(|(_, amount)| *amount > 0)
                .collect()
        };
        if charges.is_empty() {
            return Ok(());
        }
        let now = crate::clock::timestamp().as_second();
        let panel = meter.rt.id();
        let charges_ref = &charges;
        let result = outside(move || {
            Box::pin(async move {
                for (dim, amount) in charges_ref {
                    let (start, into) = window_of(now, dim.window);
                    charge(panel, dim, start, into, *amount).await?;
                }
                Ok(())
            })
        })
        .await;
        match result {
            Ok(()) => Ok(()),
            Err(Refusal::Over(over)) => {
                let spent = over.spent();
                let error = BackroomError::BudgetExceeded {
                    budget: spent.budget.clone(),
                    limit: u64::try_from(spent.limit).unwrap_or(0),
                    retry_after: spent.retry_after,
                };
                meter.state().spent.get_or_insert(spent);
                Err(error)
            }
            Err(Refusal::Error(error)) => Err(error),
        }
    })
}

/// Admits one guarded call of `ctx`'s actor at its seam. A write by a token first checks the
/// token's trip, on every panel: that is authorization, not a charge. Then the call is charged.
///
/// Admission is the one check: a call admitted before a trip commits is in flight and finishes,
/// its work's writes included; the next one admitted reads the trip. So a write inside work its
/// principal already paid for checks only the trips that work made itself (a nested throttle
/// spent, its `429` caught), and any other write reads the token as committed now
/// ([`fresh_token`]).
///
/// The reservation covers the call's work only when the call is a write its principal paid for
/// (or whose concurrent duplicate did): a read grants no cover.
///
/// # Errors
///
/// `401` for a token gone, expired, revoked or with an unreadable trip; `403` for one whose trip
/// is narrower than the context it acts with (a context held from before the trip); `422
/// budget_cost_exceeds_limit` before anything is charged when the call alone is bigger than a
/// budget; `429 budget_exceeded` when one is spent (nothing is charged, and a tripping budget
/// trips the token first); or the database's error.
pub(crate) fn admit<'a>(
    rt: &'a PanelRuntime,
    ctx: &'a AdminContext,
    ask: Ask<'a>,
) -> BoxFuture<'a, BackroomResult<Reservation>> {
    Box::pin(admit_unboxed(rt, ctx, ask))
}

/// [`admit`]'s work.
async fn admit_unboxed(rt: &PanelRuntime, ctx: &AdminContext, ask: Ask<'_>) -> BackroomResult<Reservation> {
    // A read-only actor's writes are refused for its mode (a trip couldn't narrow it further).
    if ctx.actor.is_read_only() {
        return Ok(Reservation::none());
    }
    let who = subject(rt, &ctx.actor);
    // Inside work this principal already paid for, only an action's own throttle is charged, and a
    // model's refusals; the work keeps the cover it runs under.
    let paid = who.as_ref().is_some_and(super::deny::paid_by);
    let token = ctx.actor.token_id.as_deref().filter(|_| ask.write);
    // A write by a token the work it runs inside already admitted checks the trips that work made;
    // any other is checked as committed now, and its own work admits it.
    let admitted = token.is_some_and(super::deny::admitted);
    if let Some(token) = token {
        #[cfg(feature = "testing")]
        crate::testing::admission_point().await;
        token_authority(rt, ctx, token, admitted).await?;
    }
    let scope = token.filter(|_| !admitted);
    let Some(who) = who else {
        return Ok(Reservation::admission(scope));
    };
    let mut dims = dims(rt, ctx, &who, &ask);
    if paid && !ask.by_model {
        dims.retain(|dim| !dim.general);
    }
    if let Some(dim) = dims.iter().find(|dim| dim.cost > dim.limit) {
        return Err(BackroomError::BudgetCostExceedsLimit {
            budget: dim.budget.clone(),
            limit: u64::try_from(dim.limit).unwrap_or(0),
            cost: u64::try_from(dim.cost).unwrap_or(u64::MAX),
        });
    }
    let (kind, id) = who.key();
    let claim = ask.key.filter(|_| !paid).map(|key| Claim {
        actor_kind: kind,
        actor_id: id.clone(),
        name: key_bucket(key),
    });
    if dims.iter().any(|dim| dim.cost > 0) {
        let now = crate::clock::timestamp().as_second();
        let panel = rt.id();
        let (claim_ref, dims_ref) = (claim.as_ref(), &dims);
        let result = outside(move || {
            Box::pin(async move {
                // A concurrent duplicate of a call already charged pays nothing: the first one's
                // charge stands, whatever became of it.
                if let Some(claim) = claim_ref
                    && !claim_key(panel, claim, now).await?
                {
                    return Ok(());
                }
                for dim in dims_ref.iter().filter(|dim| dim.cost > 0) {
                    let (start, into) = window_of(now, dim.window);
                    charge(panel, dim, start, into, dim.cost).await?;
                }
                Ok(())
            })
        })
        .await;
        match result {
            Ok(()) => {}
            Err(Refusal::Over(over)) => return Err(super::trip::refused(rt, ctx, &who, over.spent()).await),
            Err(Refusal::Error(error)) => return Err(error),
        }
    }
    if paid || !ask.write {
        return Ok(Reservation::admission(scope));
    }
    let held = dims.into_iter().map(|dim| Held { upfront: dim.cost, dim }).collect();
    let meter = Meter {
        rt: rt.clone(),
        ctx: ctx.clone(),
        who: who.clone(),
        state: Mutex::new(State {
            held,
            ..State::default()
        }),
    };
    let meter = Arc::new(meter);
    Ok(Reservation {
        cover: Some(Cover::new(who, Arc::clone(&meter), token)),
        meter: Some(meter),
    })
}

/// The trip check [`admit`] runs for a write by token `token`, without charging anything: inside
/// work that already `admitted` it, only the trips that work made; otherwise as committed now.
async fn token_authority(rt: &PanelRuntime, ctx: &AdminContext, token: &str, admitted: bool) -> BackroomResult<()> {
    if admitted {
        if super::deny::tripped_here(token).is_some_and(|mode| mode < ctx.actor.access_mode) {
            return Err(BackroomError::Forbidden(msg!("refusal.guardrail_tripped")));
        }
        return Ok(());
    }
    fresh_trip(rt.id(), token, ctx.actor.access_mode).await
}

/// The authority half of [`admit`] for a write, alone: a write that answers from a receipt and
/// charges nothing (a keyed create's replay) still answers only a token that may write now.
///
/// # Errors
///
/// As [`admit`]'s trip check: `401` for a token gone or inactive, `403` for a narrower trip.
pub(crate) async fn write_authority(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<()> {
    if ctx.actor.is_read_only() {
        return Ok(());
    }
    match ctx.actor.token_id.as_deref() {
        Some(token) => token_authority(rt, ctx, token, super::deny::admitted(token)).await,
        None => Ok(()),
    }
}

/// The token's trip as committed now (see [`fresh_token`]); `401` for a token gone or inactive,
/// `403` for a trip narrower than `mode`.
async fn fresh_trip(panel: &str, token: &str, mode: AccessMode) -> BackroomResult<()> {
    let Some(token) = fresh_token(panel, token).await? else {
        return Err(BackroomError::Unauthenticated);
    };
    if token.is_unreadable() || !token.is_active(crate::clock::timestamp()) {
        return Err(BackroomError::Unauthenticated);
    }
    match token.tripped {
        Some(tripped) if tripped.mode < mode => Err(BackroomError::Forbidden(msg!("refusal.guardrail_tripped"))),
        _ => Ok(()),
    }
}

/// Token `id` on `panel` as committed now, read in one statement beside the caller's transaction
/// ([`committed_token`]: no lock, so it never waits on a row the caller holds): a context resolved
/// before a trip (an app's retained context, a snapshot an open transaction still reads) never
/// sees an older token than the database holds. A token that connection can't see counts only
/// with proof it was minted in the caller's own open transaction: a locking read on the caller's
/// connection, which sees the latest commits and the transaction's own writes but no older
/// snapshot, still finds it. Otherwise it is gone (`None`): a token deleted since a snapshot was
/// taken never acts again.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn fresh_token(panel: &str, id: &str) -> BackroomResult<Option<TokenRecord>> {
    let committed = committed_token(panel, id).await.map_err(Refusal::into_error)?;
    match committed {
        Some(token) => Ok(Some(token)),
        // The read already was the caller's own latest view.
        None if own_view() => Ok(None),
        None => crate::security::tokens::find_uncommitted(panel, id).await,
    }
}

/// Whether [`committed_token`] reads on the caller's own connection: SQLite (one writer: nothing
/// commits beside the caller's open transaction) or a one-connection pool (no other connection).
fn own_view() -> bool {
    db::default_connection().is_ok_and(|connection| {
        connection.driver() == db::Driver::Sqlite || connection.configuration().max_connections < 2
    })
}

/// Token `id` on `panel` as committed now, in one statement with no transaction of its own (on
/// SQLite one would take the write lock and wait behind any write in flight), and without probing
/// for the caller's transaction (a probe begins one):
/// - on a pool with a connection to spare, on a connection beside the caller's, waited for at
///   most [`WAIT`] (then `503 busy`): it sees the latest commit, and the caller's transaction,
///   if any, holds no lock on the token that a trip from beside it would wait for;
/// - on a one-connection pool, a locking read on the caller's connection: the latest commit (and
///   the caller's own writes) rather than an older snapshot, failing closed where the database
///   refuses that read (PostgreSQL in `REPEATABLE READ`, for a row changed since the snapshot).
///   A trip there joins the caller's transaction, so its lock never blocks one;
/// - on SQLite, a plain read on the caller's connection: nothing commits beside an open
///   transaction, so its view is the latest one.
async fn committed_token(panel: &str, id: &str) -> Result<Option<TokenRecord>, Refusal> {
    let connection = db::default_connection().map_err(|error| Refusal::Error(BackroomError::from_laravel(error)))?;
    if connection.driver() == db::Driver::Sqlite {
        return crate::security::tokens::find_committed(&connection, panel, id)
            .await
            .map_err(refusal_of);
    }
    if connection.configuration().max_connections < 2 {
        return crate::security::tokens::find_uncommitted(panel, id)
            .await
            .map_err(Refusal::Error);
    }
    let beside = connection.outside_transaction();
    tokio::time::timeout(WAIT, crate::security::tokens::find_committed(&beside, panel, id))
        .await
        .map_err(|_| Refusal::Error(BackroomError::Busy))?
        .map_err(refusal_of)
}

/// The panel budgets that apply to `ctx`'s actor, with what each rolling window holds now.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn usage(rt: &PanelRuntime, ctx: &AdminContext) -> BackroomResult<Vec<super::BudgetUse>> {
    let Some(who) = subject(rt, &ctx.actor) else {
        return Ok(Vec::new());
    };
    let ask = Ask {
        mutations: 1,
        targets: 1,
        refusal: true,
        ..Ask::default()
    };
    let now = crate::clock::timestamp().as_second();
    let mut budgets = Vec::new();
    for dim in dims(rt, ctx, &who, &ask) {
        let (start, into) = window_of(now, dim.window);
        let count = |start: i64| {
            db::table(crate::runs::QUOTAS_TABLE)
                .filter(row_of(rt.id(), &dim, start))
                .use_write_connection()
                .value::<i64>("count")
        };
        let current = count(start).await?.unwrap_or(0).max(0);
        let previous = count(start - dim.window).await?.unwrap_or(0).max(0);
        budgets.push(super::BudgetUse {
            name: dim.budget.clone(),
            limit: u64::try_from(dim.limit).unwrap_or(0),
            used: u64::try_from(current.saturating_add(weighted(previous, dim.window, into))).unwrap_or(u64::MAX),
            window_seconds: u64::try_from(dim.window).unwrap_or(0),
        });
    }
    budgets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(budgets)
}

/// Charges a refusal (`403`) against `denied_burst`, with nothing else; a spent budget trips the
/// token. Failures are logged: the refusal already answered.
pub(crate) fn charge_refusal<'a>(rt: &'a PanelRuntime, ctx: &'a AdminContext) -> BoxFuture<'a, ()> {
    // Boxed by a plain function, so no boundary's stack frame holds its state.
    Box::pin(count_refusal(rt, ctx, false))
}

/// [`charge_refusal`] for a call a model made, which counts also inside work its principal already
/// paid for: that work is code, which decides itself what a refusal means, and a model that runs in
/// it may ask without end.
pub(crate) fn charge_model_refusal<'a>(rt: &'a PanelRuntime, ctx: &'a AdminContext) -> BoxFuture<'a, ()> {
    Box::pin(count_refusal(rt, ctx, true))
}

async fn count_refusal(rt: &PanelRuntime, ctx: &AdminContext, by_model: bool) {
    if rt.guardrails().is_none_or(|g| g.denied_burst.is_none()) {
        return;
    }
    let ask = Ask {
        refusal: true,
        by_model,
        ..Ask::default()
    };
    match admit(rt, ctx, ask).await {
        Ok(_) | Err(BackroomError::BudgetExceeded { .. }) => {}
        Err(error) => tracing::warn!(error = %error, "backroom: counting a refusal against the guardrails failed"),
    }
}

fn row_of(panel: &str, dim: &Dim, start: i64) -> db::Condition {
    col("panel").eq(panel.to_owned())
        & col("actor_kind").eq(dim.actor_kind)
        & col("actor_id").eq(dim.actor_id.clone())
        & col("name").eq(dim.name.clone())
        & col("window_start").eq(start)
}

/// One budget's charge of `cost` in the window starting at `start` (`into` seconds in): the
/// conditional increment that admits it, or [`Over`].
async fn charge(panel: &str, dim: &Dim, start: i64, into: i64, cost: i64) -> laravel::Result<()> {
    let previous: Option<i64> = db::table(crate::runs::QUOTAS_TABLE)
        .filter(row_of(panel, dim, start - dim.window))
        .value("count")
        .await?;
    let previous = previous.unwrap_or(0);
    // A negative count is no record of use: it is refused, never read as room.
    if previous < 0 {
        return Err(BackroomError::Internal(format!("guardrail counter `{}` is negative", dim.name)).into_laravel());
    }
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: dim.actor_kind,
            actor_id: dim.actor_id.clone(),
            name: dim.name.clone(),
            window_start: start,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    let weight = weighted(previous, dim.window, into);
    let room = dim.limit.checked_sub(weight).and_then(|left| left.checked_sub(cost));
    // `cost` is at least 1, so a matching row always changes and MySQL counts it.
    let admitted = match room {
        Some(room) if room >= 0 => {
            db::table(crate::runs::QUOTAS_TABLE)
                .filter(row_of(panel, dim, start) & col("count").ge(0_i64) & col("count").le(room))
                .update(values! { count: col("count") + cost })
                .await?
                > 0
        }
        _ => false,
    };
    if admitted {
        return Ok(());
    }
    let current: Option<i64> = db::table(crate::runs::QUOTAS_TABLE)
        .filter(row_of(panel, dim, start))
        .value("count")
        .await?;
    Err(laravel::Error::new(
        laravel::http::StatusCode::TOO_MANY_REQUESTS,
        Over {
            dim: dim.clone(),
            window_start: start,
            retry_after: retry_after(dim.limit, cost, previous, current.unwrap_or(0), dim.window, into),
        },
    ))
}

/// The `backroom_quotas` name of a keyed call's claim: its resource, action, key and request
/// body, each prefixed by its length so no two calls collide.
fn key_bucket(key: Key<'_>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in [key.slug, key.action, key.key, key.request_hash] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("g.key:{}", &hex::encode(hasher.finalize())[..16])
}

fn claim_row(panel: &str, claim: &Claim) -> db::Condition {
    col("panel").eq(panel.to_owned())
        & col("actor_kind").eq(claim.actor_kind)
        & col("actor_id").eq(claim.actor_id.clone())
        & col("name").eq(claim.name.clone())
        & col("window_start").eq(0_i64)
}

/// Claims `claim` for one charge: `false` when the same call was charged already. The row's
/// `count` holds when it was claimed, for the sweep.
async fn claim_key(panel: &str, claim: &Claim, now: i64) -> laravel::Result<bool> {
    crate::storage::ensure_row(
        crate::runs::QUOTAS_TABLE,
        values! {
            panel: panel.to_owned(),
            actor_kind: claim.actor_kind,
            actor_id: claim.actor_id.clone(),
            name: claim.name.clone(),
            window_start: 0_i64,
            count: 0_i64,
        },
        &crate::runs::QUOTA_KEY,
        "count",
    )
    .await?;
    Ok(db::table(crate::runs::QUOTAS_TABLE)
        .filter(claim_row(panel, claim) & col("count").eq(0_i64))
        .update(values! { count: now.max(1) })
        .await?
        > 0)
}

/// Why a charge didn't commit.
pub(super) enum Refusal {
    /// A budget is spent.
    Over(Box<Over>),
    /// The database's error.
    Error(BackroomError),
}

impl Refusal {
    fn into_error(self) -> BackroomError {
        match self {
            Self::Over(over) => BackroomError::Internal(over.to_string()),
            Self::Error(error) => error,
        }
    }
}

fn refusal_of(error: laravel::Error) -> Refusal {
    match error.downcast_ref::<Over>() {
        Some(over) => Refusal::Over(Box::new(over.clone())),
        None => Refusal::Error(BackroomError::from_laravel(error)),
    }
}

/// Runs `work`, a trip of token `token` on `panel` or its records, where they belong: [`outside`]
/// the caller's transaction, so they outlive its rollback; but inside it for a token minted in it
/// and not yet committed (see [`fresh_token`]), which no other connection can see (or update), and
/// which the caller's rollback takes away with its trip.
pub(super) async fn for_token<'a, T: Send + 'a>(
    panel: &str,
    token: Option<&str>,
    work: impl Fn() -> BoxFuture<'a, laravel::Result<T>> + Send + Sync,
) -> Result<T, Refusal> {
    if let Some(token) = token
        && uncommitted(panel, token).await?
    {
        return db::transaction(async |_: &mut db::Transaction<'_>| work().await)
            .await
            .map_err(refusal_of);
    }
    outside(work).await
}

/// Whether token `id` was minted in the caller's open transaction and isn't committed yet: no
/// connection beside the caller's sees it, and the caller's own latest view does.
async fn uncommitted(panel: &str, id: &str) -> Result<bool, Refusal> {
    if committed_token(panel, id).await?.is_some() {
        return Ok(false);
    }
    Ok(crate::security::tokens::find_uncommitted(panel, id)
        .await
        .map_err(Refusal::Error)?
        .is_some())
}

/// Whether [`outside`] would join the caller's transaction rather than leave it.
async fn joins_caller() -> Result<bool, Refusal> {
    let connection = db::default_connection().map_err(|error| Refusal::Error(BackroomError::from_laravel(error)))?;
    let sqlite = connection.driver() == db::Driver::Sqlite;
    let alone = connection.configuration().max_connections < 2;
    Ok((sqlite || alone)
        && crate::explore::quota::inside_transaction(&connection)
            .await
            .map_err(Refusal::Error)?)
}

/// Runs `work` in its own transaction, outside the caller's: on another connection from the pool
/// (waited for at most [`WAIT`], then `503 busy`), retried up to 3 times when the database is
/// busy. Where it can't leave the caller's transaction (SQLite has one writer; a one-connection
/// pool has no other connection), it joins it as a savepoint: the caller's rollback then takes
/// the charge (and any trip) back with its own work.
pub(super) async fn outside<'a, T: Send + 'a>(
    work: impl Fn() -> BoxFuture<'a, laravel::Result<T>> + Send + Sync,
) -> Result<T, Refusal> {
    let fail = refusal_of;
    let connection = db::default_connection().map_err(|error| Refusal::Error(BackroomError::from_laravel(error)))?;
    let sqlite = connection.driver() == db::Driver::Sqlite;
    if joins_caller().await? {
        return connection
            .transaction(async |_: &mut db::Transaction<'_>| work().await)
            .await
            .map_err(fail);
    }
    let deadline = (!sqlite).then(|| tokio::time::Instant::now() + WAIT);
    let connection = connection.outside_transaction();
    let mut left = 3;
    loop {
        left -= 1;
        let attempt = connection.transaction(async |_: &mut db::Transaction<'_>| work().await);
        let result = match deadline {
            Some(deadline) => match tokio::time::timeout_at(deadline, attempt).await {
                Ok(result) => result,
                Err(_) => return Err(Refusal::Error(BackroomError::Busy)),
            },
            None => attempt.await,
        }
        .map_err(fail);
        match result {
            Err(Refusal::Error(BackroomError::Busy)) if left > 0 => {}
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{retry_after, weighted, window_of};

    #[test]
    fn windows_and_weights() {
        assert_eq!(window_of(7_250, 3600), (7_200, 50));
        assert_eq!(weighted(100, 3600, 0), 100);
        assert_eq!(weighted(100, 3600, 1800), 50);
        assert_eq!(weighted(100, 3600, 3599), 0);
        assert_eq!(
            weighted(i64::MAX, 3600, 1),
            i64::try_from(i128::from(i64::MAX) * 3599 / 3600).unwrap()
        );
    }

    /// The first second at which a call fits, by brute force over the admission's own check.
    fn earliest(limit: i64, cost: i64, previous: i64, current: i64, length: i64, into: i64) -> i64 {
        for wait in 1..=2 * length {
            let at = into + wait;
            let fits = if at < length {
                current + weighted(previous, length, at) + cost <= limit
            } else if at < 2 * length {
                weighted(current, length, at - length) + cost <= limit
            } else {
                cost <= limit
            };
            if fits {
                return wait;
            }
        }
        2 * length
    }

    #[test]
    fn retry_waits_for_the_earliest_second_that_fits() {
        // 10 per hour, 10 in the previous window, nothing yet in this one, halfway in: the
        // previous window weighs 5 (floored), so 5 fit; the sixth fits once the weight floors to
        // 4, one second later.
        assert_eq!(retry_after(10, 6, 10, 0, 3600, 1800), 1);
        // The current window alone is full: wait for the next one, then for its weight to floor
        // to 9, one second into it.
        assert_eq!(retry_after(10, 1, 0, 10, 3600, 1800), 1800 + 1);
        // Never more than a window, never less than a second.
        assert!(retry_after(1, 1, i64::MAX, i64::MAX, 3600, 0) <= 3600);
        assert_eq!(retry_after(10, 1, 0, 0, 3600, 0), 1);
        // In both windows, the answer is the earliest second the admission's check passes
        // (capped at one window).
        for (limit, cost, previous, current, into) in [
            (10, 6, 10, 0, 1800),
            (10, 1, 10, 9, 100),
            (10, 3, 7, 5, 3000),
            (100, 1, 100, 0, 0),
            (5, 5, 5, 0, 1),
            (10, 1, 0, 10, 1800),
            (10, 4, 3, 10, 59),
            (60, 7, 13, 60, 3599),
        ] {
            let wait = retry_after(limit, cost, previous, current, 3600, into);
            let exact = earliest(limit, cost, previous, current, 3600, into).min(3600);
            assert_eq!(
                i64::try_from(wait).unwrap(),
                exact,
                "{limit} {cost} {previous} {current} {into}"
            );
        }
    }
}
