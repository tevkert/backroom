//! Inline rows under tenancy: a new row takes its parent's tenant (not the actor's), a legacy
//! link into another tenant is hidden on read, and a child hook that moves a row out of the
//! tenant rolls the whole write back.

use crate::common;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::security::tokens::{self, MintRequest};
use laravel::db::Values;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m43_team_products")]
#[derive(Admin)]
pub struct TeamProduct {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for TeamProduct {
    fn options(o: &mut Options<Self>) {
        o.tenant(TeamProduct::team_id);
        o.title(TeamProduct::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TeamProduct::name);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::ALL)
    }
}

#[model(table = "m43_team_invoices")]
#[derive(Admin)]
pub struct TeamInvoice {
    pub id: i64,
    pub team_id: i64,
    pub title: String,
}

#[backroom::resource]
impl ModelResource for TeamInvoice {
    fn options(o: &mut Options<Self>) {
        o.tenant(TeamInvoice::team_id);
        o.title(TeamInvoice::title);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TeamInvoice::id);
        f.field(TeamInvoice::team_id);
        f.field(TeamInvoice::title);
        f.inline_related("lines", TeamLine::invoice_id)
            .fields((TeamLine::sku, TeamLine::product_id))
            .order_by(TeamLine::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::ALL)
    }
}

#[model(table = "m43_team_lines")]
#[derive(Admin)]
pub struct TeamLine {
    pub id: i64,
    pub team_id: i64,
    pub invoice_id: Option<i64>,
    #[belongs_to]
    pub invoice: BelongsTo<Option<TeamInvoice>>,
    pub product_id: Option<i64>,
    #[belongs_to]
    pub product: BelongsTo<Option<TeamProduct>>,
    pub sku: Option<String>,
    pub position: Option<i64>,
}

#[backroom::resource]
impl ModelResource for TeamLine {
    fn options(o: &mut Options<Self>) {
        o.tenant(TeamLine::team_id);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(TeamLine::id);
        f.field(TeamLine::team_id);
        f.field(TeamLine::invoice_id);
        f.field(TeamLine::product_id);
        f.field(TeamLine::sku);
        f.field(TeamLine::position);
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["bot"], Ops::ALL)
    }

    async fn after_create(_ctx: &AdminContext, record: &Self) -> backroom::Result<()> {
        if record.sku.as_deref() == Some("move") {
            laravel::db::table("m43_team_lines")
                .filter(laravel::db::col("id").eq(record.id))
                .update(Values::new().set("team_id", record.team_id + 1))
                .await?;
        }
        Ok(())
    }
}

fn app() -> Application {
    common::configure_with(
        BackroomPanel::new("main")
            .admin_roles(["admin"])
            .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
            .discover(module_path!()),
    )
    .create()
}

async fn agent(app: &Application, id: &str, roles: &[&str], claims: Value) -> String {
    let request = MintRequest::new(format!("{id} token"), ActorKind::Agent)
        .actor_id(id)
        .roles(roles.iter().copied())
        .claims(backroom::claims::Claims::from_json(&claims).expect("claims"));
    app.scope(async move || tokens::mint_trusted("test", request).await)
        .await
        .expect("minted")
        .secret
        .expose()
        .to_owned()
}

async fn insert(app: &Application, table: &'static str, values: Values) -> i64 {
    app.scope(async || common::insert_rows(table, vec![values]).await)
        .await
        .expect("seeded");
    app.scope(async || laravel::db::table(table).max::<i64>("id").await)
        .await
        .expect("id")
        .expect("a row")
}

async fn version(app: &Application, token: &str, id: i64) -> (Value, String) {
    let response = app
        .get(format!("{API}/resources/team-invoices/records/{id}"))
        .token(token)
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let version = body["inline"]["lines"]["version"].as_str().expect("version").to_owned();
    (body, version)
}

#[laravel::test(app = app)]
async fn a_new_row_takes_the_parents_tenant_not_the_actors(app: Application) {
    let invoice = insert(
        &app,
        "m43_team_invoices",
        Values::new().set("team_id", 1_i64).set("title", "One"),
    )
    .await;
    // Exempt staff whose own claim names team 2.
    let staff = agent(&app, "agent:m43-staff", &["platform", "bot"], json!({ "team_id": 2 })).await;
    let (_, version) = version(&app, &staff, invoice).await;
    let response = app
        .patch(format!("{API}/resources/team-invoices/records/{invoice}"))
        .token(&staff)
        .json(json!({ "lines": { "rows": [{ "sku": "a" }], "version": version } }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 200, "{body}");
    let team = common::count(&app, "select team_id from m43_team_lines where sku = 'a'").await;
    assert_eq!(team, 1, "the invoice's team");
}

#[laravel::test(app = app)]
async fn a_legacy_link_into_another_tenant_is_hidden(app: Application) {
    let invoice = insert(
        &app,
        "m43_team_invoices",
        Values::new().set("team_id", 1_i64).set("title", "One"),
    )
    .await;
    let theirs = insert(
        &app,
        "m43_team_products",
        Values::new().set("team_id", 2_i64).set("name", "Theirs"),
    )
    .await;
    insert(
        &app,
        "m43_team_lines",
        Values::new()
            .set("team_id", 1_i64)
            .set("invoice_id", invoice)
            .set("product_id", theirs)
            .set("sku", "legacy")
            .set("position", 1_i64),
    )
    .await;
    let bound = agent(&app, "agent:m43-one", &["bot"], json!({ "team_id": 1 })).await;
    let (body, _) = version(&app, &bound, invoice).await;
    let row = &body["inline"]["lines"]["rows"][0];
    assert_eq!(row["sku"], "legacy", "{body}");
    assert!(row["product_id"].is_null(), "{body}");
    assert!(!body.to_string().contains("Theirs"), "{body}");
}

#[laravel::test(app = app)]
async fn a_child_hook_moving_a_row_out_of_the_tenant_rolls_everything_back(app: Application) {
    let invoice = insert(
        &app,
        "m43_team_invoices",
        Values::new().set("team_id", 1_i64).set("title", "One"),
    )
    .await;
    let bound = agent(&app, "agent:m43-one", &["bot"], json!({ "team_id": 1 })).await;
    let (_, version) = version(&app, &bound, invoice).await;
    let response = app
        .patch(format!("{API}/resources/team-invoices/records/{invoice}"))
        .token(&bound)
        .json(json!({ "title": "Changed", "lines": { "rows": [{ "sku": "fine" }, { "sku": "move" }], "version": version } }))
        .await;
    let body: Value = response.json();
    assert_eq!(response.status(), 409, "{body}");
    assert_eq!(common::count(&app, "select count(*) from m43_team_lines").await, 0);
    assert_eq!(
        common::count(&app, "select count(*) from m43_team_invoices where title = 'Changed'").await,
        0
    );
}
