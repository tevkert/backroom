//! Page-owned actions. A page with `Page::standalone_action(..)` gets an internal
//! resource, `page.{page_id}`, that owns them: no fields beyond a dummy key, a store that refuses
//! every operation, and an `access` that admits `Op::Action(name)` only for an actor the page
//! admits. It lives beside the panel's resources (never in their listings), so dispatch,
//! approvals, runs, workers and audit find it by slug, while the CRUD lookup answers `404`.

use std::sync::{Arc, OnceLock};

use futures::future::BoxFuture;
use serde_json::Value;

use crate::PanelRuntime;
use crate::action::ErasedAction;
use crate::context::{ActorKind, AdminContext, BackroomError, BackroomResult};
use crate::resource::{ErasedResource, ListPage, ListQuery, ResourceStore, StoreCapabilities};
use crate::schema::{FieldDef, FieldType};
use crate::security::{Access, FilterExpr, Op};

/// The reserved slug prefix (compared ignoring case).
pub(crate) const PREFIX: &str = "page.";

/// Whether `slug` starts with the reserved prefix, ignoring case.
pub(crate) fn reserved(slug: &str) -> bool {
    slug.get(..PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(PREFIX))
}

/// The slug of page `page`'s action owner.
pub(crate) fn slug_of(page: &str) -> String {
    format!("{PREFIX}{page}")
}

/// The store of a page's action owner: it holds no rows.
struct NoRows;

impl ResourceStore for NoRows {
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            read_only: true,
            ..StoreCapabilities::default()
        }
    }

    fn list<'a>(
        &'a self,
        _: &'a AdminContext,
        _: ListQuery,
        _: Option<FilterExpr>,
    ) -> BoxFuture<'a, Result<ListPage<Value>, BackroomError>> {
        Box::pin(async { Err(BackroomError::NotFound) })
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

/// Who a page admits: its `.roles(..)` and `.human_only()`.
#[derive(Clone, Debug)]
pub(crate) struct Admission {
    pub(crate) roles: Option<Vec<String>>,
    pub(crate) human_only: bool,
}

impl Admission {
    /// Whether the page admits `ctx`'s actor.
    pub(crate) fn admits(&self, ctx: &AdminContext) -> bool {
        let roles = self
            .roles
            .as_ref()
            .is_none_or(|roles| roles.iter().any(|role| ctx.actor.roles.contains(role)));
        let kind = !self.human_only || ctx.actor.kind == ActorKind::Human;
        roles && kind
    }
}

/// The internal resource owning one page's actions.
pub(crate) struct PageActions {
    slug: String,
    page: String,
    title: String,
    admission: Admission,
    fields: Vec<FieldDef>,
    actions: Vec<Arc<dyn ErasedAction>>,
    store: NoRows,
    tenancy: OnceLock<Arc<crate::tenancy::Settled>>,
}

impl PageActions {
    pub(crate) fn new(page: &str, title: &str, admission: Admission, actions: Vec<Arc<dyn ErasedAction>>) -> Self {
        Self {
            slug: slug_of(page),
            page: page.to_owned(),
            title: title.to_owned(),
            admission,
            fields: vec![FieldDef::new("id", FieldType::String)],
            actions,
            store: NoRows,
            tenancy: OnceLock::new(),
        }
    }
}

impl ErasedResource for PageActions {
    fn slug(&self) -> &str {
        &self.slug
    }

    fn label(&self) -> &str {
        &self.title
    }

    fn plural_label(&self) -> &str {
        &self.title
    }

    fn id_field(&self) -> &str {
        "id"
    }

    fn icon(&self) -> Option<&str> {
        None
    }

    fn title_field(&self) -> Option<&str> {
        None
    }

    fn nav_order(&self) -> i32 {
        0
    }

    fn display_in_navigation(&self) -> bool {
        false
    }

    fn globally_searchable(&self) -> bool {
        false
    }

    fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        let open = match &op {
            Op::Action(name) => {
                self.admission.admits(ctx)
                    && self
                        .actions
                        .iter()
                        .any(|action| action.name() == name && action.allows(ctx) && action.agents_admit(ctx))
            }
            _ => false,
        };
        Box::pin(async move { Ok(if open { Access::Allow } else { Access::Deny }) })
    }

    fn store(&self) -> &dyn ResourceStore {
        &self.store
    }

    fn actions(&self) -> &[Arc<dyn ErasedAction>] {
        &self.actions
    }

    fn export_columns(&self) -> Option<&[String]> {
        None
    }

    fn declared_tenancy(&self) -> crate::tenancy::Declared {
        crate::tenancy::Declared::PageActions
    }

    fn tenancy_cell(&self) -> Option<&OnceLock<Arc<crate::tenancy::Settled>>> {
        Some(&self.tenancy)
    }

    fn page_owner(&self) -> Option<&str> {
        Some(&self.page)
    }
}

impl dyn ErasedAction {
    /// Whether the action's `human_only()` admits `ctx`'s actor (people always).
    pub(crate) fn agents_admit(&self, ctx: &AdminContext) -> bool {
        ctx.actor.is_human() || !self.human_only()
    }
}

/// The preflight for a `page.{id}` owner, before any body, argument or `limit` is decoded:
/// the page and action exist, the page admits the actor, and the action's roles and `human_only()`
/// admit it (and, for a delegated token, its owner); otherwise the unknown-action `404`. Then a bound actor without a tenant claim is
/// `403 refusal.no_tenant`. Any other slug passes untouched.
///
/// # Errors
///
/// As above.
pub(crate) async fn preflight(rt: &PanelRuntime, ctx: &AdminContext, slug: &str, name: &str) -> BackroomResult<()> {
    if !reserved(slug) {
        return Ok(());
    }
    let owner = rt
        .resource(slug)
        .filter(|res| res.page_owner().is_some())
        .ok_or(BackroomError::NotFound)?;
    let page = rt
        .pages()
        .iter()
        .find(|page| Some(page.id.as_str()) == owner.page_owner())
        .ok_or(BackroomError::NotFound)?;
    let action = owner.action(name).ok_or(BackroomError::NotFound)?;
    if !page.admission().admits(ctx) || !action.allows(ctx) || !action.agents_admit(ctx) {
        return Err(BackroomError::NotFound);
    }
    // A delegated token sees only what its owner may see; an owner that no longer
    // resolves sees nothing.
    match ctx.owner_context().await {
        Ok(None) => {}
        Ok(Some(owner)) if page.admission().admits(&owner) && action.allows(&owner) => {}
        _ => return Err(BackroomError::NotFound),
    }
    if matches!(
        crate::tenancy::scope_of(owner.as_ref(), ctx),
        crate::tenancy::TenantScope::NoTenant
    ) {
        return Err(BackroomError::Forbidden(crate::i18n::msg!("refusal.no_tenant")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-written resource that only knows `config_error`, as one written before boot
    /// collected problems would.
    struct Legacy(PageActions, Option<&'static str>);

    impl ErasedResource for Legacy {
        fn slug(&self) -> &str {
            self.0.slug()
        }
        fn label(&self) -> &str {
            self.0.label()
        }
        fn plural_label(&self) -> &str {
            self.0.plural_label()
        }
        fn id_field(&self) -> &str {
            self.0.id_field()
        }
        fn icon(&self) -> Option<&str> {
            None
        }
        fn title_field(&self) -> Option<&str> {
            None
        }
        fn fields(&self) -> &[FieldDef] {
            self.0.fields()
        }
        fn access<'a>(&'a self, ctx: &'a AdminContext, op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
            self.0.access(ctx, op)
        }
        fn store(&self) -> &dyn ResourceStore {
            self.0.store()
        }
        fn actions(&self) -> &[Arc<dyn ErasedAction>] {
            self.0.actions()
        }
        fn config_error(&self) -> Option<&str> {
            self.1
        }
        fn nav_order(&self) -> i32 {
            self.0.nav_order()
        }
        fn export_columns(&self) -> Option<&[String]> {
            self.0.export_columns()
        }
    }

    fn legacy(error: Option<&'static str>) -> Legacy {
        let admission = Admission {
            roles: None,
            human_only: true,
        };
        Legacy(PageActions::new("reports", "Reports", admission, Vec::new()), error)
    }

    #[test]
    fn default_check_reports_config_error() {
        let mut problems = crate::boot::Problems::new();
        legacy(Some("the rows need a key")).check(&mut problems);
        let found: Vec<_> = problems.iter().map(|p| (p.code, p.message.as_str())).collect();
        assert_eq!(found, [("resource_config", "the rows need a key")]);

        let mut problems = crate::boot::Problems::new();
        legacy(None).check(&mut problems);
        assert!(problems.is_empty());
    }
}
