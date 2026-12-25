//! Many fields, imports, delegated agents and page actions, explained: an update that only a many
//! field carries, a relation plan with no path, a relation built-in nobody may run, an import's
//! roles, an owner who is read-only, and a page action's options tool.

use backroom::context::{Actor, Surface};
use backroom::inspect::{CheckKind, Verdict};
use laravel::testing::prelude::*;

use crate::common;
use crate::m46_fixtures::app;
use crate::m46_support::*;

use Verdict::{Allowed, Conditional, Denied};

#[laravel::test(app = app)]
async fn an_update_a_many_field_alone_carries_passes_through_its_gate(app: Application) {
    let sorter = explain(&app, "shelves", human(&["sorter"]), true, Surface::Web, None).await;
    assert_decided(&sorter, "update", Allowed, None);
    let update = decision(&sorter, "update");
    assert!(
        update
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Relation && check.detail == "may set the many field `labels`"),
        "{update:#?}"
    );
    let stacker = explain(&app, "shelves", human(&["stacker"]), true, Surface::Web, None).await;
    assert_decided(
        &stacker,
        "update",
        Denied,
        Some((
            "field",
            Denied,
            "no field is writable on update and no many field may be set",
        )),
    );
}

#[laravel::test(app = app)]
async fn a_many_field_the_actor_cant_plan_has_no_path(app: Application) {
    let picker = explain(&app, "shelves", human(&["picker"]), true, Surface::Web, None).await;
    assert_decided(
        &picker,
        "relation labels set",
        Denied,
        Some((
            "relation",
            Denied,
            "the relation plan for `labels` gives the actor no path",
        )),
    );
    let sorter = explain(&app, "shelves", human(&["sorter"]), true, Surface::Web, None).await;
    assert_decided(&sorter, "relation labels set", Allowed, None);
    // The tab is a related list, not a relation subject.
    assert!(has(&sorter, "related many.bins"));
    assert!(!has(&sorter, "relation bins set"));
}

#[laravel::test(app = app)]
async fn a_relation_built_in_nobody_may_run_takes_its_tool_away(app: Application) {
    let stacker = explain(&app, "shelves", agent(&["stacker"]), true, Surface::Mcp, None).await;
    assert_decided(
        &stacker,
        "tool shelves_attach",
        Denied,
        Some(("tool", Denied, "no `attach` built-in is available to the actor")),
    );
    let sorter = explain(&app, "shelves", agent(&["sorter"]), true, Surface::Mcp, None).await;
    assert_decided(&sorter, "tool shelves_attach", Allowed, None);
}

#[laravel::test(app = app)]
async fn an_imports_roles_decide_who_imports(app: Application) {
    let sorter = explain(&app, "shelves", human(&["sorter"]), true, Surface::Web, None).await;
    assert_decided(
        &sorter,
        "action @import_check advertised",
        Denied,
        Some((
            "roles",
            Denied,
            "the import's roles [admin, stacker] don't admit the actor",
        )),
    );
    // `stacker` passes the roles, but may not create the shelves the import's only mode makes.
    let stacker = explain(&app, "shelves", human(&["stacker"]), true, Surface::Web, None).await;
    let check = decision(&stacker, "action @import_check advertised");
    assert_eq!(check.verdict, Denied, "{check:#?}");
    assert_eq!(reason(check).kind, CheckKind::Policy, "{check:#?}");
}

#[laravel::test(app = app)]
async fn a_read_only_owner_holds_its_delegated_agent_back(app: Application) {
    let held = common::user(&app, "held@example.com", "admin,readonly").await;
    let helper = Actor::agent(format!("agent:user:{}/helper", held.id))
        .roles(["admin"])
        .on_behalf_of(format!("user:{}", held.id));
    let report = explain(&app, "tickets", helper, false, Surface::Mcp, None).await;
    assert_decided(
        &report,
        "update",
        Denied,
        Some((
            "owner_ceiling",
            Denied,
            &format!("the owner `user:{}` is read-only", held.id),
        )),
    );
    assert_decided(&report, "list", Allowed, None);
}

#[laravel::test(app = app)]
async fn a_delegated_agent_does_no_more_than_its_owner(app: Application) {
    let sorts = common::user(&app, "sorts@example.com", "sorter").await;
    let helper = Actor::agent(format!("agent:user:{}/helper", sorts.id))
        .roles(["admin"])
        .on_behalf_of(format!("user:{}", sorts.id));
    let report = explain(&app, "tickets", helper, false, Surface::Mcp, None).await;
    let expected = format!("the owner `user:{}` decides `Deny` for `List`", sorts.id);
    assert_decided(&report, "list", Denied, Some(("owner_ceiling", Denied, &expected)));
}

#[laravel::test(app = app)]
async fn a_page_action_with_option_inputs_has_an_options_tool(app: Application) {
    let sorter = explain(&app, "page.shelving", agent(&["sorter"]), true, Surface::Mcp, None).await;
    assert_decided(&sorter, "action restock advertised", Allowed, None);
    let options = decision(&sorter, "tool page_shelving_action_restock_options");
    assert_eq!(options.verdict, Allowed, "{options:#?}");
    assert!(
        options
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Declaration && check.detail == "`restock` has option inputs"),
        "{options:#?}"
    );
    // A page owner has only actions and tools.
    assert!(!has(&sorter, "list"));
    let stacker = explain(&app, "page.shelving", agent(&["stacker"]), true, Surface::Mcp, None).await;
    assert_decided(
        &stacker,
        "tool page_shelving_action_restock_options",
        Denied,
        Some(("roles", Denied, "`restock`'s roles don't admit the actor")),
    );
}

/// A hypothetical editor may update only its own rack, so a rack's labels are open to it, not
/// refused; the rack's owner sets and attaches them, and another editor doesn't.
#[laravel::test(app = app)]
async fn a_hypothetical_owner_leaves_a_records_relation_writes_open(app: Application) {
    let rack = app
        .scope(async || {
            let row = laravel::db::Values::new()
                .set("title", "north".to_owned())
                .set("author_id", Some("owner".to_owned()));
            common::insert_rows("m46_shelves", vec![row]).await?;
            let keys: Vec<i64> = laravel::db::table("m46_shelves")
                .order_by("id")
                .pluck::<i64>("id")
                .await?;
            Ok::<_, laravel::Error>(keys[0].to_string())
        })
        .await
        .expect("rack");
    let open = format!("record `{rack}` depends on owner: author_id = user key (needs a concrete actor)");
    let editor = explain(&app, "racks", human(&["editor"]), true, Surface::Web, Some(&rack)).await;
    for subject in ["relation labels set", "relation labels attach"] {
        assert_decided(&editor, subject, Conditional, Some(("row_scope", Conditional, &open)));
    }
    let owner = Actor::human("user:owner").roles(["editor"]);
    let owner = explain(&app, "racks", owner, false, Surface::Web, Some(&rack)).await;
    for subject in ["relation labels set", "relation labels attach"] {
        assert_decided(&owner, subject, Allowed, None);
    }
    let other = Actor::human("user:other").roles(["editor"]);
    let other = explain(&app, "racks", other, false, Surface::Web, Some(&rack)).await;
    let refused = format!("record `{rack}` isn't in the `Update` scope (or doesn't exist)");
    for subject in ["relation labels set", "relation labels attach"] {
        assert_decided(&other, subject, Denied, Some(("row_scope", Denied, &refused)));
    }
}
