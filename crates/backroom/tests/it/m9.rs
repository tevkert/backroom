//! Record versions and `409 record_changed`, related lists, audit subjects (a record's
//! Activity), and approvals by record.

use crate::common;

use crate::common::{count, token};
use backroom::prelude::*;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

#[model]
#[derive(Admin)]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub motto: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Team {
    fn options(o: &mut Options<Self>) {
        o.related(Member::team_id).related(Member::mentor_team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Team::id);
        f.field(Team::name);
        f.field(Team::motto).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::UPDATE)
            .allow(["viewer", "teamonly"], Ops::READ)
    }
}

#[model]
#[derive(Admin)]
pub struct Member {
    pub id: i64,
    pub name: String,
    pub team_id: Option<i64>,
    pub mentor_team_id: Option<i64>,
    pub notes: Option<String>,
    #[serde(skip)]
    pub password: Option<PasswordHash>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub team: BelongsTo<Option<Team>>,
    #[belongs_to]
    pub mentor_team: BelongsTo<Option<Team>>,
}

#[backroom::resource]
impl ModelResource for Member {
    fn fields(f: &mut Fields<Self>) {
        f.field(Member::id);
        f.field(Member::name);
        f.field(Member::team_id);
        f.field(Member::mentor_team_id).read_roles(["admin"]);
        f.field(Member::notes).read_roles(["admin"]);
        f.field(Member::password).password();
        f.field(Member::updated_at).read_roles(["admin"]);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::UPDATE)
            .allow(["viewer", "drafter"], Ops::READ)
            .allow(["deleter"], Ops::UPDATE | Ops::DELETE)
            .scope(["scoped"], Ops::READ, field(Member::name).ne("Hidden"))
            .allow(["scoped"], Ops::UPDATE | Ops::DELETE)
            .scope(["drafter"], Ops::UPDATE, field(Member::name).ne("Locked"))
    }

    fn actions() -> Actions<Self> {
        actions![touch, promote, nudge]
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct Note {
    /// Why.
    pub note: Option<String>,
}

/// Touches the members.
#[backroom::action(mutating, roles("admin"))]
async fn touch(members: Targets<Member>, _input: Note) -> backroom::Result<Value> {
    Ok(json!({ "touched": members.keys().len() }))
}

/// Promotes the members.
#[backroom::action(mutating, roles("admin"), approval(by("admin"), ttl = "2h"))]
async fn promote(members: Targets<Member>, _input: Note) -> backroom::Result<Value> {
    Ok(json!({ "promoted": members.keys().len() }))
}

/// Nudges the members.
#[backroom::action(mutating, roles("admin"), approval(by("admin"), ttl = "1m"))]
async fn nudge(members: Targets<Member>, _input: Note) -> backroom::Result<Value> {
    Ok(json!({ "nudged": members.keys().len() }))
}

fn app() -> Application {
    common::configure_with(BackroomPanel::new("m9").admin_roles(["admin"]).discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn admin(app: &Application) -> String {
    token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn human(app: &Application, role: &str) -> String {
    token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

async fn created(app: &Application, token: &str, slug: &str, body: Value) -> Value {
    let response = app
        .post(format!("{API}/resources/{slug}"))
        .token(token)
        .json(body)
        .await;
    response.assert_status(201);
    response.json()
}

async fn read(app: &Application, token: &str, slug: &str, id: &Value) -> Value {
    let response = app
        .get(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .await;
    response.assert_ok();
    response.json()
}

async fn version(app: &Application, token: &str, slug: &str, id: &Value) -> String {
    read(app, token, slug, id).await["version"]
        .as_str()
        .expect("version")
        .to_owned()
}

async fn patch(
    app: &Application,
    token: &str,
    slug: &str,
    id: &Value,
    if_match: Option<&str>,
    body: Value,
) -> TestResponse {
    let request = app
        .patch(format!("{API}/resources/{slug}/records/{id}"))
        .token(token)
        .json(body);
    match if_match {
        Some(value) => request.header("if-match", value).await,
        None => request.await,
    }
}

async fn delete(app: &Application, token: &str, slug: &str, id: &Value, if_match: Option<&str>) -> TestResponse {
    let request = app.delete(format!("{API}/resources/{slug}/records/{id}")).token(token);
    match if_match {
        Some(value) => request.header("if-match", value).await,
        None => request.await,
    }
}

fn code(response: &TestResponse) -> Value {
    response.json()["error"]["code"].clone()
}

async fn updates(app: &Application) -> i64 {
    count(
        app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.updated' AND outcome = 'ok'",
    )
    .await
}

#[laravel::test(app = app)]
async fn versions_guard_updates_and_deletes(app: Application) {
    let admin = admin(&app).await;
    let made = created(&app, &admin, "teams", json!({ "name": "Red" })).await;
    let id = made["data"]["id"].clone();
    let v0 = made["version"].as_str().expect("create returns a version").to_owned();
    assert_eq!(
        version(&app, &admin, "teams", &id).await,
        v0,
        "the same row has the same version"
    );

    let blue = patch(
        &app,
        &admin,
        "teams",
        &id,
        Some(&format!("\"{v0}\"")),
        json!({ "name": "Blue" }),
    )
    .await;
    blue.assert_ok();
    let v1 = blue.json()["version"]
        .as_str()
        .expect("update returns a version")
        .to_owned();
    assert_ne!(v1, v0);
    assert_eq!(version(&app, &admin, "teams", &id).await, v1);

    let before = updates(&app).await;
    let stale = patch(&app, &admin, "teams", &id, Some(&v0), json!({ "name": "Green" })).await;
    stale.assert_status(409);
    assert_eq!(code(&stale), "record_changed");
    assert_eq!(
        read(&app, &admin, "teams", &id).await["data"]["name"],
        "Blue",
        "nothing written"
    );
    assert_eq!(updates(&app).await, before, "no audit row for a 409");

    let bare = patch(&app, &admin, "teams", &id, Some(&v1), json!({ "name": "Cyan" })).await;
    bare.assert_ok();
    patch(&app, &admin, "teams", &id, Some("*"), json!({ "name": "Gold" }))
        .await
        .assert_ok();
    patch(&app, &admin, "teams", &id, None, json!({ "name": "Jade" }))
        .await
        .assert_ok();
    for invalid in ["\"a\", \"b\"", "W/\"abc\"", "\"\"", "a b"] {
        let response = patch(&app, &admin, "teams", &id, Some(invalid), json!({ "name": "Nope" })).await;
        response.assert_status(422);
        assert!(response.text().contains("If-Match"), "{invalid}: {}", response.text());
    }

    let current = version(&app, &admin, "teams", &id).await;
    let stale_delete = delete(&app, &admin, "teams", &id, Some(&v1)).await;
    stale_delete.assert_status(409);
    assert_eq!(code(&stale_delete), "record_changed");
    delete(&app, &admin, "teams", &id, Some(&current))
        .await
        .assert_status(204);
}

#[laravel::test(app = app)]
async fn versions_follow_what_the_actor_reads(app: Application) {
    let admin = admin(&app).await;
    let editor = human(&app, "editor").await;
    let member = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();
    let as_editor = version(&app, &editor, "members", &member).await;
    assert_ne!(
        as_editor,
        version(&app, &admin, "members", &member).await,
        "the admin reads notes and updated_at"
    );

    app.travel(std::time::Duration::from_secs(2));
    patch(&app, &admin, "members", &member, None, json!({ "notes": "private" }))
        .await
        .assert_ok();
    assert_eq!(
        version(&app, &editor, "members", &member).await,
        as_editor,
        "a change the editor can't read leaves their version"
    );
    app.travel(std::time::Duration::from_secs(2));
    patch(
        &app,
        &admin,
        "members",
        &member,
        None,
        json!({ "password": "a new secret" }),
    )
    .await
    .assert_ok();
    patch(
        &app,
        &editor,
        "members",
        &member,
        Some(&as_editor),
        json!({ "password": "editor secret" }),
    )
    .await
    .assert_ok();
    let renamed = patch(
        &app,
        &editor,
        "members",
        &member,
        Some(&as_editor),
        json!({ "name": "Ada L" }),
    )
    .await;
    renamed.assert_ok();
    assert_ne!(renamed.json()["version"], json!(as_editor));

    let team = created(&app, &admin, "teams", json!({ "name": "Red" })).await["data"]["id"].clone();
    let team_version = version(&app, &editor, "teams", &team).await;
    app.travel(std::time::Duration::from_secs(2));
    patch(&app, &admin, "teams", &team, None, json!({ "motto": "hidden" }))
        .await
        .assert_ok();
    let changed = patch(
        &app,
        &editor,
        "teams",
        &team,
        Some(&team_version),
        json!({ "name": "Blue" }),
    )
    .await;
    changed.assert_status(409);
    assert_eq!(code(&changed), "record_changed", "a readable updated_at moved");
}

#[laravel::test(app = app)]
async fn preconditions_come_after_authorization_and_need_read_access(app: Application) {
    let admin = admin(&app).await;
    let ada = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();
    let hidden = created(&app, &admin, "members", json!({ "name": "Hidden" })).await["data"]["id"].clone();
    let denied_rows = || {
        count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'",
        )
    };

    let deleter = human(&app, "deleter").await;
    let before = denied_rows().await;
    for guess in ["0123", "*"] {
        let response = patch(&app, &deleter, "members", &ada, Some(guess), json!({ "name": "X" })).await;
        if guess == "*" {
            response.assert_ok();
        } else {
            response.assert_status(404);
        }
    }
    delete(&app, &deleter, "members", &ada, Some("0123"))
        .await
        .assert_status(404);
    assert_eq!(
        denied_rows().await,
        before,
        "a precondition without read access isn't a denial"
    );

    let scoped = human(&app, "scoped").await;
    patch(&app, &scoped, "members", &hidden, Some("0123"), json!({ "name": "Y" }))
        .await
        .assert_status(404);
    patch(&app, &scoped, "members", &hidden, None, json!({ "name": "Hidden" }))
        .await
        .assert_ok();

    let viewer = human(&app, "viewer").await;
    patch(&app, &viewer, "members", &hidden, Some("0123"), json!({ "name": "Z" }))
        .await
        .assert_status(403);

    let drafter = human(&app, "drafter").await;
    let current = version(&app, &drafter, "members", &hidden).await;
    patch(
        &app,
        &drafter,
        "members",
        &hidden,
        Some(&current),
        json!({ "name": "Locked" }),
    )
    .await
    .assert_status(403);
    let stale = patch(
        &app,
        &drafter,
        "members",
        &hidden,
        Some("0123"),
        json!({ "name": "Locked" }),
    )
    .await;
    stale.assert_status(409);
    assert_eq!(read(&app, &admin, "members", &hidden).await["data"]["name"], "Hidden");
}

async fn call(app: &Application, raw: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/api/admin/mcp")
        .token(raw)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let text = response.json()["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

#[laravel::test(app = app)]
async fn mcp_reads_versions_and_writes_with_them(app: Application) {
    let admin = admin(&app).await;
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let member = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();

    let got = call(&app, &agent, "members_get", json!({ "id": member })).await;
    let v0 = got["version"].as_str().expect("get returns a version").to_owned();
    let updated = call(
        &app,
        &agent,
        "members_update",
        json!({ "id": member, "name": "Ada L", "expected_version": v0 }),
    )
    .await;
    let v1 = updated["version"]
        .as_str()
        .expect("update returns a version")
        .to_owned();
    assert_eq!(updated["data"]["name"], "Ada L");

    let stale = call(
        &app,
        &agent,
        "members_update",
        json!({ "id": member, "name": "Nope", "expected_version": v0 }),
    )
    .await;
    assert_eq!(stale["error"]["code"], "record_changed", "{stale}");
    let typed = call(
        &app,
        &agent,
        "members_update",
        json!({ "id": member, "name": "Nope", "expected_version": 7 }),
    )
    .await;
    assert_eq!(typed["error"]["code"], "validation_failed", "{typed}");
    let stale_delete = call(
        &app,
        &agent,
        "members_delete",
        json!({ "id": member, "expected_version": v0 }),
    )
    .await;
    assert_eq!(stale_delete["error"]["code"], "record_changed", "{stale_delete}");
    let deleted = call(
        &app,
        &agent,
        "members_delete",
        json!({ "id": member, "expected_version": v1 }),
    )
    .await;
    assert_eq!(deleted["deleted"], true, "{deleted}");

    let made = call(&app, &agent, "members_create", json!({ "name": "Grace" })).await;
    assert!(made["version"].is_string(), "{made}");
}

async fn manifest_resource(app: &Application, token: &str, slug: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(token).await;
    schema.assert_ok();
    schema.json()["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["slug"] == slug)
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = app)]
async fn related_lists_follow_the_actor(app: Application) {
    let admin = admin(&app).await;
    let teams = manifest_resource(&app, &admin, "teams").await;
    assert_eq!(
        teams["related"],
        json!([
            { "key": "related.members.team_id", "kind": "has_many", "resource": "members", "field": "team_id", "label": "Members (Team)", "columns": null, "view_all": "filter[team_id][eq]={key}", "tab": "members-team_id" },
            { "key": "related.members.mentor_team_id", "kind": "has_many", "resource": "members", "field": "mentor_team_id", "label": "Members (Mentor team)", "columns": null, "view_all": "filter[mentor_team_id][eq]={key}", "tab": "members-mentor_team_id" }
        ])
    );
    let viewer = human(&app, "viewer").await;
    assert_eq!(
        manifest_resource(&app, &viewer, "teams").await["related"],
        json!([{ "key": "related.members.team_id", "kind": "has_many", "resource": "members", "field": "team_id", "label": "Members", "columns": null, "view_all": "filter[team_id][eq]={key}", "tab": "members-team_id" }]),
        "the hidden mentor list leaves no label suffix"
    );
    let teamonly = human(&app, "teamonly").await;
    assert_eq!(
        manifest_resource(&app, &teamonly, "teams").await["related"],
        json!([]),
        "members aren't listable"
    );
    assert_eq!(manifest_resource(&app, &admin, "members").await["related"], json!([]));

    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = backroom::inspect::inspect(
        &runtime,
        "teams",
        backroom::inspect::parse_actor("human:viewer").expect("actor"),
    )
    .await
    .expect("report");
    assert_eq!(report["related"][0]["key"], "related.members.team_id");
    assert!(backroom::inspect::render(&report).contains("Related lists"));
}

#[laravel::test(app = app)]
async fn activity_reads_events_by_subject(app: Application) {
    let admin = admin(&app).await;
    let member = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();
    let other = created(&app, &admin, "members", json!({ "name": "Bob" })).await["data"]["id"].clone();
    patch(&app, &admin, "members", &member, None, json!({ "name": "Ada L" }))
        .await
        .assert_ok();
    let viewer = human(&app, "viewer").await;
    patch(&app, &viewer, "members", &member, None, json!({ "name": "No" }))
        .await
        .assert_status(403);
    app.post(format!("{API}/resources/members"))
        .token(&viewer)
        .json(json!({ "name": "No" }))
        .await
        .assert_status(403);
    app.post(format!("{API}/resources/members/actions/touch"))
        .token(&admin)
        .json(json!({ "target_ids": [member.to_string()], "input": {} }))
        .await
        .assert_ok();
    app.post(format!("{API}/resources/members/actions/touch"))
        .token(&admin)
        .json(json!({ "target_ids": [member.to_string(), other.to_string()], "input": {} }))
        .await
        .assert_ok();
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let requested = app
        .post(format!("{API}/resources/members/actions/promote"))
        .token(&agent)
        .json(json!({ "target_ids": [member.to_string()], "input": {} }))
        .await;
    requested.assert_status(202);
    let approval = requested.json()["approval_id"].as_str().expect("approval").to_owned();
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(&admin)
        .json(json!({}))
        .await
        .assert_ok();

    let activity = app
        .get(format!("{API}/audit?resource=members&record={member}"))
        .token(&admin)
        .await;
    activity.assert_ok();
    let events: Vec<(String, String)> = activity.json()["data"]
        .as_array()
        .expect("rows")
        .iter()
        .rev()
        .map(|row| {
            (
                row["event"].as_str().unwrap_or_default().to_owned(),
                row["outcome"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let expected = [
        ("resource.created", "ok"),
        ("resource.updated", "ok"),
        ("resource.updated", "denied"),
        ("action.executed", "ok"),
        ("approval.requested", "pending_approval"),
        ("approval.executed", "ok"),
    ]
    .map(|(event, outcome)| (event.to_owned(), outcome.to_owned()));
    assert_eq!(events, expected, "{}", activity.text());

    let denied_create = count(
        &app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.created' AND outcome = 'denied' AND subject_id IS NULL",
    )
    .await;
    assert_eq!(denied_create, 1, "a denied create has no subject");
    app.get(format!("{API}/audit?record={member}"))
        .token(&admin)
        .await
        .assert_status(422);
    app.get(format!("{API}/audit?resource=members&record={member}"))
        .token(&agent)
        .await
        .assert_status(403);
}

#[laravel::test(app = app)]
async fn approvals_filter_by_record_before_the_limit(app: Application) {
    let admin = admin(&app).await;
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let member = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();
    let other = created(&app, &admin, "members", json!({ "name": "Bob" })).await["data"]["id"].clone();
    let request = |action: &'static str, targets: Value| {
        let app = &app;
        let agent = agent.clone();
        async move {
            let response = app
                .post(format!("{API}/resources/members/actions/{action}"))
                .token(&agent)
                .json(json!({ "target_ids": targets, "input": {} }))
                .await;
            response.assert_status(202);
            response.json()["approval_id"].as_str().expect("approval").to_owned()
        }
    };
    let live = request("promote", json!([member.to_string()])).await;
    request("promote", json!([other.to_string()])).await;
    app.travel(std::time::Duration::from_secs(30 * 60));
    request("nudge", json!([member.to_string(), other.to_string()])).await;
    app.travel(std::time::Duration::from_secs(5 * 60));

    let pending = app
        .get(format!(
            "{API}/approvals?status=pending&resource=members&record={member}&limit=1"
        ))
        .token(&admin)
        .await;
    pending.assert_ok();
    let ids: Vec<String> = pending.json()["data"]
        .as_array()
        .expect("data")
        .iter()
        .filter_map(|approval| approval["id"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(ids, [live], "the newer, expired request doesn't use up the limit");

    let agent_view = call(
        &app,
        &agent,
        "approvals_list",
        json!({ "status": "pending", "resource": "members", "record": member.to_string() }),
    )
    .await;
    assert_eq!(agent_view["data"].as_array().map(Vec::len), Some(1), "{agent_view}");
    app.get(format!("{API}/approvals?record={member}"))
        .token(&admin)
        .await
        .assert_status(422);
}

/// A store with the capabilities a test asks for; lists are empty.
struct PlainStore {
    capabilities: StoreCapabilities,
}

impl ResourceStore for PlainStore {
    fn capabilities(&self) -> StoreCapabilities {
        self.capabilities
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 10, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

struct Plain {
    slug: &'static str,
    fields: Vec<FieldDef>,
    related: Vec<RelatedList>,
    store: PlainStore,
}

impl Plain {
    fn new(slug: &'static str, fields: Vec<FieldDef>) -> Self {
        let mut all = vec![FieldDef::new("id", FieldType::Integer)];
        all.extend(fields);
        Self {
            slug,
            fields: all,
            related: Vec::new(),
            store: PlainStore {
                capabilities: StoreCapabilities::default()
                    .read_only(true)
                    .filterable(true)
                    .paginate(true),
            },
        }
    }

    fn related(mut self, resource: &str, field: &str) -> Self {
        self.related.push(RelatedList::new(resource, field));
        self
    }

    fn capabilities(mut self, capabilities: StoreCapabilities) -> Self {
        self.store.capabilities = capabilities;
        self
    }
}

impl Resource for Plain {
    type Store = PlainStore;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        self.slug
    }
    fn plural_label(&self) -> &'static str {
        self.slug
    }
    fn related(&self) -> Vec<RelatedList> {
        self.related.clone()
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

fn relation(name: &str, target: &str) -> FieldDef {
    FieldDef::new(name, FieldType::Relation(RelationDef::new(target, "id"))).filterable()
}

/// A panel's resources, built inside the provider.
type Resources = fn() -> Vec<Plain>;

async fn boot_error(resources: Resources) -> String {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", common::database_url_for("m9up").as_str()),
        ])
        .with_providers(move |providers| {
            let mut panel = BackroomPanel::new("bad");
            for resource in resources() {
                panel = panel.resource(resource);
            }
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn related_lists_are_checked_at_boot() {
    let cases: [(Resources, &str); 6] = [
        (
            || vec![Plain::new("parents", vec![]).related("ghosts", "parent_id")],
            "has no registered resource",
        ),
        (
            || {
                vec![
                    Plain::new("parents", vec![]).related("kids", "nope"),
                    Plain::new("kids", vec![]),
                ]
            },
            "isn't a field of `kids`",
        ),
        (
            || {
                vec![
                    Plain::new("parents", vec![]).related("kids", "parent_id"),
                    Plain::new("kids", vec![FieldDef::new("parent_id", FieldType::Integer)]),
                ]
            },
            "isn't a relation to `parents`",
        ),
        (
            || {
                vec![
                    Plain::new("parents", vec![]).related("kids", "other_id"),
                    Plain::new("kids", vec![relation("other_id", "others")]),
                    Plain::new("others", vec![]),
                ]
            },
            "isn't a relation to `parents`",
        ),
        (
            || {
                vec![
                    Plain::new("parents", vec![]).related("kids", "parent_id"),
                    Plain::new("kids", vec![relation("parent_id", "parents")])
                        .capabilities(StoreCapabilities::default().read_only(true).paginate(true)),
                ]
            },
            "must filter and paginate",
        ),
        (
            || {
                vec![
                    Plain::new("parents", vec![])
                        .related("news", "archive.parent_id")
                        .related("news.archive", "parent_id"),
                    Plain::new("news", vec![relation("archive.parent_id", "parents")]),
                    Plain::new("news.archive", vec![relation("parent_id", "parents")]),
                ]
            },
            "two related lists have the key `related.news.archive.parent_id`",
        ),
    ];
    for (resources, expected) in cases {
        let error = boot_error(resources).await;
        assert!(error.contains(expected), "{expected}: {error}");
    }
    let duplicate = boot_error(|| {
        vec![
            Plain::new("parents", vec![])
                .related("kids", "parent_id")
                .related("kids", "parent_id"),
            Plain::new("kids", vec![relation("parent_id", "parents")]),
        ]
    })
    .await;
    assert!(duplicate.contains("two related lists"), "{duplicate}");
}

#[laravel::test]
async fn an_updatable_expected_version_field_fails_boot() {
    let error = boot_error(|| {
        vec![
            Plain::new("clashes", vec![FieldDef::new("expected_version", FieldType::String)]).capabilities(
                StoreCapabilities::default()
                    .update(true)
                    .filterable(true)
                    .paginate(true),
            ),
        ]
    })
    .await;
    assert!(error.contains("clashes with the MCP update argument"), "{error}");
}

/// A writable store whose first conditional write loses a race: another writer changes the row
/// and the database reports busy, as SQLite does for a write from an older snapshot.
struct RacingStore {
    row: std::sync::Mutex<Value>,
    raced: std::sync::atomic::AtomicBool,
    updates: std::sync::atomic::AtomicUsize,
}

impl ResourceStore for RacingStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().update(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 10, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        let row = self.row.lock().expect("row").clone();
        Box::pin(async move { Ok(Some(row)) })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        use std::sync::atomic::Ordering;
        Box::pin(async move {
            let mut row = self.row.lock().expect("row");
            if !self.raced.swap(true, Ordering::SeqCst) {
                row["title"] = json!("theirs");
                return Err(BackroomError::Busy);
            }
            self.updates.fetch_add(1, Ordering::SeqCst);
            for (key, value) in data {
                row[key.as_str()] = value;
            }
            Ok(row.clone())
        })
    }
}

struct Racing {
    store: RacingStore,
}

impl Resource for Racing {
    type Store = RacingStore;

    fn slug(&self) -> &'static str {
        "racing"
    }
    fn label(&self) -> &'static str {
        "Racing"
    }
    fn plural_label(&self) -> &'static str {
        "Racing"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn racing_app() -> Application {
    common::configure_with(BackroomPanel::new("racing").admin_roles(["admin"]).resource(Racing {
        store: RacingStore {
            row: std::sync::Mutex::new(json!({ "id": 1, "title": "mine" })),
            raced: std::sync::atomic::AtomicBool::new(false),
            updates: std::sync::atomic::AtomicUsize::new(0),
        },
    }))
    .create()
}

#[laravel::test(app = racing_app)]
async fn a_busy_conditional_write_retries_and_answers_409(app: Application) {
    let admin = admin(&app).await;
    let id = json!(1);
    let read = version(&app, &admin, "racing", &id).await;
    let before = count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await;
    let raced = patch(&app, &admin, "racing", &id, Some(&read), json!({ "title": "ours" })).await;
    raced.assert_status(409);
    assert_eq!(code(&raced), "record_changed", "the retry read the newer row");
    assert_eq!(read_title(&app, &admin).await, "theirs", "our write never landed");
    assert_eq!(count(&app, "SELECT COUNT(*) FROM backroom_audit_logs").await, before);
}

async fn read_title(app: &Application, token: &str) -> Value {
    read(app, token, "racing", &json!(1)).await["data"]["title"].clone()
}

#[laravel::test(app = app)]
async fn review_round_one_cases(app: Application) {
    let admin = admin(&app).await;
    let agent = token(&app, "agent:root", ActorKind::Agent, &["admin"]).await;
    let member = created(&app, &admin, "members", json!({ "name": "Ada" })).await["data"]["id"].clone();

    // MCP arguments of the wrong type are refused, never ignored.
    let null_version = call(
        &app,
        &agent,
        "members_update",
        json!({ "id": member, "name": "X", "expected_version": null }),
    )
    .await;
    assert_eq!(null_version["error"]["code"], "validation_failed", "{null_version}");
    let numeric_resource = call(&app, &agent, "approvals_list", json!({ "resource": 7 })).await;
    assert_eq!(
        numeric_resource["error"]["code"], "validation_failed",
        "{numeric_resource}"
    );
    let other = created(&app, &admin, "members", json!({ "name": "Bob" })).await["data"]["id"].clone();
    for target in [&member, &other] {
        app.post(format!("{API}/resources/members/actions/promote"))
            .token(&agent)
            .json(json!({ "target_ids": [target.to_string()], "input": {} }))
            .await
            .assert_status(202);
    }
    let by_number = call(
        &app,
        &agent,
        "approvals_list",
        json!({ "status": "pending", "resource": "members", "record": member }),
    )
    .await;
    assert_eq!(by_number["data"].as_array().map(Vec::len), Some(1), "{by_number}");
    let fractional = call(
        &app,
        &agent,
        "approvals_list",
        json!({ "resource": "members", "record": 1.5 }),
    )
    .await;
    assert_eq!(fractional["error"]["code"], "validation_failed", "{fractional}");

    // A delete names its record as the subject.
    delete(&app, &admin, "members", &other, None).await.assert_status(204);
    let activity = app
        .get(format!("{API}/audit?resource=members&record={other}"))
        .token(&admin)
        .await;
    assert!(
        activity.json()["data"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["event"] == "resource.deleted"),
        "{}",
        activity.text()
    );
}

#[laravel::test]
async fn a_real_sqlite_busy_error_becomes_busy() {
    let path = std::env::temp_dir().join(format!("backroom-busy-{}.sqlite", std::process::id()));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let holder = common::scratch::connect(&url);
    let waiter = common::scratch::connect_config(
        laravel::config::database::ConnectionConfig::new(&url).initialize("PRAGMA busy_timeout = 0"),
    );
    holder
        .query("CREATE TABLE IF NOT EXISTS t (x INTEGER)")
        .statement()
        .await
        .expect("table");
    let mut tx = holder.begin().await.expect("lock");
    tx.query("INSERT INTO t VALUES (0)")
        .statement()
        .await
        .expect("write lock");
    let error = waiter
        .query("INSERT INTO t VALUES (1)")
        .statement()
        .await
        .expect_err("the database is locked");
    let error = BackroomError::from_laravel(error);
    assert!(matches!(error, BackroomError::Busy), "{error:?}");
    assert_eq!(error.code(), "busy");
    tx.rollback().await.expect("unlock");
    holder.close().await;
    waiter.close().await;
    let _ = std::fs::remove_file(&path);
}

/// An update dry run counts a field the caller can't read (a write-only password) as
/// hidden whether or not it would change: it never answers whether the stored value is the one sent.
#[laravel::test(app = app)]
async fn a_dry_run_never_compares_a_field_the_caller_cant_read(app: Application) {
    let admin = admin(&app).await;
    let without = created(&app, &admin, "members", json!({ "name": "No password" })).await["data"]["id"].clone();
    let with = created(
        &app,
        &admin,
        "members",
        json!({ "name": "Password", "password": "correct horse" }),
    )
    .await["data"]["id"]
        .clone();
    for id in [without, with] {
        let dry = app
            .patch(format!("{API}/resources/members/records/{id}/dry-run"))
            .token(&admin)
            .json(json!({ "password": null }))
            .await;
        dry.assert_ok();
        assert_eq!(dry.json()["changes_hidden"], 1, "{id}: {}", dry.text());
    }
}
