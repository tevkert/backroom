//! Invalid declarations have to be discovered separately from working imports.
use crate::common;
use backroom::prelude::*;
use laravel::model::{BelongsTo, BelongsToMany, model};

#[model(table = "m28b_cities")]
#[derive(Admin)]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub country_id: i64,
}

#[backroom::resource]
impl ModelResource for Place {
    fn options(o: &mut Options<Self>) {
        o.global();
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m28b_deliveries")]
#[derive(Admin)]
pub struct Broken {
    pub id: i64,
    pub country_id: Option<i64>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<Place>>,
}
#[backroom::resource]
impl ModelResource for Broken {
    fn options(o: &mut Options<Self>) {
        o.global();
        o.import(|i| {
            i.resolve(Self::city_id, Place::name)
                .alias(
                    "city_id.name",
                    ["=Formula", " City_ID ", "_version", "_labels", "Name", " name "],
                )
                .alias("missing", ["No column"]);
        });
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Self::city_id).scoped_by(Self::country_id, Place::country_id);
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    async fn before_save(_: &AdminContext, _: &mut Save<'_, Self>) -> backroom::BackroomResult<()> {
        Ok(())
    }
}

async fn boot_error() -> String {
    common::configure_with(
        common::panel()
            .tenancy(Tenancy::claim("team_id"))
            .discover(module_path!()),
    )
    .create()
    .boot()
    .await
    .expect_err("the declarations must fail at boot")
    .to_string()
}

#[laravel::test]
async fn resolver_boot() {
    let error = boot_error().await;
    for clue in [
        "resolve `city_id` needs a plain submitted or stored controller `country_id` without before_save",
        "=Formula",
        " City_ID ",
        "_version",
        "_labels",
        " name ",
        "missing",
    ] {
        assert!(error.contains(clue), "{clue} missing from {error}");
    }
}

#[model(connection = "analytics", table = "m64_remotes")]
#[derive(Admin)]
pub struct Remote {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Remote {
    fn options(o: &mut Options<Self>) {
        o.global();
    }
}

#[model(table = "m64_invalid")]
#[derive(Admin)]
pub struct Invalid {
    pub id: i64,
    pub team_id: i64,
    pub active: bool,
    pub conditional: Option<i64>,
    pub generated: i64,
    pub tenant_city_id: Option<i64>,
    #[belongs_to]
    pub tenant_city: BelongsTo<Option<Place>>,
    pub optional_city_id: Option<i64>,
    #[belongs_to]
    pub optional_city: BelongsTo<Option<Place>>,
    pub generated_city_id: Option<i64>,
    #[belongs_to]
    pub generated_city: BelongsTo<Option<Place>>,
    pub chain_id: Option<i64>,
    #[belongs_to]
    pub chain: BelongsTo<Option<Place>>,
    pub city_id: Option<i64>,
    #[belongs_to]
    pub city: BelongsTo<Option<Place>>,
    pub remote_id: Option<i64>,
    #[belongs_to]
    pub remote: BelongsTo<Option<Remote>>,
    #[belongs_to_many(table = "m64_invalid_places")]
    pub places: BelongsToMany<Place>,
}

#[backroom::resource]
impl ModelResource for Invalid {
    fn options(o: &mut Options<Self>) {
        o.tenant(Self::team_id);
        o.import(|i| {
            i.alias(Self::active, Vec::<String>::new())
                .alias(
                    Self::city_id,
                    [
                        "  ",
                        "control\tkey",
                        "city_id.name",
                        "_error_message",
                        "city_id_label",
                        "places_truncated",
                    ],
                )
                .alias(Self::chain_id, ["x".repeat(257)])
                .resolve(Self::tenant_city_id, Place::name)
                .resolve(Self::optional_city_id, Place::name)
                .resolve(Self::generated_city_id, Place::name)
                .resolve(Self::city_id, Place::name)
                .resolve(Self::chain_id, Place::name)
                .resolve(Self::remote_id, Remote::name);
        });
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Self::conditional).visible_when(field(Self::active).eq(true));
        f.field(Self::generated).set_on_create(|_| 1_i64);
        f.field(Self::tenant_city_id)
            .scoped_by(Self::team_id, Place::country_id);
        f.field(Self::optional_city_id)
            .scoped_by(Self::conditional, Place::country_id);
        f.field(Self::generated_city_id)
            .scoped_by(Self::generated, Place::country_id);
        f.field(Self::city_id).scoped_by(Self::chain_id, Place::country_id);
        f.many(Self::places);
    }
}

#[laravel::test]
async fn resolver_invalid_declarations() {
    let error = boot_error().await;
    for clue in [
        "alias `active` requires an import column, key, match or declared lookup and at least one spelling",
        "resolve `tenant_city_id` needs a plain submitted or stored controller `team_id`",
        "resolve `optional_city_id` needs a plain submitted or stored controller `conditional`",
        "resolve `generated_city_id` needs a plain submitted or stored controller `generated`",
        "resolve `city_id` needs a plain submitted or stored controller `chain_id`",
        "resolve `remote_id.name` needs the related model on the default connection",
    ] {
        assert!(error.contains(clue), "{clue} missing from {error}");
    }
    for alias in [
        "  ",
        "control\tkey",
        "city_id.name",
        "_error_message",
        "city_id_label",
        "places_truncated",
        &"x".repeat(257),
    ] {
        let clue = format!("invalid, duplicate or reserved alias `{alias}`");
        assert!(error.contains(&clue), "{clue} missing from {error}");
    }
}
