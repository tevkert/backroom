//! `order-ops:documents` and `order-ops:reset`: sample delivery notes and hosted-demo reset.

use std::process::Command;

use laravel::console::{Console, command};
use laravel::stream::TryStreamExt as _;
use sha2::{Digest as _, Sha256};

use crate::models::{Order, User};

/// Hosted-demo settings, loaded in `app::configure_mode`.
#[derive(Clone, Copy, Debug)]
pub struct Demo {
    /// Minutes without a request before a changed showcase resets itself (0 disables).
    pub reset_idle_minutes: u64,
}

/// The disk the delivery notes live on, and the key prefix the panel stores them under.
const DISK: &str = "local";
const PREFIX: &str = "backroom/delivery-notes/";

/// Each sample delivery note: the order it belongs to, its file name and its bytes.
pub const SAMPLES: [(&str, &str, &[u8]); 2] = [
    (
        "OP-1006",
        "delivery-note-OP-1006.png",
        include_bytes!("../samples/delivery-note-OP-1006.png"),
    ),
    (
        "OP-1007",
        "delivery-note-OP-1007.png",
        include_bytes!("../samples/delivery-note-OP-1007.png"),
    ),
];

/// What one run of [`documents`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Documents {
    /// Stored delivery notes no order referenced, deleted.
    pub removed: usize,
    /// Samples uploaded and attached.
    pub attached: usize,
    /// Orders whose stored note already was the sample.
    pub kept: usize,
}

/// Removes the delivery notes no order references (what a dropped database leaves on disk), then
/// attaches each sample to its order as Ben, through the panel, so the file is checked, stored and
/// audited exactly as Ben's own upload. An order that already has the sample's bytes is left
/// alone, so a second run changes nothing.
///
/// # Errors
///
/// When Ben or a sample's order is missing (seed first), or the disk or the panel fails.
pub async fn documents() -> laravel::Result<Documents> {
    let mut done = Documents::default();
    let disk = laravel::storage::disk(DISK)?;
    let referenced: Vec<String> = Order::query()
        .get()
        .await?
        .into_iter()
        .filter_map(|order| order.delivery_note)
        .collect();
    let stored: Vec<String> = disk.all_files(PREFIX.trim_end_matches('/')).try_collect().await?;
    for key in stored {
        if key.starts_with(PREFIX) && !referenced.contains(&key) {
            disk.delete(&key).await?;
            done.removed += 1;
        }
    }

    let ben = User::query()
        .filter(User::email.eq("ben@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no Ben: run `migrate:fresh --seed --force` first"))?;
    let panel = backroom::panel().await?;
    let acting = panel.user(ben.id).await?;
    for (number, name, bytes) in SAMPLES {
        let order = Order::query()
            .filter(Order::number.eq(number))
            .first()
            .await?
            .ok_or_else(|| {
                laravel::Error::msg(format!("no order {number}: run `migrate:fresh --seed --force` first"))
            })?;
        if let Some(key) = &order.delivery_note
            && disk.exists(key).await?
            && Sha256::digest(disk.get(key).await?) == Sha256::digest(bytes)
        {
            done.kept += 1;
            continue;
        }
        let receipt = acting.upload("orders", "delivery_note", name, bytes).await?;
        acting
            .update(&order)
            .file(Order::delivery_note, &receipt)
            .send()
            .await?;
        done.attached += 1;
    }
    Ok(done)
}

/// Attaches the sample delivery notes. Run it after `migrate:fresh --seed --force`: the seeder
/// runs in one transaction, and an upload's reservation must commit before it is attached.
#[command("order-ops:documents")]
pub async fn attach_documents(console: &mut Console) -> laravel::Result<()> {
    let done = documents().await?;
    console.success(format!(
        "Delivery notes: {} attached, {} already in place, {} unreferenced removed.",
        done.attached, done.kept, done.removed
    ));
    Ok(())
}

fn run_self(args: &[&str]) -> laravel::Result<()> {
    let exe = std::env::current_exe()?;
    let status = Command::new(&exe).args(args).status()?;
    if !status.success() {
        return Err(laravel::Error::msg(format!(
            "`{} {}` failed with status {status}",
            exe.display(),
            args.join(" ")
        )));
    }
    Ok(())
}

/// Runs `migrate:fresh --seed --force` followed by `order-ops:documents` in fresh subprocesses.
pub fn run_reset_steps() -> laravel::Result<()> {
    run_self(&["migrate:fresh", "--seed", "--force"])?;
    run_self(&["order-ops:documents"])?;
    Ok(())
}

/// Wipes and re-seeds the showcase database, removes unreferenced delivery notes, and re-attaches
/// the sample documents. Requires `--force` so it is never triggered accidentally.
#[command("order-ops:reset")]
pub async fn reset_demo(
    /// Confirm wiping and re-seeding the database.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if !force {
        return Err(laravel::Error::msg(
            "Refusing to reset the showcase database without --force.",
        ));
    }
    run_reset_steps()?;
    crate::reset::clear_marker().await;
    console.success("Order Operations database reset and seeded.");
    Ok(())
}
