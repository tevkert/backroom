use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn create() -> Application {
    configure().create()
}

/// The database the demo's tests run on: `BACKROOM_TEST_DATABASE_URL` with `_demo`
/// after its database name (the crate's own tests borrow copies of the plain name), or in-memory
/// SQLite.
pub fn database_url() -> String {
    match std::env::var("BACKROOM_TEST_DATABASE_URL") {
        Ok(url) if !url.is_empty() => match url.split_once('?') {
            Some((base, query)) => format!("{base}_demo?{query}"),
            None => format!("{url}_demo"),
        },
        _ => "sqlite::memory:".to_owned(),
    }
}

/// Whether this run's database sorts nulls last in an ascending sort (PostgreSQL; SQLite and MySQL
/// put them first).
pub fn nulls_last() -> bool {
    database_url().starts_with("postgres")
}

pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_URL", "http://localhost"),
            ("DATABASE_URL", database_url().as_str()),
            ("SESSION_DRIVER", "memory"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("BCRYPT_ROUNDS", "4"),
            ("DEMO_LATENCY", "false"),
        ])
        .with_config(|config, _| {
            // The same connection settings as the crate's test builder. A MySQL test
            // connection reads committed rows (the panel's own preamble then has nothing to do
            // inside the test's open transaction), and a PostgreSQL lock wait fails in 5 s.
            let url = database_url();
            let init = if url.starts_with("mysql:") || url.starts_with("mariadb:") {
                "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED"
            } else if url.starts_with("postgres") {
                "SET lock_timeout = '5s'"
            } else {
                return;
            };
            let database = config.section_mut::<laravel::config::database::Database>();
            for connection in database.connections.values_mut() {
                *connection = connection.clone().initialize(init).max_connections(4);
            }
        })
        .refresh_database()
        .seed_once(crate::seeders::essentials)
}
