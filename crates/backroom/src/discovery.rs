//! Discovery: `#[derive(Admin)]` and `#[backroom::resource]` register their models with
//! `inventory`; `BackroomPanel::discover` resolves them at boot.

use std::any::TypeId;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::model_resource::{AdminModel, Config, Draft, ModelResource, build_draft};
use crate::panels::PanelMarker;
use crate::resource::ErasedResource;

/// What a registration's build sees of the panel.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct BuildContext {
    /// The panel's admin roles.
    pub admin_roles: Vec<String>,
    /// The panel's tenancy, when it has one.
    pub tenancy: Option<crate::tenancy::Tenancy>,
    /// The panel's id, which marked registrations must match.
    pub panel: String,
    /// The panel's policy for resources that don't write `fn policy()`.
    pub default_policy: Option<crate::policy::Policy<()>>,
    /// The file bindings other resources over this registration's table hold: their columns
    /// are left out of this one.
    pub(crate) owned_elsewhere: Vec<OwnedColumns>,
}

/// A file field whose original name or size another resource stores: that resource owns the
/// file column and the columns it stores into.
#[derive(Clone, Debug)]
pub(crate) struct OwnedColumns {
    /// The owning resource's slug.
    pub(crate) owner: String,
    /// The file field.
    pub(crate) file: String,
    /// The file column and the columns holding its name and size.
    pub(crate) columns: Vec<String>,
}

/// A model registered by `#[derive(Admin)]` (`configured: false`) or by a resource file
/// (`configured: true`).
pub struct Registration {
    /// The registering module (`module_path!()`); its first segment is the crate.
    pub module_path: &'static str,
    /// The model.
    pub model: fn() -> TypeId,
    /// Whether a resource file declared it.
    pub configured: bool,
    /// The panel marker's id of a marked resource file (`None`: unmarked).
    pub panel: Option<&'static str>,
    /// Builds the draft resource.
    pub build: fn(&BuildContext) -> Result<Box<dyn Draft>, String>,
}

inventory::collect!(Registration);

impl Registration {
    /// The zero-config registration `#[derive(Admin)]` submits.
    pub const fn derived<M: AdminModel + 'static>(module_path: &'static str) -> Self {
        Self {
            module_path,
            model: TypeId::of::<M>,
            configured: false,
            panel: None,
            build: build_derived::<M>,
        }
    }

    /// The registration `#[backroom::resource]` submits for `impl ModelResource<P> for M`.
    pub const fn configured<M: ModelResource<P> + 'static, P: PanelMarker>(module_path: &'static str) -> Self {
        Self {
            module_path,
            model: TypeId::of::<M>,
            configured: true,
            panel: if P::MARKED { Some(P::ID) } else { None },
            build: build_configured::<M, P>,
        }
    }
}

fn build_derived<M: AdminModel>(ctx: &BuildContext) -> Result<Box<dyn Draft>, String> {
    build_draft::<M>(ctx, Config::default())
}

fn build_configured<M: ModelResource<P>, P: PanelMarker>(ctx: &BuildContext) -> Result<Box<dyn Draft>, String> {
    build_draft::<M>(ctx, Config::of_resource::<P>())
}

/// Whether `scope` (a crate name or a module path that `discover` was given) covers a registration
/// made in `module`: the module itself or one below it.
fn covers(scope: &str, module: &str) -> bool {
    module
        .strip_prefix(scope)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// Resolves the discovered crates' (or modules') registrations against the explicitly registered resources:
/// a resource file replaces its model's derived registration; an explicit resource wins a slug
/// collision; belongs-to fields link to the resource of their target model. Returns the explicit
/// resources (in registration order) followed by the discovered ones (by slug).
///
/// # Errors
///
/// Every bad panel marker, model with two resource files, discovered slug collision, and model the
/// derive can't serve, ordered by message (each names its model first) and then by registering
/// module, so the order never depends on `TypeId`s.
pub(crate) fn resolve(
    crates: &[String],
    explicit: Vec<Arc<dyn ErasedResource>>,
    ctx: &BuildContext,
) -> Result<Vec<Arc<dyn ErasedResource>>, Vec<String>> {
    resolve_registrations(inventory::iter::<Registration>.into_iter(), crates, explicit, ctx)
}

fn resolve_registrations<'a>(
    registrations: impl Iterator<Item = &'a Registration>,
    crates: &[String],
    explicit: Vec<Arc<dyn ErasedResource>>,
    ctx: &BuildContext,
) -> Result<Vec<Arc<dyn ErasedResource>>, Vec<String>> {
    let registrations: Vec<&Registration> = registrations.collect();
    // (message, registering module), sorted before they're returned.
    let mut problems: Vec<(String, &'static str)> = Vec::new();
    let in_scope = |registration: &Registration| crates.iter().any(|scope| covers(scope, registration.module_path));
    // A marker's id must be a panel id, checked for every model this panel discovers
    // wherever the marked file is (a bad marker out of scope must not hide the model silently).
    let discovered: std::collections::BTreeSet<TypeId> = registrations
        .iter()
        .filter(|registration| in_scope(registration))
        .map(|registration| (registration.model)())
        .collect();
    for registration in &registrations {
        if let Some(id) = registration.panel
            && !crate::panels::is_valid_id(id)
            && discovered.contains(&(registration.model)())
        {
            let problem = match (registration.build)(ctx) {
                Ok(draft) => format!(
                    "model `{}` has a resource file for the panel marker id `{id}`, which isn't a panel id \
                     (`[a-z][a-z0-9_-]{{0,63}}`)",
                    draft.model_name()
                ),
                Err(error) => error,
            };
            problems.push((problem, registration.module_path));
        }
    }
    let mut chosen: BTreeMap<TypeId, &Registration> = BTreeMap::new();
    let mut twice: std::collections::BTreeSet<TypeId> = std::collections::BTreeSet::new();
    // Models with a resource file marked for another panel, wherever that file is: a marked file
    // outside this panel's discovery scope still makes the model that panel's.
    let elsewhere: std::collections::BTreeSet<TypeId> = registrations
        .iter()
        .filter(|registration| registration.panel.is_some_and(|id| id != ctx.panel))
        .map(|registration| (registration.model)())
        .collect();
    for registration in registrations
        .iter()
        .copied()
        .filter(|registration| in_scope(registration))
    {
        // Another panel's marked impl isn't this panel's.
        if registration.panel.is_some_and(|id| id != ctx.panel) {
            continue;
        }
        // A marked resource file beats an unmarked one, which beats the derive.
        let rank = |registration: &Registration| (registration.configured, registration.panel.is_some());
        let model = (registration.model)();
        match chosen.get(&model) {
            Some(existing) if existing.configured && rank(existing) == rank(registration) => {
                let problem = match (registration.build)(ctx) {
                    Ok(draft) => format!("model `{}` has two `#[backroom::resource]` impls", draft.model_name()),
                    Err(error) => error,
                };
                problems.push((problem, registration.module_path));
                twice.insert(model);
            }
            Some(existing) if rank(existing) > rank(registration) => {}
            _ => {
                chosen.insert(model, registration);
            }
        }
    }

    // A model whose resource files are all marked for other panels is theirs; its
    // derive alone doesn't bring it here. An unmarked resource file does.
    chosen.retain(|model, registration| registration.configured || !elsewhere.contains(model));
    // A model with two resource files is reported once, and left out.
    chosen.retain(|model, _| !twice.contains(model));

    let mut drafts: Vec<(Box<dyn Draft>, &Registration)> = Vec::new();
    for registration in chosen.values() {
        let draft = match (registration.build)(ctx) {
            Ok(draft) => draft,
            Err(error) => {
                problems.push((error, registration.module_path));
                continue;
            }
        };
        if explicit.iter().any(|res| res.slug() == draft.slug()) {
            continue;
        }
        if let Some((other, _)) = drafts.iter().find(|(other, _)| other.slug() == draft.slug()) {
            problems.push((
                format!(
                    "models `{}` and `{}` both use the slug `{}`; set one with `o.slug(..)` in a resource file",
                    other.model_name(),
                    draft.model_name(),
                    draft.slug()
                ),
                registration.module_path,
            ));
            continue;
        }
        drafts.push((draft, *registration));
    }
    if problems.is_empty() {
        leave_out_owned(&mut drafts, ctx, &mut problems);
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        return Err(problems.into_iter().map(|(problem, _)| problem).collect());
    }
    let mut drafts: Vec<Box<dyn Draft>> = drafts.into_iter().map(|(draft, _)| draft).collect();
    drafts.sort_by(|a, b| a.slug().cmp(b.slug()));

    let mut targets: BTreeMap<TypeId, (String, String)> = BTreeMap::new();
    for draft in &drafts {
        targets.insert(
            draft.model_type(),
            (draft.slug().to_owned(), draft.display_field().to_owned()),
        );
    }
    for res in &explicit {
        if let Some(model) = res.store().model_type() {
            targets.entry(model).or_insert_with(|| {
                let display = res.title_field().unwrap_or_else(|| res.id_field());
                (res.slug().to_owned(), display.to_owned())
            });
        }
    }

    // Every resource's display field and fields, by slug, for relation fields to link to.
    let mut fields: BTreeMap<String, (String, Vec<crate::schema::FieldDef>)> = BTreeMap::new();
    for draft in &drafts {
        fields.insert(
            draft.slug().to_owned(),
            (draft.display_field().to_owned(), draft.draft_fields().to_vec()),
        );
    }
    for res in &explicit {
        let display = res.title_field().unwrap_or_else(|| res.id_field());
        fields
            .entry(res.slug().to_owned())
            .or_insert_with(|| (display.to_owned(), res.fields().to_vec()));
    }

    let target = |model: TypeId| targets.get(&model).cloned();
    let lookup = |slug: &str| fields.get(slug).cloned();
    let mut resources = explicit;
    resources.extend(drafts.into_iter().map(|draft| draft.finish_linked(&target, &lookup)));
    Ok(resources)
}

/// The resource that stores a file's original name or size owns three columns: the file's and
/// the two it stores into. Every other discovered resource over the same table (by bare name,
/// whatever its connection or schema) is built again without them, so it can't show, sort,
/// filter, search, import, export, compute from, write or log them; one that names any of them
/// (in any case) is refused, naming both.
fn leave_out_owned(
    drafts: &mut [(Box<dyn Draft>, &Registration)],
    ctx: &BuildContext,
    problems: &mut Vec<(String, &'static str)>,
) {
    let table = |draft: &dyn Draft| draft.table_identity().map(|table| crate::files::owned_table(&table));
    // table -> every file binding on it.
    let mut owned: BTreeMap<String, Vec<OwnedColumns>> = BTreeMap::new();
    for (draft, _) in drafts.iter() {
        let Some(table) = table(draft.as_ref()) else {
            continue;
        };
        for field in draft.draft_fields() {
            let Some(file) = &field.file_meta_of else {
                continue;
            };
            let bindings = owned.entry(table.clone()).or_default();
            match bindings
                .iter_mut()
                .find(|binding| binding.owner == draft.slug() && binding.file == *file)
            {
                Some(binding) => binding.columns.push(field.name.clone()),
                None => bindings.push(OwnedColumns {
                    owner: draft.slug().to_owned(),
                    file: file.clone(),
                    columns: vec![file.clone(), field.name.clone()],
                }),
            }
        }
    }
    if owned.is_empty() {
        return;
    }
    for (draft, registration) in drafts.iter_mut() {
        let Some(bindings) = table(draft.as_ref()).and_then(|table| owned.get(&table)) else {
            continue;
        };
        let elsewhere: Vec<OwnedColumns> = bindings
            .iter()
            .filter(|binding| binding.owner != draft.slug())
            .cloned()
            .collect();
        if elsewhere.is_empty() {
            continue;
        }
        let narrowed = BuildContext {
            owned_elsewhere: elsewhere,
            ..ctx.clone()
        };
        match (registration.build)(&narrowed) {
            Ok(rebuilt) => *draft = rebuilt,
            Err(error) => problems.push((error, registration.module_path)),
        }
    }
}

#[cfg(test)]
mod tests {
    use laravel::model::model;
    use laravel::time::Timestamp;

    use super::*;
    use crate::model_resource::{ModelResource, Options};

    mod first {
        use super::*;

        #[model]
        #[derive(crate::Admin)]
        pub struct Item {
            pub id: i64,
            pub name: String,
            pub created_at: Timestamp,
            pub updated_at: Timestamp,
        }

        impl ModelResource for Item {
            fn options(o: &mut Options<Self>) {
                o.slug("goods");
            }
        }
    }

    mod second {
        use super::*;
        use crate::model_resource::Fields;

        #[model]
        #[derive(crate::Admin)]
        pub struct Item {
            pub id: i64,
            pub title: String,
        }

        impl ModelResource for Item {
            fn fields(f: &mut Fields<Self>) {
                f.field(Item::title).hide_on_create();
            }
        }
    }

    mod third {
        use laravel::db::Json;

        use super::*;
        use crate::policy::{Ops, Policy, field};

        #[model]
        #[derive(crate::Admin)]
        pub struct Item {
            pub id: i64,
            pub tags: Json<Vec<String>>,
        }

        impl ModelResource for Item {
            fn options(o: &mut Options<Self>) {
                o.slug("tagged");
            }

            fn policy() -> Policy<Self> {
                Policy::admins().scope(
                    ["editor"],
                    Ops::READ,
                    field(Item::tags).ne(Json(vec!["private".to_owned()])),
                )
            }
        }
    }

    mod hidden_key {
        use super::*;

        #[model]
        #[derive(crate::Admin)]
        pub struct Counter {
            #[serde(skip)]
            pub id: i64,
            pub count: i64,
        }
    }

    mod marked {
        use super::*;
        use crate::panels::PanelMarker;

        pub struct Portal;

        impl PanelMarker for Portal {
            const ID: &'static str = "portal";
        }

        pub struct Loud;

        impl PanelMarker for Loud {
            const ID: &'static str = "LOUD";
        }

        impl ModelResource<Portal> for super::first::Item {
            fn options(o: &mut Options<Self>) {
                o.slug("portal-goods");
            }
        }

        impl ModelResource<Loud> for super::second::Item {}
    }

    fn resolve_on(panel: &str, registrations: &[Registration]) -> Result<Vec<Arc<dyn ErasedResource>>, String> {
        let ctx = BuildContext {
            panel: panel.to_owned(),
            ..BuildContext::default()
        };
        resolve_registrations(registrations.iter(), &["x".to_owned()], Vec::new(), &ctx)
            .map_err(|errors| errors.join("\n"))
    }

    /// A panel takes unmarked registrations and its own marked ones; a model with both
    /// gets the marked one; a model marked only for other panels isn't brought in by its derive.
    #[test]
    fn a_panel_takes_its_own_marked_resource_files() {
        let derived = || Registration::derived::<first::Item>("x");
        let unmarked = || Registration::configured::<first::Item, ()>("x");
        let portal = || Registration::configured::<first::Item, marked::Portal>("x");
        for order in [[derived(), unmarked(), portal()], [portal(), unmarked(), derived()]] {
            assert_eq!(slugs(&resolve_on("portal", &order).expect("portal")), ["portal-goods"]);
            assert_eq!(slugs(&resolve_on("main", &order).expect("main")), ["goods"]);
        }
        for order in [[derived(), portal()], [portal(), derived()]] {
            assert_eq!(slugs(&resolve_on("portal", &order).expect("portal")), ["portal-goods"]);
            assert!(
                resolve_on("main", &order).expect("main").is_empty(),
                "the portal's model"
            );
        }
    }

    /// A marked file outside this panel's discovery scope still makes the model that panel's, and
    /// a bad marker there is refused rather than hiding the model.
    #[test]
    fn a_marked_file_outside_the_scope_still_counts() {
        let order = [
            Registration::derived::<first::Item>("x"),
            Registration::configured::<first::Item, marked::Portal>("elsewhere"),
        ];
        assert!(
            resolve_on("main", &order).expect("main").is_empty(),
            "the portal's model"
        );
        let loud = [
            Registration::derived::<second::Item>("x"),
            Registration::configured::<second::Item, marked::Loud>("elsewhere"),
        ];
        let error = resolve_on("main", &loud).err().expect("a bad marker");
        assert!(error.contains("`LOUD`"), "{error}");
        // A bad marker on a model this panel doesn't discover isn't this panel's to report.
        let unrelated = [Registration::configured::<second::Item, marked::Loud>("elsewhere")];
        assert!(resolve_on("main", &unrelated).expect("main").is_empty());
    }

    #[test]
    fn a_marker_id_must_be_a_panel_id() {
        let error = resolve_on("main", &[Registration::configured::<second::Item, marked::Loud>("x")])
            .err()
            .expect("a bad marker");
        assert!(error.contains("`LOUD`"), "{error}");
    }

    #[test]
    fn a_hidden_key_is_never_the_title() {
        let resources = resolve(&[Registration::derived::<hidden_key::Counter>("x")]).expect("resolves");
        assert_eq!(resources[0].title_field(), None);
        let source = crate::eject::eject(resources[0].as_ref()).expect("source");
        assert!(!source.contains(".title("), "{source}");
    }

    fn slugs(resources: &[Arc<dyn ErasedResource>]) -> Vec<String> {
        resources.iter().map(|res| res.slug().to_owned()).collect()
    }

    fn resolve(registrations: &[Registration]) -> Result<Vec<Arc<dyn ErasedResource>>, String> {
        resolve_registrations(
            registrations.iter(),
            &["x".to_owned()],
            Vec::new(),
            &BuildContext::default(),
        )
        .map_err(|errors| errors.join("\n"))
    }

    #[test]
    fn discovered_slugs_must_not_collide() {
        let error = resolve(&[
            Registration::derived::<first::Item>("x"),
            Registration::derived::<second::Item>("x"),
        ])
        .err()
        .expect("both are `items`");
        assert!(error.contains("both use the slug `items`"), "{error}");
    }

    #[test]
    fn a_resource_file_replaces_the_derived_registration_whatever_the_order() {
        for registrations in [
            [
                Registration::derived::<first::Item>("x"),
                Registration::configured::<first::Item, ()>("x"),
            ],
            [
                Registration::configured::<first::Item, ()>("x"),
                Registration::derived::<first::Item>("x"),
            ],
        ] {
            let resources = resolve(&registrations).expect("resolves");
            assert_eq!(slugs(&resources), ["goods"]);
        }
    }

    #[test]
    fn two_resource_files_for_one_model_fail() {
        let error = resolve(&[
            Registration::configured::<first::Item, ()>("x"),
            Registration::configured::<first::Item, ()>("x"),
        ])
        .err()
        .expect("two resource files");
        assert!(error.contains("two `#[backroom::resource]` impls"), "{error}");
    }

    #[test]
    fn create_needs_every_required_column_after_the_patches() {
        let resources = resolve(&[Registration::configured::<second::Item, ()>("x")]).expect("resolves");
        let capabilities = resources[0].store().capabilities();
        assert!(!capabilities.create, "`title` is required but hidden on create");
        assert!(capabilities.update);
    }

    #[test]
    fn a_policy_comparing_with_an_array_fails_boot() {
        let error = resolve(&[Registration::configured::<third::Item, ()>("x")])
            .err()
            .expect("array comparison");
        assert!(error.contains("`tags`") && error.contains("scalar"), "{error}");
    }

    mod secret {
        use super::*;
        use crate::model_resource::Fields;

        #[model]
        #[derive(crate::Admin)]
        pub struct Login {
            pub id: i64,
            pub name: String,
            #[serde(skip)]
            pub password: laravel::hash::PasswordHash,
        }

        impl ModelResource for Login {
            fn fields(f: &mut Fields<Self>) {
                f.field(Login::name).password();
            }
        }
    }

    #[test]
    fn only_password_columns_can_be_passwords() {
        let error = resolve(&[Registration::configured::<secret::Login, ()>("x")])
            .err()
            .expect("`name` isn't a password column");
        assert!(error.contains("isn't a `PasswordHash` column"), "{error}");
        let resources = resolve(&[Registration::derived::<secret::Login>("x")]).expect("zero-config");
        assert!(
            resources[0].field("password").is_none(),
            "passwords stay out unless opted in"
        );
        assert!(
            !resources[0].store().capabilities().create,
            "the required password can't be set"
        );
    }

    #[test]
    fn other_crates_are_ignored() {
        let registrations = [Registration::derived::<second::Item>("other")];
        assert!(resolve(&registrations).expect("resolves").is_empty());
        let registrations = [Registration::derived::<second::Item>("xy::items")];
        assert!(resolve(&registrations).expect("resolves").is_empty());
    }

    #[test]
    fn a_module_path_covers_that_module_and_the_ones_below_it() {
        assert!(covers("it", "it"));
        assert!(covers("it", "it::m15_runs"));
        assert!(covers("it::m15_runs", "it::m15_runs"));
        assert!(covers("it::m15_runs", "it::m15_runs::boxes"));
        assert!(!covers("it::m15_runs", "it::m15_runs_boot"));
        assert!(!covers("it::m15_runs", "it"));
        assert!(!covers("it::m15_runs", "it::m16_runs"));
    }
}
