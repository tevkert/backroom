//! A large panel's tools, offered to a model in parts: the panel's own first, a resource's when the
//! model asks for them or the person is there. What an agent may do is the same as with all of them.

use std::future::ready;

use backroom::ai::{AiBridge, Run, Stopped};
use backroom::pages::Page;
use backroom::prelude::*;
use backroom::{
    Access, Action, ActionTarget, ApprovalPolicy, BackroomPanel, FilterExpr, ListPage, ListQuery, NoInput, Op,
    ResourceStore, SideEffect, StoreCapabilities,
};
use laravel::ai::{
    Next, PendingStep, Response, Tool, ToolChoice, ToolDefinition, ToolOutput, custom_provider, middleware_fn,
};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;
use crate::m73a_ai::{Model, Text, Turn, attempt, call, calls, mint};

pub(crate) const LOAD: &str = "load_resources";

// --- A panel of any size -----------------------------------------------------------------------

/// Bins kept nowhere: each holds the one record `1`.
struct Bins {
    slug: &'static str,
    actions: usize,
    /// Nobody but an `owner` finds them.
    hidden: bool,
    store: OneRow,
}

struct OneRow;

impl ResourceStore for OneRow {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().delete(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(vec![json!({ "id": "1" })], q.page, q.per_page, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { Ok((id == "1").then(|| json!({ "id": "1" }))) })
    }
}

impl Resource for Bins {
    type Store = OneRow;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Bin"
    }
    fn plural_label(&self) -> &'static str {
        "Bins"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::String).read_only()]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn backroom::action::ErasedAction>> {
        const NAMES: [&str; 20] = [
            "a00", "a01", "a02", "a03", "a04", "a05", "a06", "a07", "a08", "a09", "a10", "a11", "a12", "a13", "a14",
            "a15", "a16", "a17", "a18", "a19",
        ];
        let named = |name: &&'static str| backroom::action::erase(Named(name, ActionTarget::Records));
        NAMES[..self.actions].iter().map(named).collect()
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let sees = !self.hidden || ctx.actor.has_role("owner");
        Box::pin(async move { Ok(if sees { Access::Allow } else { Access::Deny }) })
    }
}

/// An action that says it ran; `a00` asks an approver first.
struct Named(&'static str, ActionTarget);

impl Action for Named {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        self.0
    }
    fn description(&self) -> &'static str {
        "Does one thing, and says so at some length, as an application does that tells a model when to use its action, \
         what it changes, and what to look at before it is called: the bin's contents, its place and its last visitor."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["editor"]
    }
    fn target(&self) -> ActionTarget {
        self.1
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        if self.0 == "a00" {
            ApprovalPolicy::Required {
                approver_roles: vec!["approver".to_owned()],
                ttl_seconds: 600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("It ran.")) })
    }
}

/// `count` resources (`bins_00`, `bins_01`, …) of three tools and `actions` more each, one that
/// nobody here sees (`vault`), and the page `ops` with one action.
pub(crate) fn warehouse(count: usize, actions: usize) -> BackroomPanel {
    let bins = |slug: &'static str, hidden| Bins {
        slug,
        actions,
        hidden,
        store: OneRow,
    };
    let mut panel = common::panel()
        .page(Page::new("ops", "Operations").standalone_action(Named("sync", ActionTarget::Standalone)))
        .resource(bins("vault", true));
    for at in 0..count {
        panel = panel.resource(bins(Box::leak(format!("bins_{at:02}").into_boxed_str()), false));
    }
    panel
}

/// The tools of `slug` in the warehouse, in their order.
fn tools_of(all: &[String], slug: &str) -> Vec<String> {
    let of = |name: &&String| name.starts_with(&format!("{slug}_"));
    all.iter().filter(of).cloned().collect()
}

/// The panel's own tools, which belong to no resource (`opaque` is one every test panel has).
fn panels_own(all: &[String]) -> Vec<String> {
    let owned = |name: &&String| {
        ["bins_", "page_", "opaque_"]
            .iter()
            .any(|owner| name.starts_with(owner))
    };
    all.iter().filter(|name| !owned(name)).cloned().collect()
}

/// The warehouse's agent, and every tool it has.
async fn agent(count: usize, actions: usize) -> (Application, Acting, Vec<String>) {
    let app = common::configure_with(warehouse(count, actions)).create();
    let bot = mint(&app, Token::agent("bot").role("editor")).await;
    let all = names(&bridge(&app, &bot, |bridge| bridge).await);
    (app, bot, all)
}

async fn bridge(app: &Application, bot: &Acting, more: impl FnOnce(AiBridge) -> AiBridge) -> AiBridge {
    let bot = bot.clone();
    more(app.scope(async move || bot.tools().ai().await).await.expect("a bridge"))
}

fn names(bridge: &AiBridge) -> Vec<String> {
    bridge.specs().iter().map(|spec| spec.name.clone()).collect()
}

/// Runs `model` with the tools in parts, starting at `screen`.
async fn in_parts(
    app: &Application,
    bot: &Acting,
    model: &Model,
    screen: Option<&'static str>,
) -> (laravel::Result<Response<String>>, Run) {
    let parts = move |bridge: AiBridge| bridge.progressive_with_context(screen.map(str::to_owned));
    attempt(app, bot, model, parts, |prompt| prompt).await
}

fn load(resources: &[&str]) -> Turn {
    call(LOAD, json!({ "resources": resources }))
}

/// What the loader answered in the last request.
fn answer(model: &Model) -> Value {
    let last = model.request(model.requests() - 1);
    let messages = serde_json::to_value(&last.messages).unwrap();
    find(&messages, "not_available").expect("the loader's answer").clone()
}

/// The object in `value` that has `key`.
fn find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) if map.contains_key(key) => Some(value),
        Value::Object(map) => map.values().rev().find_map(|value| find(value, key)),
        Value::Array(items) => items.iter().rev().find_map(|value| find(value, key)),
        _ => None,
    }
}

/// An application's own tool.
fn own(name: &str) -> Tool<laravel::ai::AnonymousAgent<String>> {
    Tool::dynamic(name, "Mine.", json!({ "type": "object" }), |_, _| {
        ready(Ok(ToolOutput::Json(json!({ "sky": "clear" }))))
    })
}

// --- What a step offers ------------------------------------------------------------------------

/// The panel's own tools come first, then each resource's behind them, whole and in the order they
/// were loaded, so the start of the list never changes.
#[laravel::test]
async fn resources_join_behind_what_was_there() {
    let (app, bot, all) = agent(12, 8).await;
    let model = Model::new([
        load(&["bins_07", "bins_07"]),
        load(&["bins_07"]),
        load(&["page.ops", "bins_02"]),
        Turn::Text("Done."),
    ]);
    let (reply, run) = in_parts(&app, &bot, &model, None).await;
    assert_eq!(reply.unwrap().text, "Done.");
    assert!(!run.changed(), "loading changes nothing");
    let offered = model.offered();
    let first = [panels_own(&all), vec![LOAD.to_owned()]].concat();
    assert!(first.contains(&"whoami".to_owned()) && first.contains(&"pages_get".to_owned()));
    assert_eq!(offered[0], first);
    let second = [first, tools_of(&all, "bins_07")].concat();
    assert_eq!((second.len(), &offered[1]), (offered[0].len() + 11, &second));
    assert_eq!(offered[2], second, "loaded once");
    assert_eq!(
        offered[3],
        [second, tools_of(&all, "page_ops"), tools_of(&all, "bins_02")].concat()
    );
    // The loader says the same at every step, which a provider caches.
    let said = |at: usize| {
        let request = model.request(at);
        let loader = request.tools.into_iter().find(|tool| tool.name() == LOAD);
        let Some(ToolDefinition::Function { description, .. }) = loader else {
            panic!("no loader");
        };
        description
    };
    assert_eq!(said(0), said(3));
    let index = said(0);
    assert!(
        index.contains("\n- `bins_07` (Bins): list, get, delete, actions: a00, a01, a02"),
        "{index}"
    );
    assert!(
        index.contains("\n- `page.ops` (Operations page): actions: sync"),
        "{index}"
    );
    assert!(!index.contains("vault"), "{index}");
    // One that doesn't fit doesn't end the loading.
    assert!(index.contains("though a smaller one still may"), "{index}");
}

/// What the loader says of a name: whether it was new, and nothing that tells a resource the agent
/// may not see from one that doesn't exist.
#[laravel::test]
async fn a_hidden_resource_is_one_that_doesnt_exist() {
    let (app, bot, _) = agent(12, 8).await;
    let answers = async |names: &[&str]| {
        let model = Model::new([load(&["bins_01"]), load(names), Turn::Text("Done.")]);
        in_parts(&app, &bot, &model, None).await.0.unwrap();
        let offered = model.offered();
        (answer(&model), offered[2].len() - offered[1].len())
    };
    assert_eq!(
        answers(&["bins_01", "bins_03", "vault", "no_such"]).await,
        (
            json!({
                "loaded": ["bins_03"],
                "already_loaded": ["bins_01"],
                "budget_exceeded": [],
                "not_available": ["vault", "no_such"],
            }),
            11
        )
    );
    // A name given twice is answered once.
    assert_eq!(
        answers(&["bins_04", "bins_04", "vault", "vault"]).await.0,
        json!({
            "loaded": ["bins_04"],
            "already_loaded": [],
            "budget_exceeded": [],
            "not_available": ["vault"],
        })
    );
    // Neither does the screen say it.
    for screen in ["vault", "no_such"] {
        let model = Model::new([Turn::Text("Done.")]);
        in_parts(&app, &bot, &model, Some(screen)).await.0.unwrap();
        assert_eq!(model.offered()[0].last().unwrap(), LOAD, "{screen}");
    }
}

/// The SDK hands over whatever the model wrote.
#[laravel::test]
async fn the_loader_takes_names_and_nothing_else() {
    let (app, bot, _) = agent(12, 8).await;
    for wrong in [
        json!({}),
        json!([]),
        json!("bins_01"),
        json!({ "resources": "bins_01" }),
        json!({ "resources": [] }),
        json!({ "resources": ["bins_01", " "] }),
        json!({ "resources": ["bins_01", 2] }),
        json!({ "resources": ["bins_00", "bins_01", "bins_02", "bins_03", "bins_04", "bins_05"] }),
        json!({ "resources": ["bins_01"], "all": true }),
    ] {
        let model = Model::new([call(LOAD, wrong.clone()), Turn::Text("Done.")]);
        in_parts(&app, &bot, &model, None).await.0.unwrap();
        let results = model.results().join("\n");
        // The SDK itself refuses a bare string, which is what is left of JSON that doesn't parse.
        let refusal = if wrong.is_string() {
            "must be a JSON object"
        } else {
            "validation_failed"
        };
        assert!(results.contains(refusal), "{wrong}: {results}");
        let offered = model.offered();
        assert_eq!(offered[0], offered[1], "{wrong}");
    }
}

/// The resource the work is about is there from the start.
#[laravel::test]
async fn a_run_starts_at_the_screen() {
    let (app, bot, all) = agent(12, 8).await;
    let model = Model::new([Turn::Text("Done.")]);
    in_parts(&app, &bot, &model, Some("bins_05")).await.0.unwrap();
    let offered = model.offered().remove(0);
    let at = offered.iter().position(|name| name == LOAD).unwrap();
    assert_eq!(offered[at + 1..], tools_of(&all, "bins_05"));
}

/// A call of a tool that wasn't offered doesn't run, and the prompt goes on: the next step has that
/// resource's tools. One the agent may not have is answered the same way and brings nothing.
#[laravel::test]
async fn a_tool_that_wasnt_offered_comes_with_the_next_step() {
    let (app, bot, all) = agent(12, 8).await;
    let model = Model::new([
        calls(&[
            ("bins_04_get", json!({ "id": "1" })),
            ("bins_06_get", json!({ "id": "2" })),
            ("vault_get", json!({ "id": "1" })),
        ]),
        call("bins_04_get", json!({ "id": "1" })),
        Turn::Text("Done."),
    ]);
    let (reply, _) = in_parts(&app, &bot, &model, None).await;
    reply.unwrap();
    let refused = serde_json::to_string(&model.request(1).messages).unwrap();
    for name in ["bins_04_get", "bins_06_get", "vault_get"] {
        assert!(refused.contains(&format!("Tool '{name}' does not exist")), "{refused}");
    }
    let read = serde_json::to_value(&model.request(2).messages).unwrap();
    assert_eq!(find(&read, "data").expect("the record")["data"], json!({ "id": "1" }));
    let offered = model.offered();
    let more = offered[1][offered[0].len()..].to_vec();
    assert_eq!(more, [tools_of(&all, "bins_04"), tools_of(&all, "bins_06")].concat());

    // Once a call waits for a person, nothing more is loaded.
    let model = Model::new([calls(&[
        ("bins_04_action_a00", json!({ "target_ids": ["1"], "input": {} })),
        (LOAD, json!({ "resources": ["bins_01"] })),
    ])]);
    let (reply, run) = in_parts(&app, &bot, &model, Some("bins_04")).await;
    assert_eq!(run.stopped(), Some(Stopped::PendingApproval));
    let reply = format!("{:?}", reply.unwrap().steps);
    assert!(!reply.contains("already_loaded"), "{reply}");
}

// --- Which panels ------------------------------------------------------------------------------

/// Up to 40 tools and 32 KB of them stay whole, and so does every bridge that didn't ask.
#[laravel::test]
async fn a_small_catalog_stays_whole() {
    let (app, bot, _) = agent(12, 8).await;
    let whole = bridge(&app, &bot, |bridge| bridge).await;
    assert!(!whole.is_progressive(), "only when asked");
    let bytes = |spec: &backroom::tools::ToolSpec| {
        spec.name.len() + spec.description.len() + serde_json::to_string(&spec.input_schema).unwrap().len()
    };
    let mut sizes: Vec<(usize, String)> = whole
        .specs()
        .iter()
        .map(|spec| (bytes(spec), spec.name.clone()))
        .collect();
    sizes.sort();
    let in_parts_with = async |picked: &[(usize, String)]| {
        let (bot, picked) = (
            bot.clone(),
            picked.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>(),
        );
        app.scope(async move || bot.tools().only(picked).ai().await)
            .await
            .expect("a bridge")
            .progressive()
            .is_progressive()
    };
    // Many small ones: their number decides.
    let light = |count: usize| sizes[..count].iter().map(|(bytes, _)| bytes).sum::<usize>();
    assert!(light(41) <= 32_768, "{}", light(41));
    assert!(!in_parts_with(&sizes[..40]).await);
    assert!(in_parts_with(&sizes[..41]).await);
    // A few large ones: their size does.
    sizes.reverse();
    let mut sum = 0;
    let over = sizes
        .iter()
        .position(|(bytes, _)| {
            sum += bytes;
            sum > 32_768
        })
        .expect("a large catalog")
        + 1;
    assert!(over <= 40, "{over}");
    assert!(!in_parts_with(&sizes[..over - 1]).await);
    assert!(in_parts_with(&sizes[..over]).await);

    // Asked for or not, a small panel's agent has all of its tools and no loader.
    let (app, bot, all) = agent(2, 1).await;
    let model = Model::new([Turn::Text("Done.")]);
    in_parts(&app, &bot, &model, Some("bins_01")).await.0.unwrap();
    assert_eq!(model.offered(), [all]);
}

/// Where the agent has nothing but the panel's own tools there is nothing to load, however much
/// they say.
#[laravel::test]
async fn a_catalog_without_resources_stays_whole() {
    let slugs: Vec<&'static str> = (0..700)
        .map(|at| &*Box::leak(format!("a_bin_with_quite_a_long_name_so_that_many_take_room_{at:03}").into_boxed_str()))
        .collect();
    let mut panel = common::panel();
    for slug in &slugs {
        panel = panel.resource(Bins {
            slug,
            actions: 0,
            hidden: false,
            store: OneRow,
        });
    }
    let app = common::configure_with(panel).create();
    let bot = mint(&app, Token::agent("bot").role("editor")).await;
    let bridge = app
        .scope(async move || bot.tools().resources(slugs).only(["approvals_list"]).ai().await)
        .await
        .expect("a bridge")
        .progressive();
    let bytes = bridge.specs()[0].input_schema.to_string().len();
    assert!(bridge.specs().len() == 1 && bytes > 32_768, "{bytes}");
    assert!(!bridge.is_progressive());
}

/// An action whose input is picked from a list, by a name that begins like its tool's.
struct Pick;

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Place {
    /// Where.
    place: String,
}

impl Action for Pick {
    type Input = Place;

    fn name(&self) -> &'static str {
        "action_pick"
    }
    fn label(&self) -> &'static str {
        "Pick"
    }
    fn description(&self) -> &'static str {
        "Picks a place."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["editor"]
    }
    fn target(&self) -> ActionTarget {
        ActionTarget::Standalone
    }
    fn option_inputs(&self) -> &'static [&'static str] {
        &["place"]
    }
    fn options<'a>(
        &'a self,
        _: &'a str,
        _: &'a AdminContext,
    ) -> BoxFuture<'a, Result<Vec<backroom::Choice>, BackroomError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        input: Place,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::message(input.place)) })
    }
}

/// The index calls an action by its name, and says a page has options where that is all of it.
#[laravel::test]
async fn the_index_names_actions_as_they_are() {
    let docks = Page::new("docks", "Docks").standalone_action(Pick);
    let app = common::configure_with(warehouse(12, 8).page(docks)).create();
    let bot = mint(&app, Token::agent("bot").role("editor")).await;
    let all = names(&bridge(&app, &bot, |bridge| bridge).await);
    let index = async |left_out: &str| {
        let (acting, model) = (bot.clone(), Model::new([Turn::Text("Done.")]));
        let chosen: Vec<String> = all.iter().filter(|name| *name != left_out).cloned().collect();
        let asked = model.clone();
        app.scope(async move || {
            let bridge = acting.tools().only(chosen).ai().await?.progressive();
            bridge.attach(crate::m73a_ai::ask(&asked)).0.await?;
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
        let loader = model.request(0).tools.into_iter().find(|tool| tool.name() == LOAD);
        let Some(ToolDefinition::Function { description, .. }) = loader else {
            panic!("no loader");
        };
        let line = description.lines().find(|line| line.starts_with("- `page.docks`"));
        line.expect("the page").to_owned()
    };
    assert_eq!(index("").await, "- `page.docks` (Docks page): actions: action_pick");
    assert_eq!(
        index("page_docks_action_action_pick").await,
        "- `page.docks` (Docks page): action_action_pick_options"
    );
}

/// Four hundred tools begin as few.
#[laravel::test]
async fn a_large_panel_begins_small() {
    let (app, bot, all) = agent(40, 8).await;
    assert!(all.len() > 400, "{}", all.len());
    let model = Model::new([load(&["bins_33"]), Turn::Text("Done.")]);
    in_parts(&app, &bot, &model, None).await.0.unwrap();
    let first = model.request(0);
    let bytes: usize = first
        .tools
        .iter()
        .map(|tool| serde_json::to_string(tool).unwrap().len())
        .sum();
    assert!(
        first.tools.len() <= 40 && bytes <= 25_000,
        "{} tools, {bytes} bytes",
        first.tools.len()
    );
    assert!(model.offered()[1].ends_with(&tools_of(&all, "bins_33")));
}

// --- How many ----------------------------------------------------------------------------------

/// A provider refuses more than 128 tools: a run stops at 110, the application's own included.
#[laravel::test]
async fn a_step_never_holds_too_many_tools() {
    let (app, bot, all) = agent(8, 17).await;
    let panels = panels_own(&all).len();
    let given = async |mine: usize| {
        let model = Model::new([
            load(&["bins_00", "bins_01", "bins_02"]),
            load(&["bins_03", "bins_04", "bins_05", "page.ops"]),
            Turn::Text("Done."),
        ]);
        let mine = move |mut prompt: Text| {
            for at in 0..mine {
                prompt = prompt.tool(own(&format!("mine_{at}")));
            }
            prompt
        };
        attempt(&app, &bot, &model, AiBridge::progressive, mine)
            .await
            .0
            .unwrap();
        (model.offered().last().unwrap().len(), answer(&model))
    };
    // Room for exactly one resource more, then for one tool less than that.
    let free = 110 - panels - 1 - 3 * 20;
    let (now, told) = given(free - 20).await;
    assert_eq!(now, 110);
    assert_eq!(told["loaded"], json!(["bins_03"]));
    assert_eq!(told["budget_exceeded"], json!(["bins_04", "bins_05", "page.ops"]));
    let (now, told) = given(free - 19).await;
    // The page's one action still fits.
    assert_eq!(now, 110 - 20 + 1 + 1);
    assert_eq!(told["loaded"], json!(["page.ops"]));
    assert_eq!(told["budget_exceeded"], json!(["bins_03", "bins_04", "bins_05"]));
}

/// Small resources end at eight.
#[laravel::test]
async fn a_run_works_with_so_many_resources() {
    let (app, bot, all) = agent(20, 0).await;
    let model = Model::new([
        load(&["bins_00", "bins_01", "bins_02", "bins_03", "bins_04"]),
        load(&["bins_05", "bins_06", "bins_07", "bins_08", "vault"]),
        call("bins_09_get", json!({ "id": "1" })),
        Turn::Text("Done."),
    ]);
    in_parts(&app, &bot, &model, None).await.0.unwrap();
    let offered = model.offered();
    assert!(offered[2].ends_with(&tools_of(&all, "bins_07")));
    // Calling the ninth doesn't bring it either.
    assert_eq!(offered[3], offered[2]);
    let told = answer(&model);
    assert_eq!(told["budget_exceeded"], json!(["bins_08"]));
    assert_eq!(told["not_available"], json!(["vault"]));
}

/// A screen whose resource doesn't fit is left out. A prompt with too many tools of its own fails
/// before a request, and so does one whose `prepare_step` puts too many back.
#[laravel::test]
async fn an_agents_own_tools_count() {
    let (app, bot, all) = agent(8, 17).await;
    let panels = panels_own(&all).len();
    let begin = async |mine: usize| {
        let model = Model::new([Turn::Text("Done.")]);
        let screen = |bridge: AiBridge| bridge.progressive_with_context(Some("bins_01".to_owned()));
        let mine = move |mut prompt: Text| {
            for at in 0..mine {
                prompt = prompt.tool(own(&format!("mine_{at}")));
            }
            prompt
        };
        let (reply, _) = attempt(&app, &bot, &model, screen, mine).await;
        (reply.map(|_| ()), model.offered())
    };
    let room = 110 - panels - 1;
    assert_eq!(begin(room - 20).await.1[0].len(), 110);
    assert_eq!(begin(room - 19).await.1[0].len(), 110 - 20 + 1);
    assert_eq!(begin(room).await.1[0].len(), 110);
    let (reply, offered) = begin(room + 1).await;
    let error = format!("{:?}", reply.unwrap_err());
    assert!(error.contains("111 tools"), "{error}");
    assert!(offered.is_empty(), "a request was made");

    let model = Model::new([load(&["bins_01"])]);
    let grows = move |prompt: Text| {
        prompt.prepare_step(|step| {
            let mut tools = step.tools.clone();
            if step.number == 1 {
                tools.extend((0..100).map(|at| ToolDefinition::Function {
                    name: format!("more_{at}"),
                    description: "More.".to_owned(),
                    parameters: json!({ "type": "object" }),
                    strict: false,
                }));
            }
            ready(Ok(step.with_tools(tools)))
        })
    };
    let (reply, _) = attempt(&app, &bot, &model, AiBridge::progressive, grows).await;
    assert!(format!("{:?}", reply.unwrap_err()).contains("a provider may refuse more than 110"));
    assert_eq!(model.requests(), 1);
}

/// An application's tool that is away for a step keeps its place: what was loaded meanwhile leaves
/// room for it to come back.
#[laravel::test]
async fn a_tool_that_is_away_keeps_its_place() {
    let (app, bot, all) = agent(8, 17).await;
    let panels = panels_own(&all).len();
    let model = Model::new([
        call("whoami", json!({})),
        load(&["bins_00"]),
        call("mine_0", json!({})),
        Turn::Text("Done."),
    ]);
    // Without one of them, one resource would fit exactly.
    let mine = 110 - panels - 1 - 20 + 1;
    let mine = move |mut prompt: Text| {
        for at in 0..mine {
            prompt = prompt.tool(own(&format!("mine_{at}")));
        }
        prompt.prepare_step(|step| {
            let away = step.number == 1;
            ready(Ok(if away { step.without_tools(["mine_0"]) } else { step }))
        })
    };
    let (reply, _) = attempt(&app, &bot, &model, AiBridge::progressive, mine).await;
    assert_eq!(reply.unwrap().text, "Done.");
    let offered = model.offered();
    let has = |at: usize| offered[at].contains(&"mine_0".to_owned());
    assert_eq!([has(0), has(1), has(2)], [true, false, true]);
    let messages = serde_json::to_value(&model.request(2).messages).unwrap();
    let told = find(&messages, "not_available").expect("the loader's answer");
    assert_eq!(told["budget_exceeded"], json!(["bins_00"]));
    assert!(model.results().join("").contains("clear"), "its tool ran again");
}

// --- Beside an application's own ---------------------------------------------------------------

/// The application's tools stay, first and at every step, and one it takes away itself stays away.
#[laravel::test]
async fn the_applications_tools_stay() {
    let (app, bot, all) = agent(12, 8).await;
    let model = Model::new([
        calls(&[("weather", json!({})), (LOAD, json!({ "resources": ["bins_03"] }))]),
        Turn::Text("Sunny."),
    ]);
    let mine = |prompt: Text| {
        prompt
            .tool(own("weather"))
            .prepare_step(|step| ready(Ok(step.without_tools(["search", "bins_03_delete"]))))
    };
    attempt(&app, &bot, &model, AiBridge::progressive, mine)
        .await
        .0
        .unwrap();
    let offered = model.offered();
    assert!(
        offered
            .iter()
            .all(|step| step[0] == "weather" && !step.contains(&"search".to_owned()))
    );
    let mut rest = tools_of(&all, "bins_03");
    rest.retain(|name| name != "bins_03_delete");
    assert_eq!(offered[1][offered[0].len()..], rest);
}

/// Two tools of one name are refused before a request, also while backroom's isn't offered.
#[laravel::test]
async fn a_name_taken_twice_is_refused_though_it_isnt_offered() {
    let (app, bot, _) = agent(12, 8).await;
    for name in ["bins_03_get", LOAD] {
        let model = Model::new([]);
        let (reply, _) = attempt(&app, &bot, &model, AiBridge::progressive, move |prompt| {
            prompt.tool(own(name))
        })
        .await;
        let error = format!("{:?}", reply.unwrap_err());
        assert!(error.contains(&format!("two tools named `{name}`")), "{error}");
        assert_eq!(model.requests(), 0);
    }
    // Without the loader, its name is the application's to use.
    let model = Model::new([call(LOAD, json!({})), Turn::Text("Done.")]);
    let (reply, _) = attempt(&app, &bot, &model, |bridge| bridge, |prompt| prompt.tool(own(LOAD))).await;
    reply.unwrap();
    assert!(model.results().join("").contains("clear"));
}

/// A prompt that insists on a tool has it.
#[laravel::test]
async fn a_tool_the_prompt_insists_on_is_offered() {
    let (app, bot, _) = agent(12, 8).await;
    let model = Model::new([call("bins_09_get", json!({ "id": "1" })), Turn::Text("Done.")]);
    let insists = |prompt: Text| prompt.tool_choice(ToolChoice::tool("bins_09_get"));
    attempt(&app, &bot, &model, AiBridge::progressive, insists)
        .await
        .0
        .unwrap();
    assert!(model.offered()[0].contains(&"bins_09_get".to_owned()));
}

/// It has it before the screen's, and a prompt that can't have it fails before a request.
#[laravel::test]
async fn a_forced_tool_comes_before_the_screens_or_the_prompt_fails() {
    let (app, bot, all) = agent(12, 17).await;
    let panels = panels_own(&all).len();
    let forced = async |mine: usize| {
        let model = Model::new([call("bins_02_get", json!({ "id": "1" })), Turn::Text("Done.")]);
        let screen = |bridge: AiBridge| bridge.progressive_with_context(Some("bins_01".to_owned()));
        let insists = move |mut prompt: Text| {
            for at in 0..mine {
                prompt = prompt.tool(own(&format!("mine_{at}")));
            }
            prompt.tool_choice(ToolChoice::tool("bins_02_get"))
        };
        let (reply, _) = attempt(&app, &bot, &model, screen, insists).await;
        (reply.map(|_| ()), model.offered())
    };
    // Room for one of the two.
    let room = 110 - panels - 1;
    let (reply, offered) = forced(room - 20).await;
    reply.unwrap();
    assert_eq!(offered[0].len(), 110);
    assert!(offered[0].ends_with(&tools_of(&all, "bins_02")), "{:?}", offered[0]);
    // Room for neither.
    let (reply, offered) = forced(room - 19).await;
    let error = format!("{:?}", reply.unwrap_err());
    assert!(error.contains("must call `bins_02_get`"), "{error}");
    assert!(offered.is_empty(), "a request was made");

    // It may be `prepare_step` that insists, also on what it took away itself.
    let model = Model::new([]);
    let contradicts = |prompt: Text| {
        prompt.prepare_step(|step| {
            let mut step = step.without_tools(["bins_02_get"]);
            step.tool_choice = Some(ToolChoice::tool("bins_02_get"));
            ready(Ok(step))
        })
    };
    let (reply, _) = attempt(&app, &bot, &model, AiBridge::progressive, contradicts).await;
    let error = format!("{:?}", reply.unwrap_err());
    assert!(error.contains("must call `bins_02_get`"), "{error}");
    assert_eq!(model.requests(), 0);
}

/// An application that hands the tools over in another order doesn't change the request, so a
/// provider's cache of it holds.
#[laravel::test]
async fn the_order_is_the_listings_whatever_the_application_does() {
    let (app, bot, _) = agent(12, 8).await;
    let offered = async |turned: bool| {
        let model = Model::new([load(&["bins_03"]), Turn::Text("Done.")]);
        let turn = move |prompt: Text| {
            prompt.prepare_step(move |step| {
                let mut tools = step.tools.clone();
                if turned && step.number == 1 {
                    tools.reverse();
                }
                ready(Ok(step.with_tools(tools)))
            })
        };
        attempt(&app, &bot, &model, AiBridge::progressive, turn)
            .await
            .0
            .unwrap();
        model.offered()
    };
    assert_eq!(offered(true).await, offered(false).await);
}

/// Middleware added before the bridge is held to the limit like everything else of the prompt.
#[laravel::test]
async fn what_earlier_middleware_adds_counts() {
    let (app, bot, _) = agent(12, 8).await;
    let model = Model::new([]);
    let adds = |prompt: Text| {
        prompt.middleware(middleware_fn(|step: PendingStep, next: Next| {
            let mut tools = step.tools.clone();
            tools.extend((0..110).map(|at| ToolDefinition::Function {
                name: format!("more_{at}"),
                description: "More.".to_owned(),
                parameters: json!({ "type": "object" }),
                strict: false,
            }));
            async move { next.run(step.with_tools(tools)).await }
        }))
    };
    let (reply, _) = attempt(&app, &bot, &model, AiBridge::progressive, adds).await;
    assert!(format!("{:?}", reply.unwrap_err()).contains("a provider may refuse more than 110"));
    assert_eq!(model.requests(), 0);
}

/// Each prompt of one bridge loads for itself, and a backup provider, which goes on with the
/// conversation, keeps what was loaded in it.
#[laravel::test]
async fn each_prompt_loads_for_itself() {
    let (app, bot, _) = agent(12, 8).await;
    let (one, two) = (
        Model::new([load(&["bins_01"]), Turn::Text("Done.")]),
        Model::new([load(&["bins_02"]), Turn::Text("Done.")]),
    );
    let models = [one.clone(), two.clone()];
    let acting = bot.clone();
    app.scope(async move || {
        let bridge = acting.tools().ai().await?.progressive();
        for model in &models {
            let (prompt, _) = bridge.attach(crate::m73a_ai::ask(model));
            prompt.await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    assert_eq!(one.offered()[0], two.offered()[0]);
    assert!(!two.offered()[1].contains(&"bins_01_get".to_owned()));

    let first = Model::new([load(&["bins_01"]), Turn::Overloaded]);
    let backup = Model::new([Turn::Text("Done.")]);
    let next = backup.clone();
    let (reply, _) = attempt(
        &app,
        &bot,
        &first,
        |bridge| bridge.progressive_with_context(Some("bins_05".to_owned())),
        move |prompt| prompt.fallback(custom_provider(next)),
    )
    .await;
    reply.unwrap();
    assert!(first.offered()[1].contains(&"bins_01_get".to_owned()));
    assert!(first.offered()[0].contains(&"bins_05_get".to_owned()));
    assert_eq!(backup.offered(), [first.offered()[1].clone()]);
}
