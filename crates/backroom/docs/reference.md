# API Reference

Every call of the configuration builders, one line each, grouped by the type you call it on: the
panel and what it configures, policies, a resource's options and fields, filters, views and
metrics, actions' inputs and results, widget data, the dashboard, pages and navigation. Read this
before grepping `crates/backroom/src`: it is version-matched with the crate, and the guides linked
from each section carry the examples. Signatures are shortened (`impl Into<String>` is written as a
string, a `Column<M, T>` as `M::col`). The in-process kernel (`Acting` and its builders), custom
stores and hand-written resources, the values hooks read and set, and the models laravel generates
over backroom's own tables aren't configuration calls: rustdoc documents them, and
[The Kernel from Rust](kernel.md) shows them.

For action inspection, `backroom::inspect::ExplainDecision::revision` is an `Option<u32>`.
A run decision carries the current action revision. Other decisions and older reports leave it absent.
For write preconditions, use the version from a read reply. `backroom::security::enforce::version`
applies field permissions to its input and cannot look up the tenant of a linked row.
A kernel create takes an idempotency key with `WriteBuilder::idempotency_key` or
`ResourceHandle::create_keyed`, and a retry's `Written::is_replayed` says it answered from the key.

- [Common gotchas](#common-gotchas)
- [Exact signatures](#exact-signatures) of the calls that are easiest to get wrong
- [`BackroomPanel`](#backroompanel) and what it configures: [`OAuth`](#oauth-oautho-), [`PersonalTokens`](#personaltokens-personal_tokenst-), [`Impersonation`](#impersonation-impersonationuseri-), [`AgentNotifications`](#agentnotifications-agent_notificationsn-), [`Tenancy`](#tenancy), [`Explore`](#explore-exploree-), [`Guardrails`](#guardrails-guardrailsg-), [`Assistant`](#assistant-assistanta-), [`Banner`](#banner), [`Extension`](#extension), [`Notice`](#notice)
- [`Uploads`](#uploads)
- [`Policy`](#policy), [`Clause`](#clause), [`FieldFilter`](#fieldfilter-fieldmcol)
- [`Options<M>`](#optionsm-fn-optionso-mut-optionsself) and what its calls return
- [`Fields<M>`](#fieldsm-fn-fieldsf-mut-fieldsself) and the field patches
- [`Filter`](#filter), [`View`](#view)
- [`Metric`](#metric), [`Format`](#format)
- [Actions](#actions)
- [Widgets and widget data](#widgets-and-widget-data)
- [Dashboard, pages and navigation](#dashboard-pages-and-navigation)

## Common gotchas

- **A one-hop `f.via(..)` already links to its record.** `f.via("customer_name", Order::customer_id, Customer::name)` shows the customer's name linked to that customer's page (when the viewer may open it); don't add `.link(..)` for that. Two hops show plain text.
- **The navigation badge is the first badged view, or `o.badge(tone)`.** A resource has at most one: `o.badge(tone)` counts the whole resource, `View::new(..).badge(tone)` counts that view. Two are a boot error, and so is a badge on a `Totals::Off` resource.
- **Stats cards take no size.** A `#[backroom::widget(stats = n)]` card is full width with one row per four entries; `.span(..)`, `.rows(..)` or `size(cols, rows)` on it is a boot error.
- **A local disk's identity is its resolved root.** A relative `root` resolves against the app's base path (usually the directory you start the app from). Start it from elsewhere, or move the folder, and uploads still in flight sit on a destination no disk matches: boot stops with "stale file destinations" until you restore the old configuration or set `.uploads(|u| u.allow_stale_destinations())`.
- **`Decimal` isn't an action input type.** `laravel::numeric::Decimal` has no `JsonSchema`, so `#[input] amount: Decimal` doesn't compile. Take a `String` and parse it: `amount.parse::<Decimal>()` (return `BackroomError::invalid_field("amount", "..")` when it fails). `bool`, integers, `f64`, `String`, enums, `Option<T>`, `Vec<T>` and `backroom::LongText` / `Markdown` / `Code` work as inputs.
- **Plain `#[input]` parameters need no struct.** `async fn hold(orders: Targets<Order>, #[input] reason: String, #[input(label = "Notify", help = "..")] notify: Option<bool>)` publishes the same input schema as a struct with those fields.
- **Writing `fn policy()` opts the resource out of the panel's default.** `BackroomPanel::default_policy(..)` applies only to model resources that don't write `fn policy()` (and `#[derive(Admin)]` models without a resource file); `Policy::admins()` written out is the resource's own.
- **Presentation never changes values.** `.labels(..)`, `.badge(..)`, `.empty_label(..)`, `.currency(..)` and the other display calls change only the SPA: REST, MCP, the CLI and exports send the stored value.
- **A card's value is a `Num`.** `ValueCard::new`, `.compare_with(..)`, `ProgressCard::new` and a chart's values take `impl Into<Option<Num>>`, which an `i64`, an `f64` or a `Decimal` isn't: write `Num::from(total)`, or `Num::maybe(total)` for an `Option` of one (`the trait bound Option<Num>: From<i64> is not satisfied` says this).
- **`f.tab(..)` and `f.row(..)` return nothing to chain.** `f.panel(..)` and `f.group(..)` return patches (`.columns(..)`, `.aside()`, …); a tab or a row is laid out by what's inside it.

## Exact signatures

The rest of this page shortens signatures. These are exact, as rustdoc has them (an inline bound
such as `R: Resource` stays where the code writes it), so a search for `fn computed` finds the
types; `scripts/docs-check reference` compares each with the crate, and
`scripts/docs-check signature backroom::Fields::computed` prints any method the same way.

```text
backroom::BackroomPanel
    pub fn discover(self, crate_name: impl Into<String>) -> Self
    pub fn resource<R: Resource>(self, resource: R) -> Self
    pub fn widget<W: Widget>(self, widget: W) -> Self
    pub fn dashboard(self, build: impl FnOnce(DashboardBuilder) -> DashboardBuilder) -> Self

backroom::layout::DashboardBuilder
    pub const fn columns(self, columns: u8) -> Self
    pub fn widget<W: Widget>(self, widget: W) -> Self

backroom::Options
    pub fn search(&mut self, columns: impl IntoColumns<M>) -> &mut Self

backroom::Fields
    pub fn field<T>(&mut self, column: Column<M, T>) -> FieldPatch<'_, M, T>
    pub fn computed<R, V, F>(&mut self, name: &'static str, reads: R, value: F) -> ComputedPatch<'_, M, V>
        where R: ComputedReads<M>, V: ComputedValue, F: Fn(R::Values) -> V + Send + Sync + 'static
    pub fn via<P: ViaPath<M>, N: Model, T>(&mut self, name: &'static str, path: P, column: Column<N, T>) -> ViaPatch<'_, M>

backroom::data::ValueCard
    pub fn new(value: impl Into<Option<Num>>, format: Format) -> Self
    pub fn compare_with(self, previous: impl Into<Option<Num>>, label: impl Into<String>) -> Self

backroom::data::ProgressCard
    pub fn new(value: impl Into<Option<Num>>, target: impl Into<Num>) -> Self

backroom::data::ChartData
    pub fn series<V: Into<Option<Num>>>(self, label: impl Into<String>, values: impl IntoIterator<Item = V>) -> Self

backroom::data::Num
    pub fn maybe<T: Into<Self>>(value: Option<T>) -> Option<Self>

backroom::BackroomError
    pub fn invalid_field(field: impl Into<String>, message: impl Into<Text>) -> Self
    pub fn invalid(message: impl Into<Text>) -> Self
    pub fn forbidden() -> Self

backroom::ActionResponse
    pub fn message(message: impl Into<String>) -> Self
```

## `BackroomPanel`

Guides: [getting-started.md](getting-started.md), [authorization.md](authorization.md).

**Identity and mounts**
- `new(name)` — a panel at `/admin`, no admin roles (nobody administers it until `.admin_roles(..)`).
- `id(id)` — the panel id (`main` by default, `[a-z][a-z0-9_-]{0,63}`); several panels need distinct ids.
- `web_path("/admin")` — the SPA mount (turns it on again after `no_web()`). Not `/vendor`, `/vendor/backroom` or below it: that's where backroom serves the browser's files, and boot refuses it.
- `no_web()` — no SPA or session API: a headless panel with only its Bearer API and MCP. Boot refuses it with `oauth(..)`, `personal_tokens(..)`, `impersonation(..)` and view-as.
- `api(path)` / `no_api()` — the Bearer API mount under `/api/` (`main`: `/api/admin/v2`).
- `mcp(path)` / `no_mcp()` — the MCP endpoint under `/api/` (`main`: `/api/admin/mcp`).
- `logout_path("/logout")` — your sign-out `POST` route; the account menu shows "Sign out" only with it.

**Resources and discovery**
- `discover(env!("CARGO_CRATE_NAME"))` — registers every `#[derive(Admin)]` model and resource file of a crate (in tests, `module_path!()`).
  A resource file for one panel writes `impl ModelResource<P> for M` with a marker type `P` that implements `backroom::PanelMarker` (its `const ID` is the panel's id); on that panel it outranks an unmarked file for the same model.
- `resource(r)` — registers a hand-written `Resource`.
- `default_policy(Policy<()>)` — the policy of every model resource that doesn't write `fn policy()` (default `Policy::admins()`); see [authorization.md](authorization.md#a-panel-wide-default-policy).
- `tenancy(Tenancy::claim("team_id").exempt(["platform"]))` — mandatory panel tenancy ([`Tenancy`](#tenancy)).
- `explore(|e| ..)` — the panel's Explore limits ([`Explore`](#explore-exploree-)).
- `guardrails(|g| ..)` — agents' hourly budgets and the circuit breaker a spent one trips ([`Guardrails`](#guardrails-guardrailsg-), [authorization.md](authorization.md#agent-guardrails)).
- `assistant(|a| ..)` — a chat drawer whose agent works on the panel for the person who asks (feature `ai`, needs `guardrails`; [`Assistant`](#assistant-assistanta-)).

**People and roles**
- `admin_roles(["admin"])` — roles that administer the panel (tokens, audit, approvals).
- `roles_from(User::role)` / `roles_from_enum(User::role)` — panel roles from a column of the session user.
- `actor_resolver(|user_id| async { .. })` — panel roles from your own lookup.
- `names_from(User::name)` / `actor_names(|ids| async { .. })` — display names of people.
- `allow_self_approval(bool)` — a requester may approve their own request (default `false`).
- `impersonation::<User>(|i| ..)` / `view_as_from::<User>(["main"])` — "View as" another person (read-only by default).
- `personal_tokens(|t| ..)` — people mint delegated tokens for their own agents.
- `oauth(|o| ..)` — OAuth 2.1 sign-in for the CLI and MCP clients ([oauth.md](oauth.md)).
- `confirmation_ttl(Duration)` — how long an agent's request waits for its person (60 s – 7 d).
- `max_active_runs(n)` — queued or running runs per requester (default 20).
- `agent_notifications(|n| ..)` — agents and services may send notices.
- `agent_panel_links(bool)` — whether MCP and `Toolset` replies to an agent or service acting for no person carry a link into the panel (default `false`; people always get one).
- `on_approval(|event| async { .. })` — runs after each approval event commits.

**Look and navigation**
- `brand("Acme")`, `logo("/logo.svg")`, `accent("#4f46e5")`.
- `environment("staging")` / `environment_warning("production")` — a label under the brand (1–24 characters).
- `dashboard_title("Operations")` — the home dashboard's name everywhere it shows (1–40 characters, trimmed).
- `menu_order(["Shop", "Content"])` — these navigation groups first, in this order.
- `navigation(NavStyle::TopBar)` — a top bar instead of the sidebar.
- `nav(NavLink::path("Horizon", "/horizon").group("Ops"))` — a link of your own ([`NavLink`](#navlink)).
- `stylesheet(url)` (at most 4), `banner(provider)` ([`Banner`](#banner)), `extension(Extension::new(..))` ([`Extension`](#extension), [extensions.md](extensions.md)).
- `timezone(tz)` — the panel's clock for "today", presets and date buckets (default UTC).

**Languages, pages, dashboard, files**
- `language("ru")`, `translations(laravel::embed!("lang"))`, `default_locale("ru")`, `locale_from(User::locale)`, `locale_resolver(..)`.
- `page(Page::new("ops", "Operations"))` ([`Page`](#page)), `widget(my_widget)`, `dashboard(|d| ..)` ([`DashboardBuilder`](#dashboardbuilder-dashboardd-)).
- `uploads(|u| ..)` — upload settings ([`Uploads`](#uploads)).

### `OAuth` (`.oauth(|o| ..)`)

Guide: [oauth.md](oauth.md).

- `roles(["admin"])` — who may authorize apps (default: anyone the actor resolver admits).
- `max_mode(AccessMode::Standard)` — the most an authorized app may do (default `Full`).
- `max_ttl(Duration)` (1 h – 366 d, default 30 d), `max_per_user(n)` (1–100, default 20) — tokens a person may hold.
- `registration(bool)` — MCP clients may register themselves (default `true`); `registrations_per_hour(n)`, `registrations_per_source(n)`, `max_clients(n)` bound it.
- `redirect_uris([..])` — redirect URIs beyond loopback that clients may use, matched exactly.

### `PersonalTokens` (`.personal_tokens(|t| ..)`)

- `roles(["support"])` — the roles a personal token may carry (each also held by the person now); boot needs one.
- `max_mode(AccessMode::Standard)` (default `Full`), `max_ttl(Duration)` (default 90 d), `max_per_user(n)` (default 10).

### `Impersonation` (`.impersonation::<User>(|i| ..)`)

- `roles(["admin"])` — who may impersonate (default: the panel's admin roles).
- `auth_key(User::id)` — the column the session guard stores for a login.
- `can_be_impersonated(|admin, target| ..)` — who may be impersonated by whom (replaces the default rule).
- `target_panels(["support"])` — other panels whose people the impersonators may view, read-only.
- `ttl(Duration)` (default 60 minutes), `writes(bool)` (default `false`: read-only).

### `AgentNotifications` (`.agent_notifications(|n| ..)`)

- `from(["notifier"])` — agent and service tokens holding one of these roles may send.
- `to(["ops"])` — the roles their notices may go to.
- `per_hour(n)` — notices per sender per clock hour (default 20).

### `Tenancy`

- `Tenancy::claim("team_id")` → `.exempt(["platform"])` — tenancy by a token or session claim; exempt roles see across tenants.

### `Explore` (`.explore(|e| ..)`)

- `per_hour(people, agents)` — requests per clock hour for a person, then for an agent or service (default 1,000 and 60).
- `concurrent(n)` — requests running at once in this process (default 4).

### `Guardrails` (`.guardrails(|g| ..)`)

Guide: [authorization.md](authorization.md#agent-guardrails). Every budget is off until set.

- `mutations_per_hour(n)`, `targets_per_hour(n)` — writes, and records they touch, per agent token in a rolling hour; spending one trips the token, which then only reads until a person clears it.
- `denied_burst(count, Duration)` — trips a token refused (`403`) `count` times within the window (1 minute – 1 hour).
- `notify_roles(["admin"])` — who gets a notice of a trip, beside the person the token acts for.
- `services(bool)` — budget service tokens too (default `false`); `per_owner(bool)` — one person's delegated agents also share a budget (default `false`).

### `Assistant` (`.assistant(|a| ..)`)

Guide: [ai.md](ai.md#an-assistant-in-the-panel). With the `ai` feature.

- `roles(["editor"])` — who gets it, and the most it may hold (required).
- `max_mode(AccessMode::Standard)` — the most it may do, up to which each person chooses (default `Full`; the choice starts at `Standard`).
- `resources(["articles"])`, `only(["articles_list"])` — fewer tools.
- `all_tools()` — send every tool at every step, instead of [loading a resource's when it's needed](ai.md#many-tools) in a panel with more than 40 tools or 32 KB of them, where some belong to a resource or a page.
- `name("Shop helper")` — what people call it, in place of "Assistant" (at most 40 characters); `welcome(text)` — what an empty conversation says (at most 500; default: nothing); `suggestions(["What waits for review?"])` — prompts it offers, each sent with one click (at most 6, of at most 200).
- `instructions(text)` — what the model is told about its work, after backroom's own (`backroom::ai::instructions()`, or `backroom::ai::progressive_instructions()` in a panel whose tools it gets in parts).
- `provider(..)`, `fallback(..)`, `model(..)` — which model answers (default: the application's AI configuration).
- `max_steps(n)` (default 10, at least 2; loading a resource's tools takes one), `max_tokens(n)` per step (default 2,048), `timeout(Duration)` for a whole answer (default 1 minute, at most 10).
- `prompts_per_hour(n)` — per person in a clock hour (default 30).

### `Banner`

- `Banner::new(id, Tone::Warning, "Maintenance **Sunday**.")` → `.link("Status", url)`, `.persistent()` (not dismissible) — what the provider given to `BackroomPanel::banner(provider)` returns.

### `Extension`

Guide: [extensions.md](extensions.md).

- `Extension::new("geo", laravel::embed!("extensions/geo"))` → `.abi(1)` (required), `.module("geo.js")`, `.lazy_module("geo-pricing.js", ["geo-pricing"])` (an entry only the forms and screens that use one of its tags load; at most 4 entries in all), `.stylesheet("geo.css")`, `.element("geo-picker")`, `.shell_element("geo-status")`, `.shell_element_for("geo-status", ["ops"])`, `.check(|ctx| ..)` (a boot check of your own).

### `Notice`

- `Notice::new("Export ready")` → `.body(..)`, `.tone(Tone::Positive)`, `.link(Link::..)`, `.to_user(user_id)`, `.to_roles(["ops"])`, `.tenant(key)`, `.panel("support")`, then `.send().await` (inside the caller's transaction when one is open).

## `Uploads`

On the panel, `BackroomPanel::uploads(|u| ..)`:
- `disk("s3")` (default: laravel's default disk), `namespace("backroom")`, `private_remote("s3")`, `allow_stale_destinations()` (see the local-disk gotcha [above](#common-gotchas)).
- `ttl(..)`, `discard_after(..)`, `horizon(..)`, `timeout(..)` — how long unused uploads, replaced files and tombstones live, and the bound on one write.
- `per_hour(bytes)`, `agents_per_hour(bytes)`, `concurrent(n)`, `per_actor(n)`, `mcp_inline(bytes)`.
- `max_artifact_size(bytes)`, `artifact_ttl(..)`, `artifact_disk(..)` — files actions stage as artifacts.

## `Policy`

Guide: [authorization.md](authorization.md).

- `Policy::human_admins()` — human admins get everything; their agents get nothing.
- `Policy::admins()` — the default: admins get everything, and an agent acting for one gets what that admin may do.
- `Policy::deny_all()` / `Policy::none()` — nobody, admins included.
- `.allow(["role"], ops)` / `.deny(["role"], ops)` — grant or refuse `ops` (a deny wins).
- `.deny_agents(ops)` — refuse `ops` to every agent and service; people keep what the other rules give them.
- `.scope(["role"], ops, clause)` — `ops` on the rows `clause` matches.
- `.owner(["role"], ops, M::user_id)` / `.tenant(["role"], ops, M::team_id, "team_id")` / `.scope_with(["role"], ops, |actor| ..)` — rows resolved per actor.
- `Ops::LIST`, `GET`, `CREATE`, `UPDATE`, `DELETE`, `EXPORT`, `ACTIONS`, `RESTORE`, `FORCE_DELETE`; `Ops::READ` (list, get, export), `Ops::WRITE` (create, update, delete), `Ops::ALL`.

### `Clause`

- `Clause::all()`, `Clause::all_of([..])`, `Clause::sql(reads, condition)`, `Clause::from_expr(expr)`; combine clauses with `&` and `|`.
- `Clause::has(M::relation, inner)` / `doesnt_have(..)`, `Clause::related(M::fk, inner)` / `not_related(..)` — relation predicates (filters and views only, never a policy scope).
- `Clause::eq_today(M::date)`, `lt_today(M::date)`, `lte_today(M::date)`, `gt_today(M::date)`, `gte_today(M::date)`, `before_days(M::date, n)`, `after_days(M::date, n)` — a date, date-time or timestamp against the start of a day on the panel's clock, resolved per request. Allowed in views, named filters, metric filters, widget queries, `options_from` row tones and form conditions. Refused in policy scopes, `base_query`, `default_filters`, `Clause::has(..)` and list links.
- `Clause::col_lt(M::a, M::b)`, `col_lte(..)`, `col_gt(..)`, `col_gte(..)`, `col_eq(..)`, `col_ne(..)` — two stored columns of a row (`FilterExpr::Columns` with a `ColumnOp`): numbers, the same kind of date, or bools, enums, UUIDs and keys for equality; never text; a null never matches.

### `FieldFilter` (`field(M::col)`)

- `field(M::col).eq(v)`, `.ne(v)`, `.gt(v)`, `.ge(v)`, `.lt(v)`, `.le(v)`, `.is_in([..])`, `.is_null()`, `.is_not_null()` — each a `Clause`.
- `field(M::date).before(RelativeDate::days_ago(n))`, `.on_or_before(..)`, `.after(..)`, `.on_or_after(..)` (`RelativeDate::today()`, `RelativeDate::days_ago(n)`, `RelativeDate::days_ahead(n)`, at most 730) — relative dates, allowed where the `Clause` date calls are.

### `RelativeDate`

- `RelativeDate::today()`, `RelativeDate::days_ago(n)`, `RelativeDate::days_ahead(n)` (at most 730 days) — a day on the panel's clock, for `FieldFilter`'s date calls.

## `Options<M>` (`fn options(o: &mut Options<Self>)`)

Guide: [resources-and-fields.md](resources-and-fields.md).

- `slug("orders")`, `label("Order")`, `plural_label("Orders")`, `icon("box")`.
- `title(M::col)`, `subtitle(M::col)` — a record's title and its line under it in global search.
- `group("Shop")`, `nav_order(-10)`, `navigation(false)` — the navigation entry (hidden resources stay in ⌘K and pickers).
- `badge(Tone::Warning)` — the navigation badge counts the whole resource (or use one view's `.badge(..)`).
- `search(cols)`, `global_search(false)`, `sortable(cols)` — exactly these columns (replacing the inferred ones).
- `default_sort(M::col, Direction::Desc)`, `per_page([25, 50, 100])` (the first is the default; 1–100 each).
- `then_sort(M::col, Direction::Asc)` — a tie-breaker for the default sort, after `default_sort(..)`; repeat it for more. Only the default sort takes them (not a sort by the reorder position), and its pages go by offset.
- `default_filters(clause)` — the filters the list opens with.
- `quick_filters(("in_stock", M::status))` — up to three filters (by name, or a field's own) kept one click away beside the list's search; `quick_filters(())` keeps none.
- `large_table()`, `totals(Totals::UpTo(n) | Exact | Off)`, `agent_export_limit(Some(n))`.
- `related(Child::parent_id)` / `related_morph(id, Child::kind, "post", Child::subject_id)` / `related_through(Through::fk, Target::fk)` → a [`RelatedPatch`](#relatedpatch-orelated); `related_through(..)` is a read-only tab of rows reached through a join model.
- `soft_deletes(M::archived_at)`, `hard_deletes()`, `duplicate()` → a [`Duplicate`](#duplicate-oduplicate).
- `owned_by(M::user_id)` — stamps the creator's user key on create.
- `tenant(M::team_id)` / `global()` — under panel tenancy: tenant-bound, or reference data every tenant reads.
- `widget(record_widget)` — a record widget strip; `list_widget(widget)` → a [`ListPlacement`](#listplacement-olist_widget) — a widget above the list.
- `link("View in shop", builder, cols)` → a [`RecordLinkPatch`](#recordlinkpatch-olink) — a record link.
- `row_tone(clause, Tone::Warning, "Overdue")` — tints and labels the list rows the clause matches (up to 8; the first match wins).
- `row_buttons([..])` → a [`RowButtonsPatch`](#rowbuttonspatch-orow_buttons) — up to three row menu entries shown as buttons beside `⋯`.
- `transitions(M::status, |t| { … })` — bind actions to one protected column. See [Transitions](actions.md#transitions).
- `reorderable(M::position)` → a [`ReorderPatch`](#reorderpatch-oreorderable) — people drag rows into order.
- `group_by((M::status, M::placed_on))`, `default_group_by(M::status)` or `default_group_by((M::placed_on, GroupUnit::Month))` — the fields a list may be grouped by (`?group_by=`), and the grouping the panel opens it with.
- `preview_changes(false)` — the create and edit forms don't offer "Preview changes" (shown by default).
- `import(|i| ..)` — CSV and JSONL imports ([`ImportConfig`](#importconfig-oimporti-)).
- `aggregates(|a| ..)` / `aggregates_off()` — Explore on this resource ([`Aggregates`](#aggregates-oaggregatesa-)), or none.
- `screens(|s| ..)` — extension elements that replace the list, the Details tab or part of the forms ([`Screens`](#screens-oscreenss-)).

### `Transitions` (`o.transitions`)

- `t.action(action)` returns a `TransitionPatch` for a registered action.

### `TransitionPatch` (`t.action`)

- `from(values)`, `from_null()` and `from_actor()` add allowed sources.
- `to(value)`, `to_null()` and `to_actor()` choose the single destination.
- With feature `testing`, `backroom::testing::before_transition_guard(hook, fut)` runs the
  asynchronous hook once in the transaction before the conditional writes and their savepoint.

### `RelatedPatch` (`o.related(..)`)

- `label(..)`, `name("open_orders")` (the tab's id, so two lists of one child can coexist), `columns((..))` (at most 6), `filter(clause)` (a static clause on the child), `latest(Child::created_at)` (a latest-child panel instead of a tab).

### `RecordLinkPatch` (`o.link(..)`)

- `primary()` (the record header's button), `row_only()`, `detail_only()`, `name("shop")` (the `@name` key).

### `RowButtonsPatch` (`o.row_buttons(..)`)

- `with_icons()` (an icon before each label) or `icons_only()` (the icon alone, the label as its tooltip).

### `ReorderPatch` (`o.reorderable(..)`)

- `within(M::book_id)` — orders rows separately per value of a column (a book's chapters).

### `Duplicate` (`o.duplicate()`)

- `except((M::code,))` — leaves these columns out of the copy too.

### `ListPlacement` (`o.list_widget(..)`)

- `sync_list()` — hands the widget the list's filters, view, search and trash mode.

### `ImportConfig` (`o.import(|i| ..)`)

- `ImportConfig::new()` — the defaults the closure starts from: CSV and JSONL, create only, matched on the key.
- `formats(..)`, `modes(..)`, `match_on(M::sku)`, `columns((..))` (an allow-list on top of the write gates), `roles([..])`.
- `alias(M::number, ["Order #"])` — add import spellings for a field or lookup. CSV templates use the first spelling.
- `resolve(M::product_id, Product::sku)` — accept `product_id.sku` as a lookup against eligible products. `alias("product_id.sku", ["Product SKU"])` gives the lookup its own spelling. The original `product_id` still takes raw keys.
- `max_size(bytes)`, `max_rows(n)`, `chunk(n)`, `max_errors(n)`, `max_denied(n)`, `check_ttl(Duration)`.
- `agents_max_rows(n)` — the row cap for an agent's or a service's file (default 1,000, or `max_rows` when that is less); `human_only()` — people only.
- `approval_above(rows, ["admin"])` — a commit that may write more rows waits for an approval.
- `queue(QueueSpec::new())` ([`QueueSpec`](#queuespec)), `after_import(|ctx, summary| async { .. })`, `after_import_timeout(Duration)`.

### `Screens` (`o.screens(|s| ..)`)

Guide: [Screens](extensions.md#screens). Each mode once per resource; `o.screens` may be called again and adds to the same set.

- `index("geo-board", (M::title, M::status))` → an [`IndexScreenPatch`](#indexscreenpatch-sindex) — the list's body; the fields are what the element draws.
- `detail("geo-review")` → a [`DetailScreenPatch`](#detailscreenpatch-sdetail) — the Details tab's body.
- `create("geo-card", (M::name, M::website))`, `edit("geo-card", (M::name, M::website))` → a [`FormScreenPatch`](#formscreenpatch-screate-sedit) — the element edits these fields of the create or edit form; the others stay standard below it.

### `IndexScreenPatch` (`s.index(..)`)

- `optional("author_email")` — fields drawn when the person may read them, left out otherwise (the others are required: without one, the person gets the table); may be called again.
- `label("Board")` — the custom option of the list's toggle (default "Custom view").

### `DetailScreenPatch` (`s.detail(..)`)

- `label("Review")` — the custom option of the Details tab's toggle (default "Custom view").

### `FormScreenPatch` (`s.create(..)`, `s.edit(..)`)

- `label("Identity")` — the screen's accessible name and its "Use standard fields for …" button (default: the resource's label).

### `QueueSpec`

- `QueueSpec::new()` → `.connection("redis")`, `.queue("imports")`, `.timeout(seconds)`, `.start_within(seconds)`.

### `Aggregates` (`o.aggregates(|a| ..)`)

- `dimensions((M::status, M::placed_on))`, `measures((M::total_cents,))` — what Explore may group by and add up.
- `roles(["analyst"])`, `human_only()`, `all_time()`, `per_hour(n)`, `timeout(Duration)`.

## `Fields<M>` (`fn fields(f: &mut Fields<Self>)`)

**The field list**
- `f.derived(name, reads, evaluator)` → a [`DerivedPatch`](#derivedpatch) for a plain-text display on the form.
- `f.field(M::col)` → a [`FieldPatch`](#fieldpatch-ffieldmcol); fields named here come first, in call order.
- `f.list((M::a, "computed", M::b))` — the list's columns, exactly, in order.
- `f.export((..))` — the default export columns when an export names no `?fields=`.
- `f.remove((..))`, `f.only((..))` — drop fields, or keep only these (the key always stays).
- `f.human_only((..))` — keep several columns from agents and services at once (1–12).
- `f.tab("Billing", |f| ..)` — a tab of the form and the record page (it returns nothing to chain).
- `f.panel("Shipping", |f| ..)` → a [`PanelPatch`](#panelpatch-fpanel).
- `f.group("restock", |f| ..)` → a [`GroupPatch`](#grouppatch-fgroup): fields laid out together with no card or title; the key (`[a-z][a-z0-9_-]`, at most 40) is an identity, never shown.
- `f.row(|row| ..)` — panels and groups side by side, in the stacks of a [`FormRow`](#formrow-frow) (it returns nothing to chain).
- `f.related(..)` / `f.related_morph(..)` / `f.related_through(..)` — the `Options` tabs, declared in `fn fields`, → a [`RelatedTabPatch`](#relatedtabpatch-frelated).

**Derived fields**
- `f.computed("domain", (M::email,), |(email,): (String,)| ..)` → [`ComputedPatch`](#computedpatch-fcomputed).
- `f.via("customer_name", Order::customer_id, Customer::name)` (or a two-column path) → [`ViaPatch`](#viapatch-fvia).
- `f.count("orders", Order::customer_id)` / `f.sum("revenue", Order::customer_id, Order::total)` → [`AggregatePatch`](#aggregatepatch-fcount-fsum).
- `f.many(Article::tags)` → [`ManyPatch`](#manypatch-fmany).
- `f.inline_related("lines", OrderLine::order_id)` → [`InlinePatch`](#inlinepatch-finline_related).

### `PanelPatch` (`f.panel(..)`)

- `columns(1..=4)` (default 2), `aside()` (a right-hand column on every tab), `collapsed()`, `collapsible()`, `description(..)`, `form_element("geo-pricing")` (an extension element edits the panel's fields on the create and edit forms, [Form elements](extensions.md#form-elements)).

### `GroupPatch` (`f.group(..)`)

- `columns(1..=4)` (default 2), `form_element("geo-pricing")` (as on a panel).

### `FormRow` (`f.row(..)`)

- `stack(1..=3, |f| ..)` — a stack of panels and groups, by weight; a row has two or three. They sit side by side once the narrowest stack gets 14 rem, one under the other below that ([the widths](resources-and-fields.md#rows-and-groups)).

### `RelatedTabPatch` (`f.related(..)`)

- `label(..)`, `name(..)`, `columns((..))`, `filter(clause)`, `latest(Child::created_at)` — as on [`RelatedPatch`](#relatedpatch-orelated).

### `DerivedPatch`

- `.label(text)`, `.read_roles([..])`, `.human_only()` — label and access, intersected with access to every input.
- `.inline(name, columns)` — add the ordered draft rows of this inline field, with only the declared columns.

### `DraftValues`

- `draft.get(M::col)` decodes a declared column into `Option<T>`. Missing or undeclared inputs yield `None`.
- `draft.rows(name)` returns a slice of the declared inline drafts. `draft.today()` is the panel date captured for this attempt. In a server value or save hook, `AdminContext::today()` reads that same date.

### `DependentOptionsProvider` and `DraftEvaluator`

- An async function of `(&AdminContext, &DraftValues)` implements `DependentOptionsProvider` (`provide`, associated types `Label` and `Future`) when it returns `backroom::Result<Vec<(T, L)>>`. Return at most 200 distinct values and their labels.
- A function returning `backroom::Result<Option<String>>` implements `DraftEvaluator` (`evaluate`, associated type `Future`). Return `None` for missing prerequisites. Both callbacks must use scoped reads without locks or side effects.

### `FieldPatch` (`f.field(M::col)`)

**Labels and visibility**
- `label(..)`, `help(..)` (also the schema's description), `placeholder(..)` (form inputs only).
- `hide_on_index()`, `show_on_index()`, `optional_on_index()`, `hide_on_detail()`, `hide_on_create()`, `hide_on_update()`, `only_on_forms()`, `only_on_detail()`, `except_on_forms()`, `hidden()`.
- Its tab and panel are the ones it's declared in; `span(n)` / `span_full()` widen it in its panel.

**Writes and validation**
- `read_only()`, `read_only_on_update()`, `required(bool)`, `nullable(bool)`, `default(v)`, `text()`.
- `writable()` — opens a stamped timestamp to writes (backdating); an omitted value keeps the stamp. Not with `read_only()`.
- `rules(rules![..])`, `create_rules(..)`, `update_rules(..)` (the rules: [`Rule`](#rule-rules)).
- `default_with(|ctx| ..)`, `set_on_create(|ctx| ..)`, `set_on_save(|ctx| ..)`, `slug_from(M::name)`, `slug_from_ascii(..)`.
- `default_actor_key()`, `stamp_actor_on_create()`, `stamp_actor_on_save()` — the actor's user key.
- `visible_when(clause)`, `clear_when_hidden()`, `readonly_when(clause)`, `required_when(clause)`.
- `options_depends_on((M::col,), provider)` — choices for a text or integer field based on declared inputs, checked again when a controller or the selection changes. Neither the choice field nor any of its inputs can be a transition column, even if another registration of the table declares the transitions.
- `choices([(0, "Low"), (1, "High")])` (integers), `options_with(provider)` (values offered per request).
- `summary(SummaryOp::Sum)` (`Avg`, `Count`, `Min`, `Max`) — a total under the column and under each group header, computed when the list's total is exact.
- `editable_on_index()` — a bool, an enum of up to 6 values or an integer with up to 6 `choices`, edited in its list cell (not on a conditional field, a condition's controller or the title).
- `relatable_scope(clause)`, `scoped_by(..)`, `create_inline()` — belongs-to pickers.
- `min_items(n)`, `max_items(n)`, `min_entries(n)`, `max_entries(n)`, `raw_json()` — JSON shapes.

**Access**
- `read_roles(["admin"])`, `write_roles(["admin"])`, `human_only()`, `redact()`, `password()`.

**Querying**
- `sortable(bool)`, `filterable(bool)`, `searchable(bool)`, `search_mode(SearchMode::Prefix)`, `sort_by(cols)`, `sort_by_path(M::json, "a->b")`.
- `nulls_first()` / `nulls_last()` — where `NULL` values sort, in both directions.

**Display** (one display per field; hints combine with any)
- `labels([(value, "Label")])` — words for enum values, or for a boolean's `true` and `false`: `.labels([(true, "Visible"), (false, "Hidden")])`.
- `badge([(value, Tone::Positive)])` — a badge per value: enums, strings, and booleans (`.badge([(true, Tone::Positive), (false, Tone::Neutral)])`; with `.labels(..)` the badge shows the label, else Yes / No).
- `email()`, `url()`, `currency("EUR")`, `currency_minor_units("EUR")`, `code()`, `markdown()`, `toggle()` (a nullable stamp as a switch), `image_url()`, `bytes()`, `compact()`, `progress(max)`, `relative()`, `color()` (a `#rrggbb` text value, checked on every write).
- `copyable()`, `truncate(n)` (1–1000), `link_label("Visit")`, `code_lang("json")`.
- `empty_label("Unassigned")` — what an empty value (`null` or `""`) shows in lists and on the record instead of "—" (1–40 characters, trimmed).
- `tooltip("Units on hand")` — a column's explanation, behind an info button beside its list header (1–200 characters, trimmed; app text).
- `link(builder, cols)` — links the value per record.
- `element("geo-picker")` — an extension element renders the control and the value.
- `display_element("geo-track")` or `display_element(DisplayElement::new("geo-track").min_width(11.0).grow(2.0))` ([`DisplayElement`](#displayelement)) — an extension element draws the value in list cells, related tables, the record, the peek and asides; forms keep their editor ([Display elements](extensions.md#display-elements)). Refused on passwords, files, relations, many, inline and relation-derived fields, the title (or the key without one) and `editable_on_index` fields.

**Files** ([Uploads](#uploads))
- `file(Accept::..)`, `image()`, `disk("s3")`, `directory("avatars")`, `max_size(bytes)` (default 10 MiB, at most 2 GiB), `public()`, `public_across_tenants()`, `keep_files()`.
- `store_original_name(M::col)` (a string column, `FileColumn`), `store_size(M::col)` (an integer column, `SizeColumn`) — each upload stores the file's name (cut to 255 characters or the tightest `max_length` the write applies) and size in bytes there; clearing the file clears them. The columns become read-only, readable only by those who read the file (computed fields over them too), redacted with a redacted file. The resource that binds them owns the file's column and both of theirs: every other discovered resource over the table leaves all three out, and boot refuses one that names any of them (a field, a list or export column, a sort, a filter, a search, an import column or a computed field's read), naming both resources. Tables match by bare name and columns in any case. A hard or force delete through another resource over the table is refused with `409` (`refusal.delete_owned_file`) unless the owner's file is `.keep_files()`. Non-null columns need a file every create attaches; the name column takes only `max_length` rules, the size column none.

### `ComputedPatch` (`f.computed(..)`)

- `label(..)`, `help(..)`, `show_on_index()` (otherwise in the Columns menu, off), `optional_on_index()`, `hide_on_index()`, `hide_on_detail()`, `hide_on_update()`, `except_on_forms()`, `read_roles([..])`, `human_only()`.
- `sort_by(cols)`, `sort_by_path(M::json, "a->b")`, `search_in(cols)` — subsets of the columns it reads.
- `element(..)`, `display_element(..)`, `email()`, `url()`, `currency(..)`, `currency_minor_units(..)`, `code()`, `image_url()`, `bytes()`, `compact()`, `progress(max)`, `relative()`, `copyable()`, `truncate(n)`, `empty_label(..)`, `link_label(..)`, `code_lang(..)`, `badge([..])`, `link(builder, cols)`, `tooltip(..)`.

### `ViaPatch` (`f.via(..)`)

- `label(..)`, `help(..)`, `show_on_index()`, `optional_on_index()`, `hide_on_index()`, `hide_on_detail()`, `hide_on_update()`, `except_on_forms()`, `read_roles([..])`, `human_only()`, `target("slug")`.
- `sortable(bool)`, `searchable(bool)`, `filterable(bool)`, `nulls_first()`, `nulls_last()`.
- `image_url()`, `copyable()`, `truncate(n)`, `empty_label(..)`, `link_label(..)`, `badge([..])`, `link(builder, cols)`, `tooltip(..)`. Labels and the badge type come from the target column.

### `AggregatePatch` (`f.count(..)`, `f.sum(..)`)

- `label(..)`, `help(..)`, `show_on_index()`, `optional_on_index()`, `hide_on_update()`, `except_on_forms()`, `read_roles([..])`, `human_only()`, `target("slug")`, `sortable(bool)`.
- `currency(..)`, `currency_minor_units(..)`, `bytes()`, `compact()`, `progress(max)`, `tooltip(..)`.
- `filter(clause)`, `filter_with(reads, shape, |ctx| ..)` (a clause built per viewer; `shape` names the SQL filter shape).

### `InlinePatch` (`f.inline_related(..)`)

- `fields((..))` (the columns a row edits, 1 to 12), `order_by(col)` (an integer column the kernel numbers), `max_items(n)` (at most 50).
- `label(..)`, `help(..)`, `read_roles([..])`, `write_roles([..])`, `human_only()`, `hide_on_detail()`, `target("slug")`. A child's hooks and policy see `AdminContext::inline_parent()`.

### `ManyPatch` (`f.many(..)`)

- `label(..)`, `help(..)`, `show_on_index()`, `hide_on_index()`, `hide_on_detail()`, `hide_on_create()`, `target("slug")`.
- `read_roles([..])`, `write_roles([..])`, `human_only()`, `read_only()`, `redact()`.
- `relatable_scope(clause)`, `create_inline()`, `filterable(bool)`, `max_items(n)`.
- `as_tab()`, `columns((..))`, `pivot((..))` — the related records as a tab, with the join row's columns.
- `approval(rule)` — attaches and detaches wait for an approval; `no_approval()` says out loud that they don't (the default).

### `Rule` (`rules![..]`)

`rules![..]` takes these, each written as its call (`rules![max_length(200), unique.index("users_email_unique")]`):
- `max_length(n)`, `min_length(n)`, `max(n)`, `min(n)`, `pattern(source, message)`, `one_of([..])`.
- `email()`, `url()`, `url_schemes(["https"])`.
- `unique()`, `unique_within((M::team_id,))` → `.index("name")` (the database index behind it), `.across_tenants()` (unique across tenants on a tenant-bound resource).

### Problems inside a field's value

A `validate` or `before_save` hook that finds a problem inside a field's value (a line of an inline editor, a key of a JSON value) returns the error `BackroomError::ValidationPaths`, holding a boxed `PathReport`: a `422` with code `validation_failed`, today's envelope plus `paths: [{ field, path, message }]`. The types are in `backroom::fields`.

- `PathReport::new(message, fields, paths)` — the summary message, the field-level messages (`BTreeMap<String, Vec<Text>>`; a field with nested problems carries one summary message) and the nested problems.
- `FieldError::new(field, path, message)` — one problem: the top-level field, where inside its value (`Vec<PathSegment>`; empty for the value itself) and what is wrong.
- `PathSegment::Index(n)` (an array index), `PathSegment::Key(key)` (an object key).

### `DisplayElement`

Guide: [extensions.md](extensions.md#display-elements).

- `DisplayElement::new("geo-track")` → `.min_width(rem)` (2–40), `.grow(factor)` (0–10) — sizes the list column.

## `Filter`

Guide: [resources-and-fields.md](resources-and-fields.md#named-filters-views-base-query--hooks).

- `Filter::toggle(name, || clause)`, `Filter::new(name, |value: T| clause)`, `Filter::select(name, [(key, label, clause)])`.
- `Filter::related_eq(name, M::fk, Target::col)`, `related_in(..)`, `has_any(name, M::relation, Target::col)`, `has_none(..)`, `has_all(..)`.
- `.label(..)`, `.help(..)`, `.labels([(true, "In stock")])` (bool and enum inputs), `.default(v)`, `.roles([..])`, `.agent()`, `.reads(cols)`, `.options_with(provider)`.
- `fn base_query() -> Option<Clause<Self>>` — the rows every path starts from.

## `View`

- `list_columns(cols)` — use these columns and computed names as this view's defaults. The Columns menu remembers a separate choice for this view.

- `View::new(name, label)` / `View::owned(name, label, M::user_id)` (the viewer's own rows) → `.filter(clause)`, `.filter_with(reads, |ctx| ..)` (per viewer), `.sort(M::col, Direction)`, `.help(..)`, `.badge(tone)`, `.default()`, `.count(bool)`, `.roles([..])`, `.agent()`, `.reads(cols)`.

## `Metric`

Guide: [widgets-and-metrics.md](widgets-and-metrics.md).

- Values: `Metric::count(label)`, `sum(label, M::col)`, `avg(label, M::col)`, `min(label, M::col)`, `max(label, M::col)`, `count_distinct(label, M::col)`.
- Charts: `Metric::trend(label, M::date)` (`.sum_of(M::col)`, `.avg_of(..)`, `.distinct_of(..)`), `Metric::partition(label, M::col)` (`.top(n)`).
- Period: `.over(M::date)`, `.ranges([Range::Days(30), ..])`, `.default_range(..)`, `.daily()`, `.weekly()`, `.monthly()`, `.hourly()`.
- Shape: `.split_by(M::col)`, `.compare_previous()`, `.with_table()`, `.spark()` (a sparkline on a ranged value), `.target(n)`, `.lower_is_better()`, `.line()`, `.area()`, `.bars()`, `.stacked_bars()`, `.horizontal()` (a partition as horizontal bars).
- Header figures: `.summary([ChartSummary::total(), ChartSummary::avg()])` (one to four), `.include_partial()` (they also read the buckets still running).
- `.filter(clause)`, `.format(Format::..)`, `.span(n)`, `.rows(n)`, `.poll(Duration)`, `.cache_for(Duration)` (5 s – 24 h), `.filter_by(name, M::col)`, `.dates_from(name)`, `.sync_list()` (reads only the list's rows), `.on_dashboard()`, `.name(..)`.

### `Format`

- `Format::number()`, `count()`, `currency("EUR")`, `percent()`, `seconds()`, `milliseconds()`, `bytes()`, `compact()`; then `.minor_units()`, `.decimals(n)` (fraction digits for numbers, percentages, bytes and compact counts), `.unit("kg")`.

## Actions

- `show(row, bulk, view("restock"))` limits placement to the listed views. A hand-written `Action::placement_views()` (forwarded by `ErasedAction::placement_views()`) defaults to no restriction. Execution still checks roles and guards.

Guide: [actions.md](actions.md).

`#[backroom::action(..)]` attributes:
- `read_only`, `mutating` or `destructive` (one is required); `roles("admin", ..)` (required); `label = ".."`, `button = ".."`, `confirm = ".."`, `icon = "send"`, `primary`.
- `show(row, bulk, detail)`, `standalone` / `standalone(Model)` (no targets), `max_targets = n`.
- `can_run(guard, M::col, ..)` — a per-row guard returning `Option<Refusal>` or `Option<String>` (the reason it can't run); `can_run_if(pred, M::col, ..)` — a yes-or-no guard.
- `hide_when_refused` (left out where refused, not disabled), `instant` (one click on a record, no dialog), `sheet` (the form slides in from the side).
- `options(input = loader)`, `default_all(input)`, `visible_when(input, When::input("mode").eq("full"))`, `prefill = suggest` (the input suggested from the record it was opened on).
- `approval(by("admin"), ttl = "1h")`, `preview(plan, M::col, ..)`.
- `queued`, or `queued(queue = "..", connection = "..", timeout = "10m", start_within = "1h")` — runs in the background.
- `on_refusal = skip_and_report` (run on the targets that pass and report the rest; `on_refusal = fail_all`, the default, refuses the whole request), `freshness = required` (agents send a version for every target).
- `revision = 2` — what the body means; bump it when the same request comes to do something else.
- `human_only` — agents and services can't run it; `reveals` — it may hand out a `Secret` once.
- `budget = "10/hour"` (or `"3/day"`) — at most that many calls per token in a rolling window, refused with `429` past it; `trips` — spending it trips the token too ([`ActionBudget`](#actionbudget)).
- `uploads(input = ActionUpload::..)`, `elements(input = "tag")`.

Parameters: `ctx: &AdminContext`, the targets (`Targets<M>`, `One<M>`, nothing for `standalone`), `Progress`, `CallKey`, and the input: one struct deriving `Deserialize` + `JsonSchema`, or plain `#[input]` parameters (`#[input(label = "..", help = "..", long_text, upload = .., element = "..")]`; `long_text` makes a `String` a multi-line box). See [Common gotchas](#common-gotchas) for `Decimal`.

### `ActionBudget`

What a hand-written `Action::budget` returns (the macro's `budget = ".."` builds it).

- `ActionBudget::per_hour(n)`, `ActionBudget::per_day(n)` → `.trips()` (spending it trips the token, as a panel budget does).

### `ActionResponse`

Return `backroom::Result<ActionResponse>`:
- `ActionResponse::message(..)`, `danger(..)`, `data(json)`, `updated(n, total)` ("Updated 3 of 5.", warning tone when some were left alone).
- Then `.with_data(json)`, `.visit(slug, id)`, `.open(Link::..)`, `.visit_list(filter)`, `.download(name, url)`, `.view(card)`, `.artifact(staged)`, `.reveal(Secret::new(label, value))`.

### `Targets<M>`

- `.keys()`, `.len()`, `.is_empty()`, `.models().await`, `.chunks(n)`, `.for_each_chunk(n, progress, |chunk| ..)`.

### `One<M>`

- `.key()`, `.model().await`, `.run(|row| ..)`, `.apply(value, |row, value| ..)`.

### `Secret`

- `Secret::new(label, value)` → `.note("Paste it into the supplier portal.")` — what `ActionResponse::reveal(..)` hands out once.

### `ActionUpload`

- `ActionUpload::new(Accept::..)` / `ActionUpload::image()` → `.disk(..)`, `.directory(..)`, `.max_size(bytes)`, `.min_files(n)`, `.max_files(n)`.

### `When`

- `When::input("mode")` → a [`WhenInput`](#wheninput); combine conditions with `.and(other)` / `.or(other)`.

### `WhenInput`

- `.eq_today()`, `.lt_today()`, `.lte_today()`, `.gt_today()`, `.gte_today()` — compare a date or timestamp input against the panel day.

- `.eq(value)`, `.ne(value)`, `.is_in([..])`, `.is_null()`, `.is_not_null()`.

## Widgets and widget data

Guide: [widgets-and-metrics.md](widgets-and-metrics.md).

`#[backroom::widget(..)]` attributes: `roles(..)`, `reads(M::col, ..)`, `title = ".."`, `id = ".."`, `size(cols, rows)` / `size(full, rows)`, `poll = "30s"`, `cache_for = "60s"`, `ranges(Days(30), ..)`, `default_range(Days(30))`, `filters("name", ..)` (board filters it reads), `max_rows = n` (tables, default 50, up to 500), `stats = n` (a stats card's capacity, 1–8), `human_only`, `unscoped` (it reads no resource data, so agents may see it without `reads`), `can_view = path`, `localized`, `record(M::col, ..)` (a record widget), `element = "tag"`.

### `WidgetQuery`

A widget's `q`:
- `q.data::<M>(ctx)` → [`Scoped`](#scoped-qdatamctx), the scoped reader.
- `q.range()`, `q.period()`, `q.previous_period()` — the range shown and its bounds; `q.filters()` — the board filters it declares; `q.max_rows()`.
- `WidgetQuery::new(range)` — a query for calling a widget directly, as tests do.

### `Scoped` (`q.data::<M>(ctx)`)

- `.count(..)`, `.aggregate(..)`, `.count_buckets(..)`, `.aggregate_buckets(..)`, `.rows(..)`, `.rows_typed(..)`, `.within_list()`.

### `ValueCard`

- `ValueCard::count(n)` / `ValueCard::new(value, format)` → `.label(..)`, `.tone(..)`, `.compare_with(previous, "vs last month")`, `.spark(ChartData::line())`, `.lower_is_better()`.

### `ProgressCard`

- `ProgressCard::new(value, target)` → `.format(..)`, `.label(..)`, `.lower_is_better()`.

### `ChartData`

- `ChartData::line()` / `area()` / `bars()` / `donut()` / `scatter()` → `.days(..)` / `.weeks(..)` / `.months(..)` / `.categories(..)`, `.buckets(label, buckets)`.
- `.series(label, values)`, `.with_series(Series::new(label, values))`, `.hide(label)`, `.stacked()`, `.horizontal()` (horizontal bars), `.show_total_line()`, `.with_table()`, `.format(..)`.
- Header: `.total(..)`, `.average_total(..)` (the period's average instead), `.stat(label, value, format)` / `.chart_stat(ChartStat::new(..))`, `.summarize([ChartSummary::max()])`, `.summarize_series(key, [..])`, `.exclude_last_bucket()` (the last bucket is still running).
- Scatter axes: `.x_format(..)`, `.x_label(..)`, `.y_label(..)`.

### `Series`

- `Series::new(label, values)` / `Series::points(label, points)` (a scatter series) → `.key(..)`, `.tone(..)`, `.hidden()`.

### `ScatterPoint`

- `ScatterPoint::new(x, y)` → `.label(..)`.

### `ChartStat`

- `ChartStat::new(label, value, format)` → `.tone(..)`.

### `ChartSummary`

- `ChartSummary::total()`, `avg()`, `min()`, `max()`, `median()`, `p(95.0)` → `.label(..)`, `.format(..)`, `.tone(..)` — header figures computed from a chart's buckets.

### `TableData`

- `TableData::new()` → `.text(..)`, `.number(..)`, `.date(..)`, `.instant(..)`, `.actor(..)`, `.badge(label, tones)`, `.record(label, slug)`, `.delta(..)`, `.link(..)`, `.column(..)`, `.column_key(..)`, `.rows(..)` (with `cells![..]`), `.totals(..)`, `.chart(TablePlot::..)`, `.sortable()`, `.export_csv()`, `.empty_text("No orders yet")` (shown when there are no rows), `.more("All orders", href)` (a link to the whole list).

### `TablePlot`

- `TablePlot::line(x, y)` / `area(x, y)` / `bars(x, y)` / `donut(x, y)` → `.series(key)`, `.right_y(key)`, `.picker([..])`, `.stacked()`.

### `KeyValueData`

- `KeyValueData::new().entry(..).number(..).code(..)`.

### `StatsData`

- `StatsData::new().stat(title, card)`.

## Dashboard, pages and navigation

### `DashboardBuilder` (`.dashboard(|d| ..)`)

- `columns(1..=6)`, `flow(..)`, `poll(..)`, `filter(BoardFilter::..)`, `governance()`, `widget(w)`, `metric::<M>(name)`, `resource_metric(slug, name)`, `rest()`, then `.span(n)` / `.rows(n)` on the last item (never on a stats card).

- `resource_list(list)` — add a [`ResourceList`](#resourcelist) below the other dashboard items.

### `ResourceList`

- `ResourceList::new(id, slug)` — a compact list of the resource, with a unique id on its board.
- `label(text)`, `view(name)`, `sort(field)` (prefix with `-` for descending), `filter(field, op, value)` (repeatable literal conditions), `per_page(n)` (1–50, default 5), `columns(names)` (override view or resource defaults).

### `BoardFilter`

- `BoardFilter::dates(name, label)` / `select(..)` / `enum_of::<E>(..)` → `.options(..)`, `.options_with(..)`, `.multiple()`, `.default(..)`.

### `Page`

- `Page::new(id, title)` / `Page::settings::<M>(key)` / `Page::settings_for::<M>(..)` (the key resolved per request).
- `group(..)`, `nav_order(..)`, `icon(..)`, `navigation(bool)`, `description(..)`, `element(..)`, `roles([..])`, `badge::<M>(tone)`, `badge_view::<M>(view, tone)`, `human_only()`.
- Boards: `resource_list(list)`, `columns(..)`, `flow(..)`, `poll(..)`, `filter(..)`, `widget(..)`, `metric::<M>(name)`, `span(..)`, `rows(..)`, `tab(id, label, |t| t.widget(..))` ([`PageTab`](#pagetab)).
- Actions and records: `action::<M>(name)`, `standalone_action(a)`, `record::<M>(key)`, `record_for::<M>(..)`, `section_id(..)`, `read_only()`, `action_group(..)` / `action_group_of::<M>(..)`, `actions_inline(..)` / `actions_inline_of::<M>(..)`.

### `PageTab`

- As on a page: `resource_list(list)`, `widget(..)`, `metric::<M>(name)`, `span(..)`, `rows(..)`, `record::<M>(key)`, `record_for::<M>(..)`, `section_id(..)`, `read_only()`, `action_group(..)`, `action_group_of::<M>(..)`, `actions_inline(..)`, `actions_inline_of::<M>(..)`.

### `NavLink`

- `NavLink::external(label, url)` / `path(label, "/horizon")` / `list::<M>(label, clause)` → `.group(..)`, `.nav_order(n)`, `.icon(..)`, `.new_tab()`, `.same_tab()`, `.roles([..])`.

### `Link`

- `Link::external(url)`, `Link::path(..)`, `Link::record::<M>(key)`, `Link::list(filter)` — for field links, record links and action responses.
