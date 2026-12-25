//! Boot checks for queued actions: an unknown or discarding queue connection,
//! a model on a named connection, a queued writing action on a custom store, and a start window
//! or timeout out of range each fail boot, naming the resource and the action.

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

#[model(table = "reports", connection = "analytics")]
pub struct Report {
    pub id: i64,
    pub name: String,
}

/// A queued action with a hand-picked spec and side effect.
#[derive(Clone, Copy)]
struct Queued {
    spec: QueueSpec,
    side_effect: SideEffect,
}

impl Action for Queued {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "crunch"
    }
    fn label(&self) -> &'static str {
        "Crunch"
    }
    fn description(&self) -> &'static str {
        "Crunches in the background."
    }
    fn side_effect(&self) -> SideEffect {
        self.side_effect
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(self.spec)
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Crunched.")) })
    }
}

impl ModelAction<Parcel> for Queued {}

fn fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
    ]
}

/// A resource over a model store (on `Parcel`'s default connection, or `Report`'s named one).
struct OnModel<M: laravel::model::Model> {
    store: ModelStore<M>,
    action: Queued,
}

impl<M: laravel::model::Model> Resource for OnModel<M> {
    type Store = ModelStore<M>;

    fn slug(&self) -> &'static str {
        "boxes"
    }
    fn label(&self) -> &'static str {
        "Box"
    }
    fn plural_label(&self) -> &'static str {
        "Boxes"
    }
    fn fields(&self) -> Vec<FieldDef> {
        fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![erase_action(self.action)]
    }
}

/// A store that isn't a model store.
struct Custom;

impl ResourceStore for Custom {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }

    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
}

struct OnCustom {
    action: Queued,
}

impl Resource for OnCustom {
    type Store = Custom;

    fn slug(&self) -> &'static str {
        "feeds"
    }
    fn label(&self) -> &'static str {
        "Feed"
    }
    fn plural_label(&self) -> &'static str {
        "Feeds"
    }
    fn fields(&self) -> Vec<FieldDef> {
        fields()
    }
    fn store(&self) -> &Self::Store {
        &Custom
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        vec![erase_action(self.action)]
    }
}

fn queued(spec: QueueSpec) -> Queued {
    Queued {
        spec,
        side_effect: SideEffect::ReadOnly,
    }
}

fn on_parcels(action: Queued) -> BackroomPanel {
    BackroomPanel::new("boot").resource(OnModel {
        store: ModelStore::<Parcel>::read_only(fields()),
        action,
    })
}

async fn boot(panel: BackroomPanel, queue_connection: &str) -> Result<(), String> {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("QUEUE_CONNECTION", queue_connection),
        ])
        .with_providers(|providers| {
            providers.add(panel);
        })
        .create()
        .boot()
        .await
        .map(drop)
        .map_err(|error| error.to_string())
}

async fn boot_error(panel: BackroomPanel, queue_connection: &str) -> String {
    boot(panel, queue_connection).await.expect_err("booting should fail")
}

#[laravel::test]
async fn a_well_formed_queued_action_boots() {
    boot(on_parcels(queued(QueueSpec::new())), "database")
        .await
        .expect("boots");
    boot(on_parcels(queued(QueueSpec::new().connection("sync"))), "database")
        .await
        .expect("boots on a named connection that keeps or runs jobs");
}

#[laravel::test]
async fn queue_connections_that_never_run_the_job_fail_boot() {
    let discard = boot_error(on_parcels(queued(QueueSpec::new().connection("discard"))), "database").await;
    assert!(
        discard.contains("`boxes`") && discard.contains("`crunch`") && discard.contains("discards jobs"),
        "{discard}"
    );
    let default_discard = boot_error(on_parcels(queued(QueueSpec::new())), "discard").await;
    assert!(default_discard.contains("discards jobs"), "{default_discard}");
    let unknown = boot_error(on_parcels(queued(QueueSpec::new().connection("nope"))), "database").await;
    assert!(
        unknown.contains("`crunch`") && unknown.contains("`nope` isn't configured"),
        "{unknown}"
    );
}

#[laravel::test]
async fn windows_out_of_range_fail_boot() {
    let short = boot_error(on_parcels(queued(QueueSpec::new().start_within(60))), "database").await;
    assert!(short.contains("`crunch`") && short.contains("start_within"), "{short}");
    let long = boot_error(on_parcels(queued(QueueSpec::new().timeout(90_000))), "database").await;
    assert!(long.contains("timeout"), "{long}");
}

#[laravel::test]
async fn queued_actions_need_a_fenceable_store() {
    let named = boot_error(
        BackroomPanel::new("boot").resource(OnModel {
            store: ModelStore::<Report>::read_only(fields()),
            action: queued(QueueSpec::new()),
        }),
        "database",
    )
    .await;
    assert!(
        named.contains("`crunch`") && named.contains("default database connection"),
        "{named}"
    );
    let custom = boot_error(
        BackroomPanel::new("boot").resource(OnCustom {
            action: Queued {
                spec: QueueSpec::new(),
                side_effect: SideEffect::Mutating,
            },
        }),
        "database",
    )
    .await;
    assert!(
        custom.contains("`feeds`") && custom.contains("`crunch`") && custom.contains("model store"),
        "{custom}"
    );
    boot(
        BackroomPanel::new("boot").resource(OnCustom {
            action: queued(QueueSpec::new()),
        }),
        "database",
    )
    .await
    .expect("a read-only queued action on a custom store boots");
}
