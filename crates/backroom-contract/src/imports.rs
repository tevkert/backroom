//! Governed bulk imports: what an `@import_check` run stores as its `result.data` (the report),
//! what an `@import` run stores (the summary), and an import approval's `diff_preview.import`.
//! A run's `result.data` is open on the wire, so tests check these by name.

pub use backroom::__wire::imports::{ImportPreview, ImportReport, ImportSummary};
