# Order Operations

A small backroom app on backroom's public API only: sales people compose orders, dispatchers move
them on a board, a supervisor approves dispatches, and an agent edits notes and asks to dispatch.
The order form is a React component, the orders list is a Kanban board and the record page is a
review, all on backroom's extension kit. backroom keeps the login, the validation, the approvals,
the audit trail and the API. [`WALKTHROUGH.md`](WALKTHROUGH.md) goes through its three flows step
by step.

Every status change goes through a declared action under the version the page read, so a stale card is refused and a dispatcher's dispatch waits for a supervisor. When a custom element fails, the page shows backroom's own controls with what you typed.

A browser check runs the three flows in Chromium on every change, with the showcase's extensions as they are and with a frozen earlier set, and records the [walkthrough](WALKTHROUGH.md). An [agent exercise](https://github.com/tevkert/backroom/tree/main/examples/order-ops/exercise) gives a coding agent one task on the showcase and an objective check.

## Run it

From a checkout of backroom's repository:

Before you start, unset `DATABASE_URL`, `DB_WRITE_URL` and every other `DB_*` variable your shell
exports, and don't run these commands under a `.cargo/config.toml` whose `[env]` sets one (Cargo
reads that file in this directory and every parent): the app reads its environment ahead of
`.env`, and `migrate:fresh` resets whatever database those name.

```shell
(cd ui && npm ci && npm run build)        # once per checkout: the SPA backroom embeds
cd examples/order-ops
cp .env.example .env
cargo run -- key:generate --force
cargo run -- migrate:fresh --seed --force # tables and the seed
cargo run -- order-ops:documents          # the two delivery notes, uploaded as Ben
cargo run                                 # http://127.0.0.1:8000/admin
```

The first line is the only Node step, and it builds backroom's own SPA, which a git checkout
doesn't contain (the published crate ships it). The showcase's frontend needs no Node:
`extensions/ops/composer.js` is committed, and the frontend project only rebuilds it.

## People

Every seeded person's password is `password`.

| Person | Email | Role | What they do |
| :--- | :--- | :--- | :--- |
| Ada | `ada@example.com` | admin | everything; sets prices and reads delivery notes; her dispatch waits for Sam too |
| Ben | `ben@example.com` | sales | composes and edits orders and their lines, attaches delivery notes, updates stock (prices are read-only to him) |
| Sam | `sam@example.com` | supervisor | confirms and cancels orders, approves dispatches, picks the warehouse |
| Dina | `dina@example.com` | dispatcher | confirms, dispatches (once Sam approves) and cancels orders, writes notes; reads no delivery note |

The agent is a token, not a person: `cargo run -- backroom:token agent:ops-assistant --role
dispatcher`. It acts as a dispatcher and may write only the notes; its dispatch waits for Sam.

## Reset

With the database settings unset as above, `cargo run -- migrate:fresh --seed --force`, then `cargo run -- order-ops:documents`. The second
command attaches the sample delivery notes (`samples/`) to `OP-1006` and `OP-1007` as Ben would
upload them. First it deletes every stored delivery note no order references, under
`storage/app/private/backroom/delivery-notes/` (the `local` disk's `backroom/delivery-notes/`
keys); after a fresh seed that is all of them. An order that already has its sample keeps it, so
running the command again leaves one file per order.

It is a reset command for this showcase's own copy: don't point it at storage a running server
uses, where a note uploaded a moment ago may not be referenced yet.

Each record the walkthrough moves is reserved for one step, so the flows run in any order:

| Number | Status | Used by |
| :--- | :--- | :--- |
| `OP-1001` | pending | flow 1: an edit in the composer, Preview, save |
| `OP-1002` | pending | flow 1: an edit conflict (two sessions) |
| `OP-1003` | pending | flow 2: a confirm, dragged |
| `OP-1004` | confirmed | flow 2: a dispatch from the keyboard, waiting for approval |
| `OP-1005` | confirmed | flow 2: the stale card |
| `OP-1006` | confirmed, delivery note | flow 3: Dina's dispatch from the review, approved by Sam |
| `OP-1007` | confirmed, delivery note | flow 3: the agent's refused edits and its dispatch |
| `OP-1008` | pending, two lines | flow 1: the line items below the composer |
| `OP-1009`–`OP-1015` | pending, confirmed, dispatched, cancelled | background |

Products `OPS-001` to `OPS-008`; only `OPS-003` is on sale.

## Files

| Path | What it is |
| :--- | :--- |
| `src/app.rs` | the application: migrations, the panel, the session guard, the CSP middleware, the login routes |
| `src/admin/` | the resources: products, orders, order lines (edited only inside their order), users |
| `src/transitions.rs` | `confirm`, `dispatch` (approved by a supervisor) and `cancel`, the only way a status changes |
| `src/csp.rs` | the Content Security Policy on every HTML page, with the request's nonce |
| `src/console.rs` | `order-ops:documents` |
| `src/compat.rs` | the frozen extensions, built only with `--features compat` (below) |
| `database/` | migrations and seeders |
| `extensions/ops/` | the extension modules: `pricing.js` (Products' pricing group), `board.js` (the orders board), `review.js` (an order's review), `composer.js` (the order form, built from `frontend/`) and `ops.css` |
| `extensions/_types/main/` | the resources' TypeScript declarations, from `cargo run -- backroom:extension --types <resource> --panel main` |
| `frontend/` | the composer's React source, its build and the tests of every ops element |
| `compat/` | the frozen extension modules and `compat.json`, their sources and hashes |
| `browser/` | the browser check |
| `exercise/` | [the agent exercise](exercise/README.md) |
| `install-check` | runs the commands above, and the exercise's, on a fresh copy of a commit, with none of your shell's database settings (CI runs it) |
| `tests/it/` | the Rust tests, with their goldens in `tests/golden/` |

## Rebuilding the composer

```shell
cargo run -- backroom:extension   # keeps extensions/_kit/, the kit's copy, current
cd frontend
npm ci
npm run build                     # writes ../extensions/ops/composer.js
npm run check                     # type-check, a fresh build equal to the committed bundle, the tests
```

Commit `extensions/ops/composer.js` with its source.

## The frozen extensions and the browser check

`compat/` holds extension modules frozen at a known commit, each with its SHA-256 in
`compat/compat.json`:

- **previous consumer**: two field elements written against an earlier release (a raw element
  and a kit element), each with the commit it was taken from, bound to Orders' notes and
  reference;
- **compatibility fixture (release candidate)**: the ops modules as this release ships them.

`ORDER_OPS_EXTENSIONS=frozen`, in a build with `--features compat`, serves them in place of
`extensions/ops/` and binds the two legacy field elements. backroom's SPA tests mount them in
JSDOM (`ui/test/spa/compat.mjs`), and the browser check runs them in Chromium:

```shell
cargo build -p backroom-order-ops --features compat && cargo build -p backroom-cli
cd examples/order-ops/browser
npm ci && npx playwright install chromium
npm run check          # all five runs; the report and the videos go to report/
npm run walkthrough    # only the walkthrough's run, to record it
```

Its five runs: the frozen bytes; the three flows in the current mode and the legacy fields in the
frozen one, with every page's CSP evidence; recovery when a module fails, throws or is late; and
a negative control, a broken board the check must catch. Each run resets the app with the two
commands above into its own directory.
