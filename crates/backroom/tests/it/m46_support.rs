//! Reading an explanation in a test: one decision by its subject, and what decided it.

use backroom::context::{Actor, Surface};
use backroom::inspect::{ExplainCheck, ExplainDecision, ExplainReport, ExplainRequest, Verdict};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::m46_fixtures::runtime;

/// The explanation of `slug` for `actor` on `surface` (hypothetical: as `--kind`).
pub async fn explain(
    app: &Application,
    slug: &str,
    actor: Actor,
    hypothetical: bool,
    surface: Surface,
    record: Option<&str>,
) -> ExplainReport {
    let slug = slug.to_owned();
    let record = record.map(str::to_owned);
    app.scope(async move || {
        let rt = runtime().await;
        let mut request = if hypothetical {
            ExplainRequest::hypothetical(actor)
        } else {
            ExplainRequest::new(actor)
        }
        .on(surface);
        if let Some(record) = record {
            request = request.record(record);
        }
        let report = backroom::inspect::explain(&rt, &slug, &request).await?;
        backroom_test_support::wire::assert_wire_value("ExplainReport", &serde_json::to_value(&report)?);
        Ok::<_, laravel::Error>(report)
    })
    .await
    .expect("explained")
}

/// A hypothetical person with `roles`.
pub fn human(roles: &[&str]) -> Actor {
    Actor::human("inspect:human").roles(roles.iter().copied())
}

/// A hypothetical agent with `roles`.
pub fn agent(roles: &[&str]) -> Actor {
    Actor::agent("inspect:agent").roles(roles.iter().copied())
}

/// The decision about `subject`, written as the text report names it: `update`, `field pin read`,
/// `action close run`, `relation tags set`, `related many.tags`, `tool tickets_update`.
pub fn decision<'r>(report: &'r ExplainReport, subject: &str) -> &'r ExplainDecision {
    let words: Vec<&str> = subject.split(' ').collect();
    let wanted = match words.as_slice() {
        [op] => json!({ "kind": "operation", "op": op }),
        ["field", field, access] => json!({ "kind": "field", "field": field, "access": access }),
        ["action", action, step] => json!({ "kind": "action", "action": action, "step": step }),
        ["relation", field, op] => json!({ "kind": "relation", "field": field, "op": op }),
        ["related", tab] => json!({ "kind": "related", "tab": tab }),
        ["tool", tool] => json!({ "kind": "tool", "tool": tool }),
        _ => panic!("`{subject}` names no subject"),
    };
    report
        .decisions
        .iter()
        .find(|decision| same(&serde_json::to_value(&decision.subject).expect("subject"), &wanted))
        .unwrap_or_else(|| {
            panic!(
                "no decision about `{subject}` in {}",
                backroom::inspect::render_explain(report)
            )
        })
}

fn same(left: &Value, right: &Value) -> bool {
    left.as_object().is_some_and(|left| {
        right.as_object().is_some_and(|right| {
            left.len() == right.len() && right.iter().all(|(key, value)| left.get(key) == Some(value))
        })
    })
}

/// Whether the report decides `subject` at all.
pub fn has(report: &ExplainReport, subject: &str) -> bool {
    std::panic::catch_unwind(|| {
        let _ = decision(report, subject);
    })
    .is_ok()
}

/// The check that decided `decision`.
pub fn reason(decision: &ExplainDecision) -> &ExplainCheck {
    let index = decision.reason.unwrap_or_else(|| panic!("no reason: {decision:?}"));
    &decision.checks[index as usize]
}

/// Asserts `subject`'s verdict, and (when it isn't allowed) its controlling check's kind, verdict
/// and detail.
#[track_caller]
pub fn assert_decided(
    report: &ExplainReport,
    subject: &str,
    verdict: Verdict,
    controlling: Option<(&str, Verdict, &str)>,
) {
    let found = decision(report, subject);
    assert_eq!(found.verdict, verdict, "{subject}: {found:#?}");
    match controlling {
        Some((kind, check_verdict, detail)) => {
            let check = reason(found);
            let wire = serde_json::to_value(check.kind).expect("kind");
            assert_eq!(wire, kind, "{subject}: {found:#?}");
            assert_eq!(check.verdict, check_verdict, "{subject}: {found:#?}");
            assert_eq!(check.detail, detail, "{subject}: {found:#?}");
        }
        None => assert!(found.reason.is_none(), "{subject} has a reason: {found:#?}"),
    }
}
