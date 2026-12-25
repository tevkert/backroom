//! The application: migrations, the panel, a session guard, the CSP middleware and the login
//! routes.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel::model;

use crate::models::User;

laravel::db::migrations!(fn migrations = "database/migrations");

/// Which extension modules the panel serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Extensions {
    /// `extensions/ops/`, as the app ships them.
    #[default]
    Current,
    /// The recorded copies under `compat/` and the two legacy field elements, for the
    /// compatibility checks.
    #[cfg(feature = "compat")]
    Frozen,
}

impl Extensions {
    /// The mode `ORDER_OPS_EXTENSIONS` names (`current` when it is unset or empty).
    ///
    /// # Errors
    ///
    /// Any other value, or `frozen` in a build without the `compat` feature.
    pub fn from_env(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("").trim() {
            "" | "current" => Ok(Self::Current),
            #[cfg(feature = "compat")]
            "frozen" => Ok(Self::Frozen),
            #[cfg(not(feature = "compat"))]
            "frozen" => Err("ORDER_OPS_EXTENSIONS=frozen needs a build with `--features compat`".to_owned()),
            other => Err(format!("ORDER_OPS_EXTENSIONS is `current` or `frozen`, not `{other}`")),
        }
    }
}

/// The application with the extension modules it ships.
pub fn configure() -> ApplicationBuilder {
    configure_with(Extensions::Current)
}

/// The application serving `extensions`.
pub fn configure_with(extensions: Extensions) -> ApplicationBuilder {
    configure_mode(extensions, false)
}

/// Enable the native-screen fixtures only in the isolated browser run.
pub fn configure_mode(extensions: Extensions, native: bool) -> ApplicationBuilder {
    Application::configure()
        .with_config(|config, env| {
            config.set(crate::console::Demo {
                reset_idle_minutes: env.get::<u64>("DEMO_RESET_IDLE_MINUTES").unwrap_or(0),
            });
        })
        .with_migrations(migrations())
        // laravel finds `#[command]` functions and seeders by itself only in a crate named `app`;
        // an application with its own crate name registers its own.
        .with_commands(move |commands, _| {
            if native {
                commands.add::<crate::native::Fixtures>();
            }
            commands.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_seeders(|seeders, _| {
            seeders.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_providers(move |providers| {
            let panel = crate::admin::panel(extensions);
            providers.add(if native { crate::native::panel(panel) } else { panel });
        })
        .with_auth(|auth, _| {
            auth.discover(env!("CARGO_CRATE_NAME"));
            auth.session::<model::Users<User>>();
        })
        .with_middleware(|middleware, _| {
            middleware.append(crate::reset::idle_reset);
            middleware.append(crate::csp::strict_policy);
        })
        .with_routing(|routing, _| {
            routing.web(crate::http::web);
        })
}
