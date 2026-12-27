//! A scoped clock for seeders and tests (`features = ["testing"]`).
//!
//! ```ignore
//! backroom::testing::travel_to(laravel::now().checked_sub(6.days())?, async {
//!     bot.update(&article).set(Article::title, "Imported").send().await
//! })
//! .await?;
//! ```
//!
//! Inside the future, backroom's clock reads the moved time: audit rows, approvals and their
//! expiry, tokens and their expiry, and soft deletes are stamped with it, and token and approval
//! expiry are checked against it. The clock keeps ticking from the moved time. Calls nest.
//!
//! Limits: the override lives in a task-local, so work `tokio::spawn`ed from inside the future
//! reads the real time; and host models' own `created_at` / `updated_at` come from laravel's
//! clock, so seeders set those directly. Tests can also move laravel's clock with
//! `app.travel(..)`, which backroom reads too.

use std::future::Future;

use laravel::time::{SignedDuration, Span, Timestamp};

tokio::task_local! {
    static OFFSET: SignedDuration;
}

/// How far the current task's clock is moved, if it is.
pub(crate) fn offset() -> Option<SignedDuration> {
    OFFSET.try_with(|offset| *offset).ok()
}

tokio::task_local! {
    static TODAY_STEP: (SignedDuration, std::cell::Cell<SignedDuration>);
}

/// Runs `fut` with backroom's clock jumping `step` forward each time something reads today's date
/// on the panel's clock, so a test can show a request reads it once: started a little before
/// midnight, a second read would fall on the next day.
#[doc(hidden)]
pub async fn step_after_each_today<F: Future>(step: SignedDuration, fut: F) -> F::Output {
    TODAY_STEP
        .scope((step, std::cell::Cell::new(SignedDuration::ZERO)), fut)
        .await
}

/// How far today's reads have moved the clock so far (moving it once more for the next read).
pub(crate) fn today_step() -> SignedDuration {
    TODAY_STEP
        .try_with(|(step, moved)| {
            let now = moved.get();
            moved.set(now.saturating_add(*step));
            now
        })
        .unwrap_or(SignedDuration::ZERO)
}

tokio::task_local! {
    static UNRESOLVED_DAYS: ();
}

/// Runs `fut` with days relative to today left unresolved, as a kernel bug would leave them, so a
/// test can show the guard in front of each store read refuses them before the store is called.
#[doc(hidden)]
pub async fn leave_relative_days_unresolved<F: Future>(fut: F) -> F::Output {
    UNRESOLVED_DAYS.scope((), fut).await
}

/// Whether [`leave_relative_days_unresolved`] is in force.
pub(crate) fn relative_days_unresolved() -> bool {
    UNRESOLVED_DAYS.try_with(|()| ()).is_ok()
}

/// Runs `fut` with backroom's clock moved to `at` (it keeps ticking from there).
pub async fn travel_to<F: Future>(at: impl Into<Timestamp>, fut: F) -> F::Output {
    let offset = at.into().duration_since(laravel::now().timestamp());
    OFFSET.scope(offset, fut).await
}

/// Runs `fut` with backroom's clock moved by `span` from where it is now (negative spans go back).
///
/// # Panics
///
/// Panics when `span` has calendar units (months, years) that can't be measured from now, or
/// moves the clock out of range.
pub async fn travel<F: Future>(span: Span, fut: F) -> F::Output {
    let at = crate::clock::now()
        .checked_add(span)
        .expect("backroom::testing::travel: the span moves the clock out of range");
    travel_to(at.timestamp(), fut).await
}

/// Whether the action targets `ctx` carries are loaded under a row lock (`None` when it carries
/// none): direct actions lock theirs.
#[must_use]
pub fn targets_lock(ctx: &crate::AdminContext) -> Option<bool> {
    ctx.action_targets().map(|checked| checked.lock)
}

/// `ctx` in `locale` (the resolved language), for testing code that depends on it.
#[must_use]
pub fn localized(ctx: crate::AdminContext, locale: &str) -> crate::AdminContext {
    ctx.with_locale(locale)
}

/// `ctx` reading records in `mode`, for testing code that must not follow the trash mode it was
/// handed.
#[must_use]
pub fn trashed(ctx: &crate::AdminContext, mode: crate::Trashed) -> crate::AdminContext {
    ctx.with_trashed(mode)
}

/// `ctx` running as its actor viewed as by `impersonator`, changes allowed, for testing the
/// gates code reaches with a context it was handed.
#[must_use]
pub fn impersonated(ctx: crate::AdminContext, impersonator: crate::Actor) -> crate::AdminContext {
    let target = ctx.actor.clone();
    let live = crate::impersonation::Impersonating {
        impersonator,
        id: laravel::str::uuid7().to_string(),
        writes: true,
        expires_at: crate::clock::timestamp(),
        source_panel: None,
    };
    ctx.impersonate(target, live)
}

/// `ctx` carrying the checked targets `ids` of resource `slug`, as an action's body gets them,
/// loading under a row lock when `lock` is set.
///
/// # Errors
///
/// The resource lookup's, the scope's, and the store's errors.
pub async fn with_checked_targets(
    rt: &crate::PanelRuntime,
    ctx: &crate::AdminContext,
    slug: &str,
    ids: &[String],
    lock: bool,
) -> crate::BackroomResult<crate::AdminContext> {
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    crate::approvals::checked_context(res, ctx, ids, None, lock, None).await
}

/// The changes a dry run shows for writing `after` over `before`, a row of resource `slug`, as
/// `ctx`'s actor would read them: both sides projected as a read projects them (link keys of
/// another tenant hidden, stored file keys described), then compared. Lets a test put a stored
/// file key on the written side, which no request can send.
///
/// # Errors
///
/// The resource lookup's, the tenancy check's and the file ledger's errors.
pub async fn dry_run_changes(
    rt: &crate::PanelRuntime,
    ctx: &crate::AdminContext,
    slug: &str,
    before: serde_json::Value,
    after: serde_json::Value,
) -> crate::BackroomResult<Vec<serde_json::Value>> {
    use crate::security::dry_run::{Origins, RowSides, column_changes, shown_rows};
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    let after = after.as_object().cloned().unwrap_or_default();
    let (befores, afters) = shown_rows(rt, ctx, res, (&[&before], &[&after]), true).await?;
    let origins = Origins::default();
    let sides = RowSides {
        before: Some(&before),
        shown_before: befores.first(),
        write_data: &after,
        shown_after: afters.first().unwrap_or(&after),
        submitted: &after,
        origins: &origins,
        blind: false,
    };
    Ok(column_changes(res, &ctx.actor, &sides).0)
}

/// One run reconciler pass (`backroom::runs::reconcile`) that calls `between` after reading its
/// candidates and before updating any: lets a test race the pass against a worker.
///
/// # Errors
///
/// The database's error.
pub async fn reconcile_with(between: impl AsyncFnOnce()) -> crate::BackroomResult<crate::runs::Reconciled> {
    crate::runs::reconcile_with(between).await
}

/// Runs `fut`, calling `hook` once, at the first point where a request is about to claim its
/// idempotency key in the key ledger (after its replay lookup and target selection, before the
/// claim's transaction opens): lets a test race two requests deterministically.
pub async fn before_claim<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    BEFORE_CLAIM.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

type ClaimHook = Box<dyn FnOnce() -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

tokio::task_local! {
    static BEFORE_CLAIM: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point where a request is about to claim its key: runs the `before_claim` hook, once.
pub(crate) async fn claim_point() {
    let hook = BEFORE_CLAIM
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

/// Runs `fut`, calling `hook` once, when a clear of a token's trip has read the token and is about
/// to reset it: lets a test clear and trip the token again in between.
#[doc(hidden)]
pub async fn before_trip_clear<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    BEFORE_TRIP_CLEAR.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

tokio::task_local! {
    static BEFORE_TRIP_CLEAR: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point where a clear is about to reset the trip it read: runs the `before_trip_clear` hook,
/// once.
pub(crate) async fn trip_clear_point() {
    let hook = BEFORE_TRIP_CLEAR
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

/// Runs `fut`, calling `hook` once, when a write by a token is about to be admitted (before its
/// trip is read): lets a test trip the token in between.
#[doc(hidden)]
pub async fn before_admission<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    BEFORE_ADMISSION.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

tokio::task_local! {
    static BEFORE_ADMISSION: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point where a write by a token is about to be admitted: runs the `before_admission` hook,
/// once.
pub(crate) async fn admission_point() {
    let hook = BEFORE_ADMISSION
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

/// Runs `fut`, calling `hook` once, at the first point where a keyed direct action has read its
/// targets inside its transaction and is about to claim its key there, or where an approval of
/// an action that skips what it can't run has read its targets again under their locks: lets a
/// test hold two requests on their own connections until both have read (a SQLite claim race),
/// or write a target while the approval holds it.
pub async fn after_target_read<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    AFTER_TARGET_READ.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

tokio::task_local! {
    static AFTER_TARGET_READ: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point where a keyed direct action, or an approval re-checking its targets, has read them:
/// runs the `after_target_read` hook, once.
pub(crate) async fn target_read_point() {
    let hook = AFTER_TARGET_READ
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

/// Runs `fut`, calling `hook` once inside an action's transaction, at the first point where a
/// transition-bound action is about to move its targets: after they were locked and checked,
/// before the conditional update (and before a savepoint around it opens). A write the hook makes
/// on the same connection stands, so it gives a deterministic lost race on every database.
pub async fn before_transition_guard<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    BEFORE_TRANSITION_GUARD
        .scope(std::sync::Mutex::new(Some(hook)), fut)
        .await
}

tokio::task_local! {
    static BEFORE_TRANSITION_GUARD: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point where a transition-bound action is about to move its targets: runs the
/// `before_transition_guard` hook, once.
pub(crate) async fn transition_guard_point() {
    let hook = BEFORE_TRANSITION_GUARD
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

tokio::task_local! {
    static AFTER_MOVE: std::sync::Mutex<Option<ClaimHook>>;
}

/// Simulate the loss of a moved row before the kernel loads it.
#[doc(hidden)]
pub async fn after_transition_move<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    AFTER_MOVE.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

pub(crate) async fn after_move_point() {
    let hook = AFTER_MOVE
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

tokio::task_local! {
    static CHUNK_FAULT: (bool, std::sync::atomic::AtomicBool);
}

/// Force one transient failure before chunk work, or an unknown outcome at commit.
#[doc(hidden)]
pub async fn with_chunk_fault<F: Future>(committing: bool, fut: F) -> F::Output {
    CHUNK_FAULT
        .scope((committing, std::sync::atomic::AtomicBool::new(true)), fut)
        .await
}

pub(crate) fn chunk_fault(committing: bool) -> crate::BackroomResult<()> {
    if CHUNK_FAULT
        .try_with(|(at, armed)| *at == committing && armed.swap(false, std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false)
    {
        return Err(crate::BackroomError::Busy);
    }
    Ok(())
}

/// Exercise the savepoint on a connection that cannot host mutating actions.
#[doc(hidden)]
pub async fn transition_savepoint(
    connection: &'static str,
    count: usize,
    work: impl Future<Output = crate::BackroomResult<Vec<String>>>,
) -> crate::BackroomResult<bool> {
    crate::transitions::all_or_none(Some(Some(connection)), count, work).await
}

tokio::task_local! {
    static STORE_UPDATE: (bool, crate::Row);
}

/// Send an update down the chosen store path and add columns after the field and hook checks.
/// This simulates a writer that failed to apply the earlier gates.
#[doc(hidden)]
pub async fn with_store_update<F: Future>(non_atomic: bool, extra: crate::Row, fut: F) -> F::Output {
    STORE_UPDATE.scope((non_atomic, extra), fut).await
}

pub(crate) fn force_non_atomic_update() -> bool {
    STORE_UPDATE.try_with(|(non_atomic, _)| *non_atomic).unwrap_or(false)
}

pub(crate) fn inject_store_update(mut data: crate::Row, non_atomic: bool) -> crate::Row {
    let _ = STORE_UPDATE.try_with(|(expected, extra)| {
        assert_eq!(*expected, non_atomic, "update took the wrong store path");
        data.extend(extra.clone());
    });
    data
}

/// Runs `fut`, calling `hook` once inside a keyed token mint's transaction, after its writes and
/// just before it commits: lets a test register after-commit work that fails (a fault at the
/// transaction boundary).
pub async fn before_commit<F, H, Fut>(hook: H, fut: F) -> F::Output
where
    F: Future,
    H: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let hook: ClaimHook = Box::new(move || Box::pin(hook()));
    BEFORE_COMMIT.scope(std::sync::Mutex::new(Some(hook)), fut).await
}

tokio::task_local! {
    static BEFORE_COMMIT: std::sync::Mutex<Option<ClaimHook>>;
}

/// The point just before a keyed mint commits: runs the `before_commit` hook, once.
pub(crate) async fn commit_point() {
    let hook = BEFORE_COMMIT
        .try_with(|hook| hook.lock().ok().and_then(|mut hook| hook.take()))
        .ok()
        .flatten();
    if let Some(hook) = hook {
        hook().await;
    }
}

// --- Forced relation races ----------------------------------------------------------------------

/// A race [`relation_race`] forces on a relation write (`relations::change::apply`), as an outside writer
/// could cause it between the re-plan under the locks and the pivot write.
pub enum Race {
    /// The re-plan reads stale links: every requested `add` key reads as unlinked and every `remove`
    /// key as linked, so the insert of a linked key hits the unique index and the delete of an
    /// unlinked key comes up short (a relation race: the root runs again).
    StalePlan,
    /// Runs the work inside the write's transaction just before the re-plan (a target trashed or
    /// moved out of scope).
    BeforePlan(RaceWork),
    /// Reports a relation race after the write, its hooks and its audit rows (the whole root runs
    /// again).
    AfterAudit,
}

/// Work [`Race::BeforePlan`] runs.
pub type RaceWork = std::sync::Arc<dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

struct Forced {
    race: Race,
    left: u32,
}

tokio::task_local! {
    static RACE: std::sync::Mutex<Forced>;
}

/// Runs `fut`, forcing `race` on its next `times` relation writes (each root attempt that reaches
/// `relations::change::apply` takes one).
pub async fn relation_race<F: Future>(race: Race, times: u32, fut: F) -> F::Output {
    RACE.scope(std::sync::Mutex::new(Forced { race, left: times }), fut)
        .await
}

/// What a forced race does at one relation write.
pub(crate) enum Forcing {
    StalePlan,
    BeforePlan(std::pin::Pin<Box<dyn Future<Output = ()> + Send>>),
    AfterAudit,
}

/// The race forced on this relation write, if any (one of the remaining `times`).
pub(crate) fn forced_race() -> Option<Forcing> {
    RACE.try_with(|forced| {
        let mut forced = forced.lock().ok()?;
        if forced.left == 0 {
            return None;
        }
        forced.left -= 1;
        Some(match &forced.race {
            Race::StalePlan => Forcing::StalePlan,
            Race::BeforePlan(work) => Forcing::BeforePlan(work()),
            Race::AfterAudit => Forcing::AfterAudit,
        })
    })
    .ok()
    .flatten()
}

// --- Relation approvals -------------------------------------------------------------------------

tokio::task_local! {
    static RULES_OFF: ();
}

/// Runs `fut` as if no many field had an approval rule (a policy that dropped its rule since a
/// request was made): relation built-ins and field deltas are admitted at once.
pub async fn relation_rules_off<F: Future>(fut: F) -> F::Output {
    RULES_OFF.scope((), fut).await
}

/// Whether [`relation_rules_off`] is in force.
pub(crate) fn rules_off() -> bool {
    RULES_OFF.try_with(|()| ()).is_ok()
}

tokio::task_local! {
    static BEFORE_EXECUTION: std::sync::Mutex<Option<RaceWork>>;
}

/// Runs `fut`, running `work` once inside the next approved relation request's claim transaction,
/// before its target checks (a target trashed, deleted or moved after the approver looked at it).
/// It runs after the decider and requester were checked again under the lock
/// ([`RelationPoint::DecisionLocked`] runs before those checks).
pub async fn before_relation_execution<F: Future>(work: RaceWork, fut: F) -> F::Output {
    BEFORE_EXECUTION.scope(std::sync::Mutex::new(Some(work)), fut).await
}

/// The work [`before_relation_execution`] set, taken once.
pub(crate) async fn relation_execution_point() {
    let work = BEFORE_EXECUTION
        .try_with(|work| work.lock().ok().and_then(|mut work| work.take()))
        .ok()
        .flatten();
    if let Some(work) = work {
        work().await;
    }
}

// --- Barriers at a relation write's points -----------------------------------------------------------

/// A point of a relation write where [`at_relation_point`] runs its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationPoint {
    /// `@attach` / `@detach` in `Mode::Run`: after the replay lookup, before the parent is read and
    /// the change planned.
    BeforePlan,
    /// An immediate `@attach` / `@detach`: after its preflight, just before its root transaction
    /// opens.
    BeforeRoot,
    /// Inside a relation root (an immediate `@attach` / `@detach`, or an update with field deltas):
    /// just after the parent lock is taken, before the parent is read under it.
    AfterParentLock,
    /// A relation approval's `approve` or `reject`: inside each attempt of its transaction, just
    /// after the approval row is written (the lock), before the decider and the requester are
    /// checked again.
    DecisionLocked,
    /// An approved relation request: inside the claim transaction, after its one plan was
    /// classified under the locks, just before that plan is written.
    BeforeApprovalWrite,
    /// `@attach` / `@detach` in `Mode::Run`, in `RequestChecks`: just
    /// after the replay lookup found nothing, before the pivot readiness check and a gated request's
    /// parent selection.
    AfterReplay,
}

tokio::task_local! {
    static AT_POINT: std::sync::Mutex<std::collections::VecDeque<(RelationPoint, RaceWork)>>;
}

/// Runs `fut`, running `work` once when a relation write in it first reaches `point` (another
/// request winning a race, or an access rule changing while the request waits for its lock).
pub async fn at_relation_point<F: Future>(point: RelationPoint, work: RaceWork, fut: F) -> F::Output {
    at_relation_points(vec![(point, work)], fut).await
}

/// Runs `fut`, running each work of `points` once, in order: the first when `fut` first reaches its
/// point, each next one when `fut` then reaches its own (an outside writer whose commit a later
/// attempt sees: the same work at a write's point, then at the next attempt's start).
pub async fn at_relation_points<F: Future>(points: Vec<(RelationPoint, RaceWork)>, fut: F) -> F::Output {
    AT_POINT.scope(std::sync::Mutex::new(points.into()), fut).await
}

/// The point `point` of a relation write: runs the next [`at_relation_points`] work when it was set
/// for `point`, once.
pub(crate) async fn relation_point(point: RelationPoint) {
    let work = AT_POINT
        .try_with(|slot| {
            let mut slot = slot.lock().ok()?;
            match slot.front() {
                Some((at, _)) if *at == point => slot.pop_front().map(|(_, work)| work),
                _ => None,
            }
        })
        .ok()
        .flatten();
    if let Some(work) = work {
        work().await;
    }
}

// --- The order of a relation root's steps --------------------------------------------------------------

/// A step of a relation root (an immediate `@attach` / `@detach`, or an update with field deltas)
/// that [`relation_steps`] records, in the order it happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelationStep {
    /// The parent lock, as the statement the dialect takes it with: `BEGIN IMMEDIATE` on SQLite,
    /// whose transaction has held the write lock since it began, or
    /// `SELECT <key> FROM <S> WHERE <key> = :id FOR UPDATE` on PostgreSQL, MySQL and MariaDB.
    ParentLock(String),
    /// The parent read inside the root, under the actor's scope, with a row lock.
    ParentRead,
    /// A reorder's lock of its partition's rows, with the keys it locks in the order it asks
    /// for them (the database's key order).
    PartitionLock(Vec<String>),
    /// A note the test adds from its own code (its policy, evaluated) with [`note_relation_step`].
    Note(String),
}

struct Steps {
    driver: laravel::db::Driver,
    log: std::sync::Mutex<Vec<RelationStep>>,
}

tokio::task_local! {
    static STEPS: std::sync::Arc<Steps>;
}

/// Runs `fut` recording its relation roots' steps, with each parent lock taken as `driver` takes it
/// (the statement it issues is `driver`'s; on another database it runs as that database runs it:
/// on SQLite, a `SELECT … FOR UPDATE` is a plain read). Returns `fut`'s output and the steps.
pub async fn relation_steps<F: Future>(driver: laravel::db::Driver, fut: F) -> (F::Output, Vec<RelationStep>) {
    let steps = std::sync::Arc::new(Steps {
        driver,
        log: std::sync::Mutex::new(Vec::new()),
    });
    let output = STEPS.scope(std::sync::Arc::clone(&steps), fut).await;
    let log = steps.log.lock().map(|log| log.clone()).unwrap_or_default();
    (output, log)
}

/// Adds `note` to the steps [`relation_steps`] records (nothing outside it).
pub fn note_relation_step(note: impl Into<String>) {
    relation_step(RelationStep::Note(note.into()));
}

/// The dialect [`relation_steps`] takes the parent lock as, if it is in force.
pub(crate) fn relation_driver() -> Option<laravel::db::Driver> {
    STEPS.try_with(|steps| steps.driver).ok()
}

/// Records `step` when [`relation_steps`] is in force.
pub(crate) fn relation_step(step: RelationStep) {
    let _ = STEPS.try_with(|steps| {
        if let Ok(mut log) = steps.log.lock() {
            log.push(step);
        }
    });
}

// --- The points and steps of a locked write ------------------------------------------

/// A point of a create or update on an atomic store's locked pipeline, where
/// [`at_write_point`] runs its work, in every attempt that reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritePoint {
    /// Inside the attempt's root transaction, before the row lock.
    BeforeLock,
    /// Just after the row lock, before any policy is evaluated.
    AfterLock,
    /// Just after the locked read of an update's `before` (on create, which reads no
    /// row, after its checks).
    AfterRead,
    /// Between an inline set's candidate keys and its locking read.
    InlineCandidates,
    /// Just after a reorder locked its partition's rows, before it reads their positions.
    PartitionLocked,
    /// After every parent mutation (the store write, the relation deltas, the after-hook),
    /// before the final re-read.
    AfterMutations,
    /// After the audit rows, just before the commit.
    BeforeCommit,
}

/// Work [`at_write_point`] runs. Its error ends the attempt with that error, as if the stage had
/// failed (`BackroomError::Busy` makes the pipeline retry, as a busy database would).
pub type WriteWork =
    std::sync::Arc<dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = crate::BackroomResult<()>> + Send>> + Send + Sync>;

tokio::task_local! {
    static AT_WRITE_POINT: std::sync::Mutex<std::collections::VecDeque<(WritePoint, WriteWork)>>;
}

/// Runs `fut`, running `work` once when a locked write in it first reaches `point`.
pub async fn at_write_point<F: Future>(point: WritePoint, work: WriteWork, fut: F) -> F::Output {
    at_write_points(vec![(point, work)], fut).await
}

/// Runs `fut`, running each work of `points` once, in order: the first when `fut` first reaches its
/// point, each next one when `fut` then reaches its own (the same point again is a later attempt's).
pub async fn at_write_points<F: Future>(points: Vec<(WritePoint, WriteWork)>, fut: F) -> F::Output {
    AT_WRITE_POINT.scope(std::sync::Mutex::new(points.into()), fut).await
}

/// The point `point` of a locked write: runs the next [`at_write_points`] work when it was set for
/// `point`, once, and returns its result.
pub(crate) async fn write_point(point: WritePoint) -> crate::BackroomResult<()> {
    let work = AT_WRITE_POINT
        .try_with(|slot| {
            let mut slot = slot.lock().ok()?;
            match slot.front() {
                Some((at, _)) if *at == point => slot.pop_front().map(|(_, work)| work),
                _ => None,
            }
        })
        .ok()
        .flatten();
    match work {
        Some(work) => work().await,
        None => Ok(()),
    }
}

/// A step of a create or update that [`write_steps`] records, in the order it happens.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteStep {
    /// A locked attempt's root transaction began.
    Attempt,
    /// `AtomicStore::lock_row`.
    Lock,
    /// A policy evaluation (`enforce::authorize`) for this operation, wherever it runs.
    Authorize(crate::Op),
    /// `WriteGates::of`: the actor's write schemas.
    Gates,
    /// A belongs-to target lookup, by field.
    Lookup(String),
    /// A many field's change plan (`plan_change`), by field.
    Plan(String),
    /// `AtomicStore::read_locked`.
    ReadLocked,
    /// The caller's guard.
    Guard,
    /// The server values (`set_on_create` / `set_on_save`, defaults, slugs) were computed.
    ServerValues,
    /// The effective row was built from this source: the locked `before` (`null` on create).
    Effective(serde_json::Value),
    /// An unchecked store write (`create_unchecked` / `update_unchecked`).
    Unchecked,
    /// `ModelStore`'s own post-write scope check.
    AssertInScope,
    /// `Written::reply`.
    Reply,
    /// `relations::enrich_written`.
    EnrichWritten,
    /// Fields cleared by `clear_when_hidden`.
    Cleared(Vec<String>),
}

tokio::task_local! {
    static WRITE_STEPS: std::sync::Arc<std::sync::Mutex<Vec<WriteStep>>>;
}

/// Runs `fut` recording its writes' steps. Returns `fut`'s output and the steps.
pub async fn write_steps<F: Future>(fut: F) -> (F::Output, Vec<WriteStep>) {
    let steps = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let output = WRITE_STEPS.scope(std::sync::Arc::clone(&steps), fut).await;
    let log = steps.lock().map(|log| log.clone()).unwrap_or_default();
    (output, log)
}

/// Records `step` when [`write_steps`] is in force.
pub(crate) fn write_step(step: WriteStep) {
    let _ = WRITE_STEPS.try_with(|steps| {
        if let Ok(mut log) = steps.lock() {
            log.push(step);
        }
    });
}

/// The caller's guard of a locked write, as the internal entries take it.
pub type Guard = dyn for<'a> Fn(
        &'a crate::AdminContext,
        Option<&'a serde_json::Value>,
    ) -> futures::future::BoxFuture<'a, crate::BackroomResult<()>>
    + Send
    + Sync;

/// The kernel's internal guarded create (`enforce::create_with_guard`), for tests: no route
/// supplies a guard.
///
/// # Errors
///
/// As `enforce::create`, or the guard's error.
pub async fn create_with_guard(
    rt: &crate::PanelRuntime,
    ctx: &crate::AdminContext,
    slug: &str,
    data: crate::Row,
    guard: &Guard,
) -> crate::BackroomResult<crate::security::enforce::Written> {
    crate::security::enforce::create_with_guard(rt, ctx, slug, data, Some(guard)).await
}

/// The kernel's internal guarded update (`enforce::update_with_guard`), for tests.
///
/// # Errors
///
/// As `enforce::update`, or the guard's error.
pub async fn update_with_guard(
    rt: &crate::PanelRuntime,
    ctx: &crate::AdminContext,
    slug: &str,
    id: &str,
    data: crate::Row,
    expected: Option<&str>,
    guard: &Guard,
) -> crate::BackroomResult<crate::security::enforce::Written> {
    crate::security::enforce::update_with_guard(rt, ctx, slug, id, data, expected, Some(guard)).await
}

// --- The points of an upload and a sweep -------------------------------------------------------------------

/// A point of `files::ingest` or `files::sweep` where [`at_file_point`] runs its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePoint {
    /// Just after the ledger row was reserved (`writing`, committed), before any byte is written.
    AfterReserve,
    /// Inside the storage write, before its first chunk reaches the disk (a slow or hung backend).
    DuringWrite,
    /// After the bytes were written, before publication.
    AfterBytes,
    /// Just before publication's transaction.
    BeforePublish,
    /// In the sweeper, just after it claimed a row, before it deletes the object.
    AfterClaim,
    /// In `files::locate`'s callers, after the lookup, before the object is opened.
    AfterLocate,
}

/// The file points a test set, shared so they survive a hop into another task.
type FilePoints = std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<(FilePoint, RaceWork)>>>;

tokio::task_local! {
    static AT_FILE_POINT: FilePoints;
}

/// A request's file points and upload probe, carried into a task that drops task-locals (rmcp
/// runs each MCP call in a spawned task).
#[derive(Clone, Default)]
pub(crate) struct FileScopes {
    points: Option<FilePoints>,
    probe: Option<std::sync::Arc<UploadProbe>>,
}

/// The current task's [`FileScopes`].
pub(crate) fn capture_file_scopes() -> FileScopes {
    FileScopes {
        points: AT_FILE_POINT.try_with(std::sync::Arc::clone).ok(),
        probe: PROBE.try_with(std::sync::Arc::clone).ok(),
    }
}

/// Runs `fut` inside `scopes`.
pub(crate) async fn with_file_scopes<F: Future>(scopes: FileScopes, fut: F) -> F::Output {
    match (scopes.points, scopes.probe) {
        (Some(points), Some(probe)) => AT_FILE_POINT.scope(points, PROBE.scope(probe, fut)).await,
        (Some(points), None) => AT_FILE_POINT.scope(points, fut).await,
        (None, Some(probe)) => PROBE.scope(probe, fut).await,
        (None, None) => fut.await,
    }
}

/// Runs `fut`, running `work` once when an upload, sweep or serve in it first reaches `point`.
pub async fn at_file_point<F: Future>(point: FilePoint, work: RaceWork, fut: F) -> F::Output {
    at_file_points(vec![(point, work)], fut).await
}

/// Runs `fut`, running each work of `points` once, in order, each when `fut` reaches its point.
pub async fn at_file_points<F: Future>(points: Vec<(FilePoint, RaceWork)>, fut: F) -> F::Output {
    AT_FILE_POINT
        .scope(std::sync::Arc::new(std::sync::Mutex::new(points.into())), fut)
        .await
}

/// The work set for `point`, taken once (run it where the point is).
pub(crate) fn file_point_work(point: FilePoint) -> Option<RaceWork> {
    AT_FILE_POINT
        .try_with(|slot| {
            let mut slot = slot.lock().ok()?;
            match slot.front() {
                Some((at, _)) if *at == point => slot.pop_front().map(|(_, work)| work),
                _ => None,
            }
        })
        .ok()
        .flatten()
}

/// What [`upload_probe`] observes of the uploads inside it.
#[derive(Debug, Default)]
pub struct UploadProbe {
    temp_files: std::sync::atomic::AtomicU64,
    temp_bytes: std::sync::atomic::AtomicU64,
    busy: std::sync::atomic::AtomicU32,
    timeout: std::sync::Mutex<Option<std::time::Duration>>,
}

impl UploadProbe {
    /// How many temporary files `files::ingest` created.
    pub fn temp_files(&self) -> u64 {
        self.temp_files.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The most bytes one temporary file received.
    pub fn temp_bytes(&self) -> u64 {
        self.temp_bytes.load(std::sync::atomic::Ordering::SeqCst)
    }
}

tokio::task_local! {
    static PROBE: std::sync::Arc<UploadProbe>;
}

/// Runs `fut`, counting the temporary files its uploads create; the first `busy` hourly-quota
/// admissions fail as a busy database would; and, with `timeout`, the storage write bound is
/// `timeout` instead of `uploads.timeout` (the ledger's deadline too).
pub async fn upload_probe<F: Future>(
    busy: u32,
    timeout: Option<std::time::Duration>,
    fut: F,
) -> (F::Output, std::sync::Arc<UploadProbe>) {
    let probe = std::sync::Arc::new(UploadProbe {
        busy: std::sync::atomic::AtomicU32::new(busy),
        timeout: std::sync::Mutex::new(timeout),
        ..UploadProbe::default()
    });
    let output = PROBE.scope(std::sync::Arc::clone(&probe), fut).await;
    (output, probe)
}

/// Notes a temporary file's creation.
pub(crate) fn note_temp_file() {
    let _ = PROBE.try_with(|probe| probe.temp_files.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
}

/// Notes a temporary file's final size.
pub(crate) fn note_temp_bytes(bytes: u64) {
    let _ = PROBE.try_with(|probe| probe.temp_bytes.fetch_max(bytes, std::sync::atomic::Ordering::SeqCst));
}

/// Whether this quota admission should fail as busy (counting one down).
pub(crate) fn forced_busy() -> bool {
    PROBE
        .try_with(|probe| {
            probe
                .busy
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |left| left.checked_sub(1),
                )
                .is_ok()
        })
        .unwrap_or(false)
}

/// The storage write bound [`upload_probe`] set, if any.
pub(crate) fn write_timeout() -> Option<std::time::Duration> {
    PROBE
        .try_with(|probe| probe.timeout.lock().ok().and_then(|timeout| *timeout))
        .ok()
        .flatten()
}

// --- A failing approval expiry ---------------------------------------------------------

thread_local! {
    static EXPIRY_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes `approvals::expire_overdue` fail on this thread (each test runs on its own
/// current-thread runtime) until called with `false`.
pub fn fail_expiry(fails: bool) {
    EXPIRY_FAILS.with(|cell| cell.set(fails));
}

/// Whether [`fail_expiry`] is on for this thread.
pub(crate) fn expiry_fails() -> bool {
    EXPIRY_FAILS.with(std::cell::Cell::get)
}

thread_local! {
    static AFTER_BODY_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes an immediate action fail right after its body succeeded (before its audit row and
/// COMMIT), on this thread, until called with `false`: an outcome laravel can't confirm.
pub fn fail_after_body(fails: bool) {
    AFTER_BODY_FAILS.with(|cell| cell.set(fails));
}

/// Whether [`fail_after_body`] is on for this thread.
pub(crate) fn after_body_fails() -> bool {
    AFTER_BODY_FAILS.with(std::cell::Cell::get)
}

// --- Withdrawing a page (the section guard's test) --------------------------------------

thread_local! {
    /// The pages this thread's runtime treats as unregistered.
    static WITHDRAWN: std::cell::RefCell<std::collections::BTreeSet<String>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// Treats page `id` as unregistered on this thread (each test runs on its own current-thread
/// runtime) until [`restore_pages`]: its routes answer `404` and a section write's guard refuses.
pub fn withdraw_page(id: &str) {
    WITHDRAWN.with(|withdrawn| withdrawn.borrow_mut().insert(id.to_owned()));
}

/// Undoes every [`withdraw_page`] on this thread.
pub fn restore_pages() {
    WITHDRAWN.with(|withdrawn| withdrawn.borrow_mut().clear());
}

/// Whether page `id` was withdrawn on this thread.
pub(crate) fn page_withdrawn(id: &str) -> bool {
    WITHDRAWN.with(|withdrawn| withdrawn.borrow().contains(id))
}

/// [`crate::storage::claim_row`], for the storage tests.
///
/// # Errors
///
/// The database's error, other than a unique violation.
pub async fn claim_row(table: &str, row: laravel::db::Values) -> laravel::Result<bool> {
    crate::storage::claim_row(table, row).await
}

/// [`crate::storage::ensure_row`], for the storage tests.
///
/// # Errors
///
/// The database's error.
pub async fn ensure_row(table: &str, row: laravel::db::Values, unique_by: &[&str], keep: &str) -> laravel::Result<()> {
    crate::storage::ensure_row(table, row, unique_by, keep).await
}

/// [`crate::storage::mysql_requirements`], for the storage tests.
///
/// # Errors
///
/// The missing setting, naming the fix.
pub fn mysql_requirements(sql_mode: &str, version: &str, mariadb: bool) -> Result<(), String> {
    crate::storage::mysql_requirements(sql_mode, version, mariadb)
}

thread_local! {
    /// The group and SQLite decimal row caps, lowered for a test. Per thread: a
    /// `#[laravel::test]` runs its app and requests on one current-thread runtime, so tests
    /// running side by side don't see each other's caps.
    static GROUP_CAPS: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

/// Lowers the grouped-aggregate caps to `groups` groups and `rows` SQLite decimal rows on this
/// thread until the guard drops.
pub fn lower_group_caps(groups: usize, rows: usize) -> GroupCapsGuard {
    GROUP_CAPS.set(Some((groups, rows)));
    GroupCapsGuard(())
}

/// Restores the caps when dropped.
pub struct GroupCapsGuard(());

impl Drop for GroupCapsGuard {
    fn drop(&mut self) {
        GROUP_CAPS.set(None);
    }
}

pub(crate) fn group_caps() -> Option<(usize, usize)> {
    GROUP_CAPS.get()
}

/// The batch size a [`batch_size`] scope set, and how many expiry batches ran inside it.
struct Batches {
    size: u64,
    expiry_reads: std::sync::atomic::AtomicUsize,
}

tokio::task_local! {
    static BATCHES: Batches;
}

/// Runs `fut` with the maintenance loads taking at most `size` rows at a time instead of 500:
/// each of `runs::reconcile`'s three selections, and each batch `approvals::expire_overdue`
/// reads. Calls nest; work `tokio::spawn`ed from inside the future uses the real sizes.
pub async fn batch_size<F: Future>(size: u64, fut: F) -> F::Output {
    let batches = Batches {
        size: size.max(1),
        expiry_reads: std::sync::atomic::AtomicUsize::new(0),
    };
    BATCHES.scope(batches, fut).await
}

/// How many batches `approvals::expire_overdue` has read inside the current [`batch_size`]
/// scope (`0` outside one).
#[must_use]
pub fn expiry_batches() -> usize {
    BATCHES
        .try_with(|batches| batches.expiry_reads.load(std::sync::atomic::Ordering::Relaxed))
        .unwrap_or(0)
}

pub(crate) fn batch_override() -> Option<u64> {
    BATCHES.try_with(|batches| batches.size).ok()
}

pub(crate) fn count_expiry_batch() {
    let _ = BATCHES.try_with(|batches| batches.expiry_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
}

thread_local! {
    /// How many Explore requests the backstop deadline ended, on this thread.
    static EXPLORE_BACKSTOPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Explore skips its server-side statement timeout, so only the backstop ends a slow request.
    static EXPLORE_SKIP_SERVER_TIMEOUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Explore's restore of the MySQL session timeout fails.
    static EXPLORE_FAIL_RESTORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Explore requests wait on this gate once admitted, until the test lets them go.
    static EXPLORE_PAUSE: std::cell::RefCell<Option<std::sync::Arc<Gate>>> =
        const { std::cell::RefCell::new(None) };
}

/// How many Explore requests on this thread ended at the backstop deadline (the request budget
/// plus a second), rather than at the database's own statement timeout.
#[must_use]
pub fn explore_backstops() -> u64 {
    EXPLORE_BACKSTOPS.get()
}

pub(crate) fn count_explore_backstop() {
    EXPLORE_BACKSTOPS.set(EXPLORE_BACKSTOPS.get() + 1);
}

/// Explore requests on this thread set no statement timeout on the database until the guard
/// drops, so the backstop deadline is what ends a slow one. The hooks are per thread, so they
/// reach requests on a current-thread runtime (the test default) only.
pub fn explore_skip_server_timeout() -> ExploreHookGuard {
    EXPLORE_SKIP_SERVER_TIMEOUT.set(true);
    ExploreHookGuard(ExploreHook::SkipServerTimeout)
}

pub(crate) fn skips_server_timeout() -> bool {
    EXPLORE_SKIP_SERVER_TIMEOUT.get()
}

/// The restore of the MySQL session timeout after an Explore request fails on this thread until
/// the guard drops, so the request must discard its connection.
pub fn fail_explore_restore() -> ExploreHookGuard {
    EXPLORE_FAIL_RESTORE.set(true);
    ExploreHookGuard(ExploreHook::FailRestore)
}

pub(crate) fn fails_explore_restore() -> bool {
    EXPLORE_FAIL_RESTORE.get()
}

/// Which hook an [`ExploreHookGuard`] set.
#[derive(Clone, Copy, Debug)]
enum ExploreHook {
    SkipServerTimeout,
    FailRestore,
}

/// Clears the Explore hook it set when dropped, and only that one.
#[must_use = "the hook is cleared when the guard drops"]
pub struct ExploreHookGuard(ExploreHook);

impl Drop for ExploreHookGuard {
    fn drop(&mut self) {
        match self.0 {
            ExploreHook::SkipServerTimeout => EXPLORE_SKIP_SERVER_TIMEOUT.set(false),
            ExploreHook::FailRestore => EXPLORE_FAIL_RESTORE.set(false),
        }
    }
}

/// The gate held Explore requests wait at, and how many wait there now.
struct Gate {
    permits: tokio::sync::Semaphore,
    waiting: std::sync::atomic::AtomicUsize,
}

/// Holds every Explore request on this thread once it is admitted (after its permits and its
/// quota), until [`ExplorePause::release`] lets some go or the guard drops.
pub fn explore_pause() -> ExplorePause {
    let gate = std::sync::Arc::new(Gate {
        permits: tokio::sync::Semaphore::new(0),
        waiting: std::sync::atomic::AtomicUsize::new(0),
    });
    EXPLORE_PAUSE.with_borrow_mut(|pause| *pause = Some(std::sync::Arc::clone(&gate)));
    ExplorePause { gate }
}

/// The gate of [`explore_pause`].
#[must_use = "requests are held only while the gate is alive"]
pub struct ExplorePause {
    gate: std::sync::Arc<Gate>,
}

impl ExplorePause {
    /// Lets `requests` held (or later) requests go on.
    pub fn release(&self, requests: usize) {
        self.gate.permits.add_permits(requests);
    }

    /// How many requests wait at the gate now.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.gate.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Waits until `requests` requests wait at the gate.
    pub async fn until_waiting(&self, requests: usize) {
        while self.waiting() < requests {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }
}

impl Drop for ExplorePause {
    fn drop(&mut self) {
        EXPLORE_PAUSE.with_borrow_mut(|pause| *pause = None);
        self.gate.permits.close();
    }
}

/// Counts a request out of the gate however it leaves (let go, closed or dropped).
struct Waiting(std::sync::Arc<Gate>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Waits at the [`explore_pause`] gate, when one is set.
pub(crate) async fn explore_paused() {
    let gate = EXPLORE_PAUSE.with_borrow(Clone::clone);
    if let Some(gate) = gate {
        gate.waiting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _waiting = Waiting(std::sync::Arc::clone(&gate));
        if let Ok(permit) = gate.permits.acquire().await {
            permit.forget();
        }
    }
}

// --- Imports ------------------------------------------------------------------------------------

thread_local! {
    /// What an import reads for MySQL's `innodb_rollback_on_timeout`, forced for a test.
    static ROLLBACK_ON_TIMEOUT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// The import caps, lowered for a test: (cell bytes, record bytes, chunk bytes, chunk time).
    static IMPORT_CAPS: std::cell::Cell<Option<ImportCaps>> = const { std::cell::Cell::new(None) };
    /// The most decoded bytes an import commit held in rows it hadn't written.
    static IMPORT_PENDING_PEAK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub use crate::import::source::import_scan;

/// The most decoded bytes an import commit on this thread held in rows it hadn't written yet,
/// since the caps were last lowered.
#[must_use]
pub fn import_pending_peak() -> usize {
    IMPORT_PENDING_PEAK.get()
}

pub(crate) fn note_import_pending(bytes: usize) {
    IMPORT_PENDING_PEAK.set(IMPORT_PENDING_PEAK.get().max(bytes));
}

/// Makes imports on this thread read `innodb_rollback_on_timeout` as `on` (`None`: the server's)
/// until the guard drops.
pub fn force_rollback_on_timeout(on: Option<bool>) -> RollbackOnTimeoutGuard {
    ROLLBACK_ON_TIMEOUT.set(on);
    RollbackOnTimeoutGuard(())
}

/// Restores the server's setting when dropped.
pub struct RollbackOnTimeoutGuard(());

impl Drop for RollbackOnTimeoutGuard {
    fn drop(&mut self) {
        ROLLBACK_ON_TIMEOUT.set(None);
    }
}

pub(crate) fn forced_rollback_on_timeout() -> Option<bool> {
    ROLLBACK_ON_TIMEOUT.get()
}

/// An import's caps, lowered by [`lower_import_caps`].
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ImportCaps {
    /// The longest CSV cell, in bytes (64 KiB).
    pub cell: usize,
    /// The longest record or JSONL line, in bytes (1 MiB).
    pub record: usize,
    /// The decoded bytes a chunk holds before it commits (8 MiB).
    pub chunk_bytes: usize,
    /// How long a chunk takes rows before it commits (15 s).
    pub chunk_time: std::time::Duration,
    /// The commit deadline relative to the start of its body.
    pub commit_time: std::time::Duration,
}

impl ImportCaps {
    /// The production caps.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cell: 64 * 1024,
            record: 1024 * 1024,
            chunk_bytes: 8 * 1024 * 1024,
            chunk_time: std::time::Duration::from_secs(15),
            commit_time: std::time::Duration::MAX,
        }
    }

    /// With cells of at most `bytes`.
    #[must_use]
    pub const fn cell(mut self, bytes: usize) -> Self {
        self.cell = bytes;
        self
    }

    /// With records of at most `bytes`.
    #[must_use]
    pub const fn record(mut self, bytes: usize) -> Self {
        self.record = bytes;
        self
    }

    /// With chunks of at most `bytes` of decoded rows.
    #[must_use]
    pub const fn chunk_bytes(mut self, bytes: usize) -> Self {
        self.chunk_bytes = bytes;
        self
    }

    /// Shorten the commit deadline without cutting off the final audit.
    #[must_use]
    pub const fn commit_time(mut self, time: std::time::Duration) -> Self {
        self.commit_time = time;
        self
    }

    /// With chunks taking rows for at most `time`.
    #[must_use]
    pub const fn chunk_time(mut self, time: std::time::Duration) -> Self {
        self.chunk_time = time;
        self
    }
}

impl Default for ImportCaps {
    fn default() -> Self {
        Self::new()
    }
}

/// Lowers the import caps on this thread until the guard drops.
pub fn lower_import_caps(caps: ImportCaps) -> ImportCapsGuard {
    IMPORT_CAPS.set(Some(caps));
    IMPORT_PENDING_PEAK.set(0);
    ImportCapsGuard(())
}

/// Restores the caps when dropped.
pub struct ImportCapsGuard(());

impl Drop for ImportCapsGuard {
    fn drop(&mut self) {
        IMPORT_CAPS.set(None);
    }
}

pub(crate) fn import_caps() -> Option<ImportCaps> {
    IMPORT_CAPS.get()
}

/// A point of an import's commit loop, where [`at_import_points`] runs its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportPoint {
    /// The commit copied its file and found the check's hash, before it reads any row.
    Copied,
    /// Just before a row's kernel write (a create or an update, not a row the plan already
    /// refused), inside its chunk's transaction: an error here is the write's own error that isn't
    /// a row's (`Busy` retries the chunk; anything else ends it).
    Row,
    /// A chunk's work is done and its board written, inside its transaction, just before the
    /// transaction commits: an error here stands in for a failed `COMMIT`, whose outcome is
    /// unknown.
    Committing,
    /// A chunk failed busy and is about to be retried from its first row, outside any transaction.
    ChunkRetry,
    /// A commit request is about to take the resource's import slot, inside the transaction that
    /// queues its run (or hands its approval off), before it touches the slot's row.
    Admitting,
}

thread_local! {
    // A thread's, not a task's: the commit runs in its own task (the queue's job), on the test's
    // thread.
    static AT_IMPORT_POINT: std::cell::RefCell<std::collections::VecDeque<(ImportPoint, WriteWork)>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Runs `fut`, running each work of `points` once, in order: the first when an import on this
/// thread first reaches its point, each next one when it then reaches its own (the other points
/// it passes on the way don't use it).
pub async fn at_import_points<F: Future>(points: Vec<(ImportPoint, WriteWork)>, fut: F) -> F::Output {
    AT_IMPORT_POINT.set(points.into());
    let output = fut.await;
    AT_IMPORT_POINT.set(std::collections::VecDeque::new());
    output
}

/// The point `point` of an import's commit loop: runs the next [`at_import_points`] work when it
/// was set for `point`, once, and returns its result.
pub(crate) async fn import_point(point: ImportPoint) -> crate::BackroomResult<()> {
    let work = AT_IMPORT_POINT.with_borrow_mut(|slot| match slot.front() {
        Some((at, _)) if *at == point => slot.pop_front().map(|(_, work)| work),
        _ => None,
    });
    match work {
        Some(work) => work().await,
        None => Ok(()),
    }
}

thread_local! {
    static IMPORT_APPROVAL_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes commit requests on this thread ignore `approval_above` until the guard drops, so a test
/// can reach the commit's own bound on what it writes (`allowed_writes`).
pub fn import_approval_off() -> ImportApprovalOffGuard {
    IMPORT_APPROVAL_OFF.set(true);
    ImportApprovalOffGuard(())
}

/// Restores the approval policy when dropped.
pub struct ImportApprovalOffGuard(());

impl Drop for ImportApprovalOffGuard {
    fn drop(&mut self) {
        IMPORT_APPROVAL_OFF.set(false);
    }
}

pub(crate) fn import_approval_forced_off() -> bool {
    IMPORT_APPROVAL_OFF.get()
}

thread_local! {
    static IMPORT_SKIPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many import rows on this thread were found equal to the stored record and skipped (the
/// import guard's `Skip` verdicts), in the check's dry runs and the commit together. A test reads
/// it before and after an import.
#[must_use]
pub fn import_skips() -> usize {
    IMPORT_SKIPS.get()
}

pub(crate) fn import_skip() {
    IMPORT_SKIPS.set(IMPORT_SKIPS.get() + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dropping one Explore hook's guard leaves the other hook set.
    #[test]
    fn each_explore_guard_clears_its_own_hook() {
        let skip = explore_skip_server_timeout();
        let fail = fail_explore_restore();
        drop(skip);
        assert!(!skips_server_timeout());
        assert!(fails_explore_restore());
        let skip = explore_skip_server_timeout();
        drop(fail);
        assert!(skips_server_timeout());
        assert!(!fails_explore_restore());
        drop(skip);
    }
}

tokio::task_local! {
    static CHECKS: CheckScope;
}

/// A test's explanation counter and probe, carried into a task that drops task-locals (rmcp runs
/// each MCP request in a spawned task).
#[derive(Clone, Default)]
pub(crate) struct CheckScope {
    count: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    probe: bool,
}

/// Counts one explanation check built in the current task.
pub(crate) fn count_check() {
    let _ = CHECKS.try_with(|scope| {
        if let Some(count) = &scope.count {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

/// Runs `fut` and counts the explanation checks it builds, also in the MCP handler's task, so a
/// test can show normal requests build none.
#[doc(hidden)]
pub async fn count_checks<F: Future>(fut: F) -> (F::Output, usize) {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let scope = CheckScope {
        count: Some(std::sync::Arc::clone(&count)),
        probe: CHECKS.try_with(|scope| scope.probe).unwrap_or(false),
    };
    let output = CHECKS.scope(scope, fut).await;
    (output, count.load(std::sync::atomic::Ordering::Relaxed))
}

/// Runs `fut` with the MCP handler explaining one decision of its own on `tools/list`, so a test
/// can show [`count_checks`]' counter reaches the handler's task.
#[doc(hidden)]
pub async fn explain_probe<F: Future>(fut: F) -> F::Output {
    let count = CHECKS.try_with(|scope| scope.count.clone()).ok().flatten();
    CHECKS.scope(CheckScope { count, probe: true }, fut).await
}

/// Whether [`explain_probe`] is in force.
pub(crate) fn explain_probing() -> bool {
    CHECKS.try_with(|scope| scope.probe).unwrap_or(false)
}

/// The current task's [`CheckScope`].
pub(crate) fn capture_check_scope() -> CheckScope {
    CHECKS.try_with(Clone::clone).unwrap_or_default()
}

/// Runs `fut` inside `scope`.
pub(crate) async fn with_check_scope<F: Future>(scope: CheckScope, fut: F) -> F::Output {
    CHECKS.scope(scope, fut).await
}

/// Bridges from the `inspect --explain` parity tests to the untraced answers requests get, each a
/// plain call with no logic of its own.
#[doc(hidden)]
pub mod explain {
    use std::collections::BTreeMap;

    use serde_json::Value;

    use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
    use crate::{ErasedResource, PanelRuntime};

    pub use super::{count_checks, explain_probe};

    fn resource<'r>(rt: &'r PanelRuntime, slug: &str) -> &'r dyn ErasedResource {
        rt.resource(slug)
            .unwrap_or_else(|| panic!("no resource `{slug}`"))
            .as_ref()
    }

    /// `ctx` for a hypothetical actor (`inspect --kind`): its dynamic rules match no row.
    pub fn hypothetical(ctx: AdminContext) -> AdminContext {
        ctx.symbolic()
    }

    /// The concrete copy of `ctx` an `access` hook gets, sharing what `ctx` resolved.
    pub fn concrete(ctx: &AdminContext) -> AdminContext {
        ctx.concrete()
    }

    /// `ctx`'s owner for the owner ceiling, resolved (and kept) as the ceiling resolves it.
    ///
    /// # Errors
    ///
    /// `Unauthenticated` when the owner can't be resolved.
    pub async fn owner_context(ctx: &AdminContext) -> BackroomResult<Option<AdminContext>> {
        ctx.owner_context().await
    }

    /// `ctx`'s owner from what was already resolved, as the synchronous checks read it: `None`
    /// when it wasn't.
    pub fn cached_owner(ctx: &AdminContext) -> Option<Option<AdminContext>> {
        ctx.cached_owner()
    }

    /// The live identity of token `token_id`, as its requests get it.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown token; the token's own refusal.
    pub async fn live_actor(rt: &PanelRuntime, token_id: &str) -> BackroomResult<Actor> {
        let token = crate::security::tokens::find_on(rt.id(), token_id)
            .await?
            .ok_or(BackroomError::NotFound)?;
        crate::security::tokens::live_actor(rt, &token).await
    }

    /// Whether `action` of `owner` is offered to `ctx`'s actor.
    pub async fn action_available(rt: &PanelRuntime, ctx: &AdminContext, owner: &str, action: &str) -> bool {
        let res = resource(rt, owner);
        let action = res.action(action).unwrap_or_else(|| panic!("no action `{action}`"));
        crate::approvals::action_available(res, action.as_ref(), ctx).await
    }

    /// Whether `ctx`'s actor may run the record action `action` on record `id` now.
    pub async fn may_run_on(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, id: &str, action: &str) -> bool {
        crate::approvals::may_run_on(resource(rt, slug), ctx, id, action).await
    }

    /// Whether `ctx`'s actor may write `field` on create and on update.
    pub async fn write_flags(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, field: &str) -> (bool, bool) {
        let res = resource(rt, slug);
        let field = res.field(field).unwrap_or_else(|| panic!("no field `{field}`"));
        crate::inspect::write_flags(rt, ctx, res, field).await
    }

    /// Whether `ctx`'s actor reads `field`: its relation read plan for a relation-derived field.
    pub async fn field_reads(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, field: &str) -> bool {
        let res = resource(rt, slug);
        let field = res.field(field).unwrap_or_else(|| panic!("no field `{field}`"));
        if field.is_relation_derived() {
            crate::relations::availability_or_none(rt, ctx, res)
                .await
                .reads(&ctx.actor, field)
        } else {
            crate::security::can_read_field(&ctx.actor, field)
        }
    }

    /// Whether the many field `field`'s gate is open for `op` (`create`, `set` or `attach`).
    pub async fn gate_open(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, field: &str, op: &str) -> bool {
        use crate::relations::EligibleOp;
        let op = match op {
            "create" => EligibleOp::Create,
            "set" => EligibleOp::Set,
            "attach" => EligibleOp::Attach,
            other => panic!("`{other}` isn't `create`, `set` or `attach`"),
        };
        crate::relations::gate_open(rt, ctx, resource(rt, slug), field, op).await
    }

    /// Record `id`'s relation affordances for `ctx`'s actor (`can_edit`, `can_attach` per many
    /// field), on the row `get` reads; empty when the actor can't read it.
    pub async fn affordances(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, id: &str) -> BTreeMap<String, Value> {
        let res = resource(rt, slug);
        let Ok(row) = crate::security::enforce::get_unprojected(res, ctx, id).await else {
            return BTreeMap::new();
        };
        let availability = crate::relations::availability_or_none(rt, ctx, res).await;
        crate::relations::affordances(rt, ctx, res, &row, &availability, None)
            .await
            .unwrap_or_default()
    }

    /// Whether the action's own authorization (its roles, its operation, an import's modes)
    /// admits `ctx`'s actor under a row scope.
    pub async fn action_scoped(rt: &PanelRuntime, ctx: &AdminContext, owner: &str, action: &str) -> bool {
        let res = resource(rt, owner);
        let action = res.action(action).unwrap_or_else(|| panic!("no action `{action}`"));
        crate::approvals::authorize_action(res, action.as_ref(), ctx)
            .await
            .is_ok_and(|scope| scope.is_some())
    }

    /// Whether a run of `action` by `ctx`'s actor waits: for an approval, or for its owner to
    /// confirm.
    pub fn waits(rt: &PanelRuntime, ctx: &AdminContext, owner: &str, action: &str) -> bool {
        let res = resource(rt, owner);
        let action = res.action(action).unwrap_or_else(|| panic!("no action `{action}`"));
        let policy = crate::approvals::approval_for(action.as_ref(), ctx);
        matches!(policy, crate::action::ApprovalPolicy::Required { .. })
            || crate::approvals::confirmation_owner(&policy, &ctx.actor, action.side_effect()).is_some()
    }

    /// Whether a run of `action` by `ctx`'s actor waits for its owner to confirm it (and not for
    /// an organization's approval).
    pub fn confirms(rt: &PanelRuntime, ctx: &AdminContext, owner: &str, action: &str) -> bool {
        let res = resource(rt, owner);
        let action = res.action(action).unwrap_or_else(|| panic!("no action `{action}`"));
        let policy = crate::approvals::approval_for(action.as_ref(), ctx);
        crate::approvals::confirmation_owner(&policy, &ctx.actor, action.side_effect()).is_some()
    }

    /// The context a run of `action` of `owner` loads its targets in (the trash for a lifecycle
    /// built-in).
    pub fn target_context(rt: &PanelRuntime, ctx: &AdminContext, owner: &str, action: &str) -> AdminContext {
        let res = resource(rt, owner);
        let action = res.action(action).unwrap_or_else(|| panic!("no action `{action}`"));
        crate::approvals::target_context(ctx, action.as_ref())
    }

    /// Whether `ctx`'s actor's owner confirms a write with no approval policy of its own: a
    /// `destructive` one, or a mutating one.
    pub fn owner_confirms(ctx: &AdminContext, destructive: bool) -> bool {
        let effect = if destructive {
            crate::action::SideEffect::Destructive
        } else {
            crate::action::SideEffect::Mutating
        };
        crate::approvals::confirmation_owner(&crate::action::ApprovalPolicy::None, &ctx.actor, effect).is_some()
    }

    /// The names of the MCP tools `ctx`'s actor may use, unnarrowed.
    ///
    /// # Panics
    ///
    /// When the listing fails.
    pub async fn tools(rt: &PanelRuntime, ctx: &AdminContext) -> Vec<String> {
        crate::tools::Toolset::new(rt, ctx)
            .list()
            .await
            .expect("tools/list")
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    }

    /// Every slug `inspect --explain` takes: the resources, then the pages' action owners
    /// (`page.{id}`).
    pub fn slugs(rt: &PanelRuntime) -> Vec<String> {
        rt.resources()
            .iter()
            .chain(rt.page_owners())
            .map(|res| res.slug().to_owned())
            .collect()
    }

    /// The names of the tools the panel's registry gives `owner`, in its order.
    pub fn registry(rt: &PanelRuntime, owner: &str) -> Vec<String> {
        rt.tools().of(owner).iter().map(|tool| tool.name.clone()).collect()
    }

    /// Record `id` read with no scope, and its version as a write by `ctx`'s actor computes it,
    /// also for a row the actor can't read.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub async fn stored_row(
        rt: &PanelRuntime,
        ctx: &AdminContext,
        slug: &str,
        id: &str,
    ) -> BackroomResult<Option<(Value, String)>> {
        let res = resource(rt, slug);
        let row = res.store().get(ctx, id.to_owned(), None).await?;
        let Some(row) = row else { return Ok(None) };
        let version = crate::security::enforce::visible_version(rt, ctx, res, &row).await?;
        Ok(Some((row, version)))
    }
}

/// The contract that deferred work on `slug`'s action `action` of panel `panel` would store now,
/// as JSON text; `None` for an unknown panel, resource or action. `@delete` gives the delete
/// request the resource makes now (a move to trash or a hard delete). For a test that inserts a
/// pending approval or a queued run by hand, so it reads as requested against today's action.
///
/// The text is opaque: store it as it is and don't parse or build it. Its format follows its
/// version (the `v` key) and changes with it.
///
/// It leaves out how the request named its records (the stored `versions` flag), since that comes
/// from the request, not the action. A request without it reads as one that sent no record
/// versions. So when the action requires record versions from non-human requesters, a run or
/// approval inserted with this text for a requester that isn't a person, naming any records,
/// ends `stale` with `limits_changed` when it is decided or started; a person's isn't affected.
///
/// # Errors
///
/// The panel registry isn't resolvable.
pub async fn contract(panel: &str, slug: &str, action: &str) -> crate::BackroomResult<Option<String>> {
    let registry = crate::panels::registry().await?;
    let Some(rt) = registry.get(panel) else {
        return Ok(None);
    };
    let Some(res) = rt.resource(slug) else {
        return Ok(None);
    };
    let res = res.as_ref();
    let current = if action == crate::lifecycle::DELETE {
        let hard = res.store().soft_delete_column().is_none();
        crate::contract::Contract::current(res, crate::lifecycle::delete_request(hard))
    } else {
        match res.action(action) {
            Some(action) => crate::contract::Contract::current(res, action.as_ref()),
            None => return Ok(None),
        }
    };
    Ok(Some(current.json()))
}

/// Captures production bytes, including resources that never appear in the served schema.
/// Only tests can bypass the list gate. Keep these files in private scratch space.
#[doc(hidden)]
pub async fn manifest_bytes(
    rt: &crate::PanelRuntime,
    ctx: &crate::AdminContext,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    use crate::http::api;
    use crate::security::{Op, enforce};
    let body = api::schema_body(rt, ctx).await;
    let mut cases = std::collections::BTreeMap::new();
    cases.insert("etag".into(), api::etag_of(&body).into_bytes());
    cases.insert("schema.json".into(), serde_json::to_vec(&body).unwrap());
    cases.insert(
        "locales.json".into(),
        serde_json::to_vec(&rt.languages().menu()).unwrap(),
    );
    let mut visible = Vec::new();
    assert!(!rt.resources().is_empty());
    for res in rt.resources() {
        let slug = res.slug();
        if enforce::authorize(res.as_ref(), ctx, Op::List).await.is_ok() {
            visible.push(slug);
        }
        let entry = api::resource_entry(rt, ctx, res.as_ref()).await;
        assert_eq!(entry.slug, slug);
        let bytes = serde_json::to_vec(&entry).unwrap();
        assert!(cases.insert(format!("resource-{slug}.json"), bytes).is_none());
    }
    let served = body["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["slug"].as_str().unwrap());
    assert!(served.eq(visible), "served resources differ from list authorization");
    cases
}

/// Runs the coverage checks unconditionally. Opt in to writing one directory per test
/// process when comparing two builds. An existing case means the matrix has a duplicate.
#[doc(hidden)]
pub async fn check_manifest(app: &str, panel: &str, case: &str, actor: crate::Actor, surface: crate::Surface) {
    use std::io::Write;
    let rt = crate::panel_named(panel).await.unwrap();
    let ctx = rt.context(actor, surface, "manifest-comparison");
    let at = "2030-01-15T09:00:00Z".parse::<Timestamp>().unwrap();
    let files = travel_to(at, manifest_bytes(&rt, &ctx)).await;
    if std::env::var("BACKROOM_MANIFEST_SNAPSHOT").as_deref() == Ok("1") {
        let root = std::path::PathBuf::from(std::env::var_os("BACKROOM_SCRATCH").expect("private snapshot directory"));
        let dir = root
            .join(std::process::id().to_string())
            .join(app)
            .join(panel)
            .join(case)
            .join(surface.as_str());
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in files {
            std::fs::File::create_new(dir.join(name))
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        }
    }
}

type ReadTrace = Vec<(&'static str, &'static str, bool)>;
tokio::task_local! {
    pub(crate) static IN_DRAFT: ();
    static DRAFT_READS: std::cell::RefCell<ReadTrace>;
}

/// Whether this statement belongs to a draft evaluation, including application callbacks.
#[doc(hidden)]
pub fn in_draft() -> bool {
    IN_DRAFT.try_with(|_| ()).is_ok()
}

/// Observe lock intent even on drivers that omit locking clauses from SQL.
#[doc(hidden)]
pub async fn draft_reads<F: Future>(fut: F) -> (F::Output, ReadTrace) {
    DRAFT_READS
        .scope(Default::default(), async {
            let reply = fut.await;
            (reply, DRAFT_READS.with(|reads| reads.take()))
        })
        .await
}

pub(crate) fn draft_read(table: &'static str, method: &'static str, lock: bool) {
    if in_draft() {
        let _ = DRAFT_READS.try_with(|reads| reads.borrow_mut().push((table, method, lock)));
    }
}
