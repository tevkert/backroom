use backroom::prelude::*;
use laravel::model::{BelongsTo, BelongsToMany, model};

#[model]
#[derive(Admin)]
pub struct City {
    pub id: i64,
    pub name: String,
    pub country_code: String,
}

#[model]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

#[model]
#[derive(Admin)]
pub struct Delivery {
    pub id: i64,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<City>>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Delivery {
    fn fields(f: &mut Fields<Self>) {
        // The parent and child columns have different key types.
        f.field(Delivery::city_id).scoped_by(Delivery::country_id, City::country_code);
        // `scoped_by` is belongs-to only.
        f.many(Delivery::tags).scoped_by(Delivery::country_id, Tag::id);
    }
}

fn main() {}
