# Writes

What happens between a form, an API call or an agent's edit and the stored row: server-filled values, rules, hooks, the trash, and records that changed since they were read.

## Writes

Every write behaves the same way on every surface. A key the actor doesn't know (a typo, an unreadable field, a field in no write schema it's given) is `422 Unknown field.`, all of them in one answer. A field the actor can see but the write doesn't accept is `403` with `fields` naming each one, and the refusal is in the audit log. No error ever names a field the actor can't read: a hook's or a rule's message about one becomes "The record is invalid.". Write hook and rule messages without quoting hidden values; the kernel removes names, it can't rewrite prose.

The server fills in its own values:

```rust
f.field(Article::status).default(ArticleStatus::Draft);                         // applied when a create omits it
f.field(Article::author_id).default_with(|ctx| ctx.actor.user_key::<i64>());    // Option<i64> column
f.field(Article::last_edited_by).set_on_save(|ctx| Some(ctx.actor.id.clone())); // every create and update
f.field(Article::slug).slug_from(Article::title);                                // when omitted, null, or ""
```

`.set_on_create(..)` fills a column once, on create (`f.field(Order::created_by).set_on_create(|ctx| Some(ctx.actor.id.clone())).hidden()`). `.stamp_actor_on_create()` sets an integer, UUID or string column to the creator's user key (`.stamp_actor_on_save()` on every write, `.default_actor_key()` only when the write omits it). An actor without one (a service, an agent acting for nobody) leaves a nullable column empty and is refused (`403`) on a non-null one. `View::owned("mine", "Assigned to me", Order::assigned_to)` lists each person's own records, and none for an actor with no user key. In `validate`, `write.old(Order::status)` is the stored value (`None` on create) and `write.changed(..)` says whether the write changes it.

**`.default(v)` applies on create** on every surface, even for actors who can't write the field. Nobody writes a `set_on_create` / `set_on_save` field: sending one is a `403`. On a nullable column the value is already an `Option`, so name the key type (`user_key::<i64>()`) and wrap strings (`Some(..)`). Fields the server fills in leave every `required` list, so forms, MCP schemas, and the kernel agree.

Rules cover uniqueness, URLs, and patterns: `rules![unique]`, `rules![unique_within(Product::supplier_id)]`, `rules![url]` / `url_schemes(["https"])`, and `pattern(r"^[A-Z]{3}-\d{4}$", "Three letters, a dash, four digits.")`. `unique` runs inside the write's transaction and ignores the record being updated, counts trashed rows, and skips `null`. **A `422 Already taken.` tells the actor that some record holds the value, possibly one outside its scope**: declaring `unique` is the opt-in, so never put it on a field whose values are secret to scoped actors. Back every `unique` with a database index (the check alone can race); a violation of the rule's index (laravel's `{table}_{column}_unique`, or `.index("name")`) is the same field `422`, any other index stays `409`. Patterns in a portable subset (literals, classes, `\p{L}`, `\p{N}`, `\p{Alphabetic}`, quantifiers, groups) are also checked in the browser.

**Creates and updates run locked.** On a model resource on the default connection, each create or update runs in one transaction.
- **Order of work.** An update first takes the row's write lock: `SELECT … FOR UPDATE`, or, on SQLite, the database's, which the transaction takes as it begins (`BEGIN IMMEDIATE`). Then come the policy, the field checks and the belongs-to lookups. After that the row is read under the lock, the version is checked, and the write, the relation changes and your after-hook run. Last, the row is read once more. That final row decides the answer:
  - A row your hook deleted is `500`, whichever hook deleted it (a relation hook included).
  - A row that left the actor's write scope, or the resource's `base_query`, is `403`, and the write rolls back.
  - A row the actor may no longer read is still saved. The reply is then exactly `{"saved": true, "id": null, "data": null}`. Over MCP, only these resources' create and update tools publish that second shape.
- **Isolation.** On MySQL and MariaDB the write's transaction runs at `READ COMMITTED`, so the policies checked again after the write (the relation targets') see grants revoked since the first check. PostgreSQL's default already is; SQLite serializes writers.
- **Retries.** A busy or deadlocked attempt runs again from the lock, up to 3 times, with everything recomputed.
- **Kernel writes from hooks are refused.** A kernel write from a hook of another kernel write fails with `500`; write through laravel directly there.
- **Writes inside your own transaction.** Inside your own transaction (a seeder's, for example), a kernel write is **one attempt**. A `Busy`, a deadlock or a relation race is the answer, because retrying inside your open transaction can't succeed. Its `after_commit` work waits for your transaction to commit. Your transaction's isolation level applies.
- **Contract.** Hooks and triggers may change the row only in the write itself, the relation changes and the after-hook. Nothing after the final read writes it.
- **Inline child rows.** A write that carries an inline field writes each child row through the child's own write, one by one, after the parent's lock and in the same transaction. Don't write the parent from a child's hooks: that takes the locks in the other order, and the database settles it with a retry. A parent value derived from its rows (a total) stays exact only while the rows are written through the parent: refuse the child's own writes where `ctx.inline_parent()` isn't the parent (see [Inline child rows](forms.md#inline-child-rows)). Since rows are written one at a time, a `unique` rule on a child column can't swap two rows' values in one write, and the position column must not have a database unique index.

**Creates take an idempotency key.** `POST /resources/{slug}` takes an `Idempotency-Key` header, MCP `{slug}_create` an `idempotency_key` argument, `backroom create` `--idempotency-key`, and the kernel `acting.create::<M>()…idempotency_key(key)` or `acting.resource(slug).create_keyed(data, key)`. A key is 1–128 visible ASCII characters, sent once. The first request creates the record and claims the key in the same transaction. A retry with the same key and the same body writes nothing, runs no hook and charges no guardrail budget: it answers `201` with `Backroom-Replayed: true` and the record as the caller may read it now, or `{"saved": true, "id": null, "data": null}` once the record is deleted, in the trash, out of scope or unreadable (`Written::is_replayed()` in Rust). A retry that arrives while the first request is still writing waits for it, then answers the same way. The same key with another body, or from another tenant, is `409 conflict`; a key sent twice, not visible ASCII, empty or longer than 128 characters is `422`, before anything is written. The caller is checked before the key is looked up, so a retry after losing the create permission is refused, not replayed. Keys stay in the key ledger until `backroom:prune` removes them (90 days by default). Only a resource whose store writes in a transaction on the default connection (every model resource there) takes a key: `/schema` marks it with `"create_idempotency": true`, and a key sent to any other is `422`. On MCP, a model with its own `idempotency_key` field keeps it as data and its create tool takes no key. A dry run ignores the key, and the CLI refuses `--idempotency-key` with `--file` (each run uploads the file again; upload it with `backroom upload` and send the token instead). The SPA's create forms send a key and reuse it when the same values go out again after a reply that never came.

## Where logic goes

```rust
#[backroom::resource]
impl ModelResource for Order {
    /// Refunded orders are final.
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        let before = write.before().and_then(|row| row.get(Order::status));
        if before == Some(OrderStatus::Refunded) && write.changed(Order::status) {
            return Err(Invalid::field(Order::status, "Refunded orders can't change status.").into());
        }
        Ok(())
    }

    async fn after_update(ctx: &AdminContext, before: &Self, after: &Self) -> backroom::Result<()> {
        if before.status != after.status {
            laravel::db::after_commit(move || async move { /* mail, webhooks, jobs */ Ok(()) }).await?;
        }
        Ok(())
    }
}
```

`before_save` derives columns from the rest of the row inside the write:

```rust
async fn before_save(ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
    if let (Some(quantity), Some(price)) = (save.get(Invoice::quantity), save.get(Invoice::unit_cents)) {
        save.set(Invoice::total_cents, i64::from(quantity) * price);
    }
    if save.changed(Invoice::status) && save.get(Invoice::status) == Some(InvoiceStatus::Sent) {
        save.set(Invoice::sent_by, Some(ctx.actor.id.clone()));
    }
    Ok(())
}
```

It runs on every create and update the kernel makes (REST, MCP, CLI, `Toolset`, `Acting`), after the actor is authorized and its fields are checked, the server values are filled in and hidden fields are cleared, and before the required check, the rules (`unique` included), `validate` and the one store write, so the audit row and `after_update` see the derived values. It runs in dry runs too, inside a transaction that always rolls back, so a preview shows what the write would store (`Save::dry_run()` says which); a retried attempt runs it again from the newer row. Keep it repeatable and free of outside effects (those go in `laravel::db::after_commit`). Its values are trusted: it may set read-only and role-restricted columns, but setting the key, the tenant or soft-delete column, a column a server value stamps, a computed, relation or file field, a field another field's condition reads, a conditional field while it is hidden, or a name that isn't a field is a `500` naming the column. A belongs-to key with a `relatable_scope` or `scoped_by` that it sets gets the same eligibility answer as a submitted one. Its `Err` answers as `validate`'s. A relation-only `PATCH` doesn't run it, and neither do an action's own model writes. A column the hook always fills and the actor can't write still needs a `.default(..)` (the hook replaces it) when it is required, or creates are refused up front. Hand-written `Resource`s implement `before_save` with `SaveRows` (and `has_before_save`).

Laravel `Hooks` hold invariants for every writer; `set_on_*` and `default_with` stamp values that need the actor; `before_save` derives columns from the row; `validate` refuses with field messages; `after_create` / `after_update` / `after_delete` hold admin-side effects that need the actor. They run inside the write's transaction on every surface, so their error rolls back the write and its audit row (for stores with a database connection; a hand-written store without one keeps its write). Work registered with `laravel::db::after_commit` runs after the commit and must log and return `Ok`: if it fails, the change is already saved and the caller gets `500 after_commit_failed` ("Don't retry the change"). Actions don't run these hooks. Hand-written `Resource`s get JSON versions, `before_save`, `validate` and `after_write`.

## Trash

A model with a nullable `deleted_at` timestamp (`table.soft_deletes()`) keeps deleted records in trash: delete moves the record there, `@restore` brings it back, and `@force_delete` deletes it for good (or `o.soft_deletes(Order::archived_at)` / `o.hard_deletes()`). Grant them with `Ops::RESTORE` and `Ops::FORCE_DELETE` (`Ops::ALL` includes them; `Ops::WRITE` doesn't). An actor sees trash only under its reading operation's scope ∩ its restore or permanent-delete scope, and a `standard` agent's person confirms a permanent delete. The SPA has a Deleted view, a trashed record page, and Undo; the API takes `trashed=with|only` (a list read with it carries `trashed: [ids]`, the rows in trash, and `row_actions: {id: [..]}`, the built-ins the caller may run on each of them, and a trashed record's `GET` carries `trashed: true`, so callers who can't read `deleted_at` still tell them apart); MCP has `{resource}_restore` and `{resource}_force_delete`; the CLI has `backroom restore` and `backroom delete --force`. **laravel-rust has no global scope, so `Order::query()` in your own code still returns trashed rows**: filter `deleted_at` yourself. **A soft-deleting model must be on the default connection with no `connection` declared**: restore and permanent delete commit with backroom's approvals and audit rows in one transaction, so boot refuses one on an explicitly named connection, even a name that points at the default (or opt out with `o.hard_deletes()`). A soft `DELETE` answers a `Backroom-Trashed-At` header when the caller may restore that record. The header is an opaque marker of that one deletion, and `@restore` with `if_trashed_at` set to it undoes that deletion only. Once the record is restored and trashed again, it answers `409`, even within the same clock tick or when the record was trashed outside backroom.

`o.duplicate().except((Product::stock,))` adds "Duplicate" to the record menu: a create form prefilled with a copy (keys, timestamps, secrets, unique fields, and generated slugs left out). Nothing is saved until you create it.

## Stale reads and partial runs

Every read returns the record's `version`. Send it back to make a write fail with `409 record_changed` if someone saved in between: `If-Match` on the API, `expected_version` on MCP tools, `--if-version` on the CLI. The SPA always does.

An agent decides from what it read, and the records can change before its call lands. `expected_versions` (`{ "17": "<version>" }`, the `version` that `get` returns and that lists return to agents and to people who ask with `versions=1`) makes the action check each named target under its row lock: one that changed since refuses the whole request with `409 stale_context`, naming the keys in `error.stale`, and the agent reads them again and decides anew. `#[backroom::action(freshness = required)]` makes agents and services send a version for every target (`422` on `expected_versions` otherwise; people may still send none). The MCP action tools take `expected_versions`, the CLI `run --expect-version ID=VERSION` (with `list --versions`), and Rust `ActionRequest::expecting(id, version)`. An approval checks the versions when it is asked, and its frozen hashes when it is approved.

By default a request runs on all of its targets or none: one that is out of scope, refused by `can_run` or stale fails the whole request. `on_refusal = skip_and_report` runs on the targets that pass and reports the rest in `outcomes.rejected` (`{ id, reason_code, reason }`, with `out_of_scope`, `refused`, `changed` or `stale_context`), on a direct run, a dry run (`targets.rejected`), an approval (frozen at the request, checked again per target when approved) and a queued run (seeded with the request's skips, checked again when it starts). A request where nothing can run answers `403 nothing_runnable` with every reason. The SPA's toast says how many were skipped and the result lists why; the CLI prints "8 done, 2 skipped: #17 Already shipped." and exits 4. Boot refuses it on a standalone or single-record action, and on one that reveals a secret.
