//! Why a decision came out as it did, recorded by the code that decides it.
//!
//! Each function that decides what an actor gets has one body, generic over a [`Trace`]. Requests
//! run it with [`NoTrace`], which is zero-sized and whose methods are empty, so they build no
//! check, format no detail and ask nothing extra. `inspect --explain` runs the same body with an
//! [`Explain`], which keeps the checks in the order the code made them and which one decided.
//!
//! A trace is evidence about one outcome; it never says which subject (an operation, a field, a
//! tool) it is about. Functions with several outcomes hand one trace per outcome to a sink, and
//! only the report assembler in `inspect` pairs traces with subjects.

use crate::security::{Access, Op};
use crate::wire::explain::{CheckKind, ExplainCheck, Verdict};

/// One check, as reported: its kind, what it found, and a sentence saying what it checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Check {
    pub(crate) kind: CheckKind,
    pub(crate) verdict: Verdict,
    pub(crate) detail: String,
}

impl From<&Check> for ExplainCheck {
    fn from(check: &Check) -> Self {
        ExplainCheck {
            kind: check.kind,
            verdict: check.verdict,
            detail: check.detail.clone(),
        }
    }
}

/// Where traced code records what it checked: the evidence of one outcome.
pub(crate) trait Trace: Default + Clone + Send {
    /// Records a check. `detail` runs only when collecting.
    fn check(&mut self, kind: CheckKind, verdict: Verdict, detail: impl FnOnce() -> String);
    /// Records a check and marks it as what decided this trace's outcome.
    fn decides(&mut self, kind: CheckKind, verdict: Verdict, detail: impl FnOnce() -> String);
    /// Appends `sub`'s checks after this trace's. With `controlling`, `sub`'s controlling check
    /// (when it has one) becomes this trace's: the sub-decision's outcome is this one's.
    fn absorb(&mut self, sub: &Self, controlling: bool);
    /// The collecting buffer, for the one boundary that is a trait object
    /// (`ErasedResource::access_explained`).
    fn explain(&mut self) -> Option<&mut Explain>;
}

/// The collector of every normal request: it records nothing and calls no detail.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NoTrace;

const _: () = assert!(std::mem::size_of::<NoTrace>() == 0);

impl Trace for NoTrace {
    #[inline(always)]
    fn check(&mut self, _: CheckKind, _: Verdict, _: impl FnOnce() -> String) {}
    #[inline(always)]
    fn decides(&mut self, _: CheckKind, _: Verdict, _: impl FnOnce() -> String) {}
    #[inline(always)]
    fn absorb(&mut self, _: &Self, _: bool) {}
    #[inline(always)]
    fn explain(&mut self) -> Option<&mut Explain> {
        None
    }
}

/// The collecting trace: the checks in evaluation order, and the index of the one that decided.
#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct Explain {
    checks: Vec<Check>,
    controlling: Option<usize>,
}

impl Explain {
    fn push(&mut self, kind: CheckKind, verdict: Verdict, detail: String) {
        #[cfg(feature = "testing")]
        crate::testing::count_check();
        self.checks.push(Check { kind, verdict, detail });
    }

    /// The checks, in the order the code made them.
    pub(crate) fn checks(&self) -> &[Check] {
        &self.checks
    }

    /// The index of the check that decided, if one did.
    pub(crate) fn controlling(&self) -> Option<usize> {
        self.controlling
    }
}

impl Trace for Explain {
    fn check(&mut self, kind: CheckKind, verdict: Verdict, detail: impl FnOnce() -> String) {
        self.push(kind, verdict, detail());
    }

    fn decides(&mut self, kind: CheckKind, verdict: Verdict, detail: impl FnOnce() -> String) {
        self.push(kind, verdict, detail());
        self.controlling = Some(self.checks.len() - 1);
    }

    fn absorb(&mut self, sub: &Self, controlling: bool) {
        let offset = self.checks.len();
        self.checks.extend(sub.checks.iter().cloned());
        if controlling && let Some(index) = sub.controlling {
            self.controlling = Some(offset + index);
        }
    }

    fn explain(&mut self) -> Option<&mut Explain> {
        Some(self)
    }
}

/// `Allow`, `Deny` or `Scope`, as a detail names an [`Access`].
pub(crate) fn access_name(access: &Access) -> &'static str {
    match access {
        Access::Allow => "Allow",
        Access::Deny => "Deny",
        Access::Scope(_) => "Scope",
    }
}

/// The verdict a check of an [`Access`] reports.
pub(crate) fn access_verdict(access: &Access) -> Verdict {
    match access {
        Access::Allow => Verdict::Allowed,
        Access::Deny => Verdict::Denied,
        Access::Scope(_) => Verdict::Conditional,
    }
}

/// An operation as details name it: `List`, `Action(refund)`, `Widget(revenue)`.
pub(crate) fn op_name(op: &Op) -> String {
    match op {
        Op::Action(name) => format!("Action({name})"),
        Op::Widget(id) => format!("Widget({id})"),
        other => format!("{other:?}"),
    }
}

/// What an opaque `access` (a hand-written resource's) reports: its verdict only.
pub(crate) fn opaque_access(trace: &mut Explain, op: &Op, decided: &Result<Access, crate::context::BackroomError>) {
    match decided {
        Ok(access) => {
            let verdict = access_verdict(access);
            let detail = || format!("`access` returned `{}` for `{}`", access_name(access), op_name(op));
            if matches!(access, Access::Allow) {
                trace.check(CheckKind::AccessHook, verdict, detail);
            } else {
                trace.decides(CheckKind::AccessHook, verdict, detail);
            }
        }
        Err(error) if error.is_forbidden() => {
            trace.decides(CheckKind::AccessHook, Verdict::Denied, || {
                format!("`access` refused `{}`: {error}", op_name(op))
            });
        }
        Err(error) => {
            trace.decides(CheckKind::AccessHook, Verdict::Error, || {
                format!("`access` failed: {error}")
            });
        }
    }
}

/// What a model resource's `access` hook returned for `op`, given the policy's decision: the hook
/// decides when it changed the outcome, and leaves the policy's check in control otherwise.
pub(crate) fn hook_access(
    trace: &mut Explain,
    op: &Op,
    policy: &Access,
    hooked: &Result<Access, crate::context::BackroomError>,
) {
    match hooked {
        Ok(access) if same_access(policy, access) => {
            trace.check(CheckKind::AccessHook, access_verdict(access), || {
                format!("`access` returned `{}` for `{}`", access_name(access), op_name(op))
            });
        }
        Ok(access) => {
            trace.decides(CheckKind::AccessHook, access_verdict(access), || {
                format!(
                    "`access` returned `{}` for `{}` (the policy decided `{}`)",
                    access_name(access),
                    op_name(op),
                    access_name(policy)
                )
            });
        }
        Err(error) if error.is_forbidden() => {
            trace.decides(CheckKind::AccessHook, Verdict::Denied, || {
                format!("`access` refused `{}`: {error}", op_name(op))
            });
        }
        Err(error) => {
            trace.decides(CheckKind::AccessHook, Verdict::Error, || {
                format!("`access` failed: {error}")
            });
        }
    }
}

/// Whether two decisions are the same: the same effect and, for scopes, the same expression.
fn same_access(left: &Access, right: &Access) -> bool {
    match (left, right) {
        (Access::Allow, Access::Allow) | (Access::Deny, Access::Deny) => true,
        (Access::Scope(left), Access::Scope(right)) => left == right,
        _ => false,
    }
}

/// A test's probe inside the MCP handler: one explained decision, so the test can show the check
/// counter reaches the handler's task.
#[cfg(feature = "testing")]
pub(crate) async fn probe(rt: &crate::PanelRuntime, admin: &crate::context::AdminContext) {
    if let Some(res) = rt.resources().first() {
        let mut trace = Explain::default();
        let _ = crate::security::enforce::authorize_traced(res.as_ref(), admin, Op::List, false, &mut trace).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_trace_calls_no_detail() {
        let mut trace = NoTrace;
        trace.check(CheckKind::Policy, Verdict::Denied, || unreachable!("a detail ran"));
        trace.decides(CheckKind::Policy, Verdict::Denied, || unreachable!("a detail ran"));
        assert!(trace.explain().is_none());
    }

    #[test]
    fn absorb_keeps_order_and_moves_the_controlling_check() {
        let mut parent = Explain::default();
        parent.check(CheckKind::Store, Verdict::Allowed, || {
            "the store creates records".into()
        });
        let mut sub = Explain::default();
        sub.check(CheckKind::Policy, Verdict::Allowed, || "a".into());
        sub.decides(CheckKind::Policy, Verdict::Denied, || "b".into());
        let mut evidence = parent.clone();
        evidence.absorb(&sub, false);
        assert_eq!(evidence.checks().len(), 3);
        assert_eq!(evidence.controlling(), None);
        parent.absorb(&sub, true);
        assert_eq!(parent.controlling(), Some(2));
        assert_eq!(parent.checks()[2].detail, "b");
        // A sub-trace without a controlling check leaves the parent's.
        let mut decided = Explain::default();
        decided.decides(CheckKind::Roles, Verdict::Denied, || "c".into());
        decided.absorb(&Explain::default(), true);
        assert_eq!(decided.controlling(), Some(0));
    }
}
