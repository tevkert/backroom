# Resources & Fields

Customize any `#[derive(Admin)]` model by implementing `ModelResource` with `#[backroom::resource]`. Every trait method is optional; fields you do not mention keep their inferred settings.

```rust
use backroom::prelude::*;
use crate::models::{Order, OrderStatus};

#[backroom::resource]
impl ModelResource for Order {
    fn options(o: &mut Options<Self>) {
        o.icon("shopping-bag")
            .title(Order::number)
            .subtitle(Order::status)
            .search((Order::id, Order::number))
            .default_sort(Order::created_at, Direction::Desc)
            .per_page([25, 50, 100]);
    }

    fn fields(f: &mut Fields<Self>) {
        f.list((Order::number, Order::customer_id, Order::total_cents, Order::status));
        f.field(Order::number)
            .code()
            .sortable(true)
            .rules(rules![unique, max_length(32)]);
        f.field(Order::total_cents)
            .label("Total (USD)")
            .currency_minor_units("USD")
            .sortable(true)
            .rules(rules![min(0)]);
        f.field(Order::status)
            .sortable(true)
            .filterable(true)
            .badge([
                (OrderStatus::Pending, Tone::Warning),
                (OrderStatus::Paid, Tone::Positive),
                (OrderStatus::Refunded, Tone::Critical),
            ]);
    }
}
```

## What a resource file sets

To customize a model, add `src/admin/<model>.rs`. Every method is optional; fields you don't mention keep their inferred settings. Add `fn policy()` for roles and row scopes ([Authorization](authorization.md)) and `fn actions()` for row, bulk, and approval-gated actions ([Actions](actions.md)).

A policy most resources share goes on the panel once: `BackroomPanel::default_policy(Policy::admins().allow(["viewer"], Ops::READ))` applies to every model resource that doesn't write `fn policy()` (and to `#[derive(Admin)]` models without a resource file). A resource that writes one keeps it, even `Policy::admins()`, so a sensitive resource stays admin-only; `Policy::deny_all()` shuts one for everybody.

Columns are typed (`Article::title`), so a typo or another model's column doesn't compile. Field patches cover labels, help, placeholders, visibility per page (`hide_on_index`, `hide_on_detail`, `hide_on_create`, `hide_on_update`; hiding a field on a form also makes it unwritable there), `read_only`, `required`, `default`, sorting, filtering, search, role-restricted reads and writes, agent access, audit redaction, validation rules (`rules`, `create_rules`, `update_rules`), and panels. Rules are enforced by the kernel on every surface and published in each surface's JSON Schema. A `Decimal` field is a JSON string, so its `min` / `max` are published as exact decimal strings in `x-admin.minimum` / `x-admin.maximum` and in its description, and only a `Decimal` field's strings compare as numbers.

## Resource Options (`fn options(o: &mut Options<Self>)`)

- `.slug("orders")`, `.label("Order")`, `.plural_label("Orders")`
- `.icon("box")`, `.group("Operations")` (two group names that differ only in case or punctuation, such as "Shop" and "shop!", fail boot), `.navigation(false)` (hides a lookup/relation-target resource such as `User` from the sidebar while keeping its relation pickers, filters, and labels working)
- `.nav_order(-10)` — the resource's place inside its navigation group: entries sort by ascending weight (default `0`, negative moves up), and equal weights keep the usual order (resources by slug, then nav links, then pages). `Page::nav_order` and `NavLink::nav_order` take the same weights, and a hand-written `Resource` overrides `fn nav_order(&self) -> i32`. It never moves an entry to another group (`BackroomPanel::menu_order` orders the groups) and doesn't change ⌘K.
- `.title(M::col)` / `.subtitle(M::col)` — record display title and secondary label (used in relation pickers, detail headers, and global search)
- `.search((M::col1, M::col2))`, `.global_search(false)`
- `.default_sort(M::col, Direction::Desc)`, `.per_page([25, 50, 100])`, `.large_table()`
- `.then_sort(M::col, Direction::Asc)` — breaks the default sort's ties, after `.default_sort(..)` (call it again for more columns; each has its own direction and its field's `.nulls_first()` / `.nulls_last()`). It applies while the list uses the default sort: a list's search (`?q=`) and a grouped list keep it (inside each group), a `?sort=` or a view's sort drops it, and global search lists its hits newest first. A tie-breaker needs no `.sortable(true)` and doesn't become a sort people can pick (on a `large_table()` too); boot refuses a redacted, write-only or relation-derived one, a computed one without `.sort_by(..)`, a name twice, and any tie-breaker after a default sort by the `o.reorderable(..)` position, whose ties follow the key as moves do. A viewer who can't read a tie-breaker, or every column its order uses, gets the order without it, and one who can't read the default sort's field, or every column its order uses, gets the key order. A list sorted this way pages by offset (it returns no `next_cursor`), and its exports read in offset chunks.
- `.related(Child::parent_id)` — adds a related records tab on the detail page (with `.latest(Child::created_at)` for a one-row summary card)
- `.soft_deletes(M::archived_at)` — enables trash/archive/restore on a nullable timestamp column (automatically inferred for `deleted_at`; opt out with `.hard_deletes()`)
- `.default_filters(clause)`, `.badge(Tone::Neutral)`, `.duplicate().except((M::code,))`
- `.list_widget(widgets::my_widget).sync_list()` — place a widget above the list
- `.row_tone(clause, Tone::Warning, "Overdue")` — tints and labels the list rows a clause matches: up to 8 rules, the first match wins, evaluated on the page with no query. The SPA marks the row with an icon shaped for the tone and its label, never by colour alone. The clause may compare numbers, dates, bools, enums, keys, nulls, relative days and two columns; boot refuses text, `contains`, `Clause::sql` and relation predicates, which the page can't evaluate as the database does. A rule reading a column the reader can't read never applies for them.
- `.group_by((M::status, M::paid, M::customer_id, M::placed_on))` — the fields a list may be grouped by: enums, bools, belongs-to keys, and dates (`?group_by=placed_on:week`, by `day`, `week` or `month` on the panel's clock). Each must be filterable. `.default_group_by(M::status)` (or `(M::placed_on, GroupUnit::Month)`) opens the panel's list grouped. A grouped list orders by the group (the empty one last), then by its sort, pages by offset, and counts each group over the whole list in one more query when the list's total is exact.
- `.preview_changes(false)` — hides the forms' "Preview changes" button (on by default). The button dry-runs the save (`before_save` runs, in a transaction that rolls back: a hook with side effects checks `save.dry_run()`) and shows each change, who wrote it (the server or a hook), and the inline rows added, changed and removed. The preview is advisory: validation and the final checks run on Save, so a save can still fail or write a regenerated value (a timestamp) differently. A hand-written `Resource` overrides `fn preview_changes(&self) -> bool`.
- `.row_buttons(["publish", "unpublish", "@edit"])` — up to 3 buttons each row shows before its "⋯" menu: row actions, record links, `@edit` and `@view`, in this order. Each keeps its place on every row, empty where it doesn't apply (an action refused there), so a Publish/Unpublish pair reads as one button; below `40rem` they lead the row's menu instead. Boot checks the names.
- `.screens(|s| ..)` — extension elements in place of the list (`s.index(tag, fields)`, a board or a calendar of the page's rows), the Details tab (`s.detail(tag)`) or part of the create and edit forms (`s.create(tag, fields)`, `s.edit(tag, fields)`), each with `.label(..)` for its toggle or switch. backroom keeps the reads, the checks, the saves and the dialogs, offers the standard body beside each, and falls back to it when the element isn't ready. See [Screens](extensions.md#screens).

## Field Configuration (`fn fields(f: &mut Fields<Self>)`)

- `f.list((M::a, M::b, ...))` — sets the exact columns shown in the list table (all other columns are hidden from index unless `.optional_on_index()` is set)
- `f.export((M::a, "computed_name", M::b))` — the default columns, in this order, of an export that omits `?fields=` (see [Built-in CSV & JSONL Export](#built-in-csv--jsonl-export))
- Visibility: `.hide_on_index()`, `.show_on_index()`, `.optional_on_index()`, `.hide_on_detail()`, `.hide_on_create()`, `.hide_on_update()`, `.hidden()`, `.read_only()`
- Labels & display: `.label("...")`, `.help("...")`, `.placeholder("...")`, `.code()`, `.email()`, `.url()`, `.currency("USD")`, `.currency_minor_units("USD")`, `.labels([(Enum::Val, "Label")])`, `.badge([(Enum::Val, Tone::Info)])`, `.empty_label("Unassigned")`, `.password()`
- Passwords: A `PasswordHash` column becomes a write-only field with `f.field(User::password).password()`: humans can set it, the model hashes it, and nobody reads it back.
- Money: `.currency("USD")` is for a decimal in the major unit, `.currency_minor_units("USD")` for an integer that counts the smallest one (`19950` is $199.50). The panel shows, takes and filters both as `199.50`; the API, MCP, the CLI and CSV carry the stored number.
- Required text: a text column that isn't nullable is required, so no write can leave it empty: a create must send it (unless the server fills it in) and an update can't blank it. `.required(false)` allows a blank.
- In the list: `.editable_on_index()` edits a bool (a switch) or an enum of up to 6 values (a menu) in its cell, for people who may update the field, through the ordinary update (policy, rules, `validate`, version, audit); an integer with up to 6 `.choices(..)` counts as an enum. Boot refuses it on a read-only, server-filled, computed or conditional field, a condition's controller, the title, and a field the list doesn't show.
- Totals: `.summary(SummaryOp::Sum)` (`Avg`, `Count`, `Min`, `Max`; at most 8 columns) shows a total under the column and under each group header. Lists answer it when asked (`with=summaries`, `/count?…&with=summaries`, MCP `summaries: true`), in one query, only when the list's total is exact and only for columns the reader reads. `Count` counts the non-empty values of any column; the others need a number column. On SQLite a decimal `Sum` or `Avg` reads the values and adds them exactly.
- Colors: `.color()` on a text field takes `#rrggbb` values (`422` otherwise, on every surface) and shows a swatch beside the code.
- Booleans: `.labels([(true, "Visible"), (false, "Hidden")])` shows words instead of the check mark (in lists, on the record, and in the filter's choices and chip), and `.badge([(true, Tone::Positive), (false, Tone::Neutral)])` shows a badge (with the labels, else Yes / No). Without either, a boolean keeps its check mark and dash. Each key is `true` or `false`, at most once; anything else is a boot error.
- Column tooltips: `.tooltip("Units on hand, not reserved")` explains a column beside its list header, in the resource list and in related tables (1–200 characters after trimming; computed, `f.via`, `f.count` and `f.sum` columns take it too). The SPA shows an info button the keyboard reaches: a screen reader reads the text when it takes focus, and a click or a tap opens it. It sits beside the sort button, never inside it, and the cells keep their own titles (a truncated value's full text, a relative time's exact one). The text goes through the language catalog.
- Empty values: `.empty_label("Unassigned")` is what a `null` or `""` value shows in lists and on the record instead of "—" (1–40 characters after trimming; computed and `f.via` fields take it too). It is display only: `.placeholder(..)` stays the form's hint, the value stays empty on every surface, and the label goes through the language catalog.
- Custom display: `.display_element("geo-track")` (or `DisplayElement::new("geo-track").min_width(11.0).grow(2.0)`, which also sizes the list column: 2–40 rem, growth 0–10) draws the value with an extension element in list cells, related tables, the record page, the peek sheet and asides; forms keep their editor, and on the record page it wins over `.element(..)` (see [Display elements](extensions.md#display-elements)). Computed fields take it too: put it on a computed field when the value comes from a relation. Boot refuses it on a password, a file, a relation, a many or inline field, a relation-derived value (`f.via`, `f.count`, `f.sum`), the title (or the key when there's no title field, since that's each row's link), a field edited in its list cell, a size out of bounds, and a tag that is also used as a control, widget, page or shell element.

The full list of builder calls is in [reference.md](reference.md).
- Querying: `.sortable(true)`, `.filterable(true)`, `.searchable(true)`, `.search_mode(SearchMode::Prefix)`, `.nulls_last()` / `.nulls_first()` (where `NULL`s sort, in both directions, on every database; boot refuses it on an unsortable or never-null field)
- Layout: `f.panel("Section", |p| { ... })`, `f.group("key", |f| { ... })` and `f.row(|row| { ... })` (see [Rows and groups](#rows-and-groups))
- Validation: `.rules(rules![unique, max_length(160), min(0), max(100), email, url, pattern(r"...", "msg")])`, `.create_rules(...)`, `.update_rules(...)`. For a custom unique index name, use `unique.index("table_col_key")`.

### Decimal totals

On SQLite, a decimal `Sum` and a UTC chart's daily `Sum` or `Avg` use exact sums when the column declares `decimal(p, s)` or `numeric(p, s)` with scale 0 through 15. For each fractional value, its magnitude must be below `10^(15 − s)` and rounding it to a multiple of `10^-s` must reproduce the same stored double. Each whole value and every running total, scaled by `10^s`, must fit a signed 64-bit integer (the symmetric guard also excludes the minimum whole integer). Otherwise backroom retries with SQLite's native `SUM`, returns its result or error and warns once per table and column. An average finishes as a 64-bit float on every database. PostgreSQL and MySQL sum decimals exactly. Comparisons, minima and maxima are unchanged.

## Rows and groups

A row puts panels side by side; a group lays fields out together without a card or a title. The demo's Products form:

```rust
fn fields(f: &mut Fields<Self>) {
    f.tab("Catalog", |f| {
        f.row(|row| {
            row.stack(3, |f| {
                f.panel("Pricing", |f| {
                    f.field(Product::price);
                    f.field(Product::sale_price);
                });
                f.group("restock", |f| {
                    f.field(Product::restock_cutoff);
                    f.field(Product::next_delivery_at);
                });
            });
            row.stack(2, |f| {
                f.panel("Inventory", |f| {
                    f.field(Product::stock);
                    f.field(Product::weight_kg);
                })
                .columns(1);
            });
        });
    });
}
```

- **Stacks.** A row has two or three stacks, each with a weight from 1 to 3, and each stack holds panels and groups, one under the other. The form and the record page draw the row the same way.
- **When stacks sit side by side.** Once the narrowest stack would get 14 rem: the row needs `14 rem × total weight ÷ smallest weight`, plus 1 rem per gap. Narrower, the stacks go one under the other, in order. Inside a stack, a panel's columns follow the stack's width (two columns from 24 rem, three from 36, four from 48).
- **Groups.** `f.group("restock", ..)` takes `.columns(n)` like a panel. Its key (lowercase letters, digits, `_` and `-`, starting with a letter, at most 40) names it in `inspect` and on the wire and is never shown, so the language catalog has no entry for it. A group can stand outside a row too.
- **Field order.** A row only decides where fields are drawn on the form and the record page. Everywhere else fields keep the order `fn fields` declares them in, so a field declared in an earlier stack comes first in the list's columns (unless `f.list(..)` sets them), in exports and in MCP tool schemas.
- **Per person.** A panel or group with no field for that person and page disappears; a stack with nothing left disappears; a row with one stack left draws it at full width. A tab with nothing to show doesn't appear in the tab bar.
- **Boot refuses** a row inside another row's stack, a panel or a group, a tab inside a row or group, an `.aside()` panel in a row, a field in a stack outside any panel or group, fewer than two or more than three stacks, a weight outside 1–3, an empty stack or group, a panel in a row with an empty name (use a group for untitled fields), a group inside a panel (or the reverse), and a group key used twice or shared with a panel's name.
- **Form elements.** `.form_element("shop-pricing")` on a panel or group (and `FormPanel::form_element(..)` on a hand-built one) hands its fields on the create and edit forms to one extension element, which edits them through backroom's draft and falls back to the standard fields when it isn't ready. See [Form elements](extensions.md#form-elements) for the element's side and the field kinds it may hold.
- **`inspect`** prints each row with its stacks, weights and the width it needs: `row row-1 (Catalog): Pricing, group restock | Inventory  [3:2, side by side from 36 rem]`.
- **Hand-built layouts** (`Resource::layout()`): `FormPanel::group("restock")` and `.row("prices", stack, weight)` on each panel of the row, its stacks numbered from 0 and declared in order. A row whose panels name no tab sits on the first tab, as their fields do. Boot refuses a panel or group whose `.tab(..)` names a key no tab has.

Beside an `.aside()` panel the main column is about two thirds of the page, so the wider ratios don't split there. Measured with the sidebar shown:

| Weights | Side by side from | Beside an aside |
| :--- | :--- | :--- |
| 1:1, 2:2, 3:3 | 29 rem | from 1024 px |
| 3:2 | 36 rem | from about 1180 px |
| 2:1 | 43 rem | from about 1345 px |
| 1:1:1 | 44 rem | from about 1370 px |
| 3:2:2 | 51 rem | not on the form; the record page from about 1920 px |
| 3:1, 2:1:1, 3:3:2, 3:1:1, 2:2:1, 3:2:1, 3:3:1 | 57 to 100 rem | never |

Without an aside, a row gets the whole column (up to 72 rem on a form, 80 on a record page), so the same ratios split at narrower windows. A stack of a third of the row is tight for wide controls: the demo uses 3:2 rather than 2:1 so Inventory's stock stepper keeps its buttons on one line.

## Server-Filled Defaults & Required Columns

Every non-optional, non-`created_at`/`updated_at` column on a `#[model]` struct must receive a value on `create` to construct the typed Rust insert struct. If a required column is hidden on create (e.g., `.read_only().hide_on_create()`), provide a server value so `create` stays enabled:

```rust
f.field(Invoice::status).default(InvoiceStatus::Draft);
f.field(Invoice::issued_at).read_only().hide_on_create().set_on_create(|_| laravel::now().timestamp());
f.field(Invoice::created_by).set_on_create(|ctx| Some(ctx.actor.id.clone())).hidden();
f.field(Invoice::updated_by).set_on_save(|ctx| Some(ctx.actor.id.clone()));
f.field(Invoice::slug).slug_from(Invoice::number);
```

- `.default(v)` / `.default_with(|ctx| ...)` fills omitted create values.
- `.set_on_create(|ctx| ...)` / `.set_on_save(|ctx| ...)` always sets the column server-side (sending it in a client payload is rejected with `403`).
- If a required column is hidden on create with no server value, `backroom` disables `create` on that resource (`405 unsupported`).
- A timestamp the model stamps (`created_at`, `updated_at`, or one declared under another column name) is read-only. `f.field(Invoice::created_at).writable()` opens it, to backdate a record: a create or an update that omits it keeps the stamp, and one that sends it stores what it sends. Add `.read_only_on_update()` to allow it on create only. Boot refuses `.writable()` together with `.read_only()`, and on a password, a server-assigned key, the soft-delete, tenant or owner column, a field with a server value, a file's stored name or size, and a column whose values don't decode. A copy (`o.duplicate()`) still leaves the stamps out.

## Computed Fields & Relations

- **Belongs-to columns:** automatically inferred as relation pickers and batched label lookups (no N+1) when the target model is also registered as a resource (use `o.navigation(false)` if the target shouldn't appear in the sidebar).
- **Belongs-to sort and search:** `f.field(Order::product_id).sortable(true).searchable(true)` sorts by the product's title and searches it, through the viewer's own plan: a viewer who can't list products, read their title or read the key gets the unsortable field's `403`, and products outside the viewer's scope sort as `NULL`. Nothing is inferred: without `.sortable(true)` the key doesn't sort (a `default_sort` on it still orders by the key, as exports do). A target without a readable plain-text title keeps sorting and searching by key (`inspect` prints `by: key`). Global search skips such a field.
- **Dotted relation columns:** `f.via("customer_name", Order::customer_id, Customer::name).sortable(true).searchable(true)`. A one-hop via column already links to the related record (for viewers who may open it), so it needs no `.link(..)`; add `.empty_label("Guest")` for rows with no related record.
- **Relation aggregates:** `f.count("orders", Order::customer_id)` / `f.sum("revenue", Order::customer_id, Order::total_cents)`
- **Many-to-many:** `f.many(Article::tags)` (use `.as_tab()` for a detail tab, `.pivot((...))` for join columns)
- **Inline child rows:** `f.inline_related("lines", OrderLine::order_id).fields((OrderLine::product_id, OrderLine::quantity)).order_by(OrderLine::position).max_items(20)` edits a has-many child's rows on the parent's form and saves them in the parent's write, each row through the child's own policy, gates, hooks, rules and audit. The body is the whole set, `{"rows": [..], "version": ".."}`; `save.children::<OrderLine>()` gives the parent's `before_save` the rows the write leaves (`None` when it doesn't carry them). The child needs a belongs-to FK into the parent, a generated key and the same tenancy; boot names what's missing.
- **Computed fields:** `f.computed("domain", (Customer::email,), |(email,): (String,)| ...)`

## Named Filters, Views, Base Query & Hooks

All clauses inside `impl ModelResource for Order` are typed as `Clause<Order>`:

```rust
fn base_query() -> Option<Clause<Self>> {
    Some(field(Order::archived_at).is_null())
}

fn filters() -> Filters<Self> {
    filters![
        Filter::toggle("high_value", || field(Order::total_cents).ge(100_000)).label("High value"),
        Filter::new("country", |c: i64| field(Order::ship_country_id).eq(c)),
    ]
}

fn views() -> Views<Self> {
    views![
        View::new("pending", "Pending").filter(field(Order::status).eq(OrderStatus::Pending)).badge(Tone::Warning),
    ]
}

async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
    if let Some(email) = save.get(Order::customer_email) {
        save.set(Order::customer_email, email.trim().to_lowercase());
    }
    Ok(())
}

async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
    if write.changed(Order::status) && write.before().and_then(|r| r.get(Order::status)) == Some(OrderStatus::Refunded) {
        return Err(Invalid::field(Order::status, "Refunded orders cannot change status.").into());
    }
    Ok(())
}

async fn after_create(ctx: &AdminContext, row: &Self) -> backroom::Result<()> { Ok(()) }
async fn after_update(ctx: &AdminContext, before: &Self, after: &Self) -> backroom::Result<()> { Ok(()) }
async fn after_delete(ctx: &AdminContext, row: &Self) -> backroom::Result<()> { Ok(()) }
```

`before_save` derives columns inside the write. It runs on every create and update the kernel makes, after authorization, the field checks and the server values, and before the required check, the rules (`unique` included), `validate` and the single store write, so all of them, the audit row and `after_update` see what it set. In a dry run it runs inside a transaction that rolls back (`save.dry_run()` says so), and a retried attempt runs it again. Its values are trusted (read-only and role-restricted columns are fine), but setting the key, the tenant or soft-delete column, a stamped column, a computed, relation or file field, a field a condition reads, a hidden conditional field or an unknown name is a `500`. A relation-only `PATCH` and an action's own model writes don't run it.

Use `View::new("restock", "Needs restock").list_columns((Product::name, Product::sku, Product::stock))` to choose a view's initial columns and order. The builder accepts the same columns and computed names as `f.list`. The manifest keeps only readable columns. The Columns menu saves a separate choice for each view with its own columns, and Reset clears only that choice. Other views share the resource's choice.

Views, named filters and metric filters may compare with a day relative to today and between two columns of a row:

```rust
views![
    View::new("overdue", "Overdue").filter(Clause::lt_today(Invoice::due_on) & field(Invoice::paid).eq(false)),
    View::new("recent", "Last week").filter(field(Invoice::issued_at).on_or_after(RelativeDate::days_ago(7))),
    View::new("over_budget", "Over budget").filter(Clause::col_gt(Invoice::total_cents, Invoice::budget_cents)),
]
```

A relative day resolves on the panel's clock (`BackroomPanel::timezone`) once per request, to the bounds `within` uses: a `Date` compares with the day, a `DateTime` with its midnight, a `Timestamp` with the instant the day starts there. It is refused where no request resolves it, or where it would hold on another day for each reader: policy scopes, `base_query`, `default_filters`, field and action conditions (`visible_when` and the rest), `Clause::has` and list links. A column comparison compares numbers with numbers, the same kind of date, and bools, enums with the same values, UUIDs and keys of one target for equality; never text, never a column with itself, never a computed or JSON column. A view, metric or tone whose comparison reads a column the reader can't read is out of their reach.

Note: `Date`/`Timestamp` fields marked `.filterable(true)` support typed range queries natively (`filter[placed_on][gte]=...&filter[placed_on][lte]=...`).

## Boot checks

Boot checks each resource's configuration and lists every problem it finds under the resource. A hand-written `Resource` adds checks of its own with `check`, and a custom `ResourceStore` with `check` (whose default reports `validate_fields`'s error):

```rust
impl Resource for Ledger {
    // …
    fn check(&self, problems: &mut backroom::boot::Problems) {
        if self.currency.len() != 3 {
            problems.push("ledger", format!("currency `{}` isn't an ISO 4217 code", self.currency));
        }
    }
}
```

Boot then fails with ``backroom panel `main`: resource `ledger`: currency `euro` isn't an ISO 4217 code``, numbered with the panel's other problems. Each hook runs once for each panel the resource is on, in the middle of backroom's checks of that resource (the resource's after its field checks, the store's after its filter checks), and again whenever the app calls `validate_schemas`. Both are skipped when a field name is declared twice or the key field is missing, since what they'd read is incomplete. The code (`"ledger"`) is yours to choose. Read only the configuration in a hook, never the database: the database checks run later, and only when the configuration is sound.

## Built-in CSV & JSONL Export

Every readable resource automatically supports streaming export at `GET /admin/api/v2/resources/{slug}/export?format=csv` (or `format=jsonl`) and surfaces an **Export CSV** item in the SPA list toolbar — no custom action is needed.

- Respects the list's active `filter[...]`, `q`, `view`, `sort`, and `trashed` query parameters, plus optional `?fields=col1,col2` column selection.
- Enforces per-column `read_roles` (restricted columns are stripped) and neutralizes spreadsheet formula prefixes in CSV cells.
- Streams uncapped for human sessions (non-human tokens are capped at `DEFAULT_AGENT_EXPORT_LIMIT`) and writes a `resource.exported` audit entry.

Without `?fields=`, an export writes every readable field in schema order. `f.export(..)` picks the default columns and their order instead (columns, computed fields and relation fields, as `f.list`); a hand-written `Resource` returns them from `fn export_columns(&self) -> Option<Vec<String>>`:

```rust
fn fields(f: &mut Fields<Self>) {
    f.field(Order::note).read_roles(["admin"]);
    f.export((Order::number, Order::customer_email, "customer_domain", Order::total_cents, Order::note));
}
```

- It is a default, not an access rule. `?fields=` still names any column the caller reads, and the default is cut to the caller's readable fields, in your order: a `support` person's export above has no `note` column. A caller who reads none of the columns gets an export with no columns, never the full set. Keep a column out of exports with `read_roles`.
- Boot refuses an empty list (`None` exports everything), a name that isn't a field, a name given twice, a tab-mode many relation (a tab, not a column) and a write-only or password field.
- `inspect` prints the columns each actor gets (`export_columns` in its JSON); `/schema` doesn't carry them, and the SPA's **Export CSV** follows them.

## Conditional Fields and Role-Restricted Dependents

`visible_when`, `readonly_when` and `required_when` decide a field from its *controllers*, other columns of the record. Boot checks who can see what:

- Everyone who can read the field must read every controller (always).
- When the condition also decides a write (`clear_when_hidden`, `required`, `readonly_when`, `required_when`), everyone who can **write** a controller must read the field. So a controller everyone reads but only admins write can decide admin-only fields:

```rust
fn fields(f: &mut Fields<Self>) {
    f.field(Employee::employment_type).write_roles(["admin"]);
    f.field(Employee::salary)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .visible_when(field(Employee::employment_type).eq(EmploymentType::Salaried))
        .clear_when_hidden()
        .required(true);
}
```

  A viewer reads the employment type and never sees the salary (not in `/schema`, a record, a list or an export), and can't change the employment type (`403`), so nothing it does clears or requires the salary. Writers are counted by their write roles, else their read roles, and a field that is `.human_only()` needs a controller that is too, or a read-only one. A read-only controller decides any field. A field with read gates of its own (a hand-written `FieldDef`) needs controllers its readers write only.
- A *required* field (`visible_when` + `.required(true)`, or `required_when`) whose clause already holds on a new record — every field at its static default, else empty — needs every reader of a controller to read it: a creator would otherwise get a `422` naming a field it can't see. Boot says "a new record starts with `x` at its default where `y` is required"; align the read roles or drop the triggering default. `required_when` is judged on its own clause, whatever the field's `visible_when` says.

## Record pages, links and navigation

Record pages group fields into the panels you declare (`f.panel("Publishing", |f| { .. })`), and a resource file can list related records on them: `o.related(Article::author_id)` in `src/admin/users.rs` adds an "Articles" tab to each user's page, with "New article" filling in the author. Administrators also get an Activity tab (the record's audit trail), and a banner shows approval requests waiting on the record. Forms warn before you leave with unsaved changes.

A field can link somewhere: `f.field(Order::number).link(storefront, Order::number)`, where `fn storefront(_: &AdminContext, order: Picked<'_, Order>) -> Option<Link>` reads only the columns it names and returns `Link::external(url)`, `Link::path(..)`, `Link::record::<M>(key)` or `Link::list::<M>(filter)`. Lists and records carry the links in a `links` sidecar (MCP too; record and list targets are checked under each viewer's scope), the SPA shows them on the value, and `backroom get` prints a Links block. The sidebar takes links of its own, for people only:

```rust
BackroomPanel::new("demo")
    .nav(NavLink::list::<Order>("Unpaid orders", field(Order::status).eq(OrderStatus::Pending)).group("Shop").icon("clock"))
    .nav(NavLink::external("backroom docs", "https://docs.rs/backroom").group("Help").icon("book-open"))
    .nav(NavLink::path("Sample feed (CSV)", "/samples/articles-feed.csv").group("Help").new_tab())
```

An `external` link opens in a new tab, and a `path` or `list` link in the panel's own tab. `.same_tab()` and `.new_tab()` change that, except that a list link always opens in the panel (`.new_tab()` on one is a boot error). Nav items carry the choice as `new_tab`.

## Row tones, groups, and totals

A list can tint the rows that need attention, group its rows under headers, and total its columns:

```rust
fn options(o: &mut Options<Self>) {
    o.row_tone(Clause::before_days(Order::placed_on, 7) & field(Order::status).eq(OrderStatus::Pending), Tone::Warning, "Waiting over a week");
    o.row_tone(field(Order::status).eq(OrderStatus::Refunded), Tone::Neutral, "Refunded");
    o.group_by((Order::status, Order::placed_on, Order::product_id));
    o.default_group_by(Order::status);
}

fn fields(f: &mut Fields<Self>) {
    f.field(Order::total_cents).summary(SummaryOp::Sum);
}
```

- **Row tones** (`o.row_tone`, up to 8 rules, the first match wins) are evaluated on the page with no extra query. A list answers `tones: { "<key>": { "tone", "label" } }`, the label in the reader's language. The SPA marks a toned row with an icon whose shape names the tone and its label for screen readers, never by colour alone. A rule that reads a column the reader can't read never applies for that reader. Boot refuses text comparisons, `contains`, `Clause::sql` and relation predicates in a tone: what the page can't evaluate exactly as the database does.
- **Grouping** (`o.group_by`): enums, bools, belongs-to keys, and dates by day, week or month on the panel's clock. A list asks `?group_by=status` or `?group_by=placed_on:month` and answers `groups`: the page's runs of rows (`from`, `len`) and each group's count over the whole list. The rows are ordered by the group first, then by the list's sort, with the empty group last; sorting by the grouped field flips the group order. Counts cost one query per page (an `IN` over the page's keys, or the page's date range) and come only when the list's total is exact, so `Totals::UpTo` bounds them. `o.default_group_by(..)` makes the panel open the list grouped. A grouped list pages by offset.
- **Totals** (`.summary(SummaryOp::Sum)`, also `Avg`, `Count`, `Min`, `Max`) show under the column, and under each group header. Ask `/count?…&with=summaries` (the SPA does when a shown column declares one), the list with `with=summaries`, or MCP `summaries: true`. They come in one query, only when the list's total is exact, and only for columns the reader reads.

## Relative dates and column comparisons

Clauses can compare with a day counted from today, and two columns of the same row:

```rust
fn views() -> Views<Self> {
    views![
        View::new("overdue", "Overdue").filter(Clause::lt_today(Invoice::due_on) & field(Invoice::paid).eq(false)),
        View::new("recent", "Last 7 days").filter(field(Invoice::issued_at).on_or_after(RelativeDate::days_ago(7))),
        View::new("part_paid", "Part paid").filter(Clause::col_lt(Invoice::paid_cents, Invoice::total_cents)),
    ]
}
```

- **Relative days** (`eq_today`, `lt_today`, `lte_today`, `gt_today`, `gte_today`, `before_days`, `after_days`, and `field(col).before/on_or_before/after/on_or_after(RelativeDate::..)`, up to 730 days away) compare a date, date-time or timestamp column with the start of a day on the panel's clock (`BackroomPanel::timezone`), resolved once per request, with the same bounds `within` uses. They work in views, named filters, metric filters, widget queries, `options_from` and row tones, as well as in form conditions. Policy scopes, `base_query`, `default_filters`, `Clause::has` and list links refuse them at boot (they'd hold on a different day for each reader or each browser). A cached board item keys on the day, so a new day is a new entry.
- **Column comparisons** (`col_lt`, `col_lte`, `col_gt`, `col_gte`, `col_eq`, `col_ne`) compare two stored columns: numbers with numbers (a decimal with a float too), dates with the same kind of date, and bools, enums with the same values, UUIDs and keys of the same target for equality. A null on either side never matches. Text is refused (databases order and compare it differently); MySQL compares string keys case-insensitively under its default collation. A reader who can't read either column doesn't see the view, the metric or the tone that uses it.

## Displays, hints, and configuration sugar

How a value looks is declared once and read by the list and the record page; REST, MCP, the CLI and exports always send the stored value.

```rust
fn fields(f: &mut Fields<Self>) {
    f.field(Product::photo_url).image_url();          // a thumbnail in lists, a preview on the record
    f.field(Product::manual_bytes).bytes();           // 1.2 MiB
    f.field(Product::views).compact();                // 12.3K
    f.field(Product::updated_at).relative();          // 3 days ago
    f.field(Product::stock).progress(500.0);          // a bar out of 500
    f.human_only((Product::cost_cents, Product::supplier_ref)); // several `.human_only()`s in one call
    f.many(Product::categories).as_tab().columns((Category::name, Category::description));
}
```

- **Images.** `.image_url()` (string fields, computed strings, `f.via` to a string column) shows an image only for an `https://` URL or a same-origin path; anything else stays text. Images load lazily with no referrer. **A third-party image is a browser request to that origin**: a custom CSP needs it under `img-src`.
- **Hints.** `.copyable()` adds a copy button, `.truncate(n)` cuts a long text (the whole value as its title), `.code_lang("json")` labels a `.code()` field, `.link_label("Visit")` names a link, and `.empty_label("Unassigned")` is what an empty value shows instead of "—" in lists and on the record (fields, computed and via fields; 1–40 characters).
- **Booleans.** `.labels([(true, "Visible"), (false, "Hidden")])` shows words instead of the check mark, in lists, on the record and in the filter, and `.badge([(true, Tone::Positive), (false, Tone::Neutral)])` a badge (with the labels, else Yes / No). A boolean with neither keeps its icons.
- **Computed and via fields** take `.link(builder, reads)` (a computed field's link may read the columns it reads; any other column must be readable by everyone who reads the field) and `.badge([(value, Tone)])`.
- **Forms.** `.except_on_forms()` hides a field on the create and edit forms. `.read_only_on_update()` is written on create and fixed afterwards (a `403` on PATCH; MCP leaves it out of the update tool). A panel's `.collapsible()` starts open and can be closed (`.collapsed()` starts closed). An `.aside()` panel shows read-only and computed fields as values beside the edit form; a computed or via field's `.hide_on_update()` / `.except_on_forms()` keeps it off the form even there. `inspect` lists collapsible panels as `(collapsible)`.
- **Configuration.** A `Json<BTreeMap<String, bool>>` column is a map of switches. `Filter::select("price_band", [(key, label, clause), ..])` is one choice among fixed clauses. `f.related(Order::customer_id)` declares a has-many tab beside the fields (as `o.related`). `BackroomPanel::menu_order(["Shop", "Content"])` orders the sidebar's groups (the rest follow as declared), and `.nav_order(n)` on a resource (`o.nav_order`), a page or a nav link orders the entries inside a group by ascending weight (default `0`). `BackroomPanel::dashboard_title("Operations")` renames the home dashboard everywhere it shows.

## Per-request record sections

A record section can pick its row per request, such as each person's own profile or the tenant's own settings:

```rust
// The demo's "My profile": each person's own `users` row.
Page::new("profile", "My profile")
    .record_for::<User>(|ctx| ctx.actor.user_key::<i64>().map(|key| key.to_string()))
```

```rust
// A tenant's own settings row, as a settings page.
Page::settings_for::<TenantSettings>(|ctx| ctx.tenant_key())
```

- **The key.** The function runs once per request and must not block: it reads what the context holds (`ctx.actor.user_key()`, `ctx.tenant_key()`, a claim). A delegated agent's `user_key` is its owner's, and while viewing as someone it is theirs. The key never leaves the server.
- **No key.** `None`, or a key that isn't one of the resource's, means "nothing here for you": the section isn't listed, its routes answer `404`, and a page with nothing else left is hidden. A key whose row is missing still lists the section, which then shows as unavailable.
- **Caching.** Every section reply, fixed or not, is `Cache-Control: private, no-store`, since one URL now names a different record per person. A section's version comes from its record, so one person's version never matches another's.
