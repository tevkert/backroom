//! Relation terms in the runs seams (the source scope, one prepared query).
//!
//! - `enforce::validate_list_query` is the one list validation: a `target_query` with a
//!   relation view, a via search and a `has` filter is accepted on HTTP, MCP and the CLI's body,
//!   and selects the list's rows; MCP's `target_query` schema publishes the relation filter.
//! - The initial selection is `list_keys_related` under `List ∩ Get ∩` the action scope: a matching
//!   row outside the source scope is never selected.
//! - End to end: a queued, approved action over `view=untagged` whose requester loses
//!   `List` on tags after approval skips the remaining keys as "No longer matches." at the next
//!   chunk, and `runs::project` hides the query from a viewer who can't list tags.
//! - Options limits per surface, against `{slug}_options`.
//! - With relation terms, an all-matching run's unlocked reads
//!   (`Chunk::models`) re-apply the frozen query's relation view through the one builder
//!   (`approvals::narrow_to_query`), so a target that left the view mid-run is no longer read.
//!
//! The CLI is a client of the Bearer API: `backroom run dossiers archive --all -q Ann --filter
//! "tags[has]=1,2"` sends `{ "q": "Ann", "filters": { "tags": { "has": "1,2" } } }` (pinned in
//! `backroom-cli`'s tests), the body posted here.

use crate::common;
use crate::m16_fixtures;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use crate::m16_fixtures::Tag;
use backroom::prelude::*;
use backroom::runs::{self, Run, RunStatus};
use laravel::db::{Values, col, values};
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- fixtures ---------------------------------------------------------------------------------------

#[model(table = "m16_owners")]
#[derive(Admin)]
pub struct Owner {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Owner {
    fn fields(f: &mut Fields<Self>) {
        f.field(Owner::id);
        f.field(Owner::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["poster"], Ops::READ)
    }

    /// The actors in [`OWNERS_UNLISTED`] lose `List` on owners (the via target of `owner_name`);
    /// nothing else changes.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let unlisted = op == Op::List && OWNERS_UNLISTED.lock().unwrap().contains(&ctx.actor.id);
        Ok(if unlisted { Access::Deny } else { decided })
    }
}

/// Actors whose `List` on owners is revoked (by the access hook, as of each check).
static OWNERS_UNLISTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// A dossier of a tenant: `poster` reads and acts on tenant 1 only. Tags are `m16_fixtures`' tags,
/// which `writer` lists (all but `secret`) and `poster` alone can't list.
#[model(table = "m16_dossiers")]
#[derive(Admin)]
pub struct Dossier {
    pub id: i64,
    pub title: String,
    pub tenant: i64,
    pub status: String,
    pub owner_id: Option<i64>,
    #[belongs_to]
    pub owner: BelongsTo<Option<Owner>>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Dossier {
    fn fields(f: &mut Fields<Self>) {
        f.field(Dossier::id);
        f.field(Dossier::title);
        f.field(Dossier::tenant);
        f.field(Dossier::status);
        f.field(Dossier::owner_id);
        f.via("owner_name", Dossier::owner_id, Owner::name).searchable(true);
        f.many(Dossier::tags).read_only();
    }

    fn views() -> Views<Self> {
        views![
            View::new("untagged", "Untagged")
                .filter(Clause::doesnt_have(Dossier::tags, Clause::all()))
                .badge(Tone::Warning)
                .agent()
        ]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().scope(["poster"], Ops::READ | Ops::ACTIONS, field(Dossier::tenant).eq(1))
    }

    fn actions() -> Actions<Self> {
        actions![archive, gated, peek]
    }
}

type Hook = Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

static HOOKS: LazyLock<Mutex<HashMap<String, Hook>>> = LazyLock::new(Mutex::default);
static SEEN: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Mutex::default);

fn on<F, Fut>(scenario: &str, hook: F)
where
    F: Fn(usize) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let hook: Hook = Arc::new(move |index| Box::pin(hook(index)));
    HOOKS.lock().unwrap().insert(scenario.to_owned(), hook);
}

async fn hook(scenario: &str, index: usize) {
    let hook = HOOKS.lock().unwrap().get(scenario).cloned();
    if let Some(hook) = hook {
        hook(index).await;
    }
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Plan {
    /// The test scenario.
    pub scenario: String,
}

/// Archives every dossier it runs on, two per chunk, calling the scenario's hook before each.
async fn archive_all(dossiers: Targets<Dossier>, scenario: &str) -> backroom::Result<ActionResponse> {
    for (index, chunk) in dossiers.chunks(2).into_iter().enumerate() {
        hook(scenario, index).await;
        chunk
            .run(async move |rows: Vec<Dossier>| {
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                laravel::db::table("m16_dossiers")
                    .filter(col("id").is_in(ids))
                    .update(values! { status: "archived" })
                    .await?;
                Ok::<u64, BackroomError>(rows.len() as u64)
            })
            .await?;
    }
    Ok(ActionResponse::message("Archived."))
}

/// Archives the selected or all matching dossiers.
#[backroom::action(mutating, roles("admin", "poster"), queued, max_targets = 1_000)]
async fn archive(dossiers: Targets<Dossier>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(dossiers, &plan.scenario).await
}

/// Archives all matching dossiers once an admin agrees.
#[backroom::action(
    mutating,
    roles("admin", "poster"),
    queued,
    max_targets = 1_000,
    approval(by("admin"))
)]
async fn gated(dossiers: Targets<Dossier>, plan: Plan) -> backroom::Result<ActionResponse> {
    archive_all(dossiers, &plan.scenario).await
}

/// Reads the dossiers it runs on, two per chunk, without a lock, calling the scenario's hook
/// before each chunk.
#[backroom::action(read_only, roles("admin", "poster"), queued, max_targets = 1_000)]
async fn peek(dossiers: Targets<Dossier>, plan: Plan) -> backroom::Result<ActionResponse> {
    for (index, chunk) in dossiers.chunks(2).into_iter().enumerate() {
        hook(&plan.scenario, index).await;
        let titles: Vec<String> = chunk.models().await?.into_iter().map(|row| row.title).collect();
        SEEN.lock()
            .unwrap()
            .entry(plan.scenario.clone())
            .or_default()
            .extend(titles);
    }
    Ok(ActionResponse::message("Peeked."))
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("m16")
            .admin_roles(["admin"])
            .discover(module_path!())
            .discover(m16_fixtures::MODULE),
    )
    .create()
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

/// Tags 1 rust, 2 go, 3 secret (hidden from `writer`); owners 1 Ann, 2 Bob. Dossiers (tenant 1
/// unless noted; `poster` sees tenant 1 only):
///
/// | dossier | owner | tenant | tags |
/// | 1 d1 | Ann | 1 | rust |
/// | 2 d2 | Bob | 1 | — |
/// | 3 d3 | Ann | 1 | secret |
/// | 4 d4 | Ann | 2 | — |
/// | 5 d5 | Bob | 1 | — |
/// | 6 d6 | Ann | 1 | go |
/// | 7 d7 | Ann | 2 | rust, go |
async fn seed(app: &Application) {
    app.scope(async || {
        let named = |name: &str| Values::new().set("name", name.to_owned());
        insert(
            "m16_tags",
            vec![
                named("rust").set("id", 1).set("featured", false),
                named("go").set("id", 2).set("featured", false),
                named("secret").set("id", 3).set("featured", false),
            ],
        )
        .await;
        insert("m16_owners", vec![named("Ann").set("id", 1), named("Bob").set("id", 2)]).await;
        let dossier = |title: &str, owner: i64, tenant: i64| {
            Values::new()
                .set("id", title[1..].parse::<i64>().expect("dossier number"))
                .set("title", title.to_owned())
                .set("owner_id", owner)
                .set("tenant", tenant)
                .set("status", "open")
        };
        insert(
            "m16_dossiers",
            vec![
                dossier("d1", 1, 1),
                dossier("d2", 2, 1),
                dossier("d3", 1, 1),
                dossier("d4", 1, 2),
                dossier("d5", 2, 1),
                dossier("d6", 1, 1),
                dossier("d7", 1, 2),
            ],
        )
        .await;
        insert(
            "dossier_tag",
            [(1, 1), (3, 3), (6, 2), (7, 1), (7, 2)]
                .iter()
                .map(|(dossier, tag)| Values::new().set("dossier_id", *dossier).set("tag_id", *tag))
                .collect(),
        )
        .await;
        common::sync_ids(&["m16_tags", "m16_owners", "m16_dossiers"])
            .await
            .expect("ids");
    })
    .await;
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

async fn post(app: &Application, token: &str, path: &str, body: Value) -> laravel::testing::TestResponse {
    app.post(format!("{API}{path}")).token(token).json(body).await
}

/// The sorted keys of a page's rows, as strings (run targets are strings).
fn keys(page: &Value) -> Vec<String> {
    let mut keys: Vec<i64> = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("id"))
        .collect();
    keys.sort_unstable();
    keys.iter().map(ToString::to_string).collect()
}

fn titles(page: &Value) -> Vec<String> {
    let mut titles: Vec<String> = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["title"].as_str().expect("title").to_owned())
        .collect();
    titles.sort();
    titles
}

fn dry_titles(dry: &Value) -> Vec<String> {
    let mut titles: Vec<String> = dry["targets"]["titles"]
        .as_array()
        .unwrap_or_else(|| panic!("titles: {dry}"))
        .iter()
        .map(|title| title.as_str().expect("a title").to_owned())
        .collect();
    titles.sort();
    titles
}

async fn run_row(app: &Application, id: &str) -> Run {
    let id = id.to_owned();
    app.scope(async move || runs::find(&id).await)
        .await
        .expect("run read")
        .expect("run exists")
}

async fn status_of(app: &Application, id: i64) -> String {
    app.scope(async move || {
        laravel::db::table("m16_dossiers")
            .filter(col("id").eq(id))
            .value::<String>("status")
            .await
    })
    .await
    .expect("dossier read")
    .expect("dossier exists")
}

fn tool<'a>(tools: &'a [Value], name: &str) -> &'a Value {
    tools
        .iter()
        .find(|tool| tool["name"] == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

// --- The initial selection ----------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_initial_selection_of_a_relation_view_stays_inside_the_source_scope(app: Application) {
    seed(&app).await;
    let poster = common::token(&app, "agent:poster", ActorKind::Agent, &["poster", "writer"]).await;
    // The list: untagged dossiers of tenant 1 (d3's `secret` tag is absent for a writer). d4 is
    // untagged too, but of tenant 2, outside the source `List` scope.
    let page = get(&app, &poster, "/resources/dossiers?view=untagged&per_page=100").await;
    assert_eq!(keys(&page), ["2", "3", "5"]);
    assert_eq!(page["total"], 3);
    let counted = get(&app, &poster, "/resources/dossiers/count?view=untagged").await;
    assert_eq!(counted["total"], 3);
    let views = get(&app, &poster, "/resources/dossiers/views").await;
    assert_eq!(views["data"][0]["name"], "untagged");
    assert_eq!(views["data"][0]["count"], 3, "{views}");
    let badges = get(&app, &poster, "/badges").await;
    assert_eq!(badges["data"]["dossiers"]["count"], 3, "{badges}");

    // The all-matching selection: the same rows, never d4.
    let body = json!({ "target_query": { "view": "untagged" }, "input": { "scenario": "select" } });
    let dry = post(
        &app,
        &poster,
        "/resources/dossiers/actions/archive/dry-run",
        body.clone(),
    )
    .await;
    assert_eq!(dry.status().as_u16(), 200, "{}", dry.text());
    let dry = dry.json();
    assert_eq!(dry["targets"]["matched"], 3, "{dry}");
    assert_eq!(dry_titles(&dry), titles(&page));
    let queued = post(&app, &poster, "/resources/dossiers/actions/archive", body).await;
    assert_eq!(queued.status().as_u16(), 202, "{}", queued.text());
    let run = run_row(&app, queued.json()["run_id"].as_str().expect("a run")).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.target_ids(), ["2", "3", "5"], "keys in key order");
    assert_eq!(
        status_of(&app, 4).await,
        "open",
        "outside the source scope: never selected"
    );
    assert_eq!(status_of(&app, 5).await, "archived");

    // An actor who can't list tags gets the list's own `403` for the view.
    let blind = common::token(&app, "agent:blind-poster", ActorKind::Agent, &["poster"]).await;
    let listed = app
        .get(format!("{API}/resources/dossiers?view=untagged"))
        .token(&blind)
        .await;
    let selected = post(
        &app,
        &blind,
        "/resources/dossiers/actions/archive/dry-run",
        json!({ "target_query": { "view": "untagged" }, "input": { "scenario": "select" } }),
    )
    .await;
    listed.assert_status(403);
    selected.assert_status(403);
    for key in ["code", "message"] {
        assert_eq!(selected.json()["error"][key], listed.json()["error"][key]);
    }
    assert_eq!(listed.json()["error"]["message"], "You can't use view `untagged`.");
}

// --- One prepared query on HTTP, MCP and the CLI ---------------------------------------------------------

#[laravel::test(app = app)]
async fn a_target_query_with_a_via_search_and_a_has_filter_selects_the_list_rows_everywhere(app: Application) {
    seed(&app).await;
    let poster = common::token(&app, "agent:poster", ActorKind::Agent, &["poster", "writer"]).await;
    // `q=Ann` matches the via column `owner_name` only (no title holds it).
    let page = get(
        &app,
        &poster,
        "/resources/dossiers?q=Ann&filter[tags][has]=1,2&per_page=100",
    )
    .await;
    assert_eq!(keys(&page), ["1", "6"], "tenant 1 only: d7 is tenant 2's");

    // HTTP, with the CLI's body (`--all -q Ann --filter "tags[has]=1,2"`).
    let cli_body = json!({ "q": "Ann", "filters": { "tags": { "has": "1,2" } } });
    let dry = post(
        &app,
        &poster,
        "/resources/dossiers/actions/archive/dry-run",
        json!({ "target_query": cli_body, "input": { "scenario": "everywhere" } }),
    )
    .await;
    assert_eq!(dry.status().as_u16(), 200, "{}", dry.text());
    let dry = dry.json();
    assert_eq!(dry["targets"]["matched"], 2, "{dry}");
    assert_eq!(dry_titles(&dry), titles(&page));

    // MCP: the list tool's schema, which `target_query.filters` points at, publishes the relation
    // filter, and the call selects the same rows.
    let tools = common::mcp_tools(&app, &poster).await;
    let query = &tool(&tools, "dossiers_action_archive")["inputSchema"]["properties"]["target_query"]["properties"];
    assert!(
        query["filters"]["description"].to_string().contains("`dossiers_list`"),
        "{query}"
    );
    let filters = &tool(&tools, "dossiers_list")["inputSchema"]["properties"]["filters"];
    let tags = &filters["properties"]["tags"]["properties"];
    assert_eq!(tags["has"]["type"], "array", "{filters}");
    assert_eq!(tags["has_none"]["type"], "array", "{filters}");
    assert!(
        query["view"].to_string().contains("untagged"),
        "the relation view is offered: {}",
        query["view"]
    );
    let result = common::mcp_call(
        &app,
        &poster,
        "dossiers_action_archive",
        json!({
            "target_query": { "q": "Ann", "filters": { "tags": { "has": [1, 2] } } },
            "input": { "scenario": "everywhere" },
            "dry_run": true
        }),
    )
    .await;
    assert_eq!(result["targets"]["matched"], 2, "{result}");
    assert_eq!(dry_titles(&result), titles(&page));

    // Without `List` on tags, MCP publishes neither the filter nor the view.
    let blind = common::token(&app, "agent:blind-poster", ActorKind::Agent, &["poster"]).await;
    let tools = common::mcp_tools(&app, &blind).await;
    let query = &tool(&tools, "dossiers_action_archive")["inputSchema"]["properties"]["target_query"]["properties"];
    let filters = &tool(&tools, "dossiers_list")["inputSchema"]["properties"]["filters"];
    assert!(filters["properties"].get("tags").is_none(), "{filters}");
    assert!(!query["view"].to_string().contains("untagged"), "{}", query["view"]);
}

// --- Revocation during a run, end to end --------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_requester_who_loses_list_on_tags_after_approval_skips_the_remaining_keys(app: Application) {
    seed(&app).await;
    let requester = common::token(&app, "agent:revoked", ActorKind::Agent, &["poster", "writer"]).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    // Before the second chunk the requester's token loses `writer`, and with it `List` on tags.
    on("revoke", |index| async move {
        if index == 1 {
            laravel::db::table("backroom_tokens")
                .filter(col("actor_id").eq("agent:revoked"))
                .update(laravel::db::Values::new().set(
                    "roles",
                    serde_json::from_str::<serde_json::Value>("[\"poster\"]").expect("roles"),
                ))
                .await
                .expect("roles changed");
        }
    });
    let requested = post(
        &app,
        &requester,
        "/resources/dossiers/actions/gated",
        json!({ "target_query": { "view": "untagged" }, "input": { "scenario": "revoke" } }),
    )
    .await;
    assert_eq!(requested.status().as_u16(), 202, "{}", requested.text());
    let approval_id = requested.json()["approval_id"]
        .as_str()
        .expect("an approval")
        .to_owned();
    let approved = post(
        &app,
        &admin,
        &format!("/approvals/{approval_id}/approve"),
        json!({ "reason": "ok" }),
    )
    .await;
    assert_eq!(approved.status().as_u16(), 200, "{}", approved.text());
    let run_id = approved.json()["data"]["run_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("a run: {}", approved.text()));

    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.target_ids(), ["2", "3", "5"]);
    assert_eq!(run.progress_done, 2, "the first chunk ran");
    assert_eq!(run.progress_skipped, 1);
    let outcomes: Value = serde_json::from_str(run.outcomes_json.as_deref().expect("outcomes")).expect("json");
    let skipped = outcomes["skipped"].as_array().expect("skips");
    assert_eq!(skipped.len(), 1, "{outcomes}");
    assert_eq!(skipped[0]["id"], "5", "{outcomes}");
    assert_eq!(skipped[0]["reason"], "No longer matches.", "{outcomes}");
    assert_eq!(status_of(&app, 2).await, "archived");
    assert_eq!(status_of(&app, 3).await, "archived");
    assert_eq!(status_of(&app, 5).await, "open", "never written");

    // `runs::project`: the requester can't list tags any more, so the query is hidden from them;
    // an admin sees it.
    let shown = get(&app, &requester, &format!("/runs/{run_id}")).await["data"].clone();
    assert_eq!(shown["target_query_hidden"], true, "{shown}");
    assert_eq!(shown["target_query"], Value::Null, "{shown}");
    let shown = get(&app, &admin, &format!("/runs/{run_id}")).await["data"].clone();
    assert_eq!(shown["target_query_hidden"], false, "{shown}");
    assert_eq!(shown["target_query"], json!({ "view": "untagged" }), "{shown}");
}

// --- Unlocked reads re-apply the frozen relation view -------------------------------------------------------

#[laravel::test(app = app)]
async fn unlocked_reads_re_apply_the_frozen_relation_view(app: Application) {
    seed(&app).await;
    let poster = common::token(&app, "agent:peeker", ActorKind::Agent, &["poster", "writer"]).await;
    // Before chunk 2, d5 gains the rust tag: it leaves `view=untagged`, while its `Get` and action
    // scopes (tenant 1) still hold it.
    on("relation-view", |index| async move {
        if index == 1 {
            laravel::db::table("dossier_tag")
                .insert(values! { dossier_id: 5_i64, tag_id: 1_i64 })
                .await
                .expect("tagged");
        }
    });
    let queued = post(
        &app,
        &poster,
        "/resources/dossiers/actions/peek",
        json!({ "target_query": { "view": "untagged" }, "input": { "scenario": "relation-view" } }),
    )
    .await;
    assert_eq!(queued.status().as_u16(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("a run: {}", queued.text()));
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.target_ids(), ["2", "3", "5"]);
    let seen = SEEN.lock().unwrap().get("relation-view").cloned().unwrap_or_default();
    assert_eq!(
        seen,
        ["d2", "d3"],
        "the target that left the relation view is no longer read"
    );
}

// --- Each unlocked load validates the frozen query again ----------------------------------------------

#[laravel::test(app = app)]
async fn an_unlocked_load_after_list_on_the_via_target_is_revoked_reads_nothing_more(app: Application) {
    seed(&app).await;
    let poster = common::token(&app, "agent:owner-peeker", ActorKind::Agent, &["poster", "writer"]).await;
    // `q=Ann` matches only through the via column `owner_name` (no title holds it): d1, d3 and d6
    // of tenant 1. Before chunk 2 the access hook takes `List` on owners itself from the requester
    // (no row changes): the frozen search no longer plans for it, so d6 isn't read.
    on("owner-revoked", |index| async move {
        if index == 1 {
            OWNERS_UNLISTED.lock().unwrap().insert("agent:owner-peeker".to_owned());
        }
    });
    let queued = post(
        &app,
        &poster,
        "/resources/dossiers/actions/peek",
        json!({ "target_query": { "q": "Ann" }, "input": { "scenario": "owner-revoked" } }),
    )
    .await;
    assert_eq!(queued.status().as_u16(), 202, "{}", queued.text());
    let run_id = queued.json()["run_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("a run: {}", queued.text()));
    let run = run_row(&app, &run_id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error_json);
    assert_eq!(run.target_ids(), ["1", "3", "6"]);
    let seen = SEEN.lock().unwrap().get("owner-revoked").cloned().unwrap_or_default();
    assert_eq!(
        seen,
        ["d1", "d3"],
        "a target matched only through a relation the requester may no longer list isn't read"
    );
}

// --- Options limits per surface ---------------------------------------------------------------------

#[laravel::test(app = app)]
async fn options_limits_hold_per_surface_and_field_kind(app: Application) {
    app.scope(async || {
        let named = |name: String| Values::new().set("name", name);
        insert("m16_owners", (1..=60).map(|n| named(format!("owner {n}"))).collect()).await;
        insert(
            "m16_tags",
            (1..=60)
                .map(|n| named(format!("tag {n}")).set("featured", false))
                .collect(),
        )
        .await;
    })
    .await;
    let human = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let agent = common::token(&app, "agent:admin", ActorKind::Agent, &["admin"]).await;
    let count = |reply: &Value| reply["data"].as_array().map_or(0, Vec::len);

    // HTTP: a belongs-to field keeps its fixed 50; a many field clamps `limit` to 1–200.
    let reply = get(&app, &human, "/resources/dossiers/options?field=owner_id&limit=200").await;
    assert_eq!(count(&reply), 50, "{reply}");
    let reply = get(&app, &human, "/resources/dossiers/options?field=tags&limit=200").await;
    assert_eq!(count(&reply), 60, "{reply}");
    let reply = get(&app, &human, "/resources/dossiers/options?field=tags&limit=0").await;
    assert_eq!(count(&reply), 1, "{reply}");
    let reply = get(&app, &human, "/resources/dossiers/options?field=tags&limit=500").await;
    assert_eq!(count(&reply), 60, "{reply}");

    // MCP (`{slug}_options`): `limit` is 1–200 for every field (else `422`); a belongs-to
    // field still answers at most 50, a many field up to the limit.
    let reply = common::mcp_call(
        &app,
        &agent,
        "dossiers_options",
        json!({ "field": "owner_id", "limit": 200 }),
    )
    .await;
    assert_eq!(count(&reply), 50, "{reply}");
    let reply = common::mcp_call(
        &app,
        &agent,
        "dossiers_options",
        json!({ "field": "tags", "limit": 200 }),
    )
    .await;
    assert_eq!(count(&reply), 60, "{reply}");
    for field in ["owner_id", "tags"] {
        for limit in [0, 201] {
            let reply = common::mcp_call(
                &app,
                &agent,
                "dossiers_options",
                json!({ "field": field, "limit": limit }),
            )
            .await;
            assert_eq!(reply["error"]["code"], "validation_failed", "{field} {limit}: {reply}");
        }
    }
}
