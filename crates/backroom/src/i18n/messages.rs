//! The one table of the server's English, by key. `msg!` renders from it, so a key and
//! its English can't drift; `en.json` holds the SPA's keys, and the two key sets are disjoint.
//!
//! A template's `{name}` takes the param `name`. A count-shaped template has English `one` and
//! `other` forms, chosen by the `count` param. `{{` and `}}` are literal braces.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use serde_json::Value;

/// An English template.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Template {
    /// One form.
    One(&'static str),
    /// `one` and `other`, chosen by the `count` param.
    Count(&'static str, &'static str),
}

use Template::{Count, One};

/// Every server key and its English.
pub(crate) static MESSAGES: &[(&str, Template)] = &[
    // ── Fixed-text errors, keyed by their code ───────────────────────────────────────────
    ("error.unauthenticated", One("Unauthenticated.")),
    ("error.forbidden", One("This action is unauthorized.")),
    ("error.not_found", One("Not found.")),
    ("error.api_version", One("This API moved to {base}. Update the client.")),
    (
        "error.record_path_moved",
        One("Not found. Record routes are under /resources/{slug}/records/."),
    ),
    ("error.validation_failed", One("The given data was invalid.")),
    (
        "error.unique_conflict",
        One("A record with the same unique value already exists."),
    ),
    (
        "error.still_referenced",
        One("Other records still refer to this one, so it can't be deleted."),
    ),
    (
        "error.link_still_referenced",
        One("Other records still refer to this link, so it can't be detached."),
    ),
    (
        "error.record_changed",
        One("This record changed since you read it. Read it again and retry."),
    ),
    (
        "error.stale_context",
        Count(
            "{count} of the records changed since you read it. Read it again.",
            "{count} of the records changed since you read them. Read them again.",
        ),
    ),
    ("error.busy", One("The database is busy. Retry the request.")),
    (
        "error.bad_request",
        One("This request asks for something this address doesn't offer."),
    ),
    ("error.export_unavailable", One("This item can't be downloaded as CSV.")),
    (
        "error.rows_limit",
        One("Widget `{widget}` reads 1 to {max} rows (its `max_rows`), not {limit}."),
    ),
    (
        "error.too_many_runs",
        One("You have too many runs in progress. Wait for one to finish, then try again."),
    ),
    ("error.rate_limited", One("Too many requests. Try again later.")),
    (
        "error.quota_exceeded",
        One("You've reached your hourly limit for this. Try again later."),
    ),
    (
        "error.budget_exceeded",
        One("This agent has used up its {budget} budget. Try again in {seconds} s."),
    ),
    (
        "error.budget_cost_exceeds_limit",
        One("This call would use {cost} of the {budget} budget, which holds {limit}. Send a smaller call."),
    ),
    ("error.too_slow", One("The database took too long to answer.")),
    (
        "error.already_ran",
        One("This request already ran. Send a new idempotency_key to run it again."),
    ),
    (
        "error.already_ran_revealed",
        One("This already ran; its secret was shown once and can't be shown again."),
    ),
    (
        "error.outcome_unknown",
        One("This may have taken effect. Check the result before you run it again with a new request."),
    ),
    (
        "error.after_commit_failed",
        One("The change was saved, but follow-up work failed. Don't retry the change."),
    ),
    ("error.internal_error", One("Server error.")),
    (
        "error.identity_changed",
        One("You started or stopped viewing as someone else. Reload the page."),
    ),
    // ── Impersonation ─────────────────────────────────────────────────────────────────────────
    (
        "impersonation.not_allowed",
        One("You can't do this while viewing as someone else."),
    ),
    (
        "impersonation.not_permitted",
        One("You aren't allowed to view the panel as someone else."),
    ),
    (
        "impersonation.target_not_allowed",
        One("You can't view the panel as this person."),
    ),
    (
        "impersonation.already",
        One("You're already viewing as someone else. Stop first."),
    ),
    (
        "impersonation.read_only",
        One("Changes are off while you view as someone else."),
    ),
    (
        "impersonation.no_session",
        One("Viewing as someone else needs a signed-in browser session."),
    ),
    ("error.record_invalid", One("The record is invalid.")),
    (
        "error.decided_concurrently",
        One("This approval was decided concurrently."),
    ),
    ("error.approval_expired", One("This approval has expired.")),
    ("error.approval_decided", One("This approval is already {status}.")),
    ("error.run_ended", One("This run already ended ({status}).")),
    (
        "error.files_unavailable",
        One("Files aren't available right now. Try again later."),
    ),
    (
        "error.files_not_ready",
        One("Files aren't available yet. Try again later."),
    ),
    ("error.upload_busy", One("The database is busy. Try again.")),
    ("error.file_not_stored", One("The file couldn't be stored. Try again.")),
    ("error.upload_timeout", One("The upload took too long. Try again.")),
    (
        "error.upload_too_large",
        One("The upload is larger than this route accepts."),
    ),
    (
        "error.json_too_large",
        One("The request holds more than {max} JSON values."),
    ),
    // ── Validation rules (`schema/rules.rs`) ─────────────────────────────────────────────────────
    ("rule.max_length", One("Must be at most {count} characters.")),
    ("rule.min_length", One("Must be at least {count} characters.")),
    ("rule.min", One("Must be at least {min}.")),
    ("rule.max", One("Must be at most {max}.")),
    ("rule.one_of", One("Must be one of the allowed values.")),
    ("rule.email", One("Must be an email address.")),
    ("rule.color", One("Must be a color like #1a2b3c.")),
    ("rule.taken", One("Already taken.")),
    ("rule.url", One("Must be a URL.")),
    ("rule.url_scheme", One("Must be an {scheme} URL.")),
    // ── A written value (`security/enforce.rs`, `files/`) ────────────────────────────────────────
    ("rule.required", One("This field is required.")),
    ("rule.not_null", One("This field can't be null.")),
    ("rule.type_mismatch", One("The value doesn't match the field's type.")),
    ("rule.choices", One("Must be one of: {choices}.")),
    ("rule.password_length", One("Must be 1 to {count} bytes long.")),
    ("rule.relation_invalid", One("The selected record is invalid.")),
    ("rule.unknown_field", One("Unknown field.")),
    (
        "rule.changed_while_saving",
        One("The database changed this field while saving, so nothing was saved."),
    ),
    (
        "rule.problems",
        Count("{count} problem in this field.", "{count} problems in this field."),
    ),
    ("rule.items_unavailable", One("Some of these items aren't available.")),
    ("rule.locale_unknown", One("Choose one of the panel's languages.")),
    ("rule.select_one", One("Select exactly one record.")),
    ("rule.name_the_action", One("Give the action to open.")),
    ("rule.select_some", One("Select at least one record.")),
    ("rule.no_matches", One("No records match.")),
    (
        "rule.versions_needed",
        One("This action needs the version of every target; read them with `{resource}_get` or `{resource}_list`."),
    ),
    (
        "rule.versions_not_for_query",
        One("Send `target_ids`, not a query, to check freshness."),
    ),
    (
        "rule.versions_not_taken",
        One("This action takes no `expected_versions`."),
    ),
    ("rule.version_not_a_target", One("`{key}` isn't one of `target_ids`.")),
    (
        "rule.version_length",
        One("The version of `{key}` must be 1–64 characters."),
    ),
    ("rule.token_name", One("A name of 1–128 characters is required.")),
    ("rule.token_expired", One("The expiry must be in the future.")),
    (
        "rule.token_human_claims",
        One("A person's token acts with their live claims; it takes none."),
    ),
    ("rule.claims", One("These claims are invalid: {problem}.")),
    (
        "rule.claim_not_held",
        One("You can only give the claim {name} with your own value."),
    ),
    // A bot token's tenant.
    (
        "rule.notice_tenant",
        One("A notice's tenant is an integer or UUID key."),
    ),
    (
        "refusal.tenancy_exempt",
        One("Only platform staff can see this across tenants."),
    ),
    (
        "rule.tenant_claim_required",
        One("This token needs the tenant claim {name}."),
    ),
    (
        "rule.actor_other_tenant",
        One("This agent id already belongs to another tenant."),
    ),
    // A capability snapshot's actors.
    ("rule.snapshot_no_actors", One("Give at least one actor.")),
    ("rule.snapshot_duplicate_actor", One("`{actor}` is listed twice.")),
    (
        "rule.inspect_mode_agent",
        One("Only an agent acts for a person, so only an agent can be in `standard` mode."),
    ),
    (
        "rule.inspect_owner_agent",
        One("Only an agent acts on behalf of a person."),
    ),
    (
        "rule.inspect_owner_id",
        One("`{owner}` isn't a person's id, such as `user:42`."),
    ),
    (
        "rule.inspect_owner_claims",
        One("A delegated agent acts with its owner's claims: give no claims."),
    ),
    (
        "rule.inspect_owner_unknown",
        One("The actor resolver doesn't know `{owner}`."),
    ),
    ("rule.inspect_trashed_record", One("`trashed` goes with a record.")),
    (
        "rule.token_human_id",
        One("A human token needs a plain user id, such as `user:42` or `user:alice`."),
    ),
    (
        "rule.token_human_unknown",
        One("The actor resolver doesn't accept this user."),
    ),
    ("rule.file_too_large", One("The file is larger than {size}.")),
    ("rule.file_text", One("The file must be UTF-8 text without NUL bytes.")),
    ("rule.file_empty", One("The file is empty.")),
    (
        "rule.upload_lost",
        One("This upload has expired or was already used. Upload the file again."),
    ),
    // Action file inputs and artifacts.
    (
        "rule.upload_duplicate",
        One("This file is already used by another input."),
    ),
    (
        "error.upload_in_use",
        One("This upload is in use by a request that is still running. Try again shortly."),
    ),
    (
        "error.upload_outside_action",
        One("This file can only be read while its action runs."),
    ),
    ("refusal.input_gone", One("An input file is no longer available.")),
    (
        "refusal.options_unreadable",
        One("You can't read this input's options."),
    ),
    ("error.artifact_too_large", One("The file is larger than {size}.")),
    (
        "error.artifact_type",
        One("An artifact's type must be one type/subtype."),
    ),
    (
        "error.artifact_unavailable",
        One("The action's file couldn't be stored."),
    ),
    // ── Write-gate refusals (`security/enforce.rs`) ──────────────────────────────────────────────
    ("refusal.read_only", One("Read-only actors can't modify records.")),
    (
        "refusal.leaves_scope",
        One("The record would leave your permitted scope."),
    ),
    ("refusal.create", One("You can't create these records.")),
    (
        "refusal.create_needs_fields",
        One("You can't create these records: they need fields you can't set."),
    ),
    ("refusal.field", One("You can't change this field.")),
    ("refusal.change_field", One("You can't change {field}.")),
    ("refusal.change_fields", One("You can't change these fields.")),
    ("refusal.inline_reorder", One("You can't reorder {field}.")),
    // Inline child rows.
    ("inline.duplicate_row", One("This row appears twice.")),
    ("inline.unknown_row", One("This row isn't part of this record.")),
    (
        "inline.shape",
        One("Send an object with `rows` and, to change existing rows, the `version` you read."),
    ),
    ("inline.row_shape", One("Each row must be an object.")),
    ("inline.no_room", One("These rows can't be numbered in this order.")),
    ("refusal.reorder", One("You can't reorder {plural}.")),
    ("reorder.place", One("Give exactly one of `after` and `before`.")),
    ("reorder.neighbour", One("That row isn't in this list.")),
    ("reorder.too_large", One("This list is too long to reorder here.")),
    (
        "reorder.no_room",
        One("There's no room to move it there: rows next to it can't be changed by you."),
    ),
    ("reorder.full", One("There's no position left at the end of this list.")),
    ("reorder.blocked", One("Rows next to it can't be renumbered right now.")),
    (
        "refusal.controller_field",
        One("You can't change this here: it decides whether another field is used."),
    ),
    ("refusal.no_trash", One("This resource doesn't keep deleted records.")),
    ("refusal.see_deleted", One("You can't see deleted records.")),
    ("refusal.cursor_with_page", One("Send `cursor` or `page`, not both.")),
    (
        "refusal.cursor_unavailable",
        One("This list can't continue from a cursor; use `page`."),
    ),
    (
        "refusal.cursor_invalid",
        One("This list position no longer applies; start again from the first page."),
    ),
    ("refusal.cursor_type", One("Must be a `next_cursor` string.")),
    (
        "refusal.no_search",
        One("This resource has no searchable fields for you."),
    ),
    ("refusal.upload_read_only", One("Read-only actors can't upload files.")),
    // Option providers.
    ("rule.not_offered", One("Pick one of the offered values.")),
    ("refusal.read_tab", One("You can't read `{tab}`.")),
    ("tab.name_it", One("Name the tab.")),
    (
        "relation.params",
        One("The relation route takes `page`, `per_page`, `q`, `sort`, `fields` and `filter[..]`."),
    ),
    (
        "tab.params",
        One("The tab route takes `page`, `per_page`, `q`, `sort`, `fields` and `filter[..]`."),
    ),
    (
        "options.filter_alone",
        One("Give `filter` alone (with `q` and `limit`)."),
    ),
    (
        "options.give_one_form",
        One("Give `field`, `filter`, or `action` and `input`."),
    ),
    // Relation filters.
    ("refusal.filter_by", One("You can't filter by `{name}`.")),
    ("refusal.group_by", One("You can't group by `{name}`.")),
    ("refusal.relative_date", One("You can't filter by a relative date.")),
    (
        "refusal.columns_compare",
        One("These columns can't be compared: {problem}."),
    ),
    ("refusal.store_filter", One("This resource can't apply that filter.")),
    ("list.group_by_syntax", One("Write `field` or `field:day|week|month`.")),
    (
        "list.group_by_unit",
        One("`{name}` is a date: group it by `{name}:day`, `{name}:week` or `{name}:month`."),
    ),
    (
        "list.group_by_no_unit",
        One("`{name}` isn't a date, so it takes no unit."),
    ),
    (
        "refusal.filter_unfilterable",
        One(
            "You can't filter by `{name}`: filter by a field the schema marks `filterable` (or use `q` on searchable fields).",
        ),
    ),
    (
        "refusal.filter_option",
        One("You can't filter by `{name}` with `{key}`."),
    ),
    ("filter.value_doesnt_fit", One("This value doesn't fit the filter.")),
    ("filter.compare_with_value", One("Compare with a value.")),
    ("filter.in_values", One("`in` takes 1 to {max} values.")),
    (
        "filter.via_operators",
        One("`{op}` isn't available here; use one of: eq, in."),
    ),
    (
        "filter.within_operators",
        One("`within` isn't available here; use one of: {operators}."),
    ),
    (
        "filter.within_value",
        One("`within` takes `today`, `yesterday`, `{{n}}d` (1 to 730 days), `mtd`, `qtd`, `ytd` or `last_month`."),
    ),
    (
        "link.absolute_only",
        One("A list link takes absolute comparisons; give the dates with `gte` and `lt` instead of `within`."),
    ),
    // Relation eligibility and the options contract.
    ("rule.no_longer_fits", One("No longer fits {parent}; choose another.")),
    ("options.key_and_q", One("Send `key` or `q`, not both.")),
    (
        "options.purpose",
        One("Use `display`, `create`, `set`, or `attach` (`write` picks `create`, or `set` with an `id`)."),
    ),
    (
        "options.field_required",
        One("Name the relation field: `field=<name>` (the fields with a `picker` or a relation in the schema)."),
    ),
    (
        "options.write_argument",
        One("`{name}` goes with `purpose=create` or `purpose=set`."),
    ),
    ("options.set_needs_id", One("`purpose=set` needs the record's `id`.")),
    ("options.create_takes_no_id", One("`purpose=create` takes no `id`.")),
    ("options.with_columns", One("Send exactly `with` for: {columns}.")),
    ("options.with_value", One("This value can't be used for `{name}`.")),
    ("options.with_object", One("Must be an object of column values.")),
    ("options.key_type", One("Must be a string or a number.")),
    // ── Stored run errors (`runs.rs`) ─────────────────────────────────────────────────
    ("run.error.failed", One("It failed when it ran.")),
    (
        "run.error.stale",
        One("The targets changed after the approval; ask for a new one."),
    ),
    (
        "run.error.timed_out",
        One("The run took longer than its {count} s timeout."),
    ),
    ("run.error.panicked", One("The run stopped unexpectedly.")),
    ("run.error.cancelled", One("The run was cancelled.")),
    ("run.error.cancelled_before_start", One("Cancelled before it started.")),
    ("run.error.not_started", One("Nothing ran.")),
    (
        "run.error.worker_lost",
        One("The worker stopped; the work may be partly done."),
    ),
    (
        "run.error.panel_unavailable",
        One("This run's panel is no longer registered."),
    ),
    // ── Imports ───────────────────────────────────────────────────────────────────────────────
    (
        "run.error.import_changed",
        One("The file changed since its check; check it again."),
    ),
    (
        "run.error.import_settings_changed",
        One("The import's settings changed since its check; check it again."),
    ),
    (
        "run.error.contract_changed",
        One("What this action does changed since it was requested; request it again."),
    ),
    (
        "run.error.contract_missing",
        One("This was requested before an upgrade and can't be checked against the current version; request it again."),
    ),
    (
        "run.error.limits_changed",
        One("This request no longer fits the action's current limits; request it again."),
    ),
    (
        "run.error.too_many_errors",
        One("{count} rows failed, so the import stopped."),
    ),
    (
        "run.error.too_many_denials",
        One("{count} rows were denied, so the import stopped."),
    ),
    (
        "run.error.needs_approval",
        One("This import would write more rows than were approved; check the file again."),
    ),
    (
        "run.error.outcome_unknown",
        One("Rows up to {count} committed; check the rest before re-importing."),
    ),
    (
        "run.error.import_busy",
        One("The database stayed busy; rows up to {count} committed."),
    ),
    (
        "import.rollback_on_timeout",
        One("Imports need innodb_rollback_on_timeout=OFF on this database."),
    ),
    (
        "import.check_consumed",
        One("This check was already committed or has expired."),
    ),
    (
        "import.busy",
        One("Another import into {resource} is queued or running."),
    ),
    ("import.not_a_field", One("Not a field you can import.")),
    ("import.invalid", One("Not a value this column takes.")),
    (
        "import.errors_file_unavailable",
        One("The errors file couldn't be stored."),
    ),
    (
        "import.after_import_failed",
        One("The import committed; its follow-up failed."),
    ),
    ("import.too_many_rows", One("More than {count} rows.")),
    ("import.too_long", One("Longer than the import allows.")),
    (
        "import.parse",
        One("Not well-formed: check the quotes and the number of cells."),
    ),
    ("import.ambiguous", One("More than one record matches.")),
    ("import.use_jsonl", One("This field takes JSON; import it with JSONL.")),
    ("import.duplicate_header", One("This column appears twice.")),
    ("import.empty_header", One("A column has no header.")),
    ("import.too_many_columns", One("More than {count} columns.")),
    ("import.match_missing", One("The match column `{column}` is missing.")),
    ("import.no_check", One("No import check with this id.")),
    ("export.with_version", One("Use 0 or 1 once.")),
    ("export.version_reserved", One("The export already contains _version.")),
    ("import.mapping_too_large", One("The import mapping is too large.")),
    ("import.no_template", One("No CSV template is available for this mode.")),
    ("import.mode_not_offered", One("This mode isn't offered.")),
    ("import.format_not_offered", One("This format isn't offered.")),
    ("import.delimiter", One("Use `,`, `;` or a tab.")),
    ("import.jsonl_delimiter", One("JSONL has no delimiter.")),
    (
        "import.columns_too_big",
        One("At most {entries} entries and {kib} KiB."),
    ),
    ("import.map_header", One("Map each header to a field name.")),
    ("import.header_length", One("Headers are 1–{max} characters.")),
    (
        "import.name_format",
        One("Name the format: the file's name doesn't say it."),
    ),
    ("import.stored_input", One("The stored input is unreadable.")),
    (
        "import.commit_key",
        One("A commit's key is `import:<check>`; send that or none."),
    ),
    ("import.check_failed", One("The check didn't succeed.")),
    ("import.check_expired", One("The check expired; check the file again.")),
    (
        "import.report_unreadable",
        One("The check's report can't be read; check the file again."),
    ),
    (
        "import.settings_changed",
        One("The import's settings changed since this file was checked. Check it again."),
    ),
    ("import.nothing", One("Nothing to import.")),
    (
        "import.checked",
        One(
            "Checked {count} rows: {create} to create, {update} to update, {unchanged} unchanged, {invalid} with errors.",
        ),
    ),
    (
        "import.imported",
        One(
            "Imported {count} rows: {created} created, {updated} updated, {unchanged} unchanged, {errors} with errors.",
        ),
    ),
    ("import.ran_out_of_time", One("The import ran out of time.")),
    ("import.view.rows", One("Rows")),
    ("import.view.to_create", One("To create")),
    ("import.view.to_update", One("To update")),
    ("import.view.unchanged", One("Unchanged")),
    ("import.view.with_errors", One("With errors")),
    ("import.view.created", One("Created")),
    ("import.view.updated", One("Updated")),
    ("import.view.rejected", One("Rejected")),
    ("import.view.failed", One("Failed")),
    ("import.view.not_attempted", One("Not attempted")),
    ("import.view.row", One("Row")),
    ("import.view.field", One("Field")),
    ("import.view.code", One("Code")),
    ("import.view.message", One("Message")),
    // ── Kernel notices (`notify.rs`): clauses that concatenate ──────────────────────────
    ("notice.kernel.run_finished", One("{label} finished: {count} done")),
    (
        "notice.kernel.run_cancelled",
        One("{label} was cancelled: {count} done"),
    ),
    ("notice.kernel.run_denied", One("{label} was refused when it started")),
    (
        "notice.kernel.run_stale",
        One("{label} didn't run: its records changed"),
    ),
    (
        "notice.kernel.run_stale_action",
        One("{label} didn't run: the action changed since it was requested"),
    ),
    (
        "notice.kernel.run_stale_upgrade",
        One("{label} didn't run: it was requested before an upgrade"),
    ),
    (
        "notice.kernel.run_stale_limits",
        One("{label} didn't run: it no longer fits the action's limits"),
    ),
    (
        "notice.kernel.run_stale_settings",
        One("{label} didn't run: the import settings changed"),
    ),
    (
        "notice.kernel.run_stale_file",
        One("{label} didn't run: its file changed"),
    ),
    (
        "notice.kernel.run_stale_other",
        One("{label} didn't run: request it again"),
    ),
    ("notice.kernel.run_failed", One("{label} failed: {count} done")),
    ("notice.kernel.run_failed_clause", One(", {count} failed")),
    ("notice.kernel.run_skipped_clause", One(", {count} skipped")),
    // Approval notices.
    (
        "notice.kernel.approval_requested",
        One("{action} on {resource} is waiting for approval"),
    ),
    (
        "notice.kernel.approval_executed",
        One("{action} on {resource} was approved and ran"),
    ),
    (
        "notice.kernel.approval_approved",
        One("{action} on {resource} was approved and runs in the background"),
    ),
    (
        "notice.kernel.approval_rejected",
        One("{action} on {resource} was rejected"),
    ),
    (
        "notice.kernel.approval_denied",
        One("{action} on {resource} was approved, but you may no longer run it"),
    ),
    (
        "notice.kernel.approval_stale",
        One("{action} on {resource} wasn't run: its records changed"),
    ),
    (
        "notice.kernel.approval_stale_action",
        One("{action} on {resource} wasn't run: the action changed since it was requested"),
    ),
    (
        "notice.kernel.approval_stale_upgrade",
        One("{action} on {resource} wasn't run: it was requested before an upgrade"),
    ),
    (
        "notice.kernel.approval_stale_limits",
        One("{action} on {resource} wasn't run: it no longer fits the action's limits"),
    ),
    (
        "notice.kernel.approval_stale_settings",
        One("{action} on {resource} wasn't run: the import settings changed"),
    ),
    (
        "notice.kernel.approval_stale_approval",
        One("{action} on {resource} wasn't run: it needs another approval now"),
    ),
    (
        "notice.kernel.approval_stale_other",
        One("{action} on {resource} wasn't run: request it again"),
    ),
    (
        "notice.kernel.approval_failed",
        One("{action} on {resource} was approved, but it failed"),
    ),
    (
        "notice.kernel.approval_expired",
        One("{action} on {resource} expired before anyone decided"),
    ),
    // ── Approvals, runs and pages (`approvals.rs`, `runs.rs`, `pages.rs`) ───────────────────────
    (
        "refusal.read_only_action",
        One("Read-only actors can only run read-only actions."),
    ),
    ("refusal.own_request", One("You can't approve your own request.")),
    (
        "refusal.human_approvers",
        One("Only human approvers may decide approvals."),
    ),
    ("refusal.cant_decide", One("You can't decide this request.")),
    ("action.updated", One("Updated {n} of {total}.")),
    ("action.transition_moved", One("Already moved: {field} is now {value}.")),
    ("action.transition_moved_plain", One("Already moved.")),
    ("action.updated_all", One("Updated {n}.")),
    (
        "refusal.nothing_left",
        One("Nothing is left to run: every target was skipped."),
    ),
    (
        "refusal.nothing_runnable",
        One("{action} can't run on any of these records."),
    ),
    (
        "refusal.request_again",
        One("This action no longer runs on all matching records; request it again."),
    ),
    (
        "refusal.unavailable",
        One("This action isn't available for this record."),
    ),
    ("refusal.unchecked", One("This record can't be checked.")),
    (
        "refusal.reveal",
        One("This action shows a secret, so a person must run it directly."),
    ),
    (
        "refusal.no_longer_allowed",
        One("It was no longer allowed when it was approved."),
    ),
    (
        "refusal.no_longer_allowed_records",
        Count(
            "It was no longer allowed when it was approved: {count} of its records was refused.",
            "It was no longer allowed when it was approved: {count} of its records were refused.",
        ),
    ),
    ("refusal.read_only_cancel", One("Read-only actors can't cancel runs.")),
    (
        "refusal.read_only_withdraw",
        One("Read-only actors can't withdraw requests."),
    ),
    (
        "refusal.withdraw",
        One("Only the requester, or the person an agent acts for, can withdraw this request."),
    ),
    (
        "refusal.cancel_run",
        One("Only the requester or an admin can cancel this run."),
    ),
    (
        "refusal.requester_unauthorized",
        One("The requester is no longer authorized."),
    ),
    (
        "refusal.no_longer_queued",
        One("This action no longer runs in the background; request it again."),
    ),
    (
        "refusal.now_needs_approval",
        One("This action now needs approval; request it again."),
    ),
    (
        "refusal.approval_requirement_changed",
        One("This action now needs a different approval; request it again."),
    ),
    (
        "refusal.audit_admins",
        One("Only human administrators may read the audit log."),
    ),
    (
        "refusal.token_admins",
        One("Only human administrators may manage tokens."),
    ),
    (
        "refusal.grant_role",
        One("You can't grant the role `{role}`, which you don't hold."),
    ),
    (
        "refusal.no_owner",
        One("You can't create these records: they record their owner, and you have no user account to own them."),
    ),
    ("refusal.transition_value", One("Not while {field} is {value}.")),
    ("refusal.transition_empty", One("Not while {field} is empty.")),
    ("refusal.transition_other", One("Not while {field} is someone else.")),
    ("refusal.transition_set", One("Not while {field} is set.")),
    ("refusal.transition_there", One("{field} is already {value}.")),
    ("refusal.transition_there_you", One("{field} is already you.")),
    (
        "refusal.no_actor_key",
        One(
            "You can't save these records: they record the user who writes them, and you have no user account they can name.",
        ),
    ),
    ("refusal.draft_data", One("Send a draft in the `data` object.")),
    ("refusal.draft_version", One("A draft version requires a record.")),
    (
        "refusal.form_day_changed",
        One("The date changed while this form was open. Review and submit again."),
    ),
    (
        "refusal.invalid_form_today",
        One("Send a single valid date in the Backroom-Form-Today header."),
    ),
    // Panel tenancy.
    (
        "refusal.bot_admin_role",
        One(
            "An agent or service that acts for nobody can't hold an admin role. Give it another role, or make it act for an admin.",
        ),
    ),
    (
        "refusal.no_tenant",
        One("You can't do this: these records belong to a tenant, and you have none."),
    ),
    (
        "refusal.tenant_changed",
        One("This request was made in another tenant than the one you're in now."),
    ),
    (
        "refusal.tenant_moved",
        One("This change was refused: it would have moved the record to another tenant."),
    ),
    (
        "refusal.delete_owned_file",
        One("Delete this record from {resource}: its file is kept there, and only a delete there lets it go."),
    ),
    (
        "refusal.section_reload",
        One("Send the section's current `version` in the `If-Match` header: reload the section and save again."),
    ),
    (
        "refusal.relation_needs_approval",
        One("Changes to {field} need approval. Request them with attach / detach."),
    ),
    // ── Shaped values (`fields/shape.rs`); the SPA's own check says the same English ────────────
    ("rule.shape.null", One("This field can't be null.")),
    ("rule.shape.text", One("Must be text.")),
    ("rule.shape.empty", One("This field can't be empty.")),
    (
        "rule.shape.too_short",
        Count(
            "Too short: at least {count} character.",
            "Too short: at least {count} characters.",
        ),
    ),
    (
        "rule.shape.too_long",
        Count(
            "Too long: at most {count} character.",
            "Too long: at most {count} characters.",
        ),
    ),
    (
        "rule.shape.date_time",
        One("Must be an ISO-8601 date-time with an offset."),
    ),
    ("rule.shape.date", One("Must be an ISO-8601 date.")),
    ("rule.shape.time", One("Must be an ISO-8601 time.")),
    ("rule.shape.one_of", One("Must be one of: {choices}.")),
    ("rule.shape.whole_number", One("Must be a whole number.")),
    (
        "rule.shape.whole_number_written",
        One("Must be a whole number, written without a decimal point."),
    ),
    ("rule.shape.too_small", One("Too small: at least {min}.")),
    ("rule.shape.too_small_exclusive", One("Too small: more than {min}.")),
    ("rule.shape.too_large", One("Too large: at most {max}.")),
    ("rule.shape.too_large_exclusive", One("Too large: less than {max}.")),
    ("rule.shape.number", One("Must be a number.")),
    ("rule.shape.boolean", One("Must be true or false.")),
    ("rule.shape.list", One("Must be a list.")),
    (
        "rule.shape.too_few_items",
        Count(
            "Too few items: at least {count} item.",
            "Too few items: at least {count} items.",
        ),
    ),
    ("rule.shape.too_many_items", One("Too many items: at most {count}.")),
    ("rule.shape.unique_items", One("Each item must be unique.")),
    ("rule.shape.object", One("Must be an object.")),
    ("rule.shape.unknown_field", One("Unknown field: {key}.")),
    ("rule.shape.required", One("This field is required.")),
    (
        "rule.shape.too_few_entries",
        Count(
            "Too few entries: at least {count} entry.",
            "Too few entries: at least {count} entries.",
        ),
    ),
    ("rule.shape.too_many_entries", One("Too many entries: at most {count}.")),
    ("rule.shape.key_empty", One("Keys can't be empty.")),
    ("rule.shape.key_too_long", One("Keys are at most 255 characters.")),
    ("rule.shape.key_spaces", One("Keys can't start or end with spaces.")),
    // In-process tools.
    ("tools.arguments_object", One("Give the arguments as a JSON object.")),
    ("tools.no_resources", One("Choose at least one resource.")),
    (
        "mcp.resources_header",
        One("`X-Backroom-Resources` takes 1 to {max} resource slugs separated by commas, such as `orders,customers`."),
    ),
    (
        "mcp.read_only_header",
        One("`X-Backroom-Read-Only` takes one value: `1` or `true`, `0` or `false`."),
    ),
    ("tools.unknown_resource", One("There's no resource `{resource}`.")),
    (
        "ai.load_arguments",
        One("`{tool}` takes `resources`, a list of 1 to {max} names from its description, and nothing else."),
    ),
    (
        "ai.token_required",
        One(
            "An AI agent acts with a token of its own, never as a person: mint one with `panel.mint(..)` and use its tools.",
        ),
    ),
    (
        "ai.access_narrowed",
        One("This agent's access was narrowed while it ran, so it has stopped. Tell the person responsible for it."),
    ),
    (
        "ai.stopped",
        One("This run has stopped, so the call didn't run: {reason}"),
    ),
    (
        "ai.stopped_tenant",
        One("the person it works for switched to another tenant."),
    ),
    ("ai.stopped_approval", One("a request waits for a person's decision.")),
    (
        "ai.stopped_provider",
        One("the AI provider failed after something was changed."),
    ),
    (
        "ai.provider_failed",
        One(
            "The AI provider failed after the agent had changed something, so the run ended. Look at what was done before you try again.",
        ),
    ),
    // The panel's assistant.
    (
        "assistant.busy",
        One("The assistant is still working on your last message."),
    ),
    (
        "assistant.context_length",
        One("A resource or a record has at most 128 characters."),
    ),
    (
        "assistant.history_length",
        One("At most {turns} earlier messages with {max} characters together. Start a new conversation."),
    ),
    (
        "assistant.hourly_limit",
        One("You've sent as many messages as an hour allows. Try again in {minutes} min."),
    ),
    ("assistant.not_run", One("The assistant couldn't run this.")),
    (
        "assistant.off",
        One("The assistant is turned off for you. An administrator can turn it on again."),
    ),
    (
        "assistant.paused",
        One("The assistant is paused because it reached a limit. An administrator can reset it."),
    ),
    ("assistant.prompt_length", One("Write 1 to {max} characters.")),
    (
        "assistant.provider_failed",
        One("The AI provider failed. Nothing was changed, so you can try again."),
    ),
    (
        "assistant.timeout",
        One("The answer took too long. Nothing was changed."),
    ),
    (
        "assistant.timeout_changed",
        One(
            "The answer took too long and was cut off after something may have changed. Look at what was done before you try again.",
        ),
    ),
    (
        "assistant.unreachable",
        One("The AI provider can't be reached. Try again in a moment."),
    ),
    ("tools.unknown_tool", One("There's no tool `{tool}`.")),
    ("tools.no_tools", One("Choose at least one tool.")),
    (
        "tools.none_left",
        One("None of the chosen tools belongs to the chosen resources."),
    ),
    ("tools.resource_required", One("Give `resource`: one of {resources}.")),
    // Delegation and access modes.
    ("rule.idempotency_key_required", One("An idempotency_key is required.")),
    ("rule.idempotency_key_length", One("Must be 1–128 characters.")),
    ("rule.idempotency_key_once", One("Send one Idempotency-Key.")),
    ("rule.idempotency_key_ascii", One("Use visible ASCII characters only.")),
    ("rule.idempotency_key_string", One("Must be a string.")),
    (
        "rule.idempotency_key_store",
        One("This resource's store can't take an idempotency_key."),
    ),
    (
        "rule.idempotency_key_update",
        One("Only a create takes an idempotency_key; an update checks its version."),
    ),
    (
        "rule.token_mode_cap",
        One("A personal token's mode can be at most {mode}."),
    ),
    (
        "rule.token_expiry_cap",
        One("A personal token expires within {days} days."),
    ),
    ("rule.token_personal_claims", One("A personal token takes no claims.")),
    (
        "refusal.token_limit",
        One("You already hold {max} active personal tokens. Revoke one first."),
    ),
    // ── OAuth ──────────────────────────────────────────────────────────────────────────────────────
    (
        "refusal.oauth_not_allowed",
        One("You can't connect apps to this panel."),
    ),
    (
        "refusal.oauth_limit",
        One("You already have {max} connected apps. Disconnect one on the Tokens page first."),
    ),
    (
        "rule.oauth_label_reserved",
        One("Labels starting with `oauth.` belong to connected apps."),
    ),
    (
        "rule.backroom_label_reserved",
        One("Labels starting with `backroom.` belong to the panel's own agents."),
    ),
    ("rule.oauth_ttl", One("Choose an expiry from 1 hour to {days} days.")),
    (
        "rule.oauth_name",
        One("A name of 1–100 characters, without control characters, is required."),
    ),
    ("rule.oauth_decision", One("The decision must be `allow` or `deny`.")),
    ("refusal.oauth_invalid_client", One("This app isn't known here.")),
    (
        "refusal.oauth_invalid_redirect",
        One("The redirect address isn't valid for this app."),
    ),
    (
        "notice.kernel.guardrail_tripped",
        One("Token {token} hit its {reason} guardrail and can only read until someone clears it"),
    ),
    (
        "notice.kernel.confirmation_requested",
        One("Your agent asks you to confirm {action} ({resource})"),
    ),
    (
        "refusal.confirm_owner",
        One("Only the person the agent acts for can confirm this request."),
    ),
    (
        "refusal.confirm_session",
        One(
            "Confirm this request signed in to the panel yourself, not through a token or while viewing as someone else.",
        ),
    ),
    (
        "refusal.confirmation_unavailable",
        One(
            "This request needs {owner}'s confirmation, and this panel has no browser sign-in where they could give it. Use a token that doesn't need confirmation (mode `full`), or run it on a panel with a web path.",
        ),
    ),
    (
        "refusal.approval_required",
        One("approval_required: this request now needs an approver's approval; ask again."),
    ),
    (
        "refusal.contract_changed",
        One("What this action does changed since it was requested; request it again."),
    ),
    (
        "refusal.contract_missing",
        One("This was requested before an upgrade and can't be checked against the current version; request it again."),
    ),
    (
        "refusal.limits_changed",
        One("This request no longer fits the action's current limits; request it again."),
    ),
    (
        "refusal.guardrail_clear",
        One("Only a person can clear a token's guardrail trip."),
    ),
    ("refusal.guardrail_not_tripped", One("This token isn't tripped.")),
    (
        "refusal.guardrail_trip_changed",
        One("This token's trip changed since you looked at it; look again before clearing it."),
    ),
    (
        "refusal.guardrail_tripped",
        One(
            "This token hit a guardrail and can only read now, so it can't do this now. Stop and tell the person responsible for it; only a person can clear the trip.",
        ),
    ),
    (
        "refusal.confirmation_unsupported",
        One(
            "This permanent delete needs the confirmation of the person you act for, and it can't wait for one here. Ask them to make the change.",
        ),
    ),
    (
        "rule.token_mode_conflict",
        One("A read-only token can't also ask for another access mode."),
    ),
    (
        "rule.bot_admin_role",
        One(
            "`{role}` is an admin role, which an agent or service that acts for nobody can't hold. Pick another role, or make it act for an admin.",
        ),
    ),
    (
        "rule.token_mode_delegated",
        One("Only a token that acts for a person can be in `standard` mode: nobody else could confirm for it."),
    ),
    (
        "rule.actor_id_reserved",
        One("Agent ids starting with `agent:user:` belong to delegated tokens."),
    ),
    (
        "rule.token_delegated_agent",
        One("A token that acts for a person is an agent token."),
    ),
    (
        "rule.token_delegated_id",
        One(
            "A delegated agent's id is `agent:<owner>/<label>`, the label made of lower-case letters, digits, `.`, `_` and `-` (at most 48).",
        ),
    ),
    (
        "refusal.token_delegate_self",
        One("You can only make a token that acts for yourself."),
    ),
    (
        "refusal.actor_id_taken",
        One("That agent id already belongs to another token's history; choose another label."),
    ),
    (
        "refusal.reserved_actor",
        One("An `agent:user:` id belongs to a delegated agent: it must carry the matching `on_behalf_of`."),
    ),
    // Explore: ad-hoc aggregates.
    (
        "explore.measure_shape",
        One("Use `count`, or `sum`, `avg`, `min`, `max` or `count_distinct` with a field: `sum:total`."),
    ),
    (
        "explore.by_shape",
        One("Use a field, or a date field with `hour`, `day`, `week` or `month`: `created_at:week`."),
    ),
    ("explore.by_count", One("Group by at most {max} fields.")),
    ("explore.over_shape", One("Give the name of a date field.")),
    (
        "explore.range_shape",
        One("Use `today`, `30d`, `mtd`, `qtd`, `ytd`, or `all`."),
    ),
    ("explore.top_range", One("Use a whole number from 1 to {max}.")),
    ("explore.format", One("Use `csv`, or leave it out for JSON.")),
    ("explore.unknown_parameter", One("Unknown parameter `{name}`.")),
    ("explore.given_twice", One("Give `{name}` once.")),
    ("explore.disabled", One("You can't explore {name}.")),
    (
        "explore.field_refused",
        One("You can't aggregate or group by `{name}`."),
    ),
    (
        "explore.two_dimensions",
        One("Group by at most one date and one other field."),
    ),
    ("explore.unit_needed", One("Give a unit: `{name}:day`.")),
    (
        "explore.min_max_grouped",
        One("The lowest and highest values can't be grouped; leave out `by`."),
    ),
    (
        "explore.over_is_the_date",
        One("With a date in `by`, the range applies to that date; leave out `over`."),
    ),
    (
        "explore.over_needed",
        One("Give `over`, the date field the range applies to."),
    ),
    (
        "explore.range_needed",
        One("Grouping by a date needs a range other than `all`."),
    ),
    ("explore.large_range", One("This table is large: choose a range.")),
    (
        "explore.hour_needs_timestamp",
        One("`{name}` has no hours; use `day`, `week` or `month`."),
    ),
    (
        "explore.top_unused",
        One("`top` applies only when grouping by a text or choice field."),
    ),
    (
        "explore.top_every_value",
        One("An average or a distinct count by `{name}` shows every value; leave out `top`."),
    ),
    ("explore.top_enum", One("`top` takes 2 to {max} for a choice field.")),
    ("explore.top_split", One("`top` takes 1 to {max} beside a date.")),
    (
        "explore.split_too_wide",
        One("`{name}` has more than {max} values (\"Empty\" included), so it can't be grouped beside a date."),
    ),
    (
        "explore.too_many_points",
        One("That is more than {max} points per series; use `{unit}` or a shorter range."),
    ),
    (
        "explore.not_computable",
        One("This aggregate can't be computed: {reason}."),
    ),
    (
        "explore.too_slow",
        One("This query took too long. Narrow the range or the filters."),
    ),
    // Bucketed and grouped metrics.
    ("metric.too_many_buckets", One("Too many buckets.")),
    (
        "metric.too_many_groups",
        One(
            "`{column}` has more than {max} distinct values here; filter the rows or group by a column with fewer values.",
        ),
    ),
    (
        "metric.too_many_rows",
        One("More than {max} rows to add exactly; filter the rows or shorten the period."),
    ),
    (
        "metric.json_distinct",
        One("`{column}` is stored as JSON, which can't be counted distinctly."),
    ),
    (
        "metric.json_group",
        One("`{column}` is stored as JSON, which can't be grouped."),
    ),
    (
        "metric.hourly_span",
        One("Hourly buckets cover at most {max} days; choose a shorter period."),
    ),
    (
        "metric.hourly_not_timestamp",
        One("`{column}` isn't a timestamp, so it has no hours."),
    ),
    // Board filters.
    (
        "board_filter.malformed_key",
        One("Write filters as `filter[name]=value`."),
    ),
    ("board_filter.repeated", One("The filter `{name}` is given twice.")),
    (
        "board_filter.not_object",
        One("Give filters as an object of names to values."),
    ),
    (
        "board_filter.wrong_type",
        One("Give a string, a list of strings, or null."),
    ),
    ("board_filter.unknown", One("There's no filter `{name}` here.")),
    (
        "board_filter.bad_dates",
        One("Give a range such as `30d`, `mtd`, or `2026-11-01..2026-11-30`, of 1 to 730 days."),
    ),
    ("board_filter.single", One("Choose one value.")),
    ("board_filter.not_option", One("`{value}` isn't one of the options.")),
    (
        "board_filter.range_bound",
        One("This item's period comes from the board's dates filter."),
    ),
    ("board_filter.fresh_one", One("`fresh` takes exactly one item.")),
    ("board_filter.fresh_value", One("Use `fresh=1`, or `true` in MCP.")),
    // Board and list items.
    ("item.ids_empty", One("Give at least one id.")),
    ("item.no_ranges", One("This item has no ranges.")),
    ("item.range_not_offered", One("This item doesn't offer that range.")),
    ("item.range_none_selected", One("No selected item offers that range.")),
    ("item.format", One("Must be `json` or `csv`.")),
    (
        "item.csv_one",
        One("`csv` exports one table item: name it alone in `{list}`."),
    ),
    (
        "metric.list_needs_resource",
        One("List arguments apply to one resource's synced metrics; give `resource`."),
    ),
];

static INDEX: LazyLock<HashMap<&'static str, Template>> = LazyLock::new(|| MESSAGES.iter().copied().collect());

/// The English template of `key`.
pub(crate) fn template(key: &str) -> Option<Template> {
    INDEX.get(key).copied()
}

/// `key`'s English with `params` filled in. An unknown key renders as itself (a test fails on any
/// `msg!` key the table lacks).
pub(crate) fn render(key: &str, params: &BTreeMap<&'static str, Value>) -> String {
    let Some(template) = template(key) else {
        debug_assert!(false, "backroom: the message key `{key}` isn't in i18n/messages.rs");
        return key.to_owned();
    };
    let text = match template {
        One(text) => text,
        Count(one, other) => {
            if params.get("count").and_then(Value::as_f64) == Some(1.0) {
                one
            } else {
                other
            }
        }
    };
    fill(text, |name| params.get(name).map(param_text))
}

/// A param as English text: a string as is, a number as JSON writes it, app text as its English.
pub(crate) fn param_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(object) => object.get("app").and_then(Value::as_str).unwrap_or_default().to_owned(),
        other => other.to_string(),
    }
}

/// `template` with each `{name}` replaced by `value(name)` (left as written when absent), and `{{` /
/// `}}` as literal braces.
pub(crate) fn fill(template: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '{' if chars.peek().is_some_and(|(_, next)| *next == '{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek().is_some_and(|(_, next)| *next == '}') => {
                chars.next();
                out.push('}');
            }
            '{' => match template[at + 1..].find('}') {
                Some(end) => {
                    let name = &template[at + 1..at + 1 + end];
                    match value(name) {
                        Some(text) => out.push_str(&text),
                        None => {
                            out.push('{');
                            out.push_str(name);
                            out.push('}');
                        }
                    }
                    for _ in 0..=name.chars().count() {
                        chars.next();
                    }
                }
                None => out.push('{'),
            },
            _ => out.push(c),
        }
    }
    out
}

/// The placeholder names a template uses (`{{` / `}}` excluded).
pub(crate) fn placeholders(template: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = template.replace("{{", "").replace("}}", "");
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}') else { break };
        names.push(rest[start + 1..start + end].to_owned());
        rest = rest[start + end + 1..].to_owned();
    }
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_dotted() {
        let mut seen = std::collections::HashSet::new();
        for (key, _) in MESSAGES {
            assert!(seen.insert(*key), "duplicate key {key}");
            assert!(key.contains('.'), "{key}");
        }
    }

    #[test]
    fn renders_params_counts_and_braces() {
        let params = BTreeMap::from([("count", Value::from(1))]);
        assert_eq!(
            render("rule.shape.too_short", &params),
            "Too short: at least 1 character."
        );
        let params = BTreeMap::from([("count", Value::from(3))]);
        assert_eq!(
            render("rule.shape.too_short", &params),
            "Too short: at least 3 characters."
        );
        assert_eq!(
            fill("{{a}} {b} {c}", |name| (name == "b").then(|| "B".to_owned())),
            "{a} B {c}"
        );
        let app = BTreeMap::from([("key", serde_json::json!({ "app": "Shop" }))]);
        assert_eq!(render("rule.shape.unknown_field", &app), "Unknown field: Shop.");
        assert_eq!(placeholders("{a} {{x}} {b} {a}"), ["a", "b"]);
    }
}
