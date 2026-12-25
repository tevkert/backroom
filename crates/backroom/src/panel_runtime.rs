//! The panel at run time: building a `PanelRuntime` from its blueprint, and what handlers read from it.

use crate::*;

impl PanelRuntime {
    pub(crate) fn build(blueprint: Arc<Blueprint>, container: Container) -> Self {
        // A context the app builds itself (`AdminContext::new`) finds this panel's tenancy.
        let registered = Arc::new(tenancy::register(
            container.config(),
            &blueprint.id,
            blueprint.settled.clone(),
        ));
        let layout = layout::resolve(blueprint.dashboard.as_ref(), &blueprint.widgets, &blueprint.resources);
        let relations = relations::paths::resolve(&blueprint.resources);
        let files = {
            let config = container.config();
            Arc::new(files::FilesRuntime::new(
                blueprint.uploads.clone(),
                &config.filesystems,
                &config.app.base_path,
            ))
        };
        let explore = Arc::new(explore::ExploreRuntime::new(blueprint.explore.clone()));
        // Pages resolve against the resources.
        let pages = pages::resolve(&blueprint.pages, &blueprint.resources);
        let languages = {
            let config = container.config();
            i18n::catalog::Languages::load(
                &blueprint.languages,
                blueprint.default_locale.as_deref(),
                &config.app.locale,
                i18n::files::Sources {
                    embedded: &blueprint.translations,
                    directory: &config.app.base_path.join("lang"),
                    debug: config.app.debug,
                },
                &i18n::declared::plurals(&blueprint.resources),
            )
            .map(Arc::new)
        };
        let tools = Arc::new(tools::registry::ToolRegistry::build(
            &blueprint.resources,
            &blueprint.page_owners,
        ));
        Self {
            _registered: registered,
            blueprint,
            container,
            layout,
            relations,
            relation_readiness: Arc::default(),
            files,
            explore,
            #[cfg(feature = "ai")]
            assistant_permits: Arc::default(),
            pages,
            languages,
            tools,
        }
    }

    /// Which owner and operation each resource and page tool name means.
    pub(crate) fn tools(&self) -> &tools::registry::ToolRegistry {
        &self.tools
    }

    /// The panel's assistant.
    #[cfg(feature = "ai")]
    pub(crate) fn assistant(&self) -> Option<&assistant::Assistant> {
        self.blueprint.assistant.as_ref()
    }

    /// Each person's one answer at a time.
    #[cfg(feature = "ai")]
    pub(crate) fn assistant_permits(&self) -> &permits::ActorPermits {
        &self.assistant_permits
    }

    /// The panel's Explore limits and permits.
    pub(crate) fn explore(&self) -> &explore::ExploreRuntime {
        &self.explore
    }

    /// The resolved pages (empty when a definition is invalid; boot reports why).
    pub(crate) fn pages(&self) -> &[Arc<pages::Resolved>] {
        self.pages.as_deref().unwrap_or_default()
    }

    /// Whether a settings page edits `slug`'s one record.
    pub(crate) fn is_settings(&self, slug: &str) -> bool {
        self.pages().iter().any(|page| page.settings && page.id == slug)
    }

    /// The panel's files at run time.
    pub(crate) fn files(&self) -> &files::FilesRuntime {
        &self.files
    }

    /// The destination fingerprint of disk `name`, for `inspect` and tests.
    #[doc(hidden)]
    pub fn file_destination(&self, name: &str) -> Option<String> {
        self.files.fingerprint_of(name).map(str::to_owned)
    }

    /// Which pivots and connections `relations::check_db` verified.
    pub(crate) fn relation_readiness(&self) -> &relations::Readiness {
        &self.relation_readiness
    }

    /// One line per resolved relation declaration (field, what it reads, its hops), for `inspect`
    /// and tests.
    #[doc(hidden)]
    pub fn relation_lines(&self) -> Vec<String> {
        self.relations().iter().map(relations::Decl::describe).collect()
    }

    /// The resolved relation declarations (empty when they don't resolve; boot reports why).
    pub(crate) fn relations(&self) -> &relations::Registry {
        static EMPTY: std::sync::OnceLock<relations::Registry> = std::sync::OnceLock::new();
        self.relations
            .as_ref()
            .unwrap_or_else(|_| EMPTY.get_or_init(relations::Registry::default))
    }

    /// The relation registry, or why the declarations don't resolve.
    pub(crate) const fn relations_resolved(&self) -> &std::result::Result<relations::Registry, Vec<String>> {
        &self.relations
    }

    /// The resolved dashboard (empty when its definition is invalid; boot reports why).
    pub(crate) fn layout(&self) -> &layout::Layout {
        static EMPTY: std::sync::OnceLock<layout::Layout> = std::sync::OnceLock::new();
        self.layout
            .as_ref()
            .unwrap_or_else(|_| EMPTY.get_or_init(layout::Layout::default))
    }

    /// Whether metric `name` of resource `slug` is on the dashboard.
    pub fn metric_on_dashboard(&self, slug: &str, name: &str) -> bool {
        self.layout().has_metric(slug, name)
    }

    /// The panel name.
    pub fn name(&self) -> &str {
        &self.blueprint.name
    }

    /// The panel id (`main` by default).
    pub fn id(&self) -> &str {
        &self.blueprint.id
    }

    /// The panel's declared mounts.
    pub fn mounts(&self) -> panels::Mounts {
        self.blueprint.mounts.clone().unwrap_or_else(|| panels::Mounts {
            web: self.blueprint.web_path.clone(),
            api: None,
            mcp: None,
            previous_api: None,
        })
    }

    fn settings(&self) -> BackroomConfig {
        self.container
            .config()
            .get::<BackroomConfig>()
            .cloned()
            .unwrap_or_default()
    }

    /// The Bearer API's path, when declared and switched on.
    pub fn api_path(&self) -> Option<String> {
        self.mounts().api.filter(|_| self.settings().api_enabled)
    }

    /// The MCP endpoint's path, when declared and switched on.
    pub fn mcp_path(&self) -> Option<String> {
        self.mounts().mcp.filter(|_| self.settings().mcp_enabled)
    }

    /// Whether approvals can happen on this panel, from its configuration alone: a token
    /// surface (Bearer API, MCP, personal tokens or OAuth), or an action of a resource or page that
    /// may hold a person's request for approval.
    pub(crate) fn may_have_approvals(&self) -> bool {
        self.api_path().is_some()
            || self.mcp_path().is_some()
            || self.personal_tokens().is_some()
            || self.oauth().is_some()
            || self.assistant_ceiling().is_some()
            || self
                .resources()
                .iter()
                .chain(self.page_owners())
                .any(|res| res.actions().iter().any(|action| action.may_require_approval()))
    }

    /// The download-grant prefix, when MCP is mounted.
    pub fn grant_prefix(&self) -> Option<String> {
        self.mcp_path().map(|mcp| panels::grant_prefix_of(&mcp))
    }

    /// The OAuth issuer, `{origin}{web_path}` (`{origin}` at `/`), when `APP_URL` qualifies.
    /// `None` for a headless panel, which has no OAuth endpoints.
    pub fn issuer(&self) -> Option<String> {
        let web = self.web_path()?;
        let origin = oauth::origin()?;
        Some(match web {
            "/" => origin,
            path => format!("{origin}{path}"),
        })
    }

    /// The navigation groups shown first, in order.
    pub fn menu_order(&self) -> &[String] {
        &self.blueprint.menu_order
    }

    /// The panel's navigation layout.
    pub fn navigation(&self) -> navigation::NavStyle {
        self.blueprint.navigation
    }

    /// The home dashboard's title, trimmed (`None`: the locale's "Dashboard").
    pub fn dashboard_title(&self) -> Option<&str> {
        self.blueprint.dashboard_title.as_deref().map(str::trim)
    }

    /// The SPA brand.
    pub fn brand(&self) -> &str {
        &self.blueprint.brand
    }

    /// The SPA mount path, or `None` for a headless panel ([`BackroomPanel::no_web`]).
    pub fn web_path(&self) -> Option<&str> {
        self.blueprint.web_path.as_deref()
    }

    /// The session API under the web path, or `None` for a headless panel.
    pub(crate) fn session_api(&self) -> Option<String> {
        self.web_path().map(crate::http::session_api_path)
    }

    /// Whether tool replies to agents and services that act for no person carry panel links
    /// ([`BackroomPanel::agent_panel_links`]).
    pub fn agent_panel_links(&self) -> bool {
        self.blueprint.agent_panel_links
    }

    /// The application's sign-out endpoint, if the panel links to one.
    pub fn logout_path(&self) -> Option<&str> {
        self.blueprint.logout_path.as_deref()
    }

    /// The admin roles.
    pub fn admin_roles(&self) -> &[String] {
        &self.blueprint.admin_roles
    }

    /// The impersonation settings, when the panel declares them.
    /// Whether the panel declares tenancy.
    pub(crate) fn declares_tenancy(&self) -> bool {
        self.blueprint.tenancy.is_some()
    }

    /// The person's own language from the app's `locale_from`, when declared.
    pub(crate) async fn user_locale(&self, user_id: &Value) -> Option<String> {
        let resolver = self.blueprint.locale_resolver.as_ref()?;
        match resolver(user_id.clone()).await {
            Ok(locale) => locale,
            Err(error) => {
                tracing::warn!(error = %error, "backroom: the locale resolver failed; using the browser's language");
                None
            }
        }
    }

    /// What this panel accepts view-as from.
    pub(crate) fn view_as_from(&self) -> Option<&impersonation::ViewAsFrom> {
        self.blueprint.view_as_from.as_ref()
    }

    pub(crate) fn impersonation(&self) -> Option<&impersonation::Config> {
        self.blueprint.impersonation.as_ref()
    }

    /// Resolves session users in one batch when the panel has a batched resolver
    /// (`roles_from`), else one by one; keyed by actor id, refused users left out.
    pub(crate) async fn resolve_humans(
        &self,
        user_ids: Vec<Value>,
    ) -> BackroomResult<std::collections::HashMap<String, Actor>> {
        let resolved: Vec<(Value, ResolvedHuman)> = match &self.blueprint.actor_resolver_many {
            Some(many) => {
                let mut by_id = many(user_ids.clone()).await?;
                user_ids
                    .into_iter()
                    .filter_map(|user_id| by_id.remove(&human_actor_id(&user_id)).map(|human| (user_id, human)))
                    .collect()
            }
            None => {
                let Some(resolver) = self.blueprint.actor_resolver.as_ref() else {
                    return Ok(std::collections::HashMap::new());
                };
                let mut out = Vec::new();
                for user_id in user_ids {
                    if let Some(human) = resolver(user_id.clone()).await? {
                        out.push((user_id, human));
                    }
                }
                out
            }
        };
        Ok(resolved
            .into_iter()
            .filter_map(|(user_id, human)| {
                let id = human_actor_id(&user_id);
                // Claims over the limits refuse the user.
                let claims = valid_claims(&id, human.claims)?;
                let actor = Actor {
                    id: id.clone(),
                    kind: ActorKind::Human,
                    roles: human.roles,
                    token_id: None,
                    on_behalf_of: None,
                    access_mode: crate::AccessMode::from_read_only(human.read_only),
                    claims,
                };
                Some((id, actor))
            })
            .collect())
    }

    /// How many queued or running runs one requester may have at once.
    pub fn max_active_runs(&self) -> u32 {
        self.blueprint.max_active_runs
    }

    /// The agents' notification opt-in, if the panel has one.
    pub fn agent_notifications(&self) -> Option<&notify::AgentNotifications> {
        self.blueprint.agent_notifications.as_ref()
    }

    /// The sidebar links, in declaration order.
    pub fn nav(&self) -> &[link::NavLink] {
        &self.blueprint.nav
    }

    /// The logo URL, if set.
    pub fn logo(&self) -> Option<&str> {
        self.blueprint.logo.as_deref()
    }

    /// The banner's provider, when set.
    pub(crate) fn banner(&self) -> Option<&banner::BannerFn> {
        self.blueprint.banner.as_ref()
    }

    /// The app's stylesheets, in order.
    pub fn stylesheets(&self) -> &[String] {
        &self.blueprint.stylesheets
    }

    /// The panel's extensions, in registration order.
    pub fn extensions(&self) -> &[extension::Extension] {
        &self.blueprint.extensions
    }

    /// Extension `id` on this panel.
    pub fn extension(&self, id: &str) -> Option<&extension::Extension> {
        self.blueprint.extensions.iter().find(|extension| extension.id == id)
    }

    /// The brand colour, if set.
    pub fn accent(&self) -> Option<&str> {
        self.blueprint.accent.as_deref()
    }

    /// The panel's clock.
    pub fn timezone(&self) -> &jiff::tz::TimeZone {
        &self.blueprint.timezone
    }

    /// The clock's IANA name (`UTC` by default; boot refuses a zone without one).
    pub fn timezone_name(&self) -> &str {
        self.blueprint.timezone.iana_name().unwrap_or("UTC")
    }

    /// The environment label and whether it warns, if set.
    pub fn environment(&self) -> Option<(&str, bool)> {
        self.blueprint
            .environment
            .as_ref()
            .map(|(label, warning)| (label.trim(), *warning))
    }

    /// Display names of session users, keyed by actor ID; `None` without a resolver.
    pub(crate) async fn human_names(
        &self,
        user_ids: Vec<Value>,
    ) -> Option<laravel::Result<std::collections::HashMap<String, String>>> {
        let resolver = self.blueprint.actor_names.as_ref()?;
        Some(resolver(user_ids).await)
    }

    /// The app's `on_approval` hook.
    pub(crate) fn approval_hook(&self) -> Option<ApprovalHook> {
        self.blueprint.approval_hook.clone()
    }

    /// How long a confirmation request waits, in seconds.
    pub(crate) fn personal_tokens(&self) -> Option<&security::tokens::PersonalTokens> {
        self.blueprint.personal_tokens.as_ref()
    }

    /// The OAuth configuration, when the panel offers it.
    pub(crate) fn oauth(&self) -> Option<&oauth::OAuth> {
        self.blueprint.oauth.as_ref()
    }

    pub(crate) fn confirmation_ttl_seconds(&self) -> u64 {
        self.blueprint.confirmation_ttl
    }

    /// Whether requesters may approve their own requests.
    pub fn allows_self_approval(&self) -> bool {
        self.blueprint.allow_self_approval
    }

    /// Whether `actor` holds an admin role.
    pub fn is_admin(&self, actor: &Actor) -> bool {
        actor.has_any_role(&self.blueprint.admin_roles)
    }

    /// Where `ctx`'s actor stands in the panel's tenancy (`Off` without one).
    pub fn tenant_of(&self, ctx: &AdminContext) -> tenancy::ActorTenant {
        match self.blueprint.settled.as_ref() {
            Some(settled) => settled.of(ctx),
            None if ctx.is_kernel() => tenancy::ActorTenant::Kernel,
            None => tenancy::ActorTenant::Off,
        }
    }

    /// The settled tenancy (`None`: off).
    pub(crate) fn settled_tenancy(&self) -> Option<&Arc<tenancy::Settled>> {
        self.blueprint.settled.as_ref()
    }

    /// [`tenant_of`](Self::tenant_of) for an actor outside a context.
    pub fn tenant_of_actor(&self, actor: &Actor) -> tenancy::ActorTenant {
        self.blueprint
            .settled
            .as_ref()
            .map_or(tenancy::ActorTenant::Off, |settled| settled.of_actor(actor))
    }

    /// The registered resources, in registration order.
    pub fn resources(&self) -> &[Arc<dyn ErasedResource>] {
        &self.blueprint.resources
    }

    /// The registered widgets, in registration order.
    pub fn widgets(&self) -> &[Arc<dyn widget::Widget>] {
        &self.blueprint.widgets
    }

    /// A resource by slug (a page's action owner `page.{id}` too).
    pub fn resource(&self, slug: &str) -> Option<&Arc<dyn ErasedResource>> {
        self.blueprint
            .resources
            .iter()
            .chain(&self.blueprint.page_owners)
            .find(|res| res.slug() == slug)
    }

    /// The pages' action owners.
    pub(crate) fn page_owners(&self) -> &[Arc<dyn ErasedResource>] {
        &self.blueprint.page_owners
    }

    /// The application container.
    pub const fn container(&self) -> &Container {
        &self.container
    }

    /// Builds a context for `actor` on `surface`.
    pub fn context(&self, actor: Actor, surface: Surface, trace_id: impl Into<String>) -> AdminContext {
        AdminContext::new(actor, surface, self.container.clone(), trace_id)
            .in_panel(&self.blueprint.id)
            .on_clock(&self.blueprint.timezone)
            .with_tenancy(self.blueprint.settled.clone())
            .with_languages(self.languages())
    }

    /// [`context`](Self::context) for a stored requester (a queued run, an approved request), in
    /// the language its request had: `en` when none was stored or it is no longer
    /// registered.
    pub(crate) fn stored_context(
        &self,
        actor: Actor,
        surface: Surface,
        trace_id: impl Into<String>,
        locale: Option<&str>,
    ) -> AdminContext {
        let ctx = self.context(actor, surface, trace_id);
        let languages = self.languages();
        match locale.and_then(|locale| languages.known(locale)) {
            Some(locale) => ctx.with_locale(locale),
            None => ctx,
        }
    }

    /// Resolves a session user into a human actor through the `actor_resolver`
    /// (`401` without a resolver or when it refuses the user).
    pub async fn resolve_human(&self, user_id: Value) -> BackroomResult<Actor> {
        Ok(self.resolve_session(user_id).await?.0)
    }

    /// [`resolve_human`](Self::resolve_human), with the user's own language when the resolver
    /// returned one.
    pub(crate) async fn resolve_session(&self, user_id: Value) -> BackroomResult<(Actor, Option<String>)> {
        let resolver = self
            .blueprint
            .actor_resolver
            .as_ref()
            .ok_or(BackroomError::Unauthenticated)?;
        let resolved = resolver(user_id.clone()).await?.ok_or(BackroomError::Unauthenticated)?;
        let id = human_actor_id(&user_id);
        // Claims over the limits refuse the user.
        let claims = valid_claims(&id, resolved.claims).ok_or(BackroomError::Unauthenticated)?;
        let actor = Actor {
            id,
            kind: ActorKind::Human,
            roles: resolved.roles,
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::from_read_only(resolved.read_only),
            claims,
        };
        Ok((actor, resolved.locale))
    }

    /// The panel's languages, or why they don't boot (`backroom:lang:check`).
    pub(crate) fn language_sources(&self) -> std::result::Result<&i18n::catalog::Languages, String> {
        self.languages.as_deref().map_err(|problems| problems.join("; "))
    }

    /// Where the panel's translations come from.
    pub(crate) fn translation_sources<'a>(&'a self, directory: &'a std::path::Path) -> i18n::files::Sources<'a> {
        i18n::files::Sources {
            embedded: &self.blueprint.translations,
            directory,
            debug: laravel::config().app.debug,
        }
    }

    /// The panel's languages (English only when a language file is broken; boot reports it).
    pub fn languages(&self) -> Arc<i18n::catalog::Languages> {
        self.languages.as_ref().map_or_else(|_| Arc::default(), Arc::clone)
    }

    /// The locale of a person on the web surface. The app's per-user value is read only
    /// when a language is registered and the cookie doesn't already name one.
    pub(crate) async fn web_locale(
        &self,
        request: &laravel::http::Request,
        user_id: &Value,
        resolved: Option<String>,
    ) -> String {
        let languages = self.languages();
        if languages.only_english() {
            return "en".to_owned();
        }
        let cookie = request.cookie(i18n::locale::COOKIE);
        let chosen = cookie.as_deref().and_then(|locale| languages.known(locale));
        let user = match (chosen, resolved, &self.blueprint.locale_resolver) {
            (Some(_), _, _) => None,
            (None, Some(locale), _) => Some(locale),
            (None, None, Some(resolver)) => match resolver(user_id.clone()).await {
                Ok(locale) => locale,
                Err(error) => {
                    tracing::warn!(error = %error, "backroom: the locale resolver failed; using the browser's language");
                    None
                }
            },
            (None, None, None) => None,
        };
        i18n::locale::resolve(&languages, chosen, user.as_deref(), request.header("accept-language"))
    }
}
