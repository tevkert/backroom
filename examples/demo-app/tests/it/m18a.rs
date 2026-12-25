//! The demo's i18n: Russian is registered and complete, Mia's `users.locale` picks
//! it for her shell, the catalog is served from its hashed URL, and the API keeps answering in
//! English with the keys the panel translates.

use laravel::testing::prelude::*;
use serde_json::Value;

async fn user(app: &Application, email: &'static str) -> app::models::User {
    app.scope(async move || {
        app::models::User::query()
            .filter(app::models::User::email.eq(email))
            .first()
            .await
    })
    .await
    .expect("query")
    .expect("seeded user")
}

/// The inline bootstrap object of a shell response.
fn bootstrap(html: &str) -> Value {
    let start = html.find("id=\"backroom-bootstrap\">").expect("bootstrap") + "id=\"backroom-bootstrap\">".len();
    let end = start + html[start..].find("</script>").expect("bootstrap end");
    serde_json::from_str(&html[start..end]).expect("bootstrap JSON")
}

/// The Russian catalog as the browser gets it: the demo's `lang/ru.json` over backroom's Russian.
/// The SPA's tests read a copy, `ui/test/fixtures/catalog.ru.json`, which
/// [`the_spas_copy_of_the_catalog_is_what_the_demo_serves`] keeps the same.
pub(crate) async fn catalog(app: &Application) -> Value {
    let mia = user(app, "mia@example.com").await;
    let shell = app.get("/admin").acting_as(&mia).await;
    let url = bootstrap(&shell.text())["catalogUrl"]
        .as_str()
        .expect("catalogUrl")
        .to_owned();
    let served = app.get(&url).await;
    served.assert_ok();
    served.json()
}

#[laravel::test(app = crate::common::create)]
async fn the_spas_copy_of_the_catalog_is_what_the_demo_serves(app: Application) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/test/fixtures/catalog.ru.json");
    let served = serde_json::to_string_pretty(&catalog(&app).await).expect("JSON") + "\n";
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::write(path, &served).expect("written");
    }
    assert!(
        std::fs::read_to_string(path).is_ok_and(|copy| copy == served),
        "{path} is out of date: run this test with UPDATE_GOLDEN=1"
    );
}

/// The hosted demo runs without the `lang` directory beside it, so the program holds the texts.
#[tokio::test]
async fn a_binary_alone_speaks_russian() {
    let elsewhere = tempfile::tempdir().expect("a directory");
    let app = crate::common::configure().for_testing(elsewhere.path()).create();
    app.command("backroom:lang:check ru --strict").await.assert_exit_code(0);
    let message = app
        .scope(async || {
            laravel::lang::set_locale("ru");
            laravel::lang::get!("The :attribute field format is invalid.", attribute = "email")
        })
        .await;
    assert_eq!(message, "Поле email имеет неверный формат.");
}

#[laravel::test(app = crate::common::create)]
async fn the_russian_catalog_is_complete(app: Application) {
    let report = app.command("backroom:lang:check ru --strict").await;
    report.assert_exit_code(0);
    // Laravel's own messages are in the same file: its command finds none to add to a copy.
    let base = tempfile::tempdir().expect("a directory");
    std::fs::create_dir(base.path().join("lang")).expect("lang");
    let copy = base.path().join("lang/ru.json");
    std::fs::write(&copy, include_str!("../../lang/ru.json")).expect("the copy");
    let at_copy = crate::common::configure()
        .with_envs([("APP_BASE_PATH", base.path().to_str().expect("a UTF-8 path"))])
        .create();
    at_copy.command("lang:publish ru").await.assert_successful();
    assert_eq!(
        std::fs::read_to_string(&copy).expect("the copy"),
        include_str!("../../lang/ru.json")
    );
    let file: std::collections::BTreeMap<String, Value> =
        serde_json::from_str(include_str!("../../lang/ru.json")).expect("ru.json parses");
    assert_eq!(
        file["The :attribute field is required."],
        "Поле :attribute нужно заполнить."
    );
    for (text, translation) in &file {
        let forms = translation
            .as_object()
            .map_or_else(|| vec![translation], |forms| forms.values().collect());
        assert!(
            forms
                .iter()
                .all(|form| form.as_str().is_some_and(|form| !form.is_empty())),
            "`{text}` has no Russian"
        );
    }
    let ru = catalog(&app).await;
    assert_eq!(ru["locale"], "ru");
    // A resource label carries Russian count forms.
    let products = &ru["app"]["Products"];
    for category in ["one", "few", "many", "other"] {
        assert!(
            products["count"][category].is_string(),
            "Products has no `{category}` count form"
        );
    }
}

#[laravel::test(app = crate::common::create)]
async fn mias_language_picks_russian_and_the_catalog_is_served(app: Application) {
    let mia = user(&app, "mia@example.com").await;
    let shell = app.get("/admin").acting_as(&mia).await;
    shell.assert_ok().assert_see("<html lang=\"ru\">");
    let boot = bootstrap(&shell.text());
    assert_eq!(boot["locale"], "ru");
    let names: Vec<&str> = boot["locales"]
        .as_array()
        .expect("locales")
        .iter()
        .filter_map(|entry| entry["locale"].as_str())
        .collect();
    assert_eq!(names, ["en", "ru"]);
    let url = boot["catalogUrl"].as_str().expect("catalogUrl").to_owned();
    let served = app.get(&url).await;
    served
        .assert_ok()
        .assert_header("cache-control", "public, max-age=31536000, immutable");
    assert_eq!(served.json()["name"], "Русский");

    // Ada has no `locale`: English (no catalog to fetch).
    let ada = user(&app, "admin@example.com").await;
    let shell = app.get("/admin").acting_as(&ada).header("accept-language", "de").await;
    shell.assert_ok().assert_see("<html lang=\"en\">");
    assert!(bootstrap(&shell.text())["catalogUrl"].is_null());
}

#[laravel::test(app = crate::common::create)]
async fn a_validation_error_answers_in_english_with_keys_the_catalog_translates(app: Application) {
    // The locale doesn't change what the API answers: an admin's token.
    let raw = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(backroom::Token::human(1).role("admin"))
                .await
        })
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned();
    let ru = catalog(&app).await;
    let response = app
        .post("/api/admin/v2/resources/tags")
        .token(&raw)
        .json(serde_json::json!({ "name": "x".repeat(41) }))
        .await;
    response.assert_status(422);
    let body: Value = response.json();
    let error = &body["error"];
    // The server always speaks English; the key is what the SPA looks up.
    assert_eq!(error["message"], "The given data was invalid.", "{body}");
    assert_eq!(error["key"], "error.validation_failed");
    let mut keyed = 0;
    for entries in error["field_keys"].as_object().into_iter().flat_map(|map| map.values()) {
        for entry in entries
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| !entry.is_null())
        {
            let key = entry["key"].as_str().expect("key");
            assert!(
                ru["strings"][key].is_string() || ru["strings"][key].is_object(),
                "the catalog has no `{key}`"
            );
            keyed += 1;
        }
    }
    assert!(keyed > 0, "{body}");
}
