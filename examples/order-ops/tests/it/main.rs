//! The showcase's integration tests, in one binary, on whichever database
//! `BACKROOM_TEST_DATABASE_URL` names (in-memory SQLite without it).

// `pub`, so a module's `pub` helpers stay exempt from the dead-code lint.
pub mod agent;
pub mod common;
pub mod compat;
pub mod exercise;
pub mod extensions;
pub mod files;
pub mod golden;
pub mod public_api;
pub mod races;
pub mod replies;
pub mod screens;
pub mod seed;
pub mod server_values;
pub mod totals;
pub mod transitions;
pub mod validation;
