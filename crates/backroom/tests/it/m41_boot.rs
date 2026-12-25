//! Boot checks of the row affordances: `row_buttons`, `instant` on a hand-written action,
//! `.editable_on_index()` and `.color()`. Each problem names the resource and the rule, and a
//! resource's several problems are all reported.

use std::cell::Cell;
use std::sync::Arc;

use backroom::ModelAction;
use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, model};
use laravel::testing::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    RowButtons,
    FourButtons,
    NotAChoice,
    SevenValues,
    SevenChoices,
    ReadOnly,
    ReadOnlyOnUpdate,
    ServerStamped,
    HideOnUpdate,
    ScopedByParent,
    NotAListColumn,
    Conditional,
    RequiredWhenController,
    Title,
    ColorOnBool,
    Slots,
    Alternatives,
    UnknownIcon,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    North,
    South,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

#[model(table = "m41_depots")]
#[derive(Admin)]
pub struct Depot {
    pub id: i64,
    pub name: String,
    pub region: Region,
    pub tier: i32,
}

#[backroom::resource]
impl ModelResource for Depot {}

#[model(table = "m41_gizmos")]
#[derive(Admin)]
pub struct Gizmo {
    pub id: i64,
    pub title: String,
    pub notes: Option<String>,
    pub featured: bool,
    pub region: Region,
    pub day: Weekday,
    pub level: i32,
    pub tint: Option<String>,
    pub depot_id: Option<i64>,
    #[belongs_to]
    pub depot: BelongsTo<Option<Depot>>,
}

fn site_url(_: &AdminContext, gizmo: Picked<'_, Gizmo>) -> Option<Link> {
    Some(Link::external(format!(
        "https://example.com/{}",
        gizmo.get(Gizmo::title)?
    )))
}

#[backroom::action(mutating, roles("admin"))]
async fn publish(_gizmos: Targets<Gizmo>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(mutating, roles("admin"), show(detail))]
async fn inspect_one(_gizmo: One<Gizmo>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::action(read_only, roles("admin"), standalone(Gizmo))]
async fn sync() -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// An action with an icon from the list.
#[backroom::action(mutating, roles("admin"), icon = "star")]
async fn star(_gizmos: Targets<Gizmo>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// An action whose icon isn't one the panel draws.
#[backroom::action(mutating, roles("admin"), icon = "unicorn")]
async fn unicorn(_gizmos: Targets<Gizmo>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

/// An action named like the `Site` link.
#[backroom::action(read_only, roles("admin"))]
async fn site(_gizmo: One<Gizmo>) -> backroom::Result<Value> {
    Ok(Value::Null)
}

#[backroom::resource]
impl ModelResource for Gizmo {
    fn fields(f: &mut Fields<Self>) {
        f.field(Gizmo::featured).show_on_index().editable_on_index();
        f.field(Gizmo::region).show_on_index().editable_on_index();
        f.field(Gizmo::tint).color();
        // An integer with a few fixed choices is a small enum too.
        if CASE.get() == Case::SevenChoices {
            f.field(Gizmo::level)
                .show_on_index()
                .choices([(0, "A"), (1, "B"), (2, "C"), (3, "D"), (4, "E"), (5, "F"), (6, "G")])
                .editable_on_index();
        } else {
            f.field(Gizmo::level)
                .show_on_index()
                .choices([(0, "Low"), (1, "Mid"), (2, "High")])
                .editable_on_index();
        }
        match CASE.get() {
            Case::NotAChoice => {
                f.field(Gizmo::notes).show_on_index().editable_on_index();
            }
            Case::SevenValues => {
                f.field(Gizmo::day).show_on_index().editable_on_index();
            }
            Case::ReadOnly => {
                f.field(Gizmo::region).read_only();
            }
            Case::ReadOnlyOnUpdate => {
                f.field(Gizmo::featured).read_only_on_update();
            }
            Case::ServerStamped => {
                f.field(Gizmo::featured).set_on_save(|_: &AdminContext| true);
            }
            Case::HideOnUpdate => {
                f.field(Gizmo::featured).hide_on_update();
            }
            Case::ScopedByParent => {
                // The depot picker lists the depots of the gizmo's level.
                f.field(Gizmo::depot_id).scoped_by(Gizmo::level, Depot::tier);
            }
            Case::NotAListColumn => {
                f.field(Gizmo::featured).hide_on_index();
            }
            Case::Conditional => {
                f.field(Gizmo::featured).readonly_when(field(Gizmo::title).eq("locked"));
            }
            Case::RequiredWhenController => {
                f.field(Gizmo::notes).required_when(field(Gizmo::featured).eq(true));
            }
            Case::ColorOnBool => {
                f.field(Gizmo::featured).color();
            }
            _ => {}
        }
    }

    fn options(o: &mut Options<Self>) {
        o.link("Site", site_url, (Gizmo::title,));
        o.link("Detail page", site_url, (Gizmo::title,)).detail_only();
        match CASE.get() {
            Case::Valid => {
                o.row_buttons(["publish", "site_link", "@edit"]);
                o.link("Site link", site_url, (Gizmo::title,));
            }
            Case::FourButtons => {
                o.row_buttons(["publish", "site_link", "@edit", "@view"]);
                o.link("Site link", site_url, (Gizmo::title,));
            }
            Case::RowButtons => {
                o.row_buttons([
                    "publish",
                    "publish",
                    "@delete",
                    "nope",
                    "site",
                    "inspect_one",
                    "sync",
                    "detail_page",
                ]);
            }
            Case::Title => {
                o.title(Gizmo::region);
            }
            Case::Slots => {
                o.row_buttons((
                    ["publish", "site_link", "@edit", "@view"],
                    Vec::<&str>::new(),
                    ["@view", "site_link", "nope"],
                ));
                o.link("Site link", site_url, (Gizmo::title,));
            }
            Case::Alternatives => {
                shared_buttons(o).title(Gizmo::title);
            }
            _ => {}
        }
    }

    fn actions() -> Actions<Self> {
        match CASE.get() {
            Case::RowButtons => actions![publish, inspect_one, sync, site],
            Case::Alternatives => actions![publish, inspect_one, sync, star],
            Case::UnknownIcon => actions![publish, inspect_one, sync, unicorn],
            _ => actions![publish, inspect_one, sync],
        }
    }
}

fn application(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m41").admin_roles(["admin"]).discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn boot_error(case: Case) -> String {
    CASE.set(case);
    application(module_path!())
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
async fn valid_affordances_boot() {
    CASE.set(Case::Valid);
    application(module_path!()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn every_row_buttons_problem_is_reported() {
    let error = boot_error(Case::RowButtons).await;
    has(&error, "row_buttons takes at most 3 places, not 8");
    has(&error, "row_buttons: `publish` is listed twice");
    has(&error, "row_buttons: `@delete` isn't `@edit` or `@view`");
    has(&error, "row_buttons: `nope` is neither an action nor a record link");
    has(
        &error,
        "row_buttons: `site` names both an action and a record link; rename one",
    );
    has(&error, "row_buttons: the action `inspect_one` doesn't show in rows");
    has(&error, "row_buttons: `sync` is a standalone action, which no row shows");
    has(
        &error,
        "row_buttons: the record link `detail_page` shows on the record page only",
    );
    has(&error, "`gizmos`");
}

#[laravel::test]
async fn a_fourth_row_button_is_one_too_many() {
    let error = boot_error(Case::FourButtons).await;
    has(&error, "row_buttons takes at most 3 places, not 4");
    assert_eq!(
        error.matches("row_buttons").count(),
        1,
        "only the count is wrong: {error}"
    );
}

#[laravel::test]
async fn editable_on_index_takes_a_small_choice_the_list_shows() {
    for (case, expected) in [
        (
            Case::NotAChoice,
            "field `notes`: `.editable_on_index()` goes on a boolean, an enum, or an integer with `.choices(..)`",
        ),
        (
            Case::SevenValues,
            "field `day`: `.editable_on_index()` takes at most 6 values; this field has more",
        ),
        (
            Case::SevenChoices,
            "field `level`: `.editable_on_index()` takes at most 6 values; this field has more",
        ),
        (
            Case::ReadOnly,
            "field `region`: `.editable_on_index()` needs a field people may update",
        ),
        (
            Case::ReadOnlyOnUpdate,
            "field `featured`: `.editable_on_index()` needs a field people may update; this one is read-only",
        ),
        (
            Case::ServerStamped,
            "field `featured`: `.editable_on_index()` needs a field people write; the server sets this one",
        ),
        (
            Case::HideOnUpdate,
            "field `featured`: `.editable_on_index()` needs a field the update form has; this one is hidden on update",
        ),
        (
            Case::ScopedByParent,
            "field `level`: `.editable_on_index()` can't go on a field another field's condition or `scoped_by` reads",
        ),
        (
            Case::NotAListColumn,
            "field `featured`: `.editable_on_index()` needs a list column; this field isn't one",
        ),
        (
            Case::Conditional,
            "field `featured`: `.editable_on_index()` can't go on a field with a condition",
        ),
        (
            Case::RequiredWhenController,
            "field `featured`: `.editable_on_index()` can't go on a field another field's condition or `scoped_by` reads",
        ),
        (
            Case::Title,
            "field `region`: `.editable_on_index()` can't go on the title field",
        ),
    ] {
        has(&boot_error(case).await, expected);
    }
}

#[laravel::test]
async fn a_color_goes_on_text() {
    has(&boot_error(Case::ColorOnBool).await, "`.color()` goes on text fields");
}

// --- instant, hand-written ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clash {
    Destructive,
    Confirm,
    Preview,
    Reveals,
    Prefill,
}

#[derive(Clone, Copy)]
struct Hasty(Clash);

impl Action for Hasty {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "hasty"
    }
    fn label(&self) -> &'static str {
        "Hasty"
    }
    fn description(&self) -> &'static str {
        "Runs on one click."
    }
    fn side_effect(&self) -> SideEffect {
        if self.0 == Clash::Destructive {
            SideEffect::Destructive
        } else {
            SideEffect::Mutating
        }
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn instant(&self) -> bool {
        true
    }
    fn confirm_text(&self) -> Option<&'static str> {
        (self.0 == Clash::Confirm).then_some("Sure?")
    }
    fn preview_columns(&self) -> &'static [&'static str] {
        if self.0 == Clash::Preview { &["title"] } else { &[] }
    }
    fn reveals(&self) -> bool {
        self.0 == Clash::Reveals
    }
    fn has_prefill(&self) -> bool {
        self.0 == Clash::Prefill
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Done.")) })
    }
}

impl ModelAction<Gizmo> for Hasty {}

/// A hand-written action that takes an input.
#[derive(Clone, Copy)]
struct Asking;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Note {
    /// The note.
    pub text: String,
}

impl Action for Asking {
    type Input = Note;

    fn name(&self) -> &'static str {
        "asking"
    }
    fn label(&self) -> &'static str {
        "Asking"
    }
    fn description(&self) -> &'static str {
        "Takes a note."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn instant(&self) -> bool {
        true
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Note,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Noted.")) })
    }
}

impl ModelAction<Gizmo> for Asking {}

struct Gizmos {
    store: ModelStore<Gizmo>,
    action: Arc<dyn ErasedAction>,
    fields: Vec<FieldDef>,
    buttons: Vec<String>,
}

fn hand_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("title", FieldType::String),
    ]
}

impl Resource for Gizmos {
    type Store = ModelStore<Gizmo>;

    fn slug(&self) -> &'static str {
        "hand-gizmos"
    }
    fn label(&self) -> &'static str {
        "Gizmo"
    }
    fn plural_label(&self) -> &'static str {
        "Gizmos"
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![Arc::clone(&self.action)]
    }
    fn row_buttons(&self) -> Vec<backroom::RowSlot> {
        self.buttons.iter().cloned().map(Into::into).collect()
    }
}

async fn instant_error(action: Arc<dyn ErasedAction>) -> String {
    hand_error(action, hand_fields(), Vec::new()).await
}

async fn hand_error(action: Arc<dyn ErasedAction>, fields: Vec<FieldDef>, buttons: Vec<String>) -> String {
    let panel = BackroomPanel::new("m41-hand").admin_roles(["admin"]).resource(Gizmos {
        store: ModelStore::<Gizmo>::read_only(fields.clone()),
        action,
        fields,
        buttons,
    });
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn an_instant_action_has_nothing_to_read_or_fill_in() {
    for (clash, expected) in [
        (Clash::Destructive, "be destructive"),
        (Clash::Confirm, "ask for confirmation"),
        (Clash::Preview, "show a preview"),
        (Clash::Reveals, "reveal a secret"),
        (Clash::Prefill, "prefill a form"),
    ] {
        has(
            &instant_error(erase_action(Hasty(clash))).await,
            &format!("action `hasty`: an `instant` action runs on one click, so it can't {expected}"),
        );
    }
    has(
        &instant_error(erase_action(Asking)).await,
        "action `asking`: an `instant` action runs on one click, so it can't take inputs",
    );
}

/// A hand-written resource reaches the same checks: its row buttons, and a cell edited in place
/// on a column it computes or reads through a relation.
#[laravel::test]
async fn a_hand_written_resource_is_checked_alike() {
    let mut fields = hand_fields();
    let mut hot = FieldDef::new("hot", FieldType::Bool).editable_on_index();
    hot.computed = true;
    fields.push(hot);
    let mut linked = FieldDef::new("linked", FieldType::Bool).editable_on_index();
    linked.relation_derived = Some(backroom::schema::RelationDerived::Via);
    fields.push(linked);
    let error = hand_error(
        erase_action(Asking),
        fields,
        vec!["nope".to_owned(), "@delete".to_owned()],
    )
    .await;
    has(&error, "row_buttons: `nope` is neither an action nor a record link");
    has(&error, "row_buttons: `@delete` isn't `@edit` or `@view`");
    has(
        &error,
        "field `hot`: `.editable_on_index()` needs a stored column; this one is derived",
    );
    has(
        &error,
        "field `linked`: `.editable_on_index()` needs a stored column; this one is derived",
    );
    has(&error, "`hand-gizmos`");
}

#[laravel::test]
async fn alternatives_in_one_place_and_icons_boot() {
    CASE.set(Case::Alternatives);
    application(module_path!()).create().boot().await.expect("boots");
}

#[laravel::test]
async fn every_place_problem_is_reported() {
    let error = boot_error(Case::Slots).await;
    has(
        &error,
        "row_buttons: a place takes at most 3 alternatives, not 4 (`publish`, `site_link`, `@edit`, `@view`)",
    );
    has(&error, "row_buttons: a place names no item");
    has(&error, "row_buttons: `site_link` is listed twice");
    has(&error, "row_buttons: `nope` is neither an action nor a record link");
    has(
        &error,
        "row_buttons: `site_link`, `nope` come after `@view` in its place, which every row shows; put them first",
    );
}

/// A helper that sets the row buttons and hands the options back for more.
fn shared_buttons<M>(o: &mut Options<M>) -> &mut Options<M> {
    o.row_buttons((["publish", "star"], "@edit"))
        .icons_only()
        .into_options()
}

#[laravel::test]
async fn an_action_icon_the_panel_doesnt_draw_is_refused() {
    let error = boot_error(Case::UnknownIcon).await;
    has(
        &error,
        "action `unicorn`: unknown icon `unicorn`; use one of activity, archive,",
    );
}
