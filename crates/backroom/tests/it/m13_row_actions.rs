//! A Deleted list's `row_actions` are decided in the contexts a
//! run uses (the action authorized with no trash mode, `Get` in `Trashed::Only`), so a policy that
//! reads the trash mode never makes the menu disagree with the run; and a full page costs no query
//! per row: none when `Get` ∩ the built-in's scope is unrestricted, one batched query per built-in
//! when it is scoped.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::token;
use backroom::prelude::*;
use backroom::security::enforce::{self, ListRequest};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m13_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub number: String,
    pub status: String,
    pub vendor_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        f.field(Order::id);
        f.field(Order::number);
        f.field(Order::status);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["ctxy"], Ops::LIST | Ops::GET | Ops::RESTORE)
            .allow(["lister"], Ops::LIST | Ops::RESTORE)
            .allow(["scoped"], Ops::LIST | Ops::GET)
            .scope(
                ["scoped"],
                Ops::RESTORE | Ops::FORCE_DELETE,
                field(Order::status).eq("pending"),
            )
    }

    /// `ctxy` may read a record by key only when the read isn't a mixed live-and-trash read: a
    /// rule on the trash mode, which a run (reading targets in `Only`) and the menu must agree on.
    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        Ok(
            if op == Op::Get && ctx.actor.roles.iter().any(|role| role == "ctxy") && ctx.trashed() == Trashed::With {
                Access::Deny
            } else {
                decided
            },
        )
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!())).create()
}

const API: &str = "/api/admin/v2";

async fn seed(app: &Application, count: usize) -> Vec<String> {
    let admin = token(app, "user:1", ActorKind::Human, &["admin"]).await;
    let mut ids = Vec::new();
    for index in 0..count {
        let status = if index % 2 == 0 { "pending" } else { "shipped" };
        let created = app
            .post(format!("{API}/resources/orders"))
            .token(&admin)
            .json(json!({ "number": format!("N-{index:03}"), "status": status }))
            .await;
        created.assert_status(201);
        let id = created.json()["data"]["id"].to_string();
        app.delete(format!("{API}/resources/orders/records/{id}"))
            .token(&admin)
            .await
            .assert_status(204);
        ids.push(id);
    }
    ids
}

fn actor(id: &str, roles: &[&str]) -> Actor {
    Actor::human(id).roles(roles.iter().copied())
}

/// The SQL statements one Deleted page of `per_page` rows costs `roles`, and its `row_actions`.
async fn deleted_page(
    app: &Application,
    roles: &'static [&'static str],
    per_page: u64,
) -> (usize, enforce::RowActions) {
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let queries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&queries);
    let page = app
        .scope(async move || {
            laravel::db::listen(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            let ctx = runtime.context(actor("user:count", roles), Surface::Api, "t");
            let request = {
                let mut list_request = ListRequest::default();
                list_request.per_page = Some(per_page);
                list_request.count = Some(false);
                list_request.trashed = Some(Trashed::Only);
                list_request
            };
            enforce::list(&runtime, &ctx, "orders", request).await
        })
        .await
        .expect("listed");
    (queries.load(Ordering::SeqCst), page.row_actions.unwrap_or_default())
}

#[laravel::test(app = app)]
async fn a_full_deleted_page_costs_no_query_per_row(app: Application) {
    seed(&app, 30).await;
    // No `Get`: the page is listed, its rows offer nothing, and no row is read again.
    let (bare, offered) = deleted_page(&app, &["lister"], 30).await;
    assert_eq!(offered.len(), 30);
    assert!(
        offered.values().all(std::collections::BTreeMap::is_empty),
        "{offered:?}"
    );

    // Unrestricted `Get` and built-ins: every row offers both, at no query beyond the page's.
    let (admin, offered) = deleted_page(&app, &["admin"], 30).await;
    assert_eq!(admin, bare, "no query for unrestricted built-ins");
    let both = |names: &std::collections::BTreeMap<String, Option<String>>| {
        names.len() == 2 && names.get("@restore") == Some(&None) && names.get("@force_delete") == Some(&None)
    };
    assert!(offered.values().all(both), "{offered:?}");
    let (one, _) = deleted_page(&app, &["admin"], 1).await;
    assert_eq!(one, admin, "the same for one row and thirty");

    // Scoped built-ins: one batched query each, whatever the page size.
    let (scoped, offered) = deleted_page(&app, &["scoped"], 30).await;
    let (scoped_one, _) = deleted_page(&app, &["scoped"], 1).await;
    assert_eq!(scoped, scoped_one, "independent of the page size");
    assert!(scoped <= bare + 2, "at most one query per built-in: {scoped} vs {bare}");
    let pending = offered.values().filter(|names| !names.is_empty()).count();
    assert_eq!(pending, 15, "only the pending orders: {offered:?}");
    assert!(
        offered.values().all(|names| names.is_empty() || both(names)),
        "{offered:?}"
    );
}

#[laravel::test(app = app)]
async fn the_menu_and_the_run_read_the_trash_mode_alike(app: Application) {
    let ids = seed(&app, 1).await;
    let ctxy = token(&app, "user:ctxy", ActorKind::Human, &["ctxy"]).await;
    // `trashed=with`: the list reads with live and trashed rows; the run reads its target in `Only`.
    let listed = app
        .get(format!("{API}/resources/orders?trashed=with"))
        .token(&ctxy)
        .await;
    listed.assert_ok();
    let offered = listed.json()["row_actions"][&ids[0]].clone();
    assert_eq!(offered, json!({ "@restore": null }), "{}", listed.text());
    app.post(format!("{API}/resources/orders/actions/@restore"))
        .token(&ctxy)
        .json(json!({ "target_ids": [ids[0]] }))
        .await
        .assert_ok();
}
