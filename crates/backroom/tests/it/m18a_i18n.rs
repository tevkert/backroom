//! Catalogs, their route, the shell's language, `POST /locale`, and the locale order.

use crate::common;

use backroom::prelude::*;
use laravel::db::values;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RU: &str = r#"{
  "backroom.shell.loading": "Загрузка :brand…",
  "backroom.rule.max_length": "Не больше :count символов.",
  "Test Ops": "Тест-опс"
}"#;

const PT: &str = r#"{ "backroom.language.name": "Português" }"#;

#[model(table = "m18a_people")]
#[derive(Admin)]
pub struct Reader {
    pub id: i64,
    pub name: String,
    pub locale: Option<String>,
}

#[backroom::resource]
impl ModelResource for Reader {
    fn actions() -> Actions<Self> {
        actions![whoami, whoami_later, whoami_approved, explode]
    }
}

/// Says the language its context resolved.
#[backroom::action(read_only, roles("admin"), standalone(Reader))]
async fn whoami(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(ctx.locale().to_owned()))
}

/// `whoami`, queued: its body runs on a worker.
#[backroom::action(mutating, roles("admin"), queued, standalone(Reader))]
async fn whoami_later(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(ctx.locale().to_owned()))
}

/// `whoami`, after another admin approves it.
#[backroom::action(read_only, roles("admin"), approval(by("admin")), standalone(Reader))]
async fn whoami_approved(ctx: &AdminContext) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(ctx.locale().to_owned()))
}

/// A queued run that fails with a kernel error, so its stored error is keyed.
#[backroom::action(mutating, roles("admin"), queued, standalone(Reader))]
async fn explode() -> backroom::Result<ActionResponse> {
    Err(BackroomError::NotFound)
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .language("ru")
            .language("pt")
            .translations(common::lang(&[("pt.json", PT), ("ru.json", RU)]))
            .locale_from(Reader::locale),
    )
    .create()
}

/// A logged-in admin, with a person row in `locale`.
async fn login(app: &Application, email: &str, locale: Option<&str>) -> TestResponse {
    let user = common::user(app, email, "admin").await;
    let (id, locale) = (user.id, locale.map(str::to_owned));
    app.scope(async move || {
        laravel::db::table("m18a_people")
            .insert(values! { id: id, name: "p", locale: locale })
            .await
    })
    .await
    .expect("person");
    let login = app.post(format!("/test-login/{}", user.id)).await;
    login.assert_ok();
    login
}

/// The shell's bootstrap object.
fn bootstrap(shell: &TestResponse) -> Value {
    common::bootstrap_of(&shell.text())
}

fn catalog_url(app_bootstrap: &Value) -> String {
    app_bootstrap["catalogUrl"].as_str().expect("a catalog URL").to_owned()
}

/// A catalog is served by locale and hash, immutable, with no session cookie, and ahead of
/// the SPA's catch-all; anything else is `404`.
#[laravel::test(app = app)]
async fn the_catalog_route_serves_registered_files_immutably(app: Application) {
    let login = login(&app, "ru@example.com", Some("ru")).await;
    let shell = app.get("/admin").with_cookies_from(&login).await;
    shell.assert_ok();
    let url = catalog_url(&bootstrap(&shell));
    assert!(url.starts_with("/admin/lang/ru.") && url.ends_with(".json"), "{url}");

    let served = app.get(&url).await;
    served
        .assert_ok()
        .assert_header("cache-control", "public, max-age=31536000, immutable")
        .assert_header("content-type", "application/json; charset=utf-8");
    let catalog = served.json();
    assert_eq!(
        (&catalog["locale"], &catalog["name"]),
        (&json!("ru"), &json!("Русский"))
    );
    assert_eq!(catalog["strings"]["rule.max_length"], "Не больше {count} символов.");
    assert_eq!(catalog["app"], json!({ "Test Ops": "Тест-опс" }));
    assert!(
        served.header("set-cookie").is_none(),
        "no session: {:?}",
        served.header("set-cookie")
    );
    // With the session's cookies, still no `Set-Cookie` (outside the `web` group).
    let cookied = app.get(&url).with_cookies_from(&login).await;
    cookied.assert_ok();
    assert!(cookied.header("set-cookie").is_none());

    let hash = url.trim_start_matches("/admin/lang/ru.").trim_end_matches(".json");
    assert_eq!(hash.len(), 16);
    for missing in [
        format!("/admin/lang/ru.{}.json", "0".repeat(16)),
        format!("/admin/lang/en.{hash}.json"),
        "/admin/lang/ru.json".to_owned(),
        "/admin/lang/de.0000000000000000.json".to_owned(),
    ] {
        app.get(&missing).with_cookies_from(&login).await.assert_status(404);
    }
}

/// The shell is personalized and never stored; it names the language, the menu, the
/// catalog and the spinner's label in that language.
#[laravel::test(app = app)]
async fn the_shell_carries_the_language(app: Application) {
    let login = login(&app, "ru@example.com", Some("ru")).await;
    let shell = app.get("/admin/resources/readers").with_cookies_from(&login).await;
    shell.assert_ok().assert_header("cache-control", "private, no-store");
    let boot = bootstrap(&shell);
    assert_eq!(boot["locale"], "ru");
    assert_eq!(
        boot["locales"],
        json!([
            { "locale": "en", "name": "English" },
            { "locale": "ru", "name": "Русский" },
            { "locale": "pt", "name": "Português" },
        ])
    );
    assert_eq!(boot["loadingLabel"], "Загрузка Тест-опс…");
    if std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("dist/app/app.js")
        .exists()
    {
        assert!(shell.text().contains("<html lang=\"ru\">"), "the built shell's lang");
        assert!(
            shell.text().contains("<title>Тест-опс</title>"),
            "the brand in the tab title"
        );
    }

    // A viewer in English gets no catalog to fetch, and the English label.
    let english = login_in(&app, "en@example.com", None, None).await;
    let boot = bootstrap(&english);
    assert_eq!(boot["locale"], "en");
    assert!(boot.get("catalogUrl").is_none_or(Value::is_null), "{boot}");
    assert_eq!(boot["loadingLabel"], "Loading Test Ops…");
}

/// The shell for a new admin with a person row in `locale`, sending `accept_language`.
async fn login_in(app: &Application, email: &str, locale: Option<&str>, accept_language: Option<&str>) -> TestResponse {
    let login = login(app, email, locale).await;
    let mut request = app.get("/admin").with_cookies_from(&login);
    if let Some(header) = accept_language {
        request = request.header("accept-language", header);
    }
    let shell = request.await;
    shell.assert_ok();
    shell
}

/// The viewer's choice, then the app's per-user value, then `Accept-Language`, then the
/// default.
#[laravel::test(app = app)]
async fn the_locale_order_is_choice_user_browser_default(app: Application) {
    // The per-user value beats the browser.
    let shell = login_in(&app, "a@example.com", Some("ru"), Some("pt")).await;
    assert_eq!(bootstrap(&shell)["locale"], "ru");
    // An unregistered per-user value falls through to the browser (q and subtags).
    let shell = login_in(&app, "b@example.com", Some("de"), Some("de;q=1, PT-br;q=0.8, ru;q=0.5")).await;
    assert_eq!(bootstrap(&shell)["locale"], "pt");
    // `q=0` excludes; nothing left is the default.
    let shell = login_in(&app, "c@example.com", None, Some("ru;q=0")).await;
    assert_eq!(bootstrap(&shell)["locale"], "en");

    // The viewer's choice beats the per-user value.
    let login = login(&app, "d@example.com", Some("ru")).await;
    let csrf = csrf(&app, &login).await;
    let chosen = app
        .post("/admin/api/v2/locale")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "locale": "pt" }))
        .await;
    chosen.assert_status(204);
    let shell = app
        .get("/admin")
        .with_cookies_from(&login)
        .with_cookies_from(&chosen)
        .await;
    assert_eq!(bootstrap(&shell)["locale"], "pt");
}

async fn csrf(app: &Application, login: &TestResponse) -> String {
    let schema = app.get("/admin/api/v2/schema").with_cookies_from(login).await;
    schema.assert_ok();
    schema.cookie("XSRF-TOKEN").expect("the XSRF-TOKEN cookie")
}

/// `POST /locale` validates, sets a year-long `Lax`, `HttpOnly` cookie on the panel's path,
/// and `null` clears it.
#[laravel::test(app = app)]
async fn post_locale_sets_and_clears_the_cookie(app: Application) {
    let login = login(&app, "ru@example.com", None).await;
    let csrf = csrf(&app, &login).await;
    let post = |body: Value| {
        app.post("/admin/api/v2/locale")
            .with_cookies_from(&login)
            .header("x-csrf-token", &csrf)
            .json(body)
    };
    let set = post(json!({ "locale": "RU" })).await;
    set.assert_status(204);
    let cookie = set
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("backroom_locale="))
        .expect("the locale cookie")
        .to_owned();
    for attribute in ["Path=/admin", "HttpOnly", "SameSite=Lax", "Max-Age=31536000"] {
        assert!(cookie.contains(attribute), "{attribute}: {cookie}");
    }

    let refused = post(json!({ "locale": "de" })).await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["error"]["field_keys"]["locale"][0]["key"],
        "rule.locale_unknown"
    );
    post(json!({ "locale": 3 })).await.assert_status(422);

    let cleared = post(json!({ "locale": null })).await;
    cleared.assert_status(204);
    let removal = cleared
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("backroom_locale="))
        .expect("the removal")
        .to_owned();
    assert!(removal.contains("Path=/admin"), "{removal}");
    assert!(
        removal.contains("Max-Age=0") || removal.contains("Expires="),
        "{removal}"
    );
}

/// The route is the session API's alone: a bearer token is refused there, and the bearer
/// API has no such route; a cross-site session request without the XSRF token is refused.
#[laravel::test(app = app)]
async fn post_locale_is_session_only_and_forgery_protected(app: Application) {
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    app.post("/admin/api/v2/locale")
        .token(&token)
        .json(json!({ "locale": "ru" }))
        .await
        .assert_status(401);
    app.post("/api/admin/v2/locale")
        .token(&token)
        .json(json!({ "locale": "ru" }))
        .await
        .assert_status(404);

    let login = login(&app, "ru@example.com", None).await;
    // The test client says `same-origin` unless told otherwise; a forged request is cross-site.
    let forged = app
        .post("/admin/api/v2/locale")
        .with_cookies_from(&login)
        .header("sec-fetch-site", "cross-site")
        .json(json!({ "locale": "ru" }))
        .await;
    assert_eq!(forged.status(), 403, "{}", forged.text());
    assert_eq!(forged.header("x-csrf-error"), Some("token-mismatch"));
    assert!(
        forged
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .all(|value| !value.starts_with("backroom_locale=")),
        "no locale cookie on a forged request"
    );
}

/// `AdminContext::locale` is the person's language on the web, and `en` for a bearer token.
#[laravel::test(app = app)]
async fn the_context_locale_is_the_persons_and_en_for_tokens(app: Application) {
    let login = login(&app, "ru@example.com", Some("ru")).await;
    let csrf = csrf(&app, &login).await;
    let ran = app
        .post("/admin/api/v2/resources/readers/actions/whoami")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "input": {} }))
        .await;
    ran.assert_ok();
    assert_eq!(ran.json()["message"], "ru");

    let token = common::token(&app, "user:99", ActorKind::Human, &["admin"]).await;
    let ran = app
        .post("/api/admin/v2/resources/readers/actions/whoami")
        .token(&token)
        .header("accept-language", "ru")
        .json(json!({ "input": {} }))
        .await;
    ran.assert_ok();
    assert_eq!(ran.json()["message"], "en");
}

/// A queued run's body and an approved request run in the requester's language, not the
/// worker's or the approver's.
#[laravel::test(app = app)]
async fn deferred_bodies_keep_the_requesters_locale(app: Application) {
    let login = login(&app, "ru@example.com", Some("ru")).await;
    let csrf = csrf(&app, &login).await;
    let queued = app
        .post("/admin/api/v2/resources/readers/actions/whoami_later")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "input": {} }))
        .await;
    queued.assert_status(202);
    let run_id = queued.json()["run_id"].as_str().expect("a run").to_owned();
    let run = app
        .get(format!("/admin/api/v2/runs/{run_id}"))
        .with_cookies_from(&login)
        .await
        .json()["data"]
        .clone();
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["message"], "ru", "{run}");

    let requested = app
        .post("/admin/api/v2/resources/readers/actions/whoami_approved")
        .with_cookies_from(&login)
        .header("x-csrf-token", &csrf)
        .json(json!({ "input": {} }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();
    let approver = common::token(&app, "user:99", ActorKind::Human, &["admin"]).await;
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await
        .assert_ok();
    let view = app
        .get(format!("/admin/api/v2/approvals/{approval}"))
        .with_cookies_from(&login)
        .await
        .json()["data"]
        .clone();
    assert_eq!(view["result"]["message"], "ru", "{view}");
}

/// A malformed language file fails boot, named with its entry.
#[laravel::test]
async fn a_malformed_language_file_fails_boot() {
    let files = common::lang(&[("ru.json", r#"{ "Shop": { "one": "Магазин" } }"#)]);
    let error = common::configure_on(common::panel().language("ru").translations(files), "sqlite::memory:")
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("ru.json") && error.contains("`Shop`") && error.contains("`other`"),
        "{error}"
    );
}

const API: &str = "/api/admin/v2";

/// A run's stored error keeps its key; the entitled requester reads both, another viewer
/// reads `run.error.failed` with no params; the requester's notice title is keyed clauses with the
/// action's label as app text.
#[laravel::test(app = app)]
async fn run_errors_and_kernel_notices_keep_their_keys(app: Application) {
    let requester = common::token(&app, "user:7", ActorKind::Human, &["admin"]).await;
    let response = app
        .post(format!("{API}/resources/readers/actions/explode"))
        .token(&requester)
        .json(json!({ "input": {} }))
        .await;
    response.assert_status(202);
    let run_id = response.json()["run_id"].as_str().expect("a run").to_owned();

    let own = app.get(format!("{API}/runs/{run_id}")).token(&requester).await.json()["data"].clone();
    assert_eq!(own["status"], "failed", "{own}");
    assert_eq!(
        own["error"],
        json!({ "code": "not_found", "message": "Not found.", "key": "error.not_found", "params": {} })
    );

    let other = common::token(&app, "user:8", ActorKind::Human, &["admin"]).await;
    let seen = app.get(format!("{API}/runs/{run_id}")).token(&other).await.json()["data"].clone();
    assert_eq!(
        seen["error"],
        json!({ "code": "not_found", "message": "It failed when it ran.", "key": "run.error.failed" }),
        "the key says no more than the English: {seen}"
    );

    let notices = app.get(format!("{API}/notifications")).token(&requester).await.json();
    let notice = &notices["data"][0];
    assert_eq!(notice["title"], "Explode failed: 0 done");
    assert_eq!(
        notice["title_i18n"],
        json!([{ "key": "notice.kernel.run_failed", "params": { "label": { "app": "Explode" }, "count": 0 } }])
    );
    assert_eq!(notice["body_i18n"], Value::Null);
}

/// An app's notice has no keyed wording.
#[laravel::test(app = app)]
async fn app_notices_have_no_keys(app: Application) {
    app.scope(async || {
        backroom::notify::Notice::new("Checkout is closed.")
            .to_user(7)
            .send()
            .await
    })
    .await
    .expect("sent");
    let reader = common::token(&app, "user:7", ActorKind::Human, &["admin"]).await;
    let notices = app.get(format!("{API}/notifications")).token(&reader).await.json();
    assert_eq!(notices["data"][0]["title"], "Checkout is closed.");
    assert_eq!(notices["data"][0]["title_i18n"], Value::Null);
}

/// `lang:export` writes a language's file with every text of the panel, the same bytes each time;
/// `--from` brings translations and `--out` names the file.
#[laravel::test(app = app)]
async fn lang_export_writes_every_key_and_the_panels_texts(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let directory = tempfile::tempdir().expect("a directory");
    let out = directory.path().join("de.json");
    let export = format!("backroom:lang:export de --out {}", out.display());
    app.command(&export).await.assert_successful();
    let text = std::fs::read_to_string(&out).expect("written");
    let written: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(written["backroom.shell.loading"], "Loading :brand…");
    assert_eq!(
        written["backroom.rule.locale_unknown"],
        "Choose one of the panel's languages."
    );
    assert_eq!(written["Test Ops"], "", "the brand, to translate");
    assert_eq!(
        written[":count readers"],
        json!({ "one": "", "other": "" }),
        "German needs `one` and `other`"
    );
    app.command(&export).await.assert_successful();
    assert_eq!(
        std::fs::read_to_string(&out).expect("written"),
        text,
        "nothing more to add"
    );

    // Into a file with some of it translated: `--from` fills in, and what is there stays.
    let from = directory.path().join("from.json");
    std::fs::write(&from, r#"{ "Test Ops": "Test-Betrieb", "Readers": "Leser" }"#).expect("the source");
    std::fs::write(&out, r#"{ "Readers": "Lesende", "Test Ops": "" }"#).expect("the file");
    app.command(&format!("{export} --from {}", from.display()))
        .await
        .assert_successful();
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&out).expect("written")).expect("JSON");
    assert_eq!(
        (&written["Readers"], &written["Test Ops"]),
        (&json!("Lesende"), &json!("Test-Betrieb"))
    );

    app.command("backroom:lang:export en").await.assert_exit_code(2);
    app.command("backroom:lang:export nope!").await.assert_exit_code(2);
}

/// `lang:check` reports each language's coverage, fails with `--strict` while anything is missing,
/// and passes it once every text has its translation.
#[laravel::test(app = app)]
async fn lang_check_reports_coverage_and_exits_as_documented(app: Application) {
    use laravel::testing::MakesConsoleRequests;

    let report = app.command("backroom:lang:check").await;
    report
        .assert_successful()
        .assert_output_contains("ru:")
        .assert_output_contains("pt:")
        .assert_output_contains("missing panel texts")
        .assert_output_contains("declared texts with no translation");
    app.command("backroom:lang:check ru --strict").await.assert_exit_code(1);
    app.command("backroom:lang:check xx").await.assert_exit_code(2);

    let directory = tempfile::tempdir().expect("a directory");
    let out = directory.path().join("ru.json");
    app.command(&format!("backroom:lang:export ru --out {}", out.display()))
        .await
        .assert_successful();
    let translated = std::fs::read_to_string(&out)
        .expect("written")
        .replace("\"\"", "\":count слово\"");
    let complete = common::configure_with(
        common::panel()
            .discover(module_path!())
            .language("ru")
            // The export left out the brand, which this file translates.
            .translations(common::lang(&[("ru.json", RU)]))
            .translations(common::lang(&[("ru.json", &translated)]))
            .locale_from(Reader::locale),
    )
    .create();
    let report = complete.command("backroom:lang:check ru --strict").await;
    report.assert_successful().assert_output_contains("ru:\n  complete");
}
