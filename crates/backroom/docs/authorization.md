# Authorization & Security

All authorization in `backroom` is enforced **server-side** in the kernel across the SPA, JSON API, MCP server, and CLI.

## Resource Policies (`fn policy() -> Policy<Self>`)

Start from a preset and add role grants, denials, or row scopes:

- `Policy::admins()` — the default: grants `Ops::ALL` to the panel's `admin_roles`, and so to an agent acting for an admin, within what that admin may do at the time
- `Policy::human_admins()` — grants `Ops::ALL` only to **people** holding `admin_roles`; an admin's own agent gets nothing
- `.allow(["role"], ops)` — grant `ops` unconditionally to any actor holding `role` (across actor kinds)
- `.deny(["role"], ops)` — explicitly deny `ops` for `role`
- `.deny_agents(ops)` — deny `ops` to every agent and service, whatever else allows them. `Ops::WRITE` is create, update and delete; add `Ops::ACTIONS`, or use `Ops::ALL`, to keep actions and the trash to people too
- `.scope(["role"], ops, clause)` — grant `ops` only on rows matching `clause` (checked on read, write, delete, and action targets)
- `.scope_with(["role"], ops, |actor: &Actor| -> Option<Clause<Self>> { ... })` — the clause for each actor, from the actor only (`None`: no rows)
- `.owner(["role"], ops, M::owner_id)` — rows whose column holds the current actor's id (for an agent acting for a person, that person's)
- `.tenant(["role"], ops, M::tenant_id, "claim")` — rows whose column equals the actor's claim `claim` (`IN` for a list claim; a missing claim gives no rows)

Example — a warehouse manager sees their warehouse's orders, a customer their own:

```rust
fn policy() -> Policy<Self> {
    Policy::admins()
        .tenant(["customer"], Ops::READ, Order::customer_email, "email")
        .scope_with(["warehouse"], Ops::READ, |actor: &Actor| {
            let warehouse: String = actor.claim_as("warehouse")?;
            Some(field(Order::warehouse).eq(warehouse))
        })
}
```

- `Policy::deny_all()` (also `Policy::none()`) — nobody, admins included

### A panel-wide default policy

Most panels share one policy across nearly every resource. Set it once on the panel instead of writing the same `fn policy()` in each resource file:

```rust
BackroomPanel::new("Shop")
    .admin_roles(["admin"])
    .default_policy(Policy::admins().allow(["viewer"], Ops::READ))
    .discover(env!("CARGO_CRATE_NAME"))
```

- It applies to every model resource that doesn't write `fn policy()`: resource files without it and `#[derive(Admin)]` models without a resource file. Without `default_policy`, those get `Policy::admins()`, as before.
- A resource that writes `fn policy()` keeps its own, **even `Policy::admins()`**: that is how a sensitive resource stays admin-only on a panel whose default lets viewers read. `Policy::deny_all()` shuts a resource for everyone.
- The default is a `Policy<()>`, so it takes the role rules (`admins`, `human_admins`, `allow`, `deny`, `deny_agents`) but no typed column scopes. Each resource checks the rules it inherits as its own, and boot fails on a default that can't be used (`default_policy: ...`).
- Hand-written `Resource` impls decide in `access` and are unaffected.
- `backroom:inspect` reports what each role may do under the policy a resource ends up with, inherited or its own.

### Operations (`Ops` bitflags)

- `Ops::READ` — list, detail, search, count, options, and CSV export (`Ops::EXPORT` is included in `Ops::READ` unless restricted)
- `Ops::CREATE`, `Ops::UPDATE`, `Ops::DELETE`
- `Ops::RESTORE`, `Ops::FORCE_DELETE` — trash operations on soft-deleting resources
- `Ops::ACTIONS` — run actions the actor's role is permitted to run
- `Ops::WRITE` (`CREATE | UPDATE | DELETE`), `Ops::ALL` (everything including trash)

Example — full access for `admin`, read + create/update + actions (no delete) for `support`:

```rust
fn policy() -> Policy<Self> {
    Policy::admins()
        .allow(["support"], Ops::READ | Ops::CREATE | Ops::UPDATE | Ops::ACTIONS)
}
```

Example — read-only for `support`:

```rust
fn policy() -> Policy<Self> {
    Policy::admins().allow(["support"], Ops::READ)
}
```

### Why can't this actor …?

`backroom:inspect <slug> --explain` answers it for one actor: every operation, field, action, MCP tool, relation operation and related tab, with the checks behind each and the one that decided (`>`). A check is the store, the policy rule that matched, what the `access` hook returned, tenancy, a required field, `can_run`, approval or the queue. The actor is hypothetical (`--kind human --role ops`, with `--claim` for tenancy) or real (`--user 42`, `--token 01J…`), and decides on its own surface (`web` for a person, `mcp` for an agent, `api` for a service) unless `--surface` names another.

```shell
cargo run -- backroom:inspect orders --kind human --role ops --explain
cargo run -- backroom:inspect orders --kind human --role ops --explain --record 7   # against that row
cargo run -- backroom:inspect orders --kind human --role ops --surfaces             # what differs between surfaces
```

With an `access` hook on `orders` that refuses `ops` its writes off the panel (`ctx.surface != Surface::Web`), `--surfaces` shows `update` allowed on `web` and denied elsewhere, with the reason:

```text
orders as human [ops]: decisions that differ across surfaces
                                        web          api          mcp          cli          app
  update                                allowed      denied       denied       denied       denied       api, mcp, cli, app: access_hook: `access` returned `Deny` for `Update` (the policy decided `Allow`)
```

A decision is `allowed`, `denied`, `conditional` (granted, but each record is checked: an owner, scope or tenant rule, or `can_run`), or `error` (a hook failed; the error is the detail). With `--record`, a hypothetical actor's owner and tenant rules and what `can_run` or the `access` hook says for it stay conditional: use `--user` or `--token` for a definitive answer. Update and delete are explained as the panel and MCP send them, a write that carries the record's version. `--json` prints the wire contract's `ExplainReport`; an agent reads `decisions[].reason` (the index of the deciding check) and `checks`.

## Field-Level Visibility & Write Restrictions

Restrict sensitive columns server-side so unauthorized roles never receive them in schemas, list responses, detail responses, exports, or validation errors:

```rust
f.field(Article::internal_notes)
    .hide_on_index()
    .read_roles(["admin"])
    .write_roles(["admin"]);
```

- `.read_roles(["admin"])` — strips the field from list, detail, schema, export, search, sort, and filter for all other roles.
- `.write_roles(["admin"])` — rejects writes to the field from other roles (`403`).
- `.human_only()` — keeps the field to people: agents and services neither read nor write it, on any surface. `f.human_only((..))` marks several at once.
- `.redact()` — redacts field values in audit logs and approval previews, and keeps the field to people like `.human_only()`.

## Panel Access

Session access to the panel is driven by role resolution on `BackroomPanel`:

```rust
BackroomPanel::new("admin")
    .admin_roles(["admin"])
    .roles_from(User::role) // or .roles_from_enum(User::role)
    .names_from(User::name)
```

- Unauthenticated visitors to the SPA shell redirect to your app's login route; unauthenticated API requests receive `401`.
- With `.roles_from(...)` / `.roles_from_enum(...)`, any authenticated user whose column resolves to a non-empty role enters the panel and sees only the resources/widgets their role's policies permit.
- To restrict which roles or users may enter the panel at all (returning `401`/`403` for everyone else), supply a custom `.actor_resolver(|user_id| async move { ... })` (receiving the session user ID `Value` and returning `laravel::Result<Option<ResolvedHuman>>`, with `Ok(None)` for disallowed users).

## Agent guardrails

Policies decide what an agent may do; guardrails bound how much of it an agent does in an hour,
and stop one that runs away until a person looks at it. Every budget is off until you set it:

```rust
BackroomPanel::new("admin")
    .admin_roles(["admin"])
    .guardrails(|g| {
        g.mutations_per_hour(200)
            .targets_per_hour(2_000)
            .denied_burst(15, std::time::Duration::from_secs(600))
            .notify_roles(["admin"])
    })
```

- **What counts.** Each create, update, delete, move, page section save and action call is one
  mutation of an agent token (services too with `.services(true)`), charged before it writes. Its
  targets are the records it writes, counted from what the write plans under its locks: the
  record, plus each inline row it creates, changes or deletes (rows a set leaves out included),
  each link it adds or removes, and each row a move renumbers. An action is charged the targets it
  was asked for (at least one, none for a standalone action), even when it skips some under its
  locks, and an import commit the rows its ticket checked. A read, a read-only action, a dry run,
  `notify` and uploads count nothing; people are never budgeted. `.per_owner(true)` also gives
  the agents one person delegates to a shared budget of the same size.
- **Work inside a charged call.** The writes a write's body makes with the same token (an
  action's, through `Acting` or the kernel's own entry points), however many, aren't charged to
  the panel budgets again: the call that started it paid. The inline rows and links those writes
  plan are still charged to it, as its own are. An action it calls still spends that action's own
  throttle, and a write it makes as another principal is charged to that principal. A request
  that waits for approval (or a queued run) is charged when it is made, at its size; the approved
  execution and the run's body are covered the same way when they run. Only a paid write covers
  what it does: a read-only action paid nothing, so each write its body makes (called directly,
  queued or approved) is charged as its own call.
- **A spent budget.** The call is refused with `429 budget_exceeded`, naming the budget, its
  `limit` and the `retry_after` seconds (also the `Retry-After` header), and nothing is written.
  `retry_after` is the earliest second the call fits, at most one window; past that cap a busy
  budget can still be spent, so a client retries again on the next `429`. A call bigger than a
  whole budget (a 600-row import against `targets_per_hour(500)`) is refused with
  `422 budget_cost_exceeds_limit` instead, and trips nothing.
- **Nothing is taken back.** A charge is made before the call writes and is kept however the
  call ends: refused (`403`), finding no record (`404`), writing nothing (links that were already
  as asked) or failing (validation, a conflict). A write the kernel retries after a lock conflict
  is charged again for each attempt. A budget may so be spent faster than the writes that
  landed, never slower (two approvals of one relation change decided at once may each charge its
  links). A move is charged from its plan, so one to where the row already is costs nothing. A
  repeated action `idempotency_key` (or an import commit, by its ticket) with the same request is
  charged once, even when the first call failed; the same key with another request is charged as
  itself. A create's `Idempotency-Key` retried after it landed replays and charges nothing; requests
  that race under it share one charge per token, so the same key sent at once through two tokens is
  charged to each for its one record, the safe direction. Any other call sent again is a new call: a delete retried after it succeeded is charged
  again, and on a spent budget is refused with `429` and trips the token.
- **The circuit breaker.** Spending a budget trips the token: from then on it only reads, on
  every surface, until a person clears it. Every write by a token reads its trip as committed now, on every panel (with
  guardrails or not), and so does an approved request or a queued run when it executes as its
  requester: a context resolved before the trip (an `AdminContext` your code kept, or one read
  inside a transaction that began earlier) writes no wider than the trip either, and one whose
  token was deleted since is refused with `401`. The read happens once, when the call is
  admitted: a call admitted before a trip commits is in flight and finishes (its body's writes
  included); one admitted after it is refused. A trip the call's own work makes (an action body
  that spends a tripping throttle and carries on) stops that work's later writes at once. Inside
  your open transaction the read still sees the latest commit: on a pool with a connection to
  spare it reads beside your transaction; on a pool of one connection it reads with a lock on
  yours, so PostgreSQL in `REPEATABLE READ` or `SERIALIZABLE` refuses a token changed since your
  snapshot with a serialization error rather than writing with it. It is audited as
  `guardrail.tripped`, and the `notify_roles` and the person the token acts for get one notice per
  trip; a notice that can't be stored is audited as `guardrail.notice_failed` and doesn't undo
  the trip. A trip belongs to the token: an app the person authorizes again over OAuth gets a new
  token, which isn't tripped (with `.per_owner(true)` it still shares the owner's spent budgets),
  so revoke the app's connection to stop it.
- **Refusals.** `denied_burst(count, window)` allows `count` refusals (`403`) within `window`
  (one minute to an hour); the next one trips the token, so `denied_burst(2, ..)` trips on the
  third. A refusal counts once, where the request, MCP tool call or `Acting` call ends; a `429`
  never counts.
- **Per-action throttles.** `#[backroom::action(.., budget = "10/hour")]` (or `"3/day"`) limits one
  action per token; it refuses with `429` but trips nothing unless the action also says `trips`.
  A hand-written action returns it from `Action::budget`. A throttle works without
  `.guardrails(..)`: it charges agents (and services only when the panel's guardrails say
  `.services(true)`).
- **Clearing a trip.** An administrator, or the person a delegated token acts for (in a verified
  session, with personal tokens or for their own app connection), clears it on the Tokens page,
  with `POST /tokens/{id}/clear-trip` or `Acting::clear_trip`; from the server's console,
  `backroom:token-clear-trip <id>`. The token's own mode comes back and the budgets that tripped
  it start over. A clear names the trip it read: a token tripped again meanwhile answers `409`,
  and a revoked or expired token's trip can't be cleared (`404`). Agents and services can't clear
  a trip, and nobody can while viewing as someone.
- **Seeing them.** An agent reads its own trip and budgets on MCP `whoami` or `GET /guardrails`
  (never cached); the token list shows `tripped` and `can_clear_trip`, the dashboard's tokens tile
  counts tripped tokens, and `backroom:guardrails [--token <id>]` prints them on the console. The
  `backroom` CLI's `whoami` shows them too, as `guardrails`, for a token that is tripped or has
  budgets. A write only the trip refuses answers `403` with the key `refusal.guardrail_tripped` on
  REST and the CLI, and `isError: true` with `refusal.guardrail_tripped` in a `200` tool reply on
  MCP; a token that is read-only by itself, or whose person is, gets `refusal.read_only` and its kin
  on REST and the CLI (and `not_found` for unlisted write tools on MCP).

The counters live in `backroom_quotas`, beside the requests that charge them. A charge commits on
its own connection, so a request that rolls back keeps it, and a trip's audit rows and notices
commit with the trip. On SQLite (one writer), or on a pool of one connection, a call made inside
your app's open transaction can't leave it: its charge (and any trip) joins your transaction, and
your rollback takes them back with your own work. A token minted inside your open transaction
doesn't exist outside it yet, so its trip (with its audit rows and notices) is made in your
transaction too and commits or rolls back with it. `backroom:files:sweep` prunes the counters
after two days.

## Concurrency Control

Every record response carries a `version`, also sent as its `ETag`. Clients send `If-Match: "<version>"` on updates (the SPA does this automatically; it is required on page sections); a stale one returns `409 record_changed` with `error.current_version`.

## Explaining access from the console

The console can explain access and check work waiting for a deployment.

```shell
cargo run -- backroom:preflight --strict --json
cargo run -- backroom:resource <slug>            # print a zero-config resource as a resource file (--write saves it; the demo's all have one)
cargo run -- backroom:inspect articles --kind agent --role moderator   # what that actor gets: operations, fields, actions, MCP tools
cargo run -- backroom:inspect articles --token 01J…     # a token's live identity (a revoked or expired one has no abilities)
cargo run -- backroom:inspect articles --user 42        # a person, through the actor resolver
cargo run -- backroom:inspect orders --kind human --role ops --explain   # every decision, the checks behind it and the one that decided
cargo run -- backroom:inspect orders --kind human --role ops --surfaces  # the decisions that differ between web, api, mcp, cli and app
cargo run -- backroom:inspect orders --kind agent --role ops --mode standard   # an agent whose owner confirms what can't be undone (--on-behalf-of user:42 names a real one)
cargo run -- backroom:inspect orders --kind human --role ops --record 7 --trashed --explain   # record 7, looked up in the trash
```

`inspect` decides on the actor's own surface, the way the panel would: `web` for a person, `mcp` for an agent, `api` for a service (a token: `mcp` for agents, `api` otherwise); `--surface cli` (or `api`, `mcp`, `app`) picks another, and the first line names it. `--explain` lists every operation, field, action, MCP tool, relation operation and related tab with the checks behind it (the store, the policy rule that matched, what the `access` hook returned, tenancy, required fields, `can_run`, approval and queue), marks the one that decided with `>`, and says `allowed`, `denied` or `conditional` (granted, but each record is checked against an owner, scope or tenant rule, or `can_run`). `--record 7` checks the record-dependent ones against that row; a `--kind` actor keeps owner and tenant rules, and what `can_run` or an `access` hook says for it, conditional, so use `--user` or `--token` for a definitive answer. With an `access` hook that refuses `ops` its writes to orders off `web`, that role edits them in the panel only:

```text
orders as human [ops]: decisions that differ across surfaces
                                        web          api          mcp          cli          app
  update                                allowed      denied       denied       denied       denied       api, mcp, cli, app: access_hook: `access` returned `Deny` for `Update` (the policy decided `Allow`)
```

`--mode` models an agent's access mode (`full`, `read_only` or `standard`). A standard agent acts for an owner, who confirms its permanent deletes and its destructive actions: without `--on-behalf-of` that owner is made up, with the agent's own roles and claims (`inspect:owner`, which no user can have); `--on-behalf-of user:42` names a real person, whose live roles and claims cap the agent's. The report says who confirms (`delete   allow; the owner user:42 confirms`), and a write the panel or the store can't hold for confirmation is `deny`. `--trashed` looks `--record`'s row up in the trash, for a resource with soft deletes; without it, a record the actor sees only in the trash says so. Without a record, `restore` and `force_delete` read as their built-in actions would run; on a resource with no trash they keep the policy's answer unless the owner would have to confirm (then they are refused, as the report refuses them), so an operation reported allowed there doesn't mean an action exists to run.

`--json` prints the report as the wire contract's `ExplainReport` (or `SurfacesReport`); `backroom::inspect::{explain, explain_surfaces, ExplainRequest}` do the same from Rust.

`--explain` also shows the current action revision on each run decision, including denied actions.

## Capability snapshots

**Capability snapshots.** `--all` reports every resource for a set of hypothetical actors, `kind:roles[:ro|:standard][@surface]`, such as `agent:clerk,editor:standard@mcp` (an agent's mode, after its roles; the surface defaults to `web` for people, `mcp` for agents and `api` for services). A standard agent makes the file version 3, whose entries name the owner's confirmations; a file without one stays version 2. Commit the file, and check it in CI, so a policy change that widens what someone may do shows in review, one line per change:

```shell
cargo run -- backroom:inspect --all --actor agent:moderator --actor human:ops --actor human:admin --write tests/snapshots/capabilities.json
cargo run -- backroom:inspect --check tests/snapshots/capabilities.json   # exit 0: unchanged; 1: the changes, and the command that accepts them
```

```
agent:moderator@mcp › articles › fields › body › update: false → true
human:ops@web › orders › actions › refund: added (access allow, approval [admin])
```

A snapshot holds exposure only (operations and their scopes, the fields an actor reads or writes, actions with their approvers, inputs and target shapes, MCP tool names, related lists, metrics, record widgets and links, uploads, dashboard widgets), never labels or layout. `backroom::inspect::{snapshot, diff, ActorSpec}` do the same from a test, as the demo's `tests/it/snapshots.rs` does (`UPDATE_SNAPSHOTS=1` accepts a change).

## Security model

- **Denied unless allowed.** A resource allows nothing until its policy allows it; a zero-config resource admits only admins and the agents that act for them. An agent acting for a person can do what that person can do now, and nothing more. One that acts for nobody starts with nothing and can't hold an admin role. No agent or service reads or writes a field marked `.human_only()` or `.redact()`, whatever its roles.
- **One kernel.** Every surface calls the same checks for reads, writes, filters, sorts, searches, exports, relation pickers, and actions.
- **Approvals.** An approval freezes the request: the input, the target IDs, and a hash of the targets' state. If a target changes before the decision, the approval goes stale instead of running. Two kinds of action check target by target instead: one on all matching records, and one with `on_refusal = skip_and_report`. They leave out each target that changed, report it as skipped, and run on the rest; a request with none left is refused. Only humans with an approver role can decide, and the action then runs as the original requester inside one transaction, together with its audit row; a queued action's approval hands off to a background run, which checks the requester again when it starts. Both refuse the request if the action's approver roles for that requester changed since it was asked (`refusal.approval_requirement_changed`), and a decision past the deadline answers `410`. Whoever asked can take a waiting request back, and so can the person an agent acts for.
- **Delegated agents.** An agent acting for a person is decided twice: as itself, and as the person now. Each check takes the stricter answer. Only the person confirms what it pauses for, and only in their own panel session.
- **Guardrails.** With `.guardrails(..)`, a spent budget freezes an agent token to `read_only` until a person clears it. The trip is stored on the token and read on every request, MCP call, `Acting` call and retained `Toolset` write; a stored trip that names any other mode refuses the token (`401`). So does a stored access mode backroom doesn't know: revoke the token and mint another. An assistant whose row reads so is off (`403`) until you delete the row from `backroom_tokens`; the person's next prompt makes a new one. Only people clear trips, in their own name and inside their tenant.
- **Split mounts.** The SPA's API uses the session and CSRF protection, the Bearer API and MCP ignore cookies, and MCP checks `Host` and `Origin` against `APP_URL`.
- **Bounded request bodies.** A body sent to the session API, the Bearer API or MCP may hold at most 100,000 JSON values (`backroom::MAX_JSON_VALUES`): the root, each array, object, string, number, boolean and null, and each repeated member, but not object keys. The values are counted as the bytes arrive, before the session's CSRF check, the impersonation stop or a handler reads them, so a dense body is refused at the first value past the budget with `413 too_large` instead of being parsed into a tree many times its size. A body whose length proves it fits (under 199,745 bytes) isn't counted, and `multipart/form-data` uploads keep their own limits. On the session side the count applies to every route under `{web}/api/v2`, an app's own routes there included; on the Bearer API and MCP it starts once the token is accepted, so a request without one gets `401` with nothing read. The OAuth endpoints cap their bodies in bytes (8 KiB for registration, 16 KiB for token and revoke), and the shell, its assets and download grants read no body at all. Middleware your app runs before routing, or prepends to the `web` group, reads before Backroom can count.
- **Strict CSP.** The SPA shell keeps its settings in a `<script type="application/json">` element. Its one inline script (which applies the theme before the first paint) and its asset tags carry the request's nonce when your middleware sets one with `laravel::view::use_csp_nonce(..)`. The shell also tells search engines `noindex, nofollow`.
