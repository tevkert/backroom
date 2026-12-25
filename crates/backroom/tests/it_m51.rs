//! Display elements: an extension element that renders a field's value read-only in list cells,
//! related cells, the record page, the peek sheet and form asides.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m51_display_boot.rs"]
pub mod m51_display_boot;
#[path = "it/m51_display_wire.rs"]
pub mod m51_display_wire;
#[path = "it/m51_generator.rs"]
pub mod m51_generator;
