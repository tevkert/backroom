//! The checks of one panel's configuration at boot: schemas, lists, actions and tool names.

use super::*;

/// Each name that `sorted` holds more than once, once.
fn repeated<'a>(sorted: &[&'a str]) -> Vec<&'a str> {
    let mut twice: Vec<&str> = sorted
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    twice.dedup();
    twice
}

impl PanelRuntime {
    /// Why an action's `max_targets` can't be honoured, if it can't: outside 1 to 1,000,
    /// or above 100 on an action that isn't queued, doesn't act on records, or whose store can't
    /// select keys (`list_keys`). The macro refuses the first three at compile time; this covers
    /// hand-written `Action::max_targets`.
    fn max_targets_problem(res: &dyn ErasedResource, action: &dyn ErasedAction) -> Option<String> {
        let max = action.max_targets();
        if !(1..=approvals::MAX_MATCHING).contains(&max) {
            return Some(format!("max_targets is 1 to 1,000, not {max}"));
        }
        if max <= approvals::MAX_TARGETS {
            return None;
        }
        if action.target() != action::ActionTarget::Records {
            return Some("max_targets above 100 is for actions on records (`Targets<M>`)".to_owned());
        }
        if action.queue().is_none() || action.builtin().is_some() {
            return Some(
                "above 100 targets an action runs on all matching records in the background: make it queued".to_owned(),
            );
        }
        if !res.store().capabilities().list_keys {
            return Some(
                "max_targets above 100 needs a store that selects keys (StoreCapabilities::list_keys)".to_owned(),
            );
        }
        None
    }

    /// Why a queued action can't run as declared, if it can't: a timeout or start
    /// window out of range, a built-in, a store on a named connection, a mutating or destructive
    /// action on a custom store (its writes can't be fenced), or a queue connection that is
    /// unknown or discards jobs.
    fn queue_problem(&self, res: &dyn ErasedResource, action: &dyn ErasedAction) -> Option<String> {
        let spec = action.queue()?;
        if let Some(problem) = spec.problem() {
            return Some(problem);
        }
        if action.builtin().is_some() {
            return Some("built-in actions can't be queued".to_owned());
        }
        let store = res.store();
        if matches!(store.db_connection(), Some(Some(_))) {
            return Some(
                "a queued action's model must use the default database connection (the run fences its \
                 writes in one transaction with the run row)"
                    .to_owned(),
            );
        }
        if store.model_type().is_none() && action.side_effect() != SideEffect::ReadOnly {
            return Some(
                "a queued action that writes needs a model store (a custom store's writes can't be fenced); \
                 make it `read_only` or use a model resource"
                    .to_owned(),
            );
        }
        let queue = &self.container.config().queue;
        let name = spec.connection.unwrap_or(queue.default.as_str());
        match queue.connections.get(name) {
            None => Some(format!("queue connection `{name}` isn't configured")),
            Some(laravel::config::queue::ConnectionConfig::Discard) => Some(format!(
                "queue connection `{name}` discards jobs, so the run would never start"
            )),
            Some(_) => None,
        }
    }

    /// Checks the panel's static configuration and reports every problem it finds: duplicate or
    /// unknown fields, a missing key field, writable stores on a named connection, relations to
    /// unregistered resources or fields, duplicate action names, action inputs outside the Admin
    /// Schema Profile, and the rest of boot's static checks. One problem reads as it always has;
    /// several come as `N configuration problems:` and a numbered line each.
    pub fn validate_schemas(&self) -> BackroomResult<()> {
        let mut problems = Problems::new();
        let panel = PathPart::Panel {
            id: self.blueprint.id.clone(),
            occurrence: None,
        };
        problems.scoped(panel, |problems| self.check_into(problems));
        if problems.is_empty() {
            Ok(())
        } else {
            Err(BackroomError::Config(render_panel(&problems.into_vec())))
        }
    }

    /// The panel's static checks, each problem pushed at the current scope (the caller's panel).
    /// Checks whose input an earlier problem left incomplete are skipped, so one mistake is
    /// reported once.
    pub(crate) fn check_into(&self, problems: &mut Problems) {
        // What the builder, discovery, page owners and tenancy found in `register()`.
        problems.extend(self.blueprint.config_problems.iter().cloned());
        // A malformed catalog fails boot; unknown keys and placeholders are warnings.
        match &self.languages {
            Err(errors) => {
                for error in errors {
                    problems.push_parsed(codes::LANGUAGE, error.as_str());
                }
            }
            Ok(languages) => {
                for catalog in languages.catalogs() {
                    for warning in catalog.warnings() {
                        tracing::warn!(panel = %self.blueprint.name, "backroom: language {warning}");
                    }
                }
            }
        }
        // The extensions themselves.
        let extension_problems = extension::check_all(&self.blueprint.extensions);
        for (_, problem) in &extension_problems {
            problems.push_parsed(codes::EXTENSION, problem.as_str());
        }
        self.settings_into(problems);
        // Without every resource (discovery failed), the checks that read them would report what's
        // missing rather than what's wrong.
        if !self.blueprint.discovered {
            return;
        }
        for problem in relations::check(self) {
            problems.push_parsed(codes::RELATION, problem);
        }
        for link in &self.blueprint.nav {
            if let Some(problem) = link.problem(self) {
                problems.push_parsed(codes::NAV_LINK, problem);
            }
        }
        // Every declared group's key is unique, so keys never depend on the viewer.
        let groups = self
            .resources()
            .iter()
            .filter_map(|res| res.group())
            .chain(self.pages().iter().filter_map(|page| page.group.as_deref()))
            .chain(self.blueprint.nav.iter().filter_map(|link| link.group_name()));
        for clash in navigation::key_clashes(groups) {
            problems.push(codes::NAV_GROUP, clash);
        }
        // A page that doesn't resolve takes its group with it, so `menu_order`
        // waits for the pages.
        if self.pages.is_ok() {
            let menu = &self.blueprint.menu_order;
            for (index, group) in menu.iter().enumerate() {
                if menu[..index].contains(group) {
                    problems.push(codes::MENU_ORDER, format!("`menu_order` names \"{group}\" twice"));
                    continue;
                }
                let known = self.resources().iter().any(|res| res.group() == Some(group.as_str()))
                    || self
                        .pages()
                        .iter()
                        .any(|page| page.group.as_deref() == Some(group.as_str()))
                    || self
                        .blueprint
                        .nav
                        .iter()
                        .any(|link| link.group_name() == Some(group.as_str()));
                if !known {
                    problems.push(
                        codes::MENU_ORDER,
                        format!(
                            "`menu_order` names \"{group}\", which isn't the group of a resource, page or nav link"
                        ),
                    );
                }
            }
        }
        if self.impersonation().is_some() && self.web_path().is_none() {
            problems.push(
                codes::IMPERSONATION,
                ".impersonation(..) needs a web path (an admin starts and stops it in their panel session)",
            );
        } else if let Some(problem) = self.impersonation().and_then(|config| config.problem(self)) {
            problems.push(codes::IMPERSONATION, problem);
        }
        for res in self.resources() {
            self.resource_into(res.as_ref(), problems);
        }
        for widget in self.widgets() {
            if let Some(problem) = widget::invalid(self, widget.as_ref()) {
                problems.push_parsed(codes::WIDGET, format!("widget `{}`: {problem}", widget.id()));
            }
        }
        // Pages, and their widgets by the dashboard's rules.
        match &self.pages {
            Err(errors) => {
                for error in errors {
                    problems.push_parsed(codes::PAGE, error.as_str());
                }
            }
            Ok(pages) => {
                for page in pages {
                    for widget in page.widgets() {
                        if let Some(problem) = widget::invalid(self, widget.as_ref()) {
                            problems.push_parsed(
                                codes::WIDGET,
                                format!("page `{}`: widget `{}`: {problem}", page.id, widget.id()),
                            );
                        }
                    }
                }
            }
        }
        // Record widgets.
        for res in self.resources() {
            for problem in crate::record_widget::invalid(self, res.as_ref()) {
                problems.push_parsed(codes::RECORD_WIDGET, problem);
            }
        }
        // File fields and the upload settings.
        for problem in files::dest::check(self) {
            problems.push_parsed(codes::FILES, problem);
        }
        // Board filters, bindings and caches.
        let cache = &self.container.config().cache;
        let discarding = matches!(
            cache.stores.get(&cache.default),
            Some(laravel::config::cache::StoreConfig::Discard)
        );
        match &self.layout {
            Err(errors) => {
                for error in errors {
                    problems.push_parsed(codes::DASHBOARD, error.as_str());
                }
            }
            Ok(layout) => {
                let boards = [widget::Board::dashboard(self)];
                for problem in widget::invalid_boards(self, "dashboard", &layout.filters, &boards, discarding) {
                    problems.push_parsed(codes::BOARD, problem);
                }
            }
        }
        // List widgets, by the dashboard's rules and the list's own.
        for res in self.resources() {
            for problem in crate::list_widget::invalid(self, res.as_ref(), discarding) {
                problems.push_parsed(codes::LIST_WIDGET, problem);
            }
        }
        if let Ok(pages) = &self.pages {
            for page in pages {
                let name = format!("page `{}`", page.id);
                for problem in widget::invalid_boards(self, &name, &page.filters, &page.boards(), discarding) {
                    problems.push_parsed(codes::BOARD, problem);
                }
            }
        }
        // Every element reference is declared on this panel.
        for problem in extension::check_references(self) {
            problems.push(codes::EXTENSION_REFERENCE, problem);
        }
        for problem in self.tool_names() {
            problems.push_parsed(codes::TOOL_NAME, problem);
        }
        // The app's own extension checks, last, on a panel whose pages resolved.
        if self.pages.is_ok() {
            self.extension_hooks_into(&extension_problems, problems);
        }
    }

    /// The panel settings that need no resources: logo, stylesheets, timezone, accent, environment
    /// label, personal tokens and OAuth.
    fn settings_into(&self, problems: &mut Problems) {
        if let Some(logo) = &self.blueprint.logo
            && !action::safe_download_url(logo)
        {
            problems.push(
                codes::PANEL_SETTING,
                format!("logo `{logo}`: use a path on this host or an https URL"),
            );
        }
        let sheets = &self.blueprint.stylesheets;
        if sheets.len() > MAX_STYLESHEETS {
            problems.push(
                codes::PANEL_SETTING,
                format!("stylesheet: at most {MAX_STYLESHEETS} stylesheets"),
            );
        }
        for (index, url) in sheets.iter().enumerate() {
            if !action::safe_download_url(url) {
                problems.push(
                    codes::PANEL_SETTING,
                    format!("stylesheet `{url}`: use a path on this host or an https URL"),
                );
            } else if sheets[..index].contains(url) {
                problems.push(codes::PANEL_SETTING, format!("stylesheet `{url}` is added twice"));
            }
        }
        // The SPA formats with the zone's IANA name, so a fixed offset can't be used.
        if self.blueprint.timezone.iana_name().is_none() {
            problems.push(
                codes::PANEL_SETTING,
                "timezone: use a zone with an IANA name, such as `Europe/Amsterdam` (a fixed offset has none)",
            );
        }
        if let Some(accent) = &self.blueprint.accent {
            let hex = accent.strip_prefix('#').unwrap_or("");
            if !matches!(hex.len(), 3 | 6) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                problems.push(codes::PANEL_SETTING, format!("accent `{accent}`: use #rgb or #rrggbb"));
            }
        }
        if let Some((label, _)) = &self.blueprint.environment
            && !(1..=24).contains(&label.trim().chars().count())
        {
            problems.push(codes::PANEL_SETTING, "environment: the label takes 1 to 24 characters");
        }
        if let Some(title) = self.dashboard_title()
            && !(1..=40).contains(&title.chars().count())
        {
            problems.push(
                codes::PANEL_SETTING,
                "dashboard_title: the title takes 1 to 40 characters (not counting surrounding spaces)",
            );
        }
        if let Some(error) = self.blueprint.default_policy.as_ref().and_then(|policy| policy.error()) {
            problems.push(codes::PANEL_SETTING, format!("default_policy: {error}"));
        }
        if let Some(problem) = self
            .personal_tokens()
            .and_then(security::tokens::PersonalTokens::problem)
        {
            problems.push(codes::PERSONAL_TOKENS, problem);
        }
        if let Some(guardrails) = &self.blueprint.guardrails {
            for problem in guardrails.problems() {
                problems.push(codes::GUARDRAILS, format!("guardrails: {problem}"));
            }
        }
        #[cfg(feature = "ai")]
        if let Some(assistant) = self.assistant() {
            for problem in assistant.problems(self) {
                problems.push(codes::ASSISTANT, format!("assistant: {problem}"));
            }
        }
        if let Some(problem) = self
            .oauth()
            .and_then(|config| config.problem(&laravel::config().app.url))
        {
            problems.push(codes::OAUTH, problem);
        }
    }

    /// Each extension's own checks (`Extension::check`), under the extension, for the extensions
    /// whose own declaration (id, ABI version, files and tags) passed.
    fn extension_hooks_into(&self, failed: &[(Option<usize>, String)], problems: &mut Problems) {
        let resources: Vec<&str> = self.resources().iter().map(|res| res.slug()).collect();
        let pages: Vec<&str> = self.pages().iter().map(|page| page.id.as_str()).collect();
        let widgets: Vec<&str> = self.widgets().iter().map(|widget| widget.id()).collect();
        for (index, extension) in self.blueprint.extensions.iter().enumerate() {
            if extension.checks.is_empty() || failed.iter().any(|(at, _)| *at == Some(index)) {
                continue;
            }
            let cx = ExtensionCheckContext {
                panel: &self.blueprint.id,
                extension: &extension.id,
                resources: resources.clone(),
                pages: pages.clone(),
                widgets: widgets.clone(),
            };
            problems.scoped(PathPart::Extension(extension.id.clone()), |problems| {
                for hook in &extension.checks {
                    hook(&cx, problems);
                }
            });
        }
    }

    /// One resource's checks, each problem under ``resource `slug`: ``.
    #[expect(clippy::too_many_lines, reason = "one pass over a resource's checks, in order")]
    fn resource_into(&self, res: &dyn ErasedResource, problems: &mut Problems) {
        let slug = res.slug();
        let at = |message: String| format!("resource `{slug}`: {message}");
        // Lookups by field name and the key's kind mean nothing until names are unique and the key
        // is declared, so those two end the resource's checks.
        let mut names: Vec<&str> = res.fields().iter().map(|field| field.name.as_str()).collect();
        names.sort_unstable();
        let twice = repeated(&names);
        // A relation field named like another field is reported by its declaration ("already a
        // field"), which then fails the relation registry.
        let relations: Vec<&str> = res.relation_decls().iter().map(|declared| declared.field).collect();
        for name in &twice {
            if self.relations.is_err() && relations.contains(name) {
                continue;
            }
            problems.push_parsed(codes::RESOURCE, at(format!("field `{name}` is declared twice")));
        }
        if !twice.is_empty() {
            return;
        }
        if res.field(res.id_field()).is_none() {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!("the key field `{}` must be declared", res.id_field())),
            );
            return;
        }
        if let Some(title) = res.title_field().filter(|title| res.field(title).is_none()) {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!("the title field `{title}` must be declared")),
            );
        }
        let options = res.per_page_options();
        if options.is_empty()
            || options
                .iter()
                .any(|count| !(1..=crate::security::enforce::MAX_PER_PAGE).contains(count))
        {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!(
                    "per-page options must be 1 to {} and there must be at least one",
                    crate::security::enforce::MAX_PER_PAGE
                )),
            );
        }
        if let Some(sort) = res.default_sort()
            && !res.field(&sort.field).is_some_and(|field| field.sortable)
        {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!(
                    "the default sort field `{}` must be a sortable field",
                    sort.field
                )),
            );
        }
        for problem in tie_break_problems(res) {
            problems.push_parsed(codes::RESOURCE, at(problem));
        }
        for problem in null_placement_problems(res) {
            problems.push_parsed(codes::FIELD, at(problem));
        }
        for problem in crate::list_shape::problems(res) {
            problems.push_parsed(codes::LIST_SHAPE, at(problem));
        }
        if let Some(subtitle) = res.subtitle_field().filter(|name| res.field(name).is_none()) {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!("the subtitle field `{subtitle}` must be declared")),
            );
        }
        // The field checks (shapes first, so their `.raw_json()` hint wins: a field they
        // refuse skips the generic checks below, which its patches would also trip).
        let mut shaped: Vec<String> = Vec::new();
        for (field, problem) in fields::check_resource_all(res) {
            problems.push_parsed(codes::FIELD, at(problem));
            shaped.extend(field);
        }
        let checked = |field: &&crate::schema::FieldDef| !shaped.contains(&field.name);
        for field in res.fields().iter().filter(checked) {
            let why = field
                .display
                .as_ref()
                .and_then(|display| display.mismatch(&field.kind).or_else(|| display.invalid()))
                .map(str::to_owned)
                .or_else(|| {
                    let linked = res.field_links().iter().any(|link| link.field() == field.name);
                    field.hints.problem(field, linked)
                });
            if let Some(why) = why {
                problems.push_parsed(codes::FIELD, at(format!("field `{}`: {why}", field.name)));
            }
        }
        for field in res.fields().iter().filter(checked).filter(|field| {
            field.is_write_only()
                && (field.human_only
                    || field.sortable
                    || field.filterable
                    || field.searchable
                    || field.default.is_some()
                    || field
                        .rules
                        .iter()
                        .any(|rule| !matches!(rule.rule, crate::schema::Rule::MinLength(_))))
        }) {
            problems.push_parsed(
                codes::FIELD,
                at(format!(
                    "the password field `{}` can only take labels, help, visibility, write roles, and `min_length` rules",
                    field.name
                )),
            );
        }
        for field in res
            .fields()
            .iter()
            .filter(checked)
            .filter(|field| field.filterable && crate::security::enforce::filter_operators(&field.kind).is_empty())
        {
            problems.push_parsed(codes::FIELD, at(format!("field `{}` can't be filterable", field.name)));
        }
        // The soft-delete checks first: a soft-deleting resource on another connection gets the
        // lifecycle's advice rather than the generic action-connection one.
        let lifecycle = model_resource::check_config(res, &shaped);
        for problem in &lifecycle {
            problems.push_parsed(codes::MODEL_CONFIG, at(problem.clone()));
        }
        // The resource's own configuration problems (a clause that doesn't compile, the app's
        // `Resource::check`), under the resource.
        problems.scoped(PathPart::Resource(slug.to_owned()), |problems| res.check(problems));
        // A clause that doesn't compile also fails the list checks, and the lifecycle's advice
        // replaces the generic action-connection one.
        let compiled = res.config_error().is_none();
        if lifecycle.is_empty() && compiled {
            for problem in self.validate_lists(res, &shaped) {
                problems.push_parsed(codes::LIST, at(problem));
            }
        }
        // Relation eligibility and inline create.
        let mut unresolved: Vec<String> = Vec::new();
        for (field, problem) in relations::writable::check(res, &|slug| self.resource(slug).cloned()) {
            problems.push_parsed(codes::RELATION_WRITE, at(problem));
            unresolved.push(field);
        }
        for problem in filters::validate_all(res, compiled) {
            problems.push_parsed(codes::FILTER, at(problem));
        }
        for problem in filters::quick::check(res) {
            problems.push_parsed(codes::FILTER, at(problem));
        }
        problems.scoped(PathPart::Resource(slug.to_owned()), |problems| {
            // The store holds the fields as the app declared them, before the kernel's stamp.
            match res.kernel_stamped_tenant() {
                Some(column) => {
                    let mut declared = res.fields().to_vec();
                    if let Some(field) = declared.iter_mut().find(|field| field.name == column) {
                        field.server = None;
                    }
                    res.store().check(&declared, problems);
                }
                None => res.store().check(res.fields(), problems),
            }
        });
        // A relation value binds by its target key's kind.
        let linked = res
            .fields()
            .iter()
            .filter_map(|field| match &field.kind {
                schema::FieldType::Relation(relation) => self.resource(&relation.target_resource).map(|target| {
                    (
                        field.name.clone(),
                        relations::sql::KeyKind::of(target.as_ref()).field_type(),
                    )
                }),
                _ => None,
            })
            .collect();
        res.store().link_key_kinds(linked);
        let capabilities = res.store().capabilities();
        if let Some(Some(connection)) = res.store().db_connection()
            && (capabilities.create || capabilities.update || capabilities.delete)
        {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!(
                    "writable stores must use the default connection so writes and their audit rows commit \
                     together; `{connection}` is a named connection (make the store read-only)"
                )),
            );
        }
        if capabilities.update
            && let Some(field) = res
                .field(tools::EXPECTED_VERSION)
                .filter(|field| !field.read_only && !field.hide_on_update)
        {
            problems.push_parsed(
                codes::RESOURCE,
                at(format!(
                    "the field `{}` clashes with the MCP update argument; make it read-only or hide it on update",
                    field.name
                )),
            );
        }
        let mut keys = std::collections::BTreeSet::new();
        let mut tabs = std::collections::BTreeSet::new();
        for list in res.related() {
            let mut one = || -> std::result::Result<(), String> {
                let kind = if list.through.is_some() {
                    "through tab"
                } else if list.latest.is_some() {
                    "latest panel"
                } else if list.morph.is_some() {
                    "morph tab"
                } else {
                    "related list"
                };
                let name = if list.morph.is_some() || list.name.is_some() || list.through.is_some() {
                    format!("{kind} `{}`", list.tab)
                } else {
                    format!("{kind} `{}.{}`", list.resource, list.field)
                };
                // A tab id names a route segment.
                let id_ok = (1..=64).contains(&list.tab.len())
                    && list
                        .tab
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
                if !id_ok {
                    return Err(format!(
                        "{name}: a tab id is 1 to 64 characters of `A-Za-z0-9_-`, not `{}`",
                        list.tab
                    ));
                }

                // A latest panel's column and declared columns are the child's.
                if let Some(refused) = &list.refused {
                    return Err(format!("{name}: {refused}"));
                }
                if let Some(columns) = &list.columns
                    && columns.len() > 6
                {
                    return Err(format!(
                        "{name}: `.columns(..)` names {} columns; a related list shows at most 6",
                        columns.len()
                    ));
                }
                let Some(child) = self.resource(&list.resource) else {
                    return Err(format!("{name}: `{}` has no registered resource", list.resource));
                };
                let Some(field) = child.field(&list.field) else {
                    return Err(format!("{name}: `{}` isn't a field of `{}`", list.field, list.resource));
                };
                if let Some(morph) = &list.morph {
                    // A string discriminator and an id column that holds the key.
                    let Some(discriminator) = child.field(&morph.discriminator) else {
                        return Err(format!(
                            "{name}: `{}` isn't a field of `{}`",
                            morph.discriminator, list.resource
                        ));
                    };
                    if !matches!(discriminator.kind, schema::FieldType::String | schema::FieldType::Text) {
                        return Err(format!(
                            "{name}: the discriminator `{}` must be a string column",
                            morph.discriminator
                        ));
                    }
                    for column in [discriminator, field] {
                        if column.is_write_only() || column.redact_in_audit {
                            return Err(format!(
                                "{name}: `{}` is write-only or redacted; a tab can't match on it",
                                column.name
                            ));
                        }
                    }
                    let key_kind = res.field(res.id_field()).map(|key| key.kind.clone());
                    let text_key = !matches!(key_kind, Some(schema::FieldType::Integer));
                    match (&field.kind, text_key) {
                        (schema::FieldType::Integer, false)
                        | (schema::FieldType::String | schema::FieldType::Text, _) => {}
                        (schema::FieldType::Integer, true) => {
                            return Err(format!(
                                "{name}: `{slug}`'s key is text and `{}` is an integer column; it can't hold the key",
                                list.field
                            ));
                        }
                        _ => {
                            return Err(format!(
                                "{name}: the id column `{}` must be an integer or a string column",
                                list.field
                            ));
                        }
                    }
                } else if let Some(through) = &list.through {
                    // The child's column reaches the intermediate, whose own column reaches here.
                    if list.latest.is_some() {
                        return Err(format!("{name}: a through tab can't be a latest panel"));
                    }
                    let Some(middle) = self.resource(&through.resource) else {
                        return Err(format!("{name}: `{}` has no registered resource", through.resource));
                    };
                    if field
                        .relation()
                        .is_none_or(|relation| relation.target_resource != through.resource)
                    {
                        return Err(format!(
                            "{name}: `{}` isn't a relation of `{}` to `{}`",
                            list.field, list.resource, through.resource
                        ));
                    }
                    let Some(back) = middle.field(&through.field) else {
                        return Err(format!(
                            "{name}: `{}` isn't a field of `{}`",
                            through.field, through.resource
                        ));
                    };
                    if back.relation().is_none_or(|relation| relation.target_resource != slug) {
                        return Err(format!(
                            "{name}: `{}` isn't a relation of `{}` to `{slug}`",
                            through.field, through.resource
                        ));
                    }
                } else if field.relation().is_none_or(|relation| relation.target_resource != slug) {
                    return Err(format!("{name}: `{}` isn't a relation to `{slug}`", list.field));
                }
                // A static clause the kernel can compile and the viewer's columns check.
                if let Some(filter) = &list.filter {
                    if filter.is_opaque_anywhere() {
                        return Err(format!(
                            "{name}: `.filter(..)` has an `Sql` part; give a transparent clause"
                        ));
                    }
                    for column in filter.columns() {
                        match child.field(column) {
                            None => {
                                return Err(format!(
                                    "{name}: `.filter(..)` reads `{column}`, which isn't a field of `{}`",
                                    list.resource
                                ));
                            }
                            Some(read) if read.is_write_only() || read.redact_in_audit => {
                                return Err(format!(
                                    "{name}: `.filter(..)` reads `{column}`, which is write-only or redacted"
                                ));
                            }
                            Some(_) => {}
                        }
                    }
                }
                let child_capabilities = child.store().capabilities();
                if !child_capabilities.filterable || !child_capabilities.paginate {
                    return Err(format!(
                        "{name}: the store of `{}` must filter and paginate",
                        list.resource
                    ));
                }
                if let Some(column) = &list.latest
                    && child.field(column).is_none()
                {
                    return Err(format!(
                        "{name}: `.latest(..)` names `{column}`, which isn't a field of `{}`",
                        list.resource
                    ));
                }
                if let Some(column) = list
                    .columns
                    .iter()
                    .flatten()
                    .find(|column| child.field(column).is_none())
                {
                    return Err(format!(
                        "{name}: `.columns(..)` names `{column}`, which isn't a field of `{}`",
                        list.resource
                    ));
                }
                // (A `tab.<id>` key repeats only with its id, which the next check names.)
                if !list.key().starts_with("tab.") && !keys.insert(list.key()) {
                    return Err(format!("{name}: two related lists have the key `{}`", list.key()));
                }
                if !tabs.insert(list.tab.clone()) {
                    return Err(format!(
                        "{name}: two related tabs have the id `{}`; give one `.name(..)`",
                        list.tab
                    ));
                }
                Ok(())
            };
            if let Err(problem) = one() {
                problems.push_parsed(codes::RELATED_LIST, at(problem));
            }
        }
        if let Err(problem) = crate::draft::check(self, res) {
            problems.push_parsed(codes::FIELD, at(problem));
        }
        for problem in self.inline_problems(res) {
            problems.push_parsed(codes::INLINE, at(problem));
        }
        let mut action_names: Vec<&str> = res.actions().iter().map(|action| action.name()).collect();
        action_names.sort_unstable();
        for name in repeated(&action_names) {
            problems.push_parsed(codes::ACTION, at(format!("action `{name}` is declared twice")));
        }
        let mut failed_actions: Vec<&str> = Vec::new();
        for action in res.actions() {
            let one = || -> std::result::Result<(), String> {
                let name = action.name();
                // Only the kernel makes a `@delete` request or claims a key under `@create`.
                if name == crate::lifecycle::DELETE || name == crate::lifecycle::CREATE {
                    return Err(format!("action `{name}`: the name is reserved"));
                }
                if let Err(error) = action.input_schema() {
                    return Err(format!("action `{name}`: {error}"));
                }
                for view in action.placement_views() {
                    if !res.views().iter().any(|def| def.name == *view) {
                        return Err(format!("action `{name}`: unknown view `{view}`"));
                    }
                }
                if !action::Placement::all_for(action.target()).contains(action.placement()) {
                    return Err(format!("action `{name}`: its placement doesn't fit what it targets"));
                }
                if let Some(clash) = instant_clash(action.as_ref()) {
                    return Err(format!(
                        "action `{name}`: an `instant` action runs on one click, so it can't {clash}"
                    ));
                }
                if let Some(icon) = action
                    .icon()
                    .filter(|icon| !crate::row_buttons::ACTION_ICONS.contains(icon))
                {
                    return Err(format!(
                        "action `{name}`: unknown icon `{icon}`; use one of {}",
                        crate::row_buttons::ACTION_ICONS.join(", ")
                    ));
                }
                if action.primary() && !action.placement().contains(action::Placement::DETAIL) {
                    return Err(format!("action `{name}`: a primary action needs the detail placement"));
                }
                if action.target() == action::ActionTarget::Standalone && !action.can_run_columns().is_empty() {
                    return Err(format!(
                        "action `{name}`: a standalone action has no records for `can_run`"
                    ));
                }
                if let Some(column) = action
                    .can_run_columns()
                    .iter()
                    .find(|column| res.field(column).is_none())
                {
                    return Err(format!(
                        "action `{name}`: `can_run` reads `{column}`, which isn't a field"
                    ));
                }
                if action.target() == action::ActionTarget::Standalone && !action.preview_columns().is_empty() {
                    return Err(format!(
                        "action `{name}`: a standalone action has no records to preview"
                    ));
                }
                for column in action.preview_columns() {
                    match res.field(column) {
                        None => {
                            return Err(format!(
                                "action `{name}`: the preview sets `{column}`, which isn't a field"
                            ));
                        }
                        Some(field) if field.is_write_only() || field.redact_in_audit => {
                            return Err(format!(
                                "action `{name}`: the preview can't set `{column}` (write-only or redacted)"
                            ));
                        }
                        Some(_) => {}
                    }
                }
                Ok(())
            };
            if let Err(problem) = one() {
                problems.push_parsed(codes::ACTION, at(problem));
                failed_actions.push(action.name());
            }
        }
        // A bad input schema would also fail the options and `when` checks.
        for action in res
            .actions()
            .iter()
            .filter(|action| !failed_actions.contains(&action.name()))
        {
            let one = || -> std::result::Result<(), String> {
                if let Some(problem) = self.queue_problem(res, action.as_ref()) {
                    return Err(format!("action `{}`: {problem}", action.name()));
                }
                if let Some(problem) = Self::max_targets_problem(res, action.as_ref()) {
                    return Err(format!("action `{}`: {problem}", action.name()));
                }
                if let Some(budget) = action.budget() {
                    if budget.limit() == 0 {
                        return Err(format!("action `{}`: a budget allows at least 1 call", action.name()));
                    }
                    if action.side_effect() == action::SideEffect::ReadOnly {
                        return Err(format!(
                            "action `{}` only reads, so it changes nothing a budget would limit; drop `budget`",
                            action.name()
                        ));
                    }
                }
                if action.revision() == 0 {
                    return Err(format!("action `{}`: revision starts at 1, not 0", action.name()));
                }
                if let Some(problem) = action::options_problem(action.as_ref()) {
                    return Err(format!("action `{}`: {problem}", action.name()));
                }
                if let Some(problem) = action_when::problem(action.as_ref()) {
                    return Err(format!("action `{}`: {problem}", action.name()));
                }
                if action.reveals() && action.queue().is_some() {
                    return Err(format!(
                        "action `{}` reveals a secret, which goes to a person at once, so it can't be queued; drop \
                         `queue` or `reveals`",
                        action.name()
                    ));
                }
                if action.on_refusal() == action::OnRefusal::SkipAndReport {
                    let why = match action.target() {
                        action::ActionTarget::Standalone => Some("has no targets to skip"),
                        action::ActionTarget::Single => Some("runs on exactly one record, so it has nothing to skip"),
                        action::ActionTarget::Records if action.reveals() => {
                            Some("reveals a secret, which goes to a person only when every target passes")
                        }
                        action::ActionTarget::Records => None,
                    };
                    if let Some(why) = why {
                        return Err(format!(
                            "action `{}` {why}; drop `on_refusal = skip_and_report`",
                            action.name()
                        ));
                    }
                }
                Ok(())
            };
            if let Err(problem) = one() {
                problems.push_parsed(codes::ACTION, at(problem));
            }
        }
        if let Some(config) = res.import_config() {
            for problem in config
                .problems(res)
                .into_iter()
                .chain(crate::import::boot::binding_problems(config, res, &|slug| {
                    self.resource(slug).cloned()
                }))
            {
                problems.push_parsed(codes::IMPORT, at(problem));
            }
            if let Some(warning) = crate::import::boot::slow_warning(config) {
                tracing::warn!(resource = res.slug(), "backroom: {warning}");
            }
        } else if let Some(action) = res.actions().iter().find(|action| action.import_stage().is_some()) {
            problems.push_parsed(
                codes::IMPORT,
                at(format!(
                    "import: the action `{}` is a kernel import action, but the resource declares no import \
                     (`import_config()` is `None`)",
                    action.name()
                )),
            );
        }
        if res.actions().iter().filter(|action| action.primary()).count() > 1 {
            problems.push_parsed(codes::RESOURCE, at("only one action can be primary".to_owned()));
        }
        // Record links.
        for problem in crate::link::record_links_problems(res) {
            problems.push_parsed(codes::RECORD_LINK, at(problem));
        }
        for problem in row_buttons_problems(res) {
            problems.push_parsed(codes::ROW_BUTTONS, at(problem));
        }
        for problem in crate::transitions::problems(res) {
            problems.push_parsed(codes::ACTION, at(problem));
        }
        for problem in reorder_problems(res) {
            problems.push_parsed(codes::REORDER, at(problem));
        }
        let mut metric_names: Vec<&str> = res.metrics().iter().map(|def| def.name.as_str()).collect();
        metric_names.sort_unstable();
        for name in repeated(&metric_names) {
            problems.push_parsed(codes::METRIC, at(format!("metric `{name}` is declared twice")));
        }
        for def in res.metrics() {
            if let Some(problem) = metric::invalid(res, def) {
                problems.push_parsed(codes::METRIC, at(format!("metric `{}`: {problem}", def.name)));
            }
        }
        for problem in crate::explore::gate::problems(res) {
            problems.push_parsed(codes::AGGREGATES, at(problem));
        }
        // Relations that don't resolve already name their unregistered targets.
        if self.relations.is_err() {
            return;
        }
        for field in res.fields() {
            let Some(relation) = field.relation() else {
                continue;
            };
            let Some(target) = self.resource(&relation.target_resource) else {
                // A field the eligibility checks refused already named its unregistered target.
                if !unresolved.contains(&field.name) {
                    problems.push_parsed(
                        codes::FIELD,
                        at(format!(
                            "field `{}` relates to unregistered resource `{}`",
                            field.name, relation.target_resource
                        )),
                    );
                }
                continue;
            };
            if target.field(&relation.display_field).is_none() {
                problems.push_parsed(
                    codes::FIELD,
                    at(format!(
                        "field `{}` displays unknown field `{}` of `{}`",
                        field.name, relation.display_field, relation.target_resource
                    )),
                );
            }
        }
    }

    /// The list checks of one resource: the base clause, search modes and sort columns (each
    /// field's first problem, skipping `skip`, the fields the shape checks refused), totals, export
    /// limits, opaque clauses in metrics, and the action-connection rule (each writing action).
    fn validate_lists(&self, res: &dyn ErasedResource, skip: &[String]) -> Vec<String> {
        use crate::schema::SearchMode;
        use crate::security::enforce::searchable_kind;

        let mut problems = Vec::new();
        let store = res.store();
        if let Some(base) = res.base_query() {
            if let Some(column) = base.columns().into_iter().find(|column| res.field(column).is_none()) {
                problems.push(format!("the base query reads `{column}`, which isn't a field"));
            } else if base.is_opaque() && !store.supports_sql_conditions() {
                problems.push("the base query is opaque, and the store can't apply opaque conditions".to_owned());
            } else if let Err(error) = base.validate() {
                problems.push(format!("the base query: {error}"));
            }
        }
        for field in res.fields().iter().filter(|field| !skip.contains(&field.name)) {
            let one = || -> std::result::Result<(), String> {
                let name = &field.name;
                if field.searchable && !field.computed && !searchable_kind(&field.kind) {
                    return Err(format!(
                        "field `{name}` can't be searchable: free-text search matches text, numbers, UUIDs, keys, and enums"
                    ));
                }
                if field.search_mode != SearchMode::Auto && !field.searchable {
                    return Err(format!(
                        "field `{name}` sets a search mode but isn't searchable; add it to `o.search(..)`"
                    ));
                }
                if matches!(field.search_mode, SearchMode::Prefix | SearchMode::Contains)
                    && !matches!(field.kind, FieldType::String | FieldType::Text)
                {
                    return Err(format!(
                        "field `{name}`: `Prefix` and `Contains` search modes go on text fields; use `Exact`"
                    ));
                }
                // A relation-derived field sorts by its plan's expression, checked per actor at
                // read time (`relations::can_sort`), not by the S-local columns below.
                if field.is_relation_derived() {
                    return Ok(());
                }
                // A field a list orders by (sortable, or a default sort's tie-breaker) reads every
                // column of its order; one that declares an order without being sortable reads those.
                let orders = field.sortable || res.default_sorts().iter().skip(1).any(|sort| sort.field == *name);
                if (orders || !field.sort_reads.is_empty() || !field.sort_order.is_empty())
                    && let Some(column) = unreadable_order_column(res, field)
                {
                    return Err(format!(
                        "field `{name}` sorts by `{column}`, which isn't a readable, unredacted field"
                    ));
                }
                Ok(())
            };
            if let Err(problem) = one() {
                problems.push(problem);
            }
        }
        if let Some(cap) = res.totals().cap() {
            let largest = res.per_page_options().iter().copied().max().unwrap_or(0);
            if cap < largest {
                problems.push(format!(
                    "`Totals::UpTo({cap})` is below the largest per-page option ({largest}); raise the cap"
                ));
            }
        }
        if res.agent_export_limit() == Some(0) {
            problems.push(
                "`agent_export_limit(Some(0))`: to keep agents from exporting, use a policy without `Ops::EXPORT`"
                    .to_owned(),
            );
        }
        if let Some(columns) = res.export_columns() {
            problems.extend(Self::export_column_problems(res, columns));
        }
        for def in res.metrics() {
            if def.filter.as_ref().is_some_and(FilterExpr::is_opaque) {
                problems.push(format!(
                    "`{}` metric `{}`: opaque clauses can't filter metrics yet",
                    res.slug(),
                    def.label
                ));
            }
        }
        if let Some(Some(connection)) = store.db_connection() {
            let slug = res.slug();
            // A writable relation's built-ins are refused with the relation (`relation_write`).
            let relation_builtin = |action: &&Arc<dyn ErasedAction>| {
                action.builtin().is_some_and(|builtin| {
                    matches!(
                        builtin.op,
                        crate::lifecycle::BuiltinOp::Attach { .. } | crate::lifecycle::BuiltinOp::Detach { .. }
                    )
                })
            };
            for action in res
                .actions()
                .iter()
                .filter(|action| action.side_effect() != action::SideEffect::ReadOnly)
                .filter(|action| !relation_builtin(action))
            {
                problems.push(format!(
                    "`{slug}`: the action `{}` needs its targets checked in the transaction that writes approvals and \
                     audit, but `{slug}` lives on the `{connection}` connection and the backroom tables on the default \
                     connection. Put the model on the default connection, or make the action `read_only`.",
                    action.name()
                ));
            }
        }
        problems
    }

    /// The default export columns: at least one, each a readable column of the resource, named
    /// once, with one problem per bad column. A computed, relation-derived or role-restricted
    /// field is fine (an export only ever writes the columns its caller reads); a tab or a
    /// write-only field could never be exported.
    fn export_column_problems(res: &dyn ErasedResource, columns: &[String]) -> Vec<String> {
        if columns.is_empty() {
            return vec!["`export_columns` cannot be empty; return `None` to export all readable fields".to_owned()];
        }
        let mut problems = Vec::new();
        for (index, name) in columns.iter().enumerate() {
            let Some(field) = res.field(name) else {
                problems.push(format!(
                    "export column `{name}` isn't a field; name a column, a computed or a relation field"
                ));
                continue;
            };
            if columns[..index].contains(name) {
                // The first mention already reported anything else wrong with it.
                problems.push(format!("export column `{name}` is named twice"));
            } else if matches!(&field.kind, FieldType::Many(many) if many.mode == crate::schema::ManyMode::Tab) {
                problems.push(format!(
                    "export column `{name}` is a tab, not a column; drop it from `f.export(..)`"
                ));
            } else if field.is_write_only() || field.kind == FieldType::Password {
                problems.push(format!(
                    "export column `{name}` is write-only or a password and can never be exported"
                ));
            }
        }
        problems
    }

    /// Two resource slugs equal ignoring case, and two resources (or a resource and a built-in
    /// tool) producing the same MCP tool name, such as `order` + `order_items`'s
    /// `order_items_list` vs `order`'s `items_list`: every one.
    fn tool_names(&self) -> Vec<String> {
        let mut problems = Vec::new();
        // The assembled registry, discovered resources included (`.resource()` checks
        // only the explicit ones as they are added).
        let mut lower: std::collections::BTreeMap<String, &str> = std::collections::BTreeMap::new();
        for res in self.resources() {
            // `page.` names pages' action owners.
            if page_actions::reserved(res.slug()) {
                problems.push(format!(
                    "resource `{}`: slugs starting with `page.` are reserved for page actions; rename it",
                    res.slug()
                ));
            } else if let Some(other) = lower.insert(res.slug().to_ascii_lowercase(), res.slug()) {
                problems.push(format!(
                    "resource slugs `{other}` and `{}` differ only in case",
                    res.slug()
                ));
            }
        }
        problems.extend(self.tools().problems().iter().cloned());
        problems
    }

    /// Without an application key, logs one warning for a panel with a large table whose lists
    /// could otherwise page by cursor.
    pub(crate) fn warn_if_no_cursors(&self) {
        if self
            .resources()
            .iter()
            .any(|res| res.large_table() && crate::security::enforce::cursor::store_ready(res.as_ref()))
        {
            tracing::warn!(panel = %self.blueprint.name, "backroom: no APP_KEY; large tables page by offset (list cursors are sealed with the application key)");
        }
    }

    /// Logs a warning when the panel can't admit anyone, and for each resource whose Explore
    /// `per_hour` the panel's limits always cap.
    pub fn warn_if_locked(&self) {
        if self.blueprint.admin_roles.is_empty() {
            tracing::warn!(panel = %self.blueprint.name, "backroom: no admin_roles configured; tokens, audit, and approvals are locked");
        }
        // A headless panel has no session to lock, and no route that serves its extensions' files.
        if self.web_path().is_none() {
            if !self.blueprint.extensions.is_empty() {
                tracing::warn!(panel = %self.blueprint.name, "backroom: panel `{}` has no web path; its extensions' files aren't served", self.blueprint.id);
            }
        } else if self.blueprint.actor_resolver.is_none() {
            tracing::warn!(panel = %self.blueprint.name, "backroom: no actor_resolver configured; session (SPA) access is locked");
        }
        for res in self.resources() {
            for warning in crate::explore::gate::per_hour_warnings(res.aggregates(), &self.blueprint.explore) {
                tracing::warn!(panel = %self.blueprint.name, resource = res.slug(), "backroom: {warning}");
            }
        }
    }
}

/// The problems of the fields that declare `nulls_first` / `nulls_last`: the field must be
/// sortable, one of its sort terms must be able to be `NULL` (a relation-derived or belongs-to
/// field always can: a target the viewer can't see sorts as `NULL`), and no term may be a JSON path
/// (MySQL reads a JSON `null` there as text, not as SQL `NULL`).
fn null_placement_problems(res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    for field in res.fields().iter().filter(|field| field.nulls.is_some()) {
        let name = &field.name;
        let sortable = if field.is_relation_derived() {
            res.relation_decls()
                .iter()
                .any(|declared| declared.field == name.as_str() && declared.intent.sortable)
        } else {
            // A default sort's tie-breaker orders lists without being sortable.
            field.sortable || res.default_sorts().iter().skip(1).any(|sort| sort.field == *name)
        };
        if !sortable {
            problems.push(format!(
                "field `{name}` declares `nulls_first`/`nulls_last` but isn't sortable; make it sortable or drop the placement"
            ));
            continue;
        }
        // A derived sort and a belongs-to's title sort read another table, where a missing row is
        // a `NULL` whatever the column; a belongs-to sorted by its key (undeclared, or a title the
        // relation plan can't read, settled before this check) is a column like any other.
        if field.is_relation_derived() || field.by_title.title_sort() {
            continue;
        }
        if field.sort_order.iter().any(|term| term.contains("->")) {
            problems.push(format!(
                "field `{name}` declares `nulls_first`/`nulls_last` on a JSON-path sort, where databases disagree on what is `NULL`; sort by a column or drop the placement"
            ));
            continue;
        }
        let terms: Vec<&str> = if field.sort_order.is_empty() {
            vec![name.as_str()]
        } else {
            field.sort_order.iter().map(String::as_str).collect()
        };
        let nullable = terms
            .iter()
            .any(|term| res.field(term).is_some_and(|column| column.nullable));
        if !nullable {
            problems.push(format!(
                "field `{name}` declares `nulls_first`/`nulls_last`, but nothing it sorts by can be `NULL`; drop the placement"
            ));
        }
    }
    problems
}

/// What an `instant` action has that a single click would skip past: a destructive effect, an
/// input to fill in, a question, a preview, a secret or a prefilled form.
fn instant_clash(action: &dyn action::ErasedAction) -> Option<&'static str> {
    if !action.instant() {
        return None;
    }
    let inputs = action
        .input_schema()
        .ok()
        .and_then(|schema| schema.get("properties"))
        .and_then(serde_json::Value::as_object)
        .is_some_and(|properties| !properties.is_empty());
    if action.side_effect() == action::SideEffect::Destructive {
        Some("be destructive")
    } else if inputs {
        Some("take inputs")
    } else if action.confirm_text().is_some() {
        Some("ask for confirmation")
    } else if !action.preview_columns().is_empty() {
        Some("show a preview")
    } else if action.reveals() {
        Some("reveal a secret")
    } else if action.has_prefill() {
        Some("prefill a form")
    } else {
        None
    }
}

/// The problems of a resource's `reorderable` declaration. A move writes the position column
/// row by row through the update kernel and reads the list as `(position, key)`, so the column
/// must be a plain stored integer the kernel alone fills, and the partition column a value that
/// compares the same on every database.
fn reorder_problems(res: &dyn ErasedResource) -> Vec<String> {
    let declared = res.reorders();
    let Some(reorder) = declared.first() else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    if declared.len() > 1 {
        problems.push(format!(
            "`reorderable` is declared {} times; a list has one order",
            declared.len()
        ));
    }
    let column = reorder.column.as_str();
    match res.field(column) {
        None => problems.push(format!("the reorder column `{column}` isn't a field")),
        Some(field) => {
            let wide = field
                .int_range
                .is_some_and(|(min, max)| min <= i64::from(i32::MIN) && max >= i64::from(i32::MAX));
            if field.kind != crate::schema::FieldType::Integer || !wide || field.nullable {
                problems.push(format!(
                    "the reorder column `{column}` must be a non-null `i32` or `i64` field"
                ));
            }
            if field.computed || field.is_relation_derived() || column == res.id_field() {
                problems.push(format!(
                    "the reorder column `{column}` must be a stored column, not the key"
                ));
            }
            if field.read_only {
                problems.push(format!(
                    "the reorder column `{column}` can't be read-only: a move writes it"
                ));
            }
            if !field.sortable {
                problems.push(format!("the reorder column `{column}` must be sortable"));
            }
            if !field.sort_order.is_empty() || !field.sort_reads.is_empty() {
                problems.push(format!(
                    "the reorder column `{column}` can't have a custom sort: the list reads in position order"
                ));
            }
            if field.server.is_some() || field.default.is_some() {
                problems.push(format!(
                    "the reorder column `{column}` can't have a server value or a default: new rows are appended"
                ));
            }
            if field.rules.iter().any(|rule| {
                matches!(
                    rule.rule,
                    crate::schema::Rule::Unique { .. } | crate::schema::Rule::UniqueWithin { .. }
                )
            }) {
                problems.push(format!(
                    "the reorder column `{column}` can't be unique: a move rewrites positions one row at a time"
                ));
            }
            let controls = res
                .fields()
                .iter()
                .flat_map(crate::schema::FieldDef::conditions)
                .any(|(_, when)| crate::fields::when::controllers(when).contains(&column));
            if field.is_conditional() || field.clear_when_hidden || controls {
                problems.push(format!(
                    "the reorder column `{column}` can't have or control a condition"
                ));
            }
        }
    }
    if let Some(within) = reorder.within.as_deref() {
        match res.field(within) {
            None => problems.push(format!("the reorder partition `{within}` isn't a field")),
            Some(field) => {
                use crate::schema::FieldType;
                let kind_ok = matches!(
                    field.kind,
                    FieldType::Integer
                        | FieldType::Uuid
                        | FieldType::Enum(_)
                        | FieldType::Bool
                        | FieldType::Relation(_)
                );
                if !kind_ok {
                    problems.push(format!(
                        "the reorder partition `{within}` must be an integer, UUID, enum, bool or belongs-to field"
                    ));
                }
                if field.computed || field.is_relation_derived() || within == res.id_field() || within == column {
                    problems.push(format!(
                        "the reorder partition `{within}` must be a stored column other than the key and the position"
                    ));
                }
            }
        }
    }
    let capabilities = res.store().capabilities();
    if res.atomic_store().is_none()
        || !capabilities.update
        || !capabilities.list_keys
        || !capabilities.aggregate
        || !res.store().supports_filter_expr()
    {
        problems.push(
            "a reorderable list needs a store that locks rows, updates, lists keys, aggregates and filters".to_owned(),
        );
    }
    problems
}

/// The problems of a resource's `row_buttons`: at most three places, each naming one to three
/// items; each item named once, and each a row action, a row record link, `@edit` or `@view`, never
/// a name both an action and a link answer to.
fn row_buttons_problems(res: &dyn ErasedResource) -> Vec<String> {
    let slots = res.row_buttons();
    let mut problems = Vec::new();
    if slots.len() > 3 {
        problems.push(format!("row_buttons takes at most 3 places, not {}", slots.len()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for slot in slots {
        let items = slot.items();
        if items.is_empty() {
            problems.push("row_buttons: a place names no item".to_owned());
        } else if items.len() > 3 {
            problems.push(format!(
                "row_buttons: a place takes at most 3 alternatives, not {} (`{}`)",
                items.len(),
                items.join("`, `")
            ));
        }
        // Every row shows `@view`, so an alternative after it would never show, as a button or in
        // the row's menu.
        if let Some(at) = items.iter().position(|item| item == "@view")
            && at + 1 < items.len()
        {
            let after = &items[at + 1..];
            let (verb, it) = if after.len() == 1 {
                ("comes", "it")
            } else {
                ("come", "them")
            };
            problems.push(format!(
                "row_buttons: `{}` {verb} after `@view` in its place, which every row shows; put {it} first or in a place of its own",
                after.join("`, `")
            ));
        }
        for item in items {
            if !seen.insert(item.as_str()) {
                problems.push(format!("row_buttons: `{item}` is listed twice"));
                continue;
            }
            problems.extend(row_button_problem(res, item));
        }
    }
    problems
}

/// What is wrong with one item of `row_buttons`, if anything.
fn row_button_problem(res: &dyn ErasedResource, item: &str) -> Option<String> {
    if item.starts_with('@') {
        return (item != "@edit" && item != "@view").then(|| format!("row_buttons: `{item}` isn't `@edit` or `@view`"));
    }
    let action = res.action(item);
    let link = res.record_links().iter().find(|link| link.name() == item);
    match (action, link) {
        (Some(_), Some(_)) => Some(format!(
            "row_buttons: `{item}` names both an action and a record link; rename one"
        )),
        (None, None) => Some(format!("row_buttons: `{item}` is neither an action nor a record link")),
        (Some(action), None) if action.target() == action::ActionTarget::Standalone => Some(format!(
            "row_buttons: `{item}` is a standalone action, which no row shows"
        )),
        (Some(action), None) if !action.placement().contains(action::Placement::ROW) => Some(format!(
            "row_buttons: the action `{item}` doesn't show in rows (its placement has no `row`)"
        )),
        (None, Some(link)) if !link.shows_at(crate::link::LinkPlacement::Row) => Some(format!(
            "row_buttons: the record link `{item}` shows on the record page only"
        )),
        _ => None,
    }
}

/// The first column an order by `field` reads ([`FieldDef::order_columns`]) that isn't a
/// readable, unredacted field: an order by it would leak that column. The one boot check of a
/// sort's columns, primary or tie-breaker.
///
/// [`FieldDef::order_columns`]: crate::schema::FieldDef::order_columns
fn unreadable_order_column<'a>(res: &dyn ErasedResource, field: &'a crate::schema::FieldDef) -> Option<&'a str> {
    field.order_columns().into_iter().find(|column| {
        !res.field(column)
            .is_some_and(|source| !source.is_write_only() && !source.redact_in_audit)
    })
}

/// The problems of `res`'s default-sort tie-breakers ([`Resource::default_sorts`] after the
/// first): the list starts with the default sort; each tie-breaker is a field the resource stores
/// and can order by, named once; and a default sort through another table takes none.
///
/// A tie-breaker needn't be sortable: `large_table` keeps it out of the sorts a person picks.
///
/// [`Resource::default_sorts`]: crate::Resource::default_sorts
fn tie_break_problems(res: &dyn ErasedResource) -> Vec<String> {
    use crate::schema::FieldType;
    let sorts = res.default_sorts();
    let mut problems = Vec::new();
    if sorts.first() != res.default_sort().as_ref() {
        problems.push("`default_sorts()` must start with `default_sort()`".to_owned());
        return problems;
    }
    let Some((primary, then)) = sorts.split_first() else {
        return problems;
    };
    if then.is_empty() {
        return problems;
    }
    // Moves plan by position, then key: ties broken any other way would put rows where a move
    // doesn't expect them.
    if res.reorder().is_some_and(|reorder| reorder.column == primary.field) {
        problems.push(format!(
            "the default sort is the reorder position `{}`, whose ties follow the key; it takes no tie-breakers (`then_sort`)",
            primary.field
        ));
    }
    if res
        .field(&primary.field)
        .is_some_and(|field| field.is_relation_derived() || (field.computed && field.sort_order.is_empty()))
    {
        problems.push(format!(
            "the default sort by `{}` reads another table, so it takes no tie-breakers (`then_sort`)",
            primary.field
        ));
    }
    let mut named: Vec<&str> = vec![primary.field.as_str()];
    for sort in then {
        let name = sort.field.as_str();
        if named.contains(&name) {
            problems.push(format!("the default sort names `{name}` twice"));
            continue;
        }
        named.push(name);
        let Some(field) = res.field(name) else {
            problems.push(format!("the default sort's tie-breaker `{name}` must be a field"));
            continue;
        };
        let orderable = !field.sort_order.is_empty()
            || matches!(
                field.kind,
                FieldType::String
                    | FieldType::Text
                    | FieldType::Integer
                    | FieldType::Float
                    | FieldType::Bool
                    | FieldType::Enum(_)
                    | FieldType::Timestamp
                    | FieldType::Date
                    | FieldType::Uuid
                    | FieldType::Decimal
                    | FieldType::Time
                    | FieldType::DateTime
                    | FieldType::Relation(_)
            );
        let why = if field.is_relation_derived() || (field.computed && field.sort_order.is_empty()) {
            Some("is computed or reads another table")
        } else if field.redact_in_audit || field.is_write_only() {
            Some("is redacted or write-only, and its order would leak it")
        } else if !orderable {
            Some("isn't a column a list can order by")
        } else {
            None
        };
        if let Some(why) = why {
            problems.push(format!("the default sort's tie-breaker `{name}` {why}"));
        }
    }
    problems
}
