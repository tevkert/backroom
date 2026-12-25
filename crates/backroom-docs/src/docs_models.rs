//! Models the guides use that the demo doesn't have. Only their fields matter: nothing here
//! touches a database.

use backroom::Admin;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

macro_rules! status_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
            laravel::Enum,
        )]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }
    };
}

status_enum!(
    /// Where an invoice is.
    InvoiceStatus { Draft, Sent, Paid }
);
status_enum!(
    /// How urgent a ticket is.
    Priority { Low, Normal, Urgent }
);
status_enum!(
    /// Where a ticket is.
    TicketStatus {
        Open,
        InProgress,
        Closed
    }
);
status_enum!(
    /// How an employee is paid.
    EmploymentType { Hourly, Salaried }
);

#[model]
#[derive(Admin)]
pub struct Invoice {
    pub id: i64,
    pub number: String,
    pub slug: String,
    pub status: InvoiceStatus,
    pub quantity: i32,
    pub unit_cents: i64,
    pub total_cents: i64,
    pub paid_cents: i64,
    pub budget_cents: i64,
    pub paid: bool,
    pub due_on: Date,
    pub issued_at: Timestamp,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub sent_by: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub subject: String,
    pub priority: Priority,
    pub status: TicketStatus,
    pub owner_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
#[derive(Admin)]
pub struct Employee {
    pub id: i64,
    pub name: String,
    pub employment_type: EmploymentType,
    pub salary: Option<i64>,
}

#[model]
#[derive(Admin)]
pub struct Project {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
}

#[model]
#[derive(Admin)]
pub struct Shop {
    pub id: i64,
    pub name: String,
    pub location: String,
    pub bounds: String,
}

#[model]
#[derive(Admin)]
pub struct Payment {
    pub id: i64,
    pub order_id: Uuid,
    pub amount: i64,
    pub status: String,
}

#[model]
#[derive(Admin)]
pub struct Chapter {
    pub id: i64,
    pub book_id: i64,
    pub position: i64,
    pub title: String,
}

#[model(table = "tenant_settings")]
#[derive(Admin)]
pub struct TenantSettings {
    pub id: i64,
    pub team_id: i64,
    pub invoice_footer: Option<String>,
}

#[model]
#[derive(Admin)]
pub struct Settings {
    pub id: i64,
    pub store_count: i64,
}
