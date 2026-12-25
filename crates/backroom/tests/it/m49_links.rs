//! Headless panels: every reply that would open the panel in a browser leaves that link out, and
//! keeps what identifies its target (`visit`, ids, record data); external links and app paths
//! stay; a bot's links are checked as on any panel.

use crate::common;
use crate::m49_fixtures::{self as f, OPS_API, OPS_MCP, Parcel};

use backroom::NavLink;
use backroom::prelude::*;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn panel() -> BackroomPanel {
    f::ops()
        .agent_panel_links(true)
        .agent_notifications(|n| n.from(["admin", "moderator"]).to(["admin"]))
        .nav(NavLink::list::<Parcel>("Ops parcels", field(Parcel::team).eq("ops")))
        .nav(NavLink::external("Docs", "https://docs.example.com"))
        .nav(NavLink::path("Wiki", "/wiki"))
}

fn app() -> Application {
    common::configure_panels(vec![panel()]).create()
}

/// The same panel served at a web path, so a notice's link is given.
fn served() -> Application {
    common::configure_panels(vec![panel().web_path("/ops")]).create()
}

/// An action's reply has no `open`, and keeps the record it ran on.
#[laravel::test(app = app)]
async fn an_actions_reply_keeps_visit_but_no_open(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let id = f::parcel(&app, "a", "ops", None).await;
    let reply = f::run(&app, OPS_API, &raw, "ship", id).await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let body = reply.json();
    assert!(body["open"].is_null(), "{body}");
    assert_eq!(
        body["visit"],
        json!({ "resource": "parcels", "id": id.to_string() }),
        "{body}"
    );
    // An external URL and an app path have a destination anywhere.
    let track = f::run(&app, OPS_API, &raw, "track", id).await.json();
    assert_eq!(
        track["open"]["href"],
        format!("https://track.example.com/{id}"),
        "{track}"
    );
    let wiki = f::run(&app, OPS_API, &raw, "wiki", id).await.json();
    assert_eq!(wiki["open"]["href"], format!("/wiki/{id}"), "{wiki}");
}

/// An approval's and a run's results have no `open` either, and `visit` stays; a queued run's
/// `Location` is its Bearer path.
#[laravel::test(app = app)]
async fn stored_results_keep_visit_but_no_open(app: Application) {
    let requester = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let approver = f::token_on(&app, "ops", "user:2", &["admin"]).await;
    let id = f::parcel(&app, "a", "ops", None).await;
    let pending = f::run(&app, OPS_API, &requester, "review", id).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    let decided = app
        .post(format!("{OPS_API}/approvals/{approval}/approve"))
        .token(&approver)
        .json(json!({}))
        .await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    let detail = app
        .get(format!("{OPS_API}/approvals/{approval}"))
        .token(&requester)
        .await;
    let detail = detail.json()["data"].clone();
    assert!(detail["result"]["open"].is_null(), "{detail}");
    assert_eq!(detail["result"]["visit"]["id"], json!(id.to_string()), "{detail}");

    let queued = f::run(&app, OPS_API, &requester, "ship_later", id).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run = queued.json()["run_id"].as_str().expect("a run").to_owned();
    assert_eq!(
        queued.header("location"),
        Some(format!("{OPS_API}/runs/{run}").as_str())
    );
    let view = app.get(format!("{OPS_API}/runs/{run}")).token(&requester).await;
    let view = view.json()["data"].clone();
    assert_eq!(view["status"], "succeeded", "{view}");
    assert!(view["result"]["open"].is_null(), "{view}");
}

/// An app notice's record link has no destination; its external and path links do.
#[laravel::test(app = app)]
async fn an_app_notices_panel_link_is_left_out(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let id = f::parcel(&app, "a", "ops", None).await;
    for (title, link) in [
        ("record", Link::record::<Parcel>(id)),
        ("list", Link::list::<Parcel>(field(Parcel::team).eq("ops"))),
        ("external", Link::external("https://example.com/x")),
        ("path", Link::path("/wiki/x")),
    ] {
        app.scope(async move || {
            Notice::new(title)
                .panel("ops")
                .to_roles(["admin"])
                .link(link)
                .send()
                .await
        })
        .await
        .expect("sent");
    }
    let notices = app.get(format!("{OPS_API}/notifications")).token(&raw).await.json();
    let link = |title: &str| {
        notices["data"]
            .as_array()
            .expect("notices")
            .iter()
            .find(|notice| notice["title"] == title)
            .map(|notice| notice["link"].clone())
            .unwrap_or_else(|| panic!("no {title} in {notices}"))
    };
    assert!(link("record").is_null());
    assert!(link("list").is_null());
    assert_eq!(link("external")["href"], "https://example.com/x");
    assert_eq!(link("path")["href"], "/wiki/x");
    // The record keeps its identity without a destination; nothing else names a record.
    let target = |title: &str| {
        notices["data"]
            .as_array()
            .expect("notices")
            .iter()
            .find(|notice| notice["title"] == title)
            .map(|notice| notice["target"].clone())
            .unwrap_or_else(|| panic!("no {title} in {notices}"))
    };
    assert_eq!(
        target("record"),
        json!({ "resource": "parcels", "id": id.to_string() }),
        "{notices}"
    );
    for title in ["list", "external", "path"] {
        assert!(target(title).is_null(), "{title}: {notices}");
    }
    // An app's link to an unregistered model is still its programming error.
    let error = app
        .scope(async || {
            Notice::new("bad")
                .panel("ops")
                .to_roles(["admin"])
                .link(Link::record::<common::User>(1))
                .send()
                .await
        })
        .await
        .expect_err("an unregistered model");
    assert!(error.to_string().contains("no resource is registered"), "{error}");
}

async fn bot_notice(app: &Application, raw: &str, link: Value) -> laravel::testing::TestResponse {
    app.post(format!("{OPS_API}/notifications"))
        .token(raw)
        .json(json!({ "to_roles": ["admin"], "title": "From a bot", "link": link }))
        .await
}

/// A bot's link is checked as on any panel (a record it can't see, a period filter), and
/// one that passes is stored without a destination.
#[laravel::test(app = app)]
async fn a_bots_links_are_checked_whatever_the_mounts(app: Application) {
    let id = f::parcel(&app, "a", "ops", None).await;
    let admin_bot = f::agent_on(&app, "ops", "agent:clerk", &["admin"]).await;
    let moderator = f::agent_on(&app, "ops", "agent:mod", &["moderator"]).await;
    let hidden = bot_notice(&app, &moderator, json!({ "resource": "parcels", "id": id })).await;
    assert_eq!(hidden.status(), 403, "{}", hidden.text());
    assert_eq!(
        hidden.json()["error"]["message"],
        "You can't link a record you can't see.",
        "{}",
        hidden.text()
    );
    let relative = bot_notice(
        &app,
        &admin_bot,
        json!({ "resource": "parcels", "filters": { "team": { "within": "7d" } } }),
    )
    .await;
    assert_eq!(relative.status(), 422, "{}", relative.text());
    let sent = bot_notice(&app, &admin_bot, json!({ "resource": "parcels", "id": id })).await;
    assert_eq!(sent.status(), 201, "{}", sent.text());
    let reader = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let notices = app.get(format!("{OPS_API}/notifications")).token(&reader).await.json();
    let notice = notices["data"]
        .as_array()
        .expect("notices")
        .iter()
        .find(|notice| notice["title"] == "From a bot")
        .cloned()
        .unwrap_or_else(|| panic!("{notices}"));
    assert!(notice["link"].is_null(), "{notice}");
    assert_eq!(
        notice["target"],
        json!({ "resource": "parcels", "id": id.to_string() }),
        "{notice}"
    );
}

/// A notice's target and link name its record by the record's own key, however the sender
/// spelled it. SQLite finds parcel `1` from `" 1 "`; a server that refuses that spelling refuses
/// the notice.
#[laravel::test(app = served)]
async fn a_notices_target_names_the_record_by_its_own_key(app: Application) {
    let id = f::parcel(&app, "a", "ops", None).await;
    let admin_bot = f::agent_on(&app, "ops", "agent:clerk", &["admin"]).await;
    let sent = bot_notice(
        &app,
        &admin_bot,
        json!({ "resource": "parcels", "id": format!(" {id} ") }),
    )
    .await;
    if common::driver() == laravel::db::Driver::Sqlite {
        assert_eq!(sent.status(), 201, "{}", sent.text());
    }
    if sent.status() != 201 {
        assert!(sent.status().is_client_error(), "{}", sent.text());
        return;
    }
    let reader = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let notices = app.get(format!("{OPS_API}/notifications")).token(&reader).await.json();
    let notice = notices["data"]
        .as_array()
        .expect("notices")
        .iter()
        .find(|notice| notice["title"] == "From a bot")
        .cloned()
        .unwrap_or_else(|| panic!("{notices}"));
    assert_eq!(
        notice["target"],
        json!({ "resource": "parcels", "id": id.to_string() }),
        "{notice}"
    );
    assert_eq!(
        notice["link"]["spa"],
        format!("/resources/parcels/records/{id}"),
        "{notice}"
    );
    assert_eq!(
        notice["link"]["href"],
        format!("/ops/resources/parcels/records/{id}"),
        "{notice}"
    );
}

/// The `links` sidecar keeps an external field link and leaves out record and list ones.
#[laravel::test(app = app)]
async fn field_links_into_the_panel_are_left_out(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let parent = f::parcel(&app, "parent", "ops", None).await;
    let child = f::parcel(&app, "child", "ops", Some(parent)).await;
    let reply = app
        .get(format!("{OPS_API}/resources/parcels/records/{child}"))
        .token(&raw)
        .await;
    assert_eq!(reply.status(), 200, "{}", reply.text());
    let links = reply.json()["links"][child.to_string()].clone();
    assert_eq!(links["title"]["href"], "https://track.example.com/child", "{links}");
    assert!(links.get("team").is_none(), "{links}");
    assert!(links.get("parent").is_none(), "{links}");
    let list = app.get(format!("{OPS_API}/resources/parcels")).token(&raw).await.json();
    let text = list["links"].to_string();
    assert!(
        text.contains("track.example.com") && !text.contains("/resources/parcels"),
        "{text}"
    );
}

/// A list nav link is left out; external and path nav links stay.
#[laravel::test(app = app)]
async fn nav_links_into_the_panel_are_left_out(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let schema = app.get(format!("{OPS_API}/schema")).token(&raw).await.json();
    let labels: Vec<&str> = schema["nav"]
        .as_array()
        .unwrap_or_else(|| panic!("nav: {schema}"))
        .iter()
        .filter_map(|entry| entry["label"].as_str())
        .collect();
    assert_eq!(labels, ["Docs", "Wiki"], "{}", schema["nav"]);
}

/// No `panel_url`, even for the agent of a person who may open the record.
#[laravel::test(app = app)]
async fn tool_replies_carry_no_panel_url(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let id = f::parcel(&app, "a", "ops", None).await;
    let raw = crate::common::agent_of(&app, &raw).await;
    let got = f::mcp_call(&app, OPS_MCP, &raw, "parcels_get", json!({ "id": id })).await;
    assert_eq!(got["data"]["title"], "a", "{got}");
    assert!(got.get("panel_url").is_none(), "{got}");
    assert!(!got.to_string().contains("Open in panel"), "{got}");
}

/// In process on the web surface, an artifact has its metadata and no download address
/// (the session API it would name isn't there); over the Bearer surface it has one.
#[laravel::test(app = app)]
async fn an_artifact_on_the_web_surface_has_no_address(app: Application) {
    let _disk = app.scope(async || laravel::storage::fake("local")).await;
    let ran = |surface: Surface| {
        app.scope(async move || {
            let rt = backroom::panel_named("ops").await?;
            let acting = rt.acting_as(Actor::human("user:1").roles(["admin"])).via(surface);
            let outcome = acting
                .resource("parcels")
                .run("export", backroom::ActionRequest::standalone())
                .await?;
            backroom::BackroomResult::Ok(serde_json::to_value(outcome).expect("JSON"))
        })
    };
    let web = ran(Surface::Web).await.expect("ran on the web surface");
    assert_eq!(web["artifact"]["name"], "parcels.csv", "{web}");
    assert!(
        web["download"].is_null() || web["download"].get("url").is_none(),
        "{web}"
    );
    let api = ran(Surface::Api).await.expect("ran on the Bearer surface");
    let url = api["download"]["url"].as_str().unwrap_or_default();
    assert!(url.starts_with(&format!("{OPS_API}/artifacts/")), "{api}");
}

/// A pending request's input file links to the approver's download only on a mount that serves
/// it: none on the web surface of a panel without one, the Bearer mount's on the API.
#[laravel::test(app = app)]
async fn a_pending_requests_input_file_links_only_where_it_is_served(app: Application) {
    let _disk = app.scope(async || laravel::storage::fake("local")).await;
    let raw = f::token_on(&app, "ops", "user:2", &["admin"]).await;
    let (content_type, body) = f::upload_form("parcels", "@inbound.file", "a.csv", b"a,b\n");
    let uploaded = app
        .post(format!("{OPS_API}/uploads"))
        .token(&raw)
        .header("content-type", content_type)
        .body(body)
        .await;
    assert_eq!(uploaded.status(), 201, "{}", uploaded.text());
    let upload = uploaded.json()["upload"].as_str().expect("an upload").to_owned();
    let held = app
        .post(format!("{OPS_API}/resources/parcels/actions/inbound"))
        .token(&raw)
        .json(json!({ "input": { "file": { "upload": upload } } }))
        .await;
    assert_eq!(held.status(), 202, "{}", held.text());
    let id = held.json()["approval_id"].as_str().expect("an approval").to_owned();

    let read = |surface: Surface| {
        let id = id.clone();
        app.scope(async move || {
            let rt = backroom::panel_named("ops").await?;
            let ctx = rt.context(Actor::human("user:1").roles(["admin"]), surface, "t");
            let view = backroom::approvals::get(&rt, &ctx, &id).await?;
            backroom::BackroomResult::Ok(serde_json::to_value(view).expect("JSON"))
        })
    };
    let web = read(Surface::Web).await.expect("read on the web surface");
    let file = &web["input"]["file"];
    assert_eq!(file["name"], "a.csv", "{web}");
    assert!(file["type"].is_string() && file["size"].is_number(), "{web}");
    assert!(file.get("download_url").is_none(), "{web}");
    let api = read(Surface::Api).await.expect("read on the Bearer surface");
    let url = api["input"]["file"]["download_url"].as_str().unwrap_or_default();
    assert!(url.starts_with(&format!("{OPS_API}/approvals/{id}/inputs/")), "{api}");
}
