//! The demo's test apps: `app::testing`'s, with the wire contract installed, so every reply of the
//! admin API is checked against `backroom-contract` as the crate's own tests' replies are. A test
//! takes its app from here (`#[laravel::test(app = crate::common::create)]`), never from
//! `app::testing` directly.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    backroom_test_support::with_wire_contract(app::testing::configure())
}
