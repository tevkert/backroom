//! The upload ledger, `backroom_uploads`: one row per stored object, from before its
//! first byte until it is gone. Every transition is one conditional `UPDATE … WHERE id = ? AND
//! status = <expected> [AND …]` whose row count decides who won.

use laravel::db::schema::Blueprint;

/// The ledger table.
pub(crate) const TABLE: &str = "backroom_uploads";

/// A row's states.
pub(crate) mod status {
    /// Reserved; its bytes are being written.
    pub(crate) const WRITING: &str = "writing";
    /// Published: its token may be consumed until `deadline`.
    pub(crate) const READY: &str = "ready";
    /// Consumed by a write and bound to a record.
    pub(crate) const ATTACHED: &str = "attached";
    /// Let go of by a committed write; deleted after `deadline`.
    pub(crate) const DISCARDING: &str = "discarding";
    /// Claimed by the sweeper.
    pub(crate) const SWEEPING: &str = "sweeping";
}

/// What a row is for (the `purpose` column).
pub(crate) mod purpose {
    /// A resource file field's upload (every row from an older release).
    pub(crate) const FIELD: &str = "field";
    /// An action's upload input.
    pub(crate) const ACTION_INPUT: &str = "action_input";
    /// A file an action body staged.
    pub(crate) const ARTIFACT: &str = "artifact";
}

/// The ledger's columns; the migration adds its indexes.
pub(crate) fn define(table: &mut Blueprint) {
    table.string("id").length(64).primary();
    table.string("panel").length(128).default("main");
    table.string("tenant").length(64).nullable();
    // What the row is for: one of [`purpose`].
    table.string("purpose").length(16).default(purpose::FIELD);
    table.string("token_hash").length(64);
    table.string("actor_kind").length(16);
    table.string("actor_id").length(128);
    // The impersonation its token belongs to, so neither the person's own session nor another
    // impersonation can consume it.
    table.string("impersonation_id").length(64).nullable();
    table.string("resource").length(128);
    table.string("target").length(128);
    table.string("disk").length(64);
    table.string("destination").length(32);
    table.string("object_key").length(1024);
    table.string("parent").length(255);
    table.string("object_hash").length(64);
    table.string("client_name").length(255);
    table.string("content_type").length(127);
    table.big_integer("size");
    table.string("status").length(16);
    table.boolean("tombstone").default(false);
    table.integer("claim").default(0);
    table.string("record_key").length(128).nullable();
    table.timestamp("created_at");
    table.timestamp("deadline");
    table.timestamp("purge_after").nullable();
    table.timestamp("attached_at").nullable();
    table.timestamp("claimed_at").nullable();
}
