# The backroom protocol

This directory describes what backroom's clients rely on: the single-page app (SPA), extensions
built on the kit, the `backroom` CLI, and agents that use the bearer API or MCP. It is written for
someone building another client, or another server for these clients. Rust apps that embed
backroom don't need it.

Every file is generated from backroom's sources, or copied from a fixture that backroom's own
tests check, by `scripts/protocol`. CI fails when a file here is stale. Don't edit these files by
hand.

## What is here

| File | What it holds |
| :--- | :--- |
| `protocol.json` | The index: the versions, the distribution this directory pairs with, the client matrix, every file with its SHA-256, and a `digest` over the index |
| `contract.schema.json` | Every JSON reply of the admin API, as one JSON Schema bundle. `x-routes` maps each route and status to its reply types, and `x-errors` holds the default error replies. The bootstrap the SPA's page carries is the `Bootstrap` definition |
| `openapi.json` | OpenAPI 3.1 for the advertised current Bearer operations, with request parameters, bodies, response media and schemas |
| `routes.json` | Every route: method, path, the mounts that serve it, its replies, whether `/schema` advertises it (`advertised`, with what it does) or not (`internal`, with why), and the clients it is promised to (`clients`) |
| `conventions.json` | The `conventions` object `/schema` sends: ids, list parameters, concurrency, writes, actions, approvals, dry runs, runs, uploads and errors |
| `transport.json` | Mounts, headers, limits, error bodies and action outcomes |
| `mcp.json` | The MCP server's name, its instructions, its built-in tools, and how a tool error and a JSON-RPC error look |
| `kit/*.d.ts` | The extension kit's declarations |
| `vectors/*.json` | Cases that the server, the SPA and the CLI all compute the same way: route matching, conditions, formats, panel URLs, patterns, slugs, and the fact checker |
| `exchanges/*.json` | Behaviour beyond shapes: what a client sends and what it gets back, step by step |
| `scenarios/downstream.json` | A whole client script with the facts each reply must hold |
| `examples/*.json` | One app's manifest and MCP tool list, for an agent |

## Using OpenAPI

Resolve the path templates against the configured Bearer mount. The default is `/api/admin/v2`.
A configured app can export concrete paths with
`backroom:openapi --panel main --surface api --kind agent --role ops`.
A synthetic actor's projection describes discoverable names. Each request still checks identity and access.
Use the exact status before its class, keep repeated query keys, and respect
`x-backroom-query-templates`, `x-backroom-exclusive` and `x-backroom-part-order`.
Send upload parts in order, with a filename on the last part. The export query
`format=jsonl` selects `application/x-ndjson`. A list may supply a cursor without a paging hint.
Never send a page with a cursor. When more rows remain without a cursor, continue by page.

## Versions and pairing

`protocol.json` names:

- `format`: the layout of this directory;
- `version`: the backroom release these files describe;
- `http`: the API major version, the `v2` in `/api/admin/v2`;
- `kitAbi`: the extension kit's ABI;
- `contract`: the SHA-256 of `contract.schema.json`;
- `distribution`: the browser distribution (`distribution.json`, served under `/vendor/backroom`) these files pair with, by its name, version, contract hash and kit ABI.

The SPA is built against one exact contract and ships with its server: the distribution's
`protocol.contract` is the same hash as `contract` here.

## The compatibility promise

Within one `http` major and one `kitAbi`, backroom keeps everything these files describe for the
SPA, the kit, the CLI and agents: the replies in `contract.schema.json`, the behaviour in
`exchanges/`, the conventions, the transport, the MCP conventions and the vectors. Nothing else is
promised: not Rust attributes, database layouts, pending jobs, the descriptions inside the schema
(they explain and may name Rust types), or a route that no supported client is listed for.

A route's `clients` say who may rely on it. The SPA relies on every route of the session mount,
advertised or not. The CLI and agents rely on every advertised route of the bearer mount. An
`internal` route is not advertised to API clients, which is not the same as unused: the SPA calls
several.

Every existing `enum`, `const` and closed union remains exhaustive. This includes field kinds,
conditions, rules, board items, page sections, spans, paging, actors, actions, statuses and outcomes.
Widening a closed choice needs a new HTTP major or kit ABI as applicable.
For new extensible codes use strings with examples and specify how clients handle unknown values,
as for error codes and audit events, or add an optional field. Reserve closed choices for exhaustive sets.
To print the inventory including inline discriminators, run
`cargo test -p backroom-contract --test closed discriminator_inventory -- --nocapture`.

These changes are compatible:

- a new optional key in a reply;
- a new route;
- a new reply type;
- a reply type narrowed;
- a new value where a field is an open string (`error.code`, a run's `error.code`, an audit event);
- a new kit member, which an extension tests for before using it;
- a new exchange, vector case or fact.

These are breaking, and come only with a new `http` major (a new mount, while the old one answers
`404 api_version`) or a new kit ABI:

- a key removed, or no longer always sent;
- a type widened;
- a new value of a closed enum;
- a route or a status removed;
- an exchange changed;
- a vector case changed or removed;
- a scenario fact changed or removed.

`scripts/compat <ref>` reports what changed since a release, for replies, recorded requests and
their facts, the Rust API and the extension ABI.

## Exchanges

An exchange is a list of steps. Each step has a request (method, path, headers, and a JSON
`json` body or a raw `body`), the reply's `status` and any headers it must carry exactly, the
values it `capture`s (by JSON pointer, or `header:<name>`), and `facts` about the reply. `mounts`
names where the exchange is played (`bearer`, `session`, `mcp`), and a step may name its own
`mount` (`mcp`, `oauth`). A step with `"credentials": false` is sent without the mount's token or
session. A step with `scenario` is played by the downstream scenario's event of that label
instead. `clients` says what each client does with the replies. backroom's own tests hold the
SPA and the CLI to their halves, except the halves `unchecked` lists: those describe the client,
and no test of this directory checks them.

The host fills the placeholders:

| Placeholder | Value |
| :--- | :--- |
| `{api}`, `{previous_api}` | the mount's API base, and the previous version's |
| `{mcp}`, `{oauth}` | the MCP endpoint, and the OAuth endpoints' base |
| `{resource}`, `{id}` | a resource and one of its records (`setup: "a record"`) |
| `{field}`, `{value}`, `{other_value}` | a writable text field and two values for it |
| `{nullable_field}`, `{note}` | a nullable text field and a value for it |
| `{integer_resource}`, `{integer_field}` | a resource and a 64-bit integer field |
| `{direct_action}`, `{approval_action}`, `{queued_action}` | an action that runs at once, one that waits for approval, and one that runs in the background |
| `{key}`, `{queued_key}` | idempotency keys |
| `{token}`, `{token_without_prefix}` | the token in use, and the same without its `bkrm_` prefix |
| `{stale_identity}`, `{stale_csrf}` | an identity this session no longer has, and a CSRF token from elsewhere |
| `{missing_resource}`, `{missing_tool}`, `{unlisted_tool}`, `{list_tool}`, `{unknown_argument}` | names that don't exist, a tool that exists but isn't listed for the caller, a listed tool, and an argument no tool takes |
| `{over_budget_json}`, `{over_budget_mcp}`, `{over_registration_bytes}`, `{over_byte_limit}` | bodies too large for each limit, generated rather than stored |

## Facts

A fact checks one value of a reply. It names one place, `"at"` (a JSON pointer, which may hold a
placeholder such as `/data/{field}`), `"header"` (any case), or `"text": true` (a body that isn't
JSON), and one or more checks: `is`, `not`, `present`, `absent`, `type`, `contains`, `ids`,
`ordered_ids`, `len`, `every_lacks`, `has`, `lacks` (with an optional `by`), and `count` (`where`
and `is`). A `{name}` in a value is a captured value. A value that is only a template keeps the
captured value's type. Numbers compare exactly. A key named `id` or ending in `_id` compares as
text when both sides are keys (a string or an integer), because a server may send a key as a
string or as a number; `null` is never the text `"null"`.

A lint keeps facts from depending on one server's run: no whole objects, no opaque or per-run
values (`trace_id`, `etag`, `version`, a time) except through a capture, no generated strings
(alone or inside a longer one), no order the request didn't ask for (a row read by its place in
`data` needs a `sort=`), no identity written literally, no translated text, and no check given the
wrong kind of operand.
`vectors/facts.json` holds a case for every check and every lint rule. Another checker passes all
of them.

## The scenario

`scenarios/downstream.json` is the downstream fixture app's client script. It lists the `actors`
(each token by alias, never its secret), the `people` the host creates, the `bases`, the `host`
steps (`deliver`: run a queued run; `travel`: move the clock), the `events`, and the `files` it
uploads. Each event declares the outcome it must have (`expect`), what it captures, and the facts
its reply must hold. `examples/` holds that app's manifest and `tools/list` as its agent sees
them, with per-run values replaced by `<opaque>` and `<time>`.

## Running the scenarios against another server

Nothing here runs them for you: there is no network runner, scenario language or adapter
interface. A second server needs:

- **Base URLs.** The host supplies `{api}` (the bearer API base) and `{mcp}` (the MCP URL). An
  exchange with a session half also needs the session API base and a way to sign in.
- **Identities.** The scenario's `actors` (kind, roles, mode) and `people`. The host mints one
  token per alias by its own means and creates the people. Tokens never appear in these files.
- **Setup.** Each implementation owns its app definition (the resources the scenario uses), its
  people and tokens, `deliver` (worker control), `travel` (the clock), its database and
  teardown. The portable parts are the requests, captures, expectations and facts: they never
  read a database or call a test hook.
- **Parity.** Report each failed fact and each failed expectation as a gap.

The page shell, the bootstrap and the session conventions an embedding server must keep are in
backroom's `docs/embedding.md`.
