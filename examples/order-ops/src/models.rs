//! The showcase's tables: people, products, orders and their lines.

use backroom::Admin;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

/// What a person does here; the panel takes it as their role.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Admin,
    Sales,
    Dispatcher,
    Supervisor,
}

#[model]
#[derive(Authenticatable, Admin)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub role: Role,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Something the warehouses ship. Prices are what an order's total is worked out from.
#[model]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub sku: String,
    pub name: String,
    pub price: Decimal,
    pub sale_price: Option<Decimal>,
    /// The last day the sale price holds.
    pub sale_ends_on: Option<Date>,
    #[default]
    pub stock: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Where an order is. It moves only through the order's actions.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Confirmed,
    Dispatched,
    Cancelled,
}

impl Status {
    /// The wire name, as lists and actions show it.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Confirmed => "confirmed",
            Status::Dispatched => "dispatched",
            Status::Cancelled => "cancelled",
        }
    }
}

/// A customer's order: one product and a quantity, with optional extra lines.
#[model]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    /// The order's number as an integer: the next order takes the highest plus one.
    pub seq: i64,
    /// `OP-{seq}`, as people say it.
    pub number: String,
    pub customer: String,
    pub reference: Option<String>,
    pub product_id: i64,
    pub quantity: i32,
    pub warehouse: String,
    pub status: Status,
    pub placed_on: Date,
    pub total_cents: i64,
    /// The signed delivery note, a private file (its storage key).
    #[default]
    pub delivery_note: Option<String>,
    #[default]
    pub notes: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub product: BelongsTo<Product>,
}

/// One more product on an order. Its price is never sent: the order's total reads the product's.
#[model]
#[derive(Admin)]
pub struct OrderLine {
    pub id: i64,
    pub order_id: i64,
    pub product_id: i64,
    pub quantity: i32,
    #[default]
    pub position: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub order: BelongsTo<Order>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
}
