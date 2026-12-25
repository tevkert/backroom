//! Unified guards. Every surface (session API, Bearer API, MCP, CLI, approvals) calls these
//! functions; none of them touches a `ResourceStore` directly.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use laravel::db::{self, Transaction};
use serde_json::{Map, Value};

use super::{Access, FilterExpr, Op, can_read_field, can_write_field_on};
use crate::PanelRuntime;
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, AdminContext, BackroomError, BackroomResult};
use crate::i18n::{Text, msg};
use crate::model_resource::{WriteEvent, WriteRows};
use crate::resource::{CountQuery, ErasedResource, ListQuery, Row, Search, Sort, Total, Totals};
use crate::schema::{FieldDef, FieldType, WriteOp};
use crate::security::dry_run::{DryCell, DryRun};

/// Records a [`WriteStep`](crate::testing::WriteStep) under `write_steps` (testing builds only).
macro_rules! write_step {
    ($step:expr) => {
        #[cfg(feature = "testing")]
        crate::testing::write_step($step);
    };
}

/// Runs the work `at_write_point` set for this point (testing builds only); its error is the
/// stage's.
macro_rules! write_point {
    ($point:ident) => {
        #[cfg(feature = "testing")]
        crate::testing::write_point(crate::testing::WritePoint::$point).await?;
    };
}

/// Like [`write_point!`], returning `BackroomResult<()>` so callers outside a transaction can feed
/// injected errors into their retry loop.
macro_rules! write_point_result {
    ($point:ident) => {{
        #[cfg(feature = "testing")]
        {
            crate::testing::write_point(crate::testing::WritePoint::$point).await
        }
        #[cfg(not(feature = "testing"))]
        {
            Ok::<(), BackroomError>(())
        }
    }};
}

/// Runs a write's transaction, up to three times for a write with a precondition when the
/// database is busy: SQLite has no row locks, so a write from an older snapshot fails, and the retry
/// reads the newer row and answers `409`. Others run once. (A macro: the transaction's async closure
/// borrows the caller's locals, which a generic retry function can't take here.)
macro_rules! retry_busy {
    ($expected:expr, $run:expr) => {{
        let mut left = if $expected.is_some() { 3 } else { 1 };
        loop {
            let result = $run;
            left -= 1;
            if left == 0 || !matches!(result, Err(BackroomError::Busy)) {
                break result;
            }
        }
    }};
}

/// Runs a root transaction that may call `relations::change::apply`. Without relation work
/// (`$relations` false) it is [`retry_busy!`]. With it: a busy database or a deadlock up to 3
/// attempts, whether or not a precondition was sent, and a relation race (a pivot unique violation
/// or a detach count mismatch) once more; a second race answers `409 record_changed`. The retry
/// runs the whole root again: the lock, the re-plan, the writes, the hooks and the audit rows.
macro_rules! retry_root {
    ($expected:expr, $relations:expr, $run:expr) => {{
        let relations: bool = $relations;
        let mut busy_left: u32 = if relations || $expected.is_some() { 3 } else { 1 };
        let mut races_left: u32 = if relations { 2 } else { 1 };
        loop {
            let result = $run;
            match result {
                Err(BackroomError::Busy) if busy_left > 1 => busy_left -= 1,
                Err(BackroomError::RelationRace) if races_left > 1 => races_left -= 1,
                Err(BackroomError::RelationRace) => break Err(BackroomError::RecordChanged),
                other => break other,
            }
        }
    }};
}
pub(crate) use retry_root;

mod abilities;
mod authorize;
pub(crate) mod cursor;
mod delete;
pub(crate) mod evaluate;
mod inline;
#[cfg(test)]
mod keyed_skip;
mod options;
mod project;
mod read;
mod reorder;
mod search;
mod stages;
mod transaction;
mod validate;
mod values;
mod within;
mod write;

pub use abilities::*;
pub use authorize::*;
pub use delete::*;
pub(crate) use inline::{inline_tool_schema, publish_inline, readable_inline, readable_inline_of};
pub use options::*;
pub use project::*;
pub use read::*;
pub use reorder::{may_reorder, reorder};
pub use search::*;
use stages::*;
pub use transaction::*;
pub use validate::*;
pub use values::*;
pub(crate) use within::{WITHIN_PATTERN, Within};
pub use write::*;

/// Carry consumed upload tokens and the results of form conditions forward
/// to the final checks and audit. Each attempt starts with an empty carry.
#[derive(Debug, Default)]
pub(crate) struct WriteCarry {
    /// The fields cleared by `clear_when_hidden`.
    cleared: Vec<String>,
    /// Shown required fields that were set (including triggered `required_when` fields).
    required_set: Vec<String>,
    /// The `readonly_when` fields whose clause held on the stored row.
    readonly_held: Vec<String>,
    // Consumed tokens and file projections for audit.
    pub(crate) files: crate::files::write::FileCarry,
}

pub(crate) use super::export::export_with_version;
pub use super::export::{EXPORT_ROW_CAP, Export, ExportFormat, export};

/// `name`, or `name` with underscores prepended until no column `taken` has it.
pub(crate) fn free_name(name: &str, taken: &[String]) -> String {
    let mut name = name.to_owned();
    while taken.contains(&name) {
        name.insert(0, '_');
    }
    name
}

/// One CSV line. Cells starting with `=`, `+`, `-`, `@`, tab, or carriage return are prefixed
/// with `'` so spreadsheets don't evaluate them (OWASP CSV injection guidance).
pub(crate) fn csv_line(cells: impl Iterator<Item = Value>) -> String {
    let cells: Vec<String> = cells.map(csv_field).collect();
    format!("{}\n", cells.join(","))
}

/// One CSV field of [`csv_line`]: a formula prefix neutralized with `'`, then quoted when needed.
pub(crate) fn csv_field(cell: Value) -> String {
    let text = match cell {
        Value::Null => String::new(),
        Value::String(text) => text,
        other => other.to_string(),
    };
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn csv_cells_are_escaped_and_neutralized() {
        let line = csv_line(
            [
                json!("=SUM(A1)"),
                json!("a,b"),
                json!("say \"hi\""),
                json!(-3),
                Value::Null,
                json!("@x"),
            ]
            .into_iter(),
        );
        assert_eq!(line, "'=SUM(A1),\"a,b\",\"say \"\"hi\"\"\",'-3,,'@x\n");
    }
}
