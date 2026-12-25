//! The backroom demo application.

pub mod admin;
pub mod app;
pub mod assets;
#[cfg(feature = "ai")]
pub mod assistant;
pub mod bench;
pub mod console;
pub mod http;
pub mod latency;
pub mod models;
pub mod portal;
pub mod reset;
pub mod testing;

#[path = "../database/seeders/mod.rs"]
pub mod seeders;

pub use app::configure;
