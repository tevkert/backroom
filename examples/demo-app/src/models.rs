use std::collections::BTreeMap;

use backroom::Admin;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::db::Json;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, BelongsToMany, join_row, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime, Time};

#[model]
#[derive(Authenticatable, Admin)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub role: String,
    /// The panel language this person picked in their profile (none: the browser's).
    #[default]
    pub locale: Option<String>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Its fields are all inferred (`#[derive(Admin)]` gives admins full CRUD); its resource
/// file (`admin/categories.rs`) adds only the products tab and their counts.
#[model]
#[derive(Admin)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    /// Where the category sits in the hand-picked order (admins drag rows in the list).
    #[default]
    pub position: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// The products placed in the category (the products' side is the writable one).
    #[belongs_to_many]
    pub products: BelongsToMany<Product, Placement>,
}

/// A product's place in a category: the `category_product` row. Its `tenant_id` column has a
/// database default and isn't read here.
#[join_row(table = "category_product")]
pub struct Placement {
    /// The product's position in the category (0 by default).
    #[default]
    pub position: i32,
    pub created_at: Timestamp,
}

/// A label on articles. Featured tags are the ones the shop page shows.
#[model]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    #[default]
    pub featured: bool,
    /// A `#rrggbb` color, when the tag has one.
    #[default]
    pub color: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Where an article is in the editorial flow.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum ArticleStatus {
    #[schemars(title = "Draft")]
    Draft,
    /// Waiting for an editor.
    #[schemars(title = "Awaiting review")]
    InReview,
    #[schemars(title = "Live")]
    Published,
}

#[model]
#[derive(Admin)]
pub struct Article {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub body: String,
    pub status: ArticleStatus,
    pub author_id: Option<i64>,
    pub internal_notes: Option<String>,
    pub published_at: Option<Timestamp>,
    pub last_edited_by: Option<String>,
    /// How search engines show the article.
    pub seo: Option<Seo>,
    /// Since when the shop page features the article.
    pub featured_since: Option<Timestamp>,
    /// What the reviewer should look at, while the article is in review.
    pub review_note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub author: BelongsTo<Option<User>>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
    /// "See also" links to other articles (read-only in the panel).
    #[belongs_to_many(table = "article_related", related_join_key = "related_id")]
    pub related_articles: BelongsToMany<Article>,
}

/// How the article appears in search results.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::db::Json)]
pub struct Seo {
    /// The title search results show (the article's own title when empty).
    #[schemars(length(max = 70))]
    pub title: Option<String>,
    /// The snippet under it.
    #[schemars(length(max = 160))]
    pub description: Option<String>,
    /// Search terms the article answers.
    #[serde(default)]
    #[schemars(length(max = 10))]
    pub keywords: Vec<String>,
    /// Keeps the article out of search engines.
    #[serde(default)]
    pub noindex: bool,
}

/// A company the shop buys from: reference data, off the sidebar (see `admin/suppliers.rs`).
#[model]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub website: Option<String>,
    pub contact_email: Option<String>,
    pub notes: Option<String>,
    /// When the shop stopped buying from it; archived suppliers are out of the panel.
    pub archived_at: Option<Timestamp>,
    /// When the shop last checked the supplier's papers.
    pub verified_on: Option<Date>,
    /// The signed contract. Only admins can open it, and it is never deleted.
    pub contract: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// The country it ships from, as an ISO code (products filter by it).
    #[default]
    pub country: Option<String>,
}

/// A country orders ship to.
#[model]
#[derive(Admin)]
pub struct Country {
    pub id: i64,
    /// ISO 3166-1 alpha-2, such as `NL`.
    pub code: String,
    pub name: String,
}

/// A city of a country (an order's shipping city is one of its shipping country's).
#[model]
#[derive(Admin)]
pub struct City {
    pub id: i64,
    pub country_id: i64,
    pub name: String,
    #[belongs_to]
    pub country: BelongsTo<Country>,
}

/// A note on an order or a product: a polymorphic subject (`order` or `product`) whose key
/// is stored as text, so one column holds a UUID or an integer.
#[model]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub subject_type: String,
    pub subject_id: String,
    pub body: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The shop's settings: one row (id 1), edited on the Shop settings page, never listed.
#[model(table = "shop_settings")]
#[derive(Admin)]
pub struct ShopSettings {
    pub id: i64,
    pub shop_name: String,
    pub support_email: Option<String>,
    /// The logo shown on receipts: a public image.
    pub logo: Option<String>,
    pub currency: String,
    #[default]
    pub maintenance: bool,
    pub checkout_note: Option<String>,
}

/// Something the shop sells. Covers most field types: text, decimal money, integer cents, a
/// float, a boolean, a date, a wall-clock time and datetime, a UUID, and JSON.
#[model]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub supplier_id: Option<i64>,
    /// What the shop page says about it.
    pub description: Option<String>,
    pub price: Decimal,
    pub cost_cents: i64,
    #[default]
    pub stock: i32,
    pub weight_kg: Option<f64>,
    #[default]
    pub active: bool,
    pub launch_on: Option<Date>,
    pub restock_cutoff: Option<Time>,
    pub next_delivery_at: Option<DateTime>,
    pub supplier_ref: Option<Uuid>,
    pub page_url: Option<String>,
    pub specs: Option<serde_json::Value>,
    pub sale_price: Option<Decimal>,
    /// The sizes and colors the product comes in.
    #[default]
    pub variants: Json<Vec<Variant>>,
    /// Free-form facts, such as `material` or `origin` (key-value).
    #[default]
    pub attributes: Json<BTreeMap<String, String>>,
    /// Where the product is sold.
    #[default]
    pub channels: Json<Vec<SalesChannel>>,
    /// The shop's own labels (tags).
    #[default]
    pub labels: Json<Vec<String>>,
    /// When the shop stopped reordering it (a presence toggle).
    pub discontinued_on: Option<Date>,
    /// The product's picture, shown on the shop page.
    pub image: Option<String>,
    // A picture at a URL (`.image_url()`): a same-origin path or an `https` one.
    #[default]
    pub photo_url: Option<String>,
    // The size of the product's manual, in bytes (`.bytes()`).
    #[default]
    pub manual_bytes: Option<i64>,
    // Page views of the product (`.compact()`).
    #[default]
    pub views: i64,
    // Feature flags (a key-value map of booleans).
    #[default]
    pub flags: Json<BTreeMap<String, bool>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// When the product was trashed (discontinued products stay for their orders).
    pub deleted_at: Option<Timestamp>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
    #[belongs_to_many]
    pub categories: BelongsToMany<Category, Placement>,
}

/// Where a product is sold.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum SalesChannel {
    #[schemars(title = "Web shop")]
    Web,
    #[schemars(title = "Shop floor")]
    Store,
    Marketplace,
    Wholesale,
}

/// One size or color of the product.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Variant {
    /// The variant's own stock-keeping unit.
    #[schemars(length(min = 1, max = 24))]
    pub sku: String,
    /// Such as "Large" or "Sage".
    #[schemars(length(max = 40))]
    pub name: Option<String>,
    /// Units on hand.
    #[schemars(range(max = 100_000))]
    #[serde(default)]
    pub stock: u32,
    /// What it costs on top of the product's price, in cents.
    #[schemars(range(max = 100_000))]
    pub surcharge_cents: Option<u32>,
}

/// Where an order is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema, laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    Pending,
    Paid,
    Shipped,
    Refunded,
}

/// A customer's order of one product. Its key is a UUID that `create` generates.
#[model]
#[derive(Admin)]
pub struct Order {
    pub id: Uuid,
    pub number: String,
    pub product_id: i64,
    pub customer_email: String,
    pub quantity: i32,
    pub total_cents: i64,
    pub status: OrderStatus,
    pub placed_on: Date,
    pub pickup_at: Option<DateTime>,
    #[default]
    pub gift: bool,
    /// The card's text, used only for gifts.
    pub gift_message: Option<String>,
    /// Why the order was refunded.
    pub refund_reason: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
    pub created_by: Option<String>,
    /// When the order was archived (the Archive action); archived orders stay in the lists.
    pub archived_at: Option<Timestamp>,
    // A note for the warehouse (`.truncate(60)`).
    #[default]
    pub note: Option<String>,
    // The payment provider's payload, JSON text (`.code_lang("json")`).
    #[default]
    pub payload: Option<String>,
    // The user who placed it in the panel (`stamp_actor_on_create`: the user's key, so
    // empty for a keyless agent; `created_by` keeps every actor's id).
    #[default]
    pub owner_id: Option<i64>,
    // The user handling it ("Assigned to me", `View::owned`).
    #[default]
    pub assigned_to: Option<i64>,
    // A note for the courier (read-only once shipped) and the tracking number (required
    // when shipped).
    #[default]
    pub shipping_note: Option<String>,
    #[default]
    pub tracking_number: Option<String>,
    // Where it ships: a country, and a city of that country.
    #[default]
    pub ship_country_id: Option<i64>,
    #[default]
    pub ship_city_id: Option<i64>,
    // The warehouse it leaves from (a provider's choices) and its priority (0–2).
    #[default]
    pub warehouse: Option<String>,
    #[default]
    pub priority: i32,
    // The customer's account, when they have one.
    #[default]
    pub customer_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
    #[belongs_to(foreign_key = "assigned_to")]
    pub assignee: BelongsTo<Option<User>>,
    #[belongs_to(foreign_key = "customer_id")]
    pub customer: BelongsTo<Option<User>>,
    #[belongs_to(foreign_key = "ship_country_id")]
    pub ship_country: BelongsTo<Option<Country>>,
    #[belongs_to(foreign_key = "ship_city_id")]
    pub ship_city: BelongsTo<Option<City>>,
}

/// Where a refund request is.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
    laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum RefundStatus {
    #[default]
    Pending,
    Approved,
    Declined,
}

/// A customer's request for a refund of one of their orders, filed in the customer portal
/// and decided on `main` (Approve refunds the order, Decline says why not).
#[model]
#[derive(Admin)]
pub struct RefundRequest {
    pub id: i64,
    pub order_id: Uuid,
    /// The customer who filed it.
    pub user_id: i64,
    pub reason: String,
    #[default]
    pub status: RefundStatus,
    /// The order while the request is pending, NULL once decided: its unique index allows one
    /// pending request per order.
    #[default]
    pub open_order_id: Option<Uuid>,
    #[default]
    pub decision_note: Option<String>,
    #[default]
    pub decided_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub order: BelongsTo<Order>,
}

/// One request to the shop's site: a big, append-only table (about 300,000 rows when seeded).
#[model]
#[derive(Admin)]
pub struct PageView {
    pub id: i64,
    pub path: String,
    pub referrer: Option<String>,
    pub status: i32,
    pub duration_ms: i32,
    pub user_id: Option<i64>,
    pub created_at: Timestamp,
}

/// One line of an order: a product, how many, and its unit price, in the order's own order. The
/// order's form edits its lines inline, and the order's total is their sum.
#[model]
#[derive(Admin)]
pub struct OrderLine {
    pub id: i64,
    pub order_id: Uuid,
    pub product_id: i64,
    pub quantity: i32,
    pub unit_price_cents: i64,
    #[default]
    pub position: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub order: BelongsTo<Order>,
    #[belongs_to]
    pub product: BelongsTo<Product>,
}
