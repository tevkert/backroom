//! Approval notices. A request writes one notice to its approver roles (coalesced per
//! requester, action, roles and clock hour); each way a request ends writes one notice to a human
//! requester, from the update that won. The app's `on_approval` hook hears each event after its
//! commit, and its failures never fail the request.

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use crate::common;

use backroom::approvals::{self, ActionRequest, ApprovalStatus};
use backroom::prelude::*;
use backroom::runs::{Run, RunStatus};
use backroom::{Approval, ApprovalEvent, ApprovalEventKind, BackroomPanel, QueueSpec};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- The hook ---------------------------------------------------------------------------------

/// Every event the hook heard (tests run concurrently: each reads its own approvals' events).
static EVENTS: LazyLock<Mutex<Vec<ApprovalEvent>>> = LazyLock::new(Mutex::default);

/// Requesters whose events make the hook fail or panic.
const FAILS: &str = "user:hook-fails";
const PANICS: &str = "user:hook-panics";
/// A hook that panics while building its future, before awaiting anything.
const PANICS_EARLY: &str = "user:hook-panics-early";

async fn hook(event: ApprovalEvent) -> laravel::Result<()> {
    let requester = event.requester_id.clone();
    EVENTS.lock().unwrap().push(event);
    match requester.as_str() {
        FAILS => Err(laravel::Error::msg("the mail server is down")),
        PANICS => panic!("the hook panicked"),
        _ => Ok(()),
    }
}

/// The events of approval `id`, once `count` arrived (the hook runs on its own task).
async fn events(id: &str, count: usize) -> Vec<ApprovalEvent> {
    for _ in 0..200 {
        let found: Vec<ApprovalEvent> = EVENTS
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.approval_id == id)
            .cloned()
            .collect();
        if found.len() >= count {
            // A beat longer, so an extra event would show.
            tokio::time::sleep(Duration::from_millis(20)).await;
            return EVENTS
                .lock()
                .unwrap()
                .iter()
                .filter(|event| event.approval_id == id)
                .cloned()
                .collect();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("approval {id}: fewer than {count} events");
}

fn kinds(events: &[ApprovalEvent]) -> Vec<ApprovalEventKind> {
    events.iter().map(|event| event.kind).collect()
}

// --- Fixtures ---------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Runs,
    Fails,
    Queued,
}

/// An action of `notes` that waits for `approvers`.
struct NoteAction {
    name: &'static str,
    label: &'static str,
    approvers: &'static [&'static str],
    mode: Mode,
}

impl Action for NoteAction {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        self.label
    }
    fn description(&self) -> &'static str {
        "Waits for approval."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::Required {
            approver_roles: self.approvers.iter().map(|role| (*role).to_owned()).collect(),
            ttl_seconds: 3600,
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["editor"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        (self.mode == Mode::Queued).then(QueueSpec::new)
    }
    fn run<'a>(
        &'a self,
        _ctx: &'a AdminContext,
        _ids: Vec<String>,
        _input: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        let mode = self.mode;
        Box::pin(async move {
            match mode {
                Mode::Fails => Err(BackroomError::Conflict("the external system refused".into())),
                Mode::Runs | Mode::Queued => Ok(ActionResponse::message("Done.")),
            }
        })
    }
}

struct Notes {
    store: ModelStore<common::Article>,
    label: &'static str,
    long: &'static str,
}

impl Notes {
    fn new() -> Self {
        Self {
            store: ModelStore::read_only(common::article_fields()),
            label: "Notes",
            long: Box::leak("Long action label ".repeat(12).into_boxed_str()),
        }
    }
}

impl Resource for Notes {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> &'static str {
        "Note"
    }
    fn plural_label(&self) -> &'static str {
        self.label
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        let action = |name, label, approvers, mode| {
            erase_action(NoteAction {
                name,
                label,
                approvers,
                mode,
            })
        };
        vec![
            action("ship", "Ship", &["approver"], Mode::Runs),
            action("ship_legal", "Ship", &["legal", "approver"], Mode::Runs),
            action("fail", "Break", &["approver"], Mode::Fails),
            action("later", "Ship later", &["approver"], Mode::Queued),
            action("long", self.long, &["approver"], Mode::Runs),
            action("wide", "Wide", &["approver", WIDE_ROLE], Mode::Runs),
        ]
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

/// A role longer than a recipient row holds (129 characters).
const WIDE_ROLE: &str = "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww";

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .resource(Notes::new())
        .on_approval(|event: ApprovalEvent| {
            if event.requester_id == PANICS_EARLY {
                EVENTS.lock().unwrap().push(event);
                panic!("the hook panicked before its future");
            }
            hook(event)
        })
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

struct People {
    editor: String,
    approver: String,
    target: String,
}

/// An editor (`user:<n>`), an approver, and an article, at 12:10.
async fn people(app: &Application, editor: &str) -> People {
    app.travel_to(at("2026-03-20T12:10:00Z"));
    let target = common::article(app, "Secret launch plan", "draft").await.id.to_string();
    People {
        editor: common::token(app, editor, ActorKind::Human, &["editor"]).await,
        approver: common::token(app, "user:8101", ActorKind::Human, &["approver"]).await,
        target,
    }
}

async fn request(app: &Application, token: &str, action: &str, target: &str) -> String {
    let response = app
        .post(format!("{API}/resources/notes/actions/{action}"))
        .token(token)
        .json(json!({ "target_ids": [target], "input": {} }))
        .await;
    response.assert_status(202);
    response.json()["approval_id"].as_str().expect("an approval").to_owned()
}

async fn approve(app: &Application, token: &str, id: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{id}/approve"))
        .token(token)
        .json(json!({}))
        .await
}

async fn notices(app: &Application, token: &str) -> Vec<Value> {
    let response = app.get(format!("{API}/notifications?limit=50")).token(token).await;
    response.assert_ok();
    response.json()["data"].as_array().cloned().unwrap_or_default()
}

async fn unread(app: &Application, token: &str) -> Value {
    app.get(format!("{API}/inbox")).token(token).await.json()["notifications_unread"].clone()
}

fn key_of(notice: &Value) -> &str {
    notice["title_i18n"][0]["key"].as_str().unwrap_or_default()
}

async fn rows(app: &Application, sql: &'static str) -> i64 {
    common::count(app, sql).await
}

// --- Request notices --------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_request_writes_one_notice_to_its_approver_roles(app: Application) {
    let p = people(&app, "user:8001").await;
    let outsider = common::token(&app, "user:8102", ActorKind::Human, &["outsider"]).await;
    let id = request(&app, &p.editor, "ship", &p.target).await;
    let seen = notices(&app, &p.approver).await;
    assert_eq!(seen.len(), 1, "{seen:?}");
    let notice = &seen[0];
    assert_eq!(notice["title"], "Ship on Notes is waiting for approval");
    // Keyed, as run notices are: the SPA renders the clause in the reader's language.
    assert_eq!(
        notice["title_i18n"],
        json!([{ "key": "notice.kernel.approval_requested", "params": { "action": { "app": "Ship" }, "resource": { "app": "Notes" } } }])
    );
    assert_eq!(notice["tone"], "warning");
    assert_eq!(notice["link"]["spa"], "/approvals", "the Waiting view, not one request");
    assert_eq!(notice["approval_id"], Value::Null, "a request notice names no approval");
    assert!(!notice.to_string().contains("Secret launch plan"), "no record title");
    assert!(notices(&app, &outsider).await.is_empty(), "only the approver roles");
    assert!(notices(&app, &p.editor).await.is_empty(), "nor the requester");
    let heard = events(&id, 1).await;
    assert_eq!(kinds(&heard), [ApprovalEventKind::Requested]);
    assert!(!heard[0].coalesced);
    assert_eq!(heard[0].approver_roles, ["approver"]);
    assert_eq!(heard[0].action_label, "Ship");
    assert_eq!(
        (heard[0].requester_kind, heard[0].requester_id.as_str()),
        (ActorKind::Human, "user:8001")
    );
}

#[laravel::test(app = app)]
async fn requests_coalesce_per_requester_action_roles_and_hour(app: Application) {
    let p = people(&app, "user:8002").await;
    let other = common::article(&app, "Other", "draft").await.id.to_string();
    request(&app, &p.editor, "ship", &p.target).await;
    let again = request(&app, &p.editor, "ship", &other).await;
    assert_eq!(notices(&app, &p.approver).await.len(), 1, "the same hour writes none");
    assert!(events(&again, 1).await[0].coalesced, "the hook hears it coalesced");
    request(&app, &p.editor, "ship_legal", &p.target).await;
    assert_eq!(
        notices(&app, &p.approver).await.len(),
        2,
        "other approver roles write one"
    );
    app.travel_to(at("2026-03-20T13:10:00Z"));
    let next = request(&app, &p.editor, "ship", &p.target).await;
    assert_eq!(notices(&app, &p.approver).await.len(), 3, "the next hour writes one");
    assert!(!events(&next, 1).await[0].coalesced);
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_notifications WHERE dedupe_key IS NOT NULL"
        )
        .await,
        3
    );
}

#[laravel::test(app = app)]
async fn a_role_too_long_for_a_recipient_row_still_requests(app: Application) {
    let p = people(&app, "user:8003").await;
    let id = request(&app, &p.editor, "wide", &p.target).await;
    assert_eq!(
        notices(&app, &p.approver).await.len(),
        1,
        "the role that fits gets the notice"
    );
    assert_eq!(
        rows(&app, "SELECT COUNT(*) FROM backroom_notification_recipients").await,
        1,
        "no row for the long role"
    );
    assert_eq!(events(&id, 1).await[0].approver_roles.len(), 2, "the hook names it");
}

// --- Decision notices -------------------------------------------------------------------------

/// The requester's decision notices: `(clause key, tone, approval_id)`.
async fn decisions(app: &Application, token: &str) -> Vec<(String, String, Value)> {
    notices(app, token)
        .await
        .iter()
        .map(|notice| {
            (
                key_of(notice).to_owned(),
                notice["tone"].as_str().unwrap_or_default().to_owned(),
                notice["approval_id"].clone(),
            )
        })
        .collect()
}

#[laravel::test(app = app)]
async fn each_ending_writes_one_notice_to_a_human_requester(app: Application) {
    let p = people(&app, "user:8004").await;
    let mut expected = Vec::new();
    let mut expect = |key: &str, tone: &str, id: &str| {
        expected.insert(0, (format!("notice.kernel.approval_{key}"), tone.to_owned(), json!(id)));
    };

    let executed = request(&app, &p.editor, "ship", &p.target).await;
    approve(&app, &p.approver, &executed).await.assert_ok();
    expect("executed", "positive", &executed);

    let rejected = request(&app, &p.editor, "ship", &p.target).await;
    app.post(format!("{API}/approvals/{rejected}/reject"))
        .token(&p.approver)
        .json(json!({ "reason": "not now" }))
        .await
        .assert_ok();
    expect("rejected", "warning", &rejected);

    let failed = request(&app, &p.editor, "fail", &p.target).await;
    approve(&app, &p.approver, &failed).await.assert_status(409);
    expect("failed", "critical", &failed);

    let stale = request(&app, &p.editor, "ship", &p.target).await;
    common::count(&app, "UPDATE articles SET title = 'Changed' WHERE id > 0").await;
    approve(&app, &p.approver, &stale).await.assert_status(409);
    expect("stale", "warning", &stale);

    let queued = request(&app, &p.editor, "later", &p.target).await;
    approve(&app, &p.approver, &queued).await.assert_ok();
    expect("approved", "positive", &queued);

    let expired = request(&app, &p.editor, "ship", &p.target).await;
    app.travel_to(at("2026-03-20T14:00:00Z"));
    let swept = app.scope(approvals::expire_overdue).await.expect("swept");
    assert_eq!(swept, 1);
    expect("expired", "neutral", &expired);

    app.travel_to(at("2026-03-20T14:05:00Z"));
    let denied = request(&app, &p.editor, "ship", &p.target).await;
    common::register_token_user_in(&app, "user:8004", &["viewer"]).await;
    approve(&app, &p.approver, &denied).await.assert_status(403);
    expect("denied", "critical", &denied);

    let found: Vec<_> = decisions(&app, &p.editor)
        .await
        .into_iter()
        .filter(|(key, ..)| key != "notice.kernel.run_finished")
        .collect();
    assert_eq!(found, expected);
    for (id, kind) in [
        (&executed, ApprovalEventKind::Executed),
        (&rejected, ApprovalEventKind::Rejected),
        (&failed, ApprovalEventKind::Failed),
        (&stale, ApprovalEventKind::Stale),
        (&queued, ApprovalEventKind::Approved),
        (&expired, ApprovalEventKind::Expired),
        (&denied, ApprovalEventKind::Denied),
    ] {
        assert_eq!(
            kinds(&events(id, 2).await),
            [ApprovalEventKind::Requested, kind],
            "{id}"
        );
    }
}

#[laravel::test(app = app)]
async fn an_agent_requester_gets_no_notice_but_the_hook_hears_it(app: Application) {
    let p = people(&app, "user:8005").await;
    let agent = common::token(&app, "agent:notes", ActorKind::Agent, &["editor"]).await;
    let id = request(&app, &agent, "ship", &p.target).await;
    approve(&app, &p.approver, &id).await.assert_ok();
    assert_eq!(
        rows(
            &app,
            "SELECT COUNT(*) FROM backroom_notification_recipients WHERE kind = 'user'"
        )
        .await,
        0
    );
    assert_eq!(
        kinds(&events(&id, 2).await),
        [ApprovalEventKind::Requested, ApprovalEventKind::Executed]
    );
}

// --- Read time --------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn read_time_hides_what_the_reader_can_no_longer_see(app: Application) {
    let p = people(&app, "user:8006").await;
    let id = request(&app, &p.editor, "ship", &p.target).await;
    assert_eq!(unread(&app, &p.approver).await, 1);
    // The approver loses the role: the request notice leaves the list and the count together.
    common::register_token_user_in(&app, "user:8101", &["outsider"]).await;
    assert!(notices(&app, &p.approver).await.is_empty());
    assert_eq!(unread(&app, &p.approver).await, 0);
    // A decision notice of a pruned approval shows without its approval.
    common::register_token_user_in(&app, "user:8101", &["approver"]).await;
    app.post(format!("{API}/approvals/{id}/reject"))
        .token(&p.approver)
        .json(json!({}))
        .await
        .assert_ok();
    assert_eq!(decisions(&app, &p.editor).await[0].2, json!(id));
    app.scope(async move || Approval::query().filter(Approval::id.eq(&id)).delete().await)
        .await
        .expect("pruned");
    assert_eq!(decisions(&app, &p.editor).await[0].2, Value::Null);
}

// --- Rollback and hook isolation --------------------------------------------------------------

#[laravel::test(app = app)]
async fn a_rolled_back_request_leaves_no_notice_and_no_event(app: Application) {
    let p = people(&app, "user:8007").await;
    let target = p.target.clone();
    let made = app
        .scope(async move || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel");
            let ctx = rt.context(Actor::human("user:8007").roles(["editor"]), Surface::Api, "m21");
            let made = std::sync::Arc::new(Mutex::new(None));
            let slot = std::sync::Arc::clone(&made);
            let rolled_back = laravel::db::transaction(async move |_| {
                let request = ActionRequest::targets([target]);
                let outcome = Box::pin(approvals::run_action(&rt, &ctx, "notes", "ship", request)).await;
                *slot.lock().unwrap() = Some(outcome);
                Err::<(), _>(laravel::Error::msg("roll the outer transaction back"))
            })
            .await;
            assert!(rolled_back.is_err());
            let outcome = made.lock().unwrap().take().expect("ran");
            Ok::<_, BackroomError>(outcome)
        })
        .await
        .expect("scope");
    let Ok(backroom::ActionOutcome::PendingApproval(receipt)) = made else {
        panic!("a pending approval inside: {made:?}");
    };
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_approvals").await, 0);
    assert_eq!(rows(&app, "SELECT COUNT(*) FROM backroom_notifications").await, 0);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        EVENTS
            .lock()
            .unwrap()
            .iter()
            .all(|event| event.approval_id != receipt.approval_id),
        "no event for a rolled-back request"
    );
    drop(p);
}

#[laravel::test(app = app)]
async fn a_failing_or_panicking_hook_never_fails_the_request(app: Application) {
    let p = people(&app, "user:8008").await;
    for requester in [FAILS, PANICS, PANICS_EARLY] {
        let editor = common::token(&app, requester, ActorKind::Human, &["editor"]).await;
        let id = request(&app, &editor, "later", &p.target).await;
        let approved = approve(&app, &p.approver, &id).await;
        approved.assert_ok();
        let run_id = approved.json()["data"]["run_id"].as_str().expect("a run").to_owned();
        let run = app
            .scope(async move || Run::query().filter(Run::id.eq(&run_id)).first().await)
            .await
            .expect("run")
            .expect("the run was dispatched");
        assert_eq!(run.status, RunStatus::Succeeded, "{requester}: the run still ran");
        assert_eq!(
            kinds(&events(&id, 2).await),
            [ApprovalEventKind::Requested, ApprovalEventKind::Approved]
        );
    }
}

// --- Bounds -----------------------------------------------------------------------------------

#[laravel::test(app = app)]
async fn long_ids_and_labels_request_and_decide(app: Application) {
    let requester = format!("user:{}", "r".repeat(123));
    assert_eq!(requester.len(), 128);
    let p = people(&app, &requester).await;
    let id = request(&app, &p.editor, "long", &p.target).await;
    approve(&app, &p.approver, &id).await.assert_ok();
    let title = notices(&app, &p.approver).await[0]["title"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(title.starts_with("Long action label Long"), "{title}");
    assert!(
        title.chars().count() <= 60 + " on Notes is waiting for approval".len(),
        "{title}"
    );
    assert_eq!(decisions(&app, &p.editor).await.len(), 1);
    let stored = app
        .scope(async move || approvals::find(&id).await)
        .await
        .expect("found")
        .expect("there");
    assert_eq!(stored.status, ApprovalStatus::Executed);
}

// --- Races (committing, on a scratch database) ------------------------------------------------

fn on_scratch() -> Application {
    common::configure_on(panel(), &common::scratch().leave()).create()
}

fn approve_race() -> Application {
    on_scratch()
}

fn reject_race() -> Application {
    on_scratch()
}

/// A decision racing the sweep past the deadline: one ends the request `expired`, and the
/// requester gets exactly one notice saying so, and the hook one event.
async fn races_the_sweep(app: Application, reject: bool) {
    crate::skip_on!(
        Sqlite,
        "SQLite serializes writers: the loser answers 503 busy, not a race"
    );
    app.command("migrate").await.assert_successful();
    let p = people(&app, "user:8201").await;
    let id = request(&app, &p.editor, "ship", &p.target).await;
    app.travel_to(at("2026-03-20T14:00:00Z"));
    let path = if reject { "reject" } else { "approve" };
    let decide = app
        .post(format!("{API}/approvals/{id}/{path}"))
        .token(&p.approver)
        .json(json!({}));
    let (decided, swept) = tokio::join!(decide, app.scope(approvals::expire_overdue));
    decided.assert_status(410);
    assert!(swept.expect("swept") <= 1);
    let found = decisions(&app, &p.editor).await;
    assert_eq!(
        found,
        [(
            "notice.kernel.approval_expired".to_owned(),
            "neutral".to_owned(),
            json!(id)
        )]
    );
    assert_eq!(
        kinds(&events(&id, 2).await),
        [ApprovalEventKind::Requested, ApprovalEventKind::Expired]
    );
}

#[laravel::test(app = approve_race)]
async fn an_approval_racing_the_sweep_ends_with_one_notice(app: Application) {
    races_the_sweep(app, false).await;
}

#[laravel::test(app = reject_race)]
async fn a_rejection_racing_the_sweep_ends_with_one_notice(app: Application) {
    races_the_sweep(app, true).await;
}
