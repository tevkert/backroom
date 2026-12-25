//! A deployment reuses the same table, action names and signatures. Only the binding changes.
use crate::{
    common,
    m65_fixtures::{act, admin, approve, deliver, queued, seed},
};
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;

thread_local! { static BINDING: std::cell::Cell<&'static str> = const { std::cell::Cell::new("none") }; }

#[model(table = "m65_tickets")]
#[derive(Admin)]
pub struct Task {
    pub id: i64,
    pub status: String,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for Task {
    fn options(o: &mut Options<Self>) {
        o.slug("tickets");
        let binding = BINDING.get();
        if binding != "none" {
            let dest = if binding == "changed" { "cancelled" } else { "confirmed" };
            let from = if binding == "reverse" {
                vec!["open", "pending"]
            } else {
                vec!["pending", "pending", "open"]
            };
            o.transitions(Self::status, |t| {
                t.action(review).from(from.clone()).to(dest);
                t.action(later).from(from).to(dest);
            });
        }
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::status).read_only();
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    fn actions() -> Actions<Self> {
        actions![review, later]
    }
}

#[backroom::action(mutating, roles("admin"), approval(by("admin")))]
async fn review(_tasks: Targets<Task>) -> backroom::Result<ActionResponse> {
    panic!("a stale approval ran")
}
#[backroom::action(mutating, roles("admin"), queued)]
async fn later(_tasks: Targets<Task>) -> backroom::Result<ActionResponse> {
    panic!("a stale run started")
}

async fn deploy(url: &str, binding: &'static str) -> Application {
    BINDING.set(binding);
    let app = common::configure_on(common::panel().discover(module_path!()), url).create();
    app.boot().await.unwrap();
    app
}
async fn contract(app: &Application) -> String {
    app.scope(async || backroom::testing::contract("main", "tickets", "review").await)
        .await
        .unwrap()
        .unwrap()
}

#[laravel::test]
async fn plain_string_transition_reports_the_current_value() {
    let scratch = common::scratch();
    let app = deploy(scratch.url(), "base").await;
    app.command("migrate").await.assert_successful();
    let token = admin(&app).await;
    let id = seed(&app, "refused").await;
    app.scope(async || crate::m65_fixtures::set(id.parse().unwrap(), "on hold").await)
        .await;
    let reply = act(&app, &token, "review", &[&id]).await;
    assert_eq!(reply.status(), 403, "{}", reply.text());
    assert!(
        reply.text().contains("Not while Status is on hold."),
        "{}",
        reply.text()
    );
    scratch.drop(app).await;
}

#[laravel::test]
async fn canonical_contract_preserves_unbound_bytes_and_ignores_source_order() {
    let old = contract(&deploy("sqlite::memory:", "none").await).await;
    assert_eq!(
        old,
        r#"{"v":1,"source":"table::m65_tickets#id","operation":"action","revision":1,"target":"records","execution":"direct","side_effect":"mutating","on_refusal":"fail_all"}"#
    );
    let new = contract(&deploy("sqlite::memory:", "base").await).await;
    assert!(new.ends_with(r#""transition":{"column":"status","from":[{"value":"open"},{"value":"pending"}],"to":{"value":"confirmed"}}}"#),"{new}");
    assert_eq!(new, contract(&deploy("sqlite::memory:", "reverse").await).await);
}

#[laravel::test]
async fn adoption_removal_and_destination_change_block_both_kinds_of_work() {
    for (old, new) in [("none", "base"), ("base", "none"), ("base", "changed")] {
        let scratch = common::scratch();
        let before = deploy(scratch.url(), old).await;
        before.command("migrate").await.assert_successful();
        let token = admin(&before).await;
        let id = seed(&before, "deploy").await;
        let pending = act(&before, &token, "review", &[&id]).await.assert_status(202).json();
        let run = queued(&before, &token, "later", &[&id]).await;
        let after = deploy(scratch.url(), new).await;
        let report = after.command("backroom:preflight --strict --json").await;
        assert_eq!(report.exit_code(), 3, "{} {}", report.output(), report.error_output());
        let report: Value = serde_json::from_str(report.output()).unwrap();
        let groups = report["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 2, "{report}");
        for group in groups {
            assert_eq!(group["verdict"], "contract_changed", "{group}");
            assert_eq!(group["changed_fields"], json!(["transition"]));
        }
        let response = approve(&after, pending["approval_id"].as_str().unwrap()).await;
        assert_eq!(response.status(), 409, "{}", response.text());
        assert!(response.text().contains("contract_changed"));
        let done = deliver(&after, &run).await;
        assert_eq!(done.status, backroom::runs::RunStatus::Stale);
        assert!(done.error_json.unwrap().contains("contract_changed"));
        drop(after);
        scratch.drop(before).await;
    }
}
