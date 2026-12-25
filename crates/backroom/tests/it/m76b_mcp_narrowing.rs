//! Narrowing one MCP connection with its request headers: `X-Backroom-Resources` keeps the tools of
//! the resources it names, `X-Backroom-Read-Only` those that neither write nor defer, on the listing
//! and on a call. A resource the caller can't see answers as one the panel doesn't have.

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

const RESOURCES: &str = "X-Backroom-Resources";
const READ_ONLY: &str = "X-Backroom-Read-Only";

/// Boxes the crew works with; nothing queued.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Carton {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
}

#[backroom::resource]
impl ModelResource for Carton {
    fn options(o: &mut Options<Self>) {
        o.slug("nar-cartons");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Carton::id);
        f.field(Carton::name).searchable(true);
        f.field(Carton::status);
        f.field(Carton::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![ask]
    }
}

/// Reads, once an admin approves.
#[backroom::action(read_only, roles("admin", "crew"), approval(by("admin")))]
async fn ask(rows: Targets<Carton>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Asked about {}.", rows.len())))
}

/// Pallets, which the crew reads and counts.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Pallet {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Pallet {
    fn options(o: &mut Options<Self>) {
        o.slug("nar-pallets");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["crew"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![stack]
    }
}

/// Nothing to say: the pallets are counted where they stand.
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct AsTheyStand {}

/// Counts pallets, queued.
#[backroom::action(read_only, roles("admin", "crew"), queued)]
async fn stack(rows: Targets<Pallet>, _input: AsTheyStand) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Stacked {}.", rows.len())))
}

/// Hidden from the crew, with a queued action: the run tools must not tell them it is there.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Ledger {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Ledger {
    fn options(o: &mut Options<Self>) {
        o.slug("nar-ledgers");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }

    fn actions() -> Actions<Self> {
        actions![balance]
    }
}

/// Balances the books, queued.
#[backroom::action(read_only, roles("admin"), queued)]
async fn balance(rows: Targets<Ledger>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Balanced {}.", rows.len())))
}

/// A page action.
#[backroom::action(standalone, read_only, roles("admin", "crew"))]
async fn sweep_floor() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Swept."))
}

/// A page action for admins.
#[backroom::action(standalone, read_only, roles("admin"))]
async fn lock_doors() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Locked."))
}

const SWEEP: &str = "page_nar-floor_action_sweep_floor";

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(module_path!())
            .page(Page::new("nar-floor", "Floor").standalone_action(sweep_floor))
            .page(Page::new("nar-doors", "Doors").standalone_action(lock_doors)),
    )
    .create()
}

async fn crew(app: &Application) -> String {
    common::token(app, "agent:nar-crew", ActorKind::Agent, &["crew"]).await
}

/// Posts to the MCP endpoint through the whole application, each header on a line of its own: the
/// test client keeps only the last of a repeated one.
async fn rpc(app: &Application, raw: &str, headers: &[(&str, &str)], method: &str, params: Value) -> (u16, String) {
    use laravel::axum;
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/admin/mcp")
        .header("host", "localhost")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("authorization", format!("Bearer {raw}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let mut request = request.body(axum::body::Body::from(body)).expect("a request");
    let peer = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    let response = app.clone().into_router().oneshot(request).await.expect("a response");
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body");
    (status, String::from_utf8(bytes.to_vec()).expect("text"))
}

/// The `tools/list` reply, as sent.
async fn listing(app: &Application, raw: &str, headers: &[(&str, &str)]) -> String {
    let (status, text) = rpc(app, raw, headers, "tools/list", json!({})).await;
    assert_eq!(status, 200, "{text}");
    text
}

async fn names(app: &Application, raw: &str, headers: &[(&str, &str)]) -> Vec<String> {
    let listing: Value = serde_json::from_str(&listing(app, raw, headers).await).expect("JSON");
    listing["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name").to_owned())
        .collect()
}

/// The result of a call, without what differs between two requests.
async fn call(app: &Application, raw: &str, headers: &[(&str, &str)], name: &str, args: Value) -> Value {
    let params = json!({ "name": name, "arguments": args });
    let (status, text) = rpc(app, raw, headers, "tools/call", params).await;
    assert_eq!(status, 200, "{text}");
    let result = &serde_json::from_str::<Value>(&text).expect("JSON")["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let mut said: Value = result
        .get("structuredContent")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| serde_json::from_str(text).unwrap_or_else(|_| json!(text)));
    if let Some(error) = said.get_mut("error").and_then(Value::as_object_mut) {
        error.remove("trace_id");
    }
    said
}

/// Whether `name` is unknown to a connection with `headers`: refused as a name no panel has.
async fn assert_unknown(app: &Application, raw: &str, headers: &[(&str, &str)], name: &str, args: Value) {
    let said = call(app, raw, headers, name, args).await;
    assert_eq!(said["error"]["code"], "not_found", "{headers:?} {name}: {said}");
    assert_eq!(
        said,
        call(app, raw, headers, "nar-nowhere_list", json!({})).await,
        "{name}"
    );
}

#[laravel::test(app = app)]
async fn the_resources_header_narrows_the_listing_and_calls(app: Application) {
    let raw = crew(&app).await;
    let open = names(&app, &raw, &[]).await;
    for name in ["nar-cartons_list", "nar-pallets_list", "pages_list", SWEEP] {
        assert!(open.contains(&name.to_owned()), "{name} in {open:?}");
    }

    let cartons = [(RESOURCES, "nar-cartons")];
    let narrowed = names(&app, &raw, &cartons).await;
    for name in &narrowed {
        assert!(open.contains(name), "{name} was added");
        assert!(!name.starts_with("nar-pallets") && !name.starts_with("page"), "{name}");
    }
    for name in ["nar-cartons_list", "nar-cartons_update", "whoami"] {
        assert!(narrowed.contains(&name.to_owned()), "{name} in {narrowed:?}");
    }
    let found = call(&app, &raw, &cartons, "nar-cartons_list", json!({})).await;
    assert!(found["data"].is_array(), "{found}");
    for name in ["nar-pallets_list", "pages_list", SWEEP] {
        assert_unknown(&app, &raw, &cartons, name, json!({})).await;
    }
    // The next request says nothing, and has every tool again.
    let found = call(&app, &raw, &[], "nar-pallets_list", json!({})).await;
    assert!(found["data"].is_array(), "{found}");

    // Several slugs: on one line with spaces and a repeat, or on two lines.
    let both = listing(&app, &raw, &[(RESOURCES, "nar-cartons,nar-pallets")]).await;
    for headers in [
        vec![(RESOURCES, " nar-pallets , nar-cartons,nar-pallets")],
        vec![(RESOURCES, "nar-pallets"), (RESOURCES, "nar-cartons")],
    ] {
        assert_eq!(listing(&app, &raw, &headers).await, both, "{headers:?}");
    }

    // A page's own actions, without the tools that read pages.
    let floor = names(&app, &raw, &[(RESOURCES, "page.nar-floor")]).await;
    assert!(floor.contains(&SWEEP.to_owned()), "{floor:?}");
    assert!(!floor.iter().any(|name| name.starts_with("pages_")), "{floor:?}");
    let swept = call(&app, &raw, &[(RESOURCES, "page.nar-floor")], SWEEP, json!({})).await;
    assert_eq!(swept["message"], "Swept.", "{swept}");
}

/// Neither the listing nor a call tells a hidden resource from one that isn't there, though the
/// hidden one has a queued action, which would bring the run tools with it.
#[laravel::test(app = app)]
async fn a_hidden_resource_is_one_that_doesnt_exist(app: Application) {
    let raw = crew(&app).await;
    let unknown = [(RESOURCES, "nar-nowhere")];
    let nothing = listing(&app, &raw, &unknown).await;
    assert_eq!(names(&app, &raw, &unknown).await, ["whoami"]);
    for hidden in ["nar-ledgers", "page.nar-doors", "nar-ledgers,page.nar-doors"] {
        let hidden = [(RESOURCES, hidden)];
        assert_eq!(listing(&app, &raw, &hidden).await, nothing, "{hidden:?}");
        let who = call(&app, &raw, &hidden, "whoami", json!({})).await;
        assert!(who.get("error").is_none(), "{who}");
        for (name, args) in [
            ("nar-ledgers_list", json!({})),
            ("nar-cartons_list", json!({})),
            ("search", json!({ "q": "a" })),
            ("runs_list", json!({})),
            ("runs_list", json!({ "resource": "nar-ledgers" })),
            ("approvals_list", json!({ "resource": "nar-ledgers" })),
            ("pages_list", json!({})),
        ] {
            assert_unknown(&app, &raw, &hidden, name, args.clone()).await;
            assert_eq!(
                call(&app, &raw, &hidden, name, args.clone()).await,
                call(&app, &raw, &unknown, name, args).await,
                "{name}"
            );
        }
    }

    // Beside a resource it sees, the hidden one leaves no trace.
    let alone = listing(&app, &raw, &[(RESOURCES, "nar-cartons")]).await;
    for mixed in ["nar-cartons,nar-ledgers", "nar-nowhere,nar-cartons"] {
        let mixed = [(RESOURCES, mixed)];
        assert_eq!(listing(&app, &raw, &mixed).await, alone, "{mixed:?}");
        assert_unknown(&app, &raw, &mixed, "nar-ledgers_list", json!({})).await;
        assert_eq!(
            call(
                &app,
                &raw,
                &mixed,
                "approvals_list",
                json!({ "resource": "nar-ledgers" })
            )
            .await,
            call(
                &app,
                &raw,
                &mixed,
                "approvals_list",
                json!({ "resource": "nar-nowhere" })
            )
            .await,
        );
    }

    // Someone who does see it gets its tools, and the run tools for its queued action.
    let admin = common::token(&app, "agent:nar-admin", ActorKind::Agent, &["admin"]).await;
    let seen = names(&app, &admin, &[(RESOURCES, "nar-ledgers")]).await;
    for name in ["nar-ledgers_list", "runs_list"] {
        assert!(seen.contains(&name.to_owned()), "{name} in {seen:?}");
    }
}

#[laravel::test(app = app)]
async fn the_read_only_header_leaves_out_what_writes_or_defers(app: Application) {
    let raw = common::token(&app, "agent:nar-full", ActorKind::Agent, &["admin"]).await;
    let open = names(&app, &raw, &[]).await;
    let writes = ["nar-cartons_create", "nar-cartons_update", "nar-cartons_delete"];
    let defers = ["nar-cartons_action_ask", "nar-ledgers_action_balance"];
    for name in writes.iter().chain(&defers) {
        assert!(open.contains(&(*name).to_owned()), "{name} in {open:?}");
    }
    for on in ["1", "true", "TRUE"] {
        let headers = [(READ_ONLY, on)];
        let reads = names(&app, &raw, &headers).await;
        assert!(reads.contains(&"nar-cartons_list".to_owned()), "{reads:?}");
        assert!(reads.contains(&"pages_list".to_owned()), "{reads:?}");
        for name in writes.iter().chain(&defers) {
            assert!(!reads.contains(&(*name).to_owned()), "{name} in {reads:?}");
            assert_unknown(&app, &raw, &headers, name, json!({ "id": "1", "target_ids": ["1"] })).await;
        }
    }
    let whole = listing(&app, &raw, &[]).await;
    for off in ["0", "false", "False"] {
        assert_eq!(listing(&app, &raw, &[(READ_ONLY, off)]).await, whole, "{off}");
    }
    // It only takes away: a token that may not write stays so.
    let reader = common::token_with(&app, "agent:nar-reader", ActorKind::Agent, &["admin"], true).await;
    let off = names(&app, &reader, &[(READ_ONLY, "0")]).await;
    assert!(!off.contains(&"nar-cartons_update".to_owned()), "{off:?}");
    // With both headers, a tool passes both.
    let both = names(&app, &raw, &[(RESOURCES, "nar-cartons"), (READ_ONLY, "1")]).await;
    assert!(both.contains(&"nar-cartons_get".to_owned()), "{both:?}");
    assert!(
        both.iter()
            .all(|name| !name.starts_with("nar-pallets") && !name.ends_with("_update")),
        "{both:?}"
    );
}

/// A request or a run belongs to its resource: a connection without that resource is told what it is
/// told of one that never was. The tools that end one are writes.
#[laravel::test(app = app)]
async fn requests_and_runs_go_with_their_resource(app: Application) {
    let raw = common::token(&app, "agent:nar-boss", ActorKind::Agent, &["admin"]).await;
    let id = app
        .scope(async || {
            let now = laravel::now().timestamp();
            let row =
                laravel::db::values! { name: "Box", status: "open", owner: "team", created_at: now, updated_at: now };
            laravel::db::table("m15_parcels").insert(row).await?;
            laravel::db::table("m15_parcels")
                .order_by("id")
                .pluck::<i64>("id")
                .await
        })
        .await
        .expect("a row")[0]
        .to_string();
    let start = async |tool: &str, key: &str| {
        let said = call(&app, &raw, &[], tool, json!({ "target_ids": [id], "input": {} })).await;
        said[key]
            .as_str()
            .unwrap_or_else(|| panic!("no {key}: {said}"))
            .to_owned()
    };
    let request = start("nar-cartons_action_ask", "approval_id").await;
    let run = start("nar-ledgers_action_balance", "run_id").await;
    let missing = "01a2aa67-58d5-77dc-97ea-8b602c1758e1";

    // Both connections have the tools, for the queued action of the pallets.
    let (own, other) = ([(RESOURCES, "nar-cartons,nar-ledgers")], [(RESOURCES, "nar-pallets")]);
    for (tool, id) in [("approvals_get", &request), ("runs_get", &run)] {
        assert!(names(&app, &raw, &other).await.contains(&tool.to_owned()), "{tool}");
        let found = call(&app, &raw, &own, tool, json!({ "id": id })).await;
        assert!(found.get("error").is_none_or(Value::is_null), "{tool}: {found}");
    }
    for (tool, id) in [
        ("approvals_get", &request),
        ("approvals_withdraw", &request),
        ("runs_get", &run),
        ("runs_cancel", &run),
    ] {
        let refused = call(&app, &raw, &other, tool, json!({ "id": id })).await;
        assert_eq!(refused["error"]["code"], "not_found", "{tool}: {refused}");
        assert_eq!(
            refused,
            call(&app, &raw, &other, tool, json!({ "id": missing })).await,
            "{tool}"
        );
    }
    let reads = names(&app, &raw, &[(READ_ONLY, "1")]).await;
    for (tool, stays) in [
        ("approvals_get", true),
        ("runs_get", true),
        ("approvals_withdraw", false),
        ("runs_cancel", false),
    ] {
        assert_eq!(reads.contains(&tool.to_owned()), stays, "{tool}");
    }
    assert_unknown(&app, &raw, &[(READ_ONLY, "1")], "runs_cancel", json!({ "id": run })).await;
}

/// An agent that acts for a person, and may write what its owner needn't confirm, writes nothing on
/// a read-only connection.
#[laravel::test(app = app)]
async fn a_standard_agent_reads_on_a_read_only_connection(app: Application) {
    let owner = common::user(&app, "nar-owner@example.com", "admin").await;
    let (_, raw) = common::standard_agent(&app, owner.id, "nar", &["admin"]).await;
    let open = names(&app, &raw, &[]).await;
    assert!(open.contains(&"nar-cartons_update".to_owned()), "{open:?}");
    let headers = [(READ_ONLY, "1"), (RESOURCES, "nar-cartons")];
    let reads = names(&app, &raw, &headers).await;
    assert!(reads.contains(&"nar-cartons_get".to_owned()), "{reads:?}");
    for name in ["nar-cartons_create", "nar-cartons_update", "nar-cartons_delete"] {
        assert!(!reads.contains(&name.to_owned()), "{name} in {reads:?}");
        assert_unknown(&app, &raw, &headers, name, json!({ "id": "1", "data": {} })).await;
    }
}

/// What an application says of its input stays, also where there is nothing to fill in; backroom's own
/// line on an action without one goes.
#[laravel::test(app = app)]
async fn an_applications_words_on_an_empty_input_stay(app: Application) {
    let raw = crew(&app).await;
    let listing: Value = serde_json::from_str(&listing(&app, &raw, &[]).await).expect("JSON");
    let said = |name: &str| {
        let tools = listing["result"]["tools"].as_array().expect("tools");
        let tool = tools.iter().find(|tool| tool["name"] == name).expect("the tool");
        tool["inputSchema"]["properties"]["input"]["description"].clone()
    };
    assert_eq!(
        said("nar-pallets_action_stack"),
        "Nothing to say: the pallets are counted where they stand."
    );
    assert_eq!(said("nar-cartons_action_ask"), Value::Null);
}

/// The search says how far it reaches.
#[laravel::test(app = app)]
async fn a_narrowed_search_doesnt_speak_for_the_panel(app: Application) {
    let raw = crew(&app).await;
    let said = async |headers: &[(&str, &str)]| {
        let listing: Value = serde_json::from_str(&listing(&app, &raw, headers).await).expect("JSON");
        let tools = listing["result"]["tools"].as_array().expect("tools").clone();
        let search = tools.into_iter().find(|tool| tool["name"] == "search").expect("search");
        search["description"].as_str().expect("a description").to_owned()
    };
    assert!(said(&[]).await.contains("every resource you can list"));
    assert!(
        said(&[(RESOURCES, "nar-cartons")])
            .await
            .contains("The panel may hold others.")
    );
}

/// A header that isn't written as it should be is a `400`, whoever sends it, once they are known.
#[laravel::test(app = app)]
async fn a_malformed_header_is_refused(app: Application) {
    let raw = crew(&app).await;
    let many = (0..65).map(|at| format!("slug-{at}")).collect::<Vec<_>>().join(",");
    let long = "s".repeat(65);
    let bad = [
        vec![(RESOURCES, "")],
        vec![(RESOURCES, "  ")],
        vec![(RESOURCES, "nar-cartons,")],
        vec![(RESOURCES, "nar-cartons,,nar-pallets")],
        vec![(RESOURCES, "nar cartons")],
        vec![(RESOURCES, "nar\tcartons")],
        vec![(RESOURCES, many.as_str())],
        vec![(RESOURCES, long.as_str())],
        vec![(RESOURCES, "nar-cartons"), (RESOURCES, "")],
        vec![(READ_ONLY, "")],
        vec![(READ_ONLY, "yes")],
        vec![(READ_ONLY, "1,1")],
        vec![(READ_ONLY, "1"), (READ_ONLY, "0")],
    ];
    for headers in &bad {
        for (method, params) in [
            ("tools/list", json!({})),
            ("tools/call", json!({ "name": "whoami", "arguments": {} })),
        ] {
            let (status, said) = rpc(&app, &raw, headers, method, params).await;
            assert_eq!(status, 400, "{headers:?}: {said}");
            let said: Value = serde_json::from_str(&said).expect("JSON");
            assert_eq!(said["error"]["code"], "bad_request", "{headers:?}: {said}");
            let message = said["error"]["message"].as_str().unwrap_or_default();
            assert!(message.contains(headers[0].0), "{message}");
        }
    }
    // Who asks comes first.
    let (status, _) = rpc(&app, "nobody", &[(RESOURCES, "")], "tools/list", json!({})).await;
    assert_eq!(status, 401);
    // As many as allowed, and a repeat counts once.
    let most = (0..64).map(|at| format!("slug-{at}")).collect::<Vec<_>>().join(",");
    for fine in [most.clone(), format!("{most},slug-0"), "s".repeat(64)] {
        assert_eq!(names(&app, &raw, &[(RESOURCES, fine.as_str())]).await, ["whoami"]);
    }
    let twice = names(&app, &raw, &[(READ_ONLY, "1"), (READ_ONLY, "true")]).await;
    assert!(!twice.contains(&"nar-cartons_update".to_owned()), "{twice:?}");
}
