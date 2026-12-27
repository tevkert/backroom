//! Deferred work across a deploy: two applications on one scratch database and one disk root,
//! the first where the work is requested, the second (built after the declaration changed) where
//! it is decided or started.
//!
//! What a deploy changes is either a [`Variant`] (read when the second application resolves its
//! panel, so its actions capture it) or a [`Source`]: which module's models serve the slugs, as a
//! deploy that pointed a resource at another table, key or relation would.

use std::path::Path;
use std::sync::Mutex;

use backroom::action::{ModelAction, OnRefusal, QueueSpec};
use backroom::prelude::*;
use laravel::db::col;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::common;

/// This module's path.
pub const MODULE: &str = module_path!();

/// The bearer API mount.
pub const API: &str = "/api/admin/v2";

/// The parcels' slug, whatever model serves it.
pub const SLUG: &str = "m48_parcels";

/// What a deployed declaration changed in the actions and the import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Base,
    /// `ship` skips what it can't run.
    SkipAndReport,
    /// `ship` skips what it can't run, and the `worker` role may no longer run it.
    SkipAndRolesGone,
    /// `sweep` runs directly.
    NotQueued,
    /// `sweep` and `pack` destroy.
    Destructive,
    /// `pack` runs on one record.
    Single,
    /// Everything `ship` shows changed, and nothing it does.
    Presentation,
    /// The import matches on the key.
    MatchOnKey,
    /// Agents import at most 50 rows.
    AgentRows,
    /// `ship` and `pack` mean something else now (revision 2).
    Revised,
    /// `ship` and `pack` take at most 20 targets, `sweep` 300.
    Fewer,
    /// `ship`, `sweep` and `pack` require agents to name every target's version.
    VersionsRequired,
    /// Imports writing more than 10 rows wait for an admin.
    ImportAboveTen,
    /// Imports writing more than 3 rows wait for an admin.
    ImportAboveThree,
    /// Imports writing more than 1 row wait for someone in finance.
    ImportFinance,
    /// Imports never wait for anyone.
    ImportOpen,
    ChangeGrants,
    ResolverPanic,
    ResolverMissing,
}

impl Variant {
    /// The import's `approval_above`, if any.
    pub fn import_above(self) -> Option<(u64, &'static str)> {
        match self {
            Self::ImportAboveTen => Some((10, "admin")),
            Self::ImportAboveThree => Some((3, "admin")),
            Self::ImportFinance => Some((1, "finance")),
            Self::ImportOpen => None,
            _ => Some((1, "admin")),
        }
    }

    /// The freshness of `ship`, `sweep` and `pack`.
    fn freshness(self) -> backroom::action::Freshness {
        if self == Self::VersionsRequired {
            backroom::action::Freshness::Required
        } else {
            backroom::action::Freshness::Optional
        }
    }
}

/// Which module's models serve the slugs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// Parcels with tags, soft-deleting, keyed by `id`.
    #[default]
    Parcels,
    /// The parcels without soft deletes.
    NoTrash,
    /// The parcels keyed by `ref_id`.
    ByRef,
    /// The slug over the crates' table.
    Crates,
    /// The tags through the join table's other two columns.
    Remapped,
    /// The tags field linking labels.
    Labels,
    /// The tags keyed by `ref_id`.
    TagsByRef,
    /// The parcels read over a second connection.
    Elsewhere,
    /// The parcels in a hand-written store that doesn't name its table.
    Handwritten,
    /// That store, no longer saying which connection it writes on.
    HandwrittenApart,
}

impl Source {
    fn modules(self) -> Vec<String> {
        let base = module_path!();
        let modules: &[&str] = match self {
            Self::Parcels => &["parcels", "tags"],
            Self::NoTrash => &["no_trash", "tags"],
            Self::ByRef => &["by_ref", "tags"],
            Self::Crates => &["crates"],
            Self::Remapped => &["remapped", "tags"],
            Self::Labels => &["to_labels", "labels"],
            Self::TagsByRef => &["tags_by_ref"],
            Self::Elsewhere => &["elsewhere"],
            Self::Handwritten | Self::HandwrittenApart => &[],
        };
        modules.iter().map(|module| format!("{base}::{module}")).collect()
    }
}

static VARIANT: Mutex<Variant> = Mutex::new(Variant::Base);

/// One deploy at a time: [`VARIANT`] is process-wide.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The variant the application resolving its panel now builds.
pub fn variant() -> Variant {
    *VARIANT.lock().expect("the variant")
}

fn set_variant(variant: Variant) {
    *VARIANT.lock().expect("the variant") = variant;
}

// --- actions ---------------------------------------------------------------------------------

/// The input every action here takes.
#[derive(Clone, Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct Note {
    pub note: Option<String>,
}

/// Adds one to `touched` on the targets of `table` (addressed by `key`).
async fn touch(table: &'static str, key: &'static str, ids: Vec<String>) -> Result<ActionResponse, BackroomError> {
    let keys: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    laravel::db::table(table)
        .filter(col(key).is_in(keys))
        .update(laravel::db::Values::new().set("touched", col("touched") + 1))
        .await
        .map_err(BackroomError::from_laravel)?;
    Ok(ActionResponse::message("Touched."))
}

fn admins_approve() -> ApprovalPolicy {
    ApprovalPolicy::Required {
        approver_roles: vec!["admin".to_owned()],
        ttl_seconds: 3600,
    }
}

/// A direct action that waits for an admin; what it shows and how it refuses follow the variant.
#[derive(Clone, Copy, Debug)]
pub struct Ship {
    pub variant: Variant,
    pub table: &'static str,
    pub key: &'static str,
}

impl Action for Ship {
    type Input = Note;

    fn name(&self) -> &'static str {
        "ship"
    }
    fn label(&self) -> &'static str {
        if self.variant == Variant::Presentation {
            "Send"
        } else {
            "Ship"
        }
    }
    fn description(&self) -> &'static str {
        if self.variant == Variant::Presentation {
            "Sends the parcels."
        } else {
            "Ships the parcels."
        }
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::Mutating
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        if self.variant == Variant::ChangeGrants {
            ApprovalPolicy::Required {
                approver_roles: vec!["finance".to_owned()],
                ttl_seconds: 3600,
            }
        } else {
            admins_approve()
        }
    }
    fn may_require_approval(&self) -> bool {
        true
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        match self.variant {
            Variant::SkipAndRolesGone => &["admin"],
            Variant::Presentation => &["admin", "worker", "clerk"],
            _ => &["admin", "worker"],
        }
    }
    fn placement(&self) -> Placement {
        if self.variant == Variant::Presentation {
            Placement::BULK.with(Placement::DETAIL)
        } else {
            Placement::all_for(ActionTarget::Records)
        }
    }
    fn confirm_text(&self) -> Option<&'static str> {
        (self.variant == Variant::Presentation).then_some("Send these?")
    }
    fn primary(&self) -> bool {
        self.variant == Variant::Presentation
    }
    fn icon(&self) -> Option<&'static str> {
        (self.variant == Variant::Presentation).then_some("send")
    }
    fn sheet(&self) -> bool {
        self.variant == Variant::Presentation
    }
    fn revision(&self) -> u32 {
        if self.variant == Variant::Revised { 2 } else { 1 }
    }
    fn max_targets(&self) -> usize {
        if self.variant == Variant::Fewer { 20 } else { 100 }
    }
    fn freshness(&self) -> backroom::action::Freshness {
        self.variant.freshness()
    }
    fn on_refusal(&self) -> OnRefusal {
        if matches!(self.variant, Variant::SkipAndReport | Variant::SkipAndRolesGone) {
            OnRefusal::SkipAndReport
        } else {
            OnRefusal::FailAll
        }
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Note,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(touch(self.table, self.key, ids))
    }
}

impl<M> ModelAction<M> for Ship {}

/// A queued action that waits for an admin; whether it is queued and what it does follow the
/// variant.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub variant: Variant,
    pub table: &'static str,
    pub key: &'static str,
}

impl Action for Sweep {
    type Input = Note;

    fn name(&self) -> &'static str {
        "sweep"
    }
    fn label(&self) -> &'static str {
        "Sweep"
    }
    fn description(&self) -> &'static str {
        "Sweeps the parcels in the background."
    }
    fn side_effect(&self) -> SideEffect {
        if self.variant == Variant::Destructive {
            SideEffect::Destructive
        } else {
            SideEffect::Mutating
        }
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        admins_approve()
    }
    fn may_require_approval(&self) -> bool {
        true
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "worker"]
    }
    fn queue(&self) -> Option<QueueSpec> {
        (self.variant != Variant::NotQueued).then(QueueSpec::new)
    }
    fn max_targets(&self) -> usize {
        // Only a queued action runs on more than a page of records.
        match self.variant {
            Variant::NotQueued => 100,
            Variant::Fewer => 300,
            _ => 500,
        }
    }
    fn freshness(&self) -> backroom::action::Freshness {
        self.variant.freshness()
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Note,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(touch(self.table, self.key, ids))
    }
}

impl<M> ModelAction<M> for Sweep {}

/// A queued action anyone with the role runs at once; what it runs on follows the variant. The one
/// that `wipes` is destructive in every variant, so an agent's person may have to confirm it.
#[derive(Clone, Copy, Debug)]
pub struct Pack {
    pub wipes: bool,
    pub variant: Variant,
    pub table: &'static str,
    pub key: &'static str,
}

impl Action for Pack {
    type Input = Note;

    fn name(&self) -> &'static str {
        if self.wipes { "wipe" } else { "pack" }
    }
    fn label(&self) -> &'static str {
        if self.wipes { "Wipe" } else { "Pack" }
    }
    fn description(&self) -> &'static str {
        "Packs the parcels in the background."
    }
    fn side_effect(&self) -> SideEffect {
        if self.wipes || self.variant == Variant::Destructive {
            SideEffect::Destructive
        } else {
            SideEffect::Mutating
        }
    }
    fn approval(&self, _: &AdminContext) -> ApprovalPolicy {
        if self.variant == Variant::ChangeGrants {
            admins_approve()
        } else {
            ApprovalPolicy::None
        }
    }
    fn may_require_approval(&self) -> bool {
        true
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "worker"]
    }
    fn target(&self) -> ActionTarget {
        if self.variant == Variant::Single {
            ActionTarget::Single
        } else {
            ActionTarget::Records
        }
    }
    fn placement(&self) -> Placement {
        Placement::all_for(self.target())
    }
    fn queue(&self) -> Option<QueueSpec> {
        Some(QueueSpec::new())
    }
    fn revision(&self) -> u32 {
        if self.variant == Variant::Revised { 2 } else { 1 }
    }
    fn max_targets(&self) -> usize {
        if self.variant == Variant::Fewer { 20 } else { 100 }
    }
    fn freshness(&self) -> backroom::action::Freshness {
        self.variant.freshness()
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        ids: Vec<String>,
        _: Note,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(touch(self.table, self.key, ids))
    }
}

impl<M> ModelAction<M> for Pack {}

/// A standalone action that reads only.
#[derive(Clone, Copy, Debug)]
pub struct Tally;

impl Action for Tally {
    type Input = NoInput;

    fn name(&self) -> &'static str {
        "tally"
    }
    fn label(&self) -> &'static str {
        "Tally"
    }
    fn description(&self) -> &'static str {
        "Counts."
    }
    fn side_effect(&self) -> SideEffect {
        SideEffect::ReadOnly
    }
    fn allowed_roles(&self) -> &'static [&'static str] {
        &["admin", "worker"]
    }
    fn target(&self) -> ActionTarget {
        ActionTarget::Standalone
    }
    fn placement(&self) -> Placement {
        Placement::INDEX
    }
    fn run<'a>(
        &'a self,
        _: &'a AdminContext,
        _: Vec<String>,
        _: NoInput,
    ) -> futures::future::BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async { Ok(ActionResponse::message("Counted.")) })
    }
}

impl<M> ModelAction<M> for Tally {}

/// The parcels' resource over model `$model` of `$table`, keyed by `$key`, with the extra
/// declarations `$more` (its many field).
macro_rules! parcels {
    ($model:ident, $table:literal, $key:literal, |$f:ident| $more:block) => {
        #[backroom::resource]
        impl ModelResource for $model {
            fn options(o: &mut Options<Self>) {
                o.slug($crate::m48_fixtures::SLUG);
                let variant = $crate::m48_fixtures::variant();
                o.import(move |i| {
                    if let Some((above, role)) = variant.import_above() {
                        i.approval_above(above, [role]);
                    }
                    i.modes(ImportModes::CREATE | ImportModes::UPDATE | ImportModes::UPSERT)
                        .roles(["admin", "worker"])
                        .agents_max_rows(if variant == $crate::m48_fixtures::Variant::AgentRows {
                            50
                        } else {
                            100
                        });
                    if variant == $crate::m48_fixtures::Variant::MatchOnKey {
                        i.match_on($model::id);
                    } else {
                        i.match_on($model::name);
                    }
                });
            }

            fn fields($f: &mut Fields<Self>) {
                $f.field($model::id);
                $f.field($model::name).filterable(true).rules(rules![unique]);
                $f.field($model::status).filterable(true);
                $f.field($model::touched);
                $more
            }

            fn policy() -> Policy<Self> {
                Policy::admins().allow(["worker"], Ops::ALL)
            }

            fn actions() -> Actions<Self> {
                let variant = $crate::m48_fixtures::variant();
                let (table, key) = ($table, $key);
                actions![
                    $crate::m48_fixtures::Ship { variant, table, key },
                    $crate::m48_fixtures::Sweep { variant, table, key },
                    $crate::m48_fixtures::Pack {
                        wipes: false,
                        variant,
                        table,
                        key
                    },
                    $crate::m48_fixtures::Pack {
                        wipes: true,
                        variant,
                        table,
                        key
                    },
                    $crate::m48_fixtures::Tally
                ]
            }
        }
    };
}

/// The tags (and labels) every worker reads.
macro_rules! linkable {
    ($model:ident, $slug:literal) => {
        #[backroom::resource]
        impl ModelResource for $model {
            fn options(o: &mut Options<Self>) {
                o.slug($slug);
            }

            fn fields(f: &mut Fields<Self>) {
                f.field($model::id);
                f.field($model::name);
            }

            fn policy() -> Policy<Self> {
                Policy::admins().allow(["worker"], Ops::READ)
            }
        }
    };
}

fn tags_rule() -> ApprovalRule {
    ApprovalRule::by(["admin"])
}

pub mod tags {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_tags")]
    #[derive(Admin)]
    pub struct Tag {
        pub id: i64,
        pub ref_id: i64,
        pub name: String,
    }

    linkable!(Tag, "m48_tags");
}

pub mod labels {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_labels")]
    #[derive(Admin)]
    pub struct Label {
        pub id: i64,
        pub ref_id: i64,
        pub name: String,
    }

    linkable!(Label, "m48_labels");
}

pub mod parcels {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};
    use laravel::time::Timestamp;

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
        #[belongs_to_many(table = "m48_parcel_tag")]
        pub tags: BelongsToMany<super::tags::Tag>,
    }

    parcels!(Parcel, "m48_parcels", "id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

pub mod no_trash {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        #[belongs_to_many(table = "m48_parcel_tag")]
        pub tags: BelongsToMany<super::tags::Tag>,
    }

    parcels!(Parcel, "m48_parcels", "id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

pub mod elsewhere {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m48_parcels", connection = "elsewhere")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for Parcel {
        fn options(o: &mut Options<Self>) {
            o.slug(super::SLUG);
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["worker"], Ops::ALL)
        }
    }
}

pub mod handwritten {
    use backroom::prelude::*;
    use futures::future::BoxFuture;
    use laravel::db::{self, col};
    use serde_json::Value;

    pub struct Store {
        inner: ModelStore<super::no_trash::Parcel>,
        on_default: bool,
    }

    impl ResourceStore for Store {
        fn capabilities(&self) -> StoreCapabilities {
            self.inner.capabilities().delete(true)
        }

        fn list<'a>(
            &'a self,
            ctx: &'a AdminContext,
            q: ListQuery,
            scope: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
            self.inner.list(ctx, q, scope)
        }

        fn get<'a>(
            &'a self,
            ctx: &'a AdminContext,
            id: String,
            scope: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<Option<Value>, BackroomError>> {
            self.inner.get(ctx, id, scope)
        }

        fn delete<'a>(
            &'a self,
            _: &'a AdminContext,
            id: String,
            _: Option<FilterExpr>,
        ) -> BoxFuture<'a, Result<(), BackroomError>> {
            Box::pin(async move {
                let id: i64 = id.parse().map_err(|_| BackroomError::NotFound)?;
                db::table("m48_parcels").filter(col("id").eq(id)).delete().await?;
                Ok(())
            })
        }

        fn db_connection(&self) -> Option<Option<&'static str>> {
            self.on_default.then_some(None)
        }
    }

    pub struct Parcels(Store);

    impl Parcels {
        pub fn new(on_default: bool) -> Self {
            let inner = ModelStore::read_only(fields());
            Self(Store { inner, on_default })
        }
    }

    fn fields() -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer),
            FieldDef::new("name", FieldType::String),
        ]
    }

    impl Resource for Parcels {
        type Store = Store;

        fn slug(&self) -> &'static str {
            super::SLUG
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
            &self.0
        }
        fn access<'a>(&'a self, _: &'a AdminContext, _: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
            Box::pin(async { Ok(Access::Allow) })
        }
    }
}

pub mod by_ref {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};
    use laravel::time::Timestamp;

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        #[key]
        pub ref_id: i64,
        #[default]
        pub id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
        #[belongs_to_many(table = "m48_parcel_tag")]
        pub tags: BelongsToMany<super::tags::Tag>,
    }

    parcels!(Parcel, "m48_parcels", "ref_id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

pub mod crates {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::model;
    use laravel::time::Timestamp;

    #[model(table = "m48_crates")]
    #[derive(Admin)]
    pub struct Crate {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
    }

    parcels!(Crate, "m48_crates", "id", |f| {});
}

pub mod remapped {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};
    use laravel::time::Timestamp;

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
        #[belongs_to_many(table = "m48_parcel_tag", foreign_join_key = "p_ref", related_join_key = "t_ref")]
        pub tags: BelongsToMany<super::tags::Tag>,
    }

    parcels!(Parcel, "m48_parcels", "id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

pub mod to_labels {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};
    use laravel::time::Timestamp;

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
        #[belongs_to_many(table = "m48_parcel_tag", related_join_key = "tag_id")]
        pub tags: BelongsToMany<super::labels::Label>,
    }

    parcels!(Parcel, "m48_parcels", "id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

pub mod tags_by_ref {
    use backroom::import::ImportModes;
    use backroom::prelude::*;
    use laravel::model::{BelongsToMany, model};
    use laravel::time::Timestamp;

    #[model(table = "m48_tags")]
    #[derive(Admin)]
    pub struct Tag {
        #[key]
        pub ref_id: i64,
        pub id: i64,
        pub name: String,
    }

    linkable!(Tag, "m48_tags");

    #[model(table = "m48_parcels")]
    #[derive(Admin)]
    pub struct Parcel {
        pub id: i64,
        #[default]
        pub ref_id: i64,
        pub name: String,
        #[default]
        pub status: String,
        #[default]
        pub touched: i64,
        pub deleted_at: Option<Timestamp>,
        #[belongs_to_many(table = "m48_parcel_tag", related_join_key = "tag_id")]
        pub tags: BelongsToMany<Tag>,
    }

    parcels!(Parcel, "m48_parcels", "id", |f| {
        f.many(Parcel::tags)
            .write_roles(["admin", "worker"])
            .approval(super::tags_rule());
    });
}

// --- deploys ---------------------------------------------------------------------------------

/// An application on `database` whose `local` disk is `root`, serving `source`'s models.
fn deploy_on(database: &str, root: &Path, source: Source) -> Application {
    let root = root.to_path_buf();
    let mut panel = match variant() {
        Variant::ResolverPanic => common::panel().actor_resolver(|_| async { panic!("resolver sentinel") }),
        Variant::ResolverMissing => common::panel().actor_resolver(|_| async { Err(laravel::abort(404)) }),
        _ => common::panel(),
    };
    for module in source.modules() {
        panel = panel.discover(module);
    }
    if matches!(source, Source::Handwritten | Source::HandwrittenApart) {
        panel = panel.resource(handwritten::Parcels::new(source == Source::Handwritten));
    }
    let elsewhere = laravel::config::database::ConnectionConfig::new(database);
    common::configure_on(panel, database)
        .with_config(move |config, _| {
            if source == Source::Elsewhere {
                config.database.connections.insert("elsewhere".to_owned(), elsewhere);
            }
            config.filesystems.disks.insert(
                "local".to_owned(),
                laravel::config::filesystems::DiskConfig::Local(laravel::config::filesystems::LocalDisk::new(root)),
            );
        })
        .create()
}

/// The first application and, once deployed, the second, on one database and disk.
pub struct Deploys {
    pub before: Application,
    after: Option<Application>,
    root: tempfile::TempDir,
    scratch: Option<common::scratch::Scratch>,
    _serial: tokio::sync::MutexGuard<'static, ()>,
}

impl Deploys {
    /// The first application, of the base declarations, migrated.
    pub async fn new() -> Self {
        Self::start(Source::Parcels, Variant::Base).await
    }

    /// The first application, of `source`'s base declarations, migrated.
    pub async fn new_on(source: Source) -> Self {
        Self::start(source, Variant::Base).await
    }

    /// The first application, of `variant`'s declarations, migrated.
    pub async fn new_as(variant: Variant) -> Self {
        Self::start(Source::Parcels, variant).await
    }

    async fn start(source: Source, variant: Variant) -> Self {
        let serial = SERIAL.lock().await;
        set_variant(variant);
        let root = tempfile::tempdir().expect("a disk root");
        let scratch = common::scratch();
        let before = deploy_on(scratch.url(), root.path(), source);
        before.boot().await.expect("boots");
        set_variant(Variant::Base);
        before.command("migrate").await.assert_successful();
        Self {
            before,
            after: None,
            root,
            scratch: Some(scratch),
            _serial: serial,
        }
    }

    /// Deploys `variant` of `source` as the second application.
    pub async fn deploy(&mut self, source: Source, variant: Variant) -> &Application {
        set_variant(variant);
        let url = self.scratch.as_ref().expect("the scratch database").url().to_owned();
        let app = deploy_on(&url, self.root.path(), source);
        // Booted now, so its panel resolves with this variant.
        app.boot().await.expect("boots");
        set_variant(Variant::Base);
        self.after.insert(app)
    }

    /// The second application.
    pub fn after(&self) -> &Application {
        self.after.as_ref().expect("deployed")
    }

    pub async fn drop(mut self) {
        let scratch = self.scratch.take().expect("the scratch database");
        drop(self.after.take());
        scratch.drop(self.before).await;
    }
}

// --- people and data -------------------------------------------------------------------------

/// The admin who decides (`user:1`).
pub async fn admin(app: &Application) -> String {
    common::token(app, "user:1", ActorKind::Human, &["admin"]).await
}

/// A person who requests (`user:2`, a worker).
pub async fn worker(app: &Application) -> String {
    common::token(app, "user:2", ActorKind::Human, &["worker"]).await
}

/// An agent who requests (a worker).
pub async fn agent(app: &Application) -> String {
    common::token(app, "agent:courier", ActorKind::Agent, &["worker"]).await
}

/// Parcels `P-1`..`P-n` (each `ref_id` 100 more than its id) and a crate per parcel, and tags
/// `T-1`, `T-2`; returns the parcels' ids.
pub async fn seed(app: &Application, n: usize) -> Vec<i64> {
    app.scope(async move || {
        for i in 1..=n {
            for table in ["m48_parcels", "m48_crates"] {
                laravel::db::table(table)
                    .insert(laravel::db::values! { name: format!("P-{i}"), status: "new" })
                    .await?;
            }
        }
        for i in 1..=2 {
            for table in ["m48_tags", "m48_labels"] {
                laravel::db::table(table)
                    .insert(laravel::db::values! { name: format!("T-{i}") })
                    .await?;
            }
        }
        for table in ["m48_parcels", "m48_crates", "m48_tags", "m48_labels"] {
            laravel::db::table(table)
                .update(laravel::db::Values::new().set("ref_id", col("id") + 100))
                .await?;
        }
        laravel::db::table("m48_parcels")
            .order_by(col("id").asc())
            .pluck::<i64>("id")
            .await
    })
    .await
    .expect("seeded")
}

/// The `touched` count of every parcel (by id) and crate.
pub async fn touched(app: &Application) -> (Vec<i64>, Vec<i64>) {
    app.scope(async || {
        let read = async |table: &'static str| {
            laravel::db::table(table)
                .order_by(col("id").asc())
                .pluck::<i64>("touched")
                .await
        };
        Ok::<_, laravel::Error>((read("m48_parcels").await?, read("m48_crates").await?))
    })
    .await
    .expect("touched")
}

/// Whether nothing was touched.
pub async fn untouched(app: &Application) -> bool {
    let (parcels, crates) = touched(app).await;
    parcels.iter().chain(&crates).all(|count| *count == 0)
}

/// `POST` an action on the parcels.
pub async fn act(app: &Application, token: &str, action: &str, body: Value) -> TestResponse {
    app.post(format!("{API}/resources/{SLUG}/actions/{action}"))
        .token(token)
        .json(body)
        .await
}

/// Requests `action` on `ids`; returns the pending approval's id.
pub async fn pending(app: &Application, token: &str, action: &str, ids: &[i64], input: Value) -> String {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let reply = act(app, token, action, json!({ "target_ids": ids, "input": input })).await;
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body["approval_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a pending approval: {body}"))
        .to_owned()
}

/// Queues `action` on `ids` with the queue faked, so the run waits; returns its id.
pub async fn queued(app: &Application, token: &str, action: &str, ids: &[i64]) -> String {
    let queue = app.scope(async || laravel::queue::fake()).await;
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let reply = act(app, token, action, json!({ "target_ids": ids, "input": {} })).await;
    drop(queue);
    let body = reply.json();
    assert_eq!(reply.status(), 202, "{body}");
    body["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a queued run: {body}"))
        .to_owned()
}

/// Approves `approval` on `app` as `token`.
pub async fn approve(app: &Application, token: &str, approval: &str) -> TestResponse {
    app.post(format!("{API}/approvals/{approval}/approve"))
        .token(token)
        .json(json!({}))
        .await
}

/// Approves `approval` with the queue faked, so its run waits; returns the run's id.
pub async fn approved_run(app: &Application, token: &str, approval: &str) -> String {
    let queue = app.scope(async || laravel::queue::fake()).await;
    let reply = approve(app, token, approval).await;
    drop(queue);
    assert!(reply.status().is_success(), "{}", reply.json());
    stored_approval(app, approval)
        .await
        .run_id
        .unwrap_or_else(|| panic!("a run for {approval}"))
}

/// Delivers run `id` on `app`, as its queue's worker would.
pub async fn deliver(app: &Application, id: &str) {
    let id = id.to_owned();
    app.scope(async move || backroom::runs::execute(&id).await)
        .await
        .expect("delivered");
}

/// The stored approval.
pub async fn stored_approval(app: &Application, id: &str) -> backroom::Approval {
    let id = id.to_owned();
    app.scope(async move || {
        backroom::Approval::query()
            .filter(backroom::Approval::id.eq(id))
            .first()
            .await
    })
    .await
    .expect("read")
    .expect("an approval")
}

/// The stored run.
pub async fn stored_run(app: &Application, id: &str) -> backroom::runs::Run {
    let id = id.to_owned();
    app.scope(async move || {
        backroom::runs::Run::query()
            .filter(backroom::runs::Run::id.eq(id))
            .first()
            .await
    })
    .await
    .expect("read")
    .expect("a run")
}

/// The run's error code, as stored.
pub fn error_code(run: &backroom::runs::Run) -> Value {
    run.error_json
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .map_or(Value::Null, |error| error["code"].clone())
}

/// Every `approval.stale` audit row's `after`, as an admin reads the log.
pub async fn stale_audits(app: &Application) -> Vec<Value> {
    let admin = admin(app).await;
    let response = app
        .get(format!("{API}/audit?event=approval.stale&per_page=100"))
        .token(&admin)
        .await;
    response.assert_ok();
    response.json()["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|row| row["after"].clone())
        .collect()
}

/// How many notices name approval `id`.
pub async fn notices(app: &Application, id: &str) -> i64 {
    common::count_sql(
        app,
        format!("SELECT COUNT(*) FROM backroom_notifications WHERE approval_id = '{id}'"),
    )
    .await
}

/// Runs `sql` on `app`'s database.
pub async fn execute(app: &Application, sql: String) {
    app.scope(async move || {
        laravel::db::default_connection()?
            .query(laravel::db::AssertSqlSafe(sql))
            .statement()
            .await
    })
    .await
    .expect("executed");
}

/// Asserts `approval` ended `stale` with `code`, its `409` said `message`, one `approval.stale`
/// audit row carries the code, and nothing was touched.
pub async fn assert_stale_approval(app: &Application, reply: &TestResponse, approval: &str, code: &str, message: &str) {
    let body = reply.json();
    assert_eq!(reply.status(), 409, "{body}");
    assert_eq!(body["error"]["message"], message, "{body}");
    let stored = stored_approval(app, approval).await;
    assert_eq!(stored.status, backroom::ApprovalStatus::Stale, "{approval}");
    assert_eq!(stored.decision_reason.as_deref(), Some(code), "{approval}");
    assert!(stored.run_id.is_none(), "no run: {approval}");
    assert!(
        stale_audits(app).await.contains(&json!({ "reason": code })),
        "an approval.stale row with the reason {code}"
    );
    assert!(untouched(app).await, "nothing ran");
}

/// The message of a `contract_changed` approval.
pub const CHANGED: &str = "What this action does changed since it was requested; request it again.";
/// The message of a `contract_missing` approval.
pub const MISSING: &str =
    "This was requested before an upgrade and can't be checked against the current version; request it again.";

/// A role the resolver refuses ends the work before any import policy or settings check.
pub async fn assert_refused_before_import_drift(app: &Application) {
    execute(app, "UPDATE users SET role='nobody' WHERE id=2".to_owned()).await;
    app.command("backroom:preflight --json --strict")
        .await
        .assert_exit_code(0)
        .assert_output_contains("already_stale");
    execute(app, "UPDATE users SET role='worker' WHERE id=2".to_owned()).await;
}
