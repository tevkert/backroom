//! Boot checks of `o.reorderable` (code `reorder`): each rule names the column and what's wrong,
//! and every problem is reported at once.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    Text,
    Nullable,
    Narrow,
    Key,
    ReadOnly,
    NotSortable,
    CustomSort,
    Default,
    Unique,
    Conditional,
    Controller,
    WithinText,
    WithinPosition,
    Twice,
    InlineOrdered,
    InlineUnordered,
    CollectAll,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m44_boot_groups")]
#[derive(Admin)]
pub struct Group {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Group {
    fn fields(f: &mut Fields<Self>) {
        f.field(Group::name);
        match case() {
            Case::InlineOrdered => {
                f.inline_related("items", Item::group_id)
                    .fields((Item::title, Item::short, Item::word, Item::flag))
                    .order_by(Item::position);
            }
            Case::InlineUnordered => {
                f.inline_related("items", Item::group_id)
                    .fields((Item::title, Item::short, Item::word, Item::flag));
            }
            _ => {}
        }
    }
}

#[model(table = "m44_boot_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub position: i64,
    pub short: i16,
    pub word: String,
    pub maybe: Option<i64>,
    pub flag: bool,
    pub group_id: Option<i64>,
    #[belongs_to]
    pub group: BelongsTo<Option<Group>>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        f.field(Item::title);
        f.field(Item::short);
        f.field(Item::word);
        f.field(Item::maybe);
        f.field(Item::flag);
        f.field(Item::group_id);
        let position = f.field(Item::position);
        match case() {
            Case::ReadOnly => {
                position.read_only();
            }
            Case::NotSortable => {
                position.sortable(false);
            }
            Case::CustomSort => {
                position.sort_by(Item::short);
            }
            Case::Default => {
                position.default(1_i64);
            }
            Case::Unique => {
                position.rules(rules![unique]);
            }
            Case::Conditional => {
                position.visible_when(field(Item::flag).eq(true));
            }
            Case::CollectAll => {
                position.read_only().default(1_i64);
            }
            _ => {}
        }
        if case() == Case::Controller {
            f.field(Item::word).visible_when(field(Item::position).gt(3_i64));
        }
    }

    fn options(o: &mut Options<Self>) {
        o.title(Item::title);
        match case() {
            Case::Text => {
                o.reorderable(Item::word);
            }
            Case::Nullable => {
                o.reorderable(Item::maybe);
            }
            Case::Narrow => {
                o.reorderable(Item::short);
            }
            Case::Key => {
                o.reorderable(Item::id);
            }
            Case::WithinText => {
                o.reorderable(Item::position).within(Item::word);
            }
            Case::WithinPosition => {
                o.reorderable(Item::position).within(Item::position);
            }
            Case::Twice => {
                o.reorderable(Item::position).within(Item::group_id);
                o.reorderable(Item::position).within(Item::flag);
            }
            Case::CollectAll => {
                o.reorderable(Item::position).within(Item::word);
            }
            _ => {
                o.reorderable(Item::position).within(Item::group_id);
            }
        }
    }
}

fn application(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m44")
        .admin_roles(["admin"])
        .discover(module_path!())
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

fn has(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_valid_declaration_boots() {
    CASE.set(Case::Valid);
    application(panel()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn the_position_is_a_wide_non_null_integer() {
    for (case, column) in [(Case::Text, "word"), (Case::Nullable, "maybe"), (Case::Narrow, "short")] {
        has(
            &boot_error(case).await,
            &format!("resource `items`: the reorder column `{column}` must be a non-null `i32` or `i64` field"),
        );
    }
    has(
        &boot_error(Case::Key).await,
        "the reorder column `id` must be a stored column, not the key",
    );
}

#[laravel::test]
async fn the_position_is_the_kernels_alone() {
    for (case, message) in [
        (Case::ReadOnly, "the reorder column `position` can't be read-only"),
        (Case::NotSortable, "the reorder column `position` must be sortable"),
        (
            Case::CustomSort,
            "the reorder column `position` can't have a custom sort",
        ),
        (
            Case::Default,
            "the reorder column `position` can't have a server value or a default",
        ),
        (Case::Unique, "the reorder column `position` can't be unique"),
        (
            Case::Conditional,
            "the reorder column `position` can't have or control a condition",
        ),
        (
            Case::Controller,
            "the reorder column `position` can't have or control a condition",
        ),
    ] {
        let error = boot_error(case).await;
        has(&error, message);
        has(&error, "reorder");
    }
}

#[laravel::test]
async fn the_partition_compares_alike_everywhere() {
    has(
        &boot_error(Case::WithinText).await,
        "the reorder partition `word` must be an integer, UUID, enum, bool or belongs-to field",
    );
    has(
        &boot_error(Case::WithinPosition).await,
        "the reorder partition `position` must be a stored column other than the key and the position",
    );
    has(
        &boot_error(Case::Twice).await,
        "`reorderable` is declared 2 times; a list has one order",
    );
}

#[laravel::test]
async fn every_problem_is_reported_at_once() {
    let error = boot_error(Case::CollectAll).await;
    has(&error, "can't be read-only");
    has(&error, "can't have a server value or a default");
    has(&error, "the reorder partition `word`");
}

/// An inline list of rows ordered within its parent orders them by their position: a new
/// parent's rows have no partition to be appended to until it is written.
#[laravel::test]
async fn an_inline_list_of_rows_ordered_within_its_parent_orders_by_their_position() {
    CASE.set(Case::InlineOrdered);
    application(panel()).create().boot().await.expect("boots");
    has(
        &boot_error(Case::InlineUnordered).await,
        "inline field `items`: `items` is reorderable within `group_id`, so the inline field must declare `.order_by(position)`",
    );
}
