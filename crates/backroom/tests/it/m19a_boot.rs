//! Field shape, condition and layout boot errors that need no database. Each test switches one declaration on (a
//! thread-local read by the resource files; each test runs on its own current-thread runtime) and
//! asserts boot's exact message: shapes, a static default that breaks its shape, and
//! the `sort_by_path` break; then conditions; then displays, the toggle and layout.

use std::cell::Cell;
use std::collections::BTreeMap;

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use laravel::db::{Json, col};
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    CapsOnRawJson,
    CapsAndRawJson,
    ItemsZero,
    ItemsOver,
    MultiSelectOverOptions,
    MinOverMax,
    EntriesOver,
    EntriesOnList,
    Sortable,
    Filterable,
    Searchable,
    Unique,
    Rules,
    Display,
    UniqueWithinNamesShaped,
    SortByPath,
    SortByPathRaw,
    DefaultBreaksShape,
    // Conditions.
    CondOrdering,
    CondOpaque,
    CondText,
    CondWide,
    CondEqNull,
    CondEmptyIn,
    CondNullIn,
    CondUntrusted,
    CondEmptyGroup,
    CondLeaves,
    CondDepth,
    CondOnKey,
    CondOnJson,
    CondOnRedacted,
    CondOnServer,
    CondAgentGap,
    CondRoleGap,
    CondMutualRole,
    CondMutualAgent,
    CondAgentReadOnlyController,
    CondChain,
    CondSelf,
    CondRequiredColumn,
    CondClearWithoutWhen,
    CondClearWithDefault,
    CondClearReadOnly,
    CondRequiredHidden,
    CondCustomStore,
    CondNamedConnection,
    // Forms.
    MdAndCode,
    MdAndUrl,
    ToggleSetOnSave,
    TabEmpty,
    TabLong,
    TabTwice,
    TabCollide,
    TabsOver,
    PanelTwice,
    PanelColumnsZero,
    PanelColumnsOver,
    SpanOver,
    SpanZero,
    AsideInTab,
    AsideEmpty,
    TabInPanel,
    TabInTab,
    DisplayTwice,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Web,
    Marketplace,
    Wholesale,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Big {
    pub count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema, laravel::db::Json)]
pub struct Seo {
    pub title: Option<String>,
}

#[model(table = "b19a_items")]
#[derive(Admin)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub tags: Json<Vec<String>>,
    pub channels: Json<Vec<Channel>>,
    pub attributes: Json<BTreeMap<String, String>>,
    pub big: Option<Json<Vec<Big>>>,
    pub seo: Option<Seo>,
}

#[backroom::resource]
impl ModelResource for Item {
    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::Valid => {
                f.field(Item::tags).min_items(1).max_items(500);
                f.field(Item::channels).max_items(3);
                f.field(Item::attributes).min_entries(1).max_entries(200);
                f.field(Item::big).raw_json();
            }
            Case::CapsOnRawJson => {
                f.field(Item::big).max_items(3);
            }
            Case::CapsAndRawJson => {
                f.field(Item::tags).max_items(3).raw_json();
            }
            Case::ItemsZero => {
                f.field(Item::tags).max_items(0);
            }
            Case::ItemsOver => {
                f.field(Item::tags).max_items(501);
            }
            Case::MultiSelectOverOptions => {
                f.field(Item::channels).max_items(4);
            }
            Case::MinOverMax => {
                f.field(Item::tags).min_items(5).max_items(3);
            }
            Case::EntriesOver => {
                f.field(Item::attributes).max_entries(201);
            }
            Case::EntriesOnList => {
                // `max_entries` only compiles on a map column, so a list can't take it (a trybuild
                // case); a map's own `min_entries` over the cap is the runtime twin.
                f.field(Item::attributes).min_entries(51);
            }
            Case::Sortable => {
                f.field(Item::tags).sortable(true);
            }
            Case::Filterable => {
                f.field(Item::tags).filterable(true);
            }
            Case::Searchable => {
                f.field(Item::tags).searchable(true);
            }
            Case::Unique => {
                f.field(Item::tags).rules(rules![unique]);
            }
            Case::Rules => {
                f.field(Item::tags).rules(rules![min(1)]);
            }
            Case::Display => {
                f.field(Item::tags).code();
            }
            Case::UniqueWithinNamesShaped => {
                f.field(Item::code).rules(rules![unique_within(Item::tags)]);
            }
            Case::SortByPath => {
                f.field(Item::name).sort_by_path(Item::seo, "title");
            }
            Case::SortByPathRaw => {
                f.field(Item::name).sort_by_path(Item::seo, "title");
                f.field(Item::seo).raw_json();
            }
            Case::DefaultBreaksShape => {
                f.field(Item::tags)
                    .max_items(2)
                    .default(Json(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]));
            }
            // The condition cases are on `Order`, `Remote` and `Probes`.
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Draft,
    Live,
}

/// The conditions: a controller of each kind, and dependents.
#[model(table = "b19a_orders")]
#[derive(Admin)]
pub struct Order {
    pub id: i64,
    pub gift: bool,
    pub stage: Option<Stage>,
    pub small: i32,
    pub wide: i64,
    pub label: String,
    pub code: String,
    pub tags: Json<Vec<String>>,
    pub note: Option<String>,
    pub secret: Option<String>,
    pub body: String,
}

fn gift() -> Clause<Order> {
    field(Order::gift).eq(true)
}

#[backroom::resource]
impl ModelResource for Order {
    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::CondOrdering => {
                f.field(Order::note).visible_when(field(Order::small).gt(1));
            }
            Case::CondOpaque => {
                f.field(Order::note)
                    .visible_when(Clause::sql((Order::label,), col("label").eq("x".to_owned())));
            }
            Case::CondText => {
                f.field(Order::note).visible_when(field(Order::label).eq("x"));
            }
            Case::CondWide => {
                f.field(Order::note).visible_when(field(Order::wide).eq(1_i64));
            }
            Case::CondEqNull => {
                f.field(Order::note).visible_when(field(Order::stage).eq(None::<Stage>));
            }
            Case::CondEmptyIn => {
                f.field(Order::note)
                    .visible_when(field(Order::small).is_in(Vec::<i32>::new()));
            }
            Case::CondNullIn => {
                f.field(Order::note)
                    .visible_when(field(Order::stage).is_in([Some(Stage::Live), None]));
            }
            Case::CondLeaves => {
                let mut clause = gift();
                for _ in 0..16 {
                    clause = clause | field(Order::small).eq(1);
                }
                f.field(Order::note).visible_when(clause);
            }
            Case::CondDepth => {
                let inner = field(Order::small).eq(1) | field(Order::small).eq(2);
                let clause = gift() & (field(Order::small).eq(3) | (gift() & inner));
                f.field(Order::note).visible_when(gift() | clause);
            }
            Case::CondOnKey => {
                f.field(Order::note).visible_when(field(Order::id).is_not_null());
            }
            Case::CondOnJson => {
                f.field(Order::note).visible_when(field(Order::tags).is_not_null());
            }
            Case::CondOnRedacted => {
                f.field(Order::label).redact();
                f.field(Order::note).visible_when(field(Order::label).is_not_null());
            }
            Case::CondOnServer => {
                f.field(Order::code).default_with(|_| "x".to_owned());
                f.field(Order::note).visible_when(field(Order::code).is_not_null());
            }
            Case::CondAgentGap => {
                f.field(Order::gift).human_only();
                f.field(Order::note).visible_when(gift());
            }
            Case::CondRoleGap => {
                f.field(Order::gift).read_roles(["admin"]);
                f.field(Order::note).visible_when(gift());
            }
            Case::CondMutualRole => {
                f.field(Order::note)
                    .read_roles(["admin"])
                    .visible_when(gift())
                    .clear_when_hidden();
            }
            Case::CondMutualAgent => {
                f.field(Order::secret).human_only().visible_when(gift()).required(true);
            }
            Case::CondAgentReadOnlyController => {
                f.field(Order::gift);
                f.field(Order::secret).visible_when(gift()).required(true);
            }
            Case::CondChain => {
                f.field(Order::note).visible_when(gift());
                f.field(Order::secret).visible_when(field(Order::note).is_not_null());
            }
            Case::CondSelf => {
                f.field(Order::secret).visible_when(field(Order::secret).is_not_null());
            }
            Case::CondRequiredColumn => {
                f.field(Order::body).visible_when(gift());
            }
            Case::CondClearWithoutWhen => {
                f.field(Order::note).clear_when_hidden();
            }
            Case::CondClearWithDefault => {
                f.field(Order::note)
                    .default("x")
                    .visible_when(gift())
                    .clear_when_hidden();
            }
            Case::CondClearReadOnly => {
                f.field(Order::note)
                    .read_only()
                    .visible_when(gift())
                    .clear_when_hidden();
            }
            Case::CondRequiredHidden => {
                f.field(Order::secret)
                    .hide_on_update()
                    .visible_when(gift())
                    .required(true);
            }
            _ => {
                f.field(Order::note).visible_when(gift()).clear_when_hidden();
                f.field(Order::secret)
                    .visible_when(field(Order::stage).is_in([Stage::Live]) & field(Order::small).ne(0))
                    .required(true);
            }
        }
    }
}

/// The forms: displays, a toggle, and layouts.
#[model(table = "b19a_pages")]
#[derive(Admin)]
pub struct Sheet {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub link: String,
    pub note: Option<String>,
    pub published_at: Option<laravel::time::Timestamp>,
}

#[backroom::resource]
impl ModelResource for Sheet {
    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::MdAndCode => {
                f.field(Sheet::body).markdown().code();
            }
            Case::MdAndUrl => {
                f.field(Sheet::body).url().markdown();
            }
            Case::ToggleSetOnSave => {
                f.field(Sheet::published_at)
                    .toggle()
                    .set_on_save(|_| Some(laravel::time::Timestamp::now()));
            }
            Case::TabEmpty => {
                f.tab(" ", |f| {
                    f.field(Sheet::title);
                });
            }
            Case::TabLong => {
                f.tab("A tab whose name goes on for far too long", |f| {
                    f.field(Sheet::title);
                });
            }
            Case::TabTwice => {
                f.tab("Main", |f| {
                    f.field(Sheet::title);
                });
                f.tab("Main", |f| {
                    f.field(Sheet::body);
                });
            }
            Case::TabCollide => {
                f.tab("Shipping & Returns", |f| {
                    f.field(Sheet::title);
                });
                f.tab("Shipping returns", |f| {
                    f.field(Sheet::body);
                });
            }
            Case::TabsOver => {
                for name in ["1", "2", "3", "4", "5", "6", "7", "8", "9"] {
                    f.tab(name, |_| {});
                }
            }
            Case::PanelTwice => {
                f.tab("Main", |f| {
                    f.panel("Basics", |f| {
                        f.field(Sheet::title);
                    });
                });
                f.tab("More", |f| {
                    f.panel("Basics", |f| {
                        f.field(Sheet::body);
                    });
                });
            }
            Case::PanelColumnsZero => {
                f.panel("Basics", |f| {
                    f.field(Sheet::title);
                })
                .columns(0);
            }
            Case::PanelColumnsOver => {
                f.panel("Basics", |f| {
                    f.field(Sheet::title);
                })
                .columns(5);
            }
            Case::SpanOver => {
                f.panel("Basics", |f| {
                    f.field(Sheet::title).span(3);
                });
            }
            Case::SpanZero => {
                f.field(Sheet::title).span(0);
            }
            Case::AsideInTab => {
                f.tab("Main", |f| {
                    f.panel("Status", |f| {
                        f.field(Sheet::note);
                    })
                    .aside();
                });
            }
            Case::AsideEmpty => {
                f.field(Sheet::title);
                f.panel("Status", |_| {}).aside();
            }
            Case::TabInPanel => {
                f.panel("Basics", |f| {
                    f.tab("Main", |f| {
                        f.field(Sheet::title);
                    });
                });
            }
            Case::TabInTab => {
                f.tab("Main", |f| {
                    f.tab("Inner", |f| {
                        f.field(Sheet::title);
                    });
                });
            }
            Case::DisplayTwice => {
                f.panel("A", |f| {
                    f.field(Sheet::title);
                });
                f.panel("B", |f| {
                    f.field(Sheet::title).label("Heading");
                });
            }
            _ => {
                f.tab("Main", |f| {
                    f.panel("Basics", |f| {
                        f.field(Sheet::title).span(2);
                        f.field(Sheet::body).markdown().span_full();
                    })
                    .columns(4);
                });
                f.tab("Links", |f| {
                    f.field(Sheet::link).url();
                });
                f.panel("Status", |f| {
                    f.field(Sheet::published_at).label("Published").toggle();
                })
                .aside();
                f.field(Sheet::title).label("Heading");
            }
        }
    }
}

/// A conditional field on a named connection, whose `ModelStore` isn't atomic.
#[model(connection = "analytics", table = "b19a_remotes")]
#[derive(Admin)]
pub struct Remote {
    pub id: i64,
    pub gift: bool,
    pub count: i64,
    pub flag: bool,
    pub note: Option<String>,
}

/// The same columns on the default connection, whose `ModelStore` is atomic.
#[model(table = "b19a_locals")]
#[derive(Admin)]
pub struct Local {
    pub id: i64,
    pub count: i64,
    pub flag: bool,
    pub note: Option<String>,
}

#[backroom::resource]
impl ModelResource for Remote {
    fn fields(f: &mut Fields<Self>) {
        if case() == Case::CondNamedConnection {
            f.field(Remote::note).visible_when(field(Remote::gift).eq(true));
        }
    }
}

/// A hand-written resource: conditions the builder can't produce (an integer with no trusted
/// range, an empty group) over the default connection, and a store on a named connection,
/// which isn't atomic.
struct Probes<M: laravel::model::Model + 'static> {
    store: ModelStore<M>,
}

fn probe_fields() -> Vec<FieldDef> {
    let mut note = FieldDef::new("note", FieldType::String);
    note.nullable = true;
    note.visible_when = Some(match case() {
        Case::CondUntrusted => FilterExpr::eq("count", 1_i64),
        Case::CondEmptyGroup => FilterExpr::Or(Vec::new()),
        _ => FilterExpr::eq("flag", true),
    });
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("count", FieldType::Integer),
        FieldDef::new("flag", FieldType::Bool),
        note,
    ]
}

impl<M: laravel::model::Model + 'static> Resource for Probes<M>
where
    ModelStore<M>: ResourceStore,
{
    type Store = ModelStore<M>;

    fn slug(&self) -> &'static str {
        "probes"
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        probe_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    // The custom-store case keeps the default (no atomic store); the others are atomic.
    fn atomic_store(&self) -> Option<&dyn backroom::resource::AtomicStore> {
        (case() != Case::CondCustomStore).then_some(&self.store as &dyn backroom::resource::AtomicStore)
    }
}

fn panel() -> BackroomPanel {
    let panel = BackroomPanel::new("m19a-boot")
        .admin_roles(["admin"])
        .discover(module_path!());
    match case() {
        Case::CondUntrusted | Case::CondEmptyGroup => panel.resource(Probes::<Local> {
            store: ModelStore::read_only(probe_fields()),
        }),
        Case::CondCustomStore => panel.resource(Probes::<Remote> {
            store: ModelStore::read_only(probe_fields()),
        }),
        _ => panel,
    }
}

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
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
    application().create().boot().await.expect("boots");
}

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
    assert!(!error.contains('\n'), "one cause, one problem: {error}");
}

#[laravel::test]
async fn caps_in_range_and_raw_json_boot() {
    boots(Case::Valid).await;
}

/// A shape patch on a field that inferred `RawJson`, with the profile's reason.
#[laravel::test]
async fn caps_on_a_raw_json_field_name_the_reason() {
    assert_message(
        &boot_error(Case::CapsOnRawJson).await,
        "field `big`: `max_items` goes on a list or map field, and `big` is raw JSON (`big[].count` is an \
         integer that can go past ±2^53; use `i32` or bound it with `#[schemars(range(..))]`)",
    );
    assert_message(
        &boot_error(Case::CapsAndRawJson).await,
        "field `tags`: `max_items` and `.raw_json()` contradict each other; keep one",
    );
}

/// Caps out of range, over a multi-select's options, or crossing.
#[laravel::test]
async fn caps_stay_in_range() {
    assert_message(
        &boot_error(Case::ItemsZero).await,
        "field `tags`: `max_items(0)` must be 1 to 500",
    );
    assert_message(
        &boot_error(Case::ItemsOver).await,
        "field `tags`: `max_items(501)` must be 1 to 500",
    );
    assert_message(
        &boot_error(Case::MultiSelectOverOptions).await,
        "field `channels`: `max_items(4)` must be 1 to 3, the number of its options",
    );
    assert_message(
        &boot_error(Case::MinOverMax).await,
        "field `tags`: `min_items(5)` is over `max_items(3)`",
    );
    assert_message(
        &boot_error(Case::EntriesOver).await,
        "field `attributes`: `max_entries(201)` must be 1 to 200",
    );
    assert_message(
        &boot_error(Case::EntriesOnList).await,
        "field `attributes`: its entry range is empty: at least 51 but at most 50 (the type's bounds and the caps \
         together)",
    );
}

/// Patches a shaped field can't take, each with the `.raw_json()` fix.
#[laravel::test]
async fn shaped_fields_refuse_scalar_patches() {
    for (case, refused) in [
        (Case::Sortable, "`sortable`"),
        (Case::Filterable, "`filterable`"),
        (Case::Searchable, "`searchable`"),
        (Case::Unique, "`unique`"),
        (Case::Rules, "`rules![..]`"),
        (Case::Display, "a display hint"),
    ] {
        assert_message(
            &boot_error(case).await,
            &format!(
                "field `tags`: {refused} doesn't go on a shaped field; add `.raw_json()` to keep the raw JSON field"
            ),
        );
    }
    assert_message(
        &boot_error(Case::UniqueWithinNamesShaped).await,
        "field `code`: `unique_within` can't name `tags`, a shaped field; add `.raw_json()` to keep the raw JSON \
         field on `tags`",
    );
}

/// A pre-upgrade `sort_by_path` on a typed JSON column fails with the hint, and boots
/// after `.raw_json()`.
#[laravel::test]
async fn sort_by_path_on_a_typed_json_column_needs_raw_json() {
    assert_message(
        &boot_error(Case::SortByPath).await,
        "field `name`: `sort_by_path` reads `seo`, now a shaped field; add `.raw_json()` to keep the raw JSON field",
    );
    boots(Case::SortByPathRaw).await;
}

/// A static default is checked against the same constraints as a request.
#[laravel::test]
async fn a_static_default_that_breaks_its_shape_fails_boot() {
    assert_message(
        &boot_error(Case::DefaultBreaksShape).await,
        "field `tags`: its default doesn't fit: Too many items: at most 2.",
    );
}

// --- conditions ----------------------------------------------------------------------------------

const HINT: &str = "use `validate` for other cross-field checks";

/// Sound conditions boot: a clearing field on a bool, a required one on an enum and a narrow
/// integer.
#[laravel::test]
async fn sound_conditions_boot() {
    boots(Case::Valid).await;
}

/// Operators, controller kinds and literals a condition doesn't take.
#[laravel::test]
async fn conditions_keep_to_the_operators_and_kinds() {
    for (case, expected) in [
        (
            Case::CondOrdering,
            format!("field `note`: conditions don't order values; {HINT}"),
        ),
        (
            Case::CondOpaque,
            format!("field `note`: a condition reads this record's columns, never SQL or relations; {HINT}"),
        ),
        (
            Case::CondText,
            format!(
                "field `note`: `eq` compares bools, enums and narrow integers, and `label` is none; use \
                 `is_null()` / `is_not_null()`, or {HINT}"
            ),
        ),
        (
            Case::CondWide,
            "field `note`: `wide` is a wide integer, so `eq` can't compare it; use an `i32` column or an enum"
                .to_owned(),
        ),
        (
            Case::CondEqNull,
            "field `note`: a condition never compares with `null`; use `field(..).is_null()`".to_owned(),
        ),
        (
            Case::CondEmptyIn,
            "field `note`: an empty `is_in` never holds; list at least one value".to_owned(),
        ),
        (
            Case::CondNullIn,
            "field `note`: a condition never compares with `null`; use `field(..).is_null()`".to_owned(),
        ),
        (
            Case::CondUntrusted,
            "field `note`: `count` is an integer with no trusted range (a custom `FieldDef` or a `JsonSchema` \
             type), so `eq` can't compare it; use an `i32` column or an enum"
                .to_owned(),
        ),
        (
            Case::CondEmptyGroup,
            "field `note`: a condition has an empty group; drop it".to_owned(),
        ),
    ] {
        assert_message(&boot_error(case).await, &expected);
    }
}

/// Over 16 leaves, or nested over 3 deep.
#[laravel::test]
async fn conditions_stay_small() {
    for case in [Case::CondLeaves, Case::CondDepth] {
        assert_message(
            &boot_error(case).await,
            &format!("field `note`: a condition has at most 16 leaves nested at most 3 deep; simplify it, or {HINT}"),
        );
    }
}

/// Controllers that can't control.
#[laravel::test]
async fn controllers_are_plain_stored_columns() {
    for (case, controller, why) in [
        (Case::CondOnKey, "id", "the key"),
        (Case::CondOnJson, "tags", "JSON"),
        (Case::CondOnRedacted, "label", "`redact()`"),
        (Case::CondOnServer, "code", "filled in by the server"),
    ] {
        assert_message(
            &boot_error(case).await,
            &format!(
                "field `note`: `{controller}` can't decide whether it is used: it is {why}; read a stored column \
                 the actor writes, or {HINT}"
            ),
        );
    }
}

/// Read coverage, one way for every conditional field and both ways for a clearing
/// or required one, naming the audience.
#[laravel::test]
async fn controllers_read_cover_their_fields() {
    assert_message(
        &boot_error(Case::CondAgentGap).await,
        "field `note`: everyone who can read it must be able to read `gift`, which decides whether it is used \
         (agents can read `note` but not `gift`); widen `gift`'s read roles or drop its `.human_only()`",
    );
    assert_message(
        &boot_error(Case::CondRoleGap).await,
        "field `note`: everyone who can read it must be able to read `gift`, which decides whether it is used \
         (every role can read `note`, but `gift` only admin); widen `gift`'s read roles or drop its `.human_only()`",
    );
    assert_message(
        &boot_error(Case::CondMutualRole).await,
        "field `note`: everyone who can write `gift` must be able to read `note` (`clear_when_hidden` decides from \
         both; every role can write `gift`, but `note` only admin); give `gift` write roles covered by `note`'s read \
         roles, widen `note`'s read roles, or make `gift` read-only",
    );
    assert_message(
        &boot_error(Case::CondMutualAgent).await,
        "field `secret`: everyone who can write `gift` must be able to read `secret` (`required` decides from both; \
         agents can write `gift` but not read `secret`); give `gift` write roles covered by `secret`'s read roles, \
         widen `secret`'s read roles, or make `gift` read-only",
    );
}

/// Agents that read a controller but can't write it never move it, so the field it decides needs
/// not be theirs to read.
#[laravel::test]
async fn agents_reading_a_controller_need_not_read_its_field() {
    boots(Case::CondAgentReadOnlyController).await;
}

/// A chain, and a field named in its own condition.
#[laravel::test]
async fn conditional_fields_are_not_controllers() {
    assert_message(
        &boot_error(Case::CondChain).await,
        "field `note`: `note` controls another field's condition, so it can't be conditional itself (no chains); \
         make one of them unconditional",
    );
    assert_message(
        &boot_error(Case::CondSelf).await,
        "field `secret`: its condition reads `secret` itself; a condition reads other fields",
    );
}

/// A column the database requires.
#[laravel::test]
async fn a_conditional_field_can_be_left_out() {
    assert_message(
        &boot_error(Case::CondRequiredColumn).await,
        "field `body`: the database requires it (a non-`Option` column), so it can't be left out while hidden; \
         make it `Option<..>` or give it a `default`",
    );
}

/// `clear_when_hidden` and `required` conflicts.
#[laravel::test]
async fn clearing_and_requiring_need_a_shown_field() {
    assert_message(
        &boot_error(Case::CondClearWithoutWhen).await,
        "field `note`: `clear_when_hidden` needs `visible_when`; add a condition or drop it",
    );
    assert_message(
        &boot_error(Case::CondClearWithDefault).await,
        "field `note`: `clear_when_hidden` would clear a value the server fills in; drop the default or server \
         value, or `clear_when_hidden`",
    );
    assert_message(
        &boot_error(Case::CondClearReadOnly).await,
        "field `note`: `clear_when_hidden` on a field the edit form never shows (`read_only` or \
         `hide_on_update`); drop one of them",
    );
    assert_message(
        &boot_error(Case::CondRequiredHidden).await,
        "field `secret`: `required(true)` on a field the edit form never shows (`read_only` or \
         `hide_on_update`); drop one of them",
    );
}

/// A conditional field needs an atomic store.
#[laravel::test]
async fn a_conditional_field_needs_an_atomic_store() {
    for (case, slug) in [
        (Case::CondCustomStore, "probes"),
        (Case::CondNamedConnection, "remotes"),
    ] {
        assert_message(
            &boot_error(case).await,
            &format!(
                "field `note`: a conditional field needs an atomic store, and `{slug}`'s isn't one (a custom \
                 store without `AtomicStore`, or a `ModelStore` on a named connection); drop `visible_when` or use \
                 the default connection"
            ),
        );
    }
}

// --- displays, the toggle, and layout ------------------------------------------------------------

/// A laid-out resource with Markdown, a URL and a toggle boots.
#[laravel::test]
async fn a_sound_layout_boots() {
    boots(Case::Valid).await;
}

/// A field has one display.
#[laravel::test]
async fn a_field_has_one_display() {
    for (case, other) in [(Case::MdAndCode, "`.code()`"), (Case::MdAndUrl, "`.url()`")] {
        assert_message(
            &boot_error(case).await,
            &format!("field `body`: `.markdown()` and {other} are two displays, and a field has one; keep one"),
        );
    }
}

/// A toggle nobody may write.
#[laravel::test]
async fn a_toggle_needs_a_writable_stamp() {
    assert_message(
        &boot_error(Case::ToggleSetOnSave).await,
        "field `published_at`: `.toggle()` is a switch people turn, and `set_on_save` fills it in so nobody may \
         write it; drop one of them",
    );
}

/// Tab names.
#[laravel::test]
async fn tab_names_are_short_unique_and_few() {
    for (case, expected) in [
        (Case::TabEmpty, "a tab has an empty name; name it"),
        (
            Case::TabLong,
            "the tab name \"A tab whose name goes on for far too long\" is over 40 characters; shorten it",
        ),
        (Case::TabTwice, "the tab \"Main\" is declared twice; declare it once"),
        (
            Case::TabCollide,
            "the tabs \"Shipping & Returns\" and \"Shipping returns\" both become `shipping-returns` as keys; rename \
             one",
        ),
        (Case::TabsOver, "9 tabs, and a resource has at most 8; merge some"),
    ] {
        assert_message(&boot_error(case).await, expected);
    }
}

/// Panel names and columns.
#[laravel::test]
async fn panels_are_unique_with_one_to_four_columns() {
    assert_message(
        &boot_error(Case::PanelTwice).await,
        "the panel \"Basics\" is declared twice (panel names are unique across tabs and the top level); rename one",
    );
    for (case, n) in [(Case::PanelColumnsZero, 0), (Case::PanelColumnsOver, 5)] {
        assert_message(
            &boot_error(case).await,
            &format!("the panel \"Basics\" has `columns({n})`, and a panel has 1 to 4"),
        );
    }
}

/// Spans.
#[laravel::test]
async fn spans_fit_their_panel() {
    assert_message(
        &boot_error(Case::SpanOver).await,
        "field `title`: `span(3)` is wider than its panel \"Basics\" (2 columns); lower it, use `span_full()`, or \
         raise the panel's `columns`",
    );
    assert_message(
        &boot_error(Case::SpanZero).await,
        "field `title`: `span(0)`; a field spans 1 to its panel's columns, or use `span_full()`",
    );
}

/// The aside.
#[laravel::test]
async fn an_aside_is_top_level_and_holds_a_field() {
    assert_message(
        &boot_error(Case::AsideInTab).await,
        "the panel \"Status\" is `.aside()` inside the tab \"Main\"; an aside shows on every tab, so declare it at \
         the top level",
    );
    assert_message(
        &boot_error(Case::AsideEmpty).await,
        "the aside panel \"Status\" holds no field; put a field in it or drop it",
    );
}

/// Nesting, and a field declared in two places.
#[laravel::test]
async fn tabs_dont_nest_and_fields_have_one_place() {
    assert_message(
        &boot_error(Case::TabInPanel).await,
        "`f.tab(\"Main\")` is inside `f.panel(\"Basics\")`; a tab holds panels, so move the tab out",
    );
    assert_message(
        &boot_error(Case::TabInTab).await,
        "`f.tab(\"Inner\")` is inside `f.tab(\"Main\")`; tabs don't nest, so move it out",
    );
    assert_message(
        &boot_error(Case::DisplayTwice).await,
        "field `title` is declared in the panel \"A\" and again in the panel \"B\" (`display_twice`); declare it in \
         one place, and patch it elsewhere outside any tab or panel",
    );
}
