# Agents & the CLI

Tokens for agents, services and people, connecting an MCP client, agents that act for a person, limits on what an agent does in an hour, and the command line. An agent that runs inside your app uses the same tokens and tools: see [AI Agents in Your App](ai.md).

## Tokens, MCP, and the CLI

Mint a token for an agent, a service, or a person from the console. A token can be read-only (or, for an agent acting for a person, `standard`; see [Agents that act for a person](#agents-that-act-for-a-person)) and can expire:

```shell
cargo run -- backroom:token agent:release-bot --role moderator --expires-in-days 30
```

A person's token acts with that person's roles as they are now: the roles it was minted with that the actor resolver still gives them, and read-only if either side is. A demoted person's token loses the role at once, a refused one (or a panel without a resolver) gets `401`, and an approval they asked for is refused when it would run. So minting a human token from the console needs a plain id (`user:42`, or `user:<string>` without spaces or JSON) of a user the resolver accepts. In Rust, `tokens::authenticate(&runtime, raw)` takes the runtime, and a `TokenRecord`'s stored actor is crate-private: read a token's live identity through `Acting::actor()` or `inspect`.

Human admins can also mint and revoke tokens on the SPA's **Tokens** page and with `backroom tokens list|create|revoke`. A token minted there can't carry roles its creator doesn't have. An agent or a service that acts for nobody can't hold one of the panel's admin roles, however it is minted: give it a role of its own, or let it [act for an admin](#agents-that-act-for-a-person). A token that already breaks this gets `401`, and [`backroom:preflight`](deployment.md#before-deploying) lists it. The new token is a secret shown once, like an action's `reveal`: `POST /tokens` answers `{ "data": { "token": {..} }, "reveal": { "label": "API token", "value": "bkrm_…" } }` with `Cache-Control: private, no-store`, and takes an optional `idempotency_key`.

A person's token serves the REST API and the CLI. MCP refuses it with `401`: an MCP client is an AI, and must not read what is kept to people.

Point an MCP client at `/api/admin/mcp` with an agent's token as a Bearer header, for example:

```shell
claude mcp add --transport http backroom http://127.0.0.1:8000/api/admin/mcp --header "Authorization: Bearer bkrm_…"
```

**Fewer tools for one connection.** A large panel lists well over a hundred tools, and a client sends them all to its model. Two headers narrow what a connection lists and may call, for a client that lets you set headers:

```shell
claude mcp add --transport http orders http://127.0.0.1:8000/api/admin/mcp \
  --header "Authorization: Bearer bkrm_…" --header "X-Backroom-Resources: orders,products"
```

- **`X-Backroom-Resources`** names resources by their slugs, separated by commas (at most 64, on one line or several), and `page.<page>` for a page's own actions. The connection has their tools and the panel tools that work with them (`search`, `approvals_list`, `runs_list`, `whoami`, …), without those that span the panel: `widgets`, `pages_list`, `pages_get`, `pages_update` and `notify`. A name that isn't there for this token is left out without a word, whether it doesn't exist or is hidden. When none is left, `whoami` is the only tool.
- **`X-Backroom-Read-Only: 1`** (or `true`) leaves out every tool that writes, and every action that is queued or may wait for a person. `0` and `false` leave everything as it is.

Any other tool answers as one that doesn't exist. A header that is empty, holds anything else, or contradicts itself is `400`. The server remembers nothing between requests, so a client sends the headers with every one, as it does its token: a request without them has all of the token's tools. The headers only take away. What the token may do is still its roles and its mode, so give an agent you don't trust a token of less, not a header.

The client sees only the tools its roles allow: `{resource}_{list,get,create,update,delete}`, `{resource}_action_{name}` (each takes `dry_run`, and `target_query` when the action runs on all matching records), `{resource}_{restore,force_delete}` on soft-deleting resources, `{resource}_options` (with `purpose` for a many field), `{resource}_related` on resources with many fields and `{resource}_{attach,detach}` (each takes `relation`, `ids` and `dry_run`) for the relations the client may change, `search`, `metrics`, `widgets`, `approvals_{list,get,withdraw}`, `runs_{get,list,cancel}` (when the panel has a queued action), `notify` (for opted-in agents), and `whoami` (its roles, its token's expiry, and the limits). Approving and rejecting, and minting tokens, are never MCP tools: an MCP client is an AI.

Tool replies say where to look in the panel: a `get`, `list`, widgets or completed action reply carries a `panel_url` (also as a text line, "Open in panel: …") that opens the same record or list, with the list's search, sort, view and filters. People and agents acting for a person get it; other agents only when the panel opts in with `BackroomPanel::agent_panel_links(true)`. The URL is absolute from `APP_URL`, or relative (said so in the text) when `APP_URL` isn't an `http(s)` origin. Action tools take `expected_versions` ([Stale reads](writes.md#stale-reads-and-partial-runs)), and the server's instructions tell agents to send it when an action depends on what they read.

The CLI prints tables in a terminal and JSON when piped or given `--json`. It reads bodies from `--data`, `--input FILE`, or a pipe; `run`, and any command given `--file`, can do without a body, so they read a pipe only with `--input -` (an action whose inputs are all optional runs on its defaults otherwise). It caches what it reads of `/schema` with ETags (`schema --refresh` reads it again). Profiles live in `~/.config/backroom/config.toml` (mode `0600`). A profile's token goes only to its own panel: `--url` (or `BACKROOM_URL`) on another origin needs that panel's `--token` too. Besides CRUD and actions (`run … --wait`, `--dry-run`, `--all`, `--file input=path`, and `artifact run|approval|artifact <id>` for an action's file) it has `attach` / `detach <resource> <id> <relation> <ids…>` (`--dry-run`), `related <resource> <id> <relation>`, `whoami`, `schema --index` (what the panel holds, by name: start here), `schema <resource>` and `schema page.<page>` (one of them whole, fetched alone; an older panel that has only the whole is asked for that, and the `schema_paths` of its index say so), `schema` (all of it, with every route under `endpoints` and the query and error rules under `conventions`), `widgets` and `page` with `--filter NAME=VALUE` (board filters), `options` (`--purpose create|set|attach|write`), `runs list|get|cancel`, `notify` (opted-in agent and service tokens), `approvals waiting` (a count) and `approvals list --view waiting|history`, `tokens list|create|revoke` (`tokens create` prints only the new token unless `--json`; `--mode`, `--on-behalf-of` and `--label` mint a delegated agent's), `duplicate <resource> <id>` (prints the draft; with `--data` it creates the copy), `audit` (human admin tokens; `--since 24h`), `prefill <resource> <action> <id>` (an action's suggested input), `restore`, `delete --force` (`--idempotency-key` makes a retry replay), and `--trashed` on `list`, `get`, and `export`. Every verb exits 6 while its request waits for a person (an approver, or the owner a delegated token acts for) and 3 when refused, a `--dry-run` whose `refused` says the real call would be refused included. An action's or a run's `view` prints as a card. An action that reveals a secret prints only the secret unless `--json`. Refusals print the fields they name. Run `backroom --help` for every command.

An MCP tool refuses a top-level argument it never takes, whoever calls it, with `validation_failed` and the argument under `error.fields`, so a misspelled `filter` fails instead of listing every row. To build another client, or a server for these clients, start at [`protocol/README.md`](https://github.com/tevkert/backroom/blob/main/protocol/README.md): the replies, the routes, MCP, the kit, the shared vectors, and exchanges that show step by step what a client sends and what it gets back. Every file there is generated, `protocol.json` pairs it with a UI distribution by version and contract hash, and `scripts/protocol` brings it up to date.

## Agents that act for a person

A **delegated** token belongs to an agent that acts for one person. It is minted on the person's behalf: from the console with `backroom:token --on-behalf-of user:42 --label triage --mode standard`, by a token admin for themselves on the Tokens page ("Acts for me") or with `backroom tokens create --kind agent --on-behalf-of user:1 --label triage --mode standard`, or by the person under the personal-token caps below.

- **Its id.** The agent is `agent:user:42/triage`. Every agent id starting with `agent:user:` is reserved for delegated agents.
- **Its authority.** It acts with its token's roles that the person still holds, and with the person's live claims, under the person's live authority. If the person loses a role, so does the agent; if the person is refused, the token gets `401`. Whatever is marked `human_only`, and every `.redact()` field, stays closed to it, since it is an agent.
- **The person's rows.** Owner rules (`Policy::owner`, `owned_by`) give it its owner's rows.
- **Audit.** Rows name the person in `on_behalf_of`; the audit page filters on it (`GET /audit?on_behalf_of=user:42`).

Every token has an **access mode**. A delegated token is `standard` unless you say otherwise: it works on its own, and its owner confirms what can't be undone. A token that acts for nobody is `read_only` or `full`, since nobody could confirm for it:

| Write | `read_only` | `standard` | `full` |
| :--- | :--- | :--- | :--- |
| Reads, read-only actions | yes | yes | yes |
| Dry runs, creates, updates, moves, page settings, imports, uploads, notices | no | yes | yes |
| Mutating actions, restore, attach, a detach that loses no data | no | yes | yes |
| A delete that moves to the trash | no | yes | yes |
| A delete that removes the row, `@force_delete` | no | owner confirms | yes |
| Destructive actions, a detach whose join row holds data | no | owner confirms | yes |

An action that declares `approval(by(..))` waits for its approvers in `standard` and in `full` alike. Nothing waits for an admin without a declaration: a destructive action that an agent acting for nobody may run runs at once, so declare an approval on one that a person must see first.

Where a request can't wait, a `standard` agent's destructive write is refused with `403` `refusal.confirmation_unsupported`. For rows removed for good inside an update, the dry run still answers `200` and says so in `refused`. For a permanent delete in a store on another database, the dry run is refused as the delete is.

**How a confirmation works.**

- **The request.** A write that waits answers `202` with the approval receipt plus `confirm_by: "user:42"` (an org approval names `approver_roles` instead); a dry run says so in `confirmation`, and a manifest action entry in `confirmation: true`.
- **Who sees and decides it.** Only the owner, signed in to the panel themselves (not over a token, not while viewing as someone): their inbox shows it with Confirm and Decline. To everyone else, admins included, it doesn't exist (`404`), except to the agent that asked, which can read it and take it back. The audit log still records it.
- **A reason.** Any call that may wait takes a `reason` (2,000 characters at most) that whoever decides reads beside the request: `reason` in the API's body and the MCP tool's arguments, `--reason` on the CLI, `.reason(..)` in Rust. It isn't checked or trusted, and the audit log only says whether there was one.
- **Taking a request back.** While a request waits, the agent that asked can withdraw it (`POST /approvals/{id}/withdraw`, the MCP tool `approvals_withdraw`, `backroom approvals withdraw <id>`, `Acting::withdraw`). The person it acts for can withdraw one that waits for an approver, and declines one that waits for them. It ends `withdrawn`, for good; asking again needs a new idempotency key.
- **Org approvals come first.** An action that needs an org approval is escalated to approvers instead of confirmed by the owner. The owner then can't approve their own agent's request unless the panel allows self-approval.
- **When it runs.** A confirmed request runs as the agent and is checked again then. A queued run is checked again at each chunk, so a request that now needs an org approval ends `stale` (`approval_required`).

**Personal tokens** let people who aren't token admins mint tokens for their own agents:

```rust
BackroomPanel::new("main")
    .personal_tokens(|p| p
        .roles(["editor", "support"])               // roles a person may grant (that they hold)
        .max_mode(AccessMode::Standard)             // default Full
        .max_ttl(Duration::from_secs(30 * 86_400))  // default 90 days, also the default expiry
        .max_per_user(5))                           // default 10 active tokens
```

- **Who may use them.** A person holding one of those roles, signed in to the panel, sees the Tokens page with only their own agents' tokens.
- **The route.** `POST /tokens` takes `{ name, label?, access_mode?, roles, expires_at?, idempotency_key }` and refuses claims. Over the limit it answers `409 refusal.token_limit`.
- **Revoking.** A person revokes their own tokens.

**Preflight dry runs.** `POST /resources/{slug}/dry-run`, and `PATCH` or `DELETE /resources/{slug}/records/{id}/dry-run`, run a create, update or delete's checks without writing. The answer is the changes it would make, or why it would be refused or wait. The same is `dry_run: true` on the MCP CRUD tools, `create_dry_run`, `update_dry_run` and `delete_dry_run` on `Acting`'s resource handle, and `--dry-run` on the CLI's `create`, `update` and `delete`.

## Connecting apps through the browser

With `.oauth(|o| o)`, a person connects an MCP client or the CLI from their browser instead of pasting a token. The app finds the panel from the `401`'s `WWW-Authenticate` header, registers itself, and sends the person to `{web_path}/authorize`. There they choose the mode and the expiry and click **Allow**. The app then gets a delegated token, `agent:user:42/oauth.<client>`, bound to MCP or to the API. The person sees and disconnects their apps on the Tokens page. `backroom login --url …` does the same for the CLI (`--token-prompt` and `--token-stdin` still take a pasted token), and `backroom logout` revokes it. [`docs/oauth.md`](oauth.md) covers the options, the redirect URIs each client registers, and the security model.

Every app also gets this: an MCP `{slug}_file` answer that is too large to inline carries a `download_url`, valid for 5 minutes, when `APP_URL` is `https` (or `http` on loopback).

A request body may hold at most 100,000 JSON values (see the [security model](authorization.md#security-model)). Over it, the API answers `413` with `error.code: "too_large"` and `params.max`, and MCP answers `413` in plain text ("Payload Too Large: request body holds more than 100000 JSON values"), as it does for a body over its byte limit, chunked or not. An inline file is one string, one value, so uploads up to `mcp_inline` are unaffected.

## Guardrails for agents

Policies decide what an agent may do; guardrails bound how much of it an agent does in an hour,
and stop one that runs away until a person looks:

```rust
BackroomPanel::new("main").guardrails(|g| {
    g.mutations_per_hour(200)
        .targets_per_hour(2_000)
        .denied_burst(15, Duration::from_secs(600))
        .notify_roles(["admin"])
})
```

- **Budgets.** An agent token's writes (creates, updates, deletes, moves, page saves, action calls), the records they touch, and the refusals it collects are counted in rolling hours. Past a budget, a call answers `429 budget_exceeded` with `retry_after` and writes nothing; a call bigger than a whole budget answers `422 budget_cost_exceeds_limit`. A call is charged before it writes and keeps its charge however it ends, each retried attempt included. People are never budgeted, services only with `.services(true)`. `#[backroom::action(.., budget = "10/hour")]` throttles one action.
- **The circuit breaker.** Spending a budget trips the token: it is `read_only` from then on, on every surface (every write reads the trip, on every panel), until an administrator or the person it acts for clears it on the Tokens page (`POST /tokens/{id}/clear-trip`, `Acting::clear_trip`, or `backroom:token-clear-trip <id>` on the console). The trip is audited and the `notify_roles` hear of it.
- **What an agent sees.** MCP `whoami`, `backroom whoami` and `GET /guardrails` show its trip and budgets; a write its trip took away says to stop and tell its person (`refusal.guardrail_tripped`), on MCP, REST and the CLI alike.

[`authorization.md`](authorization.md#agent-guardrails) has the details.

## Branded CLI

Shipping the CLI to your own customers? It's optional: `backroom` works as it is. A crate with `backroom-cli` as its one dependency (no laravel-rust) builds the same CLI under your name:

```rust
fn main() -> std::process::ExitCode {
    backroom_cli::Brand::new("acme")
        .display_name("Acme")
        .version(env!("CARGO_PKG_VERSION"))
        .default_url("https://portal.example.com/admin")
        .run()
}
```

`acme --help` says `acme` throughout, with its own summary ("Remote CLI for Acme.", or `.about(…)`). Everything a person meets derives from the name, which is 1 to 32 lowercase ASCII letters, digits and `-`: the variables `ACME_PROFILE`, `ACME_URL`, `ACME_TOKEN` and `ACME_API_BASE`, the profiles in `~/.config/acme`, the cache in `~/.cache/acme`, error hints, the commands `page` prints, and the browser login's page title. It never reads `BACKROOM_*` or backroom's profiles. `default_url` lets `acme login` skip `--url`, and a call with `ACME_TOKEN` and no profile goes there; a saved profile always wins. The protocol stays the same: the OAuth client id `backroom-cli` (the consent page shows "A command-line application"), `bkrm_` tokens, the panel's metadata keys and the MCP server's name. The `User-Agent` is `acme/<version> backroom-cli/<version>`.
