//! A tenant-bound actor's live `row_actions`: the tenant clause is in the list's scope, in `Get`'s
//! and in each action's, so the rows the list read need no second read.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[model(table = "m41_tenant_tasks")]
#[derive(Admin)]
pub struct TenantTask {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub team_id: i64,
}

#[backroom::action(mutating, roles("admin", "d3"))]
async fn nudge(_tasks: Targets<TenantTask>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::resource]
impl ModelResource for TenantTask {
    fn options(o: &mut Options<Self>) {
        o.tenant(TenantTask::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TenantTask::id);
        f.field(TenantTask::title);
        f.field(TenantTask::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["d3"], Ops::READ | Ops::ACTIONS, field(TenantTask::status).ne("done"))
    }

    fn actions() -> Actions<Self> {
        actions![nudge]
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id"))
            .discover(module_path!()),
    )
    .create()
}

#[laravel::test(app = app)]
async fn a_tenant_bound_actor_costs_no_statement(app: Application) {
    app.scope(async || {
        let rows = (0..12)
            .map(|index| {
                laravel::db::Values::new()
                    .set("title", format!("T-{index}"))
                    .set("status", ["draft", "done"][index % 2])
                    .set("team_id", i64::try_from(index % 3).unwrap())
            })
            .collect();
        common::insert_rows("m41_tenant_tasks", rows).await
    })
    .await
    .expect("seeded");
    let request = MintRequest::new("tenant token", ActorKind::Agent)
        .actor_id("agent:tenant")
        .roles(["d3"])
        .claims(backroom::claims::Claims::from_json(&json!({ "team_id": 1 })).expect("claims"));
    let raw = app
        .scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    let seen = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&seen);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            if query.sql.contains("m41_tenant_tasks") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    let mut costs = Vec::new();
    let mut body = Value::Null;
    for query in ["", "?with=row_actions"] {
        let before = seen.load(Ordering::SeqCst);
        let listed = app
            .get(format!("/api/admin/v2/resources/tenant-tasks{query}"))
            .token(&raw)
            .await;
        listed.assert_ok();
        costs.push(seen.load(Ordering::SeqCst) - before);
        body = listed.json();
    }
    assert_eq!(costs[1], costs[0], "the tenant's rows need no second read: {body}");
    let rows = body["data"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "team 1's drafts only: {body}");
    assert!(
        rows.iter()
            .all(|row| body["row_actions"][row["id"].to_string()] == json!({ "nudge": null })),
        "{body}"
    );
}
