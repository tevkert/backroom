//! `inspect` as a mode, on behalf of an owner: effective decisions, the synthesized owner and
//! capability snapshots.

use std::sync::Mutex;

use backroom::context::{AccessMode, Actor, ActorKind, Surface};
use backroom::inspect::{ExplainRequest, InspectAs, Inspected, ModeledActor};
use backroom::prelude::*;
use backroom::{PanelRuntime, Token};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::common;
use crate::m46_fixtures::{Offline, runtime};

/// Drafts, which delete for good (the runs tests' parcels).
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M63Draft {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for M63Draft {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-drafts");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63Draft::id);
        f.field(M63Draft::name);
        f.field(M63Draft::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
            .allow(["viewer", "prober"], Ops::READ)
    }

    fn actions() -> Actions<Self> {
        actions![stamp, shred, Countersign, seal]
    }
}

/// No input.
#[derive(Clone, Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct Nothing {}

/// A write a person's request needs an admin's approval for, and an agent's doesn't: a delegated
/// agent's request takes its owner's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Countersign;

impl Action for Countersign {
    type Input = Nothing;

    fn name(&self) -> &'static str {
        "countersign"
    }
    fn label(&self) -> &'static str {
        "Countersign"
    }
    fn description(&self) -> &'static str {
        "Needs an admin's approval when a person asks."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        if ctx.actor.is_human() {
            ApprovalPolicy::Required {
                approver_roles: vec!["admin".to_owned()],
                ttl_seconds: 3600,
            }
        } else {
            ApprovalPolicy::None
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "editor"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Nothing,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move { Ok(ActionResponse::message(format!("Countersigned {}.", ids.len()))) })
    }
}

impl backroom::ModelAction<M63Draft> for Countersign {}

/// Writes.
#[backroom::action(mutating, roles("admin", "editor"))]
async fn stamp(rows: Targets<M63Draft>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Stamped {}.", rows.len())))
}

/// Destroys, for admins only: an editor the policy lets act isn't offered it.
#[backroom::action(destructive, roles("admin"))]
async fn seal(rows: Targets<M63Draft>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Sealed {}.", rows.len())))
}

/// Destroys.
#[backroom::action(destructive, roles("admin", "editor"))]
async fn shred(rows: Targets<M63Draft>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message(format!("Shredded {}.", rows.len())))
}

/// Orders, which move to the trash (the soft-delete tests' table); editors restore and purge only open ones.
#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct M63Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for M63Order {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-orders");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63Order::id);
        f.field(M63Order::number);
        f.field(M63Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["editor"], Ops::READ | Ops::WRITE | Ops::ACTIONS)
            .scope(
                ["editor"],
                Ops::RESTORE | Ops::FORCE_DELETE,
                field(M63Order::status).eq("open"),
            )
            .allow(["viewer"], Ops::READ)
            // Restores and purges without reading: the trash's actions aren't offered to it.
            .allow(["janitor"], Ops::RESTORE | Ops::FORCE_DELETE)
    }
}

/// Bins, whose `access` hook refuses `Get` only in the trash.
#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct M63TrashBlind {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for M63TrashBlind {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-trash-blind");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63TrashBlind::id);
        f.field(M63TrashBlind::number);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::ALL)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(match op {
            Op::Get if ctx.trashed() == backroom::Trashed::Only => Access::Deny,
            _ => decided,
        })
    }
}

/// The same rows, whose `access` hook refuses `Get` only outside the trash.
#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct M63TrashOnly {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for M63TrashOnly {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-trash-only");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63TrashOnly::id);
        f.field(M63TrashOnly::number);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::ALL)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(match op {
            Op::Get if ctx.trashed() != backroom::Trashed::Only => Access::Deny,
            _ => decided,
        })
    }
}

/// The same rows again, readable everywhere live but only open ones in the trash.
#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct M63TrashScoped {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for M63TrashScoped {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-trash-scoped");
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(M63TrashScoped::id);
        f.field(M63TrashScoped::number);
        f.field(M63TrashScoped::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["editor"], Ops::ALL)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(match op {
            Op::Get if ctx.trashed() == backroom::Trashed::Only => {
                Access::Scope(backroom::security::FilterExpr::eq("status", "open"))
            }
            _ => decided,
        })
    }
}

/// Probes, whose `access` hook asks about a draft with the context it is given: an inspection
/// hands a hook a concrete copy of its context.
#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct M63Probe {
    pub id: i64,
    pub name: String,
}

/// What the probe's hook got for a hypothetical delegated prober: `true` where the draft was
/// authorized.
static PROBED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

#[backroom::resource]
impl ModelResource for M63Probe {
    fn options(o: &mut Options<Self>) {
        o.slug("m63-probes");
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["prober"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, _op: Op, decided: Access) -> Result<Access, BackroomError> {
        if ctx.actor.has_role("prober") && ctx.actor.on_behalf_of.as_deref() == Some("inspect:owner") {
            let rt = runtime().await;
            let drafts = rt.resource("m63-drafts").expect("drafts").as_ref();
            let authorized = backroom::security::enforce::authorize(drafts, ctx, Op::Get).await;
            PROBED.lock().unwrap().push(authorized.is_ok());
        }
        Ok(decided)
    }
}

/// A page's own action.
#[backroom::action(standalone, read_only, roles("admin", "editor"))]
async fn ping() -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Pong."))
}

fn panel() -> BackroomPanel {
    common::panel().discover(module_path!()).resource(Offline).page(
        Page::new("m63desk", "Desk")
            .roles(["admin", "editor"])
            .standalone_action(ping),
    )
}

pub fn app() -> Application {
    common::configure_with(panel()).create()
}

/// The panel without a web path: nobody can confirm there.
pub fn headless() -> Application {
    common::configure_with(panel().no_web()).create()
}

/// The panel with a resolver that must never be asked.
fn unresolvable() -> Application {
    common::configure_with(
        panel().actor_resolver(|user_id: Value| async move { panic!("the actor resolver was asked for {user_id}") }),
    )
    .create()
}

/// A delegated token of a new person with `roles` (a role `readonly` makes them read-only), for
/// `roles` in `mode`; returns the token's id and the owner's id.
async fn delegated(app: &Application, label: &str, roles: &str, mode: AccessMode) -> (String, String) {
    let user = common::user(app, &format!("{label}@example.com"), roles).await;
    let token = Token::delegated(user.id, label)
        .roles(roles.split(',').filter(|role| *role != "readonly"))
        .mode(mode);
    let minted = app
        .scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted");
    (minted.record.id, format!("user:{}", user.id))
}

async fn resolved(rt: &PanelRuntime, who: InspectAs) -> backroom::Result<Actor> {
    match backroom::inspect::resolve(rt, who).await? {
        Inspected::Actor(actor) => Ok(actor),
        other => panic!("not an actor: {other:?}"),
    }
}

/// An agent holding `roles` in `mode`, as a modeled actor.
fn modeled(roles: &[&str], mode: AccessMode) -> InspectAs {
    InspectAs::Modeled(
        ModeledActor::new(ActorKind::Agent)
            .roles(roles.iter().copied())
            .mode(mode),
    )
}

/// The plain report, the explanation and the snapshot of one actor on one resource.
struct Seen {
    report: Value,
    explained: Vec<(String, String)>,
}

/// What a live delegated token (`token`) and a modeled agent (`who`) get on `slug`.
async fn seen(app: &Application, slug: &str, token: &str, who: InspectAs) -> (Seen, Seen) {
    let (slug, token) = (slug.to_owned(), token.to_owned());
    app.scope(async move || {
        let rt = runtime().await;
        let live = resolved(&rt, InspectAs::Token(token)).await?;
        let model = resolved(&rt, who).await?;
        let decisions = |report: backroom::inspect::ExplainReport| {
            report
                .decisions
                .iter()
                .map(|decision| (format!("{:?}", decision.subject), format!("{:?}", decision.verdict)))
                .collect::<Vec<_>>()
        };
        let live_seen = Seen {
            report: backroom::inspect::inspect_on(&rt, &slug, live.clone(), Surface::Mcp).await?,
            explained: decisions(
                backroom::inspect::explain(&rt, &slug, &ExplainRequest::new(live).on(Surface::Mcp)).await?,
            ),
        };
        let model_seen = Seen {
            report: backroom::inspect::inspect_hypothetical_on(&rt, &slug, model.clone(), Surface::Mcp).await?,
            explained: decisions(
                backroom::inspect::explain(&rt, &slug, &ExplainRequest::hypothetical(model).on(Surface::Mcp)).await?,
            ),
        };
        Ok::<_, BackroomError>((live_seen, model_seen))
    })
    .await
    .expect("seen")
}

/// A decision with its scope's text left out: a concrete actor's prints as the filter, a
/// hypothetical one's as a description.
fn decided(value: &Value) -> Value {
    if value.get("scope").is_some() {
        json!("scope")
    } else {
        value.clone()
    }
}

/// Each operation's decision.
fn operations(report: &Value) -> Vec<Value> {
    report["operations"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| json!([name, decided(value)]))
        .collect()
}

/// Each action's access, approval and whether its owner confirms it.
fn actions(report: &Value) -> Vec<Value> {
    report["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|action| {
            json!([
                action["name"],
                decided(&action["access"]),
                action["approval"],
                action.get("confirmation").is_some()
            ])
        })
        .collect()
}

/// Which operations an owner confirms.
fn confirmed(report: &Value) -> Vec<String> {
    report["confirmations"]
        .as_object()
        .map(|confirmations| confirmations.keys().cloned().collect())
        .unwrap_or_default()
}

/// The JSON types of `value`, recursively (objects by key, arrays by their first item).
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.iter().map(|(key, value)| (key.clone(), shape(value))).collect()),
        Value::Array(items) => json!([items.first().map(shape)]),
        Value::String(_) => json!("string"),
        Value::Number(_) => json!("number"),
        Value::Bool(_) => json!("bool"),
        Value::Null => json!("null"),
    }
}

/// Each operation's and action's value, as its shape: a string, `{scope}`, or the approval's.
fn shapes(report: &Value) -> Vec<Value> {
    let mut shapes: Vec<Value> = report["operations"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| json!([name, shape(value)]))
        .collect();
    for action in report["actions"].as_array().into_iter().flatten() {
        // An approval is `null` or `{by, ttl_seconds}`: which one depends on whose request it is.
        let approval = &action["approval"];
        let approval = if approval.is_null() || shape(approval) == json!({ "by": ["string"], "ttl_seconds": "number" })
        {
            json!("approval")
        } else {
            shape(approval)
        };
        shapes.push(json!([action["name"], shape(&action["access"]), approval]));
    }
    shapes
}

// --- effective decisions --------------------------------------------------------------------------

/// A modeled `Standard` agent and a live delegated token, for an owner holding its role,
/// decide alike: the plain report's operations and actions, and the explanation.
#[laravel::test(app = app)]
async fn a_modeled_agent_decides_as_a_live_delegated_token(app: Application) {
    let mode = AccessMode::Standard;
    let (token, _) = delegated(&app, "standard-editor", "editor", mode).await;
    for slug in ["m63-drafts", "m63-orders", "offline"] {
        let (live, model) = seen(&app, slug, &token, modeled(&["editor"], mode)).await;
        assert_eq!(operations(&live.report), operations(&model.report), "{slug}");
        assert_eq!(confirmed(&live.report), confirmed(&model.report), "{slug}");
        assert_eq!(actions(&live.report), actions(&model.report), "{slug}");
        assert_eq!(live.explained, model.explained, "{slug}");
    }
    // A snapshot's actor in that mode decides as the modeled agent.
    let (snapshot, reports) = app
        .scope(async || {
            let rt = runtime().await;
            let spec = backroom::inspect::ActorSpec::new(ActorKind::Agent, ["editor"], false)
                .mode(mode)
                .on(Surface::Mcp);
            let actor = resolved(&rt, modeled(&["editor"], mode)).await?;
            let mut reports = Vec::new();
            for slug in ["m63-drafts", "m63-orders", "offline"] {
                reports.push(backroom::inspect::inspect_hypothetical_on(&rt, slug, actor.clone(), Surface::Mcp).await?);
            }
            Ok::<_, BackroomError>((backroom::inspect::snapshot(&rt, &[spec]).await?, reports))
        })
        .await
        .expect("snapshot");
    assert_eq!(snapshot["version"], 3);
    for report in reports {
        let slug = report["resource"].as_str().expect("slug");
        let body = &snapshot["actors"][0]["resources"][slug];
        let mut from_report = operations(&report);
        from_report.sort_by_key(ToString::to_string);
        assert_eq!(operations(body), from_report, "{slug}");
        assert_eq!(confirmed(body), confirmed(&report), "{slug}");
    }
}

/// A `Standard` agent's ordinary writes run at once; its destructive ones wait for its owner, who
/// a live token names and a modeled agent makes up.
#[laravel::test(app = app)]
async fn a_standard_agent_waits_only_to_destroy(app: Application) {
    let (token, owner) = delegated(&app, "waiting-editor", "editor", AccessMode::Standard).await;
    let editor = || modeled(&["editor"], AccessMode::Standard);
    for slug in ["m63-drafts", "m63-orders"] {
        let (live, model) = seen(&app, slug, &token, editor()).await;
        for report in [&live.report, &model.report] {
            assert_eq!(report["operations"]["create"], "allow", "{slug} {report}");
            assert_eq!(report["operations"]["update"], "allow", "{slug} {report}");
            assert_eq!(report["actor"]["access_mode"], "standard", "{report}");
        }
        assert_eq!(live.report["actor"]["on_behalf_of"], owner.as_str());
        assert!(model.report["actor"].get("on_behalf_of").is_none(), "{}", model.report);
    }
    let (live, model) = seen(&app, "m63-drafts", &token, editor()).await;
    for (report, owner) in [(&live.report, owner.as_str()), (&model.report, "inspect:owner")] {
        assert_eq!(report["confirmations"], json!({ "delete": { "owner": owner } }));
        let action = |name: &str| {
            report["actions"]
                .as_array()
                .and_then(|actions| actions.iter().find(|action| action["name"] == name))
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let shredded = action("shred");
        assert_eq!(shredded["confirmation"]["owner"], owner, "{shredded}");
        assert_eq!(shredded["approval"], Value::Null, "{shredded}");
        assert!(action("stamp").get("confirmation").is_none(), "{report}");
        // An approval the owner's own request would need is the agent's too, and then the owner
        // doesn't confirm it.
        let countersigned = action("countersign");
        assert_eq!(countersigned["approval"]["by"], json!(["admin"]), "{countersigned}");
        assert!(countersigned.get("confirmation").is_none(), "{countersigned}");
    }
}

/// A `Standard` agent's hard delete keeps `allow` and waits for the owner, and so does a permanent
/// one; a soft delete doesn't wait; a store off the default connection can't hold the wait; and a
/// policy's denial stays a denial.
#[laravel::test(app = app)]
async fn a_standard_agents_deletes_wait_where_enforcement_waits(app: Application) {
    let (token, owner) = delegated(&app, "standard-deleter", "editor", AccessMode::Standard).await;
    let standard = || modeled(&["editor"], AccessMode::Standard);
    let (drafts, _) = seen(&app, "m63-drafts", &token, standard()).await;
    assert_eq!(drafts.report["operations"]["delete"], "allow", "{}", drafts.report);
    assert_eq!(drafts.report["confirmations"], json!({ "delete": { "owner": owner } }));
    let delete = drafts
        .explained
        .iter()
        .find(|(subject, _)| subject.contains("Delete") && !subject.contains("Force"))
        .expect("delete");
    assert_eq!(delete.1, "Conditional", "{delete:?}");

    let (orders, _) = seen(&app, "m63-orders", &token, standard()).await;
    assert_eq!(orders.report["operations"]["delete"], "allow", "{}", orders.report);
    assert_eq!(
        orders.report["confirmations"],
        json!({ "force_delete": { "owner": owner } }),
        "{}",
        orders.report
    );
    let purge = orders.report["actions"]
        .as_array()
        .and_then(|actions| actions.iter().find(|action| action["name"] == "@force_delete"))
        .expect("@force_delete");
    assert_eq!(purge["approval"], Value::Null, "{purge}");
    assert_eq!(purge["confirmation"]["owner"], owner.as_str(), "{purge}");

    let (offline, _) = seen(&app, "offline", &token, standard()).await;
    assert_eq!(offline.report["operations"]["delete"], "deny", "{}", offline.report);
    assert!(offline.report.get("confirmations").is_none(), "{}", offline.report);

    let (viewer_token, _) = delegated(&app, "standard-viewer", "viewer", AccessMode::Standard).await;
    let (viewer, model) = seen(
        &app,
        "m63-drafts",
        &viewer_token,
        modeled(&["viewer"], AccessMode::Standard),
    )
    .await;
    for report in [&viewer.report, &model.report] {
        assert_eq!(report["operations"]["delete"], "deny", "{report}");
        assert!(report.get("confirmations").is_none(), "{report}");
    }
}

/// On a panel nobody can confirm on, a write that waits for its owner is refused.
#[laravel::test(app = headless)]
async fn without_a_web_path_a_confirmed_write_is_refused(app: Application) {
    let (token, _) = delegated(&app, "headless-editor", "editor", AccessMode::Standard).await;
    let (live, model) = seen(&app, "m63-drafts", &token, modeled(&["editor"], AccessMode::Standard)).await;
    for report in [&live.report, &model.report] {
        assert_eq!(report["operations"]["delete"], "deny", "{report}");
        assert!(report.get("confirmations").is_none(), "{report}");
    }
    for report in [&live.report, &model.report] {
        let action = |name: &str| {
            report["actions"]
                .as_array()
                .and_then(|actions| actions.iter().find(|action| action["name"] == name))
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let shredded = action("shred");
        assert_eq!(shredded["access"], "deny", "{shredded}");
        assert!(shredded.get("confirmation").is_none(), "{shredded}");
        assert_eq!(action("stamp")["access"], "allow", "{report}");
    }
}

/// Every value keeps the shape a `full` actor's report gives it, and the text prints the
/// confirmation without a `null`.
#[laravel::test(app = app)]
async fn the_reports_keep_their_shapes(app: Application) {
    let (token, owner) = delegated(&app, "shaped-editor", "editor", AccessMode::Standard).await;
    let (full_token, _) = delegated(&app, "shaped-full", "editor", AccessMode::Full).await;
    for slug in ["m63-drafts", "m63-orders"] {
        let (full_live, full_model) = seen(&app, slug, &full_token, modeled(&["editor"], AccessMode::Full)).await;
        let (live, model) = seen(&app, slug, &token, modeled(&["editor"], AccessMode::Standard)).await;
        for (report, full) in [(&live.report, &full_live.report), (&model.report, &full_model.report)] {
            assert_eq!(shapes(report), shapes(full), "{slug}");
            let text = backroom::inspect::render(report);
            assert!(!text.contains("scope null") && !text.contains("by null"), "{text}");
        }
    }
    let (live, _) = seen(&app, "m63-drafts", &token, modeled(&["editor"], AccessMode::Standard)).await;
    let text = backroom::inspect::render(&live.report);
    assert!(
        text.starts_with(&format!(
            "m63-drafts as agent [\"editor\"] (standard) for {owner} on mcp"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!("  delete   allow; the owner {owner} confirms\n")),
        "{text}"
    );
    assert!(
        text.contains(&format!("no approval, the owner {owner} confirms")),
        "{text}"
    );
}

#[laravel::test(app = app)]
async fn read_only_and_mode_read_only_print_the_same(app: Application) {
    let flag = app
        .command("backroom:inspect m63-drafts --kind agent --role editor --read-only --json")
        .await;
    let mode = app
        .command("backroom:inspect m63-drafts --kind agent --role editor --mode read_only --json")
        .await;
    let both = app
        .command("backroom:inspect m63-drafts --kind agent --role editor --mode read_only --read-only --json")
        .await;
    flag.assert_exit_code(0);
    assert_eq!(flag.output(), mode.output());
    assert_eq!(flag.output(), both.output());
    let report: Value = serde_json::from_str(flag.output()).expect("json");
    assert_eq!(report["actor"]["access_mode"], "read_only", "{report}");
}

// --- the synthesized owner ----------------------------------------------------------------------

/// A hypothetical agent's owner is made up: nothing resolves a person.
#[laravel::test(app = unresolvable)]
async fn a_hypothetical_owner_resolves_no_one(app: Application) {
    app.scope(async || {
        let rt = runtime().await;
        let actor = resolved(&rt, modeled(&["editor"], AccessMode::Standard)).await?;
        assert_eq!(actor.on_behalf_of.as_deref(), Some("inspect:owner"));
        for slug in ["m63-drafts", "m63-orders"] {
            let report = backroom::inspect::inspect_hypothetical_on(&rt, slug, actor.clone(), Surface::Mcp).await?;
            assert_eq!(report["operations"]["get"], "allow", "{report}");
            backroom::inspect::explain(&rt, slug, &ExplainRequest::hypothetical(actor.clone())).await?;
        }
        let spec = backroom::inspect::ActorSpec::new(ActorKind::Agent, ["editor"], false).mode(AccessMode::Standard);
        backroom::inspect::snapshot(&rt, &[spec]).await?;
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("inspected");
}

/// The made-up owner is an inspection's only: outside one (a concrete context, even one copied
/// from an inspection that already used it) it is no one, and every decision through it fails.
#[laravel::test(app = app)]
async fn a_hypothetical_owner_is_no_one_outside_an_inspection(app: Application) {
    let outcome = app
        .scope(async || {
            let rt = runtime().await;
            let mut actor = Actor::agent("inspect:agent")
                .roles(["editor"])
                .on_behalf_of("inspect:owner");
            actor.access_mode = AccessMode::Standard;
            let report = backroom::inspect::inspect_on(&rt, "m63-drafts", actor.clone(), Surface::Mcp).await?;
            let explained = backroom::inspect::explain(&rt, "m63-drafts", &ExplainRequest::new(actor)).await?;
            Ok::<_, BackroomError>((report, explained))
        })
        .await
        .expect("inspected");
    assert!(
        outcome.0["operations"]
            .as_object()
            .expect("operations")
            .values()
            .all(|value| value == "deny"),
        "{}",
        outcome.0
    );
    let get = outcome
        .1
        .decisions
        .iter()
        .find(|decision| format!("{:?}", decision.subject).contains("Get"))
        .expect("get");
    assert_ne!(format!("{:?}", get.verdict), "Allowed", "{get:?}");
    let deciding = get
        .reason
        .and_then(|index| get.checks.get(index as usize))
        .expect("reason");
    assert_eq!(
        (format!("{:?}", deciding.kind), deciding.detail.as_str()),
        (
            "OwnerCeiling".to_owned(),
            "the hypothetical owner (same roles) can't be resolved: Unauthenticated."
        )
    );

    // An inspection hands an access hook a concrete copy of its context.
    PROBED.lock().unwrap().clear();
    app.scope(async || {
        let rt = runtime().await;
        let actor = resolved(&rt, modeled(&["prober"], AccessMode::Standard)).await?;
        backroom::inspect::inspect_hypothetical_on(&rt, "m63-probes", actor, Surface::Mcp).await
    })
    .await
    .expect("inspected");
    let probed = PROBED.lock().unwrap().clone();
    assert!(
        !probed.is_empty() && probed.iter().all(|authorized| !authorized),
        "{probed:?}"
    );
}

/// A hypothetical agent acting for a real person keeps that person's live ceiling.
#[laravel::test(app = app)]
async fn a_real_owner_keeps_the_live_ceiling(app: Application) {
    let held = common::user(&app, "held@example.com", "editor,readonly").await;
    let report = app
        .scope(async || {
            let rt = runtime().await;
            let actor = Actor::agent(format!("agent:user:{}/helper", held.id))
                .roles(["editor"])
                .on_behalf_of(format!("user:{}", held.id));
            backroom::inspect::inspect_hypothetical_on(&rt, "m63-drafts", actor, Surface::Mcp).await
        })
        .await
        .expect("inspected");
    assert_eq!(report["operations"]["update"], "deny", "{report}");
    assert_eq!(report["operations"]["get"], "allow", "{report}");
}

// --- a real owner --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn an_agent_on_behalf_of_a_person_is_capped_to_them(app: Application) {
    let ada = common::user(&app, "ada@example.com", "editor").await;
    let held = common::user(&app, "held-owner@example.com", "editor,readonly").await;
    let (ada_id, held_id) = (format!("user:{}", ada.id), format!("user:{}", held.id));
    let (capped, read_only) = app
        .scope(async || {
            let rt = runtime().await;
            let who = |owner: &str| {
                InspectAs::Modeled(
                    ModeledActor::new(ActorKind::Agent)
                        .roles(["editor", "admin"])
                        .mode(AccessMode::Standard)
                        .on_behalf_of(owner),
                )
            };
            Ok::<_, BackroomError>((resolved(&rt, who(&ada_id)).await?, resolved(&rt, who(&held_id)).await?))
        })
        .await
        .expect("resolved");
    assert_eq!(capped.id, format!("agent:{ada_id}/inspect"));
    assert_eq!(capped.roles, ["editor"]);
    assert_eq!(capped.on_behalf_of.as_deref(), Some(ada_id.as_str()));
    assert_eq!(capped.access_mode, AccessMode::Standard);
    assert_eq!(capped.token_id, None);
    assert_eq!(read_only.access_mode, AccessMode::ReadOnly);
}

#[laravel::test(app = app)]
async fn a_modeled_actor_that_cant_be_is_422(app: Application) {
    let ada = common::user(&app, "ada-422@example.com", "editor").await;
    let claims = backroom::claims::Claims::from_json(&json!({ "team_id": 7 })).expect("claims");
    for (who, field) in [
        (
            ModeledActor::new(ActorKind::Human).mode(AccessMode::Standard),
            "access_mode",
        ),
        (
            ModeledActor::new(ActorKind::Service).mode(AccessMode::Standard),
            "access_mode",
        ),
        (
            ModeledActor::new(ActorKind::Human).on_behalf_of(format!("user:{}", ada.id)),
            "actor_kind",
        ),
        (
            ModeledActor::new(ActorKind::Agent).on_behalf_of("inspect:owner"),
            "on_behalf_of",
        ),
        (
            ModeledActor::new(ActorKind::Agent).on_behalf_of("user:999999"),
            "on_behalf_of",
        ),
        (
            ModeledActor::new(ActorKind::Agent)
                .on_behalf_of(format!("user:{}", ada.id))
                .claims(claims.clone()),
            "claims",
        ),
    ] {
        let refused = app
            .scope(async || resolved(&runtime().await, InspectAs::Modeled(who.clone())).await)
            .await;
        match refused {
            Err(BackroomError::Validation { fields, .. }) => {
                assert_eq!(fields.keys().collect::<Vec<_>>(), [field], "{who:?}");
            }
            other => panic!("{who:?}: {other:?}"),
        }
    }
}

/// `InspectAs::Hypothetical` is the modeled actor in `full` or read-only mode.
#[laravel::test(app = app)]
async fn a_hypothetical_actor_is_a_modeled_one(app: Application) {
    let claims = backroom::claims::Claims::from_json(&json!({ "team_id": 7 })).expect("claims");
    for read_only in [false, true] {
        let (hypothetical, model) = app
            .scope(async || {
                let rt = runtime().await;
                let hypothetical = InspectAs::Hypothetical {
                    kind: ActorKind::Agent,
                    roles: vec!["editor".to_owned()],
                    read_only,
                    claims: claims.clone(),
                };
                let model = ModeledActor::new(ActorKind::Agent)
                    .roles(["editor"])
                    .mode(AccessMode::from_read_only(read_only))
                    .claims(claims.clone());
                Ok::<_, BackroomError>((
                    resolved(&rt, hypothetical).await?,
                    resolved(&rt, InspectAs::Modeled(model)).await?,
                ))
            })
            .await
            .expect("resolved");
        assert_eq!(format!("{hypothetical:?}"), format!("{model:?}"));
    }
}

// --- the command ---------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn each_new_usage_rule_exits_2_with_its_message(app: Application) {
    let ada = common::user(&app, "ada-cli@example.com", "editor").await;
    let owner = format!("user:{}", ada.id);
    for (args, message) in [
        (
            "m63-drafts --kind agent --mode bogus".to_owned(),
            "--mode: `bogus` isn't",
        ),
        (
            "m63-drafts --kind human --mode standard".to_owned(),
            "`--mode standard` goes with `--kind agent`",
        ),
        (
            "m63-drafts --kind agent --mode standard --read-only".to_owned(),
            "`--read-only` contradicts `--mode standard`",
        ),
        (
            format!("m63-drafts --kind human --on-behalf-of {owner}"),
            "`--on-behalf-of` goes with `--kind agent`.",
        ),
        (
            format!("m63-drafts --kind agent --on-behalf-of {owner} --claim team_id=7"),
            "`--on-behalf-of` acts with the owner's claims: drop `--claim`.",
        ),
        (
            "m63-drafts --kind agent --explain --trashed".to_owned(),
            "`--trashed` goes with `--record`.",
        ),
        (
            "m63-drafts --kind agent --explain --record 1 --trashed".to_owned(),
            "--trashed: This resource doesn't keep deleted records.",
        ),
        (
            "m63-drafts --kind agent --role admin".to_owned(),
            "--role: `admin` is an admin role",
        ),
        (
            "m63-drafts --kind agent --on-behalf-of nobody".to_owned(),
            "--on-behalf-of: `nobody` isn't a person's id, such as `user:42`.",
        ),
        (
            "m63-drafts --kind agent --on-behalf-of user:987654".to_owned(),
            "--on-behalf-of: The actor resolver doesn't know `user:987654`.",
        ),
        // Refused for the pair itself, not for the missing `--kind agent`.
        (
            "m63-drafts --token x --mode standard".to_owned(),
            "`--token` can't be used with `--mode`",
        ),
        (
            format!("m63-drafts --user 1 --on-behalf-of {owner}"),
            "can't be used with",
        ),
    ] {
        let run = app.command(&format!("backroom:inspect {args}")).await;
        assert_eq!(run.exit_code(), 2, "`{args}`: {}", run.error_output());
        assert!(run.error_output().contains(message), "`{args}`: {}", run.error_output());
    }
}

/// An agent acting for a person, from the command line: reported concretely, as that person's.
#[laravel::test(app = app)]
async fn the_command_inspects_an_agent_on_behalf_of_a_person(app: Application) {
    let ada = common::user(&app, "ada-behalf@example.com", "editor").await;
    let owner = format!("user:{}", ada.id);
    let run = app
        .command(&format!(
            "backroom:inspect m63-drafts --kind agent --role editor --mode standard --on-behalf-of {owner}"
        ))
        .await;
    run.assert_exit_code(0);
    assert!(
        run.output().starts_with(&format!(
            "m63-drafts as agent [\"editor\"] (standard) for {owner} on mcp"
        )),
        "{}",
        run.output()
    );
    let explained = app
        .command(&format!(
            "backroom:inspect m63-drafts --kind agent --role editor --mode standard --on-behalf-of {owner} --explain --json"
        ))
        .await;
    explained.assert_exit_code(0);
    let report: Value = serde_json::from_str(explained.output()).expect("json");
    assert_eq!(report["actor"]["hypothetical"], false, "{report}");
    assert_eq!(report["actor"]["id"], format!("agent:{owner}/inspect"), "{report}");
    let text = app
        .command("backroom:inspect m63-drafts --kind agent --role editor --mode standard --explain")
        .await;
    assert!(
        text.output()
            .starts_with("m63-drafts as agent [editor] (standard) on mcp (hypothetical)"),
        "{}",
        text.output()
    );
}

/// `--read-only` beside `--token` or `--user` changes nothing but a note: the same exit status and
/// output as without it.
#[laravel::test(app = app)]
async fn read_only_with_a_live_identity_is_only_a_note(app: Application) {
    let (token, _) = delegated(&app, "noted", "editor", AccessMode::Full).await;
    let (revoked, _) = delegated(&app, "revoked-noted", "editor", AccessMode::Full).await;
    let gone = revoked.clone();
    app.scope(async move || backroom::panel().await?.revoke(&gone).await)
        .await
        .expect("revoked");
    let ada = common::user(&app, "ada-noted@example.com", "editor").await;
    for (args, status) in [
        (format!("--token {token}"), 0),
        (format!("--token {revoked}"), 3),
        (format!("--user {}", ada.id), 0),
    ] {
        let plain = app.command(&format!("backroom:inspect m63-drafts {args}")).await;
        let noted = app
            .command(&format!("backroom:inspect m63-drafts {args} --read-only"))
            .await;
        assert_eq!(plain.exit_code(), status, "{args}: {}", plain.error_output());
        assert_eq!(noted.exit_code(), status, "{args}: {}", noted.error_output());
        assert_eq!(plain.output(), noted.output(), "{args}");
        assert!(
            noted
                .error_output()
                .contains("`--read-only` is ignored with `--token`/`--user`: the live identity carries its own mode."),
            "{args}: {}",
            noted.error_output()
        );
        assert!(!plain.error_output().contains("--read-only"), "{args}");
    }
}

// --- snapshots -----------------------------------------------------------------------------------

/// The actors whose snapshot is pinned byte for byte: version 2 must not move for them.
const V2_ACTORS: &[&str] = &["human:admin", "agent:editor", "human:clerk:ro", "agent:editor:ro@api"];

const V2_GOLDEN: &str = "tests/it/m63/snapshot-v2.json";

/// A version 2 snapshot (no `standard` actor) keeps its bytes, including
/// `ledger` (a read-only store) allowing every operation for an admin.
#[laravel::test(app = crate::m46_fixtures::app)]
async fn a_version_2_snapshot_keeps_its_bytes(app: Application) {
    let snapshot = app
        .scope(async || {
            let rt = runtime().await;
            let actors: Vec<backroom::inspect::ActorSpec> =
                V2_ACTORS.iter().map(|spec| spec.parse().expect("actor")).collect();
            backroom::inspect::snapshot(&rt, &actors).await
        })
        .await
        .expect("snapshot");
    let bytes = format!("{}\n", serde_json::to_string_pretty(&snapshot).expect("json"));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(V2_GOLDEN);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &bytes).expect("golden written");
    }
    let golden = std::fs::read_to_string(&path).expect("golden");
    assert_eq!(bytes, golden);
    assert_eq!(snapshot["version"], 2);
    let ledger = snapshot["actors"]
        .as_array()
        .and_then(|actors| {
            actors
                .iter()
                .find(|entry| entry["kind"] == "human" && entry["read_only"] == false)
        })
        .map(|entry| entry["resources"]["ledger"].clone())
        .expect("ledger");
    assert_eq!(ledger["operations"]["delete"], "allow", "{ledger}");
}

/// A `standard` agent makes a version 3 snapshot, whose entries name their mode; on a store that
/// can't delete, the delete its owner would confirm is refused, and its creates and updates keep
/// the policy's answer.
#[laravel::test(app = crate::m46_fixtures::app)]
async fn a_standard_agent_makes_a_version_3_snapshot(app: Application) {
    let snapshot = app
        .scope(async || {
            let rt = runtime().await;
            let actors: Vec<backroom::inspect::ActorSpec> = ["agent:admin:standard", "human:admin"]
                .iter()
                .map(|spec| spec.parse().expect("actor"))
                .collect();
            backroom::inspect::snapshot(&rt, &actors).await
        })
        .await
        .expect("snapshot");
    assert_eq!(snapshot["version"], 3);
    let entries = snapshot["actors"].as_array().expect("actors");
    let standard = entries.iter().find(|entry| entry["kind"] == "agent").expect("standard");
    assert_eq!(standard["access_mode"], "standard");
    assert_eq!(standard["read_only"], false);
    let human = entries.iter().find(|entry| entry["kind"] == "human").expect("human");
    assert_eq!(human["access_mode"], "full");
    let ledger = &standard["resources"]["ledger"];
    assert_eq!(ledger["operations"]["delete"], "deny", "{ledger}");
    assert_eq!(ledger["operations"]["create"], "allow", "{ledger}");
    assert_eq!(ledger["operations"]["update"], "allow", "{ledger}");
    assert!(ledger.get("confirmations").is_none(), "{ledger}");

    // Written and checked again from the command line.
    let dir = std::env::temp_dir().join(format!("m63-snapshot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("v3.json");
    app.command(&format!(
        "backroom:inspect --all --actor agent:admin:standard --write {}",
        file.display()
    ))
    .await
    .assert_exit_code(0);
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("written")).expect("json");
    assert_eq!(written["version"], 3);
    app.command(&format!("backroom:inspect --check {}", file.display()))
        .await
        .assert_exit_code(0)
        .assert_output_contains("No capability changes for 1 actors.");
    // A version 3 entry without its mode isn't readable.
    let mut broken = written.clone();
    broken["actors"][0]
        .as_object_mut()
        .expect("entry")
        .remove("access_mode");
    std::fs::write(&file, broken.to_string()).expect("written");
    let run = app
        .command(&format!("backroom:inspect --check {}", file.display()))
        .await;
    assert_ne!(run.exit_code(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[laravel::test(app = app)]
async fn a_snapshot_refuses_a_standard_person(app: Application) {
    let refused = app
        .scope(async || {
            let rt = runtime().await;
            let spec =
                backroom::inspect::ActorSpec::new(ActorKind::Human, ["editor"], false).mode(AccessMode::Standard);
            backroom::inspect::snapshot(&rt, &[spec]).await
        })
        .await;
    assert!(
        matches!(&refused, Err(error) if error.status().as_u16() == 422),
        "{refused:?}"
    );
    assert!("human:x:standard".parse::<backroom::inspect::ActorSpec>().is_err());
}

// --- lifecycle operations and availability ------------------------------------------------------

/// What an explanation of `slug` decides about `subject` (`Operation { op: Restore }`, …): its
/// verdict and every check's detail.
fn decision(report: &backroom::inspect::ExplainReport, subject: &str) -> (String, Vec<String>) {
    let decision = report
        .decisions
        .iter()
        .find(|decision| format!("{:?}", decision.subject) == subject)
        .unwrap_or_else(|| panic!("no {subject}"));
    (
        format!("{:?}", decision.verdict),
        decision.checks.iter().map(|check| check.detail.clone()).collect(),
    )
}

const RESTORE: &str = "Operation { op: Restore }";
const FORCE_DELETE: &str = "Operation { op: ForceDelete }";
const FORCE_DELETE_RUN: &str = "Action { action: \"@force_delete\", step: Run }";

/// A modeled agent's plain report and its explanations of `m63-orders`, without and with a
/// trashed record looked up in the trash.
async fn lifecycle_seen(
    app: &Application,
    roles: &'static [&'static str],
    mode: AccessMode,
) -> (
    Value,
    backroom::inspect::ExplainReport,
    backroom::inspect::ExplainReport,
) {
    let id = crate::m63_inspect_trashed::order(app, None, "open", true).await;
    app.scope(async move || {
        let rt = runtime().await;
        let actor = resolved(&rt, modeled(roles, mode)).await?;
        let report = backroom::inspect::inspect_hypothetical_on(&rt, "m63-orders", actor.clone(), Surface::Mcp).await?;
        let request = ExplainRequest::hypothetical(actor).on(Surface::Mcp);
        let plain = backroom::inspect::explain(&rt, "m63-orders", &request).await?;
        let trashed = backroom::inspect::explain(&rt, "m63-orders", &request.record(id).trashed()).await?;
        Ok::<_, BackroomError>((report, plain, trashed))
    })
    .await
    .expect("seen")
}

/// A `Standard` agent's restore runs at once; its permanent delete waits for its owner, in the
/// report and in both explanations.
#[laravel::test(app = app)]
async fn a_permanent_delete_waits_for_its_owner(app: Application) {
    let (report, plain, trashed) = lifecycle_seen(&app, &["admin"], AccessMode::Standard).await;
    for op in ["restore", "force_delete"] {
        assert_eq!(report["operations"][op], "allow", "{report}");
    }
    let waits = |explained, subject| {
        let (verdict, details) = decision(explained, subject);
        (verdict, details.iter().any(|detail| detail.contains("to confirm")))
    };
    for explained in [&plain, &trashed] {
        assert_eq!(waits(explained, FORCE_DELETE), ("Conditional".to_owned(), true));
        assert!(!waits(explained, RESTORE).1);
    }
    assert_eq!(waits(&plain, RESTORE).0, "Allowed");
}

/// Without a web path the same delete is refused everywhere: the report, the operation and the
/// built-in action's run agree.
#[laravel::test(app = headless)]
async fn a_permanent_delete_without_a_web_path_is_refused(app: Application) {
    let (report, plain, trashed) = lifecycle_seen(&app, &["admin"], AccessMode::Standard).await;
    assert_eq!(report["operations"]["force_delete"], "deny", "{report}");
    assert_eq!(report["operations"]["restore"], "allow", "{report}");
    for explained in [&plain, &trashed] {
        let (verdict, details) = decision(explained, FORCE_DELETE);
        assert_eq!(verdict, "Denied", "{details:?}");
        assert!(
            details
                .iter()
                .any(|detail| detail.contains("which this panel can't take")),
            "{details:?}"
        );
        assert_eq!(decision(explained, FORCE_DELETE_RUN).0, "Denied");
    }
}

/// A permanent delete the actor isn't offered (it can't read the records) has nothing for an owner to
/// confirm: it is refused, in the report, the explanation and the snapshot.
#[laravel::test(app = app)]
async fn an_unoffered_permanent_delete_is_refused_not_confirmed(app: Application) {
    let (report, plain, _) = lifecycle_seen(&app, &["janitor"], AccessMode::Standard).await;
    assert_eq!(report["operations"]["force_delete"], "deny", "{report}");
    assert!(confirmed(&report).is_empty(), "{report}");
    assert_eq!(decision(&plain, FORCE_DELETE).0, "Denied");

    let snapshot = app
        .scope(async || {
            let rt = runtime().await;
            let actors = vec!["agent:janitor:standard".parse().expect("actor")];
            backroom::inspect::snapshot(&rt, &actors).await
        })
        .await
        .expect("snapshot");
    let orders = &snapshot["actors"][0]["resources"]["m63-orders"];
    assert_eq!(orders["operations"]["force_delete"], "deny", "{orders}");
    assert!(orders.get("confirmations").is_none(), "{orders}");
}

/// An action the actor isn't offered promises no confirmation, in the report or the snapshot.
#[laravel::test(app = app)]
async fn an_unoffered_action_promises_no_confirmation(app: Application) {
    let report = app
        .scope(async || {
            let rt = runtime().await;
            let actor = resolved(&rt, modeled(&["editor"], AccessMode::Standard)).await?;
            backroom::inspect::inspect_hypothetical_on(&rt, "m63-drafts", actor, Surface::Mcp).await
        })
        .await
        .expect("report");
    let actions = report["actions"].as_array().expect("actions");
    let sealing = actions.iter().find(|action| action["name"] == "seal").expect("seal");
    assert_eq!(sealing["available"], false, "{sealing}");
    assert!(sealing.get("confirmation").is_none(), "{sealing}");
    // An offered one still names its owner.
    let shredding = actions.iter().find(|action| action["name"] == "shred").expect("shred");
    assert!(shredding.get("confirmation").is_some(), "{shredding}");

    let snapshot = app
        .scope(async || {
            let rt = runtime().await;
            let actors = vec!["agent:editor:standard".parse().expect("actor")];
            backroom::inspect::snapshot(&rt, &actors).await
        })
        .await
        .expect("snapshot");
    let drafts = &snapshot["actors"][0]["resources"]["m63-drafts"]["actions"];
    assert!(drafts["seal"].get("confirmation").is_none(), "{drafts}");
    assert_eq!(drafts["shred"]["confirmation"], "owner", "{drafts}");
}

/// Every explanation names the hypothetical owner as one, never by its reserved id, and a real
/// owner by theirs; the report's structured owner keeps the id.
#[laravel::test(app = app)]
async fn the_owner_is_named_as_an_explanation_names_it(app: Application) {
    let (token, owner) = delegated(&app, "named-owner", "editor", AccessMode::Standard).await;
    let (live, model) = app
        .scope(async move || {
            let rt = runtime().await;
            let live = resolved(&rt, InspectAs::Token(token)).await?;
            let model = resolved(&rt, modeled(&["editor"], AccessMode::Standard)).await?;
            let explain = async |request: ExplainRequest| {
                backroom::inspect::explain(&rt, "m63-drafts", &request.on(Surface::Mcp)).await
            };
            Ok::<_, BackroomError>((
                explain(ExplainRequest::new(live)).await?,
                explain(ExplainRequest::hypothetical(model)).await?,
            ))
        })
        .await
        .expect("explained");
    let shred_run = "Action { action: \"shred\", step: Run }";
    let delete = "Operation { op: Delete }";
    for subject in [delete, shred_run] {
        let (_, details) = decision(&model, subject);
        assert!(
            details.contains(&"waits for the hypothetical owner (same roles) to confirm (mode `Standard`)".to_owned()),
            "{subject}: {details:?}"
        );
        let (_, details) = decision(&live, subject);
        assert!(
            details.contains(&format!("waits for the owner `{owner}` to confirm (mode `Standard`)")),
            "{subject}: {details:?}"
        );
    }
    let raw = model
        .decisions
        .iter()
        .flat_map(|decision| &decision.checks)
        .find(|check| check.detail.contains("inspect:owner"));
    assert!(raw.is_none(), "{raw:?}");

    let report = app
        .scope(async || {
            let rt = runtime().await;
            let actor = resolved(&rt, modeled(&["editor"], AccessMode::Standard)).await?;
            backroom::inspect::inspect_hypothetical_on(&rt, "m63-drafts", actor, Surface::Mcp).await
        })
        .await
        .expect("report");
    assert_eq!(report["confirmations"]["delete"]["owner"], "inspect:owner", "{report}");
}

/// The synchronous owner lookup refuses the reserved owner outside an inspection, both before
/// anything resolved it and in a concrete copy of an inspection that did.
#[laravel::test(app = app)]
async fn the_cached_owner_is_no_one_outside_an_inspection(app: Application) {
    use backroom::testing::explain as bridge;
    app.scope(async || {
        let rt = runtime().await;
        let mut actor = Actor::agent("inspect:agent")
            .roles(["editor"])
            .on_behalf_of("inspect:owner");
        actor.access_mode = AccessMode::Standard;
        let inspecting = bridge::hypothetical(rt.context(actor, Surface::Mcp, "m63-cached"));
        let cold = bridge::concrete(&inspecting);
        assert!(bridge::cached_owner(&cold).is_none(), "a cold concrete copy");

        let owner = bridge::owner_context(&inspecting)
            .await?
            .expect("the synthesized owner");
        assert_eq!(owner.actor.id, "inspect:owner");
        assert!(matches!(bridge::cached_owner(&inspecting), Some(Some(_))));
        let warm = bridge::concrete(&inspecting);
        assert!(bridge::cached_owner(&warm).is_none(), "a warm concrete copy");
        assert!(bridge::cached_owner(&cold).is_none(), "the cold copy, once warm");
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("checked");
}

/// What a modeled agent's report and explanation (without a record) say about `slug`'s restore
/// and permanent delete: `(op, the report's value, the explanation's verdict, the built-in's run
/// verdict)`.
async fn lifecycle_cells(
    app: &Application,
    slug: &'static str,
    roles: &'static [&'static str],
    mode: AccessMode,
) -> Vec<(&'static str, Value, String, Option<String>)> {
    app.scope(async move || {
        let rt = runtime().await;
        let actor = resolved(&rt, modeled(roles, mode)).await?;
        let report = backroom::inspect::inspect_hypothetical_on(&rt, slug, actor.clone(), Surface::Mcp).await?;
        let explained =
            backroom::inspect::explain(&rt, slug, &ExplainRequest::hypothetical(actor).on(Surface::Mcp)).await?;
        let verdict = |subject: &str| {
            explained
                .decisions
                .iter()
                .find(|decision| format!("{:?}", decision.subject) == subject)
                .map(|decision| format!("{:?}", decision.verdict))
        };
        Ok::<_, BackroomError>(
            [
                ("restore", RESTORE, "@restore"),
                ("force_delete", FORCE_DELETE, "@force_delete"),
            ]
            .into_iter()
            .map(|(op, subject, builtin)| {
                (
                    op,
                    report["operations"][op].clone(),
                    verdict(subject).expect("the operation"),
                    verdict(&format!("Action {{ action: \"{builtin}\", step: Run }}")),
                )
            })
            .collect(),
        )
    })
    .await
    .expect("cells")
}

/// On a resource without a trash, a restore or purge the agent's owner would have to confirm is
/// refused by the explanation too, as the report refuses it.
#[laravel::test(app = app)]
async fn without_a_trash_explain_refuses_what_the_report_refuses(app: Application) {
    let standard = lifecycle_cells(&app, "m63-drafts", &["admin"], AccessMode::Standard).await;
    for (op, report, explained, run) in &standard {
        assert_eq!(*run, None, "{op}: drafts have no {op} action");
        assert_eq!(
            report != "deny",
            explained != "Denied",
            "{op}: the report says {report}, the explanation {explained}"
        );
    }
    // Only what destroys waits: the restore keeps the policy's answer, the purge doesn't.
    assert_eq!(standard[0].1, "allow");
    assert_eq!(standard[1].1, "deny");
}

/// Without `Get`, the trash's actions aren't offered, so the explanation refuses the restore and
/// the purge in every mode, as their runs do (whatever would have waited).
#[laravel::test(app = app)]
async fn without_get_explain_refuses_the_lifecycle_in_every_mode(app: Application) {
    for mode in [AccessMode::Full, AccessMode::Standard, AccessMode::ReadOnly] {
        for (op, _, explained, run) in lifecycle_cells(&app, "m63-orders", &["janitor"], mode).await {
            assert_eq!(explained, "Denied", "{mode:?} {op}");
            assert_eq!(run.as_deref(), Some("Denied"), "{mode:?} {op}");
        }
    }
}

/// Whether a delegated token's permanent delete is offered depends on `Get` in the trash, where
/// the run loads its targets, not outside it.
#[laravel::test(app = app)]
async fn a_permanent_delete_is_offered_by_get_in_the_trash(app: Application) {
    let (token, owner) = delegated(&app, "trash-get", "editor", AccessMode::Standard).await;
    let id = crate::m63_inspect_trashed::order(&app, None, "open", true).await;
    for (slug, offered) in [("m63-trash-blind", false), ("m63-trash-only", true)] {
        let (token, id) = (token.clone(), id.clone());
        let (report, explained, runs) = app
            .scope(async move || {
                let rt = runtime().await;
                let live = resolved(&rt, InspectAs::Token(token)).await?;
                let report = backroom::inspect::inspect_on(&rt, slug, live.clone(), Surface::Mcp).await?;
                let request = ExplainRequest::new(live.clone()).on(Surface::Mcp);
                let plain = backroom::inspect::explain(&rt, slug, &request).await?;
                let trashed = backroom::inspect::explain(&rt, slug, &request.record(id.clone()).trashed()).await?;
                let ctx = rt.context(live, Surface::Mcp, "m63-trash-get");
                let runs = backroom::testing::explain::may_run_on(&rt, &ctx, slug, &id, "@force_delete").await;
                Ok::<_, BackroomError>((report, [plain, trashed], runs))
            })
            .await
            .expect("seen");
        assert_eq!(runs, offered, "{slug}: may_run_on");
        if offered {
            assert_eq!(report["operations"]["force_delete"], "allow", "{slug}: {report}");
        } else {
            assert_eq!(report["operations"]["force_delete"], "deny", "{slug}: {report}");
        }
        let waits = &report["confirmations"]["force_delete"]["owner"];
        let expected = if offered { json!(owner) } else { Value::Null };
        assert_eq!(*waits, expected, "{slug}: {report}");
        for explanation in &explained {
            let verdict = decision(explanation, FORCE_DELETE).0;
            assert_eq!(verdict != "Denied", offered, "{slug}: {verdict}");
        }
    }
}

/// The verdict a run gives: refused, open (waiting, or decided per record), or allowed.
fn run_verdict(grants: bool, open: bool) -> &'static str {
    match (grants, open) {
        (false, _) => "Denied",
        (true, true) => "Conditional",
        (true, false) => "Allowed",
    }
}

/// A report or snapshot value's kind: `allow`, `deny`, or a scope.
fn kind_of(value: &Value) -> &'static str {
    match value.as_str() {
        Some("allow") => "allow",
        Some("deny") => "deny",
        _ => "scope",
    }
}

/// Every lifecycle decision against its run: restore and purge, for each mode (read-only, full,
/// standard, a service), without a record, on a live record and on a trashed one looked up in the
/// trash, on a resource with a trash and one without, for an actor with `Get` and one
/// without. Each operation's exact verdict is the run's (allowed, conditional or denied) and the
/// built-in's own run decision's. Neither the plain report nor the snapshot has a record form:
/// without a record they refuse what the explanation refuses where an owner confirms, give the
/// policy's answer otherwise, and agree with each other, all on one surface.
#[laravel::test(app = app)]
async fn the_lifecycle_sweep_agrees_with_the_run(app: Application) {
    use backroom::security::enforce;
    use backroom::testing::explain as bridge;
    let live = crate::m63_inspect_trashed::order(&app, None, "open", false).await;
    let trashed = crate::m63_inspect_trashed::order(&app, None, "open", true).await;
    let modes: [(&str, ActorKind, AccessMode); 4] = [
        ("ro", ActorKind::Agent, AccessMode::ReadOnly),
        ("full", ActorKind::Agent, AccessMode::Full),
        ("standard", ActorKind::Agent, AccessMode::Standard),
        ("service", ActorKind::Service, AccessMode::Full),
    ];
    let (cells, disagreements) = app
        .scope(async move || {
            let rt = runtime().await;
            let mut cells = 0;
            let mut disagreements = Vec::new();
            for (label, kind, mode) in modes {
                // Only an agent acting for a person can hold the admin role.
                let whole = if mode == AccessMode::Standard {
                    "admin"
                } else {
                    "editor"
                };
                for role in [whole, "janitor"] {
                    let who = InspectAs::Modeled(ModeledActor::new(kind).roles([role]).mode(mode));
                    let actor = resolved(&rt, who).await?;
                    let ctx = bridge::hypothetical(rt.context(actor.clone(), Surface::Mcp, "m63-sweep"));
                    let spec = match (kind, mode) {
                        (ActorKind::Service, _) => format!("service:{role}@mcp"),
                        (_, AccessMode::ReadOnly) => format!("agent:{role}:ro@mcp"),
                        (_, AccessMode::Full) => format!("agent:{role}@mcp"),
                        _ => format!("agent:{role}:{label}@mcp"),
                    };
                    let snapshot = backroom::inspect::snapshot(&rt, &[spec.parse().expect("spec")]).await?;
                    for slug in ["m63-orders", "m63-drafts"] {
                        let res = rt.resource(slug).expect("resource").as_ref();
                        let report =
                            backroom::inspect::inspect_hypothetical_on(&rt, slug, actor.clone(), Surface::Mcp).await?;
                        let request = ExplainRequest::hypothetical(actor.clone()).on(Surface::Mcp);
                        let mut explained = vec![("no record", backroom::inspect::explain(&rt, slug, &request).await?, None)];
                        if slug == "m63-orders" {
                            let on_live = request.clone().record(live.clone());
                            let on_trash = request.clone().record(trashed.clone()).trashed();
                            explained.push(("live record", backroom::inspect::explain(&rt, slug, &on_live).await?, Some(&live)));
                            explained.push(("trashed record", backroom::inspect::explain(&rt, slug, &on_trash).await?, Some(&trashed)));
                        }
                        for (op, subject, builtin, operation) in [
                            ("restore", RESTORE, "@restore", Op::Restore),
                            ("force_delete", FORCE_DELETE, "@force_delete", Op::ForceDelete),
                        ] {
                            let has_action = res.action(builtin).is_some();
                            let policy = enforce::authorize(res, &ctx, operation).await;
                            let policy_scoped = matches!(policy, Ok(Some(_)));
                            // The owner confirms under the built-in's own approval policy (an
                            // organization approval comes first), or with none when it's missing.
                            let confirms = if has_action {
                                bridge::confirms(&rt, &ctx, slug, builtin)
                            } else {
                                bridge::owner_confirms(&ctx, op == "force_delete")
                            };
                            let waits = has_action && bridge::waits(&rt, &ctx, slug, builtin);
                            let run_subject = format!("Action {{ action: \"{builtin}\", step: Run }}");
                            for (record, explanation, id) in &explained {
                                cells += 1;
                                let expected = match id {
                                    // A modeled actor's record decision stays open on what
                                    // `can_run` said for nobody in particular; live tokens below
                                    // check the record's exact verdict.
                                    Some(id) => run_verdict(bridge::may_run_on(&rt, &ctx, slug, id, builtin).await, true),
                                    None if has_action => {
                                        let available = bridge::action_available(&rt, &ctx, slug, builtin).await;
                                        let target = bridge::target_context(&rt, &ctx, slug, builtin);
                                        let scoped = policy_scoped
                                            || bridge::action_scoped(&rt, &ctx, slug, builtin).await
                                            || matches!(enforce::authorize(res, &target, Op::Get).await, Ok(Some(_)));
                                        run_verdict(policy.is_ok() && available, waits || scoped)
                                    }
                                    None => run_verdict(policy.is_ok() && !confirms, policy_scoped),
                                };
                                let verdict = decision(explanation, subject).0;
                                if verdict != expected {
                                    disagreements.push(format!("{spec} {slug} {op} {record}: explained {verdict}, the run {expected}"));
                                }
                                let run = explanation
                                    .decisions
                                    .iter()
                                    .find(|decision| format!("{:?}", decision.subject) == run_subject)
                                    .map(|decision| format!("{:?}", decision.verdict));
                                if has_action && run.as_deref() != Some(expected) {
                                    disagreements.push(format!("{spec} {slug} {builtin} {record}: its run decision {run:?}, the run {expected}"));
                                }
                                if id.is_none() {
                                    let reported = &report["operations"][op];
                                    let snapshotted = &snapshot["actors"][0]["resources"][slug]["operations"][op];
                                    let expected = if confirms { verdict != "Denied" } else { policy.is_ok() };
                                    if (reported != "deny") != expected || kind_of(reported) != kind_of(snapshotted) {
                                        disagreements.push(format!(
                                            "{spec} {slug} {op}: report {reported}, snapshot {snapshotted}, expected granted {expected}"
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok::<_, BackroomError>((cells, disagreements))
        })
        .await
        .expect("swept");
    assert_eq!(cells, 4 * 2 * 2 * 4, "cells");
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
}

/// A live token of `kind` holding `roles` in `mode` (delegated by a new person for an agent):
/// its secret.
async fn live_token(app: &Application, label: &str, kind: ActorKind, roles: &str, mode: AccessMode) -> String {
    if kind == ActorKind::Service {
        let roles: Vec<&str> = roles.split(',').collect();
        return common::token(app, &format!("service:{label}"), kind, &roles).await;
    }
    let user = common::user(app, &format!("{label}@example.com"), roles).await;
    let token = Token::delegated(user.id, label).roles(roles.split(',')).mode(mode);
    app.scope(async move || backroom::panel().await?.mint(token).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

/// What a dry-run reply says its request would wait for: `none`, the owner's `confirmation` or
/// the organization's `approval`.
fn dry_run_wait(reply: &Value) -> &'static str {
    let dry_run = &reply["result"]["structuredContent"];
    match (dry_run["approval"].is_null(), dry_run["confirmation"].is_null()) {
        (true, true) => "none",
        (true, false) => "confirmation",
        (false, true) => "approval",
        (false, false) => "both",
    }
}

/// Live tokens on the trash-sensitive resources: MCP lists a lifecycle tool exactly where its dry
/// run runs on a trashed record, and where the explanation of that record grants it. The dry run
/// waits as written down here, not as the code under test works out: a `Standard` agent's permanent
/// delete waits for its owner's confirmation, and nothing else waits.
#[laravel::test(app = app)]
async fn the_lifecycle_sweep_agrees_with_mcp_for_live_tokens(app: Application) {
    let tokens = [
        ("m63-live-ro", ActorKind::Agent, AccessMode::ReadOnly),
        ("m63-live-full", ActorKind::Agent, AccessMode::Full),
        ("m63-live-standard", ActorKind::Agent, AccessMode::Standard),
        ("m63-live-service", ActorKind::Service, AccessMode::Full),
    ];
    let mut disagreements = Vec::new();
    let mut waits_seen = std::collections::BTreeSet::new();
    let mut cells = 0;
    for (label, kind, mode) in tokens {
        let role = if kind == ActorKind::Service { "editor" } else { "admin" };
        let secret = live_token(&app, label, kind, role, mode).await;
        let listed = mcp_tools(&app, &secret).await;
        for slug in ["m63-trash-only", "m63-trash-blind", "m63-trash-scoped"] {
            for op in ["restore", "force_delete"] {
                cells += 1;
                let id = crate::m63_inspect_trashed::order(&app, None, "open", true).await;
                let name = format!("{slug}_{op}");
                let (ran, reply) = mcp_runs(
                    &app,
                    &secret,
                    &name,
                    json!({ "target_ids": [id.clone()], "dry_run": true }),
                )
                .await;
                let wait = match (op, mode) {
                    ("force_delete", AccessMode::Standard) => "confirmation",
                    _ => "none",
                };
                let (secret, id) = (secret.clone(), id.clone());
                let (verdict, expected) = app
                    .scope(async move || {
                        use backroom::testing::explain as bridge;
                        let rt = runtime().await;
                        let token = backroom::security::tokens::authenticate(&rt, &secret).await?;
                        let ctx = rt.context(token.clone(), Surface::Mcp, "m63-live-sweep");
                        let builtin = if op == "restore" { "@restore" } else { "@force_delete" };
                        let expected =
                            run_verdict(bridge::may_run_on(&rt, &ctx, slug, &id, builtin).await, wait != "none");
                        let request = ExplainRequest::new(token).on(Surface::Mcp).record(id).trashed();
                        let explained = backroom::inspect::explain(&rt, slug, &request).await?;
                        let verdict = decision(&explained, if op == "restore" { RESTORE } else { FORCE_DELETE }).0;
                        Ok::<_, BackroomError>((verdict, expected))
                    })
                    .await
                    .expect("explained");
                let offered = listed.contains(&name);
                if offered != ran || ran != (verdict != "Denied") || verdict != expected {
                    disagreements.push(format!(
                        "{label} {name}: listed {offered}, dry run {ran}, explained {verdict}, the run {expected}: {reply}"
                    ));
                }
                if ran {
                    let waits = dry_run_wait(&reply);
                    if waits != wait {
                        disagreements.push(format!(
                            "{label} {name}: the dry run waits for {waits}, expected {wait}: {reply}"
                        ));
                    }
                    waits_seen.insert((op, waits));
                }
            }
        }
    }
    assert_eq!(cells, 4 * 3 * 2);
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
    // Every kind of wait was met, so none of the checks above held vacuously.
    for seen in [
        ("force_delete", "confirmation"),
        ("force_delete", "none"),
        ("restore", "none"),
    ] {
        assert!(waits_seen.contains(&seen), "{seen:?} in {waits_seen:?}");
    }
}

// --- discovery and calls agree on the trash ------------------------------------------------------

/// The MCP tool names `token` is offered.
async fn mcp_tools(app: &Application, token: &str) -> Vec<String> {
    let response = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

/// Whether MCP ran `name` with `arguments` for `token` (a result that isn't an error), and the
/// whole reply.
async fn mcp_runs(app: &Application, token: &str, name: &str, arguments: Value) -> (bool, Value) {
    let response = app
        .post("/api/admin/mcp")
        .token(token)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let reply = response.json();
    let ran = reply.get("result").is_some_and(|result| result["isError"] != true);
    (ran, reply)
}

/// MCP offers the trash's tools exactly where their calls run, dry and real: `Get` in the trash
/// decides, as it decides the run.
#[laravel::test(app = app)]
async fn mcp_offers_the_trash_tools_where_their_calls_run(app: Application) {
    let token = common::token(&app, "agent:m63-mcp", ActorKind::Agent, &["admin"]).await;
    let listed = mcp_tools(&app, &token).await;
    for (slug, offered) in [("m63-trash-only", true), ("m63-trash-blind", false)] {
        for op in ["restore", "force_delete"] {
            let name = format!("{slug}_{op}");
            assert_eq!(listed.contains(&name), offered, "{name} listed");
            for dry_run in [true, false] {
                let id = crate::m63_inspect_trashed::order(&app, None, "open", true).await;
                let denied = || {
                    common::count(
                        &app,
                        "SELECT COUNT(*) FROM backroom_audit_logs WHERE outcome = 'denied'",
                    )
                };
                let before = denied().await;
                let (ran, reply) =
                    mcp_runs(&app, &token, &name, json!({ "target_ids": [id], "dry_run": dry_run })).await;
                assert_eq!(ran, offered, "{name} dry_run {dry_run}: {reply}");
                // A real call of a tool its policy refuses is audited, listed or not.
                let audited = denied().await - before;
                assert_eq!(
                    audited,
                    i64::from(!offered && !dry_run),
                    "{name} dry_run {dry_run}: denied rows"
                );
            }
        }
    }
}

/// A v2 snapshot moves only where a policy or hook answers `Get` differently in the trash: the
/// trash's actions and tools follow `Get` there.
#[laravel::test(app = app)]
async fn a_snapshot_offers_the_trash_by_get_in_the_trash(app: Application) {
    let snapshot = app
        .scope(async || {
            let rt = runtime().await;
            backroom::inspect::snapshot(&rt, &["agent:editor".parse().expect("actor")]).await
        })
        .await
        .expect("snapshot");
    assert_eq!(snapshot["version"], 2);
    let resources = &snapshot["actors"][0]["resources"];
    for (slug, offered) in [("m63-trash-only", true), ("m63-trash-blind", false)] {
        let resource = &resources[slug];
        for builtin in ["@restore", "@force_delete"] {
            let access = &resource["actions"][builtin]["access"];
            assert_eq!(
                access.get("unavailable").is_none(),
                offered,
                "{slug} {builtin}: {access}"
            );
        }
        let tools: Vec<&str> = resource["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{slug}: {resource}"))
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for op in ["restore", "force_delete"] {
            let tool = format!("{slug}_{op}");
            assert_eq!(tools.contains(&tool.as_str()), offered, "{slug}: {tools:?}");
        }
    }
}

/// The parity oracle reads an action's scope where the run reads it: `Get` unrestricted on live
/// rows and scoped in the trash leaves `@restore` per record, and the explanation agrees.
#[laravel::test(app = app)]
async fn the_parity_oracle_reads_the_trash_scope(app: Application) {
    let trashed = crate::m63_inspect_trashed::order(&app, None, "open", true).await;
    let failures = app
        .scope(async move || {
            let rt = runtime().await;
            let mut failures = Vec::new();
            for actor in [
                Actor::human("user:m63-scoped").roles(["editor"]),
                Actor::agent("agent:m63-scoped").roles(["admin"]),
            ] {
                for hypothetical in [false, true] {
                    for record in [None, Some(trashed.clone())] {
                        let case = backroom_test_support::explain::Case {
                            actor: actor.clone(),
                            hypothetical,
                            surface: Surface::Mcp,
                            record,
                        };
                        failures.extend(backroom_test_support::explain::check(&rt, "m63-trash-scoped", &case).await);
                    }
                }
            }
            Ok::<_, BackroomError>(failures)
        })
        .await
        .expect("checked");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A store that can't hold a request refuses a delete that would wait for one, its dry run too, and
/// the tool says so. A panel nobody can confirm on says that first.
#[laravel::test]
async fn a_delete_that_cannot_wait_is_refused_on_every_surface() {
    for (app, key) in [
        (app(), "refusal.confirmation_unsupported"),
        (headless(), "refusal.confirmation_unavailable"),
    ] {
        let user = common::user(&app, "keeper@example.com", "editor").await;
        let token = Token::delegated(user.id, "keeper")
            .role("editor")
            .mode(AccessMode::Standard);
        let raw = app
            .scope(async move || backroom::panel().await?.mint(token).await)
            .await
            .expect("minted")
            .secret
            .expose()
            .to_owned();
        let record = "/api/admin/v2/resources/offline/records/1";
        let real = app.delete(record).token(&raw).await;
        let dry = app.delete(format!("{record}/dry-run")).token(&raw).await;
        for refused in [real, dry] {
            assert_eq!(refused.status(), 403, "{}", refused.text());
            assert_eq!(refused.json()["error"]["key"], key, "{}", refused.text());
        }
        assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 0);
        let tools = common::mcp_tools(&app, &raw).await;
        let delete = tools
            .iter()
            .find(|tool| tool["name"] == "offline_delete")
            .expect("listed");
        assert!(
            delete["description"]
                .as_str()
                .is_some_and(|text| text.contains("Calls are refused")),
            "{delete}"
        );
    }
}
