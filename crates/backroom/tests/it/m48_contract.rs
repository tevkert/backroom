//! The frozen execution contract: its fields and spellings, where it is stored, what never goes
//! in it, and the column that holds it.

use std::sync::Arc;

use backroom::action::ErasedAction;
use backroom::prelude::*;
use futures::future::BoxFuture;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m48_fixtures::*;

/// The parcels on a named connection: the source names it.
pub mod remote {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_parcels", connection = "reporting")]
    #[derive(Admin)]
    pub struct RemoteParcel {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for RemoteParcel {
        fn options(o: &mut Options<Self>) {
            o.slug("m48_remote");
        }

        fn actions() -> Actions<Self> {
            actions![crate::m48_fixtures::Tally]
        }
    }
}

/// A resource whose store doesn't name its table.
struct Probe;

impl Resource for Probe {
    type Store = common::HealthStore;

    fn slug(&self) -> &'static str {
        "m48_probe"
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::String),
            FieldDef::new("status", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &common::HealthStore
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![backroom::action::erase(Tally)]
    }
}

fn app() -> Application {
    let mut panel = common::panel()
        .discover(format!("{}::parcels", crate::m48_fixtures::MODULE))
        .discover(format!("{}::tags", crate::m48_fixtures::MODULE))
        .discover(format!("{}::remote", module_path!()))
        .resource(Probe);
    panel = panel.page(Page::new("m48", "Tally").standalone_action(Tally));
    common::configure_with(panel).create()
}

/// The contract work on `slug`'s `action` would store now, without its versions flag.
async fn contract(app: &Application, slug: &'static str, action: &'static str) -> String {
    app.scope(async move || backroom::testing::contract("main", slug, action).await)
        .await
        .expect("read")
        .unwrap_or_else(|| panic!("{slug} has {action}"))
}

/// `current` as a request stores it, with `versions`.
fn requested(current: &str, versions: &str) -> String {
    format!(
        "{},\"versions\":\"{versions}\"}}",
        current.strip_suffix('}').expect("an object")
    )
}

const PARCELS: &str = r#""v":1,"source":"table::m48_parcels#id""#;

/// Every kind of work, its pinned contract (the list, the spellings, the key order).
#[laravel::test(app = app)]
async fn every_kind_of_work_has_its_pinned_contract(app: Application) {
    let pinned = [
        (
            SLUG,
            "ship",
            format!(
                r#"{{{PARCELS},"operation":"action","revision":1,"target":"records","execution":"direct","side_effect":"mutating","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "sweep",
            format!(
                r#"{{{PARCELS},"operation":"action","revision":1,"target":"records","execution":"queued","side_effect":"mutating","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "tally",
            format!(
                r#"{{{PARCELS},"operation":"action","revision":1,"target":"standalone","execution":"direct","side_effect":"read_only","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "@restore",
            format!(
                r#"{{{PARCELS},"operation":"restore","revision":1,"target":"records","execution":"direct","side_effect":"mutating","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "@force_delete",
            format!(
                r#"{{{PARCELS},"operation":"force_delete","revision":1,"target":"records","execution":"direct","side_effect":"destructive","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "@delete",
            format!(
                r#"{{{PARCELS},"operation":"delete.trash","revision":1,"target":"records","execution":"direct","side_effect":"mutating","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "@attach.tags",
            format!(
                r#"{{{PARCELS},"operation":"attach","revision":1,"target":"single","execution":"direct","side_effect":"mutating","on_refusal":"fail_all","relation":"table::m48_tags#id via table::m48_parcel_tag(parcel_id,tag_id)"}}"#
            ),
        ),
        (
            SLUG,
            "@detach.tags",
            format!(
                r#"{{{PARCELS},"operation":"detach","revision":1,"target":"single","execution":"direct","side_effect":"mutating","on_refusal":"fail_all","relation":"table::m48_tags#id via table::m48_parcel_tag(parcel_id,tag_id)"}}"#
            ),
        ),
        (
            SLUG,
            "@import_check",
            format!(
                r#"{{{PARCELS},"operation":"import.check","revision":1,"target":"standalone","execution":"queued","side_effect":"read_only","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            SLUG,
            "@import",
            format!(
                r#"{{{PARCELS},"operation":"import.commit","revision":1,"target":"standalone","execution":"queued","side_effect":"mutating","on_refusal":"fail_all"}}"#
            ),
        ),
        (
            "page.m48",
            "tally",
            r#"{"v":1,"source":"store#id","operation":"action","revision":1,"target":"standalone","execution":"direct","side_effect":"read_only","on_refusal":"fail_all"}"#.to_owned(),
        ),
        (
            "m48_probe",
            "tally",
            r#"{"v":1,"source":"store#id","operation":"action","revision":1,"target":"standalone","execution":"direct","side_effect":"read_only","on_refusal":"fail_all"}"#.to_owned(),
        ),
        (
            "m48_remote",
            "tally",
            r#"{"v":1,"source":"table:reporting:m48_parcels#id","operation":"action","revision":1,"target":"standalone","execution":"direct","side_effect":"read_only","on_refusal":"fail_all"}"#.to_owned(),
        ),
    ];
    for (slug, action, expected) in pinned {
        assert_eq!(contract(&app, slug, action).await, expected, "{slug} {action}");
    }
}

/// What a deploy changes, the contract changes: skip-and-report, a hard delete, a remapped pivot,
/// another source key and another related key.
#[laravel::test]
async fn a_deploy_changes_the_contract_it_changes() {
    let mut deploys = Deploys::new().await;
    let after = deploys.deploy(Source::Parcels, Variant::SkipAndReport).await;
    let ship = after
        .scope(async || backroom::testing::contract("main", SLUG, "ship").await)
        .await
        .expect("read")
        .expect("ship");
    assert_eq!(
        ship,
        format!(
            r#"{{{PARCELS},"operation":"action","revision":1,"target":"records","execution":"direct","side_effect":"mutating","on_refusal":"skip_and_report"}}"#
        )
    );
    let after = deploys.deploy(Source::NoTrash, Variant::Base).await;
    let delete = after
        .scope(async || backroom::testing::contract("main", SLUG, "@delete").await)
        .await
        .expect("read")
        .expect("@delete");
    assert_eq!(
        delete,
        format!(
            r#"{{{PARCELS},"operation":"delete.hard","revision":1,"target":"records","execution":"direct","side_effect":"destructive","on_refusal":"fail_all"}}"#
        )
    );
    let after = deploys.deploy(Source::Remapped, Variant::Base).await;
    let attach = after
        .scope(async || backroom::testing::contract("main", SLUG, "@attach.tags").await)
        .await
        .expect("read")
        .expect("@attach.tags");
    assert!(
        attach.ends_with(r#""relation":"table::m48_tags#id via table::m48_parcel_tag(p_ref,t_ref)"}"#),
        "{attach}"
    );
    let after = deploys.deploy(Source::ByRef, Variant::Base).await;
    let ship = after
        .scope(async || backroom::testing::contract("main", SLUG, "ship").await)
        .await
        .expect("read")
        .expect("ship");
    assert!(
        ship.starts_with(r#"{"v":1,"source":"table::m48_parcels#ref_id","#),
        "{ship}"
    );
    let after = deploys.deploy(Source::TagsByRef, Variant::Base).await;
    let attach = after
        .scope(async || backroom::testing::contract("main", SLUG, "@attach.tags").await)
        .await
        .expect("read")
        .expect("@attach.tags");
    assert!(
        attach.ends_with(r#""relation":"table::m48_tags#ref_id via table::m48_parcel_tag(parcel_id,tag_id)"}"#),
        "{attach}"
    );
    deploys.drop().await;
}

async fn version_of(app: &Application, token: &str, id: i64) -> String {
    let shown = app
        .get(format!("{API}/resources/{SLUG}/records/{id}"))
        .token(token)
        .await;
    shown.assert_ok();
    shown.json()["version"].as_str().expect("a version").to_owned()
}

/// Every request stores the contract current when it was made; a run born from an
/// approval stores its approval's, byte for byte. The versions flag: `all`, `some`,
/// `none`, `query`, and `none` for a standalone action.
#[laravel::test]
async fn every_request_stores_the_contract_current_then() {
    let deploys = Deploys::new().await;
    let app = &deploys.before;
    let ids = seed(app, 3).await;
    let worker = worker(app).await;
    let admin = admin(app).await;
    let ship = contract_of(app, "ship").await;
    let sweep = contract_of(app, "sweep").await;
    let pack = contract_of(app, "pack").await;

    // Versions for every target, one, and none.
    let versions: Vec<String> = {
        let mut versions = Vec::new();
        for id in &ids {
            versions.push(version_of(app, &worker, *id).await);
        }
        versions
    };
    let keys: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let all: serde_json::Map<String, Value> = keys.iter().cloned().zip(versions.iter().map(|v| json!(v))).collect();
    let one: serde_json::Map<String, Value> = [(keys[1].clone(), json!(versions[1]))].into_iter().collect();
    let flagged = [(json!(all), "all"), (json!(one), "some"), (json!({}), "none")];
    for (expected, flag) in flagged {
        let reply = act(
            app,
            &worker,
            "ship",
            json!({ "target_ids": keys, "expected_versions": expected, "input": { "note": flag } }),
        )
        .await;
        assert_eq!(reply.status(), 202, "{}", reply.json());
        let approval = stored_approval(app, reply.json()["approval_id"].as_str().expect("pending")).await;
        assert_eq!(approval.contract_json, Some(requested(&ship, flag)), "{flag}");
    }

    // A query request.
    let reply = act(
        app,
        &worker,
        "sweep",
        json!({ "target_query": { "filters": { "status": { "eq": "new" } } }, "input": {} }),
    )
    .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let swept = reply.json()["approval_id"].as_str().expect("pending").to_owned();
    assert_eq!(
        stored_approval(app, &swept).await.contract_json,
        Some(requested(&sweep, "query"))
    );
    // Its run copies it, byte for byte.
    let run = approved_run(app, &admin, &swept).await;
    assert_eq!(
        stored_run(app, &run).await.contract_json,
        stored_approval(app, &swept).await.contract_json
    );

    // A run queued directly, and a standalone action's (no targets: `none`).
    let packed = queued(app, &worker, "pack", &ids).await;
    assert_eq!(
        stored_run(app, &packed).await.contract_json,
        Some(requested(&pack, "none"))
    );

    // A relation request.
    let reply = act(
        app,
        &worker,
        "@attach.tags",
        json!({ "target_ids": [keys[0]], "input": { "ids": [1] } }),
    )
    .await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let linked = stored_approval(app, reply.json()["approval_id"].as_str().expect("pending")).await;
    assert_eq!(
        linked.contract_json,
        Some(requested(&contract_of(app, "@attach.tags").await, "none"))
    );

    // An import check and its commit, waiting for approval and then run.
    let check = crate::m39_fixtures::checked_on(
        app,
        &worker,
        SLUG,
        "parcels.csv",
        b"name,status\nN-1,new\nN-2,new\n",
        json!({ "mode": "create" }),
    )
    .await;
    let check_id = check["id"].as_str().expect("a check");
    assert_eq!(check["result"]["data"]["would_write"], 2, "{check}");
    assert_eq!(
        stored_run(app, check_id).await.contract_json,
        Some(requested(&contract_of(app, "@import_check").await, "none"))
    );
    let reply = crate::m39_fixtures::request_commit(app, &worker, SLUG, check_id).await;
    assert_eq!(reply.status(), 202, "{}", reply.json());
    let commit = reply.json()["approval_id"].as_str().expect("pending").to_owned();
    assert_eq!(
        stored_approval(app, &commit).await.contract_json,
        Some(requested(&contract_of(app, "@import").await, "none"))
    );
    let run = approved_run(app, &admin, &commit).await;
    assert_eq!(
        stored_run(app, &run).await.contract_json,
        stored_approval(app, &commit).await.contract_json
    );
    deploys.drop().await;
}

async fn contract_of(app: &Application, action: &'static str) -> String {
    contract(app, SLUG, action).await
}

/// Presentation is never in the contract: a deploy that changed everything `ship`
/// shows (label, description, icon, confirm text, placement, primary, roles, its form's layout)
/// still runs the approval.
#[laravel::test]
async fn presentation_is_never_in_the_contract() {
    let mut deploys = Deploys::new().await;
    let ids = seed(&deploys.before, 1).await;
    let worker = worker(&deploys.before).await;
    let approval = pending(&deploys.before, &worker, "ship", &ids, json!({})).await;
    let after = deploys.deploy(Source::Parcels, Variant::Presentation).await;
    let admin = admin(after).await;
    approve(after, &admin, &approval).await.assert_ok();
    assert_eq!(
        stored_approval(after, &approval).await.status,
        backroom::ApprovalStatus::Executed
    );
    assert_eq!(touched(after).await.0, [1]);
    deploys.drop().await;
}
