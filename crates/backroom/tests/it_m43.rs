//! Inline child rows: `f.inline_related`, its boot rules, the write inside the parent's
//! locked attempt, its reads and surfaces, and the races it must survive.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m43_fixtures.rs"]
pub mod m43_fixtures;
#[path = "it/m43_inline_boot.rs"]
pub mod m43_inline_boot;
#[path = "it/m43_inline_races.rs"]
pub mod m43_inline_races;
#[path = "it/m43_inline_security.rs"]
pub mod m43_inline_security;
#[path = "it/m43_inline_surfaces.rs"]
pub mod m43_inline_surfaces;
#[path = "it/m43_inline_tenancy.rs"]
pub mod m43_inline_tenancy;
#[path = "it/m43_inline_writes.rs"]
pub mod m43_inline_writes;
