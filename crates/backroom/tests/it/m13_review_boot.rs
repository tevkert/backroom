//! Boot checks for names and connections: `@` names belong to the built-ins, and a soft-deleting resource on
//! a named connection is told how to fix it.

use crate::common;

use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

async fn boot_error(panel: BackroomPanel) -> String {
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

/// An archive that lives on another connection and keeps deleted rows.
#[model(connection = "analytics", table = "m13_archive")]
#[derive(Admin)]
pub struct Archive {
    pub id: i64,
    pub name: String,
    pub deleted_at: Option<Timestamp>,
}

#[backroom::resource]
impl ModelResource for Archive {}

#[laravel::test]
async fn soft_deletes_on_a_named_connection_point_to_hard_deletes() {
    let error = boot_error(
        BackroomPanel::new("named")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .await;
    assert!(
        error.contains("Put the model on the default connection, or opt out with `o.hard_deletes()`."),
        "{error}"
    );
    assert!(!error.contains("read_only"), "{error}");
}

struct Sync;

impl Action for Sync {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "@sync"
    }
    fn label(&self) -> &'static str {
        "Sync"
    }
    fn description(&self) -> &'static str {
        "Syncs."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::default()) })
    }
}

/// The common articles with one action named like a built-in.
struct Synced {
    store: ModelStore<common::Article>,
}

impl Resource for Synced {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "articles"
    }
    fn label(&self) -> &'static str {
        "Article"
    }
    fn plural_label(&self) -> &'static str {
        "Articles"
    }
    fn fields(&self) -> Vec<FieldDef> {
        common::article_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<std::sync::Arc<dyn ErasedAction>> {
        vec![erase_action(Sync)]
    }
}

#[laravel::test]
async fn user_actions_cant_take_built_in_names() {
    let error = boot_error(BackroomPanel::new("at").admin_roles(["admin"]).resource(Synced {
        store: ModelStore::read_only(common::article_fields()),
    }))
    .await;
    assert!(
        error.contains("the action `@sync`: names starting with `@` are the kernel's built-ins; rename it"),
        "{error}"
    );
}
