//! A value binds by its column's kind on every database. A column a resource doesn't
//! expose still binds by the model's kind; a typed policy value converts to the column's kind or is
//! refused with `422`; a hand-written store's relation binds by the target key's kind. PostgreSQL
//! refuses `bigint = text` and `varchar = bigint`, so a wrong bind there is a `500`.

use crate::common;

use backroom::ActorKind;
use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType, RelationDef};
use laravel::db::Values;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m20_zones")]
#[derive(Admin)]
pub struct Zone {
    #[key]
    pub code: String,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Zone {}

/// Dossiers: only the title is a field; the policy scopes by columns the resource hides.
#[model(table = "m20_dossiers")]
#[derive(Admin)]
pub struct Dossier {
    pub id: i64,
    pub title: String,
    pub owner_id: i64,
    pub ref_code: String,
    pub zone_code: String,
}

#[backroom::resource]
impl ModelResource for Dossier {
    fn fields(f: &mut Fields<Self>) {
        f.only((Dossier::id, Dossier::title));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["owner", "coded", "odd"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let _ = op;
        Ok(if ctx.actor.has_role("owner") {
            // The actor's id as text, against an integer column: binds as an integer.
            let owner = ctx.actor.id.strip_prefix("user:").unwrap_or_default().to_owned();
            Access::Scope(FilterExpr::eq("owner_id", owner))
        } else if ctx.actor.has_role("coded") {
            // An integer against a text column: binds as the text "2138", never `02138`.
            Access::Scope(FilterExpr::eq("ref_code", 2138_i64))
        } else if ctx.actor.has_role("odd") {
            // A UUID against an integer column: no conversion, so a `422`.
            Access::Scope(FilterExpr::eq("owner_id", uuid::Uuid::nil()))
        } else {
            decided
        })
    }
}

/// The same table, with `ref_code` serde-skipped (never shown or written): the policy still binds
/// it as text.
#[model(table = "m20_dossiers")]
#[derive(Admin)]
pub struct SealedDossier {
    pub id: i64,
    pub title: String,
    pub owner_id: i64,
    #[serde(skip_serializing)]
    pub ref_code: String,
    pub zone_code: String,
}

#[backroom::resource]
impl ModelResource for SealedDossier {
    fn fields(f: &mut Fields<Self>) {
        f.only((SealedDossier::id, SealedDossier::title));
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["coded"], Ops::READ)
    }

    async fn access(ctx: &AdminContext, op: Op, decided: Access) -> Result<Access, BackroomError> {
        let _ = op;
        Ok(if ctx.actor.has_role("coded") {
            Access::Scope(FilterExpr::eq("ref_code", 2138_i64))
        } else {
            decided
        })
    }
}

/// A hand-written resource over the same table, whose `zone_code` relates to text-keyed zones.
pub struct ZonedDossiers {
    store: ModelStore<Dossier>,
}

fn zoned_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("title", FieldType::String),
        FieldDef::new("zone_code", FieldType::Relation(RelationDef::new("zones", "name"))).filterable(),
    ]
}

impl Resource for ZonedDossiers {
    type Store = ModelStore<Dossier>;

    fn slug(&self) -> &'static str {
        "zoned-dossiers"
    }
    fn label(&self) -> &'static str {
        "Zoned dossier"
    }
    fn plural_label(&self) -> &'static str {
        "Zoned dossiers"
    }
    fn fields(&self) -> Vec<FieldDef> {
        zoned_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async move {
            Ok(if ctx.actor.has_role("admin") {
                Access::Allow
            } else {
                Access::Deny
            })
        })
    }
}

fn app() -> Application {
    common::configure_with(common::panel().discover(module_path!()).resource(ZonedDossiers {
        store: ModelStore::read_only(zoned_fields()),
    }))
    .create()
}

/// Zones `7` and `07`; dossiers of owners 7 and 8, with codes `2138` and `02138`.
async fn seed(app: &Application) {
    app.scope(async || {
        let zone = |code: &str| {
            Values::new()
                .set("code", code.to_owned())
                .set("name", format!("Zone {code}"))
        };
        common::insert_rows("m20_zones", vec![zone("7"), zone("07")]).await?;
        let dossier = |title: &str, owner: i64, code: &str, zone: &str| {
            Values::new()
                .set("title", title.to_owned())
                .set("owner_id", owner)
                .set("ref_code", code.to_owned())
                .set("zone_code", zone.to_owned())
        };
        common::insert_rows(
            "m20_dossiers",
            vec![dossier("Seven's", 7, "2138", "7"), dossier("Eight's", 8, "02138", "07")],
        )
        .await
    })
    .await
    .expect("seed");
}

fn titles(body: &Value) -> Vec<String> {
    let mut titles: Vec<String> = body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["title"].as_str().expect("title").to_owned())
        .collect();
    titles.sort();
    titles
}

#[laravel::test(app = app)]
async fn a_hidden_integer_column_binds_a_policy_string_as_an_integer(app: Application) {
    seed(&app).await;
    let token = common::token(&app, "user:7", ActorKind::Human, &["owner"]).await;
    let response = app.get(format!("{API}/resources/dossiers")).token(&token).await;
    response.assert_ok();
    assert_eq!(titles(&response.json()), ["Seven's"], "{}", response.text());
}

#[laravel::test(app = app)]
async fn a_typed_policy_value_converts_to_the_column_kind(app: Application) {
    seed(&app).await;
    let token = common::token(&app, "user:2", ActorKind::Human, &["coded"]).await;
    let response = app.get(format!("{API}/resources/dossiers")).token(&token).await;
    response.assert_ok();
    assert_eq!(titles(&response.json()), ["Seven's"], "{}", response.text());
}

#[laravel::test(app = app)]
async fn a_serde_skipped_column_still_binds_by_its_kind(app: Application) {
    seed(&app).await;
    let token = common::token(&app, "user:2", ActorKind::Human, &["coded"]).await;
    let response = app.get(format!("{API}/resources/sealed-dossiers")).token(&token).await;
    response.assert_ok();
    assert_eq!(titles(&response.json()), ["Seven's"], "{}", response.text());
}

#[laravel::test(app = app)]
async fn a_typed_policy_value_that_cant_convert_is_refused(app: Application) {
    seed(&app).await;
    let token = common::token(&app, "user:2", ActorKind::Human, &["odd"]).await;
    let response = app.get(format!("{API}/resources/dossiers")).token(&token).await;
    response.assert_status(422);
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "filter.owner_id": ["Must be an integer."] }),
        "{}",
        response.text()
    );
}

#[laravel::test(app = app)]
async fn a_hand_written_relation_binds_by_the_target_key_kind(app: Application) {
    seed(&app).await;
    let token = common::token(&app, "user:1", ActorKind::Human, &["admin"]).await;
    // `7` is a canonical integer, but zones are keyed by text: it matches zone "7", not "07".
    let response = app
        .get(format!("{API}/resources/zoned-dossiers?filter[zone_code]=7"))
        .token(&token)
        .await;
    assert_eq!(response.status(), 200, "{}", response.text());
    assert_eq!(titles(&response.json()), ["Seven's"], "{}", response.text());
}
