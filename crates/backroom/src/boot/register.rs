//! What the panels register: the shared migrations, commands, assets and ticks, and each panel's routes.

use super::*;

pub(super) fn register_shared(app: &mut Registrar, panels: &panels::Panels) {
    app.migrations().add(migrations());
    app.commands().add::<commands::TokenCreateCommand>();
    app.commands().add::<commands::TokenRevokeCommand>();
    app.commands().add::<commands::TokenClearTripCommand>();
    app.commands().add::<commands::GuardrailsCommand>();
    app.commands().add::<commands::PruneCommand>();
    app.commands().add::<commands::ReconcileRunsCommand>();
    app.commands().add::<commands::InspectCommand>();
    app.commands().add::<crate::preflight::Command>();
    app.commands().add::<crate::wire::openapi::Command>();
    app.commands().add::<commands::ResourceCommand>();
    app.commands().add::<commands::LangExportCommand>();
    app.commands().add::<commands::LangCheckCommand>();
    app.commands().add::<commands::FilesSweepCommand>();
    app.commands().add::<commands::ImpersonationsSweepCommand>();
    app.commands().add::<commands::FilesStatusCommand>();
    app.commands().add::<commands::SkillsCommand>();
    app.commands().add::<commands::DocsCommand>();
    app.commands().add::<commands::ExtensionCommand>();

    let blueprints = Arc::clone(&panels.blueprints);
    let default = panels.default_id().to_owned();
    app.singleton(move |container: Container| {
        let blueprints = blueprints.lock().map(|list| list.clone()).unwrap_or_default();
        let default = default.clone();
        async move {
            let runtimes = blueprints
                .into_iter()
                .map(|blueprint| PanelRuntime::build(blueprint, container.clone()))
                .collect();
            Ok(panels::PanelRegistry::new(runtimes, &default))
        }
    });

    // Every web panel's session API, and every session route of Backroom's an app mounts itself,
    // counts a body's JSON values before the `web` group's first reader (the CSRF check, the
    // impersonation stop, the handler) parses it.
    let session_apis: Vec<String> = panels
        .validated()
        .0
        .values()
        .filter_map(|mounts| mounts.web.as_deref())
        .map(http::session_api_path)
        .collect();
    let guard = http::json_budget::SessionJsonGuard::new(session_apis);
    app.middleware().web(move |group| {
        group.prepend(guard);
    });

    // The browser's files only when some panel serves the SPA. Every panel has declared itself by
    // now (each `config()` runs before any `register()`), whichever registers first.
    if panels.declared.iter().any(|panel| panel.web.is_some()) {
        app.routing().routes(|routes| {
            // The SPA's files and the kit, with precompressed Brotli/Gzip negotiation. Nothing
            // else of the build is served: the kit's harness and declarations reach extension
            // authors through `backroom:extension`.
            routes.get(&format!("{}/app/{{file}}", http::ASSET_PREFIX), http::spa::asset);
            routes.get(&format!("{}/kit/v1/kit.js", http::ASSET_PREFIX), http::kit::kit);
            // The rest of the prefix is `404`, in no middleware group, so it sets no cookie. A
            // prefix fallback runs after the routes and after the app's own files in
            // `public/vendor/backroom/`, which still win, and before a root panel's shell, which
            // never answers here.
            routes.prefix(http::ASSET_PREFIX).group(|routes| {
                routes.fallback(http::spa::not_found);
            });
        });
        // The prefix's own directory, which the fallback can't reach, needs a guard only when
        // something else would answer it: a root panel's shell, or the app's static files when it
        // has a `public/vendor/backroom/` directory. Otherwise the fallback already answers it, and
        // a custom global middleware would take the framework's fast path from every request.
        let root_panel = panels.declared.iter().any(|panel| panel.web.as_deref() == Some("/"));
        let own_directory = std::path::Path::new(&app.config().app.base_path)
            .join("public")
            .join(http::ASSET_PREFIX.trim_start_matches('/'))
            .is_dir();
        if root_panel || own_directory {
            app.middleware().append(http::asset_root);
        }
    }

    // Runs: re-dispatch lost pushes, end runs that never started or lost their worker.
    app.ticks()
        .every(laravel::time::ToSpan::seconds(15), || async {
            if let Err(error) = runs::reconcile().await {
                tracing::error!(error = %error, "backroom: reconciling runs failed");
            }
        })
        .name("backroom.runs");
    // The hourly sweep of files and upload windows, per panel.
    app.ticks()
        .every(laravel::time::ToSpan::hours(1), || async {
            let swept = async {
                let registry = panels::registry().await?;
                // Overdue requests let their input files go first (once, cross-panel);
                // a failure is logged and the sweep goes on.
                let _ = approvals::expire_before_sweep().await;
                for runtime in registry.iter() {
                    files::sweep(runtime, clock::timestamp(), 500).await?;
                }
                Ok::<_, BackroomError>(())
            };
            if let Err(error) = swept.await {
                tracing::error!(error = %error, "backroom: sweeping files failed");
            }
        })
        .name("backroom.files");
    // Expired impersonations end with `ttl`, per panel, and on every
    // panel, so rows a redeploy left behind end too.
    app.ticks()
        .every(laravel::time::ToSpan::seconds(5 * 60), || async {
            let swept = async {
                let registry = panels::registry().await?;
                for runtime in registry.iter() {
                    impersonation::sweep(runtime, 500).await?;
                }
                Ok::<_, BackroomError>(())
            };
            if let Err(error) = swept.await {
                tracing::error!(error = %error, "backroom: sweeping impersonations failed");
            }
        })
        .name("backroom.impersonations");
}

/// One panel's routes, each group tagged with the panel.
pub(super) fn register_routes(app: &mut Registrar, blueprint: &Arc<Blueprint>, mounts: &panels::Mounts) {
    let scope = panels::PanelScope(Arc::from(blueprint.id.as_str()));
    let settings = app.config().section::<BackroomConfig>().clone();

    // The upload route's limits, from the file fields and the upload settings.
    let upload_limits = http::UploadLimits {
        bytes: files::form_limit(&blueprint.resources, &blueprint.page_owners),
        timeout: blueprint.uploads.timeout + std::time::Duration::from_secs(60),
    };

    if let Some(web) = &mounts.web {
        register_web_routes(app, blueprint, &scope, web, upload_limits);
    }
    // The previous Bearer API answers `404 api_version` outside every group: no session, no CSRF
    // check and no token, so an old client gets the same answer from any request. Only while the
    // panel keeps its default mount: an app's own path is the app's to version.
    let previous_api = mounts
        .previous_api
        .clone()
        .zip(mounts.api.clone())
        .filter(|_| settings.api_enabled);
    if let Some((previous, api)) = previous_api {
        app.routing()
            .routes(move |route| http::register_previous_api(route, &previous, &api));
    }

    let in_api_group = |path: &str| path.strip_prefix(panels::API_PREFIX).unwrap_or(path).to_owned();
    if let Some(api) = mounts.api.as_deref().filter(|_| settings.api_enabled) {
        let api = in_api_group(api);
        let api_scope = scope.clone();
        app.routing().api(move |route| {
            route.middleware(api_scope).group(|route| {
                http::register_bearer_api_routes(route, &api);
                http::register_bearer_upload_route(route, &api, upload_limits);
            });
        });
    }
    if let Some(mcp) = mounts.mcp.as_deref().filter(|_| settings.mcp_enabled) {
        // The MCP body limit from `mcp_inline`.
        let mcp_limit = mcp::body_limit(blueprint.uploads.mcp_inline);
        let grants = in_api_group(&panels::grant_prefix_of(mcp));
        let mcp = in_api_group(mcp);
        let mcp_scope = scope.clone();
        app.routing().api(move |route| {
            route.middleware(mcp_scope).group(|route| {
                mcp::register_mcp_routes(route, &mcp, mcp_limit);
                // Download grants, redeemed by the URL alone.
                route.get(&format!("{grants}/{{secret}}"), oauth::grants::download);
            });
        });
    }
    // The OAuth endpoints and discovery documents, outside every group (no session,
    // no CSRF, and not under `api/*`, so the app's CORS layer leaves them alone).
    if blueprint.oauth.is_some() {
        let mounts = mounts.clone();
        let documents = settings.clone();
        app.routing().routes(move |route| {
            route
                .middleware(scope)
                .group(|route| oauth::register_routes(route, &mounts, &documents));
        });
    }
}

/// The routes a panel with a web path adds: its catalogs, extension files, previous session API,
/// session API, session uploads and SPA shell. A headless panel registers none of them.
fn register_web_routes(
    app: &mut Registrar,
    blueprint: &Arc<Blueprint>,
    scope: &panels::PanelScope,
    web: &str,
    upload_limits: http::UploadLimits,
) {
    let web_prefix = web.to_owned();
    // The catalogs, outside the `web` group (no session, no `Set-Cookie`).
    let catalog_prefix = web_prefix.clone();
    let catalog_scope = scope.clone();
    app.routing().routes(move |route| {
        route
            .middleware(catalog_scope)
            .group(|route| http::register_catalog_route(route, &catalog_prefix));
    });
    // The panel's extension files, outside every group like the catalog.
    if !blueprint.extensions.is_empty() {
        let ext_scope = scope.clone();
        let ext_path = http::extensions::route_path(&blueprint.id);
        app.routing().routes(move |route| {
            route.middleware(ext_scope).group(|route| {
                route.get(&ext_path, http::extensions::asset);
            });
        });
    }
    // The previous session API answers `404 api_version` outside every group, like the previous
    // Bearer API.
    let session_api = http::session_api_path(&web_prefix);
    let previous_session = http::join_path(&web_prefix, http::PREVIOUS_SESSION_API);
    app.routing()
        .routes(move |route| http::register_previous_api(route, &previous_session, &session_api));
    let web_scope = scope.clone();
    app.routing().web(move |route| {
        route.middleware(web_scope).group(|route| {
            http::register_session_api_routes(route, &http::session_api_path(&web_prefix));
            http::register_session_upload_route(route, &http::session_api_path(&web_prefix), upload_limits);
            http::register_spa_routes(route, &web_prefix);
        });
    });
}
