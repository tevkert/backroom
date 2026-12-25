//! Running actions and the database-backed approval engine.
//!
//! * [`run_action`] authorizes an action (roles, `Op::Action`, and the `Op::Get` scope of every
//!   target), validates its input against the canonical schema, then either runs it in a
//!   transaction or freezes it as a pending approval.
//! * [`approve`] re-authenticates the requester's *live* identity, then claims, re-verifies,
//!   checks freshness, and executes inside one transaction whose non-success outcomes return
//!   `Ok(..)` so their terminal status commits. A failing action rolls back its writes and is
//!   then marked `failed` in a second, short transaction.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use laravel::db::{self, Json};
use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

use crate::PanelRuntime;
use crate::action::{
    ActionResponse, ActionTarget, ApprovalPolicy, ErasedAction, Freshness, OnRefusal, QueueSpec, SideEffect, Visit,
    safe_download_url,
};
use crate::audit::{self, AuditEntry, Outcome};
use crate::context::{Actor, ActorKind, AdminContext, BackroomError, BackroomResult, Surface, Trashed};
use crate::i18n::msg;
use crate::resource::{CheckedTargets, ErasedResource, Row};
use crate::runs::{SkippedTarget, TargetOutcomes};
use crate::schema::FieldType;
use crate::schema::canonical::{canonical_decimal, canonical_hash};
use crate::security::can_read_field;
use crate::security::enforce::{self, Ended, authorize, transaction, transaction_ended};
use crate::security::{FilterExpr, Op, tokens};

mod authorize;
mod checks;
mod decide;
mod execute;
mod ledger;
mod query;
mod submit;
mod targets;
mod types;
mod view;

pub(crate) use authorize::*;
pub use checks::*;
pub use decide::*;
pub(crate) use execute::*;
pub use ledger::*;
pub use query::*;
pub use submit::*;
pub use targets::*;
pub use types::*;
pub use view::*;

struct Pending<'a> {
    res: &'a dyn ErasedResource,
    action: &'a dyn ErasedAction,
    target_ids: Vec<String>,
    input: Value,
    rows: Vec<Value>,
    approver_roles: Vec<String>,
    ttl_seconds: u64,
    /// The owner who confirms it (a confirmation request).
    confirm_by: Option<String>,
    key: String,
    request_hash: String,
    /// All matching: the query (`target_ids` are its runnable keys).
    target_query: Option<TargetQuery>,
    /// All matching: how many records it selected.
    matched: Option<u64>,
    /// An action that skips what it can't run: the targets frozen out (`target_ids` are the
    /// rest).
    rejected: Vec<SkippedTarget>,
    // --- A relation request's frozen delta.
    relation: Option<crate::relations::approval::Frozen>,
    /// How much of its targets the request named versions for (stored with its contract).
    versions: crate::contract::Versions,
    /// Why the requester asks, as [`checked_reason`] returns it.
    reason: Option<String>,
}
