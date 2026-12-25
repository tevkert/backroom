//! Backroom's own records under tenancy. Bot tokens carry and keep one tenant;
//! runs, approvals, key replays and notices stay in the tenant they were made in. The fixture is
//! `m22b_reads`' (two teams, `platform` exempt).

use crate::common;
use crate::m22b_reads::{agent, app, person, project_id, seed};

use backroom::ActorKind;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::{col, values};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

async fn tenant_of(app: &Application, table: &'static str) -> Vec<Option<String>> {
    #[derive(laravel::db::FromRow)]
    struct Row {
        tenant: Option<String>,
    }
    app.scope(async move || laravel::db::table(table).select(["tenant"]).get::<Row>().await)
        .await
        .expect("query")
        .into_iter()
        .map(|row| row.tenant)
        .collect()
}

async fn binding(app: &Application, id: &'static str) -> Option<Option<String>> {
    #[derive(laravel::db::FromRow)]
    struct Row {
        tenant: Option<String>,
    }
    app.scope(async move || {
        laravel::db::table("backroom_actor_tenants")
            .select(["tenant"])
            .filter(col("actor_id").eq(id))
            .first::<Row>()
            .await
    })
    .await
    .expect("query")
    .map(|row| row.tenant)
}

fn request(id: &str, roles: &[&str], claims: Value) -> MintRequest {
    MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"))
}

#[laravel::test(app = app)]
async fn bot_tokens_carry_and_keep_one_tenant(app: Application) {
    // A trusted mint must give a non-exempt bot its tenant; an exempt one needs none.
    let refused = app
        .scope(async || tokens::mint_trusted("test", request("agent:none", &["member"], json!({}))).await)
        .await
        .expect_err("refused");
    assert!(format!("{refused:?}").contains("claims"), "{refused:?}");
    app.scope(async || tokens::mint_trusted("test", request("agent:staff", &["platform"], json!({}))).await)
        .await
        .expect("an exempt bot needs no tenant");
    assert_eq!(binding(&app, "agent:staff").await, Some(None));

    // A bound admin's mint fills its own tenant; an exempt admin must give one.
    let one = person(&app, "one@example.com", "admin,member,team:1").await;
    let mint = |raw: &str, id: &str, claims: Value| {
        app.post(format!("{API}/tokens")).token(raw).json(json!({
            "name": "bot", "actor_id": id, "actor_kind": "agent", "roles": ["member"], "claims": claims,
        }))
    };
    mint(&one, "agent:filled", json!({})).await.assert_status(201);
    assert_eq!(binding(&app, "agent:filled").await, Some(Some("i:1".to_owned())));
    let staff = person(&app, "staff@example.com", "admin,member,platform").await;
    let missing = mint(&staff, "agent:loose", json!({})).await;
    missing.assert_status(422);
    assert!(missing.text().contains("claims"), "{}", missing.text());
    mint(&staff, "agent:loose", json!({ "team_id": 2 }))
        .await
        .assert_status(201);

    // An id belongs to one tenant: a second token elsewhere is refused.
    let other = mint(&staff, "agent:filled", json!({ "team_id": 2 })).await;
    other.assert_status(422);
    assert!(other.text().contains("actor_id"), "{}", other.text());
    mint(&staff, "agent:filled", json!({ "team_id": 1 }))
        .await
        .assert_status(201);
}

#[laravel::test(app = app)]
async fn a_bots_binding_is_added_at_its_first_request_and_then_holds(app: Application) {
    seed(&app).await;
    let bot = agent(&app, "agent:old", &["member"], json!({ "team_id": 1 })).await;
    // Minted before tenancy: no binding yet. Its first request adds it.
    app.scope(async || {
        laravel::db::table("backroom_actor_tenants")
            .filter(col("actor_id").eq("agent:old"))
            .delete()
            .await
    })
    .await
    .expect("delete");
    app.get(format!("{API}/resources/projects"))
        .token(&bot)
        .await
        .assert_ok();
    assert_eq!(binding(&app, "agent:old").await, Some(Some("i:1".to_owned())));

    // A token whose tenant differs from its id's binding no longer acts.
    app.scope(async || {
        laravel::db::table("backroom_actor_tenants")
            .filter(col("actor_id").eq("agent:old"))
            .update(values! { tenant: "i:2" })
            .await
    })
    .await
    .expect("update");
    app.get(format!("{API}/resources/projects"))
        .token(&bot)
        .await
        .assert_status(401);
}

#[laravel::test(app = app)]
async fn runs_and_their_key_replays_stay_in_the_tenant(app: Application) {
    seed(&app).await;
    let user = common::user(&app, "mover@example.com", "admin,team:1").await;
    let mover = common::token(&app, &format!("user:{}", user.id), ActorKind::Human, &["admin"]).await;
    let two = person(&app, "two@example.com", "admin,team:2").await;
    let staff = person(&app, "staff@example.com", "admin,platform").await;
    let a1 = project_id(&app, "A1").await;
    let send = |raw: &str| {
        app.post(format!("{API}/resources/projects/actions/tally"))
            .token(raw)
            .json(json!({ "target_ids": [a1.to_string()], "idempotency_key": "tally-1" }))
    };
    let first = send(&mover).await;
    first.assert_status(202);
    let run_id = first.json()["run_id"].as_str().expect("a run id").to_owned();
    assert_eq!(tenant_of(&app, "backroom_runs").await, vec![Some("i:1".to_owned())]);
    assert_eq!(
        tenant_of(&app, "backroom_action_keys").await,
        vec![Some("i:1".to_owned())]
    );

    app.get(format!("{API}/runs/{run_id}")).token(&mover).await.assert_ok();
    app.get(format!("{API}/runs/{run_id}")).token(&staff).await.assert_ok();
    app.get(format!("{API}/runs/{run_id}"))
        .token(&two)
        .await
        .assert_status(404);
    let listed = app.get(format!("{API}/runs?scope=visible")).token(&two).await;
    listed.assert_ok();
    assert_eq!(listed.json()["data"], json!([]), "{}", listed.text());

    // The person moved to team 2: the key's replay is refused, never answered across tenants.
    let user_id = user.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(col("id").eq(user_id))
            .update(values! { role: "admin,team:2" })
            .await
    })
    .await
    .expect("update");
    let moved = send(&mover).await;
    moved.assert_status(409);
    assert_eq!(
        moved.json()["error"]["key"],
        "refusal.tenant_changed",
        "{}",
        moved.text()
    );
    // The tenant is compared before the request: another body under the key gets the same.
    let a2 = project_id(&app, "A2").await;
    let other = app
        .post(format!("{API}/resources/projects/actions/tally"))
        .token(&mover)
        .json(json!({ "target_ids": [a1.to_string(), a2.to_string()], "idempotency_key": "tally-1" }))
        .await;
    other.assert_status(409);
    assert_eq!(
        other.json()["error"]["key"],
        "refusal.tenant_changed",
        "{}",
        other.text()
    );
}

#[laravel::test(app = app)]
async fn approvals_and_their_notices_stay_in_the_tenant(app: Application) {
    seed(&app).await;
    let member = person(&app, "member@example.com", "member,team:1").await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let two = person(&app, "two@example.com", "admin,team:2").await;
    let a1 = project_id(&app, "A1").await;
    let asked = app
        .post(format!("{API}/resources/projects/actions/sign_off"))
        .token(&member)
        .json(json!({ "target_ids": [a1.to_string()] }))
        .await;
    asked.assert_status(202);
    let id = asked.json()["approval_id"].as_str().expect("an approval id").to_owned();
    assert_eq!(
        tenant_of(&app, "backroom_approvals").await,
        vec![Some("i:1".to_owned())]
    );

    let waiting = |raw: &str| app.get(format!("{API}/approvals/waiting")).token(raw);
    assert_eq!(waiting(&two).await.json()["count"], 0);
    assert_eq!(waiting(&one).await.json()["count"], 1);
    app.get(format!("{API}/approvals/{id}"))
        .token(&two)
        .await
        .assert_status(404);
    let approve = |raw: &str| {
        app.post(format!("{API}/approvals/{id}/approve"))
            .token(raw)
            .json(json!({ "reason": "ok" }))
    };
    approve(&two).await.assert_status(404);

    // The request's notice reaches team 1's approvers only.
    let unread = |raw: &str| app.get(format!("{API}/inbox")).token(raw);
    assert_eq!(unread(&two).await.json()["notifications_unread"], 0);
    assert_eq!(unread(&one).await.json()["notifications_unread"], 1);

    approve(&one).await.assert_ok();
}

async fn upload_brief(app: &Application, raw: &str) -> String {
    let response = crate::m17_files_fixtures::post(
        app,
        raw,
        crate::m17_files_fixtures::upload_form("briefs", "doc", "b.pdf", &crate::m17_files_fixtures::pdf()),
    )
    .await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("an upload token").to_owned()
}

#[laravel::test(app = app)]
async fn upload_receipts_stay_in_their_tenant(app: Application) {
    crate::m17_files_fixtures::fake_local(&app).await;
    let user = common::user(&app, "mover@example.com", "admin,team:1").await;
    let mover = common::token(&app, &format!("user:{}", user.id), ActorKind::Human, &["admin"]).await;
    let staff = person(&app, "staff@example.com", "admin,platform").await;
    let brief = |team: i64| {
        app.scope(async move || {
            let now = laravel::time::Timestamp::now();
            common::insert_rows(
                "m22b_briefs",
                vec![
                    laravel::db::Values::new()
                        .set("team_id", team)
                        .set("title", "Brief".to_owned())
                        .set("created_at", now)
                        .set("updated_at", now),
                ],
            )
            .await
        })
    };
    brief(1).await.expect("seeded");
    brief(2).await.expect("seeded");
    let of_team = |team: i64| {
        app.scope(async move || {
            laravel::db::table("m22b_briefs")
                .filter(col("team_id").eq(team))
                .value::<i64>("id")
                .await
        })
    };
    let one = of_team(1).await.expect("query").expect("a brief");
    let two = of_team(2).await.expect("query").expect("a brief");
    let attach = |raw: &str, id: i64, token: &str| {
        app.patch(format!("{API}/resources/briefs/records/{id}"))
            .token(raw)
            .json(json!({ "doc": { "upload": token } }))
    };

    // A receipt taken in team 1 is refused on a team 2 row once its holder moved there.
    let receipt = upload_brief(&app, &mover).await;
    assert_eq!(tenant_of(&app, "backroom_uploads").await, vec![Some("i:1".to_owned())]);
    let user_id = user.id;
    app.scope(async move || {
        laravel::db::table("users")
            .filter(col("id").eq(user_id))
            .update(values! { role: "admin,team:2" })
            .await
    })
    .await
    .expect("update");
    let moved = attach(&mover, two, &receipt).await;
    moved.assert_status(422);
    assert!(moved.text().contains("doc"), "{}", moved.text());

    // Staff's platform receipt attaches to a team's row.
    let platform = upload_brief(&app, &staff).await;
    let attached = attach(&staff, one, &platform).await;
    attached.assert_ok();
}
