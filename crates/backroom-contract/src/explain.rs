//! `backroom:inspect --explain` and `--surfaces` with `--json`: why each decision about an actor
//! came out the way it did. No route sends them, so tests check the command's output by name.

pub use backroom::__wire::explain::{ExplainReport, SurfacesReport};
