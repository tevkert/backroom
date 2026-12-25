//! Scratch databases for tests that commit: races, workers, named connections, DDL
//! and modules with their own migrations, which `refresh_database`'s rolled-back copies can't hold.
//!
//! - SQLite: a fresh file `brs_<run>_<n>.sqlite` in the temp directory.
//! - PostgreSQL and MySQL: a database `brs_<run>_<n>` on the server [`super::database_url`]
//!   names. `<run>` is 8 hex characters that also name a lock file in the temp directory holding
//!   this process's pid; at the start of a run, scratch databases (and SQLite files) whose run's
//!   pid is dead are dropped. Databases with no lock file here are kept: another host's run may own them.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use laravel::Application;
use laravel::config::database::{ConnectionConfig, Database as DatabaseConfig};
use laravel::db::{AssertSqlSafe, Connection, DatabaseManager, Driver};

use super::{database_url, driver};

/// Opens an on-demand connection to `url`, outside any application pool.
pub fn connect(url: &str) -> Connection {
    connect_config(ConnectionConfig::new(url))
}

/// Opens an on-demand connection from `config`, outside any application pool.
pub fn connect_config(config: ConnectionConfig) -> Connection {
    DatabaseManager::new(&DatabaseConfig::default(), ".")
        .connect(config)
        .expect("on-demand connection")
}

/// A scratch database: [`url`](Self::url) for the app, [`drop`](Self::drop) when done.
pub struct Scratch {
    url: String,
    place: Place,
}

enum Place {
    File(PathBuf),
    Server(String),
}

impl Scratch {
    /// The database URL to configure the app with.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The URL, with the database left for the next run's sweep: for an app builder that can't
    /// hand the handle back (a `#[laravel::test(app = …)]` factory).
    pub fn leave(self) -> String {
        self.url
    }

    /// Runs `statements` on this database before any app connects to it. A test's pools pin every
    /// connection in a transaction, and MySQL's DDL commits it, so a test's own tables on a
    /// scratch database are made here, not inside the test.
    pub fn with_sql(self, statements: Vec<String>) -> Self {
        let url = self.url.clone();
        on_own_thread(async move {
            let connection = connect(&url);
            for sql in statements {
                connection
                    .query(AssertSqlSafe(sql))
                    .unprepared()
                    .await
                    .expect("scratch SQL");
            }
            connection.close().await;
        });
        self
    }

    /// Removes the database (or file) of an app that never booted: dropped first by the caller,
    /// since its scope would try to boot it again.
    pub async fn discard(self) {
        match self.place {
            Place::File(path) => {
                for suffix in ["", "-wal", "-shm", "-journal"] {
                    let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
                }
            }
            Place::Server(name) => drop_database(&name).await,
        }
    }

    /// Closes `app`'s connections, then removes the database (or file).
    pub async fn drop(self, app: Application) {
        let closed: laravel::Result<()> = app
            .scope(async || {
                laravel::db::default_connection()?.close().await;
                Ok(())
            })
            .await;
        drop(closed);
        drop(app);
        match self.place {
            Place::File(path) => {
                for suffix in ["", "-wal", "-shm", "-journal"] {
                    let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
                }
            }
            Place::Server(name) => drop_database(&name).await,
        }
    }
}

/// A fresh, empty scratch database on the test database's server (or a SQLite file). Sync, so a
/// `#[laravel::test(app = …)]` builder can call it: the server work runs on its own thread. A
/// database never passed to [`Scratch::drop`] is dropped by the next run's sweep.
pub fn scratch() -> Scratch {
    made(true)
}

/// A scratch database's name and URL with nothing created yet, as on a fresh install before
/// `migrate` (which creates it). [`Scratch::drop`] removes it if something did.
pub fn unborn() -> Scratch {
    made(false)
}

fn made(create: bool) -> Scratch {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let run = run();
    match driver() {
        Driver::Sqlite => {
            on_own_thread(sweep_once());
            let path = std::env::temp_dir().join(format!("brs_{run}_{n}.sqlite"));
            let _ = std::fs::remove_file(&path);
            Scratch {
                url: format!("sqlite://{}?mode=rwc", path.display()),
                place: Place::File(path),
            }
        }
        _ => {
            let name = format!("brs_{run}_{n}");
            let sql = format!("CREATE DATABASE {}", quoted(&name));
            on_own_thread(async move {
                sweep_once().await;
                if create {
                    execute(&sql).await;
                }
            });
            Scratch {
                url: with_database(&database_url(), &name),
                place: Place::Server(name),
            }
        }
    }
}

/// Runs `work` to completion on a thread with its own runtime (callable inside or outside one).
fn on_own_thread(work: impl std::future::Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(work);
    })
    .join()
    .expect("scratch database");
}

/// This run's id, with its lock file written on first use.
fn run() -> &'static str {
    static RUN: OnceLock<String> = OnceLock::new();
    RUN.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let run = format!("{:08x}", std::process::id().rotate_left(16) ^ nanos);
        let _ = std::fs::write(lock_file(&run), std::process::id().to_string());
        run
    })
}

fn lock_file(run: &str) -> PathBuf {
    std::env::temp_dir().join(format!("brs_{run}.pid"))
}

/// Drops the scratch databases of runs on this host whose process is gone (once per process).
async fn sweep_once() {
    static SWEPT: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    SWEPT
        .get_or_init(|| async {
            // A `ps` without `-p` would call every run dead: sweep nothing then.
            if !alive(&std::process::id().to_string()) {
                return;
            }
            let mut dead = Vec::new();
            for name in scratch_databases().await {
                let Some(run) = name.strip_prefix("brs_").and_then(|rest| rest.split('_').next()) else {
                    continue;
                };
                if run == self::run() {
                    continue;
                }
                let Ok(pid) = std::fs::read_to_string(lock_file(run)) else {
                    continue; // no record here: another host's run may own it
                };
                if !alive(pid.trim()) {
                    if driver() == Driver::Sqlite {
                        let _ = std::fs::remove_file(std::env::temp_dir().join(&name));
                    } else {
                        drop_database(&name).await;
                    }
                    dead.push(run.to_owned());
                }
            }
            for run in dead {
                let _ = std::fs::remove_file(lock_file(&run));
            }
        })
        .await;
}

/// Whether process `pid` exists, whoever owns it: `ps -p`, not `kill -0`, which also fails for
/// another user's live process.
fn alive(pid: &str) -> bool {
    std::process::Command::new("ps")
        .args(["-p", pid])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_or(true, |status| status.success())
}

/// The scratch databases on the server, or the scratch files (with their `-wal` and `-shm`) in
/// the temp directory.
async fn scratch_databases() -> Vec<String> {
    if driver() == Driver::Sqlite {
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return Vec::new();
        };
        return entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with("brs_") && name.contains(".sqlite"))
            .collect();
    }
    let sql = match driver() {
        Driver::Postgres => "SELECT datname FROM pg_database WHERE datname LIKE 'brs\\_%'",
        _ => "SELECT schema_name FROM information_schema.schemata WHERE schema_name LIKE 'brs\\_%'",
    };
    let connection = connect(&server_url());
    let rows = connection.query(sql).select().await.expect("list");
    let names = rows.iter().map(|row| row.try_get::<String>(0).expect("name")).collect();
    connection.close().await;
    names
}

async fn drop_database(name: &str) {
    let sql = match driver() {
        Driver::Postgres => format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", quoted(name)),
        _ => format!("DROP DATABASE IF EXISTS {}", quoted(name)),
    };
    execute(&sql).await;
}

/// Runs `sql` on the server's maintenance database.
async fn execute(sql: &str) {
    let connection = connect(&server_url());
    connection
        .query(AssertSqlSafe(sql.to_owned()))
        .unprepared()
        .await
        .expect("scratch DDL");
    connection.close().await;
}

fn quoted(name: &str) -> String {
    match driver() {
        Driver::Postgres => format!("\"{name}\""),
        _ => format!("`{name}`"),
    }
}

/// The test URL on a database that always exists.
fn server_url() -> String {
    let maintenance = match driver() {
        Driver::Postgres => "postgres",
        _ => "information_schema",
    };
    with_database(&database_url(), maintenance)
}

/// `url` with its database name replaced by `name` (the query string kept).
fn with_database(url: &str, name: &str) -> String {
    let (base, query) = url
        .split_once('?')
        .map_or((url, None), |(base, query)| (base, Some(query)));
    let base = base.rsplit_once('/').map_or(base, |(server, _)| server);
    match query {
        Some(query) => format!("{base}/{name}?{query}"),
        None => format!("{base}/{name}"),
    }
}
