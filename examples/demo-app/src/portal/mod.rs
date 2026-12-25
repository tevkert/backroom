//! The customer portal at `/portal`, a second panel beside the admin panel. Customers see
//! their own orders and ask for refunds; `main`'s admins decide them, and may view the portal as a
//! customer (read-only) from that person's page on `main`.
//!
//! The portal is session-only (no Bearer API, no MCP). It admits only `customer` people, with the
//! `email` claim its orders' tenant rule reads, and nobody holds its admin role.

mod home;
mod orders;
mod refund_requests;

use backroom::prelude::*;

use crate::models::User;

/// The portal's marker: resource files marked `ModelResource<Portal>` are the portal's own.
pub struct Portal;

impl backroom::PanelMarker for Portal {
    const ID: &'static str = "portal";
}

/// A session user's portal identity: a customer, with their email as the `email` claim. Everyone
/// else gets no portal access (they sign in to `main`).
async fn customer(user_id: serde_json::Value) -> laravel::Result<Option<ResolvedHuman>> {
    let id = match &user_id {
        serde_json::Value::String(text) => text.parse::<i64>().ok(),
        other => other.as_i64(),
    };
    let Some(user) = (match id {
        Some(id) => User::find(id).await?,
        None => None,
    }) else {
        return Ok(None);
    };
    if user.role != "customer" {
        return Ok(None);
    }
    Ok(Some(
        ResolvedHuman::new(["customer"]).claim("email", user.email.as_str()),
    ))
}

/// The panel. `main` declares the other side of the view-as edge
/// (`Impersonation::target_panels(["portal"])`).
pub fn panel() -> BackroomPanel {
    BackroomPanel::new("Customer portal")
        .id("portal")
        .brand("Customer portal")
        .web_path("/portal")
        // The portal's few pages sit in a bar across the top; `main` keeps the sidebar.
        .navigation(NavStyle::TopBar)
        .actor_resolver(customer)
        // A role no demo user holds: the portal has no admins of its own.
        .admin_roles(["portal_admin"])
        .names_from(User::name)
        .logout_path("/logout")
        .language("ru")
        .translations(laravel::embed!("lang"))
        .locale_from(User::locale)
        // `main`'s admins may view the portal as a customer, read-only.
        .view_as_from::<User>(["main"])
        // The guide's tour, as on `main` (no inbox here).
        .extension(crate::admin::guide())
        .dashboard(home::dashboard)
        .discover(module_path!())
}
