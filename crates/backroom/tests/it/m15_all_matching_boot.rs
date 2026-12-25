//! Boot checks for `max_targets`: a hand-written `Action::max_targets`
//! out of 1..=1,000, above 100 without `queued`, above 100 on an action that doesn't run on
//! records, or above 100 on a store that can't select keys (`list_keys`) fails boot, naming the
//! resource and the action.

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

/// An action with a hand-picked `max_targets`, queue, and target.
#[derive(Clone, Copy)]
struct Wide {
    max: usize,
    queue: Option<QueueSpec>,
    target: ActionTarget,
}

impl Action for Wide {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "sweep_all"
    }
    fn label(&self) -> &'static str {
        "Sweep all"
    }
    fn description(&self) -> &'static str {
        "Sweeps every matching record."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn target(&self) -> ActionTarget {
        self.target
    }
    fn queue(&self) -> Option<QueueSpec> {
        self.queue
    }
    fn max_targets(&self) -> usize {
        self.max
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Swept.")) })
    }
}

impl ModelAction<Parcel> for Wide {}

fn wide(max: usize) -> Wide {
    Wide {
        max,
        queue: Some(QueueSpec::new()),
        target: ActionTarget::Records,
    }
}

fn fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
    ]
}

struct OnModel {
    store: ModelStore<Parcel>,
    action: Wide,
}

impl Resource for OnModel {
    type Store = ModelStore<Parcel>;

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

/// A store that can read records but not select keys.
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
    action: Wide,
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

fn on_parcels(action: Wide) -> BackroomPanel {
    BackroomPanel::new("boot").resource(OnModel {
        store: ModelStore::<Parcel>::read_only(fields()),
        action,
    })
}

async fn boot(panel: BackroomPanel) -> Result<(), String> {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("QUEUE_CONNECTION", "database"),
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

async fn boot_error(panel: BackroomPanel) -> String {
    boot(panel).await.expect_err("booting should fail")
}

#[laravel::test]
async fn max_targets_in_range_on_a_queued_records_action_boots() {
    boot(on_parcels(wide(1_000))).await.expect("boots");
    boot(on_parcels(Wide {
        max: 10,
        queue: None,
        target: ActionTarget::Records,
    }))
    .await
    .expect("a lower cap needs no queue");
}

#[laravel::test]
async fn max_targets_out_of_range_fails_boot() {
    for max in [0, 1_001] {
        let error = boot_error(on_parcels(wide(max))).await;
        assert!(
            error.contains("`boxes`") && error.contains("`sweep_all`") && error.contains("max_targets"),
            "{max}: {error}"
        );
    }
}

#[laravel::test]
async fn max_targets_above_100_needs_queued_records() {
    let unqueued = boot_error(on_parcels(Wide {
        max: 500,
        queue: None,
        target: ActionTarget::Records,
    }))
    .await;
    assert!(
        unqueued.contains("`sweep_all`") && unqueued.contains("queued"),
        "{unqueued}"
    );
    let single = boot_error(on_parcels(Wide {
        max: 500,
        queue: Some(QueueSpec::new()),
        target: ActionTarget::Single,
    }))
    .await;
    assert!(single.contains("`sweep_all`") && single.contains("records"), "{single}");
}

#[laravel::test]
async fn max_targets_above_100_needs_a_store_that_selects_keys() {
    let error = boot_error(BackroomPanel::new("boot").resource(OnCustom { action: wide(200) })).await;
    assert!(
        error.contains("`feeds`") && error.contains("`sweep_all`") && error.contains("list_keys"),
        "{error}"
    );
    boot(BackroomPanel::new("boot").resource(OnCustom { action: wide(100) }))
        .await
        .expect("up to 100 targets need no key selection");
}
