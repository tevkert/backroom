//! Notifications: `Notice::send()`, role and user recipients matched at read
//! time for people only, one row per notice, the exact unread count, read state and "read all",
//! links checked per recipient, the run notice of the terminal transition, `/inbox`, and agents'
//! opt-in `notify` (MCP, `POST /notifications`, `Acting::notify`) with its rate and its audit.

use crate::common;

use backroom::Notice;
use backroom::prelude::*;
use backroom::runs::{self, RunStatus};
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::MakesConsoleRequests;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m15_memos")]
#[derive(Admin)]
pub struct Memo {
    pub id: i64,
    pub title: String,
    pub team: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Memo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Memo::id);
        f.field(Memo::title);
        f.field(Memo::team).filterable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(
                ["ops", "moderator"],
                Ops::READ | Ops::ACTIONS,
                field(Memo::team).eq("ops"),
            )
            .scope(["viewer"], Ops::GET, field(Memo::team).eq("ops"))
    }

    fn actions() -> Actions<Self> {
        actions![recount]
    }
}

/// Counts the memos in the background.
#[backroom::action(read_only, roles("admin", "ops", "moderator"), queued)]
async fn recount(memos: Targets<Memo>, progress: Progress) -> backroom::Result<ActionResponse> {
    progress.advance(memos.len());
    Ok(ActionResponse::message(format!("Counted {}.", memos.len())))
}

fn opted_in(per_hour: u32) -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .agent_notifications(move |n| n.from(["moderator"]).to(["admin", "ops"]).per_hour(per_hour))
}

fn app() -> Application {
    common::configure_with(opted_in(3)).create()
}

async fn memo(app: &Application, title: &str, team: &str) -> Memo {
    let (title, team) = (title.to_owned(), team.to_owned());
    app.scope(async move || {
        create!(Memo {
            title: title.as_str(),
            team: team.as_str(),
        })
        .await
    })
    .await
    .expect("memo created")
}

/// Sends `notice` as the app; returns its id.
async fn send(app: &Application, notice: Notice) -> String {
    app.scope(async move || notice.send().await).await.expect("notice sent")
}

async fn page(app: &Application, raw: &str, query: &str) -> Value {
    let response = app.get(format!("{API}/notifications{query}")).token(raw).await;
    response.assert_ok();
    response.json()
}

async fn inbox(app: &Application, raw: &str) -> Value {
    let response = app.get(format!("{API}/inbox")).token(raw).await;
    response.assert_ok();
    response.json()
}

fn titles(page: &Value) -> Vec<String> {
    page["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| notice["title"].as_str().unwrap().to_owned())
        .collect()
}

fn find<'a>(page: &'a Value, title: &str) -> &'a Value {
    page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|notice| notice["title"] == title)
        .unwrap_or_else(|| panic!("{title} in {page}"))
}

async fn rows(app: &Application, sql: &str) -> i64 {
    common::count_sql(app, sql.to_owned()).await
}

/// The denied `notification.sent` audit rows (of `actor`, if given) whose `after` holds `code`:
/// read in Rust, since a JSON column takes no `LIKE` on PostgreSQL.
async fn denied_sends(app: &Application, actor: Option<&str>, code: &str) -> usize {
    let actor = actor.map(str::to_owned);
    let afters = app
        .scope(async move || {
            let mut query = laravel::db::table("backroom_audit_logs")
                .filter(col("event").eq("notification.sent"))
                .filter(col("outcome").eq("denied"));
            if let Some(actor) = actor {
                query = query.filter(col("actor_id").eq(actor));
            }
            query.pluck::<Option<serde_json::Value>>("after").await
        })
        .await
        .expect("audit rows");
    afters
        .iter()
        .filter(|after| after.as_ref().is_some_and(|after| after.to_string().contains(code)))
        .count()
}

// --- Recipients, one row per notice, and the unread count ------------------------------------

#[laravel::test(app = app)]
async fn a_role_notice_reaches_people_with_the_role_and_never_agents(app: Application) {
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let bot = common::token(&app, "agent:ops-bot", ActorKind::Agent, &["ops"]).await;
    let outsider = common::token(&app, "user:7", ActorKind::Human, &["viewer"]).await;
    send(
        &app,
        Notice::new("Import finished")
            .body("1,204 rows imported, 3 skipped.")
            .tone(Tone::Positive)
            .to_roles(["ops"]),
    )
    .await;

    let shown = page(&app, &person, "").await;
    assert_eq!(titles(&shown), ["Import finished"]);
    let notice = &shown["data"][0];
    assert_eq!(notice["body"], "1,204 rows imported, 3 skipped.");
    assert_eq!(notice["tone"], "positive");
    assert_eq!(notice["read"], false);
    assert_eq!(notice["sender"], Value::Null, "the app sent it");
    assert_eq!(notice["link"], Value::Null);
    assert_eq!(notice["run_id"], Value::Null);
    assert_eq!(shown["has_more"], false);
    assert!(shown["actors"].is_object());
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 1);

    assert!(
        titles(&page(&app, &outsider, "").await).is_empty(),
        "no role, no notice"
    );

    let refused = app.get(format!("{API}/notifications")).token(&bot).await;
    refused.assert_status(403);
    assert_eq!(refused.json()["error"]["message"], "Only people receive notifications.");
    assert_eq!(
        inbox(&app, &bot).await["notifications_unread"],
        Value::Null,
        "agents have no inbox"
    );
    let id = notice["id"].as_str().unwrap();
    app.post(format!("{API}/notifications/{id}/read"))
        .token(&bot)
        .await
        .assert_status(403);
    app.post(format!("{API}/notifications/read-all"))
        .token(&bot)
        .await
        .assert_status(403);
}

#[laravel::test(app = app)]
async fn a_notice_for_a_user_and_two_roles_is_listed_and_counted_once(app: Application) {
    let person = common::token(&app, "user:3", ActorKind::Human, &["ops", "admin"]).await;
    send(&app, Notice::new("Everyone look").to_roles(["ops", "admin"]).to_user(3)).await;
    let shown = page(&app, &person, "").await;
    assert_eq!(titles(&shown), ["Everyone look"]);
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 1);
    let marked = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    marked.assert_ok();
    assert_eq!(marked.json()["data"], json!({ "marked": 1, "run_ids": [] }));
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 0);
}

#[laravel::test(app = app)]
async fn the_unread_count_is_exact_up_to_99_after_reads(app: Application) {
    let person = common::token(&app, "user:4", ActorKind::Human, &["ops"]).await;
    app.scope(async || {
        for index in 0..101 {
            Notice::new(format!("Notice {index}")).to_roles(["ops"]).send().await?;
        }
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert_eq!(
        inbox(&app, &person).await["notifications_unread"],
        100,
        "capped at 100 (\"99+\")"
    );
    let newest = page(&app, &person, "?limit=2").await;
    for notice in newest["data"].as_array().unwrap() {
        let id = notice["id"].as_str().unwrap();
        let marked = app.post(format!("{API}/notifications/{id}/read")).token(&person).await;
        marked.assert_ok();
        assert_eq!(marked.json()["data"], json!({ "id": id, "read": true, "run_id": null }));
    }
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 99);
    let again = newest["data"][0]["id"].as_str().unwrap();
    app.post(format!("{API}/notifications/{again}/read"))
        .token(&person)
        .await
        .assert_ok();
    assert_eq!(
        inbox(&app, &person).await["notifications_unread"],
        99,
        "marking twice counts once"
    );
    let third = page(&app, &person, "?limit=3").await["data"][2]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.post(format!("{API}/notifications/{third}/read"))
        .token(&person)
        .await
        .assert_ok();
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 98);
    let shown = page(&app, &person, "?limit=3").await;
    let read: Vec<bool> = shown["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| notice["read"].as_bool().unwrap())
        .collect();
    assert_eq!(read, [true, true, true]);
}

#[laravel::test(app = app)]
async fn pages_go_back_by_created_at_then_id(app: Application) {
    let person = common::token(&app, "user:5", ActorKind::Human, &["ops"]).await;
    app.scope(async || {
        for index in 0..25 {
            Notice::new(format!("N{index:02}")).to_roles(["ops"]).send().await?;
        }
        // Every notice in the same instant: the id breaks ties.
        let at = laravel::now().timestamp();
        laravel::db::table("backroom_notifications")
            .update(values! { created_at: at })
            .await?;
        laravel::db::table("backroom_notification_recipients")
            .update(values! { created_at: at })
            .await?;
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    let first = page(&app, &person, "").await;
    assert_eq!(first["data"].as_array().unwrap().len(), 20);
    assert_eq!(first["has_more"], true);
    let last = first["data"][19]["id"].as_str().unwrap().to_owned();
    let second = page(&app, &person, &format!("?before={last}&limit=20")).await;
    assert_eq!(second["data"].as_array().unwrap().len(), 5);
    assert_eq!(second["has_more"], false);
    let mut seen: Vec<String> = titles(&first);
    seen.extend(titles(&second));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 25, "every notice once");
    let ids: Vec<String> = first["data"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["data"].as_array().unwrap())
        .map(|notice| notice["id"].as_str().unwrap().to_owned())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(ids, sorted, "newest first, then by id");

    app.get(format!("{API}/notifications?limit=51"))
        .token(&person)
        .await
        .assert_status(422);
    app.get(format!("{API}/notifications?limit=0"))
        .token(&person)
        .await
        .assert_status(422);
    app.get(format!("{API}/notifications?before=nope"))
        .token(&person)
        .await
        .assert_status(422);
}

// --- Read all -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn read_all_leaves_a_notice_committed_later_unread(app: Application) {
    let person = common::token(&app, "user:6", ActorKind::Human, &["ops"]).await;
    // Notice A is stamped first, but its rows commit only after read-all ran (the SQLite fixture:
    // its insert is delayed while its earlier `created_at` is kept).
    let a_at = laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_secs(30))
        .unwrap();
    send(&app, Notice::new("B").to_roles(["ops"])).await;
    let marked = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    marked.assert_ok();
    assert_eq!(marked.json()["data"], json!({ "marked": 1, "run_ids": [] }));
    app.scope(async move || backroom::testing::travel_to(a_at, Notice::new("A").to_roles(["ops"]).send()).await)
        .await
        .unwrap();
    let shown = page(&app, &person, "").await;
    assert_eq!(titles(&shown), ["B", "A"], "A keeps its earlier created_at");
    assert_eq!(find(&shown, "A")["read"], false, "A committed after read-all");
    assert_eq!(find(&shown, "B")["read"], true);
    assert_eq!(inbox(&app, &person).await["notifications_unread"], 1);
    let again = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    assert_eq!(again.json()["data"]["marked"], 1);
    let idle = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    assert_eq!(idle.json()["data"], json!({ "marked": 0, "run_ids": [] }), "idempotent");
}

#[laravel::test(app = app)]
async fn read_only_people_mark_read_but_bots_on_read_only_tokens_cannot_send(app: Application) {
    let reader = common::token_with(&app, "user:8", ActorKind::Human, &["ops"], true).await;
    let id = send(&app, Notice::new("Heads up").to_roles(["ops"])).await;
    app.post(format!("{API}/notifications/{id}/read"))
        .token(&reader)
        .await
        .assert_ok();
    app.post(format!("{API}/notifications/read-all"))
        .token(&reader)
        .await
        .assert_ok();
    let stranger = common::token(&app, "user:9", ActorKind::Human, &["viewer"]).await;
    app.post(format!("{API}/notifications/{id}/read"))
        .token(&stranger)
        .await
        .assert_status(404);
    app.post(format!("{API}/notifications/nope/read"))
        .token(&stranger)
        .await
        .assert_status(404);

    let quiet = common::token_with(&app, "agent:quiet", ActorKind::Agent, &["moderator"], true).await;
    let refused = app
        .post(format!("{API}/notifications"))
        .token(&quiet)
        .json(json!({ "to_roles": ["ops"], "title": "Hi" }))
        .await;
    refused.assert_status(403);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_notifications WHERE sender_id = 'agent:quiet'"
        )
        .await,
        0
    );
}

// --- Links per recipient --------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_record_link_is_shown_only_to_recipients_who_find_the_record(app: Application) {
    let sales = memo(&app, "Quarterly", "sales").await;
    let ops = memo(&app, "Rota", "ops").await;
    let admin = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let sales_id = sales.id;
    let ops_id = ops.id;
    send(
        &app,
        Notice::new("Sales memo")
            .link(Link::record::<Memo>(sales_id))
            .to_roles(["admin", "ops"]),
    )
    .await;
    send(
        &app,
        Notice::new("Ops memo")
            .link(Link::record::<Memo>(ops_id))
            .to_roles(["admin", "ops"]),
    )
    .await;
    send(
        &app,
        Notice::new("Ops list")
            .link(Link::list::<Memo>(field(Memo::team).eq("ops")))
            .to_roles(["admin", "ops"]),
    )
    .await;
    send(
        &app,
        Notice::new("Horizon")
            .link(Link::external("https://status.example.com/horizon"))
            .to_roles(["admin", "ops"]),
    )
    .await;

    let as_admin = page(&app, &admin, "").await;
    let as_ops = page(&app, &person, "").await;
    assert_eq!(
        find(&as_admin, "Sales memo")["link"]["spa"],
        format!("/resources/memos/records/{sales_id}")
    );
    assert_eq!(find(&as_ops, "Sales memo")["link"], Value::Null, "out of the ops scope");
    assert_eq!(
        find(&as_ops, "Ops memo")["link"]["spa"],
        format!("/resources/memos/records/{ops_id}")
    );
    assert_eq!(
        find(&as_ops, "Ops list")["link"]["spa"],
        "/resources/memos?filter[team][eq]=ops"
    );
    assert_eq!(
        find(&as_ops, "Horizon")["link"],
        json!({ "href": "https://status.example.com/horizon", "external": true, "spa": null }),
        "the app's own links reach every recipient"
    );
    // The record a notice is about comes with its link, under the same check; a list or an
    // external link names no record.
    assert_eq!(
        find(&as_admin, "Sales memo")["target"],
        json!({ "resource": "memos", "id": sales_id.to_string() })
    );
    assert_eq!(
        find(&as_ops, "Sales memo")["target"],
        Value::Null,
        "out of the ops scope"
    );
    assert_eq!(
        find(&as_ops, "Ops memo")["target"],
        json!({ "resource": "memos", "id": ops_id.to_string() })
    );
    assert_eq!(find(&as_ops, "Ops list")["target"], Value::Null);
    assert_eq!(find(&as_ops, "Horizon")["target"], Value::Null);
}

// --- Agents' notify ------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn notify_is_listed_for_opted_in_bots_only_and_sends_with_the_bot_chip(app: Application) {
    let ops = memo(&app, "Rota", "ops").await;
    let moderator = common::token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let other_bot = common::token(&app, "agent:other", ActorKind::Agent, &["ops"]).await;
    let human = common::token(&app, "user:1", ActorKind::Human, &["moderator", "admin"]).await;
    let human_agent = common::agent_of(&app, &human).await;
    let has_notify = |tools: &[Value]| tools.iter().any(|tool| tool["name"] == "notify");

    let tools = common::mcp_tools(&app, &moderator).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "notify")
        .expect("notify listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], false);
    assert!(tool["outputSchema"].is_object());
    assert_eq!(
        tool["inputSchema"]["properties"]["to_roles"]["items"]["enum"],
        json!(["admin", "ops"])
    );
    assert!(
        !has_notify(&common::mcp_tools(&app, &other_bot).await),
        "no `from` role"
    );
    assert!(
        !has_notify(&common::person_tools(&app, "user:1", &["moderator", "admin"]).await),
        "people don't notify"
    );
    assert!(
        has_notify(&common::mcp_tools(&app, &human_agent).await),
        "their agent, holding a `from` role, does"
    );

    let sent = common::mcp_call(
        &app,
        &moderator,
        "notify",
        json!({ "to_roles": ["ops"], "title": "3 suspicious memos", "tone": "warning",
                "link": { "resource": "memos", "id": ops.id } }),
    )
    .await;
    let schema = &tool["outputSchema"];
    assert_eq!(schema["type"], "object");
    let validator = jsonschema::validator_for(schema).expect("a valid output schema");
    assert!(validator.is_valid(&sent), "{sent}\n{schema}");
    let id = sent["data"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{sent}"))
        .to_owned();

    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let shown = page(&app, &person, "").await;
    let notice = find(&shown, "3 suspicious memos");
    assert_eq!(notice["id"], id);
    assert_eq!(notice["tone"], "warning");
    assert_eq!(notice["sender"], json!({ "kind": "agent", "id": "agent:moderator" }));
    assert_eq!(notice["link"]["spa"], format!("/resources/memos/records/{}", ops.id));
    assert!(shown["actors"]["agent"]["agent:moderator"].is_string());

    let audit = rows(
        &app,
        &format!(
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'notification.sent' AND outcome = 'ok' \
             AND record_id = '{id}' AND actor_id = 'agent:moderator'"
        ),
    )
    .await;
    assert_eq!(audit, 1);
    let after = app
        .scope(async move || {
            laravel::db::table("backroom_audit_logs")
                .filter(col("record_id").eq(id))
                .value::<Value>("after")
                .await
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after,
        json!({ "to_roles": ["ops"], "to_users": [], "title": "3 suspicious memos", "link_kind": "record" }),
        "no body, no link target"
    );

    // The same over HTTP; a person's token is refused (the CLI's `notify` with a human token).
    let created = app
        .post(format!("{API}/notifications"))
        .token(&moderator)
        .json(json!({ "to_roles": ["admin"], "title": "Over HTTP", "body": "Plain text." }))
        .await;
    created.assert_status(201);
    assert!(created.json()["data"]["id"].is_string());
    let refused = app
        .post(format!("{API}/notifications"))
        .token(&human)
        .json(json!({ "to_roles": ["admin"], "title": "From a person" }))
        .await;
    refused.assert_status(403);
    app.post(format!("{API}/notifications"))
        .token(&moderator)
        .json(json!({ "to_roles": ["admin"], "title": "x", "surprise": 1 }))
        .await
        .assert_status(422);
}

#[laravel::test(app = app)]
async fn agents_link_only_what_they_can_see_and_never_outside(app: Application) {
    let sales = memo(&app, "Quarterly", "sales").await;
    let moderator = common::token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let post = |body: Value| app.post(format!("{API}/notifications")).token(&moderator).json(body);
    // A record it can't see.
    post(json!({ "to_roles": ["ops"], "title": "x", "link": { "resource": "memos", "id": sales.id } }))
        .await
        .assert_status(403);
    // A resource it can't list.
    post(json!({ "to_roles": ["ops"], "title": "x", "link": { "resource": "locked", "filters": { "title": { "eq": "x" } } } }))
        .await
        .assert_status(403);
    // Field comparisons only: no named filters, no empty object.
    post(json!({ "to_roles": ["ops"], "title": "x", "link": { "resource": "memos", "filters": {} } }))
        .await
        .assert_status(422);
    post(json!({ "to_roles": ["ops"], "title": "x", "link": { "resource": "memos", "filters": { "team": "ops" } } }))
        .await
        .assert_status(422);
    // An external URL is not a link a bot may send.
    post(json!({ "to_roles": ["ops"], "title": "x", "link": { "href": "https://evil.example.com" } }))
        .await
        .assert_status(422);
    // A list it can list, by a field comparison.
    post(json!({ "to_roles": ["ops"], "title": "Ops memos", "link": { "resource": "memos", "filters": { "team": { "eq": "ops" } } } }))
        .await
        .assert_status(201);

    // Through `Acting`: external and path links are refused before anything is written.
    app.scope(async || {
        let panel = backroom::panel().await?;
        let bot = panel.mint(Token::agent("linker").role("moderator")).await?.acting;
        let external = bot
            .notify(
                Notice::new("Look")
                    .link(Link::external("https://example.com"))
                    .to_roles(["ops"]),
            )
            .await
            .unwrap_err();
        assert_eq!(external.status().as_u16(), 422, "{external}");
        let path = bot
            .notify(Notice::new("Look").link(Link::path("/horizon")).to_roles(["ops"]))
            .await
            .unwrap_err();
        assert_eq!(path.status().as_u16(), 422);
        let unseen = bot
            .notify(
                Notice::new("Look")
                    .link(Link::record::<Memo>(sales.id))
                    .to_roles(["ops"]),
            )
            .await
            .unwrap_err();
        assert_eq!(unseen.status().as_u16(), 403);
        let person = bot
            .notify(Notice::new("Look").to_user(1).to_roles(["ops"]))
            .await
            .unwrap_err();
        assert_eq!(person.status().as_u16(), 422, "bots address roles only");
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_notifications WHERE sender_id IN ('agent:moderator', 'agent:linker')"
        )
        .await,
        1
    );
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'notification.sent' AND outcome = 'denied'"
        )
        .await,
        9,
        "every refusal is audited"
    );
}

#[laravel::test(app = app)]
async fn a_refused_send_leaves_no_notice_and_no_count_and_is_audited(app: Application) {
    let moderator = common::token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    let send = |role: &str, title: &str| {
        app.post(format!("{API}/notifications"))
            .token(&moderator)
            .json(json!({ "to_roles": [role], "title": title }))
    };
    // A role outside the panel's `to` list.
    let outside = send("viewer", "Outside").await;
    outside.assert_status(403);
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_notifications").await, 0);
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'notices'").await,
        0
    );
    let denied = denied_sends(&app, Some("agent:moderator"), "role_not_allowed").await;
    assert_eq!(denied, 1);

    // `per_hour(3)`: the fourth in the hour is refused, and nothing of it stays.
    for index in 0..3 {
        send("ops", &format!("Ok {index}")).await.assert_status(201);
    }
    let limited = send("ops", "Too many").await;
    limited.assert_status(429);
    assert_eq!(limited.json()["error"]["code"], "rate_limited");
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_notifications").await, 3);
    assert_eq!(
        rows(
            &app,
            "SELECT COALESCE(SUM(count), 0) FROM backroom_quotas WHERE name = 'notices'"
        )
        .await,
        3
    );
    let limited_rows = denied_sends(&app, None, "rate_limited").await;
    assert_eq!(limited_rows, 1);
    // Validation: title 1–200, body ≤ 2,000, at least one role.
    let long = "x".repeat(201);
    send("ops", &long).await.assert_status(422);
    send("ops", "").await.assert_status(422);
    app.post(format!("{API}/notifications"))
        .token(&moderator)
        .json(json!({ "to_roles": [], "title": "Nobody" }))
        .await
        .assert_status(422);
    app.post(format!("{API}/notifications"))
        .token(&moderator)
        .json(json!({ "to_roles": ["ops"], "title": "Long", "body": "y".repeat(2001) }))
        .await
        .assert_status(422);
}

// --- The run notice ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_run_page_marks_its_notice_read_only_through_the_post(app: Application) {
    let a = memo(&app, "A", "ops").await;
    let b = memo(&app, "B", "ops").await;
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let response = app
        .post(format!("{API}/resources/memos/actions/recount"))
        .token(&person)
        .json(json!({ "target_ids": [a.id.to_string(), b.id.to_string()], "input": {} }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();

    let shown = page(&app, &person, "").await;
    assert_eq!(titles(&shown), ["Recount finished: 2 done"]);
    let notice = &shown["data"][0];
    assert_eq!(notice["run_id"], run_id);
    assert_eq!(
        notice["link"],
        Value::Null,
        "a run notice points at its run through run_id"
    );
    assert_eq!(notice["tone"], "positive");
    let notice_id = notice["id"].as_str().unwrap().to_owned();

    for _ in 0..2 {
        let run = app.get(format!("{API}/runs/{run_id}")).token(&person).await;
        run.assert_ok();
        assert_eq!(run.json()["data"]["notification_id"], notice_id, "a GET marks nothing");
    }
    let marked = app
        .post(format!("{API}/notifications/{notice_id}/read"))
        .token(&person)
        .await;
    marked.assert_ok();
    assert_eq!(
        marked.json()["data"],
        json!({ "id": notice_id, "read": true, "run_id": run_id })
    );
    let run = app.get(format!("{API}/runs/{run_id}")).token(&person).await;
    assert_eq!(run.json()["data"]["notification_id"], Value::Null);

    // An agent's run notifies nobody.
    let bot = common::token(&app, "agent:counter", ActorKind::Agent, &["ops"]).await;
    let response = app
        .post(format!("{API}/resources/memos/actions/recount"))
        .token(&bot)
        .json(json!({ "target_ids": [a.id.to_string()], "input": {} }))
        .await;
    let bot_run = response.json()["run_id"].as_str().unwrap().to_owned();
    assert_eq!(
        rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_notifications WHERE run_id = '{bot_run}'")
        )
        .await,
        0
    );
    let run = app.get(format!("{API}/runs/{bot_run}")).token(&bot).await;
    assert_eq!(run.json()["data"]["notification_id"], Value::Null);
}

#[laravel::test(app = app)]
async fn one_notice_per_terminal_transition(app: Application) {
    let a = memo(&app, "A", "ops").await;
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let response = app
        .post(format!("{API}/resources/memos/actions/recount"))
        .token(&person)
        .json(json!({ "target_ids": [a.id.to_string()], "input": {} }))
        .await;
    let run_id = response.json()["run_id"].as_str().unwrap().to_owned();
    drop(queue);
    assert_eq!(inbox(&app, &person).await["runs_active"], 1);
    app.post(format!("{API}/runs/{run_id}/cancel"))
        .token(&person)
        .await
        .assert_status(202);
    let id = run_id.clone();
    app.scope(async move || {
        runs::execute(&id).await?;
        runs::reconcile().await?;
        Ok::<_, BackroomError>(())
    })
    .await
    .unwrap();
    assert_eq!(
        rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_notifications WHERE run_id = '{run_id}'")
        )
        .await,
        1
    );
    let shown = page(&app, &person, "").await;
    assert_eq!(titles(&shown), ["Recount was cancelled: 0 done"]);
    assert_eq!(shown["data"][0]["tone"], "neutral");
    let counts = inbox(&app, &person).await;
    assert_eq!(counts["runs_active"], 0);
    assert_eq!(counts["notifications_unread"], 1);
    assert_eq!(counts["approvals_waiting"], 0);
    let marked = app.post(format!("{API}/notifications/read-all")).token(&person).await;
    assert_eq!(marked.json()["data"], json!({ "marked": 1, "run_ids": [run_id] }));
    let id = run_id.clone();
    let status = app
        .scope(async move || runs::find(&id).await)
        .await
        .unwrap()
        .unwrap()
        .status;
    assert_eq!(status, RunStatus::Cancelled);
}

// --- Retention ----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn prune_deletes_old_notices_and_notice_windows_but_never_the_runs_quota(app: Application) {
    let person = common::token(&app, "user:2", ActorKind::Human, &["ops"]).await;
    let old = laravel::now()
        .timestamp()
        .checked_sub(laravel::time::SignedDuration::from_hours(24 * 40))
        .unwrap();
    let old_id = app
        .scope(async move || backroom::testing::travel_to(old, Notice::new("Old").to_roles(["ops"]).send()).await)
        .await
        .unwrap();
    let new_id = send(&app, Notice::new("New").to_roles(["ops"])).await;
    app.post(format!("{API}/notifications/{old_id}/read"))
        .token(&person)
        .await
        .assert_status(404);
    app.post(format!("{API}/notifications/{new_id}/read"))
        .token(&person)
        .await
        .assert_ok();
    // A receipt written while the old notice was still shown.
    let receipt = old_id.clone();
    app.scope(async move || {
        laravel::db::table("backroom_notification_reads")
            .insert(values! { actor_kind: "human", actor_id: "user:2", notification_id: receipt, read_at: laravel::now().timestamp() })
            .await
    })
    .await
    .unwrap();
    let moderator = common::token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    app.post(format!("{API}/notifications"))
        .token(&moderator)
        .json(json!({ "to_roles": ["ops"], "title": "Bot" }))
        .await
        .assert_status(201);
    app.scope(async || {
        let stale = laravel::now().timestamp().as_second() - 3 * 3600;
        laravel::db::table("backroom_quotas")
            .insert(values! { actor_kind: "agent", actor_id: "agent:moderator", name: "notices", window_start: stale, count: 2_i64 })
            .await?;
        laravel::db::table("backroom_quotas")
            .insert(values! { actor_kind: "agent", actor_id: "agent:runner", name: "runs", window_start: 0_i64, count: 1_i64 })
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    app.command("backroom:prune --notification-days 30")
        .await
        .assert_successful();
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_notifications WHERE title = 'Old'").await,
        0
    );
    assert_eq!(
        rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_notification_recipients WHERE notification_id = '{old_id}'")
        )
        .await,
        0
    );
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_notifications").await, 2);
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_notification_reads").await,
        1,
        "the pruned notice's receipt goes, the live one's stays"
    );
    assert_eq!(
        rows(
            &app,
            &format!("SELECT COUNT(*) FROM backroom_notification_reads WHERE notification_id = '{new_id}'")
        )
        .await,
        1
    );
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'notices'").await,
        1,
        "the current hour's window stays"
    );
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'runs'").await,
        1
    );
    app.command("backroom:prune --notification-days 0")
        .await
        .assert_failed();
}

// --- Concurrent first sends (a scratch database with the configured pool) ----------------------

fn hourly() -> Application {
    common::configure_on(opted_in(1), &common::scratch().leave()).create()
}

#[laravel::test(app = hourly)]
async fn concurrent_first_sends_at_per_hour_1_admit_one(app: Application) {
    app.command("migrate").await.assert_successful();
    let moderator = common::token(&app, "agent:eager", ActorKind::Agent, &["moderator"]).await;
    let send = |title: &'static str| {
        app.post(format!("{API}/notifications"))
            .token(&moderator)
            .json(json!({ "to_roles": ["ops"], "title": title }))
    };
    let (one, two) = tokio::join!(send("first"), send("second"));
    let mut statuses = [one.status().as_u16(), two.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 429], "{} / {}", one.text(), two.text());
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_notifications").await,
        1
    );
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_quotas WHERE name = 'notices'").await,
        1,
        "one window row"
    );
    assert_eq!(
        common::count(&app, "SELECT count FROM backroom_quotas WHERE name = 'notices'").await,
        1
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'notification.sent' AND outcome = 'ok'"
        )
        .await,
        1
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'notification.sent' AND outcome = 'denied'"
        )
        .await,
        1
    );
}
