//! Read-only comparison of stored work with this deployment's declarations.
//! Only the bounded, sanitized group keys cross the reporting boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;

use futures::FutureExt;
use laravel::console::{Console, clap};
use laravel::container::Inject;
use serde::Serialize;

use crate::{import, lifecycle, panels, panels::PanelRegistry};

mod scan;

#[derive(clap::Parser)]
#[command(
    name = "backroom:preflight",
    about = "Compare outstanding work with the candidate deployment"
)]
pub(crate) struct Command {
    /// Limit the scan to a declared or stored panel.
    #[arg(long)]
    panel: Option<String>,
    /// Exit 3 on incompatibilities or incomplete evidence.
    #[arg(long)]
    strict: bool,
    /// Print one JSON object.
    #[arg(long)]
    json: bool,
}

#[laravel::console::command]
impl Command {
    async fn handle(self, console: &mut Console, registry: Inject<PanelRegistry>) -> laravel::Result<u8> {
        let result = AssertUnwindSafe(scan::scan(&registry, self.panel.as_deref()))
            .catch_unwind()
            .await;
        let (output, status) = render_result(
            result.unwrap_or_else(|_| Err(laravel::Error::msg("Scan failed"))),
            self.json,
            self.strict,
        );
        console.line(output);
        Ok(status)
    }
}

fn render_result(result: laravel::Result<Option<Report>>, json: bool, strict: bool) -> (String, u8) {
    match result {
        Ok(Some(report)) => report.render(json, strict),
        Ok(None) => failure(json, "invalid_panel"),
        Err(_) => failure(json, "scan_failed"),
    }
}

fn failure(json: bool, code: &'static str) -> (String, u8) {
    let text = if json {
        serde_json::json!({"error":code}).to_string()
    } else {
        format!("Preflight failed ({code}).")
    };
    (text, 1)
}

#[derive(Default)]
struct Report {
    groups: BTreeMap<Group, usize>,
    unreadable: usize,
    migration_required: BTreeSet<&'static str>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    panel: String,
    kind: &'static str,
    resource: String,
    action: String,
    verdict: &'static str,
    changed_fields: Vec<&'static str>,
}

struct Finding(&'static str, Vec<&'static str>);

impl Finding {
    fn new(code: &'static str) -> Self {
        Self(code, Vec::new())
    }
}

fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn action_id(value: &str) -> bool {
    identifier(value)
        || matches!(
            value,
            lifecycle::DELETE | lifecycle::RESTORE | lifecycle::FORCE_DELETE | import::CHECK | import::COMMIT
        )
        || value
            .strip_prefix("@attach.")
            .or_else(|| value.strip_prefix("@detach."))
            .is_some_and(crate::relations::paths::valid_name)
}

fn safe(value: &str, valid: bool) -> String {
    if valid {
        value.to_owned()
    } else {
        "<removed>".to_owned()
    }
}

impl Report {
    fn add(&mut self, kind: &'static str, item: &scan::Item, Finding(verdict, mut changed_fields): Finding) {
        changed_fields.sort_unstable();
        changed_fields.dedup();
        let group = Group {
            panel: safe(&item.panel, panels::is_valid_id(&item.panel)),
            kind,
            resource: safe(
                &item.resource,
                identifier(&item.resource)
                    || item
                        .resource
                        .strip_prefix("page.")
                        .is_some_and(crate::pages::valid_page_id),
            ),
            action: safe(&item.action, action_id(&item.action)),
            verdict,
            changed_fields,
        };
        *self.groups.entry(group).or_default() += 1;
    }

    /// Adds a finding about a token (its id is the `action`) or a field (`resource`'s).
    fn note(&mut self, kind: &'static str, panel: &str, resource: &str, name: &str, verdict: &'static str) {
        let group = Group {
            panel: safe(panel, panels::is_valid_id(panel)),
            kind,
            resource: safe(resource, identifier(resource)),
            action: safe(name, identifier(name)),
            verdict,
            changed_fields: Vec::new(),
        };
        *self.groups.entry(group).or_default() += 1;
    }

    fn render(&self, json: bool, strict: bool) -> (String, u8) {
        use std::fmt::Write;
        let blocking: usize = self
            .groups
            .iter()
            .filter(|(g, _)| {
                !matches!(
                    g.verdict,
                    "compatible"
                        | "running"
                        | "start_expired"
                        | "needs_approval"
                        | "already_stale"
                        | "unprotected_secret_field"
                )
            })
            .map(|(_, n)| n)
            .sum();
        let status = if strict && (blocking > 0 || self.unreadable > 0 || !self.migration_required.is_empty()) {
            3
        } else {
            0
        };
        if json {
            let groups: Vec<_> = self
                .groups
                .iter()
                .map(|(group, count)| {
                    let mut value = serde_json::json!(group);
                    value["count"] = serde_json::json!(count);
                    value
                })
                .collect();
            return (serde_json::json!({
                "scope":"declarations_limits_and_grants","requires_candidate_boot":true,
                "groups":groups,"unreadable":self.unreadable,"migration_required":self.migration_required,"blocking":blocking
            }).to_string(),status);
        }
        let mut text = String::from(
            "Declarations, limits and grants only. The candidate must boot on this schema. If boot fails, migrate an isolated copy and run strict preflight there. Execution rechecks live policy, row scope and target hashes.\n",
        );
        for (group, n) in &self.groups {
            let _ = writeln!(
                text,
                "{} {} {} {} {} {:?} ({n})",
                group.panel, group.kind, group.resource, group.action, group.verdict, group.changed_fields
            );
        }
        let _ = write!(
            text,
            "blocking {blocking}, unreadable {}, migration_required {:?}",
            self.unreadable, self.migration_required
        );
        (text, status)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn diagnostic_does_not_expose_a_query_error() {
        for json in [true, false] {
            let (output, status) =
                super::render_result(Err(laravel::Error::msg("SELECT sentinel-private")), json, true);
            assert_eq!(status, 1);
            assert!(output.contains("scan_failed"));
            assert!(!output.contains("sentinel"));
        }
    }
}
