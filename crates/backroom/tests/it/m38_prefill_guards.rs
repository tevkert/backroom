//! A prefill reads what a read of the record would show: a live record only, whatever trash mode
//! the context carries, and another tenant's (legacy) link keys as absent.

use crate::common;

use backroom::prelude::*;
use backroom::{ActorKind, BackroomError, PanelRuntime, Trashed};
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m22b_clients")]
#[derive(Admin)]
pub struct Client {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Client {
    fn options(o: &mut Options<Self>) {
        o.slug("team_clients").tenant(Client::team_id);
    }
}

#[model(table = "m22b_projects")]
#[derive(Admin)]
pub struct Project {
    pub id: i64,
    pub team_id: i64,
    pub client_id: Option<i64>,
    pub code: String,
    pub title: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
    #[belongs_to]
    pub client: BelongsTo<Option<Client>>,
}

#[backroom::resource]
impl ModelResource for Project {
    fn options(o: &mut Options<Self>) {
        o.slug("team_projects").tenant(Project::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Project::client_id);
    }

    fn actions() -> Actions<Self> {
        actions![bill]
    }
}

/// The client the hook sees: its key, `0` for none, `-1` when the caller can't read the field.
async fn bill_client(_: &AdminContext, project: Picked<'_, Project>) -> backroom::Result<Prefill> {
    let client = match project.get(Project::client_id) {
        Some(Some(id)) => id,
        Some(None) => 0,
        None => -1,
    };
    Ok(Prefill::new().set("client", client))
}

/// Bills a project's client.
#[backroom::action(mutating, roles("admin"), prefill = bill_client)]
async fn bill(project: One<Project>, #[input] client: i64) -> backroom::Result<ActionResponse> {
    let _ = (project, client);
    Ok(ActionResponse::message("Billed."))
}

#[model(table = "m38_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub deleted_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn options(o: &mut Options<Self>) {
        o.slug("trash_parcels").global();
    }

    fn actions() -> Actions<Self> {
        actions![label]
    }
}

async fn label_name(_: &AdminContext, parcel: Picked<'_, Parcel>) -> backroom::Result<Prefill> {
    Ok(Prefill::new().set("text", parcel.get(Parcel::name).unwrap_or_default()))
}

/// Prints a parcel's label.
#[backroom::action(mutating, roles("admin"), prefill = label_name)]
async fn label(parcel: One<Parcel>, #[input] text: String) -> backroom::Result<ActionResponse> {
    let _ = (parcel, text);
    Ok(ActionResponse::message("Printed."))
}

/// Roles are the comma-separated `role` without `team:<n>`, which gives the `team_id` claim.
async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    let mut roles = Vec::new();
    let mut team = None;
    for role in user.role.split(',') {
        match role.strip_prefix("team:") {
            Some(n) => team = n.parse::<i64>().ok(),
            None => roles.push(role.to_owned()),
        }
    }
    let human = ResolvedHuman::new(roles);
    Ok(Some(match team {
        Some(team) => human.claim("team_id", team),
        None => human,
    }))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .actor_resolver(resolve)
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(module_path!()),
    )
    .create()
}

async fn person(app: &Application, email: &str, role: &str) -> String {
    let user = common::user(app, email, role).await;
    let roles: Vec<&str> = role.split(',').filter(|role| !role.starts_with("team:")).collect();
    common::token(app, &format!("user:{}", user.id), ActorKind::Human, &roles).await
}

async fn prefill(app: &Application, token: &str, slug: &str, action: &str, id: i64) -> laravel::testing::TestResponse {
    app.get(format!("{API}/resources/{slug}/actions/{action}/prefill/{id}"))
        .token(token)
        .await
}

#[laravel::test(app = app)]
async fn a_prefill_hides_another_tenants_link_key(app: Application) {
    // Team 1's `A1` links its own client; `A2` was linked to team 2's client before tenancy.
    let (acme, globex, a1, a2) = app
        .scope(async move || -> laravel::Result<(i64, i64, i64, i64)> {
            let now = laravel::time::Timestamp::now;
            let client = |team: i64, name: &str| {
                Values::new()
                    .set("team_id", team)
                    .set("name", name.to_owned())
                    .set("created_at", now())
                    .set("updated_at", now())
            };
            let acme = laravel::db::table("m22b_clients")
                .insert_get_id(client(1, "Acme"), "id")
                .await?;
            let globex = laravel::db::table("m22b_clients")
                .insert_get_id(client(2, "Globex"), "id")
                .await?;
            let project = |code: &str, client: i64| {
                Values::new()
                    .set("team_id", 1_i64)
                    .set("client_id", client)
                    .set("code", code.to_owned())
                    .set("title", code.to_owned())
                    .set("created_at", now())
                    .set("updated_at", now())
            };
            let a1 = laravel::db::table("m22b_projects")
                .insert_get_id(project("A1", acme), "id")
                .await?;
            let a2 = laravel::db::table("m22b_projects")
                .insert_get_id(project("A2", globex), "id")
                .await?;
            Ok((acme, globex, a1, a2))
        })
        .await
        .expect("seed");
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;

    let own = prefill(&app, &one, "team_projects", "bill", a1).await;
    own.assert_ok();
    assert_eq!(own.json()["data"], json!({ "client": acme }));
    let legacy = prefill(&app, &one, "team_projects", "bill", a2).await;
    legacy.assert_ok();
    assert_eq!(
        legacy.json()["data"],
        json!({ "client": 0 }),
        "the hook sees no client, as a read shows none"
    );
    // Exempt staff read the key as stored.
    let exempt = prefill(&app, &staff, "team_projects", "bill", a2).await;
    exempt.assert_ok();
    assert_eq!(exempt.json()["data"], json!({ "client": globex }));
}

#[laravel::test(app = app)]
async fn a_trashed_record_has_no_prefill_whatever_the_context_reads(app: Application) {
    let id = app
        .scope(async move || {
            laravel::db::table("m38_parcels")
                .insert_get_id(
                    Values::new()
                        .set("name", "Box".to_owned())
                        .set("status", "open".to_owned())
                        .set("owner", "team".to_owned()),
                    "id",
                )
                .await
        })
        .await
        .expect("parcel");
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let direct = |mode: Trashed| {
        app.scope(async move || {
            let rt: PanelRuntime = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("runtime");
            let actor = Actor::human("user:staff").roles(["platform", "admin"]);
            let ctx = backroom::testing::trashed(&rt.context(actor, Surface::Api, "trace"), mode);
            backroom::approvals::action_prefill(&rt, &ctx, "trash_parcels", "label", &id.to_string()).await
        })
    };
    let live = direct(Trashed::With).await.expect("a live record prefills");
    assert_eq!(Value::Object(live), json!({ "text": "Box" }));

    app.scope(async move || {
        laravel::db::table("m38_parcels")
            .filter(laravel::db::col("id").eq(id))
            .update(Values::new().set("deleted_at", laravel::time::Timestamp::now()))
            .await
    })
    .await
    .expect("trashed");
    prefill(&app, &staff, "trash_parcels", "label", id)
        .await
        .assert_status(404);
    for mode in [Trashed::With, Trashed::Only] {
        let refused = direct(mode).await;
        assert!(matches!(refused, Err(BackroomError::NotFound)), "{mode:?}: {refused:?}");
    }
}
