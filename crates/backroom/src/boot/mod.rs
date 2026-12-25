//! How a panel joins the application: it declares itself in the configuration, registers its
//! routes and services, and at boot every panel's configuration is checked before the application
//! serves a request.

mod inline;
mod problems;
mod register;
mod schemas;

use crate::*;
pub use problems::{BootProblem, ExtensionCheckContext, PathPart, Problems};
pub(crate) use problems::{codes, parsed, render_boot, render_panel};
use register::*;

impl ServiceProvider for BackroomPanel {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(BackroomConfig::from_env(env));
        // Every panel declares itself, so every `register()` sees them all.
        let declared = panels::Declared {
            id: self.blueprint.id.clone(),
            name: self.blueprint.name.clone(),
            web: self.blueprint.web_path.clone(),
            api: self.blueprint.api.clone(),
            mcp: self.blueprint.mcp.clone(),
            oauth: self.blueprint.oauth.is_some(),
            personal_tokens: self.blueprint.personal_tokens.is_some(),
        };
        if let Some(panels) = config.get_mut::<panels::Panels>() {
            panels.declared.push(declared);
        } else {
            let mut panels = panels::Panels::default();
            panels.declared.push(declared);
            config.set(panels);
        }
    }

    fn register(&self, app: &mut Registrar) {
        let panels = app.config().get::<panels::Panels>().cloned().unwrap_or_default();
        // What the application has once, registered by exactly one panel.
        if !panels.shared.swap(true, std::sync::atomic::Ordering::SeqCst) {
            register_shared(app, &panels);
        }

        let mut blueprint = self.blueprint.clone();
        let (mounts, invalid) = panels.validated();
        let validated = invalid.is_empty();
        if validated {
            blueprint.mounts = mounts.get(&blueprint.id).cloned();
        }
        let page_action = |message: String| parsed(codes::PAGE_ACTION, &message);
        let mut discovered = true;
        if !blueprint.discover.is_empty() {
            let ctx = discovery::BuildContext {
                admin_roles: blueprint.admin_roles.clone(),
                tenancy: blueprint.tenancy.clone(),
                panel: blueprint.id.clone(),
                default_policy: blueprint.default_policy.clone(),
                owned_elsewhere: Vec::new(),
            };
            match discovery::resolve(&blueprint.discover, std::mem::take(&mut blueprint.resources), &ctx) {
                Ok(resources) => blueprint.resources = resources,
                Err(errors) => {
                    blueprint.resources = self.blueprint.resources.clone();
                    blueprint
                        .config_problems
                        .extend(errors.iter().map(|error| parsed(codes::DISCOVERY, error)));
                    discovered = false;
                }
            }
        }
        // With the resources incomplete, page owners and tenancy would report what is missing.
        if discovered {
            // After discovery, each page's action owner.
            match pages::owners(&blueprint.pages, &blueprint.resources) {
                Ok(owners) => blueprint.page_owners = owners,
                Err(errors) => blueprint.config_problems.extend(errors.into_iter().map(page_action)),
            }
            // Settle the tenancy and freeze it into every resource.
            let default_connection = default_connection(app.config());
            match tenancy::settle(blueprint.tenancy.as_ref(), &blueprint.resources, &default_connection) {
                Ok(settled) => {
                    // The page action owners get the same settled tenancy.
                    if let Some(settled) = &settled {
                        for owner in &blueprint.page_owners {
                            if let Some(cell) = owner.tenancy_cell() {
                                let _ = cell.set(Arc::clone(settled));
                            }
                        }
                    }
                    blueprint.settled = settled;
                }
                Err(errors) => blueprint
                    .config_problems
                    .extend(errors.iter().map(|error| parsed(codes::TENANCY, error))),
            }
        }
        blueprint.discovered = discovered;
        let blueprint = Arc::new(blueprint);
        if let Ok(mut blueprints) = panels.blueprints.lock() {
            blueprints.push(Arc::clone(&blueprint));
        }
        // On a configuration error no panel registers routes, so the application is
        // created and `boot()` names the panels involved.
        let Some(mounts) = blueprint.mounts.clone().filter(|_| validated) else {
            return;
        };
        register_routes(app, &blueprint, &mounts);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let Some(panels) = app.config().get::<panels::Panels>().cloned() else {
            return Ok(());
        };
        // One `boot()` checks every panel.
        if panels.booted.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
        let mut problems = Problems::new();
        let (_, invalid) = panels.validated();
        for (code, problem) in invalid {
            problems.push(code, problem.as_str());
        }
        // Cross-panel checks look panels up by id, so they wait for valid, unique ids.
        let ids_valid = !invalid.iter().any(|(code, _)| *code == codes::PANEL_ID);
        let registry = app.resolve::<panels::PanelRegistry>().await?;
        // Every panel's static configuration, in declaration order (a duplicate as well, numbered).
        for (runtime, occurrence) in &registry.declared {
            let panel = PathPart::Panel {
                id: runtime.blueprint.id.clone(),
                occurrence: *occurrence,
            };
            problems.scoped(panel.clone(), |problems| runtime.check_into(problems));
            guards_into(app, runtime, &panel, &mut problems).await;
        }
        if ids_valid {
            for problem in crate::transitions::check_tables(&registry, &default_connection(app.config())) {
                problems.push(codes::ACTION, problem);
            }
            // A table with managed files belongs to one panel.
            for problem in files::check_file_owners(&registry, &default_connection(app.config())) {
                problems.push(codes::FILE_OWNER, problem);
            }
            // A file's stored name and size are its uploads' alone, in every resource over the table.
            for problem in files::check_meta_owners(&registry) {
                problems.push(codes::FILE_OWNER, problem);
            }
            // Cross-panel view-as is declared on both sides, for one user model.
            for problem in view_as::check_edges(&registry) {
                problems.push(codes::VIEW_AS, problem);
            }
        }
        // The database is read only once the configuration is sound.
        if !problems.is_empty() {
            return Err(laravel::Error::msg(render_boot(&problems.into_vec())));
        }
        // MySQL's strict mode and version.
        if let Err(error) = storage::check_mysql_settings().await {
            problems.push(codes::MYSQL_SETTINGS, error.to_string());
        }
        for (runtime, occurrence) in &registry.declared {
            let panel = [PathPart::Panel {
                id: runtime.blueprint.id.clone(),
                occurrence: *occurrence,
            }];
            // Pivot indexes and window functions, read from the database.
            for (code, problem) in relations::check_db_all(runtime).await {
                problems.push_at(&panel, code, problem);
            }
            // Stale destinations and renamed prefixes, read from the ledger.
            if let Err(error) = files::dest::check_destinations(runtime).await {
                problems.push_at(&panel, codes::STALE_FILES, error.to_string());
            }
        }
        if !problems.is_empty() {
            return Err(laravel::Error::msg(render_boot(&problems.into_vec())));
        }
        let keyed = app.config().app.key.as_deref().is_some_and(|key| !key.is_empty());
        for (runtime, _) in &registry.declared {
            runtime.warn_if_locked();
            if !keyed {
                runtime.warn_if_no_cursors();
            }
        }
        let serves_browser = registry
            .declared
            .iter()
            .any(|(runtime, _)| runtime.web_path().is_some());
        if let Some(warning) = unbuilt_warning(serves_browser, crate::http::spa::bundle_built()) {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!("{warning}");
                // A release binary is what gets deployed: say why it may lack a bundle that was built.
                #[cfg(not(debug_assertions))]
                tracing::warn!("{RELEASE_UNBUILT_HINT}");
            }
        }
        Ok(())
    }
}

/// The warning a binary without the browser bundle logs (once per process) when some panel serves
/// the browser; a headless app never needs the bundle.
fn unbuilt_warning(serves_browser: bool, bundle_built: bool) -> Option<&'static str> {
    (serves_browser && !bundle_built).then_some(
        "backroom: the browser bundle isn't built, so the panel's page only says so. In backroom's checkout run \
         `cd ui && npm ci && npm run build`, then rebuild your app (published crates include the bundle)",
    )
}

/// What a release binary without the bundle adds to [`unbuilt_warning`]'s warning.
#[cfg_attr(debug_assertions, allow(dead_code))]
const RELEASE_UNBUILT_HINT: &str = "backroom: this is a release build, so its panel pages will only say the bundle is missing. \
     If the bundle was built before this compile, a build cache (such as sccache) may have reused an older \
     compile of backroom: rebuild backroom without the cache";

/// The name of the application's default database connection (empty when none is configured).
fn default_connection(config: &laravel::config::Config) -> String {
    config
        .get::<laravel::config::database::Database>()
        .map_or_else(String::new, |database| database.default.clone())
}

/// Impersonation and view-as need a session guard for their user model. The
/// guard is looked up in the auth registry the container holds; no database is read.
async fn guards_into(app: &Container, runtime: &PanelRuntime, panel: &PathPart, problems: &mut Problems) {
    // A headless panel has no session; its impersonation or view-as is refused on its own.
    if runtime.web_path().is_none() {
        return;
    }
    let models = runtime
        .impersonation()
        .map(impersonation::Config::user)
        .into_iter()
        .chain(runtime.view_as_from().map(|from| from.user));
    for user in models {
        let guarded = app
            .resolve::<laravel_http::auth::Registry>()
            .await
            .map_err(|_| "impersonation: no session guard is registered".to_owned())
            .and_then(|registry| user.guarded(&registry));
        if let Err(error) = guarded {
            problems.push_at(std::slice::from_ref(panel), codes::SESSION_GUARD, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::unbuilt_warning;

    /// Only an app that serves the browser without the bundle warns, and the warning says how to
    /// build it.
    #[test]
    fn only_a_browser_without_its_bundle_warns() {
        let warning = unbuilt_warning(true, false).expect("a warning");
        assert!(warning.contains("`cd ui && npm ci && npm run build`"), "{warning}");
        assert_eq!(unbuilt_warning(true, true), None);
        assert_eq!(unbuilt_warning(false, false), None);
    }
}
