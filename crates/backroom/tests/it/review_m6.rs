//! Manifest presentation hints, the sign-out URL, the waiting-approvals count, and how often token use is recorded.

use crate::common;

use crate::common::{token, user};
use backroom::ActorKind;
use laravel::testing::prelude::*;

#[laravel::test(app = common::create)]
async fn resources_carry_their_icon_and_title_field(app: Application) {
    let admin = token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let schema = app.get("/api/admin/v2/schema").token(&admin).await;
    schema.assert_ok();
    let articles = schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "articles")
        .cloned()
        .expect("articles");
    assert_eq!(articles["icon"], "file-text");
    assert_eq!(articles["title_field"], "title");
}

fn with_logout() -> Application {
    common::configure_with(common::panel().logout_path("/logout")).create()
}

#[laravel::test(app = with_logout)]
async fn the_shell_bootstrap_names_the_sign_out_url(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let shell = app.get("/admin").acting_as(&admin).await;
    shell.assert_ok();
    assert!(shell.text().contains(r#""logoutUrl":"/logout""#), "{}", shell.text());
}

#[laravel::test(app = common::create)]
async fn without_a_logout_path_the_bootstrap_has_none(app: Application) {
    let admin = user(&app, "admin@example.com", "admin").await;
    let shell = app.get("/admin").acting_as(&admin).await;
    assert!(shell.text().contains(r#""logoutUrl":null"#), "{}", shell.text());
}

async fn request_publish(app: &Application, agent: &str, id: i64) {
    app.post("/api/admin/v2/resources/articles/actions/publish")
        .token(agent)
        .json(json!({ "target_ids": [id.to_string()] }))
        .await
        .assert_status(202);
}

async fn waiting(app: &Application, token: &str) -> serde_json::Value {
    let response = app.get("/api/admin/v2/approvals/waiting").token(token).await;
    response.assert_ok();
    response.json()["count"].clone()
}

#[laravel::test(app = common::create)]
async fn the_waiting_count_is_what_the_caller_can_decide(app: Application) {
    let draft = common::article(&app, "Draft", "draft").await;
    let other = common::article(&app, "Other", "draft").await;
    let agent = token(&app, "agent:moderator", ActorKind::Agent, &["moderator"]).await;
    request_publish(&app, &agent, draft.id).await;
    request_publish(&app, &agent, other.id).await;

    let approver = token(&app, "user:approver", ActorKind::Human, &["admin"]).await;
    let admin_agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    assert_eq!(waiting(&app, &approver).await, 2);
    assert_eq!(
        waiting(&app, &agent).await,
        0,
        "the requester can't decide its own requests"
    );
    assert_eq!(waiting(&app, &admin_agent).await, 0, "agents never decide");

    app.travel_to(laravel::now().timestamp() + jiff::SignedDuration::from_hours(2));
    assert_eq!(waiting(&app, &approver).await, 0, "expired requests are not waiting");
}

async fn last_used(app: &Application, raw: &str) -> Option<laravel::time::Timestamp> {
    let raw = raw.to_owned();
    app.scope(async move || {
        let actor = backroom::security::tokens::authenticate(
            &laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel"),
            &raw,
        )
        .await?;
        let id = actor.token_id.expect("a token actor");
        Ok::<_, backroom::BackroomError>(
            backroom::security::tokens::find(&id)
                .await?
                .expect("token")
                .last_used_at,
        )
    })
    .await
    .expect("authenticated")
}

#[laravel::test(app = common::create)]
async fn token_use_is_recorded_at_most_once_a_minute(app: Application) {
    let raw = token(&app, "agent:reader", ActorKind::Agent, &["moderator"]).await;
    let first = last_used(&app, &raw).await.expect("recorded on first use");

    app.travel_to(first + jiff::SignedDuration::from_secs(30));
    assert_eq!(
        last_used(&app, &raw).await,
        Some(first),
        "a use within a minute writes nothing"
    );

    let later = first + jiff::SignedDuration::from_secs(61);
    app.travel_to(later);
    assert_eq!(
        last_used(&app, &raw).await,
        Some(later),
        "a use after a minute is recorded"
    );
}

struct Notes {
    store: backroom::ModelStore<common::Article>,
    title: &'static str,
}

fn notes_fields() -> Vec<backroom::FieldDef> {
    use backroom::{FieldDef, FieldType};
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("internal_notes", FieldType::Text)
            .nullable()
            .read_roles(["admin"]),
    ]
}

impl backroom::Resource for Notes {
    type Store = backroom::ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        "Notes"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some(self.title)
    }
    fn fields(&self) -> Vec<backroom::FieldDef> {
        notes_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(
        &'a self,
        _ctx: &'a backroom::AdminContext,
        _op: backroom::Op,
    ) -> futures::future::BoxFuture<'a, Result<backroom::Access, backroom::BackroomError>> {
        Box::pin(async { Ok(backroom::Access::Allow) })
    }
}

fn notes(title: &'static str) -> Notes {
    Notes {
        store: backroom::ModelStore::read_only(notes_fields()),
        title,
    }
}

fn with_notes() -> Application {
    common::configure_with(common::panel().resource(notes("internal_notes"))).create()
}

#[laravel::test(app = with_notes)]
async fn a_title_field_the_caller_cannot_read_is_not_named(app: Application) {
    let title_of = async |raw: &str| {
        let schema = app.get("/api/admin/v2/schema").token(raw).await.json();
        schema["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .find(|resource| resource["slug"] == "notes")
            .expect("notes")["title_field"]
            .clone()
    };
    let admin = token(&app, "user:a", ActorKind::Human, &["admin"]).await;
    let reader = token(&app, "agent:r", ActorKind::Agent, &["moderator"]).await;
    assert_eq!(title_of(&admin).await, "internal_notes");
    assert_eq!(title_of(&reader).await, serde_json::Value::Null);
}

#[laravel::test]
async fn an_undeclared_title_field_fails_at_boot() {
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(backroom::BackroomPanel::new("typo").resource(notes("tittle")));
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("tittle"), "{error}");
}

#[laravel::test(app = common::create)]
async fn a_human_never_counts_their_own_request_as_waiting(app: Application) {
    let draft = common::article(&app, "Draft", "draft").await;
    let requester = token(&app, "user:requester", ActorKind::Human, &["admin"]).await;
    request_publish(&app, &requester, draft.id).await;
    let colleague = token(&app, "user:colleague", ActorKind::Human, &["admin"]).await;
    assert_eq!(waiting(&app, &requester).await, 0);
    assert_eq!(waiting(&app, &colleague).await, 1);
}
