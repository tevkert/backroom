use laravel::db::Transaction;
use laravel::db::schema::Blueprint;

/// Writes a table's columns and primary key.
type Define = fn(&mut Blueprint);

/// Every table. Its other indexes are in [`INDEXES`].
const TABLES: [(&str, Define); 15] = [
    ("backroom_tokens", tokens),
    ("backroom_approvals", approvals),
    ("backroom_audit_logs", audit_logs),
    ("backroom_runs", runs),
    ("backroom_action_keys", action_keys),
    ("backroom_quotas", quotas),
    ("backroom_notifications", notifications),
    ("backroom_notification_recipients", notification_recipients),
    ("backroom_notification_reads", notification_reads),
    (crate::files::ledger::TABLE, crate::files::ledger::define),
    (crate::files::artifacts::TABLE, crate::files::artifacts::define),
    (crate::impersonation::TABLE, crate::impersonation::define),
    (crate::oauth::flows::TABLE, crate::oauth::flows::define),
    (crate::oauth::clients::TABLE, crate::oauth::clients::define),
    (crate::tenancy::ACTOR_TENANTS, actor_tenants),
];

/// An index that allows each value once.
const UNIQUE: bool = true;
/// One that doesn't.
const PLAIN: bool = false;

/// `(table, index, unique, columns)`.
const INDEXES: &[(&str, &str, bool, &[&str])] = &[
    ("backroom_tokens", "backroom_tokens_token_hash_unique", UNIQUE, &["token_hash"]),
    ("backroom_tokens", "idx_backroom_tokens_on_behalf_of", PLAIN, &["on_behalf_of"]),
    ("backroom_tokens", "idx_backroom_tokens_oauth_client", PLAIN, &["oauth_client_id"]),
    // A retry key names its resource, so actions of one name on two resources never share one.
    (
        "backroom_approvals",
        "uq_backroom_approvals_panel_resource_key",
        UNIQUE,
        &[
            "panel",
            "requested_by_kind",
            "requested_by_id",
            "resource_slug",
            "action_name",
            "idempotency_key",
        ],
    ),
    ("backroom_approvals", "idx_backroom_approvals_status_exp", PLAIN, &["status", "expires_at"]),
    ("backroom_approvals", "idx_backroom_approvals_tenant_status", PLAIN, &["tenant", "status"]),
    (
        "backroom_approvals",
        "idx_backroom_approvals_confirm_by_status",
        PLAIN,
        &["confirm_by_id", "status"],
    ),
    (
        "backroom_approvals",
        "idx_backroom_approvals_on_behalf_of_status",
        PLAIN,
        &["on_behalf_of", "status"],
    ),
    // The `_newest` indexes are the order the approvals, audit and runs lists read in, so a first
    // page on a million rows reads an index instead of sorting the table.
    ("backroom_approvals", "idx_backroom_approvals_newest", PLAIN, &["created_at", "id"]),
    ("backroom_audit_logs", "idx_backroom_audit_logs_newest", PLAIN, &["created_at", "id"]),
    (
        "backroom_audit_logs",
        "idx_backroom_audit_logs_actor_newest",
        PLAIN,
        &["actor_id", "created_at", "id"],
    ),
    (
        "backroom_audit_logs",
        "idx_backroom_audit_logs_resource_newest",
        PLAIN,
        &["resource_slug", "created_at", "id"],
    ),
    ("backroom_audit_logs", "idx_backroom_audit_resource", PLAIN, &["resource_slug", "record_id"]),
    ("backroom_audit_logs", "idx_backroom_audit_subject", PLAIN, &["resource_slug", "subject_id"]),
    ("backroom_audit_logs", "idx_backroom_audit_logs_impersonator", PLAIN, &["impersonator_id"]),
    ("backroom_audit_logs", "idx_backroom_audit_logs_on_behalf_of", PLAIN, &["on_behalf_of"]),
    (
        "backroom_runs",
        "uq_backroom_runs_panel_request",
        UNIQUE,
        &[
            "panel",
            "requested_by_kind",
            "requested_by_id",
            "resource_slug",
            "action_name",
            "idempotency_key",
        ],
    ),
    (
        "backroom_runs",
        "idx_backroom_runs_requester",
        PLAIN,
        &["requested_by_kind", "requested_by_id", "status"],
    ),
    ("backroom_runs", "idx_backroom_runs_status", PLAIN, &["status", "dispatched_at"]),
    ("backroom_runs", "idx_backroom_runs_approval", PLAIN, &["approval_id"]),
    ("backroom_runs", "idx_backroom_runs_newest", PLAIN, &["queued_at", "id"]),
    ("backroom_runs", "idx_backroom_runs_tenant_status", PLAIN, &["tenant", "status"]),
    ("backroom_runs", "idx_backroom_runs_on_behalf_of", PLAIN, &["on_behalf_of"]),
    // A run's page finds its notice by run, an approval's by approval.
    ("backroom_notifications", "idx_backroom_notifications_run", PLAIN, &["run_id"]),
    ("backroom_notifications", "idx_backroom_notifications_approval", PLAIN, &["approval_id"]),
    ("backroom_notifications", "uq_backroom_notifications_dedupe", UNIQUE, &["dedupe_key"]),
    ("backroom_uploads", "uq_backroom_uploads_token", UNIQUE, &["token_hash"]),
    ("backroom_uploads", "uq_backroom_uploads_object", UNIQUE, &["object_hash"]),
    (
        "backroom_uploads",
        "idx_backroom_uploads_due",
        PLAIN,
        &["disk", "destination", "status", "deadline"],
    ),
    ("backroom_uploads", "idx_backroom_uploads_tombstones", PLAIN, &["tombstone", "claimed_at"]),
    (
        "backroom_uploads",
        "idx_backroom_uploads_record",
        PLAIN,
        &["resource", "target", "record_key"],
    ),
    (
        "backroom_uploads",
        "idx_backroom_uploads_prefix",
        PLAIN,
        &["status", "resource", "target", "parent"],
    ),
    (
        "backroom_uploads",
        "idx_backroom_uploads_purpose",
        PLAIN,
        &["record_key", "purpose", "status"],
    ),
    // The sweeper's `attached` rows: an immediate run's inputs past `purge_after`, and artifacts
    // past their deadline. Led by `purpose`, so a file field's `attached` rows (most of them) are
    // never scanned.
    (
        "backroom_uploads",
        "idx_backroom_uploads_inputs_due",
        PLAIN,
        &["purpose", "status", "purge_after"],
    ),
    (
        "backroom_uploads",
        "idx_backroom_uploads_artifacts_due",
        PLAIN,
        &["purpose", "status", "deadline"],
    ),
    // `backroom:prune` deletes every panel's expired rows at once.
    ("backroom_artifacts", "idx_backroom_artifacts_expires", PLAIN, &["expires_at"]),
    ("backroom_impersonations", "uq_backroom_impersonations_live", UNIQUE, &["live_key"]),
    ("backroom_impersonations", "idx_backroom_impersonations_expiry", PLAIN, &["expires_at"]),
    ("backroom_impersonations", "idx_backroom_impersonations_session", PLAIN, &["session_hash"]),
    ("backroom_oauth_flows", "uq_backroom_oauth_flows_secret", UNIQUE, &["secret_hash"]),
    ("backroom_oauth_flows", "idx_backroom_oauth_flows_expiry", PLAIN, &["expires_at"]),
    ("backroom_oauth_flows", "idx_backroom_oauth_flows_client", PLAIN, &["client_id"]),
    ("backroom_oauth_clients", "idx_backroom_oauth_clients_used", PLAIN, &["last_used_at"]),
];

/// Backroom's tables. MySQL commits each DDL statement on its own, so a run that failed partway
/// leaves some of them behind: every table and index is guarded, and the exact columns are
/// redefined outside the guards, so the next `migrate` completes the rest.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A fresh install's boot skipped the MySQL settings check (no database yet).
    crate::storage::check_mysql_settings_in(tx).await?;
    for (table, define) in TABLES {
        if !tx.schema().has_table(table).await? {
            tx.schema().create(table, define).await?;
        }
        crate::storage::exact_on_mysql(tx, table).await?;
    }
    for (table, name, unique, columns) in INDEXES {
        if tx.schema().has_index(*table, *name).await? {
            continue;
        }
        tx.schema()
            .alter(*table, |blueprint| {
                if *unique {
                    blueprint.unique(columns.to_vec()).name(*name);
                } else {
                    blueprint.index(columns.to_vec()).name(*name);
                }
            })
            .await?;
    }
    Ok(())
}

/// The panel a row belongs to. In the primary keys it comes first.
fn panel(table: &mut Blueprint) {
    table.string("panel").length(128).default("main");
}

fn tokens(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    panel(table);
    table.string("name").length(128);
    table.string("actor_id").length(128);
    table.string("actor_kind").length(16);
    table.json("roles");
    // An agent's or service's claims, fixed at mint (`NULL`: none).
    table.text("claims_json").nullable();
    table.boolean("read_only").default(false);
    table.string("access_mode").length(16).default("full");
    // The person a delegated token acts for.
    table.string("on_behalf_of").length(128).nullable();
    table.string("oauth_client_id").length(64).nullable();
    table.string("oauth_resource").length(16).nullable();
    table.string("token_prefix").length(16);
    table.string("token_hash").length(64);
    // The circuit breaker: the mode a guardrail stepped the token down to, when, why, and the
    // request that tripped it.
    table.string("tripped_mode").length(16).nullable();
    table.timestamp("tripped_at").nullable();
    table.string("tripped_reason").length(128).nullable();
    table.string("tripped_trace").length(64).nullable();
    table.timestamp("expires_at").nullable();
    table.timestamp("last_used_at").nullable();
    table.timestamp("revoked_at").nullable();
    table.string("created_by_id").length(128);
    table.timestamp("created_at");
}

fn approvals(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    panel(table);
    table.string("tenant").length(64).nullable();
    table.string("idempotency_key").length(128);
    table.string("request_hash").length(64);
    table.string("resource_slug").length(128);
    table.string("action_name").length(128);
    table.string("side_effect").length(16);
    // What the action did when the work was requested, so deciding it can tell whether the action
    // changed since.
    table.text("contract_json").nullable();
    table.json("target_ids");
    table.text("target_query").nullable();
    table.string("target_etag").length(64);
    table.text("target_hashes_json").nullable();
    table.json("input");
    table.json("diff_preview").nullable();
    // Why the requester asks, in their own words.
    table.text("request_reason").nullable();
    table.json("approver_roles");
    // The person who confirms a delegated agent's request.
    table.string("confirm_by_id").length(128).nullable();
    table.string("status").length(16);
    table.string("requested_by_id").length(128);
    table.string("requested_by_kind").length(16);
    table.json("requested_roles");
    table.string("requested_token_id").length(64).nullable();
    table.string("on_behalf_of").length(128).nullable();
    table.string("approved_by_id").length(128).nullable();
    table.text("decision_reason").nullable();
    table.json("result").nullable();
    table.string("run_id").length(64).nullable();
    table.string("surface").length(16).nullable();
    table.string("trace_id").length(64).nullable();
    // The requester's language. Text: a language tag has no length limit.
    table.text("locale").nullable();
    table.timestamp("expires_at");
    table.timestamp("decided_at").nullable();
    table.timestamp("created_at");
}

fn audit_logs(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    panel(table);
    table.string("trace_id").length(64);
    table.string("surface").length(16);
    table.string("actor_id").length(128);
    table.string("actor_kind").length(16);
    table.string("token_id").length(64).nullable();
    table.string("access_mode").length(16).nullable();
    table.string("on_behalf_of").length(128).nullable();
    // Who really acted, while viewing as someone else.
    table.string("impersonator_id").length(128).nullable();
    table.string("requested_by_id").length(128).nullable();
    table.string("requested_by_kind").length(16).nullable();
    table.string("approved_by_id").length(128).nullable();
    table.string("event").length(64);
    table.string("resource_slug").length(128).nullable();
    table.string("record_id").length(128).nullable();
    table.string("subject_id").length(128).nullable();
    table.string("subject_title").length(255).nullable();
    table.string("action_name").length(128).nullable();
    table.string("outcome").length(24);
    table.json("before").nullable();
    table.json("after").nullable();
    table.timestamp("created_at");
}

fn runs(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    panel(table);
    table.string("tenant").length(64).nullable();
    table.string("idempotency_key").length(128);
    table.string("request_hash").length(64);
    table.string("resource_slug").length(128);
    table.string("action_name").length(128);
    table.string("side_effect").length(16);
    table.text("contract_json").nullable();
    table.text("target_ids_json");
    table.text("target_query_json").nullable();
    table.integer("matched_count").nullable();
    table.text("target_hashes_json").nullable();
    table.string("approved_target_etag").length(64).nullable();
    table.text("input_json");
    table.string("status").length(16);
    table.integer("attempt").default(0);
    table.timestamp("start_by");
    table.integer("dispatch_seq").default(1);
    table.timestamp("dispatched_at");
    table.integer("timeout_seconds");
    table.string("queue_connection").length(64).nullable();
    table.string("queue_name").length(64).nullable();
    table.integer("progress_total").nullable();
    table.integer("progress_done").default(0);
    table.integer("progress_failed").default(0);
    table.integer("progress_skipped").default(0);
    table.string("note").length(200).nullable();
    table.text("outcomes_json").nullable();
    table.text("result_json").nullable();
    table.text("error_json").nullable();
    table.string("requested_by_kind").length(16);
    table.string("requested_by_id").length(128);
    table.text("requested_roles_json");
    table.string("requested_token_id").length(64).nullable();
    table.string("on_behalf_of").length(128).nullable();
    // What let it run: nobody had to agree, an approval, or its person's confirmation.
    table.string("grant_kind").length(16).default("none");
    table.string("approval_id").length(64).nullable();
    table.string("approved_by_kind").length(16).nullable();
    table.string("approved_by_id").length(128).nullable();
    table.timestamp("approved_at").nullable();
    table.text("approver_roles_json").nullable();
    table.string("surface").length(16);
    table.string("trace_id").length(64);
    table.text("locale").nullable();
    table.timestamp("cancel_requested_at").nullable();
    table.string("cancel_requested_by_kind").length(16).nullable();
    table.string("cancel_requested_by_id").length(128).nullable();
    table.timestamp("heartbeat_at").nullable();
    table.timestamp("queued_at");
    table.timestamp("started_at").nullable();
    table.timestamp("finished_at").nullable();
}

fn action_keys(table: &mut Blueprint) {
    panel(table);
    table.string("actor_kind").length(16);
    table.string("actor_id").length(128);
    table.string("resource_slug").length(128);
    table.string("action_name").length(128);
    table.string("idempotency_key").length(128);
    table.string("tenant").length(64).nullable();
    table.string("on_behalf_of").length(128).nullable();
    table.string("request_hash").length(64);
    table.string("receipt").length(80);
    // The record a keyed create wrote, so a retry answers that record. Payload only: a replay
    // reads the row by its primary key.
    table.text("created_record_id").nullable();
    table.string("state").length(16).nullable();
    table.string("reveal_label").length(80).nullable();
    // Written once by the claim; settle and release match it.
    table.string("claim_id").length(64).nullable();
    table.timestamp("created_at");
    table.timestamp("finished_at").nullable();
    table
        .primary([
            "panel",
            "actor_kind",
            "actor_id",
            "resource_slug",
            "action_name",
            "idempotency_key",
        ])
        .name("pk_backroom_action_keys");
}

fn quotas(table: &mut Blueprint) {
    panel(table);
    table.string("actor_kind").length(16);
    table.string("actor_id").length(128);
    table.string("name").length(32);
    table.big_integer("window_start");
    // 64 bits: an hourly upload window counts bytes.
    table.big_integer("count");
    table
        .primary(["panel", "actor_kind", "actor_id", "name", "window_start"])
        .name("pk_backroom_quotas");
}

fn notifications(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    panel(table);
    table.string("tenant").length(64).nullable();
    table.string("title").length(200);
    // Backroom's own wording by key, beside its English (`NULL` for an app's notice).
    table.text("title_i18n").nullable();
    table.text("body").nullable();
    table.text("body_i18n").nullable();
    table.string("tone").length(16);
    table.text("link_json").nullable();
    table.string("sender_kind").length(16).nullable();
    table.string("sender_id").length(128).nullable();
    table.string("run_id").length(64).nullable();
    table.string("approval_id").length(64).nullable();
    // Writes one of backroom's own notices once.
    table.string("dedupe_key").length(64).nullable();
    table.string("trace_id").length(64);
    table.timestamp("created_at");
}

fn notification_recipients(table: &mut Blueprint) {
    table.string("notification_id").length(64);
    table.string("kind").length(8);
    table.string("value").length(128);
    table.timestamp("created_at");
    table
        .primary(["kind", "value", "created_at", "notification_id"])
        .name("pk_backroom_notification_recipients");
}

fn notification_reads(table: &mut Blueprint) {
    table.string("actor_kind").length(16);
    table.string("actor_id").length(128);
    table.string("notification_id").length(64);
    table.timestamp("read_at");
    // The "read all" that wrote the receipt (a fresh ID per call), so its reply lists exactly the
    // notices it marked; NULL for a notice marked read on its own.
    table.string("batch").length(64).nullable();
    table
        .primary(["actor_kind", "actor_id", "notification_id"])
        .name("pk_backroom_notification_reads");
}

/// The tenant each agent or service id is bound to.
fn actor_tenants(table: &mut Blueprint) {
    panel(table);
    table.string("actor_kind").length(16);
    table.string("actor_id").length(128);
    table.string("tenant").length(64).nullable();
    table.timestamp("created_at");
    table
        .primary(["panel", "actor_kind", "actor_id"])
        .name("pk_backroom_actor_tenants");
}
