//! Demo data. `db:seed` runs `database`, which fills every page: 30 people, 300 articles over the
//! last 90 days, a shop (25 suppliers, 150 products, about 3,000 orders), relations (tags,
//! "see also" links, product categories, trashed products), agent activity (tokens, edits,
//! refusals, and approvals in every state), a finished and a failed background run, and a few
//! notices for the bell. The big tables are inserted in
//! batches, so seeding takes a few seconds. Tests seed only `essentials`, which the walkthrough's
//! assertions count on.

mod activity;
mod archive;
mod essentials;
mod page_views;
mod people;
mod relations;
mod shop;

use laravel::db::seeder;

pub use activity::activity;
pub use archive::archive;
pub use essentials::essentials;
pub use page_views::{PAGE_VIEWS, page_views};
pub use people::people;
pub use relations::{OFF_SALE, TRASHED, relations};
pub use shop::shop;

/// Everything.
#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    essentials().await?;
    people().await?;
    archive().await?;
    shop().await?;
    relations().await?;
    activity().await?;
    page_views().await?;
    Ok(())
}
