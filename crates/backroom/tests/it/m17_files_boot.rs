//! The file fields' boot errors.
//! Each test switches one declaration on (a thread-local read by the resource file and the panel;
//! each test runs on its own current-thread runtime) and asserts boot's message.

use std::cell::Cell;

use backroom::prelude::*;
use backroom::schema::Rule;
use laravel::config::filesystems::{DiskConfig, LaravelCloudDisk, LocalDisk, ReadThroughDisk, S3Disk};
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    EmptyAccept,
    MarkupText,
    ImageAndFile,
    PublicNotImage,
    MaxSizeZero,
    UnknownDisk,
    ReadThrough,
    EmptyBucket,
    S3WithoutFeature,
    BadDirectory,
    BadNamespace,
    LongParent,
    PublicWithoutOrigin,
    GatedOnPublic,
    GatedUnderPublic,
    PrivateAlias,
    AliasInOtherSpelling,
    PublicAlias,
    CloudUndeclared,
    CloudDeclaredWithUrl,
    CloudDeclared,
    PrivateRemoteUnknown,
    PrivateRemoteLocal,
    TtlOutOfRange,
    QuotaAboveI64,
    Sortable,
    Rules,
    LinkOnFile,
    LinkReadsFile,
    TitleIsFile,
    ComputedReadsFile,
    NonAtomic,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub image: Option<String>,
    pub manual: Option<String>,
    pub sheet: String,
}

fn storefront(_: &AdminContext, _: Picked<'_, Product>) -> Option<Link> {
    Some(Link::external("https://example.com/p"))
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        if matches!(case(), Case::GatedUnderPublic | Case::PublicAlias) {
            // Only gated fields, so the gated rule (not the public image's overlap) answers.
            f.field(Product::image).image();
        } else {
            f.field(Product::image)
                .image()
                .disk("public")
                .public()
                .directory("products");
        }
        let manual = f.field(Product::manual);
        match case() {
            Case::EmptyAccept => {
                manual.file(Vec::<Accept>::new());
            }
            Case::MarkupText => {
                manual.file(Accept::text(["csv", "svg"]));
            }
            Case::ImageAndFile => {
                manual.file(Accept::PDF).image();
            }
            Case::PublicNotImage => {
                manual.file(Accept::PDF).public();
            }
            Case::MaxSizeZero => {
                manual.file(Accept::PDF).max_size(0);
            }
            Case::UnknownDisk => {
                manual.file(Accept::PDF).disk("nope");
            }
            Case::ReadThrough => {
                manual.file(Accept::PDF).disk("layered");
            }
            Case::EmptyBucket => {
                manual.file(Accept::PDF).disk("cloud-empty");
            }
            Case::S3WithoutFeature => {
                manual.file(Accept::PDF).disk("bucket");
            }
            Case::BadDirectory => {
                manual.file(Accept::PDF).directory("manuals/../etc");
            }
            Case::LongParent => {
                manual.file(Accept::PDF).directory("d".repeat(250));
            }
            Case::PublicWithoutOrigin => {
                manual.image().public().disk("local");
            }
            Case::GatedOnPublic => {
                manual.file(Accept::PDF).disk("public");
            }
            Case::GatedUnderPublic => {
                manual.file(Accept::PDF).disk("inner");
            }
            Case::CloudUndeclared | Case::CloudDeclaredWithUrl | Case::CloudDeclared => {
                manual.file(Accept::PDF).disk("cloud");
            }
            Case::Sortable => {
                manual.file(Accept::PDF).sortable(true);
            }
            Case::Rules => {
                manual.file(Accept::PDF).rules([Rule::MaxLength(80)]);
            }
            Case::LinkOnFile => {
                manual.file(Accept::PDF).link(storefront, Product::name);
            }
            Case::LinkReadsFile => {
                manual.file(Accept::PDF);
                f.field(Product::name).link(storefront, Product::manual);
            }
            Case::ComputedReadsFile => {
                manual.file(Accept::PDF);
                f.computed("manual_name", (Product::manual,), |(manual,): (Option<String>,)| {
                    manual.unwrap_or_default()
                });
            }
            _ => {
                manual.file(Accept::PDF);
            }
        }
        f.field(Product::sheet).file(Accept::PDF);
    }

    fn options(o: &mut Options<Self>) {
        if case() == Case::TitleIsFile {
            o.title(Product::manual);
        }
    }
}

/// A model on a named connection: its `ModelStore` has no `AtomicStore`. Its column is a file
/// field only in [`Case::NonAtomic`].
#[model(connection = "analytics", table = "m17_suppliers")]
#[derive(Admin)]
pub struct Vendor {
    pub id: i64,
    pub name: String,
    pub contract: Option<String>,
}

#[backroom::resource]
impl ModelResource for Vendor {
    fn fields(f: &mut Fields<Self>) {
        f.field(Vendor::id);
        f.field(Vendor::name);
        let contract = f.field(Vendor::contract);
        if case() == Case::NonAtomic {
            contract.file(Accept::PDF);
        }
    }
}

fn disks(config: &mut laravel::config::Config) {
    let disks = &mut config.filesystems.disks;
    disks.insert(
        "layered".to_owned(),
        DiskConfig::ReadThrough(ReadThroughDisk::new("local", "public")),
    );
    disks.insert(
        "cloud-empty".to_owned(),
        DiskConfig::LaravelCloud(LaravelCloudDisk::new("", "https://r2.example.com", "key", "secret")),
    );
    disks.insert(
        "bucket".to_owned(),
        DiskConfig::S3(S3Disk::new("m17-media", "eu-west-1")),
    );
    let cloud = LaravelCloudDisk::new("m17-docs", "https://r2.example.com", "key", "secret");
    let cloud = if case() == Case::CloudDeclaredWithUrl {
        cloud.public_url("https://docs.example.com")
    } else {
        cloud
    };
    disks.insert("cloud".to_owned(), DiskConfig::LaravelCloud(cloud));
    disks.insert(
        "inner".to_owned(),
        DiskConfig::Local(LocalDisk::new("storage/app/public/inner")),
    );
    match case() {
        Case::PrivateAlias => {
            disks.insert(
                "alias".to_owned(),
                DiskConfig::Local(LocalDisk::new("storage/app/private")),
            );
        }
        Case::AliasInOtherSpelling => {
            disks.insert(
                "alias".to_owned(),
                DiskConfig::Local(LocalDisk::new("Storage/App/Private/sub")),
            );
        }
        Case::PublicAlias => {
            disks.insert(
                "alias".to_owned(),
                DiskConfig::Local(LocalDisk::new("storage/app").mount("/files").public()),
            );
        }
        _ => {}
    }
    if case() != Case::GatedUnderPublic {
        disks.remove("inner");
    }
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
        .uploads(|u| match case() {
            Case::BadNamespace => u.namespace("Back Room"),
            Case::CloudDeclared | Case::CloudDeclaredWithUrl => u.private_remote("cloud"),
            Case::PrivateRemoteUnknown => u.private_remote("media"),
            Case::PrivateRemoteLocal => u.private_remote("local"),
            Case::TtlOutOfRange => u.ttl(std::time::Duration::from_secs(60)),
            Case::QuotaAboveI64 => u.per_hour(u64::MAX),
            _ => u,
        })
}

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_config(|config, _| disks(config))
        .with_providers(|providers| {
            providers.add(panel());
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application()
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn boots(case: Case) {
    CASE.set(case);
    if let Err(error) = application().create().boot().await {
        panic!("{case:?} should boot: {error}");
    }
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

const MANUAL: &str = "resource `products`: file field `manual`:";

#[laravel::test]
async fn a_valid_panel_boots_with_a_gated_field_on_laravels_default_local_disk() {
    boots(Case::Valid).await;
}

#[laravel::test]
async fn accept_lists_are_explicit_and_never_markup() {
    let error = boot_error(Case::EmptyAccept).await;
    assert_message(&error, MANUAL);
    assert_message(&error, "needs at least one `Accept`");
    assert_message(&boot_error(Case::MarkupText).await, "can't accept `svg`");
}

#[laravel::test]
async fn image_public_and_size_settings_are_checked() {
    assert_message(
        &boot_error(Case::ImageAndFile).await,
        "`.image()` and `.file(..)` contradict each other",
    );
    assert_message(
        &boot_error(Case::PublicNotImage).await,
        "`.public()` is for `.image()` fields only",
    );
    assert_message(
        &boot_error(Case::MaxSizeZero).await,
        "`max_size` must be 1 byte to 2 GiB",
    );
}

#[laravel::test]
async fn a_file_fields_disk_must_hold_files() {
    assert_message(
        &boot_error(Case::UnknownDisk).await,
        "its disk `nope` isn't defined in `config.filesystems`",
    );
    assert_message(
        &boot_error(Case::ReadThrough).await,
        "its disk `layered` is a read-through disk",
    );
    assert_message(
        &boot_error(Case::EmptyBucket).await,
        "its disk `cloud-empty` has an empty bucket",
    );
    assert_message(
        &boot_error(Case::S3WithoutFeature).await,
        "its disk `bucket` is an S3 disk; enable backroom's `s3` feature",
    );
}

#[laravel::test]
async fn directories_namespaces_and_parents_are_checked() {
    assert_message(
        &boot_error(Case::BadDirectory).await,
        "the directory `manuals/../etc` must be relative",
    );
    assert_message(
        &boot_error(Case::BadNamespace).await,
        "uploads: the namespace `Back Room` must be one [a-z0-9-]{1,32} segment",
    );
    assert_message(
        &boot_error(Case::LongParent).await,
        "the ledger's `parent` holds at most 255",
    );
}

#[laravel::test]
async fn public_needs_an_origin_and_gated_needs_a_private_destination() {
    assert_message(
        &boot_error(Case::PublicWithoutOrigin).await,
        "`.public()` needs a disk with a public origin, and `local` has none",
    );
    assert_message(
        &boot_error(Case::GatedOnPublic).await,
        "its disk `public` is `public: true`",
    );
    assert_message(
        &boot_error(Case::GatedUnderPublic).await,
        "its disk `inner` shares its root with the public disk `public`",
    );
}

#[laravel::test]
async fn no_other_local_disk_may_alias_a_file_fields_root() {
    // Every file on `local` meets the alias; it's one cause, so one problem.
    for case in [Case::PrivateAlias, Case::AliasInOtherSpelling] {
        let error = boot_error(case).await;
        assert_message(&error, "the local disk `alias` overlaps the root of its disk `local`");
        assert!(!error.contains('\n'), "one cause, one problem: {error}");
    }
    // A public alias that contains the gated root fails, though no file field uses it.
    assert_message(
        &boot_error(Case::PublicAlias).await,
        "shares its root with the public disk `alias`",
    );
}

#[laravel::test]
async fn remote_gated_disks_are_declared_private() {
    assert_message(
        &boot_error(Case::CloudUndeclared).await,
        "declare it with `uploads(|u| u.private_remote(\"cloud\"))`",
    );
    assert_message(
        &boot_error(Case::CloudDeclaredWithUrl).await,
        "its disk `cloud` is declared `private_remote` but has a `public_url`",
    );
    boots(Case::CloudDeclared).await;
    assert_message(
        &boot_error(Case::PrivateRemoteUnknown).await,
        "`private_remote(\"media\")` names a disk that `config.filesystems` doesn't define",
    );
    assert_message(
        &boot_error(Case::PrivateRemoteLocal).await,
        "`private_remote(\"local\")` names a disk that isn't an S3 or Laravel Cloud disk",
    );
}

#[laravel::test]
async fn upload_settings_stay_in_range() {
    assert_message(
        &boot_error(Case::TtlOutOfRange).await,
        "uploads: `ttl` must be 1 hour to 7 days",
    );
    assert_message(
        &boot_error(Case::QuotaAboveI64).await,
        "uploads: `per_hour` and `agents_per_hour` must be 1 byte to i64::MAX",
    );
}

#[laravel::test]
async fn a_file_field_is_never_sorted_validated_linked_titled_or_computed_over() {
    assert_message(
        &boot_error(Case::Sortable).await,
        "a file field can't be sortable, filterable or searchable",
    );
    assert_message(
        &boot_error(Case::Rules).await,
        "a file field takes no rules besides `required`",
    );
    assert_message(
        &boot_error(Case::LinkOnFile).await,
        "a file field can't carry a field link",
    );
    assert_message(
        &boot_error(Case::LinkReadsFile).await,
        "the field link of `name` reads it; a link never receives a storage key",
    );
    assert_message(
        &boot_error(Case::TitleIsFile).await,
        "a file field can't be the resource's title column",
    );
    assert_message(
        &boot_error(Case::ComputedReadsFile).await,
        "the computed field `manual_name` reads it",
    );
}

/// Token consumption and file bookkeeping run only in the write pipeline's locked attempt, so a file field
/// on a store without an `AtomicStore` fails boot.
#[laravel::test]
async fn a_file_field_needs_an_atomic_store() {
    let error = boot_error(Case::NonAtomic).await;
    assert_message(&error, "file field `contract`");
    assert_message(&error, "has no AtomicStore");
}
