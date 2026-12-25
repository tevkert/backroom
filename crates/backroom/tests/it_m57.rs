//! Resource screens: an extension element as the body of a resource's list, record page, create
//! or edit form, declared per mode, checked at boot and projected per actor.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m57_form_fields.rs"]
pub mod m57_form_fields;
#[path = "it/m57_screen_boot.rs"]
pub mod m57_screen_boot;
#[path = "it/m57_screen_wire.rs"]
pub mod m57_screen_wire;
