//! The demo's console commands.

use std::collections::HashSet;
use std::process::Command;

use laravel::console::{Console, command};
use laravel::stream::TryStreamExt as _;

use crate::models::{Product, ShopSettings, Supplier, User};

/// Prefix backroom uses for uploaded panel files.
const UPLOAD_PREFIX: &str = "backroom/";

/// A 96 × 64 PNG (a solid accent colour): the product image the CLS run's record shows.
pub const SAMPLE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x60, 0x00, 0x00, 0x00, 0x40, 0x08, 0x02, 0x00, 0x00, 0x00, 0x6a, 0x56, 0xe5, 0x59, 0x00, 0x00, 0x00, 0x69, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xda, 0xed, 0xd0, 0x31, 0x0d, 0x00, 0x00, 0x08, 0x03, 0xb0, 0x39, 0x44, 0x08, 0x8a, 0x71,
    0x83, 0x03, 0x6e, 0x8e, 0x26, 0x55, 0xd0, 0x54, 0x0f, 0x87, 0x28, 0x10, 0x24, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04,
    0x09, 0x42, 0x90, 0x20, 0x41, 0x82, 0x04, 0x09, 0x12, 0x24, 0x08, 0x41, 0x82, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90,
    0x20, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04, 0x21, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04, 0x09,
    0x12, 0x84, 0x20, 0x41, 0x82, 0x04, 0x09, 0x12, 0x24, 0x48, 0x10, 0x82, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90, 0x20,
    0x41, 0x82, 0x10, 0x24, 0x48, 0x90, 0xa0, 0x7f, 0x16, 0x54, 0xe4, 0xca, 0x2c, 0x4c, 0x61, 0x13, 0x9c, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Deletes uploaded files under `backroom/` on `public` and `local` disks that no seeded record
/// references, so repeated demo resets do not leave orphaned objects behind.
async fn sweep_unreferenced_uploads() -> laravel::Result<usize> {
    let mut referenced = HashSet::new();
    for product in Product::query().get().await? {
        if let Some(key) = product.image {
            referenced.insert(key);
        }
    }
    for supplier in Supplier::query().get().await? {
        if let Some(key) = supplier.contract {
            referenced.insert(key);
        }
    }
    for settings in ShopSettings::query().get().await? {
        if let Some(key) = settings.logo {
            referenced.insert(key);
        }
    }

    let mut removed = 0;
    for disk_name in ["public", "local"] {
        let disk = laravel::storage::disk(disk_name)?;
        let stored: Vec<String> = disk
            .all_files(UPLOAD_PREFIX.trim_end_matches('/'))
            .try_collect()
            .await?;
        for key in stored {
            if key.starts_with(UPLOAD_PREFIX) && !referenced.contains(&key) {
                disk.delete(&key).await?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// Removes unreferenced panel uploads, then attaches a product image to the first product the
/// products list shows (by name), as the demo admin, unless it has one: the record the CLS run
/// (`ui/test/cls.browser.mjs`) opens. Run it after `db:seed`: the seeder runs in one transaction,
/// and an upload's reservation must commit first.
#[command("demo:images")]
pub async fn attach_images(console: &mut Console) -> laravel::Result<()> {
    let removed = sweep_unreferenced_uploads().await?;
    let panel = backroom::panel().await?;
    let admin = User::query()
        .filter(User::email.eq("admin@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no demo admin: run db:seed first"))?;
    let acting = panel.user(admin.id).await?;
    let product = Product::query()
        .order_by(Product::name.asc())
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no products: run db:seed first"))?;
    if product.image.is_some() {
        console.info(format!(
            "`{}` already has an image ({removed} unreferenced uploads removed).",
            product.name
        ));
        return Ok(());
    }
    let receipt = acting.upload("products", "image", "product.png", SAMPLE_PNG).await?;
    acting.update(&product).file(Product::image, &receipt).send().await?;
    console.success(format!(
        "Attached an image to `{}` ({removed} unreferenced uploads removed).",
        product.name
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

/// Runs `migrate:fresh --seed --force` followed by `demo:images` in fresh subprocesses.
pub fn run_reset_steps() -> laravel::Result<()> {
    run_self(&["migrate:fresh", "--seed", "--force"])?;
    run_self(&["demo:images"])?;
    Ok(())
}

/// Wipes and re-seeds the demo database, cleans unreferenced uploads, and re-attaches the sample
/// product image. Requires `--force` so it is never triggered accidentally.
#[command("demo:reset")]
pub async fn reset_demo(
    /// Confirm wiping and re-seeding the database.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if !force {
        return Err(laravel::Error::msg(
            "Refusing to reset the demo database without --force.",
        ));
    }
    run_reset_steps()?;
    crate::reset::clear_marker().await;
    console.success("Demo database reset and seeded.");
    Ok(())
}
