# HTTP API & Testing

## Mounts & Authentication

For the default `main` panel mounted at `/admin`:

| Surface | Base Path | Auth |
|---|---|---|
| SPA shell | `GET /admin`, `GET /admin/{*path}` | Session cookie (a guest is sent to the app's login page) |
| Session API | `/admin/api/v2/*` | Session cookie; `X-Backroom-Identity` on a panel with impersonation or view-as (`GET /schema` may leave it out and reports it); CSRF on writes. See [the session API from your own code](#the-session-api-from-your-own-code) |
| Bearer API (`main` default) | `/api/admin/v2/*` | `Authorization: Bearer <token>` (ignores cookies, identity and CSRF) |
| MCP server (`main` default) | `/api/admin/mcp` | `Authorization: Bearer <token>` |

Additional panels (non-`main` IDs) do not mount Bearer API or MCP endpoints until enabled explicitly with `.api(...)` / `.mcp(...)`.

A panel built with `.no_web()` mounts no SPA shell or session API: only its Bearer API and MCP. The `backroom` CLI reaches a custom Bearer mount for one call with `--api-base` or `BACKROOM_API_BASE`, on the panel URL's origin, without touching a saved profile:

```sh
BACKROOM_TOKEN=bkrm_… BACKROOM_API_BASE=https://app.example.com/api/operations/v2 \
  backroom --url https://app.example.com list shipments
```

The previous default bases (`/admin/api/v1`, and `/api/admin/v1` while `main` keeps its default Bearer mount) answer every request with `404` and the error code `api_version`, naming the base to use. A custom `.api(...)` path is the app's to version.

### The session API from your own code

The session API is the panel's own pages' API. Another page of your app on the same origin, a script with a browser session's cookies, or a test can call it too, under three rules:

- **The identity.** Every request names the screen it was built for: `X-Backroom-Identity: <identity>`, or `?identity=<identity>` on a `GET` the browser loads itself (an image, a download). On a panel with `.impersonation(..)`, or one another panel views as (`.view_as_from(..)`), a request without it, or with an identity that is no longer the session's, answers `409` with `error.code: "identity_changed"`, because an admin may have started or stopped viewing as someone since. A panel with neither accepts a request without one. A user your app's request guard signs in (`acting_as` in tests) never resolves an impersonation and needs none.
- **Discovery, `GET /schema`.** It is the one request that may leave the identity out: sent without one, it answers for the session and reports the current identity in its `identity` key. Read it there, then send it on every other request. On a panel another panel views as (`view_as_from`), two cases still answer `409 identity_changed`. When the session's view of this panel has run out (or the admin lost access), the discovery request that finds it ends the view; sent without an identity, that reply has no `error.return`, and discovery sent again answers as this panel answers the session's own login (`401` or `403` when the admin isn't one of its users). When it is sent the identity of a view that has ended (the one it just ended included), `error.return` is the way back, as for any other request built for that view: the web path of the panel the view came from, or `null` when that panel is no longer registered or has no web path. The panel's shell carries the same value in its bootstrap; [embedding](embedding.md#5-the-bootstrap) has the bootstrap's `identity` rules and [how the SPA sends it](embedding.md#8-session-identity-and-language).
- **CSRF on writes.** `POST`, `PUT`, `PATCH` and `DELETE` pass laravel's request-forgery check first: a browser's `Sec-Fetch-Site: same-origin` passes it, and anything else needs the session's token, `X-XSRF-TOKEN` with the `XSRF-TOKEN` cookie's value or `X-CSRF-TOKEN` with the token itself. A refusal is `403` with `X-CSRF-Error: token-mismatch`. `GET` and `HEAD` are never checked.

The Bearer API is separate: a token authenticates each request, and cookies, the identity and CSRF play no part. The session API refuses a token (`401`).

A `GET`, as a test of your app sends it with a signed-in session's cookies (`signed_in` is the response that signed the user in):

```rust
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

/// Reads `path` from the session API as the panel's own pages do: with the session's cookies, and
/// with the identity `/schema` reports for them in `X-Backroom-Identity`.
async fn session_get(app: &Application, signed_in: &TestResponse, path: &str) -> TestResponse {
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(signed_in).await;
    schema.assert_ok();
    let identity = schema.json()["identity"]
        .as_str()
        .expect("the screen's identity")
        .to_owned();
    app.get(format!("/admin/api/v2{path}"))
        .with_cookies_from(signed_in)
        .header("X-Backroom-Identity", identity)
        .await
}
```

backroom's own test suite runs this function against a panel with impersonation, where the same `GET` with the cookie alone answers `409`.

## OpenAPI export

The repository publishes `protocol/openapi.json` for the current Bearer API. It describes the advertised operations with path parameters for app-specific names. For an app's actual mount, resources and named actions, run `backroom:openapi` in the booted application. For example, with the demo configured and migrated, run this from the workspace root.

```shell
cargo run -p backroom-demo -- backroom:openapi --panel main --surface api --kind agent --role ops --output ops.json
```

- Select `--panel <id>` when there is more than one. The panel must mount the Bearer API. A headless panel works too. Always give `--surface api` and `--kind human|agent|service`.
- Repeat `--role <name>` and `--claim name=value` for the synthetic actor. Claims accept JSON or plain text. Without roles the actor has none. Supply any required tenant claim. An agent is non-delegated. The default mode is Full, or use `--read-only` for ReadOnly. Real accounts can have other scopes, owners and row policies.
- The command uses the same manifest projection and access hooks as the API. Configure the database for actor name resolution and human OAuth lookup. Use synthetic claim values and protect the file like the actor's schema.
- By default stdout contains JSON alone. `--output <file>` replaces a file atomically on success. If the destination is a symbolic link to a file, the command replaces the link with a regular file and leaves the target unchanged. Exit codes are 0 for success, 2 for invalid options or missing context and 1 for generation or output failure.

Use the API to check the current actor's actual access. A read may return a field subset, omit a key or mask a value with null. Read rows stay open. Follow `next_cursor` even without a paging hint. If `has_more` arrives without a cursor, continue by page. Create and update have separate field maps. PATCH accepts partial changes. Row policies and conditional requirements still apply.

## Core API Routes & JSON Envelopes

All routes below are relative to `/admin/api/v2` (or the Bearer API prefix):

Every route that names one record has `records` before the key (`/resources/{slug}/records/{id}`), so a record keyed like a collection route (`count`, `export`) is reachable; collection routes (`/count`, `/export`, `/actions/...`) sit directly under `/resources/{slug}`.

- **`GET /schema/index`** — where a client starts: the panel, the caller, and by name what `/schema` holds for them. `resources[]` (`slug`, labels, `group`, `abilities`, and the names of its `actions`, `views` and `metrics`), `pages[]` (`id`, `title`, `group`, its `tabs`, its record `sections`, and its `actions` as `{ resource, action }`), `widgets[]`, and `schema_paths`, which says where the rest is. It is a few KB where the whole schema of a large panel is a few hundred.
- **`GET /schema/resources/{slug}`**, **`GET /schema/pages/{page}`** — one resource's or page's entry of `/schema`, the same field for field. One the caller may not see is `404`, as one that doesn't exist. Each of these answers with an `ETag` of its own, so send it back in `If-None-Match` and an unchanged one is `304`.
- **`GET /schema`** — everything at once, for a client that needs the whole panel, the route map or the conventions: `endpoints[]` (every route an API client may call, `{ methods, path, does }`, generated from the same route table as the router) and `conventions` (ids, list query syntax, concurrency, writes, runs, uploads, errors), panel metadata, current actor (`actor.kind`, `actor.id`, `actor.roles`, `actor.is_admin`), `resources[]` (each with `slug`, `fields` JSON Schema + `x-admin`, `abilities` (what the caller may do now, its token's `access_mode` included; a field's `writable_on_create` / `writable_on_update` agree with it), `capabilities` (what the storage supports for anyone), `list_query` (`{ "trashed": { "enum": ["with", "only"] } }` where the caller may read the trash, else `null`), `actions`, `related`, `metrics`, and `quick_filters`: the field and named-filter names a list shows beside its search, at most three, only those the caller may use), `widgets[]` (`{ id, title }`), `dashboard`.
- **`GET /resources/{slug}`** — paginated list:
  - Query params: `page` or `cursor` (a reply's `next_cursor`), `per_page`, `q` (search), `sort` (`field` or `-field`), `filter[field][op]=val` (`eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in`, `contains`, `null`, and `within` on a date or timestamp: `today`, `yesterday`, `{n}d` for the last 1–730 days, `mtd`, `qtd`, `ytd` or `last_month` on the panel's clock), `view=name`, `trashed=with|only` (on a resource whose `list_query` offers it; `403` without trash access), `fields=a,b`. A filter on a readable field that isn't `filterable` is `403` with a message saying so.
  - Which operators a field takes depends on its type, and `/schema` lists them per field in `x-admin.filter_operators` (only on fields the caller may filter by). Text: `eq`, `ne`, `contains`, `in` (1 to 100 values), `null`. Numbers: `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `in`, `null`. Dates: `eq`, `gt`, `gte`, `lt`, `lte`, `within`, `null`; timestamps and date-times the same without `eq`; times of day: `eq`, `gt`, `gte`, `lt`, `lte`, `null`. `within` names a period that ends today on the panel's clock and moves with it, so a saved link keeps meaning "the last 7 days": `filter[placed_on][within]=7d`, MCP `{"placed_on": {"within": "7d"}}`. A notification's list link takes absolute comparisons only. Enums: `eq`, `ne`, `in`, `null`. Switches: `eq`, `null`. Relation keys and UUIDs: `eq`, `in`, `null`. A filterable via field (`product.name`-style): `eq`, `in`. A many field: `has`, `has_none`. Any other operator answers `422` naming the ones the field takes.
  - Response (`ListResponse`): `{ "data": [ { ...row } ], "page": number, "per_page": number, "total": number | null, "labels": { ... } }` (plus `has_more`, `next_cursor`, `trashed`, `row_actions` when applicable).
  - Cursors: a list sorted by its key or a plain stored column answers `next_cursor` while `has_more` is true (not grouped, not sorted through a relation, a computed value or a JSON path, and only with `APP_KEY` set). Send it back as `cursor` with the same query and leave `page` out: the next page starts after the last row, and the reply's `page` counts on. A page can answer `has_more: true` without `next_cursor` when its last row can't be a bound (a sort value too long to seal, a value the store can't compare); continue that list by offset, with `page` set to the reply's `page` + 1. `cursor` beside `page` (any value), a cursor from another list (actor, resource, sort, filters, search, view, trash or page size), a rotated `APP_KEY` or an altered token is `422` with `error.fields.cursor`; start again from page 1. A list that can't continue from one refuses `cursor` the same way. A cursor carries no permission: each page checks the reader as page 1 did. `/schema` marks a `large_table()` resource that has cursors with `"paging": "cursor"`. MCP `{slug}_list` takes the same `cursor` argument (a string; anything else is `422`), and the CLI `backroom list --cursor <token>` (its footer prints `next: --cursor …`). Count, views and export ignore `cursor`.
- **`GET /resources/{slug}/count`** — `{ "total": number | null, "exact": bool }`.
- **`GET /resources/{slug}/records/{id}`** — `{ "data": { ...row }, "version": "...", "labels": { ... }, "actions": { ... } }` (includes `"trashed": true` when the record is in trash)). The `ETag` header carries the same `version`.
- **`POST /resources/{slug}`** — create record (`201`): returns `Written` (`{ "data": { ... }, "version": "...", "labels": { ... }, "relations": { ... }, "truncated": [...], "links": { ... } }`), or `{ "saved": true, "id": null, "data": null }` when the creator can no longer read the written row.
  - An optional `Idempotency-Key` header (1–128 visible ASCII characters, one header line) makes the create safe to retry, on resources whose `/schema` entry has `"create_idempotency": true`. A retry with the same key and the same body creates nothing and runs no hook: it answers `201` with `Backroom-Replayed: true` and the record as the caller may read it now (the "saved, no data" reply once it's deleted, trashed, out of scope or unreadable). The same key with another body, or from another tenant, is `409 conflict`; a malformed key, or a key for a resource without `create_idempotency`, is `422`. MCP `{slug}_create` takes the same key as `idempotency_key`, and `ToolSpec::accepts_arbitrary_idempotency_key()` says which tools take any key a caller makes up. The dry run ignores it.
- **`PATCH /resources/{slug}/records/{id}`** — partial update (`200`, optional `If-Match: <version>`), returning `Written`. When the record changed since that version, `409` with `error.current_version` (and an `ETag`): re-read, re-apply, send again.
- **Inline child rows** — a record and every write reply carry `inline: { "<field>": { "rows": [..], "version": "..", "labels": {..}, "locked": true } }` for each inline field the caller reads (`locked` only when set). A write changes the rows with `"<field>": { "rows": [..], "version": ".." }`: the whole set in order, rows without `id` created, rows left out deleted (which needs the `version`; a stale one is `409 record_changed`). A row's error is at `error.paths` `[{ "field": "lines", "path": [2, "quantity"] }]`.
- **`POST /resources/{slug}/dry-run`**, **`PATCH|DELETE /resources/{slug}/records/{id}/dry-run`** — a write's checks, nothing written: `200 { "status": "dry_run", "op", "changes", "changes_hidden", "trashes", "confirmation" }`, or the error the write would give (a stale `If-Match` is `409` with `error.current_version`, as for the write). `refused` (with `refusal_message`, the refusal in words) names a refusal the real call would still meet although every check passed: `confirmation_unsupported`, a `standard` token's update that removes inline rows for good, which only their owner could confirm.
  - A field change is `{ "field", "before"?, "after", "origin"? }`. `origin` is `"server"` for a value the server writes (a server value, the tenant stamp, a parent key or position it fills) and `"derived"` for one `before_save` sets; it says who writes the column, whether or not the body sent the same value, and is absent for a value only the body supplies. A value is shown as the actor would read it after the save: a link to another tenant's row is `null` (a link to a row of their own tenant that they can't list keeps its key, with no label), a stored file its metadata (`{ name, type, size, … }`), and an upload the metadata the check read from it.
  - An inline field's change adds `rows`: each created, updated or deleted child row, `{ "change": "create" | "update" | "delete", "index"?, "id"?, "changes"?, "changes_hidden"? }` (`index` is the row's place in the body; a deleted row has only its `id`), and `labels` for its rows' keys.
  - `labels` holds the titles of the keys the changes show that the actor may list, as a record reply has them. MCP and agent answers carry `origin` and `rows` but no `labels`; an answer for a row the actor can't read carries neither `origin` nor `labels`, and echoes only what the body sent (a write-only field as `"[changed]"`, an upload as the metadata the check read from it; an inline field's `rows` list each row the body sent, as a create or an update, and none deleted).
- **`DELETE /resources/{slug}/records/{id}`** — delete or soft-delete (`204 No Content`, or `202 Accepted` when gated by an approval). When soft-deleted and the caller may restore the row, the response carries a `Backroom-Trashed-At` header.
- **`GET /resources/{slug}/export?format=csv`** (or `format=jsonl`) — streams filtered export (`text/csv` or `application/x-ndjson`) respecting active `filter[...]` and `q` parameters. It reads in chunks, each after the last row of the one before; an export that can't (a sort or store without exact bounds, or a row whose value can't bound one) reads offset chunks from there, and a row inserted or deleted meanwhile can then make another row appear twice or not at all.
- **`POST /resources/{slug}/actions/{name}`** — invoke row, bulk, standalone, or built-in action (e.g. `@restore`, `@force_delete`):
  - Body: `{ "target_ids": ["1", "2"], "input": { ... }, "reason": "..." }` (omit `target_ids` for standalone actions; `reason` is optional, below).
  - Completed response (`200`): `{ "status": "completed", "message": "...", "result": ... }` (or `202 Accepted` for pending approvals / background runs).
  - A pending approval (from an action, or a delete that waits for its owner) answers `202 { "status": "pending_approval", "approval_id", "expires_at", "confirm_by", "approver_roles" }`: `confirm_by` names the one person who confirms it, otherwise anyone holding one of `approver_roles` decides.
  - `reason` (at most 2,000 characters) says why you ask, for whoever approves the request. It is kept only with a request that waits, as the approval's `request_reason`, and isn't part of what an `idempotency_key` compares: a repeat keeps the first reason. A relation attach or detach takes it in its body too, and a `DELETE` in an optional body, `{ "reason": "..." }`.
  - `target_ids` takes strings or integers (`ids` is an alias). A page's actions run under the slug `page.<id>`.
  - A background run answers `202` with `Location: …/runs/{id}` and `Retry-After`; `result.download` (`{ name, url }`) is a file the action returned.
- **`POST /resources/{slug}/actions/{name}/dry-run`** — the same body; what the action would do, running nothing: `200 { "status": "dry_run", "targets", "approval", "confirmation", "queued", "changes", "changes_hidden" }`. For an action with a preview, `changes` lists each target's planned values; `changes_hidden` counts the preview's columns the caller may not read, and when it isn't `0`, `changes` is `null`.
- **`GET /resources/{slug}/options?field=<name>`** — a relation field's choices (`purpose=display|create|set|attach`, or `write`, which picks `create`, or `set` with an `id`; `with[<field>]=<value>` for a dependent field, which implies `write`; `q`, `page`). The field's `x-admin.option_purposes` in `/schema` lists the purposes it takes: a belongs-to field without a declared picker takes `display` only.
- **`POST /uploads`** — multipart in this order: `resource`, `field` (a file field, or `@<action>.<input>` for an action input), then the file part `file`. Answers `{ "upload": "upl_…" }`, which is the field's or input's value in the following write or action call.
- **`GET /runs`**, **`GET /runs/{id}`**, **`POST /runs/{id}/cancel`** — background runs. `status` is `queued`, `running`, `succeeded`, `failed`, `cancelled`, `denied` or `stale`; the last five are terminal. While a run is queued or running, `GET /runs/{id}` sends `Retry-After`. The `202` that starts a run is a flat receipt (`{ "status": "queued", "run_id", "queued_at", … }`), while `GET /runs/{id}` wraps the run in `data` (`{ "data": { "id", "status", "progress", … }, "actors": … }`): a poller reads `data.status`.
- **`GET /approvals/{id}`** — one request. While it waits, `changed_since` lists the targets whose fields differ now from what the request recorded (field names only, those the caller reads), `null` when nothing was compared; `can_withdraw` says whether the caller may take it back. **`POST /approvals/{id}/withdraw`** does: for whoever made the request, or the person its agent acts for when it waits for an approver. It answers the request, now `withdrawn`; one already decided is a `409`.
- **`GET /artifacts/{id}`**, **`GET /runs/{id}/artifact`**, **`GET /approvals/{id}/artifact`** — download a file an action returned (direct, background, approved), only for whoever ran it, until it expires. The body is always sent as `Content-Type: application/octet-stream` with `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff`, whatever type the action declared: an action's file is the action author's bytes, and serving it under a type the browser renders (HTML, SVG, even a mislabelled `.xlsx`) would let it run script on the API's origin. The declared type is in the run's or reply's `artifact.type` (such as `text/csv`); use it, or the file name's extension, to open the file.
- **`GET /banner`** (session API only) — the panel's banner, `404` when no banner provider is set.
- **`GET /metrics/{slug}`** & **`GET /metrics/{slug}/{name}`** — resource strip metrics:
  - Collection: `{ "data": [ { "id": "...", "kind": "metric", "title": "...", "computed_at": "...", "data": { "kind": "value"|"chart"|..., ... } } ] }`.
  - Single item (`/{name}`): `{ "data": { "id": "...", "kind": "metric", ... } }` (or item-level `"error"`).
- **`GET /widgets`** & **`GET /widgets/{id}`** — dashboard widgets:
  - Collection (`GET /widgets`): `{ "data": [ { "id": "...", "kind": "widget"|"metric", "title": "...", "computed_at": "...", "cached": bool, "data": { "kind": "value"|"chart"|"table"|"stats"|"progress"|"key_value", ... } } ] }` (failed items carry `"error"` instead of `"data"`).
  - Single item (`GET /widgets/{id}`): `{ "data": { ... } }`; supports `?range=30d`, `?fresh=1` (bypass cache on single-item requests), `filter[...]=...`, and `?format=csv` (default `json`) for a table whose data has `export_csv` (`text/csv`, audited as `widget.exported`; the last line holds the table's totals when it has some). `GET /pages/{page}/items/{item}` and `GET /resources/{slug}/records/{id}/widgets/{widget}` take `format` too.
  - A page's items (`GET /pages/{page}/items[/{item}]`) carry `tab`, the tab whose board holds them, when they sit in one.
  - Successful `data` payload keys by `data.kind`: `"value"` → `value`, `format` (object), `label`; `"chart"` → `categories`, `series` (`[{ key, label, values }]`), `total`; `"table"` → `columns` (`[{ key, label, cell }]`), `rows` (`[[...]]`); `"stats"` → `stats` (`[{ title, card }]`); `"progress"` → `value`, `target`, `format`, `label`; `"key_value"` → `entries` (`[{ label, value }]`).
- **Errors** — `{ "error": { "code": "...", "message": "...", "trace_id": "..." } }` (`401`, `403`, `404`, `405`, `409`, `422`). A `422` names the field in `error.fields`. A hidden record, resource or field answers `404` (or the same refusal as an unknown one), never a different error.
- **Request size** — a body on the session API, the Bearer API or MCP may hold at most 100,000 JSON values (`backroom::MAX_JSON_VALUES`; object keys don't count, everything else does, once). Past it the API answers `413` with `error.code: "too_large"`, `error.key: "error.json_too_large"` and `error.params.max`, and MCP answers `413` in plain text, as it does for a body over its byte limit. The count runs as the body arrives, so the refusal comes at the first value past the budget, before anything parses it; a Bearer request without a valid token still gets `401` with nothing read. `multipart/form-data` uploads keep their own byte limits.

- **The protocol directory** — backroom's repository has a `protocol/` directory for anyone writing another client, or another server for backroom's clients: the reply schemas, the routes, the conventions and limits, MCP, the kit's declarations, shared test vectors, and its `README.md`. Its `exchanges/*.json` show behaviour beyond shapes, one step at a time: the request a client sends (`{placeholders}` filled from a step's `setup` or from an earlier step's `capture`), the status and headers that come back, and `facts`, each a JSON pointer (`at`) with a check on the value there (`is`, `ids`, `present`, …).

### Related rows

The child list routes `GET /resources/{slug}/records/{id}/tabs/{tab}` and `GET /resources/{slug}/records/{id}/relations/{relation}` accept `page`, `per_page`, `q`, `sort`, `fields`, field conditions such as `filter[status][ne]=closed` and named inputs such as `filter[low_stock]=true`. Conditions narrow the parent's rows within the child's scope. Totals reflect those conditions. Repeated values for an `in` condition survive. The server checks fields against the selected child. A hidden or unfilterable field gets 403, an invalid operator or value gets 422, and `view`, `trashed`, `count` and `cursor` also get 422. Use `filters` on MCP `{slug}_tab` and `{slug}_related`, or repeat `--filter` on the CLI's `tab` and `related` commands. To offer **View all**, use the published `view_all` query when present and replace `{key}` with the URL-encoded parent key. Through and statically filtered tabs have no such link.

## Testing Panels in Rust (Recommended)

`laravel::testing` drives a panel in-process, with no server and no cookies to manage. This file tests the tickets app of the `using-backroom` skill (section 5): what `support` sees, what it is refused, its action and its widget.

```rust
// tests/admin.rs
use laravel::model::create;
use laravel::testing::prelude::*;
use my_app::admin::Ticket;
use my_app::models::User;

/// Your app with a database of its own for each test: a copy of the configured one, built by your
/// migrations, whose changes roll back when the test ends. The configured database is never touched.
fn test_app() -> Application {
    my_app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .refresh_database()
        .create()
}

#[laravel::test(app = test_app)]
async fn support_closes_tickets_and_deletes_none(app: Application) {
    let support = create!(User {
        name: "Sam",
        email: "sam@example.com",
        password: "correct horse battery staple",
        role: "support",
    })
    .await
    .unwrap();
    let ticket = create!(Ticket { subject: "The printer is on fire", open: true }).await.unwrap();
    let tickets = "/admin/api/v2/resources/tickets";

    // The list, with the computed column (`res.json()` is a `serde_json::Value`).
    let list = app.get(tickets).acting_as(&support).await;
    list.assert_ok();
    assert_eq!(list.json()["data"][0]["subject"], "The printer is on fire");
    assert_eq!(list.json()["data"][0]["state"], "Open");

    // What the policy doesn't allow, the server refuses.
    app.delete(format!("{tickets}/records/{}", ticket.id))
        .acting_as(&support)
        .await
        .assert_forbidden();

    // An action takes the records' keys as text.
    app.post(format!("{tickets}/actions/close_tickets"))
        .acting_as(&support)
        .json(json!({ "target_ids": [ticket.id.to_string()] }))
        .await
        .assert_ok();
    let closed = Ticket::find(ticket.id).await.unwrap().unwrap();
    assert!(!closed.open);

    // The dashboard's widgets.
    app.get("/admin/api/v2/widgets").acting_as(&support).await.assert_ok();
}

#[laravel::test(app = test_app)]
async fn a_guest_gets_nothing(app: Application) {
    app.get("/admin/api/v2/resources/tickets").await.assert_unauthorized();
}
```

- It needs no dev-dependencies: `laravel` brings the test macro and `json!`. `my_app` is your library's name, and `configure()` returns its `ApplicationBuilder`.
- An app made with `laravel new` already has such a function: use `#[laravel::test(app = my_app::testing::create)]` and drop `test_app`.
- A test database is named after the configured one, such as `storage/app_1.sqlite` beside `storage/app.sqlite`; `DATABASE_URL` in `.env.testing` picks another.
- `acting_as(&user)` authenticates session routes automatically (including CSRF).
- For Bearer routes (`/api/admin/v2/*`), pass `.token(&raw_token)`.
- To test cache TTLs and time-windowed widgets deterministically, use `app.freeze_time()` (from `laravel::testing`) or, with the `testing` feature enabled, `backroom::testing::travel_to(...)` / `backroom::testing::travel(...)`.

## The schema one actor sees

For a client of the Bearer API, [openapi.json](https://github.com/tevkert/backroom/blob/main/protocol/openapi.json) describes the advertised routes and their request and reply schemas in OpenAPI 3.1. To see the concrete resources, fields and actions available to a synthetic actor, run the command in a configured app with its database. For example, from the repository root with the demo database ready, run

```shell
cargo run -p backroom-demo -- backroom:openapi --panel main --surface api --kind agent --role ops --output ops.json
```

Omit `--output` to print JSON. Supply `--surface api` and an explicit `--kind`. Repeat `--role` and `--claim name=value` as needed. A tenant-bound actor needs its tenant claim. The export describes discovery. The server still checks the current actor, query and row on every call. See [the API guide](#openapi-export) for modes and limits.
