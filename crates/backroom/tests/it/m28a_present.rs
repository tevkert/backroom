//! Image URLs, the new displays, cell
//! hints, links and badges on computed and via fields, `read_only_on_update`, collapsible panels,
//! and derived fields in an aside.

use crate::common;

use crate::common::token;
use backroom::inspect::{inspect, parse_actor, render};
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};

use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m28a_teams")]
#[derive(Admin)]
pub struct Team {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Team {
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m28a_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub image: String,
    pub size: i64,
    pub views: i64,
    pub seen_at: Option<Timestamp>,
    pub stock: i64,
    pub code: String,
    pub note: Option<String>,
    pub site: Option<String>,
    pub payload: Option<String>,
    pub status: String,
    pub number: String,
    pub secret_note: Option<String>,
    pub team_id: Option<i64>,
    #[belongs_to]
    pub team: BelongsTo<Option<Team>>,
}

fn search(_: &AdminContext, item: Picked<'_, Item>) -> Option<Link> {
    Some(Link::external(format!(
        "https://search.example.com/?q={}",
        item.get(Item::name)?
    )))
}

fn secret(_: &AdminContext, item: Picked<'_, Item>) -> Option<Link> {
    Some(Link::external(format!(
        "https://vault.example.com/{}",
        item.get(Item::secret_note)??
    )))
}

fn team(_: &AdminContext, item: Picked<'_, Item>) -> Option<Link> {
    Some(Link::external(format!(
        "https://teams.example.com/{}",
        item.get(Item::team_id)??
    )))
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::name);
        f.field(Item::size).bytes();
        f.field(Item::views).compact();
        f.field(Item::seen_at).relative();
        f.field(Item::stock).progress(100.0);
        f.field(Item::note).truncate(60);
        f.field(Item::site).url().link_label("Visit");
        f.field(Item::payload).code().code_lang("json");
        f.field(Item::status).badge([("open", Tone::Positive)]);
        f.field(Item::number).read_only_on_update();
        f.field(Item::secret_note).read_roles(["admin"]);
        f.computed("secret_shout", (Item::secret_note,), |(note,): (Option<String>,)| {
            note.unwrap_or_default().to_uppercase()
        })
        .read_roles(["admin"])
        .link(secret, Item::secret_note);
        // No read roles of its own: reading `secret_note` already gates it, link and all.
        f.computed("quiet_shout", (Item::secret_note,), |(note,): (Option<String>,)| {
            note.unwrap_or_default().to_lowercase()
        })
        .link(secret, Item::secret_note);
        f.via("team_name", Item::team_id, Team::name)
            .badge([("Red", Tone::Critical)])
            .link(team, Item::team_id);
        f.panel("Shipping", |f| {
            f.field(Item::code).copyable();
        })
        .collapsible();
        f.panel("Side", |f| {
            f.field(Item::image).image_url();
            f.computed("shout", (Item::name,), |(name,): (String,)| name.to_uppercase())
                .badge([("A", Tone::Info)])
                .link(search, Item::name);
            // An explicit opt-out survives the aside.
            f.computed("whisper", (Item::name,), |(name,): (String,)| name.to_lowercase())
                .except_on_forms();
            f.via("team_label", Item::team_id, Team::name).hide_on_update();
        })
        .aside();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["viewer"], Ops::LIST | Ops::GET)
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn items(app: &Application, raw: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(raw).await;
    schema.assert_ok();
    schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == "items")
        .cloned()
        .unwrap_or_else(|| panic!("items in {}", schema.json()))
}

fn admin_of<'a>(resource: &'a Value, name: &str) -> &'a Value {
    &resource["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["x-admin"]["name"] == name)
        .unwrap_or_else(|| panic!("{name} in {resource}"))["x-admin"]
}

fn body(number: &str) -> Value {
    json!({
        "name": "Anvil",
        "image": "https://img.example.com/a.png",
        "size": 1_500_000,
        "views": 12_300,
        "stock": 40,
        "code": "A-1",
        "status": "open",
        "number": number,
    })
}

#[laravel::test(app = app)]
async fn displays_and_hints_are_published_in_x_admin(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let items = items(&app, &admin).await;
    let display = |name: &str| admin_of(&items, name)["display"].clone();
    let hints = |name: &str| admin_of(&items, name)["hints"].clone();
    assert_eq!(display("image"), json!({ "type": "image_url" }));
    assert_eq!(display("size"), json!({ "type": "bytes" }));
    assert_eq!(display("views"), json!({ "type": "compact" }));
    assert_eq!(display("seen_at"), json!({ "type": "relative" }));
    assert_eq!(display("stock"), json!({ "type": "progress", "max": 100.0 }));
    assert_eq!(hints("code"), json!({ "copyable": true }));
    assert_eq!(hints("note"), json!({ "truncate": 60 }));
    assert_eq!(display("site"), json!({ "type": "url" }));
    assert_eq!(hints("site"), json!({ "link_label": "Visit" }));
    assert_eq!(hints("payload"), json!({ "code_lang": "json" }));
    assert!(hints("name").is_null(), "no hints, no key");
    for (name, value) in [("status", "open"), ("shout", "A"), ("team_name", "Red")] {
        assert_eq!(display(name)["type"], "badge", "{name}");
        assert_eq!(display(name)["tones"][0][0], value, "{name}");
    }
    assert_eq!(admin_of(&items, "shout")["link"], true);
    assert_eq!(admin_of(&items, "team_name")["link"], true);
}

#[laravel::test(app = app)]
async fn read_only_on_update_is_written_on_create_only(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let items = items(&app, &admin).await;
    let number = admin_of(&items, "number");
    assert_eq!(number["writable_on_create"], true);
    assert_eq!(number["writable_on_update"], false);

    let created = app
        .post(format!("{API}/resources/items"))
        .token(&admin)
        .json(body("N-1"))
        .await;
    assert_eq!(created.status(), 201, "{}", created.json());
    let id = created.json()["data"]["id"].clone();
    assert_eq!(created.json()["data"]["number"], "N-1");
    let renumbered = app
        .patch(format!("{API}/resources/items/records/{id}"))
        .token(&admin)
        .json(json!({ "number": "N-2" }))
        .await;
    assert_eq!(renumbered.status(), 403, "{}", renumbered.json());
    let renamed = app
        .patch(format!("{API}/resources/items/records/{id}"))
        .token(&admin)
        .json(json!({ "name": "Bolt" }))
        .await;
    assert_eq!(renamed.status(), 200, "{}", renamed.json());

    // MCP: the update tool leaves the field out, and a call that sends it anyway
    // changes nothing.
    let tools = common::mcp_tools(&app, &admin_agent).await;
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("no tool {name}"))
            .clone()
    };
    let properties = |name: &str| tool(name)["inputSchema"]["properties"].clone();
    assert!(
        properties("items_create").get("number").is_some(),
        "{}",
        tool("items_create")
    );
    assert!(
        properties("items_update").get("number").is_none(),
        "{}",
        tool("items_update")
    );
    assert!(properties("items_update").get("name").is_some());
    let refused = common::mcp_call(&app, &admin_agent, "items_update", json!({ "id": id, "number": "N-3" })).await;
    assert!(
        refused.to_string().contains("number"),
        "the refusal names the field: {refused}"
    );
    let stored = app
        .get(format!("{API}/resources/items/records/{id}"))
        .token(&admin)
        .await
        .json();
    assert_eq!(stored["data"]["number"], "N-1", "{refused}");
}

#[laravel::test(app = app)]
async fn collapsible_panels_and_derived_fields_in_an_aside(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let items = items(&app, &admin).await;
    let shipping = items["layout"]["panels"]
        .as_array()
        .expect("panels")
        .iter()
        .find(|panel| panel["name"] == "Shipping")
        .cloned()
        .expect("Shipping");
    assert_eq!(shipping["collapsible"], true);
    assert_eq!(shipping["collapsed"], false);

    let shout = admin_of(&items, "shout");
    assert_eq!(shout["panel"], "Side");
    assert!(
        shout.get("hide_on_update").is_none(),
        "an aside shows it on the edit form"
    );
    assert_eq!(shout["hide_on_create"], true, "never on create");
    assert_eq!(shout["writable_on_update"], false);
    let secret = admin_of(&items, "secret_shout");
    assert_eq!(secret["hide_on_update"], true, "outside an aside, as before");
    for name in ["whisper", "team_label"] {
        assert_eq!(
            admin_of(&items, name)["hide_on_update"],
            true,
            "{name}: an explicit opt-out wins over the aside"
        );
    }
}

/// `inspect` says a panel is collapsible, as it says one starts collapsed.
#[laravel::test(app = app)]
async fn inspect_says_a_panel_is_collapsible(app: Application) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = app
        .scope(async move || inspect(&runtime, "items", parse_actor("human:admin").expect("actor")).await)
        .await
        .expect("report");
    let text = render(&report);
    assert!(text.contains("  panel Shipping (collapsible): code\n"), "{text}");
}

#[laravel::test(app = app)]
async fn computed_and_via_links_follow_the_read_gates(app: Application) {
    let admin = token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let viewer = token(&app, "user:2", ActorKind::Human, &["viewer"]).await;
    let id = app
        .scope(async || {
            common::insert_rows("m28a_teams", vec![Values::new().set("name", "Red")]).await?;
            let team = laravel::db::table("m28a_teams").max::<i64>("id").await?.unwrap_or(1);
            common::insert_rows(
                "m28a_items",
                vec![
                    Values::new()
                        .set("name", "anvil")
                        .set("image", "/demo/a.png")
                        .set("size", 1)
                        .set("views", 1)
                        .set("stock", 1)
                        .set("code", "A")
                        .set("status", "open")
                        .set("number", "N")
                        .set("secret_note", "s1")
                        .set("team_id", team),
                ],
            )
            .await?;
            laravel::db::table("m28a_items").max::<i64>("id").await
        })
        .await
        .expect("rows")
        .expect("an item");

    let page = |raw: String| {
        let app = &app;
        async move {
            let response = app.get(format!("{API}/resources/items")).token(&raw).await;
            response.assert_ok();
            response.json()["links"][id.to_string()].clone()
        }
    };
    let by_admin = page(admin).await;
    assert_eq!(by_admin["shout"]["href"], "https://search.example.com/?q=anvil");
    assert_eq!(by_admin["secret_shout"]["href"], "https://vault.example.com/s1");
    assert_eq!(by_admin["quiet_shout"]["href"], "https://vault.example.com/s1");
    assert!(
        by_admin["team_name"]["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("https://teams.example.com/")),
        "{by_admin}"
    );

    let by_viewer = page(viewer).await;
    assert_eq!(by_viewer["shout"]["href"], "https://search.example.com/?q=anvil");
    assert!(
        by_viewer["secret_shout"].is_null(),
        "a column the viewer can't read: no link ({by_viewer})"
    );
    assert!(
        by_viewer["quiet_shout"].is_null(),
        "a computed field the viewer can't read (it reads `secret_note`): no link ({by_viewer})"
    );
    assert!(
        by_viewer["team_name"].is_null(),
        "the viewer can't read teams, so the via field and its link are unavailable ({by_viewer})"
    );
}
