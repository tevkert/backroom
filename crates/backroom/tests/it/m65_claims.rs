use crate::{common, m65_fixtures::*};
use backroom::prelude::*;
use laravel::testing::prelude::*;

pub async fn schema(app: &Application, token: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await.assert_ok().json();
    let resources = schema["resources"].as_array().unwrap();
    assert!(
        resources
            .iter()
            .filter(|r| r["slug"] != "tickets")
            .all(|r| r.get("transitions").is_none())
    );
    resources.iter().find(|r| r["slug"] == "tickets").unwrap().clone()
}

#[laravel::test(app = app)]
async fn person_and_delegate_claim_and_release_as_the_owner(app: Application) {
    let owner = admin(&app).await;
    let other = common::token(&app, "user:17", ActorKind::Human, &["admin"]).await;
    let agent = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(Token::delegated(42, "desk").roles(["admin"]))
                .await
        })
        .await
        .unwrap();
    let raw = agent.secret.expose();
    let id = seed(&app, "desk").await;
    let empty = act(&app, &owner, "release", &[&id]).await;
    assert_eq!(empty.status(), 403, "{}", empty.text());
    assert!(empty.text().contains("Not while Assignee is empty."));
    for token in [&owner[..], raw] {
        let preview = act(&app, token, "claim/dry-run", &[&id]).await.assert_ok().json();
        assert_eq!(preview["changes"][0]["fields"]["assignee_id"]["after"], 42, "{preview}");
        act(&app, token, "claim", &[&id]).await.assert_ok();
        assert_eq!(read(&app, &id).await.assignee_id, Some(42));
        for (actor, action, why) in [
            (&other, "release", "Not while Assignee is someone else."),
            (&owner, "claim", "Not while Assignee is set."),
            (&owner, "take", "Assignee is already you."),
        ] {
            let refused = act(&app, actor, action, &[&id]).await;
            assert_eq!(refused.status(), 403, "{}", refused.text());
            assert!(refused.text().contains(why), "{}", refused.text());
        }
        act(&app, &owner, "release", &[&id]).await.assert_ok();
        assert_eq!(read(&app, &id).await.assignee_id, None);
    }
    let run = queued(&app, raw, "reserve", &[&id]).await;
    let done = deliver(&app, &run).await;
    assert_eq!(
        done.status,
        backroom::runs::RunStatus::Succeeded,
        "{:?}",
        done.error_json
    );
    assert_eq!(read(&app, &id).await.assignee_id, Some(42));
    act(&app, raw, "release", &[&id]).await.assert_ok();
}

#[laravel::test(app = app)]
async fn keyless_and_undecodable_actors_cannot_claim(app: Application) {
    let id = seed(&app, "keyless").await;
    for (actor, kind, role) in [
        ("agent:desk", ActorKind::Agent, "scoped"),
        ("service:desk", ActorKind::Service, "scoped"),
        ("user:unknown", ActorKind::Human, "admin"),
    ] {
        let token = common::token(&app, actor, kind, &[role]).await;
        let resource = schema(&app, &token).await;
        assert!(!resource["transitions"].to_string().contains("claim"));
        assert!(!resource["actions"].to_string().contains("claim"));
        if kind != ActorKind::Human {
            assert!(
                !json!(common::mcp_tools(&app, &token).await)
                    .to_string()
                    .contains("tickets_action_claim")
            );
        }
        let response = act(&app, &token, "claim", &[&id]).await;
        assert_eq!(response.status(), 403, "{}", response.text());
        assert_eq!(
            response.json()["error"]["key"],
            "refusal.no_actor_key",
            "{}",
            response.text()
        );
        assert_eq!(read(&app, &id).await.assignee_id, None);
    }
}

#[laravel::test(app = app)]
async fn graphs_and_tool_descriptions_follow_action_admission(app: Application) {
    let token = admin(&app).await;
    let resource = schema(&app, &token).await;
    let assignee = &resource["transitions"][1];
    assert_eq!(assignee["column"], "assignee_id");
    assert_eq!(
        assignee["edges"][2],
        json!({"action":"claim","from":[null],"to":null,"to_actor":true})
    );
    assert_eq!(
        assignee["edges"][3],
        json!({"action":"release","from":[],"from_actor":true,"to":null})
    );
    let limited = common::token(&app, "user:limited", ActorKind::Human, &["limited"]).await;
    let limited = schema(&app, &limited).await;
    assert_eq!(limited["transitions"].as_array().unwrap().len(), 1);
    assert_eq!(limited["transitions"][0]["edges"].as_array().unwrap().len(), 2);
    let agent = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(Token::delegated(42, "helper").roles(["admin"]))
                .await
        })
        .await
        .unwrap();
    let tools = agent.acting.tools().only([
        "tickets_action_cancel",
        "tickets_action_claim",
        "tickets_action_release",
    ]);
    let tools = app.scope(async || tools.list().await).await.unwrap();
    for sentence in [
        "It moves `status` from `pending` or `confirmed` to `cancelled`; it refuses other records.",
        "It sets `assignee_id` from empty to you.",
        "It sets `assignee_id` from you to empty.",
    ] {
        assert!(
            tools.iter().any(|tool| tool.description.contains(sentence)),
            "{tools:?}"
        );
    }
}
