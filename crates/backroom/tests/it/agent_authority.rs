//! What an agent may do is what the person it acts for may do now, less what is kept to people; a
//! bot that acts for nobody starts with nothing and holds no admin role.

use backroom::prelude::*;
use backroom::security::enforce::ListRequest;
use backroom::security::tokens::{self, MintRequest};
use backroom::{BackroomResult, Minted};
use laravel::model::{BelongsTo, BelongsToMany};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

const API: &str = "/api/admin/v2";

/// No `fn policy()`: the panel's default decides.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Plain {
    pub id: i64,
    pub number: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Plain {
    fn options(o: &mut Options<Self>) {
        o.slug("plain");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Plain::number).filterable(true).sortable(true).searchable(true);
        f.field(Plain::status)
            .filterable(true)
            .sortable(true)
            .searchable(true)
            .human_only();
        f.computed("state", (Plain::status,), |(status,): (String,)| status.to_uppercase());
        f.computed("tag", (Plain::number,), |(number,): (String,)| format!("#{number}"));
    }
}

/// The same rows, whose trash time is kept to people.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Binned {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub created_at: Option<laravel::time::Timestamp>,
    pub updated_at: Option<laravel::time::Timestamp>,
    pub deleted_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Binned {
    fn options(o: &mut Options<Self>) {
        o.slug("binned");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Binned::deleted_at).human_only();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// The same rows, whose ids are kept to people.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Unnumbered {
    pub id: i64,
    pub number: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Unnumbered {
    fn options(o: &mut Options<Self>) {
        o.slug("unnumbered");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Unnumbered::id).human_only();
        f.field(Unnumbered::status).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![close]
    }
}

fn plan_close(_: &AdminContext, _: &Row, _: &Value) -> Value {
    json!({ "status": "closed" })
}

/// Closes the orders.
#[backroom::action(
    mutating,
    roles("admin"),
    queued,
    max_targets = 1_000,
    preview(plan_close, Unnumbered::status)
)]
async fn close(orders: Targets<Unnumbered>) -> backroom::Result<ActionResponse> {
    let _ = orders;
    Ok(ActionResponse::message("Closed."))
}

/// The same rows, for people alone.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Private {
    pub id: i64,
    pub number: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Private {
    fn options(o: &mut Options<Self>) {
        o.slug("private");
    }

    fn policy() -> Policy<Self> {
        Policy::human_admins()
    }
}

/// The same rows, which agents read and never write.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Watched {
    pub id: i64,
    pub number: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Watched {
    fn options(o: &mut Options<Self>) {
        o.slug("watched");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::UPDATE)
            .deny_agents(Ops::WRITE)
    }
}

/// A policy of its own, on a panel whose default is another.
#[laravel::model::model(table = "m13_orders")]
#[derive(Admin)]
pub struct Own {
    pub id: i64,
    pub number: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Own {
    fn options(o: &mut Options<Self>) {
        o.slug("own");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[laravel::model::model(table = "m16_badges")]
#[derive(Admin)]
pub struct Badge {
    #[key]
    pub code: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Badge {}

/// A locker whose badges only people see and change.
#[laravel::model::model(table = "m16_lockers")]
#[derive(Admin)]
pub struct Locker {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "badge_locker")]
    pub badges: BelongsToMany<Badge>,
}

#[backroom::resource]
impl ModelResource for Locker {
    fn fields(f: &mut Fields<Self>) {
        f.many(Locker::badges).human_only();
    }
}

#[laravel::model::model(table = "m16_topics")]
#[derive(Admin)]
pub struct Topic {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Topic {}

/// A folder whose topics are masked in the audit log, and so kept to people.
#[laravel::model::model(table = "m16_folders")]
#[derive(Admin)]
pub struct Folder {
    pub id: i64,
    pub title: String,
    #[belongs_to_many(table = "folder_topic")]
    pub topics: BelongsToMany<Topic>,
}

#[backroom::resource]
impl ModelResource for Folder {
    fn fields(f: &mut Fields<Self>) {
        f.many(Folder::topics).redact();
    }
}

#[laravel::model::model(table = "m16_suppliers")]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Supplier {}

/// A good whose supplier only people know, by its key or by a name read through it.
#[laravel::model::model(table = "m16_goods")]
#[derive(Admin)]
pub struct Good {
    pub id: i64,
    pub name: String,
    pub supplier_id: Option<i64>,
    #[belongs_to]
    pub supplier: BelongsTo<Option<Supplier>>,
}

#[backroom::resource]
impl ModelResource for Good {
    fn fields(f: &mut Fields<Self>) {
        f.field(Good::supplier_id).human_only();
        f.via("supplier_name", Good::supplier_id, Supplier::name);
    }
}

/// Two admin roles.
fn shared() -> Application {
    common::configure_with(common::panel().admin_roles(["admin", "boss"]).discover(module_path!())).create()
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

/// `boss` is this panel's admin role, and editors read by default.
fn bossed() -> Application {
    common::configure_with(
        common::panel()
            .admin_roles(["boss"])
            .default_policy(Policy::human_admins().allow(["editor"], Ops::READ))
            .discover(module_path!()),
    )
    .create()
}

async fn mint(app: &Application, token: Token) -> BackroomResult<Minted> {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
}

async fn secret(app: &Application, token: Token) -> String {
    mint(app, token).await.expect("minted").secret.expose().to_owned()
}

async fn set_role(app: &Application, id: i64, role: &'static str) {
    app.scope(async move || {
        laravel::db::table("users")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { role: role })
            .await
    })
    .await
    .expect("role set");
}

/// One order, by its id.
async fn order(app: &Application) -> i64 {
    app.scope(async || {
        let row = laravel::model::create!(Plain {
            number: "A-1",
            status: "open",
        })
        .await?;
        Ok::<_, laravel::Error>(row.id)
    })
    .await
    .expect("order made")
}

async fn status(app: &Application, raw: &str, path: &str) -> u16 {
    app.get(format!("{API}{path}")).token(raw).await.status().as_u16()
}

async fn patch(app: &Application, raw: &str, slug: &str, id: i64, body: Value) -> u16 {
    app.patch(format!("{API}/resources/{slug}/records/{id}"))
        .token(raw)
        .json(body)
        .await
        .status()
        .as_u16()
}

/// The error `mint` names under `roles`.
fn refused_role(error: &backroom::BackroomError) -> String {
    let body = format!("{error:?}");
    assert_eq!(error.status().as_u16(), 422, "{body}");
    body
}

#[laravel::test(app = app)]
async fn an_admins_agent_does_what_they_may_with_no_opt_in(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let id = order(&app).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    assert_eq!(status(&app, &agent, "/resources/plain").await, 200);
    assert_eq!(patch(&app, &agent, "plain", id, json!({ "number": "A-2" })).await, 200);
    let created = app
        .post(format!("{API}/resources/own"))
        .token(&agent)
        .json(json!({ "number": "A-3", "status": "open" }))
        .await;
    created.assert_status(201);

    // Its owner's authority is asked for on every request.
    set_role(&app, ada.id, "viewer").await;
    assert_eq!(status(&app, &agent, "/resources/plain").await, 403);
    set_role(&app, ada.id, "admin").await;
    assert_eq!(status(&app, &agent, "/resources/plain").await, 200);
    set_role(&app, ada.id, "nobody").await;
    assert_eq!(status(&app, &agent, "/resources/plain").await, 401);
}

#[laravel::test(app = app)]
async fn a_policy_keeps_a_resource_or_its_writes_to_people(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let id = order(&app).await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    let bot = secret(&app, Token::agent("bot").role("editor")).await;

    assert_eq!(status(&app, &person, "/resources/private").await, 200);
    assert_eq!(status(&app, &agent, "/resources/private").await, 403);

    for (who, raw, wrote) in [
        ("a person", &person, 200),
        ("their agent", &agent, 403),
        ("a bot", &bot, 403),
    ] {
        assert_eq!(status(&app, raw, "/resources/watched").await, 200, "{who}");
        assert_eq!(
            patch(&app, raw, "watched", id, json!({ "number": "W-1" })).await,
            wrote,
            "{who}"
        );
    }
}

#[laravel::test(app = bossed)]
async fn a_panels_default_policy_gives_way_to_a_resources_own(app: Application) {
    let ada = common::user(&app, "ada@example.com", "boss").await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("boss")).await;
    let bot = secret(&app, Token::agent("bot").role("editor")).await;
    // The default is `human_admins()` with editors reading; `own` writes `admins()`.
    assert_eq!(status(&app, &agent, "/resources/plain").await, 403);
    assert_eq!(status(&app, &agent, "/resources/own").await, 200);
    assert_eq!(status(&app, &bot, "/resources/plain").await, 200);
    assert_eq!(status(&app, &bot, "/resources/own").await, 403);
}

#[laravel::test(app = bossed)]
async fn no_bot_is_minted_with_an_admin_role(app: Application) {
    let ada = common::user(&app, "ada@example.com", "boss").await;
    // `admin` is an ordinary role on this panel.
    mint(&app, Token::agent("bot").role("admin")).await.expect("minted");
    for token in [
        Token::agent("a").role("boss"),
        Token::service("b").roles(["editor", "boss"]),
    ] {
        let error = mint(&app, token).await.expect_err("refused");
        let body = refused_role(&error);
        assert!(body.contains("rule.bot_admin_role") && body.contains("boss"), "{body}");
    }
    mint(&app, Token::delegated(ada.id, "helper").role("boss"))
        .await
        .expect("an admin's agent");

    // An admin's own mint, over the API.
    let person = secret(&app, Token::human(ada.id).role("boss")).await;
    let reply = app
        .post(format!("{API}/tokens"))
        .token(&person)
        .json(json!({ "name": "Bot", "actor_id": "agent:c", "actor_kind": "agent", "roles": ["boss"] }))
        .await;
    reply.assert_status(422);
    let words = reply.json()["error"]["fields"]["roles"][0].clone();
    assert!(
        words
            .as_str()
            .is_some_and(|words| words.starts_with("`boss` is an admin role")),
        "{words}"
    );

    app.command("backroom:token agent:d --kind agent --role boss")
        .await
        .assert_failed()
        .assert_error_output_contains("`--role`: `boss` is an admin role");

    // A panel nobody registered keeps to the default admin role.
    let request = MintRequest::new("Lost", ActorKind::Agent)
        .actor_id("agent:lost")
        .roles(["admin"]);
    let error = app
        .scope(async move || tokens::mint_trusted_on("elsewhere", "test", request).await)
        .await
        .expect_err("refused");
    refused_role(&error);
}

#[laravel::test(app = app)]
async fn a_trusted_actor_is_no_admin_bot_either(app: Application) {
    let run = |actor: Actor| async move {
        let acting = backroom::panel().await?.acting_as(actor);
        acting.context().await?;
        acting.resource("plain").list(ListRequest::default()).await.map(|_| ())
    };
    let refused = app
        .scope(async || run(Actor::agent("agent:root").roles(["admin"])).await)
        .await
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 403, "{refused}");
    app.scope(async || run(Actor::human("user:1").roles(["admin"])).await)
        .await
        .expect("a person");
}

/// The rule comes before what the caller may grant: a role no bot can hold is named as that.
#[laravel::test(app = shared)]
async fn an_admin_role_the_caller_lacks_is_still_refused_as_one(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let reply = app
        .post(format!("{API}/tokens"))
        .token(&person)
        .json(json!({ "name": "Bot", "actor_id": "agent:c", "actor_kind": "agent", "roles": ["boss"] }))
        .await;
    reply.assert_status(422);
    assert!(reply.json()["error"]["fields"]["roles"].is_array(), "{}", reply.text());
}

/// An agent the application vouches for itself is held to its owner as a token's is.
#[laravel::test(app = app)]
async fn a_trusted_agent_has_what_its_owner_has_now(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let owner = format!("user:{}", ada.id);
    let mut claims = backroom::claims::Claims::default();
    claims.insert("team_id", 7);
    let agent = Actor::agent(format!("agent:{owner}/helper"))
        .roles(["admin", "editor"])
        .on_behalf_of(&owner)
        .claims(claims);
    let now = |agent: Actor| {
        let app = &app;
        async move {
            app.scope(async move || {
                backroom::panel()
                    .await?
                    .acting_as(agent)
                    .context()
                    .await
                    .map(|ctx| ctx.actor)
            })
            .await
            .expect("acts")
        }
    };
    let before = now(agent.clone()).await;
    assert_eq!(before.roles, ["admin"], "only what the owner holds");
    assert!(before.claims.is_empty(), "the owner's claims, not its own");
    set_role(&app, ada.id, "editor").await;
    assert_eq!(now(agent).await.roles, ["editor"]);
}

#[laravel::test(app = app)]
async fn a_stored_admin_bot_is_refused_and_listed_before_a_deploy(app: Application) {
    let bot = mint(&app, Token::service("old").role("editor")).await.expect("minted");
    let raw = bot.secret.expose().to_owned();
    assert_eq!(status(&app, &raw, "/resources/watched").await, 200);
    app.command("backroom:preflight --strict --json")
        .await
        .assert_successful();

    // As a row edited by hand, or minted before the panel named its admin roles.
    let id = bot.record.id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { roles: r#"["editor","admin"]"# })
            .await
    })
    .await
    .expect("edited");
    assert_eq!(status(&app, &raw, "/resources/watched").await, 401);
    let acting = bot.acting.clone();
    let refused = app
        .scope(async move || acting.context().await.map(|_| ()))
        .await
        .expect_err("refused");
    assert_eq!(refused.status().as_u16(), 401, "{refused}");
    app.command("backroom:preflight --strict --json")
        .await
        .assert_exit_code(3)
        .assert_output_contains("bot_admin_role")
        .assert_output_contains(&bot.record.id);

    let id = bot.record.id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_tokens")
            .filter(laravel::db::col("id").eq(id))
            .update(laravel::db::values! { revoked_at: laravel::now().timestamp() })
            .await
    })
    .await
    .expect("revoked");
    app.command("backroom:preflight --strict --json")
        .await
        .assert_successful();
}

#[laravel::test(app = app)]
async fn a_persons_token_serves_the_api_and_never_mcp(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    let listed = async |raw: &str| {
        app.post("/api/admin/mcp")
            .token(raw)
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
            .header("accept", "application/json, text/event-stream")
            .await
    };
    listed(&person).await.assert_unauthorized();
    listed(&agent).await.assert_ok();
    assert_eq!(status(&app, &person, "/audit").await, 200);
    assert_eq!(status(&app, &agent, "/audit").await, 403);
}

#[laravel::test(app = app)]
async fn a_human_only_field_is_nowhere_for_an_agent(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let id = order(&app).await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    let record = async |raw: &str| {
        app.get(format!("{API}/resources/plain/records/{id}"))
            .token(raw)
            .await
            .json()["data"]
            .clone()
    };
    let seen = record(&person).await;
    assert_eq!((&seen["status"], &seen["state"]), (&json!("open"), &json!("OPEN")));
    let seen = record(&agent).await;
    assert_eq!((&seen["number"], &seen["tag"]), (&json!("A-1"), &json!("#A-1")));
    // `state` is computed from it, so it goes too.
    assert!(seen.get("status").is_none() && seen.get("state").is_none(), "{seen}");

    for query in [
        "filter[status][eq]=open",
        "sort=status",
        "fields=status",
        "fields=state",
    ] {
        let path = format!("/resources/plain?{query}");
        assert_eq!(status(&app, &person, &path).await, 200, "{query}");
        let refused = status(&app, &agent, &path).await;
        assert!(refused == 403 || refused == 422, "{query}: {refused}");
    }
    let hits = async |raw: &str| {
        app.get(format!("{API}/resources/plain?q=open")).token(raw).await.json()["data"]
            .as_array()
            .map(Vec::len)
    };
    assert_eq!((hits(&person).await, hits(&agent).await), (Some(1), Some(0)));

    let schema = app.get(format!("{API}/schema")).token(&agent).await.json();
    let plain = schema["resources"]
        .as_array()
        .and_then(|all| all.iter().find(|res| res["slug"] == "plain"))
        .expect("the resource");
    let names: Vec<&str> = plain["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["x-admin"]["name"].as_str())
        .collect();
    assert!(names.contains(&"number"), "{names:?}");
    assert!(!names.contains(&"status") && !names.contains(&"state"), "{names:?}");

    // It answers as a field that doesn't exist.
    let unknown = app
        .patch(format!("{API}/resources/plain/records/{id}"))
        .token(&agent)
        .json(json!({ "status": "closed" }))
        .await;
    unknown.assert_status(422);
    assert_eq!(unknown.json()["error"]["fields"]["status"], json!(["Unknown field."]));
    assert_eq!(
        patch(&app, &person, "plain", id, json!({ "status": "closed" })).await,
        200
    );
}

mod leaky {
    use super::*;

    pub const MODULE: &str = module_path!();

    /// `api_key` is open to agents; `secret` isn't.
    #[laravel::model::model(table = "m13_orders")]
    #[derive(Admin)]
    pub struct Keyed {
        pub id: i64,
        pub number: String,
        pub status: String,
    }

    #[backroom::resource]
    impl ModelResource for Keyed {
        fn options(o: &mut Options<Self>) {
            o.slug("keyed");
        }

        fn fields(f: &mut Fields<Self>) {
            f.computed("api_key", (Keyed::number,), |(number,): (String,)| number);
            f.computed("secret", (Keyed::status,), |(status,): (String,)| status)
                .human_only();
        }
    }
}

fn leaky_app() -> Application {
    common::configure_with(common::panel().discover(leaky::MODULE)).create()
}

#[laravel::test(app = leaky_app)]
async fn preflight_names_open_credentials_without_blocking(app: Application) {
    let run = app.command("backroom:preflight --strict --json").await;
    run.assert_successful();
    let output = run.output();
    assert!(output.contains("unprotected_secret_field"), "{output}");
    assert!(output.contains("api_key") && !output.contains("\"secret\""), "{output}");
}

/// What a record's reply says of `name`: its value, or its relation block.
fn says(record: &Value, name: &str) -> bool {
    record["data"].get(name).is_some() || record["relations"].get(name).is_some()
}

#[laravel::test(app = app)]
async fn a_relation_kept_to_people_is_neither_read_nor_changed_by_an_agent(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    app.scope(async || {
        use laravel::db::Values;
        let row = |pairs: &[(&'static str, &str)]| {
            pairs
                .iter()
                .fold(Values::new(), |row, (name, value)| row.set(*name, (*value).to_owned()))
        };
        common::insert_rows("m16_badges", vec![row(&[("code", "b1"), ("name", "Blue")])]).await?;
        common::insert_rows("m16_lockers", vec![row(&[("title", "Top")])]).await?;
        common::insert_rows("m16_topics", vec![row(&[("name", "red")]).set("hidden", false)]).await?;
        common::insert_rows("m16_folders", vec![row(&[("title", "Live")])]).await
    })
    .await
    .expect("seeded");
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    for (slug, relation, key) in [("lockers", "badges", json!("b1")), ("folders", "topics", json!(1))] {
        let record = async |raw: &str| {
            app.get(format!("{API}/resources/{slug}/records/1"))
                .token(raw)
                .await
                .json()
        };
        let attach = async |raw: &str| {
            app.post(format!("{API}/resources/{slug}/actions/%40attach.{relation}"))
                .token(raw)
                .json(json!({ "target_ids": ["1"], "input": { "ids": [key] } }))
                .await
        };
        let seen = record(&agent).await;
        assert!(seen["data"]["title"].is_string() && !says(&seen, relation), "{seen}");
        let refused = attach(&agent).await;
        assert!(
            refused.status() == 403 || refused.status() == 404,
            "{slug}: {} {}",
            refused.status(),
            refused.text()
        );
        assert!(says(&record(&person).await, relation), "{slug}");
        attach(&person).await.assert_ok();
        assert!(!says(&record(&agent).await, relation), "{slug}");
    }
}

#[laravel::test(app = app)]
async fn a_field_read_through_a_human_only_key_is_human_only_too(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    app.scope(async || {
        use laravel::db::Values;
        let supplier = Values::new()
            .set("name", "Acme".to_owned())
            .set("region", "eu".to_owned());
        common::insert_rows("m16_suppliers", vec![supplier]).await?;
        let good = Values::new()
            .set("name", "Mug".to_owned())
            .set("code", "M-1".to_owned())
            .set("stock", 1_i64)
            .set("hidden", false)
            .set("supplier_id", 1_i64);
        common::insert_rows("m16_goods", vec![good]).await
    })
    .await
    .expect("seeded");
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    let record = async |raw: &str| {
        app.get(format!("{API}/resources/goods/records/1"))
            .token(raw)
            .await
            .json()["data"]
            .clone()
    };
    assert_eq!(record(&person).await["supplier_name"], "Acme");
    let seen = record(&agent).await;
    assert_eq!(seen["name"], "Mug", "{seen}");
    assert!(
        seen.get("supplier_name").is_none() && seen.get("supplier_id").is_none(),
        "{seen}"
    );
}

/// The mint form's roles for a bot: the person's own, less every role that makes an admin.
#[laravel::test(app = shared)]
async fn the_mint_form_offers_a_bot_no_admin_role(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin,boss,editor").await;
    let person = secret(&app, Token::human(ada.id).roles(["admin", "boss", "editor"])).await;
    let offered =
        async |raw: &str| app.get(format!("{API}/schema")).token(raw).await.json()["actor"]["bot_roles"].clone();
    assert_eq!(offered(&person).await, json!(["editor"]));
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    assert_eq!(offered(&agent).await, json!([]), "who mints nothing is offered nothing");
}

/// A plain `agent:admin` of a snapshot acts for nobody, so it can't be.
#[laravel::test(app = app)]
async fn a_snapshot_has_no_admin_bot(app: Application) {
    let refused = app
        .scope(async || {
            let rt = backroom::panel().await?;
            let actor = "agent:admin".parse().expect("a spec");
            backroom::inspect::snapshot(&rt, &[actor]).await
        })
        .await
        .expect_err("refused");
    refused_role(&refused);
}

/// Undo's marker holds the time of the deletion: an agent that may not read it isn't told it.
#[laravel::test(app = app)]
async fn a_hidden_trash_time_is_in_no_marker_an_agent_gets(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    for (raw, told) in [(&person, true), (&agent, false)] {
        let id = order(&app).await;
        let reply = app
            .delete(format!("{API}/resources/binned/records/{id}"))
            .token(raw)
            .await;
        reply.assert_status(204);
        assert_eq!(reply.header("backroom-trashed-at").is_some(), told);
    }
}

/// A dry run over a query lists its changes by record id, so an agent that may not read the ids is
/// told how many there are and no more.
#[laravel::test(app = app)]
async fn a_dry_run_over_a_query_names_no_hidden_id(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let person = secret(&app, Token::human(ada.id).role("admin")).await;
    let agent = secret(&app, Token::delegated(ada.id, "helper").role("admin")).await;
    order(&app).await;
    for (raw, told) in [(&person, true), (&agent, false)] {
        let dry = app
            .post(format!("{API}/resources/unnumbered/actions/close/dry-run"))
            .token(raw)
            .json(json!({ "target_query": { "filters": { "status": { "eq": "open" } } } }))
            .await;
        dry.assert_ok();
        let dry = dry.json();
        assert_eq!(dry["targets"]["matched"], 1, "{dry}");
        assert_eq!(dry["changes"].is_null(), !told, "{dry}");
    }
}
