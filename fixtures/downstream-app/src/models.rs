use backroom::Admin;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::time::Timestamp;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    pub role: String,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
#[derive(Admin)]
pub struct Carrier {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
#[derive(Admin)]
pub struct Shipment {
    pub id: i64,
    /// The sender's own reference, unique.
    pub reference: String,
    pub carrier_id: Option<i64>,
    /// `pending` or `delivered`.
    pub status: String,
    /// How many times it was marked delivered.
    #[default]
    pub deliveries: i32,
    /// Bumped once each time its routes are rebuilt.
    #[default]
    pub route_version: i32,
    /// How many times its costs were recalculated.
    #[default]
    pub recalculations: i32,
    /// The shipping label, a stored file.
    #[default]
    pub label: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
    #[belongs_to]
    pub carrier: BelongsTo<Option<Carrier>>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
}

#[model]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The one row the settings page edits.
#[model(table = "fixture_settings")]
#[derive(Admin)]
pub struct Settings {
    pub id: i64,
    pub greeting: String,
}

/// A parcel in one of two depots: an agent of the `ops` role sees only the north depot's, and never
/// the cost note.
#[model]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    /// Unique.
    pub code: String,
    /// `pending` or `delivered`.
    pub status: String,
    /// `north` or `south`.
    pub depot: String,
    /// A carrier's barcode: integers above 2^53, which a client must keep exact.
    pub barcode: Option<i64>,
    /// For admins only.
    pub cost_note: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
