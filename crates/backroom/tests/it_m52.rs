//! The browser distribution: the manifest against the embedded files, the paths under
//! `/vendor/backroom` per app shape, and the shell's references.

pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m52_fixtures.rs"]
pub mod m52_fixtures;

#[path = "it/m52_public_paths.rs"]
pub mod m52_public_paths;

#[path = "it/m52_distribution.rs"]
pub mod m52_distribution;

#[path = "it/m52_shell.rs"]
pub mod m52_shell;
