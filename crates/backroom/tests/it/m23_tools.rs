//! The agent tools in-process. `Acting::tools()` lists and calls MCP's tools with the
//! same checks (parity); `.read_only()` is a ceiling on tools that leaves the actor alone and
//! is enforced again where the kernel decides approval and queueing; `.resources(S)`
//! chooses the tools of `S` and narrows the panel tools before any work; every call
//! re-resolves the actor; an in-process upload refuses inside a transaction;
//! resource slugs differ by more than case.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use backroom::prelude::*;
use backroom::tools::ToolOutput;
use backroom::{Acting, Minted, ModelAction, ModelStore, QueueSpec, Token};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common;

/// Crates, on the runs tests' parcels table.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M23Crate {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M23Crate {
    fn options(o: &mut Options<Self>) {
        o.slug("m23-crates");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M23Crate::id);
        f.field(M23Crate::name).searchable(true);
        f.field(M23Crate::status);
        f.field(M23Crate::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![peek, mark, census, review, Flip, Fickle, nest]
    }
}

/// Bins, on the same table.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M23Bin {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M23Bin {
    fn options(o: &mut Options<Self>) {
        o.slug("m23-bins");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M23Bin::id);
        f.field(M23Bin::name).searchable(true);
        f.field(M23Bin::status);
        f.field(M23Bin::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![bin_census, bin_review]
    }
}

/// Reads a bin, queued.
#[backroom::action(read_only, roles("admin", "crew"), queued)]
async fn bin_census(rows: Targets<M23Bin>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", rows.len())))
}

/// Reads a bin, once an admin approves.
#[backroom::action(read_only, roles("admin", "crew"), approval(by("admin")))]
async fn bin_review(rows: Targets<M23Bin>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Reviewed {}.", rows.len())))
}

/// Reads, at once.
#[backroom::action(read_only, roles("admin", "crew"))]
async fn peek(rows: Targets<M23Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Peeked at {}.", rows.len())))
}

/// Writes, at once.
#[backroom::action(mutating, roles("admin", "crew"))]
async fn mark(rows: Targets<M23Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Marked {}.", rows.len())))
}

/// Reads, queued.
#[backroom::action(read_only, roles("admin", "crew"), queued)]
async fn census(rows: Targets<M23Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", rows.len())))
}

/// Reads, once an admin approves.
#[backroom::action(read_only, roles("admin", "crew"), approval(by("admin")))]
async fn review(rows: Targets<M23Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Reviewed {}.", rows.len())))
}

/// The context `nest` last ran under.
static NESTED: Mutex<Option<AdminContext>> = Mutex::new(None);

/// Reads, and keeps its context: a toolset the app makes from it (as an action body might)
/// must stay under a read-only caller's ceiling.
#[backroom::action(read_only, roles("admin", "crew"))]
async fn nest(ctx: &AdminContext, rows: Targets<M23Crate>) -> backroom::Result<ActionResponse> {
    *NESTED.lock().unwrap() = Some(ctx.clone());
    Ok(ActionResponse::message(format!("Nested {}.", rows.len())))
}

/// How often each actor's `flip` policy was asked.
static FLIPS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

/// A read-only action whose approval policy changes under the caller: none the first time an
/// actor asks, required after that (state an app's `approval(ctx)` may read).
#[derive(Clone, Copy, Debug, Default)]
pub struct Flip;

/// No input.
#[derive(Clone, Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct Nothing {}

impl Action for Flip {
    type Input = Nothing;

    fn name(&self) -> &'static str {
        "flip"
    }
    fn label(&self) -> &'static str {
        "Flip"
    }
    fn description(&self) -> &'static str {
        "Needs approval from the second time its policy is read."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        let mut flips = FLIPS.lock().unwrap();
        let asked = flips.entry(ctx.actor.id.clone()).or_default();
        *asked += 1;
        if *asked == 1 {
            ApprovalPolicy::None
        } else {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "crew"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Nothing,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::message(format!("Flipped {}.", ids.len()))) })
    }
}

impl ModelAction<M23Crate> for Flip {}

std::thread_local! {
    /// How many more times `fickle`'s `queue()` answers `None` on this test's thread.
    static UNQUEUED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A read-only action that is queued, except for the next few times its `queue()` is read on
/// the test's thread: the kernel must decide on one answer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fickle;

impl Action for Fickle {
    type Input = Nothing;

    fn name(&self) -> &'static str {
        "fickle"
    }
    fn label(&self) -> &'static str {
        "Fickle"
    }
    fn description(&self) -> &'static str {
        "Queued, unless the test says otherwise for a few reads."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "crew"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        let left = UNQUEUED.get();
        if left > 0 {
            UNQUEUED.set(left - 1);
            None
        } else {
            Some(QueueSpec::default())
        }
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Nothing,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::message(format!("Fickle {}.", ids.len()))) })
    }
}

impl ModelAction<M23Crate> for Fickle {}

const CRATES: N<'static> = N::Only(&["m23-crates"]);
const BOTH: N<'static> = N::Only(&["m23-crates", "m23-bins"]);

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

async fn mint(app: &Application, token: Token) -> Minted {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
}

/// Two rows named `Shared …`, which both resources read (they share a table); their ids.
async fn seed(app: &Application) -> Vec<String> {
    app.scope(async || {
        for name in ["Shared crate A", "Shared crate B"] {
            let now = laravel::now().timestamp();
            laravel::db::table("m15_parcels")
                .insert(laravel::db::values! { name: name, status: "open", owner: "team", created_at: now, updated_at: now })
                .await?;
        }
        let ids: Vec<i64> = laravel::db::table("m15_parcels")
            .filter(laravel::db::col("name").like("Shared crate %"))
            .order_by("id")
            .pluck("id")
            .await?;
        Ok::<_, laravel::Error>(ids.into_iter().map(|id| id.to_string()).collect())
    })
    .await
    .expect("seeded")
}

async fn audit_rows(app: &Application) -> i64 {
    common::count_sql(app, "SELECT COUNT(*) FROM backroom_audit_logs".to_owned()).await
}

async fn approvals_for(app: &Application, action: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_approvals WHERE action_name = '{action}'"),
    )
    .await
}

fn names(specs: &[backroom::tools::ToolSpec]) -> Vec<String> {
    specs.iter().map(|spec| spec.name.clone()).collect()
}

/// How a call's tools are narrowed.
#[derive(Clone, Copy)]
enum N<'s> {
    Open,
    ReadOnly,
    Only(&'s [&'s str]),
}

async fn call(acting: &Acting, how: N<'_>, name: &str, args: Value) -> backroom::Result<ToolOutput> {
    let tools = match how {
        N::Open => acting.tools(),
        N::ReadOnly => acting.tools().read_only(),
        N::Only(slugs) => acting.tools().resources(slugs.iter().copied()),
    };
    tools.call(name, args).await
}

fn code(result: &backroom::Result<ToolOutput>) -> u16 {
    match result {
        Ok(output) if output.is_error => 0,
        Ok(_) => 200,
        Err(error) => error.status().as_u16(),
    }
}

// --- The read-only ceiling -----------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_read_only_ceiling_offers_reads_and_refuses_the_rest_as_unknown(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-crew").role("crew")).await;
    let open = names(
        &app.scope(async || crew.acting.tools().list().await)
            .await
            .expect("list"),
    );
    for name in [
        "m23-crates_delete",
        "m23-crates_action_mark",
        "m23-crates_action_census",
        "m23-crates_action_review",
        "runs_cancel",
    ] {
        assert!(open.contains(&name.to_owned()), "{name} in {open:?}");
    }
    let listed = names(
        &app.scope(async || crew.acting.tools().read_only().list().await)
            .await
            .expect("list"),
    );
    for name in [
        "m23-crates_list",
        "m23-crates_get",
        "m23-crates_action_peek",
        "search",
        "whoami",
        "runs_list",
    ] {
        assert!(listed.contains(&name.to_owned()), "{name} in {listed:?}");
    }
    for name in [
        "m23-crates_create",
        "m23-crates_update",
        "m23-crates_delete",
        "m23-crates_action_mark",
        "m23-crates_action_census",
        "m23-crates_action_review",
        "runs_cancel",
        "uploads_create",
        "notify",
        "pages_update",
    ] {
        assert!(!listed.contains(&name.to_owned()), "{name} in {listed:?}");
    }

    // A write or a deferral is unknown, with no audit row.
    let before = audit_rows(&app).await;
    for (name, args) in [
        ("m23-crates_delete", json!({ "id": ids[0] })),
        ("m23-crates_action_mark", json!({ "target_ids": [ids[0]] })),
        ("m23-crates_action_review", json!({ "target_ids": [ids[0]] })),
        ("m23-crates_action_census", json!({ "target_ids": [ids[0]] })),
    ] {
        let refused = app
            .scope(async || call(&crew.acting, N::ReadOnly, name, args).await)
            .await;
        assert_eq!(code(&refused), 404, "{name}: {refused:?}");
    }
    // The panel tools that write or defer, too.
    for (name, args) in [
        ("runs_cancel", json!({ "id": "0" })),
        ("uploads_create", json!({ "resource": "m23-crates", "field": "name" })),
        ("notify", json!({ "message": "hi" })),
        ("pages_update", json!({ "id": "home" })),
    ] {
        let refused = app
            .scope(async || call(&crew.acting, N::ReadOnly, name, args).await)
            .await;
        assert_eq!(code(&refused), 404, "{name}: {refused:?}");
    }
    assert_eq!(audit_rows(&app).await, before, "no audit row");
    assert_eq!(approvals_for(&app, "review").await, 0);

    // A read runs.
    let peeked = app
        .scope(async || {
            call(
                &crew.acting,
                N::ReadOnly,
                "m23-crates_action_peek",
                json!({ "target_ids": [ids[0]] }),
            )
            .await
        })
        .await
        .expect("peeked");
    assert_eq!(peeked.value["message"], "Peeked at 1.", "{peeked:?}");

    // A read the actor may not make isn't listed, so it is refused as an unknown tool.
    let refused = app
        .scope(async || call(&crew.acting, N::ReadOnly, "articles_list", json!({})).await)
        .await;
    assert_eq!(code(&refused), 404, "{refused:?}");
}

#[laravel::test(app = app)]
async fn the_kernel_refuses_a_deferral_the_list_time_check_missed(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-flipper").role("crew")).await;
    // The ceiling's pre-filter reads `flip`'s policy first (none), the kernel next (required).
    let refused = app
        .scope(async || {
            call(
                &crew.acting,
                N::ReadOnly,
                "m23-crates_action_flip",
                json!({ "target_ids": [ids[0]] }),
            )
            .await
        })
        .await;
    assert_eq!(code(&refused), 404, "{refused:?}");
    assert_eq!(approvals_for(&app, "flip").await, 0, "no request stored");
    // Recorded as a denied call, like the kernel's other refusals at that point.
    let denied = common::count_sql(
        &app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied' AND actor_id = 'agent:m23-flipper'"
            .to_owned(),
    )
    .await;
    assert_eq!(denied, 1);
}

/// The ceiling and the dispatch read one answer to `queue()`: however many reads answer `None`,
/// a read-only call either runs at once or is refused, and never queues a run.
#[laravel::test(app = app)]
async fn the_ceiling_and_the_dispatch_agree_on_queueing(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-fickle").role("crew")).await;
    let runs = || {
        common::count_sql(
            &app,
            "SELECT COUNT(*) FROM backroom_runs WHERE action_name = 'fickle'".to_owned(),
        )
    };
    let before = runs().await;
    for unqueued in 0..=4 {
        UNQUEUED.set(unqueued);
        let answer = app
            .scope(async || {
                call(
                    &crew.acting,
                    N::ReadOnly,
                    "m23-crates_action_fickle",
                    json!({ "target_ids": [ids[0]] }),
                )
                .await
            })
            .await;
        assert!(matches!(code(&answer), 200 | 404), "{unqueued}: {answer:?}");
        assert_eq!(runs().await, before, "{unqueued}: no run under the ceiling");

        // A dry run that passes the ceiling doesn't promise a queued run either.
        UNQUEUED.set(unqueued);
        let dry = app
            .scope(async || {
                call(
                    &crew.acting,
                    N::ReadOnly,
                    "m23-crates_action_fickle",
                    json!({ "target_ids": [ids[0]], "dry_run": true }),
                )
                .await
            })
            .await;
        match &dry {
            Ok(output) => assert!(output.value["queued"].is_null(), "{unqueued}: {output:?}"),
            Err(_) => assert_eq!(code(&dry), 404, "{unqueued}: {dry:?}"),
        }
    }
    UNQUEUED.set(0);
}

/// A toolset made from a read-only call's context is read-only too.
#[laravel::test(app = app)]
async fn a_toolset_made_under_the_ceiling_keeps_it(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-nest").role("crew")).await;
    // `delete` is no action, so only the toolset's own ceiling can refuse it.
    for (how, id, expected) in [(N::Open, &ids[0], 200), (N::ReadOnly, &ids[1], 404)] {
        let id = id.clone();
        let answer = app
            .scope(async || {
                call(
                    &crew.acting,
                    how,
                    "m23-crates_action_nest",
                    json!({ "target_ids": [id] }),
                )
                .await?;
                let ctx = NESTED.lock().unwrap().take().expect("nest ran");
                let rt = laravel::resolve::<backroom::PanelRegistry>()
                    .await
                    .map(|registry| registry.default_panel().clone())
                    .map_err(BackroomError::from)?;
                let Value::Object(args) = json!({ "id": id }) else {
                    unreachable!()
                };
                backroom::tools::Toolset::new(&rt, &ctx)
                    .call("m23-crates_delete", args)
                    .await
            })
            .await;
        assert_eq!(code(&answer), expected, "{answer:?}");
    }
}

// --- Resources -----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn resources_choose_their_tools_and_narrow_the_panel_tools_first(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-chooser").role("crew")).await;
    let listed = app
        .scope(async || crew.acting.tools().resources(["m23-crates"]).list().await)
        .await
        .expect("list");
    let listed_names = names(&listed);
    assert!(listed_names.contains(&"m23-crates_list".to_owned()), "{listed_names:?}");
    assert!(listed_names.contains(&"whoami".to_owned()), "{listed_names:?}");
    for name in ["m23-bins_list", "widgets", "pages_list", "notify"] {
        assert!(!listed_names.contains(&name.to_owned()), "{name} in {listed_names:?}");
    }
    let approvals = listed
        .iter()
        .find(|spec| spec.name == "approvals_list")
        .expect("approvals_list");
    assert!(
        approvals
            .description
            .contains("you made yourself, never the whole Approvals inbox"),
        "an agent sees its own requests only: {}",
        approvals.description
    );
    assert_eq!(
        approvals.input_schema["properties"]["resource"]["enum"],
        json!(["m23-crates"])
    );
    assert!(
        approvals
            .input_schema
            .get("required")
            .is_none_or(|required| !required.to_string().contains("resource"))
    );

    // Another resource's tools, and panel tools aimed at it, are unknown before any work.
    let before = audit_rows(&app).await;
    for (name, args) in [
        ("m23-bins_list", json!({})),
        ("metrics", json!({ "resource": "m23-bins" })),
        ("approvals_list", json!({ "resource": "m23-bins" })),
        ("runs_list", json!({ "resource": "m23-bins" })),
        (
            "uploads_create",
            json!({ "resource": "m23-bins", "field": "name", "file": {} }),
        ),
        ("widgets", json!({})),
        ("pages_list", json!({})),
        ("notify", json!({})),
    ] {
        let refused = app.scope(async || call(&crew.acting, CRATES, name, args).await).await;
        assert_eq!(code(&refused), 404, "{name}: {refused:?}");
    }
    assert_eq!(audit_rows(&app).await, before, "no audit row");

    // `search` reads only the chosen resources (both resources read the same rows here).
    let everywhere = app
        .scope(async || call(&crew.acting, N::Open, "search", json!({ "q": "Shared" })).await)
        .await
        .expect("search");
    let hit_resources = |output: &ToolOutput| -> Vec<String> {
        output.value["data"]
            .as_array()
            .expect("hits")
            .iter()
            .map(|hit| hit["resource"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    assert!(
        hit_resources(&everywhere).contains(&"m23-bins".to_owned()),
        "{everywhere:?}"
    );
    let chosen = app
        .scope(async || call(&crew.acting, CRATES, "search", json!({ "q": "Shared" })).await)
        .await
        .expect("search");
    let found = hit_resources(&chosen);
    assert!(
        !found.is_empty() && found.iter().all(|slug| slug == "m23-crates"),
        "{found:?}"
    );

    // A stored request or run of another resource is unknown, before projection or waiting.
    let receipt = app
        .scope(async || {
            call(
                &crew.acting,
                N::Open,
                "m23-bins_action_bin_review",
                json!({ "target_ids": [ids[0]] }),
            )
            .await
        })
        .await
        .expect("requested");
    let approval = receipt.value["approval_id"].as_str().expect("approval_id").to_owned();
    let refused = app
        .scope(async || call(&crew.acting, CRATES, "approvals_get", json!({ "id": approval })).await)
        .await;
    assert_eq!(code(&refused), 404, "{refused:?}");
    let seen = app
        .scope(async || {
            call(
                &crew.acting,
                N::Only(&["m23-bins"]),
                "approvals_get",
                json!({ "id": approval }),
            )
            .await
        })
        .await
        .expect("seen");
    assert_eq!(seen.value["data"]["id"], json!(approval));
    let queued = app
        .scope(async || {
            call(
                &crew.acting,
                N::Open,
                "m23-bins_action_bin_census",
                json!({ "target_ids": [ids[0]] }),
            )
            .await
        })
        .await
        .expect("queued");
    let run = queued.value["run_id"].as_str().expect("run_id").to_owned();
    for name in ["runs_get", "runs_cancel"] {
        let refused = app
            .scope(async || call(&crew.acting, CRATES, name, json!({ "id": run, "wait_seconds": 5 })).await)
            .await;
        assert_eq!(code(&refused), 404, "{name}: {refused:?}");
    }

    // One chosen resource fills `resource`; several make it required.
    let one = app
        .scope(async || call(&crew.acting, CRATES, "approvals_list", json!({})).await)
        .await
        .expect("listed");
    assert_eq!(one.value["data"], json!([]), "only crates: {one:?}");
    let listed = app
        .scope(async || crew.acting.tools().resources(["m23-crates", "m23-bins"]).list().await)
        .await
        .expect("list");
    let approvals = listed
        .iter()
        .find(|spec| spec.name == "approvals_list")
        .expect("approvals_list");
    assert_eq!(
        approvals.input_schema["properties"]["resource"]["enum"],
        json!(["m23-bins", "m23-crates"])
    );
    assert!(
        approvals.input_schema["required"].to_string().contains("resource"),
        "{approvals:?}"
    );
    let missing = app
        .scope(async || call(&crew.acting, BOTH, "approvals_list", json!({})).await)
        .await;
    assert_eq!(code(&missing), 422, "{missing:?}");
    let bins = app
        .scope(async || call(&crew.acting, BOTH, "approvals_list", json!({ "resource": "m23-bins" })).await)
        .await
        .expect("listed");
    assert_eq!(bins.value["data"].as_array().map(Vec::len), Some(1), "{bins:?}");
}

#[laravel::test(app = app)]
async fn a_narrowing_is_a_set_checked_on_every_call(app: Application) {
    let crew = mint(&app, Token::agent("m23-sets").role("crew")).await;
    let tools = &crew.acting;
    // Empty, unknown, and nothing left after a second choice: `422` on list and call.
    for narrowed in [
        tools.tools().resources(Vec::<String>::new()),
        tools.tools().resources(["m23-nowhere"]),
        tools.tools().resources(["m23-crates"]).resources(["m23-bins"]),
    ] {
        let listed = app.scope(async || narrowed.list().await).await;
        assert!(
            matches!(&listed, Err(error) if error.status().as_u16() == 422),
            "{listed:?}"
        );
        // Any tool, listed, unlisted (the audit log isn't the crew's) or unknown: the narrowing's
        // own `422`, never the unknown tool's `404`.
        for name in ["whoami", "audit_list", "articles_list", "m23-nowhere_drop"] {
            let called = app.scope(async || narrowed.call(name, json!({})).await).await;
            assert!(
                matches!(&called, Err(error) if error.status().as_u16() == 422),
                "{name}: {called:?}"
            );
        }
    }
    // Duplicates collapse; a second choice narrows within the first; with `.read_only()` both hold.
    let narrowed = tools
        .tools()
        .resources(["m23-crates", "m23-bins", "m23-crates"])
        .resources(["m23-bins"])
        .read_only();
    let listed = names(&app.scope(async || narrowed.list().await).await.expect("list"));
    assert!(listed.contains(&"m23-bins_list".to_owned()), "{listed:?}");
    assert!(!listed.iter().any(|name| name.starts_with("m23-crates_")), "{listed:?}");
    assert!(!listed.contains(&"m23-bins_update".to_owned()), "{listed:?}");
}

/// The m23 resources alone: nothing every actor may list.
fn bare() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .create()
}

/// Calls `name` as listed or not, asserting which: an unlisted one answers exactly as a tool that
/// doesn't exist; a listed one answers.
async fn assert_listed(app: &Application, tools: &backroom::ActingTools<'_>, name: &str, args: Value, listed: bool) {
    let offered = names(&app.scope(async || tools.list().await).await.expect("list"));
    assert_eq!(offered.contains(&name.to_owned()), listed, "{name} in {offered:?}");
    let called = app.scope(async || tools.call(name, args.clone()).await).await;
    if listed {
        assert!(
            matches!(&called, Ok(output) if !output.is_error),
            "{name} {args}: {called:?}"
        );
    } else {
        let nonexistent = app.scope(async || tools.call("m23-crates_drop", json!({})).await).await;
        assert_eq!(code(&called), 404, "{name} {args}: {called:?}");
        assert_eq!(format!("{called:?}"), format!("{nonexistent:?}"), "{name} {args}");
    }
}

/// `search` and the run tools answer as nonexistent wherever the listing leaves them out, even
/// with nothing to refuse: `search` beside no resource the caller can list or, narrowed, none it
/// can search; the run tools beside no queued action.
#[laravel::test(app = bare)]
async fn unlisted_search_and_run_tools_answer_as_nonexistent(app: Application) {
    seed(&app).await;
    let outsider = mint(&app, Token::agent("m23-outsider").role("outsider")).await;
    let crew = mint(&app, Token::agent("m23-searcher").role("crew")).await;
    let open = crew.acting.tools();
    assert_listed(&app, &open, "search", json!({ "q": "Shared crate" }), true).await;
    assert_listed(&app, &open, "search", json!({ "q": "zz nothing" }), true).await;
    assert_listed(
        &app,
        &outsider.acting.tools(),
        "search",
        json!({ "q": "zz nothing" }),
        false,
    )
    .await;
    assert_listed(&app, &open, "runs_list", json!({}), true).await;
}

/// Narrowed to a resource it can list but not search, with no queued action: `search` and the
/// run tools are unlisted, and answer so.
#[laravel::test(app = app)]
async fn narrowed_out_search_and_run_tools_answer_as_nonexistent(app: Application) {
    seed(&app).await;
    let crew = mint(&app, Token::agent("m23-narrow-searcher").role("crew")).await;
    let opaque = crew.acting.tools().resources(["opaque"]);
    for (name, args) in [
        ("search", json!({ "q": "Shared crate" })),
        ("runs_list", json!({})),
        ("runs_get", json!({ "id": "01J00000000000000000000000" })),
        ("runs_cancel", json!({ "id": "01J00000000000000000000000" })),
    ] {
        assert_listed(&app, &opaque, name, args, false).await;
    }
    let bins = crew.acting.tools().resources(["m23-bins"]);
    assert_listed(&app, &bins, "search", json!({ "q": "zz nothing" }), true).await;
    assert_listed(&app, &bins, "runs_list", json!({}), true).await;
}

/// `audit_list` under `.resources(S)`: its `resource` is one of `S`, required with several and
/// defaulted with one; outside `S` it is unknown; a non-admin is still refused (`403`).
#[laravel::test(app = app)]
async fn the_audit_list_is_narrowed_like_the_other_lists(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-audited").role("crew")).await;
    app.scope(async || {
        call(
            &crew.acting,
            N::Open,
            "m23-bins_action_bin_census",
            json!({ "target_ids": [ids[0]] }),
        )
        .await?;
        call(
            &crew.acting,
            N::Open,
            "m23-crates_action_peek",
            json!({ "target_ids": [ids[0]] }),
        )
        .await
    })
    .await
    .expect("audited calls");

    let both = app
        .scope(async || {
            backroom::panel()
                .await?
                .acting_as(uploader())
                .tools()
                .resources(["m23-crates", "m23-bins"])
                .list()
                .await
        })
        .await
        .expect("list");
    let audit = both.iter().find(|spec| spec.name == "audit_list").expect("audit_list");
    assert_eq!(
        audit.input_schema["properties"]["resource"]["enum"],
        json!(["m23-bins", "m23-crates"])
    );
    assert!(
        audit.input_schema["required"].to_string().contains("resource"),
        "{audit:?}"
    );
    let missing = app
        .scope(async || {
            call(
                &backroom::panel().await?.acting_as(uploader()),
                BOTH,
                "audit_list",
                json!({}),
            )
            .await
        })
        .await;
    assert_eq!(code(&missing), 422, "{missing:?}");

    let outside = app
        .scope(async || {
            call(
                &backroom::panel().await?.acting_as(uploader()),
                CRATES,
                "audit_list",
                json!({ "resource": "m23-bins" }),
            )
            .await
        })
        .await;
    assert_eq!(code(&outside), 404, "{outside:?}");
    let defaulted = app
        .scope(async || {
            call(
                &backroom::panel().await?.acting_as(uploader()),
                CRATES,
                "audit_list",
                json!({}),
            )
            .await
        })
        .await
        .expect("audit_list");
    let slugs: Vec<&str> = defaulted.value["data"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["resource_slug"].as_str())
        .collect();
    assert!(
        !slugs.is_empty() && slugs.iter().all(|slug| *slug == "m23-crates"),
        "{defaulted:?}"
    );

    let refused = app
        .scope(async || call(&crew.acting, CRATES, "audit_list", json!({})).await)
        .await;
    // Unlisted for this actor, so it is a nonexistent tool.
    assert_eq!(code(&refused), 404, "{refused:?}");
}

// --- Parity with MCP -------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn in_process_calls_answer_what_mcp_answers(app: Application) {
    let ids = seed(&app).await;
    let crew = mint(&app, Token::agent("m23-twin").role("crew")).await;
    let raw = crew.secret.expose().to_owned();
    let acting = crew.acting.clone().via(Surface::Mcp);
    let calls = [
        ("m23-crates_list", json!({ "filters": { "status": { "eq": "open" } } })),
        ("m23-crates_get", json!({ "id": ids[0] })),
        ("m23-crates_action_peek", json!({ "target_ids": [ids[0]] })),
        (
            "m23-crates_action_peek",
            json!({ "target_ids": [ids[0]], "dry_run": true }),
        ),
        ("m23-crates_update", json!({ "id": ids[0], "status": 7 })),
        ("m23-crates_get", json!({ "id": "999999" })),
        ("nope", json!({})),
        ("whoami", json!({})),
    ];
    for (name, args) in calls {
        let response = app
            .post("/api/admin/mcp")
            .token(&raw)
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }))
            .header("accept", "application/json, text/event-stream")
            .await;
        response.assert_ok();
        let mcp = response.json()["result"].clone();
        let local = app.scope(async || acting.tools().call(name, args.clone()).await).await;
        let (value, text, is_error) = match local {
            Ok(output) => {
                assert!(output.content.is_empty(), "{name}");
                let text = output.text.clone().unwrap_or_else(|| output.value.to_string());
                (output.value, text, output.is_error)
            }
            Err(error) => {
                let envelope = error.envelope(Some("trace"));
                (envelope.clone(), envelope.to_string(), true)
            }
        };
        assert_eq!(mcp["isError"], json!(is_error), "{name}: {mcp}");
        let strip = |mut value: Value| {
            if let Some(error) = value.get_mut("error").and_then(Value::as_object_mut) {
                error.remove("trace_id");
            }
            if let Some(token) = value.get_mut("token").and_then(Value::as_object_mut) {
                token.remove("id");
            }
            value
        };
        assert_eq!(strip(mcp["structuredContent"].clone()), strip(value.clone()), "{name}");
        let mcp_text = mcp["content"][0]["text"].as_str().unwrap_or_default();
        if mcp_text.starts_with('{') {
            let parsed: Value = serde_json::from_str(mcp_text).expect("JSON text");
            let local: Value = serde_json::from_str(&text).expect("JSON text");
            assert_eq!(strip(parsed), strip(local), "{name}");
        } else {
            assert_eq!(mcp_text, text, "{name}");
        }
    }
}

// --- Re-resolution --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn every_call_resolves_the_actor_again(app: Application) {
    let crew = mint(&app, Token::agent("m23-revoked").role("crew")).await;
    let tools = crew.acting.tools();
    app.scope(async || tools.list().await).await.expect("listed while live");
    let not_object = app.scope(async || tools.call("whoami", json!([])).await).await;
    assert!(
        matches!(&not_object, Err(error) if error.status().as_u16() == 422),
        "{not_object:?}"
    );
    let token_id = crew.record.id.clone();
    app.scope(async move || backroom::panel().await?.revoke(&token_id).await)
        .await
        .expect("revoked");
    let called = app.scope(async || tools.call("whoami", json!({})).await).await;
    assert!(
        matches!(&called, Err(error) if error.status().as_u16() == 401),
        "{called:?}"
    );
}

// --- Slugs -------------------------------------------------------------------------------------

/// A resource with only a slug.
struct Cased(&'static str, ModelStore<common::Article>);

impl Resource for Cased {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        "Cased"
    }
    fn plural_label(&self) -> &'static str {
        "Cased"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.1
    }
}

#[test]
#[should_panic(expected = "differ only in case")]
fn slugs_that_differ_only_in_case_are_refused() {
    let store = || ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]);
    let _panel = BackroomPanel::new("main")
        .resource(Cased("m23-boxes", store()))
        .resource(Cased("m23-Boxes", store()));
}

/// Discovered resources are checked too: an explicit `m23-Crates` beside the discovered
/// `m23-crates` fails the boot.
#[laravel::test]
async fn a_discovered_slug_that_differs_only_in_case_fails_the_boot() {
    let store = ModelStore::read_only(vec![FieldDef::new("id", FieldType::Integer)]);
    let panel = BackroomPanel::new("m23")
        .admin_roles(["admin"])
        .discover(module_path!())
        .resource(Cased("m23-Crates", store));
    let error = crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(error.contains("differ only in case"), "{error}");
}

// --- Uploads in a transaction ----------------------------------------------------------------------

fn uploader() -> backroom::Actor {
    backroom::Actor::human("user:1").roles(["admin"])
}

fn upload_args() -> Value {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(crate::m17_files_fixtures::png(64));
    json!({ "resource": "products", "field": "image", "file": { "name": "a.png", "mimeType": "image/png", "data": data } })
}

#[laravel::test(app = crate::m17_files_fixtures::app)]
async fn an_in_process_upload_refuses_inside_a_transaction(app: Application) {
    use crate::m17_files_fixtures as fx;
    let _disk = fx::fake_local(&app).await;
    let inside = app
        .scope(async move || {
            let acting = backroom::panel().await?.acting_as(uploader());
            let slot: std::sync::Arc<Mutex<Option<backroom::Result<ToolOutput>>>> = std::sync::Arc::default();
            let kept = std::sync::Arc::clone(&slot);
            let rolled_back = laravel::db::transaction(async move |_| {
                let outcome = Box::pin(acting.tools().call("uploads_create", upload_args())).await;
                *kept.lock().unwrap() = Some(outcome);
                Err::<(), _>(laravel::Error::msg("roll the outer transaction back"))
            })
            .await;
            assert!(rolled_back.is_err());
            let inside = slot.lock().unwrap().take().expect("ran inside");
            Ok::<_, BackroomError>(inside)
        })
        .await
        .expect("scoped");
    assert!(matches!(inside, Err(BackroomError::Conflict(_))), "{inside:?}");
    assert!(fx::ledger(&app).await.is_empty(), "nothing stored");

    // Outside one, the same call uploads.
    let outside = app
        .scope(async move || {
            let acting = backroom::panel().await?.acting_as(uploader());
            Box::pin(acting.tools().call("uploads_create", upload_args())).await
        })
        .await
        .expect("uploaded");
    assert!(!outside.is_error, "{outside:?}");
    assert_eq!(fx::ledger(&app).await.len(), 1);
}
