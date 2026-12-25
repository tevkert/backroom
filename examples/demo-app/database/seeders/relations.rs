use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use backroom::testing::travel_to;
use backroom::{Acting, BackroomResult};
use laravel::db::seeder;
use laravel::model::create;
use laravel::time::ToSpan;

use crate::models::{Article, Category, Product, Tag, User};

/// `(name, featured, color)`.
const TAGS: [(&str, bool, Option<&str>); 6] = [
    ("agents", true, Some("#2563eb")),
    ("rust", true, Some("#c2410c")),
    ("security", false, Some("#b91c1c")),
    ("release", false, Some("#15803d")),
    ("how-to", false, None),
    ("design", false, None),
];

/// `(name, description, the SKU prefixes it holds)`.
const CATEGORIES: [(&str, &str, &[&str]); 5] = [
    ("Kitchen", "Cups, bowls and towels.", &["CER-", "HOME-0102"]),
    ("Home", "Things for every room.", &["HOME-", "GEN-"]),
    ("Stationery", "Paper and desk things.", &["PAP-", "GDS-0401"]),
    ("Gifts", "Small presents.", &["GDS-", "CER-0203", "PAP-0303"]),
    (
        "Travel",
        "Bags and the things in them.",
        &["BAG-", "GDS-0402", "GDS-0404"],
    ),
];

/// The SKUs of the products the shop discontinued: trashed, with their orders kept. Both were on
/// sale, so an `ops` person (who lists only products on sale, and has no trash access) loses them
/// only because they're trashed.
pub const TRASHED: [&str; 2] = ["GDS-0403", "GEN-1003"];

/// A product taken off sale after it sold: live, with orders, but outside `ops`' scope.
pub const OFF_SALE: &str = "HOME-0101";

/// Relations: tags on articles (every fifth article, and the walkthrough's draft, has
/// none), "see also" links between articles, products placed in five categories, two trashed
/// products and one taken off sale after it sold. Run after `essentials` and `shop` (`archive`
/// adds articles to tag when it ran first).
///
/// The tags and the placements are writable in the panel, so Ada (the admin) made them through
/// backroom's kernel a week ago, when she organised the catalog: each article's tags are
/// one field delta, and each product's categories one `@attach.categories`, so every link has its
/// `relation.attached` audit row, and the products' `after_attach` hook numbers each category's
/// products in order. The "see also" links are read-only in the panel, so laravel's `attach` makes
/// them: the one exception.
#[seeder(without_events)]
pub async fn relations() -> laravel::Result<()> {
    let panel = backroom::panel().await?;
    let ada = User::query()
        .filter(User::email.eq("admin@example.com"))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no user admin@example.com"))?;
    let ada = panel.user(ada.id).await?;

    let mut tags = Vec::with_capacity(TAGS.len());
    for (name, featured, color) in TAGS {
        let color = color.map(str::to_owned);
        tags.push(create!(Tag { name, featured, color }).await?);
    }
    let mut categories = Vec::with_capacity(CATEGORIES.len());
    // After the two essential categories, in the same 1,024 steps.
    for (rank, (name, description, _)) in CATEGORIES.into_iter().enumerate() {
        let description = Some(description.to_owned());
        let position = (rank as i32 + 3) * 1024;
        categories.push(
            create!(Category {
                name,
                description,
                position
            })
            .await?,
        );
    }
    let articles = Article::query().order_by(Article::id).get().await?;
    let tags: Vec<i64> = tags.iter().map(|tag| tag.id).collect();
    let categories: Vec<i64> = categories.iter().map(|category| category.id).collect();
    let organised = laravel::now().checked_sub(7.days())?;
    travel_to(organised, organise(&ada, &articles, &tags, &categories)).await?;

    // "See also": each article after the first points at the one before it, every third one also
    // at the first.
    for (index, article) in articles.iter().enumerate().skip(1) {
        let mut related = vec![articles[index - 1].id];
        if index % 3 == 0 && index > 1 {
            related.push(articles[0].id);
        }
        article.related_articles().attach(related).await?;
    }

    Product::query()
        .filter(Product::sku.eq(OFF_SALE))
        .update()
        .active(false)
        .await?;
    Product::query()
        .filter(Product::sku.is_in(TRASHED))
        .update()
        .deleted_at(Some(laravel::now().timestamp()))
        .await?;
    Ok(())
}

/// Ada tags the articles (one field delta each) and places every product in its categories (one
/// `@attach.categories` each), as `tags` and `categories` (their keys, in `TAGS` / `CATEGORIES`
/// order) say.
async fn organise(ada: &Acting, articles: &[Article], tags: &[i64], categories: &[i64]) -> BackroomResult<()> {
    for (index, article) in articles.iter().enumerate() {
        if index % 5 == 0 || article.slug == "hello-backroom" {
            continue;
        }
        let count = 1 + index % 3;
        let picked: Vec<i64> = (0..count).map(|step| tags[(index + step * 2) % tags.len()]).collect();
        ada.resource("articles")
            .update(&article.id.to_string(), json!({ "tags": { "add": picked } }))
            .await?;
    }
    let products = Product::query().order_by(Product::id).get().await?;
    for (position, product) in products.iter().enumerate() {
        let mut placed = Vec::new();
        for (slot, (_, _, prefixes)) in CATEGORIES.iter().enumerate() {
            // Generated products go to Home, and every fourth one (by position, not id: ids keep
            // counting between tests on a server) also to Gifts.
            let generated_gift = slot == 3 && product.sku.starts_with("GEN-") && (position + 1) % 4 == 0;
            if generated_gift || prefixes.iter().any(|prefix| product.sku.starts_with(prefix)) {
                placed.push(categories[slot]);
            }
        }
        if placed.is_empty() {
            continue;
        }
        let request = ActionRequest::targets([product.id.to_string()]).input(json!({ "ids": placed }));
        ada.resource("products")
            .run("@attach.categories", request)
            .await?
            .completed()?;
    }
    Ok(())
}
