# Actions

Actions are typed `async fn` handlers decorated with `#[backroom::action(...)]` and registered in `ModelResource::actions()`.

```rust
fn actions() -> Actions<Self> {
    actions![approve_orders]
}
```

## Row & Bulk Actions

Take `Targets<M>` for one or more selected records (`.keys()` for bulk SQL updates, `.models().await?` to load models), or `One<M>` for exactly one record:

```rust
fn is_pending(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status").and_then(Value::as_str) != Some("pending"))
        .then(|| "Only pending orders can be approved.".to_owned())
}

/// Approves pending orders: marks them paid.
#[backroom::action(
    mutating,
    roles("admin", "support"),
    button = "Approve",
    show(bulk, row, detail),
    can_run(is_pending, Order::status)
)]
pub async fn approve_orders(orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    let updated = Order::query()
        .filter(Order::id.is_in(orders.keys()) & Order::status.eq(OrderStatus::Pending))
        .update()
        .status(OrderStatus::Paid)
        .await?;
    Ok(ActionResponse::message(format!("Approved {updated} order(s)."))
        .with_data(json!({ "approved": updated })))
}
```

### Placing actions in views

Use `show(row, bulk, view("restock", "shortage"))` to offer an action only in the named views.
Each name must exist on the resource. The manifest includes only views available to the viewer
and omits the action if none remain. Record pages have no active view. A hand-written action
can return the names from `Action::placement_views()`. An empty slice keeps the ordinary placement.

**View placement only controls where the button appears.** An authorized caller can still
run the action by direct HTTP `POST`, and MCP ignores placement. The view's filter, roles
and agent setting do not constrain execution. A record need not match the view. Enforce
record conditions with `can_run` or a transition's `from` for status moves. Set `roles(..)`
and `human_only` on the action to limit it to people with the specified roles.

For example, show Dispatch in **Awaiting dispatch**. Only people with the `ops` role can
run it, and `from` checks that the order is still paid even on a direct request.

```rust
#[backroom::action(mutating, roles("ops"), human_only, show(row, view("awaiting_dispatch")))]
async fn dispatch(orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    let count = orders.len() as u64;
    Ok(ActionResponse::updated(count, count))
}
```

Register `dispatch` in `actions()`, mark `Order::status` read-only on update, and declare the
view and transition on the resource.

```rust
fn views() -> Views<Self> {
    views![View::new("awaiting_dispatch", "Awaiting dispatch")
        .filter(field(Order::status).eq(OrderStatus::Paid))]
}

fn options(o: &mut Options<Self>) {
    o.transitions(Order::status, |t| {
        t.action(dispatch).from([OrderStatus::Paid]).to(OrderStatus::Shipped);
    });
}
```

## What an action says about itself

Declare status changes with [`o.transitions`](#transitions) to give actions a preview, a refusal reason and a conditional update in the action's transaction.

Actions say what they do. `#[backroom::action(mutating, roles("admin"), confirm = "Publish these articles?", button = "Publish", primary, can_run(not_published, Article::status))]` asks before running, shows as the record page's main button, and refuses records it can't run on with a reason (the check sees only the columns it names; it returns `Option<Refusal>`, or `Option<String>`). An action takes `Targets<Article>` for one or more records (`.keys()` for a query, `.models().await?` to load them), or `One<Article>` for exactly one (`.key()`, or `.model().await?`, which is `404` when the record is gone). The kernel has already checked every target against the actor's scope. An action can also be `standalone(Article)` to run without records from the list's "⋯" menu. It returns `ActionResponse::message("Published 2 articles.")` with optional `.visit(..)`, `.download(..)`, `.view(..)` (a card, see [Return Values](#return-values)), and `.with_data(..)`.

## Row buttons, one-click actions, and cells edited in place

A list row can carry its most used actions as buttons, run some on one click, and edit a flag or a status in its cell:

```rust
fn options(o: &mut Options<Self>) {
    // Before the row's "⋯": Publish or Unpublish (whichever applies) in one place, and Edit,
    // each with its icon.
    o.row_buttons((["publish", "unpublish"], "@edit")).with_icons();
}

fn fields(f: &mut Fields<Self>) {
    f.field(Article::status).editable_on_index(); // a menu of its values
}
```

On tags, a switch and a swatch:

```rust
fn fields(f: &mut Fields<Self>) {
    f.field(Tag::featured).editable_on_index(); // a switch in the list
    f.field(Tag::color).color();                // #rrggbb, with a swatch
}
```

The action, in the articles' action file:

```rust
fn is_draft(_: &AdminContext, row: &Row) -> bool {
    row.get("status").and_then(Value::as_str) == Some("draft")
}

#[backroom::action(mutating, roles("admin"), instant, icon = "send", can_run_if(is_draft, Article::status))]
pub async fn publish(articles: Targets<Article>) -> backroom::Result<ActionResponse> { todo!() }
```

- **What a row offers.** A list asked with `with=row_actions` says, per row, which row actions the viewer may run there: `null` when one can run, the reason when `can_run` refuses it, nothing when the viewer may not run it on that row at all (`{}` for a row with none). The SPA shows a refused action disabled with its reason (`hide_when_refused` leaves it out), and an action a row doesn't name not at all. Rows the list's own scope already covers cost no query; otherwise one query per distinct action scope.
- **`can_run`** returns `Option<Refusal>` (`Refusal::new(..)`, or `.into()` from a string); a check function returning `Option<String>` still works. `can_run_if(pred, cols)` takes a `bool` guard and refuses with the kernel's "This action isn't available for this record.", in the viewer's language.
- **Row buttons** (`o.row_buttons`, at most 3 places: row actions, record links, `@edit`, `@view`) keep each place at one width on every row, empty where nothing in it applies, so buttons never shift between rows. A place is one item or up to 3 alternatives (`["publish", "unpublish"]`): each row shows the first one it offers, and the others stay out of its menu, so alternatives should exclude each other (boot refuses one after `@view`, which every row shows). A place no row on the page uses takes no room. Buttons are text by default; `.with_icons()` adds each one's icon and `.icons_only()` shows the icon alone, named by its label on hover and to screen readers. `@edit` draws a pencil, `@view` an eye, a record link a link (an arrow out for one that leaves the panel), and an action the icon it names (`#[backroom::action(icon = "send")]`, one of `backroom::row_buttons::ACTION_ICONS`; boot refuses any other); a button for an action that names none shows its label, and its menu item keeps the bolt. When the buttons would make the list scroll sideways, a pointer that hovers sees them only on the hovered or focused row, beside a pinned "⋯"; a touch screen lists them first in the menu, as the list does below `40rem`. A row menu that would only say View (a click on the row already does) isn't shown.
- **`instant`** runs on one click on a record (a row button, a menu item, the record page) with an idempotency key and the row's version, and refreshes the row: its button stays busy until the refreshed row is on screen, and the success toast comes with it. A selection still opens the dialog with its count. Boot refuses it on a destructive action and on one with inputs, a confirmation, a preview, a prefill or a secret. **`sheet`** opens an action's form in a side sheet.
- **`.editable_on_index()`** edits a bool, an enum of up to 6 values, or an integer with up to 6 `.choices(..)` in its cell through the ordinary update (one column, `If-Match`), for people who may update that field; a refused write puts the cell back and says why. Boot refuses it on read-only, server-filled, derived or conditional fields, a condition's controller, the title, and a field the list doesn't show.
- **`.color()`** stores `#rrggbb` (`422 rule.color` otherwise, on REST, MCP, the CLI and imports) and shows a swatch beside the code; the form has a color picker beside the code.

## Transitions

To let an action move a stored value, register it in `actions()` as usual and bind it in
`options()`. For example, an order awaiting payment can move to paid.

```rust
fn options(o: &mut Options<Self>) {
    o.transitions(Order::status, |t| {
        t.action(approve_orders).from([OrderStatus::Pending]).to(OrderStatus::Paid);
    });
}
```

Set `f.field(Order::status).read_only_on_update()` in `fields()` so creation can set the
initial state. For a server-chosen initial state, use `read_only().set_on_create(..)`.
Every registration of the table must protect the column. Replace the manual update in
`approve_orders` above with `Ok(ActionResponse::updated(orders.len() as u64, orders.len() as u64))`.
Remove its `can_run(is_pending, Order::status)` check. The declaration supplies that check and
a preview, and any additional `can_run` sees only its own columns after the state check passes.

Each action has one destination. Give `from` several values to allow several starting states.
For a nullable assignee, bind `t.action(claim).from_null().to_actor()` and
`t.action(release).from_actor().to_null()` inside `o.transitions(Ticket::assignee_id, |t| { … })`.
The key belongs to the requester, including the owner of a delegated agent. A caller without
a usable user key cannot claim or release. A requester must be able to read the column.

Backroom locks and checks the records, takes the tenant snapshot, then updates each key only
if the column still matches a source. The direct or approved action body runs in that
transaction and sees the new state. Its targets stay pinned to the checked keys even when
the new state takes them out of scope. An error rolls back both the move and the body's
database writes. Raw SQL, model hooks and action bodies can bypass field protections.
Keep writes to the bound column out of them.

A record already outside the allowed states fails the action check. If a conditional update
then misses, the default `fail_all` rolls back all the moves, skips the body and returns a
completed reply with `updated: 0` and the target count in `total`. For one key, `status` holds
the current value when visible, otherwise null. With `skip_and_report`, the body gets the
keys that moved and the missed keys appear as refused in the outcomes.

A queued transition must process each target through `chunk.run(..)` or `chunk.apply(..)`,
or through `One::run` or `One::apply` for one record. Calling `models()` only reads a
snapshot. If a successful run leaves targets outside these checked writes, the worker
logs a warning with the action, run ID and count.
The worker also warns when the body deliberately omits targets, for example by passing
only successful external results to `Chunk::apply` or returning `Ok` early after a
cancellation request. The omitted rows keep their previous values.

Under either refusal policy each chunk skips missed keys, runs the
callback only for moved rows and commits the moves, work and progress together. A failed
later chunk leaves earlier commits in place. Check pending work with
`backroom:preflight --strict` before changing a binding.

## Actions with Form Inputs & Dynamic Options

Define an input struct deriving `serde::Deserialize` and `schemars::JsonSchema`. Use `LongText` for multi-line text areas, `Code` for monospace ones (agents see strings) and `options(field = loader_fn)` for dynamic dropdowns.

- Option loaders return `backroom::Result<Vec<Choice>>` (`Choice::new(value, label)`).
- Fields using `options(...)` must be `String`, `Option<String>`, or `Vec<String>` (parse numeric IDs inside the handler).
- For input validation errors, return `Err(BackroomError::invalid_field("field", "message"))`.

```rust
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct AssignInput {
    pub owner: String,
    pub note: LongText,
}

async fn assignable_staff(_ctx: &AdminContext) -> backroom::Result<Vec<Choice>> {
    let users = User::query().order_by(User::name.asc()).get().await?;
    Ok(users.into_iter().map(|u| Choice::new(u.id.to_string(), u.name)).collect())
}

#[backroom::action(
    mutating,
    roles("admin", "support"),
    button = "Assign",
    show(bulk, row, detail),
    options(owner = assignable_staff)
)]
pub async fn assign_tickets(
    tickets: Targets<Ticket>,
    input: AssignInput,
) -> backroom::Result<ActionResponse> {
    let owner_id: i64 = input
        .owner
        .parse()
        .map_err(|_| BackroomError::invalid_field("owner", "Invalid user selection."))?;
    let note = input.note.trim();
    if note.is_empty() {
        return Err(BackroomError::invalid_field("note", "A note is required."));
    }
    // ... update models with `owner_id` and `note` ...
    Ok(ActionResponse::message("Assigned."))
}
```

## Inputs as Parameters

Instead of an input struct, a handler can take its inputs one by one, each marked `#[input]`:

```rust
#[backroom::action(mutating, roles("admin"), button = "Cancel", show(detail))]
pub async fn cancel_order(
    order: One<Order>,
    #[input(help = "The warehouse sees it on the order.", long_text)] reason: String,
    #[input(label = "Notify the customer")] notify: Option<bool>,
) -> backroom::Result<ActionResponse> { todo!() }
```

`#[input]` takes `label = ".."`, `help = ".."`, `long_text` (a multi-line box for a `String`), `upload = ActionUpload::..` (an upload input) and `element = "tag"` (your own Custom Element as the control, see `extensions.md`). A handler may also take `ctx: &AdminContext`, `progress: Progress` (queued actions) and `call: CallKey` (see below), in any order. `laravel::numeric::Decimal` has no `JsonSchema`, so decimal inputs take a `String` and parse it (`price.trim().parse::<Decimal>()`, returning `BackroomError::invalid_field("price", "..")` on invalid input).

## File Uploads

An input of type `Upload` (one file) or `Vec<Upload>` (several) is a file. Declare what it accepts with `uploads(input = ActionUpload::..)` (or `#[input(upload = ..)]`):

```rust
pub fn price_list() -> ActionUpload {
    ActionUpload::new([Accept::text(["csv"]), Accept::ZIP]).max_size(5 * MiB)
}

#[backroom::action(standalone, mutating, roles("admin", "ops"), uploads(file = price_list()))]
pub async fn import_prices(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?; // or `file.open(ctx)` (a stream), `file.temp_file(ctx)`
    // ... `file.name()`, `file.content_type()`, `file.size()` ...
    Ok(ActionResponse::message(format!("Imported {}.", file.name())))
}
```

- `Accept::IMAGES`, `Accept::PDF`, `Accept::ZIP`, `Accept::XLSX`, `Accept::text(["csv", "txt"])`; `ActionUpload::image()` is images only.
- `.max_size(bytes)`, `.max_files(n)` / `.min_files(n)` (for `Vec<Upload>`), `.disk("name")`, `.directory("path")`.
- The file is read only while the action's body runs; it is checked (type sniffed, size) before the body starts.
- Over HTTP, send the file first: `POST /uploads` (multipart, in this order: `resource` (the action's resource slug, or `page.<id>` for a page action), `field` (`@<action>.<input>`, such as `@import_prices.file`), then the file part `file`). The reply's `{ "upload": "upl_…" }` object is the input's value in the action's `input`. Over MCP, `uploads_create` does the same.
- Panel limits are set with `BackroomPanel::uploads(|u| u.per_hour(..).max_artifact_size(..))`.
- [Action files](files-and-imports.md#action-files) has who may upload, how long a file is kept, and what an approver sees of it.

## Files an Action Returns (Artifacts)

An action can hand back a file: stage it with `ctx.stage_artifact(name, content_type, bytes)` (or `stage_artifact_stream` for a stream of chunks) and return it with `.artifact(staged)`:

```rust
#[backroom::action(read_only, roles("admin", "ops"), standalone(Order), button = "Export to spreadsheet")]
pub async fn export_spreadsheet(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    let workbook: Vec<u8> = build_workbook().await?;
    let staged = ctx
        .stage_artifact("orders.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", workbook)
        .await?;
    Ok(ActionResponse::message("Exported.").artifact(staged))
}
```

The kernel stores the file only after the action's work committed. The reply's `result.download` is `{ name, url }`. The link works only for whoever ran the action, until the artifact expires (`artifact_ttl`, default 7 days; size limit `max_artifact_size`, default 50 MiB; private disk `artifact_disk`). `backroom:prune` removes expired ones. The routes are `GET /artifacts/{id}` for a direct run, `GET /runs/{id}/artifact` for a queued run, and `GET /approvals/{id}/artifact` for an approved one. [Artifacts](files-and-imports.md#artifacts) says when it is stored and what happens when that fails.

## What an approver sees

Approvals read like an inbox. Add `preview(plan, Article::status, Article::published_at)` to a gated action and the approver sees "Status: In review → Published" for each target (`plan` gets only those columns and returns the planned values; anyone who can't read them sees the request without them). Waiting and History views, `j`/`k`/`a`/`r` shortcuts, and plain-word outcomes ("Rejected by Ada: …", "Didn't run: expired") come with it. Beside it they read the requester's `reason`, when one was sent, and which fields changed since the request was made. Whoever asked can take a waiting request back with **Withdraw request** (see [Agents that act for a person](agents-and-cli.md#agents-that-act-for-a-person) for the API, MCP and the CLI); it ends `withdrawn`. Requests nobody decided in time expire: `backroom:prune` (or `approvals::expire_overdue()`) marks them and writes an audit row for each, as the `system` actor with the outcome `expired`. The audit log also records exports and token mints and revocations, from the SPA, the API, and the console. It reads as sentences ("moderator-agent asked to run Publish on Hello, backroom") grouped by day, with filters for actor, actor kind, outcome, surface, trace, token, and dates, and the dashboard's agent and refusal counts link to them.

## Background Runs (`queued`)

`queued` runs the action on a laravel queue worker instead of in the request. The request answers `202` with the run (`Location: …/runs/{id}`, `Retry-After`), and `GET /runs/{id}` follows it. The status is one of `queued`, `running`, `succeeded`, `failed`, `cancelled`, `denied` or `stale`. The last five are terminal, and a `succeeded` run can still report per-record failures in its counts.

Add `queued` and an action runs in a queue worker instead of the request, as its requester, with progress and a cancel button:

```rust
#[derive(Default, serde::Deserialize, schemars::JsonSchema)]
pub struct RescrapeInput {
    /// Re-download the images too.
    #[serde(default)]
    pub images: bool,
}

/// Re-scrapes each product's supplier page.
#[backroom::action(mutating, roles("admin", "ops"), queued(queue = "scrapers", timeout = "15m"), show(bulk, row, detail))]
pub async fn rescrape(products: Targets<Product>, input: RescrapeInput, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(products.len());
    for chunk in products.chunks(25) {
        // Phase 1, outside any transaction: read a snapshot and call the supplier.
        let mut scraped = Vec::new();
        for product in chunk.models().await? {
            match supplier::scrape(&product, input.images).await {
                Ok(specs) => scraped.push((product.id, specs)),
                Err(error) => progress.failed(product.id, error.to_string()),
            }
        }
        // Phase 2, one short checked transaction: re-check each target, then write its result.
        chunk
            .apply(scraped, async |product: Product, specs: Value| {
                Product::query().filter(Product::id.eq(product.id)).update().specs(Some(specs)).await
            })
            .await?;
        progress.checkpoint().await?; // stops on cancel, timeout, a revoked token, or lost ownership
    }
    Ok(ActionResponse::message("Rescraped.").view(progress.summary()))
}
```

The request answers `202 {"status": "queued", "run_id"}`. The run row commits with the request, so a run is never lost: a reconciler re-sends a push that went missing and fails a run whose worker died, and any delivery runs it at most once. `queued` alone means the default connection and queue and a 10-minute timeout; `start_within` (default 1 h) is how long a run may wait for a worker before it ends `failed (not_started)`. At start the worker re-checks the requester as they are now (a revoked token or a lost role ends the run `denied`), and a run the reconciler has already ended never starts its body. Only `chunk.apply` and `chunk.run` write targets: each is one transaction that checks the run is still live, re-authorizes, and reloads the chunk under lock and the live scope before it calls your closure, once. It records the rows that passed `done` and the others `skipped` itself (don't `advance` for them), and a chunk's progress counts only once its transaction commits. `models()` in a queued body is an unlocked snapshot for reading and external calls; on all matching records it still re-applies the query. Queued `mutating` actions need a model store.

- **Side effects are the body's.** backroom's transactions can't cover a supplier's API. A cancel, a timeout, a lost worker or a target skipped in phase 2 stops a run after earlier calls took effect, and a phase-1 call isn't undone; the run reports exactly what it committed. Make external calls idempotent with a stable request key (`CallKey::stable(purpose)`, below), so a repeat can't act twice.
- **Blocking work goes in `laravel::task::spawn_blocking`.** A body that blocks its thread for over a minute starves the heartbeat and looks like a dead worker (`failed (worker_lost)`).
- **Database-only loops.** `targets.for_each_chunk(200, &progress, async |rows: Vec<Order>| archive(rows).await)` sets the total, runs each chunk in its own checked transaction (`chunk.run`) and checkpoints after each, returning the summed count. A closure that captures state (the input, say) returns an `async move` block with its own copy: `|rows| { let note = note.clone(); async move { .. } }`. Work that calls out keeps the two phases above.
- **One action on several models.** `#[backroom::action]` takes type parameters (`pub async fn archive<M>(records: Targets<M>, progress: Progress) where M: Archivable`), and each resource registers its instance with `actions![archive::<Self>()]`. `can_run(archivable::<M>, M::ARCHIVED_AT)` and the other paths may name the parameter.
- **No worker, no run.** Without a worker a run stays queued ("Waiting for a worker" after 30 s) until `start_within` fails it ("Nothing ran."). The `sync` connection runs it inline right after the request commits (development and tests); boot refuses `discard`.

`BackroomPanel::max_active_runs(n)` (default 20) caps each requester's queued and running runs (`429 too_many_runs`). An action that needs approval runs in the background once approved: the approval ends `approved` with a `run_id`, and an edit to a target before the decision makes it `stale` instead (on all matching records, or with `on_refusal = skip_and_report`, an edited target is skipped and the others run). An approval requested before its action became `queued` can't be handed off: it ends `failed`, and the requester asks again.

- `queued` takes `queue = ".."`, `connection = ".."`, `timeout = "15m"` (1 s – 24 h) and `start_within = "1h"` (5 min – 24 h).
- `Progress`: `.total(n)`, `.advance(n)`, `.done(id)`, `.failed(id, reason)`, `.note(text)`, `.checkpoint().await?`, `.summary()`.
- The `backroom.runs` tick (every 15 seconds in each server and worker, or `backroom:runs:reconcile`) pushes a lost run again and ends one whose worker stopped. [Deployment & Recovery](deployment.md#3-recovery-checklist) says what to check before running a partly done action again.

## Runs

Every surface follows runs: the SPA's header counts your active runs and `/runs` lists them, with a page per run (live progress, Cancel, failed targets, the result); the API has `GET /runs?scope=mine|visible&status=active|done|<status>`, `GET /runs/{id}` and `POST /runs/{id}/cancel`; MCP has `runs_get` (`wait_seconds` up to 25 waits for a change), `runs_list` and `runs_cancel`; the CLI has `backroom runs list|get|cancel`; code has `acting.runs()`. Cancelling is cooperative: the body stops at its next checkpoint or chunk. `backroom run products rescrape --target 1 --wait` follows a run to its end and exits 0 when it succeeded cleanly, 4 when it succeeded with failed or skipped targets, 5 when it failed, was denied, went stale or was cancelled, and 6 at once for a pending approval.

A run's requester, human admins, and (for a run an approval started) people holding one of its approver roles see its status and counts, and only the target IDs inside their own scope. Its stored output (the result, a download, notes, failure reasons, error messages) goes only to its requester, while they can still run the action on every target. Approvals follow the same rules: the approve reply carries no result and says only that it failed (with its code), a failed approval's message is the requester's alone (in `GET /approvals/{id}`), and an approver sees the IDs and refusal details only of records it can see itself. **Agents and services see only their own runs and approvals**, even an agent in `admin_roles`.

An `idempotency_key` (1–128 characters) makes any run safe to retry. One key ledger holds what each keyed request did, and a retry of the same request with the same key answers from it, even after the action's policy changed:

- A request that went to approval or to the queue replays its receipt. The approval answers `202` while it's pending and `200` once decided, with the run it handed off to if you may see that run. A queued request answers `202` with the same run as it is now.
- A direct action that completed answers `409 already_ran` and doesn't run again. When nobody can tell whether it took (its body failed on a connection whose rollback can't be confirmed, or its commit failed), it answers `409 outcome_unknown`, and doesn't run again either.

The same key with a different request is `409`. `backroom:prune` keeps the keys of pending approvals, of approved ones whose run is still going, and of active runs.

## Secrets (`reveals`)

An action declared `reveals` hands a person a secret, once:

```rust
#[backroom::action(mutating, roles("admin"), reveals, confirm = "Rotate this supplier's portal key?")]
pub async fn rotate_key(supplier: One<Supplier>, call: CallKey) -> backroom::Result<ActionResponse> {
    // The portal deduplicates on the request key: a repeat gets the same key, not a second rotation.
    let key = portal::rotate(supplier.key(), &call.stable("rotate-key")).await?;
    Ok(ActionResponse::message("Rotated.").reveal(Secret::new("Portal API key", key).note("It isn't shown again.")))
}
```

Such an action can't be `queued` or take uploads (a compile error). It runs only when a person calls it directly: agents, approval-gated calls and queued actions are refused before the body runs (and don't see the action, in forms, record reads or MCP tools). To run, not to dry-run, it needs an `idempotency_key` (the SPA and the CLI make one), and it commits a reservation just before the body, so a repeat answers `409 already_ran`, or `409 outcome_unknown` when the first attempt's fate is unclear, and never runs again. The secret is never stored, audited or logged, and the reply is `Cache-Control: private, no-store` (as is every MCP reply). A lost reply loses the secret: check the provider, then run the action again with a new key. `CallKey::stable(purpose)` is the same for every attempt of one request, so pass it to providers that deduplicate.

## Return Values

Return `backroom::Result<ActionResponse>` (or `backroom::Result<Value>`):
- `ActionResponse::message("...")` — toast/message
- `.with_data(json!({ ... }))` — structured JSON payload returned under `result` in a completed HTTP action response
- `.visit(...)` / `.visit_list::<Order>(field(Order::status).eq(OrderStatus::Pending))` / `.open(Link::external(...))` (shown only to the requester and the approver who ran it) / `.download(...)` / `.view(card)`
- `.artifact(staged)` — a file the caller downloads (see Files an Action Returns)
- `.reveal(Secret::new(label, value))` — a secret shown once (needs `reveals`)

`ActionResponse::view(..)` answers with a card (`TableData`, `KeyValueData`, `ValueCard`, `ChartData`, `ProgressCard`) instead of a toast; `.record("Product", "products")` cells show each viewer only the records they may open. A view is stored typed and read back through a checked decoder that shows "This result can't be displayed." rather than guess.

## Attribute Reference

- `read_only`, `mutating` or `destructive` — the side effect (give one; `mutating` and `destructive` are audited; a `standard` agent's `destructive` call waits for the person it acts for)
- `roles("admin", "support")` — roles allowed to invoke the action (also requires `Ops::ACTIONS` in the resource policy)
- `label = "Approve Orders"` — display title and menu/toolbar label (defaults to the humanized function name)
- `button = "Approve"`, `confirm = "Are you sure?"`, `primary` — confirmation dialog submit button label, prompt text, and primary styling
- `show(bulk, row, detail)` — where the SPA surfaces the button. Add `view("name")` inside `show` to restrict its display to a preset list.
- `standalone(Model)` — runs without target records (from the list overflow menu)
- bare `standalone` — a model-free action, for a page's `.actions(..)` (run with the slug `page.<id>`)
- `max_targets = 1000` — max records per request (`1..=1,000`, default `100`; values above `100` also enable "all matching" when paired with a queued action). For filtered CSV/JSONL exports of a list, use the built-in resource export (see `resources-and-fields.md`) rather than a custom action.
- `revision = 2` — what the body means (default `1`; `0` is refused). Bump it when the body comes to do something else for the same request (other columns, other rows, other values) and a pending approval or queued run shouldn't inherit the new meaning: work requested under the old revision ends `stale` (`contract_changed`) and its requester asks again. Don't bump it for refactors or fixes that keep the meaning. A hand-written `Action` overrides `fn revision(&self) -> u32`.
- `can_run(guard_fn, Col1, Col2)` — per-row guard returning `Option<Refusal>` (or `Option<String>`): `None` = allowed, `Some(reason)` = refused with `403` and the reason. The list and the record page show a refused action disabled, with the reason.
- `can_run_if(pred_fn, Col1, ..)` — a yes/no guard, `fn(&AdminContext, &Row) -> bool`; `false` refuses with the kernel's "This action isn't available for this record."
- `hide_when_refused` — leave a refused action out of menus and buttons instead of showing it disabled
- `instant` — one click on a record runs it with no dialog (a selection still opens the dialog); boot refuses it on a destructive action and on one with inputs, `confirm`, `preview`, `prefill` or `reveals`
- `sheet` — its form slides in from the side instead of opening in the centered dialog
- `preview(plan_fn, Col1, ..)` — a dry run shows what the action would set on each record (the columns it sets)
- `options(input_field = async_loader)` — dynamic choices (`Vec<Choice>`) for a `String`, `Option<String>`, or `Vec<String>` input field
- `uploads(input = ActionUpload::..)` — what a file input accepts (see File Uploads)
- `elements(input = "tag")` — your own Custom Element as an input's control
- `visible_when(input, When::input("mode").eq("full"))` — show an input only when the condition holds (one per input; combine with `.and(..)` / `.or(..)`)
- `default_all(input, ..)` — a multi-choice input starts with every option picked
- `queued` / `queued(queue = "..", connection = "..", timeout = "15m", start_within = "1h")` — run in the background (see Background Runs)
- `reveals` — the action may return a `Secret` (see Secrets)
- `human_only` — only people may run it. Without it, agents and services that hold one of its roles may too, a `standalone` page action included
- `approval(by("admin"), ttl = "1h")` — require human approval before executing; whoever asks may give a reason, which the approver reads beside the action's label and description, so the action needs no "note" input of its own (also sets `may_require_approval()`, so the panel shows its Approvals link; a hand-written `Action` overriding `approval()` should override `may_require_approval()` to return `true` as well)

## All matching, dry runs, and computed options

`max_targets = 1_000` (above 100, queued actions only) lets an action run on every record that matches a list query: "Select all matching" in the SPA, `target_query` on the API and MCP, `backroom run orders archive --all --view refunded`. The query is validated like a list, resolved under the requester's scope, and checked again for every chunk; targets that no longer match or that `can_run` refuses are skipped and counted.

A dry run says what a request would do without doing it: `POST /resources/{slug}/actions/{name}/dry-run` with the run's body, `dry_run: true` on MCP action tools, `--dry-run` on the CLI, `acting.dry_run(..)`. It answers the matched and runnable counts, the first titles, the skips, whether the request would wait for approval or run in the background, and the `preview` changes. It goes through the run's own checks, with nothing audited, written or locked, and ignores `idempotency_key`. A standalone action has no targets, so its dry run checks only who may run it and its input. The SPA runs one before "all matching" and before an action that previews. **`preview`, `can_run` and option providers must be free of side effects**: dry runs, forms and the inbox call them speculatively.

**Previewing a save.** Create and edit forms have **Preview changes** beside Save: it dry-runs the save (`POST /resources/{slug}/dry-run`, `PATCH /resources/{slug}/records/{id}/dry-run`), so `before_save` runs in a transaction that rolls back, and shows each change from → to, which values the server or a hook will set, and the inline rows added, changed and removed, with the relations' titles. The reply's field changes carry `origin` (`"server"` or `"derived"`) and an inline change its `rows`, on every surface. The preview is advisory: validation and the final checks run on Save. `o.preview_changes(false)` hides the button for a resource.

`options(parser = active_parsers)` gives a `String` or `i64` input (or a `Vec` of either, on an input struct or an `#[input]` parameter) a list computed per request, `async fn active_parsers(ctx: &AdminContext) -> backroom::Result<Vec<Choice>>`; the kernel refuses any other value at request, approval and run start. `Choice::new(7_i64, "Seven")` offers an integer, which an integer input compares by value (`"7"` isn't `7`); a provider whose values don't match the input's type is a `500` naming the input. Forms show a select, agents call `{resource}_options` with `action` and `input`, and the CLI has `backroom options products --action reparse --input parser`.

`options_from::<Supplier>(field(Supplier::active).eq(true))` is a ready provider over another resource's records: each choice sends the record's key and shows its title, ordered by title, read as the caller lists that resource (its scope, its base query, no trashed rows). A caller who can't list it, or read its key or title, gets `403` and can't submit the input; more than 200 matches is a `500` naming the model (narrow the clause; a warning is logged from 180).

```rust
#[backroom::action(mutating, roles("admin"),
    options(supplier = options_from::<Supplier>(field(Supplier::archived_at).is_null())))]
async fn reassign(orders: Targets<Order>, #[input] supplier: i64,
    #[input(long_text, label = "Why")] reason: String) -> backroom::Result<ActionResponse> { todo!() }
```

`#[input(long_text)]` makes a `String` parameter a multi-line text box (as `LongText` does on an input struct). `prefill = suggest_refund` lets an action on records suggest its input from the one record a person opened it on: `async fn suggest_refund(ctx: &AdminContext, order: Picked<'_, Order>) -> backroom::Result<Prefill>`, returning `Prefill::new().set("amount", ..)` (or `Prefill::of(&input)`). `order` holds only the columns the caller reads; the form starts from the values and the person still submits them. `GET /resources/{slug}/actions/{name}/prefill/{id}` answers them behind the action's own checks (`403` when its `can_run` refuses the record, `404` outside the caller's scope), `{resource}_prefill` gives them to agents, and a value outside the input's schema (an unknown name, a wrong type, an upload) is a `500` naming it. A prefill must read, not write. `ActionResponse::updated(n, total)` reports "Updated 3 of 5." with a warning tone when some were left alone.

Small inputs can be the function's own parameters: `async fn hold(orders: Targets<Order>, #[input] reason: String, #[input(label = "Notify the customer", help = "Sends the reason by email.")] notify: Option<bool>)` builds the same input schema an `input` struct would. `visible_when(detail, When::input("mode").eq("full"))` shows an input only while another holds a value (the kernel refuses it otherwise, and a hidden input that isn't optional is a boot error); its description says when it applies. `default_all(regions)` starts a computed multi-select with every offered value (an explicit `[]` stays empty). An enum input whose variants have doc comments shows them: radio buttons up to six variants, else a select with the chosen variant's description; a `bool` input's description sits under its control.
