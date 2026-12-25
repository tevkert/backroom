//! The panel builder: `BackroomPanel::new` and the methods that configure a panel.

use crate::*;

impl BackroomPanel {
    /// A new panel named `name`, mounted at `/admin`, with no admin roles (fail-closed).
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            blueprint: Blueprint {
                id: panels::DEFAULT_ID.to_owned(),
                brand: name.clone(),
                name,
                web_path: Some("/admin".to_owned()),
                api: panels::Mount::Default,
                mcp: panels::Mount::Default,
                mounts: None,
                logout_path: None,
                admin_roles: Vec::new(),
                actor_resolver: None,
                approval_hook: None,
                actor_resolver_many: None,
                actor_names: None,
                logo: None,
                accent: None,
                stylesheets: Vec::new(),
                extensions: Vec::new(),
                banner: None,
                timezone: jiff::tz::TimeZone::UTC,
                environment: None,
                allow_self_approval: false,
                agent_panel_links: false,
                confirmation_ttl: 3600,
                personal_tokens: None,
                guardrails: None,
                #[cfg(feature = "ai")]
                assistant: None,
                oauth: None,
                max_active_runs: 20,
                agent_notifications: None,
                nav: Vec::new(),
                menu_order: Vec::new(),
                dashboard_title: None,
                default_policy: None,
                navigation: navigation::NavStyle::Sidebar,
                resources: Vec::new(),
                page_owners: Vec::new(),
                widgets: Vec::new(),
                dashboard: None,
                discover: Vec::new(),
                discovered: true,
                config_problems: Vec::new(),
                uploads: files::Uploads::default(),
                explore: explore::Explore::default(),
                pages: Vec::new(),
                languages: Vec::new(),
                translations: Vec::new(),
                default_locale: None,
                locale_resolver: None,
                impersonation: None,
                view_as_from: None,
                tenancy: None,
                settled: None,
            },
        }
    }

    /// The brand shown in the SPA.
    #[must_use]
    pub fn brand(mut self, brand: impl Into<String>) -> Self {
        self.blueprint.brand = brand.into();
        self
    }

    /// These navigation groups come first in the sidebar, in this order; the others
    /// follow in their usual order. Each must be the group of a resource, page or nav link, once.
    #[must_use]
    pub fn menu_order<S: Into<String>>(mut self, groups: impl IntoIterator<Item = S>) -> Self {
        self.blueprint.menu_order = groups.into_iter().map(Into::into).collect();
        self
    }

    /// The home dashboard's heading, navigation label, breadcrumb, and command-palette label
    /// (1–40 non-blank characters after trimming; defaults to the locale's "Dashboard"). Like
    /// the brand, it goes through the panel's language catalogs.
    #[must_use]
    pub fn dashboard_title(mut self, title: impl Into<String>) -> Self {
        self.blueprint.dashboard_title = Some(title.into());
        self
    }

    /// The policy of every model resource (a resource file or a `#[derive(Admin)]` model) that
    /// doesn't write `fn policy()`, instead of [`Policy::admins`](policy::Policy::admins).
    /// A resource that writes `fn policy()` keeps its own, even `Policy::admins()` or
    /// `Policy::deny_all()`, so a sensitive resource can stay admin-only on a panel whose default
    /// lets other roles read. Hand-written `Resource` impls decide in `access` and are unaffected.
    ///
    /// ```ignore
    /// BackroomPanel::new("Shop")
    ///     .admin_roles(["admin"])
    ///     .default_policy(Policy::admins().allow(["viewer"], Ops::READ))
    /// ```
    ///
    /// Each resource checks the rules it inherits as its own (a scope's columns must be its
    /// fields).
    #[must_use]
    pub fn default_policy(mut self, policy: policy::Policy<()>) -> Self {
        self.blueprint.default_policy = Some(policy);
        self
    }

    /// Where the navigation goes: the sidebar (the default) or a bar across the top
    /// ([`NavStyle::TopBar`]), where a group of two or more entries becomes a menu. The mobile
    /// drawer is the same in both.
    #[must_use]
    pub fn navigation(mut self, style: navigation::NavStyle) -> Self {
        self.blueprint.navigation = style;
        self
    }

    /// The logo shown beside the brand: a path on this host or an `https` URL.
    #[must_use]
    pub fn logo(mut self, url: impl Into<String>) -> Self {
        self.blueprint.logo = Some(url.into());
        self
    }

    /// The brand colour, `#rgb` or `#rrggbb`.
    #[must_use]
    pub fn accent(mut self, color: impl Into<String>) -> Self {
        self.blueprint.accent = Some(color.into());
        self
    }

    /// A stylesheet the shell loads after backroom's own (repeatable, at most 4): a path on
    /// this host or an `https` URL. It may set the documented custom properties on `:root` and
    /// `.dark` (`--brand`, `--sidebar`, `--font-sans`, …), and it wins over [`accent`](Self::accent).
    #[must_use]
    pub fn stylesheet(mut self, url: impl Into<String>) -> Self {
        self.blueprint.stylesheets.push(url.into());
        self
    }

    /// An [`Extension`]: the app's Custom Elements, loaded on every page of this panel
    /// and used by fields, action inputs, widgets and pages through `.element(tag)` (repeatable).
    #[must_use]
    pub fn extension(mut self, extension: extension::Extension) -> Self {
        self.blueprint.extensions.push(extension);
        self
    }

    /// A banner at the top of every page, from `provider` (an `async fn(&AdminContext) ->
    /// backroom::Result<Option<Banner>>`), run on each `GET {apiBase}/banner` with a 2-second bound.
    /// It is served apart from `/schema`, so a new banner never resets the SPA's cache or forms.
    #[must_use]
    pub fn banner<P>(mut self, provider: P) -> Self
    where
        P: for<'a> banner::BannerProvider<'a>,
    {
        self.blueprint.banner = Some(banner::erase(provider));
        self
    }

    /// The panel's clock. "Today", date presets, period bounds and every date bucket
    /// follow it (UTC by default). It needs an IANA name, such as `Europe/Amsterdam`.
    #[must_use]
    pub fn timezone(mut self, tz: jiff::tz::TimeZone) -> Self {
        self.blueprint.timezone = tz;
        self
    }

    /// A neutral environment label under the brand, such as `staging` (1–24 characters).
    #[must_use]
    pub fn environment(mut self, label: impl Into<String>) -> Self {
        self.blueprint.environment = Some((label.into(), false));
        self
    }

    /// An environment label in warning tone, such as `production` (1–24 characters).
    #[must_use]
    pub fn environment_warning(mut self, label: impl Into<String>) -> Self {
        self.blueprint.environment = Some((label.into(), true));
        self
    }

    /// Whether MCP and `Toolset` replies to an agent or a service that acts for no person carry
    /// a link into the panel (`panel_url`) as well (default `false`). People, and agents acting
    /// for a person, always get one: someone reads it. The link never carries a token; the panel
    /// signs its reader in and shows only what that reader may see.
    #[must_use]
    pub const fn agent_panel_links(mut self, on: bool) -> Self {
        self.blueprint.agent_panel_links = on;
        self
    }

    /// The SPA mount path (default `/admin`). The last of `.web_path(..)` and
    /// [`no_web`](Self::no_web) wins.
    #[must_use]
    pub fn web_path(mut self, path: impl Into<String>) -> Self {
        // The same normalization as the mounts, so `PanelRuntime::web_path` matches them.
        self.blueprint.web_path = Some(panels::normalize(&path.into()));
        self
    }

    /// No browser mount: no SPA, session API, session uploads, catalogs or extension files.
    /// The Bearer API, MCP and in-process access keep their own settings. `.web_path(..)` turns
    /// the browser mount back on; the last of the two calls wins.
    ///
    /// Replies leave out links that would open this panel in a browser, and a request that
    /// needs its owner's confirmation is refused, since nobody can sign in here to give it.
    /// `.oauth(..)`, `.personal_tokens(..)`, `.impersonation(..)` and view-as need a web path
    /// and fail boot without one.
    #[must_use]
    pub fn no_web(mut self) -> Self {
        self.blueprint.web_path = None;
        self
    }

    /// The panel's id (default `main`), `[a-z][a-z0-9_-]{0,63}`. Storage records it and
    /// `--panel` names it: keep an upgraded panel's `main`, and never reuse an id for another panel.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.blueprint.id = id.into();
        self
    }

    /// The Bearer API's mount, under `/api/` (`main` defaults to `/api/admin/v2`; other
    /// panels have none until they call this).
    #[must_use]
    pub fn api(mut self, path: impl Into<String>) -> Self {
        self.blueprint.api = panels::Mount::At(path.into());
        self
    }

    /// No Bearer API.
    #[must_use]
    pub fn no_api(mut self) -> Self {
        self.blueprint.api = panels::Mount::Off;
        self
    }

    /// The MCP endpoint's mount, under `/api/` (`main` defaults to `/api/admin/mcp`;
    /// other panels have none until they call this). Download grants live beside it, at
    /// `{parent}/files/{secret}`.
    #[must_use]
    pub fn mcp(mut self, path: impl Into<String>) -> Self {
        self.blueprint.mcp = panels::Mount::At(path.into());
        self
    }

    /// No MCP endpoint.
    #[must_use]
    pub fn no_mcp(mut self) -> Self {
        self.blueprint.mcp = panels::Mount::Off;
        self
    }

    /// The application's sign-out endpoint (a `POST` route in the `web` group). The SPA's account
    /// menu shows "Sign out" only when this is set.
    #[must_use]
    pub fn logout_path(mut self, path: impl Into<String>) -> Self {
        self.blueprint.logout_path = Some(path.into());
        self
    }

    /// Roles that administer the panel (tokens, audit, approvals). Empty means nobody does.
    #[must_use]
    pub fn admin_roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.blueprint.admin_roles = roles.into_iter().map(Into::into).collect();
        self
    }

    /// Lets a requester approve their own approval request (default `false`).
    #[must_use]
    pub const fn allow_self_approval(mut self, allow: bool) -> Self {
        self.blueprint.allow_self_approval = allow;
        self
    }

    /// How long an agent's request waits for the person it acts for to confirm it
    /// (default one hour; kept between one minute and seven days).
    #[must_use]
    pub fn confirmation_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.blueprint.confirmation_ttl = ttl.as_secs().clamp(60, 7 * 86_400);
        self
    }

    /// Lets a person who isn't a token admin mint delegated tokens for their own agents,
    /// from their own browser session, under these caps. Off by default.
    ///
    /// ```ignore
    /// BackroomPanel::new("main").personal_tokens(|p| p.roles(["editor"]).max_mode(AccessMode::Standard));
    /// ```
    #[must_use]
    pub fn personal_tokens(
        mut self,
        configure: impl FnOnce(security::tokens::PersonalTokens) -> security::tokens::PersonalTokens,
    ) -> Self {
        self.blueprint.personal_tokens = Some(configure(security::tokens::PersonalTokens::default()));
        self
    }

    /// Agent guardrails: rolling budgets on what one agent token may change, and the circuit
    /// breaker that freezes it to read-only when one runs out. Off by default; per-action budgets
    /// (`#[backroom::action(budget = "10/hour")]`) work without it.
    ///
    /// ```ignore
    /// BackroomPanel::new("main").guardrails(|g| g.mutations_per_hour(100).targets_per_hour(500));
    /// ```
    #[must_use]
    pub fn guardrails(mut self, configure: impl FnOnce(guardrails::Guardrails) -> guardrails::Guardrails) -> Self {
        self.blueprint.guardrails = Some(configure(guardrails::Guardrails::default()));
        self
    }

    /// An assistant in the panel: a drawer where a person asks an AI model for work, which acts as
    /// an agent of theirs, with a token of its own and never more than they may do. Off by default;
    /// needs [`guardrails`](Self::guardrails). The provider reads what the agent reads.
    ///
    /// ```ignore
    /// BackroomPanel::new("main")
    ///     .guardrails(|g| g.mutations_per_hour(50))
    ///     .assistant(|a| a.roles(["editor"]).instructions("You help the staff review articles."));
    /// ```
    #[cfg(feature = "ai")]
    #[must_use]
    pub fn assistant(mut self, configure: impl FnOnce(assistant::Assistant) -> assistant::Assistant) -> Self {
        self.blueprint.assistant = Some(configure(assistant::Assistant::default()));
        self
    }

    /// An OAuth 2.1 authorization server for browser login (the CLI) and MCP clients: a
    /// consent page in the person's session, PKCE codes exchanged for delegated tokens, client
    /// registration and discovery documents. Off by default; needs an absolute `APP_URL`.
    ///
    /// ```ignore
    /// BackroomPanel::new("main").oauth(|o| o.max_mode(AccessMode::Standard).redirect_uris(["https://claude.ai/api/mcp/auth_callback"]));
    /// ```
    #[must_use]
    pub fn oauth(mut self, configure: impl FnOnce(oauth::OAuth) -> oauth::OAuth) -> Self {
        self.blueprint.oauth = Some(configure(oauth::OAuth::default()));
        self
    }

    /// How many queued or running runs one requester may have at once (default 20; at least 1).
    /// A request over it answers `429 too_many_runs`.
    #[must_use]
    pub fn max_active_runs(mut self, n: u32) -> Self {
        self.blueprint.max_active_runs = n.max(1);
        self
    }

    /// Lets agents and services send notices: tokens holding a `from` role get the MCP
    /// `notify` tool and `POST /notifications`, may address the `to` roles only, and send at most
    /// `per_hour` notices per clock hour. Off by default.
    ///
    /// ```no_run
    /// # use backroom::BackroomPanel;
    /// BackroomPanel::new("admin").agent_notifications(|n| n.from(["moderator"]).to(["admin", "ops"]).per_hour(20));
    /// ```
    #[must_use]
    pub fn agent_notifications(
        mut self,
        configure: impl FnOnce(notify::AgentNotifications) -> notify::AgentNotifications,
    ) -> Self {
        self.blueprint.agent_notifications = Some(configure(notify::AgentNotifications::default()));
        self
    }

    /// Adds a sidebar link for people: an external URL, a host-app path, or a filtered
    /// list, shown in its group after the group's resources. Agents and services get none.
    /// Checked at boot: safe URLs, labels of 1 to 40 characters, known icons, and list links that
    /// name one registered resource with a conjunction of comparisons.
    ///
    /// ```no_run
    /// # use backroom::{BackroomPanel, NavLink};
    /// BackroomPanel::new("admin").nav(NavLink::external("backroom docs", "https://docs.rs/backroom").icon("book-open"));
    /// ```
    #[must_use]
    pub fn nav(mut self, link: link::NavLink) -> Self {
        self.blueprint.nav.push(link);
        self
    }

    /// Whether an actor resolver is registered (test support).
    #[doc(hidden)]
    pub const fn has_actor_resolver(&self) -> bool {
        self.blueprint.actor_resolver.is_some()
    }

    /// Runs `hook` after each approval event commits: a request, and each way a request ends
    /// (see [`ApprovalEventKind`]). It runs on its own task, with the
    /// application's context; its error and its panic are logged and never fail the request. Best
    /// effort: an event is lost if the process stops between the commit and the hook.
    ///
    /// ```no_run
    /// # fn example(panel: backroom::BackroomPanel) -> backroom::BackroomPanel {
    /// panel.on_approval(|event: backroom::ApprovalEvent| async move {
    ///     tracing::info!(approval = %event.approval_id, kind = ?event.kind, "approval event");
    ///     Ok(())
    /// })
    /// # }
    /// ```
    #[must_use]
    pub fn on_approval<F, Fut>(mut self, hook: F) -> Self
    where
        F: Fn(ApprovalEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        self.blueprint.approval_hook = Some(Arc::new(move |event| Box::pin(hook(event))));
        self
    }

    /// Maps the session's user ID (from `laravel::auth::user_id`) to panel roles. Returning
    /// `None` refuses the user. Without a resolver, session access is refused (fail-closed).
    #[must_use]
    pub fn actor_resolver<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<Option<ResolvedHuman>>> + Send + 'static,
    {
        self.blueprint.actor_resolver = Some(Arc::new(move |user_id| Box::pin(resolver(user_id))));
        self.blueprint.actor_resolver_many = None;
        self
    }

    /// Lets allowed admins view the panel as another person, read-only by default:
    /// `.impersonation::<User>(|i| i.auth_key(User::id).roles(["admin"]))`. The person's records
    /// are `User`'s resource; boot fails without one, without `auth_key`, or without a session
    /// guard for `User`.
    #[must_use]
    pub fn impersonation<U>(
        mut self,
        configure: impl FnOnce(impersonation::Impersonation<U>) -> impersonation::Impersonation<U>,
    ) -> Self
    where
        U: laravel::auth::Authenticatable + laravel::model::Model,
    {
        self.blueprint.impersonation = Some(configure(impersonation::Impersonation::new()).erase());
        self
    }

    /// Lets the impersonators of the panels `ids` view this panel as one of its people,
    /// read-only: `.view_as_from::<User>(["main"])`. `U` is the session guard's user model, the
    /// one their `impersonation::<U>` names; each source lists this panel in `target_panels`.
    #[must_use]
    pub fn view_as_from<U>(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self
    where
        U: laravel::auth::Authenticatable + laravel::model::Model,
    {
        self.blueprint.view_as_from = Some(impersonation::ViewAsFrom {
            user: impersonation::UserModel::of::<U>(),
            sources: ids.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// Display names for session users: given their user IDs (as the actor resolver receives
    /// them), returns names keyed by their actor ID (`human_actor_id`). Missing IDs show as IDs.
    #[must_use]
    pub fn actor_names<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Vec<Value>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<std::collections::HashMap<String, String>>> + Send + 'static,
    {
        self.blueprint.actor_names = Some(Arc::new(move |user_ids| Box::pin(resolver(user_ids))));
        self
    }

    /// Display names from `column` of the session user's model, such as `User::name` (a `String`
    /// or `Option<String>`), in one query per response.
    #[must_use]
    pub fn names_from<M, T>(self, column: laravel::model::Column<M, T>) -> Self
    where
        M: laravel::model::Model,
        T: roles::IntoName + 'static,
    {
        self.actor_names(move |user_ids| roles::names(user_ids, column))
    }

    /// Registers every `#[derive(Admin)]` model and resource file of the crate `crate_name`
    /// (pass `env!("CARGO_CRATE_NAME")`). Resolved at boot: a resource file replaces its model's
    /// zero-config resource, and an explicitly registered resource wins a slug collision.
    ///
    /// A module path (`module_path!()`, such as `my_app::admin`) in place of the crate name
    /// registers only the models and resource files of that module and the modules below it: the
    /// backroom crate's integration tests share one binary, and each test module discovers only
    /// its own.
    #[must_use]
    pub fn discover(mut self, crate_name: impl Into<String>) -> Self {
        self.blueprint.discover.push(crate_name.into());
        self
    }

    /// Resolves panel roles from `column` of the session user's model, such as `User::role`
    /// (a `String`, `Option<String>`, `Vec<String>`, or `Json<Vec<String>>`). An unknown user or
    /// an empty role list gets no panel access.
    #[must_use]
    pub fn roles_from<M, T>(self, column: laravel::model::Column<M, T>) -> Self
    where
        M: laravel::model::Model,
        T: roles::IntoRoles + 'static,
    {
        let mut panel = self.actor_resolver(move |user_id| roles::resolve(user_id, column, T::roles));
        panel.blueprint.actor_resolver_many = Some(Arc::new(move |user_ids| {
            Box::pin(roles::resolve_many(user_ids, column, T::roles))
        }));
        panel
    }

    /// Like [`roles_from`](Self::roles_from) for an enum column: the variant's serialized string
    /// is the role.
    #[must_use]
    pub fn roles_from_enum<M, T>(self, column: laravel::model::Column<M, T>) -> Self
    where
        M: laravel::model::Model,
        T: serde::Serialize + 'static,
    {
        let mut panel =
            self.actor_resolver(move |user_id| roles::resolve(user_id, column, roles::serialized_roles::<T>));
        panel.blueprint.actor_resolver_many = Some(Arc::new(move |user_ids| {
            Box::pin(roles::resolve_many(user_ids, column, roles::serialized_roles::<T>))
        }));
        panel
    }

    /// Offers the panel in a language, named as Laravel names its file: `"ru"` for `lang/ru.json`,
    /// `"pt_BR"` for `lang/pt_BR.json`. Repeatable. English is built in.
    ///
    /// The file is Laravel's own, read when the app starts: the app's texts by their English, and
    /// the panel's under `backroom.*`, which `backroom:lang:export` adds. backroom ships the panel's
    /// Russian, which the file may reword. Boot fails when a language has no translations at all.
    #[must_use]
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.blueprint.languages.push(language.into());
        self
    }

    /// Reads language files embedded in the binary too, as in
    /// `.translations(laravel::embed!("lang"))`, for an app deployed without its `lang` directory.
    /// Repeatable: a later directory's text wins, and the app's `lang` directory wins over them.
    /// Laravel needs the same directory for the app's own texts: register it with
    /// `Registrar::translations`.
    #[must_use]
    pub fn translations(mut self, translations: laravel::embed::Embedded) -> Self {
        self.blueprint.translations.push(translations);
        self
    }

    /// The language people see when nothing else decides: one the panel offers, or `en`. Without
    /// it, `APP_LOCALE` when the panel offers that language, else `en`.
    #[must_use]
    pub fn default_locale(mut self, locale: impl Into<String>) -> Self {
        self.blueprint.default_locale = Some(locale.into());
        self
    }

    /// The session user's language from `column` of their model, such as `User::locale` (an
    /// `Option<String>`), read only when a language is registered and the viewer hasn't chosen one
    #[must_use]
    pub fn locale_from<M>(self, column: laravel::model::Column<M, Option<String>>) -> Self
    where
        M: laravel::model::Model,
    {
        self.locale_resolver(move |user_id| roles::locale(user_id, column))
    }

    /// The session user's language from a custom store: given the user ID, a locale or `None`.
    /// A `locale` the `actor_resolver` returns wins over this.
    #[must_use]
    pub fn locale_resolver<F, Fut>(mut self, resolver: F) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<Option<String>>> + Send + 'static,
    {
        self.blueprint.locale_resolver = Some(Arc::new(move |user_id| Box::pin(resolver(user_id))));
        self
    }

    /// Registers a page: its own boards, header actions and record sections, in the
    /// sidebar and ⌘K. Boot checks it.
    #[must_use]
    pub fn page(mut self, page: pages::Page) -> Self {
        self.blueprint.pages.push(page);
        self
    }

    /// Registers a dashboard widget.
    ///
    /// # Panics
    ///
    /// Panics when another widget already uses the ID.
    #[must_use]
    #[track_caller]
    pub fn widget<W: widget::Widget>(mut self, widget: W) -> Self {
        assert!(
            self.blueprint
                .widgets
                .iter()
                .all(|existing| existing.id() != widget.id()),
            "backroom: duplicate widget id `{}`",
            widget.id()
        );
        self.blueprint.widgets.push(Arc::new(widget));
        self
    }

    /// Orders the dashboard and overrides item sizes; optional. Widgets placed with
    /// `d.widget(..)` are registered by it. Problems (an item placed twice, a widget already
    /// registered with [`widget`](Self::widget), `.span` before any item, an unplaced item without
    /// `.rest()`) are reported at boot, naming the item.
    ///
    /// ```ignore
    /// .dashboard(|d| d.columns(4).governance().metric::<Order>("revenue").span(2).widget(widgets::health).rest())
    /// ```
    #[must_use]
    pub fn dashboard(mut self, build: impl FnOnce(layout::DashboardBuilder) -> layout::DashboardBuilder) -> Self {
        let mut builder = build(layout::DashboardBuilder::default());
        for widget in std::mem::take(&mut builder.widgets) {
            if self
                .blueprint
                .widgets
                .iter()
                .any(|existing| existing.id() == widget.id())
            {
                self.blueprint.config_problems.push(boot::BootProblem::new(
                    Vec::new(),
                    boot::codes::BUILDER,
                    format!(
                        "dashboard: widget `{}` is already registered with `.widget(..)`; place it with `d.widget(..)` only",
                        widget.id()
                    ),
                ));
                continue;
            }
            self.blueprint.widgets.push(widget);
        }
        if self.blueprint.dashboard.is_some() {
            self.blueprint.config_problems.push(boot::BootProblem::new(
                Vec::new(),
                boot::codes::BUILDER,
                "`.dashboard(..)` is called twice",
            ));
        }
        self.blueprint.dashboard = Some(builder);
        self
    }

    /// Mandatory panel tenancy: `.tenancy(Tenancy::claim("team_id").exempt(["platform"]))`.
    /// Every resource then declares `o.tenant(column)` or `o.global()`, and the kernel binds every
    /// actor without an exempt role to the tenant its claim names.
    #[must_use]
    pub fn tenancy(mut self, tenancy: tenancy::Tenancy) -> Self {
        if self.blueprint.tenancy.is_some() {
            self.blueprint.config_problems.push(boot::BootProblem::new(
                Vec::new(),
                boot::codes::BUILDER,
                "`.tenancy(..)` is called twice",
            ));
        }
        self.blueprint.tenancy = Some(tenancy);
        self
    }

    /// Registers a resource.
    ///
    /// # Panics
    ///
    /// Panics when another resource already uses the slug, or one that differs from it only in
    /// case.
    #[must_use]
    #[track_caller]
    pub fn resource<R: Resource>(mut self, resource: R) -> Self {
        let erased = resource::erase(resource);
        assert!(
            self.blueprint.resources.iter().all(|res| res.slug() != erased.slug()),
            "backroom: duplicate resource slug `{}`",
            erased.slug()
        );
        // The stored slug columns compare with `=`, which a case-insensitive collation
        // answers for `orders` and `Orders` alike.
        if let Some(other) = self
            .blueprint
            .resources
            .iter()
            .find(|res| res.slug().eq_ignore_ascii_case(erased.slug()))
        {
            panic!(
                "backroom: resource slugs `{}` and `{}` differ only in case",
                other.slug(),
                erased.slug()
            );
        }
        self.blueprint.resources.push(erased);
        self
    }

    /// The panel's upload settings (every knob optional):
    /// `.uploads(|u| u.disk("local").per_hour(2 * GiB).private_remote("media"))`.
    #[must_use]
    pub fn uploads(mut self, configure: impl FnOnce(files::Uploads) -> files::Uploads) -> Self {
        self.blueprint.uploads = configure(self.blueprint.uploads.clone());
        self
    }

    /// The panel's Explore limits (every knob optional):
    /// `.explore(|e| e.per_hour(1000, 60).concurrent(4))`.
    #[must_use]
    pub fn explore(mut self, configure: impl FnOnce(explore::Explore) -> explore::Explore) -> Self {
        self.blueprint.explore = configure(self.blueprint.explore.clone());
        self
    }
}
