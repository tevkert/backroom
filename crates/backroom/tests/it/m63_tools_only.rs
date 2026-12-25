//! `.only(..)`: an exact allowlist of tools, checked against the panel alone, applied before the
//! tool's own work, and combined with
//! `.resources(..)` and `.read_only()` as an intersection.

use std::sync::Mutex;

use backroom::prelude::*;
use backroom::tools::{ToolOutput, Toolset};
use backroom::{AccessMode, Acting, ActingTools, Minted, Token};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common;

/// Crates, on the runs tests' parcels table: a queued action, an approval-gated one, and one that keeps
/// its context.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M63Crate {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M63Crate {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-crates");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63Crate::id);
        f.field(M63Crate::name).searchable(true);
        f.field(M63Crate::status);
        f.field(M63Crate::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![census, review, nest]
    }
}

/// Tags, on the same table: reads only, nothing queued.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M63Tag {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M63Tag {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-tags");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63Tag::id);
        f.field(M63Tag::name).searchable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ)
    }
}

/// Products, on the file tests' table: an image an admin's agent may write.
#[model(table = "m17_products")]
#[derive(Admin)]
pub struct M63Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub sheet: String,
}

#[backroom::resource]
impl ModelResource for M63Product {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-products");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63Product::id);
        f.field(M63Product::name);
        f.field(M63Product::image).image().directory("products");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::LIST | Ops::GET)
    }
}

/// Jobs, on the action input tests' table: no file field, one action that takes a file.
#[model(table = "m28b_jobs")]
#[derive(Admin)]
pub struct M63Job {
    pub id: i64,
    pub title: String,
    pub mode: Option<String>,
}

#[backroom::resource]
impl ModelResource for M63Job {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-jobs");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![ingest]
    }
}

/// A CSV file.
pub fn csv() -> ActionUpload {
    ActionUpload::new([Accept::text(["csv"])]).max_size(MiB)
}

/// Takes a CSV file.
#[backroom::action(mutating, roles("admin"), standalone(M63Job), uploads(file = csv()))]
async fn ingest(#[input] file: Upload) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(file.name().to_owned()))
}

/// Reads, queued.
#[backroom::action(read_only, roles("admin", "crew"), queued)]
async fn census(rows: Targets<M63Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Counted {}.", rows.len())))
}

/// Reads, once an admin approves.
#[backroom::action(read_only, roles("admin", "crew"), approval(by("admin")))]
async fn review(rows: Targets<M63Crate>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Reviewed {}.", rows.len())))
}

/// The context `nest` last ran under.
static NESTED: Mutex<Option<AdminContext>> = Mutex::new(None);

/// Reads, and keeps its context, as an action body that builds a toolset might.
#[backroom::action(read_only, roles("admin", "crew"))]
async fn nest(ctx: &AdminContext, rows: Targets<M63Crate>) -> backroom::Result<ActionResponse> {
    *NESTED.lock().unwrap() = Some(ctx.clone());
    Ok(ActionResponse::message(format!("Nested {}.", rows.len())))
}

/// A page action.
#[backroom::action(standalone, read_only, roles("admin", "crew"))]
async fn restart() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Restarted."))
}

/// The page action's tool.
const RESTART: &str = "page_m63ops_action_restart";

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .page(
                Page::new("m63ops", "Ops")
                    .roles(["admin", "crew"])
                    .standalone_action(restart),
            )
            .uploads(|u| u),
    )
    .create()
}

async fn mint(app: &Application, token: Token) -> Minted {
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("token minted")
}

/// An agent token with `role`.
async fn agent(app: &Application, id: &str, role: &str) -> Acting {
    mint(app, Token::agent(id).role(role)).await.acting
}

/// A delegated agent of a new user with `role`, in `mode`.
async fn delegated(app: &Application, email: &str, role: &str, mode: AccessMode) -> Acting {
    let user = common::user(app, email, role).await;
    let label = email.split('@').next().unwrap_or_default();
    mint(app, Token::delegated(user.id, label).roles([role]).mode(mode))
        .await
        .acting
}

/// Two crates; their ids.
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

async fn listed(app: &Application, tools: &ActingTools<'_>) -> backroom::Result<Vec<String>> {
    app.scope(async || tools.list().await)
        .await
        .map(|specs| specs.into_iter().map(|spec| spec.name).collect())
}

async fn names(app: &Application, tools: &ActingTools<'_>) -> Vec<String> {
    listed(app, tools).await.expect("listed")
}

async fn call(app: &Application, tools: &ActingTools<'_>, name: &str, args: Value) -> backroom::Result<ToolOutput> {
    app.scope(async || tools.call(name, args.clone()).await).await
}

fn code(result: &backroom::Result<ToolOutput>) -> u16 {
    match result {
        Ok(output) if output.is_error => 0,
        Ok(_) => 200,
        Err(error) => error.status().as_u16(),
    }
}

/// The fields a `422` names.
fn fields<T: std::fmt::Debug>(result: &backroom::Result<T>) -> Vec<String> {
    match result {
        Err(BackroomError::Validation { fields, .. }) => fields.keys().cloned().collect(),
        other => panic!("not a 422: {other:?}"),
    }
}

/// Asserts that calling `name` answers exactly as a tool that doesn't exist.
async fn assert_nonexistent(app: &Application, tools: &ActingTools<'_>, name: &str, args: Value) {
    let called = call(app, tools, name, args.clone()).await;
    let nonexistent = call(app, tools, "m63-nowhere_drop", json!({})).await;
    assert_eq!(code(&called), 404, "{name} {args}: {called:?}");
    assert_eq!(format!("{called:?}"), format!("{nonexistent:?}"), "{name} {args}");
}

fn png_upload(resource: &str) -> Value {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(png());
    json!({ "resource": resource, "field": "image", "file": { "name": "a.png", "mimeType": "image/png", "data": data } })
}

fn csv_upload() -> Value {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(b"a,b\n1,2\n");
    json!({ "resource": "m63-jobs", "field": "@ingest.file", "file": { "name": "a.csv", "mimeType": "text/csv", "data": data } })
}

/// A PNG, by signature.
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.resize(64, 0);
    bytes
}

// --- listing ---------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn only_lists_exactly_the_named_tools(app: Application) {
    let crew = agent(&app, "m63-lister", "crew").await;
    let open = names(&app, &crew.tools()).await;
    for name in ["m63-crates_list", "whoami", "approvals_get", "approvals_list"] {
        assert!(open.contains(&name.to_owned()), "{name} in {open:?}");
    }
    assert_eq!(
        names(&app, &crew.tools().only(["whoami", "m63-crates_list"])).await,
        ["m63-crates_list", "whoami"]
    );
    // Nothing is added: no `whoami`, no approval tools.
    assert_eq!(
        names(&app, &crew.tools().only(["m63-crates_list"])).await,
        ["m63-crates_list"]
    );
}

// --- the order of a call -----------------------------------------------------------------------------

/// A tool left out by the selection answers as a nonexistent one, before its arguments are read.
#[laravel::test(app = app)]
async fn the_selection_answers_before_any_argument(app: Application) {
    let crew = agent(&app, "m63-selector", "crew").await;
    let lists = crew.tools().resources(["m63-crates"]).only(["m63-crates_list"]);
    for args in [json!({ "id": true }), json!({})] {
        assert_nonexistent(&app, &lists, "approvals_get", args).await;
    }
    let approvals = crew.tools().resources(["m63-crates"]).only(["approvals_get"]);
    for args in [json!({ "id": true }), json!({})] {
        let called = call(&app, &approvals, "approvals_get", args).await;
        assert_eq!(fields(&called), ["id"]);
    }
}

/// The run tools' listing rule answers before their arguments: no queued action among the chosen
/// resources, or a read-only actor, is `404` whatever the arguments.
#[laravel::test(app = app)]
async fn a_run_tools_listing_rule_answers_before_its_arguments(app: Application) {
    let crew = agent(&app, "m63-canceller", "crew").await;
    let reader = mint(&app, Token::agent("m63-reader").role("crew").read_only())
        .await
        .acting;
    let run = json!({ "id": "01J00000000000000000000000" });
    for tools in [
        crew.tools().resources(["m63-tags"]).only(["runs_cancel"]),
        crew.tools().resources(["m63-tags"]),
        reader.tools().resources(["m63-crates"]).only(["runs_cancel"]),
        reader.tools().resources(["m63-crates"]),
    ] {
        assert!(!names(&app, &tools).await.contains(&"runs_cancel".to_owned()));
        for args in [json!({}), run.clone()] {
            assert_nonexistent(&app, &tools, "runs_cancel", args).await;
        }
    }
    for tools in [
        crew.tools().resources(["m63-crates"]).only(["runs_cancel"]),
        crew.tools().resources(["m63-crates"]),
    ] {
        assert!(names(&app, &tools).await.contains(&"runs_cancel".to_owned()));
        assert_eq!(fields(&call(&app, &tools, "runs_cancel", json!({})).await), ["id"]);
    }
}

/// A `Standard` agent's `uploads_create` under a narrowing: an upload to a resource it chose runs,
/// whether to a file field or an action's input, and one to any other is `404`.
#[laravel::test(app = app)]
async fn an_upload_reaches_only_the_chosen_resources(app: Application) {
    let _disk = app
        .scope(async || laravel::storage::fake("local"))
        .await
        .expect("the local disk is faked");
    let agent = delegated(&app, "m63-careful@example.com", "admin", AccessMode::Standard).await;
    let uploaded = |output: backroom::Result<ToolOutput>| {
        let output = output.expect("uploaded");
        assert!(
            output.value["upload"]
                .as_str()
                .is_some_and(|token| token.starts_with("upl_")),
            "{output:?}"
        );
    };
    let products = agent.tools().resources(["m63-products"]).only(["uploads_create"]);
    assert_eq!(names(&app, &products).await, ["uploads_create"]);
    uploaded(call(&app, &products, "uploads_create", png_upload("m63-products")).await);
    // A resource the narrowing leaves out, named: `404`, as without a selection.
    for tools in [products.clone(), agent.tools().resources(["m63-products"])] {
        assert_nonexistent(&app, &tools, "uploads_create", csv_upload()).await;
    }
    // Nothing takes a file among the chosen resources: `404`.
    let tags = agent.tools().resources(["m63-tags"]).only(["uploads_create"]);
    for args in [json!({}), png_upload("m63-tags")] {
        assert_nonexistent(&app, &tags, "uploads_create", args).await;
    }
    let jobs = agent.tools().resources(["m63-jobs"]).only(["uploads_create"]);
    assert_eq!(names(&app, &jobs).await, ["uploads_create"]);
    uploaded(call(&app, &jobs, "uploads_create", csv_upload()).await);
}

/// A read-only agent's write tool is unknown, selected or not.
#[laravel::test(app = app)]
async fn a_read_only_agents_selected_write_is_unknown(app: Application) {
    let read_only = delegated(&app, "m63-reader@example.com", "admin", AccessMode::ReadOnly).await;
    for selected in ["m63-crates_list", "m63-crates_create"] {
        let tools = read_only.tools().only([selected]);
        for args in [
            json!({ "values": { "name": "New" } }),
            json!({ "values": { "name": "New" }, "dry_run": true }),
        ] {
            assert_nonexistent(&app, &tools, "m63-crates_create", args).await;
        }
    }
}

// --- validation --------------------------------------------------------------------------------------

/// A name that is no tool of the panel is `422` on every call; a tool the actor isn't offered is
/// simply not offered.
#[laravel::test(app = app)]
async fn a_selection_is_checked_against_the_panel_not_the_actor(app: Application) {
    let crew = agent(&app, "m63-checker", "crew").await;
    let unknown = crew.tools().only(["m63-crates_list", "m63-nowhere_list"]);
    assert_eq!(fields(&listed(&app, &unknown).await), ["tools"]);
    for name in ["m63-crates_list", "whoami", "m63-nowhere_list"] {
        assert_eq!(
            fields(&call(&app, &unknown, name, json!({})).await),
            ["tools"],
            "{name}"
        );
    }
    let admin = app
        .scope(async || {
            backroom::panel()
                .await?
                .mint(common::admin_agent("m63-admin").await)
                .await
        })
        .await
        .expect("minted")
        .acting;
    assert!(
        names(&app, &admin.tools())
            .await
            .contains(&"m63-products_delete".to_owned())
    );
    // The crew may only list and read products, and may not read the audit log.
    for name in ["m63-products_delete", "audit_list"] {
        let tools = crew.tools().only([name]);
        assert!(names(&app, &tools).await.is_empty(), "{name}");
        assert_eq!(
            code(&call(&app, &tools, name, json!({ "id": "1" })).await),
            404,
            "{name}"
        );
    }
}

/// A selection that leaves nothing is `422`; one the actor or a ceiling leaves nothing of isn't.
#[laravel::test(app = app)]
async fn a_selection_that_leaves_nothing_is_refused(app: Application) {
    let crew = agent(&app, "m63-empty", "crew").await;
    for tools in [
        crew.tools().only(Vec::<String>::new()),
        crew.tools().only(["m63-crates_list"]).only(["m63-tags_list"]),
        crew.tools().resources(["m63-tags"]).only(["m63-crates_list"]),
        crew.tools().resources(["m63-crates"]).only(["widgets"]),
        crew.tools().resources(["m63-crates"]).only([RESTART]),
    ] {
        assert_eq!(fields(&listed(&app, &tools).await), ["tools"]);
        assert_eq!(fields(&call(&app, &tools, "whoami", json!({})).await), ["tools"]);
    }
    let ceiling = crew.tools().read_only().only(["m63-crates_create"]);
    assert!(names(&app, &ceiling).await.is_empty());
    assert_nonexistent(
        &app,
        &ceiling,
        "m63-crates_create",
        json!({ "values": { "name": "New" } }),
    )
    .await;
}

// --- combinations --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_filters_offer_their_intersection(app: Application) {
    let ids = seed(&app).await;
    let crew = agent(&app, "m63-combined", "crew").await;
    let tools = crew.tools().resources(["m63-crates"]).read_only().only([
        "m63-crates_list",
        "m63-crates_get",
        "search",
        "m63-crates_create",
        "m63-tags_list",
    ]);
    let mut offered = names(&app, &tools).await;
    offered.sort();
    assert_eq!(offered, ["m63-crates_get", "m63-crates_list", "search"]);
    let found = call(&app, &tools, "search", json!({ "q": "Shared crate" }))
        .await
        .expect("search");
    let resources: Vec<&str> = found.value["data"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["resource"].as_str())
        .collect();
    assert!(
        !resources.is_empty() && resources.iter().all(|slug| *slug == "m63-crates"),
        "{found:?}"
    );
    call(&app, &tools, "m63-crates_get", json!({ "id": ids[0] }))
        .await
        .expect("get");
    assert_nonexistent(
        &app,
        &tools,
        "m63-crates_create",
        json!({ "values": { "name": "New" } }),
    )
    .await;
    assert_nonexistent(&app, &tools, "m63-tags_list", json!({})).await;

    // A page action, selected, lists and runs.
    let page = crew.tools().only([RESTART]);
    assert_eq!(names(&app, &page).await, [RESTART]);
    call(&app, &page, RESTART, json!({})).await.expect("restarted");
}

/// A toolset made from a read-only call's context keeps its ceiling: a writing tool selected
/// there is not offered.
#[laravel::test(app = app)]
async fn a_selection_under_an_inherited_ceiling_keeps_it(app: Application) {
    let ids = seed(&app).await;
    let crew = agent(&app, "m63-nest", "crew").await;
    let id = ids[0].clone();
    let answers = app
        .scope(async || {
            crew.tools()
                .read_only()
                .call("m63-crates_action_nest", json!({ "target_ids": [id] }))
                .await?;
            let ctx = NESTED.lock().unwrap().take().expect("nest ran");
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .map_err(BackroomError::from)?;
            let tools = Toolset::new(&rt, &ctx).only(["m63-crates_delete"]);
            let listed = tools.list().await?;
            let Value::Object(args) = json!({ "id": id }) else {
                unreachable!()
            };
            Ok::<_, BackroomError>((listed, tools.call("m63-crates_delete", args).await))
        })
        .await
        .expect("nested");
    assert!(answers.0.is_empty(), "{:?}", answers.0);
    assert_eq!(code(&answers.1), 404, "{:?}", answers.1);
}

#[laravel::test(app = app)]
async fn a_second_selection_narrows_the_first(app: Application) {
    let crew = agent(&app, "m63-twice", "crew").await;
    let tools = crew
        .tools()
        .only(["m63-crates_list", "m63-tags_list"])
        .only(["m63-tags_list"]);
    assert_eq!(names(&app, &tools).await, ["m63-tags_list"]);
    assert_nonexistent(&app, &tools, "m63-crates_list", json!({})).await;
    call(&app, &tools, "m63-tags_list", json!({})).await.expect("listed");
}

/// `ActingTools::only` answers as `Toolset::only`, and a revoked token is `401` before the
/// selection's `422`.
#[laravel::test(app = app)]
async fn acting_tools_select_as_a_toolset_does(app: Application) {
    seed(&app).await;
    let crew = mint(&app, Token::agent("m63-parity").role("crew")).await;
    let selection = ["m63-crates_list", "search", "m63-crates_action_review"];
    let acting = names(&app, &crew.acting.tools().only(selection)).await;
    let (toolset, answers) = app
        .scope(async || {
            let ctx = crew.acting.context().await?;
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .map_err(BackroomError::from)?;
            let tools = Toolset::new(&rt, &ctx).only(selection);
            let listed: Vec<String> = tools.list().await?.into_iter().map(|spec| spec.name).collect();
            let mut answers = Vec::new();
            for name in ["m63-crates_list", "whoami", "m63-tags_list"] {
                answers.push(code(&tools.call(name, serde_json::Map::new()).await));
            }
            Ok::<_, BackroomError>((listed, answers))
        })
        .await
        .expect("toolset");
    assert_eq!(acting, toolset);
    let tools = crew.acting.tools().only(selection);
    let mut acting_answers = Vec::new();
    for name in ["m63-crates_list", "whoami", "m63-tags_list"] {
        acting_answers.push(code(&call(&app, &tools, name, json!({})).await));
    }
    assert_eq!(acting_answers, answers);
    assert_eq!(answers, [200, 404, 404]);

    let token_id = crew.record.id.clone();
    app.scope(async move || backroom::panel().await?.revoke(&token_id).await)
        .await
        .expect("revoked");
    let unknown = crew.acting.tools().only(["m63-nowhere_list"]);
    for answer in [
        listed(&app, &unknown).await.map(|_| ()),
        call(&app, &unknown, "whoami", json!({})).await.map(|_| ()),
    ] {
        assert!(
            matches!(&answer, Err(error) if error.status().as_u16() == 401),
            "{answer:?}"
        );
    }
}

// --- companion tools -----------------------------------------------------------------------------------

/// A queued action's text points to `runs_get` only when it is selected; the value is the same.
#[laravel::test(app = app)]
async fn a_queued_reply_names_runs_get_only_when_selected(app: Application) {
    let ids = seed(&app).await;
    let crew = agent(&app, "m63-queuer", "crew").await;
    let queued = "m63-crates_action_census";
    let alone = crew.tools().only([queued]);
    let output = call(&app, &alone, queued, json!({ "target_ids": [ids[0]] }))
        .await
        .expect("queued");
    let text = output.text.clone().expect("text");
    assert!(!text.contains("runs_get"), "{text}");
    assert!(text.contains("Run") || text.contains("Queued"), "{text}");
    let with_runs = crew.tools().only([queued, "runs_get"]);
    let followed = call(&app, &with_runs, queued, json!({ "target_ids": [ids[1]] }))
        .await
        .expect("queued");
    let text = followed.text.clone().expect("text");
    assert!(text.contains("runs_get"), "{text}");
    let keys = |value: &Value| {
        value
            .as_object()
            .map(|object| object.keys().cloned().collect::<Vec<_>>())
    };
    assert_eq!(keys(&output.value), keys(&followed.value));
}

/// A tool the selection leaves out is `404` whatever its arguments are, even ones that aren't an
/// object; a selected tool still refuses those with `422`.
#[laravel::test(app = app)]
async fn an_unselected_tool_is_404_whatever_its_arguments(app: Application) {
    seed(&app).await;
    let crew = mint(&app, Token::agent("m63-args").role("crew")).await;
    let tools = crew.acting.tools().only(["whoami"]);
    for args in [Value::Null, json!([]), json!({})] {
        assert_eq!(
            code(&call(&app, &tools, "approvals_get", args.clone()).await),
            404,
            "approvals_get {args}"
        );
    }
    for args in [Value::Null, json!([])] {
        assert_eq!(
            code(&call(&app, &tools, "whoami", args.clone()).await),
            422,
            "whoami {args}"
        );
    }
    assert_eq!(code(&call(&app, &tools, "whoami", json!({})).await), 200);
}
