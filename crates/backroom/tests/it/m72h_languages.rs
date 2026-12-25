//! Laravel's language files as the panel's: one file per language holds the app's texts and the
//! panel's, both read it alike, and what an action writes through `lang::get!` is in the language of
//! the person it runs for, whatever `APP_LOCALE` says.

use crate::common;

use backroom::prelude::*;
use backroom::{ApprovalEvent, ApprovalEventKind};
use laravel::db::{col, values};
use laravel::lang;
use laravel::model::{Hooks, model};
use laravel::testing::prelude::*;
use laravel::testing::{MakesConsoleRequests, TestResponse};
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

const RU: &str = r#"{
    ":count guests": { "one": ":count гость", "few": ":count гостя", "many": ":count гостей", "other": ":count гостя" },
    "backroom.error.not_found": "Такого нет.",
    "Checkout is closed.": "Касса закрыта.",
    "Guests": "Гости",
    "Hello, :name!": "",
    "seats": { "=0": "мест нет", "one": "место", "other": "мест" },
    "The :attribute field is required.": "Поле :attribute нужно заполнить."
}
"#;
const PT: &str = r#"{ "Checkout is closed.": "O caixa está fechado.", "Guests": "Hóspedes" }"#;
const PT_BR: &str = r#"{ "Guests": "Convidados", "Checkout is closed.": "" }"#;

/// The app's base path, with its `lang` directory.
fn base() -> &'static str {
    static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("m72h-languages");
        let files = [("lang/ru.json", RU), ("lang/pt.json", PT), ("lang/pt_BR.json", PT_BR)];
        common::files::shared_files(&base, &files);
        base.to_str().expect("a UTF-8 path").to_owned()
    })
}

#[model(table = "m18a_people", hooks)]
#[derive(Admin)]
pub struct Guest {
    pub id: i64,
    pub name: String,
    pub locale: Option<String>,
}

impl Hooks for Guest {
    /// Leaves the language it ran in behind, on the row called "log".
    async fn deleting(&self) -> laravel::Result<()> {
        laravel::db::table("m18a_people")
            .filter(col("name").eq("log"))
            .update(values! { locale: lang::locale() })
            .await?;
        Ok(())
    }
}

#[backroom::resource]
impl ModelResource for Guest {
    fn fields(f: &mut Fields<Self>) {
        f.field(Guest::id);
        f.field(Guest::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::READ | Ops::DELETE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![say, say_later, say_gated, fail_gated]
    }
}

/// The languages the panel and Laravel are in, and a text of the app's in Laravel's.
fn said(ctx: &AdminContext) -> String {
    format!(
        "{} {} {}",
        ctx.locale(),
        lang::locale(),
        lang::get!("Checkout is closed.")
    )
}

#[backroom::action(read_only, roles("admin", "bot"), standalone(Guest))]
async fn say(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(said(ctx)))
}

#[backroom::action(mutating, roles("admin", "bot"), queued, standalone(Guest))]
async fn say_later(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(said(ctx)))
}

#[backroom::action(read_only, roles("admin", "bot"), approval(by("admin")), standalone(Guest))]
async fn say_gated(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(said(ctx)))
}

#[backroom::action(read_only, roles("admin", "bot"), approval(by("admin")), standalone(Guest))]
async fn fail_gated(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Err(BackroomError::Internal(said(ctx)))
}

/// What the panel's approval hook heard, in which language.
static DECIDED: std::sync::Mutex<Vec<(String, ApprovalEventKind, String)>> = std::sync::Mutex::new(Vec::new());

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .on_approval(|event: ApprovalEvent| async move {
            let heard = (event.approval_id.clone(), event.kind, lang::locale());
            DECIDED.lock().expect("decided").push(heard);
            Ok(())
        })
        .language("ru")
        .language("pt")
        .language("pt_BR")
        .locale_from(Guest::locale)
}

fn app_in(app_locale: &str) -> Application {
    common::configure_with(panel())
        .with_envs([("APP_BASE_PATH", base()), ("APP_LOCALE", app_locale)])
        .create()
}

/// An app where Laravel tries Russian for a text its language lacks.
fn falling_back_app() -> Application {
    common::configure_with(panel())
        .with_envs([("APP_BASE_PATH", base()), ("APP_FALLBACK_LOCALE", "ru")])
        .create()
}

fn app() -> Application {
    app_in("en")
}

/// An app whose own language is Russian.
fn russian_app() -> Application {
    app_in("ru")
}

const ENGLISH: &str = "en en Checkout is closed.";
const RUSSIAN: &str = "ru ru Касса закрыта.";

struct Person {
    login: TestResponse,
    csrf: String,
    id: i64,
}

/// An admin signed in to the panel, whose person row says `locale`.
async fn person(app: &Application, email: &str, locale: Option<&str>) -> Person {
    let user = common::user(app, email, "admin").await;
    let (id, locale) = (user.id, locale.map(str::to_owned));
    app.scope(async move || {
        laravel::db::table("m18a_people")
            .insert(values! { id: id, name: "p", locale: locale })
            .await
    })
    .await
    .expect("person");
    let login = app.post(format!("/test-login/{id}")).await;
    login.assert_ok();
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(&login).await;
    schema.assert_ok();
    let csrf = schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie");
    Person { login, csrf, id }
}

async fn run(app: &Application, person: &Person, action: &str) -> Value {
    let reply = app
        .post(format!("/admin/api/v2/resources/guests/actions/{action}"))
        .with_cookies_from(&person.login)
        .header("x-csrf-token", &person.csrf)
        .json(json!({ "input": {} }))
        .await;
    assert!(reply.status().is_success(), "{}", reply.text());
    reply.json()
}

async fn view(app: &Application, person: &Person, path: &str) -> Value {
    let reply = app
        .get(format!("/admin/api/v2/{path}"))
        .with_cookies_from(&person.login)
        .await;
    reply.assert_ok();
    reply.json()["data"].clone()
}

// --- One file, read alike ------------------------------------------------------------------------

/// The panel says an app's text as `lang::get!` says it: translated, in the broader language where
/// the region has none, in English where nobody has it.
#[laravel::test(app = app)]
async fn the_panel_and_laravel_read_a_text_alike(app: Application) {
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let mut said = Vec::new();
        for (tag, laravel) in [("en", "en"), ("ru", "ru"), ("pt", "pt"), ("pt-BR", "pt_BR")] {
            let actor = Actor::human("user:1").roles(["admin"]);
            let ctx = backroom::testing::localized(rt.context(actor, Surface::Web, "t"), tag);
            assert_eq!(ctx.locale(), tag);
            lang::set_locale(laravel);
            for text in [
                "Checkout is closed.",
                "Guests",
                "Hello, :name!",
                "seats",
                "Nobody has this",
            ] {
                assert_eq!(&*ctx.t(text), lang::get!(text), "{tag}: {text}");
                said.push(ctx.t(text).to_string());
            }
        }
        assert_eq!(
            said[5..10],
            ["Касса закрыта.", "Гости", "Hello, :name!", "мест", "Nobody has this"]
        );
        assert_eq!(said[15..17], ["O caixa está fechado.", "Convidados"]);
    })
    .await;
}

/// The browser's catalog is made from the file: the panel's texts backroom ships with the app's
/// word over them, and a resource's count forms.
#[laravel::test(app = app)]
async fn the_catalog_is_made_from_the_file(app: Application) {
    let ada = person(&app, "ada@example.com", Some("ru")).await;
    let shell = app.get("/admin").with_cookies_from(&ada.login).await;
    let boot = common::bootstrap_of(&shell.text());
    assert_eq!(
        boot["locales"],
        json!([
            { "locale": "en", "name": "English" }, { "locale": "ru", "name": "Русский" },
            { "locale": "pt", "name": "pt" }, { "locale": "pt-BR", "name": "pt-BR" },
        ])
    );
    let catalog = app.get(boot["catalogUrl"].as_str().expect("a catalog")).await.json();
    assert_eq!(catalog["strings"]["error.not_found"], "Такого нет.");
    assert_eq!(catalog["strings"]["shell.loading"], "Загрузка {brand}…");
    assert_eq!(
        catalog["app"]["Guests"],
        json!({ "label": "Гости", "count": { "one": "гость", "few": "гостя", "many": "гостей", "other": "гостя" } })
    );
    assert_eq!(
        catalog["app"]["The :attribute field is required."],
        "Поле :attribute нужно заполнить."
    );
}

// --- Whose language ------------------------------------------------------------------------------

/// On the web it is the viewer's, English too, in an app whose own language is another.
#[laravel::test(app = russian_app)]
async fn a_web_request_speaks_its_viewers_language(app: Application) {
    let mia = person(&app, "mia@example.com", Some("pt-BR")).await;
    assert_eq!(
        run(&app, &mia, "say").await["message"],
        "pt-BR pt_BR O caixa está fechado."
    );
    // Nothing chosen: the app's own language, which the panel offers.
    let ivan = person(&app, "ivan@example.com", None).await;
    assert_eq!(run(&app, &ivan, "say").await["message"], RUSSIAN);
    let ada = person(&app, "ada@example.com", Some("en")).await;
    assert_eq!(run(&app, &ada, "say").await["message"], ENGLISH);
    // A queued run keeps it, whoever's worker runs it.
    let run_id = run(&app, &ada, "say_later").await["run_id"]
        .as_str()
        .expect("a run")
        .to_owned();
    let ran = view(&app, &ada, &format!("runs/{run_id}")).await;
    assert_eq!(ran["result"]["message"], ENGLISH, "{ran}");
}

/// A token reads English on the API, over MCP and in what it queues.
#[laravel::test(app = russian_app)]
async fn a_token_speaks_english(app: Application) {
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let said = app
        .post(format!("{API}/resources/guests/actions/say"))
        .token(&bot)
        .header("accept-language", "ru")
        .json(json!({ "input": {} }))
        .await;
    said.assert_ok();
    assert_eq!(said.json()["message"], ENGLISH);
    let said = common::mcp_call(&app, &bot, "guests_action_say", json!({})).await;
    assert_eq!(said["message"], ENGLISH, "{said}");
    let queued = app
        .post(format!("{API}/resources/guests/actions/say_later"))
        .token(&bot)
        .json(json!({ "input": {} }))
        .await;
    queued.assert_status(202);
    let path = format!("{API}/runs/{}", queued.json()["run_id"].as_str().expect("a run"));
    let ran = app.get(path).token(&bot).await.json();
    assert_eq!(ran["data"]["result"]["message"], ENGLISH, "{ran}");
}

/// A run whose push was lost is pushed again by the maintenance tick, in whatever language that is,
/// and still speaks its requester's.
#[laravel::test(app = app)]
async fn a_run_sent_again_speaks_its_requesters_language(app: Application) {
    let ivan = person(&app, "ivan@example.com", Some("ru")).await;
    let queue = app.scope(async || laravel::queue::fake()).await;
    let run_id = run(&app, &ivan, "say_later").await["run_id"]
        .as_str()
        .expect("a run")
        .to_owned();
    drop(queue);
    let id = run_id.clone();
    let after = app
        .scope(async move || {
            lang::set_locale("pt_BR");
            backroom::runs::execute(&id).await?;
            Ok::<_, BackroomError>(lang::locale())
        })
        .await
        .expect("executed");
    assert_eq!(after, "pt_BR");
    let ran = view(&app, &ivan, &format!("runs/{run_id}")).await;
    assert_eq!(ran["result"]["message"], RUSSIAN, "{ran}");
}

/// What the app's own code starts through `Acting` keeps the language that code runs in, as any job
/// it dispatches does. The panel's texts in it are English.
#[laravel::test(app = app)]
async fn a_run_the_app_starts_keeps_the_apps_language(app: Application) {
    let ada = person(&app, "ada@example.com", Some("pt")).await;
    let id = ada.id;
    let message = app
        .scope(async move || {
            lang::set_locale("ru");
            let acting = backroom::panel().await?.user(id).await?;
            let started = acting
                .resource("guests")
                .run("say_later", backroom::ActionRequest::default())
                .await?;
            let started = serde_json::to_value(&started)?;
            let run = started["run_id"].as_str().expect("a run").to_owned();
            let ran = acting.runs().wait(&run, std::time::Duration::from_secs(5)).await?;
            Ok::<_, BackroomError>(serde_json::to_value(&ran)?["result"]["message"].clone())
        })
        .await
        .expect("ran");
    assert_eq!(message, "en ru Касса закрыта.");

    // Its row names no language, so sent again it has whatever the one who sends it speaks.
    let queue = app.scope(async || laravel::queue::fake()).await;
    let started = app
        .scope(async move || {
            let acting = backroom::panel().await?.user(id).await?;
            let request = backroom::ActionRequest::default();
            acting.resource("guests").run("say_later", request).await
        })
        .await
        .expect("queued");
    drop(queue);
    let run = serde_json::to_value(&started).expect("JSON")["run_id"]
        .as_str()
        .expect("a run")
        .to_owned();
    let message = app
        .scope(async move || {
            lang::set_locale("pt_BR");
            let stored = laravel::db::table("backroom_runs").filter(col("id").eq(run.clone()));
            assert_eq!(stored.value::<Option<String>>("locale").await?.flatten(), None);
            backroom::runs::execute(&run).await?;
            let acting = backroom::panel().await?.user(id).await?;
            let ran = acting.runs().wait(&run, std::time::Duration::from_secs(5)).await?;
            Ok::<_, BackroomError>(serde_json::to_value(&ran)?["result"]["message"].clone())
        })
        .await
        .expect("ran");
    assert_eq!(message, "en pt_BR O caixa está fechado.");
}

/// `APP_FALLBACK_LOCALE` is Laravel's rule for the app's own `lang::get!`, in English too. The
/// panel's texts don't follow it: what they lack is the English the server sends.
#[laravel::test(app = falling_back_app)]
async fn the_fallback_language_is_laravels_alone(app: Application) {
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["bot"]).await;
    let said = common::mcp_call(&app, &bot, "guests_action_say", json!({})).await;
    assert_eq!(said["message"], "en en Касса закрыта.", "{said}");
    let mia = person(&app, "mia@example.com", Some("pt")).await;
    let shell = app.get("/admin").with_cookies_from(&mia.login).await;
    let url = common::bootstrap_of(&shell.text())["catalogUrl"]
        .as_str()
        .expect("a catalog")
        .to_owned();
    let catalog = app.get(&url).await.json();
    assert_eq!(catalog["strings"], json!({}), "{catalog}");
    assert_eq!(catalog["app"].get("seats"), None, "{catalog}");
}

/// An approved request runs in its requester's language, and the approver's code goes on in its own
/// afterwards, also when the request fails.
#[laravel::test(app = app)]
async fn an_approved_action_speaks_its_requesters_language(app: Application) {
    let ivan = person(&app, "ivan@example.com", Some("ru")).await;
    let lead = person(&app, "lead@example.com", Some("pt")).await;
    for (action, fails) in [("say_gated", false), ("fail_gated", true)] {
        let approval = run(&app, &ivan, action).await["approval_id"]
            .as_str()
            .expect("an approval")
            .to_owned();
        let (id, lead) = (approval.clone(), lead.id);
        let after = app
            .scope(async move || {
                lang::set_locale("pt_BR");
                let decided = backroom::panel()
                    .await?
                    .user(lead)
                    .await?
                    .approve(id.as_str(), None)
                    .await;
                match decided {
                    Err(BackroomError::Internal(said)) if fails => assert_eq!(said, RUSSIAN),
                    decided => assert!(decided.is_ok() && !fails, "{decided:?}"),
                }
                Ok::<_, BackroomError>(lang::locale())
            })
            .await
            .expect("decided");
        assert_eq!(after, "pt_BR", "{action}");
        // The app's approval hook, on its own task, hears of both ends in Ivan's language.
        let ended = if fails {
            ApprovalEventKind::Failed
        } else {
            ApprovalEventKind::Executed
        };
        let mut heard = None;
        for _ in 0..500 {
            let decided = DECIDED.lock().expect("decided").clone();
            heard = decided
                .into_iter()
                .find(|(id, kind, _)| *id == approval && *kind == ended);
            if heard.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(heard.expect("the hook ran").2, "ru", "{action}");
        if !fails {
            let shown = view(&app, &ivan, &format!("approvals/{approval}")).await;
            assert_eq!(shown["result"]["message"], RUSSIAN, "{shown}");
        }
    }
}

/// So does an approved delete: an agent's is in English, approved by someone who reads Russian.
#[laravel::test(app = russian_app)]
async fn an_approved_delete_speaks_its_requesters_language(app: Application) {
    let ivan = person(&app, "ivan@example.com", Some("ru")).await;
    app.scope(async || {
        common::sync_ids(&["m18a_people"]).await?;
        common::insert_rows(
            "m18a_people",
            vec![
                laravel::db::Values::new().set("name", "log"),
                laravel::db::Values::new().set("name", "gone"),
            ],
        )
        .await
    })
    .await
    .expect("rows");
    let gone = common::count_sql(&app, "SELECT id FROM m18a_people WHERE name = 'gone'".to_owned()).await;
    // Ivan's agent, whose hard deletes wait for him.
    let owner = ivan.id;
    let agent = app
        .scope(async move || {
            let token = Token::delegated(owner, "careful").roles(["admin"]);
            backroom::panel().await?.mint(token.mode(AccessMode::Standard)).await
        })
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    let asked = app
        .delete(format!("{API}/resources/guests/records/{gone}"))
        .token(&agent)
        .await;
    asked.assert_status(202);
    let approval = asked.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("/admin/api/v2/approvals/{approval}/approve"))
        .with_cookies_from(&ivan.login)
        .header("x-csrf-token", &ivan.csrf)
        .json(json!({}))
        .await
        .assert_ok();
    let spoke = app
        .scope(async || {
            laravel::db::table("m18a_people")
                .filter(col("name").eq("log"))
                .value::<String>("locale")
                .await
        })
        .await
        .expect("the log");
    assert_eq!(spoke.as_deref(), Some("en"));
}

// --- Boot ----------------------------------------------------------------------------------------

async fn boot_error(panel: BackroomPanel, base: &std::path::Path) -> String {
    common::configure_on(panel, "sqlite::memory:")
        .with_envs([("APP_BASE_PATH", base.to_str().expect("a UTF-8 path"))])
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

/// What `.language` can't offer fails boot and says what to do.
#[laravel::test]
async fn boot_refuses_what_is_no_language() {
    let nowhere = std::path::Path::new("/nowhere");
    let old = r#"{ "locale": "ru", "name": "Русский", "app": { "Shop": "Магазин" } }"#;
    for (language, says) in [
        (old, "backroom:lang:export ru --from"),
        ("pl", "backroom:lang:export pl"),
        ("russian", "isn't a language's code"),
        ("en", "built in"),
    ] {
        let error = boot_error(common::panel().language(language), nowhere).await;
        assert!(error.contains(says), "{language}: {error}");
    }
    let error = boot_error(common::panel().language("ru").language("RU"), nowhere).await;
    assert!(error.contains("registered twice"), "{error}");
    let error = boot_error(common::panel().language("ru").default_locale("de"), nowhere).await;
    assert!(error.contains("default_locale `de`"), "{error}");
}

/// A shipped language boots without a file of the app's, and the check says that none was found: a
/// binary started away from its `lang` directory would otherwise lose the app's words in silence.
#[laravel::test]
async fn a_language_without_the_apps_file_is_reported() {
    let app = common::configure_with(common::panel().language("ru"))
        .with_envs([("APP_BASE_PATH", "/nowhere")])
        .create();
    app.command("backroom:lang:check ru")
        .await
        .assert_successful()
        .assert_output_contains("there is no `/nowhere/lang/ru.json`")
        .assert_output_contains(".translations(laravel::embed!(\"lang\"))");
}

// --- The commands --------------------------------------------------------------------------------

/// The steps the upgrade guide gives for a panel with catalogs in the old format, one of them in a
/// language backroom doesn't ship: the panel boots at every step, and ends with the catalogs' words.
#[laravel::test]
async fn old_catalogs_move_into_laravels_files() {
    let base = tempfile::tempdir().expect("a directory");
    let at = |name: &str| base.path().join(name);
    std::fs::create_dir(at("lang")).expect("lang");
    std::fs::write(at("lang/pl.json"), "{}").expect("an empty file");
    std::fs::write(
        at("old-ru.json"),
        r#"{ "locale": "ru", "name": "Русский", "strings": { "error.not_found": "Пусто." },
             "app": { "Guests": { "label": "Гости", "count": { "one": "гость", "other": "гостей" } } } }"#,
    )
    .expect("the old Russian");
    std::fs::write(
        at("old-pl.json"),
        r#"{ "locale": "pl", "name": "Polski", "strings": { "shell.loading": "Ładowanie {brand}…", "gone.key": "x" },
             "app": { "Guests": "Goście" } }"#,
    )
    .expect("the old Polish");
    let app = || {
        common::configure_with(common::panel().discover(module_path!()).language("ru").language("pl"))
            .with_envs([("APP_BASE_PATH", base.path().to_str().expect("a UTF-8 path"))])
            .create()
    };
    let moving = app();
    for language in ["ru", "pl"] {
        let from = at(&format!("old-{language}.json"));
        moving
            .command(&format!("backroom:lang:export {language} --from {}", from.display()))
            .await
            .assert_successful();
    }
    let read = |name: &str| std::fs::read_to_string(at(name)).expect("written");
    let (ru, pl) = (read("lang/ru.json"), read("lang/pl.json"));
    let json = |text: &str| serde_json::from_str::<Value>(text).expect("JSON");
    assert_eq!(json(&ru)["backroom.error.not_found"], "Пусто.");
    assert_eq!(json(&ru).get("backroom.shell.loading"), None, "backroom ships it");
    assert_eq!(
        json(&ru)[":count guests"],
        json!({ "one": ":count гость", "other": ":count гостей" })
    );
    assert_eq!(json(&pl)["backroom.shell.loading"], "Ładowanie :brand…");
    assert_eq!(json(&pl)["backroom.language.name"], "Polski");
    assert_eq!(json(&pl)["Guests"], "Goście");

    // The files are Laravel's: its own command and ours leave each other's work alone.
    let moved = app();
    let catalog = moved.command("backroom:lang:check ru").await;
    catalog
        .assert_successful()
        .assert_output_contains("`:count guests`: no few, many");
    moved.command("lang:publish pl").await.assert_successful();
    let published = read("lang/pl.json");
    assert_eq!(json(&published)["backroom.language.name"], "Polski");
    moved.command("backroom:lang:export pl").await.assert_successful();
    assert_eq!(read("lang/pl.json"), published, "nothing to add, nothing moved");
    moved.command("backroom:lang:export en").await.assert_exit_code(2);

    // However the language is spelled, its file is the one that is there.
    std::fs::write(at("lang/pt_BR.json"), "{}").expect("an empty file");
    moved.command("backroom:lang:export pt-br").await.assert_successful();
    assert_eq!(json(&read("lang/pt_BR.json"))["Guests"], "");
    let mut files: Vec<_> = std::fs::read_dir(at("lang"))
        .expect("lang")
        .map(|entry| entry.expect("a file").file_name())
        .collect();
    files.sort();
    assert_eq!(files, ["pl.json", "pt_BR.json", "ru.json"]);
}
