//! Suppliers: reference data. Off the sidebar (⌘K and each product's supplier link reach them),
//! and each supplier's page lists its products. The list counts each supplier's products and
//! their units in stock, of the products the viewer can see. An admin rotates a supplier's
//! portal key and is shown the new key once; a reindex runs in the background after an admin
//! approves it. Archive is the action orders use too: an archived supplier leaves the
//! panel.

use backroom::prelude::*;
use laravel::model::Column;
use laravel::time::Timestamp;

use super::archiving::{Archivable, archive};
use crate::models::{Product, Supplier};

#[backroom::resource]
impl ModelResource for Supplier {
    fn options(o: &mut Options<Self>) {
        o.icon("truck")
            .group("Shop")
            .navigation(false)
            .subtitle(Supplier::website)
            .related(Product::supplier_id);
        // Two buttons on each row, drawn as icons alone (their names show on hover).
        o.row_buttons(("reindex", "@edit")).icons_only();
        // A review page beside the contract, and an identity card on top of the forms; the rest of
        // each form (vetting, the contract upload) stays as it is.
        o.screens(|s| {
            s.detail("demo-supplier-review").label("Review");
            let identity = (
                Supplier::name,
                Supplier::website,
                Supplier::contact_email,
                Supplier::country,
            );
            s.create("demo-supplier-form", identity).label("Identity");
            s.edit("demo-supplier-form", identity).label("Identity");
        });
    }

    /// Archived suppliers are out of every list, label, picker, and export, and their pages are a
    /// 404.
    fn base_query() -> Option<Clause<Self>> {
        Some(field(Supplier::archived_at).is_null())
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::archived_at).read_only().hide_on_create();
        f.field(Supplier::name).rules(rules![unique]);
        f.field(Supplier::website).url().rules(rules![url]);
        f.field(Supplier::contact_email)
            .label("Contact")
            .email()
            .rules(rules![email]);
        // Where it ships from (products filter by it).
        f.field(Supplier::country)
            .help("ISO 3166-1 alpha-2, such as NL.")
            .rules(rules![min_length(2), max_length(2)])
            .optional_on_index();
        // A single-column panel, a `Date` presence toggle and Markdown notes.
        f.panel("Vetting", |f| {
            f.field(Supplier::verified_on)
                .label("Verified")
                .toggle()
                .optional_on_index();
            f.field(Supplier::notes).markdown().hide_on_index();
        })
        .columns(1);
        // A private, non-image file that backroom never deletes.
        f.field(Supplier::contract)
            .label("Contract")
            .file([Accept::PDF, Accept::text(["csv"])])
            .disk("local")
            .directory("contracts")
            .keep_files()
            .read_roles(["admin"])
            .write_roles(["admin"]);
        // Per viewer: `ops` counts only products on sale; nobody counts trashed ones.
        f.count("products", Product::supplier_id)
            .label("Products")
            .help("The products you can see.")
            .show_on_index();
        f.sum("units_in_stock", Product::supplier_id, Product::stock)
            .label("Units in stock")
            .show_on_index();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ops"], Ops::READ | Ops::ACTIONS)
            .allow(["catalog"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![rotate_key, reindex, archive::<Self>(), attach_documents]
    }

    /// Products keep existing when their supplier goes; they lose the link.
    async fn after_delete(_ctx: &AdminContext, supplier: &Self) -> backroom::Result<()> {
        Product::query()
            .filter(Product::supplier_id.eq(Some(supplier.id)))
            .update()
            .supplier_id(None::<i64>)
            .await?;
        Ok(())
    }
}

/// A stand-in for the suppliers' portal API. Like real providers that take an idempotency key, it
/// answers a repeated request key with the key that request already issued instead of rotating
/// again, so a retried rotation can't leave the supplier with a key nobody saw.
mod portal {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex, PoisonError};

    static ISSUED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

    /// Rotates `supplier`'s key, once per `request_key`.
    pub fn rotate(supplier: i64, request_key: &str) -> String {
        ISSUED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(request_key.to_owned())
            .or_insert_with(|| format!("sup_{supplier}_{}", laravel::str::random(32)))
            .clone()
    }
}

/// Rotates the supplier's portal key and shows the new one once. People only, at once: a secret is
/// never stored, so it can't wait for an approval or a worker. A repeat of the request answers
/// `already_ran` (or `outcome_unknown` when the first attempt's fate is unclear) and never rotates
/// twice; the portal call carries a stable request key either way.
#[backroom::action(
    mutating,
    roles("admin"),
    reveals,
    confirm = "Rotate this supplier's portal key? The old key stops working.",
    button = "Rotate key",
    show(row, detail)
)]
pub async fn rotate_key(supplier: One<Supplier>, call: CallKey) -> backroom::Result<ActionResponse> {
    let key = portal::rotate(supplier.key(), &call.stable("rotate-key"));
    Ok(ActionResponse::message("The portal key is rotated.").reveal(
        Secret::new("Portal API key", key).note("Paste it into the supplier's portal settings; it isn't shown again."),
    ))
}

/// Rebuilds the product index of each supplier, in the background, once an admin approves it.
/// Editing a supplier while the request waits makes it stale instead of running.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    queued,
    approval(by("admin")),
    button = "Reindex",
    icon = "refresh-cw",
    show(bulk, row, detail)
)]
pub async fn reindex(suppliers: Targets<Supplier>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.total(suppliers.len());
    let today = laravel::now().date();
    for chunk in suppliers.chunks(10) {
        chunk
            .run(async |rows: Vec<Supplier>| {
                let mut changed = 0;
                for supplier in rows {
                    let products = Product::query()
                        .filter(Product::supplier_id.eq(Some(supplier.id)))
                        .count()
                        .await?;
                    changed += Supplier::query()
                        .filter(Supplier::id.eq(supplier.id))
                        .update()
                        .notes(Some(format!("{products} products indexed on {today}.")))
                        .await?;
                }
                Ok::<u64, laravel::Error>(changed)
            })
            .await?;
        progress.checkpoint().await?;
    }
    Ok(ActionResponse::message("Reindexed.").view(progress.summary()))
}

// A queued list file input.
/// Attaches up to ten PDFs (certificates, price agreements) to a supplier, in the background.
/// There is no record field to move them into: it reads each file and notes what it got.
#[backroom::action(
    mutating,
    roles("admin", "ops"),
    queued,
    button = "Attach documents",
    show(row, detail),
    uploads(docs = ActionUpload::new(Accept::PDF).max_files(10))
)]
pub async fn attach_documents(
    ctx: &AdminContext,
    suppliers: Targets<Supplier>,
    #[input] docs: Vec<Upload>,
) -> backroom::Result<ActionResponse> {
    let mut facts = Vec::new();
    for doc in &docs {
        let bytes = doc.bytes(ctx).await?;
        // A rough page count: each page object names its type, `/Type /Page` (the page tree's
        // `/Type /Pages` isn't one).
        let pages = bytes
            .windows(12)
            .filter(|window| window.starts_with(b"/Type /Page") && !window[11].is_ascii_alphanumeric())
            .count();
        facts.push(format!(
            "{} ({} KB, about {})",
            doc.name(),
            doc.size().div_ceil(1024),
            super::price_files::counted(pages as u64, "page", "pages")
        ));
    }
    let note = format!("Documents received on {}: {}.", laravel::now().date(), facts.join("; "));
    let changed = Supplier::query()
        .filter(Supplier::id.is_in(suppliers.keys()))
        .update()
        .notes(Some(note))
        .await?;
    Ok(ActionResponse::message(format!(
        "Attached {} documents to {changed} suppliers.",
        docs.len()
    )))
}

/// Suppliers share the generic `archive`; only the stamp gates it.
impl Archivable for Supplier {
    const NOUNS: (&'static str, &'static str) = ("supplier", "suppliers");
    const ARCHIVED_AT: Column<Self, Option<Timestamp>> = Supplier::archived_at;
    type Gate = Option<Timestamp>;
    const GATE: Column<Self, Option<Timestamp>> = Supplier::archived_at;

    async fn stamp(rows: Vec<Self>) -> laravel::Result<u64> {
        let keys: Vec<_> = rows.iter().map(|supplier| supplier.id).collect();
        Supplier::query()
            .filter(Supplier::id.is_in(keys))
            .update()
            .archived_at(Some(laravel::now().timestamp()))
            .await
    }
}
