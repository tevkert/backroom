//! Multi-panel shell polish. The panel switcher's tests
//! live in `it_security` (`m30_switcher`), beside the impersonation fixtures they reuse.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m30_approvals.rs"]
pub mod m30_approvals;
#[path = "it/m30_banner.rs"]
pub mod m30_banner;
#[path = "it/m30_shell.rs"]
pub mod m30_shell;
