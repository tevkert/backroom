//! Run from a standalone SQLite application linked only to the extracted packages, with
//! `backroom/ai` on: the installed web panel serves the drawer, and a prompt sent as the panel
//! sends it streams back a request for approval.
use std::net::SocketAddr;

use backroom::AccessMode;
use fixture::models::{Shipment, User};
use futures::stream;
use laravel::Application;
use laravel::ai::{
    FinishReason, StepEvent, StepRequest, StepResponse, StepStream, TextProvider, ToolCall, custom_provider,
};
use laravel::auth::Auth;
use laravel::axum::body::{Body, to_bytes};
use laravel::axum::extract::ConnectInfo;
use laravel::axum::http::{Request, Response};
use laravel::model::{self, create};
use laravel::routing::Params;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use tower::ServiceExt;

laravel::db::migrations!(fn migrations = "database/migrations");

const API: &str = "/admin/api/v2";

/// A provider that asks for one shipment to be marked delivered.
#[derive(Clone)]
struct Scripted;

impl TextProvider for Scripted {
    async fn stream_step(&self, _: &StepRequest) -> laravel::Result<StepStream> {
        let mut step = StepResponse::text("", "custom", "scripted");
        step.finish_reason = FinishReason::ToolCalls;
        step.tool_calls = vec![ToolCall {
            id: "call_1".into(),
            name: "shipments_action_mark_delivered".into(),
            arguments: json!({ "target_ids": [1], "input": {} }),
            result_id: None,
        }];
        Ok(Box::pin(stream::iter([Ok(StepEvent::Finish(step))])))
    }
}

async fn sign_in(Params(id): Params<i64>, auth: Auth<User>) -> laravel::Result<&'static str> {
    auth.login(&User::find_or_fail(id).await?).await?;
    Ok("signed in")
}

fn app() -> Application {
    let panel = fixture::admin::panel()
        .guardrails(|g| g.mutations_per_hour(5))
        .assistant(|a| {
            a.roles(["ops"])
                .max_mode(AccessMode::Standard)
                .resources(["shipments"])
                .provider(custom_provider(Scripted))
                .model("scripted")
        });
    Application::configure()
        .with_migrations(migrations())
        .with_providers(|providers| {
            providers.add(panel);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/sign-in/{id}", sign_in);
            });
        })
        .for_testing(std::env::current_dir().unwrap())
        .with_envs([
            ("APP_ENV", "testing"),
            // The files as production serves them: from the binary, compressed.
            ("APP_DEBUG", "false"),
            ("APP_KEY", "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="),
            ("DATABASE_URL", "sqlite::memory:"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("BCRYPT_ROUNDS", "4"),
        ])
        .create()
}

/// A request through the whole application, as a browser on the same origin sends it.
async fn send(app: &Application, method: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> Response<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("sec-fetch-site", "same-origin");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Body::from(body.to_string())).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))));
    app.clone().into_router().oneshot(request).await.unwrap()
}

async fn text(response: Response<Body>) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[laravel::test]
async fn installed_assistant() {
    let app = app();
    app.command("migrate").await.assert_successful();
    app.scope(async || {
        create!(User {
            id: 1,
            name: "Otto Ops",
            email: "ops@example.com",
            password: "password",
            role: "ops"
        })
        .await?;
        create!(Shipment {
            id: 1,
            reference: "INSTALLED-1",
            status: "pending"
        })
        .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    let login = send(&app, "POST", "/sign-in/1", &[], &Value::Null).await;
    assert_eq!(login.status(), 200);
    let cookies: Vec<String> = login
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|header| header.to_str().unwrap().split(';').next().unwrap().to_owned())
        .collect();
    let xsrf = cookies
        .iter()
        .find_map(|cookie| cookie.strip_prefix("XSRF-TOKEN="))
        .expect("an XSRF cookie")
        .replace("%3D", "=")
        .replace("%2B", "+")
        .replace("%2F", "/");
    let cookie = cookies.join("; ");

    // The drawer is a part of its own: in the package compressed, and not in the page's preloads.
    let archive = std::fs::read_to_string(std::env::var("BACKROOM_DISTRIBUTION").unwrap()).unwrap();
    let distribution: Value = serde_json::from_str(&archive).unwrap();
    let drawer = distribution["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"].as_str().unwrap().contains("/AssistantDrawer-"))
        .expect("the drawer's file");
    let codings: Vec<&str> = drawer["encodings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|encoding| encoding["coding"].as_str().unwrap())
        .collect();
    assert_eq!(codings, ["br", "gzip"]);
    let page = send(
        &app,
        "GET",
        "/admin",
        &[("cookie", &cookie), ("accept", "text/html")],
        &Value::Null,
    )
    .await;
    assert_eq!(page.status(), 200);
    let page = text(page).await;
    assert!(
        page.contains("<link rel=\"modulepreload\" href=\"/vendor/backroom/app/core-"),
        "{page}"
    );
    assert!(!page.contains("AssistantDrawer"), "{page}");
    for (accepted, coding) in [("br", Some("br")), ("gzip", Some("gzip")), ("identity", None)] {
        let url = drawer["url"].as_str().unwrap();
        let file = send(&app, "GET", url, &[("accept-encoding", accepted)], &Value::Null).await;
        assert_eq!(file.status(), 200);
        let sent = file
            .headers()
            .get("content-encoding")
            .map(|value| value.to_str().unwrap());
        assert_eq!(sent, coding);
    }

    // A prompt, as the panel sends it.
    let schema = send(
        &app,
        "GET",
        &format!("{API}/schema"),
        &[("cookie", &cookie)],
        &Value::Null,
    )
    .await;
    let schema: Value = serde_json::from_str(&text(schema).await).unwrap();
    let headers = [
        ("cookie", cookie.as_str()),
        ("x-xsrf-token", &xsrf),
        ("x-backroom-identity", schema["identity"].as_str().expect("an identity")),
    ];
    let prompt = json!({ "prompt": "Mark it delivered.", "mode": "standard" });
    let path = format!("{API}/assistant/messages");
    let unsigned = send(&app, "POST", &path, &headers[..1], &prompt).await;
    assert!(unsigned.status().is_client_error(), "{}", unsigned.status());
    let answer = send(&app, "POST", &path, &headers, &prompt).await;
    let kind = answer.headers()["content-type"].to_str().unwrap().to_owned();
    let answer = (answer.status().as_u16(), text(answer).await);
    assert_eq!((answer.0, kind.as_str()), (200, "text/event-stream"), "{}", answer.1);
    let events: Vec<Value> = answer
        .1
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|data| serde_json::from_str(data).unwrap())
        .collect();
    let approval = events
        .iter()
        .find(|event| event["type"] == "approval")
        .unwrap_or_else(|| panic!("a request for approval: {events:?}"));
    assert_eq!(events.last().unwrap()["type"], "done", "{events:?}");
    // Every answer ends in `done`, a failed one too: this one stopped to wait for the approver.
    let ending: Vec<(&str, &str)> = events
        .iter()
        .filter(|event| ["stopped", "error", "done"].contains(&event["type"].as_str().unwrap()))
        .map(|event| {
            (
                event["type"].as_str().unwrap(),
                event["reason"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        ending,
        [("stopped", "pending_approval"), ("done", "stopped")],
        "{events:?}"
    );

    // The request is stored, and nothing changed yet.
    let id = approval["approval_id"].as_str().unwrap().to_owned();
    let (stored, shipment) = app
        .scope(async move || {
            let stored = laravel::db::table("backroom_approvals")
                .filter(laravel::db::col("id").eq(id))
                .value::<String>("status")
                .await?;
            Ok::<_, laravel::Error>((stored, Shipment::find_or_fail(1).await?))
        })
        .await
        .unwrap();
    assert_eq!(stored.as_deref(), Some("pending"));
    assert_eq!(shipment.status, "pending");
}
