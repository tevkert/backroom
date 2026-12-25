//! Record sections keyed per request (`Page::settings_for`, `Page::record_for`): each person reads
//! and edits their own row through one URL, an actor with no key has no section (and no page left
//! empty), a key that isn't one acts as none, a missing row stays "unavailable", the resolved key
//! never leaves the server, and section replies are never stored.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::common;

use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
/// Added to a user's id to name their profile: the resolved key's digits never show up elsewhere.
const OFFSET: i64 = 7_340_000;
const SENTINEL: &str = "73400";

/// The profiles, one per person.
pub mod plain {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m44_profiles")]
    #[derive(Admin)]
    pub struct Profile {
        pub id: i64,
        pub nickname: String,
        pub bio: String,
    }

    #[backroom::resource]
    impl ModelResource for Profile {
        fn options(o: &mut Options<Self>) {
            o.label("My profile").navigation(false);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Profile::id);
            f.field(Profile::nickname);
            f.field(Profile::bio);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["member"], Ops::GET | Ops::UPDATE)
        }
    }
}

use plain::Profile;

/// The person whose resolver answers something that isn't a key.
static WEIRD: AtomicI64 = AtomicI64::new(-1);

/// The actor's own profile: `None` for an actor whose id isn't a person's key.
fn own(ctx: &AdminContext) -> Option<String> {
    let id = ctx.actor.user_key::<i64>()?;
    if id == WEIRD.load(Ordering::SeqCst) {
        return Some("not a key".to_owned());
    }
    Some((id + OFFSET).to_string())
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(concat!(module_path!(), "::plain"))
        .page(Page::settings_for::<Profile>(own))
        // A page with something else on it stays when the section goes.
        .page(
            Page::new("desk", "Desk")
                .record_for::<Profile>(own)
                .section_id("me")
                .record::<Profile>(OFFSET)
                .section_id("house"),
        )
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

struct People {
    ann: i64,
    bob: i64,
    /// A member without a profile row.
    cat: i64,
    weird: i64,
}

async fn seed(app: &Application) -> People {
    let ann = common::user(app, "ann@example.com", "member").await.id;
    let bob = common::user(app, "bob@example.com", "member").await.id;
    let cat = common::user(app, "cat@example.com", "member").await.id;
    let weird = common::user(app, "weird@example.com", "member").await.id;
    WEIRD.store(weird, Ordering::SeqCst);
    let rows = vec![
        Values::new()
            .set("id", ann + OFFSET)
            .set("nickname", "ann")
            .set("bio", "a"),
        Values::new()
            .set("id", bob + OFFSET)
            .set("nickname", "bob")
            .set("bio", "b"),
        Values::new().set("id", OFFSET).set("nickname", "house").set("bio", "h"),
    ];
    app.scope(async || common::insert_rows("m44_profiles", rows).await)
        .await
        .expect("profiles");
    People { ann, bob, cat, weird }
}

async fn person(app: &Application, id: i64) -> String {
    common::token(app, &format!("user:{id}"), ActorKind::Human, &["member"]).await
}

async fn get(app: &Application, raw: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

async fn patch(app: &Application, raw: &str, path: &str, body: Value, version: &str) -> TestResponse {
    app.patch(format!("{API}{path}"))
        .token(raw)
        .json(body)
        .header("if-match", format!("\"{version}\""))
        .await
}

fn page_ids(schema: &Value) -> Vec<String> {
    schema["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| page["id"].as_str().map(str::to_owned))
        .collect()
}

fn sections(schema: &Value, page: &str) -> Vec<String> {
    schema["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["id"] == page)
        .flat_map(|entry| entry["sections"].as_array().cloned().unwrap_or_default())
        .filter_map(|section| section["section"].as_str().map(str::to_owned))
        .collect()
}

/// A reply's text with its trace id blanked (a random hex string may hold any digits).
fn text(reply: &TestResponse) -> String {
    let mut body: Value = serde_json::from_str(&reply.text()).unwrap_or(Value::Null);
    if let Some(error) = body.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    body.to_string()
}

async fn nickname(app: &Application, id: i64) -> String {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM m44_profiles WHERE id = {id} AND nickname = 'edited'"),
    )
    .await
    .to_string()
}

/// Two people read and update their own rows through one URL; a version from one person's reply
/// is stale for the other.
#[laravel::test(app = app)]
async fn each_person_edits_their_own_row_through_one_url(app: Application) {
    let people = seed(&app).await;
    let ann = person(&app, people.ann).await;
    let bob = person(&app, people.bob).await;
    let path = "/pages/profiles/sections/settings";
    let mine = get(&app, &ann, path).await;
    mine.assert_ok();
    assert_eq!(mine.json()["data"]["nickname"], "ann");
    let theirs = get(&app, &bob, path).await;
    theirs.assert_ok();
    assert_eq!(theirs.json()["data"]["nickname"], "bob");

    let ann_version = mine.json()["version"].as_str().expect("version").to_owned();
    patch(&app, &bob, path, json!({ "nickname": "edited" }), &ann_version)
        .await
        .assert_status(409);
    let saved = patch(&app, &ann, path, json!({ "nickname": "edited" }), &ann_version).await;
    saved.assert_ok();
    assert_eq!(saved.json()["data"]["nickname"], "edited");
    assert_eq!(nickname(&app, people.ann + OFFSET).await, "1");
    assert_eq!(nickname(&app, people.bob + OFFSET).await, "0", "bob's row is untouched");
}

/// No key: no section, and no page when nothing else shows on it; its routes are the static
/// `404` with no audit row; MCP doesn't list it. A key that isn't one acts the same.
#[laravel::test(app = app)]
async fn no_key_hides_the_section_and_an_empty_page(app: Application) {
    let people = seed(&app).await;
    let admin_count = common::count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await;
    // A person whose id isn't a users-table key: `user_key` is `None`.
    let bot = common::token(&app, "user:m44-bot", ActorKind::Human, &["admin"]).await;
    let bot_agent = common::agent_of(&app, &bot).await;
    let weird = person(&app, people.weird).await;
    for raw in [&bot, &weird] {
        let schema = get(&app, raw, "/schema").await.json();
        assert!(!page_ids(&schema).contains(&"profiles".to_owned()), "{schema}");
        for path in [
            "/pages/profiles/sections/settings",
            "/pages/profiles/sections/settings/files/bio",
        ] {
            get(&app, raw, path).await.assert_status(404);
        }
        app.patch(format!("{API}/pages/profiles/sections/settings"))
            .token(raw)
            .json(json!({ "nickname": "x" }))
            .header("if-match", "\"v\"")
            .await
            .assert_status(404);
    }
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await,
        admin_count,
        "no audit row"
    );
    // The desk keeps its fixed section; only `me` goes.
    let schema = get(&app, &bot, "/schema").await.json();
    assert_eq!(sections(&schema, "desk"), ["house"]);
    let listed = common::mcp_call(&app, &bot_agent, "pages_list", json!({})).await;
    let ids: Vec<Value> = listed["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|page| page["id"].clone())
        .collect();
    assert!(!ids.contains(&json!("profiles")), "{listed}");
    let desk = common::mcp_call(&app, &bot_agent, "pages_get", json!({ "id": "desk" })).await;
    let names: Vec<Value> = desk["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|section| section["section"].clone())
        .collect();
    assert_eq!(names, [json!("house")], "{desk}");
}

/// A person whose key names no row keeps the section, "unavailable", as a fixed key would.
#[laravel::test(app = app)]
async fn a_key_without_a_row_stays_unavailable(app: Application) {
    let people = seed(&app).await;
    let cat = person(&app, people.cat).await;
    let schema = get(&app, &cat, "/schema").await.json();
    assert_eq!(sections(&schema, "profiles"), ["settings"]);
    get(&app, &cat, "/pages/profiles/sections/settings")
        .await
        .assert_status(404);
}

/// The resolved key appears in no reply (the manifest, a section read or write, MCP), and section
/// replies are never stored.
#[laravel::test(app = app)]
async fn the_key_never_leaves_the_server_and_replies_are_not_stored(app: Application) {
    let people = seed(&app).await;
    let ann = person(&app, people.ann).await;
    let schema = get(&app, &ann, "/schema").await;
    assert!(!schema.text().contains(SENTINEL), "/schema");
    let read = get(&app, &ann, "/pages/profiles/sections/settings").await;
    read.assert_ok();
    assert!(!text(&read).contains(SENTINEL), "{}", read.text());
    assert_eq!(read.header("cache-control"), Some("private, no-store"));
    for header in read.headers().values() {
        assert!(!header.to_str().unwrap_or_default().contains(SENTINEL), "{header:?}");
    }
    let file = get(&app, &ann, "/pages/profiles/sections/settings/files/bio").await;
    assert_eq!(file.header("cache-control"), Some("private, no-store"));
    let version = read.json()["version"].as_str().expect("version").to_owned();
    let saved = patch(
        &app,
        &ann,
        "/pages/profiles/sections/settings",
        json!({ "bio": "new" }),
        &version,
    )
    .await;
    saved.assert_ok();
    assert!(!text(&saved).contains(SENTINEL), "{}", saved.text());

    let agent = app
        .scope(async move || {
            backroom::panel()
                .await?
                .mint(Token::delegated(people.ann, "helper").roles(["member"]))
                .await
        })
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned();
    // A delegated agent edits its owner's profile.
    let got = common::mcp_call(&app, &agent, "pages_get", json!({ "id": "profiles" })).await;
    assert_eq!(got["sections"][0]["data"]["bio"], "new", "{got}");
    assert!(!got.to_string().contains(SENTINEL), "{got}");
    let listed = common::mcp_call(&app, &agent, "pages_list", json!({})).await;
    assert!(!listed.to_string().contains(SENTINEL), "{listed}");
}

/// The same tables under tenancy, for `ctx.tenant_key()`.
pub mod tenants {
    use super::*;

    #[model(table = "m44_profiles")]
    #[derive(Admin)]
    pub struct TeamProfile {
        pub id: i64,
        pub nickname: String,
        pub bio: String,
    }

    #[backroom::resource]
    impl ModelResource for TeamProfile {
        fn options(o: &mut Options<Self>) {
            o.global();
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(TeamProfile::id);
            f.field(TeamProfile::nickname);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    /// Tenancy needs a tenant-bound resource.
    #[model(table = "m44_team_brands")]
    #[derive(Admin)]
    pub struct Brand {
        pub id: i64,
        pub team_id: i64,
        pub name: String,
        pub position: i64,
    }

    #[backroom::resource]
    impl ModelResource for Brand {
        fn options(o: &mut Options<Self>) {
            o.tenant(Brand::team_id);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["bot"], Ops::ALL)
        }
    }

    pub static SEEN: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());

    fn by_team(ctx: &AdminContext) -> Option<String> {
        let key = ctx.tenant_key();
        SEEN.lock().expect("seen").push(key.clone());
        key
    }

    fn app() -> Application {
        common::configure_with(
            BackroomPanel::new("main")
                .admin_roles(["admin"])
                .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
                .discover(module_path!())
                .page(Page::new("team", "Team").record_for::<TeamProfile>(by_team)),
        )
        .create()
    }

    async fn claimed(app: &Application, id: &str, roles: &[&str], claims: Value) -> String {
        use backroom::security::tokens::{self, MintRequest};
        let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
            .actor_id(id)
            .roles(roles.iter().copied())
            .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
        app.scope(async move || tokens::mint_trusted("test", request).await)
            .await
            .expect("minted")
            .secret
            .expose()
            .to_owned()
    }

    /// A bound actor's tenant key is its claim's, as text; an exempt actor has none.
    #[laravel::test(app = app)]
    async fn the_tenant_key_is_a_bound_actors_tenant(app: Application) {
        let rows = vec![Values::new().set("id", 7).set("nickname", "seven").set("bio", "")];
        app.scope(async || common::insert_rows("m44_profiles", rows).await)
            .await
            .expect("profile");
        let bound = claimed(&app, "agent:m44-bound", &["bot"], json!({ "team_id": 7 })).await;
        let exempt = claimed(&app, "agent:m44-exempt", &["platform", "bot"], json!({ "team_id": 7 })).await;
        SEEN.lock().expect("seen").clear();
        let read = get(&app, &bound, "/pages/team/sections/record-1").await;
        read.assert_ok();
        assert_eq!(read.json()["data"]["nickname"], "seven");
        get(&app, &exempt, "/pages/team/sections/record-1")
            .await
            .assert_status(404);
        let seen = SEEN.lock().expect("seen").clone();
        assert!(seen.contains(&Some("7".to_owned())), "{seen:?}");
        assert!(seen.contains(&None), "{seen:?}");
    }
}
