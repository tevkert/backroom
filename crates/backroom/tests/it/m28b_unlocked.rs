//! On a store that isn't atomic (`update_unlocked` and `create_unlocked`): a declared
//! belongs-to key is checked before the write, in a dry run, and again after every hook, as on the
//! locked path. The store keeps its rows in memory, so nothing rolls back: the reply is the check.

use crate::common;

use std::sync::Mutex;

use backroom::prelude::*;
use backroom::schema::Relatable;
use backroom::{RelationDef, WriteEvent};
use laravel::db::{Values, col};
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";
const CHANGED: &str = "The database changed this field while saving, so nothing was saved.";
const NL: i64 = 1;
const DE: i64 = 2;

#[model(table = "m28b_cities")]
#[derive(Admin)]
pub struct Town {
    pub id: i64,
    pub name: String,
    pub country_id: i64,
}

#[backroom::resource]
impl ModelResource for Town {
    fn options(o: &mut Options<Self>) {
        o.slug("towns");
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Parcels in memory: no database connection, so no atomic store.
#[derive(Default)]
struct ParcelStore {
    rows: Mutex<Vec<Value>>,
}

impl ParcelStore {
    fn rows(&self) -> Vec<Value> {
        self.rows.lock().unwrap().clone()
    }

    fn find(&self, id: &str) -> Option<Value> {
        self.rows().into_iter().find(|row| row["id"] == id)
    }

    fn set_city(&self, id: &Value, city: i64) {
        for row in self.rows.lock().unwrap().iter_mut() {
            if &row["id"] == id {
                row["city_id"] = json!(city);
            }
        }
    }
}

impl ResourceStore for ParcelStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().create(true).update(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(self.rows(), q.page, q.per_page, None)) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async move { Ok(self.find(&id)) })
    }

    fn create<'a>(
        &'a self,
        _: &'a AdminContext,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut rows = self.rows.lock().unwrap();
            let mut row = data;
            row.insert("id".into(), json!(format!("p{}", rows.len() + 1)));
            for column in ["country_id", "city_id"] {
                row.entry(column).or_insert(Value::Null);
            }
            let row = Value::Object(row);
            rows.push(row.clone());
            Ok(row)
        })
    }

    fn update<'a>(
        &'a self,
        _: &'a AdminContext,
        id: String,
        data: Row,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Value, BackroomError>> {
        Box::pin(async move {
            let mut rows = self.rows.lock().unwrap();
            let row = rows
                .iter_mut()
                .find(|row| row["id"] == id.as_str())
                .ok_or(BackroomError::NotFound)?;
            for (key, value) in data {
                row[key.as_str()] = value;
            }
            Ok(row.clone())
        })
    }
}

struct Parcels {
    store: ParcelStore,
}

impl Resource for Parcels {
    type Store = ParcelStore;

    fn slug(&self) -> &'static str {
        "parcels"
    }
    fn label(&self) -> &'static str {
        "Parcel"
    }
    fn plural_label(&self) -> &'static str {
        "Parcels"
    }
    fn fields(&self) -> Vec<FieldDef> {
        let mut city = FieldDef::new("city_id", FieldType::Relation(RelationDef::new("towns", "name"))).nullable();
        // Dutch towns only.
        let mut relatable = Relatable::default();
        relatable.scope = Some(FilterExpr::Eq {
            col: "country_id".to_owned(),
            val: FilterValue::Int(NL),
        });
        city.relatable = Some(relatable);
        vec![
            FieldDef::new("id", FieldType::String).read_only(),
            FieldDef::new("ref", FieldType::String).required(),
            city,
        ]
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
    /// `swap`: the hook moves the parcel to Berlin.
    fn after_write<'a>(
        &'a self,
        _: &'a AdminContext,
        event: WriteEvent<'a>,
    ) -> BoxFuture<'a, Result<(), BackroomError>> {
        Box::pin(async move {
            let row = match event {
                WriteEvent::Created { after } | WriteEvent::Updated { after, .. } => after,
                _ => return Ok(()),
            };
            if row["ref"] == "swap" {
                let berlin = laravel::db::table("m28b_cities")
                    .filter(col("country_id").eq(DE))
                    .value::<i64>("id")
                    .await?
                    .expect("Berlin");
                self.store.set_city(&row["id"], berlin);
            }
            Ok(())
        })
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .resource(Parcels {
                store: ParcelStore::default(),
            })
            .discover(module_path!()),
    )
    .create()
}

/// Amsterdam (NL) and Berlin (DE); returns `(amsterdam, berlin)`.
async fn seed(app: &Application) -> (i64, i64) {
    app.scope(async || -> laravel::Result<(i64, i64)> {
        common::insert_rows(
            "m28b_cities",
            vec![
                Values::new().set("name", "Amsterdam".to_owned()).set("country_id", NL),
                Values::new().set("name", "Berlin".to_owned()).set("country_id", DE),
            ],
        )
        .await?;
        let id = async |country: i64| {
            laravel::db::table("m28b_cities")
                .filter(col("country_id").eq(country))
                .value::<i64>("id")
                .await
                .map(|id| id.expect("a town"))
        };
        Ok((id(NL).await?, id(DE).await?))
    })
    .await
    .expect("towns")
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

async fn parcel(app: &Application, token: &str, amsterdam: i64) -> String {
    let response = app
        .post(format!("{API}/resources/parcels"))
        .token(token)
        .json(json!({ "ref": "p", "city_id": amsterdam }))
        .await;
    response.assert_status(201);
    response.json()["data"]["id"].as_str().expect("an id").to_owned()
}

fn changed(response: &TestResponse) -> Value {
    response.json()["error"]["fields"]["city_id"].clone()
}

/// A hook that moves the key out of eligibility fails an unlocked update.
#[laravel::test(app = app)]
async fn an_unlocked_update_rechecks_eligibility_after_its_hooks(app: Application) {
    let (amsterdam, _) = seed(&app).await;
    let token = admin(&app).await;
    let id = parcel(&app, &token, amsterdam).await;
    let response = app
        .patch(format!("{API}/resources/parcels/records/{id}"))
        .token(&token)
        .json(json!({ "ref": "swap" }))
        .await;
    response.assert_status(422);
    assert_eq!(changed(&response), json!([CHANGED]));
}

/// As an update: an unlocked create whose hook moves the key out fails.
#[laravel::test(app = app)]
async fn an_unlocked_create_rechecks_eligibility_after_its_hooks(app: Application) {
    let (amsterdam, _) = seed(&app).await;
    let token = admin(&app).await;
    let response = app
        .post(format!("{API}/resources/parcels"))
        .token(&token)
        .json(json!({ "ref": "swap", "city_id": amsterdam }))
        .await;
    response.assert_status(422);
    assert_eq!(changed(&response), json!([CHANGED]));
}

/// An unlocked update's dry run checks the key as the update does.
#[laravel::test(app = app)]
async fn an_unlocked_dry_run_checks_the_key(app: Application) {
    let (amsterdam, berlin) = seed(&app).await;
    let token = admin(&app).await;
    let id = parcel(&app, &token, amsterdam).await;
    let write = async |url: String| app.patch(url).token(&token).json(json!({ "city_id": berlin })).await;
    write(format!("{API}/resources/parcels/records/{id}/dry-run"))
        .await
        .assert_status(422);
    write(format!("{API}/resources/parcels/records/{id}"))
        .await
        .assert_status(422);
}
