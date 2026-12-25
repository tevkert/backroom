//! Where relation predicates are refused at boot. Each test switches one
//! placement on (a thread-local read by the resource files; each test runs on its own
//! current-thread runtime) and asserts boot's message. The valid case boots with predicates in a
//! toggle and a view, nested two deep.

use std::cell::Cell;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, BelongsToMany, model};
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    PolicyScope,
    BareAllScope,
    BaseQuery,
    MetricFilter,
    DefaultFilters,
    CountFilter,
    DepthThree,
    InputFilter,
    FilterWith,
    NoResource,
    InnerColumn,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "p16_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub author_id: Option<i64>,
    #[belongs_to]
    pub author: BelongsTo<Option<Author>>,
    #[belongs_to_many]
    pub labels: BelongsToMany<Label>,
}

fn labelled() -> Clause<Post> {
    Clause::has(Post::labels, field(Label::name).eq("hot"))
}

#[backroom::resource]
impl ModelResource for Post {
    fn base_query() -> Option<Clause<Self>> {
        (case() == Case::BaseQuery).then(labelled)
    }

    fn options(o: &mut Options<Self>) {
        if case() == Case::DefaultFilters {
            o.default_filters(labelled());
        }
    }

    fn fields(f: &mut Fields<Self>) {
        f.many(Post::labels).read_only();
        if case() == Case::CountFilter {
            f.count("label_count", Post::labels)
                .filter(Clause::has(Label::post_id, Clause::all()));
        }
    }

    fn filters() -> Filters<Self> {
        match case() {
            // Input filters are allowed now; one whose shape varies stays refused.
            Case::InputFilter => filters![Filter::new("labelled", |on: bool| {
                if on {
                    Clause::has(Post::labels, field(Label::name).eq("a"))
                } else {
                    Clause::doesnt_have(Post::labels, field(Label::name).eq("a"))
                }
            })],
            Case::DepthThree => filters![Filter::toggle("deep", || {
                Clause::related(
                    Post::author_id,
                    Clause::<Author>::has(
                        Post::author_id,
                        Clause::related(Post::author_id, Clause::<Author>::all()),
                    ),
                )
            })],
            Case::NoResource => filters![Filter::toggle("orphaned", || Clause::has(
                Orphan::post_id,
                Clause::all()
            ))],
            Case::InnerColumn => filters![Filter::toggle("secretly", || {
                Clause::has(Post::labels, field(Label::secret).eq("x"))
            })],
            _ => filters![
                Filter::toggle("hot", labelled),
                // Depth 2: the post's author wrote a post titled "Hello".
                Filter::toggle("prolific", || {
                    Clause::related(
                        Post::author_id,
                        Clause::<Author>::has(Post::author_id, field(Post::title).eq("Hello")),
                    )
                }),
            ],
        }
    }

    fn views() -> Views<Self> {
        match case() {
            Case::FilterWith => views![
                View::new("mine", "Mine").filter_with((Post::title,), |_: &AdminContext| {
                    Some(Clause::has(Post::labels, Clause::all()))
                })
            ],
            _ => views![View::new("unlabelled", "Unlabelled").filter(Clause::doesnt_have(Post::labels, Clause::all()))],
        }
    }

    fn metrics() -> Metrics<Self> {
        match case() {
            Case::MetricFilter => metrics![Metric::count("Hot posts").filter(labelled())],
            _ => Metrics::new(),
        }
    }

    fn policy() -> Policy<Self> {
        match case() {
            Case::PolicyScope => Policy::admins().scope(["staff"], Ops::LIST, labelled()),
            Case::BareAllScope => Policy::admins().scope(["staff"], Ops::LIST, Clause::all()),
            _ => Policy::admins(),
        }
    }
}

#[model(table = "p16_authors")]
#[derive(Admin)]
pub struct Author {
    pub id: i64,
    pub name: String,
}

#[model(table = "p16_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub secret: String,
    pub post_id: Option<i64>,
}

#[backroom::resource]
impl ModelResource for Label {
    fn fields(f: &mut Fields<Self>) {
        f.remove((Label::secret,));
    }
}

/// A model with no resource.
#[model(table = "p16_orphans")]
pub struct Orphan {
    pub id: i64,
    pub post_id: i64,
}

fn application() -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(
                BackroomPanel::new("m16")
                    .admin_roles(["admin"])
                    .discover(module_path!()),
            );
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

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
    assert!(!error.contains('\n'), "one cause, one problem: {error}");
}

#[laravel::test]
async fn predicates_in_toggles_and_views_boot() {
    CASE.set(Case::Valid);
    application().create().boot().await.expect("boots");
}

#[laravel::test]
async fn scopes_and_base_queries_refuse_relation_predicates() {
    assert_message(
        &boot_error(Case::PolicyScope).await,
        "policy: a relation predicate can't be a policy scope",
    );
    assert_message(
        &boot_error(Case::BareAllScope).await,
        "a bare `Clause::all()` can't be a policy scope",
    );
    assert_message(
        &boot_error(Case::BaseQuery).await,
        "the base query can't hold a relation predicate",
    );
}

#[laravel::test]
async fn metrics_counts_and_default_filters_refuse_relation_predicates() {
    assert_message(
        &boot_error(Case::MetricFilter).await,
        "metric `hot_posts`: a relation predicate can't filter a metric",
    );
    assert_message(
        &boot_error(Case::DefaultFilters).await,
        "relation predicates can't be URL chips; use `View::new(..).default()` or a named filter's `.default(..)`",
    );
    // A count or sum filter may hold relation predicates; their paths resolve at
    // boot on the counted model, and this one doesn't.
    assert_message(
        &boot_error(Case::CountFilter).await,
        "`posts.label_count`: its filter: `labels.p16_labels.post_id`: `labels.post_id` isn't a relation field of `labels`",
    );
}

#[laravel::test]
async fn predicates_nest_two_deep_in_static_clauses_only() {
    assert_message(&boot_error(Case::DepthThree).await, "nest at most two deep");
    assert_message(
        &boot_error(Case::InputFilter).await,
        "filter `labelled`: `labelled` builds a different clause for different values; with a relation predicate, \
         build the same shape for every value",
    );
    assert_message(
        &boot_error(Case::FilterWith).await,
        "view `mine`: `filter_with` built a relation predicate",
    );
}

#[laravel::test]
async fn predicate_relations_resolve_like_relation_fields() {
    assert_message(
        &boot_error(Case::NoResource).await,
        "`Orphan` has no registered resource",
    );
    assert_message(
        &boot_error(Case::InnerColumn).await,
        "reads `secret`, which isn't a field of `labels`",
    );
}
