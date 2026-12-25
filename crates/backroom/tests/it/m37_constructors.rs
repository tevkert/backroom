//! The constructors apps use once the public structs can't be built as literals outside the
//! crate: each sets what it names and leaves the rest at its default.

use backroom::audit::AuditQuery;
use backroom::security::tokens::MintRequest;
use backroom::{
    AccessMode, ActionRequest, Actor, ActorKind, Claims, FormLayout, FormPanel, FormTab, ListPage, Sort,
    StoreCapabilities, Surface, TargetQuery,
};
use laravel::time::Timestamp;
use serde_json::json;

#[test]
fn store_capabilities_set_each_flag_from_none() {
    let none = StoreCapabilities::default();
    assert_eq!(
        [
            none.read_only,
            none.create,
            none.update,
            none.delete,
            none.sortable,
            none.filterable
        ],
        [false; 6]
    );
    let caps = StoreCapabilities::default()
        .read_only(true)
        .create(true)
        .update(true)
        .delete(true)
        .sortable(true)
        .filterable(true)
        .searchable(true)
        .paginate(true)
        .count(true)
        .aggregate(true)
        .list_keys(true);
    assert!(caps.read_only && caps.create && caps.update && caps.delete);
    assert!(caps.sortable && caps.filterable && caps.searchable);
    assert!(caps.paginate && caps.count && caps.aggregate && caps.list_keys);
    // Each setter touches only its own flag.
    let count = StoreCapabilities::default().count(true);
    assert!(count.count && !count.paginate && !count.read_only && !count.list_keys);
}

#[test]
fn a_list_page_keeps_its_rows_and_counts() {
    let page = ListPage::new(vec!["a", "b"], 2, 25, Some(27));
    assert_eq!(
        (page.data, page.page, page.per_page, page.total),
        (vec!["a", "b"], 2, 25, Some(27))
    );
    assert_eq!(ListPage::<()>::new(Vec::new(), 1, 10, None).total, None);
}

#[test]
fn sorts_name_their_field_and_direction() {
    let asc = Sort::asc("title");
    assert_eq!((asc.field.as_str(), asc.descending), ("title", false));
    let desc = Sort::desc("created_at");
    assert_eq!((desc.field.as_str(), desc.descending), ("created_at", true));
    assert_eq!(desc.spec(), "-created_at");
}

#[test]
fn a_mint_request_sets_what_it_names() {
    let bare = MintRequest::new("ci", ActorKind::Service);
    assert_eq!(
        (bare.name.as_str(), bare.actor_kind, bare.actor_id.as_str()),
        ("ci", ActorKind::Service, "")
    );
    assert!(bare.roles.is_empty() && !bare.read_only && bare.access_mode.is_none());
    assert!(bare.on_behalf_of.is_none() && bare.label.is_none() && bare.expires_at.is_none() && bare.claims.is_empty());

    let at = Timestamp::from_second(1_900_000_000).unwrap();
    let claims: Claims = [("team_id", 7)].into_iter().collect();
    let full = MintRequest::new("helper", ActorKind::Agent)
        .actor_id("agent:helper")
        .roles(["editor", "viewer"])
        .read_only(true)
        .access_mode(AccessMode::Standard)
        .on_behalf_of("user:42")
        .label("helper")
        .expires_at(at)
        .claims(claims.clone());
    assert_eq!(full.actor_id, "agent:helper");
    assert_eq!(full.roles, ["editor", "viewer"]);
    assert!(full.read_only);
    assert_eq!(full.access_mode, Some(AccessMode::Standard));
    assert_eq!(full.on_behalf_of.as_deref(), Some("user:42"));
    assert_eq!(full.label.as_deref(), Some("helper"));
    assert_eq!(full.expires_at, Some(at));
    assert_eq!(full.claims, claims);
}

#[test]
fn an_action_request_names_its_targets_and_options() {
    let standalone = ActionRequest::standalone();
    assert!(standalone.target_ids.is_empty() && standalone.target_query.is_none());
    assert_eq!(
        standalone.input,
        json!({}),
        "an empty input, as a request without one deserializes"
    );
    assert!(standalone.idempotency_key.is_none() && standalone.if_trashed_at.is_none());

    let targets = ActionRequest::targets(["1", "2"])
        .input(json!({ "percent": 20 }))
        .idempotency_key("k-1");
    assert_eq!(targets.target_ids, ["1", "2"]);
    assert_eq!(targets.input, json!({ "percent": 20 }));
    assert_eq!(targets.idempotency_key.as_deref(), Some("k-1"));
    assert!(targets.target_query.is_none());

    let query: TargetQuery = serde_json::from_value(json!({ "q": "mug" })).unwrap();
    let all = ActionRequest::query(query.clone());
    assert_eq!(all.target_query, Some(query));
    assert!(all.target_ids.is_empty());
    assert_eq!(all.input, json!({}));

    let restore = ActionRequest::targets(["9"]).if_trashed_at("2026-01-01T00:00:00.000000Z");
    assert_eq!(restore.if_trashed_at.as_deref(), Some("2026-01-01T00:00:00.000000Z"));
}

#[test]
fn actors_have_their_kind_and_what_they_carry() {
    for (actor, kind) in [
        (Actor::human("user:1"), ActorKind::Human),
        (Actor::agent("agent:bot"), ActorKind::Agent),
        (Actor::service("service:sync"), ActorKind::Service),
    ] {
        assert_eq!(actor.kind, kind);
        assert!(actor.roles.is_empty() && actor.token_id.is_none() && actor.on_behalf_of.is_none());
        assert_eq!(actor.access_mode, AccessMode::default());
        assert!(actor.claims.is_empty());
    }
    assert_eq!(Actor::human("user:1").id, "user:1");

    let claims: Claims = [("team_id", 7)].into_iter().collect();
    let agent = Actor::agent("agent:user:42/helper")
        .roles(["editor"])
        .token("tok_1")
        .on_behalf_of("user:42")
        .access_mode(AccessMode::ReadOnly)
        .claims(claims.clone());
    assert_eq!(agent.roles, ["editor"]);
    assert_eq!(agent.token_id.as_deref(), Some("tok_1"));
    assert_eq!(agent.on_behalf_of.as_deref(), Some("user:42"));
    assert_eq!(agent.access_mode, AccessMode::ReadOnly);
    assert_eq!(agent.claims, claims);
}

#[test]
fn an_audit_query_sets_each_filter() {
    assert_eq!(AuditQuery::default().resource, None);
    let from = Timestamp::from_second(1_800_000_000).unwrap();
    let to = Timestamp::from_second(1_900_000_000).unwrap();
    let query = AuditQuery::default()
        .resource("orders")
        .subject("7")
        .actor("agent:bot")
        .event("update")
        .actor_kind(ActorKind::Agent)
        .outcomes([backroom::audit::Outcome::Denied])
        .surfaces([Surface::Mcp])
        .trace("t-1")
        .token("tok_1")
        .impersonator("user:1")
        .impersonated(true)
        .on_behalf_of("user:42")
        .from(from)
        .to(to)
        .page(2)
        .per_page(50);
    assert_eq!(query.resource.as_deref(), Some("orders"));
    assert_eq!(query.subject.as_deref(), Some("7"));
    assert_eq!(query.actor.as_deref(), Some("agent:bot"));
    assert_eq!(query.event.as_deref(), Some("update"));
    assert_eq!(query.actor_kind, Some(ActorKind::Agent));
    assert_eq!(query.outcomes, [backroom::audit::Outcome::Denied]);
    assert_eq!(query.surfaces, [Surface::Mcp]);
    assert_eq!(query.trace.as_deref(), Some("t-1"));
    assert_eq!(query.token.as_deref(), Some("tok_1"));
    assert_eq!(query.impersonator.as_deref(), Some("user:1"));
    assert_eq!(query.impersonated, Some(true));
    assert_eq!(query.on_behalf_of.as_deref(), Some("user:42"));
    assert_eq!((query.from, query.to), (Some(from), Some(to)));
    assert_eq!((query.page, query.per_page), (Some(2), Some(50)));
}

#[test]
fn a_form_layout_holds_its_tabs_and_panels() {
    let tab = FormTab::new("details", "Details");
    assert_eq!((tab.key.as_str(), tab.label.as_str()), ("details", "Details"));

    let plain = FormPanel::new("Shipping");
    assert_eq!((plain.name.as_str(), plain.tab.as_deref()), ("Shipping", None));
    assert!(!plain.aside && !plain.collapsed && !plain.collapsible && plain.description.is_none());
    let panel = FormPanel::new("Notes")
        .tab("details")
        .columns(3)
        .aside(true)
        .collapsed(true)
        .collapsible(true)
        .description("Internal only.");
    assert_eq!(panel.tab.as_deref(), Some("details"));
    assert_eq!(panel.columns, 3);
    assert!(panel.aside && panel.collapsed && panel.collapsible);
    assert_eq!(panel.description.as_deref(), Some("Internal only."));

    let layout = FormLayout::new(vec![tab.clone()], vec![panel.clone()]);
    assert_eq!(layout.tabs, [tab]);
    assert_eq!(layout.panel("Notes"), Some(&panel));
}

#[test]
fn a_bucket_is_a_day_its_value_and_its_rows() {
    let bucket = backroom::resource::Bucket::new("2026-01-01", json!(3), 3);
    assert_eq!(
        (bucket.day.as_str(), bucket.value.clone(), bucket.count),
        ("2026-01-01", json!(3), 3)
    );
}

#[test]
fn upload_limits_hold_the_cap_and_the_timeout() {
    const LIMITS: backroom::http::UploadLimits =
        backroom::http::UploadLimits::new(1024, std::time::Duration::from_secs(90));
    assert_eq!(
        (LIMITS.bytes, LIMITS.timeout),
        (1024, std::time::Duration::from_secs(90))
    );
}

#[test]
fn a_skill_file_renders_with_its_version_stamp() {
    let file = backroom::skills::BundledSkillFile::new("x/SKILL.md", "---\nname: x\n---\nBody.\n", false, true);
    assert_eq!((file.relative_path, file.executable), ("x/SKILL.md", false));
    let rendered = backroom::skills::render(&file);
    assert!(rendered.contains("backroom-skill-version"), "{rendered}");
    assert!(rendered.ends_with("Body.\n"), "{rendered}");
}
