//! DX polish: writable timestamps, multi-column default sorts, a file's stored name and size, and
//! column tooltips.
pub(crate) use backroom_test_support as common;
#[allow(unused_imports)]
pub(crate) use backroom_test_support::{only_on, skip_on};

#[path = "it/m17_files_fixtures.rs"]
pub mod m17_files_fixtures;
#[path = "it/m72d_file_meta.rs"]
pub mod m72d_file_meta;
#[path = "it/m72d_sort.rs"]
pub mod m72d_sort;
#[path = "it/m72d_tooltip.rs"]
pub mod m72d_tooltip;
#[path = "it/m72d_writable.rs"]
pub mod m72d_writable;
