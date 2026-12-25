//! The tenancy intersection and create stamping. Two teams (1 and 2); projects,
//! clients and labels belong to a team, countries are global. People hold `team:<n>` in their
//! role string for the `team_id` claim; `platform` is exempt.

use crate::common;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::Values;
use laravel::model::{BelongsTo, BelongsToMany, model};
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
        o.tenant(Client::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Client::name);
    }
}

#[model(table = "m22b_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Label {
    fn options(o: &mut Options<Self>) {
        o.tenant(Label::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Label::id);
        f.field(Label::name);
        f.field(Label::team_id);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["linker"], Ops::READ)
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
    #[belongs_to_many(table = "m22b_project_labels")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Project {
    fn options(o: &mut Options<Self>) {
        o.tenant(Project::team_id)
            .search(Project::title)
            .subtitle(Project::client_id)
            .group_by(Project::client_id)
            .row_tone(field(Project::client_id).is_null(), Tone::Neutral, "No client");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Project::title);
        f.field(Project::code).rules(rules![unique]);
        f.field(Project::team_id);
        f.field(Project::client_id);
        // Agents' link changes wait for an admin (checked before they wait).
        f.many(Project::labels)
            .approval(ApprovalRule::by(["admin"]).bots_only());
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["member"], Ops::READ | Ops::ACTIONS)
            .allow(["linker"], Ops::READ | Ops::UPDATE)
    }

    fn actions() -> Actions<Self> {
        actions![relocate, tally, sign_off]
    }

    /// `moved` moves the row to team 2; `relinked` links it to team 2's client; `labelled` links
    /// team 2's `blue` label.
    async fn after_update(_ctx: &AdminContext, _before: &Self, after: &Self) -> backroom::Result<()> {
        let row = laravel::db::table("m22b_projects").filter(laravel::db::col("id").eq(after.id));
        match after.title.as_str() {
            "moved" => {
                row.update(Values::new().set("team_id", 2_i64)).await?;
            }
            "relinked" => {
                let globex = laravel::db::table("m22b_clients")
                    .filter(laravel::db::col("name").eq("Globex"))
                    .value::<i64>("id")
                    .await?;
                row.update(Values::new().set("client_id", globex)).await?;
            }
            "labelled" => {
                let blue = laravel::db::table("m22b_labels")
                    .filter(laravel::db::col("name").eq("blue"))
                    .value::<i64>("id")
                    .await?;
                laravel::db::table("m22b_project_labels")
                    .insert(Values::new().set("project_id", after.id).set("label_id", blue))
                    .await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// `hooked` also links team 2's `blue` label (which is refused).
    async fn after_attach(
        _ctx: &AdminContext,
        parent: &Self,
        _relation: &str,
        _keys: &[Value],
    ) -> backroom::Result<()> {
        if parent.title == "hooked" {
            let blue = laravel::db::table("m22b_labels")
                .filter(laravel::db::col("name").eq("blue"))
                .value::<i64>("id")
                .await?;
            laravel::db::table("m22b_project_labels")
                .insert(Values::new().set("project_id", parent.id).set("label_id", blue))
                .await?;
        }
        Ok(())
    }

    /// An auditor is allowed every row by the hook; the tenancy still intersects it.
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(if ctx.actor.has_role("auditor") {
            Access::Allow
        } else {
            decided
        })
    }
}

/// An action body that moves its targets to team 2 (which is refused).
#[backroom::action(mutating, roles("admin", "platform"))]
async fn relocate(projects: Targets<Project>) -> backroom::Result<ActionResponse> {
    laravel::db::table("m22b_projects")
        .filter(laravel::db::col("id").is_in(projects.keys()))
        .update(Values::new().set("team_id", 2_i64))
        .await?;
    Ok(ActionResponse::message("Moved."))
}

/// Counts its targets, queued (runs stay in their tenant).
#[backroom::action(read_only, roles("admin", "member"), queued)]
async fn tally(projects: Targets<Project>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", projects.len())))
}

/// Signs its targets off once an admin approves (approvals stay in their tenant).
#[backroom::action(read_only, roles("admin", "member"), approval(by("admin")))]
async fn sign_off(projects: Targets<Project>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Signed off {}.", projects.len())))
}

/// A team's document (upload receipts stay in their tenant).
#[model(table = "m22b_briefs")]
#[derive(Admin)]
pub struct Brief {
    pub id: i64,
    pub team_id: i64,
    pub title: String,
    pub doc: Option<String>,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Brief {
    fn options(o: &mut Options<Self>) {
        o.tenant(Brief::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Brief::title);
        f.field(Brief::doc).file(Accept::PDF).directory("briefs");
    }
}

#[model(table = "m22b_countries")]
#[derive(Admin)]
pub struct Country {
    pub id: i64,
    pub name: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Country {
    fn options(o: &mut Options<Self>) {
        o.global();
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Country::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["member"], Ops::READ)
    }
}

/// Roles are the comma-separated `role` without `team:<n>`, which gives the `team_id` claim
/// (`team:x` gives the text `"x"`, no tenant).
pub(crate) async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    let mut roles = Vec::new();
    let mut team: Option<Value> = None;
    for role in user.role.split(',') {
        match role.strip_prefix("team:") {
            Some(n) => team = Some(n.parse::<i64>().map_or_else(|_| json!(n), |n| json!(n))),
            None => roles.push(role.to_owned()),
        }
    }
    let mut human = ResolvedHuman::new(roles);
    if let Some(team) = team {
        human = match team {
            Value::Number(n) => human.claim("team_id", n.as_i64().expect("an integer")),
            other => human.claim("team_id", other.as_str().expect("text")),
        };
    }
    Ok(Some(human))
}

/// A panel of this module's resources only: under tenancy, every resource declares its tenancy.
pub(crate) fn panel() -> BackroomPanel {
    BackroomPanel::new("main")
        .admin_roles(["admin"])
        .actor_resolver(resolve)
        .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
        .discover(module_path!())
}

pub(crate) fn app() -> Application {
    common::configure_with(panel()).create()
}

/// A person with `role` (and `team:<n>` in it for a tenant), as a token.
pub(crate) async fn person(app: &Application, email: &str, role: &str) -> String {
    let user = common::user(app, email, role).await;
    let roles: Vec<&str> = role.split(',').filter(|role| !role.starts_with("team:")).collect();
    common::token(app, &format!("user:{}", user.id), ActorKind::Human, &roles).await
}

/// An agent token with `claims`.
pub(crate) async fn agent(app: &Application, id: &str, roles: &[&str], claims: Value) -> String {
    let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("token minted")
        .secret
        .expose()
        .to_owned()
}

/// Two projects and a client per team, and a country.
pub(crate) async fn seed(app: &Application) {
    app.scope(async move || {
        let now = laravel::time::Timestamp::now;
        let client = |team: i64, name: &str| {
            Values::new()
                .set("team_id", team)
                .set("name", name.to_owned())
                .set("created_at", now())
                .set("updated_at", now())
        };
        common::insert_rows("m22b_clients", vec![client(1, "Acme"), client(2, "Globex")]).await?;
        let project = |team: i64, code: &str, title: &str| {
            Values::new()
                .set("team_id", team)
                .set("code", code.to_owned())
                .set("title", title.to_owned())
                .set("created_at", now())
                .set("updated_at", now())
        };
        common::insert_rows(
            "m22b_projects",
            vec![
                project(1, "A1", "One alpha"),
                project(1, "A2", "One beta"),
                project(2, "B1", "Two alpha"),
                project(2, "B2", "Two beta"),
            ],
        )
        .await?;
        common::insert_rows(
            "m22b_countries",
            vec![
                Values::new()
                    .set("name", "Norway".to_owned())
                    .set("created_at", now())
                    .set("updated_at", now()),
            ],
        )
        .await
    })
    .await
    .expect("seed");
}

pub(crate) async fn project_id(app: &Application, code: &str) -> i64 {
    let code = code.to_owned();
    app.scope(async move || {
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("code").eq(code))
            .value::<i64>("id")
            .await
    })
    .await
    .expect("query")
    .expect("project")
}

/// The sorted titles a project list gives, or its status.
async fn titles(app: &Application, raw: &str, path: &str) -> Result<Vec<String>, u16> {
    let reply = app.get(format!("{API}{path}")).token(raw).await;
    if reply.status() != 200 {
        return Err(reply.status().as_u16());
    }
    let mut titles: Vec<String> = reply.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["title"].as_str().map(str::to_owned))
        .collect();
    titles.sort();
    Ok(titles)
}

fn listed(titles: &[&str]) -> Result<Vec<String>, u16> {
    Ok(titles.iter().map(|title| (*title).to_owned()).collect())
}

#[laravel::test(app = app)]
async fn bound_actors_read_their_tenant_only(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let two = person(&app, "two@example.com", "member,team:2").await;
    let auditor = person(&app, "aud@example.com", "auditor,team:1").await;
    let claimless = person(&app, "none@example.com", "admin").await;
    let texty = person(&app, "texty@example.com", "admin,team:x").await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let bot = agent(&app, "agent:two", &["member"], json!({ "team_id": 2 })).await;

    assert_eq!(
        titles(&app, &one, "/resources/projects").await,
        listed(&["One alpha", "One beta"])
    );
    assert_eq!(
        titles(&app, &two, "/resources/projects").await,
        listed(&["Two alpha", "Two beta"])
    );
    // The hook allows every row; the tenancy still intersects it.
    assert_eq!(
        titles(&app, &auditor, "/resources/projects").await,
        listed(&["One alpha", "One beta"])
    );
    assert_eq!(
        titles(&app, &bot, "/resources/projects").await,
        listed(&["Two alpha", "Two beta"])
    );
    // No tenant (or one of the wrong kind): denied on tenant-bound resources, reads global ones.
    assert_eq!(titles(&app, &claimless, "/resources/projects").await, Err(403));
    assert_eq!(titles(&app, &texty, "/resources/projects").await, Err(403));
    app.get(format!("{API}/resources/countries"))
        .token(&claimless)
        .await
        .assert_ok();
    // Exempt staff see every tenant.
    assert_eq!(
        titles(&app, &staff, "/resources/projects").await,
        listed(&["One alpha", "One beta", "Two alpha", "Two beta"])
    );

    // Another tenant's record is not found, also by search and count.
    let b1 = project_id(&app, "B1").await;
    app.get(format!("{API}/resources/projects/records/{b1}"))
        .token(&one)
        .await
        .assert_status(404);
    assert_eq!(
        titles(&app, &one, "/resources/projects?q=alpha").await,
        listed(&["One alpha"])
    );
    let counted = app
        .get(format!("{API}/resources/projects?count=true"))
        .token(&one)
        .await;
    assert_eq!(counted.json()["total"], 2, "{}", counted.text());
}

#[laravel::test(app = app)]
async fn creates_stamp_the_tenant_and_global_resources_stay_read_only(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let staff_two = person(&app, "staff2@example.com", "platform,admin,team:2").await;

    let created = app
        .post(format!("{API}/resources/projects"))
        .token(&one)
        .json(json!({ "title": "One gamma", "code": "A3" }))
        .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["team_id"], 1, "{}", created.text());
    // Nobody writes the tenant column.
    let refused = app
        .post(format!("{API}/resources/projects"))
        .token(&one)
        .json(json!({ "title": "Sneaky", "code": "A4", "team_id": 2 }))
        .await;
    refused.assert_status(403);

    // An exempt actor creates in the tenant its claim names, and needs one.
    let stamped = app
        .post(format!("{API}/resources/projects"))
        .token(&staff_two)
        .json(json!({ "title": "Two gamma", "code": "B3" }))
        .await;
    stamped.assert_status(201);
    assert_eq!(stamped.json()["data"]["team_id"], 2);
    let claimless = app
        .post(format!("{API}/resources/projects"))
        .token(&staff)
        .json(json!({ "title": "Nowhere", "code": "Z1" }))
        .await;
    claimless.assert_status(403);
    let schema = app.get(format!("{API}/schema")).token(&staff).await.json();
    let projects = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "projects")
        .cloned()
        .expect("projects");
    assert_eq!(projects["abilities"]["create"], false, "{projects}");
    assert_eq!(projects["abilities"]["update"], true, "{projects}");

    // Global resources: bound actors read them; only exempt actors write them.
    app.post(format!("{API}/resources/countries"))
        .token(&one)
        .json(json!({ "name": "Sweden" }))
        .await
        .assert_status(403);
    app.post(format!("{API}/resources/countries"))
        .token(&staff)
        .json(json!({ "name": "Sweden" }))
        .await
        .assert_status(201);
}

async fn client_id(app: &Application, name: &str) -> i64 {
    let name = name.to_owned();
    app.scope(async move || {
        laravel::db::table("m22b_clients")
            .filter(laravel::db::col("name").eq(name))
            .value::<i64>("id")
            .await
    })
    .await
    .expect("query")
    .expect("client")
}

#[laravel::test(app = app)]
async fn writes_keep_the_tenant_and_links_inside_it(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let a1 = project_id(&app, "A1").await;
    let acme = client_id(&app, "Acme").await;
    let globex = client_id(&app, "Globex").await;
    let patch = |raw: &str, body: Value| {
        app.patch(format!("{API}/resources/projects/records/{a1}"))
            .token(raw)
            .json(body)
    };

    // A link inside the tenant is fine; another tenant's record is not, even for exempt staff.
    patch(&one, json!({ "client_id": acme })).await.assert_ok();
    let bound = patch(&one, json!({ "client_id": globex })).await;
    bound.assert_status(422);
    let exempt = patch(&staff, json!({ "client_id": globex })).await;
    exempt.assert_status(422);
    assert!(exempt.text().contains("client_id"), "{}", exempt.text());

    // A hook that moves the row, or links it out of its tenant, rolls the write back.
    let moved = patch(&staff, json!({ "title": "moved" })).await;
    moved.assert_status(409);
    let relinked = patch(&staff, json!({ "title": "relinked" })).await;
    relinked.assert_status(409);
    let row = app
        .get(format!("{API}/resources/projects/records/{a1}"))
        .token(&one)
        .await;
    row.assert_ok();
    assert_eq!(row.json()["data"]["title"], "One alpha", "{}", row.text());
    assert_eq!(row.json()["data"]["client_id"], acme);
}

fn on_scratch() -> Application {
    common::configure_scratch(panel()).create()
}

/// Whether a record's link stays in the tenant is looked up to compare it with the request. When
/// that lookup fails, the request still reads, without the comparison.
#[laravel::test(app = on_scratch)]
async fn a_request_reads_when_its_records_cant_be_compared(app: Application) {
    app.command("migrate").await.assert_successful();
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let project = project_id(&app, "A2").await;
    let link = async |client: Option<i64>| {
        app.scope(async move || {
            laravel::db::table("m22b_projects")
                .filter(laravel::db::col("id").eq(project))
                .update(Values::new().set("client_id", client))
                .await
        })
        .await
        .expect("linked");
    };
    link(None).await;
    let bot = agent(&app, "bot-1", &["member"], json!({ "team_id": 1 })).await;
    let asked = app
        .post(format!("{API}/resources/projects/actions/sign_off"))
        .token(&bot)
        .json(json!({ "target_ids": [project] }))
        .await;
    asked.assert_status(202);
    let request = asked.json()["approval_id"].as_str().expect("an approval").to_owned();
    let read = async || {
        let shown = app.get(format!("{API}/approvals/{request}")).token(&one).await;
        shown.assert_ok();
        shown.json()["data"]["changed_since"].clone()
    };
    link(Some(client_id(&app, "Acme").await)).await;
    assert_eq!(
        read().await,
        json!([{ "id": project.to_string(), "fields": ["client_id"] }])
    );
    let rename = async |sql: &'static str| {
        app.scope(async move || laravel::db::default_connection()?.query(sql).statement().await)
            .await
            .expect("renamed");
    };
    rename("ALTER TABLE m22b_clients RENAME TO m22b_clients_away").await;
    let unread = read().await;
    rename("ALTER TABLE m22b_clients_away RENAME TO m22b_clients").await;
    assert_eq!(unread, Value::Null);
}

#[laravel::test(app = app)]
async fn pivots_and_action_bodies_stay_in_the_tenant(app: Application) {
    seed(&app).await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let a1 = project_id(&app, "A1").await;
    app.scope(async move || {
        let now = laravel::time::Timestamp::now;
        let label = |team: i64, name: &str| {
            Values::new()
                .set("team_id", team)
                .set("name", name.to_owned())
                .set("created_at", now())
                .set("updated_at", now())
        };
        common::insert_rows("m22b_labels", vec![label(1, "red"), label(2, "blue")]).await
    })
    .await
    .expect("labels");
    let label = |name: &'static str| {
        app.scope(async move || {
            laravel::db::table("m22b_labels")
                .filter(laravel::db::col("name").eq(name))
                .value::<i64>("id")
                .await
        })
    };
    let red = label("red").await.expect("query").expect("red");
    let blue = label("blue").await.expect("query").expect("blue");

    // Exempt staff see both labels, but link only the project's own tenant's.
    let linked = app
        .patch(format!("{API}/resources/projects/records/{a1}"))
        .token(&staff)
        .json(json!({ "labels": { "add": [red] } }))
        .await;
    linked.assert_ok();
    let crossed = app
        .patch(format!("{API}/resources/projects/records/{a1}"))
        .token(&staff)
        .json(json!({ "labels": { "add": [blue] } }))
        .await;
    crossed.assert_status(422);
    assert!(crossed.text().contains("labels"), "{}", crossed.text());

    // An agent's link waits for approval only inside the project's tenant: another tenant's
    // label is refused before any approval exists, whether the agent can't see it (bound) or can
    // (exempt).
    let attach = |token: String, project: i64, label: i64| {
        app.post(format!("{API}/resources/projects/actions/%40attach.labels"))
            .token(&token)
            .json(json!({ "target_ids": [project.to_string()], "input": { "ids": [label] } }))
    };
    let bot = agent(&app, "bot-1", &["linker"], json!({ "team_id": 1 })).await;
    attach(bot.clone(), a1, blue).await.assert_status(422);
    let platform = agent(&app, "bot-platform", &["platform", "linker"], json!({})).await;
    let foreign = attach(platform, a1, blue).await;
    foreign.assert_status(422);
    assert_eq!(
        foreign.json()["error"]["field_keys"]["ids"][0]["key"],
        "rule.relation_invalid",
        "{}",
        foreign.text()
    );
    assert_eq!(
        common::count_sql(&app, "SELECT COUNT(*) FROM backroom_approvals".to_owned()).await,
        0
    );
    let own = attach(bot, project_id(&app, "A2").await, red).await;
    own.assert_status(202);
    assert_eq!(own.json()["status"], "pending_approval", "{}", own.text());
    // Another tenant can't take the request back, or learn that it exists.
    let two = person(&app, "two@example.com", "admin,team:2").await;
    let request = own.json()["approval_id"].as_str().expect("an approval").to_owned();
    app.post(format!("{API}/approvals/{request}/withdraw"))
        .token(&two)
        .json(json!({}))
        .await
        .assert_status(404);

    // A hook that links another tenant's label is refused, and nothing it wrote stays.
    let a2 = project_id(&app, "A2").await;
    app.scope(async move || {
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("id").eq(a2))
            .update(Values::new().set("title", "hooked"))
            .await
    })
    .await
    .expect("renamed");
    let hooked = app
        .patch(format!("{API}/resources/projects/records/{a2}"))
        .token(&one)
        .json(json!({ "labels": { "add": [red] } }))
        .await;
    hooked.assert_status(409);
    assert_eq!(
        hooked.json()["error"]["key"],
        "refusal.tenant_moved",
        "{}",
        hooked.text()
    );
    assert_eq!(
        common::count_sql(
            &app,
            format!("SELECT COUNT(*) FROM m22b_project_labels WHERE project_id = {a2}")
        )
        .await,
        0
    );

    // So is a record hook's link, on a write that sent no links at all.
    let labelled = app
        .patch(format!("{API}/resources/projects/records/{a2}"))
        .token(&one)
        .json(json!({ "title": "labelled" }))
        .await;
    labelled.assert_status(409);
    assert_eq!(
        labelled.json()["error"]["key"],
        "refusal.tenant_moved",
        "{}",
        labelled.text()
    );
    assert_eq!(
        common::count_sql(
            &app,
            format!("SELECT COUNT(*) FROM m22b_project_labels WHERE project_id = {a2}")
        )
        .await,
        0
    );

    // An action body that moves its target rolls back.
    let moved = app
        .post(format!("{API}/resources/projects/actions/relocate"))
        .token(&one)
        .json(json!({ "target_ids": [a1.to_string()], "input": {} }))
        .await;
    moved.assert_status(409);
    app.get(format!("{API}/resources/projects/records/{a1}"))
        .token(&one)
        .await
        .assert_ok();
}

#[laravel::test(app = app)]
async fn unique_rules_hold_within_a_tenant(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let two = person(&app, "two@example.com", "admin,team:2").await;
    let create = |raw: &str, code: &str| {
        app.post(format!("{API}/resources/projects"))
            .token(raw)
            .json(json!({ "title": "New", "code": code }))
    };
    // Team 2 holds `B1`; team 1 may use it too, and its own `A1` is taken (`422` on the field).
    create(&one, "B1").await.assert_status(201);
    let taken = create(&one, "A1").await;
    taken.assert_status(422);
    assert!(taken.text().contains("code"), "{}", taken.text());
    create(&two, "A1").await.assert_status(201);
}

#[laravel::test(app = app)]
async fn legacy_cross_tenant_links_read_as_empty_to_tones_and_groups(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let (a1, a2) = (project_id(&app, "A1").await, project_id(&app, "A2").await);
    let (acme, globex) = (client_id(&app, "Acme").await, client_id(&app, "Globex").await);
    // Written before tenancy: A2 links to team 2's client.
    app.scope(async move || {
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("id").eq(a1))
            .update(Values::new().set("client_id", acme))
            .await?;
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("id").eq(a2))
            .update(Values::new().set("client_id", globex))
            .await
    })
    .await
    .expect("legacy links");
    // And one team 1 project with no client at all.
    app.scope(async move || {
        let now = laravel::time::Timestamp::now();
        common::insert_rows(
            "m22b_projects",
            vec![
                Values::new()
                    .set("team_id", 1_i64)
                    .set("code", "A3".to_owned())
                    .set("title", "One gamma".to_owned())
                    .set("created_at", now)
                    .set("updated_at", now),
            ],
        )
        .await
    })
    .await
    .expect("a project without a client");
    let listed = app
        .get(format!("{API}/resources/projects?group_by=client_id&per_page=100"))
        .token(&one)
        .await;
    assert_eq!(listed.status(), 200, "{}", listed.text());
    let listed: Value = listed.json();
    // The hidden link reads as no link: the "no client" tone marks it, and it falls in the empty
    // group, so neither names the client. The row still sorts by the key it stores, and the store
    // counts it under that key, so its empty group answers no count (or summaries) rather than one
    // that would leave it out.
    assert_eq!(listed["tones"][a2.to_string()]["label"], "No client", "{listed}");
    assert!(listed["tones"].get(a1.to_string()).is_none(), "{listed}");
    let rows = listed["data"].as_array().expect("rows");
    let at = rows.iter().position(|row| row["id"] == a2).expect("A2");
    let groups = listed["groups"]["items"].as_array().expect("groups");
    assert!(groups.iter().all(|group| group["key"] != globex), "{listed}");
    let run = groups
        .iter()
        .find(|group| {
            let from = group["from"].as_u64().expect("from") as usize;
            (from..from + group["len"].as_u64().expect("len") as usize).contains(&at)
        })
        .expect("A2's run");
    assert_eq!(run["key"], Value::Null, "{listed}");
    assert_eq!(run["count"], Value::Null, "{listed}");
    assert!(
        run.get("summaries")
            .is_none_or(|summaries| summaries.as_object().is_none_or(serde_json::Map::is_empty)),
        "{listed}"
    );
    // A count, where one is given, covers at least the rows its run shows.
    for group in groups {
        if let Some(count) = group["count"].as_u64() {
            assert!(count >= group["len"].as_u64().expect("len"), "{listed}");
        }
    }
}

#[laravel::test(app = app)]
async fn legacy_cross_tenant_links_project_as_null(app: Application) {
    seed(&app).await;
    let one = person(&app, "one@example.com", "admin,team:1").await;
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let (a1, a2) = (project_id(&app, "A1").await, project_id(&app, "A2").await);
    let (acme, globex) = (client_id(&app, "Acme").await, client_id(&app, "Globex").await);
    // Written before tenancy: A2 links to team 2's client.
    app.scope(async move || {
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("id").eq(a1))
            .update(Values::new().set("client_id", acme))
            .await?;
        laravel::db::table("m22b_projects")
            .filter(laravel::db::col("id").eq(a2))
            .update(Values::new().set("client_id", globex))
            .await
    })
    .await
    .expect("legacy links");

    let read = |raw: &str, id: i64| app.get(format!("{API}/resources/projects/records/{id}")).token(raw);
    assert_eq!(read(&one, a1).await.json()["data"]["client_id"], acme);
    let legacy = read(&one, a2).await;
    assert_eq!(legacy.json()["data"]["client_id"], Value::Null, "{}", legacy.text());
    assert_eq!(read(&staff, a2).await.json()["data"]["client_id"], globex);
    let listed = app
        .get(format!("{API}/resources/projects?versions=1"))
        .token(&one)
        .await
        .json();
    assert_eq!(listed["versions"][a2.to_string()], legacy.json()["version"], "{listed}");
    let row = listed["data"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"] == a2)
        .cloned()
        .expect("A2");
    assert_eq!(row["client_id"], Value::Null, "{row}");
    // So does a search hit's subtitle.
    let found = app.get(format!("{API}/search?q=One")).token(&one).await.json();
    let hit = found["data"]
        .as_array()
        .expect("hits")
        .iter()
        .find(|hit| hit["resource"] == "projects" && hit["id"] == a2)
        .cloned()
        .unwrap_or_else(|| panic!("A2 in {found}"));
    assert_eq!(hit["subtitle"], Value::Null, "{hit}");
    // So does a dry run's `before`.
    let dry = app
        .patch(format!("{API}/resources/projects/records/{a2}/dry-run"))
        .token(&one)
        .json(json!({ "client_id": acme }))
        .await;
    dry.assert_ok();
    let change = dry.json()["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["field"] == "client_id")
        .cloned()
        .unwrap_or_else(|| panic!("client_id in {}", dry.text()));
    assert_eq!(change["before"], Value::Null, "{change}");
    assert_eq!(change["after"], acme, "{change}");

    // A write reply hides it too, and the read's version still writes (no false conflict).
    let version = legacy.json()["version"].as_str().expect("a version").to_owned();
    // Staff sees the key. Its version reproduces the old unmasked client hash.
    let old = read(&staff, a2).await.json()["version"].clone();
    assert_ne!(old, version);
    app.patch(format!("{API}/resources/projects/records/{a2}"))
        .token(&one)
        .header("if-match", old.to_string())
        .json(json!({"title":"Two renamed"}))
        .await
        .assert_status(409);
    app.post(format!("{API}/resources/projects/actions/tally"))
        .token(&one)
        .json(json!({"target_ids":[a2.to_string()], "expected_versions":{(a2.to_string()):old}, "input":{}}))
        .await
        .assert_status(409);
    let renamed = app
        .patch(format!("{API}/resources/projects/records/{a2}"))
        .token(&one)
        .header("if-match", format!("\"{version}\""))
        .json(json!({ "title": "Two renamed" }))
        .await;
    renamed.assert_ok();
    assert_eq!(renamed.json()["data"]["client_id"], Value::Null, "{}", renamed.text());
    let fresh = read(&one, a2).await.json()["version"].clone();
    assert_eq!(renamed.json()["version"], fresh);
    let queue = app.scope(async || laravel::queue::fake()).await;
    app.post(format!("{API}/resources/projects/actions/tally"))
        .token(&one)
        .json(json!({"target_ids":[a2.to_string()], "expected_versions":{(a2.to_string()):fresh}, "input":{}}))
        .await
        .assert_status(202);
    drop(queue);
    app.delete(format!("{API}/resources/projects/records/{a2}"))
        .token(&one)
        .header("if-match", fresh.to_string())
        .await
        .assert_successful();
}

#[laravel::test(app = app)]
async fn inspect_and_snapshots_show_the_tenancy(app: Application) {
    use backroom::inspect::{ActorSpec, InspectAs, Inspected};
    let rt = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    app.scope(async move || {
        let hypothetical = |claims: Value| InspectAs::Hypothetical {
            kind: ActorKind::Human,
            roles: vec!["admin".to_owned()],
            read_only: false,
            claims: backroom::claims::Claims::from_json(&claims).expect("claims"),
        };
        let report = async |claims: Value| {
            let Inspected::Actor(actor) = backroom::inspect::resolve(&rt, hypothetical(claims))
                .await
                .expect("resolved")
            else {
                panic!("an actor");
            };
            backroom::inspect::inspect_hypothetical(&rt, "projects", actor)
                .await
                .expect("report")
        };
        // Without a claim the tenant prints symbolically; `--claim` makes it concrete.
        let symbolic = report(json!({})).await;
        assert_eq!(
            symbolic["tenancy"],
            json!({ "tenant": "team_id", "actor": "claim team_id" }),
            "{symbolic}"
        );
        let concrete = report(json!({ "team_id": 7 })).await;
        assert_eq!(concrete["tenancy"]["actor"], "tenant 7", "{concrete}");
        let rendered = backroom::inspect::render(&concrete);
        assert!(
            rendered.contains("tenancy tenant column team_id; actor tenant 7"),
            "{rendered}"
        );
        assert!(concrete.to_string().contains("team_id = 7"), "{concrete}");

        let snapshot = backroom::inspect::snapshot(&rt, &[ActorSpec::new(ActorKind::Human, ["admin"], false)])
            .await
            .expect("snapshot");
        let resources = &snapshot["actors"][0]["resources"];
        assert_eq!(resources["projects"]["tenancy"], "tenant: team_id", "{resources}");
        assert_eq!(resources["countries"]["tenancy"], "global");
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("inspect");
}

#[laravel::test(app = app)]
async fn openapi_requires_the_tenant_and_runs_the_real_access_hook(app: Application) {
    let args = "backroom:openapi --surface api --kind human --role auditor";
    app.command(args).await.assert_exit_code(2);
    let run = app.command(&format!("{args} --claim team_id=123789")).await;
    run.assert_successful();
    assert!(!run.output().contains("123789"));
    let doc: serde_json::Value = serde_json::from_str(run.output()).unwrap();
    assert!(doc["paths"]["/resources/projects"]["get"].is_object());
}

/// A bot that may hold no admin role is told so before it is asked for its tenant.
#[laravel::test(app = app)]
async fn an_admin_bot_is_refused_for_its_role_before_its_tenant(app: Application) {
    let staff = person(&app, "staff@example.com", "platform,admin").await;
    let bot = json!({ "name": "Bot", "actor_id": "agent:bot", "actor_kind": "agent", "roles": ["admin"] });
    let mut keyed = bot.clone();
    keyed["idempotency_key"] = json!("one");
    for body in [bot, keyed] {
        let refused = app.post(format!("{API}/tokens")).token(&staff).json(body).await;
        assert_eq!(refused.status(), 422, "{}", refused.text());
        let fields = refused.json()["error"]["fields"].clone();
        assert!(fields["roles"].is_array() && fields["claims"].is_null(), "{fields}");
    }
    let trusted = MintRequest::new("Bot", ActorKind::Agent)
        .actor_id("agent:bot")
        .roles(["admin"]);
    let refused = app
        .scope(async move || tokens::mint_trusted("test", trusted).await)
        .await
        .expect_err("refused");
    let named: Vec<&String> = refused.fields().expect("fields").keys().collect();
    assert_eq!(named, ["roles"], "{refused}");
}
