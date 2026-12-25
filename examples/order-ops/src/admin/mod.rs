//! The panel: orders, products and their people, with the `ops` extension.

mod order_lines;
mod orders;
mod products;
mod users;

pub use orders::totals_of;

use backroom::prelude::*;

use crate::Extensions;
use crate::models::User;

/// Comma-separated remote disk names explicitly declared private (for example `local` when a
/// private Laravel Cloud Object Storage bucket replaces the default `local` disk).
fn private_remote_disks() -> Vec<String> {
    std::env::var("DEMO_PRIVATE_REMOTE_DISKS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The panel at `/admin`: each person's role from `users.role`, admins viewing as anyone
/// (read-only), and the resource files of this module.
pub fn panel(extensions: Extensions) -> BackroomPanel {
    let private_disks = private_remote_disks();
    let panel = BackroomPanel::new("Order Operations")
        .admin_roles(["admin"])
        .roles_from_enum(User::role)
        .names_from(User::name)
        .logout_path("/logout")
        .accent("#0f766e")
        .impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]))
        .uploads(move |mut u| {
            for disk in private_disks {
                u = u.private_remote(disk);
            }
            u
        })
        // A module path, not the crate: the frozen bindings in `crate::compat` join only when asked.
        .discover("order_ops::admin");
    let panel = match std::env::var("DEMO_ENV")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        Some(env) => panel.environment(env),
        None => panel,
    };
    match extensions {
        Extensions::Current => panel.extension(ops(laravel::embed!("extensions/ops"))),
        #[cfg(feature = "compat")]
        Extensions::Frozen => crate::compat::frozen(panel),
    }
}

/// The `ops` extension over `files`: four lazy modules, one per element, and their stylesheet.
/// A page that shows none of them downloads nothing.
pub fn ops(files: laravel::embed::Embedded) -> Extension {
    Extension::new("ops", files)
        .abi(1)
        .lazy_module("pricing.js", ["ops-pricing"])
        .lazy_module("board.js", ["ops-board"])
        .lazy_module("review.js", ["ops-review"])
        .lazy_module("composer.js", ["ops-compose"])
        .stylesheet("ops.css")
}
