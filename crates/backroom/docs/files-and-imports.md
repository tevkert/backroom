# Files & Imports

Files on a record, files an action takes or returns, and importing a CSV or JSONL file.

## Files and images

A nullable string column becomes a file field with `.image()` (PNG, JPEG, GIF, WebP) or `.file([Accept::PDF, Accept::text(["csv"])])` (also `Accept::ZIP` and `Accept::XLSX`: both always download, never render, and backroom never unpacks them; an `.xlsx` must hold `[Content_Types].xml` and an `xl/` entry, and is refused with ZIP64 or a macro project), plus `.disk("public")`, `.directory("products")`, `.max_size(5 * MiB)`, `.public()` and `.keep_files()`. Bytes arrive only through single-use upload tokens. `POST /uploads` takes multipart `resource`, then `field`, then `file`; MCP `uploads_create` takes base64 up to `mcp_inline` (1 MiB); and `Acting::upload` serves your own code. A write then sends `{ "upload": token }`, or `null` to clear the field. `WriteBuilder::file(column, &receipt)` does it from code. The token is bound to the actor, the resource and the field, and the write consumes it inside its locked attempt. Every surface reads a file as `{ name, type, size, version, url? }`. The storage key never reaches JSON, MCP, the CLI, audit rows or exports.

- **Disks.** Fields use `.disk(..)`, else `BackroomPanel::uploads(|u| u.disk(..))`, else laravel's default disk. backroom manages the keys under one namespace (`backroom/` by default, `u.namespace(..)`) and records each one in the `backroom_uploads` ledger. A replaced, cleared or deleted file is let go and swept after `u.discard_after(..)` (24 hours by default; unused uploads expire after `u.ttl(..)`), unless the field says `.keep_files()`.
- **Serving.** `GET /resources/{slug}/records/{id}/files/{field}` (and the page section's route) authorizes like a record read and answers one uniform `404` for every refusal. A gated file is served `private, no-store`, and only managed images are served inline. `.public()` is for images on a disk with a public origin (laravel's `public` disk, mounted at `/storage`): the reply then carries the store's own URL, which can't be revoked. A gated field needs a private destination: a local root apart from every public or mounted root, or a remote disk you declare private with `u.private_remote("s3")`. That declaration is a deployment contract: the bucket isn't publicly readable and no CDN serves it.
- **S3.** Enable the crate's `s3` feature, which forwards laravel's.
- **Sweeping.** The hourly `backroom.files` tick sweeps expired uploads, let-go files and abandoned writes. It runs inside every `serve` process and `queue:work` worker, so a deployment with either needs nothing more; one with neither runs `backroom:files:sweep` on a schedule ([Deployment & Recovery](deployment.md#1-what-runs-by-itself)). `backroom:files:sweep` also runs a sweep now.
- **Stale destinations.** The ledger fingerprints each disk's destination. When a disk is pointed somewhere else, or the namespace is renamed, while live rows remain, boot refuses until you move them. `backroom:files:status` lists them with their counts. `u.allow_stale_destinations()` boots anyway; those rows are then never consumed, swept or served.
- **Limits.** Uploads have per-hour byte quotas (`u.per_hour(..)`: 1 GiB a person; `u.agents_per_hour(..)`: 100 MiB an agent or service), per-process and per-actor ingress slots, and a bounded storage write (`u.timeout(..)`, 10 minutes by default). A `413`, a `429` or a `503` names which limit refused the upload.
- **The residual risk.** A storage write that outlives its bound can't be cancelled at the store. backroom records its tombstone and sweeps the object if it appears later, within the tombstone's horizon (`u.horizon(..)`, 24 hours by default). After that horizon, such an object stays an orphan until you clear it.
- **Stored name and size.** `f.field(Document::file).file([Accept::PDF]).store_original_name(Document::file_name).store_size(Document::file_size)` keeps each upload's original name (its last path segment, control characters removed, cut to 255 characters or the tightest `max_length` rule the write applies, keeping the extension; a column narrower than 255 needs that rule) and its size in bytes in the model's own columns, for lists, sorts and your own queries. backroom sets them on every write that attaches, replaces or clears the file, a dry run included; a client can't, and a `before_save` hook that changes them fails the write. Whoever can't read the file can't read, sort or filter by them either, nor read a computed field over them, and `.redact()` on the file redacts them in the audit. The resource that binds them owns the file's column and both of theirs: any other resource over the same table leaves all three out (it doesn't show, list, sort, filter, search, export, import, write or log them), and boot refuses one that names any of them, naming both resources. Tables match by bare name (whatever the connection, schema, quoting or case) and columns in any case. A hard or force delete through another resource over the table is refused with `409` (delete through the owner, which lets its upload go) unless the owner keeps its files (`.keep_files()`). Boot also checks that the size column holds `max_size`, that both columns are nullable unless every create attaches the file (required, with no default and no condition), and that only `max_length` rules sit on the name column and none on the size column.
- **CLI.** `backroom upload <resource> <field> <path>` prints the token. `backroom create|update … --file field=path` uploads first, then writes. `backroom download <resource> <id> <field>` saves the file under the server's name. Uploads and downloads have a one-hour request timeout.

## Action files

An action takes files as `Upload` (or `Option<Upload>`, `Vec<Upload>`, `Option<Vec<Upload>>`) inputs, each declared with what it accepts:

```rust
#[backroom::action(mutating, roles("admin"), standalone(Product), uploads(file = ActionUpload::new([Accept::text(["csv"]), Accept::ZIP]).max_size(5 * MiB)))]
async fn import_prices(ctx: &AdminContext, #[input] file: Upload) -> backroom::Result<ActionResponse> {
    let bytes = file.bytes(ctx).await?; // or `open` (a stream), `temp_file` (seekable, for a zip reader)
    todo!() // read the prices, update the products
}
```

`#[input(upload = expr)]` declares one parameter in place; a list takes `.max_files(n)` (20 by default) and `.min_files(n)`. Every upload property needs its declaration and the reverse, checked at boot with the names, the destination and the inline groups' (which must declare equal inputs).

- **The flow.** Upload each file to the field `@<action>.<input>` (`POST /uploads`, MCP `uploads_create`, `Acting::upload`, `backroom upload`), then send `{ "upload": token }` in that input (a list of them for a list). The token is bound to the actor, the resource, the action and the input. The SPA uploads the chosen files when you submit (a dry run included) and keeps their tokens until a request uses them. `backroom run … --file input=path` does both steps; repeat it for a list.
- **Who may upload.** Whoever may run the action. A read-only actor can't, and someone viewing as another person can't for an action that would wait for approval, run queued, or show a secret.
- **The lifecycle.** The request that runs the action consumes the tokens inside its transaction: an immediate run, an approval request or a queued run. A dry run only checks them, and a token used elsewhere or expired is `422 rule.upload_lost` on its input. A run that fails and rolls back returns its tokens, so a retry needs no new upload. The files stay with the approval or the run until it ends (executed, rejected, withdrawn, expired, stale, failed, cancelled…), then the sweeper removes them. An approver downloads a pending request's files from its detail (`download_url`, `GET /approvals/{id}/inputs/{file_id}`); every other view shows `{ name, type, size }` only.
- **In the body.** `Upload::name()`, `content_type()` and `size()` are always there; the bytes only while the action runs, for that action.

## Artifacts

An action can hand back a file it makes, such as an export, which backroom stores and serves for a while:

```rust
let staged = ctx.stage_artifact("orders.xlsx", backroom::files::XLSX_TYPE, bytes).await?; // or `stage_artifact_stream`
Ok(ActionResponse::message("Exported.").artifact(staged))
```

- **Staging.** The bytes go to a local temporary file, up to `u.max_artifact_size(..)` (50 MiB by default). They are stored only after the action's transaction commits, charged to the requester's hourly upload quota, on `u.artifact_disk(..)` or the panel's upload disk. A failed or refused action leaves nothing.
- **Downloads.** The reply, the run and the approval's result carry `artifact: { name, type, size }` and a `download` link: `GET /runs/{id}/artifact`, `/approvals/{id}/artifact` or `/artifacts/{id}`. Only the person who asked for it may fetch it (viewing as the same person, if they were), while they may still see its output, until `u.artifact_ttl(..)` (7 days by default). The file always downloads (`application/octet-stream`). MCP gets a grant link when the panel has one, else the API path (for a token not bound to the MCP mount). `backroom artifact run|approval|artifact <id>` saves it.
- **When storing fails.** An immediate action's work stands and its reply has no link. A queued run fails with `artifact_unavailable`.

## Imports

A resource can take rows from a CSV or JSONL file, checked first and committed second, each row a create or update through the same kernel as a single write:

```rust
fn options(o: &mut Options<Self>) {
    o.import(|i| {
        i.modes(ImportModes::CREATE | ImportModes::UPSERT) // default: create only
            .alias(Order::number, ["Order #"])
            .match_on(Order::number)                       // a filterable field with `rules![unique]`, or the key
            .roles(["admin"])
            .approval_above(500, ["admin"])                // a commit writing more rows waits for an admin
            .agents_max_rows(200)                          // an agent's file: 1,000 rows by default
            .after_import(digest);                         // once, after the commit, with its summary
    });
}
```

- **Start with a template.** Choose Import… on the resource list, select an allowed mode and download a CSV header. The API offers the same file at `GET /resources/{slug}/import-template?mode=update` (or `create` or `upsert`). Check the file, review how headers mapped to columns and inspect sample changes before committing. You can reopen the check from Runs.
- **Update exported rows.** Choose Export for re-import or add `with_version=1` to a CSV or JSONL export. Include the match column. Keep each row's `_version` while editing. A stale version rejects even an otherwise unchanged row. In an upsert, a versioned row whose match disappeared gets `record_changed`. Leave the version blank for a new row.
- **Use readable identifiers.** The demo orders accept `Order #` for `number`. With `.resolve(Order::product_id, Product::sku).alias("product_id.sku", ["Product SKU"])`, either `product_id.sku` or `Product SKU` looks up a product within the requester's eligible records. Keep using `product_id` for raw keys. Supply just one spelling per column in a CSV header or JSONL object. Explicit `columns` mappings take precedence. A missing or ambiguous value appears under `product_id.sku` in the errors file.
- **Two actions.** `@import_check` ("Import…" in the list's header) reads the uploaded file without writing anything and stores a report: how many rows it would create, update or leave unchanged, the invalid ones with why, the ignored columns, a sample of the changes, and whether the commit needs approval. `@import` takes `{ "check": "<the check's run id>" }` and commits that file, in chunks of `chunk(n)` rows (100 by default), until the check's `check_ttl` (24 hours). Both run queued. A file changed since its check, or a check already committed, is refused; one import per resource runs at a time (`409 import.busy`).
- **Rules and policies.** A row is authorized as the single write it is, through `Op::Create` / `Op::Update`, the fields the actor may write, the rules, `validate` and `before_save`; the import's own `roles` and the policy's `Op::Create` / `Op::Update` decide who may import, never `Op::Action("@import")`. A row that fails is skipped and listed in the run's errors file (`GET /runs/{id}/artifact`, in the file's own format); `max_errors` and `max_denied` stop a run that keeps failing. The check's counts are optimistic for an actor with a write scope: its dry run stops before the scope is checked on the new row, so a create outside the scope counts as a create in the check and is `denied` in the commit.
- **Hooks.** A row's hooks may run more than once: `before_save` up to four times (the check's dry run, then the commit's chunk, which is retried up to twice after a lock timeout or deadlock), `validate` and `after_create` / `after_update` up to three times (the commit's attempts). Side effects go in `laravel::db::after_commit`. `ctx.write_origin()` is `WriteOrigin::Import { .. }` for an import's rows, so a per-row notice can leave the import to `after_import`.
- **Approval.** With `approval_above(n, roles)`, a commit that would write more than `n` rows waits for one of `roles`. Approvers see the counts, the columns and the file's name and size, not its rows; the run stops `failed (needs_approval)` if the file would write more than was approved.
- **Agents.** An agent that may create or update the resource imports too, through the `{slug}_import_check` and `{slug}_import` MCP tools, with at most `agents_max_rows` rows in a file (1,000 by default, or `max_rows` when that is less). `.human_only()` keeps the import to people. Boot asks for it, or for another column, when the match column or one of the listed `columns` is hidden from agents.
- **Formats.** CSV is RFC 4180 (`,`, `;` or tab), one header row of field names or `columns` mapped to them, typed strictly without locale (`1234.5`, `2026-12-10`, `true`); a JSON field takes JSONL. A record (a CSV row or a JSONL line) holds at most 1 MiB, and a JSONL line at most 100,000 JSON values (`backroom::MAX_JSON_VALUES`, as a request body); a longer one is an invalid row, `too_long`. A cell that starts with `=`, `+`, `-`, `@`, tab or carriage return is written back to an errors file with a leading `'`. Export and import under the same identity and access rules to keep versions comparable.
- **MySQL and MariaDB** need `innodb_rollback_on_timeout = OFF` (the default): with it on, both requests are refused (`422 import.rollback_on_timeout`). Their case-insensitive collations find a record whose match value differs from the cell only in letter case, but an import matches the stored text exactly: that row is `not_found`, and in an unversioned upsert it becomes a create that fails `exists`.
- **The CLI.** `backroom import orders orders.csv --mode upsert` checks the file, prints the report, saves its errors next to the file (`orders.csv.errors.csv`, never over an existing one), asks `Commit 3 rows? [y/N]` (`--yes` doesn't ask, `--check-only` stops there) and follows the commit. `--commit <check run id>` commits an earlier check without a local file, so it saves no errors file: download a commit's rejected rows with `backroom artifact run <commit run id>`. It exits 0 clean, 3 refused, 4 with invalid or rejected rows, 5 when a run ended badly and 6 while the commit waits for approval.
