//! The demo's assistant, asked from a browser: what the scripted model does with a request, and that
//! it doesn't make the same one twice.

use std::sync::{Arc, Mutex};

use app::assistant::scripted::{Answered, Move, Scripted};
use app::models::{Article, ArticleStatus, Product, User};
use backroom::security::enforce::ListRequest;
use backroom::{AccessMode, Acting, Token};
use laravel::ai::{StepEvent, StepRequest, StepResponse, StepStream, TextProvider, ToolDefinition, custom_provider};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::m73b::{Browser, in_review, requests};

/// Asks the assistant, and reads the answer's events to the end.
async fn ask(app: &Application, who: &Browser, body: Value) -> Vec<Value> {
    let reply = who.post(app, "/assistant/messages", body).await;
    reply.assert_ok();
    let events: Vec<Value> = reply
        .text()
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|data| serde_json::from_str(data).expect("an event"))
        .collect();
    assert_eq!(events.last().expect("events")["type"], "done", "{events:?}");
    events
}

fn text(events: &[Value]) -> String {
    events
        .iter()
        .filter(|event| event["type"] == "text")
        .filter_map(|event| event["delta"].as_str())
        .collect()
}

fn of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|event| event["type"] == kind).collect()
}

/// Mia's assistant is refused the date and asks to publish; asked again, it says that it did. Lena
/// approves, and the article is published.
#[laravel::test(app = crate::common::create)]
async fn the_assistant_asks_once(app: Application) {
    let mia = Browser::sign_in(&app, "mia@example.com").await;
    let before = requests(&app).await.len();
    let prompt = json!({ "prompt": "Please publish the article in review.", "mode": "standard" });

    let events = ask(&app, &mia, prompt.clone()).await;
    let results = of(&events, "tool_result");
    let codes: Vec<_> = results.iter().map(|result| result["code"].as_str()).collect();
    assert_eq!(codes[..3], [None, None, Some("forbidden")], "{events:?}");
    let approvals = of(&events, "approval");
    assert_eq!(approvals.len(), 1, "{events:?}");
    assert_eq!(approvals[0]["approver_roles"], json!(["admin"]));
    assert_eq!(events[events.len() - 1]["reason"], "stopped");

    let again = ask(&app, &mia, prompt).await;
    assert!(of(&again, "tool_call").is_empty(), "{again:?}");
    assert!(text(&again).contains("already"), "{again:?}");
    assert_eq!(requests(&app).await.len(), before + 1);

    let lena = Browser::sign_in(&app, "lena@example.com").await;
    let id = approvals[0]["approval_id"].as_str().expect("an id");
    lena.decide(&app, id, "approve").await.assert_ok();
    assert_eq!(in_review(&app).await.status, ArticleStatus::Published);
}

/// It knows which article is on the screen, and what waits for review.
#[laravel::test(app = crate::common::create)]
async fn the_assistant_reads_the_open_article(app: Application) {
    let article = in_review(&app).await;
    let mia = Browser::sign_in(&app, "mia@example.com").await;
    let here = json!({
        "prompt": "What is this?",
        "context": { "resource": "articles", "record_id": article.id.to_string() },
    });
    let events = ask(&app, &mia, here).await;
    assert_eq!(text(&events), format!("**{}** is in review.", article.title));

    let events = ask(&app, &mia, json!({ "prompt": "What waits for review?" })).await;
    assert!(text(&events).contains(&article.title), "{events:?}");

    let events = ask(&app, &mia, json!({ "prompt": "Hello" })).await;
    assert!(text(&events).contains("scripted"), "{events:?}");
}

/// Ops people work on orders: they get no assistant.
#[laravel::test(app = crate::common::create)]
async fn others_have_no_assistant(app: Application) {
    for (email, has) in [("mia@example.com", true), ("ops@example.com", false)] {
        let schema = Browser::sign_in(&app, email).await.get(&app, "/schema").await;
        assert_eq!(schema.json()["assistant"].is_object(), has, "{email}");
    }
}

// --- What an assistant may do for its person ------------------------------------------------------

fn with_shop() -> Application {
    crate::common::configure().seed(app::seeders::database).create()
}

/// The own agent of the seeded person `email`, with their `role`.
async fn assistant_of(app: &Application, email: &'static str, role: &'static str) -> Acting {
    app.scope(async move || {
        let owner = User::query().filter(User::email.eq(email)).first().await?;
        let owner = owner.expect("a seeded person");
        let token = Token::delegated(owner.id, "assistant")
            .role(role)
            .mode(AccessMode::Standard);
        Ok::<_, backroom::BackroomError>(backroom::panel().await?.mint(token).await?.acting)
    })
    .await
    .expect("signed in")
}

/// What the tools answered `model`, which works for `bot` until it has nothing left to call.
async fn work(app: &Application, bot: &Acting, model: Scripted) -> Vec<Answered> {
    let bot = bot.clone();
    let reply = app
        .scope(async move || {
            let (prompt, _) = bot.tools().ai().await?.attach(
                laravel::ai::agent(backroom::ai::instructions())
                    .prompt("Work.")
                    .provider(custom_provider(model))
                    .model("scripted"),
            );
            Ok::<_, backroom::BackroomError>(prompt.await)
        })
        .await
        .expect("an agent")
        .expect("a reply");
    reply
        .steps
        .iter()
        .flat_map(|step| &step.tool_results)
        .map(Answered::from)
        .collect()
}

fn endings(answers: &[Answered]) -> Vec<(&str, &str)> {
    answers
        .iter()
        .map(|answered| (answered.tool.as_str(), answered.ending()))
        .collect()
}

/// Ada's assistant does her work with nothing in the resources that names agents: it reads the
/// orders, renames a product and drafts an article. People stay hers alone to change.
#[laravel::test(app = with_shop)]
async fn an_admins_assistant_does_an_admins_work(app: Application) {
    let ada = assistant_of(&app, "admin@example.com", "admin").await;
    let answers = work(
        &app,
        &ada,
        Scripted::new(|past| match past {
            [] => Move::Call("orders_list", json!({ "per_page": 1 })),
            [_] => Move::Call("products_list", json!({ "per_page": 1 })),
            [_, products] => Move::Call(
                "products_update",
                json!({ "id": products.answer["data"][0]["id"], "name": "Renamed for Ada" }),
            ),
            [_, _, _] => Move::Call(
                "articles_create",
                json!({ "title": "Drafted for Ada", "body": "By her assistant." }),
            ),
            [_, _, _, _] => Move::Call("users_list", json!({ "per_page": 1 })),
            _ => Move::Say("Done.".to_owned()),
        }),
    )
    .await;
    assert_eq!(
        endings(&answers),
        [
            ("orders_list", "ok"),
            ("products_list", "ok"),
            ("products_update", "ok"),
            ("articles_create", "ok"),
            ("users_list", "ok"),
        ],
        "{answers:?}"
    );
    assert!(
        answers[0].answer["data"][0]["total_cents"].is_number()
            || answers[0].answer["data"][0]["total_cents"].is_string(),
        "{:?}",
        answers[0]
    );
    let notes = &answers[3].answer["data"];
    assert_eq!(notes["title"], "Drafted for Ada");
    assert!(notes.get("internal_notes").is_none(), "{notes}");

    app.scope(async || {
        let renamed = Product::query()
            .filter(Product::name.eq("Renamed for Ada"))
            .count()
            .await?;
        let drafted = Article::query()
            .filter(Article::title.eq("Drafted for Ada"))
            .count()
            .await?;
        assert_eq!((renamed, drafted), (1, 1));
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("queries");

    // People change people: it isn't offered the tool, and calling it anyway finds none.
    let person = answers[4].answer["data"][0]["id"].clone();
    let (offered, called) = app
        .scope(async move || {
            let tools = ada.tools();
            let offered = tools
                .list()
                .await?
                .iter()
                .any(|tool| tool.name.starts_with("users_update"));
            let call = tools.call("users_update", json!({ "id": person, "name": "Someone else" }));
            Ok::<_, backroom::BackroomError>((offered, call.await.map(|_| ())))
        })
        .await
        .expect("tools");
    assert!(!offered);
    assert!(called.is_err());
}

/// A moderator's assistant edits the article in review and never sets its status: publishing goes
/// through the action, as it does for the moderator.
#[laravel::test(app = crate::common::create)]
async fn a_moderators_assistant_never_writes_the_status(app: Application) {
    let id = in_review(&app).await.id;
    let mia = assistant_of(&app, "mia@example.com", "moderator").await;
    let answers = work(
        &app,
        &mia,
        Scripted::new(move |past| match past.len() {
            0 => Move::Call("articles_update", json!({ "id": id, "title": "A better title" })),
            1 => Move::Call("articles_update", json!({ "id": id, "status": "published" })),
            _ => Move::Say("Done.".to_owned()),
        }),
    )
    .await;
    assert_eq!(
        endings(&answers),
        [("articles_update", "ok"), ("articles_update", "forbidden")],
        "{answers:?}"
    );
    assert_eq!(in_review(&app).await.status, ArticleStatus::InReview);
}

/// A bot that acts for nobody has what its own role was given, and nothing an admin has.
#[laravel::test(app = crate::common::create)]
async fn a_bot_gets_nothing_of_the_admins(app: Application) {
    let bot = app
        .scope(async || {
            let token = Token::agent("moderator-bot").role("moderator");
            Ok::<_, backroom::BackroomError>(backroom::panel().await?.mint(token).await?.acting)
        })
        .await
        .expect("minted");
    for (slug, reads) in [
        ("articles", true),
        ("orders", false),
        ("products", false),
        ("users", false),
    ] {
        let bot = bot.clone();
        let listed = app
            .scope(async move || bot.resource(slug).list(ListRequest::default()).await)
            .await;
        assert_eq!(listed.is_ok(), reads, "{slug}");
    }
}

/// A model that says one word, and keeps how large the tools of its request were, as an
/// OpenAI-compatible provider is sent them.
#[derive(Clone, Default)]
struct Scales(Arc<Mutex<Vec<(usize, usize)>>>);

/// `tool` as an OpenAI-compatible provider is sent it.
fn encoded(tool: &ToolDefinition) -> Value {
    match tool {
        ToolDefinition::Function {
            name,
            description,
            parameters,
            strict,
        } => json!({
            "type": "function",
            "function": { "name": name, "description": description, "parameters": parameters, "strict": strict },
        }),
        ToolDefinition::Provider(tool) => panic!("not one of backroom's: {tool:?}"),
    }
}

/// The sizes below count every key a provider is sent.
#[test]
fn an_encoded_tool_has_every_key() {
    let tool = ToolDefinition::Function {
        name: "a".to_owned(),
        description: "b".to_owned(),
        parameters: json!({}),
        strict: false,
    };
    assert_eq!(
        encoded(&tool),
        json!({
            "type": "function",
            "function": { "name": "a", "description": "b", "parameters": {}, "strict": false },
        })
    );
}

impl TextProvider for Scales {
    async fn stream_step(&self, request: &StepRequest) -> laravel::Result<StepStream> {
        let encoded: Vec<Value> = request.tools.iter().map(encoded).collect();
        let bytes = Value::from(encoded).to_string().len();
        self.0.lock().unwrap().push((request.tools.len(), bytes));
        let word = StepResponse::text("Done.", &request.provider, &request.model);
        Ok(Box::pin(laravel::stream::iter([Ok(StepEvent::Finish(word))])))
    }
}

/// How many tools the first request holds, and their bytes: an admin's agent starts with the panel's
/// and the screen's. A moderator's few tools stay together.
#[laravel::test(app = with_shop)]
async fn a_large_catalog_starts_small(app: Application) {
    let first = async |email, role, screen: Option<&'static str>, whole: bool| {
        let (bot, scales) = (assistant_of(&app, email, role).await, Scales::default());
        let model = scales.clone();
        app.scope(async move || {
            let bridge = bot.tools().ai().await?;
            let bridge = if whole {
                bridge
            } else {
                bridge.progressive_with_context(screen.map(str::to_owned))
            };
            let agent = laravel::ai::agent("Work.")
                .prompt("Work.")
                .provider(custom_provider(model));
            Ok::<_, backroom::BackroomError>(bridge.attach(agent.model("scripted")).0.await)
        })
        .await
        .expect("an agent")
        .expect("a reply");
        let sizes = scales.0.lock().unwrap().clone();
        sizes[0]
    };
    let (all, bytes) = first("admin@example.com", "admin", None, true).await;
    assert!(all > 128 && bytes > 150_000, "{all} tools, {bytes} bytes");
    let (tools, bytes) = first("admin@example.com", "admin", None, false).await;
    assert!(tools <= 20 && bytes < 25_000, "{tools} tools, {bytes} bytes");
    let (tools, bytes) = first("admin@example.com", "admin", Some("orders"), false).await;
    assert!(tools <= 40 && bytes < 60_000, "{tools} tools, {bytes} bytes");
    let whole = first("mia@example.com", "moderator", None, true).await;
    assert_eq!(first("mia@example.com", "moderator", None, false).await, whole);
}
