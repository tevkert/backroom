//! Agent guardrails: budgets, the circuit breaker and its clear.
pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m39_fixtures.rs"]
pub mod m39_fixtures;
#[path = "it/m43_fixtures.rs"]
pub mod m43_fixtures;
#[path = "it/m44_fixtures.rs"]
pub mod m44_fixtures;

#[path = "it/m72c_check.rs"]
pub mod m72c_check;
#[path = "it/m72c_guardrails.rs"]
pub mod m72c_guardrails;
#[path = "it/m72c_reservations.rs"]
pub mod m72c_reservations;
