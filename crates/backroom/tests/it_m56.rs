//! Form elements: an extension element that edits a declared panel's or group's fields on a
//! resource's create and edit forms, and the lazy entry modules that load it.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m56_form_boot.rs"]
pub mod m56_form_boot;
#[path = "it/m56_form_wire.rs"]
pub mod m56_form_wire;
