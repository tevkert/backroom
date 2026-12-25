//! Order Operations: a backroom app where sales compose orders, dispatchers move them on a board,
//! and a supervisor approves what an agent or a dispatcher asks for.

pub mod admin;
pub mod app;
pub mod assets;
#[cfg(feature = "compat")]
pub mod compat;
pub mod console;
pub mod csp;
pub mod http;
pub mod models;
mod native;
pub mod reset;
pub mod transitions;

#[path = "../database/seeders/mod.rs"]
pub mod seeders;

pub use app::{Extensions, configure, configure_with};
