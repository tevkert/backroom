//! The record link boot errors. Each test switches one declaration on
//! (a thread-local read by the resource file; each test runs on its own current-thread runtime)
//! and asserts boot's message.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    BadName,
    UnnamedLabel,
    DuplicateName,
    RemovedColumn,
    RedactedColumn,
    FileColumn,
    PrimaryRowOnly,
    TwoPrimaries,
    PrimaryAction,
    Nowhere,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m17_gadgets")]
#[derive(Admin)]
pub struct Gadget {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub team: String,
    pub code: String,
    pub secret: String,
    pub parent: Option<i64>,
    pub deleted_at: Option<Timestamp>,
}

fn shop(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    Some(Link::external(format!(
        "https://shop.example.com/p/{}",
        gadget.get(Gadget::sku)?
    )))
}

fn by_code(_: &AdminContext, gadget: Picked<'_, Gadget>) -> Option<Link> {
    Some(Link::external(format!(
        "https://codes.example.com/{}",
        gadget.get(Gadget::code)?
    )))
}

#[backroom::resource]
impl ModelResource for Gadget {
    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::RemovedColumn => f.remove(Gadget::code),
            Case::RedactedColumn => {
                f.field(Gadget::code).redact();
            }
            Case::FileColumn => {
                f.field(Gadget::code).file(Accept::PDF);
            }
            _ => {}
        }
    }

    fn options(o: &mut Options<Self>) {
        let first = o.link("View in shop", shop, (Gadget::sku,));
        match case() {
            Case::BadName => {
                first.name("View-Shop");
            }
            Case::PrimaryRowOnly => {
                first.primary().row_only();
            }
            Case::Nowhere => {
                first.row_only().detail_only();
            }
            Case::TwoPrimaries => {
                first.primary();
            }
            _ => {}
        }
        match case() {
            Case::UnnamedLabel => {
                o.link("Открыть", shop, (Gadget::sku,));
            }
            Case::DuplicateName => {
                o.link("View in shop!", shop, (Gadget::sku,));
            }
            Case::TwoPrimaries | Case::PrimaryAction => {
                o.link("By code", by_code, (Gadget::code,)).primary();
            }
            _ => {
                o.link("By code", by_code, (Gadget::code,));
            }
        }
    }

    fn actions() -> Actions<Self> {
        if case() == Case::PrimaryAction {
            actions![boost]
        } else {
            actions![nudge]
        }
    }
}

/// A primary record action.
#[backroom::action(mutating, roles("admin"), primary)]
async fn boost(_gadget: One<Gadget>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Boosted."))
}

/// A plain record action.
#[backroom::action(mutating, roles("admin"))]
async fn nudge(_gadget: One<Gadget>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Nudged."))
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m17")
        .admin_roles(["admin"])
        .discover(module_path!())
}

fn application(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application(panel())
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn valid_record_links_boot() {
    CASE.set(Case::Valid);
    application(panel()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn names_match_the_pattern_and_are_unique() {
    assert_message(
        &boot_error(Case::BadName).await,
        "record link `View-Shop` (\"View in shop\"): a name is 1 to 40 of `a-z`, `0-9` and `_`",
    );
    assert_message(
        &boot_error(Case::UnnamedLabel).await,
        "record link `` (\"Открыть\"): a name is 1 to 40 of `a-z`, `0-9` and `_`; give it `.name(..)`",
    );
    assert_message(
        &boot_error(Case::DuplicateName).await,
        "record link `view_in_shop` is declared twice",
    );
}

#[laravel::test]
async fn columns_are_readable_fields() {
    assert_message(
        &boot_error(Case::RemovedColumn).await,
        "record link `by_code` reads `code`, which isn't a field of the resource",
    );
    assert_message(
        &boot_error(Case::RedactedColumn).await,
        "record link `by_code` reads `code`, which is write-only or redacted",
    );
}

#[laravel::test]
async fn no_record_link_receives_a_storage_key() {
    assert_message(
        &boot_error(Case::FileColumn).await,
        "the record link `by_code` reads it; a link never receives a storage key",
    );
}

#[laravel::test]
async fn one_primary_slot_on_the_record_page() {
    assert_message(
        &boot_error(Case::PrimaryRowOnly).await,
        "record link `view_in_shop`: a primary link needs the detail placement (drop `.row_only()`)",
    );
    assert_message(
        &boot_error(Case::TwoPrimaries).await,
        "only one record link can be primary",
    );
    assert_message(
        &boot_error(Case::PrimaryAction).await,
        "record link `by_code` is primary, and so is the action `boost`: the record page has one primary slot",
    );
    assert_message(
        &boot_error(Case::Nowhere).await,
        "record link `view_in_shop` shows nowhere: `.row_only()` and `.detail_only()` exclude each other",
    );
}
