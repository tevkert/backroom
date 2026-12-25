use laravel::db::seeder;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::time::civil::date;

use crate::models::Product;

/// `(sku, name, price in cents, sale price in cents, stock)`. Only `OPS-003` is on sale, until a
/// date no test reaches, so its sale price holds on any day a test runs.
pub const PRODUCTS: [(&str, &str, i64, Option<i64>, i32); 8] = [
    ("OPS-001", "Pallet jack", 34_900, None, 6),
    ("OPS-002", "Stretch wrap roll", 1_850, None, 140),
    ("OPS-003", "Label printer", 22_900, Some(19_900), 12),
    ("OPS-004", "Shipping boxes (25)", 3_200, None, 80),
    ("OPS-005", "Barcode scanner", 12_900, None, 25),
    ("OPS-006", "Packing tape (6)", 1_490, None, 300),
    ("OPS-007", "Safety gloves (10)", 2_400, None, 60),
    ("OPS-008", "Hand truck", 18_900, None, 9),
];

/// `cents` as a decimal amount of euros, such as `18.50`.
fn euros(cents: i64) -> laravel::Result<Decimal> {
    Ok(format!("{}.{:02}", cents / 100, cents % 100).parse()?)
}

/// The eight products.
#[seeder(without_events)]
pub async fn catalog() -> laravel::Result<()> {
    for (sku, name, price, sale, stock) in PRODUCTS {
        let sale_price = sale.map(euros).transpose()?;
        let sale_ends_on = sale.map(|_| date(2099, 12, 31));
        create!(Product {
            sku,
            name,
            price: euros(price)?,
            sale_price,
            sale_ends_on,
            stock,
        })
        .await?;
    }
    Ok(())
}
