//! Countries and their cities, the reference data an order's shipping address picks from.
//! Off the sidebar, like suppliers: admins manage them, ops people read them (their pickers list
//! them).

use backroom::prelude::*;

use crate::models::{City, Country};

#[backroom::resource]
impl ModelResource for Country {
    fn options(o: &mut Options<Self>) {
        o.icon("globe")
            .group("Shop")
            .title(Country::name)
            .subtitle(Country::code)
            .search((Country::code, Country::name))
            .default_sort(Country::name, Direction::Asc)
            .navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Country::code)
            .help("ISO 3166-1 alpha-2, such as NL.")
            .rules(rules![unique, min_length(2), max_length(2)]);
        f.field(Country::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}

#[backroom::resource]
impl ModelResource for City {
    fn options(o: &mut Options<Self>) {
        o.icon("map-pin")
            .group("Shop")
            .title(City::name)
            .search((City::name,))
            .default_sort(City::name, Direction::Asc)
            .navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(City::name);
        f.field(City::country_id).label("Country").filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}
