# Panels & Tenancy

Who sees which rows, several panels in one app, how a panel looks and navigates, pages of your own, and viewing the panel as someone else.

## Owners, tenants, and claims

A policy can scope rows to the actor asking. These rules resolve per actor on every request:

```rust
fn options(o: &mut Options<Self>) {
    o.owned_by(Order::owner_id); // a create stamps its creator's user key
}

fn policy() -> Policy<Self> {
    Policy::admins()
        .owner(["clerk"], Ops::READ | Ops::UPDATE | Ops::CREATE, Order::owner_id)
        .tenant(["customer"], Ops::READ, Order::customer_email, "email")
        .scope_with(["regional"], Ops::READ, |actor| {
            let warehouses: Vec<String> = actor.claim_as("warehouses")?;
            Some(field(Order::warehouse).is_in(warehouses))
        })
}
```

- **`owner`** matches the column to a person's user key (`user:42` → `42`), decoded exactly as the column's type: the user `"42"` never matches the integer `42`. An agent acting for a person matches that person's rows; an agent or a service acting for nobody gets none.
- **`tenant`** matches the column to a claim: `=` for a value, `IN` for a list. A value that doesn't decode as the column's type (`"7"` on an integer column) gives no rows, never an error. A row rule picks rows, not columns: give staff-only fields `read_roles`, as the demo's orders do for the warehouse note, who placed and handles an order, and when it was trashed, so a customer reading their own orders sees the order without them.
- **`scope_with`** takes your clause. Each clause is checked on its own before it joins the others: an error, a bare `Clause::all()`, a relation predicate, an opaque `Clause::sql`, an undeclared column, or a value its column can't hold exactly gives no rows and is logged once. An empty list is no rows.
- **Precedence:** a `deny` wins, then an `allow`, then the OR of every matching scope. When every matching scope gives no rows, the operation is denied (`403`), so an agent that holds only `clerk` and acts for nobody can't list orders. Your `access` hook runs after the policy and may still override it.
- **`o.owned_by(column)`** sets the column on create, and nobody writes it (sending it is a `403`). An actor without a user key of the column's type can't create (`403`, `refusal.no_owner`), even when another rule allows it, and doesn't see a create button or create tool. Pair it with a rule that scopes owners.
- Comparisons follow the column's collation: on a case-insensitive MySQL column, `North` matches `north`.

**Claims** are named values an actor carries: strings, integers, booleans, or lists of one of those, at most 16, names like `team_id`, and 4 KB in all. A person's come from the actor resolver on every request (`ResolvedHuman::new(roles).claim("email", user.email)`), so they follow changes at once. So do those of an agent acting for a person. An agent's or a service's that acts for nobody are fixed on its token: `Token::agent("x").claim("team_id", 7)`, `backroom:token agent:x --claim team_id=7`, `backroom tokens create … --claim 'warehouses=["ams"]'`, or `claims` in `POST /tokens`. A `--claim` value is JSON when it parses (`code="0042"` stays a string) and a plain string otherwise. An admin gives a token only claims equal to their own; a person's token takes none. `inspect` prints a hypothetical actor's rules symbolically (`owner: owner_id = user key`) and a real one's resolved (`--user`, `--token`).

These rules isolate rows, not backroom's own records: a person whose claim changes still sees their own past approvals and runs, as after a role change. For isolation across the whole panel, use panel tenancy.

## Panel tenancy

A panel serving several customers declares one tenancy, and every resource says how it relates to it:

```rust
BackroomPanel::new("main")
    .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
```

```rust
fn options(o: &mut Options<Self>) {
    o.tenant(Project::team_id); // rows belong to the tenant in this column
    // or `o.global()`: reference data every tenant reads
}
```

A custom `Resource` returns `ResourceTenancy::Column("team_id")` or `ResourceTenancy::Global` from `tenancy()`; its tenant field is a read-only, non-null integer or UUID field, which backroom stamps on create. A custom store over a database table returns `connection:table` from `ResourceStore::table_identity()`, so boot can refuse a global resource over a table a tenant-bound one also reads (a store that doesn't say is trusted: it is your code). A resource that declares neither is a boot error, and so are a nullable, writable or primary-key tenant column, a global resource reaching a tenant-bound one through a relation, a writable pivot whose table backs a resource, and a `.public()` file on a tenant-bound resource without `.public_across_tenants()`.

**Who is where.** Each actor's tenant is their `team_id` claim, an integer or a lowercase hyphenated UUID, matched exactly. People with an exempt role see every tenant. Everyone else is *bound*: to the tenant their claim names, or to none.

| Resource | Bound actor with tenant `t` | Bound actor without a tenant | Exempt actor |
| --- | --- | --- | --- |
| tenant-bound | the policy's answer, narrowed to `column = t` | nothing (`403`, `refusal.no_tenant`) | the policy's answer |
| global | list, get and export only | list, get and export only | the policy's answer |

The narrowing comes after the policy and your `access` hook, so a hook that allows everything still sees one tenant. It covers every surface: lists, search, exports, the eligible sets of relation pickers, metrics, "all matching", MCP and `Acting`.

**Writes.** A bound create stamps the tenant column, and nobody sends it. Before each write commits, backroom reads the rows back: if a hook or an action body moved a row out of its tenant, or pointed a belongs-to or a pivot at another tenant's row, the write is refused (`409 refusal.tenant_moved`, or `422` on the relation field) and rolled back. Under tenancy, writable tenant-bound stores must be transactional. A link written before tenancy that points across tenants shows as empty: to row tones too, and in a list grouped by that link the row falls in an empty group, which then shows no count or totals, while it still sorts where its stored key does.

**Uniqueness.** `unique` and `unique_within` hold within a tenant. Add the tenant column to the index (`table.unique(["team_id", "code"])`); the derived index name leads with it. `rules![unique.across_tenants()]` keeps a rule global, and its refusal tells one tenant the value exists in another.

**backroom's own records.** Approvals, runs, idempotency keys, notices and upload receipts made by a bound actor carry their tenant; those made by exempt staff, or before tenancy, are platform records that bound actors don't see. A bound admin decides, lists and counts their own tenant's approvals and runs. A request whose requester moved tenant since is refused (`refusal.tenant_changed`) when it is approved, started, replayed or downloaded. An agent or service id belongs to one tenant: its token carries the tenancy claim (a bound admin's mint fills their own; staff and `backroom:token` must give it, `--claim team_id=7`), and a second token for the same id in another tenant is refused.

**Surfaces.**

| Surface | Bound admin | Exempt admin |
| --- | --- | --- |
| Tokens | their own human tokens and their tenant's agent and service tokens | every token |
| Audit log, record activity, agent and refusal counts | refused (`refusal.tenancy_exempt`) | everything |
| View as | people bound to the same tenant; never exempt staff | as without tenancy |
| Dashboard | their tenant's approvals, runs and tokens | as without tenancy |

The shell shows the tenant beside the person's name. A person who moves tenant with a page open gets a fresh page: the old screen's writes are refused.

**Your code.** Widgets, pages, standalone actions, action bodies and hooks run your own queries. backroom checks their targets and the record they write, not their other queries: filter those yourself with `ctx.tenant()` (`ActorTenant::Bound(Some(key))`, `Exempt`, `Kernel`) or `ctx.actor.claims`. `inspect` shows each resource's tenancy and an actor's tenant (`--claim team_id=7` for a hypothetical one).

**Turning it on in an existing app:**
1. Let queued runs and pending approvals finish: work started before tenancy becomes platform work that bound people no longer see.
2. Re-mint agent and service tokens with the tenancy claim. Tokens without it stop working.
3. Replace single-column unique indexes with `(tenant, column)` ones.
4. Look for rows linking across tenants: they show as empty until you fix them.
5. Consider a database trigger or check that keeps tenant columns from changing.

## Several panels

An app can serve several panels, each its own provider with its own path, people, resources and settings:

```rust
providers.add(backroom::BackroomPanel::new("Ops").discover(module_path!()));   // `main`, at /admin
providers.add(
    backroom::BackroomPanel::new("Support")
        .id("support")
        .web_path("/support")
        .api("/api/support/v1")    // a Bearer API (none by default for a second panel)
        .mcp("/api/support/mcp")   // and MCP
        .actor_resolver(support_people)
        .discover(module_path!()),
);
providers.add(backroom::BackroomPanel::new("Portal").id("portal").web_path("/portal")); // session-only
```

- **Ids.** A panel's id (`main` by default) is what its stored rows carry: tokens, approvals, runs, audit rows, notices, uploads, quotas and OAuth clients each belong to one panel, and a token, approval or upload of one panel is unknown to another. Keep your existing panel's id `main`, and never give an id to a different panel later.
- **Mounts.** Every web, API and MCP path is a literal path, and no mount may sit under another's. Boot names the two that collide.
- **A panel at `/`.** `web_path("/")` is allowed for a single panel only. Its shell is then the app's fallback route, so the app's own routes, public files and assets win over it, and the app can't register a root fallback of its own.
- **One model, two definitions.** `impl ModelResource for Order` is every panel's. A panel can have its own:

  ```rust
  pub struct Support;
  impl backroom::PanelMarker for Support { const ID: &'static str = "support"; }

  #[backroom::resource]
  impl ModelResource<Support> for Order { /* other fields, policy and actions */ }
  ```

  `support` then takes this impl and the others keep theirs. A model whose only resource files are marked for other panels isn't brought into a panel by its `#[derive(Admin)]`.
- **Files.** A table with a managed file column belongs to one panel: another panel's resource over that table is a boot error.
- **From code.** `backroom::panel()` is the default panel and `backroom::panel_named(id)` any other. Inside a widget, hook or page, `backroom::panel_named(ctx.panel())` is the one serving the request. Commands take `--panel <id>`.
- **OAuth.** Each panel with `.oauth(..)` is its own issuer, `{origin}{web_path}` (see [`docs/oauth.md`](oauth.md)).
- **Switching.** The brand at the top of the sidebar (or at the left of the top bar) becomes a menu of the panels the signed-in person may enter: each panel's brand, in id order, as a plain link. A panel is listed when its `actor_resolver` admits the session's login. A refusal leaves it out quietly; an error, a panic or more than 2 s leaves it out with a warning. So each page load of a multi-panel shell runs every other panel's resolver once, concurrently and uncached (a cached list could still offer a panel after a role change took it away): keep resolvers cheap. The resolvers run on the page request's own task, so the 2 s limit holds only for async code that yields: a resolver that blocks its thread (synchronous I/O, heavy computation) holds the page for as long as it blocks; move such work to `tokio::task::spawn_blocking`. The menu is hidden while viewing as someone, and while the session has a live view on any panel. A tab opened before a view started keeps its menu until it reloads; following a link from it lands in that view, through the target panel's usual sign-in, so nothing is shown that the view wouldn't show anyway.

### A headless panel

A panel for agents and services alone needs no browser mount. `.no_web()` drops it; `.web_path(..)` turns it back on, and the last call wins:

```rust
providers.add(
    backroom::BackroomPanel::new("Operations")
        .id("operations")
        .no_web()
        .api("/api/operations/v2")
        .mcp("/api/operations/mcp")
        .discover(module_path!()),
);
```

- **What it serves.** Its Bearer API and MCP, with uploads, downloads and grants, and its workers, ticks, commands and `inspect`. It serves no SPA, session API, session uploads, language catalog or extension files, so it needs no session guard. With no web panel at all, `/vendor/backroom/*` isn't served.
- **Links.** Replies leave out what only a browser could open: an action's `open`, a notice's `link`, record and list links on fields and in the navigation, and a tool reply's `panel_url`. `visit`, run and approval ids, record data, external links and app paths stay. A stored panel link keeps its target, so it shows again if the panel gets a web path.
- **Boot refuses** `.oauth(..)`, `.personal_tokens(..)`, `.impersonation(..)` and view-as to or from it: each needs someone signed in to the panel.
- **Owner confirmations.** A delegated token's request that would wait for its owner's confirmation is refused with `403`, since the owner has nowhere to give it; organizational approvals still go to their approvers. `backroom:token` and `POST /tokens` say so when they mint such a token, and tool descriptions and `inspect --explain` say so beforehand.
- **Dropping the web path of a panel in use.** Settle its pending owner confirmations first: after `.no_web()` nobody can give them, and they wait until their requester withdraws them or they expire (`confirmation_ttl`). Personal and OAuth tokens already minted keep working where they did (an OAuth token for MCP stays refused on the Bearer API), and with no session left only token admins can revoke them (`DELETE /tokens/{id}` or `backroom:token-revoke`).
- **CLI.** `backroom --url https://app.example.com --api-base https://app.example.com/api/operations/v2 schema` (or `BACKROOM_API_BASE`) points one call at the mount without touching a profile; the base must be on the URL's origin.

A worked example is the downstream fixture app's operations panel, [`fixtures/downstream-app/src/headless.rs`](https://github.com/tevkert/backroom/blob/main/fixtures/downstream-app/src/headless.rs), with its test serving the app and driving the CLI against it ([`tests/headless.rs`](https://github.com/tevkert/backroom/blob/main/fixtures/downstream-app/tests/headless.rs)).

### A customer portal next to the admin panel

The demo's second panel is a customer portal at `/portal`: customers see their own orders and ask for refunds there, and `main`'s admins and ops decide them.

```rust
pub struct Portal;
impl backroom::PanelMarker for Portal { const ID: &'static str = "portal"; }
```

```rust
providers.add(
    BackroomPanel::new("Customer portal")
        .id("portal")
        .web_path("/portal")                // session-only: no Bearer API, no MCP
        .actor_resolver(customer)           // only customers, with the `email` claim
        .admin_roles(["portal_admin"])      // a role nobody holds
        .view_as_from::<User>(["main"])     // main's admins may view it as a customer
        .discover(module_path!()),
);
```

On `main`, the other side of the edge:

```rust
.impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]).target_panels(["portal"]))
```

- **The escalation.** The portal's `impl ModelResource<Portal> for RefundRequest` lets a customer file a request for one of their paid or shipped orders (`owner` rule, `user_id` set on create, the order read locked in `validate`), and `after_create` sends `main`'s admins a notice with `Notice::panel("main")`. On `main`, Approve refunds the order in the action's transaction (only while it is still the requester's, paid or shipped, and not trashed) and Decline needs a note; either one tells the customer with `Notice::panel("portal").to_user(..)`. A decided request is final.
- **Viewing the portal as a customer.** On a customer's page on `main`, an admin's "⋯" menu has "View as in Customer portal". The view is always read-only, lasts `main`'s TTL, and runs on the portal under the portal's own rules: its resolver, policies and language. `main` stays the admin's own in other tabs. Stop on the portal's banner goes back to the page the view started from.
- **The rules.** Both panels declare the edge (`target_panels` on the admin's panel, `view_as_from` on the one viewed, for the same user model), or boot names the missing side. Neither panel may declare tenancy. The admin is checked on their own panel (its roles and `can_be_impersonated`) and the person on the panel viewed (its resolver admits them), and nobody privileged on either panel is ever viewed as. The view ends, on both panels' audit logs, when it expires, when it is stopped, when the session's sign-in changes, when the admin loses access or the edge is removed, or when the person no longer qualifies. An ended view's tabs find their way back to the admin's panel. Signing out of the admin's panel ends every view of the session.

In the demo, sign in as `sam@example.net` for the portal, or as `admin@example.com` and pick "View as in Customer portal" on Sam's page in Users.

## Top-bar navigation

```rust
BackroomPanel::new("Customer portal")
    .id("portal")
    .navigation(NavStyle::TopBar)   // NavStyle::Sidebar is the default
```

A panel lists its navigation in a sidebar by default. `.navigation(NavStyle::TopBar)` puts it in a bar across the top instead, which suits a panel with a few destinations (a customer portal, a small internal tool), where the content can use the full width. A panel with many resources reads better in the sidebar.

- **The same entries.** Both layouts show the same entries in the same order: Dashboard, Approvals, your groups (`menu_order` first), and Governance (the audit log and tokens), with the same badges and the same nav links (`new_tab` included).
- **Groups become menus.** A group of two or more entries is a menu in the bar, opened by a click or the keyboard (never by hover). A group of one entry, Governance included, is a plain link with that entry's label, so a resource with no group and no siblings shows up under its own name.
- **Badges.** Inside a menu each entry shows its badge. The menu's button shows one dot in the most severe tone among them (critical, then warning, info, positive, neutral; a badge without a tone counts as warning). Screen readers hear how many entries need attention, not a sum of counts that mean different things.
- **Where you are.** The menu holding the current page is highlighted, and the page is marked inside it. Breadcrumbs move from the header to the top of the page, under the banner.
- **Room.** The bar is one line. With more entries than fit, it scrolls sideways. Keep it to about seven top-level entries, grouping the rest.
- **Small screens.** Below the `lg` breakpoint both layouts look the same: a menu button opens the full sidebar as a drawer, account menu included. The bar's own account menu, with your name, roles and tenant at its top, is for wider screens.
- **Styling.** The bar's background is `--sidebar`. In both layouts the impersonation banner and the header stick to the top together, and a list's header row sticks below them whatever their height (the shell writes it to `--shell-top` on `<html>`).

The demo's customer portal uses the top bar, with its orders and refund requests in one "Orders" menu, and `main` keeps the sidebar, so a customer's panel switcher moves between both layouts.

## Stylesheets, banners, and the Approvals link

```rust
BackroomPanel::new("demo")
    .stylesheet("/brand/theme.css")   // after backroom's own CSS (up to 4)
    .banner(notice)                   // one message above every page
```

**Stylesheets.** `.stylesheet(url)` adds a `<link rel="stylesheet">` to the shell after backroom's own CSS, with the page's CSP nonce. A panel takes up to four, each once, and each URL is a path on this host or an `https://` URL; boot refuses anything else. A stylesheet sets backroom's CSS custom properties on `:root` and `.dark`. Those properties are the contract; Tailwind classes and the DOM structure can change in any release.

- colours: `--background`, `--foreground`, `--surface`, `--muted`, `--muted-foreground`, `--border`, `--input`, `--ring`, `--positive`, `--positive-soft`, `--warning`, `--warning-soft`, `--critical`, `--critical-soft`, `--info`, `--info-soft`;
- brand: `--brand`, `--brand-foreground`, `--brand-soft`, `--sidebar`;
- fonts: `--font-sans`, `--font-mono`.

```css
:root { --sidebar: oklch(0.975 0.012 277); --font-sans: system-ui, sans-serif; }
.dark { --sidebar: oklch(0.2 0.02 277); }
```

- **Next to `.accent(..)`.** The accent's style goes before the app's stylesheets, so a stylesheet that sets `--brand` wins, and the accent still sets what the stylesheet leaves alone. Dashboard chart colours follow `.accent(..)` only (the browser computes them from it), not a stylesheet's `--brand`.
- **Plain rules.** backroom's font tokens sit in Tailwind's `@layer theme`, so an app's `:root { --font-sans: … }` must stay outside any `@layer` to win. Under a nonce-only `style-src`, an `@import` inside an app stylesheet is blocked: link each file with its own `.stylesheet(..)`. Custom properties inherit into shadow DOM, so elements with a shadow root pick up the theme too.
- **Trusted like code.** A stylesheet can restyle or hide confirmation dialogs and the read-only and impersonation banners, add text through `::before`, and send attribute values to a server through attribute selectors and `url(..)`. Serve it from this host, or from a host you control at a fixed URL.
- **Loading.** The shell waits for these stylesheets as for its own CSS, so a slow or unreachable one holds up the first render. Prefer same-origin files. A stylesheet on another host is fetched by every viewer's browser: the shell sends no referrer, but that host sees each viewer's IP address.

**Banners.** `.banner(provider)` shows one message at the top of every page, for people only:

```rust
async fn notice(ctx: &AdminContext) -> backroom::Result<Option<backroom::Banner>> {
    Ok(ctx.actor.has_role("admin").then(|| {
        backroom::Banner::new("maint-2026-12", Tone::Warning, "Maintenance **Sunday 02:00 UTC**.")
            .link("Status page", "https://status.example.com")
    }))
}
```

- **Where it runs.** The provider answers the session API's `GET …/banner` with the request's context (the viewed person's while viewing as someone). The SPA reads it when a page loads, and again when the tab comes back after a minute or more. The reply has its own ETag, so a new banner never reloads the panel's schema or loses a form's draft. The provider runs on every read: cache in it what is expensive.
- **Bounds.** The `id` is 1–64 of `A-Z a-z 0-9 . _ -`, the message is 1–500 characters of Markdown (raw HTML stays text), and the link's label is 1–40 characters with a path or `http(s)` URL. A banner out of bounds is dropped, a bad link is dropped from it, and a provider that fails, panics or takes more than 2 s shows no banner. Each is logged as a warning. The provider runs on the request's own task, so the 2 s limit holds only for async code that yields: a provider that blocks its thread holds the reply for as long as it blocks.
- **Closing.** A person may close a banner, and it stays closed in that browser, for that panel and identity, until its `id` changes. `.persistent()` has no close button. The tone is any `Tone`, and a link to an absolute URL opens in a new tab.

**The Approvals link.** The sidebar and the command palette show Approvals on a panel where approvals can happen. That is a panel with a Bearer API, MCP, personal tokens or OAuth (agents ask through them), or with an action that may ask a person for approval (`approval(by(..))` in `#[backroom::action]`, or a relation rule that isn't bots-only). Elsewhere, the link appears once the viewer has a request to see, through `/inbox`'s `has_approvals`, which reads one row when nothing else decides it.

- A hand-written `Action` that overrides `approval()` should also return `true` from `may_require_approval()`. Otherwise its panel shows the link only once a request exists, and `backroom:inspect` prints a warning beside the action.
- An agent acting in process (`Acting`, `Toolset`) on a panel with no token surface also shows the link only once its first request exists.

## Pages and settings

A page groups boards and record sections behind one sidebar entry. It is visible to whoever sees one of its blocks, or only to `.roles([..])`; `.human_only()` keeps it off MCP and from every agent and service.

```rust
BackroomPanel::new("shop")
    .page(Page::settings::<ShopSettings>(1).action::<Product>("stock_check"))
    .page(
        Page::new("operations", "Operations").group("Shop")
            .action::<Order>("check_import")
            .widget(widgets::runtime_health)
            .metric::<Order>("revenue").span(2)
            .widget(widgets::latest_orders),
    )
```

- **Boards and header actions.** Boards own their widgets and metrics: a widget placed on a page never appears on the dashboard because of it. Header actions are standalone actions.
- **Record sections.** `.record::<M>(key)` shows one record's form. The key stays on the server: the browser, MCP and the CLI address the section by its id (`.section_id(..)`). It reads through `GET /pages/{page}/sections/{section}` and saves through `PATCH` with the section's version in `If-Match`. A section is read-only without update rights, or with `.read_only()`.
- **Settings.** `Page::settings::<M>(key)` is a record section of a one-row model, titled from the resource and placed in a Settings group. Seed the row in its migration.
- **MCP and the CLI.** MCP has `pages_list`, `pages_get` and `pages_update`; the CLI has `backroom pages` and `backroom page <id> [--section s --data … --file … --if-version v]`.
- **Tabs.** `.tab("orders", "Orders", |tab| tab.widget(orders_report))` puts blocks under a tab; blocks before the first tab show above the tabs. The tab is in the URL (`?tab=orders`), and only the shown tab loads. MCP's `pages_get` still returns every item, and lists the visible `tabs` with what each holds.
- **The page's own actions.** `.standalone_action(check_links)` declares an action that belongs to no model: it runs as `page.{id}` (REST) and `page_{id}_action_{name}` (MCP), and the page's roles gate it as well as the action's. It goes in the header, unless a group places it: `.action_group("Checks", ["check_links"])` is a card of buttons, and `.actions_inline(["approve_all", "hold_all"])` is one shared input form with a button per action (each keeps its own confirm and approval). A read-only action with no input, confirm, approval or queue runs in one click.
- **Badges.** `.badge::<Order>(Tone::Warning)` (or `.badge_view::<Order>("unpaid", ..)`) counts a list on the page's sidebar link.

## Viewing as someone

An admin can see the panel exactly as one of your users does, to answer "why can't I see this?".

```rust
BackroomPanel::new("demo")
    .impersonation::<User>(|i| {
        i.auth_key(User::id)  // the column your session guard stores
            .roles(["admin"]) // who may (default: `admin_roles`)
            .ttl(std::time::Duration::from_secs(30 * 60)) // optional (default 60 min)
    })
```

- **Who, and whom.** A person holding one of `roles` may view as a user who holds none of them and none of `admin_roles`. `.can_be_impersonated(|admin, target| async move { .. })` replaces that rule. The user resource's rows and record pages offer "View as this person".
- **What it allows.** Viewing as someone is read-only unless `.writes(true)`. Even then, tokens, exports, approval decisions and requests, queued and revealing actions, and marking notices read are off. While it lasts, the panel shows a banner with the time left and a Stop button. It ends when it expires, when someone stops it, when the admin signs out or loses access, or when the person can no longer be viewed as.
- **Where it shows.** Starting and stopping are audited. With writes on, a change is recorded as the person's, with `impersonator_id` naming the admin; the audit page reads "Lena acting as Mia changed …". Filter with `?impersonated=true` or `?impersonator=user:2` on the API.
- **Only in the browser.** It needs a signed-in browser session: tokens, MCP and the CLI can't start it. Every request the panel sends carries the identity its page was built for (`X-Backroom-Identity`), so a tab left open from before can't act as the wrong person; it reloads instead.

In the demo, sign in as `lena@example.com` and pick "View as this person" on Mia's row in Users.

## Names and branding

People and bots are shown by name: `BackroomPanel::names_from(User::name)` names people (agents are named by their id), and bots get a square avatar. The panel takes your brand too: `.logo("/images/logo.svg")`, `.accent("#4f46e5")`, and `.environment("staging")` (or `.environment_warning("production")`), plus stylesheets of your own (see [Stylesheets, banners, and the Approvals link](#stylesheets-banners-and-the-approvals-link)).
