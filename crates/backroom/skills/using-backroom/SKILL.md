---
name: using-backroom
description: Builds, customizes, and tests admin panels using the backroom crate for Laravel Rust. Use when adding or modifying BackroomPanel configuration, ModelResource definitions, role-based policies, actions, metrics, dashboard widgets, or admin API tests.
---

# Using Backroom

`backroom` provides a complete admin panel (SPA, JSON API, MCP server, CLI) for `laravel-rust` from typed Rust resource, action, and widget definitions.

## 1. Locate Version-Matched Documentation

Always consult the bundled docs matching the exact `backroom` version pinned in `Cargo.lock` rather than guessing APIs or reading crate internals first:

```sh
.agents/skills/using-backroom/scripts/docs-path.sh
# Or, when the app already builds (requires no python3):
cargo run -- backroom:skills --docs-path
```

For one type, `cargo run -- backroom:docs <Type>` prints its exact signatures and its section of `reference.md` (`backroom:docs Fields`, `backroom:docs DashboardBuilder`).

Read only the guides relevant to your task from `<docs>/`:
- `reference.md` — **every call of the configuration builders, one line each, by the type you call it on, plus the common gotchas; check it before reading crate source** (the in-process kernel, custom stores and hook values are in rustdoc)
- `index.md` — guide overview
- `getting-started.md` — an existing app's login, or a new app's sign-in routes and local first admin; `#[derive(Admin)]`, `BackroomPanel`, migrations, multiple panels, CLI commands
- `resources-and-fields.md` — `ModelResource`, options, fields, validation, server-set defaults, relations, soft deletes, filters, hooks
- `authorization.md` — `Policy`, `Ops`, row scopes, field-level `read_roles`/`write_roles`, panel access
- `actions.md` — row/bulk/standalone actions, `can_run` guards, typed inputs, dynamic `options`, `ActionResponse`
- `forms.md` — editors inferred from a column's type, conditions, tabs, panels and side-by-side rows, and child rows edited with their parent
- `lists.md` — columns, search, filters, views, totals and cursors, relation filters and pickers, drag to reorder, and what a large table needs
- `relations.md` — belongs-to and many-to-many fields, related tabs, attaching and detaching, and tabs that reach through another table
- `writes.md` — server-filled values, uniqueness and other rules, `before_save` and its neighbours, the trash, idempotent creates, and records that changed since they were read
- `files-and-imports.md` — file and image fields, files an action takes or returns, and importing a CSV or JSONL file
- `widgets-and-metrics.md` — inline `Metric::*` strips, custom `#[backroom::widget]`, `q.data::<M>(ctx)`, `cache_for`, dashboard layout
- `panels-and-tenancy.md` — owner and tenant scopes, claims, panel tenancy, several panels, headless and customer panels, navigation and branding, pages and settings, and viewing as someone
- `notifications-and-languages.md` — the bell, approval notices and the `on_approval` hook, and the panel in another language
- `agents-and-cli.md` — tokens, connecting an MCP client, agents that act for a person, personal tokens, guardrails, the `backroom` CLI and one under your own name
- `ai.md` — a `laravel::ai` agent inside the app on the panel's tools: its token, when a run stops, who decides, what leaves the server
- `oauth.md` — browser sign-in for CLI and MCP clients
- `api-and-testing.md` — `/admin/api/v2/*` routes (a record's are under `/resources/{slug}/records/{id}`), JSON response envelopes, CSV/JSONL export, and `laravel::testing` integration tests
- `kernel.md` — acting through the same checks from seeders, jobs and tests, the agent tools in-process, and custom resources and stores
- `accessibility.md` — keyboard navigation, validation, focus, extension recovery and theme checks
- `extensions.md` — `Extension` (your own Custom Elements for field controls, widget bodies, page bodies, shell elements, display elements that draw a field's value in lists, records, the peek and asides via `.display_element(..)`, form elements that edit a panel's or group's fields as one control via `.form_element(..)`, and screens that replace a resource's list, Details tab or part of its forms via `o.screens(..)`), the extension kit (`defineElement`, `defineDisplay`, `defineFormElement`, `defineScreen`; `backroom:extension <tag> --kind …`, including `--kind form` and `--kind screen --mode index|detail|form`, to generate an element and its test; `backroom:extension --types <resource>` for a resource's TypeScript declarations), the harness's `scenario` states, the React and TypeScript recipe, the element props and `host`; a full example: `examples/order-ops/` in backroom's repository
- `embedding.md` — serving the panel's browser files from another server
- `deployment.md` — what runs by itself, queue workers, databases, retention, checking waiting work before a deploy, and recovery
- `upgrade.md` — breaking changes, newest first

## 2. Core Conventions

- **Models:** Place `#[derive(Admin)]` below `#[model]`. Enum columns used in resources derive `laravel::Enum`, `serde::Serialize`, `serde::Deserialize`, and `schemars::JsonSchema`.
- **Panel wiring:** Register `BackroomPanel::new(...)` via `with_providers(...)` alongside a session guard (`with_auth(...)`), using `.roles_from(...)` / `.roles_from_enum(...)` / `.actor_resolver(...)`, `.names_from(...)`, `.admin_roles(...)`, and `.discover(env!("CARGO_CRATE_NAME"))` (or `module_path!()` in tests).
- **Resource customization:** Implement `#[backroom::resource] impl ModelResource for M` (one file per resource under `src/admin/`). Every method is optional; unmentioned fields keep inferred defaults.
- **Hidden lookup resources:** If a model is referenced via a belongs-to relation (such as `User`) but should not appear in sidebar navigation, register it with `o.navigation(false)`.
- **Server-side authorization:** Enforce role capabilities with `fn policy() -> Policy<Self>` (`Policy::admins().allow(...)` / `.scope(...)`) and column restrictions with `.read_roles(...)` / `.write_roles(...)` — never rely on UI hiding alone. A policy most resources share goes on the panel once: `.default_policy(Policy::admins().allow(["viewer"], Ops::READ))`; a resource that writes `fn policy()` keeps its own.
- **Server-filled required columns:** Non-optional columns hidden on create must specify `.default(...)`, `.default_with(...)`, `.set_on_create(...)`, or `.slug_from(...)` so `create` remains enabled.
- **Widgets & metrics:** Read data through `q.data::<M>(ctx)` with columns declared in `reads(...)` so actor scopes apply automatically. Use `cache_for = "60s"` / `"5m"` (or `.cache_for(Duration)`) for cached cards; every dashboard widget or `.on_dashboard()` metric must be placed in `.dashboard(|d| ...)` (or `.rest()`).
- **Migrations:** Run `cargo run -- migrate --force` so `backroom`'s internal tables exist before serving or testing against a fresh database.

## 3. Fast Verification

1. Run `cargo clippy --no-deps -- -D warnings` (or `cargo check`) early.
2. Run `cargo run -- backroom:inspect --all --actor human:viewer --json` (or `backroom:inspect <slug> --kind human --role viewer`; see `--help` for `--claim`, `--user`, `--token`, `--write <file>`, and `--check <file>`) to verify effective ops, field access, and actions per role. When a role is refused something you expected it to get, run `cargo run -- backroom:inspect <slug> --kind human --role viewer --explain --json` and read `decisions[].reason`: it indexes the deciding entry in that decision's `checks` (the policy rule, the `access` hook's answer, a field's roles, tenancy, a required field, `can_run`). `--surfaces` shows what changes between `web`, `api`, `mcp`, `cli` and `app`.
3. Prefer in-process `laravel::testing` tests, starting from the file in `<docs>/api-and-testing.md` ("Testing Panels in Rust"), which gives each test a database of its own (or targeted HTTP checks against the exact `/admin/api/v2/*` routes documented in `<docs>/api-and-testing.md`) to verify auth redirects, server-side `403`s, hidden fields, actions, CSV exports (`GET /admin/api/v2/resources/{slug}/export?format=csv`), resource metrics (`GET /admin/api/v2/metrics/{slug}`), and dashboard widgets (`GET /admin/api/v2/widgets`).

## 4. Common gotchas

Compile errors agents hit most often, and the fix for each:

- **`the trait bound Option<backroom::data::Num>: From<i64> is not satisfied`** (or `From<f64>`, `From<Decimal>`, `From<Option<i64>>`): a card's value, a comparison and a chart's values take `impl Into<Option<Num>>`, which only a `Num` or an `Option<Num>` is. Convert first: `ValueCard::new(Num::from(total), Format::number())`, `Num::maybe(optional_total)` for an `Option<i64>` / `Option<f64>` / `Option<Decimal>`, and `.series("Orders", values.iter().map(|v| Num::from(*v)))` for a chart. `ValueCard::count(n)` takes a count as it is.
- **`no associated item named ZERO found for struct Decimal`**, **`no method named round_dp`**: `laravel::numeric::Decimal` is not `rust_decimal`. Zero is `Decimal::default()` (or `Decimal::from(0)`); rounding is `amount.round(2)` (half-even, digits after the point); parse with `"12.50".parse::<Decimal>()`.
- **`no function or associated item named internal found for enum BackroomError`**: there's no constructor for it. `?` on a `laravel::Error` already becomes a `500` whose message stays in the log; for your own unexpected failure write `BackroomError::Internal(message.into())`. What the person did wrong is `BackroomError::invalid(..)` or `BackroomError::invalid_field("field", "..")` (`422`); a refusal is `BackroomError::forbidden()`.
- **`... isn't one or more columns of M`** (`IntoColumns`): pass one column (`Ticket::subject`) or a tuple of the same model's columns (`(Ticket::subject, Ticket::body)`, up to 24). A one-column tuple needs its comma: `(Ticket::subject,)`. Columns are the model's constants, never strings.
- **`a computed field can't return &str`**: `f.computed(..)` returns an owned value. A label picked from literals is fine (`if open { "Open" } else { "Closed" }`); a slice of a read value needs `.to_owned()`. A `Vec` or a struct isn't a field value: return a `String` or a `serde_json::Value`.
- **`no field rows_affected on type u64`**: a mass update (`Ticket::query().filter(..).update().open(false).await?`) and a delete (`.delete().await?`) already give the number of affected rows as a `u64`. Only a raw `.statement()` gives a `QueryResult` with `.rows_affected()`.
- **`no method named to_zoned found for struct Timestamp`**: `laravel::time` is jiff 1, where it is `ts.to_zoned_datetime(tz)`, or `ts.in_tz("Europe/Berlin")?` by name. The result is a `ZonedDateTime`.
- **An action its own `roles(..)` names doesn't show for that role:** the resource's policy decides first. A role needs `Ops::ACTIONS` there (`.allow(["support"], Ops::READ | Ops::ACTIONS)`) **and** its name in the action's `roles(..)`.
- **`DashboardBuilder::columns` takes `self` by value, and so do the panel's builders**: chain them (`.dashboard(|d| d.columns(3).widget(open_tickets))`); `d.columns(3);` on its own line drops the builder. `Options` and `Fields` are the other way round: `o.search(..)` and `f.field(..)` take `&mut self`, one statement each.
- **`... can't be an action input`**: an `#[input]` (or an input struct's field) needs `serde::Deserialize` and `schemars::JsonSchema`. `Decimal` and timestamps have no schema: take a `String` and parse it in the handler.

## 5. A minimal complete app

One resource with its policy, one action and one dashboard widget, on one panel. `scripts/docs-check` builds it into the app `getting-started.md` starts and runs its tests: register `admin::panel()` with `with_providers(..)` next to your session guard, as that guide shows. Its tests are the ones in `<docs>/api-and-testing.md` ("Testing Panels in Rust"): copy them to `tests/admin.rs`, and change them with the panel.

```rust
// src/admin.rs
use backroom::prelude::*;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::models::User; // the session's user, with a `role` column

#[model]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub subject: String,
    pub open: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["support"], Ops::READ | Ops::UPDATE | Ops::ACTIONS)
    }

    fn options(o: &mut Options<Self>) {
        o.search(Ticket::subject);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::subject);
        f.computed("state", (Ticket::open,), |(open,): (bool,)| if open { "Open" } else { "Closed" });
    }

    fn actions() -> Actions<Self> {
        actions![close_tickets]
    }
}

/// Closes the selected tickets.
#[backroom::action(mutating, roles("admin", "support"), show(bulk, row, detail))]
pub async fn close_tickets(tickets: Targets<Ticket>) -> backroom::Result<ActionResponse> {
    let closed = Ticket::query()
        .filter(Ticket::id.is_in(tickets.keys()))
        .update()
        .open(false)
        .await?;
    Ok(ActionResponse::message(format!("Closed {closed} ticket(s).")))
}

/// How many tickets are open.
#[backroom::widget(roles("admin", "support"), reads(Ticket::open))]
pub async fn open_tickets(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    let open = q.data::<Ticket>(ctx).count(Some(field(Ticket::open).eq(true))).await?;
    Ok(ValueCard::count(open))
}

pub fn panel() -> BackroomPanel {
    BackroomPanel::new("Support")
        .admin_roles(["admin"])
        .roles_from(User::role)
        .discover(module_path!())
        .dashboard(|d| d.columns(3).widget(open_tickets))
}
```

Its table:

```rust
// database/migrations/2026_01_01_000003_create_tickets_table.rs
use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tickets", |table| {
            table.id();
            table.string("subject");
            table.boolean("open");
            table.timestamps();
        })
        .await
}
```
