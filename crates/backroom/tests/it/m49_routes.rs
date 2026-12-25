//! Headless panels: which routes a panel without a web path registers, and which it leaves to
//! its neighbours; collisions; a panel used only in process; and a web→headless→web redeploy over
//! one database.

use crate::common;
use crate::m49_fixtures::{self as f, MAIN_API, OPS_API, OPS_MCP};

use backroom::BackroomResult;
use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The fixture extension (`tests/m32_ext`), declaring an element nothing uses.
fn ext() -> Extension {
    Extension::new("ext", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .stylesheet("a.css")
        .element("ext-a-field")
}

/// A second language, so the panel has a catalog file a catalog route would serve.
const PT: &str = r#"{ "backroom.language.name": "Português" }"#;

/// The app's own kit, in its `public/vendor/backroom/kit/v1/`.
const OWN_KIT: &str = "export const own = 1\n";

/// A base path whose `public/vendor/backroom/kit/v1/kit.js` is the app's own. Whether backroom's
/// shared browser routes are registered shows without a UI build: its kit route serves this file
/// with its own caching and `nosniff`, the static files without them; and the prefix's directory is
/// backroom's `404` or the static files' redirect. Written once per process, and safely while other
/// test processes write it.
fn own_kit_base() -> String {
    static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("m49-own-kit");
        common::files::shared_files(&base, &[("public/vendor/backroom/kit/v1/kit.js", OWN_KIT)]);
        base.to_str().expect("a UTF-8 path").to_owned()
    })
    .clone()
}

/// Whether backroom's shared browser routes answer (see [`own_kit_base`]).
async fn shared_routes_registered(app: &Application) -> bool {
    let kit = app.get("/vendor/backroom/kit/v1/kit.js").await;
    assert_eq!(kit.status(), 200, "{}", kit.text());
    assert_eq!(kit.text(), OWN_KIT);
    let by_backroom = kit.header("cache-control") == Some("public, no-cache")
        && kit.header("x-content-type-options") == Some("nosniff");
    let root = app.get("/vendor/backroom").await.status();
    assert_eq!(root, if by_backroom { 404 } else { 307 }, "the prefix's directory");
    by_backroom
}

fn alone_with_extension() -> Application {
    let base = own_kit_base();
    common::configure_panels(vec![
        f::ops()
            .extension(ext())
            .language("pt")
            .translations(common::lang(&[("pt.json", PT)])),
    ])
    .with_envs([("APP_BASE_PATH", base.as_str())])
    .create()
}

/// The browser paths no headless panel serves.
const BROWSER_PATHS: &[&str] = &[
    "/admin",
    "/admin/x",
    "/ops",
    "/ops/x",
    "/admin/api/v2/schema",
    "/admin/api/v1/schema",
    "/admin/lang/en.json",
    "/vendor/backroom/app/app.js",
    "/vendor/backroom/kit/v1/kit.js",
    "/vendor/backroom/ext/ops/ext/a.js",
];

/// A headless panel alone serves its Bearer API, MCP and download grants, and no
/// browser route at all, its extension files included.
#[laravel::test(app = alone_with_extension)]
async fn a_headless_panel_serves_no_browser_route(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let catalog = app
        .scope(async || {
            let rt = backroom::panel_named("ops").await?;
            let languages = rt.languages();
            BackroomResult::Ok(languages.catalog("pt").expect("a catalog").file_name())
        })
        .await
        .expect("the catalog's file");
    let catalogs = ["/admin", "/ops", ""].map(|web| format!("{web}/lang/{catalog}"));
    // The app's own kit is the static files' (below).
    let paths = BROWSER_PATHS.iter().copied().filter(|path| !path.ends_with("/kit.js"));
    for path in paths.chain(catalogs.iter().map(String::as_str)) {
        let reply = app.get(path).token(&raw).await;
        assert_eq!(reply.status(), 404, "{path}: {}", reply.text());
        // Not even the previous session API's `404` naming the new one.
        assert!(!reply.text().contains("api_version"), "{path}: {}", reply.text());
    }
    let schema = app.get(format!("{OPS_API}/schema")).token(&raw).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    assert_eq!(schema.json()["panel"]["id"], "ops");
    let agent = common::agent_of(&app, &raw).await;
    let initialized = app
        .post(OPS_MCP)
        .token(&agent)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" }
        } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(initialized.status(), 200, "{}", initialized.text());
    // The grant route answers for itself: an unknown secret is its `404`.
    let grant = app.get("/api/ops/files/nope").await;
    assert_eq!(grant.status(), 404, "{}", grant.text());
    assert!(!shared_routes_registered(&app).await, "no browser route is registered");
}

fn headless_main() -> Application {
    common::configure_panels(vec![BackroomPanel::new("Main").no_web().admin_roles(["admin"])]).create()
}

/// A headless `main` keeps its default Bearer API, MCP and previous API.
#[laravel::test(app = headless_main)]
async fn a_headless_main_keeps_its_default_mounts(app: Application) {
    let raw = f::token_on(&app, "main", "user:1", &["admin"]).await;
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&raw).await.status(), 200);
    let old = app.get("/api/admin/v1/schema").token(&raw).await;
    assert_eq!(old.status(), 404, "{}", old.text());
    assert_eq!(old.json()["error"]["code"], "api_version", "{}", old.text());
    let agent = common::agent_of(&app, &raw).await;
    assert!(!f::mcp_tools(&app, "/api/admin/mcp", &agent).await.is_empty());
    for path in ["/admin", "/admin/api/v2/schema", "/admin/api/v1/schema"] {
        assert_eq!(app.get(path).token(&raw).await.status(), 404, "{path}");
    }
}

fn api_off() -> Application {
    common::configure_panels(vec![f::ops()])
        .with_envs([("BACKROOM_API_ENABLED", "false")])
        .create()
}

fn both_off() -> Application {
    common::configure_panels(vec![f::ops()])
        .with_envs([("BACKROOM_API_ENABLED", "false"), ("BACKROOM_MCP_ENABLED", "false")])
        .create()
}

/// The environment switches act on a headless panel as on any.
#[laravel::test(app = api_off)]
async fn a_switched_off_api_leaves_mcp(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    assert_eq!(app.get(format!("{OPS_API}/schema")).token(&raw).await.status(), 404);
    let agent = common::agent_of(&app, &raw).await;
    assert!(!f::mcp_tools(&app, OPS_MCP, &agent).await.is_empty());
}

/// With both transports off, no panel route answers and the panel still works in
/// process.
#[laravel::test(app = both_off)]
async fn both_switches_off_leave_the_panel_in_process(app: Application) {
    let raw = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    assert_eq!(app.get(format!("{OPS_API}/schema")).token(&raw).await.status(), 404);
    let mcp = app
        .post(OPS_MCP)
        .token(&raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .await;
    assert_eq!(mcp.status(), 404, "{}", mcp.text());
    f::parcel(&app, "a", "ops", None).await;
    let total = app
        .scope(async || {
            let rt = backroom::panel_named("ops").await?;
            let acting = rt.acting_as(Actor::human("user:1").roles(["admin"]));
            let listed = acting
                .resource("parcels")
                .list(backroom::security::enforce::ListRequest::default())
                .await?;
            BackroomResult::Ok(listed.page.page.data.len())
        })
        .await
        .expect("listed in process");
    assert_eq!(total, 1);
}

async fn boot_error(builder: ApplicationBuilder) -> String {
    builder
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn bare(panels: Vec<BackroomPanel>, envs: &[(&'static str, &'static str)]) -> ApplicationBuilder {
    let mut all = vec![("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")];
    all.extend_from_slice(envs);
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(all)
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
}

fn headless(id: &str) -> BackroomPanel {
    BackroomPanel::new(id).id(id).no_web()
}

/// A mount switched off by the environment still claims its path, so a headless
/// panel's API, previous API and grant prefix collide with a neighbour's as declared.
#[laravel::test]
async fn a_switched_off_headless_mount_still_collides() {
    let off = [("BACKROOM_API_ENABLED", "false"), ("BACKROOM_MCP_ENABLED", "false")];
    let error = boot_error(bare(
        vec![headless("ops").api("/api/x/v2"), headless("desk").api("/api/x/v2")],
        &off,
    ))
    .await;
    assert!(error.contains("overlaps") && error.contains("/api/x/v2"), "{error}");
    // A headless `main`'s previous API, beside another panel's API at that path.
    let error = boot_error(bare(
        vec![
            BackroomPanel::new("Main").no_web(),
            headless("ops").api("/api/admin/v1"),
        ],
        &off,
    ))
    .await;
    assert!(error.contains("previous API path"), "{error}");
    // `ops`'s grant prefix (`/api/ops/files`), beside another panel's MCP.
    let error = boot_error(bare(
        vec![
            headless("ops").mcp("/api/ops/mcp"),
            headless("desk").mcp("/api/ops/files"),
        ],
        &off,
    ))
    .await;
    assert!(error.contains("download-grant prefix"), "{error}");
}

fn in_process() -> Application {
    common::configure_panels(vec![f::ops().no_api().no_mcp()]).create()
}

/// A panel with no mount at all boots and works through `Acting`, `Toolset`, the
/// worker and the commands.
#[laravel::test(app = in_process)]
async fn a_panel_with_no_mount_works_in_process(app: Application) {
    let id = f::parcel(&app, "a", "ops", None).await;
    let outcome = app
        .scope(async move || {
            let rt = backroom::panel_named("ops").await?;
            let acting = rt.mint(common::admin_agent("courier").await).await?.acting;
            let queued = acting
                .resource("parcels")
                .run("ship_later", backroom::ActionRequest::targets([id.to_string()]))
                .await?;
            let ctx = acting.context().await?;
            let tools = backroom::tools::Toolset::new(&rt, &ctx);
            let names: Vec<String> = tools.list().await?.iter().map(|tool| tool.name.clone()).collect();
            let args = json!({ "id": id }).as_object().cloned().unwrap_or_default();
            let got = tools.call("parcels_get", args).await?;
            BackroomResult::Ok((queued, names, got))
        })
        .await
        .expect("in process");
    let (queued, names, got) = outcome;
    assert!(matches!(queued, backroom::ActionOutcome::Queued(_)), "{queued:?}");
    assert!(names.iter().any(|name| name == "parcels_action_ship"), "{names:?}");
    assert_eq!(got.value["data"]["title"], "a", "{:?}", got.value);
    common::ensure_token_user(&app, "user:5", ActorKind::Human, &["admin"]).await;
    app.command("backroom:token user:5 --kind human --role admin --panel ops")
        .await
        .assert_successful();
    app.command("backroom:inspect parcels --user 5 --panel ops")
        .await
        .assert_successful();
    for path in BROWSER_PATHS {
        assert_eq!(app.get(*path).await.status(), 404, "{path}");
    }
    assert_eq!(app.get(format!("{OPS_API}/schema")).await.status(), 404);
}

fn mixed_web_first() -> Application {
    let base = own_kit_base();
    common::configure_panels(vec![f::main().extension(ext()), f::ops().extension(ext())])
        .with_envs([("APP_BASE_PATH", base.as_str())])
        .create()
}

fn mixed_ops_first() -> Application {
    let base = own_kit_base();
    common::configure_panels(vec![f::ops().extension(ext()), f::main().extension(ext())])
        .with_envs([("APP_BASE_PATH", base.as_str())])
        .create()
}

/// A resolver admitting session users by their roles (and test tokens' people).
fn with_resolver(panel: BackroomPanel) -> BackroomPanel {
    panel.actor_resolver(|user_id: Value| async move {
        let Some(id) = user_id.as_i64() else {
            return common::token_user(user_id).await;
        };
        Ok(common::User::find(id).await?.map(|user| common::user_roles(&user)))
    })
}

fn with_support() -> Application {
    common::configure_panels(vec![
        f::main(),
        f::ops(),
        with_resolver(
            BackroomPanel::new("Support")
                .id("support")
                .web_path("/support")
                .admin_roles(["admin"]),
        ),
    ])
    .create()
}

async fn mixed_serves_the_browser(app: &Application) {
    let ada = common::user(app, "ada@example.com", "admin").await;
    let shell = app.get("/admin").acting_as(&ada).await;
    assert_eq!(shell.status(), 200, "{}", shell.text());
    let bootstrap = common::bootstrap_of(&shell.text());
    assert!(
        bootstrap.get("panels").is_none(),
        "no switcher beside a headless panel: {bootstrap}"
    );
    assert!(
        shared_routes_registered(app).await,
        "the shared browser routes are registered"
    );
    let extension = app.get("/vendor/backroom/ext/main/ext/a.js").acting_as(&ada).await;
    assert_eq!(extension.status(), 200, "{}", extension.text());
    let schema = app.get("/admin/api/v2/schema").acting_as(&ada).await;
    assert_eq!(schema.status(), 200, "{}", schema.text());
    for path in [
        "/ops",
        "/ops/x",
        "/ops/api/v2/schema",
        "/vendor/backroom/ext/ops/ext/a.js",
    ] {
        let reply = app.get(path).acting_as(&ada).await;
        assert_eq!(reply.status(), 404, "{path}: {}", reply.text());
    }
}

/// A web panel beside a headless one serves its browser routes, its extension's files and the
/// shared assets whichever registers first, and shows no switcher; the headless panel's
/// extension files stay unserved.
#[laravel::test(app = mixed_web_first)]
async fn a_web_panel_first_serves_the_browser(app: Application) {
    mixed_serves_the_browser(&app).await;
}

/// The same, with the headless panel declared first.
#[laravel::test(app = mixed_ops_first)]
async fn a_headless_panel_first_leaves_the_browser_to_its_neighbour(app: Application) {
    mixed_serves_the_browser(&app).await;
}

/// The switcher lists the web panels only.
#[laravel::test(app = with_support)]
async fn the_switcher_lists_web_panels_only(app: Application) {
    let ada = common::user(&app, "ada@example.com", "admin").await;
    // `ops`'s resolver admits her too: it is left out for its missing web path alone.
    common::ensure_token_user(&app, &format!("user:{}", ada.id), ActorKind::Human, &["admin"]).await;
    let shell = app.get("/admin").acting_as(&ada).await;
    assert_eq!(shell.status(), 200, "{}", shell.text());
    let bootstrap = common::bootstrap_of(&shell.text());
    let ids: Vec<&str> = bootstrap["panels"]
        .as_array()
        .unwrap_or_else(|| panic!("a switcher: {bootstrap}"))
        .iter()
        .filter_map(|panel| panel["id"].as_str())
        .collect();
    assert_eq!(ids, ["main", "support"]);
}

/// A root web panel can't share the application with a headless one, in either
/// order.
#[laravel::test]
async fn a_root_web_panel_beside_a_headless_one_is_refused() {
    for panels in [
        vec![
            BackroomPanel::new("Main").web_path("/"),
            headless("ops").api("/api/ops/v2"),
        ],
        vec![
            headless("ops").api("/api/ops/v2"),
            BackroomPanel::new("Main").web_path("/"),
        ],
    ] {
        let error = boot_error(bare(panels, &[])).await;
        assert!(
            error.contains("the web path `/` is only for an application with one panel"),
            "{error}"
        );
    }
}

/// In the mixed app, `ops`'s paths belong to `ops` alone. Its API's catch-all runs
/// under `ops`'s own scope: an `ops` token gets an authenticated `404`, a `main` token a `401`.
#[laravel::test(app = f::mixed)]
async fn each_route_answers_for_its_own_panel(app: Application) {
    let ops = f::token_on(&app, "ops", "user:1", &["admin"]).await;
    let main = f::token_on(&app, "main", "user:2", &["admin"]).await;
    let ada = common::user(&app, "ada@example.com", "admin").await;
    for path in ["/ops", "/ops/admin", "/ops/api/v2/schema"] {
        let reply = app.get(path).acting_as(&ada).await;
        assert_eq!(reply.status(), 404, "{path}");
        assert!(!reply.text().contains("backroom-bootstrap"), "{path}: main's shell");
    }
    assert_eq!(app.get("/admin/api/v2/schema").token(&ops).await.status(), 401);
    let nope = app.get(format!("{OPS_API}/nope")).token(&ops).await;
    assert_eq!(nope.status(), 404, "{}", nope.text());
    assert_eq!(nope.json()["error"]["code"], "not_found", "{}", nope.text());
    let foreign = app.get(format!("{OPS_API}/nope")).token(&main).await;
    assert_eq!(foreign.status(), 401, "{}", foreign.text());
    assert_eq!(app.get(format!("{OPS_API}/schema")).token(&main).await.status(), 401);
    assert_eq!(app.get(format!("{MAIN_API}/schema")).token(&main).await.status(), 200);
}

// --- Web → headless → web over one database ------------------------------------------

fn redeployed(url: &str, ops: BackroomPanel) -> Application {
    common::configure_panels_on(vec![f::main(), ops], url).create()
}

/// Every link a run of the three apps stored, as the app it reads on shows them.
struct Seen {
    approval: Value,
    run: Value,
    notices: Value,
}

/// Reads the approval and the run as `raw` (their requester), the notices as `reader`.
async fn seen(app: &Application, raw: &str, reader: &str, approval: &str, run: &str) -> Seen {
    let approval = app.get(format!("{OPS_API}/approvals/{approval}")).token(raw).await;
    assert_eq!(approval.status(), 200, "{}", approval.text());
    let run = app.get(format!("{OPS_API}/runs/{run}")).token(raw).await;
    assert_eq!(run.status(), 200, "{}", run.text());
    let notices = app.get(format!("{OPS_API}/notifications?limit=50")).token(reader).await;
    assert_eq!(notices.status(), 200, "{}", notices.text());
    Seen {
        approval: approval.json()["data"].clone(),
        run: run.json()["data"].clone(),
        notices: notices.json()["data"].clone(),
    }
}

/// A notice's link by its title.
fn notice_link<'a>(notices: &'a Value, title: &str) -> &'a Value {
    let notice = notices
        .as_array()
        .expect("notices")
        .iter()
        .find(|notice| notice["title"] == title)
        .unwrap_or_else(|| panic!("no notice {title} in {notices}"));
    &notice["link"]
}

/// The links of the kernel's notices (here, about approvals: each links the panel's `/approvals`).
fn approval_notice_links(notices: &Value) -> Vec<Value> {
    notices
        .as_array()
        .expect("notices")
        .iter()
        .filter(|notice| notice["title_i18n"].is_array())
        .map(|notice| notice["link"].clone())
        .collect()
}

/// The raw stored link columns, to compare across apps.
async fn stored(app: &Application) -> Vec<String> {
    app.scope(async || {
        let mut out = Vec::new();
        for (table, column) in [
            ("backroom_approvals", "result"),
            ("backroom_runs", "result_json"),
            ("backroom_notifications", "link_json"),
        ] {
            let values: Vec<Option<String>> = laravel::db::table(table).order_by("id").pluck(column).await?;
            out.extend(values.into_iter().map(Option::unwrap_or_default));
        }
        Ok::<_, laravel::Error>(out)
    })
    .await
    .expect("stored links")
}

/// A notice on `ops` for role `admin`, with `link`.
async fn notice(app: &Application, title: &str, link: Link) {
    let title = title.to_owned();
    app.scope(async move || {
        Notice::new(title)
            .panel("ops")
            .to_roles(["admin"])
            .link(link)
            .send()
            .await
    })
    .await
    .expect("notice sent");
}

/// An executed approval of `review` on `target`, approved by `approver`; its id.
async fn approved(app: &Application, requester: &str, approver: &str, target: i64) -> String {
    let pending = f::run(app, OPS_API, requester, "review", target).await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let id = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    let decided = app
        .post(format!("{OPS_API}/approvals/{id}/approve"))
        .token(approver)
        .json(json!({}))
        .await;
    assert_eq!(decided.status(), 200, "{}", decided.text());
    id
}

#[laravel::test]
async fn a_redeploy_hides_and_restores_panel_links() {
    let scratch = common::scratch();
    let url = scratch.url().to_owned();

    // App A: `ops` at `/ops`.
    let a = redeployed(&url, f::ops_at("/ops"));
    a.command("migrate").await.assert_successful();
    let requester = f::token_on(&a, "ops", "user:1", &["admin"]).await;
    let approver = f::token_on(&a, "ops", "user:2", &["admin"]).await;
    let target = f::parcel(&a, "a", "ops", None).await;
    let approval_a = approved(&a, &requester, &approver, target).await;
    let queued = f::run(&a, OPS_API, &requester, "ship_later", target).await;
    assert_eq!(queued.status(), 202, "{}", queued.text());
    let run = queued.json()["run_id"].as_str().expect("a run").to_owned();
    notice(&a, "A record", Link::record::<f::Parcel>(target)).await;
    notice(&a, "A external", Link::external("https://example.com/a")).await;
    notice(&a, "A path", Link::path("/wiki/a")).await;
    let at_a = seen(&a, &requester, &approver, &approval_a, &run).await;
    let record = format!("/ops/resources/parcels/records/{target}");
    assert_eq!(at_a.approval["result"]["open"]["href"], record, "{}", at_a.approval);
    let kernel = approval_notice_links(&at_a.notices);
    assert!(!kernel.is_empty(), "{}", at_a.notices);
    assert!(kernel.iter().all(|link| link["href"] == "/ops/approvals"), "{kernel:?}");
    let before = stored(&a).await;
    drop(a);

    // App B: the same `ops`, headless.
    let b = redeployed(&url, f::ops());
    let at_b = seen(&b, &requester, &approver, &approval_a, &run).await;
    assert!(at_b.approval["result"]["open"].is_null(), "{}", at_b.approval);
    assert_eq!(
        at_b.approval["result"]["visit"]["id"],
        json!(target.to_string()),
        "{}",
        at_b.approval
    );
    assert!(at_b.run["result"]["open"].is_null(), "{}", at_b.run);
    assert_eq!(at_b.run["id"], json!(run));
    assert!(notice_link(&at_b.notices, "A record").is_null(), "{}", at_b.notices);
    assert_eq!(
        notice_link(&at_b.notices, "A external")["href"],
        "https://example.com/a"
    );
    assert_eq!(notice_link(&at_b.notices, "A path")["href"], "/wiki/a");
    let kernel = approval_notice_links(&at_b.notices);
    assert!(!kernel.is_empty() && kernel.iter().all(Value::is_null), "{kernel:?}");
    assert_eq!(stored(&b).await, before, "nothing is rewritten");
    // Made while headless: a panel link keeps its target, an external link and a path their href.
    let approval_b = approved(&b, &requester, &approver, target).await;
    notice(&b, "B record", Link::record::<f::Parcel>(target)).await;
    notice(&b, "B external", Link::external("https://example.com/b")).await;
    notice(&b, "B path", Link::path("/wiki/b")).await;
    let at_b = seen(&b, &requester, &approver, &approval_b, &run).await;
    assert!(at_b.approval["result"]["open"].is_null(), "{}", at_b.approval);
    assert_eq!(
        notice_link(&at_b.notices, "B external")["href"],
        "https://example.com/b"
    );
    assert_eq!(notice_link(&at_b.notices, "B path")["href"], "/wiki/b");
    drop(b);

    // App C: a web path again, another one.
    let c = redeployed(&url, f::ops_at("/ops2"));
    let record = format!("/ops2/resources/parcels/records/{target}");
    for approval in [&approval_a, &approval_b] {
        let at_c = seen(&c, &requester, &approver, approval, &run).await;
        assert_eq!(at_c.approval["result"]["open"]["href"], record, "{}", at_c.approval);
        assert!(
            at_c.run["result"]["open"]["href"]
                .as_str()
                .is_some_and(|href| href.starts_with("/ops2/resources/parcels?")),
            "{}",
            at_c.run
        );
        for title in ["A record", "B record"] {
            assert_eq!(notice_link(&at_c.notices, title)["href"], record, "{title}");
        }
        assert_eq!(
            notice_link(&at_c.notices, "B external")["href"],
            "https://example.com/b"
        );
        assert_eq!(notice_link(&at_c.notices, "B path")["href"], "/wiki/b");
        let kernel = approval_notice_links(&at_c.notices);
        assert!(
            kernel.iter().all(|link| link["href"] == "/ops2/approvals"),
            "{kernel:?}"
        );
    }
    scratch.drop(c).await;
}
