//! Field links and nav links: the
//! `links` sidecar on list and get responses, built from the state row for readable fields that
//! survive the `fields=` trim; record targets checked under the viewer's scoped `Get`; list
//! targets through the filter validator; panicking builders and unsafe URLs give no link; MCP
//! results carry `links`; the manifest marks linked fields and lists `nav` per role, for people
//! only; nav links fail boot when they are unsafe, unlabelled, or use an unknown icon.

use crate::common;

use backroom::NavLink;
use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";

#[model(table = "m15_tickets")]
#[derive(Admin)]
pub struct Ticket {
    pub id: i64,
    pub title: String,
    pub team: String,
    pub parent: Option<i64>,
    pub site: String,
    pub secret: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

fn storefront(_: &AdminContext, ticket: Picked<'_, Ticket>) -> Option<Link> {
    let title = ticket.get(Ticket::title)?;
    match title.as_str() {
        "boom" => panic!("a builder bug"),
        "evil" => Some(Link::external("javascript:alert(1)")),
        "plain" => Some(Link::external("http://shop.example.com/plain")),
        _ => Some(Link::external(format!("https://shop.example.com/t/{title}"))),
    }
}

fn team_list(_: &AdminContext, ticket: Picked<'_, Ticket>) -> Option<Link> {
    Some(Link::list::<Ticket>(field(Ticket::team).eq(ticket.get(Ticket::team)?)))
}

fn parent_record(_: &AdminContext, ticket: Picked<'_, Ticket>) -> Option<Link> {
    Some(Link::record::<Ticket>(ticket.get(Ticket::parent)??))
}

/// A path link; it reads only its declared columns (`title` would leak into `/leak`).
fn site_path(_: &AdminContext, ticket: Picked<'_, Ticket>) -> Option<Link> {
    if ticket.get(Ticket::title).is_some() || ticket.get(Ticket::id).is_some() {
        return Some(Link::path("/leak"));
    }
    let site = ticket.get(Ticket::site)?;
    let team = ticket.get(Ticket::team)?;
    Some(Link::path(format!("/site/{team}/{site}")))
}

fn vault(_: &AdminContext, ticket: Picked<'_, Ticket>) -> Option<Link> {
    Some(Link::external(format!(
        "https://vault.example.com/{}",
        ticket.get(Ticket::secret)?
    )))
}

#[backroom::resource]
impl ModelResource for Ticket {
    fn fields(f: &mut Fields<Self>) {
        f.field(Ticket::id);
        f.field(Ticket::title).link(storefront, Ticket::title);
        f.field(Ticket::team).filterable(true).link(team_list, Ticket::team);
        f.field(Ticket::parent).link(parent_record, Ticket::parent);
        f.field(Ticket::site).link(site_path, (Ticket::site, Ticket::team));
        f.field(Ticket::secret)
            .read_roles(["admin"])
            .human_only()
            .link(vault, Ticket::secret);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .scope(["ops"], Ops::READ, field(Ticket::team).eq("ops"))
            .scope(["viewer"], Ops::GET, field(Ticket::team).eq("ops"))
    }
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .nav(
            NavLink::list::<Ticket>("Ops tickets", field(Ticket::team).eq("ops"))
                .group("Support")
                .icon("clock"),
        )
        .nav(
            NavLink::external("backroom docs", "https://docs.rs/backroom")
                .group("Help")
                .icon("book-open"),
        )
        .nav(NavLink::path("Horizon", "/horizon").roles(["admin"]))
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn ticket(app: &Application, title: &str, team: &str, parent: Option<i64>) -> i64 {
    let (title, team) = (title.to_owned(), team.to_owned());
    app.scope(async move || {
        create!(Ticket {
            title: title.as_str(),
            team: team.as_str(),
            parent: parent,
            site: "s1",
            secret: "k1",
        })
        .await
    })
    .await
    .expect("ticket created")
    .id
}

async fn get_json(app: &Application, raw: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(raw).await;
    response.assert_ok();
    response.json()
}

async fn human(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:{role}-person"), ActorKind::Human, &[role]).await
}

fn spa(path: &str) -> Value {
    json!({ "href": format!("/admin{path}"), "external": false, "spa": path })
}

#[laravel::test]
async fn list_and_get_carry_each_kind_of_link() {
    let app = app();
    let alpha = ticket(&app, "alpha", "ops", None).await;
    let beta = ticket(&app, "beta", "sales", Some(alpha)).await;
    let boom = ticket(&app, "boom", "ops", None).await;
    let evil = ticket(&app, "evil", "ops", None).await;
    let plain = ticket(&app, "plain", "ops", None).await;
    let admin = human(&app, "admin").await;

    let page = get_json(&app, &admin, "/resources/tickets?per_page=50").await;
    let links = &page["links"];
    assert_eq!(
        links[alpha.to_string()]["title"],
        json!({ "href": "https://shop.example.com/t/alpha", "external": true, "spa": null })
    );
    assert_eq!(
        links[alpha.to_string()]["team"],
        spa("/resources/tickets?filter[team][eq]=ops"),
        "the web path is prepended once"
    );
    assert_eq!(
        links[alpha.to_string()]["site"],
        json!({ "href": "/site/ops/s1", "external": false, "spa": null }),
        "a path link sees exactly its declared columns"
    );
    assert_eq!(
        links[alpha.to_string()]["secret"],
        json!({ "href": "https://vault.example.com/k1", "external": true, "spa": null })
    );
    assert!(links[alpha.to_string()].get("parent").is_none(), "no parent, no link");
    assert_eq!(
        links[beta.to_string()]["parent"],
        spa(&format!("/resources/tickets/records/{alpha}"))
    );
    assert!(
        links[boom.to_string()].get("title").is_none(),
        "a panicking builder gives no link"
    );
    assert!(
        links[boom.to_string()].get("team").is_some(),
        "the panic spoils only its own link"
    );
    assert!(
        links[evil.to_string()].get("title").is_none(),
        "an unsafe URL is dropped"
    );
    assert_eq!(
        links[plain.to_string()]["title"]["href"],
        "http://shop.example.com/plain",
        "field links may use http"
    );

    let record = get_json(&app, &admin, &format!("/resources/tickets/records/{beta}")).await;
    assert_eq!(
        record["links"][beta.to_string()]["parent"],
        spa(&format!("/resources/tickets/records/{alpha}"))
    );
    assert_eq!(
        record["links"][beta.to_string()]["team"],
        spa("/resources/tickets?filter[team][eq]=sales")
    );
}

#[laravel::test]
async fn links_follow_what_the_viewer_may_see() {
    let app = app();
    let sales = ticket(&app, "sales-root", "sales", None).await;
    let root = ticket(&app, "ops-root", "ops", None).await;
    let child = ticket(&app, "child", "ops", Some(sales)).await;
    let sibling = ticket(&app, "sibling", "ops", Some(root)).await;

    let ops = human(&app, "ops").await;
    let page = get_json(&app, &ops, "/resources/tickets?per_page=50").await;
    let links = &page["links"];
    assert!(
        links[child.to_string()].get("parent").is_none(),
        "a record outside the viewer's Get scope gives no link: {links}"
    );
    assert_eq!(
        links[sibling.to_string()]["parent"],
        spa(&format!("/resources/tickets/records/{root}"))
    );
    assert!(
        links[root.to_string()].get("secret").is_none(),
        "an unreadable field has no link"
    );
    assert!(
        links[root.to_string()].get("team").is_some(),
        "ops may list and filter by team"
    );

    let admin = human(&app, "admin").await;
    let page = get_json(&app, &admin, "/resources/tickets?per_page=50").await;
    assert_eq!(
        page["links"][child.to_string()]["parent"],
        spa(&format!("/resources/tickets/records/{sales}"))
    );

    // A viewer may get records but not list them: list links fail its filter validator.
    let viewer = human(&app, "viewer").await;
    let record = get_json(&app, &viewer, &format!("/resources/tickets/records/{root}")).await;
    let links = &record["links"][root.to_string()];
    assert!(links.get("title").is_some(), "{record}");
    assert!(
        links.get("team").is_none(),
        "a list link the viewer can't open is dropped: {record}"
    );
}

#[laravel::test]
async fn the_fields_trim_drops_links_of_fields_left_out() {
    let app = app();
    let id = ticket(&app, "alpha", "ops", None).await;
    let admin = human(&app, "admin").await;

    let page = get_json(&app, &admin, "/resources/tickets?fields=team").await;
    let links = page["links"][id.to_string()].as_object().expect("links").clone();
    let mut names: Vec<&str> = links.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["team", "title"],
        "the title survives the trim, and its link with it"
    );

    let record = get_json(&app, &admin, &format!("/resources/tickets/records/{id}?fields=site")).await;
    let links = record["links"][id.to_string()].as_object().expect("links").clone();
    let mut names: Vec<&str> = links.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["site", "title"]);
}

#[laravel::test]
async fn only_resources_with_links_carry_the_sidecar() {
    let app = app();
    common::article(&app, "Hello", "draft").await;
    let admin = human(&app, "admin").await;
    let page = get_json(&app, &admin, "/resources/articles").await;
    assert!(page.get("links").is_none(), "{page}");
    let page = get_json(&app, &admin, "/resources/tickets").await;
    assert_eq!(page["links"], json!({}), "a resource with links always says so");
}

#[laravel::test]
async fn mcp_results_carry_links() {
    let app = app();
    let id = ticket(&app, "alpha", "ops", None).await;
    let agent = common::token(&app, "bot", ActorKind::Agent, &["admin"]).await;
    let tools = common::mcp_tools(&app, &agent).await;
    let list_tool = tools
        .iter()
        .find(|tool| tool["name"] == "tickets_list")
        .expect("tickets_list");
    assert!(
        list_tool["description"].as_str().unwrap().contains("links"),
        "{list_tool}"
    );
    let list = common::mcp_call(&app, &agent, "tickets_list", json!({})).await;
    assert_eq!(
        list["links"][id.to_string()]["title"]["href"],
        "https://shop.example.com/t/alpha"
    );
    assert!(
        list["links"][id.to_string()].get("secret").is_none(),
        "the agent can't read the secret, so it gets no link"
    );
    let record = common::mcp_call(&app, &agent, "tickets_get", json!({ "id": id.to_string() })).await;
    assert_eq!(
        record["links"][id.to_string()]["team"],
        spa("/resources/tickets?filter[team][eq]=ops")
    );
}

#[laravel::test]
async fn the_manifest_marks_linked_fields_and_lists_nav_per_role() {
    let app = app();
    let admin = human(&app, "admin").await;
    let schema = get_json(&app, &admin, "/schema").await;
    let tickets = schema["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|res| res["slug"] == "tickets")
        .expect("tickets");
    let field = |name: &str| {
        tickets["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .unwrap_or_else(|| panic!("{name}"))
            .clone()
    };
    assert_eq!(field("title")["x-admin"]["link"], true);
    assert!(field("id")["x-admin"].get("link").is_none());
    assert_eq!(
        schema["nav"],
        json!([
            {
                "key": "0", "label": "Ops tickets", "group": "Support", "icon": "clock",
                "href": "/admin/resources/tickets?filter[team][eq]=ops", "external": false,
                "spa": "/resources/tickets?filter[team][eq]=ops", "new_tab": false
            },
            {
                "key": "1", "label": "backroom docs", "group": "Help", "icon": "book-open",
                "href": "https://docs.rs/backroom", "external": true, "spa": null, "new_tab": true
            },
            { "key": "2", "label": "Horizon", "group": null, "icon": null, "href": "/horizon", "external": false, "spa": null, "new_tab": false }
        ])
    );

    let ops = human(&app, "ops").await;
    let labels = |schema: &Value| -> Vec<String> {
        schema["nav"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        labels(&get_json(&app, &ops, "/schema").await),
        ["Ops tickets", "backroom docs"]
    );
    let viewer = human(&app, "viewer").await;
    assert_eq!(
        labels(&get_json(&app, &viewer, "/schema").await),
        ["backroom docs"],
        "a list link the viewer can't open is left out"
    );
    let agent = common::token(&app, "bot", ActorKind::Agent, &["admin"]).await;
    assert_eq!(
        get_json(&app, &agent, "/schema").await["nav"],
        json!([]),
        "the sidebar is for people"
    );
}

async fn boot_error(panel: BackroomPanel) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn bare() -> BackroomPanel {
    BackroomPanel::new("nav")
        .admin_roles(["admin"])
        .discover(module_path!())
}

#[laravel::test]
async fn nav_links_fail_boot_when_unsafe_unlabelled_or_unknown() {
    let error = boot_error(bare().nav(NavLink::external("Bad", "javascript:alert(1)"))).await;
    assert!(
        error.contains("nav link `Bad`") && error.contains("http or https"),
        "{error}"
    );
    let error = boot_error(bare().nav(NavLink::external("Bad", "ftp://example.com"))).await;
    assert!(error.contains("nav link `Bad`"), "{error}");
    let error = boot_error(bare().nav(NavLink::path("Bad", "horizon"))).await;
    assert!(error.contains("nav link `Bad`") && error.contains("path"), "{error}");
    let error = boot_error(bare().nav(NavLink::external("", "https://example.com"))).await;
    assert!(error.contains("1 to 40 characters"), "{error}");
    let error = boot_error(bare().nav(NavLink::external("x".repeat(41), "https://example.com"))).await;
    assert!(error.contains("1 to 40 characters"), "{error}");
    let error = boot_error(bare().nav(NavLink::external("Docs", "https://example.com").icon("rocket"))).await;
    assert!(
        error.contains("unknown icon `rocket`") && error.contains("book-open") && error.contains("external-link"),
        "{error}"
    );
    let error = boot_error(bare().nav(NavLink::list::<Ticket>(
        "Either",
        field(Ticket::team).eq("ops") | field(Ticket::team).eq("sales"),
    )))
    .await;
    assert!(
        error.contains("nav link `Either`") && error.contains("conjunction"),
        "{error}"
    );
    let error = boot_error(bare().nav(NavLink::list::<common::User>(
        "Users",
        field(common::User::role).eq("x"),
    )))
    .await;
    assert!(
        error.contains("nav link `Users`") && error.contains("no resource"),
        "{error}"
    );
    let error =
        boot_error(bare().nav(NavLink::external("Docs", "https://example.com").roles(Vec::<String>::new()))).await;
    assert!(error.contains("nav link `Docs`") && error.contains("role"), "{error}");
}
