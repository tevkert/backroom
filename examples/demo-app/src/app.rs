use laravel::Application;
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::model;

use crate::models::User;

laravel::db::migrations!(fn migrations = "database/migrations");

/// The Russian of Laravel's own messages, in the program: the hosted demo starts outside this directory.
struct Texts;

impl ServiceProvider for Texts {
    fn register(&self, app: &mut Registrar) {
        app.translations(laravel::embed!("lang"));
    }
}

/// The demo application: migrations, the backroom panel, a session guard, and the login routes.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(Texts);
            providers.add(crate::admin::panel());
            // The customer portal at /portal.
            providers.add(crate::portal::panel());
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_middleware(|middleware, _| {
            middleware.append(crate::reset::idle_reset);
            middleware.append(crate::latency::slow_lists);
        })
        .with_routing(|routing, _| {
            routing.web(crate::http::web);
        })
}
