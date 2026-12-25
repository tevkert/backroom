//! The agent API: the public kernel API (`backroom::panel()`, `Acting`, live identity), the
//! testing clock, the human-only audit gate on every surface, `whoami`, and `/schema` limits.

use crate::common;

use crate::common::{token, user};
use backroom::audit::Outcome;
use backroom::prelude::*;
use backroom::testing::{travel, travel_to};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::Value;

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::human_admins().allow(["clerk", "editor"], Ops::READ | Ops::UPDATE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![ship, peek]
    }
}

/// Ships orders, once an admin approves.
#[backroom::action(mutating, roles("admin", "clerk"), approval(by("admin")))]
async fn ship(orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Shipped {}.", orders.len())))
}

/// Looks at orders.
#[backroom::action(read_only, roles("admin", "clerk"))]
async fn peek(_orders: Targets<Order>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Looked."))
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn audit_rows(app: &Application, query: &str) -> Vec<Value> {
    let admin = token(app, "user:root", ActorKind::Human, &["admin"]).await;
    let response = app.get(format!("{API}/audit?{query}")).token(&admin).await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

#[laravel::test(app = app)]
async fn acting_writes_like_the_api_with_live_identity(app: Application) {
    let ada = user(&app, "ada@example.com", "admin").await;
    let (ada_id, order_id) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let ada = panel.user(ada.id).await?;
            let written = ada
                .create::<Order>()
                .set(Order::number, "A-1")
                .set(Order::status, "pending")
                .send()
                .await?;
            let order = Order::query().first().await?.expect("created");
            let bot = panel
                .mint(Token::agent("clerk").role("clerk").name("Clerk"))
                .await?
                .acting
                .via(Surface::Mcp);
            bot.update(&order).set(Order::status, "packed").send().await?;
            let looked = bot.run(peek, &order, NoInput {}).await?.completed()?;
            assert_eq!(looked.message.as_deref(), Some("Looked."));
            let receipt = bot.run(ship, &order, NoInput {}).await?.pending()?;
            assert!(
                bot.run(peek, &order, NoInput {}).await?.pending().is_err(),
                "a run isn't pending"
            );
            ada.approve(&receipt, Some("Ship it.")).await?;
            ada.delete(&order).send().await?;
            ada.restore(&order).await?.completed()?;
            Ok::<_, BackroomError>((ada.actor().id.clone(), written.data["id"].clone()))
        })
        .await
        .expect("kernel calls");
    let created = audit_rows(&app, "event=resource.created").await;
    assert_eq!(created[0]["surface"], "app");
    assert_eq!(created[0]["actor_id"], ada_id);
    let updated = audit_rows(&app, "event=resource.updated").await;
    assert_eq!(updated[0]["surface"], "mcp");
    assert_eq!(updated[0]["actor_id"], "agent:clerk");
    assert_eq!(audit_rows(&app, "event=approval.executed").await.len(), 1);
    assert_eq!(audit_rows(&app, "event=resource.restored").await.len(), 1);
    let minted = audit_rows(&app, "event=token.minted").await;
    assert_eq!(minted[0]["actor_id"], "system");
    assert_eq!(minted[0]["surface"], "app");
    assert!(order_id.is_number());
}

#[laravel::test(app = app)]
async fn revoked_expired_and_token_less_bots_are_refused(app: Application) {
    common::article(&app, "Draft", "draft").await;
    app.scope(async || {
        let panel = backroom::panel().await?;
        let ada = panel.user(user_id_of("root@example.com").await?).await;
        assert!(ada.is_err(), "no such user");
        let minted = panel.mint(Token::agent("clerk").role("clerk")).await?;
        let bot = minted.acting.clone();
        laravel::model::create!(Order {
            number: "B-1",
            status: "pending",
        })
        .await?;
        let order = Order::query().first().await?.expect("seeded");
        bot.update(&order).set(Order::status, "x").send().await?;
        // The token is read again, and an actor held below it stays there.
        let actor = bot.context().await?.actor;
        let same = panel.acting_as(actor.clone());
        same.update(&order).set(Order::status, "x2").send().await?;
        let held = panel.acting_as(actor.access_mode(backroom::AccessMode::ReadOnly));
        let error = held.update(&order).set(Order::status, "y").send().await.unwrap_err();
        assert_eq!(error.status(), 403);
        panel.revoke(&minted.record.id).await?;
        let error = bot.update(&order).set(Order::status, "y").send().await.unwrap_err();
        assert_eq!(error.status(), 401);
        let error = bot.run(ship, &order, NoInput {}).await.unwrap_err();
        assert_eq!(error.status(), 401);

        let short = panel
            .mint(Token::agent("short").role("clerk").expires_in(1.hour()))
            .await?
            .acting;
        short.update(&order).set(Order::status, "z").send().await?;
        let later = travel(2.hours(), short.update(&order).set(Order::status, "w").send()).await;
        assert_eq!(later.unwrap_err().status(), 401, "expired under the moved clock");

        let token_less = panel.acting_as(Actor::agent("agent:loose").roles(["clerk"]));
        let error = token_less.run(ship, &order, NoInput {}).await.unwrap_err();
        assert_eq!(error.status(), 403);
        assert!(error.to_string().contains("live token"), "{error}");
        assert_eq!(backroom::Approval::query().count().await?, 0, "nothing was stored");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("kernel calls");
}

async fn user_id_of(email: &str) -> backroom::Result<i64> {
    Ok(common::User::query()
        .filter(common::User::email.eq(email))
        .first()
        .await?
        .map_or(0, |user| user.id))
}

#[laravel::test(app = app)]
async fn session_identity_is_re_resolved_and_mints_stay_within_roles(app: Application) {
    let editor = user(&app, "ed@example.com", "editor").await;
    let editor_id = editor.id;
    let ada_id = user(&app, "ada@example.com", "admin").await.id;
    app.scope(async move || {
        let panel = backroom::panel().await?;
        let ed = panel.user(editor_id).await?;
        laravel::model::create!(Order {
            number: "C-1",
            status: "pending",
        })
        .await?;
        let order = Order::query().first().await?.expect("seeded");
        ed.update(&order).set(Order::status, "x").send().await?;
        common::User::query()
            .filter(common::User::id.eq(editor_id))
            .update()
            .role("nobody")
            .await?;
        let error = ed.update(&order).set(Order::status, "y").send().await.unwrap_err();
        assert_eq!(error.status(), 401, "the resolver refuses the user now");

        let ada = panel.acting_as(Actor::human(format!("user:{ada_id}")).roles(["admin"]));
        let error = ada.mint(Token::agent("x").role("superuser")).await.unwrap_err();
        assert_eq!(error.status(), 403);
        ada.mint(Token::delegated(ada_id, "x").role("admin")).await?;
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("kernel calls");
}

#[laravel::test(app = app)]
async fn the_testing_clock_backdates_backrooms_rows_and_nests(app: Application) {
    app.scope(async || {
        let panel = backroom::panel().await?;
        let ada = panel.acting_as(Actor::human("user:ada").roles(["admin"]));
        laravel::model::create!(Order {
            number: "D-1",
            status: "pending",
        })
        .await?;
        let order = Order::query().first().await?.expect("seeded");
        let week_ago = laravel::now().checked_sub(7.days())?;
        travel_to(week_ago.clone(), async {
            ada.update(&order).set(Order::status, "old").send().await?;
            travel(1.day(), ada.update(&order).set(Order::status, "newer").send()).await?;
            Ok::<_, BackroomError>(())
        })
        .await?;
        let rows = backroom::audit::AuditLog::query()
            .filter(backroom::audit::AuditLog::event.eq("resource.updated"))
            .order_by(backroom::audit::AuditLog::created_at)
            .get()
            .await?;
        let now = laravel::now().timestamp();
        let age = |row: &backroom::audit::AuditLog| now.duration_since(row.created_at).as_hours();
        assert!((167..=169).contains(&age(&rows[0])), "{}", age(&rows[0]));
        assert!((143..=145).contains(&age(&rows[1])), "nested: {}", age(&rows[1]));
        let refusals = ada
            .audit()
            .outcome(Outcome::Ok)
            .event("resource.updated")
            .since(3.days())
            .get()
            .await?;
        assert_eq!(refusals.data.len(), 0, "both rows are older than three days");
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("kernel calls");
}

#[laravel::test(app = app)]
async fn the_audit_log_is_for_human_admins_on_every_surface(app: Application) {
    let human = token(&app, "user:root", ActorKind::Human, &["admin"]).await;
    let human_agent = common::agent_of(&app, &human).await;
    app.get(format!("{API}/audit")).token(&human).await.assert_ok();
    let agent = token(&app, "agent:boss", ActorKind::Agent, &["admin"]).await;
    let service = token(&app, "service:feed", ActorKind::Service, &["clerk"]).await;
    let names = |tools: Vec<Value>| {
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or("").to_owned())
            .collect::<Vec<_>>()
    };
    // Nor do the agents of one, whatever they may do in their name.
    for raw in [&human_agent, &agent, &service] {
        app.get(format!("{API}/audit")).token(raw).await.assert_status(403);
        assert!(!names(common::mcp_tools(&app, raw).await).contains(&"audit_list".to_owned()));
        let direct = common::mcp_call(&app, raw, "audit_list", json!({})).await;
        assert_eq!(direct["error"]["code"], "not_found", "{direct}");
    }
    let own = |arguments: Value| common::person_call(&app, "user:root", &["admin"], "audit_list", arguments);
    assert!(names(common::person_tools(&app, "user:root", &["admin"]).await).contains(&"audit_list".to_owned()));
    let listed = own(json!({ "outcome": ["ok"] })).await.expect("the log");
    assert!(listed["data"].is_array(), "{listed}");
    assert_eq!(own(json!({ "nope": 1 })).await.unwrap_err().status(), 422);
    app.scope(async || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::service("feed").role("clerk")).await?.acting;
        assert_eq!(bot.audit().get().await.unwrap_err().status(), 403);
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("kernel calls");
}

#[laravel::test(app = app)]
async fn whoami_and_schema_tell_agents_their_token_and_limits(app: Application) {
    let raw = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let minted = panel
                .mint(
                    Token::agent("moderator")
                        .role("clerk")
                        .name("Moderator")
                        .expires_in(90.days()),
                )
                .await?;
            Ok::<_, BackroomError>(minted.secret.expose().to_owned())
        })
        .await
        .expect("minted");
    let who = common::mcp_call(&app, &raw, "whoami", json!({})).await;
    assert_eq!(who["actor"]["id"], "agent:moderator");
    assert_eq!(who["token"]["name"], "Moderator");
    assert!(who["token"]["expires_at"].is_string());
    assert_eq!(who["limits"]["max_targets"], 100);
    assert_eq!(who["limits"]["per_resource"], json!(["totals.cap", "export_limit"]));
    let tools = common::mcp_tools(&app, &raw).await;
    let whoami = tools.iter().find(|tool| tool["name"] == "whoami").unwrap();
    assert_eq!(whoami["title"], "Who am I");
    let get = tools.iter().find(|tool| tool["name"] == "orders_get").unwrap();
    assert_eq!(get["title"], "Get order");
    assert_eq!(
        get["outputSchema"]["required"],
        json!(["data", "labels", "version", "actions"])
    );
    let manifest = app.get(format!("{API}/schema")).token(&raw).await;
    assert_eq!(manifest.json()["actor"]["token"]["name"], "Moderator");
    assert_eq!(manifest.json()["panel"]["limits"]["max_per_page"], 100);
}

#[laravel::test(app = app)]
async fn inspect_takes_a_hypothetical_actor_a_token_or_a_user(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let report = app
        .command("backroom:inspect orders --kind agent --role clerk --json")
        .await;
    report.assert_successful();
    let json: Value = serde_json::from_str(report.output()).expect("json");
    assert_eq!(json["operations"]["restore"], "deny");
    assert_eq!(json["soft_deletes"], "deleted_at");
    assert!(
        json["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action["name"] == "@restore")
    );
    app.command("backroom:inspect orders --as agent:clerk")
        .await
        .assert_exit_code(2)
        .assert_error_output_contains("--as is gone");

    let (live, gone) = app
        .scope(async || {
            let panel = backroom::panel().await?;
            let live = panel.mint(Token::agent("live").role("clerk")).await?.record.id;
            let gone = panel.mint(Token::agent("gone").role("clerk")).await?.record.id;
            panel.revoke(&gone).await?;
            Ok::<_, BackroomError>((live, gone))
        })
        .await
        .expect("minted");
    app.command(&format!("backroom:inspect orders --token {live}"))
        .await
        .assert_successful();
    app.command(&format!("backroom:inspect orders --token {gone}"))
        .await
        .assert_exit_code(3)
        .assert_output_contains("revoked");
    let ada = user(&app, "ada@example.com", "admin").await;
    let by_user = app
        .command(&format!("backroom:inspect orders --user {} --json", ada.id))
        .await;
    by_user.assert_successful();
    let json: Value = serde_json::from_str(by_user.output()).expect("json");
    assert_eq!(json["operations"]["restore"], "allow");
}
