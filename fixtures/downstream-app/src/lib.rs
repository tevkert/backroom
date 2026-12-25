//! A downstream app on backroom's public API: shipments, carriers, tags and notes behind one
//! panel. Its tests check that a backroom release still builds and runs it (`tests/smoke.rs`),
//! and that the previous release's state upgrades (`tests/state.rs`).

pub mod admin;
pub mod gates;
pub mod headless;
pub mod models;
pub mod store;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::model;

use crate::models::User;

laravel::db::migrations!(fn migrations = "database/migrations");

/// The application: its migrations, the panel and a session guard.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(admin::panel());
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
}

/// An application with the operations panel alone: no web path, so no session guard either.
pub fn configure_headless() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(headless::operations_panel());
        })
}
