//! Running and dry-running an action: `POST /resources/{slug}/actions/{name}` and its `/dry-run`.

pub use backroom::approvals::{DryApproval, DryConfirmation, DryQueued, DryRun as ActionDryRun, DryTargets};
pub use backroom::runs::{RunReceipt, SkipCount};
pub use backroom::view::ViewWire;
pub use backroom::{Download, Visit};

/// What an action that ran reports.
pub type Completed = backroom::__wire::actions::Completed<'static>;
