//! What a move can reach: only its tenant's rows, only rows the actor lists, never through a
//! read-only session, and nothing in its refusals that names another row.

use crate::common;
use crate::m44_fixtures as fx;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[model(table = "m44_team_brands")]
#[derive(Admin)]
pub struct TeamBrand {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub position: i64,
}

#[backroom::resource]
impl ModelResource for TeamBrand {
    fn options(o: &mut Options<Self>) {
        o.tenant(TeamBrand::team_id);
        o.title(TeamBrand::name);
        o.default_sort(TeamBrand::position, Direction::Asc);
        o.reorderable(TeamBrand::position);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TeamBrand::team_id);
        f.field(TeamBrand::name);
        f.field(TeamBrand::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::ALL)
    }
}

fn tenant_app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(module_path!()),
    )
    .create()
}

fn app() -> Application {
    fx::app()
}

async fn agent(app: &Application, id: &str, roles: &[&str], claims: Value, mode: AccessMode) -> String {
    let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .access_mode(mode)
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

/// Brands `(team, name, position)`; their ids.
async fn brands(app: &Application, rows: &[(i64, &str, i64)]) -> Vec<i64> {
    let rows = rows
        .iter()
        .map(|(team, name, position)| {
            Values::new()
                .set("team_id", *team)
                .set("name", *name)
                .set("position", *position)
        })
        .collect();
    fx::insert(app, "m44_team_brands", rows).await
}

/// `(name, position)` of `team`'s brands in list order.
async fn order(app: &Application, team: i64) -> Vec<(String, i64)> {
    app.scope(async move || {
        #[derive(laravel::db::FromRow)]
        struct Stored {
            name: String,
            position: i64,
        }
        let rows = laravel::db::table("m44_team_brands")
            .filter(laravel::db::col("team_id").eq(team))
            .order_by("position")
            .order_by("id")
            .get::<Stored>()
            .await?;
        Ok::<_, laravel::Error>(rows.into_iter().map(|row| (row.name, row.position)).collect())
    })
    .await
    .expect("brands")
}

async fn move_brand(app: &Application, token: &str, body: Value) -> (u16, Value) {
    fx::reorder(app, token, "team-brands", body, None).await
}

#[laravel::test(app = tenant_app)]
async fn a_move_stays_among_its_tenants_rows_for_bound_and_exempt_actors(app: Application) {
    let ids = brands(&app, &[(1, "a", 1), (1, "b", 2), (2, "x", 0), (2, "y", 3), (1, "c", 3)]).await;
    let bound = agent(
        &app,
        "agent:m44-bound",
        &["bot"],
        json!({ "team_id": 1 }),
        AccessMode::Full,
    )
    .await;
    let staff = agent(
        &app,
        "agent:m44-staff",
        &["platform", "bot"],
        json!({ "team_id": 2 }),
        AccessMode::Full,
    )
    .await;
    // Another tenant's row is no neighbour, for either.
    for token in [&bound, &staff] {
        let (status, body) = move_brand(&app, token, json!({ "id": ids[4], "after": ids[2] })).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"]["after"][0], "That row isn't in this list.");
    }
    // The bound actor can't move another tenant's row at all.
    let (status, body) = move_brand(&app, &bound, json!({ "id": ids[3], "after": null })).await;
    assert_eq!(status, 404, "{body}");
    // The exempt actor moves team 1's `c` to its top: team 2's `x` at 0 isn't counted.
    let (status, body) = move_brand(&app, &staff, json!({ "id": ids[4], "after": null })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        order(&app, 1)
            .await
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>(),
        ["c", "a", "b"]
    );
    assert_eq!(order(&app, 2).await, [("x".to_owned(), 0), ("y".to_owned(), 3)]);
    // A create appends after its own tenant's rows only.
    let response = app
        .post(format!("{}/resources/team-brands", fx::API))
        .token(&bound)
        .json(json!({ "name": "d" }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 201, "{body}");
    // Team 1's largest position is `b`'s 2, after `c` moved to the top.
    assert_eq!(body["data"]["position"], 2 + 1024, "{body}");
}

#[laravel::test(app = app)]
async fn an_agent_moves_unless_it_only_reads(app: Application) {
    let (book, ids) = fx::book(&app, "Modes", &[("a", 1024), ("b", 2048)]).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let second = ids[1];
    let refused = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let token = backroom::Token::delegated(ada.id, "reader").role("admin");
            let agent = rt.mint(token.mode(AccessMode::ReadOnly)).await?.acting;
            Ok::<_, backroom::BackroomError>(agent.reorder("chapters", second).top().send().await)
        })
        .await
        .expect("ran");
    assert!(
        refused.as_ref().is_err_and(backroom::BackroomError::is_forbidden),
        "{refused:?}"
    );
    let read_only = common::token_with(&app, "user:m44-read-only", ActorKind::Human, &["admin"], true).await;
    let (status, body) = fx::after(&app, &read_only, ids[1], None).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["a", "b"]);
    // A move destroys nothing, so one that asks before it destroys moves at once.
    let (_, standard) = common::standard_agent(&app, 7, "mover", &["admin"]).await;
    let (status, body) = fx::after(&app, &standard, ids[1], None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(fx::titles(&app, book).await, ["b", "a"]);
}

#[laravel::test(app = app)]
async fn a_hidden_higher_row_doesnt_raise_an_append(app: Application) {
    let scoped = fx::token(&app, "scoped").await;
    let (book, _) = fx::book(&app, "Peek", &[("a", 1024), ("hidden", 900_000)]).await;
    let response = app
        .post(format!("{}/resources/chapters", fx::API))
        .token(&scoped)
        .json(json!({ "book_id": book, "title": "b" }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 201, "{body}");
    assert_eq!(body["data"]["position"], 2048, "{body}");
    // An actor who creates but lists nothing gets the first step.
    let creator = fx::token(&app, "creator").await;
    let response = app
        .post(format!("{}/resources/chapters", fx::API))
        .token(&creator)
        .json(json!({ "book_id": book, "title": "c" }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 201, "{body}");
    assert_eq!(body["data"]["position"], 1024, "{body}");
}

#[laravel::test(app = app)]
async fn a_refused_move_leaves_one_denied_row_for_the_moved_record(app: Application) {
    let (_, ids) = fx::book(&app, "Denied", &[("a", 1024), ("b", 2048)]).await;
    let reader = fx::token(&app, "reader").await;
    fx::clear_audits(&app).await;
    let (status, _) = fx::after(&app, &reader, ids[1], Some(ids[0])).await;
    assert_eq!(status, 403);
    assert_eq!(
        fx::audits(&app).await,
        vec![(
            "resource.reordered".to_owned(),
            "denied".to_owned(),
            "chapters".to_owned(),
            Some(ids[1].to_string())
        )]
    );
}
