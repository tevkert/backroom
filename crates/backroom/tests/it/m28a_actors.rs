//! Actor keys. One exact decoder for
//! `default_actor_key`, `stamp_actor_on_create`, `stamp_actor_on_save` and `View::owned`; a keyless
//! actor gets `NULL` on an `Option` column and a `403` otherwise, an undecodable key a `403`.

use crate::common;

use crate::common::token;
use backroom::prelude::*;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;

const API: &str = "/api/admin/v2";

#[model(table = "m28a_claims")]
#[derive(Admin)]
pub struct Claim {
    pub id: i64,
    pub title: String,
    pub created_by: i64,
    pub updated_by: Option<i64>,
    pub assignee: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Claim {
    fn fields(f: &mut Fields<Self>) {
        f.field(Claim::created_by).stamp_actor_on_create();
        f.field(Claim::updated_by).stamp_actor_on_save();
        f.field(Claim::assignee).default_actor_key();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["sync"], Ops::ALL)
    }

    fn views() -> Views<Self> {
        views![View::owned("mine", "Mine", Claim::assignee).agent()]
    }
}

#[model(table = "m28a_members")]
#[derive(Admin)]
pub struct Member {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Member {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["sync"], Ops::ALL)
    }
}

/// Each actor-key builder on a foreign key whose target is a resource (its
/// field becomes a relation at boot).
#[model(table = "m28a_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub opened_by: i64,
    pub touched_by: Option<i64>,
    pub owner_id: Option<i64>,
    #[belongs_to(foreign_key = "opened_by")]
    pub opener: BelongsTo<Member>,
    #[belongs_to(foreign_key = "touched_by")]
    pub toucher: BelongsTo<Option<Member>>,
    #[belongs_to(foreign_key = "owner_id")]
    pub owner: BelongsTo<Option<Member>>,
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::opened_by).stamp_actor_on_create();
        f.field(Ticket::touched_by).stamp_actor_on_save();
        f.field(Ticket::owner_id).default_actor_key();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["sync"], Ops::ALL)
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn create(app: &Application, raw: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}/resources/claims")).token(raw).json(body).await
}

async fn update(app: &Application, raw: &str, id: &Value, body: Value) -> laravel::testing::TestResponse {
    app.patch(format!("{API}/resources/claims/records/{id}"))
        .token(raw)
        .json(body)
        .await
}

#[laravel::test(app = app)]
async fn stamps_and_defaults_take_the_actors_key(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;

    let made = create(&app, &raw, json!({ "title": "One" })).await;
    assert_eq!(made.status(), 201, "{}", made.json());
    let data = made.json()["data"].clone();
    assert_eq!(data["created_by"], ada.id);
    assert_eq!(data["updated_by"], ada.id);
    assert_eq!(data["assignee"], ada.id, "the default when the write leaves it out");

    let chosen = create(&app, &raw, json!({ "title": "Two", "assignee": 77 })).await;
    assert_eq!(chosen.status(), 201, "{}", chosen.json());
    assert_eq!(
        chosen.json()["data"]["assignee"],
        77,
        "a default the caller may replace"
    );

    // A client value for a stamped column.
    let stamped = create(&app, &raw, json!({ "title": "Three", "created_by": 5 })).await;
    assert_eq!(stamped.status(), 403, "{}", stamped.json());
}

#[laravel::test(app = app)]
async fn a_delegated_agent_stamps_its_owners_key(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let secret = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(ada.id, "helper").roles(["admin"]))
                .await
        })
        .await
        .expect("minted")
        .secret;
    let made = create(&app, secret.expose(), json!({ "title": "Delegated" })).await;
    assert_eq!(made.status(), 201, "{}", made.json());
    assert_eq!(made.json()["data"]["created_by"], ada.id);
    assert_eq!(made.json()["data"]["assignee"], ada.id);
}

/// Rows 9 and 9a.
#[laravel::test(app = app)]
async fn keyless_actors_get_null_or_a_403_and_undecodable_keys_a_403(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let human = token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let service = token(&app, "service:sync", ActorKind::Service, &["sync"]).await;
    let odd = token(&app, "user:not-a-number", ActorKind::Human, &["admin"]).await;

    let keyless = create(&app, &service, json!({ "title": "Bot" })).await;
    assert_eq!(
        keyless.status(),
        403,
        "`created_by` isn't an Option: {}",
        keyless.json()
    );
    assert_eq!(keyless.json()["error"]["key"], "refusal.no_actor_key");
    let odd_create = create(&app, &odd, json!({ "title": "Odd" })).await;
    assert_eq!(
        odd_create.status(),
        403,
        "an undecodable key on the plain `created_by`: {}",
        odd_create.json()
    );
    assert_eq!(odd_create.json()["error"]["key"], "refusal.no_actor_key");

    let id = create(&app, &human, json!({ "title": "Mine" })).await.json()["data"]["id"].clone();
    let touched = update(&app, &service, &id, json!({ "title": "Synced" })).await;
    assert_eq!(touched.status(), 200, "{}", touched.json());
    assert_eq!(
        touched.json()["data"]["updated_by"],
        Value::Null,
        "an Option column takes NULL"
    );
    assert_eq!(touched.json()["data"]["created_by"], ada.id, "stamped on create only");

    let undecodable = update(&app, &odd, &id, json!({ "title": "Odd" })).await;
    assert_eq!(
        undecodable.status(),
        403,
        "a key that doesn't decode is refused, also on an Option column: {}",
        undecodable.json()
    );
    assert_eq!(undecodable.json()["error"]["key"], "refusal.no_actor_key");
    let unchanged = app
        .get(format!("{API}/resources/claims/records/{id}"))
        .token(&human)
        .await
        .json();
    assert_eq!(
        unchanged["data"]["title"], "Synced",
        "the refused write changed nothing"
    );
}

#[laravel::test(app = app)]
async fn an_owned_view_shows_the_viewers_rows_and_none_without_a_key(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let bob = common::user(&app, "bob@example.com", "admin").await;
    let ada_raw = token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let bob_raw = token(&app, &format!("user:{}", bob.id), ActorKind::Human, &["admin"]).await;
    let service = token(&app, "service:sync", ActorKind::Service, &["sync"]).await;
    for title in ["A1", "A2"] {
        create(&app, &ada_raw, json!({ "title": title }))
            .await
            .assert_status(201);
    }
    create(&app, &bob_raw, json!({ "title": "B1" }))
        .await
        .assert_status(201);
    create(&app, &ada_raw, json!({ "title": "Nobody's", "assignee": null }))
        .await
        .assert_status(201);

    let titles = |raw: String| {
        let app = &app;
        async move {
            let response = app
                .get(format!("{API}/resources/claims?view=mine&sort=id"))
                .token(&raw)
                .await;
            response.assert_ok();
            response.json()["data"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["title"].as_str().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(titles(ada_raw.clone()).await, ["A1", "A2"]);
    assert_eq!(titles(bob_raw).await, ["B1"]);
    assert!(
        titles(service.clone()).await.is_empty(),
        "no key: no rows, never every row (nor the NULL-owner row)"
    );

    let schema = app.get(format!("{API}/schema")).token(&service).await.json();
    let claims = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "claims")
        .cloned()
        .expect("claims");
    assert_eq!(claims["views"][0]["name"], "mine", "the view stays listed");
    assert_eq!(claims["views"][0]["per_viewer"], true);

    let text = app.command("backroom:inspect claims --kind human --role admin").await;
    text.assert_successful();
    assert!(text.output().contains("— per viewer"), "{}", text.output());
}

#[laravel::test(app = app)]
async fn actor_keys_stamp_foreign_keys_to_a_resource(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    let raw = token(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let made = app
        .post(format!("{API}/resources/tickets"))
        .token(&raw)
        .json(json!({ "title": "Leak" }))
        .await;
    assert_eq!(made.status(), 201, "{}", made.json());
    let data = made.json()["data"].clone();
    for column in ["opened_by", "touched_by", "owner_id"] {
        assert_eq!(data[column], ada.id, "{column}");
    }
}

/// Agents read that an actor-key field is set for them.
#[laravel::test(app = app)]
async fn actor_key_fields_say_they_are_set_automatically(app: Application) {
    let raw = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let raw_agent = common::agent_of(&app, &raw).await;
    let tools = common::mcp_tools(&app, &raw_agent).await;
    let create = tools
        .iter()
        .find(|tool| tool["name"] == "claims_create")
        .expect("claims_create")["inputSchema"]["properties"]
        .clone();
    assert_eq!(
        create["assignee"]["description"], "Set automatically when omitted.",
        "{create}"
    );
    let schema = app.get(format!("{API}/schema")).token(&raw).await.json();
    let claims = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "claims")
        .expect("claims")
        .clone();
    let field = |name: &str| {
        claims["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .expect("field")
            .clone()
    };
    for name in ["created_by", "updated_by"] {
        assert_eq!(field(name)["description"], "Set automatically.", "{name}");
    }
}
