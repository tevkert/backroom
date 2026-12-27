//! What deferred work runs against: the facts of an action's declaration that decide what an
//! approved request or a queued run does, frozen when the work is requested and compared when it
//! executes. A deploy between the two that changed any of them ends the work `stale`, so the
//! request never runs under a meaning its requester and approver didn't see.
//!
//! Only what changes which rows are touched, or how, is in the list. Presentation (labels,
//! placement, confirm texts) and the facts re-checked live anyway (roles, approval, `can_run`)
//! stay out, so ordinary edits never strand outstanding work.

use serde_json::Value;

use crate::action::{ActionTarget, ErasedAction, Freshness, SideEffect};
use crate::context::ActorKind;
use crate::i18n::{Text, msg};
use crate::lifecycle::BuiltinOp;
use crate::resource::ErasedResource;

/// The format of the stored object. A release that adds or respells a field bumps it, and work
/// stored under another format reads as missing (its requester asks again).
const FORMAT: u64 = 1;

/// What a kernel operation (restore, a relation link, a confirmed delete, an import) does, as
/// this release defines it. A release that changes one bumps it and says so in its upgrade notes.
pub(crate) const BUILTIN_REVISION: u32 = 1;

/// The one stored key that isn't compared: how much of its targets the request named versions
/// for, read by the freshness re-check.
const VERSIONS: &str = "versions";

/// An action's contract: its compared fields in their stored order, and the request's versions
/// flag when it was requested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Contract {
    fields: Vec<(&'static str, Value)>,
}

/// How a stored contract compares with the current one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Same,
    /// None was stored, or it can't be read as this release's format.
    Missing,
    /// The names of the fields that differ, went missing or were added.
    Changed(Vec<String>),
    Limits(Vec<String>),
}

impl Verdict {
    /// The stale code and its message key: `None` when the contract is the same.
    pub(crate) const fn code(&self) -> Option<&'static str> {
        match self {
            Self::Same => None,
            Self::Missing => Some(MISSING),
            Self::Changed(_) => Some(CHANGED),
            Self::Limits(_) => Some(LIMITS),
        }
    }

    /// The differing field names, for the log.
    pub(crate) fn fields(&self) -> &[String] {
        match self {
            Self::Changed(fields) => fields,
            _ => &[],
        }
    }
}

/// The stale code of work whose action changed.
pub(crate) const CHANGED: &str = "contract_changed";
/// The stale code of work stored without a readable contract (before the upgrade that added it).
pub(crate) const MISSING: &str = "contract_missing";

/// The stale code of work that no longer fits its action's current limits.
pub(crate) const LIMITS: &str = "limits_changed";

/// What deciding an approval that ended stale with `code` answers.
pub(crate) fn refusal(code: &str) -> Text {
    match code {
        CHANGED => msg!("refusal.contract_changed"),
        MISSING => msg!("refusal.contract_missing"),
        _ => msg!("refusal.limits_changed"),
    }
}

/// The error of a run that ended stale with `code`.
pub(crate) fn run_error(code: &str) -> Text {
    match code {
        CHANGED => msg!("run.error.contract_changed"),
        MISSING => msg!("run.error.contract_missing"),
        _ => msg!("run.error.limits_changed"),
    }
}

/// Only declaration keys in this list can reach a deployment report.
pub(crate) const COMPARED: [&str; 10] = [
    "v",
    "source",
    "operation",
    "revision",
    "target",
    "execution",
    "side_effect",
    "on_refusal",
    "relation",
    "transition",
];

pub(crate) fn revision(action: &dyn ErasedAction) -> u32 {
    if action.builtin().is_some() || action.import_stage().is_some() || action.name() == crate::lifecycle::DELETE {
        BUILTIN_REVISION
    } else {
        action.revision()
    }
}

impl Contract {
    /// The contract `action` of `res` has now. A `@delete` request's action carries its kind
    /// (a move to trash or a hard delete), as the request froze it.
    pub(crate) fn current(res: &dyn ErasedResource, action: &dyn ErasedAction) -> Self {
        let builtin = action.builtin();
        let operation = match (builtin.map(|builtin| builtin.op), action.import_stage()) {
            (Some(BuiltinOp::Restore), _) => "restore",
            (Some(BuiltinOp::ForceDelete), _) => "force_delete",
            (Some(BuiltinOp::Attach { .. }), _) => "attach",
            (Some(BuiltinOp::Detach { .. }), _) => "detach",
            (_, Some(crate::import::ImportStage::Check)) => "import.check",
            (_, Some(crate::import::ImportStage::Commit)) => "import.commit",
            _ if action.name() == crate::lifecycle::DELETE => {
                if action.side_effect() == SideEffect::Destructive {
                    "delete.hard"
                } else {
                    "delete.trash"
                }
            }
            _ => "action",
        };
        let [
            v,
            source_key,
            operation_key,
            revision_key,
            target_key,
            execution,
            side_effect,
            on_refusal,
            relation_key,
            transition_key,
        ] = COMPARED;
        let queued = action.queue().is_some() && builtin.is_none();
        let mut fields = vec![
            (v, Value::from(FORMAT)),
            (source_key, Value::from(source(res))),
            (operation_key, Value::from(operation)),
            (revision_key, Value::from(revision(action))),
            (target_key, Value::from(target(action.target()))),
            (execution, Value::from(if queued { "queued" } else { "direct" })),
            (side_effect, Value::from(action.side_effect().as_str())),
            (on_refusal, Value::from(action.on_refusal().as_str())),
        ];
        if let Some(field) = builtin.and_then(|builtin| builtin.op.relation()) {
            fields.push((relation_key, Value::from(relation(res, field))));
        }
        if let Some(edge) = crate::transitions::descriptor(res, action.name()) {
            fields.push((transition_key, edge));
        }
        Self { fields }
    }

    /// The contract stored with a request, with its versions flag.
    pub(crate) fn requested(res: &dyn ErasedResource, action: &dyn ErasedAction, versions: Versions) -> Self {
        let mut contract = Self::current(res, action);
        contract.fields.push((VERSIONS, Value::from(versions.as_str())));
        contract
    }

    /// The stored text: one JSON object, its keys in a fixed order.
    pub(crate) fn json(&self) -> String {
        let mut object = String::from("{");
        for (index, (name, value)) in self.fields.iter().enumerate() {
            if index > 0 {
                object.push(',');
            }
            object.push_str(&Value::from(*name).to_string());
            object.push(':');
            object.push_str(&value.to_string());
        }
        object.push('}');
        object
    }
}

/// How much of its targets a request named versions for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Versions {
    /// Every target.
    All,
    /// Some, not all.
    Some,
    /// None (or it has no targets).
    None,
    /// Its targets were selected by a query, which names no versions.
    Query,
}

impl Versions {
    /// The flag of a request on `target_ids` (or a query), naming versions for `versioned`.
    pub(crate) fn of(target_ids: &[String], query: bool, versioned: impl Fn(&str) -> bool) -> Self {
        if query {
            return Self::Query;
        }
        let named = target_ids.iter().filter(|id| versioned(id)).count();
        match named {
            0 => Self::None,
            named if named == target_ids.len() => Self::All,
            _ => Self::Some,
        }
    }

    /// The flag of `request`.
    pub(crate) fn of_request(request: &crate::approvals::ActionRequest) -> Self {
        Self::of(&request.target_ids, request.target_query.is_some(), |id| {
            request.expected_versions.contains_key(id)
        })
    }

    /// The stored spelling.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Some => "some",
            Self::None => "none",
            Self::Query => "query",
        }
    }
}

/// Compare before applying live limits, in the same order at decision, start and preflight.
/// A query has no per-target versions, even when it matched no rows.
pub(crate) fn assess(
    res: &dyn ErasedResource,
    action: &dyn ErasedAction,
    count: usize,
    kind: ActorKind,
    stored: Option<&str>,
) -> Verdict {
    let verdict = compare(stored, &Contract::current(res, action));
    if verdict != Verdict::Same {
        return verdict;
    }
    let mut limits = Vec::new();
    if count > action.max_targets() {
        limits.push("max_targets".to_owned());
    }
    if action.freshness() == Freshness::Required && kind != ActorKind::Human {
        let versions = stored_versions(stored);
        if versions.as_deref() == Some(Versions::Query.as_str())
            || (count > 0 && versions.as_deref() != Some(Versions::All.as_str()))
        {
            limits.push("freshness".to_owned());
        }
    }
    if limits.is_empty() {
        Verdict::Same
    } else {
        Verdict::Limits(limits)
    }
}

/// The versions flag `stored` carries, if it is readable.
fn stored_versions(stored: Option<&str>) -> Option<String> {
    let stored: Value = serde_json::from_str(stored?).ok()?;
    stored.get(VERSIONS)?.as_str().map(str::to_owned)
}

/// How `stored` compares with `current`. Unreadable, of another format, or absent is
/// [`Verdict::Missing`]; any compared field that differs, is absent or was added is
/// [`Verdict::Changed`]. The versions flag isn't compared.
pub(crate) fn compare(stored: Option<&str>, current: &Contract) -> Verdict {
    let Some(Value::Object(stored)) = stored.and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
        return Verdict::Missing;
    };
    if stored.get("v").and_then(Value::as_u64) != Some(FORMAT) {
        return Verdict::Missing;
    }
    let mut changed: Vec<String> = current
        .fields
        .iter()
        .filter(|(name, _)| *name != VERSIONS)
        .filter(|(name, value)| stored.get(*name) != Some(value))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    changed.extend(
        stored
            .keys()
            .filter(|name| name.as_str() != VERSIONS && !current.fields.iter().any(|(known, _)| known == name))
            .cloned(),
    );
    if changed.is_empty() {
        Verdict::Same
    } else {
        Verdict::Changed(changed)
    }
}

/// How the contract a held delete's request `stored` compares with what `res`'s delete does today: a
/// move to trash or a hard delete. A store that can no longer delete in the approval's transaction
/// is another source, also when it doesn't name its table.
pub(crate) fn compare_delete(res: &dyn ErasedResource, stored: Option<&str>) -> Verdict {
    let hard = res.store().soft_delete_column().is_none();
    let current = Contract::current(res, crate::lifecycle::delete_request(hard));
    match compare(stored, &current) {
        Verdict::Same if !crate::approvals::holds_delete_request(res) => Verdict::Changed(vec!["source".to_owned()]),
        verdict => verdict,
    }
}

/// The rows a request's target ids address: the physical table and its key column, or only the
/// key for a store that doesn't name its table.
fn source(res: &dyn ErasedResource) -> String {
    let key = res.id_field();
    match res.store().table_identity() {
        Some(table) => format!("table:{table}#{key}"),
        None => format!("store#{key}"),
    }
}

const fn target(target: ActionTarget) -> &'static str {
    match target {
        ActionTarget::Records => "records",
        ActionTarget::Single => "single",
        ActionTarget::Standalone => "standalone",
    }
}

/// The rows a relation built-in links: the related table and key, through the pivot table and
/// its two columns.
fn relation(res: &dyn ErasedResource, field: &str) -> String {
    let many = res.relation_decls().iter().find_map(|declared| match &declared.kind {
        crate::relations::DeclaredKind::Many(many) if declared.field == field => Some(&many.relation),
        _ => None,
    });
    let Some(many) = many else {
        return format!("field:{field}");
    };
    let related = &many.related;
    let related = format!(
        "table:{}:{}#{}",
        related.connection.unwrap_or(""),
        related.table,
        related.key
    );
    match &many.facts {
        // The pivot lives on the parent's connection: a plan runs on one.
        Some(facts) => format!(
            "{related} via table:{}:{}({},{})",
            many.parent.connection.unwrap_or(""),
            facts.table,
            facts.parent_column,
            facts.related_column
        ),
        None => related,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current() -> Contract {
        Contract {
            fields: vec![
                ("v", Value::from(FORMAT)),
                ("source", Value::from("table::parcels#id")),
                ("operation", Value::from("action")),
                ("revision", Value::from(1)),
                ("on_refusal", Value::from("fail_all")),
            ],
        }
    }

    #[test]
    fn each_part_of_a_transition_is_contractual() {
        let mut contract = current();
        let base = serde_json::json!({"column":"assignee_id","from":[{"value":1}],"to":{"value":2}});
        contract.fields.push(("transition", base.clone()));
        for (field, change) in [
            ("column", serde_json::json!("owner_id")),
            ("from", serde_json::json!([{"value":3}])),
            ("to", serde_json::json!({"null":true})),
            ("to", serde_json::json!({"actor":true})),
            ("to", serde_json::json!({"value":3})),
        ] {
            let previous = stored(|object| {
                let mut edge = base.clone();
                edge[field] = change;
                object.insert("transition".to_owned(), edge);
            });
            assert_eq!(
                compare(Some(&previous), &contract),
                Verdict::Changed(vec!["transition".to_owned()])
            );
        }
    }

    fn stored(edit: impl FnOnce(&mut serde_json::Map<String, Value>)) -> String {
        let Value::Object(mut object) = serde_json::from_str(&current().json()).expect("json") else {
            panic!("an object");
        };
        edit(&mut object);
        Value::Object(object).to_string()
    }

    #[test]
    fn the_stored_text_keeps_the_declared_key_order() {
        let mut contract = current();
        contract.fields.push((VERSIONS, Value::from("none")));
        assert_eq!(
            contract.json(),
            r#"{"v":1,"source":"table::parcels#id","operation":"action","revision":1,"on_refusal":"fail_all","versions":"none"}"#
        );
    }

    #[test]
    fn an_equal_contract_is_the_same_whatever_its_versions_flag() {
        assert_eq!(compare(Some(&current().json()), &current()), Verdict::Same);
        let flagged = stored(|object| {
            object.insert(VERSIONS.to_owned(), Value::from("all"));
        });
        assert_eq!(compare(Some(&flagged), &current()), Verdict::Same);
    }

    #[test]
    fn an_absent_unreadable_or_foreign_contract_is_missing() {
        assert_eq!(compare(None, &current()), Verdict::Missing);
        for text in [
            "{",
            "[]",
            "[1]",
            "\"text\"",
            "null",
            "{}",
            r#"{"source":"table::parcels#id"}"#,
        ] {
            assert_eq!(compare(Some(text), &current()), Verdict::Missing, "{text}");
        }
        let newer = stored(|object| {
            object.insert("v".to_owned(), Value::from(2));
        });
        assert_eq!(compare(Some(&newer), &current()), Verdict::Missing);
        let spelled = stored(|object| {
            object.insert("v".to_owned(), Value::from("1"));
        });
        assert_eq!(compare(Some(&spelled), &current()), Verdict::Missing);
    }

    #[test]
    fn a_differing_absent_or_added_field_is_a_change_named_by_field() {
        let lost = stored(|object| {
            object.remove("on_refusal");
        });
        assert_eq!(
            compare(Some(&lost), &current()),
            Verdict::Changed(vec!["on_refusal".to_owned()])
        );
        let added = stored(|object| {
            object.insert("label".to_owned(), Value::from("Ship"));
        });
        assert_eq!(
            compare(Some(&added), &current()),
            Verdict::Changed(vec!["label".to_owned()])
        );
        let retyped = stored(|object| {
            object.insert("revision".to_owned(), Value::from("1"));
        });
        assert_eq!(
            compare(Some(&retyped), &current()),
            Verdict::Changed(vec!["revision".to_owned()])
        );
        let moved = stored(|object| {
            object.insert("source".to_owned(), Value::from("table::crates#id"));
            object.insert("operation".to_owned(), Value::from("restore"));
        });
        assert_eq!(
            compare(Some(&moved), &current()),
            Verdict::Changed(vec!["source".to_owned(), "operation".to_owned()])
        );
    }

    #[test]
    fn the_versions_flag_counts_the_named_targets() {
        let ids = ["1".to_owned(), "2".to_owned(), "3".to_owned()];
        assert_eq!(Versions::of(&ids, false, |_| true), Versions::All);
        assert_eq!(Versions::of(&ids, false, |id| id == "2"), Versions::Some);
        assert_eq!(Versions::of(&ids, false, |_| false), Versions::None);
        assert_eq!(Versions::of(&ids, true, |_| true), Versions::Query);
        assert_eq!(Versions::of(&[], false, |_| true), Versions::None);
    }
}
