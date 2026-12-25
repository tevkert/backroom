//! Secrets (`reveal`): a `reveals` action hands a person a secret once, behind a
//! key-ledger reservation committed before its body. Non-humans and approval-gated invocations
//! are refused before the body (`403`, audited, hidden from discovery); a repeat of the key is
//! `already_ran` or `outcome_unknown`, never a second run; the secret is never stored, audited,
//! or logged; token minting rides on the same rules.
//!
//! The MCP `tools/list` check reads today's listing; the reveal parts of MCP's output schema are
//! step 8's.

use crate::common;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use backroom::approvals::ActionRequest;
use backroom::prelude::*;
use laravel::db::{col, values};
use laravel::model::{create, model};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const API: &str = "/api/admin/v2";
const REFUSED: &str = "This action shows a secret, so a person must run it directly.";

#[model(table = "m15_parcels")]
#[derive(Admin)]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub owner: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[backroom::resource]
impl ModelResource for Parcel {
    fn fields(f: &mut Fields<Self>) {
        f.field(Parcel::id);
        f.field(Parcel::name);
        f.field(Parcel::status);
        f.field(Parcel::owner);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["worker"], Ops::READ | Ops::ACTIONS)
    }

    fn actions() -> Actions<Self> {
        actions![rotate, rotate_gated, leaky]
    }
}

// --- The fake provider: it rotates once per request key, and counts calls by scenario --------

static CALLS: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(Mutex::default);
static SERIAL: AtomicUsize = AtomicUsize::new(0);

/// Rotates the key for `request_key`; returns the new secret value.
fn provider(scenario: &str, request_key: String) -> String {
    CALLS
        .lock()
        .unwrap()
        .entry(scenario.to_owned())
        .or_default()
        .push(request_key);
    format!(
        "pk_live_{}_{}",
        scenario.replace('-', "_"),
        SERIAL.fetch_add(1, Ordering::SeqCst)
    )
}

fn calls(scenario: &str) -> Vec<String> {
    CALLS.lock().unwrap().get(scenario).cloned().unwrap_or_default()
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Rotation {
    /// The test scenario.
    pub scenario: String,
}

fn not_locked(_: &AdminContext, row: &Row) -> Option<String> {
    (row.get("status") == Some(&json!("locked"))).then(|| "This parcel is locked.".to_owned())
}

/// Issues a new portal key; the old one stops working.
#[backroom::action(mutating, roles("admin", "worker"), reveals, can_run(not_locked, Parcel::status))]
async fn rotate(parcel: One<Parcel>, rotation: Rotation, call: CallKey) -> backroom::Result<ActionResponse> {
    let value = provider(&rotation.scenario, call.stable("rotate-key"));
    if rotation.scenario.starts_with("fail-after") {
        // The provider rotated; the local work then fails, so nothing commits here.
        return Err(BackroomError::Internal("the local write failed".to_owned()));
    }
    let _ = parcel;
    Ok(ActionResponse::message("Key rotated.")
        .reveal(Secret::new("Portal API key", value).note("Paste it into the supplier's portal settings.")))
}

/// The same, after an admin's approval.
#[backroom::action(mutating, roles("admin", "worker"), reveals, approval(by("admin")))]
async fn rotate_gated(parcel: One<Parcel>, rotation: Rotation, call: CallKey) -> backroom::Result<ActionResponse> {
    let _ = parcel;
    let value = provider(&rotation.scenario, call.stable("rotate-key"));
    Ok(ActionResponse::message("Key rotated.").reveal(Secret::new("Portal API key", value)))
}

/// Writes, then hands out a secret it never declared.
#[backroom::action(mutating, roles("admin", "worker"))]
async fn leaky(parcel: One<Parcel>, rotation: Rotation) -> backroom::Result<ActionResponse> {
    laravel::db::table("m15_parcels")
        .filter(col("id").eq(parcel.key()))
        .update(values! { status: "leaked" })
        .await?;
    let value = provider(&rotation.scenario, String::new());
    Ok(ActionResponse::message("Oops.").reveal(Secret::new("Leaked", value)))
}

/// A second resource over the same table with its own `rotate`.
mod boxes {
    use super::*;

    /// Issues a new key for a box.
    #[backroom::action(mutating, roles("admin", "worker"), reveals)]
    pub async fn rotate(parcel: One<Parcel>, rotation: Rotation, call: CallKey) -> backroom::Result<ActionResponse> {
        let _ = parcel;
        let value = provider(&rotation.scenario, call.stable("rotate-key"));
        Ok(ActionResponse::message("Box key rotated.").reveal(Secret::new("Box key", value)))
    }

    pub struct Boxes {
        pub store: ModelStore<Parcel>,
    }

    impl Resource for Boxes {
        type Store = ModelStore<Parcel>;

        fn slug(&self) -> &'static str {
            "boxes"
        }
        fn label(&self) -> &'static str {
            "Box"
        }
        fn plural_label(&self) -> &'static str {
            "Boxes"
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![
                FieldDef::new("id", FieldType::Integer).read_only(),
                FieldDef::new("name", FieldType::String),
            ]
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
        fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
            Box::pin(async { Ok(Access::Allow) })
        }
        fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
            vec![erase_action(rotate)]
        }
    }
}

fn app() -> Application {
    let panel = common::panel().discover(module_path!()).resource(boxes::Boxes {
        store: ModelStore::<Parcel>::read_only(vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("name", FieldType::String),
        ]),
    });
    common::configure_with(panel).create()
}

async fn parcel(app: &Application, status: &str) -> String {
    let status = status.to_owned();
    app.scope(async move || {
        create!(Parcel {
            name: "Supplier",
            status: status.as_str(),
            owner: "team",
        })
        .await
    })
    .await
    .expect("parcel created")
    .id
    .to_string()
}

fn body(id: &str, scenario: &str, key: Option<&str>) -> Value {
    let mut body = json!({ "target_ids": [id], "input": { "scenario": scenario } });
    if let Some(key) = key {
        body["idempotency_key"] = json!(key);
    }
    body
}

async fn rotate_http(app: &Application, raw: &str, slug: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/{slug}/actions/rotate"))
        .token(raw)
        .json(body)
        .await
}

fn cache_control(response: &TestResponse) -> String {
    response.header("cache-control").unwrap_or_default().to_owned()
}

async fn ledger_rows(app: &Application) -> i64 {
    common::count(app, "SELECT COUNT(*) FROM backroom_action_keys").await
}

/// Every stored text that could hold a secret: audit rows, the key ledger, approvals, runs. Read
/// column by column in Rust, so JSON columns decode on every database.
async fn stored_text(app: &Application) -> String {
    app.scope(async || {
        let mut text = String::new();
        let mut push = |values: Vec<Option<String>>| {
            for value in values.into_iter().flatten() {
                text.push_str(&value);
                text.push('\n');
            }
        };
        let json = |values: Vec<Option<serde_json::Value>>| -> Vec<Option<String>> {
            values
                .into_iter()
                .map(|value| value.map(|value| value.to_string()))
                .collect()
        };
        let table = laravel::db::table;
        push(json(
            table("backroom_audit_logs")
                .pluck::<Option<serde_json::Value>>("before")
                .await?,
        ));
        push(json(
            table("backroom_audit_logs")
                .pluck::<Option<serde_json::Value>>("after")
                .await?,
        ));
        push(
            table("backroom_audit_logs")
                .pluck::<Option<String>>("subject_title")
                .await?,
        );
        for column in ["receipt", "reveal_label", "state"] {
            push(table("backroom_action_keys").pluck::<Option<String>>(column).await?);
        }
        push(json(
            table("backroom_approvals")
                .pluck::<Option<serde_json::Value>>("result")
                .await?,
        ));
        push(table("backroom_runs").pluck::<Option<String>>("result_json").await?);
        Ok::<_, laravel::Error>(text)
    })
    .await
    .expect("stored text read")
}

// --- Delivery ------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_person_gets_the_secret_once_and_a_repeat_is_already_ran(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;

    let first = rotate_http(&app, &ada, "parcels", body(&id, "once", Some("k-once"))).await;
    first.assert_ok();
    assert_eq!(cache_control(&first), "private, no-store");
    let reply = first.json();
    assert_eq!(reply["status"], "completed");
    assert_eq!(reply["message"], "Key rotated.");
    let value = reply["reveal"]["value"].as_str().unwrap_or_default().to_owned();
    assert!(value.starts_with("pk_live_once_"), "{reply}");
    assert_eq!(reply["reveal"]["label"], "Portal API key");
    assert_eq!(reply["reveal"]["note"], "Paste it into the supplier's portal settings.");
    assert_eq!(reply["view"], Value::Null);

    let again = rotate_http(&app, &ada, "parcels", body(&id, "once", Some("k-once"))).await;
    again.assert_status(409);
    let again = again.json();
    assert_eq!(again["error"]["code"], "already_ran", "{again}");
    assert_eq!(
        again["reveal"],
        json!({
            "label": "Portal API key",
            "withheld": true,
            "reason": "This already ran; its secret was shown once and can't be shown again.",
        })
    );
    assert_eq!(calls("once").len(), 1, "the body ran once");

    // The audit row names the label; nothing stored carries the value.
    let after = app
        .scope(async || {
            backroom::audit::AuditLog::query()
                .filter(
                    backroom::audit::AuditLog::event.eq("action.executed")
                        & backroom::audit::AuditLog::action_name.eq("rotate"),
                )
                .first()
                .await
        })
        .await
        .unwrap()
        .expect("executed row")
        .after;
    assert_eq!(
        after.unwrap_or_default()["revealed"],
        json!({ "label": "Portal API key" })
    );
    assert!(!stored_text(&app).await.contains(&value));
}

#[laravel::test(app = app)]
async fn a_reveal_needs_an_idempotency_key(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let response = rotate_http(&app, &ada, "parcels", body(&id, "keyless", None)).await;
    response.assert_status(422);
    assert!(response.json()["error"]["fields"]["idempotency_key"].is_array());
    assert!(calls("keyless").is_empty());
}

#[laravel::test(app = app)]
async fn an_agent_is_refused_before_the_body_and_never_sees_the_action(app: Application) {
    let id = parcel(&app, "open").await;
    let bot = common::token(&app, "agent:rotator", ActorKind::Agent, &["worker"]).await;
    let response = rotate_http(&app, &bot, "parcels", body(&id, "agent", Some("k-agent"))).await;
    response.assert_status(403);
    assert_eq!(response.json()["error"]["message"], REFUSED);
    assert!(calls("agent").is_empty(), "the body never ran");
    let denied = common::count(
        &app,
        "SELECT COUNT(*) FROM backroom_audit_logs WHERE action_name = 'rotate' AND outcome = 'denied' AND actor_id = 'agent:rotator'",
    )
    .await;
    assert_eq!(denied, 1, "the refusal is audited");

    // Discovery hides it: the manifest and the MCP tool list.
    let manifest = app.get(format!("{API}/schema")).token(&bot).await.json();
    let parcels = manifest["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "parcels"))
        .cloned()
        .unwrap_or_default();
    let names: Vec<&str> = parcels["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| action["name"].as_str())
        .collect();
    assert!(!names.contains(&"rotate") && names.contains(&"leaky"), "{names:?}");
    let tools: Vec<String> = common::mcp_tools(&app, &bot)
        .await
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(
        !tools.iter().any(|name| name.contains("rotate")) && tools.contains(&"parcels_action_leaky".to_owned()),
        "{tools:?}"
    );
    // A person sees it, marked.
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let manifest = app.get(format!("{API}/schema")).token(&ada).await.json();
    let entry = manifest["resources"]
        .as_array()
        .and_then(|resources| resources.iter().find(|res| res["slug"] == "parcels"))
        .and_then(|res| res["actions"].as_array())
        .and_then(|actions| actions.iter().find(|action| action["name"] == "rotate"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(entry["reveals"], true, "{entry}");
}

#[laravel::test(app = app)]
async fn an_approval_gated_invocation_is_refused_before_the_body(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/rotate_gated"))
        .token(&ada)
        .json(body(&id, "gated", Some("k-gated")))
        .await;
    response.assert_status(403);
    assert_eq!(response.json()["error"]["message"], REFUSED);
    assert!(calls("gated").is_empty());
    assert_eq!(common::count(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 0);
    // Absent from the person's manifest too: they couldn't run it.
    let manifest = app.get(format!("{API}/schema")).token(&ada).await.json();
    assert!(!manifest.to_string().contains("rotate_gated"));
}

// --- The reservation ---------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn the_same_key_with_a_different_body_conflicts(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    rotate_http(&app, &ada, "parcels", body(&id, "conflict", Some("k-conflict")))
        .await
        .assert_ok();
    let other = rotate_http(&app, &ada, "parcels", body(&id, "conflict-2", Some("k-conflict"))).await;
    other.assert_status(409);
    let other = other.json();
    assert_eq!(other["error"]["code"], "conflict", "{other}");
    assert!(other.get("reveal").is_none(), "no reveal information: {other}");
    assert!(calls("conflict-2").is_empty());
}

#[laravel::test(app = app)]
async fn the_same_key_on_another_resource_is_independent_with_its_own_call_key(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let on_parcels = rotate_http(&app, &ada, "parcels", body(&id, "twins", Some("k-twins"))).await;
    on_parcels.assert_ok();
    let on_boxes = rotate_http(&app, &ada, "boxes", body(&id, "twins", Some("k-twins"))).await;
    on_boxes.assert_ok();
    assert_eq!(on_boxes.json()["reveal"]["label"], "Box key");
    let keys = calls("twins");
    assert_eq!(keys.len(), 2);
    assert_ne!(keys[0], keys[1], "distinct provider keys");
}

#[laravel::test(app = app)]
async fn a_call_refused_before_the_body_reserves_nothing(app: Application) {
    let id = parcel(&app, "locked").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let before = ledger_rows(&app).await;
    let refused = rotate_http(&app, &ada, "parcels", body(&id, "refused", Some("k-refused"))).await;
    refused.assert_status(403);
    let missing = rotate_http(&app, &ada, "parcels", body("999999", "refused", Some("k-missing"))).await;
    missing.assert_status(404);
    assert_eq!(ledger_rows(&app).await, before, "nothing reserved");
    let unlock = id.clone();
    app.scope(async move || {
        laravel::db::table("m15_parcels")
            .filter(col("id").eq(unlock.parse::<i64>().unwrap()))
            .update(values! { status: "open" })
            .await
    })
    .await
    .unwrap();
    rotate_http(&app, &ada, "parcels", body(&id, "refused", Some("k-refused")))
        .await
        .assert_ok();
    assert_eq!(calls("refused").len(), 1);
}

#[laravel::test(app = app)]
async fn a_target_gone_between_the_reservation_and_the_body_frees_the_key(app: Application) {
    let id = parcel(&app, "open").await;
    let person = common::user(&app, "ada@example.com", "admin").await;
    let person_id = person.id;
    let before = ledger_rows(&app).await;
    let outcome = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.user(person_id).await?;
            let gone = id.parse::<i64>().unwrap();
            let request = ActionRequest::targets([id.clone()])
                .input(json!({ "scenario": "gone" }))
                .idempotency_key("k-gone");
            // The target passes the checks before the reservation, then is deleted before the
            // body's transaction reads it again: that transaction only read, so the key is freed.
            let outcome = backroom::testing::before_claim(
                move || async move {
                    laravel::db::table("m15_parcels")
                        .filter(col("id").eq(gone))
                        .delete()
                        .await
                        .expect("target deleted");
                },
                Box::pin(acting.resource("parcels").run("rotate", request)),
            )
            .await;
            Ok::<_, BackroomError>(outcome)
        })
        .await
        .unwrap();
    assert!(matches!(outcome, Err(BackroomError::NotFound)), "{outcome:?}");
    assert!(calls("gone").is_empty(), "the body never ran");
    assert_eq!(
        ledger_rows(&app).await,
        before,
        "a refusal before the body frees its reservation"
    );
}

#[laravel::test(app = app)]
async fn a_provider_success_then_a_local_failure_leaves_the_outcome_unknown(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let failed = rotate_http(&app, &ada, "parcels", body(&id, "fail-after", Some("k-fail"))).await;
    failed.assert_status(500);
    let retry = rotate_http(&app, &ada, "parcels", body(&id, "fail-after", Some("k-fail"))).await;
    retry.assert_status(409);
    assert_eq!(retry.json()["error"]["code"], "outcome_unknown");
    let keys = calls("fail-after");
    assert_eq!(keys.len(), 1, "the retry ran nothing");
    assert_eq!(keys[0].len(), 64, "a stable request key");
}

#[laravel::test(app = app)]
async fn two_concurrent_calls_with_one_key_run_the_body_once(app: Application) {
    let id = parcel(&app, "open").await;
    let person = common::user(&app, "ada@example.com", "admin").await;
    let person_id = person.id;
    let (first, second) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.user(person_id).await?;
            let other = acting.clone();
            let request = move || {
                ActionRequest::targets([id.clone()])
                    .input(json!({ "scenario": "race" }))
                    .idempotency_key("k-race")
            };
            let slot: Arc<Mutex<Option<backroom::Result<backroom::ActionOutcome>>>> = Arc::default();
            let filled = Arc::clone(&slot);
            let second_request = request.clone();
            // The second copy runs to its end just before the first reserves the key.
            let first = backroom::testing::before_claim(
                move || async move {
                    let outcome = Box::pin(other.resource("parcels").run("rotate", second_request())).await;
                    *filled.lock().unwrap() = Some(outcome);
                },
                Box::pin(acting.resource("parcels").run("rotate", request())),
            )
            .await;
            let second = slot.lock().unwrap().take().expect("the second copy ran");
            Ok::<_, BackroomError>((first, second))
        })
        .await
        .unwrap();
    assert_eq!(calls("race").len(), 1, "one body run");
    assert!(second.is_ok_and(|outcome| outcome.completed().is_ok_and(|response| response.reveal.is_some())));
    assert!(
        matches!(&first, Err(BackroomError::AlreadyRan { reveal: Some(withheld), .. }) if withheld.label == "Portal API key"),
        "{first:?}"
    );
}

#[laravel::test(app = app)]
async fn acting_inside_an_outer_transaction_is_refused_before_the_body(app: Application) {
    let id = parcel(&app, "open").await;
    let person = common::user(&app, "ada@example.com", "admin").await;
    let person_id = person.id;
    let (inside, retried) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let acting = panel.user(person_id).await?;
            let request = || {
                ActionRequest::targets([id.clone()])
                    .input(json!({ "scenario": "nested" }))
                    .idempotency_key("k-nested")
            };
            let inside: Arc<Mutex<Option<backroom::Result<backroom::ActionOutcome>>>> = Arc::default();
            let slot = Arc::clone(&inside);
            let acting_inside = acting.clone();
            let rolled_back = laravel::db::transaction(async move |_| {
                // Boxed: the outer transaction's future is deep enough already.
                let outcome = Box::pin(acting_inside.resource("parcels").run("rotate", request())).await;
                *slot.lock().unwrap() = Some(outcome);
                Err::<(), _>(laravel::Error::msg("roll the outer transaction back"))
            })
            .await;
            assert!(rolled_back.is_err());
            let inside = inside.lock().unwrap().take().expect("ran inside");
            let retried = acting.resource("parcels").run("rotate", request()).await;
            Ok::<_, BackroomError>((inside, retried))
        })
        .await
        .unwrap();
    match inside {
        Err(BackroomError::Conflict(message)) => {
            assert_eq!(
                message,
                "Actions that reveal a secret can't run inside a database transaction."
            );
        }
        other => panic!("expected a 409, got {other:?}"),
    }
    let response = retried.expect("the retry runs").completed().expect("completed");
    assert!(response.reveal.is_some());
    assert_eq!(calls("nested").len(), 1, "the provider was called once, by the retry");
}

#[laravel::test(app = app)]
async fn a_reveal_from_an_action_without_reveals_is_a_500_and_rolls_back(app: Application) {
    let id = parcel(&app, "open").await;
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let response = app
        .post(format!("{API}/resources/parcels/actions/leaky"))
        .token(&ada)
        .json(body(&id, "leaky", None))
        .await;
    response.assert_status(500);
    let status = app
        .scope(async move || Parcel::find(id.parse::<i64>().unwrap()).await)
        .await
        .unwrap()
        .expect("parcel")
        .status;
    assert_eq!(status, "open", "rolled back");
}

// --- Nothing keeps the value ---------------------------------------------------------------------

/// A subscriber that writes every event's and span's fields into a string.
struct Capture(Arc<Mutex<String>>);

struct Recorder(Arc<Mutex<String>>);

impl tracing::field::Visit for Recorder {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0.lock().unwrap(), "{}={value:?} ", field.name());
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        span.record(&mut Recorder(Arc::clone(&self.0)));
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        values.record(&mut Recorder(Arc::clone(&self.0)));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut Recorder(Arc::clone(&self.0)));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[laravel::test(app = app)]
async fn no_log_audit_row_or_stored_form_carries_the_value(app: Application) {
    let id = parcel(&app, "open").await;
    let person = common::user(&app, "ada@example.com", "admin").await;
    let person_id = person.id;
    let log: Arc<Mutex<String>> = Arc::default();
    let guard = tracing::subscriber::set_default(Capture(Arc::clone(&log)));
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let reply = rotate_http(&app, &ada, "parcels", body(&id, "quiet", Some("k-quiet"))).await;
    reply.assert_ok();
    let value = reply.json()["reveal"]["value"].as_str().unwrap_or_default().to_owned();
    let (stored, debug) = app
        .scope(async move || {
            let panel = backroom::panel().await?;
            let response = panel
                .user(person_id)
                .await?
                .resource("parcels")
                .run(
                    "rotate",
                    ActionRequest::targets([id.clone()])
                        .input(json!({ "scenario": "quiet-acting" }))
                        .idempotency_key("k-quiet-acting"),
                )
                .await?
                .completed()?;
            let secret = response.reveal.as_ref().expect("revealed");
            tracing::info!(secret = ?secret, "a secret in a log line");
            let value = secret.expose().to_owned();
            Ok::<_, BackroomError>((
                (serde_json::to_string(&response.stored())?, value),
                format!("{response:?}"),
            ))
        })
        .await
        .unwrap();
    drop(guard);
    let (stored, acting_value) = stored;
    assert!(
        stored.contains("\"withheld\":true") && stored.contains("Portal API key"),
        "{stored}"
    );
    let log = log.lock().unwrap().clone();
    for secret in [&value, &acting_value] {
        assert!(!log.contains(secret.as_str()), "the log holds no secret");
        assert!(!stored.contains(secret.as_str()) && !debug.contains(secret.as_str()));
    }
    let everything = stored_text(&app).await;
    assert!(!everything.contains(&value) && !everything.contains(&acting_value));
}

// --- Tokens --------------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn minting_a_token_reveals_it_once(app: Application) {
    let ada = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    let mint = |key: Option<&str>, name: &str| {
        let mut body = json!({ "name": name, "label": "new", "on_behalf_of": "user:1", "actor_kind": "agent", "roles": ["admin"] });
        if let Some(key) = key {
            body["idempotency_key"] = json!(key);
        }
        body
    };
    let minted = app
        .post(format!("{API}/tokens"))
        .token(&ada)
        .json(mint(None, "plain"))
        .await;
    minted.assert_status(201);
    assert_eq!(cache_control(&minted), "private, no-store");
    let reply = minted.json();
    assert!(reply["data"]["token"]["id"].is_string(), "{reply}");
    assert!(reply["data"].get("raw").is_none(), "{reply}");
    let value = reply["reveal"]["value"].as_str().unwrap_or_default().to_owned();
    assert!(value.starts_with("bkrm_"), "{reply}");
    assert!(reply["reveal"]["label"].is_string());
    // The value works.
    app.get(format!("{API}/schema")).token(&value).await.assert_ok();

    // With a key: once, then `already_ran`; another body under the key conflicts.
    let first = app
        .post(format!("{API}/tokens"))
        .token(&ada)
        .json(mint(Some("k-mint"), "keyed"))
        .await;
    first.assert_status(201);
    let again = app
        .post(format!("{API}/tokens"))
        .token(&ada)
        .json(mint(Some("k-mint"), "keyed"))
        .await;
    again.assert_status(409);
    let again = again.json();
    assert_eq!(again["error"]["code"], "already_ran", "{again}");
    assert_eq!(again["reveal"]["withheld"], true);
    let other = app
        .post(format!("{API}/tokens"))
        .token(&ada)
        .json(mint(Some("k-mint"), "other"))
        .await;
    other.assert_status(409);
    assert_eq!(other.json()["error"]["code"], "conflict");
    let keyed = common::count(&app, "SELECT COUNT(*) FROM backroom_tokens WHERE name = 'keyed'").await;
    assert_eq!(keyed, 1, "one token for the key");
    // An agent can't mint at all, and its refusal reserves nothing.
    let bot = common::token(&app, "agent:minter", ActorKind::Agent, &["admin"]).await;
    let before = ledger_rows(&app).await;
    app.post(format!("{API}/tokens"))
        .token(&bot)
        .json(mint(Some("k-bot"), "bot"))
        .await
        .assert_status(403);
    assert_eq!(ledger_rows(&app).await, before);
    assert!(!stored_text(&app).await.contains(&value));
}
