//! What a cursor stays bound to between pages: the tenant its actor works in and the day a relative
//! period resolved to, without depending on a key the actor can read; and where it continues once
//! rows ahead of it, its own included, are gone.

use crate::common;
use crate::m61_fixtures as fx;

use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};

#[model(table = "m61_items")]
#[derive(Admin)]
pub struct TenantItem {
    pub id: i64,
    pub label: String,
    pub rank: Option<i64>,
    pub vendor_id: i64,
}

/// Items per vendor. Agents read the label and rank, never the key.
#[backroom::resource]
impl ModelResource for TenantItem {
    fn options(o: &mut Options<Self>) {
        o.slug("tenant_items").tenant(TenantItem::vendor_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.human_only(TenantItem::id);
        f.field(TenantItem::label);
        f.field(TenantItem::rank).sortable(true);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::ALL)
    }
}

/// The vendor every person works in, as the resolver reads it on each request.
static VENDOR: AtomicI64 = AtomicI64::new(1);

async fn resolve(user_id: Value) -> laravel::Result<Option<ResolvedHuman>> {
    Ok((!user_id.is_null())
        .then(|| ResolvedHuman::new(vec!["admin".to_owned()]).claim("vendor_id", VENDOR.load(Ordering::SeqCst))))
}

fn tenant_app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("vendor_id"))
            .actor_resolver(resolve)
            .discover(module_path!()),
    )
    .create()
}

fn app() -> Application {
    common::configure_with(fx::panel()).create()
}

/// Six items for each of vendors 1 and 2, labelled by vendor and position, with a tie and a `NULL`
/// in rank.
async fn seed_vendors(app: &Application) {
    let rows = (0..12_i64)
        .map(|n| {
            let stamp: Timestamp = "2026-01-01T00:00:00Z".parse().expect("timestamp");
            Values::new()
                .set("label", format!("v{}-{}", n % 2 + 1, n / 2))
                .set("rank", (n / 2 != 3).then_some(n / 4))
                .set("vendor_id", Some(n % 2 + 1))
                .set("stamped_at", stamp)
        })
        .collect();
    app.scope(async move || common::insert_rows("m61_items", rows).await)
        .await
        .expect("seed");
}

/// An agent token for `agent:reader` working in `vendor`.
async fn agent(app: &Application, vendor: i64) -> String {
    let request = MintRequest::new(format!("vendor {vendor}"), ActorKind::Agent)
        .actor_id("agent:reader")
        .roles(["bot"])
        .claims(backroom::claims::Claims::from_json(&json!({ "vendor_id": vendor })).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

async fn send(app: &Application, token: &str, url: &str) -> laravel::testing::TestResponse {
    app.get(format!("{}{url}", fx::API)).token(token).await
}

fn labels(reply: &Value) -> Vec<String> {
    reply["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            assert!(row.get("id").is_none(), "the key is projected away: {row}");
            row["label"].as_str().expect("a label").to_owned()
        })
        .collect()
}

/// The same person's cursor from one tenant is refused once they work in another, where the list
/// holds other rows.
#[laravel::test(app = tenant_app)]
async fn switching_tenant_ends_the_cursor(app: Application) {
    seed_vendors(&app).await;
    let token = fx::admin(&app).await;
    let base = "/resources/tenant_items?count=false&sort=rank&per_page=2";
    let first = fx::get(&app, &token, base).await;
    assert!(
        labels_of(&first).iter().all(|label| label.starts_with("v1-")),
        "{first}"
    );
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    send(&app, &token, &format!("{base}&cursor={cursor}")).await.assert_ok();
    VENDOR.store(2, Ordering::SeqCst);
    let moved = fx::get(&app, &token, base).await;
    assert!(
        labels_of(&moved).iter().all(|label| label.starts_with("v2-")),
        "{moved}"
    );
    fx::refused(
        &send(&app, &token, &format!("{base}&cursor={cursor}")).await,
        fx::INVALID,
    );
}

fn labels_of(reply: &Value) -> Vec<&str> {
    reply["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["label"].as_str().expect("a label"))
        .collect()
}

/// An actor who can't read the key still pages by cursor through the whole list, page for page as
/// by offset, by the key and by a column with ties and a `NULL`.
#[laravel::test(app = tenant_app)]
async fn an_unreadable_key_still_chains(app: Application) {
    seed_vendors(&app).await;
    let token = agent(&app, 1).await;
    for sort in ["", "&sort=rank", "&sort=-rank"] {
        let base = format!("/resources/tenant_items?count=false&per_page=2{sort}");
        let mut url = base.clone();
        for page in 1..=3 {
            let reply = send(&app, &token, &url).await;
            reply.assert_ok();
            let reply = reply.json();
            let offset = send(&app, &token, &format!("{base}&page={page}")).await.json();
            assert_eq!(labels(&reply), labels(&offset), "{sort} page {page}");
            assert_eq!(reply["page"], page, "{reply}");
            match reply["next_cursor"].as_str() {
                Some(cursor) => url = format!("{base}&cursor={cursor}"),
                None => assert_eq!(page, 3, "{sort}: {reply}"),
            }
        }
    }
}

/// A cursor minted under `within=today` is refused once the panel's clock passes midnight: the
/// period resolved to another day.
#[laravel::test(app = app)]
async fn midnight_ends_a_relative_period_cursor(app: Application) {
    fx::seed(&app).await;
    app.travel_to("2026-01-01T12:00:00Z".parse::<Timestamp>().expect("time"));
    let token = fx::admin(&app).await;
    let base = "/resources/shaped_items?count=false&sort=rank&per_page=2&filter[stamped_at][within]=today";
    let first = fx::get(&app, &token, base).await;
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    send(&app, &token, &format!("{base}&cursor={cursor}")).await.assert_ok();
    app.travel_to("2026-01-02T12:00:00Z".parse::<Timestamp>().expect("time"));
    fx::refused(
        &send(&app, &token, &format!("{base}&cursor={cursor}")).await,
        fx::INVALID,
    );
}

/// Rows deleted ahead of the reader, the cursor's own row among them, leave no gap and no
/// duplicate: the next page starts after where that row sorted.
#[laravel::test(app = app)]
async fn rows_deleted_ahead_dont_shift_the_next_page(app: Application) {
    let token = fx::admin(&app).await;
    for sort in ["rank", "-rank", "stamped_at", "id"] {
        exec(&app, "DELETE FROM m61_items".to_owned()).await;
        fx::seed(&app).await;
        let base = format!("count=false&sort={sort}&per_page=3");
        let whole = fx::whole(&app, &token, "items", &format!("count=false&sort={sort}")).await;
        let first = fx::get(&app, &token, &format!("/resources/items?{base}")).await;
        assert_eq!(fx::ids(&first), whole[..3], "{sort}");
        let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
        // The cursor's own row and the first row after it.
        exec(
            &app,
            format!("DELETE FROM m61_items WHERE id IN ({}, {})", whole[2], whole[3]),
        )
        .await;
        let next = fx::ids(&fx::get(&app, &token, &format!("/resources/items?{base}&cursor={cursor}")).await);
        assert_eq!(next, whole[4..7], "{sort}");
        let shifted = fx::ids(&fx::get(&app, &token, &format!("/resources/items?{base}&page=2")).await);
        assert_ne!(shifted, next, "{sort}: offset paging skips a row here");
    }
}

async fn exec(app: &Application, sql: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("statement");
}
