//! Record links (`o.link(label, builder, columns)`): `@name` entries in the
//! `links` sidecar, row links on lists and detail links on gets, built per viewer from the state
//! row (every declared column readable), targets checked as field links check theirs, none on
//! trashed records, `fields=` independent; write replies carry the full map (`{}` when none
//! qualifies) from the write's authorized row, and the "saved, no data" receipt carries none; the
//! manifest's `record_links`; MCP results.

use crate::common;

use backroom::prelude::*;
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m17_gadgets")]
#[derive(Admin)]
pub struct Gadget {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub team: String,
    pub code: String,
    pub secret: String,
    pub parent: Option<i64>,
    pub deleted_at: Option<Timestamp>,
}

/// The shop page: `None` for "none", an unsafe URL for "evil", a panic for "boom".
fn shop_page(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    let sku = gadget.get(Gadget::sku)?;
    match sku.as_str() {
        "none" => None,
        "evil" => Some(Link::external("javascript:alert(1)")),
        "boom" => panic!("a builder bug"),
        _ => Some(Link::external(format!("https://shop.example.com/p/{sku}"))),
    }
}

/// It reads only its declared columns: the name would leak into `/leak`.
fn team_gadgets(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    if gadget.get(Gadget::name).is_some() {
        return Some(Link::path("/leak"));
    }
    if gadget.get(Gadget::sku)? == "none" {
        return None;
    }
    Some(Link::list::<Gadget>(field(Gadget::team).eq(gadget.get(Gadget::team)?)))
}

/// A list link the filter validator refuses (`code` isn't filterable).
fn same_code(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    if gadget.get(Gadget::sku)? == "none" {
        return None;
    }
    Some(Link::list::<Gadget>(field(Gadget::code).eq(gadget.get(Gadget::code)?)))
}

fn parent(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    if gadget.get(Gadget::sku)? == "none" {
        return None;
    }
    Some(Link::record::<Gadget>(gadget.get(Gadget::parent)??))
}

fn vault(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    if gadget.get(Gadget::sku)? == "none" {
        return None;
    }
    Some(Link::external(format!(
        "https://vault.example.com/{}",
        gadget.get(Gadget::secret)?
    )))
}

#[backroom::resource]
impl ModelResource for Gadget {
    fn fields(f: &mut Fields<Self>) {
        f.field(Gadget::id);
        f.field(Gadget::name);
        f.field(Gadget::sku);
        f.field(Gadget::team).filterable(true);
        f.field(Gadget::code);
        f.field(Gadget::secret).read_roles(["admin"]).human_only();
        f.field(Gadget::parent);
    }

    fn options(o: &mut Options<Self>) {
        o.link("View in shop", shop_page, (Gadget::sku,)).primary();
        o.link("Team gadgets", team_gadgets, (Gadget::sku, Gadget::team))
            .detail_only();
        o.link("Same code", same_code, (Gadget::sku, Gadget::code));
        o.link("Parent", parent, (Gadget::sku, Gadget::parent))
            .row_only()
            .name("up");
        o.link("Vault", vault, (Gadget::sku, Gadget::secret));
    }

    fn policy() -> Policy<Self> {
        // Ops update any gadget but read only their team's: a write can leave their read scope.
        Policy::admins()
            .allow(["ops"], Ops::UPDATE)
            .scope(["ops"], Ops::READ, field(Gadget::team).eq("ops"))
    }

    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        if after.name == "away" {
            laravel::db::table("m17_gadgets")
                .filter(col("id").eq(after.id))
                .update(Values::new().set("team", "sales"))
                .await?;
        }
        Ok(())
    }
}

fn panel() -> BackroomPanel {
    common::panel().discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn gadget(app: &Application, id: i64, name: &str, sku: &str, team: &str, parent: Option<i64>) {
    let values = Values::new()
        .set("id", id)
        .set("name", name.to_owned())
        .set("sku", sku.to_owned())
        .set("team", team.to_owned())
        .set("code", "c1".to_owned())
        .set("secret", "s1".to_owned())
        .set("parent", parent);
    app.scope(async move || {
        laravel::db::table("m17_gadgets").insert(values).await?;
        common::sync_ids(&["m17_gadgets"]).await
    })
    .await
    .expect("gadget created");
}

/// Mug (1, ops), Pan (2, sales, under Mug), Pot (3, ops, under Pan), Evil (4, ops), Boom (5, ops).
async fn gadgets(app: &Application) {
    gadget(app, 1, "Mug", "MUG-1", "ops", None).await;
    gadget(app, 2, "Pan", "PAN-2", "sales", Some(1)).await;
    gadget(app, 3, "Pot", "POT-3", "ops", Some(2)).await;
    gadget(app, 4, "Evil", "evil", "ops", None).await;
    gadget(app, 5, "Boom", "boom", "ops", None).await;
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

fn shop(sku: &str) -> Value {
    json!({ "href": format!("https://shop.example.com/p/{sku}"), "external": true, "spa": null })
}

/// The `@name` links of `key` in a reply's `links`, sorted.
fn names(reply: &Value, key: &str) -> Vec<String> {
    reply["links"][key]
        .as_object()
        .map(|links| {
            let mut names: Vec<String> = links.keys().filter(|name| name.starts_with('@')).cloned().collect();
            names.sort();
            names
        })
        .unwrap_or_default()
}

#[laravel::test(app = app)]
async fn lists_carry_row_links_and_gets_carry_detail_links(app: Application) {
    gadgets(&app).await;
    let admin = human(&app, "admin").await;

    let page = get_json(&app, &admin, "/resources/gadgets").await;
    assert_eq!(page["links"]["1"]["@view_in_shop"], shop("MUG-1"), "{page}");
    assert_eq!(names(&page, "1"), ["@vault", "@view_in_shop"], "{page}");
    assert_eq!(page["links"]["3"]["@up"], spa("/resources/gadgets/records/2"), "{page}");
    // An unsafe URL and a panicking builder hide their link; the list still answers.
    assert!(page["links"]["4"].get("@view_in_shop").is_none(), "{page}");
    assert!(page["links"]["5"].get("@view_in_shop").is_none(), "{page}");
    assert_eq!(page["data"].as_array().map(Vec::len), Some(5));

    let record = get_json(&app, &admin, "/resources/gadgets/records/3").await;
    assert_eq!(
        names(&record, "3"),
        ["@team_gadgets", "@vault", "@view_in_shop"],
        "{record}"
    );
    assert_eq!(
        record["links"]["3"]["@team_gadgets"],
        spa("/resources/gadgets?filter[team][eq]=ops"),
        "{record}"
    );

    // Built from the state row: `fields=` removes none of them.
    let trimmed = get_json(&app, &admin, "/resources/gadgets/records/3?fields=name").await;
    assert_eq!(trimmed["links"], record["links"], "{trimmed}");
    let trimmed_page = get_json(&app, &admin, "/resources/gadgets?fields=name").await;
    assert_eq!(names(&trimmed_page, "1"), names(&page, "1"), "{trimmed_page}");
}

#[laravel::test(app = app)]
async fn links_are_built_per_viewer(app: Application) {
    gadgets(&app).await;
    let ops = human(&app, "ops").await;
    // Ops can't read `secret` (no Vault), and Pan (sales) is outside their `Get` scope (no `@up`).
    let page = get_json(&app, &ops, "/resources/gadgets").await;
    assert_eq!(names(&page, "1"), ["@view_in_shop"], "{page}");
    assert_eq!(names(&page, "3"), ["@view_in_shop"], "{page}");
    let record = get_json(&app, &ops, "/resources/gadgets/records/3").await;
    assert_eq!(names(&record, "3"), ["@team_gadgets", "@view_in_shop"], "{record}");
    assert!(!record.to_string().contains("vault.example.com"), "{record}");
}

#[laravel::test(app = app)]
async fn trashed_records_carry_no_record_links(app: Application) {
    gadgets(&app).await;
    let admin = human(&app, "admin").await;
    app.delete(format!("{API}/resources/gadgets/records/1"))
        .token(&admin)
        .await
        .assert_status(204);
    let record = get_json(&app, &admin, "/resources/gadgets/records/1?trashed=with").await;
    assert_eq!(record["trashed"], true, "{record}");
    assert!(names(&record, "1").is_empty(), "{record}");
    let page = get_json(&app, &admin, "/resources/gadgets?trashed=only").await;
    assert_eq!(page["data"].as_array().map(Vec::len), Some(1), "{page}");
    assert!(names(&page, "1").is_empty(), "{page}");
    // A live row keeps its links in the same reply.
    let with = get_json(&app, &admin, "/resources/gadgets?trashed=with").await;
    assert!(names(&with, "1").is_empty(), "{with}");
    assert_eq!(names(&with, "3"), ["@up", "@vault", "@view_in_shop"], "{with}");
}

#[laravel::test(app = app)]
async fn write_replies_carry_the_full_link_map(app: Application) {
    gadgets(&app).await;
    let admin = human(&app, "admin").await;
    let renamed = app
        .patch(format!("{API}/resources/gadgets/records/3"))
        .token(&admin)
        .json(json!({ "sku": "POT-30" }))
        .await;
    renamed.assert_ok();
    let reply = renamed.json();
    assert_eq!(reply["links"]["3"]["@view_in_shop"], shop("POT-30"), "{reply}");
    assert_eq!(
        names(&reply, "3"),
        ["@team_gadgets", "@vault", "@view_in_shop"],
        "{reply}"
    );

    // A write that makes every link disappear answers `links: {}`, never an absent key.
    let bare = app
        .patch(format!("{API}/resources/gadgets/records/3"))
        .token(&admin)
        .json(json!({ "sku": "none" }))
        .await;
    bare.assert_ok();
    let reply = bare.json();
    assert_eq!(reply.get("links"), Some(&json!({})), "{reply}");

    let created = app
        .post(format!("{API}/resources/gadgets"))
        .token(&admin)
        .json(json!({ "name": "Cup", "sku": "CUP-6", "team": "ops", "code": "c2", "secret": "s2" }))
        .await;
    created.assert_status(201);
    let reply = created.json();
    let key = reply["data"]["id"].to_string();
    assert_eq!(reply["links"][&key]["@view_in_shop"], shop("CUP-6"), "{reply}");

    let agent = common::token(&app, "agent:writer", ActorKind::Agent, &["admin"]).await;
    let written = common::mcp_call(&app, &agent, "gadgets_update", json!({ "id": 1, "sku": "MUG-10" })).await;
    assert_eq!(written["links"]["1"]["@view_in_shop"], shop("MUG-10"), "{written}");
    let gone = common::mcp_call(&app, &agent, "gadgets_update", json!({ "id": 1, "sku": "none" })).await;
    assert_eq!(gone.get("links"), Some(&json!({})), "{gone}");
}

/// A hook moves the row out of the writer's `Get` scope: the reply is exactly the receipt, with no
/// `links`, over HTTP and MCP.
#[laravel::test(app = app)]
async fn a_write_that_leaves_the_read_scope_answers_without_links(app: Application) {
    gadgets(&app).await;
    let ops = human(&app, "ops").await;
    let away = app
        .patch(format!("{API}/resources/gadgets/records/1"))
        .token(&ops)
        .json(json!({ "name": "away" }))
        .await;
    away.assert_ok();
    assert_eq!(
        away.json(),
        json!({ "saved": true, "id": null, "data": null }),
        "{}",
        away.text()
    );
    let agent = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let receipt = common::mcp_call(&app, &agent, "gadgets_update", json!({ "id": 3, "name": "away" })).await;
    assert_eq!(receipt, json!({ "saved": true, "id": null, "data": null }), "{receipt}");
}

#[laravel::test(app = app)]
async fn mcp_results_carry_record_links(app: Application) {
    gadgets(&app).await;
    let agent = common::token(&app, "agent:reader", ActorKind::Agent, &["admin"]).await;
    let record = common::mcp_call(&app, &agent, "gadgets_get", json!({ "id": 3 })).await;
    assert_eq!(record["links"]["3"]["@view_in_shop"], shop("POT-3"), "{record}");
    // The agent can't read `secret`: no Vault.
    assert!(record["links"]["3"].get("@vault").is_none(), "{record}");
    let page = common::mcp_call(&app, &agent, "gadgets_list", json!({})).await;
    assert_eq!(page["links"]["3"]["@up"], spa("/resources/gadgets/records/2"), "{page}");
}

fn record_links(schema: &Value) -> Value {
    schema["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "gadgets"))
        .map(|res| res["record_links"].clone())
        .unwrap_or(Value::Null)
}

#[laravel::test(app = app)]
async fn the_manifest_lists_the_links_whose_columns_the_actor_reads(app: Application) {
    let admin = human(&app, "admin").await;
    let ops = human(&app, "ops").await;
    let all = json!([
        { "name": "view_in_shop", "label": "View in shop", "placement": ["row", "detail"], "primary": true },
        { "name": "team_gadgets", "label": "Team gadgets", "placement": ["detail"], "primary": false },
        { "name": "same_code", "label": "Same code", "placement": ["row", "detail"], "primary": false },
        { "name": "up", "label": "Parent", "placement": ["row"], "primary": false },
        { "name": "vault", "label": "Vault", "placement": ["row", "detail"], "primary": false },
    ]);
    assert_eq!(record_links(&get_json(&app, &admin, "/schema").await), all);
    let mut without_vault = all.clone();
    if let Some(links) = without_vault.as_array_mut() {
        links.pop();
    }
    assert_eq!(record_links(&get_json(&app, &ops, "/schema").await), without_vault);
}
