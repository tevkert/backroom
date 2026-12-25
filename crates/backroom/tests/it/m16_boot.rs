//! The relation boot errors that need no database. Each test switches one declaration on
//! (a thread-local read by the resource files; each test runs on its own current-thread runtime)
//! and asserts boot's exact message.

use std::cell::Cell;
use std::time::Duration;

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, BelongsToMany, MorphKey, MorphedByMany, join_row, model, morph};
use laravel::testing::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Valid,
    BadName,
    FieldClash,
    ViewClash,
    NoResource,
    SeveralResources,
    UnknownTarget,
    NotModelStore,
    NotRelationField,
    ViaNotRelation,
    BrokenChain,
    ThreeHops,
    RedactedViaColumn,
    NonNumericSum,
    Connections,
    NotAMethod,
    Morph,
    FilteredPivot,
    MaxItemsZero,
    MaxItemsOver,
    PivotWithoutTab,
    TwoWritable,
    WritableSelf,
    RequiredJoinColumn,
    WritableNamedConnection,
    ApprovalNoRoles,
    ApprovalTtlZero,
    ApprovalTtlOver,
}

thread_local! {
    static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
}

fn case() -> Case {
    CASE.get()
}

#[model(table = "b16_teams")]
#[derive(Admin)]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub secret: String,
}

#[backroom::resource]
impl ModelResource for Team {
    fn fields(f: &mut Fields<Self>) {
        f.field(Team::secret).redact();
    }
}

#[model(table = "b16_authors")]
#[derive(Admin)]
pub struct Author {
    pub id: i64,
    pub name: String,
    pub team_id: i64,
    #[belongs_to]
    pub team: BelongsTo<Team>,
}

#[morph]
pub enum Taggable {
    Post(Post),
}

#[join_row(table = "taggables")]
pub struct Tagging {
    pub taggable: MorphKey<Taggable>,
}

#[join_row(table = "award_post")]
pub struct Award {
    pub level: String,
}

#[model(table = "b16_badges")]
#[derive(Admin)]
pub struct Badge {
    pub id: i64,
    pub name: String,
}

#[model(table = "b16_posts")]
#[derive(Admin)]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub plain_id: i64,
    pub author_id: i64,
    #[belongs_to]
    pub author: BelongsTo<Author>,
    #[belongs_to_many]
    pub labels: BelongsToMany<Label>,
    #[belongs_to_many(table = "featured_labels", filter = Label::name.eq("hot"))]
    pub featured: BelongsToMany<Label>,
    #[belongs_to_many(table = "post_related", related_join_key = "related_id")]
    pub related: BelongsToMany<Post>,
    #[belongs_to_many]
    pub badges: BelongsToMany<Badge, Award>,
}

#[backroom::resource]
impl ModelResource for Post {
    fn views() -> Views<Self> {
        match case() {
            Case::ViewClash => views![View::new("reply_count", "Replies").filter(field(Post::title).eq("x"))],
            _ => Views::new(),
        }
    }

    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::Valid => {
                f.via("team_name", (Post::author_id, Author::team_id), Team::name)
                    .sortable(true);
                f.count("reply_count", Reply::post_id).label("Replies");
                f.sum("reply_score", Reply::post_id, Reply::score)
                    .filter(field(Reply::score).gt(0));
                f.count("label_count", Post::labels);
                f.many(Post::labels).max_items(10);
                f.many(Post::related).read_only();
                f.many(Post::badges).as_tab().pivot(Award::level).read_only();
            }
            Case::BadName => {
                f.count("Reply-Count", Reply::post_id);
            }
            Case::FieldClash => {
                f.count("title", Reply::post_id);
            }
            Case::ViewClash => {
                f.count("reply_count", Reply::post_id);
            }
            Case::NoResource => {
                f.count("orphans", Orphan::post_id);
            }
            Case::SeveralResources => {
                f.many(Post::labels).read_only();
            }
            Case::UnknownTarget => {
                f.count("reply_count", Reply::post_id).target("nope");
            }
            Case::NotModelStore => {
                f.count("reply_count", Reply::post_id).target("fixed");
            }
            Case::NotRelationField => {
                f.count("comment_count", Comment::post_id);
            }
            Case::ViaNotRelation => {
                f.via("plain_name", Post::plain_id, Team::name);
            }
            Case::BrokenChain => {
                f.via("broken", (Post::author_id, Reply::post_id), Post::title);
            }
            Case::ThreeHops => {
                f.via("far", (Post::author_id, Author::team_id, Team::id), Team::name);
            }
            Case::RedactedViaColumn => {
                f.via("team_secret", (Post::author_id, Author::team_id), Team::secret);
            }
            Case::NonNumericSum => {
                f.sum("post_sum", Reply::post_id, Reply::post_id);
            }
            Case::Connections => {
                f.count("remote_count", Remote::post_id);
            }
            Case::NotAMethod => {
                f.many(|post: &Post| post.labels()).read_only();
            }
            Case::FilteredPivot => {
                f.many(Post::featured).read_only();
            }
            Case::MaxItemsZero => {
                f.many(Post::labels).read_only().max_items(0);
            }
            Case::MaxItemsOver => {
                f.many(Post::labels).read_only().max_items(501);
            }
            Case::PivotWithoutTab => {
                f.many(Post::badges).read_only().pivot(Award::level);
            }
            Case::TwoWritable => {
                f.many(Post::labels);
            }
            Case::WritableSelf => {
                f.many(Post::related);
            }
            Case::RequiredJoinColumn => {
                f.many(Post::badges).as_tab();
            }
            Case::ApprovalNoRoles => {
                f.many(Post::labels).approval(ApprovalRule::by(Vec::<String>::new()));
            }
            Case::ApprovalTtlZero => {
                f.many(Post::labels)
                    .approval(ApprovalRule::by(["admin"]).ttl(Duration::from_millis(500)));
            }
            Case::ApprovalTtlOver => {
                f.many(Post::labels)
                    .approval(ApprovalRule::by(["admin"]).ttl(Duration::from_secs(7 * 86_400 + 1)));
            }
            Case::Morph | Case::WritableNamedConnection => {}
        }
    }
}

#[model(table = "b16_labels")]
#[derive(Admin)]
pub struct Label {
    pub id: i64,
    pub name: String,
    #[belongs_to_many]
    pub posts: BelongsToMany<Post>,
    #[morphed_by_many(Tagging::taggable)]
    pub tagged_posts: MorphedByMany<Post>,
}

#[backroom::resource]
impl ModelResource for Label {
    fn fields(f: &mut Fields<Self>) {
        match case() {
            Case::Valid => {
                f.many(Label::posts).read_only();
            }
            Case::Morph => {
                f.many(Label::tagged_posts).read_only();
            }
            Case::TwoWritable => {
                f.many(Label::posts);
            }
            _ => {}
        }
    }
}

#[model(table = "b16_replies")]
#[derive(Admin)]
pub struct Reply {
    pub id: i64,
    pub body: String,
    pub score: i64,
    pub post_id: i64,
    #[belongs_to]
    pub post: BelongsTo<Post>,
}

/// A child whose `post_id` isn't a belongs-to field.
#[model(table = "b16_comments")]
#[derive(Admin)]
pub struct Comment {
    pub id: i64,
    pub body: String,
    pub post_id: i64,
}

/// A model with no resource.
#[model(table = "b16_orphans")]
pub struct Orphan {
    pub id: i64,
    pub post_id: i64,
}

/// A child on another connection, which is also where a writable relation can't live.
#[model(connection = "analytics", table = "b16_remotes")]
#[derive(Admin)]
pub struct Remote {
    pub id: i64,
    pub name: String,
    pub post_id: i64,
    #[belongs_to]
    pub post: BelongsTo<Post>,
    #[belongs_to_many(table = "remote_labels")]
    pub labels: BelongsToMany<Label>,
}

#[backroom::resource]
impl ModelResource for Remote {
    fn fields(f: &mut Fields<Self>) {
        if case() == Case::WritableNamedConnection {
            f.many(Remote::labels);
        }
    }
}

/// A store that isn't a `ModelStore`.
struct FixedStore;

impl ResourceStore for FixedStore {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default().read_only(true)
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Ok(ListPage::new(Vec::new(), 1, 25, None)) })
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

struct Fixed;

impl Resource for Fixed {
    type Store = FixedStore;

    fn slug(&self) -> &'static str {
        "fixed"
    }
    fn label(&self) -> &'static str {
        "Fixed"
    }
    fn plural_label(&self) -> &'static str {
        "Fixed"
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::new("id", FieldType::Integer).read_only()]
    }
    fn store(&self) -> &Self::Store {
        &FixedStore
    }
}

/// A second resource of `Label`.
struct LabelsAgain {
    store: ModelStore<Label>,
}

impl Resource for LabelsAgain {
    type Store = ModelStore<Label>;

    fn slug(&self) -> &'static str {
        "labels-again"
    }
    fn label(&self) -> &'static str {
        "Label"
    }
    fn plural_label(&self) -> &'static str {
        "Labels"
    }
    fn title_field(&self) -> Option<&'static str> {
        Some("name")
    }
    fn fields(&self) -> Vec<FieldDef> {
        labels_again_fields()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

fn labels_again_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::new("id", FieldType::Integer).read_only(),
        FieldDef::new("name", FieldType::String),
    ]
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("m16")
        .admin_roles(["admin"])
        .resource(Fixed)
        .discover(module_path!())
}

fn application(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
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

fn assert_message(error: &str, expected: &str) {
    assert!(error.contains(expected), "expected `{expected}` in: {error}");
    assert!(!error.contains('\n'), "one cause, one problem: {error}");
}

#[laravel::test]
async fn valid_declarations_resolve_into_typed_hops() {
    CASE.set(Case::Valid);
    let app = application(panel()).create();
    app.boot().await.expect("boots");
    let lines = app
        .scope(async || {
            let rt = laravel::resolve::<backroom::PanelRegistry>()
                .await
                .map(|registry| registry.default_panel().clone())?;
            Ok::<_, laravel::Error>(rt.relation_lines())
        })
        .await
        .expect("runtime");
    assert_eq!(
        lines,
        [
            "labels.posts: many field max 50 read-only | labels -> label_post(label_id, post_id) -> posts",
            "posts.team_name: via name | posts.author_id -> authors | authors.team_id -> teams",
            "posts.reply_count: count | posts <- replies.post_id",
            "posts.reply_score: sum score filtered | posts <- replies.post_id",
            "posts.label_count: count | posts -> label_post(post_id, label_id) -> labels",
            "posts.labels: many field max 10 writable | posts -> label_post(post_id, label_id) -> labels",
            "posts.related: many field max 50 read-only | posts -> post_related(post_id, related_id) -> posts",
            "posts.badges: many tab max 50 read-only pivot [level] | posts -> award_post(post_id, badge_id) -> badges",
        ]
    );
}

#[laravel::test]
async fn relation_field_names_are_snake_case_and_unique() {
    assert_message(
        &boot_error(Case::BadName).await,
        "`posts.Reply-Count`: relation field names are lowercase letters, digits and `_`, starting with a letter; \
         rename it",
    );
    assert_message(
        &boot_error(Case::FieldClash).await,
        "`posts.title`: the name is already a field of `posts`; rename one of them",
    );
    assert_message(
        &boot_error(Case::ViewClash).await,
        "`posts.reply_count`: the name is already a view of `posts`; rename one of them",
    );
}

#[laravel::test]
async fn a_hop_target_needs_exactly_one_resource_or_a_target() {
    assert_message(
        &boot_error(Case::NoResource).await,
        "`posts.orphans`: `Orphan` has no registered resource; register one (`#[derive(Admin)]`), or drop the field",
    );
    let several = boot_error_with(
        Case::SeveralResources,
        panel().resource(LabelsAgain {
            store: ModelStore::read_only(labels_again_fields()),
        }),
    )
    .await;
    assert_message(
        &several,
        "`posts.labels`: `Label` has several resources (`labels-again`, `labels`); name one with `.target(\"slug\")`",
    );
    assert_message(
        &boot_error(Case::UnknownTarget).await,
        "`posts.reply_count`: `.target(\"nope\")` names no registered resource; name a resource of `Reply`",
    );
}

#[laravel::test]
async fn every_side_of_a_plan_is_a_model_store_on_one_connection() {
    assert_message(
        &boot_error(Case::NotModelStore).await,
        "`posts.reply_count`: the store of `fixed` isn't a `ModelStore`; a relation plan reads through `ModelStore` \
         on every side",
    );
    assert_message(
        &boot_error(Case::Connections).await,
        "`posts.remote_count`: `posts` is on the `default` connection and `remotes` on `analytics`; a relation plan \
         reads one connection, so move one model or drop the field",
    );
}

#[laravel::test]
async fn hops_step_through_relation_fields() {
    assert_message(
        &boot_error(Case::NotRelationField).await,
        "`posts.comment_count`: `comments.post_id` isn't a relation field of `comments` to `posts`; count children \
         by their belongs-to field to this resource",
    );
    assert_message(
        &boot_error(Case::ViaNotRelation).await,
        "`posts.plain_name`: `plain_id` isn't a relation field of `posts`; a via path steps through belongs-to \
         fields",
    );
    assert_message(
        &boot_error(Case::BrokenChain).await,
        "`posts.broken`: `posts.author_id` points at `authors`, but the next step `post_id` is a column of `Reply`; \
         each step must start where the last one points",
    );
    assert_message(
        &boot_error(Case::ThreeHops).await,
        "`posts.far`: a via path takes at most 2 hops, and this one has 3; show a nearer column",
    );
}

#[laravel::test]
async fn via_and_sum_columns_must_be_safe_to_derive() {
    assert_message(
        &boot_error(Case::RedactedViaColumn).await,
        "`posts.team_secret`: it shows `teams.secret`, which is redacted or write-only there; a via column would \
         leak it",
    );
    assert_message(
        &boot_error(Case::NonNumericSum).await,
        "`posts.post_sum`: it sums `replies.post_id`, which isn't a number; sum an integer, float or decimal field",
    );
}

#[laravel::test]
async fn many_declarations_take_plain_unfiltered_relation_methods() {
    assert_message(
        &boot_error(Case::NotAMethod).await,
        "it takes a many-to-many relation method `#[model]` generates, such as `Article::tags`; pass the method \
         itself",
    );
    assert_message(
        &boot_error(Case::Morph).await,
        "`labels.tagged_posts`: `Label::tagged_posts` is a polymorphic many-to-many relation, and backroom relates \
         through `#[belongs_to_many]` only; drop the field",
    );
    let filtered = boot_error(Case::FilteredPivot).await;
    assert_message(
        &filtered,
        "`posts.featured` filters its pivot; backroom doesn't support filtered pivots.",
    );
}

#[laravel::test]
async fn many_fields_keep_their_limits() {
    assert_message(
        &boot_error(Case::MaxItemsZero).await,
        "`posts.labels`: `max_items` is 1 to 500, and it's 0",
    );
    assert_message(
        &boot_error(Case::MaxItemsOver).await,
        "`posts.labels`: `max_items` is 1 to 500, and it's 501",
    );
    assert_message(
        &boot_error(Case::PivotWithoutTab).await,
        "`posts.badges`: pivot columns show in a tab; add `.as_tab()`",
    );
}

#[laravel::test]
async fn writable_relations_have_one_writer_and_attachable_rows() {
    assert_message(
        &boot_error(Case::TwoWritable).await,
        "`labels.posts` and `posts.labels` both write the pivot `label_post`; only one side of a pivot is writable, \
         so make one `.read_only()`",
    );
    assert_message(
        &boot_error(Case::WritableSelf).await,
        "`posts.related`: `related` relates `Post` to itself, and self-relations are read-only; add `.read_only()`",
    );
    assert_message(
        &boot_error(Case::RequiredJoinColumn).await,
        "`posts.badges`: the join row's `level` column is required, so backroom can't attach rows; give it a \
         database default (`#[default]`), make it an `Option`, or add `.read_only()`",
    );
    assert_message(
        &boot_error(Case::WritableNamedConnection).await,
        "`remotes.labels`: writable relations live on the default connection with their audit rows, and `remotes` \
         uses `analytics`; add `.read_only()`",
    );
}

/// An approval rule names its approvers and waits 1 second to 7 days; boot
/// refuses anything else instead of clamping it.
#[laravel::test]
async fn approval_rules_name_approvers_and_wait_one_second_to_seven_days() {
    assert_message(
        &boot_error(Case::ApprovalNoRoles).await,
        "`posts.labels`: its approval rule names no approver roles; pass at least one to `ApprovalRule::by`",
    );
    assert_message(
        &boot_error(Case::ApprovalTtlZero).await,
        "`posts.labels`: its approval rule's TTL is 1 second to 7 days, and it's 500ms",
    );
    assert_message(
        &boot_error(Case::ApprovalTtlOver).await,
        "`posts.labels`: its approval rule's TTL is 1 second to 7 days, and it's 604801s",
    );
}
