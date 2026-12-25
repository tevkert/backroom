//! Finding a resource and authorizing an operation on it: the policy under the global ceilings.

use super::*;
use crate::explain::{NoTrace, Trace};
use crate::wire::explain::{CheckKind, Verdict};

/// Looks up a registered resource (`404` for unknown slugs, and for a page's action owner: it has
/// no CRUD routes).
pub fn resource<'a>(rt: &'a PanelRuntime, slug: &str) -> BackroomResult<&'a Arc<dyn ErasedResource>> {
    rt.resource(slug)
        .filter(|res| res.page_owner().is_none())
        .ok_or(BackroomError::NotFound)
}

/// The resource owning `slug`'s actions: a registered resource or a page's action owner
/// (`page.{id}`); `404` for an unknown slug.
pub(crate) fn action_owner<'a>(rt: &'a PanelRuntime, slug: &str) -> BackroomResult<&'a Arc<dyn ErasedResource>> {
    rt.resource(slug).ok_or(BackroomError::NotFound)
}

/// Applies the global ceilings and the resource policy for `op`.
///
/// Returns `None` for unrestricted access or `Some(scope)` for row-scoped access. Fails closed
/// on: read-only actors attempting CRUD writes, `Deny`, empty `And`/`Or` groups, `Scope` on a store
/// that can't evaluate `FilterExpr`, and an opaque scope on a store without opaque conditions.
pub async fn authorize(res: &dyn ErasedResource, ctx: &AdminContext, op: Op) -> BackroomResult<Option<FilterExpr>> {
    authorize_as(res, ctx, op, false).await
}

/// [`authorize`], with `standalone` for an action that runs on no records: the
/// tenancy then asks a bound actor for a tenant but doesn't turn its `Allow` into a scope.
pub(crate) async fn authorize_as(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: Op,
    standalone: bool,
) -> BackroomResult<Option<FilterExpr>> {
    authorize_traced(res, ctx, op, standalone, &mut NoTrace).await
}

/// [`authorize_as`], recording each check where it is enforced into `trace`.
pub(crate) async fn authorize_traced<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: Op,
    standalone: bool,
    trace: &mut T,
) -> BackroomResult<Option<FilterExpr>> {
    authorize_inner(res, ctx, op, standalone, trace, false).await
}

pub(super) async fn draft_create(res: &dyn ErasedResource, ctx: &AdminContext) -> BackroomResult<()> {
    authorize_inner(res, ctx, Op::Create, false, &mut NoTrace, true)
        .await
        .map(|_| ())
}

async fn authorize_inner<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: Op,
    standalone: bool,
    trace: &mut T,
    unscoped: bool,
) -> BackroomResult<Option<FilterExpr>> {
    #[cfg(feature = "testing")]
    crate::testing::write_step(crate::testing::WriteStep::Authorize(op.clone()));
    if ctx.actor.is_read_only() && op.is_write() {
        trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
            "the actor is read-only".to_owned()
        });
        return Err(BackroomError::Forbidden(
            ctx.read_only_refusal(msg!("refusal.read_only")),
        ));
    }
    // Computed here, applied (and recorded) after the policy, the hook and the owner ceiling.
    let tenant = crate::tenancy::scope_of(res, ctx);
    let reads = matches!(op, Op::List | Op::Get | Op::Export | Op::Widget(_));
    let creates = matches!(op, Op::Create);
    let decided = match trace.explain() {
        Some(explain) => res.access_explained(ctx, op.clone(), explain).await?,
        None => res.access(ctx, op.clone()).await?,
    };
    // The owner ceiling: decide again for the owner's live actor and take both.
    let decided = if ctx.has_owner_ceiling() && !matches!(decided, Access::Deny) {
        Box::pin(owner_ceiling(res, ctx, op, decided, trace)).await?
    } else {
        decided
    };
    // A proposed create has no row for a store predicate. Only the kernel's
    // own tenant restriction can be satisfied by stamping the draft.
    if unscoped && matches!(decided, Access::Scope(_)) {
        return Err(BackroomError::NotFound);
    }
    // The tenancy intersects the decision after the policy and the hook.
    let decided = match tenant {
        crate::tenancy::TenantScope::Unbound => decided,
        crate::tenancy::TenantScope::ExemptNoClaim if creates => {
            trace.decides(CheckKind::Tenancy, Verdict::Denied, || {
                "an exempt actor without a tenant claim can't create".to_owned()
            });
            return Err(BackroomError::Forbidden(msg!("refusal.no_tenant")));
        }
        crate::tenancy::TenantScope::ExemptNoClaim => decided,
        crate::tenancy::TenantScope::NoTenant => {
            trace.decides(CheckKind::Tenancy, Verdict::Denied, || {
                "the actor has no tenant".to_owned()
            });
            return Err(BackroomError::Forbidden(msg!("refusal.no_tenant")));
        }
        crate::tenancy::TenantScope::GlobalBound if reads && !standalone => decided,
        crate::tenancy::TenantScope::GlobalBound => {
            if !matches!(decided, Access::Deny) {
                trace.decides(CheckKind::Tenancy, Verdict::Denied, || {
                    "a tenant-bound actor only reads a global resource".to_owned()
                });
            }
            Access::Deny
        }
        crate::tenancy::TenantScope::Bound(_) if standalone => {
            trace.check(CheckKind::Tenancy, Verdict::Allowed, || {
                "tenancy doesn't scope a standalone action".to_owned()
            });
            decided
        }
        crate::tenancy::TenantScope::Bound(tenant) => match decided {
            Access::Allow => {
                trace.decides(CheckKind::Tenancy, Verdict::Conditional, || tenancy_detail(&tenant));
                Access::Scope(tenant)
            }
            Access::Scope(scope) => {
                trace.check(CheckKind::Tenancy, Verdict::Conditional, || tenancy_detail(&tenant));
                Access::Scope(scope.and(tenant))
            }
            Access::Deny => Access::Deny,
        },
    };
    match decided {
        Access::Allow => Ok(None),
        Access::Deny => Err(BackroomError::forbidden()),
        Access::Scope(scope) => {
            let unenforceable = || "the store can't enforce this row scope".to_owned();
            // A relation predicate is never a row scope (boot refuses it in a policy; an
            // access hook returning one is refused here, before anything reads).
            if scope.has_related() {
                tracing::error!(
                    resource = res.slug(),
                    "backroom: an access hook returned a relation predicate as a scope"
                );
                trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                    "an access hook returned a relation predicate as a scope".to_owned()
                });
                return Err(BackroomError::Forbidden(
                    "This resource can't enforce row scopes.".into(),
                ));
            }
            // A scope also guards writes and approvals, so it never depends on the day: boot
            // refuses a relative day in a policy, and one from an access hook is refused here.
            if scope.has_relative() {
                tracing::error!(
                    resource = res.slug(),
                    "backroom: an access hook returned a scope with a day relative to today"
                );
                trace.decides(CheckKind::RowScope, Verdict::Denied, || {
                    "an access hook returned a scope relative to today".to_owned()
                });
                return Err(BackroomError::Forbidden(
                    "This resource can't enforce row scopes.".into(),
                ));
            }
            if let Err(error) = scope.validate() {
                trace.decides(CheckKind::RowScope, Verdict::Error, || {
                    format!("the scope is invalid: {error}")
                });
                return Err(error);
            }
            if !res.store().supports_filter_expr()
                || (scope.is_opaque() && !res.store().supports_sql_conditions())
                || (scope.has_columns() && !res.store().supports_column_compare())
            {
                trace.decides(CheckKind::RowScope, Verdict::Denied, unenforceable);
                return Err(BackroomError::Forbidden(
                    "This resource can't enforce row scopes.".into(),
                ));
            }
            Ok(Some(scope))
        }
    }
}

/// The tenancy's scope, as a check names it.
fn tenancy_detail(tenant: &FilterExpr) -> String {
    let described = crate::inspect::describe(tenant);
    if tenant.symbolic_rules().is_empty() {
        format!("tenancy: {described}")
    } else {
        format!("{described} (needs a concrete actor)")
    }
}

/// `decided` held under the owner's live decision (boxed: debug builds keep each
/// future on the stack).
async fn owner_ceiling<T: Trace>(
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    op: Op,
    decided: Access,
    trace: &mut T,
) -> BackroomResult<Access> {
    let owner_name = || ctx.owner_label();
    let owner = match ctx.owner_context().await {
        Ok(owner) => owner,
        Err(error) => {
            trace.decides(CheckKind::OwnerCeiling, Verdict::Error, || {
                format!("{} can't be resolved: {error}", owner_name())
            });
            return Err(error);
        }
    };
    match owner {
        // The owner's read-only state holds for a fixed (trusted) delegated actor too, whose own
        // mode wasn't lowered by live resolution.
        Some(owner) if owner.actor.is_read_only() && op.is_write() => {
            trace.decides(CheckKind::OwnerCeiling, Verdict::Denied, || {
                format!("{} is read-only", owner_name())
            });
            Err(BackroomError::Forbidden(msg!("refusal.read_only")))
        }
        Some(owner) => {
            // The operation's name, only when collecting: the owner's decision takes `op`.
            let op_label = trace.explain().is_some().then(|| crate::explain::op_name(&op));
            let theirs = match res.access(&owner, op).await {
                Ok(theirs) => theirs,
                Err(error) => {
                    trace.decides(CheckKind::OwnerCeiling, Verdict::Error, || {
                        format!("{} can't be resolved: {error}", owner_name())
                    });
                    return Err(error);
                }
            };
            let detail = || {
                format!(
                    "{} decides `{}` for `{}`",
                    owner_name(),
                    crate::explain::access_name(&theirs),
                    op_label.as_deref().unwrap_or_default()
                )
            };
            let verdict = crate::explain::access_verdict(&theirs);
            // The owner's decision controls when it narrows the actor's: a denial, or a scope
            // where the actor was allowed.
            if matches!(theirs, Access::Deny)
                || (matches!(theirs, Access::Scope(_)) && matches!(decided, Access::Allow))
            {
                trace.decides(CheckKind::OwnerCeiling, verdict, detail);
            } else {
                trace.check(CheckKind::OwnerCeiling, verdict, detail);
            }
            Ok(ceiling(decided, theirs))
        }
        None => Ok(decided),
    }
}

/// The conjunction of the actor's and the owner's decisions.
pub(crate) fn ceiling(actor: Access, owner: Access) -> Access {
    match (actor, owner) {
        (Access::Deny, _) | (_, Access::Deny) => Access::Deny,
        (Access::Allow, other) | (other, Access::Allow) => other,
        (Access::Scope(left), Access::Scope(right)) => Access::Scope(left.and(right)),
    }
}
