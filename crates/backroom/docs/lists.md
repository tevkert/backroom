# Lists

What a list shows, how it is searched, filtered, sorted and counted, how people reorder it, and what it needs from the database on a large table.

## What a list shows and how it is searched

A list takes its options in the resource file: `o.default_sort(Article::published_at, Direction::Desc)`, `o.per_page([25, 50, 100])`, `o.group("Content")`, `o.navigation(false)`, `o.subtitle(Article::status)` (shown under titles in ⌘K search), and `o.global_search(false)` (`/schema` publishes it as `global_search`). Display hints change only how values look: `.email()`, `.url()`, `.currency("EUR")`, `.currency_minor_units("EUR")`, `.badge([(Status::Published, Tone::Positive)])`, `.code()`.

In the SPA, lists keep their search, filters, sort, and page in the URL; "+ Filter" adds typed filter chips; ⌘K searches every resource you can list. Agents get the same search as an MCP `search` tool, and each `{resource}_list` tool takes typed `filters` for exactly the fields the token may filter by.

Lists fit real tables, from 30 rows to 100 million:

```rust
fn options(o: &mut Options<Self>) {
    o.search((Order::id, Order::number, Order::customer_email)); // `42` finds order 42 exactly
    o.default_filters(field(Order::gift).eq(false));             // the panel's home link, never applied by the API
    o.badge(Tone::Neutral);                                      // a sidebar count, in the viewer's scope
    o.quick_filters(("big", Order::status, Order::placed_on));   // one click away, beside the search
}

fn fields(f: &mut Fields<Self>) {
    f.list((Order::number, Order::status, "customer_domain", Order::placed_on)); // the list's columns, exactly
    f.field(Order::number).search_mode(SearchMode::Prefix);                      // LIKE 'A-10%': index-friendly
    f.field(Order::customer_email).optional_on_index();                          // in the Columns menu, off
    f.field(Order::status).labels([(OrderStatus::Shipped, "On its way")]);       // over #[schemars(title)]
    f.computed("customer_domain", (Order::customer_email,), |(email,): (String,)| {
        email.rsplit_once('@').map(|(_, domain)| domain.to_owned()).unwrap_or_default()
    })
    .sort_by((Order::customer_email,));
}

fn base_query() -> Option<Clause<Self>> {
    Some(field(Order::archived_at).is_null()) // every read, write, and action target starts here
}

fn filters() -> Filters<Self> {
    filters![
        Filter::toggle("big", || field(Order::quantity).ge(10)).label("Big orders").agent(),
        Filter::new("customer", |email: String| field(Order::customer_email).eq(email)),
    ]
}

fn views() -> Views<Self> {
    views![View::new("unpaid", "Unpaid").filter(field(Order::status).eq(OrderStatus::Pending)).badge(Tone::Warning).default().agent()]
}
```

- **Columns.** Six conventional columns are inferred after your patches (`show_on_index()` adds one, leftovers become optional); `f.list(..)` names them exactly. The SPA's Columns menu remembers each viewer's choice. `fields=` (API, MCP `fields`, CLI `--fields`) trims any list, record, or export; versions and record actions are computed from the full row either way.
- **Computed fields** are derived per request from columns the store already read, gated by every column they read (one `.human_only()` column among them closes it to agents), and never stored, versioned, or audited.
- **Search and sort.** Each field kind gets one typed predicate: text contains (or `Prefix` / `Exact`), numbers, UUIDs, and keys exact, enums by value or label. A sort is usable only when the actor reads every column it reads (`sort_by`, `sort_by_path(Product::specs, "color")`), and every sort ends with the key so pages never repeat or skip rows.
- **Totals.** Lists ask for rows first and count separately (`GET /resources/{slug}/count`), up to `Totals::UpTo(100_000)` by default: "1–25 of 100,000+". `o.large_table()` sets up a huge table in one call (totals to 10,000, key sorts only, no inferred search or filters, out of global search). Responses carry `has_more`.
- **Cursors.** A list sorted by its key or a plain column also answers `next_cursor` while more rows follow: send it back as `cursor` instead of `page` (MCP `{slug}_list`'s `cursor` argument, the CLI's `--cursor`) and the next page starts where this one ended, through ties and `NULL`s, without reading the rows before it; `page` counts on (2, 3, …). A reply with `has_more: true` and no `next_cursor` (its last row's sort value too long to seal, say) continues by offset: ask for `page` + 1. A cursor is sealed with `APP_KEY` and bound to the list it came from: the same actor, resource, sort, filters, search, view and page size. Anything else, a rotated key, or `cursor` beside `page`, is `422` on `cursor`; start again from page 1. It carries no permission: every page checks the reader again. Without `APP_KEY` there are no cursors. `/schema` marks a `large_table()` that has them with `paging: "cursor"`, and the panel pages those lists by cursor.
- **Named filters and views** are `filter[name]=value` and `view=name` on every surface (MCP `filters` and `view`), with the same availability rules as fields; opaque clauses (`Clause::sql((Product::specs,), ..)`) declare the columns they read and default to admins. Views are tabs with counts under the list's filters and search (`GET /resources/{slug}/views?q=..&filter[..]=..`); a view's `.badge(..)` is the sidebar badge (`GET /badges`). Relation pickers are an MCP `{slug}_options` tool.
- **View columns.** Use `View::new("restock", "Needs restock").list_columns((Product::name, Product::sku, Product::stock))` to choose a view's initial columns and order. The builder accepts the same columns and computed names as `f.list`. The manifest keeps only readable columns. The Columns menu saves a separate choice for each view with its own columns, and Reset clears only that choice. Other views share the resource's choice. Add `show(row, bulk, view("restock", "shortage"))` to offer a row or bulk action only in the named views. Each name must exist on the resource. The manifest includes only views available to this viewer and omits the action if none remain. Record pages have no active view. Placement controls discovery only. Use `roles` and `can_run` to restrict execution.
- **Quick filters.** Up to three filters sit beside the list's search, published as `quick_filters` in `/schema`. `o.quick_filters(..)` names them in order (fields and named filters; `()` for none; a fourth doesn't compile). Without it the list infers them: up to two toggles, one select with at most eight choices, the status-like enum (the subtitle, else one with a badge, else the first listed with at most twelve values), the date it sorts by (else the first listed date), then a listed belongs-to or switch to fill a slot. Numbers, text, via and many fields stay in the filter menu. A viewer who can't use one doesn't get it, and nothing takes its place. `backroom inspect` lists them, marking inferred ones.
- **Relative dates.** A date, date-time or timestamp field takes `within`: `filter[placed_on][within]=7d` (MCP `{"placed_on": {"within": "7d"}}`) is the last 7 days, today included, on the panel's clock, and stays true in a saved link tomorrow. The tokens are `today`, `yesterday`, `{n}d` (1–730), `mtd`, `qtd`, `ytd` and `last_month`. A notification's list link takes absolute comparisons only.
- **Export.** People stream every row (`backroom export orders --format jsonl -o orders.jsonl`); agents and services get at most `o.agent_export_limit(Some(10_000))` rows or a `422`. Each export writes one audit row with its outcome and row count. `f.export((Order::number, Order::customer_email, Order::total_cents))` picks the default columns and their order when the caller names no `fields=` (a default, not an access rule: each caller gets the ones it reads).

## Relation filters, options, tabs and eligibility

Relations filter, feed pickers and pick their own targets, always inside the viewer's scope on the related resource:

```rust
// src/admin/products.rs
fn filters() -> Filters<Self> {
    // Filters by a related column, one value or several, and by a many relation's names.
    filters![
        Filter::related_eq("ships_from", Product::supplier_id, Supplier::country),
        Filter::related_in("ships_from_any", Product::supplier_id, Supplier::country),
        Filter::has_any("in_category", Product::categories, Category::name), // also has_all, has_none
    ]
}

fn fields(f: &mut Fields<Self>) {
    f.via("supplier_country", Product::supplier_id, Supplier::country).filterable(true);
    f.many(Product::categories).create_inline(); // creating a target beside the picker
}
```

```rust
// src/admin/orders.rs
fn filters() -> Filters<Self> {
    filters![Filter::new("ships_from", |country: String| {
        Clause::related(Order::product_id, Clause::related(Product::supplier_id, field(Supplier::country).eq(country)))
    })]
}

fn fields(f: &mut Fields<Self>) {
    // Choices: computed per request, or fixed labels on an integer.
    f.field(Order::warehouse).options_with(warehouses);       // async fn(&AdminContext) -> Result<Vec<(K, L)>>
    f.field(Order::priority).choices([(0, "Low"), (1, "Normal"), (2, "Urgent")]);
    // Which targets a write may pick, and creating one beside the picker.
    f.field(Order::assigned_to).relatable_scope(field(User::role).is_in(["admin", "ops"]));
    f.field(Order::ship_city_id).scoped_by(Order::ship_country_id, City::country_id);
    f.field(Order::customer_id).create_inline();
}

fn options(o: &mut Options<Self>) {
    // Tabs: a polymorphic child (its key stored as text) and a filtered has-many.
    o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
    o.related(RefundRequest::order_id).name("open-refunds").label("Open refund requests")
        .filter(field(RefundRequest::status).eq(RefundStatus::Pending));
}
```

For warehouses that depend on the priority in the form, replace the warehouse declaration with a dependent provider.

```rust
// Offer warehouses for the draft priority.
fn fields(f: &mut Fields<Self>) {
    async fn hubs(_: &AdminContext, draft: &DraftValues) -> backroom::Result<Vec<(String, &'static str)>> {
        let mut choices = vec![("central".to_owned(), "Central")];
        if draft.get(Order::priority) == Some(2) {
            choices.push(("express".to_owned(), "Express"));
        }
        Ok(choices)
    }
    f.field(Order::warehouse).options_depends_on((Order::priority,), hubs);
}
```

A provider returns at most 200 distinct typed choices. A column managed by `transitions` cannot offer dependent choices or control another field’s choices. Transition actions change the column directly and bypass those checks. A change to priority can invalidate the saved warehouse even when the user leaves that field alone. Saving rechecks the pair. Pick a replacement or explicitly clear a writable nullable field. In a page section the value is shown read-only, with a separate clear button where allowed. Choose a replacement on the record form.

Use `f.derived(name, columns, callback)` for a text estimate. In [Order Operations](https://github.com/tevkert/backroom/blob/main/examples/order-ops/src/admin/orders.rs), the estimate adds every proposed line to the base product at the price on the order date. Only the server calculates the saved total. Both callbacks see just the declared draft inputs. Expect partial values and return `Ok(None)` for an unavailable estimate. Use only scoped reads, check access to any additional data such as prices, avoid locks and side effects, and keep secrets out of errors.

The resource's `evaluation.create` and `evaluation.update` plans name the triggers. POST `{"data":{"priority":2}}` to `/resources/orders/evaluate` or `/resources/orders/records/{id}/evaluate` (MCP `orders_evaluate` with optional `id`). Send only changed writable triggers, including explicit clears. Evaluation returns choices, displays, literal conditions and the panel day. It neither saves nor previews a write. Edit requires both Get and Update on the record. A scoped Create policy has no draft plan, except for the panel's own tenant stamp.

A board filter's choices come from a provider the same way:

```rust
BoardFilter::select("supplier", "Supplier").options_with(supplier_choices).multiple()
```

- **Filters.** `related_eq` and `related_in` take the target column's kind; `has_any` needs one match, `has_all` one match per value, `has_none` none (duplicates count once; at most 10 values). A `Filter::new` may build relation predicates as long as its input changes only operands, never the clause's shape (`403` otherwise). A filterable via field filters with equality only.
- **Options.** A provider runs per request, for the actor, and its values are the only ones a write may send (`422` otherwise); `GET /resources/{slug}/options?field=warehouse`, the filter routes `/resources/{slug}/filters/{name}/options` and `/filters/{name}/options` (and a page's), MCP `{slug}_options` and `backroom options --filter` read them. A refused request is answered before any provider runs: `403` when the actor can't write the field, `404` when they can't use the filter. At most 200 options, no duplicates.
- **Filtering related rows.** The child list routes `GET /resources/{slug}/records/{id}/tabs/{tab}` and `GET /resources/{slug}/records/{id}/relations/{relation}` accept `page`, `per_page`, `q`, `sort`, `fields`, field conditions such as `filter[status][ne]=closed` and named inputs such as `filter[low_stock]=true`. Conditions narrow the parent's rows within the child's scope. Totals reflect those conditions. Repeated values for an `in` condition survive. The server checks fields against the selected child. A hidden or unfilterable field gets 403, an invalid operator or value gets 422, and `view`, `trashed`, `count` and `cursor` also get 422. Use `filters` on MCP `{slug}_tab` and `{slug}_related`, or repeat `--filter` on the CLI's `tab` and `related` commands. To offer **View all**, use the published `view_all` query when present and replace `{key}` with the URL-encoded parent key. Through and statically filtered tabs have no such link.
- **Tabs.** Every related list has a `tab` id; morph and filtered tabs read `GET /resources/{slug}/records/{id}/tabs/{tab}` (MCP `{slug}_tab`, `backroom tab orders <id> notes`), which binds the parent's key as the child column's type (text for a morph id).
- **Eligibility.** `relatable_scope` narrows a belongs-to or many field's targets; `scoped_by(parent, child)` keeps a belongs-to target under its parent (key types must match, which the compiler checks; not on many fields). Pickers ask `options?field&purpose=create|set` (with `id` on edit and `with[parent]`), and every write checks the same set, a retained key included when its parent moves ("No longer fits Country; choose another."), and again after hooks. An approved `@attach` checks the scope when it applies.
- **Inline create, peek and preload (SPA).** `create_inline` puts "New {target}" beside the picker for actors who can create the target; the new record is chosen only if the field's own write check accepts it (`options?…&key=`), else it stays created with a notice. A belongs-to link has a peek button that opens the target's detail in a sheet. Links preload their route on hover intent (65 ms) or focus, never under `Save-Data`; a hover's failure changes nothing until a click adopts it.

## Reordering lists

A list can keep a hand-picked order: people drag rows by a handle, and agents and the CLI move one row after or before another.

```rust
// src/admin/categories.rs: the categories' own order, 1,024 apart.
fn options(o: &mut Options<Self>) {
    o.reorderable(Category::position).default_sort(Category::position, Direction::Asc);
}
```

A book's chapters, each book with its own order:

```rust
o.reorderable(Chapter::position).within(Chapter::book_id);
```

- **The column.** A non-null `i32` or `i64` field the kernel alone fills: stored, writable on update, sortable, with no default, server value, custom sort, condition or `unique` rule (boot says what's wrong, under `reorder`). Seed positions with gaps (`1024, 2048, …`) and add `o.default_sort(position, Asc)`. Don't put a database unique index on it: a move writes rows one at a time.
- **Partitions.** `.within(column)` orders rows separately per value (it is unrelated to the `within` filter operator and to `unique_within`). On a tenant-bound resource the tenant is always part of the partition, so an exempt actor still moves a row only among its own tenant's rows. A partition holds at most 1,000 rows (`422 reorder.too_large`).
- **The move.** `PATCH /resources/{slug}/reorder` with `{ "id": 7, "after": 3 }` or `{ "id": 7, "before": 3 }`; `"after": null` is the top and `"before": null` the bottom. MCP has `{slug}_reorder`, the CLI `backroom reorder categories 7 (--after 3 | --before 3 | --top | --bottom)`, and Rust `acting.reorder("categories", 7).after(3).send().await` (`.if_version(v)` guards the moved row). The reply is `{ id, version, position, moved, renumbered }`. Moving needs update and list rights on the resource and read and write access to the column (`403 refusal.reorder` otherwise); a neighbour that isn't in the row's partition, or that the actor can't see, is a `422` on `after` / `before` that never says which.
- **Positions.** A move into a gap writes one row. When there is no gap, the kernel respaces the smallest window of rows around the target that the actor may change; when no window fits it answers `409 reorder.no_room`. Every row written goes through the ordinary update (policy, gates, `before_save`, rules, `validate`, hooks) and gets its own `resource.reordered` audit row; a renumbered row that refuses ends the move with `409 reorder.blocked`. A create that leaves the column out is appended after the last row the actor can list (`422 reorder.full` when the column's range is used up). Two concurrent creates may share a position: the key breaks the tie, and the next move respaces.
- **Versions.** The position is part of the record's version, so `If-Match` (or `expected_version`) on a move guards the moved row, and an open form on a respaced row answers `409 record_changed` on save. A move to where the row already is writes nothing and answers `moved: false` with the row's current version (`null` when the actor can't open the row).
- **Changing partition.** An update that changes the `within` column keeps the row's position, so it lands in the new partition wherever that number falls (next to, or tied with, a row there); move it afterwards to place it. Appending on a partition change is planned.
- **Inline children.** An inline list (`f.inline_related`) of rows reorderable within that parent's key orders them by the position: `.order_by(position)`, so the form's order is theirs (boot refuses it otherwise, under `inline`).
- **What other viewers see.** Respacing renumbers the visible rows around hidden ones, so someone who sees both may find a hidden row on the other side of a respaced one; an append lands after the actor's own last visible row, which can be above rows only others see. Neither tells the actor anything about the rows they can't see.
- **In the SPA.** The handle shows when the list is sorted by the column, ascending, and every row on the page (or in each group) is in one partition; otherwise a hint says to filter or group by the partition. Drag it, press Alt with the up or down arrow, or click it for Move up / down / to top / to bottom. The new order shows at once and the list refetches.

## Large tables

On a million rows, a list's first page and its count stay fast when the database can read them from an index. What each list setting needs:

- **The default sort** reads an index on the sort column then the key: `.default_sort(Order::placed_on, Direction::Desc)` needs `(placed_on, id)`.
- **A view or filter** reads an index that starts with its column and keeps the sort: a `status` view sorted by `placed_on` needs `(status, placed_on, id)`. A filter on its own needs an index on its column.
- **Date-ranged metrics and dashboard widgets** read the range column's index; on MySQL, an aggregate over a wide range reads every row in it, so cache those widgets (`cache_for`) or add a covering index.
- **Explore** on a `large_table()` needs declared `dimensions(..)`, each an indexed column (turn its filter back on with `.filterable()`), and a range unless `.all_time()` is declared.
- **Totals** count up to 100,000 by default (`Totals::UpTo`), then show `100,000+`; `large_table()` counts up to 10,000 and turns inferred search off. Search scans (`LIKE '%…%'`), and a deep page by number reads every row before it (a [cursor](#what-a-list-shows-and-how-it-is-searched) doesn't).

A scoped list (an `owner` or `tenant` rule) wants an index on its scope column followed by the list's sort: a customer's orders sorted by `placed_on` need `(customer_email, placed_on, id)`.

backroom's own lists (audit, runs, approvals) come with their indexes, and the audit log counts up to 100,000 too. The demo's orders show the pattern (`examples/demo-app/database/migrations/2026_12_16_000001_add_list_indexes_to_orders.rs`). To measure your own: `cargo run -- demo:seed-large` adds a million orders and a million audit rows to the seeded demo, and `DEMO_LATENCY=false cargo run --release -- demo:bench --explain` times the default requests, and a customer's and a writer's scoped lists, and prints each list's plan, so you can see which index each list uses and how long it takes.
