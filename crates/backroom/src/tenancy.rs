//! Mandatory panel tenancy.
//!
//! A panel with `BackroomPanel::tenancy(Tenancy::claim("team_id").exempt(["platform"]))` binds
//! every actor without an exempt role to the tenant its claim names. Every resource declares how
//! it relates to the tenant, the kernel intersects each decision with the tenant scope after the
//! policy and the hook, and the kernel's own records carry the tenant they were created in.

use std::sync::Arc;

use crate::claims::ClaimValue;
use crate::context::{Actor, AdminContext};
use crate::security::{FilterExpr, FilterValue};

/// The tenant each agent or service id is bound to.
pub(crate) const ACTOR_TENANTS: &str = "backroom_actor_tenants";

/// The panel's tenancy: the claim that names an actor's tenant and the roles exempt from it.
#[derive(Clone, Debug)]
pub struct Tenancy {
    claim: String,
    exempt: Vec<String>,
}

impl Tenancy {
    /// Tenancy by the claim `name` (`team_id`). Nobody is exempt until [`exempt`](Self::exempt).
    pub fn claim(name: impl Into<String>) -> Self {
        Self {
            claim: name.into(),
            exempt: Vec::new(),
        }
    }

    /// Roles that see across tenants (typically the platform's staff). The panel's admin roles are
    /// not exempt unless listed.
    #[must_use]
    pub fn exempt<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.exempt.extend(roles.into_iter().map(Into::into));
        self
    }

    /// The claim's name.
    pub fn claim_name(&self) -> &str {
        &self.claim
    }

    /// The exempt roles.
    pub fn exempt_roles(&self) -> &[String] {
        &self.exempt
    }

    /// Whether `actor` holds an exempt role.
    pub fn is_exempt(&self, actor: &Actor) -> bool {
        actor.has_any_role(&self.exempt)
    }
}

/// The kind of every tenant key in a panel: the tenant columns' kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TenantKind {
    /// A signed 64-bit integer.
    Int,
    /// A UUID in canonical lowercase hyphenated form.
    Uuid,
}

/// One tenant's key, exactly as the claim gave it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TenantKey {
    /// An integer tenant.
    Int(i64),
    /// A UUID tenant.
    Uuid(uuid::Uuid),
}

impl TenantKey {
    /// The key a claim names for a panel of `kind`, without coercion: `"7"` is no integer tenant,
    /// and an upper-case UUID is no UUID tenant.
    pub fn from_claim(kind: TenantKind, value: &ClaimValue) -> Option<Self> {
        match (kind, value) {
            (TenantKind::Int, ClaimValue::Int(int)) => Some(Self::Int(*int)),
            (TenantKind::Uuid, ClaimValue::Str(text)) => {
                let uuid = text.parse::<uuid::Uuid>().ok()?;
                (uuid.hyphenated().to_string() == *text).then_some(Self::Uuid(uuid))
            }
            _ => None,
        }
    }

    /// The canonical text kernel records store (`i:7`, `u:<uuid>`), at most 40 characters.
    pub fn canonical(&self) -> String {
        match self {
            Self::Int(int) => format!("i:{int}"),
            Self::Uuid(uuid) => format!("u:{}", uuid.hyphenated()),
        }
    }

    /// The key as people read it (`7`, the UUID).
    pub fn display(&self) -> String {
        match self {
            Self::Int(int) => int.to_string(),
            Self::Uuid(uuid) => uuid.hyphenated().to_string(),
        }
    }

    /// The key as a filter value, bound natively.
    pub fn filter_value(&self) -> FilterValue {
        match self {
            Self::Int(int) => FilterValue::Int(*int),
            Self::Uuid(uuid) => FilterValue::Uuid(*uuid),
        }
    }

    /// `column = key`.
    pub fn scope(&self, column: &str) -> FilterExpr {
        FilterExpr::Eq {
            col: column.to_owned(),
            val: self.filter_value(),
        }
    }
}

/// How an actor stands under the panel's tenancy.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActorTenant {
    /// Tenancy is off.
    Off,
    /// A context the kernel built for its own work: sees every record.
    Kernel,
    /// Holds an exempt role; the claim's key, if any, is only used to stamp creates.
    Exempt(Option<TenantKey>),
    /// Bound to the tenant its claim names, or to none.
    Bound(Option<TenantKey>),
}

impl ActorTenant {
    /// [`sees`](Self::sees) as SQL on a kernel table's `tenant` column (`None`: no
    /// condition; a bound actor without a tenant sees no row).
    pub(crate) fn sees_condition(&self) -> Option<laravel::db::Condition> {
        self.sees_on("tenant")
    }

    /// [`sees_condition`](Self::sees_condition) on the column `column`.
    pub(crate) fn sees_on(&self, column: &'static str) -> Option<laravel::db::Condition> {
        use laravel::db::col;
        match self {
            Self::Bound(Some(key)) => Some(col(column).eq(key.canonical())),
            Self::Bound(None) => Some(col(column).is_null() & col(column).is_not_null()),
            _ => None,
        }
    }

    /// Whether the actor sees every kernel record (tenancy off, kernel, exempt).
    pub fn sees_all(&self) -> bool {
        !matches!(self, Self::Bound(_))
    }

    /// The tenant a bound actor's kernel records are stamped with: `None` for platform records.
    pub fn record_tenant(&self) -> Option<String> {
        match self {
            Self::Bound(Some(key)) => Some(key.canonical()),
            _ => None,
        }
    }

    /// The manifest's `tenancy`: `null` without tenancy, else whether the actor is
    /// bound and the tenant as people read it (`null` when the claim names none).
    pub(crate) fn manifest(&self) -> Option<crate::wire::manifest::Tenancy> {
        let (bound, key) = match self {
            Self::Off | Self::Kernel => return None,
            Self::Exempt(key) => (false, key),
            Self::Bound(key) => (true, key),
        };
        Some(crate::wire::manifest::Tenancy {
            bound,
            tenant: key.as_ref().map(TenantKey::display),
        })
    }

    /// The tenant part of a screen's identity: `None` without tenancy (identities stay
    /// as they were), else the tenant, `*` for exempt (with the tenant its creates stamp, when its
    /// claim names one) and `-` for bound without one.
    pub(crate) fn identity_tag(&self) -> Option<String> {
        match self {
            Self::Off | Self::Kernel => None,
            // An exempt actor's claim picks the tenant its creates stamp.
            Self::Exempt(None) => Some("*".to_owned()),
            Self::Exempt(Some(key)) => Some(format!("*{}", key.canonical())),
            Self::Bound(None) => Some("-".to_owned()),
            Self::Bound(Some(key)) => Some(key.canonical()),
        }
    }

    /// Whether the actor sees a kernel record stamped `row`.
    pub fn sees(&self, row: Option<&str>) -> bool {
        match self {
            Self::Bound(Some(key)) => row == Some(key.canonical().as_str()),
            Self::Bound(None) => false,
            _ => true,
        }
    }

    /// Whether a reloaded requester still stands where the record was made: a platform
    /// record needs an exempt requester (or tenancy off), a tenant's record a requester bound to it.
    pub fn same_requester(&self, row: Option<&str>) -> bool {
        match (self, row) {
            (Self::Off, _) => true,
            (Self::Kernel | Self::Exempt(_), None) => true,
            (Self::Bound(Some(key)), Some(row)) => key.canonical() == row,
            _ => false,
        }
    }
}

/// The panel tenancy and its tenant kind, as boot settled them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Settled {
    /// The declaration.
    pub tenancy: Tenancy,
    /// The tenant columns' kind.
    pub kind: TenantKind,
}

impl Settled {
    /// Where `ctx`'s actor stands.
    pub fn of(&self, ctx: &AdminContext) -> ActorTenant {
        if ctx.is_kernel() {
            return ActorTenant::Kernel;
        }
        self.of_actor(&ctx.actor)
    }

    /// Where `actor` stands, outside any context (a kernel context is [`of`](Self::of)'s).
    pub fn of_actor(&self, actor: &Actor) -> ActorTenant {
        let key = actor
            .claim(self.tenancy.claim_name())
            .and_then(|value| TenantKey::from_claim(self.kind, value));
        if self.tenancy.is_exempt(actor) {
            ActorTenant::Exempt(key)
        } else {
            ActorTenant::Bound(key)
        }
    }
}

/// The settled tenancy of each running panel, by the address of its application's configuration
/// (one per application, shared by all its containers) and the panel id, for contexts
/// built without the runtime.
type AppPanel = (usize, String);
static BY_APP: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<AppPanel, SharedTenancy>>> =
    std::sync::LazyLock::new(Default::default);

fn app_key(config: &laravel::config::Config) -> usize {
    std::ptr::from_ref(config) as usize
}

/// A panel's entry in the registry, removed when dropped. The runtime holding it keeps the
/// application's configuration alive, so no other application can take its address meanwhile.
#[derive(Debug)]
pub(crate) struct Registered(AppPanel);

impl Drop for Registered {
    fn drop(&mut self) {
        if let Ok(mut map) = BY_APP.lock() {
            map.remove(&self.0);
        }
    }
}

/// Records `settled` as the tenancy of panel `panel` of the application `config` belongs to,
/// until the returned guard drops.
pub(crate) fn register(config: &laravel::config::Config, panel: &str, settled: SharedTenancy) -> Registered {
    let key = (app_key(config), panel.to_owned());
    if let Ok(mut map) = BY_APP.lock() {
        map.insert(key.clone(), settled);
    }
    Registered(key)
}

/// The tenancy [`register`]ed for panel `panel` of the application `config` belongs to (`None`:
/// off, or that panel hasn't started yet).
pub(crate) fn of_app(config: &laravel::config::Config, panel: &str) -> SharedTenancy {
    BY_APP
        .lock()
        .ok()
        .and_then(|map| map.get(&(app_key(config), panel.to_owned())).cloned().flatten())
}

/// The settled tenancy, shared.
pub type SharedTenancy = Option<Arc<Settled>>;

/// How a hand-written resource relates to the panel's tenancy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceTenancy {
    /// Not declared: a boot error under tenancy.
    #[default]
    Unset,
    /// Rows belong to the tenant in this column.
    Column(&'static str),
    /// Reference data every tenant reads.
    Global,
}

/// A resource's declaration as boot reads it: the column with its key kind.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Declared {
    /// Not declared.
    Unset,
    /// Tenant-bound by `column`, whose keys are `kind` (`None`: a kind tenancy can't use).
    Column {
        /// The tenant column.
        column: String,
        /// Its key kind.
        kind: Option<TenantKind>,
    },
    /// Global.
    Global,
    /// A page's action owner (`page.{id}`): no rows, so a bound actor's tenant never
    /// scopes it, but a bound actor without one is refused.
    PageActions,
}

impl Declared {
    /// The tenant column, for a tenant-bound resource.
    pub fn column(&self) -> Option<&str> {
        match self {
            Self::Column { column, .. } => Some(column),
            _ => None,
        }
    }
}

/// The key kind of a stored column's type.
pub(crate) fn kind_of(kind: &crate::schema::FieldType) -> Option<TenantKind> {
    match kind {
        crate::schema::FieldType::Integer => Some(TenantKind::Int),
        crate::schema::FieldType::Uuid => Some(TenantKind::Uuid),
        _ => None,
    }
}

/// What the tenancy adds to a decision for `ctx` on a resource.
#[derive(Clone, Debug)]
pub(crate) enum TenantScope {
    /// Tenancy is off, or the actor is exempt or the kernel: nothing.
    Unbound,
    /// The actor is exempt and has no claim to stamp a create with.
    ExemptNoClaim,
    /// `column = tenant`.
    Bound(FilterExpr),
    /// A bound actor without a tenant.
    NoTenant,
    /// A global resource and a bound actor: reads only.
    GlobalBound,
}

/// The tenancy's part in `res`'s decisions for `ctx`.
pub(crate) fn scope_of(res: &dyn crate::resource::ErasedResource, ctx: &AdminContext) -> TenantScope {
    let Some(settled) = res.tenancy_cell().and_then(std::sync::OnceLock::get) else {
        return TenantScope::Unbound;
    };
    let declared = res.declared_tenancy();
    // A hypothetical actor without the claim gets a placeholder that matches no row and
    // prints as the rule; a hypothetical exempt actor counts as holding a claim.
    if ctx.is_symbolic() {
        match (settled.of(ctx), &declared) {
            (ActorTenant::Bound(None), Declared::Column { column, .. }) => {
                return TenantScope::Bound(FilterExpr::Sql(crate::security::SqlCondition::symbolic(
                    vec![column.clone()],
                    format!("tenancy: {column} = claim {}", settled.tenancy.claim_name()),
                )));
            }
            (ActorTenant::Exempt(None), _) => return TenantScope::Unbound,
            _ => {}
        }
    }
    match (settled.of(ctx), &declared) {
        (ActorTenant::Off | ActorTenant::Kernel, _) | (ActorTenant::Exempt(Some(_)), _) => TenantScope::Unbound,
        // A standalone action has no rows; a bound actor needs a tenant all the same.
        (ActorTenant::Bound(Some(_)), Declared::PageActions) => TenantScope::Unbound,
        (ActorTenant::Exempt(None), Declared::Column { .. }) => TenantScope::ExemptNoClaim,
        (ActorTenant::Exempt(None), _) => TenantScope::Unbound,
        (ActorTenant::Bound(_), Declared::Global) => TenantScope::GlobalBound,
        (ActorTenant::Bound(Some(key)), Declared::Column { column, .. }) => TenantScope::Bound(key.scope(column)),
        (ActorTenant::Bound(_), _) => TenantScope::NoTenant,
    }
}

/// Settles the panel's tenancy at boot and freezes it into every resource.
/// `connection:table` with an implicit connection (`:table`) named as the default one, so a model
/// on the default connection and one naming it read the same table.
pub(crate) fn same_table(identity: &str, default_connection: &str) -> String {
    match identity.split_once(':') {
        Some(("", table)) => format!("{default_connection}:{table}"),
        _ => identity.to_owned(),
    }
}

pub(crate) fn settle(
    tenancy: Option<&Tenancy>,
    resources: &[Arc<dyn crate::resource::ErasedResource>],
    default_connection: &str,
) -> Result<SharedTenancy, Vec<String>> {
    let Some(tenancy) = tenancy else {
        let problems: Vec<String> = resources
            .iter()
            .filter(|res| res.declared_tenancy() != Declared::Unset)
            .map(|res| {
                format!(
                    "resource `{}`: it declares its tenancy, but the panel has no `.tenancy(..)`",
                    res.slug()
                )
            })
            .collect();
        return if problems.is_empty() { Ok(None) } else { Err(problems) };
    };
    let mut kind: Option<(TenantKind, String)> = None;
    let mut tables: std::collections::BTreeMap<String, (String, Declared)> = std::collections::BTreeMap::new();
    let mut problems = Vec::new();
    for res in resources {
        let declared = res.declared_tenancy();
        let slug = res.slug();
        // A resource that fails stays out of `tables`, so no same-table comparison repeats it.
        let mut one = || -> Result<(), String> {
            match &declared {
                Declared::Unset => {
                    return Err(format!(
                        "resource `{slug}`: under panel tenancy every resource declares `o.tenant(..)` or `o.global()`"
                    ));
                }
                Declared::Column {
                    column,
                    kind: column_kind,
                } => {
                    let Some(column_kind) = *column_kind else {
                        return Err(format!(
                            "resource `{slug}`: the tenant column `{column}` must be a read-only, non-null integer or UUID field other than the key, with no default, server value, `visible_when`, `clear_when_hidden`, agent write or write roles"
                        ));
                    };
                    match &kind {
                        Some((first, first_slug)) if *first != column_kind => {
                            return Err(format!(
                                "resource `{slug}`: its tenant column `{column}` has another key kind than `{first_slug}`'s"
                            ));
                        }
                        Some(_) => {}
                        None => kind = Some((column_kind, slug.to_owned())),
                    }
                    if !res.store().supports_filter_expr() {
                        return Err(format!("resource `{slug}`: a tenant-bound store must filter"));
                    }
                    if res.atomic_store().is_none() || res.store().db_connection().is_none() {
                        return Err(format!(
                            "resource `{slug}`: a tenant-bound store must be atomic and report its transaction connection"
                        ));
                    }
                }
                Declared::Global | Declared::PageActions => {}
            }
            Ok(())
        };
        if let Err(problem) = one() {
            problems.push(problem);
            continue;
        }
        if let Some(table) = res.store().table_identity() {
            let table = same_table(&table, default_connection);
            if let Some((other, other_declared)) = tables.get(&table)
                && *other_declared != declared
            {
                problems.push(format!(
                    "resources `{other}` and `{slug}` read the same table with different tenancy"
                ));
                continue;
            }
            tables.insert(table, (slug.to_owned(), declared));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let Some((kind, _)) = kind else {
        return Err(vec![
            "`.tenancy(..)` needs at least one tenant-bound resource (`o.tenant(..)`)".to_owned(),
        ]);
    };
    let problems = relations_stay_in_tenants(resources, &tables, default_connection);
    if !problems.is_empty() {
        return Err(problems);
    }
    let settled = Arc::new(Settled {
        tenancy: tenancy.clone(),
        kind,
    });
    for res in resources {
        if let Some(cell) = res.tenancy_cell() {
            let _ = cell.set(Arc::clone(&settled));
        }
    }
    Ok(Some(settled))
}

/// A global resource reaches no tenant-bound one through any relation (a
/// belongs-to or many field, `via` / `count` / `sum`, a related list, a relation predicate), no
/// writable many field writes a pivot table that also backs a resource, and a tenant-bound
/// resource's `.public()` files say `.public_across_tenants()`.
fn relations_stay_in_tenants(
    resources: &[Arc<dyn crate::resource::ErasedResource>],
    tables: &std::collections::BTreeMap<String, (String, Declared)>,
    default_connection: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    let bound = |slug: &str| {
        resources
            .iter()
            .find(|res| res.slug() == slug)
            .is_some_and(|res| res.declared_tenancy().column().is_some())
    };
    let reaches = |slug: &str, what: &str, target: &str| {
        format!(
            "resource `{slug}`: a global resource can't reach the tenant-bound `{target}` ({what}); it would list a tenant's rows on a shared record"
        )
    };
    // The fields reported here: their relation declarations would say the same again.
    let mut reported: Vec<(&str, &str)> = Vec::new();
    for res in resources {
        let slug = res.slug();
        let global = res.declared_tenancy() == Declared::Global;
        for field in res.fields() {
            if global
                && let Some(relation) = field.relation()
                && bound(&relation.target_resource)
            {
                problems.push(reaches(
                    slug,
                    &format!("field `{}`", field.name),
                    &relation.target_resource,
                ));
                reported.push((slug, &field.name));
            }
            if global
                && let crate::schema::FieldType::Many(many) = &field.kind
                && bound(&many.target_resource)
            {
                problems.push(reaches(slug, &format!("field `{}`", field.name), &many.target_resource));
                reported.push((slug, &field.name));
            }
            if !global
                && let crate::schema::FieldType::File(file) = &field.kind
                && file.public
                && !file.public_across_tenants
            {
                problems.push(format!(
                    "resource `{slug}`: field `{}` is `.public()` on a tenant-bound resource, so any tenant's URL serves without a check; say `.public_across_tenants()` to keep it",
                    field.name
                ));
            }
        }
        if global {
            for list in res.related().iter().filter(|list| bound(&list.resource)) {
                problems.push(reaches(slug, "a related list", &list.resource));
            }
            for through in res.related().iter().filter_map(|list| list.through.as_ref()) {
                if bound(&through.resource) {
                    problems.push(reaches(slug, "a through tab", &through.resource));
                }
            }
        }
    }
    // A registry that doesn't resolve is boot's own error, reported with the runtime.
    let Ok(registry) = crate::relations::paths::resolve(resources) else {
        return problems;
    };
    for decl in registry.iter().chain(registry.predicates()) {
        let slug = decl.id.resource();
        if reported.contains(&(slug, decl.id.field())) {
            continue;
        }
        let global = resources
            .iter()
            .find(|res| res.slug() == slug)
            .is_some_and(|res| res.declared_tenancy() == Declared::Global);
        if global && let Some(hop) = decl.hops.iter().find(|hop| bound(&hop.target)) {
            problems.push(reaches(slug, &format!("relation `{}`", decl.id.field()), &hop.target));
            continue;
        }
        // A pivot table that backs a tenant-bound resource holds tenant rows, even between two
        // global ends: a global relation through it would read every tenant's links.
        if global {
            for hop in &decl.hops {
                if let crate::relations::paths::HopKind::Many(pivot) = &hop.kind
                    && let Some((backing, Declared::Column { .. })) = tables.get(&same_table(
                        &format!("{}:{}", decl.connection.unwrap_or(""), pivot.table),
                        default_connection,
                    ))
                {
                    problems.push(format!(
                        "resource `{slug}`: the relation `{}` goes through the pivot table `{}`, which backs the tenant-bound resource `{backing}`; a global resource would read every tenant's links",
                        decl.id.field(),
                        pivot.table
                    ));
                    break;
                }
            }
        }
        if let crate::relations::paths::Feature::Many { writable: true, .. } = &decl.feature {
            for hop in &decl.hops {
                if let crate::relations::paths::HopKind::Many(pivot) = &hop.kind {
                    let table = same_table(
                        &format!("{}:{}", decl.connection.unwrap_or(""), pivot.table),
                        default_connection,
                    );
                    if let Some((backing, _)) = tables.get(&table) {
                        problems.push(format!(
                            "resource `{slug}`: the writable many field `{}` writes the pivot table `{}`, which also backs the resource `{backing}`; make the field read-only or manage the links through `{backing}`",
                            decl.id.field(),
                            pivot.table
                        ));
                        break;
                    }
                }
            }
        }
    }
    problems
}

/// A JSON key as canonical text (`i:7`, `u:<uuid>`, or `s:<text>` for a text link key), or
/// `None`. Only the first two are tenants.
pub(crate) fn canonical_json(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(number) => number.as_i64().map(|int| format!("i:{int}")),
        serde_json::Value::String(text) => Some(match text.parse::<uuid::Uuid>() {
            Ok(uuid) if uuid.hyphenated().to_string() == *text => format!("u:{text}"),
            _ => format!("s:{text}"),
        }),
        _ => None,
    }
}

/// A route id as canonical text: `i:7` for an integer, else as [`canonical_json`] reads text.
pub(crate) fn canonical_id(id: &str) -> String {
    match id.parse::<i64>() {
        Ok(int) => format!("i:{int}"),
        Err(_) => canonical_json(&serde_json::Value::String(id.to_owned())).unwrap_or_default(),
    }
}

/// A link key as its target's key kind reads it, so `7`, `"7"` and a store's `i:7` are one key,
/// and so is a UUID in either case (tenant claims stay strict: [`TenantKey::from_claim`]).
pub(crate) fn typed_key(kind: crate::relations::sql::KeyKind, value: &serde_json::Value) -> Option<String> {
    use crate::relations::sql::KeyKind;
    let text = match value {
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => text.clone(),
        _ => return None,
    };
    Some(match kind {
        KeyKind::Integer => format!("i:{}", text.parse::<i64>().ok()?),
        KeyKind::Uuid => format!("u:{}", text.parse::<uuid::Uuid>().ok()?.hyphenated()),
        KeyKind::Text => format!("s:{text}"),
    })
}

/// A canonical key text (`i:7`, `u:…`, `s:…`) as [`typed_key`] reads it under `kind`.
fn retyped(kind: crate::relations::sql::KeyKind, canonical: &str) -> Option<String> {
    typed_key(kind, &serde_json::Value::String(route_id(canonical).to_owned()))
}

/// The key a canonical tenant text names, as a route id (`7`, the UUID).
fn route_id(canonical: &str) -> &str {
    canonical.get(2..).unwrap_or_default()
}

/// The tenant a row of `res` holds in `row` (its JSON), when `res` is tenant-bound.
pub(crate) fn tenant_of_row(res: &dyn crate::resource::ErasedResource, row: &serde_json::Value) -> Option<String> {
    let declared = res.declared_tenancy();
    canonical_json(row.get(declared.column()?)?)
}

/// The belongs-to fields of `res` into tenant-bound resources, with their target and its tenant
/// column.
fn linked<'r>(
    rt: &crate::PanelRuntime,
    res: &'r dyn crate::resource::ErasedResource,
) -> Vec<(&'r str, Arc<dyn crate::resource::ErasedResource>, String)> {
    res.fields()
        .iter()
        .filter_map(|field| {
            let target = rt.resource(&field.relation()?.target_resource)?;
            let target_column = target.declared_tenancy().column()?.to_owned();
            Some((field.name.as_str(), Arc::clone(target), target_column))
        })
        .collect()
}

/// The before-commit check of row `id` of `res` after its write and its hooks, in the
/// write's transaction. The row (read physically) must still hold `expected` (the stamped tenant on
/// a create, the row's own before any other write), and each belongs-to key into a tenant-bound
/// resource that this write set or changed must name a row of the same tenant. A row the write
/// deleted passes. A failure is `409 refusal.tenant_moved`, or `422 rule.relation_invalid` on a
/// key the request itself sent (`submitted`).
pub(crate) async fn verify_written(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
    id: &str,
    expected: Option<&str>,
    before: Option<&serde_json::Value>,
    submitted: Option<&crate::resource::Row>,
) -> crate::context::BackroomResult<()> {
    use crate::context::BackroomError;
    let declared = res.declared_tenancy();
    let (Some(column), Some(_)) = (declared.column(), res.tenancy_cell().and_then(std::sync::OnceLock::get)) else {
        return Ok(());
    };
    let Some(store) = res.atomic_store() else {
        return Err(BackroomError::Unsupported("a tenant-bound store without transactions"));
    };
    let links = linked(rt, res);
    let mut columns = vec![column.to_owned()];
    columns.extend(links.iter().map(|(name, ..)| (*name).to_owned()));
    let Some(keys) = store.physical_keys(ctx, id, &columns).await? else {
        return Ok(());
    };
    let moved = || {
        tracing::error!(
            resource = res.slug(),
            record = id,
            "backroom: a write moved a record to another tenant"
        );
        BackroomError::Conflict(crate::i18n::msg!("refusal.tenant_moved"))
    };
    // A tenant-bound row always has a tenant, and a write knows which one it keeps.
    let row_tenant = keys.first().cloned().flatten();
    if expected.is_none() || row_tenant.as_deref() != expected {
        return Err(moved());
    }
    for ((name, target, target_column), key) in links.iter().zip(keys.iter().skip(1)) {
        let Some(key) = key else { continue };
        let unchanged = before
            .and_then(|before| before.get(*name))
            .and_then(canonical_json)
            .is_some_and(|was| was == *key);
        if unchanged {
            continue;
        }
        let Some(target_store) = target.atomic_store() else {
            return Err(moved());
        };
        let target_tenant = target_store
            .physical_keys(ctx, route_id(key), std::slice::from_ref(target_column))
            .await?
            .and_then(|keys| keys.into_iter().next().flatten());
        if target_tenant.is_none() || target_tenant != row_tenant {
            // The requester's own key answers `422`; one a hook wrote is the kernel's `409`.
            let kind = crate::relations::sql::KeyKind::of(target.as_ref());
            let requested = submitted
                .and_then(|submitted| submitted.get(*name))
                .and_then(|sent| typed_key(kind, sent))
                .is_some_and(|sent| Some(sent) == retyped(kind, key));
            if requested {
                return Err(BackroomError::invalid_field(
                    *name,
                    crate::i18n::msg!("rule.relation_invalid"),
                ));
            }
            return Err(moved());
        }
    }
    Ok(())
}

/// Refuses (`422` on `rel`) a link `keys` would add from `parent` to another tenant's
/// row, before a request waits for approval (the approved write checks again after its hooks).
pub(crate) async fn check_targets(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
    parent: &serde_json::Value,
    rel: &str,
    keys: &[serde_json::Value],
) -> crate::context::BackroomResult<()> {
    use crate::context::BackroomError;
    if keys.is_empty() || !links_checked(rt, res) {
        return Ok(());
    }
    let Some(tenant) = tenant_of_row(res, parent) else {
        return Ok(());
    };
    let target = match res.field(rel).map(|field| &field.kind) {
        Some(crate::schema::FieldType::Many(many)) => rt.resource(&many.target_resource).cloned(),
        _ => None,
    };
    let Some(target) = target else {
        return Ok(());
    };
    let Some(column) = target.declared_tenancy().column().map(str::to_owned) else {
        return Ok(());
    };
    let Some(store) = target.atomic_store() else {
        return Err(BackroomError::Unsupported("a tenant-bound store without transactions"));
    };
    let ids: Vec<String> = keys.iter().filter_map(crate::security::enforce::key_text).collect();
    let kind = crate::relations::sql::KeyKind::of(target.as_ref());
    let held: std::collections::BTreeMap<String, Option<String>> = store
        .physical_tenants(ctx, &ids, &column)
        .await?
        .into_iter()
        .filter_map(|(key, held)| Some((retyped(kind, &key)?, held)))
        .collect();
    // Every key must be a row of the parent's tenant, positively: one not found isn't linked.
    let foreign = keys.iter().any(|key| {
        typed_key(kind, key)
            .and_then(|key| held.get(&key).cloned().flatten())
            .as_deref()
            != Some(tenant.as_str())
    });
    if foreign {
        return Err(BackroomError::invalid_field(
            rel,
            crate::i18n::msg!("rule.relation_invalid"),
        ));
    }
    Ok(())
}

/// Whether writes to `res`'s links are checked: tenancy is on and `res` is tenant-bound.
pub(crate) fn links_checked(rt: &crate::PanelRuntime, res: &dyn crate::resource::ErasedResource) -> bool {
    rt.settled_tenancy().is_some() && res.declared_tenancy().column().is_some()
}

/// The before-commit check of a pivot write on the many field `rel` of the parent row
/// `parent` (row `id` of `res`), after the write and its hooks: the parent keeps its tenant and its
/// links ([`verify_written`]), and every target it linked (`added`) is, physically, a row of the
/// parent's tenant: `422 rule.relation_invalid` on `rel` for a key the request sent
/// (`requested`), `409 refusal.tenant_moved` for one a hook added.
#[allow(clippy::too_many_arguments)] // The write's context, the link and both key sets.
pub(crate) async fn verify_links(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
    parent: &serde_json::Value,
    id: &str,
    rel: &str,
    added: &[serde_json::Value],
    requested: &[serde_json::Value],
) -> crate::context::BackroomResult<()> {
    let tenant = tenant_of_row(res, parent);
    verify_written(rt, ctx, res, id, tenant.as_deref(), Some(parent), None).await?;
    let Some(tenant) = tenant else {
        return Ok(());
    };
    verify_added(rt, ctx, res, &tenant, id, rel, added, requested).await
}

/// [`verify_links`]' far-end check: each of `added` (linked on `rel` from row `id`, of tenant
/// `tenant`) is physically a row of that tenant.
#[allow(clippy::too_many_arguments)] // As `verify_links`.
async fn verify_added(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn crate::resource::ErasedResource,
    tenant: &str,
    id: &str,
    rel: &str,
    added: &[serde_json::Value],
    requested: &[serde_json::Value],
) -> crate::context::BackroomResult<()> {
    use crate::context::BackroomError;
    if added.is_empty() {
        return Ok(());
    }
    let target = match res.field(rel).map(|field| &field.kind) {
        Some(crate::schema::FieldType::Many(many)) => rt.resource(&many.target_resource).cloned(),
        _ => None,
    };
    let Some(target) = target else {
        return Ok(());
    };
    let Some(column) = target.declared_tenancy().column().map(str::to_owned) else {
        return Ok(());
    };
    let Some(store) = target.atomic_store() else {
        return Err(BackroomError::Unsupported("a tenant-bound store without transactions"));
    };
    let kind = crate::relations::sql::KeyKind::of(target.as_ref());
    for key in added {
        let Some(key) = canonical_json(key) else { continue };
        let held = store
            .physical_keys(ctx, route_id(&key), std::slice::from_ref(&column))
            .await?
            .and_then(|keys| keys.into_iter().next().flatten());
        if held.as_deref() != Some(tenant) {
            // The request's own key is its field's error; one a hook added is the write's.
            if requested
                .iter()
                .any(|sent| typed_key(kind, sent).is_some_and(|sent| Some(sent) == retyped(kind, &key)))
            {
                return Err(BackroomError::invalid_field(
                    rel,
                    crate::i18n::msg!("rule.relation_invalid"),
                ));
            }
            tracing::error!(
                resource = res.slug(),
                record = id,
                relation = rel,
                "backroom: a hook linked a record to another tenant's"
            );
            return Err(BackroomError::Conflict(crate::i18n::msg!("refusal.tenant_moved")));
        }
    }
    Ok(())
}

/// A tenant-bound row's pivot links into tenant-bound resources, read physically
/// before a write, so the check after its last hook (a record hook, an action body) sees every
/// far end anything added, on any relation.
pub(crate) struct LinkBaseline {
    links: Vec<(String, std::collections::BTreeSet<String>)>,
}

impl LinkBaseline {
    /// The many fields of `res` whose far end is tenant-bound (none unless `res` is checked).
    fn relations<'r>(
        rt: &'r crate::PanelRuntime,
        res: &dyn crate::resource::ErasedResource,
    ) -> Vec<(
        String,
        &'r crate::relations::paths::Decl,
        &'r Arc<dyn crate::resource::ErasedResource>,
    )> {
        if !links_checked(rt, res) {
            return Vec::new();
        }
        res.fields()
            .iter()
            .filter_map(|field| {
                let crate::schema::FieldType::Many(many) = &field.kind else {
                    return None;
                };
                let target = rt.resource(&many.target_resource)?;
                target.declared_tenancy().column()?;
                let decl = crate::relations::eligible::decl(rt, res, &field.name)?;
                matches!(
                    decl.hops.first().map(|hop| &hop.kind),
                    Some(crate::relations::paths::HopKind::Many(_))
                )
                .then(|| (field.name.clone(), decl, target))
            })
            .collect()
    }

    /// The links of row `id` (`None`: a row not written yet, which has none).
    pub(crate) async fn take(
        rt: &crate::PanelRuntime,
        res: &dyn crate::resource::ErasedResource,
        id: Option<&str>,
    ) -> crate::context::BackroomResult<Self> {
        let mut links = Vec::new();
        for (rel, decl, target) in Self::relations(rt, res) {
            let keys = match id {
                Some(id) => crate::relations::sql::pivot_keys_raw(decl, res, target.as_ref(), id).await?,
                None => Vec::new(),
            };
            links.push((rel, keys.iter().filter_map(canonical_json).collect()));
        }
        Ok(Self { links })
    }

    /// Every link row `id` (of tenant `tenant`) gained since [`take`](Self::take) is a row of that
    /// tenant, or the write is `409`: the request's own keys were checked when they were linked,
    /// so a foreign one here is a hook's.
    pub(crate) async fn verify(
        &self,
        rt: &crate::PanelRuntime,
        ctx: &AdminContext,
        res: &dyn crate::resource::ErasedResource,
        tenant: Option<&str>,
        id: &str,
    ) -> crate::context::BackroomResult<()> {
        if self.links.is_empty() {
            return Ok(());
        }
        let Some(tenant) = tenant else {
            return Err(crate::context::BackroomError::Conflict(crate::i18n::msg!(
                "refusal.tenant_moved"
            )));
        };
        for (rel, decl, target) in Self::relations(rt, res) {
            let before = self.links.iter().find(|(name, _)| *name == rel).map(|(_, keys)| keys);
            let added: Vec<serde_json::Value> = crate::relations::sql::pivot_keys_raw(decl, res, target.as_ref(), id)
                .await?
                .into_iter()
                .filter(|key| {
                    canonical_json(key).is_some_and(|text| !before.is_some_and(|before| before.contains(&text)))
                })
                .collect();
            verify_added(rt, ctx, res, tenant, id, &rel, &added, &[]).await?;
        }
        Ok(())
    }
}

/// The JSON value a canonical key text stands for (`i:7` → `7`, else the text), so that
/// [`canonical_json`] gives the same text back.
fn json_of(canonical: &str) -> serde_json::Value {
    match canonical.strip_prefix("i:").and_then(|int| int.parse::<i64>().ok()) {
        Some(int) => serde_json::Value::from(int),
        None => serde_json::Value::String(route_id(canonical).to_owned()),
    }
}

/// What an action body may not change, read physically before it runs: each target's
/// tenant and tenant-bound belongs-to keys. [`Snapshot::verify`] checks them after the body, in
/// the same transaction; a target the body deleted passes.
pub(crate) struct Snapshot {
    rows: Vec<(String, serde_json::Value, LinkBaseline)>,
}

impl Snapshot {
    /// The targets `ids` of `res`, as they are now (none when `res` isn't tenant-bound).
    pub(crate) async fn take(
        rt: &crate::PanelRuntime,
        ctx: &AdminContext,
        res: &dyn crate::resource::ErasedResource,
        ids: &[String],
    ) -> crate::context::BackroomResult<Self> {
        let declared = res.declared_tenancy();
        let (Some(column), Some(_)) = (declared.column(), res.tenancy_cell().and_then(std::sync::OnceLock::get)) else {
            return Ok(Self { rows: Vec::new() });
        };
        let Some(store) = res.atomic_store() else {
            return Err(crate::context::BackroomError::Unsupported(
                "a tenant-bound store without transactions",
            ));
        };
        let mut columns = vec![column.to_owned()];
        columns.extend(linked(rt, res).into_iter().map(|(name, ..)| name.to_owned()));
        let mut rows = Vec::new();
        for id in ids {
            let Some(keys) = store.physical_keys(ctx, id, &columns).await? else {
                continue;
            };
            let row: serde_json::Map<String, serde_json::Value> = columns
                .iter()
                .zip(keys)
                .map(|(name, key)| (name.clone(), key.as_deref().map_or(serde_json::Value::Null, json_of)))
                .collect();
            let links = LinkBaseline::take(rt, res, Some(id)).await?;
            rows.push((id.clone(), serde_json::Value::Object(row), links));
        }
        Ok(Self { rows })
    }

    /// Every target still present keeps its tenant, and its changed links stay in it.
    pub(crate) async fn verify(
        &self,
        rt: &crate::PanelRuntime,
        ctx: &AdminContext,
        res: &dyn crate::resource::ErasedResource,
    ) -> crate::context::BackroomResult<()> {
        for (id, before, links) in &self.rows {
            let tenant = tenant_of_row(res, before);
            verify_written(rt, ctx, res, id, tenant.as_deref(), Some(before), None).await?;
            links.verify(rt, ctx, res, tenant.as_deref(), id).await?;
        }
        Ok(())
    }
}

/// A bound reader's belongs-to keys that name a row of another tenant (legacy data)
/// project as `null`, beside the label lookup that already runs scoped.
pub(crate) struct LinkGuard {
    tenant: Option<TenantKey>,
    links: Vec<(String, Arc<dyn crate::resource::ErasedResource>, String)>,
}

impl LinkGuard {
    /// The guard for rows of `res` read by `ctx` (inert unless `res` is tenant-bound and the
    /// reader is bound to a tenant).
    pub(crate) fn new(rt: &crate::PanelRuntime, ctx: &AdminContext, res: &dyn crate::resource::ErasedResource) -> Self {
        let tenant = res
            .tenancy_cell()
            .and_then(std::sync::OnceLock::get)
            .filter(|_| res.declared_tenancy().column().is_some())
            .and_then(|settled| match settled.of(ctx) {
                ActorTenant::Bound(key) => key,
                _ => None,
            });
        let links = if tenant.is_some() {
            linked(rt, res)
                .into_iter()
                .map(|(name, target, column)| (name.to_owned(), target, column))
                .collect()
        } else {
            Vec::new()
        };
        Self { tenant, links }
    }

    /// Sets every tenant-bound link key of `row` to `null` (when [`hide`](Self::hide) failed).
    pub(crate) fn hide_all(&self, row: &mut serde_json::Value) {
        if self.tenant.is_none() {
            return;
        }
        for (name, ..) in &self.links {
            if let Some(value) = row.get_mut(name) {
                *value = serde_json::Value::Null;
            }
        }
    }

    /// Sets each key in `rows` that names another tenant's row to `null`: the target's tenant read
    /// physically (one query per field and 100 keys), so the target's base query, scopes and trash
    /// hide nothing from the check.
    pub(crate) async fn hide(
        &self,
        ctx: &AdminContext,
        rows: &mut [serde_json::Value],
    ) -> crate::context::BackroomResult<()> {
        use crate::security::enforce::key_text;
        let Some(tenant) = &self.tenant else {
            return Ok(());
        };
        let mine = tenant.canonical();
        for (name, target, column) in &self.links {
            let ids: std::collections::BTreeSet<String> = rows
                .iter()
                .filter_map(|row| row.get(name))
                .filter_map(key_text)
                .collect();
            if ids.is_empty() {
                continue;
            }
            let Some(store) = target.atomic_store() else {
                return Err(crate::context::BackroomError::Unsupported(
                    "a tenant-bound store without transactions",
                ));
            };
            let ids: Vec<String> = ids.into_iter().collect();
            let held = store.physical_tenants(ctx, &ids, column).await?;
            // A key whose row holds another tenant (or none it can name) is foreign; a key with no
            // row at all names nothing. Keys compare as the target's key kind reads them.
            let kind = crate::relations::sql::KeyKind::of(target.as_ref());
            let foreign: std::collections::BTreeSet<String> = held
                .into_iter()
                .filter(|(_, held)| held.as_deref() != Some(mine.as_str()))
                .filter_map(|(key, _)| retyped(kind, &key))
                .collect();
            if foreign.is_empty() {
                continue;
            }
            for row in rows.iter_mut() {
                if let Some(value) = row.get_mut(name)
                    && typed_key(kind, value).is_some_and(|key| foreign.contains(&key))
                {
                    *value = serde_json::Value::Null;
                }
            }
        }
        Ok(())
    }
}

// --- An agent or service id belongs to one tenant ------------------------------------

impl Settled {
    /// The value a create by `actor` stamps into the tenant column (`None`: no valid
    /// claim). Model resources stamp it as a server value; the kernel sets it on every create.
    pub(crate) fn stamp(&self, actor: &Actor) -> Option<serde_json::Value> {
        let key = actor
            .claim(self.tenancy.claim_name())
            .and_then(|value| TenantKey::from_claim(self.kind, value))?;
        Some(match key {
            TenantKey::Int(int) => serde_json::Value::from(int),
            TenantKey::Uuid(uuid) => serde_json::Value::from(uuid.hyphenated().to_string()),
        })
    }

    /// The tenant an agent or service `actor` acts in: `Ok(None)` when exempt, `Ok(Some)` with
    /// its canonical tenant, `Err` for a non-exempt one without a valid tenancy claim.
    pub(crate) fn bot_tenant(&self, actor: &Actor) -> Result<Option<String>, ()> {
        if self.tenancy.is_exempt(actor) {
            return Ok(None);
        }
        actor
            .claim(self.tenancy.claim_name())
            .and_then(|value| TenantKey::from_claim(self.kind, value))
            .map(|key| Some(key.canonical()))
            .ok_or(())
    }
}

#[derive(laravel::db::FromRow)]
struct Binding {
    tenant: Option<String>,
}

/// The tenant `kind`/`id` is bound to in panel `panel`: `None` when unbound,
/// `Some(None)` for an exempt binding.
pub(crate) async fn binding(
    panel: &str,
    kind: crate::ActorKind,
    id: &str,
) -> crate::context::BackroomResult<Option<Option<String>>> {
    use laravel::db::col;
    Ok(laravel::db::table(ACTOR_TENANTS)
        .select(["tenant"])
        .filter(
            col("panel").eq(panel.to_owned()) & col("actor_kind").eq(kind.as_str()) & col("actor_id").eq(id.to_owned()),
        )
        // On the writer: a lagging replica must not hide a binding another mint just made.
        .use_write_connection()
        .first::<Binding>()
        .await?
        .map(|row| row.tenant))
}

/// Binds `kind`/`id` to `tenant`, inside the caller's transaction: `Ok(true)` when it is (now or
/// already) bound there, `Ok(false)` when another tenant holds the id. Concurrent first binds
/// settle on one.
pub(crate) async fn bind(
    panel: &str,
    kind: crate::ActorKind,
    id: &str,
    tenant: Option<&str>,
) -> crate::context::BackroomResult<bool> {
    let claimed = crate::storage::claim_row(
        ACTOR_TENANTS,
        laravel::db::values! {
            panel: panel.to_owned(),
            actor_kind: kind.as_str(),
            actor_id: id.to_owned(),
            tenant: tenant.map(str::to_owned),
            created_at: crate::clock::timestamp(),
        },
    )
    .await?;
    if claimed {
        return Ok(true);
    }
    // A locking read: under MySQL's repeatable read a plain one could miss the binding the
    // conflicting insert just committed.
    use laravel::db::col;
    let held = laravel::db::table(ACTOR_TENANTS)
        .select(["tenant"])
        .filter(
            col("panel").eq(panel.to_owned()) & col("actor_kind").eq(kind.as_str()) & col("actor_id").eq(id.to_owned()),
        )
        .lock_for_update()
        .first::<Binding>()
        .await?;
    Ok(held.is_some_and(|bound| bound.tenant.as_deref() == tenant))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_keys_compare_as_their_target_reads_them() {
        use crate::relations::sql::KeyKind;
        let uuid = "0b7e7c5e-1f7a-4a8e-9d2c-3f1e2d4c5b6a";
        assert_eq!(
            typed_key(KeyKind::Integer, &serde_json::json!("7")),
            Some("i:7".to_owned())
        );
        assert_eq!(
            typed_key(KeyKind::Integer, &serde_json::json!(7)),
            retyped(KeyKind::Integer, "i:7")
        );
        assert_eq!(retyped(KeyKind::Text, "i:7"), Some("s:7".to_owned()));
        assert_eq!(
            typed_key(KeyKind::Uuid, &serde_json::json!(uuid.to_uppercase())),
            retyped(KeyKind::Uuid, &format!("u:{uuid}"))
        );
        assert_eq!(typed_key(KeyKind::Integer, &serde_json::json!("x")), None);
    }

    #[test]
    fn an_implicit_connection_is_the_default_one() {
        assert_eq!(same_table(":site_tags", "main"), "main:site_tags");
        assert_eq!(same_table("main:site_tags", "main"), "main:site_tags");
        assert_eq!(same_table("analytics:site_tags", "main"), "analytics:site_tags");
    }

    #[test]
    fn keys_take_no_coercion() {
        assert_eq!(
            TenantKey::from_claim(TenantKind::Int, &ClaimValue::Int(7)),
            Some(TenantKey::Int(7))
        );
        assert_eq!(
            TenantKey::from_claim(TenantKind::Int, &ClaimValue::Str("7".into())),
            None
        );
        let uuid = "0b7e7c5e-1f7a-4a8e-9d2c-3f1e2d4c5b6a";
        assert!(TenantKey::from_claim(TenantKind::Uuid, &ClaimValue::Str(uuid.into())).is_some());
        assert_eq!(
            TenantKey::from_claim(TenantKind::Uuid, &ClaimValue::Str(uuid.to_uppercase())),
            None
        );
        assert_eq!(TenantKey::Int(i64::MIN).canonical(), "i:-9223372036854775808");
        assert!(TenantKey::Int(i64::MIN).canonical().len() <= 40);
        assert_eq!(
            TenantKey::from_claim(TenantKind::Uuid, &ClaimValue::Str(uuid.into())).map(|key| key.canonical().len()),
            Some(38)
        );
    }

    #[test]
    fn sees_and_same_requester() {
        let a = TenantKey::Int(1);
        let bound_a = ActorTenant::Bound(Some(a.clone()));
        assert!(bound_a.sees(Some("i:1")) && !bound_a.sees(Some("i:2")) && !bound_a.sees(None));
        assert!(!ActorTenant::Bound(None).sees(None));
        assert!(ActorTenant::Exempt(None).sees(Some("i:2")) && ActorTenant::Kernel.sees(None));
        assert!(bound_a.same_requester(Some("i:1")) && !bound_a.same_requester(None));
        assert!(!bound_a.same_requester(Some("i:2")));
        assert!(ActorTenant::Exempt(Some(a)).same_requester(None));
        assert!(!ActorTenant::Exempt(None).same_requester(Some("i:1")));
        assert!(ActorTenant::Off.same_requester(Some("i:1")));
    }
}
