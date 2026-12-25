use laravel::db::seeder;
use laravel::model::create;
use laravel::time::civil::date;

use crate::admin::totals_of;
use crate::models::{Order, OrderLine, Product, Status};

/// One seeded order: its number's integer, status, customer, product SKU, quantity, warehouse,
/// the day it was placed (November–December 2026) and its extra lines (SKU, quantity).
struct Seeded {
    seq: i64,
    status: Status,
    customer: &'static str,
    sku: &'static str,
    quantity: i32,
    warehouse: &'static str,
    placed: (i16, i8, i8),
    lines: &'static [(&'static str, i32)],
}

/// Each order the walkthrough moves is reserved for one flow, so the flows run in any order and
/// independently: see the showcase's README for which flow uses which.
const ORDERS: [Seeded; 15] = [
    order(
        1001,
        Status::Pending,
        "Northwind Traders",
        "OPS-002",
        4,
        "ams",
        (2026, 11, 2),
        &[],
    ),
    order(
        1002,
        Status::Pending,
        "Harbor Supplies",
        "OPS-004",
        10,
        "rtm",
        (2026, 11, 4),
        &[],
    ),
    order(
        1003,
        Status::Pending,
        "Canal Street Cafe",
        "OPS-006",
        3,
        "utr",
        (2026, 11, 6),
        &[],
    ),
    order(
        1004,
        Status::Confirmed,
        "Polder Logistics",
        "OPS-001",
        1,
        "rtm",
        (2026, 11, 9),
        &[],
    ),
    order(
        1005,
        Status::Confirmed,
        "Tulip Florists",
        "OPS-007",
        2,
        "ams",
        (2026, 11, 11),
        &[],
    ),
    order(
        1006,
        Status::Confirmed,
        "Delta Hardware",
        "OPS-003",
        2,
        "rtm",
        (2026, 11, 13),
        &[],
    ),
    order(
        1007,
        Status::Confirmed,
        "Windmill Bakery",
        "OPS-005",
        1,
        "utr",
        (2026, 11, 16),
        &[],
    ),
    order(
        1008,
        Status::Pending,
        "Dune Outfitters",
        "OPS-008",
        1,
        "ams",
        (2026, 11, 18),
        &[("OPS-002", 6), ("OPS-006", 2)],
    ),
    order(
        1009,
        Status::Pending,
        "Lighthouse Books",
        "OPS-004",
        5,
        "utr",
        (2026, 11, 20),
        &[],
    ),
    order(
        1010,
        Status::Confirmed,
        "Bicycle Works",
        "OPS-007",
        4,
        "ams",
        (2026, 11, 23),
        &[],
    ),
    order(
        1011,
        Status::Dispatched,
        "Northwind Traders",
        "OPS-005",
        2,
        "rtm",
        (2026, 11, 24),
        &[],
    ),
    order(
        1012,
        Status::Dispatched,
        "Harbor Supplies",
        "OPS-002",
        12,
        "rtm",
        (2026, 11, 25),
        &[],
    ),
    order(
        1013,
        Status::Dispatched,
        "Tulip Florists",
        "OPS-006",
        8,
        "ams",
        (2026, 11, 26),
        &[],
    ),
    order(
        1014,
        Status::Cancelled,
        "Canal Street Cafe",
        "OPS-008",
        1,
        "utr",
        (2026, 11, 30),
        &[],
    ),
    order(
        1015,
        Status::Cancelled,
        "Delta Hardware",
        "OPS-001",
        2,
        "rtm",
        (2026, 12, 1),
        &[],
    ),
];

#[expect(clippy::too_many_arguments, reason = "one row of a constant table")]
const fn order(
    seq: i64,
    status: Status,
    customer: &'static str,
    sku: &'static str,
    quantity: i32,
    warehouse: &'static str,
    placed: (i16, i8, i8),
    lines: &'static [(&'static str, i32)],
) -> Seeded {
    Seeded {
        seq,
        status,
        customer,
        sku,
        quantity,
        warehouse,
        placed,
        lines,
    }
}

/// The product with `sku`.
async fn product(sku: &str) -> laravel::Result<i64> {
    Product::query()
        .filter(Product::sku.eq(sku))
        .first()
        .await?
        .map(|product| product.id)
        .ok_or_else(|| laravel::Error::msg(format!("no product {sku}: seed the catalog first")))
}

/// The fifteen orders, their totals computed by the same function the resource's `before_save`
/// uses, from the stored prices.
#[seeder(without_events)]
pub async fn orders() -> laravel::Result<()> {
    for seeded in &ORDERS {
        let product_id = product(seeded.sku).await?;
        let mut lines = Vec::with_capacity(seeded.lines.len());
        for (sku, quantity) in seeded.lines {
            lines.push((product(sku).await?, *quantity));
        }
        let placed_on = date(seeded.placed.0, seeded.placed.1, seeded.placed.2);
        let total_cents = totals_of(product_id, seeded.quantity, &lines, placed_on)
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?
            .ok_or_else(|| laravel::Error::msg("a seeded order's product is missing"))?;
        let order = create!(Order {
            seq: seeded.seq,
            number: format!("OP-{}", seeded.seq),
            customer: seeded.customer,
            reference: None::<String>,
            product_id,
            quantity: seeded.quantity,
            warehouse: seeded.warehouse,
            status: seeded.status,
            placed_on,
            total_cents,
        })
        .await?;
        for (position, (product_id, quantity)) in lines.into_iter().enumerate() {
            create!(OrderLine {
                order_id: order.id,
                product_id,
                quantity,
                position: Some(i64::try_from(position).unwrap_or(i64::MAX)),
            })
            .await?;
        }
    }
    Ok(())
}
