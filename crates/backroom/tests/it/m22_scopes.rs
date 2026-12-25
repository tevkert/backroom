//! `owner`, `tenant` and `scope_with` rules, and `o.owned_by`. Notes belong to a writer
//! (`author_id`), a customer (`customer_email`, from the `email` claim) and a region (`regions`
//! claim). Every surface reads through the one scope: REST, export, search, relation options and
//! keys, MCP and `Acting`.

use crate::common;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::security::enforce::ListRequest;
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m22_notes")]
#[derive(Admin)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub author_id: i64,
    pub customer_email: String,
    pub region: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Note {
    fn options(o: &mut Options<Self>) {
        o.owned_by(Note::author_id).search(Note::title);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Note::title);
        f.field(Note::customer_email);
        f.field(Note::region);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .owner(
                ["writer"],
                Ops::READ | Ops::UPDATE | Ops::CREATE | Ops::ACTIONS,
                Note::author_id,
            )
            .tenant(["customer"], Ops::READ, Note::customer_email, "email")
            .allow(["desk"], Ops::READ | Ops::CREATE | Ops::UPDATE)
            .scope_with(["regional"], Ops::READ, |actor| {
                let regions: Vec<String> = actor.claim_as("regions")?;
                Some(field(Note::region).is_in(regions))
            })
    }

    fn actions() -> Actions<Self> {
        actions![touch]
    }
}

/// A writer's action on their own notes.
#[backroom::action(mutating, roles("writer"))]
async fn touch(_notes: Targets<Note>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Touched."))
}

/// A hook that reads another resource. Under a hypothetical actor, that
/// read must not be granted symbolically: it reads real rows.
#[model(table = "m22_note_links")]
#[derive(Admin)]
pub struct Probe {
    pub id: i64,
    pub label: String,
    pub note_id: i64,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for Probe {
    fn options(o: &mut Options<Self>) {
        o.slug("probes");
    }

    fn policy() -> Policy<Self> {
        Policy::none()
    }

    async fn access(ctx: &AdminContext, _op: Op, _decided: Access) -> Result<Access, BackroomError> {
        let rt = backroom::panel().await?;
        let notes = backroom::security::enforce::list(&rt, ctx, "notes", ListRequest::default()).await;
        Ok(if notes.is_ok() { Access::Allow } else { Access::Deny })
    }
}

#[model(table = "m22_note_links")]
#[derive(Admin)]
pub struct NoteLink {
    pub id: i64,
    pub label: String,
    pub note_id: i64,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
    #[belongs_to]
    pub note: BelongsTo<Note>,
}

#[backroom::resource]
impl ModelResource for NoteLink {
    fn policy() -> Policy<Self> {
        Policy::admins().allow(["writer"], Ops::ALL)
    }
}

/// The same notes behind an access hook that lets an `auditor` see every row, though the
/// policy's owner rule gives an agent auditor none.
#[model(table = "m22_notes")]
#[derive(Admin)]
pub struct AuditedNote {
    pub id: i64,
    pub title: String,
    pub author_id: i64,
    pub customer_email: String,
    pub region: String,
    pub created_at: laravel::time::Timestamp,
    pub updated_at: laravel::time::Timestamp,
}

#[backroom::resource]
impl ModelResource for AuditedNote {
    fn options(o: &mut Options<Self>) {
        o.slug("audited-notes");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(AuditedNote::title);
    }

    fn policy() -> Policy<Self> {
        Policy::none().owner(["auditor", "eu-desk", "narrow"], Ops::READ, AuditedNote::author_id)
    }

    /// An auditor sees every row; the EU desk sees EU rows instead of its own (the hook replaces
    /// the scope); `narrow` sees its own EU rows (the hook narrows it).
    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        let eu = || backroom::security::FilterExpr::eq("region", "eu");
        Ok(match decided {
            _ if ctx.actor.has_role("auditor") => Access::Allow,
            _ if ctx.actor.has_role("eu-desk") => Access::Scope(eu()),
            Access::Scope(own) if ctx.actor.has_role("narrow") => Access::Scope(own.and(eu())),
            decided => decided,
        })
    }
}

/// Roles are the comma-separated `role`. Claims: `email` (Ann's and `shared@example.com` for the
/// role `multi`, none for `noclaim`), and `regions` from the roles `r:<region>` when the role
/// `regions` is there.
async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    let Some(id) = user_id.as_i64() else {
        return Ok(None);
    };
    let Some(user) = common::User::find(id).await? else {
        return Ok(None);
    };
    let all: Vec<&str> = user.role.split(',').collect();
    let has = |role: &str| all.contains(&role);
    let regions: Vec<String> = all
        .iter()
        .filter_map(|role| role.strip_prefix("r:"))
        .map(str::to_owned)
        .collect();
    let roles: Vec<String> = all
        .iter()
        .filter(|role| !role.starts_with("r:") && !["multi", "noclaim", "regions"].contains(role))
        .map(|role| (*role).to_owned())
        .collect();
    let mut human = ResolvedHuman::new(roles);
    if has("multi") {
        human = human.claim("email", vec!["ann@example.com", "shared@example.com"]);
    } else if !has("noclaim") {
        human = human.claim("email", user.email.as_str());
    }
    if has("regions") {
        human = human.claim("regions", regions);
    }
    Ok(Some(human))
}

fn app() -> Application {
    common::configure_with(common::panel().actor_resolver(resolve).discover(module_path!())).create()
}

struct Seeded {
    ada: common::User,
    bob: common::User,
    ada_note: i64,
    bob_note: i64,
    shared_note: i64,
}

/// Ada and Bob write; Ada's note is Ann's (eu), Bob's is O'Hara's (us), and a third is shared
/// (apac), written by nobody here.
async fn seed(app: &Application) -> Seeded {
    let ada = common::user(app, "ada@example.com", "writer").await;
    let bob = common::user(app, "bob@example.com", "writer").await;
    let (ada_id, bob_id) = (ada.id, bob.id);
    app.scope(async move || {
        let note = |title: &str, author: i64, customer: &str, region: &str| {
            Values::new()
                .set("title", title.to_owned())
                .set("author_id", author)
                .set("customer_email", customer.to_owned())
                .set("region", region.to_owned())
                .set("created_at", laravel::time::Timestamp::now())
                .set("updated_at", laravel::time::Timestamp::now())
        };
        common::insert_rows(
            "m22_notes",
            vec![
                note("Ada's draft", ada_id, "ann@example.com", "eu"),
                note("Bob's draft", bob_id, "o'hara@example.com", "us"),
                note("Shared", ada_id + bob_id + 100, "shared@example.com", "apac"),
            ],
        )
        .await
    })
    .await
    .expect("seed");
    Seeded {
        ada_note: note_id(app, "Ada's draft").await,
        bob_note: note_id(app, "Bob's draft").await,
        shared_note: note_id(app, "Shared").await,
        ada,
        bob,
    }
}

async fn note_id(app: &Application, title: &str) -> i64 {
    let title = title.to_owned();
    app.scope(async move || {
        laravel::db::table("m22_notes")
            .filter(laravel::db::col("title").eq(title))
            .value::<i64>("id")
            .await
    })
    .await
    .expect("query")
    .expect("note")
}

async fn person(app: &Application, email: &str, role: &str) -> String {
    let user = common::user(app, email, role).await;
    let roles: Vec<&str> = role.split(',').filter(|role| !role.contains(':')).collect();
    common::token(app, &format!("user:{}", user.id), ActorKind::Human, &roles).await
}

async fn get(app: &Application, raw: &str, path: &str) -> TestResponse {
    app.get(format!("{API}{path}")).token(raw).await
}

/// The titles a list gives, or the status when it isn't `200`.
async fn titles(app: &Application, raw: &str, path: &str) -> Result<Vec<String>, u16> {
    let reply = get(app, raw, path).await;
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

/// The sorted titles a list gives, or its status.
type Listed = Result<Vec<String>, u16>;

fn sorted(titles: &[&str]) -> Listed {
    let mut titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
    titles.sort();
    Ok(titles)
}

#[laravel::test(app = app)]
async fn reads_follow_owner_tenant_and_scope_with_rules(app: Application) {
    let seeded = seed(&app).await;
    let ada = common::token(&app, &format!("user:{}", seeded.ada.id), ActorKind::Human, &["writer"]).await;
    let bob = common::token(&app, &format!("user:{}", seeded.bob.id), ActorKind::Human, &["writer"]).await;
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["writer"]).await;
    let ann = person(&app, "ann@example.com", "customer").await;
    let ohara = person(&app, "o'hara@example.com", "customer").await;
    let multi = person(&app, "ann2@example.com", "customer,multi").await;
    let noclaim = person(&app, "nc@example.com", "customer,noclaim").await;
    let regional = person(&app, "reg@example.com", "regional,regions,r:eu,r:apac").await;
    let nowhere = person(&app, "none@example.com", "regional,regions").await;

    let cases: Vec<(&str, &String, Listed)> = vec![
        ("ada", &ada, sorted(&["Ada's draft"])),
        ("bob", &bob, sorted(&["Bob's draft"])),
        ("an agent writer", &bot, Err(403)),
        ("ann", &ann, sorted(&["Ada's draft"])),
        ("o'hara (a quote in the claim)", &ohara, sorted(&["Bob's draft"])),
        ("a list claim", &multi, sorted(&["Ada's draft", "Shared"])),
        ("no claim", &noclaim, Err(403)),
        ("regions", &regional, sorted(&["Ada's draft", "Shared"])),
        ("an empty region list", &nowhere, Err(403)),
    ];
    for (who, raw, expected) in &cases {
        assert_eq!(&titles(&app, raw, "/resources/notes").await, expected, "{who}: list");
        let Ok(expected) = expected else { continue };
        // Get: in scope 200, out of scope 404.
        for (title, id) in [
            ("Ada's draft", seeded.ada_note),
            ("Bob's draft", seeded.bob_note),
            ("Shared", seeded.shared_note),
        ] {
            let status = get(&app, raw, &format!("/resources/notes/records/{id}")).await.status();
            let visible = expected.iter().any(|seen| seen == title);
            assert_eq!(status, if visible { 200 } else { 404 }, "{who}: get {title}");
        }
        // Export and search see the same rows.
        let export = get(&app, raw, "/resources/notes/export?format=jsonl").await;
        assert_eq!(export.status(), 200, "{who}: {}", export.text());
        let exported = export.text().lines().filter(|line| !line.trim().is_empty()).count();
        assert_eq!(exported, expected.len(), "{who}: export");
        let hits = get(&app, raw, "/search?q=draft").await.json();
        let found = hits["data"].to_string();
        for title in ["Ada's draft", "Bob's draft"] {
            let visible = expected.iter().any(|seen| seen == title);
            assert_eq!(found.contains(title), visible, "{who}: search {title}: {hits}");
        }
    }

    // MCP and `Acting` read through the same scope.
    let anns = common::agent_of(&app, &ann).await;
    let listed = common::mcp_call(&app, &anns, "notes_list", json!({})).await.to_string();
    assert!(
        listed.contains("Ada's draft") && !listed.contains("Bob's draft"),
        "{listed}"
    );
    let bob_id = seeded.bob.id;
    let page = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            panel
                .user(bob_id)
                .await?
                .resource("notes")
                .list(ListRequest::default())
                .await
        })
        .await
        .expect("acting list");
    let rows = serde_json::to_value(&page).expect("json");
    assert_eq!(rows["data"].as_array().map(Vec::len), Some(1), "{rows}");
    assert_eq!(rows["data"][0]["title"], "Bob's draft");
}

#[laravel::test(app = app)]
async fn owners_write_their_own_and_creates_are_stamped(app: Application) {
    let seeded = seed(&app).await;
    let ada = common::token(&app, &format!("user:{}", seeded.ada.id), ActorKind::Human, &["writer"]).await;
    let updated = app
        .patch(format!("{API}/resources/notes/records/{}", seeded.ada_note))
        .token(&ada)
        .json(json!({ "title": "Ada's edit" }))
        .await;
    assert_eq!(updated.status(), 200, "{}", updated.text());
    let others = app
        .patch(format!("{API}/resources/notes/records/{}", seeded.bob_note))
        .token(&ada)
        .json(json!({ "title": "Mine now" }))
        .await;
    assert_eq!(others.status(), 404, "{}", others.text());

    let created = app
        .post(format!("{API}/resources/notes"))
        .token(&ada)
        .json(json!({ "title": "New", "customer_email": "x@example.com", "region": "eu" }))
        .await;
    assert_eq!(created.status(), 201, "{}", created.text());
    assert_eq!(created.json()["data"]["author_id"], seeded.ada.id, "stamped");
    let forged = app
        .post(format!("{API}/resources/notes"))
        .token(&ada)
        .json(json!({ "title": "Forged", "customer_email": "x", "region": "eu", "author_id": seeded.bob.id }))
        .await;
    assert_eq!(forged.status(), 403, "{}", forged.text());
}

#[laravel::test(app = app)]
async fn an_agent_of_nobody_has_no_owner_key_so_it_never_creates(app: Application) {
    seed(&app).await;
    // The desk may create notes, but a bot that acts for nobody can't own one.
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["desk"]).await;
    let refused = app
        .post(format!("{API}/resources/notes"))
        .token(&bot)
        .json(json!({ "title": "Bot", "customer_email": "x@example.com", "region": "eu" }))
        .await;
    assert_eq!(refused.status(), 403, "{}", refused.text());
    assert_eq!(refused.json()["error"]["key"], "refusal.no_owner", "{}", refused.text());
    assert_eq!(
        common::count(&app, "SELECT COUNT(*) FROM m22_notes WHERE title = 'Bot'").await,
        0
    );
    assert_eq!(
        common::count(
            &app,
            "SELECT COUNT(*) FROM backroom_audit_logs WHERE event = 'resource.created' AND outcome = 'denied'"
        )
        .await,
        1,
        "audited as denied"
    );
    // Discovery agrees: no create ability, no create tool; reads stay.
    let schema = app.get(format!("{API}/schema")).token(&bot).await.json();
    let notes = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "notes")
        .cloned()
        .expect("notes");
    assert_eq!(notes["abilities"]["create"], false, "{notes}");
    assert_eq!(notes["abilities"]["update"], true, "{notes}");
    assert_eq!(notes["scope_dynamic"], true);
    let tools: Vec<String> = common::mcp_tools(&app, &bot)
        .await
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(tools.contains(&"notes_list".to_owned()), "{tools:?}");
    assert!(!tools.contains(&"notes_create".to_owned()), "{tools:?}");
}

#[laravel::test(app = app)]
async fn relation_options_and_keys_follow_the_owner_scope(app: Application) {
    let seeded = seed(&app).await;
    let ada = common::token(&app, &format!("user:{}", seeded.ada.id), ActorKind::Human, &["writer"]).await;
    let options = get(&app, &ada, "/resources/note-links/options?field=note_id").await;
    assert_eq!(options.status(), 200, "{}", options.text());
    let labels: Vec<String> = options.json()["data"]
        .as_array()
        .expect("options")
        .iter()
        .filter_map(|option| option["label"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(labels, ["Ada's draft"]);
    // Everyone's links are one list, so nothing about it depends on who asks.
    let schema = get(&app, &ada, "/schema").await.json();
    let links = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "note-links")
        .cloned()
        .expect("links");
    assert_eq!(links["scope_dynamic"], false, "{links}");
    let foreign = app
        .post(format!("{API}/resources/note-links"))
        .token(&ada)
        .json(json!({ "label": "x", "note_id": seeded.bob_note }))
        .await;
    assert_eq!(foreign.status(), 422, "{}", foreign.text());
    assert!(foreign.text().contains("rule.relation_invalid"), "{}", foreign.text());
    let own = app
        .post(format!("{API}/resources/note-links"))
        .token(&ada)
        .json(json!({ "label": "x", "note_id": seeded.ada_note }))
        .await;
    assert_eq!(own.status(), 201, "{}", own.text());
}

#[laravel::test(app = app)]
async fn the_access_hook_overrides_a_rule_that_gave_no_rows(app: Application) {
    seed(&app).await;
    let auditor = common::token(&app, "agent:auditor", ActorKind::Agent, &["auditor"]).await;
    assert_eq!(
        titles(&app, &auditor, "/resources/audited-notes").await,
        sorted(&["Ada's draft", "Bob's draft", "Shared"])
    );
}

#[laravel::test(app = app)]
async fn inspect_resolves_real_actors_and_describes_hypothetical_ones(app: Application) {
    let seeded = seed(&app).await;
    let user = app
        .command(&format!("backroom:inspect notes --user {} --json", seeded.ada.id))
        .await;
    user.assert_successful();
    let report: Value = serde_json::from_str(user.output()).expect("json");
    assert_eq!(
        report["operations"]["list"]["scope"],
        json!({ "op": "eq", "col": "author_id", "val": seeded.ada.id }),
        "{report}"
    );

    let hypothetical = |args: &str| {
        let args = args.to_owned();
        let app = &app;
        async move {
            let reply = app.command(&format!("backroom:inspect notes {args} --json")).await;
            reply.assert_successful();
            serde_json::from_str::<Value>(reply.output()).expect("json")
        }
    };
    let writer = hypothetical("--kind human --role writer").await;
    assert_eq!(
        writer["operations"]["list"]["scope"], "owner: author_id = user key",
        "{writer}"
    );
    assert_eq!(writer["operations"]["create"]["scope"], "owner: author_id = user key");
    assert_eq!(writer["operations"]["delete"], "deny");
    // An action under a dynamic rule prints the rule, not `allow`.
    assert_eq!(
        writer["actions"][0]["access"],
        json!({ "scope": "owner: author_id = user key" }),
        "{writer}"
    );
    let agent = hypothetical("--kind agent --role writer").await;
    assert_eq!(agent["operations"]["list"], "deny", "{agent}");
    let customer = hypothetical("--kind agent --role customer").await;
    assert_eq!(
        customer["operations"]["get"]["scope"], "tenant: customer_email = claim email",
        "{customer}"
    );
    let tools = customer["tools"].to_string();
    assert!(tools.contains("notes_list") && tools.contains("notes_get"), "{tools}");
    // An admin's agent may do what the admin may.
    let admin = hypothetical("--kind agent --role admin --mode standard").await;
    assert_eq!(admin["operations"]["create"], "allow", "{admin}");
    let human_admin = hypothetical("--kind human --role admin").await;
    assert_eq!(human_admin["operations"]["create"], "allow", "{human_admin}");

    // A hook's replacement, narrowing and override print as they are.
    let audited = |role: &str| {
        let role = role.to_owned();
        let app = &app;
        async move {
            let reply = app
                .command(&format!(
                    "backroom:inspect audited-notes --kind human --role {role} --json"
                ))
                .await;
            reply.assert_successful();
            let report: Value = serde_json::from_str(reply.output()).expect("json");
            report["operations"]["list"].clone()
        }
    };
    assert_eq!(audited("eu-desk").await, json!({ "scope": "region = \"eu\"" }));
    assert_eq!(
        audited("narrow").await,
        json!({ "scope": "(owner: author_id = user key and region = \"eu\")" })
    );
    assert_eq!(audited("auditor").await, "allow");
}

#[laravel::test(app = app)]
async fn a_hook_never_reads_with_a_hypothetical_grant(app: Application) {
    seed(&app).await;
    // A hypothetical writer has no user key: the hook's read of notes finds no rows it may see.
    let reply = app
        .command("backroom:inspect probes --kind human --role writer --json")
        .await;
    reply.assert_successful();
    let report: Value = serde_json::from_str(reply.output()).expect("json");
    assert_eq!(report["operations"]["list"], "deny", "{report}");
}
