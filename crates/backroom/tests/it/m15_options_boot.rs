//! Boot checks for computed options: a hand-written `Action::option_inputs`
//! naming something that isn't an input property, a property that isn't `String`,
//! `Option<String>` or `Vec<String>`, a property with a static `enum`, the same input twice, or
//! any input on an action without one (`NoInput`) fails boot, naming the resource, the action,
//! the input and the fix. A hand-written action that both `reveals` a secret and queues fails
//! boot too (the macro refuses it at compile time).

use std::sync::Arc;

use backroom::prelude::*;
use backroom::{ModelAction, QueueSpec};
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[model(table = "m15_parcels")]
pub struct Parcel {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Fast.
    Fast,
    /// Thorough.
    Thorough,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct PickInput {
    /// A parser.
    pub parser: String,
    /// A fallback.
    pub fallback: Option<String>,
    /// Tags.
    pub tags: Vec<String>,
    /// A count.
    pub count: i64,
    /// A ratio.
    pub ratio: f64,
    /// A mode, from a static list.
    pub mode: Mode,
}

async fn none(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(Vec::new())
}

/// An action with hand-picked option inputs, with or without an input struct.
#[derive(Clone, Copy)]
struct Picky {
    inputs: &'static [&'static str],
}

macro_rules! picky {
    ($name:ident, $input:ty) => {
        #[derive(Clone, Copy)]
        struct $name(Picky);

        impl Action for $name {
            type Input = $input;

            fn name(&self) -> &'static str {
                "pick"
            }
            fn label(&self) -> &'static str {
                "Pick"
            }
            fn description(&self) -> &'static str {
                "Picks from computed options."
            }
            fn side_effect(&self) -> SideEffect {
                SideEffect::ReadOnly
            }
            fn allowed_roles(&self) -> &'static [&'static str] {
                &["admin"]
            }
            fn option_inputs(&self) -> &'static [&'static str] {
                self.0.inputs
            }
            fn options<'a>(
                &'a self,
                _: &'a str,
                ctx: &'a AdminContext,
            ) -> BoxFuture<'a, Result<Vec<Choice>, BackroomError>> {
                Box::pin(none(ctx))
            }
            fn run<'a>(
                &'a self,
                _: &'a AdminContext,
                _: Vec<String>,
                _: $input,
            ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
                Box::pin(async { Ok(ActionResponse::message("Picked.")) })
            }
        }

        impl ModelAction<Parcel> for $name {}
    };
}

picky!(WithInput, PickInput);
picky!(WithoutInput, NoInput);

struct Parcels {
    store: ModelStore<Parcel>,
    action: Arc<dyn ErasedAction>,
}

impl Resource for Parcels {
    type Store = ModelStore<Parcel>;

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
        fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![Arc::clone(&self.action)]
    }
}

fn fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
    ]
}

fn panel(action: Arc<dyn ErasedAction>) -> BackroomPanel {
    BackroomPanel::new("boot").resource(Parcels {
        store: ModelStore::<Parcel>::read_only(fields()),
        action,
    })
}

async fn boot(panel: BackroomPanel) -> Result<(), String> {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

fn with_input(inputs: &'static [&'static str]) -> Arc<dyn ErasedAction> {
    erase_action(WithInput(Picky { inputs }))
}

async fn boot_error(action: Arc<dyn ErasedAction>) -> String {
    boot(panel(action)).await.expect_err("booting should fail")
}

/// The error names the resource, the action, the input, and says what to do.
fn names(error: &str, input: &str, fix: &str) {
    assert!(
        error.contains("`parcels`") && error.contains("`pick`") && error.contains(&format!("`{input}`")),
        "{error}"
    );
    assert!(error.contains(fix), "{error}");
}

#[laravel::test]
async fn string_option_and_vec_inputs_boot() {
    boot(panel(with_input(&["parser", "fallback", "tags"])))
        .await
        .expect("String, Option<String> and Vec<String> inputs take computed options");
}

#[laravel::test]
async fn an_input_that_isnt_a_property_fails_boot() {
    names(
        &boot_error(with_input(&["nope"])).await,
        "nope",
        "isn't an input property",
    );
}

#[laravel::test]
async fn an_input_of_another_type_fails_boot() {
    // An integer takes options (they are compared as integers); a float doesn't.
    names(&boot_error(with_input(&["ratio"])).await, "ratio", "`Vec<i64>`");
}

#[laravel::test]
async fn an_input_with_a_static_enum_fails_boot() {
    names(&boot_error(with_input(&["mode"])).await, "mode", "static `enum`");
}

#[laravel::test]
async fn the_same_input_twice_fails_boot() {
    names(&boot_error(with_input(&["parser", "parser"])).await, "parser", "twice");
}

#[laravel::test]
async fn options_on_an_action_without_input_fail_boot() {
    let error = boot_error(erase_action(WithoutInput(Picky { inputs: &["parser"] }))).await;
    names(&error, "parser", "NoInput");
}

/// A hand-written action that reveals a secret from a queued run.
#[derive(Clone, Copy)]
struct QueuedReveal;

impl Action for QueuedReveal {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "rotate"
    }
    fn label(&self) -> &'static str {
        "Rotate"
    }
    fn description(&self) -> &'static str {
        "Shows a new key."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new())
    }
    fn reveals(&self) -> bool {
        true
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Rotated.")) })
    }
}

impl ModelAction<Parcel> for QueuedReveal {}

#[laravel::test]
async fn a_queued_action_that_reveals_fails_boot() {
    let error = boot_error(erase_action(QueuedReveal)).await;
    assert!(
        error.contains("`parcels`") && error.contains("`rotate`") && error.contains("can't be queued"),
        "{error}"
    );
}
