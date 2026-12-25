//! The headless operations panel: a Bearer API and MCP with no web path. Agents and services read,
//! dry-run and request work; an admin approves over the API; the run's reply links nothing in a
//! browser; the CLI reaches the custom mount.

mod support;

use std::path::{Path, PathBuf};

use laravel::Application;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/operations/v2";
const MCP: &str = "/api/operations/mcp";

/// The token a `backroom:token` run printed.
async fn minted(app: &Application, command: &str) -> String {
    let output = app.command(command).await;
    output.assert_successful();
    output
        .output()
        .split_whitespace()
        .find(|word| word.starts_with("bkrm_"))
        .expect("a token")
        .to_owned()
}

/// The `backroom` CLI: `BACKROOM_CLI_BIN`, or the workspace's, built once into its own target
/// directory beside this one's (the outer build's directory may still be locked).
fn cli_binary() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(bin) = std::env::var_os("BACKROOM_CLI_BIN") {
        return PathBuf::from(bin);
    }
    BUILT
        .get_or_init(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("../cli");
            let built = std::process::Command::new(env!("CARGO"))
                .args(["build", "--quiet", "-p", "backroom-cli", "--bin", "backroom"])
                .arg("--message-format=json-render-diagnostics")
                .arg("--manifest-path")
                .arg(root.join("Cargo.toml"))
                .arg("--target-dir")
                .arg(target)
                .env_remove("CARGO_TARGET_DIR")
                .output()
                .expect("cargo runs");
            assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
            String::from_utf8_lossy(&built.stdout)
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|message| message["target"]["name"] == "backroom" && message["executable"].is_string())
                .and_then(|message| message["executable"].as_str().map(PathBuf::from))
                .expect("the CLI's executable")
        })
        .clone()
}

/// Runs the CLI with `home` as its config and cache home; its stdout as JSON.
async fn cli(bin: &Path, home: &Path, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Value {
    use tokio::io::AsyncWriteExt;

    let mut child = tokio::process::Command::new(bin)
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env_remove("BACKROOM_URL")
        .env_remove("BACKROOM_TOKEN")
        .env_remove("BACKROOM_PROFILE")
        .env_remove("BACKROOM_API_BASE")
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the CLI starts");
    let mut input = child.stdin.take().expect("stdin");
    input
        .write_all(stdin.unwrap_or_default().as_bytes())
        .await
        .expect("stdin written");
    drop(input);
    let output = child.wait_with_output().await.expect("the CLI ends");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{args:?}: not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

#[laravel::test]
async fn the_headless_panel_serves_agents_and_no_browser() {
    let base = support::scratch_dir("headless");
    // A kit of the app's own, which backroom's kit route would serve with its own headers.
    let own_kit = base.join("public/vendor/backroom/kit/v1/kit.js");
    std::fs::create_dir_all(own_kit.parent().expect("a parent")).expect("the app's public directory");
    std::fs::write(&own_kit, "export const own = 1\n").expect("the app's kit");
    let url = format!("sqlite://{}?mode=rwc", base.join("headless.sqlite").display());
    let app = support::headless_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    support::people(&app).await;

    // Tokens: a service with no owner, and the admin as a person.
    let service = minted(
        &app,
        "backroom:token service:dispatcher --kind service --role ops --panel operations",
    )
    .await;
    let admin = minted(
        &app,
        "backroom:token user:1 --kind human --role admin --panel operations",
    )
    .await;

    // Read, and dry-run a write.
    let created = app
        .post(format!("{API}/resources/shipments"))
        .token(&admin)
        .json(json!({ "reference": "OPS-1", "status": "pending" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    let id = created.json()["data"]["id"].to_string();
    let listed = app.get(format!("{API}/resources/shipments")).token(&service).await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    assert_eq!(listed.json()["data"][0]["reference"], "OPS-1", "{}", listed.text());
    let dry = app
        .patch(format!("{API}/resources/shipments/records/{id}/dry-run"))
        .token(&service)
        .json(json!({ "status": "delivered" }))
        .await;
    assert_eq!(dry.status(), 200, "{}", dry.text());

    // The service asks; the admin approves over the API; the queue runs it.
    let pending = app
        .post(format!("{API}/resources/shipments/actions/dispatch"))
        .token(&service)
        .json(json!({ "target_ids": [id] }))
        .await;
    assert_eq!(pending.status(), 202, "{}", pending.text());
    let approval = pending.json()["approval_id"].as_str().expect("an approval").to_owned();
    let approved = app
        .post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await;
    assert_eq!(approved.status(), 200, "{}", approved.text());
    let run = app.get(format!("{API}/approvals/{approval}")).token(&service).await;
    let run_id = run.json()["data"]["run_id"].as_str().expect("a run").to_owned();
    let run = app.get(format!("{API}/runs/{run_id}")).token(&service).await;
    assert_eq!(run.status(), 200, "{}", run.text());
    let run = run.json()["data"].clone();
    assert_eq!(run["status"], "succeeded", "{run}");
    assert!(run["result"]["open"].is_null(), "no browser to open: {run}");
    assert_eq!(run["result"]["visit"]["id"], json!(id), "{run}");
    assert_eq!(run["result"]["data"]["dispatched"], 1, "{run}");

    let audit = app.get(format!("{API}/audit")).token(&admin).await;
    assert_eq!(audit.status(), 200, "{}", audit.text());
    let events: Vec<String> = audit.json()["data"]
        .as_array()
        .expect("audit rows")
        .iter()
        .filter_map(|row| row["event"].as_str().map(str::to_owned))
        .collect();
    for event in ["approval.requested", "approval.approved", "action.executed"] {
        assert!(events.iter().any(|seen| seen == event), "{event} in {events:?}");
    }

    let tools = app
        .post(MCP)
        .token(&service)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    assert_eq!(tools.status(), 200, "{}", tools.text());
    let names: Vec<Value> = tools.json()["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].clone())
        .collect();
    assert!(names.contains(&json!("shipments_action_dispatch")), "{names:?}");

    for path in ["/admin", "/operations", "/vendor/backroom/app/app.js"] {
        assert_eq!(app.get(path).await.status(), 404, "{path}");
    }
    // backroom's browser routes aren't registered: the app's own kit comes from its static files,
    // without the kit route's caching, and the directory is the static files' redirect.
    let kit = app.get("/vendor/backroom/kit/v1/kit.js").await;
    assert_eq!(kit.status(), 200);
    assert_eq!(kit.text(), "export const own = 1\n");
    assert_ne!(kit.header("cache-control"), Some("public, no-cache"));
    assert_eq!(app.get("/vendor/backroom").await.status(), 307);

    // The CLI, against the app served on a socket.
    let bin = cli_binary();
    app.boot().await.expect("booted");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let origin = format!("http://{}", listener.local_addr().expect("an address"));
    let router = app.clone().into_router();
    tokio::spawn(async move { axum_serve(listener, router).await });
    let api_base = format!("{origin}{API}");

    let saved = base.join("cli-login");
    let login = cli(
        &bin,
        &saved,
        &["login", "--url", &origin, "--token-stdin", "--api-base", &api_base],
        Some(&service),
        &[],
    )
    .await;
    assert_eq!(login["actor"], "service:dispatcher", "{login}");
    let listed = cli(&bin, &saved, &["list", "shipments"], None, &[]).await;
    assert!(listed.to_string().contains("OPS-1"), "{listed}");

    let bare = base.join("cli-env");
    let schema = cli(
        &bin,
        &bare,
        &["--url", &origin, "--api-base", &api_base, "schema"],
        None,
        &[("BACKROOM_TOKEN", &service)],
    )
    .await;
    assert_eq!(schema["actor"]["id"], "service:dispatcher", "{schema}");
    let listed = cli(
        &bin,
        &bare,
        &["--url", &origin, "--api-base", &api_base, "list", "shipments"],
        None,
        &[("BACKROOM_TOKEN", &service)],
    )
    .await;
    assert!(listed.to_string().contains("OPS-1"), "{listed}");
    assert!(!bare.join("config").exists(), "nothing saved");
}

/// Serves `router` on `listener` until the test ends.
async fn axum_serve(listener: tokio::net::TcpListener, router: laravel::axum::Router) {
    laravel::axum::serve(listener, router).await.expect("served");
}

#[laravel::test]
async fn openapi_uses_the_headless_panel_and_agent_projection() {
    let base = support::scratch_dir("headless-openapi");
    let url = format!("sqlite://{}?mode=rwc", base.join("headless.sqlite").display());
    let app = support::headless_on(&url, &base).create();
    app.command("migrate").await.assert_successful();
    let run = app
        .command("backroom:openapi --panel operations --surface api --kind agent --role ops")
        .await;
    run.assert_successful();
    let doc: Value = serde_json::from_str(run.output()).unwrap();
    assert_eq!(doc["servers"][0]["url"], API);
    let list = &doc["paths"]["/resources/shipments"]["get"];
    let schema = &list["responses"]["200"]["content"]["application/json"]["schema"];
    let fields = &schema["allOf"][1]["properties"]["data"]["items"]["properties"];
    for field in ["id", "reference", "status", "carrier_id"] {
        assert!(fields[field].is_object(), "{field}");
    }
    drop(app);
    std::fs::remove_dir_all(base).unwrap();
}
