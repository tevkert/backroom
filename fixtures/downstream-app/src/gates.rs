//! Places where a body stops so a test can interrupt it there. Each gate is inert until a test
//! arms it.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use tokio::sync::Notify;

/// One stopping place: armed by a test, it parks the body for good once the body has passed it
/// `after` times, and tells the test it got there.
pub struct Gate {
    armed: AtomicBool,
    after: AtomicU32,
    passed: AtomicU32,
    reached: Notify,
}

impl Gate {
    fn new() -> Self {
        Self {
            armed: AtomicBool::new(false),
            after: AtomicU32::new(0),
            passed: AtomicU32::new(0),
            reached: Notify::new(),
        }
    }

    /// Parks the body the next time it gets here.
    pub fn arm(&self) {
        self.arm_after(0);
    }

    /// Lets the body pass `passes` times, then parks it.
    pub fn arm_after(&self, passes: u32) {
        self.passed.store(0, Ordering::SeqCst);
        self.after.store(passes, Ordering::SeqCst);
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Lets every body through again.
    pub fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    /// Waits until a body is parked here.
    pub async fn reached(&self) {
        self.reached.notified().await;
    }

    /// The body's side: returns at once unless the gate is armed and its passes are used up;
    /// then it tells the test and never returns (the test aborts the task).
    pub async fn here(&self) {
        if !self.armed.load(Ordering::SeqCst) {
            return;
        }
        if self.passed.fetch_add(1, Ordering::SeqCst) < self.after.load(Ordering::SeqCst) {
            return;
        }
        self.armed.store(false, Ordering::SeqCst);
        self.reached.notify_one();
        std::future::pending::<()>().await;
    }
}

/// In `rebuild_routes`, after its first chunk committed.
pub static ROUTES: LazyLock<Gate> = LazyLock::new(Gate::new);

/// In the shipments' `before_save`, for an import's rows.
pub static IMPORT: LazyLock<Gate> = LazyLock::new(Gate::new);
