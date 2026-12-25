//! Who sees which approval is decided in SQL (`json_contains` over the approver roles and
//! the targets), with `can_view` as the backstop; the inbox pages in SQL and the waiting badge
//! reads only the rows its reader could decide.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common;

use backroom::approvals::{self, ApprovalFilter, ApprovalStatus, InboxQuery, InboxView};
use backroom::prelude::*;
use backroom::{Approval, PanelRuntime};
use laravel::db::Json;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

fn self_approving() -> Application {
    common::configure_with(common::panel().allow_self_approval(true).discover(module_path!())).create()
}

/// One stored request.
struct Row {
    id: String,
    kind: ActorKind,
    requester: &'static str,
    roles: &'static [&'static str],
    status: ApprovalStatus,
    target: String,
    overdue: bool,
}

fn row(id: &str, kind: ActorKind, requester: &'static str, roles: &'static [&'static str], target: &str) -> Row {
    Row {
        id: id.to_owned(),
        kind,
        requester,
        roles,
        status: ApprovalStatus::Pending,
        target: target.to_owned(),
        overdue: false,
    }
}

async fn seed(app: &Application, rows: Vec<Row>) {
    app.scope(async move || {
        let now = laravel::now().timestamp();
        for (index, row) in rows.into_iter().enumerate() {
            let age = i64::try_from(index).unwrap_or(0) + 10;
            create!(Approval {
                id: row.id.clone(),
                idempotency_key: format!("k-{}", row.id),
                request_hash: "h".to_owned(),
                resource_slug: "articles".to_owned(),
                action_name: "publish".to_owned(),
                side_effect: SideEffect::Mutating,
                target_ids: Json(vec![row.target]),
                target_etag: "e".to_owned(),
                input: json!({}),
                diff_preview: None::<Value>,
                approver_roles: Json(row.roles.iter().map(|role| (*role).to_owned()).collect::<Vec<_>>()),
                status: row.status,
                requested_by_id: row.requester.to_owned(),
                requested_by_kind: row.kind,
                requested_roles: Json(Vec::<String>::new()),
                requested_token_id: None::<String>,
                approved_by_id: None::<String>,
                decision_reason: None::<String>,
                result: None::<Value>,
                expires_at: if row.overdue {
                    now - laravel::time::SignedDuration::from_secs(1)
                } else {
                    now + laravel::time::SignedDuration::from_hours(1)
                },
                decided_at: None::<Timestamp>,
                created_at: now - laravel::time::SignedDuration::from_secs(age),
                panel: "main".to_owned(),
            })
            .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("seeded");
}

fn person(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

fn agent(id: &str) -> Actor {
    Actor::agent(id).roles(["admin", "finance"])
}

type Answer = [BTreeSet<String>; 4];

/// What the Rust rules allow `actor`: visible ids (`can_view`), the visible ones on `record`, the
/// pending unexpired visible ones, and the ones it could decide now.
async fn oracle(rt: &PanelRuntime, actor: &Actor, record: &str) -> Answer {
    let now = laravel::now().timestamp();
    let all = Approval::query().get().await.expect("all approvals");
    let visible: Vec<&Approval> = all
        .iter()
        .filter(|approval| approvals::can_view(rt, actor, approval))
        .collect();
    let pending = |approval: &Approval| approval.status == ApprovalStatus::Pending && approval.expires_at > now;
    let own = |approval: &Approval| approval.requested_by_id == actor.id && approval.requested_by_kind == actor.kind;
    let decides = |approval: &Approval| {
        actor.is_human()
            && !actor.is_read_only()
            && actor.has_any_role(&approval.approver_roles.0)
            && (rt.allows_self_approval() || !own(approval))
    };
    let pick = |keep: &dyn Fn(&Approval) -> bool| {
        visible
            .iter()
            .filter(|approval| keep(approval))
            .map(|approval| approval.id.clone())
            .collect::<BTreeSet<_>>()
    };
    [
        pick(&|_| true),
        pick(&|approval| approval.target_ids.0.iter().any(|id| id == record)),
        pick(&|approval| pending(approval)),
        pick(&|approval| pending(approval) && decides(approval)),
    ]
}

/// What the kernel answers `actor`: list, list on `record`, every Waiting page (3 at a time), and
/// the waiting count (as that many placeholder ids).
async fn answers(rt: &PanelRuntime, actor: &Actor, record: &str) -> Answer {
    let ctx = rt.context(actor.clone(), Surface::Api, "m21");
    let listed = async |resource: Option<String>, record: Option<String>| {
        approvals::list(rt, &ctx, {
            let mut approval_filter = ApprovalFilter::default();
            approval_filter.status = None;
            approval_filter.resource = resource;
            approval_filter.record = record;
            approval_filter.limit = 100;
            approval_filter
        })
        .await
        .expect("list")
        .into_iter()
        .map(|view| view.approval.id)
        .collect::<BTreeSet<_>>()
    };
    let every = listed(None, None).await;
    let on_record = listed(Some("articles".to_owned()), Some(record.to_owned())).await;
    let mut waiting = BTreeSet::new();
    for page in 1..100 {
        let found = approvals::inbox(rt, &ctx, InboxView::Waiting, {
            let mut inbox_query = InboxQuery::default();
            inbox_query.status = None;
            inbox_query.resource = None;
            inbox_query.record = None;
            inbox_query.page = page;
            inbox_query.per_page = 3;
            inbox_query
        })
        .await
        .expect("inbox");
        waiting.extend(found.data.into_iter().map(|view| view.approval.id));
        if !found.has_more {
            break;
        }
    }
    let count = approvals::waiting_count(rt, &ctx).await.expect("count");
    [
        every,
        on_record,
        waiting,
        (0..count).map(|index| format!("#{index}")).collect(),
    ]
}

async fn sql_matches_the_rust_rules(app: Application) {
    let one = common::article(&app, "One", "draft").await.id.to_string();
    let two = common::article(&app, "Two", "draft").await.id.to_string();
    let decided = |mut row: Row, status| {
        row.status = status;
        row
    };
    let mut overdue = row("p-overdue", ActorKind::Agent, "agent:bot", &["finance"], &one);
    overdue.overdue = true;
    seed(
        &app,
        vec![
            row("p-fin", ActorKind::Agent, "agent:bot", &["finance"], &one),
            row("p-legal", ActorKind::Agent, "agent:bot", &["legal"], &two),
            row("p-both", ActorKind::Agent, "agent:other", &["legal", "finance"], &one),
            row("p-own", ActorKind::Human, "user:50", &["finance"], &two),
            row("p-moderator", ActorKind::Human, "user:51", &["moderator"], &one),
            row("p-twin", ActorKind::Agent, "user:50", &["legal"], &one),
            overdue,
            decided(
                row("d-done", ActorKind::Agent, "agent:bot", &["finance"], &two),
                ApprovalStatus::Executed,
            ),
            decided(
                row("d-rejected", ActorKind::Human, "user:52", &["legal"], &one),
                ApprovalStatus::Rejected,
            ),
            decided(
                row("d-other", ActorKind::Agent, "agent:other", &["admin"], &two),
                ApprovalStatus::Expired,
            ),
        ],
    )
    .await;
    let actors = [
        person("user:1", &["admin"]),
        person("user:2", &["finance"]),
        person("user:3", &["finance", "legal"]),
        person("user:4", &[]),
        person("user:50", &["finance"]),
        person("user:5", &["moderator"]),
        agent("agent:bot"),
        agent("user:50"),
    ];
    app.scope(async move || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel");
        for actor in &actors {
            let (expected, got) = (oracle(&rt, actor, &one).await, answers(&rt, actor, &one).await);
            let who = format!("{} {:?}", actor.id, actor.kind);
            assert_eq!(got[0], expected[0], "list for {who}");
            // The record filter answers only readers of the record (the anti-probing gate); the
            // common panel's admins and moderators read articles.
            if actor.is_human() && (actor.has_role("admin") || actor.has_role("moderator")) {
                assert!(
                    !expected[1].is_empty() || actor.has_role("moderator"),
                    "a fixture on the record"
                );
                assert_eq!(got[1], expected[1], "record filter for {who}");
            } else {
                assert!(
                    got[1].is_empty() || got[1] == expected[1],
                    "record filter for {who}: {:?}",
                    got[1]
                );
            }
            assert_eq!(got[2], expected[2], "waiting for {who}");
            assert_eq!(got[3].len(), expected[3].len(), "badge for {who}: {:?}", expected[3]);
        }
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("answers");
}

#[laravel::test(app = app)]
async fn every_actor_sees_in_sql_what_the_rust_rules_allow(app: Application) {
    sql_matches_the_rust_rules(app).await;
}

#[laravel::test(app = self_approving)]
async fn with_self_approval_too(app: Application) {
    sql_matches_the_rust_rules(app).await;
}

/// Counts the `SELECT`s on `backroom_approvals` from here on.
async fn count_selects(app: &Application) -> Arc<AtomicUsize> {
    let selects = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&selects);
    app.scope(async move || {
        laravel::db::listen(move |query| {
            let sql = query.sql.to_lowercase();
            if sql.trim_start().starts_with("select") && sql.contains("backroom_approvals") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
    })
    .await;
    selects
}

async fn finance_requests(app: &Application, count: usize) {
    let target = common::article(app, "One", "draft").await.id.to_string();
    let rows = (0..count)
        .map(|index| {
            row(
                &format!("fin-{index:03}"),
                ActorKind::Agent,
                "agent:bot",
                &["finance"],
                &target,
            )
        })
        .collect();
    seed(app, rows).await;
}

async fn waiting_page(app: &Application, actor: Actor, page: u64) -> approvals::InboxPage {
    app.scope(async move || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .expect("panel");
        let ctx = rt.context(actor, Surface::Api, "m21");
        let query = {
            let mut inbox_query = InboxQuery::default();
            inbox_query.status = None;
            inbox_query.resource = None;
            inbox_query.record = None;
            inbox_query.page = page;
            inbox_query.per_page = 20;
            inbox_query
        };
        approvals::inbox(&rt, &ctx, InboxView::Waiting, query).await
    })
    .await
    .expect("inbox")
}

#[laravel::test(app = app)]
async fn an_inbox_page_is_one_query_paged_in_sql(app: Application) {
    finance_requests(&app, 250).await;
    let selects = count_selects(&app).await;
    let blind = waiting_page(&app, person("user:4", &["support"]), 3).await;
    assert!(blind.data.is_empty() && !blind.has_more);
    assert_eq!(
        selects.load(Ordering::SeqCst),
        1,
        "one query for a reader who sees none of 250"
    );
    let third = waiting_page(&app, person("user:5", &["finance"]), 3).await;
    let ids: Vec<String> = third.data.iter().map(|view| view.approval.id.clone()).collect();
    // Oldest first: the seed made `fin-249` first.
    let expected: Vec<String> = (190..210).rev().map(|index| format!("fin-{index:03}")).collect();
    assert_eq!(ids, expected);
    assert!(third.has_more);
    assert_eq!(selects.load(Ordering::SeqCst), 2, "page 3 is one query too");
    // A page past what SQL can count is empty, not an error.
    let far = waiting_page(&app, person("user:5", &["finance"]), u64::MAX).await;
    assert!(far.data.is_empty() && !far.has_more);
}

#[laravel::test(app = app)]
async fn the_badge_reads_only_rows_its_reader_could_decide(app: Application) {
    finance_requests(&app, 50).await;
    let selects = count_selects(&app).await;
    let count = async |actor: Actor| {
        app.scope(async move || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel");
            approvals::waiting_count(&rt, &rt.context(actor, Surface::Web, "m21")).await
        })
        .await
        .expect("count")
    };
    assert_eq!(count(person("user:4", &["support"])).await, 0);
    assert_eq!(selects.load(Ordering::SeqCst), 1, "one query, no rows");
    assert_eq!(count(person("user:5", &["finance"])).await, 50);
    assert_eq!(selects.load(Ordering::SeqCst), 2, "one query for 50");
    assert_eq!(count(person("user:6", &[])).await, 0);
    assert_eq!(
        selects.load(Ordering::SeqCst),
        2,
        "no query without roles (impersonating: m18b)"
    );
}

#[laravel::test(app = app)]
async fn roles_with_quotes_match_exactly(app: Application) {
    let target = common::article(&app, "One", "draft").await.id.to_string();
    seed(
        &app,
        vec![
            row("quote", ActorKind::Agent, "agent:bot", &["o'brien"], &target),
            row("dquote", ActorKind::Agent, "agent:bot", &["a\"b"], &target),
            row("plain", ActorKind::Agent, "agent:bot", &["obrien", "ab"], &target),
        ],
    )
    .await;
    let seen = app
        .scope(async move || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .expect("panel");
            let mut seen = Vec::new();
            for role in ["o'brien", "a\"b"] {
                let ctx = rt.context(person("user:9", &[role]), Surface::Api, "m21");
                let filter = {
                    let mut approval_filter = ApprovalFilter::default();
                    approval_filter.status = None;
                    approval_filter.resource = None;
                    approval_filter.record = None;
                    approval_filter.limit = 10;
                    approval_filter
                };
                let listed = approvals::list(&rt, &ctx, filter).await?;
                seen.push(listed.into_iter().map(|view| view.approval.id).collect::<Vec<_>>());
                seen.push(vec![approvals::waiting_count(&rt, &ctx).await?.to_string()]);
            }
            Ok::<_, BackroomError>(seen)
        })
        .await
        .expect("lists");
    let expected: Vec<Vec<String>> = vec![
        vec!["quote".into()],
        vec!["1".into()],
        vec!["dquote".into()],
        vec!["1".into()],
    ];
    assert_eq!(seen, expected);
}
