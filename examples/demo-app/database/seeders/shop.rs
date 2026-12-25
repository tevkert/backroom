use laravel::db::seeder;
use laravel::model::row;
use laravel::numeric::Decimal;
use laravel::time::ToSpan;
use laravel::time::civil::Time;
use serde_json::json;

use std::collections::BTreeMap;

use laravel::db::Json;

use crate::models::{
    City, Country, Note, Order, OrderLine, OrderStatus, Product, RefundRequest, RefundStatus, SalesChannel, Supplier,
    User, Variant,
};

/// `(name, website, contact)`.
const SUPPLIERS: [(&str, &str, &str); 4] = [
    (
        "Northwind Textiles",
        "https://northwind.example.com",
        "orders@northwind.example.com",
    ),
    (
        "Atelier Ceramica",
        "https://ceramica.example.com",
        "hello@ceramica.example.com",
    ),
    (
        "Paperworks Co.",
        "https://paperworks.example.com",
        "sales@paperworks.example.com",
    ),
    (
        "Brightline Goods",
        "https://brightline.example.com",
        "team@brightline.example.com",
    ),
];

/// More suppliers: each place with each kind of business (21).
const PLACES: [&str; 7] = [
    "Harbor",
    "Juniper",
    "Meadow",
    "Copper",
    "Saltmarsh",
    "Granite",
    "Willow",
];
const TRADES: [&str; 3] = ["Supply", "Works", "Trading"];

/// `(name, sku, supplier, price in cents, cost in cents, stock, on sale)`.
const PRODUCTS: [(&str, &str, usize, i64, i64, i32, bool); 16] = [
    ("Linen tote bag", "BAG-0001", 0, 2490, 900, 42, true),
    ("Canvas weekender", "BAG-0002", 0, 8900, 3800, 7, true),
    ("Wool throw", "HOME-0101", 0, 6400, 2900, 15, true),
    ("Waffle hand towel", "HOME-0102", 0, 1450, 520, 3, true),
    ("Stoneware mug", "CER-0201", 1, 1800, 610, 64, true),
    ("Serving bowl", "CER-0202", 1, 4200, 1650, 12, true),
    ("Espresso cups (set of 2)", "CER-0203", 1, 2600, 980, 0, true),
    ("Bud vase", "CER-0204", 1, 2200, 700, 9, false),
    ("Dot-grid notebook", "PAP-0301", 2, 1600, 450, 120, true),
    ("Weekly planner", "PAP-0302", 2, 2400, 800, 33, true),
    ("Letterpress cards (6)", "PAP-0303", 2, 1900, 600, 5, true),
    ("Desk calendar", "PAP-0304", 2, 2100, 750, 0, false),
    ("Brass bookmark", "GDS-0401", 3, 1200, 300, 80, true),
    ("Pocket knife", "GDS-0402", 3, 5600, 2400, 18, true),
    ("Enamel pin set", "GDS-0403", 3, 1500, 400, 2, true),
    ("Travel candle", "GDS-0404", 3, 2800, 950, 26, true),
];

/// More products: each finish with each item (14 × 10, of which 134 are used: 150 in all).
const FINISHES: [&str; 14] = [
    "Oak",
    "Walnut",
    "Slate",
    "Sage",
    "Indigo",
    "Terracotta",
    "Ivory",
    "Charcoal",
    "Amber",
    "Moss",
    "Rust",
    "Sand",
    "Fog",
    "Plum",
];
const ITEMS: [&str; 10] = [
    "side table",
    "picture frame",
    "planter",
    "cushion cover",
    "tea towel",
    "storage box",
    "wall hook",
    "coaster set",
    "table runner",
    "pen pot",
];
const MORE_PRODUCTS: usize = 134;

const CUSTOMERS: [&str; 24] = [
    "sam", "jordan", "priya", "lucas", "mei", "omar", "ines", "theo", "ana", "ben", "chloe", "dev", "elif", "finn",
    "gia", "hamid", "ivy", "jules", "kofi", "lea", "marco", "nadia", "oskar", "pia",
];

/// Rows per `INSERT`: well under SQLite's bound-parameter limit.
const BATCH: usize = 250;

/// `cents` as a decimal amount of euros, such as `24.90`.
fn euros(cents: i64) -> laravel::Result<Decimal> {
    Ok(format!("{}.{:02}", cents / 100, cents % 100).parse()?)
}

/// `(name, sku, supplier index, price, cost, stock, on sale)` of every product: the sixteen
/// hand-picked ones, then the generated ones (spread over every supplier, some sold out, some off
/// sale).
fn catalog() -> Vec<(String, String, usize, i64, i64, i32, bool)> {
    let mut products: Vec<_> = PRODUCTS
        .iter()
        .map(|&(name, sku, supplier, price, cost, stock, active)| {
            (name.to_owned(), sku.to_owned(), supplier, price, cost, stock, active)
        })
        .collect();
    for index in 0..MORE_PRODUCTS {
        let finish = FINISHES[index % FINISHES.len()];
        let item = ITEMS[index / FINISHES.len() % ITEMS.len()];
        let step = i64::try_from(index).unwrap_or_default();
        let price = 690 + step * 737 % 9000 / 10 * 10;
        products.push((
            format!("{finish} {item}"),
            format!("GEN-{:04}", 1000 + index),
            SUPPLIERS.len() + index % (PLACES.len() * TRADES.len()),
            price,
            price * (35 + step % 10) / 100,
            i32::try_from(step * 13 % 150).unwrap_or_default() * i32::from(index % 9 != 4),
            index % 11 != 0,
        ));
    }
    products
}

/// The colors in products' `specs` (the sixth product of every six has none).
const COLORS: [&str; 5] = ["green", "blue", "red", "black", "sand"];

/// A product's variants. Most have none or one; every 25th has twelve (a long repeater
/// and a scroll box on its page).
fn variants(sku: &str, index: usize) -> Vec<Variant> {
    let count = match index % 25 {
        0 => 12,
        1..=9 => 1,
        _ => 0,
    };
    (0..count)
        .map(|n: u32| Variant {
            sku: format!("{sku}-{}", n + 1),
            name: Some(["Small", "Medium", "Large"][n as usize % 3].to_owned()),
            stock: (n * 7 + 3) % 20,
            surcharge_cents: (n % 3 == 2).then_some(250),
        })
        .collect()
}

/// A product's labels. The first product carries ten, two over the field's new cap of
/// eight: a legacy value that still reads, but can't be saved unchanged.
fn labels(index: usize) -> Vec<String> {
    let all = [
        "bestseller",
        "gift idea",
        "eco",
        "new",
        "handmade",
        "local",
        "limited",
        "sale",
        "staff pick",
        "bundle",
    ];
    let count = if index == 0 { all.len() } else { index % 4 };
    all.iter()
        .cycle()
        .skip(index % all.len())
        .take(count)
        .map(|label| (*label).to_owned())
        .collect()
}

/// 25 suppliers, 150 products (some low on stock or sold out, some off sale), and about 3,000
/// orders over the last 90 days (more lately), so lists page, filters bite, and the revenue
/// metrics, trends, and widget have a shape. Inserted in batches, so seeding stays fast.
#[seeder(without_events)]
pub async fn shop() -> laravel::Result<()> {
    let places = places().await?;
    let mut suppliers = Vec::new();
    for (name, website, contact) in SUPPLIERS {
        suppliers.push(row!(Supplier {
            name,
            website: Some(website.to_owned()),
            contact_email: Some(contact.to_owned()),
            notes: None::<String>,
        }));
    }
    for place in PLACES {
        for trade in TRADES {
            let slug = format!("{}-{}", place.to_lowercase(), trade.to_lowercase());
            suppliers.push(row!(Supplier {
                name: format!("{place} {trade}"),
                website: Some(format!("https://{slug}.example.com")),
                contact_email: Some(format!("orders@{slug}.example.com")),
                notes: (trade == "Works").then(|| "Ships on Tuesdays and Fridays.".to_owned()),
            }));
        }
    }
    Supplier::insert(suppliers).await?;
    let suppliers = Supplier::query().order_by(Supplier::id).get().await?;
    // Two suppliers the shop stopped buying from: the base query keeps them out of the panel.
    for supplier in suppliers.iter().rev().take(2) {
        Supplier::query()
            .filter(Supplier::id.eq(supplier.id))
            .update()
            .archived_at(Some(laravel::now().timestamp()))
            .await?;
    }
    // Where each supplier ships from (products filter by it).
    for (index, supplier) in suppliers.iter().enumerate() {
        Supplier::query()
            .filter(Supplier::id.eq(supplier.id))
            .update()
            .country(Some(PLACE_CODES[index % PLACE_CODES.len()].to_owned()))
            .await?;
    }

    let today = laravel::now();
    let catalog = catalog();
    let mut rows = Vec::with_capacity(catalog.len());
    for (index, (name, sku, supplier, price, cost, stock, active)) in catalog.iter().enumerate() {
        let offset = i64::try_from(index % 24)?;
        let supplier = &suppliers[*supplier];
        rows.push(row!(Product {
            name: name.as_str(),
            sku: sku.as_str(),
            supplier_id: Some(supplier.id),
            description: Some(format!("The {}, made by {}.", name.to_lowercase(), supplier.name)),
            price: euros(*price)?,
            // A few products on sale sell a fifth off, so the Discounted view has some to list.
            sale_price: (*active && index % 13 == 6)
                .then(|| euros(*price * 4 / 5 / 10 * 10))
                .transpose()?,
            cost_cents: *cost,
            stock: *stock,
            weight_kg: Some(0.15 + f64::from(u8::try_from(index % 40)?) * 0.1),
            active: *active,
            launch_on: Some(today.checked_sub((120 - offset * 5).days())?.date()),
            restock_cutoff: Some(Time::new(14, 0, 0, 0)?),
            next_delivery_at: (*stock < 10)
                .then(|| {
                    today
                        .date()
                        .checked_add((2 + offset % 5).days())
                        .map(|day| day.at(9, 30, 0, 0))
                })
                .transpose()?,
            supplier_ref: Some(laravel::str::uuid()),
            page_url: Some(format!("https://shop.example.com/products/{}", sku.to_lowercase())),
            specs: Some(match COLORS.get(index % 6) {
                // Most products have a color, which the `color` filter and column read.
                Some(color) => json!({ "sku": sku, "materials": ["recycled"], "care": "Hand wash", "color": color }),
                None => json!({ "sku": sku, "materials": ["recycled"], "care": "Hand wash" }),
            }),
            variants: Json(variants(sku, index)),
            attributes: Json(BTreeMap::from([
                ("material".to_owned(), "Recycled".to_owned()),
                ("origin".to_owned(), PLACES[index % PLACES.len()].to_owned()),
            ])),
            channels: Json(match index % 3 {
                0 => vec![SalesChannel::Web, SalesChannel::Store],
                1 => vec![SalesChannel::Web],
                _ => vec![SalesChannel::Web, SalesChannel::Marketplace, SalesChannel::Wholesale],
            }),
            labels: Json(labels(index)),
            // A photo on most products (one the demo serves itself, so nothing shows broken
            // offline), the manual's size, the page's views, and feature switches.
            photo_url: (index % 4 != 3).then(|| "/brand/product.svg".to_owned()),
            manual_bytes: (index % 3 != 2).then(|| 180_000 + i64::try_from(index).unwrap_or(0) * 23_417),
            views: i64::try_from(index * index).unwrap_or(0) * 97 + 40,
            flags: Json(BTreeMap::from([
                ("featured".to_owned(), index % 5 == 0),
                ("gift_wrap".to_owned(), index % 2 == 0),
                ("preorder".to_owned(), false),
            ])),
        }));
    }
    while !rows.is_empty() {
        let batch: Vec<_> = rows.drain(..rows.len().min(BATCH)).collect();
        Product::insert(batch).await?;
    }
    let on_sale: Vec<(i64, i64)> = Product::query()
        .filter(Product::active.eq(true))
        .order_by(Product::id)
        .get()
        .await?
        .into_iter()
        .filter_map(|product| {
            let cents = product.price.clone() * Decimal::from(100);
            cents.to_i64().map(|cents| (product.id, cents))
        })
        .collect();

    let admin = User::query()
        .filter(User::email.eq("admin@example.com"))
        .first()
        .await?
        .map(|user| user.id)
        .ok_or_else(|| laravel::Error::msg("the essentials seeder makes the admin first"))?;

    // Orders: about 30 a day, more in the last month; older ones shipped (a few refunded),
    // recent ones pending or paid.
    let mut number = 1000;
    let mut orders = Vec::new();
    // One line each, its product at its price.
    let mut lines = Vec::new();
    for days_ago in 0..90_i64 {
        let count = 26 + (days_ago * 7 + 3) % 9 + if days_ago < 30 { 12 } else { 0 };
        for slot in 0..count {
            number += 1;
            let pick = usize::try_from((days_ago * 31 + slot * 17) % i64::try_from(on_sale.len())?)?;
            let (product_id, price) = on_sale[pick];
            let quantity = i32::try_from(1 + (days_ago + slot) % 3)?;
            let status = match days_ago {
                0..=1 => OrderStatus::Pending,
                2..=5 => OrderStatus::Paid,
                // A few still unpaid after more than a week, which the list marks.
                8..=20 if (days_ago + slot) % 29 == 0 => OrderStatus::Pending,
                _ if (days_ago + slot) % 13 == 0 => OrderStatus::Refunded,
                _ => OrderStatus::Shipped,
            };
            let placed = today
                .checked_sub(days_ago.days())?
                .checked_sub((slot * 37 % 720).minutes())?;
            let customer = CUSTOMERS[usize::try_from((days_ago * 5 + slot) % 24)?];
            let (country, cities) = &places[usize::try_from(slot)? % places.len()];
            let (country, city) = (*country, cities[usize::try_from(days_ago)? % cities.len()]);
            let id = laravel::str::uuid();
            lines.push(row!(OrderLine {
                order_id: id,
                product_id,
                quantity,
                unit_price_cents: price,
                position: Some(1),
                created_at: placed.timestamp(),
                updated_at: placed.timestamp(),
            }));
            orders.push(row!(Order {
                id,
                number: format!("A-{number}"),
                product_id,
                customer_email: format!("{customer}@example.net"),
                quantity,
                total_cents: price * i64::from(quantity),
                status,
                placed_on: placed.date(),
                pickup_at: (slot % 7 == 1).then(|| placed.date().at(17, 0, 0, 0)),
                gift: (days_ago + slot) % 6 == 0,
                // A few long warehouse notes, the provider's payload on paid orders, and
                // every seventh order assigned to the admin ("Assigned to me").
                note: (slot % 9 == 4).then(|| {
                    "Fragile: pack with two layers of paper and keep it upright; the customer asked for \
                     a call before delivery."
                        .to_owned()
                }),
                payload: matches!(status, OrderStatus::Paid | OrderStatus::Shipped).then(|| {
                    json!({ "provider": "demo-pay", "reference": format!("pay_{number}"), "captured": true })
                        .to_string()
                }),
                assigned_to: (slot % 7 == 0).then_some(admin),
                // Shipped orders have a tracking number (required while shipped), every
                // order a warehouse, a few are urgent, and most ship to a city of their country.
                tracking_number: matches!(status, OrderStatus::Shipped | OrderStatus::Refunded)
                    .then(|| format!("TRK{number}")),
                warehouse: Some(WAREHOUSES[usize::try_from(slot % 3)?].to_owned()),
                priority: if slot % 11 == 0 { 2 } else { 1 },
                ship_country_id: (slot % 5 != 0).then_some(country),
                ship_city_id: (slot % 5 != 0).then_some(city),
                created_at: placed.timestamp(),
                updated_at: placed.timestamp(),
            }));
        }
    }
    while !orders.is_empty() {
        let batch: Vec<_> = orders.drain(..orders.len().min(BATCH)).collect();
        Order::insert(batch).await?;
    }
    while !lines.is_empty() {
        let batch: Vec<_> = lines.drain(..lines.len().min(BATCH)).collect();
        OrderLine::insert(batch).await?;
    }
    // Gift messages on gifts, and one order whose message outlived its gift wrap (legacy
    // data: the message is hidden, and the next write that touches `gift` clears it).
    Order::query()
        .filter(Order::gift.eq(true))
        .update()
        .gift_message(Some("Happy birthday!".to_owned()))
        .await?;
    Order::query()
        .filter(Order::number.eq("A-1002"))
        .update()
        .gift(false)
        .gift_message(Some("Congratulations!".to_owned()))
        .await?;
    Order::query()
        .filter(Order::status.eq(OrderStatus::Refunded))
        .update()
        .refund_reason(Some("Arrived damaged.".to_owned()))
        .await?;
    // Sam's orders link to Sam's account (a customer link to peek at), and
    // the urgent shipped orders carry a courier note, read-only now that they shipped.
    if let Some(sam) = User::query().filter(User::email.eq("sam@example.net")).first().await? {
        Order::query()
            .filter(Order::customer_email.eq("sam@example.net"))
            .update()
            .customer_id(Some(sam.id))
            .await?;
    }
    Order::query()
        .filter(Order::status.eq(OrderStatus::Shipped) & Order::priority.eq(2))
        .update()
        .shipping_note(Some("Leave it with the neighbour at number 12.".to_owned()))
        .await?;
    notes().await?;
    refund_requests().await
}

/// The order warehouses' keys (the provider in `admin/orders.rs` labels them).
const WAREHOUSES: [&str; 3] = ["ams", "rtm", "utr"];
/// The countries suppliers ship from and orders ship to, with a few cities each.
const PLACE_CODES: [&str; 4] = ["NL", "BE", "DE", "FR"];
const COUNTRIES: [(&str, &str, [&str; 3]); 4] = [
    ("NL", "Netherlands", ["Amsterdam", "Rotterdam", "Utrecht"]),
    ("BE", "Belgium", ["Brussels", "Antwerp", "Ghent"]),
    ("DE", "Germany", ["Berlin", "Hamburg", "Cologne"]),
    ("FR", "France", ["Paris", "Lyon", "Lille"]),
];

/// The countries and their cities, as `(country id, its city ids)`.
async fn places() -> laravel::Result<Vec<(i64, Vec<i64>)>> {
    let mut out = Vec::new();
    for (code, name, cities) in COUNTRIES {
        Country::insert([row!(Country { code, name })]).await?;
        let Some(country) = Country::query().filter(Country::code.eq(code)).first().await? else {
            return Err(laravel::Error::msg("a country just inserted"));
        };
        City::insert(cities.map(|city| {
            row!(City {
                country_id: country.id,
                name: city
            })
        }))
        .await?;
        let ids = City::query()
            .filter(City::country_id.eq(country.id))
            .order_by(City::id)
            .get()
            .await?
            .into_iter()
            .map(|city| city.id)
            .collect();
        out.push((country.id, ids));
    }
    Ok(out)
}

/// A few notes on the newest orders and the first products (their keys as text).
async fn notes() -> laravel::Result<()> {
    let now = laravel::time::Timestamp::now();
    // The newest three, ties on the day broken by number (every database picks the same ones).
    let orders = Order::query()
        .order_by(Order::placed_on.desc())
        .order_by(Order::number.desc())
        .limit(3)
        .get()
        .await?;
    let products = Product::query().order_by(Product::id).limit(3).get().await?;
    let mut rows = Vec::new();
    for order in &orders {
        rows.push(row!(Note {
            subject_type: "order",
            subject_id: order.id.to_string(),
            // Each note names its record, so notes found by a search read apart.
            body: format!("Customer called about {}: leave it with the neighbours.", order.number),
            created_at: now,
            updated_at: now,
        }));
    }
    for product in &products {
        rows.push(row!(Note {
            subject_type: "product",
            subject_id: product.id.to_string(),
            body: format!(
                "Check the new supplier's sample of {} before reordering.",
                product.name.to_lowercase()
            ),
            created_at: now,
            updated_at: now,
        }));
    }
    Note::insert(rows).await?;
    Ok(())
}

/// Two refund requests from Sam (the customer portal's demo person): one waiting for an
/// answer on `main`, one declined.
async fn refund_requests() -> laravel::Result<()> {
    let Some(sam) = User::query().filter(User::email.eq("sam@example.net")).first().await? else {
        return Ok(());
    };
    let orders = Order::query()
        .filter(Order::customer_email.eq("sam@example.net") & Order::status.eq(OrderStatus::Shipped))
        .order_by(Order::placed_on.desc())
        .limit(2)
        .get()
        .await?;
    let [waiting, declined] = orders.as_slice() else {
        return Ok(());
    };
    let now = laravel::time::Timestamp::now();
    RefundRequest::insert([
        row!(RefundRequest {
            order_id: waiting.id,
            user_id: sam.id,
            reason: "One of the mugs arrived cracked.",
            status: RefundStatus::Pending,
            open_order_id: Some(waiting.id),
            created_at: now,
            updated_at: now,
        }),
        row!(RefundRequest {
            order_id: declined.id,
            user_id: sam.id,
            reason: "I changed my mind.",
            status: RefundStatus::Declined,
            decision_note: Some("The order was shipped over 30 days ago, past the return window.".to_owned()),
            decided_at: Some(now),
            created_at: now,
            updated_at: now,
        }),
    ])
    .await?;
    Ok(())
}
