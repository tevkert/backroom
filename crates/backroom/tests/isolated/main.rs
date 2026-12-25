//! Integration tests that need the process to themselves, so they don't run alongside the 670-odd
//! tests of `tests/it/` (cargo runs one test binary at a time). A test keeps its name
//! (`m13_race::some_test`).
//!
//! - `m13_race`: two lifecycle writes race on a scratch database with a real pool. On SQLite the
//!   loser's three immediate `BUSY` retries assume the winner commits quickly; under the load of the
//!   whole suite in one process the winner can still hold the write lock after the third, and the
//!   loser answers `503` instead of `404`.
//! - `m46_alloc`: counts allocations, which takes the whole process's global allocator (the count
//!   itself is per thread).
//! - `m49_boot_log`: reads the boot log through a subscriber set for its thread; a log callsite's
//!   interest is cached for the whole process, so another test reaching the same warning on
//!   another thread at that moment can leave the warning unseen.
//! - `m50_alloc`: measures the most memory a request holds, which takes the whole process's global
//!   allocator like `m46_alloc`.

pub(crate) use backroom_test_support as common;

// `pub`, as when each file was its own crate root (see `tests/it_*.rs`).
pub mod m13_race;
pub mod m46_alloc;
pub mod m49_boot_log;
pub mod m50_alloc;
