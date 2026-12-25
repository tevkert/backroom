//! Boot reports every configuration problem at once, each with its location. One problem
//! reads exactly as before; several come numbered under one header, each line the text that
//! problem gives alone. Checks whose input an earlier problem left incomplete are skipped, so one
//! mistake is reported once.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use backroom::boot::Problems;
use backroom::prelude::*;
use backroom::schema::{Display, FieldDef, FieldType};
use laravel::testing::prelude::*;

use crate::common::{self, Article};

const MAIN: &str = "backroom panel `main`";

// --- Booting ---------------------------------------------------------------------------------------

async fn boot_on(panels: Vec<BackroomPanel>, database_url: &str) -> Result<(), String> {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", database_url)])
        .with_providers(|providers| {
            for panel in panels {
                providers.add(panel);
            }
        })
        .create()
        .boot()
        .await
        .map_err(|error| {
            let error = error.to_string();
            error
                .strip_prefix("booting `backroom::BackroomPanel` failed: ")
                .map_or(error.clone(), str::to_owned)
        })
}

async fn boot(panels: Vec<BackroomPanel>) -> Result<(), String> {
    boot_on(panels, "sqlite::memory:").await
}

async fn boot_error(panels: Vec<BackroomPanel>) -> String {
    boot(panels).await.expect_err("booting should fail")
}

/// The numbered report of `lines`, as boot renders several problems.
fn report(lines: &[&str]) -> String {
    let mut out = format!("backroom boot failed with {} configuration problems:", lines.len());
    for (index, line) in lines.iter().enumerate() {
        out.push_str(&format!("\n  {}. {line}", index + 1));
    }
    out
}

/// A panel `id` at `/id`.
fn panel(id: &str) -> BackroomPanel {
    BackroomPanel::new(id).id(id).web_path(format!("/{id}"))
}

/// Asserts the two-siblings contract: each sibling alone fails with one line, and both together
/// give exactly those two lines, numbered, under the header.
async fn assert_siblings(case: &str, build: impl Fn(bool, bool) -> Vec<BackroomPanel>) {
    let first = boot(build(true, false))
        .await
        .expect_err(&format!("{case}: the first sibling fails boot"));
    let second = boot(build(false, true))
        .await
        .expect_err(&format!("{case}: the second sibling fails boot"));
    assert!(
        !first.contains('\n'),
        "{case}: the first sibling alone is one problem: {first}"
    );
    assert!(
        !second.contains('\n'),
        "{case}: the second sibling alone is one problem: {second}"
    );
    assert_ne!(first, second, "{case}");
    let both = boot(build(true, true))
        .await
        .expect_err(&format!("{case}: both siblings fail boot"));
    assert_eq!(both, report(&[&first, &second]), "{case}");
}

// --- A resource whose every part a test sets -------------------------------------------------------

type Hook = Arc<dyn Fn(&mut Problems) + Send + Sync>;

/// A resource over `articles` with the fields, title, actions and boot hook a test gives it.
struct Probe {
    slug: &'static str,
    fields: Vec<FieldDef>,
    title: Option<&'static str>,
    actions: Vec<Arc<dyn ErasedAction>>,
    hook: Option<Hook>,
    store: ModelStore<Article>,
}

impl Probe {
    fn new(slug: &'static str) -> Self {
        Self::with_fields(slug, base_fields())
    }

    fn with_fields(slug: &'static str, fields: Vec<FieldDef>) -> Self {
        Self {
            slug,
            store: ModelStore::read_only(fields.clone()),
            fields,
            title: None,
            actions: Vec::new(),
            hook: None,
        }
    }

    fn title(mut self, title: &'static str) -> Self {
        self.title = Some(title);
        self
    }

    fn actions(mut self, actions: Vec<Arc<dyn ErasedAction>>) -> Self {
        self.actions = actions;
        self
    }

    fn hook(mut self, hook: impl Fn(&mut Problems) + Send + Sync + 'static) -> Self {
        self.hook = Some(Arc::new(hook));
        self
    }

    /// Never boot's hook: `Erased` calls `Resource::check` fully qualified.
    #[allow(dead_code)]
    fn check(&self, _: &mut Problems) {
        panic!("an inherent `check` isn't the boot hook");
    }
}

fn base_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("title", FieldType::String),
        FieldDef::new("status", FieldType::String),
    ]
}

/// `base_fields` with a display hint that doesn't fit its kind on each named field.
fn mis_hinted(names: &[&str]) -> Vec<FieldDef> {
    base_fields()
        .into_iter()
        .map(|field| {
            if names.contains(&field.name.as_str()) {
                field.display(Display::Bytes)
            } else {
                field
            }
        })
        .collect()
}

impl Resource for Probe {
    type Store = ModelStore<Article>;

    fn slug(&self) -> &'static str {
        self.slug
    }
    fn label(&self) -> &'static str {
        "Probe"
    }
    fn plural_label(&self) -> &'static str {
        "Probes"
    }
    fn title_field(&self) -> Option<&'static str> {
        self.title
    }
    fn fields(&self) -> Vec<FieldDef> {
        self.fields.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn actions(&self) -> Vec<Arc<dyn ErasedAction>> {
        self.actions.clone()
    }
    fn check(&self, problems: &mut Problems) {
        if let Some(hook) = &self.hook {
            hook(problems);
        }
    }
}

// --- Rendering, order and the builder --------------------------------------------------------------

/// One problem in a panel is the string boot always gave.
#[tokio::test]
async fn one_problem_is_unchanged() {
    let error = boot_error(vec![panel("main").accent("blue")]).await;
    assert_eq!(error, format!("{MAIN}: accent `blue`: use #rgb or #rrggbb"));
}

/// One application-wide problem keeps its `backroom: ` prefix.
#[tokio::test]
async fn one_app_problem_is_unchanged() {
    let error = boot_error(vec![
        panel("main").web_path("/admin"),
        panel("support").web_path("/admin"),
    ])
    .await;
    assert_eq!(
        error,
        "backroom: panel `main`'s web path `/admin` overlaps panel `support`'s web path `/admin`"
    );
}

/// Two fields of one resource, both reported, numbered under the header.
#[tokio::test]
async fn two_fields_are_both_reported() {
    let error = boot_error(vec![
        panel("main").resource(Probe::with_fields("probes", mis_hinted(&["title", "status"]))),
    ])
    .await;
    let why = "`.bytes()` goes on number fields";
    let title = format!("{MAIN}: resource `probes`: field `title`: {why}");
    let status = format!("{MAIN}: resource `probes`: field `status`: {why}");
    let alone = boot_error(vec![
        panel("main").resource(Probe::with_fields("probes", mis_hinted(&["title"]))),
    ])
    .await;
    assert_eq!(alone, title, "one field reads as before");
    assert_eq!(error, report(&[&title, &status]));
}

/// Problems across two resources, and across groups of one resource (a field's hint and a
/// duplicated action name).
#[tokio::test]
async fn every_resource_and_group_reports() {
    let error = boot_error(vec![
        panel("main")
            .resource(Probe::with_fields("probes", mis_hinted(&["title"])).actions(vec![
                erase_action(common::PublishArticle),
                erase_action(common::PublishArticle),
            ]))
            .resource(Probe::new("others").title("nope")),
    ])
    .await;
    assert!(
        error.starts_with("backroom boot failed with 3 configuration problems:"),
        "{error}"
    );
    assert!(error.contains("resource `probes`: field `title`:"), "{error}");
    assert!(
        error.contains("resource `probes`: action `publish` is declared twice"),
        "{error}"
    );
    assert!(
        error.contains("resource `others`: the title field `nope` must be declared"),
        "{error}"
    );
}

/// Panels report in declaration order, not by id.
#[tokio::test]
async fn panels_in_declaration_order() {
    let error = boot_error(vec![panel("zeta").accent("z"), panel("alpha").accent("a")]).await;
    assert_eq!(
        error,
        report(&[
            "backroom panel `zeta`: accent `z`: use #rgb or #rrggbb",
            "backroom panel `alpha`: accent `a`: use #rgb or #rrggbb",
        ])
    );
}

/// A repeated id is reported, and so is the copy's own problem, under `(#2)`; the copy
/// claims no mount, so it doesn't overlap itself.
#[tokio::test]
async fn duplicate_panels_report_each_copy() {
    let error = boot_error(vec![panel("main"), panel("main").accent("red")]).await;
    assert_eq!(
        error,
        report(&[
            "backroom: panels `main` and `main` share the id `main`; give one of them `.id(..)`",
            "backroom panel `main` (#2): accent `red`: use #rgb or #rrggbb",
        ])
    );
}

/// Every builder problem, in call order, under the id set after them.
#[tokio::test]
async fn every_builder_problem_is_reported() {
    let built = BackroomPanel::new("Main")
        .widget(common::PendingApprovals)
        .dashboard(|d| d.widget(common::PendingApprovals))
        .dashboard(|d| d.rest())
        .tenancy(Tenancy::claim("team_id"))
        .tenancy(Tenancy::claim("team_id"))
        .discover(tenant_fx::MODULE)
        .id("main")
        .web_path("/main");
    let error = boot_error(vec![built]).await;
    assert_eq!(
        error,
        report(&[
            "backroom panel `main`: dashboard: widget `pending-approvals` is already registered with `.widget(..)`; \
             place it with `d.widget(..)` only",
            "backroom panel `main`: `.dashboard(..)` is called twice",
            "backroom panel `main`: `.tenancy(..)` is called twice",
        ])
    );
}

/// One tenant-bound model resource, so a panel's tenancy settles.
pub mod tenant_fx {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_tenant_rows")]
    #[derive(Admin)]
    pub struct TenantRow {
        pub id: i64,
        pub team_id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for TenantRow {
        fn options(o: &mut Options<Self>) {
            o.tenant(TenantRow::team_id);
        }
    }
}

// --- Discovery and tenancy -------------------------------------------------------------------------

/// Two resource files that don't build.
pub mod broken_fx {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_alphas")]
    #[derive(Admin)]
    pub struct Alpha {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Alpha {
        fn fields(f: &mut Fields<Self>) {
            f.field(Alpha::name).password();
        }
    }

    #[model(table = "m35_betas")]
    #[derive(Admin)]
    pub struct Beta {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Beta {
        fn fields(f: &mut Fields<Self>) {
            f.field(Beta::name).password();
        }
    }
}

/// Both registrations are reported, by model, and an explicit resource relating to one of
/// them isn't reported as relating to an unregistered resource.
#[tokio::test]
async fn discovery_reports_all_and_gates() {
    let mut fields = base_fields();
    fields.push(FieldDef::new(
        "related_id",
        FieldType::Relation(RelationDef::new("alphas", "name")),
    ));
    let error = boot_error(vec![
        panel("main")
            .resource(Probe::with_fields("probes", fields))
            .discover(broken_fx::MODULE),
    ])
    .await;
    assert_eq!(
        error,
        report(&[
            "backroom panel `main`: resource `Alpha`: `name` isn't a `PasswordHash` column, so it can't be `.password()`",
            "backroom panel `main`: resource `Beta`: `name` isn't a `PasswordHash` column, so it can't be `.password()`",
        ])
    );
}

/// Under tenancy, each resource that doesn't declare its tenancy is reported, with the
/// panel's other problems, and not "needs at least one tenant-bound resource" on top.
#[tokio::test]
async fn tenancy_problems_and_others() {
    let error = boot_error(vec![
        panel("main")
            .tenancy(Tenancy::claim("team_id"))
            .resource(Probe::new("probes"))
            .resource(Probe::with_fields("others", mis_hinted(&["title"]))),
    ])
    .await;
    let unset = "under panel tenancy every resource declares `o.tenant(..)` or `o.global()`";
    assert!(
        error.starts_with("backroom boot failed with 3 configuration problems:"),
        "{error}"
    );
    assert!(
        error.contains(&format!("{MAIN}: resource `probes`: {unset}")),
        "{error}"
    );
    assert!(
        error.contains(&format!("{MAIN}: resource `others`: {unset}")),
        "{error}"
    );
    assert!(error.contains("resource `others`: field `title`:"), "{error}");
    assert!(!error.contains("needs at least one tenant-bound resource"), "{error}");
}

// --- Phases and gates ------------------------------------------------------------------------------

/// A missing session guard is a static problem, reported with the others even when the
/// default database can't be opened (so the check reads no database).
#[tokio::test]
async fn session_guard_in_phase_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let url = format!("sqlite://{}/missing/dir/db.sqlite", dir.path().display());
    let error = boot_on(
        vec![
            panel("main").accent("blue").view_as_from::<NoGuard>(["portal"]),
            panel("portal").impersonation::<common::User>(|i| i.auth_key(common::User::id).target_panels(["main"])),
        ],
        &url,
    )
    .await
    .expect_err("booting should fail");
    assert!(error.starts_with("backroom boot failed with"), "{error}");
    assert!(error.contains(&format!("{MAIN}: accent `blue`")), "{error}");
    assert!(error.contains(&format!("{MAIN}: impersonation:")), "{error}");
}

/// A user model no session guard serves.
#[laravel::model::model(table = "m35_no_guard")]
#[derive(laravel::auth::Authenticatable)]
pub struct NoGuard {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: laravel::hash::PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<laravel::auth::RememberToken>,
}

/// A cross-panel problem and a per-panel one, both; with a repeated id the cross-panel
/// checks are skipped.
#[tokio::test]
async fn cross_panel_checks_and_gate() {
    let to_portal =
        || panel("main").impersonation::<common::User>(|i| i.auth_key(common::User::id).target_panels(["portal"]));
    let error = boot_error(vec![to_portal().accent("blue"), panel("portal")]).await;
    assert!(error.contains(&format!("{MAIN}: accent `blue`")), "{error}");
    assert!(
        error.contains("backroom: impersonation: `main` lists `portal` in `target_panels`"),
        "{error}"
    );
    let error = boot_error(vec![to_portal(), panel("portal"), panel("portal")]).await;
    assert!(error.contains("share the id `portal`"), "{error}");
    assert!(!error.contains("target_panels"), "{error}");
}

/// A `target_panels` naming no panel reports that, and boot doesn't panic reading it.
#[tokio::test]
async fn view_as_unknown_panel_doesnt_panic() {
    let error = boot_error(vec![panel("main").impersonation::<common::User>(|i| {
        i.auth_key(common::User::id).target_panels(["nowhere"])
    })])
    .await;
    assert!(
        error.contains(
            "\n  3. backroom: impersonation: `target_panels` of `main` names `nowhere`, which isn't a registered panel"
        ),
        "{error}"
    );
}

/// A page that doesn't resolve hides its group, so `menu_order` naming that group isn't
/// reported; the page's own problem is.
#[tokio::test]
async fn a_broken_page_hides_no_error() {
    let error = boot_error(vec![
        panel("main")
            .page(Page::new("Bad Id", "Reports").group("Reports"))
            .menu_order(["Reports"]),
    ])
    .await;
    assert_eq!(
        error,
        format!("{MAIN}: page `Bad Id`: an id is 1 to 40 of `a-z`, `0-9` and `-`, starting with a letter or a digit")
    );
}

/// A soft-deleting archive on a named connection.
pub mod lifecycle_fx {
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    pub const MODULE: &str = module_path!();

    #[model(connection = "analytics", table = "m35_archive")]
    #[derive(Admin)]
    pub struct Archive {
        pub id: i64,
        pub name: String,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Archive {}
}

/// The lifecycle's advice replaces the generic one about writing actions on a named
/// connection, and the list checks wait for it.
#[tokio::test]
async fn lifecycle_advice_alone() {
    let error = boot_error(vec![panel("main").discover(lifecycle_fx::MODULE)]).await;
    assert!(!error.contains('\n'), "one problem: {error}");
    assert!(error.contains("or opt out with `o.hard_deletes()`"), "{error}");
}

/// A base query and a view that don't compile (an empty `in` list), each also reading `note`,
/// which isn't a field; beside a named filter with a bad name.
pub mod clause_fx {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_gaps")]
    #[derive(Admin)]
    pub struct Gap {
        pub id: i64,
        pub name: String,
        pub note: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for Gap {
        fn fields(f: &mut Fields<Self>) {
            f.remove(Gap::note);
        }

        fn base_query() -> Option<Clause<Self>> {
            Some(field(Gap::note).is_null() & field(Gap::id).is_in(Vec::<i64>::new()))
        }

        fn views() -> Views<Self> {
            views![
                View::new("none", "None")
                    .filter(field(Gap::note).is_not_null() & field(Gap::id).is_in(Vec::<i64>::new()))
            ]
        }

        fn filters() -> Filters<Self> {
            filters![Filter::toggle("Named", || field(Gap::name).is_not_null())]
        }
    }
}

/// Each clause that doesn't compile is reported, once: not again by the list checks, and
/// not again as a view; the named filters are still checked.
#[tokio::test]
async fn every_clause_error() {
    let error = boot_error(vec![panel("main").discover(clause_fx::MODULE)]).await;
    let lines: Vec<&str> = error.lines().skip(1).collect();
    assert!(
        error.starts_with("backroom boot failed with 3 configuration problems:"),
        "{error}"
    );
    assert!(
        lines[0].contains("resource `gaps`: base_query doesn't compile"),
        "{error}"
    );
    assert!(
        lines[1].contains("resource `gaps`: view `none` doesn't compile"),
        "{error}"
    );
    assert!(
        lines[2].contains("resource `gaps`: filter `Named`: names are lowercase letters"),
        "{error}"
    );
}

/// An action whose input is a map, which the admin schema profile refuses, and whose
/// `default_all` names an input it doesn't offer options for.
struct Retag(&'static str);

impl Action for Retag {
    type Input = std::collections::BTreeMap<String, String>;

    fn name(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        "Retag"
    }
    fn description(&self) -> &'static str {
        "Retags."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn default_all(&self) -> &'static [&'static str] {
        &["tags"]
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Self::Input,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::default()) })
    }
}

/// An action whose input schema fails isn't checked again for its options.
#[tokio::test]
async fn action_loops_gate() {
    let error = boot_error(vec![
        panel("main").resource(Probe::new("probes").actions(vec![erase_action(Retag("retag"))])),
    ])
    .await;
    assert!(!error.contains('\n'), "one problem: {error}");
    assert!(
        error.starts_with(&format!("{MAIN}: resource `probes`: action `retag`: ")),
        "{error}"
    );
    assert!(!error.contains("default_all"), "{error}");
}

/// A dashboard that doesn't resolve isn't checked as a board.
#[tokio::test]
async fn layout_gates_boards() {
    let error = boot_error(vec![panel("main").dashboard(|d| {
        d.filter(BoardFilter::select("region", "Region").options([("eu", "EU")]))
            .widget(Reads("region"))
            .widget(Reads("region"))
    })])
    .await;
    assert!(error.contains("is placed twice"), "{error}");
    assert!(!error.contains("no item reads"), "{error}");
}

/// A widget reading a misspelled board filter is one problem, not also "no item reads".
#[tokio::test]
async fn misspelled_board_filter_is_one_problem() {
    let error = boot_error(vec![panel("main").dashboard(|d| {
        d.filter(BoardFilter::select("period", "Period").options([("q1", "Q1")]))
            .widget(Reads("perod"))
    })])
    .await;
    assert_eq!(
        error,
        format!("{MAIN}: dashboard: widget `reads` reads the filter `perod`, which the board doesn't declare")
    );
}

/// A widget that reads the board filter it's given.
struct Reads(&'static str);

impl backroom::widget::Widget for Reads {
    fn id(&self) -> &'static str {
        "reads"
    }
    fn title(&self) -> &'static str {
        "Reads"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn shape(&self) -> backroom::widget::Shape {
        backroom::widget::Shape::Value
    }
    fn filters(&self) -> &'static [&'static str] {
        Box::leak(Box::new([self.0]))
    }
    fn resolve<'a>(
        &'a self,
        _: &'a AdminContext,
        _: &'a backroom::widget::WidgetQuery,
    ) -> BoxFuture<'a, Result<backroom::widget::WidgetData, BackroomError>> {
        Box::pin(async { Ok(backroom::widget::WidgetData::Value(backroom::data::ValueCard::count(0))) })
    }
}

/// A shaped `tags` field and a raw JSON `notes` field, both marked filterable.
pub mod shaped_fx {
    use backroom::prelude::*;
    use laravel::db::Json;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_shaped")]
    #[derive(Admin)]
    pub struct Shaped {
        pub id: i64,
        pub tags: Json<Vec<String>>,
        pub notes: Json<serde_json::Value>,
    }

    #[backroom::resource]
    impl ModelResource for Shaped {
        fn fields(f: &mut Fields<Self>) {
            f.field(Shaped::tags).filterable(true);
            f.field(Shaped::notes).filterable(true);
        }
    }
}

/// A shaped field's patch reports the shape's hint only; a plain field that can't be
/// filterable is still reported.
#[tokio::test]
async fn shape_hint_alone() {
    let error = boot_error(vec![panel("main").discover(shaped_fx::MODULE)]).await;
    assert_eq!(
        error,
        report(&[
            &format!(
                "{MAIN}: resource `shapeds`: field `tags`: `filterable` doesn't go on a shaped field; add \
                 `.raw_json()` to keep the raw JSON field"
            ),
            &format!("{MAIN}: resource `shapeds`: field `notes` can't be filterable"),
        ])
    );
}

// --- The hooks -------------------------------------------------------------------------------------

/// `Resource::check` reports under the resource, once per boot.
#[tokio::test]
async fn resource_hook() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let error = boot_error(vec![panel("main").resource(Probe::new("probes").hook(
        move |problems| {
            counted.fetch_add(1, Ordering::SeqCst);
            problems.push("app", "the hook says no");
        },
    ))])
    .await;
    assert_eq!(error, format!("{MAIN}: resource `probes`: the hook says no"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// A store over nothing, for the store hooks.
struct Bare {
    calls: Arc<AtomicUsize>,
    overrides: bool,
}

impl ResourceStore for Bare {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }
    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        q: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<serde_json::Value>, BackroomError>> {
        Box::pin(async move { Ok(ListPage::new(Vec::new(), q.page, q.per_page, Some(0))) })
    }
    fn get<'a>(
        &'a self,
        _: &'a AdminContext,
        _: String,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, BackroomError>> {
        Box::pin(async { Ok(None) })
    }
    fn validate_fields(&self, _: &[FieldDef]) -> Result<(), String> {
        Err("the store refuses its fields".to_owned())
    }
    fn check(&self, fields: &[FieldDef], problems: &mut Problems) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.overrides {
            problems.push("app_store", "the store's own check");
        } else if let Err(error) = self.validate_fields(fields) {
            problems.push("store", error);
        }
    }
}

struct OnBare(Bare);

impl Resource for OnBare {
    type Store = Bare;

    fn slug(&self) -> &'static str {
        "bare"
    }
    fn label(&self) -> &'static str {
        "Bare"
    }
    fn plural_label(&self) -> &'static str {
        "Bare"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &self.0
    }
}

/// A store that implements only `validate_fields`.
struct Refusing;

impl ResourceStore for Refusing {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }
    fn list<'a>(
        &'a self,
        ctx: &'a AdminContext,
        q: ListQuery,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<serde_json::Value>, BackroomError>> {
        common::HealthStore.list(ctx, q, scope)
    }
    fn get<'a>(
        &'a self,
        ctx: &'a AdminContext,
        id: String,
        scope: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, BackroomError>> {
        common::HealthStore.get(ctx, id, scope)
    }
    fn validate_fields(&self, _: &[FieldDef]) -> Result<(), String> {
        Err("the store refuses its fields".to_owned())
    }
}

struct OnRefusing;

impl Resource for OnRefusing {
    type Store = Refusing;

    fn slug(&self) -> &'static str {
        "refusing"
    }
    fn label(&self) -> &'static str {
        "Refusing"
    }
    fn plural_label(&self) -> &'static str {
        "Refusing"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer)]
    }
    fn store(&self) -> &Self::Store {
        &Refusing
    }
}

/// A store's own `check` runs once and reports under the resource.
#[tokio::test]
async fn store_hook_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let bare = Bare {
        calls: Arc::clone(&calls),
        overrides: true,
    };
    let error = boot_error(vec![panel("main").resource(OnBare(bare))]).await;
    assert_eq!(error, format!("{MAIN}: resource `bare`: the store's own check"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// The default `check` reports `validate_fields`' error exactly once.
#[tokio::test]
async fn store_default_forwards_once() {
    let error = boot_error(vec![panel("main").resource(OnRefusing)]).await;
    assert_eq!(
        error,
        format!("{MAIN}: resource `refusing`: the store refuses its fields")
    );
}

/// An extension's own check sees the panel, and reports under the extension; it doesn't
/// run when the extension's declaration fails, and two checks both run.
#[tokio::test]
async fn extension_hook() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let record = Arc::clone(&seen);
    let geo = Extension::new("geo", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("geo-tour")
        .check(move |cx, problems| {
            record.lock().expect("lock").push(format!(
                "{} {} {:?} {:?} {:?}",
                cx.panel(),
                cx.extension(),
                cx.resources(),
                cx.pages(),
                cx.widgets()
            ));
            problems.push("tour", "the tour needs `orders`");
        })
        .check(|_, problems| problems.push("tour", "and a second check"));
    let error = boot_error(vec![
        panel("main")
            .resource(Probe::new("probes"))
            .widget(common::PendingApprovals)
            .page(Page::new("reports", "Reports").widget(common::PendingApprovals))
            .extension(geo),
    ])
    .await;
    assert_eq!(
        error,
        report(&[
            &format!("{MAIN}: extension `geo`: the tour needs `orders`"),
            &format!("{MAIN}: extension `geo`: and a second check"),
        ])
    );
    assert_eq!(
        *seen.lock().expect("lock"),
        [r#"main geo ["probes"] ["reports"] ["pending-approvals"]"#]
    );

    // The hooks see the pages, so a page that doesn't resolve skips them.
    let called = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&called);
    let geo = Extension::new("geo", laravel::embed!("tests/m32_ext"))
        .abi(1)
        .module("a.js")
        .element("geo-tour")
        .check(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
        });
    let error = boot_error(vec![
        panel("main")
            .page(Page::new("Bad Id", "Reports").widget(common::PendingApprovals))
            .extension(geo),
    ])
    .await;
    assert!(error.contains("page `Bad Id`"), "{error}");
    assert!(!error.contains('\n'), "{error}");
    assert_eq!(called.load(Ordering::SeqCst), 0);

    let called = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&called);
    let no_abi = Extension::new("geo", laravel::embed!("tests/m32_ext"))
        .module("a.js")
        .element("geo-tour")
        .check(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
        });
    let error = boot_error(vec![panel("main").extension(no_abi)]).await;
    assert_eq!(
        error,
        format!("{MAIN}: extension `geo`: declare the ABI version with `.abi(1)`")
    );
    assert_eq!(called.load(Ordering::SeqCst), 0);
}

// --- `validate_schemas` ----------------------------------------------------------------------------

/// Calls `validate_schemas` on the default panel from its own `boot`, which runs before the
/// panel's when it's added first, and keeps what it says.
struct SchemaProbe(Arc<std::sync::Mutex<Option<String>>>);

impl laravel::foundation::ServiceProvider for SchemaProbe {
    async fn boot(&self, app: &laravel::container::Container) -> laravel::Result<()> {
        let registry = app.resolve::<backroom::PanelRegistry>().await?;
        let said = registry
            .default_panel()
            .validate_schemas()
            .err()
            .map(|error| error.to_string());
        *self.0.lock().expect("lock") = said;
        Ok(())
    }
}

async fn validate_schemas_of(fields: Vec<FieldDef>) -> Option<String> {
    let said = Arc::new(std::sync::Mutex::new(None));
    let probe = SchemaProbe(Arc::clone(&said));
    let _ = common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(probe);
            providers.add(panel("main").resource(Probe::with_fields("probes", fields)));
        })
        .create()
        .boot()
        .await;
    said.lock().expect("lock").take()
}

/// `validate_schemas` gives one problem as before and several numbered, without a panel.
#[tokio::test]
async fn validate_schemas_renders() {
    let why = "`.bytes()` goes on number fields";
    assert_eq!(
        validate_schemas_of(mis_hinted(&["title"])).await.expect("one problem"),
        format!("resource `probes`: field `title`: {why}")
    );
    assert_eq!(
        validate_schemas_of(mis_hinted(&["title", "status"]))
            .await
            .expect("two problems"),
        format!(
            "2 configuration problems:\n  1. resource `probes`: field `title`: {why}\n  2. resource `probes`: field `status`: {why}"
        )
    );
    assert_eq!(validate_schemas_of(base_fields()).await, None);
}

// --- Two broken siblings at every level ------------------------------------------------------------

/// At each level, two broken siblings are both reported, each as it reads alone.
#[tokio::test]
async fn two_broken_siblings_at_every_level() {
    assert_siblings("panels", |a, b| {
        let mut panels = vec![panel("main"), panel("other")];
        if a {
            panels[0] = panel("main").accent("a");
        }
        if b {
            panels[1] = panel("other").accent("b");
        }
        panels
    })
    .await;
    assert_siblings("resources", |a, b| {
        vec![
            panel("main")
                .resource(if a {
                    Probe::new("probes").title("nope")
                } else {
                    Probe::new("probes")
                })
                .resource(if b {
                    Probe::new("others").title("nada")
                } else {
                    Probe::new("others")
                }),
        ]
    })
    .await;
    assert_siblings("fields: display hints", |a, b| {
        let names: Vec<&str> = [(a, "title"), (b, "status")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        vec![panel("main").resource(Probe::with_fields("probes", mis_hinted(&names)))]
    })
    .await;
    assert_siblings("fields: not columns of the model", |a, b| {
        let mut fields = base_fields();
        if a {
            fields.push(FieldDef::new("ghost", FieldType::String));
        }
        if b {
            fields.push(FieldDef::new("phantom", FieldType::String));
        }
        vec![panel("main").resource(Probe::with_fields("probes", fields))]
    })
    .await;
    assert_siblings("fields: declared twice", |a, b| {
        let mut fields = base_fields();
        if a {
            fields.push(FieldDef::new("status", FieldType::String));
        }
        if b {
            fields.push(FieldDef::new("title", FieldType::String));
        }
        vec![panel("main").resource(Probe::with_fields("probes", fields))]
    })
    .await;
    assert_siblings("actions: declared twice", |a, b| {
        let mut actions = vec![erase_action(common::PublishArticle), erase_action(common::FailArticle)];
        if a {
            actions.push(erase_action(common::FailArticle));
        }
        if b {
            actions.push(erase_action(common::PublishArticle));
        }
        vec![panel("main").resource(Probe::new("probes").actions(actions))]
    })
    .await;
    assert_siblings("pages", |a, b| {
        vec![
            panel("main")
                .page(Page::new(if a { "Bad One" } else { "one" }, "One").widget(common::PendingApprovals))
                .page(Page::new(if b { "Bad Two" } else { "two" }, "Two").widget(common::PendingApprovals)),
        ]
    })
    .await;
    assert_siblings("extensions", |a, b| {
        let ext = |id: &str, abi: bool| {
            let extension = Extension::new(id, laravel::embed!("tests/m32_ext"))
                .module("a.js")
                .element(format!("{id}-tour"));
            if abi { extension.abi(1) } else { extension }
        };
        vec![panel("main").extension(ext("geo", !a)).extension(ext("map", !b))]
    })
    .await;
    assert_siblings("languages", |a, b| {
        let german = if b { "{ not json" } else { "{}" };
        vec![
            panel("main")
                .language(if a { "en" } else { "pt" })
                .language("de")
                .translations(common::lang(&[("de.json", german), ("pt.json", "{}")])),
        ]
    })
    .await;
    assert_siblings("stylesheets", |a, b| {
        vec![
            panel("main")
                .stylesheet(if a { "javascript:a" } else { "/a.css" })
                .stylesheet(if b { "javascript:b" } else { "/b.css" }),
        ]
    })
    .await;
    assert_siblings("menu_order entries", |a, b| {
        let mut groups = Vec::new();
        if a {
            groups.push("Nowhere");
        }
        if b {
            groups.push("Elsewhere");
        }
        vec![panel("main").menu_order(groups)]
    })
    .await;
    assert_siblings("tenancy resources", |a, b| {
        let mut built = panel("main")
            .tenancy(Tenancy::claim("team_id"))
            .discover(tenant_fx::MODULE);
        if a {
            built = built.resource(Probe::new("probes"));
        }
        if b {
            built = built.resource(Probe::new("others"));
        }
        vec![built]
    })
    .await;
}

/// Two model resources whose declarations a test breaks one sibling at a time: `set(case, a,
/// b)` switches the first and the second sibling of `case` on before boot reads the resources.
pub mod sib_fx {
    use std::cell::Cell;

    use backroom::prelude::*;
    use laravel::db::Json;
    use laravel::model::{BelongsTo, model};

    pub const MODULE: &str = module_path!();

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Sib {
        None,
        Shaped,
        Filters,
        Decls,
        Placements,
        Metrics,
        MetricsTwice,
        RecordWidgets,
        ListWidgets,
        Config,
        Links,
        Related,
        Writable,
        When,
        Clauses,
        Connection,
        Tenancy,
        ShapeGate,
        BadMetrics,
        ViewNames,
        DefaultsElsewhere,
        DeclsAndDefaults,
        ShapedServer,
        LedgerWhen,
        FieldClash,
    }

    thread_local! {
        static ON: Cell<(Sib, bool, bool)> = const { Cell::new((Sib::None, false, false)) };
    }

    /// Switches `case`'s first (`a`) and second (`b`) sibling on.
    pub fn set(case: Sib, a: bool, b: bool) {
        ON.set((case, a, b));
    }

    fn on(case: Sib) -> (bool, bool) {
        let (current, a, b) = ON.get();
        if current == case { (a, b) } else { (false, false) }
    }

    #[model(table = "m35_owners")]
    #[derive(Admin)]
    pub struct Owner {
        pub id: i64,
        pub name: String,
    }

    fn owns() -> Clause<Owner> {
        Clause::<Owner>::has(Kit::owner_id, field(Kit::name).eq("x"))
    }

    #[backroom::resource]
    impl ModelResource for Owner {
        fn base_query() -> Option<Clause<Self>> {
            (on(Sib::Placements).0).then(owns)
        }

        fn options(o: &mut Options<Self>) {
            if on(Sib::Tenancy).1 {
                o.global();
            }
            if on(Sib::Placements).1 || on(Sib::DeclsAndDefaults).0 {
                o.default_filters(owns());
            }
            let (a, b) = on(Sib::Related);
            o.related(Kit::owner_id).name(if a { "Bad tab!" } else { "owned" });
            o.related(Kit::maker_id).name(if b { "Bad tab?" } else { "made" });
        }

        fn fields(f: &mut Fields<Self>) {
            if on(Sib::FieldClash).0 {
                f.count("name", Kit::owner_id);
            }
            let (a, b) = on(Sib::Decls);
            let a = a || on(Sib::DefaultsElsewhere).0 || on(Sib::DeclsAndDefaults).0;
            f.count(if a { "Kit Count" } else { "kit_count" }, Kit::owner_id);
            f.count(if b { "Made Count" } else { "made_count" }, Kit::maker_id);
        }

        fn metrics() -> backroom::metric::Metrics<Self> {
            let (a, b) = on(Sib::Metrics);
            let mut metrics = metrics![Metric::count("Owners")];
            if a {
                metrics = metrics.with(Metric::count("Owned").filter(owns()));
            }
            if b {
                metrics = metrics.with(Metric::count("Held").filter(owns()));
            }
            metrics
        }
    }

    #[model(table = "m35_kits")]
    #[derive(Admin)]
    pub struct Kit {
        pub id: i64,
        pub name: String,
        pub code: String,
        pub count: i64,
        pub flag: bool,
        pub tags: Json<Vec<String>>,
        pub labels: Json<Vec<String>>,
        pub note: Option<String>,
        pub stamped_at: Option<laravel::time::Timestamp>,
        pub owner_id: i64,
        #[belongs_to]
        pub owner: BelongsTo<Owner>,
        pub maker_id: i64,
        #[belongs_to]
        pub maker: BelongsTo<Owner>,
    }

    #[backroom::resource]
    impl ModelResource for Kit {
        fn fields(f: &mut Fields<Self>) {
            if on(Sib::ShapedServer).0 {
                f.field(Kit::tags)
                    .filterable(true)
                    .default(Json(vec!["a".to_owned()]))
                    .set_on_save(|_| Json(vec!["b".to_owned()]));
            }
            if on(Sib::ShapeGate).0 {
                f.field(Kit::note).clear_when_hidden().bytes();
                f.field(Kit::stamped_at)
                    .toggle()
                    .set_on_save(|_| Some(laravel::time::Timestamp::now()))
                    .bytes();
            }
            let (a, b) = on(Sib::RecordWidgets);
            if a {
                f.remove(Kit::code);
            }
            if b {
                f.remove(Kit::count);
            }
            let (a, b) = on(Sib::Shaped);
            if a {
                f.field(Kit::tags).filterable(true);
            }
            if b {
                f.field(Kit::labels).filterable(true);
            }
            let (a, b) = on(Sib::Config);
            if a {
                f.field(Kit::count).slug_from(Kit::name);
            }
            if b {
                f.field(Kit::flag).slug_from(Kit::name);
            }
            let (a, b) = on(Sib::Writable);
            if a {
                f.field(Kit::count).relatable_scope(field(Owner::name).eq("x"));
            }
            if b {
                f.field(Kit::code).relatable_scope(field(Owner::name).eq("x"));
            }
            let (a, b) = on(Sib::When);
            if a {
                f.field(Kit::name).visible_when(field(Kit::name).eq("x"));
            }
            if b {
                f.field(Kit::code).visible_when(field(Kit::code).eq("x"));
            }
        }

        fn filters() -> Filters<Self> {
            let (a, b) = on(Sib::Filters);
            filters![
                Filter::toggle(if a { "Bad A" } else { "good_a" }, || field(Kit::flag).eq(true)),
                Filter::toggle(if b { "Bad B" } else { "good_b" }, || field(Kit::flag).eq(false)),
            ]
        }

        fn views() -> Views<Self> {
            let (a, b) = on(Sib::Clauses);
            let (bad_a, bad_b) = on(Sib::ViewNames);
            let empty = || field(Kit::id).is_in(Vec::<i64>::new());
            views![
                View::new(if bad_a { "First!" } else { "first" }, "First").filter(if a {
                    empty()
                } else {
                    field(Kit::flag).eq(true)
                }),
                View::new(if bad_b { "Second!" } else { "second" }, "Second").filter(if b {
                    empty()
                } else {
                    field(Kit::flag).eq(false)
                }),
            ]
        }

        fn metrics() -> backroom::metric::Metrics<Self> {
            let (a, b) = on(Sib::MetricsTwice);
            let mut metrics = metrics![Metric::count("Kits"), Metric::count("Parts")];
            let (bad_a, bad_b) = on(Sib::BadMetrics);
            if bad_a {
                metrics = metrics.with(Metric::sum("Names", Kit::name));
            }
            if bad_b {
                metrics = metrics.with(Metric::sum("Codes", Kit::code));
            }
            if a {
                metrics = metrics.with(Metric::count("Kits"));
            }
            if b {
                metrics = metrics.with(Metric::count("Parts"));
            }
            metrics
        }

        fn options(o: &mut Options<Self>) {
            if on(Sib::Tenancy).0 {
                o.global();
            }
            if on(Sib::DefaultsElsewhere).0 {
                o.default_filters(field(Kit::name).eq("x"));
            }
            let (a, b) = on(Sib::RecordWidgets);
            if a {
                o.widget(code_card);
            }
            if b {
                o.widget(count_card);
            }
            let (a, b) = on(Sib::ListWidgets);
            if a {
                o.list_widget(super::Tile("first", &["region"]));
            }
            if b {
                o.list_widget(super::Tile("second", &["region"]));
            }
            let (a, b) = on(Sib::Links);
            if a {
                o.link("First", shop, (Kit::name,)).name("First");
            }
            if b {
                o.link("Second", shop, (Kit::code,)).name("Second");
            }
        }
    }

    /// A ledger on another connection, read-only unless an action writes it.
    #[model(connection = "analytics", table = "m35_ledgers")]
    #[derive(Admin)]
    pub struct Ledger {
        pub id: i64,
        pub name: String,
        pub note: String,
    }

    #[backroom::resource]
    impl ModelResource for Ledger {
        fn fields(f: &mut Fields<Self>) {
            if on(Sib::LedgerWhen).0 {
                f.field(Ledger::name).visible_when(field(Ledger::name).eq("x"));
            }
        }

        fn actions() -> Actions<Self> {
            match on(Sib::Connection) {
                (true, true) => actions![rebuild, rescan],
                (true, false) => actions![rebuild],
                (false, true) => actions![rescan],
                (false, false) => actions![],
            }
        }
    }

    /// Rebuilds the ledgers.
    #[backroom::action(mutating, roles("admin"))]
    async fn rebuild(_ledgers: Targets<Ledger>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Rebuilt."))
    }

    /// Rescans the ledgers.
    #[backroom::action(mutating, roles("admin"))]
    async fn rescan(_ledgers: Targets<Ledger>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Rescanned."))
    }

    fn shop(_: &AdminContext, kit: Picked<'_, Kit>) -> Option<Link> {
        Some(Link::external(format!(
            "https://shop.example.com/{}",
            kit.get(Kit::name)?
        )))
    }

    /// Each reads a column the resource removes when the widget is on.
    #[backroom::widget(record(Kit::code), roles("admin"))]
    pub async fn code_card(_: &AdminContext, _: Picked<'_, Kit>, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }

    #[backroom::widget(record(Kit::count), roles("admin"))]
    pub async fn count_card(_: &AdminContext, _: Picked<'_, Kit>, _: WidgetQuery) -> backroom::Result<ValueCard> {
        Ok(ValueCard::count(1))
    }
}

/// A widget `id` that reads the board filters `filters`.
pub struct Tile(pub &'static str, pub &'static [&'static str]);

impl backroom::widget::Widget for Tile {
    fn id(&self) -> &'static str {
        self.0
    }
    fn title(&self) -> &'static str {
        "Tile"
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn shape(&self) -> backroom::widget::Shape {
        backroom::widget::Shape::Value
    }
    fn filters(&self) -> &'static [&'static str] {
        self.1
    }
    fn resolve<'a>(
        &'a self,
        _: &'a AdminContext,
        _: &'a backroom::widget::WidgetQuery,
    ) -> BoxFuture<'a, Result<backroom::widget::WidgetData, BackroomError>> {
        Box::pin(async { Ok(backroom::widget::WidgetData::Value(backroom::data::ValueCard::count(0))) })
    }
}

/// An action `name` that may write and whose `max_targets` is `max`.
struct Named(&'static str, usize);

impl Action for Named {
    type Input = common::PublishInput;

    fn name(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        "Named"
    }
    fn description(&self) -> &'static str {
        "Does a thing."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin"]
    }
    fn max_targets(&self) -> usize {
        self.1
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: Self::Input,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::default()) })
    }
}

/// The sibling contract for a case of `sib_fx`, alone on a panel.
async fn assert_fx_siblings(case: sib_fx::Sib, name: &str) {
    assert_siblings(name, |a, b| {
        sib_fx::set(case, a, b);
        vec![panel("main").discover(sib_fx::MODULE)]
    })
    .await;
}

/// Every collector reports each broken sibling, as it reads alone.
#[tokio::test]
async fn two_broken_siblings_in_every_collector() {
    use sib_fx::Sib;

    sib_fx::set(Sib::None, false, false);
    boot(vec![panel("main").discover(sib_fx::MODULE)])
        .await
        .expect("the fixture boots");
    for (case, name) in [
        (Sib::Shaped, "fields: shaped patches"),
        (Sib::Filters, "named filters"),
        (Sib::Decls, "relation declarations"),
        (
            Sib::Placements,
            "relation predicates in a base query and default filters",
        ),
        (Sib::Metrics, "relation predicates in metrics"),
        (Sib::MetricsTwice, "metrics declared twice"),
        (Sib::BadMetrics, "metrics that don't resolve"),
        (Sib::RecordWidgets, "record widgets"),
        (Sib::ListWidgets, "list widgets"),
        (Sib::Config, "model configuration"),
        (Sib::Links, "record links"),
        (Sib::Related, "related lists"),
        (Sib::Writable, "relation eligibility"),
        (Sib::When, "conditions"),
        (Sib::Clauses, "views that don't compile"),
        (Sib::ViewNames, "views with bad names"),
        (Sib::Connection, "writing actions on a named connection"),
        (Sib::Tenancy, "tenancy declared without the panel's"),
    ] {
        assert_fx_siblings(case, name).await;
    }
    sib_fx::set(Sib::None, false, false);

    assert_siblings("actions: declarations", |a, b| {
        let mut actions: Vec<Arc<dyn ErasedAction>> = Vec::new();
        if a {
            actions.push(erase_action(Retag("retag")));
        }
        if b {
            actions.push(erase_action(Retag("relabel")));
        }
        vec![panel("main").resource(Probe::new("probes").actions(actions))]
    })
    .await;
    assert_siblings("actions: settings", |a, b| {
        let actions = vec![
            erase_action(Named("first", if a { 0 } else { 10 })),
            erase_action(Named("second", if b { 0 } else { 10 })),
        ];
        vec![panel("main").resource(Probe::new("probes").actions(actions))]
    })
    .await;
    assert_siblings("tool names", |a, b| {
        let mut built = panel("main");
        if a {
            built = built
                .resource(Probe::new("alphas").actions(vec![erase_action(Named("x_list", 10))]))
                .resource(Probe::new("alphas_action_x"));
        }
        if b {
            built = built
                .resource(Probe::new("betas").actions(vec![erase_action(Named("x_list", 10))]))
                .resource(Probe::new("betas_action_x"));
        }
        vec![built]
    })
    .await;
    assert_siblings("page actions", |a, b| {
        let page = |id: &str, on: bool| {
            let page = Page::new(id, "Ops").widget(Tile(if on { "on" } else { "off" }, &[]));
            if on {
                page.standalone_action(Named("run", 10))
            } else {
                page
            }
        };
        vec![panel("main").page(page("first", a)).page(page("second", b))]
    })
    .await;
    assert_siblings("page actions of one page", |a, b| {
        let mut page = Page::new("ops", "Ops").widget(Tile("tile", &[]));
        if a {
            page = page.standalone_action(Named("first", 10));
        }
        if b {
            page = page.standalone_action(Named("second", 10));
        }
        vec![panel("main").page(page)]
    })
    .await;
    assert_siblings("nav links", |a, b| {
        vec![
            panel("main")
                .nav(NavLink::path(if a { "" } else { "A" }, "/a"))
                .nav(NavLink::path(if b { " " } else { "B" }, "/b")),
        ]
    })
    .await;
    assert_siblings("dashboard settings", |a, b| {
        vec![panel("main").dashboard(|d| {
            let d = if a { d.columns(0) } else { d };
            if b {
                d.poll(std::time::Duration::from_secs(1))
            } else {
                d
            }
        })]
    })
    .await;
    assert_siblings("dashboard entries", |a, b| {
        vec![panel("main").dashboard(|d| {
            let d = if a { d.resource_metric("nowhere", "count") } else { d };
            let d = if b { d.resource_metric("elsewhere", "count") } else { d };
            d.rest()
        })]
    })
    .await;
    assert_siblings("board filters", |a, b| {
        vec![panel("main").dashboard(|d| {
            let d = if a {
                d.filter(BoardFilter::select("region", "Region").options([("eu", "EU")]))
            } else {
                d
            };
            if b {
                d.filter(BoardFilter::select("period", "Period").options([("q1", "Q1")]))
            } else {
                d
            }
        })]
    })
    .await;
}

/// Boots `sib_fx` with `case`'s first sibling on.
async fn fx_error(case: sib_fx::Sib) -> String {
    sib_fx::set(case, true, false);
    let error = boot_error(vec![panel("main").discover(sib_fx::MODULE)]).await;
    sib_fx::set(sib_fx::Sib::None, false, false);
    error
}

/// A field's own problem (a condition's, or a toggle's) doesn't hide its display hint's; only a
/// shape problem would.
#[tokio::test]
async fn a_field_problem_keeps_the_hint_check() {
    let error = fx_error(sib_fx::Sib::ShapeGate).await;
    assert!(
        error.starts_with("backroom boot failed with 4 configuration problems:"),
        "{error}"
    );
    assert!(
        error.contains("field `note`: `.bytes()` goes on number fields"),
        "{error}"
    );
    assert!(error.contains("field `note`: `clear_when_hidden`"), "{error}");
    assert!(
        error.contains("field `stamped_at`: `.bytes()` goes on number fields"),
        "{error}"
    );
    assert!(error.contains("field `stamped_at`: `.toggle()` is a switch"), "{error}");
}

/// A conditional field with its own problem on a store that isn't atomic: two causes, two
/// problems.
#[tokio::test]
async fn a_conditional_field_on_a_named_connection() {
    let error = fx_error(sib_fx::Sib::LedgerWhen).await;
    assert!(
        error.starts_with("backroom boot failed with 2 configuration problems:"),
        "{error}"
    );
    assert!(error.contains("its condition reads `name` itself"), "{error}");
    assert!(error.contains("a conditional field needs an atomic store"), "{error}");
}

/// A relation declaration that doesn't resolve doesn't hide another resource's default filters.
#[tokio::test]
async fn a_relation_problem_keeps_other_default_filters() {
    let error = fx_error(sib_fx::Sib::DefaultsElsewhere).await;
    assert_eq!(
        error,
        report(&[
            &format!(
                "{MAIN}: `owners.Kit Count`: relation field names are lowercase letters, digits and `_`, starting \
                 with a letter; rename it"
            ),
            &format!("{MAIN}: resource `kits`: default_filters: `name` isn't a filterable field"),
        ])
    );
}

/// A relation predicate in the default filters is refused though a declaration of the same
/// resource doesn't resolve: the refusal reads no declaration.
#[tokio::test]
async fn a_relation_problem_keeps_the_placement_checks() {
    let error = fx_error(sib_fx::Sib::DeclsAndDefaults).await;
    assert_eq!(
        error,
        report(&[
            &format!(
                "{MAIN}: `owners.Kit Count`: relation field names are lowercase letters, digits and `_`, starting \
                 with a letter; rename it"
            ),
            &format!(
                "{MAIN}: resource `owners`: default_filters: relation predicates can't be URL chips; use \
                 `View::new(..).default()` or a named filter's `.default(..)`"
            ),
        ])
    );
}

/// A shaped field's refused patch doesn't hide its server value's problem.
#[tokio::test]
async fn a_shaped_field_keeps_its_server_value_check() {
    let error = fx_error(sib_fx::Sib::ShapedServer).await;
    assert_eq!(
        error,
        report(&[
            &format!(
                "{MAIN}: resource `kits`: field `tags`: `filterable` doesn't go on a shaped field; add \
                 `.raw_json()` to keep the raw JSON field"
            ),
            &format!("{MAIN}: resource `kits`: field `tags`: `default` and `set_on_save` both fill it in; keep one"),
        ])
    );
}

/// A relation field named like a field is one problem, its declaration's.
#[tokio::test]
async fn a_relation_named_like_a_field() {
    let error = fx_error(sib_fx::Sib::FieldClash).await;
    assert!(!error.contains('\n'), "one problem: {error}");
    assert!(error.contains("already a field"), "{error}");
}

/// A `view_as_from` naming no panel reports that, and boot doesn't panic reading it.
#[tokio::test]
async fn view_as_from_unknown_panel_doesnt_panic() {
    let error = boot_error(vec![panel("main").view_as_from::<common::User>(["nowhere"])]).await;
    assert!(
        error.contains(
            "backroom: impersonation: `view_as_from` of `main` names `nowhere`, which isn't a registered panel"
        ),
        "{error}"
    );
}

/// `base_fields` and a relation field to `target` showing `display`, narrowed (with `error`, its
/// clause's own problem).
fn narrowed(target: &str, display: &str, error: Option<&str>) -> Vec<FieldDef> {
    let mut related = FieldDef::new("related_id", FieldType::Relation(RelationDef::new(target, display)));
    let mut relatable = backroom::schema::Relatable::default();
    relatable.error = error.map(str::to_owned);
    related.relatable = Some(relatable);
    let mut fields = base_fields();
    fields.push(related);
    fields
}

/// A narrowed relation to an unregistered resource is reported once, by the narrowing; a
/// refused narrowing to a registered one still has its display field checked.
#[tokio::test]
async fn narrowed_relations_and_their_targets() {
    let error = boot_error(vec![
        panel("main").resource(Probe::with_fields("probes", narrowed("nowhere", "title", None))),
    ])
    .await;
    assert_eq!(
        error,
        format!(
            "{MAIN}: resource `probes`: field `related_id`: it points at `nowhere`, which has no registered resource"
        )
    );
    let error = boot_error(vec![
        panel("main")
            .resource(Probe::with_fields(
                "probes",
                narrowed("others", "nope", Some("the clause is broken")),
            ))
            .resource(Probe::new("others")),
    ])
    .await;
    assert_eq!(
        error,
        report(&[
            &format!("{MAIN}: resource `probes`: field `related_id`: the clause is broken"),
            &format!("{MAIN}: resource `probes`: field `related_id` displays unknown field `nope` of `others`"),
        ])
    );
}

/// A page that fails after its id still claims the id.
#[tokio::test]
async fn a_failed_page_keeps_its_id() {
    let error = boot_error(vec![
        panel("main")
            .page(Page::new("ops", "One"))
            .page(Page::new("ops", "Two").widget(Tile("tile", &[]))),
    ])
    .await;
    assert_eq!(
        error,
        report(&[
            &format!("{MAIN}: page `ops` has no section and no action"),
            &format!("{MAIN}: page `ops` is declared twice"),
        ])
    );
}

/// A global resource reaching two tenant-bound ones through related lists.
pub mod reach_fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_boards")]
    #[derive(Admin)]
    pub struct Board {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Board {
        fn options(o: &mut Options<Self>) {
            o.global();
            o.related(Task::board_id);
            o.related(Memo::board_id);
        }
    }

    #[model(table = "m35_tasks")]
    #[derive(Admin)]
    pub struct Task {
        pub id: i64,
        pub team_id: i64,
        pub name: String,
        pub board_id: i64,
        #[belongs_to]
        pub board: BelongsTo<Board>,
    }

    #[backroom::resource]
    impl ModelResource for Task {
        fn options(o: &mut Options<Self>) {
            o.tenant(Task::team_id);
        }
    }

    #[model(table = "m35_memos")]
    #[derive(Admin)]
    pub struct Memo {
        pub id: i64,
        pub team_id: i64,
        pub body: String,
        pub board_id: i64,
        #[belongs_to]
        pub board: BelongsTo<Board>,
    }

    #[backroom::resource]
    impl ModelResource for Memo {
        fn options(o: &mut Options<Self>) {
            o.tenant(Memo::team_id);
        }
    }
}

/// Each related list of a global resource that reaches a tenant-bound one is reported.
#[tokio::test]
async fn every_related_list_out_of_the_tenant() {
    let error = boot_error(vec![
        panel("main")
            .tenancy(Tenancy::claim("team_id"))
            .discover(reach_fx::MODULE),
    ])
    .await;
    assert!(
        error.starts_with("backroom boot failed with 2 configuration problems:"),
        "{error}"
    );
    assert!(error.contains("the tenant-bound `tasks` (a related list)"), "{error}");
    assert!(error.contains("the tenant-bound `memos` (a related list)"), "{error}");
}

// --- The database checks ---------------------------------------------------------------------------

/// A lot with writable badges through `m35_lot_badges`, whose tables a test makes itself.
pub mod pivot_fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_lots")]
    #[derive(Admin)]
    pub struct Lot {
        pub id: i64,
        pub name: String,
        #[belongs_to_many(table = "m35_lot_badges")]
        pub badges: BelongsToMany<Badge>,
    }

    #[model(table = "m35_badges")]
    #[derive(Admin)]
    pub struct Badge {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Lot {
        fn fields(f: &mut Fields<Self>) {
            f.many(Lot::badges);
        }
    }
}

/// Boot's refusal of `m35_lot_badges`, which has only a plain index.
const NO_UNIQUE: &str = "`lots.badges` writes the pivot `m35_lot_badges`, which has no unconditional unique index \
                         on exactly `lot_id` and `badge_id`";

/// A scratch database holding the lot tables, the pivot's pair index unique or not.
fn lot_tables(unique: bool) -> common::scratch::Scratch {
    let unique = if unique { "UNIQUE " } else { "" };
    common::scratch().with_sql(vec![
        "CREATE TABLE m35_lots (id BIGINT PRIMARY KEY, name VARCHAR(100) NOT NULL)".to_owned(),
        "CREATE TABLE m35_badges (id BIGINT PRIMARY KEY, name VARCHAR(100) NOT NULL)".to_owned(),
        "CREATE TABLE m35_lot_badges (lot_id BIGINT NOT NULL, badge_id BIGINT NOT NULL)".to_owned(),
        format!("CREATE {unique}INDEX m35_lot_badges_pair ON m35_lot_badges (lot_id, badge_id)"),
    ])
}

fn lots(id: &str) -> BackroomPanel {
    panel(id).admin_roles(["admin"]).discover(pivot_fx::MODULE)
}

/// Boots `panels` on `db`, then removes the database.
async fn boot_scratch(db: common::scratch::Scratch, panels: Vec<BackroomPanel>) -> Result<(), String> {
    let app = common::configure_panels_on(panels, db.url()).create();
    let booted = app.boot().await.map(drop).map_err(|error| {
        let error = error.to_string();
        error
            .strip_prefix("booting `backroom::BackroomPanel` failed: ")
            .map_or(error.clone(), str::to_owned)
    });
    drop(app);
    db.discard().await;
    booted
}

/// The database isn't read while the configuration has a problem; once it has none, the
/// database's problem is reported.
#[tokio::test]
async fn phase_barrier() {
    let error = boot_scratch(lot_tables(false), vec![lots("admin").accent("blue")])
        .await
        .expect_err("the accent");
    assert_eq!(error, "backroom panel `admin`: accent `blue`: use #rgb or #rrggbb");
    let error = boot_scratch(lot_tables(false), vec![lots("admin")])
        .await
        .expect_err("the pivot");
    assert!(
        error.starts_with(&format!("backroom panel `admin`: {NO_UNIQUE}")),
        "{error}"
    );
    assert!(!error.contains('\n'), "{error}");
}

/// The database's problems are reported for every panel: a pivot in one, stale files in
/// another.
#[tokio::test]
async fn phase_two_reports_every_panel() {
    let db = lot_tables(false);
    let migrated = common::configure_on(panel("main"), db.url()).create();
    migrated.command("migrate").await.assert_successful();
    migrated
        .scope(async || {
            laravel::db::default_connection()?
                .query(laravel::db::AssertSqlSafe(
                    "INSERT INTO backroom_uploads (id, panel, token_hash, actor_kind, actor_id, resource, target, \
                     disk, destination, object_key, parent, object_hash, client_name, content_type, size, status, \
                     tombstone, claim, record_key, created_at, deadline) VALUES ('row-1', 'portal', 'token-1', \
                     'human', 'user:1', 'products', 'manual', 'gone', 'old', 'backroom/manuals/object-1.pdf', \
                     'backroom/manuals', 'hash-1', 'manual.pdf', 'application/pdf', 10, 'attached', false, 0, NULL, \
                     '2026-12-05 10:00:00', '2026-12-06 10:00:00')"
                        .to_owned(),
                ))
                .statement()
                .await
        })
        .await
        .expect("seeded");
    drop(migrated);
    let error = boot_scratch(db, vec![lots("admin"), panel("portal").admin_roles(["admin"])])
        .await
        .expect_err("both panels");
    assert!(
        error.starts_with("backroom boot failed with 2 configuration problems:"),
        "{error}"
    );
    assert!(
        error.contains(&format!("\n  1. backroom panel `admin`: {NO_UNIQUE}")),
        "{error}"
    );
    assert!(
        error.contains("\n  2. backroom panel `portal`: stale file destinations: "),
        "{error}"
    );
}

/// What the database checks learn reaches the runtime the panel serves.
#[tokio::test]
async fn phase_two_reaches_the_served_runtime() {
    let db = lot_tables(true);
    let app = common::configure_panels_on(vec![lots("admin")], db.url()).create();
    app.boot().await.expect("a uniquely indexed pivot boots");
    let status = app
        .scope(async || {
            let registry = laravel::resolve::<backroom::PanelRegistry>().await.expect("registry");
            let runtime = registry.get("admin").expect("admin");
            backroom::relations::probe::pivot_status(runtime, "lots", "badges")
        })
        .await;
    assert_eq!(status, Some("verified"));
    db.drop(app).await;
}

// --- `probe::check_db` -----------------------------------------------------------------------------

/// A crate with two writable pivots.
pub mod pivots_fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};

    pub const MODULE: &str = module_path!();

    #[model(table = "m35_crates")]
    #[derive(Admin)]
    pub struct Crate {
        pub id: i64,
        pub name: String,
        #[belongs_to_many(table = "m35_crate_tags", foreign_join_key = "crate_id", related_join_key = "tag_id")]
        pub tags: BelongsToMany<Tag>,
        #[belongs_to_many(
            table = "m35_crate_labels",
            foreign_join_key = "crate_id",
            related_join_key = "label_id"
        )]
        pub labels: BelongsToMany<Label>,
    }

    #[model(table = "m35_tags")]
    #[derive(Admin)]
    pub struct Tag {
        pub id: i64,
        pub name: String,
    }

    #[model(table = "m35_labels")]
    #[derive(Admin)]
    pub struct Label {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Crate {
        fn fields(f: &mut Fields<Self>) {
            f.many(Crate::tags);
            f.many(Crate::labels);
        }
    }
}

/// `check_db` reports every pivot without its unique index, numbered.
#[tokio::test]
async fn check_db_reports_every_pivot() {
    let db = common::scratch();
    let app = common::configure_panels_on(
        vec![panel("main").admin_roles(["admin"]).discover(pivots_fx::MODULE)],
        db.url(),
    )
    .create();
    app.boot().await.expect("pivots that don't exist yet boot");
    let checked = app
        .scope(async || {
            let connection = laravel::db::default_connection().expect("connection");
            for sql in [
                "CREATE TABLE m35_crate_tags (crate_id BIGINT NOT NULL, tag_id BIGINT NOT NULL)",
                "CREATE TABLE m35_crate_labels (crate_id BIGINT NOT NULL, label_id BIGINT NOT NULL)",
            ] {
                connection.query(sql).statement().await.expect(sql);
            }
            let registry = laravel::resolve::<backroom::PanelRegistry>().await.expect("registry");
            backroom::relations::probe::check_db(registry.default_panel())
                .await
                .map_err(|error| error.to_string())
        })
        .await;
    let error = checked.expect_err("both pivots");
    assert!(
        error.starts_with("2 configuration problems:\n  1. `crates.tags` writes the pivot `m35_crate_tags`"),
        "{error}"
    );
    assert!(
        error.contains("\n  2. `crates.labels` writes the pivot `m35_crate_labels`"),
        "{error}"
    );
    db.drop(app).await;
}

// --- The database's settings and a default connection that fails -----------------------------------

/// `app` with every connection out of MySQL's strict mode.
fn without_strict_mode(app: laravel::foundation::ApplicationBuilder) -> Application {
    app.with_config(|config, _| {
        let database = config.section_mut::<laravel::config::database::Database>();
        for connection in database.connections.values_mut() {
            *connection = connection
                .clone()
                .initialize("SET SESSION sql_mode = 'NO_ENGINE_SUBSTITUTION'");
        }
    })
    .create()
}

fn booting_error(error: &laravel::Error) -> String {
    let error = error.to_string();
    error
        .strip_prefix("booting `backroom::BackroomPanel` failed: ")
        .map_or(error.clone(), str::to_owned)
}

/// MySQL's settings are read only once the configuration is sound, and alone read as
/// they always have.
#[tokio::test]
async fn settings_after_static() {
    crate::only_on!(MySql, "MySQL's sql_mode");
    let db = common::scratch();
    let app = without_strict_mode(common::configure_on(panel("main").accent("blue"), db.url()));
    let error = booting_error(&app.boot().await.expect_err("the accent"));
    assert_eq!(error, format!("{MAIN}: accent `blue`: use #rgb or #rrggbb"));
    drop(app);
    let app = without_strict_mode(common::configure_on(panel("main"), db.url()));
    let error = booting_error(&app.boot().await.expect_err("no strict mode"));
    assert!(error.starts_with("backroom: "), "{error}");
    assert!(error.contains("STRICT_TRANS_TABLES"), "{error}");
    assert!(!error.contains('\n'), "{error}");
    drop(app);
    db.discard().await;
}

/// A rack on the `analytics` connection with read-only volumes, and a sheet with a file.
pub mod rack_fx {
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};

    pub const MODULE: &str = module_path!();

    #[model(connection = "analytics", table = "m35_racks")]
    #[derive(Admin)]
    pub struct Rack {
        pub id: i64,
        pub name: String,
        #[belongs_to_many(table = "m35_rack_volumes")]
        pub volumes: BelongsToMany<Volume>,
    }

    #[model(connection = "analytics", table = "m35_volumes")]
    #[derive(Admin)]
    pub struct Volume {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Rack {
        fn fields(f: &mut Fields<Self>) {
            f.many(Rack::volumes).read_only();
        }
    }

    #[model(table = "m35_sheets")]
    #[derive(Admin)]
    pub struct Sheet {
        pub id: i64,
        pub name: String,
        pub manual: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for Sheet {
        fn fields(f: &mut Fields<Self>) {
            f.field(Sheet::manual).file(Accept::PDF);
        }
    }
}

/// A panel with a writable pivot and a file field on the default connection, and a read-only
/// pivot on `analytics`.
fn racks() -> BackroomPanel {
    panel("main")
        .admin_roles(["admin"])
        .discover(pivot_fx::MODULE)
        .discover(rack_fx::MODULE)
}

/// A default connection that can't be opened doesn't fail boot, and the checks on a
/// named connection still run.
#[tokio::test]
async fn failed_default_connection_doesnt_cascade() {
    let analytics = common::scratch().with_sql(vec![
        "CREATE TABLE m35_racks (id BIGINT PRIMARY KEY, name VARCHAR(100) NOT NULL)".to_owned(),
        "CREATE TABLE m35_volumes (id BIGINT PRIMARY KEY, name VARCHAR(100) NOT NULL)".to_owned(),
        "CREATE TABLE m35_rack_volumes (rack_id BIGINT NOT NULL, volume_id BIGINT NOT NULL)".to_owned(),
    ]);
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("missing/db.sqlite");
    let url = analytics.url().to_owned();
    let app = common::configure_on(racks(), &format!("sqlite://{}?mode=rwc", missing.display()))
        .with_config(move |config, _| {
            config.database.add_connection(
                "analytics",
                laravel::config::database::ConnectionConfig::new(url.clone()),
            );
        })
        .create();
    app.boot().await.expect("an unreadable default connection boots");
    let statuses = app
        .scope(async || {
            let registry = laravel::resolve::<backroom::PanelRegistry>().await.expect("registry");
            let runtime = registry.default_panel();
            (
                backroom::relations::probe::pivot_status(runtime, "racks", "volumes"),
                backroom::relations::probe::pivot_status(runtime, "lots", "badges"),
            )
        })
        .await;
    assert_eq!(statuses, (Some("verified"), Some("unverified")));
    drop(app);
    analytics.discard().await;
}

/// A MySQL default connection that can't be reached is one problem, its settings',
/// though the panel has pivots and files to check.
#[tokio::test]
async fn unreachable_mysql_default_is_one_problem() {
    crate::only_on!(MySql, "MySQL's settings check");
    let app = common::configure_on(
        panel("main")
            .admin_roles(["admin"])
            .discover(pivot_fx::MODULE)
            .discover(rack_fx::MODULE),
        "mysql://root@127.0.0.1:1/m35_closed",
    )
    .create();
    let error = booting_error(&app.boot().await.expect_err("an unreachable MySQL"));
    assert!(error.starts_with("backroom: "), "{error}");
    assert!(!error.contains('\n'), "{error}");
}
