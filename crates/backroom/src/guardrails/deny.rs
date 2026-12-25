//! Where a call is counted: once, at its outermost boundary, and what an admitted call's work is
//! already paid for.
//!
//! A refusal (`403`) counts against `denied_burst` only where a request or an in-process call
//! ends: the Bearer mount once its reply is built, an MCP tool call, an `Acting` call. It is never
//! counted inside `audit::record` (which runs inside transactions and records the guardrails' own
//! refusals), for a `429`, or for a worker's own work. A boundary inside another one (an
//! `Acting` call from a request handler) leaves the counting to the outer one. A model's call is the
//! exception: it counts wherever it's made.
//!
//! A write its principal paid for runs its work under a cover naming who paid: a call that same
//! principal makes inside it (an action body writing through `Acting` or the kernel) isn't charged
//! the panel budgets again, though an action it calls still spends that action's own throttle, and
//! any other principal is charged as usual. A read (a read-only action) paid for nothing and covers
//! nothing. A run's worker and an approved request's execution run under their requester's cover
//! when the request was a write, since it paid when it was made. The cover also carries the call's
//! meter, which the locked write charges its planned rows to.
//!
//! Every write a token makes runs its work in an admission scope, whoever the token's actor is and
//! whether or not the panel has guardrails: the scope is the cover, without a payer or a meter for
//! a principal the guardrails don't count. It names the tokens admitted to the work (checked
//! against the database when their call was admitted, or reloaded as committed for a run or an
//! approved request) and holds the trips the work made. A write inside it by an admitted token
//! checks those trips, not the database, so the work never takes a second connection for it (a
//! trip committed elsewhere meanwhile finds the call in flight).

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use super::Subject;
use super::counter::{Meter, Reservation};
use crate::PanelRuntime;
use crate::context::{AccessMode, AdminContext, BackroomResult};

/// The extension that marks a reply as an authorization refusal (`403`), for the Bearer mount.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refused;

/// What the work inside an admitted write runs under.
#[derive(Clone)]
pub(super) struct Cover {
    /// The principal that paid, if the guardrails count one.
    paid_by: Option<Subject>,
    /// The call's meter: its locked write's planned rows are charged to it.
    pub(super) meter: Option<Arc<Meter>>,
    /// The tokens admitted to this work: this call's, and those of the work it runs inside.
    admitted: Vec<String>,
    /// The trips this work made, by token: the narrowest mode each was tripped to. Shared with the
    /// work it runs inside, whose admitted tokens it also checks.
    trips: Arc<Mutex<Vec<(String, AccessMode)>>>,
}

impl Cover {
    /// The cover of work `paid_by` paid for, metered by `meter`, that admits `token`.
    pub(super) fn new(paid_by: Subject, meter: Arc<Meter>, token: Option<&str>) -> Self {
        let mut cover = Self::inner(token);
        cover.paid_by = Some(paid_by);
        cover.meter = Some(meter);
        cover
    }

    /// The scope of a write by `token` that pays nothing: whatever the work it runs inside paid
    /// for and meters stays so.
    pub(super) fn admission(token: &str) -> Self {
        Self::inner(Some(token))
    }

    /// The cover this task runs under (or none), now admitting `token` too.
    fn inner(token: Option<&str>) -> Self {
        let mut cover = COVER.try_with(Clone::clone).unwrap_or_else(|_| Self {
            paid_by: None,
            meter: None,
            admitted: Vec::new(),
            trips: Arc::default(),
        });
        cover.admitted.extend(token.map(str::to_owned));
        cover
    }
}

tokio::task_local! {
    /// Set while a boundary runs: an inner one doesn't count.
    static BOUNDARY: ();
    /// Set while a charged call (or work already paid for) runs.
    static COVER: Cover;
}

/// Runs `work` as a boundary: the result, and whether it is a refusal this boundary counts (it is
/// the outermost one, and the result is a `403`).
pub(crate) async fn bounded<T>(work: impl Future<Output = BackroomResult<T>>) -> (BackroomResult<T>, bool) {
    if BOUNDARY.try_with(|()| ()).is_ok() {
        return (work.await, false);
    }
    let result = BOUNDARY.scope((), work).await;
    let refused = result.as_ref().is_err_and(crate::BackroomError::is_forbidden);
    (result, refused)
}

/// Runs `work` inside a boundary that counts on its own (the Bearer mount's request).
pub(crate) async fn scoped<F: Future>(work: F) -> F::Output {
    BOUNDARY.scope((), work).await
}

/// Runs `work` under `cover`.
pub(super) async fn covered<F: Future>(cover: Cover, work: F) -> F::Output {
    COVER.scope(cover, work).await
}

/// Runs `work`, a run's worker or an approved request's execution, as already paid for by
/// `ctx`'s principal when `paid` (the request was a write, charged when it was made): its panel
/// budgets aren't charged again inside it, its locked writes meter their plans as a direct call's
/// do, and the actions it
/// calls still spend their own throttles. A request that wasn't a write paid nothing, so its work
/// runs uncovered and is charged like any other.
///
/// A write's work also admits `ctx`'s token, whoever its actor is: `ctx` was reloaded as committed
/// for it, so a write inside it checks only the trips the work made.
pub(crate) async fn paid_scope<F: Future>(rt: &PanelRuntime, ctx: &AdminContext, paid: bool, work: F) -> F::Output {
    if !paid {
        return work.await;
    }
    let charge = Reservation::paid(rt, ctx);
    let output = charge.run(work).await;
    charge.finish().await;
    output
}

/// Whether `who` already paid for the work this task runs.
pub(super) fn paid_by(who: &Subject) -> bool {
    COVER
        .try_with(|cover| cover.paid_by.as_ref() == Some(who))
        .unwrap_or(false)
}

/// Whether the work this task runs admitted token `token`.
pub(super) fn admitted(token: &str) -> bool {
    COVER
        .try_with(|cover| cover.admitted.iter().any(|id| id == token))
        .unwrap_or(false)
}

/// The narrowest mode the work this task runs inside tripped token `token` to, if it did.
pub(super) fn tripped_here(token: &str) -> Option<AccessMode> {
    COVER
        .try_with(|cover| {
            let trips = cover.trips.lock().unwrap_or_else(PoisonError::into_inner);
            trips.iter().filter(|(id, _)| id == token).map(|(_, mode)| *mode).min()
        })
        .ok()
        .flatten()
}

/// Records that the work this task runs inside tripped token `token` to `mode`.
pub(super) fn note_trip(token: &str, mode: AccessMode) {
    let _ = COVER.try_with(|cover| {
        cover
            .trips
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((token.to_owned(), mode));
    });
}

/// The meter of the charged call this task runs inside, if any.
pub(super) fn meter() -> Option<Arc<Meter>> {
    COVER.try_with(|cover| cover.meter.clone()).ok().flatten()
}
