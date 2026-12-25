//! Latest-child panels, and projecting relation payloads in audit reads.
//!
//! - Latest-child panels: `o.related(fk).latest(col)` publishes a `kind: "latest"` related entry with a
//!   parent-key `query_template`; filled in, the template is exactly `{child}_list` for the same
//!   viewer, on the API and MCP. A viewer who can't sort the child by `col` gets no panel. Boot
//!   refuses a `.latest` or `.columns` of another model, more than 6 columns, and duplicate keys.
//! - Audit payloads: `relation.attached` / `relation.detached` rows store `{ relation, ids }` (only
//!   `{ relation }` for a `.redact()` field or a denial). `audit::list` projects them per viewer:
//!   hidden keys drop with no count, and a row with nothing left reads "Changed related items you
//!   can't see", in every page of `/audit`, MCP `audit_list` and record Activity, with an admin's
//!   `total` and page sizes.
//!
//! The CLI is a client of the Bearer API: the bodies asserted here with tokens are the ones it
//! prints.

use crate::common;

use std::cell::Cell;

use backroom::audit::{self, AuditEntry, Outcome};
use backroom::prelude::*;
use laravel::db::Values;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

// --- Latest-child fixtures --------------------------------------------------------------------------

/// Which latest-panel declaration `Shop::options` makes (boot cases; each test runs on its own
/// current-thread runtime).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    LatestOtherModel,
    ColumnsOtherModel,
    TooManyColumns,
    DuplicateLatest,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

#[model(table = "m16_shops")]
#[derive(Admin)]
pub struct Shop {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Shop {
    fn options(o: &mut Options<Self>) {
        // The sales tab, with declared columns.
        o.related(Sale::shop_id).columns((Sale::placed_at, Sale::total));
        match CASE.get() {
            Case::Valid => {
                o.related(Sale::shop_id).latest(Sale::placed_at).label("Latest sale");
            }
            Case::LatestOtherModel => {
                o.related(Sale::shop_id).latest(Shop::name);
            }
            Case::ColumnsOtherModel => {
                o.related(Sale::shop_id).latest(Sale::placed_at).columns(Shop::name);
            }
            Case::TooManyColumns => {
                o.related(Sale::shop_id).latest(Sale::placed_at).columns((
                    Sale::id,
                    Sale::shop_id,
                    Sale::placed_at,
                    Sale::total,
                    Sale::tenant_id,
                    Sale::note,
                    Sale::code,
                ));
            }
            Case::DuplicateLatest => {
                o.related(Sale::shop_id).latest(Sale::placed_at);
                o.related(Sale::shop_id).latest(Sale::total);
            }
        }
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Shop::id);
        f.field(Shop::name);
    }

    fn policy() -> Policy<Self> {
        Policy::none()
            .allow(["admin"], Ops::ALL)
            .allow(["clerk", "nosort"], Ops::READ)
    }
}

/// A sale of a shop and a tenant: `clerk` sees tenant 1 only; `nosort` can't read `placed_at`.
#[model(table = "m16_sales")]
#[derive(Admin)]
pub struct Sale {
    pub id: i64,
    pub shop_id: i64,
    pub placed_at: Timestamp,
    pub total: i64,
    pub tenant_id: i64,
    pub note: String,
    pub code: String,
    #[belongs_to]
    pub shop: BelongsTo<Shop>,
}

#[backroom::resource]
impl ModelResource for Sale {
    fn fields(f: &mut Fields<Self>) {
        f.field(Sale::id);
        f.field(Sale::shop_id);
        f.field(Sale::placed_at).sortable(true).read_roles(["admin", "clerk"]);
        f.field(Sale::total);
        f.field(Sale::tenant_id);
        f.field(Sale::note);
        f.field(Sale::code);
    }

    fn policy() -> Policy<Self> {
        Policy::none()
            .allow(["admin"], Ops::ALL)
            .scope(["clerk"], Ops::READ, field(Sale::tenant_id).eq(1))
            .allow(["nosort"], Ops::READ)
    }
}

// --- Audit projection fixtures ----------------------------------------------------------------------

/// A bin of a tenant, with things and (redacted in audit) secrets. Every role here is a panel admin
/// role, so each may read the audit log; their resource access differs.
#[model(table = "m16_bins")]
#[derive(Admin)]
pub struct Bin {
    pub id: i64,
    pub name: String,
    pub tenant_id: i64,
    #[belongs_to_many(table = "bin_thing")]
    pub things: BelongsToMany<Thing>,
    #[belongs_to_many(table = "bin_secret")]
    pub secrets: BelongsToMany<Thing>,
}

#[backroom::resource]
impl ModelResource for Bin {
    fn fields(f: &mut Fields<Self>) {
        f.field(Bin::id);
        f.field(Bin::name);
        f.field(Bin::tenant_id);
        f.many(Bin::things).read_roles(["admin", "auditor", "keyonly"]);
        f.many(Bin::secrets).redact();
    }

    fn policy() -> Policy<Self> {
        Policy::none().allow(["admin", "keyonly", "nofield"], Ops::ALL).scope(
            ["auditor"],
            Ops::READ,
            field(Bin::tenant_id).eq(1),
        )
    }
}

/// A thing of a tenant: `auditor` lists tenant 1 only; `keyonly` can't read names.
#[model(table = "m16_things")]
#[derive(Admin)]
pub struct Thing {
    pub id: i64,
    pub name: String,
    pub tenant_id: i64,
}

#[backroom::resource]
impl ModelResource for Thing {
    fn fields(f: &mut Fields<Self>) {
        f.field(Thing::id);
        f.field(Thing::name).read_roles(["admin", "auditor", "nofield"]);
        f.field(Thing::tenant_id);
    }

    fn policy() -> Policy<Self> {
        Policy::none().allow(["admin", "keyonly", "nofield"], Ops::ALL).scope(
            ["auditor"],
            Ops::READ,
            field(Thing::tenant_id).eq(1),
        )
    }
}

const ADMIN_ROLES: [&str; 4] = ["admin", "auditor", "keyonly", "nofield"];

fn panel() -> BackroomPanel {
    BackroomPanel::new("m16-latest-audit")
        .admin_roles(ADMIN_ROLES)
        .discover(module_path!())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

async fn insert(table: &str, rows: Vec<Values>) {
    crate::common::insert_rows(table, rows).await.expect("insert");
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

/// Shops 1 and 2. Sales of shop 1: 1 (tenant 1, Jan), 2 (tenant 2, Mar), 3 (tenant 1, Feb); of
/// shop 2: 4 (tenant 1, Jan). Bins 1 (tenant 1) and 2 (tenant 2); things 1 alpha, 2 beta
/// (tenant 1), 3 gamma, 4 delta (tenant 2).
async fn seed(app: &Application) {
    app.scope(async || {
        insert(
            "m16_shops",
            vec![
                Values::new().set("name", "North".to_owned()),
                Values::new().set("name", "South".to_owned()),
            ],
        )
        .await;
        let sale = |shop: i64, placed: &str, total: i64, tenant: i64| {
            Values::new()
                .set("shop_id", shop)
                .set("placed_at", at(placed))
                .set("total", total)
                .set("tenant_id", tenant)
                .set("note", String::new())
                .set("code", String::new())
        };
        insert(
            "m16_sales",
            vec![
                sale(1, "2026-01-01T00:00:00Z", 10, 1),
                sale(1, "2026-03-01T00:00:00Z", 20, 2),
                sale(1, "2026-02-01T00:00:00Z", 30, 1),
                sale(2, "2026-01-15T00:00:00Z", 40, 1),
            ],
        )
        .await;
        insert(
            "m16_bins",
            vec![
                Values::new().set("name", "Bin one".to_owned()).set("tenant_id", 1_i64),
                Values::new().set("name", "Bin two".to_owned()).set("tenant_id", 2_i64),
            ],
        )
        .await;
        let thing = |name: &str, tenant: i64| Values::new().set("name", name.to_owned()).set("tenant_id", tenant);
        insert(
            "m16_things",
            vec![
                thing("alpha", 1),
                thing("beta", 1),
                thing("gamma", 2),
                thing("delta", 2),
            ],
        )
        .await;
    })
    .await;
}

async fn token(app: &Application, role: &str) -> String {
    common::token(app, &format!("user:{role}"), ActorKind::Human, &[role]).await
}

async fn get(app: &Application, token: &str, path: &str) -> Value {
    let response = app.get(format!("{API}{path}")).token(token).await;
    response.assert_ok();
    response.json()
}

fn keys(page: &Value) -> Vec<i64> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_i64().expect("a key"))
        .collect()
}

async fn related(app: &Application, token: &str, slug: &str) -> Value {
    get(app, token, "/schema").await["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .map_or(Value::Null, |res| res["related"].clone())
}

// --- Latest-child panels ----------------------------------------------------------------------------

const TEMPLATE: &str = "filter[shop_id][eq]={key}&sort=-placed_at&per_page=1";

#[laravel::test(app = app)]
async fn the_manifest_publishes_a_latest_panel_beside_the_tab(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    assert_eq!(
        related(&app, &admin, "shops").await,
        json!([
            {
                "key": "related.sales.shop_id", "kind": "has_many", "resource": "sales", "field": "shop_id",
                "label": "Sales", "columns": ["placed_at", "total"], "view_all": "filter[shop_id][eq]={key}", "tab": "sales"
            },
            {
                "key": "latest.sales.shop_id", "kind": "latest", "resource": "sales", "field": "shop_id",
                "label": "Latest sale", "columns": null, "query_template": TEMPLATE,
                "view_all": "filter[shop_id][eq]={key}&sort=-placed_at", "tab": "sales-latest"
            }
        ])
    );

    // `nosort` may list sales and filter by the shop, but can't sort by `placed_at`: no panel, and
    // the tab's columns are the declared ones it reads.
    let nosort = token(&app, "nosort").await;
    assert_eq!(
        related(&app, &nosort, "shops").await,
        json!([{
            "key": "related.sales.shop_id", "kind": "has_many", "resource": "sales", "field": "shop_id",
            "label": "Sales", "columns": ["total"], "view_all": "filter[shop_id][eq]={key}", "tab": "sales"
        }])
    );

    // `inspect` prints the template.
    let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
    let report = backroom::inspect::inspect(
        &runtime,
        "shops",
        backroom::inspect::parse_actor("human:clerk").expect("actor"),
    )
    .await
    .expect("report");
    assert_eq!(report["related"][1]["query_template"], TEMPLATE);
    assert!(
        backroom::inspect::render(&report).contains(TEMPLATE),
        "{}",
        backroom::inspect::render(&report)
    );
    let report = backroom::inspect::inspect(
        &runtime,
        "shops",
        backroom::inspect::parse_actor("human:nosort").expect("actor"),
    )
    .await
    .expect("report");
    assert_eq!(report["related"].as_array().map(Vec::len), Some(1), "{report}");
}

#[laravel::test(app = app)]
async fn the_panels_row_is_the_child_list_with_the_template_filled_in(app: Application) {
    seed(&app).await;
    let admin = token(&app, "admin").await;
    let clerk = token(&app, "clerk").await;
    let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["clerk"]).await;
    for (who, token, shop, expected) in [
        ("admin", &admin, 1, 2),
        ("admin", &admin, 2, 4),
        ("clerk", &clerk, 1, 3),
        ("bot", &bot, 1, 3),
    ] {
        let entries = related(&app, token, "shops").await;
        let panel = entries
            .as_array()
            .expect("related")
            .iter()
            .find(|entry| entry["kind"] == "latest")
            .unwrap_or_else(|| panic!("{who}: a panel in {entries}"));
        let query = panel["query_template"]
            .as_str()
            .expect("a template")
            .replace("{key}", &shop.to_string());
        let page = get(
            &app,
            token,
            &format!("/resources/{}?{query}", panel["resource"].as_str().expect("child")),
        )
        .await;
        assert_eq!(keys(&page), [expected], "{who}, shop {shop}");
        let agent = match who {
            "bot" => token.clone(),
            _ => common::agent_of(&app, token).await,
        };
        let listed = common::mcp_call(
            &app,
            &agent,
            "sales_list",
            json!({ "filters": { "shop_id": { "eq": shop } }, "sort": "-placed_at", "per_page": 1 }),
        )
        .await;
        assert_eq!(
            listed["data"], page["data"],
            "{who}, shop {shop}: MCP runs the same query"
        );
        // The panel's tab is the same newest row, not every sale of the shop.
        let tab = get(
            &app,
            token,
            &format!(
                "/resources/shops/records/{shop}/tabs/{}",
                panel["tab"].as_str().expect("a tab")
            ),
        )
        .await;
        assert_eq!(keys(&tab), [expected], "{who}, shop {shop}: the tab");
        let tool = common::mcp_call(&app, &agent, "shops_tab", json!({ "id": shop, "tab": panel["tab"] })).await;
        assert_eq!(tool["data"], page["data"], "{who}, shop {shop}: the tab tool");
    }
    // An explicit page size or sort still applies: shop 1's newest two, or its oldest.
    let tab = get(&app, &admin, "/resources/shops/records/1/tabs/sales-latest?per_page=2").await;
    assert_eq!(keys(&tab), [2, 3]);
    let tab = get(
        &app,
        &admin,
        "/resources/shops/records/1/tabs/sales-latest?sort=placed_at",
    )
    .await;
    assert_eq!(keys(&tab), [1]);
}

// --- Boot -------------------------------------------------------------------------------------------

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    let error = common::configure_with(panel())
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    CASE.set(Case::Valid);
    error
}

#[laravel::test]
async fn latest_panels_and_tab_columns_are_checked_at_boot() {
    for (case, expected) in [
        (
            Case::LatestOtherModel,
            "latest panel `sales.shop_id`: `.latest(..)` names a column of `Shop`; give a column of `Sale`",
        ),
        (
            Case::ColumnsOtherModel,
            "latest panel `sales.shop_id`: `.columns(..)` names columns of `Shop`; give columns of `Sale`",
        ),
        (
            Case::TooManyColumns,
            "latest panel `sales.shop_id`: `.columns(..)` names 7 columns; a related list shows at most 6",
        ),
        (
            Case::DuplicateLatest,
            "two related lists have the key `latest.sales.shop_id`",
        ),
    ] {
        let error = boot_error(case).await;
        assert!(error.contains(expected), "{case:?}: expected `{expected}` in: {error}");
    }
}

// --- Audit projection -------------------------------------------------------------------------------

const HIDDEN: &str = "Changed related items you can't see";

/// Writes the relation audit rows through the kernel's own entry builder, oldest first:
///
/// | row | bin | event | field | keys | outcome |
/// | A | 1 | attached | things | 1, 3 | ok |
/// | B | 1 | attached | things | 3, 4 | ok |
/// | C | 2 | detached | things | 1 | ok |
/// | D | 1 | attached | secrets (redacted) | 1 | ok |
/// | E | 1 | detached | things | 2 | denied |
async fn seed_audit(app: &Application) {
    app.scope(async || {
        let rt = laravel::resolve::<backroom::PanelRegistry>()
            .await
            .map(|registry| registry.default_panel().clone())
            .map_err(BackroomError::from_laravel)?;
        let actor = Actor::human("user:admin").roles(["admin"]);
        let ctx = rt.context(actor, Surface::Api, "seed");
        let bin = |id: i64, name: &str, tenant: i64| json!({ "id": id, "name": name, "tenant_id": tenant });
        let rows: [(Value, &str, bool, &[i64], Outcome); 5] = [
            (bin(1, "Bin one", 1), "things", true, &[1, 3], Outcome::Ok),
            (bin(1, "Bin one", 1), "things", true, &[3, 4], Outcome::Ok),
            (bin(2, "Bin two", 2), "things", false, &[1], Outcome::Ok),
            (bin(1, "Bin one", 1), "secrets", true, &[1], Outcome::Ok),
            (bin(1, "Bin one", 1), "things", false, &[2], Outcome::Denied),
        ];
        for (day, (parent, rel, attached, ids, outcome)) in (1..).zip(rows) {
            let ids: Vec<Value> = ids.iter().map(|id| json!(id)).collect();
            let entry: AuditEntry =
                backroom::relations::probe::relation_audit_entry(&rt, "bins", rel, &parent, attached, outcome, &ids)?;
            backroom::testing::travel_to(at(&format!("2026-06-0{day}T00:00:00Z")), audit::record(&ctx, entry)).await?;
        }
        Ok::<_, BackroomError>(())
    })
    .await
    .expect("recorded");
}

/// What a viewer reads of rows E, D, C, B, A (newest first): each row's `after`.
fn afters(page: &Value) -> Vec<Value> {
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["after"].clone())
        .collect()
}

fn placeholder() -> Value {
    json!({ "redacted": HIDDEN })
}

#[laravel::test(app = app)]
async fn relation_events_store_ids_only_and_a_redacted_field_stores_none(app: Application) {
    seed(&app).await;
    seed_audit(&app).await;
    let stored: Vec<(String, String, Option<String>, Option<Value>)> = app
        .scope(async || {
            Ok::<_, laravel::Error>(
                audit::AuditLog::query()
                    .order_by(audit::AuditLog::created_at.asc())
                    .get()
                    .await?
                    .into_iter()
                    .map(|row| (row.event, row.outcome.as_str().to_owned(), row.subject_id, row.after))
                    .collect(),
            )
        })
        .await
        .expect("rows");
    assert_eq!(
        stored,
        [
            (
                "relation.attached".into(),
                "ok".into(),
                Some("1".into()),
                Some(json!({ "relation": "things", "ids": [1, 3] }))
            ),
            (
                "relation.attached".into(),
                "ok".into(),
                Some("1".into()),
                Some(json!({ "relation": "things", "ids": [3, 4] }))
            ),
            (
                "relation.detached".into(),
                "ok".into(),
                Some("2".into()),
                Some(json!({ "relation": "things", "ids": [1] }))
            ),
            (
                "relation.attached".into(),
                "ok".into(),
                Some("1".into()),
                Some(json!({ "relation": "secrets" }))
            ),
            (
                "relation.detached".into(),
                "denied".into(),
                Some("1".into()),
                Some(json!({ "relation": "things" }))
            ),
        ]
    );
}

#[laravel::test(app = app)]
async fn audit_reads_project_relation_events_per_viewer(app: Application) {
    seed(&app).await;
    seed_audit(&app).await;
    let admin = token(&app, "admin").await;
    let page = get(&app, &admin, "/audit").await;
    assert_eq!(
        afters(&page),
        [
            json!({ "relation": "things" }),
            json!({ "relation": "secrets" }),
            json!({ "relation": "things", "ids": [1], "titles": { "1": "alpha" } }),
            json!({ "relation": "things", "ids": [3, 4], "titles": { "3": "gamma", "4": "delta" } }),
            json!({ "relation": "things", "ids": [1, 3], "titles": { "1": "alpha", "3": "gamma" } }),
        ]
    );

    // The auditor lists tenant 1's things and opens tenant 1's bins: a partly hidden event keeps
    // its visible key; a fully hidden one (B) and one about a bin it can't open (C) are the
    // placeholder, with event, actor, time and subject as stored.
    let auditor = token(&app, "auditor").await;
    let page = get(&app, &auditor, "/audit").await;
    assert_eq!(
        afters(&page),
        [
            json!({ "relation": "things" }),
            json!({ "relation": "secrets" }),
            placeholder(),
            placeholder(),
            json!({ "relation": "things", "ids": [1], "titles": { "1": "alpha" } }),
        ]
    );
    let hidden = &page["data"][3];
    assert_eq!(hidden["event"], "relation.attached");
    assert_eq!(hidden["actor_id"], "user:admin");
    assert_eq!(hidden["resource_slug"], "bins");
    assert_eq!(hidden["subject_id"], "1");
    assert_eq!(hidden["subject_title"], "Bin one");
    assert!(hidden["before"].is_null(), "{hidden}");
    assert_eq!(page["data"][2]["subject_id"], "2");
    assert!(
        !page.to_string().contains("gamma") && !page.to_string().contains("\"ids\":[3"),
        "{page}"
    );

    // Keys without titles when the display field is unreadable.
    let keyonly = token(&app, "keyonly").await;
    assert_eq!(
        afters(&get(&app, &keyonly, "/audit").await)[4],
        json!({ "relation": "things", "ids": [1, 3], "titles": {} })
    );

    // An unreadable relation field hides every event of it, even one that stored no ids.
    let nofield = token(&app, "nofield").await;
    assert_eq!(
        afters(&get(&app, &nofield, "/audit").await),
        [
            placeholder(),
            json!({ "relation": "secrets" }),
            placeholder(),
            placeholder(),
            placeholder(),
        ]
    );
}

#[laravel::test(app = app)]
async fn hidden_events_stay_in_every_page_with_an_admins_total(app: Application) {
    seed(&app).await;
    seed_audit(&app).await;
    let admin = token(&app, "admin").await;
    let auditor = token(&app, "auditor").await;
    let nofield = token(&app, "nofield").await;
    let shape = |page: &Value| (page["total"].clone(), page["data"].as_array().map_or(0, Vec::len));
    for query in [
        "per_page=2&page=1",
        "per_page=2&page=2",
        "per_page=2&page=3",
        "resource=bins&record=1&per_page=3&page=1",
        "resource=bins&record=1&per_page=3&page=2",
    ] {
        let expected = shape(&get(&app, &admin, &format!("/audit?{query}")).await);
        for (who, token) in [("auditor", &auditor), ("nofield", &nofield)] {
            assert_eq!(
                shape(&get(&app, token, &format!("/audit?{query}")).await),
                expected,
                "{who}: {query}"
            );
        }
    }
    assert_eq!(shape(&get(&app, &admin, "/audit?per_page=2").await), (json!(5), 2));
    assert_eq!(
        shape(&get(&app, &admin, "/audit?resource=bins&record=1&per_page=3&page=2").await),
        (json!(4), 1)
    );

    // The `audit_list` tool reads through the same function.
    let listed = async |role: &str, arguments: Value| {
        common::person_call(&app, &format!("user:{role}"), &[role], "audit_list", arguments)
            .await
            .expect("audit_list")
    };
    let mine = listed("auditor", json!({ "per_page": 2, "page": 2 })).await;
    let theirs = listed("admin", json!({ "per_page": 2, "page": 2 })).await;
    assert_eq!(shape(&mine), shape(&theirs));
    assert_eq!(afters(&mine), [placeholder(), placeholder()]);
    let activity = listed("auditor", json!({ "resource": "bins", "record": "1" })).await;
    assert_eq!(activity["total"], 4);
    assert_eq!(afters(&activity)[2], placeholder(), "{activity}");
}

#[laravel::test(app = app)]
async fn the_one_projection_keeps_only_what_the_viewer_may_see_now(app: Application) {
    seed(&app).await;
    let projected = |role: &'static str, bin: i64, keys: &'static [i64]| {
        app.scope(async move || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())
                .map_err(BackroomError::from_laravel)?;
            let actor = Actor::human(format!("user:{role}")).roles([role]);
            let ctx = rt.context(actor, Surface::Api, "t");
            let keys: Vec<Value> = keys.iter().map(|key| json!(key)).collect();
            let (keys, titles) =
                backroom::relations::probe::project(&rt, &ctx, "bins", &json!(bin), "things", &keys).await?;
            Ok::<_, BackroomError>((Value::Array(keys), json!(titles)))
        })
    };
    let alpha_beta = (json!([1, 2]), json!({ "1": "alpha", "2": "beta" }));
    assert_eq!(projected("admin", 1, &[1, 2, 2]).await.expect("admin"), alpha_beta);
    // Tenant 2's things are dropped with no count; a nonexistent key looks the same.
    assert_eq!(
        projected("auditor", 1, &[3, 1, 99, 2]).await.expect("auditor"),
        (json!([1, 2]), alpha_beta.1.clone())
    );
    // A bin the auditor can't open shows nothing.
    assert_eq!(
        projected("auditor", 2, &[1, 2]).await.expect("auditor"),
        (json!([]), json!({}))
    );
    assert_eq!(
        projected("keyonly", 1, &[1, 3]).await.expect("keyonly"),
        (json!([1, 3]), json!({}))
    );
    assert_eq!(
        projected("nofield", 1, &[1, 3]).await.expect("nofield"),
        (json!([]), json!({}))
    );
    // A trashed or deleted thing is gone for everyone (keys are live only).
    app.scope(async || {
        laravel::db::table("m16_things")
            .filter(laravel::db::col("id").eq(2_i64))
            .delete()
            .await
    })
    .await
    .expect("deleted");
    assert_eq!(
        projected("admin", 1, &[1, 2]).await.expect("admin"),
        (json!([1]), json!({ "1": "alpha" }))
    );
}

// --- regressions ----------------------------------------------------------------------------------------

/// A relation built-in refused for real (`auditor` may read bins, not update them) writes a
/// denied row that carries its relation: an admin reads `{ "relation" }` (the SPA's "was refused
/// detaching from Things"), and a viewer who can't read the field reads the placeholder.
#[laravel::test(app = app)]
async fn a_refused_relation_builtin_audits_its_relation(app: Application) {
    seed(&app).await;
    let auditor = token(&app, "auditor").await;
    let response = app
        .post(format!("{API}/resources/bins/actions/%40detach.things"))
        .token(&auditor)
        .json(json!({ "target_ids": ["1"], "input": { "ids": [1] } }))
        .await;
    response.assert_status(403);

    let admin = token(&app, "admin").await;
    let page = get(&app, &admin, "/audit?event=relation.detached").await;
    let row = &page["data"][0];
    assert_eq!(row["outcome"], "denied", "{page}");
    assert_eq!(row["actor_id"], "user:auditor");
    assert_eq!(row["subject_id"], "1");
    assert_eq!(row["after"], json!({ "relation": "things" }), "{row}");
    let nofield = token(&app, "nofield").await;
    let page = get(&app, &nofield, "/audit?event=relation.detached").await;
    assert_eq!(page["data"][0]["after"], placeholder(), "{page}");

    // Refused on MCP, before its arguments are read, the denied row is the same; the reply is a
    // nonexistent tool's, as the tool isn't listed for the auditor.
    let auditors = common::agent_of(&app, &auditor).await;
    let refused = common::mcp_call(
        &app,
        &auditors,
        "bins_attach",
        json!({ "id": "1", "relation": "things", "ids": [2] }),
    )
    .await;
    assert_eq!(refused["error"]["code"], "not_found", "{refused}");
    let page = get(&app, &admin, "/audit?event=relation.attached").await;
    let row = &page["data"][0];
    assert_eq!(row["outcome"], "denied", "{page}");
    assert_eq!(row["actor_id"], "agent:user:auditor/mcp");
    assert_eq!(row["subject_id"], "1");
    assert_eq!(row["after"], json!({ "relation": "things" }), "{row}");
}
