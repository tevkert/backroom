use laravel::db::Transaction;

/// Refund requests customers file in the portal. `open_order_id` holds the order while
/// the request is pending and is NULL after, so its unique index allows one pending request per
/// order on every database (no partial indexes needed).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("refund_requests", |table| {
            table.id();
            table.uuid("order_id").index();
            table.big_integer("user_id");
            table.text("reason");
            table.string("status");
            table.uuid("open_order_id").nullable().unique();
            table.text("decision_note").nullable();
            table.timestamp("decided_at").nullable();
            table.timestamps();
            table.index(["user_id", "created_at"]).name("idx_refund_requests_user");
        })
        .await
}
