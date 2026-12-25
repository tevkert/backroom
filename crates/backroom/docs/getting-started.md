# Getting Started

Pick your path:

- **You have an app** that already signs people in: [An existing app](#an-existing-app). backroom uses your login and your user model.
- **You're starting from an empty directory:** [A new app](#a-new-app). Steps 1–5 build a complete app with its own sign-in page and a first admin you create on your machine.

## An existing app

backroom doesn't sign anyone in: your app's session guard and login routes do, and the panel admits whoever they signed in.

1. Add the dependencies from [step 1](#1-dependencies).
2. Derive `Admin` on the models the panel shows ([step 3](#3-derive-admin-on-models)).
3. Register the panel as in [step 4](#4-register-the-panel), next to your existing `.with_auth(..)`. `.roles_from(User::role)` names your user model's role column (or use `.actor_resolver(..)`), and `.admin_roles([..])` the roles that administer the panel. `.logout_path(..)` names your sign-out route, so the panel shows **Sign out**.
4. Mark your login page's handler `#[laravel::auth::page(login)]`, as [step 5](#5-sign-in) does, so a guest who opens `/admin` lands on it instead of getting a `401`. Laravel finds the mark by itself only in a library named `app`; for any other name, call `auth.discover(env!("CARGO_CRATE_NAME"))` in `.with_auth(..)`, as [step 4](#4-register-the-panel)'s `src/lib.rs` does.
5. Run `cargo run -- migrate`. backroom's tables (audit log, tokens, approvals, runs, notifications, files) come with the panel's provider, so a `migrate` before step 3 doesn't create them.

Then sign in with your app as someone whose role is in `.admin_roles([..])` and open `/admin`. Skip step 5's files: your app has its own.

## A new app

A complete app with one panel, on SQLite: copy each file below into a new directory, run the commands in step 2, create the first admin in step 5, and `cargo run -- serve`. For PostgreSQL or MySQL, use backroom's `database-postgres` or `database-mysql` feature instead of `database-sqlite`, and that database's URL in `DATABASE_URL`.

## 1. Dependencies

backroom pins `laravel-rust` to one exact version: your app depends on that same version (the `=`), and [upgrade.md](upgrade.md) says when an upgrade moves it.

```toml
# Cargo.toml
[package]
name = "my-app"
version = "0.1.0"
edition = "2024"

[dependencies]
backroom = { version = "0.5", features = ["database-sqlite"] }
laravel = { package = "laravel-rust", version = "=0.5.0" }
schemars = "1"
serde = { version = "1", features = ["derive"] }
```

## 2. Environment

```sh
# .env.example
APP_NAME="My app"
APP_ENV=local
APP_KEY=
APP_URL=http://127.0.0.1:8000
DATABASE_URL=sqlite://storage/app.sqlite?mode=rwc
SESSION_DRIVER=cookie
QUEUE_CONNECTION=sync
```

`APP_ENV=local` turns off the check that rejects requests for hosts other than `APP_URL`'s; a deployed app sets `APP_ENV=production` and its own `APP_URL`.

Once the files below are in place, create `.env` with a key, then the database (`backroom` ships its own tables: audit log, tokens, approvals, runs, notifications, files):

```sh
cp .env.example .env
mkdir -p storage
cargo run -- key:generate --force
cargo run -- migrate --force
```

## 3. Derive `Admin` on Models

Place `#[derive(Admin)]` **below** `#[model]`. Enum columns used in admin fields derive `laravel::Enum`, `serde::Serialize`, `serde::Deserialize`, and `schemars::JsonSchema`:

```rust
// src/models.rs
use backroom::prelude::*;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::time::Timestamp;

/// The people who sign in: the session guard's user, with the panel role they hold.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub role: String,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, laravel::Enum, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArticleStatus {
    Draft,
    InReview,
    Published,
}

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
    /// Markdown. Doc comments become field help text.
    pub body: String,
    pub status: ArticleStatus,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
```

Secrets (`PasswordHash`, `RememberToken`, `Encrypted`, and `#[serde(skip)]` / `#[serde(skip_serializing)]` fields) are automatically excluded from reads.

Their tables:

```rust
// database/migrations/2026_01_01_000001_create_users_table.rs
use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.string("password");
            table.string("role");
            table.remember_token();
            table.timestamps();
        })
        .await
}
```

```rust
// database/migrations/2026_01_01_000002_create_articles_table.rs
use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("articles", |table| {
            table.id();
            table.string("title");
            table.text("body");
            table.string("status");
            table.timestamps();
        })
        .await
}
```

## 4. Register the Panel

Configure `BackroomPanel` and add it as a service provider alongside a session guard:

```rust
// src/admin.rs
use backroom::prelude::*;

use crate::models::User;

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("admin")
        .brand("Acme Ops")
        .admin_roles(["admin"])
        .roles_from(User::role)             // map session user column to panel role
        .names_from(User::name)             // display human names in UI/audit
        .logout_path("/logout")             // the app's sign-out route (step 5)
        .discover(env!("CARGO_CRATE_NAME")) // register all #[derive(Admin)] models in this crate
}
```

```rust
// src/lib.rs
pub mod admin;
pub mod console;
pub mod http;
pub mod models;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

use crate::models::User;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(admin::panel());
        })
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<User>>();
            // Laravel finds `#[laravel::auth::page]` marks and `#[command]`s by itself only in a
            // library named `app`; this one is `my_app`.
            auth.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_commands(|commands, _| {
            commands.discover(env!("CARGO_CRATE_NAME")); // `admin:create` (step 5)
        })
        .with_routing(|routing, _| {
            routing.web(http::web); // sign in and out (step 5)
        })
}
```

```rust
// src/main.rs
use std::process::ExitCode;

fn main() -> ExitCode {
    my_app::configure().run()
}
```

The migrations are read when the crate compiles, so a build script reruns it when one is added:

```rust
// build.rs
fn main() {
    println!("cargo::rerun-if-changed=database");
}
```

`cargo run -- backroom:inspect --all --actor human:admin` lists what an admin may do with `articles`. An agent acting for an admin gets the same (`--actor agent:admin:standard` shows it); an agent or a service that acts for nobody gets nothing until a resource file's policy names one of its roles (step 6 shows one).

### What a model gets without a resource file

That gives human admins list, search, filters, create, edit, delete, and CSV export for every derived model. backroom infers the rest from the model: labels, the title field, search and sort columns, long text, read-only keys and timestamps, enum options, and belongs-to pickers to other registered models. Secrets (`PasswordHash`, `RememberToken`, `Encrypted`, and `#[serde(skip)]` / `#[serde(skip_serializing)]` fields) never appear. An agent acting for an admin can do what they can. **An agent or a service that acts for nobody gets nothing** until a resource file's policy names one of its roles.

### Common Panel Builder Methods

- `.web_path("/admin")` — mount path for the SPA and session API (defaults to `/admin`; `/vendor`, `/vendor/backroom` and paths below it are reserved and refused at boot); the SPA's files are served at `/vendor/backroom/app/` and the extension kit at `/vendor/backroom/kit/v1/kit.js`. The published crate includes the built SPA. A git or path dependency on backroom needs `cd ui && npm ci && npm run build` in backroom's checkout first, which writes `ui/dist/` and syncs the crate's `dist/`; without it the panel shows a page that says so, and boot logs a warning
- `.no_web()` — no browser mount: a headless panel serves only its Bearer API and MCP (no SPA, session API, OAuth, personal tokens, impersonation or view-as; a delegated token's request that needs its owner's confirmation is refused with `403`); `.web_path(..)` turns the mount back on, and the last call wins
- `.id("ops")` — unique panel ID (defaults to `"main"`; required when registering more than one panel)
- `.brand("Acme Ops")`, `.logo("/images/logo.svg")`, `.accent("#4f46e5")`
- `.environment("staging")` / `.environment_warning("production")`
- `.timezone(TimeZone::get("UTC")?)` — IANA timezone for date buckets and "today"
- `.roles_from(User::role)` / `.roles_from_enum(User::role)` / `.actor_resolver(|user_id| ...)` — resolve session users to panel actors and roles (any user resolving to at least one role can enter the panel; use `.actor_resolver(...)` for custom admission checks)
- `.names_from(User::name)` — resolve human display names
- `.admin_roles(["admin"])` — roles granted full admin rights by `Policy::admins()` / `Policy::human_admins()`
- `.api("/api/ops/v1")` / `.mcp("/api/ops/mcp")` — enable Bearer API / MCP mounts on non-`main` panels (enabled by default on `main` at `/api/admin/v2` and `/api/admin/mcp`; use `.no_api()` / `.no_mcp()` to turn off)
- `.dashboard(|d| ...)` — configure dashboard layout, widgets, metrics, and board filters
- `.dashboard_title("Operations")` — the home dashboard's heading, navigation entry, breadcrumb, tab title and ⌘K entry (1–40 characters after trimming; defaults to the locale's "Dashboard"; translated through the language catalogs like the brand)
- `.nav(NavLink::list::<Order>(...))`, `.nav(NavLink::external(...))` and `.nav(NavLink::path(...))` — add custom sidebar links (call `.nav(...)` once per link); an external link opens in a new tab and the others in the panel's tab, which `.new_tab()` / `.same_tab()` change (a list link always opens in the panel); `.nav_order(n)` on a link, a page (`Page::nav_order`) or a resource (`o.nav_order`) orders the entries inside a group by ascending weight (default `0`; ties keep resources, then links, then pages)
- `.navigation(NavStyle::TopBar)` — list the navigation in a bar across the top instead of the sidebar (`NavStyle::Sidebar`, the default); groups of two or more entries become menus, and small screens keep the drawer
- `.stylesheet("/brand/theme.css")` — the app's CSS after backroom's (a same-origin path or an `https://` URL, up to 4); it sets backroom's CSS custom properties (`--brand`, `--sidebar`, `--font-sans`, …), not Tailwind classes, and is trusted like code
- `.banner(provider)` — one message above every page: `async fn(&AdminContext) -> backroom::Result<Option<backroom::Banner>>`, e.g. `Banner::new("maint", Tone::Warning, "Maintenance **Sunday**.").link("Status", "https://status.example.com")`; people may close it until its id changes, unless `.persistent()`
- `.discover(module_path!())` — in tests, pass `module_path!()` so only the current module's models are discovered


### What the provider adds

Optional touches: `.logout_path("/logout")` on the panel adds "Sign out" to the SPA's account menu (point it at a `POST` route in your `web` group), and `.actor_resolver(..)` replaces `.roles_from(..)` when roles come from somewhere else.

The provider adds its own migrations (`backroom_tokens`, `backroom_approvals`, `backroom_audit_logs`, `backroom_runs`, `backroom_action_keys`, `backroom_quotas`, and the notification tables; on MySQL and MariaDB their ids, recipients, roles and keys use a binary NO PAD collation and compare exactly), routes, the runs reconciler tick, and console commands (`backroom:token`, `backroom:token-revoke`, `backroom:prune`, `backroom:runs:reconcile`, `backroom:files:sweep`, `backroom:files:status`, `backroom:impersonations:sweep`, `backroom:inspect`, `backroom:openapi`, `backroom:preflight`, `backroom:resource`, `backroom:lang:export`, `backroom:lang:check`, `backroom:skills`, `backroom:docs`).

## 5. Sign in

The panel admits whoever the app's session guard signed in, so the app owns its sign-in page. These routes are enough for a new app; marking `show_login` `#[laravel::auth::page(login)]` is what sends a guest who opens `/admin` to it.

```rust
// src/http.rs
use std::collections::HashMap;

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Response};
use laravel::prelude::*;
use laravel::rate_limit::Limit;

use crate::models::User;

pub fn web(route: &mut Router) {
    route.get("/", home);
    route.get("/login", show_login);
    route.post("/login", login);
    route.post("/logout", logout);
}

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
}

/// Where a signed-in person goes when no page asked for them: the panel.
#[laravel::auth::page(home)]
pub async fn home() -> Redirect {
    Redirect::to("/admin")
}

#[laravel::auth::page(login)]
pub async fn show_login(session: Session) -> laravel::Result<Response> {
    let token = laravel::session::csrf_token()?;
    // A failed attempt comes back here with its message on the `email` field.
    let error = session
        .get::<HashMap<String, HashMap<String, Vec<String>>>>("errors")
        .and_then(|bags| bags.get("default")?.get("email")?.first().cloned())
        .map(|message| format!("<p role=\"alert\">{}</p>", escape(&message)))
        .unwrap_or_default();
    let page = format!(
        r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Sign in</title></head>
<body>
<form method="post" action="/login">
  <h1>Sign in</h1>
  {error}
  <input type="hidden" name="_token" value="{token}">
  <label>Email <input name="email" type="email" autocomplete="username" required autofocus></label>
  <label>Password <input name="password" type="password" autocomplete="current-password" required></label>
  <button type="submit">Sign in</button>
</form>
</body>
</html>"#,
        token = escape(&token),
    );
    Ok(([("content-type", "text/html; charset=utf-8")], page).into_response())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Redirect> {
    auth.attempt(&form.email, &form.password)
        .throttle(Limit::per_minute(5))
        .await?;
    // Back to the page that sent the guest here, usually the panel.
    Ok(Redirect::intended(home, ()))
}

pub async fn logout(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;
    Ok(Redirect::to("/login"))
}
```

The first admin is created on your machine, by a command that refuses to run unless `APP_ENV=local`, and refuses an email the login form would reject or another user has. It prints a password it generated for this one account, so no password is written down anywhere else; create production accounts through your app's own process.

```rust
// src/console.rs
use laravel::console::{Console, command};
use laravel::model::create;
use laravel::validation::{Validate, ValidationError};

use crate::models::User;

/// The email checked as the login form checks it, and not taken yet.
#[derive(Validate)]
struct NewAdmin {
    #[validate(required, email, unique(User::email))]
    email: String,
}

/// Create a panel admin on this machine and print a password generated for them.
#[command("admin:create")]
pub async fn create_admin(
    /// The email address they sign in with.
    email: String,
    /// The name the panel shows.
    #[arg(long, default_value = "Admin")]
    name: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !laravel::config().app.env.is_local() {
        console.error("admin:create runs only with APP_ENV=local.");
        return Ok(1);
    }
    let admin = NewAdmin { email: email.trim().to_lowercase() };
    match admin.validate().await {
        Ok(()) => {}
        Err(ValidationError::Invalid(errors)) => {
            for (_, messages) in errors.errors() {
                for message in messages {
                    console.error(message.to_string());
                }
            }
            return Ok(1);
        }
        Err(ValidationError::Failed(error)) => return Err(error),
    }
    let email = admin.email;
    let password = laravel::str::random(24);
    create!(User {
        name: &name,
        email: &email,
        password: &password,
        role: "admin",
    })
    .await?;
    console.success(format!("Created the admin {email}."));
    console.line(format!("Password: {password}"));
    Ok(0)
}
```

After step 2's commands, create yourself, then serve the app:

```sh
cargo run -- admin:create you@example.com --name "Your Name"
```

`cargo run -- serve` and open <http://127.0.0.1:8000/admin>. As a guest you land on `/login`; sign in with your email and the password the command printed, and you're on the panel's dashboard with **Articles** in the sidebar. **Sign out** in the account menu (your name at the bottom of the sidebar) ends the session, and `/admin` sends you back to `/login`.

Before you deploy it, read [Deployment & Recovery](deployment.md): what the server and the worker run on their own, the history `backroom:prune` deletes once you schedule it, and what to do when a run's worker stops.

## 6. A headless app

A panel can serve only agents and services: its Bearer API and MCP, with no browser pages, no session guard and no SPA build. This variant replaces `src/admin.rs` and `src/lib.rs` above and leaves out step 5's files; the models, the migrations and the rest stay.

```rust
// src/admin.rs
use backroom::prelude::*;

use crate::models::Article;

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("Reports")
        .no_web() // the Bearer API (/api/admin/v2) and MCP (/api/admin/mcp) only
        .admin_roles(["admin"])
        .discover(env!("CARGO_CRATE_NAME"))
}

/// A `reporter` service may list, read and add articles.
#[backroom::resource]
impl ModelResource for Article {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["reporter"], Ops::READ | Ops::CREATE)
    }
}
```

```rust
// src/lib.rs
pub mod admin;
pub mod models;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(admin::panel());
        })
}
```

Mint the service's token, then send it as `Authorization: Bearer <token>` to `/api/admin/v2/resources/articles`:

```sh
cargo run -- backroom:token service:reporter --kind service --role reporter
```

## 7. Multiple Panels

`BackroomPanel::new("...")` sets the panel's name; its ID defaults to `"main"`. Give additional panels a distinct `.id(...)` and `.web_path(...)`, and attach panel-specific resource definitions via a `PanelMarker` type:

```rust
pub struct Support;
impl backroom::PanelMarker for Support {
    const ID: &'static str = "support";
}

#[backroom::resource]
impl ModelResource<Support> for Ticket {
    // panel-specific options, fields, policy, actions...
}

// Register both panels:
// BackroomPanel::new("admin").web_path("/admin") // id = "main"
// BackroomPanel::new("support").id("support").web_path("/support")
```

## 8. Console Commands

`backroom` registers these Artisan commands automatically (once configured, run `cargo run -- <command> --help` for exact flags):
- `backroom:skills` — install or sync bundled agent skills into `.agents/skills/` (`--check` for CI, `--docs-path` to print the bundled `docs/` path)
- `backroom:docs <Type>` — print a type's entry in the bundled API reference: its exact signatures and its section (`backroom:docs Fields`, `backroom:docs DashboardBuilder`); with no type, list the types it covers
- `backroom:inspect` — inspect effective capabilities (ops, fields, actions, metrics, widgets) per actor: e.g. `cargo run -- backroom:inspect --all --actor human:admin --actor human:viewer --write caps.json`, then `cargo run -- backroom:inspect --check caps.json` in CI (or pass a single resource `<slug>` with `--kind`/`--role`/`--claim`, `--user`, or `--token`; it decides on the actor's own surface, `web` for a person, unless `--surface` names another)
- `backroom:inspect <slug> --kind human --role ops --explain` — why each decision went the way it did: the checks behind every operation, field, action, tool and relation, and the one that decided (`--surfaces` lists what differs between `web`, `api`, `mcp`, `cli` and `app`)
- `backroom:preflight [--panel <id>] [--strict] [--json]` — compare outstanding work with the candidate deployment
- `backroom:inspect --extensions` — the panel's extensions and where each declared element is used
- `backroom:token` / `backroom:token-revoke` — mint and revoke Bearer tokens for API, MCP, and CLI (expired tokens stay until revoked)
- `backroom:prune` — expire overdue approvals and delete old history: audit rows, decided approvals, idempotency keys and ended runs older than `--days` (default 90), and notices older than `--notification-days`
- `backroom:runs:reconcile` — re-dispatch queued runs whose push was lost and end runs that never started or whose worker stopped (the `backroom.runs` tick does this every 15 seconds)
- `backroom:files:sweep` — delete expired uploads, released files and abandoned writes now (the hourly `backroom.files` tick)
- `backroom:files:status` — show the upload ledger: stale destinations, old prefixes, tombstones and rows due for the sweeper
- `backroom:impersonations:sweep` — end impersonations past their time limit (the `backroom.impersonations` tick, every 5 minutes)

The three ticks run in every `serve` process and `queue:work` worker; `backroom:prune` runs only when you schedule it. [Deployment & Recovery](deployment.md#1-what-runs-by-itself) has a schedule for both.
- `backroom:resource` — scaffold a resource file
- `backroom:lang:export` / `backroom:lang:check` — add the panel's missing texts to a language file, and check it


### Before deploying

Run `cargo run -- backroom:preflight --strict --json` with the new build before migrating: it says which waiting requests and queued runs the new build can still finish. [Deployment & Recovery](deployment.md#before-deploying) has its options, exit codes and limits.
