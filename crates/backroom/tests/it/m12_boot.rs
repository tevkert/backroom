//! Boot checks over hand-written resources: opaque clauses in metrics, the action-connection
//! rule, totals and per-page options, export limits, search modes, and sort columns.

use crate::common::Article;
use backroom::prelude::*;
use laravel::model::model;
use laravel::testing::prelude::*;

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

/// A configurable resource over `articles`.
#[derive(Default)]
struct Probe {
    fields: Vec<FieldDef>,
    metrics: Vec<MetricDef>,
    totals: Option<Totals>,
    export_limit: Option<Option<u64>>,
}

impl Probe {
    fn with_fields(fields: Vec<FieldDef>) -> Self {
        Self {
            fields,
            ..Self::default()
        }
    }
}

fn base_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer),
        FieldDef::new("title", FieldType::String),
    ]
}

struct ProbeResource {
    probe: Probe,
    store: ModelStore<Article>,
}

impl ProbeResource {
    fn new(probe: Probe) -> Self {
        let fields = if probe.fields.is_empty() {
            base_fields()
        } else {
            probe.fields.clone()
        };
        Self {
            store: ModelStore::read_only(fields),
            probe,
        }
    }
}

impl Resource for ProbeResource {
    type Store = ModelStore<Article>;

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
        if self.probe.fields.is_empty() {
            base_fields()
        } else {
            self.probe.fields.clone()
        }
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn metrics(&self) -> Vec<MetricDef> {
        self.probe.metrics.clone()
    }
    fn totals(&self) -> Totals {
        self.probe.totals.unwrap_or_default()
    }
    fn agent_export_limit(&self) -> Option<u64> {
        self.probe.export_limit.unwrap_or(Some(10_000))
    }
}

fn panel(probe: Probe) -> BackroomPanel {
    BackroomPanel::new("boot")
        .admin_roles(["admin"])
        .resource(ProbeResource::new(probe))
}

#[laravel::test]
async fn metrics_refuse_opaque_clauses_even_over_readable_columns() {
    let metric = Metric::count("Titled")
        .filter(Clause::<Article>::sql((Article::title,), Article::title.eq("x")))
        .into_def();
    let error = boot_error(panel(Probe {
        metrics: vec![metric],
        ..Probe::default()
    }))
    .await;
    assert!(
        error.contains("`probes` metric `Titled`: opaque clauses can't filter metrics yet"),
        "{error}"
    );
}

#[laravel::test]
async fn totals_caps_cover_the_largest_page() {
    let error = boot_error(panel(Probe {
        totals: Some(Totals::UpTo(50)),
        ..Probe::default()
    }))
    .await;
    assert!(
        error.contains("`Totals::UpTo(50)` is below the largest per-page option (100)"),
        "{error}"
    );
}

#[laravel::test]
async fn an_export_limit_of_zero_is_a_policy_question() {
    let error = boot_error(panel(Probe {
        export_limit: Some(Some(0)),
        ..Probe::default()
    }))
    .await;
    assert!(error.contains("use a policy without `Ops::EXPORT`"), "{error}");
}

#[laravel::test]
async fn search_modes_fit_their_kinds() {
    let mut prefix_on_number = base_fields();
    prefix_on_number[0] = FieldDef::new("id", FieldType::Integer).searchable();
    prefix_on_number[0].search_mode = SearchMode::Prefix;
    let error = boot_error(panel(Probe::with_fields(prefix_on_number))).await;
    assert!(
        error.contains("`Prefix` and `Contains` search modes go on text fields"),
        "{error}"
    );

    let mut unsearched = base_fields();
    unsearched[1].search_mode = SearchMode::Exact;
    let error = boot_error(panel(Probe::with_fields(unsearched))).await;
    assert!(error.contains("sets a search mode but isn't searchable"), "{error}");

    let mut dates = base_fields();
    dates.push(FieldDef::new("created_at", FieldType::Timestamp).searchable());
    let error = boot_error(panel(Probe::with_fields(dates))).await;
    assert!(error.contains("`created_at` can't be searchable"), "{error}");
}

#[laravel::test]
async fn sorts_never_read_redacted_or_undeclared_columns() {
    let mut fields = base_fields();
    fields.push(FieldDef::new("internal_notes", FieldType::Text).redact_in_audit());
    fields[1].sortable = true;
    fields[1].sort_reads = vec!["title".into(), "internal_notes".into()];
    fields[1].sort_order = fields[1].sort_reads.clone();
    let error = boot_error(panel(Probe::with_fields(fields))).await;
    assert!(
        error.contains("field `title` sorts by `internal_notes`, which isn't a readable, unredacted field"),
        "{error}"
    );
}

/// A report that lives on another connection.
#[model(connection = "analytics")]
#[derive(Admin)]
pub struct Report {
    pub id: i64,
    pub name: String,
}

#[backroom::resource]
impl ModelResource for Report {
    fn actions() -> Actions<Self> {
        actions![rebuild, peek]
    }
}

/// Rebuilds the reports.
#[backroom::action(mutating, roles("admin"))]
async fn rebuild(_reports: Targets<Report>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Rebuilt."))
}

/// Looks at the reports.
#[backroom::action(read_only, roles("admin"))]
async fn peek(_reports: Targets<Report>) -> backroom::Result<ActionResponse> {
    Ok(ActionResponse::message("Seen."))
}

#[laravel::test]
async fn mutating_actions_need_the_backroom_tables_connection() {
    let error = boot_error(
        BackroomPanel::new("named")
            .admin_roles(["admin"])
            .discover(module_path!()),
    )
    .await;
    assert!(
        error.contains(
            "the action `rebuild` needs its targets checked in the transaction that writes approvals and audit, \
             but `reports` lives on the `analytics` connection and the backroom tables on the default connection. \
             Put the model on the default connection, or make the action `read_only`."
        ),
        "{error}"
    );
}
