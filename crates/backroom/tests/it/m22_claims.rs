//! Claims. A person's come from the live actor resolver on every request and resumption;
//! an agent's or a service's are fixed on its token. Limits hold at mint, on the resolver and on a
//! stored token; an admin grants only claims they hold; a human token takes none.

use crate::common;

use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use backroom::{ClaimValue, Claims};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// A user's roles are their comma-separated `role`, and their claims are `email`, plus
/// `team_id: 7` for the role `team7`, plus 16 more for `huge` (over the limit of 16).
async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    let mut roles: Vec<String> = user.role.split(',').map(str::to_owned).collect();
    let team = roles.iter().any(|role| role == "team7");
    let huge = roles.iter().any(|role| role == "huge");
    roles.retain(|role| role != "team7" && role != "huge");
    let mut human = ResolvedHuman::new(roles).claim("email", user.email.as_str());
    if team {
        human = human.claim("team_id", 7);
    }
    if huge {
        human = human.claims((0..16).map(|n| (format!("c{n}"), n)));
    }
    Ok(Some(human))
}

fn app() -> Application {
    common::configure_with(common::panel().actor_resolver(resolve).resource(Stamps::resource())).create()
}

/// Writes the requester's `email` claim into the article's notes, after a `peer` approves.
struct Stamp;

impl Action for Stamp {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "stamp"
    }
    fn label(&self) -> &'static str {
        "Stamp"
    }
    fn description(&self) -> &'static str {
        "Writes the requester's email claim."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: vec!["peer".to_owned()],
            ttl_seconds: 3600,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            let email = ctx.actor.claim_as::<String>("email").unwrap_or_default();
            for id in ids {
                let id: i64 = id.parse().map_err(|_| BackroomError::NotFound)?;
                laravel::db::table("articles")
                    .filter(laravel::db::col("id").eq(id))
                    .update(laravel::db::values! { internal_notes: email.clone() })
                    .await
                    .map_err(BackroomError::from_laravel)?;
            }
            Ok(ActionResponse::message("Stamped."))
        })
    }
}

struct Stamps {
    store: ModelStore<common::Article>,
}

impl Stamps {
    fn resource() -> Self {
        Self {
            store: ModelStore::read_only(common::article_fields()),
        }
    }
}

impl Resource for Stamps {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "stamps"
    }
    fn label(&self) -> &'static str {
        "Stamp"
    }
    fn plural_label(&self) -> &'static str {
        "Stamps"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![erase_action(Stamp)]
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

async fn set_email(app: &Application, id: i64, email: &str) {
    let email = email.to_owned();
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { email: email })
            .await
    })
    .await
    .expect("email set");
}

async fn human_token(app: &Application, id: i64, roles: &[&str]) -> String {
    common::token(app, &format!("user:{id}"), ActorKind::Human, roles).await
}

fn claims(value: Value) -> Claims {
    Claims::from_json(&value).expect("claims")
}

fn request(actor_id: &str, kind: ActorKind, claims: Claims) -> MintRequest {
    MintRequest::new("t", kind).actor_id(actor_id).claims(claims)
}

#[laravel::test(app = app)]
async fn a_persons_claims_are_live_on_requests_tokens_and_resumptions(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let bob = common::user(&app, "bob@example.com", "admin,peer").await;
    let article = common::article(&app, "Draft", "draft").await;
    let (person, token) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let person = panel.user(ada.id).await?;
            let token = panel.mint(Token::human(ada.id).role("admin")).await?.acting;
            Ok::<_, BackroomError>((person, token))
        })
        .await
        .expect("acting");
    let email = |claims: &Claims| claims.get("email").cloned();
    assert_eq!(email(&person.actor().claims), Some(ClaimValue::from("ada@example.com")));
    assert_eq!(email(&token.actor().claims), Some(ClaimValue::from("ada@example.com")));

    // A request left by Ada runs, when Bob approves, with her claims at that moment.
    let requester = human_token(&app, ada.id, &["admin"]).await;
    let approver = human_token(&app, bob.id, &["peer"]).await;
    let receipt = app
        .post(format!("{API}/resources/stamps/actions/stamp"))
        .token(&requester)
        .json(json!({ "target_ids": [article.id.to_string()], "input": {} }))
        .await;
    assert_eq!(receipt.status(), 202, "{}", receipt.text());
    let id = receipt.json()["approval_id"].as_str().expect("approval").to_owned();

    set_email(&app, ada.id, "ada@new.example").await;
    let live = app
        .scope(async move || {
            let a = person.context().await?.actor.claims;
            let b = token.context().await?.actor.claims;
            Ok::<_, BackroomError>((a, b))
        })
        .await
        .expect("context");
    assert_eq!(email(&live.0), Some(ClaimValue::from("ada@new.example")), "a person");
    assert_eq!(
        email(&live.1),
        Some(ClaimValue::from("ada@new.example")),
        "a human token"
    );

    let approved = app
        .post(format!("{API}/approvals/{id}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let notes: Option<String> = app
        .scope(async move || {
            laravel::db::table("articles")
                .filter(laravel::db::col("id").eq(article.id))
                .value("internal_notes")
                .await
        })
        .await
        .expect("read")
        .flatten();
    assert_eq!(notes.as_deref(), Some("ada@new.example"));
}

#[laravel::test(app = app)]
async fn a_resolver_over_the_limits_is_refused(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = human_token(&app, ada.id, &["admin"]).await;
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(200);
    // 17 claims: refused as a resolver refusal, never acting with none.
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(ada.id))
            .update(laravel::db::values! { role: "admin,huge" })
            .await
    })
    .await
    .expect("role set");
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(401);
    let refused = app
        .scope(async move || backroom::panel().await?.user(ada.id).await.map(|_| ()))
        .await;
    assert!(matches!(refused, Err(BackroomError::Unauthenticated)), "{refused:?}");
}

#[laravel::test(app = app)]
async fn agent_token_claims_round_trip_and_trusted_mints_take_any(app: Application) {
    let minted = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            panel
                .mint(
                    Token::agent("crawler")
                        .role("viewer")
                        .claim("team_id", 7)
                        .claim("regions", vec!["eu", "us"]),
                )
                .await
        })
        .await
        .expect("minted");
    let expected = claims(json!({ "team_id": 7, "regions": ["eu", "us"] }));
    assert_eq!(minted.record.claims.as_ref(), Some(&expected));
    let stored = minted.record.id.clone();
    let live = app
        .scope(async move || minted.acting.context().await.map(|ctx| ctx.actor.claims))
        .await
        .expect("context");
    assert_eq!(live, expected, "the token acts with its stored claims");
    app.assert_database_has(
        "backroom_tokens",
        json!({ "id": stored, "claims_json": r#"{"regions":["eu","us"],"team_id":7}"# }),
    )
    .await;

    // A token without claims stores SQL NULL.
    let plain = common::token(&app, "agent:plain", ActorKind::Agent, &[]).await;
    assert!(!plain.is_empty());
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE actor_id = 'agent:plain' AND claims_json IS NULL"
        )
        .await,
        1
    );

    // Trusted mints still check the limits, and a human token takes none.
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let over: Claims = (0..17).map(|n| (format!("c{n}"), n)).collect();
    let refusals = [
        request("agent:over", ActorKind::Agent, over),
        request(
            &format!("user:{}", ada.id),
            ActorKind::Human,
            claims(json!({ "team_id": 7 })),
        ),
    ];
    for refused in refusals {
        let actor_id = refused.actor_id.clone();
        let error = app
            .scope(async move || tokens::mint_trusted("test", refused).await)
            .await
            .expect_err("refused");
        assert_eq!(error.status().as_u16(), 422, "{actor_id}: {error}");
        assert!(format!("{error:?}").contains("claims"), "{actor_id}: {error:?}");
    }
}

#[laravel::test(app = app)]
async fn an_admin_grants_only_the_claims_they_hold(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,team7").await;
    let raw = human_token(&app, ada.id, &["admin"]).await;
    let mint = |claims: Value, kind: &str, actor_id: String| json!({ "actor_id": actor_id, "actor_kind": kind, "name": "t", "roles": [], "claims": claims });
    let granted = app
        .post(format!("{API}/tokens"))
        .token(&raw)
        .json(mint(json!({ "team_id": 7 }), "agent", "agent:helper".into()))
        .await;
    assert_eq!(granted.status(), 201, "{}", granted.text());
    assert_eq!(granted.json()["data"]["token"]["claims"], json!({ "team_id": 7 }));

    let refused = [
        mint(json!({ "team_id": 8 }), "agent", "agent:x".into()),
        mint(json!({ "region": "eu" }), "agent", "agent:x".into()),
        mint(json!({ "team_id": 7.5 }), "agent", "agent:x".into()),
        mint(json!({ "team_id": null }), "agent", "agent:x".into()),
        mint(json!(["team_id"]), "agent", "agent:x".into()),
        mint(Value::Null, "agent", "agent:x".into()),
        mint(json!({ "team_id": 7 }), "human", format!("user:{}", ada.id)),
    ];
    for body in refused {
        let reply = app.post(format!("{API}/tokens")).token(&raw).json(body.clone()).await;
        assert_eq!(reply.status(), 422, "{body}: {}", reply.text());
        assert!(
            reply.json()["error"]["fields"]["claims"].is_array(),
            "{body}: {}",
            reply.text()
        );
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_tokens WHERE actor_id = 'agent:x'").await,
        0
    );

    // The list shows them.
    let list = app.get(format!("{API}/tokens")).token(&raw).await;
    assert_eq!(list.status(), 200, "{}", list.text());
    let helper = list.json()["data"]
        .as_array()
        .expect("tokens")
        .iter()
        .find(|token| token["actor_id"] == "agent:helper")
        .cloned()
        .expect("helper");
    assert_eq!(helper["claims"], json!({ "team_id": 7 }));
    assert_eq!(helper["claims_invalid"], false);
}

#[laravel::test(app = app)]
async fn a_corrupt_stored_claim_set_refuses_its_token(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let admin = human_token(&app, ada.id, &["admin"]).await;
    let raw = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
    app.get(format!("{API}/resources/articles"))
        .token(&raw)
        .await
        .assert_status(200);
    for corrupt in [r#"{"team_id":7.5}"#, "not json", r#"{"BAD":1}"#] {
        let corrupt = corrupt.to_owned();
        app.scope(async move || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq(common::admin_agent_id("agent:bot", &["admin"])))
                .update(laravel::db::values! { claims_json: corrupt })
                .await
        })
        .await
        .expect("corrupted");
        app.get(format!("{API}/resources/articles"))
            .token(&raw)
            .await
            .assert_status(401);
        // Listing still works, and says why.
        let list = app.get(format!("{API}/tokens")).token(&admin).await;
        assert_eq!(list.status(), 200, "{}", list.text());
        let bot = list.json()["data"]
            .as_array()
            .expect("tokens")
            .iter()
            .find(|token| token["actor_id"] == common::admin_agent_id("agent:bot", &["admin"]).as_str())
            .cloned()
            .expect("bot");
        assert_eq!(bot["claims"], Value::Null);
        assert_eq!(bot["claims_invalid"], true);
    }
}

#[laravel::test(app = app)]
async fn the_console_takes_claims_and_inspect_shows_them(app: Application) {
    app.command(r#"backroom:token agent:bot --role moderator --claim team_id=7 --claim code="0042" --claim 'regions=["eu"]' --claim email=a@b.c"#)
        .await
        .assert_successful();
    app.assert_database_has(
        "backroom_tokens",
        json!({
            "actor_id": "agent:bot",
            "claims_json": r#"{"code":"0042","email":"a@b.c","regions":["eu"],"team_id":7}"#,
        }),
    )
    .await;
    for bad in [
        "--claim team_id=7.5",
        "--claim a=1 --claim a=2",
        "--claim 'mixed=[1,\"a\"]'",
        "--claim nothing",
        "--claim x=null",
    ] {
        app.command(&format!("backroom:token agent:other {bad}"))
            .await
            .assert_failed();
    }
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_tokens WHERE actor_id = 'agent:other'"
        )
        .await,
        0
    );

    let id: String = app
        .scope(async || {
            laravel::db::table("backroom_tokens")
                .filter(laravel::db::col("actor_id").eq("agent:bot"))
                .value("id")
                .await
        })
        .await
        .expect("query")
        .expect("token");
    let inspected = app
        .command(&format!("backroom:inspect articles --token {id} --json"))
        .await;
    inspected.assert_successful();
    let report: Value = serde_json::from_str(inspected.output()).expect("json");
    assert_eq!(
        report["actor"]["claims"],
        json!({ "code": "0042", "email": "a@b.c", "regions": ["eu"], "team_id": 7 })
    );
    app.command(&format!("backroom:inspect articles --token {id}"))
        .await
        .assert_successful()
        .assert_output_contains("team_id");
}
