//! The `Approvals` link. `manifest.panel.has_approvals` from configuration alone (so the
//! `/schema` ETag never moves with data), and `/inbox.has_approvals`, which also reveals a
//! request the viewer can see.

use crate::common::{self, User};
use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use backroom::{AccessMode, Acting, Token};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const DESK: &str = "/desk/api/v2";

/// A note an action may hold for approval.
pub mod fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Note {
        pub id: i64,
        pub title: String,
        pub status: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    /// Waits for an admin, whoever asks.
    #[backroom::action(mutating, roles("admin"), approval(by("admin")))]
    async fn publish(_notes: Targets<Note>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Published."))
    }

    #[backroom::resource]
    impl ModelResource for Note {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![publish]
        }
    }
}

/// A hand-written action whose `approval()` holds everyone's request, without overriding
/// `may_require_approval`.
pub mod hand {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(table = "articles")]
    #[derive(Admin)]
    pub struct Memo {
        pub id: i64,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    pub struct Escalate;

    impl Action for Escalate {
        type Input = NoInput;

        fn name(&self) -> &'static str {
            "escalate"
        }
        fn label(&self) -> &'static str {
            "Escalate"
        }
        fn description(&self) -> &'static str {
            "Always waits for an admin."
        }
        fn side_effect(&self) -> SideEffect {
            SideEffect::Mutating
        }
        fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        }
        fn allowed_roles(&self) -> &'static [&'static str] {
            &["admin"]
        }
        fn run<'a>(
            &'a self,
            _: &'a AdminContext,
            _: Vec<String>,
            _: NoInput,
        ) -> futures::future::BoxFuture<'a, backroom::Result<ActionResponse>> {
            Box::pin(async { Ok(ActionResponse::message("Escalated.")) })
        }
    }

    impl backroom::ModelAction<Memo> for Escalate {}

    #[backroom::resource]
    impl ModelResource for Memo {
        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![Escalate]
        }
    }
}

/// A session-only panel (not `main`: no Bearer API or MCP) with the test articles, whose
/// destructive `purge` waits only when a person's `Standard` agent asks: for that person.
fn desk() -> BackroomPanel {
    common::panel().id("desk").web_path("/desk")
}

fn desk_app() -> Application {
    common::configure_with(desk()).create()
}

fn desk_with_approval_action_app() -> Application {
    common::configure_with(desk().discover(fx::MODULE)).create()
}

async fn schema(app: &Application, user: &User) -> (Value, String) {
    let response = app.get(format!("{DESK}/schema")).acting_as(user).await;
    response.assert_ok();
    let etag = response.header("etag").expect("an ETag").to_owned();
    (response.json(), etag)
}

async fn inbox(app: &Application, user: &User) -> Value {
    let response = app.get(format!("{DESK}/inbox")).acting_as(user).await;
    response.assert_ok();
    response.json()
}

/// Nothing configured, then an agent's request (in process, with no token surface).
#[laravel::test(app = desk_app)]
async fn a_request_reveals_approvals_without_moving_the_schema(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let editor = common::user(&app, "editor@example.com", "editor").await;
    let (before, etag) = schema(&app, &admin).await;
    assert_eq!(before["panel"]["has_approvals"], false, "{}", before["panel"]);
    assert_eq!(inbox(&app, &admin).await["has_approvals"], false);

    let draft = common::article(&app, "Draft", "draft").await;
    let owner = admin.id;
    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let token = Token::delegated(owner, "sweeper")
                .role("admin")
                .mode(AccessMode::Standard);
            let bot: Acting = panel.mint(token).await?.acting;
            let request: ActionRequest = serde_json::from_value(json!({ "target_ids": [draft.id.to_string()] }))?;
            bot.resource("articles").run("purge", request).await
        })
        .await
        .expect("requested");
    assert!(format!("{receipt:?}").contains("Pending"), "{receipt:?}");

    // Its owner may decide it: the link shows, and `/schema` didn't move.
    let counts = inbox(&app, &admin).await;
    assert_eq!(counts["approvals_waiting"], 1, "{counts}");
    assert_eq!(counts["has_approvals"], true, "{counts}");
    let (after, same) = schema(&app, &admin).await;
    assert_eq!(same, etag, "an approval row never changes the manifest");
    assert_eq!(after["panel"]["has_approvals"], false);
    // The editor sees no request of anyone's: still hidden.
    assert_eq!(inbox(&app, &editor).await["has_approvals"], false);

    // Decided, it waits on nobody, but the admin still sees it in History: the one-row read
    // keeps the link.
    let waiting = app
        .get(format!("{DESK}/approvals?view=waiting"))
        .acting_as(&admin)
        .await
        .json();
    let id = waiting["data"][0]["id"].as_str().expect("the request").to_owned();
    app.post(format!("{DESK}/approvals/{id}/reject"))
        .acting_as(&admin)
        .json(json!({ "reason": "not now" }))
        .await
        .assert_ok();
    let counts = inbox(&app, &admin).await;
    assert_eq!(counts["approvals_waiting"], 0, "{counts}");
    assert_eq!(counts["has_approvals"], true, "history only: {counts}");
    assert_eq!(inbox(&app, &editor).await["has_approvals"], false);
    assert_eq!(schema(&app, &admin).await.1, etag);
}

/// An action that may hold a person's request.
#[laravel::test(app = desk_with_approval_action_app)]
async fn an_action_that_may_require_approval_shows_approvals(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let (manifest, _) = schema(&app, &admin).await;
    assert_eq!(manifest["panel"]["has_approvals"], true);
    assert_eq!(inbox(&app, &admin).await["has_approvals"], true);
}

/// A token surface.
#[laravel::test(app = common::create)]
async fn a_panel_with_a_bearer_api_shows_approvals(app: Application) {
    let admin = common::user(&app, "admin@example.com", "admin").await;
    let manifest = app.get("/admin/api/v2/schema").acting_as(&admin).await.json();
    assert_eq!(manifest["panel"]["has_approvals"], true);
    let counts = app.get("/admin/api/v2/inbox").acting_as(&admin).await.json();
    assert_eq!(counts["has_approvals"], true, "{counts}");
}

fn desk_with_hand_written_action_app() -> Application {
    common::configure_with(desk().discover(fx::MODULE).discover(hand::MODULE)).create()
}

/// `inspect` warns about a person's approval that `may_require_approval` doesn't announce,
/// in JSON and in text; not for a macro action, and not for an agent.
#[laravel::test(app = desk_with_hand_written_action_app)]
async fn inspect_warns_about_an_unannounced_approval(app: Application) {
    let runtime = app
        .resolve::<backroom::PanelRegistry>()
        .await
        .get("desk")
        .expect("the desk panel")
        .clone();
    let action = |report: &Value, name: &str| {
        report["actions"]
            .as_array()
            .and_then(|actions| actions.iter().find(|action| action["name"] == name))
            .cloned()
            .unwrap_or_default()
    };
    let inspect = |slug: &'static str, actor: &'static str| {
        let runtime = runtime.clone();
        async move {
            backroom::inspect::inspect(&runtime, slug, backroom::inspect::parse_actor(actor).expect("actor"))
                .await
                .expect("report")
        }
    };

    let person = inspect("memos", "human:admin").await;
    let escalate = action(&person, "escalate");
    assert_eq!(escalate["may_require_approval"], false, "{escalate}");
    assert!(
        escalate["warning"]
            .as_str()
            .is_some_and(|text| text.contains("may_require_approval")),
        "{escalate}"
    );
    let text = backroom::inspect::render(&person);
    assert!(
        text.contains("    warning: approval() holds people's requests"),
        "{text}"
    );

    let agent = inspect("memos", "agent:admin").await;
    assert_eq!(
        action(&agent, "escalate")["warning"],
        Value::Null,
        "an agent asks through a token surface"
    );
    assert!(!backroom::inspect::render(&agent).contains("warning:"));

    let announced = inspect("notes", "human:admin").await;
    let publish = action(&announced, "publish");
    assert_eq!(publish["may_require_approval"], true, "{publish}");
    assert_eq!(publish["warning"], Value::Null, "{publish}");
}

/// Two teams' jobs on a tenant-scoped, session-only panel (no token surface, no action that
/// announces an approval): a `Standard` agent's destructive `archive` waits for its owner.
pub mod team {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;
    use serde_json::Value;

    pub const MODULE: &str = module_path!();

    #[model(table = "m22b_projects")]
    #[derive(Admin)]
    pub struct Job {
        pub id: i64,
        pub team_id: i64,
        pub code: String,
        pub title: String,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }

    /// Destructive, so a `Standard` agent's run waits for its owner.
    #[backroom::action(destructive, roles("admin"))]
    async fn archive(_jobs: Targets<Job>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Archived."))
    }

    #[backroom::resource]
    impl ModelResource for Job {
        fn options(o: &mut Options<Self>) {
            o.tenant(Job::team_id);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![archive]
        }
    }

    /// Roles are the comma-separated `role` without `team:<n>`, which gives the `team_id` claim.
    pub async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
        let Some(id) = user_id.as_i64() else {
            return Ok(None);
        };
        let Some(user) = crate::common::User::find(id).await? else {
            return Ok(None);
        };
        let mut human = ResolvedHuman::new(user.role.split(',').filter(|role| !role.starts_with("team:")));
        if let Some(team) = user.role.split(',').find_map(|role| role.strip_prefix("team:")) {
            human = human.claim("team_id", team.parse::<i64>().expect("a team number"));
        }
        Ok(Some(human))
    }

    pub fn panel() -> BackroomPanel {
        BackroomPanel::new("Teams")
            .id("teams")
            .web_path("/teams")
            .admin_roles(["admin"])
            .actor_resolver(resolve)
            .tenancy(Tenancy::claim("team_id"))
            .discover(MODULE)
    }
}

fn teams_app() -> Application {
    common::configure_with(team::panel()).create()
}

/// Another tenant's request, waiting or decided, never shows `Approvals`.
#[laravel::test(app = teams_app)]
async fn another_tenants_request_keeps_approvals_hidden(app: Application) {
    const TEAMS: &str = "/teams/api/v2";
    let now = laravel::time::Timestamp::now();
    let job = |team: i64, code: &str| {
        laravel::db::Values::new()
            .set("team_id", team)
            .set("code", code.to_owned())
            .set("title", code.to_owned())
            .set("created_at", now)
            .set("updated_at", now)
    };
    let target = app
        .scope(async move || {
            common::insert_rows("m22b_projects", vec![job(1, "J-1")]).await?;
            team::Job::query().filter(team::Job::code.eq("J-1")).first().await
        })
        .await
        .expect("inserted")
        .expect("the job")
        .id
        .to_string();
    let one = common::user(&app, "one@example.com", "admin,team:1").await;
    let two = common::user(&app, "two@example.com", "admin,team:2").await;
    let inbox = |user: &User| app.get(format!("{TEAMS}/inbox")).acting_as(user);
    let schema = app.get(format!("{TEAMS}/schema")).acting_as(&one).await.json();
    assert_eq!(schema["panel"]["has_approvals"], false, "{}", schema["panel"]);

    let owner = one.id;
    let receipt = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let bot: Acting = panel
                .mint(
                    Token::delegated(owner, "sweeper")
                        .role("admin")
                        .mode(AccessMode::Standard),
                )
                .await?
                .acting;
            let request: ActionRequest = serde_json::from_value(json!({ "target_ids": [target] }))?;
            bot.resource("jobs").run("archive", request).await
        })
        .await
        .expect("requested");
    assert!(format!("{receipt:?}").contains("Pending"), "{receipt:?}");
    assert_eq!(inbox(&one).await.json()["has_approvals"], true);
    let other = inbox(&two).await.json();
    assert_eq!(other["approvals_waiting"], 0, "{other}");
    assert_eq!(
        other["has_approvals"], false,
        "team 2's admin sees no team 1 request: {other}"
    );

    // Decided, it is history for team 1 and still nothing for team 2.
    let waiting = app
        .get(format!("{TEAMS}/approvals?view=waiting"))
        .acting_as(&one)
        .await
        .json();
    let id = waiting["data"][0]["id"].as_str().expect("the request").to_owned();
    app.post(format!("{TEAMS}/approvals/{id}/reject"))
        .acting_as(&one)
        .json(json!({ "reason": "not now" }))
        .await
        .assert_ok();
    assert_eq!(inbox(&one).await.json()["has_approvals"], true);
    assert_eq!(inbox(&two).await.json()["has_approvals"], false);
}
