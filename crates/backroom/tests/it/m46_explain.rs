//! Each explained decision names the check that decided it, with the detail the deciding code
//! recorded: a policy rule, what the `access` hook did with it, an error turned into a denial, a
//! scope that leaves a decision to each record, and the reasons actions and tools are refused.

use backroom::context::{AccessMode, Surface};
use backroom::inspect::{CheckKind, ExplainRequest, SurfaceCell, Verdict, explain_surfaces, render_surfaces};
use laravel::testing::prelude::*;

use crate::m46_fixtures::{app, runtime};
use crate::m46_support::*;

use Verdict::{Allowed, Conditional, Denied, Error};

#[laravel::test(app = app)]
async fn a_hook_that_reads_the_surface_decides_update_per_surface(app: Application) {
    let web = explain(&app, "tickets", human(&["ops"]), true, Surface::Web, None).await;
    assert_decided(&web, "update", Allowed, None);
    let api = explain(&app, "tickets", human(&["ops"]), true, Surface::Api, None).await;
    assert_decided(
        &api,
        "update",
        Denied,
        Some((
            "access_hook",
            Denied,
            "`access` returned `Deny` for `Update` (the policy decided `Allow`)",
        )),
    );
    // The policy's own check is evidence, still there.
    let update = decision(&api, "update");
    assert!(
        update
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Policy && check.detail == "`allow` for roles [ops] matches `Update`"),
        "{update:#?}"
    );
}

#[laravel::test(app = app)]
async fn a_hook_that_keeps_the_policy_leaves_the_policy_in_control(app: Application) {
    let report = explain(&app, "tickets", human(&["ops"]), true, Surface::Web, None).await;
    assert_decided(
        &report,
        "create",
        Denied,
        Some(("policy", Denied, "no rule matches `Create` for human [ops]")),
    );
    let create = decision(&report, "create");
    let hook = create
        .checks
        .iter()
        .find(|check| check.kind == CheckKind::AccessHook)
        .expect("the hook's check");
    assert_eq!(hook.detail, "`access` returned `Deny` for `Create`");
}

#[laravel::test(app = app)]
async fn a_hook_that_overrides_the_policy_takes_control_either_way(app: Application) {
    // Allows over a policy that refuses: granted, the policy's refusal is evidence.
    let hooked = explain(&app, "tickets", human(&["hooked"]), true, Surface::Web, None).await;
    assert_decided(&hooked, "get", Allowed, None);
    let get = decision(&hooked, "get");
    assert_eq!(get.checks[0].kind, CheckKind::Policy, "{get:#?}");
    assert_eq!(get.checks[0].verdict, Denied, "{get:#?}");
    assert_eq!(
        get.checks[1].detail,
        "`access` returned `Allow` for `Get` (the policy decided `Deny`)"
    );
    // Denies over a policy that allows: the hook controls.
    let vetoed = explain(&app, "tickets", human(&["vetoed"]), true, Surface::Web, None).await;
    assert_decided(
        &vetoed,
        "delete",
        Denied,
        Some((
            "access_hook",
            Denied,
            "`access` returned `Deny` for `Delete` (the policy decided `Allow`)",
        )),
    );
}

#[laravel::test(app = app)]
async fn an_error_turned_into_a_denial_keeps_the_error_in_control(app: Application) {
    let report = explain(&app, "tickets", human(&["boom"]), true, Surface::Web, None).await;
    assert_decided(
        &report,
        "update",
        Denied,
        Some(("access_hook", Error, "`access` failed: the ledger is down")),
    );
}

#[laravel::test(app = app)]
async fn a_deny_rule_refuses_what_another_rule_allows(app: Application) {
    let report = explain(&app, "tickets", human(&["banned"]), true, Surface::Web, None).await;
    assert_decided(
        &report,
        "list",
        Denied,
        Some(("policy", Denied, "`deny` for roles [banned] matches `List`")),
    );
}

#[laravel::test(app = app)]
async fn a_scoped_get_leaves_get_and_duplicate_to_each_record(app: Application) {
    let report = explain(&app, "tickets", human(&["clerk"]), true, Surface::Web, None).await;
    let scope = Some(("policy", Conditional, "`scope` for roles [clerk]: team = \"a\""));
    assert_decided(&report, "get", Conditional, scope);
    assert_decided(&report, "duplicate", Conditional, scope);
    // A collection's scope is the rows it shows: `list` is allowed, with the scope as evidence.
    assert_decided(&report, "list", Allowed, None);
    assert!(
        decision(&report, "list")
            .checks
            .iter()
            .any(|check| check.verdict == Conditional),
        "{:#?}",
        decision(&report, "list")
    );
    // `create` and `update` aren't scoped for clerks.
    assert_decided(&report, "create", Allowed, None);
    assert_decided(&report, "update", Allowed, None);
}

#[laravel::test(app = app)]
async fn an_owner_rule_needs_a_concrete_actor(app: Application) {
    let report = explain(&app, "tickets", human(&["writer"]), true, Surface::Web, None).await;
    let owner = Some((
        "policy",
        Conditional,
        "owner: author_id = user key (needs a concrete actor)",
    ));
    assert_decided(&report, "get", Conditional, owner);
    assert_decided(&report, "update", Conditional, owner);
}

#[laravel::test(app = app)]
async fn an_actions_run_names_what_it_waits_for(app: Application) {
    let ops = explain(&app, "tickets", human(&["ops"]), true, Surface::Web, None).await;
    assert_decided(&ops, "action close advertised", Allowed, None);
    assert_decided(
        &ops,
        "action close run",
        Conditional,
        Some(("can_run", Conditional, "`can_run` decides per record (reads status)")),
    );
    let admin = explain(&app, "tickets", agent(&["admin"]), true, Surface::Mcp, None).await;
    assert_decided(
        &admin,
        "action refund run",
        Conditional,
        Some((
            "approval",
            Conditional,
            "waits for approval by roles [admin] (within 3600s)",
        )),
    );
    assert_decided(&admin, "action rebuild run", Allowed, None);
    let rebuild = decision(&admin, "action rebuild run");
    assert!(
        rebuild
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Queue && check.detail == "queued (timeout 600s)"),
        "{rebuild:#?}"
    );
    assert_decided(
        &admin,
        "action reveal_key advertised",
        Denied,
        Some((
            "reveal",
            Denied,
            "`reveal_key` reveals a secret: people only, and never under approval",
        )),
    );
    assert_decided(
        &admin,
        "action escalate advertised",
        Denied,
        Some(("actor_kind", Denied, "`escalate` is for people (`human_only`)")),
    );
    // The same refusals take their tools off MCP.
    assert_decided(
        &admin,
        "tool tickets_action_reveal_key",
        Denied,
        Some((
            "reveal",
            Denied,
            "`reveal_key` reveals a secret: people only, and never under approval",
        )),
    );
    assert_decided(&admin, "tool tickets_aggregate", Allowed, None);
    assert_decided(&admin, "tool tickets_update", Allowed, None);
}

#[laravel::test(app = app)]
async fn a_standard_agent_creates_updates_and_deletes(app: Application) {
    let mut actor = agent(&["admin"]);
    actor.access_mode = AccessMode::Standard;
    let report = explain(&app, "tickets", actor, true, Surface::Mcp, None).await;
    for op in ["create", "update", "delete"] {
        assert_decided(&report, op, Allowed, None);
    }
}

#[laravel::test(app = app)]
async fn a_read_only_actor_is_refused_before_anything_else(app: Application) {
    let mut actor = human(&["admin"]);
    actor.access_mode = AccessMode::ReadOnly;
    let report = explain(&app, "tickets", actor, true, Surface::Web, None).await;
    assert_decided(
        &report,
        "delete",
        Denied,
        Some(("actor_mode", Denied, "the actor is read-only")),
    );
    assert_decided(&report, "get", Allowed, None);
}

#[laravel::test(app = app)]
async fn field_read_is_readability_not_visibility(app: Application) {
    let report = explain(&app, "tickets", human(&["ops"]), true, Surface::Web, None).await;
    assert_decided(&report, "field pin read", Denied, Some(("field", Denied, "write-only")));
    assert_decided(&report, "field pin update", Allowed, None);
    assert_decided(
        &report,
        "field note create",
        Denied,
        Some(("field", Denied, "hidden on create")),
    );
    // A field the actor neither reads nor writes isn't a subject.
    assert!(
        !has(&report, "field secret read"),
        "{}",
        backroom::inspect::render_explain(&report)
    );
    let admin = explain(&app, "tickets", human(&["admin"]), true, Surface::Web, None).await;
    assert_decided(&admin, "field secret read", Allowed, None);
}

#[laravel::test(app = app)]
async fn a_hand_written_resource_reports_its_access_and_nothing_about_it(app: Application) {
    let admin = explain(&app, "ledger", human(&["admin"]), true, Surface::Web, None).await;
    let list = decision(&admin, "list");
    assert_eq!(list.verdict, Allowed);
    assert_eq!(list.checks.len(), 1, "{list:#?}");
    assert_eq!(list.checks[0].kind, CheckKind::AccessHook);
    let viewer = explain(&app, "ledger", human(&["viewer"]), true, Surface::Web, None).await;
    let list = decision(&viewer, "list");
    assert_eq!(list.verdict, Denied);
    assert_eq!(list.checks.len(), 1, "{list:#?}");
    assert_eq!(reason(list).kind, CheckKind::AccessHook);
    assert_decided(
        &viewer,
        "create",
        Denied,
        Some(("store", Denied, "the store doesn't create records")),
    );
}

#[laravel::test(app = app)]
async fn surfaces_lists_only_the_decisions_that_differ(app: Application) {
    let (tickets, coded) = app
        .scope(async || {
            let rt = runtime().await;
            let request = ExplainRequest::hypothetical(human(&["ops"]));
            let tickets = explain_surfaces(&rt, "tickets", &request).await?;
            let coded = explain_surfaces(&rt, "coded", &ExplainRequest::hypothetical(human(&["admin"]))).await?;
            for report in [&tickets, &coded] {
                backroom_test_support::wire::assert_wire_value("SurfacesReport", &serde_json::to_value(report)?);
            }
            Ok::<_, laravel::Error>((tickets, coded))
        })
        .await
        .expect("surfaces");
    let text = render_surfaces(&coded);
    assert!(text.contains("No decision differs across surfaces."), "{text}");
    assert!(coded.rows.is_empty(), "{text}");
    let text = render_surfaces(&tickets);
    assert_eq!(tickets.rows.len(), 1, "only update differs: {text}");
    let row = &tickets.rows[0];
    assert_eq!(
        serde_json::to_value(&row.subject).expect("subject")["op"],
        "update",
        "{text}"
    );
    let verdicts: Vec<Option<Verdict>> = row
        .cells
        .iter()
        .map(|cell| match cell {
            SurfaceCell::Decided { verdict, .. } => Some(*verdict),
            _ => None,
        })
        .collect();
    assert_eq!(
        verdicts,
        [Some(Allowed), Some(Denied), Some(Denied), Some(Denied), Some(Denied)],
        "{text}"
    );
    assert!(
        text.contains(
            "api, mcp, cli, app: access_hook: `access` returned `Deny` for `Update` (the policy decided `Allow`)"
        ),
        "{text}"
    );
}

#[laravel::test(app = app)]
async fn a_subject_one_surface_lacks_is_an_absent_cell(app: Application) {
    let report = app
        .scope(async || {
            let rt = runtime().await;
            explain_surfaces(&rt, "assignments", &ExplainRequest::hypothetical(human(&["fieldwork"]))).await
        })
        .await
        .expect("surfaces");
    let text = render_surfaces(&report);
    let row = report
        .rows
        .iter()
        .find(|row| {
            serde_json::to_value(&row.subject).expect("subject")
                == serde_json::json!({ "kind": "field", "field": "team_name", "access": "read" })
        })
        .unwrap_or_else(|| panic!("no team_name row: {text}"));
    assert!(
        matches!(row.cells[0], SurfaceCell::Decided { verdict: Allowed, .. }),
        "{text}"
    );
    assert!(
        row.cells[1..].iter().all(|cell| matches!(cell, SurfaceCell::Absent)),
        "{text}"
    );
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("field team_name read"))
        .expect("row");
    assert_eq!(
        line.split_whitespace().collect::<Vec<_>>(),
        [
            "field",
            "team_name",
            "read",
            "allowed",
            "absent",
            "absent",
            "absent",
            "absent"
        ],
        "{text}"
    );
}

mod tenancy {
    use super::*;
    use crate::m46_tenant::app;

    fn member(roles: &[&str], team: Option<i64>) -> backroom::context::Actor {
        let mut actor = human(roles);
        if let Some(team) = team {
            actor.claims =
                backroom::claims::Claims::from_json(&serde_json::json!({ "team_id": team })).expect("claims");
        }
        actor
    }

    #[laravel::test(app = app)]
    async fn the_hook_runs_before_the_tenancy_applies(app: Application) {
        let report = explain(&app, "tasks", member(&["stopped"], Some(1)), true, Surface::Web, None).await;
        let get = decision(&report, "get");
        assert_eq!(get.verdict, Denied, "{get:#?}");
        assert_eq!(reason(get).kind, CheckKind::AccessHook, "{get:#?}");
        assert!(
            get.checks.iter().all(|check| check.kind != CheckKind::Tenancy),
            "the code never applied the tenancy: {get:#?}"
        );
    }

    #[laravel::test(app = app)]
    async fn a_tenant_scopes_each_record_and_not_a_standalone_action(app: Application) {
        let report = explain(&app, "tasks", member(&["member"], Some(1)), true, Surface::Web, None).await;
        assert_decided(
            &report,
            "get",
            Conditional,
            Some(("tenancy", Conditional, "tenancy: team_id = 1")),
        );
        assert_decided(&report, "list", Allowed, None);
        let run = decision(&report, "action tally run");
        assert_eq!(run.verdict, Allowed, "{run:#?}");
        assert!(
            run.checks
                .iter()
                .any(|check| check.kind == CheckKind::Tenancy
                    && check.detail == "tenancy doesn't scope a standalone action"),
            "{run:#?}"
        );
        // A copy reads its source through the same tenancy.
        assert_decided(
            &report,
            "duplicate",
            Conditional,
            Some(("tenancy", Conditional, "tenancy: team_id = 1")),
        );
        // Without a claim, nobody in particular: the tenant is a placeholder.
        let hypothetical = explain(&app, "tasks", member(&["member"], None), true, Surface::Web, None).await;
        assert_decided(
            &hypothetical,
            "get",
            Conditional,
            Some((
                "tenancy",
                Conditional,
                "tenancy: team_id = claim team_id (needs a concrete actor)",
            )),
        );
    }
}
