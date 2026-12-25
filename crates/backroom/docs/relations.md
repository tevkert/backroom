# Relations

Belongs-to and many-to-many fields, related tabs, and the tabs that reach through another table. [Lists](lists.md) covers filtering by a relation and which rows a picker offers; [Forms](forms.md) covers child rows edited with their parent.

## Relations

Fields can read through relations. Every related value, count, sort, search and filter runs inside the viewer's scope on the related resource, so nobody sees a related row they couldn't list:

```rust
// src/admin/orders.rs: a column of the related record, through one or two belongs-to columns
f.via("product_name", Order::product_id, Product::name).sortable(true).searchable(true);
f.via("supplier_name", (Order::product_id, Product::supplier_id), Supplier::name);
```

```rust
// src/admin/suppliers.rs: how many related rows the viewer can see, and a sum over them
f.count("products", Product::supplier_id).show_on_index();
f.sum("units_in_stock", Product::supplier_id, Product::stock);
```

```rust
// src/admin/articles.rs: many-to-many, by the method `#[model]` generates for `#[belongs_to_many] tags`
f.many(Article::tags).max_items(20);
f.many(Article::related_articles).label("See also").read_only();
```

```rust
// src/admin/products.rs: the writable side of a pivot with data, as a tab with its join-row columns
f.many(Product::categories).as_tab().pivot((Placement::position, Placement::created_at)).write_roles(["admin", "ops"]);
```

```rust
// src/admin/categories.rs: the other side, read-only, and a count narrowed by a clause
f.many(Category::products).as_tab().read_only();
f.count("on_sale", Category::products).filter(field(Product::active).eq(true));
```

- **A belongs-to sorts and searches by its target's title.** `f.field(Order::product_id).sortable(true).searchable(true)` orders the list by the product's name and matches `q` against it (not against the key), through the same per-viewer plan as `f.via`: a viewer who can't list products, read their title or read the key can't sort by it (the answer is the unsortable field's `403`), and products outside the viewer's scope sort as `NULL`. Only a declared `.sortable(true)` / `.searchable(true)` does this; a belongs-to key isn't sortable by inference. `default_sort(Order::product_id, ..)` and exports keep ordering by the key, and global search skips the field. Without a readable plain text title on the target (none, computed, JSON, redacted or write-only, another connection, or a store that isn't a `ModelStore`) the field keeps sorting and searching by its key; `backroom:inspect` prints which one (`by: title` / `by: key`).
- **Dotted columns.** `f.via` is read-only and takes its kind and display hints from the target field. It's `null` for a null key or a related record the viewer can't see, and it sorts and searches only inside the viewer's target set. Boot checks that each column belongs to the model the previous one points at.
- **Counts and sums are per viewer.** `f.count` and `f.sum` count the rows behind a child's belongs-to column or a many relation, but only those the viewer can list now, and never trashed ones: an `ops` person who lists only products on sale sees a smaller count than an admin on the same supplier. Don't read them as totals. A sum over no rows is `0`, both sort, and an export refuses a sort by any relation field (`422`).
- **Many fields.** A record's value lists the related keys the viewer can see (up to `.max_items(n)`, default 50; past that the field is in `truncated`) with their titles in `labels`, and `relations.<field>` says what the viewer may do (`selected`, `can_edit`, `can_attach`, `can_detach`, `approval`). `.as_tab()` shows the related records as a tab instead. `GET /resources/{slug}/records/{id}/relations/{field}` pages them as the related resource lists them (`page`, `per_page`, `q`, `sort`, `fields`), with each row's `pivot` columns and `row_actions`; MCP has `{resource}_related` and the CLI `backroom related articles 1 tags`. Relation fields need a `ModelStore` on both sides.
- **Writes.** A writable many field takes a delta in update bodies on every surface, `{"tags": {"add": [3, 7], "remove": [1]}}`, and an add-only one in create bodies, `{"tags": {"add": [3, 7]}}` (a new record has nothing to remove: `remove` there is `422`). Each list takes at most 100 keys; the built-ins take 1–100. A `PATCH` that carries only deltas writes no column, so it runs no `set_on_save` or `after_update` and writes no `resource.updated` row; `validate` still runs, on the stored record. One-off links go through the `@attach.<field>` and `@detach.<field>` actions: `POST /resources/articles/actions/@attach.tags` with `{"target_ids": ["1"], "input": {"ids": [3, 7]}}`, MCP `{resource}_attach` / `{resource}_detach`, or `backroom attach articles 1 tags 3 7` (`--dry-run`, `--idempotency-key`). They answer `{ attached, detached, unchanged }`, with only the keys the caller can see. A key the writer can't list and open (hidden, trashed, or missing) is one `422 Some of these items aren't available.` whatever the reason. Only one side of a pivot is writable (mark the other `.read_only()`), it lives on the default connection, and it needs a unique index on the pivot's two key columns: boot checks it, and writes answer `503 unavailable` until it exists. A write that races another is retried once and then answers `409 record_changed`.
- **Filters.** A many field filters with `has` and `has_none` (`filter[tags][has]=3,7`, MCP `filters`, `--filter "tags[has]=3,7"`, and the SPA's filter bar). Named filters and views take relation predicates: `Clause::has(Article::tags, field(Tag::featured).eq(true))` and `Clause::doesnt_have(..)`, or `Clause::related(Order::product_id, ..)` and `Clause::not_related(..)` for a belongs-to column. Related rows the viewer can't see count as absent. `Filter::toggle`, `View::filter` and `Filter::new` ([Lists](lists.md#relation-filters-options-tabs-and-eligibility)) take them; a policy scope, `base_query`, a default filter, a metric, or a count's `.filter(..)` with one is a boot error.
- **Latest panels.** `o.related(Order::product_id).latest(Order::placed_on).label("Latest order")` publishes the child's newest row as a list query: `/schema`'s `related[]` gets `{ "kind": "latest", "query_template": "filter[product_id][eq]={key}&sort=-placed_on&per_page=1" }` for viewers who may sort by that column, and API, MCP and CLI clients run it. The SPA shows it as a one-row card on the record's Details.
- **Approvals.** On a pivot whose join row holds data (any column besides the two keys, timestamps and `id`), a detach by an agent in `standard` mode waits for the person it acts for; attaches don't. `.approval(ApprovalRule::by(["admin"]).ttl(Duration::from_secs(3600)).bots_only())` makes every attach and detach wait for an approver instead (only bots' with `bots_only`; the TTL defaults to 24 hours, and boot refuses a rule with no roles or a TTL outside 1 second to 7 days). A delta that would wait is `422` ("Changes to Tags need approval. Request them with attach / detach."); `@attach` and `@detach` answer `202` with the receipt. The request freezes only the keys that would change, and an approver who can't see all of them can't decide it. Once approved it runs as the requester, under the locks: `403 This request can no longer run.` when the requester lost access, `409` (stale) when the links changed. **The approve reply shows the approver the status only**: no `diff_preview.relations` (and, as for every approval, no result). `GET /approvals/{id}` and the lists keep the preview, projected for each viewer (a `.redact()` field shows `"redacted": true` and no keys).
- **Hooks and audit.** `async fn after_attach(ctx: &AdminContext, parent: &Self, relation: &str, keys: &[Value])` and `after_detach` run inside the write's transaction with the keys actually attached or detached, after a field delta or a built-in. A retried write runs them again, so they do transactional work only; mail and webhooks go in `laravel::db::after_commit`. Each change writes a `relation.attached` or `relation.detached` audit row, and each reader sees only the keys it can see now, or "Changed related items you can't see".

**On SQLite a relation write takes the writer lock with a no-op `UPDATE` of the parent row (its key set to itself) before it reads, so an `AFTER UPDATE` trigger on the parent's table fires on every attach and detach, field deltas included.** Make such a trigger check that a column changed (`WHEN OLD.status IS NOT NEW.status`), or keep it off tables with writable relations. PostgreSQL and MySQL lock the parent row with `SELECT … FOR UPDATE` instead. On every database the lock comes first: the writer's access is checked again once it holds the lock, and the parent is read under that answer.

## Through tabs

A record can list rows two relations away, read-only: a customer's payments through their orders.

```rust
// src/admin/users.rs: a customer's order lines, through their orders.
o.related_through(Order::customer_id, OrderLine::order_id);
// Customer → Payments via Orders, with columns and a filter on the payments.
o.related_through(Order::customer_id, Payment::order_id)
    .columns((Payment::amount, Payment::status))
    .filter(field(Payment::status).eq("paid"));
```

- **The relations.** The first column is the intermediate's belongs-to to this resource, the second the target's belongs-to to the intermediate; both models need resources on the panel, and boot says which part is missing. `.name`, `.label`, `.columns` and `.filter` work as on `o.related`; `.latest` doesn't. `f.related_through(..)` places the tab among the form's tabs.
- **One query a page.** The tab reads `GET /resources/{slug}/records/{id}/tabs/{tab}` (MCP `{slug}_tab`, `backroom tab`) as one statement with an `EXISTS` over the intermediate. The viewer's scopes on all three resources apply, a trashed intermediate hides its rows, and on a tenant-bound target only rows of the parent's tenant show.
- **Who sees it.** The viewer must read both foreign keys and the intermediate's key; otherwise the tab is absent (and its route `403`), never empty. The SPA shows "via Orders" under the title, keeps the intermediate's column, and offers no New or View all: nothing writes through the tab.
