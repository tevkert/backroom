# Deployment & Recovery

What a panel runs on its own once deployed, what it keeps and for how long, what to do when background work goes wrong, and compressing the API's replies behind a proxy.

## 1. What runs by itself

backroom registers three laravel **ticks**. A tick runs inside every HTTP server process (`serve`), every queue worker (`queue:work`) and every console command of your own marked `with_ticks` (`#[command("feeds:watch", long_running, with_ticks)]`), each on its own timer; other console commands, `schedule:run` and tests don't run them. A tick that fails logs the error and runs again at its next interval.

| Tick | Every | What it does | The same, by hand |
|---|---|---|---|
| `backroom.runs` | 15 seconds | Pushes a queued run again when its push was lost, ends a queued run that never started within its `start_within` (`failed`, `not_started`), and ends a running run whose worker stopped sending heartbeats (`failed`, `worker_lost`) | `backroom:runs:reconcile` |
| `backroom.files` | hour | Lets go of the input files of approval requests past their deadline, then sweeps every panel's expired uploads, let-go files and abandoned writes, and its old hourly quota windows | `backroom:files:sweep [--panel <id>]` |
| `backroom.impersonations` | 5 minutes | Ends impersonations (viewing as someone) past their time limit, on every panel | `backroom:impersonations:sweep [--panel <id>]` |

A deployment that keeps a server, a worker or such a command running needs nothing more for these. One that runs none of them (the app only answers through another host, or runs as one-off commands) runs the fallback commands on a schedule instead, for example from laravel's scheduler, which one `schedule:run` cron entry drives. Put the tasks in a module of their own:

```rust
// src/schedule.rs
use laravel::config::Config;
use laravel::schedule::Schedule;

/// The panel's scheduled commands, registered with `.with_schedule(schedule::tasks)`.
pub fn tasks(schedule: &mut Schedule, _: &Config) {
    // Every deployment: history older than 90 days, once a day, on one server.
    schedule.command("backroom:prune").daily_at("03:30").on_one_runner();

    // Only where nothing runs the ticks.
    schedule.command("backroom:runs:reconcile").every_fifteen_seconds().on_one_runner();
    schedule.command("backroom:files:sweep").hourly().on_one_runner();
    schedule.command("backroom:impersonations:sweep").every_five_minutes().on_one_runner();
}
```

Then register it in your `configure()` (`src/lib.rs` in the [starter](getting-started.md)): declare the module with `pub mod schedule;` and add `.with_schedule(schedule::tasks)` to the builder. Laravel finds a `#[schedule::tasks]` function by itself only in a library named `app`; an app named otherwise, as the starter's `my_app` is, registers its schedule like this, or `schedule:list` lists nothing. `schedule:list` shows what will run.

`on_one_runner()` keeps a task to one server per minute through a cache lock, so every server that runs `schedule:run` needs the same shared cache store (`CACHE_STORE=database`, with its lock table, or `redis`). With the default `memory` store, each process takes its own lock and every server runs the task.

**History pruning is never automatic.** No tick deletes audit rows, decided approvals, idempotency keys, ended runs or notices: schedule `backroom:prune` yourself, as above, at the retention you choose ([what it deletes](#what-backroomprune-deletes)).

## 2. Data and retention

### What persists

- **Records and the audit log.** A write's audit row holds the record's values before and after: a `.redact()` field's value is masked, and a write-only field (`.password()`) is left out.
- **Requests that wait.** An approval stores the whole request as sent (the input, the reason, the target IDs, the targets' values with `.redact()` fields masked, and a preview of the planned changes) for its approvers to read. A queued run stores its input, and once it ends its output too (the result, notes, failure reasons); the input stays after the run ends. An import check stores its ticket. Each stays until `backroom:prune` deletes it.
- **Requests that run at once** store no input: the audit row names the targets, and an `idempotency_key` stores a hash of the request and a receipt: the audit row the action wrote, or the run or approval it started.
- **Files.** Uploaded files stay with their record, or with their approval or run until it ends, then the sweep removes them. A file an action returns stays until its `artifact_ttl` (7 days by default).
- **Notices** stay 30 days (`backroom:prune --notification-days`). Tokens stay until revoked, ended impersonations stay as a record of who viewed as whom.

### Sensitive values

- Don't send a secret as an action's input, or in a request's reason, when the action can wait for an approval or run in the background: the request is stored as sent, approvers read it, and it reaches your backups. Send a reference instead (the record or the secret store's key the action should use) and read the secret in the action's body, when it runs.
- Mark a column holding a secret `.redact()`, or `.password()` for a password hash, so audit rows and approval previews never carry its values.
- Hand a secret to a person with a `reveals` action ([Actions](actions.md#secrets-reveals)): its value is never stored, audited or logged.
- Keep secrets out of notices: a notice is stored for its recipients until it's pruned.

### What `backroom:prune` deletes

`backroom:prune` first expires approvals nobody decided in time, then deletes, with the default `--days 90`:

- audit rows older than 90 days;
- approvals decided more than 90 days ago, except an approved one whose run hasn't ended;
- idempotency keys older than 90 days, except those of a pending approval, an approved one whose run hasn't ended, and a run that hasn't ended (a retry must still find them), and the guardrail charges of pruned keys, so a request sent again under a pruned key is charged again;
- runs that ended more than 90 days ago;
- OAuth codes and grants a day past their expiry, OAuth rate-limit windows older than an hour, and OAuth clients: one never used 24 hours after it registered, whatever `--days` says, and one used before but not in the last 90 days. A client with an unexpired code or an active token stays either way;
- whatever expired regardless of `--days`: returned files past their `artifact_ttl`, and notices older than `--notification-days` (30), with their read receipts.

Every prune ends with a file sweep of every panel. Related guidance: [Background runs](actions.md#background-runs-queued) and [Running a queue worker](#running-a-queue-worker) for the queue, [Notifications](notifications-and-languages.md#notifications) for notice retention, and [Runs](actions.md#runs) for `idempotency_key` and retries.

## 3. Recovery checklist

1. **Supervise the worker.** Run `queue:work` under a supervisor that restarts it (systemd, your platform's process manager). A running run sends a heartbeat every 5 seconds. When none has arrived for 60 seconds, the reconciler ends the run `failed` with the code `worker_lost` ("The worker stopped; the work may be partly done."). A queued run nobody picks up shows "Waiting for a worker" after 30 seconds and fails as `not_started` ("Nothing ran.") once its `start_within` passes; a lost push is sent again after 2 minutes, then 4 minutes later, then every 8 minutes, five times at most.
2. **Treat a recurring reconciliation error as an outage.** `backroom: reconciling runs failed`, logged every 15 seconds by every process, means the pass itself can't run (the database is unreachable, a migration is missing). Run `backroom:runs:reconcile` by hand to see the error, fix it, and the next ticks catch up (each pass takes up to 500 runs of each kind). `backroom: re-dispatching a run failed` names a run whose push the queue refused: check the queue connection. For `backroom: sweeping files failed`, `backroom:files:status` lists stale destinations and what is due, and `backroom:files:sweep` runs a pass now.
3. **Run preflight before deploying.** `backroom:preflight --strict --json`, run with the build you're about to deploy and before migrating, compares pending approvals, queued and running runs and unconsumed import checks with it ([Before deploying](getting-started.md#before-deploying)). Drain the workers around a deploy that changes what an action does.
4. **Check the outside effect before retrying.** A run that ended `worker_lost` or `timed_out` keeps every chunk it committed: its progress counts them, and those records stay changed. A call to another system in the unfinished chunk may have gone through even though its database changes rolled back. Look at that system first (by the key you sent it, from `CallKey::stable(..)`, or by its own records). Then request the action again for the targets it didn't finish: the run counts them, and the records show which they are. The ended run no longer counts against the requester's `max_active_runs`. A direct action that answers `409 outcome_unknown` is the same case: nobody knows whether it took. While the ledger keeps a key, the same `idempotency_key` doesn't run a request again: a direct action answers `409 already_ran` (or `outcome_unknown` while its outcome was never recorded), and a queued one answers with the run it started, the one that failed. A new attempt needs a new key. The ledger keeps a key until `backroom:prune` deletes it (older than `--days`, 90 by default, unless its approval or run is still live, as [What `backroom:prune` deletes](#what-backroomprune-deletes) says); after that the same key and request run again, so a client must not retry with a key older than the prune window.
5. **Restore the database and the files together, in isolation.** The `backroom_uploads` ledger in the database names the objects on the disks, so restore both from the same moment. Restore into an environment of its own, with its own database, storage and queue and without the live mail or outside credentials: any server or worker you start there runs the ticks on what it finds, so it pushes the restored queued runs (which then run their actions) and ends the restored running ones. Boot refuses a disk whose destination changed while live rows remain; give each disk the destination it had, or boot the copy with `u.allow_stale_destinations()` to inspect it (those rows are then never consumed, swept or served). Check the copy (`backroom:files:status`, `backroom:preflight --strict`) before you promote it or copy anything back.

## 4. Compressing the API's JSON

backroom negotiates compression only for its static files ([embedding](embedding.md#3-compression)). Its API replies (`{apiBase}/schema` is the largest: about 187 KB of JSON on the demo, 27 KB gzipped) go out uncompressed, so compressing them is optional and belongs to whoever sits in front: your reverse proxy, or a compression layer in your app. With Nginx, for example:

```nginx
gzip on;
gzip_types application/json;
gzip_comp_level 6;
gzip_vary on;
```

Caching keeps working through it. A proxy that compresses a reply weakens its `ETag` from `"<hash>"` to `W/"<hash>"`, as Nginx does. The browser and the CLI keep the tag in the form they received and send it back in `If-None-Match`. backroom compares tags weakly, quotes and every header line included, so either form of the same tag answers `304`. The SPA and the prefetch snippet take either form of the bootstrap's `schema_etag` as the same manifest. A proxy that drops the `ETag` costs only the cache: every page load fetches the manifest in full. Keep the replies' `Cache-Control: private, no-cache`: a shared cache must never store them.

## Waiting work across deploys

A pending approval, a queued run and an import check remember what their action does when they are requested: its table and key, operation, target kind, queued or direct, side effect, `on_refusal` and `revision` (and a relation's tables). If a deploy changes any of that before they run, they end `stale` (`contract_changed`) instead of running under the new meaning, and the requester asks again; labels, roles and other presentation never count. Limits aren't frozen: work that no longer fits a lowered `max_targets`, a newly required version or a stricter import approval ends `stale` (`limits_changed`). When an action's body comes to mean something else for the same request, bump its revision, `#[backroom::action(revision = 2)]`, so nothing requested under the old meaning runs under the new one.

A resource over a custom `ResourceStore` is identified by its slug and key field alone, unless the store implements `table_identity()`: without it, pointing the slug at another store goes unnoticed, and work requested before runs against the new one's rows.

A queued run executes on whichever worker takes its job (`backroom.run`), and nothing can stop an old worker from running a job it already took. So on every deploy that changes an action's declaration:

1. Stop or drain the queue workers.
2. Deploy the web processes, which take requests and decide approvals, and the workers together.
3. Restart the workers.

## Before deploying

Run `cargo run -- backroom:preflight --strict --json` with the candidate before migrating. Use `--panel main` to limit the scan. By default it includes work on removed panels. The command groups pending approvals, queued and running jobs and unconsumed import checks by declaration and verdict. It reads stored grants and current requirements. **Application identity resolvers and approval declarations must have no side effects.** Execution still checks live permissions, row scope and target hashes.

It also looks at two things that aren't waiting work:

- **`bot_admin_role`** (blocking): a live agent or service token that acts for nobody and holds one of the panel's admin roles. Every request with it gets `401`. Revoke it, then mint one with a role of its own or one that acts for an admin.
- **`unprotected_secret_field`** (advisory): a field named like a credential (`api_key`, `access_token`, `password_hash`, …) that agents can read. Mark it `.human_only()`, or `.redact()` to mask it in the audit log too.

A completed report exits 0. With `--strict`, incompatible work or incomplete evidence (`unreadable` or `migration_required`) exits 3. Already stale work, running jobs, expired starts and checks that need approval on commit are advisory. A handled failure such as an unknown panel exits 1. Invalid arguments exit 2.

The candidate must boot on the current schema. If boot fails, restore a snapshot to an isolated database and storage copy. Apply pending migrations there with a compatible runner and run strict preflight against that copy before deploying. A boot failure gives no compatibility result.

Use `backroom:inspect <slug> --kind human --role ops --explain` to see the action revision that outstanding work will meet. The JSON run decision includes `revision`.

## Running a queue worker

The demo runs background actions on `sync`. For live progress and cancel, and in production, use the database-worker profile:

1. Set `QUEUE_CONNECTION=database` in `.env`.
2. Add a migration that holds only `laravel::queue::tables!();` (the demo ships one, `create_jobs_table`) and run `cargo run -- migrate`. Since laravel-rust 0.2.0, `queue::tables!()` also indexes `jobs (queue, id)`; an older jobs table on PostgreSQL can add that index.
3. Start a worker beside the server: `cargo run -- queue:work --queue=scrapers,default` (`scrapers` is the queue `rescrape` names).

On SQLite the database queue competes with the app for the write lock; under load, prefer Redis or a separate SQLite file for the queue. The reconciler is a tick that runs every 15 s in every server and worker process; a deployment that keeps neither running can run `backroom:runs:reconcile` from cron instead. [What runs by itself](#1-what-runs-by-itself) lists every tick and its fallback, what `backroom:prune` deletes, and a recovery checklist for a stopped worker.

## Boot errors

Boot checks every panel's configuration before the application serves a request, and lists every problem it finds, each with where it is: ``backroom panel `main`: resource `orders`: field `total`: …``. One problem reads as a single line; several come numbered under `backroom boot failed with N configuration problems:`. Add checks of your own with [`Resource::check`](resources-and-fields.md#boot-checks), [`ResourceStore::check`](resources-and-fields.md#boot-checks) and [`Extension::check`](extensions.md#boot-checks); boot reports them with its own.

## Logs

backroom logs through `tracing` under the target `backroom`: `RUST_LOG=backroom=info` selects its events, and a longer prefix one area's, such as `backroom::approvals=debug`. Filter by prefix: a target's last segments name internal modules, which change between releases.

## Databases

backroom runs, and its whole test suite passes, on SQLite 3.35+, PostgreSQL 14+ and MySQL 8.0.19+ (CI runs PostgreSQL 17 and MySQL 8.4). MariaDB isn't tested.

- **MySQL**: boot refuses a server without strict mode (`STRICT_TRANS_TABLES`, MySQL 8's default) or below 8.0.19, naming the fix. Writes read committed data: set it on connect with `ConnectionConfig::initialize("SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED")`; otherwise each write checks the session's level and switches its own transaction (a one-shot `SET TRANSACTION` isn't honoured).
- **MySQL text in metrics**: text partitions, text splits and distinct counts compare exactly (`Foo`, `foo` and `föo` are three groups), under a `utf8mb4` collation. A text column in another character set refuses those queries; `ALTER TABLE … CONVERT TO CHARACTER SET utf8mb4` converts a table's columns.
- **Read replicas**: a token, a run's claim, checkpoints and stop, the update that settles an approval with the reply to it, and a retry under an idempotency key are read from the primary. Lists, single records and the inbox read the replica, and so does the first look-up of an approval or run to approve, reject or cancel: for one requested a moment ago it can answer `404` until the replica has it. laravel-rust's sticky connections, on by default, keep a request that wrote on the primary for its own later reads; with `sticky(false)` those reads, like the next request's, can miss a write the replica hasn't received yet.
- **Lock waits**: set `lock_timeout` (PostgreSQL) or `innodb_lock_wait_timeout` (MySQL) below your request timeout. A write that waits too long answers `503 busy` after its retries, as SQLite's busy errors do.
- **Explore** reads on PostgreSQL and MySQL use the writer connection (their timeouts are set per transaction or session), so size the pool for `concurrent` Explore requests plus as many statements still finishing after a dropped request. A pooler that queues clients (PgBouncer in transaction mode) starts the server's timeout late; the panel's concurrency limit is then what bounds the load. MariaDB's `max_statement_time` path is covered by unit tests only.
- **Time** is UTC everywhere, whatever the server's zone: backroom writes every timestamp itself and day buckets split at 00:00 UTC.
- **Totals on SQLite**: a `Sum` or `Avg` of a decimal column reads the column's values and adds them exactly in Rust (SQLite's own `SUM` adds floats), so it reads every row the list selects; PostgreSQL and MySQL add decimals in SQL.
- **Decimal sums.** On SQLite, a decimal `Sum` and a UTC chart's daily `Sum` or `Avg` use exact sums when the column declares `decimal(p, s)` or `numeric(p, s)` with scale 0 through 15. For each fractional value, its magnitude must be below `10^(15 − s)` and rounding it to a multiple of `10^-s` must reproduce the same stored double. Each whole value and every running total, scaled by `10^s`, must fit a signed 64-bit integer (the symmetric guard also excludes the minimum whole integer). Otherwise backroom retries with SQLite's native `SUM`, returns its result or error and warns once per table and column. An average finishes as a 64-bit float on every database. PostgreSQL and MySQL sum decimals exactly. Comparisons, minima and maxima are unchanged.
- **What differs, on purpose**: nulls sort last ascending on PostgreSQL and first on SQLite and MySQL (one order everywhere would cost PostgreSQL its sorted index scans), unless the field says where they go: `f.field(Article::published_at).nulls_last()` (or `.nulls_first()`, also on `via` fields) puts them there in both directions on every database, adding an `IS NULL` term only where the database's own order differs (that term can stop the sort from using an index). Boot refuses a placement on a field that isn't sortable, on a column that is never null, or on a JSON-path sort; JSON-path sorts compare typed values on SQLite and text elsewhere; case-insensitive search is Unicode-aware on PostgreSQL and MySQL and ASCII-only on SQLite; SQLite stores fractional decimals as doubles; ids have gaps after rollbacks on the servers.
