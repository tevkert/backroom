//! The command line: every subcommand and its arguments.

#![allow(
    rustdoc::broken_intra_doc_links,
    rustdoc::bare_urls,
    reason = "clap prints these doc comments as the help text, so `field[op]` and a bare URL stay literal"
)]

use super::*;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Save a panel connection as a profile.
    Login {
        /// The application's base URL, such as https://app.example.com.
        #[arg(long, required = true)]
        url: Option<String>,
        /// The profile name.
        #[arg(long, default_value = "default")]
        name: String,
        /// Read the token from stdin instead of signing in through the browser.
        #[arg(long, group = "pasted", conflicts_with_all = ["token_prompt", "no_browser"])]
        token_stdin: bool,
        /// Paste a token at a prompt instead of signing in through the browser.
        #[arg(long, group = "pasted", conflicts_with = "no_browser")]
        token_prompt: bool,
        /// Print the sign-in page's address without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Forget a profile, revoking its token when a browser login made it.
    Logout {
        /// The profile (default: the current one).
        #[arg(long)]
        name: Option<String>,
        /// Forget the profile even when its token couldn't be revoked.
        #[arg(long)]
        force: bool,
    },
    /// Manage saved profiles.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Show what the panel holds for you (cached; revalidated with ETags): `--index` for the names
    /// of its resources, pages, actions and views, one part by name, or the whole manifest.
    Schema {
        /// Only this part: a resource slug, a page as `page.<id>` (or its id), `dashboard`,
        /// `endpoints`, `conventions`, or another top-level key.
        part: Option<String>,
        /// Only the names: every resource and page you may see, with its actions, views and metrics.
        #[arg(long, conflicts_with = "part")]
        index: bool,
        /// Ignore the cache.
        #[arg(long)]
        refresh: bool,
    },
    /// List a resource's records, one page at a time. The reply's `page`, `per_page`, `total`
    /// and `has_more` say where you are; ask for the next page with `--page`, or with `--cursor`
    /// when the reply gives one.
    List {
        resource: String,
        /// The page to show, from 1 (default 1).
        #[arg(long)]
        page: Option<u64>,
        /// Continue from a reply's `next_cursor` (from `--json`, or the footer's `--cursor` line).
        #[arg(long, conflicts_with_all = ["page", "widgets", "group_by"])]
        cursor: Option<String>,
        /// Records per page, 1 to 100 (default: the resource's first page size; more is capped
        /// at 100).
        #[arg(long)]
        per_page: Option<u64>,
        /// A sortable field, or `-field` for descending.
        #[arg(long, allow_hyphen_values = true)]
        sort: Option<String>,
        /// Free-text search.
        #[arg(short, long)]
        q: Option<String>,
        /// `name=value` for a named filter, or `field=value` / `field[op]=value` for a field the
        /// schema marks `filterable` (repeatable). Operators: eq, ne, gt, gte, lt, lte, contains,
        /// in (comma-separated values), null (true or false), within (a date in a period: `today`,
        /// `yesterday`, `7d`, `mtd`, `qtd`, `ytd`, `last_month`), and on a many relation has / has_none
        /// (any or none of these comma-separated keys). `{bin} schema <resource>` lists the
        /// filters and fields, and the operators each field takes.
        #[arg(long = "filter")]
        filters: Vec<String>,
        /// Only these fields, comma-separated (the key and the title always come back).
        #[arg(long)]
        fields: Option<String>,
        /// A preset view (none applies unless named).
        #[arg(long)]
        view: Option<String>,
        /// Skip the total (`total` is then null: page with `has_more`).
        #[arg(long)]
        no_count: bool,
        /// Records in trash too (`with`) or only them (`only`).
        #[arg(long, value_parser = ["with", "only"])]
        trashed: Option<String>,
        /// Each row's `version` too, by key, for `run --expect-version` (agents always get them).
        #[arg(long, conflicts_with = "widgets")]
        versions: bool,
        /// Group the rows by a field the list offers (`status`, or a date by `placed_on:month`):
        /// a header line before each run, counted over the whole list when the total is exact.
        #[arg(long, conflicts_with = "widgets")]
        group_by: Option<String>,
        /// The column totals over every row the list selects, when the total is exact.
        #[arg(long, conflicts_with = "widgets")]
        summaries: bool,
        /// The list widgets above the list instead of its rows; the search, filters, view and
        /// trash flags narrow synced ones, and paging, sort, fields and the total don't apply.
        #[arg(long)]
        widgets: bool,
        /// With `--widgets`: `today`, `7d`, `30d`, `mtd`, `qtd`, `ytd` (any `<n>d`), or `all`,
        /// among the ranges a widget offers.
        #[arg(long, requires = "widgets")]
        range: Option<String>,
    },
    /// Export a resource's records to stdout or a file (people stream everything; agents get a
    /// bounded result or an error).
    Export {
        resource: String,
        /// `csv` or `jsonl`.
        #[arg(long, default_value = "csv")]
        format: String,
        /// Free-text search.
        #[arg(short, long)]
        q: Option<String>,
        /// `field=value` or `field[op]=value` (repeatable).
        #[arg(long = "filter")]
        filters: Vec<String>,
        /// A sortable field, or `-field` for descending.
        #[arg(long, allow_hyphen_values = true)]
        sort: Option<String>,
        /// A preset view.
        #[arg(long)]
        view: Option<String>,
        /// Exactly these columns, comma-separated, in this order.
        #[arg(long)]
        fields: Option<String>,
        /// Write to this file instead of stdout.
        #[arg(short, long)]
        output: Option<String>,
        /// Records in trash too (`with`) or only them (`only`).
        #[arg(long, value_parser = ["with", "only"])]
        trashed: Option<String>,
    },
    /// Search every resource you can list.
    Search {
        /// At least 2 characters.
        q: String,
        /// Hits per resource (1–10, default 5).
        #[arg(long)]
        limit: Option<u64>,
    },
    /// Show a resource's metrics (or one of them).
    Metrics {
        resource: String,
        name: Option<String>,
        /// One of the metric's `ranges` (such as `today`, `7d`, `30d`, `mtd`, `qtd`, `ytd` or `all`).
        /// Board filters don't apply here: use `widgets --filter` or `page --filter`.
        #[arg(long)]
        range: Option<String>,
    },
    /// One aggregate over a resource's records: a measure grouped by at most one date and one
    /// other field, over exactly the records `list` returns with the same filters. `{bin} schema
    /// <resource>` shows what you may ask under `abilities.explore`.
    Aggregate {
        resource: String,
        /// `count`, or `sum:FIELD`, `avg:FIELD`, `min:FIELD`, `max:FIELD`, `count_distinct:FIELD`.
        #[arg(long)]
        measure: String,
        /// A field (`status`) or a date with its unit (`created_at:week`; `hour`, `day`, `week`
        /// or `month`). At most one of each (repeatable).
        #[arg(long = "by")]
        by: Vec<String>,
        /// The date field `--range` applies to when no date is in `--by`.
        #[arg(long)]
        over: Option<String>,
        /// `today`, `Nd` (such as `30d`), `mtd`, `qtd`, `ytd` or `all` (default `30d` with a date,
        /// `all` otherwise).
        #[arg(long)]
        range: Option<String>,
        /// How many groups of a text field to show (1 to 20).
        #[arg(long)]
        top: Option<u8>,
        /// As `list --filter`: `name=value` or `field[op]=value` (repeatable).
        #[arg(long = "filter")]
        filters: Vec<String>,
        /// Free-text search, as `list -q`.
        #[arg(short, long)]
        q: Option<String>,
        /// A preset view.
        #[arg(long)]
        view: Option<String>,
        /// Records in trash too (`with`) or only them (`only`).
        #[arg(long, value_parser = ["with", "only"])]
        trashed: Option<String>,
        /// `table` (default), `json` (the reply as is) or `csv` (a chart's table to stdout).
        #[arg(long, value_parser = ["table", "json", "csv"], default_value = "table")]
        format: String,
    },
    // pages.
    /// List the pages you may see.
    Pages,
    /// Show a page (its items, board filters, record sections and every action, those in its tabs
    /// too), or update one of its record sections with `--section S --if-version V`.
    Page {
        id: String,
        /// One of an item's `ranges` (such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`); items
        /// that don't offer it use their default, and items bound to the page's dates filter take
        /// `--filter <name>=<range>` instead.
        #[arg(long)]
        range: Option<String>,
        /// A board filter, `name=value` (repeatable; repeat a multi-select's name for several
        /// values). A dates filter takes `7d`, `30d`, `mtd`, … or `YYYY-MM-DD..YYYY-MM-DD`.
        #[arg(long = "filter", value_name = "NAME=VALUE", conflicts_with = "section")]
        filters: Vec<String>,
        /// Update this record section (needs `--if-version`).
        #[arg(long)]
        section: Option<String>,
        #[command(flatten)]
        input: InputArgs,
        /// The section's version, from `{bin} page` (required with `--section`).
        #[arg(long)]
        if_version: Option<String>,
        /// Upload this file first and set the field to it (`FIELD=PATH`, repeatable).
        #[arg(long = "file", value_name = "FIELD=PATH")]
        files: Vec<String>,
        /// Show only this item of the page.
        #[arg(long, conflicts_with = "section")]
        item: Option<String>,
        /// `csv`: write the item's table to stdout (a table that offers CSV; needs `--item`).
        #[arg(long, value_parser = ["csv"], requires = "item")]
        format: Option<String>,
    },
    /// Show dashboard widgets and metrics (all you may see, one, or several by id).
    Widgets {
        /// Item ids, as `{bin} widgets` prints them (such as `metric:orders:revenue`).
        ids: Vec<String>,
        /// One of an item's `ranges` (such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`); items
        /// that don't offer it use their default.
        #[arg(long)]
        range: Option<String>,
        /// A dashboard board filter, `name=value` (repeatable; repeat a multi-select's name for
        /// several values), as the schema's `dashboard.filters` lists them: `status=refunded`,
        /// `period=7d`.
        #[arg(long = "filter", value_name = "NAME=VALUE")]
        filters: Vec<String>,
        /// `csv`: write one item's table to stdout (a table that offers CSV).
        #[arg(long, value_parser = ["csv"])]
        format: Option<String>,
    },
    /// Show one record by its key (its `id`, not a title or number: find one with
    /// `list <resource> -q <text>`).
    Get {
        resource: String,
        id: String,
        /// Only these fields, comma-separated (the key and the title always come back).
        #[arg(long)]
        fields: Option<String>,
        /// Also find it in trash.
        #[arg(long)]
        trashed: bool,
        /// Also show the record's widgets you may see.
        #[arg(long)]
        widgets: bool,
        /// The widgets' range: one they offer, such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`.
        #[arg(long, requires = "widgets")]
        range: Option<String>,
    },
    /// Who the token acts as, its expiry, the request limits, and its guardrails: whether it is
    /// tripped (it only reads until a person clears it) and how much of its budgets is used.
    Whoami,
    /// A field's options (a relation's records, or a provider's values).
    /// Or a list filter's (`--filter F`), or the values an action input with computed options
    /// takes (`--action A --input I`).
    Options {
        resource: String,
        /// The field (or give `--filter`, or `--action` and `--input`).
        #[arg(required_unless_present_any = ["action", "filter"], conflicts_with_all = ["action", "input", "filter"])]
        field: Option<String>,
        /// A list filter with an option provider.
        #[arg(long, conflicts_with_all = ["action", "input", "purpose"])]
        filter: Option<String>,
        /// The action whose input takes the value.
        #[arg(long, requires = "input")]
        action: Option<String>,
        /// The action's input property.
        #[arg(long, requires = "action")]
        input: Option<String>,
        /// What a relation field's options are for: `display` (the default), `create` or `set` (a
        /// field's write picker; `write`, as the schema's `picker.purpose` says, is `set` with `--id`
        /// and `create` without), or a many field's `attach`.
        #[arg(long, value_parser = ["display", "create", "set", "attach", "write"], conflicts_with = "action")]
        purpose: Option<String>,
        /// The record being edited, for `--purpose set` (or `write`, as `--with` implies).
        #[arg(long, conflicts_with_all = ["action", "filter"])]
        id: Option<String>,
        /// A scoped picker's parent value, `column=value` (repeatable): the columns the field's
        /// `picker.with` names. Without `--purpose` it means `--purpose write`.
        #[arg(long = "with", value_name = "COLUMN=VALUE", conflicts_with_all = ["action", "filter"])]
        with: Vec<String>,
        /// One exact key instead of a search, for a write purpose (`--purpose`, or `--with`).
        #[arg(long, conflicts_with_all = ["q", "action", "filter"])]
        key: Option<String>,
        /// Search the options' labels.
        #[arg(short, long)]
        q: Option<String>,
        #[arg(long)]
        limit: Option<u64>,
    },
    /// Page the records related to one record through a many relation.
    Related {
        resource: String,
        id: String,
        relation: String,
        #[arg(long)]
        page: Option<u64>,
        #[arg(long)]
        per_page: Option<u64>,
        /// Free-text search over the related records.
        #[arg(short, long)]
        q: Option<String>,
        /// A sortable field of the related records, or `-field` for descending.
        #[arg(long, allow_hyphen_values = true)]
        sort: Option<String>,
        /// Only these fields, comma-separated.
        #[arg(long)]
        fields: Option<String>,
        /// Child field[op]=value or name=value. Repeat for more conditions.
        #[arg(long = "filter")]
        filters: Vec<String>,
    },
    /// Page a record's related tab (a has-many, filtered or polymorphic tab), as its page shows it.
    Tab {
        resource: String,
        /// The record's key (its `id`, not a title, SKU or number: find one with `list <resource> -q <text>`).
        id: String,
        tab: String,
        #[arg(long)]
        page: Option<u64>,
        #[arg(long)]
        per_page: Option<u64>,
        /// Free-text search over the tab's records.
        #[arg(short, long)]
        q: Option<String>,
        /// A sortable field of the tab's records, or `-field` for descending.
        #[arg(long, allow_hyphen_values = true)]
        sort: Option<String>,
        /// Only these fields, comma-separated.
        #[arg(long)]
        fields: Option<String>,
        /// Child field[op]=value or name=value. Repeat for more conditions.
        #[arg(long = "filter")]
        filters: Vec<String>,
    },
    /// Read the audit log (human admin tokens only).
    Audit {
        #[arg(long)]
        resource: Option<String>,
        /// A record of `--resource`.
        #[arg(long, requires = "resource")]
        record: Option<String>,
        #[arg(long)]
        actor: Option<String>,
        /// `human`, `agent`, or `service`.
        #[arg(long)]
        actor_kind: Option<String>,
        #[arg(long)]
        event: Option<String>,
        /// Comma-separated outcomes.
        #[arg(long)]
        outcome: Option<String>,
        /// Comma-separated surfaces.
        #[arg(long)]
        surface: Option<String>,
        #[arg(long)]
        trace: Option<String>,
        #[arg(long)]
        token: Option<String>,
        /// Only the last `30m`, `24h`, or `7d`.
        #[arg(long, conflicts_with_all = ["from", "to"])]
        since: Option<String>,
        /// RFC 3339.
        #[arg(long)]
        from: Option<String>,
        /// RFC 3339.
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        page: Option<u64>,
        #[arg(long)]
        per_page: Option<u64>,
    },
    /// Restore records from trash.
    Restore {
        resource: String,
        /// 1–100 record keys.
        #[arg(required = true, num_args = 1..=100)]
        ids: Vec<String>,
        /// Makes the request idempotent: a restore that waits for approval replays its answer.
        #[arg(long)]
        idempotency_key: Option<String>,
        /// Why you ask, shown to whoever approves. Not kept when it runs at once.
        #[arg(long)]
        reason: Option<String>,
        /// Say what it would do, without doing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Link records to a record's many field (`@attach.<relation>`).
    Attach(RelationArgs),
    /// Unlink records from a record's many field (`@detach.<relation>`).
    Detach(RelationArgs),
    /// Create a record.
    Create {
        resource: String,
        #[command(flatten)]
        input: InputArgs,
        /// Upload this file first and set the field to it (`FIELD=PATH`, repeatable).
        #[arg(long = "file", value_name = "FIELD=PATH")]
        files: Vec<String>,
        /// Check the create and print what it would write, without writing (no file is uploaded).
        /// Exits 3 when its `refused` says the real create would be refused (`refusal_message` says
        /// why).
        #[arg(long)]
        dry_run: bool,
        /// Makes the create idempotent: running it again with the same key and input prints the
        /// record the first run created. Not with `--file`; `--dry-run` ignores it.
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    /// Update a record (partial).
    Update {
        resource: String,
        id: String,
        #[command(flatten)]
        input: InputArgs,
        /// Fail (409 `record_changed`) unless the record still has this version (from `get`).
        #[arg(long)]
        if_version: Option<String>,
        /// Upload this file first and set the field to it (`FIELD=PATH`, repeatable).
        #[arg(long = "file", value_name = "FIELD=PATH")]
        files: Vec<String>,
        /// Check the update and print what it would write, without writing (no file is uploaded).
        /// Exits 3 when its `refused` says the real update would be refused (`refusal_message` says
        /// why).
        #[arg(long)]
        dry_run: bool,
    },
    /// Move one row of a reorderable list after or before another, or to the top or the bottom.
    #[command(group(clap::ArgGroup::new("place").required(true).args(["after", "before", "top", "bottom"])))]
    Reorder {
        resource: String,
        id: String,
        /// Put the row right after this row.
        #[arg(long)]
        after: Option<String>,
        /// Put the row right before this row.
        #[arg(long)]
        before: Option<String>,
        /// Put the row first.
        #[arg(long)]
        top: bool,
        /// Put the row last.
        #[arg(long)]
        bottom: bool,
        /// Fail (409 `record_changed`) unless the moved row still has this version (from `get`).
        #[arg(long)]
        if_version: Option<String>,
    },
    // files.
    /// Upload a file for a resource's file field, or an action's file input, and print its
    /// single-use token.
    Upload {
        /// The resource (or a page's own actions, `page.<id>`).
        resource: String,
        /// A file field, or an action's file input as `@<action>.<input>`.
        field: String,
        /// The file to send.
        path: String,
    },
    /// Download a record's file (never overwrites: an existing destination is refused).
    Download {
        resource: String,
        id: String,
        field: String,
        /// Write here instead of the file's own name in the current directory.
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Download an action's file: a run's, an executed approval's, or one artifact by its id
    /// (never overwrites: an existing destination is refused).
    Artifact {
        /// What `ID` names: `run`, `approval` or `artifact`.
        #[arg(value_parser = ["run", "approval", "artifact"])]
        kind: String,
        id: String,
        /// Write here instead of the file's own name in the current directory.
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Delete a record (or move it to trash); `--force` deletes records in trash permanently.
    Delete {
        resource: String,
        /// One record key (1–100 with `--force`).
        #[arg(required = true, num_args = 1..=100)]
        ids: Vec<String>,
        /// Don't ask for confirmation.
        #[arg(long)]
        yes: bool,
        /// Fail (409 `record_changed`) unless the record still has this version (from `get`).
        #[arg(long, conflicts_with = "force")]
        if_version: Option<String>,
        /// Delete records in trash permanently (a `standard` agent's owner confirms first).
        #[arg(long)]
        force: bool,
        /// Makes the request idempotent: a permanent delete (`--force`), or a delete that waits for
        /// the owner's confirmation, replays its answer.
        #[arg(long)]
        idempotency_key: Option<String>,
        /// Why you ask, shown to whoever approves. Not kept when it runs at once.
        #[arg(long)]
        reason: Option<String>,
        /// Say what the delete would do, without doing it (no `--yes` needed).
        #[arg(long)]
        dry_run: bool,
    },
    /// The input an action suggests for one record (`--json` prints the whole reply).
    Prefill {
        resource: String,
        action: String,
        id: String,
    },
    /// Run a resource's or a page's action. A page's actions (those in its tabs included, as
    /// `{bin} page <id>` lists them) take the resource `page.<id>`, such as
    /// `{bin} run page.operations export_spreadsheet`. `--data` is the action's input object
    /// (`'{"note": "…"}'`); the targets go in `--target`.
    Run(RunArgs),
    /// Import a CSV or JSONL file: check it, print the report, then commit it after asking
    /// (`--yes` doesn't ask, `--check-only` stops after the check). Each run's errors file is
    /// saved next to the file as `<file>.errors.<ext>` / `<file>.commit-errors.<ext>`, never over
    /// an existing one. `--commit <RUN_ID>` commits an earlier check run without a local file, so
    /// it saves no errors file: when rows were rejected, `{bin} runs list --resource <resource>`
    /// finds the commit's run and `{bin} artifact run <id>` downloads its errors file. Exits 0
    /// clean, 3 refused, 4 with invalid or rejected rows, 5 when a run ended badly, 6 while the
    /// commit waits for approval.
    Import(ImportArgs),
    /// Runs: actions working in the background.
    #[command(subcommand)]
    Runs(RunsCommand),
    /// Approval requests.
    #[command(subcommand)]
    Approvals(ApprovalsCommand),
    /// API tokens (human admin tokens only).
    #[command(subcommand)]
    Tokens(TokensCommand),
    /// A record's copy: prints the prefilled draft, or creates the copy with `--data` merged over
    /// it.
    Duplicate {
        resource: String,
        id: String,
        /// A JSON object merged over the draft's data; the copy is then created (`{}` creates it
        /// as drafted). Without it nothing is written.
        #[arg(long)]
        data: Option<String>,
    },
    /// Send a notice to the people holding some roles (agent and service tokens, where the
    /// panel allows it; a person's token is refused).
    Notify {
        /// A role to notify (repeatable).
        #[arg(long = "to", required = true)]
        to: Vec<String>,
        /// 1–200 characters.
        #[arg(long)]
        title: String,
        /// Plain text, at most 2,000 characters.
        #[arg(long)]
        body: Option<String>,
        /// `neutral`, `positive`, `info` (the default), `warning`, or `critical`.
        #[arg(long)]
        tone: Option<String>,
        /// A record to link, as `resource/id` (such as `orders/42`).
        #[arg(long)]
        link: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum RunsCommand {
    /// List runs, newest first.
    List {
        /// Yours (`mine`, the default) or every run you can see (`visible`).
        #[arg(long, value_parser = ["mine", "visible"])]
        scope: Option<String>,
        /// `active`, `done`, or one status.
        #[arg(long)]
        status: Option<String>,
        /// Only runs on this resource.
        #[arg(long)]
        resource: Option<String>,
        #[arg(long)]
        page: Option<u64>,
        #[arg(long)]
        per_page: Option<u64>,
    },
    /// Show one run. A run ends as `succeeded`, `failed`, `cancelled`, `denied` or `stale`; a
    /// `succeeded` run can still have failed targets (`progress.failed`, `outcomes.failed`).
    Get {
        id: String,
        /// Follow it to its end, polling once a second and printing one JSON line per change
        /// (NDJSON; the last line is the final run). Each line is the bare run object, not the
        /// `{"data": {…}}` that `runs get` prints without `--wait`. Exits 0 when it succeeded, 4
        /// when it succeeded but failed or skipped some targets, 5 when it failed, was denied,
        /// went stale or was cancelled.
        #[arg(long)]
        wait: bool,
    },
    /// Cancel a run.
    Cancel { id: String },
}

#[derive(Subcommand)]
pub(crate) enum ProfileCommand {
    /// List profiles.
    List,
    /// Make a profile current.
    Use { name: String },
    /// Remove a profile.
    Remove { name: String },
}

#[derive(Subcommand)]
pub(crate) enum ApprovalsCommand {
    /// List approvals you can see (or a page of your inbox with `--view`).
    List {
        /// A page of the inbox: requests you could decide (`waiting`) or decided ones
        /// (`history`).
        #[arg(long, value_parser = ["waiting", "history"])]
        view: Option<String>,
        #[arg(long)]
        status: Option<String>,
        /// Only requests on this resource.
        #[arg(long)]
        resource: Option<String>,
        /// Only requests whose targets include this record (needs `--resource`).
        #[arg(long)]
        record: Option<String>,
        /// The page (with `--view`).
        #[arg(long, requires = "view")]
        page: Option<u64>,
        /// Requests per page (with `--view`).
        #[arg(long, requires = "view")]
        per_page: Option<u64>,
    },
    /// How many pending requests you could decide.
    Waiting,
    /// Show one approval.
    Get { id: String },
    /// Approve (human tokens only).
    Approve {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Reject (human tokens only).
    Reject {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Take back your own pending request, or one an agent made for you.
    Withdraw { id: String },
}

#[derive(Subcommand)]
pub(crate) enum TokensCommand {
    /// List API tokens.
    List,
    /// Mint a token. Prints only the raw token on stdout, piped or not (the full response with
    /// `--json`); the rest goes to stderr. The token can't be shown again.
    Create {
        /// The actor the token authenticates as, such as `agent:moderator` (a person's token
        /// only for yourself); a delegated token's is `agent:<owner>/<label>`, filled in.
        #[arg(required_unless_present = "on_behalf_of")]
        actor_id: Option<String>,
        /// The actor's kind.
        #[arg(long, value_parser = ["agent", "service", "human"])]
        kind: String,
        /// A role (repeatable).
        #[arg(long = "role")]
        roles: Vec<String>,
        /// A token that can only read (`--mode read_only`).
        #[arg(long, conflicts_with = "mode")]
        read_only: bool,
        /// What the token may do: `read_only`, `standard` (what can't be undone waits for the
        /// owner; the default with `--on-behalf-of`, and only with it) or `full`.
        #[arg(long, value_parser = ["read_only", "standard", "full"])]
        mode: Option<String>,
        /// Delegate: the person the agent acts for (yourself, as `user:<id>`).
        #[arg(long)]
        on_behalf_of: Option<String>,
        /// A delegated agent's label, the last part of its id (default: from the name).
        #[arg(long, requires = "on_behalf_of")]
        label: Option<String>,
        /// Expire after this many days (default: never).
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        expires_in_days: Option<u32>,
        /// The display name (default: the actor).
        #[arg(long)]
        name: Option<String>,
        /// A claim, `name=value` (repeatable). The value is JSON when it parses (`'code="0042"'`,
        /// `'regions=["eu","us"]'`), else a plain string (`email=a@b.c`); the server checks it.
        #[arg(long = "claim")]
        claims: Vec<String>,
    },
    /// Revoke a token.
    Revoke { id: String },
}
