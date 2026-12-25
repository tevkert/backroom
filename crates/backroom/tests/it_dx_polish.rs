//! DX polish: default export columns, the dashboard title, navigation weights inside a group,
//! conditional fields whose controllers only some roles write, a boolean's labels and badge, empty
//! labels, and the panel's default policy.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/dx_batch2.rs"]
pub mod dx_batch2;
#[path = "it/dx_boot.rs"]
pub mod dx_boot;
#[path = "it/dx_employees.rs"]
pub mod dx_employees;
#[path = "it/dx_navigation.rs"]
pub mod dx_navigation;
