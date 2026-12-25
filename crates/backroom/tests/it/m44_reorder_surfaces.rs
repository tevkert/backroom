//! Every surface moves the same way: REST, `Acting`, MCP `{slug}_reorder`; the tool and the
//! manifest's hints only for actors who may reorder; and the record route beside the reorder route.

use crate::common;
use crate::m44_fixtures as fx;

use backroom::ActorKind;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn app() -> Application {
    fx::app()
}

fn tool<'a>(tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name)
}

#[laravel::test(app = app)]
async fn mcp_lists_and_runs_the_tool_only_for_actors_who_may_reorder(app: Application) {
    let (book, ids) = fx::book(&app, "Tools", &[("a", 1024), ("b", 2048), ("c", 3072)]).await;
    let editor = fx::agent(&app, "editor").await;
    let tools = common::mcp_tools(&app, &editor).await;
    let reorder = tool(&tools, "chapters_reorder").expect("listed");
    assert_eq!(reorder["inputSchema"]["required"], json!(["id"]), "{reorder}");
    assert!(reorder["annotations"]["readOnlyHint"] == json!(false), "{reorder}");
    let create = tool(&tools, "chapters_create").expect("create");
    assert!(
        !create["inputSchema"]["required"]
            .as_array()
            .is_some_and(|names| names.contains(&json!("position"))),
        "{create}"
    );
    let reply = common::mcp_call(
        &app,
        &editor,
        "chapters_reorder",
        json!({ "id": ids[2], "after": null }),
    )
    .await;
    assert_eq!(reply["moved"], true, "{reply}");
    assert_eq!(fx::titles(&app, book).await, ["c", "a", "b"]);
    // A stale version answers the current one, as `_update` does.
    let reply = common::mcp_call(
        &app,
        &editor,
        "chapters_reorder",
        json!({ "id": ids[0], "before": null, "expected_version": "stale" }),
    )
    .await;
    let text = reply.to_string();
    assert!(
        text.contains("record_changed") && text.contains("current_version"),
        "{reply}"
    );
    let reader = fx::agent(&app, "reader").await;
    let tools = common::mcp_tools(&app, &reader).await;
    assert!(tool(&tools, "chapters_reorder").is_none());
    assert!(tool(&tools, "books_reorder").is_none());
}

#[laravel::test(app = app)]
async fn acting_moves_as_rest_does(app: Application) {
    let (book, ids) = fx::book(&app, "Acting", &[("a", 1024), ("b", 2048), ("c", 3072)]).await;
    common::token(&app, "user:m44-editor", ActorKind::Human, &["editor"]).await;
    let moved = app
        .scope(async move || {
            let rt = backroom::panel().await?;
            let editor = rt.acting_as(backroom::Actor::human("user:m44-editor").roles(["editor"]));
            let first = editor.reorder("chapters", ids[0]).before(ids[2]).send().await?;
            let second = editor.reorder("chapters", ids[2]).top().send().await?;
            let missing = editor.reorder("chapters", ids[2]).send().await;
            Ok::<_, backroom::BackroomError>((first, second, missing.is_err()))
        })
        .await
        .expect("moved");
    assert!(moved.0.moved && moved.1.moved && moved.2);
    assert_eq!(fx::titles(&app, book).await, ["c", "b", "a"]);
}

#[laravel::test(app = app)]
async fn the_manifest_hints_follow_the_gate(app: Application) {
    let schema = |token: String| {
        let app = &app;
        async move {
            let body: Value = app.get(format!("{}/schema", fx::API)).token(&token).await.json();
            body["resources"]
                .as_array()
                .and_then(|resources| resources.iter().find(|res| res["slug"] == "chapters"))
                .cloned()
        }
    };
    let editor = schema(fx::token(&app, "editor").await).await.expect("chapters");
    assert_eq!(editor["reorder"], json!({ "column": "position", "within": "book_id" }));
    // `creator` lists nothing, so the resource isn't in its manifest at all.
    for role in ["reader", "nopos", "creator"] {
        if let Some(res) = schema(fx::token(&app, role).await).await {
            assert!(res.get("reorder").is_none(), "{role}: {res}");
        }
    }
}

#[laravel::test(app = app)]
async fn the_record_route_still_updates_beside_the_reorder_route(app: Application) {
    let editor = fx::token(&app, "editor").await;
    let (_, ids) = fx::book(&app, "Routes", &[("a", 1024)]).await;
    let response = app
        .patch(format!("{}/resources/chapters/records/{}", fx::API, ids[0]))
        .token(&editor)
        .json(json!({ "title": "renamed" }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    assert_eq!(body["data"]["title"], "renamed");
    let (status, body) = fx::after(&app, &editor, ids[0], None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], false, "{body}");
}

#[laravel::test(app = app)]
async fn openapi_separates_listing_from_get_export_and_reorder(app: Application) {
    for (role, read, reorder) in [
        ("admin", true, true),
        ("unopened", false, true),
        ("reader", true, false),
    ] {
        let run = app
            .command(&format!("backroom:openapi --surface api --kind human --role {role}"))
            .await;
        run.assert_successful();
        let doc: Value = serde_json::from_str(run.output()).unwrap();
        let paths = &doc["paths"];
        assert!(paths["/resources/chapters"]["get"].is_object(), "{role}");
        for path in ["/resources/chapters/records/{id}", "/resources/chapters/export"] {
            assert_eq!(paths[path]["get"].is_object(), read, "{role} {path}");
        }
        assert_eq!(
            paths["/resources/chapters/reorder"]["patch"].is_object(),
            reorder,
            "{role}"
        );
    }
}
