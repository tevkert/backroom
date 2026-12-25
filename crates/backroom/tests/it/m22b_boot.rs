//! Tenancy's boot errors that need no database. Each test switches one
//! declaration on (a thread-local read by the resources; each test runs on its own current-thread
//! runtime) and asserts boot's message.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    Undeclared,
    GlobalBelongsTo,
    GlobalMany,
    GlobalRelatedList,
    PivotBacksResource,
    PublicFile,
    PublicAcrossTenants,
    OwnerIsTenant,
    NullableTenant,
    GlobalThroughTenantPivot,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m22b_boot_sites")]
#[derive(Admin)]
pub struct Site {
    pub id: i64,
    pub team_id: i64,
    pub other_team: Option<i64>,
    pub name: String,
    pub logo: Option<String>,
    #[belongs_to_many(table = "m22b_boot_site_tags")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Site {
    fn options(o: &mut Options<Self>) {
        match case() {
            Case::Undeclared => {}
            Case::NullableTenant => {
                o.tenant(Site::other_team);
            }
            Case::OwnerIsTenant => {
                o.tenant(Site::team_id).owned_by(Site::team_id);
            }
            Case::GlobalThroughTenantPivot => {
                o.global();
            }
            _ => {
                o.tenant(Site::team_id);
            }
        }
    }

    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::PublicFile => {
                f.field(Site::logo).image().disk("public").public();
            }
            Case::PublicAcrossTenants => {
                f.field(Site::logo).image().disk("public").public_across_tenants();
            }
            _ => {
                f.field(Site::logo).image();
            }
        }
        let tags = f.many(Site::tags);
        if case() != Case::PivotBacksResource {
            tags.read_only();
        }
    }
}

#[model(table = "m22b_boot_tags")]
#[derive(Admin)]
pub struct Tag {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Tag {
    fn options(o: &mut Options<Self>) {
        if case() == Case::GlobalThroughTenantPivot {
            o.global();
        } else {
            o.tenant(Tag::team_id);
        }
    }
}

/// The pivot of `Site::tags`, also a (global) resource of its own.
#[model(table = "m22b_boot_site_tags")]
#[derive(Admin)]
pub struct SiteTag {
    pub id: i64,
    pub team_id: i64,
    pub site_id: i64,
    pub tag_id: i64,
}

#[backroom::resource]
impl ModelResource for SiteTag {
    fn options(o: &mut Options<Self>) {
        if case() == Case::GlobalThroughTenantPivot {
            o.tenant(SiteTag::team_id);
        } else {
            o.global();
        }
    }
}

/// Reference data that is global in one case, and then reaches the tenant-bound sites.
#[model(table = "m22b_boot_regions")]
#[derive(Admin)]
pub struct Region {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub site_id: Option<i64>,
    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
}

#[backroom::resource]
impl ModelResource for Region {
    fn options(o: &mut Options<Self>) {
        if case() == Case::GlobalBelongsTo {
            o.global();
        } else {
            o.tenant(Region::team_id);
        }
    }
}

/// Global in one case, and then reaches the tenant-bound tags through a many field.
#[model(table = "m22b_boot_zones")]
#[derive(Admin)]
pub struct Zone {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    #[belongs_to_many(table = "m22b_boot_zone_tags")]
    pub tags: BelongsToMany<Tag>,
}

#[backroom::resource]
impl ModelResource for Zone {
    fn options(o: &mut Options<Self>) {
        if case() == Case::GlobalMany {
            o.global();
        } else {
            o.tenant(Zone::team_id);
        }
    }

    fn fields(f: &mut Fields<Self>) {
        f.many(Zone::tags).read_only();
    }
}

/// Global in one case, and then lists the tenant-bound plots on its page.
#[model(table = "m22b_boot_areas")]
#[derive(Admin)]
pub struct Area {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Area {
    fn options(o: &mut Options<Self>) {
        if case() == Case::GlobalRelatedList {
            o.global();
        } else {
            o.tenant(Area::team_id);
        }
        o.related(Plot::area_id);
    }
}

#[model(table = "m22b_boot_plots")]
#[derive(Admin)]
pub struct Plot {
    pub id: i64,
    pub team_id: i64,
    pub name: String,
    pub area_id: Option<i64>,
    #[belongs_to]
    pub area: BelongsTo<Option<Area>>,
}

#[backroom::resource]
impl ModelResource for Plot {
    fn options(o: &mut Options<Self>) {
        o.tenant(Plot::team_id);
    }
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("main")
        .admin_roles(["admin"])
        .tenancy(Tenancy::claim("team_id").exempt(["platform"]))
        .discover(module_path!())
}

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel());
        })
}

async fn boot(case: Case) -> Result<(), String> {
    CASE.set(case);
    application()
        .create()
        .boot()
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn assert_refused(result: Result<(), String>, expected: &str) {
    let error = result.expect_err("booting should fail");
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
    assert!(!error.contains('\n'), "one cause, one problem: {error}");
}

#[laravel::test]
async fn a_valid_tenancy_boots() {
    boot(Case::Valid).await.expect("boots");
}

#[laravel::test]
async fn every_resource_declares_its_tenancy() {
    assert_refused(boot(Case::Undeclared).await, "every resource declares");
}

#[laravel::test]
async fn the_tenant_column_is_a_plain_stamped_column() {
    assert_refused(boot(Case::NullableTenant).await, "must be a non-null column");
    assert_refused(boot(Case::OwnerIsTenant).await, "both the owner and the tenant column");
}

#[laravel::test]
async fn global_resources_reach_no_tenant_bound_one() {
    assert_refused(
        boot(Case::GlobalBelongsTo).await,
        "can't reach the tenant-bound `sites` (field `site_id`)",
    );
    assert_refused(
        boot(Case::GlobalMany).await,
        "can't reach the tenant-bound `tags` (field `tags`)",
    );
    assert_refused(
        boot(Case::GlobalRelatedList).await,
        "can't reach the tenant-bound `plots` (a related list)",
    );
}

#[laravel::test]
async fn a_writable_pivot_backs_no_resource() {
    assert_refused(
        boot(Case::PivotBacksResource).await,
        "writes the pivot table `m22b_boot_site_tags`, which also backs the resource `site-tags`",
    );
}

#[laravel::test]
async fn a_global_relation_reads_no_tenant_pivot() {
    assert_refused(
        boot(Case::GlobalThroughTenantPivot).await,
        "goes through the pivot table `m22b_boot_site_tags`, which backs the tenant-bound resource `site-tags`",
    );
}

#[laravel::test]
async fn public_files_on_tenant_bound_resources_say_so() {
    assert_refused(boot(Case::PublicFile).await, "`.public_across_tenants()`");
    boot(Case::PublicAcrossTenants)
        .await
        .expect("a public file that says `.public_across_tenants()` boots");
}
