//! backroom's clock: `laravel::now()`, unless a `testing` build moved it for the current task with
//! [`backroom::testing::travel_to`](crate::testing::travel_to).
//!
//! It moves backroom's own timestamps (audit rows, approvals and their expiry, tokens and their
//! expiry, soft deletes), never the host models' `created_at` / `updated_at`, which laravel stamps.

use laravel::time::{Timestamp, ZonedDateTime};

/// The current time for backroom's records.
pub(crate) fn now() -> ZonedDateTime {
    let now = laravel::now();
    #[cfg(feature = "testing")]
    if let Some(offset) = crate::testing::offset() {
        return now.checked_add(offset).unwrap_or(now);
    }
    now
}

/// [`now`] as a timestamp.
pub(crate) fn timestamp() -> Timestamp {
    now().timestamp()
}
