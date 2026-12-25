//! `--record`: the per-record decisions, through the code a request for that record runs.

use backroom::context::{AccessMode, Actor, Surface};
use backroom::inspect::{CheckKind, Verdict};
use backroom::security::enforce;
use laravel::testing::prelude::*;

use crate::m46_fixtures::{app, can_run_calls, hook_calls, runtime, seed};
use crate::m46_support::*;

use Verdict::{Allowed, Conditional, Denied, Error};

/// The tickets: 1 open in `a` by `user:7`, 2 closed in `b`, 3 open in `open`, 4 closed in `a`.
async fn tickets(app: &Application) -> Vec<String> {
    seed(
        app,
        &[
            ("One", "open", "a", Some("user:7")),
            ("Two", "closed", "b", None),
            ("Three", "open", "open", None),
            ("Four", "closed", "a", None),
        ],
    )
    .await
}

fn person(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

#[laravel::test(app = app)]
async fn a_scoped_concrete_actor_reads_only_the_rows_in_scope(app: Application) {
    let keys = tickets(&app).await;
    let clerk = person("user:9", &["clerk"]);
    let inside = explain(&app, "tickets", clerk.clone(), false, Surface::Web, Some(&keys[0])).await;
    assert_decided(&inside, "get", Allowed, None);
    let get = decision(&inside, "get");
    assert!(
        get.checks.iter().any(|check| check.kind == CheckKind::RowScope
            && check.detail == format!("record `{}` is in the `Get` scope", keys[0])),
        "{get:#?}"
    );
    let outside = explain(&app, "tickets", clerk.clone(), false, Surface::Web, Some(&keys[1])).await;
    let text = format!("record `{}` isn't in the `Get` scope (or doesn't exist)", keys[1]);
    assert_decided(&outside, "get", Denied, Some(("row_scope", Denied, &text)));
    let absent = explain(&app, "tickets", clerk, false, Surface::Web, Some("999999")).await;
    assert_decided(
        &absent,
        "get",
        Denied,
        Some((
            "row_scope",
            Denied,
            "record `999999` isn't in the `Get` scope (or doesn't exist)",
        )),
    );
}

#[laravel::test(app = app)]
async fn update_and_delete_explain_the_write_that_sends_a_version(app: Application) {
    let keys = tickets(&app).await;
    let clerk = person("user:9", &["clerk"]);
    // Clerks update and delete every ticket but read only team `a`'s.
    let outside = explain(&app, "tickets", clerk.clone(), false, Surface::Web, Some(&keys[1])).await;
    for (subject, op) in [("update", "Update"), ("delete", "Delete")] {
        let text = format!(
            "record `{}` isn't in the `{op}` and `Get` scopes (or doesn't exist): a write with a version answers 404",
            keys[1]
        );
        assert_decided(&outside, subject, Denied, Some(("row_scope", Denied, &text)));
    }
    let inside = explain(&app, "tickets", clerk.clone(), false, Surface::Web, Some(&keys[0])).await;
    assert_decided(&inside, "update", Allowed, None);
    assert_decided(&inside, "delete", Allowed, None);
    // The real writes agree: with the version a client sends, 404 outside `Get`'s scope; without
    // one, a delete still reaches the row it can't read (the write path's own choice).
    let (outside_update, outside_delete, unversioned, inside_delete) = {
        let (keys, clerk) = (keys.clone(), clerk.clone());
        app.scope(async move || {
            let rt = runtime().await;
            let ctx = rt.context(clerk, Surface::Web, "test");
            let (row, version) = backroom::testing::explain::stored_row(&rt, &ctx, "tickets", &keys[1])
                .await?
                .expect("stored");
            let mut body = backroom::resource::Row::new();
            body.insert("title".into(), row["title"].clone());
            let update = enforce::update_dry_run(&rt, &ctx, "tickets", &keys[1], body, Some(&version)).await;
            let delete = enforce::delete_dry_run(&rt, &ctx, "tickets", &keys[1], Some(&version)).await;
            let unversioned = enforce::delete_dry_run(&rt, &ctx, "tickets", &keys[1], None).await;
            let (_, version) = backroom::testing::explain::stored_row(&rt, &ctx, "tickets", &keys[0])
                .await?
                .expect("stored");
            let inside = enforce::delete_dry_run(&rt, &ctx, "tickets", &keys[0], Some(&version)).await;
            Ok::<_, laravel::Error>((update, delete, unversioned, inside))
        })
        .await
        .expect("dry runs")
    };
    assert!(
        matches!(outside_update, Err(backroom::BackroomError::NotFound)),
        "{outside_update:?}"
    );
    assert!(
        matches!(outside_delete, Err(backroom::BackroomError::NotFound)),
        "{outside_delete:?}"
    );
    assert!(unversioned.is_ok(), "{unversioned:?}");
    assert!(inside_delete.is_ok(), "{inside_delete:?}");
    // An actor with no `Get` at all.
    let blind = explain(
        &app,
        "tickets",
        person("user:8", &["blind"]),
        false,
        Surface::Web,
        Some(&keys[0]),
    )
    .await;
    assert_decided(
        &blind,
        "update",
        Denied,
        Some((
            "row_scope",
            Denied,
            "the actor has no `Get`: a write with a version answers 404",
        )),
    );
}

#[laravel::test(app = app)]
async fn a_hypothetical_owner_leaves_the_record_open_and_never_runs_can_run_on_it(app: Application) {
    let keys = tickets(&app).await;
    let before = can_run_calls();
    // Ticket 1 is `user:7`'s in team `a`: only the owner rule could reach it.
    let report = explain(&app, "memos", human(&["writer"]), true, Surface::Web, Some(&keys[0])).await;
    let text = format!(
        "record `{}` depends on owner: author_id = user key (needs a concrete actor)",
        keys[0]
    );
    assert_decided(&report, "get", Conditional, Some(("row_scope", Conditional, &text)));
    assert_decided(
        &report,
        "action file run",
        Conditional,
        Some(("row_scope", Conditional, &text)),
    );
    assert_eq!(
        can_run_calls(),
        before,
        "`can_run` never runs on a row the real path didn't load"
    );
    // Ticket 3 is in the `open` team, which the static rule reaches: the record part resolves,
    // and what `can_run` says is evidence only.
    let open = explain(&app, "memos", human(&["writer"]), true, Surface::Web, Some(&keys[2])).await;
    assert_decided(&open, "get", Allowed, None);
    assert_decided(
        &open,
        "action file run",
        Conditional,
        Some((
            "can_run",
            Conditional,
            "`can_run` said allowed for a hypothetical actor: use `--user` or `--token` for a definitive answer",
        )),
    );
    assert!(can_run_calls() > before);
    // A clerk has only the static scope: a row outside it is refused.
    let clerk = explain(&app, "memos", human(&["clerk"]), true, Surface::Web, Some(&keys[1])).await;
    assert_decided(
        &clerk,
        "get",
        Denied,
        Some((
            "row_scope",
            Denied,
            &format!("record `{}` isn't in the `Get` scope (or doesn't exist)", keys[1]),
        )),
    );
}

#[laravel::test(app = app)]
async fn a_concrete_actors_run_is_what_the_run_decides(app: Application) {
    let keys = tickets(&app).await;
    let clerk = person("user:9", &["clerk"]);
    let open = explain(&app, "tickets", clerk.clone(), false, Surface::Web, Some(&keys[0])).await;
    assert_decided(&open, "action close run", Allowed, None);
    assert_decided(
        &open,
        "action refund run",
        Conditional,
        Some((
            "approval",
            Conditional,
            "waits for approval by roles [admin] (within 3600s)",
        )),
    );
    let closed = explain(&app, "tickets", clerk, false, Surface::Web, Some(&keys[3])).await;
    let text = format!("`can_run` refused record `{}`: Already closed.", keys[3]);
    assert_decided(&closed, "action close run", Denied, Some(("can_run", Denied, &text)));
}

#[laravel::test(app = app)]
async fn a_lifecycle_run_reads_the_trash(app: Application) {
    let keys = tickets(&app).await;
    let trashed = keys[3].clone();
    app.scope(async move || {
        laravel::db::table("m46_tickets")
            .filter(laravel::db::col("id").eq(trashed.parse::<i64>().expect("key")))
            .update(
                laravel::db::Values::new().set(
                    "deleted_at",
                    "2026-01-01T00:00:00Z"
                        .parse::<laravel::time::Timestamp>()
                        .expect("timestamp"),
                ),
            )
            .await
    })
    .await
    .expect("trashed");
    let admin = person("user:1", &["admin"]);
    let in_trash = explain(&app, "tickets", admin.clone(), false, Surface::Web, Some(&keys[3])).await;
    assert_decided(&in_trash, "restore", Allowed, None);
    assert_decided(&in_trash, "action @restore run", Allowed, None);
    let live = explain(&app, "tickets", admin.clone(), false, Surface::Web, Some(&keys[0])).await;
    let restore = decision(&live, "restore");
    assert_eq!(restore.verdict, Denied, "{restore:#?}");
    assert_eq!(reason(restore).kind, CheckKind::RowScope, "{restore:#?}");
    // The built-in's run is the run code's answer on this row, not whether the action is offered.
    let run = decision(&live, "action @restore run");
    assert_eq!(run.verdict, Denied, "{run:#?}");
    assert_eq!(reason(run).kind, CheckKind::RowScope, "{run:#?}");
    // A standalone action runs on no records: the record changes nothing.
    let rebuild = decision(&live, "action rebuild run");
    assert_eq!(rebuild.verdict, Allowed, "{rebuild:#?}");
    assert!(
        rebuild
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Declaration && check.detail == "the action runs on no records"),
        "{rebuild:#?}"
    );
}

/// A hook that fails fails for anyone: the update stays refused by the error (as without a
/// record), not reworded as a hypothetical answer.
#[laravel::test(app = app)]
async fn a_failing_hook_stays_an_error_for_a_hypothetical_actor(app: Application) {
    let keys = tickets(&app).await;
    let report = explain(&app, "tickets", human(&["boom"]), true, Surface::Web, Some(&keys[0])).await;
    assert_decided(
        &report,
        "update",
        Denied,
        Some(("access_hook", Verdict::Error, "`access` failed: the ledger is down")),
    );
}

/// A policy's refusal that the hook kept is the hook's answer too: another actor's hook may not
/// keep it.
#[laravel::test(app = app)]
async fn a_refusal_the_hook_kept_is_open_for_a_hypothetical_actor(app: Application) {
    let keys = tickets(&app).await;
    let report = explain(&app, "tickets", human(&["nobody"]), true, Surface::Web, Some(&keys[0])).await;
    assert_decided(
        &report,
        "get",
        Conditional,
        Some((
            "access_hook",
            Conditional,
            "`access` returned `Deny` for `Get` for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer",
        )),
    );
}

/// A record update asks the hook about `Update`, then about reaching the row with `Get`: the
/// answer that decided is the `Get` one, and a `Get` that failed stays the error.
#[laravel::test(app = app)]
async fn the_hook_call_that_decided_names_a_hypothetical_record_decision(app: Application) {
    let keys = tickets(&app).await;
    let getless = explain(&app, "tickets", human(&["getless"]), true, Surface::Web, Some(&keys[0])).await;
    assert_decided(
        &getless,
        "update",
        Conditional,
        Some((
            "access_hook",
            Conditional,
            "`access` returned `Deny` for `Get` for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer",
        )),
    );
    let getboom = explain(&app, "tickets", human(&["getboom"]), true, Surface::Web, Some(&keys[0])).await;
    assert_decided(
        &getboom,
        "update",
        Error,
        Some(("access_hook", Verdict::Error, "`access` failed: the archive is down")),
    );
    assert_decided(
        &getboom,
        "get",
        Error,
        Some(("access_hook", Verdict::Error, "`access` failed: the archive is down")),
    );
}

#[laravel::test(app = app)]
async fn a_hypothetical_actors_hook_answer_on_a_record_is_evidence(app: Application) {
    let keys = tickets(&app).await;
    let before = hook_calls();
    // The hook allows `Get` over a policy that refuses, and vetoes `Delete` over one that allows.
    let hooked = explain(
        &app,
        "tickets",
        human(&["hooked", "counted"]),
        true,
        Surface::Web,
        Some(&keys[0]),
    )
    .await;
    assert_decided(
        &hooked,
        "get",
        Conditional,
        Some((
            "access_hook",
            Conditional,
            "`access` returned `Allow` for `Get` for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer",
        )),
    );
    let vetoed = explain(
        &app,
        "tickets",
        human(&["vetoed", "counted"]),
        true,
        Surface::Web,
        Some(&keys[0]),
    )
    .await;
    assert_decided(
        &vetoed,
        "delete",
        Conditional,
        Some((
            "access_hook",
            Conditional,
            "`access` returned `Deny` for `Delete` for a hypothetical actor: the hook may depend on who the actor is; use `--user` or `--token` for a definitive answer",
        )),
    );
    // Every hook call the explanations made is one of their checks: nothing replayed it.
    let recorded: usize = [&hooked, &vetoed]
        .iter()
        .flat_map(|report| &report.decisions)
        .flat_map(|decision| &decision.checks)
        .filter(|check| check.kind == CheckKind::AccessHook && !check.detail.contains("for a hypothetical actor"))
        .count();
    assert_eq!(hook_calls() - before, recorded, "every hook call is a recorded check");
    // Refused before the hook ran: stays refused.
    let mut read_only = human(&["vetoed"]);
    read_only.access_mode = AccessMode::ReadOnly;
    let report = explain(&app, "tickets", read_only, true, Surface::Web, Some(&keys[0])).await;
    let update = decision(&report, "update");
    assert_eq!(update.verdict, Denied, "{update:#?}");
    assert_ne!(reason(update).kind, CheckKind::AccessHook, "{update:#?}");
    // Without a record, the hook's answer is the verdict as everywhere else.
    let plain = explain(&app, "tickets", human(&["hooked"]), true, Surface::Web, None).await;
    assert_decided(&plain, "get", Allowed, None);
}

/// A store that fails to read the record is the check that decided: the read, and the writes that
/// read the record they send a version for. A failure that comes back as a refusal or a missing
/// row is a refusal, as it is for the request; either way it is the same for any actor.
#[laravel::test(app = app)]
async fn a_store_that_fails_to_read_the_record_is_the_reason(app: Application) {
    for (key, verdict, said) in [
        ("7", Error, "store offline"),
        ("refused", Denied, "store offline"),
        ("gone", Denied, "Not found."),
    ] {
        let detail = format!("the store failed to read record `{key}`: {said}");
        for hypothetical in [true, false] {
            let report = explain(
                &app,
                "offline",
                human(&["anyone"]),
                hypothetical,
                Surface::Web,
                Some(key),
            )
            .await;
            for subject in ["get", "update", "delete"] {
                assert_decided(&report, subject, verdict, Some(("store", Verdict::Error, &detail)));
            }
        }
    }
}
