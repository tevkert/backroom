//! Boot checks of inline fields (code `inline`): each rule names the field and what's wrong, and
//! every problem is reported at once.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    Unregistered,
    NotAModelResource,
    FkNotIntoParent,
    OrderText,
    OrderKey,
    OrderFk,
    OrderReadOnly,
    OrderUnique,
    OrderServer,
    TwoLevels,
    MaxZero,
    MaxOver,
    RefusedKinds,
    Conditional,
    Controller,
    RequiredMissing,
    CallerKey,
    ParentTenant,
    SameChildTwice,
    ListColumn,
    CollectAll,
    ScopedBy,
    NamedConnection,
    ChildTenant,
    SelfInline,
    ExportColumn,
    OrderConditional,
    SplitRoles,
    NeverWritable,
}

/// The resources other than the tenant-bound one are global in the tenancy cases.
fn global_in_tenancy_cases(o: &mut Options<impl ModelResource>) {
    if matches!(case(), Case::ParentTenant | Case::ChildTenant) {
        o.global();
    }
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "m43_boot_parents")]
#[derive(Admin)]
pub struct Parent {
    pub id: i64,
    pub title: String,
    pub team_id: i64,
    pub parent_ref_id: Option<i64>,
    #[belongs_to]
    pub parent_ref: BelongsTo<Option<Parent>>,
}

#[backroom::resource]
impl ModelResource for Parent {
    fn fields(f: &mut Fields<Self>) {
        fn lines(f: &mut Fields<Parent>) -> backroom::InlinePatch<'_, Parent, Child> {
            f.inline_related("lines", Child::parent_id)
        }
        match case() {
            Case::Valid => {
                lines(f)
                    .fields((Child::sku, Child::qty, Child::other_id))
                    .order_by(Child::pos);
            }
            Case::Unregistered => {
                f.inline_related("strays", Stray::parent_id);
            }
            Case::FkNotIntoParent => {
                f.inline_related("lines", Child::other_id).fields(Child::sku);
            }
            Case::OrderText => {
                lines(f).fields(Child::qty).order_by(Child::sku);
            }
            Case::OrderKey => {
                lines(f).fields(Child::sku).order_by(Child::id);
            }
            Case::OrderFk => {
                lines(f).fields(Child::sku).order_by(Child::parent_id);
            }
            Case::OrderReadOnly | Case::OrderUnique | Case::OrderServer => {
                lines(f).fields(Child::sku).order_by(Child::rank);
            }
            Case::TwoLevels => {
                lines(f).fields(Child::sku);
            }
            Case::MaxZero => {
                lines(f).fields(Child::sku).max_items(0);
            }
            Case::MaxOver => {
                lines(f).fields(Child::sku).max_items(51);
            }
            Case::RefusedKinds => {
                lines(f).fields((Child::sku, Child::data, Child::body, Child::note));
            }
            Case::Conditional => {
                lines(f).fields((Child::sku, Child::note));
            }
            Case::Controller => {
                lines(f).fields((Child::sku, Child::qty));
            }
            Case::RequiredMissing => {
                lines(f).fields(Child::qty);
            }
            Case::CallerKey => {
                f.inline_related("codes", Coded::parent_id).fields(Coded::label);
            }
            Case::ParentTenant => {
                lines(f).fields(Child::sku);
            }
            Case::SameChildTwice => {
                lines(f).fields(Child::sku);
                f.inline_related("more_lines", Child::parent_id).fields(Child::qty);
            }
            Case::ListColumn => {
                lines(f).fields(Child::sku);
                f.list((Parent::title, "lines"));
            }
            Case::CollectAll => {
                lines(f)
                    .fields((Child::id, Child::sku))
                    .order_by(Child::sku)
                    .max_items(0);
            }
            Case::ScopedBy => {
                lines(f).fields((Child::sku, Child::other_id));
            }
            Case::NamedConnection => {
                f.inline_related("remotes", Remote::parent_id).fields(Remote::label);
            }
            Case::ChildTenant | Case::OrderConditional => {
                lines(f).fields(Child::sku).order_by(Child::rank);
            }
            Case::SelfInline => {
                f.inline_related("children", Parent::parent_ref_id)
                    .fields(Parent::title);
            }
            Case::ExportColumn => {
                lines(f).fields(Child::sku);
                f.export((Parent::title, "lines"));
            }
            Case::SplitRoles | Case::NeverWritable => {
                lines(f).fields((Child::sku, Child::note));
            }
            Case::NotAModelResource => {}
        }
    }

    fn options(o: &mut Options<Self>) {
        o.title(Parent::title);
        match case() {
            Case::ParentTenant => {
                o.tenant(Parent::team_id);
            }
            Case::ChildTenant => {
                o.global();
            }
            _ => {}
        }
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m43_boot_others")]
#[derive(Admin)]
pub struct Other {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Other {
    fn options(o: &mut Options<Self>) {
        o.title(Other::name);
        global_in_tenancy_cases(o);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m43_boot_children")]
#[derive(Admin)]
pub struct Child {
    pub id: i64,
    pub parent_id: Option<i64>,
    #[belongs_to]
    pub parent: BelongsTo<Option<Parent>>,
    pub other_id: Option<i64>,
    #[belongs_to]
    pub other: BelongsTo<Option<Other>>,
    pub sku: Option<String>,
    pub qty: i64,
    pub pos: Option<i64>,
    pub rank: Option<i64>,
    pub data: Option<serde_json::Value>,
    pub body: Option<String>,
    pub note: Option<String>,
    pub required_note: String,
    pub team_id: i64,
}

#[backroom::resource]
impl ModelResource for Child {
    fn fields(f: &mut Fields<Self>) {
        f.field(Child::qty).default(1_i64);
        f.field(Child::body).markdown();
        if case() != Case::ChildTenant {
            f.field(Child::team_id).default(0_i64);
        }
        if case() != Case::RequiredMissing {
            f.field(Child::required_note).default("n");
        }
        match case() {
            Case::RefusedKinds => {
                f.field(Child::note).file(Accept::PDF);
            }
            Case::OrderReadOnly => {
                f.field(Child::rank).read_only();
            }
            Case::OrderUnique => {
                f.field(Child::rank).rules(rules![unique]);
            }
            Case::OrderServer => {
                f.field(Child::rank).set_on_create(|_| Some(1_i64));
            }
            Case::Conditional => {
                f.field(Child::note).visible_when(field(Child::qty).gt(1_i64));
            }
            Case::Controller => {
                f.field(Child::note).visible_when(field(Child::qty).gt(1_i64));
            }
            Case::RequiredMissing => {
                f.field(Child::required_note).required(true);
            }
            Case::TwoLevels => {
                f.inline_related("grand", Grand::child_id).fields(Grand::name);
            }
            Case::ScopedBy => {
                f.field(Child::other_id).scoped_by(Child::sku, Other::name);
            }
            Case::OrderConditional => {
                f.field(Child::rank).visible_when(field(Child::qty).gt(1_i64));
            }
            Case::SplitRoles => {
                f.field(Child::note).read_roles(["staff"]).write_roles(["pricing"]);
            }
            Case::NeverWritable => {
                f.field(Child::note).hide_on_create().read_only_on_update();
            }
            _ => {}
        }
    }

    fn options(o: &mut Options<Self>) {
        o.title(Child::sku);
        match case() {
            Case::ParentTenant => {
                o.global();
            }
            Case::ChildTenant => {
                o.tenant(Child::team_id);
            }
            _ => {}
        }
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

#[model(table = "m43_boot_grand")]
#[derive(Admin)]
pub struct Grand {
    pub id: i64,
    pub child_id: Option<i64>,
    #[belongs_to]
    pub child: BelongsTo<Option<Child>>,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Grand {
    fn options(o: &mut Options<Self>) {
        global_in_tenancy_cases(o);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A child whose key the caller supplies.
#[model(table = "m43_boot_coded")]
#[derive(Admin)]
pub struct Coded {
    #[key]
    pub code: String,
    pub parent_id: Option<i64>,
    #[belongs_to]
    pub parent: BelongsTo<Option<Parent>>,
    pub label: String,
}

#[backroom::resource]
impl ModelResource for Coded {
    fn options(o: &mut Options<Self>) {
        global_in_tenancy_cases(o);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A child on a named connection.
#[model(table = "m43_boot_remotes", connection = "elsewhere")]
#[derive(Admin)]
pub struct Remote {
    pub id: i64,
    pub parent_id: Option<i64>,
    #[belongs_to]
    pub parent: BelongsTo<Option<Parent>>,
    pub label: String,
}

#[backroom::resource]
impl ModelResource for Remote {
    fn options(o: &mut Options<Self>) {
        global_in_tenancy_cases(o);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// A model with no resource.
#[model(table = "m43_boot_strays")]
pub struct Stray {
    pub id: i64,
    pub parent_id: Option<i64>,
}

/// A hand-written resource with an inline kind (only reachable through `Deserialize`).
struct Handmade {
    store: ModelStore<Other>,
}

impl Resource for Handmade {
    type Store = ModelStore<Other>;

    fn slug(&self) -> &'static str {
        "handmade"
    }
    fn label(&self) -> &'static str {
        "Handmade"
    }
    fn plural_label(&self) -> &'static str {
        "Handmade"
    }
    fn fields(&self) -> Vec<FieldDef> {
        handmade_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

fn handmade_fields() -> Vec<FieldDef> {
    let kind: FieldType = serde_json::from_value(serde_json::json!({
        "type": "inline_related",
        "options": { "child": "children", "fk": "parent_id", "fields": ["sku"], "order_by": null, "max_items": 5 },
    }))
    .expect("an inline kind");
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
        FieldDef::new("lines", kind),
    ]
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
    BackroomPanel::new("m43")
        .admin_roles(["admin"])
        .discover(module_path!())
}

async fn boot_error_with(case: Case, panel: BackroomPanel) -> String {
    CASE.set(case);
    application(panel)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn boot_error(case: Case) -> String {
    boot_error_with(case, panel()).await
}

fn has(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
}

#[laravel::test]
async fn a_valid_inline_field_boots() {
    CASE.set(Case::Valid);
    application(panel()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn the_child_is_one_registered_model_resource() {
    has(
        &boot_error(Case::Unregistered).await,
        "inline field `strays`: `Stray` isn't registered as a resource on this panel",
    );
    CASE.set(Case::NotAModelResource);
    let handmade = boot_error_with(
        Case::NotAModelResource,
        panel().resource(Handmade {
            store: ModelStore::read_only(handmade_fields()),
        }),
    )
    .await;
    has(
        &handmade,
        "inline field `lines`: inline fields are declared with `f.inline_related` on a model resource",
    );
    has(
        &boot_error(Case::CallerKey).await,
        "`codeds`'s key is supplied by the caller; a child's key must be generated",
    );
}

#[laravel::test]
async fn the_foreign_key_points_at_the_parent() {
    has(
        &boot_error(Case::FkNotIntoParent).await,
        "inline field `lines`: `other_id` isn't a relation to `parents`",
    );
}

#[laravel::test]
async fn order_by_is_a_plain_integer_column() {
    for (case, why) in [
        (
            Case::OrderText,
            "`.order_by(..)` names `sku`, which isn't an integer column",
        ),
        (Case::OrderKey, "`.order_by(..)` names `id`, which is the key"),
        (
            Case::OrderFk,
            "`.order_by(..)` names `parent_id`, which is the foreign key",
        ),
        (Case::OrderReadOnly, "`.order_by(..)` names `rank`, which is read-only"),
        (
            Case::OrderUnique,
            "`.order_by(..)` names `rank`, which has a `unique` rule",
        ),
        (
            Case::OrderServer,
            "`.order_by(..)` names `rank`, which is a server value",
        ),
    ] {
        has(&boot_error(case).await, why);
    }
}

#[laravel::test]
async fn rows_are_one_level_deep_and_at_most_fifty() {
    has(
        &boot_error(Case::TwoLevels).await,
        "`childs` has inline fields itself; inline rows are one level deep",
    );
    has(&boot_error(Case::MaxZero).await, "`.max_items(..)` is 1 to 50, not 0");
    has(&boot_error(Case::MaxOver).await, "`.max_items(..)` is 1 to 50, not 51");
}

#[laravel::test]
async fn a_row_edits_plain_columns_only() {
    let refused = boot_error(Case::RefusedKinds).await;
    has(&refused, "`data` is raw JSON, which a row can't edit");
    has(&refused, "`body` is markdown, which a row can't edit");
    // So a row never carries an upload either.
    has(&refused, "`note` is a file field, which a row can't edit");
    has(
        &boot_error(Case::Conditional).await,
        "`note` has a condition, which a row can't evaluate",
    );
    has(
        &boot_error(Case::Controller).await,
        "`qty` controls a condition, which a row can't evaluate",
    );
    has(
        &boot_error(Case::RequiredMissing).await,
        "`childs` requires `required_note` on create; add it to `.fields(..)` or fill it on the server",
    );
}

#[laravel::test]
async fn parent_and_child_agree_and_the_field_stays_off_lists() {
    has(
        &boot_error_with(Case::ParentTenant, panel().tenancy(Tenancy::claim("team_id"))).await,
        "`parents` is tenant-bound and `childs` isn't; both or neither must be",
    );
    has(
        &boot_error(Case::SameChildTwice).await,
        "inline field `more_lines`: another inline field of `parents` already edits `childs`",
    );
    has(
        &boot_error(Case::ListColumn).await,
        "inline field `lines`: it can't be a list column",
    );
}

#[laravel::test]
async fn every_problem_is_reported_at_once() {
    let error = boot_error(Case::CollectAll).await;
    has(&error, "`.max_items(..)` is 1 to 50, not 0");
    has(&error, "`.order_by(..)` names `sku`, which isn't an integer column");
    has(&error, "`id` is the key");
}

#[laravel::test]
async fn scoped_choices_conditions_and_roles_stay_off_rows() {
    let scoped = boot_error(Case::ScopedBy).await;
    has(
        &scoped,
        "`sku` scopes another field's choices (`scoped_by`), which a row can't evaluate",
    );
    has(
        &scoped,
        "`other_id` takes its choices from another field (`scoped_by`), which a row can't evaluate",
    );
    has(
        &boot_error(Case::OrderConditional).await,
        "`.order_by(..)` names `rank`, which has or controls a condition",
    );
    // Read by one role and written by another: an actor holding both edits it.
    CASE.set(Case::SplitRoles);
    application(panel())
        .create()
        .boot()
        .await
        .expect("separate read and write roles boot");
    CASE.set(Case::Valid);
    has(&boot_error(Case::NeverWritable).await, "`note` isn't writable");
}

#[laravel::test]
async fn parent_and_child_share_a_connection_a_tenancy_and_no_self() {
    has(
        &boot_error(Case::NamedConnection).await,
        "inline field `remotes`: `parents` and `remotes` must both be model resources on the default connection to share one write",
    );
    has(
        &boot_error_with(Case::ChildTenant, panel().tenancy(Tenancy::claim("team_id"))).await,
        "`childs` is tenant-bound and `parents` isn't; both or neither must be",
    );
    has(
        &boot_error(Case::SelfInline).await,
        "inline field `children`: a resource can't be its own inline child",
    );
    has(
        &boot_error(Case::ExportColumn).await,
        "inline field `lines`: it can't be an export column",
    );
}
