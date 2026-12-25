//! Boot checks: server values and rules fail fast, naming the resource, the field, and the
//! fix.

use crate::common;

use backroom::Rule;
use backroom::prelude::*;
use backroom::schema::ServerValue;
use laravel::testing::prelude::*;

/// A hand-written resource over the common `articles` table with the given fields.
struct Bad {
    fields: Vec<FieldDef>,
    store: ModelStore<common::Article>,
}

impl Resource for Bad {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "bad"
    }
    fn label(&self) -> &'static str {
        "Bad"
    }
    fn plural_label(&self) -> &'static str {
        "Bad"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("title")
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

fn id() -> FieldDef {
    FieldDef::new("id", FieldType::Integer).read_only()
}

async fn boot_error(fields: Vec<FieldDef>) -> String {
    let resource = Bad {
        store: ModelStore::read_only(fields.clone()),
        fields,
    };
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(BackroomPanel::new("boot").resource(resource));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn slug(source: &str) -> FieldDef {
    {
        let mut field_def = FieldDef::new("title", FieldType::String);
        field_def.server = Some(ServerValue::SlugFrom {
            source: source.to_owned(),
            ascii: false,
        });
        field_def
    }
}

#[laravel::test]
async fn generated_slugs_need_a_source_their_readers_can_read() {
    let narrower = boot_error(vec![
        id(),
        slug("status"),
        FieldDef::new("status", FieldType::String).read_roles(["admin"]),
    ])
    .await;
    assert!(
        narrower.contains("field `title`") && narrower.contains("`status`"),
        "{narrower}"
    );

    let unknown = boot_error(vec![id(), slug("nowhere")]).await;
    assert!(unknown.contains("isn't a field"), "{unknown}");

    let redacted = boot_error(vec![
        id(),
        slug("status"),
        FieldDef::new("status", FieldType::String).redact_in_audit(),
    ])
    .await;
    assert!(redacted.contains("readable text source"), "{redacted}");

    let not_text = boot_error(vec![
        id(),
        {
            let mut field_def = FieldDef::new("related_id", FieldType::Integer);
            field_def.server = Some(ServerValue::SlugFrom {
                source: "status".into(),
                ascii: false,
            });
            field_def
        },
        FieldDef::new("title", FieldType::String),
        FieldDef::new("status", FieldType::String),
    ])
    .await;
    assert!(not_text.contains("text field"), "{not_text}");

    let covered = boot_error(vec![
        id(),
        slug("status"),
        FieldDef::new("status", FieldType::String).human_only(),
    ])
    .await;
    assert!(
        covered.contains("read"),
        "a slug agents read needs a source they read: {covered}"
    );
}

#[laravel::test]
async fn stamps_and_defaults_are_checked() {
    let written = boot_error(vec![
        id(),
        {
            let mut field_def = FieldDef::new("status", FieldType::String).write_roles(["admin"]);
            field_def.server = Some(ServerValue::SetOnSave);
            field_def
        },
        FieldDef::new("title", FieldType::String),
    ])
    .await;
    assert!(written.contains("stamped fields aren't written by actors"), "{written}");

    let both = boot_error(vec![
        id(),
        {
            let mut field_def = FieldDef::new("status", FieldType::String).default_value("draft");
            field_def.server = Some(ServerValue::SetOnCreate);
            field_def
        },
        FieldDef::new("title", FieldType::String),
    ])
    .await;
    assert!(both.contains("`default` and `set_on_create`"), "{both}");

    let unfit = boot_error(vec![
        id(),
        FieldDef::new("status", FieldType::String)
            .rule(Rule::max_length(3))
            .default_value("published"),
        FieldDef::new("title", FieldType::String),
    ])
    .await;
    assert!(unfit.contains("its default doesn't fit"), "{unfit}");

    let hidden = boot_error(vec![
        id(),
        FieldDef::new("title", FieldType::String)
            .hide_from_list()
            .hide_on_detail()
            .hide_on_create()
            .hide_on_update(),
    ])
    .await;
    assert!(hidden.contains("the title field can't be `.hidden()`"), "{hidden}");
}

#[laravel::test]
async fn rules_are_checked() {
    let title = || FieldDef::new("title", FieldType::String);
    let broken = boot_error(vec![id(), title().rule(Rule::pattern("(", "Bad."))]).await;
    assert!(broken.contains("doesn't compile"), "{broken}");
    let silent = boot_error(vec![id(), title().rule(Rule::pattern("a", ""))]).await;
    assert!(silent.contains("1 to 200 characters"), "{silent}");
    let number_url = boot_error(vec![
        id(),
        title(),
        FieldDef::new("related_id", FieldType::Integer).rule(Rule::url()),
    ])
    .await;
    assert!(number_url.contains("`url` goes on text fields"), "{number_url}");
    let upper = boot_error(vec![id(), title().rule(Rule::url_schemes(["HTTPS"]))]).await;
    assert!(upper.contains("lowercase schemes"), "{upper}");
    let within = boot_error(vec![
        id(),
        title().rule(Rule::UniqueWithin {
            columns: vec!["status".into()],
            index: None,
            across_tenants: false,
        }),
        FieldDef::new("status", FieldType::String).read_roles(["admin"]),
    ])
    .await;
    assert!(within.contains("readable by the same actors"), "{within}");
    let reverse = boot_error(vec![
        id(),
        title().read_roles(["admin"]).rule(Rule::UniqueWithin {
            columns: vec!["status".into()],
            index: None,
            across_tenants: false,
        }),
        FieldDef::new("status", FieldType::String),
    ])
    .await;
    assert!(
        reverse.contains("readable by the same actors"),
        "co-readable both ways: {reverse}"
    );
    let flag = boot_error(vec![
        id(),
        title(),
        FieldDef::new("status", FieldType::Bool).rule(Rule::unique()),
    ])
    .await;
    assert!(flag.contains("boolean"), "{flag}");
}

fn fixture(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../ui/test/fixtures/{name}"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

/// The SPA's slug preview (`ui/src/lib/slug.ts`) and laravel-rust's `Str::slug` read the same
/// table; the jsdom suite checks the other side.
#[test]
fn slugs_match_the_shared_fixture() {
    use laravel::str::Str;

    for pair in fixture("slugs.json").as_array().expect("pairs") {
        let (input, expected) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
        assert_eq!(input.slug(), expected, "{input:?}");
    }
}

/// Portable patterns read the same in Rust `regex` and JavaScript `RegExp(.., 'u')`; the jsdom
/// suite runs the same table.
#[test]
fn portable_patterns_match_the_shared_fixture() {
    for case in fixture("patterns.json").as_array().expect("cases") {
        let source = case["source"].as_str().unwrap();
        assert!(backroom::schema::rules::is_portable(source), "{source}");
        let regex = regex::Regex::new(source).expect("compiles");
        for text in case["accept"].as_array().unwrap() {
            assert!(regex.is_match(text.as_str().unwrap()), "{source} accepts {text}");
        }
        for text in case["reject"].as_array().unwrap() {
            assert!(!regex.is_match(text.as_str().unwrap()), "{source} rejects {text}");
        }
    }
}
