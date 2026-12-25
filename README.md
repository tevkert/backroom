# backroom

An agent-native admin panel for [Laravel Rust](https://crates.io/crates/laravel-rust) where humans and AI agents work on the same data under the same rules.

[Live admin demo](https://backroom-demo.tevkert.dev) · [Custom app showcase](https://backroom-ops.tevkert.dev) · [Getting started](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md) · [Documentation](#documentation)

> Status: v0.5, pre-release. The API may change before 1.0.

backroom is an independent, MIT-licensed project. It isn't affiliated with or endorsed by Laravel or Laravel Nova.

## Six ways into the same panel

https://github.com/user-attachments/assets/e6db3105-971b-4346-9fc3-a0375d57bbc8

*85s walkthrough: native admin UI (⌘K, peek sheets, quick filters, dark mode) → separate customer portal → custom Kanban board → MCP agent blocked on locked fields and asking for approval → in-panel AI Assistant confirming a refund inline → brandable CLI and JSON API.*

You define a resource once in Rust, and backroom serves it across six interfaces:

1. **Web SPA and portals** (`/admin`, `/portal`, ...): an embedded React UI bundled into the published crate, so your app needs no Node to build or deploy.
2. **[In-panel AI assistant](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/ai.md#an-assistant-in-the-panel):** an opt-in chat drawer inside the UI, governed by the same permissions, approvals, and audit log.
3. **JSON API:** session auth at `/admin/api/v2` for browsers, Bearer tokens at `/api/admin/v2` for services and custom frontends.
4. **MCP server** (`/api/admin/mcp`): typed resource and action tools, filter arguments, metrics, and optional browser OAuth.
5. **`backroom` CLI:** a standalone, brandable binary for scripts and CLI-first agents.
6. **In-app AI tools (`laravel::ai` and `backroom::tools`):** the same governed toolset wired directly into your own Rust agents and background jobs without HTTP.

Every one of them goes through the same permissions, row scopes, validation, optimistic locking, approvals, guardrails, and audit log.

Add `#[derive(Admin)]` to a model and human admins immediately get list views, search, filters, forms, detail pages, and CSV export, with secret fields (`PasswordHash`, `RememberToken`, `Encrypted`, skipped fields) always hidden. A delegated agent (the in-panel Assistant, an OAuth MCP client, or a personal token) inherits your live permissions with zero agent boilerplate, while password, `.redact()`, and `.human_only()` fields stay invisible to it. Standalone bots and services start with nothing, can never hold admin roles, and only touch the non-admin roles you explicitly grant.

When you want custom behavior, one resource file sets validation, badges, saved views, dashboard metrics, row-level policies, and actions that require human approval, all checked against your real model columns at compile time.

## Working alongside an agent

Say you have an `Article` resource where a moderator agent can read and edit unpublished drafts, cannot touch `status`, and needs an admin's sign-off to publish. Through the CLI, MCP, JSON API, or the in-panel Assistant, a run looks like this:

1. **Scoped list:** The agent lists articles and receives only unpublished rows, without `.redact()` and `.human_only()` fields.
2. **Blocked write:** If it tries to bypass review and set `status` directly (restricted by `.write_roles(["admin"])`), backroom rejects it:
   ```shell
   backroom update articles 1 --data '{"status":"published"}'
   # → You can't change Status. (403)
   ```
3. **Approval request:** It updates the title (allowed) and calls `publish`, optionally with a reason. Because `publish` requires an admin's approval, the article stays unpublished and backroom returns a `pending_approval` receipt. The requester (or the person an agent acts for) can withdraw a waiting request before a decision.
4. **Human sign-off:** An admin opens **Approvals** in `/admin` (or confirms right inside the Assistant drawer), reads the agent's reason, sees any visible fields that changed since the request was made, and clicks **Approve and run**. The action runs under the requester's scope, and the audit log records both actors.

![The Approvals page: an agent asks to publish an article, with its reason and what will change](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/approvals.png)

![In-panel AI Assistant drawer running cross-resource tools in Standard mode with inline confirmation](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/assistant-drawer.png)

Every agent surface shares three access modes: **Read only**, **Standard** (the default for delegated agents: ordinary reads and writes run at once, while destructive actions and permanent deletes pause for a one-click owner confirmation), and **Full** (runs everything your account allows without asking; explicit org `approval(by(..))` still applies in every mode). Optional hourly budgets and refusal burst limits freeze a runaway token to read-only until a human clears it. See [Agents & the CLI](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/agents-and-cli.md).

## The web panel

In the embedded SPA you can type values like `last 7` straight into the filter picker without opening nested menus, open a record in a peek sheet without losing your scroll position, edit fields inline, or hit `⌘K` to jump anywhere in the panel. Light and dark themes, charts, ad-hoc Explore aggregates, and full i18n come built in.

![Light admin dashboard showing governance tiles, KPI sparklines, and order status breakdown](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/light-dashboard.png)

![Dark orders table with saved views, inline shipment indicators, and the relative date filter picker open](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/dark-orders.png)

The heavier operational features are built in too: background action runs with live progress, cancellation, and a notification bell; streaming CSV/JSONL exports and previewed imports; exact string handling for big integers and decimals; and keyset pagination for large tables.

## Customer portals and multi-tenancy

You can mount as many panels as you want in the same app, backed by the same models and rules: an internal sidebar `/admin` for staff, a minimal top-bar `/portal` for customers, or a separate `/partners` hub for vendors. Each panel can have its own layout, navigation style, brand name, accent palette, and theme defaults, so a customer-facing portal doesn't have to look like your internal back office.

Multi-tenancy works across both single-panel and multi-panel setups. You can serve many tenants from one deployment with row ownership and panel-wide tenancy automatically isolating lists, search, charts, exports, approvals, and agent tokens per customer or organization, while giving different tenants their own branding and styling without maintaining separate frontends. See [Panels & Tenancy](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/panels-and-tenancy.md).

| Customer portal (light, top-bar layout) | Customer portal (dark theme) |
| --- | --- |
| ![Customer portal in light mode with top-bar navigation showing only the customer's own orders and KPIs](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/customer-portal.png) | ![Customer portal orders table in dark mode with top-bar navigation and status badges](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/customer-portal-dark.png) |

## Customizing the UI

When a screen outgrows CRUD, you can customize only the piece you need, in four steps:

1. **Declarative layouts:** Side-by-side panels, tabs, badges, computed columns, and record links straight from Rust.
2. **Custom fields and form sections:** Drop in a plain ES module with no build step (or a compiled React/TypeScript component) for one cell, input, or section. backroom still handles drafts, validation, optimistic locks, and falls back to the built-in control if the script fails to load.
3. **Custom screens:** Replace a resource's list view, detail tab, or form fields (like a Kanban board or custom composer) while keeping routing, approvals, actions, audit logs, and a one-click toggle back to the native UI.
4. **Headless (`.no_web()`):** Turn the embedded SPA off completely and keep backroom purely as your governed JSON API, MCP server, and CLI.

![Order Operations custom workspace with teal brand accent and custom Kanban board with Board/Table switch](https://raw.githubusercontent.com/tevkert/backroom/main/docs/images/order-ops-board.png)

See [Extensions](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/extensions.md) for the Custom Elements contract (`kit/v1`) and fallback rules.

## Try it

Both live demos use one-click sign-in with no signup:

- **Live admin panel:** [backroom-demo.tevkert.dev](https://backroom-demo.tevkert.dev) (roles, approvals, background runs, Russian locale, and a separate customer portal)
- **Custom app showcase:** [backroom-ops.tevkert.dev](https://backroom-ops.tevkert.dev) (sign in as Ben, edit order `OP-1001`, and click **Use standard fields for Order** to watch your unsaved edits stay intact when switching back to the native form)

To run either example locally from a git checkout, see [the demo app's README](https://github.com/tevkert/backroom/blob/main/examples/demo-app/README.md) or [Order Operations](https://github.com/tevkert/backroom/blob/main/examples/order-ops/README.md).

## Security model

- **Denied unless allowed.** A resource allows nothing until its policy allows it; a zero-config resource admits only admins and the agents that act for them. An agent acting for a person can do what that person can do now, and nothing more. One that acts for nobody starts with nothing and can't hold an admin role. No agent or service reads or writes a field marked `.human_only()` or `.redact()`, whatever its roles.
- **One kernel.** Every surface calls the same checks for reads, writes, filters, sorts, searches, exports, relation pickers, and actions.
- **Approvals.** An approval freezes the request: the input, the target IDs, and a hash of the targets' state. If a target changes before the decision, the approval goes stale instead of running. An action on all matching records, or one that skips what it can't run, leaves the changed ones out and runs on the rest. Only humans with an approver role can decide, and the action then runs as the original requester.
- **Delegated agents.** An agent acting for a person is decided twice: as itself, and as the person now. Each check takes the stricter answer.
- **Guardrails.** An agent that spends its hourly budget only reads until a person clears it.
- **Split mounts.** The SPA's API uses the session and CSRF protection, the Bearer API and MCP ignore cookies, and MCP checks `Host` and `Origin` against `APP_URL`.
- **Audited.** Writes, exports, decisions, and refused attempts leave rows that name who asked and, for an approved request, who approved it.

[The full model](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/authorization.md#security-model) has the exact rules, request body limits, and content security policy.

## Use it in your app

```toml
[dependencies]
backroom = { version = "0.5", features = ["database-sqlite"] }   # or database-mysql / database-postgres
laravel = { package = "laravel-rust", version = "=0.5.0" }       # backroom pins laravel-rust exactly
schemars = "1"                                                   # for enum columns
serde = { version = "1", features = ["derive"] }                 # the models' derives
```

backroom pins `laravel-rust` (and `laravel-rust-http`) to one exact version, currently `=0.5.0`. Your app must depend on that same version; [docs/upgrade.md](https://github.com/tevkert/backroom/blob/main/docs/upgrade.md) says when an upgrade moves it.

- **Add it to an existing app:** [Getting Started: An existing app](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md#an-existing-app) keeps your login and user model.
- **Start from an empty directory:** [Getting Started: A new app](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md#a-new-app) builds a complete SQLite app with sign-in and a first admin.
- **Run it in production:** [Deployment & Recovery](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/deployment.md).
- **Working with a coding agent:** the guides and skill ship with the crate, so an agent reads the exact docs for your installed version (`cargo run -- backroom:skills --docs-path`).

## Documentation

| You want to | Read |
| :--- | :--- |
| Install it, sign in, run it headless | [Getting Started](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/getting-started.md) |
| Describe a model's fields, displays and links | [Resources & Fields](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/resources-and-fields.md) |
| Decide who may see and do what | [Authorization & Security](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/authorization.md) |
| Add buttons, approvals and background work | [Actions](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/actions.md) |
| Lay out a form, edit child rows in it | [Forms](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/forms.md) |
| Search, filter, sort and reorder a list, on a large table too | [Lists](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/lists.md) |
| Connect records to each other | [Relations](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/relations.md) |
| Fill in, check and hook into what is saved | [Writes](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/writes.md) |
| Take uploads, return files, import a CSV | [Files & Imports](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/files-and-imports.md) |
| Show numbers and charts, let people explore | [Widgets & Metrics](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/widgets-and-metrics.md) |
| Keep tenants apart, serve several panels, add pages | [Panels & Tenancy](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/panels-and-tenancy.md) |
| Notify people, translate the panel | [Notifications & Languages](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/notifications-and-languages.md) |
| Give agents tokens, connect MCP, ship your own CLI | [Agents & the CLI](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/agents-and-cli.md) and [OAuth](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/oauth.md) |
| Run an AI agent inside your app | [AI Agents in Your App](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/ai.md) |
| Call the API, test your panel | [HTTP API & Testing](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/api-and-testing.md) |
| Act through the same checks from Rust | [The Kernel from Rust](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/kernel.md) |
| Draw your own controls, displays and screens | [Extensions](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/extensions.md) |
| Run it in production, on SQLite, PostgreSQL or MySQL | [Deployment & Recovery](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/deployment.md) and [Embedding](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/embedding.md) |
| Know what the keyboard and screen readers get | [Accessibility](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/accessibility.md) |
| Look up one call, or upgrade | [API Reference](https://github.com/tevkert/backroom/blob/main/crates/backroom/docs/reference.md) and the [Upgrade Guide](https://github.com/tevkert/backroom/blob/main/docs/upgrade.md) |

To write another client, or a server for these clients, start at [`protocol/README.md`](https://github.com/tevkert/backroom/blob/main/protocol/README.md). To report a vulnerability, see [SECURITY.md](https://github.com/tevkert/backroom/blob/main/SECURITY.md). To work on backroom itself, see [CONTRIBUTING.md](https://github.com/tevkert/backroom/blob/main/CONTRIBUTING.md).

## License

MIT. See [LICENSE](https://github.com/tevkert/backroom/blob/main/LICENSE).

The panel's browser files bundle third-party code, Tailwind's generated CSS and the Inter fonts (SIL Open Font License 1.1). Their licenses ship with them in `THIRD-PARTY-NOTICES.txt` (`dist/app/` in the crate, `public/app/` in the distribution), which backroom serves at `/vendor/backroom/app/THIRD-PARTY-NOTICES.txt`. Two example extensions are committed as bundles that carry React, React DOM and Scheduler (`examples/demo-app/extensions/catalog/product-sheet.js` and `examples/order-ops/extensions/ops/composer.js`, with its copy under `compat/`); their licenses are in `examples/THIRD-PARTY-NOTICES.txt`.
