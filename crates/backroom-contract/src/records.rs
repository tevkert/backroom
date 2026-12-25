//! Lists, records, writes, dry runs, relation pages, tabs and page sections.

pub use backroom::__wire::records::{
    RelationAffordance, RelationApproval, SavedWithoutData, SectionAbilities, SectionReply, SectionWritten, ViewAsPanel,
};
pub use backroom::approvals::ApprovalReceipt;
pub use backroom::link::Links;
pub use backroom::relations::RelatedPage;
pub use backroom::reorder::Reordered as ReorderReply;
pub use backroom::security::dry_run::DryRun as ResourceDryRun;
pub use backroom::security::enforce::{Draft, Labels, ListResponse as ListReply};

/// `GET /resources/{slug}/records/{id}`: one record, with its pending requests on `?with=pending`.
pub type RecordReply = backroom::__wire::records::RecordReply<'static>;

/// A created or updated record and its new version.
pub type WrittenRecord = backroom::__wire::records::WrittenRecord<'static>;
