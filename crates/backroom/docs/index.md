# Backroom Documentation

`backroom` is an admin panel crate for `laravel-rust`: define your panel, resources, policies, actions, and widgets once in Rust, and get a JSON API, embedded SPA, MCP server, and CLI.

## Guides

- [Getting Started](getting-started.md) — installation into an existing app or a new one (its sign-in routes and a local first admin), `#[derive(Admin)]`, `BackroomPanel`, migrations, a headless app, multiple panels, and console commands
- [Resources & Fields](resources-and-fields.md) — `ModelResource`, options, fields, validation, server-set defaults, computed fields, relations, soft deletes, filters, views, and hooks
- [Authorization & Security](authorization.md) — `Policy`, `Ops`, row scopes, field-level role visibility, what agents may do, panel access, and optimistic concurrency
- [Actions](actions.md) — row, bulk, and standalone actions, `can_run` guards, typed inputs, dynamic `options`, and `ActionResponse`
- [Forms](forms.md) — editors inferred from a column's type, conditions, tabs, panels and side-by-side rows, and child rows edited with their parent
- [Lists](lists.md) — columns, search, filters, views, totals and cursors, relation filters and pickers, drag to reorder, and what a large table needs
- [Relations](relations.md) — belongs-to and many-to-many fields, related tabs, attaching and detaching, and tabs that reach through another table
- [Writes](writes.md) — server-filled values, uniqueness and other rules, `before_save` and its neighbours, the trash, idempotent creates, and records that changed since they were read
- [Files & Imports](files-and-imports.md) — file and image fields, files an action takes or returns, and importing a CSV or JSONL file
- [Widgets & Metrics](widgets-and-metrics.md) — inline resource metrics, custom dashboard widgets, scoped `q.data::<M>(ctx)` queries, caching (`cache_for`), board filters, and dashboard layout
- [Panels & Tenancy](panels-and-tenancy.md) — owner and tenant scopes, claims, panel tenancy, several panels, headless and customer panels, navigation and branding, pages and settings, and viewing as someone
- [Notifications & Languages](notifications-and-languages.md) — the bell, approval notices and the `on_approval` hook, and the panel in another language
- [Agents & the CLI](agents-and-cli.md) — tokens, connecting an MCP client, agents that act for a person, personal tokens, guardrails, the `backroom` CLI and one under your own name
- [AI Agents in Your App](ai.md) — a `laravel::ai` agent on the panel's tools: its token, when a run stops, who decides, and what leaves your server
- [HTTP API & Testing](api-and-testing.md) — session vs. Bearer mounts, route paths, JSON envelopes, CSV/JSONL exports, and testing panels with `laravel::testing`
- [The Kernel from Rust](kernel.md) — acting through the same checks from seeders, jobs and tests, the agent tools in-process, and custom resources and stores
- [OAuth](oauth.md) — OAuth 2.1 browser sign-in for CLI and MCP clients
- [Extensions](extensions.md) — your own Custom Elements for field controls, widget bodies, page bodies and display elements (a field's value in lists, records, the peek and asides): registering, the element contract, the ABI 1 props and the `host`
- [Accessibility](accessibility.md) — keyboard navigation, validation, focus, extension recovery and theme checks
- [Deployment & Recovery](deployment.md) — what runs by itself (the ticks) and the fallback commands, what persists and what `backroom:prune` deletes, sensitive values, a recovery checklist for background work and restores, and compressing the API's JSON
- [Embedding](embedding.md) — serving the panel's browser files from another server: the distribution and its manifest, caching and compression of its files, the shell and its bootstrap, and checking what you serve
- [API Reference](reference.md) — every configuration call, one line each by the type it's on, and the common gotchas (read it before the crate source; rustdoc covers the in-process kernel and custom stores)
- [Upgrade Guide](upgrade.md) — breaking changes and migration steps between releases
