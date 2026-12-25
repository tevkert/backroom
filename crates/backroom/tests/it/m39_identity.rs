//! Whose check a commit request names: the same person, owner and tenant that asked for it, or
//! the one answer a missing check gets.

use backroom::import::ImportModes;
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m39_fixtures::{self, admin, checked, checked_on, fake_local, id, request_commit};

/// Orders of a team.
#[model(table = "m39_orders")]
#[derive(Admin)]
pub struct TeamOrder {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub quantity: i64,
    pub region: String,
    pub team_id: i64,
}

#[backroom::resource]
impl ModelResource for TeamOrder {
    fn options(o: &mut Options<Self>) {
        o.slug("team_orders");
        o.tenant(TeamOrder::team_id);
        o.import(|i| {
            i.modes(ImportModes::CREATE).roles(["admin"]);
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Roles are the comma-separated `role` without `team:<n>`, which gives the `team_id` claim.
async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    let mut roles = Vec::new();
    let mut team = None;
    for role in user.role.split(',') {
        match role.strip_prefix("team:") {
            Some(n) => team = n.parse::<i64>().ok(),
            None => roles.push(role.to_owned()),
        }
    }
    let human = ResolvedHuman::new(roles);
    Ok(Some(match team {
        Some(team) => human.claim("team_id", team),
        None => human,
    }))
}

fn tenant_app() -> Application {
    let panel = BackroomPanel::new("main")
        .admin_roles(["admin"])
        .actor_resolver(resolve)
        .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
        .discover(module_path!());
    common::configure_with(panel).create()
}

/// A commit request's refusal of its check: `(status, the check field's messages)`.
fn refusal(reply: &laravel::testing::TestResponse) -> (u16, Value) {
    (
        reply.status().as_u16(),
        reply.json()["error"]["fields"]["check"].clone(),
    )
}

#[laravel::test(app = tenant_app)]
async fn a_check_from_another_tenant_is_no_check(app: Application) {
    let _disk = fake_local(&app).await;
    let user = common::user(&app, "mover@example.com", "admin,team:1").await;
    let mover = common::token(&app, &format!("user:{}", user.id), ActorKind::Human, &["admin"]).await;
    let file = b"number,status,quantity,region\nT-1,open,1,n\n";
    let check = checked_on(&app, &mover, "team_orders", "orders.csv", file, json!({})).await;
    assert_eq!(check["result"]["data"]["would_create"], 1, "{check}");
    let missing = refusal(&request_commit(&app, &mover, "team_orders", "no-such-check").await);
    assert_eq!(missing.0, 422, "{missing:?}");
    // The person moved to team 2: the check is team 1's.
    let user_id = user.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(col("id").eq(user_id))
            .update(values! { role: "admin,team:2" })
            .await
    })
    .await
    .expect("moved");
    let moved = refusal(&request_commit(&app, &mover, "team_orders", id(&check)).await);
    assert_eq!(moved, missing, "one answer for a missing check and another tenant's");
}

#[laravel::test(app = m39_fixtures::app)]
async fn a_check_asked_for_another_owner_is_no_check(app: Application) {
    let _disk = fake_local(&app).await;
    let admin = admin(&app).await;
    let file = b"number,status,quantity,region\nB-1,open,1,n\n";
    let check = checked(&app, &admin, "orders.csv", file, json!({ "mode": "create" })).await;
    assert_eq!(check["result"]["data"]["would_create"], 1, "{check}");
    let missing = refusal(&request_commit(&app, &admin, "orders", "no-such-check").await);
    assert_eq!(missing.0, 422, "{missing:?}");
    // The same actor, asking on behalf of someone else, as an agent acting for an owner does.
    let check_id = id(&check).to_owned();
    app.scope(async move || {
        laravel::db::table("backroom_runs")
            .filter(col("id").eq(check_id))
            .update(values! { on_behalf_of: "user:42" })
            .await
    })
    .await
    .expect("another owner");
    let other = refusal(&request_commit(&app, &admin, "orders", id(&check)).await);
    assert_eq!(other, missing, "one answer for a missing check and another owner's");
}
