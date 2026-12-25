//! The showcase's data: four people, eight products and fifteen orders, all constants, so every
//! walkthrough step, browser flow and golden names its records by email, SKU or number.
//! `migrate:fresh --seed` runs `database`; the delivery notes come after it, from
//! `order-ops:documents`, because an upload's reservation must commit before it is attached.

mod catalog;
mod orders;
mod people;

use laravel::db::seeder;

pub use catalog::catalog;
pub use orders::orders;
pub use people::people;

/// Everything, in one transaction.
#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    people().await?;
    catalog().await?;
    orders().await?;
    Ok(())
}
