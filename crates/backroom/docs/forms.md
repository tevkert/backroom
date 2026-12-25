# Forms

How a record's form is built: editors inferred from the type, conditions, tabs and panels, and child rows edited with their parent. [Resources & Fields](resources-and-fields.md) covers one field at a time.

## Forms: shapes, conditions, and layout

JSON columns with a typed shape get real editors, inferred from the Rust type, and the kernel validates them on every surface:

```rust
#[model]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub variants: Json<Vec<Variant>>,                  // a repeater: items with move, remove, add
    pub attributes: Json<BTreeMap<String, String>>,    // key-value rows
    pub channels: Json<Vec<SalesChannel>>,             // a multi-select of the enum's values
    pub labels: Json<Vec<String>>,                     // tags
    pub seo: Option<Seo>,                              // a struct (`#[derive(laravel::db::Json)]`)
    pub specs: Option<serde_json::Value>,              // raw JSON
    pub discontinued_on: Option<Date>,
}
```

Its resource file lays the form out:

```rust
fn fields(f: &mut Fields<Self>) {
    f.tab("Catalog", |f| {
        f.panel("Basics", |f| {
            f.field(Product::name).span(2);
            f.field(Product::description).markdown().span_full();
        })
        .columns(3);
        // Pricing beside Inventory once the row is wide enough, one under the other below.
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
    f.tab("Attributes", |f| {
        f.field(Product::variants).max_items(20);
        f.field(Product::attributes).max_entries(30);
        f.field(Product::labels).max_items(8);
    });
    f.panel("Status", |f| {
        f.field(Product::discontinued_on).label("Discontinued").toggle();
    })
    .aside();
    f.panel("Internal", |f| { /* .. */ }).description("Admins only.").collapsed();
}
```

- **Shapes.** Tags, multi-select, key-value, struct and repeater are inferred one level deep from `Json<T>` (and direct JSON columns); their leaves keep their `schemars` bounds. A `422` names the exact place (`error.paths`: `variants[3].sku`), and the SPA, MCP and the CLI show it there. `.raw_json()` keeps a column as a JSON textarea.
- **Conditions.** `f.field(Order::gift_message).visible_when(field(Order::gift).eq(true)).clear_when_hidden()` shows a field only while its condition holds (bool, enum and small-integer equality and membership, set or empty, with `&` and `|`). The kernel enforces it on every write: a hidden value is a `422`, `required(true)` means "required while shown", and `clear_when_hidden` nulls the field when a write hides it (a `403` when the actor couldn't write it). Agents read the rule as a sentence in the field's description. `.readonly_when(field(Order::status).eq(OrderStatus::Shipped))` fixes a field while the stored row holds the clause (on create, while the new row does), and `.required_when(..)` requires it while the final row does, after every hook. Both are checked on every create and update, a delta-only update and a custom store's write included; a write that sends or touches the field needs to read the controller (else one `403`, whatever the values). A controller only admins write (`write_roles(["admin"])`) can decide admin-only fields: boot asks that everyone who can *write* a controller reads the field, and everyone when a new record's defaults already make it required.
- **Dates in forms.** `visible_when(Clause::eq_today(Order::placed_on))` uses the panel day. For timestamps it spans the interval between consecutive local midnights, even across a clock change. An action can use `visible_when(detail, When::input("day").eq_today())` with a `date` or `date-time` input. The manifest supplies literal comparisons. Echo its optional `today` in `Backroom-Form-Today` on save, preview and action requests. A `409 form_day_changed` supplies new conditions and a day. Keep the edits, show the changes and ask the user to submit again. Without the header the current rules still apply.
- **Markdown.** `.markdown()` renders a text field as Markdown on its record page (links, lists, code; no HTML or images, nothing loaded), and the form has Write / Preview. It is a display of its own: combined with another (`.image_url()`, `.badge(..)`, `.code()`, ..) the panel refuses to boot. `backroom::Markdown` does the same for an action input.
- **Presence toggles.** `.toggle()` on an `Option<Timestamp | Date | DateTime>` is a switch that stamps the browser's now when turned on and sends `null` when turned off.
- **Layout.** `f.tab`, a panel's `.columns(n)`, `.aside()`, `.collapsed()` and `.description(..)`, and a field's `.span(n)` / `.span_full()` lay out the form and the record page alike. `f.row` puts panels side by side in two or three weighted stacks, which go one under the other when the row is too narrow; `f.group("key", ..)` lays fields out together without a card or title ([Rows and groups](resources-and-fields.md#rows-and-groups)). `inspect` prints the layout.
- **Caps.** `min_items` / `max_items` (tags, multi-select, repeater) and `min_entries` / `max_entries` (key-value) narrow the type's own bounds. Each patch takes only the columns it fits, through the sealed `ItemsColumn`, `EntriesColumn`, `JsonColumn` (`.raw_json()`), `ProseColumn` (`.markdown()`) and `StampColumn` (`.toggle()`) bounds, so a misplaced one doesn't compile.
- **Inline child rows.** `f.inline_related("lines", OrderLine::order_id)` edits a has-many child's rows as cards on the parent's form, each column with its own control, saved in the parent's write (see [Inline child rows](#inline-child-rows)).
- **Reordering.** Repeater items, tags and inline rows move by one handle: drag it, press Alt with ↑ or ↓, or click it for Move up, Move down, Move to top and Move to bottom. Each move is announced to screen readers.
- **Custom resources and stores.** A hand-written `Resource` returns its `FormLayout` from `Resource::layout()` (empty by default) and sets these `FieldDef` fields (`visible_when`, `clear_when_hidden`, `toggle`, `tab`, `span`, `int_range`, `raw_json_reason`). `schema::field_schema_for` and `schema::record_schema_for` build a field's or a write body's JSON Schema with the condition sentences, as `/schema` and MCP do, and `schema::profile::raw_schema` gives a type's schema before shaping. A store that implements `AtomicStore` (`lock_row`, `read_locked`, `create_unchecked`, `update_unchecked`; `ModelStore` does) and returns itself from `Resource::atomic_store()` gets the locked write pipeline: authorization, conditions and the final re-read in one transaction per attempt. A write the actor can no longer read afterwards is `Written::saved_without_data()` (check it with `is_saved_without_data()`), and the API answers `{"saved": true, "id": null, "data": null}`. With the `testing` feature, `testing::at_write_point(WritePoint::AfterLock, work, write)` runs `work` when the write reaches that point, for race tests.

## Inline child rows

A parent's own has-many rows can be edited on its form and saved in its write:

```rust
// src/admin/orders.rs: an order's lines, in order, at most 20; the total is their sum
f.inline_related("lines", OrderLine::order_id)
    .fields((OrderLine::product_id, OrderLine::quantity, OrderLine::unit_price_cents))
    .order_by(OrderLine::position)
    .max_items(20);
```

```rust
async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
    if let Some(lines) = save.children::<OrderLine>() {
        let total = lines.iter().map(|line| i64::from(line.get(OrderLine::quantity).unwrap_or(0)) * line.get(OrderLine::unit_price_cents).unwrap_or(0)).sum::<i64>();
        save.set(Order::total_cents, total);
    }
    Ok(())
}
```

- **The child.** A model resource on the same panel and the default connection, whose FK is a belongs-to into the parent, with a generated key, and every column a create needs either inline or filled by the server. Parent and child agree on tenancy. One level deep, up to 50 rows. Boot names what's missing.
- **The body.** `"lines": { "rows": [{ "id": 7, "quantity": 2 }, { "product_id": 3 }], "version": ".." }` is the whole set, in order: a row without `id` is created, a row with one keeps what it doesn't send, and a stored row left out is deleted. Deleting that way needs the set's `version` from the record's `inline.lines`; a stale or missing one is `409 record_changed`. A body without `lines` leaves the rows alone, and an `id` that isn't one of this record's rows is a `422` at `lines.<i>.id`, the same whether the row exists elsewhere or not.
- **Each row is the child's own write.** Its policy (create, update and delete, once per write), scope, field gates, defaults, `before_save`, rules, `validate`, hooks and audit run on it, in the parent's transaction, so one failing row rolls back the whole write. Errors land on the row (`error.paths`: `lines[2].quantity`). `save.children::<OrderLine>()` hands the parent's `before_save` (and `Write::children` its `validate`) the rows the write leaves, after their own `before_save`; it is `None` when the write doesn't carry them.
- **Order.** With `.order_by(..)` the kernel numbers the rows: an appended row takes the next number, and a move renumbers as few rows as it can. Moving rows needs write access to the position column; adding and removing don't.
- **Reads.** The record and every write reply carry `inline: { "lines": { rows, version, labels, locked } }` with the rows the viewer may list, projected by the child's read gates. `locked` means more rows than `max_items`, rows this viewer can't see, or a parent in trash: the set is read-only here, and the form links to the child's own list. A dry run counts the rows it would create, update and delete. MCP's create and update tools take the same `lines` object, and `inspect` prints the field.
- **Rows written only through the parent.** The parent's `before_save` sees the rows its own writes carry, not a line changed on the child's own page, tool or import. When the parent derives a value from its rows, make the child refuse direct writes: `ctx.inline_parent()` is `Some("orders")` for the child and the resources its rows' checks read (a belongs-to's choices, labels), while the orders' inline field is written or read (its reads, hints, authorizations, checks, writes and hooks). It is `None` on the child's own pages, tools and imports, and in a `Toolset` built from such a context.

```rust
// src/admin/order_lines.rs: lines are listed and read on their own, written only on their order.
async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
    let direct = ctx.inline_parent() != Some("orders");
    Ok(if direct && matches!(op, Op::Create | Op::Update | Op::Delete) { Access::Deny } else { decided })
}
```
