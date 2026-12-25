//! Runs: queued actions that execute in a worker as their requester, with progress, cancellation
//! and one terminal transition.
//!
//! * [`RunReceipt`] is what a queued request answers (`202`).
//! * The `backroom.run` job ([`RunJob`]) claims a run, checks it again as the requester's live
//!   identity on its originating surface, and runs the body under a timeout with a heartbeat.
//! * Every write a queued body makes to its targets goes through the chunk fence
//!   (`checked_write`, behind [`Chunk::apply`](crate::action::Chunk::apply) and
//!   [`Chunk::run`](crate::action::Chunk::run)).
//! * `finish` is the only code that moves a run to a terminal status.
//! * [`reconcile`] re-dispatches runs whose push was lost, and ends runs that never started or
//!   whose worker stopped (the `backroom.runs` tick and `backroom:runs:reconcile`).
//! * [`project`] is the only way a run leaves the kernel ([`RunView`]).

use std::collections::{BTreeMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::FutureExt as _;
use laravel::db::{self, col, values};
use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::action::{ActionTarget, ErasedAction, OnRefusal, QueueSpec, SideEffect};
use crate::approvals::{self, ActionOutcome, LedgerKey, Receipt, RequestChecks};
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface};
use crate::i18n::{Text, msg};
use crate::resource::{CheckedTargets, ErasedResource};
use crate::security::can_read_field;
use crate::security::enforce::{self, transaction};
use crate::{PanelRuntime, parse_human_actor_id};

/// The runs table.
pub const TABLE: &str = "backroom_runs";

/// The quotas table (run admission and agents' hourly notice windows).
pub const QUOTAS_TABLE: &str = "backroom_quotas";

/// How many entries each outcome list keeps.
const OUTCOMES_CAP: usize = 100;
/// How many target IDs a view shows.
const SHOWN_TARGETS: usize = 100;
/// The longest failure reason or note.
const TEXT_MAX: usize = 200;
/// How often the heartbeat task flushes.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// How old a heartbeat may get before the reconciler ends the run `worker_lost`.
const LOST_AFTER: i64 = 60;
/// After how long a queued run says it is waiting for a worker.
const WAITING_AFTER: i64 = 30;
/// The most re-dispatches a run gets (`dispatch_seq` starts at 1).
const MAX_DISPATCH_SEQ: i64 = 6;

mod enqueue;
mod execute;
mod lifecycle;
mod types;
mod view;

pub use enqueue::*;
pub use execute::*;
pub use lifecycle::*;
pub use types::*;
pub use view::*;

// --- Stored outcomes and the progress board -----------------------------------------------------

/// The stored per-target outcomes (`outcomes_json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Outcomes {
    #[serde(default)]
    failed: Vec<FailedTarget>,
    #[serde(default)]
    skipped: Vec<SkippedTarget>,
    #[serde(default)]
    truncated: bool,
}

impl Outcomes {
    fn fail(&mut self, id: String, reason: Option<String>) {
        if self.failed.len() < OUTCOMES_CAP {
            self.failed.push(FailedTarget { id, reason });
        } else {
            self.truncated = true;
        }
    }

    fn skip(&mut self, skip: SkippedTarget) {
        if self.skipped.len() < OUTCOMES_CAP {
            self.skipped.push(skip);
        } else {
            self.truncated = true;
        }
    }
}

/// What a run has done, as the body knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Board {
    total: Option<i64>,
    done: i64,
    failed: i64,
    skipped: i64,
    note: Option<String>,
    outcomes: Outcomes,
}

#[derive(Debug, Default)]
struct Tally {
    /// For a bound action, targets handed to the body that no checked chunk has covered.
    /// The body may report progress itself or process one key more than once.
    unfenced: HashSet<String>,
    /// Everything the body reported.
    board: Board,
    /// What the run row holds.
    flushed: Board,
    last_flush: Option<Instant>,
    last_auth: Option<Instant>,
}

impl Board {
    /// The board as run row `run` holds it.
    fn of(run: &Run) -> Self {
        Self {
            total: run.progress_total,
            done: run.progress_done,
            failed: run.progress_failed,
            skipped: run.progress_skipped,
            note: run.note.clone(),
            outcomes: run.outcomes(),
        }
    }

    /// This board (what committed) plus what the body reported while the tally went from
    /// `base` to `now`.
    fn with_since(mut self, base: &Self, now: &Self) -> Self {
        self.done += now.done - base.done;
        self.failed += now.failed - base.failed;
        self.skipped += now.skipped - base.skipped;
        if now.total != base.total {
            self.total = now.total;
        }
        if now.note != base.note {
            self.note.clone_from(&now.note);
        }
        for failed in now.outcomes.failed.iter().skip(base.outcomes.failed.len()) {
            self.outcomes.fail(failed.id.clone(), failed.reason.clone());
        }
        for skip in now.outcomes.skipped.iter().skip(base.outcomes.skipped.len()) {
            self.outcomes.skip(skip.clone());
        }
        if now.outcomes.truncated && !base.outcomes.truncated {
            self.outcomes.truncated = true;
        }
        self
    }

    /// A committed chunk's counts: `passed` done and `skips` skipped.
    fn add_chunk(&mut self, passed: i64, skips: &[SkippedTarget]) {
        self.done += passed;
        self.skipped += i64::try_from(skips.len()).unwrap_or(i64::MAX);
        for skip in skips {
            self.outcomes.skip(skip.clone());
        }
    }
}

/// What a chunk wrote to the run row, merged into the tally once its commit is confirmed.
struct Written {
    /// The board as the row holds it after the chunk.
    board: Board,
    /// How many targets it did.
    passed: i64,
    /// The targets it skipped.
    skips: Vec<SkippedTarget>,
}

/// Takes back what a chunk reported to the tally (`Progress` calls inside `f`) unless it is
/// disarmed once the chunk committed: on a rollback, on a drop (a timeout), and on an unwind (a
/// panic). Dropped while the chunk's commit was under way, the commit's outcome is unknown, so it
/// marks the run interrupted: the handle reloads its board from the row before it writes again.
struct ChunkGuard<'a> {
    handle: &'a RunHandle,
    /// The board as the chunk found it.
    saved: Option<Board>,
    /// Set once the chunk's transaction finished its work and began to commit.
    committing: &'a AtomicBool,
}

impl ChunkGuard<'_> {
    /// The chunk committed: keep what it reported.
    fn disarm(&mut self) {
        self.saved = None;
    }

    /// The chunk rolled back: take back what it reported.
    fn restore(&mut self) {
        if let Some(saved) = self.saved.take() {
            self.handle.with_tally(|tally| tally.board = saved);
        }
    }
}

impl Drop for ChunkGuard<'_> {
    fn drop(&mut self) {
        if self.saved.is_some() {
            if self.committing.load(Ordering::SeqCst) {
                // What the tally goes back to: the reload adds what the body reports after it.
                *self
                    .handle
                    .reload_base
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = self.saved.clone();
                self.handle.interrupted.store(true, Ordering::SeqCst);
            }
            self.restore();
        }
    }
}

fn clip(text: &str) -> String {
    text.chars().take(TEXT_MAX).collect()
}

/// The `UPDATE` that brings the run row from `flushed` to `board`, guarded on ownership.
async fn write_board(panel: &str, run_id: &str, attempt: i64, board: &Board, flushed: &Board) -> BackroomResult<bool> {
    let outcomes = serde_json::to_string(&board.outcomes).unwrap_or_default();
    let values = db::Values::new()
        .set("progress_total", board.total)
        .set("progress_done", col("progress_done") + (board.done - flushed.done))
        .set(
            "progress_failed",
            col("progress_failed") + (board.failed - flushed.failed),
        )
        .set(
            "progress_skipped",
            col("progress_skipped") + (board.skipped - flushed.skipped),
        )
        .set("note", board.note.clone())
        .set("outcomes_json", outcomes)
        .set("heartbeat_at", crate::clock::timestamp());
    Ok(crate::storage::update_matched(
        TABLE,
        || {
            col("id").eq(run_id.to_owned())
                & col("panel").eq(panel.to_owned())
                & col("status").eq("running")
                & col("attempt").eq(attempt)
        },
        values,
    )
    .await?)
}

// --- The run handle and Progress -----------------------------------------------------------------

/// What a queued body's checked targets know about their run, so `apply` / `run` can fence,
/// re-authorize, and record skips without new arguments. `None` in direct actions.
pub(crate) struct RunHandle {
    rt: PanelRuntime,
    run_id: String,
    attempt: i64,
    slug: String,
    action: String,
    requester_kind: ActorKind,
    requester_id: String,
    /// The run's tenant.
    tenant: Option<String>,
    token_id: Option<String>,
    surface: Surface,
    trace_id: String,
    /// The requester's language.
    locale: Option<String>,
    /// Per-target hashes frozen at approval ([`approved_hashes`]): `None` for a run not born
    /// from an approval; empty when an approved run's hashes are lost (every target stale).
    target_hashes: Option<TargetHashes>,
    /// All matching: the frozen query (JSON text) every chunk's targets must still match.
    query: Option<String>,
    /// What the run was granted under, checked again at each fence.
    grant: approvals::Grant,
    tally: Mutex<Tally>,
    /// Held by a chunk's transaction and by flushes, so a flush never interleaves with a chunk.
    gate: futures::lock::Mutex<()>,
    /// Why the run must stop, once known.
    stop: Mutex<Option<Text>>,
    /// The requester's mode at the last check of it, for the run's final audit row.
    live_mode: Mutex<Option<crate::AccessMode>>,
    /// A fence found the grant no longer covers the run. Latched: every later fence
    /// refuses, and the run ends `failed` whatever its body answers.
    grant_refused: Mutex<Option<approvals::GrantProblem>>,
    /// The run is no longer this worker's.
    lost: AtomicBool,
    /// A chunk was interrupted while it committed (a timeout during its commit or after-commit
    /// work, or a failed COMMIT): whether its progress reached the row is unknown, so the board
    /// is reloaded from the row before the next write ([`Self::reload_board`]); until then the
    /// run's end keeps the row's counts and outcomes.
    interrupted: AtomicBool,
    /// While `interrupted`: the board the tally went back to, so the reload keeps what the body
    /// reported after it.
    reload_base: Mutex<Option<Board>>,
    /// A check keeps the original sealed upload handle until it can publish its
    /// private mapping evidence atomically with the successful report.
    pub(crate) check_input: Option<String>,
    pub(crate) sealed_check: std::sync::OnceLock<String>,
    /// Counts the body adds to the run's final `action.executed` row (an import: rows, row
    /// errors, denials and the denied fields' names; never a cell).
    audit_counts: Mutex<Option<serde_json::Map<String, serde_json::Value>>>,
    /// An import commit's own end, when it isn't a success: the run ends with it and, unless it
    /// says otherwise, keeps the body's response (its summary) and artifact.
    import_end: Mutex<Option<ImportEnd>>,
    /// When the body's own time is up (the run's timeout from the body's start).
    deadline: Mutex<Option<Instant>>,
}

/// How an import commit ended, when it didn't succeed (the body still answers its summary).
#[derive(Clone, Debug)]
pub(crate) struct ImportEnd {
    pub(crate) status: RunStatus,
    pub(crate) code: String,
    pub(crate) message: Text,
    /// Whether the run keeps the body's response and artifact (not after a timeout).
    pub(crate) keeps_result: bool,
}

/// The denied rows of one attempt of a chunk of import rows: written inside the chunk when it
/// commits, or once more after a rollback that isn't retried, marked `"chunk": "rolled_back"`.
/// A handle: the attempt's work and the fence share it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChunkAudit(Arc<Mutex<Vec<AuditEntry>>>);

impl ChunkAudit {
    /// Adds a denied row.
    pub(crate) fn push(&self, entry: AuditEntry) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry);
    }

    fn take(&self) -> Vec<AuditEntry> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

/// What one attempt of a chunk of import rows reports: its own value, and the rows done,
/// rejected (skipped) and failed for the run's board.
pub(crate) struct RowsChunk<R> {
    pub(crate) value: R,
    pub(crate) done: i64,
    pub(crate) skipped: i64,
    pub(crate) failed: i64,
}

/// Why a chunk of import rows didn't commit (or may not have).
pub(crate) struct ChunkFailure {
    pub(crate) error: BackroomError,
    /// The COMMIT was under way: whether the chunk committed is unknown.
    pub(crate) committing: bool,
}

impl RunHandle {
    /// The run's id.
    pub(crate) fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Ends an import commit with `end` instead of a success.
    pub(crate) fn end_import(&self, end: ImportEnd) {
        *self
            .import_end
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(end);
    }

    fn import_end(&self) -> Option<ImportEnd> {
        self.import_end
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// When the body's own time is up.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        *self.deadline.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn set_deadline(&self, at: Instant) {
        *self.deadline.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(at);
    }

    /// Why the run was stopped, if it was (a cancel or a refused requester).
    pub(crate) fn stopped_because(&self) -> Option<Text> {
        self.stop_reason()
    }

    /// Adds `counts` to the run's final `action.executed` row.
    pub(crate) fn audit_counts(&self, counts: serde_json::Map<String, serde_json::Value>) {
        *self
            .audit_counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(counts);
    }

    fn new(rt: &PanelRuntime, run: &Run) -> Self {
        let target_hashes = target_hashes(run);
        let board = Board::of(run);
        Self {
            rt: rt.clone(),
            run_id: run.id.clone(),
            attempt: run.attempt,
            slug: run.resource_slug.clone(),
            action: run.action_name.clone(),
            requester_kind: run.requested_by_kind,
            requester_id: run.requested_by_id.clone(),
            tenant: run.tenant.clone(),
            token_id: run.requested_token_id.clone(),
            surface: run.surface,
            trace_id: run.trace_id.clone(),
            locale: run.locale.clone(),
            target_hashes,
            query: run.target_query_json.clone(),
            grant: grant_of(run),
            tally: Mutex::new(Tally {
                unfenced: HashSet::new(),
                flushed: board.clone(),
                board,
                last_flush: None,
                last_auth: Some(Instant::now()),
            }),
            gate: futures::lock::Mutex::new(()),
            stop: Mutex::new(None),
            grant_refused: Mutex::new(None),
            live_mode: Mutex::new(None),
            lost: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
            reload_base: Mutex::new(None),
            check_input: (run.action_name == crate::import::CHECK).then(|| run.input_json.clone()),
            sealed_check: std::sync::OnceLock::new(),
            audit_counts: Mutex::new(None),
            import_end: Mutex::new(None),
            deadline: Mutex::new(None),
        }
    }

    fn with_tally<T>(&self, f: impl FnOnce(&mut Tally) -> T) -> T {
        let mut tally = self.tally.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut tally)
    }

    fn stopped(&self, reason: Text) -> BackroomError {
        let mut stop = self.stop.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        stop.get_or_insert(reason);
        BackroomError::Cancelled
    }

    fn live_mode(&self) -> Option<crate::AccessMode> {
        *self.live_mode.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn grant_refused(&self) -> Option<approvals::GrantProblem> {
        *self
            .grant_refused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn stop_reason(&self) -> Option<Text> {
        self.stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn mark_lost(&self) -> BackroomError {
        self.lost.store(true, Ordering::SeqCst);
        BackroomError::RunLost
    }

    /// Why the guarded update matched nothing: a cancel of the run this worker still owns, or a
    /// run it no longer owns.
    async fn why_stopped(&self) -> BackroomResult<BackroomError> {
        let run = find_on_primary(self.rt.id(), &self.run_id).await?;
        Ok(match run {
            Some(run)
                if run.status == RunStatus::Running
                    && run.attempt == self.attempt
                    && run.cancel_requested_at.is_some() =>
            {
                self.stopped(msg!("run.error.cancelled"))
            }
            _ => self.mark_lost(),
        })
    }

    /// The requester as they are now, on the run's surface, still allowed to run the action:
    /// its context, resource, action, and action scope. A refusal stops the run (`Cancelled`).
    async fn authorized(&self) -> BackroomResult<Authorized<'_>> {
        let stored = StoredRequester {
            kind: self.requester_kind,
            id: &self.requester_id,
            token_id: self.token_id.as_deref(),
            tenant: self.tenant.as_deref(),
        };
        let actor = match reload_requester(&self.rt, &stored).await {
            Ok(actor) => actor,
            Err(error) if error.is_forbidden() => return Err(self.stopped(msg!("refusal.requester_unauthorized"))),
            Err(error) => return Err(error),
        };
        *self.live_mode.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(actor.access_mode);
        let ctx = self
            .rt
            .stored_context(actor, self.surface, self.trace_id.clone(), self.locale.as_deref());
        let Some(res) = self.rt.resource(&self.slug) else {
            return Err(self.stopped(msg!("refusal.requester_unauthorized")));
        };
        let Some(action) = res.action(&self.action) else {
            return Err(self.stopped(msg!("refusal.requester_unauthorized")));
        };
        let scope = match approvals::authorize_action(res.as_ref(), action.as_ref(), &ctx).await {
            Ok(scope) => scope,
            Err(error) if error.is_forbidden() => return Err(self.stopped(msg!("refusal.requester_unauthorized"))),
            Err(error) => return Err(error),
        };
        // The grant still covers the run at this fence (a refusal stops it for good).
        if let Some(problem) = approvals::grant_problem(action.as_ref(), &ctx, &self.grant).await? {
            self.grant_refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_or_insert(problem);
            return Err(self.stopped(problem.message()));
        }
        Ok(Authorized {
            ctx,
            res: res.as_ref(),
            action: action.as_ref(),
            scope,
        })
    }

    /// After a chunk interrupted while it committed: the board becomes what the run row holds
    /// (what committed) plus what the body reported since, and the row is what was flushed, so
    /// no later write takes back what committed. Nothing to do otherwise. The caller holds the
    /// gate.
    async fn reload_board(&self) -> BackroomResult<()> {
        if !self.interrupted.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(run) = find_on_primary(self.rt.id(), &self.run_id).await? else {
            return Err(self.mark_lost());
        };
        let committed = Board::of(&run);
        let mut base = self
            .reload_base
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.with_tally(|tally| {
            let since = base.as_ref().unwrap_or(&tally.board);
            tally.board = committed.clone().with_since(since, &tally.board);
            tally.flushed = committed;
        });
        *base = None;
        self.interrupted.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Writes the board to the row (the caller holds the gate). Zero rows: the run is lost.
    async fn flush(&self) -> BackroomResult<()> {
        self.reload_board().await?;
        let (board, flushed) = self.with_tally(|tally| (tally.board.clone(), tally.flushed.clone()));
        if !write_board(self.rt.id(), &self.run_id, self.attempt, &board, &flushed).await? {
            return Err(self.mark_lost());
        }
        self.with_tally(|tally| {
            tally.flushed = board;
            tally.last_flush = Some(Instant::now());
        });
        Ok(())
    }

    /// Whether the run is still this attempt's `running` run: a guarded heartbeat update on
    /// `(id, status, attempt)`. `false` marks it lost.
    async fn still_owned(&self) -> BackroomResult<bool> {
        let owned = crate::storage::update_matched(
            TABLE,
            || {
                col("id").eq(self.run_id.clone())
                    & col("panel").eq(self.rt.id().to_owned())
                    & col("status").eq("running")
                    & col("attempt").eq(self.attempt)
            },
            values! { heartbeat_at: crate::clock::timestamp() },
        )
        .await?;
        if !owned {
            self.lost.store(true, Ordering::SeqCst);
        }
        Ok(owned)
    }

    /// The heartbeat: a flush, unless a chunk or another flush holds the gate (a chunk refreshes
    /// the heartbeat itself).
    async fn heartbeat(&self) {
        if let Some(_gate) = self.gate.try_lock()
            && let Err(error) = self.flush().await
            && !matches!(error, BackroomError::RunLost)
        {
            tracing::warn!(run = %self.run_id, error = %error, "backroom: a run's heartbeat failed");
        }
    }

    /// The chunk fence around `work`, in one transaction on the default connection.
    ///
    /// The chunk's own counts (passed, skipped) are written with its transaction but merged into
    /// the tally only once the commit is confirmed; `Progress` calls made inside `work` go to the
    /// tally and are taken back by a [`ChunkGuard`] when the chunk doesn't commit, including when
    /// this future is dropped (a timeout) or unwinds (a panic).
    async fn fenced<M, R>(
        &self,
        ids: Vec<String>,
        work: impl AsyncFnOnce(Vec<M>) -> BackroomResult<R> + Send,
    ) -> BackroomResult<Option<R>>
    where
        M: laravel::model::Model,
        R: Send,
    {
        if self.lost.load(Ordering::SeqCst) {
            return Err(BackroomError::RunLost);
        }
        let _gate = self.gate.lock().await;
        self.reload_board().await?;
        let committing = AtomicBool::new(false);
        let mut guard = ChunkGuard {
            handle: self,
            saved: Some(self.with_tally(|tally| tally.board.clone())),
            committing: &committing,
        };
        let slot = Mutex::new(Some(work));
        let started = AtomicBool::new(false);
        let written: Mutex<Option<Written>> = Mutex::new(None);
        let output: Mutex<Option<R>> = Mutex::new(None);
        let mut attempts = 0;
        // `retry_busy` covers steps 1–3 only: once `work` started, an error ends the chunk.
        let result = loop {
            attempts += 1;
            let result = transaction(Some(None), async || {
                let (rows, passed, skips, check) = self.fence::<M>(&ids).await?;
                let work = slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                    .ok_or_else(|| BackroomError::Internal("a chunk's work ran twice".into()))?;
                started.store(true, Ordering::SeqCst);
                if !rows.is_empty() {
                    let produced = work(rows).await?;
                    *output.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(produced);
                }
                // Each row of the chunk still present keeps its tenant and its links.
                if let Some((snapshot, ctx)) = &check {
                    let res = self.rt.resource(&self.slug).ok_or(BackroomError::NotFound)?;
                    snapshot.verify(&self.rt, ctx, res.as_ref()).await?;
                }
                // 5. The chunk's progress commits with its writes; the tally takes it once the
                // commit is confirmed.
                let passed = i64::try_from(passed).unwrap_or(i64::MAX);
                let (board, flushed) = self.with_tally(|tally| {
                    let mut board = tally.board.clone();
                    board.add_chunk(passed, &skips);
                    (board, tally.flushed.clone())
                });
                if !write_board(self.rt.id(), &self.run_id, self.attempt, &board, &flushed).await? {
                    return Err(BackroomError::RunLost);
                }
                *written.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(Written { board, passed, skips });
                // From here until the transaction returns, whether it committed is unknown.
                committing.store(true, Ordering::SeqCst);
                #[cfg(feature = "testing")]
                crate::testing::chunk_fault(true)?;
                Ok(())
            })
            .await;
            if matches!(result, Err(BackroomError::Busy)) && !started.load(Ordering::SeqCst) && attempts < 3 {
                continue;
            }
            break result;
        };
        match result {
            Ok(()) => {}
            Err(BackroomError::AfterCommit(message)) => {
                // The commit happened: the chunk counts, its progress is on the row.
                tracing::error!(run = %self.run_id, error = %message, "backroom: a chunk's after-commit work failed; the chunk committed");
            }
            Err(error) => {
                if committing.load(Ordering::SeqCst) {
                    // The COMMIT itself failed: it may or may not have happened, so the guard
                    // marks the run interrupted and its end keeps the row's counts.
                    drop(guard);
                } else {
                    // Rolled back: drop the chunk's progress, and any reported inside it.
                    guard.restore();
                }
                if matches!(error, BackroomError::RunLost) {
                    self.lost.store(true, Ordering::SeqCst);
                }
                return Err(error);
            }
        }
        // Committed: publish the chunk's progress.
        guard.disarm();
        if let Some(chunk) = written.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
            self.with_tally(|tally| {
                // A key skipped by the fence was checked too, even if work never saw it.
                if !tally.unfenced.is_empty() {
                    for id in &ids {
                        tally.unfenced.remove(id);
                    }
                }
                tally.board.add_chunk(chunk.passed, &chunk.skips);
                tally.flushed = chunk.board;
                tally.last_flush = Some(Instant::now());
            });
        }
        Ok(output.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// The fence around one chunk of import rows, in one root transaction on the default
    /// connection that `work` runs in. Unlike [`fenced`](Self::fenced) there are no targets (the
    /// kernel checks each row it writes), the requester must still hold every op of `ops`, and a
    /// `Busy` chunk is retried whole, up to 3 attempts, while its COMMIT was never sent: `work` is
    /// called again with a fresh [`ChunkAudit`], so it must hold everything it needs (the rows are
    /// decoded before the first attempt). The rows' hooks run again with it.
    ///
    /// The chunk's denied rows are written inside it, after `work`; when it rolls back and isn't
    /// retried, they are written once more outside it, marked `"chunk": "rolled_back"`.
    pub(crate) async fn fenced_rows<'w, R: Send>(
        &self,
        ops: &[crate::security::Op],
        work: impl Fn(AdminContext, ChunkAudit) -> futures::future::BoxFuture<'w, BackroomResult<RowsChunk<R>>>
        + Send
        + Sync,
    ) -> Result<R, ChunkFailure> {
        let fail = |error| ChunkFailure {
            error,
            committing: false,
        };
        if self.lost.load(Ordering::SeqCst) {
            return Err(fail(BackroomError::RunLost));
        }
        let _gate = self.gate.lock().await;
        self.reload_board().await.map_err(fail)?;
        let mut attempts = 0;
        loop {
            attempts += 1;
            let committing = AtomicBool::new(false);
            let mut guard = ChunkGuard {
                handle: self,
                saved: Some(self.with_tally(|tally| tally.board.clone())),
                committing: &committing,
            };
            let written: Mutex<Option<(Board, i64, i64, i64)>> = Mutex::new(None);
            let output: Mutex<Option<R>> = Mutex::new(None);
            let denied: Mutex<Option<(AdminContext, Vec<AuditEntry>)>> = Mutex::new(None);
            let result = db::transaction(async |tx: &mut db::Transaction<'_>| {
                // The first statement: on MySQL it commits whatever ran before it.
                enforce::read_committed(tx).await?;
                let work = async {
                    let ctx = self.fence_rows(ops).await?;
                    let audit = ChunkAudit::default();
                    let chunk = work(ctx.clone(), audit.clone()).await;
                    // Kept for a rollback that isn't retried, whatever `work` answered.
                    let entries = audit.take();
                    *denied.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((ctx.clone(), entries.clone()));
                    let chunk = chunk?;
                    for entry in entries {
                        audit::record(&ctx, entry).await?;
                    }
                    let (board, flushed) = self.with_tally(|tally| {
                        let mut board = tally.board.clone();
                        board.done += chunk.done;
                        board.skipped += chunk.skipped;
                        board.failed += chunk.failed;
                        (board, tally.flushed.clone())
                    });
                    if !write_board(self.rt.id(), &self.run_id, self.attempt, &board, &flushed).await? {
                        return Err(BackroomError::RunLost);
                    }
                    *written.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((board, chunk.done, chunk.skipped, chunk.failed));
                    *output.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(chunk.value);
                    // From here until the transaction returns, whether it committed is unknown.
                    committing.store(true, Ordering::SeqCst);
                    #[cfg(feature = "testing")]
                    crate::testing::import_point(crate::testing::ImportPoint::Committing).await?;
                    Ok(())
                };
                Box::pin(work).await.map_err(BackroomError::into_laravel)
            })
            .await
            .map_err(BackroomError::from_laravel);
            match result {
                Ok(()) => {}
                Err(BackroomError::AfterCommit(message)) => {
                    tracing::error!(run = %self.run_id, error = %message, "backroom: an import chunk's after-commit work failed; the chunk committed");
                }
                Err(error) => {
                    let unknown = committing.load(Ordering::SeqCst);
                    if unknown {
                        drop(guard);
                    } else {
                        guard.restore();
                    }
                    if matches!(error, BackroomError::RunLost) {
                        self.lost.store(true, Ordering::SeqCst);
                        return Err(fail(error));
                    }
                    if matches!(error, BackroomError::Busy) && !unknown && attempts < 3 {
                        #[cfg(feature = "testing")]
                        crate::testing::import_point(crate::testing::ImportPoint::ChunkRetry)
                            .await
                            .map_err(fail)?;
                        continue;
                    }
                    if !unknown {
                        let collected = denied.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if let Some((ctx, collected)) = collected {
                            rolled_back(&ctx, collected).await;
                        }
                    }
                    return Err(ChunkFailure {
                        error,
                        committing: unknown,
                    });
                }
            }
            guard.disarm();
            if let Some((board, done, skipped, failed)) =
                written.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                self.with_tally(|tally| {
                    tally.board.done += done;
                    tally.board.skipped += skipped;
                    tally.board.failed += failed;
                    tally.flushed = board;
                    tally.last_flush = Some(Instant::now());
                });
            }
            return output
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .ok_or_else(|| fail(BackroomError::Internal("an import chunk answered nothing".into())));
        }
    }

    /// The fence of a chunk of import rows: ownership and cancellation, then the requester as
    /// they are now, still allowed to run the action and to do every op of the import's mode.
    async fn fence_rows(&self, ops: &[crate::security::Op]) -> BackroomResult<AdminContext> {
        if self.stop_reason().is_some() {
            return Err(BackroomError::Cancelled);
        }
        let owned = crate::storage::update_matched(
            TABLE,
            || {
                col("id").eq(self.run_id.clone())
                    & col("panel").eq(self.rt.id().to_owned())
                    & col("status").eq("running")
                    & col("attempt").eq(self.attempt)
                    & col("cancel_requested_at").is_null()
            },
            values! { heartbeat_at: crate::clock::timestamp() },
        )
        .await?;
        if !owned {
            return Err(self.why_stopped().await?);
        }
        let authorized = self.authorized().await?;
        for op in ops {
            match enforce::authorize(authorized.res, &authorized.ctx, op.clone()).await {
                Ok(_) => {}
                Err(error) if error.is_forbidden() || matches!(error, BackroomError::NotFound) => {
                    return Err(self.stopped(msg!("refusal.requester_unauthorized")));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(authorized.ctx)
    }

    /// Fence steps 1–3: ownership and cancellation, authorization, and the targets under row
    /// locks. Returns the rows that passed (typed), how many, and the skips.
    async fn fence<M: laravel::model::Model>(
        &self,
        ids: &[String],
    ) -> BackroomResult<(
        Vec<M>,
        usize,
        Vec<SkippedTarget>,
        Option<(crate::tenancy::Snapshot, AdminContext)>,
    )> {
        // A stop found earlier (a refused requester or grant) holds for every later chunk, even
        // when the body went on after the refusal.
        if self.stop_reason().is_some() {
            return Err(BackroomError::Cancelled);
        }
        // 1. Ownership and cancellation; the update also takes the run row's lock.
        let owned = crate::storage::update_matched(
            TABLE,
            || {
                col("id").eq(self.run_id.clone())
                    & col("panel").eq(self.rt.id().to_owned())
                    & col("status").eq("running")
                    & col("attempt").eq(self.attempt)
                    & col("cancel_requested_at").is_null()
            },
            values! { heartbeat_at: crate::clock::timestamp() },
        )
        .await?;
        if !owned {
            return Err(self.why_stopped().await?);
        }
        // 2. Authorization, as the requester now.
        let authorized = self.authorized().await?;
        let (res, action, ctx) = (authorized.res, authorized.action, &authorized.ctx);
        // 3. The targets, locked, under the live predicate.
        let scope = approvals::target_scope(res, ctx, authorized.scope.clone()).await?;
        let mut rows = res.store().get_many(ctx, ids, scope.clone(), true).await?;
        let mut frozen = None;
        let gone = match &self.query {
            // All matching: the locked rows must still be members of the frozen query in the
            // requester's current `List` scope.
            Some(stored) => {
                let listed = match frozen_query(&self.rt, res, ctx, stored).await {
                    Ok(listed) => listed,
                    Err(error) if error.is_forbidden() => {
                        return Err(self.stopped(msg!("refusal.requester_unauthorized")));
                    }
                    Err(error) => return Err(error),
                };
                let present: Vec<String> = ids
                    .iter()
                    .zip(&rows)
                    .filter(|(_, row)| row.is_some())
                    .map(|(id, _)| id.clone())
                    .collect();
                let members = approvals::members_of(res, &listed, scope.clone(), &present).await?;
                for (id, row) in ids.iter().zip(rows.iter_mut()) {
                    if !members.contains(id) {
                        *row = None;
                    }
                }
                frozen = Some(listed);
                approvals::NO_LONGER_MATCHES
            }
            None => NO_LONGER_IN_SCOPE,
        };
        let mut passed = Vec::new();
        let mut skips = Vec::new();
        for (id, row) in ids.iter().zip(rows) {
            match skip_of(res, action, ctx, self.target_hashes.as_ref(), id, row.as_ref(), gone) {
                Some(skip) => skips.push(skip),
                None => passed.push(id.clone()),
            }
        }
        if passed.is_empty() {
            return Ok((Vec::new(), 0, skips, None));
        }
        let snapshot = crate::tenancy::Snapshot::take(&self.rt, ctx, res, &passed).await?;
        let moved = Box::pin(crate::transitions::guard_each(
            &self.rt,
            res,
            action.name(),
            ctx,
            &mut passed,
            &mut skips,
        ))
        .await?;
        let checked = if moved {
            #[cfg(feature = "testing")]
            {
                crate::testing::after_move_point().await;
                crate::testing::chunk_fault(false)?;
            }
            crate::transitions::pinned()
        } else {
            let mut checked = res
                .store()
                .checked_targets(ctx, &passed, scope)
                .await?
                .ok_or_else(|| BackroomError::Internal("a queued action's store has no typed targets".into()))?;
            checked.lock = true;
            if let Some(listed) = &frozen {
                approvals::narrow_to_query(res, listed, &mut checked)?;
            }
            checked
        };
        let keys = passed
            .iter()
            .map(|id| crate::model_store::parse_key::<M::Key>(id))
            .collect::<Result<Vec<_>, _>>()?;
        let models = checked.load::<M>(&keys).await?;
        if moved {
            crate::transitions::verify_keys(&keys, &models)?;
        }
        let count = models.len();
        Ok((models, count, skips, Some((snapshot, ctx.clone()))))
    }
}

/// Writes a rolled-back chunk's denied rows, each marked `"chunk": "rolled_back"`, in their own
/// transaction. A failure is logged: the run's end is already decided.
async fn rolled_back(ctx: &AdminContext, collected: Vec<AuditEntry>) {
    if collected.is_empty() {
        return;
    }
    let written = transaction(Some(None), async || {
        for mut entry in collected {
            let mut after = match entry.after.take() {
                Some(Value::Object(after)) => after,
                _ => serde_json::Map::new(),
            };
            after.insert("chunk".to_owned(), json!("rolled_back"));
            entry.after = Some(Value::Object(after));
            audit::record(ctx, entry).await?;
        }
        Ok(())
    })
    .await;
    if let Err(error) = written {
        tracing::warn!(error = %error, "backroom: a rolled-back import chunk's denied rows couldn't be written");
    }
}

struct Authorized<'a> {
    ctx: AdminContext,
    res: &'a dyn ErasedResource,
    action: &'a dyn ErasedAction,
    scope: Option<crate::security::FilterExpr>,
}

/// `apply` / `run` on checked targets: in a queued body, the chunk fence around `work`; in a
/// direct action, `work` on the locked rows inside the action's transaction. `work` gets the rows
/// that passed and isn't called when none did.
pub(crate) async fn checked_write<M, R>(
    checked: &CheckedTargets,
    ids: Vec<String>,
    work: impl AsyncFnOnce(Vec<M>) -> BackroomResult<R> + Send,
) -> BackroomResult<Option<R>>
where
    M: laravel::model::Model,
    R: Send,
{
    match checked.run.clone() {
        Some(handle) => handle.fenced(ids, work).await,
        None => {
            let keys = ids
                .iter()
                .map(|id| crate::model_store::parse_key::<M::Key>(id))
                .collect::<Result<Vec<_>, _>>()?;
            let rows = checked.load::<M>(&keys).await?;
            if rows.is_empty() {
                return Ok(None);
            }
            work(rows).await.map(Some)
        }
    }
}

/// A queued body's progress: buffered in memory, flushed at most once a second by
/// [`checkpoint`](Self::checkpoint), every 5 s by a heartbeat, and with each chunk's commit.
///
/// A body that blocks its thread for over a minute looks like a dead worker: run blocking steps
/// in `laravel::task::spawn_blocking`.
#[derive(Clone)]
pub struct Progress(Arc<RunHandle>);

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Progress").field(&self.0.run_id).finish()
    }
}

impl Progress {
    pub(crate) fn of(handle: &Arc<RunHandle>) -> Self {
        Self(Arc::clone(handle))
    }

    /// How many targets the body works through.
    pub fn total(&self, n: usize) {
        self.0
            .with_tally(|tally| tally.board.total = Some(i64::try_from(n).unwrap_or(i64::MAX)));
    }

    /// `n` more targets done.
    pub fn advance(&self, n: usize) {
        self.0
            .with_tally(|tally| tally.board.done += i64::try_from(n).unwrap_or(i64::MAX));
    }

    /// Target `id` done (a count only).
    pub fn done(&self, id: impl std::fmt::Display) {
        let _ = id;
        self.advance(1);
    }

    /// Target `id` failed because of `reason` (at most 200 characters; shown only to the
    /// entitled requester).
    pub fn failed(&self, id: impl std::fmt::Display, reason: impl Into<String>) {
        let reason = clip(&reason.into());
        self.0.with_tally(|tally| {
            tally.board.failed += 1;
            tally.board.outcomes.fail(id.to_string(), Some(reason));
        });
    }

    /// A note shown on the run (at most 200 characters; the latest wins).
    pub fn note(&self, text: impl Into<String>) {
        let text = clip(&text.into());
        self.0.with_tally(|tally| tally.board.note = Some(text));
    }

    /// The counts so far, as a key-value widget (for `ActionResponse::view`).
    pub fn summary(&self) -> crate::data::KeyValueData {
        let board = self.0.with_tally(|tally| tally.board.clone());
        let mut summary = crate::data::KeyValueData::new();
        if let Some(total) = board.total {
            summary = summary.entry("Total", total, None);
        }
        summary
            .entry("Done", board.done, None)
            .entry("Failed", board.failed, None)
            .entry("Skipped", board.skipped, None)
    }

    /// Flushes the buffer (at most once a second) and says whether to go on: `Cancelled` when
    /// the run was cancelled or its requester is no longer authorized (checked at most every
    /// 5 s), `RunLost` when this worker no longer owns the run.
    ///
    /// # Errors
    ///
    /// `Cancelled`, `RunLost`, or the database's error.
    pub async fn checkpoint(&self) -> Result<(), BackroomError> {
        let handle = &self.0;
        if handle.lost.load(Ordering::SeqCst) {
            return Err(BackroomError::RunLost);
        }
        if handle.stop_reason().is_some() {
            return Err(BackroomError::Cancelled);
        }
        let (flush_due, auth_due) = handle.with_tally(|tally| {
            (
                tally.last_flush.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)),
                tally.last_auth.is_none_or(|at| at.elapsed() >= HEARTBEAT),
            )
        });
        if flush_due {
            if let Some(_gate) = handle.gate.try_lock() {
                handle.flush().await?;
            }
            let run = find_on_primary(handle.rt.id(), &handle.run_id).await?;
            match run {
                Some(run) if run.status == RunStatus::Running && run.attempt == handle.attempt => {
                    if run.cancel_requested_at.is_some() {
                        return Err(handle.stopped(msg!("run.error.cancelled")));
                    }
                }
                _ => return Err(handle.mark_lost()),
            }
        }
        if auth_due {
            handle.authorized().await?;
            handle.with_tally(|tally| tally.last_auth = Some(Instant::now()));
        }
        Ok(())
    }
}

/// How a run ends.
pub(crate) struct Terminal {
    status: RunStatus,
    result: Option<String>,
    error: Option<RunError>,
    cancelled_by: Option<Actor>,
}

impl Terminal {
    fn error(status: RunStatus, code: &str, message: Text) -> Self {
        let key = message.key().cloned();
        Self {
            status,
            result: None,
            error: Some(RunError {
                code: code.to_owned(),
                key: key.as_ref().map(|key| key.key.to_owned()),
                params: key.map(|key| serde_json::to_value(key.params).unwrap_or_default()),
                message: Some(message.into()),
            }),
            cancelled_by: None,
        }
    }
}
